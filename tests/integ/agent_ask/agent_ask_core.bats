#!/usr/bin/env bats
# agent-ask's `store` ops that its bash readers (judge-eval) and the verbs share: option naming, field drops, parking and the queue mark, run through the binary.
# The logic's own cases are Rust unit tests (src/ask: cli.rs, drop.rs, floor.rs, session.rs, sys.rs); these prove each op is wired and keeps its exit contract. HOME is sandboxed; the setup and helpers are in common.bash beside it.
# shard-seconds: 3 (an estimate, never measured)

load 'common'

# store <op> <word>...: the op over the sandbox store, every word after `--` taken as a word.
store() { local op=$1; shift; "$AGENT_ASK" store "$op" -- "$@"; }

asks() { printf '%s' "$HOME/.agent/asks"; }

@test "core named-options: an exact option alone; whole words; a one-letter option only as a token; a glob read literally" {
  run store named-options 'approve|approve-with-edits|reject' 'approve-with-edits, fix the title'
  assert_success; assert_output 'approve-with-edits'
  run store named-options 'go|stop' 'go, then stop'
  assert_output $'go\nstop'
  run store named-options 'a|b|c' 'a new problem found'
  assert_success; assert_output ''
  run store named-options '*|keep' '*'
  assert_output '*'
}

@test "core unset: drops those keys' lines in place and leaves no temp file; a missing file is an error" {
  f="$(asks)/demo/A1.md"
  mkdir -p "${f%/*}"
  printf '%s\n' 'id: A1' 'status: pending' 'verdict: hold' 'note: keeps verdict: inside a value' > "$f"
  run store unset "$f" verdict status
  assert_success
  assert_equal "$(cat "$f")" "$(printf '%s\n' 'id: A1' 'note: keeps verdict: inside a value')"
  run compgen -G "$f.*"
  assert_failure
  run store unset "$(asks)/demo/nope.md" verdict
  assert_failure
}

@test "core parked: a parked_until still ahead parks; one past, none or no file does not; queue-changed marks the store" {
  f="$(asks)/demo/P1.md"
  mkdir -p "${f%/*}"
  printf '%s\n' 'id: P1' "parked_until: $(date -u -d '+1 hour' +%Y-%m-%dT%H:%M:%SZ)" > "$f"
  run store parked "$f"
  assert_success
  printf '%s\n' 'id: P1' "parked_until: $(date -u -d '-1 minute' +%Y-%m-%dT%H:%M:%SZ)" > "$f"
  run store parked "$f"
  assert_failure
  printf '%s\n' 'id: P1' > "$f"
  run store parked "$f"
  assert_failure
  run store parked "$(asks)/demo/nope.md"
  assert_failure
  run store queue-changed
  assert_success
  [ -f "$(asks)/.changed" ]
}
