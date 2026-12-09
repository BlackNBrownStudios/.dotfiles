#!/usr/bin/env bats
# fleet-dispatch, a `run` pass on the trainee floor: its gates, the gateway, its ladder slots, batch reviews and trainee landers.
# One of five files (fleet_dispatch_run_trainee.bats, _part2 to _part5), split so CI shards can spread them, each under ci.md's
# 220 s per-file ceiling (ar-8050, ar-5740; _part2 weighed 381 s until it was split into _part2 and _part5). The setup and
# fixtures all five use are in fleet_dispatch_run_trainee.bash beside them.

load 'fleet_dispatch_run_trainee'

@test "trainee floor: a batch review whose start failed stays queued and the next pass starts it on the floor, filing no second one (ar-3788)" {
  trainee_ready
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0
  fleet_state 8
  d="$HOME/.local/state/agentctl/dispatch/trainee"; mkdir -p "$d"
  export TRAINEE_LANE='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":1,"max_waiting":5,"review_batch":1,"reviewer":"opus","reviewer_model":"opus"}'
  agent-queue add --project game --slug w-1 --tags tier1 "Fix the w-1 label #pts/1" >/dev/null
  agent-queue set w-1 agent=gotrain trainee=gotrain:glm >/dev/null
  agent-queue move w-1 running >/dev/null; agent-queue move w-1 review >/dev/null
  printf 'diff --git a/x b/x\n' > "$d/w-1.patch"; echo base0 > "$d/w-1.base"
  batches() { agent-queue list --json | jq -r 'select(.slug | startswith("trainee-batch-")) | .slug'; }
  # No claude account has room: the batch is filed and its start fails, so it stays queued.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'trainee floor: trainee-batch-[0-9-]+ reviews 1 diff\(s\)'
  b=$(batches)
  [ "$(grep -c . <<<"$b")" = 1 ] || fail "not one batch item: $b"
  assert_equal "$(agent-queue show "$b" --json | jq -r .state)" queued
  # A dry pass names it and starts nothing.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial "trainee floor: would start $b, the batch review still queued"
  # Still no room: the floor tries it again, says it did not start, and files no second.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "trainee floor: $b, the batch review still queued, did not start this pass"
  assert_equal "$(batches)" "$b"
  # Room returns: the floor starts that same item past the pace target, and files no second.
  acct "main:ok"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial "did not start this pass"
  assert_output --partial "started queue item $b on the trainee floor: a batch review of the waiting trainee diffs"
  assert_equal "$(batches)" "$b"
  assert_equal "$(agent-queue show "$b" --json | jq -r .state)" running
}

# Plan trainee-steady-queue P4: the review leaves Claude's critical path when no account has room.
@test "trainee floor: with no Claude room the batch review goes to lanes.yaml reviewer_fallback (codex), with room it stays on opus; no fallback waits" {
  trainee_ready
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0
  fleet_state 8
  d="$HOME/.local/state/agentctl/dispatch/trainee"; mkdir -p "$d"
  local s b it lane='{"candidates":[{"harness":"gotrain","model":"glm"}],"points":1,"review_batch":1,"reviewer":"opus","reviewer_model":"opus"'
  local fb=',"reviewer_fallback":{"harness":"codex","model":"sol"}'
  for s in w-1 w-2; do
    agent-queue add --project game --slug "$s" --tags tier1 "Fix the $s label #pts/1" >/dev/null
    agent-queue set "$s" agent=gotrain trainee=gotrain:glm >/dev/null
    printf 'diff --git a/x b/x\n' > "$d/$s.patch"; echo base0 > "$d/$s.base"
  done
  agent-queue move w-1 running >/dev/null; agent-queue move w-1 review >/dev/null
  batches() { agent-queue list --json | jq -r 'select(.slug | startswith("trainee-batch-")) | .slug'; }
  # Negative control: no reviewer_fallback and no room, so the batch stays queued on claude, as before.
  TRAINEE_LANE="$lane}" run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'reviewer_fallback'
  b=$(batches)
  [ "$(grep -c . <<<"$b")" = 1 ] || fail "not one batch item: $b"
  it=$(agent-queue show "$b" --json)
  assert_equal "$(jq -r '[.state, .agent, .model] | join(" ")' <<<"$it")" 'queued claude opus'
  # With the fallback, the same queued item is pinned to codex and started there, past the Claude hold.
  TRAINEE_LANE="$lane$fb}" run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial "trainee floor: $b, the batch review, goes to codex (sol), lanes.yaml trainee reviewer_fallback: no Claude account has room"
  assert_output --partial "started queue item $b on codex (sol), the harness it is pinned to"
  assert_output --partial 'on the trainee floor: a batch review of the waiting trainee diffs'
  it=$(agent-queue show "$b" --json)
  assert_equal "$(jq -r '[.state, .agent, .model] | join(" ")' <<<"$it")" 'running codex sol'
  [ "$(batches)" = "$b" ] || fail "a second batch was filed: $(batches)"
  # Its brief tells a headless reviewer a tier-3 row stops at its open PR; claude's brief has no such part.
  HARNESSES=$DISPATCH_HARNESSES
  run item_brief "$it" codex
  assert_output --partial '## Queue item w-1'
  assert_output --partial 'You run headless'
  assert_output --partial "close $b as above once each row is landed, at its open PR, or sent back"
  run item_brief "$it" claude
  refute_output --partial 'You run headless'
  # Room returns: the next batch is filed and started on claude at the reviewer lane's model.
  agent-queue move "$b" done --status ok >/dev/null
  agent-queue move w-1 done --status ok >/dev/null
  agent-queue move w-2 running >/dev/null; agent-queue move w-2 review >/dev/null
  acct "main:ok"
  TRAINEE_LANE="$lane$fb}" run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'goes to codex'
  assert_output --regexp 'started queue item trainee-batch-[0-9-]+ on the trainee floor: a batch review of the waiting trainee diffs'
  b=$(agent-queue list --json --state active | jq -r 'select(.slug | startswith("trainee-batch-")) | .slug')
  assert_equal "$(agent-queue show "$b" --json | jq -r '[.state, .agent, .model] | join(" ")')" 'running claude opus'
}

@test "trainee floor: a board row that names no file is promoted and started; its diff's files are checked instead (ar-4739)" {
  trainee_ready
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0 DISPATCH_LOW_WATER=0
  fleet_state 8
  r="$SANDBOX/repos/game"
  mkdir -p "$r/scripts" "$r/crate/src" "$r/web"
  printf '#!/usr/bin/env bash\necho hi\n' > "$r/scripts/setup"
  printf '[package]\n' > "$r/crate/Cargo.toml"; printf 'fn main() {}\n' > "$r/crate/src/main.rs"; printf "# crate\n" > "$r/crate/README.md"
  git -C "$r" add -A && git -C "$r" -c user.name=t -c user.email=t@t commit -qm base
  row game agent tr-vague "- [ ] fix(menu): the pause menu title is wrong #pts/1 #high $T <!-- id:tr-vague -->"
  verdict game agent tr-vague dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'trainee floor: promoted row tr-vague to queue item tr-vague for gotrain'
  # The diff is where the sandbox's limit holds: markdown anywhere and shell outside a cargo or npm tree pass.
  base=$(git -C "$r" rev-parse HEAD)
  echo 'echo there' >> "$r/scripts/setup"; echo more >> "$r/crate/README.md"; git -C "$r" add -A
  run trainee_diff_why "$r" "$base"; assert_success; assert_output ''
  echo '// x' >> "$r/crate/src/main.rs"; git -C "$r" add -A
  run trainee_diff_why "$r" "$base"; assert_failure
  assert_output 'its diff touches crate/src/main.rs, which is no markdown file, nor a shell or bats file outside a cargo or npm tree, so the sandbox could not build it'
  # A manifest the diff adds puts its own tree out of reach too.
  git -C "$r" reset -q --hard "$base"
  printf '{}\n' > "$r/web/package.json"; printf '#!/bin/sh\n' > "$r/web/build.sh"; git -C "$r" add -A
  run trainee_diff_why "$r" "$base"; assert_failure
  assert_output --regexp '^its diff touches web/(build.sh|package.json), '
}

@test "trainee floor: a row is judged with its full brief, as promote queues it; one whose detail lines name a path outside the repo is not promoted (ar-2488)" {
  trainee_ready
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0 DISPATCH_LOW_WATER=0 DISPATCH_DETAIL_CHARS=20
  fleet_state 8
  row game agent tr-brief "- [ ] fix(menu): tidy the pause menu #pts/1 #high $T <!-- id:tr-brief -->"
  row game agent tr-plain "- [ ] fix(menu): fix the pause title #pts/1 #low $T <!-- id:tr-plain -->"
  # The path sits past DISPATCH_DETAIL_CHARS, so only the full brief from the board read shows it.
  board_row game agent tr-brief '[]' '["goal: compare the last two runs", "approach: read the report under ~/.agent/outcomes"]'
  board_row game agent tr-plain '[]' '["goal: fix the title"]'
  verdict game agent tr-brief dispatch
  verdict game agent tr-plain dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_success
  assert_equal "$(jq -c '[.eligible, (.refused | map(.why))]' <<<"$output")" '[1,["it names a file which the repo does not track"]]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'trainee floor: promoted row tr-plain to queue item tr-plain for gotrain'
  refute_output --partial 'promoted row tr-brief'
}

@test "trainee floor: the harness whose last trainee start is oldest walks the board first, not the first by name, and trainee-pool shows that order (ar-7624)" {
  trainee_ready
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0 DISPATCH_LOW_WATER=0 DISPATCH_LANE_RUNS="$SANDBOX/runs.jsonl"
  fleet_state 8
  # atrain sorts before gotrain by name and spends its own free source, as nim did before opencode-go.
  harness_set '.harnesses.atrain = (.harnesses.gotrain + {source: "nim"})'
  srcs go:ok:0.1 nim:ok:0.2 codex:ok:5
  TRAINEE_LANE=$(jq -c '.candidates += [{harness: "atrain", model: "glm"}]' <<<"$TRAINEE_LANE"); export TRAINEE_LANE
  unset TRAINEE_TRIED TRAINEE_CONF
  # No run logged: name order.
  : > "$DISPATCH_LANE_RUNS"
  LANE_RUNS=$DISPATCH_LANE_RUNS run trainee_harnesses
  assert_output $'atrain\ngotrain'
  # gotrain's last start is older: it walks first, against name order.
  jq -nc '{ts: "2026-12-05T10:00:00+00:00", lane: "trainee", harness: "gotrain", item: "old-g"}, {ts: "2026-12-05T11:00:00+00:00", lane: "trainee", harness: "atrain", item: "old-a"}' > "$DISPATCH_LANE_RUNS"
  LANE_RUNS=$DISPATCH_LANE_RUNS run trainee_harnesses
  assert_output $'gotrain\natrain'
  # Negative control: the same log with the times swapped puts atrain first again.
  jq -nc '{ts: "2026-12-05T10:00:00+00:00", lane: "trainee", harness: "atrain", item: "old-a"}, {ts: "2026-12-05T11:00:00+00:00", lane: "trainee", harness: "gotrain", item: "old-g"}' > "$DISPATCH_LANE_RUNS"
  LANE_RUNS=$DISPATCH_LANE_RUNS run trainee_harnesses
  assert_output $'atrain\ngotrain'
  # atrain started last and gotrain never: gotrain walks first. A run of another lane is no trainee start.
  jq -nc '{ts: "2026-12-05T10:00:00+00:00", lane: "trainee", harness: "atrain", item: "old-a"}, {ts: "2026-12-05T12:00:00+00:00", lane: "sonnet", harness: "gotrain"}' > "$DISPATCH_LANE_RUNS"
  LANE_RUNS=$DISPATCH_LANE_RUNS run trainee_harnesses
  assert_output $'gotrain\natrain'
  # One row the pool holds: the readout and the pass both give it to gotrain, and atrain finds none.
  row game agent tr-one "- [ ] fix(menu): the pause menu title is wrong #pts/1 #high $T <!-- id:tr-one -->"
  verdict game agent tr-one dispatch
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_success
  assert_equal "$(jq -cS '[.sources[].next[]] | map({(.harness): .id}) | add' <<<"$output")" '{"atrain":null,"gotrain":"tr-one"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'trainee floor: promoted row tr-one to queue item tr-one for gotrain'
  refute_output --partial 'for atrain'
}
