#!/usr/bin/env bats
# base_functions.sh::build_local_rust_tools builds every local Rust tool the way dotfiles-autopull does
# (.local/lib/build-scope.sh): its own memory-capped scope, jobs capped by that budget, the OOM killer's
# first pick. fleet-node install runs it on a fleet node, where an unscoped build shares the user slice
# with the sessions and the kernel kills one of them (ctl-hel1 2026-12-17 21:15, ar-10035). Stubs only:
# no real cargo, systemd-run or choom runs. ~/.dotfiles is this checkout's files with no .git, the image
# snapshot the installer builds in place; in a git checkout it hands every build to dotfiles-autopull.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  source "$REPO_ROOT/.local/src/installation_scripts/base_functions.sh"
  HOME="$BATS_TEST_TMPDIR/home"
  BIN="$BATS_TEST_TMPDIR/bin"
  XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR/run"
  # The agent_cpus drop-ins build_cpus reads: a fixture dir, never the runner's /etc/systemd/user.
  FLEET_CAP_DROPIN_DIR="$BATS_TEST_TMPDIR/systemd-user"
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
  unset BUILD_SCOPE_OK BUILD_PIN_OK
}

stub() {
  printf '#!/bin/sh\n%s\n' "$2" >"$BIN/$1"
  chmod +x "$BIN/$1"
}

@test "an installer build runs in its own scope with a MemoryMax, jobs capped by it, as the OOM killer's first pick (ar-10035)" {
  # 8 CPUs would give 4 jobs; 6000 MiB of budget holds 2 jobs of BUILD_JOB_MB (2800).
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run build_local_rust_tools timebox
  assert_success
  run grep -c '^systemd-run --user --scope --quiet --collect -p MemoryMax=6000M -p MemorySwapMax=0 .*choom -n 1000 -- cargo build --release$' "$LOG"
  assert_output 1
  run grep '^cargo ' "$LOG"
  assert_output 'cargo build --release jobs=2 nice=19'
  [ -L "$HOME/.local/bin/timebox" ] || fail 'the built tool was not linked'
}

# dropin <unit> <cpus>: the agent-host-budget role's 50-agent-cpus.conf drop-in for <unit>, holding <cpus>
dropin() {
  mkdir -p "$FLEET_CAP_DROPIN_DIR/$1.d"
  printf '[Slice]\nAllowedCPUs=%s\n' "$2" >"$FLEET_CAP_DROPIN_DIR/$1.d/50-agent-cpus.conf"
}

@test "build_jobs is half the CPUs, capped by the memory budget and never 0 (ar-11107)" {
  source "$REPO_ROOT/.local/lib/build-scope.sh"
  PATH="$BIN:$PATH"
  DOTFILES_AUTOPULL_BUILD_MEM_MB=64000 run build_jobs
  assert_output 4
  DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run build_jobs
  assert_output 2
  DOTFILES_AUTOPULL_BUILD_MEM_MB=1000 run build_jobs
  assert_output 1
}

@test "a build's scope is held to the host's agent_cpus, its jobs half of that set (ar-10762)" {
  dropin app-agentctl.slice 2-3
  dropin agent-web.service 2-3
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run build_local_rust_tools timebox
  assert_success
  run grep -c '^systemd-run --user --scope --quiet --collect -p MemoryMax=6000M -p MemorySwapMax=0 -p AllowedCPUs=2-3 choom ' "$LOG"
  assert_output 1
  # 8 CPUs and 6000 MiB would give 2 jobs; the 2 CPUs of agent_cpus give 1.
  run grep -c '^cargo build --release jobs=1 nice=19$' "$LOG"
  assert_output 1
  # DOTFILES_AUTOPULL_BUILD_CPUS wins over the drop-ins, a list with a space included.
  : >"$LOG"
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 DOTFILES_AUTOPULL_BUILD_CPUS='2-11 18-27' run build_local_rust_tools timebox
  run grep -c -- '-p AllowedCPUs=2-11 18-27 choom ' "$LOG"
  assert_output 1
}

@test "a user manager that refuses the CPU pin still builds in its scope, unpinned (ar-10762)" {
  dropin app-agentctl.slice 2-3
  stub systemd-run 'printf "systemd-run %s\n" "$*" >>"'"$LOG"'"; case " $* " in *" AllowedCPUs="*" true "*) exit 1 ;; *" true "*) exit 0 ;; esac
while :; do case "$1" in -p) shift 2 ;; --*) shift ;; *) break ;; esac; done; exec "$@"'
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run build_local_rust_tools timebox
  assert_success
  run grep -c '^systemd-run --user --scope --quiet --collect -p MemoryMax=6000M -p MemorySwapMax=0 choom ' "$LOG"
  assert_output 1
  run grep -c '^cargo build --release jobs=1 nice=19$' "$LOG"
  assert_output 1
}

@test "negative control: drop-ins that disagree, or none, leave the build on every CPU (ar-10762)" {
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run build_local_rust_tools timebox
  assert_success
  run grep -c 'AllowedCPUs' "$LOG"
  assert_output 0
  dropin app-agentctl.slice 2-3
  dropin agent-web.service 0-3
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run build_local_rust_tools timebox
  assert_success
  run grep -c 'AllowedCPUs' "$LOG"
  assert_output 0
  run grep -c '^cargo build --release jobs=2 nice=19$' "$LOG"
  assert_output 2
}

@test "a host whose user manager refuses the scope still builds, unscoped (ar-10035)" {
  stub systemd-run 'printf "systemd-run %s\n" "$*" >>"'"$LOG"'"; exit 1'
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run build_local_rust_tools timebox
  assert_success
  run grep -c 'MemoryMax=' "$LOG"
  assert_output 0
  run grep -c '^cargo build --release jobs=2 nice=19$' "$LOG"
  assert_output 1
}

@test "an installer build holds the host's one build slot, so two installs and autopull never build at once (ar-10550)" {
  command -v flock >/dev/null || skip 'no flock'
  export XDG_CACHE_HOME="$HOME/.cache"
  slot="$XDG_CACHE_HOME/dotfiles-autopull/build/build.lock"
  # -E 9: a held lock exits 9, so a missing lock file (another exit) cannot read as held.
  stub cargo 'flock -n -E 9 "'"$slot"'" true; echo "slot rc=$?" >>"'"$LOG"'"'
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run build_local_rust_tools timebox
  assert_success
  run grep '^slot ' "$LOG"
  assert_output 'slot rc=9'
  # Released once the build's subshell exits.
  flock -n "$slot" true || fail 'the slot stayed held after the build'
}

@test "with FLEET_PREBUILT_TOOLS a tool whose binary is in place is linked and not built; one without is built (ar-10569)" {
  rm "$HOME/.dotfiles/.local"
  mkdir -p "$HOME/.dotfiles/.local/src/timebox/target/release" "$HOME/.dotfiles/.local/src/agent-panel" "$HOME/.dotfiles/.local/lib" "$HOME/.dotfiles/.local/bin"
  cp "$REPO_ROOT/.local/lib/"{build-scope,crate-links}.sh "$HOME/.dotfiles/.local/lib/"
  printf '#!/bin/sh\n' >"$HOME/.dotfiles/.local/src/timebox/target/release/timebox"
  chmod +x "$HOME/.dotfiles/.local/src/timebox/target/release/timebox"
  PATH="$BIN:$PATH" FLEET_PREBUILT_TOOLS=1 DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run build_local_rust_tools timebox agent-panel
  assert_success
  [ "$(readlink "$HOME/.local/bin/timebox")" = "$HOME/.dotfiles/.local/src/timebox/target/release/timebox" ]
  run grep -c '^cargo ' "$LOG"
  assert_output 1
  # Negative control: unset, the binary in place is built over like any other.
  : >"$LOG"
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run build_local_rust_tools timebox
  run grep -c '^cargo ' "$LOG"
  assert_output 1
}

@test "in a git checkout dotfiles-autopull builds the tools in its own tree and the installer only links them (hc-2333)" {
  rm "$HOME/.dotfiles/.local"
  local d="$HOME/.dotfiles/.local"
  mkdir -p "$HOME/.dotfiles/.git" "$d/lib" "$d/bin" "$d/src/timebox" "$d/src/agent-panel"
  cp "$REPO_ROOT/.local/lib/"{build-scope,crate-links}.sh "$d/lib/"
  ln -s ../src/fleet/target/release/agent-queue "$d/bin/agent-queue"
  # The stub builds timebox and the front, and fails agent-panel.
  cat >"$d/bin/dotfiles-autopull" <<STUB
echo "autopull \$*" >>"$LOG"
for t in timebox/target/release/timebox fleet/target/release/agent-queue; do
  mkdir -p "$d/src/\${t%/*}" && printf '#!/bin/sh\n' >"$d/src/\$t" && chmod +x "$d/src/\$t"
done
STUB
  PATH="$BIN:$PATH" run build_local_rust_tools timebox agent-panel agent-queue
  assert_success
  assert_output --partial 'agent-panel has no build'
  run cat "$LOG"
  assert_output 'autopull --build agent-panel timebox agent-queue'
  assert_equal "$(readlink "$HOME/.local/bin/timebox")" "$d/src/timebox/target/release/timebox"
  [ ! -L "$HOME/.local/bin/agent-panel" ] || fail 'a tool with no build was linked'
  [ ! -L "$HOME/.local/bin/agent-queue" ] || fail "stow's link was placed by the installer"
  # A build that did not end is said, and the binaries already there stay linked.
  echo 'exit 1' >"$d/bin/dotfiles-autopull"
  PATH="$BIN:$PATH" run build_local_rust_tools timebox
  assert_success
  assert_output --partial 'dotfiles-autopull --build did not end every build'
  [ -x "$HOME/.local/bin/timebox" ] || fail 'the old binary lost its link'
}
