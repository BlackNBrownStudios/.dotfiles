# shellcheck shell=bash
# worktree-fetch.sh -- the pruned fetch each repo gets once a run and the scan file over it, sourced by worktree.sh. Bash, as
# it exports its record into the calling shell for the `agent-core wt landed` calls after it.

# wt_fetch_pruned <main>... -- fetch every remote of each repo with --prune, at most once per run:
# each repo tried goes on WT_FETCHED_REPOS, each that fetched cleanly on WT_PRUNED_REPOS (both
# exported, so `agent-core wt landed` and the $(...) subshells the reap policy runs in see them). A
# repo whose fetch fails stays off the second list, so its trees are judged without the remote-branch
# rule: offline only ever keeps a tree, and the fetch is not retried for every tree of that repo.
# `git fetch --all --prune` of the 9 main checkouts under ~/.worktrees, 3 rounds on 2026-12-30, took at most 3.3 s
# (27 samples; unity-core-playground and .dotfiles-private slowest); 120 s leaves room for a slow link.
# measured: 27 fetches of the wt mains, 2026-12-30, p99 4s
WT_FETCH_TIMEOUT=120   # seconds one repo's fetch may take
wt_fetch_pruned() {
  local main cause
  for main in "$@"; do
    grep -qxF "$main" <<<"${WT_FETCHED_REPOS-}" && continue
    WT_FETCHED_REPOS="${WT_FETCHED_REPOS:+$WT_FETCHED_REPOS$'\n'}$main"
    if cause=$(host_creds repo_fetch "$main" "$WT_FETCH_TIMEOUT" --all --prune); then
      WT_PRUNED_REPOS="${WT_PRUNED_REPOS:+$WT_PRUNED_REPOS$'\n'}$main"
    else
      panel_warn "fetch --prune failed in $main${cause:+ ($cause)}; its pushed-branch trees stay held this run"
    fi
  done
  export WT_FETCHED_REPOS WT_PRUNED_REPOS
}

# wt_scan_open [<main>...] -- a scan file for the head pass (`agent-core wt scan-warm`, warmed now on
# each <main> given), named by the caller's `local -x WT_SCAN_FILE`. An EXIT trap removes it, a kill
# included, so its callers take no other EXIT trap: gc ends its process, and the slot scan runs in
# $(...), where the trap is that subshell's own.
wt_scan_open() {
  WT_SCAN_FILE=$(mktemp) || return 1
  # shellcheck disable=SC2064 # the path is fixed now
  trap "rm -f $(printf '%q' "$WT_SCAN_FILE")" EXIT
  [ "$#" -eq 0 ] || agent-core wt scan-warm "$WT_SCAN_FILE" "$@"
}

# wt_work_reason_fetched <path> -- `agent-core wt work-reason`, asked again after a pruned fetch of its repo when
# the first answer kept the work (rc 1) and that repo was not tried this run, so only a tree the
# remote-branch rule could still clear waits on the network. `reap` and `done` judge through this;
# gc fetches every repo up front, and the picker never fetches.
wt_work_reason_fetched() {
  local reason rc main
  reason=$(agent-core wt work-reason "$1")
  rc=$?
  if [ "$rc" -eq 1 ] && main=$(main_checkout "$1" 2>/dev/null) &&
    ! grep -qxF "$main" <<<"${WT_FETCHED_REPOS-}"; then
    wt_fetch_pruned "$main"
    reason=$(agent-core wt work-reason "$1")
    rc=$?
  fi
  [ -z "$reason" ] || printf '%s\n' "$reason"
  return "$rc"
}
# Rust or bash: Bash: sourced to export the fetch record into the calling shell (under 40 code lines), over host_creds' credential glue; the reasons it asks are `agent-core wt` (P7b) | carried by: stays | system: dispatch
