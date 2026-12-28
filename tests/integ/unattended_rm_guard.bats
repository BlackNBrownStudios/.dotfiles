#!/usr/bin/env bats
# unattended-rm-guard.py: a dispatched session's rm names its paths literally, outside sh -c, so it
# never stops on Claude Code's rm dialog that nobody answers (ar-11596). One test per dialog text,
# and a literal-path rm as the negative control.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  GUARD="$BATS_TEST_DIRNAME/../../.claude/hooks/unattended-rm-guard.py"
  export AGENT_QUEUE_ITEM=ar-test
  unset CODEX_THREAD_ID
}

at() { jq -nc --arg c "$1" '{tool_name:"Bash", cwd:"/tmp", tool_input:{command:$c}}' | python3 "$GUARD"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'unattended-rm-guard:'; }
allowed() { assert_success; assert_output ''; }

@test "'possibly-empty variable path': an rm on a variable is denied with the rewrite" {
  local c
  for c in 'rm -rf "$T"/x' 'rm -rf $T' 'rm -f -- "${OUT}/a.json"' 'cd /tmp && rm -rf "$d/build"' \
    'for d in a b; do rm -rf "$d"; done' 'sudo rm -rf "$T"'; do
    run at "$c"
    denied
    assert_output --partial 'possibly-empty variable path'
    assert_output --partial 'then run `rm` on the literal path it printed'
  done
  run at 'rm -rf "$T"/x'
  assert_output --partial 'echo \"$T/x\"'
}

@test "the same dialog on \"\${d:?}\" set from \$PWD is denied: :? does not satisfy the check" {
  run at 'd=$PWD; rm -rf "${d:?}"/build'
  denied
  assert_output --partial 'possibly-empty variable path'
  assert_output --partial '${d:?}` included'
  assert_output --partial 'echo \"${d:?}/build\"'
}

@test "a \$(...) or backtick target is denied, pointing at running that command alone" {
  local c
  for c in 'rm -rf "$(git rev-parse --show-toplevel)/out"' 'rm -f `mktemp`'; do
    run at "$c"
    denied
    assert_output --partial 'a $(...) output'
    assert_output --partial 'run that command alone'
  done
}

@test "'shell -c script runs rm and could not be checked': rm inside sh -c or eval is denied" {
  local c
  for c in "bash -c 'rm -rf /tmp/literal'" "sh -c 'cd /tmp && rm -f x'" "zsh -lc 'rm -rf \"\$d\"'" \
    'eval rm -rf /tmp/x' "env FOO=1 bash -c 'true; rm -rf /tmp/y'"; do
    run at "$c"
    denied
    assert_output --partial 'could not be checked'
    assert_output --partial 'Run the rm as its own command'
  done
  run at "bash -c 'rm -rf /tmp/literal'"
  assert_output --partial 'not inside bash -c'
}

@test "negative control: a literal-path rm, rm in quoted text or a heredoc, and git rm pass" {
  local c
  for c in 'rm -rf /tmp/literal' 'rm -f ~/.cache/tool/0b7e/out.json' 'rm -rf build dist' "echo 'rm -rf \$d'" \
    'git rm "$f"' "bash -c 'echo hi'" "$(printf 'cat <<EOF\nrm -rf $d\nEOF')" 'rmdir "$d"'; do
    run at "$c"
    allowed
  done
}

@test "an attended session (no AGENT_QUEUE_ITEM) is left to answer the dialog itself" {
  unset AGENT_QUEUE_ITEM
  run at 'rm -rf "$T"/x'
  allowed
  run at "bash -c 'rm -rf /tmp/literal'"
  allowed
}

@test "a Codex session (CODEX_THREAD_ID) passes: Codex has no such dialog" {
  CODEX_THREAD_ID=0b7e5a00-0000-4000-8000-00000000cccc run at 'rm -rf "$T"/x'
  allowed
}

@test "walker-guards runs it: the deny names this guard" {
  run bash -c "jq -nc --arg c 'rm -rf \"\$T\"/x' '{tool_name:\"Bash\", cwd:\"/tmp\", tool_input:{command:\$c}}' | python3 '$BATS_TEST_DIRNAME/../../.claude/hooks/walker-guards.py'"
  denied
}

@test "fail-open: bad input allows" {
  run bash -c "echo 'not json' | python3 '$GUARD'"
  allowed
  run bash -c "echo '{\"tool_name\":\"Read\"}' | python3 '$GUARD'"
  allowed
}
