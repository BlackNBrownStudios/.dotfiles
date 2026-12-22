#!/usr/bin/env bats
# dotfiles-autopull, continued from dotfiles_autopull.bats: a pre-merge build cut by its budget holds the checkout.

bats_require_minimum_version 1.5.0

load 'dotfiles_autopull'

@test "a pre-merge build the budget cuts short holds the checkout on its old head, and its backstop request resumes it; past HOLD_PASSES a pass moves without it (ar-10550)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  # The first build runs out of the budget mid-build (exit 124, as building's timeout ends it); the next one builds.
  # The backstop's detached pass (DOTFILES_AUTOPULL_BG) builds only once the test opens the gate (its first build waits), so it cannot move
  # the checkout before the hold is checked (CI raced it to v2 while the pass ran its after builds, #6577).
  mkfifo "$SANDBOX/cargo.gate"
  mv "$SANDBOX/bin/cargo" "$SANDBOX/bin/cargo-stub"
  printf '#!/bin/sh\n[ -e "%s/cargo.cut" ] && rm "%s/cargo.cut" && exit 124\n[ -z "$DOTFILES_AUTOPULL_BG" ] || [ ! -p "%s/cargo.gate" ] || { read -r _ <"%s/cargo.gate"; rm -f "%s/cargo.gate"; }\nexec "%s/bin/cargo-stub" "$@"\n' \
    "$SANDBOX" "$SANDBOX" "$SANDBOX" "$SANDBOX" "$SANDBOX" "$SANDBOX" >"$SANDBOX/bin/cargo"
  chmod +x "$SANDBOX/bin/cargo"
  touch "$SANDBOX/cargo.cut"
  merge pub v2
  local c="$XDG_CACHE_HOME/dotfiles-autopull" v1
  v1=$(head_of "$PUB")
  # A full count left from another head is a streak a move ended: it does not stop this hold.
  mkdir -p "$c" && printf '3 1 0123456789abcdef\n' >"$c/held"
  run "$PULL" --now "$PUB"
  assert_line '~: build budget of 900s ran out mid-build, agent-queue not rebuilt'
  assert_line --regexp '^~/\.dotfiles: the build of [0-9a-f]{8} was cut short, so main stays at [0-9a-f]{8} and the next pass resumes it$'
  refute_line --partial 'fast-forwarded main'
  assert_equal "$(cat "$PUB/f")" v1
  run cat "$c/held"
  assert_output --regexp "^1 [0-9]+ $v1\$"
  # The backstop request is the next pass: it builds v2 and moves the checkout with it.
  timeout 60 sh -c 'echo go >"$1"' _ "$SANDBOX/cargo.gate"
  timeout 60 flock -x "$c/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v2
  run cat "$PUB/.local/src/fleet/target/release/agent-queue"
  assert_output --partial 'built from f=v2 '
  # Held HOLD_PASSES passes in a row already, a cut pass moves without the build, and says so.
  merge pub v3
  printf '3 1 %s\n' "$(head_of "$PUB")" >"$c/held"
  DOTFILES_AUTOPULL_BUILD_SECS=0 run "$PULL" --now "$PUB"
  assert_line '~: build budget of 0s spent, agent-queue not rebuilt'
  assert_line '~/.dotfiles: the build was cut short 3 passes in a row, so main moves without it'
  assert_equal "$(cat "$PUB/f")" v3
}

@test "a host that cannot detach the backstop request (no setsid, the Mac) moves past a cut pre-merge build, so no pass runs inside another (ar-10550)" {
  rust_tool fleet agent-queue 500 front
  merge pub v2
  local d="$SANDBOX/no-setsid" dir
  local -a dirs
  # Every command on PATH but setsid, the earlier directory's first.
  mkdir -p "$d"
  IFS=: read -ra dirs <<<"$PATH"
  for dir in "${dirs[@]}"; do ln -s "$dir"/* "$d"/ 2>/dev/null || :; done
  rm -f "$d/setsid"
  PATH=$d DOTFILES_AUTOPULL_BUILD_SECS=0 DOTFILES_AUTOPULL_LOCK_SECS=5 run "$PULL" --now "$PUB"
  assert_line '~: build budget of 0s spent, agent-queue not rebuilt'
  assert_line '~/.dotfiles: the build was cut short and this host cannot detach the next pass, so main moves without it'
  assert_equal "$(cat "$PUB/f")" v2
  assert [ ! -e "$XDG_CACHE_HOME/dotfiles-autopull/held" ]
}

@test "the BEHIND grace covers the lock wait, the pass, one it gave way to and each held pass (ar-10550)" {
  run "$PULL" --flight-secs
  assert_output 6000
}

@test "a tool the installer lists and this home never linked is built and linked, and a failed build links nothing (ar-10550)" {
  # #6321's shape: kblab joined local_rust_tools, no home had a link, so no pass ever built it.
  rust_tool agent-web agent-web 500
  local up="$SANDBOX/pub-up"
  mkdir -p "$up/.local/src/newt" "$up/.local/src/installation_scripts"
  : >"$up/.local/src/newt/Cargo.toml"
  printf 'local_rust_tools() { printf "%%s\\n" agent-web:.local/src/agent-web newt:.local/src/newt; }\n' \
    >"$up/.local/src/installation_scripts/base_functions.sh"
  git -C "$up" add .local && git -C "$up" commit -qm 'newt' && git -C "$up" push -q origin HEAD:main
  git -C "$PUB" pull -q --ff-only
  printf 'newt newt\n' >>"$SANDBOX/bins"
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  assert_called "in $(build_dir)/after/src/.local/src/newt"
  refute_line --partial 'linked newt'
  assert [ ! -e "$HOME/.local/bin/newt" ]
  rm "$SANDBOX/cargo.fail"
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt newt (cargo build --release)'
  assert_line '~: linked newt into ~/.local/bin, a tool the installer builds (local_rust_tools)'
  assert_equal "$(readlink "$HOME/.local/bin/newt")" "$PUB/.local/src/newt/target/release/newt"
  # Linked, it is a tool like any other: a later pass says nothing about linking it.
  run "$PULL" --now "$PUB"
  refute_line --partial 'linked newt'
  # agent-web is the holder's (web_needs): a home without its link builds none.
  rm "$HOME/.local/bin/agent-web"
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --now "$PUB"
  assert_not_called "src/.local/src/agent-web"
  assert [ ! -e "$HOME/.local/bin/agent-web" ]
}

@test "a warm-up step is skipped, not run beside a build, while the build slot is held or the user slice has no room (ar-11029)" {
  printf '#!/bin/sh\necho "$*" >>"$SANDBOX/bench.calls"\n' >"$SANDBOX/bench-stub" && chmod +x "$SANDBOX/bench-stub"
  export SANDBOX DOTFILES_BENCH="$SANDBOX/bench-stub"
  local slot="$XDG_CACHE_HOME/dotfiles-autopull/build/build.lock" log="$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  hold_lock "$slot"
  run "$PULL" --now "$PUB"
  exec {held}>&-
  assert_success
  refute_output --partial 'kept-step'
  [ ! -e "$SANDBOX/bench.calls" ] || fail 'kept-step ran beside the build that holds the slot'
  run grep -c 'bench-stub kept-step: skipped, another build held the build slot' "$log"
  assert_output 1
  # 9216 - 1152 - 7500 - 200 = 364 MiB of room, under what a warm-up needs.
  slice_fixture "$SANDBOX/cg" 9216 9000
  run "$PULL" --now "$PUB"
  assert_success
  [ ! -e "$SANDBOX/bench.calls" ] || fail 'kept-step ran in a slice with no room'
  # Negative control: with the slot free and room for it, under what a compile needs, it runs.
  slice_fixture "$SANDBOX/cg" 9216 8156
  run "$PULL" --now "$PUB"
  assert_success
  assert_equal "$(cat "$SANDBOX/bench.calls")" kept-step
}

@test "an autopull build is held to the room in the user slice, and builds nothing when none frees within its wait (ar-11029)" {
  rust_tool agent-web agent-web 500
  printf '#!/bin/sh\necho "jobs=$CARGO_BUILD_JOBS" >>"%s/cargo.env"\n' "$SANDBOX" >"$SANDBOX/bin/cargo"
  printf '#!/bin/sh\necho 8\n' >"$SANDBOX/bin/nproc"
  chmod +x "$SANDBOX/bin/cargo" "$SANDBOX/bin/nproc"
  # 6000 MiB of budget would give 2 jobs; the 3364 MiB of room gives 1.
  slice_fixture "$SANDBOX/cg" 9216 6000
  DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run "$PULL" --now "$PUB"
  assert_success
  assert_equal "$(cat "$SANDBOX/cargo.env")" jobs=1
  rm "$SANDBOX/cargo.env"
  # With the head already built, a pass compiles nothing, so 1208 MiB of room is enough and it waits on nothing.
  slice_fixture "$SANDBOX/cg" 9216 8156
  run "$PULL" --now "$PUB"
  assert_success
  refute_output --partial 'waiting for memory'
  assert_equal "$(cat "$SANDBOX/cargo.env")" jobs=1
  rm "$SANDBOX/cargo.env"
  merge pub v2
  # A sleep that returns at once: the wait ends on its own limit, not on the poll.
  printf '#!/bin/sh\nexit 0\n' >"$SANDBOX/bin/sleep" && chmod +x "$SANDBOX/bin/sleep"
  DOTFILES_AUTOPULL_AFTER_SECS=1 run "$PULL" --now "$PUB"
  assert_success
  assert_line 'waiting for memory: a build needs 3072 MiB and the user slice has 1208 MiB of room'
  assert_line '~: the user slice had no room for a build past 1s, agent-web not rebuilt and the round ends'
  [ ! -e "$SANDBOX/cargo.env" ] || fail 'a build ran in a slice with no room'
}

@test "a merge that touches no Rust input leaves a built crate built, so a full slice never holds the checkout for it; one that does asks for a build's room (ar-11029)" {
  rust_tool fleet agent-queue 500 front
  add_upstream pub tests/rust-inputs.txt '.local/src/fleet conf/embedded'
  add_upstream pub conf/embedded v1
  slice_fixture "$SANDBOX/cg" 9216 6000
  run "$PULL" --now "$PUB"
  assert_success
  slice_fixture "$SANDBOX/cg" 9216 8156
  merge pub v2
  DOTFILES_AUTOPULL_BUILD_SECS=5 run "$PULL" --now "$PUB"
  assert_success
  refute_output --partial 'waiting for memory'
  assert_equal "$(cat "$PUB/f")" v2
  printf '#!/bin/sh\nexit 0\n' >"$SANDBOX/bin/sleep" && chmod +x "$SANDBOX/bin/sleep"
  add_upstream pub conf/embedded v2
  DOTFILES_AUTOPULL_BUILD_SECS=2 run "$PULL" --now "$PUB"
  assert_line --partial 'waiting for memory: a build needs'
  assert_line --partial 'the user slice had no room for a build, agent-queue not rebuilt'
}

@test "a pre-merge build killed for memory holds the checkout, as one the budget cuts does, and is no compile failure (ar-11029)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  rust_tool fleet agent-queue 500 front
  # Killed once: the backstop's detached pass then builds, and moves the checkout.
  mv "$SANDBOX/bin/cargo" "$SANDBOX/bin/cargo-stub"
  printf '#!/bin/sh\n[ ! -e "%s/cargo.kill" ] || { rm "%s/cargo.kill"; echo "rustc (signal: 9, SIGKILL: kill)"; exit 101; }\nexec "%s/bin/cargo-stub" "$@"\n' \
    "$SANDBOX" "$SANDBOX" "$SANDBOX" >"$SANDBOX/bin/cargo"
  chmod +x "$SANDBOX/bin/cargo" && touch "$SANDBOX/cargo.kill"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_line --partial '~: the build of agent-queue was killed for memory (exit 101), not rebuilt'
  assert_line --regexp '^~/\.dotfiles: the build of [0-9a-f]{8} was cut short, so main stays at [0-9a-f]{8} and the next pass resumes it$'
  refute_line --partial 'cargo build of agent-queue failed'
  timeout 60 flock -x "$XDG_CACHE_HOME/dotfiles-autopull/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v2
}
