#!/usr/bin/env python3
"""No code writes the retired waiting/ queue state: tests/lint.sh rule 14.

The queue has four states, queued, running, review and done (fleet/src/queue/store.rs ACTIVE, agent-queue move). A
blocked item is queued and held on its ask by an `ask:<id>` tag, so the answer resumes it (the stateless-frog plan,
epic ar-4072). A writer that still builds a `queue/waiting/` path, moves an item to waiting, or lists waiting among
the queue states brings back a state that no reader, dispatcher or reap pass sees, so its item is lost. This flags:
- a path ending in a waiting/ directory: `queue/waiting`, `$Q/waiting`, `${dir}/waiting`, `join("waiting")`;
- a move to it: `move <slug> waiting`, `--to waiting`;
- a state test or set: `state == "waiting"`, `state: waiting`, `state=waiting`;
- waiting in a run of queue state names with review, or with both queued and running (`queued|running|waiting|review`).
The bare word is everywhere in English and in CI-job names (a job waiting on a runner), so it is never flagged alone.

Skipped: comment lines, an old hub address in agent-web's MOVED (`"queue/waiting": ["home", "needs"]`, generated from
hub_core::layout::MOVED: a link, not a path), Markdown, tests/ (a test may plant or refuse a waiting write), Rust test modules (by
.local/lib/rust_tests.py: a split-out tests.rs or *_tests.rs, and a file from the `#[cfg(test)]` heading its test mod), symlinks and binary files.

Usage: lint-waiting-state.py [FILE...]   (no FILE: every tracked file under the scanned trees; prints file:line: text
per hit; exit 1 when any)
"""
import os
import re
import subprocess
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", ".local", "lib"))
from rust_tests import heads_test_module, is_rust_test_file  # noqa: E402

TREES = (".local/bin/", ".local/lib/", ".local/src/", ".config/", ".claude/", ".githooks/", ".github/")
END = r"(?![\w-])"  # waiting-<name>.lock and waiting_x are other words
STATE = r"(?:queued|running|waiting|review|done|backlog|inbox|active|all)"
SEP = r"(?:[\s|,\"'\[\]()/`]+|\s+or\s+|\s+and\s+)"
RUN = re.compile(r"\b" + STATE + r"(?:" + SEP + STATE + r")+" + END)
PATS = [re.compile(p) for p in (
    r"queue/waiting" + END,
    r"\$\{?\w+\}?/waiting" + END,
    r"join\(\s*[\"']waiting[\"']\s*\)",
    r"\bmove\s+\S+\s+waiting" + END,
    r"--to[\s=]+\S*\bwaiting" + END,
    r"\bstate[\"']?\s*(?:==?=?|:|!=)\s*[\"']?waiting" + END,
)]
COMMENT = re.compile(r"^\s*(?:#(?!\[)|//|/?\*|--\s)")
ADDRESS = re.compile(r"^\s*\"[\w-]+/[\w-]+\":\s*\[")  # a MOVED entry: "tab/section": [to, section, view?]


def writes_waiting(line):
    if COMMENT.match(line) or ADDRESS.match(line):
        return False
    if any(p.search(line) for p in PATS):
        return True
    for m in RUN.finditer(line):
        toks = set(re.findall(STATE, m.group(0)))
        if "waiting" in toks and ("review" in toks or {"queued", "running"} <= toks):
            return True
    return False


def skipped(path):
    return (path.endswith(".md") or path.startswith("tests/") or "/tests/" in path or is_rust_test_file(path)
            or os.path.islink(path) or not os.path.isfile(path))


def waiting_hits(path):
    try:
        with open(path, "rb") as fh:
            data = fh.read()
    except OSError as exc:
        print(f"{path}: unreadable: {exc}", file=sys.stderr)
        return ["unreadable"]
    if b"\0" in data or b"waiting" not in data:
        return []
    out = []
    lines = data.decode("utf-8", "replace").split("\n")
    for n, line in enumerate(lines, 1):
        if path.endswith(".rs") and heads_test_module(lines, n - 1):
            break
        if writes_waiting(line):
            out.append(f"{path}:{n}: {line.strip()[:160]}")
    return out


def main(argv):
    files = argv or [f for f in subprocess.run(["git", "ls-files", "--", *TREES], capture_output=True, text=True,
                                                check=True).stdout.splitlines()]
    # a FILE named on the command line that is missing is unreadable, never skipped: a lost plant passes nothing
    hits = [h for f in files if not skipped(f) or (argv and not os.path.lexists(f)) for h in waiting_hits(f)]
    for h in hits:
        print(h)
    return 1 if hits else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
