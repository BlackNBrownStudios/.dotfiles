#!/usr/bin/env bats
# A part of fleet_dispatch_run_trainee.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 110 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_trainee'


@test "trainee-pool: the floor line is the one a pass says, shut with the gateway reason on a red cluster, open once the gateway answers" {
  trainee_ready
  fleet_state 8
  stub fleet-shepherd 'echo "infra: k3s nodes red"'
  stub curl 'exit 7'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_success
  assert_equal "$(jq -c '.floor' <<<"$output")" '{"state":"shut","why":"infra: k3s nodes red, and the gateway is not ready (https://gw.test/health/readiness: no answer)"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool
  assert_line 'trainee floor: shut, infra: k3s nodes red, and the gateway is not ready (https://gw.test/health/readiness: no answer)'
  gateway_up
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_equal "$(jq -c '.floor.state' <<<"$output")" '"open"'
  assert_equal "$(jq -r '.floor.why' <<<"$output")" ''
}


@test "trainee floor: a harness with a slot and no row it takes marks the pool dry, starved names it past DISPATCH_STARVED_MIN without tripping, and a start clears it (ar-4739, ar-5747)" {
  trainee_ready
  export ACCT_FLEET_CAP=6 DISPATCH_LOW_WATER=0
  kpi_bar 99   # each pass writes its row-state record, so two passes with no bar page as a failing write (ar-9357)
  fleet_state 8
  r="$SANDBOX/repos/game"
  mkdir -p "$r/scripts"
  printf '#!/usr/bin/env bash\necho hi\n' > "$r/scripts/setup"
  git -C "$r" add -A && git -C "$r" -c user.name=t -c user.email=t@t commit -qm base
  # Only a row over the trainee's points: the slot finds nothing.
  row game agent tr-big "- [ ] fix(menu): fix scripts/setup #pts/8 #high $T <!-- id:tr-big -->"
  verdict game agent tr-big dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'gotrain has a slot, and no queued or board row is one it takes'
  [ -s "$TRAINEE_DRY" ] || fail "the dry pool was not marked"
  assert_equal "$(cut -f1 "$TRAINEE_DRY")" gotrain
  # A second dry pass keeps the harness's first mark, so the age counts from when it ran dry; a
  # harness this pass did not find dry loses its line.
  printf 'gotrain\t%s\nother\t1\n' "$(( $(date +%s) - DISPATCH_STARVED_MIN * 60 - 60 ))" > "$TRAINEE_DRY"
  since=$(awk -F'\t' '$1 == "gotrain" { print $2 }' "$TRAINEE_DRY")
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$TRAINEE_DRY")" "gotrain	$since"
  # A dry pool is a supply level, not a starved dispatch: named, and exit 0 (ask 0BQraJ, ar-5747).
  run "$REPO_ROOT/.local/bin/fleet-dispatch" starved
  assert_success
  assert_output --partial 'trainee pool dry since '
  assert_output --partial ': gotrain had a slot and no queued or board row a trainee takes'
  # Younger than the window: not starved for it.
  run trainee_dry "$(( $(date +%s) - DISPATCH_STARVED_MIN * 60 - 120 ))"
  assert_output ''
  # A row it takes starts, and the mark goes.
  row game agent tr-ok "- [ ] fix(menu): fix scripts/setup #pts/1 #low $T <!-- id:tr-ok -->"
  verdict game agent tr-ok dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'trainee floor: promoted row tr-ok to queue item tr-ok for gotrain'
  [ ! -e "$TRAINEE_DRY" ] || fail "a start left the dry mark: $(cat "$TRAINEE_DRY")"
  # A shut floor is no dry pool: its gate is what starved names.
  printf 'gotrain\t1\n' > "$TRAINEE_DRY"
  stub fleet-shepherd 'echo "infra: k3s nodes red"'
  stub curl 'exit 7'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'trainee floor: shut, infra: k3s nodes red'
  [ ! -e "$TRAINEE_DRY" ] || fail "a shut floor left the dry mark: $(cat "$TRAINEE_DRY")"
}


@test "trainee-pool: a harness the floor passes over takes no row in the readout, so the next harness shows it (ar-7624)" {
  trainee_ready
  export ACCT_FLEET_CAP=6 DISPATCH_LOW_WATER=0 DISPATCH_LANE_RUNS="$SANDBOX/runs.jsonl"
  fleet_state 8
  harness_set '.harnesses.atrain = (.harnesses.gotrain + {source: "nim"})'
  srcs go:ok:0.1 nim:ok:0.2 codex:ok:5
  TRAINEE_LANE=$(jq -c '.candidates += [{harness: "atrain", model: "glm"}]' <<<"$TRAINEE_LANE"); export TRAINEE_LANE
  : > "$DISPATCH_LANE_RUNS"
  row game agent tr-one "- [ ] fix(menu): the pause menu title is wrong #pts/1 #high $T <!-- id:tr-one -->"
  verdict game agent tr-one dispatch
  # Negative control: atrain open walks first by name and shows the row.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_success
  assert_equal "$(jq -cS '[.sources[].next[]] | map({(.harness): .id}) | add' <<<"$output")" '{"atrain":"tr-one","gotrain":null}'
  # atrain's source shut, as agy's 5h window was on 2026-12-05: the floor skips it, and so does the readout.
  src_shut nim 'nim: its 5h window at 76%'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_success
  assert_equal "$(jq -cS '[.sources[].next[]] | map({(.harness): .id}) | add' <<<"$output")" '{"atrain":null,"gotrain":"tr-one"}'
  assert_equal "$(jq -r '.sources[].next[] | select(.harness == "atrain") | .why' <<<"$output")" 'atrain: nim: its 5h window at 76%'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool
  assert_line '  atrain next: none, atrain: nim: its 5h window at 76%'
}


@test "trainee floor: a harness one of whose trainee routes the upstream refuses is shut, and trainee-pool shows its source shut with that why (ar-7867)" {
  trainee_ready
  export ACCT_FLEET_CAP=6 DISPATCH_LOW_WATER=0 DISPATCH_LANE_RUNS="$SANDBOX/runs.jsonl"
  fleet_state 8
  : > "$DISPATCH_LANE_RUNS"
  row game agent tr-go "- [ ] fix(menu): the pause menu title is wrong #pts/1 #high $T <!-- id:tr-go -->"
  verdict game agent tr-go dispatch
  # Negative control: both routes admit a start, so go is open and gotrain takes the row.
  TRAINEE_CONF=$TRAINEE_LANE run ladder_open_why gotrain
  assert_success
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_success
  assert_equal "$(jq -c '.sources[] | select(.name == "go") | [.room, .next[0].id]' <<<"$output")" '[true,"tr-go"]'
  # Go's monthly limit spent, as on 2026-12-06: the source row still has room, its kimi route does not.
  route_spent 'go (kimi)' 'go: the upstream refuses go (kimi): its monthly usage limit is spent, resets in 11d 11h'
  TRAINEE_CONF=$TRAINEE_LANE run ladder_open_why gotrain
  assert_failure; assert_output 'gotrain: go: the upstream refuses go (kimi): its monthly usage limit is spent, resets in 11d 11h'
  assert_called 'claude-acct room --source go --model go (kimi)'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_success
  assert_equal "$(jq -c '.sources[] | select(.name == "go") | [.room, .why, .next[0].from]' <<<"$output")" \
    '[false,"the upstream refuses go (kimi): its monthly usage limit is spent, resets in 11d 11h",null]'
  # A source shut for its own reason keeps that why; the route's shows only on a source with room.
  srcs go:max_live:0.1 codex:ok:5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_success
  assert_equal "$(jq -c '.sources[] | select(.name == "go") | [.room, .why]' <<<"$output")" '[false,"inside its max_live"]'
}

# 2026-12-13..12-14: razer-laptop logged 139 "trainee floor: shut, infra: Prometheus not answering, and
# the gateway is not ready" while 144 claude items started, and no trainee-batch item ran because the
# early FLOOR_SHUT return preceded trainee_land_start and trainee_batch_start (ar-10580).
@test "trainee_floor_start: a shut trainee floor still calls trainee_land_start and trainee_batch_start under claude's own gates, and starts no trainee harness; no trainee lane starts nothing (ar-10580)" {
  trainee_ready
  acct main:ok
  d="$HOME/.local/state/agentctl/dispatch/trainee"; mkdir -p "$d"
  agent-queue add --project game --slug w-1 --tags tier1 "Fix the w-1 label #pts/1" >/dev/null
  agent-queue set w-1 agent=gotrain trainee=gotrain:glm >/dev/null
  agent-queue move w-1 running >/dev/null; agent-queue move w-1 review >/dev/null
  printf 'diff --git a/x b/x\n' > "$d/w-1.patch"; echo base0 > "$d/w-1.base"
  agent-queue add --project game --slug t-one --priority low --tags tier1 "Fix the menu title #pts/1" >/dev/null
  local log="$SANDBOX/floor.calls"
  : > "$log"
  trainee_floor_why() { FLOOR_WHY='infra: Prometheus not answering, and the gateway is not ready (https://gw.test/health/readiness: no answer)'; }
  trainee_land_start() { echo "trainee_land_start" >> "$log"; return "$FLOOR_SHUT"; }
  trainee_batch_start() { echo "trainee_batch_start" >> "$log"; STARTED=$(( ${STARTED:-0} + 1 )); return 0; }
  trainee_start_one() { echo "trainee_start_one $1" >> "$log"; return 0; }
  DRY=0 run trainee_floor_start
  assert_success
  assert_output --partial 'trainee floor: shut, infra: Prometheus not answering, and the gateway is not ready'
  run cat "$log"
  assert_line 'trainee_land_start'
  assert_line 'trainee_batch_start'
  refute_output --partial 'trainee_start_one'
  assert_not_called 'opencode run'
  # Claude's own dispatch hold still holds trainee_land_start and trainee_batch_start.
  : > "$log"
  stub agent-hold '[ "$1" = check ] || exit 0; echo "held: dispatch since 2026-12-13T00:00:00Z by human: a test"; exit 1'
  DRY=0 run trainee_floor_start
  assert_equal "$status" "$FLOOR_SHUT"
  assert_line 'fleet-dispatch: trainee floor: the batch review and a trainee PR'"'"'s owner (claude) wait: held (agent-hold dispatch) by human: a test; the trainee floor is shut'
  assert_output --partial 'trainee floor: shut, infra: Prometheus not answering, and the gateway is not ready'
  assert_equal "$(cat "$log")" ''
  # No trainee lane (candidates: []) is the floor's off switch: claude's part does not start either.
  stub agent-hold 'exit 0'
  trainee_harnesses() { :; }
  trainee_floor_why() { FLOOR_WHY='lanes.yaml has no trainee: lane (model-lane trainee)'; }
  DRY=0 run trainee_floor_start
  assert_equal "$status" "$FLOOR_SHUT"
  assert_output --partial 'trainee floor: shut, lanes.yaml has no trainee: lane'
  assert_equal "$(cat "$log")" ''
}
