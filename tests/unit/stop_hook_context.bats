#!/usr/bin/env bats
# .local/lib/stop-hook-context.sh is where every stop-post.d hook gets PROJECT_DIR, PROJECT_NAME and
# SID. The hooks' own suites cover their use of it; this covers the helper's three inputs.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  LIB="$REPO_ROOT/.local/lib/stop-hook-context.sh"
  unset CLAUDE_PROJECT_DIR
}

# ctx <lib> <payload> <dir> -> "SID|PROJECT_DIR|PROJECT_NAME" in a fresh shell
ctx() {
  bash -c '. "$1"; hook_context "$2"; hook_project_name; printf "%s|%s|%s" "$SID" "$PROJECT_DIR" "$PROJECT_NAME"' _ "$1" "$2" 2>&1
}

@test "the payload's session_id is SID, and a payload without one leaves it empty" {
  export CLAUDE_PROJECT_DIR="$SANDBOX/alpha"
  run ctx "$LIB" '{"session_id":"abc-123","stop_hook_active":false}'
  assert_output "abc-123|$SANDBOX/alpha|alpha"
  run ctx "$LIB" '{"transcript_path":"/x"}'
  assert_output "|$SANDBOX/alpha|alpha"
  run ctx "$LIB" 'not json'
  assert_output "|$SANDBOX/alpha|alpha"
  run ctx "$LIB" ''
  assert_output "|$SANDBOX/alpha|alpha"
}

@test "the payload's transcript_path is TRANSCRIPT, empty when there is none" {
  run bash -c '. "$1"; hook_context "$2"; printf "%s" "$TRANSCRIPT"' _ "$LIB" '{"session_id":"s","transcript_path":"/t/x.jsonl"}'
  assert_output "/t/x.jsonl"
  run bash -c '. "$1"; hook_context "$2"; printf "%s" "$TRANSCRIPT"' _ "$LIB" '{"session_id":"s"}'
  assert_output ""
  run bash -c '. "$1"; hook_context ""; printf "%s" "$TRANSCRIPT"' _ "$LIB"
  assert_output ""
}

# payload <lib> <stdin> -> "rc|PAYLOAD" from hook_payload run with stdin as given
payload() {
  printf '%s' "$2" | bash -c '. "$1"; hook_payload; rc=$?; printf "%s|%s" "$rc" "$PAYLOAD"' _ "$1"
}

@test "hook_payload reads the payload and returns 0, so the hook goes on" {
  run payload "$LIB" '{"session_id":"s","stop_hook_active":false}'
  assert_output '0|{"session_id":"s","stop_hook_active":false}'
  run payload "$LIB" '{"session_id":"s"}'
  assert_output '0|{"session_id":"s"}'
}

@test "hook_payload returns 1 for no payload, one jq cannot read, or a Stop a hook already drove" {
  run payload "$LIB" ''
  assert_output '1|'
  run payload "$LIB" 'not json'
  assert_output '1|not json'
  run payload "$LIB" '{"session_id":"s","stop_hook_active":true}'
  assert_output '1|{"session_id":"s","stop_hook_active":true}'
}

@test "PROJECT_DIR is CLAUDE_PROJECT_DIR when set, else the cwd" {
  export CLAUDE_PROJECT_DIR="$SANDBOX/alpha"
  run ctx "$LIB" '{}'
  assert_output "|$SANDBOX/alpha|alpha"
  unset CLAUDE_PROJECT_DIR
  mkdir -p "$SANDBOX/beta"
  cd "$SANDBOX/beta"
  run ctx "$LIB" '{}'
  assert_output "|$SANDBOX/beta|beta"
}

# no_core -- PATH with no agent-core on it, as on a host that has none: the sandbox's launcher gone
# and every other directory holding one dropped.
no_core() {
  rm -f "$SANDBOX/bin/agent-core"
  local d keep=""
  IFS=: read -ra dirs <<<"$PATH"
  for d in "${dirs[@]}"; do [ -x "$d/agent-core" ] || keep="${keep:+$keep:}$d"; done
  export PATH="$keep"
}

@test "with agent-core on PATH the name is its project for-path answer" {
  printf '#!/bin/sh\n[ "$1 $2" = "project for-path" ] && echo "mapped:$3"\n' > "$SANDBOX/bin/agent-core"
  chmod +x "$SANDBOX/bin/agent-core"
  export CLAUDE_PROJECT_DIR="$SANDBOX/alpha"
  run ctx "$LIB" '{}'
  assert_output "|$SANDBOX/alpha|mapped:$SANDBOX/alpha"
}

@test "with no agent-core on PATH a dotted directory falls back to its basename, dot stripped" {
  no_core
  export CLAUDE_PROJECT_DIR="$SANDBOX/.dotted"
  run ctx "$LIB" '{}'
  assert_output "|$SANDBOX/.dotted|dotted"
}

@test "negative control: without the basename fallback the dotted-directory case fails" {
  local bad="$SANDBOX/no-fallback.sh"
  sed -e 's/^    PROJECT_NAME=$(basename.*/    PROJECT_NAME=/' -e '/PROJECT_NAME#\./d' "$LIB" > "$bad"
  # The copy sources its sibling agent-store.sh, as the lib does.
  ln -s "$REPO_ROOT/.local/lib/agent-store.sh" "$SANDBOX/agent-store.sh"
  bash -n "$bad"
  no_core
  export CLAUDE_PROJECT_DIR="$SANDBOX/.dotted"
  run ctx "$bad" '{}'
  assert_output "|$SANDBOX/.dotted|"
}
