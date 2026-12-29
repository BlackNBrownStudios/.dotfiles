#!/usr/bin/env python3
"""PreToolUse(Bash) guard: keep a session's hands off state another session or the fleet owns.
walker-guards.py runs it and hands it forge-guard's walker; it has no main of its own.

The git stash stack is one per repository, shared by every worktree and so by every session in
that repo. A pop, or an apply, drop or `stash branch` with no stash named, takes the top entry,
which may be another session's (2026-11-18: a pop reached another session's
`pr/panel-conformance` entry). Denied: `git stash pop`, `clear`, a bare `apply`, `drop` or
`branch <name>`, and a push (`git stash`, `push`, `save`) with no message to find it by. Allowed:
`list`, `show`, `create`, `store`, a named push, and an apply, drop or branch that names its entry.

A linked worktree shares its clone's config, so a `git config user.name` typed in a scratch worktree
makes every later commit of the clone author as it (2026-12-12: a probe's `v <v@x>` authored ten
days of playground commits). Denied: setting a `user.*` key in a repo's config (not `--global`,
`--system` or `--file`), naming `git -c`. A read and an unset pass.

Both git rules pass in a scratch repo (hooklib.scratch_repo: /tmp, $TMPDIR, ~/.cache...): one whose
common git dir is scratch, or a scratch dir with no repo yet (`git init $(mktemp -d)` in the same
command). No other session shares its stash or config. A linked worktree in /tmp of a real clone
shares that clone's, so it is still denied (ar-11899).

An agentctl runner is switched off in its conf: `systemctl --user stop`, `kill`, `disable` or `mask`
of an `agentctl-*` timer, an `agentctl@*` service or an `agentctl*` pattern is undone by the next `agentctl reload` from any
session (2026-11-10: a stopped comms timer was re-armed and work mail reached a non-work-safe
model). Denied: those four verbs on such a unit, naming `agentctl disable|stop|pause`.

The walker is forge-guard's, so `git -C`, `bash -c`, `sudo` and a chain are read as git and bash
read them. Fail-open: walker-guards skips a guard that raises.
"""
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

IDENTITY_MSG = (
    "shared-state-guard: `git config {key}` writes an identity into the clone's config, which every "
    "worktree and session of that clone then commits as. Pass it to the one command instead: "
    "`git -c user.name=... -c user.email=... commit`."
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


def identity_key(args):
    """The `user.*` key `git config <args>` sets in a repo's config, or None."""
    w = hooklib.config_write(args)
    if not w or w[1] != "set" or not w[0].startswith("user."):
        return None
    elsewhere = any(a in ("--global", "--system", "-f", "--file") or a.startswith("--file=") for a in args)
    return None if elsewhere else w[0]


def check(head, argv, env, cwd):
    if head == "git":
        d, i = FORGE.git_verb(cwd, argv)
        if i < len(argv) and argv[i] in ("stash", "config") and hooklib.scratch_repo(d):
            return None
        if i < len(argv) and argv[i] == "stash":
            r = stash_refusal(argv[i + 1 :])
            if r:
                return STASH_MSG.format(what=r[0], why=r[1])
        if i < len(argv) and argv[i] == "config":
            key = identity_key(argv[i + 1 :])
            if key:
                return IDENTITY_MSG.format(key=key)
        return None
    if head == "systemctl":
        r = systemctl_refusal(argv)
        if r:
            return UNIT_MSG.format(verb=r[0], unit=r[1])
    return None


# gate: hook-shared-state-guard
def decide(data):
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    cmd = hooklib.bash_command(data)
    # git reads a key in any case (User.Name is user.name), so the prefilter does too
    if cmd is None or not any(w in cmd.lower() for w in ("stash", "agentctl", "user.")):
        return None
    return hooklib.forge_reason(globals(), cmd, data)

