# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# served.sh - dotfiles-autopull's order for an after round: the crates a running unit serves (agent-web) build first,
# and again before the next crate when a pass moves the head during the round (ar-12448). Why: razer-laptop's agent-web,
# built at 08:52 at the head of 08:46, ran it for 2h while #7623 to #7651 landed, as the round's five other crates waited
# about 20 min each for room and agent-web's next build waited for the round's end (2026-12-30). It reads build_at's
# locals (todo, i, key, again, once, moved) and after_head, so only dotfiles-autopull sources it.

# served_crates -> the crate lines on stdin (rust_crates') with a binary a running user unit of its name runs
# (`<bin>.service` active), each once, in their order. No systemctl (macOS): none.
served_crates() {
  local line b
  command -v systemctl >/dev/null 2>&1 || return 0
  while IFS= read -r line; do
    for b in $(cut -f2 <<<"$line"); do
      [ "$(systemctl --user show "$b.service" -p ActiveState --value 2>/dev/null </dev/null)" != active ] || { printf '%s\n' "$line" && break; }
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
# Rust or bash: Bash: glue, runs systemctl as a program to order autopull's after builds, with no store logic | carried by: stays | system: dispatch
