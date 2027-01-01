"""schedules-sync, errors, time helpers and the small state-file and record helpers every part shares.

A part of .local/bin/schedules-sync, which keeps `main` and the usage text; a part imports the ones below it, never above.
"""

import json
import os
from datetime import datetime, timezone

from .config import JOB_KEYS, STALE, STEP_KEYS, SYNC


class GhError(Exception):
    """str() is the short cause sync.json keeps; `detail` is the raw text the journal gets."""

    def __init__(self, msg, detail=None):
        super().__init__(msg)
        self.detail = detail or msg


class GhShared(GhError):
    """A cause every repo of the pass meets, not this repo's own: the user's REST budget (`budget`), a
    GitHub App's own budget (`app`), the exporter feed (`feed`), or a Forgejo host that is down (`forge`).
    sync.json keeps the kind as the entry's `error_shared`, and `runs`
    exits 5 on it, so a reader shows one outage, not one unreadable repo per repo (ar-230)."""

    def __init__(self, msg, detail=None, kind="budget"):
        super().__init__(msg, detail)
        self.kind = kind


class GhConfig(GhError):
    """A fault in the repo list or the project map, not upstream: the next pass meets it too, so it
    fails the pass at once, where an upstream read fails it only once the repo is past STALE."""


class GhDeferred(GhShared):
    """The gh wrapper held this read (its exit 75), for the user's REST reserve or for the GitHub App's
    own budget, spent or backing off after a secondary limit; the error names which. The repo keeps
    its last state with this as its error, but the pass is not a failure: the wait is by design."""


def now():
    s = os.environ.get("SCHEDULES_NOW")
    return datetime.fromtimestamp(int(s), timezone.utc) if s else datetime.now(timezone.utc)


def iso(t):
    return t.strftime("%Y-%m-%dT%H:%M:%SZ")


def parse_iso(s):
    return datetime.strptime(s, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc)


def when(s):
    """An API timestamp as an aware datetime, or None (Forgejo writes year 1 for never)."""
    try:
        t = datetime.fromisoformat(s.replace("Z", "+00:00"))
    except (AttributeError, TypeError, ValueError):
        return None
    return t if t.year > 2000 else None


def past_stale(synced_at, t):
    """Whether a repo last synced at `synced_at` (None or unreadable: never) is past STALE at `t`: the
    line every reader (`runs`, `prs`, the schedules-fresh watch) draws between a missed pass and a stale repo."""
    at = when(synced_at)
    return not at or at < t - STALE


def wait_s(a, b):
    ta, tb = when(a), when(b)
    return int((tb - ta).total_seconds()) if ta and tb else None


def older(r, had):
    """Whether PR row `r` was updated before `had`, the same PR's row it would replace: the PR store's
    rule is one row a PR, its newest by updated_at, an equal time keeping the later row, except that an
    OPEN row never replaces a closed one of its time. A reopen moves updated_at, and Forgejo's CLOSED on
    a 404 keeps the OPEN row's time, so a peer's OPEN copy merged in after it would win the tie."""
    new, old = when(r.get("updated_at")), when(had.get("updated_at"))
    return bool(new and old and (new < old or new == old and r.get("state") == "OPEN" != had.get("state")))


def job_record(forge, repo, run_id, attempt, created_at, source, complete, jobs, t):
    """One run attempt's jobs as the archive keeps them (the hub's run detail reads this shape)."""
    slim = [{**{k: j.get(k) for k in JOB_KEYS}, "url": j.get("html_url") or j.get("url"),
             "steps": [{k: st.get(k) for k in STEP_KEYS} for st in j.get("steps") or []]} for j in jobs]
    return {"forge": forge, "repo": repo, "run_id": run_id, "attempt": attempt, "created_at": created_at,
            "source": source, "complete": complete, "fetched_at": iso(t), "jobs": slim}


def read_sync(part="repos", path=SYNC):
    try:
        with open(path) as f:
            return json.load(f).get(part) or {}
    except (OSError, ValueError, AttributeError):
        return {}


def write_json(path, doc):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    tmp = f"{path}.{os.getpid()}"
    with open(tmp, "w") as f:
        json.dump(doc, f, indent=1)
        f.write("\n")
    os.replace(tmp, path)
