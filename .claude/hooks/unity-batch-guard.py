#!/usr/bin/env python3
"""PreToolUse(Bash) guard: an agent session on the workstation starts no Unity -batchmode or -runTests by hand.

2026-12-30 (ask NA0W2F, items ucp-4712 and ucp-4967): a session imported the whole asset library with a raw
`Unity -batchmode` on the workstation for hours, 3 cores and 3.4 GB beside the person at the desk. The playground's
scripts/test/run.sh already refuses an agent session's tests there; this closes the raw call. A pack ingest runs in
the playground's ingest.yml on the runner pool, a test in its PR or `scripts/test/probe.sh` on the pool.

Denied: a simple command, walked by forge-guard (`cd`, `;`, `&&`, `bash -c`, `eval`, env, sudo) and past the
wrappers in WRAPPERS, whose program is `Unity`, `Unity.exe` or `unity-editor` (any path) with `-batchmode` or
`-runTests` (any case), when this host is in WORKSTATIONS. A PreToolUse hook runs only for an agent's tool call
(Claude or Codex), so it reads no CLAUDECODE: run.sh's test of it is for a shell. Allowed: a script that starts Unity
itself (scripts/editor/unity-session.sh, run.sh: no hook sees inside a script), an editor with no batch flag, any
other host, `ssh <host> Unity ...` (run elsewhere), and a person's own shell or a pool runner, which no hook sees.
Fail-open: any error allows the command.
"""
import os
import socket

import hooklib

# home-config ansible/inventory.yml, group desktop_workstations: the machine the person sits at.
WORKSTATIONS = {"cachyos-x8664-main"}
UNITY = {"unity", "unity.exe", "unity-editor"}
BATCH_FLAGS = {"-batchmode", "-runtests"}
# Commands that run the command after their own options. forge-guard's walker drops env, sudo and nohup itself.
WRAPPERS = {"nice", "ionice", "chrt", "taskset", "timeout", "stdbuf", "setsid", "systemd-run", "systemd-inhibit", "xvfb-run"}
MSG = (
    "unity-batch-guard: `{what}` would run a Unity editor in this agent session on the workstation, beside the person "
    "at the desk (a raw ingest held 3 cores and 3.4 GB for hours, 2026-12-30, ask NA0W2F). Run it on the runner pool: "
    "a pack ingest is `gh workflow run ingest.yml --ref main -f profile=<PackProfile> [-f ref=<library branch>]` "
    "(docs/authoring/asset-library.md), a test is the PR's checks or `scripts/test/probe.sh --ref <branch> "
    "-f classes=affected -f only=<Namespace.Class>` (docs/development/testing.md#headless). An editor for MCP "
    "work starts with `scripts/editor/unity-session.sh start <editor>`."
)

FORGE = None  # loaded past decide's prefilter, or set by walker-guards.py


def unity_argv(head, argv):
    """argv from the Unity program on, past any wrappers and their options; None when it runs no Unity."""
    i = 0
    while head in WRAPPERS:
        i = next((j for j in range(i + 1, len(argv)) if os.path.basename(argv[j]).lower() in UNITY | WRAPPERS), None)
        if i is None:
            return None
        head = os.path.basename(argv[i]).lower()
    return argv[i:] if head.lower() in UNITY else None


def batch_start(head, argv, env, cwd):
    """The deny for one simple command that starts a batch or test editor, else None."""
    u = unity_argv(head, argv) or []
    flag = next((a for a in u[1:] if a.lower() in BATCH_FLAGS), None)
    return MSG.format(what="%s %s" % (os.path.basename(u[0]), flag)) if flag else None


def on_workstation():
    """True on a WORKSTATIONS host; UNITY_BATCH_GUARD_HOST stands in for this host's name in tests."""
    return (os.environ.get("UNITY_BATCH_GUARD_HOST") or socket.gethostname().split(".")[0]) in WORKSTATIONS


# gate: hook-unity-batch-guard
def decide(data):
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    global FORGE
    cmd = hooklib.bash_command(data)
    if cmd is None or "unity" not in cmd.lower() or not on_workstation():
        return None
    FORGE = FORGE or hooklib.load("forge-guard")
    return FORGE.reason(cmd, hooklib.cwd_of(data), batch_start)


if __name__ == "__main__":
    hooklib.run(decide)
