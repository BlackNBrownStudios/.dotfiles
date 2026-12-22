# shellcheck shell=bash
# build-scope.sh - how a cargo build of a local Rust tool runs on a host it shares with sessions and lanes:
# in its own transient scope with a MemoryMax, at most as many jobs as that budget holds, as the OOM
# killer's first pick, at nice 19 and in the idle IO class. The one home for it: dotfiles-autopull's
# building(), which the installer's build_local_rust_tools() also builds through in a git checkout
# (fleet-node install, home-config's fleet-worker play), and that function's own builds in one without, so
# neither can fill the user slice and get a bystander killed.
# Why: a build in the caller's session scope shares the slice's MemoryMax with every session, and the
# kernel kills by score, not by who filled it: agent-web's rustc at 2.8 GB and 1.9 GB filled ctl-hel1's
# 6 GB user@1000 and the kernel killed hub (2026-12-17 21:15, hc-2246, ar-10035).
# Sourcing it has no side effects; bash only (BUILD_ARGV and IDLE_ARGV are arrays).

# What one parallel job of a build holds at its peak, which caps the jobs by the build's memory budget
# (build_mem_mb). measured: agent-web's rustc held 2.8 GB RSS at the 2026-12-17 21:15 OOM on ctl-hel1 (hc-2246).
BUILD_JOB_MB=2800 # mechanism: a measured peak of agent-web's rustc, not an operator choice

# build_mem_mb -> the memory a build may hold, in MiB: DOTFILES_AUTOPULL_BUILD_MEM_MB, else half of
# MemTotal; empty where /proc/meminfo is missing (macOS), and the build then runs unbounded.
build_mem_mb() {
  local m=${DOTFILES_AUTOPULL_BUILD_MEM_MB:-}
  case $m in '' | *[!0-9]* | 0)
    m=$(awk '/^MemTotal:/ {print int($2 / 2048)}' /proc/meminfo 2>/dev/null) ;;
  esac
  case $m in *[!0-9]*) m='' ;; esac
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

# The host's one build slot. build_mem_mb caps one build, not how many run: each scope may hold half of
# MemTotal, so two at once fill a small host's user slice. ctl-hel1, 2026-12-18 13:44: two fleet-node
# install runs and an autopull pass built at once, three rustc at 2.2, 1.8 and 1.6 GB in the 6 GB
# user@1000 slice, and the kernel killed at the slice, not in a scope (ar-10550).
BUILD_SLOT="${DOTFILES_AUTOPULL_BUILD_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/dotfiles-autopull/build}/build.lock"

# build_slot [secs]: hold the host's one build slot on fd 7 until the calling (sub)shell exits, so call it
# in the subshell that runs the build, and run the build itself with 7>&- so a child it leaves behind (an
# sccache server) cannot hold the slot after it. Says on stderr when it waits, then waits at most <secs>,
# forever with none; rc 75 when the wait ran out. No flock (macOS): no wait.
build_slot() {
  mkdir -p "${BUILD_SLOT%/*}" && exec 7>>"$BUILD_SLOT" || return 1
  command -v flock >/dev/null 2>&1 || return 0
  flock -n 7 && return 0
  echo "waiting for the host's build slot (${BUILD_SLOT/#"$HOME"/\~}), another build holds it" >&2
  if [ -n "${1:-}" ]; then flock -w "$1" 7 || return 75; else flock 7; fi
}

# build_scope_try <prop...>: a scope with these properties can start here, probed under a guard on a hung user bus.
build_scope_try() {
  local guard=()
  command -v timeout >/dev/null 2>&1 && guard=(timeout 10) # mechanism: a guard on a hung user bus
  "${guard[@]}" systemd-run --user --scope --quiet --collect "$@" true >/dev/null 2>&1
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

# build_jobs -> how many jobs a cargo build on this host runs: half of nproc (which counts only the CPUs of
# this process's cpuset) or of build_cpus when that holds fewer, at least 1, and no more than the memory
# budget holds at BUILD_JOB_MB each. build_argv gives it to a build of our own tools, session-preflight.sh to
# a Claude session's own cargo runs. Why half: at cargo's default (every CPU) a cold build held ctl-hel1 at
# load 8.78 on 4 CPUs (hc-2223); nice does not lower the load average, the job count does.
build_jobs() {
  local n c mem cap cpus jobs
  mem=$(build_mem_mb)
  cpus=$(build_cpus)
  n=$(nproc 2>/dev/null || getconf _NPROCESSORS_ONLN 2>/dev/null)
  case $n in '' | *[!0-9]*) n=2 ;; esac
  if [ -n "$cpus" ]; then
    c=$(tr ', ' '\n\n' <<<"$cpus" | awk -F- 'NF == 1 && $1 != "" { n++ } NF == 2 { n += $2 - $1 + 1 } END { print n + 0 }')
    [ "$c" -lt 1 ] || [ "$c" -ge "$n" ] || n=$c
  fi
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
# Run it as "${BUILD_ARGV[@]}", under the caller's own time cap if it has one.
build_argv() {
  local jobs=$1 mem cpus pin=()
  shift
  mem=$(build_mem_mb)
  cpus=$(build_cpus)
  [ -z "$cpus" ] || pin=(-p "AllowedCPUs=$cpus")
  case $jobs in '' | *[!0-9]* | 0) jobs=$(build_jobs) ;; esac
  if command -v choom >/dev/null 2>&1; then set -- choom -n 1000 -- "$@"; fi
  if [ -n "$mem" ] && [ -S "${XDG_RUNTIME_DIR:-/nonexistent}/bus" ] && command -v systemd-run >/dev/null 2>&1 && build_scope_ok; then
    [ -z "$cpus" ] || build_pin_ok "$cpus" || pin=()
    set -- systemd-run --user --scope --quiet --collect -p "MemoryMax=${mem}M" -p MemorySwapMax=0 "${pin[@]}" "$@"
  fi
  idle_argv "$@"
  BUILD_ARGV=(env CARGO_BUILD_JOBS="$jobs" "${IDLE_ARGV[@]}")
}

# idle_argv <cmd...>: sets IDLE_ARGV to <cmd> at nice 19 and in the idle IO class, the priority every
# build runs at (build_argv), and the one for a host-wide step that yields to sessions without a build's
# scope or job cap (dotfiles-autopull's dotfiles-deploy). ionice -t runs it even where the class cannot
# be set; macOS has no ionice. Why: autopull's deploy ran at nice 0 every pass, 84 to 98% of a core for
# 45s+ on ctl-hel1's 4 CPUs (2026-12-18, hc-2234).
idle_argv() {
  if command -v ionice >/dev/null 2>&1; then set -- ionice -c3 -t "$@"; fi
  IDLE_ARGV=(nice -n 19 "$@")
}
