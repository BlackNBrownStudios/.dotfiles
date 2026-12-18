#!/usr/bin/env python3
"""A mktemp with no cleanup on a kill: tests/lint.sh rule 10.

A shell script that puts `$(mktemp ...)` in a variable must name that variable in a `trap` (or in a
function a `trap` calls), move the file into place with `mv` (the atomic-write pattern), or make it in a
directory the script owns (a template or -p under a variable other than TMPDIR or XDG_RUNTIME_DIR), or
open it with `exec` and `rm` it, so it has no name for the rest of the run (anon_file in agent-queue). A
trailing `rm` alone is not enough: a run that a timeout, a systemd stop or oomd ends skips it, and where
/tmp is tmpfs every leaked file holds RAM for good. razer-laptop's user slice took 21 OOM kills from
2026-12-11 to 12-17 while 5,518 leaked tmp.* files held 8 to 10.6 GiB of it (ar-10135). The house fix
for a fleet tool: scratch_mktemp, under the process's SCRATCH dir (.local/lib/scratch.sh); with no
SCRATCH it fails rather than make a bare temp, so this lint passes it unread.

The check is per file, not per function: a variable is clean when any trap line in the file names it,
or names a function whose body names it, or when an `mv` takes it as its source. That keeps the match
simple and its false positives near zero; a file that reuses one name across functions can hide a
second site, which a review catches.

Usage: lint-mktemp.py FILE...   (prints file:line: var per offender; exit 1 when any)
"""
import re
import sys

ASSIGN = re.compile(r'(?:^|[\s;&|(])(?:local\s+|declare\s+-?\w*\s+|export\s+|readonly\s+)?'
                    r'([A-Za-z_][A-Za-z0-9_]*)="?\$\(\s*mktemp\b([^)]*)\)')
# A temp in a directory the script names ("$dir/x.XXXXXX", "$2/src.XXXXXX", -p "$SCRATCH") lives and dies with that
# directory; the system temp dir (no dir, -t, /tmp, $TMPDIR) and $XDG_RUNTIME_DIR, both tmpfs, are nobody's.
VARREF = r'"?\$\{?(?!(?:TMPDIR|XDG_RUNTIME_DIR)\b)(?:[A-Za-z_][A-Za-z0-9_]*|[0-9])'
OWNED_DIR = re.compile(r'(?:^|\s)(?:(?:-p\s*|--tmpdir=)' + VARREF + '|' + VARREF + r'[^/\s]*/)')
TRAP = re.compile(r'(?:^|[\s;&|({])trap\s')
FUNC = re.compile(r'^(\s*)(?:function\s+)?([A-Za-z_][A-Za-z0-9_:-]*)\s*\(\)\s*\{?')


def names(text, var):
    return re.search(r'\$\{?' + re.escape(var) + r'(?![A-Za-z0-9_])', text) is not None


def func_bodies(lines):
    """name -> body text, from the def line to the first line at its indent that closes it."""
    out = {}
    for i, line in enumerate(lines):
        m = FUNC.match(line)
        if not m:
            continue
        indent, name = m.group(1), m.group(2)
        if line.rstrip().endswith('}') and '{' in line:
            out[name] = line
            continue
        body = [line]
        for nxt in lines[i + 1:]:
            body.append(nxt)
            if re.match(re.escape(indent) + r'\}', nxt):
                break
        out[name] = '\n'.join(body)
    return out


def unowned_temps(path):
    try:
        with open(path, encoding='utf-8', errors='replace') as fh:
            lines = fh.read().split('\n')
    except OSError:
        return []
    code = [l for l in lines if not l.lstrip().startswith('#')]
    traps = [l for l in code if TRAP.search(l)]
    bodies = func_bodies(lines)
    trap_funcs = {n for n in bodies for t in traps if re.search(r'(?<![A-Za-z0-9_])' + re.escape(n) + r'(?![A-Za-z0-9_-])', t)}
    hits = []
    for no, line in enumerate(lines, 1):
        if line.lstrip().startswith('#'):
            continue
        for m in ASSIGN.finditer(line):
            var = m.group(1)
            if OWNED_DIR.search(m.group(2)):
                continue
            if any(names(t, var) for t in traps):
                continue
            if any(names(bodies[f], var) for f in trap_funcs):
                continue
            mv = re.compile(r'(?:^|[\s;&|({])mv\s+(?:-\S+\s+)*(?:--\s+)?"?\$\{?' + re.escape(var) + r'\}?"?\s')
            if any(mv.search(l) for l in code):
                continue
            opened = re.compile(r'(?:^|[\s;&|({"])exec\s.*[<>]\s*\\?"?\\?\$\{?' + re.escape(var) + r'(?![A-Za-z0-9_])')
            if any(opened.search(l) for l in code) and any(re.search(r'(?:^|[\s;&|({])rm\s', l) and names(l, var) for l in code):
                continue
            hits.append(f'{path}:{no}: {var}')
    return hits


def main(argv):
    hits = [h for f in argv for h in unowned_temps(f)]
    for h in hits:
        print(h)
    return 1 if hits else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
