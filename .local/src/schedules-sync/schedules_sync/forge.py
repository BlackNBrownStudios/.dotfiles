"""schedules-sync, the gh and Forgejo API clients: calls, pages, the token, the bouncer gate.

A part of .local/bin/schedules-sync, which keeps `main` and the usage text; a part imports the ones below it, never above.
"""

import base64
import json
import os
import re
import subprocess
import time

from .base import GhDeferred, GhError, GhShared
from .config import (
    CURL,
    FJ_DOWN,
    FJ_GATE_TRIES,
    FJ_GATE_WAIT,
    FORGEJO_ENTRY,
    FORGEJO_TOKEN_BIN,
    GH,
    GH_CALL_TIMEOUT_S,
    RBW,
)


GH_DEFER_RC = 75  # .local/bin/gh: a read held for the user's REST reserve or for the GitHub App's own budget
# The wrapper's line for a read held for the App (gh_wrap.rs app_overflow), not the user's reserve.
GH_APP_HELD = re.compile(r"the GitHub App's budget for (\S+) (is rate limited, backing off until [0-9:]+|is spent until [0-9:]+|is rate limited)")


def gh_fail(path, text, rc=None):
    """A failed gh call as a GhError: one short cause, the same on every repo it hits, so the
    dashboards fold them into one line; the raw text and the path go to the journal."""
    raw = text.strip()
    low = raw.lower()
    if rc == GH_DEFER_RC:
        app = GH_APP_HELD.search(raw)
        if app:  # kind "app": the user's REST reset is not this hold's, so no error_reset is kept
            return GhDeferred(f"GitHub App budget for {app[1]} {app[2]}: waits for it", f"gh api {path}: {raw}", kind="app")
        return GhDeferred("GitHub REST budget under the reserve: waits for the reset", f"gh api {path}: {raw}")
    try:
        first = str(json.loads(raw).get("message") or "")
    except (ValueError, AttributeError):
        first = next((ln.strip() for ln in raw.splitlines() if ln.strip()), "")
    if "rate limit" in low and "exceeded" in low:
        return GhShared("GitHub API rate limit hit", f"gh api {path}: {raw}")
    if "http 401" in low or "bad credentials" in low or "gh auth login" in low:
        why = "gh is not logged in: run gh auth login"
    else:
        why = first.removeprefix("gh: ").split(". If you reach out")[0][:160] or "gh failed with no output"
    return GhError(why, f"gh api {path}: {raw}")


def gh_run(path, text=True, flags=()):
    try:
        return subprocess.run([GH, "api", path, *flags], capture_output=True, text=text, timeout=GH_CALL_TIMEOUT_S)
    except subprocess.TimeoutExpired:
        raise GhError(f"gh api {path}: no answer in {GH_CALL_TIMEOUT_S}s")


def gh(path, missing=None):
    """gh api <path> as JSON. A 404 returns `missing` when one is given, else it is an error."""
    p = gh_run(path)
    try:
        body = json.loads(p.stdout)
    except ValueError:
        body = None
    if p.returncode == 0 and body is not None:
        return body
    if missing is not None and isinstance(body, dict) and str(body.get("status")) == "404":
        return missing
    raise gh_fail(path, p.stderr or p.stdout, p.returncode)


def gh_page(path, etag=None, missing=None):
    """gh api -i <path>, conditional on `etag` -> (body, etag); body is None on a 304. A 404
    returns (`missing`, None) when one is given, else it is an error."""
    cmd = [GH, "api", "-i"] + (["-H", f"If-None-Match: {etag}"] if etag else []) + [path]
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=GH_CALL_TIMEOUT_S)
    except subprocess.TimeoutExpired:
        raise GhError(f"gh api {path}: no answer in {GH_CALL_TIMEOUT_S}s")
    head, _, raw = p.stdout.replace("\r\n", "\n").partition("\n\n")
    status = head.split("\n", 1)[0].split()
    if len(status) > 1 and status[1] == "304":
        return None, etag  # gh exits 1 on it, but it is the answer asked for
    tag = next((h.split(":", 1)[1].strip() for h in head.split("\n") if h.lower().startswith("etag:")), None)
    try:
        body = json.loads(raw)
    except ValueError:
        body = None
    if p.returncode == 0 and body is not None:
        return body, tag
    if missing is not None and isinstance(body, dict) and str(body.get("status")) == "404":
        return missing, None
    raise gh_fail(path, p.stderr or raw, p.returncode)


def gh_graphql(query, **fields):
    """gh api graphql's `data` for `query`, each of `fields` passed as a string variable (-f). An answer
    with `errors` is an error, as a REST failure is."""
    fields = {"query": query, **fields}
    p = gh_run("graphql", flags=[a for k, v in fields.items() for a in ("-f", f"{k}={v}")])
    try:
        body = json.loads(p.stdout)
    except ValueError:
        body = None
    if p.returncode == 0 and isinstance(body, dict) and not body.get("errors") and body.get("data") is not None:
        return body["data"]
    errors = body.get("errors") if isinstance(body, dict) else None
    if errors and isinstance(errors, list) and isinstance(errors[0], dict):  # gh_fail reads a top-level message
        raise gh_fail("graphql", json.dumps(errors[0]), p.returncode)
    raise gh_fail("graphql", p.stderr or p.stdout, p.returncode)


def gh_bytes(path):
    """gh api <path>'s raw body: an artifact's zip."""
    p = gh_run(path, text=False)
    if p.returncode:
        raise gh_fail(path, (p.stderr or p.stdout).decode("utf-8", "replace"), p.returncode)
    return p.stdout


def blob_bytes(repo, sha):
    return base64.b64decode(gh(f"repos/{repo}/git/blobs/{sha}").get("content", ""))
FJ_TOKEN = []


def fj_token():
    """forgejo-token's answer (FORGEJO_TOKEN, a worker's token file, else the rbw entry), read once per pass;
    "" when none answers, with forgejo-token's own reason in FJ_TOKEN[1]."""
    if not FJ_TOKEN:
        env = dict(os.environ, FORGEJO_TOKEN_RBW=RBW, FORGEJO_TOKEN_ENTRY=FORGEJO_ENTRY)
        try:
            p = subprocess.run([FORGEJO_TOKEN_BIN], capture_output=True, text=True, env=env,
                               timeout=GH_CALL_TIMEOUT_S)
            tok, why = p.stdout.strip(), p.stderr.strip()
        except OSError as e:
            tok, why = "", f"forgejo-token: {e}"
        except subprocess.TimeoutExpired:
            tok, why = "", f"forgejo-token: no answer in {GH_CALL_TIMEOUT_S}s"
        FJ_TOKEN.extend([tok, why])
    return FJ_TOKEN[0]


def fj_up(host):
    """Whether Forgejo's own health page answers, its database included: any HTTP answer under 500."""
    try:
        p = subprocess.run([CURL, "-sS", "-o", "/dev/null", "--max-time", "10", "-w", "\n%{http_code}",
                            f"https://{host}/api/healthz"], capture_output=True, text=True, timeout=GH_CALL_TIMEOUT_S)
    except subprocess.TimeoutExpired:
        return False
    return p.returncode == 0 and not p.stdout.strip().startswith("5")


def fj_down(host, why, detail):
    """The GhShared of a host no read of this pass can get an answer from, kept for the reads after it.
    `why` holds nothing that differs by read or pass, so the row that shows it stays one fact."""
    FJ_DOWN[host] = why
    return GhShared(why, detail, kind="forge")


def fj(host, path):
    """GET https://<host>/api/v1/<path> as JSON; the token goes in on curl's stdin, never argv. A
    refusal by the proxy in front (FJ_GATE_TRIES) is sent again. A failed read is the repo's own
    (GhError) only while the host is up; a host that is down is asked once a pass (FJ_DOWN)."""
    if host in FJ_DOWN:
        raise GhShared(FJ_DOWN[host], f"forgejo {path}: not asked: {FJ_DOWN[host]}", kind="forge")
    tok = fj_token()
    conf = f'header = "Authorization: token {tok}"\n' if tok else ""
    wait = FJ_GATE_WAIT
    no_tok = "" if tok else f" ({FJ_TOKEN[1]})"
    for t in range(1, FJ_GATE_TRIES + 1):
        try:
            p = subprocess.run([CURL, "-sS", "--fail-with-body", "-K", "-", "--max-time", "30",
                                f"https://{host}/api/v1/{path}"],
                               input=conf, capture_output=True, text=True, timeout=GH_CALL_TIMEOUT_S)
        except subprocess.TimeoutExpired:
            why = f"no answer in {GH_CALL_TIMEOUT_S}s"
            break
        if p.returncode == 0:
            try:
                return json.loads(p.stdout)
            except ValueError:
                pass
        if p.returncode != 22 or p.stdout.strip() != "Forbidden":
            why = (p.stderr or p.stdout).strip()[:200]
            break
        if t == FJ_GATE_TRIES:
            raise fj_down(host, f"the proxy in front of Forgejo at {host} refuses this machine",
                          f"forgejo {path}: the proxy in front of Forgejo refused it {t} time(s) with a"
                          ' plain-text 403 "Forbidden", not Forgejo\'s (the CrowdSec bouncer: a banned IP,'
                          " or a stale decision sync)" + no_tok)
        time.sleep(wait)
        wait *= 2
    failed = f"forgejo {path}: {why}" + no_tok
    raise GhError(failed) if fj_up(host) else fj_down(host, f"Forgejo at {host} does not answer", failed)
