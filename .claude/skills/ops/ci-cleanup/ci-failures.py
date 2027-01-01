#!/usr/bin/env python3
"""Why CI is red: every failed job in a window, put in one bucket and grouped by signature.

    ci-failures.py --repo OWNER/NAME [--workflow FILE]... [--branch B]... [--base main]
                   [--days N] [--until TIME] [--cache DIR] [--offline] [--json]

Reads the finished GitHub Actions runs created in the N days (default 3) ending at --until
(default now), or since SENTINEL_SINCE (an epoch, a watch's fix) when that is later, from the
run ledger (`schedules-sync runs`, synced every 10 minutes, so the last
pass's runs are the newest it has), and for every red run each attempt's jobs from the job
archive (`schedules-sync jobs`; an earlier attempt of a re-run is not in it, so that one is read
from gh and counted in jobs_from_gh), each red attempt's failed test cases from its junit artifacts
(`hub-cases failed`, hub_core::junit's reader), each failed job's check-run annotations and, when
those say nothing but an exit code, its `--log-failed` output. Each failed job gets:

- a signature: workflow file / job / failed step :: the line that says what broke, with numbers,
  SHAs and workspace paths normalized so the same failure on two branches groups as one. For a test
  or check red whose attempt's junit holds a failed case of the job's tier (the artifact's tier is a
  word of the job name) and which is that tier's one red root job in the attempt, the line is that case's name and what its message says failed, and its
  message and stack are the errors (`case` names it); else the line is the annotations' or the log's. The file,
  not the run's name: a workflow with a `run-name` names each run by its inputs (unity-core-playground's
  "Tests (affected)", "Tests (all)"), so the name would split one failure into one signature per input;
- a bucket: infra (runner lost or killed, disk, network, rate limit, host key), timeout,
  test (a test step or a FAIL/Failed line), check (any other step: lint, docs, build), or
  derived (failed only because an earlier job in the run did; listed, never counted), or
  pending (a check that waits for another run, such as the gate line on a PR pushed before its
  gate: a failed step the [pending] steps of the run class rules name, the file schedules-sync
  stamps a run's `pending_only` from; listed, and a run red only on those is pending, not red);
- main: the same signature is red on the base branch in the window, so every branch inherits it;
- green@sha: the same job (exact name) went green on the same commit in the same workflow
  (another run or attempt). A lead, not a verdict: the PR body, a variable, the tests a dispatch
  picked or a moving base can change between the two, so it is flaky only once those are ruled out.

A red run counts once, in the bucket of its first root (non-derived) job. A run whose own
conclusion is cancelled is not a red. These are red counts by cause; the pass rate is
hub_core's (`hub ci pass`), which day-log reads. A finished attempt's jobs, annotations and logs never
change, so they are cached under DIR (default ~/.cache/ci-failures/<owner>-<name>). --offline
reads only that cache, the ledger and the archive. A job GitHub has no log for, or none until its run's next attempt ends, is read from its annotations and step and listed in
logs_missing. An attempt's jobs list GitHub answers with a 5xx, while it answers that the attempt
itself concluded success, is listed in unserved and read again by the next pass: a green attempt
holds no red job, so every red count stays exact and only a green@sha lead from it can be missing.
A junit read that fails (`hub-cases failed` exits non-zero) is not kept and leaves its jobs to the
annotations and the log, never PARTIAL. On any other gh error, an archive that cannot be read,
or a ledger that is stale or does not sync the repo, the script stops fetching, reports what it has, says PARTIAL with the first read that failed (`partial_why` in --json) and exits 3.
A ledger down for every repo (schedules-sync exit 5) prints that read on stderr as `unreadable: <why>`, so a Sentinel probe reads it as no reading.
"""
import argparse
import datetime
import fnmatch
import importlib.util
import json
import os
import re
import subprocess
import sys

# A Unity editor that wrote nothing for run.sh's startup limit while in a filesystem call: the runner's
# disk, before any test ran (unity-core-playground's first-miss.py counts it as infra too). A startup
# hang in any other frame can be the branch's code, so it stays a test red (ar-13215).
DISK_HANG = r"editor hung at startup \([^)]*\) in: (\w+ <- LocalFileSystemPosix::|getdents64\b)"
# What a line has to say to be infra or a timeout. Matched against the job's annotations, its
# signature line and its exit code, never the whole log: a test log may print these on purpose.
INFRA = [
    (r"exit code 137", "killed (exit 137: OOM or runner)"),
    (r"The operation was canceled", "job canceled mid-run: runner lost or shut down"),
    (r"lost communication with the server", "runner lost"),
    (r"runner has received a shutdown signal", "runner shut down"),
    (r"No space left on device", "disk full"),
    (r"Host key verification failed", "ssh host key"),
    (r"rate limit (exceeded|reached)|secondary rate limit", "rate limit"),
    (r"\b50[234]\b.{0,20}(Bad Gateway|Service Unavailable|Gateway Time)|HTTP.{0,12}\b50[234]\b|Internal Server Error", "server 5xx"),
    (r"Could not resolve host|Temporary failure in name resolution", "dns"),
    (r"early EOF|RPC failed|unexpected disconnect|Connection reset by peer", "network dropped mid-transfer"),
    # The container hook's exec into the job pod, a POST to the node's kubelet (port 10250), got no
    # answer: dotfiles job 153041639363 died on it before its first step ran (ar-10238).
    (r"error sending request: Post \"https?://[^\s\"/]+:10250/exec/", "kubelet exec failed (container hook)"),
    # The job container was gone from its pod when a step's exec reached the kubelet: dotfiles job 163750429854 (ar-12680).
    (r"unable to upgrade connection: container not found \(\"job\"\)", "job container gone from its pod (container hook)"),
    # The container hook got no connection to the kube API (the k3s service address): dotfiles job 141995487422 (ar-13017).
    (r"connect ECONNREFUSED 10\.43\.0\.1:443\b", "kube API refused (container hook)"),
    (DISK_HANG, "editor startup stalled in a disk read"),
]
# Steps that are red until something else finishes, by design (unity-core-playground's Checks fails
# "Merge gate line" until the PR body names a green gate for its tree): the [pending] steps of the run
# class rules, read through their one parser, so fleet-bench's pr-ci rows skip the same runs (ar-8879).
# Counted as red, they buried the real Checks reds (pass 1: 73 of 112). SCHEDULES_RUN_CLASSES points a
# test at another rule file, as it does schedules-sync.
ROOT = os.path.join(os.path.dirname(os.path.realpath(__file__)), "../../../..")
PENDING_WHY = "waits for another run (a [pending] step: the PR's gate line, pushed before its gate)"


def pending_steps():
    """-> the [pending] step globs, lowercase, from the run class rules."""
    spec = importlib.util.spec_from_file_location("ci_run_classes", os.path.join(ROOT, ".local/lib/ci-run-classes.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    path = os.environ.get("SCHEDULES_RUN_CLASSES") or os.path.join(ROOT, ".config/ci/run-classes.toml")
    return mod.RunClasses(path).pending["steps"]


TIMEOUT = r"exceeded the maximum execution time|timed out after|Timeout of \d+"
# Case matters: "traceback" inside a Python ResourceWarning is noise, "Traceback (most recent" is not.
ERROR = re.compile(r"::error::|\b[Ee]rror\b|\bERROR\b|\bFAIL(ED)?\b|\bFailed\b|\bfatal\b|^Traceback \(most|\w(Error|Exception)\b|\bKilled\b")
TEST_STEP = re.compile(r"test|suite|spec|e2e|pytest|bats|playmode|editmode", re.I)
GENERIC = re.compile(r"^Process completed with exit code \d+\.?$")
STAMP = re.compile(r"^\ufeff?\d{4}-\d\d-\d\dT[\d:.]+Z ?")
ANSI = re.compile(r"(?:\x1b|\^\[)\[[0-9;]*m")
WORKSPACE = re.compile(r"\S*?/(?:_work|work)/[^/\s]+/[^/\s]+/")
# The one reader of the run ledger; a test points it at a stand-in.
SCHEDULES_SYNC = os.environ.get("SCHEDULES_SYNC", "schedules-sync")
# schedules-sync's exit when its ledger is down for every repo (the GitHub REST budget, the exporter
# feed, no sync pass): it read nothing about this repo. playground-gate-spread tripped on it with no
# failure spread (2026-12-11, ar-9126).
LEDGER_DOWN = 5
# The one reader of a run's junit (hub_core::junit, through `hub-cases failed`); a test points it at a stand-in.
HUB_CASES = os.environ.get("HUB_CASES", "hub-cases")
# An attempt's jobs per page read from gh: GitHub's default. A bigger page can be one GitHub never
# serves: kblack0610-lab/.dotfiles run 47977256956 attempt 2 (65 jobs) answered 502 to every
# per_page=65 or 100 read and served pages of 50 and 30 (ar-2940). schedules-sync's JOBS_PAGE is the
# one value; ci_failures.bats holds this and the hub run page to it.
JOBS_PAGE = 30


class Partial(Exception):
    pass


class Unserved(Exception):
    """GitHub answers a 5xx for a green attempt's jobs list (unity-core-playground run 47000022609
    attempt 27 did for hours while its other attempts read, ar-4272): listed in unserved, never PARTIAL."""


# gh's stderr on a server error (the gh wrapper retries a read on these before it gives up).
SERVER_ERROR = re.compile(r"HTTP 5\d\d")
# gh's stderr when a failed job's log cannot be had, now or ever (Missing).
NO_LOG = re.compile(r"log not found|run \d+ is still in progress; logs will be available")


class Missing(Exception):
    """GitHub has no log for a failed job (`log not found`), or gives none yet because another attempt
    of its run is going (`is still in progress`, ar-13405): a fact about that one job, so
    the job is read from its annotations and step and listed in logs_missing, never PARTIAL."""


def parse_time(s):
    return datetime.datetime.fromisoformat(s.replace("Z", "+00:00")) if s else None


def stamp(t):
    return t.astimezone(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def normalize(text):
    text = WORKSPACE.sub("", ANSI.sub("", text)).strip()
    text = re.sub(r"\b[0-9a-f]{7,40}\b", "<sha>", text)
    # A path names one instance of a failure (which doc, which file changed); the cause is the
    # rest of the line. The record keeps the raw line.
    text = re.sub(r"(?<![\w<])[\w.-]*(?:/[\w.@-]+)+", "<path>", text)
    text = re.sub(r"<path>(?:,? (?:and )?<path>)+", "<path>", text)
    text = re.sub(r"\d+", "N", text)
    return re.sub(r"\s+", " ", text)[:160]


class Source:
    """GitHub through gh, behind a cache of everything that never changes."""

    def __init__(self, repo, cache, offline):
        self.repo, self.cache, self.offline = repo, cache, offline
        # partial: the first reason a read failed (the counts are low from there on), else None
        self.partial, self.since, self.archived, self.from_gh, self.logs_missing = None, None, None, 0, []
        self.junits = {}  # (run, attempt) -> its failed cases, so a read that failed is asked once a pass
        self.unserved = []  # each "gh <args>: <error>" of a green attempt's jobs list GitHub would not serve
        os.makedirs(cache, exist_ok=True)

    def fail(self, why, unreadable=False):
        """Print a failed read and keep the first one as the partial reason, on one line. An
        unreadable one is printed as `unreadable: <why>`, which a Sentinel probe's loop reads as no
        reading (watch-companion-loop UNREADABLE_RE), never a trip."""
        why = " ".join(why.split())
        print(f"unreadable: {why}" if unreadable else why, file=sys.stderr)
        self.partial = self.partial or why

    def gh(self, *args, skippable=None):
        """gh's stdout. A 5xx on a read whose skippable() says it may go unread raises Unserved."""
        if self.partial:
            raise Partial()
        # gh is the fleet wrapper (.local/bin/gh), which gives a run log read a private gh cache, so
        # a poisoned run-log zip in the shared one is never read (ar-3133, ar-3387).
        try:
            return subprocess.run(["gh", *args], check=True, capture_output=True, text=True).stdout
        except (subprocess.CalledProcessError, OSError) as e:
            err = (getattr(e, "stderr", "") or str(e)).strip()
            if NO_LOG.match(err):
                print(f"gh {' '.join(args)}: {err[:200]}", file=sys.stderr)
                raise Missing()
            call = " ".join(f"gh {' '.join(args)}: {err[:200]}".split())
            if skippable and SERVER_ERROR.search(err) and skippable():
                print(call, file=sys.stderr)
                self.unserved.append(call)
                raise Unserved()
            self.fail(call)
            raise Partial()

    def green_attempt(self, rid, attempt):
        """Whether GitHub answers for the attempt itself and says it concluded success. Asking the
        same Actions API that failed, not the repo, so an Actions outage still reads as PARTIAL."""
        try:
            got = subprocess.run(["gh", "api", f"repos/{self.repo}/actions/runs/{rid}/attempts/{attempt}", "--jq", ".conclusion"],
                                 check=True, capture_output=True, text=True)
        except (subprocess.CalledProcessError, OSError):
            return False
        return got.stdout.strip() == "success"

    def cached(self, name, fetch, as_json=True):
        path = os.path.join(self.cache, name)
        if os.path.exists(path):
            with open(path, encoding="utf-8", errors="replace") as f:
                return json.load(f) if as_json else f.read()
        if self.offline:
            return None
        try:
            data = fetch()
        except (Partial, Unserved):
            return None
        got = json.loads(data) if as_json else data  # parsed first, so a bad reply is never kept
        # atomic, so a killed run leaves no half-written entry for every later run to trust
        tmp = f"{path}.{os.getpid()}.tmp"
        with open(tmp, "w", encoding="utf-8") as f:
            f.write(data)
        os.replace(tmp, path)
        return got

    def runs(self, since, until, closed):
        """The finished runs created in the window, newest attempt each, in created order. The
        ledger lists every workflow; --workflow keeps a run by its name or its file's name. A
        closed window (--until given) needs a ledger synced past its end, else it is PARTIAL."""
        self.since = since
        got = self.sync("run ledger", "runs", "--since", stamp(since), *(["--until", stamp(until)] if closed else []))
        out = []
        for r in got or []:
            if r.get("status") != "completed":
                continue
            path = os.path.basename(r.get("path") or "")
            out.append({"databaseId": r["id"], "workflowName": r.get("workflow"), "workflowKey": path or r.get("workflow"),
                        "headBranch": r.get("branch"),
                        "headSha": r.get("sha"), "event": r.get("event"), "status": r["status"],
                        "conclusion": r.get("conclusion"), "createdAt": r["created_at"],
                        "attempt": r.get("attempt") or 1, "url": r.get("url")})
        return out

    def sync(self, label, verb, *args):
        """`schedules-sync <verb> <repo> args` parsed, or None (PARTIAL) when it fails."""
        down = False
        try:
            got = subprocess.run([SCHEDULES_SYNC, verb, self.repo, *args], capture_output=True, text=True)
            why = "" if got.returncode == 0 else ((got.stderr or got.stdout).strip()[:200] or f"exit {got.returncode}")
            down = got.returncode == LEDGER_DOWN
        except OSError as e:
            why = str(e)
        if why:
            self.fail(f"{label}: {why}", unreadable=down)
            return None
        return json.loads(got.stdout)

    def jobs(self, run, attempt):
        """An attempt's jobs from the job archive (`schedules-sync jobs`, its complete records of
        the window's runs, read on the first call; one that cannot be read is PARTIAL). The archive
        holds the attempt the run ledger saw finish, so an earlier attempt of a re-run (or one the
        archive has not completed yet) is read from gh, behind the cache, and counted in from_gh."""
        if self.archived is None:
            got = self.sync("job archive", "jobs", "--since", stamp(self.since))
            # The archive keeps a job's browser link as url; gh's own reads call it html_url.
            self.archived = {(r["run_id"], r["attempt"]): [{**j, "html_url": j.get("url")} for j in r["jobs"]]
                             for r in got or [] if r.get("complete") and r.get("forge", "github") == "github"}
        rid = run["databaseId"]
        if (rid, attempt) in self.archived:
            return self.archived[(rid, attempt)]
        self.from_gh += 1

        def fetch():
            # Every page, joined into one reply, so the cache holds the whole attempt.
            pages = json.loads(self.gh("api", f"repos/{self.repo}/actions/runs/{rid}/attempts/{attempt}/jobs?per_page={JOBS_PAGE}",
                                       "--paginate", "--slurp", skippable=lambda: self.green_attempt(rid, attempt)))
            return json.dumps({"jobs": [j for p in pages for j in p.get("jobs", [])]})
        data = self.cached(f"jobs-{rid}-{attempt}.json", fetch)
        return (data or {}).get("jobs", [])

    def annotations(self, job):
        return self.cached(f"ann-{job['id']}.json",
                           lambda: self.gh("api", f"repos/{self.repo}/check-runs/{job['id']}/annotations")) or []

    def junit(self, run, attempt):
        """The attempt's failed test cases (tier, suite, name, fullname, message) from its junit
        artifacts, read by hub_core::junit through `hub-cases failed`: [] when it uploaded none.
        A failed read is not PARTIAL: its jobs are read from annotations and the log, as before."""
        rid = run["databaseId"]
        if (rid, attempt) in self.junits:
            return self.junits[(rid, attempt)]

        def fetch():
            got = subprocess.run([HUB_CASES, "failed", "--repo", self.repo, "--run", str(rid), "--attempt", str(attempt)],
                                 capture_output=True, text=True)
            if got.returncode != 0:
                print(f"hub-cases failed {rid} {attempt}: {' '.join((got.stderr or '').split())[:200]}", file=sys.stderr)
                raise Unserved()
            try:
                json.loads(got.stdout)  # a reply that is not JSON is a failed read, never a traceback
            except ValueError:
                print(f"hub-cases failed {rid} {attempt}: not JSON: {' '.join(got.stdout.split())[:200]}", file=sys.stderr)
                raise Unserved()
            return got.stdout
        try:
            got = self.cached(f"junit-{rid}-{attempt}.json", fetch) or []
        except OSError as e:
            print(f"hub-cases: {e}", file=sys.stderr)
            got = []
        self.junits[(rid, attempt)] = got
        return got

    def log(self, job):
        try:
            return self.cached(f"log-{job['id']}.txt",
                               lambda: self.gh("run", "view", "-R", self.repo, "--job", str(job["id"]), "--log-failed"),
                               as_json=False) or ""
        except Missing:  # not cached: a log that turns up later is read by the next pass
            self.logs_missing.append(job["id"])
            return ""


def read_log(text):
    """The signature line, every error-looking line, and the exit code, from --log-failed output.

    Each line is "<job>\\t<step>\\t<timestamp> <text>". The ##[group] blocks hold the step's own
    script and env, echoed back, so they are skipped: an `echo ::error::` there is source, not output."""
    out, errors, code, in_group = [], [], None, False
    for raw in text.splitlines():
        line = ANSI.sub("", STAMP.sub("", raw.split("\t", 2)[-1])).strip()
        if line.startswith("##[group]"):
            in_group = True
        elif line.startswith("##[endgroup]"):
            in_group = False
        elif in_group or not line:
            continue
        elif line.startswith("##[error]"):
            msg = line[len("##[error]"):]
            m = re.search(r"exit code (\d+)", msg)
            if GENERIC.match(msg) and m:
                if code is None:
                    code, cut = int(m.group(1)), len(out)
            else:
                errors.append(msg)
        elif not line.startswith("##["):
            out.append(line)
    # The failing step ends at its exit-code line; what follows is post-job cleanup.
    out = out[:cut] if code is not None else out
    errors += [l for l in out if ERROR.search(l)]
    return (errors[0] if errors else (out[-1] if out else "")), errors[:5], code


def job_case(cases, job, jobs):
    """The first failed case of the job's tier: an artifact's tier (`junit-unit-0` is unit) is a
    word of the name of the job that uploaded it ("fast tier (unit 1/2)", "PlayMode 1"). Only when
    the job is the one red root job of that tier in the attempt: two red shards of a tier cannot say
    which uploaded which failure, and a job that started after another red job ended (a gate, read
    as derived) uploaded none, so both keep their annotations and log."""
    def words(j):
        return set(re.findall(r"[a-z0-9]+", j["name"].lower()))

    red = [j for j in jobs if j.get("conclusion") in ("failure", "timed_out")]

    def downstream(j):
        start = parse_time(j.get("started_at"))
        return any(o is not j and o.get("completed_at") and start and parse_time(o["completed_at"]) <= start for o in red)
    roots = [j for j in red if not downstream(j)]
    if job not in roots:
        return None
    mine = words(job)
    return next((c for c in cases if c.get("tier", "").lower() in mine
                 and sum(c["tier"].lower() in words(j) for j in roots) == 1), None)


def record(src, run, attempt, job, jobs):
    failed = [s["name"] for s in job.get("steps") or [] if s.get("conclusion") in ("failure", "timed_out")]
    notes = [a.get("message", "") for a in src.annotations(job) if a.get("annotation_level") == "failure"]
    said = [n for n in notes if not GENERIC.match(n.strip())]
    line, errors, code = read_log(src.log(job)) if not said else (said[0], said[:5], None)
    # A test that failed beside a disk hang is the red to read, so the hang never hides it.
    fails = [e for e in said or errors if e.startswith("FAIL") and not re.search(DISK_HANG, e)]
    if fails and any(re.search(DISK_HANG, e) for e in said or errors):
        said, line, errors = said and fails, fails[0], fails[:5]
    if not said and job["id"] in src.logs_missing:
        line = "(no log on GitHub)"  # its own signature, never merged with a blank-line one
    if code is None:
        codes = [int(m.group(1)) for n in notes for m in [re.search(r"exit code (\d+)", n)] if m]
        code = codes[0] if codes else None
    probe = " ".join([*said, line, f"exit code {code}" if code is not None else ""])
    if job.get("conclusion") == "timed_out" or re.search(TIMEOUT, probe):
        bucket, why = "timeout", "timeout"
    else:
        hit = next(((p, w) for p, w in INFRA if re.search(p, probe, re.I)), None)
        bucket, why = ("infra", hit[1]) if hit else (None, "")
        # The annotation that names the cause is the signature, not a generic one GitHub lists first
        # ("Executing the custom container implementation failed" leads every hook failure, ar-10238).
        line = next((n for n in said if hit and re.search(hit[0], n, re.I)), line)
    specific = bool(said or errors)
    # A test or check red whose junit names a failed case is that case: its name is the line and its
    # message and stack the errors. Infra and timeout keep their line; the bucket is read as before.
    case = job_case(src.junit(run, attempt), job, jobs) if bucket is None else None
    if case:
        name = case.get("fullname") or f"{case['suite']}: {case['name']}"
        text = [l.strip() for l in case.get("message", "").splitlines() if l.strip()]
        # bats leads with "(in test file x.bats, line N)"; the line after it is what failed
        said_line = next((l for l in text if not l.startswith("(in test file")), "")
        line, errors = (f"{name}: {said_line}" if said_line else name), text[:5]
        specific = True  # the case says what broke, so it is never read as derived
    step = failed[0] if failed else "(no failed step)"
    return {
        "run": run["databaseId"], "attempt": attempt, "url": job.get("html_url") or run.get("url"),
        "workflow": run["workflowName"], "workflow_key": run["workflowKey"], "branch": run["headBranch"], "sha": run["headSha"],
        "created": run["createdAt"], "job": job["name"], "job_key": normalize(job["name"]), "step": step,
        "runner": job.get("runner_name"), "started": job.get("started_at"), "completed": job.get("completed_at"),
        "line": line, "errors": errors, "exit_code": code, "why": why, "bucket": bucket,
        "case": name if case else None,
        "specific": specific, "signature": f"{run['workflowKey']} / {normalize(job['name'])} / {step} :: {normalize(line)}",
    }


def finish_buckets(records, pending):
    """Derived first (needs the whole attempt), then pending (a `pending` glob names the failed
    step), then test or check for what is left."""
    by_attempt = {}
    for r in records:
        by_attempt.setdefault((r["run"], r["attempt"]), []).append(r)
    for rs in by_attempt.values():
        for r in rs:
            if r["bucket"] or r["specific"]:
                continue
            start = parse_time(r["started"])
            earlier = [o for o in rs if o is not r and o["completed"] and start and parse_time(o["completed"]) <= start]
            if earlier:
                r["bucket"], r["why"] = "derived", "failed after " + ", ".join(sorted({o["job"] for o in earlier}))
    for r in records:
        if not r["bucket"] and any(fnmatch.fnmatchcase(r["step"].lower(), g) for g in pending):
            r["bucket"], r["why"] = "pending", PENDING_WHY
        elif not r["bucket"]:
            test = r.get("case") or TEST_STEP.search(r["step"]) or any(re.search(r"\bFAIL\b|\bFailed\b", e) for e in r["errors"])
            r["bucket"] = "test" if test else "check"


def collect(src, runs, pending):
    red = [r for r in runs if r["conclusion"] not in ("success", "cancelled", "skipped", "neutral", "action_required") or r.get("attempt", 1) > 1]
    red_ids = {r["databaseId"] for r in red}
    red_shas = {(r["workflowKey"], r["headSha"]) for r in red}
    records, greens = [], set()
    for run in runs:
        attempts = range(1, run.get("attempt", 1) + 1)
        is_red = run["databaseId"] in red_ids
        if not is_red and (run["workflowKey"], run["headSha"]) not in red_shas:
            continue
        for attempt in attempts:
            jobs = src.jobs(run, attempt)
            if not jobs and is_red and attempt == run.get("attempt", 1) and run["conclusion"] == "startup_failure":
                records.append({**record_stub(run, attempt), "bucket": "check", "why": "startup failure"})
            for job in jobs:
                # The exact name: shards "PlayMode 1" and "PlayMode 2" share a job_key, and a
                # green sibling shard is not the same job going green.
                key = (run["workflowKey"], run["headSha"], job["name"])
                if job.get("conclusion") == "success":
                    greens.add(key)
                elif is_red and job.get("conclusion") in ("failure", "timed_out"):
                    records.append(record(src, run, attempt, job, jobs))
    finish_buckets(records, pending)
    for r in records:
        r["green_sha"] = (r["workflow_key"], r["sha"], r["job"]) in greens
    return records


def record_stub(run, attempt):
    return {"run": run["databaseId"], "attempt": attempt, "url": run.get("url"), "workflow": run["workflowName"], "workflow_key": run["workflowKey"],
            "branch": run["headBranch"], "sha": run["headSha"], "created": run["createdAt"], "job": "(no jobs)",
            "job_key": "(no jobs)", "step": "(startup)", "runner": None, "started": None, "completed": None,
            "line": "startup failure", "errors": [], "exit_code": None, "case": None, "specific": True,
            "signature": f"{run['workflowKey']} / (no jobs) / (startup) :: startup failure"}


def analyse(runs, records, base, branches):
    on_main = {r["signature"] for r in records if r["branch"] == base and r["bucket"] != "derived"}
    for r in records:
        r["main"] = r["signature"] in on_main
    shown = [r for r in records if not branches or r["branch"] in branches or r["branch"] == base]
    roots = [r for r in shown if r["bucket"] != "derived"]
    first = {}
    for r in sorted(roots, key=lambda r: (r["completed"] or r["created"])):
        if r["bucket"] != "pending":
            first.setdefault(r["run"], r)
    pending = {r["run"] for r in roots if r["bucket"] == "pending"} - set(first)
    sigs = {}
    for r in roots:
        s = sigs.setdefault(r["signature"], {"signature": r["signature"], "bucket": r["bucket"], "why": r["why"],
                                             "runs": set(), "jobs": 0, "branches": set(), "main": r["main"],
                                             "green_sha": False, "first": r["created"], "last": r["created"], "sample": r["url"]})
        s["runs"].add(r["run"]); s["jobs"] += 1; s["branches"].add(r["branch"]); s["green_sha"] |= r["green_sha"]
        s["first"], s["last"] = min(s["first"], r["created"]), max(s["last"], r["created"])
    where = {}
    for r in first.values():
        w = r["signature"].split(" :: ")[0]
        where[w] = where.get(w, 0) + 1
    table = sorted(sigs.values(), key=lambda s: (-len(s["runs"]), -s["jobs"], s["signature"]))
    for s in table:
        s["runs"], s["branches"] = len(s["runs"]), sorted(s["branches"])
    scope = [r for r in runs if not branches or r["headBranch"] in branches or r["headBranch"] == base]
    buckets = {}
    for r in first.values():
        buckets[r["bucket"]] = buckets.get(r["bucket"], 0) + 1
    return {
        "runs": len(scope), "red_runs": len(first), "pending_runs": len(pending), "cancelled": sum(r["conclusion"] == "cancelled" for r in scope),
        "derived_jobs": sum(r["bucket"] == "derived" for r in shown), "buckets": buckets, "signatures": table,
        "where": sorted(where.items(), key=lambda kv: (-kv[1], kv[0])),
        "by_workflow": {wf: [sum(r["workflowKey"] == wf for r in scope),
                             len({x for x, r in first.items() if r["workflow_key"] == wf})]
                        for wf in sorted({r["workflowKey"] for r in scope})},
    }


def report(a, args, since, until, partial, logs_missing, unserved):
    print(f"ci-failures: {args.repo}, {stamp(since)} to {stamp(until)}" + (f"  PARTIAL: {partial}; counts are low" if partial else ""))
    if logs_missing:
        print(f"no log on GitHub for {len(logs_missing)} failed job(s), read from annotations and step: {', '.join(map(str, logs_missing))}")
    for call in unserved:
        print(f"a green attempt's jobs GitHub did not serve (red counts exact, a green@sha lead may be missing; read again next pass): {call}")
    pct = lambda n, d: f"{100 * n / d:.0f}%" if d else "-"
    print(f"runs: {a['runs']} finished, {a['red_runs']} red ({pct(a['red_runs'], a['runs'])}), "
          f"{a['pending_runs']} pending (red only on a check that waits for another run, not red), {a['cancelled']} cancelled (not red)")
    print("red by workflow: " + ", ".join(f"{wf} {red}/{n}" for wf, (n, red) in a["by_workflow"].items()))
    print("\nbucket    runs  share   (each red run counted once, by its first failed job)")
    for b in ("test", "check", "infra", "timeout"):
        if a["buckets"].get(b):
            print(f"{b:<9} {a['buckets'][b]:>4}  {pct(a['buckets'][b], a['red_runs']):>5}")
    print(f"derived jobs (failed only after another job did, not counted): {a['derived_jobs']}")
    print("\nruns  where (workflow file / job / failed step of each red run's first failed job)")
    for w, n in a["where"][: args.top]:
        print(f"{n:>4}  {w}")
    print(f"\nruns  jobs  bucket   {args.base[:4]:<4}  green@sha  branches  first        last         signature")
    for s in a["signatures"][: args.top]:
        print(f"{s['runs']:>4}  {s['jobs']:>4}  {s['bucket']:<7}  {'yes' if s['main'] else '-':<4}  "
              f"{'yes' if s['green_sha'] else '-':<9}  {len(s['branches']):>8}  {s['first'][5:16]:<11}  {s['last'][5:16]:<11}  {s['signature']}")
        print(f"{'':>20}{s['why'] + '  ' if s['why'] else ''}{s['sample']}")
    if len(a["signatures"]) > args.top:
        print(f"... {len(a['signatures']) - args.top} more (--top N, or --json)")


def main(argv):
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("--repo", required=True)
    p.add_argument("--workflow", action="append", default=[], help="workflow file or name; repeat; default every workflow")
    p.add_argument("--branch", action="append", default=[], help="report only these branches (the base is always read)")
    p.add_argument("--base", default="main")
    p.add_argument("--days", type=float, default=3)
    p.add_argument("--until", help="end of the window, UTC (2026-11-04T06:00:00Z); default now")
    p.add_argument("--cache")
    p.add_argument("--offline", action="store_true")
    p.add_argument("--json", action="store_true")
    p.add_argument("--top", type=int, default=25)
    args = p.parse_args(argv[1:])
    try:
        pending = pending_steps()
    except (ValueError, OSError, ImportError) as e:  # ClassRules, a missing rule file or lib, or a python without tomllib
        print(f"ci-failures: {e}", file=sys.stderr)
        return 2
    until = parse_time(args.until) if args.until else datetime.datetime.now(datetime.timezone.utc)
    since = until - datetime.timedelta(days=args.days)
    # a Sentinel probe's fix watermark (watch-companion-loop resolve): the runs before the fix are not its red
    fix = os.environ.get("SENTINEL_SINCE", "")
    if fix.isdigit() and int(fix) > 0:
        since = min(until, max(since, datetime.datetime.fromtimestamp(int(fix), datetime.timezone.utc)))
    cache = args.cache or os.path.expanduser(f"~/.cache/ci-failures/{args.repo.replace('/', '-')}")
    src = Source(args.repo, cache, args.offline)
    runs = src.runs(since, until, bool(args.until))
    if args.workflow:
        want = set(args.workflow)
        runs = [r for r in runs if r["workflowName"] in want or r["workflowKey"] in want]
    records = collect(src, runs, pending)
    a = analyse(runs, records, args.base, set(args.branch))
    if args.json:
        json.dump({"repo": args.repo, "since": stamp(since), "until": stamp(until), "partial": bool(src.partial),
                   "partial_why": src.partial,
                   "jobs_from_gh": src.from_gh, "logs_missing": src.logs_missing, "unserved": src.unserved, **a, "records": records}, sys.stdout, indent=1, default=str)
        print()
    else:
        report(a, args, since, until, src.partial, src.logs_missing, src.unserved)
    return 3 if src.partial else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
