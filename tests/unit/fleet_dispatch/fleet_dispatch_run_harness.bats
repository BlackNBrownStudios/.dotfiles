#!/usr/bin/env bats
# fleet-dispatch, a `run` pass routed past the claude accounts: free harnesses, trainees, direct runs and the class mix.
# One of three files (fleet_dispatch_run_harness.bats, _part2 workers, _part3 the lease, hosts and starts on a worker), split so CI
# shards can spread them. They keep what only the command line shows: the placing, routing and trainee rules are Rust tests in
# .local/src/fleet/src/dispatch/ (place.rs, route.rs, routing.rs, trainee_gate.rs, lease.rs).

load 'common'


# 2026-11-19: a spent 5h budget refused eight runs in one burst (ar-3778); a held source takes no sandboxed start.
# ar-5893: fleet-bench sources reads the hold through the provider-holds verb, not the ledger.
@test "provider hold: a source whose run ended on a provider refusal takes no start and provider-holds names it, until the window passes" {
  route_ready; ocfree_ready
  harness_set '.harnesses.ocfree.projects = ["game"]'
  srcs ocfree:ok:0.1
  agent-queue add --project game --slug pin-free --agent ocfree --priority urgent "Fix the free menu" >/dev/null
  agent-queue set pin-free model=beam >/dev/null
  trainee_item pin-free ocfree beam
  export FLEET_DISPATCH_STATE="$BATS_TEST_TMPDIR/state"; mkdir -p "$FLEET_DISPATCH_STATE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" provider-holds
  assert_success
  assert_output '{}'
  local until; until=$(( $(date +%s) + 3600 ))
  printf 'earlier-run\tocfree\t%s\n' "$until" > "$FLEET_DISPATCH_STATE/provider-ends.tsv"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" provider-holds
  assert_success
  assert_equal "$(jq -r '.ocfree' <<<"$output")" "a run on ocfree ended on a provider refusal, so it takes no start until $(date -d "@$until" "+%F %H:%M")"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'ocfree: a run on ocfree ended on a provider refusal, so it takes no start until'
  [ -n "$(qitem queued pin-free)" ] || fail "the item started on a held source: $output"
  assert_not_called 'opencode run'
  # Positive control: the window passed, the verb names nothing, and the same item starts.
  printf 'earlier-run\tocfree\t%s\n' "$(( $(date +%s) - 60 ))" > "$FLEET_DISPATCH_STATE/provider-ends.tsv"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" provider-holds
  assert_output '{}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item pin-free on ocfree (beam)'
}


@test "direct: a pair model-lane promoted for the class runs a tier-1 row of any size in its sandbox and lands it, logged under lane trainee; the trainee offer leaves it out" {
  trainee_ready
  export LANE=opus
  # Negative control: unpromoted, a three-point row is past the trainee lane and no fit the sandbox takes.
  agent-queue add --project game --slug d-big --priority urgent --tags tier1 "Fix the menu layout #size/m" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item d-big on codex (sol), routed by model-lane'
  assert_not_called 'opencode run'
  # Promoted: the same kind of row runs direct on the pair, stamped direct: and not trainee:.
  export LANE_PROMOTED=gotrain:glm
  agent-queue add --project game --slug d-two --priority urgent --tags tier1 "Fix the menu border #size/m" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item d-two on gotrain (glm), a direct run (model-lane promoted it for the class) it lands on CI with no review'
  f=$(qitem running d-two)
  assert_equal "$(qfield "$f" direct)" gotrain:glm
  assert_equal "$(qfield "$f" trainee)" ''
  assert_called 'srt --settings'
  assert_called 'fleet-dispatch direct-land d-two'
  assert_called '--lane trainee --by rule'
  # A one-point row is a trainee row, and the offer leaves the promoted pair out: kimi trains on it.
  agent-queue add --project game --slug d-one --priority urgent --tags tier1 "Fix the menu footer #size/s" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item d-one on gotrain (kimi), a trainee run'
  assert_equal "$(qfield "$(qitem running d-one)" trainee)" gotrain:kimi
}


@test "trainee: a #size/s tier-1 row starts on a sandboxed trainee while no account has room; a #size/m row does not, and a full trainee falls through" {
  trainee_ready
  # Size m: a band the lane does not take, so it takes the verdict's own fit.
  agent-queue add --project game --slug t-two --priority urgent --tags tier1 "Fix the menu label #size/m" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item t-two on codex (sol), routed by model-lane'
  assert_not_called 'opencode run'
  # Size s at tier 1: the trainee takes it ahead of the verdict, on the Claude hold, and is stamped.
  agent-queue add --project game --slug t-one --priority urgent --tags tier1 "Fix the menu title #size/s" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'started queue item t-one on gotrain \((glm|kimi)\), a trainee run \(lanes.yaml trainee:\) whose PR is reviewed before it lands while'
  f=$(qitem running t-one)
  [[ "$(qfield "$f" trainee)" =~ ^gotrain:(glm|kimi)$ ]] || fail "no trainee stamp: $(cat "$f")"
  assert_equal "$(qfield "$f" agent)" gotrain
  assert_called 'srt --settings'
  assert_called 'fleet-dispatch direct-land t-one'
  assert_called '--lane trainee --by rule'
  # t-one takes go's last slot (claude-acct counts every item live on the source), so the next size-s
  # row takes the verdict's fit.
  src_shut go 'go: its 1 live sessions are all it takes (13 rpm over 13 a run)'
  agent-queue add --project game --slug t-one-b --priority urgent --tags tier1 "Fix the menu footer #size/s" >/dev/null
  # A rejected row is redone on claude, so it is no item on go, though its trainee: stays.
  "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-reject t-one --why 'redo on claude' >/dev/null
  agent-queue move t-one running >/dev/null
  assert_equal "$(qfield "$(qitem running t-one)" agent)" claude
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item t-one-b on codex (sol), routed by model-lane'
}


# 2026-11-26: ar-5957's trainee run ended on a provider refusal; requeued with agent: and routed: its trainee,
# every pass routed it to claude and the start relaunched the trainee from agent:, failing the pass (ar-5747).
@test "trainee: a requeued trainee item whose agent: is its routed: record starts on claude; a pin with no routed: stays on its harness" {
  trainee_ready
  acct "main:ok:/home/u/.claude:"
  agent-queue add --project game --slug t-redo --priority urgent --tags tier1 "Fix the menu title #size/s" >/dev/null
  agent-queue set t-redo agent=gotrain routed=gotrain model=glm trainee=gotrain:glm provider_tries=1 >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'could not start queue item t-redo'
  assert_output --partial 'started queue item t-redo'
  assert_equal "$(qfield "$(qitem running t-redo)" agent)" claude
  assert_equal "$(qfield "$(qitem running t-redo)" routed)" ''
  assert_not_called 'opencode run'
  # Negative control: the same item with no routed: is a pin, so a hand start keeps gotrain and refuses it there.
  agent-queue move t-redo queued >/dev/null
  agent-queue set t-redo agent=gotrain model=glm >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item t-redo
  assert_output --partial 'start: gotrain runs in a sandbox that sees its worktree alone'
  assert_not_called 'opencode run'
}


# 2026-12-09 to 12-11: host_agent's route read the trainee lane in a subshell per item, so each pick and
# unplaced ran `model-lane trainee` (2 s) once an item, and passes on cachyos-x8664-main hit the 30m RuntimeMaxSec (ar-8959).
@test "a pass with a fleet worker reads the trainee lane once, however many queued items its picks walk" {
  route_ready
  srcs codex:ok:5
  worker '0.5 16 1 50' true '[]' 'claude srt'
  for s in q1 q2 q3 q4; do agent-queue add --project game --slug "$s" "Fix the $s menu" >/dev/null; done
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  n=$(grep -c '^model-lane trainee' "$NOTES_FIXTURE/calls.log" || :)
  [ "$n" = 1 ] || fail "model-lane trainee ran $n times, once is the pass's read: $(grep -c '' "$NOTES_FIXTURE/calls.log") calls"
}


# adopt-prs and own_parked_pr queue a lander item; its PR can enter the merge queue before a pass starts it (ar-11443).
@test "a queued lander whose PR is in its merge queue is held as gate merge-queue; a conflict lander starts" {
  route_ready
  acct main:ok
  agent-queue move fix-menu done --status ok >/dev/null
  echo true > "${GH_FIXTURE:-$NOTES_FIXTURE}/gh.queue"
  agent-queue add --project game --slug land-pr --priority urgent "Land PR 12" >/dev/null
  agent-queue set land-pr pr=o/game#12 pr_owner=land "land_tries=1 abc" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item land-pr'
  [ -n "$(qitem queued land-pr)" ] || fail "the lander left the queue: $output"
  run grep -F -- '--item land-pr --why gate=merge-queue' "$NOTES_FIXTURE/calls.log"
  assert_success
  # NEGATIVE CONTROL: a PR in conflict cannot merge from the queue, so its lander starts.
  agent-queue set land-pr "land_tries=1 abc conflict" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item land-pr'
}


# The class mix as a pass sees it (plan can-we-move-our-mellow-sphinx P4): three features started
# today, an older feature and the human's newer ask queued. The pass takes agent-queue's order.
@test "run starts the starved class first while the mix is on: the human's ask over an older feature; off, the older one (plan P4)" {
  run_room 1
  project game beta "$SANDBOX/repos/game"
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  today="$(date +%F)"
  mkdir -p "$AGENT_QUEUE_DIR/done/$today"
  for i in 1 2 3; do
    printf 'slug: df%s\nproject: game\npriority: high\nfrom: shepherd\nqueued: %sT00:00:00Z\nstarted: %sT00:30:00Z\nstatus: ok\nfinished: %sT01:00:00Z\n---\nfeature %s\n' \
      "$i" "$today" "$today" "$today" "$i" > "$AGENT_QUEUE_DIR/done/$today/x-df$i.md"
  done
  agent-queue add --project game --from shepherd --slug old-feat "an older feature"
  agent-queue add --project game --slug asked "the human's ask"
  sed -i 's/^queued: .*/queued: 2026-01-01T00:00:00Z/' "$(qitem queued old-feat)"
  # NEGATIVE CONTROL: the mix off is the queue's age order
  jq '.on = false' "$REPO_ROOT/.config/fleet-dispatch/classes.json" > "$AGENT_QUEUE_CLASSES"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'would start queue item old-feat'
  refute_output --partial 'would start queue item asked'
  jq '.on = true' "$REPO_ROOT/.config/fleet-dispatch/classes.json" > "$AGENT_QUEUE_CLASSES"
  run agent-queue mix --json
  [ "$(jq -c '[.starved, (.classes[] | select(.name == "feature") | .started)]' <<<"$output")" = '[["requested"],3]' ]
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: asked'
  [ -n "$(qitem running asked)" ] && [ -n "$(qitem queued old-feat)" ] || fail "the pass did not start the starved class's item"
}
