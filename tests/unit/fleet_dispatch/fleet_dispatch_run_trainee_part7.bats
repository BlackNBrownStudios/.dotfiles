#!/usr/bin/env bats
# A part of fleet_dispatch_run_trainee.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 73 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'fleet_dispatch_run_trainee'


@test "trainee floor: a board row that names no file is promoted and started; its diff's files are checked instead (ar-4739)" {
  trainee_ready
  export ACCT_FLEET_CAP=6 DISPATCH_LOW_WATER=0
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
  export ACCT_FLEET_CAP=6 DISPATCH_LOW_WATER=0 DISPATCH_DETAIL_CHARS=20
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
  export ACCT_FLEET_CAP=6 DISPATCH_LOW_WATER=0 DISPATCH_LANE_RUNS="$SANDBOX/runs.jsonl"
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
