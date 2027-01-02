"""schedules-sync, the repo list, workflow files parsed for their schedules, and run rows for GitHub and Forgejo.

A part of .local/bin/schedules-sync, which keeps `main` and the usage text; a part imports the ones below it, never above.
"""

import importlib.util
import json
import os
import sys

from .base import parse_iso, read_sync, wait_s, when
from .config import (
    FJ_DONE,
    FJ_PAGE,
    GH_JOB_TIMEOUT_MIN,
    KEEP,
    MAX_PAGES,
    OVERLAP,
    PROJECT_MAP,
    PRS_ONLY,
    BIN_DIR,
    RUN_CLASSES,
    STATE,
    SYNC,
)
from .forge import blob_bytes, fj, gh


def read_map():
    """The project map, parsed; OSError when it is missing or not JSON."""
    try:
        with open(PROJECT_MAP) as f:
            return json.load(f)
    except ValueError as e:
        raise OSError(f"{PROJECT_MAP}: {e}")


def read_repos(exporter=None, pmap=None):
    """-> [(forge, owner/name, base, host)]: the exporter feed's `repos` on GitHub (host None) and
    `forgejo_repos` on the project map's `forges.forgejo` host, then the GitHub slug of each tracker
    with `prsOnly` (forge prs-only), a work or client repo only the PR store reads. A repo's base is
    the branch of the tracker that names it on that forge, else main. `exporter` is sync.json's
    entry, read there when not given. OSError when the map is unreadable or no feed ever answered. A
    map with no Forgejo host lists no Forgejo repo, with a warning: named `None/owner/repo` they let a
    pass prune every real Forgejo PR store entry (a replaced map, ar-12844), and GitHub still reads."""
    exporter = read_sync("exporter") if exporter is None else exporter
    if "repos" not in exporter:
        raise OSError(f"no CI repo list: the exporter feed has never answered ({SYNC})")
    pmap = read_map() if pmap is None else pmap
    trackers = [v for v in (pmap.get("trackers") or {}).values() if isinstance(v, dict)]

    def base(forge, repo):
        return next((t["branch"] for t in trackers
                     if str(t.get(forge) or "").lower() == repo.lower() and t.get("branch")), "main")

    host = (pmap.get("forges") or {}).get("forgejo")
    fj_repos = exporter.get("forgejo_repos") or []
    if fj_repos and not host:
        print(f"schedules-sync: no forges.forgejo host in {PROJECT_MAP}: its {len(fj_repos)} Forgejo repos are not read", file=sys.stderr)
        fj_repos = []
    out = [("github", r, base("github", r), None) for r in exporter.get("repos") or []]
    out += [("forgejo", r, base("forgejo", r), host) for r in fj_repos]
    ci = {r.lower() for f, r, _, _ in out if f == "github"}  # a CI repo reads its PRs already
    out += [(PRS_ONLY, t["github"], base("github", t["github"]), None) for t in trackers
            if t.get("prsOnly") and t.get("github") and t["github"].lower() not in ci]
    return out


def repo_list():
    """`repos`: the list with each tracker's clone, the `paths` entry of a tracker with `ciCost`."""
    pmap = read_map()
    rows = read_repos(pmap=pmap)
    clone = {}
    for name, t in (pmap.get("trackers") or {}).items():
        if isinstance(t, dict) and t.get("ciCost") and t.get("github"):
            clone[t["github"].lower()] = next((p for p, n in (pmap.get("paths") or {}).items() if n == name), None)
    return [{"forge": f, "repo": r, "base": b, "host": h, "clone": clone.get(r.lower()) if f == "github" else None}
            for f, r, b, h in rows]


def has_prs(forge, repo):
    """Whether a list line has a PR store: a Forgejo line needs its owner/name."""
    return forge in ("github", PRS_ONLY) or (forge == "forgejo" and "/" in repo)


def read_prev():
    try:
        with open(STATE) as f:
            return {r["repo"]: r for r in json.load(f).get("repos", [])}
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return {}


def purpose_of(text):
    """The comment block right above top-level `on:`, else the file's first comment block."""
    blocks, cur = [], []
    above_on = None
    for line in text.splitlines():
        if line.startswith("#"):
            cur.append(line.lstrip("#").strip())
            continue
        if cur:
            blocks.append(cur)
        if line.startswith(("on:", '"on":', "'on':")) and cur:
            above_on = cur
        cur = []
        if line.startswith("jobs:"):
            break
    chosen = above_on or (blocks[0] if blocks else None)
    if not chosen:
        return None
    return " ".join(w for w in chosen if w) or None


def job_timeout(job):
    t = job.get("timeout-minutes")
    return t if isinstance(t, (int, float)) and not isinstance(t, bool) else GH_JOB_TIMEOUT_MIN


def needs_of(job):
    n = job.get("needs") or []
    return [n] if isinstance(n, str) else [x for x in n if isinstance(x, str)]


def parse_workflow(text):
    """-> (name, crons, jobs, timeout_min) or None when the file has no schedule or does not parse.
    PyYAML is imported here, not at the top: `sync-prs` (agent-land, on any host) never reads a
    workflow file and must run where PyYAML is missing (tr-469)."""
    import yaml

    try:
        doc = yaml.safe_load(text)
    except (yaml.YAMLError, ValueError, RecursionError):  # ValueError: a bad date scalar
        return None  # GitHub would not schedule an unparseable file either
    if not isinstance(doc, dict):
        return None
    on = doc.get("on", doc.get(True))  # YAML 1.1 reads a bare `on` key as true
    sched = on.get("schedule") if isinstance(on, dict) else None
    crons = [s["cron"] for s in sched or [] if isinstance(s, dict) and isinstance(s.get("cron"), str)]
    if not crons:
        return None
    raw = doc.get("jobs") if isinstance(doc.get("jobs"), dict) else {}
    jobs = [
        {"id": k, "name": v.get("name", k) if isinstance(v, dict) else k,
         "needs": needs_of(v) if isinstance(v, dict) else [],
         "timeout_min": job_timeout(v) if isinstance(v, dict) else GH_JOB_TIMEOUT_MIN}
        for k, v in raw.items()
    ]
    by_id = {j["id"]: j for j in jobs}
    memo = {}

    def path_end(jid, seen=()):
        if jid in memo:
            return memo[jid]
        if jid not in by_id or jid in seen:
            return 0
        j = by_id[jid]
        memo[jid] = j["timeout_min"] + max((path_end(n, seen + (jid,)) for n in j["needs"]), default=0)
        return memo[jid]

    timeout = max((path_end(j["id"]) for j in jobs), default=0)
    return str(doc.get("name") or ""), crons, jobs, timeout


def scheduled_workflows(repo, base, prev):
    """-> (scheduled workflows, {path: sha} of the unscheduled ones). A file whose blob sha
    the last pass already read, scheduled or not, is not read again."""
    known = {w["path"]: w for w in prev.get("workflows", [])} if prev else {}
    seen = (prev or {}).get("unscheduled") or {}
    listing = gh(f"repos/{repo}/contents/.github/workflows?ref={base}", missing=[])
    out, unscheduled = [], {}
    for f in listing if isinstance(listing, list) else []:
        if f.get("type") != "file" or not f.get("name", "").endswith((".yml", ".yaml")):
            continue
        path, sha = f["path"], f["sha"]
        old = known.get(path)
        if old and old.get("sha") == sha:
            out.append({k: v for k, v in old.items() if k != "runs"})
            continue
        if seen.get(path) == sha:
            unscheduled[path] = sha
            continue
        text = blob_bytes(repo, sha).decode("utf-8", "replace")
        parsed = parse_workflow(text)
        if not parsed:
            unscheduled[path] = sha
            continue
        name, crons, jobs, timeout = parsed
        out.append({"path": path, "sha": sha, "name": name or f["name"], "crons": crons,
                    "timeout_min": timeout, "purpose": purpose_of(text), "jobs": jobs})
    return sorted(out, key=lambda w: w["path"]), unscheduled


def run_record(r):
    done = r.get("status") == "completed"
    return {"id": r["id"], "attempt": r.get("run_attempt", 1), "url": r.get("html_url"),
            "title": r.get("name"), "sha": r.get("head_sha"), "created_at": r.get("created_at"),
            "status": r.get("status"), "conclusion": r.get("conclusion") if done else None,
            "started_at": r.get("run_started_at"), "ended_at": r.get("updated_at") if done else None}


def window(entry, open_since, t):
    """How far back a pass reads: the last sync less OVERLAP, or the oldest run still open
    then, never past KEEP; a repo never synced reads all of KEEP."""
    floor = t - KEEP
    stop = parse_iso(entry["synced_at"]) - OVERLAP if entry.get("synced_at") else floor
    if open_since:
        stop = min(stop, open_since)
    return max(stop, floor)


_CLASSES = None


def run_classes():
    """The class rules, read once per process, the helper loaded with them so only a pass that
    classes a run needs it; a bad file raises ClassRules, a ValueError."""
    global _CLASSES
    if _CLASSES is None:
        spec = importlib.util.spec_from_file_location("ci_run_classes", os.path.join(BIN_DIR, "../lib/ci-run-classes.py"))
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        _CLASSES = mod.RunClasses(RUN_CLASSES)
    return _CLASSES


def gh_row(repo, r):
    done = r.get("status") == "completed"
    row = {"forge": "github", "repo": repo, "id": r["id"], "attempt": r.get("run_attempt", 1),
           "workflow": r.get("name"), "path": r.get("path"), "title": r.get("display_title"),
           "branch": r.get("head_branch"), "event": r.get("event"), "sha": r.get("head_sha"),
           "status": r.get("status"), "conclusion": r.get("conclusion") if done else None,
           "created_at": r.get("created_at"), "started_at": r.get("run_started_at"),
           "ended_at": r.get("updated_at") if done else None,
           "queue_wait_s": wait_s(r.get("created_at"), r.get("run_started_at")),
           "url": r.get("html_url")}
    return {**row, "class": run_classes().of(row), **({"gone": True} if r.get("gone") else {})}


def fj_run(host, repo, n):
    """Forgejo run <n> itself (its status and stopped), or {} when the API has none."""
    got = fj(host, f"repos/{repo}/actions/runs?run_number={n}&page=1")
    runs = got.get("workflow_runs") or [] if isinstance(got, dict) else []
    return next((r for r in runs if r.get("index_in_repo") == n), {})


def fj_close(host, repo, n, st, had):
    """-> (done, conclusion, end) of Forgejo run <n>, whose tasks all finished with statuses st:
    the ledger's (had) once it recorded an end, else the run's own. A run not finished by its own
    status still has a job waiting for a runner; one it cancelled with no task cancelled is
    `abandoned`, a job cancelled before any runner took it."""
    conclusion = next((c for c in ("failure", "cancelled", "success") if c in st), "skipped")
    if had.get("status") == "completed" and had.get("ended_at"):
        return True, had.get("conclusion") or conclusion, had["ended_at"]
    run = fj_run(host, repo, n)
    if run and run.get("status") not in FJ_DONE:
        return False, None, None
    if run.get("status") == "cancelled" and "cancelled" not in st:
        conclusion = "abandoned"
    return True, conclusion, run.get("stopped") if when(run.get("stopped")) else None


def fj_tasks(host, repo, stop):
    """-> (tasks, whole): actions/tasks pages, newest job first, back to the first page that reaches
    `stop` or MAX_PAGES; whole when the list ended, so no run on it is cut by a page edge."""
    tasks = []
    for page in range(1, MAX_PAGES + 1):
        got = fj(host, f"repos/{repo}/actions/tasks?limit={FJ_PAGE}&page={page}")
        batch = got.get("workflow_runs") or [] if isinstance(got, dict) else []
        tasks.extend(batch)
        if len(batch) < FJ_PAGE:
            return tasks, True
        oldest = when(batch[-1].get("created_at"))
        if oldest and oldest < stop:
            break
    return tasks, False


def forgejo_rows(host, repo, entry, open_since, t, last):
    """Every Forgejo run back to window(), one row per run from its jobs (actions/tasks lists
    jobs, newest first). When paging stops before the list ends, the oldest run seen may be
    cut by the page edge, so it is left out; a pass that saw it whole wrote its row. A finished
    run's end and conclusion are fj_close()'s: a job's updated_at moves when Forgejo's midnight
    log transfer rewrites the job, a day or more after it stopped, and a job no runner took never
    becomes a task, so only the run itself says whether it finished."""
    tasks, whole = fj_tasks(host, repo, window(entry, open_since, t))
    cut = None if whole or not tasks else tasks[-1].get("run_number")
    runs = {}
    for k in tasks:
        if k.get("run_number") is not None and k["run_number"] != cut:
            runs.setdefault(k["run_number"], []).append(k)
    rows = []
    for n, jobs in runs.items():
        st = [j.get("status") for j in jobs]
        done, conclusion, ended = all(x in FJ_DONE for x in st), None, None
        if done:
            done, conclusion, ended = fj_close(host, repo, n, st, last.get(("forgejo", repo, n, 1)) or {})
        created = min((j.get("created_at") for j in jobs if when(j.get("created_at"))), default=None)
        started = min((j.get("run_started_at") for j in jobs if when(j.get("run_started_at"))), default=None)
        j = jobs[0]
        row = {"forge": "forgejo", "repo": repo, "id": n, "attempt": 1,
               "workflow": j.get("workflow_id"), "path": j.get("workflow_id"), "title": j.get("display_title"),
               "branch": j.get("head_branch"), "event": j.get("event"), "sha": j.get("head_sha"),
               "status": "completed" if done else ("in_progress" if "running" in st else "queued"),
               "conclusion": conclusion, "created_at": created, "started_at": started, "ended_at": ended,
               "queue_wait_s": wait_s(created, started), "url": j.get("url")}
        rows.append({**row, "class": run_classes().of(row)})
    return rows, runs
