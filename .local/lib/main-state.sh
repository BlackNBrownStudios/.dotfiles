# shellcheck shell=bash disable=SC2034  # MAIN_STREAKS is for the scripts that source this
# main-state.sh - how a branch's CI runs read as red or green, for fleet-sessions (main_health)
# and fleet-bench (the cleanup hold check), so the two cannot disagree about when a red started.

# MAIN_STREAKS: a jq program, gh run fields (any order) in, one object out per workflow whose latest
# decided run is red: {workflow, red, green}. red is the first run of the red streak, green the
# last green before it, null when none is in view; then red is the oldest red in view, which
# slides as runs age out. A cancelled or skipped run decides nothing, so it neither hides a red
# nor reads as green; nor does a red the ledger stamped setupOnly (a checkout fetch or a runner
# hook failed and no test step did, .config/ci/run-classes.toml [setup], ar-8046). A workflow is
# its file (workflowPath): workflowName follows the file's run-name, so a retitled workflow would
# leave its old title red for as long as that run is in view. workflow is the title of the first red, so the fact holds still while the streak runs on.
MAIN_STREAKS='map(select(.status == "completed" and (.setupOnly | not)
                    and (.conclusion | test("^(success|failure|timed_out|startup_failure)$"))))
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

# main_runs <owner/repo> [branch] -> the branch's runs (every branch's without one) in gh run list field names
# plus setupOnly (the ledger's setup_only, MAIN_STREAKS), from the run ledger (~/.local/state/ci/runs.jsonl), never actions/runs: schedules-sync is its one writer and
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
  jq -ce 'map({id, attempt: (.attempt // 1), event, workflowName: .workflow, workflowPath: .path, headBranch: .branch, status, conclusion, headSha: .sha, createdAt: .created_at, setupOnly: (.setup_only // false)})' <<<"$runs"
}

# pr_store [--partial] <store key> [prs args] -> the PR store's rows (`schedules-sync prs`, JSON array: --state,
# --since, --branch, --checks) for the repo, the one reader of it for the bash callers; the key is origin_store_name's.
# rc as main_runs: 1 when the store cannot answer (stale, or any failure: the caller reads unknown, never
# none), 3, and nothing, for a repo it does not list, which the caller decides. stderr is the reader's own.
# --partial prints what `all` printed on rc 1 too (every repo's rows, a stale one's as last read), for a
# caller to whom a stale row is still true: a MERGED PR stays merged (wt_merged_pr_heads' head pass).
pr_store() {
  local out rc=0 partial=''
  [ "${1-}" != --partial ] || { partial=1; shift; }
  out="$("$SCHEDULES_SYNC" prs "$@")" || rc=$?
  [ "$rc" != 1 ] || [ -z "$partial" ] || [ -z "$out" ] || printf '%s\n' "$out"
  case "$rc" in
    0) printf '%s\n' "$out" ;;
    3) return 3 ;;
    *) return 1 ;;
  esac
}
