# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# after-round.sh - dotfiles-autopull's after round: the crates no pass stages (agent-web, hub), built under after.lock
# once the pass let the pass lock go (after_build). It uses dotfiles-autopull's globals and functions (REPOS, BUILD_DIR,
# BUILD_NAMES, build_at, install_built, unlinked_tools, steps, restart_built), so only that script sources it.

# after_round -> what build_at (which installs and restarts each build as it ends, at the HEAD of that moment),
# `agent-core autopull relink` (link the installer's unlinked tools, move links off a member's old target, prune those),
# restart_built (for each tool this round did not build: a unit older than the binary on disk) and the timers step
# say for the after tools (rust_targets) at the
# public checkout's HEAD, in a build tree of their own ($BUILD_DIR/after): after_build runs it once a
# pass let the pass lock go. Each build gets AFTER_SECS, a guard on a hung one, so a slow host finishes
# the build a fleet change needs instead of cutting it at the pass's budget and starting it over. The tools that run now
# (hub, agent-web) build first, and a move of main after one built ends the round, so the next goes round from them (build_at,
# live_first); a pass that moved main stops a tail crate's build (after_preempt). A build
# the pass's own staged round failed at this head ($BUILD_DIR/failed) is not tried or said again. A round that put
# a binary in place runs the agentctl reload a pass skips while a front has none (the timers step). 77: a build gave way or main moved (after_named, after_build).
after_round() {
  local BUILT='' REBUILT='' YIELDED='' BUILD_TREE="$BUILD_DIR/after"
  git -C "${REPOS[0]}" rev-parse -q --verify 'HEAD^{commit}' >/dev/null 2>&1 || return 0
  rm -f "$BUILD_TREE/failed"
  [ ! -f "$BUILD_DIR/failed" ] || { mkdir -p "$BUILD_TREE" && cp "$BUILD_DIR/failed" "$BUILD_TREE/failed"; }
  build_at HEAD after
  keep_failed
  { [ -n "$BUILD_NAMES" ] || unlinked_tools; } | steps relink # the installer links what it asked for
  restart_built < <(rust_targets HEAD after | grep -vxF -f <(printf '%s' "$BUILT"))
  [ -z "$REBUILT" ] || steps attach timers
  [ -z "$YIELDED" ] || return 77
}

# after_head <ref> -> build_at's rev, synced and key (its locals) set anew when <ref> now names another commit: an after
# build takes the checkout's head as it starts, so a merge a pass pulled while the round built an earlier crate is in it.
# razer-laptop's 19:54 agent-web build missed #7475, merged 19:34, as its round kept the rev it started with (ar-12217).
# Succeeds when the move changed the build key, so build_at starts the round over when it already built a tool that runs now.
# shellcheck disable=SC2034 # build_at reads synced and key
after_head() {
  local now was=$key
  now=$(git -C "${REPOS[0]}" rev-parse -q --verify "$1^{commit}" 2>/dev/null) && [ "$now" != "$rev" ] || return 1
  rev=$now synced=''
  key=$(build_key "$rev")
  [ "$key" != "$was" ]
}

# after_installed <targets> -> an after build's binaries (one path a line) put in place and their units restarted as the
# build ends, so a later crate's slow, failed or killed build holds none of it back: hp-victus's fleet fronts built at
# 12:14 waited for a hub build oomd killed at 12:23 (ar-11420), and razer-laptop's agent-web built at 18:23 was restarted
# at 18:48, when the round's last crate ended (ar-12217). The relink step (no unlinked tools on its stdin) goes first, so a link still into a member's old
# target runs this build when its unit restarts.
after_installed() {
  BUILT=$1 install_built
  steps relink </dev/null
  restart_built <<<"${1%$'\n'}"
}
# Rust or bash: Bash: glue, the order of autopull's own after builds, installs and unit restarts, with no store | carried by: stays | system: dispatch
