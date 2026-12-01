#!/usr/bin/env python3
"""The hard-coded policy lint: a policy-shaped default in code is a settings row, or says why it is not.

    lint-policy-defaults.py [--registry FILE] [--baseline FILE] [--base REV] [--write-baseline] [FILE...]

A policy-shaped default is a shell `${NAME:-<number>}` or a Rust `const NAME: <int type> = ...` in a
tracked file under .local/bin, .local/lib or .local/src (no FILE: all of them; .md files are skipped, and
a .rs file under a tests/ directory or past its first `#[cfg(test)]` line). Each one must be one of:

- a settings registry row: a row whose key ends in .NAME (a settable or a locked row), or NAME is the
  key behind its conf's prefix (dispatch.TARGET_PRESENT is DISPATCH_TARGET_PRESENT); for a shell
  default, NAME may be the variable it is assigned to instead;
- marked as mechanism: a `# mechanism: <reason>` (`// mechanism: <reason>` in Rust) comment on its line
  or the line right above, the number being how the code works (a retry count, a poll interval, a
  display width), not a choice an operator makes;
- in the baseline (tests/policy-defaults.baseline, one `<file> <NAME>` a line), the ones that were in
  the tree when the lint landed (plan deep-bubbling-barto P16).

The baseline only shrinks. A baseline line that no hit needs any more fails (delete it), and with
--base REV a line the baseline at REV did not have fails too: a new default gets a row or a marker,
never a baseline line. --write-baseline prints the baseline the tree needs now, for the PR that
shrinks it. Exit 0 clean, 1 on a finding, 2 on a usage or read error. Usage: settings.md, "Hard-coded
policy lint". Why: a number an operator would tune, hidden in code, is a switch no page shows and no
`who` guards (the plan's Context).
"""
import argparse
import json
import os
import re
import subprocess
import sys

SCOPE = (".local/bin", ".local/lib", ".local/src")
SHELL_DEFAULT = re.compile(r"\$\{([A-Z_][A-Z0-9_]*):-[0-9]+(?:\.[0-9]+)?\}")
RUST_CONST = re.compile(r"^\s*(?:pub(?:\([a-z]+\))?\s+)?const\s+([A-Z_][A-Z0-9_]*)\s*:\s*[iu](?:8|16|32|64|128|size)\s*=")
# The variable a shell default is assigned to, which a row may name instead of the env var behind it
# (land.CHECKS_WAIT_TIMEOUT is CHECKS_WAIT_TIMEOUT="${AGENT_LAND_CHECKS_WAIT_TIMEOUT:-3600}").
SHELL_ASSIGN = re.compile(r"^\s*(?:(?:local|export|readonly|declare(?:\s+-[a-zA-Z]+)?)\s+)?([A-Z_][A-Z0-9_]*)=")
MARKER = re.compile(r"(?:#|//)\s*mechanism:\s*\S")
RUST_TESTS = re.compile(r"^\s*#\[cfg\(test\)\]")


def registry_names(path):
    """Every NAME a registry row speaks for: its key's last part, and its key behind its conf's prefix."""
    with open(path, encoding="utf-8") as f:
        reg = json.load(f)
    confs = reg.get("confs") or {}
    names = set()
    for row in reg.get("settings") or []:
        key = row.get("key") or ""
        group, _, rest = key.partition(".")
        names.add(key.rsplit(".", 1)[-1])
        conf = confs.get(row.get("conf") or group) or {}
        if conf.get("prefix") and not conf.get("dir"):
            names.add(conf["prefix"] + rest)
    return names


def hits(path, text):
    """(NAME, alias, line number, marked) for each policy-shaped default in one file's text; alias is the
    shell variable it is assigned to, or None."""
    rust = path.endswith(".rs")
    if rust and "/tests/" in "/" + path:
        return
    prev = ""
    for n, line in enumerate(text.splitlines(), 1):
        if rust:
            if RUST_TESTS.match(line):
                return
            m = RUST_CONST.match(line)
            found, alias = ([m.group(1)] if m else []), None
        else:
            found = SHELL_DEFAULT.findall(line)
            m = SHELL_ASSIGN.match(line)
            alias = m.group(1) if m else None
        marked = bool(MARKER.search(line)) or (prev.lstrip().startswith(("#", "//")) and bool(MARKER.search(prev)))
        for name in found:
            yield name, alias, n, marked
        prev = line


def parse_baseline(text):
    out = set()
    for line in text.splitlines():
        line = line.strip()
        if line and not line.startswith("#"):
            parts = line.split()
            if len(parts) != 2:
                raise ValueError(f"baseline line is not '<file> <NAME>': {line}")
            out.add(tuple(parts))
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    ap.add_argument("--registry")
    ap.add_argument("--baseline")
    ap.add_argument("--base")
    ap.add_argument("--write-baseline", action="store_true")
    ap.add_argument("files", nargs="*")
    a = ap.parse_args()
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    registry = a.registry or os.path.join(root, "tests/fixtures/settings/settings.json")
    baseline_path = a.baseline or os.path.join(root, "tests/policy-defaults.baseline")
    try:
        names = registry_names(registry)
        with open(baseline_path, encoding="utf-8") as f:
            baseline = parse_baseline(f.read())
        whole = not a.files
        files = subprocess.run(["git", "-C", root, "ls-files", "--", *SCOPE], check=True, capture_output=True, text=True).stdout.splitlines() if whole else a.files
    except (OSError, ValueError, subprocess.CalledProcessError) as e:
        print(f"policy-defaults: cannot read the inputs: {e}", file=sys.stderr)
        return 2
    if whole and len(files) < 100:
        print(f"policy-defaults: refusing to pass - only {len(files)} files listed under {', '.join(SCOPE)}", file=sys.stderr)
        return 2

    open_hits = {}  # (file, NAME) -> first line number, for each default with no row and no marker
    total = rows = marked = 0
    for path in files:
        full = path if os.path.isabs(path) or not whole else os.path.join(root, path)
        # A link is counted at its target (.local/bin/agent-land is .local/src/agent-land/agent-land).
        if path.endswith(".md") or os.path.islink(full):
            continue
        try:
            with open(full, encoding="utf-8") as f:
                text = f.read()
        except (UnicodeDecodeError, IsADirectoryError, FileNotFoundError):
            continue
        for name, alias, n, is_marked in hits(path, text):
            total += 1
            if name in names or alias in names:
                rows += 1
            elif is_marked:
                marked += 1
            else:
                open_hits.setdefault((path, name), n)

    if a.write_baseline:
        print("# The hard-coded policy defaults that were in the tree when tests/lint-policy-defaults.py landed,")
        print("# one '<file> <NAME>' a line. It only shrinks: give each a settings row or a mechanism: marker,")
        print("# then delete its line. A new default never gets a line here.")
        for f, name in sorted(open_hits):
            print(f"{f} {name}")
        return 0

    rc = 0
    new = sorted(k for k in open_hits if k not in baseline)
    scanned = set(files)
    stale = sorted(k for k in baseline if k not in open_hits and (whole or k[0] in scanned))
    if new:
        rc = 1
        print("policy-defaults: FAILED - a hard-coded policy default with no settings row and no mechanism: marker:", file=sys.stderr)
        for f, name in new:
            print(f"  {f}:{open_hits[(f, name)]}: {name}", file=sys.stderr)
        print("  Read it from a settings row (settings_get), or mark it '# mechanism: <why it is no operator choice>'. See tests/lint-policy-defaults.py.", file=sys.stderr)
    if stale:
        rc = 1
        print("policy-defaults: FAILED - a baseline line no default needs any more (the baseline only shrinks, delete it):", file=sys.stderr)
        for f, name in stale:
            print(f"  {f} {name}", file=sys.stderr)
    if a.base:
        rel = os.path.relpath(os.path.abspath(baseline_path), root)
        try:
            before = parse_baseline(subprocess.run(["git", "-C", root, "show", f"{a.base}:{rel}"], check=True, capture_output=True, text=True).stdout)
        except subprocess.CalledProcessError:
            before = None  # the baseline is new at this base: nothing to grow from
        except ValueError as e:
            print(f"policy-defaults: cannot read the baseline at {a.base}: {e}", file=sys.stderr)
            return 2
        grown = sorted(baseline - before) if before is not None else []
        if grown:
            rc = 1
            print(f"policy-defaults: FAILED - the baseline grew against {a.base} (a new default gets a row or a mechanism: marker):", file=sys.stderr)
            for f, name in grown:
                print(f"  {f} {name}", file=sys.stderr)
    if rc == 0:
        print(f"policy-defaults: {total} defaults, {rows} settings rows, {marked} marked mechanism, {len(open_hits)} in the baseline")
    return rc


if __name__ == "__main__":
    sys.exit(main())
