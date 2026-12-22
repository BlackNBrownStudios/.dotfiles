"""schedules-sync, runs and run tags, the night set, the quarantine report and the pending-nightly hold.

A part of .local/bin/schedules-sync, which keeps `main` and the usage text; a part imports the ones below it, never above.
"""

import ast
import base64
import functools
import io
import json
import os
import re
import subprocess
import sys
import tempfile
import zipfile
from datetime import datetime, timedelta, timezone

from .base import GhDeferred, GhError, GhShared, iso, parse_iso, read_sync, wait_s, when, write_json
from .config import (
    FAILED,
    GH_CALL_TIMEOUT_S,
    JOBS_LEDGER,
    KEEP,
    KNOWN_FAILS,
    KNOWN_RED,
    LEDGER,
    LOG_NAMES,
    NIGHT_BROKEN,
    NIGHT_FILE,
    NIGHT_LOGS,
    NIGHT_LOOKS,
    NIGHT_SUMMARY,
    NIGHT_TIMEOUT,
    NIGHT_TITLE,
    NOW_PASSES,
    QUARANTINE,
    QUARANTINE_CLOSURE,
    QUARANTINE_DIRS,
    QUARANTINE_FILES,
    QUARANTINE_RECHECK,
    RUNS_KEPT,
    RUN_OPTS,
    RUN_TAGS,
    STALE,
    STATE,
    WIDE_START,
)
from .forge import blob_bytes, gh_bytes, gh_page
from .ledger import budget_reset, job_key, ledger_down, newest_attempts, read_ledger, run_id_pick, stale_why
from .workflows import read_map, run_record, scheduled_workflows


def runs(argv, t):
    """`runs <repo> [--branch B] [--since T] [--until T]` -> (exit code, JSON or a reason)."""
    if not argv or argv[0].startswith("-") or len(argv) % 2 != 1:
        return 2, "runs <repo> [--branch B] [--since T] [--until T]"
    opts = dict(zip(argv[1::2], argv[2::2]))
    if set(opts) - RUN_OPTS:
        return 2, f"runs: unknown option {sorted(set(opts) - RUN_OPTS)[0]}"
    if len(opts) * 2 != len(argv) - 1 or any(v.startswith("--") for v in opts.values()):
        return 2, "runs: each option once, each with a value"
    forge, _, name = argv[0].rpartition(":")
    key = f"{forge or 'github'}:{name}".lower()
    try:
        since = parse_iso(opts["--since"]) if "--since" in opts else None
        until = parse_iso(opts["--until"]) if "--until" in opts else None
    except ValueError:
        return 2, "runs: --since and --until are YYYY-MM-DDTHH:MM:SSZ"
    # Case twins (a respelled repo the pass has not folded yet): the newest entry is the truth.
    entry = max((e for k, e in read_sync().items() if k.lower() == key), key=lambda e: e.get("synced_at") or "", default=None)
    if entry is None:
        return 3, f"{argv[0]} is not in the run ledger (schedules-sync repos)"
    synced = when(entry.get("synced_at"))
    if since and since < t - KEEP - STALE:
        return 1, f"runs: the ledger keeps {KEEP.days} days, --since {opts['--since']} is older"
    complete = until and synced and synced >= until  # closed before the last sync, however old that is
    if until and synced and until <= t and not complete:
        return 4, f"{argv[0]} last synced {entry.get('synced_at')}, not yet past {opts['--until']}"
    if not complete and (not synced or synced < t - STALE):
        down = ledger_down(entry, t)
        return (5, down) if down else (1, stale_why(argv[0], entry))
    last, _, _ = read_ledger(f'"repo":"{name.lower()}"')
    if last is None:
        return 1, f"no ledger at {LEDGER}"

    def wanted(r):
        c = when(r.get("created_at"))
        return (f"{r['forge']}:{r['repo']}".lower() == key
                and ("--branch" not in opts or r.get("branch") == opts["--branch"])
                and not (since and (not c or c < since)) and not (until and (not c or c > until)))

    newest = newest_attempts(r for r in last.values() if wanted(r))
    rows = sorted(newest.values(), key=lambda r: (r.get("created_at") or "", r["id"]))
    return 0, json.dumps(rows, separators=(",", ":"))


# measured: created_at less the last need's end was 0 s at p50 and 2 s at p99.9 of 80,092 jobs of
# dotfiles' tests.yml, 2026-12-16 to 12-22.
NEED_GAP = timedelta(seconds=2)


def job_graphs(name):
    """{workflow path: its jobs, each an (id, name, needs) tuple} of a GitHub repo's scheduled workflows
    on the base branch, as the sync keeps them in STATE; {} when STATE is unreadable or lacks the repo."""
    try:
        with open(STATE) as f:
            repos = json.load(f).get("repos", [])
    except (OSError, ValueError, AttributeError):
        return {}
    entry = next((r for r in repos if r.get("repo", "").lower() == name.lower()), {})
    return {w["path"]: tuple((j["id"], str(j["name"] or j["id"]), tuple(j["needs"])) for j in w["jobs"])
            for w in entry.get("workflows", [])}


@functools.cache  # a repo's runs list the same few names thousands of times
def job_id(name, graph):
    """The id of the graph's job that a run lists as `name`, None when none matches or two match as well.
    A run fills in a name's ${{ }} parts, maybe with nothing, and leaves them raw on a skipped matrix; it
    adds ` (<values>)` to a matrix job whose name has none, and ` / <job>` for a reusable workflow's. The
    name with the most literal text wins, an exact one first; one that is all expression matches nothing,
    as it would match everything."""
    found = []
    for jid, tmpl, _ in graph:
        lit = re.split(r"\$\{\{.*?\}\}", tmpl)
        if any(lit) and re.fullmatch(".*".join(map(re.escape, lit)) + r"( \(.*\))?( / .+)?", name):
            found.append((tmpl == name, sum(map(len, lit)), jid))
    top = max((f[:2] for f in found), default=None)
    ids = [f[2] for f in found if f[:2] == top]
    return ids[0] if len(ids) == 1 else None


def chain_s(jobs, graph=()):
    """Seconds of one run attempt's critical chain with every queue taken out, or None when no job
    both started and finished: each job starts once the latest of its needs ends in this queue-free
    replay, and runs for its own started_at to completed_at. GitHub creates a job as its last need
    finishes, so its needs are among the jobs that finished by its created_at: of those, the ones
    `graph` (job_graphs) names as its needs, and any the graph does not know. When the last of them
    ended more than NEED_GAP before the job was created, or there are none, the graph is not this run's
    (an older or edited one, a job inside a reusable workflow, none recorded), and every job that
    finished by then counts. That is an upper bound, never past the wall, as a job outside its needs
    that ends later in the replay can start it late. Why not that for every job: a slow rust job
    counted ahead of the fast, ui and notes jobs, which never wait on it (ar-10772). A job none
    precedes starts at its created_at, counted from the attempt's first job. A re-run's attempt lists
    the jobs it kept from the attempt before with the re-run's created_at and their old times, so a job
    that ended before it was created ran earlier: here it is done at its created_at, with no work. A
    need may be stamped a second after its dependent's creation (second-resolution times), hence the
    one second of slack."""
    needs, spans = {jid: of for jid, _, of in graph}, []
    for j in jobs:
        c, s, e = when(j.get("created_at")), when(j.get("started_at")), when(j.get("completed_at"))
        if c and s and e:
            took = 0 if e < c else max((e - s).total_seconds(), 0)
            spans.append((c, max(c, e), took, job_id(j.get("name") or "", graph)))
    if not spans:
        return None
    t0, done = min(c for c, *_ in spans), []  # done: (real end, replayed end, job id)
    for c, e, took, jid in sorted(spans, key=lambda x: x[:2]):
        before = [d for d in done if d[0] <= c + timedelta(seconds=1)]
        named = [d for d in before if d[2] is None or d[2] in needs[jid]] if jid else []
        if not named or c - max(d[0] for d in named) > NEED_GAP:
            named = before
        done.append((e, max((d[1] for d in named), default=(c - t0).total_seconds()) + took, jid))
    return round(max(end for _, end, _ in done))


def work(argv, t):
    """`work <repo> [--branch B] [--since T] [--until T]` -> (exit code, JSON or a reason): `runs`'
    finished runs, each with work_s (chain_s of its attempt's jobs) and pool_queue_s (each job on a
    self-hosted runner, started_at less created_at), both null while the job archive holds no complete
    record of that attempt. A skipped job took no runner, and one a re-run kept started before it was
    created (chain_s), so neither has a queue. Exit codes are `runs`'."""
    rc, out = runs(argv, t)
    if rc:
        return rc, out.replace("runs", "work", 1) if rc == 2 else out
    rows = [r for r in json.loads(out) if r.get("status") == "completed"]
    forge, _, name = argv[0].rpartition(":")
    # Only the lines of these runs are parsed: a repo's job lines are 8 KB each, so parsing all 30 days
    # cost seconds whatever --since said, and timed out the gate p90 rule's measure (ar-8488).
    ids = {str(r["id"]) for r in rows}
    jl, _, _ = read_ledger(f'"repo":"{name.lower()}"', JOBS_LEDGER, job_key,
                           pick=run_id_pick(ids)) if rows else ({}, 0, False)
    jl = jl or {}
    graphs = job_graphs(name) if (forge or "github") == "github" else {}
    for r in rows:
        rec = jl.get((forge or "github", name.lower(), r["id"], r["attempt"])) or {}
        jobs = rec.get("jobs") if rec.get("complete") else None
        r["work_s"] = chain_s(jobs, graphs.get(r.get("path"), ())) if jobs else None
        r["pool_queue_s"] = None if not jobs else [
            w for j in jobs if "self-hosted" in (j.get("labels") or []) and j.get("conclusion") != "skipped"
            for w in [wait_s(j.get("created_at"), j.get("started_at"))] if w is not None and w >= 0]
    return 0, json.dumps(rows, separators=(",", ":"))


def log_names(repo, run_id):
    """-> {"tag": T} or {"of": N} from one run's log zip: the TAG: or tag: its steps echo, else the
    RUN_ID: of the run a Steam upload ships. A release run that uploads its own build echoes its
    own RUN_ID, which names nothing. None when the log names neither, or two different ones."""
    seen = set()
    with zipfile.ZipFile(io.BytesIO(gh_bytes(f"repos/{repo}/actions/runs/{run_id}/logs"))) as z:
        for n in z.namelist():
            seen |= {(k.decode().upper(), v.decode()) for k, v in LOG_NAMES.findall(z.read(n))}
    seen.discard(("RUN_ID", str(run_id)))
    for k, field in (("TAG", "tag"), ("RUN_ID", "of")):
        vals = {v for kk, v in seen if kk == k}
        if len(vals) > 1:
            return None
        if vals:
            v = vals.pop()
            if field == "tag":
                return {"tag": v}
            return {"of": int(v)} if v.isdigit() else None
    return None


def run_tags(argv):
    """`run-tags <repo> <workflow path>...` -> (exit code, report): `tag_runs` over the ledger's runs
    of <repo>. Exit 1 when a log could not be read; the next call asks it again."""
    if len(argv) < 2 or argv[0].startswith("-"):
        return 2, "run-tags <repo> <workflow path>..."
    repo, paths = argv[0], set(argv[1:])
    last, _, _ = read_ledger(f'"repo":"{repo.lower()}"')
    if last is None:
        return 1, f"no ledger at {LEDGER}"
    out = []
    rc, _ = tag_runs(repo, paths, last, out)
    return rc, "\n".join(out) or "nothing to read"


def tag_runs(repo, paths, last, out, spent=lambda: False):
    """-> (exit code, whether a shared cause stopped it), its report appended to <out> as it goes.
    For each finished dispatched run of <paths> in <last> (ledger rows), newest first, whose name
    carries no tag (`... of <tag>`) and that RUN_TAGS has no line for, reads the run's log and
    appends what it names (no tag when it names none, so each log is read once). The ledger is never
    rewritten. A log not read is asked again next call; a shared cause (the REST budget) or
    `spent()` leaves the rest to the next call."""
    have, _, _ = read_ledger(None, RUN_TAGS, key=lambda r: (r["repo"].lower(), r["id"]))
    todo = sorted({r["id"] for r in last.values()
                   if r["forge"] == "github" and r["repo"].lower() == repo.lower() and r.get("path") in paths
                   and r.get("event") == "workflow_dispatch" and r.get("status") == "completed"
                   and " of " not in (r.get("workflow") or "") and (repo.lower(), r["id"]) not in (have or {})},
                  reverse=True)  # newest first: a log that never reads waits behind the new ones
    rc = 0
    if todo:
        os.makedirs(os.path.dirname(RUN_TAGS), exist_ok=True)
    for i, run_id in enumerate(todo):
        if spent():
            out.append(f"{len(todo) - i} log(s) left to the next pass")
            break
        try:
            named = log_names(repo, run_id)
        except (GhError, zipfile.BadZipFile) as e:
            out.append(f"{run_id}: log not read: {e}")
            if isinstance(e, GhShared):  # every read after it meets the same cause
                out.append(f"{len(todo) - i - 1} log(s) left to the next call")
                return rc or int(not isinstance(e, GhDeferred)), True
            rc = 1
            continue
        # A log that names nothing is kept too, with no tag, so it is read once.
        with open(RUN_TAGS, "a") as f:
            f.write(json.dumps({"repo": repo, "id": run_id, **(named or {})}, separators=(",", ":")) + "\n")
        if not named:
            out.append(f"{run_id}: the log names no tag")
        else:
            out.append(f"{run_id}: {'tag ' + named['tag'] if 'tag' in named else 'uploads run ' + str(named['of'])}")
    return rc, False


def release_paths(pmap, repo):
    """The workflow files whose runs release <repo> (owner/name), from each project-map tracker
    with that GitHub slug: its `buildWorkflows`, and each `deployWorkflows` file mapped to targets
    (a string value says why the file deploys nothing), as release-legacy-archive reads them."""
    out = set()
    for t in (pmap.get("trackers") or {}).values():
        if isinstance(t, dict) and str(t.get("github") or "").lower() == repo.lower():
            out.update(p for p in t.get("buildWorkflows") or [] if isinstance(p, str))
            out.update(p for p, v in (t.get("deployWorkflows") or {}).items() if isinstance(v, list))
    return out


def after_ledger(repos, last, t, spent):
    """The pass's reads once every repo's runs are in the ledger, within what is left of its budget:
    the quarantine lanes, then the run tags (a run this pass finished is read now)."""
    quarantine_pass(repos, last, t, spent)
    run_tags_pass(repos, last, spent)


def run_tags_pass(repos, last, spent=lambda: False):
    """The pass's caller of `tag_runs` (ar-8054): each GitHub repo of the list with release
    workflows (`release_paths`) gets the tags of its new untagged dispatched runs, so a re-send
    joins its release page. A run named with its tag is never read, so a pass reads few logs; once
    `spent()` (the pass budget) or a shared cause stops one repo, the rest wait. A failure is
    printed and never fails the pass."""
    try:
        pmap = read_map()
    except OSError as e:
        print(f"schedules-sync: run tags: {e}", file=sys.stderr)
        return
    for forge, repo, _, _ in repos:
        if forge != "github" or spent():
            continue
        out, shared = [], False
        try:
            paths = release_paths(pmap, repo)
            if paths:
                _, shared = tag_runs(repo, paths, last, out, spent)
        except Exception as e:  # the run facts are written; the logs are asked again next pass
            out.append(f"not read: {getattr(e, 'detail', e)}")
        for line in out:
            print(f"schedules-sync: {repo} run tags: {line}", file=sys.stderr)
        if shared:
            return


def failed_jobs(repo, run, old, jobs_last):
    """Names of the failed jobs of a failed run, from the job archive; reused from the last pass
    for the same attempt. None (unknown) until the archive has that attempt whole."""
    if run["conclusion"] not in FAILED:
        return []
    rec = jobs_last.get(("github", repo.lower(), run["id"], run["attempt"]))
    if rec and rec.get("complete"):
        return [j["name"] for j in rec["jobs"] if j.get("conclusion") in FAILED]
    if (old and old.get("attempt") == run["attempt"] and old.get("conclusion") == run["conclusion"]
            and old.get("failed_jobs") is not None):
        return old["failed_jobs"]
    return None


def night_set(repo, base, prev, t):
    """{"night": the nightly.json entry, or "night_absent": when it was last found missing} for the
    state entry. Asked conditionally on the last ETag and decoded only when its blob sha moves; a
    repo with no file is asked again after QUARANTINE_RECHECK, like one with no quarantine."""
    prev = prev or {}
    old, absent = prev.get("night"), when(prev.get("night_absent"))
    read = old if old and "needs" in old else None  # one stored before `needs` was read is read whole again
    if absent and t - absent < QUARANTINE_RECHECK:
        return {"night_absent": prev["night_absent"]}
    try:
        got, etag = gh_page(f"repos/{repo}/contents/{NIGHT_FILE}?ref={base}", (read or {}).get("etag"), missing={})
    except GhError as e:  # an optional file: a failed read keeps the last set and names the miss
        print(f"schedules-sync: {NIGHT_FILE} of {repo}: {e.detail}", file=sys.stderr)
        kept = {"night": dict(old, error=str(e))} if old else {}
        return kept or ({"night_absent": prev["night_absent"]} if absent else {})
    if got is None or (read and isinstance(got, dict) and got.get("sha") == read.get("sha")):
        # Unchanged since the last pass: a read error from an earlier pass clears, a broken file's stays.
        kept = {k: v for k, v in old.items() if k != "error" or v == NIGHT_BROKEN}
        return {"night": dict(kept, etag=etag or old.get("etag"))}
    if not isinstance(got, dict) or not got.get("sha"):
        return {"night_absent": iso(t)}
    try:
        doc = json.loads(base64.b64decode(got.get("content", "")))
        doc = doc if isinstance(doc, dict) else None
    except ValueError:
        doc = None
    if doc is None:  # a broken file is shown as one, never read as an empty night
        return {"night": {"night": {}, "wide": {}, "held": {}, "needs": {}, "sha": got["sha"], "etag": etag, "error": NIGHT_BROKEN}}
    pick = lambda k: {f: str(n) for f, n in (doc.get(k) or {}).items()} if isinstance(doc.get(k), dict) else {}
    # The file's tiers are core and extended; the state keeps them as night and held, which the hub's Pipelines view reads.
    return {"night": {"night": pick("core"), "wide": pick("wide"), "held": pick("extended"),
                      "needs": pick("needs"), "sha": got["sha"], "etag": etag}}


def sync_repo(repo, base, prev, t, sched, jobs_last):
    """The state entry of one repo; `sched` is this pass's new scheduled runs."""
    workflows, unscheduled = scheduled_workflows(repo, base, prev)
    paths = {w["path"] for w in workflows}
    old_runs = {r["id"]: (w["path"], r) for w in (prev or {}).get("workflows", []) for r in w.get("runs", [])}
    merged = {rid: pr for rid, pr in old_runs.items() if pr[0] in paths}
    for raw in sched:
        if raw.get("path") in paths:
            merged[raw["id"]] = (raw["path"], run_record(raw))
    for w in workflows:
        mine = [r for p, r in merged.values() if p == w["path"]]
        w["runs"] = sorted(mine, key=lambda r: (r.get("created_at") or "", r["id"]), reverse=True)[:RUNS_KEPT]
        for r in w["runs"]:  # only the kept runs are asked about
            r["failed_jobs"] = failed_jobs(repo, r, old_runs.get(r["id"], (None, None))[1], jobs_last)
    return {"repo": repo, "base": base, "synced_at": iso(t), "error": None,
            "workflows": workflows, "unscheduled": unscheduled, **night_set(repo, base, prev, t)}


def quarantine_report(repo, base, old, t):
    """(report, etags, files) of `repo`'s quarantine on `base`: its own `quarantine.py report
    --json` over its quarantine.txt, both read through gh with the reader's import closure and the
    rest of the list's directory, kept beside QUARANTINE at their repo paths, one conditional
    listing per QUARANTINE_DIRS entry, so a pass where every listing is unchanged (a 304, free)
    asks for nothing more. None for no quarantine."""
    root = os.path.join(os.path.dirname(QUARANTINE), "quarantine", *repo.split("/"))
    # Etags taken under another closure rule answer 304 to a listing that holds a file this rule adds: list again.
    etags = dict(old.get("etags") or {}) if old.get("closure") == QUARANTINE_CLOSURE else {}
    cached = dict(old.get("files") or {})  # {repo path: the sha its cache file holds}
    # a lane from before the repo paths kept bare names: drop them
    files = {p: s for p, s in cached.items() if os.path.dirname(p) in QUARANTINE_DIRS}
    fetch = functools.partial(cached_blob, repo, root, cached)
    today = t.astimezone().date().isoformat()
    changed = False
    for d in QUARANTINE_DIRS:
        listing, etag = gh_page(f"repos/{repo}/contents/{d}?ref={base}", etags.get(d), missing=[])
        if listing is None:  # unchanged since the last pass
            continue
        changed, etags[d] = True, etag
        shas = {f"{d}/{f.get('name')}": f.get("sha") for f in listing if isinstance(f, dict) and f.get("type") == "file" and f.get("sha")}
        if not all(shas.get(p) for p in QUARANTINE_FILES if os.path.dirname(p) == d):
            return None, None, {}
        files = {p: s for p, s in files.items() if os.path.dirname(p) != d}
        if d == os.path.dirname(QUARANTINE_FILES[0]):
            files.update({p: shas[p] for p in import_closure(QUARANTINE_FILES[0], shas, lambda p: fetch(p, shas[p]))})
        else:
            files.update(shas)
    if not changed and (old.get("report") or {}).get("today") == today:
        return old["report"], etags, files  # same files, same day: the same report
    for path, sha in files.items():
        fetch(path, sha)
    for d in QUARANTINE_DIRS:  # a file the base dropped is never imported or read from the cache
        cache = os.path.join(root, d)
        for name in os.listdir(cache) if os.path.isdir(cache) else []:
            if f"{d}/{name}" not in files and os.path.isfile(os.path.join(cache, name)):
                os.remove(os.path.join(cache, name))
    # -E -s, not -I: -I also drops the script's own directory, which holds only `files`, from sys.path
    p = subprocess.run([sys.executable, "-E", "-s", os.path.join(root, QUARANTINE_FILES[0]), "report", "--json",
                        "--today", today, "--file", os.path.join(root, QUARANTINE_FILES[1])],
                       capture_output=True, text=True, timeout=GH_CALL_TIMEOUT_S, cwd=root)
    try:
        report = json.loads(p.stdout) if p.returncode == 0 else None
    except ValueError:
        report = None
    if not isinstance(report, dict):
        why = (p.stderr or p.stdout).strip().splitlines()
        raise GhError(f"quarantine.py report: {why[-1] if why else f'exit {p.returncode}'}")
    return report, etags, files


def cached_blob(repo, root, cached, path, sha):
    """`path`'s bytes at `sha` from the cache under `root`, read through gh and written there only
    when `cached` ({repo path: the sha its cache file holds}, updated here) lacks that sha."""
    dest = os.path.join(root, path)
    if cached.get(path) == sha and os.path.isfile(dest):
        with open(dest, "rb") as f:
            return f.read()
    data = blob_bytes(repo, sha)
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    with open(dest, "wb") as f:
        f.write(data)
    cached[path] = sha
    return data


def import_closure(start, listing, read):
    """`start` and the modules beside it that it imports at any depth: each `import x` or
    `from x import ...`, at top level or in a function, naming an x.py in its directory's `listing`
    ({repo path: sha}), plus each non-.py file of `listing` one of them names by a bare string literal (the
    playground's playmode_dirs.py opens playmode-dirs.txt beside itself, ar-9503). Read by ast,
    never run; a module that does not parse imports nothing here, and running it names its fault."""
    d = os.path.dirname(start)
    todo, seen = [start], set()
    while todo:
        path = todo.pop()
        if path in seen or path not in listing:
            continue
        seen.add(path)
        try:
            tree = ast.parse(read(path))
        except (SyntaxError, ValueError, RecursionError):
            continue
        for node in ast.walk(tree):
            if isinstance(node, ast.Constant) and isinstance(node.value, str) and f"{d}/{node.value}" in listing:
                if not node.value.endswith(".py"):
                    seen.add(f"{d}/{node.value}")
                continue
            if isinstance(node, ast.Import):
                names = [a.name for a in node.names]
            elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
                names = [node.module]
            else:
                continue
            todo += [f"{d}/{n.split('.')[0]}.py" for n in names]
    return seen


def store_of(repo):
    """(clone, lister path) of a repo whose project-map tracker declares an `artifactStore` (a path
    inside the tracker's clone, the `paths` entry naming it), else None."""
    pmap = read_map()
    for name, t in (pmap.get("trackers") or {}).items():
        if isinstance(t, dict) and t.get("artifactStore") and str(t.get("github") or "").lower() == repo.lower():
            clone = next((p for p, n in (pmap.get("paths") or {}).items() if n == name), None)
            rel = t["artifactStore"]
            if not clone or os.path.isabs(rel) or ".." in rel.split("/"):
                raise GhError(f"{repo}: artifactStore {rel}: needs a path inside a clone listed in `paths`")
            return clone, os.path.join(clone, rel)
    return None


def store_call(repo, script, *args):
    p = subprocess.run(["env", f"GITHUB_REPOSITORY={repo}", "python3", script, *args],
                       capture_output=True, text=True, timeout=GH_CALL_TIMEOUT_S)
    if p.returncode != 0:
        why = (p.stderr or p.stdout).strip().splitlines()
        raise GhError(f"artifact store {args[0]}: {why[-1] if why else f'exit {p.returncode}'}")
    return p.stdout


def artifact_files(repo, art):
    """[(member path, bytes)] of one artifact, from its tar in the home store."""
    with tempfile.TemporaryDirectory() as d:
        store_call(repo, art["store"], "get", art["name"], "--run", str(art["run"]), "--dir", d)
        out = []
        for root, _, names in os.walk(d):
            for n in names:
                full = os.path.join(root, n)
                with open(full, "rb") as f:
                    out.append((os.path.relpath(full, d), f.read()))
        return out


def run_artifacts(repo, run_id):
    """The live artifacts of one run in the home store, through the repo's `artifactStore` lister.
    A repo that declares none has none to read: GitHub holds no test artifacts since
    unity-core-playground #3063 (gh-artifacts-nas P4)."""
    store = store_of(repo)
    if not store:
        return []
    script = store[1]
    lines = (l.split() for l in store_call(repo, script, "ls", "", "--run", str(run_id)).splitlines())
    return [{"name": f[0], "store": script, "run": run_id} for f in lines if len(f) == 4]


def night_counts(repo, run, arts):
    """The nightly's KNOWN count (summary.txt's "N known red", every class's line summed), its
    quarantined tests that passed (results.py's "known red now passes" lines in the suite
    output) and those that failed (its "KNOWN <name> (<s>s)" lines); a test seen twice, in a
    batch and alone, counts once. A quarantined test in neither list did not run."""
    summary = next(a for a in arts if a.get("name") == NIGHT_SUMMARY)
    text = "".join(b.decode("utf-8", "replace") for n, b in artifact_files(repo, summary) if n.endswith("summary.txt"))
    passing, known, logs = set(), set(), 0
    for a in arts:
        if not str(a.get("name", "")).startswith(NIGHT_LOGS):
            continue
        logs += 1
        for n, b in artifact_files(repo, a):
            if n.endswith(".txt"):
                out = b.decode("utf-8", "replace")
                passing.update(m.strip() for m in NOW_PASSES.findall(out))
                known.update(m.strip() for m in KNOWN_FAILS.findall(out))
    return {"run_id": run["id"], "attempt": run["attempt"], "url": run.get("url"), "sha": run.get("sha"),
            "created_at": run.get("created_at"), "conclusion": run.get("conclusion"),
            "known": sum(int(m) for m in KNOWN_RED.findall(text)),
            "now_passing": len(passing) if logs else None, "now_passing_tests": sorted(passing),
            "known_tests": sorted(known), "logs": logs}


def last_nightly(repo, base, runs_last, old):
    """(nightly, no_summary): the newest finished `Tests (all)` run on base that uploaded its
    summary, read once per run attempt; `no_summary` keys the newer ones that did not (a skipped
    night, a shard that never reported), so they are asked once."""
    newest = newest_attempts(r for r in runs_last.values()
                             if r.get("forge") == "github" and r.get("repo") == repo and r.get("branch") == base
                             and r.get("title") == NIGHT_TITLE and r.get("status") == "completed"
                             and r.get("conclusion") not in ("cancelled", "skipped"))
    runs = sorted(newest.values(), key=lambda r: (r.get("created_at") or "", r["id"]), reverse=True)
    had, skip, no_summary = old.get("nightly"), set(old.get("no_summary") or []), []
    store = store_of(repo)
    if store and not os.path.isdir(store[0]):
        return had, sorted(skip)  # no clone here (a worker): nothing to read, no run judged
    for r in runs[:NIGHT_LOOKS]:
        key = f"{r['id']}:{r['attempt']}"
        if had and (had.get("run_id"), had.get("attempt")) == (r["id"], r["attempt"]):
            return had, no_summary
        if key in skip:
            no_summary.append(key)
            continue
        arts = run_artifacts(repo, r["id"])
        if any(a.get("name") == NIGHT_SUMMARY for a in arts):
            return night_counts(repo, r, arts), no_summary
        no_summary.append(key)
    return had, no_summary


def quarantine_pass(repos, runs_last, t, spent=lambda: False):
    """Write QUARANTINE: one lane per GitHub repo whose base has a quarantine, each with its
    report and its last nightly's counts. A lane whose read fails keeps its last good numbers with
    `error` set, as sync.json does for a repo; a failure here never fails the pass. Once `spent()`
    (the pass budget), the lanes left keep what they had and are read next pass."""
    try:
        with open(QUARANTINE) as f:
            prev = json.load(f)
    except (OSError, ValueError):
        prev = {}
    lanes = {l["repo"]: l for l in prev.get("repos") or [] if isinstance(l, dict) and "repo" in l}
    absent = {r: a for r, a in (prev.get("absent") or {}).items() if isinstance(a, str)}
    out, gone = [], {}
    for forge, repo, base, _ in repos:
        if forge != "github":
            continue
        old = lanes.get(repo) or {}
        if spent():
            if old:
                out.append(old)
            elif repo in absent:
                gone[repo] = absent[repo]
            continue
        if not old and repo in absent and (when(absent[repo]) or t) > t - QUARANTINE_RECHECK:
            gone[repo] = absent[repo]
            continue
        lane = {**old, "repo": repo, "base": base}
        try:
            report, etags, files = quarantine_report(repo, base, old, t)
            if report is None:
                gone[repo] = iso(t)
                continue
            lane.update(report=report, etags=etags, files=files, closure=QUARANTINE_CLOSURE)
            lane["nightly"], lane["no_summary"] = last_nightly(repo, base, runs_last, old)
            lane.update(synced_at=iso(t), error=None)
        except Exception as e:  # any failure stays on its lane: the run facts above are written
            print(f"schedules-sync: {repo} quarantine: {getattr(e, 'detail', e)}", file=sys.stderr)
            if "report" not in lane:
                continue  # not yet known to have a quarantine: asked again next pass, not drawn
            lane["error"] = str(e)
        out.append(lane)
    try:
        write_json(QUARANTINE, {"generated_at": iso(t), "repos": out, "absent": gone})
    except OSError as e:
        print(f"schedules-sync: {QUARANTINE}: {e}", file=sys.stderr)


def title_pick(repo, titles):
    """-> a read_ledger pick for the lines of <repo> (lowercase owner/name) naming one of <titles> (a
    run title, or a `needs` workflow file, which the row's path holds): each as the ledger writer
    escapes it, and raw for a row another writer left unescaped. pending parses only these, a superset
    of the rows it judges: parsing every run of the repo cost each agent-queue list holding a nightly:
    item 0.27 CPU-s, 0.35 on razer-laptop (ar-9436)."""
    needles = {json.dumps(t, ensure_ascii=a)[1:-1] for t in titles if isinstance(t, str) and t for a in (True, False)}
    repo_tag = f'"repo":"{repo}"'
    return lambda line: any(n in line for n in needles) and repo_tag in line.lower()


def wide_waits(wide, needs, full, runs_of, going, since, core_end, t):
    """-> what the wide step of the night set still waits for. A member's run is its newest since
    `since`, that pass's first core run; one with none waits WIDE_START past `core_end`. night.sh
    dispatches a member `needs` pairs with a workflow file once that file's run ends, so it waits
    while the needed run is going and WIDE_START past its end. A needed run counts only when it
    started before the hold would have released, never a later one or re-run by hand."""
    began = lambda r: parse_iso(r.get("started_at") or r["created_at"])  # a re-run keeps its created_at
    out = []
    for wf, title in sorted(wide.items()):
        mine = [r for r in runs_of(wf, title) if parse_iso(r["created_at"]) >= since]
        if mine:
            if going(mine[-1]):
                out.append(f"{wf} running")
            continue
        need, after, building = needs.get(wf), core_end, False
        # By start, so each needed run that counts moves the window for the next.
        for r in sorted((r for r in full if os.path.basename(r.get("path") or "") == need), key=began):
            if began(r) < after + WIDE_START:
                building = building or going(r)
                after = max(after, parse_iso(r.get("ended_at") or r["created_at"]))
        if building:
            out.append(f"{wf} waits on {need}")
        elif t < after + WIDE_START:
            out.append(f"{wf} not started")
    return out


def pending(name, t, day=None):
    """-> what a nightly:<name> hold still waits for, empty when it releases. It waits only on the
    repo's night set (NIGHT_FILE), never on a cron like drop-closed-gates.yml: its `night` (core)
    workflows, then its `wide` ones, which night.sh starts once every core run has finished. Each is
    judged by its full runs on the base in the run ledger, matched by the set's full-run title, as a
    PR's run of the same file is not the night. A core member's run is its newest one, or with `day`
    (a local date) its newest created that day; one with none that day waits until the day is over,
    then releases, as a night night.sh skipped (already passed) or never started is the nightly
    watch's to report. Once every core run has finished, wide_waits() judges the wide ones. An
    unfinished run holds until NIGHT_TIMEOUT past its start. No night set holds and names it."""
    try:
        with open(STATE) as f:
            repos = json.load(f).get("repos", [])
    except (OSError, ValueError, AttributeError):
        return ["no schedules state"]
    entry = next((r for r in repos if name in (r.get("repo"), r.get("repo", "").split("/")[-1])), None)
    if not entry:
        return [f"{name} not in the schedules state"]
    if not entry.get("synced_at") or t - parse_iso(entry["synced_at"]) > STALE:
        return [f"schedules state for {name} stale since {entry.get('synced_at')}"]
    night = entry.get("night") or {}
    core, wide, needs = (night.get(k) or {} for k in ("night", "wide", "needs"))
    if night.get("error"):
        return [f"no night set for {name}: {NIGHT_FILE} unreadable ({night['error'].removeprefix(NIGHT_FILE + ': ')})"]
    if not core:
        return [f"no night set for {name} ({NIGHT_FILE} names no night workflow)" if night else f"no night set for {name} (no {NIGHT_FILE})"]
    repo = entry["repo"].lower()
    last, _, _ = read_ledger(pick=title_pick(repo, [*core.values(), *wide.values(), *needs.values()]))
    if last is None:
        return [f"no run ledger at {LEDGER}"]
    full = sorted((r for r in newest_attempts(last.values()).values() if r.get("forge") == "github"
                   and r.get("repo", "").lower() == repo and r.get("branch") == entry.get("base")
                   and r.get("created_at") and parse_iso(r["created_at"]) <= t),
                  key=lambda r: (r["created_at"], r["id"]))
    runs_of = lambda wf, title: [r for r in full if os.path.basename(r.get("path") or "") == wf and r.get("workflow") == title]
    going = lambda r: r.get("status") != "completed" and t < parse_iso(r["created_at"]) + NIGHT_TIMEOUT
    if day:  # local time; naive datetimes are local
        start = datetime(day.year, day.month, day.day).astimezone(timezone.utc)
        end = (datetime(day.year, day.month, day.day) + timedelta(days=1)).astimezone(timezone.utc)
    out, picked = [], []
    for wf, title in sorted(core.items()):
        mine = [r for r in runs_of(wf, title) if not day or start <= parse_iso(r["created_at"]) < end]
        if mine:
            picked.append(mine[-1])
            if going(mine[-1]):
                out.append(f"{wf} running")
        elif not day:
            out.append(f"{wf} has no full run ({title}) in the ledger")
        elif t < end:
            out.append(f"{wf} not started")
    if out or not picked or not wide:
        return out  # the wide step starts only once the core one has finished
    since = min(parse_iso(r["created_at"]) for r in picked)
    core_end = max(parse_iso(r.get("ended_at") or r["created_at"]) for r in picked)
    return wide_waits(wide, needs, full, runs_of, going, since, core_end, t)


def oldest_open(last):
    """-> {(forge, repo): the oldest run the ledger still has open}."""
    opened = {}
    for r in last.values():
        c = when(r.get("created_at")) if r.get("status") != "completed" else None
        if c:
            k = (r["forge"], r["repo"])
            opened[k] = min(opened.get(k, c), c)
    return opened


def repo_failed(e, entry):
    """Record a repo's GhError on its sync entry -> the reset time of a budget error, if it has one."""
    entry["error"] = str(e)
    if isinstance(e, GhShared):
        entry["error_shared"] = e.kind
    else:
        entry.pop("error_shared", None)
    reset = budget_reset() if getattr(e, "kind", None) == "budget" else None
    if reset:
        entry["error_reset"] = reset
    else:
        entry.pop("error_reset", None)
