#!/usr/bin/env python3
"""The bash fleet-dispatch against the Rust one, on the state each fleet_dispatch bats case sets up.

    dispatch-compare.py capture TREE OUT FILE...     run the bats FILEs (names in tests/unit/fleet_dispatch) of the
                                                     checkout TREE, and keep what each case left behind under OUT
    dispatch-compare.py diff BASE AGAIN HEAD KNOWN   compare the captures; exit 1 on a difference KNOWN does not list
    dispatch-compare.py --self-test

A bats case asserts a few facts. This compares all of them: the last command's exit and output, every file the case
left in its sandbox (the stores, the journal), and every call its stubs logged. BASE and AGAIN are two runs of main's
tree, HEAD one of this branch's. A file that differs between BASE and AGAIN is unstable and not judged; the count is printed.
A stub's read calls are left out (READS): how often a version reads is its own business, what it read shows in the rest.

A case whose head ran into a function not ported yet (UNPORTED) has no answer to compare: it is counted under that
function's name, and still fails the run. So is one that fails its own assertions on the head and not on the base: the
test already says so, and its files say no more. What is printed in full is what no test sees.

KNOWN holds the differences that are meant, one a line: `<case regex> TAB <file regex> TAB <why>`. A line that
matches nothing fails too, so the list only holds what is true.

Temporary: P239 of the port plan deletes this file, its list and its CI job with the bash it compares.
"""

import collections
import concurrent.futures
import multiprocessing
import os
import re
import subprocess
import sys
import tarfile

# Appended to TREE's common.bash, which every case loads and none of whose files has a teardown of its own.
# tar by path: a case's stubs are ahead on PATH.
HOOK = r"""
teardown() {
  local d="$FD_CAPTURE/${BATS_TEST_FILENAME##*/}/$BATS_TEST_NUMBER"
  /usr/bin/mkdir -p "$d"
  printf '%s' "$BATS_TEST_DESCRIPTION" > "$d/case"
  printf '%s\n%s\n' "$SANDBOX" "$REPO_ROOT" > "$d/roots"
  printf 'done=%s exit=%s\n%s\n' "${BATS_TEST_COMPLETED:-0}" "${status-}" "${output-}" > "$d/last"
  /usr/bin/tar -C "$SANDBOX" --exclude=./bin --exclude=target --exclude='*.git' -cf "$d/state.tar" . 2>/dev/null || [ $? = 1 ]
}
"""

NORMAL = [
    (re.compile(r"\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b"), "UUID"),
    (re.compile(r"\b20\d\d-\d\d-\d\d[T ]\d\d:\d\d(:\d\d)?(\.\d+)?(Z|[+-]\d\d:?\d\d)?"), "TIME"),
    (re.compile(r"\b20\d{6}-\d{6}\b"), "STAMP"),
    (re.compile(r"(?<!\d)1[789]\d{8}(\d{3}|\d{6}|\d{9}|\.\d+)?(?!\d)"), "EPOCH"),
    (re.compile(r"\b\d\d:\d\d(:\d\d)?\b"), "CLOCK"),
    (re.compile(r"\btmp\.[A-Za-z0-9]{6,}\b"), "TMP"),
    (re.compile(r"(?<=/sessions/)\d+(?=\.json)|(?<=\"pid\":)\d+"), "PID"),
    (re.compile(r"-agent-\d+\b"), "-agent-N"),   # whichever of a round's starts ran first took the lower one
]
TIMED = re.compile(r"\d+(\.\d+)?(?=s\b)|(?<=\":)\d+(\.\d+)?(?=[,}])")   # in a TIMES row
TIMES = re.compile(r'\bsteps( for \S+)?: |"(steps|phases)":')   # a row that times a command's steps

READS = re.compile(r"notes (--profile \S+ )?(board --json|log --days|projects|ptask \S+ (--owner \S+ )?list)|"
                   r"systemctl --user show |agentctl enabled ")
UNPORTED = re.compile(r"(\w+): command not found|not yet implemented: (\S+ \w+)")


ASK_FILE = re.compile(r"\.agent/asks/(?:.*/)?([A-Za-z0-9]{6})\.md$")


def normal(text, roots, asks=None):
    """`asks` matches the ids of the asks the case filed, which are random."""
    for root, name in zip(roots, ("SANDBOX", "REPO")):
        if root:
            text = text.replace(root, name).replace(root.replace(" ", "\\ "), name)
    for rx, name in [*NORMAL, *([(asks, "ASK")] if asks else [])]:
        text = rx.sub(name, text)
    return text


def lines(text):
    """Sorted: the two versions may write independent lines in another order, never another line."""
    rows = (line.rstrip() for line in text.split("\n") if line.strip())
    return sorted(TIMED.sub("N", row) if TIMES.search(row) else row for row in rows)


def load_case(d):
    with open(os.path.join(d, "case"), encoding="utf-8") as f:
        name = f.read()
    with open(os.path.join(d, "roots"), encoding="utf-8") as f:
        roots = f.read().split("\n")[:2]
    with tarfile.open(os.path.join(d, "state.tar")) as tar:
        members = tar.getmembers()
        ids = {m[1] for m in (ASK_FILE.search(x.name) for x in members) if m}
        asks = re.compile(rf"\b({'|'.join(sorted(ids))})\b") if ids else None
        with open(os.path.join(d, "last"), encoding="utf-8", errors="replace") as f:
            out = {"last command": lines(normal(f.read(), roots, asks))}
        for m in members:
            path = normal(m.name.removeprefix("./"), roots, asks)
            if m.issym():
                out[path] = ["-> " + normal(m.linkname, roots, asks)]
            elif m.isfile():
                data = tar.extractfile(m).read()
                if b"\0" not in data:
                    rows = lines(normal(data.decode("utf-8", "replace"), roots, asks))
                    if path == "fixture/calls.log":
                        rows = [row for row in rows if not READS.match(row)]
                    out[path] = out.get(path, []) + rows
    return name, out


def load_captures(root):
    dirs = [os.path.join(root, f, n) for f in sorted(os.listdir(root)) for n in os.listdir(os.path.join(root, f))]
    # Processes, by fork: the reading is regex work, which threads would do one at a time.
    with concurrent.futures.ProcessPoolExecutor(mp_context=multiprocessing.get_context("fork")) as pool:
        return {(d.split("/")[-2], name): out for d, (name, out) in zip(dirs, pool.map(load_case, dirs, chunksize=16))}


def unported(head):
    """{case: the first function its head side ran into that nobody ported yet}."""
    out = {}
    for case, files in head.items():
        # The plain test first: the regex alone is quadratic in a long word.
        hits = (UNPORTED.search(row) for path in sorted(files) for row in files[path]
                if "command not found" in row or "not yet implemented" in row)
        if hit := next(filter(None, hits), None):
            out[case] = hit[1] or hit[2]
    return out


def failing(base, head):
    """The cases that pass on the base and fail on the head."""
    passed = [{c for c, files in side.items() if any(row.startswith("done=1 ") for row in files["last command"])}
              for side in (base, head)]
    return (passed[0] & head.keys()) - passed[1]


def compare(base, again, head):
    """The (case, file, lines gone, lines new) that differ, the unstable count, and the cases only one side has."""
    found, unstable = [], 0
    for case in sorted(base.keys() & head.keys() & again.keys()):
        b, a, h = base[case], again[case], head[case]
        for path in sorted(b.keys() | a.keys() | h.keys()):
            if b.get(path) != a.get(path):
                unstable += 1
            elif b.get(path) != h.get(path):
                was, now = (collections.Counter(x.get(path) or []) for x in (b, h))
                found.append((case, path, sorted((was - now).elements()), sorted((now - was).elements())))
    return found, unstable, sorted(base.keys() ^ head.keys())


def read_known(path):
    out = []
    with open(path, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            if line.strip() and not line.startswith("#"):
                cells = line.rstrip("\n").split("\t")
                if len(cells) != 3 or not cells[2].strip():
                    sys.exit(f"dispatch-compare: {path}:{n}: want <case regex> TAB <file regex> TAB <why>")
                out.append((re.compile(cells[0]), re.compile(cells[1]), cells[2], n))
    return out


def unlisted(found, known):
    """The differences no known line covers, and the known lines that cover none."""
    used, left = set(), []
    for item in found:
        (file, name), path = item[0], item[1]
        hits = [n for case, where, _, n in known if case.search(f"{file}: {name}") and where.search(path)]
        used.update(hits)
        if not hits:
            left.append(item)
    return left, [k for k in known if k[3] not in used]


def diff(base, again, head, known_path):
    known = read_known(known_path)
    sides = [load_captures(p) for p in (base, again, head)]
    found, unstable, alone = compare(*sides)
    waits = unported(sides[2])
    fails = sorted(failing(sides[0], sides[2]) - waits.keys())
    left, stale = unlisted([x for x in found if x[0] not in waits and x[0] not in fails], known)
    for (file, name), path, gone, new in left:
        print(f"\n{file}: {name}\n  {path}")
        for mark, rows in (("-", gone), ("+", new)):
            for row in rows[:12]:
                print(f"    {mark} {row[:300]}")
            if len(rows) > 12:
                print(f"    {mark} ... {len(rows) - 12} more")
    for _, where, why, n in stale:
        print(f"{known_path}:{n}: matches no difference now, delete it: {where.pattern}: {why}")
    for file, name in alone:
        print(f"one side only: {file}: {name}")
    for file, name in fails:
        print(f"fails its own test on the head: {file}: {name}")
    by = collections.Counter(path for _, path, _, _ in left)
    print("\ndispatch-compare: " + ", ".join(f"{n} {p}" for p, n in by.most_common(15)))
    both = len(sides[0].keys() & sides[2].keys())
    names = collections.Counter(waits.values()).most_common()
    print(f"dispatch-compare: {len(waits)} cases wait on a function not ported yet: "
          + (", ".join(f"{n} {name}" for name, n in names) or "none"))
    print(f"dispatch-compare: {both} cases on both, {len(fails)} fail their own test on the head, "
          f"{len({x[0] for x in left})} pass it and differ in {len(left)} files no known line covers, {unstable} unstable files not judged, {len(alone)} cases on one side only")
    if not both:
        sys.exit("dispatch-compare: no case ran on both sides, so nothing was compared")
    return 1 if left or stale or waits or fails else 0


def capture(tree, out, files):
    tree, out = os.path.abspath(tree), os.path.abspath(out)
    common = os.path.join(tree, "tests/unit/fleet_dispatch/common.bash")
    with open(common, encoding="utf-8") as f:
        text = f.read()
    if "FD_CAPTURE" not in text:
        with open(common, "a", encoding="utf-8") as f:
            f.write(HOOK)
    os.makedirs(out, exist_ok=True)
    bats = os.path.join(tree, "tests/vendor/bats-core/bin/bats")
    # One commit time, so a fixture commit has the same sha in every run and a wrong sha still shows.
    env = {**os.environ, "FD_CAPTURE": out, "GIT_AUTHOR_DATE": "1700000000 +0000", "GIT_COMMITTER_DATE": "1700000000 +0000"}

    def run(f):
        return subprocess.run([bats, "--tap", f"unit/fleet_dispatch/{f}"], cwd=os.path.join(tree, "tests"),
                              env=env, capture_output=True, text=True, check=False)

    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        for f, r in zip(files, pool.map(run, files)):
            bad = [x for x in r.stdout.split("\n") if x.startswith("not ok")]
            print(f"{f}: {len(re.findall(r'^ok ', r.stdout, re.M))} ok, {len(bad)} not ok", *bad, sep="\n  ")
            if "1..0" not in r.stdout.split("\n") and not os.path.isdir(os.path.join(out, f)):
                sys.exit(f"dispatch-compare: {f} left no capture\n{r.stdout[-2000:]}{r.stderr[-2000:]}")


def compare_self_test():
    c = ("f.bats", "a case")
    base = {c: {"journal": ["started x"], "calls.log": ["pid 1"], "same": ["s"]}}
    again = {c: {"journal": ["started x"], "calls.log": ["pid 2"], "same": ["s"]}}
    head = {c: {"journal": ["started y"], "calls.log": ["pid 3"], "same": ["s"], "extra": ["e"]}}
    found, unstable, alone = compare(base, again, head)
    assert [(p, g, n) for _, p, g, n in found] == [("extra", [], ["e"]), ("journal", ["started x"], ["started y"])], found
    assert (unstable, alone) == (1, [])
    assert compare(base, base, base) == ([], 0, [])
    known = [(re.compile("a case"), re.compile("^journal$"), "why", 1), (re.compile("gone"), re.compile("."), "why", 2)]
    left, stale = unlisted(found, known)
    assert [x[1] for x in left] == ["extra"] and [k[3] for k in stale] == [2]
    assert unported({c: {"journal": ["x.sh: line 3: gate: command not found"]}, ("f", "b"): {"j": ["gate"]}}) == {c: "gate"}
    assert unported({c: {"last command": ["not yet implemented: P231 cmd_reap"]}}) == {c: "P231 cmd_reap"}
    ran = {k: {c: {"last command": [f"done={k} exit=0"]}} for k in "10"}
    assert failing(ran["1"], ran["0"]) == {c} and not failing(ran["0"], ran["0"]) and not failing(ran["1"], ran["1"])
    assert READS.match("notes --profile bnb ptask game --owner agent list") and not READS.match("notes ptask game add x")
    paths = "h/.agent/asks/game/p3Gvz3.md"
    ask = re.compile(rf"\b({ASK_FILE.search(paths)[1]})\b")
    assert normal(paths + " asked p3Gvz3", ["", ""], ask) == "h/.agent/asks/game/ASK.md asked ASK"
    paths = "h/sessions/791.json srt-ses_eval1798660442589546320.json"
    assert normal(paths, ["", ""]) == "h/sessions/PID.json srt-ses_evalEPOCH.json", normal(paths, ["", ""])
    assert lines("kick steps: pr waits 0s, live 1.5s\nheld 300s\n") == ["held 300s", "kick steps: pr waits Ns, live Ns"]
    assert lines("start steps for gm-1: lock 0s; 1s in all") == ["start steps for gm-1: lock Ns; Ns in all"]
    assert normal("lab:game-agent-18", ["", ""]) == "lab:game-agent-N"
    text = "at 2026-12-30T10:00:00Z 1798647006 /sb/x 0015584f-4913-4b71-9881-61d52ecea953 10:22"
    assert normal(text, ["/sb", ""]) == "at TIME EPOCH SANDBOX/x UUID CLOCK", normal(text, ["/sb", ""])
    assert normal("exec /t/sb\\ x/bin/a", ["/t/sb x", ""]) == "exec SANDBOX/bin/a"
    print("dispatch-compare: self-test ok")


if __name__ == "__main__":
    a = sys.argv[1:]
    if a == ["--self-test"]:
        compare_self_test()
    elif len(a) > 3 and a[0] == "capture":
        capture(a[1], a[2], a[3:])
    elif len(a) == 5 and a[0] == "diff":
        sys.exit(diff(*a[1:]))
    else:
        sys.exit(__doc__)
