#!/usr/bin/env bash
# hosted-busy.sh - how long the line is on each side of the runner split, GitHub-hosted and the home pool.
#
#   hosted-busy.sh [<run id to skip>]
#                                   prints "<hosted> <home waiting> <home running>", counted over every tests.yml
#                                   run of $GITHUB_REPOSITORY that is not completed (queued, in_progress,
#                                   waiting, pending, requested) but the skipped one. hosted: the jobs not
#                                   yet completed whose labels name a GitHub-hosted image (ubuntu-*,
#                                   windows-*, macos-*; a queued one counts: it waits for the same slots),
#                                   plus the hosted shards a run's weights job planned whose fast jobs do
#                                   not exist yet and whose queue-bin job is not waiting for a runner (its
#                                   "hosted shards" notice). home running: the jobs in progress on the
#                                   runner set $HOME_LABELS names (a JSON list, the set the fast shards
#                                   take; unset, any runner but hosted), so a backlog on the rust set
#                                   is no line for a shard. home waiting: the jobs on it not started,
#                                   0 when none has waited past STUCK_S (pods starting), plus, always,
#                                   the shards planned for that set whose fast jobs do not exist yet (a
#                                   run's "pool shards" notice, read also while queue-bin waits: they
#                                   queue at home; its "home set" notice names their set, and a run with
#                                   none counts toward every set). When none has waited past STUCK_S
#                                   those planned shards are in home running as well: the pool will
#                                   start them, so they are a line that moves.
#                                   Reads the API at $GITHUB_API_URL with
#                                   $GH_TOKEN and says on stderr how much of that token's hourly
#                                   budget is left; a failed run list, a refused call (401, 403, 404, 422) or more runs
#                                   unreadable than read fails the script, never a guess of 0; a run
#                                   GitHub cannot list is left out, with a warning naming it
#
# Why: GitHub's hosted cap (60 jobs on the owning org's Team plan) is shared by every run on
# the account, so a run that sized its hosted shards as if it were alone queued behind the others:
# 2026-12-07 18:47Z, 227 jobs waiting on hosted with the home pool 84% free. tests.yml's weights job
# hands the three numbers to tests/shard.sh --matrix, which sends each shard to the side that starts it
# sooner. Why the home line: with hosted's free slots alone, a run that found hosted full sent every
# shard home however long that line was; on 2026-12-22 at 22:40Z 114 fast shards waited at home while
# hosted ran 6 of its 60 (ar-11395).
# The count is a lower bound: hosted jobs of other workflows (hosted-image.yml's seeder) and of
# the org's other repos are not read; those repos run on their own home runners, so they rarely
# hold a hosted slot, and a slot they do hold only queues a shard of ours briefly.
# Only tests.yml runs are read; the other workflows run on the
# pool. A run is queued whenever none of its jobs runs, which includes a run between jobs: its
# weights job done and every next job waiting on a saturated pool. Why: run 48226349678
# (2026-12-09 04:11Z) read 0 busy while 48226006039 sat queued with 39 hosted shards planned; both
# sent 39 hosted, and 12 waited over two minutes. The run's token has 1,000 calls an hour for the
# whole repo, and the count spends one list call, one call per listed run on every PR run, and one
# more per run that has planned but not yet created its shards.
# A planned run's shards: fast needs queue-bin, which waits on the job-pod pool, so its jobs are
# created up to minutes after its weights job counted, and until then the jobs list shows none of
# them. Its weights job puts its hosted count in a notice annotation, "hosted shards", read here
# once queue-bin runs (a run whose queue-bin still waits for a pod holds no hosted slot; count_run says why).
# Why: run 48212092763 (2026-12-09) planned in the same minute as 48212213827, both read 15-16
# slots free, and 9 of its hosted shards waited over two minutes.
# A transient failure is retried, never guessed: a 5xx, 408 or 429 from the API, or a call curl
# could not finish (a timeout, a reset, no route), waits 2, 4, 8, 16 then 32 s and asks again, so
# the five waits (62 s) outlast a 35 s API outage (2026-12-09 03:22Z, runs 48219836612,
# 48220353156, 48220302840: curl's --retry 2 spans about 10 s, so each count failed, tests.yml sent
# every shard to the pool, and 25 waited up to 523 s). Every call shares one deadline,
# DEADLINE_S seconds from the script's start: 90, or less when tests.yml passes less, which it
# does when the weights job's timeout-minutes leaves less after the pick (ar-8947: 90 s after a slow
# pick ran past the guard, runs 48730403368 and 48732841926, so the job was cut before its fallback
# ran). No attempt or retry starts past it, and the last one gets at least 5 s, so a slow API
# cannot stretch the count either. Any other status (401, 403,
# 404, 422), or a curl exit that is not a network failure, fails at once and fails the script.
# A re-run (run_attempt over 1) is read RERUN_PAGE jobs at a time: GitHub took 10 to 22 s to list a
# re-run's 71 jobs in one page, at its own time limit, and answered 502 or cut the stream (curl
# exit 92), against 0.8 s for the 71 jobs of a first attempt and 3.8 s for 25 of a re-run's. A run
# that still cannot be read is left out of the count, so hosted may be overfilled by that one run's
# shards, which wait minutes. Why: on 2026-12-22 from 17:51Z two re-runs waiting on their rust
# jobs (51115915818, 51103042548) failed the whole count of other runs, each sent its shards to the
# pool, and hosted ran 0 to 2 jobs while 170 to 400 waited at home (hc-2328).
# Limits: it reads the 100 newest runs (a run still waiting behind 100 newer ones is unseen; about
# 8 start an hour) and 100 jobs of a first attempt (a tests.yml run has about 70), and a run is
# unseen from its count until its weights job ends (tests.yml counts after the pick, in the job's
# last step, so that is this count's own time, about 10 s and DEADLINE_S at worst, plus a few
# seconds), so two runs counting in that window read the same count and a burst can overfill
# hosted by one run's share; those jobs queue on hosted until a slot frees. A run is unseen as
# well while its queue-bin job waits for a pod, so when the pool frees several at once their
# shards can overfill hosted the same way, for the minutes hosted jobs take. A run on a
# workflow from before the notice plans unseen, as before it. Each attempt is capped at 20 s and the
# whole count at DEADLINE_S, so a down API fails the count inside the weights job's 5 minutes;
# tests.yml then runs that pick wholly on the pool with a warning.
set -euo pipefail

: "${GITHUB_REPOSITORY:?}" "${GH_TOKEN:?}"
api=${GITHUB_API_URL:-https://api.github.com}/repos/$GITHUB_REPOSITORY
skip=${1-}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Seconds from the script's start after which no call or retry begins: at most 90, so a down API
# holds the weights job, and every shard behind it, no longer than that; less when the caller has
# less left (tests.yml passes what the weights job's guard leaves).
DEADLINE_S=90
if [ -n "${HOSTED_BUSY_DEADLINE_S:-}" ] && ((HOSTED_BUSY_DEADLINE_S < DEADLINE_S)); then
  DEADLINE_S=$HOSTED_BUSY_DEADLINE_S
fi

# gh_get <path> [curl option...]: one GET, its body on stdout. The URL goes last, where
# tests/unit/hosted_busy.bats's stub reads it. A transient failure waits and retries (the header
# comment gives the schedule and why); the sleep is a backoff delay, GitHub signals no recovery.
# Returns 1 when the API refuses the call, UNREAD when it stayed unreadable.
UNREAD=75
gh_get() {
  local path=$1 out="$tmp/get.$BASHPID" code rc delay budget
  shift
  for delay in 2 4 8 16 32 stop; do
    rc=0
    # A call that starts past the deadline (a slow list before the per-run calls, or a deadline
    # already spent when tests.yml started the count) is not made: the job has no time for it.
    if ((SECONDS >= DEADLINE_S)); then
      echo "hosted-busy.sh: GET $path not made, the ${DEADLINE_S}s deadline has passed" >&2
      return "$UNREAD"
    fi
    # An attempt gets 20 s, or what is left of the deadline (at least 5 s), so a slow API cannot
    # stretch the count past the weights job's guard by a string of 20 s attempts.
    budget=$((DEADLINE_S - SECONDS))
    ((budget < 5)) && budget=5
    ((budget > 20)) && budget=20
    code=$(curl -sS --max-time "$budget" -o "$out" -w '%{http_code}' -H "Authorization: Bearer $GH_TOKEN" -H 'Accept: application/vnd.github+json' "$@" "$api/$path") || rc=$?
    if [ "$rc" = 0 ] && [[ $code == 2* ]]; then
      cat "$out"
      return 0
    fi
    # A status that is not transient (401, 403, 404, 422) or a curl exit that is not a network
    # failure (3 bad URL, 60 certificate, 77 CA file) will not change on a retry.
    if [ "$rc" = 0 ] && ! [[ $code == 5* || $code == 408 || $code == 429 ]]; then
      echo "hosted-busy.sh: GET $path returned $code: $(jq -r '.message // empty' "$out" 2>/dev/null | cut -c1-200)" >&2
      return 1
    fi
    if [ "$rc" != 0 ] && ! [[ " 5 6 7 18 28 35 52 55 56 92 " == *" $rc "* ]]; then
      echo "hosted-busy.sh: GET $path failed with curl exit $rc, not retried" >&2
      return 1
    fi
    if [ "$delay" = stop ] || ((SECONDS + delay >= DEADLINE_S)); then
      echo "hosted-busy.sh: GET $path still failing (curl exit $rc, status $code), giving up" >&2
      return "$UNREAD"
    fi
    echo "hosted-busy.sh: GET $path failed (curl exit $rc, status $code), retrying in ${delay}s" >&2
    sleep "$delay"
  done
}

# One unfiltered list, never one list per status: a run flips between queued and in_progress as its
# jobs end and start, so two status lists are two snapshots and a run that moves between the calls
# is in neither. Why: run 48630138495 (2026-12-10 19:38Z) read 31 of 68 and missed 48630299067's 37
# planned shards, whose queue-bin job started 8 s before (queued -> in_progress between the calls).
# A run that is not completed (queued, in_progress, waiting, pending, requested) holds its planned
# slots once its queue-bin job runs (count_run). A not-yet-running one that has not been updated
# within WAITING_FRESH_S is stuck or abandoned: its jobs are not read. The bound is GitHub's own:
# a job no runner takes in 24 hours fails.
WAITING_FRESH_S=86400
gh_get "actions/workflows/tests.yml/runs?per_page=100" -D "$tmp/headers" >"$tmp/runs"
left=$(awk -F': *' 'tolower($1) == "x-ratelimit-remaining" { print $2 + 0 }' "$tmp/headers" 2>/dev/null || true)
echo "hosted-busy.sh: ${left:-unknown} calls left this hour on the run's token" >&2
# The list is cut at 100 runs: when it is cut and its oldest run is still live, older live runs may be unseen.
jq -e '.total_count > (.workflow_runs | length) and (.workflow_runs | length > 0) and (.workflow_runs[-1].status != "completed")' "$tmp/runs" >/dev/null &&
  echo "hosted-busy.sh: the 100 newest runs are not all done, so an older waiting run may be unseen" >&2
# Each line is "<run id> <attempt>".
runs=$(jq -r --argjson fresh "$WAITING_FRESH_S" '.workflow_runs[] # bounded: a constant number of seconds
  | select(.status != "completed" and (.status == "in_progress" or .updated_at == null or (now - (.updated_at | fromdate)) < $fresh)) | "\(.id) \(.run_attempt // 1)"' "$tmp/runs" |
  awk -v skip="$skip" '$1 != skip && !seen[$1]++')

# run_jobs <run id> <attempt>: the run's jobs as {total_count, jobs}: one page of 100 for a first
# attempt, every page of RERUN_PAGE for a re-run (the header comment says why). The loop
# follows the newest page's total, since a run creates jobs while its pages are read.
RERUN_PAGE=25
run_jobs() {
  local r=$1 page=1 total
  if (($2 == 1)); then
    gh_get "actions/runs/$r/jobs?filter=latest&per_page=100"
    return
  fi
  gh_get "actions/runs/$r/jobs?filter=latest&per_page=$RERUN_PAGE" >"$tmp/p$r.1"
  total=$(jq -e '.total_count' "$tmp/p$r.1")
  while ((page * RERUN_PAGE < total)); do
    page=$((page + 1))
    gh_get "actions/runs/$r/jobs?filter=latest&per_page=$RERUN_PAGE&page=$page" >"$tmp/p$r.$page"
    total=$(jq -e '.total_count' "$tmp/p$r.$page")
  done
  jq -s '{total_count: (map(.total_count) | max), jobs: map(.jobs) | add}' "$tmp/p$r."*
}

# A home job queued this long waits for a runner, not for its pod to start. measured: home waits before
# the 2026-12-22 jam had a median of 20 to 71 s; in it the median age of a waiting job was 625 s.
STUCK_S=120

# count_run <run id> <attempt>: "<hosted> <home listed waiting> <home running> <home waiting past STUCK_S> <home planned>", one run's
# share: its listed jobs plus, when it planned shards it has not created yet, its weights job's notices. Planned shards stay apart
# from listed ones: with none stuck, the listed are pods starting and drop out, but a planned shard is a job still to come (ar-11468). A job's id is its check run's,
# whose annotations hold the notices.
count_run() {
  local r=$1 n waiting running stuck planned=0 ids k j a
  run_jobs "$r" "$2" >"$tmp/$r"
  n=$(jq -e '[.jobs[] | select(.status != "completed" and any(.labels[]; test("^(ubuntu|windows|macos)-")))] | length' "$tmp/$r")
  read -r waiting running stuck < <(jq -r --arg stuck "$STUCK_S" '
    ([env.HOME_LABELS // "" | select(. != "") | fromjson] | flatten) as $set
    | [.jobs[] | select(.status != "completed" and (.labels | length > 0) and (any(.labels[]; test("^(ubuntu|windows|macos)-")) | not) and ($set - .labels == []))]
    | map(select(.status != "in_progress")) as $w
    | "\($w | length) \(length - ($w | length)) \($w | map(select(.created_at == null or now - (.created_at | fromdate) > ($stuck | tonumber))) | length)"' "$tmp/$r")
  # Planned, not created: weights done or still finishing (none yet reads 0: run 48355239007 read
  # none 6 s after the step that wrote it ended, 4 s before its job did) and no fast job listed, not even fast's skipped one. A list cut at 100
  # jobs holds fast's, unseen: nothing but fast takes a run that far. A run whose queue-bin job is
  # listed and neither running nor done (queued, waiting, pending, requested, or any status GitHub
  # adds before a runner takes it) holds no hosted slot now: its
  # shards take hosted only once queue-bin gets a pod, and from then on its notice counts. Its pool
  # shards still count as waiting: they will queue at home behind queue-bin (ar-9053). Why the hosted side not: with
  # the pool saturated, those runs waited hours and their notices added up past the cap, so every
  # new run read hosted as full and sent its shards to the pool, deepening the wait: run
  # 48911605901 (2026-12-12 01:19Z) read 222 busy of the cap 60 with no hosted job queued or
  # running and about 1,075 pool jobs queued, and the merge queue stalled (ar-9179). The job names
  # are tests.yml's (tests/unit/hosted_busy.bats pins all three).
  # Each id comes as "both:<id>" or, for a run whose queue-bin waits, "pool:<id>".
  ids=$(jq -r 'if .total_count > (.jobs | length) or any(.jobs[]; (.name // "") | startswith("fast tier (")) then empty
    else (if any(.jobs[]; .name == "fleet front binaries" and .status != "in_progress" and .status != "completed") then "pool" else "both" end) as $k
      | .jobs[] | select(.name == "shard weights" and (.conclusion == "success" or .status != "completed")) | "\($k):\(.id)" end' "$tmp/$r")
  for k in $ids; do
    j=${k#*:}
    gh_get "check-runs/$j/annotations?per_page=100" >"$tmp/a$j"
    if [ "${k%%:*}" = both ]; then
      a=$(jq -e '[.[] | select(.title == "hosted shards") | .message | tonumber] | last // 0' "$tmp/a$j")
      n=$((n + a))
    fi
    # Another set's shards are no line here: a merge queue run's take LINUX_RUNNER_JOB_POD_QUEUE's set (ar-11442).
    a=$(jq -e '(env.HOME_LABELS // "") as $set | ([.[] | select(.title == "home set") | .message] | last // "") as $its
      | if $set != "" and $its != "" and $its != $set then 0
        else [.[] | select(.title == "pool shards") | .message | tonumber] | last // 0 end' "$tmp/a$j")
    planned=$((planned + a))
  done
  echo "$n $waiting $running $stuck $planned"
}

# Each run's calls in one background job, all runs at once, so this stays a second or two. A run that
# stayed unreadable is left out; a refused call, or more runs unreadable than read, fails the count.
declare -A pids=()
while read -r r attempt; do
  [ -n "$r" ] || continue
  count_run "$r" "$attempt" >"$tmp/n$r" &
  pids[$r]=$!
done <<<"$runs"
busy=0 waiting=0 running=0 stuck=0 planned=0 unread=0
for r in "${!pids[@]}"; do
  rc=0
  wait "${pids[$r]}" || rc=$?
  if [ "$rc" = "$UNREAD" ]; then
    echo "::warning::hosted-busy.sh: run $r could not be read, so its jobs are not in the count" >&2
    unread=$((unread + 1))
    continue
  fi
  [ "$rc" = 0 ] || exit 1
  read -r n w g o p <"$tmp/n$r"
  busy=$((busy + n)) waiting=$((waiting + w)) running=$((running + g)) stuck=$((stuck + o)) planned=$((planned + p))
done
if ((unread * 2 > ${#pids[@]})); then
  echo "hosted-busy.sh: $unread of the ${#pids[@]} live runs could not be read" >&2
  exit 1
fi
# Nothing stuck: the pool starts what it is given, so what it lists as waiting is pods starting, no line,
# and the shards planned for it count as jobs it runs too. Why: tests/shard.sh reads waiting jobs with none
# running as a pool that is not moving, so 51 planned for an idle set sent every shard hosted (ar-11468).
if ((stuck == 0)); then waiting=0 running=$((running + planned)); fi
echo "$busy $((waiting + planned)) $running"
