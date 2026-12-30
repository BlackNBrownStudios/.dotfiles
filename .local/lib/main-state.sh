# shellcheck shell=bash
# main-state.sh - the run ledger and PR store readers (main_runs, pr_store) the bash tools share. How a branch's runs read
# as red or green has one home, the fleet crate's src/streaks.rs, which fleet-sessions and fleet-bench both call.

# MAIN_STALE_HOURS: a workflow with no run in this many hours before the branch's newest run reads neither red nor green
# (src/streaks.rs live: a parked or retired workflow runs no more, unity-core-playground parked four on 2026-11-12).
: "${MAIN_STALE_HOURS:=72}"

: "${MAIN_CACHE:=${XDG_CACHE_HOME:-$HOME/.cache}/fleet}"
# The run ledger's and the PR store's one reader (schedules-sync runs, prs); the sibling in this tree,
# so a worktree's scripts read through its own copy.
: "${SCHEDULES_SYNC:=$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../bin/schedules-sync}"

# main_runs <owner/repo> [branch] -> the branch's runs (every branch's without one) in gh run list field names
# plus setupOnly (the ledger's setup_only, src/streaks.rs), from the run ledger (~/.local/state/ci/runs.jsonl), never actions/runs: schedules-sync is its one writer and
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
# --since, --branch, --checks) for the repo, the one reader of it for the bash callers; the key is agent-core forge::remote store_name's.
# rc as main_runs: 1 when the store cannot answer (stale, or any failure: the caller reads unknown, never
# none), 3, and nothing, for a repo it does not list, which the caller decides. stderr is the reader's own.
# --partial prints what `all` printed on rc 1 too (every repo's rows, a stale one's as last read), for a
# caller to whom a stale row is still true: a MERGED PR stays merged (`agent-core wt merged-pr-heads`' head pass).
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
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: telemetry
