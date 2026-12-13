#!/usr/bin/env python3
"""split-bats.py - split a slow bats file into parts of about TARGET seconds by its per-test JUnit times.

  tests/split-bats.py <file.bats> <junit dir> --run <run id> --item <id> [--target 100] [--dry-run]

<junit dir> holds a CI run's JUnit reports (gh run download <run id> -p 'junit-unit-*' -D <dir>), searched
recursively; <run id> and <item> go into each new part's header. The file keeps its first tests and each new part,
<family>_partN.bats with N past the family's highest part, takes the next contiguous run of tests, so the source's
diff is only deletions and every @test moves with the comment above it unchanged. The parts are as even as order
allows (the largest part as small as it can be). Each new part declares its seconds (`# shard-seconds: N`), which
tests/shard.sh reads until main's table lists it; a declaration the source has is re-estimated from the tests it keeps
(once the table lists the source, delete it: shard.sh says so). A workflow that names the source by path (a job that
runs or filters its tests) is named on stderr, since the tests it wants may have moved to a part.

The file's header is its lines up to its last `load` or `bats_require_minimum_version` line; each part copies its
load lines. A helper the file defines elsewhere (a function or any other top-level line, with the comments above it)
moves to a new <family>.bash, which every part loads, so no part misses it; with a .bash of that name already there it
stops. A test the JUnit does not list (run in another job, such as the notes cases) weighs 0 s and is named on stderr.

Why: the unit tier's files over SHARD_POOL_SECONDS pin hosted shards (tests/shard.sh --matrix, the floor), and
these splits were done by hand each time (ar-6542, ar-8050, ar-8405, ar-8486, ar-9351).
"""
import argparse
import glob
import math
import os
import re
import sys
import xml.etree.ElementTree as ET

TEST = re.compile(r'^@test\s+(?:"((?:[^"\\]|\\.)*)"|\'([^\']*)\')\s*\{')
HEADER_CODE = re.compile(r'^(load |bats_require_minimum_version )')
DECL = re.compile(r'^# shard-seconds: ')
PART = re.compile(r'^(.*)_part(\d+)$')
FUNC = re.compile(r'^[A-Za-z_][\w-]*\s*\(\)\s*\{')
ASSIGN = re.compile(r'^(export |readonly |declare [-\w]+ )?[A-Za-z_]\w*=')


def die(msg):
    sys.exit(f"split-bats: {msg}")


def junit_times(junit_dir, base):
    times = {}
    for path in glob.glob(os.path.join(junit_dir, '**', '*.xml'), recursive=True):
        for suite in ET.parse(path).getroot().iter('testsuite'):
            if os.path.basename(suite.get('name', '')) != base:
                continue
            for case in suite.iter('testcase'):
                times[case.get('name')] = float(case.get('time') or 0)
    return times


def decl(secs, run):
    return f"# shard-seconds: {math.ceil(secs)} (main run {run}'s per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)\n"


def workflow_refs(path):
    """-> the workflow files under the repo's .github/workflows that name this file by its path"""
    top = os.path.dirname(os.path.abspath(path))
    while top != os.path.dirname(top) and not os.path.isdir(os.path.join(top, '.github', 'workflows')):
        top = os.path.dirname(top)
    rel = os.path.relpath(os.path.abspath(path), os.path.join(top, 'tests'))
    hits = []
    for wf in glob.glob(os.path.join(top, '.github', 'workflows', '*.y*ml')):
        with open(wf) as f:
            if rel in f.read():
                hits.append(wf)
    return hits


def close(lines, i, path):
    """-> the index of the column-0 `}` that ends the block opened at line i"""
    end = next((j for j in range(i + 1, len(lines)) if lines[j].rstrip() == '}'), None)
    if end is None or any(TEST.match(l) or FUNC.match(l) for l in lines[i + 1:end]):
        die(f"{path}:{i + 1}: no column-0 closing brace before the next block")
    return end


def parse_bats(lines, path):
    """-> (header lines, [(name, unit lines)], helper lines, trailing lines). The header is the lines up to its last
    load line; a helper (a function, or any other top-level line) with the comments above it is lifted out."""
    first = next((i for i, l in enumerate(lines) if TEST.match(l)), None)
    if first is None:
        die(f"{path} has no @test")
    code = [i for i in range(first) if lines[i].strip() and not lines[i].startswith('#')]
    loads = [i for i in code if HEADER_CODE.match(lines[i])]
    if code[:len(loads)] != loads:
        die(f"{path}:{code[0] + 1}: a helper comes before the file's load lines")
    cut = loads[-1] + 1 if loads else 1
    units, helpers, start, i = [], [], cut, cut
    while i < len(lines):
        m = TEST.match(lines[i])
        if m:
            name = m.group(1) if m.group(1) is not None else m.group(2)
            name = re.sub(r'\\(.)', r'\1', name) if m.group(1) is not None else name
            end = close(lines, i, path)
            units.append((name, lines[start:end + 1]))
            start = i = end + 1
        elif lines[i].strip() and not lines[i].startswith('#'):
            if not (FUNC.match(lines[i]) or ASSIGN.match(lines[i])):
                die(f"{path}:{i + 1}: a top-level line that is no function or assignment ({lines[i].rstrip()!r}); "
                    "a column-0 '}' in a heredoc may have ended the test above early")
            end = close(lines, i, path) if FUNC.match(lines[i]) and lines[i].rstrip().endswith('{') else i
            helpers += lines[start:end + 1]
            start = i = end + 1
        else:
            i += 1
    return lines[:cut], units, helpers, lines[start:]


def partition(weights, k):
    """Contiguous split of weights into k parts that minimises the largest part -> list of k (start, end) ranges."""
    n = len(weights)
    pre = [0.0]
    for w in weights:
        pre.append(pre[-1] + w)
    best = [[math.inf] * (n + 1) for _ in range(k + 1)]
    cut = [[0] * (n + 1) for _ in range(k + 1)]
    best[0][0] = 0.0
    for p in range(1, k + 1):
        for j in range(p, n + 1):
            for i in range(p - 1, j):
                v = max(best[p - 1][i], pre[j] - pre[i])
                if v < best[p][j]:
                    best[p][j], cut[p][j] = v, i
    ranges, j = [], n
    for p in range(k, 0, -1):
        ranges.append((cut[p][j], j))
        j = cut[p][j]
    return ranges[::-1]


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument('file')
    ap.add_argument('junit')
    ap.add_argument('--run', required=True)
    ap.add_argument('--item', required=True)
    ap.add_argument('--target', type=float, default=100)
    ap.add_argument('--dry-run', action='store_true')
    a = ap.parse_args()

    path = a.file
    with open(path) as f:
        lines = f.readlines()
    header, units, helpers, trailing = parse_bats(lines, path)
    base = os.path.basename(path)
    times = junit_times(a.junit, base)
    if not times:
        die(f"the JUnit under {a.junit} has no suite named {base}")
    weights = []
    for name, _ in units:
        if name not in times:
            print(f"split-bats: {base}: '{name}' is not in the JUnit; it weighs 0 s", file=sys.stderr)
        weights.append(times.get(name, 0.0))
    total = sum(weights)
    k = min(len(units), math.ceil(total / a.target))
    if k < 2:
        print(f"split-bats: {base}: {total:.0f} s is under the {a.target:.0f} s target; nothing to split", file=sys.stderr)
        return

    stem = base[:-len('.bats')]
    m = PART.match(stem)
    family = m.group(1) if m else stem
    folder = os.path.dirname(path) or '.'
    names = (os.path.basename(p)[:-5] for p in glob.glob(os.path.join(folder, f"{family}_part*.ba[st][hs]")))
    taken = [int(m.group(2)) for m in map(PART.match, names) if m and m.group(1) == family]
    nxt = max(taken, default=1) + 1
    out = {}
    if helpers:
        lib = os.path.join(folder, f"{family}.bash")
        if os.path.exists(lib):
            die(f"{path} defines helpers and {lib} exists: move them into it by hand")
        while helpers and not helpers[0].strip():
            helpers.pop(0)
        out[lib] = ['# shellcheck shell=bash\n',
                    f"# The setup and helpers {family}.bats and its parts share, so CI shards can spread the parts ({a.item}).\n",
                    '\n', *helpers]
        header = header + [f"load '{family}'\n"]
    upto = next(i for i, l in enumerate(lines) if TEST.match(l))
    keep = [l for l in lines[:upto] if l.startswith('# bats file_tags=')] + [l for l in header if HEADER_CODE.match(l)]
    ranges = partition(weights, k)

    kept = sum(weights[ranges[0][0]:ranges[0][1]])
    head = [decl(kept, a.run) if DECL.match(l) else l for l in header]
    out[path] = head + [l for _, u in units[ranges[0][0]:ranges[0][1]] for l in u] + trailing
    report = [(path, kept, ranges[0][1] - ranges[0][0])]
    for n, (s, e) in enumerate(ranges[1:]):
        secs = sum(weights[s:e])
        new = os.path.join(folder, f"{family}_part{nxt + n}.bats")
        if os.path.exists(new):
            die(f"{new} exists")
        head = ['#!/usr/bin/env bats\n',
                f"# A part of {family}.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS ({a.item}).\n",
                decl(secs, a.run),
                *keep]
        body = [l for _, u in units[s:e] for l in u]
        while body and not body[0].strip():
            body.pop(0)
        out[new] = head + ['\n', '\n'] + body
        report.append((new, secs, e - s))
    for p, secs, n in report:
        print(f"{secs:6.1f} s {n:3d} tests  {p}")
    for wf in workflow_refs(path):
        print(f"split-bats: {wf} names {base} by path: a job that runs or filters its tests there sees only the tests it kept", file=sys.stderr)
    if helpers:
        print(f"helpers: {sum(1 for l in helpers if FUNC.match(l))} functions to {lib}")
    if a.dry_run:
        return
    for p, content in out.items():
        with open(p, 'w') as f:
            f.writelines(content)


if __name__ == '__main__':
    main()
