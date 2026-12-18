#!/usr/bin/env python3
"""PreToolUse(Bash) guard: a cp, rsync or rm path may not reach / through an empty variable.

2026-12-17 13:42, hp-victus, session 00b50d62 ran `Q=$(store_dir queue 2>/dev/null || echo); cp -r
"$Q"/. "$T"/` with store_dir undefined in that shell, so Q was empty and the source was `/.`: it
copied the root filesystem (8 GiB) into /tmp and systemd-oomd killed four other sessions (ar-10211).

Denied: a cp or rsync source (every operand but the last, or every one with cp -t), or any rm
operand, that holds a variable expansion and is / or what `/*` expands to (scratch-rm-guard's
roots) once each expansion the hook cannot see as set and non-empty is read as empty. A value
counts as seen when the command assigns it a literal earlier (`Q=/x; ...`, `export Q=/x`, scoped to
a subshell) or this hook's environment, which the Bash tool's shell inherits, holds it. `${Q:?}`
(the shell stops on an empty Q) and `${Q:-word}` with a word pass, and a word that only lands on /
through a variable set to / is scratch-rm-guard's. Walked like forge-guard: heredocs stripped,
`bash -c` and `eval` payloads read as code. Not covered: find -exec, xargs, a path built in a script
file. Fail-open: any error allows the command.
"""
import glob
import os
import re

import hooklib

HEADS = {"cp", "rsync", "rm"}
DECLARE = {"export", "local", "declare", "typeset", "readonly"}
# Short options whose value is the rest of the cluster or the next word, and long ones that take the
# next word; a value read as an operand would only ever add a source, never drop one.
SHORT_VALUE = {"cp": "tS", "rsync": "efTBM", "rm": ""}
LONG_VALUE = {
    "cp": {"--target-directory", "--suffix"},
    "rsync": {"--rsh", "--filter", "--exclude", "--include", "--exclude-from", "--include-from", "--files-from",
              "--temp-dir", "--link-dest", "--compare-dest", "--copy-dest", "--backup-dir", "--partial-dir",
              "--log-file", "--chmod", "--chown", "--remote-option", "--password-file", "--suffix"},
    "rm": set(),
}
EXPANSION = re.compile(r"\$\{([^}]*)\}|\$\([^)]*\)?|\$(\w+|[@*#?$!-])")
PARAM = re.compile(r"(\w+|[@*#?$!-])(:?)([-=?+]?)(.*)", re.S)

MSG = (
    "empty-var-guard: `{head}` would read `{word}` as {path} when {names} is empty or unset, and this "
    "hook cannot see it set. On 2026-12-17 `cp -r \"$Q\"/. \"$T\"/` with Q empty copied the whole root "
    "filesystem into /tmp and systemd-oomd killed four sessions (ar-10211). Write {fix} so the shell "
    "stops on an empty value, or name the path literally."
)

FORGE = None  # set by walker-guards.py, else loaded on first use
STATE = {}


def roots():
    if "roots" not in STATE:
        STATE["roots"] = hooklib.load("scratch-rm-guard").roots()
    return STATE["roots"]


def lookup(name, scope):
    """name's value: an assignment the walk saw, else the environment; None when unknown."""
    return scope[name] if name in scope else os.environ.get(name)


def expand(word, scope):
    """(word with every expansion replaced, the names read as empty). An expansion the hook cannot
    see as set and non-empty is read as empty: the case that turns `$Q/.` into `/.`."""
    empty = []

    def one(m):
        if m.group(1) is None:
            name = m.group(2)
            if name is None:  # $(...): its output is unknown
                empty.append(m.group(0))
                return ""
            v = lookup(name, scope)
            if not v:
                empty.append(name)
            return v or ""
        p = PARAM.fullmatch(m.group(1))
        if not p:
            empty.append(m.group(0))
            return ""
        name, colon, op, rest = p.groups()
        v = lookup(name, scope)
        if v:
            return rest if op == "+" else v
        if colon and op == "?":
            return "_"  # the shell stops here, so nothing runs on an empty value
        if colon and op in ("-", "=") and rest:
            return rest
        empty.append(name)
        return ""

    return EXPANSION.sub(one, word), empty


def literal(value, scope):
    """An assignment's value, or None when it holds anything the hook cannot see."""
    out, empty = expand(value, scope)
    return None if empty or "$" in out or "`" in value else out


def operands(head, argv):
    """The operands that are paths read from: every rm operand, every cp or rsync one but the last
    (the destination), or every one when cp names its target with -t."""
    args, target, opts, skip = [], False, True, False
    shorts, longs = SHORT_VALUE[head], LONG_VALUE[head]
    for a in argv[1:]:
        if skip:
            skip = False
        elif opts and a == "--":
            opts = False
        elif opts and a.startswith("--"):
            name = a.split("=", 1)[0]
            to = head == "cp" and len(name) > 2 and "--target-directory".startswith(name)
            target = target or to
            skip = "=" not in a and (to or name in longs)
        elif opts and a.startswith("-") and a != "-":
            i = next((i for i, ch in enumerate(a[1:], 1) if ch in shorts), None)
            if i is not None:
                target = target or (head == "cp" and a[i] == "t")
                skip = i == len(a) - 1
        else:
            args.append(a)
    return args if head == "rm" or target else args[:-1]


def root_reached(text):
    """The root dir text names, or None. A glob is what bash would expand it to."""
    if not text.startswith("/"):
        return None
    if glob.has_magic(text):
        return next((p for p in glob.glob(text) if p in roots()), None)
    p = "/" + os.path.normpath(text).lstrip("/")
    return p if p in roots() else None


def check(head, argv, scope):
    if head not in HEADS:
        return None
    for word in operands(head, argv):
        if "$" not in word:
            continue
        text, empty = expand(word, scope)
        path = empty and root_reached(text)
        if path:
            names = ", ".join(empty)
            first = next((n for n in empty if re.fullmatch(r"\w+", n)), "VAR")
            return MSG.format(head=head, word=word, path=path, names=names, fix="`${%s:?}`" % first)
    return None


def walk(cmd, scope):
    """The first refusal in cmd, its assignments tracked in order and scoped to subshells."""
    stack = []
    for seg in FORGE.segments(FORGE._strip_heredocs()(cmd)):
        if isinstance(seg, str):
            for ch in seg:
                if ch == "(":
                    stack.append(scope)
                    scope = dict(scope)
                elif ch == ")" and stack:
                    scope = stack.pop()
            continue
        argv, env = FORGE.unwrap(seg)
        if not argv:
            for k, v in env.items():
                scope[k] = literal(v, scope)
            continue
        head = os.path.basename(argv[0])
        r = None
        if head in DECLARE:
            for a in argv[1:]:
                k, eq, v = a.partition("=")
                if eq and k.isidentifier():
                    scope[k] = literal(v, scope)
        elif head in FORGE.SHELLS:
            c = next((j for j, a in enumerate(argv[1:], 1) if re.fullmatch(r"-[a-z]*c[a-z]*", a)), None)
            if c is not None and c + 1 < len(argv):
                child = dict(scope, **{k: literal(v, scope) for k, v in env.items()})
                r = walk(argv[c + 1], child)
        elif head == "eval":
            r = walk(" ".join(argv[1:]), scope)
        else:
            r = check(head, argv, scope)
        if r:
            return r
    return None


def decide(data):
    # gate: hook-empty-var-guard
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    cmd = hooklib.bash_command(data, ("cp", "rsync", "rm"))
    if cmd is None or "$" not in cmd or not re.search(r"(?<![\w.-])(cp|rsync|rm)(?![\w.-])", cmd):
        return None
    global FORGE
    FORGE = FORGE or hooklib.load("forge-guard")
    return walk(cmd, {})


if __name__ == "__main__":
    hooklib.run(decide)
