#!/usr/bin/env python3
"""PreToolUse(Bash) guard: an unattended session's rm must name its paths literally, outside sh -c.

Claude Code's own rm check stops on a permission dialog when it cannot see an rm target: a path
holding a variable ('Dangerous rm operation on possibly-empty variable path', `"${d:?}"` included),
a $(...) output, or an rm inside a `sh -c` script ('This shell -c script runs rm and could not be
checked'). A session fleet-dispatch started has nobody to answer it: on 2026-12-23 four sessions
(dotfiles-agent-45, -50, -52, razer -20; three in the code-review agent) waited 17 to 31 h on one with
a green PR open (ar-11596).

Denied, only while $AGENT_QUEUE_ITEM is set (a dispatched session; a subagent inherits it): an rm
operand that holds a $ or backtick expansion, and an rm a `bash`/`sh`/`zsh`/`dash -c` script or an
`eval` runs. A Codex session (CODEX_THREAD_ID set) passes: walker-guards runs for it too, and Codex
has no such dialog. The deny names the rewrite Claude's check passes: print the value, then rm the literal
path as a command of its own. Walked like empty-var-guard: heredocs stripped, quoted text is not a
command, substituted commands are read as code. Not covered: find -delete or -exec rm, xargs rm, rm
from a script file. Fail-open: any error allows the command.
"""
import os
import re

import hooklib

VAR_MSG = (
    "unattended-rm-guard: `rm` on `{word}` would stop on Claude Code's permission dialog ('Dangerous rm "
    "operation on possibly-empty variable path'): it cannot check a path that holds {what}, and this "
    "unattended session ($AGENT_QUEUE_ITEM is set) has nobody to answer it (ar-11596: "
    "17 to 31 h stalls). Print the path first ({show}), then run `rm` on the literal path it printed, as "
    "a command of its own."
)
SHELL_MSG = (
    "unattended-rm-guard: this `{shell}` runs rm, which Claude Code's check cannot see into ('This shell "
    "-c script runs rm and could not be checked'), so it would stop on a permission dialog that nobody in "
    "this unattended session ($AGENT_QUEUE_ITEM is set) answers (ar-11596). Run the rm as its own command "
    "in the Bash call, on literal paths, not inside {shell}."
)

FORGE = None  # set by walker-guards.py, else loaded on first use
EMPTY = []  # empty-var-guard, loaded on first need: its flatten() turns $(...) into a word


def held_word(argv):
    """The first rm operand that holds an expansion, or None."""
    opts = True
    for a in argv[1:]:
        if opts and a == "--":
            opts = False
        elif opts and a.startswith("-") and a != "-":
            continue
        elif "$" in a:
            return a
    return None


def first_refusal(cmd, shell=None):
    """The first refusal in cmd; shell names the `sh -c` or eval cmd runs inside, if any."""
    if not EMPTY:
        EMPTY.append(hooklib.load("empty-var-guard"))
    cmd, inner = EMPTY[0].flatten(FORGE._strip_heredocs()(cmd))
    for sub in inner:
        r = first_refusal(sub, shell)
        if r:
            return r
    for seg in FORGE.segments(cmd):
        if isinstance(seg, str):
            continue
        argv, _ = FORGE.unwrap(seg)
        if not argv:
            continue
        head = os.path.basename(argv[0])
        r = None
        if head in FORGE.SHELLS:
            c = next((j for j, a in enumerate(argv[1:], 1) if re.fullmatch(r"-[a-z]*c[a-z]*", a)), None)
            if c is not None and c + 1 < len(argv):
                r = first_refusal(argv[c + 1], shell or "%s %s" % (head, argv[c]))
        elif head == "eval":
            r = first_refusal(" ".join(argv[1:]), shell or "eval")
        elif head == "rm":
            word = held_word(argv)
            if shell:
                r = SHELL_MSG.format(shell=shell)
            elif word:
                sub = "$" + EMPTY[0].CMDSUB
                if sub in word:
                    what, show = "a $(...) output", "run that command alone and read its output"
                else:
                    what, show = "a variable (`${d:?}` included)", "`echo \"%s\"`" % word
                r = VAR_MSG.format(word=word.replace(sub, "$(...)"), what=what, show=show)
        if r:
            return r
    return None


def decide(data):
    # gate: hook-unattended-rm-guard
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    # Codex (CODEX_THREAD_ID, as scratch-rm-guard reads it) runs these guards too and has no such dialog.
    if not os.environ.get("AGENT_QUEUE_ITEM") or os.environ.get("CODEX_THREAD_ID"):
        return None
    cmd = hooklib.bash_command(data, ("rm",))
    if cmd is None or not re.search(r"(?<![\w.-])rm(?![\w.-])", cmd):
        return None
    global FORGE
    FORGE = FORGE or hooklib.load("forge-guard")
    return first_refusal(cmd)


if __name__ == "__main__":
    hooklib.run(decide)
