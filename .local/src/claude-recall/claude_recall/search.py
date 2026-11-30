"""claude-recall, the `search` command: ripgrep prefilter, matching and snippets over the transcripts.

A part of claude-recall (entry: .local/src/claude-recall/claude-recall, which keeps `main` and the argument parser); a part imports only the parts listed before it in the entry's usage text.
"""

import heapq
import re
import shutil
import subprocess
from datetime import datetime, timezone
from pathlib import Path

from .base import (
    blocks_to_text,
    BOLD,
    c,
    CYAN,
    DIM,
    first_copies,
    iter_files,
    MAG,
    parse_line,
    project_of,
    ROOTS,
    _TTY,
    YEL,
)


def rg_prefilter(term, regex, ignore_case):
    """Return the set of candidate files rg matches, or None if rg is absent."""
    if not shutil.which("rg"):
        return None
    cmd = ["rg", "-l", "--no-messages", "-g", "*.jsonl"]
    if not regex:
        cmd.append("-F")
    if ignore_case:
        cmd.append("-i")
    cmd += ["-e", term]
    cmd += [str(r) for r in ROOTS if r.exists()]
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, timeout=30)
    except (subprocess.TimeoutExpired, OSError):
        return None
    return {Path(p) for p in out.stdout.splitlines() if p}


def snippet(text, matcher, context):
    """A one-window excerpt around the first match in text."""
    flat = " ".join(text.split())
    m = matcher.search(flat)
    if not m:
        return flat[: context * 2].strip()
    start = max(0, m.start() - context)
    end = min(len(flat), m.end() + context)
    pre = "..." if start > 0 else ""
    post = "..." if end < len(flat) else ""
    body = flat[start:end]
    if _TTY:
        body = matcher.sub(lambda x: c(f"{YEL};{BOLD}", x.group(0)), body)
    return f"{pre}{body}{post}"


# A record is written before its file's mtime is set, so no record is newer than its file; this
# slack covers clock skew between the writer and the filesystem.
MTIME_SLACK = 60


def iso_utc(epoch):
    """An epoch as UTC "2026-11-24T08:43:24": its first 19 characters are all a transcript
    timestamp is compared on, so a timestamp with or without fractional seconds orders the same."""
    return datetime.fromtimestamp(epoch, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S")


def raw_words(term, ignore_case):
    """The runs of TERM that JSON stores unescaped and the renderer does not synthesize around:
    every one must appear in the raw line of any record whose rendered text holds TERM. Spaces,
    brackets, quotes, slashes and non-ASCII split the term, since blocks_to_text adds its own
    "[tool_use X] " framing and JSON may escape those."""
    words = re.findall(r"[A-Za-z0-9_.@#%=+~-]+", term)
    return [w.casefold() for w in words] if ignore_case else words


def cmd_search(a):
    flags = re.IGNORECASE if a.ignore_case else 0
    if a.regex:
        matcher = re.compile(a.term, flags)
    else:
        matcher = re.compile(re.escape(a.term), flags)
    words = [] if a.regex else raw_words(a.term, a.ignore_case)

    candidates = rg_prefilter(a.term, a.regex, a.ignore_case)
    files = (sorted(first_copies(sorted(candidates, key=lambda f: next(
        (i for i, r in enumerate(ROOTS) if f.is_relative_to(r)), len(ROOTS)))))
        if candidates is not None else list(iter_files()))

    # Newest file first: with --since a file last written before it holds no hit, and with
    # --limit the scan stops once every unread file is older than the oldest kept hit.
    stamped = []
    for path in files:
        try:
            stamped.append((path.stat().st_mtime, path))
        except OSError:
            continue
    stamped.sort(key=lambda m: m[0], reverse=True)

    results = []
    newest_kept = []   # min-heap of the --limit newest hit timestamps
    stopped = ""   # what ended the scan early: "since" or "limit"
    for mtime, path in stamped:
        if not a.all_files:
            if a.since and iso_utc(mtime + MTIME_SLACK)[:10] < a.since:
                stopped = "since"
                break
            if a.limit and len(newest_kept) >= a.limit and iso_utc(mtime + MTIME_SLACK) < newest_kept[0][:19]:
                stopped = "limit"
                break
        try:
            lines = path.read_text(errors="replace").splitlines()
        except OSError:
            continue
        for line in lines:
            if words:
                hay = line.casefold() if a.ignore_case else line
                if not all(w in hay for w in words):
                    continue
            rec = parse_line(line)
            if not rec or rec.get("type") not in ("user", "assistant"):
                continue
            msg = rec.get("message")
            if not isinstance(msg, dict):
                continue
            role = msg.get("role", rec.get("type"))
            if a.role and role != a.role:
                continue
            ts = rec.get("timestamp", "")
            if a.since and ts[:10] < a.since:
                continue
            if a.branch and rec.get("gitBranch") != a.branch:
                continue
            proj = project_of(rec, path)
            if a.project and a.project.lower() not in proj.lower():
                continue
            text = blocks_to_text(msg.get("content"), include_thinking=a.thinking)
            if not matcher.search(text):
                continue
            results.append((ts, proj, role, path.stem, text))
            if a.limit:
                heapq.heappush(newest_kept, ts)
                if len(newest_kept) > a.limit:
                    heapq.heappop(newest_kept)

    results.sort(key=lambda r: (r[0], r[3]))
    total = len(results)
    if a.limit and total > a.limit:
        results = results[-a.limit :]

    for ts, proj, role, sid, text in results:
        head = (
            c(DIM, ts[:19].replace("T", " "))
            + "  "
            + c(f"{CYAN};{BOLD}", proj)
            + c(DIM, f"  ({role})  ")
            + c(MAG, sid[:8])
        )
        print(head)
        print("  " + snippet(text, matcher, a.context))
        print()
    shown = len(results)
    note = f"{shown} match(es)"
    if shown < total:
        note += f" (of {total}; use --limit to widen)"
    if stopped:
        note += (" (files last written before --since not read; --all-files reads them)" if stopped == "since"
                 else " (older files not read; a larger --limit or --all-files reads them)")
    if candidates is not None:
        note += "  [rg prefilter]"
    print(c(DIM, note))
