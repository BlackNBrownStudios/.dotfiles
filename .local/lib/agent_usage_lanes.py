#!/usr/bin/env python3
"""The cost breakdown of agent-usage burn, so a dearer day names its cause: what a reply cost, how much tool
output a call returned and why cache was written, by model, Claude Code version and thread (`lanes`); what a
landed task cost, by model and size (`landed_tasks`); and what each kind of work cost (`work`). The lanes are
read from the transcripts burn scans, a fleet peer's included, so all of it covers one set of machines."""
import os
import statistics
import sys
from collections import Counter, defaultdict

sys.path.insert(0, os.path.normpath(os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", "src", "claude-recall")))
from claude_recall.base import result_text  # noqa: E402
from claude_recall.tool_output import CW_CAUSES, cache_write_cause, ts_epoch  # noqa: E402

TOKENS = {"input": "input_tokens", "output": "output_tokens",
          "cache_write": "cache_creation_input_tokens", "cache_read": "cache_read_input_tokens"}


class LaneScan:
    """One transcript's replies and tool results, added to lanes["<model> <version> <main|subagent>"]. It reads
    every record, since a reply's cache-write cause depends on the reply before it, and counts those in the window."""

    def __init__(self, path, start, end, lanes):
        self.kind = "subagent" if "/subagents/" in path else "main"
        self.start, self.end, self.lanes = start, end, lanes
        self.seen, self.lane_of_call = set(), {}
        self.replies = self.prev_ctx = 0
        self.prev_t, self.ttl, self.compacted = 0.0, 300, False

    def see(self, d):
        """Count one record, and hand it back."""
        if d.get("type") == "system" and "compact" in str(d.get("subtype", "")):
            self.compacted = True
        elif d.get("type") in ("user", "assistant"):
            self.turn(d)
        return d

    def turn(self, d):
        msg = d.get("message") or {}
        blocks = msg.get("content") if isinstance(msg.get("content"), list) else []
        now = ts_epoch(str(d.get("timestamp") or ""))
        in_win = self.start <= now < self.end
        if d.get("type") == "user":
            for b in blocks:
                lane = self.lane_of_call.get(b.get("tool_use_id")) if isinstance(b, dict) and b.get("type") == "tool_result" else None
                if lane and in_win:
                    self.lanes[lane]["tool_results"] += 1
                    self.lanes[lane]["tool_chars"] += len(result_text(b))
            return
        model = (msg.get("model") or "?").split("[")[0]
        if d.get("type") != "assistant" or model == "<synthetic>":
            return
        lane = f"{model} {d.get('version') or '?'} {self.kind}"
        for b in blocks:   # a reply's calls can sit on lines after the one carrying its usage
            if isinstance(b, dict) and b.get("type") == "tool_use":
                self.lane_of_call[b.get("id")] = lane
        mid, u = msg.get("id") or d.get("requestId"), msg.get("usage") or {}
        if not mid or mid in self.seen:
            return
        self.seen.add(mid)
        if not u:
            return
        n = {k: int(u.get(f) or 0) for k, f in TOKENS.items()}
        self.replies += 1
        cause = cache_write_cause(self.replies, self.kind, self.compacted, n["cache_read"], self.prev_ctx,
                                  now - self.prev_t if self.prev_t else 0, self.ttl)
        if n["cache_write"]:
            self.ttl = 3600 if (u.get("cache_creation") or {}).get("ephemeral_1h_input_tokens") else 300
        self.prev_ctx = n["input"] + n["cache_write"] + n["cache_read"]
        self.prev_t, self.compacted = now or self.prev_t, False
        if in_win:
            self.lanes[lane].update({**n, "replies": 1, f"cw_replies:{cause}": 1, f"cw_tokens:{cause}": n["cache_write"]})


def lane_rows(lanes, rates):
    """The lanes as rows, dearest first. A reply is priced from its tokens at the window's fitted rates whether
    or not its session was billed, so two days compare on what the replies did and not on billing coverage;
    a model with no rate has usd None, never $0."""
    rows = []
    for lane, c in lanes.items():
        model, version, thread = lane.rsplit(" ", 2)
        rate = rates.get(model)
        usd = sum(rate[k] * c[k] for k in TOKENS) / 1e6 if rate else None
        rows.append({
            "model": model, "version": version, "thread": thread, "replies": c["replies"],
            **{k: c[k] for k in TOKENS},
            "usd": round(usd, 2) if rate else None,
            "usd_per_reply": round(usd / c["replies"], 4) if rate and c["replies"] else None,
            "tool_results": c["tool_results"], "tool_chars": c["tool_chars"],
            "tool_chars_per_call": round(c["tool_chars"] / c["tool_results"]) if c["tool_results"] else None,
            "cache_write_by_cause": {
                k: {"replies": c[f"cw_replies:{k}"], "tokens": c[f"cw_tokens:{k}"],
                    "usd": round(rate["cache_write"] * c[f"cw_tokens:{k}"] / 1e6, 2) if rate else None}
                for k in CW_CAUSES if c[f"cw_replies:{k}"]}})
    return sorted(rows, key=lambda r: (-(r["usd"] or 0), -r["replies"], r["model"], r["version"], r["thread"]))


def landed_tasks(items, reg_last, start, end):
    """What a landed task cost by the model that did most of it and its size. A task is a queue item finished in
    the window with outcome landed; its cost is the whole bill of every session it names, spent before the window
    too, a session several items name split between them. A task with an unbilled session is counted in
    `unpriced`, never costed short."""
    sharers = Counter(s for it in items for s in set(it["sessions"]))
    groups = defaultdict(lambda: {"usd": [], "unpriced": 0})
    for it in items:
        if it["outcome"] != "landed" or not it["sessions"] or not start <= (it["finished"] or 0) < end:
            continue
        usd, models = 0.0, Counter()
        for sid in set(it["sessions"]):
            r = reg_last.get(sid) or {}
            c = r.get("cost_usd")
            usd = None if usd is None or not c else usd + c / sharers[sid]
            by_model = r.get("cost_by_model") or dict.fromkeys(r.get("models") or [], 0)
            for m, v in by_model.items():
                models[m.split("[")[0]] += (v or 0) / sharers[sid]
        model = max(sorted(models), key=models.get) if models else "?"
        g = groups[(model, it["size"] or "none")]
        if usd is None:
            g["unpriced"] += 1
        else:
            g["usd"].append(usd)
    return sorted(({"model": m, "size": size, "tasks": len(g["usd"]), "unpriced": g["unpriced"],
                    "usd": round(sum(g["usd"]), 2),
                    "median_usd": round(statistics.median(g["usd"]), 2) if g["usd"] else None,
                    "mean_usd": round(statistics.mean(g["usd"]), 2) if g["usd"] else None}
                   for (m, size), g in groups.items()), key=lambda r: (-r["usd"], r["model"], r["size"]))


def work_rows(by_session, items):
    """What each kind of work cost: the fleet cost's session rows by project and their queue item's type, or by
    origin for a session with no item. The rows add up to the session rows' sum."""
    types = {it["slug"]: it["type"] or "untyped" for it in items}
    rows = defaultdict(lambda: {"usd": 0.0, "sessions": 0, "items": set()})
    for s in by_session:
        slug = s.get("item")
        b = rows[(s.get("project") or "?", types.get(slug, "untyped") if slug else f"no item: {s.get('origin') or '?'}")]
        b["usd"] += s["usd"]
        b["sessions"] += 1
        if slug:
            b["items"].add(slug)
    return sorted(({"project": p, "work": w, "usd": round(b["usd"], 2), "sessions": b["sessions"], "items": len(b["items"])}
                   for (p, w), b in rows.items()), key=lambda r: (-r["usd"], r["project"], r["work"]))
