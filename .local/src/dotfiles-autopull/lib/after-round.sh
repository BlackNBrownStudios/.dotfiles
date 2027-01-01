# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# after-round.sh - dotfiles-autopull's after round: the crates no pass stages (agent-web, hub), built under after.lock
# once the pass let the pass lock go (after_build). It uses dotfiles-autopull's globals and functions (REPOS, BUILD_DIR,
# BUILD_NAMES, AFTER_SECS, build_at, build_slot_why, crate_built, ci_or_kept, install_built, steps, restart_built), so only that script sources it.

# after_round -> what build_at (which installs and restarts each build as it ends, at the HEAD of that moment),
# `agent-core autopull relink` (link the installer's unlinked tools, move links off a member's old target, prune those),
# restart_built (for each tool this round did not build: a unit older than the binary on disk) and the timers step
# say for the after tools (`bins targets`) at the
# public checkout's HEAD, in a build tree of their own ($BUILD_DIR/after): after_build runs it once a
# pass let the pass lock go. Each build gets AFTER_SECS, a guard on a hung one, so a slow host finishes
# the build a fleet change needs instead of cutting it at the pass's budget and starting it over. A build
# the pass's own staged round failed at this head ($BUILD_DIR/failed) is not tried or said again. A round that put
# a binary in place runs the agentctl reload a pass skips while a front has none (the timers step). 77: a build gave way (`bins build-named`).
after_round() {
  local BUILT='' REBUILT='' YIELDED='' BUILD_TREE="$BUILD_DIR/after"
  git -C "${REPOS[0]}" rev-parse -q --verify 'HEAD^{commit}' >/dev/null 2>&1 || return 0
  rm -f "$BUILD_TREE/failed"
  [ ! -f "$BUILD_DIR/failed" ] || { mkdir -p "$BUILD_TREE" && cp "$BUILD_DIR/failed" "$BUILD_TREE/failed"; }
  build_at HEAD after
  keep_failed
  { [ -n "$BUILD_NAMES" ] || "$AGENT_CORE" bins unlinked-tools "${REPOS[0]}"; } | steps relink # the installer links what it asked for
  restart_built < <("$AGENT_CORE" bins targets "${REPOS[0]}" HEAD after | grep -vxF -f <(printf '%s' "$BUILT"))
  [ -z "$REBUILT" ] || steps attach timers
  [ -z "$YIELDED" ] || return 77
}

# after_head <ref> -> build_at's rev, synced and key (its locals) set anew when <ref> now names another commit: an after
# build reads the checkout's head as its turn starts and again once it holds its build_slot, so a merge a pass pulled
# while the round built an earlier crate or while this one waited for its slot is in it. razer-laptop's 19:54 agent-web
# build missed #7475, merged 19:34, as its round kept the rev it started with (ar-12217); its 13:06 build on 2026-12-30
# missed #7717, pulled 12:55 in a round begun 12:53, as it waited in build_slot after reading HEAD (ar-12618).
# shellcheck disable=SC2034 # build_at reads synced and key
after_head() {
  local now
  now=$(git -C "${REPOS[0]}" rev-parse -q --verify "$1^{commit}" 2>/dev/null) && [ "$now" != "$rev" ] || return 0
  rev=$now synced=''
  key=$(build_key "$rev")
}

# after_slot <ref> <dir> <target dir> <rel> <bins> -> build_in_tree's after crate holds its build_slot turn (next: it goes once the
# deploy has built, build_admit) and build_at's rev, synced and key are those of <ref> once it got it (after_head), unless
# the crate is built at the key it read (crate_built), which takes no turn. A head that moved to a crate this round failed
# at, or that CI's binaries cover (ci_or_kept), sets skip=crate. A move of the Rust inputs sets moved, as after_turn's
# does, so the next crate puts the served crates built before it at the old head ahead of it again (ar-12448).
# build_slot's rc when no turn came.
# shellcheck disable=SC2034 # build_in_tree reads skip, after_turn moved
after_slot() {
  local was=$rev was_key=$key
  crate_built "$2" "$3" "$key" "$5" && return 0
  build_slot "$AFTER_SECS" "$CRATE_NEED" next || return
  after_head "$1"
  [ "$key" = "$was_key" ] || moved=1
  [ "$rev" != "$was" ] || return 0
  if grep -qxF "$rev $4 $5" "$BUILD_TREE/failed" 2>/dev/null || ci_or_kept after; then skip=crate; fi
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

# round_end_why <rc> <bins> [to] -> why an after round ends at this crate: it gave way to <to>, a staged build or the served
# crates at a newer head (77; the pass that stopped it runs the next round once it lets the pass lock go, after_pass, or the
# round's own loop does, served_preempt), or it waited past AFTER_SECS for a build job or room (75, 76), which each crate left
# would wait again.
round_end_why() {
  if [ "$1" -eq 77 ]; then
    echo "the build of $2 gave way to ${3:-a staged build}, and the next round finishes it"
  else
    echo "$(build_slot_why "$1") past ${AFTER_SECS}s, $2 not rebuilt and the round ends"
  fi
}
# Rust or bash: Bash: glue, the order of autopull's own after builds, installs and unit restarts, with no store | carried by: stays | system: dispatch
