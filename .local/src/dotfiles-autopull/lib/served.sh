# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# served.sh - dotfiles-autopull's order for an after round: the crates a unit or a tmux pane runs (agent-web, hub) build first,
# and again before the next crate when a pass moves the head during the round (ar-12448). Why: razer-laptop's agent-web,
# built at 08:52 at the head of 08:46, ran it for 2h while #7623 to #7651 landed, as the round's five other crates waited
# about 20 min each for room and agent-web's next build waited for the round's end (2026-12-30). It reads build_at's
# locals (todo, i, key, again, once, moved) and after_head, so only dotfiles-autopull sources it.

# pane_bins -> the name of each binary in a target/release of the public checkout's .local/src that the root process of a
# tmux pane runs (hub:board), that build or one a build since replaced (" (deleted)"), one a line. Only a pane's root
# counts: a one-shot run (kblab inside a landing) is no long-lived server (code review, ar-12390). DOTFILES_AUTOPULL_PROC
# stands in for /proc, as for `agent-core autopull restart`, which respawns those panes. No tmux: none.
pane_bins() {
  local co srv pid e
  command -v tmux >/dev/null 2>&1 || return 0
  co=$(phys "${REPOS[0]}") || return 0
  while IFS= read -r srv; do
    capped "$TMUX_SECS" tmux -L "$srv" list-panes -a -F '#{pane_pid}' </dev/null 2>/dev/null
  done < <(tmux_servers_all) | while IFS= read -r pid; do
    e=$(readlink "${DOTFILES_AUTOPULL_PROC:-/proc}/$pid/exe" 2>/dev/null) || continue
    e=${e% (deleted)}
    case $e in "$co"/.local/src/*target/release/*) printf '%s\n' "${e##*/}" ;; esac
  done | sort -u
}
TMUX_SECS=10 # mechanism: a guard on a wedged tmux server, as restart's

# served_crates -> the crate lines on stdin (rust_crates') with a binary a long-lived process runs: a running user unit of
# its name (`<bin>.service` active, agent-web) or a tmux pane's root (pane_bins, hub), each once, in their order.
served_crates() {
  local line b panes
  panes=$(pane_bins)
  while IFS= read -r line; do
    for b in $(cut -f2 <<<"$line"); do
      grep -qxF -- "$b" <<<"$panes" ||
        [ "$(systemctl --user show "$b.service" -p ActiveState --value 2>/dev/null </dev/null)" = active ] ||
        continue
      printf '%s\n' "$line"
      break
    done
  done | awk '!seen[$0]++'
}

# served_first -> the crate lines on stdin, the served ones first (rust_crates, after class).
served_first() {
  local all served
  all=$(cat) served=$(served_crates <<<"$all")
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
  mapfile -t rq < <(printf '%s\n' "${todo[@]:0:at}" | served_crates)
  [ "${#rq[@]}" -gt 0 ] || return 1
  todo=("${todo[@]:0:at}" "${rq[@]}" "${todo[@]:at}")
  i=$at again=${#rq[@]}
}
# served_preempt -> after_build, finding a round running, stops that round's build when it compiles no served crate and
# a served crate's last build is of another head's inputs (built_key_file), so the round ends there (77) and the loop that
# runs it starts the next one at HEAD, served crates first, instead of at the end of this one. Why: razer-laptop's hub
# stayed the 08:59 build until 09:30 although #7623 was checked out at 09:14, while the round compiled kblab (2026-12-30,
# ar-12390). A build stopped AFTER_STOPS times in a row is left to end, so none starves, and after_turn puts the served
# crates ahead of the next crate instead.
served_preempt() {
  local pid stops args key crate bins member rel b stale=''
  read -r pid stops _ 2>/dev/null <"$AFTER_PID" && [[ "$pid" =~ ^[0-9]+$ ]] || return 0
  [ "${stops:-0}" -lt "$AFTER_STOPS" ] || return 0
  args=" $(ps -o args= -p "$pid" 2>/dev/null) "
  [[ "$args" == *" CARGO_TARGET_DIR=$BUILD_DIR/after/"* ]] || return 0
  command -v cargo >/dev/null 2>&1 || PATH="$HOME/.cargo/bin:$PATH" # build_key reads rustc's version, as build_at's does
  key=$(build_key HEAD)
  while IFS=$'\t' read -r crate bins member; do
    for b in $bins; do [[ "$args" != *" --bin $b "* ]] || return 0; done
    rel=${crate#"${REPOS[0]}"/}
    [ "$(cat "$(built_key_file "$BUILD_DIR/after/target/$rel" "${member:-$rel}")" 2>/dev/null)" = "$key $bins" ] || stale=1
  done < <(rust_crates HEAD after | served_crates)
  [ -z "$stale" ] || stop_after "$pid" 'the served crates at a newer head'
}
# Rust or bash: Bash: glue, runs systemctl, tmux and ps and reads /proc to order and stop autopull's after builds, with no store logic | carried by: stays | system: dispatch
