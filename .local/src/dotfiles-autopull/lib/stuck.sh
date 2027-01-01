# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# stuck.sh - dotfiles-autopull's count of the passes in a row that left a checkout where it was, published for
# node-exporter so a host whose checkout cannot move pages, whatever its lease role (home-config's DotfilesPullStuck,
# hc-2523). Why: the mac-mini sat 385 commits behind for days with its LaunchAgent loaded and exiting 0, and the one read
# of a behind checkout (fleet-node ready) runs only on a lease home, which the mini is not. It runs pull and reads REPOS,
# CACHE_DIR and write_stamp, so only dotfiles-autopull sources it.

# pass_pull <checkout> -> pull's lines in $line, PASS_MOVED set when it fast-forwarded, and the checkout's stuck count
# moved (stuck).
pass_pull() {
  line=$(pull "$1" 6>&-)
  # shellcheck disable=SC2034 # read by dotfiles-autopull's stage_build
  [[ "$line" != *": fast-forwarded "* ]] || PASS_MOVED=1
  stuck "$1" "${line##*$'\n'}"
}

# stuck <checkout> <pull's last line>: $CACHE_DIR/stuck-<checkout> holds "<head> <passes>", the passes in a row that
# ended with the checkout at <head> and not on its upstream. A pass that moved it or found it current resets it to 0;
# every other outcome counts, a failed fetch, files in the way and a held build alike, since each leaves the host on old
# code. A count for another head is a streak a move already ended. Then the counts go to node-exporter (stuck_metric).
stuck() {
  local f="$CACHE_DIR/stuck-${1##*/}" head was='' n=''
  case "$2" in
    *": fast-forwarded "* | *" already current at "*) head=- n=0 ;;
    *)
      head=$(git -C "$1" rev-parse HEAD 2>/dev/null) || head=-
      read -r was n 2>/dev/null <"$f"
      [[ "$was" == "$head" && "$n" =~ ^[0-9]+$ ]] || n=0
      n=$((n + 1))
      ;;
  esac
  mkdir -p "$CACHE_DIR" 2>/dev/null
  write_stamp "$f" "$head $n"
  stuck_metric
}

# stuck_metric: every checkout's count as the gauge dotfiles_autopull_stuck_passes{checkout}, in dotfiles_autopull.prom,
# replaced whole so node-exporter never reads half of it. The dir is $DOTFILES_AUTOPULL_TEXTFILE_DIR when the host's role
# names one (a Mac's, home-config roles/fleet-worker), else the collector's own ($PROM_TEXTFILE_DIR, or the first of dirs that exists), so a --now pass,
# which runs outside the role's unit, publishes too. Why: only the unit's pass did, and it skips while another pass holds
# the lock, so the gauge read 232 for a checkout that had moved (the workstation, 2027-01-01, ar-13373). With no
# collector nothing is written, and a dir it cannot write is logged. dirs is DIRS of fleet-base's promtext.rs, which
# prom_textfile.bats holds it to: this file cannot ask agent-core, whose broken build is what the gauge may report.
stuck_metric() {
  local r n out d list dir=${DOTFILES_AUTOPULL_TEXTFILE_DIR:-}
  local dirs=/var/lib/node_exporter/textfile:/var/lib/node-exporter-textfile
  IFS=: read -ra list <<<"${PROM_TEXTFILE_DIR:-$dirs}"
  for d in "${list[@]}"; do [ -n "$dir" ] || [ ! -d "$d" ] || dir=$d; done
  [ -n "$dir" ] || return 0
  # A dir the pass cannot write would leave the host with no gauge and so no page; the log says so.
  [ -d "$dir" ] && [ -w "$dir" ] || { log "stuck: $dir is not a dir this user can write, so dotfiles_autopull_stuck_passes is not published"; return 0; }
  out='# HELP dotfiles_autopull_stuck_passes Passes in a row that left the checkout off its upstream at one HEAD (dotfiles-autopull)'
  out+=$'\n''# TYPE dotfiles_autopull_stuck_passes gauge'
  for r in "${REPOS[@]}"; do
    [ -d "$r/.git" ] || continue
    n=''
    read -r _ n 2>/dev/null <"$CACHE_DIR/stuck-${r##*/}"
    [[ "$n" =~ ^[0-9]+$ ]] || n=0
    out+=$'\n'"dotfiles_autopull_stuck_passes{checkout=\"${r##*/}\"} $n"
  done
  write_stamp "$dir/dotfiles_autopull.prom" "$out"
}
# Rust or bash: Bash: bootstrap, it counts the passes on a host whose Rust tools may be the broken thing it reports, so it cannot need one | carried by: stays | system: dispatch
