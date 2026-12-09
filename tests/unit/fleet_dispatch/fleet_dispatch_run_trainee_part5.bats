#!/usr/bin/env bats
# fleet-dispatch, a `run` pass on the trainee floor: its gates, the gateway, its ladder slots, batch reviews and trainee landers.
# One of five files (fleet_dispatch_run_trainee.bats, _part2 to _part5), split so CI shards can spread them, each under ci.md's
# 220 s per-file ceiling (ar-8050, ar-5740; _part2 weighed 381 s until it was split into _part2 and _part5). The setup and
# fixtures all five use are in fleet_dispatch_run_trainee.bash beside them.
# shard-seconds: 191 (the sum of its six tests' times in main run 48006261726, where they ran in _part2; main's table replaces it once it lists this file)

load 'fleet_dispatch_run_trainee'

@test "trainee floor: a diff waiting past DISPATCH_TRAINEE_REVIEW_HOURS files the batch short of review_batch; one under it, or 0, does not" {
  trainee_ready
  acct "main:ok"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0 DISPATCH_TRAINEE_REVIEW_HOURS=6
  fleet_state 8
  d="$HOME/.local/state/agentctl/dispatch/trainee"; mkdir -p "$d"
  local s lane='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":1,"max_waiting":5,"review_batch":5,"reviewer":"opus","reviewer_model":"opus"}'
  for s in w-1 w-2; do
    agent-queue add --project game --slug "$s" --tags tier1 "Fix the $s label #pts/1" >/dev/null
    agent-queue set "$s" agent=gotrain trainee=gotrain:glm >/dev/null
    agent-queue move "$s" running >/dev/null; agent-queue move "$s" review >/dev/null
    printf 'diff --git a/x b/x\n' > "$d/$s.patch"; echo base0 > "$d/$s.base"
  done
  batches() { agent-queue list --json | jq -r 'select(.slug | startswith("trainee-batch-")) | .slug'; }
  # Under the age: nothing is filed, and the pass says how old the oldest is.
  agent-queue set w-1 "review=$(date -u -d '5 hours ago' +%Y-%m-%dT%H:%M:%SZ)" >/dev/null
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'trainee floor: 2 of review_batch 5 diffs wait, the oldest 5h of DISPATCH_TRAINEE_REVIEW_HOURS=6'
  [ -z "$(batches)" ] || fail "a batch was filed under the age"
  # Past it, with the age trigger off (0): still nothing.
  agent-queue set w-1 "review=$(date -u -d '7 hours ago' +%Y-%m-%dT%H:%M:%SZ)" >/dev/null
  DISPATCH_TRAINEE_REVIEW_HOURS=0 TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -z "$(batches)" ] || fail "a batch was filed with the age trigger off"
  # Past it: one batch of both diffs, started on the floor, naming the age.
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'trainee floor: trainee-batch-[0-9-]+ reviews 2 diff\(s\), as the oldest has waited 7h \(DISPATCH_TRAINEE_REVIEW_HOURS=6\)'
  assert_output --regexp 'started queue item trainee-batch-[0-9-]+ on the trainee floor: a batch review of the waiting trainee diffs'
  [ "$(batches | grep -c .)" = 1 ] || fail "not one batch: $(batches)"
}

@test "trainee floor: a trainee PR's queued lander starts past the pace target, one trainee review live at a time" {
  trainee_ready
  acct "main:ok"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0
  fleet_state 8
  d="$HOME/.local/state/agentctl/dispatch/trainee"; mkdir -p "$d"
  local s lane='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":1,"max_waiting":5,"review_batch":1,"reviewer":"opus","reviewer_model":"opus"}'
  for s in l-1 l-2; do
    agent-queue add --project game --slug "$s" --tags tier1 "Fix the $s label #pts/1" >/dev/null
    agent-queue set "$s" trainee=gotrain:glm "pr=o/game#1$s" pr_owner=land mode=oneshot >/dev/null
  done
  # A diff waiting for review too: the batch would be due at review_batch 1.
  agent-queue add --project game --slug w-1 --tags tier1 "Fix the w-1 label #pts/1" >/dev/null
  agent-queue set w-1 agent=gotrain trainee=gotrain:glm >/dev/null
  agent-queue move w-1 running >/dev/null; agent-queue move w-1 review >/dev/null
  printf 'diff --git a/x b/x\n' > "$d/w-1.patch"; echo base0 > "$d/w-1.base"
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "started queue item l-1 on the trainee floor: the land session of a trainee's PR"
  assert_equal "$(agent-queue show l-1 --json | jq -r .state)" running
  # While it runs, neither the second lander nor the batch review starts.
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "trainee floor: 1 trainee PR session(s) wait while l-1, the trainee review running, finishes"
  assert_output --partial 'trainee floor: 1 diff(s) wait while l-1, the trainee review running, finishes'
  refute_output --partial 'started queue item l-2 on the trainee floor'
  [ -z "$(agent-queue list --json | jq -r 'select(.slug | startswith("trainee-batch-")) | .slug')" ] || fail "a batch was filed while l-1 ran"
  # A plain queued item with a PR owner but no trainee is no trainee review: the floor leaves it alone.
  agent-queue cancel l-1 >/dev/null; agent-queue cancel l-2 >/dev/null
  agent-queue add --project game --slug p-1 --tags tier1 "Fix the p-1 label" >/dev/null
  agent-queue set p-1 "pr=o/game#9" pr_owner=land mode=oneshot >/dev/null
  TRAINEE_LANE=$lane run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item p-1 on the trainee floor'
}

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
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0 DISPATCH_LOW_WATER=0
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
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0 DISPATCH_LOW_WATER=0 DISPATCH_LANE_RUNS="$SANDBOX/runs.jsonl"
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
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0 DISPATCH_LOW_WATER=0 DISPATCH_LANE_RUNS="$SANDBOX/runs.jsonl"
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
