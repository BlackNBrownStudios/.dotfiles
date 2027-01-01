"""schedules-sync, the PR store: rows, revert detection, sync, prune and the `prs` and `sync-prs` commands.

A part of .local/bin/schedules-sync, which keeps `main` and the usage text; a part imports the ones below it, never above.
"""

import fcntl
import functools
import json
import os
import re
import subprocess
import sys
from datetime import timezone

from .base import GhDeferred, GhError, iso, older, parse_iso, past_stale, read_sync, when, write_json
from .config import FAILED, FJ_PAGE, LIB_DIR, OVERLAP, PER_PAGE, PRS_ONLY, STALE, WAKE_LIB
from .forge import fj, gh, gh_graphql, gh_page
from .ledger import newest_attempts, read_jobs, read_ledger, run_id_pick, stale_why, write_ledger
from .workflows import has_prs, read_repos


sys.path.append(LIB_DIR)
from agent_store import StoreError, store_dir  # noqa: E402  (.local/lib, found through config's LIB_DIR)

try:
    PRS_DIR = os.environ.get("SCHEDULES_PRS_DIR") or store_dir("prs", write=True)
except StoreError as e:
    sys.exit(f"schedules-sync: {e}")
PRS_SYNC = os.path.join(PRS_DIR, "sync.json")
PR_PAGES = int(os.environ.get("SCHEDULES_PR_PAGES", "100"))  # a cold read of a repo's whole PR history
# The shape of a PR row. A store whose sync entry names another reads its whole history once more,
# so a field added to pr_row reaches the rows of PRs that will never update again. 3: revert prs
# reparsed (ar-2636).
PR_ROW = 3
PR_STATES = ("open", "merged", "closed", "all")
PR_OPTS = {"--state", "--since", "--branch"}
RED = FAILED + ("cancelled", "action_required", "startup_failure")  # fleet src/pr_ci.rs RED
# pr_checks' raw-line pick: every sha a ledger line names, nested ones too, so the pick is a superset.
SHA_RE = re.compile(r'"sha":\s*"([^"]+)"')
# A revert word: "revert-safe" is not one, and "reverted in #N" names the reverter.
REVERT_RE = r"(?i)\brevert(s|ed|ing)?(?![-\w])(?!\s+(in|by)\b)"


def pr_key(r):
    return r["number"]


def pr_name(forge, repo, host):
    """The store's name of a repo: owner/repo on GitHub, host/owner/repo on Forgejo."""
    return f"{host}/{repo}" if forge == "forgejo" else repo


def store_forge(name):
    """The forge of a store name (pr_name): host/owner/repo is Forgejo, owner/repo GitHub."""
    return "forgejo" if name.count("/") == 2 else "github"


def pr_file(name):
    return os.path.join(PRS_DIR, name.replace("/", "__") + ".jsonl")


def utc(s):
    t = when(s)
    return iso(t.astimezone(timezone.utc)) if t else None
# What a revert word names: a quoted title (the Revert button's, `Revert "feat: x (#5)"`) or a list
# of PR refs right after it (`Reverts #7`, `reverts PR #3 and o/r#4`). A ref later in the line is
# context: platform #1523's "Reverts #1509: ... from #1510 is unchanged" read #1510 as reverted (ar-2636).
REVERT_REFS_RE = r'[\s:]*(?:"[^"\n]*"|(?:(?i:prs?)\s+)?[\w./-]*#[0-9]+(?:\s*(?:,|and|&)\s*[\w./-]*#[0-9]+)*)'


def revert_of(title, body):
    """What a PR's title and body say it reverts, parsed once here for session outcomes' PR index: {title (the
    `Revert "<title>"` button's), prs (each `#N` that directly follows a revert word, REVERT_REFS_RE),
    shas ("This reverts commit <sha>")}, or None when no revert word appears."""
    text = f"{title or ''}\n{body or ''}"
    if not re.search(REVERT_RE, text):
        return None
    m = re.match(r'^Revert "(.*)"$', title or "")
    refs = []
    for line in text.split("\n"):
        hit = re.search(REVERT_RE + r"(?P<rest>.*)", line)
        lead = hit and re.match(REVERT_REFS_RE, hit.group("rest"))
        if lead:
            refs += [int(n) for n in re.findall(r"#([0-9]+)\b", lead.group(0))]
    return {"title": m.group(1) if m else None, "prs": refs,
            "shas": re.findall(r"(?i)this reverts commit ([0-9a-f]{7,40})", text)}


def pr_row(forge, name, p, branch, merged):
    body = p.get("body") or ""
    head, base, user = p.get("head") or {}, p.get("base") or {}, p.get("user") or {}
    return {"forge": forge, "repo": name, "number": p["number"], "branch": branch, "base": base.get("ref"),
            "state": "MERGED" if merged else ("OPEN" if p.get("state") == "open" else "CLOSED"),
            "draft": bool(p.get("draft")), "title": p.get("title"), "author": user.get("login"),
            "labels": sorted({lb.get("name") for lb in p.get("labels") or [] if lb.get("name")}),
            "created_at": utc(p.get("created_at")), "updated_at": utc(p.get("updated_at")),
            "closed_at": utc(p.get("closed_at")), "merged_at": utc(p.get("merged_at")) if merged else None,
            "merge_sha": p.get("merge_commit_sha") if merged else None, "head_sha": head.get("sha"),
            "url": p.get("html_url"),
            "links": sorted(set(re.findall(r"claude\.ai/code/(session_[A-Za-z0-9]+)", body))),
            "items": list(dict.fromkeys(re.findall(r"(?m)^Item: *([A-Za-z0-9][A-Za-z0-9._-]*)\s*$", body))),
            "revert": revert_of(p.get("title"), body)}


def gh_pr_row(repo, p):
    return pr_row("github", repo, p, (p.get("head") or {}).get("ref"), bool(p.get("merged_at")))


def fj_pr_row(name, p, had):
    """Forgejo's head.ref reads refs/pull/N/head once the branch is deleted: the branch the store
    already had stays."""
    ref = (p.get("head") or {}).get("ref") or ""
    branch = (had or {}).get("branch") if ref.startswith("refs/") else ref
    return pr_row("forgejo", name, p, branch, bool(p.get("merged")))


def fj_pulls_off(host, repo):
    """Whether the Forgejo repo has its PR unit off (a pull mirror, most often), which makes its
    pulls list a 404: such a repo has no PRs."""
    try:
        got = fj(host, f"repos/{repo}")
    except GhError:
        return False
    return isinstance(got, dict) and got.get("has_pull_requests") is False


def fetch_prs(forge, repo, host, entry):
    """Every PR updated since the last sync less OVERLAP, newest update first; a repo never synced
    reads its whole history (PR_PAGES pages). GitHub's first page is conditional on the ETag.
    -> (PRs, etag); PRs is None when that page is unchanged (a 304)."""
    stop = parse_iso(entry["synced_at"]) - OVERLAP if entry.get("synced_at") else None
    out, etag = [], None
    for page in range(1, PR_PAGES + 1):
        if forge == "forgejo":
            try:
                got = fj(host, f"repos/{repo}/pulls?state=all&sort=recentupdate&limit={FJ_PAGE}&page={page}")
            except GhError as e:
                if page == 1 and "error: 404" in e.detail and fj_pulls_off(host, repo):
                    return [], None  # PRs off: a pull mirror's PRs are on the forge it mirrors
                raise
            size = FJ_PAGE
        else:
            path = f"repos/{repo}/pulls?state=all&sort=updated&direction=desc&per_page={PER_PAGE}&page={page}"
            size = PER_PAGE
            if page == 1:
                got, etag = gh_page(path, entry.get("etag"))
                if got is None:
                    return None, etag
            else:
                got = gh(path)
        batch = got if isinstance(got, list) else []
        out.extend(batch)
        if len(batch) < size:
            break
        oldest = when(batch[-1].get("updated_at"))
        if stop and oldest and oldest < stop:
            break
    return out, etag


def fj_vanished(host, repo, name, last, got):
    """Rows for the PRs the store holds OPEN that this read did not update and Forgejo's open list
    no longer has. A read since the last sync never sees a PR deleted on the forge, which then read
    OPEN forever (home-config #943, a 404, listed stranded on 2026-11-21). Each is read alone: its
    real row, or CLOSED on a 404. One open-list read per sync, none when the store holds no such PR.
    A failed read here leaves those rows as they were and never fails the sync of the rows just read;
    a repo whose PRs are off (a pull mirror) has no open list to read."""
    seen = {p.get("number") for p in got}
    held = [n for n, r in last.items() if r.get("state") == "OPEN" and n not in seen]
    if not held:
        return []
    open_now = set()
    try:
        for page in range(1, PR_PAGES + 1):
            batch = fj(host, f"repos/{repo}/pulls?state=open&limit={FJ_PAGE}&page={page}")
            batch = batch if isinstance(batch, list) else []
            open_now |= {p.get("number") for p in batch}
            if len(batch) < FJ_PAGE:
                break
    except GhError as e:
        if not ("error: 404" in e.detail and fj_pulls_off(host, repo)):
            print(f"schedules-sync: PRs of {name}: open list: {e.detail}", file=sys.stderr)
        return []
    rows = []
    for n in held:
        if n in open_now:
            continue
        try:
            rows.append(fj_pr_row(name, fj(host, f"repos/{repo}/pulls/{n}"), last[n]))
        except GhError as e:
            if "error: 404" in e.detail:
                rows.append(dict(last[n], state="CLOSED"))
            else:
                print(f"schedules-sync: PRs of {name}: #{n}: {e.detail}", file=sys.stderr)
    return rows


def newest_prs(name, rows, last):
    """`rows` less any updated before the newest row of its PR, stored or read this pass, one row a
    PR. A lagging list page hands back an old row (dotfiles#2573 read OPEN at 02:54:01Z after its
    MERGED row at 03:10:16Z), and kept as the last row it reads OPEN for good: no later window
    reaches a PR nothing updates (ar-3413). A PR read twice in one pass (pages shift as they are
    read) keeps its newest; an equal time keeps the later row, as Forgejo's CLOSED on a 404 needs."""
    out = {}
    for r in rows:
        had = out.get(r["number"]) or last.get(r["number"]) or {}
        if older(r, had):
            print(f"schedules-sync: PRs of {name}: #{r['number']} read at {r.get('updated_at')}, "
                  f"older than {had.get('updated_at')}: dropped", file=sys.stderr)
            continue
        out[r["number"]] = r
    return list(out.values())


def dispatch_wake(why, green=False):
    """Wake a fleet-dispatch kick through the one wake signal, dispatch-wake.sh's dispatch_wake (it writes
    .wake in the dispatch store), or with `green` its dispatch_wake_green, which also leaves the marker the
    kick's reap clears (store green-reap, greenreap.rs). Never fails: a wake not written is read by the next timed pass."""
    fn = "dispatch_wake_green" if green else "dispatch_wake"
    try:
        subprocess.run(["bash", "-c", f'. "$1" && {fn} "$2"', "_", WAKE_LIB, why], timeout=10, check=False)
    except (OSError, subprocess.TimeoutExpired):
        pass


def pr_events(forge, repo, rows, was, last, finished):
    """The PR events a sync saw, for the wake: each PR `was` (number -> state before the write) held OPEN
    that a row of this read has MERGED or CLOSED, and each open PR of `last` (the store after the write)
    whose head a run that finished this pass (`finished`, its shas) left FAIL or PASS (pr_checks): red or
    green, the green one landed by the reap the kick starts (fleet-dispatch store green-reap, greenreap.rs). A PR the store did
    not hold yet (a cold read) is no event."""
    out = [f"#{r['number']} {r['state'].lower()}" for r in rows
           if r.get("state") in ("MERGED", "CLOSED") and was.get(r["number"]) == "OPEN"]
    heads = [dict(r) for r in last.values() if r.get("state") == "OPEN" and r.get("head_sha") in finished] if finished else []
    if heads:
        pr_checks(forge, repo, heads)
        out += [f"#{r['number']} {color}" for r in heads
                for color in [{"FAIL": "red", "PASS": "green"}.get(r.get("ci"))] if color]
    return out


MERGE_QUEUE_Q = ("query($owner:String!,$name:String!){repository(owner:$owner,name:$name)"
                 "{mergeQueue{url entries(first:100){nodes{position state enqueuedAt estimatedTimeToMerge "
                 "pullRequest{number title url}}}}}}")


def merge_queue(repo):
    """GitHub's merge queue of `repo`'s default branch, as sync.json keeps it: its page and its entries in
    merge order; None with no queue there. The REST pulls list says nothing of the queue (a queued PR's
    auto_merge is null), so fleet-sessions read a queued green PR as STALLED green, not merged (ar-9157).
    The first 100 entries: a longer queue is a fault of its own."""
    owner, name = repo.split("/", 1)
    queue = (gh_graphql(MERGE_QUEUE_Q, owner=owner, name=name).get("repository") or {}).get("mergeQueue")
    if queue is None:
        return None
    nodes = [n for n in (queue.get("entries") or {}).get("nodes") or [] if (n or {}).get("pullRequest")]
    return {"merge_queue_url": queue.get("url"), "merge_queue_entries": [
        {"number": n["pullRequest"]["number"], "title": n["pullRequest"].get("title"),
         "url": n["pullRequest"].get("url"), "position": n.get("position"), "state": n.get("state"),
         "enqueued_at": n.get("enqueuedAt"), "eta_s": n.get("estimatedTimeToMerge")}
        for n in sorted(nodes, key=lambda n: n.get("position") or 0)]}


MERGE_QUEUE_KEYS = ("merge_queue_entries", "merge_queue_url", "merge_queue_at")


def refresh_merge_queue(entry, forge, repo, name, last, t):
    """GitHub's merge queue on sync.json's `entry` (MERGE_QUEUE_KEYS), read after a good PR
    read while the store `last` holds an open PR. A failed or skipped read keeps the last answer, which `prs`
    trusts only until STALE, so one bad call does not flip a queued PR to STALLED; it never fails the PR sync."""
    if forge != "github":
        queue = None
    elif entry.get("error"):
        return
    elif not any(r.get("state") == "OPEN" for r in last.values()):
        # No open PR: a queue the store knows of is empty, with nothing to ask GitHub.
        known = "merge_queue_at" in entry
        queue = {"merge_queue_url": entry.get("merge_queue_url"), "merge_queue_entries": []} if known else None
    else:
        try:
            queue = merge_queue(repo)
        except GhError as e:
            print(f"schedules-sync: merge queue of {name}: {e.detail}", file=sys.stderr)
            return
    for k in MERGE_QUEUE_KEYS:
        entry.pop(k, None)
    if queue is not None:
        entry.update(queue, merge_queue_at=iso(t))


def sync_prs(forge, repo, host, t, wait=True, finished=()):
    """Refresh one repo's PR store and its entry in the store's sync.json, under the store's lock
    (a pass and agent-land's `sync-prs` may run at once). -> the error, or None. With wait False a held lock is that error at once:
    agent-land never stalls behind a pass's cold read. A deferred read (GhDeferred) is None too, with
    the entry keeping it: the reserve never defers agent-land, the one verb caller that needs the answer.
    A stored OPEN PR that now reads MERGED or CLOSED, or an open PR's head that a run in `finished` (the
    shas of the runs this pass saw finish) left red or green, wakes a fleet-dispatch kick once (dispatch_wake),
    which resumes a session parked on that PR (fleet-dispatch unpark_pr_waits) and, on a green one, starts the
    reap that lands it (store green-reap, greenreap.rs)."""
    name = pr_name(forge, repo, host)
    events = []
    os.makedirs(PRS_DIR, exist_ok=True)
    with open(os.path.join(PRS_DIR, ".lock"), "w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | (0 if wait else fcntl.LOCK_NB))
        except BlockingIOError:
            return f"{name}: a pass holds the PR store"
        state = read_sync(path=PRS_SYNC)
        name = next((k for k in state if k.lower() == name.lower()), name)  # case-blind: keep the store's name
        stale = []
        last, n, torn = read_ledger(path=pr_file(name), key=pr_key, stale=stale)
        entry = dict(state.get(name) or {}) if last is not None else {}  # no store: read it all again
        last, err = last or {}, None
        try:
            # An older row shape is read whole again by a pass, never by agent-land (wait False).
            since = {} if wait and entry.get("row") != PR_ROW else entry
            got, etag = fetch_prs(forge, repo, host, since)
            if forge == "forgejo":
                rows = [fj_pr_row(name, p, last.get(p.get("number"))) for p in got or [] if "number" in p]
                rows += fj_vanished(host, repo, name, last, got or [])
            else:
                rows = [gh_pr_row(name, p) for p in got or [] if "number" in p]
            rows = newest_prs(name, rows, last)
            was = {k: r.get("state") for k, r in last.items()}
            write_ledger(last, n, torn, rows, t, pr_file(name), pr_key, None, rewrite=bool(stale))
            events = pr_events(forge, repo, rows, was, last, finished)
            if stale:
                print(f"schedules-sync: PRs of {name}: " + ", ".join(f"#{k}" for k in sorted(set(stale)))
                      + ": an older row after the newest (a store-sync merge): rewritten", file=sys.stderr)
            entry.update(etag=etag, synced_at=iso(t), error=None)  # the ETag only once its rows are kept
            if not since:  # a whole read: its rows have this shape
                entry["row"] = PR_ROW
        except GhError as e:
            print(f"schedules-sync: PRs of {name}: {e.detail}", file=sys.stderr)
            entry["error"] = str(e)
            err = None if isinstance(e, GhDeferred) else entry["error"]
        refresh_merge_queue(entry, forge, repo, name, last, t)
        state[name] = entry
        write_json(PRS_SYNC, {"generated_at": iso(t), "repos": state})
    if events:  # once a sync, outside the lock
        dispatch_wake(f"pr-event {name} " + ", ".join(events), green=any(e.endswith(" green") for e in events))
    return err


def pr_stale(forge, repo, host, t):
    """Whether this repo's PR store is past STALE at `t` (past_stale), by the store's sync.json."""
    name = pr_name("github" if forge == PRS_ONLY else forge, repo, host).lower()
    state = read_sync(path=PRS_SYNC)
    return past_stale(next((e.get("synced_at") for k, e in state.items() if k.lower() == name), None), t)


def prune_prs(repos, t):
    """Drop sync.json entries of repos the list no longer names, so a retired repo is not read as a
    stale store forever; its row file stays as history. Per forge, as prune_sync: a forge the list
    names no repo of prunes none of its entries, a feed page without them or a map with no Forgejo
    host (ar-12844), not a list that retired them all."""
    listed = {pr_name(f, r, h).lower() for f, r, _, h in repos if has_prs(f, r)}
    forges = {store_forge(k) for k in listed}
    if not forges:
        return
    os.makedirs(PRS_DIR, exist_ok=True)
    with open(os.path.join(PRS_DIR, ".lock"), "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        state = read_sync(path=PRS_SYNC)
        kept = {k: v for k, v in state.items() if k.lower() in listed or store_forge(k) not in forges}
        if kept != state:
            for k in state.keys() - kept.keys():
                print(f"schedules-sync: PR store: {k} left the list, entry dropped", file=sys.stderr)
            write_json(PRS_SYNC, {"generated_at": iso(t), "repos": kept})


def prune_sync(sync, repos):
    """Drop the run ledger's sync entries of repos the list no longer names, in place, and say
    whether any went: a dropped repo's last error (a 404 on one never created) would stay in hub
    releases check forever. Its rows stay in runs.jsonl, though `runs <repo>` then reads it as
    absent (exit 3). Per forge, as prune_prs for the whole list: a forge whose list is empty (a feed
    page without `repos`) prunes none of its entries."""
    listed = {f"{f}:{r}".lower() for f, r, _, _ in repos if f != PRS_ONLY}
    forges = {k.split(":", 1)[0] for k in listed}
    gone = [k for k in sync if k.split(":", 1)[0].lower() in forges and k.lower() not in listed]
    for k in gone:
        print(f"schedules-sync: run ledger: {k} left the list, entry dropped", file=sys.stderr)
        del sync[k]
    return bool(gone)


@functools.lru_cache(maxsize=None)
def no_verdict():
    """The pattern of the workflow names whose runs say nothing about the PR's own branch, from its one home,
    agent-core's pr_ci/defaults.conf PR_CI_NO_VERDICT, the env's when set; None when it is empty (off)."""
    ere = os.environ.get("PR_CI_NO_VERDICT")
    if ere is None:
        with open(os.path.join(LIB_DIR, "..", "src", "fleet", "src", "pr_ci", "defaults.conf")) as f:
            ere = next(line.split("=", 1)[1].rstrip("\n") for line in f if line.startswith("PR_CI_NO_VERDICT="))
    return re.compile(ere) if ere else None


def pr_checks(forge, repo, rows):
    """One repo's `pr_checks_all`."""
    pr_checks_all([(forge, repo, rows)])


def gives_way(r, twin):
    """Whether run `r` leaves its workflow's verdict on the head to `twin`, a run created no later. A cancelled
    `r` gives way to a twin still running, or to one that finished after `r` started and did not skip every
    job: concurrency can cancel either of two twin runs (ar-11108), and a rerun keeps its run's created_at, so
    creation does not order them (ucp runs 47916461713 and 47916470594, ar-11519). A run cancelled once its
    twin had finished is the verdict. A skipped run (every job skipped) never clears a cancelled twin of the same
    second, whatever the ids: fleet src/pr_ci.rs `outweighed` lets only a twin with a passed job clear a cancel
    (ar-11535). A skipped run created later is the newest, as each check context counts only its newest run there."""
    if not twin:
        return False
    if r.get("conclusion") == "skipped":
        return twin.get("conclusion") == "cancelled" and twin.get("created_at") == r.get("created_at")
    if r.get("conclusion") != "cancelled" or twin.get("conclusion") in ("cancelled", "skipped"):
        return False
    if twin.get("status") != "completed":
        return True
    began, ended = r.get("started_at") or r.get("ended_at"), twin.get("ended_at")  # one cancelled while queued never started
    return bool(began and ended and began <= ended)


def pr_checks_all(groups):
    """Each PR's CI on its head commit, from the run ledger, for every (forge, repo, rows) of `groups`:
    `ci` NONE, PENDING, FAIL or PASS (the newest run of each workflow file, a workflow_dispatch run aside:
    a PR's checks never hold one; so is one no_verdict names), `red`, the failed runs'
    failed job ids from the job archive, comma-separated, `-` for a run the archive has no jobs of yet, and
    `red_workflows`, the failed runs' workflow files, empty unless `ci` is FAIL.
    The run ledger is read once for every group's head shas and the job archive once for every failed run
    id, parsing only the lines that name one (read_ledger's pick): a read of each file per repo was 11.8 of
    the 12.2 s a `prs all --checks` took (ar-7540, ar-7952)."""
    if not groups:
        return
    shas = {r.get("head_sha") for _, _, rows in groups for r in rows} - {None}
    only = f'"repo":"{groups[0][1].lower()}"' if len(groups) == 1 else None  # one repo: skip the others' lines unparsed
    last, _, _ = read_ledger(only, pick=lambda line: any(h in shas for h in SHA_RE.findall(line)))
    skip = no_verdict()
    by_repo = {}  # (forge, repo) -> the runs of its PR heads, newest attempt of each
    for r in (last or {}).values():
        if (r.get("sha") in shas and r.get("event") != "workflow_dispatch"
                and not (skip and skip.search(r.get("workflow") or ""))):
            by_repo.setdefault((r["forge"], r["repo"].lower()), []).append(r)
    failed_of = {}  # (group, row index) -> its head's failed runs
    for g, (forge, repo, rows) in enumerate(groups):
        newest = newest_attempts(by_repo.get((forge, repo.lower()), []), key=lambda r: (r["sha"], r["id"]))
        by_wf = {}  # sha -> workflow file -> its newest run
        for r in sorted(newest.values(), key=lambda r: (r.get("created_at") or "", r["id"])):
            wf, k = by_wf.setdefault(r["sha"], {}), r.get("path") or r.get("workflow")
            if not gives_way(r, wf.get(k)):
                wf[k] = r
        for i, p in enumerate(rows):
            runs = list(by_wf.get(p.get("head_sha"), {}).values())
            failed = [r for r in runs if r.get("status") == "completed" and r.get("conclusion") in RED]
            p["ci"] = ("NONE" if not runs else "PENDING" if any(r.get("status") != "completed" for r in runs)
                       else "FAIL" if failed else "PASS")
            if p["ci"] == "FAIL":
                failed_of[g, i] = failed
    ids = {str(r["id"]) for runs in failed_of.values() for r in runs}
    red_ids = lambda rec: [str(j["id"]) for j in rec.get("jobs") or [] if j.get("conclusion") in RED]
    jobs = (read_jobs(red_ids, only, run_id_pick(ids))[0] or {}) if ids else {}
    for g, (forge, repo, rows) in enumerate(groups):
        for i, p in enumerate(rows):
            red, failed = [], failed_of.get((g, i), [])
            p["red_workflows"] = sorted({r.get("path") or r.get("workflow") or "-" for r in failed})
            for r in failed:
                red += jobs.get((forge, repo.lower(), r["id"], r.get("attempt") or 1), ["-"])
            p["red"] = ",".join(red) or "-"


def mark_merge_queue(rows, entry, t):
    """Set merge_queue true on each OPEN row of `rows` whose number is in the repo's sync.json `entry`
    merge_queue_entries, unless that answer is past STALE at `t` (an old answer reads as no queue)."""
    stale = past_stale(entry.get("merge_queue_at"), t)
    queued = set() if stale else {e["number"] for e in entry.get("merge_queue_entries") or ()}
    for r in rows:
        if r.get("state") == "OPEN" and r["number"] in queued:
            r["merge_queue"] = True


def listed_names():
    """The lowercase store names of the repos `schedules-sync repos` lists, or None when the list is unreadable. A repo
    dropped from the list is no longer read, so it never reads as stale and never as a bare name's second match."""
    try:
        return {pr_name(f, r, h).lower() for f, r, _, h in read_repos() if has_prs(f, r)}
    except OSError:
        return None


def stored_names(synced, want, listed):
    """The store names `want` (lowercase) reads: the exact owner/repo, else, for a bare repo name (a landing: line
    names a project, not owner/repo), every listed stored repo ending in it."""
    exact = [k for k in synced if k.lower() == want]
    if exact or "/" in want:
        return exact
    return [k for k in synced if k.lower().rsplit("/", 1)[-1] == want and (listed is None or k.lower() in listed)]


def store_miss(arg, want, names, synced, listed):
    """(exit code, why) when `names`, what `arg` read from the store, is no answer, or None. 1, unread: the list has
    the repo, or neither the list nor the store reads (a fresh machine, a corrupt sync.json). 3: it is known to be off
    the list, or ambiguous; a missing store read as that let worktree gc reap the tree of an open PR (ar-11305)."""
    if not names:
        if want != "all" and (want in listed if listed is not None else not synced):
            return 1, f"{arg}: no PRs synced yet ({PRS_SYNC})"
        return 3, f"{arg} is not in the PR store (schedules-sync repos)"
    if want != "all" and len(names) > 1:
        return 3, f"{arg} is ambiguous in the PR store: {', '.join(sorted(names))}"


def read_store(name, entry, t, stale_ok, down):
    """-> ({key: last row} or None, [why it is unread], [how old it is]) for one stored repo: one past STALE is unread,
    unless stale_ok, which reads it and says its age (prs --stale-ok). DOWN (pass_down) keeps even stale_ok from it:
    with no pass running, its rows date from when the store stopped, which may be long before its forge failed."""
    at = when(entry.get("synced_at"))
    fresh = bool(at and at >= t - STALE)
    if not (fresh or stale_ok) or (not fresh and down):
        return None, [stale_why(f"{name}: PRs", entry) + (f", not read: {down}" if stale_ok and down else "")], []
    last, _, _ = read_ledger(path=pr_file(name), key=pr_key, stale=[])
    if last is None:
        return None, [f"{name}: no PR store at {pr_file(name)}"], []
    return last, [], [] if fresh else [stale_why(f"{name}: PRs", entry) + ", read as last synced (--stale-ok)"]


def pass_down(t):
    """`no PR sync pass since <T>` when no pass wrote the store's sync.json in STALE (the timer or the lease holder
    is down), else None. A pass that runs while a forge fails keeps writing it, so --stale-ok trusts that repo's
    rows as the last read before the failure (ar-9975)."""
    gen = when(read_sync("generated_at", path=PRS_SYNC) or None)
    return None if gen and gen >= t - STALE else f"no PR sync pass since {iso(gen) if gen else 'ever'}"


def prs(argv, t):
    """`prs <repo|all> [--state S] [--since T] [--branch B] [--checks] [--by-repo] [--stale-ok]` -> (exit code, JSON, reason).
    With all, a stale repo is named in the reason (exit 1) and the rest still print, so one broken repo never
    hides every other. With --by-repo the JSON is an object, each repo's store name -> its rows, so a caller
    that wants several repos reads the run ledger once (pr_checks_all) and splits the answer. An OPEN row in
    its repo's GitHub merge queue at the last sync (sync.json's merge_queue_entries) carries merge_queue true.
    With --stale-ok a repo past STALE prints its last rows, its age on stderr, and counts as read (exit 0): a gate
    whose forge is down reads the snapshot taken before it went down (agent-land's split gates, ar-9975)."""
    checks, by_repo, stale_ok = "--checks" in argv, "--by-repo" in argv, "--stale-ok" in argv
    argv = [a for a in argv if a not in ("--checks", "--by-repo", "--stale-ok")]
    usage = ("prs <owner/repo|host/owner/repo|bare repo name|all> [--state open|merged|closed|all] [--since T] [--branch B] "
             "[--checks] [--by-repo] [--stale-ok]")
    if not argv or argv[0].startswith("-") or len(argv) % 2 != 1:
        return 2, "", usage
    opts = dict(zip(argv[1::2], argv[2::2]))
    if set(opts) - PR_OPTS or len(opts) * 2 != len(argv) - 1 or any(v.startswith("--") for v in opts.values()):
        return 2, "", usage
    state = opts.get("--state", "all").lower()
    if state not in PR_STATES:
        return 2, "", usage
    try:
        since = parse_iso(opts["--since"]) if "--since" in opts else None
    except ValueError:
        return 2, "", "prs: --since is YYYY-MM-DDTHH:MM:SSZ"
    synced = read_sync(path=PRS_SYNC)
    want = argv[0].lower()
    listed = listed_names()
    if want == "all":
        names = sorted(k for k in synced if listed is None or k.lower() in listed)
    else:
        names = stored_names(synced, want, listed)
    miss = store_miss(argv[0], want, names, synced, listed)
    if miss:
        return miss[0], "", miss[1]
    out, stale, aged, groups = [], [], [], []
    down = pass_down(t) if stale_ok else None
    for name in names:
        entry = synced[name]
        last, why, age = read_store(name, entry, t, stale_ok, down)
        stale += why
        aged += age
        if last is None:
            continue
        rows = [r for r in last.values()
                if (state == "all" or r.get("state") == state.upper())
                and ("--branch" not in opts or r.get("branch") == opts["--branch"])
                and not (since and (when(r.get("updated_at")) or since) < since)]
        rows.sort(key=lambda r: -r["number"])
        mark_merge_queue(rows, entry, t)
        if checks and rows:
            forge = rows[0]["forge"]
            groups.append((forge, name.split("/", 1)[1] if forge == "forgejo" else name, rows))
        out.append((name, rows))
    pr_checks_all(groups)
    if stale and want != "all":
        return 1, "", stale[0]
    body = {name: rows for name, rows in out} if by_repo else [r for _, rows in out for r in rows]
    return (1 if stale else 0), json.dumps(body, separators=(",", ":")), "\n".join(stale + aged)


def sync_prs_cmd(argv, t):
    """`sync-prs [--wait] <repo>...`: refresh those repos' PR stores now (agent-land, after a merge,
    never waits on a pass; fleet-bench review waits, since its boot catch-up races the first pass)."""
    wait = bool(argv) and argv[0] == "--wait"
    argv = argv[1:] if wait else argv
    if not argv:
        return 2, "sync-prs [--wait] <owner/repo|host/owner/repo>..."
    try:
        listed = {pr_name(f, r, h).lower(): ("github" if f == PRS_ONLY else f, r, h)
                  for f, r, _, h in read_repos() if has_prs(f, r)}
    except OSError as e:
        return 1, f"no repo list: {e}"
    missing = [a for a in argv if a.lower() not in listed]
    if missing:
        return 3, f"{', '.join(missing)} not in the repo list (schedules-sync repos)"
    errs = [e for e in (sync_prs(*listed[a.lower()], t, wait=wait) for a in argv) if e]
    return (1, "; ".join(errs)) if errs else (0, "")
