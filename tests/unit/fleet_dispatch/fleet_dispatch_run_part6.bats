#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split so each part fits one shard (ar-8486).

load 'run'


@test "run names the start_session cause in the FAILED reason and the activity log, not only exit 1 (ar-3995)" {
  game_ready
  stub wt 'echo "wt: disk full" >&2; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure
  assert_output --partial 'wt: disk full'
  grep -qE 'could not start queue item gm-1 \(exit 1\): .*wt: disk full.*wt new failed for queue item gm-1' \
    "$HOME/.local/state/agentctl/fleet-dispatch/activity.log" || fail "the cause is not in the activity log"
}


@test "run publishes FAILED when it could not judge" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' "- [ ] fix crash $T"
  echo 'not the schema object' > "$NOTES_FIXTURE/judge.out"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure
  assert_equal "$(outcome)" FAILED
  grep -q 'outcome=FAILED why: could not judge the new rows (the reply had no verdicts)' \
    "$HOME/.local/state/agentctl/fleet-dispatch/activity.log"
}


@test "a judge budget stop leaves no error verdict, and a pass with nothing else to do is BLOCKED, exit 0" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' "- [ ] fix crash $T"
  stub judge-stub 'echo "agentctl-run: dispatch-judge over its daily budget" >&2; exit 75'
  # an old cache, so the stop's touch shows in its mtime (the pass tail rewrites candidates on a newer one)
  mkdir -p "$FLEET_DISPATCH_DIR"; : > "$FLEET_DISPATCH_DIR/verdicts.jsonl"; touch -d '2020-01-01' "$FLEET_DISPATCH_DIR/verdicts.jsonl"
  touch -d '2020-01-02' "$SANDBOX/before"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'judge stopped at its budget'
  assert_equal "$(outcome)" BLOCKED
  [ "$FLEET_DISPATCH_DIR/verdicts.jsonl" -nt "$SANDBOX/before" ] || fail "the budget stop did not touch the cache"
  grep -q 'outcome=BLOCKED why: budget: could not judge the new rows (stopped at its budget)' \
    "$HOME/.local/state/agentctl/fleet-dispatch/activity.log" || fail "$(cat "$HOME/.local/state/agentctl/fleet-dispatch/activity.log")"
  # touched, not written: board_starved reads the mtime, and this stop is already published
  [ -f "$FLEET_DISPATCH_DIR/verdicts.jsonl" ] && [ ! -s "$FLEET_DISPATCH_DIR/verdicts.jsonl" ] || fail "$(cat "$FLEET_DISPATCH_DIR/verdicts.jsonl")"
}


# P239d: a fill whose open rows could not all be read settles FAILED with that why (pass.rs
# the_judges_budget_stop_blocks_and_any_other_failure_fails). A malformed dispatch override, which reached that
# read in the bash, now stops the pass at its conf before anything runs (dispatch_conf.rs Conf::load, EX_CONFIG).
@test "a pass with a malformed dispatch override stops at its conf (78) and starts nothing; with the row gone the next pass is not" {
  two_items
  acct "main:pace::5 points over its weekly pace (17% used, 7% of its week gone, 5 points of slack)"
  settings_unread
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure 78
  assert_output --partial 'is not key|value|from|until|by of its type'
  assert_not_called 'wt new'
  unset SETTINGS_OVERRIDES
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
}


# 2026-11-11 (ar-1675): the judge's daily cap led every gated pass's reason, so the Stopped line,
# hub Home and the queue-starved red named the judge's budget instead of the account hold.
@test "a pass a gate held: the gate is the reason and the Stopped line" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"
  two_items
  acct "main:pace::5 points over its weekly pace (17% used, 7% of its week gone, 5 points of slack)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  grep -q 'outcome=BLOCKED why: no account has room' "$d/activity.log" ||
    fail "$(cat "$d/activity.log")"
  echo "$(( $(date +%s) - 2 * 3600 - 30 ))" > "$d/held_since"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  assert_output 'Dispatch stopped 2h00m: no account has room; main is the closest, 5 points over its weekly pace. Clears when an account is back under its pace.'
}


@test "a judge budget stop does not stop the pass: a row the cache already judged still starts" {
  game_ready
  row game human 'fix the new crash' "- [ ] fix the new crash $T"
  stub judge-stub 'exit 75'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'judge stopped at its budget'
  assert_equal "$(outcome)" WORKED
}


@test "a backlog: the pass makes one judge call and wakes fleet-promote for the rest; another judge's lock holds no start" {
  local i
  export DISPATCH_PROMOTE_WAKE="$BATS_TEST_TMPDIR/state/board.changed"
  game_ready
  for i in $(seq 45); do row game human "k$i" "- [ ] k$i $T"; done
  stub judge-stub 'keys=$(grep -oE "\"key\":\"k[0-9]+\"" <<<"$2" | cut -d"\"" -f4 | sort -u)
    echo "judge $(wc -l <<<"$keys")" >> "$NOTES_FIXTURE/calls.log"
    jq -Rnc "{verdicts: [inputs | {project: \"game\", owner: \"human\", key: ., verdict: \"skip\", rule: \"unclear\", reason: \"r\"}]}" <<<"$keys"'
  cp "$FLEET_DISPATCH_DIR/verdicts.jsonl" "$SANDBOX/verdicts.before"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -oE '^(judge [0-9]+|wt new)' "$NOTES_FIXTURE/calls.log" | paste -sd,)" 'judge 40,wt new'
  [ -e "$DISPATCH_PROMOTE_WAKE" ] || fail "nothing was woken for the 5 rows left"
  run cmd_fill --wake
  assert_success
  assert_equal "$(jq -r 'select(.key | test("^k")).verdict' "$FLEET_DISPATCH_DIR/verdicts.jsonl" | sort | uniq -c | xargs)" '45 skip'
  # a promote on a board save is judging: the pass neither waits for it nor asks for its rows
  cp "$SANDBOX/verdicts.before" "$FLEET_DISPATCH_DIR/verdicts.jsonl"; : > "$NOTES_FIXTURE/calls.log"
  exec 8>"$FLEET_DISPATCH_DIR/.judge"; flock 8
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run 8>&-
  exec 8>&-
  assert_success
  assert_output --partial 'is judging, so this pass goes on'
  assert_not_called 'judge '
}


@test "negative control: a pass whose one judge call covered every row, or stopped at its budget, wakes nothing" {
  local i
  export DISPATCH_PROMOTE_WAKE="$BATS_TEST_TMPDIR/board.changed"
  game_ready
  row game human 'fix the new crash' "- [ ] fix the new crash $T"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ ! -e "$DISPATCH_PROMOTE_WAKE" ] || fail "woke fleet-promote with no row left to judge"
  for i in $(seq 45); do row game human "k$i" "- [ ] k$i $T"; done
  stub judge-stub 'exit 75'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'judge stopped at its budget'
  [ ! -e "$DISPATCH_PROMOTE_WAKE" ] || fail "woke fleet-promote for a judge with no budget"
}


@test "a failed judge call costs its own rows alone: a row the cache already judged is still promoted" {
  game_ready
  row game human 'fix the new crash' "- [ ] fix the new crash $T"
  stub judge-stub 'exit 7'
  run cmd_fill --wake
  assert_failure
  assert_output --partial 'promote: 1 row(s) queued, but could not judge the new rows ('
}


@test "run starts nothing with every run unit held, and starts once memory frees" {
  game_ready
  run_room 0
  project other beta "$SANDBOX/repos/other"
  row other human 'other work' '- [/] other work'
  started_item other-work lab:other-agent-1 run '' 'board:other:other work' running other
  printf 'other-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 1 run units held, none free'
  assert_not_called 'wt new'
  assert_equal "$(outcome)" NOOP
  run_room 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started game-agent-1'
}


# 2026-11-21: six of them met a per-project cap and held every playground start while 1 of 16 runners was busy;
# landing waiters cost no tokens or CPU (ar-4449).
@test "a landing waiter is not counted live, and six waiters of one project hold none of its items" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "agent-1"'
  line_state 5 6 app
  agent-queue add --project app --slug a1 "app work" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'live: 5 sessions, not counting'
  assert_output --partial 'started queue item a1'
  refute_output --partial 'merge line'
  local log="$HOME/.local/state/agentctl/fleet-dispatch/activity.log"
  grep -q 'started queue item a1' "$log" || fail "$(cat "$log")"
  if grep -q 'passed' <<<"$(grep 'started queue item a1' "$log")"; then fail "$(cat "$log")"; fi
}


@test "a missing or stale fleet state document holds every start: the live count is unknown" {
  game_ready
  fleet_state 0 30
  refuses 'live sessions unreadable: the fleet state document'
  assert_equal "$(outcome)" BLOCKED
  rm -f "$FLEET_STATE_FILE"
  refuses 'live sessions unreadable'
}


@test "headroom bounds what could start by the run units memory holds" {
  two_items
  run_room 1
  fleet_state 5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.could_start, .total_live, .held] | @tsv' <<<"$output")" $'1\t5\t'
  run_room 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.could_start, .held_kind] | @tsv' <<<"$output")" $'0\tunits'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'sessions:  5 live Claude sessions, 0 more wait on the human'
}
