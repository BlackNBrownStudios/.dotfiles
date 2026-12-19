#!/usr/bin/env python3
"""agent-usage tokens: one JSON per day of token use, its one-line row, and a drift check.

  agent-usage tokens snapshot [--date D]                 write $TOKENS_DIR/<D>.json (default yesterday)
  agent-usage tokens line [--date D]                     the day's one-line row (default newest)
  agent-usage tokens json --date D                       the day's snapshot, for day-log
  agent-usage tokens check                               all three checks below, the gateway-errors watch
  agent-usage tokens check --drift                       the newest day against the 7 before it
  agent-usage tokens check --langfuse                    Langfuse unreadable for the last two nights
  agent-usage tokens check --gateway-errors              a gateway error class that means a bad request

No scanner of its own: every number comes from one of the counted tools, so this file only
joins them. Who owns which number:
  claude-recall tool-output  per-response tokens, context per response, tool output and its
                             carried cost, by project, tool, Bash command head and each
                             tool by file type (by_tool_filetype), and
                             the stretches that ran longest without a compaction (long_runs),
                             cache write by cause, the context split (start, tool,
                             conversation), responses per session, hook-forced turns
  claude-recall tool-calls   read discipline and read triggers (reads), hot_targets
  agent-usage langfuse       tool latency, tool errors by class, gateway calls, cost and errors;
                             null when Langfuse cannot answer
  agent-usage burn           cost (fleet_cost), merged PRs and cost per merged PR, start context
                             (first-turn median, and by origin), compactions, hand prompts and responses to the
                             first compaction (hand_to_compact), tokens by model
A day is the local calendar day, the window both tools are given exactly.

check with no flag runs --drift, --langfuse and --gateway-errors in that order, each printing its
line, and exits with the highest of their codes; one or more flags run only those. With more than
one check, a last line `reason: ` names each failing check's line and its code, which is the page
detail the watch shows. The gateway-errors watch runs the no-flag form.

check --drift exits 0 unless a watched number moved the worse way by more than TOKENS_DRIFT_PCT of the
median of the TOKENS_BASELINE_DAYS days before it, or the better way by more than TOKENS_SUSPECT_PCT
(a broken counter looks like a cliff); 1 on either, 2 when there is no fresh snapshot. Start context
is compared within each origin (runner, run, shepherd...) with TOKENS_ORIGIN_MIN (20) sessions that
day, never as one fleet-wide median, which moves with the mix of origins alone. It only
reports: nothing here stops, limits or slows a session (dotfiles CLAUDE.md "Hard limits on budgets").

check --langfuse is the read-health watch: 1 when the newest two snapshots both carry a null
langfuse section (the reader failed two nights running, the reason is in their errors), 0 when
either has figures or the reader has not run yet (a snapshot with no langfuse key at all), 2 as
above. One null night is quiet: Langfuse restarts and the next night fills the gap.

check --gateway-errors reads the newest snapshot's langfuse.gateway.by_error: 1 when a class in
TOKENS_GATEWAY_TRIP (default BadRequestError, comma separated) has at least TOKENS_GATEWAY_MIN (1)
errors from callers, 0 otherwise. Only the listed classes count: auth probes (HTTPException,
KeyNotFoundError) and budget or rate limits (BudgetExceededError, ProxyRateLimitError) are the
gateway doing its job, and a BadRequestError is a caller sending something the model API refuses.
A call llm-probe sent (probe_by_error, taken off by_error) is no caller: probing a route that
refuses is its job, and the free-routes watch owns that route (ar-10126); the line names those
apart. A null langfuse section is quiet here, since check --langfuse owns an unreadable reader.
2 as above. When SENTINEL_SINCE (the fix watermark watch-companion-loop passes) falls after the snapshot's day began, the same
rule runs on a live Langfuse read from that moment to now instead, so a resolved watch clears at
once and trips again only on errors after the fix; 2 when that read fails.
"""
import argparse
import contextlib
import datetime as dt
import io
import json
import math
import os
import shlex
import statistics
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.realpath(__file__)))
from agent_store import load_json, store_dir  # noqa: E402

ENV = os.environ
DIR = Path(ENV.get("TOKENS_DIR") or store_dir("token-usage", write=True))
RECALL = shlex.split(ENV.get("TOKENS_RECALL_CMD", "claude-recall tool-output"))
BURN = shlex.split(ENV.get("TOKENS_BURN_CMD", "agent-usage burn"))
CALLS = shlex.split(ENV.get("TOKENS_CALLS_CMD", "claude-recall tool-calls"))
LANGFUSE = shlex.split(ENV.get("TOKENS_LANGFUSE_CMD", "agent-usage langfuse"))
DRIFT_PCT = float(ENV.get("TOKENS_DRIFT_PCT", "25"))
SUSPECT_PCT = float(ENV.get("TOKENS_SUSPECT_PCT", "50"))
BASELINE_DAYS = int(ENV.get("TOKENS_BASELINE_DAYS", "7"))
MIN_BASELINE = 3      # fewer earlier days than this and there is no median to compare with
ORIGIN_MIN = int(ENV.get("TOKENS_ORIGIN_MIN", "20"))   # an origin's first-turn median counts from this many sessions a day
GATEWAY_TRIP = [c.strip() for c in (ENV.get("TOKENS_GATEWAY_TRIP") or "BadRequestError").split(",") if c.strip()]
GATEWAY_MIN = max(1, int(ENV.get("TOKENS_GATEWAY_MIN", "1")))   # 0 would trip every night
STALE_DAYS = 2        # the newest snapshot older than this means the nightly stopped
TOP_COMMANDS = 50     # the Bash commands named per day; the rest is the Bash row's Other
TOP_FILETYPES = 20    # the file types named per tool per day; the rest is that tool's Other
TOP_TARGETS = 20      # the files whose reads cost the most responses that day
# The watched numbers: (key, label, worse), worse the sign of a move for the worse. Each is a ratio,
# so a busy or a quiet day alone moves none. Start context is watched per origin (start_by_origin):
# the fleet-wide median sits between runner calls (~17k) and full sessions (~38k) and jumps with
# their mix (ar-10126).
WATCHED = (("context_per_response", "context per response", 1),
           ("carried_share", "carried share", 1))


def run_json(cmd, timeout=3600):
    """(parsed stdout, None) or (None, why)."""
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    except (OSError, subprocess.TimeoutExpired) as e:
        return None, f"{cmd[0]}: {e}"
    try:
        return json.loads(p.stdout), None
    except ValueError:
        return None, f"{' '.join(cmd[:3])}: exit {p.returncode}, {(p.stderr or p.stdout).strip()[-200:]}"


def today():
    return dt.date.fromisoformat(ENV["TOKENS_TODAY"]) if ENV.get("TOKENS_TODAY") else dt.date.today()


def day_window(day):
    start = dt.datetime.combine(day, dt.time()).astimezone()
    end = dt.datetime.combine(day + dt.timedelta(days=1), dt.time()).astimezone()
    return start, end


def snapshot(day):
    start, end = day_window(day)
    s, e = start.isoformat(timespec="seconds"), end.isoformat(timespec="seconds")
    # Cuts of one tool-output scan; the command and file type cuts are trimmed below, as --top is per scan.
    cuts = ("project", "command", "session,tool", "session,skill", "tool,filetype")
    recall = RECALL + ["--since", s, "--until", e, "--json", "--top", "0"]
    for cut in cuts:
        recall += ["--by", cut]
    jobs = {"recall": recall,
            "tool-calls": CALLS + ["--since", s, "--until", e, "--json", "--top", str(TOP_TARGETS)],
            "burn": BURN + ["--before", e, "--days", f"{(end - start).total_seconds() / 86400:.6f}", "--json"],
            "langfuse": LANGFUSE + ["--since", s, "--until", e]}
    with ThreadPoolExecutor(len(jobs)) as pool:  # independent reads: the day costs the slowest one
        got = dict(zip(jobs, pool.map(run_json, jobs.values())))
    errors = read_errors(got)
    whole, calls, burn = (got[k][0] or {} for k in ("recall", "tool-calls", "burn"))
    rows = whole.get("rows") or {}
    proj, cmd, tool, skill, ftype = ({**whole, "rows": rows.get(cut) or []} for cut in cuts)
    cmd["rows"] = cmd["rows"][:TOP_COMMANDS]

    t = proj.get("totals") or {}
    tu = usage(t)
    ctx, turns = tu["context"], tu["responses"]
    prs = burn.get("merged_prs")
    per_pr = burn.get("per_merged_pr") or {}
    by_project = {r["key"]: usage(r) for r in proj.get("rows") or []}
    for k, v in (burn.get("by_project") or {}).items():
        c = v.get("cost_usd")   # None when the fleet cost could not be read, never a $0
        by_project.setdefault(k, {}).update(sessions=v.get("sessions"), cost_usd=None if c is None else round(c, 2))
    long_runs = proj.get("long_runs") or {}
    fc = burn.get("fleet_cost")
    # Each session's fleet-cost spend in the day, and the dollars no session row carries (fleet_cost's
    # total.unattributed): the by_tool and by_skill split inputs.
    costs = {r["sid"]: r["usd"] for r in fc.get("by_session") or []} if fc else None
    rest = fc["total"]["unattributed"] if fc else 0.0
    rd = (calls.get("buckets") or {}).get("all") or {}
    reads = {k: rd.get(k, 0) for k in ("reads", "locate_then_read", "reread_same_lines",
                                       "locate_then_read_ctx", "reread_same_lines_ctx",
                                       "read_after_compaction", "read_after_subagent", "read_rule_doc")}
    out = {
        "schema": 1,
        "date": day.isoformat(),
        "window": {"start": s, "end": e},
        "generated_at": dt.datetime.now().astimezone().isoformat(timespec="seconds"),
        "errors": errors,
        "peers": burn.get("peers"),   # burn's tables cover these; claude-recall's (totals, by_tool) this machine only
        "fleet_cost": fc,
        "totals": {**tu, "input": t.get("input_tokens"), "cache_write": t.get("cache_creation_input_tokens"),
                   "cache_read": t.get("cache_read_input_tokens"), "tool_calls": t.get("calls"),
                   "cost_usd": fc["total"]["usd"] if fc else None,
                   "sessions": fc["total"]["sessions"] if fc else None} if t else None,
        "context_per_response": ctx // turns if turns else None,
        "carried_share": round(tu["carried_tokens"] / ctx, 4) if ctx else None,
        "carried_x": t.get("carried", 0) // t["chars"] if t.get("chars") else None,
        "start_context_median": (burn.get("first_turn_context") or {}).get("median"),
        "start_context_by_origin": (burn.get("first_turn_context") or {}).get("by_origin"),
        "merged_prs": prs,
        "cost_per_merged_pr": per_pr.get("cost_usd"),
        "context_per_merged_pr": ctx // prs if prs else None,
        "responses_per_merged_pr": round(turns / prs, 1) if prs else None,
        "tool_chars_per_call": tu["tool_chars"] // t["calls"] if t.get("calls") else None,
        "reads": reads if rd else None,
        "locate_read_share": round(reads["locate_then_read"] / reads["reads"], 4) if reads["reads"] else None,
        "reread_share": round(reads["reread_same_lines"] / reads["reads"], 4) if reads["reads"] else None,
        "hot_targets": [{"path": g["key"], "sessions": g["calls"], "ctx": g["ctx"]}
                        for g in (calls.get("groups") or {}).get("hot_target") or []][:TOP_TARGETS] or None,
        "compactions": burn.get("compactions"),
        "hand_to_compact": burn.get("hand_to_compact"),
        "context_split": proj.get("context_split"),
        "cache_write_by_cause": proj.get("cache_write_by_cause"),
        "responses_per_session": proj.get("sessions"),
        "hook_turns": proj.get("hook_turns"),
        "by_project": dict(sorted(by_project.items(), key=lambda kv: -(kv[1].get("context") or 0))),
        **by_tool(tool, costs, rest),
        **by_skill(skill, costs, rest),
        "by_command": split(cmd, "head"),
        "by_tool_filetype": by_tool_filetype(ftype),
        "by_model": burn.get("by_model"),
        "by_account": burn.get("by_account"),
        "by_kind": burn.get("by_kind"),
        "long_runs": long_runs or None,
        "langfuse": got["langfuse"][0],
    }
    out["line"] = line_of(out)
    DIR.mkdir(parents=True, exist_ok=True)
    path = DIR / f"{day.isoformat()}.json"
    tmp = path.with_suffix(".json.tmp")
    tmp.write_text(json.dumps(out, indent=1) + "\n")
    tmp.replace(path)
    return path, out


def read_errors(got):
    """One line per read that failed or came back short: a job's error, burn with no dollar figure, and each
    fleet peer burn could not read, whose sessions are missing from burn's tables and count by bill only."""
    errors = [f"{name}: {err}" for name, (_, err) in got.items() if err]
    burn = got["burn"][0] or {}
    if burn.get("cost_error"):
        errors.append(f"burn: no dollar figure ({burn['cost_error']})")
    for host, why in sorted(((burn.get("peers") or {}).get("unread") or {}).items()):
        errors.append(f"burn: peer {host} unread, its sessions count by bill only ({why})")
    return errors


def usage(r):
    """A recall totals or row object in the snapshot's names; context is everything read."""
    c = r.get("input_tokens", 0) + r.get("cache_creation_input_tokens", 0) + r.get("cache_read_input_tokens", 0)
    return {"responses": r.get("turns", 0), "context": c, "output": r.get("output_tokens", 0),
            "tool_chars": r.get("chars", 0), "carried_tokens": r.get("carried", 0) // 4}


def timing(r):
    """A recall row's wall time: ms summed over its timed results, and how many were timed (a
    result whose call has no timestamp is counted in calls, not in timed)."""
    return {"ms": r.get("ms_total") or 0, "timed": r.get("timed") or 0}


def split(recall, name):
    """A recall --by command result as [{<name>, calls, chars, carried_tokens, ms, timed}]."""
    return [{name: r["key"], "calls": r["calls"], "chars": r["chars"], "carried_tokens": r["carried"] // 4,
             **timing(r)} for r in recall.get("rows") or []]


def by_tool_filetype(recall):
    """A recall --by tool,filetype result as {tool: [{filetype, calls, chars, carried_tokens, ms, timed}]},
    the largest TOP_FILETYPES of each tool; the rest of a tool is its row's Other."""
    out = {}
    for r in recall.get("rows") or []:
        tool, ftype = r["key"]
        out.setdefault(tool, []).append({"filetype": ftype, "calls": r["calls"], "chars": r["chars"],
                                         "carried_tokens": r["carried"] // 4, **timing(r)})
    return {t: sorted(rs, key=lambda x: -x["chars"])[:TOP_FILETYPES] for t, rs in sorted(out.items())}


def split_cost(costs, per, rest=0.0):
    """Each session's fleet-cost spend split over its keys by their weight in per[session]: the
    allocation per key, and the unallocated dollars: the sessions with no weight plus rest, the
    fleet dollars no session carries. by_tool and by_skill share it."""
    alloc, unallocated = {}, float(rest)
    for sess, cost in costs.items():
        weight = per.get(sess) or {}
        whole = sum(weight.values())
        if not whole:
            unallocated += cost or 0
            continue
        for name, n in weight.items():
            alloc[name] = alloc.get(name, 0.0) + (cost or 0) * n / whole
    return alloc, round(unallocated, 4)


def by_tool(recall, costs, rest=0.0):
    """by_tool from a recall --by session,tool result, and each session's fleet-cost spend in the day
    split over its tools by their share of its carried tokens: an allocation, never a metered figure.
    A session with no carried tool output in the day allocates nothing; its cost, and rest (the
    gateway and helper dollars no session carries), is by_tool_unallocated_usd, so the allocations
    and it sum to totals.cost_usd. No cost per session leaves both fields null."""
    tools, per = {}, {}
    for r in recall.get("rows") or []:
        sess, name = r["key"]
        t = tools.setdefault(name, {"tool": name, "calls": 0, "chars": 0, "carried_tokens": 0, "ms": 0, "timed": 0})
        t["calls"] += r["calls"]
        t["chars"] += r["chars"]
        for k, v in timing(r).items():
            t[k] += v
        t["carried_tokens"] += r["carried"]  # chars until the end, as tokens below
        per.setdefault(sess, {})[name] = per.get(sess, {}).get(name, 0) + r["carried"]
    unallocated = None
    for t in tools.values():
        t["allocated_cost_usd"] = None
    if costs is not None:
        alloc, unallocated = split_cost(costs, per, rest)
        for name, t in tools.items():
            t["allocated_cost_usd"] = round(alloc.get(name, 0.0), 4)
    for t in tools.values():
        t["carried_tokens"] //= 4
    rows = sorted(tools.values(), key=lambda t: -t["chars"])
    return {"by_tool": rows, "by_tool_unallocated_usd": unallocated}


# How a response's tokens weigh against each other when one session's reported cost is split over
# its skill spans: input 1, cache write 1.25, cache read 0.1, output 5, the ratios Anthropic's
# list prices share across models. A split weight only, never a price: the dollars are the
# fleet cost (agent-usage fleet-cost).
SPLIT_WEIGHT = {"input_tokens": 1, "cache_creation_input_tokens": 1.25, "cache_read_input_tokens": 0.1,
                "output_tokens": 5}


def by_skill(recall, costs, rest=0.0):
    """by_skill from a recall --by session,skill result: per skill its spans, sessions, responses,
    context and output, and each session's fleet-cost spend in the day split over its skills (the
    "(no skill)" row included) by SPLIT_WEIGHT. Like by_tool, an allocation: a session with no
    response in the day allocates nothing and its cost, with rest, is by_skill_unallocated_usd, so
    the rows and it sum to totals.cost_usd. No cost per session leaves the cost fields null."""
    skills, per = {}, {}
    for r in recall.get("rows") or []:
        sess, name = r["key"]
        u = usage(r)
        k = skills.setdefault(name, {"skill": name, "spans": 0, "sessions": 0, "responses": 0,
                                     "context": 0, "output": 0})
        k["spans"] += r.get("spans", 0)
        k["sessions"] += 1
        k["responses"] += u["responses"]
        k["context"] += u["context"]
        k["output"] += u["output"]
        per.setdefault(sess, {})[name] = sum(w * r.get(f, 0) for f, w in SPLIT_WEIGHT.items())
    unallocated = None
    for k in skills.values():
        k["allocated_cost_usd"] = None
    if costs is not None:
        alloc, unallocated = split_cost(costs, per, rest)
        for name, k in skills.items():
            k["allocated_cost_usd"] = round(alloc.get(name, 0.0), 4)
    rows = sorted(skills.values(), key=lambda k: (-(k["allocated_cost_usd"] or 0), -k["context"]))
    return {"by_skill": rows, "by_skill_unallocated_usd": unallocated}


def human(n):
    if n is None:
        return "?"
    for div, unit in ((1e9, "B"), (1e6, "M"), (1e3, "k")):
        if n >= div:
            return f"{math.floor(n / div * 10) / 10:.1f}{unit}"  # rounded down, as day-log's tok
    return str(n)


def line_of(s):
    """The one-line row day-log and the fleet-bench scorecard print. Built here, once."""
    t = s.get("totals")
    if not t:
        return f"tokens {s['date']}: unreadable ({'; '.join(s.get('errors') or []) or 'no totals'})"
    pr = s.get("cost_per_merged_pr")
    lr = s.get("long_runs") or {}
    parts = [f"tokens {s['date']}: {human(t['context'])} context over {t['responses']:,} responses",
             f"{human(s['context_per_response'])}/response",
             f"carried {100 * (s['carried_share'] or 0):.0f}% ({s['carried_x'] or '?'}x its size)",
             f"start median {human(s['start_context_median'])}",
             f"${pr:,.2f}/merged PR ({s['merged_prs']})" if pr is not None else f"{s.get('merged_prs') or 0} merged PRs",
             f"{lr.get('long', 0)} long runs without compaction"]
    if s.get("errors"):
        parts.append(f"{len(s['errors'])} source errors")
    return ", ".join(parts)


def num(v):
    return f"{v:,.0f}" if abs(v) >= 100 else f"{v:.3g}"


def snapshots():
    return sorted(p for p in DIR.glob("????-??-??.json"))


def langfuse_check(files, newest):
    """check --langfuse: the snapshots of two consecutive days both carry an explicit null, the reader's failure."""
    prev = load_json(files[-2]) if len(files) > 1 else None
    nights = prev and dt.date.fromisoformat(newest["date"]) - dt.date.fromisoformat(prev["date"]) == dt.timedelta(days=1)
    # a missing key is a snapshot from before the reader, not a failed read
    if not nights or not all("langfuse" in x and x["langfuse"] is None for x in (newest, prev)):
        print(f"{newest['date']}: langfuse read ok, or not null two nights running")
        return 0
    why = sorted({e[len("langfuse: "):] for x in (newest, prev) for e in x.get("errors") or [] if e.startswith("langfuse: ")})
    print(f"langfuse unread on {prev['date']} and {newest['date']}: {'; '.join(why) or 'no reason recorded'}")
    return 1


def gateway_verdict(label, gw):
    by_error, probes = gw.get("by_error") or {}, gw.get("probe_by_error") or {}
    callers = {c: by_error.get(c, 0) - probes.get(c, 0) for c in GATEWAY_TRIP}
    hit = {c: n for c, n in callers.items() if n >= GATEWAY_MIN}
    probed = ", ".join(f"{c} x{probes[c]}" for c in GATEWAY_TRIP if probes.get(c))
    probed = f"; from llm-probe, not counted: {probed}" if probed else ""
    if not hit:
        print(f"{label}: no {'/'.join(GATEWAY_TRIP)} in the gateway errors ({gw.get('errors', '?')} errors in {gw.get('calls', '?')} calls{probed})")
        return 0
    others = gw.get("errors", 0) - sum(hit.values())
    print(f"{label}: gateway " + ", ".join(f"{c} x{n}" for c, n in hit.items()) + f" ({others} other errors, not listed{probed})")
    return 1


def gateway_errors_check(_files, newest):
    raw = (ENV.get("SENTINEL_SINCE") or "0").strip()
    since = int(raw) if raw.isdigit() else 0   # watch-companion-loop passes an epoch or 0
    if since > day_window(dt.date.fromisoformat(newest["date"]))[0].timestamp():
        # A fix landed after this snapshot's day began, so its errors may predate the fix:
        # count only the gateway calls since the fix, read live from Langfuse.
        start = dt.datetime.fromtimestamp(since).astimezone()
        until = dt.datetime.now().astimezone()
        label = f"since the fix at {start:%Y-%m-%d %H:%M}"
        if until <= start:
            print(f"{label}: no window yet")
            return 0
        out, why = run_json(LANGFUSE + ["--since", start.isoformat(timespec="seconds"),
                                        "--until", until.isoformat(timespec="seconds")], timeout=600)
        gw = out.get("gateway") if isinstance(out, dict) else None
        if not gw:
            print(f"{label}: no gateway figures ({why or 'langfuse returned none'})")
            return 2
        if gw.get("truncated"):
            print(f"{label}: the gateway error classes are truncated, so a BadRequestError could be missing")
            return 2
        return gateway_verdict(label, gw)
    gw = (newest.get("langfuse") or {}).get("gateway")
    if not gw:
        print(f"{newest['date']}: no gateway figures in the snapshot (langfuse unread; the langfuse check names why)")
        return 0
    return gateway_verdict(newest["date"], gw)


def check(drift=False, langfuse=False, gateway_errors=False):
    files = snapshots()
    if not files:
        print(f"no token-usage snapshot in {DIR} (agent-usage tokens snapshot)")
        return 2
    newest = load_json(files[-1])
    if newest is None:
        print(f"{files[-1]} is unreadable")
        return 2
    age = (today() - dt.date.fromisoformat(newest["date"])).days
    if age > STALE_DAYS:
        print(f"newest token-usage snapshot is {newest['date']}, {age} days old: the token-usage step of the nightly-measure runner stopped")
        return 2
    checks = [(drift_check, drift), (langfuse_check, langfuse), (gateway_errors_check, gateway_errors)]
    picked = [f for f, on in checks if on] or [f for f, _ in checks]
    if len(picked) == 1:
        return picked[0](files, newest)
    worst, failed = 0, []
    for f in picked:
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            rc = f(files, newest)
        print(buf.getvalue(), end="")
        worst = max(worst, rc)
        if rc:
            failed.append(f"{buf.getvalue().strip()} (exit {rc})")
    if failed:
        # the watch's page detail: watch-companion-loop reads a reason: line, so every failing check is named
        print("reason: " + "; ".join(failed))
    return worst


def start_by_origin(snap):
    """origin -> first-turn context median, for each origin with at least ORIGIN_MIN sessions that day."""
    return {o: v["median"] for o, v in (snap.get("start_context_by_origin") or {}).items()
            if (v.get("sessions") or 0) >= ORIGIN_MIN and v.get("median") is not None}


def drift_check(files, newest):
    """check --drift: the newest day's watched ratios against the median of the days before."""
    base = [x for x in (load_json(p) for p in files[-1 - BASELINE_DAYS:-1]) if x]
    drift, suspect, said = [], [], []
    series = [(label, worse, newest.get(key), [x[key] for x in base if x.get(key) is not None])
              for key, label, worse in WATCHED]
    origins, base_origins = start_by_origin(newest), [start_by_origin(x) for x in base]
    series += [(f"start-context median ({o})", 1, now, [b[o] for b in base_origins if o in b])
               for o, now in sorted(origins.items())]
    for label, worse, now, vals in series:
        if now is None or len(vals) < MIN_BASELINE:
            said.append(f"{label} {now if now is not None else '?'} (baseline {len(vals)} days)")
            continue
        med = statistics.median(vals)
        pct = 100 * (now - med) / med if med else 0.0
        txt = f"{label} {num(now)} vs 7-day median {num(med)} ({pct:+.0f}%)"
        said.append(txt)
        if pct * worse > DRIFT_PCT:
            drift.append(txt)
        elif -pct * worse > SUSPECT_PCT:
            suspect.append(txt)
    if not origins:
        said.append(f"start-context median: no origin with {ORIGIN_MIN} sessions")
    out = ([f"worse past {DRIFT_PCT:.0f}%: " + "; ".join(drift)] if drift else []) \
        + ([f"better past {SUSPECT_PCT:.0f}%, measurement suspect: " + "; ".join(suspect)] if suspect else [])
    if out:
        print(f"{newest['date']}: " + "; ".join(out))
        return 1
    print(f"{newest['date']}: " + "; ".join(said))
    return 0


def main():
    ap = argparse.ArgumentParser(prog="agent-usage tokens", description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="verb", required=True)
    sp = sub.add_parser("snapshot")
    sp.add_argument("--date", type=dt.date.fromisoformat)
    lp = sub.add_parser("line")
    lp.add_argument("--date", type=dt.date.fromisoformat)
    jp = sub.add_parser("json")
    jp.add_argument("--date", type=dt.date.fromisoformat, required=True)
    cp = sub.add_parser("check")
    cp.add_argument("--drift", action="store_true", help="a watched ratio past its band against the days before")
    cp.add_argument("--langfuse", action="store_true", help="the Langfuse reader failed two nights running")
    cp.add_argument("--gateway-errors", action="store_true", help="a bad-request class in the gateway errors")
    a = ap.parse_args()
    if a.verb == "snapshot":
        day = a.date or today() - dt.timedelta(days=1)
        if day >= today():
            ap.error(f"{day} is not over yet; a snapshot is of a finished day")
        path, out = snapshot(day)
        print(path)
        print(out["line"])
        return 1 if out["totals"] is None else 0
    if a.verb == "json":
        s = load_json(DIR / f"{a.date}.json")
        if not s:
            print(f"agent-usage tokens: no snapshot for {a.date} in {DIR}", file=sys.stderr)
            return 1
        print(json.dumps(s))
        return 0
    if a.verb == "line":
        p = DIR / f"{a.date}.json" if a.date else (snapshots() or [None])[-1]
        s = load_json(p) if p else None
        if not (s and s.get("line")):
            print(f"agent-usage tokens: no snapshot{' for ' + str(a.date) if a.date else ''} in {DIR}", file=sys.stderr)
            return 1
        print(s["line"])
        return 0
    return check(a.drift, a.langfuse, a.gateway_errors)


if __name__ == "__main__":
    sys.exit(main())
