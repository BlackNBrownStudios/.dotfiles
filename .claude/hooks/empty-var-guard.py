#!/usr/bin/env python3
"""PreToolUse(Bash) guard: a cp, rsync or rm path may not reach / through an empty variable.

2026-12-17 13:42, hp-victus, session 00b50d62 ran `Q=$(store_dir queue 2>/dev/null || echo); cp -r
"$Q"/. "$T"/` with store_dir undefined in that shell, so Q was empty and the source was `/.`: it
copied the root filesystem (8 GiB) into /tmp and systemd-oomd killed four other sessions (ar-10211).

Denied: a cp or rsync source (every operand but the last, or every one with cp -t), or any rm
operand, that holds a variable expansion and is / or what `/*` expands to (scratch-rm-guard's
roots) once each expansion the hook cannot see as set and non-empty is read as empty. A value
counts as seen when the command assigns it a literal earlier (`Q=/x; ...`, `export Q=/x`, scoped to
a subshell), names it as a `for` variable, the shell sets it ($$, $#, $RANDOM) or this hook's
environment, which the Bash tool's shell inherits, holds it. A `read` variable is not seen: a blank
line sets it empty. A $(...) or backtick output is unknown, so it reads as empty too. `${Q:?}` (the
shell stops on an empty Q) and `${Q:-word}` with a word pass, and a word that only lands on / through
a variable set to / is scratch-rm-guard's. Walked like forge-guard (wrappers, `bash -c`, `eval`,
a heredoc a shell reads, ssh), with substituted commands read as code. Not covered: find -exec, a path built in a
script file. Fail-open: any error allows the command.
"""
import glob
import os
import re

import hooklib

HEADS = {"cp", "rsync", "rm"}
# Set by the shell itself and never empty, so not in this hook's environment: $$, $#, $RANDOM, ...
SHELL_SET = {"$", "#", "?", "-", "0", "RANDOM", "BASHPID", "PPID", "UID", "EUID", "SECONDS", "EPOCHSECONDS",
             "EPOCHREALTIME", "LINENO", "HOSTNAME", "HOSTTYPE", "OSTYPE", "MACHTYPE", "BASH", "BASH_VERSION"}
CMDSUB = "__cmdsub__"  # the word a $(...) or backtick substitution stands as: its output is unknown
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
SCRATCH = []  # scratch-rm-guard, loaded on first need: its roots() is what `/*` expands to


def lookup(name, scope):
    """name's value: an assignment the walk saw, else the environment; None when unknown."""
    if name in scope:
        return scope[name]
    return "1" if name in SHELL_SET else os.environ.get(name)


def flatten(cmd):
    """(cmd with each $(...) and backtick substitution as the word $__cmdsub__ and each $((...)) as 1,
    the substituted commands). Unflattened, the walker splits an unquoted `$(f)/.` at its paren."""
    out, inner, i, dq = [], [], 0, False
    while i < len(cmd):
        ch = cmd[i]
        if ch == "\\" or (ch == "'" and not dq):  # an escaped char, or single-quoted text: literal
            j = i + 2 if ch == "\\" else cmd.find("'", i + 1) + 1 or len(cmd)
            out.append(cmd[i:j])
            i = j
            continue
        if ch == '"':
            dq = not dq
        if cmd.startswith("$(", i) or ch == "`":
            arith = cmd.startswith("$((", i)
            if cmd[i] == "`":
                j = cmd.find("`", i + 1)
                j = len(cmd) if j < 0 else j
                body, i = cmd[i + 1:j], j + 1
            else:
                depth, j = 0, i + 1
                while j < len(cmd):
                    depth += {"(": 1, ")": -1}.get(cmd[j], 0)
                    if depth == 0:
                        break
                    j += 1
                body, i = cmd[i + 2:j], j + 1
            if not arith:
                inner.append(body)
            out.append("1" if arith else "$" + CMDSUB)
            continue
        out.append(cmd[i])
        i += 1
    return "".join(out), inner


def expand(word, scope):
    """(word with every expansion replaced, the names read as empty). An expansion the hook cannot
    see as set and non-empty is read as empty: the case that turns `$Q/.` into `/.`."""
    empty = []

    def one(m):
        if m.group(1) is None:
            name = m.group(2)
            if name is None:  # $(...): its output is unknown
                empty.append(CMDSUB)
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


def assigned_value(value, scope):
    """An assignment's value, or None when it holds anything the hook cannot see."""
    out, empty = expand(value, scope)
    return None if empty or "$" in out or "`" in value else out


def read_paths(head, argv):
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
    if not SCRATCH:
        SCRATCH.append(hooklib.load("scratch-rm-guard"))
    roots = SCRATCH[0].roots()
    if glob.has_magic(text):
        return next((p for p in glob.glob(text) if p in roots), None)
    p = "/" + os.path.normpath(text).lstrip("/")
    return p if p in roots else None


def refusal(head, argv, scope):
    if head not in HEADS:
        return None
    for word in read_paths(head, argv):
        if "$" not in word:
            continue
        text, empty = expand(word, scope)
        path = empty and root_reached(text)
        if path:
            names = ", ".join("the $(...) output" if n == CMDSUB else n for n in dict.fromkeys(empty))
            first = next((n for n in empty if re.fullmatch(r"\w+", n) and n != CMDSUB), None)
            fix = "`${%s:?}`" % first if first else "`X=$(...)` then `${X:?}`"
            return MSG.format(head=head, word=word.replace("$" + CMDSUB, "$(...)"), path=path, names=names, fix=fix)
    return None


def first_refusal(cmd, scope, stdin=None):
    """The first refusal in cmd, its assignments tracked in order and scoped to subshells. stdin is what
    the shell that runs cmd reads."""
    stack = []
    cmd, subs = flatten(FORGE.heredocs(cmd))
    for sub in subs:
        r = first_refusal(sub, dict(scope))
        if r:
            return r
    for seg in FORGE.segments(cmd, stdin=stdin):
        if isinstance(seg, str):
            for ch in seg:
                if ch == "(":
                    stack.append(scope)
                    scope = dict(scope)
                elif ch == ")" and stack:
                    scope = stack.pop()
            continue
        argv, env, _ = FORGE.unwrap(seg)
        if not argv:
            for k, v in env.items():
                scope[k] = assigned_value(v, scope)
            continue
        head = os.path.basename(argv[0])
        r = None
        if head == "for" and len(argv) > 2 and argv[2] == "in":
            # each item is a word of the list after splitting, so never empty unless written as ""
            scope[argv[1]] = None if "" in argv[3:] else "_"
        elif head in DECLARE:
            for a in argv[1:]:
                k, eq, v = a.partition("=")
                if eq and k.isidentifier():
                    scope[k] = assigned_value(v, scope)
        elif inner := FORGE.nested(argv):
            # eval runs in this shell, so what it sets stays; any other shell gets a copy
            child = scope if head == "eval" else dict(scope, **{k: assigned_value(v, scope) for k, v in env.items()})
            try:
                r = first_refusal(inner[0], child, inner[1])
            except ValueError:  # an unbalanced quote stops that shell, not the commands after it
                pass
        else:
            r = refusal(head, argv, scope)
        if r:
            return r
    return None


def decide(data):
    # gate: hook-empty-var-guard
    """The deny reason for one PreToolUse payload, or None. walker-guards.py calls this."""
    cmd = hooklib.bash_command(data, ("cp", "rsync", "rm"))
    if cmd is None or not ("$" in cmd or "`" in cmd) or not re.search(r"(?<![\w.-])(cp|rsync|rm)(?![\w.-])", cmd):
        return None
    global FORGE
    FORGE = FORGE or hooklib.load("forge-guard")
    return first_refusal(cmd, {})


if __name__ == "__main__":
    hooklib.run(decide)
