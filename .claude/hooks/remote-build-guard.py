#!/usr/bin/env python3
"""PreToolUse(Bash) guard: an agent session compiles no Rust that CI compiles; any other build goes through `agent-core build run`.

In a checkout whose pull request workflow runs cargo (rust_ci), every compiling cargo verb is denied, filtered or
not, here or on a worker, under `agent-core build run` or not: the push is the build. 2026-12-30: sessions' own `cargo clippy`,
`check`, `build` and filtered `test` of the fleet crate held the workstation's 20 agent CPUs at 91% and load 54,
while the PR's rust job ran the same in 4 to 9 minutes on the CI pool. The rest is for a repo with no such CI:

2026-12-22 00:34-00:42 (epic ar-1282): sessions ran `ssh hp-victus '... nice cargo test ...'`. An ssh
login has no memory cap of its own, so the builds filled the worker's 6G user slice and systemd-oomd
killed 12 logins and 2 agent sessions. 2026-12-29 15:15-15:21 (ar-11404): sessions on razer-laptop ran
`cargo check` and `cargo test` of the hub crates in their own scopes at once, 3.7 GiB each, the 20G slice
reached 14.5 GiB of agent scopes alone, and systemd-oomd killed agent-web, sentinel and one session.
`agent-core build run -- <cmd>` starts the build once the host has the room and a build job for it, and caps
the build at its share (.local/src/fleet/src/build).

Denied: `ssh <worker>` or `fleet-host-run <worker>` whose remote command, walked as shell code (env,
`sh -c`, `;`, `&&`, nested ssh, and the wrappers in WRAPPERS), runs a cargo verb in BUILDS or a rustc
that compiles, outside `agent-core build run`; the workers are the roster's, `agent-core hosts list`. Also denied: the
same build run here, when this host's user slice has a memory limit (Host::slice in the fleet crate's build module, which
BUILD_CGROUP points elsewhere for tests), since every session here shares that limit. Allowed: any other
command, a build of a repo with no Rust CI on a host with no slice limit (the workstation), a remote host that is not a worker.
An `agent-core build run` in front of `ssh <worker>` counts for nothing: it caps the local ssh client, not the build. Not
covered: a build inside a script file or a heredoc sent to `ssh <worker> bash -s`, a script that runs cargo
itself (`tests/rust.sh`), and a command built by a variable or $(...).
Fail-open: any error allows the command.
"""
import glob
import json
import os
import re
import shlex
import subprocess

import hooklib

BUILDS = {"build", "b", "test", "t", "check", "c", "clippy", "run", "r", "bench", "install", "nextest", "rustc", "doc", "d"}
CARGO_OPT_ARG = {"-C", "-Z", "--color", "--config"}  # cargo's options before the verb that take the next word
RUSTC_READS = ("-V", "-vV", "--version", "-h", "--help", "--print", "--explain")
# Commands that run the command after their own options. forge-guard's walker drops env, sudo and nohup itself.
WRAPPERS = {"nice", "ionice", "chrt", "taskset", "timeout", "stdbuf", "setsid", "systemd-run", "systemd-inhibit"}
MSG = (
    "remote-build-guard: `{what}` on {host} would run outside the host's build admission with no memory cap, and "
    "builds sent there over ssh have filled its user slice and got agent sessions killed (2026-12-22). Put "
    "`agent-core build run --` right before the build: `~/.local/bin/agent-core build run -- {use} ...`, with any `cd` before it and no "
    "nice or systemd-run around it. It starts a build when the host has memory and build jobs for it and caps it."
)
LOCAL_MSG = (
    "remote-build-guard: `{what}` here would run in this session's own scope, outside the host's build admission, and "
    "every session on this host shares one user slice capped at {cap} GiB: session builds side by side filled "
    "razer-laptop's slice and got agent sessions killed (2026-12-29). Put `agent-core build run --` right before the "
    "build: `agent-core build run -- {use} ...`, with any `cd` before it and no nice or systemd-run around it. It starts a "
    "build when the host has memory and build jobs for it and caps it."
)
CI_MSG = (
    "remote-build-guard: `{what}` compiles what this repo's CI compiles, so no agent session runs it, here or on a "
    "worker, filtered or not, under `agent-core build run` or not. Commit, push and open the PR (a draft is fine): its rust jobs run "
    "clippy and the tests off this machine. Read a red with `gh pr checks <N>` and `gh run view <run> --log-failed`, "
    "fix and push again. `cargo fmt` and `cargo metadata` pass."
)
# A build's memory and jobs stay promised until its command exits, so a program left running under it holds them.
RUN_MSG = " Then start the built binary without `agent-core build run`, which holds the build's memory and jobs until its command exits."

FORGE = None  # loaded past decide's prefilter, or set by walker-guards.py
SESSION_CWD = None  # the payload's cwd
BUILD_RUN_ARG = {"--need", "--wait", "--cap", "--jobs", "--fd", "--ticket"}  # its options that take a value
CI = "ci:"  # marks a remote build CI runs, until ssh_build knows the host is a worker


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
        known = a.rsplit("/", 1)[-1] in WRAPPERS | {"cargo", "rustc", "env", "bash", "sh", "agent-core"}
        if a.startswith("-"):
            after_opt = a != "--" and "=" not in a
        elif known or not (after_opt or a[:1].isdigit() or a.split("=", 1)[0].isidentifier() and "=" in a):
            return argv[i:]
        else:
            after_opt = False
    return []


def build_run(head, argv):
    """(idle, cmd) for `agent-core build run [opts] [--] <cmd>`, read as agent-core's own parse reads it, else None."""
    if head != "agent-core" or argv[1:3] != ["build", "run"]:
        return None
    words, idle = iter(argv[3:]), False
    for a in words:
        if a in BUILD_RUN_ARG:
            next(words, None)
        elif a == "--idle":
            idle = True
        elif a == "--" or not a.startswith("--"):
            cmd = list(words) if a == "--" else [a, *words]
            return (idle, cmd) if cmd else None
    return None


def under_build(head, argv):
    """The command a queued `agent-core build run` starts, or None for any other command."""
    run = build_run(head, argv)
    return run[1] if run and not run[0] else None


def under_idle(head, argv):
    """The command `agent-core build run --idle` starts: it takes no turn, memory cap or job cap, so it is no wrap."""
    run = build_run(head, argv)
    return run[1] if run and run[0] else None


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


def rust_ci(d):
    """True when the checkout holding directory d has a workflow whose own triggers name pull_request and whose steps
    name cargo; comments do not count. A checkout whose CI reaches cargo only through make is not seen."""
    while d and not os.path.exists(os.path.join(d, ".git")):
        d = os.path.dirname(d) if d != os.path.dirname(d) else None
    if not d:
        return False
    for wf in glob.glob(f"{glob.escape(d)}/.[gf]*/workflows/*.y*ml"):
        with open(wf, encoding="utf-8", errors="replace") as f:
            text = re.sub(r"(?m)(^|\s)#.*$", "", f.read())
        on = re.search(r"(?ms)^[\"']?on[\"']?:.*?(?=^\S|\Z)", text)
        if on and re.search(r"\bpull_request\b", on[0]) and re.search(r"\bcargo\b", text[on.end():]):
            return True
    return False


def option(argv, name):
    """The value of `name X` or `name=X` in argv, or None."""
    for a, after in zip(argv, argv[1:] + [None]):
        if a == name or a.startswith(name + "="):
            return a.partition("=")[2] or after
    return None


def ci_verb(head, argv, cwd):
    """The build verb when CI runs this build instead: cargo in a checkout at cwd, --manifest-path or --path."""
    what = build_verb(head, argv)
    if not what or not cwd:
        return None
    path = option(argv, "--path")
    if what == "cargo install" and path is None:
        return None  # a tool from a registry is no CI job's build
    manifest = option(argv, "--manifest-path")
    if path or manifest:
        cwd = os.path.join(cwd, os.path.expanduser(path or os.path.dirname(manifest)))
    return what if rust_ci(os.path.abspath(cwd)) else None


def ci_under_build_run(head, argv, env, cwd):
    """ci_verb for the command `agent-core build run` starts, through whatever wrappers follow it."""
    inner = under_build(head, argv) or (head in WRAPPERS and wrapped(argv))
    if inner:
        return FORGE.reason(shlex.join(inner), cwd, ci_under_build_run)
    return ci_verb(head, argv, cwd)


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
    """The build a remote simple command runs outside `agent-core build run`, or None."""
    inner = under_idle(head, argv) or (head in WRAPPERS and wrapped(argv))
    if inner:
        return FORGE.reason(shlex.join(inner), cwd, remote_build)
    ci = ci_under_build_run(head, argv, env, cwd)
    return CI + ci if ci else build_verb(head, argv) or ssh_build(head, argv, env, cwd)


def ssh_build(head, argv, env, cwd):
    """The deny reason for one simple command on this machine, or None."""
    # A build run here caps only the ssh client, never the remote build: `build-run ssh hp-victus "cargo test"` ran
    # uncapped in an ssh login and the kernel OOM-killed its rustc at 4.8 GiB (2026-12-29 23:02, hc-2448).
    inner = under_build(head, argv) or (head in WRAPPERS and wrapped(argv))
    if inner:
        return FORGE.reason(shlex.join(inner), cwd, ssh_build)
    if head == "ssh":
        host, rest = hooklib.load("host-power-guard").ssh_target(argv)
        remote = " ".join(rest)
    elif head == "fleet-host-run" and len(argv) > 2:
        host, remote = argv[1], shlex.join(argv[2:]) if len(argv) > 3 else argv[2]
    else:
        return None
    # A remote command starts in the login's home, which every fleet host lays out alike.
    what = remote and FORGE.reason(remote, os.path.expanduser("~"), remote_build)
    if not what or what.startswith("remote-build-guard:"):
        return what or None  # a nested ssh names its own host
    name = host.split("@")[-1].removesuffix("-lan")
    if name not in workers():
        return None
    if what.startswith(CI):
        return CI_MSG.format(what=what.removeprefix(CI))
    runs = what in ("cargo run", "cargo r")
    return MSG.format(what=what, host=name, use="cargo build" if runs else what) + (RUN_MSG if runs else "")


def session_build(head, argv, env, cwd):
    """The deny reason for one simple command a session runs: a build sent to a worker, or one run here."""
    inner = under_idle(head, argv) or (head in WRAPPERS and wrapped(argv))
    if inner:
        return FORGE.reason(shlex.join(inner), cwd, session_build)
    # An unreadable cd (a variable) or a directory the command itself makes: the session's own checkout stands in.
    ci = ci_under_build_run(head, argv, env, cwd if cwd and os.path.isdir(cwd) else SESSION_CWD)
    if ci:
        return CI_MSG.format(what=ci)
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
    global FORGE, SESSION_CWD
    cmd = hooklib.bash_command(data, ("cargo", "rustc"))
    if not cmd:
        return None
    FORGE = FORGE or hooklib.load("forge-guard")
    SESSION_CWD = hooklib.cwd_of(data)
    return FORGE.reason(cmd, SESSION_CWD, session_build)


if __name__ == "__main__":
    hooklib.run(decide)
