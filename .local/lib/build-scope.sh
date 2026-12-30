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

# The room a release build waits for, and so the least its scope is capped at (build_room, build_mem_mb):
# one job's peak and a tenth for file cache. dotfiles-autopull and the installer build release binaries only.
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

# How often build_slot reads the slice again while it waits, in seconds. A poll because the kernel sends no
# event when a cgroup's memory falls (memory.events counts rises to a limit, a PSI trigger fires on stalls).
BUILD_ROOM_POLL=5 # mechanism: a few reads a minute, against builds of minutes

# The longest build_slot waits for room when its caller gives no limit, so an install on a full slice ends.
# measured: hp-victus's sessions left no room for a job for 33 minutes at p99 and 46 at most, in 91 stretches of the
# 3.6 days sampled in the week to 2026-12-21 (ar-11029).
BUILD_ROOM_SECS=3600 # mechanism: past the longest stretch measured

BUILD_ROOM_MB='' # set by build_room: the room the slice had for the build that holds the slot
BUILD_ROOM_SHORT='' # set by build_room: what the slice lacked, said once by build_slot
BUILD_ROOM_NEED='' # set by build_room: the need it found room for, the least build_mem_mb gives the build
BUILD_SLOT_HELD='' # set by build_slot in the (sub)shell that holds the slot, with room found; build_argv refuses without it
BUILD_SLOT_FILE='' # set by build_slot: the slot file this shell holds on fd 7, empty while it holds none
BUILD_SLOT_JOBS='' # set by build_admit: the jobs the build holding the slot may run, build_argv's default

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

# build_mem_mb -> the memory a build may hold, in MiB: DOTFILES_AUTOPULL_BUILD_MEM_MB, else half of MemTotal or of
# build_slice's limit when that is less, raised to the need build_room found room for and never more than that room;
# empty where nothing gives a number (macOS), and the build then runs unbounded. Why the slice: half of hp-victus's
# 31 GiB let a build hold 15.5 GiB in a 9 GiB slice (ar-11029). Why the need: half of hp-victus's 6 GiB slice is
# 3072 MiB, under rustc's peak, and the kernel killed seven builds in that scope on 2026-12-28 (hc-2392); the one
# build slot, not the half, keeps two builds from filling the slice.
build_mem_mb() {
  local m=${DOTFILES_AUTOPULL_BUILD_MEM_MB:-} d max
  case $m in '' | *[!0-9]* | 0)
    m=$(awk '/^MemTotal:/ {print int($2 / 2048)}' /proc/meminfo 2>/dev/null)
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

# build_room [MiB] [extra]: build_slice has room now for <MiB> (BUILD_NEED_MB with none), less the room every other slot's
# build was given and has not filled (build_held), and the build is held to at least
# that (BUILD_ROOM_NEED) and at most the room there is (BUILD_ROOM_MB); rc 76 with the shortfall in BUILD_ROOM_SHORT
# when it has not. No limit on the slice: always room. Why: on 2026-12-21 one build at a time, at 3.5 and 3 GiB,
# beside 6.3 and 6.5 GiB of sessions filled hp-victus's 9 GiB slice, and systemd-oomd killed two of the sessions. A
# cap of half the slice alone allows both builds (ar-11029). The need is never cut to fit a smaller budget: a scope
# under the peak is a build the kernel kills (hc-2392).
build_room() {
  local need=${1:-$BUILD_NEED_MB} free mb jobs pid spent
  BUILD_ROOM_MB='' BUILD_ROOM_NEED=''
  free=$(build_free_mb)
  # An extra slot on a host with no slice limit still needs the host's memory: MemAvailable less an eighth of MemTotal.
  [ -n "$free" ] || [ "${2:-}" != extra ] ||
    free=$(awk '/^MemTotal:/ { t = $2 } /^MemAvailable:/ { a = $2 } END { if (t) { f = a - t / 8; printf "%d\n", (f < 0 ? 0 : f) / 1024 } }' /proc/meminfo 2>/dev/null)
  # Less what the other builds holding a slot were given and have not filled yet: a build just let in holds nothing yet.
  if [ -n "$free" ]; then
    while read -r mb jobs pid; do
      spent=$(build_spent "$pid")
      [ "$mb" -le "$spent" ] || free=$((free - mb + spent))
    done < <(build_held)
    [ "$free" -ge 0 ] || free=0
  fi
  if [ -n "$free" ] && [ "$free" -lt "$need" ]; then
    BUILD_ROOM_SHORT="a build needs ${need} MiB and the user slice has ${free} MiB of room"
    return 76
  fi
  BUILD_ROOM_MB=$free BUILD_ROOM_NEED=$need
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

# The host's build slots, each a lock file held on fd 7 by the build in it. build_mem_mb caps one build, not how many run:
# each scope may hold half of the user slice, so two let in on the same reading fill it. ctl-hel1, 2026-12-18 13:44: two
# fleet-node install runs and an autopull pass built at once, three rustc at 2.2, 1.8 and 1.6 GB in the 6 GB user@1000
# slice, and the kernel killed at the slice, not in a scope (ar-10550). So a build is let in only under BUILD_ROOM_LOCK,
# against the room left once every other slot's build has what it was given (build_room, build_held). build.lock is slot 0,
# the one the deploy's and the after round's claims order; a build that finds it held takes an extra slot, build.lock.<i>,
# while the host has room and idle CPUs (build_extra). Why: one slot queued about 20 build-run cargo jobs, the oldest 42
# minutes, while the CPU sat 62% idle (2026-12-29 23:21, ar-12288).
BUILD_SLOT="${DOTFILES_AUTOPULL_BUILD_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/dotfiles-autopull/build}/build.lock"

# The deploy's claim on the slot's next turn: a dotfiles-autopull pass holds it (build_first) from its first staged build
# to its last, and any other build that gets the slot while it is held lets the slot go and waits on the claim, so the
# deploy builds next and keeps the slot between its crates. flock wakes its waiters in no order, so without it each
# landing's overlay builds (agent-land, two cold agent-core builds each) took the slot ahead of the deploy: razer-laptop,
# 2026-12-23 21:53 and 22:08, two passes spent their 900s budget waiting behind four landings and left main undeployed
# (ar-11632). The after round never holds this claim: its hour-long builds would hold every landing off (BUILD_NEXT). fd 6 for the claim and 5 for a look at it: dotfiles-autopull holds 7 to 9 for its own locks.
BUILD_ROOM_LOCK="${BUILD_SLOT%/*}/build.room" # held for an instant by each build_admit, so no two count the same room

BUILD_FIRST="${BUILD_SLOT%/*}/build.first"
BUILD_FIRST_HELD='' # set by build_first in the shell that holds the claim on fd 6; build_slot there takes the slot as its own

# The after round's claim, second to the deploy's: a build_slot told `next` holds it while it waits for the slot, and a build
# with neither claim that gets the slot lets it go to that one. It is let go once the slot is taken, so an after build that
# compiles holds nobody off but by the slot, and while it waits for memory, so a build that fits still runs.
# Why: razer-laptop's hub waited over 35 minutes behind a dozen builds, and every bar read ? (2026-12-29 23:24, ar-12119).
BUILD_NEXT="${BUILD_SLOT%/*}/build.next"
BUILD_NEXT_HELD='' # set by build_next in the shell that holds this claim on fd 4

# build_next: take the after round's claim on fd 4 unless this shell holds it, as build_first takes the deploy's; build_next_end lets it go.
build_next() {
  [ -z "$BUILD_NEXT_HELD" ] && command -v flock >/dev/null 2>&1 || return 0
  mkdir -p "${BUILD_NEXT%/*}" && exec 4>>"$BUILD_NEXT" || return 0
  # mechanism: a guard on a stuck holder, against exclusive holds of an instant
  flock -w 10 -s 4 && BUILD_NEXT_HELD=1 || { exec 4>&- && return 1; }
}
build_next_end() {
  [ -z "$BUILD_NEXT_HELD" ] || { BUILD_NEXT_HELD='' && exec 4>&-; }
}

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

# build_claims_wait <secs|''>: in a build_slot that holds the slot, wait on each claim that goes ahead of this build
# (build_claim_wait): the deploy's, then the after round's. A holder of a claim passes it and every one after it.
build_claims_wait() {
  [ -z "$BUILD_FIRST_HELD" ] || return 0
  build_claim_wait "$1" "$BUILD_FIRST" "the deploy's build" || return
  [ -n "$BUILD_NEXT_HELD" ] || build_claim_wait "$1" "$BUILD_NEXT" "the hub's build"
}

# build_claim_wait <secs|''> <claim file> <whose>: 0 when nobody holds the claim (or it cannot be read); else the slot
# goes and this waits on the claim, at most <secs>: 74 to take the slot again, 75 past <secs>.
build_claim_wait() {
  [ -r "$2" ] || return 0
  local rc=0
  {
    flock -n -E 75 5 || rc=$?
    if [ "$rc" -eq 75 ]; then
      flock -u 7
      echo "waiting for $3 (${2/#"$HOME"/\~}), it goes next" >&2
      rc=0
      if [ -z "$1" ]; then flock -E 75 5 || rc=$?; else flock -w "$(($1 > 0 ? $1 : 0))" -E 75 5 || rc=$?; fi
      # Waited out (or flock failed once the slot was let go): take the slot again.
      [ "$rc" -eq 75 ] && [ -n "$1" ] || rc=74
    else
      rc=0
    fi
  } 5<"$2"
  return "$rc"
}

# build_held -> "<MiB> <jobs> <pid>" for each build in a slot other than this shell's: what build_admit gave it, and the
# shell that holds it. A slot file nobody holds is a build that ended, whatever its .res still says. rc 1 when a held
# slot says nothing of its build (a build_slot from before build_admit, as a deploy rolls out): its build may fill
# every room, so build_extra lets nothing in beside it.
build_held() {
  local f line rc=0
  for f in "$BUILD_SLOT" "$BUILD_SLOT".[0-9]*; do
    case $f in *.res) continue ;; esac
    [ -e "$f" ] && [ "$f" != "$BUILD_SLOT_FILE" ] || continue
    if { flock -n -s 5; } 2>/dev/null 5<"$f"; then continue; fi
    if read -r line 2>/dev/null <"$f.res" && [[ "$line" =~ ^[0-9]+\ [0-9]+\ [0-9]+$ ]] && kill -0 "${line##* }" 2>/dev/null; then echo "$line"; else rc=1; fi
  done
  return "$rc"
}

# build_spent <pid> -> the MiB the builds under shell <pid> hold now: memory.current of each cgroup its descendants run in,
# other than its own (each build's scope, build_argv). 0 when it runs none, so its whole reservation counts.
build_spent() {
  local cg=${BUILD_CGROUP:-/sys/fs/cgroup} own p path cur total=0 seen=' '
  own=$(sed -n 's/^0:://p' "/proc/$1/cgroup" 2>/dev/null) && [ -n "$own" ] || { echo 0; return 0; }
  for p in $(ps -e -o pid=,ppid= 2>/dev/null | awk -v r="$1" '{ kid[$2] = kid[$2] " " $1 }
      END { q[n = 1] = r; while (n) { p = q[n--]; m = split(kid[p], k, " "); for (i = 1; i <= m; i++) { print k[i]; q[++n] = k[i] } } }'); do
    path=$(sed -n 's/^0:://p' "/proc/$p/cgroup" 2>/dev/null) || continue
    [ -n "$path" ] && [ "$path" != "$own" ] && [[ "$seen" != *" $path "* ]] || continue
    seen+="$path "
    read -r cur 2>/dev/null <"$cg$path/memory.current" && [[ "$cur" =~ ^[0-9]+$ ]] && total=$((total + cur))
  done
  echo $((total / 1048576))
}

# build_admit <MiB|''> [extra]: under BUILD_ROOM_LOCK, the slot this shell holds on fd 7 gets its build: build_room for
# <MiB>, and jobs on the CPUs the other slots' builds leave. Slot 0 runs build_jobs, at least one. An extra slot also needs
# an idle CPU once the load is counted (load1 lags, so it counts at least the jobs held), takes half the idle ones, so each
# build let in leaves CPUs for the next, and is capped at its jobs' peak, the need and BUILD_JOB_MB a job past the first.
# It writes "<MiB> <jobs> <pid>" to the slot's .res for build_held, the MiB being that peak (no more than its cap): the
# room the build will fill, not slot 0's slack. rc 76 as build_room's, 75 with no idle CPU or a stuck lock.
build_admit() {
  local n busy=0 load jobs mb pid peak
  BUILD_SLOT_JOBS=''
  {
    # mechanism: a guard on a stuck holder, against holds of one reading
    flock -w 10 3 || { BUILD_ROOM_SHORT='the build room lock stayed held' && return 75; }
    build_room "${1:-}" "${2:-}" || return
    n=$(build_ncpu)
    while read -r mb jobs pid; do busy=$((busy + jobs)); done < <(build_held)
    jobs=$(build_jobs)
    if [ "${2:-}" = extra ]; then
      load=$(awk '{ printf "%d", $1 + 0.999 }' /proc/loadavg 2>/dev/null)
      [ "${load:-0}" -le "$busy" ] || busy=$load
      [ $((n - busy)) -ge 1 ] || { BUILD_ROOM_SHORT="no idle CPU: $busy of $n busy" && return 75; }
      [ "$jobs" -le $(((n - busy) / 2)) ] || jobs=$(((n - busy) / 2))
    else
      [ "$jobs" -le $((n - busy)) ] || jobs=$((n - busy))
    fi
    [ "$jobs" -ge 1 ] || jobs=1
    BUILD_SLOT_JOBS=$jobs
    peak=$((BUILD_ROOM_NEED + (jobs - 1) * BUILD_JOB_MB))
    [ "${2:-}" != extra ] || [ -z "$BUILD_ROOM_MB" ] || [ "$BUILD_ROOM_MB" -le "$peak" ] || BUILD_ROOM_MB=$peak
    mb=$(build_mem_mb)
    [ -z "$mb" ] || [ "$mb" -ge "$peak" ] || peak=$mb
    pid=${BASHPID:-$$}
    echo "$peak $jobs $pid" >"$BUILD_SLOT_FILE.res" || return 1
  } 3>>"$BUILD_ROOM_LOCK"
}

# build_claim_ahead: a deploy's or an after round's claim this shell does not hold is held now, so slot 0 is theirs next
# and no extra slot is taken around it (the deploy needs the room it would take).
build_claim_ahead() {
  local f
  for f in "$BUILD_FIRST" "$BUILD_NEXT"; do
    [ "$f" != "$BUILD_FIRST" ] || [ -z "$BUILD_FIRST_HELD" ] || continue
    [ "$f" != "$BUILD_NEXT" ] || [ -z "$BUILD_NEXT_HELD" ] || continue
    [ -r "$f" ] || continue
    { flock -n 5; } 2>/dev/null 5<"$f" || return 0
  done
  return 1
}

# build_extra [MiB]: slot 0 is held; take the first free extra slot when no claim is ahead and build_admit lets it in.
# At most one per CPU, since each runs a job at least. rc 1 with none taken, fd 7 then back on slot 0, unlocked.
build_extra() {
  local i n
  build_claim_ahead && return 1
  build_held >/dev/null || return 1
  n=$(build_ncpu)
  for ((i = 1; i < n; i++)); do
    exec 7>>"$BUILD_SLOT.$i" || break
    flock -n 7 || continue
    BUILD_SLOT_FILE=$BUILD_SLOT.$i
    build_admit "${1:-}" extra && return 0
    break
  done
  exec 7>>"$BUILD_SLOT"
  BUILD_SLOT_FILE=''
  return 1
}

# build_slot [secs] [MiB] [next|alone]: hold one of the host's build slots on fd 7, with room for <MiB> (build_room), until the
# calling (sub)shell exits. The room is read under BUILD_ROOM_LOCK, so no two builds count the same room, and slot 0 is let
# go while there is none, so a build that waits for memory never blocks one that fits. Call it in the subshell that runs
# the build, and run the build itself with 7>&- so a child it leaves behind (an sccache server) cannot hold the slot
# after it. Says on stderr when it waits, then waits at most <secs> for both (with none: as long as every slot is held,
# and BUILD_ROOM_SECS for both from the first reading with no room); rc 75 when the slots stayed held, 76 when no room came
# (build_slot_why). While the deploy holds its claim (build_first), slot 0 goes to it first and no extra slot is taken;
# with next, this build's own claim (build_next) puts it ahead of every other; with alone, it takes slot 0 only, so it
# runs only while no other build does (autopull's warming). While slot 0 is held it tries for an extra
# slot every BUILD_ROOM_POLL seconds (build_extra): memory and load send no event. No flock (macOS): no wait for the slot.
build_slot() {
  local secs=${1:-} start=$SECONDS left rc said_slot='' said_room=''
  mkdir -p "${BUILD_SLOT%/*}" && exec 7>>"$BUILD_SLOT" || return 1
  BUILD_SLOT_FILE=''
  while :; do
    [ "${3:-}" != next ] || build_next
    if command -v flock >/dev/null 2>&1 && ! flock -n 7; then
      if [ "${3:-}" != alone ] && build_extra "${2:-}"; then BUILD_SLOT_HELD=1 && build_next_end && return 0; fi
      [ -n "$said_slot" ] || echo "waiting for the host's build slot (${BUILD_SLOT/#"$HOME"/\~}), another build holds it and leaves no room or idle CPU beside it" >&2
      said_slot=1
      left=${secs:+$((secs - SECONDS + start))}
      [ -z "$left" ] || [ "$left" -gt 0 ] || { build_next_end; return 75; }
      flock -w "$((${left:-$BUILD_ROOM_POLL} < BUILD_ROOM_POLL ? ${left:-$BUILD_ROOM_POLL} : BUILD_ROOM_POLL))" 7 || continue
    fi
    if command -v flock >/dev/null 2>&1; then
      left=${secs:+$((secs - SECONDS + start))}
      build_claims_wait "$left" || { rc=$? && [ "$rc" -eq 74 ] && continue; build_next_end; return "$rc"; }
    fi
    build_next_end
    BUILD_SLOT_FILE=$BUILD_SLOT
    if command -v flock >/dev/null 2>&1; then build_admit "${2:-}" && { BUILD_SLOT_HELD=1; return 0; }; else build_room "${2:-}" && { BUILD_SLOT_HELD=1; return 0; }; fi
    BUILD_SLOT_FILE=''
    ! command -v flock >/dev/null 2>&1 || flock -u 7
    if [ -z "$said_room" ]; then
      echo "waiting for memory: $BUILD_ROOM_SHORT" >&2
      said_room=1
      [ -n "$secs" ] || { secs=$BUILD_ROOM_SECS && start=$SECONDS; }
    fi
    [ $((SECONDS - start)) -lt "$secs" ] || return 76
    sleep "$BUILD_ROOM_POLL"
  done
}

# build_oom <rc> <output>: a build that failed was killed for memory, its own scope's cap included, which says
# nothing of its sources: SIGKILL or systemd's stop of the scope ended cargo, or cargo says a SIGKILL ended its rustc.
build_oom() { [ "$1" -eq 137 ] || [ "$1" -eq 143 ] || { [ "$1" -ne 0 ] && grep -qF 'signal: 9, SIGKILL' <<<"$2"; }; }

# build_slot_why <rc> -> what kept build_slot from its slot
build_slot_why() {
  case $1 in
    75) echo 'another build held the build slot' ;;
    76) echo 'the user slice had no room for a build' ;;
    *) echo "the build slot could not be taken (exit $1)" ;;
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

# build_ncpu -> how many CPUs builds may use: nproc (which counts only the CPUs of this process's cpuset), or build_cpus
# when that holds fewer.
build_ncpu() {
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

# build_jobs -> how many jobs a cargo build on this host runs: half of nproc (which counts only the CPUs of
# this process's cpuset) or of build_cpus when that holds fewer, at least 1, and no more than the memory
# budget holds at BUILD_JOB_MB each. build_argv gives it to a build of our own tools, session-preflight.sh to
# a Claude session's own cargo runs. Why half: at cargo's default (every CPU) a cold build held ctl-hel1 at
# load 8.78 on 4 CPUs (hc-2223); nice does not lower the load average, the job count does.
build_jobs() {
  local n mem cap jobs
  mem=$(build_mem_mb)
  n=$(build_ncpu)
  jobs=$((n / 2 < 1 ? 1 : n / 2))
  if [ -n "$mem" ]; then
    cap=$((mem / BUILD_JOB_MB < 1 ? 1 : mem / BUILD_JOB_MB))
    [ "$jobs" -le "$cap" ] || jobs=$cap
  fi
  echo "$jobs"
}

# build_argv <jobs> <cmd...>: sets BUILD_ARGV to <cmd> wrapped as above, its scope held to build_cpus when
# that names any, with CARGO_BUILD_JOBS <jobs> when it is a positive number, else build_jobs. ionice -t runs
# the build even where the class cannot be set; macOS has no ionice, nproc, choom, systemd-run or /proc/meminfo.
# Run it as "${BUILD_ARGV[@]}", under the caller's own time cap if it has one. Fails unless this (sub)shell
# holds build_slot: before it, the budget is not yet held to the room the slice has.
build_argv() {
  local jobs=$1 mem cpus pin=()
  shift
  [ -n "$BUILD_SLOT_HELD" ] || { echo 'build_argv: take build_slot first, in the same shell' >&2; return 1; }
  mem=$(build_mem_mb)
  cpus=$(build_cpus)
  [ -z "$cpus" ] || pin=(-p "AllowedCPUs=$cpus")
  case $jobs in '' | *[!0-9]* | 0) jobs=${BUILD_SLOT_JOBS:-$(build_jobs)} ;; esac
  if command -v choom >/dev/null 2>&1; then set -- choom -n 1000 -- "$@"; fi
  if [ -n "$mem" ] && [ -S "${XDG_RUNTIME_DIR:-/nonexistent}/bus" ] && command -v systemd-run >/dev/null 2>&1 && build_scope_ok; then
    [ -z "$cpus" ] || build_pin_ok "$cpus" || pin=()
    set -- systemd-run --user --scope --expand-environment=no --quiet --collect -p "MemoryMax=${mem}M" -p MemorySwapMax=0 "${pin[@]}" "$@"
  fi
  idle_argv "$@"
  BUILD_ARGV=(env CARGO_BUILD_JOBS="$jobs" "${IDLE_ARGV[@]}")
}

# build_run <wait secs|''> <secs|''> <MiB|''> <cmd...>: a build from start to end, in a subshell: build_slot with room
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
