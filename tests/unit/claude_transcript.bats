#!/usr/bin/env bats
# claude-transcript.sh: the one locate of a Claude session's transcript under every account's ~/.claude* dir,
# and fleet-dispatch's last_mode and resume_mode reading it. A conversation run on a second account reopened in
# the default mode, because last_mode globbed only ~/.claude/projects (ar-7352).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  . "$REPO_ROOT/.local/lib/claude-transcript.sh"
  . "$REPO_ROOT/.local/src/fleet-dispatch/lib/launch.sh"
  export HOME="$BATS_TEST_TMPDIR/home"
  mkdir -p "$HOME"
  ID=0b1c2d3e-sess
}

# transcript <account dir> <mode>: a transcript under that account whose last permission mode is <mode>.
transcript() {
  mkdir -p "$HOME/$1/projects/p"
  printf '{"type":"user","permissionMode":"default"}\n{"type":"permission-mode","permissionMode":"%s"}\n' "$2" > "$HOME/$1/projects/p/$ID.jsonl"
}

@test "last_mode: a transcript under a second account's dir gives its last mode, and resume_mode reopens in it" {
  transcript .claude-acct2 plan
  run last_mode "$ID"
  assert_output plan
  run resume_mode "$ID" ''
  assert_output plan
}

@test "last_mode: a transcript under the default ~/.claude still gives its last mode" {
  transcript .claude acceptEdits
  run last_mode "$ID"
  assert_output acceptEdits
  run session_transcript "$ID"
  assert_output "$HOME/.claude/projects/p/$ID.jsonl"
}

@test "resume_mode: with no transcript on any account, a plan item reopens in plan and any other in bypassPermissions (negative control)" {
  transcript .claude-acct2 plan
  run last_mode other-id
  assert_output ''
  run resume_mode other-id plan
  assert_output plan
  run resume_mode other-id ''
  assert_output bypassPermissions
}
