"""schedules-sync, the run ledger and job archive: read, write, feed import, attempts, jobs, and the `jobs` and `job-log` commands.

A part of .local/bin/schedules-sync, which keeps `main` and the usage text; a part imports the ones below it, never above.
"""

import json
import os
import re
import subprocess
import sys
import zlib
from collections.abc import Sequence
from datetime import datetime, timedelta, timezone

from .base import GhError, iso, job_record, older, parse_iso, read_sync, when
from .config import (
    ATTEMPT_READS,
    FEED,
    FEED_LIMIT,
    FEED_PAGES,
    GAP_CALLS,
    GAP_MIN_SLICE,
    GH_BUDGET,
    GH_CALL_TIMEOUT_S,
    JOBS_KEEP,
    JOBS_LATE,
    JOBS_LATE_MIN,
    JOBS_LATE_SHARE,
    JOBS_LEDGER,
    JOBS_PAGE,
    KEEP,
    KUBECTL,
    LEDGER,
    LIST_PAGES,
    OVERLAP,
    PROJECT_MAP,
    STALE,
)
from .forge import gh
from .forgejo import FjGone, fj_public, fj_web
from .workflows import read_map

# A job archive reader's raw-line pick (pr_checks, work): every run id a line names, nested ones too, so the pick is a superset.
RUN_ID_RE = re.compile(r'"run_id":\s*"?(\d+)')


# The first created_at of a job archive line is its run's: job_record writes it before the jobs (ar-12506).
CREATED_RE = re.compile(r'"created_at":\s*(?:"([^"]*)"|null)')


def since_pick(since):
    """-> read_jobs' pick for the job archive lines of runs created at or after <since>: a line whose run
    time is missing or unreadable is kept, as `jobs` keeps it."""
    def pick(line):
        m = CREATED_RE.search(line)
        t = when(m.group(1)) if m else None
        return t is None or t >= since
    return pick


def run_id_pick(ids):
    """-> read_jobs' pick for the job archive lines of the runs in <ids> (str run ids)."""
    return lambda line: any(i in ids for i in RUN_ID_RE.findall(line))


class Packed(Sequence):
    """A job record's `jobs` list held zlib-packed: the sync pass keeps the whole 90-day archive in
    memory, and parsed it held 2.2 GB at 74k records (Python objects, not the 690 MB file) and was the
    process the kernel killed when the user slice ran out (ar-9664); packed it is under 200 MB. A read
    unpacks a fresh copy, so a caller that edits jobs stores them back; it compares equal to the list
    it holds, and write_ledger writes that list."""

    __slots__ = ("_z", "_n")

    def __init__(self, items):
        self._z, self._n = zlib.compress(json.dumps(items, separators=(",", ":")).encode(), 1), len(items)

    def __len__(self):
        return self._n

    def __iter__(self):
        return iter(json.loads(zlib.decompress(self._z)))

    def __getitem__(self, i):
        return list(self)[i]

    def __eq__(self, other):
        if not isinstance(other, (list, Packed)):
            return NotImplemented
        return len(other) == self._n and list(self) == list(other)

    __hash__ = None


def pack(rec):
    """-> the job record `rec` with its jobs Packed, in place."""
    if rec.get("jobs"):
        rec["jobs"] = Packed(rec["jobs"])
    return rec


def _unpacked(o):
    if isinstance(o, Packed):
        return list(o)
    raise TypeError(f"{type(o).__name__} is not JSON serializable")


def run_key(r):
    return (r["forge"], r["repo"], r["id"], r["attempt"])


def job_key(r):
    return (r["forge"], r["repo"].lower(), r["run_id"], r["attempt"])  # GitHub names are case-blind


def repo_run_costs(classes, last, rows, forge, repo, jlast):
    """-> the run rows of one repo to write, each with its cost from the job records as they stand now:
    this pass's `rows` over the ledger's `last`, so an older run whose jobs just landed is priced too."""
    of_repo = lambda r: (r["forge"], r["repo"].lower()) == (forge, repo.lower())  # GitHub names are case-blind
    mine = {run_key(r): r for r in last.values() if of_repo(r)}
    mine.update({run_key(r): r for r in rows})
    return classes.price_runs(mine.values(), jlast, job_key)


def read_ledger(repo=None, path=None, key=run_key, stale=None, pick=None):
    """-> ({key: last row}, rows read, whether the file ends mid-line); None for no ledger. With
    <repo> (owner/name) only lines naming it are parsed: a reader of one repo skips the rest. With
    <pick> (raw line -> bool, a superset of the rows wanted) a line it refuses is not parsed either:
    the parse is the cost (a repo's job archive lines are 8 KB each, ar-7540), the caller still
    filters the rows it gets.
    The run ledger by default, never the job archive (`read_jobs`). With a list in
    <stale> (the PR store), a key keeps its newest row by updated_at (`older`) and the key of each
    older row that follows it is added to the list: store-sync merges *.jsonl as a union, which puts a
    peer's older OPEN rows after the MERGED row (dotfiles#3104, #3271, #3377, #3387; ar-5949)."""
    if path == JOBS_LEDGER:
        raise ValueError("the job archive is read by read_jobs, which takes a reducer")
    return _read_rows(path or LEDGER, key, repo, pick, stale=stale)


def read_jobs(reduce, repo=None, pick=None):
    """The one read of the job archive -> read_ledger's three, each row held as <reduce> (row -> what
    the caller keeps) returns it: `pack` for the whole record, else only the facts asked for. It has no
    default: the archive is 2 GB, and a reader that holds it parsed is killed at its memory cap
    (ar-9664, ar-12946, ar-13088). <repo> and <pick> are read_ledger's."""
    return _read_rows(JOBS_LEDGER, job_key, repo, pick, reduce=reduce)


def _read_rows(path, key, repo, pick, stale=None, reduce=None):
    """read_ledger and read_jobs, one line at a time."""
    try:
        f = open(path)
    except OSError:
        return None, 0, False
    last, n, line = {}, 0, ""
    with f:
        for line in f:
            if repo and repo not in line.lower():
                continue
            if pick and not pick(line):
                continue
            try:
                r = json.loads(line)
                k = key(r)
                n += 1
                if stale is not None and k in last and older(r, last[k]):
                    stale.append(k)
                    continue
            except (ValueError, KeyError, TypeError):
                continue  # a torn last line, or not a row
            last[k] = reduce(r) if reduce else r  # outside the try: a fault in reduce stops the read, it never drops a row
    return last, n, bool(line) and not line.endswith("\n")


def read_archive(classes, last):
    """The job archive for the sync pass, each row reclassified against the run ledger `last` and
    packed as it is read, so the archive is never held parsed whole (ar-9664) -> (rows by job key or
    None, rows read, whether the file ends mid-line, whether any row of either ledger changed under
    the rules `classes`: both files are then rewritten whole once)."""
    redo, by = classes.reclass_runs(last, job_key)
    dirty = {}  # job key -> whether its row changed; a later line of a key replaces an earlier one, as in the archive

    def reclassed(j):
        dirty[job_key(j)] = classes.reclass_job(j, by, job_key)
        return pack(j)

    jlast, jn, jtorn = read_jobs(reclassed)
    redo = classes.restamp_runs(last, jlast or {}, job_key) | redo | any(dirty.values())
    return jlast, jn, jtorn, redo


def write_ledger(last, n, torn, rows, t, path=None, key=run_key, keep=KEEP, rewrite=False):
    """Append the rows that changed since their key's last row. Rewrite instead, through a tmp
    file, when a run has aged past `keep` (None keeps every key), superseded rows outnumber live ones,
    or `rewrite` (a key's last line is not the row `last` holds). -> the rows the
    file now holds; `last` is left holding only the live runs."""
    path = path or LEDGER
    changed = []
    for r in rows:
        if last.get(key(r)) != r:
            last[key(r)] = r
            changed.append(r)
    live = dict(last) if keep is None else {k: r for k, r in last.items() if (when(r.get("created_at")) or t) >= t - keep}
    os.makedirs(os.path.dirname(path), exist_ok=True)
    line = lambda r: json.dumps(r, separators=(",", ":"), default=_unpacked) + "\n"
    if rewrite or len(live) < len(last) or n + len(changed) - len(live) > len(live):
        tmp = f"{path}.{os.getpid()}"
        with open(tmp, "w") as f:
            f.writelines(line(r) for r in sorted(live.values(), key=lambda r: (r.get("created_at") or "", key(r))))
        os.replace(tmp, path)
        for k in set(last) - set(live):
            del last[k]
        return len(live)
    else:  # opened even with nothing to add: an ETag in sync.json is only trusted beside a ledger
        with open(path, "a") as f:
            f.write(("\n" if torn else "") + "".join(line(r) for r in changed))
    return n + len(changed)


def refile_moved(current, last, jlast):
    """Refile the GitHub rows of a moved repo under its current slug, in the run ledger `last` and the
    job archive `jlast`, in place -> {old slug: new slug}. A row keeps the slug its repo had when it
    was written, so after a move every reader by slug missed the repo's earlier runs and jobs. A slug
    outside `current` (the GitHub repos the pass reads), in any case, has moved to the one current slug
    the ledger lists any of its run ids under: GitHub run ids are unique across repos, and a pass lists
    a moved repo's runs under its new slug, so the move is seen on the pass after the first one that
    wrote a row under it. A row the current slug already holds is kept over its old twin, unless only
    the old one is a complete job record. Only these two files are refiled: other state keyed by slug
    (sync.json, the PR store) is per-repo state a pass rebuilds or prunes."""
    now = {r.lower() for r in current}
    owner = {r["id"]: r["repo"] for r in last.values() if r["forge"] == "github" and r["repo"].lower() in now}
    to = {}
    for r in [*last.values(), *jlast.values()]:
        rid = r.get("id", r.get("run_id"))
        if r["forge"] == "github" and r["repo"].lower() not in now and rid in owner:
            to.setdefault(r["repo"].lower(), set()).add(owner[rid])
    moved = {old: new.pop() for old, new in to.items() if len(new) == 1}  # two would be no rename: leave it
    done = {}
    for rows, key in ((last, run_key), (jlast, job_key)):
        for k, r in [(k, r) for k, r in rows.items() if r["forge"] == "github" and r["repo"].lower() in moved]:
            del rows[k]
            nr = {**r, "repo": moved[r["repo"].lower()]}
            had = rows.get(key(nr))
            if had is None or nr.get("complete") and not had.get("complete"):
                rows[key(nr)] = nr
            done[r["repo"]] = nr["repo"]
    return done


def refile_written(current, last, n, torn, jlast, jn, jtorn, t):
    """refile_moved, then, once per move, both files rewritten whole, the archive first (a crash re-reads
    the ledger) -> (n, torn, jn, jtorn), write_ledger's counts and torn flags for each."""
    moved = refile_moved(current, last, jlast)
    if moved:
        jn, jtorn = write_ledger(jlast, jn, jtorn, [], t, JOBS_LEDGER, job_key, JOBS_KEEP, rewrite=True), False
        n, torn = write_ledger(last, n, torn, [], t, rewrite=True), False
        print("schedules-sync: refiled " + ", ".join(f"{o} under {m}" for o, m in sorted(moved.items())), file=sys.stderr)
    return n, torn, jn, jtorn


def feed_get(cursor):
    path = f"{FEED}?cursor={cursor}&limit={FEED_LIMIT}"
    try:
        p = subprocess.run([KUBECTL, "get", "--raw", path], capture_output=True, text=True, timeout=GH_CALL_TIMEOUT_S)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise GhError(f"exporter feed: {e}")
    try:
        if p.returncode == 0:
            return json.loads(p.stdout)
    except ValueError:
        pass
    raise GhError(f"exporter feed: {(p.stderr or p.stdout).strip()[:160] or 'no answer'}")


def import_feed(entry, t):
    """The exporter's records since entry's cursor -> (job records, {lowered repo: [GitHub run]}). `entry` (sync.json "exporter")
    keeps the cursor, the epoch it belongs to and the repos the exporter collects for; a new
    epoch (the exporter restarted) reads its window from 0. A failure keeps the last cursor and
    repos and sets error: those repos' runs then wait as pending, never read from GitHub here."""
    cursor = entry.get("cursor", 0) if entry.get("epoch") else 0
    out, runs = [], {}
    try:
        for _ in range(FEED_PAGES):
            d = feed_get(cursor)
            if d.get("epoch") != entry.get("epoch") and cursor:
                entry["epoch"], cursor = d.get("epoch"), 0
                continue
            for r in d.get("records", []):
                run = r.get("run") or {}
                out.append(job_record(r["forge"], r["repo"], r["run_id"], r["attempt"], run.get("created_at"),
                                      "exporter", bool(r.get("complete")), r.get("jobs", []), t))
            for r in d.get("runs", []):
                if r.get("repo") and r.get("run"):
                    runs.setdefault(r["repo"].lower(), []).append(r["run"])
            cursor = d.get("next", cursor)
            entry.update(epoch=d.get("epoch"), cursor=cursor, repos=d.get("repos", []),
                         forgejo_repos=d.get("forgejo_repos", entry.get("forgejo_repos", [])), window_secs=d.get("window_secs", 86400))
            if not d.get("more"):
                break
        entry.update(synced_at=iso(t), error=None)
    except GhError as e:
        print(f"schedules-sync: {e.detail}", file=sys.stderr)
        entry["error"] = str(e)
    return out, runs


def stale_open(repo, last, fed, exporter, t):
    """An exporter repo's runs the ledger holds open since before the feed's window: the feed only
    serves a run whose state moved in its window, so this is how such a run closes. Only each run's
    newest attempt counts (a rerun's older one is history), and the reads are batched per repo: one
    actions/runs?status=<s> listing per status those runs hold, paged until it has them all. A run
    still listed costs nothing more; only one that left its status (or holds none) is read by id.
    A rerun's older attempt held open has ended (GitHub reruns only a finished run), but no listing
    or feed serves it again, so it is read once from its attempt, newest first, at most
    ATTEMPT_READS a pass, and closes (ar-4126); one GitHub no longer has closes as gone_attempt. A run
    GitHub no longer has is otherwise left as it is.
    `fed` is the (id, attempt) of each run the feed served this pass."""
    edge = t - timedelta(seconds=exporter.get("window_secs") or 86400)
    mine = [r for r in last.values() if r["forge"] == "github" and r["repo"].lower() == repo.lower()]
    newest = newest_attempts(mine)
    fed_ids = {i for i, _ in fed}
    old = [r for r in newest.values() if r.get("status") != "completed" and r["id"] not in fed_ids
           and (when(r.get("created_at")) or t) < edge]
    superseded = sorted((r for r in mine if r.get("status") != "completed" and r is not newest[r["id"]]
                         and (r["id"], r["attempt"]) not in fed), key=lambda r: (r.get("created_at") or "", r["id"]), reverse=True)
    listed = {}
    for status in sorted({r["status"] for r in old if r.get("status")}):
        want = {r["id"] for r in old if r.get("status") == status}
        for page in range(1, LIST_PAGES + 1):
            got = gh(f"repos/{repo}/actions/runs?status={status}&per_page=100&page={page}")
            batch = (got.get("workflow_runs") if isinstance(got, dict) else None) or []
            listed.update((r["id"], r) for r in batch)
            if len(batch) < 100 or want <= listed.keys():
                break
    ended = [gh(f"repos/{repo}/actions/runs/{r['id']}/attempts/{r['attempt']}", missing={}) or gone_attempt(r)
             for r in superseded[:ATTEMPT_READS]]
    return [got for r in old if (got := listed.get(r["id"]) or gh(f"repos/{repo}/actions/runs/{r['id']}", missing={}))] + ended


def feed_gap(entry, exporter, t, fill_since=None):
    """-> (since, until) of a feed repo's runs this machine never read, else None. The feed serves only
    what moved in its window, so a repo whose last pass here (`entry`'s synced_at) is older than that
    window missed every run created in between: its passes failed for more than a
    day, or this one was off (ar-5591). A run created before that pass was already in the ledger, and
    stale_open closes it. A cold entry (no synced_at) reads the window alone, as before; `fill_since`
    (sync --fill-since) reaches back to a gap a pass already stepped over, and the entry's gap_since is
    where the last pass's read stopped. None while the feed fails: those repos wait for it."""
    if exporter.get("error"):
        return None
    edge = t - timedelta(seconds=exporter.get("window_secs") or 86400)
    last = when(entry.get("synced_at"))
    since = [x for x in (last - OVERLAP if last and last < edge else None, fill_since, when(entry.get("gap_since"))) if x]
    since = max(min(since), t - KEEP) if since else None
    return (since, edge + OVERLAP) if since and since < edge else None


def gap_runs(repo, entry, exporter, t, fill_since=None):
    """The runs of `repo`'s feed gap (feed_gap), else []. The pass puts them before the feed's own, so the
    feed's newer state of a run wins. A pass spends at most GAP_CALLS on it, oldest first; where it
    stopped is the entry's gap_since, which the next pass starts from."""
    gap = feed_gap(entry, exporter, t, fill_since)
    runs, read_to = created_runs(repo, *gap) if gap else ([], None)
    if gap and read_to < gap[1]:
        entry["gap_since"] = iso(read_to)
    else:
        entry.pop("gap_since", None)
    return runs


def created_runs(repo, since, until):
    """A GitHub repo's runs created in [since, until] from actions/runs?created=, oldest range first,
    within GAP_CALLS calls once one range is read, so each pass moves on -> (runs, the time they cover up to). GitHub serves at most 1,000 runs of
    one filtered list (LIST_PAGES pages of 100), so a range that fills them is halved and each half
    read again, down to GAP_MIN_SLICE; a slice that still fills them is kept and named. The ends of a
    range are inclusive, so a run on a halving edge comes twice and is kept once."""
    out, todo, calls, moved = {}, [(since, until)], 0, False
    while todo:
        a, b = todo[0]
        if moved and calls + LIST_PAGES > GAP_CALLS:
            return list(out.values()), a
        todo.pop(0)
        got, whole = [], False
        for page in range(1, LIST_PAGES + 1):
            calls += 1
            d = gh(f"repos/{repo}/actions/runs?created={iso(a)}..{iso(b)}&per_page=100&page={page}")
            batch = (d.get("workflow_runs") if isinstance(d, dict) else None) or []
            got.extend(batch)
            if len(batch) < 100:
                whole = True
                break
        if not whole and b - a > GAP_MIN_SLICE:
            mid = a + (b - a) / 2
            todo[:0] = [(a, mid), (mid, b)]
            continue
        if not whole:
            print(f"schedules-sync: {repo}: more than {LIST_PAGES * 100} runs created {iso(a)}..{iso(b)}; the rest are not read",
                  file=sys.stderr)
        out.update(((r.get("id"), r.get("run_attempt", 1)), r) for r in got)
        moved = True
    return list(out.values()), until


def gone_attempt(r):
    """A rerun's older attempt GitHub no longer has (a 404): it ended, since GitHub reruns only a
    finished run, so it closes with its conclusion unknown and `gone` set. Left open, the same gone
    attempts would take every one of a repo's ATTEMPT_READS each pass, and the rest would never close;
    `gone` keeps direct_jobs from asking for jobs GitHub cannot serve."""
    return {"id": r["id"], "run_attempt": r["attempt"], "status": "completed", "conclusion": None, "gone": True,
            "name": r.get("workflow"), "path": r.get("path"), "display_title": r.get("title"),
            "head_branch": r.get("branch"), "event": r.get("event"), "head_sha": r.get("sha"),
            "created_at": r.get("created_at"), "run_started_at": r.get("started_at"), "html_url": r.get("url")}


def fetch_jobs(repo, run, budget):
    """Every job of one GitHub run's attempt, paged -> (jobs, complete), or None when the first
    page fails or the budget ([calls spent, limit]) is spent."""
    base = f"repos/{repo}/actions/runs/{run['id']}/attempts/{run['attempt']}/jobs?per_page={JOBS_PAGE}"
    jobs, page = [], 1
    while True:
        if budget[0] >= budget[1]:
            return (jobs, False) if page > 1 else None
        budget[0] += 1
        try:
            got = gh(base if page == 1 else f"{base}&page={page}")
        except GhError:
            return (jobs, False) if page > 1 else None
        batch = got.get("jobs", []) if isinstance(got, dict) else []
        jobs += batch
        if not batch or len(jobs) >= (got.get("total_count") or 0):
            return jobs, True
        page += 1


def direct_jobs(repo, runs_last, jobs_last, exporter, budget, t):
    """Job records this pass reads from GitHub for one repo: every finished run older than the
    exporter's window (inside it the feed has them), within `budget` [spent, cap], shared by the
    pass. Nothing while the exporter's repo list is unknown, so a dead feed is never papered over."""
    if exporter.get("repos") is None:
        return []
    edge = t - timedelta(seconds=exporter.get("window_secs") or 86400)
    todo = [r for r in runs_last.values()
            if r["forge"] == "github" and r["repo"] == repo and r.get("status") == "completed" and not r.get("gone")
            and not (jobs_last.get(("github", repo.lower(), r["id"], r["attempt"])) or {}).get("complete")
            and (when(r.get("created_at")) or t) < edge]
    out = []
    for r in sorted(todo, key=lambda r: (r.get("created_at") or "", r["id"]), reverse=True):
        if budget[0] >= budget[1]:
            break
        got = fetch_jobs(repo, r, budget)
        if got is not None:
            out.append(job_record("github", repo, r["id"], r["attempt"], r.get("created_at"), "github", got[1], got[0], t))
    return out


def jobs_late(repo, runs_last, jobs_last, exporter, t):
    """Why a GitHub repo's job archive is behind, for its sync.json `jobs_error`, or None when it keeps up. The
    exporter answers and its feed's `error` stays null while it reads no job detail, so only the runs
    the feed has served without a complete record show it (ar-13425). The limits are JOBS_LATE's."""
    edge = t - timedelta(seconds=exporter.get("window_secs") or 86400)
    ended = [r for r in runs_last.values()
             if r["forge"] == "github" and r["repo"].lower() == repo.lower() and r.get("status") == "completed" and not r.get("gone")
             and (when(r.get("created_at")) or edge) > edge and (when(r.get("ended_at")) or t) <= t - JOBS_LATE]
    late = [r for r in ended if not (jobs_last.get(("github", repo.lower(), r["id"], r["attempt"])) or {}).get("complete")]
    if len(late) <= max(JOBS_LATE_MIN, JOBS_LATE_SHARE * len(ended)):
        return None
    return (f"no job detail for {len(late)} of {len(ended)} runs that ended over {int(JOBS_LATE.total_seconds() // 60)}m ago, "
            f"the oldest at {min(r['ended_at'] for r in late)}: the exporter has not read it")


def newest_attempts(rows, key=lambda r: r["id"]):
    """{key(row): the row of the newest attempt}: the ledger keeps a row per attempt."""
    out = {}
    for r in rows:
        k = key(r)
        if k not in out or (r.get("attempt") or 1) >= (out[k].get("attempt") or 1):
            out[k] = r
    return out


def stale_why(label, entry):
    """The reason a reader gets for a repo last synced longer ago than STALE."""
    why = f": {entry['error']}" if entry.get("error") else ""
    return f"{label} last synced {entry.get('synced_at')}, older than {int(STALE.total_seconds() // 60)}m{why}"


def ledger_down(entry, t):
    """The cause a stale repo shares with every repo of the pass, as `ledger down: <cause>`, or None
    when its staleness is its own: a sync file no pass has written in STALE (the timer or the pass is
    down), or the entry's shared error (GhShared). A REST budget cause names the reset the pass
    recorded with it: `, resets <ISO>`."""
    gen = when(read_sync("generated_at") or None)
    if gen and gen < t - STALE:
        return f"ledger down: no sync pass since {iso(gen)} (schedules-sync.timer)"
    if not entry.get("error_shared") or not entry.get("error"):
        return None
    reset = entry.get("error_reset")
    return f"ledger down: {entry['error']}" + (f", resets {reset}" if reset else "")


def budget_reset():
    """The reset of the gh wrapper's shared REST budget reading, ISO, or None when it has none. A pass
    keeps it on the entry its budget error stopped (`error_reset`), so the reset `runs` names stays
    put once it passes, until the next good read: the wrapper renews its reading to the next hour's."""
    try:
        with open(GH_BUDGET) as f:
            return iso(datetime.fromtimestamp(int(f.read().split()[1]), timezone.utc))
    except (OSError, ValueError, IndexError, OverflowError):
        return None


def new_jobs(jlast, rows):
    """Rows whose content differs from the archive's, fetched_at aside: a feed re-read after an
    exporter restart appends nothing it already has."""
    bare = lambda r: {k: v for k, v in (r or {}).items() if k != "fetched_at"}
    return [r for r in rows if bare(jlast.get(job_key(r))) != bare(r)]


def jobs(argv):
    """`jobs <repo> [--run ID] [--since T]` -> (exit code, the JSON in pieces to write in turn, or a reason)."""
    if not argv or argv[0].startswith("-") or len(argv) % 2 != 1:
        return 2, "jobs <repo> [--run ID] [--since T]"
    opts = dict(zip(argv[1::2], argv[2::2]))
    if set(opts) - {"--run", "--since"} or len(opts) * 2 != len(argv) - 1:
        return 2, "jobs: --run ID and --since T, each once"
    try:
        run = int(opts["--run"]) if "--run" in opts else None
        since = parse_iso(opts["--since"]) if "--since" in opts else None
    except ValueError:
        return 2, "jobs: --run is a run id, --since is YYYY-MM-DDTHH:MM:SSZ"
    name = argv[0].rpartition(":")[2].lower()
    picks = ([run_id_pick({str(run)})] if run is not None else []) + ([since_pick(since)] if since else [])
    last, _, _ = read_jobs(pack, f'"repo":"{name}"', lambda ln: all(p(ln) for p in picks))
    if last is None:
        return 1, f"no job archive at {JOBS_LEDGER}"
    rows = [r for r in last.values() if r["repo"].lower() == name and (run is None or r["run_id"] == run)
            and not (since and (when(r.get("created_at")) or since) < since)]
    if run is not None and not rows:
        rows = [r for r in moved_run_rows(name, run) if not (since and (when(r.get("created_at")) or since) < since)]
    rows.sort(key=lambda r: (r.get("created_at") or "", r["run_id"], r["attempt"]))
    return 0, json_list(rows)


def json_list(rows):
    """The JSON array of job records `rows`, a piece per row: joined, four days of one repo is 360 MB."""
    yield "["
    for i, r in enumerate(rows):
        yield ("," if i else "") + json.dumps(r, separators=(",", ":"), default=_unpacked)
    yield "]\n"


def moved_run_rows(name, run):
    """The archive's records of GitHub run `run`, filed under the slug its repo had before a move, shown
    under `name` -> list. Only when the run ledger lists the run under `name`: run ids are unique across
    GitHub repos, and a pass lists a moved repo's runs under its new slug, so it is the same repo (the
    premise of refile_moved, which files these rows under `name` for good on the pass after)."""
    own, _, _ = read_ledger(path=LEDGER, pick=lambda ln: f'"id":{run}' in ln)  # a superset of the lines: filtered below
    slug = next((r["repo"] for r in (own or {}).values() if r["forge"] == "github" and r["id"] == run and r["repo"].lower() == name), None)
    if slug is None:
        return []
    old, _, _ = read_jobs(pack, pick=lambda ln: f'"run_id":{run}' in ln)
    return [{**r, "repo": slug} for r in (old or {}).values() if r["forge"] == "github" and r["run_id"] == run]


def fj_log_text(steps, got):
    """The log of the steps `got` answered, one `== step (result, took) ==` block each."""
    out = []
    for blk in (got.get("logs") or {}).get("stepsLog") or []:
        lines = [ln.get("message", "") for ln in blk.get("lines") or []]
        s = steps[blk["step"]] if isinstance(blk.get("step"), int) and 0 <= blk["step"] < len(steps) else {}
        if lines:
            out.append(f"== {s.get('summary') or 'step ' + str(blk.get('step'))} ({s.get('status')}, {s.get('duration')}) ==")
            out += lines
    return "\n".join(out) + "\n" if out else ""


def job_log(argv):
    """`job-log <owner/repo> --run N --job K` -> (exit code, the job's log): the failed steps' lines,
    else every step's, of job index K of run index N, read from Forgejo's run page. Exit 0 with a
    sentence when there is no log to give (a private repo, a run or log Forgejo no longer holds), 1 when
    Forgejo could not be asked."""
    opts = dict(zip(argv[1::2], argv[2::2]))
    if len(argv) != 5 or argv[0].startswith("-") or set(opts) != {"--run", "--job"} or not all(v.isdigit() for v in opts.values()):
        return 2, "job-log <owner/repo> --run N --job K"
    repo, run, job = argv[0], int(opts["--run"]), int(opts["--job"])
    if not re.fullmatch(r"[A-Za-z0-9_][A-Za-z0-9._-]*/[A-Za-z0-9._][A-Za-z0-9._-]*", repo) or {".", ".."} & set(repo.split("/")):
        return 2, f"job-log: {repo} is not owner/name"
    try:
        host = (read_map().get("forges") or {}).get("forgejo")
    except OSError as e:
        return 1, f"no Forgejo host: {e}"
    if not host:
        return 1, f"no Forgejo host (forges.forgejo in {PROJECT_MAP})"
    try:
        if not fj_public(host, repo):
            return 0, f"{repo} is private: Forgejo serves its run pages to a logged-in browser only, so the hub holds no steps or log for it.\n"
        steps = (fj_web(host, repo, run, job)["state"].get("currentJob") or {}).get("steps") or []
        failed = [i for i, s in enumerate(steps) if s.get("status") == "failure"]
        text = fj_log_text(steps, fj_web(host, repo, run, job, failed or range(len(steps)))) if steps else ""
    except FjGone:
        return 0, f"Forgejo no longer holds run {run} of {repo}.\n"
    except GhError as e:
        return 1, str(e)
    return 0, text or "Forgejo holds no log for this job: its retention passed, or the runner wrote none.\n"
