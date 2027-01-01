#!/usr/bin/env python3
"""Dead code no compiler reports: tests/lint.sh rule 15, this repo's knip.

    lint-dead-code.py [--root DIR] [--callers DIR]... [--baseline FILE] [--write-baseline]

rustc already fails a Rust crate on what it can see (dead_code, and the unused_crate_dependencies and
dead_code_pub_in_binary each crate root turns on, through tests/rust.sh's clippy -D warnings). This lint
covers the rest, one kind per line of output:

  sh-fn    a function in a tracked .local/lib/**/*.sh that no file outside tests/ names.
  rs-pub   a pub fn in a library crate (a .local/src crate with src/lib.rs) that no .rs file names outside
           test code. Crates build apart, so rustc counts every pub item of a library as used.
  py-fn    a top-level public def in a tracked .py outside tests that no file outside tests/ names.
  bin      a .local/bin file that no other tracked file outside tests/ names, docs included.
  src-dir  a .local/src/<dir> that no tracked file outside it and tests/ names.
  verb     an `agent-core <group> <verb>` or a `fleet-bench store <op>` that no tracked file calls, tests included:
           named agent-core:<group>:<verb> or fleet-bench:store:<op>.

For sh-fn and py-fn, a comment line (one that starts with # or //), a .md file or the Owners rows
(.config/fact-owners/owners.json, which name each writer to check it) is no caller: a doc that names a
function does not run it. For rs-pub, test code is a #[cfg(test)] item (or one gated on test and a
feature), a file such an item declares (`#[cfg(test)] mod tests;`) and any path with a tests/ directory;
comments, string literals and use lines are no caller either. A bin or a src dir only a doc names is live:
a skill or a runbook that tells someone to run it is its caller. An inventory (tests/doc_inventory.py), a doc
section that lists files to give each a verdict, is not. A verb is read from the match arms that answer it, and
its callers are the lines that put its group (or a shell function that forwards to the group with "$@") right
before it: a command line, an argv list, a skill's command. A comment, the group's own module and the dispatch's unit tests are no
caller. A bats case is one: it is how the suite reaches what the verb runs.

Only tracked files are read, so a local run and CI agree. Each --callers DIR is another checkout whose tracked
files count as callers and define nothing: the private repo's CI passes a public main checkout, because the
public tree runs much of what the private one defines. What a reader here cannot see, a
caller in the private repo, a dynamic name (fn_$verb), a test gate that compares a port, a tool the human
runs by hand, is a baseline line (tests/dead-code.baseline, '<kind> <name>  # <why>'). The baseline only
shrinks: a line whose item is gone or now has a caller fails too (delete it). --write-baseline prints the
lines the tree needs now.

The match is per name across the tree, not per call graph: an item called only by another dead item looks
alive until that one is deleted, and the next run then names it. A name shared with a live item elsewhere
also reads as called.
"""
import os
import re
import subprocess
import sys
from collections import Counter

sys.path.insert(0, os.path.dirname(os.path.realpath(__file__)))  # python3 -I drops the script dir
from rust_text import rust_code  # noqa: E402  (tests/rust_text.py, beside this script)
from doc_inventory import blank_inventory  # noqa: E402  (tests/doc_inventory.py)

# A body brace or paren after the () marks a definition: a bare `cleanup()` call line in Python or awk is a caller.
SH_DEF = re.compile(r'^\s*(?:function\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*\(\)\s*[{(]')
PY_DEF = re.compile(r'^def\s+([A-Za-z][A-Za-z0-9_]*)\s*\(')
RS_DEF = re.compile(r'\bpub\s+(?:(?:const|async|unsafe|extern)\s+)*fn\s+([A-Za-z_][A-Za-z0-9_]*)')
WORD = re.compile(r'[A-Za-z_][A-Za-z0-9_]*')
# A bin or dir name: dashes and dots inside a name, never at either end.
NAME = re.compile(r'[A-Za-z0-9_](?:[A-Za-z0-9_.-]*[A-Za-z0-9_])?')
COMMENT = re.compile(r'^\s*(?:#|//)')
# A backslash escape ends a word: $'\nwp_main' calls wp_main, not nwp_main.
ESCAPE = re.compile(r'\\.')
CFG = re.compile(r'#\s*\[\s*cfg\s*\(([^\]]*)\)\s*\]')
BRACE = re.compile(r"[{}]")
NOT_NL = re.compile(r"[^\n]")
# A file whose inner attribute gates it on test is test code from its first line.
FILE_TEST = re.compile(r'^\s*#!\[\s*cfg\s*\((?:any\s*\()?\s*test\b', re.M)
USE = re.compile(r'\buse\s[^;]*;')
TEST_MOD = re.compile(r'\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;')
INLINE_MOD = re.compile(r'\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*\{')

KINDS = ("sh-fn", "rs-pub", "py-fn", "bin", "src-dir", "verb")
WHY = {
    "sh-fn": "defined in .local/lib, called nowhere outside tests/",
    "rs-pub": "a pub fn in a library crate, called nowhere outside test code",
    "py-fn": "a top-level def, called nowhere outside tests/",
    "bin": "in .local/bin, named by no other tracked file outside tests/",
    "src-dir": "in .local/src, named by no tracked file outside it and tests/",
    "verb": "a CLI verb no tracked file calls",
}


def tracked(root):
    out = subprocess.run(["git", "-C", root, "-c", "core.quotePath=false", "ls-files", "-z"],
                         capture_output=True, check=True).stdout
    return [p for p in out.decode().split("\0") if p]


def read_text(root, rel):
    path = os.path.join(root, rel)
    if os.path.islink(path) or not os.path.isfile(path):
        return None
    with open(path, "rb") as f:
        data = f.read()
    if b"\0" in data[:8192]:
        return None
    return data.decode("utf-8", "replace")


def in_tests(rel):
    return rel.startswith("tests/") or "/tests/" in rel


def blank(text, a, b):
    """text with [a, b) turned to spaces, its newlines kept, so every offset and line stays where it was."""
    return text[:a] + NOT_NL.sub(' ', text[a:b]) + text[b:]


def strip_test_items(code, words):
    """code and words with each item gated on test blanked, and the names of the module files such an item
    declares. Spans are found in code, where no brace hides in a string, and blanked in both."""
    mods = []
    pos = 0
    while m := CFG.search(code, pos):
        inner = m.group(1)
        if not re.search(r'\btest\b', inner) or re.search(r'\bnot\s*\(\s*test\b', inner):
            pos = m.end()
            continue
        i = m.end()
        semi, brace = code.find(";", i), code.find("{", i)
        if brace < 0 or 0 <= semi < brace:
            end = len(code) if semi < 0 else semi + 1
            if mm := TEST_MOD.search(code, i, end):
                mods.append(mm.group(1))
        else:
            depth, end = 0, len(code)
            for br in BRACE.finditer(code, brace):  # brace to brace, not byte to byte (ar-12203)
                depth += 1 if br.group() == "{" else -1
                if depth == 0:
                    end = br.start()
                    break
            end += 1
            # An inline gated module's `mod x;` lines load <module>/x, test code too (fleet-base's test_util).
            if mb := INLINE_MOD.match(code, i, brace + 1):
                mods += [f"{mb.group(1)}/{n}" for n in TEST_MOD.findall(code, brace, end)]
        code, words = blank(code, m.start(), end), blank(words, m.start(), end)
        pos = m.start()
    return code, words, mods


def test_module_paths(rel, mods):
    """The files and dirs a test-gated `mod name;` in rel loads, by Rust's module path rule."""
    d, base = os.path.split(rel)
    if base not in ("lib.rs", "main.rs", "mod.rs"):
        d = os.path.join(d, base[:-3])
    return [os.path.join(d, name) for name in mods]


def rust_scan(sources):
    """Library pub fn names with no caller outside test code, with where each is defined."""
    rs = [(b, f, home) for b, f, home in sources
          if f.endswith(".rs") and f.startswith(".local/src/") and not in_tests(f)]
    libs = {f[:-len("src/lib.rs")] for _, f, home in rs if home and f.endswith("/src/lib.rs")}
    code, skip = {}, []
    for base, rel, home in rs:
        text = read_text(base, rel)
        if text is None:
            continue
        if FILE_TEST.search(text):
            continue
        c, w, mods = strip_test_items(*rust_code(text))
        for m in USE.finditer(c):
            w = blank(w, m.start(), m.end())
        code[(base, rel, home)] = (c, w)
        skip += [(base, p) for p in test_module_paths(rel, mods)]
    for key in list(code):
        if any(key[0] == b and (key[1] == p + ".rs" or key[1].startswith(p + "/")) for b, p in skip):
            del code[key]
    defs, where = Counter(), {}
    for (_, rel, home), (c, _) in code.items():
        if not home:
            continue
        crate = next((lib for lib in libs if rel.startswith(lib + "src/")), None)
        if crate is None or rel == crate + "src/main.rs" or rel.startswith(crate + "src/bin/"):
            continue
        for m in RS_DEF.finditer(c):
            defs[m.group(1)] += 1
            where.setdefault(m.group(1), rel)
    uses = Counter()
    for _, words in code.values():
        for w in WORD.findall(words):
            if w in defs:
                uses[w] += 1
    return {n: where[n] for n in defs if uses[n] <= defs[n]}


# Data files that name functions without calling them, read as a .md is (no caller for sh-fn and py-fn).
NAMES_ONLY = {".config/fact-owners/owners.json"}


def word_scan(sources):
    """sh-fn and py-fn: names defined in a lib or a module that no line outside tests/, a comment or a .md names."""
    sh, py, defs = {}, {}, Counter()
    lines_of = {}
    for base, rel, home in sources:
        if in_tests(rel) or rel.endswith(".md") or rel in NAMES_ONLY:
            continue
        text = read_text(base, rel)
        if text is None:
            continue
        lines_of[(base, rel)] = text.splitlines()
        is_lib = home and rel.startswith(".local/lib/") and rel.endswith(".sh")
        is_py = home and rel.endswith(".py") and not os.path.basename(rel).startswith("test_")
        for line in lines_of[(base, rel)]:
            if is_lib and (m := SH_DEF.match(line)):
                sh.setdefault(m.group(1), rel)
            if is_py and (m := PY_DEF.match(line)):
                py.setdefault(m.group(1), rel)
                defs[m.group(1)] += 1
    uses = Counter()
    for lines in lines_of.values():
        for line in lines:
            if COMMENT.match(line):
                continue
            m = SH_DEF.match(line)
            if m:
                defs[m.group(1)] += 1
            for w in WORD.findall(ESCAPE.sub(' ', line)):
                uses[w] += 1
    dead_sh = {n: p for n, p in sh.items() if uses[n] <= defs[n]}
    dead_py = {n: p for n, p in py.items() if uses[n] <= defs[n]}
    return dead_sh, dead_py


def name_scan(sources):
    """bin and src-dir: names under .local/bin and .local/src that no other tracked file names."""
    files = [f for _, f, home in sources if home]
    bins = {f[len(".local/bin/"):]: f for f in files if f.startswith(".local/bin/") and f.count("/") == 2}
    dirs = {f.split("/")[2] for f in files if f.startswith(".local/src/") and f.count("/") >= 3}
    want = set(bins) | dirs
    named_bin, named_dir = set(), set()
    for base, rel, home in sources:
        if in_tests(rel):
            continue
        text = read_text(base, rel)
        if text is None:
            continue
        if rel.endswith(".md"):
            text = blank_inventory(text)
        own_dir = rel.split("/")[2] if home and rel.startswith(".local/src/") and rel.count("/") >= 3 else None
        if not home:
            rel = None
        names = set(NAME.findall(text))
        names |= {w.split(".", 1)[0] for w in names if "." in w}
        for w in names & want:
            if w in bins and bins[w] != rel:
                named_bin.add(w)
            if w in dirs and w != own_dir:
                named_dir.add(w)
    return ({n: p for n, p in bins.items() if n not in named_bin},
            {n: ".local/src/" + n for n in dirs if n not in named_dir})


FLEET = ".local/src/fleet/src/"
CORE = FLEET + "core_cli/"
# The groups of agent-core, each with the core_cli module that answers it.
GROUP = re.compile(r'^\s*"([a-z][a-z0-9-]*)" => (\w+)::(\w+)\(rest\)', re.M)
# A group whose verbs another file matches, for its Rust callers too: there the literal is a caller.
VERBS_IN = {"forge": FLEET + "forge_pr/mod.rs"}
BENCH = (FLEET + "bench/", FLEET + "triage/")
MATCH = re.compile(r'\bmatch\s+([^{;]*?)\s*\{')
LET = re.compile(r'\blet\s+([^=;{]*)=')
OPS = re.compile(r'\bconst OPS: [^=]*= \[[^\]]*\]')
OP_TEST = re.compile(r'\bc\.op == "([a-z][a-z0-9-]*)"')
# A pattern's leading literals: `["a", x]`, `("a" | "b", [x])`, `Some(("a", rest))`, `"a" | "b"`.
LEAD = re.compile(r'[\s\[(]*(?:Some\(\()?((?:"[a-z][a-z0-9-]*"[\s|]*)+)')
LITERAL = re.compile(r'"([a-z][a-z0-9-]*)"')
# A shell line that forwards its arguments, or its first, to a group: the function around it stands for the group.
FORWARD = re.compile(r'(?:^|[\s"(])([A-Za-z_][A-Za-z0-9_-]*) "\$[@1]"')
# What may stand between a group and its verb: quotes, commas and brackets of an argv list, a line continuation.
GAP = r'[\s"\'`,\[\]()&\\]+'


def arms(code, start):
    """(start, end) of each arm's pattern in the match block that opens before start; code has no strings."""
    i, at, depth = start, start, 0
    while i < len(code):
        c = code[i]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth < 0:
                return
        elif depth == 0 and code.startswith("=>", i):
            yield at, i
            i += 2
            while i < len(code) and code[i].isspace():
                i += 1
            block = code[i:i + 1] == "{"
            while i < len(code):  # the body: a block to its brace, an expression to its comma
                c = code[i]
                if c in "([{":
                    depth += 1
                elif c in ")]}":
                    depth -= 1
                    if depth < 0:
                        return
                    if depth == 0 and block:
                        break
                elif c == "," and depth == 0:
                    break
                i += 1
            at = i + 1
        i += 1


def in_module(rel, mod):
    return rel in (mod, mod + ".rs", mod + "/mod.rs")


def lead_names(pattern):
    m = LEAD.match(pattern)
    return LITERAL.findall(m.group(1)) if m else []


def verb_scan(sources):
    """The agent-core verbs and fleet-bench store ops no tracked file calls, with where each is matched."""
    texts = {(b, f, home): t for b, f, home in sources if (t := read_text(b, f)) is not None}
    groups = {g: (VERBS_IN.get(g, CORE + mod), fn) for (_, f, home), t in texts.items()
              if home and f == CORE + "mod.rs" for g, mod, fn in GROUP.findall(t)}
    verbs, ops, uses = {}, {}, set()
    for (_, rel, home), text in texts.items():
        if not (home and rel.endswith(".rs") and rel.startswith(FLEET)):
            continue
        mine = {g: fn for g, (mod, fn) in groups.items() if in_module(rel, mod)}
        code, words, _ = strip_test_items(*rust_code(text))
        for g, fn in mine.items():
            a, b = 0, len(code)
            if len(mine) > 1:  # one file answers two groups, each in its own fn
                a = code.index(f"fn {fn}(")
                b = code.index("\n}", a)
            found = [words[x:y] for m in MATCH.finditer(code, a, b) for x, y in arms(code, m.end())]
            found += [m.group(1) for m in LET.finditer(words, a, b)]
            for name in (n for p in found for n in lead_names(p)):
                verbs.setdefault((g, name), rel)
        if rel.startswith(BENCH):
            spans = [(a, b) for m in MATCH.finditer(code) if m.group(1).startswith("c.op")
                     for a, b in arms(code, m.end())]
            named = [n for a, b in spans for n in lead_names(words[a:b])] + OP_TEST.findall(words)
            for n in named:
                ops.setdefault(n, rel)
            for a, b in spans:
                words = blank(words, a, b)
            words = OP_TEST.sub(" ", OPS.sub(" ", words))
        if rel not in VERBS_IN.values():
            uses.update(LITERAL.findall(words))
    names = {g: g for g in groups} | {"store": "store"}
    forwards = []
    for (_, rel, _), text in texts.items():
        if rel.endswith((".md", ".rs", ".py")):
            continue
        fn = None
        for line in text.splitlines():
            if m := SH_DEF.match(line):
                fn = m.group(1)
            if fn and not COMMENT.match(line):
                forwards += [(fn, to) for to in FORWARD.findall(line)]
    while more := {fn: names[to] for fn, to in forwards if to in names and fn not in names}:
        names |= more  # a helper may forward to a helper
    any_name = "|".join(sorted(map(re.escape, names), key=len, reverse=True))
    call = re.compile(rf'(?<![\w-])({any_name})(?={GAP}([a-z][a-z0-9-]*)(?![\w-]))')
    called = set()
    for (_, rel, home), text in texts.items():
        if home and rel == CORE + "mod.rs":
            continue
        if rel.endswith(".rs"):
            text = rust_code(text)[1]
        elif not rel.endswith(".md"):
            text = "\n".join("" if COMMENT.match(line) else line for line in text.splitlines())
        for m in call.finditer(text):
            g = names[m.group(1)]
            if g == "store" or not (home and in_module(rel, groups[g][0])):
                called.add((g, m.group(2)))
    dead_verbs = {f"agent-core:{g}:{v}": rel for (g, v), rel in verbs.items()
                  if (g, v) not in called and not (g in VERBS_IN and v in uses)}
    dead_ops = {f"fleet-bench:store:{o}": rel for o, rel in ops.items()
                if o not in uses and ("store", o) not in called}
    return dead_verbs | dead_ops


def dead(root, callers=()):
    """{kind: {name: path}} for every kind. Items come from root's files; root's and each callers
    checkout's files can call them."""
    sources = [(root, f, True) for f in tracked(root)]
    sources += [(c, f, False) for c in callers for f in tracked(c)]
    sh, py = word_scan(sources)
    bins, dirs = name_scan(sources)
    return {"sh-fn": sh, "rs-pub": rust_scan(sources), "py-fn": py, "bin": bins, "src-dir": dirs,
            "verb": verb_scan(sources)}


def load_baseline(path):
    keys = []
    with open(path) as f:
        for n, line in enumerate(f, 1):
            s = line.split("#", 1)[0].split()
            if not s:
                continue
            if len(s) != 2 or s[0] not in KINDS:
                raise SystemExit(f"{path}:{n}: want '<kind> <name>  # why', kind one of {', '.join(KINDS)}")
            keys.append((s[0], s[1]))
    return keys


def main(argv):
    root = os.path.realpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    baseline = None
    write = False
    callers = []
    args = list(argv)
    while args:
        a = args.pop(0)
        if a in ("--root", "--baseline", "--callers") and args:
            v = args.pop(0)
            if a == "--root":
                root = os.path.realpath(v)
            elif a == "--callers":
                callers.append(os.path.realpath(v))
            else:
                baseline = v
        elif a == "--write-baseline":
            write = True
        else:
            print(f"usage: lint-dead-code.py [--root DIR] [--callers DIR]... [--baseline FILE] [--write-baseline] (got {a})",
                  file=sys.stderr)
            return 2
    baseline = baseline or os.path.join(root, "tests", "dead-code.baseline")
    found = dead(root, callers)
    if write:
        for kind in KINDS:
            for name in sorted(found[kind]):
                print(f"{kind} {name}")
        return 0
    allowed = set(load_baseline(baseline)) if os.path.exists(baseline) else set()
    bad = [f"{kind} {name}: {WHY[kind]} ({path}): delete it, or give it a caller"
           for kind in KINDS for name, path in sorted(found[kind].items()) if (kind, name) not in allowed]
    base = os.path.relpath(baseline, root)
    bad += [f"{kind} {name}: in {base} but no longer dead: delete its line"
            for kind, name in sorted(allowed) if name not in found[kind]]
    for b in bad:
        print(b)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
