#!/usr/bin/env bats
# fleet-dispatch, a `run` pass routed past the claude accounts: free harnesses, workers, trainees and the fleet lease.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.
# One of eleven files (fleet_dispatch_run_harness.bats, then _part2 to _part11), split so CI shards can spread them: as one file it was
# a shard by itself (ar-5740, ar-8486). The setup and fixtures all use are in fleet_dispatch_run_harness.bash beside it.

load 'fleet_dispatch_run_harness'
load 'fleet_dispatch_refused'

@test "negative control: a private-project item never picks ocfree, pinned or routed, though ocfree has room and ranks first" {
  route_ready; ocfree_ready
  srcs ocfree:ok:0.1 codex:ok:5
  # model-lane offers ocfree first; it has room at the lowest rank.
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
case "$1" in log) echo run-9 ;; classify)
  echo "{\"lane\":\"sonnet\",\"by\":\"rule\",\"model\":\"sonnet\",\"dispatch_model\":\"sonnet\",\"candidates\":[{\"harness\":\"ocfree\",\"model\":\"beam\",\"fit\":0},{\"harness\":\"codex\",\"model\":\"sol\",\"fit\":0}]}" ;; esac'
  # Pinned by hand to ocfree: refused with the reason, and it stays queued.
  agent-queue add --project game --slug pin-free --agent ocfree --priority urgent "Fix the private menu" >/dev/null
  agent-queue set pin-free model=beam >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "queue item pin-free has no source with room it may run on: ocfree: it takes only dotfiles work (projects in $DISPATCH_HARNESSES), and this is game"
  [ -n "$(qitem queued pin-free)" ] || fail "the pinned private item left the queue"
  # Routed: the item behind it skips ocfree and goes to the next fit.
  assert_output --partial 'started queue item fix-menu on codex (sol), routed by model-lane'
  assert_equal "$(qfield "$(qitem running fix-menu)" agent)" codex
  assert_not_called 'opencode run'
  assert_not_called 'room --source ocfree'
  # With its project on the list it is still refused: a sandboxed run takes only a promoted class or a trainee row.
  harness_set '.harnesses.ocfree.projects = ["dotfiles", "game"]'
  retry_open_asks
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'queue item pin-free has no source with room it may run on: ocfree: runs in a sandbox that sees its worktree alone, so it takes only a class promoted for it or a trainee row, and lanes.yaml has no trainee: lane (model-lane trainee)'
  assert_not_called 'opencode run'
  # Positive control: the same pinned item, a trainee row, starts on ocfree, so each refusal above came
  # from the allowlist or the sandbox gate and nothing else.
  trainee_item pin-free ocfree beam
  retry_open_asks
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item pin-free on ocfree (beam), the harness it is pinned to'
  assert_called "OPENCODE_CONFIG=$(printf %q "$SANDBOX/eval-ocfree.json")"
  assert_called 'srt --settings'
}

# 2026-11-19: a spent 5h budget refused eight runs in one burst (ar-3778); a held source takes no sandboxed start.
@test "provider hold: a trainee row pinned to a source whose run ended on a provider refusal waits until the window passes, then starts" {
  route_ready; ocfree_ready
  harness_set '.harnesses.ocfree.projects = ["game"]'
  srcs ocfree:ok:0.1
  agent-queue add --project game --slug pin-free --agent ocfree --priority urgent "Fix the free menu" >/dev/null
  agent-queue set pin-free model=beam >/dev/null
  trainee_item pin-free ocfree beam
  export FLEET_DISPATCH_STATE="$BATS_TEST_TMPDIR/state"; mkdir -p "$FLEET_DISPATCH_STATE"
  printf 'earlier-run\tocfree\t%s\n' "$(( $(date +%s) + 3600 ))" > "$FLEET_DISPATCH_STATE/provider-ends.tsv"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'ocfree: a run on ocfree ended on a provider refusal, so it takes no start until'
  [ -n "$(qitem queued pin-free)" ] || fail "the item started on a held source: $output"
  assert_not_called 'opencode run'
  # Positive control: the window passed, and the same item starts.
  printf 'earlier-run\tocfree\t%s\n' "$(( $(date +%s) - 60 ))" > "$FLEET_DISPATCH_STATE/provider-ends.tsv"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item pin-free on ocfree (beam)'
}

# ar-5893: fleet-bench sources reads the hold through this verb, not the ledger.
@test "provider-holds: names each source whose hold stands with its why, and nothing for a lapsed one" {
  route_ready; ocfree_ready
  export FLEET_DISPATCH_STATE="$BATS_TEST_TMPDIR/state"; mkdir -p "$FLEET_DISPATCH_STATE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" provider-holds
  assert_success
  assert_output '{}'
  printf 'earlier-run\tocfree\t%s\n' "$(( $(date +%s) + 3600 ))" > "$FLEET_DISPATCH_STATE/provider-ends.tsv"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" provider-holds
  assert_success
  assert_equal "$(jq -r '.ocfree' <<<"$output")" "a run on ocfree ended on a provider refusal, so it takes no start until $(date -d "@$(awk -F'\t' '{print $3}' "$FLEET_DISPATCH_STATE/provider-ends.tsv")" "+%F %H:%M")"
  printf 'earlier-run\tocfree\t%s\n' "$(( $(date +%s) - 60 ))" > "$FLEET_DISPATCH_STATE/provider-ends.tsv"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" provider-holds
  assert_output '{}'
}
