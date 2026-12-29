#!/usr/bin/env bats
# fleet-bench, the canary harvest (src/fleet/src/bench/canary_cmd/harvest_run.rs): merged PRs that added tests become tasks verify passes, and the queue runs each once a lane.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 8 (estimated at 0.9 s a test plus the verify worktrees)

load 'common'
bats_require_minimum_version 1.5.0

# harvest_fixture: canary_fixture's repo plus three squash merges an hour before T0: #8 adds a test (`# test:` lines)
# with its fix, #9 changes code with no test, #10 adds a test that already passes at its base. The harvest config
# reads the repo as project game with an sh stack, and BENCH_PR_VIEW_CMD is a stub on PATH (a command seam splits on spaces, as the bash did) that gives each PR a title, body and url.
harvest_fixture() {
  canary_fixture
  local c=(git -C "$CREPO" -c user.email=t@t -c user.name=t)
  export GIT_COMMITTER_DATE="@$((T0 - 3600))" GIT_AUTHOR_DATE="@$((T0 - 3600))"
  echo 'echo hello; echo hello' > "$CREPO/greet2.sh"
  printf '# test: greets twice\n[ "$(sh greet2.sh | wc -l)" = 2 ]\n' > "$CREPO/tests/greet2.sh"
  "${c[@]}" add -A; "${c[@]}" commit -q -m 'feat(greet): greet twice (#8)'
  echo 'echo bye' > "$CREPO/bye.sh"
  "${c[@]}" add -A; "${c[@]}" commit -q -m 'feat(bye): say bye (#9)'
  echo 'echo hello' > "$CREPO/greet3.sh"
  printf '# test: greet.sh still says something\n[ -n "$(sh greet.sh)" ]\n' > "$CREPO/tests/lazy.sh"
  "${c[@]}" add -A; "${c[@]}" commit -q -m 'chore(greet): a third greeter (#10)'
  unset GIT_COMMITTER_DATE GIT_AUTHOR_DATE
  export BENCH_CANARY_HARVEST="$SANDBOX/harvest.json" BENCH_PR_VIEW_CMD=pr-view-stub
  jq -n '{per_week: 5, per_run: 5, days: 7, max_chars: 200, pts: [{lines: 2, pts: 1}, {lines: 50, pts: 2}],
    projects: {game: "sh"}, stacks: {sh: {tests: "^tests/.*\\.sh$", lay: "^tests/", name: "^# test: (.+)$", cmd: ["sh", "{tests}"]}}}' > "$BENCH_CANARY_HARVEST"
  cat > "$SANDBOX/bin/pr-view-stub" <<'STUB'
#!/usr/bin/env bash
jq -nr --arg n "$1" '["title \($n)", "what it does\nItem: some-slug\nReview: /code-review high, none", "https://github.com/o/r/pull/\($n)"] | @json'
STUB
  chmod +x "$SANDBOX/bin/pr-view-stub"
}

@test "canary harvest: a PR that added a test becomes a task verify passes; no test, and a test that passes at base, are logged and not kept" {
  harvest_fixture
  run "$SUBJECT" canary harvest
  assert_success
  assert_output --partial 'harvest: kept 1 of 2 verified, 1 skipped'
  H="$FLEET_BENCH_DIR/canary-harvest"
  run ls "$H"
  assert_output 'game-pr8.json'
  week=$(date -d "@$T0" +%Gw%V)
  run jq -c '[.pr, .pts, .accept, .oracle.paths, .oracle.cmd, .task, .harvested]' "$H/game-pr8.json"
  assert_output "[\"o/r#8\",1,[\"greets twice\"],[\"tests/greet2.sh\"],[\"sh\",\"tests/greet2.sh\"],\"title 8. what it does\",\"$week\"]"
  run jq -rc '"\(.id) \(.kept) \(.why)"' "$FLEET_BENCH_DIR/canary-harvest.jsonl"
  assert_line 'game-pr8 true ok game-pr8: base exit 1, merge passes'
  assert_line 'game-pr9 false no test file changed'
  assert_line --regexp '^game-pr10 false BAD game-pr10: base exit 0'
  # The harvested task is in the set every reader takes.
  run "$SUBJECT" canary verify game-pr8
  assert_success
  # Every PR was decided once: a second pass looks at none of them again.
  run "$SUBJECT" canary harvest
  assert_success
  assert_output --partial 'kept 0 of 0 verified, 0 skipped'
  assert_equal "$(wc -l < "$FLEET_BENCH_DIR/canary-harvest.jsonl")" 3
}

@test "canary harvest: a verify that may have failed for the host's sake is tried again, retries times; a regex that does not compile fails the pass" {
  harvest_fixture
  L="$FLEET_BENCH_DIR/canary-harvest.jsonl"; mkdir -p "$FLEET_BENCH_DIR"
  jq -nc '{id: "game-pr8", kept: false, retry: true, why: "BAD game-pr8: no worktree at base"}, {id: "game-pr9", kept: false, why: "no test file changed"},
    {id: "game-pr10", kept: false, retry: true, why: "x"}, {id: "game-pr10", kept: false, retry: true, why: "x"}' > "$L"
  run "$SUBJECT" canary harvest
  assert_success
  assert_output --partial 'kept 1 of 1 verified, 0 skipped'   # #8 again; #9 decided; #10 out of retries (2)
  run ls "$FLEET_BENCH_DIR/canary-harvest"
  assert_output 'game-pr8.json'
  jq '.stacks.sh.name = "^# test: (.+$"' "$BENCH_CANARY_HARVEST" > "$SANDBOX/h" && mv "$SANDBOX/h" "$BENCH_CANARY_HARVEST"
  run "$SUBJECT" canary harvest
  assert_failure
  assert_output --partial 'unreadable'
}

@test "canary harvest: --dry-run says each decision and writes nothing; per_run caps the verify runs a pass" {
  harvest_fixture
  run "$SUBJECT" canary harvest --dry-run
  assert_success
  assert_line --partial "would verify game-pr8: 1 pts, 1 new tests, lays 1 files, runs 'sh' 'tests/greet2.sh'"
  assert_line 'skip game-pr9: no test file changed'
  refute [ -e "$FLEET_BENCH_DIR/canary-harvest.jsonl" ]
  refute [ -e "$FLEET_BENCH_DIR/canary-harvest" ]
  jq '.per_run = 1' "$BENCH_CANARY_HARVEST" > "$SANDBOX/h" && mv "$SANDBOX/h" "$BENCH_CANARY_HARVEST"
  run "$SUBJECT" canary harvest
  assert_output --partial 'kept 0 of 1 verified'   # newest first: #10 is verified (BAD) and the pass stops; the next decides #9 and #8
  run "$SUBJECT" canary harvest
  assert_output --partial 'kept 1 of 1 verified'
}

@test "canary queue: a harvested task runs once a lane, left out on a lane with a scored run of it; a hand-made task replays" {
  harvest_fixture
  run "$SUBJECT" canary harvest
  assert_success
  week=$(date -d "@$T0" +%Gw%V)
  jq -nc --argjson e "$T0" --arg w "$week" '{epoch: $e, run: "canary-game-pr8-\($w)", id: "game-pr8", harness: "claude", model: "opus", pass: false, rc: 1}' > "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT_TRIAGE" canary queue
  assert_success
  assert_output "fleet-bench: canary: 1 queued, 0 already queued for $week"
  run ls "$CQ"
  assert_line "canary-greet-$week.json"
  refute_line --partial 'game-pr8'
  # Another lane has not run it: it queues there.
  run "$SUBJECT_TRIAGE" canary queue --harness claude --model sonnet --effort medium
  assert_success
  run ls "$CQ"
  assert_line "canary-game-pr8-$week-sonnet-me.json"
  # Named with --task, a harvested task queues even on a lane that ran it.
  jq -nc --argjson e "$T0" --arg w "$week" '{epoch: $e, run: "canary-game-pr8-\($w)-haiku-lo", id: "game-pr8", harness: "claude", model: "haiku", effort: "low", pass: true, rc: 0}' >> "$FLEET_BENCH_DIR/canary.jsonl"
  run "$SUBJECT_TRIAGE" canary queue --harness claude --model haiku --effort low --task game-pr8
  assert_success
  run ls "$CQ"
  assert_line "canary-game-pr8-$week-haiku-lo.json"
}
