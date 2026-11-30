"""schedules-sync, Forgejo run pages and job reads: the web JSON, the log text, the job archive rows.

A part of .local/bin/schedules-sync, which keeps `main` and the usage text; a part imports the ones below it, never above.
"""

import json
import re
import subprocess
from datetime import timedelta

from .base import GhError, iso, job_record, when
from .config import CURL, FJ_DONE, GH_CALL_TIMEOUT_S


class FjGone(GhError):
    """The run page answered 404: a private repo (the web routes take no token), or a run it no longer has."""


class FjBusy(GhError):
    """A 429, a 5xx or no answer: the pass reads no more job pages; the next one, ten minutes on, retries."""


class FjSpent(Exception):
    """The pass's FJ_JOB_CALLS for this repo are used: the rest waits for the next pass."""
# Forgejo's API has no steps or logs route, so job detail comes from the run page's own JSON.
FJ_PUBLIC = {}  # (host, repo) -> whether the repo's page answers without a login, asked once per pass
FJ_DURATION = re.compile(r"(\d+(?:\.\d+)?)(ms|h|m|s)")
FJ_STARTED = re.compile(r'datetime="([^"]+)"')
FJ_UNIT = {"h": 3600.0, "m": 60.0, "s": 1.0, "ms": 0.001}


def fj_secs(s):
    """A Go duration string ("1m5s", "350ms") in seconds; 0 for one it cannot read."""
    return sum(float(n) * FJ_UNIT[u] for n, u in FJ_DURATION.findall(s or ""))


def fj_curl(args, what):
    """-> (body, HTTP code) of one anonymous curl call; FjBusy when it cannot answer."""
    try:
        p = subprocess.run([CURL, "-sS", "--max-time", "30", "-w", "\n%{http_code}", *args],
                           capture_output=True, text=True, timeout=GH_CALL_TIMEOUT_S)
    except subprocess.TimeoutExpired:
        raise FjBusy(f"forgejo {what}: no answer in {GH_CALL_TIMEOUT_S}s")
    body, _, code = p.stdout.rpartition("\n")
    if p.returncode != 0 or code == "429" or code.startswith("5"):
        raise FjBusy(f"forgejo {what}: {(p.stderr or code).strip()[:200]}")
    return body, code


def fj_web(host, repo, run, job, steps=()):
    """POST the run page's JSON endpoint for job index `job` of run index `run`, asking the log of
    each step in `steps`: the whole `state` and `logs` the page draws. No token: a public repo needs
    none, and no token opens a private one (Forgejo takes tokens on its API, attachment and git
    paths, not on web routes)."""
    what = f"{repo} run {run} job {job}"
    cursors = [{"step": s, "cursor": None, "expanded": True} for s in steps]
    body, code = fj_curl(["-X", "POST", "-H", "Content-Type: application/json", "-d", json.dumps({"logCursors": cursors}),
                          f"https://{host}/{repo}/actions/runs/{run}/jobs/{job}/attempt/1"], what)
    if code == "404":
        raise FjGone(f"forgejo {what}: not found")
    try:
        got = json.loads(body) if code == "200" else None
    except ValueError:
        got = None
    state = got.get("state") if isinstance(got, dict) else None
    if not isinstance(state, dict) or not isinstance((state.get("run") or {}).get("jobs"), list):
        raise GhError(f"forgejo {what}: HTTP {code}, not the run page's JSON")
    return got


def fj_public(host, repo):
    """Whether `repo`'s page answers without a login. A private repo's own run pages 404 to every
    caller, so this tells that from a run Forgejo no longer has. Only 200 and 404 are an answer: a
    redirect or a 403 (a proxy, a login wall) is FjBusy, never a repo filed as private."""
    if (host, repo) not in FJ_PUBLIC:
        _, code = fj_curl(["-o", "/dev/null", f"https://{host}/{repo}"], f"{repo} page")
        if code not in ("200", "404"):
            raise FjBusy(f"forgejo {repo} page: HTTP {code}")
        FJ_PUBLIC[(host, repo)] = code == "200"
    return FJ_PUBLIC[(host, repo)]


def fj_job(host, repo, n, k, got):
    """One job of the archive from the page's answer for job index `k`. The page gives no step or job
    times, only durations, so a step runs from the job's start plus the steps before it."""
    run = got["state"]["run"]["jobs"][k]
    cur = got["state"].get("currentJob") or {}
    attempts = " ".join(str(a.get("time_since_started_html")) for a in cur.get("allAttempts") or [])
    first = when((FJ_STARTED.search(attempts) or [None, None])[1])
    steps, at = [], first
    for i, s in enumerate(cur.get("steps") or []):
        d = timedelta(seconds=fj_secs(s.get("duration")))
        st = s.get("status")
        steps.append({"number": i + 1, "name": s.get("summary"), "conclusion": st if st in FJ_DONE else None,
                      "started_at": iso(at) if at else None, "completed_at": iso(at + d) if at else None})
        at = at + d if at else None
    st = run.get("status")
    end = first + timedelta(seconds=fj_secs(run.get("duration"))) if first else None
    return {"id": k + 1, "name": run.get("name"), "conclusion": st if st in FJ_DONE else None, "labels": [],
            "created_at": None, "started_at": iso(first) if first else None,
            "completed_at": iso(end) if end and st in FJ_DONE else None,
            "url": f"https://{host}/{repo}/actions/runs/{n}/jobs/{k}", "steps": steps}


def fj_web_jobs(host, repo, n, budget):
    """-> every job of Forgejo run index `n` from its page, one call a job."""
    jobs, k, count = [], 0, 1
    while k < count:
        if budget[0] >= budget[1]:
            raise FjSpent()
        budget[0] += 1
        got = fj_web(host, repo, n, k)
        count = len(got["state"]["run"].get("jobs") or [])
        if k < count:
            jobs.append(fj_job(host, repo, n, k, got))
        k += 1
    return jobs


def fj_task_jobs(tasks):
    """The jobs of a run from the tasks list alone, for a repo whose run pages the hub cannot read:
    names and results, no steps, no page, no times Forgejo does not date (a task's updated_at moves
    when its log is archived, so it is no end)."""
    return [{"id": k.get("id"), "name": k.get("name"), "labels": [], "created_at": k.get("created_at"),
             "conclusion": k.get("status") if k.get("status") in FJ_DONE else None,
             "started_at": k.get("run_started_at") if when(k.get("run_started_at")) else None,
             "completed_at": None, "url": None, "steps": []} for k in tasks]


def forgejo_jobs(host, repo, rows, tasks, jlast, budget, t):
    """-> (job records, why not all): the jobs of every finished run of `rows` the archive does not
    hold whole, newest first, within `budget` [spent, cap]. A public repo's come from the run page
    (steps and what each cost); a private one's, or a run its page no longer has, from `tasks`
    ({run: its task rows}, this pass's reads), without steps. A run with neither stays unarchived."""
    todo = [r for r in rows if r.get("status") == "completed"
            and not (jlast.get(("forgejo", repo.lower(), r["id"], r["attempt"])) or {}).get("complete")]
    out = []
    try:
        for r in sorted(todo, key=lambda r: (r.get("created_at") or "", r["id"]), reverse=True):
            n, jobs, source = r["id"], None, "forgejo"
            if fj_public(host, repo):
                try:
                    jobs = fj_web_jobs(host, repo, n, budget)
                except FjGone:
                    pass
            if jobs is None and tasks.get(n):
                jobs, source = fj_task_jobs(tasks[n]), "forgejo-tasks"
            if jobs is not None:
                out.append(job_record("forgejo", repo, n, r["attempt"], r.get("created_at"), source, True, jobs, t))
    except FjSpent:
        return out, None
    except GhError as e:
        return out, str(e)
    return out, None
