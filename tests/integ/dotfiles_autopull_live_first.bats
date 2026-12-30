#!/usr/bin/env bats
# dotfiles-autopull, continued from dotfiles_autopull.bats: the after round builds the tools that run now (hub, agent-web)
# first, and a move of main goes back to them before the rest of the round (ar-12390).

bats_require_minimum_version 1.5.0

load 'dotfiles_autopull'

# tail_blocks <bin>: a cargo build of <bin> says it started on $SANDBOX/after.started, then waits for $SANDBOX/after.go,
# or with $SANDBOX/after.sleep runs until it is stopped.
tail_blocks() {
  mkfifo "$SANDBOX/after.started" "$SANDBOX/after.go"
  sed -i "2i case \" \$* \" in *' --bin $1 '*) [ ! -p \"$SANDBOX/after.started\" ] || { echo >\"$SANDBOX/after.started\"; [ ! -e \"$SANDBOX/after.sleep\" ] || exec sleep 120; read -r _ <\"$SANDBOX/after.go\"; } ;; esac" "$SANDBOX/bin/cargo"
}

# round_through_merge: an after round whose build of aaa-tail waits while main moves to v2 and is pulled; its exit is the round's.
round_through_merge() {
  tail_blocks aaa-tail
  "$PULL" --after-round >"$SANDBOX/after.out" 2>&1 &
  local round=$!
  read -r _ <"$SANDBOX/after.started"
  rm "$SANDBOX/after.started"
  merge pub v2
  git -C "$PUB" pull -q --ff-only
  echo >"$SANDBOX/after.go"
  wait "$round"
}

@test "an after round builds a tool that runs now first, and a merge pulled after it built starts the round over (ar-12390)" {
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  rust_tool aaa-tail aaa-tail 500
  rust_tool bbb-tail bbb-tail 500
  rust_tool hub-tui hub 500
  echo hub >"$SANDBOX/running"
  touch "$SANDBOX/cargo.builds"
  run round_through_merge
  # 77, as a round that gave way: after_build goes round again, as the stamp it wrote asks.
  assert_equal "$status" 77
  run cat "$SANDBOX/after.out"
  assert_line --regexp "^~: main moved to [0-9a-f]{8} after this round built hub, so the round starts over with them and bbb-tail waits$"
  assert [ -s "$XDG_CACHE_HOME/dotfiles-autopull/after-asked" ]
  run grep -oE -- '--bin [a-z-]+' "$NOTES_FIXTURE/calls.log"
  assert_output $'--bin hub\n--bin aaa-tail'
  run cat "$PUB/.local/src/target/release/hub"
  assert_output --partial 'built from f=v1 '
  # The next round builds hub at the new head first.
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --after-round
  assert_success
  run grep -oE -- '--bin [a-z-]+' "$NOTES_FIXTURE/calls.log"
  assert_line --index 0 -- '--bin hub'
  run cat "$PUB/.local/src/target/release/hub"
  assert_output --partial 'built from f=v2 '
}

@test "after AFTER_MOVES rounds in a row ended for main's move, the next one builds its tail through a merge (ar-12390)" {
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  rust_tool aaa-tail aaa-tail 500
  rust_tool bbb-tail bbb-tail 500
  rust_tool hub-tui hub 500
  echo hub >"$SANDBOX/running"
  touch "$SANDBOX/cargo.builds"
  local c="$XDG_CACHE_HOME/dotfiles-autopull"
  mkdir -p "$c"
  echo 2 >"$c/after-moves"
  round_through_merge
  run grep -oE -- '--bin [a-z-]+' "$NOTES_FIXTURE/calls.log"
  assert_output $'--bin hub\n--bin aaa-tail\n--bin bbb-tail'
  run cat "$SANDBOX/after.out"
  refute_line --partial 'so the round starts over'
  # A round that reached its last crate clears the count.
  assert [ ! -e "$c/after-moves" ]
}

@test "negative control: with nothing running the round keeps its order and goes on at the new head (ar-12217, ar-12390)" {
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  rust_tool aaa-tail aaa-tail 500
  rust_tool bbb-tail bbb-tail 500
  rust_tool hub-tui hub 500
  touch "$SANDBOX/cargo.builds"
  round_through_merge
  run grep -oE -- '--bin [a-z-]+' "$NOTES_FIXTURE/calls.log"
  assert_output $'--bin aaa-tail\n--bin bbb-tail\n--bin hub'
  run cat "$PUB/.local/src/target/release/hub"
  assert_output --partial 'built from f=v2 '
}

@test "a pass that moves main stops an after build of a tool nothing runs, and one that moves nothing does not (ar-12390)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  rust_tool aaa-tail aaa-tail 500
  touch "$SANDBOX/cargo.builds" "$SANDBOX/after.sleep"
  tail_blocks aaa-tail
  local c="$XDG_CACHE_HOME/dotfiles-autopull"
  mkdir -p "$c"
  flock -o "$c/after.lock" "$PULL" --after-round >"$SANDBOX/after.out" 2>&1 &
  local round=$! rc=0
  read -r _ <"$SANDBOX/after.started"
  rm "$SANDBOX/after.started"
  # Negative control: a pass that finds main current leaves the build running.
  run "$PULL" --now "$PUB"
  assert_success
  kill -0 "$round" || fail 'a pass that moved nothing stopped the after build'
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  wait "$round" || rc=$?
  assert_equal "$rc" 77
  run cat "$SANDBOX/after.out"
  assert_line "~: the build of aaa-tail gave way to main's move, and the next round builds the tools that run now first"
  run grep -cF "~: the after build gave way to main's move" "$c/autopull.log"
  assert_output 1
  # A stop for a move is no staged build's: no staged build will wait on this one for it (after_give_way).
  assert [ ! -e "$(build_dir)/after/target/.local/src/built-key.aaa-tail.stops" ]
}
