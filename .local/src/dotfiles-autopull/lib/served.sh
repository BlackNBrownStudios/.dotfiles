# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# served.sh - dotfiles-autopull's order for an after round: the crates a unit or a tmux pane runs (agent-web, hub) build first,
# and again before the next crate when a pass moves the head during the round (ar-12448). Why: razer-laptop's agent-web,
# built at 08:52 at the head of 08:46, ran it for 2h while #7623 to #7651 landed, as the round's five other crates waited
# about 20 min each for room and agent-web's next build waited for the round's end (2026-12-30). It reads build_at's
# locals (todo, i, key, again, once, moved), after_head and AGENT_CORE, so only dotfiles-autopull sources it. The served crates are
# `agent-core autopull served-crates` (a pane root's or an active <bin>.service unit's binary, served.rs); an agent-core not
# built yet, or older than the verb, serves none, so the round keeps rust_crates' order and preempts nothing.

# served_first -> the crate lines on stdin, the served ones first (rust_crates, after class).
served_first() {
  local all served
  all=$(cat) served=$("$AGENT_CORE" autopull served-crates <<<"$all" 2>/dev/null)
  printf '%s\n' "$served" "$all" | awk 'NF && !seen[$0]++'
}

# after_turn <ref> -> succeeds when build_at builds its current crate now, after after_head: a head that moved the Rust
# inputs (moved, kept until it is served) first puts the served crates the round built before this one ahead of it again
# (served_again), unless this crate or the one before it is such a build, so another crate builds between two of them and
# none starves. A move the round ends on is the next round's: the pass that pulled it asked for one (after_build).
# shellcheck disable=SC2034,SC2154 # build_at sets key and reads again, once and moved
after_turn() {
  local was=$key
  after_head "$1"
  [ "$key" = "$was" ] || moved=1
  [ "$again" -eq 0 ] || { again=$((again - 1)) once=1 && return 0; }
  if [ -n "$moved" ] && [ -z "$once" ]; then moved='' && ! served_again "$i" || return 1; fi
  once=''
}

# served_again <next> -> build_at's todo with the served crates it holds before the line at <next>-1 put again ahead of
# that line, i at the first of them and again their count; fails when there is none.
# shellcheck disable=SC2034 # build_at reads i and again
served_again() {
  local at=$(($1 - 1)) rq=()
  [ "$at" -gt 0 ] || return 1
  mapfile -t rq < <(printf '%s\n' "${todo[@]:0:at}" | "$AGENT_CORE" autopull served-crates 2>/dev/null)
  [ "${#rq[@]}" -gt 0 ] || return 1
  todo=("${todo[@]:0:at}" "${rq[@]}" "${todo[@]:at}")
  i=$at again=${#rq[@]}
}
# served_preempt -> after_build, finding a round running, stops that round's build when the round is a pass's (not
# --build's, named), it compiles no served crate, and a served crate's last build or CI install is of another head's inputs
# (built_key) and did not fail at HEAD (failed), so the round ends there (77) and the loop that runs it starts the next
# one at HEAD, served crates first, instead of at the end of this one. Why: razer-laptop's hub stayed the 08:59 build until
# 09:30 although #7623 was checked out at 09:14, while the round compiled kblab (2026-12-30, ar-12390). A build stopped
# AFTER_STOPS times in a row is left to end, so none starves, and after_turn puts the served crates ahead of the next crate
# instead. The pid is read again before the stop, since the checks take seconds and the build may have ended.
served_preempt() {
  local pid stops kind args rev key crate bins member rel b stale='' now
  read -r pid stops kind _ 2>/dev/null <"$AFTER_PID" && [[ "$pid" =~ ^[0-9]+$ ]] && [ "$kind" = full ] || return 0
  [ "${stops:-0}" -lt "$AFTER_STOPS" ] || return 0
  args=" $(ps -o args= -p "$pid" 2>/dev/null) "
  [[ "$args" == *" CARGO_TARGET_DIR=$BUILD_DIR/after/"* ]] || return 0
  command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH" # build_key reads rustc's version, as build_at's does
  rev=$(git -C "${REPOS[0]}" rev-parse -q --verify 'HEAD^{commit}' 2>/dev/null) || return 0
  key=$(build_key "$rev")
  while IFS=$'\t' read -r crate bins member; do
    for b in $bins; do [[ "$args" != *" --bin $b "* ]] || return 0; done
    rel=${crate#"${REPOS[0]}"/}
    ! grep -qsxF "$rev $rel $bins" "$BUILD_DIR/failed" "$BUILD_DIR/after/failed" || continue
    [ "$(cat "$(built_key "${member:-$rel}" "$BUILD_DIR/after/target/$rel")" 2>/dev/null)" = "$key $bins" ] || stale=1
  done < <(rust_crates "$rev" after | "$AGENT_CORE" autopull served-crates 2>/dev/null)
  read -r now _ 2>/dev/null <"$AFTER_PID" && [ "$now" = "$pid" ] || return 0
  [ -z "$stale" ] || stop_after "$pid" 'the served crates at a newer head'
}
# Rust or bash: Bash: glue, runs ps to order and stop autopull's after builds by agent-core's served crates, with no store logic | carried by: stays | system: dispatch
