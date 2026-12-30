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
  load '../helpers/installer_stub'
  load '../helpers/slice'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  source "$REPO_ROOT/.local/src/installation_scripts/base_functions.sh"
  HOME="$BATS_TEST_TMPDIR/home"
  # Its own tickets: the suite shares one XDG_CACHE_HOME, and a build another test runs beside this one takes its room.
  export DOTFILES_AUTOPULL_BUILD_DIR="$BATS_TEST_TMPDIR/build"
  BIN="$BATS_TEST_TMPDIR/bin"
  XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR/run"
  # The agent_cpus drop-ins build_cpus reads: a fixture dir, never the runner's /etc/systemd/user.
  FLEET_CAP_DROPIN_DIR="$BATS_TEST_TMPDIR/systemd-user"
  # The user slice build-scope.sh reads: none here, never the runner's, whose room a build would be capped to (as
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
  unset BUILD_SCOPE_OK BUILD_PIN_OK DOTFILES_AUTOPULL_BUILD_MEM_MB
}

@test "an installer build runs in its own scope with a MemoryMax, jobs capped by it, as the OOM killer's first pick (ar-10035)" {
  # 8 CPUs would give 4 jobs; 6500 MiB of budget holds 2 jobs of BUILD_JOB_MB (3211).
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

@test "build_jobs is half the CPUs, capped by the memory budget and never 0 (ar-11107)" {
  source "$REPO_ROOT/.local/lib/build-scope.sh"
  PATH="$BIN:$PATH"
  DOTFILES_AUTOPULL_BUILD_MEM_MB=65000 run build_jobs
  assert_output 4
  DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_jobs
  assert_output 2
  DOTFILES_AUTOPULL_BUILD_MEM_MB=1000 run build_jobs
  assert_output 1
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

@test "a build's budget is half the user slice's limit when that is under half of MemTotal (ar-11029)" {
  source "$REPO_ROOT/.local/lib/build-scope.sh"
  local ram
  ram=$(awk '/^MemTotal:/ {print int($2 / 2048)}' /proc/meminfo)
  slice_fixture "$BATS_TEST_TMPDIR/cg" 1000 0
  run build_mem_mb
  assert_output 500
  # The budget is read in the build's turn, never before it.
  run build_argv '' true
  assert_failure
  assert_output --partial 'take build_slot first'
  BUILD_SLOT="$BATS_TEST_TMPDIR/build.lock"
  # A step that compiles nothing fits its 1024 MiB in the 2175 of room, and its scope holds that, never the half (hc-2392).
  scoped() { build_slot 0 "$BUILD_LIGHT_MB" && PATH="$BIN:$PATH" build_argv '' true && echo "${BUILD_ARGV[*]}"; }
  run scoped
  assert_success
  assert_output --partial " -p MemoryMax=${BUILD_LIGHT_MB}M "
  # Negative controls: a slice with no limit, one looser than the RAM, and a budget set by hand.
  slice_fixture "$BATS_TEST_TMPDIR/cg" max 0
  run build_mem_mb
  assert_output "$ram"
  slice_fixture "$BATS_TEST_TMPDIR/cg" $((ram * 4)) 0
  run build_mem_mb
  assert_output "$ram"
  slice_fixture "$BATS_TEST_TMPDIR/cg" 1000 0
  DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_mem_mb
  assert_output 6500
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

@test "a build never starts in a scope under its measured peak: hp-victus's 6 GiB slice, whose half is under BUILD_NEED_MB (hc-2392)" {
  source "$REPO_ROOT/.local/lib/build-scope.sh"
  BUILD_SLOT="$BATS_TEST_TMPDIR/build.lock"
  # Half of 6144 is 3072, where rustc was killed seven times on 2026-12-28; the need is never cut to it.
  slice_fixture "$BATS_TEST_TMPDIR/cg" 6144 0
  local ram half=3072
  ram=$(awk '/^MemTotal:/ {print int($2 / 2048)}' /proc/meminfo)
  [ "$ram" -ge "$half" ] || half=$ram
  run build_mem_mb
  assert_output "$half"
  [ 3072 -lt "$BUILD_NEED_MB" ] || fail "BUILD_NEED_MB $BUILD_NEED_MB is no longer over half the slice"
  # Room is 6144 - 768 - (used - 1500) - 200 = 6676 - used. One MiB short of the need: no scope starts, and it says why.
  slice_fixture "$BATS_TEST_TMPDIR/cg" 6144 $((6676 - BUILD_NEED_MB + 1))
  sleep() { SECONDS=$((SECONDS + 3600)); } # the wait's clock moves, not the test's
  PATH="$BIN:$PATH" run build_local_rust_tools timebox
  assert_success
  assert_output --partial "waiting for memory: a build needs ${BUILD_NEED_MB} MiB and the user slice has $((BUILD_NEED_MB - 1)) MiB of room"
  assert_output --partial 'the user slice had no room for a build past 3600s: timebox and the tools after it not built'
  [ ! -e "$LOG" ] || fail "a build ran in a scope under its peak: $(cat "$LOG")"
  # Room at the measured peak exactly: the scope starts, held to the need, not the 3072 half.
  slice_fixture "$BATS_TEST_TMPDIR/cg" 6144 $((6676 - BUILD_NEED_MB))
  PATH="$BIN:$PATH" run build_local_rust_tools timebox
  assert_success
  run grep -c -- "^systemd-run --user --scope --expand-environment=no --quiet --collect -p MemoryMax=${BUILD_NEED_MB}M .*cargo build --release --bin timebox\$" "$LOG"
  assert_output 1
}

@test "a build waits for room in the user slice, starts when a session frees it, and gives up at its limit (ar-11029)" {
  source "$REPO_ROOT/.local/lib/build-scope.sh"
  BUILD_SLOT="$BATS_TEST_TMPDIR/build.lock"
  # 6.5 GiB of sessions in the 9 GiB slice, as at the 07:54 kill: 9216 - 1152 - 6656 - 200 = 1208 MiB, under what a build needs.
  slice_fixture "$BATS_TEST_TMPDIR/cg" 9216 8156
  run build_slot 0
  assert_failure 76
  assert_output 'waiting for memory: a build needs 3532 MiB and the user slice has 1208 MiB of room'
  # A step that compiles nothing needs less, and starts in the same room.
  run build_slot 0 "$BUILD_LIGHT_MB"
  assert_success
  # The wait's own sleep is where the session ends, so the test waits on no clock.
  # The admission lock is free by then, so a build that fits is never held back by one waiting for memory.
  sleep() { ! command -v flock >/dev/null || flock -n "$BUILD_SLOT" echo slept; slice_fixture "$BATS_TEST_TMPDIR/cg" 9216 5800; }
  after() { build_slot 600 && build_mem_mb; }
  DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run after
  assert_success
  assert_output $'waiting for memory: a build needs 3532 MiB and the user slice has 1208 MiB of room\nslept\n3564'
  # Negative control: with no limit on the slice a build never waits.
  slice_fixture "$BATS_TEST_TMPDIR/cg" max 8156
  DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run after
  assert_output 6500
}

@test "while the deploy holds its claim and runs no build, another build leaves it room and a job, and the deploy builds first (ar-11632, ar-12259)" {
  command -v flock >/dev/null || skip 'no flock'
  source "$REPO_ROOT/.local/lib/build-scope.sh"
  BUILD_SLOT="$BATS_TEST_TMPDIR/build/build.lock" BUILD_FIRST="$BATS_TEST_TMPDIR/build/build.first"
  mkdir -p "$BATS_TEST_TMPDIR/build"
  # Room for one build: 9216 - 1152 - (5000 - 1500) - 200 = 4364 MiB.
  slice_fixture "$BATS_TEST_TMPDIR/cg" 9216 5000
  build_first
  # Any other build leaves the deploy its room while the deploy holds its claim and has not started.
  PATH="$BIN:$PATH" BUILD_FIRST_HELD='' run build_slot 0
  assert_failure 76
  assert_output "waiting for memory: a build needs 3532 MiB and the user slice has 832 MiB of room, the deploy's build goes first"
  # The deploy takes its turn at once, with half the build jobs (the nproc stub's 8).
  deploy() { build_slot 0 && echo "jobs=$BUILD_SLOT_JOBS"; }
  PATH="$BIN:$PATH" run deploy
  assert_success
  assert_output 'jobs=4'
  # A claim it cannot read is no claim: the build takes its turn at once, never spinning on it.
  build_first_end
  build_first
  chmod 000 "$BUILD_FIRST"
  BUILD_FIRST_HELD='' run build_slot 0
  assert_success
  assert_output ''
  # Negative control: with no claim held, a build takes its turn and says nothing.
  build_first_end
  chmod 644 "$BUILD_FIRST"
  BUILD_FIRST_HELD='' run build_slot 0
  assert_success
  assert_output ''
}

@test "a waiting after build (next) goes after the deploy and ahead of every other build, older ones too, and keeps them its need and a job (ar-12119, ar-12259, ar-12390)" {
  command -v flock >/dev/null || skip 'no flock'
  source "$REPO_ROOT/.local/lib/build-scope.sh"
  T="$BATS_TEST_TMPDIR"
  BUILD_SLOT="$T/build/build.lock" BUILD_FIRST="$T/build/build.first"
  export PATH="$BIN:$PATH"
  slice_fixture "$T/cg" 9216 1000
  # A running build holds 7 of the nproc stub's 8 jobs, and the hub's build waits with its next mark.
  hold_build "$T/build" 7
  printf 'wait 1024 %s 1\n' $(($(date +%s) - 5)) >"$T/build/runs/hub"
  exec {HUB}>>"$T/build/runs/hub"
  flock "$HUB"
  BUILD_FIRST_HELD='' run build_slot 0
  assert_failure 75
  assert_output "waiting for a build job: 1 running builds hold the host's 8 build jobs, the hub's build goes first"
  # A next build younger than it waits on it too.
  BUILD_FIRST_HELD='' run build_slot 0 '' next
  assert_failure 75
  # The deploy never waits on it.
  BUILD_FIRST_HELD=1 run build_slot 0
  assert_success
  # It keeps its need too: with 2 jobs left, a build of the slice's whole room waits, and one that leaves it its 1024 MiB starts.
  printf 'run 0 %s 0 6 - 0\n' "$(date +%s)" >"$T/build/runs/held"
  local free
  free=$(build_free_mb)
  BUILD_FIRST_HELD='' run build_slot 0 "$((free - 1))"
  assert_failure 76
  assert_output "waiting for memory: a build needs $((free - 1)) MiB and the user slice has $((free - 1024)) MiB of room, the hub's build goes first"
  BUILD_FIRST_HELD='' run build_slot 0 "$((free - 1024))"
  assert_success
  # Once the hub's build has its turn, its ticket is gone and nothing is kept for it.
  exec {HUB}>&-
  BUILD_FIRST_HELD='' run build_slot 0 "$((free - 1))"
  assert_success
  # A test build waiting past BUILD_TURN_SECS is kept its need by a younger build, but not by a next one.
  printf 'wait 5002 %s 0\n' $(($(date +%s) - BUILD_TURN_SECS - 60)) >"$T/build/runs/old"
  exec {OLD}>>"$T/build/runs/old"
  flock "$OLD"
  BUILD_FIRST_HELD='' run build_slot 0 "$((free - 1))" next
  assert_success
  # Negative control: the same build without its next mark waits for the old one.
  BUILD_FIRST_HELD='' run build_slot 0 "$((free - 1))"
  assert_failure 76
  assert_output --partial "s goes first"
  exec {OLD}>&- {HELD}>&-
}

@test "two builds that fit run side by side and a third that does not waits, then starts when one ends (ar-12259)" {
  command -v flock >/dev/null || skip 'no flock'
  source "$REPO_ROOT/.local/lib/build-scope.sh"
  T="$BATS_TEST_TMPDIR"
  BUILD_SLOT="$T/build/build.lock"
  export DOTFILES_AUTOPULL_BUILD_MEM_MB=3532 PATH="$BIN:$PATH"
  # Room for two builds of 3532 MiB and not three: 9216 - 1152 - (1364 - 1500) - 200 = 8000.
  slice_fixture "$T/cg" 9216 1364
  mkfifo "$T/up1" "$T/up2" "$T/go1" "$T/go2"
  # Each build says it started, then holds its turn until the test lets it end.
  build() { build_slot 0 && echo "jobs=$BUILD_SLOT_JOBS" >"$T/up$1" && read -r _ <"$T/go$1"; }
  build 1 &
  one=$!
  read -r line <"$T/up1"
  assert_equal "$line" 'jobs=4'
  build 2 &
  two=$!
  read -r line <"$T/up2"
  # The second gets half of the 4 jobs the first left.
  assert_equal "$line" 'jobs=2'
  run build_slot 0
  assert_failure 76
  assert_output 'waiting for memory: a build needs 3532 MiB and the user slice has 936 MiB of room beside 7064 MiB promised to 2 running builds'
  # What a running build's scope already holds is no longer owed: at 3000 MiB each, 1064 are, and a third fits.
  local t
  for t in "$T"/build/runs/*; do
    read -r _ _ _ _ _ unit _ <"$t"
    mkdir -p "$(build_slice)/$unit.scope"
    echo $((3000 * 1048576)) >"$(build_slice)/$unit.scope/memory.current"
  done
  run build_slot 0
  assert_success
  rm -r "$(build_slice)"/build-*.scope
  # The first ends; its ticket goes with it, and a third takes its turn with half the 6 jobs left.
  echo >"$T/go1"
  wait "$one"
  third() { build_slot 0 && echo "jobs=$BUILD_SLOT_JOBS"; }
  run third
  assert_success
  assert_output 'jobs=3'
  echo >"$T/go2"
  wait "$two"
}

@test "on a slice with no limit the first build never waits and the next ones fit in MemAvailable beside its promise (ar-12259)" {
  command -v flock >/dev/null || skip 'no flock'
  source "$REPO_ROOT/.local/lib/build-scope.sh"
  T="$BATS_TEST_TMPDIR"
  BUILD_SLOT="$T/build/build.lock" BUILD_MEMINFO="$T/meminfo"
  export PATH="$BIN:$PATH"
  slice_fixture "$T/cg" max 0
  # 32 GiB of RAM, 8 GiB of it available: no build runs, so a build starts whatever MemAvailable says.
  printf 'MemTotal: %d kB\nMemAvailable: %d kB\n' $((32768 * 1024)) $((8192 * 1024)) >"$BUILD_MEMINFO"
  run build_slot 0
  assert_success
  # One build runs, promised 5000 MiB it does not hold yet: 8192 - 5000 = 3192 MiB, under the need.
  hold_build "$T/build" 1 5000
  run build_slot 0
  assert_failure 76
  assert_output 'waiting for memory: a build needs 3532 MiB and the user slice has 3192 MiB of room beside 5000 MiB promised to 1 running builds'
  # Negative control: with 16 GiB available it fits beside it.
  printf 'MemTotal: %d kB\nMemAvailable: %d kB\n' $((32768 * 1024)) $((16384 * 1024)) >"$BUILD_MEMINFO"
  run build_slot 0
  assert_success
  exec {HELD}>&-
}

@test "a holder of build.lock keeps no build out of the queue: the build polls, and takes its turn once the lock is free (ar-12259)" {
  command -v flock >/dev/null || skip 'no flock'
  source "$REPO_ROOT/.local/lib/build-scope.sh"
  T="$BATS_TEST_TMPDIR"
  BUILD_SLOT="$T/build/build.lock" BUILD_MEMINFO="$T/meminfo" BUILD_LOCK_SECS=1
  export PATH="$BIN:$PATH"
  slice_fixture "$T/cg" max 0
  mkdir -p "$T/build"
  # A build on the code before tickets holds build.lock for its whole run.
  exec {LOCK}>>"$BUILD_SLOT"
  flock "$LOCK"
  run build_slot 0
  assert_failure 75
  assert_output 'waiting for a build job: other builds were being admitted'
  run ls -A "$T/build/runs"
  assert_output ''
  # Negative control: with the lock free the same build starts.
  exec {LOCK}>&-
  run build_slot 0
  assert_success
}

@test "the build-scope program runs the command, and says why on stdout when the slice has no room for it" {
  # A slot of its own: a wait of 0s fails on the suite's, which another file's build may hold.
  export DOTFILES_AUTOPULL_BUILD_DIR="$BATS_TEST_TMPDIR/build"
  slice_fixture "$BATS_TEST_TMPDIR/cg" 9216 8156
  PATH="$BIN:$PATH" run --separate-stderr "$REPO_ROOT/.local/bin/build-scope" 0 '' echo built
  assert_failure 76
  assert_output 'the user slice had no room for a build past 0s'
  slice_fixture "$BATS_TEST_TMPDIR/cg" 9216 1000
  PATH="$BIN:$PATH" run --separate-stderr "$REPO_ROOT/.local/bin/build-scope" 0 '' echo built
  assert_success
  assert_output built
}

@test "an install on a full slice waits for room once, then names the tools it did not build and goes on (ar-11029)" {
  slice_fixture "$BATS_TEST_TMPDIR/cg" 9216 8156
  # The wait's sleep moves the clock past its bound, so the test waits on none.
  sleep() { SECONDS=$((SECONDS + 3600)); }
  PATH="$BIN:$PATH" run build_local_rust_tools
  assert_success
  assert_equal "$(grep -c 'waiting for memory' <<<"$output")" 1
  assert_output --partial 'the user slice had no room for a build past 3600s: agent-panel and the tools after it not built'
  [ ! -e "$LOG" ] || fail "a build ran in a slice with no room: $(cat "$LOG")"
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
  mkdir -p "$HOME/.dotfiles/.local/src/timebox/target/release" "$HOME/.dotfiles/.local/src/agent-panel" "$HOME/.dotfiles/.local/lib" "$HOME/.dotfiles/.local/bin"
  cp "$REPO_ROOT/.local/lib/"{build-scope,crate-links}.sh "$HOME/.dotfiles/.local/lib/"
  printf '#!/bin/sh\n' >"$HOME/.dotfiles/.local/src/timebox/target/release/timebox"
  chmod +x "$HOME/.dotfiles/.local/src/timebox/target/release/timebox"
  PATH="$BIN:$PATH" FLEET_PREBUILT_TOOLS=1 DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox agent-panel
  assert_success
  [ "$(readlink "$HOME/.local/bin/timebox")" = "$HOME/.dotfiles/.local/src/timebox/target/release/timebox" ]
  run grep -c '^cargo ' "$LOG"
  assert_output 1
  # Negative control: unset, the binary in place is built over like any other.
  : >"$LOG"
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools timebox
  run grep -c '^cargo ' "$LOG"
  assert_output 1
}

@test "in a git checkout dotfiles-autopull builds the tools in its own tree and the installer only links them (hc-2333)" {
  rm "$HOME/.dotfiles/.local"
  local d="$HOME/.dotfiles/.local"
  mkdir -p "$HOME/.dotfiles/.git" "$d/lib" "$d/bin" "$d/src/timebox" "$d/src/agent-panel"
  cp "$REPO_ROOT/.local/lib/"{build-scope,crate-links}.sh "$d/lib/"
  ln -s ../src/target/release/agent-queue "$d/bin/agent-queue"
  # The stub builds timebox and the front, and fails agent-panel.
  cat >"$d/bin/dotfiles-autopull" <<STUB
echo "autopull \$*" >>"$LOG"
for t in timebox/target/release/timebox target/release/agent-queue; do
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

@test "an installer build of a workspace member's bin runs in that member's dir, so cargo selects that package alone; timebox builds at its own root (ar-10965)" {
  # From .local/src cargo selects every member: fleet's default `front` then lands in hub-core's build and fails it.
  stub cargo 'printf "cargo %s in %s\n" "$*" "$PWD" >>"'"$LOG"'"'
  PATH="$BIN:$PATH" DOTFILES_AUTOPULL_BUILD_MEM_MB=6500 run build_local_rust_tools hub timebox agent-queue
  assert_success
  run grep '^cargo ' "$LOG"
  assert_output "$(printf '%s\n' "cargo build --release --bin hub in $HOME/.dotfiles/.local/src/hub-tui" \
    "cargo build --release --bin timebox in $HOME/.dotfiles/.local/src/timebox" \
    "cargo build --release --bin agent-queue in $HOME/.dotfiles/.local/src/fleet")"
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
