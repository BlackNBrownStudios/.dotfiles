#!/usr/bin/env bats
# fleet-close-diff: the sessions whose close verdict moves between two versions of CLOSE_JQ, read
# over one state document. Each version here is a directory holding a stub fleet-sessions.
bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  DIFF="$REPO_ROOT/.local/bin/fleet-close-diff"
  unset FLEET_IDLE_CLOSE_MIN FLEET_CHAT_CLOSE_H
  # HEAD's fleet-sessions takes its FLEET_IDLE_CLOSE_MIN default from the session.FLEET_IDLE_CLOSE_MIN setting
  export SETTINGS_REGISTRY="$REPO_ROOT/tests/fixtures/settings/settings.json" SETTINGS_OVERRIDES="$BATS_TEST_TMPDIR/overrides"
  export FLEET_STATE_FILE="$BATS_TEST_TMPDIR/state.json"
  jq -n '{sessions: [
    {session_id: "s1", target: "lab/a:1", bucket: "DONE", idle_min: 5, age_min: 500},
    {session_id: "s2", target: "lab/b:1", bucket: "DONE", idle_min: 90, age_min: 500}]}' >"$FLEET_STATE_FILE"
  KEEP='.close = (if .idle_min < $ARGS.named.idle_close then {verdict: "keep", why: "quiet"} else {verdict: "now", why: "done"} end)'
}

# version <dir> <jq body> [idle close default]: a checkout whose fleet-sessions defines CLOSE_JQ as
# the body and its threshold, beside other single-quoted lines the reader must not take.
version() {
  mkdir -p "$1/.local/bin"
  printf '%s\n' '#!/usr/bin/env bash' ": \"\${FLEET_IDLE_CLOSE_MIN:=${3:-60}}\"" \
    "X='not it'" "CLOSE_JQ='" "$2'" "Y='nor this'" >"$1/.local/bin/fleet-sessions"
}

@test "fleet-close-diff: the same flow moves nothing; a changed one names each session it moves" {
  local self='.close = (if .session_id != ($ARGS.named.self // "") and .idle_min < $ARGS.named.idle_close then {verdict: "keep", why: "quiet"} else {verdict: "now", why: "done"} end)'
  version "$BATS_TEST_TMPDIR/a" "$KEEP"
  version "$BATS_TEST_TMPDIR/b" "$KEEP"
  version "$BATS_TEST_TMPDIR/c" "$self"
  run "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_success
  # Read as other sessions see them, the two flows agree; read as each session asking about itself,
  # only s1 (quiet 5m) moves.
  run "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/c"
  assert_success
  run --separate-stderr "$DIFF" --self "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/c"
  assert_failure 1
  assert_output $'lab/a:1\tDONE\tkeep -> now\tquiet -> done'
  # A version with no CLOSE_JQ, or a revision git cannot read, is a read error, not "no change".
  mkdir -p "$BATS_TEST_TMPDIR/d/.local/bin"; echo 'X=1' >"$BATS_TEST_TMPDIR/d/.local/bin/fleet-sessions"
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/d"
  assert_failure 2
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" no-such-rev
  assert_failure 2
  [[ "$stderr" == *"cannot read fleet-sessions at no-such-rev"* ]]
}

@test "fleet-close-diff: a version split into its tool folder is read at the folder's entry, the single file beside it at .local/bin" {
  version "$BATS_TEST_TMPDIR/a" "$KEEP" 60
  version "$BATS_TEST_TMPDIR/b" "$KEEP" 3
  # b is the split layout: the entry holds the flow and .local/bin/fleet-sessions links to it.
  mkdir -p "$BATS_TEST_TMPDIR/b/.local/src/fleet-sessions"
  mv "$BATS_TEST_TMPDIR/b/.local/bin/fleet-sessions" "$BATS_TEST_TMPDIR/b/.local/src/fleet-sessions/fleet-sessions"
  ln -s ../src/fleet-sessions/fleet-sessions "$BATS_TEST_TMPDIR/b/.local/bin/fleet-sessions"
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_failure 1
  assert_output $'lab/a:1\tDONE\tkeep -> now\tquiet -> done'
}

@test "fleet-close-diff: each version is read with its own threshold default" {
  version "$BATS_TEST_TMPDIR/a" "$KEEP" 60
  version "$BATS_TEST_TMPDIR/b" "$KEEP" 3
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_failure 1
  assert_output $'lab/a:1\tDONE\tkeep -> now\tquiet -> done'
  # The environment's value overrides both.
  FLEET_IDLE_CLOSE_MIN=60 run "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_success
}

@test "fleet-close-diff: a version whose default is the session.FLEET_IDLE_CLOSE_MIN setting is read with the setting in force" {
  version "$BATS_TEST_TMPDIR/a" "$KEEP" '$(agent-core settings get session.FLEET_IDLE_CLOSE_MIN)'
  version "$BATS_TEST_TMPDIR/b" "$KEEP" 3
  # the registry's 60 against b's 3: s2 (quiet 90m) is closed by both, s1 (5m) by b only
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_failure 1
  assert_output $'lab/a:1\tDONE\tkeep -> now\tquiet -> done'
  # a standing override moves a's default to b's
  printf 'session.FLEET_IDLE_CLOSE_MIN|3|0||t\n' >"$SETTINGS_OVERRIDES"
  run "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_success
  # a revision from before settings.sh was deleted spells the getter settings_get, read the same way
  version "$BATS_TEST_TMPDIR/old" "$KEEP" '$(settings_get session.FLEET_IDLE_CLOSE_MIN)'
  run "$DIFF" "$BATS_TEST_TMPDIR/old" "$BATS_TEST_TMPDIR/b"
  assert_success
  rm "$SETTINGS_OVERRIDES"
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/old" "$BATS_TEST_TMPDIR/b"
  assert_failure 1
  assert_output $'lab/a:1\tDONE\tkeep -> now\tquiet -> done'
}

@test "fleet-close-diff: rows with no session id are keyed by target" {
  jq -n '{sessions: [
    {session_id: null, target: "lab/a:1", bucket: "DONE", idle_min: 5, age_min: 500},
    {session_id: null, target: "lab/b:1", bucket: "DONE", idle_min: 90, age_min: 500}]}' >"$FLEET_STATE_FILE"
  version "$BATS_TEST_TMPDIR/a" "$KEEP" 60
  version "$BATS_TEST_TMPDIR/b" "$KEEP" 3
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_failure 1
  assert_output $'lab/a:1\tDONE\tkeep -> now\tquiet -> done'
}

@test "fleet-close-diff: a git revision runs that revision's real CLOSE_JQ" {
  # Against a stub that closes everything as s2 reads, HEAD's real flow shows: s1, quiet 5m, waits out the
  # timer, and s2, quiet 90m, already closes. A reader that took the wrong text fails.
  version "$BATS_TEST_TMPDIR/all" '.close = {verdict: "now", why: "quiet 90m, nothing to land"}'
  run --separate-stderr "$DIFF" HEAD "$BATS_TEST_TMPDIR/all"
  assert_failure 1
  assert_output $'lab/a:1\tDONE\tafter -> now\tquiet 5m of 60m -> quiet 90m, nothing to land'
  refute_output --partial 'lab/b:1'
}

@test "fleet-close-diff: a version that sets FLEET_CHAT_CLOSE_H reads its own chat threshold" {
  unset FLEET_CHAT_CLOSE_H
  local chat='.close = (if .idle_min < $chat_close_h * 60 then {verdict: "keep", why: "quiet"} else {verdict: "now", why: "done"} end)'
  version "$BATS_TEST_TMPDIR/a" "$KEEP"
  version "$BATS_TEST_TMPDIR/b" "$chat"
  printf '%s\n' ': "${FLEET_CHAT_CLOSE_H:=1}"' >>"$BATS_TEST_TMPDIR/b/.local/bin/fleet-sessions"
  # s1 (quiet 5m) keeps in both; s2 (quiet 90m) is past b's one hour.
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_success
  # The environment's value overrides it: at 2h, s2 keeps under b.
  FLEET_CHAT_CLOSE_H=2 run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_failure 1
  assert_output $'lab/b:1\tDONE\tnow -> keep\tdone -> quiet'
  # Negative control: a version that reads the threshold with no default is a read error, not a guess.
  version "$BATS_TEST_TMPDIR/c" "$chat"
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/c"
  assert_failure 2
  [[ "$stderr" == *chat_close_h* ]]
}

@test "fleet-close-diff: a version that reads keep_hand_open gets the setting in force, and a registry without its row leaves the program's own default (ar-8242)" {
  local prog='.close = (if ($ARGS.named.keep_hand_open // "false") == "false" then {verdict: "now", why: "released"} else {verdict: "keep", why: "held"} end)'
  version "$BATS_TEST_TMPDIR/a" "$KEEP"
  version "$BATS_TEST_TMPDIR/b" "$prog"
  # The env wins: false releases both sessions in b, true keeps them, and a already differs from b only there.
  FLEET_KEEP_HAND_OPEN=false run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/b" "$BATS_TEST_TMPDIR/b"
  assert_success
  FLEET_KEEP_HAND_OPEN=false run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_failure 1
  assert_output --partial "keep -> now"
  # A registry with no such row (the missing key makes `settings get` exit 1) is no read error: b reads its own default, false.
  echo '{"settings": [], "pending": [], "confs": {}}' >"$BATS_TEST_TMPDIR/empty.json"
  SETTINGS_REGISTRY="$BATS_TEST_TMPDIR/empty.json" run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/b" "$BATS_TEST_TMPDIR/b"
  assert_success
}
