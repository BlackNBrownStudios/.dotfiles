"""schedules-sync, constants and env knobs: every path, limit and pattern the other parts read.

A part of .local/bin/schedules-sync, which keeps `main` and the usage text; a part imports the ones below it, never above.
"""

import os
import re
from datetime import timedelta


HOME = os.path.expanduser("~")
GH = os.environ.get("SCHEDULES_GH", "gh")
PROJECT_MAP = os.environ.get("PROJECT_MAP", os.path.join(HOME, ".config/shared-hooks/project-map.json"))
STATE = os.environ.get(
    "SCHEDULES_STATE",
    os.path.join(os.environ.get("XDG_STATE_HOME") or os.path.join(HOME, ".local/state"), "schedules/state.json"),
)
LEDGER = os.environ.get(
    "SCHEDULES_RUNS_LEDGER",
    os.path.join(os.environ.get("XDG_STATE_HOME") or os.path.join(HOME, ".local/state"), "ci/runs.jsonl"),
)
SYNC = os.path.join(os.path.dirname(LEDGER), "sync.json")
# The gh wrapper's one shared reading of the REST budget, "<remaining> <reset epoch> <read at>"
# (fleet gh_budget.rs user_left): a pass keeps its reset with a budget error, which `runs` names.
GH_BUDGET = os.path.join(os.environ.get("GH_CALLS_DIR")
                         or os.path.join(os.environ.get("XDG_STATE_HOME") or os.path.join(HOME, ".local/state"), "gh-calls"), "budget")
JOBS_LEDGER = os.environ.get("SCHEDULES_JOBS_LEDGER", os.path.join(os.path.dirname(LEDGER), "jobs.jsonl"))
# The tag (or uploaded run) each dispatched release run's log names, for runs whose name does not
# carry it; the hub's release graph reads it beside the ledger (hub_core::release_graph).
RUN_TAGS = os.environ.get("SCHEDULES_RUN_TAGS", os.path.join(os.path.dirname(LEDGER), "run-tags.jsonl"))
# A step's env (TAG, RUN_ID) or a reusable workflow's input (tag), as the log echoes them.
LOG_NAMES = re.compile(rb"^\S+Z\s+(TAG|tag|RUN_ID): (\S+)\s*$", re.M)
JOBS_KEEP = timedelta(days=90)  # the job archive's window
# The class rules (ar-6126, .local/lib/ci-run-classes.py): the only place a run's class is decided.
# The file is the checkout's own, found from this package's real path (BIN_DIR), so it deploys with the script
# (a stowed copy under ~/.config would lag the merge); a test points at another with this variable.
BIN_DIR = os.path.normpath(os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", "..", "..", "bin"))  # .local/bin: the one place a path to a sibling tool or lib is derived
RUN_CLASSES = os.environ.get("SCHEDULES_RUN_CLASSES") or os.path.join(BIN_DIR, "../../.config/ci/run-classes.toml")
KUBECTL = os.environ.get("SCHEDULES_KUBECTL", "kubectl")
QUARANTINE = os.environ.get("SCHEDULES_QUARANTINE", os.path.join(os.path.dirname(LEDGER), "quarantine.json"))
# The repo's own quarantine reader and list, at their repo paths; a repo whose base has both has a lane.
QUARANTINE_FILES = ("scripts/test/quarantine.py", "config/ci/quarantine.txt")
# The directories listed for them, the reader's first: a base without it costs one call. From the reader's
# the cache keeps the modules it imports at any depth (nightly.import_closure); from the list's, every file,
# as the reader opens its config by path (config_paths places each from the repo root two levels above itself).
QUARANTINE_DIRS = tuple(dict.fromkeys(os.path.dirname(p) for p in QUARANTINE_FILES))
# What import_closure keeps from the reader's directory; bump it when that changes, so a lane cached under
# the old rule drops its etags and lists again (2: the files a module names by a string literal, ar-9503).
QUARANTINE_CLOSURE = 2
QUARANTINE_RECHECK = timedelta(days=1)  # how often a repo with no quarantine is asked again
NIGHT_FILE = "config/ci/nightly.json"  # the repo's night set: which workflows the nightly runs (night, then wide) or holds
NIGHT_BROKEN = f"{NIGHT_FILE}: not a JSON object"  # the error a broken file keeps until its sha moves
# The nightly: the full run's title (playground scripts/test/last-nightly.py TITLES), its joined
# summary, uploaded only when every shard reported (test.yml playmode-report), and each job's
# suite output, where results.py names a quarantined test that passed.
NIGHT_TITLE = "Tests (all)"
NIGHT_SUMMARY = "playmode-summary"
NIGHT_LOGS = "test-runs-"
NIGHT_LOOKS = 5  # finished nightlies a pass asks for artifacts, newest first
KNOWN_RED = re.compile(r"\b(\d+) known red\b")
NOW_PASSES = re.compile(r"^==> known red now passes, take it off \S+: (.+)$", re.M)
KNOWN_FAILS = re.compile(r"^\s+KNOWN\s+(.+) \(\d+(?:\.\d+)?s\)$", re.M)  # results.py's line for a known red that failed
# The exporter's changes feed, through the API server's Service proxy: no ingress, and the
# kubeconfig this machine already has is the credential.
FEED = "/api/v1/namespaces/monitoring/services/github-runner-exporter:9320/proxy/api/ci/details"
FEED_LIMIT = 100  # limit(size): records in one feed page; the pager reads on from the cursor
FEED_PAGES = 50  # a cold 24h window is ~1,500 runs; this bounds one pass at 5,000
# gh calls a pass may spend on job detail it reads itself, newest run first; the rest waits for
# the next pass. Live is the last day of repos outside the exporter's; backfill is older runs of
# any repo, apart so a cold 30-day ledger never starves a live run.
BACKFILL_CALLS = int(os.environ.get("SCHEDULES_BACKFILL_CALLS", "20"))
LIST_PAGES = 10  # a repo's runs in one open status, 100 a page; one still unseen is read by id
GAP_MIN_SLICE = timedelta(minutes=30)  # a feed gap's created range is halved no finer than this (created_runs)
# gh calls a pass may spend on one repo's feed gap; the rest waits for the next pass (gap_since). Ten is one full range.
GAP_CALLS = int(os.environ.get("SCHEDULES_GAP_CALLS", "30"))
# An attempt's jobs a page (fetch_jobs): GitHub's default. A bigger page can be one GitHub never serves: run
# 47977256956 attempt 2 (65 jobs) answered 502 to every per_page=65 or 100 read, served pages of 50 and 30 (ar-2940).
JOBS_PAGE = 30
ATTEMPT_READS = 50  # a repo's superseded attempts read a pass: the first pass after ar-4126 met about 200 in one repo
# When a GitHub repo's job detail is late (jobs_late): of the runs in the feed's window that ended over JOBS_LATE ago,
# more than JOBS_LATE_MIN and JOBS_LATE_SHARE of them have no complete record. A share, not one run's age: on a good
# day (2026-12-30, 5,431 runs) a record came 31 min after the run's end at p95 but 303 min at p99, and with the
# exporter's job reads stopped 3 of 4 runs had none for 15 h (ar-13425).
JOBS_LATE = timedelta(hours=1)
JOBS_LATE_SHARE = 0.1
JOBS_LATE_MIN = 5
JOB_KEYS = ("id", "name", "conclusion", "runner_name", "labels", "created_at", "started_at", "completed_at")
STEP_KEYS = ("number", "name", "conclusion", "started_at", "completed_at")
CURL = os.environ.get("SCHEDULES_CURL", "curl")
RBW = os.environ.get("SCHEDULES_RBW", "rbw")
FORGEJO_ENTRY = os.environ.get("SCHEDULES_FORGEJO_ENTRY", "forgejo_repo_admin")
FORGEJO_TOKEN_BIN = os.path.join(BIN_DIR, "forgejo-token")
FJ_PAGE = 50  # Forgejo's MAX_RESPONSE_ITEMS caps every list page at 50
FJ_DONE = ("success", "failure", "cancelled", "skipped")
# Forgejo job pages a pass may read (one POST per job), newest run first; the rest waits for the
# next pass. Forgejo is ours, so it publishes no limit: this is the pass's own budget, read
# 2026-11-20 at about 0.2 s a call on the LAN. A 429 or 5xx ends the pass's reads (no retry here);
# the next pass, ten minutes on, is the backoff.
FJ_JOB_CALLS = int(os.environ.get("SCHEDULES_FJ_JOB_CALLS", "150"))
# A plain-text 403 "Forbidden" comes from the proxy in front of Forgejo, whose own API errors are JSON:
# the CrowdSec bouncer, as so_forgejo_get in lib/origin-repo.sh says. fj() sends such a GET again,
# FJ_GATE_TRIES in all, waits doubling from FJ_GATE_WAIT seconds, the rule so_forgejo_get keeps. Out
# of tries, the bouncer refuses this machine, so the host is in FJ_DOWN for the rest of the pass.
FJ_GATE_TRIES = 4
FJ_GATE_WAIT = float(os.environ.get("SCHEDULES_FJ_GATE_WAIT", "5"))
# {host: why it is down}, set by the first read that finds it so: every later read of the pass fails at once.
# Each waiting out its own timeout spent the pass budget before the last repos were read (ar-13233).
FJ_DOWN = {}
KEEP = timedelta(days=30)  # the ledger's window, and how far back a cold pass reads
RUNS_KEPT = int(os.environ.get("SCHEDULES_RUNS", "14"))
PER_PAGE = int(os.environ.get("SCHEDULES_PER_PAGE", "100"))
MAX_PAGES = 20  # limit(size): pages one read takes, enough for a cold start of a busy repo
GH_JOB_TIMEOUT_MIN = 360  # GitHub's default timeout-minutes for a job that sets none
OVERLAP = timedelta(hours=1)  # re-read this far behind the last sync
FAILED = ("failure", "timed_out")
GH_CALL_TIMEOUT_S = 60  # a guard: one hung call must not eat the whole pass
# A pass starts no repo past this many seconds, so a slow forge cannot have the unit's TimeoutStartSec
# (600) kill it: the repos left keep their last sync and are the next pass's (ar-3605, 2026-12-05).
PASS_BUDGET_S = int(os.environ.get("SCHEDULES_PASS_BUDGET_S", "480"))
STALE = timedelta(minutes=30)  # three missed 10-minute passes
RUN_OPTS = {"--branch", "--since", "--until"}
# How long a night member's full run may stay unfinished before a nightly: hold stops waiting on
# it: night.sh gives up on a pass within 12 h, and a hung run is the nightly watch's red, not a hold.
NIGHT_TIMEOUT = timedelta(hours=12)
# How long past the core step's end a nightly: hold waits for a wide run to appear: night.sh starts
# the wide step within a minute (its poll) and a sync records it within 10; one that never comes
# was skipped (it already passed that commit), and no event says so.
WIDE_START = timedelta(minutes=30)
PRS_ONLY = "prs-only"  # a tracker with prsOnly: the PR store reads the repo, nothing else does
LIB_DIR = os.path.join(BIN_DIR, "..", "lib")  # .local/lib: the shared shell and Python helpers
WAKE_LIB = os.path.join(LIB_DIR, "dispatch-wake.sh")
