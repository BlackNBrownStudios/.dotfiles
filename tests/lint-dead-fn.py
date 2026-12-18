#!/usr/bin/env python3
"""A shell lib function nothing calls: tests/lint.sh rule 15.

    lint-dead-fn.py [--root DIR] [--baseline FILE] [--write-baseline]

A function defined in a tracked .local/lib/**/*.sh is dead when no tracked file outside tests/ names it
except where it is defined. A name in a comment line (one that starts with # or //) or a .md file is
no caller: a doc that names a function does not run it. Nothing failed when a lib function lost its last
caller, so each port step and refactor left its helpers behind (plan what-can-we-remove-buzzing-hopper,
ar-10441: ten were found at once).

Only this repo's tracked files are read, so a local run and CI agree. A function that only the private
repo, a dynamic name (fn_$verb) or a test gate calls, or that a port still needs, is a baseline line
(tests/dead-fn.baseline, '<name>  # <why>'). The baseline only shrinks: a line whose function is gone or
now has a caller fails too (delete it). --write-baseline prints the names the tree needs now.

The match is per name across the tree, not per call graph: a function called only by another dead
function looks alive until that one is deleted, and the next run then names it.
"""
import os
import re
import subprocess
import sys

DEF = re.compile(r'^\s*(?:function\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*\(\)')
WORD = re.compile(r'[A-Za-z_][A-Za-z0-9_]*')
COMMENT = re.compile(r'^\s*(?:#|//)')
# A backslash escape ends a word: $'\nwp_main' calls wp_main, not nwp_main.
ESCAPE = re.compile(r'\\.')


def tracked(root):
    out = subprocess.run(["git", "-C", root, "-c", "core.quotePath=false", "ls-files", "-z"],
                         capture_output=True, check=True).stdout
    return [p for p in out.decode().split("\0") if p]


def lib_or_caller_lines(root, rel):
    path = os.path.join(root, rel)
    if os.path.islink(path) or not os.path.isfile(path):
        return None
    with open(path, "rb") as f:
        data = f.read()
    if b"\0" in data[:8192]:
        return None
    return data.decode("utf-8", "replace").splitlines()


def is_lib(rel):
    return rel.startswith(".local/lib/") and rel.endswith(".sh")


def uncalled(root):
    """Sorted names defined in a lib that no line outside tests/, a comment or a .md names, bar its definitions."""
    files = tracked(root)
    defined = {}
    for rel in files:
        if is_lib(rel):
            for line in lib_or_caller_lines(root, rel) or []:
                m = DEF.match(line)
                if m:
                    defined.setdefault(m.group(1), 0)
    uses = dict.fromkeys(defined, 0)
    for rel in files:
        if rel.startswith("tests/") or rel.endswith(".md"):
            continue
        for line in lib_or_caller_lines(root, rel) or []:
            if COMMENT.match(line):
                continue
            m = DEF.match(line)
            for w in WORD.findall(ESCAPE.sub(' ', line)):
                if w in uses:
                    uses[w] += 1
            if m and m.group(1) in uses:
                uses[m.group(1)] -= 1
    return sorted(n for n, c in uses.items() if c <= 0), set(defined)


def load_baseline(path):
    names = []
    with open(path) as f:
        for line in f:
            s = line.split("#", 1)[0].strip()
            if s:
                names.append(s)
    return names


def main(argv):
    root = os.path.realpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    baseline = None
    write = False
    args = list(argv)
    while args:
        a = args.pop(0)
        if a in ("--root", "--baseline") and args:
            v = args.pop(0)
            if a == "--root":
                root = os.path.realpath(v)
            else:
                baseline = v
        elif a == "--write-baseline":
            write = True
        else:
            print(f"usage: lint-dead-fn.py [--root DIR] [--baseline FILE] [--write-baseline] (got {a})", file=sys.stderr)
            return 2
    baseline = baseline or os.path.join(root, "tests", "dead-fn.baseline")
    found, defined = uncalled(root)
    if write:
        print("\n".join(found))
        return 0
    base = load_baseline(baseline) if os.path.exists(baseline) else []
    allowed = set(base)
    bad = [f"{n}: defined in .local/lib, called nowhere outside tests/: delete it, or give it a caller"
           for n in found if n not in allowed]
    bad += [f"{n}: in {os.path.relpath(baseline, root)} but {'gone' if n not in defined else 'called now'}: delete its line"
            for n in sorted(allowed) if n not in found]
    for b in bad:
        print(b)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
