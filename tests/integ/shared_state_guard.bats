#!/usr/bin/env bats
# shared-state-guard.py: a session may not take the top of the stash stack every worktree shares,
# leave an unnamed stash, or switch an agentctl unit off behind its conf (ar-5505). The guard only
# parses the command; nothing here runs git stash or systemctl.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  # It has no main: walker-guards runs it with forge-guard's walker, as on every Bash call.
  WALKER="$BATS_TEST_DIRNAME/../../.claude/hooks/walker-guards.py"
  mkdir -p "$BATS_TEST_TMPDIR/work"
}

at() { jq -nc --arg c "$1" --arg d "$BATS_TEST_TMPDIR/work" '{tool_name:"Bash", cwd:$d, tool_input:{command:$c}}' | python3 "$WALKER"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'shared-state-guard:'; }
allowed() { assert_success; assert_output ''; }

@test "a stash command that takes the top entry, clears the stack or leaves an unnamed entry is denied" {
  local c
  for c in 'git stash' 'git stash -u' 'git stash push' 'git stash push -u -- a.txt' 'git stash save' \
    'git stash pop' 'git stash pop stash@{1}' 'git stash apply' 'git stash apply --index' 'git stash drop' \
    'git stash drop -q' 'git stash clear' 'git stash branch tmp' 'git -C /w stash pop' \
    "bash -c 'git stash pop'" 'cd /w && git stash' 'sudo git stash pop' 'git stash push -u -m' 'git stash push -- -m' 'git stash -um'; do
    run at "$c"
    denied
  done
  assert_output --partial 'git stash push -u -m'
  assert_output --partial 'git stash apply <sha>'
}

@test "a named push and a stash command that names its entry pass, and so do the read-only ones" {
  local c
  for c in 'git stash push -u -m "p7-ab"' 'git stash push --message=p7-ab' 'git stash -um p7-ab' 'git stash push -mp7-ab -- a.txt' 'git stash save p7-ab' \
    'git stash apply 3f2a9c1' 'git stash apply stash@{2}' 'git stash drop stash@{0}' 'git stash branch tmp stash@{1}' \
    'git stash list' "git stash list --format='%H %gs'" 'git stash show -p' 'git stash create' 'git stash store 3f2a9c1' \
    'git commit -m "git stash pop"' 'rg "git stash pop" docs'; do
    run at "$c"
    allowed
  done
}

@test "systemctl stop, disable or mask of an agentctl timer or service is denied, naming agentctl disable" {
  local c
  for c in 'systemctl --user stop agentctl-comms.timer' 'systemctl stop --user agentctl@comms.service' \
    'systemctl --user disable --now agentctl-comms.timer' 'systemctl --user mask agentctl-dream.timer' \
    "systemctl --user stop 'agentctl-*.timer'" 'systemctl --user stop foo.service agentctl-comms.timer' \
    'systemctl -q --user stop agentctl-comms.timer' "systemctl --user stop 'agentctl*'" \
    'systemctl --user kill agentctl@comms.service'; do
    run at "$c"
    denied
  done
  assert_output --partial 'agentctl disable <name>'
  assert_output --partial 'agentctl reload'
}

@test "reading an agentctl unit, starting one and stopping another unit pass" {
  local c
  for c in 'systemctl --user status agentctl-comms.timer' 'systemctl --user list-timers --all agentctl-*' \
    'systemctl --user start agentctl@comms.service' 'systemctl --user restart agentctl@comms.service' \
    'systemctl --user stop pipewire.service' 'agentctl disable comms' 'agentctl stop comms' \
    'systemctl --user show -p ActiveState agentctl-comms.timer'; do
    run at "$c"
    allowed
  done
}

@test "a payload for another tool is allowed" {
  run bash -c "jq -nc '{tool_name:\"Read\", tool_input:{file_path:\"/x\"}}' | python3 '$WALKER'"
  allowed
}

@test "a .md put at the top of the plan store by redirect, tee or Write is denied" {
  # The guard resolves ~ against HOME, so the store is this test's own.
  export HOME="$BATS_TEST_TMPDIR/home"
  mkdir -p "$HOME/.agent/plans/_live" "$HOME/.agent/plans/dotfiles"
  local c
  for c in $'cat > ~/.agent/plans/ar-1-pr.md <<\'E\'\nbody\nE' 'echo x >> "$HOME/.agent/plans/note.md"' \
    'echo x | tee -a ~/.agent/plans/note.md' 'cd ~/.agent/plans && printf x > note.md' \
    "bash -c 'echo x > ~/.agent/plans/note.md'" 'echo x > ~/.agent/plans/$slug-pr.md'; do
    run at "$c"
    denied
  done
  assert_output --partial 'write it under /tmp'
  run bash -c 'jq -nc --arg p "$HOME/.agent/plans/note.md" "{tool_name:\"Write\", tool_input:{file_path:\$p, content:\"x\"}}" | python3 "$1"' _ "${WALKER%/*}/shared-state-guard.py"
  denied
}

@test "a plan store write below the top, a non-md, a read and a move out all pass" {
  export HOME="$BATS_TEST_TMPDIR/home"
  mkdir -p "$HOME/.agent/plans/_live" "$HOME/.agent/plans/dotfiles"
  local c
  for c in 'echo x > ~/.agent/plans/_live/ar-1.md' 'echo x > ~/.agent/plans/dotfiles/ar-1.md' \
    'echo x >> ~/.agent/plans/approved.jsonl' 'cat ~/.agent/plans/note.md > /tmp/note.md' \
    'mv ~/.agent/plans/note.md ~/.agent/plans/_archive/' 'git commit -m "cat > ~/.agent/plans/x.md"' \
    'cd ~/.agent/plans && ls > /tmp/list.md'; do
    run at "$c"
    allowed
  done
  run bash -c 'jq -nc --arg p "$HOME/.agent/plans/_live/ar-1.md" "{tool_name:\"Write\", tool_input:{file_path:\$p, content:\"x\"}}" | python3 "$1"' _ "${WALKER%/*}/shared-state-guard.py"
  allowed
}
