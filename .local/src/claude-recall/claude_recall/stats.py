"""claude-recall, the `stats` command: slash commands, skills, subagents, intents and repeated prompts, counted per session.

A part of claude-recall (entry: .local/src/claude-recall/claude-recall, which keeps `main` and the argument parser); a part imports only the parts listed before it in the entry's usage text.
"""

import functools
import hashlib
import json
import multiprocessing
import os
import re
import shutil
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path

from .base import (
    BOLD,
    c,
    days_ago,
    DIM,
    first_ts,
    _flatten,
    HOME,
    iter_files,
    parse_line,
    result_text,
    ROOTS,
    session_meta_project,
    window_bound,
)
from .commands import bash_heads
from .classify import BODY_RE, CMD_RE, fleet_typed, harness_prefixes, hook_module, stats_repo, user_origin, user_text


# The four signals beyond a Skill call and a typed command that a skill was used: its body was
# loaded, its SKILL.md was read, a file under its directory was run, or a Bash command ran a
# CLI of its name (fleet-dispatch, work-update). An argument is not a mention: a grep for a
# name or a worktree named after it is work on the skill, not use of it. skill-drift reads
# all six; they are off by default, since the tool-call scan is the slow part of a stats run.
USE_KINDS = ("body", "read", "script", "mention")


DEFAULT_KINDS = ("slash", "skill", "agent", "intent", "prompt")


# bypass: a Bash call that ran (no hook denied it) matching a hand-typed form some skill's
# metadata.replaces names, keyed by that skill (hand_methods.py owns the rows and the match),
# counted from the time the row's match took its current form (row_since).
# Not a use: skill-drift reads it beside the use kinds for BYPASSED and RETIRE.
# denied: the same match on a call a PreToolUse hook refused, yielded with bypass; a deny row
# that holds reads bypass 0 and denied N, so N is demand the skill still has (not RETIRE).
# prerow: the same match on a call made before its row took that form. The row could not see it,
# so it is no bypass, but it is the work done by hand, so RETIRE reads it beside bypass and denied.
HAND_KINDS = ("bypass", "denied", "prerow")
STATS_KINDS = DEFAULT_KINDS + USE_KINDS + HAND_KINDS


# How a tool_result reads when a PreToolUse hook denied the call, so it never ran.
DENIED = "PreToolUse:Bash hook error:"


def row_since(mod, rule):
    """When a replaces row's match took its current form, in UTC: the last commit that changed how
    often its SKILL.md holds that text. A call made before then was judged by a row that did not
    exist, so it is no bypass. "" (count every call) when the file is not in git or never held it."""
    f = (mod.skills_dir() / rule["skill"] / "SKILL.md").resolve()
    try:
        out = subprocess.run(["git", "-C", str(f.parent), "log", "-1", "--format=%cd",
                              "--date=format-local:%Y-%m-%dT%H:%M:%S", "-S", rule["match"], "--", f.name],
                             capture_output=True, text=True, timeout=30, env={**os.environ, "TZ": "UTC"})
    except (subprocess.TimeoutExpired, OSError):
        return ""
    since = out.stdout.strip() if out.returncode == 0 else ""
    if out.returncode == 0 and not since:
        # In git, yet no commit holds the text (a multi-line or escaped match): say so, never silently.
        print(f"claude-recall stats: no commit in {f} holds row {rule['id']}'s match, so every call counts",
              file=sys.stderr)
    return since


def bypass_skills(hand, cmd, cwd, stamp):
    """(skill, kind) for each replaces row one Bash call made at stamp hits: bypass from the row's
    row_since on, prerow before it."""
    return dict.fromkeys((r["skill"], "bypass" if stamp[:19] >= r.get("_since", "") else "prerow")
                         for r in hand[0].matches(cmd, cwd, hand[1]))


SKILL_PATH_RE = re.compile(r"skills/([\w.@+-]+(?:/[\w.@+-]+)*)")


def skill_names():
    """The deployed skills, one directory each in CLAUDE_SKILLS (skill-drift's variable)."""
    root = Path(os.environ.get("CLAUDE_SKILLS") or Path.home() / ".claude" / "skills")
    try:
        return {d.name for d in root.iterdir() if (d / "SKILL.md").exists()}
    except OSError:
        return set()


def skill_of_path(path, names):
    """(kind, skill) for a path under a skills/ dir: read for its SKILL.md, script for any other
    file. Only the deployed layout (skills/<name>/) counts: the source tree nests skills under a
    category (skills/ops/<name>/), and a call there is authoring the skill, not using it."""
    segs = path.split("/")
    hit = segs[0]
    if (names and hit not in names) or hit == "SKILL.md":
        return None
    return ("read" if segs[-1] == "SKILL.md" else "script"), hit


@functools.lru_cache(maxsize=None)
def cli_names(names):
    """The skills that ship a CLI of their name on PATH. A mention of any other name is a word
    (scope, release, loop), never a command run."""
    return frozenset(n for n in names if shutil.which(n))


# A call that touches more skills than this is corpus work (an audit loop, a grep over the
# names, skill-drift itself), not the use of any one of them, so it counts for none.
CORPUS_CALL_SKILLS = 2


def tool_use_events(name, inp, names):
    """The read/script/mention signals of one Read or Bash call, one per skill and kind."""
    out = set()
    if name == "Read":
        m = SKILL_PATH_RE.search(str(inp.get("file_path") or ""))
        hit = m and skill_of_path(m.group(1), names)
        if hit and hit[0] == "read":
            out.add(hit)
    elif name == "Bash":
        cmd = str(inp.get("command") or "")
        for m in SKILL_PATH_RE.finditer(cmd):
            hit = skill_of_path(m.group(1), names)
            if hit:
                out.add(hit)
        out.update(("mention", x) for x in bash_heads(cmd) & cli_names(names))
    return out if len({k for _, k in out}) <= CORPUS_CALL_SKILLS else set()


# Masks applied before a prompt becomes a counting key, so "fix PR #712" and "fix PR #713"
# are one workflow. Order matters: URLs and paths hold digits the later masks would split.
PROMPT_MASKS = [
    (re.compile(r"https?://\S+"), " url "),
    # An inline /command is counted by the skill it triggers, not as part of a prompt.
    (re.compile(r"(?<![\w/])/[a-z][\w:-]*"), " "),
    (re.compile(r"(?:~|\.{1,2})?(?:/[\w.@~+-]+){2,}/?"), " path "),
    (re.compile(r"\b[0-9a-f]{7,40}\b"), " sha "),
    (re.compile(r"\d+"), " n "),
    (re.compile(r"[^\w\s]+|_+"), " "),
]


def letters(w):
    return "".join(sorted(w))


# Courtesy and assent words carry no workflow, and the human types them fast, so they are
# matched by sorted letters: thanks, thansk and tahnks are all one filler.
FILLERS = {letters(w) for w in (
    "ok", "okay", "k", "thanks", "thank", "thx", "ty", "you", "please", "pls", "plz",
    "yes", "yeah", "yep", "cool", "great", "nice", "sure", "go", "ahead", "now", "and", "then")}


def prompt_words(text):
    t = text.lower()
    for rx, rep in PROMPT_MASKS:
        t = rx.sub(rep, t)
    return t.split()


def normalize_prompt(text, words=8):
    return " ".join([w for w in prompt_words(text) if letters(w) not in FILLERS][:words])


def intents_path():
    env = os.environ.get("CLAUDE_RECALL_INTENTS")
    if env:
        return Path(env)
    xdg = os.environ.get("XDG_CONFIG_HOME") or str(HOME / ".config")
    return Path(xdg) / "claude-recall" / "intents.tsv"


def load_intents():
    """[(name, {skills}, [phrase, ...])] from intents.tsv; a phrase is a list of words,
    each matched by sorted letters (typo-tolerant), or as a prefix when it ends in *."""
    out = []
    try:
        lines = intents_path().read_text().splitlines()
    except OSError:
        return out
    for line in lines:
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        parts = line.split("\t")
        if len(parts) != 3:
            continue
        name, skills, phrases = (x.strip() for x in parts)
        out.append((name, {x for x in skills.split(",") if x and x != "-"},
                    [p.lower().split() for p in phrases.split("|") if p.strip()]))
    return out


def match_intents(intents, text):
    words = prompt_words(text)
    keys = [letters(w) for w in words]   # a word's letters once, not once per phrase and position
    hits = []
    for name, _skills, phrases in intents:
        for ph in phrases:
            n = len(ph)
            pats = [(p[:-1], True) if p.endswith("*") else (letters(p), False) for p in ph]
            if any(all(words[i + j].startswith(pat) if pre else keys[i + j] == pat
                       for j, (pat, pre) in enumerate(pats))
                   for i in range(len(words) - n + 1)):
                hits.append(name)
                break
    return hits


def cluster_key(norm):
    """Letters of each word sorted, so a transposition typo counts with its word. Only the
    grouping uses this; the row shows the commonest spelling."""
    return " ".join(letters(w) for w in norm.split())


def stats_events(path, since, kinds=(), names=frozenset(), hand=None, resume=None):
    """Yield (kind, key, origin, stamp, example) for one transcript. The USE_KINDS are yielded
    only when kinds names them; names is skill_names(). hand is (module, rules) for bypass.
    resume, a dict {"offset", "auto"}, makes the scan incremental: it starts at that byte offset
    with that session origin, stops before a half-written last line, and leaves both moved on,
    so the caller keeps events already read and reads only what the transcript has gained."""
    # A subagent transcript contributes its Skill and Agent calls but no prompts or slash
    # commands: its user records are the parent's dispatch prompt, not anything typed. Its
    # skill bodies, reads and runs count, since a subagent can use a skill.
    sub = "subagents" in path.parts
    tools = {"read", "script", "mention"} & set(kinds)
    body = "body" in kinds
    bypass = hand if set(HAND_KINDS) & set(kinds) and hand and hand[1] else None
    # A bypass is a hand form that RAN: a call a PreToolUse hook refused (hand_methods.py's own
    # deny included) is recorded too, so each match waits here for its tool_result and is
    # dropped when that result is a hook denial. A deny row then reads zero once it holds.
    pending = {}
    session_auto = resume["auto"] if resume else None
    with path.open("rb") as fh:
        if resume:
            fh.seek(resume["offset"])
        for raw in fh:
            if resume:
                if not raw.endswith(b"\n"):
                    break
                resume["offset"] += len(raw)
            # Cheap substring gates (on the bytes) before json.loads: tool results and api
            # records are most of the bytes and none of the signal.
            if b'"type":"assistant"' in raw:
                if not (b'"name":"Skill"' in raw or b'"name":"Agent"' in raw or b'"name":"Task"' in raw
                        or (tools and (b'"name":"Read"' in raw or b'"name":"Bash"' in raw)
                            and (b"skills/" in raw or ("mention" in tools and b'"name":"Bash"' in raw)))
                        or (bypass and b'"name":"Bash"' in raw)):
                    continue
            elif b'"type":"user"' in raw:
                if b'"tool_use_id"' in raw:
                    if pending and DENIED.encode() in raw:
                        for b in ((parse_line(raw.decode(errors="replace")) or {}).get("message") or {}).get("content") or []:
                            if (isinstance(b, dict) and b.get("is_error")
                                    and result_text(b).lstrip().startswith(DENIED)):
                                for ev in pending.pop(b.get("tool_use_id"), ()):
                                    yield ("denied",) + ev[1:]
                    continue
                if sub and not (body and b"Base directory for this skill" in raw):
                    continue
            else:
                continue
            rec = parse_line(raw.decode(errors="replace"))
            if not rec:
                continue
            stamp = str(rec.get("timestamp") or "")
            if session_auto is None and rec.get("entrypoint"):
                session_auto = rec["entrypoint"] == "sdk-cli"
                if resume:
                    resume["auto"] = session_auto
            if stamp[:19] < since:
                continue
            rtype = rec.get("type")
            if rtype == "assistant":
                origin = "auto" if (session_auto or rec.get("entrypoint") == "sdk-cli") else "interactive"
                for b in (rec.get("message") or {}).get("content") or []:
                    if not isinstance(b, dict) or b.get("type") != "tool_use":
                        continue
                    inp = b.get("input") or {}
                    if b.get("name") == "Skill" and inp.get("skill"):
                        yield "skill", str(inp["skill"]).lstrip("/"), origin, stamp, ""
                    elif b.get("name") in ("Agent", "Task"):
                        yield "agent", str(inp.get("subagent_type") or "general-purpose"), origin, stamp, ""
                    else:
                        if tools:
                            for kind, key in tool_use_events(b.get("name"), inp, names):
                                if kind in tools:
                                    yield kind, key, origin, stamp, ""
                        if bypass and b.get("name") == "Bash":
                            cmd = str(inp.get("command") or "")
                            for skill, kind in bypass_skills(bypass, cmd, rec.get("cwd"), stamp):
                                pending.setdefault(b.get("id") or id(b), []).append(
                                    (kind, skill, origin, stamp, cmd))
            elif rtype == "user":
                text = user_text(rec)
                if not text:
                    continue
                origin = user_origin(rec)
                m = BODY_RE.match(text)
                if m:
                    if body:
                        yield "body", m.group(1).rstrip("/").rsplit("/", 1)[-1], origin, stamp, ""
                    continue
                if sub:
                    continue
                m = CMD_RE.search(text)
                if m:
                    yield "slash", m.group(1), origin, stamp, ""
                    continue
                # The first line only, and only when it opens with a letter or digit: what the
                # human types is one paragraph, and what follows a newline (or opens with a box
                # rule, a bullet, a cowsay border) is pasted output that would match everything.
                s = text.strip().split("\n", 1)[0].strip()
                if (origin != "interactive" or not s[:1].isalnum()
                        or s.startswith(harness_prefixes()) or fleet_typed(text)):
                    continue
                yield "prompt", None, origin, stamp, s
    for events in pending.values():
        yield from events


# The events of a transcript do not depend on the window, so a run reads each transcript once and
# keeps them, with how far it read; the next run reads only what a transcript has gained. A stats
# run over a month of transcripts is gigabytes of lines, almost none of them new.
CACHE_VERSION = 1
CACHE_KEEP_S = 14 * 86400   # a cache file no run has written in this long is for a skill set that is gone


def cache_dir():
    env = os.environ.get("CLAUDE_RECALL_CACHE")
    if env:
        return Path(env)
    return Path(os.environ.get("XDG_CACHE_HOME") or HOME / ".cache") / "claude-recall"


SCAN_WORKERS = 8   # processes for a first run; a run that gained little reads inline
SCAN_CHUNK = 16    # transcripts a worker takes at a time


_scan_shape = ()


def _scan_init(kinds, names):
    global _scan_shape
    _scan_shape = (kinds, names)


def _scan(job):
    """One worker's read of one transcript: (path, size, new events, offset, session origin), or
    None when it cannot be read, so the cache keeps what it had."""
    path, size, offset, auto = job
    state = {"offset": offset, "auto": auto}
    try:
        events = [list(ev) for ev in stats_events(path, "", _scan_shape[0], _scan_shape[1], None, state)]
    except OSError:
        return None
    return path, size, events, state["offset"], state["auto"]


class EventCache:
    """Per transcript: [size, offset, session origin, events], kept in one file per scan shape
    (the use kinds asked for and the skill names they match), so a different shape never reads
    another's events."""

    def __init__(self, kinds, names):
        tools = sorted({"read", "script", "mention"} & set(kinds))
        shape = (CACHE_VERSION, tools, "body" in kinds, sorted(names) if tools else [],
                 sorted(cli_names(names)) if "mention" in tools else [])
        self.kinds = tuple(tools) + (("body",) if "body" in kinds else ())
        self.names = names
        self.path = cache_dir() / f"stats-{hashlib.sha1(repr(shape).encode()).hexdigest()[:12]}.json"
        self.dirty = False
        try:
            self.files = json.loads(self.path.read_text())
        except (OSError, ValueError):
            self.files = {}

    def entry(self, path, size):
        """The transcript's entry, [0, 0, None, []] when it is new or shorter than it was (not an
        append, so read it again)."""
        ent = self.files.get(str(path))
        return [0, 0, None, []] if ent is None or size < ent[0] else ent

    def fill(self, found):
        """Bring the cache up to date for found, [(path, size)]: each transcript that gained bytes
        is read from where the cache stopped. A first run has thousands to read, so they are read
        in worker processes; the entries come back and are stored here."""
        todo = [(p, n) for p, n in found if self.entry(p, n)[0] != n]
        if not todo:
            return
        jobs = [(p, n, self.entry(p, n)[1], self.entry(p, n)[2]) for p, n in todo]
        workers = min(SCAN_WORKERS, (os.cpu_count() or 2) // 2, len(jobs) // SCAN_CHUNK)
        if workers > 1:
            with multiprocessing.get_context("fork").Pool(workers, _scan_init, (self.kinds, self.names)) as pool:
                done = list(pool.imap_unordered(_scan, jobs, SCAN_CHUNK))
        else:
            _scan_init(self.kinds, self.names)
            done = [_scan(j) for j in jobs]
        for path, size, events, offset, auto in filter(None, done):
            ent = self.entry(path, size)
            ent[3] = ent[3] + events
            ent[:3] = [size, offset, auto]
            self.files[str(path)] = ent
            self.dirty = True

    def events(self, path):
        return self.files.get(str(path), (0, 0, None, []))[3]

    def save(self, live):
        """Write the cache, less the transcripts that are gone, when a run changed it."""
        gone = [k for k in self.files if k not in live]
        if not self.dirty and not gone:
            return
        for k in gone:
            del self.files[k]
        try:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            tmp = self.path.with_name(f"{self.path.name}.{os.getpid()}.tmp")
            tmp.write_text(json.dumps(self.files, ensure_ascii=False, separators=(",", ":")))
            os.replace(tmp, self.path)
            now = time.time()
            for old in self.path.parent.glob("stats-*.json"):
                if now - old.stat().st_mtime > CACHE_KEEP_S:
                    old.unlink()
        except OSError as e:
            print(f"claude-recall stats: cache not written ({e})", file=sys.stderr)


def cmd_stats(a):
    """Count slash commands, skills, subagents and repeated prompts. SESSIONS is the
    headline: a /loop that re-fires a command 200 times in one session is one session."""
    kinds = set(a.kind.split(",")) if a.kind else set(DEFAULT_KINDS)
    bad = kinds - set(STATS_KINDS)
    if bad:
        print(f"claude-recall stats: unknown kind {','.join(sorted(bad))} "
              f"(one of {','.join(STATS_KINDS)})", file=sys.stderr)
        return 2
    since, since_epoch = window_bound(a.since or days_ago(a.days))

    intents = load_intents() if "intent" in kinds else []
    if "intent" in kinds and not intents:
        print(f"claude-recall stats: no intents in {intents_path()}", file=sys.stderr)
    covers = {name: skills for name, skills, _ in intents}
    names = frozenset(skill_names()) if kinds & set(USE_KINDS) else frozenset()
    hand = None
    if set(HAND_KINDS) & kinds:
        mod = hook_module("hand_methods")  # owns metadata.replaces
        hand = (mod, [{**r, "_since": row_since(mod, r)} for r in mod.load_rules()])
    agg = {}
    used = {}  # session -> skills and slash commands it ran, for intent coverage
    # skill -> the sessions that used it by any counted use kind, so one session that calls a
    # skill and reads its SKILL.md is one session, not two (skill-drift --overrides reads it)
    skill_sessions = {}

    def add(kind, key, shown, bucket, session, origin, example):
        row = agg.setdefault((kind, key, bucket), {
            "calls": 0, "sessions": set(), "interactive": set(), "auto": set(),
            "example": _flatten(example, 100), "shown": {}})
        row["calls"] += 1
        row["shown"][shown] = row["shown"].get(shown, 0) + 1
        row["sessions"].add(session)
        row[origin].add(session)
        if kind in ("skill", "slash") + USE_KINDS:
            skill_sessions.setdefault(key, set()).add(session)

    # covered_from: the time from which every transcript root with a file has transcripts, so a
    # caller can tell a quiet window from a corpus that does not cover it (skill-drift
    # --overrides refuses then). Per root, since one account reaching back does not cover
    # another that was wiped. A file last written before the window holds only older events, so
    # its mtime is an upper bound on the root's reach; with none, the root's first event read.
    older, read = {}, {}
    # The hand kinds (bypass, denied, prerow) match each Bash call against rules that change under
    # the transcripts, so they are read afresh; every other kind comes from the event cache.
    cache = None if hand else EventCache(kinds, names)
    live, found = set(), []
    for path in iter_files():
        try:
            st = path.stat()
        except OSError:
            continue
        live.add(str(path))
        found.append((path, st.st_size, st.st_mtime))
    if cache:
        cache.fill([(p, n) for p, n, m in found if m >= since_epoch])
    for path, size, mtime in found:
        root = next((r for r in ROOTS if path.is_relative_to(r)), None)
        if mtime < since_epoch:
            older[root] = min(older.get(root, mtime), mtime)
            continue
        read.setdefault(root, []).append(path)
        session = path.parent.parent.name if "subagents" in path.parts else path.stem
        project = None
        try:
            events = cache.events(path) if cache else stats_events(path, since, kinds, names, hand)
            for kind, key, origin, stamp, example in events:
                if stamp[:19] < since:
                    continue
                day = stamp[:10]
                if kind in ("skill", "slash"):
                    used.setdefault(session, set()).add(key)
                if a.origin != "all" and origin != a.origin:
                    continue
                if project is None:
                    project = stats_repo(session_meta_project(path))
                if a.project and a.project not in project:
                    continue
                if a.by == "week":
                    y, w, _ = datetime.strptime(day, "%Y-%m-%d").isocalendar()
                    bucket = f"{y}-W{w:02d}"
                elif a.by == "project":
                    bucket = project
                else:
                    bucket = ""
                if kind != "prompt":
                    if kind in kinds:
                        add(kind, key, key, bucket, session, origin, example)
                    continue
                for name in match_intents(intents, example):
                    add("intent", name, name, bucket, session, origin, example)
                if "prompt" in kinds:
                    shown = normalize_prompt(example)
                    if len(shown.split()) >= a.min_words:
                        add("prompt", cluster_key(shown), shown, bucket, session, origin, example)
        except OSError:
            continue

    if cache:
        cache.save(live)

    rows = [{
        "kind": k, "key": max(r["shown"], key=r["shown"].get), "bucket": b,
        "calls": r["calls"], "sessions": len(r["sessions"]),
        "interactive_sessions": len(r["interactive"]),
        "auto_sessions": len(r["auto"]), "example": r["example"],
        # intent only: the sessions where a skill that covers it actually ran. A low share
        # means the task gets described in words and the skill never fires.
        **({"covered_sessions": sum(1 for x in r["sessions"] if used.get(x, set()) & covers[key]),
            "covered_by": sorted(covers[key])} if k == "intent" else {}),
        # bypass only: the sessions that also used the skill (any counted use kind). The rest
        # did its work by hand with the skill never loaded.
        **({"covered_sessions": sum(1 for x in r["sessions"]
                                    if key in used.get(x, set()) or x in skill_sessions.get(key, ()))}
           if k in HAND_KINDS else {}),
    } for (k, key, b), r in agg.items() if len(r["sessions"]) >= a.min]
    rows.sort(key=lambda r: (STATS_KINDS.index(r["kind"]), r["bucket"],
                             -r["sessions"], -r["calls"], r["key"]))
    if a.top:
        seen, kept = {}, []
        for r in rows:
            g = (r["kind"], r["bucket"])
            seen[g] = seen.get(g, 0) + 1
            if seen[g] <= a.top:
                kept.append(r)
        rows = kept

    reach = [datetime.fromtimestamp(older[r], timezone.utc).strftime("%Y-%m-%dT%H:%M:%S")
             if r in older else min(filter(None, map(first_ts, read[r])), default=None)
             for r in set(older) | set(read)]
    covered_from = None if not reach or None in reach else max(reach)

    if a.json:
        print(json.dumps({"since": since, "covered_from": covered_from, "origin": a.origin, "by": a.by or "",
                          "rows": rows,
                          "skill_sessions": {k: len(v) for k, v in sorted(skill_sessions.items())}},
                         ensure_ascii=False))
        return 0
    if not rows:
        print(f"nothing counted since {since}")
        return 0
    last = None
    for r in rows:
        g = (r["kind"], r["bucket"])
        if g != last:
            head = r["kind"] + (f"  {r['bucket']}" if r["bucket"] else "")
            print(c(BOLD, f"\n{head}") + c(DIM, "   sessions  calls  inter  auto"))
            last = g
        key = r["key"]
        if r["kind"] == "prompt":
            key = f"{key}  {c(DIM, '| ' + r['example'])}"
        elif r["kind"] == "intent":
            by = ",".join(r["covered_by"]) or "no skill"
            cov = f"skill ran in {r['covered_sessions']}/{r['sessions']} ({by})"
            key = f"{key}  {c(DIM, cov)}"
        elif r["kind"] in HAND_KINDS:
            cov = f"skill used in {r['covered_sessions']}/{r['sessions']} | {r['example']}"
            key = f"{key}  {c(DIM, cov)}"
        print(f"  {r['sessions']:>8} {r['calls']:>6} {r['interactive_sessions']:>6} "
              f"{r['auto_sessions']:>5}  {key}")
    print(c(DIM, f"\nsince {since}, origin {a.origin}"))
    return 0
