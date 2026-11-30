"""claude-recall, the session commands `list`, `show`, `cards` and `roots`: session metadata and the cards feed.

A part of claude-recall (entry: .local/src/claude-recall/claude-recall, which keeps `main` and the argument parser); a part imports only the parts listed before it in the entry's usage text.
"""

import os
import sys

from .base import blocks_to_text, BOLD, c, CYAN, DIM, _flatten, GRN, iter_files, MAG, parse_line, project_of, ROOTS, YEL
from .classify import session_kind, user_text


def session_meta(path):
    """(sessionId, aiTitle, project, first_ts, last_ts, n_user_msgs)."""
    sid = path.stem
    title = None
    proj = None
    first = last = None
    n = 0
    try:
        for line in path.read_text(errors="replace").splitlines():
            rec = parse_line(line)
            if not rec:
                continue
            if rec.get("type") == "ai-title":
                title = rec.get("aiTitle") or title
            if proj is None:
                proj = project_of(rec, path) if rec.get("cwd") else proj
            ts = rec.get("timestamp")
            if ts:
                first = first or ts
                last = ts
            if rec.get("type") == "user":
                n += 1
    except OSError:
        pass
    return sid, title, (proj or path.parent.name.lstrip("-").split("-")[-1]), first, last, n


CARD_FIELDS = [
    "id", "project", "updated", "mtime", "cwd", "branch",
    "title", "titles_all", "first_prompt", "last_prompt", "files", "prs", "kind",
]


def session_card(path):
    """A searchable summary of one session, in a single pass over the transcript.

    Richer than session_meta: collects EVERY distinct ai-title rather than only
    the last. Claude rewrites the title as a session's subject drifts, so the
    history is the best keyword source we have - the gsuite session carries
    "Automate Google Workspace across multiple email accounts" ... through to
    "aerc-nested-folders-config", and a search for "email" should find it by the
    first even though it now goes by the last.
    """
    sid = path.stem
    titles, files, prs = [], [], []
    proj = cwd = branch = None
    first_prompt = last_prompt = None
    last_ts = entry = raw_prompt = None
    try:
        for line in path.read_text(errors="replace").splitlines():
            rec = parse_line(line)
            if not rec:
                continue
            rtype = rec.get("type")
            if rtype == "ai-title":
                t = rec.get("aiTitle")
                if t and t not in titles:
                    titles.append(t)
            elif rtype == "last-prompt":
                last_prompt = rec.get("lastPrompt") or last_prompt
            elif rtype == "file-history-delta":
                p = rec.get("trackingPath")
                if p:
                    base, parent = os.path.basename(p), os.path.basename(os.path.dirname(p))
                    for tok in (base, parent):
                        if tok and tok not in files:
                            files.append(tok)
            elif rtype == "pr-link":
                u = rec.get("prUrl")
                if u and u not in prs:
                    prs.append(u)

            if rec.get("cwd"):
                cwd = rec["cwd"]
                proj = proj or project_of(rec, path)
            if rec.get("gitBranch"):
                branch = rec["gitBranch"]
            if rec.get("timestamp"):
                last_ts = rec["timestamp"]
            if first_prompt is None and rtype == "user":
                msg = rec.get("message") or {}
                txt = blocks_to_text(msg.get("content", ""))
                if raw_prompt is None and not rec.get("isMeta"):
                    entry, raw_prompt = rec.get("entrypoint"), user_text(rec)
                if txt and not txt.lstrip().startswith("<"):
                    first_prompt = txt
    except OSError:
        return None

    try:
        mtime = int(path.stat().st_mtime)
    except OSError:
        mtime = 0

    return {
        "id": sid,
        "project": proj or path.parent.name.lstrip("-").split("-")[-1],
        "updated": last_ts or "",
        "mtime": str(mtime),
        "cwd": cwd or "",
        "branch": branch or "",
        "title": titles[-1] if titles else "",
        "titles_all": " | ".join(titles),
        "first_prompt": _flatten(first_prompt, 300),
        "last_prompt": _flatten(last_prompt, 300),
        "files": " ".join(files[:40]),
        "prs": " ".join(prs[:10]),
        "kind": session_kind(path, entry, raw_prompt),
    }


def cmd_cards(a):
    """Emit one TSV row per session - the index `sessions search` reads.

    Empty fields are emitted as "-": TAB counts as IFS whitespace in bash, so a
    genuinely empty middle field would collapse and shift every later field left.
    """
    n = 0
    for path in iter_files():
        # Subagent transcripts live in a `subagents/` subdir and are not
        # resumable sessions - indexing them would triple the index and put
        # rows in the picker that Enter cannot act on.
        if "subagents" in path.parts:
            continue
        if a.since_mtime:
            try:
                if path.stat().st_mtime <= a.since_mtime:
                    continue
            except OSError:
                continue
        card = session_card(path)
        if not card:
            continue
        row = [_flatten(card[f]) or "-" for f in CARD_FIELDS]
        print("\t".join(row))
        n += 1
    if a.verbose:
        print(f"{n} session(s) carded", file=sys.stderr)


def cmd_list(a):
    metas = []
    for path in iter_files():
        try:
            mtime = path.stat().st_mtime
        except OSError:
            continue
        metas.append((mtime, path))
    metas.sort(reverse=True)

    rows = []
    for _, path in metas:
        sid, title, proj, first, last, n = session_meta(path)
        if a.project and a.project.lower() not in proj.lower():
            continue
        rows.append((last or "", proj, sid, n, title or "(untitled)"))
        if a.limit and len(rows) >= a.limit:
            break

    for last, proj, sid, n, title in rows:
        print(
            c(DIM, (last[:19].replace("T", " ") if last else "?"))
            + "  "
            + c(f"{CYAN};{BOLD}", f"{proj:<22.22}")
            + " "
            + c(MAG, sid[:8])
            + c(DIM, f"  {n:>3} msgs  ")
            + title
        )
    print(c(DIM, f"{len(rows)} session(s)"))


def cmd_show(a):
    target = a.session
    match = None
    for path in iter_files():
        if path.stem == target or path.stem.startswith(target):
            match = path
            break
    if not match:
        print(c(YEL, f"no session matching '{target}'"), file=sys.stderr)
        return 1
    print(c(f"{GRN};{BOLD}", f"# session {match.stem}"))
    for line in match.read_text(errors="replace").splitlines():
        rec = parse_line(line)
        if not rec or rec.get("type") not in ("user", "assistant"):
            continue
        msg = rec.get("message")
        if not isinstance(msg, dict):
            continue
        role = msg.get("role", rec.get("type"))
        ts = rec.get("timestamp", "")[:19].replace("T", " ")
        text = blocks_to_text(msg.get("content"), include_thinking=a.thinking)
        if not text.strip():
            continue
        label = c(f"{CYAN};{BOLD}", role.upper()) if role == "user" else c(GRN, role.upper())
        print(f"\n{label} {c(DIM, ts)}")
        print(text)
    return 0


def cmd_roots(a):
    """Each transcript dir this machine reads, with its session count: how to tell whether an
    account's sessions are covered. Another fleet machine's sessions are in its own dirs."""
    for r in ROOTS:
        n = sum(1 for f in r.rglob("*.jsonl") if "subagents" not in f.parts) if r.is_dir() else 0
        print(f"{r}\t{n} sessions")
