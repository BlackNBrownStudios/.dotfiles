# shellcheck shell=bash
# store-sync gc, sourced by .local/bin/store-sync, whose g, die and STORE it uses.

# git's own gc.auto default: gc --auto packs once about this many loose objects pile up. Tests lower it.
GC_AUTO=${STORE_SYNC_GC_AUTO:-6700} # mechanism: git's default threshold, not an operator choice
# The delta search holds a window of whole objects per thread, and git's defaults are a thread per core and no
# window limit: 24 threads held 4.1G, and the OOM killer took the gc on a 6G slice (ar-13296). Measured on that
# 4G store with 27k loose objects: 3.9G anon at the defaults, 0.8G with these, in 75s instead of 39s.
GC_BOUNDS=(-c pack.threads=2 -c pack.windowMemory=256m) # mechanism: the memory bound store-gc.service's MemoryMax rests on

# cmd_gc: the clone's git gc, run by store-gc.timer in a unit of its own. git's auto gc used to start from any
# commit, fetch or merge in the store, detached but still in its caller's cgroup. Inside agentctl@sentinel.service,
# under its 1G memory.high, pack-objects stalled about 58% of the time for over 7 minutes, host memory PSI hit 25%
# and fleet-assess held the fleet with 59% of RAM free (ar-12237). So this pass turns auto gc off in the clone's
# config, which every git there reads (gc.auto=0, and maintenance.auto=false for the maintenance tasks newer git
# runs in its place), and then runs the same gc --auto check in the foreground. g passes NO_DETACHED_EXPIRE, so
# this gc expires no reflog and so takes no HEAD.lock outside the sync lock; the timer's sync expires the
# reflog under that lock (tidy_git_dir). A failure fails the unit, which the systemd-user-failed watch pages.
cmd_gc() {
  [ $# -eq 0 ] || die "gc takes no arguments"
  [ -d "$STORE/.git" ] || exit 0   # no clone on this machine, so nothing to gc
  local kv
  for kv in gc.auto=0 maintenance.auto=false; do
    [ "$(g config --get "${kv%%=*}")" = "${kv#*=}" ] || g config "${kv%%=*}" "${kv#*=}" \
      || { echo "store-sync: could not set ${kv%%=*} in $STORE, so auto gc stays on" >&2; exit 1; }
  done
  g -c gc.auto="$GC_AUTO" -c gc.autoDetach=false "${GC_BOUNDS[@]}" gc --auto --quiet \
    || { echo "store-sync: git gc failed in $STORE" >&2; exit 1; }
}
# Rust or bash: Rust: an agent-core store-sync verb, once #7645 frees store-sync | carried by: bash-glue-after-ports | system: dispatch
