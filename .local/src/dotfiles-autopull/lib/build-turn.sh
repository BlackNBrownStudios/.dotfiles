# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# build-turn.sh - dotfiles-autopull's hold on the host's build queue (`agent-core build`, .local/src/fleet/src/build/):
# the shell keeps the ticket fd and the deploy's claim fd, so a turn spans every build of a round and ends with the
# shell, and agent-core does the rest. It reads AGENT_CORE, BUILD_DIR, BUILD_JOBS and capped, so only dotfiles-autopull
# sources it.

# front_up -> agent-core can run a build: it is there, starts, and has the build group (`build why` reads nothing).
# With `bins` it must also have the bins group, which lists the builds (rust_crates): an agent-core from before it
# can run a build and still cannot say what to build.
front_up() { "$AGENT_CORE" build why 75 >/dev/null 2>&1 && { [ "${1:-}" != bins ] || "$AGENT_CORE" bins crate-links "${REPOS[0]}" >/dev/null 2>&1; }; }

# front_ready -> 0 when AGENT_CORE (build_at's local) can run build_at's builds: the one in place, else the build tree's (an
# earlier round's, or CI's), else one built there now at build_at's rev with no turn and no cap, as fleet-bootstrap builds
# it. So a host whose agent-core is gone or broken still builds the fix, that crate's own build installs it, and a
# build of it that failed is not tried again for the round's next crate. A host that compiles nothing stops at the build tree's, and keeps its own. `front_ready bins` also wants the bins group.
front_ready() {
  local built="$BUILD_TREE/target/.local/src/release/agent-core" prev=$AGENT_CORE
  front_up "$@" && return
  [ "$AGENT_CORE" != "$built" ] && AGENT_CORE=$built || return
  front_up "$@" && return
  machine_compiles && log "~: agent-core cannot run a build, so cargo builds it first, outside the build queue" &&
  sync_tree "$rev" && (cd "$BUILD_TREE/src/.local/src" && CARGO_TARGET_DIR="$BUILD_TREE/target/.local/src" capped "$left" nice -n 19 cargo build --release --quiet -p fleet --features front --bin agent-core) >>"$LOG" 2>&1 6>&-
  front_up "$@" || { AGENT_CORE=$prev; return 1; }
}

# turn <secs|''> release|light [--next]: take this shell's build turn (`agent-core build turn`) on a ticket it holds on
# fd 7 until turn_end, so every build it runs in that turn (building) counts as one. BUILD_TICKET names the ticket; rc 75
# or 76 when it never came (build_why), and then no ticket is left. The deploy's builds take it with its claim (build_first).
turn() {
  local dot rc=0
  mkdir -p "$BUILD_DIR/runs" || return 1
  dot="$BUILD_DIR/runs/.build-${BASHPID:-$$}-$RANDOM"
  exec 7>"$dot"
  BUILD_TICKET=$(DOTFILES_AUTOPULL_BUILD_DIR="$BUILD_DIR" "$AGENT_CORE" build turn --fd 7 "$dot" ${1:+--wait "$1"} --need "$2" ${3:+--next} ${BUILD_FIRST_HELD:+--first} 6>&-) || rc=$?
  [ "$rc" = 0 ] || { exec 7>&- && rm -f "$dot" && BUILD_TICKET=''; }
  return "$rc"
}

# turn_end: let the turn go; its ticket goes with it.
turn_end() {
  [ -n "$BUILD_TICKET" ] || return 0
  exec 7>&-
  rm -f "$BUILD_TICKET"
  BUILD_TICKET=''
}

# build_why <rc> -> what kept a build from its turn
build_why() { "$AGENT_CORE" build why "$1" 2>/dev/null || echo "the build's turn could not be taken (exit $1)"; }

# build_oom <rc> <output>: a build that failed was killed for memory, its own scope's cap included, which says
# nothing of its sources: SIGKILL or systemd's stop of the scope ended cargo, or cargo says a SIGKILL ended its rustc.
build_oom() { [ "$1" -eq 137 ] || [ "$1" -eq 143 ] || { [ "$1" -ne 0 ] && grep -qF 'signal: 9, SIGKILL' <<<"$2"; }; }

# build_first: take the deploy's claim on its turn (`agent-core build claim`), held shared on fd 6 until build_first_end,
# so every build that asks for a turn meanwhile waits behind this shell's. rc 1 when a stuck holder kept it.
build_first() {
  [ -z "$BUILD_FIRST_HELD" ] && [ -x "$AGENT_CORE" ] || return 0
  mkdir -p "$BUILD_DIR" && exec 6>>"$BUILD_DIR/build.first" || return 0
  "$AGENT_CORE" build claim --fd 6 && BUILD_FIRST_HELD=1 || { exec 6>&- && return 1; }
}

# build_first_end: let the deploy's claim go.
build_first_end() {
  [ -z "$BUILD_FIRST_HELD" ] || { BUILD_FIRST_HELD='' && exec 6>&-; }
}

# building <secs> <cmd...>: a build in this shell's turn under the pass's time cap, run the one way every local Rust tool
# build runs (`agent-core build run`: its own memory-capped scope, at most BUILD_JOBS jobs, nice 19, idle IO). A
# failed build, the OOM kill of its own scope included, is retried by the next pass.
building() {
  capped "$1" "$AGENT_CORE" build run --ticket "$BUILD_TICKET" ${BUILD_JOBS:+--jobs "$BUILD_JOBS"} -- "${@:2}" 7>&- 6>&-
}
# Rust or bash: Bash: glue, holds autopull's ticket and claim on the shell's fds 6 and 7 for agent-core build turn, claim and run, with no queue logic | carried by: stays | system: dispatch
