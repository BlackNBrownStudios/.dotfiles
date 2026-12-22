#!/usr/bin/env python3
"""PreToolUse(Bash, Write) guard: keep a session's hands off state another session or the fleet owns.
On Bash, walker-guards.py runs it and hands it forge-guard's walker; on Write it is its own hook.

The git stash stack is one per repository, shared by every worktree and so by every session in
that repo. A pop, or an apply, drop or `stash branch` with no stash named, takes the top entry,
which may be another session's (2026-11-18: a pop reached another session's
`pr/panel-conformance` entry). Denied: `git stash pop`, `clear`, a bare `apply`, `drop` or
`branch <name>`, and a push (`git stash`, `push`, `save`) with no message to find it by. Allowed:
`list`, `show`, `create`, `store`, a named push, and an apply, drop or branch that names its entry.

An agentctl runner is switched off in its conf: `systemctl --user stop`, `kill`, `disable` or `mask`
of an `agentctl-*` timer, an `agentctl@*` service or an `agentctl*` pattern is undone by the next `agentctl reload` from any
session (2026-11-10: a stopped comms timer was re-armed and work mail reached a non-work-safe
model). Denied: those four verbs on such a unit, naming `agentctl disable|stop|pause`.

The top of the plan store (`~/.agent/plans/`) holds project folders only: project-map-doctor reads a
`.md` there as an unregistered project and turns chain-doctor_fail red (2026-12-22: a PR body written
by heredoc; twice before, a session's note). Denied: a Write, an output redirection or a `tee` that
puts a `.md` directly there.

The walker is forge-guard's, so `git -C`, `bash -c`, `sudo` and a chain are read as git and bash
read them. Fail-open: walker-guards skips a guard that raises.
"""
import os

import hooklib

STASH_SUBS = {"list", "show", "drop", "pop", "apply", "branch", "push", "save", "clear", "create", "store"}
SYSTEMCTL_VERBS = {"stop", "kill", "disable", "mask"}
# systemctl's options that take the next word as their value, so it is never read as the verb.
SYSTEMCTL_OPT_ARG = {"-t", "--type", "-s", "--signal", "-p", "--property", "-H", "--host", "-M",
                     "--machine", "-n", "--lines", "-o", "--output", "--root", "--image", "--state",
                     "--job-mode", "--kill-whom", "--what", "--when", "--message"}

STASH_MSG = (
    "shared-state-guard: `git stash {what}` {why}. The stash stack is shared by every worktree "
    "and session in this repo. Set work aside with a WIP commit; if you must stash, "
    "`git stash push -u -m \"<unique-tag>\"`, find your entry's SHA with "
    "`git stash list --format='%H %gs'`, restore with `git stash apply <sha>`, then drop it by "
    "the stash@{{n}} that tag has now."
)
UNIT_MSG = (
    "shared-state-guard: `systemctl {verb} {unit}` is undone by the next `agentctl reload` from "
    "any session. Switch a runner off with `agentctl disable <name>` (undo: "
    "`agentctl enable <name>`), end one run with `agentctl stop <name>`, or hold the fleet with "
    "`agent-hold set runners --until \"+4 hours\" \"<why>\"` (a session's hold needs --until)."
)


PLAN_MSG = (
    "shared-state-guard: {path} would sit at the top of the plan store, which holds project folders "
    "only, so chain-doctor_fail reads it as an unknown project. A plan goes in "
    "~/.claude/plans/<slug>.md. A PR body or a note is scratch: write it under /tmp."
)


FORGE = None  # loaded past decide's prefilter, or set by walker-guards.py: it runs on every Bash call


def named(args):
    """True when a stash push's args give it a message: `-m <msg>`, `--message <msg>`,
    `--message=<msg>`, or `-m` at the end of a short cluster (`-um <msg>`) or with its value
    attached (`-mfoo`), all before a `--` (after it, `-m` is a pathspec)."""
    args = args[: args.index("--")] if "--" in args else args
    for j, a in enumerate(args):
        if a.startswith("--message=") and len(a) > 10:
            return True
        short = a[:1] == "-" and a[:2] != "--" and "m" in a
        if short and a.index("m") < len(a) - 1:
            return True  # -mfoo: the rest of the word is the message
        if (a == "--message" or short) and j + 1 < len(args):
            return True
    return False


def stash_refusal(args):
    """Why `git stash <args>` is denied, or None. With no subcommand word git reads a push."""
    sub, rest = ("push", args)
    if args and args[0] in STASH_SUBS:
        sub, rest = args[0], args[1:]
    words = [a for a in rest if not a.startswith("-")]
    if sub == "pop":
        return "pop", "takes the top entry and may apply another session's work"
    if sub == "clear":
        return "clear", "deletes every session's entries"
    if sub in ("apply", "drop") and not words:
        return sub, "with no entry named takes the top one, which may be another session's"
    if sub == "branch" and len(words) < 2:
        return "branch", "with no entry named takes the top one, which may be another session's"
    if sub == "push" and not named(rest):
        return " ".join(["push"] if not args else args[:3]), "with no -m message leaves an entry no session can tell is yours"
    if sub == "save" and not words:
        return "save", "with no message leaves an entry no session can tell is yours"
    return None


def systemctl_refusal(argv):
    """(verb, unit) when a systemctl argv stops, kills, disables or masks an agentctl unit, else None."""
    i, verb = 1, None
    while i < len(argv):
        a = argv[i]
        if a in SYSTEMCTL_OPT_ARG:
            i += 2
            continue
        if a.startswith("-"):
            i += 1
            continue
        if verb is None:
            verb = a
            if verb not in SYSTEMCTL_VERBS:
                return None
        elif a.startswith("agentctl"):  # also a pattern: 'agentctl*'
            return verb, a
        i += 1
    return None


def root_plan(directory, name):
    """True when `name` in `directory` is a .md at the top of the plan store."""
    store = os.path.realpath(os.path.expanduser("~/.agent/plans"))
    return name.endswith(".md") and directory is not None and os.path.realpath(directory) == store


def check(head, argv, env, cwd):
    if head in (">", "tee"):
        for a in argv[1:]:
            # The directory alone is resolved: a name holding an unset variable still lands there.
            if root_plan(FORGE.resolve(cwd, os.path.dirname(a) or "."), os.path.basename(a)):
                return PLAN_MSG.format(path=a)
        return None
    if head == "git":
        _, i = FORGE.git_verb(cwd, argv)
        if i < len(argv) and argv[i] == "stash":
            r = stash_refusal(argv[i + 1 :])
            if r:
                return STASH_MSG.format(what=r[0], why=r[1])
        return None
    if head == "systemctl":
        r = systemctl_refusal(argv)
        if r:
            return UNIT_MSG.format(verb=r[0], unit=r[1])
    return None


# gate: hook-shared-state-guard
def decide(data):
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    if data.get("tool_name") == "Write":
        path = (data.get("tool_input") or {}).get("file_path") or ""
        return PLAN_MSG.format(path=path) if root_plan(os.path.dirname(path), os.path.basename(path)) else None
    cmd = hooklib.bash_command(data, ("stash", "agentctl", "plans"))
    return None if cmd is None else hooklib.forge_reason(globals(), cmd, data, redirects=True)


if __name__ == "__main__":
    hooklib.run(decide)

