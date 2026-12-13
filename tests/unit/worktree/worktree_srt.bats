#!/usr/bin/env bats
# worktree.sh and srt placeholders: the empty files srt (sandbox-runtime) makes as bwrap mount
# points and leaves behind when it dies uncleanly are not work, and reap and recycle remove them.
# One of the tests/unit/worktree/*.bats files; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 8 (estimated: eight small cases; tests/shard.sh reads it until main's table lists this file)

load 'common'

MASKS=$'.gitconfig\n.bashrc\n.bash_profile\n.profile\n.ripgreprc\n.mcp.json\n.vscode\n.idea\n.claude/commands\n.claude/agents'

# The shape one dead replay viewer left in eight razer-laptop trees (ar-9559), plus the
# .claude/ directory srt makes on the way to its two deeper masks.
leave_placeholders() {
  local f
  for f in .bash_profile .profile .ripgreprc .mcp.json .idea .vscode .claude/commands .claude/agents; do
    mkdir -p "$1/$(dirname "$f")"
    : >"$1/$f"
  done
}

@test "srt placeholders alone do not make a worktree dirty, so it is reapable" {
  make_repo
  WT="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet "$WT" -b agent-1 origin/main
  leave_placeholders "$WT"
  WT_SRT_MASKS=$MASKS
  run wt_dirty_count "$WT"
  assert_output 0
  run wt_reap_reason "$WT"
  assert_success
}

@test "with no mask list the same files count as work (fails closed)" {
  make_repo
  WT="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet "$WT" -b agent-1 origin/main
  leave_placeholders "$WT"
  run wt_dirty_count "$WT"
  assert_output 7 # six files plus the untracked .claude/ directory
}

@test "a mask name holding content, a symlink, or a stray file beside the placeholders is work" {
  make_repo
  WT="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet "$WT" -b agent-1 origin/main
  leave_placeholders "$WT"
  printf 'export X=1\n' >"$WT/.profile"
  rm "$WT/.mcp.json"
  ln -s /dev/null "$WT/.mcp.json"
  : >"$WT/.claude/notes.md"
  WT_SRT_MASKS=$MASKS
  run wt_dirty_count "$WT"
  assert_output 3
}

@test "reap removes a tree that holds only srt placeholders" {
  make_repo
  WT="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet "$WT" -b agent-1 origin/main
  leave_placeholders "$WT"
  export WT_SRT_MASKS=$MASKS
  run cmd_reap "$WT"
  assert_success
  assert_output --partial 'reaped repo-agent-1'
  [ ! -e "$WT" ]
}

@test "reap keeps a tree whose mask-named file has content, and the file with it" {
  make_repo
  WT="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet "$WT" -b agent-1 origin/main
  leave_placeholders "$WT"
  printf 'export X=1\n' >"$WT/.profile"
  export WT_SRT_MASKS=$MASKS
  run cmd_reap "$WT"
  assert_failure
  assert_output --partial 'dirty (1 uncommitted)'
  [ -s "$WT/.profile" ]
}

@test "a recycle removes srt placeholders, so the next session starts on a clean status" {
  make_repo
  WT="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet "$WT" -b agent-1 origin/main
  leave_placeholders "$WT"
  WT_SRT_MASKS=$MASKS
  run wt_recycle "$WT" 1 origin/main
  assert_success
  run git -C "$WT" status --porcelain --untracked-files=all
  assert_output ''
}

# A stub srt install in $SANDBOX/bin, which leads PATH: the bin link resolves into the
# package's dist/, as npm lays it out.
stub_srt() {
  local pkg="$SANDBOX/srt-pkg" # never $SANDBOX/lib, a link into the repo
  mkdir -p "$pkg/dist/sandbox" "$SANDBOX/bin"
  : >"$pkg/dist/cli.js"
  chmod +x "$pkg/dist/cli.js"
  ln -sf "$pkg/dist/cli.js" "$SANDBOX/bin/srt"
  printf '%s\n' "$1" >"$pkg/dist/sandbox/sandbox-utils.js"
}

@test "the mask list is read from srt's own package" {
  command -v node >/dev/null 2>&1 || skip "node not installed"
  stub_srt 'export const DANGEROUS_FILES = [".profile", ".mcp.json"];
export function getDangerousDirectories() { return [".idea", ".claude/commands"]; }'
  unset WT_SRT_MASKS
  wt_srt_masks
  [ "$WT_SRT_MASKS" = $'.profile\n.mcp.json\n.idea\n.claude/commands' ]
}

@test "an srt package that cannot be read leaves the list empty" {
  command -v node >/dev/null 2>&1 || skip "node not installed"
  stub_srt 'this is not javascript'
  unset WT_SRT_MASKS
  wt_srt_masks
  [ -z "$WT_SRT_MASKS" ]
}
