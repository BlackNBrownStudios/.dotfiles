#!/usr/bin/env python3
"""The argjson lint: a shell line that hands jq a variable as `--argjson` says why that value is small.

    lint-argjson.py [--base REV | --all] FILE...

`jq --argjson name "$var"` puts the whole value on one argv entry, and the kernel caps one entry at
128 KB: a value that grows with a store, log, board or record ends in `Argument list too long` the
day it outgrows the cap (inbox-triage, twice: #4803, #4855). Data-sized JSON goes to jq on stdin or
by `--slurpfile name <(printf '%s\\n' "$v")` / `--rawfile`. `--argjson` stays for a value that
cannot grow past the cap, and a site that takes a variable says so with a `# bounded: <why>` comment
on its line or the comment line right above its command (the first line of a command split over
backslash lines, which one marker covers).

A site is `--argjson <name> <value>` whose value expands something: a `$` outside single quotes (a
variable, `"$(cmd)"`). A literal (`--argjson n 5`, `--argjson o '{"a":1}'`) is out of scope, and so
is a line that is only a comment. A value that sits on the next line after a trailing backslash is
read with its `--argjson`, and a marker may sit on either line. A usage string that prints the
flag counts as a site: mark it or reword it. FILE is each shell file to read (tests/lint.sh passes the ones
tests/lint-files.sh selects, which has no .bats file).

With --base REV only a site on a line the tree adds against REV is reported, so the sites already on
main never block a change (the cleanup row, plan why-does-intake-show-humble-pancake P3, works them
down). --all reports every unmarked site, which is that row's list. Exit 0 clean, 1 on a finding, 2 on
a usage or read error. Why: a rule nothing checks is one the next script writes past.
"""
import argparse
import re
import subprocess
import sys

ARGJSON = re.compile(r"--argjson\s+\S+\s+")
OPEN_ARGJSON = re.compile(r"--argjson(?:\s+\S+)?\s*\\$")
MARKER = re.compile(r"#\s*bounded:\s*\S")
HUNK = re.compile(r"^@@ -\S+ \+(\d+)(?:,(\d+))? @@")


def expands(text, start):
    """True when the shell word at text[start:] expands something: a `$` that single quotes do not cover.

    The word ends at the first unquoted blank, so `'{"a":'"$x"'}'` (a template with a variable spliced
    in between single-quoted parts) is read whole, and `'$x'` alone is a literal.
    """
    quote = None
    i = start
    while i < len(text):
        c = text[i]
        if quote == "'":
            quote = None if c == "'" else quote
        elif c == "\\":
            i += 1
        elif quote == '"':
            if c == '"':
                quote = None
            elif c == "$":
                return True
        elif c in "'\"":
            quote = c
        elif c == "$":
            return True
        elif c.isspace():
            break
        i += 1
    return False


def sites(lines):
    """Yield (line number, text) of each unmarked variable `--argjson` site in the file's lines."""
    for i, line in enumerate(lines):
        if line.lstrip().startswith("#"):
            continue
        text = line
        if OPEN_ARGJSON.search(line) and i + 1 < len(lines):
            text = line.rstrip()[:-1] + " " + lines[i + 1].strip()
        if not any(expands(text, m.end()) for m in ARGJSON.finditer(text)):
            continue
        # a command split over backslash lines takes its marker above its first line: a comment cannot
        # sit after a backslash or inside the command
        first = i
        while first and lines[first - 1].rstrip().endswith("\\"):
            first -= 1
        above = lines[first - 1] if first else ""
        if MARKER.search(text) or (above.lstrip().startswith("#") and MARKER.search(above)):
            continue
        yield i + 1, line.strip()


def lines_added_since(base):
    """path -> the line numbers the working tree adds against base (renames followed, so a moved file adds none)."""
    out = subprocess.run(
        ["git", "-c", "core.quotePath=false", "diff", "-U0", "-M", "--no-color", "--no-ext-diff", base],
        capture_output=True, text=True,
    )
    if out.returncode != 0:
        sys.exit("lint-argjson: git diff against %s failed: %s" % (base, out.stderr.strip()))
    per_file, current, header = {}, None, False
    for row in out.stdout.splitlines():
        if row.startswith("diff --git "):
            header, current = True, None
        elif header and row.startswith("+++ "):
            # git ends a name that holds a blank with a tab
            current = per_file.setdefault(row[6:].rstrip("\t"), set()) if row.startswith("+++ b/") else None
        elif row.startswith("@@"):
            header = False
            hunk = HUNK.match(row)
            if hunk and current is not None:
                first = int(hunk.group(1))
                current.update(range(first, first + int(hunk.group(2) if hunk.group(2) is not None else 1)))
    return per_file


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--base")
    ap.add_argument("--all", action="store_true")
    ap.add_argument("files", nargs="*")
    args = ap.parse_args()
    if bool(args.base) == args.all:
        ap.error("give exactly one of --base REV or --all")
    changed = None if args.all else lines_added_since(args.base)
    found, total = [], 0
    for path in args.files:
        if changed is not None and not changed.get(path):
            continue
        try:
            with open(path, encoding="utf-8", errors="replace") as fh:
                lines = fh.read().splitlines()
        except OSError as err:
            print("lint-argjson: cannot read %s: %s" % (path, err), file=sys.stderr)
            return 2
        total += 1
        for n, text in sites(lines):
            if changed is None or n in changed[path]:
                found.append("%s:%d: %s" % (path, n, text[:160]))
    if found:
        print("house-rules: FAILED - --argjson takes a variable with no `# bounded: <why>` (one argv entry caps at 128 KB, `Argument list too long`):", file=sys.stderr)
        for row in found:
            print("  " + row, file=sys.stderr)
        print("  Pass data-sized JSON on stdin or `--slurpfile name <(printf '%s\\n' \"$v\")` (read it as $name[0]), or mark a value that cannot grow `# bounded: <why>`. See tests/lint-argjson.py.", file=sys.stderr)
        return 1
    print("house-rules: no unmarked --argjson variable on a line this change adds (%d file(s) read)" % total)
    return 0


if __name__ == "__main__":
    sys.exit(main())
