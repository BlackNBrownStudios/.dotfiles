#!/usr/bin/env python3
"""The parts of a recorded Claude request: what each request a transcript recorded (api-request,
api-request-shape, api-request-blob lines) loaded, in chars per part (system prompt, tool schemas,
CLAUDE.md files, listings, prompt). agent-usage-burn.py sums them over a window; run as a script on one
transcript it prints that session's first request, which `agent-usage session` shows.

usage: agent_usage_requests.py <transcript>"""
import json
import os
import re
import statistics
import sys
from collections import Counter, defaultdict


# Where each part of a recorded request's system-role text starts. Text before the first
# marker is system_other.
SYS_PARTS = [("preflight", r"SessionStart hook additional context"), ("environment", r"^# Environment\n"),
             ("deferred_list", r"^The following deferred tools are now available"),
             ("agent_listing", r"^Available agent types for the Agent tool"),
             ("mcp_instructions", r"^# MCP Server Instructions"),
             ("skill_listing", r"^The following skills are available for use with the Skill tool")]


def shape_parts(shape):
    """(parts, tools) of a request shape: the system prompt and each tool's schema, in chars."""
    parts, tools = Counter(), Counter()
    parts["system_prompt"] = sum(len(b.get("text", "")) for b in shape.get("system") or [])
    for t in shape.get("tools") or []:
        n = t.get("name", "?")
        tools[n] = len(json.dumps(t))
        parts["tools_mcp" if n.startswith("mcp__") else "tools_builtin"] += tools[n]
    return parts, tools


def blob_parts(m):
    """Chars per part of one recorded message: the system-role listings, the CLAUDE.md /
    MEMORY.md files in a user message's first block, the prompt, and the rest."""
    parts = Counter()
    content = m.get("content") or []
    for j, b in enumerate([content] if isinstance(content, str) else content):
        if isinstance(b, str):
            b = {"type": "text", "text": b}
        elif not isinstance(b, dict):
            b = {}
        txt = b.get("text", "")
        if m.get("role") == "system":
            pos = sorted((x.start(), n) for n, pat in SYS_PARTS for x in [re.search(pat, txt, re.M)] if x)
            parts["system_other"] += pos[0][0] if pos else len(txt)
            for k, (at, n) in enumerate(pos):
                parts[n] += (pos[k + 1][0] if k + 1 < len(pos) else len(txt)) - at
        elif j == 0 and "Contents of /" in txt:
            for seg in re.split(r"(?=Contents of /)", txt):
                f = re.match(r"Contents of (\S+)", seg)
                if not f:
                    parts["instructions_other"] += len(seg)
                elif f.group(1).endswith("MEMORY.md"):
                    parts["memory_md"] += len(seg)
                elif os.path.basename(os.path.dirname(f.group(1))).startswith(".claude"):
                    parts["global_claude_md"] += len(seg)
                else:
                    parts["repo_claude_md"] += len(seg)
        elif m.get("role") == "user" and b.get("type") == "text":
            parts["prompt"] += len(txt)
        else:
            parts["conversation"] += len(json.dumps(b))
    return parts


class Parts:
    """Parts of a set of recorded requests: chars per part, and each tool's schema over the
    requests that carry it (a mean over all requests would shrink a tool few sessions load)."""

    def __init__(self):
        self.n, self.ctx = 0, 0
        self.parts, self.tool_chars, self.tool_n = defaultdict(list), Counter(), Counter()

    def add(self, ctx, parts, tools):
        self.n += 1
        self.ctx += ctx
        for k, v in parts.items():
            if v:
                self.parts[k].append(v)
        self.tool_chars.update(tools)
        self.tool_n.update(tools.keys())

    def chars(self):
        return sum(sum(v) for v in self.parts.values())

    def cpt(self):
        """Chars a token over these requests, or None with none recorded."""
        return self.chars() / self.ctx if self.ctx else None

    def summary(self, cpt=None):
        """cpt: chars a token, to turn each part into a share of these requests' context."""
        total, n = self.chars(), self.n
        keys = sorted(self.parts, key=lambda k: (-sum(self.parts[k]), k))
        out = {"requests": n, "parts": {}}
        if not cpt:  # these requests' own ratio, true only when they are nearly all fixed text
            out["chars_per_token"] = round(self.cpt(), 2) if self.ctx else None
        for k in keys:
            v = self.parts[k]
            out["parts"][k] = {"median_chars": int(statistics.median(v + [0] * (n - len(v)))),
                               "mean_chars": sum(v) // n, "share": round(sum(v) / total, 3)}
            if cpt:
                out["parts"][k]["context_share"] = round(sum(v) / cpt / self.ctx, 4) if self.ctx else None
        out["tools_mean_chars"] = {k: c // self.tool_n[k] for k, c in self.tool_chars.most_common(12)}
        out["tool_requests"] = {k: self.tool_n[k] for k, _ in self.tool_chars.most_common(12)}
        return out


class Requests:
    """One transcript's recorded requests, each resolved to its parts. A request keeps only its
    own tail: its parts are its base's plus the tail's, so a long session is one pass, and only
    a request that drops messages (keep under its base's length) walks the chain back. Shapes
    and blobs are keyed by content hash, so their parts are worked out once for every file."""
    shapes, blobs = {}, {}

    def __init__(self):
        self.reqs = {}

    def blob(self, h):
        return self.blobs.get(h) or Counter()

    def hashes(self, ref):
        chain = []
        while ref:
            chain.append(self.reqs[ref])
            ref = chain[-1]["base"]
        h = []
        for r in reversed(chain):
            h = h[:r["keep"]] + r["tail"]
        return h

    def line(self, d):
        t = d.get("type")
        if t == "api-request-shape":
            h = d.get("shapeHash")
            if h and h not in self.shapes:
                self.shapes[h] = shape_parts(d.get("shape") or {})
        elif t == "api-request-blob":
            h = d.get("hash")
            if h and h not in self.blobs:
                self.blobs[h] = blob_parts(d.get("message") or {})
        elif t == "api-request" and d.get("id"):
            base, keep, tail = d.get("base"), d.get("keep") or 0, d.get("tail") or []
            if base and base not in self.reqs:
                return  # its base is in another file (a resume): its parts are unknown
            b = self.reqs.get(base) or {"n": 0, "parts": Counter()}
            if keep < b["n"]:
                parts = Counter()
                for h in self.hashes(base)[:keep]:
                    parts.update(self.blob(h))
            else:
                parts = b["parts"].copy()
            for h in tail:
                parts.update(self.blob(h))
            self.reqs[d["id"]] = {"base": base, "keep": keep, "tail": tail, "n": min(keep, b["n"]) + len(tail),
                                  "parts": parts, "shape": d.get("shapeHash")}

    def parts(self, ref):
        """(parts, tools) of request `ref`, or None when it was not recorded."""
        r = self.reqs.get(ref)
        if r is None or r["shape"] not in self.shapes:  # no hash is never a key, so it is unrecorded
            return None
        sp, tools = self.shapes[r["shape"]]
        return sp + r["parts"], tools


def first_request(path):
    """The first recorded request of one transcript: {"parts": {part: chars}, "tools": n}, or None when it
    recorded none. `agent-usage session` shows it, so a launch's loaded text (a canary context condition,
    a trim) is read back from what the session actually sent. The whole file is read first, since a
    request's shape line may come after it."""
    reqs, first = Requests(), None
    try:
        fh = open(path, errors="ignore")
    except OSError:
        return None
    with fh:
        for line in fh:
            if '"api-request' not in line:  # parse the request lines only: a transcript is mostly turns
                continue
            try:
                d = json.loads(line)
            except ValueError:
                continue
            if d.get("type") in ("api-request-shape", "api-request-blob", "api-request"):
                reqs.line(d)
                if first is None and d.get("type") == "api-request" and d.get("id") in reqs.reqs:
                    first = d["id"]  # the first one whose parts are known: a resume's first builds on the file before
    got = reqs.parts(first) if first else None
    if got is None:
        return None
    parts, tools = got
    return {"parts": dict(sorted(((k, v) for k, v in parts.items() if v), key=lambda kv: -kv[1])), "tools": len(tools)}


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: agent_usage_requests.py <transcript>")
    print(json.dumps(first_request(sys.argv[1])))
