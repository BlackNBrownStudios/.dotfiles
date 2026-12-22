"""claude-recall, the `tool-output` command: the tokens each response and tool result cost, cut by tool, command, file type, skill and more.

A part of claude-recall (entry: .local/src/claude-recall/claude-recall, which keeps `main` and the argument parser); a part imports only the parts listed before it in the entry's usage text.
"""

import argparse
import functools
import json
import re
from datetime import datetime
from functools import partial
from types import SimpleNamespace

from .base import BOLD, c, days_ago, DIM, iter_files, parse_line, project_of, result_text, window_bound
from .commands import bash_head, read_target, USAGE_FIELDS
from .classify import BODY_RE, human_prompt, session_kind, stats_repo, user_text


# A stretch of this many responses with no compaction is a long run: every tool result in it is
# re-read on each later response (about 32x its size on the 2026-11 fleet), so the longest are
# where a /compact would have paid most. 150 was the p99 stretch in the week to 2026-11-05
# (42 of 3,168; median 30). Tune with --long-turns.
LONG_TURNS = 150


MISS_SHARE = 0.5      # a response that reads back under half the context before it rewrote the prefix


CW_CAUSES = ("start", "subagent_start", "compaction", "idle_expiry", "prefix_change", "tail")


def cache_write_cause(turn, kind, compacted, cache_read, prev_ctx, gap, ttl):
    """Why a response wrote cache: the first response of a transcript, the first after a compaction,
    a miss (under MISS_SHARE of the prior context read back) after an idle gap past the cache TTL or
    without one (something changed the prefix), or the tail: the new turn's own content."""
    if turn == 1:
        return "subagent_start" if kind == "subagent" else "start"
    if compacted:
        return "compaction"
    if prev_ctx and cache_read < MISS_SHARE * prev_ctx:
        return "idle_expiry" if gap > ttl else "prefix_change"
    return "tail"


def ts_epoch(ts):
    try:
        return datetime.fromisoformat(ts.replace("Z", "+00:00")).timestamp()
    except ValueError:
        return 0.0


def ms_bucket(ms):
    """A wall time to two significant figures, so a row keeps a few hundred counts, not one per call."""
    return ms if ms < 100 else int(float(f"{ms:.2g}"))


def timed(x):
    """A row's bucketed times as timed (its results with a time: one whose call is in the
    transcript), ms_total, and p50_ms and p95_ms to two significant figures, None with no time."""
    times, seen = x.pop("times", {}), 0
    n = sum(times.values())
    x.update(timed=n, ms_total=x.get("ms_total", 0), p50_ms=None, p95_ms=None)
    for ms in sorted(times):
        seen += times[ms]
        if x["p50_ms"] is None and seen * 2 >= n:
            x["p50_ms"] = ms
        if seen * 100 >= n * 95:
            x["p95_ms"] = ms
            break


def fmt_ms(ms):
    """120ms, 4.2s, 3m, 2.5h: a wall time for the text report."""
    if ms is None:
        return "-"
    return f"{ms}ms" if ms < 1000 else f"{ms / 1000:.1f}s" if ms < 60_000 else \
        f"{ms // 60_000}m" if ms < 3_600_000 else f"{ms / 3_600_000:.1f}h"


SKILL_NONE = "(no skill)"  # the --by skill row for responses in no skill's span


FORKED = re.compile(r'\ASkill "[^"]+" launched \(forked')


def tool_output_file(path, since, until, emit, skills=False):
    """Stream one transcript: emit('turn', ...) per API response, emit('result', ...) per tool
    result, with its wall time in ms from its call (None when the call is not in this transcript)
    and how many later turns re-read the result before a compaction drops it, and
    emit('segment', ...) per stretch between compactions that had a response in the window,
    emit('session', ...) once with its responses in the window, and emit('hook', ...) per turn a
    hook forced (Stop feedback, a PreToolUse deny).
    With skills, each turn carries the skill whose span it is in: a span opens at a Skill call or a
    loaded skill body (a typed /skill loads one) and runs to the next prompt a person typed or the
    next skill. A forked skill runs in a subagent, so its own thread stays in the span before it.
    A subagent thread's turns carry ("inherit", session, agent id): the span of the Agent or Skill
    call that started it. That call's result names the agent (toolUseResult.agentId, the
    agent-<id>.jsonl stem); emit('spawn', ...) records it and the caller resolves the refs once
    every transcript is read. emit('span', ...) marks each span opened in the window.
    A turn carries why it wrote cache and its context split three ways: start (the transcript's
    first context: system prompt, rules, first prompt), tool (tool output since the last
    compaction) and conversation (the rest: model text, hook and system text, loaded skills)."""
    uses, pending, seen_msgs, turns = {}, [], set(), 0
    project, seg = None, {"start": 0, "in_win": 0, "carried": 0, "chars": 0, "last": ""}
    kind = "subagent" if "subagents" in path.parts else "main"
    # The session that pays for this transcript: its own, or its parent's for a subagent thread.
    session = path.parts[path.parts.index("subagents") - 1] if kind == "subagent" else path.stem
    first_ctx, prev_ctx, prev_ts, live_tool, compacted, in_win = 0, 0, 0.0, 0, False, 0
    ttl = 300  # the TTL of the prefix written before: 1h when that write was ephemeral_1h
    cur = ("inherit", session, path.stem.removeprefix("agent-")) if skills and kind == "subagent" else None
    before = {}  # Skill tool_use id -> the span it replaced, restored when the skill forks
    calls = {}  # Agent/Skill tool_use id -> the span its subagent, if it starts one, inherits

    def open_span(name, ts):
        """A skill's span opens, unless it is the one already open: a Skill call names "plug:x" and
        the body it loads names "x"."""
        nonlocal cur
        if not (isinstance(cur, str) and cur.rsplit(":", 1)[-1] == name.rsplit(":", 1)[-1]):
            cur = name
            if since <= ts < until:
                emit("span", {"session": session, "skill": name, "project": project or "?"})

    def settle(compacted):
        for r in pending:
            r["carried_turns"] = turns - r.pop("at")
            seg["carried"] += r["chars"] * max(r["carried_turns"], 0)
            seg["chars"] += r["chars"]
            emit("result", r)
        pending.clear()
        if seg["in_win"]:
            emit("segment", {"session": path.stem, "project": project or "?",
                             "turns": turns - seg["start"], "chars": seg["chars"],
                             "carried": seg["carried"], "compacted": compacted, "last": seg["last"]})
        seg.update(start=turns, in_win=0, carried=0, chars=0, last="")

    for line in path.open(errors="replace"):
        if '"compact_boundary"' in line:
            settle(True)
            live_tool, compacted = 0, True
            continue
        stop = '"Stop hook feedback' in line
        if '"type":"assistant"' not in line and '"tool_result"' not in line and not stop \
                and not (skills and '"type":"user"' in line):
            continue
        rec = parse_line(line)
        if not rec:
            continue
        if project is None and rec.get("cwd"):
            project = stats_repo(project_of(rec, path))
        ts = str(rec.get("timestamp") or "")
        msg = rec.get("message") or {}
        if stop and rec.get("type") == "user" and str(msg.get("content") or "").startswith("Stop hook feedback"):
            if since <= ts < until:
                emit("hook", {"project": project or "?", "what": "stop_feedback"})
            continue
        if rec.get("type") == "assistant":
            mid = msg.get("id")
            if mid and mid not in seen_msgs:
                seen_msgs.add(mid)
                turns += 1
                u = msg.get("usage") or {}
                n = {f: int(u.get(f) or 0) for f in USAGE_FIELDS}
                ctx = n["input_tokens"] + n["cache_creation_input_tokens"] + n["cache_read_input_tokens"]
                now = ts_epoch(ts)
                cause = cache_write_cause(turns, kind, compacted, n["cache_read_input_tokens"], prev_ctx,
                                          now - prev_ts if prev_ts else 0, ttl)
                if n["cache_creation_input_tokens"]:
                    ttl = 3600 if int((u.get("cache_creation") or {}).get("ephemeral_1h_input_tokens") or 0) else 300
                first_ctx = first_ctx or ctx
                start = min(first_ctx, ctx)
                tool = min(live_tool, ctx - start)
                prev_ctx, prev_ts, compacted = ctx, now or prev_ts, False
                if since <= ts < until:
                    seg["in_win"] += 1
                    seg["last"] = ts
                    in_win += 1
                    emit("turn", {"ts": ts, "project": project or "?", "path": path,
                                  "model": msg.get("model") or "?", **n, "cw_cause": cause,
                                  "split": (start, tool, ctx - start - tool), "session": session, "skill": cur})
            for b in msg.get("content") or []:
                if isinstance(b, dict) and b.get("type") == "tool_use":
                    name, inp = b.get("name") or "?", b.get("input") or {}
                    cmd = bash_head(inp.get("command") or "") if name == "Bash" else None
                    uses[b.get("id")] = (name, cmd, read_target(name, inp), ts_epoch(ts), msg.get("model") or "?")
                    if skills and name in ("Agent", "Task"):
                        calls[b.get("id")] = cur
                    elif skills and name == "Skill" and inp.get("skill"):
                        skill = str(inp["skill"]).lstrip("/")
                        calls[b.get("id")], before[b.get("id")] = skill, cur
                        open_span(skill, ts)
            continue
        if skills and rec.get("type") == "user":
            text = user_text(rec)
            if text is not None:
                m = BODY_RE.match(text)
                if m:
                    open_span(m.group(1).rstrip("/").rsplit("/", 1)[-1], ts)
                elif kind == "main" and human_prompt(rec, text):
                    cur = None
                continue
        win = since <= ts < until
        for b in msg.get("content") or [] if isinstance(msg.get("content"), list) else []:
            if not isinstance(b, dict) or b.get("type") != "tool_result":
                continue
            text = result_text(b)
            live_tool += len(text) // 4
            tid = b.get("tool_use_id")
            res = rec.get("toolUseResult") if tid in calls else None
            agent = res.get("agentId") if isinstance(res, dict) else None
            if isinstance(agent, str):
                emit("spawn", {"session": session, "id": agent, "skill": calls[tid], "project": project or "?"})
            # A forked skill hands back to its caller; a failed call never ran, so its span is undone.
            if tid in before and (b.get("is_error") or FORKED.match(text)):
                prev = before.pop(tid)
                if b.get("is_error") and prev != cur and since <= ts < until:
                    emit("span", {"session": session, "skill": cur, "project": project or "?", "n": -1})
                cur = prev
            if not win:
                continue
            if b.get("is_error") and text.startswith("PreToolUse:") and "hook error" in text[:200]:
                emit("hook", {"project": project or "?", "what": "tool_denied"})
            name, cmd, ftype, began, model = uses.get(tid, ("?", None, None, 0.0, "?"))
            ended = ts_epoch(ts)
            pending.append({"ts": ts, "project": project or "?", "tool": name, "command": cmd,
                            "filetype": ftype, "kind": kind, "session": session, "path": path, "model": model,
                            "chars": len(text), "at": turns,
                            "ms": round((ended - began) * 1000) if began and ended >= began else None})
    settle(False)
    if in_win and kind == "main":
        emit("session", {"project": project or "?", "turns": in_win})


SESSION_KINDS = ("hand", "dispatched", "runner", "subagent")  # --kind: classify.session_kind's values


def add_kind_json(parser):
    """The last two tool-output options: --kind (a session-kind cut, before every --by cut) and --json."""
    parser.add_argument("--kind", choices=SESSION_KINDS,
                        help="keep one session kind before every cut, totals included: hand, dispatched "
                             "(one-shot), runner or subagent. A subagent thread counts with its parent's "
                             "kind, so --kind hand holds a hand session's subagents; --kind subagent keeps "
                             "only those threads. (--by kind is the other cut: main or subagent.)")
    parser.add_argument("--json", action="store_true")


@functools.cache
def _transcript_kind(path):
    """A transcript's session kind, from its first typed (non-meta, not a tool result) user record: subagent
    for a subagent thread, hand for a transcript with none; None when the file cannot be read."""
    entry = prompt = None
    try:
        with path.open(errors="replace") as fh:
            for line in fh:
                if '"type":"user"' not in line:
                    continue
                rec = parse_line(line)
                if rec and rec.get("type") == "user" and not rec.get("isMeta") and user_text(rec):
                    entry, prompt = rec.get("entrypoint"), user_text(rec)
                    break
    except OSError:
        return None
    return session_kind(path, entry, prompt)


def keeps_kind(path, want):
    """Whether a transcript is in a --kind cut. Each is classed once (cached by path); a subagent
    thread has the kind of the session that pays for it, its parent's transcript, unless want is
    "subagent", which keeps only those threads. A subagent whose parent transcript is gone matches
    no session kind."""
    if "subagents" not in path.parts:
        return want != "subagent" and _transcript_kind(path) == want
    if want == "subagent":
        return True
    parent = path.parent.parent.with_suffix(".jsonl")
    return parent.is_file() and _transcript_kind(parent) == want


def response_tokens(r):
    """Every token a row's responses read or wrote."""
    return sum(r[f] for f in USAGE_FIELDS)


RESULT_BY = {"tool": lambda r: r["tool"], "command": lambda r: r.get("command") or "?",
             "filetype": lambda r: r.get("filetype"), "kind": lambda r: r["kind"],
             "session": lambda r: r["session"]}  # cuts of tool results


TURN_BY = {"day": lambda r: r["ts"][:10],
           "week": lambda r: datetime.strptime(r["ts"][:10], "%Y-%m-%d").strftime("%G-W%V"),
           "project": lambda r: r["project"],
           # A subagent thread is its own kind here, not its parent's; a result's model is its call's.
           "model-kind": lambda r: f"{r['model']} {_transcript_kind(r['path']) or '?'}"}  # cuts of responses too


SKILL_BY = ("skill", "session,skill")  # cuts of responses by the skill span they are in


def tool_output_by(v):
    """A --by value: one cut, or two cuts of tool results joined by a comma."""
    keys = v.split(",")
    if v in SKILL_BY or (len(keys) == 1 and (keys[0] in RESULT_BY or keys[0] in TURN_BY)) or \
            (len(keys) == 2 and keys[0] != keys[1] and all(k in RESULT_BY for k in keys)):
        return v
    raise argparse.ArgumentTypeError(f"{v!r}: one of {', '.join([*RESULT_BY, *TURN_BY, *SKILL_BY])}, "
                                     f"or two of {', '.join(RESULT_BY)} joined by a comma")


def _new_tally(by_list):
    """The accumulators one scan fills: a row map per --by cut (one scan serves every cut), and the totals."""
    cuts = []
    for by in dict.fromkeys(by_list or ["tool"]):
        keys = by.split(",")
        cuts.append({"by": by, "keys": keys, "rows": {},
                     "fns": [] if by in SKILL_BY else [{**RESULT_BY, **TURN_BY}[k] for k in keys]})
    totals = {f: 0 for f in USAGE_FIELDS}
    totals.update(turns=0, calls=0, chars=0, carried=0, bash_calls=0, bash_chars=0)
    return SimpleNamespace(
        cuts=cuts, skills=any(cut["by"] in SKILL_BY for cut in cuts), totals=totals,
        # Responses by (paying session, skill or an unresolved subagent ref), subagents by (session,
        # agent id) -> the span that started them, and spans opened by (session, skill).
        span_turns={}, spawns={}, spans={},
        cw_by_cause={k: 0 for k in CW_CAUSES}, split={"start": 0, "tool": 0, "conversation": 0},
        hooks={"stop_feedback": 0, "tool_denied": 0}, segments=[], session_turns=[])


def _cut_bucket(cut, r):
    """Two keys (`session,tool`) make a row per pair, its key a list of both. A result with
    no value for a cut (filetype of a non-file tool) has no row, as with one key."""
    k = tuple(f(r) for f in cut["fns"])
    return None if None in k else k if len(k) > 1 else k[0]


def _cut_row(cut, k):
    """The row of a cut for key k, made empty on first use."""
    return cut["rows"].setdefault(k, {"key": k, "turns": 0, **{f: 0 for f in USAGE_FIELDS},
                                      "calls": 0, "chars": 0, "carried": 0,
                                      "bash_calls": 0, "bash_chars": 0})


def _tally_turn(st, r):
    """Add one API response to the totals, the cause and context splits and every response cut."""
    if st.skills:
        x = st.span_turns.setdefault((r["session"], r["skill"]), {"turns": 0, **{f: 0 for f in USAGE_FIELDS}})
        x["turns"] += 1
        for f in USAGE_FIELDS:
            x[f] += r[f]
    st.totals["turns"] += 1
    for f in USAGE_FIELDS:
        st.totals[f] += r[f]
    st.cw_by_cause[r["cw_cause"]] += r["cache_creation_input_tokens"]
    for k, v in zip(st.split, r["split"]):
        st.split[k] += v
    for cut in st.cuts:
        if cut["by"] in TURN_BY:
            x = _cut_row(cut, _cut_bucket(cut, r))
            x["turns"] += 1
            for f in USAGE_FIELDS:
                x[f] += r[f]


def _tally_result(st, r):
    """Add one tool result to the totals and to every tool-result cut it has a key in."""
    carried = r["chars"] * max(r["carried_turns"], 0)
    totals = st.totals
    totals["calls"] += 1
    totals["chars"] += r["chars"]
    totals["carried"] += carried
    if r["tool"] == "Bash":
        totals["bash_calls"] += 1
        totals["bash_chars"] += r["chars"]
    for cut in st.cuts:
        if cut["by"] in SKILL_BY:
            continue
        key = None if "command" in cut["keys"] and r["tool"] != "Bash" else _cut_bucket(cut, r)
        if key is None:
            continue
        x = _cut_row(cut, key)
        x["calls"] += 1
        x["chars"] += r["chars"]
        x["carried"] += carried
        if r["ms"] is not None:
            times = x.setdefault("times", {})
            b = ms_bucket(r["ms"])
            times[b] = times.get(b, 0) + 1
            x["ms_total"] = x.get("ms_total", 0) + r["ms"]
        if r["tool"] == "Bash":
            x["bash_calls"] += 1
            x["bash_chars"] += r["chars"]


def _tally(st, project, kind, r):
    """The emit callback of one scan: route a record of tool_output_file into the tally st."""
    if project and project not in r["project"]:
        return
    if kind == "segment":
        st.segments.append(r)
    elif kind == "session":
        st.session_turns.append(r["turns"])
    elif kind == "hook":
        st.hooks[r["what"]] += 1
    elif kind == "spawn":
        st.spawns[(r["session"], r["id"])] = r["skill"]
    elif kind == "span":
        st.spans[(r["session"], r["skill"])] = st.spans.get((r["session"], r["skill"]), 0) + r.get("n", 1)
    elif kind == "turn":
        _tally_turn(st, r)
    else:
        _tally_result(st, r)


def _resolve_skill(spawns, ref):
    """A subagent's ("inherit", session, id) -> the skill of the call that started it; a nested
    subagent follows its parent's ref. A thread with no recorded call is in no skill."""
    for _ in range(8):
        if not isinstance(ref, tuple):
            return ref
        ref = spawns.get(ref[1:])
    return None


def _fold_skill_rows(st):
    """After the scan: fold the skill spans and their responses into the skill cuts' rows, finish every row."""
    for (sess, ref), u in st.span_turns.items():
        skill = _resolve_skill(st.spawns, ref) or SKILL_NONE
        for cut in st.cuts:
            if cut["by"] not in SKILL_BY:
                continue
            x = _cut_row(cut, skill if cut["by"] == "skill" else (sess, skill))
            x.setdefault("spans", 0)
            x.setdefault("session_set", set()).add(sess)
            x["turns"] += u["turns"]
            for f in USAGE_FIELDS:
                x[f] += u[f]
    for (sess, skill), n in st.spans.items():
        for cut in st.cuts if n else ():
            if cut["by"] in SKILL_BY:
                x = _cut_row(cut, skill if cut["by"] == "skill" else (sess, skill))
                x["spans"] = x.get("spans", 0) + n
                x.setdefault("session_set", set()).add(sess)
    for cut in st.cuts:
        for x in cut["rows"].values() if cut["by"] in SKILL_BY else ():
            x["sessions"] = len(x.pop("session_set", ()))
            x.setdefault("spans", 0)
        for x in cut["rows"].values() if cut["by"] not in SKILL_BY else ():
            timed(x)


def _order_cut(cut, top):
    """A cut's rows in print order, cut to the top --top unless it is a time or kind cut."""
    by = cut["by"]
    order = sorted(cut["rows"].values(), key=lambda r: r["key"]) if by in ("day", "week") \
        else sorted(cut["rows"].values(), key=lambda r: -response_tokens(r)) if by in SKILL_BY \
        else sorted(cut["rows"].values(), key=lambda r: -r["chars"])
    return order[:top] if top and by not in ("day", "week", "kind") else order


def _cadence(st, long_turns):
    """The compaction cadence and the session lengths -> (long_runs, long stretches, sessions)."""
    # Compaction cadence: the stretches that ran longest without one, by what they re-read.
    long = sorted((x for x in st.segments if x["turns"] >= long_turns), key=lambda x: -x["carried"])
    long_runs = {"turns_over": long_turns, "stretches": len(st.segments), "long": len(long),
                 "rows": long[:10]}
    # A one-response transcript is a print call (a lane, a judge), not a working session.
    ts = sorted(t for t in st.session_turns if t > 1)
    sessions = {"count": len(ts), "single": len(st.session_turns) - len(ts),
                "p50": ts[len(ts) // 2] if ts else None,
                "p90": ts[min(len(ts) - 1, len(ts) * 9 // 10)] if ts else None}
    return long_runs, long, sessions


def _print_tool_output_head(st, since, files, sessions, long, long_turns):
    """Print the totals block above the tables: tokens, tool results, carried output, causes, compaction."""
    t, cw_by_cause, split, hooks = st.totals, st.cw_by_cause, st.split, st.hooks
    billed_in = t["input_tokens"] + t["cache_creation_input_tokens"] + t["cache_read_input_tokens"]
    print(c(BOLD, f"since {since}: {files} transcripts, {t['turns']:,} API responses"))
    print(f"  input {t['input_tokens']:,}  cache write {t['cache_creation_input_tokens']:,}  "
          f"cache read {t['cache_read_input_tokens']:,}  output {t['output_tokens']:,} tokens")
    if t["turns"]:
        print(f"  context per response {billed_in // t['turns']:,} tokens; "
              f"cache read is {100 * t['cache_read_input_tokens'] / max(billed_in, 1):.0f}% of input")
    print(f"  tool results {t['calls']:,} calls, {t['chars']:,} chars (~{t['chars'] // 4:,} tokens); "
          f"Bash {t['bash_calls']:,} calls, {t['bash_chars'] // max(t['bash_calls'], 1):,} chars/call")
    print(f"  carried: tool output re-read {t['carried'] // 4:,} tokens' worth before compaction "
          f"({t['carried'] // max(t['chars'], 1)}x its size), ~{100 * t['carried'] / 4 / max(billed_in, 1):.0f}% of input")
    cw = max(sum(cw_by_cause.values()), 1)
    print("  cache write by cause: " + ", ".join(f"{k} {100 * v / cw:.0f}%" for k, v in cw_by_cause.items() if v))
    print("  context split: " + ", ".join(f"{k} {100 * v / max(billed_in, 1):.0f}%" for k, v in split.items()))
    print(f"  main sessions: {sessions['count']:,} (and {sessions['single']:,} one-response calls), "
          f"responses p50 {sessions['p50']}, p90 {sessions['p90']}; "
          f"hook-forced turns: {hooks['stop_feedback']:,} Stop feedback, {hooks['tool_denied']:,} denied calls")
    print(f"  compaction: {len(long)} of {len(st.segments)} stretches ran {long_turns}+ responses without one"
          + "".join(f"\n    {x['session'][:8]} {x['project']}: {x['turns']:,} responses, carried "
                    f"{x['carried'] // 4:,} tokens' worth ({x['carried'] // max(x['chars'], 1)}x)"
                    for x in long[:3]) + "\n")


def _print_cut_table(by, order, t):
    """Print one cut's table: skill spans, tool results (calls, chars, times) or responses."""
    if by in SKILL_BY:
        print(c(DIM, f"  {'spans':>6} {'sessions':>8} {'responses':>9} {'in+write':>13} {'cache read':>14} "
                     f"{'output':>11}  {by}"))
        for r in order:
            key = " ".join(r["key"]) if isinstance(r["key"], tuple) else r["key"]
            print(f"  {r['spans']:>6,} {r['sessions']:>8,} {r['turns']:>9,} "
                  f"{r['input_tokens'] + r['cache_creation_input_tokens']:>13,} "
                  f"{r['cache_read_input_tokens']:>14,} {r['output_tokens']:>11,}  {key}")
    elif by not in TURN_BY:
        print(c(DIM, f"  {'calls':>8} {'chars':>13} {'avg':>7} {'share':>6} {'carried~tok':>13} "
                     f"{'p50':>7} {'p95':>7} {'time':>7}  {by}"))
        for r in order:
            key = " ".join(r["key"]) if isinstance(r["key"], tuple) else r["key"]
            print(f"  {r['calls']:>8,} {r['chars']:>13,} {r['chars'] // max(r['calls'], 1):>7,} "
                  f"{100 * r['chars'] / max(t['chars'], 1):>5.1f}% {r['carried'] // 4:>13,} "
                  f"{fmt_ms(r['p50_ms']):>7} {fmt_ms(r['p95_ms']):>7} {fmt_ms(r['ms_total']):>7}  {key}")
    else:
        print(c(DIM, f"  {'responses':>9} {'in+write':>13} {'cache read':>14} {'output':>11} "
                     f"{'bash calls':>10} {'chars/call':>10} {'carried~tok':>13}  {by}"))
        for r in order:
            print(f"  {r['turns']:>9,} {r['input_tokens'] + r['cache_creation_input_tokens']:>13,} "
                  f"{r['cache_read_input_tokens']:>14,} {r['output_tokens']:>11,} {r['bash_calls']:>10,} "
                  f"{r['bash_chars'] // max(r['bash_calls'], 1):>10,} "
                  f"{r['carried'] // 4:>13,}  {r['key']}")


def cmd_tool_output(a):
    """Token use as a whole (API usage per response) and the tool output behind it."""
    since, since_epoch = window_bound(a.since or days_ago(a.days))
    until = window_bound(a.until)[0] if a.until else "9999"
    # One scan fills every --by cut: a snapshot that wants three cuts reads the transcripts once.
    st = _new_tally(a.by)
    seen, files = set(), 0
    for f in iter_files():
        try:
            real = f.resolve()
            if real in seen or real.stat().st_mtime < since_epoch:
                continue
        except OSError:
            continue
        if a.kind and not keeps_kind(real, a.kind):
            continue
        seen.add(real)
        files += 1
        tool_output_file(real, since, until, partial(_tally, st, a.project), st.skills)
    _fold_skill_rows(st)
    orders = {cut["by"]: _order_cut(cut, a.top) for cut in st.cuts}
    long_runs, long, sessions = _cadence(st, a.long_turns)
    if a.json:
        # One cut keeps the flat shape; several make `by` a list and `rows` a map from each cut.
        one = len(st.cuts) == 1
        print(json.dumps({"since": since, "until": a.until and until, "kind": a.kind,
                          "by": st.cuts[0]["by"] if one else list(orders),
                          "transcripts": files, "totals": st.totals,
                          "rows": orders[st.cuts[0]["by"]] if one else orders,
                          "long_runs": long_runs, "cache_write_by_cause": st.cw_by_cause,
                          "context_split": st.split, "sessions": sessions, "hook_turns": st.hooks}, indent=1))
        return 0
    if a.kind:
        print(c(DIM, f"only {a.kind} sessions' transcripts (a subagent's counts with its parent's kind)"))
    _print_tool_output_head(st, since, files, sessions, long, a.long_turns)
    for i, (by, order) in enumerate(orders.items()):
        if i:
            print()
        _print_cut_table(by, order, st.totals)
    return 0
