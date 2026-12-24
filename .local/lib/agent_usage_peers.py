#!/usr/bin/env python3
"""The fleet-peer half of agent-usage burn: a transcript stays on the machine it ran on, so burn starts every
fleet peer's own scan (`agent-usage burn --transcripts-json`) while it scans here, then merges each peer's
shard into its accumulator. A peer that cannot be read is named, with why, never dropped unsaid."""
import copy
import datetime as dt
import json
import os
import re
import shlex
import subprocess
import tempfile
import time
from pathlib import Path


def peers_line(peers):
    """One line naming the fleet peers whose transcripts a figure counts, and each it could not read."""
    unread = "; ".join(f"{h}: {why}" for h, why in sorted(peers["unread"].items()))
    return (f"peers read: {', '.join(peers['read']) or 'none'}"
            + (f"  (unread, their sessions count by bill only: {unread})" if unread else ""))



SHARD_SCHEMA = 2   # 2: lanes; a peer on 1 is named unread, never merged without them
SHARD_COUNTERS = ("kind", "model", "cw_cause", "trigger", "idle_wakes", "mix", "session", "lanes")
SHARD_SUMS = ("every_unrecorded", "wait_calls", "wait_ctx", "compactions")
SHARD_MERGED = SHARD_COUNTERS + SHARD_SUMS + ("first_ctx", "every_kind", "first_parts", "every_parts",
                                              "meta", "kind_files", "tok", "h2c")


def acc_shard(acc):
    """The accumulator as JSON, what a peer's `--transcripts-json` prints and merge_acc reads back.
    time_use is this machine's config, not a count, so it stays here; h2c keeps only the main threads
    hand_to_compact can count (a session in meta), with the first typed text cut to what session_kind reads."""
    def parts(p):
        return {"n": p.n, "ctx": p.ctx, "parts": p.parts, "tool_chars": p.tool_chars, "tool_n": p.tool_n}
    return {"schema": SHARD_SCHEMA, **{k: acc[k] for k in SHARD_COUNTERS + SHARD_SUMS},
            "first_ctx": acc["first_ctx"], "every_kind": acc["every_kind"],
            "first_parts": parts(acc["first_parts"]), "every_parts": parts(acc["every_parts"]),
            "meta": acc["meta"], "kind_files": {k: sorted(v) for k, v in acc["kind_files"].items()},
            "tok": [[sid, m, t] for (sid, m), t in acc["tok"].items()],
            "h2c": {p: [c.prompts, c.responses, c.boundary, c.continued, c.entry, (c.first or "")[:200] or None]
                    for p, c in acc["h2c"].items() if "/subagents/" not in p and Path(p).stem in acc["meta"]}}


def merge_acc(acc, sh, host):
    """Add one peer's shard (acc_shard) into acc. Its transcript paths gain a `host:` prefix, so the same path
    on two machines stays two transcripts; session ids are uuids, so a session is on one machine only."""
    if sh.get("schema") != SHARD_SCHEMA:
        raise ValueError(f"shard schema {sh.get('schema')!r}, this burn reads {SHARD_SCHEMA}")
    for k in SHARD_COUNTERS:
        for name, c in sh[k].items():
            acc[k][name].update(c)
    for k in SHARD_SUMS:
        acc[k] += sh[k]
    acc["first_ctx"] += sh["first_ctx"]
    acc["every_kind"].update(sh["every_kind"])
    for k in ("first_parts", "every_parts"):
        p, q = acc[k], sh[k]
        p.n, p.ctx = p.n + q["n"], p.ctx + q["ctx"]
        for part, v in q["parts"].items():
            p.parts[part] += v
        p.tool_chars.update(q["tool_chars"])
        p.tool_n.update(q["tool_n"])
    for sid, m in sh["meta"].items():
        acc["meta"].setdefault(sid, tuple(m))
    for kind, paths in sh["kind_files"].items():
        acc["kind_files"][kind].update(f"{host}:{p}" for p in paths)
    for sid, model, t in sh["tok"]:
        acc["tok"][(sid, model)].update(t)
    for p, (prompts, responses, boundary, continued, entry, first) in sh["h2c"].items():
        c = acc["h2c"][f"{host}:{p}"]
        c.prompts, c.responses, c.boundary, c.continued, c.entry, c.first, c.mids = (
            prompts, responses, boundary, continued, entry, first, None)


# A peer's scan of a 7-day window, the whole `agent-usage burn` over ssh: razer-laptop 26 s (3,404 transcripts),
# hp-victus 39 s for the scan alone (1,155 sessions), 2026-12-16 (measured), so about 6 s a day of window at
# most. A peer gets three times that a day, plus a minute for ssh and the interpreter, counted from before the
# roster lookup, before it is named unread: a 1-day fleet-cost waits at most 80 s on peers, under fleet-bench's
# 240 s BENCH_FLEET_COST_TIMEOUT (a 1-day run with razer-laptop merged took 16 s in all, 2026-12-16, measured).
PEER_SECS_BASE = 60
PEER_SECS_PER_DAY = 20
HERE = os.path.dirname(os.path.realpath(__file__))


def start_peers(start, end, env):
    """Start every fleet peer's own transcript scan of the window, all at once and before this machine's, so
    they overlap it: a worker's transcripts stay on the worker (one that ran p57 on hp-victus left none on the
    workstation), so without this its responses, context and requests were missing from every figure here.
    BURN_PEERS is the command that lists them (fleet_peers), BURN_PEER_RUN the one that runs a command on
    one (fleet-host-run); a test sets both. -> ([(host, Popen, stdout, stderr)], deadline, {host: why unread})"""
    deadline = time.monotonic() + PEER_SECS_BASE + PEER_SECS_PER_DAY * (end - start) / 86400
    lib = env.get("FLEET_HOSTS_LIB") or os.path.join(HERE, "fleet-hosts.sh")
    lister = env.get("BURN_PEERS") or f"bash -c '. \"$1\" && fleet_peers' burn-peers {shlex.quote(lib)}"
    runner = shlex.split(env["BURN_PEER_RUN"]) if env.get("BURN_PEER_RUN") else [os.path.join(HERE, "..", "bin", "fleet-host-run")]
    try:
        r = subprocess.run(lister, shell=True, capture_output=True, text=True, timeout=PEER_SECS_BASE)
    except subprocess.TimeoutExpired:
        return [], deadline, {"roster": f"fleet_peers did not finish in {PEER_SECS_BASE}s"}
    if r.returncode:
        return [], deadline, {"roster": f"fleet_peers failed: {(r.stderr or '').strip()[:120]}"}
    iso = {k: dt.datetime.fromtimestamp(v, dt.timezone.utc).isoformat(timespec="seconds") for k, v in (("since", start), ("before", end))}
    peers = []
    secs = str(max(1, int(deadline - time.monotonic())))   # the peer stops itself as this burn stops waiting
    for host in r.stdout.split():
        if not re.fullmatch(r"[A-Za-z0-9._-]+", host):
            continue
        out, err = tempfile.TemporaryFile(), tempfile.TemporaryFile()   # files, so a big shard never fills a pipe
        cmd = runner + [host, "timeout", secs, "agent-usage", "burn", "--transcripts-json",
                        "--since", iso["since"], "--before", iso["before"]]
        peers.append((host, subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=out, stderr=err), out, err))
    return peers, deadline, {}


def merge_peers(acc, peers, deadline, unread):
    """Wait for each peer started by start_peers and merge its shard into acc. A peer that does not answer,
    fails or sends a shard that does not merge is named in the returned unread map with why, never dropped unsaid. -> (read, unread)"""
    read = []
    for host, p, out, err in peers:
        try:
            rc = p.wait(timeout=max(0.0, deadline - time.monotonic()))
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
            rc = None
        out.seek(0)
        err.seek(0)
        why = err.read().decode(errors="replace").strip().replace("\n", " ")[:160]
        try:
            if rc is None:
                raise ValueError("did not finish before the peer deadline")
            if rc:
                raise ValueError(f"rc {rc}: {why or 'no stderr'}")
            sh = json.load(out)
            # A transcript stays on the machine it ran on, so a peer sharing sessions with this one is this
            # machine under another roster name (FLEET_HOST unset or wrong), and merging it would count it twice.
            if both := len(acc["meta"].keys() & sh["meta"].keys()):
                raise ValueError(f"shares {both} sessions with this machine's transcripts (is FLEET_HOST this machine's roster name?)")
            # into a copy first, so a shard of another shape names its peer unread and leaves acc untouched
            trial = copy.deepcopy({k: acc[k] for k in SHARD_MERGED})
            merge_acc(trial, sh, host)
            acc.update(trial)
            read.append(host)
        except Exception as e:   # anything a peer's output can raise is that peer's fault, never this burn's
            unread[host] = str(e)[:200]
        finally:
            out.close()
            err.close()
    return read, unread

