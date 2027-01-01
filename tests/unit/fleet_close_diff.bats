#!/usr/bin/env bats
# fleet-close-diff: the sessions whose close verdict moves between two versions of the close flow,
# read over one state document. Each version here is a directory with its thresholds and a stand-in
# verdict program, and a stub cargo "builds" it: the bats images have no toolchain.
bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  DIFF="$REPO_ROOT/.local/bin/fleet-close-diff"
  unset FLEET_IDLE_CLOSE_MIN FLEET_CHAT_CLOSE_H
  # HEAD's fleet-sessions reads its thresholds from the settings registry
  export SETTINGS_REGISTRY="$REPO_ROOT/tests/fixtures/settings/settings.json" SETTINGS_OVERRIDES="$BATS_TEST_TMPDIR/overrides"
  export FLEET_STATE_FILE="$BATS_TEST_TMPDIR/state.json" XDG_CACHE_HOME="$BATS_TEST_TMPDIR/cache"
  jq -n '{sessions: [
    {session_id: "s1", target: "lab/a:1", bucket: "DONE", idle_min: 5, age_min: 500},
    {session_id: "s2", target: "lab/b:1", bucket: "DONE", idle_min: 90, age_min: 500}]}' >"$FLEET_STATE_FILE"
  KEEP='.close = (if .idle_min < $idle then {verdict: "keep", why: "quiet"} else {verdict: "now", why: "done"} end)'
  export CARGO="$BATS_TEST_TMPDIR/cargo"
  # A tree with a `verdict` program builds to it; a real tree (a git revision) to $REAL_BIN.
  cat >"$CARGO" <<'EOF'
#!/usr/bin/env bash
while [ $# -gt 0 ]; do
  case "$1" in --manifest-path) m="$2" ;; --target-dir) t="$2" ;; esac
  shift
done
tree="${m%/.local/src/fleet/Cargo.toml}" bin="${REAL_BIN:-}"
[ -x "$tree/verdict" ] && bin="$tree/verdict"
# TICK_ON: a fleet pass rewrites the live document while that tree builds
if [ "$tree" = "${TICK_ON:-}" ]; then
  jq -c '.sessions[].idle_min = 1' "$FLEET_STATE_FILE" >"$FLEET_STATE_FILE.new" && mv "$FLEET_STATE_FILE.new" "$FLEET_STATE_FILE"
fi
[ -n "$bin" ] && mkdir -p "$t/debug" && cp -L "$bin" "$t/debug/fleet-sessions"
EOF
  chmod +x "$CARGO"
}

# version <dir> <jq body> [idle close default] [chat close default]: a checkout whose verdict program is
# the body, over $idle, $chat and $self, with thresholds of its own that the environment overrides.
version() {
  mkdir -p "$1/.local/src/fleet/src/sessions"
  : >"$1/.local/src/fleet/src/sessions/defaults.conf"
  printf '%s\n' "$2" >"$1/verdict.jq"
  cat >"$1/verdict" <<EOF
#!/usr/bin/env bash
# close --judge [SID]
[ "\$1 \$2" = 'close --judge' ] || exit 64
exec jq -c --argjson idle "\${FLEET_IDLE_CLOSE_MIN:-${3:-60}}" --argjson chat "\${FLEET_CHAT_CLOSE_H:-${4:-24}}" \\
  --arg self "\${3:-}" -f '$1/verdict.jq'
EOF
  chmod +x "$1/verdict"
}

@test "fleet-close-diff: the same flow moves nothing; a changed one names each session it moves" {
  local self='.close = (if .session_id != $self and .idle_min < $idle then {verdict: "keep", why: "quiet"} else {verdict: "now", why: "done"} end)'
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
  # The revision copies and their builds are gone once the run ends.
  [ -z "$(ls "$XDG_CACHE_HOME/fleet-close-diff")" ]
}

@test "fleet-close-diff: a version it cannot read or build is an error, not \"no change\"" {
  version "$BATS_TEST_TMPDIR/a" "$KEEP"
  # A version whose bash passed the thresholds to its binary cannot judge alone.
  version "$BATS_TEST_TMPDIR/d" "$KEEP"
  rm "$BATS_TEST_TMPDIR/d/.local/src/fleet/src/sessions/defaults.conf"
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/d"
  assert_failure 2
  [[ "$stderr" == *"older than P268"* ]]
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" no-such-rev
  assert_failure 2
  [[ "$stderr" == *"cannot read fleet-sessions at no-such-rev"* ]]
  version "$BATS_TEST_TMPDIR/e" "$KEEP"
  rm "$BATS_TEST_TMPDIR/e/verdict"
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/e"
  assert_failure 2
  [[ "$stderr" == *"cannot build"* ]]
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

@test "fleet-close-diff: both versions read one copy of the state document, however long the second build takes" {
  version "$BATS_TEST_TMPDIR/a" "$KEEP"
  version "$BATS_TEST_TMPDIR/b" "$KEEP"
  TICK_ON="$BATS_TEST_TMPDIR/b" run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_success
  # the document did change under the run
  [ "$(jq '.sessions[1].idle_min' "$FLEET_STATE_FILE")" = 1 ]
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

@test "fleet-close-diff: a git revision builds that revision's own tree and runs its real verdict" {
  # Against a stub that closes everything as s2 reads, HEAD's real flow shows: s1, quiet 5m, waits out the
  # timer, and s2, quiet 90m, already closes.
  version "$BATS_TEST_TMPDIR/all" '.close = {verdict: "now", why: "quiet 90m, nothing to land"}'
  # HEAD of a repo holding just what HEAD's binary reads beside itself: CI's checkout is a partial clone with
  # no network in the test container, so `git archive` of this repo cannot fetch the blobs it skipped.
  # A binary knows its checkout by .local/lib (fleet-base checkout.rs), which git keeps only with a file in it.
  local rev="$BATS_TEST_TMPDIR/rev" f=src/fleet/src/sessions/defaults.conf
  install -D "$REPO_ROOT/.local/$f" "$rev/.local/$f"
  mkdir "$rev/.local/lib"
  : > "$rev/.local/lib/any"
  git init -q "$rev"
  git -C "$rev" add -A
  git -C "$rev" -c user.name=t -c user.email=t@example.invalid commit -qm flow
  GIT_DIR="$rev/.git" REAL_BIN="$REPO_ROOT/.local/bin/fleet-sessions" run --separate-stderr "$DIFF" HEAD "$BATS_TEST_TMPDIR/all"
  assert_failure 1
  assert_output $'lab/a:1\tDONE\tafter -> now\tquiet 5m of 60m -> quiet 90m, nothing to land'
  refute_output --partial 'lab/b:1'
}

@test "fleet-close-diff: each version reads its own chat threshold" {
  local chat='.close = (if .idle_min < $chat * 60 then {verdict: "keep", why: "quiet"} else {verdict: "now", why: "done"} end)'
  version "$BATS_TEST_TMPDIR/a" "$KEEP"
  version "$BATS_TEST_TMPDIR/b" "$chat" 60 1
  # s1 (quiet 5m) keeps in both; s2 (quiet 90m) is past b's one hour.
  run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_success
  # The environment's value overrides it: at 2h, s2 keeps under b.
  FLEET_CHAT_CLOSE_H=2 run --separate-stderr "$DIFF" "$BATS_TEST_TMPDIR/a" "$BATS_TEST_TMPDIR/b"
  assert_failure 1
  assert_output $'lab/b:1\tDONE\tnow -> keep\tdone -> quiet'
}
