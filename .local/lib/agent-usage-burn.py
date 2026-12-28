#!/usr/bin/env python3
"""agent-usage fleet-cost pricing, retained until P16. Native burn owns transcript collection."""
import argparse
import datetime as dt
import glob
import json
import os
import re
import subprocess
import sys
from collections import Counter, defaultdict
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.realpath(__file__)))
from agent_store import store_dir  # noqa: E402

ITEM_LEAD = 600
TOKEN_TYPES = ("input", "output", "cache_read", "cache_write")
def ts(s):
    try:
        return dt.datetime.fromisoformat(s.replace("Z", "+00:00")).timestamp()
    except (AttributeError, ValueError):
        return None


def registry(start, end, root):
    by_acct, by_proj, n, cost, last = defaultdict(lambda: Counter()), defaultdict(lambda: Counter()), 0, 0.0, {}
    for f in glob.glob(os.path.join(root, "*", "sessions.jsonl")):
        rows = {}
        for line in open(f, errors="ignore"):
            try:
                r = json.loads(line)
            except ValueError:
                continue
            if r.get("session_id"):
                rows[r["session_id"]] = r
        last.update(rows)
        for r in rows.values():
            up = r.get("updated") or 0
            if not isinstance(up, (int, float)) or not start <= up < end:
                continue
            tx = r.get("transcript") or ""
            m = re.search(r"/\.(claude[^/]*)/projects/", tx)
            acct = m.group(1) if m else "?"
            c = r.get("cost_usd") or 0.0
            tok = (r.get("tokens") or {})
            for b, k in ((by_acct, acct), (by_proj, r.get("project") or "?")):
                b[k]["sessions"] += 1
                b[k]["cost_usd"] += c
                b[k]["cache_read"] += tok.get("cacheRead", 0) or 0
                b[k]["output"] += tok.get("output", 0) or 0
            n += 1
            cost += c
    return n, cost, by_acct, by_proj, last


def queue_items(root):
    items = []
    for f in sorted(glob.glob(os.path.join(root, "**", "*.md"), recursive=True)):  # sorted: a stable ref per PR (merged_prs)
        try:
            head = open(f, errors="ignore").read().partition("\n---\n")[0]
        except OSError:
            continue
        fm = dict(m.groups() for m in re.finditer(r"^([a-z_]+): ?(.*)$", head, re.M))
        if not fm.get("slug"):
            continue
        items.append({"slug": fm["slug"], "mode": fm.get("mode"), "origin": fm.get("origin"), "project": fm.get("project"),
                      "sessions": fm.get("sessions", "").split(), "tmux": fm.get("session", "").split(":")[-1],
                      "started": ts(fm.get("started", "")), "finished": ts(fm.get("finished", "")),
                      "size": fm.get("size") or None,  # start's size= stamp (item_size)
                      "landed_by": fm.get("landed_by", "").split()})  # agent-land's <session>=<repo#N> pairs
    return items


def shepherd_passes(root):
    """Every fleet-shepherd pass's session id: passes.tsv (<start>\t<id>\t...) once scored,
    .pass (<id>\t...) while it runs."""
    ids = set()
    for name, col in (("passes.tsv", 1), (".pass", 0)):
        try:
            for line in open(os.path.join(root, name), errors="ignore"):
                f = line.rstrip("\n").split("\t")
                if len(f) > col and f[col]:
                    ids.add(f[col])
        except OSError:
            pass
    return ids


def origin_of(sid, meta, by_sid, by_tmux, passes=frozenset()):
    """(origin, item) for a session: a shepherd pass, a queue item names it, else its kind decides."""
    if sid in passes:
        return "shepherd", None
    kind, cwd, first_t = meta.get(sid, ("?", "", None))
    it = by_sid.get(sid)
    if it is None and cwd and first_t:
        for c in by_tmux.get(os.path.basename(cwd.rstrip("/")), ()):
            if c["started"] and c["started"] - ITEM_LEAD <= first_t <= (c["finished"] or float("inf")):
                it = c
                break
    if it is not None:
        return ("plan" if it["mode"] == "plan" else it["origin"] or "queue"), it
    return ("runner" if kind == "headless" else "interactive"), None


PROM_TOKEN_TYPES = {"input": "input", "output": "output", "cacheRead": "cache_read", "cacheCreation": "cache_write"}
PROM_COST = "claude_code_cost_usage_USD_total"
PROM_TOKENS = "claude_code_token_usage_tokens_total"
FIT_HOURS = 24            # the priced sessions the rates come from
FIT_MIN_SESSIONS = 6      # half are held out to score the fit
FIT_MIN_MTOK = 5.0
FIT_MAX_ERROR_PCT = 5.0   # a fit that misses its held-out sessions by more prices nothing
GATEWAY_PROVIDERS = ("litellm", "go", "gateway")  # opencode providers that reach the gateway
HELPER_MIN_BILLED = 5.0   # an origin billed less than this says nothing about its helper share
BASELINE_LOOKBACK = 35 * 86400   # an outcomes file older than the window this much holds no row a session booked from
PROM_LOOKBACK = "7d"      # how far back a session's pre-window total is looked for
CARRY_SNAPSHOTS = 14      # newest token snapshots read for carried rates; each one keeps the rows it carried


class PromError(Exception):
    pass


_PROM_FROM = []   # Prometheus's oldest sample, read once a run


def _query(store, query, at):
    """One instant query through prom.sh, the one owner of both endpoints and their env."""
    lib = os.environ.get("PROM_LIB") or os.path.join(os.path.dirname(os.path.realpath(__file__)), "prom.sh")
    # a guard on a hung store, not a tuning; measured: 0.7s max over two 7d-window VictoriaMetrics reads (2026-12-15)
    env = {**os.environ, "PROM_TIMEOUT": "40"}
    r = subprocess.run(["bash", "-c", '. "$0"; ' + store + ' "$1" "$2"', lib, query, str(int(at))],
                       capture_output=True, text=True, env=env)
    try:
        if r.returncode:
            raise ValueError
        return json.loads(r.stdout)["data"]["result"]
    except (ValueError, KeyError) as e:
        name = "Prometheus" if store == "prom_q" else "VictoriaMetrics"
        raise PromError(f"{name} did not answer: {query[:60]}") from e


def prom(query, at, since=None):
    """One instant query at `at`. A window query names its start in `since`: one starting inside Prometheus's
    history (about a week) reads Prometheus, which every fleet host reaches; an older one reads VictoriaMetrics
    (two years), which a host reaches through CC_VM_URL. Either store down is a PromError, never the other."""
    if since is not None:
        if not _PROM_FROM:
            r = _query("prom_q", "min(prometheus_tsdb_lowest_timestamp_seconds)", dt.datetime.now().timestamp())
            try:
                _PROM_FROM.append(float(r[0]["value"][1]))
            except (IndexError, KeyError, TypeError, ValueError) as e:
                raise PromError("Prometheus did not answer: its history start") from e
        if since < _PROM_FROM[0]:
            return _query("vm_q", query, at)
    return _query("prom_q", query, at)


def clean_model(m):
    return re.sub(r"\[.*\]$", "", m or "?")


def solve(rows):
    """Least squares over (x, y) with no negative rate: drop the most negative column and re-solve."""
    active = [i for i in range(len(TOKEN_TYPES)) if any(x[i] for x, _ in rows)]
    while active:
        m = [[sum(x[i] * x[j] for x, _ in rows) for j in active] + [sum(x[i] * y for x, y in rows)] for i in active]
        n = len(active)
        for c in range(n):
            piv = max(range(c, n), key=lambda r: abs(m[r][c]))
            if abs(m[piv][c]) < 1e-9:
                return None
            m[c], m[piv] = m[piv], m[c]
            for r in range(n):
                if r != c:
                    f = m[r][c] / m[c][c]
                    m[r] = [a - f * b for a, b in zip(m[r], m[c])]
        sol = [m[i][n] / m[i][i] for i in range(n)]
        if min(sol) >= 0:
            rates = [0.0] * len(TOKEN_TYPES)
            for i, v in zip(active, sol):
                rates[i] = v
            return rates
        active.pop(sol.index(min(sol)))
    return None


def price(rates, x):
    return sum(r * v for r, v in zip(rates, x))


CARRY_UNFIT = "too few priced tokens"   # the one unfit reason a carried rate may fill in for


def fit_rates(samples):
    """{model: [(session, [Mtok by type], usd)]} -> ({model: rate row}, {model: why it has none})."""
    rates, unfit = {}, {}
    for model, rows in samples.items():
        rows = sorted(rows)
        pairs = [(x, y) for _, x, y in rows]
        if len(pairs) < FIT_MIN_SESSIONS or sum(map(sum, (x for x, _ in pairs))) < FIT_MIN_MTOK:
            unfit[model] = CARRY_UNFIT
            continue
        train, held = pairs[::2], pairs[1::2]
        trial = solve(train)
        spent = sum(y for _, y in held)
        err = abs(sum(price(trial, x) for x, _ in held) - spent) / spent * 100 if trial and spent > 0 else None
        final = solve(pairs) if err is not None and err <= FIT_MAX_ERROR_PCT else None
        if final is None:
            unfit[model] = "the fit missed its held-out sessions"
            continue
        missing = [t for t, v in zip(TOKEN_TYPES, final) if v <= 0]
        if missing:   # no rate for a type is unknown, and would price that type at $0
            unfit[model] = f"no billed {missing[0]} tokens to fit"
            continue
        rates[model] = {**{t: round(v, 4) for t, v in zip(TOKEN_TYPES, final)},
                        "sessions": len(pairs), "fit_error_pct": round(err, 2)}
    return rates, unfit


def carried_rates(tokens_dir):
    """{model: rate row plus `from`, the day it was fitted} from the newest token snapshot that fitted each model.
    A per-token price belongs to the model, not the day, so a window with too few billed sessions to fit
    is priced at the last fitted rate instead of not at all."""
    out = {}
    for f in sorted(glob.glob(os.path.join(tokens_dir, "????-??-??.json")), reverse=True)[:CARRY_SNAPSHOTS]:
        try:
            with open(f) as fh:
                rates = json.load(fh)["fleet_cost"]["rates"]
            rows = {m: r for m, r in rates.items() if isinstance(r, dict) and all(
                isinstance(r.get(t), (int, float)) for t in TOKEN_TYPES)}
        except (OSError, ValueError, KeyError, TypeError, AttributeError):
            continue
        for model, row in rows.items():   # a row carried into that snapshot keeps the day it was fitted
            out.setdefault(model, {**row, "from": row.get("from") or os.path.basename(f)[:10]})
    return out


def price_samples(at):
    """What the rates are fitted to: each billed session's cost and tokens by model."""
    w = f"{FIT_HOURS}h"
    q = "sum by (session_id, model{})(max_over_time({}[" + w + "]))"
    cost = {(r["metric"].get("session_id"), clean_model(r["metric"].get("model"))): float(r["value"][1])
            for r in prom(q.format("", PROM_COST), at, at - FIT_HOURS * 3600)}
    toks = defaultdict(lambda: [0.0] * len(TOKEN_TYPES))
    for r in prom(q.format(", type", PROM_TOKENS), at, at - FIT_HOURS * 3600):
        kind = PROM_TOKEN_TYPES.get(r["metric"].get("type"))
        if kind:
            key = (r["metric"].get("session_id"), clean_model(r["metric"].get("model")))
            toks[key][TOKEN_TYPES.index(kind)] += float(r["value"][1]) / 1e6
    out = defaultdict(list)
    for key, usd in cost.items():
        if usd > 0 and key in toks:
            out[key[1]].append((key[0], toks[key], usd))
    return out


def measured_in_window(start, end):
    """{(session, model): (usd spent inside the window, runner label)}. A counter's window maximum less its
    last value before the window: `increase` loses the first sample of a short session."""
    secs = int(end - start)
    now = prom(f"sum by (session_id, model, agentctl_runner)(max_over_time({PROM_COST}[{secs}s]))", end, start)
    before = {(r["metric"].get("session_id"), clean_model(r["metric"].get("model"))): float(r["value"][1])
              for r in prom(f"sum by (session_id, model)(max_over_time({PROM_COST}[{PROM_LOOKBACK}] offset {secs}s))", end, start)}
    out = {}
    for r in now:   # one session can carry several runner labels; what came before comes off once
        key = (r["metric"].get("session_id"), clean_model(r["metric"].get("model")))
        usd, runner = out.get(key, (0.0, None))
        out[key] = (usd + float(r["value"][1]), runner or r["metric"].get("agentctl_runner"))
    return {k: (max(0.0, usd - before.get(k, 0.0)), runner) for k, (usd, runner) in out.items()}


def runner_calls(state_dir):
    """{session: (runner, account)} from agentctl's call records."""
    out = {}
    for f in glob.glob(os.path.join(state_dir, "calls.jsonl*")):
        if f.endswith(".gz"):
            continue
        for line in open(f, errors="ignore"):
            try:
                r = json.loads(line)
            except ValueError:
                continue
            if r.get("session_id"):
                out[r["session_id"]] = (r.get("agent"), os.path.basename(r.get("account") or "").lstrip("."))
    return out


def session_row(sid, measured, estimated, origin, harness, agent, account, project, title, item, *, models, tokens,
                provider=None):
    """One by_session row: what one session cost in the window, on which models, and who it was. A non-Claude
    harness's row names its provider."""
    return {"sid": sid, "usd": measured + estimated, "measured": measured, "estimated": estimated,
            "origin": origin, "harness": harness, "agent": agent, "account": account,
            "project": project, "title": title, "item": item,
            "models": {m: round(v, 3) for m, v in sorted(models.items()) if v > 0}, "tokens": tokens,
            **({"provider": provider} if provider else {})}


def outcome_models(r, usd=None):
    """An outcomes row's dollars by model: its own split, else its whole cost on its models joined
    (`a+b`), since there is nothing to split them by. A `<synthetic>` or other `<...>` name is no model.
    `usd` books only that part of the row's cost, split in the row's proportions."""
    real = lambda m: m and not m.startswith("<")
    split = {m: v for m, v in (r.get("cost_by_model") or {}).items() if real(m) and (v or 0) > 0}
    if not split:
        names = sorted({m for m in r.get("models") or [] if real(m)})
        split = {"+".join(names): r["cost_usd"]} if names else {}
    if usd is None or not split:
        return split
    whole = sum(split.values())
    return {m: v * usd / whole for m, v in split.items()}


def other_harnesses(start, end, root):
    """Every non-Claude harness from its session outcomes, tagged by its price source. An outcomes row is
    its session's running total, so a session books what it spent in [start, end): its newest row in the
    window less its newest row before it, never the whole total again on each day it updates. Sessions that
    went through the gateway are left out: its metered line already has their dollars. A session with tokens
    and no price gets no row (never a $0 one) and is listed as unpriced instead; a session with no new spend
    gets no row either. A session's per-model split is the row's proportions scaled to the delta: approximate when
    the delta went to a model the earlier rows did not. A baseline is read from files up to BASELINE_LOOKBACK old."""
    newest, before = {}, {}
    for f in glob.glob(os.path.join(root, "*", "*.jsonl")):
        try:
            if os.path.getmtime(f) < start - BASELINE_LOOKBACK:
                continue
        except OSError:
            continue
        with open(f, errors="ignore") as fh:
            for line in fh:
                try:
                    r = json.loads(line)
                except ValueError:
                    continue
                at = r.get("updated_epoch") or 0
                if (r.get("harness") or "claude").startswith("claude") or r.get("provider") in GATEWAY_PROVIDERS or at >= end:
                    continue
                seen = newest if at >= start else before
                if at >= (seen.get(r.get("session_id")) or {}).get("updated_epoch", 0):
                    seen[r.get("session_id")] = r
    out = defaultdict(lambda: {"usd": 0.0, "sessions": 0, "priced": 0, "sources": set()})
    rows, unpriced = [], []
    for sid, r in newest.items():
        base = (before.get(sid) or {}).get("cost_usd") or 0.0
        delta = max(0.0, r["cost_usd"] - base) if r.get("cost_usd") is not None else None
        if base > 0 and not delta:   # priced before the window and no new spend (or no price now): booked already
            continue
        b = out[r["harness"]]
        b["sessions"] += 1
        if delta is not None:
            b["usd"] += delta
            b["priced"] += 1
            b["sources"].add(r.get("cost_src") or "harness")
        if sid and (delta or 0) > 0:   # priced from a table or the harness's own sum: estimated, as in total
            rows.append(session_row(sid, 0.0, delta, "runner" if r.get("runner") else "interactive",
                                    r["harness"], r.get("agent"), None, r.get("project"), r.get("title"), None,
                                    models=outcome_models(r, delta),
                                    tokens=None if r.get("tokens_total") is None
                                    else max(0, r["tokens_total"] - ((before.get(sid) or {}).get("tokens_total") or 0)),
                                    provider=r.get("provider")))
        elif sid and base <= 0 and (r.get("cost_usd") or 0) <= 0 and (r.get("tokens_total") or 0) > 0:
            unpriced.append({"sid": sid, "harness": r["harness"], "provider": r.get("provider"), "tokens": r["tokens_total"]})
    return out, rows, unpriced


def coverage(sess, tokens_all, tokens_est):
    """How much of fleet_cost is estimated, and how many billed sessions no transcript scan (here or a peer's) read."""
    billed = [s for s in sess.values() if s["measured"] > 0]
    return {"tokens": tokens_all, "tokens_estimated": tokens_est,
            "estimated_token_share": round(tokens_est / tokens_all, 4) if tokens_all else None,
            "sessions": len(sess), "sessions_estimated": len(sess) - len(billed),
            "sessions_billed": len(billed), "sessions_billed_no_transcript": sum(1 for s in billed if not s["tokens"])}


def fleet_cost(start, end, acc, reg_last, by_sid, by_tmux, passes, env, home):
    """The one estimate of what the whole fleet spent: billed sessions keep their billed cost, the rest are
    priced from their tokens, every figure says which it is."""
    rates, unfit = fit_rates(price_samples(end))
    state = env.get("XDG_STATE_HOME", f"{home}/.local/state")
    # only a model the window had too little to fit is carried; a fit tried and rejected stays unpriced
    carried = {m: r for m, r in carried_rates(env.get("TOKENS_DIR") or store_dir("token-usage")).items()
               if m not in rates and unfit.get(m, CARRY_UNFIT) == CARRY_UNFIT}
    fitted, rates = set(rates), {**rates, **carried}
    measured = measured_in_window(start, end)
    calls = runner_calls(env.get("AGENTCTL_STATE_DIR", f"{state}/agentctl"))

    def bucket():
        return {"usd": 0.0, "measured": 0.0, "estimated": 0.0, "sessions": 0, "sessions_measured": 0}
    by = {k: defaultdict(bucket) for k in ("origin", "runner", "account", "model")}
    sess = defaultdict(lambda: {"measured": 0.0, "estimated": 0.0, "priced": 0.0, "whole": True, "runner": None,
                                "models": defaultdict(float), "tokens": 0})
    # a name the direct bills also fit is direct traffic, whatever the gateway calls its own routes
    gateway_models = {r["metric"].get("model") for r in prom("sum by (model)(litellm_spend_metric_total)", end, end)} - fitted
    for (sid, model), (usd, runner) in measured.items():
        if usd > 0 and model not in gateway_models:
            sess[sid]["measured"] += usd
            sess[sid]["models"][model] += usd
            sess[sid]["runner"] = sess[sid]["runner"] or runner
            by["model"][model]["measured"] += usd
    tokens_all = tokens_est = 0
    unpriced = defaultdict(lambda: {"tokens": 0, "sessions": set()})
    gateway_sessions = set()
    for (sid, raw), t in acc["tok"].items():
        model = clean_model(raw)
        n = sum(t[k] for k in TOKEN_TYPES)
        tokens_all += n
        s = sess[sid]
        if model in gateway_models:   # metered: its dollars are the gateway line below
            gateway_sessions.add(sid)
            continue
        usd = sum(rates[model][k] * t[k] / 1e6 for k in TOKEN_TYPES) if model in rates else None
        s["priced"] += usd or 0.0
        s["whole"] = s["whole"] and usd is not None
        s["tokens"] += n
        if s["measured"] > 0:
            continue
        tokens_est += n
        if usd is None:
            unpriced[model]["tokens"] += n
            unpriced[model]["sessions"].add(sid)
        else:
            s["estimated"] += usd
            s["models"][model] += usd
            by["model"][model]["estimated"] += usd

    # Calls a transcript never records (helper Haiku, compaction) show as billed sessions costing more
    # than their transcript tokens price to. Unbilled sessions get that share as its own line, with
    # the range the origins' mix allows.
    billed, priced = defaultdict(float), defaultdict(float)
    by_session = []
    for sid, s in sess.items():
        origin, it = origin_of(sid, acc["meta"], by_sid, by_tmux, passes) if sid in acc["meta"] or sid in by_sid else (
            "runner" if s["runner"] else "interactive", None)
        name = "shepherd" if sid in passes else ((calls.get(sid) or (None, None))[0] or s["runner"] or "unattributed")
        account = re.search(r"/\.(claude[^/]*)/projects/", (reg_last.get(sid) or {}).get("transcript") or "")
        account = account.group(1) if account else ((calls.get(sid) or (None, None))[1] or "unknown")
        cuts = [("origin", origin), ("account", account)] + ([("runner", name)] if origin in ("runner", "shepherd") else [])
        for cut, key in cuts:
            b = by[cut][key]
            b["measured"] += s["measured"]
            b["estimated"] += s["estimated"]
            b["sessions"] += 1
            b["sessions_measured"] += s["measured"] > 0
        if s["measured"] + s["estimated"] > 0:   # a session that cost nothing has no row, never a $0 one
            reg = reg_last.get(sid) or {}
            cwd = acc["meta"].get(sid, ("", "", None))[1]
            agent = name if origin in ("runner", "shepherd") else ((it or {}).get("tmux") or os.path.basename(cwd.rstrip("/")) or None)
            by_session.append(session_row(sid, s["measured"], s["estimated"], origin, reg.get("harness") or "claude",
                                          agent, account, (it or {}).get("project") or reg.get("project"),
                                          reg.get("title"), (it or {}).get("slug"), models=s["models"], tokens=s["tokens"]))
        if s["measured"] > 0 and s["priced"] > 0 and s["whole"]:
            billed[origin] += s["measured"]
            priced[origin] += s["priced"]
    measured_usd = sum(s["measured"] for s in sess.values())
    estimated_usd = sum(s["estimated"] for s in sess.values())
    share = max(0.0, sum(billed.values()) / sum(priced.values()) - 1) if priced else 0.0
    top = max([billed[o] / priced[o] - 1 for o in billed if billed[o] >= HELPER_MIN_BILLED] + [0.0])

    gateway = sum(float(r["value"][1]) for r in prom(f"sum(increase(litellm_spend_metric_total[{int(end - start)}s]))", end, start))
    other, other_rows, other_unpriced = other_harnesses(start, end, env.get("OUTCOMES_ROOT") or store_dir("outcomes"))
    other = {k: {"usd": round(v["usd"], 2), "sessions": v["sessions"], "priced": v["priced"], "source": ",".join(sorted(v["sources"])) or None}
             for k, v in other.items()}
    by_session += other_rows
    priced_other = sum(v["usd"] for v in other.values())   # a price table or the harness's own sum, never a bill
    other["gateway"] = {"usd": round(gateway, 2), "sessions": len(gateway_sessions), "priced": len(gateway_sessions), "source": "metered"}
    helper_usd = estimated_usd * share
    # By project: the session rows grouped, so a project row is the sum of its sessions' rows.
    by["project"] = defaultdict(lambda: {**bucket(), "tokens": 0})
    for r in by_session:
        b = by["project"][r["project"] or "?"]
        for k in ("measured", "estimated", "tokens"):
            b[k] += r[k] or 0
        b["sessions"] += 1
        b["sessions_measured"] += r["measured"] > 0

    total_usd = measured_usd + gateway + estimated_usd + helper_usd + priced_other

    def rows(cut):
        for b in cut.values():
            b["usd"] = round(b["measured"] + b["estimated"], 2)
            b["measured"], b["estimated"] = round(b["measured"], 2), round(b["estimated"], 2)
        return dict(sorted(cut.items(), key=lambda kv: (-kv[1]["usd"], kv[0])))
    return {
        "schema": 1,
        "window": {"start": dt.datetime.fromtimestamp(start).astimezone().isoformat(timespec="seconds"),
                   "end": dt.datetime.fromtimestamp(end).astimezone().isoformat(timespec="seconds")},
        "as_of": dt.datetime.now().astimezone().isoformat(timespec="seconds"),
        "as_of_epoch": int(dt.datetime.now().timestamp()),
        "rates": rates,
        "rates_from": {m: r["from"] for m, r in carried.items() if by["model"][m]["estimated"] > 0},
        "unpriced": {m: {"tokens": v["tokens"], "sessions": len(v["sessions"]), "why": unfit.get(m, "no billed sessions")}
                     for m, v in unpriced.items()},
        "coverage": coverage(sess, tokens_all, tokens_est),
        "total": {"usd": round(total_usd, 2),
                  "measured": round(measured_usd + gateway, 2), "claude_measured": round(measured_usd, 2),
                  "estimated": round(estimated_usd + helper_usd + priced_other, 2),
                  "helper_usd": round(helper_usd, 2), "helper_range": [0, round(estimated_usd * top, 2)],
                  # Who bills it: API cash is the gateway's metered line, the only dollars a meter bills
                  # (whose allowance pays it is the budget ledger's paid_by). Subscription burn is the rest,
                  # the list-price value of work on the Claude logins and the flat-plan harnesses.
                  "cash": round(gateway, 2), "burn": round(round(total_usd, 2) - round(gateway, 2), 2),
                  # The session rows' count and tokens, and the dollars no row carries (the gateway's metered
                  # line, the helper estimate, a harness line with no session id).
                  "sessions": len(by_session), "tokens": sum(r["tokens"] or 0 for r in by_session),
                  "unattributed": round(total_usd - sum(r["usd"] for r in by_session), 2)},
        "by_origin": rows(by["origin"]), "by_runner": rows(by["runner"]),
        "by_account": rows(by["account"]), "by_model": rows(by["model"]), "by_project": rows(by["project"]),
        "other_harness": other,
        # Every session the window priced, dearest first, to the tenth of a cent so short calls keep a row.
        # Their sum is the total less the gateway's metered line and the helper estimate, which no session
        # can be charged with.
        "by_session": [{**r, **{k: round(r[k], 3) for k in ("usd", "measured", "estimated")}}
                       for r in sorted(by_session, key=lambda r: (-r["usd"], r["sid"]))],
        # Non-Claude sessions with tokens and no price: spend unknown, never $0. Lazer direct counts them.
        "unpriced_sessions": sorted(other_unpriced, key=lambda r: r["sid"]),
    }


def print_fleet_cost(d):
    t, c = d["total"], d["coverage"]
    print(f"fleet cost {d['window']['start']} to {d['window']['end']}: about ${t['usd']:,.0f} "
          f"(API cash ${t['cash']:,.0f}, subscription burn ${t['burn']:,.0f}; ${t['measured']:,.0f} measured, ${t['estimated']:,.0f} estimated)")
    if c["estimated_token_share"] is not None:
        print(f"{c['estimated_token_share']:.0%} of tokens estimated: {c['sessions_estimated']} of {c['sessions']} sessions have no cost telemetry")
    print(f"{c['sessions_billed_no_transcript']} of {c['sessions_billed']} billed sessions have no transcript here or on a peer read")
    peers = d["peers"]
    unread = "; ".join(f"{h}: {why}" for h, why in sorted(peers["unread"].items()))
    print(f"peers read: {', '.join(peers['read']) or 'none'}"
          + (f"  (unread, their sessions count by bill only: {unread})" if unread else ""))
    for k, v in d["by_origin"].items():
        print(f"  {k:<14} ${v['usd']:>9,.2f}  {v['sessions']:>4} sessions, ${v['measured']:,.2f} measured")
    for k, v in d["other_harness"].items():
        print(f"  {k:<14} ${v['usd']:>9,.2f}  {v['source'] or 'unpriced'}")
    print(f"  {'helper calls':<14} ${t['helper_usd']:>9,.2f}  estimated, range $0 to ${t['helper_range'][1]:,.2f}")
    for m, day in d.get("rates_from", {}).items():
        print(f"  {m} priced at the rate fitted on {day} (none fitted in this window)")
    for m, u in d["unpriced"].items():
        print(f"  unpriced {m}: {u['tokens']:,} tokens in {u['sessions']} sessions ({u['why']})")


def queue_index(items):
    """The queue's items by session id and by tmux session name -> (by_sid, by_tmux)."""
    by_sid, by_tmux = {}, defaultdict(list)
    for it in items:
        for x in it["sessions"]:
            by_sid[x] = it
        if it["tmux"]:
            by_tmux[it["tmux"]].append(it)
    return by_sid, by_tmux


def main():
    ap = argparse.ArgumentParser(prog="agent-usage fleet-cost")
    ap.add_argument("--days", type=float, default=1)
    ap.add_argument("--since")
    ap.add_argument("--before")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--fleet-cost", action="store_true")
    ap.add_argument("--scan-stdin", action="store_true", help=argparse.SUPPRESS)
    a = ap.parse_args()
    end = ts(a.before) if a.before else dt.datetime.now().timestamp()
    if end is None:
        ap.error("bad --before")
    start = end - a.days * 86400
    if a.since:
        relative = re.fullmatch(r"(\d+)([mhd])", a.since)
        start = (dt.datetime.now().timestamp() - int(relative[1]) * {"m": 60, "h": 3600, "d": 86400}[relative[2]]
                 if relative else ts(a.since))
        if start is None or start >= end:
            ap.error("bad --since")
    if a.scan_stdin:
        shard = json.load(sys.stdin)
    else:
        entry = Path(__file__).resolve().parent.parent / "bin" / "agent-usage"
        iso = lambda t: dt.datetime.fromtimestamp(t, dt.timezone.utc).isoformat()
        result = subprocess.run([str(entry), "burn", "--scan-json", "--since", iso(start), "--before", iso(end)],
                                capture_output=True, text=True)
        if result.returncode:
            sys.exit(result.stderr.strip() or "native burn scan failed")
        shard = json.loads(result.stdout)
    if shard.get("schema") != 2:
        sys.exit("unsupported burn shard schema")
    acc = {"tok": {(sid, model): tokens for sid, model, tokens in shard["tok"]}, "meta": shard["meta"]}
    env, home = os.environ, os.path.expanduser("~")
    items = queue_items(env.get("AGENT_QUEUE_DIR") or store_dir("queue"))
    by_sid, by_tmux = queue_index(items)
    passes = shepherd_passes(env.get("FLEET_SHEPHERD_DIR") or store_dir("shepherd"))
    reg_last = registry(start, end, env.get("SESS_ROOT") or store_dir("sessions"))[-1]
    try:
        result = fleet_cost(start, end, acc, reg_last, by_sid, by_tmux, passes, env, home)
    except PromError as e:
        sys.exit(str(e))
    if not a.scan_stdin:
        result["peers"] = shard["peers"]
    if a.json:
        print(json.dumps(result, default=float))
    else:
        print_fleet_cost(result)


if __name__ == "__main__":
    main()
