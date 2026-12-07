# shellcheck shell=bash disable=SC2034  # MAIN_STREAKS is for the scripts that source this
# main-state.sh - how a branch's CI runs read as red or green, for fleet-sessions (main_health)
# and fleet-bench (the cleanup hold check), so the two cannot disagree about when a red started.

# MAIN_STREAKS: a jq program, gh run fields (any order) in, one object out per workflow whose latest
# decided run is red: {workflow, red, green}. red is the first run of the red streak, green the
# last green before it, null when none is in view; then red is the oldest red in view, which
# slides as runs age out. A cancelled or skipped run decides nothing, so it neither hides a red
# nor reads as green, and nor does one main_setup_only stamped setupOnly (red only in setup).
# A workflow is its file (workflowPath): workflowName follows the file's run-name, so a
# retitled workflow would leave its old title red for as long as that run is in view.
# workflow is the title of the first red, so the fact holds still while the streak runs on.
MAIN_STREAKS='map(select(.status == "completed"
                    and (.conclusion | test("^(success|failure|timed_out|startup_failure)$"))
                    and (.setupOnly | not)))
    | group_by(.workflowPath)[] | sort_by(.createdAt) | reverse
    | select(.[0].conclusion != "success")
    | (map(.conclusion == "success") | index(true)) as $g
    | (if $g == null then .[-1] else .[$g - 1] end) as $red
    | {workflow: $red.workflowName, red: $red, green: (if $g == null then null else .[$g] end)}'

# MAIN_LIVE: a jq program, runs in, the runs of each workflow that ran in the MAIN_STALE_HOURS
# before the newest run; put it before MAIN_STREAKS. A parked or retired workflow runs no more, so
# its last red would read as a red branch for the run ledger's 30 days: unity-core-playground parked
# Multi, HD, Soak and Slim tour on 2026-11-12. Counted from the newest run, not now, so a quiet repo,
# or one whose scheduler stopped every workflow, keeps its red. A run with no createdAt keeps no
# workflow live; with none dated, every run passes.
: "${MAIN_STALE_HOURS:=72}"
MAIN_LIVE='(map(.createdAt // empty) | max) as $newest
    | if $newest == null then . else
        ($newest | fromdateiso8601 - '"$MAIN_STALE_HOURS"' * 3600 | todate) as $since
        | (map(select((.createdAt // "") >= $since) | .workflowPath) | unique) as $live
        | map(select(.workflowPath as $p | any($live[]; . == $p)))
      end'

: "${MAIN_CACHE:=${XDG_CACHE_HOME:-$HOME/.cache}/fleet}"
# The run ledger's and the PR store's one reader (schedules-sync runs, prs); the sibling in this tree,
# so a worktree's scripts read through its own copy.
: "${SCHEDULES_SYNC:=$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../bin/schedules-sync}"

# main_runs <owner/repo> [branch] -> the branch's runs (every branch's without one) in gh run list field names, from the run
# ledger (~/.local/state/ci/runs.jsonl), never actions/runs: schedules-sync is its one writer and
# keeps it within 10 minutes. rc 1 when the ledger cannot answer for the repo (not synced in 30
# minutes, or unreadable), so the caller reads unknown, never green; rc 4 when that is for a cause
# every repo shares (no sync pass, a GitHub rate limit, the exporter feed: schedules-sync runs' exit 5),
# its `ledger down: <cause>[, resets <ISO>]` the first line of its stderr (schedules-sync's, passed
# through: a caller keeps or drops it), so a caller shows one outage, not one unknown per repo
# (ar-230); rc 3, and nothing, for a repo the ledger does not sync (`schedules-sync repos` is the
# one list of watched repos), which the caller decides.
main_runs() {
  local runs rc=0
  runs="$("$SCHEDULES_SYNC" runs "$1" ${2:+--branch "$2"})" || rc=$?
  case $rc in 0) ;; 3) return 3 ;; 5) return 4 ;; *) return 1 ;; esac
  jq -ce 'map({id, attempt, event, workflowName: .workflow, workflowPath: .path, headBranch: .branch, status, conclusion, headSha: .sha, createdAt: .created_at})' <<<"$runs"
}

# MAIN_SETUP_STEPS: the steps that only set a job up. A job whose first failed step is one of these never ran
# the code, and a step after it that failed is an `if: always()` one with nothing to work on (Upload JUnit,
# a secret scan with no checkout), so its red says nothing about the commit.
: "${MAIN_SETUP_STEPS:=^(Set up job|Set up runner|Initialize containers|Run actions/checkout(@.*)?)$}"

# main_setup_only <owner/repo> -> the runs on stdin (main_runs rows, one branch) with setupOnly: true on each
# failed run that failed only in setup, which MAIN_STREAKS and main_state then pass over as undecided. Such a
# run is one whose job record (`schedules-sync jobs`, the same attempt, complete) holds no timed-out job, at
# least one job that failed in MAIN_SETUP_STEPS, and no other failed job but a rollup: one that started once
# every job that passed or failed in setup had finished, as a gate job with `if: always()` over its needs does.
# A failed job with no steps in the record is a real red: the exporter's records can hold none for a job that
# ran for minutes (dotfiles 47239754469 attempt 2). 2026-11-30: dotfiles shell tests 46504212196 @0ed8f278 failed on a
# GnuTLS fetch in one shard's checkout and 46507473803 @522c2cfa in a container hook; each read as a red main
# and stalled the session that merged #4187, with nothing to fix (ar-8046). Only the failed runs newer than
# their workflow's newest success are read, in one jobs read from the oldest of them: an older red is behind a
# green already. A run with no complete job record yet, or a jobs read that fails, stays decided, as before.
main_setup_only() {
  local runs since jobs out
  runs="$(cat)"
  since="$(jq -r '[group_by(.workflowPath)[] | sort_by(.createdAt)
      | ((map(.conclusion == "success") | rindex(true)) // -1) as $g | .[$g + 1:][]
      | select(.status == "completed" and .conclusion == "failure") | .createdAt // empty] | min // empty' <<<"$runs")"
  if [ -z "$since" ] || ! jobs="$("$SCHEDULES_SYNC" jobs "$1" --since "$since" 2>/dev/null)"; then
    printf '%s\n' "$runs"; return
  fi
  # The jobs on stdin and the runs from a file: either can pass the size one argument may take.
  out="$(jq -c --arg setup "$MAIN_SETUP_STEPS" --slurpfile runs <(printf '%s\n' "$runs") '
    def setup: (.steps // []) as $s | ($s | map(.conclusion == "failure") | index(true)) as $i
      | $i != null and ($s[$i].name | test($setup));
    (map(select(.complete) | .jobs as $j
      | ($j | map(select(.conclusion == "failure" and setup))) as $root
      | ([$j[] | select(.conclusion == "success" or (.conclusion == "failure" and setup)) | .completed_at // empty] | max) as $done
      | {key: "\(.run_id):\(.attempt)",
         value: (($root | length) > 0 and all($j[]; .conclusion != "timed_out")
                 and all($j[] | select(.conclusion == "failure" and (setup | not)); (.started_at // "") >= $done))})
      | from_entries) as $only
    | $runs[0] | map(if .conclusion == "failure" and $only["\(.id):\(.attempt // 1)"] then .setupOnly = true else . end)' <<<"$jobs")" \
    && [ -n "$out" ] || out="$runs"
  printf '%s\n' "$out"
}

# pr_store <store key> [prs args] -> the PR store's rows (`schedules-sync prs`, JSON array: --state, --since,
# --branch, --checks) for the repo, the one reader of it for the bash callers; the key is origin_store_name's.
# rc as main_runs: 1 when the store cannot answer (stale, or any failure: the caller reads unknown, never
# none), 3, and nothing, for a repo it does not list, which the caller decides. stderr is the reader's own.
pr_store() {
  local out rc=0
  out="$("$SCHEDULES_SYNC" prs "$@")" || rc=$?
  case "$rc" in
    0) printf '%s\n' "$out" ;;
    3) return 3 ;;
    *) return 1 ;;
  esac
}
