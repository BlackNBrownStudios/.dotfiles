"""mkt doctor: check the marketing lab against docs/operations/mkt.md, "Marketing lab layout".

Prints one problem per line, then a count; exits 1 on a problem. Usage: doctor.py <docs-dir>
"""
import os, re, sys, yaml
d = sys.argv[1]
bad = []
def read_yaml(rel):
    try:
        with open(os.path.join(d, rel)) as f:
            return yaml.safe_load(f) or {}
    except FileNotFoundError:
        bad.append(f"{rel}: missing"); return None
    except yaml.YAMLError as e:
        bad.append(f"{rel}: not YAML ({str(e).splitlines()[0]})"); return None
try:
    with open(os.path.join(d, "studio", "brand.md")) as f:
        if not re.search(r"^## Voice$", f.read(), re.M):
            bad.append("studio/brand.md: no ## Voice section (mkt-drafts gives it to the drafter)")
except FileNotFoundError:
    bad.append("studio/brand.md: missing")
chan = read_yaml("channels.yaml") or {}
products = list((chan.get("products") or {}))
for key in products:
    if "pitch" in (chan["products"][key] or {}):
        bad.append(f"channels.yaml: {key} has a pitch; it belongs in products/{key}/messaging.yaml")
    if not os.path.isfile(os.path.join(d, "products", key, "positioning.md")):
        bad.append(f"products/{key}/positioning.md: missing")
    cl = read_yaml(f"products/{key}/claims.yaml")
    msg = read_yaml(f"products/{key}/messaging.yaml")
    if cl is None or msg is None:
        continue
    status = {}
    for c in cl.get("claims") or []:
        cid = c.get("id")
        if cid in status:
            bad.append(f"products/{key}/claims.yaml: {cid} is used twice")
        if c.get("status") not in ("live", "pending", "retired"):
            bad.append(f"products/{key}/claims.yaml: {cid} status {c.get('status')!r} is not live, pending or retired")
        if not c.get("text") or not c.get("evidence"):
            bad.append(f"products/{key}/claims.yaml: {cid} has no text or evidence")
        status[cid] = c.get("status")
    pitch = msg.get("pitch") or {}
    if not pitch.get("text"):
        bad.append(f"products/{key}/messaging.yaml: no pitch text")
    lines = ([] if pitch.get("held") else [("pitch", pitch)]) + [(f.get("id") or "?", f) for f in msg.get("forms") or [] if not f.get("held")]
    for name, f in lines:
        for cid in f.get("claims") or []:
            if cid not in status:
                bad.append(f"products/{key}/messaging.yaml: {name} cites {cid}, which claims.yaml does not have")
            elif status[cid] != "live":
                bad.append(f"products/{key}/messaging.yaml: {name} cites {cid}, which is {status[cid]}; hold the form or drop the claim")
pdir = os.path.join(d, "products")
for key in sorted(os.listdir(pdir)) if os.path.isdir(pdir) else []:
    if os.path.isdir(os.path.join(pdir, key)) and key not in products:
        bad.append(f"products/{key}: no entry in channels.yaml")
groups = {"games", "apps", "saas", "all", "studio"}
def known(ps):
    return [p for p in (ps if isinstance(ps, list) else [ps]) if p not in groups and p not in products]
try:
    with open(os.path.join(d, "strategies.md")) as f:
        prose = f.read()
except FileNotFoundError:
    prose = ""; bad.append("strategies.md: missing")
heads = {i for h in re.findall(r"^#+ .*$", prose, re.M) for i in re.findall(r"`([a-z0-9-]+)`", h)}
ids = set()
for r in (read_yaml("strategies.yaml") or {}).get("strategies") or []:
    sid = r.get("id")
    if sid in ids:
        bad.append(f"strategies.yaml: {sid} is used twice")
    ids.add(sid)
    if prose and sid not in heads:
        bad.append(f"strategies.yaml: {sid} has no heading with `{sid}` in strategies.md")
    if r.get("mode") not in ("auto", "agent-human", "human"):
        bad.append(f"strategies.yaml: {sid} mode {r.get('mode')!r} is not auto, agent-human or human")
    if r.get("status") not in ("running", "planned", "parked", "dropped"):
        bad.append(f"strategies.yaml: {sid} status {r.get('status')!r} is not running, planned, parked or dropped")
    if r.get("mode") == "human" and not r.get("why"):
        bad.append(f"strategies.yaml: {sid} is human mode with no why")
    for p in known(r.get("products") or []):
        bad.append(f"strategies.yaml: {sid} names product {p}, which channels.yaml does not have")
for s in (read_yaml("metrics.yaml") or {}).get("series") or []:
    sid = s.get("id")
    for k in ("id", "product", "metric", "source", "how", "status"):
        if not s.get(k):
            bad.append(f"metrics.yaml: {sid} has no {k}")
    if "reader" not in s:
        bad.append(f"metrics.yaml: {sid} has no reader (null when read by hand)")
    if s.get("status") and not re.match(r"(live|waiting|n/a)\b", s["status"]):
        bad.append(f"metrics.yaml: {sid} status {s['status']!r} does not start with live, waiting or n/a")
    for p in known(s.get("product") or []):
        bad.append(f"metrics.yaml: {sid} names product {p}, which channels.yaml does not have")
print("\n".join(bad + [f"{len(bad)} problems in {d} ({len(products)} products, {len(ids)} strategies)"]))
sys.exit(1 if bad else 0)
