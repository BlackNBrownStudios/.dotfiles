#!/usr/bin/env bats
# dotfiles-autopull, continued from dotfiles_autopull.bats: a pre-merge build cut by its budget holds the checkout,
# a tool no home linked, and the installer's builds (--build).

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
  assert_line --regexp '^~/\.dotfiles: the build of [0-9a-f]{8} ran out of its budget, so main stays at [0-9a-f]{8} and the next pass resumes it$'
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
  assert_line '~/.dotfiles: the build ran out of its budget 3 passes in a row, so main moves without it'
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
  assert_line '~/.dotfiles: the build ran out of its budget and this host cannot detach the next pass, so main moves without it'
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

# build_fixture -> a staged crate (fleet's agent-queue) and two after crates (agent-web, hub), all linked, the
# installer listing the two, and a cargo that logs the lock it runs under
build_fixture() {
  rust_tool fleet agent-queue 500 front
  rust_tool agent-web agent-web 500
  rust_tool hub-tui hub 500
  local up="$SANDBOX/pub-up"
  mkdir -p "$up/.local/src/installation_scripts"
  printf 'local_rust_tools() { printf "%%s\\n" agent-web:.local/src/agent-web hub:.local/src/hub-tui; }\n' \
    >"$up/.local/src/installation_scripts/base_functions.sh"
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
  run cat "$PUB/.local/src/fleet/target/release/agent-queue" "$PUB/.local/src/agent-web/target/release/agent-web"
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
  refute_line --partial 'rebuilt'
}

@test "--build names a failed build and keeps the binary on disk (hc-2333)" {
  command -v flock >/dev/null || skip 'no flock'
  build_fixture
  echo old >"$PUB/.local/src/fleet/target/release/agent-queue"
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --build agent-queue
  assert_success
  assert_line --partial 'cargo build of agent-queue failed (exit 101), the binary on disk stays'
  assert_equal "$(cat "$PUB/.local/src/fleet/target/release/agent-queue")" old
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

@test "a full round whose served stamp cannot be written still ends (hc-2333)" {
  command -v flock >/dev/null || skip 'no flock'
  build_fixture
  # A directory in the stamp's place: nothing reads back from it.
  mkdir -p "$XDG_CACHE_HOME/dotfiles-autopull/after-served"
  run timeout 60 "$PULL" --now "$PUB"
  assert_success
}

@test "a pass's request no full round served gets one after a --build round, which builds only its names (hc-2333)" {
  command -v flock >/dev/null || skip 'no flock'
  build_fixture
  # A pass asked, and --build took the after lock before that pass's round could.
  local c="$XDG_CACHE_HOME/dotfiles-autopull"
  mkdir -p "$c"
  date +%s%N >"$c/after-asked"
  run "$PULL" --build agent-web
  assert_success
  assert_line '~: rebuilt hub (cargo build --release)'
  # Served, it is not built for again.
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --build agent-web
  assert_success
  assert_called 'src/.local/src/agent-web'
  assert_not_called 'src/.local/src/hub-tui'
}
