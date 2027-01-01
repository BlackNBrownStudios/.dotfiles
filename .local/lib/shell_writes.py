"""Which ~/.agent stores a shell file writes into, read from its text (agent-store-check --bash).

A write is a redirect, or a command of WRITE_CMDS, whose path starts at a store: `$(store_dir <name>)`
in either mode, `$(store_root)/<name>`, or a variable last assigned such a path (an `${X:-default}`
around it is looked through). The file is read top to bottom, so a variable set to another path stops
counting. Not followed: a path a function prints or takes as an argument, or one a sourced file sets.
"""
import re

SHEBANG_RE = re.compile(r"#!.*\b(ba|z|da|k)?sh\b|# shellcheck shell=")
ROOT = ""  # what a variable holding the stores' root resolves to: no store until a /<name> follows

NAME = r"([A-Za-z0-9_][A-Za-z0-9_.-]*)"
# A path's start: an opening quote, and the `${X:-` of an override with a default.
LEAD = r"""["']?(?:\$\{\w+:?[-=]["']?)?"""
DIR_RE = re.compile(LEAD + r"""\$\((?:[^\s()]*agent-core["']?\s+)?store[_ ]dir\s+["']?""" + NAME)
ROOT_RE = re.compile(LEAD + r"""\$\((?:[^\s()]*agent-core["']?\s+)?store[_ ]root\)""")
VAR_RE = re.compile(LEAD + r"\$(?:\{(\w+)\}?|(\w+))")
UNDER_ROOT_RE = re.compile(r"""["'}]*/""" + NAME)

# Each command and which of its operands it writes: all of them, or the last (the rest it reads).
WRITE_CMDS = {"mkdir": "all", "touch": "all", "rm": "all", "rmdir": "all", "tee": "all", "truncate": "all",
              "mv": "all", "sed": "all", "cp": "last", "ln": "last", "install": "last"}
EVENT_RE = re.compile(
    r"\blocal\s+(?P<local>\w+(?:\s+\w+)*)(?=\s*(?:;|$))"
    r"|(?<![\w$.{-])(?P<var>\w+)=(?!=)"
    r"|(?<![-=<>])(?P<redirect>>>?\|?)(?![&>(])\s*"
    r"|(?<![\w./$-])(?P<cmd>" + "|".join(WRITE_CMDS) + r")(?=\s)")
WORD_RE = re.compile(r"""\s*((?:"(?:\\.|[^"\\])*"|'[^']*'|\$\([^()]*\)|\\.|[^\s;|&()<>"'])+)""")


def is_shell(path):
    """Whether the file is a shell one, by its name or its first line."""
    if path.endswith((".sh", ".bash")):
        return True
    try:
        with open(path, encoding="utf-8") as f:
            return bool(SHEBANG_RE.match(f.readline()))
    except (OSError, UnicodeDecodeError):
        return False


def store_at(text, at, held):
    """The store the path at `text[at:]` is in: its name, ROOT for the stores' root itself, None for
    any other path. `held` maps a variable to the store it holds."""
    m = DIR_RE.match(text, at)
    if m:
        return m.group(1)
    m = ROOT_RE.match(text, at)
    store = ROOT if m else None
    if not m:
        m = VAR_RE.match(text, at)
        store = held.get(m.group(1) or m.group(2)) if m else None
    if store == ROOT:
        under = UNDER_ROOT_RE.match(text, m.end())
        return under.group(1) if under else ROOT
    return store


def operands(line, at, cmd):
    """The offsets in `line` of the operands the command ending at `at` writes."""
    words = []
    m = WORD_RE.match(line, at)
    while m:
        words.append((m.start(1), m.group(1)))
        m = WORD_RE.match(line, m.end())
    if cmd == "sed" and not any(re.match(r"-\w*i|--in-place", w) for _, w in words):
        return []
    paths = [i for i, w in words if not w.startswith("-")]
    return paths if WRITE_CMDS[cmd] == "all" else paths[-1:]


def store_writes(lines):
    """{store name: the first line that writes into it} for a shell file's code lines."""
    held, found = {}, {}
    for line in re.sub(r"\\\n\s*", " ", "\n".join(lines)).split("\n"):
        for m in EVENT_RE.finditer(line):
            if m["local"]:
                for v in m["local"].split():
                    held.pop(v, None)
                continue
            if m["var"]:
                held[m["var"]] = store_at(line, m.end(), held)
                continue
            for at in [m.end()] if m["redirect"] else operands(line, m.end(), m["cmd"]):
                store = store_at(line, at, held)
                if store:
                    found.setdefault(store, line.strip())
    return found
