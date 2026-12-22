#!/usr/bin/env python3
"""day-log-snapshots: the week of the day-log records, and its by-agent tally.

  week [--date D] [--write] [--json | --line]               7 finished days against the 7 before
  agents --date D                                           the by-agent tally of the 7 days ending D, JSON

day-log runs this: it owns the record, and every env var read here is set and exported there. The
sections of one day's record (work, agents, ci) are gathered by the fleet crate's day_log.

week: a sum adds the days, a ratio is taken from those sums, a p50 or p90 is the median of the
daily values (a record keeps percentiles, not samples), a gauge is its last value, and cost
and sessions are read over the whole window, because a session spans days.
A delta needs as many days with the metric in both weeks: fewer would read as a drop.
"""
import argparse
import datetime as dt
import json
import os
import re
import shlex
import statistics
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.realpath(__file__)))
from agent_store import load_json  # noqa: E402

ENV = os.environ
DIR = Path(ENV["DAYLOG_DIR"])
WEEKS = DIR / "weeks"
WINDOW = 7
CALL_TIMEOUT = 3600   # a guard, so a hung read fails its section instead of stalling the nightly


def cmd(name):
    return shlex.split(ENV[name])


def get(record, path):
    for key in path.split("."):
        record = record.get(key) if isinstance(record, dict) else None
    return record


def share(part, whole):
    return round(part / whole, 4) if whole else None


def local_epoch(date, time=dt.time()):
    return int(dt.datetime.combine(date, time).astimezone().timestamp())


def day_bounds(day):
    """(start, end) epochs of a local calendar day, YYYY-MM-DD: 23 or 25 hours when the clocks move."""
    date = dt.date.fromisoformat(day)
    return local_epoch(date), local_epoch(date + dt.timedelta(days=1))


# --- who did what ----------------------------------------------------------

AGENT_COLS = ("merged", "waiting_review", "sent_back", "failed")


def agents(a):
    """The by-agent tally of the 7 days ending a.date: merged, sent back and failed add up, and a row
    waiting for review is a gauge (the same row waits on every day), so it is the day's own."""
    out, waiting = {}, {}
    for day in day_list(a.date, 0):
        tally = get(load_json(DIR / f"{day}.json") or {}, "work.by_agent")
        if tally is None:
            continue
        if day == a.date.isoformat():
            waiting = {who: cols.get("waiting_review", 0) for who, cols in tally.items()}
        for who, cols in tally.items():
            cell = out.setdefault(who, dict.fromkeys(AGENT_COLS, 0))
            for col in ("merged", "sent_back", "failed"):
                cell[col] += cols.get(col, 0)
    for who, cell in out.items():
        cell["waiting_review"] = waiting.get(who, 0)
    print(json.dumps(out))
    return 0


def outcome_rows(start, end):
    """The sessions last active in the window, by session-outcomes' own reader (newest row of each)."""
    lib = Path(__file__).resolve().parent / "session-outcomes.sh"
    p = subprocess.run(["bash", "-c", '. "$1"; so_latest "$2"', "-", str(lib), ENV["DAYLOG_OUTCOMES_DIR"]],
                       capture_output=True, text=True, check=True, timeout=CALL_TIMEOUT)
    return [r for r in map(json.loads, p.stdout.splitlines()) if start <= (r.get("updated_epoch") or 0) < end]


# --- the week --------------------------------------------------------------

SUM = {"queue.queued": "work.queue.queued", "queue.started": "work.queue.started",
       "queue.done": "work.queue.done", "queue.failed": "work.queue.failed", "board.opened": "work.board.opened",
       "board.closed": "work.board.closed", "board.done": "work.board.done", "board.dropped": "work.board.dropped",
       "board.opened_pts": "work.board.opened_pts", "board.done_pts": "work.board.done_pts",
       "board.dropped_pts": "work.board.dropped_pts", "phases.ticked": "work.phases.ticked", "tokens.context": "agents.tokens.context",
       "merged_prs": "agents.merged_prs", "cost_usd": "agents.cost_usd", "stages.needs_min": "work.stages.stages.NEEDS.minutes",
       "stages.ask_min": "work.stages.stages.NEEDS:ask.minutes", "stages.prompt_min": "work.stages.stages.NEEDS:prompt.minutes",
       "stages.plan_approval_min": "work.stages.stages.NEEDS:plan_approval.minutes",
       "stages.stalled_min": "work.stages.stages.STALLED.minutes", "stages.ci_rerun_after_red": "work.stages.ci.rerun_after_red",
       "stages.conflicts": "work.stages.conflicts.entered", "stages.phases_unticked": "work.stages.plans.phases_unticked",
       "stages.ended_no_pr": "work.stages.ended_no_pr"}
MEDIAN = {"queue.lead_p50_min": "work.queue.lead_minutes.p50", "queue.lead_p90_min": "work.queue.lead_minutes.p90",
          "queue.wait_p50_min": "work.queue.wait_minutes.p50", "queue.wait_p90_min": "work.queue.wait_minutes.p90",
          "stages.pr_to_merge_p50_min": "work.stages.prs.open_to_merged.p50"}
LAST = {"board.open": "work.board.open_end", "board.open_pts": "work.board.open_pts", "asks.open": "agents.asks.open", "asks.age_h_max": "agents.asks.age_h_max"}
CI_SUM = {"runs": "runs", "red": "red", "main_red": "main.red", "runner_hours": "cost.hours.pool", "regated": "cost.regates.gates",
          "regated_branches": "cost.regates.branches_regated", "reruns": "cost.reruns"}
CI_MEDIAN = {"gate_wall_p50_min": "cost.gate.wall.p50", "gate_wall_p90_min": "cost.gate.wall.p90",
             "gate_wait_p50_min": "cost.queue.Tests.p50", "gate_wait_p90_min": "cost.queue.Tests.p90"}
CI_LAST = {"quarantine_open": "cost.quarantine.open"}
last = lambda values: values[-1]
TABLES = ((SUM, sum), (MEDIAN, statistics.median), (LAST, last))
CI_TABLES = ((CI_SUM, sum), (CI_MEDIAN, statistics.median), (CI_LAST, last))


def day_list(end, offset):
    return [(end - dt.timedelta(days=offset + i)).isoformat() for i in range(WINDOW - 1, -1, -1)]


def rollup(records):
    """{metric: (value, days it was read on)} over the records."""
    out = {}

    def fold(name, values, how):
        have = [v for v in values if v is not None]
        if have:
            out[name] = (round(how(have), 4), len(have))

    def fold_tables(tables, rows, prefix=""):
        for table, how in tables:
            for name, path in table.items():
                fold(prefix + name, [get(r, path) for r in rows], how)

    fold("merged", [len(r["merged"]) if "merged" in r else None for r in records], sum)
    for who in sorted({k for r in records for k in get(r, "work.by_agent") or {}}):
        for col in AGENT_COLS:
            fold(f"agent.{who}.{col}", [None if get(r, "work.by_agent") is None else get(r, "work.by_agent").get(who, {}).get(col, 0)
                                        for r in records], last if col == "waiting_review" else sum)
    fold_tables(TABLES, records)
    for repo in sorted({k for r in records for k in (get(r, "ci.repos") or {})}):
        short = repo.split("/")[-1].lstrip(".")
        rows = [(get(r, "ci.repos") or {}).get(repo) or {} for r in records]
        fold_tables(CI_TABLES, rows, f"ci.{short}.")
        # The pass rate over the week is green over runs summed, never a mean of daily rates. A day
        # gathered before hub ci pass has no green, so it is left out.
        def fold_pass(name, cells):
            cells = [c for c in cells if c and "green" in c]
            if cells:
                out[name] = (share(sum(c["green"] for c in cells), sum(c["runs"] for c in cells)), len(cells))

        fold_pass(f"ci.{short}.pass", [row.get("pass") for row in rows])
        for wf in sorted({w for row in rows for w in row.get("workflows") or {}}):
            fold_pass(f"ci.{short}.pass.{wf}", [(row.get("workflows") or {}).get(wf) for row in rows])
    return out


def window_sessions(start, end):
    """Sessions over the window from the registry: a session counts once however many days it ran."""
    try:
        out = subprocess.run(cmd("DAYLOG_USAGE_CMD") + ["rollup", "--since", str(start), "--until", str(end)],
                             capture_output=True, text=True, timeout=CALL_TIMEOUT).stdout
    except (OSError, subprocess.TimeoutExpired):
        return None
    rows = [line.split("\t") for line in out.splitlines() if line.count("\t") >= 4]
    total = [r for r in rows if r[0] == "TOTAL"] or rows
    return sum(int(r[1]) for r in total) if total else None


def side(span):
    """(records, metrics) of one week. Sessions are read over the window, never added up from the
    days, because a session spans days. Cost is the days' fleet cost summed (SUM): each day's is
    that day's spend alone, so the days add up."""
    records = [r for r in (load_json(DIR / f"{d}.json") for d in span) if r]
    out = rollup(records)
    if not records:
        return records, out
    start, end = day_bounds(span[0])[0], day_bounds(span[-1])[1]
    sessions = window_sessions(start, end)
    if sessions is not None:
        out["sessions.total"] = (sessions, WINDOW)
    prs, prs_days = out.get("merged_prs", (0, 0))
    cost, cost_days = out.get("cost_usd", (None, 0))
    if prs and prs_days == cost_days == WINDOW:  # the PRs burn counts per day, so it reads like the daily number
        out["cost_per_merged_pr"] = (round(cost / prs, 2), WINDOW)
    try:
        rows = outcome_rows(start, end)
    except (subprocess.SubprocessError, ValueError):
        rows = []
    if rows:
        out["sessions.no_pr"] = (sum(1 for r in rows if not r.get("prs")), WINDOW)
    return records, out


def compare(now, before):
    out = {}
    for name in sorted(set(now) | set(before)):
        value, days = now.get(name, (None, 0))
        prev, prev_days = before.get(name, (None, 0))
        like = days == prev_days and value is not None and prev is not None
        delta = round(value - prev, 4) if like else None
        out[name] = {"value": value, "prev": prev, "delta": delta, "days": days, "prev_days": prev_days,
                     "pct": round(100 * delta / prev, 1) if like and prev else None}
    return out


def signed(v, fmt):
    return "" if v is None else f" ({'+' if v >= 0 else '-'}{fmt(abs(v))})"


def line_of(week):
    m = week["metrics"]
    cell = lambda name: m.get(name) or {"value": None, "delta": None}
    plain = lambda v: f"{v:g}"
    usd = lambda v: f"${v:,.0f}"
    parts = [f"{cell('merged')['value'] or 0:g} merged{signed(cell('merged')['delta'], plain)}"]
    if cell("queue.done")["value"] is not None:
        parts.append(f"{cell('queue.done')['value']:g} queue items done{signed(cell('queue.done')['delta'], plain)}")
    if cell("board.opened")["value"] is not None and cell("board.done")["value"] is not None:
        v = lambda k: f"{cell(k)['value']:g}"
        parts.append(f"board +{v('board.opened')} ({v('board.opened_pts')} pts), {v('board.done')} done ({v('board.done_pts')} pts),"
                     f" {v('board.dropped')} dropped ({v('board.dropped_pts')} pts)")
    elif cell("board.opened")["value"] is not None and cell("board.closed")["value"] is not None:
        parts.append(f"board +{cell('board.opened')['value']:g}/-{cell('board.closed')['value']:g}")
    if cell("cost_usd")["value"] is not None:
        parts.append(f"{usd(cell('cost_usd')['value'])}{signed(cell('cost_usd')['delta'], usd)}")
    for name in sorted(k for k in m if re.fullmatch(r"ci\.[^.]+\.pass", k) and m[k]["value"] is not None):
        pts = lambda v: f"{100 * v:.0f} pts"
        parts.append(f"{name.split('.')[1]} pass {100 * m[name]['value']:.0f}%{signed(m[name]['delta'], pts)}")
    return f"week to {week['end']} ({week['days_present']} of {WINDOW} days): " + ", ".join(parts)


def compute(end):
    days, before = day_list(end, 0), day_list(end, WINDOW)
    (records, now), (earlier, was) = side(days), side(before)
    week = {"schema": 1, "end": end.isoformat(), "start": days[0], "prev_start": before[0], "prev_end": before[-1],
            "days_present": len(records), "prev_days_present": len(earlier),
            "generated_at": dt.datetime.now().astimezone().isoformat(timespec="seconds"), "metrics": compare(now, was)}
    week["line"] = line_of(week)
    return week


def markdown(week):
    def num(v):
        return "-" if v is None else f"{v:,.4g}" if abs(v) < 1000 else f"{v:,.0f}"

    def change(c):
        if c["delta"] is None:
            return "-"
        return f"{c['delta']:+,.4g}" + (f" ({c['pct']:+.0f}%)" if c["pct"] is not None else "")

    out = [f"# What moved, {week['start']} to {week['end']}", "", week["line"], "",
           f"Against {week['prev_start']} to {week['prev_end']} ({week['prev_days_present']} of {WINDOW} days). "
           "A change shows only when both weeks read the metric on as many days.", "",
           "| Metric | This week | Last week | Change |", "|---|---|---|---|"]
    out += [f"| {name} | {num(c['value'])} | {num(c['prev'])} | {change(c)} |" for name, c in week["metrics"].items()]
    return "\n".join(out)


def week(a):
    newest = sorted(WEEKS.glob("????-??-??.json"))
    path = WEEKS / f"{a.date}.json" if a.date else (newest[-1] if newest else None)
    data = None if a.write else load_json(path) if path else None
    if data is None:
        now = dt.date.fromtimestamp(float(ENV.get("DAYLOG_NOW") or time.time()))
        data = compute(a.date or now - dt.timedelta(days=1))
    if a.write:
        WEEKS.mkdir(parents=True, exist_ok=True)
        path = WEEKS / f"{data['end']}.json"
        tmp = path.with_suffix(".json.tmp")
        tmp.write_text(json.dumps(data, indent=1) + "\n")
        tmp.replace(path)
        print(path)
    elif a.line:
        print(data["line"])
    elif a.json:
        print(json.dumps(data, indent=1))
    else:
        print(markdown(data))
    return 0


def main():
    ap = argparse.ArgumentParser(prog="day-log-snapshots", description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="verb", required=True)
    g = sub.add_parser("agents")
    g.add_argument("--date", type=dt.date.fromisoformat, required=True)
    w = sub.add_parser("week")
    w.add_argument("--date", type=dt.date.fromisoformat)
    w.add_argument("--write", action="store_true", help="recompute and store it, for `day-log nightly`")
    w.add_argument("--json", action="store_true")
    w.add_argument("--line", action="store_true")
    a = ap.parse_args()
    return {"week": week, "agents": agents}[a.verb](a)


if __name__ == "__main__":
    sys.exit(main())
