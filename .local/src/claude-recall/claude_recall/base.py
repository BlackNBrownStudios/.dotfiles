"""claude-recall, the account roots, transcript line parsing, ANSI colour, and the window, session and text helpers every command shares.

A part of claude-recall (entry: .local/src/claude-recall/claude-recall, which keeps `main` and the argument parser); a part imports only the parts listed before it in the entry's usage text.
"""

import argparse
import json
import os
import re
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path


HOME = Path.home()
ROOT = Path(__file__).resolve().parents[4]  # the checkout: this file is .local/src/claude-recall/claude_recall/base.py


def account_roots():
    """Every Claude account's transcript dirs: <dir>/projects for each account in claude-acct's
    accounts file (`-` is the main one, ~/.claude) and for any other ~/.claude* config dir (one
    a CLAUDE_CONFIG_DIR set by hand wrote, like ~/.claude-work), plus any
    .pre-share-<date>/projects copy `claude-acct link` parked when it linked that account's
    projects/ to main's. A linked account resolves to main's dir and is read once."""
    conf = Path(os.environ.get("CLAUDE_ACCT_CONFIG")
                or Path(os.environ.get("XDG_CONFIG_HOME") or HOME / ".config") / "claude-acct" / "accounts")
    dirs = [HOME / ".claude"]   # the main account, which a machine has before the file is stowed
    try:
        for line in conf.read_text().splitlines():
            parts = line.split()
            if len(parts) < 2 or parts[0].startswith("#"):
                continue
            d = parts[1]
            dirs.append(HOME / ".claude" if d == "-" else Path(os.path.expanduser(d)))
    except OSError:
        pass
    dirs += sorted(d for d in HOME.glob(".claude*") if d.is_dir())
    found = []
    for d in dirs:
        found += [d / "projects", *sorted(d.glob(".pre-share-*/projects"))]
    roots = []
    for r in found:
        r = r.resolve()
        if r.is_dir() and r not in roots:
            roots.append(r)
    # A root inside another would yield its files twice.
    return [r for r in roots if not any(o != r and r.is_relative_to(o) for o in roots)]


# CLAUDE_TRANSCRIPTS (colon-separated) replaces the account roots; skill-drift uses the same
# variable, so a test or a caller points both tools at one corpus.
if os.environ.get("CLAUDE_TRANSCRIPTS"):
    ROOTS = [Path(p) for p in os.environ["CLAUDE_TRANSCRIPTS"].split(":") if p]
else:
    ROOTS = account_roots()


COWORK = HOME / "Library" / "Application Support" / "Claude" / "local-agent-mode-sessions"


if COWORK.exists():
    ROOTS.append(COWORK)


# --- ANSI (suppressed when not a TTY) --------------------------------------
_TTY = sys.stdout.isatty()


def c(code, s):
    return f"\033[{code}m{s}\033[0m" if _TTY else s


DIM, BOLD, CYAN, YEL, GRN, MAG = "2", "1", "36", "33", "32", "35"


def root_index(path):
    """(index in ROOTS, the path under that root) of a transcript, by its string: a stats run asks
    this of every transcript on disk (tens of thousands), where Path.is_relative_to cost 1.5 s.
    (len(ROOTS), the path) when no root holds it."""
    s = os.fspath(path)
    for i, r in enumerate(ROOTS):
        pre = os.fspath(r).rstrip("/") + "/"
        if s.startswith(pre):
            return i, s[len(pre):]
    return len(ROOTS), s


def transcript_root(path):
    """The root in ROOTS that holds a transcript, or None."""
    i = root_index(path)[0]
    return ROOTS[i] if i < len(ROOTS) else None


def first_copies(paths):
    """Drop a transcript whose path under its root an earlier root already has: a session left in
    a parked .pre-share copy as well as in main's dir is read once, from the earlier root."""
    seen = set()
    for f in paths:
        rel = root_index(f)[1]
        if rel not in seen:
            seen.add(rel)
            yield f


def iter_files():
    yield from first_copies(f for root in ROOTS if root.exists() for f in sorted(root.rglob("*.jsonl")))


def parse_line(line):
    line = line.strip()
    if not line:
        return None
    try:
        return json.loads(line)
    except json.JSONDecodeError:
        return None


def blocks_to_text(content, include_thinking=False):
    """Render a message's content (str or list of blocks) to readable text."""
    if isinstance(content, str):
        return content
    if not isinstance(content, list):
        return ""
    parts = []
    for b in content:
        if not isinstance(b, dict):
            continue
        t = b.get("type")
        if t == "text":
            parts.append(b.get("text", ""))
        elif t == "thinking":
            if include_thinking:
                parts.append("[thinking] " + b.get("thinking", ""))
        elif t == "tool_use":
            inp = json.dumps(b.get("input", {}), ensure_ascii=False)
            parts.append(f"[tool_use {b.get('name', '?')}] {inp[:300]}")
        elif t == "tool_result":
            rc = b.get("content", "")
            if isinstance(rc, list):
                rc = " ".join(
                    x.get("text", "") for x in rc if isinstance(x, dict)
                )
            parts.append("[tool_result] " + str(rc)[:300])
    return "\n".join(p for p in parts if p)


def turn_of(rec):
    """The (role, content) of a record that is one turn of the conversation, else None. A message the
    human sent while the session worked is stored as a `queued_command` attachment, never as a user
    record; a task notice or a peer's message queued the same way is not theirs. agent-core's
    `queued_prompt` picks the same records, and `sessions_prompts.bats` holds both to one transcript."""
    kind = rec.get("type")
    if kind in ("user", "assistant"):
        msg = rec.get("message")
        return (msg.get("role", kind), msg.get("content")) if isinstance(msg, dict) else None
    att = rec.get("attachment")
    if (kind == "attachment" and isinstance(att, dict) and att.get("type") == "queued_command"
            and att.get("commandMode") == "prompt" and (att.get("origin") or {}).get("kind") == "human"):
        return "user", att.get("prompt")
    return None


def project_of(rec, path):
    """Friendly project label: prefer cwd basename, else encoded dir name."""
    cwd = rec.get("cwd")
    if cwd:
        return os.path.basename(cwd.rstrip("/")).lstrip(".") or cwd
    # fall back to the encoded parent dir (best-effort)
    return path.parent.name.lstrip("-").split("-")[-1]


def first_ts(path):
    """The first event timestamp in a transcript, in window_bound's UTC format, or None."""
    try:
        with path.open(errors="replace") as f:
            for line in f:
                rec = parse_line(line)
                ts = rec.get("timestamp") if isinstance(rec, dict) else None
                if isinstance(ts, str):
                    return ts.replace("Z", "")[:19]
    except OSError:
        pass
    return None


def _flatten(s, limit=None):
    """One physical line, no tabs - these become TSV fields."""
    s = " ".join(str(s or "").split())
    return s[:limit] if limit else s


def cwd_project(path):
    """The project label of a transcript from its first record that carries a cwd, or None
    while it has none."""
    with path.open(errors="replace") as fh:
        for line in fh:
            if '"cwd":"' in line:
                rec = parse_line(line)
                if rec and rec.get("cwd"):
                    return project_of(rec, path)
    return None


def session_meta_project(path):
    """cwd_project, or the last dash-part of the transcript's dir while it has no cwd."""
    return cwd_project(path) or path.parent.name.lstrip("-").split("-")[-1]


def window_bound(s):
    """A --since/--until value as (string compared with transcript timestamps, epoch). A bare
    date is a local day, as in `agent-usage burn`; an ISO time is exact. Both are converted to
    UTC, the zone of the transcript timestamps."""
    if re.fullmatch(r"\d{4}-\d{2}-\d{2}", s):
        t = datetime.strptime(s, "%Y-%m-%d")
    else:
        t = datetime.fromisoformat(s.replace("Z", "+00:00"))
    t = t.astimezone(timezone.utc) if t.tzinfo else t.astimezone().astimezone(timezone.utc)
    return t.strftime("%Y-%m-%dT%H:%M:%S"), t.timestamp()


def bound_arg(s):
    """An argparse type for --since/--until: validates with window_bound, keeps the text."""
    try:
        window_bound(s)
    except ValueError:
        raise argparse.ArgumentTypeError(f"{s!r}: use YYYY-MM-DD (a local day) or an ISO time")
    return s


def days_ago(n):
    """The local date n days back, a bare --since for window_bound."""
    return (datetime.now() - timedelta(days=n)).strftime("%Y-%m-%d")


def result_text(b):
    rc = b.get("content")
    if isinstance(rc, list):
        return "".join(x.get("text") or "" for x in rc if isinstance(x, dict))
    return str(rc or "")
