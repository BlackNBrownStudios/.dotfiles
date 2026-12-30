#!/usr/bin/env python3
"""PreToolUse(Bash) guard: a cargo or rustc build that would share a capped user slice goes through build-run.

2026-12-22 00:34-00:42 (epic ar-1282): sessions ran `ssh hp-victus '... nice cargo test ...'`. An ssh
login has no memory cap of its own, so the builds filled the worker's 6G user slice and systemd-oomd
killed 12 logins and 2 agent sessions. 2026-12-29 15:15-15:21 (ar-11404): sessions on razer-laptop ran
`cargo check` and `cargo test` of the hub crates in their own scopes at once, 3.7 GiB each, the 20G slice
reached 14.5 GiB of agent scopes alone, and systemd-oomd killed agent-web, sentinel and one session.
`.local/bin/build-run <cmd>` takes one of the host's build slots, waits for room in the slice and caps the
build at it (.local/lib/build-scope.sh).

Denied: `ssh <worker>` or `fleet-host-run <worker>` whose remote command, walked as shell code (env,
`sh -c`, `;`, `&&`, nested ssh, and the wrappers in WRAPPERS), runs a cargo verb in BUILDS or a rustc
that compiles, outside build-run; the workers are the roster's, `agent-core hosts list`. Also denied: the
same build run here, when this host's user slice has a memory limit (build_slice in build-scope.sh, which
BUILD_CGROUP points elsewhere for tests), since every session here shares that limit. Allowed: any other
command, a build on a host with no slice limit (the workstation), a remote host that is not a worker. Not
covered: a build inside a script file or a heredoc sent to `ssh <worker> bash -s`, a script that runs cargo
itself (`tests/rust.sh`), and a command built by a variable or $(...).
Fail-open: any error allows the command.
"""
import json
import os
import shlex
import subprocess

import hooklib

BUILDS = {"build", "b", "test", "t", "check", "c", "clippy", "run", "r", "bench", "install", "nextest", "rustc", "doc", "d"}
CARGO_OPT_ARG = {"-C", "-Z", "--color", "--config"}  # cargo's options before the verb that take the next word
RUSTC_READS = ("-V", "-vV", "--version", "-h", "--help", "--print", "--explain")
# Commands that run the command after their own options. forge-guard's walker drops env, sudo and nohup itself.
WRAPPERS = {"nice", "ionice", "chrt", "taskset", "timeout", "stdbuf", "setsid", "systemd-run", "systemd-inhibit"}
MSG = (
    "remote-build-guard: `{what}` on {host} would run outside the host's build slot with no memory cap, and "
    "builds sent there over ssh have filled its user slice and got agent sessions killed (2026-12-22). Put "
    "build-run right before the build: `~/.local/bin/build-run {use} ...`, with any `cd` before it and no "
    "nice or systemd-run around it. It runs builds side by side while the host has memory and idle CPUs, else "
    "waits, and caps each build; cargo fmt needs none of it."
)
LOCAL_MSG = (
    "remote-build-guard: `{what}` here would run in this session's own scope, outside the host's build slot, and "
    "every session on this host shares one user slice capped at {cap} GiB: session builds side by side filled "
    "razer-laptop's slice and got agent sessions killed (2026-12-29). Put build-run right before the build: "
    "`~/.local/bin/build-run {use} ...`, with any `cd` before it and no nice or systemd-run around it. It runs one "
    "build per free slot, side by side while the host has memory and idle CPUs, else waits, and caps each build; "
    "cargo fmt needs none of it."
)
# The slot is held until build-run's command exits, so a program left running under it would block every build there.
RUN_MSG = " Then start the built binary without build-run, which holds the slot until its command exits."

FORGE = None  # loaded past decide's prefilter, or set by walker-guards.py


def workers():
    """Every name a fleet worker goes by: its roster name and its dest's host."""
    out = subprocess.run(["agent-core", "hosts", "list"], capture_output=True, text=True, timeout=5).stdout
    rows = [json.loads(line) for line in out.splitlines() if line.strip()]
    return {n for r in rows for n in (r["name"], r["dest"].split("@")[-1])}


def wrapped(argv):
    """The command a wrapper runs: past its options, an option's value, assignments and numbers (5m, 0-3).
    A known command name right after an option is the command, not the option's value."""
    after_opt = False
    for i, a in enumerate(argv[1:], 1):
        known = a.rsplit("/", 1)[-1] in WRAPPERS | {"cargo", "rustc", "env", "bash", "sh", "build-run"}
        if a.startswith("-"):
            after_opt = a != "--" and "=" not in a
        elif known or not (after_opt or a[:1].isdigit() or a.split("=", 1)[0].isidentifier() and "=" in a):
            return argv[i:]
        else:
            after_opt = False
    return []


def build_verb(head, argv):
    """`cargo test` or `rustc` when the simple command argv compiles, else None."""
    if head == "rustc":
        return None if len(argv) == 1 or any(a.startswith(RUSTC_READS) for a in argv[1:]) else "rustc"
    if head != "cargo":
        return None
    words = iter(argv[1:])
    for a in words:
        if a in CARGO_OPT_ARG:
            next(words, None)
        elif not a.startswith(("-", "+")):
            return "cargo " + a if a in BUILDS else None
    return None


def slice_cap_gib():
    """This host's user slice memory limit in GiB, as build_slice reads it (the login user's slice, else the
    container's own cgroup), or None with no limit."""
    root = os.environ.get("BUILD_CGROUP", "/sys/fs/cgroup")
    for d in (f"{root}/user.slice/user-{os.getuid()}.slice", root):
        try:
            with open(f"{d}/memory.max") as f:
                m = f.read().strip()
        except OSError:
            continue
        if m.isdigit():
            return round(int(m) / 2**30, 1)
    return None


def remote_build(head, argv, env, cwd):
    """The build a remote simple command runs outside build-run, or None."""
    if head in WRAPPERS:
        return FORGE.reason(shlex.join(wrapped(argv)), cwd, remote_build)
    return build_verb(head, argv) or ssh_build(head, argv, env, cwd)


def ssh_build(head, argv, env, cwd):
    """The deny reason for one simple command on this machine, or None."""
    if head in WRAPPERS:
        return FORGE.reason(shlex.join(wrapped(argv)), cwd, ssh_build)
    if head == "ssh":
        host, rest = hooklib.load("host-power-guard").ssh_target(argv)
        remote = " ".join(rest)
    elif head == "fleet-host-run" and len(argv) > 2:
        host, remote = argv[1], shlex.join(argv[2:]) if len(argv) > 3 else argv[2]
    else:
        return None
    what = remote and FORGE.reason(remote, cwd, remote_build)
    if not what or what.startswith("remote-build-guard:"):
        return what or None  # a nested ssh names its own host
    name = host.split("@")[-1].removesuffix("-lan")
    if name not in workers():
        return None
    runs = what in ("cargo run", "cargo r")
    return MSG.format(what=what, host=name, use="cargo build" if runs else what) + (RUN_MSG if runs else "")


def session_build(head, argv, env, cwd):
    """The deny reason for one simple command a session runs: a build sent to a worker, or one run here."""
    if head in WRAPPERS:
        return FORGE.reason(shlex.join(wrapped(argv)), cwd, session_build)
    what = build_verb(head, argv)
    if not what:
        return ssh_build(head, argv, env, cwd)
    cap = slice_cap_gib()
    if cap is None:
        return None
    runs = what in ("cargo run", "cargo r")
    return LOCAL_MSG.format(what=what, cap=f"{cap:g}", use="cargo build" if runs else what) + (RUN_MSG if runs else "")


def decide(data):
    # gate: hook-remote-build-guard
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    global FORGE
    cmd = hooklib.bash_command(data, ("cargo", "rustc"))
    if not cmd:
        return None
    FORGE = FORGE or hooklib.load("forge-guard")
    return FORGE.reason(cmd, hooklib.cwd_of(data), session_build)


if __name__ == "__main__":
    hooklib.run(decide)
