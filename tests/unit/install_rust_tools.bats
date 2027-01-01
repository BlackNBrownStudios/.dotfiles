#!/usr/bin/env bats
# base_functions.sh::build_local_rust_tools builds every local Rust tool the way dotfiles-autopull does
# (`agent-core build run`): its own memory-capped scope, jobs capped by that budget, the OOM killer's
# first pick. fleet-node install runs it on a fleet node, where an unscoped build shares the user slice
# with the sessions and the kernel kills one of them (ctl-hel1 2026-12-17 21:15, ar-10035). Stubs only:
# no real cargo, systemd-run or choom runs. ~/.dotfiles is this checkout's files with no .git, the image
# snapshot the installer builds in place; in a git checkout it hands every build to dotfiles-autopull.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/installer_stub'
  load '../helpers/slice'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  source "$REPO_ROOT/.local/src/installation_scripts/base_functions.sh"
  HOME="$BATS_TEST_TMPDIR/home"
  # Its own tickets: the suite shares one XDG_CACHE_HOME, and a build another test runs beside this one takes its room.
  export DOTFILES_AUTOPULL_BUILD_DIR="$BATS_TEST_TMPDIR/build"
  BIN="$BATS_TEST_TMPDIR/bin"
  export XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR/run"
  # The agent_cpus drop-ins Host::cpus reads: a fixture dir, never the runner's /etc/systemd/user.
  export FLEET_CAP_DROPIN_DIR="$BATS_TEST_TMPDIR/systemd-user"
  # The user slice agent-core build reads: none here, never the runner's, whose room a build would be capped to (as
  # helpers/suite_home.bash does); slice_fixture sets one.
  export BUILD_CGROUP="$BATS_TEST_TMPDIR/no-cgroup"
  mkdir -p "$HOME" "$BIN" "$XDG_RUNTIME_DIR" "$FLEET_CAP_DROPIN_DIR"
  mkdir "$HOME/.dotfiles"
  ln -s "$REPO_ROOT/.local" "$HOME/.dotfiles/.local"
  LOG="$BATS_TEST_TMPDIR/calls"
  stub cargo 'printf "cargo %s jobs=%s nice=%s\n" "$*" "$CARGO_BUILD_JOBS" "$(nice)" >>"'"$LOG"'"'
  stub nproc 'echo 8'
  stub choom 'printf "choom %s\n" "$*" >>"'"$LOG"'"; shift 3; exec "$@"'
  stub systemd-run 'printf "systemd-run %s\n" "$*" >>"'"$LOG"'"; case " $* " in *" true "*) exit 0 ;; esac
while :; do case "$1" in -p) shift 2 ;; --*) shift ;; *) break ;; esac; done; exec "$@"'
  python3 -c 'import socket,sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$XDG_RUNTIME_DIR/bus"
  unset DOTFILES_AUTOPULL_BUILD_MEM_MB
  # Every build goes through the CI-built agent-core, and no test runs fleet-bootstrap to build it.
  export DOTFILES_AGENT_CORE="$REPO_ROOT/.local/bin/agent-core" FLEET_BOOTSTRAP_TRIED=1
}

@test "an installer build runs in its own scope with a MemoryMax, jobs capped by it, as the OOM killer's first pick (ar-10035)" {
  # 8 CPUs would give 4 jobs; 6500 MiB of budget holds 2 jobs of JOB_MB (3211, .local/src/fleet/src/build/mod.rs).
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox
  assert_success
  run grep -c '^systemd-run --user --scope --expand-environment=no --quiet --collect -p MemoryMax=6500M -p MemorySwapMax=0 .*choom -n 1000 -- cargo build --release --bin timebox$' "$LOG"
  assert_output 1
  run grep '^cargo ' "$LOG"
  assert_output 'cargo build --release --bin timebox jobs=2 nice=19'
  [ -L "$HOME/.local/bin/timebox" ] || fail 'the built tool was not linked'
}

# dropin <unit> <cpus>: the agent-host-budget role's 50-agent-cpus.conf drop-in for <unit>, holding <cpus>
dropin() {
  mkdir -p "$FLEET_CAP_DROPIN_DIR/$1.d"
  printf '[Slice]\nAllowedCPUs=%s\n' "$2" >"$FLEET_CAP_DROPIN_DIR/$1.d/50-agent-cpus.conf"
}

@test "a build's scope is held to the host's agent_cpus, its jobs half of that set (ar-10762)" {
  dropin app-agentctl.slice 2-3
  dropin agent-web.service 2-3
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox
  assert_success
  run grep -c '^systemd-run --user --scope --expand-environment=no --quiet --collect -p MemoryMax=6500M -p MemorySwapMax=0 -p AllowedCPUs=2-3 --unit=build-[0-9]*-[0-9]* choom ' "$LOG"
  assert_output 1
  # 8 CPUs and 6500 MiB would give 2 jobs; the 2 CPUs of agent_cpus give 1.
  run grep -c '^cargo build --release --bin timebox jobs=1 nice=19$' "$LOG"
  assert_output 1
  # DOTFILES_AUTOPULL_BUILD_CPUS wins over the drop-ins, a list with a space included.
  : >"$LOG"
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 DOTFILES_AUTOPULL_BUILD_CPUS='2-11 18-27' run build_local_rust_tools timebox
  run grep -c -- '-p AllowedCPUs=2-11 18-27 --unit=build-[0-9]*-[0-9]* choom ' "$LOG"
  assert_output 1
}

@test "a user manager that refuses the CPU pin still builds in its scope, unpinned (ar-10762)" {
  dropin app-agentctl.slice 2-3
  stub systemd-run 'printf "systemd-run %s\n" "$*" >>"'"$LOG"'"; case " $* " in *" AllowedCPUs="*" true "*) exit 1 ;; *" true "*) exit 0 ;; esac
while :; do case "$1" in -p) shift 2 ;; --*) shift ;; *) break ;; esac; done; exec "$@"'
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox
  assert_success
  run cat "$LOG"
  assert_line --regexp '^systemd-run --user --scope --expand-environment=no --quiet --collect -p MemoryMax=6500M -p MemorySwapMax=0 --unit=build-[0-9]+-[0-9]+ choom '
  assert_line 'cargo build --release --bin timebox jobs=1 nice=19'
}

@test "negative control: drop-ins that disagree, or none, leave the build on every CPU (ar-10762)" {
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox
  assert_success
  run grep -c 'AllowedCPUs' "$LOG"
  assert_output 0
  dropin app-agentctl.slice 2-3
  dropin agent-web.service 0-3
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox
  assert_success
  run grep -c 'AllowedCPUs' "$LOG"
  assert_output 0
  run grep -c '^cargo build --release --bin timebox jobs=2 nice=19$' "$LOG"
  assert_output 2
}

@test "a host whose user manager refuses the scope still builds, unscoped (ar-10035)" {
  stub systemd-run 'printf "systemd-run %s\n" "$*" >>"'"$LOG"'"; exit 1'
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox
  assert_success
  run grep -c 'MemoryMax=' "$LOG"
  assert_output 0
  run grep -c '^cargo build --release --bin timebox jobs=2 nice=19$' "$LOG"
  assert_output 1
}

@test "an installer build is held to the room the user slice has once it takes its turn (ar-11029)" {
  # hp-victus's 9216 MiB with 5800 used: 9216 - 1152 - 4300 - 200 = 3564, under the 6500 a build may ask for.
  slice_fixture "$BATS_TEST_TMPDIR/cg" 9216 5800
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox
  assert_success
  run grep -c -- '-p MemoryMax=3564M .*cargo build --release --bin timebox$' "$LOG"
  assert_output 1
  run grep '^cargo ' "$LOG"
  assert_output 'cargo build --release --bin timebox jobs=1 nice=19'
}

@test "an install on a full slice waits for room once, then names the tools it did not build and goes on (ar-11029)" {
  # An agent-core whose build found no room past its wait (76); the wait itself: .local/src/fleet/src/build/tests.rs.
  stub agent-core 'echo "agent-core $*" >>"'"$LOG"'"; case $2 in run) echo "waiting for memory: stub" >&2; exit 76 ;; why) echo "the user slice had no room for a build" ;; esac'
  PATH="$BIN:$PATH" DOTFILES_AGENT_CORE="$BIN/agent-core" run build_local_rust_tools
  assert_success
  assert_equal "$(grep -c 'waiting for memory' <<<"$output")" 1
  assert_output --partial 'the user slice had no room for a build past its wait: agent-panel and the tools after it not built'
  run grep -c '^agent-core build run ' "$LOG"
  assert_output 1
  # Negative control: a build that fails for any other reason leaves the next tools their turn.
  : >"$LOG"
  stub agent-core 'echo "agent-core $*" >>"'"$LOG"'"; exit 101'
  PATH="$BIN:$PATH" DOTFILES_AGENT_CORE="$BIN/agent-core" run build_local_rust_tools timebox agent-panel
  assert_success
  run grep -c '^agent-core build run ' "$LOG"
  assert_output 2
}

@test "an installer build holds its ticket in the host's build admission while it builds, and lets it go after (ar-10550)" {
  command -v flock >/dev/null || skip 'no flock'
  unset DOTFILES_AUTOPULL_BUILD_DIR # the default place, where every build of the host looks
  export XDG_CACHE_HOME="$HOME/.cache"
  runs="$XDG_CACHE_HOME/dotfiles-autopull/build/runs"
  # -E 9: a held ticket exits 9, so a missing one (another exit) cannot read as held.
  stub cargo 'for t in "'"$runs"'"/*; do flock -n -E 9 "$t" true; echo "ticket rc=$? $(cut -d" " -f1 "$t")"; done >>"'"$LOG"'"'
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox
  assert_success
  run grep '^ticket ' "$LOG"
  assert_output 'ticket rc=9 run'
  # Let go once the build's subshell exits.
  local t
  for t in "$runs"/*; do [ ! -e "$t" ] || flock -n "$t" true || fail 'the ticket stayed held after the build'; done
}

@test "with FLEET_PREBUILT_TOOLS a tool whose binary is in place is linked and not built; one without is built (ar-10569)" {
  rm "$HOME/.dotfiles/.local"
  mkdir -p "$HOME/.dotfiles/.local/src/target/release" "$HOME/.dotfiles/.local/src/timebox" "$HOME/.dotfiles/.local/src/agent-panel" "$HOME/.dotfiles/.local/lib" "$HOME/.dotfiles/.local/bin"
  cp "$REPO_ROOT/.local/lib/crate-links.sh" "$HOME/.dotfiles/.local/lib/"
  printf '#!/bin/sh\n' >"$HOME/.dotfiles/.local/src/target/release/timebox"
  chmod +x "$HOME/.dotfiles/.local/src/target/release/timebox"
  PATH="$BIN:$PATH" FLEET_PREBUILT_TOOLS=1 DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox agent-panel
  assert_success
  [ "$(readlink "$HOME/.local/bin/timebox")" = "$HOME/.dotfiles/.local/src/target/release/timebox" ]
  run grep -c '^cargo ' "$LOG"
  assert_output 1
  # Negative control: unset, the binary in place is built over like any other.
  : >"$LOG"
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox
  run grep -c '^cargo ' "$LOG"
  assert_output 1
}

@test "prebuilt tools are linked where agent-core is not built, and only a tool that needs a build is left out (ar-12986)" {
  rm "$HOME/.dotfiles/.local"
  local d="$HOME/.dotfiles/.local"
  mkdir -p "$d/src/target/release" "$d/src/timebox" "$d/src/agent-panel" "$d/lib"
  cp "$REPO_ROOT/.local/lib/crate-links.sh" "$d/lib/"
  printf '#!/bin/sh\n' >"$d/src/target/release/timebox"
  chmod +x "$d/src/target/release/timebox"
  export DOTFILES_AGENT_CORE="$BATS_TEST_TMPDIR/none"
  PATH="$BIN:$PATH" FLEET_PREBUILT_TOOLS=1 run build_local_rust_tools timebox agent-panel
  assert_success
  assert_output --partial 'agent-core is not built'
  assert_equal "$(readlink "$HOME/.local/bin/timebox")" "$d/src/target/release/timebox"
  [ ! -L "$HOME/.local/bin/agent-panel" ] || fail 'a tool with no build was linked'
  # Negative control: with every asked tool prebuilt, agent-core is not asked for.
  PATH="$BIN:$PATH" FLEET_PREBUILT_TOOLS=1 run build_local_rust_tools timebox
  assert_success
  refute_output --partial 'agent-core is not built'
}

@test "in a git checkout dotfiles-autopull builds the tools in its own tree and the installer only links them (hc-2333)" {
  rm "$HOME/.dotfiles/.local"
  local d="$HOME/.dotfiles/.local"
  mkdir -p "$HOME/.dotfiles/.git" "$d/lib" "$d/bin" "$d/src/timebox" "$d/src/agent-panel"
  cp "$REPO_ROOT/.local/lib/crate-links.sh" "$d/lib/"
  ln -s ../src/target/release/agent-queue "$d/bin/agent-queue"
  # The stub builds timebox and the front, and fails agent-panel.
  cat >"$d/bin/dotfiles-autopull" <<STUB
echo "autopull \$*" >>"$LOG"
for t in target/release/timebox target/release/agent-queue; do
  mkdir -p "$d/src/\${t%/*}" && printf '#!/bin/sh\n' >"$d/src/\$t" && chmod +x "$d/src/\$t"
done
STUB
  PATH="$BIN:$PATH" run build_local_rust_tools timebox agent-panel agent-queue
  assert_success
  assert_output --partial 'agent-panel has no build'
  run cat "$LOG"
  assert_output 'autopull --build agent-panel timebox agent-queue'
  assert_equal "$(readlink "$HOME/.local/bin/timebox")" "$d/src/target/release/timebox"
  [ ! -L "$HOME/.local/bin/agent-panel" ] || fail 'a tool with no build was linked'
  [ ! -L "$HOME/.local/bin/agent-queue" ] || fail "stow's link was placed by the installer"
  # A build that did not end is said, and the binaries already there stay linked.
  echo 'exit 1' >"$d/bin/dotfiles-autopull"
  PATH="$BIN:$PATH" run build_local_rust_tools timebox
  assert_success
  assert_output --partial 'dotfiles-autopull --build did not end every build'
  [ -x "$HOME/.local/bin/timebox" ] || fail 'the old binary lost its link'
}

@test "an installer build of a workspace member's bin runs in that member's dir, so cargo selects that package alone (ar-10965, timebox a member since ar-12375)" {
  # From .local/src cargo selects every member: fleet's default `front` then lands in hub-core's build and fails it.
  stub cargo 'printf "cargo %s in %s\n" "$*" "$PWD" >>"'"$LOG"'"'
  # agent-web-exit is a verb link into fleet-checks: it builds the binary it names, never a bin of its own name.
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools hub timebox agent-queue agent-web-exit
  assert_success
  run grep '^cargo ' "$LOG"
  assert_output "$(printf '%s\n' "cargo build --release --bin hub in $HOME/.dotfiles/.local/src/hub-tui" \
    "cargo build --release --bin timebox in $HOME/.dotfiles/.local/src/timebox" \
    "cargo build --release --bin agent-queue in $HOME/.dotfiles/.local/src/fleet" \
    "cargo build --release --bin fleet-checks in $HOME/.dotfiles/.local/src/fleet")"
}

@test "local_rust_tools names each tool's own crate dir, never the workspace root the fleet-worker install key would hash whole (ar-10965)" {
  source "$REPO_ROOT/.local/lib/crate-links.sh"
  local entry name dir n=0
  while IFS= read -r entry; do
    name=${entry%%:*} dir=${entry#*:}
    [ -f "$REPO_ROOT/$dir/Cargo.toml" ] && [ "$dir" != .local/src ] || fail "$name lists $dir, not its crate"
    # The dir a build runs in is the listed one, whichever crate declares the bin.
    [ "$(bin_build_dir "$REPO_ROOT" "$REPO_ROOT/$dir" "$name")" = "$REPO_ROOT/$dir" ] || fail "$dir does not declare $name"
    n=$((n + 1))
  done < <(local_rust_tools)
  [ "$n" -gt 0 ]
}

@test "crate_target takes any crate's release build under .local, and nothing else (ar-11431)" {
  source "$REPO_ROOT/.local/lib/crate-links.sh"
  local t
  for t in ../src/target/release/q ../src/fleet/target/release/q ../rust/target/release/q; do
    crate_target "$t" || fail "$t is no crate link"
  done
  for t in ../src/tmux/tags.sh ../../elsewhere/target/release/q ../src/target/debug/q /x/src/target/release/q; do
    ! crate_target "$t" || fail "$t is a crate link"
  done
}
