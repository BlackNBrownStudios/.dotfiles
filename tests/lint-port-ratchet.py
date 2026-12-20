#!/usr/bin/env python3
"""The Rust port's ratchet (plan plesa-wlak-me-through-expressive-hamster P122): the port may not add bridges, and the bash it replaces may not grow.

    lint-port-ratchet.py --base REV [--title TEXT] [--root DIR]
    lint-port-ratchet.py --self-test

Three counts, read from the tracked tree at head and at REV (tests/lint.sh passes its rule-5 base: a PR's
merge commit's first parent in CI, else the merge base with origin/main):

- bridge: in the fleet crate (.local/src/fleet/src, not a test file or module by .local/lib/rust_tests.py),
  a shell script that sources its `$0`/`$1` (`. "$1" && fn`), or a bash file named in a string literal
  (LIB_LITERAL): where Rust crosses into a bash lib, or runs a bash script. Counted per lib (its
  basename), and per crate file for a sourcing script whose lib comes from elsewhere.
- storeop: a call in bash under .local/src, .local/lib or .local/bin to a Rust store op, an internal
  verb that exists so bash can call into Rust (`<tool> store <op>` or its wrapper, STORE_WRAPPERS).
  Counted per call, per file, so a second call on a line already counted is one more. A store op is the
  bottom-up step of a port; it is retired when the bash that calls it is ported, and the op with it.
- lines: the shell-side lines (every tracked file but .md, tests/ and .bats) of each tool the port
  targets (TOOLS), under .local/src/<tool>.

The rules:

1. bridge and storeop: a count over its count at REV fails, naming both: a new bridge or store-op call
   is the inside-out port the plan rejected. A count under it passes with nothing to edit, so port PRs
   share no file to race on in the merge queue (ar-10458, ar-10691); only the files changed since REV
   are counted again, since an unchanged file counts the same at REV. The storeop counts of a tool's
   files under .local/src/<tool>/ may rise when that tool's lines (rule 2) fall against REV in the same
   PR by at least as many as its store-op calls rise, never a bridge or a call outside the tool's
   tree: the re-cut port (the plan's P144 on) replaces a bash function body with one store-op call, so
   those counts rise as the bash shrinks, until the tool's last phase deletes them.
2. lines: with a PR title (--title), a tool's lines may not rise over REV's, unless the title is a
   `fix` (a fix to live bash is not blocked; a feature is written in Rust). No title (a merge queue
   run, a local run with none given) skips this rule and says so.

What retires each site left is the port plan's business (its phases), not this file's. --self-test runs
the negative controls (self_test). Exit 0 clean, 1 on a finding, 2 on a usage or read error, a missing
--base included. Why: the plan's rules (no front calling Rust helpers, no bridges) were prose, and the
port drifted past them; the counts here are the check that fails when it happens again.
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
STORE_WRAPPERS = ("aq_store", "bench_store", "acct_store", "sess_store", "reds_watch", "_watch_store")
STORE_CALL = re.compile(
    r"(?:\b(?:agent-queue|fleet-bench|fleet-sessions|claude-acct|agent-ask|fleet-shepherd|agent-land|fleet-dispatch)"
    r'|"\$[A-Za-z_]+(?:/[a-z-]+)?")"?\s+store\s'
    r"|(?<![\w-])(?:" + "|".join(STORE_WRAPPERS) + r")(?![\w-])"
)
STORE_SCOPE = (".local/src/", ".local/lib/", ".local/bin/")
# A symlink (.local/bin/<tool> -> ../src/<tool>/<tool>) is counted at its target, not twice.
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


def self_test():
    """The negative controls, in a scratch repo, each against its last commit: a planted bridge and
    store-op call, a count over its base, a site re-added after a shrink and a second store-op call on a
    counted line fail, naming the base count; the same sites once committed, a shrink and a renamed
    crate file pass with nothing to edit; no --base refuses; a feat that grows a tool's bash fails where
    a fix passes; and a tool whose bash shrinks may raise its own store-op calls by no more than the
    lines it cut, never a bridge or a call outside its tree."""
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
            ratchet_git(d, "add", "-A")
            p = subprocess.run([sys.executable, me, "--root", d, *args], capture_output=True, text=True)
            return p.returncode, p.stdout + p.stderr

        def against(*args):
            return run("--base", "HEAD", *args)[0]

        def commit(msg):
            ratchet_git(d, "add", "-A")
            ratchet_git(d, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", msg)

        def rs(*libs):
            return 'fn f() {\n    c.args(["-c", r#". "$1" && g"#]);\n' + "".join(f'    c.arg(lib("{l}"));\n' for l in libs) + "}\n"

        ratchet_git(d, "init", "-q")
        put(".local/src/agent-queue/lib/a.sh", "#!/usr/bin/env bash\nf() { :; }\n")
        commit("base")
        checks.append(("a clean tree passes", against() == 0))
        checks.append(("no --base refuses", run()[0] == 2))
        put(".local/src/fleet/src/x.rs", rs("y.sh"))
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; }\n')
        rc, out = run("--base", "HEAD")
        checks.append(("a planted bridge and store-op call fail, naming the base count",
                       rc == 1 and "bridge y.sh: 0 at HEAD -> 1 here" in out and "storeop .local/src/agent-queue/lib/a.sh: 0 at HEAD -> 1 here" in out))
        commit("sites")
        checks.append(("the same sites once committed pass", against() == 0))
        put(".local/src/fleet/src/x.rs", rs("y.sh", "y.sh"))
        checks.append(("a count over its base fails", against() == 1))
        put(".local/src/fleet/src/x.rs", rs())
        checks.append(("a shrink passes with nothing to edit", against() == 0))
        commit("shrink")
        put(".local/src/fleet/src/x.rs", rs("y.sh"))
        checks.append(("a site re-added after a shrink fails", against() == 1))
        put(".local/src/fleet/src/x.rs", rs())
        put(".local/src/fleet/src/v.rs", 'fn h() {\n    c.arg(lib("y.sh"));\n}\n')
        commit("split")
        ratchet_git(d, "mv", ".local/src/fleet/src/v.rs", ".local/src/fleet/src/w.rs")
        checks.append(("a crate file renamed with its bridge passes", against() == 0))
        commit("rename")
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; aq_store x; }\n')
        checks.append(("a second store-op call on a counted line fails", against() == 1))
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; }\ng() { :; }\n')
        checks.append(("a feat that grows a tool's bash fails", against("--title", "feat(q): more") == 1))
        checks.append(("a fix that grows it passes", against("--title", "fix(q): more") == 0))
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; aq_store x; }\nh() { :; }\nk() { :; }\nm() { :; }\n')
        commit("long")
        put(".local/src/agent-queue/lib/b.sh", '#!/usr/bin/env bash\ng() { aq_store y; }\n')
        checks.append(("store-op calls rising while the tool's bash grows fail", against() == 1))
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; aq_store x; }\n')
        checks.append(("store-op calls rising as the tool's bash shrinks pass", against() == 0))
        put(".local/src/agent-queue/lib/b.sh", '#!/usr/bin/env bash\ng() { aq_store y; aq_store z; }\n')
        checks.append(("store-op calls rising past the lines deleted fail", against() == 1))
        put(".local/src/agent-queue/lib/b.sh", '#!/usr/bin/env bash\ng() { aq_store y; }\n')
        put(".local/src/fleet/src/x.rs", rs("y.sh"))
        checks.append(("a shrink never lifts a bridge", against() == 1))
        put(".local/src/fleet/src/x.rs", rs())
        put(".local/lib/c.sh", '#!/usr/bin/env bash\nc() { aq_store w; }\n')
        checks.append(("a shrink never lifts a store-op call outside the tool's tree", against() == 1))
    finally:
        shutil.rmtree(d, ignore_errors=True)
    bad = [name for name, ok in checks if not ok]
    for name in bad:
        print(f"port-ratchet: self-test: {name}: NO (tests/lint-port-ratchet.py is broken)", file=sys.stderr)
    return 1 if bad else 0


def storeop_tool(key):
    """The tool of a storeop count under .local/src/<tool>/, else None: only those may be lifted (rule 1)."""
    parts = key[1].split("/")
    if key[0] == "storeop" and parts[:2] == [".local", "src"] and len(parts) > 3 and parts[2] in TOOLS:
        return parts[2]
    return None


def site_counts(root, files, rev=None):
    out = {("bridge", p): n for p, n in bridges(root, files, rev).items()}
    out.update({("storeop", p): n for p, n in storeops(root, files, rev).items()})
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--root", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    ap.add_argument("--base", default=None)
    ap.add_argument("--title", default=None)
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if not a.base:
        print("port-ratchet: refusing to pass - it counts against --base REV (tests/lint.sh passes the merge base with origin/main; git fetch origin)", file=sys.stderr)
        return 2
    root = os.path.abspath(a.root)
    try:
        files, base_files = files_at(root), files_at(root, a.base)
        changed = set(ratchet_git(root, "-c", "core.quotePath=false", "diff", "--name-only", "--no-renames", a.base).splitlines())
    except subprocess.CalledProcessError as e:
        print(f"port-ratchet: {e}", file=sys.stderr)
        return 2
    have = site_counts(root, files)
    now_c, then_c = sorted(changed & set(files)), sorted(changed & set(base_files))
    # Unchanged files count the same at REV, so the delta over the changed ones is the whole delta.
    grew, was = site_counts(root, now_c), site_counts(root, then_c, a.base)
    now = tool_lines(root, files)
    cut_now, cut_then = tool_lines(root, now_c), tool_lines(root, then_c, a.base)
    then = {t: now[t] - cut_now[t] + cut_then[t] for t in TOOLS}

    up = {key: grew.get(key, 0) - was.get(key, 0) for key in set(grew) | set(was)}
    rise = collections.Counter()
    for key, n in up.items():
        if storeop_tool(key) and n > 0:
            rise[storeop_tool(key)] += n
    # A tool whose bash shrinks by at least as many lines as its store-op calls rise: each call
    # stands for a body deleted, so a one-line cut buys one call, not a free hand.
    lifted = {t for t in TOOLS if 0 < rise[t] <= then[t] - now[t]}

    out = []
    for key in sorted(k for k, n in up.items() if n > 0):
        kind, path = key
        n = have.get(key, 0)
        if storeop_tool(key) in lifted:
            print(f"port-ratchet: {kind} {path}: {n - up[key]} at {a.base} -> {n} here, allowed: {storeop_tool(key)} cuts {then[storeop_tool(key)] - now[storeop_tool(key)]} lines of bash for {rise[storeop_tool(key)]} store-op call(s)")
            continue
        out.append(f"{kind} {path}: {n - up[key]} at {a.base} -> {n} here. The port adds no {kind}; port the callee instead")
    if a.title is not None:
        fix = FIX_TITLE.match(a.title) is not None
        for t in TOOLS:
            if now[t] > then[t]:
                if fix:
                    print(f"port-ratchet: {t} grows {then[t]} -> {now[t]} lines of bash, allowed for a fix")
                else:
                    out.append(f"lines {t}: {then[t]} -> {now[t]}. A non-fix change to a tool the port targets adds no net bash: write it in Rust, or delete as much as it adds")
    else:
        print("port-ratchet: no PR title, the lines rule skipped")
    for line in out:
        print(f"port-ratchet: {line}", file=sys.stderr)
    if out:
        print("port-ratchet: rules: tests/lint-port-ratchet.py header", file=sys.stderr)
        return 1
    print(f"port-ratchet: {sum(n for k, n in have.items() if k[0] == 'bridge')} bridges, {sum(n for k, n in have.items() if k[0] == 'storeop')} store-op calls, none new against {a.base}")
    return 0

if __name__ == "__main__":
    sys.exit(main())
