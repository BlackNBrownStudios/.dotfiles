#!/usr/bin/env python3
"""The hard-coded policy lint: a policy-shaped default in code is a settings row, or says why it is not.

    lint-policy-defaults.py [--registry FILE] --base REV | --no-base
    lint-policy-defaults.py [--registry FILE] FILE...

A policy-shaped default is a shell `${NAME:-<number>}` or `${NAME:=<number>}`, or a Rust
`const NAME: <int or float type> = ...`, in a tracked file under .local/bin, .local/lib or .local/src (no
FILE: all of them). Out of scope: .md files, a link whose target is a scanned file, a .rs file under a
tests/ directory, named tests.rs or *_tests.rs (a test mod in its own file), or from the line that heads
its inline test module (.local/lib/rust_tests.py; a test sets the numbers its cases need, no
operator tunes them), and every other shape (a Duration const, a Python or TOML default). Each one is
covered when it is:

- a settings registry row of its tool: a row whose key ends in .NAME, or whose key behind its conf's
  prefix is NAME (dispatch.MAX_LOAD is DISPATCH_MAX_LOAD), and whose `file` is this file or
  whose `file` or `reader` names its tool (.local/src/<tool>/..., .local/bin/<tool>, .local/lib/<tool>.sh).
  For a shell default alone on its line, NAME may be the variable it is assigned to instead;
- marked as mechanism: a `# mechanism: <reason>` (`// mechanism: <reason>` in Rust) comment on its line
  or the comment line right above, the line holding that one default, the number being how the code
  works (a retry count, a poll interval, a display width), where an operator has nothing to choose.

The uncovered ones only shrink: with --base REV (tests/lint.sh passes its rule-5 base), a file holding
more uncovered defaults of a NAME than it held at REV fails, naming both counts, unless its tool as a whole holds no
more of that NAME than at REV (a move between the tool's files, as a split does), with REV's registry
read at REV. The ones in the tree when the lint landed (plan deep-bubbling-barto P16) stay until a PR
gives each a row or a marker, and that PR edits nothing else, so no two PRs share a file to race on
(ar-10691). With FILE arguments every uncovered default fails (there is no REV to count against). The
whole tree needs --base, or --no-base (a checkout with no base: tests/lint.sh in a merge queue run), which
skips this count and says so but still runs the start-path rule below; with neither it refuses, exit 2.

The start-path rule (plan plsea-look-at-all-composed-chipmunk): in the files a dispatch start runs through
(START_PATH), a time limit is one more shape: a ${NAME:-<n>} or ${NAME:=<n>} default, a NAME=$((...)) assignment,
a NAME=<n> assignment, a literal `timeout <n>`, or a Rust const of <n> or "<n>", where NAME reads as a time (TIME_NAME) and <n> is not 0 (0 is no limit). Each one
carries `# measured: <evidence> p99 <N>s` on its line or in the comment block above, and a numeric limit is at least
twice that p99. A mechanism: marker or a settings row does not pass it: #5454 set an assumed 90 s on `wt new
--host` under a mechanism: marker, and starts that took 81 to 90 s failed 264 times (2026-12-11..13). The ones in
the tree when the rule landed are in tests/start-path-limits.baseline, which only shrinks: a line no limit
needs fails, and with --base so does a line the baseline at REV did not have.

The limit rule (the human's ask, 2026-12-22): work waits only for load or cost, for its own order, or for a fact.
So a default whose NAME says it is a limit (LIMIT_NAME: MAX, CAP, LIMIT, QUOTA, RESERVE, SLOTS), and a plain
`NAME=<n>` of such a NAME too, says which of those it is: `# limit(<class>): <reason>` on its line or the comment
line right above, <class> one of LIMIT_CLASSES. `size` bounds one read, batch or display, and no work waits on it.
A settings row or a mechanism: marker does not pass it, since both let a cap back in. The ones with no class are
counted against --base REV like the uncovered defaults, so they only shrink. Each gate dispatch can hold a row or
an item on (.config/fleet-dispatch/gates.tsv) carries one of GATE_CLASSES in its class column.

The unset-setting rule (plan failed-jobs-graceful-parasol P4, widened by plan i-want-eo-queue-parsed-haven P4): a
setting nothing sets is a constant written as a knob. It covers every Rust read of an environment NAME (std::env::var,
a crate env helper, a local fn or closure that hands its &str parameter to one, or a row of a DEFAULTS table in
fleet-bench's conf.rs, whose own conf:: reads are no environment) and, in shell and Python, a switch: a read of a
NAME that holds one of SWITCH_WORDS between underscores (a limit, a time or a count), as a shell numeric default
or an os.environ read. One fails unless something sets NAME, a `# set-by: <where>` (`// set-by:` in Rust) on its
line or the comment line above names a setter outside this repo, or, for a Rust read, a doc names it (a tracked
.md or usage.txt: a setting a doc tells the human about is one they may set by hand).
A setter is a NAME= assignment (an env prefix, a conf line, systemd Environment=), an export list, a Rust or Python
setter call or a call of a local fn that hands its &str parameter to one, a Rust `("NAME", value)` tuple (the envs a
Command takes; a call `f("NAME", v)` is no tuple), or a JSON or dict key, in any tracked file
but this lint's plants (PLANTS); a line that reads NAME does not set it. With --base REV these are counted against
REV like the uncovered defaults, so they only shrink; with FILE arguments only the named files set or document
anything (a run stays fast and does not depend on the tree). Exit 0
clean, 1 on a finding, 2 on a usage or read error. Usage: settings.md, "Hard-coded
policy lint". Why: a number an operator would tune, hidden in code, is a switch no page shows and no
`who` guards (the plan's Context).
"""
import argparse
import collections
import functools
import json
import os
import re
import subprocess
import sys

from ratchet_git import ratchet_git, renamed_since

sys.path.insert(0, os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", ".local", "lib"))
from rust_tests import heads_test_module  # noqa: E402

SCOPE = (".local/bin", ".local/lib", ".local/src")
SHELL_DEFAULT = re.compile(r"\$\{([A-Z_][A-Z0-9_]*):[-=][0-9]+(?:\.[0-9]+)?\}")
RUST_CONST = re.compile(r"^\s*(?:pub(?:\([a-z]+\))?\s+)?const\s+([A-Z_][A-Z0-9_]*)\s*:\s*(?:[iu](?:8|16|32|64|128|size)|f32|f64)\s*=")
# The variable a shell default is assigned to, which a row may name instead of the env var behind it
# (kpi.x is X="${ENV_X:-3600}").
SHELL_ASSIGN = re.compile(r"^\s*(?:(?:local|export|readonly|declare(?:\s+-[a-zA-Z]+)?)\s+)?([A-Z_][A-Z0-9_]*)=")
MARKER = re.compile(r"(?:#|//)\s*mechanism:\s*\S")
# On the start path a measured: marker stands in for mechanism:, because scan_start_path holds it to its p99.
START_MARKER = re.compile(r"(?:#|//)\s*(?:mechanism|measured):\s*\S")
# The limit rule: a NAME that reads as a limit, and the closed list of what a limit may be for.
LIMIT_NAME = re.compile(r"(?:^|_)(?:MAX|CAP|LIMIT|QUOTA|RESERVE|SLOTS)(?:_|$)")
GATE_CLASSES = ("load", "cost", "order", "fact")
LIMIT_CLASSES = GATE_CLASSES + ("size",)
LIMIT_MARKER = re.compile(r"(?:#|//)\s*limit\((?:" + "|".join(LIMIT_CLASSES) + r")\):\s*\S")
LIMIT_LITERAL = re.compile(r"^\s*(?:(?:local|export|readonly|declare(?:\s+-[a-zA-Z]+)?)\s+)?([A-Z_][A-Z0-9_]*)\s*=\s*[0-9][0-9_]*(?:\.[0-9]+)?(?![\w.])")
GATES = ".config/fleet-dispatch/gates.tsv"
# The start-path rule's files: fleet-dispatch and the Rust ssh layer under it.
START_PATH = ("/.local/src/fleet-dispatch/", "/.local/src/fleet-store/src/hosts.rs", "/.local/src/fleet/src/host_ssh.rs")
TIME_NAME = re.compile(r"SECS|_S$|TIMEOUT|DEADLINE|WAIT")
# A Rust time limit: a const number, or a number as text (an argument of timeout or ssh). FRESH and RETRY name a
# cadence, when to read again, and end no call.
RUST_TIME = re.compile(r'^\s*(?:pub(?:\([a-z]+\))?\s+)?const\s+([A-Z_][A-Z0-9_]*)\s*:[^=]+=\s*"?([0-9][0-9_]*(?:\.[0-9]+)?)"?\s*;')
CADENCE_NAME = re.compile(r"(?:^|_)(?:FRESH|RETRY)(?:_|$)")
SHELL_DEFAULT_VALUE = re.compile(r"\$\{([A-Z_][A-Z0-9_]*):[-=]([0-9]+(?:\.[0-9]+)?)\}")
SHELL_LITERAL = re.compile(r"^\s*(?:(?:local|export|readonly)\s+)?([A-Z_][A-Z0-9_]*)=([0-9]+(?:\.[0-9]+)?)(?![\w.])")
SHELL_ARITH = re.compile(r"^\s*(?:(?:local|export|readonly)\s+)?([A-Z_][A-Z0-9_]*)=\$\(\(")
LITERAL_TIMEOUT = re.compile(r"(?<![\w-])timeout\s+(?:-[a-zA-Z]+\s+(?:[0-9]+[smh]?\s+)?)*([0-9]+(?:\.[0-9]+)?)(?![\w.])")
MEASURED = re.compile(r"(?:#|//)\s*measured:\s*\S.*?\bp99\s+([0-9]+(?:\.[0-9]+)?)s\b")
# The unset-setting rule: in shell and Python, a read of an environment switch whose NAME reads as a limit, time or
# count, which nothing in the tree sets. One of these words between underscores makes the name such a switch.
SWITCH_WORDS = frozenset(
    "MAX MIN CAP LIMIT QUOTA RESERVE SLOTS FLOOR "
    "S SEC SECS SECONDS MS MINS MINUTES H HOURS DAYS TIMEOUT DEADLINE WAIT TTL INTERVAL AGE DELAY BACKOFF STALE "
    "N COUNT TRIES RETRIES ATTEMPTS BATCH TOP KEEP LINES ROWS ITEMS DEPTH PCT THRESHOLD".split())
# A Rust read is a call of std::env::var or a crate env helper (RUST_HELPERS) with a NAME literal, under any path but
# conf::, fleet-bench's settings table (bench/native/conf.rs), whose reads are its table rows (DEFAULTS_TABLE), or of a fn
# or closure of the same file that hands its &str parameter to one of those (land's knob, acct's seconds).
RUST_HELPERS = ("var", "var_os", "var_or", "env_set", "env_or", "env_path", "env_dir", "state_dir", "home_state_dir",
                "number", "env_secs", "whole", "env_int", "env_num", "env_epoch", "process_env", "xdg", "env")
RUST_NAMED = r'"([A-Z_][A-Z0-9_]*)"'


def rust_read(helpers):
    return re.compile(r'(?<![\w.:!])(?:(?!conf::)[a-z_]+::)*(?:' + "|".join(map(re.escape, sorted(helpers)))
                      + r')(?:::<[^>]*>)?\(\s*' + RUST_NAMED)


RUST_READ = rust_read(RUST_HELPERS)
RUST_ANY_READ = re.compile(r'(?<![\w.:!])(?:[a-z_]+::)*(?:' + "|".join(RUST_HELPERS) + r')(?:::<[^>]*>)?\(\s*&?(\w+)\b')
RUST_LOCAL = re.compile(r'\bfn\s+(\w+)(?:<[^>]*>)?\(\s*(\w+)\s*:\s*&(?:\'static\s+)?str\b|\blet\s+(\w+)\s*=\s*\|\s*(\w+)\s*:\s*&str\s*\|')
# A row of a `const <X>DEFAULTS: &[(&str, &str)]` table: fleet-bench's settings, each a read of KEY.
DEFAULTS_TABLE = re.compile(r'^\s*(?:pub(?:\([a-z]+\))?\s+)?const\s+\w*DEFAULTS\s*:\s*&\[\(&str,\s*&str\)\]')
RUST_PAIR = re.compile(r'(?<![\w>!?)\]])\(\s*' + RUST_NAMED + r'\s*,')
TABLE_ROW = re.compile(r'^\s*\(\s*' + RUST_NAMED + r'\s*,')
# The name a std::env::set_var or a Command's env() call takes: a local fn that hands it its parameter sets.
RUST_SET_ARG = re.compile(r'(?:\.env|\bset_var)\(\s*&?(\w+)\b')
# The head of a const or static array: its rows run to `];`.
CONST_TABLE = re.compile(r'^\s*(?:pub(?:\([a-z]+\))?\s+)?(?:const|static)\s+\w+\s*:[^=]*=\s*&?\[')
PAIR_HEAD = re.compile(r'^\s*' + RUST_NAMED + r'\s*,\s*$')
PY_READ = re.compile(r"""os\.(?:environ\.get|getenv)\(\s*["']([A-Z_][A-Z0-9_]*)["']|os\.environ\[\s*["']([A-Z_][A-Z0-9_]*)["']\s*\](?!\s*=[^=])""")
# What sets a NAME: a shell or conf assignment (an env prefix, a systemd Environment= or a docker -e too), an
# export, a Rust or Python setter call, an environ item assigned, or a JSON or dict key.
SETTER = re.compile(r"""(?<![\w$.{-])([A-Z_][A-Z0-9_]*)=(?!=)|"""
                    r"""(?:\.env|set_var|setdefault|putenv)\(\s*["']([A-Z_][A-Z0-9_]*)["']|"""
                    r"""environ\[\s*["']([A-Z_][A-Z0-9_]*)["']\s*\]\s*=(?!=)|["']([A-Z_][A-Z0-9_]*)["']\s*:""")
# An export names every NAME after it (export A B C), each of which the caller then hands on.
EXPORT = re.compile(r"\bexport\s+((?:-[a-z]+\s+)?(?:[A-Z_][A-Z0-9_]*(?:=\S*)?[ \t]*)+)")
SET_BY = re.compile(r"(?:#|//)\s*set-by:\s*\S")
# The files that hold this lint's planted lines, which set nothing.
PLANTS = ("tests/unit/lint_policy_defaults.bats", "tests/lint.sh")


def tool_of(path):
    """The tool a file under the scope belongs to: .local/src/<tool>/..., .local/bin/<tool>, .local/lib/<tool>.sh."""
    parts = path.split("/")
    if len(parts) >= 3 and parts[0] == ".local":
        return parts[2] if parts[1] == "src" else os.path.splitext(parts[2])[0]
    return os.path.splitext(os.path.basename(path))[0]


def registry_rows(text):
    """NAME -> the rows that speak for it: by their key's last part, and by their key behind its conf's prefix."""
    reg = json.loads(text)
    confs = reg.get("confs") or {}
    rows = collections.defaultdict(list)
    for row in reg.get("settings") or []:
        key = row.get("key") or ""
        group, _, rest = key.partition(".")
        rows[key.rsplit(".", 1)[-1]].append(row)
        conf = confs.get(row.get("conf") or group) or {}
        if conf.get("prefix") and not conf.get("dir"):
            rows[conf["prefix"] + rest].append(row)
    return rows


def has_row(rows, name, path):
    """A row of NAME belongs to PATH: its file is PATH, or its file or reader names PATH's tool."""
    tool = re.compile(r"(?<![\w-])" + re.escape(tool_of(path)) + r"(?![\w-])")
    for row in rows.get(name, ()):
        where = row.get("file") or ""
        if where == path or tool.search(where) or tool.search(row.get("reader") or ""):
            return True
    return False


# The per-file scans below are cached by (path, text): the base pass reads each file the change left alone as the work
# tree has it, and the whole-tree setter pass re-reads the scanned files, so only a changed file is scanned twice (ar-12203).
@functools.cache
def hits(path, text):
    return tuple(_hits(path, text))


def _hits(path, text):
    """(NAME, alias, line number, marked, limit) for each policy-shaped default in one file's text. alias is
    the shell variable the default is assigned to and marked a mechanism: comment (a limit(<class>): one for a
    limit), each only for a line that holds one default. limit is whether NAME or alias reads as a limit."""
    rust = path.endswith(".rs")
    if rust and ("/tests/" in "/" + path or re.search(r"(^|/|_)tests\.rs$", path)):
        return
    lines = text.splitlines()
    start = on_start_path(path)
    marker = START_MARKER if start else MARKER
    above = []  # the comment lines right above: one on the general rule, the whole block on the start path
    for n, line in enumerate(lines, 1):
        if rust:
            if heads_test_module(lines, n - 1):
                return
            m = RUST_CONST.match(line)
            found, alias = ([m.group(1)] if m else []), None
        else:
            found = SHELL_DEFAULT.findall(line)
            m = SHELL_ASSIGN.match(line)
            alias = m.group(1) if m and len(found) == 1 else None
            if not found:
                m = LIMIT_LITERAL.match(line)
                found = [m.group(1)] if m and LIMIT_NAME.search(m.group(1)) else []
        near = [line, *(above if start else above[-1:])]
        marked = len(found) == 1 and any(marker.search(c) for c in near)
        classed = len(found) == 1 and any(LIMIT_MARKER.search(c) for c in near)
        for name in found:
            limit = bool(LIMIT_NAME.search(name) or (alias and LIMIT_NAME.search(alias)))
            yield name, alias, n, (classed if limit else marked), limit
        above = above + [line] if line.lstrip().startswith(("#", "//")) else []


def is_switch(name):
    return any(w in SWITCH_WORDS for w in name.split("_"))


def rust_locals(text, call):
    """Each fn or closure of one Rust file whose body hands its first &str parameter to CALL (a regex whose one
    group is the argument)."""
    local = set()
    for m in RUST_LOCAL.finditer(text):
        name, param = (m.group(1), m.group(2)) if m.group(1) else (m.group(3), m.group(4))
        body = text[m.end():m.end() + 800]
        # A fn's body runs to the next fn, a closure's to the end of its statement.
        body = re.split(r"\n\s*(?:pub(?:\([a-z]+\))?\s+)?fn\s", body)[0] if m.group(1) else body.split(";\n")[0]
        if name not in RUST_HELPERS and param in call.findall(body):
            local.add(name)
    return frozenset(local)


def rust_helpers(text):
    """The env helpers one Rust file calls beyond RUST_HELPERS: its fns and closures that read their name."""
    return rust_locals(text, RUST_ANY_READ)


def rust_set_calls(text):
    """A regex for the calls one Rust file's own setters take, `set("NAME", v)` where `fn set(k: &str, v: &str)`
    hands k to set_var or env, or None when it has none."""
    local = rust_locals(text, RUST_SET_ARG)
    return re.compile(r'(?<![\w.:])(?:' + "|".join(sorted(local)) + r')\(\s*' + RUST_NAMED) if local else None


@functools.cache
def rust_read_of(local):
    return rust_read(RUST_HELPERS + tuple(local)) if local else RUST_READ


def line_reads(path, line, local=frozenset()):
    """The switch NAMEs one line reads: every Rust env read (LOCAL the file's own helpers), a shell numeric
    default or a Python environ read of a limit, time or count."""
    if path.endswith(".rs"):
        return rust_read_of(local).findall(line)
    if path.endswith(".py"):
        names = [a or b for a, b in PY_READ.findall(line)]
    else:
        names = SHELL_DEFAULT.findall(line)
    return [n for n in names if is_switch(n)]


@functools.cache
def switch_reads(path, text):
    return tuple(_switch_reads(path, text))


def _switch_reads(path, text):
    """(NAME, line number, set-by marked) for each switch read in one file's text, past the same test files and
    test mods hits() skips."""
    rust = path.endswith(".rs")
    if rust and ("/tests/" in "/" + path or re.search(r"(^|/|_)tests\.rs$", path)):
        return
    lines = text.splitlines()
    local = rust_helpers(text) if rust else frozenset()
    above, table, opened = "", False, False
    for n, line in enumerate(lines, 1):
        if rust and heads_test_module(lines, n - 1):
            return
        names = line_reads(path, line, local)
        if rust:
            table = (table or bool(DEFAULTS_TABLE.match(line))) and not line.strip().startswith("];")
            # rustfmt splits a long row as it splits a pair: `(` alone on a line, then `"NAME",`
            m = table and (TABLE_ROW.match(line) or (opened and PAIR_HEAD.match(line)))
            names = names + [m.group(1)] if m else names
            opened = line.strip() == "("
        for name in names:
            yield name, n, bool(SET_BY.search(line) or SET_BY.search(above))
        above = line if line.lstrip().startswith(("#", "//")) else ""


def setters(texts):
    """Every NAME some file of the tree sets, a match on a line that also reads that NAME left out
    (X="${X:-5}" sets nothing)."""
    return set().union(*(file_setters(path, text) for path, _rel, text in texts))


@functools.cache
def file_setters(path, text):
    """The NAMEs one file's text sets, as setters() counts them. In Rust a `("NAME", value)` pair is one too (the
    pairs a Command's envs() takes), but for a row of a const or static table or a test module."""
    out = set()
    if not any(c in text for c in ("=", ":", "export", "env(", "set_var(", "putenv(", "setdefault(", '("')):
        return frozenset()
    rust, table, opened, tests = path.endswith(".rs"), False, False, False
    set_call = rust_set_calls(text) if rust else None
    lines = text.replace("\\\n", " ").splitlines()
    for i, line in enumerate(lines):
        found = {g for m in SETTER.findall(line) for g in m if g}
        found |= {n for m in EXPORT.findall(line) for n in re.findall(r"(?<![\w$-])[A-Z_][A-Z0-9_]*", m)}
        if rust:
            # A const or static table (a DEFAULTS table, a registry) and a test module hold rows, not env pairs.
            table = (table or bool(CONST_TABLE.match(line))) and not line.strip().startswith("];")
            tests = tests or heads_test_module(lines, i)
            # rustfmt splits a long pair: `(` alone on a line, then `"NAME",` on the next
            head = PAIR_HEAD.match(line) if opened else None
            if not (table or tests):
                found |= set(RUST_PAIR.findall(line)) | ({head.group(1)} if head else set())
            opened = line.strip() == "("
            found |= set(set_call.findall(line)) if set_call else set()
        if found:
            read = set(line_reads(path, line)) | set(SHELL_DEFAULT.findall(line))
            out |= found - read
    return frozenset(out)


def tree_texts(root, rev=None):
    """(path, path, text) for each tracked text file, at REV when given (a file unchanged since REV read
    from the work tree)."""
    files = ratchet_git(root, "-c", "core.quotePath=false", "ls-files", "-z").split("\0")
    changed = set()
    if rev:
        changed = set(ratchet_git(root, "-c", "core.quotePath=false", "diff", "--name-only", "--no-renames", rev).splitlines())
        files = ratchet_git(root, "-c", "core.quotePath=false", "ls-tree", "-r", "-z", "--name-only", rev).split("\0")
    for path in filter(None, files):
        if path in PLANTS:
            continue
        try:
            if path in changed:
                data = subprocess.run(["git", "-C", root, "show", f"{rev}:{path}"], check=True, capture_output=True).stdout
            else:
                full = os.path.join(root, path)
                if os.path.islink(full) or not os.path.isfile(full):
                    continue
                with open(full, "rb") as f:
                    data = f.read()
            yield path, path, data.decode("utf-8")
        except (UnicodeDecodeError, subprocess.CalledProcessError):
            continue


def is_doc(path):
    """A doc the human reads: a .md file, or a tool's usage.txt (the text its --help prints)."""
    return path.endswith(".md") or os.path.basename(path) == "usage.txt"


def documented(texts):
    """Every NAME a tracked doc names: a setting a doc tells the human about is one they may set by hand."""
    return set().union(*(doc_names(path, text) for path, _rel, text in texts if is_doc(path)))


@functools.cache
def doc_names(path, text):
    """The NAMEs one doc tells the human about: in markdown a NAME written as code (`NAME`, `$NAME`, `NAME=...`),
    so a bare word in prose is none; in a usage.txt, help text the human reads at the prompt, any NAME."""
    if path.endswith(".md"):
        return frozenset(re.findall(r"`\$?([A-Z_][A-Z0-9_]*)(?:=[^`]*)?`", text))
    return frozenset(re.findall(r"(?<![\w-])[A-Z_][A-Z0-9_]*(?![\w-])", text))


def listed_docs(files, whole):
    """(path, path, text) for each doc FILE argument (the whole tree reads its docs through tree_texts)."""
    for path in [] if whole else files:
        if is_doc(path):
            with open(path, encoding="utf-8") as f:
                yield path, path, f.read()


def scan_unset(texts, rows, set_names, doc=frozenset()):
    """(unset, first line): each (file, NAME) switch read that no row covers, no set-by: marker passes and
    nothing in SET_NAMES sets; a Rust read of a NAME in DOC (documented) passes too."""
    unset, first = collections.Counter(), {}
    for path, rel, text in texts:
        for name, n, marked in switch_reads(rel, text):
            if marked or name in set_names or has_row(rows, name, rel) or (rel.endswith(".rs") and name in doc):
                continue
            unset[(path, name)] += 1
            first.setdefault((path, name), n)
    return unset, first


def parse_baseline(text):
    """The baseline as a count per (file, NAME): a default that appears twice in a file has two lines."""
    out = collections.Counter()
    for line in text.splitlines():
        line = line.strip()
        if line and not line.startswith("#"):
            parts = line.split()
            if len(parts) != 2:
                raise ValueError(f"baseline line is not '<file> <NAME>': {line}")
            out[tuple(parts)] += 1
    return out


def head_texts(root, files, whole):
    """(path, rel, text) for each file to scan in the work tree; rel is the repo-relative path the checks read."""
    tracked = set(files) if whole else set()
    for path in files:
        full = os.path.join(root, path) if whole else path
        if path.endswith(".md"):
            continue
        # A link is counted at its target when that is scanned too (a split tool's .local/bin link is
        # its .local/src/<tool>/<tool> entry); one pointing elsewhere is read through.
        if os.path.islink(full) and os.path.relpath(os.path.realpath(full), root) in tracked:
            continue
        try:
            with open(full, encoding="utf-8") as f:
                text = f.read()
        except (UnicodeDecodeError, IsADirectoryError):
            continue
        except OSError:
            if whole:
                continue  # a tracked file deleted in the work tree
            raise
        # Under the root, the checks read the repo-relative path, so a checkout's own parents never count.
        rel = os.path.relpath(full, root) if os.path.abspath(full).startswith(root + os.sep) else path
        yield path, rel, text


def base_texts(root, base, head):
    """(path, rel, text) for each file to scan at BASE: one changed since BASE read at BASE, the rest as
    the work tree has them (unchanged, they read the same), so only the changed files cost a git call. A file
    renamed since BASE is counted under its new path, so a move (a module to another crate) adds no default."""
    changed = set(ratchet_git(root, "-c", "core.quotePath=false", "diff", "--name-only", "--no-renames", base).splitlines())
    moved = renamed_since(root, base)
    now = {path: (rel, text) for path, rel, text in head}
    for entry in ratchet_git(root, "-c", "core.quotePath=false", "ls-tree", "-r", base, "--", *SCOPE).splitlines():
        meta, path = entry.split("\t", 1)
        if path.endswith(".md"):
            continue
        if path not in changed:
            if path in now:  # else the work tree skips it too (a link to a scanned file, not UTF-8)
                yield (path, *now[path])
            continue
        if meta.startswith("120000"):
            continue  # a link changed since BASE: its target is counted on its own
        try:
            text = subprocess.run(["git", "-C", root, "show", f"{base}:{path}"], check=True, capture_output=True).stdout.decode("utf-8")
            yield moved.get(path, path), path, text
        except UnicodeDecodeError:
            continue


def scan_defaults(texts, rows):
    """(uncovered, unclassed, first line, counts): uncovered counts each (file, NAME) default with no row and no
    marker, unclassed each limit with no class."""
    open_hits, unclassed, first = collections.Counter(), collections.Counter(), {}
    counts = collections.Counter()
    for path, rel, text in texts:
        for name, alias, n, marked, limit in hits(rel, text):
            counts["total"] += 1
            if limit:
                counts["classed" if marked else "unclassed"] += 1
                if not marked:
                    unclassed[(path, name)] += 1
                    first.setdefault((path, name), n)
            elif has_row(rows, name, rel) or (alias and has_row(rows, alias, rel)):
                counts["rows"] += 1
            elif marked:
                counts["marked"] += 1
            else:
                open_hits[(path, name)] += 1
                first.setdefault((path, name), n)
    return open_hits, unclassed, first, counts


def net_gains(new, head, base):
    """NEW less the gains a move explains: a NAME whose count across its tool (tool_of) did not grow moved between
    that tool's files, as a split into submodules does, and was not added."""
    def by_tool(c):
        agg = collections.Counter()
        for (f, name), k in c.items():
            agg[(tool_of(f), name)] += k
        return agg
    h, b = by_tool(head), by_tool(base)
    return collections.Counter({(f, name): k for (f, name), k in new.items() if h[(tool_of(f), name)] > b[(tool_of(f), name)]})


def bad_gates(path):
    """Each gate row whose class column is not one of GATE_CLASSES."""
    out = []
    with open(path, encoding="utf-8") as f:
        for n, line in enumerate(f, 1):
            cols = line.rstrip("\n").split("\t")
            if line.strip() and not line.startswith("#") and (len(cols) != 4 or cols[2] not in GATE_CLASSES):
                out.append(f"{path}:{n}: {cols[0]}: class {cols[2] if len(cols) == 4 else 'missing'}")
    return out


def grown_since(root, base, baseline_path, baseline):
    """The baseline lines BASE's baseline did not have; None when BASE has no baseline yet."""
    ratchet_git(root, "rev-parse", "--verify", "--quiet", f"{base}^{{commit}}")
    rel = os.path.relpath(os.path.abspath(baseline_path), root)
    try:
        before = parse_baseline(ratchet_git(root, "show", f"{base}:{rel}"))
    except subprocess.CalledProcessError:
        return None
    return baseline - before


def on_start_path(path):
    return any(p in "/" + path for p in START_PATH)


def rust_limits(line):
    """(NAME, value) for the time limit one Rust line sets."""
    m = RUST_TIME.match(line)
    if not m or not TIME_NAME.search(m.group(1)) or CADENCE_NAME.search(m.group(1)):
        return []
    return [(m.group(1), float(m.group(2)))]


def shell_limits(line):
    """(NAME, value or None) for each time limit one shell line sets."""
    code = line.split(" #", 1)[0] if not line.lstrip().startswith("#") else ""
    found = [(name, float(v)) for name, v in SHELL_DEFAULT_VALUE.findall(code) if TIME_NAME.search(name)]
    m = SHELL_LITERAL.match(code)
    if m and TIME_NAME.search(m.group(1)):
        found.append((m.group(1), float(m.group(2))))
    m = SHELL_ARITH.match(code)
    if m and TIME_NAME.search(m.group(1)):
        found.append((m.group(1), None))
    return found + [("timeout", float(v)) for v in LITERAL_TIMEOUT.findall(code)]


def start_limits(text, rust=False):
    """(NAME, line number, value or None, measured p99 or None) for each time limit in one start-path file's
    text. NAME is `timeout` for a literal one; a $((...)) assignment has no value to compare."""
    block = []  # the contiguous comment lines right above, any of which may hold the measured: marker
    comment = "//" if rust else "#"
    lines = text.splitlines()
    for n, line in enumerate(lines, 1):
        if rust and heads_test_module(lines, n - 1):
            return
        found = rust_limits(line) if rust else shell_limits(line)
        mm = MEASURED.search(line) or next((m for m in map(MEASURED.search, reversed(block)) if m), None)
        for name, value in found:
            if value != 0:
                yield name, n, value, (float(mm.group(1)) if mm else None)
        block = block + [line] if line.lstrip().startswith(comment) else []


def scan_start_path(root, files, whole):
    """(open, first line, short): open counts each (file, NAME) start-path limit with no measured: marker, short
    lists each one below twice its measured p99."""
    open_hits, first, short = collections.Counter(), {}, []
    for path in files:
        full = os.path.join(root, path) if whole else path
        if not on_start_path(path) or path.endswith(".md") or os.path.islink(full):
            continue
        try:
            with open(full, encoding="utf-8") as f:
                text = f.read()
        except (OSError, UnicodeDecodeError):
            continue
        for name, n, value, p99 in start_limits(text, path.endswith(".rs")):
            if p99 is None:
                open_hits[(path, name)] += 1
                first.setdefault((path, name), n)
            elif value is not None and value < 2 * p99:
                short.append(f"{path}:{n}: {name} is {value:g}s, under twice its measured p99 {p99:g}s")
    return open_hits, first, short


def report_failure(head, items):
    print(f"policy-defaults: FAILED - {head}:", file=sys.stderr)
    for item in items:
        print(f"  {item}", file=sys.stderr)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    ap.add_argument("--registry")
    ap.add_argument("--base")
    ap.add_argument("--no-base", action="store_true")
    ap.add_argument("--start-baseline")
    ap.add_argument("--gates", help=f"the gates table to check (the whole tree reads {GATES})")
    ap.add_argument("--write-start-baseline", action="store_true")
    ap.add_argument("files", nargs="*")
    a = ap.parse_args()
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    whole = not a.files
    if whole and not a.base and not a.no_base and not a.write_start_baseline:
        print("policy-defaults: refusing to pass - the whole tree is counted against --base REV, or --no-base skips the count (tests/lint.sh passes the merge base with origin/main; git fetch origin)", file=sys.stderr)
        return 2
    if a.base and a.no_base:
        print("policy-defaults: --base and --no-base contradict", file=sys.stderr)
        return 2
    reg_rel = "tests/fixtures/settings/settings.json"
    try:
        with open(a.registry or os.path.join(root, reg_rel), encoding="utf-8") as f:
            rows = registry_rows(f.read())
        files = ratchet_git(root, "ls-files", "--", *SCOPE).splitlines() if whole else a.files
        # An empty listing is a broken gate, not a clean tree.
        if whole and not files:
            raise ValueError(f"no file listed under {', '.join(SCOPE)}")
        head = list(head_texts(root, files, whole))
        open_hits, unclassed, first, counts = scan_defaults(head, rows)
        gates = a.gates or (os.path.join(root, GATES) if whole else None)
        s_gates = bad_gates(gates) if gates else []
        base_open, base_unclassed = collections.Counter(), collections.Counter()
        if whole and a.base:
            ratchet_git(root, "rev-parse", "--verify", "--quiet", f"{a.base}^{{commit}}")
            base_rows = rows
            if not a.registry:
                try:
                    base_rows = registry_rows(ratchet_git(root, "show", f"{a.base}:{reg_rel}"))
                except subprocess.CalledProcessError:
                    pass  # a base older than the registry: its rows are the work tree's
            base_open, base_unclassed, _, _ = scan_defaults(base_texts(root, a.base, head), base_rows)
        start_path = a.start_baseline or os.path.join(root, "tests/start-path-limits.baseline")
        # No start baseline is an empty one: every start-path limit then needs its measured: marker.
        start_base = collections.Counter()
        if os.path.exists(start_path):
            with open(start_path, encoding="utf-8") as f:
                start_base = parse_baseline(f.read())
        s_open, s_first, s_short = scan_start_path(root, files, whole)
        s_grown = grown_since(root, a.base, start_path, start_base) if a.base else None
        tree = list(tree_texts(root)) if whole else []
        set_names = setters(head) | setters(tree)
        unset, u_first = scan_unset(head, rows, set_names, documented(tree) | documented(listed_docs(files, whole)))
        base_unset = collections.Counter()
        if whole and a.base:
            base_tree = list(tree_texts(root, a.base))
            base_unset, _ = scan_unset(base_texts(root, a.base, head), base_rows, setters(base_tree), documented(base_tree))
    except (OSError, ValueError, subprocess.CalledProcessError) as e:
        print(f"policy-defaults: refusing to pass - cannot read the inputs: {e}", file=sys.stderr)
        return 2

    if a.write_start_baseline:
        print("# The start-path time limits with no measured: marker when that rule landed (tests/lint-policy-defaults.py),")
        print("# one '<file> <NAME>' line each. It only shrinks: measure each, mark it '# measured: <evidence> p99 <N>s',")
        print("# then delete its line. A new limit never gets a line here.")
        for (f, name), k in sorted(s_open.items()):
            print(f"{f} {name}\n" * k, end="")
        return 0

    scanned = set(files)
    uncounted = a.no_base and whole
    new = collections.Counter() if uncounted else net_gains(open_hits - base_open, open_hits, base_open)
    new_limits = collections.Counter() if uncounted else net_gains(unclassed - base_unclassed, unclassed, base_unclassed)
    if new:
        report_failure("a hard-coded policy default with no settings row of its tool and no mechanism: marker" + (f", more than {a.base} had" if whole else ""),
             [f"{f}:{first[(f, name)]}: {name}" + (f": {open_hits[(f, name)]} uncovered here, {base_open[(f, name)]} at {a.base}" if whole else "") for (f, name) in sorted(new)])
        print("  Read it from a settings row (agent-core settings get), or mark it '# mechanism: <why it is no operator choice>'. See tests/lint-policy-defaults.py.", file=sys.stderr)
    if new_limits:
        report_failure("a limit with no class (a settings row or a mechanism: marker does not pass it)" + (f", more than {a.base} had" if whole else ""),
             [f"{f}:{first[(f, name)]}: {name}" + (f": {unclassed[(f, name)]} with no class here, {base_unclassed[(f, name)]} at {a.base}" if whole else "") for (f, name) in sorted(new_limits)])
        print(f"  Work waits only for load, cost, its order or a fact. Delete the limit, or mark it '# limit(<{'|'.join(LIMIT_CLASSES)}>): <why>'.", file=sys.stderr)
    new_unset = collections.Counter() if uncounted else unset - base_unset
    if new_unset:
        report_failure("a setting the Rust reads, or a limit, time or count switch, that nothing in the tree sets or documents" + (f", more than {a.base} had" if whole else ""),
             [f"{f}:{u_first[(f, name)]}: {name}" + (f": {unset[(f, name)]} here, {base_unset[(f, name)]} at {a.base}" if whole else "") for (f, name) in sorted(new_unset)])
        print("  Make it a constant beside its reader, or name what sets it outside this repo: '# set-by: <where>'.", file=sys.stderr)
    if s_gates:
        report_failure(f"a dispatch gate whose class is not one of {', '.join(GATE_CLASSES)} (delete the gate)", s_gates)
    s_new = s_open - start_base
    s_stale = collections.Counter({k: v for k, v in (start_base - s_open).items() if whole or k[0] in scanned})
    if s_new:
        report_failure("a time limit on the start path with no measured: marker (a mechanism: marker or a settings row does not pass it)",
             [f"{f}:{s_first[(f, name)]}: {name}" for (f, name) in sorted(s_new)])
        print("  Measure the call it bounds and mark it '# measured: <where the numbers are> p99 <N>s'; the limit is at least twice that.", file=sys.stderr)
    if s_short:
        report_failure("a start-path time limit under twice its measured p99", s_short)
    if s_stale:
        report_failure("a start-path baseline line no limit needs any more (delete it)", [f"{f} {name}" for (f, name) in sorted(s_stale.elements())])
    if s_grown:
        report_failure(f"the start-path baseline grew against {a.base} (a new limit is measured instead)", [f"{f} {name}" for (f, name) in sorted(s_grown.elements())])
    if new or new_limits or new_unset or s_gates or s_new or s_short or s_stale or s_grown:
        return 1
    print(f"policy-defaults: {counts['total']} defaults, {counts['rows']} settings rows, {counts['marked']} marked mechanism, "
          f"{counts['classed']} limits with a class, {counts['unclassed']} without, {sum(open_hits.values())} uncovered, "
          f"{sum(unset.values())} settings nothing sets" + (f", none new against {a.base}" if a.base else "; no base, so the count against it skipped" if whole else ""))
    return 0


if __name__ == "__main__":
    sys.exit(main())
