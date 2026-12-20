#!/usr/bin/env python3
"""The Rust port's ratchet (plan plesa-wlak-me-through-expressive-hamster P122): the port may not add bridges, and the bash it replaces may not grow.

    lint-port-ratchet.py [--baseline FILE] [--base REV] [--title TEXT] [--write-baseline] [--root DIR]

Three counts, read from the tracked tree:

- bridge: in the fleet crate (.local/src/fleet/src, not a test file or module by .local/lib/rust_tests.py),
  a shell script that sources its `$0`/`$1` (`. "$1" && fn`), or a bash file named in a string literal
  (LIB_LITERAL): where Rust crosses into a bash lib, or runs a bash script. Counted per lib (its
  basename), and per crate file for a sourcing script whose lib comes from elsewhere.
- storeop: a call in bash under .local/src, .local/lib or .local/bin to a Rust store op, an internal
  verb that exists so bash can call into Rust (`<tool> store <op>` or its wrapper, STORE_WRAPPERS).
  Counted per call, per file, so a second call on a line already counted is one more. A store op is the bottom-up step of a port; it is retired when the
  bash that calls it is ported, and the op with it.
- lines: the shell-side lines (every tracked file but .md, tests/ and .bats) of each tool the port
  targets (TOOLS), under .local/src/<tool>.

The rules:

1. bridge and storeop: each file's count equals its row in the baseline (tests/port-ratchet.baseline),
   and each row names what retires it: `P<n>` (a phase of the port's plan) or `keep: <why>`. A count
   over its row, or a file with no row, fails: a new bridge or store-op call is the inside-out port the
   plan rejected. A count under its row passes and prints the 'lower its row to N' hint: every port
   merge lowers counts, so failing a shrink raced each port PR in the merge queue against every other
   (ar-10458). The PR that retires a site lowers its row when it can, else a later sweep does. With
   --base, a row above its count at REV, or a row REV did not have, fails: the baseline is not raised
   to pass. And with --base, a count over its count at REV fails even under a stale row, so the slack
   a shrink leaves is no room to add sites (only the files changed since REV are counted again).
   A tool's storeop rows that a phase retires (not `keep:`) may rise, or be new, over REV when that
   tool's lines (rule 2) fall against REV in the same PR by at least as many as its store-op calls
   rise, never a bridge: the re-cut port (the plan's
   P144 on) replaces a bash function body with one store-op call, so those rows rise as the bash
   shrinks, until the tool's last phase deletes them. The count must still equal its row, so the PR
   writes each raised row.
2. lines: with --base and a PR title (--title), a tool's lines may not rise over REV's, unless the title
   is a `fix` (a fix to live bash is not blocked; a feature is written in Rust). No title (a merge
   queue run, a local run with none given) skips this rule and says so.

--write-baseline prints the baseline the tree needs now, keeping each row's retires, for the PR that
lowers it. --self-test runs the negative controls (self_test). Exit 0 clean, 1 on a finding, 2 on a usage or read error. Why: the plan's rules (no front
calling Rust helpers, no bridges) were prose, and the port drifted past them; the counts here are the
check that fails when it happens again.
"""
import argparse
import collections
import os
import re
import subprocess
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", ".local", "lib"))
from rust_tests import heads_test_module, is_rust_test_file  # noqa: E402

CRATE = ".local/src/fleet/src/"
TOOLS = ("agent-queue", "agent-land", "fleet-dispatch", "fleet-sessions", "fleet-bench",
         "fleet-triage", "claude-acct", "agent-ask", "fleet-shepherd")
# A shell -c script that sources the lib it is handed: `. "$1"`, `. \"$1\"`, `. "$0"`.
SOURCES = re.compile(r'\.\s+\\?"\$[0-9]\\?"')
# A bash file named in a string literal: the lib a bridge sources (`sys::bash(&["fleet-hosts.sh"], ..)`,
# `env.lib("wake-pace.sh")`), or a script Rust runs. Every bridge names its lib somewhere, so a new lib
# crossed is a new literal; a new call through an existing bridge helper (pane_run, sys::ok) is not
# counted, and the helper retires with its lib.
LIB_LITERAL = re.compile(r'([\w./-]+\.sh)"')
# A bash call into a Rust store op: the tool run with `store`, or a wrapper that does.
STORE_WRAPPERS = ("aq_store", "bench_store", "acct_store", "sess_store", "reds_watch", "_watch_store", "dispatch_store")
STORE_CALL = re.compile(
    r"(?:\b(?:agent-queue|fleet-bench|fleet-sessions|claude-acct|agent-ask|fleet-shepherd|agent-land|fleet-dispatch)"
    r'|"\$[A-Za-z_]+(?:/[a-z-]+)?")"?\s+store\s'
    r"|(?<![\w-])(?:" + "|".join(STORE_WRAPPERS) + r")(?![\w-])"
)
STORE_SCOPE = (".local/src/", ".local/lib/", ".local/bin/")
# A symlink (.local/bin/<tool> -> ../src/<tool>/<tool>) is counted at its target, not twice.
RETIRES = re.compile(r"^(?:P[0-9]+(?:,P[0-9]+)*|keep: \S.*)$")
FIX_TITLE = re.compile(r"^fix(?:\([^)]*\))?!?:")


def ratchet_git(root, *args):
    return subprocess.run(["git", "-C", root, *args], check=True, capture_output=True, text=True).stdout


def files_at(root, rev=None):
    if rev:
        return ratchet_git(root, "ls-tree", "-r", "--name-only", rev).splitlines()
    return ratchet_git(root, "ls-files").splitlines()


def read_at(root, path, rev=None):
    """The file's text, None for a symlink (git keeps a link as its target path) or an unreadable file."""
    try:
        if rev:
            if ratchet_git(root, "ls-tree", rev, "--", path).startswith("120000"):
                return None
            return ratchet_git(root, "show", f"{rev}:{path}")
        if os.path.islink(os.path.join(root, path)):
            return None
        with open(os.path.join(root, path), encoding="utf-8", errors="replace") as f:
            return f.read()
    except (OSError, subprocess.CalledProcessError):
        return None


def is_shell(path, text):
    if path.endswith((".sh", ".bash")):
        return True
    first = text.split("\n", 1)[0]
    return first.startswith("#!") and re.search(r"\b(?:ba)?sh\b", first) is not None


def code_line(line):
    s = line.lstrip()
    return s and not s.startswith(("#", "//"))


def bridges(root, files, rev=None):
    """Bridge sites keyed by the bash file named (its basename), else by the crate file of a sourcing script that names none."""
    counts = collections.Counter()
    for path in files:
        if not path.startswith(CRATE) or not path.endswith(".rs") or is_rust_test_file(path):
            continue
        text = read_at(root, path, rev)
        if text is None:
            continue
        lines = text.splitlines()
        for i, line in enumerate(lines):
            if heads_test_module(lines, i):
                break
            if not code_line(line):
                continue
            libs = LIB_LITERAL.findall(line)
            for lib in libs:
                counts[lib.rsplit("/", 1)[-1]] += 1
            if not libs and SOURCES.search(line):
                counts[path] += 1
    return counts


def storeops(root, files, rev=None):
    counts = collections.Counter()
    for path in files:
        if not path.startswith(STORE_SCOPE) or path.endswith((".md", ".rs", ".bats")) or "/tests/" in path:
            continue
        text = read_at(root, path, rev)
        if text is None or not is_shell(path, text):
            continue
        for line in text.splitlines():
            if not code_line(line) or re.match(r"^\s*(?:" + "|".join(STORE_WRAPPERS) + r")\(\)", line):
                continue
            n = len(STORE_CALL.findall(line.split(" #", 1)[0]))
            if n:
                counts[path] += n
    return counts


def tool_lines(root, files, rev=None):
    counts = collections.Counter()
    for path in files:
        parts = path.split("/")
        if len(parts) < 4 or parts[:2] != [".local", "src"] or parts[2] not in TOOLS:
            continue
        if path.endswith((".md", ".bats")) or "/tests/" in path or "/test/" in path:
            continue
        text = read_at(root, path, rev)
        if text is not None:
            counts[parts[2]] += text.count("\n")
    return counts


def parse_rows(text, where):
    rows, bad = {}, []
    for n, line in enumerate((text or "").splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        f = line.split("\t")
        if len(f) != 4 or f[0] not in ("bridge", "storeop") or not f[2].isdigit() or not RETIRES.match(f[3]):
            bad.append(f"{where}:{n}: want '<bridge|storeop>\\t<lib or file>\\t<count>\\t<P<n> | keep: <why>>': {line}")
            continue
        rows[(f[0], f[1])] = (int(f[2]), f[3])
    return rows, bad


def self_test():
    """The negative controls, in a scratch repo: a planted bridge, store-op call, raised row, count over
    its row, site added under a stale row and second store-op call on a counted line fail, the same tree with its rows
    passes, a count under its row and a renamed crate file pass, a
    feat that grows a tool's bash fails where a fix passes, and a tool whose bash shrinks may raise its
    phase-retired storeop rows over the base by no more than the lines it cut, and nothing else."""
    import shutil
    import tempfile
    me = os.path.abspath(__file__)
    d = tempfile.mkdtemp(prefix="port-ratchet.")
    checks = []
    try:
        def put(path, text):
            os.makedirs(os.path.dirname(os.path.join(d, path)), exist_ok=True)
            with open(os.path.join(d, path), "w", encoding="utf-8") as f:
                f.write(text)

        def run(*args):
            return subprocess.run([sys.executable, me, "--root", d, *args], capture_output=True, text=True).returncode

        def commit(msg):
            ratchet_git(d, "add", "-A")
            ratchet_git(d, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", msg)

        ratchet_git(d, "init", "-q")
        head = "# controls\n"
        put("tests/port-ratchet.baseline", head)
        put(".local/src/agent-queue/lib/a.sh", "#!/usr/bin/env bash\nf() { :; }\n")
        commit("base")
        checks.append(("a clean tree passes", run() == 0))
        put(".local/src/fleet/src/x.rs", 'fn f() {\n    c.args(["-c", r#". "$1" && g"#]);\n    c.arg(lib("y.sh"));\n}\n')
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; }\n')
        ratchet_git(d, "add", "-A")
        checks.append(("a planted bridge and store-op call fail", run() == 1))
        rows = ("bridge\t.local/src/fleet/src/x.rs\t1\tP1\nbridge\ty.sh\t1\tP1\n"
                "storeop\t.local/src/agent-queue/lib/a.sh\t1\tkeep: control\n")
        put("tests/port-ratchet.baseline", head + rows)
        checks.append(("the same sites with their rows pass", run() == 0))
        checks.append(("rows added over a base without them fail", run("--base", "HEAD") == 1))
        commit("rows")
        put("tests/port-ratchet.baseline", head + rows.replace("y.sh\t1", "y.sh\t2"))
        checks.append(("a row raised over the base fails", run("--base", "HEAD") == 1))
        put("tests/port-ratchet.baseline", head + rows)
        put(".local/src/fleet/src/x.rs", 'fn f() {\n    c.args(["-c", r#". "$1" && g"#]);\n}\n')
        shrink = subprocess.run([sys.executable, me, "--root", d], capture_output=True, text=True)
        checks.append(("a count under its row passes with the hint",
                       shrink.returncode == 0 and "y.sh: 0 site(s), the baseline says 1: lower its row to 0" in shrink.stdout))
        put(".local/src/fleet/src/x.rs", 'fn f() {\n    c.args(["-c", r#". "$1" && g"#]);\n    c.arg(lib("y.sh"));\n    c.arg(lib("y.sh"));\n}\n')
        checks.append(("a count over its row fails", run() == 1))
        put(".local/src/fleet/src/x.rs", 'fn f() {\n    c.args(["-c", r#". "$1" && g"#]);\n}\n')
        commit("shrink")
        put(".local/src/fleet/src/x.rs", 'fn f() {\n    c.args(["-c", r#". "$1" && g"#]);\n    c.arg(lib("y.sh"));\n}\n')
        checks.append(("a site added under a stale row fails against the base", run("--base", "HEAD") == 1))
        commit("regrow")
        put(".local/src/fleet/src/x.rs", 'fn f() {\n    c.args(["-c", r#". "$1" && g"#]);\n}\n')
        put(".local/src/fleet/src/v.rs", 'fn h() {\n    c.arg(lib("y.sh"));\n}\n')
        commit("split")
        ratchet_git(d, "mv", ".local/src/fleet/src/v.rs", ".local/src/fleet/src/w.rs")
        checks.append(("a crate file renamed with its bridge passes against the base", run("--base", "HEAD") == 0))
        commit("rename")
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; aq_store x; }\n')
        checks.append(("a second store-op call on a counted line fails", run() == 1))
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; }\n')
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; }\ng() { :; }\n')
        checks.append(("a feat that grows a tool's bash fails", run("--base", "HEAD", "--title", "feat(q): more") == 1))
        checks.append(("a fix that grows it passes", run("--base", "HEAD", "--title", "fix(q): more") == 0))
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; aq_store x; }\nh() { :; }\nk() { :; }\nm() { :; }\n')
        commit("long")
        put(".local/src/agent-queue/lib/b.sh", '#!/usr/bin/env bash\ng() { aq_store y; }\n')
        grow = rows.replace("a.sh\t1\tkeep: control", "a.sh\t2\tP9") + "storeop\t.local/src/agent-queue/lib/b.sh\t1\tP9\n"
        put("tests/port-ratchet.baseline", head + grow)
        ratchet_git(d, "add", "-A")
        checks.append(("store-op rows raised and new while the tool's bash grows fail", run("--base", "HEAD") == 1))
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; aq_store x; }\n')
        ratchet_git(d, "add", "-A")
        checks.append(("store-op rows raised and new as the tool's bash shrinks pass", run("--base", "HEAD") == 0))
        put(".local/src/agent-queue/lib/b.sh", '#!/usr/bin/env bash\ng() { aq_store y; aq_store z; }\n')
        put("tests/port-ratchet.baseline", head + grow.replace("b.sh\t1", "b.sh\t2"))
        ratchet_git(d, "add", "-A")
        checks.append(("store-op calls rising past the lines deleted fail", run("--base", "HEAD") == 1))
        put(".local/src/agent-queue/lib/b.sh", '#!/usr/bin/env bash\ng() { aq_store y; }\n')
        put("tests/port-ratchet.baseline", head + grow)
        ratchet_git(d, "add", "-A")
        put("tests/port-ratchet.baseline", head + grow.replace("\tP9\n", "\tkeep: control\n"))
        checks.append(("a keep: row is never raised", run("--base", "HEAD") == 1))
        put("tests/port-ratchet.baseline", head + grow.replace("x.rs\t1", "x.rs\t2"))
        checks.append(("a shrink never lifts a bridge row", run("--base", "HEAD") == 1))
        put("tests/port-ratchet.baseline", head + grow.replace("b.sh\t1", "b.sh\t0"))
        checks.append(("a count over its row still fails as the bash shrinks", run("--base", "HEAD") == 1))
    finally:
        shutil.rmtree(d, ignore_errors=True)
    bad = [name for name, ok in checks if not ok]
    for name in bad:
        print(f"port-ratchet: self-test: {name}: NO (tests/lint-port-ratchet.py is broken)", file=sys.stderr)
    return 1 if bad else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--root", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    ap.add_argument("--baseline", default=None)
    ap.add_argument("--base", default=None)
    ap.add_argument("--title", default=None)
    ap.add_argument("--write-baseline", action="store_true")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    root = os.path.abspath(a.root)
    bl_path = a.baseline or os.path.join(root, "tests/port-ratchet.baseline")
    try:
        files = files_at(root)
        with open(bl_path, encoding="utf-8") as f:
            bl_text = f.read()
    except (OSError, subprocess.CalledProcessError) as e:
        print(f"port-ratchet: {e}", file=sys.stderr)
        return 2
    rows, bad = parse_rows(bl_text, bl_path)
    bc = bridges(root, files)
    have = {("bridge", p): n for p, n in bc.items()}
    have.update({("storeop", p): n for p, n in storeops(root, files).items()})

    if a.write_baseline:
        head = [l for l in bl_text.splitlines() if l.startswith("#")]
        print("\n".join(head))
        for key in sorted(have):
            print("\t".join([key[0], key[1], str(have[key]), rows.get(key, (0, "keep: UNSET"))[1]]))
        return 0

    out = list(bad)
    for key in sorted(set(have) | set(rows)):
        n, (want, _) = have.get(key, 0), rows.get(key, (None, None))
        kind, path = key
        if want is None:
            out.append(f"{kind} {path}: {n} new site(s) with no baseline row. A Rust port runs its bash lib in process, and bash calls a native verb, not a store op; port the callee instead")
        elif n > want:
            out.append(f"{kind} {path}: {n} site(s), the baseline allows {want}. The port adds no {kind}; port the callee instead")
        elif n < want:
            print(f"port-ratchet: {kind} {path}: {n} site(s), the baseline says {want}: lower its row to {n} (tests/lint-port-ratchet.py --write-baseline)")
    if a.base:
        try:
            changed = set(ratchet_git(root, "-c", "core.quotePath=false", "diff", "--name-only", "--no-renames", a.base).splitlines())
        except subprocess.CalledProcessError as e:
            print(f"port-ratchet: {e}", file=sys.stderr)
            return 2
        now, then = tool_lines(root, files), tool_lines(root, files_at(root, a.base), a.base)
        now_c, then_c = sorted(changed & set(files)), sorted(changed & set(files_at(root, a.base)))
        # Unchanged files count the same at REV, so the delta over the changed ones is the whole delta.
        grew = {("bridge", p): n for p, n in bridges(root, now_c).items()}
        grew.update({("storeop", p): n for p, n in storeops(root, now_c).items()})
        was = {("bridge", p): n for p, n in bridges(root, then_c, a.base).items()}
        was.update({("storeop", p): n for p, n in storeops(root, then_c, a.base).items()})

        def tool_of(key):
            """The tool of a phase-retired storeop row under .local/src/<tool>/, else None."""
            parts, retires = key[1].split("/"), rows.get(key, (0, "keep:"))[1]
            if key[0] == "storeop" and not retires.startswith("keep:") and parts[:2] == [".local", "src"] and len(parts) > 3:
                return parts[2] if parts[2] in TOOLS else None
            return None
        rise = collections.Counter()
        for key in grew:
            if tool_of(key):
                rise[tool_of(key)] += max(0, grew[key] - was.get(key, 0))
        # A tool whose bash shrinks by at least as many lines as its store-op calls rise: each call
        # stands for a body deleted, so a one-line cut buys one call, not a free hand.
        lifted = {t for t in TOOLS if 0 < rise[t] <= then[t] - now[t]}

        def grown(key):
            """A phase-retired storeop row of a lifted tool: rule 1 lets it rise against REV."""
            return tool_of(key) in lifted
        for key in sorted(grew):
            n, want = have.get(key, 0), rows.get(key, (None,))[0]
            up = grew[key] - was.get(key, 0)
            if up > 0 and want is not None and n <= want and not grown(key):
                out.append(f"{key[0]} {key[1]}: {n - up} -> {n} site(s) against {a.base}, under a stale row of {want}. The port adds no {key[0]}; port the callee instead")
        base_text = read_at(root, os.path.relpath(bl_path, root), a.base)
        base_rows, _ = parse_rows(base_text, f"{a.base}:baseline")
        if base_text is not None:  # None: the PR that lands the baseline
            for key, (want, _) in sorted(rows.items()):
                if grown(key):
                    continue
                if key not in base_rows:
                    out.append(f"{key[0]} {key[1]}: a row {a.base} did not have; the baseline only shrinks")
                elif want > base_rows[key][0]:
                    out.append(f"{key[0]} {key[1]}: row raised from {base_rows[key][0]} to {want}; the baseline only shrinks")
    if a.base and a.title is not None:
        fix = FIX_TITLE.match(a.title) is not None
        for t in TOOLS:
            if now[t] > then[t]:
                if fix:
                    print(f"port-ratchet: {t} grows {then[t]} -> {now[t]} lines of bash, allowed for a fix")
                else:
                    out.append(f"lines {t}: {then[t]} -> {now[t]}. A non-fix change to a tool the port targets adds no net bash: write it in Rust, or delete as much as it adds")
    elif a.base or a.title is not None:
        print("port-ratchet: the lines rule needs both --base and --title (skipped)")
    else:
        print("port-ratchet: no base or PR title, the lines rule skipped")
    for line in out:
        print(f"port-ratchet: {line}", file=sys.stderr)
    if out:
        print("port-ratchet: rules: tests/lint-port-ratchet.py header", file=sys.stderr)
        return 1
    print(f"port-ratchet: {sum(bc.values())} bridges, {sum(n for k, n in have.items() if k[0] == 'storeop')} store-op calls, none new")
    return 0


if __name__ == "__main__":
    sys.exit(main())
