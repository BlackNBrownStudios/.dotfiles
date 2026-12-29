#!/usr/bin/env bats
# shared-state-guard.py: a session may not take the top of the stash stack every worktree shares,
# leave an unnamed stash, or switch an agentctl unit off behind its conf (ar-5505). The guard only
# parses the command; nothing here runs git stash or systemctl.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  # It has no main: walker-guards runs it with forge-guard's walker, as on every Bash call.
  WALKER="$BATS_TEST_DIRNAME/../../.claude/hooks/walker-guards.py"
  # Not scratch, and need not exist: a repo under the test dir is scratch, which the git rules pass.
  W=/srv/shared-state-guard-fake
}

at() { jq -nc --arg c "$1" --arg d "${2:-$W}" '{tool_name:"Bash", cwd:$d, tool_input:{command:$c}}' | python3 "$WALKER"; }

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

@test "setting a user.* key in a repo's config is denied, naming git -c" {
  local c
  for c in 'git config user.name v' 'git config user.email v@x; git config user.name v' 'git config --local user.email v@x' \
    'git -C /w config user.name v' 'cd /w && git config set user.name v' 'git config --worktree user.signingkey k' \
    'git config --replace-all user.name v' 'git config User.Email v@x' "bash -c 'git config user.email v@x'"; do
    run at "$c"
    denied
  done
  assert_output --partial 'git -c user.name='
}

@test "reading or unsetting an identity, one command's -c and a global or file write pass" {
  local c
  for c in 'git config user.name' 'git config --get user.email' "git config --get-regexp '^user\\.'" \
    'git config --local --unset-all user.name' 'git config unset user.email' 'git -c user.name=v -c user.email=v@x commit -m y' \
    'git config --global user.name Kenneth' 'git config --file /tmp/c user.name v' 'git config core.editor vim'; do
    run at "$c"
    allowed
  done
}

@test "the git rules pass in a scratch repo, a worktree of one, and a scratch dir git init makes; a cd out of it is denied again (ar-11899)" {
  local T="$BATS_TEST_TMPDIR" c
  git init -q "$T/repo" && git -C "$T/repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  git -C "$T/repo" worktree add -q "$T/wt" -b x
  for c in 'git config user.name t' 'git stash pop' 'git stash'; do
    run at "$c" "$T/repo"
    allowed
    run at "$c" "$T/wt"
    allowed
  done
  # A dir with no repo yet is not a scratch repo: git config there reaches ~/.gitconfig's includes and the caller's repo.
  run at "git init -q $T/new && git -C $T/new config user.email t@t"
  denied
  run at "cd $W && git config user.name v" "$T/repo"
  denied
}

@test "a payload for another tool is allowed" {
  run bash -c "jq -nc '{tool_name:\"Read\", tool_input:{file_path:\"/x\"}}' | python3 '$WALKER'"
  allowed
}
