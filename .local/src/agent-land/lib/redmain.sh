# shellcheck shell=bash
# agent-land lib/redmain.sh: the red-main hold on a merge-queue enqueue (red_main_gate).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# gate: al-red-main
# red_main_gate: on a queue base, main reads red when one test failed on the merge_group runs of two
# PRs built on one base sha (hub-cases red-main, over the CI case ledger). Every entry enqueued then
# fails on that test and cancels the entries behind it: on 2026-12-17 two red mains made all 17 failed
# queue runs of the day (ar-10273). While a red reads that the PR's changed files do not fix (they name
# the test file or its subject) and the PR's own pull_request run has not passed since the red began
# (hub-cases --head), the land does not enqueue: it reads the ledger again once a
# QUEUE_POLL, up to RED_MAIN_WAIT s, then exits EX_TEMPFAIL naming each red test. A later pass of the
# test on that base or a newer one clears it. No hub-cases, an unreadable ledger or unreadable files
# hold nothing (a worker machine has no ledger): a line says so and the land goes on.
red_main_gate() {
  queue_base || return 0
  local nwo=${pr_ref%#*} files out rc id deadline=$((SECONDS + RED_MAIN_WAIT)) said=0 head=()
  [ "$nwo" != "$pr_ref" ] || nwo=$repo
  command -v hub-cases >/dev/null 2>&1 || { echo "red-main: no hub-cases on this machine, so no red main is read; enqueueing" >&2; return 0; }
  files=$(pr_files) || { echo "red-main: #$pr's changed files are unreadable, so no red main is read; enqueueing" >&2; return 0; }
  # A fork's branch name is not this repo's, so its pull_request runs are not looked up.
  [ "$cross" = true ] || head=(--head "$head_ref")
  while :; do
    rc=0
    out=$(hub-cases red-main --repo "$nwo" --base "$base" "${head[@]}" --files - <<<"$files" 2>&1) || rc=$?
    case $rc in
    0)
      [ "$said" -eq 0 ] || echo "red-main: $base reads green again; enqueueing"
      return 0
      ;;
    1)
      # A re-run of a PR already queued holds nothing: the entry is in, and "not enqueued" would be false.
      if [ "$said" -eq 0 ] && id=$(queue_op pr-queued-id) && [ -n "$id" ]; then
        echo "red-main: $base reads red, but #$pr is already in its merge queue, so nothing is held"
        return 0
      fi
      if [ "$SECONDS" -ge "$deadline" ]; then
        echo "$out" >&2
        echo "agent-land: red-main: $base is red on the test above and #$pr changes neither its file nor its subject, and its own run has not passed that test since, so it is not enqueued (it would fail the same way and cancel the entries behind it). Nothing merged: re-run once a fix lands, or put the fix in this PR" >&2
        exit "$EX_TEMPFAIL"
      fi
      [ "$said" -eq 1 ] || { echo "$out"; echo "red-main: $base is red; #$pr waits for a pass, a read per ${QUEUE_POLL}s, up to ${RED_MAIN_WAIT}s"; }
      said=1
      wait_handoff
      # mechanism: the ledger has no event; hub-cases ingest rewrites it on a timer.
      sleep "$QUEUE_POLL"
      ;;
    *)
      echo "red-main: hub-cases red-main could not read the ledger ($(lastline "$out")), so no red main is read; enqueueing" >&2
      return 0
      ;;
    esac
  done
}
