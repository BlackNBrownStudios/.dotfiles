#!/usr/bin/env bats
# fleet-dispatch, a `run` pass on the trainee floor: its gates, the gateway, its ladder slots, batch reviews and trainee landers.
# One of five files (fleet_dispatch_run_trainee.bats, _part2 to _part5), split so CI shards can spread them, each under ci.md's
# 220 s per-file ceiling (ar-8050, ar-5740; _part2 weighed 381 s until it was split into _part2 and _part5). The setup and
# fixtures all five use are in fleet_dispatch_run_trainee.bash beside them.
# shard-seconds: 140 (measured, PR run 47779928209 scaled to the 422 s main table; main's table replaces it once it lists this file)

load 'fleet_dispatch_run_trainee'

# 2026-11-19: three trainee runs started on the workstation while razer-laptop sat at load 0.25.
@test "fleet_first: a trainee floor start goes to a worker that lists trainee and runs its harness, while this machine has room" {
  trainee_ready
  srcs go:ok:0.1 codex:reserve:5
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0
  fleet_state 8
  agent-queue add --project game --slug t-one --priority low --tags tier1 "Fix the menu title #pts/1" >/dev/null
  # Negative control: the worker lists trainee but does not run gotrain, so the run starts here.
  worker '2.0 16 1 50' true '[trainee]' '[gotrain]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --regexp 'started queue item t-one on gotrain \((glm|kimi)\), a trainee run'
  refute_output --partial 'started queue item t-one on razer-laptop'
  agent-queue move t-one done --status cancelled >/dev/null
  agent-queue add --project game --slug t-two --priority low --tags tier1 "Fix the menu label #pts/1" >/dev/null
  printf 'harnesses\ngotrain\n' >> "$NOTES_FIXTURE/ssh.probe"
  stub fleet-dispatch "exec $(printf %q "$REPO_ROOT/.local/bin/fleet-dispatch") \"\$@\""   # the worker's own copy, over ssh
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item t-two on razer-laptop on gotrain'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
}

# 2026-11-18 23:14: load 46.6 on 28 cores here shut the trainee floor while every trainee run went to
# razer-laptop at load 4 (ar-3507); an unreadable Claude usage shut it too, though a trainee spends none.
@test "trainee floor: with no Claude usage readable and this machine over its pace it starts on a free worker; an agent-hold still shuts it" {
  trainee_ready
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0
  fleet_state 8
  acct main:unread
  over_pace_here
  worker '2.0 16 1 50' true '[trainee]' '[gotrain]'
  printf 'harnesses\ngotrain\n' >> "$NOTES_FIXTURE/ssh.probe"
  agent-queue add --project game --slug t-one --priority low --tags tier1 "Fix the menu title #pts/1" >/dev/null
  # Negative control first: the dispatch hold still shuts the floor, and nothing starts.
  stub agent-hold '[ "$1" = check ] || exit 0; echo "held: dispatch since 2026-11-20T00:00:00Z by human: a test"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_equal "$(jq -c '.floor' <<<"$output")" '{"state":"shut","why":"held (agent-hold dispatch) by human: a test"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item t-one'
  assert_not_called 'opencode run'
  stub agent-hold 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_equal "$(jq -c '.floor.state' <<<"$output")" '"open"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'trainee floor: shut'
  assert_output --partial 'started queue item t-one on razer-laptop on gotrain'
}

# 2026-11-29: three trainee harnesses each judged the same 430 board rows, 47 s of a pass (ar-6530).
@test "trainee_board_pick: a row trainee_why refuses goes to the refused file, which the next harness's walk skips; a row only a harness's projects refuse stays" {
  trainee_ready
  r="$SANDBOX/repos/game"
  mkdir -p "$r/scripts"
  printf '#!/usr/bin/env bash\necho hi\n' > "$r/scripts/setup"
  git -C "$r" add -A && git -C "$r" -c user.name=t -c user.email=t@t commit -qm base
  rows='{"project":"game","key":"tr-big","text":"- [ ] fix(menu): fix scripts/setup #pts/5 <!-- id:tr-big -->"}
{"project":"game","key":"tr-ok","text":"- [ ] fix(menu): fix scripts/setup #pts/1 <!-- id:tr-ok -->"}'
  run trainee_board_pick gotrain "$rows" "$SANDBOX/refused"
  assert_success
  assert_output --partial '"key":"tr-ok"'
  assert_equal "$(cat "$SANDBOX/refused")" "$(printf 'game\ttr-big')"
  # A harness whose projects leave game out takes neither, and refuses tr-ok for its projects alone.
  : > "$SANDBOX/refused"
  jq '.harnesses.gotrain.projects = ["dotfiles"]' "$HARNESSES" > "$SANDBOX/harnesses-dotfiles.json"
  HARNESSES="$SANDBOX/harnesses-dotfiles.json"
  run trainee_board_pick gotrain "$rows" "$SANDBOX/refused"
  assert_success; assert_output ''
  assert_equal "$(cat "$SANDBOX/refused")" "$(printf 'game\ttr-big')"
}

# 2026-11-19: the floor read only judged day_picks rows, about 9 a day, while 653 open rows were #pts/1-3 (ar-3727).
@test "trainee floor: it draws from every open agent row, unjudged ones too; a row a failed or skip verdict holds, or a human row, stays out; a tier-3 row keeps the tier-3 gate" {
  trainee_ready
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0 DISPATCH_LOW_WATER=0
  fleet_state 8
  r="$SANDBOX/repos/game"
  mkdir -p "$r/scripts"
  printf '#!/usr/bin/env bash\necho hi\n' > "$r/scripts/setup"
  git -C "$r" add -A && git -C "$r" -c user.name=t -c user.email=t@t commit -qm base
  # Ahead of the one it takes: a human-lane row and a row whose session died, both naming a file it takes.
  row game human tr-human "- [ ] fix(menu): fix scripts/setup #pts/1 #high $T <!-- id:tr-human -->"
  row game agent tr-dead "- [ ] fix(menu): fix scripts/setup #pts/1 #high $T <!-- id:tr-dead -->"
  verdict game agent tr-dead failed; verdict game agent tr-dead failed   # DISPATCH_FIX_TRIES failures hold it
  # The judge's skip holds a row too, and a tier-3 row it dispatched stays the tier-3 gate's.
  row game agent tr-skip "- [ ] fix(menu): fix scripts/setup #pts/1 #high $T <!-- id:tr-skip -->"
  verdict game agent tr-skip skip
  pr_lane_ready
  row agent-runtime agent t3-a '- [ ] wt done never reaps (worktree.sh:213) #tier/3 #high'
  pr_lane_verdict t3-a wt
  # No verdict: no claude session pulls it, a trainee does.
  row game agent tr-ok "- [ ] fix(menu): fix scripts/setup #pts/1 #low $T <!-- id:tr-ok -->"
  # A watch red on the board triage files on is triage_promote's alone (ar-6096).
  row game agent tr-red "- [ ] check(watch): game-budget tripped since 2026-11-16, expected: x #pts/1 #low $T <!-- id:tr-red -->"
  # So is a keyed red its route queues: the trainee floor promoted the release-window unit row while the
  # nightly red held its cause (2026-12-03, ar-7445).
  row game agent tr-unit "- [ ] fix(unit): agentctl@release-window.service failed: exit-code #pts/1 #low $T <!-- id:tr-unit -->"
  export KPI_BOARD=game TRIAGE_ROUTES="$SANDBOX/triage-routes"
  printf '%s\tagent\tfleet-runners\tfix it\t-\n' '^fix\(unit\): ([^ ]+) failed' > "$TRIAGE_ROUTES"
  run trainee_rows
  assert_success
  assert_equal "$(jq -r 'select(.key | startswith("tr-")) | .key' <<<"$output")" tr-ok
  assert_equal "$(jq -r 'select(.key == "t3-a") | "\(.worker) \(.area)"' <<<"$output")" 'tier3 wt'
  run row_task "$(jq -c 'select(.key == "t3-a")' <<<"$output")"
  assert_output 'wt done never reaps (worktree.sh:213) #tier/3 #high'
  # Negative control: a route that matches but queues nothing (an alert route, the row no watch) leaves it to the floor.
  printf '%s\talert\t-\tpage\t-\n' '^fix\(unit\): ([^ ]+) failed' > "$SANDBOX/alert-routes"
  TRIAGE_ROUTES="$SANDBOX/alert-routes" run trainee_rows
  assert_success
  assert_equal "$(jq -r 'select(.key | startswith("tr-")) | .key' <<<"$output" | sort | paste -sd,)" tr-ok,tr-unit
  run "$REPO_ROOT/.local/bin/fleet-dispatch" trainee-pool --json
  assert_success
  assert_equal "$(jq -r .eligible <<<"$output")" 1
  # Negative control: the claude fill lists the board row but starts no unjudged row; it waits on the judge.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill --dry-run --json
  assert_success
  assert_equal "$(jq -r 'select(.key == "tr-ok") | .state' <<<"$output")" unjudged
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'trainee floor: promoted row tr-ok to queue item tr-ok for gotrain'
  for k in human dead skip; do
    [ -z "$(agent-queue show "tr-$k" --json 2>/dev/null)" ] || fail "the trainee floor promoted tr-$k"
  done
  # The run's reap put the dead row on the board's decision sheet: it waits on its line there, not on its failures (plan naur P4).
  assert_output --partial 'asked about game: tr-dead (failed 2 times, decision sheet '
  grep -qE '#ask/[A-Za-z0-9_-]+/line <!-- id:tr-dead -->' "$NOTES_FIXTURE/rows.game.agent" || fail "dead row not gated on its sheet line"
  assert_equal "$(jq -r 'select(.key == "tr-dead") | .verdict' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | tail -1)" cleared
  run trainee_rows
  refute_output --partial '"key":"tr-dead"'
}

# trainee-steady-queue P3: a harness's slots are its source's room (claude-acct room --source), which counts
# every item live on the source, canaries too (claude_acct_sources.bats "a source with canaries live gets the smaller cap").
@test "trainee floor: a harness's ladder slots are its source's room: refused with the source's why, open with room; no source, refused" {
  trainee_ready
  local conf='{"candidates":[{"harness":"gotrain","model":"glm"}],"max_waiting":5}'
  src_shut go 'go: its 2 live sessions are all it takes (max_live 2)'
  TRAINEE_CONF=$conf run ladder_open_why gotrain
  assert_failure; assert_output 'gotrain: go: its 2 live sessions are all it takes (max_live 2)'
  assert_called 'claude-acct room --source go'
  # Negative control: the same harness once go has room is open.
  rm "$NOTES_FIXTURE/src.go"
  TRAINEE_CONF=$conf run ladder_open_why gotrain
  assert_success
  # A source with no cap in the sources file takes one trainee item at a time: open with none live, shut at one.
  echo '{"max_live":null,"live":0}' > "$NOTES_FIXTURE/live.go"
  TRAINEE_CONF=$conf run ladder_open_why gotrain
  assert_success
  echo '{"max_live":null,"live":1}' > "$NOTES_FIXTURE/live.go"
  TRAINEE_CONF=$conf run ladder_open_why gotrain
  assert_failure; assert_output 'gotrain: go: its 1 live item and no cap in the sources file (max_live, or rpm and run_rpm) take its one slot'
  harness_set '.harnesses.gotrain.source = null'
  TRAINEE_CONF=$conf run ladder_open_why gotrain
  assert_failure; assert_output "gotrain has no source in $DISPATCH_HARNESSES"
}
