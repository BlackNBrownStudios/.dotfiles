# shellcheck shell=bash
# build-scope.sh - how a cargo build of a local Rust tool runs on a host it shares with sessions and lanes:
# in its own transient scope with a MemoryMax, at most as many jobs as that budget holds, as the OOM
# killer's first pick, at nice 19 and in the idle IO class. The one home for it: dotfiles-autopull's
# building(), which the installer's build_local_rust_tools() also builds through in a git checkout
# (fleet-node install, home-config's fleet-worker play), that function's own builds in one without, and
# pre-push's rust gate, so none can fill the user slice and get a bystander killed.
# Why: a build in the caller's session scope shares the slice's MemoryMax with every session, and the
# kernel kills by score, not by who filled it: agent-web's rustc at 2.8 GB and 1.9 GB filled ctl-hel1's
# 6 GB user@1000 and the kernel killed hub (2026-12-17 21:15, hc-2246, ar-10035).
# Sourcing it has no side effects; bash only (BUILD_ARGV and IDLE_ARGV are arrays). `.local/bin/build-scope`
# is build_run as a program, for a caller that is not bash.

# What one parallel job of a release build holds at its peak, which caps the jobs by the build's memory budget
# (build_mem_mb). measured: one rustc held at most 3211 MiB in a one-job cold `cargo build --release -p fleet`
# (rustc 1.100.1, hp-victus's toolchain, on the workstation), 2026-12-29 (hc-2417). It was 3111 on razer's 1.99.1 a day earlier.
BUILD_JOB_MB=3211 # mechanism: a measured peak of one rustc, not an operator choice

# The room a release build waits for, and so the least its scope is capped at (build_admit, build_mem_mb):
# one job's peak and a tenth for file cache. dotfiles-autopull and the installer build release binaries only;
# agent-land's overlay gate builds agent-core in dev (`build-scope`), which peaks the same. measured: one rustc held
# 3164 MiB in a cold `cargo build --profile dev --bin agent-core`, the fleet crate 3102 (rustc 1.99.1, razer-laptop),
# beside 3111 for release on that toolchain, 2026-12-30 (ar-12445).
BUILD_NEED_MB=$((BUILD_JOB_MB + BUILD_JOB_MB / 10))

# What one rustc of a test build holds at its peak: a test build compiles the lib a second time with its tests and
# debuginfo, so the fleet crate peaks well above its release build. measured: 4548 MiB in a one-job cold
# `cargo test --lib --no-run -p fleet` (rustc 1.100.1, workstation), 2026-12-29 (hc-2417); 4105 with --release, 3675
# with line-tables-only debuginfo. Scopes of 3422 MiB on hp-victus killed it at 3384 MiB anon three times that day.
BUILD_TEST_JOB_MB=4548 # mechanism: a measured peak of one rustc, not an operator choice

# The room build-run waits for: it runs whatever a session or an ssh caller hands it, `cargo test` among them, so it
# needs the test peak and a tenth for file cache.
BUILD_TEST_NEED_MB=$((BUILD_TEST_JOB_MB + BUILD_TEST_JOB_MB / 10))

# What a step that compiles nothing needs: a cargo run with nothing to do, or autopull's cache warm-ups.
# measured: a cold `fleet-bench kept-step` held 498 MiB RSS on hp-victus, one run, so twice that; `claude-recall stats
# --warm` held 49 and a no-op `cargo build --release` 24 (2026-12-21, ar-11029).
BUILD_LIGHT_MB=1024 # mechanism: a measured peak, not an operator choice

# How often a waiting build_slot asks for its turn again, in seconds. A poll because no event says a build ended or
# a cgroup's memory fell (memory.events counts rises to a limit, a PSI trigger fires on stalls).
BUILD_ROOM_POLL=5 # mechanism: a few reads a minute, against builds of minutes

# How long one admission waits for build.lock, which each admission holds for an instant; past it the build polls
# again (a build on the code before tickets holds the lock for its whole run).
BUILD_LOCK_SECS=10 # mechanism: a guard on a stuck holder, far past an admission's instant

# How long a waiting build may be passed by younger builds that fit before each of them leaves it its need and a job
# (build_admit), so a stream of light builds never starves a heavy one.
BUILD_TURN_SECS=600 # mechanism: past a release build of one crate, so a pass is rare and its wait is bounded

# The longest build_slot waits for room when its caller gives no limit, so an install on a full slice ends.
# measured: hp-victus's sessions left no room for a job for 33 minutes at p99 and 46 at most, in 91 stretches of the
# 3.6 days sampled in the week to 2026-12-21 (ar-11029).
BUILD_ROOM_SECS=3600 # mechanism: past the longest stretch measured

BUILD_ROOM_MB='' # set by build_admit: the most this build may be promised, its share of the room the slice had
BUILD_ROOM_SHORT='' # set by build_admit: what kept the build waiting, said by build_slot when the reason changes
BUILD_ROOM_NEED='' # set by build_admit: the need it found room for, the least build_mem_mb gives the build
BUILD_SLOT_JOBS='' # set by build_admit: the build jobs this build was given, the most build_argv runs it with
BUILD_SLOT_HELD='' # set by build_slot in the (sub)shell admitted to build; build_argv refuses without it
BUILD_TICKET='' BUILD_UNIT='' # set by build_slot: its ticket in runs/ (held on fd 7) and the scope unit named after it

# build_slice -> the cgroup whose memory limit every session and build here shares: the login user's slice, or in a
# container its own cgroup; fails where neither has a limit. BUILD_CGROUP points it at another tree (tests).
build_slice() {
  local d m cg=${BUILD_CGROUP:-/sys/fs/cgroup}
  for d in "$cg/user.slice/user-$(id -u).slice" "$cg"; do
    { read -r m <"$d/memory.max"; } 2>/dev/null && [[ "$m" =~ ^[0-9]+$ ]] && { echo "$d"; return 0; }
  done
  return 1
}

# build_free_mb -> the room a build may fill in build_slice, in MiB, 0 when there is none; empty with no limit. Its
# limit less an eighth for what sessions grow by during a build, what the slice cannot give back, and the active
# file cache of its live units: a full slice evicts the binaries sessions run from and re-reads them, and that
# thrash is the pressure systemd-oomd kills on. Cache a finished build left belongs to no live unit and counts as room:
# on ctl-hel1 it was 1.4 of 6 GiB, which would hold every build back. An eighth was 1152 MiB of hp-victus's 9 GiB slice on 2026-12-21;
# it is 768 MiB of the 6 GiB slice read there on 2026-12-28 (memory.max 6442450944, hc-2392).
# measured: its sessions' p90 growth over 10 minutes was 1188 MiB in the 7 days to 2026-12-21 (ar-11029).
build_free_mb() {
  local d max cur live
  d=$(build_slice) && read -r max <"$d/memory.max" && read -r cur <"$d/memory.current" || return 0
  # user@<uid>.service holds the other units, so counting it too would count them twice
  live=$(find "$d" -mindepth 1 -type d \( -name '*.scope' -o -name '*.service' \) ! -name 'user@*' -prune -print 2>/dev/null |
    sed 's|$|/memory.stat|' | tr '\n' '\0' | xargs -0 cat 2>/dev/null | awk '$1 == "active_file" { n += $2 } END { printf "%.0f", n }')
  awk -v max="$max" -v cur="$cur" -v live="$live" '$1 ~ /^(active_file|inactive_file|slab_reclaimable)$/ { back += $2 }
    END { f = max - max / 8 - (cur - back) - live; printf "%d\n", (f < 0 ? 0 : f) / 1048576 }' "$d/memory.stat"
}

BUILD_MEMINFO=/proc/meminfo # the RAM a build's cap and an unlimited slice's room are read from; tests point it at a fixture

# build_mem_mb -> the memory a build may hold, in MiB: DOTFILES_AUTOPULL_BUILD_MEM_MB, else half of MemTotal or of
# build_slice's limit when that is less, raised to the need build_admit found room for and never more than its share
# of that room; empty where nothing gives a number (macOS), and the build then runs unbounded. Why the slice: half of hp-victus's
# 31 GiB let a build hold 15.5 GiB in a 9 GiB slice (ar-11029). Why the need: half of hp-victus's 6 GiB slice is
# 3072 MiB, under rustc's peak, and the kernel killed seven builds in that scope on 2026-12-28 (hc-2392); the promises
# build_admit counts, not the half, keep two builds from filling the slice.
build_mem_mb() {
  local m=${DOTFILES_AUTOPULL_BUILD_MEM_MB:-} d max
  case $m in '' | *[!0-9]* | 0)
    m=$(awk '/^MemTotal:/ {print int($2 / 2048)}' "$BUILD_MEMINFO" 2>/dev/null)
    if d=$(build_slice) && read -r max <"$d/memory.max"; then
      max=$((max / 2097152))
      [ -n "$m" ] && [ "$m" -le "$max" ] || m=$max
    fi ;;
  esac
  case $m in *[!0-9]*) m='' ;; esac
  [ -z "$m" ] || [ -z "$BUILD_ROOM_NEED" ] || [ "$m" -ge "$BUILD_ROOM_NEED" ] || m=$BUILD_ROOM_NEED
  [ -z "$BUILD_ROOM_MB" ] || [ "$m" -le "$BUILD_ROOM_MB" ] || m=$BUILD_ROOM_MB
  echo "$m"
}

# build_cpus -> the CPUs a build may use, as an AllowedCPUs list: DOTFILES_AUTOPULL_BUILD_CPUS, else the host's
# agent_cpus as home-config's agent-host-budget role deploys it (AllowedCPUs= in each
# $FLEET_CAP_DROPIN_DIR/<unit>.d/50-agent-cpus.conf, the drop-ins fleet-assess checks). Empty where no drop-in
# holds one, or they hold more than one (the role is mid-change), and the build then may use every CPU.
# Why: the build's scope runs in app.slice, outside every pinned agent unit, so an autopull --now build on
# ctl-hel1 ran rustc on CPUs 0-3, on the 2 kept for sshd and the OS, and the fleet read over 90% (12-17, 12-19, ar-10762).
build_cpus() {
  local c=${DOTFILES_AUTOPULL_BUILD_CPUS:-}
  [ -n "$c" ] || c=$(sed -n 's/^AllowedCPUs=//p' "${FLEET_CAP_DROPIN_DIR:-/etc/systemd/user}"/*.d/50-agent-cpus.conf 2>/dev/null | sort -u)
  # bounded: one cpu list such as 2-3 or 2-11,18-27; two values (a newline) or anything else is none
  [[ "$c" =~ ^[0-9][0-9,\ -]*$ ]] || c=''
  echo "$c"
}

# The host's builds: build.lock is held by each admission for an instant, and runs/ beside it has one ticket per build
# that waits or runs, locked on fd 7 by its build's (sub)shell until that exits, so a ticket no one can be found holding
# is a dead build's and is swept. A build starts when the slice's room, less the part of each running build's promise
# its scope does not hold yet, fits its need and the running builds leave it a build job (build_admit); its promise is
# the scope's MemoryMax. Why not one build at a time: razer-laptop, 2026-12-29 23:27, 19 builds waited on the one slot
# with 18 GB available and load 8 on 16 cores, a 22s overlay gate build among them for 25 min (ar-12259). Why promises:
# ctl-hel1, 2026-12-18 13:44, two fleet-node installs and an autopull pass built at once, three rustc at 2.2, 1.8 and
# 1.6 GB in the 6 GB user@1000 slice, and the kernel killed at the slice, not in a scope (ar-10550).
BUILD_SLOT="${DOTFILES_AUTOPULL_BUILD_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/dotfiles-autopull/build}/build.lock"

# The deploy's claim on its turn: a dotfiles-autopull pass holds it (build_first) from its first staged build to its last,
# and while it runs no build, every other build that would start leaves it its need and a build job (build_admit), so
# the deploy is never held back by builds that started after it asked. Without it each landing's overlay builds
# (agent-land, two cold agent-core builds each) went ahead of the deploy: razer-laptop, 2026-12-23 21:53 and 22:08, two
# passes spent their 900s budget waiting behind four landings and left main undeployed (ar-11632). The after round holds
# no claim: no fast-forward waits on it, and its hour-long builds would hold every landing off. fd 6 for the claim, 5 for a
# look at it and 4 for build.lock: dotfiles-autopull holds 7 to 9 for its own locks, and a build's ticket is on 7.
BUILD_FIRST="${BUILD_SLOT%/*}/build.first"
BUILD_FIRST_HELD='' # set by build_first in the shell that holds the claim on fd 6; its builds are the deploy's

# build_first: take the deploy's claim on fd 6 unless this shell holds it, kept until build_first_end or the shell exits.
# Run each build under it with 6>&- (bash keeps the claim on a close-on-exec copy meanwhile), so no child left behind
# (an sccache server) holds the claim. Shared, and a build that looks at the claim holds it exclusive only for an
# instant, so the take waits at most that; past the guard the deploy goes on without its turn. No flock (macOS): none.
build_first() {
  [ -z "$BUILD_FIRST_HELD" ] && command -v flock >/dev/null 2>&1 || return 0
  mkdir -p "${BUILD_FIRST%/*}" && exec 6>>"$BUILD_FIRST" || return 0
  # mechanism: a guard on a stuck holder, against exclusive holds of an instant
  flock -w 10 -s 6 && BUILD_FIRST_HELD=1 || { exec 6>&- && return 1; }
}

# build_first_end: let the deploy's claim go.
build_first_end() {
  [ -z "$BUILD_FIRST_HELD" ] || { BUILD_FIRST_HELD='' && exec 6>&-; }
}

# build_first_held: another shell holds the deploy's claim now. A claim that cannot be read is none.
build_first_held() {
  [ -z "$BUILD_FIRST_HELD" ] && [ -r "$BUILD_FIRST" ] || return 1
  { ! flock -n 5; } 5<"$BUILD_FIRST"
}

# build_unit_mb <unit> -> what the scope of a running build holds now, in MiB; 0 when it has none yet or none is found.
build_unit_mb() {
  local d c=''
  [ -n "$1" ] && d=$(build_slice) && d=$(find "$d" -type d -name "$1.scope" -print -quit 2>/dev/null) && [ -n "$d" ] &&
    read -r c 2>/dev/null <"$d/memory.current"
  case $c in '' | *[!0-9]*) echo 0 ;; *) echo $((c / 1048576)) ;; esac
}

# build_admit <need MiB> <since> <free MiB> [next 0|1]: with build.lock held, start this build if it fits beside the running ones: sets
# BUILD_ROOM_MB, BUILD_ROOM_NEED and BUILD_SLOT_JOBS and marks its ticket running with its promise (build_mem_mb). Room
# is <free> (build_free_mb, read before the lock) less what running builds were promised and their scopes do not hold
# yet; with no limit on the slice it is MemAvailable once a build runs, so a workstation never stacks builds of half its
# RAM each, and the first build never waits. Jobs: the build CPUs
# (build_ncpus) are the most all builds run; the deploy's build gets half of them, any other build
# half of what is left, at most half, light or not: an after build asks for BUILD_LIGHT_MB and may still compile. Left for others: the deploy's need and a job while it holds its claim
# and runs no build; a waiting next build's (an after build: the hub's, agent-web's) need and a job, unless this one is an
# older next build; and the oldest build waiting past BUILD_TURN_SECS's need and a job, which a next build does not leave:
# it goes after the deploy alone. The deploy itself leaves none. Why next: razer-laptop's hub waited over 35 minutes
# behind a dozen builds, and every bar read ? (2026-12-29 23:24, ar-12119). Why its need too: kept only a job, the after
# build there waited from 09:23 to past 09:42 among 18 session builds on a slice with 5.7 GB of room, each older one
# kept its need, and hub ran the 08:59 build until a hand copy at 09:30 (2026-12-30, ar-12390). A build of
# BUILD_NEED_MB or more may be promised its need for each job, any other BUILD_NEED_MB for each. rc 76 when the room
# is short, 75 when the jobs are, either with why in BUILD_ROOM_SHORT. No limit on the slice: room is never short.
build_admit() {
  local need=$1 since=$2 free=$3 nx=${4:-0} hub='' n half f st nd t0 pr jb un first cur owed=0 used=0 runs=0 kept=0 kjobs=0 deploy='' old='' why='' room jobs left per now
  n=$(build_ncpus)
  half=$((n / 2 < 1 ? 1 : n / 2))
  now=$(date +%s)
  for f in "${BUILD_SLOT%/*}"/runs/*; do
    [ -f "$f" ] && [ "$f" != "$BUILD_TICKET" ] || continue
    if flock -n "$f" true 2>/dev/null; then rm -f "$f" && continue; fi
    read -r st nd t0 pr jb un first 2>/dev/null <"$f" || continue
    if [ "$st" = run ]; then
      cur=$(build_unit_mb "$un")
      owed=$((owed + (pr > cur ? pr - cur : 0))) used=$((used + jb)) runs=$((runs + 1))
      [ "$first" != 1 ] || deploy=1
    elif [ "$st" = wait ]; then
      # A wait ticket's fourth field is its next mark.
      [ "$pr" != 1 ] || { [ "$nx" = 1 ] && [ "$t0" -ge "$since" ]; } || [ "${hub:-0}" -ge "$nd" ] || hub=$nd
      # A next waiter is kept as the hub's above, never a second time as the oldest.
      if [ "$nx" != 1 ] && [ "$pr" != 1 ] && [ "$t0" -lt "$since" ] && [ $((now - t0)) -ge "$BUILD_TURN_SECS" ] && { [ -z "$old" ] || [ "$t0" -lt "${old% *}" ]; }; then
        old="$t0 $nd"
      fi
    fi
  done
  [ -n "$free" ] || [ "$runs" -eq 0 ] || free=$(awk '/^MemAvailable:/ {print int($2 / 1024)}' "$BUILD_MEMINFO" 2>/dev/null)
  if [ -z "$BUILD_FIRST_HELD" ]; then
    if [ -z "$deploy" ] && build_first_held; then
      kept=$BUILD_NEED_MB kjobs=1 why=", the deploy's build goes first"
    fi
    [ -z "$hub" ] || { kept=$((kept + hub)) kjobs=$((kjobs + 1)) && why="$why, the hub's build goes first"; }
    if [ -n "$old" ]; then
      kept=$((kept + ${old#* })) kjobs=$((kjobs + 1)) why="$why, a build waiting $((now - ${old% *}))s goes first"
    fi
  fi
  left=$((n - used - kjobs))
  if [ -n "$BUILD_FIRST_HELD" ]; then
    jobs=$half
  else
    jobs=$((left / 2 > half ? half : left / 2))
    [ "$jobs" -ge 1 ] || jobs=1
  fi
  [ "$jobs" -le "$left" ] || jobs=$left
  if [ "$jobs" -lt 1 ]; then
    BUILD_ROOM_SHORT="$runs running builds hold the host's $n build jobs$why"
    return 75
  fi
  BUILD_ROOM_MB=''
  if [ -n "$free" ]; then
    room=$((free - owed - kept))
    [ "$room" -ge 0 ] || room=0
    if [ "$room" -lt "$need" ]; then
      BUILD_ROOM_SHORT="a build needs ${need} MiB and the user slice has ${room} MiB of room"
      [ "$owed" -eq 0 ] || BUILD_ROOM_SHORT+=" beside $owed MiB promised to $runs running builds"
      BUILD_ROOM_SHORT+=$why
      return 76
    fi
    per=$((need < BUILD_NEED_MB ? BUILD_NEED_MB : need))
    BUILD_ROOM_MB=$((jobs * per < room ? jobs * per : room))
  fi
  BUILD_ROOM_NEED=$need BUILD_SLOT_JOBS=$jobs
  [ -z "$BUILD_TICKET" ] || printf 'run %s %s %s %s %s %s\n' "$need" "$since" "$(build_mem_mb)" "$jobs" "$BUILD_UNIT" "${BUILD_FIRST_HELD:-0}" >"$BUILD_TICKET" # mechanism: 0 marks a ticket that is not the deploy's
}

# build_slot [secs] [MiB] [next]: wait for this build's turn (build_admit, ahead of other builds' with next) with room for
# <MiB> (BUILD_NEED_MB with none), its
# ticket held on fd 7 until the calling (sub)shell exits. Call it in the subshell that runs the build, and run the build
# with 7>&- so a child it leaves behind (an sccache server) cannot keep the build's promise after it. Says on stderr why
# it waits, again when that changes between memory and jobs, then waits at most <secs> (with none: as long as builds
# hold the jobs, and BUILD_ROOM_SECS from the first reading with no room); rc 75 when the jobs never came, 76 when the
# room did not (build_slot_why), and its ticket is gone. No flock (macOS): no tickets, so only the slice's room counts.
build_slot() {
  local secs=${1:-} need=${2:-$BUILD_NEED_MB} nx=0 start=$SECONDS since rc free said=''
  [ "${3:-}" != next ] || nx=1
  since=$(date +%s)
  BUILD_TICKET='' BUILD_UNIT=''
  if command -v flock >/dev/null 2>&1; then
    mkdir -p "${BUILD_SLOT%/*}/runs" || return 1
    BUILD_UNIT="build-${BASHPID:-$$}-$RANDOM"
    BUILD_TICKET="${BUILD_SLOT%/*}/runs/$BUILD_UNIT"
    # Locked under a dot name the sweep skips, then renamed in, so no sweep sees it unlocked and no holder of build.lock
    # (a build on the code before tickets holds it for its whole run) keeps it out of the queue.
    exec 7>"${BUILD_TICKET%/*}/.$BUILD_UNIT" && flock -n 7 && printf 'wait %s %s %s\n' "$need" "$since" "$nx" >&7 && mv "${BUILD_TICKET%/*}/.$BUILD_UNIT" "$BUILD_TICKET" || return 1
  fi
  while :; do
    rc=0 free=$(build_free_mb)
    if [ -n "$BUILD_TICKET" ]; then
      # A lock held past the guard is a busy admission, not a failure: the build waits one more poll.
      { if flock -w "$BUILD_LOCK_SECS" 4; then build_admit "$need" "$since" "$free" "$nx" || rc=$?; else rc=${said:-75} BUILD_ROOM_SHORT=${BUILD_ROOM_SHORT:-other builds were being admitted}; fi; } 4>>"$BUILD_SLOT"
    else
      build_admit "$need" "$since" "$free" "$nx" || rc=$?
    fi
    [ "$rc" -ne 0 ] || { BUILD_SLOT_HELD=1 && return 0; }
    [ "$rc" = "$said" ] || [ "$rc" -eq 1 ] || {
      if [ "$rc" -eq 76 ]; then echo "waiting for memory: $BUILD_ROOM_SHORT" >&2; else echo "waiting for a build job: $BUILD_ROOM_SHORT" >&2; fi
      said=$rc
    }
    [ "$rc" -ne 76 ] || [ -n "$secs" ] || { secs=$BUILD_ROOM_SECS && start=$SECONDS; }
    if [ "$rc" -eq 1 ] || { [ -n "$secs" ] && [ $((SECONDS - start)) -ge "$secs" ]; }; then
      [ -z "$BUILD_TICKET" ] || { exec 7>&- && rm -f "$BUILD_TICKET"; }
      BUILD_TICKET=''
      return "$rc"
    fi
    sleep "$BUILD_ROOM_POLL"
  done
}

# build_slot_end: let go of the turn build_slot gave this shell, for a caller that holds it in a shell that lives on past
# its build (dotfiles-autopull's after round). A no-op when the shell holds none.
build_slot_end() {
  [ -n "$BUILD_SLOT_HELD" ] || return 0
  [ -z "$BUILD_TICKET" ] || { exec 7>&- && rm -f "$BUILD_TICKET"; }
  BUILD_SLOT_HELD='' BUILD_TICKET='' BUILD_UNIT='' BUILD_ROOM_MB='' BUILD_ROOM_NEED='' BUILD_SLOT_JOBS=''
}

# build_oom <rc> <output>: a build that failed was killed for memory, its own scope's cap included, which says
# nothing of its sources: SIGKILL or systemd's stop of the scope ended cargo, or cargo says a SIGKILL ended its rustc.
build_oom() { [ "$1" -eq 137 ] || [ "$1" -eq 143 ] || { [ "$1" -ne 0 ] && grep -qF 'signal: 9, SIGKILL' <<<"$2"; }; }

# build_slot_why <rc> -> what kept build_slot from its turn
build_slot_why() {
  case $1 in
    75) echo "other builds held the host's build jobs" ;;
    76) echo 'the user slice had no room for a build' ;;
    *) echo "the build's turn could not be taken (exit $1)" ;;
  esac
}

# build_scope_try <prop...>: a scope with these properties can start here, probed under a guard on a hung user bus.
build_scope_try() {
  local guard=()
  command -v timeout >/dev/null 2>&1 && guard=(timeout 10) # mechanism: a guard on a hung user bus
  "${guard[@]}" systemd-run --user --scope --expand-environment=no --quiet --collect "$@" true >/dev/null 2>&1
}

# build_scope_ok: a scope with these properties can start here (a user manager without memory delegation
# refuses it); probed once per process, so a refusing host builds unbounded instead of never building.
build_scope_ok() {
  [ -n "${BUILD_SCOPE_OK:-}" ] || { if build_scope_try -p MemorySwapMax=0; then BUILD_SCOPE_OK=yes; else BUILD_SCOPE_OK=no; fi; }
  [ "$BUILD_SCOPE_OK" = yes ]
}

# build_pin_ok <cpus>: a scope may also carry AllowedCPUs=<cpus> here; probed once per process and set, so a
# user manager that refuses the pin (a systemd without AllowedCPUs) builds in its scope unpinned, never not at all.
build_pin_ok() {
  [ "${BUILD_PIN_OK:-}" != "" ] && [ "${BUILD_PIN_OK%:*}" = "$1" ] || { if build_scope_try -p "AllowedCPUs=$1"; then BUILD_PIN_OK="$1:yes"; else BUILD_PIN_OK="$1:no"; fi; }
  [ "${BUILD_PIN_OK#*:}" = yes ]
}

# build_ncpus -> the CPUs builds here may use: nproc (which counts only the CPUs of this process's cpuset), or build_cpus
# when that holds fewer.
build_ncpus() {
  local n c cpus
  cpus=$(build_cpus)
  n=$(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null)
  case $n in '' | *[!0-9]*) n=2 ;; esac
  if [ -n "$cpus" ]; then
    c=$(tr ', ' '\n\n' <<<"$cpus" | awk -F- 'NF == 1 && $1 != "" { n++ } NF == 2 { n += $2 - $1 + 1 } END { print n + 0 }')
    [ "$c" -lt 1 ] || [ "$c" -ge "$n" ] || n=$c
  fi
  echo "$n"
}

# build_jobs -> how many jobs a cargo build on this host runs: half of build_ncpus, at least 1, no more than the build
# was given (BUILD_SLOT_JOBS) once admitted, and no more than the memory budget holds at BUILD_JOB_MB each. build_argv
# gives it to a build of our own tools, `build-scope --jobs` to the preflight for a Claude session's own cargo runs. Why half: at cargo's
# default (every CPU) a cold build held ctl-hel1 at load 8.78 on 4 CPUs (hc-2223); nice does not lower the load
# average, the job count does.
build_jobs() {
  local n mem cap jobs
  mem=$(build_mem_mb)
  n=$(build_ncpus)
  jobs=$((n / 2 < 1 ? 1 : n / 2))
  [ -z "$BUILD_SLOT_JOBS" ] || [ "$jobs" -le "$BUILD_SLOT_JOBS" ] || jobs=$BUILD_SLOT_JOBS
  if [ -n "$mem" ]; then
    cap=$((mem / BUILD_JOB_MB < 1 ? 1 : mem / BUILD_JOB_MB))
    [ "$jobs" -le "$cap" ] || jobs=$cap
  fi
  echo "$jobs"
}

# build_argv <jobs> <cmd...>: sets BUILD_ARGV to <cmd> wrapped as above, its scope held to build_cpus when
# that names any and named after its ticket, with CARGO_BUILD_JOBS <jobs> when it is a positive number (at most
# BUILD_SLOT_JOBS), else build_jobs. ionice -t runs the build even where the class cannot be set; macOS has no ionice,
# nproc, choom, systemd-run or /proc/meminfo. Run it as "${BUILD_ARGV[@]}", under the caller's own time cap if it has
# one. Fails unless build_slot admitted this (sub)shell: before it, the budget is not yet held to its share of the room.
build_argv() {
  local jobs=$1 mem cpus pin=() unit=()
  shift
  [ -n "$BUILD_SLOT_HELD" ] || { echo 'build_argv: take build_slot first, in the same shell' >&2; return 1; }
  mem=$(build_mem_mb)
  cpus=$(build_cpus)
  [ -z "$cpus" ] || pin=(-p "AllowedCPUs=$cpus")
  case $jobs in
    '' | *[!0-9]* | 0) jobs=$(build_jobs) ;;
    *) [ -z "$BUILD_SLOT_JOBS" ] || [ "$jobs" -le "$BUILD_SLOT_JOBS" ] || jobs=$BUILD_SLOT_JOBS ;;
  esac
  [ -z "$BUILD_UNIT" ] || unit=("--unit=$BUILD_UNIT")
  if command -v choom >/dev/null 2>&1; then set -- choom -n 1000 -- "$@"; fi
  if [ -n "$mem" ] && [ -S "${XDG_RUNTIME_DIR:-/nonexistent}/bus" ] && command -v systemd-run >/dev/null 2>&1 && build_scope_ok; then
    [ -z "$cpus" ] || build_pin_ok "$cpus" || pin=()
    set -- systemd-run --user --scope --expand-environment=no --quiet --collect -p "MemoryMax=${mem}M" -p MemorySwapMax=0 "${pin[@]}" "${unit[@]}" "$@"
  fi
  idle_argv "$@"
  BUILD_ARGV=(env CARGO_BUILD_JOBS="$jobs" "${IDLE_ARGV[@]}")
}

# build_run <wait secs|''> <secs|''> <MiB|''> <cmd...>: a build from start to end, in a subshell: its turn (build_slot) with room
# for <MiB> (BUILD_NEED_MB with none), then <cmd> as build_argv wraps it, under a cap of <secs> when given. rc 75 or 76
# when it never started (build_slot_why), else the command's.
build_run() (
  local wait=$1 need=$3 cap=()
  [ -z "$2" ] || cap=(timeout "$2")
  shift 3
  build_slot "$wait" "$need" || exit
  build_argv '' "$@" && "${cap[@]}" "${BUILD_ARGV[@]}" 7>&-
)

# idle_argv <cmd...>: sets IDLE_ARGV to <cmd> at nice 19 and in the idle IO class, the priority every
# build runs at (build_argv), and the one for a host-wide step that yields to sessions without a build's
# scope or job cap (dotfiles-autopull's dotfiles-deploy). ionice -t runs it even where the class cannot
# be set; macOS has no ionice. Why: autopull's deploy ran at nice 0 every pass, 84 to 98% of a core for
# 45s+ on ctl-hel1's 4 CPUs (2026-12-18, hc-2234).
idle_argv() {
  if command -v ionice >/dev/null 2>&1; then set -- ionice -c3 -t "$@"; fi
  IDLE_ARGV=(nice -n 19 "$@")
}
# Rust or bash: Bash: bootstrap, every cargo build of our Rust tools runs in its scope (autopull's repair build, the installer, pre-push, build-scope), and a build cannot need the binaries it makes | carried by: stays | system: dispatch
