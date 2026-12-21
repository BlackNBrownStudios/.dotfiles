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

For sh-fn and py-fn, a comment line (one that starts with # or //) or a .md file is no caller: a doc that
names a function does not run it. For rs-pub, test code is a #[cfg(test)] item (or one gated on test and a
feature), a file such an item declares (`#[cfg(test)] mod tests;`) and any path with a tests/ directory;
comments, string literals and use lines are no caller either. A bin or a src dir only a doc names is live:
a skill or a runbook that tells someone to run it is its caller. An inventory (tests/doc_inventory.py), a doc
section that lists files to give each a verdict, is not.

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

from doc_inventory import blank_inventory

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
RAW = re.compile(r'b?r(#*)"')
# A file whose inner attribute gates it on test is test code from its first line.
FILE_TEST = re.compile(r'^\s*#!\[\s*cfg\s*\((?:any\s*\()?\s*test\b', re.M)
USE = re.compile(r'\buse\s[^;]*;')
TEST_MOD = re.compile(r'\bmod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;')

KINDS = ("sh-fn", "rs-pub", "py-fn", "bin", "src-dir")
WHY = {
    "sh-fn": "defined in .local/lib, called nowhere outside tests/",
    "rs-pub": "a pub fn in a library crate, called nowhere outside test code",
    "py-fn": "a top-level def, called nowhere outside tests/",
    "bin": "in .local/bin, named by no other tracked file outside tests/",
    "src-dir": "in .local/src, named by no tracked file outside it and tests/",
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
    return text[:a] + re.sub(r'[^\n]', ' ', text[a:b]) + text[b:]


def rust_code(text):
    """(code, words): text with every comment and string or char literal blanked, which brace matching
    reads, and text with only its comments blanked, which callers are counted from. A name in a string is
    a caller: serde's `serialize_with = "crate::display::as_text_opt"` calls that fn."""
    out, kept = [], []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        two = text[i:i + 2]
        start = i
        if two == "//":
            i = text.find("\n", i)
            i = n if i < 0 else i
        elif two == "/*":
            depth, i = 1, i + 2
            while i < n and depth:
                if text.startswith("/*", i):
                    depth, i = depth + 1, i + 2
                elif text.startswith("*/", i):
                    depth, i = depth - 1, i + 2
                else:
                    i += 1
        elif (m := RAW.match(text, i)) and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            end = text.find('"' + m.group(1), m.end())
            i = n if end < 0 else end + 1 + len(m.group(1))
        elif c == '"':
            i += 1
            while i < n and text[i] != '"':
                i += 2 if text[i] == "\\" else 1
            i += 1
        elif c == "'" and i + 1 < n and text[i + 1] == "\\":
            end = text.find("'", i + 3)
            i = n if end < 0 else end + 1
        elif c == "'" and i + 2 < n and text[i + 2] == "'":
            i += 3
        else:
            out.append(c)
            kept.append(c)
            i += 1
            continue
        gone = re.sub(r'[^\n]', ' ', text[start:i])
        out.append(gone)
        kept.append(gone if c == "/" else text[start:i])
    return "".join(out), "".join(kept)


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
            depth, end = 0, brace
            while end < len(code):
                if code[end] == "{":
                    depth += 1
                elif code[end] == "}":
                    depth -= 1
                    if depth == 0:
                        break
                end += 1
            end += 1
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


def word_scan(sources):
    """sh-fn and py-fn: names defined in a lib or a module that no line outside tests/, a comment or a .md names."""
    sh, py, defs = {}, {}, Counter()
    lines_of = {}
    for base, rel, home in sources:
        if in_tests(rel) or rel.endswith(".md"):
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


def dead(root, callers=()):
    """{kind: {name: path}} for every kind. Items come from root's files; root's and each callers
    checkout's files can call them."""
    sources = [(root, f, True) for f in tracked(root)]
    sources += [(c, f, False) for c in callers for f in tracked(c)]
    sh, py = word_scan(sources)
    bins, dirs = name_scan(sources)
    return {"sh-fn": sh, "rs-pub": rust_scan(sources), "py-fn": py, "bin": bins, "src-dir": dirs}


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
