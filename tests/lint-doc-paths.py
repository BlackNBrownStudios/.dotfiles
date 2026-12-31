#!/usr/bin/env python3
"""A doc names no repo file that is gone (tests/lint.sh rule 20).

Reads every tracked Markdown file but CHANGELOG.md (a record of what was) and tests/vendor. A code span
names a repo path when it starts with `.local/` or `.config/` (from the repo root) or `./` or `../`
(from the doc's own directory); a `:symbol` or `#anchor` after the path is dropped. A rooted path is read
only under a top directory the repo tracks (`.local/src`, not `.local/state`, a home dir). The path must be a
tracked file or a directory holding one, or one the public .gitignore ignores (the private overlay's
files and build output). A span with a space or a template character is a pattern, not a path, and
`~/...` or `private:...` is not this repo's tree, so neither is read.

--self-test plants a repo and checks a gone path fails while a live, ignored or pattern span passes:
the negative control.
"""
import os
import re
import subprocess
import sys
import tempfile

SPAN = re.compile(r"(?<!`)`([^`\n]+)`(?!`)")
ROOTED = (".local/", ".config/")
RELATIVE = ("./", "../")
PATTERN = set(" *<>{}$[]?|%=")
SKIP = ("CHANGELOG.md", "tests/vendor/")


def named_paths(doc, text):
    """(line, path) for each code span in text that names a repo path, resolved from the root."""
    for n, line in enumerate(text.split("\n"), 1):
        for m in SPAN.finditer(line):
            span = m.group(1)
            if any(c in PATTERN for c in span):
                continue
            path = re.split(r"[:#]", span, maxsplit=1)[0].rstrip(".,;)")
            if path.startswith(RELATIVE):
                path = os.path.normpath(os.path.join(os.path.dirname(doc), path))
            elif not path.startswith(ROOTED):
                continue
            path = path.rstrip("/")
            if path and path != ".":
                yield n, path


def gone_paths(root):
    listed = subprocess.run(["git", "-C", root, "ls-files", "-z"], capture_output=True, text=True, check=True).stdout
    files = [f for f in listed.split("\0") if f]
    live = set(files)
    for f in files:
        while "/" in f:
            f = f.rsplit("/", 1)[0]
            live.add(f)
    tops = {"/".join(f.split("/", 2)[:2]) for f in files if f.startswith(ROOTED) and f.count("/") >= 2}
    hits = []
    for doc in files:
        if not doc.endswith(".md") or doc.startswith(SKIP) or not os.path.isfile(os.path.join(root, doc)):
            continue
        with open(os.path.join(root, doc), encoding="utf-8", errors="replace") as fh:
            for n, p in named_paths(doc, fh.read()):
                if p not in live and (not p.startswith(ROOTED) or "/".join(p.split("/", 2)[:2]) in tops):
                    hits.append((doc, n, p))
    if not hits:
        return []
    # A directory pattern (`target/`) matches only with the slash, so each path is asked both ways.
    asked = "".join(f"{p}\n{p}/\n" for _, _, p in hits)
    # check-ignore exits 1 when it ignores none of them, 128 when it fails.
    r = subprocess.run(["git", "-C", root, "check-ignore", "--no-index", "--stdin"], input=asked, capture_output=True, text=True)
    if r.returncode > 1:
        sys.exit(f"lint-doc-paths: git check-ignore failed: {r.stderr.strip()}")
    ignored = {p.rstrip("/") for p in r.stdout.split("\n") if p}
    return [h for h in hits if h[2] not in ignored]


def planted_check():
    with tempfile.TemporaryDirectory() as root:
        def put(rel, text):
            os.makedirs(os.path.dirname(os.path.join(root, rel)) or root, exist_ok=True)
            with open(os.path.join(root, rel), "w") as fh:
                fh.write(text)
        put(".gitignore", "target/\n.config/private/\n")
        put(".local/src/tool/main.rs", "fn main() {}\n")
        put(".local/src/tool/README.md", "\n".join([
            "Live: `.local/src/tool/main.rs:main`, `../tool`, `./main.rs`, `.local/src/tool/`.",
            "Ignored: `.local/src/tool/target/`, `.config/private/x.conf`.",
            "Not paths: `.local/state`, `.local/state/x.json`, `.local/src/*.rs`, `~/.config/gone`, `private:.local/bin/gone`, `cmd .local/gone`.",
            "Gone: `.local/src/tool/old.sh`.",
            "Gone relative: `../other/x.rs`.",
        ]) + "\n")
        put("CHANGELOG.md", "Removed `.local/src/tool/older.sh`.\n")
        subprocess.run(["git", "init", "-q", root], check=True)
        subprocess.run(["git", "-C", root, "add", "-A"], check=True)
        got = sorted(f"{d}:{n}: {p}" for d, n, p in gone_paths(root))
    want = [".local/src/tool/README.md:4: .local/src/tool/old.sh", ".local/src/tool/README.md:5: .local/src/other/x.rs"]
    if got != want:
        print(f"lint-doc-paths: self-test failed: want {want}, got {got}", file=sys.stderr)
        return 1
    return 0


def main():
    if sys.argv[1:] == ["--self-test"]:
        return planted_check()
    root = subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True).stdout.strip()
    hits = gone_paths(root)
    if not hits:
        return 0
    print("doc-paths: FAILED - a doc names a repo file that is gone:", file=sys.stderr)
    for doc, n, p in hits:
        print(f"  {doc}:{n}: {p}", file=sys.stderr)
    print("  Name the file that does the job now, or say what it was without its path. See tests/lint-doc-paths.py.", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
