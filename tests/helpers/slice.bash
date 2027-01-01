# shellcheck shell=bash
# The login user's memory slice as `agent-core build` reads it (Host::slice, Host::free_mb), under a fixture tree.

# slice_fixture <dir> <limit MiB|max> <used MiB>: points BUILD_CGROUP at <dir>, whose user slice has that limit and use:
# 1000 MiB of inactive file cache and 500 of active, 200 of that a live session's. Its room is
# limit - limit/8 - (used - 1500) - 200 MiB. user@<uid>.service holds the session, so its own 500 is no second share.
slice_fixture() {
  local mib=1048576 max=$2 slice
  slice="$1/user.slice/user-$(id -u).slice"
  local user="$slice/user@$(id -u).service"
  local live="$user/app.slice/agent-a\\x2db.scope"
  export BUILD_CGROUP="$1"
  mkdir -p "$live"
  [ "$max" = max ] || max=$((max * mib))
  echo "$max" >"$slice/memory.max"
  echo $(($3 * mib)) >"$slice/memory.current"
  printf 'anon 1\ninactive_file %d\nactive_file %d\nslab_reclaimable 0\n' $((1000 * mib)) $((500 * mib)) | tee "$slice/memory.stat" >"$user/memory.stat"
  printf 'anon 1\ninactive_file 0\nactive_file %d\n' $((200 * mib)) >"$live/memory.stat"
}

# hold_build <build dir> [jobs] [promise MiB]: a running build's ticket in <build dir>/runs, held by this shell on fd
# $HELD as a build's turn holds its own, so a build asking for a turn counts it: all the host's build jobs and no memory by default. Run
# a child that must not keep it with {HELD}>&-; it goes when the test closes the fd (exec {HELD}>&-) or ends.
hold_build() {
  mkdir -p "$1/runs"
  printf 'run 0 %s %s %s - 0\n' "$(date +%s)" "${3:-0}" "${2:-9999}" >"$1/runs/held"
  exec {HELD}>>"$1/runs/held"
  flock "$HELD"
}
