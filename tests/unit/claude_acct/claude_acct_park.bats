#!/usr/bin/env bats
# claude-acct park (lib/park.sh): moving a live session to another account: move, park, unpark and the process facts they read.
# claude-acct reads no network: usage is seeded as cache files and curl is stubbed. The setup and stubs every claude_acct_*.bats loads are in claude_acct/common.bash.
# shard-seconds: 10 (estimate from the test count of claude_acct.bats, which main run 46508954763 did not measure; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0

load 'common'

@test "move refuses a busy session, a dialog and an unknown status" {
  src
  run refusal busy "" "$ALT" 10 alt "5h 1%"
  assert_success; assert_output --partial 'busy mid-turn'
  run refusal waiting "" "$ALT" 10 alt "5h 1%"
  assert_success; assert_output --partial 'permission or question dialog'
  run refusal compacting "" "$ALT" 10 alt "5h 1%"
  assert_success; assert_output --partial "unknown session status 'compacting'"
}

@test "move refuses when no account has room, or nothing is known about room" {
  src
  run refusal idle "" "$ALT" 100 alt "5h 2%, 7d 100%"
  assert_success; assert_output 'no account has room (the best is alt: 5h 2%, 7d 100%)'
  run refusal idle "" "$ALT" 99.5 alt "x"
  assert_failure
  run refusal idle "" "" "" "" ""
  assert_success; assert_output --partial 'no usage data'
}

@test "move refuses a session with background shells unless told to stop them" {
  src
  run refusal shell "" "$ALT" 10 alt "5h 1%" 0
  assert_success; assert_output --partial 'pass --stop-shells'
  run refusal shell "" "$ALT" 10 alt "5h 1%"
  assert_success; assert_output --partial 'background shells are running'
  run refusal shell "" "$ALT" 10 alt "5h 1%" 1
  assert_failure; assert_output ''
}

@test "move refuses a session already on the account with the most room" {
  src
  run refusal shell "$ALT" "$ALT" 10 alt "5h 1%" 1
  assert_success; assert_output --partial 'already on alt'
  run refusal idle "" "" 10 main "5h 1%"
  assert_success; assert_output --partial 'already on main'
  run refusal idle "" "$ALT" 10 alt "5h 1%"
  assert_failure; assert_output ''
}

@test "the background-shell dialog is answered by its own option number" {
  src
  # the dialog as Claude Code 2.1.312 draws it
  run dialog_choice $'  Background work is running\n  ❯ 1. Exit and stop tasks\n    2. Move to background and exit\n    3. Stay'
  assert_output 1
  run dialog_choice $' > 1. Stay\n   2. Move to background and exit\n   3. Exit and stop tasks'
  assert_output 3
  run dialog_choice $'❯ /exit\n  bypass permissions on'
  assert_output ''
}

@test "a resumed claude keeps the model, permission and dropped-tools flags and drops the brief" {
  src
  mkdir -p "$SANDBOX/proc/42"
  printf 'claude\0--model\0opus\0--disallowedTools\0Workflow,ScheduleWakeup\0--permission-mode\0bypassPermissions\0/one-shot do --model it\0' > "$SANDBOX/proc/42/cmdline"
  run carry_flags 42
  assert_output '--model opus --disallowedTools Workflow\,ScheduleWakeup --permission-mode bypassPermissions '
  printf 'claude\0--dangerously-skip-permissions\0--model=sonnet\0' > "$SANDBOX/proc/42/cmdline"
  run carry_flags 42
  assert_output '--dangerously-skip-permissions --model sonnet '
  printf 'claude\0' > "$SANDBOX/proc/42/cmdline"
  run carry_flags 42
  assert_output ''
}

@test "a process's parent and account come from its own proc entry" {
  src
  mkdir -p "$SANDBOX/proc/7"
  echo '7 (my (odd) name) S 3 7 7 0 -1' > "$SANDBOX/proc/7/stat"
  run ppid_of 7
  assert_output 3
  printf 'A=1\0CLAUDE_CONFIG_DIR=%s/\0' "$ALT" > "$SANDBOX/proc/7/environ"
  run acct_store config-dir 7
  assert_output "$ALT"
  printf 'CLAUDE_CONFIG_DIR=%s\0' "$HOME/.claude" > "$SANDBOX/proc/7/environ"
  run acct_store config-dir 7
  assert_output ''
  printf 'A=1\0' > "$SANDBOX/proc/7/environ"
  run acct_store config-dir 7
  assert_output ''
}

@test "a claude counts as the pane's when it runs anywhere under the pane's process" {
  src
  for p in "5 1" "6 5" "7 6"; do set -- $p; mkdir -p "$SANDBOX/proc/$1"; echo "$1 (x) S $2 0" > "$SANDBOX/proc/$1/stat"; done
  run descends 7 5; assert_success
  run descends 5 5; assert_success
  run descends 5 7; assert_failure
  run descends 7 9; assert_failure
}

@test "background shells are the claude's children that source a shell snapshot" {
  src
  mkdir -p "$SANDBOX/proc/"{50,51,52,53}
  echo '50 (claude) S 1 0' > "$SANDBOX/proc/50/stat"
  echo '51 (zsh) S 50 0' > "$SANDBOX/proc/51/stat"
  printf '/bin/zsh\0-c\0source /x/shell-snapshots/s.sh && eval '"'"'scripts/test/suite.sh --retry'"'"'\0' > "$SANDBOX/proc/51/cmdline"
  echo '52 (npm exec) S 50 0' > "$SANDBOX/proc/52/stat"
  printf 'npm\0exec\0@playwright/mcp\0' > "$SANDBOX/proc/52/cmdline"
  echo '53 (zsh) S 9 0' > "$SANDBOX/proc/53/stat"
  printf '/bin/zsh\0-c\0source /x/shell-snapshots/s.sh\0' > "$SANDBOX/proc/53/cmdline"
  run bg_shells 50
  assert_output "51  scripts/test/suite.sh --retry' "
}

# --- park: which shells may be stopped, and what it refuses ---
@test "park: a wait on GitHub is remote, a gate, suite or Unity run is local, anything else is other" {
  src
  local c
  for c in 'gh-run-wait 123 Release' '/home/u/.local/bin/gh-run-wait 123' \
           'gh run watch 123 --exit-status' 'gh pr checks 9 --watch --interval 60' \
           'until gh pr checks 9 | grep -q pass; do sleep 60; done' \
           'while ! gh run view 1 --json status | grep -q completed; do sleep 30; done'; do
    run shell_kind "$c"; assert_output remote
  done
  for c in 'scripts/test/ci-gate.sh --pr 9' 'scripts/test/suite.sh --retry' './run.sh EditMode' \
           '/opt/Unity/Editor/Unity -projectPath x' 'unity-editor -batchmode -quit' \
           'until scripts/test/ci-gate.sh; do sleep 5; done' 'gh run watch 1 && scripts/test/suite.sh'; do
    run shell_kind "$c"; assert_output local
  done
  for c in 'npm run dev' 'tail -f build.log' 'sleep 600' 'gh run list' 'gh pr checks 9' 'scripts/test/rerun.sh' 'vi gh-run-waiter'; do
    run shell_kind "$c"; assert_output other
  done
}

@test "park: stopping shells is refused for a local run first, then for anything not a remote wait" {
  src
  run shells_refusal $'41  gh run watch 1\n42  until gh pr checks 9; do sleep 60; done'
  assert_failure; assert_output ''
  run shells_refusal ''
  assert_failure
  run shells_refusal $'41  tail -f x.log\n42  scripts/test/ci-gate.sh --pr 9'
  assert_success
  assert_output 'a local gate or suite is running (42: scripts/test/ci-gate.sh --pr 9); stopping it throws the run away, so park it once the run ends'
  run shells_refusal $'41  gh run watch 1\n43  npm run dev'
  assert_success
  assert_output 'a background shell is not a remote wait (43: npm run dev); park it once it ends'
}

@test "park: refuses on the session's state alone, never on which account has room" {
  src
  run hold_refusal park busy 0
  assert_success; assert_output 'busy mid-turn; park it once the turn ends'
  run hold_refusal park waiting 1
  assert_success; assert_output --partial 'permission or question dialog'
  run hold_refusal park shell 0
  assert_success; assert_output 'background shells are running; park it once they finish, or pass --stop-shells to stop them'
  run hold_refusal park shell 1
  assert_failure; assert_output ''
  run hold_refusal park idle 0
  assert_failure; assert_output ''
  run hold_refusal park compacting 0
  assert_success; assert_output --partial "unknown session status 'compacting'"
}

@test "unpark: the resume is told it was parked and to re-check its wait, on the account named" {
  src
  run resume_prompt park main alt idle
  assert_output --partial 'This session was parked to save Claude usage'
  assert_output --partial 'resumed on the alt account'
  assert_output --partial 're-check it before you carry on'
  refute_output --partial 'Parking stopped'
  run resume_prompt park main alt shell
  assert_output --partial 'Parking stopped your background waits'
  run resume_prompt move main alt idle
  assert_output --partial 'moved from the main Claude account to alt'
  run resume_cmd 0 "/w t" "" 'claude --resume s1' 'hi there'
  assert_output "cd /w\\ t && env -u CLAUDE_CONFIG_DIR claude --resume s1 hi\\ there"
  # A pane that is its claude gets the launch env; with no claude-telemetry.sh it says so, and still
  # carries the queue item.
  run resume_cmd 1 /w /a 'claude --resume s1' hi fix-menu
  assert_line --index 0 --partial 'no launch env from'
  assert_line --index 1 'CLAUDE_CONFIG_DIR=/a AGENT_QUEUE_ITEM=fix-menu claude --resume s1 hi'
}
