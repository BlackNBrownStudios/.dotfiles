#!/usr/bin/env python3
"""The hard-coded policy lint: a policy-shaped default in code is a settings row, or says why it is not.

    lint-policy-defaults.py [--registry FILE] [--baseline FILE] [--base REV] [--write-baseline] [FILE...]

A policy-shaped default is a shell `${NAME:-<number>}` or `${NAME:=<number>}`, or a Rust
`const NAME: <int or float type> = ...`, in a tracked file under .local/bin, .local/lib or .local/src (no
FILE: all of them). Out of scope: .md files, a link whose target is a scanned file, a .rs file under a
tests/ directory or past a `#[cfg(test)]` that opens a `mod` (a test sets the numbers its cases need; no
operator tunes them), and every other shape (a Duration const, a Python or TOML default). Each one must be one of:

- a settings registry row of its tool: a row whose key ends in .NAME, or whose key behind its conf's
  prefix is NAME (dispatch.TARGET_PRESENT is DISPATCH_TARGET_PRESENT), and whose `file` is this file or
  whose `file` or `reader` names its tool (.local/src/<tool>/..., .local/bin/<tool>, .local/lib/<tool>.sh).
  For a shell default alone on its line, NAME may be the variable it is assigned to instead;
- marked as mechanism: a `# mechanism: <reason>` (`// mechanism: <reason>` in Rust) comment on its line
  or the comment line right above, the line holding that one default, the number being how the code
  works (a retry count, a poll interval, a display width), where an operator has nothing to choose;
- in the baseline (tests/policy-defaults.baseline, one `<file> <NAME>` line per default), the ones that
  were in the tree when the lint landed (plan deep-bubbling-barto P16).

The baseline only shrinks. A baseline line that no default needs any more fails (delete it), and with
--base REV a line the baseline at REV did not have fails too: a new default gets a row or a marker,
never a baseline line. --write-baseline prints the baseline the tree needs now, for the PR that
shrinks it. Exit 0 clean, 1 on a finding, 2 on a usage or read error. Usage: settings.md, "Hard-coded
policy lint". Why: a number an operator would tune, hidden in code, is a switch no page shows and no
`who` guards (the plan's Context).
"""
import argparse
import collections
import json
import os
import re
import subprocess
import sys

SCOPE = (".local/bin", ".local/lib", ".local/src")
SHELL_DEFAULT = re.compile(r"\$\{([A-Z_][A-Z0-9_]*):[-=][0-9]+(?:\.[0-9]+)?\}")
RUST_CONST = re.compile(r"^\s*(?:pub(?:\([a-z]+\))?\s+)?const\s+([A-Z_][A-Z0-9_]*)\s*:\s*(?:[iu](?:8|16|32|64|128|size)|f32|f64)\s*=")
# The variable a shell default is assigned to, which a row may name instead of the env var behind it
# (land.CHECKS_WAIT_TIMEOUT is CHECKS_WAIT_TIMEOUT="${AGENT_LAND_CHECKS_WAIT_TIMEOUT:-3600}").
SHELL_ASSIGN = re.compile(r"^\s*(?:(?:local|export|readonly|declare(?:\s+-[a-zA-Z]+)?)\s+)?([A-Z_][A-Z0-9_]*)=")
MARKER = re.compile(r"(?:#|//)\s*mechanism:\s*\S")
RUST_TESTS = re.compile(r"^\s*#\[cfg\(test\)\]")


def git_stdout(root, *args):
    return subprocess.run(["git", "-C", root, *args], check=True, capture_output=True, text=True).stdout


def tool_of(path):
    """The tool a file under the scope belongs to: .local/src/<tool>/..., .local/bin/<tool>, .local/lib/<tool>.sh."""
    parts = path.split("/")
    if len(parts) >= 3 and parts[0] == ".local":
        return parts[2] if parts[1] == "src" else os.path.splitext(parts[2])[0]
    return os.path.splitext(os.path.basename(path))[0]


def registry_rows(path):
    """NAME -> the rows that speak for it: by their key's last part, and by their key behind its conf's prefix."""
    with open(path, encoding="utf-8") as f:
        reg = json.load(f)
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


def opens_test_mod(lines, i):
    """Whether lines[i] is a #[cfg(test)] whose item, past any other attributes, is a mod."""
    if not RUST_TESTS.match(lines[i]):
        return False
    for line in lines[i + 1:]:
        line = line.strip()
        if line and not line.startswith("#["):
            return line.startswith(("mod ", "pub mod ", "pub(crate) mod "))
    return False


def hits(path, text):
    """(NAME, alias, line number, marked) for each policy-shaped default in one file's text. alias is the
    shell variable the default is assigned to and marked a mechanism: comment, each only for a line that
    holds one default."""
    rust = path.endswith(".rs")
    if rust and "/tests/" in "/" + path:
        return
    lines = text.splitlines()
    prev = ""
    for n, line in enumerate(lines, 1):
        if rust:
            if opens_test_mod(lines, n - 1):
                return
            m = RUST_CONST.match(line)
            found, alias = ([m.group(1)] if m else []), None
        else:
            found = SHELL_DEFAULT.findall(line)
            m = SHELL_ASSIGN.match(line)
            alias = m.group(1) if m and len(found) == 1 else None
        marked = len(found) == 1 and (bool(MARKER.search(line)) or (prev.lstrip().startswith(("#", "//")) and bool(MARKER.search(prev))))
        for name in found:
            yield name, alias, n, marked
        prev = line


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


def scan_defaults(root, files, whole, rows):
    """(open, first line, counts): open counts each (file, NAME) default with no row and no marker."""
    tracked = set(files) if whole else set()
    open_hits, first = collections.Counter(), {}
    counts = collections.Counter()
    for path in files:
        full = os.path.join(root, path) if whole else path
        if path.endswith(".md"):
            continue
        # A link is counted at its target when that is scanned too (.local/bin/agent-land is
        # .local/src/agent-land/agent-land); one pointing elsewhere is read through.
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
        for name, alias, n, marked in hits(rel, text):
            counts["total"] += 1
            if has_row(rows, name, rel) or (alias and has_row(rows, alias, rel)):
                counts["rows"] += 1
            elif marked:
                counts["marked"] += 1
            else:
                open_hits[(path, name)] += 1
                first.setdefault((path, name), n)
    return open_hits, first, counts


def grown_since(root, base, baseline_path, baseline):
    """The baseline lines BASE's baseline did not have; None when BASE has no baseline yet."""
    git_stdout(root, "rev-parse", "--verify", "--quiet", f"{base}^{{commit}}")
    rel = os.path.relpath(os.path.abspath(baseline_path), root)
    try:
        before = parse_baseline(git_stdout(root, "show", f"{base}:{rel}"))
    except subprocess.CalledProcessError:
        return None
    return baseline - before


def report_failure(head, items):
    print(f"policy-defaults: FAILED - {head}:", file=sys.stderr)
    for item in items:
        print(f"  {item}", file=sys.stderr)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    ap.add_argument("--registry")
    ap.add_argument("--baseline")
    ap.add_argument("--base")
    ap.add_argument("--write-baseline", action="store_true")
    ap.add_argument("files", nargs="*")
    a = ap.parse_args()
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    baseline_path = a.baseline or os.path.join(root, "tests/policy-defaults.baseline")
    whole = not a.files
    try:
        rows = registry_rows(a.registry or os.path.join(root, "tests/fixtures/settings/settings.json"))
        with open(baseline_path, encoding="utf-8") as f:
            baseline = parse_baseline(f.read())
        files = git_stdout(root, "ls-files", "--", *SCOPE).splitlines() if whole else a.files
        # An empty listing is a broken gate, not a clean tree; a short one leaves baseline lines stale.
        if whole and not files:
            raise ValueError(f"no file listed under {', '.join(SCOPE)}")
        open_hits, first, counts = scan_defaults(root, files, whole, rows)
        grown = grown_since(root, a.base, baseline_path, baseline) if a.base else None
    except (OSError, ValueError, subprocess.CalledProcessError) as e:
        print(f"policy-defaults: refusing to pass - cannot read the inputs: {e}", file=sys.stderr)
        return 2

    if a.write_baseline:
        print("# The hard-coded policy defaults that were in the tree when tests/lint-policy-defaults.py landed,")
        print("# one '<file> <NAME>' line per default. It only shrinks: give each a settings row or a mechanism:")
        print("# marker, then delete its line. A new default never gets a line here.")
        for (f, name), k in sorted(open_hits.items()):
            print(f"{f} {name}\n" * k, end="")
        return 0

    scanned = set(files)
    new = open_hits - baseline
    stale = collections.Counter({k: v for k, v in (baseline - open_hits).items() if whole or k[0] in scanned})
    if new:
        report_failure("a hard-coded policy default with no settings row of its tool and no mechanism: marker",
             [f"{f}:{first[(f, name)]}: {name}" + (f" ({k} more than the baseline)" if baseline[(f, name)] else "") for (f, name), k in sorted(new.items())])
        print("  Read it from a settings row (settings_get), or mark it '# mechanism: <why it is no operator choice>'. See tests/lint-policy-defaults.py.", file=sys.stderr)
    if stale:
        report_failure("a baseline line no default needs any more (the baseline only shrinks, delete it)", [f"{f} {name}" for (f, name) in sorted(stale.elements())])
    if grown:
        report_failure(f"the baseline grew against {a.base} (a new default gets a row or a mechanism: marker)", [f"{f} {name}" for (f, name) in sorted(grown.elements())])
    if new or stale or grown:
        return 1
    print(f"policy-defaults: {counts['total']} defaults, {counts['rows']} settings rows, {counts['marked']} marked mechanism, "
          f"{sum(open_hits.values())} in the baseline" + ("" if a.base else "; no base, so the no-growth check did not run"))
    return 0


if __name__ == "__main__":
    sys.exit(main())
