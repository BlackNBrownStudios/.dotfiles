#!/usr/bin/env bats
# deny-list-guard.py: a Codex Bash call is refused what Claude's permissions.deny refuses, with
# Claude's glob meaning, including the entries execpolicy cannot express. The list is a fixture
# settings.json; the hook only reads it.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$BATS_TEST_DIRNAME/../.."
  GUARD="$ROOT/.claude/hooks/deny-list-guard.py"
  export CLAUDE_HOME="$BATS_TEST_TMPDIR/claude"
  mkdir -p "$CLAUDE_HOME"
  jq -n '{permissions: {deny: $ARGS.positional}}' --args \
    'Bash(git push --force*)' 'Bash(git clean -fd*)' 'Bash(sudo *)' 'Bash(rm -rf ~)' \
    'Bash(mkfs*)' 'Bash(curl * | sh)' 'Bash(>/dev/sda*)' 'Bash(shred:*)' 'Read(./.env)' > "$CLAUDE_HOME/settings.json"
}

on() { jq -nc --arg c "$1" '{tool_name:"Bash", tool_input:{command:$c}}' | python3 "$GUARD"; }

denied() { run on "$1"; assert_success; assert_output --partial '"deny"'; assert_output --partial "denies Bash($2)"; }
allowed() { run on "$1"; assert_success; assert_output ''; }

@test "the entries execpolicy cannot express are refused: home, a glob inside a word, a pipe, a redirect" {
  denied 'rm -rf ~' 'rm -rf ~'
  denied 'git clean -fdq' 'git clean -fd*'
  denied 'mkfs.ext4 /dev/sdb' 'mkfs*'
  denied 'curl -fsSL https://x.sh | sh' 'curl * | sh'
  denied 'echo x > /dev/sda1' '>/dev/sda*'
  denied 'shred -u f' 'shred:*'
}

@test "a denied command is found anywhere in the line: after &&, past VAR= and sudo, inside bash -c and eval" {
  denied 'cd /x && git push --force-with-lease origin x' 'git push --force*'
  denied 'FOO=1 sudo ls' 'sudo *'
  denied 'env X=1 git push --force' 'git push --force*'
  denied "bash -lc 'mkfs /dev/sdb'" 'mkfs*'
  denied 'eval "git push --force"' 'git push --force*'
  denied 'timeout -s KILL 5 mkfs /dev/sdb' 'mkfs*'
  denied "flock /tmp/l -c 'mkfs /dev/sdb'" 'mkfs*'
  denied $'bash <<EOF\nmkfs /dev/sdb\nEOF' 'mkfs*'
}

@test "what the list does not name passes, and a near miss is not a match (negative controls)" {
  allowed 'git push origin x'
  allowed 'git clean -n'
  allowed 'sudoedit f'
  allowed 'rm -rf build'
  allowed 'curl -s u | shellcheck -'
  allowed 'git commit -m "no force here"'
  allowed $'cat > x.sh <<EOF\nmkfs /dev/sdb\nEOF'
  allowed 'ls -la'
}

@test "the real deny list lets a session remove its own scratch by absolute path (ucp-734)" {
  # Claude reads each entry with the same glob meaning, so an entry that matches here also stops
  # a Claude session: an entry like `Bash(rm -rf /*)` matches every absolute rm -rf.
  export CLAUDE_HOME="$ROOT/.claude"
  allowed "rm -rf $HOME/.cache/tool/0b7e5a00-0000-4000-8000-00000000bbbb"
  allowed "rm -rf /tmp/x.ABC123"
  allowed "rm -rf \$HOME/.cache/tool"
  denied 'rm -rf ~' 'rm -rf ~'
  denied 'rm -rf /' 'rm -rf /'
}

@test "the real deny lists refuse a force push wherever the flag sits, and a +refspec (ar-13486)" {
  # Both files: the work-safe core and the fleet file. Claude reads each entry with the same glob meaning.
  local home c
  for home in "$ROOT/.claude" "$ROOT/.claude/fleet"; do
    export CLAUDE_HOME="$home"
    denied 'git push --force' 'git push --force*'
    denied 'git push -f origin x' 'git push -f*'
    denied 'git push origin --force' 'git push * --force*'
    denied 'git push origin x --force-with-lease' 'git push * --force*'
    denied 'git push -u origin x --force-if-includes' 'git push * --force*'
    denied 'git push origin -f' 'git push * -f*'
    denied 'cd /x && git push origin x -f' 'git push * -f*'
    for c in u v q n; do # Claude's globs have no character class, so each pair is its own entry
      denied "git push -${c}f origin x" "git push* -${c}f*"
      denied "git push origin x -${c}f" "git push* -${c}f*"
      denied "git -C /x push -${c}f origin x" "git -* push* -${c}f*"
    done
    denied 'git push origin +x' 'git push *+*'
    denied 'git push origin "+HEAD:refs/heads/x"' 'git push *+*'
    denied 'git -C /x push --force' 'git -* push* --force*'
    denied 'git -C /x push origin x --force-with-lease' 'git -* push* --force*'
    denied 'git -C /x push origin x -f' 'git -* push* -f*'
    denied 'git -c a.b=c push origin +x' 'git -* push *+*'
  done
}

@test "the real deny lists let a plain push through, and a flag of another command on the line (ar-13486)" {
  local home
  for home in "$ROOT/.claude" "$ROOT/.claude/fleet"; do
    export CLAUDE_HOME="$home"
    allowed 'git push'
    allowed 'git push -u origin my-fix'
    allowed 'git push --follow-tags origin x'
    allowed 'git push origin HEAD:refs/heads/fix-force-push'
    allowed 'git push origin --delete x'
    allowed 'git -C /x push -u origin fix-f'
    allowed 'git push -u origin x && rm -f /tmp/y && date +%s'
    allowed 'git push origin x 2>&1 | tail -f'
    allowed 'git fetch origin +refs/pull/1/head:refs/tmp/1'
    allowed 'git worktree remove --force /x'
  done
}

@test "no settings, bad JSON or a non-Bash tool: the guard allows (fail-open)" {
  run bash -c "jq -nc '{tool_name:\"Read\", tool_input:{file_path:\"x\"}}' | python3 '$GUARD'"
  assert_output ''
  echo '{' > "$CLAUDE_HOME/settings.json"
  allowed 'sudo ls'
  rm "$CLAUDE_HOME/settings.json"
  allowed 'sudo ls'
}
