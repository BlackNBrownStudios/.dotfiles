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
# the build a fleet change needs instead of cutting it at the pass's budget and starting it over. A build
# the pass's own staged round failed at this head ($BUILD_DIR/failed) is not tried or said again. A round that put
# a binary in place runs the agentctl reload a pass skips while a front has none (the timers step). 77: a build gave way (after_named).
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
# shellcheck disable=SC2034 # build_at reads synced and key
after_head() {
  local now
  now=$(git -C "${REPOS[0]}" rev-parse -q --verify "$1^{commit}" 2>/dev/null) && [ "$now" != "$rev" ] || return 0
  rev=$now synced=''
  key=$(build_key "$rev")
}

# served_crates -> the crate lines on stdin (rust_crates') with a binary a running user unit of its name serves
# (`<bin>.service` active: agent-web), each once, in their order. No systemctl (macOS): none.
served_crates() {
  local line bins b
  command -v systemctl >/dev/null 2>&1 || return 0
  while IFS= read -r line; do
    IFS=$'\t' read -r _ bins _ <<<"$line"
    for b in $bins; do
      [ "$(systemctl --user show "$b.service" -p ActiveState --value 2>/dev/null </dev/null)" = active ] || continue
      printf '%s\n' "$line"
      break
    done
  done | awk '!seen[$0]++'
}

# served_first -> the crate lines on stdin, the served ones (served_crates) first (rust_crates, after class), so a round builds the live site before
# the tools no process runs: razer-laptop's round of 2026-12-30 built agent-panel, then agent-web (ar-12448).
served_first() {
  local all served
  all=$(cat)
  served=$(served_crates <<<"$all")
  [ -n "$served" ] || { printf '%s\n' "$all"; return 0; }
  printf '%s\n' "$served"
  grep -vxF -f <(printf '%s\n' "$served") <<<"$all" || true
}

# after_turn <ref> -> succeeds when build_at builds its current crate now, after after_head: a head that moved the Rust
# inputs (moved, kept until it is served) first puts the served crates the round built before this one ahead of it again
# (served_again), unless this crate or the one before it is such a build, so another crate builds between two of them and
# none starves. A move the round ends on is the next round's: the pass that pulled it asked for one (after_build).
# shellcheck disable=SC2034 # build_at reads again, once and moved
after_turn() {
  local was=$key
  after_head "$1"
  [ "$key" = "$was" ] || moved=1
  if [ "$again" -gt 0 ]; then
    again=$((again - 1)) once=1
    return 0
  fi
  if [ -n "$moved" ] && [ -z "$once" ]; then
    moved=''
    ! served_again "$i" || return 1
  fi
  once=''
}

# served_again <next> -> build_at's todo with the served crates it holds before the line at <next>-1 put again ahead of
# that line, i at the first of them and again their count; fails when there is none. Why: razer-laptop's agent-web, built
# at 08:52 at the head of 08:46, ran it for 2h while #7623 to #7651 landed, as the round's five other crates waited about
# 20 min each for room and agent-web's next build waited for the round's end (2026-12-30, ar-12448).
# shellcheck disable=SC2034 # build_at reads i and again
served_again() {
  local at=$(($1 - 1)) rq=()
  [ "$at" -gt 0 ] || return 1
  mapfile -t rq < <(printf '%s\n' "${todo[@]:0:at}" | served_crates)
  [ "${#rq[@]}" -gt 0 ] || return 1
  todo=("${todo[@]:0:at}" "${rq[@]}" "${todo[@]:at}")
  i=$at again=${#rq[@]}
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
