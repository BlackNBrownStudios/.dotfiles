#!/usr/bin/env python3
"""The Rust port's ratchet (plan plesa-wlak-me-through-expressive-hamster P122): the port may not add bridges, and the bash it replaces may not grow.

    lint-port-ratchet.py --base REV [--title TEXT] [--root DIR]
    lint-port-ratchet.py --self-test

Four counts, read from the tracked tree at head and at REV (tests/lint.sh passes its rule-5 base: a PR's
merge commit's first parent in CI, else the merge base with origin/main):

- bridge: in the fleet crates (.local/src/fleet/src, .local/src/fleet-store/src and .local/src/fleet-base/src, not a test file or module by .local/lib/rust_tests.py),
  a shell script that sources its `$0`/`$1` (`. "$1" && fn`), or a bash file named in a string literal
  (LIB_LITERAL): where Rust crosses into a bash lib, or runs a bash script. Counted per lib (its
  basename), and per crate file for a sourcing script whose lib comes from elsewhere.
- storeop: a call in bash under .local/src, .local/lib or .local/bin to a Rust store op, an internal
  verb that exists so bash can call into Rust (`<tool> store <op>`, its wrapper in STORE_WRAPPERS, or a
  file's own one-line wrapper of one, counted in that file).
  Counted per call, per file, so a second call on a line already counted is one more. A store op is the
  bottom-up step of a port; it is retired when the bash that calls it is ported, and the op with it.
- lines: the shell-side lines (every tracked file but .md, tests/ and .bats) of each tool the port
  targets (TOOLS), under .local/src/<tool>, and its entry at .local/bin/<tool> while that is a file and
  not yet a link into the tree, so moving the entry reads as a move and not as new bash. A file's
  `# Rust or bash:` verdict line is not counted.
- cases: `@test` cases under tests/ named for the tool: in tests/<tier>/<tool>/ or tests/<tier>/<tool>[_*].bats, the
  tool's name with _ for -.

The rules:

1. bridge and storeop: a count over its count at REV fails, naming both: a new bridge or store-op call
   is the inside-out port the plan rejected. A count under it passes with nothing to edit, so port PRs
   share no file to race on in the merge queue (ar-10458, ar-10691); only the files changed since REV
   are counted again, since an unchanged file counts the same at REV. The storeop counts of a tool's
   files under .local/src/<tool>/ may rise when that tool's lines (rule 2) fall against REV in the same
   PR by at least as many as its store-op calls rise, never a bridge or a call outside the tool's
   tree: the re-cut port (the plan's P144 on) replaces a bash function body with one store-op call, so
   those counts rise as the bash shrinks, until the tool's last phase deletes them. A lib's bridge
   count may rise only by the sourcing scripts that named no lib and, in the same crate file, now name
   it (named_in_place): a tool whose bash entry handed Rust the lib's path loses that entry in its last
   phase, so the same script names the lib itself, and the crate has no more bridges than before.
   Store-op calls a change moves out of a file it deletes into that file's callers may rise elsewhere by as
   many as the deleted file held: a lib deleted with no wrapper left behind moves its calls, it adds none.
2. lines: with a PR title (--title), a tool's lines may not rise over REV's, unless the title is a
   `fix` (a fix to live bash is not blocked; a feature is written in Rust). A tool with no lines at REV has
   no live bash to fix, so there a rise fails whatever the title, with none given too: a ported tool stays Rust. No title (a merge queue
   run, a local run with none given) skips this rule and says so.
3. ratio: for each tool a `port` line of RATIO_CONF (read at REV, so a PR cannot loosen its own bar)
   names, its port ratio is the Rust code lines added under its crate dir since the line's start (not a
   test file or module) over its bash code lines (`lines`, comments and blank lines left out) removed
   since then. A change that adds `floor` Rust code lines or more there, leaves the ratio over `ratio`,
   and itself adds more than `ratio` Rust lines per bash line it deletes fails, so a tool over the bar
   comes down to it. A small fix is under the floor. The conf at head is parsed too: a bad line fails
   the change that writes it, and a bad conf at REV skips the rule rather than block every PR. Why: rules 1 and 2 stop the bash growing but never ask a port to
   delete it, so a port can become a second copy with the bash still running; Rust takes 5 to 7 times
   the lines of the bash it replaces, so the bar is on the tool over its whole port, never on one PR
   (the measurement is in RATIO_CONF).
4. cases: a tool's bats cases may not rise over REV's: a Rust tool's behaviour is tested in Rust, beside the code. A tool that
   still has bash (rule 2's lines) is held to rule 2's terms: a `fix` title may add a case for its live bash, and with no
   title it is skipped. A case that proves the command line itself takes the place of one a Rust test covers. Why: 4,174
   cases drove eight Rust tools through a shell and took 112 of the full run's 192 test-minutes (2026-12-28).
5. size: a change that deletes script code lines (bash or Python, net, anywhere but tests/, the tools of rule 3's `port` lines left out) and adds
   `floor` Rust code lines or more (under .local/src, tests left out) fails when it adds more than `size` (RATIO_CONF)
   Rust lines per script line deleted. Covers every port PR, since rule 3 sees only the tool dirs of its `port` lines. A
   change that deletes no bash is no port and is not measured. Rust code lines a `port` tool's crate dir loses offset
   the Rust added, so code moved out of one reads as moved, not as new (planphase.rs, out of queue/, P238c). Why: the parked ports repeated helpers and kept bash, and
   rule 3 did not see them (plan how-is-our-bash-misty-quasar, 2026-12-29).
6. allowed: ALLOWED, the paths of the agent-system bash files allowed to exist, may not name a path it does not name
   at REV, and a listed file changed since REV may not have more code lines (allowed_lines: no blank or comment line)
   than it has at REV, whatever the title; no list at REV skips the rule and says so. Why: tree_scans.bats lets a
   listed file be any length, so a path added or a listed file grown would let bash grow; the list only shrinks
   (ar-11685, ar-12984). A listed path with no file at REV allows no new file there: a port may leave its line. The counts are read from git here, never pinned in the
   list: a pinned count a PR on main lowered failed every queued PR that grew the file within the old one (ar-12511).

--bash-left REV prints the port's one progress figure, which no rule gates: `bash_left=` the code lines (code_line) of
every tracked bash file (is_shell) at REV whose `# Rust or bash:` line does not say "not agent system", tests and links
left out; `bash_left_note=` its `start` line of RATIO_CONF at REV and how many bash files carry no verdict line;
`code_total=` the code lines of every tracked bash, Python and Rust file at REV (a Rust test file or test module, tests
and links left out), and `code_total_note=` its `total` line of RATIO_CONF; then one `unmarked <code lines> <path>`
line for each bash file with no verdict, which bash_left does not count and so lists, so none can hide. fleet-bench
reads them as the `bash_left` and `code_total` KPIs (BENCH_BASH_LEFT_CMD). Why: every figure before bash_left had its
own base, so a different percentage each day said nothing (plan how-is-our-bash-misty-quasar P6); and bash_left falls
when one bash line becomes four of Rust, which code_total shows as growth (plan are-we-doing-propre-tingly-lighthouse P2).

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

from ratchet_git import ratchet_git, read_at, scratch_commit, scratch_put, scratch_run, texts_at

sys.path.insert(0, os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", ".local", "lib"))
from dotfiles_tree import is_shell  # noqa: E402
from rust_tests import heads_test_module, is_rust_test_file  # noqa: E402

CRATE = (".local/src/fleet/src/", ".local/src/fleet-store/src/", ".local/src/fleet-base/src/")
TOOLS = ("agent-queue", "agent-land", "fleet-dispatch", "fleet-sessions", "fleet-bench", "judge-eval",
         "fleet-triage", "claude-acct", "agent-ask", "fleet-shepherd", "agentctl-session-outcomes",
         "day-log")
# A shell -c script that sources the lib it is handed: `. "$1"`, `. \"$1\"`, `. "$0"`.
SOURCES = re.compile(r'\.\s+\\?"\$[0-9]\\?"')
# A bash file named in a string literal: a lib or script Rust runs (`sys::shared("bin/x.sh", ..)`,
# `libs.join("tmux-pane.sh")`). Every call names its file somewhere, so a new lib crossed is a new
# literal; a new call through an existing helper (pane_run, sys::ok) is not counted, and the helper
# retires with its lib.
LIB_LITERAL = re.compile(r'([\w./-]+\.sh)"')
# A bash call into a Rust store op: the tool run with `store`, or a wrapper that does. agent-core's
# `store dir` and `store root` only name a path, so they are none.
STORE_WRAPPERS = ("aq_store", "acct_store", "_watch_store", "dispatch_store")
STORE_CALL = re.compile(
    r"(?:\b(?:agent-queue|fleet-bench|fleet-sessions|claude-acct|agent-ask|fleet-shepherd|agent-land|fleet-dispatch)"
    r'|"\$[A-Za-z_]+(?:/[a-z-]+)?")"?\s+store\s(?!\s*(?:dir|root)\b)'
    r"|(?<![\w-])(?:" + "|".join(STORE_WRAPPERS) + r")(?![\w-])"
)
LOCAL_WRAPPER = re.compile(r"^\s*([A-Za-z_][\w-]*)\(\)\s*\{(.*)$", re.M)
STORE_SCOPE = (".local/src/", ".local/lib/", ".local/bin/")
# A symlink (.local/bin/<tool> -> ../src/<tool>/<tool>) is counted at its target, not twice.
FIX_TITLE = re.compile(r"^fix(?:\([^)]*\))?!?:")
RATIO_CONF = ".config/port-ratchet/ratio.conf"
ALLOWED = "tests/bash-allowed.list"
CASE = re.compile(r"^@test ", re.M)
# The suite name of each tool; agentctl-session-outcomes keeps its own under session_outcomes.
SUITES = {t.removeprefix("agentctl-").replace("-", "_"): t for t in TOOLS}
CASE_FILE = re.compile(r"^tests/[^/]+/(?:(" + "|".join(SUITES) + r")(?:/.+|(?:_[^/]*)?)\.bats)$")


def files_at(root, rev=None):
    if rev:
        return ratchet_git(root, "ls-tree", "-r", "--name-only", rev).splitlines()
    return ratchet_git(root, "ls-files").splitlines()


def is_python(path, text):
    if path.endswith(".py"):
        return True
    first = text.split("\n", 1)[0]
    return first.startswith("#!") and "python" in first


def code_line(line):
    s = line.lstrip()
    return s and not s.startswith(("#", "//"))


def crate_code_lines(root, files, rev=None, under=CRATE):
    """(path, line) for each code line of the crate's Rust files under <under>: not a test file, above the test module."""
    for path in files:
        if not path.startswith(under) or not path.endswith(".rs") or is_rust_test_file(path):
            continue
        text = read_at(root, path, rev)
        if text is not None:
            for line in rust_code_lines(text):
                yield path, line


def rust_code_lines(text):
    """The code lines of a Rust file's text above its test module."""
    lines = text.splitlines()
    for i, line in enumerate(lines):
        if heads_test_module(lines, i):
            break
        if code_line(line):
            yield line


def bridge_sites(root, files, rev=None):
    """Bridge sites keyed by (crate file, the bash file named by its basename, else None for a sourcing script that names none)."""
    sites = collections.Counter()
    for path, line in crate_code_lines(root, files, rev):
        libs = LIB_LITERAL.findall(line)
        for lib in libs:
            sites[path, lib.rsplit("/", 1)[-1]] += 1
        if not libs and SOURCES.search(line):
            sites[path, None] += 1
    return sites


def bridges(sites):
    """Those sites counted by the bash file named, else by the crate file."""
    counts = collections.Counter()
    for (path, lib), n in sites.items():
        counts[lib or path] += n
    return counts


def named_in_place(now, was):
    """lib -> its sites that stand where the same crate file had a sourcing script naming no lib: the
    same bridge with its lib written down, so the crate gains none."""
    took = collections.Counter()
    room = {path: was[path, None] - now[path, None] for path, lib in was if lib is None}
    for path, lib in sorted(k for k in now if k[1]):
        n = min(now[path, lib] - was[path, lib], room.get(path, 0))
        if n > 0:
            took[lib] += n
            room[path] -= n
    return took


def storeops(root, files, rev=None):
    counts = collections.Counter()
    for path in files:
        if not path.startswith(STORE_SCOPE) or path.endswith((".md", ".rs", ".bats")) or "/tests/" in path:
            continue
        text = read_at(root, path, rev)
        if text is None or not is_shell(path, text):
            continue
        # A file's own wrapper, a one-line function that hands its arguments to a store (`_pp_store() { "$AQ" store "$@"; }`):
        # each call to it is a store-op call.
        own = [m.group(1) for m in LOCAL_WRAPPER.finditer(text) if STORE_CALL.search(m.group(2)) and 'store "$@"' in m.group(2)]
        call = re.compile(STORE_CALL.pattern + "".join(rf"|(?<![\w-]){re.escape(w)}(?![\w-])" for w in own))
        for line in text.splitlines():
            if not code_line(line) or re.match(r"^\s*(?:" + "|".join(STORE_WRAPPERS + tuple(own)) + r")\(\)", line):
                continue
            n = len(call.findall(line.split(" #", 1)[0]))
            if n:
                counts[path] += n
    return counts


# A file's `# Rust or bash:` verdict line (docs/architecture.md "Rust or bash") is metadata, not bash to port.
VERDICT = re.compile(r"^# Rust or bash: .*\n", re.M)


def tool_lines(root, files, rev=None, code=False):
    """tool -> its lines under .local/src/<tool> and in a .local/bin/<tool> that is no link (code=True: only code lines, for rule 3)."""
    counts = collections.Counter()
    for path in files:
        parts = path.split("/")
        in_tree = len(parts) > 3 and parts[:2] == [".local", "src"]
        entry = len(parts) == 3 and parts[:2] == [".local", "bin"]
        if not (in_tree or entry) or parts[2] not in TOOLS:
            continue
        tool = parts[2]
        if path.endswith((".md", ".bats")) or "/tests/" in path or "/test/" in path:
            continue
        text = read_at(root, path, rev)
        if text is not None:
            counts[tool] += sum(1 for ln in text.splitlines() if code_line(ln)) if code else text.count("\n") - len(VERDICT.findall(text))
    return counts


def tool_cases(root, files, rev=None):
    """tool -> the `@test` cases of its bats files (rule 4)."""
    counts = collections.Counter()
    for path in files:
        m = CASE_FILE.match(path)
        text = read_at(root, path, rev) if m else None
        if text is not None:
            counts[SUITES[m.group(1)]] += len(CASE.findall(text))
    return counts


def ratio_conf(text):
    """RATIO_CONF -> (ratio, floor, {tool: (bash code lines at start, rust code lines at start, crate dir)}, size,
    (bash_left at the port's start, its date) or None, (code_total at the port's start, its date) or None)."""
    ratio, floor, ports, size, start, total = None, 0, {}, None, None, None
    for raw in text.splitlines():
        w = raw.split("#", 1)[0].split()
        if w[:1] == ["ratio"] and len(w) == 2:
            ratio = float(w[1])
        elif w[:1] == ["floor"] and len(w) == 2:
            floor = int(w[1])
        elif w[:1] == ["size"] and len(w) == 2:
            size = float(w[1])
        elif w[:1] == ["port"] and len(w) == 5 and w[1] in TOOLS:
            ports[w[1]] = (int(w[2]), int(w[3]), w[4].rstrip("/") + "/")
        elif w[:1] in (["start"], ["total"]) and len(w) == 3 and re.fullmatch(r"\d{4}-\d\d-\d\d", w[2]):
            if w[0] == "start":
                start = (int(w[1]), w[2])
            else:
                total = (int(w[1]), w[2])
        elif w:
            raise ValueError(f"{RATIO_CONF}: not 'ratio <r>', 'size <r>', 'floor <n>', 'start <lines> <YYYY-MM-DD>', "
                             f"'total <lines> <YYYY-MM-DD>' or 'port <tool> <bash> <rust> <dir>': {raw.strip()}")
    return ratio, floor, ports, size, start, total


def port_figures(root, rev):
    """(code lines of agent-system bash at <rev>, [(code lines, path)] of the bash files with no verdict line,
    code lines of every bash, Python and Rust file at <rev>), tests left out of both counts."""
    left, unmarked, total = 0, [], 0
    for path, text in texts_at(root, rev):
        if path.startswith("tests/") or path.endswith(".bats") or "/tests/" in path or "/test/" in path:
            continue
        if path.endswith(".rs"):
            total += 0 if is_rust_test_file(path) else sum(1 for _ in rust_code_lines(text))
            continue
        shell = is_shell(path, text)
        if not (shell or is_python(path, text)):
            continue
        n = sum(1 for ln in text.splitlines() if code_line(ln))
        total += n
        if not shell:
            continue
        verdict = re.search(r"^# Rust or bash: (.*)$", text, re.M)
        if verdict is None:
            unmarked.append((n, path))
        elif "not agent system" not in verdict.group(1):
            left += n
    return left, sorted(unmarked, key=lambda u: (-u[0], u[1])), total


def print_bash_left(root, rev):
    """--bash-left's lines; 2 when the tree or the conf at <rev> cannot be read."""
    try:
        left, unmarked, total = port_figures(root, rev)
        start, total_start = ratio_conf(read_at(root, RATIO_CONF, rev) or "")[4:]
    except (subprocess.CalledProcessError, ValueError) as e:
        print(f"port-ratchet: --bash-left {rev}: {e}", file=sys.stderr)
        return 2
    since = f"start {start[0]} on {start[1]}" if start else f"no start line in {RATIO_CONF}"
    total_since = f"start {total_start[0]} on {total_start[1]}" if total_start else f"no total line in {RATIO_CONF}"
    print(f"bash_left={left}\nbash_left_note={since}; {len(unmarked)} bash files with no verdict line, not counted")
    print(f"code_total={total}\ncode_total_note={total_since}")
    for n, path in unmarked:
        print(f"unmarked {n} {path}")
    return 0


def port_counts(root, files, rev, ports):
    """tool -> (Rust code lines under its crate dir, its bash code lines) over <files> at <rev>."""
    bash = tool_lines(root, files, rev, code=True)
    return {t: (sum(1 for _ in crate_code_lines(root, files, rev, d)), bash[t]) for t, (_, _, d) in ports.items()}


def pr_size(root, files, rev, ports, per_crate):
    """(Rust code lines under .local/src, shell and Python code lines anywhere but tests/) of <files> at <rev>,
    leaving out the tools a `port` line names (rule 3 holds those) and test code. A Python helper a port
    deletes is the script it replaces as much as a bash one is (agent-usage-budget.py, ar-11026), and so is a
    hook under .config or .claude (ar-12232 ported three that read as no script deleted). Each `port` crate dir's
    Rust code lines are added to <per_crate> under its dir (the rest under "")."""
    crates = [d for _, _, d in ports.values()]
    rust = 0
    for p, _ in crate_code_lines(root, files, rev, ".local/src/"):
        rust += not any(p.startswith(d) for d in crates)
        per_crate[next((d for d in crates if p.startswith(d)), "")] += 1
    bash = 0
    for path in files:
        parts = path.split("/")
        if parts[0] == "tests" or path.endswith((".md", ".bats")) or "/tests/" in path or "/test/" in path:
            continue
        if len(parts) > 2 and parts[1] in ("src", "bin") and parts[2] in ports:
            continue
        text = read_at(root, path, rev)
        if text is not None and (is_shell(path, text) or is_python(path, text)):
            bash += sum(1 for ln in text.splitlines() if code_line(ln))
    return rust, bash


def ratio_findings(root, base, files, now_c, then_c):
    """Rule 3's findings, and a line to print when it is skipped. The bar is the conf at REV; the conf
    at head is only parsed, so a broken one fails the change that writes it, never the ones after."""
    out = []
    mine = read_at(root, RATIO_CONF)
    if RATIO_CONF in now_c and mine is not None:
        try:
            ratio_conf(mine)
        except ValueError as e:
            out.append(f"{e}. Fix the line")
    text = read_at(root, RATIO_CONF, base)
    if text is None:
        return out, f"no {RATIO_CONF} at {base}, the ratio rule skipped"
    try:
        ratio, floor, ports, size, _, _ = ratio_conf(text)
    except ValueError as e:
        return out, f"{e} (at {base}), the ratio rule skipped"
    if ratio is None:
        return out, f"no ratio line in {RATIO_CONF} at {base}, the ratio rule skipped"
    if size is not None:
        crate_now, crate_then = collections.Counter(), collections.Counter()
        (rust_now, bash_now), (rust_then, bash_then) = (pr_size(root, now_c, None, ports, crate_now),
                                                        pr_size(root, then_c, base, ports, crate_then))
        # Rust a change moves out of a port tool's crate dir is no new Rust: each such dir's fall offsets it.
        moved = sum(min(0, crate_now[d] - crate_then[d]) for _, _, d in ports.values())
        added, gone = rust_now - rust_then + moved, bash_then - bash_now
        if gone > 0 and added >= floor and added > size * gone:
            out.append(f"size: Rust +{added} code lines against script -{gone}, {added / gone:.1f}x here, over {size:g}x. A port deletes "
                       f"the script it replaces and writes at most {size:g} Rust lines per script line; cut the Rust (use the agent-core and fleet helpers) or delete more bash")
    ports = {t: v for t, v in ports.items() if any(p.startswith(v[2]) for p in now_c + then_c)}
    head, cut_now, cut_then = (port_counts(root, files, None, ports), port_counts(root, now_c, None, ports),
                               port_counts(root, then_c, base, ports))
    for t, (bash0, rust0, _) in sorted(ports.items()):
        # REV's totals: head's, less the changed files at head, plus the same files at REV.
        rust, bash = head[t]
        was_rust, was_bash = (rust - cut_now[t][0] + cut_then[t][0], bash - cut_now[t][1] + cut_then[t][1])
        added, gone = rust - rust0, bash0 - bash
        now_x, was_x = added / max(gone, 1), (was_rust - rust0) / max(bash0 - was_bash, 1)
        # Over the bar, the change's own Rust per bash line deleted must be at or under it, so the
        # ratio falls toward the bar; a lower ratio alone would let a tool at 15x port at 14x.
        step_x = (rust - was_rust) / max(was_bash - bash, 1)
        if rust - was_rust >= floor and now_x > ratio and step_x > ratio:
            out.append(f"ratio {t}: Rust +{added} against bash -{max(gone, 0)} since its start, {was_x:.1f}x at {base} -> "
                       f"{now_x:.1f}x here, over {ratio:g}x, and this change ports at {step_x:.1f}x. Delete the bash this Rust replaces "
                       f"(its callers too, not a wrapper), or port less here")
    return out, None


def moved_controls(d, put, against, commit):
    """self_test's controls on a bridge that moves: a renamed crate file, and a sourcing script that
    names its lib in place, which passes where one beside it or in another file fails; and on a store
    verb that only names a path, which is no store op."""
    checks = []
    put(".local/bin/p", '#!/usr/bin/env bash\nd="$(agent-core store dir x)"; r="$(agent-core store root)"\n')
    checks.append(("a store verb that only names a path passes", against() == 0))
    put(".local/src/fleet/src/v.rs", 'fn h() {\n    c.arg(lib("y.sh"));\n}\n')
    commit("split")
    ratchet_git(d, "mv", ".local/src/fleet/src/v.rs", ".local/src/fleet/src/w.rs")
    checks.append(("a crate file renamed with its bridge passes", against() == 0))
    commit("rename")
    handed, naming = '    c.arg(r#". "$1" && g"#);\n', '    c.arg(r#". "$1/z.sh" && g"#);\n'
    put(".local/src/fleet/src/n.rs", "fn n() {\n" + handed + "}\n")
    commit("handed")
    put(".local/src/fleet/src/n.rs", "fn n() {\n" + naming + "}\n")
    checks.append(("a sourcing script that names its lib in place passes", against() == 0))
    put(".local/src/fleet/src/n.rs", "fn n() {\n" + naming * 2 + "}\n")
    checks.append(("a second one naming it beside that fails", against() == 1))
    put(".local/src/fleet/src/n.rs", "fn n() {\n" + handed + naming + "}\n")
    checks.append(("one naming it beside a script that still names none fails", against() == 1))
    put(".local/src/fleet/src/n.rs", "fn n() {}\n")
    put(".local/src/fleet/src/o.rs", "fn o() {\n" + naming + "}\n")
    checks.append(("one naming it in another crate file fails", against() == 1))
    put(".local/src/fleet/src/o.rs", "")
    commit("named")
    return checks


def self_test_cases(root, put, commit, run, against):
    """Rule 4's controls, on self_test's repo: each (what it proves, whether it held)."""
    checks = []
    bats = "#!/usr/bin/env bats\n" + '@test "one" {\n  true\n}\n'
    put("tests/unit/fleet_shepherd/a.bats", bats)
    put("tests/unit/agent_ask_x.bats", bats)
    commit("cases")
    put("tests/unit/fleet_shepherd_b.bats", bats)
    rc, out = run("--base", "HEAD", "--title", "fix(shepherd): x")
    checks.append(("a new bats case for a tool with no bash fails, a fix too", rc == 1 and "cases fleet-shepherd: 1 more" in out))
    checks.append(("so it does with no title", against() == 1))
    ratchet_git(root, "rm", "-q", "tests/unit/fleet_shepherd/a.bats")
    checks.append(("one that replaces another passes", against() == 0))
    commit("replaced")
    put("tests/unit/agent_ask_x.bats", bats + bats)
    checks.append(("a feat's new case for a tool that still has bash fails", against("--title", "feat(ask): x") == 1))
    checks.append(("a fix's passes", against("--title", "fix(ask): x") == 0))
    commit("fixed")
    put("tests/unit/agent_asker.bats", bats)
    checks.append(("another tool's file passes", against("--title", "feat(x): x") == 0))
    commit("asker")
    put("tests/unit/session_outcomes/x.bats", bats)
    rc, out = run("--base", "HEAD")
    checks.append(("a suite not named for its tool counts under it", rc == 1 and "cases agentctl-session-outcomes: 1 more" in out))
    commit("outcomes")
    return checks


def size_controls(put, commit, against, run, code):
    """self_test's controls on rule 5: bash deleted against Rust added outside the `port` tools."""
    checks = []
    osh, ors = ".local/src/other/o.sh", ".local/src/fleet/src/other/o.rs"
    sh = lambda n: "#!/usr/bin/env bash\n" + "".join(f"o{i}() {{ :; }}\n" for i in range(n))
    put(RATIO_CONF, "ratio 7.5\nsize 4\nfloor 10\nport fleet-dispatch 10 0 .local/src/fleet/src/dispatch\n")
    put(osh, sh(20))
    commit("size base")
    put(ors, code(60))
    checks.append(("size: Rust over the floor with no bash deleted is no port and passes", against() == 0))
    commit("rust only")
    put(osh, sh(10))
    put(ors, code(60) + code(50, "h"))
    rc, out = run("--base", "HEAD")
    checks.append(("size: a change porting over the bar fails, naming both counts",
                   rc == 1 and "size: Rust +50 code lines against script -10, 5.0x here" in out))
    put(ors, code(60) + code(40, "h"))
    checks.append(("size: a change porting at the bar passes", against() == 0))
    opy = ".local/lib/o.py"
    put(opy, "".join(f"x{i} = {i}\n" for i in range(10)))
    commit("python helper")
    put(opy, "# a comment is no code line\n")
    put(osh, sh(9))
    put(ors, code(60) + code(40, "h") + code(40, "p"))
    checks.append(("size: a deleted Python helper counts as script ported (40 against 1 shell + 10 Python)", against() == 0))
    put(opy, "".join(f"x{i} = {i}\n" for i in range(10)))
    put(osh, sh(10))
    put(ors, code(60) + code(9, "h"))
    put(osh, sh(1))
    checks.append(("size: Rust under the floor passes", against() == 0))
    put(ors, code(60) + code(40, "h"))
    put(".local/src/fleet/src/dispatch/m.rs", code(16) + code(80, "p"))
    put(".local/src/fleet-dispatch/d.sh", "#!/usr/bin/env bash\n" + "".join(f"f{i}() {{ :; }}\n" for i in range(9)))
    put(osh, sh(10))
    rc, out = run("--base", "HEAD")
    checks.append(("size: a port tool's own dirs are left to rule 3", rc == 1 and "size:" not in out))
    put(ors, code(60))
    put(osh, sh(20))
    put(".local/src/fleet/src/dispatch/m.rs", code(16))
    put(".local/src/fleet-dispatch/d.sh", "#!/usr/bin/env bash\n" + "".join(f"f{i}() {{ :; }}\n" for i in range(9)))
    hook = ".claude/hooks/h.sh"
    put(hook, sh(10))
    put(ors, code(60) + code(40, "h"))
    put(osh, sh(10))
    commit("a hook")
    put(hook, "#!/usr/bin/env bash\n")
    put(osh, sh(9))
    put(ors, code(60) + code(40, "h") + code(36, "k"))
    checks.append(("size: a hook deleted outside .local counts as script ported (36 against 1 + 10)", against() == 0))
    commit("a hook gone")
    mrs = ".local/src/fleet/src/dispatch/m.rs"
    put(mrs, code(16) + code(80, "q"))
    commit("port crate code")
    put(mrs, code(16))
    put(ors, code(60) + code(40, "h") + code(36, "k") + code(80, "q"))
    put(osh, sh(8))
    checks.append(("size: Rust moved out of a port crate dir is no new Rust (80 moved against 1 shell line)", against() == 0))
    put(mrs, code(16) + code(40, "q"))
    checks.append(("size: Rust a port crate dir keeps still counts where it is copied (40 moved, 40 new against 1)",
                   against() == 1))
    put(RATIO_CONF, "ratio 7.5\nsize abc\n")
    checks.append(("size: a change writing a bad size line fails", against() == 1))
    return checks


def regrown_cases(put, commit, against, dsh):
    """self_test's controls on rule 2 for a tool with no bash at the base; it leaves the tool with some, committed."""
    checks = []
    put(dsh, "#!/usr/bin/env bash\n" + "".join(f"f{i}() {{ :; }}\n" for i in range(10)))
    checks.append(("a fix that gives a tool with no bash at the base some fails", against("--title", "fix(dispatch): x") == 1))
    checks.append(("so it does with no title", against() == 1))
    commit("a tool with bash")
    return checks


def self_test():
    """The negative controls, in a scratch repo, each against its last commit: a planted bridge and
    store-op call, a count over its base, a site re-added after a shrink and a second store-op call on a
    counted line fail, naming the base count; the same sites once committed, a shrink and a renamed
    crate file pass with nothing to edit; no --base refuses; a feat that grows a tool's bash fails where
    a fix passes; and a tool whose bash shrinks may raise its own store-op calls by no more than the
    lines it cut, never a bridge or a call outside its tree. Rule 3: Rust over the floor with no bash
    deleted fails where the same Rust with bash deleted, Rust under the floor, test code and a lowered
    ratio pass; over the bar, a change porting over it fails though the ratio falls; a change writing a
    bad conf line fails, and a bad or missing conf at the base skips. Rule 6: a path added to the allowed
    list, a listed file grown since the base or a new file at a listed path the base lacks fails; a dropped
    path, a cut file, an unlisted grown file and a deleted listed file pass; no list at the base skips."""
    import shutil
    import tempfile
    me = os.path.abspath(__file__)
    d = tempfile.mkdtemp(prefix="port-ratchet.")
    checks = []
    try:
        def put(path, text):
            scratch_put(d, path, text)

        def run(*args):
            return scratch_run(d, me, *args)

        def against(*args):
            return run("--base", "HEAD", *args)[0]

        def commit(msg):
            scratch_commit(d, msg)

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
        checks += moved_controls(d, put, against, commit)
        put(".local/lib/w.sh", '#!/usr/bin/env bash\n_w() { "$AQ" store "$@"; }\nf() { _w op; }\n')
        commit("a lib with its own wrapper")
        put(".local/bin/c", '#!/usr/bin/env bash\nagent-queue store op\n')
        checks.append(("a store-op call added outside a tool fails", against() == 1))
        os.remove(os.path.join(d, ".local/lib/w.sh"))
        checks.append(("the same call moved out of a lib the change deletes passes", against() == 0))
        put(".local/bin/c", '#!/usr/bin/env bash\nagent-queue store op\nagent-queue store op\n')
        checks.append(("more calls than the deleted lib held fail", against() == 1))
        os.remove(os.path.join(d, ".local/bin/c"))
        put(".local/lib/w.sh", '#!/usr/bin/env bash\n_w() { "$AQ" store "$@"; }\nf() { _w op; }\n')
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; aq_store x; }\n')
        checks.append(("a second store-op call on a counted line fails", against() == 1))
        put(".local/src/agent-queue/lib/a.sh", '#!/usr/bin/env bash\nf() { "$AQ_BIN/agent-queue" store op; }\ng() { :; }\n')
        checks.append(("a feat that grows a tool's bash fails", against("--title", "feat(q): more") == 1))
        checks.append(("a fix that grows it passes", against("--title", "fix(q): more") == 0))
        put(".local/src/agent-queue/lib/a.sh", ratchet_git(d, "show", "HEAD:.local/src/agent-queue/lib/a.sh") +
            "# Rust or bash: Rust, agent-queue | carried by: P1 | system: dispatch\n")
        checks.append(("a feat that adds only a verdict line passes", against("--title", "feat(q): verdict") == 0))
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
        commit("lifts")
        put(".local/bin/agent-ask", "#!/usr/bin/env bash\nf() { :; }\ng() { :; }\n")
        commit("entry in bin")
        os.makedirs(os.path.join(d, ".local/src/agent-ask"))
        ratchet_git(d, "mv", ".local/bin/agent-ask", ".local/src/agent-ask/agent-ask")
        os.symlink("../src/agent-ask/agent-ask", os.path.join(d, ".local/bin/agent-ask"))
        checks.append(("an entry moved from .local/bin into the tool's tree is no new bash", against("--title", "feat(ask): move") == 0))
        put(".local/src/agent-ask/more.sh", "#!/usr/bin/env bash\nh() { :; }\n")
        checks.append(("a feat that moves it and adds bash fails", against("--title", "feat(ask): move") == 1))
        commit("entry moved")
        checks += self_test_cases(d, put, commit, run, against)
        dsh, drs = ".local/src/fleet-dispatch/d.sh", ".local/src/fleet/src/dispatch/m.rs"

        def code(n, name="f"):
            return "".join(f"fn {name}{i}() {{}}\n" for i in range(n))

        checks += regrown_cases(put, commit, against, dsh)
        put(drs, code(12))
        rc, out = run("--base", "HEAD")
        checks.append(("no ratio conf at the base skips rule 3, saying so", rc == 0 and "the ratio rule skipped" in out))
        put(drs, "")
        put(RATIO_CONF, "ratio 7.5\nfloor 10\nport fleet-dispatch 10 0 .local/src/fleet/src/dispatch\n")
        commit("ratio base")
        put(drs, code(12))
        rc, out = run("--base", "HEAD")
        checks.append(("Rust over the floor with no bash deleted fails, naming the tool and both ratios",
                       rc == 1 and "ratio fleet-dispatch: Rust +12 against bash -0 since its start, 0.0x at HEAD -> 12.0x here" in out))
        put(dsh, "#!/usr/bin/env bash\n" + "".join(f"f{i}() {{ :; }}\n" for i in range(8)))
        checks.append(("the same Rust with the bash it replaces deleted passes", against() == 0))
        put(dsh, "#!/usr/bin/env bash\n" + "".join(f"f{i}() {{ :; }}\n" for i in range(10)))
        put(drs, code(9))
        checks.append(("Rust under the floor passes", against() == 0))
        put(drs, "")
        put(".local/src/fleet/src/dispatch/tests.rs", code(12))
        put(".local/src/fleet/src/dispatch/n.rs", "#[cfg(test)]\nmod tests {\n" + code(12) + "}\n")
        put(".local/src/fleet-base/src/lib.rs",
            '#[cfg(any(test, feature = "fixtures"))]\npub mod test_util {\n    fn f() { g("lib/a.sh"); }\n}\n')
        checks.append(("a test file, a test module and a fixtures module are not counted", against() == 0))
        put(drs, code(16))
        put(dsh, "#!/usr/bin/env bash\n" + "".join(f"f{i}() {{ :; }}\n" for i in range(9)))
        commit("over")
        put(drs, code(16) + code(12, "g"))
        put(dsh, "#!/usr/bin/env bash\n" + "".join(f"f{i}() {{ :; }}\n" for i in range(7)))
        checks.append(("over the bar, a change porting at or under the bar passes", against() == 0))
        put(dsh, "#!/usr/bin/env bash\n" + "".join(f"f{i}() {{ :; }}\n" for i in range(8)))
        rc, out = run("--base", "HEAD")
        checks.append(("over the bar, a change porting over it fails though the ratio falls",
                       rc == 1 and "this change ports at 12.0x" in out))
        put(dsh, "#!/usr/bin/env bash\n" + "".join(f"f{i}() {{ :; }}\n" for i in range(9)))
        put(drs, code(16))
        checks += size_controls(put, commit, against, run, code)
        put(RATIO_CONF, "ratio 7.5\nfloor ten\n")
        checks.append(("a change writing a bad ratio conf line fails", against() == 1))
        commit("bad conf")
        rc, out = run("--base", "HEAD")
        checks.append(("a bad ratio conf at the base skips rule 3, saying so", rc == 0 and "the ratio rule skipped" in out))
        allowed_cases(d, put, run, against, commit, checks)
        bash_left_cases(put, run, commit, checks)
    finally:
        shutil.rmtree(d, ignore_errors=True)
    bad = [name for name, ok in checks if not ok]
    for name in bad:
        print(f"port-ratchet: self-test: {name}: NO (tests/lint-port-ratchet.py is broken)", file=sys.stderr)
    return 1 if bad else 0


def allowed_paths(text):
    """ALLOWED's paths, one a line, comments left out."""
    return {ln.split()[0] for ln in (text or "").splitlines() if ln.strip() and not ln.startswith("#")}


def allowed_lines(text):
    """A bash file's code lines: not blank, not a comment."""
    return sum(1 for ln in text.splitlines() if ln.strip() and not ln.lstrip().startswith("#"))


def allowed_finding(root, base, changed):
    """(findings, skip note or None) for rule 6."""
    was = read_at(root, ALLOWED, base)
    if was is None:
        return [], f"no {ALLOWED} at {base}, the allowed rule skipped"
    now = allowed_paths(read_at(root, ALLOWED))
    out = []
    added = sorted(now - allowed_paths(was))
    if added:
        out.append(f"allowed: {ALLOWED} gains {', '.join(added)}. The list only shrinks: "
                   "write the file in Rust")
    for p in sorted((now & changed) - set(added)):
        head, then = read_at(root, p), read_at(root, p, base)
        if head is None:
            continue
        if then is None:
            out.append(f"allowed: {p} is new, at a path {ALLOWED} still names from a deleted file. "
                       "Write it in Rust; the freed path allows no new bash")
            continue
        n, b = allowed_lines(head), allowed_lines(then)
        if n > b:
            out.append(f"allowed: {p} has {n} code lines, {b} at {base}. A file {ALLOWED} lists only shrinks: "
                       "write the change in Rust, or cut as many lines as it adds")
    return out, None


def allowed_cases(d, put, run, against, commit, checks):
    """self_test's cases for rule 6."""
    rc, out = run("--base", "HEAD")
    checks.append(("no allowed list at the base skips rule 6, saying so", rc == 0 and "the allowed rule skipped" in out))
    def sh(n, extra=""):
        return "#!/usr/bin/env bash\n# a comment\n\n" + "".join(f"x={i}\n" for i in range(n)) + extra
    put(".local/bin/a", sh(50))
    put(".local/bin/b", sh(60))
    put(".local/bin/u", sh(45))
    put(ALLOWED, "# long files\n.local/bin/a\n.local/bin/b\n")
    commit("list")
    put(ALLOWED, "# long files\n.local/bin/a\n.local/bin/b\n.local/bin/c\n")
    rc, out = run("--base", "HEAD", "--title", "fix: x")
    checks.append(("a path added to the allowed list fails, a fix too", rc == 1 and "gains .local/bin/c" in out))
    put(ALLOWED, "# long files\n.local/bin/a\n.local/bin/b\n")
    put(".local/bin/a", sh(51))
    rc, out = run("--base", "HEAD", "--title", "fix: x")
    checks.append(("a listed file with a code line more than at the base fails, a fix too",
                   rc == 1 and ".local/bin/a has 51 code lines, 50 at HEAD" in out))
    put(".local/bin/a", sh(50, "# one more comment\n\n"))
    put(".local/bin/u", sh(46))
    checks.append(("comments and blanks added to a listed file, or a grown file the list does not name, pass", against() == 0))
    put(".local/bin/a", sh(49))
    os.remove(os.path.join(d, ".local/bin/b"))
    put(ALLOWED, "# long files, fewer\n.local/bin/a\n.local/bin/b\n")
    checks.append(("a cut listed file and a deleted one whose line stays pass", against() == 0))
    put(".local/bin/b", sh(60))
    put(ALLOWED, "# long files, fewer\n.local/bin/b\n")
    checks.append(("a dropped path passes", against() == 0))
    os.remove(os.path.join(d, ".local/bin/b"))
    commit("b deleted, its line kept")
    put(".local/bin/b", sh(5))
    rc, out = run("--base", "HEAD", "--title", "fix: x")
    checks.append(("a new file at a listed path whose file the base deleted fails, a fix too",
                   rc == 1 and ".local/bin/b is new, at a path" in out))
    os.remove(os.path.join(d, ".local/bin/b"))


def bash_left_cases(put, run, commit, checks):
    """self_test's cases for --bash-left, on top of the tree the rules' cases left."""
    end = " | carried by: stays | system: dispatch\n"
    put(RATIO_CONF, "ratio 7.5\nstart 900 2026-12-17\ntotal 5000 2026-12-17\n")
    commit("start")
    rc, before = run("--bash-left", "HEAD")
    base = int(before.split("\n", 1)[0].removeprefix("bash_left=")) if rc == 0 else -1
    total = int(re.search(r"^code_total=(\d+)$", before, re.M).group(1)) if rc == 0 else -1
    put(".local/bin/glue", "#!/usr/bin/env bash\n# a comment\n\nx=1\n// a heredoc line is no code line\ny=2\n# Rust or bash: Bash: glue" + end)
    put(".local/bin/mine.sh", "x=1\ny=2\n# Rust or bash: Bash: not agent system (desktop)" + end)
    put(".config/unmarked.sh", "x=1\ny=2\nz=3\n")
    put(".local/src/t/tests/case.sh", "x=1\n# Rust or bash: Bash: glue" + end)
    put(".local/bin/notes.txt", "x=1\n# Rust or bash: Bash: glue" + end)
    put(".local/bin/p.py", "#!/usr/bin/env python3\n# a comment\n\nx = 1\ny = 2\n")
    put("tests/t.py", "x = 1\n")
    put(".local/src/c/src/lib.rs", "// a comment\n\nfn a() {}\n#[cfg(test)]\nmod tests {\n    fn t() {}\n}\n")
    put(".local/src/c/src/m/tests.rs", "fn t() {}\n")
    put(".local/src/c/tests/it.rs", "fn t() {}\n")
    commit("bash left")
    rc, out = run("--bash-left", "HEAD")
    checks.append(("bash_left counts the glue file's code lines only, and lists the unmarked one",
                   rc == 0 and base >= 0 and out.startswith(f"bash_left={base + 2}\nbash_left_note=start 900 on 2026-12-17; ")
                   and "unmarked 3 .config/unmarked.sh\n" in out))
    # bash 2 + 2 + 3 (glue, not agent system, unmarked), Python 2, Rust 1; tests, test modules, comments and blanks none
    checks.append(("code_total counts the code lines of bash, Python and Rust only, beside its start",
                   rc == 0 and total >= 0 and f"\ncode_total={total + 10}\ncode_total_note=start 5000 on 2026-12-17\n" in out))
    checks.append(("bash_left with no such revision exits 2", run("--bash-left", "nosuchrev")[0] == 2))


def storeop_tool(key):
    """The tool of a storeop count under .local/src/<tool>/, else None: only those may be lifted (rule 1)."""
    parts = key[1].split("/")
    if key[0] == "storeop" and parts[:2] == [".local", "src"] and len(parts) > 3 and parts[2] in TOOLS:
        return parts[2]
    return None


def site_counts(root, files, rev=None):
    out = {("bridge", p): n for p, n in bridges(bridge_sites(root, files, rev)).items()}
    out.update({("storeop", p): n for p, n in storeops(root, files, rev).items()})
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--root", default=os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    ap.add_argument("--base", default=None)
    ap.add_argument("--title", default=None)
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--bash-left", metavar="REV", default=None)
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if a.bash_left:
        return print_bash_left(os.path.abspath(a.root), a.bash_left)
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

    named = named_in_place(bridge_sites(root, now_c), bridge_sites(root, then_c, a.base))

    up = {key: grew.get(key, 0) - was.get(key, 0) for key in set(grew) | set(was)}
    rise = collections.Counter()
    for key, n in up.items():
        if storeop_tool(key) and n > 0:
            rise[storeop_tool(key)] += n
    # A tool whose bash shrinks by at least as many lines as its store-op calls rise: each call
    # stands for a body deleted, so a one-line cut buys one call, not a free hand.
    lifted = {t for t in TOOLS if 0 < rise[t] <= then[t] - now[t]}
    # Store-op calls in a file the change deletes, moved to its callers when the file goes: the
    # crossings stay as many, so as many rises elsewhere are a move, not a new call.
    moved = sum(n for (kind, path), n in was.items() if kind == "storeop" and path not in files)

    out = []
    for key in sorted(k for k, n in up.items() if n > 0):
        kind, path = key
        n, t = have.get(key, 0), storeop_tool(key)
        if t in lifted:
            print(f"port-ratchet: {kind} {path}: {n - up[key]} at {a.base} -> {n} here, allowed: {t} cuts {then[t] - now[t]} lines of bash for {rise[t]} store-op call(s)")
            continue
        if kind == "storeop" and up[key] <= moved:
            moved -= up[key]
            print(f"port-ratchet: {kind} {path}: {n - up[key]} at {a.base} -> {n} here, allowed: moved from a file this change deletes")
            continue
        if kind == "bridge" and up[key] <= named[path]:
            print(f"port-ratchet: {kind} {path}: {n - up[key]} at {a.base} -> {n} here, allowed: {named[path]} sourcing script(s) that named no lib name it in place")
            continue
        out.append(f"{kind} {path}: {n - up[key]} at {a.base} -> {n} here. The port adds no {kind}; port the callee instead")
    out += [f"lines {t}: 0 -> {now[t]}. {t} is all Rust: write it in the fleet crate" for t in TOOLS if now[t] and not then[t]]
    if a.title is not None:
        fix = FIX_TITLE.match(a.title) is not None
        for t in TOOLS:
            if now[t] > then[t] > 0:
                if fix:
                    print(f"port-ratchet: {t} grows {then[t]} -> {now[t]} lines of bash, allowed for a fix")
                else:
                    out.append(f"lines {t}: {then[t]} -> {now[t]}. A non-fix change to a tool the port targets adds no net bash: write it in Rust, or delete as much as it adds")
    else:
        print("port-ratchet: no PR title, the lines rule skipped")
    cases, cases_then = tool_cases(root, now_c), tool_cases(root, then_c, a.base)
    for t in TOOLS:
        rose = cases[t] - cases_then[t]
        if rose <= 0:
            continue
        if now[t] and (a.title is None or FIX_TITLE.match(a.title)):
            print(f"port-ratchet: {t} gains {rose} bats case(s), allowed: it still has bash, and the title is " + ("a fix" if a.title else "not given"))
            continue
        out.append(f"cases {t}: {rose} more bats case(s) than at {a.base}. Test it in Rust, beside the code; a case that proves the command line itself replaces one a Rust test covers")
    found, skipped = ratio_findings(root, a.base, files, now_c, then_c)
    out += found
    if skipped:
        print(f"port-ratchet: {skipped}")
    found, skipped = allowed_finding(root, a.base, changed)
    out += found
    if skipped:
        print(f"port-ratchet: {skipped}")
    for line in out:
        print(f"port-ratchet: {line}", file=sys.stderr)
    if out:
        print("port-ratchet: rules: tests/lint-port-ratchet.py header", file=sys.stderr)
        return 1
    print(f"port-ratchet: {sum(n for k, n in have.items() if k[0] == 'bridge')} bridges, {sum(n for k, n in have.items() if k[0] == 'storeop')} store-op calls, none new against {a.base}")
    return 0

if __name__ == "__main__":
    sys.exit(main())
