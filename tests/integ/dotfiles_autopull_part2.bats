#!/usr/bin/env bats
# dotfiles-autopull, continued from dotfiles_autopull.bats: a pre-merge build cut by its budget holds the checkout; a tool no home linked; the workspace build per member (ar-10965); a staged build before an after build for its turn (ar-11118); a merge that moves where a tool builds (ar-11431); a merge that deletes a front's bash entry (ar-11572); the installer's builds (--build).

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
  run cat "$PUB/.local/src/target/release/agent-queue"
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
  # the same passes, counted: how many foreground passes deploy-step runs while a cut build holds the checkout (ar-12450)
  run "$PULL" --passes
  assert_output 5
}

@test "a tool the installer lists and this home never linked is built and linked, and a failed build links nothing (ar-10550)" {
  # #6321's shape: kblab joined local-rust-tools.list, no home had a link, so no pass ever built it.
  rust_tool agent-web agent-web 500
  local up="$SANDBOX/pub-up"
  mkdir -p "$up/.local/src/newt" "$up/.local/src/installation_scripts"
  printf '[package]\nname = "newt"\n\n[[bin]]\nname = "newt"\n' >"$up/.local/src/newt/Cargo.toml"
  printf '[workspace]\nmembers = [\n    "agent-web",\n    "newt",\n]\n' >"$up/.local/src/Cargo.toml"
  printf 'agent-web:.local/src/agent-web\nnewt:.local/src/newt\n' >"$up/.local/src/installation_scripts/local-rust-tools.list"
  git -C "$up" add .local && git -C "$up" commit -qm 'newt' && git -C "$up" push -q origin HEAD:main
  git -C "$PUB" pull -q --ff-only
  printf 'newt newt\n' >>"$SANDBOX/bins"
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  assert_called "--bin newt in $(build_dir)/after/src/.local/src"
  refute_line --partial 'linked newt'
  assert [ ! -e "$HOME/.local/bin/newt" ]
  rm "$SANDBOX/cargo.fail"
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt newt (cargo build --release)'
  assert_line '~: linked newt into ~/.local/bin, a tool the installer builds (local_rust_tools)'
  assert_equal "$(readlink "$HOME/.local/bin/newt")" "$PUB/.local/src/target/release/newt"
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

# turn_waits <fifo> -> the sandbox's agent-core, whose `build turn` also writes each of its waiting lines to <fifo>: a turn
# says it waits once its first admission was refused, its ticket in runs/ by then, so the line is the event a test reads.
turn_waits() {
  local real="$SANDBOX/src/target/release/agent-core"
  cat >"$DOTFILES_AGENT_CORE" <<EOF
#!/usr/bin/env bash
[ "\$1 \$2" = "build turn" ] || exec "$real" "\$@"
"$real" "\$@" 2> >(while IFS= read -r l; do printf '%s\n' "\$l" >&2; case \$l in waiting*) printf '%s\n' "\$l" >"$1" ;; esac; done)
EOF
  chmod +x "$DOTFILES_AGENT_CORE"
}

# build_fixture -> a staged crate (fleet's agent-queue) and two after crates (agent-web, hub), all linked, the
# installer listing the two, and a cargo that logs the lock it runs under
build_fixture() {
  rust_tool fleet agent-queue 500 front
  rust_tool agent-web agent-web 500
  rust_tool hub-tui hub 500
  local up="$SANDBOX/pub-up"
  mkdir -p "$up/.local/src/installation_scripts"
  printf 'agent-web:.local/src/agent-web\nhub:.local/src/hub-tui\n' >"$up/.local/src/installation_scripts/local-rust-tools.list"
  git -C "$up" add .local && git -C "$up" commit -qm 'tools' && git -C "$up" push -q origin HEAD:main
  git -C "$PUB" pull -q --ff-only
  touch "$SANDBOX/cargo.builds"
  sed -i '2i c="$XDG_CACHE_HOME/dotfiles-autopull"; for l in pass after; do flock -n "$c/$l.lock" true || echo "${PWD##*/} under $l.lock" >>"$NOTES_FIXTURE/calls.log"; done' \
    "$SANDBOX/bin/cargo"
}

@test "--build builds the named tools at HEAD in the pass's own trees and locks, pulls nothing and leaves the others (hc-2333)" {
  command -v flock >/dev/null || skip 'no flock'
  build_fixture
  merge pub v2
  # agent-web is built though this home has no link to it: the installer places that after the build.
  rm "$HOME/.local/bin/agent-web"
  run "$PULL" --build agent-queue agent-web
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_line '~: rebuilt agent-web (cargo build --release)'
  assert_equal "$(cat "$PUB/f")" v1
  run cat "$PUB/.local/src/target/release/agent-queue" "$PUB/.local/src/target/release/agent-web"
  assert_line --index 0 --partial 'built from f=v1 '
  assert_line --index 1 --partial 'built from f=v1 '
  assert_called "in $(build_dir)/src/.local/src/fleet"
  assert_called "in $(build_dir)/after/src/.local/src/agent-web"
  assert_called 'fleet under pass.lock'
  assert_called 'agent-web under after.lock'
  assert_not_called 'agent-web under pass.lock'
  assert_not_called 'src/.local/src/hub-tui'
  assert [ ! -e "$HOME/.local/bin/agent-web" ]
  # What is built already costs cargo's no-op: nothing is put in place again.
  rm "$SANDBOX/cargo.builds"
  run "$PULL" --build agent-queue agent-web
  assert_success
  refute_output
}

@test "--build names a failed build, keeps the binary on disk and exits 1, so the installer does not take it as built (hc-2333)" {
  command -v flock >/dev/null || skip 'no flock'
  build_fixture
  echo old >"$PUB/.local/src/target/release/agent-queue"
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --build agent-queue agent-web
  assert_failure 1
  assert_line --partial 'cargo build of agent-queue failed (exit 101), the binary on disk stays'
  assert_line --partial 'cargo build of agent-web failed (exit 101), the binary on disk stays'
  assert_line --regexp '^~: agent-queue agent-web failed to build at [0-9a-f]{8}; the binary on disk is older$'
  assert_equal "$(cat "$PUB/.local/src/target/release/agent-queue")" old
  # Negative control: once it builds, the same call ends 0.
  rm "$SANDBOX/cargo.fail"
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --build agent-queue agent-web
  assert_success
}

@test "with no flock (the Mac) each --build round gets its own budget, so a cut build resumes (hc-2333)" {
  build_fixture
  # PATH with no flock: a dir that holds one is replaced by links to the rest of it.
  local d keep='' n=0
  while IFS= read -r d; do
    if [ -x "$d/flock" ]; then
      n=$((n + 1)) && mkdir "$SANDBOX/noflock$n" && find "$d" -mindepth 1 -maxdepth 1 ! -name flock -exec ln -s -t "$SANDBOX/noflock$n" {} +
      d="$SANDBOX/noflock$n"
    fi
    keep+="${keep:+:}$d"
  done < <(tr ':' '\n' <<<"$PATH")
  mv "$SANDBOX/bin/cargo" "$SANDBOX/bin/cargo-stub"
  # The first build spends the round's whole budget and is cut; the next must start with a budget of its own.
  # The cut moves a stub clock past the budget, so no real second counts and a slow runner changes nothing.
  local real_date
  real_date=$(command -v date)
  printf '#!/bin/sh\n[ "$*" = +%%s ] && [ -e "%s/clock.moved" ] && exec "%s" -d "+1000 seconds" +%%s\nexec "%s" "$@"\n' \
    "$SANDBOX" "$real_date" "$real_date" >"$SANDBOX/bin/date"
  chmod +x "$SANDBOX/bin/date"
  printf '#!/bin/sh\n[ -e "%s/cargo.cut" ] && rm "%s/cargo.cut" && touch "%s/clock.moved" && exit 124\nexec "%s/bin/cargo-stub" "$@"\n' \
    "$SANDBOX" "$SANDBOX" "$SANDBOX" "$SANDBOX" >"$SANDBOX/bin/cargo"
  chmod +x "$SANDBOX/bin/cargo"
  touch "$SANDBOX/cargo.cut"
  PATH=$keep run command -v flock
  assert_failure
  PATH=$keep run "$PULL" --build agent-queue
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert [ -e "$SANDBOX/clock.moved" ]
  refute_line --partial 'build budget of 900s spent'
}

@test "--build resumes a staged build its budget cut in a new round of the pass lock, and exits 1 past HOLD_PASSES more (hc-2333)" {
  build_fixture
  mv "$SANDBOX/bin/cargo" "$SANDBOX/bin/cargo-stub"
  printf '#!/bin/sh\n[ -e "%s/cargo.cut" ] && rm "%s/cargo.cut" && exit 124\nexec "%s/bin/cargo-stub" "$@"\n' \
    "$SANDBOX" "$SANDBOX" "$SANDBOX" >"$SANDBOX/bin/cargo"
  chmod +x "$SANDBOX/bin/cargo"
  touch "$SANDBOX/cargo.cut"
  run "$PULL" --build agent-queue
  assert_success
  assert_line '~: build budget of 900s ran out mid-build, agent-queue not rebuilt'
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  DOTFILES_AUTOPULL_BUILD_SECS=0 run "$PULL" --build agent-queue
  assert_failure 1
  assert_equal "$(grep -c '^~: build budget of 0s spent, agent-queue not rebuilt$' <<<"$output")" 4
  assert_line --partial 'the staged builds of agent-queue did not end'
}

@test "--build on a main that moves every round exits 1 after HOLD_PASSES more after rounds, and hands the round a pass asked for to a request of its own (ar-12040)" {
  command -v flock >/dev/null || skip 'no flock'
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  build_fixture
  local c="$XDG_CACHE_HOME/dotfiles-autopull"
  # Each --build round of agent-web is stopped as a landing's staged build stops it: main moves, that pass asks for
  # a round (its after_build found the lock held), and the after build gives way. A pass's own round builds it.
  cat >"$SANDBOX/landing" <<LANDING
#!/usr/bin/env bash
[ -n "\${DOTFILES_AUTOPULL_BUILD_NAMES:-}" ] || exit 0
n=\$((\$(cat "$SANDBOX/landings" 2>/dev/null || echo 0) + 1)) && echo "\$n" >"$SANDBOX/landings"
printf 'v%s\n' "\$((n + 1))" >"$SANDBOX/pub-up/f"
git -C "$SANDBOX/pub-up" commit -qam "v\$((n + 1))" && git -C "$SANDBOX/pub-up" push -q origin HEAD:main
date +%s%N >"$c/after-asked"
touch "$(build_dir)/after-yield"
exit 143
LANDING
  chmod +x "$SANDBOX/landing"
  sed -i "2i case \" \$* \" in *' --bin agent-web '*) \"$SANDBOX/landing\" || exit \$? ;; esac" "$SANDBOX/bin/cargo"
  run timeout 120 "$PULL" --build agent-web
  assert_failure 1
  assert_equal "$(grep -c '^~: the build of agent-web gave way to a staged build' <<<"$output")" 4
  assert_line '~: the after builds of agent-web gave way to a staged build 4 rounds in a row; rerun: dotfiles-autopull --build agent-web'
  assert_equal "$(cat "$SANDBOX/landings")" 4
  # The pass the last landing asked for runs detached: it moves to the head main reached and builds agent-web there.
  timeout 60 flock -x "$c/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v5
  run cat "$PUB/.local/src/target/release/agent-web"
  assert_output --partial 'built from f=v5 '
}

@test "--build still exits 1 when a pass deletes the shared failed record before it reads it (hc-2333 review)" {
  command -v flock >/dev/null || skip 'no flock'
  build_fixture
  # A pass's pass_start deletes $BUILD_DIR/failed; here it lands while --build waits for the after lock.
  local real
  real=$(command -v flock)
  printf '#!/bin/sh\ncase "$*" in *after.lock*) rm -f "%s/failed" ;; esac\nexec "%s" "$@"\n' "$(build_dir)" "$real" >"$SANDBOX/bin/flock"
  chmod +x "$SANDBOX/bin/flock"
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --build agent-queue
  assert_failure 1
  assert_line --regexp '^~: agent-queue failed to build at [0-9a-f]{8}; the binary on disk is older$'
}

@test "a full round whose served stamp cannot be written still ends (hc-2333)" {
  command -v flock >/dev/null || skip 'no flock'
  build_fixture
  # A directory in the stamp's place: nothing reads back from it.
  mkdir -p "$XDG_CACHE_HOME/dotfiles-autopull/after-served"
  run timeout 60 "$PULL" --now "$PUB"
  assert_success
}

@test "a pass's request no full round served goes to a pass request of its own after a --build round, which builds only its names (hc-2333, ar-12040)" {
  command -v flock >/dev/null || skip 'no flock'
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  build_fixture
  # A pass asked, and --build took the after lock before that pass's round could.
  local c="$XDG_CACHE_HOME/dotfiles-autopull"
  mkdir -p "$c"
  date +%s%N >"$c/after-asked"
  run "$PULL" --build agent-web
  assert_success
  assert_line '~: rebuilt agent-web (cargo build --release)'
  refute_line '~: rebuilt hub (cargo build --release)'
  # The detached pass it requested runs the full round: hub is built in the after tree.
  timeout 60 flock -x "$c/bg.lock" true
  assert_called "in $(build_dir)/after/src/.local/src/hub-tui"
  # Served, it is not built for again. Every built key gone, so each tool has something to compile and a
  # full round would build hub-tui too (a build at its last key runs no cargo, ar-11118).
  find "$c" -name 'built-key.*' -delete
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --build agent-web
  assert_success
  assert_called 'src/.local/src/agent-web'
  assert_not_called 'src/.local/src/hub-tui'
}

@test "a warm-up step is skipped, not run beside a build, while builds hold every build job or the user slice has no room (ar-11029)" {
  printf '#!/bin/sh\necho "$*" >>"$SANDBOX/bench.calls"\n' >"$SANDBOX/bench-stub" && chmod +x "$SANDBOX/bench-stub"
  export SANDBOX DOTFILES_BENCH="$SANDBOX/bench-stub"
  local log="$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  hold_build "$XDG_CACHE_HOME/dotfiles-autopull/build"
  run "$PULL" --now "$PUB"
  exec {HELD}>&-
  assert_success
  refute_output --partial 'kept-step'
  [ ! -e "$SANDBOX/bench.calls" ] || fail 'kept-step ran beside builds that hold every job'
  run grep -c "bench-stub kept-step: skipped, other builds held the host's build jobs" "$log"
  assert_output 1
  # 9216 - 1152 - 7500 - 200 = 364 MiB of room, under what a warm-up needs.
  slice_fixture "$SANDBOX/cg" 9216 9000
  run "$PULL" --now "$PUB"
  assert_success
  [ ! -e "$SANDBOX/bench.calls" ] || fail 'kept-step ran in a slice with no room'
  # Negative control: with a build job free and room for it, under what a compile needs, it runs.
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
  # 6500 MiB of budget would give 2 jobs; the 3564 MiB of room gives 1.
  slice_fixture "$SANDBOX/cg" 9216 5800
  DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run "$PULL" --now "$PUB"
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
  DOTFILES_AUTOPULL_AFTER_SECS=1 run "$PULL" --now "$PUB"
  assert_success
  assert_line 'waiting for memory: a build needs 3532 MiB and the user slice has 1208 MiB of room'
  assert_line '~: the user slice had no room for a build past 1s, agent-web not rebuilt and the round ends'
  [ ! -e "$SANDBOX/cargo.env" ] || fail 'a build ran in a slice with no room'
}

@test "an autopull build never starts in a scope under its measured peak, on a slice whose half is under it (hc-2392)" {
  local need
  need=3532 # NEED_MB, .local/src/fleet/src/build/mod.rs
  rust_tool agent-web agent-web 500
  printf '#!/bin/sh\necho "jobs=$CARGO_BUILD_JOBS" >>"%s/cargo.env"\n' "$SANDBOX" >"$SANDBOX/bin/cargo"
  printf '#!/bin/sh\nprintf "systemd-run %%s\\n" "$*" >>"%s/scope.log"\ncase "$1" in true) exit 0;; esac\nwhile :; do case "$1" in -p) shift 2;; --*) shift;; *) break;; esac; done\nexec "$@"\n' "$SANDBOX" >"$SANDBOX/bin/systemd-run"
  chmod +x "$SANDBOX/bin/cargo" "$SANDBOX/bin/systemd-run"
  python3 -c 'import socket,sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$XDG_RUNTIME_DIR/bus"
  # hp-victus's 6 GiB slice: half is 3072, where rustc was killed seven times on 2026-12-28. Its room is
  # 6144 - 768 - (used - 1500) - 200 = 6676 - used; here one MiB short of the need.
  slice_fixture "$SANDBOX/cg" 6144 $((6676 - need + 1))
  DOTFILES_AUTOPULL_AFTER_SECS=1 run "$PULL" --now "$PUB"
  assert_success
  assert_line "waiting for memory: a build needs ${need} MiB and the user slice has $((need - 1)) MiB of room"
  assert_line '~: the user slice had no room for a build past 1s, agent-web not rebuilt and the round ends'
  [ ! -e "$SANDBOX/cargo.env" ] || fail 'a build ran in a scope under its peak'
  # Room at the measured peak: the build starts, its scope held to the need, not the 3072 half.
  slice_fixture "$SANDBOX/cg" 6144 $((6676 - need))
  run "$PULL" --now "$PUB"
  assert_success
  assert_equal "$(cat "$SANDBOX/cargo.env")" jobs=1
  run grep -c -- "-p MemoryMax=${need}M -p MemorySwapMax=0 " "$SANDBOX/scope.log"
  assert_output 1
}

@test "a merge that touches no Rust input leaves a built crate built, so a full slice never holds the checkout for it; one that does asks for a build's room (ar-11029)" {
  rust_tool fleet agent-queue 500 front
  add_upstream pub tests/deploy-key-paths.txt $'crate .local/src/fleet\ninput conf/embedded'
  add_upstream pub conf/embedded v1
  slice_fixture "$SANDBOX/cg" 9216 5800
  run "$PULL" --now "$PUB"
  assert_success
  slice_fixture "$SANDBOX/cg" 9216 8156
  # The workspace root holds the bash tools and docs too, so a file there that no crate reads is no Rust input.
  add_upstream pub .local/src/docs/x.md v1
  merge pub v2
  DOTFILES_AUTOPULL_BUILD_SECS=5 run "$PULL" --now "$PUB"
  assert_success
  refute_output --partial 'waiting for memory'
  assert_equal "$(cat "$PUB/f")" v2
  add_upstream pub conf/embedded v2
  DOTFILES_AUTOPULL_BUILD_SECS=2 run "$PULL" --now "$PUB"
  assert_line --partial 'waiting for memory: a build needs'
  assert_line --partial 'the user slice had no room for a build, agent-queue not rebuilt'
  # The backstop's detached passes end before the sandbox goes.
  ! command -v setsid >/dev/null 2>&1 || timeout 60 flock -x "$XDG_CACHE_HOME/dotfiles-autopull/bg.lock" true
}

@test "one member's build does not count as another's in the workspace's one target, so the one that failed still asks for a build's room (ar-11029)" {
  rust_tool fleet agent-queue 500 front
  rust_tool kblab kblab 500 front
  sed -i "2i case \" \$* \" in *' --bin agent-queue '*) echo 'error: stub'; exit 101 ;; esac" "$SANDBOX/bin/cargo"
  slice_fixture "$SANDBOX/cg" 9216 5800
  run "$PULL" --now "$PUB"
  assert_line --partial '~: cargo build of agent-queue failed (exit 101)'
  refute_line --partial 'cargo build of kblab failed'
  slice_fixture "$SANDBOX/cg" 9216 8156
  DOTFILES_AUTOPULL_BUILD_SECS=2 run "$PULL" --now "$PUB"
  assert_line --partial 'the user slice had no room for a build, agent-queue not rebuilt'
}

@test "a pre-merge build killed for memory holds the checkout, as one the budget cuts does, and is no compile failure (ar-11029)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  rust_tool fleet agent-queue 500 front
  # Killed once: the backstop's detached pass then builds, and moves the checkout.
  mv "$SANDBOX/bin/cargo" "$SANDBOX/bin/cargo-stub"
  printf '#!/bin/sh\n[ ! -e "%s/cargo.kill" ] || { rm "%s/cargo.kill"; echo "rustc (signal: 9, SIGKILL: kill)"; exit 101; }\nexec "%s/bin/cargo-stub" "$@"\n' \
    "$SANDBOX" "$SANDBOX" "$SANDBOX" >"$SANDBOX/bin/cargo"
  chmod +x "$SANDBOX/bin/cargo" && touch "$SANDBOX/cargo.kill" "$SANDBOX/cargo.builds"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_line --partial '~: the build of agent-queue was killed for memory (exit 101), not rebuilt'
  assert_line --regexp '^~/\.dotfiles: the build of [0-9a-f]{8} was cut short, so main stays at [0-9a-f]{8} and the next pass resumes it$'
  refute_line --partial 'cargo build of agent-queue failed'
  timeout 60 flock -x "$XDG_CACHE_HOME/dotfiles-autopull/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v2
  # The held pass built nothing at the old head, which would undo the partial build the next one resumes.
  run cat "$PUB/.local/src/target/release/agent-queue"
  assert_output --partial 'built from f=v2 '
  # The one build is the incoming head's, before the move; the pass's own build of the new head has nothing to compile and runs no cargo (ar-11118).
  run grep '^built agent-queue' "$NOTES_FIXTURE/calls.log"
  assert_output 'built agent-queue with the checkout at f=v1'
}

@test "a toolchain update asks for a build's room where PATH lacks rustup's dir, as a unit's does (ar-11029)" {
  rust_tool agent-web agent-web 500
  mkdir -p "$HOME/.cargo/bin" && mv "$SANDBOX/bin/cargo" "$HOME/.cargo/bin/cargo"
  # PATH with no cargo or rustc: a dir that holds one is replaced by links to the rest of it.
  local d keep='' n=0
  while IFS= read -r d; do
    if [ -x "$d/cargo" ] || [ -x "$d/rustc" ]; then
      n=$((n + 1)) && mkdir "$SANDBOX/path$n" && find "$d" -mindepth 1 -maxdepth 1 ! -name cargo ! -name rustc -exec ln -s -t "$SANDBOX/path$n" {} +
      d="$SANDBOX/path$n"
    fi
    keep+="${keep:+:}$d"
  done < <(tr ':' '\n' <<<"$PATH")
  PATH=$keep
  run command -v cargo rustc
  assert_failure
  printf '#!/bin/sh\ncat "%s/rustc.version"\n' "$SANDBOX" >"$HOME/.cargo/bin/rustc" && chmod +x "$HOME/.cargo/bin/rustc"
  printf '#!/bin/sh\nexit 0\n' >"$SANDBOX/bin/sleep" && chmod +x "$SANDBOX/bin/sleep"
  add_upstream pub tests/deploy-key-paths.txt $'crate .local/src/agent-web\ninput conf/embedded'
  echo 'rustc 1' >"$SANDBOX/rustc.version"
  slice_fixture "$SANDBOX/cg" 9216 5800
  run "$PULL" --now "$PUB"
  assert_success
  # Negative control: the same toolchain has nothing to compile.
  slice_fixture "$SANDBOX/cg" 9216 8156
  DOTFILES_AUTOPULL_AFTER_SECS=1 run "$PULL" --now "$PUB"
  refute_output --partial 'waiting for memory'
  echo 'rustc 2' >"$SANDBOX/rustc.version"
  DOTFILES_AUTOPULL_AFTER_SECS=1 run "$PULL" --now "$PUB"
  assert_line --partial 'waiting for memory: a build needs'
}

@test "a home link into a workspace member's own target moves to the workspace build once that is built, and the member's old target goes with it (ar-10965)" {
  rust_tool hub-tui hub 500
  # The layout before the one workspace: hub built in hub-tui's own target, by the checkout and the build tree.
  local old="$PUB/.local/src/hub-tui/target/release"
  rm "$PUB/.local/src/target/release/hub"
  mkdir -p "$old" "$(build_dir)/target/.local/src/hub-tui/release" "$(build_dir)/after/target/.local/src/hub-tui/release"
  printf '#!/bin/sh\n' >"$old/hub" && chmod +x "$old/hub"
  ln -sfn "$old/hub" "$HOME/.local/bin/hub"
  # A bin no member declares any more (agent-action, which hub-core dropped) is nothing to build.
  : >"$old/agent-action" && ln -sfn "$old/agent-action" "$HOME/.local/bin/agent-action"
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  assert_called "--bin hub in $(build_dir)/after/src/.local/src"
  assert_not_called 'agent-action'
  # Negative control: with no workspace build in place the link stays and so does the target it runs.
  assert_equal "$(readlink "$HOME/.local/bin/hub")" "$old/hub"
  refute_line --partial 'now runs the workspace build'
  refute_line --partial 'deleted'
  [ -x "$old/hub" ] || fail 'the old target went while a home link ran it'
  rm "$SANDBOX/cargo.fail"
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: hub now runs the workspace build (.local/src/target/release)'
  # agent-action's link still runs a binary in hub-tui's old target, which stays until nothing does.
  refute_line --partial 'deleted'
  [ -e "$old/agent-action" ] || fail 'the old target went while a home link ran it'
  rm "$HOME/.local/bin/agent-action"
  run "$PULL" --now "$PUB"
  assert_line "~: deleted hub-tui's own target/, built output from before the one Cargo workspace"
  assert_equal "$(readlink "$HOME/.local/bin/hub")" "$PUB/.local/src/target/release/hub"
  run cat "$HOME/.local/bin/hub"
  assert_output --partial 'built from f=v1 '
  [ ! -e "$PUB/.local/src/hub-tui/target" ] && [ ! -e "$(build_dir)/target/.local/src/hub-tui" ] &&
    [ ! -e "$(build_dir)/after/target/.local/src/hub-tui" ] || fail "hub-tui's old target was kept"
}

@test "a staged build is one per workspace member, so one member's failed build still installs another's fronts (ar-10965)" {
  rust_tool fleet agent-queue 500 front
  rust_tool kblab kblab 500 front
  sed -i "2i case \" \$* \" in *' --bin kblab '*) echo 'error: stub'; exit 101 ;; esac" "$SANDBOX/bin/cargo"
  touch "$SANDBOX/cargo.builds"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_line --partial '~: cargo build of kblab failed (exit 101)'
  run cat "$PUB/.local/src/target/release/agent-queue"
  assert_output --partial 'built from f=v2 '
}

@test "a front whose binary is missing is built by the after round when the pass staged none, so the pull that moves the fronts leaves none dangling (ar-10965)" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  local bin="$PUB/.local/src/target/release/agent-queue"
  # The script from before the one workspace stages no front, so its pass leaves each new link dangling and
  # only its --after-round child is the new script; --after-round alone is that child.
  rm "$bin"
  run "$PULL" --after-round
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_called "--bin agent-queue in $(build_dir)/after/src/.local/src/fleet"
  run cat "$bin"
  assert_output --partial 'built from f=v1 '
  # Negative control: a front that has a binary is the staged build's alone.
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --after-round
  assert_success
  assert_not_called '--bin agent-queue'
  # A build the pass's staged round failed at this head is not tried again by its after round.
  rm "$bin"
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  run grep -c -- '--bin agent-queue' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "a pass with a dangling front runs no agentctl reload, and the after round that builds it does (ar-11420)" {
  rust_tool fleet agent-core 500 front
  local bin="$PUB/.local/src/target/release/agent-core"
  # A no-op cargo builds nothing, so the front stays dangling through the pass and its after round.
  rm "$bin"
  run "$PULL" --now "$PUB"
  assert_success
  assert_not_called 'agentctl reload --if-stale'
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'the front agent-core has no binary yet'
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --after-round
  assert_success
  assert_line '~: rebuilt agent-core (cargo build --release)'
  assert_called 'agentctl reload --if-stale'
  # Negative control: with every front in place a pass reloads.
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --now "$PUB"
  assert_success
  assert_called 'agentctl reload --if-stale'
}

@test "a pass whose agent-core is gone or cannot run a build builds it first with no turn, then every crate through it (ar-12986)" {
  rust_tool aaa aaa-front 500 front
  rust_tool fleet agent-core 500 front
  local bin="$PUB/.local/src/target/release/agent-core" kind
  # The agent-core cargo writes is the sandbox's real front, so the builds after it take their turns through it.
  cat >>"$SANDBOX/bin/cargo" <<'STUB'
case " $bins" in *' agent-core '*) printf '#!/bin/sh\nexec "%s/src/target/release/agent-core" "$@"\n' "$SANDBOX" >"$CARGO_TARGET_DIR/release/agent-core" ;; esac
STUB
  touch "$SANDBOX/cargo.builds"
  export DOTFILES_AGENT_CORE="$PUB/.local/bin/agent-core"
  for kind in gone broken; do
    rm -rf "$bin" "$(build_dir)"
    : >"$NOTES_FIXTURE/calls.log"
    # An agent-core of before the build group: it starts, and refuses the verb.
    [ "$kind" = gone ] || { printf '#!/bin/sh\nexit 64\n' >"$bin" && chmod +x "$bin"; }
    run "$PULL" --now "$PUB"
    assert_success
    refute_output --partial 'not rebuilt'
    run grep -o -- '--bin [a-z-]* in' "$NOTES_FIXTURE/calls.log"
    assert_output "$(printf '%s\n' '--bin agent-core in' '--bin aaa-front in' '--bin agent-core in')"
    run "$bin" build why 75
    assert_success
  done
  run grep -c 'outside the build queue' "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output 2
  # A build of it that fails is tried once a round, and every crate is said as not rebuilt.
  rm -rf "$bin" "$(build_dir)"
  : >"$NOTES_FIXTURE/calls.log"
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --after-round
  assert_success
  assert_line --partial 'building it failed, the builds not rebuilt'
  assert_equal "$(grep -c -- '--bin agent-core in' "$NOTES_FIXTURE/calls.log")" 1
  rm "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  # Negative control: an agent-core that works takes its turn like any other.
  rm -rf "$(build_dir)"
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --now "$PUB"
  assert_success
  run grep -o -- '--bin [a-z-]* in' "$NOTES_FIXTURE/calls.log"
  assert_output "$(printf '%s\n' '--bin aaa-front in' '--bin agent-core in')"
  run grep -c 'outside the build queue' "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output 4
}

@test "the deploy steps of a pass run on an agent-core from before its build group (code review, ar-12986)" {
  printf '#!/bin/sh\n[ "$1" != build ] || exit 64\necho "core $*" >>"%s"\nexec "%s" "$@"\n' "$SANDBOX/core.log" "$SANDBOX/src/target/release/agent-core" >"$SANDBOX/old-core"
  chmod +x "$SANDBOX/old-core"
  merge pub v2
  DOTFILES_AGENT_CORE="$SANDBOX/old-core" run "$PULL" --now "$PUB"
  assert_success
  refute_output --partial 'its steps did not run'
  run cat "$SANDBOX/core.log"
  assert_output --partial 'core autopull attach'
}

@test "an after build is installed as it ends, so a later crate's failed build does not hold it back (ar-11420)" {
  rust_tool fleet agent-queue 500 front
  rust_tool kblab kblab 500 front
  sed -i "2i case \" \$* \" in *' --bin kblab '*) [ -s \"\$PUB/.local/src/target/release/agent-queue\" ] && echo 'agent-queue in place' >>\"\$NOTES_FIXTURE/calls.log\"; echo 'error: stub'; exit 101 ;; esac" "$SANDBOX/bin/cargo"
  touch "$SANDBOX/cargo.builds"
  rm "$PUB/.local/src/target/release/agent-queue" "$PUB/.local/src/target/release/kblab"
  run "$PULL" --after-round
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_line --partial '~: cargo build of kblab failed (exit 101)'
  assert_called 'agent-queue in place'
  # kblab's front has no binary, but its build failed at this head, so it does not hold the reload.
  assert_called 'agentctl reload --if-stale'
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  refute_output --partial 'the front kblab has no binary yet'
}

@test "an after build TERM'd from outside is no failed build: it is said as stopped, recorded as no failure, and the next round builds it (ar-12646)" {
  rust_tool fleet agent-queue 500 front
  rust_tool kblab kblab 500 front
  sed -i "2i case \" \$* \" in *' --bin kblab '*) [ ! -e \"\$SANDBOX/cargo.term\" ] || { rm \"\$SANDBOX/cargo.term\"; kill -TERM \$\$; } ;; esac" "$SANDBOX/bin/cargo"
  touch "$SANDBOX/cargo.builds" "$SANDBOX/cargo.term"
  rm "$PUB/.local/src/target/release/kblab"
  run "$PULL" --after-round
  assert_success
  assert_line --partial '~: the build of kblab was stopped by a TERM from outside autopull (exit 143), not rebuilt, and the next after round builds it'
  refute_line --partial 'cargo build of kblab failed'
  run grep -F kblab "$XDG_CACHE_HOME/dotfiles-autopull/build/after/failed"
  assert_failure
  run "$PULL" --after-round
  assert_success
  assert_line '~: rebuilt kblab (cargo build --release)'
}

@test "a pane on a binary of a member's deleted old target is respawned on the workspace build (ar-10965)" {
  rust_tool hub-tui hub 500
  local d="$SANDBOX/proc/101" src
  src=$(readlink -f "$PUB/.local/src")
  mkdir -p "$SANDBOX/hc" "$TMUX_TMPDIR/tmux-$(id -u)" "$d" "$SANDBOX/proc/102"
  unix_sock "$TMUX_TMPDIR/tmux-$(id -u)/hub"
  ln -s "$src/hub-tui/target/release/hub (deleted)" "$d/exe"
  # Negative control: a deleted bin no member declares any more has nothing to move to.
  ln -s "$src/hub-tui/target/release/agent-action (deleted)" "$SANDBOX/proc/102/exe"
  ln -s "$SANDBOX/hc" "$d/cwd"
  ln -s "$SANDBOX/hc" "$SANDBOX/proc/102/cwd"
  printf '%s\0' "$HOME/.local/bin/hub" >"$d/cmdline"
  printf 'agent-action\0' >"$SANDBOX/proc/102/cmdline"
  tmux_script <<'BODY'
#!/usr/bin/env bash
printf 'tmux %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
case " $* " in *' list-panes '*) printf '%s\n' '%1 101 hub:board' '%2 102 hub:old' ;; esac
exit 0
BODY
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: restarted tmux pane hub/hub:board on the new hub'
  assert_called 'respawn-pane -k -t %1 '
  assert_not_called 'respawn-pane -k -t %2 '
}

@test "a staged build with nothing to compile takes no turn and runs no cargo, so a merge with no Rust input moves while builds hold every job (ar-11118)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  rust_tool fleet agent-queue 500 front
  add_upstream pub tests/deploy-key-paths.txt $'crate .local/src/fleet\ninput conf/embedded'
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  : >"$NOTES_FIXTURE/calls.log"
  hold_build "$(build_dir)"
  merge pub v2
  # Before ar-11118 this build waited out the budget on the held slot, and the cut kept main at v1.
  DOTFILES_AUTOPULL_BUILD_SECS=5 run "$PULL" --now "$PUB"
  exec {HELD}>&-
  assert_success
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  refute_output --partial 'waiting for a build job'
  assert_not_called 'cargo build'
  assert_equal "$(cat "$PUB/f")" v2
}

@test "a staged build that has something to compile makes a running after build give way, and the pass's after round finishes it (ar-11118)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  rust_tool fleet agent-queue 500 front
  rust_tool agent-web agent-web 500
  touch "$SANDBOX/cargo.builds"
  # An agent-web build while the fifo exists stands for a long after build: it says it started, then runs until stopped.
  mkfifo "$SANDBOX/after.started"
  sed -i "2i case \" \$* \" in *' --bin agent-web '*) [ ! -p \"$SANDBOX/after.started\" ] || { echo >\"$SANDBOX/after.started\"; exec sleep 120; } ;; esac" "$SANDBOX/bin/cargo"
  "$PULL" --after-round >"$SANDBOX/after.out" 2>&1 &
  local round=$!
  read -r _ <"$SANDBOX/after.started"
  rm "$SANDBOX/after.started"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  # A round that gave way exits 77, so --build knows its names are not built yet (ar-12040).
  local rc=0
  wait "$round" || rc=$?
  assert_equal "$rc" 77
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  run cat "$SANDBOX/after.out"
  assert_line '~: the build of agent-web gave way to a staged build, and the next round finishes it'
  refute_line --partial 'failed'
  run grep -cF '~: the after build gave way to a staged build' "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output 1
  run cat "$PUB/.local/src/target/release/agent-web"
  assert_output --partial 'built from f=v2 '
}

@test "an after build that starts while a staged build already waits for its turn gives way at once, and one with no live waiter builds (ar-11118)" {
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  rust_tool agent-web agent-web 500
  touch "$SANDBOX/cargo.builds"
  # A live pid stands for the staged build waiting on the slot: this test's own shell.
  mkdir -p "$(build_dir)" && printf '%s\n' "$$" >"$(build_dir)/staged-wait.pid"
  run -77 "$PULL" --after-round
  assert_line '~: the build of agent-web gave way to a staged build, and the next round finishes it'
  refute_output --partial 'failed'
  # Negative control: a mark whose writer is gone stops nothing.
  sh -c 'printf "%s\n" "$$"' >"$(build_dir)/staged-wait.pid"
  run "$PULL" --after-round
  assert_success
  refute_output --partial 'gave way'
  run cat "$PUB/.local/src/target/release/agent-web"
  assert_output --partial 'built from f=v1'
}

# spared_round <flock rc> -> an agent-web after round stopped twice before is compiling when a landing's staged build
# comes; that build's wait for it ends as <flock rc> says: 0 the after build ended by itself, 1 half the budget passed.
# Leaves the round's exit in $round_rc and its output in $SANDBOX/after.out. The flock stub is the event: the after build
# goes on only once the staged build waits for it.
spared_round() {
  rust_tool fleet agent-queue 500 front
  rust_tool agent-web agent-web 500
  touch "$SANDBOX/cargo.builds"
  mkfifo "$SANDBOX/after.started" "$SANDBOX/after.go"
  sed -i "2i case \" \$* \" in *' --bin agent-web '*) [ ! -p \"$SANDBOX/after.started\" ] || { echo >\"$SANDBOX/after.started\"; [ $1 = 0 ] || exec sleep 120; read -r _ <\"$SANDBOX/after.go\"; } ;; esac" "$SANDBOX/bin/cargo"
  printf '#!/usr/bin/env bash\ncase "$*" in "-w 450 "*/runs/*" true") echo spared >>"%s"; [ %s = 0 ] || exit 1; echo >"%s" ;; esac\nexec %s "$@"\n' \
    "$SANDBOX/spared" "$1" "$SANDBOX/after.go" "$(command -v flock)" >"$SANDBOX/bin/flock"
  chmod +x "$SANDBOX/bin/flock"
  mkdir -p "$(build_dir)/after/target/.local/src"
  printf 'stopped\nstopped\n' >"$(build_dir)/after/target/.local/src/built-key.agent-web.stops"
  "$PULL" --after-round >"$SANDBOX/after.out" 2>&1 &
  local round=$!
  read -r _ <"$SANDBOX/after.started"
  rm "$SANDBOX/after.started"
  merge pub v2
  run "$PULL" --now "$PUB"
  round_rc=0
  wait "$round" || round_rc=$?
}

@test "an after build stopped twice in a row ends before the next staged build, and its stops count anew (ar-12119)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  spared_round 0
  assert_success
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$round_rc" 0
  assert_equal "$(cat "$SANDBOX/spared")" spared
  run cat "$SANDBOX/after.out"
  assert_line '~: rebuilt agent-web (cargo build --release)'
  refute_output --partial 'gave way'
  assert [ ! -e "$(build_dir)/after/target/.local/src/built-key.agent-web.stops" ]
}

@test "an after build stopped twice in a row that outlasts half the staged budget is stopped again, so a slow host still deploys (ar-12119)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  spared_round 1
  assert_success
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$round_rc" 77
  assert_equal "$(cat "$SANDBOX/spared")" spared
}

@test "a waiting after build marks its ticket next, so it takes the next free build job ahead of other builds (ar-12119, ar-12259)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  rust_tool agent-web agent-web 500
  touch "$SANDBOX/cargo.builds"
  # A build that waits says so on a fifo (turn_waits), held open both ways, so a read never sees the end of file one
  # writer leaves before the next opens.
  local waits t
  mkfifo "$SANDBOX/waits" && exec {waits}<>"$SANDBOX/waits"
  turn_waits "$SANDBOX/waits"
  # A running build holds every build job.
  hold_build "$(build_dir)"
  "$PULL" --after-round >"$SANDBOX/after.out" 2>&1 {HELD}>&- &
  local round=$!
  read -r _ <&"$waits"
  # The ordering by that mark: .local/src/fleet/src/build/tests.rs.
  for t in "$(build_dir)"/runs/build-*; do
    run cat "$t"
    assert_output --regexp '^wait [0-9]+ [0-9]+ 1$'
  done
  exec {HELD}>&-
  wait "$round"
  run cat "$SANDBOX/after.out"
  assert_line --partial 'rebuilt agent-web'
  # Negative control: a build not told next waits unmarked.
  hold_build "$(build_dir)"
  DOTFILES_AUTOPULL_BUILD_DIR="$(build_dir)" bash -c 'exec 7>"$1" && exec "$2" build turn --fd 7 "$1" --need light' _ \
    "$(build_dir)/runs/.build-other" "$DOTFILES_AGENT_CORE" {HELD}>&- >/dev/null 2>&1 &
  local other=$!
  read -r _ <&"$waits"
  run cat "$(build_dir)/runs/build-other"
  assert_output --regexp '^wait [0-9]+ [0-9]+ 0$'
  exec {HELD}>&-
  wait "$other"
  exec {waits}>&-
}

# moved_q -> #6691's shape: the checkout tracks .local/bin/q into the fleet crate's own target, where a built q
# prints "old q", and origin's main moves fleet into the workspace and q's link to the workspace's target. cargo
# is a stub that fails while $SANDBOX/cargo.fail exists and else builds the layout's own q ("new q" in the workspace); a post-merge
# hook logs what q prints at the moment the checkout has switched.
moved_q() {
  export DOTFILES_DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy" SANDBOX PUB
  rm -rf "$PRIV" # both fixtures track f; one repo keeps the manifest free of dual ownership
  local up="$SANDBOX/pub-up" old="$PUB/.local/src/fleet/target/release"
  mkdir -p "$up/.local/bin" "$up/.local/src/fleet" "$HOME/.local/bin"
  printf '[package]\nname = "fleet"\n\n[[bin]]\nname = "q"\n' >"$up/.local/src/fleet/Cargo.toml"
  ln -s ../src/fleet/target/release/q "$up/.local/bin/q"
  git -C "$up" add .local && git -C "$up" commit -qm 'q front' && git -C "$up" push -q origin HEAD:main
  git -C "$PUB" pull -q --ff-only
  mkdir -p "$old" && printf '#!/bin/sh\necho old q\n' >"$old/q" && chmod +x "$old/q"
  ln -s ../../.dotfiles/.local/bin/q "$HOME/.local/bin/q"
  cat >"$SANDBOX/bin/cargo" <<'STUB'
#!/bin/sh
[ -e "$SANDBOX/cargo.fail" ] && { echo 'error: stub'; exit 101; }
case $CARGO_TARGET_DIR in */fleet) q='old q' ;; *) q='new q' ;; esac
mkdir -p "$CARGO_TARGET_DIR/release" && printf '#!/bin/sh\necho %s\n' "$q" >"$CARGO_TARGET_DIR/release/q" && chmod +x "$CARGO_TARGET_DIR/release/q"
STUB
  mkdir -p "$PUB/.git/hooks"
  printf '#!/bin/sh\necho "at the switch: $("$HOME/.local/bin/q" 2>&1)" >>"$NOTES_FIXTURE/calls.log"\n' >"$PUB/.git/hooks/post-merge"
  chmod +x "$SANDBOX/bin/cargo" "$PUB/.git/hooks/post-merge"
  q_crate "$up"
  ln -sfn ../src/target/release/q "$up/.local/bin/q"
  git -C "$up" add .local && git -C "$up" commit -qm 'one workspace' && git -C "$up" push -q origin HEAD:main
}

@test "a merge that moves where a tool builds has it built and in place before the checkout switches (ar-11431)" {
  moved_q
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 '~: rebuilt q (cargo build --release)'
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  run grep '^at the switch' "$NOTES_FIXTURE/calls.log"
  assert_output 'at the switch: new q'
  run "$HOME/.local/bin/q"
  assert_output 'new q'
  run "$DOTFILES_DEPLOY" --check
  refute_output --partial 'UNBUILT'
}

@test "a moved tool with no build holds the checkout, whose old tool still runs, past any count of passes, until a build lands (ar-11431)" {
  moved_q
  local head c="$XDG_CACHE_HOME/dotfiles-autopull"
  head=$(head_of "$PUB")
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial '~: cargo build of q failed (exit 101)'
  assert_line --regexp '^~/\.dotfiles: [0-9a-f]{8} moves where these tools build and there is no build there yet, so main stays at [0-9a-f]{8} and a later pass tries again: q$'
  assert_equal "$(head_of "$PUB")" "$head"
  # It asks for no pass of its own: the same build would fail in a loop.
  assert [ ! -e "$c/held" ]
  # A build the budget cuts moves without it after 3 held passes, but never past a tool that would dangle.
  mkdir -p "$c" && printf '3 1 %s\n' "$head" >"$c/held"
  DOTFILES_AUTOPULL_BUILD_SECS=0 run "$PULL" --now "$PUB"
  assert_line --partial 'so main stays at'
  refute_line --partial 'moves without it'
  assert_equal "$(head_of "$PUB")" "$head"
  run "$HOME/.local/bin/q"
  assert_output 'old q'
  rm "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  run grep '^at the switch' "$NOTES_FIXTURE/calls.log"
  assert_output 'at the switch: new q'
}

@test "a broken agent-core leaves the question of lost tools to the build tree's, which names them (ar-12987)" {
  moved_q
  local head
  head=$(head_of "$PUB")
  mkdir -p "$(build_dir)/target/.local/src/release"
  cp "$SANDBOX/src/target/release/agent-core" "$(build_dir)/target/.local/src/release/agent-core"
  broken_core
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --regexp 'so main stays at [0-9a-f]{8} and a later pass tries again: q$'
  assert_equal "$(head_of "$PUB")" "$head"
  run "$HOME/.local/bin/q"
  assert_output 'old q'
}

@test "a merge that moves a tool is built first even with a local file in the way, since a restore may let it through (ar-11431)" {
  moved_q
  merge pub v2
  # A real local edit still refuses the merge; the old tool runs on.
  printf 'local edit\n' >"$PUB/f"
  run "$PULL" --now "$PUB"
  assert_line --partial 'local files in the way: f'
  run "$HOME/.local/bin/q"
  assert_output 'old q'
  # One that already landed is restored and the merge goes through, with q in place.
  rm -rf "$PUB/.local/src/target"
  printf 'v2\n' >"$PUB/f"
  run "$PULL" --now "$PUB"
  assert_line --partial 'f already matched upstream, restored from HEAD'
  run grep '^at the switch' "$NOTES_FIXTURE/calls.log"
  assert_output 'at the switch: new q'
}

# gone_q [tracked] -> #6984's shape: the checkout tracks the bash entry .local/src/q/q and a workspace member fleet
# that builds q, whose built binary is a front: it prints "old q" while the entry is there and exits 78 with "no bash
# entry" once it is gone, as fleet lib's bash_dir does. Home links q into the build, through a tracked .local/bin/q
# with tracked (a staged tool), else straight (an after one). origin's main deletes the entry; cargo is a stub that
# builds the native q, which prints "new q". A post-merge hook logs what q prints the moment the checkout switches.
gone_q() {
  rm -rf "$PRIV"
  local up="$SANDBOX/pub-up" rel="$PUB/.local/src/target/release"
  mkdir -p "$up/.local/src/q" "$HOME/.local/bin"
  q_crate "$up"
  printf '#!/bin/sh\necho bash q\n' >"$up/.local/src/q/q"
  if [ "${1:-}" = tracked ]; then
    mkdir -p "$up/.local/bin" && ln -s ../src/target/release/q "$up/.local/bin/q"
    ln -s ../../.dotfiles/.local/bin/q "$HOME/.local/bin/q"
  else
    ln -s "$rel/q" "$HOME/.local/bin/q"
  fi
  git -C "$up" add .local && git -C "$up" commit -qm 'q front' && git -C "$up" push -q origin HEAD:main
  git -C "$PUB" pull -q --ff-only
  mkdir -p "$rel"
  printf '#!/bin/sh\n[ -f "%s/.local/src/q/q" ] || { echo "q: no bash entry at %s/.local/src/q/q" >&2; exit 78; }\necho old q\n' "$PUB" "$PUB" >"$rel/q"
  chmod +x "$rel/q"
  cat >"$SANDBOX/bin/cargo" <<'STUB'
#!/bin/sh
mkdir -p "$CARGO_TARGET_DIR/release" && printf '#!/bin/sh\necho new q\n' >"$CARGO_TARGET_DIR/release/q" && chmod +x "$CARGO_TARGET_DIR/release/q"
STUB
  mkdir -p "$PUB/.git/hooks"
  printf '#!/bin/sh\necho "at the switch: $("$HOME/.local/bin/q" 2>&1)" >>"$NOTES_FIXTURE/calls.log"\n' >"$PUB/.git/hooks/post-merge"
  chmod +x "$SANDBOX/bin/cargo" "$PUB/.git/hooks/post-merge"
  git -C "$up" rm -q .local/src/q/q && git -C "$up" commit -qm 'q native, its bash entry deleted' && git -C "$up" push -q origin HEAD:main
  export SANDBOX PUB
}

@test "a merge that deletes a front's bash entry puts its native build in before the checkout switches, so no call exits 78 (ar-11572)" {
  gone_q tracked
  run "$HOME/.local/bin/q"
  assert_output 'old q'
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  [ ! -e "$PUB/.local/src/q/q" ]
  run grep '^at the switch' "$NOTES_FIXTURE/calls.log"
  assert_output 'at the switch: new q'
  run "$HOME/.local/bin/q"
  assert_output 'new q'
}

@test "a tool linked only from home whose bash entry a merge deletes is staged, so it too is native at the switch (ar-11572)" {
  gone_q
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  run grep '^at the switch' "$NOTES_FIXTURE/calls.log"
  assert_output 'at the switch: new q'
}

@test "a dead HEAD.lock a killed git left is removed, and the fast-forward lands (ar-11758)" {
  # razer-laptop, 2026-12-28: every pass said only "not fast-forwarded: Fast-forward" behind one.
  command -v fuser >/dev/null || skip 'no fuser'
  merge pub v2
  : >"$PUB/.git/HEAD.lock"
  touch -d '20 minutes ago' "$PUB/.git/HEAD.lock"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial "removed $PUB/.git/HEAD.lock, left at "
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  [ ! -e "$PUB/.git/HEAD.lock" ]
  assert_equal "$(cat "$PUB/f")" v2
}

@test "negative control: a held or young git lock stays, is named, and the merge writes nothing (ar-11758)" {
  command -v fuser >/dev/null || skip 'no fuser'
  local lk="$PUB/.git/HEAD.lock" fd
  merge pub v2
  exec {fd}>"$lk"
  touch -d '20 minutes ago' "$lk"
  run "$PULL" --now "$PUB"
  exec {fd}>&-
  assert_line --regexp "^~/\.dotfiles: not fast-forwarded, main stays at [0-9a-f]{8}: .*HEAD\.lock is held by a running process"
  [ -e "$lk" ]
  touch "$lk"
  run "$PULL" --now "$PUB"
  assert_line --regexp 'HEAD\.lock is under 10m old, so it stays$'
  [ -e "$lk" ]
  assert_equal "$(git -C "$PUB" status --porcelain)" ''
  assert_equal "$(cat "$PUB/f")" v1
}

@test "negative control: the index.lock of a commit waiting in its editor stays, though no process holds it (ar-11758)" {
  command -v fuser >/dev/null || skip 'no fuser'
  local lk="$PUB/.git/index.lock" job kept=0
  merge pub v2
  mkfifo "$SANDBOX/ready" "$SANDBOX/go"
  echo mine >>"$PUB/f"
  GIT_EDITOR="echo >'$SANDBOX/ready'; read _ <'$SANDBOX/go'; false" git -C "$PUB" commit -a >/dev/null 2>&1 3>&- &
  job=$!
  read -r _ <"$SANDBOX/ready" || true
  touch -d '20 minutes ago' "$lk"
  assert_equal "$(fuser "$lk" 2>/dev/null)" ''
  run "$PULL" --now "$PUB"
  [ ! -e "$lk" ] || kept=1
  echo >"$SANDBOX/go"
  wait "$job" || true
  assert_equal "$kept" 1
  assert_output --partial "index.lock stays while git runs in $PUB"
}

@test "a fast-forward git refuses for another reason names git's error, not its last progress line (ar-11758)" {
  local real
  real=$(command -v git)
  printf '#!/bin/sh\n[ "$3" = merge ] && printf "Updating a..b\\nfatal: boom\\nFast-forward\\n" >&2 && exit 128\nexec "%s" "$@"\n' "$real" >"$SANDBOX/bin/git"
  chmod +x "$SANDBOX/bin/git"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_line --regexp '^~/\.dotfiles: not fast-forwarded, main stays at [0-9a-f]{8}: fatal: boom$'
}

@test "an after round restarts a unit as soon as its own build ends, before the next crate builds, and once (ar-12217)" {
  rust_tool agent-web agent-web 500
  rust_tool hub hub 500
  unit agent-web active 1000
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --after-round
  assert_success
  assert_line '~: restarted agent-web.service on the new agent-web'
  assert_line '~: rebuilt hub (cargo build --release)'
  run grep -E 'systemctl --user restart agent-web\.service|--bin (agent-web|hub) ' "$NOTES_FIXTURE/calls.log"
  assert_equal "${#lines[@]}" 3
  assert_line --index 0 --partial '--bin agent-web '
  assert_line --index 1 'systemctl --user restart agent-web.service'
  assert_line --index 2 --partial '--bin hub '
}

@test "a merge a pass pulls while the after round builds one crate is in the round's next build (ar-12217)" {
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  rust_tool agent-web agent-web 500
  rust_tool hub hub 500
  touch "$SANDBOX/cargo.builds"
  # The agent-web build says it started, then waits for the merge to be pulled: the fifos are the events.
  mkfifo "$SANDBOX/after.started" "$SANDBOX/after.go"
  sed -i "2i case \" \$* \" in *' --bin agent-web '*) [ ! -p \"$SANDBOX/after.started\" ] || { echo >\"$SANDBOX/after.started\"; read -r _ <\"$SANDBOX/after.go\"; } ;; esac" "$SANDBOX/bin/cargo"
  "$PULL" --after-round >"$SANDBOX/after.out" 2>&1 &
  local round=$!
  read -r _ <"$SANDBOX/after.started"
  rm "$SANDBOX/after.started"
  merge pub v2
  git -C "$PUB" pull -q --ff-only
  echo >"$SANDBOX/after.go"
  wait "$round"
  run cat "$PUB/.local/src/target/release/agent-web"
  assert_output --partial 'built from f=v1 '
  run cat "$PUB/.local/src/target/release/hub"
  assert_output --partial 'built from f=v2 '
}

@test "a merge a pass pulls while an after build waits for its slot is in the binary it builds, and a move to a built key compiles nothing (ar-12618)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  rust_tool agent-web agent-web 500
  add_upstream pub tests/deploy-key-paths.txt $'crate .local/src/agent-web\ninput f'
  git -C "$PUB" pull -q --ff-only
  touch "$SANDBOX/cargo.builds"
  # Another build holds every job, so the after build's turn waits in its poll; its waiting line is the event
  # (turn_waits), and it is admitted at the poll after the test lets the held build go, once the merge is in.
  local waits
  mkfifo "$SANDBOX/waits" && exec {waits}<>"$SANDBOX/waits"
  turn_waits "$SANDBOX/waits"
  hold_build "$(build_dir)"
  "$PULL" --after-round >"$SANDBOX/after.out" 2>&1 {HELD}>&- &
  local round=$!
  read -r _ <&"$waits"
  merge pub v2
  git -C "$PUB" pull -q --ff-only
  exec {HELD}>&-
  wait "$round"
  run cat "$PUB/.local/src/target/release/agent-web"
  assert_output --partial 'built from f=v2 '
  # Negative control: built-key holds v2's key, so a move back to v2's Rust inputs during the next slot wait compiles nothing.
  merge pub v3
  git -C "$PUB" pull -q --ff-only
  : >"$NOTES_FIXTURE/calls.log"
  hold_build "$(build_dir)"
  "$PULL" --after-round >"$SANDBOX/after.out" 2>&1 {HELD}>&- &
  round=$!
  read -r _ <&"$waits"
  merge pub v2
  add_upstream pub docs/x.md note
  git -C "$PUB" pull -q --ff-only
  exec {HELD}>&-
  wait "$round"
  assert_not_called 'cargo build'
  # A build that fails after moving during its slot wait records the post-wait head in failed.
  touch "$SANDBOX/cargo.fail"
  merge pub v3
  git -C "$PUB" pull -q --ff-only
  hold_build "$(build_dir)"
  "$PULL" --after-round >"$SANDBOX/after.out" 2>&1 {HELD}>&- &
  round=$!
  read -r _ <&"$waits"
  merge pub v4
  git -C "$PUB" pull -q --ff-only
  exec {HELD}>&-
  wait "$round"
  assert_equal "$(awk '{print $1}' "$(build_dir)/after/failed")" "$(head_of "$PUB")"
  exec {waits}>&-
}

@test "a round builds the crate a running unit serves first, and again at a merge it pulled meanwhile before the next crate (ar-12448)" {
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  # hub sorts after agent-web, so the unit, not the order of the tools, puts it first.
  rust_tool agent-web agent-web 500
  rust_tool hub hub 500
  unit hub active 1000
  touch "$SANDBOX/cargo.builds"
  mkfifo "$SANDBOX/after.started" "$SANDBOX/after.go"
  sed -i "2i case \" \$* \" in *' --bin hub '*) [ ! -p \"$SANDBOX/after.started\" ] || { echo >\"$SANDBOX/after.started\"; read -r _ <\"$SANDBOX/after.go\"; } ;; esac" "$SANDBOX/bin/cargo"
  "$PULL" --after-round >"$SANDBOX/after.out" 2>&1 &
  local round=$!
  read -r _ <"$SANDBOX/after.started"
  rm "$SANDBOX/after.started"
  merge pub v2
  git -C "$PUB" pull -q --ff-only
  echo >"$SANDBOX/after.go"
  wait "$round"
  run cat "$PUB/.local/src/target/release/hub"
  assert_output --partial 'built from f=v2 '
  run cat "$PUB/.local/src/target/release/agent-web"
  assert_output --partial 'built from f=v2 '
  run grep -E -- '--bin (agent-web|hub) ' "$NOTES_FIXTURE/calls.log"
  assert_equal "${#lines[@]}" 3
  assert_line --index 0 --partial '--bin hub '
  assert_line --index 1 --partial '--bin hub '
  assert_line --index 2 --partial '--bin agent-web '
}

# preempted_round [served [names]] -> a round under after.lock (with names, --build's round of them) has built hub at v1 and compiles kblab when a pass pulls v2; with
# served, a tmux pane runs hub, else a process that is no pane's root (a one-shot run) does. Leaves the round's pid in $round (wait for its exit) and its output in $SANDBOX/after.out; the kblab build
# runs until stopped, or until the test lets it go.
preempted_round() {
  rust_tool hub hub 500
  rust_tool kblab kblab 500
  if [ -n "${1:-}" ]; then runs hub; else proc_runs hub >/dev/null; fi
  if [ -n "${2:-}" ]; then # --build names only tools the installer lists
    local up="$SANDBOX/pub-up" n
    mkdir -p "$up/.local/src/installation_scripts"
    for n in $2; do printf '%s:.local/src/%s\n' "$n" "$n"; done >"$up/.local/src/installation_scripts/local-rust-tools.list"
    git -C "$up" add .local && git -C "$up" commit -qm 'tools' && git -C "$up" push -q origin HEAD:main
    git -C "$PUB" pull -q --ff-only
  fi
  touch "$SANDBOX/cargo.builds"
  mkfifo "$SANDBOX/after.started" "$SANDBOX/after.go"
  sed -i "2i case \" \$* \" in *' --bin kblab '*) [ ! -p \"$SANDBOX/after.started\" ] || { echo >\"$SANDBOX/after.started\"; read -r _ <\"$SANDBOX/after.go\"; } ;; esac" "$SANDBOX/bin/cargo"
  mkdir -p "$XDG_CACHE_HOME/dotfiles-autopull"
  DOTFILES_AUTOPULL_BUILD_NAMES=${2:-} flock "$XDG_CACHE_HOME/dotfiles-autopull/after.lock" "$PULL" --after-round >"$SANDBOX/after.out" 2>&1 &
  round=$!
  read -r _ <"$SANDBOX/after.started"
  rm "$SANDBOX/after.started"
  merge pub v2
  run "$PULL" --now "$PUB"
}

# release_kblab -> the kblab build preempted_round holds goes on. The fifo is opened read-write, so the write never
# blocks when no build reads it (one the pass stopped).
release_kblab() { echo 1<>"$SANDBOX/after.go"; }

@test "a pass that moves the head stops a round's build of a crate nothing runs, so the served crate builds next (ar-12390)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  preempted_round served
  assert_success
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  release_kblab # a build the pass did not stop ends, so the test fails instead of waiting
  local rc=0
  wait "$round" || rc=$?
  assert_equal "$rc" 77
  run cat "$SANDBOX/after.out"
  assert_line '~: rebuilt hub (cargo build --release)'
  assert_line '~: the build of kblab gave way to the served crates at a newer head, and the next round finishes it'
  run grep -cF '~: the after build gave way to the served crates at a newer head' "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output 1
}

@test "a pass that moves the head lets a round's build go on when no unit or pane runs an after crate (ar-12390)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  preempted_round
  assert_success
  release_kblab
  local rc=0
  wait "$round" || rc=$?
  assert_equal "$rc" 0
  run cat "$SANDBOX/after.out"
  assert_line '~: rebuilt kblab (cargo build --release)'
  refute_output --partial 'gave way'
}

@test "a pass that moves the head lets --build's own round go on, though a pane runs a stale crate (ar-12390)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  command -v timeout >/dev/null 2>&1 || skip 'no timeout here'
  preempted_round served 'hub kblab'
  assert_success
  release_kblab
  local rc=0
  wait "$round" || rc=$?
  assert_equal "$rc" 0
  run cat "$SANDBOX/after.out"
  assert_line '~: rebuilt kblab (cargo build --release)'
  refute_output --partial 'gave way'
}

@test "an after build moves a home link off a member's old target before it restarts the unit, so the unit runs the new build (ar-12217)" {
  rust_tool hub-tui hub 500
  local old="$PUB/.local/src/hub-tui/target/release"
  rm "$PUB/.local/src/target/release/hub"
  mkdir -p "$old" && printf '#!/bin/sh\n' >"$old/hub" && chmod +x "$old/hub"
  ln -sfn "$old/hub" "$HOME/.local/bin/hub"
  unit hub active 1000
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --after-round
  assert_success
  run grep -E 'now runs the workspace build|restarted hub\.service' <<<"$output"
  assert_line --index 0 '~: hub now runs the workspace build (.local/src/target/release)'
  assert_line --index 1 '~: restarted hub.service on the new hub'
}
