#!/usr/bin/env bats
# fleet-dispatch, a `run` pass routed past the claude accounts: free harnesses, workers, trainees and the fleet lease.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.
# One of seven files (fleet_dispatch_run_harness.bats, then _part2 to _part7), split so CI shards can spread them: as one file it was
# a shard by itself (ar-5740, ar-8486). The setup and fixtures all use are in fleet_dispatch_run_harness.bash beside it.

load 'fleet_dispatch_run_harness'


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
  # With its project on the list it is still refused: a sandboxed run takes canary items only.
  harness_set '.harnesses.ocfree.projects = ["dotfiles", "game"]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'queue item pin-free has no source with room it may run on: ocfree: runs in a sandbox that sees its worktree alone, so it takes only a canary item with its task id (canary:)'
  assert_not_called 'opencode run'
  # Positive control: the same pinned item, a canary, starts on ocfree, so each refusal above came
  # from the allowlist or the canary rule and nothing else.
  canary_item pin-free c-1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item pin-free on ocfree (beam), the harness it is pinned to'
  assert_called "OPENCODE_CONFIG=$(printf %q "$SANDBOX/eval-ocfree.json")"
  assert_called 'srt --settings'
}


# 2026-11-19: a spent 5h budget refused eight runs in one burst (ar-3778); a held source takes no canary start.
@test "provider hold: a canary pinned to a source whose run ended on a provider refusal waits until the window passes, then starts" {
  route_ready; ocfree_ready
  harness_set '.harnesses.ocfree.projects = ["game"]'
  srcs ocfree:ok:0.1
  agent-queue add --project game --slug pin-free --agent ocfree --priority urgent "Canary eval c-1" >/dev/null
  agent-queue set pin-free model=beam >/dev/null
  canary_item pin-free c-1
  export FLEET_DISPATCH_STATE="$BATS_TEST_TMPDIR/state"; mkdir -p "$FLEET_DISPATCH_STATE"
  printf 'earlier-run\tocfree\t%s\n' "$(( $(date +%s) + 3600 ))" > "$FLEET_DISPATCH_STATE/provider-ends.tsv"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'ocfree: a run on ocfree ended on a provider refusal, so it takes no start until'
  [ -n "$(qitem queued pin-free)" ] || fail "the canary started on a held source: $output"
  assert_not_called 'opencode run'
  # Positive control: the window passed, and the same item starts.
  printf 'earlier-run\tocfree\t%s\n' "$(( $(date +%s) - 60 ))" > "$FLEET_DISPATCH_STATE/provider-ends.tsv"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item pin-free on ocfree (beam)'
}


# 2026-11-29 (ar-4554): three agy-claude canaries sat queued 14-19.5h while agy-3p ran over its weekly pace, and
# the queued age p90 read 850-1130m against its 420m bound (watch queue-age): held_return sent back board items only.
@test "held_return: a canary its pinned source has held DISPATCH_STARVED_MIN goes back to its lane; a fresh one, a Claude canary and a board item stay" {
  route_ready; ocfree_ready
  harness_set '.harnesses.ocfree.projects = ["game"]'
  srcs ocfree:reserve:0.1
  stub fleet-bench 'echo "fleet-bench $*" >> "$NOTES_FIXTURE/calls.log"; exit 0'
  export DISPATCH_STARVED_MIN=60
  local s
  for s in held fresh; do
    agent-queue add --project game --slug "c-$s" --agent ocfree "Canary eval c-$s" >/dev/null
    agent-queue set "c-$s" model=beam >/dev/null
    canary_item "c-$s" "c-$s"
  done
  agent-queue add --project game --slug c-claude "Canary eval c-claude" >/dev/null
  canary_item c-claude c-claude
  agent-queue add --project game --slug pin-board --agent ocfree --from board:game:gm-9 "Fix the menu" >/dev/null
  agent-queue set pin-board model=beam >/dev/null
  sed -i 's/^queued: .*/queued: 2026-01-01T00:00:00Z/' "$(qitem queued c-held)" "$(qitem queued c-claude)" "$(qitem queued pin-board)"
  # A dry run sends nothing back.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_not_called 'fleet-bench canary release'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'returned canary c-held to its lane: its source holds it (ocfree: ocfree: inside its reserve)'
  assert_called 'fleet-bench canary release c-held --why queued 60m or more and held by its source: ocfree: ocfree: inside its reserve'
  assert_not_called 'fleet-bench canary release c-fresh'
  assert_not_called 'fleet-bench canary release c-claude'
  assert_not_called 'fleet-bench canary release pin-board'
  grep -q 'returned canary c-held to its lane: held by its source' "$FLEET_DISPATCH_JOURNAL" || fail "the release left no log line"
  # Negative control: a source with room holds nothing, so the held canary starts and none goes back.
  : > "$NOTES_FIXTURE/calls.log"
  srcs ocfree:ok:0.1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'fleet-bench canary release'
  assert_output --partial 'on ocfree (beam), the harness it is pinned to'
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


# 2026-11-18: three nim canaries waited behind a 96 C workstation while razer-laptop sat idle (ar-3222).
@test "fleet_harnesses: a free-harness canary starts on a worker that runs it ready while this machine is hot, and waits while the worker cannot" {
  route_ready; ocfree_ready
  harness_set '.harnesses.ocfree.projects = ["game"]'
  srcs ocfree:ok:0.1
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  worker '2.0 16 1 50' true '[]' '[ocfree]'
  stub fleet-dispatch "exec $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") \"\$@\""   # the worker's own copy, over ssh
  agent-queue add --project game --slug pin-free --agent ocfree --priority urgent "Canary eval c-1" >/dev/null
  agent-queue set pin-free model=beam >/dev/null
  canary_item pin-free c-1
  # Negative controls: a worker that says it cannot run ocfree, or an older one that says nothing, takes no ocfree item.
  printf 'harnesses\nocfree: its key file /k is not readable\n' >> "$NOTES_FIXTURE/ssh.probe"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -n "$(qitem queued pin-free)" ] || fail "an item started though the worker cannot run ocfree: $output"
  assert_not_called 'wt new'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'cannot run ocfree: its key file /k is not readable'
  sed -i '/^harnesses$/,$d' "$NOTES_FIXTURE/ssh.probe"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -n "$(qitem queued pin-free)" ] || fail "an item started on a worker that answered no harnesses: $output"
  assert_not_called 'wt new'
  # The worker runs it: the start goes there, its srt settings are made there (harness-prep over ssh).
  printf 'harnesses\nocfree\n' >> "$NOTES_FIXTURE/ssh.probe"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'runs ocfree'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item pin-free on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
  assert_called "exec env 'fleet-dispatch' 'harness-prep' 'ocfree' 'ses_"
  ls "$SANDBOX"/oc-ocfree/run/srt-ses_*.json >/dev/null || fail 'harness-prep wrote no srt settings'
  assert_called 'srt --settings'
  assert_not_called 'claude-acct link'
}
