# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# machine-mode.sh - the machine mode in force, the level it sets and the clock hours, for every
# script that reads them: machine-mode (the one writer of the mode) and fleet-dispatch, which scales
# its start limit by the level where it reads it. The scaling is agent_core::machine_mode, through
# `agent-core machine-mode scale` (level_scale below); claude-acct calls the same module in process.
#
# The clock: the hours file names the day's parts, each a window and the mode it runs in.
#
# The mode is the state file's MACHINE_MODE, or the modes file's last row when none is set or the
# one set is no longer listed. Its level is that row's level column. What a level multiplies is
# the levels file; the confs keep their own numbers as the mid baseline. Usage and
# troubleshooting: .local/src/docs/machine-mode.md
#
# The rest stays bash (keep: the writer CLI's own reads of the modes, hours and state files, of
# fleet-presence, and current_mode and machine_level). The CLI and machine-clock.timer run on every
# host, one with no fleet binary included, so the mode and level read there needs no build;
# machine_level.bats pins both to `agent-core machine-mode mode` and `level`. Only fleet-dispatch,
# a fleet host, scales by the level, so level_scale fails with 127 and the build hint without one.

# shellcheck source=agent-store.sh
declare -F store_dir >/dev/null || . "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/agent-store.sh"
_as_real "${BASH_SOURCE[0]}"
_mm_conf="${_AS_REAL%/*}/../../.config/machine-mode"
: "${MACHINE_MODE_MODES:=$_mm_conf/modes}"
: "${MACHINE_MODE_LEVELS:=$_mm_conf/levels}"
: "${MACHINE_MODE_HOURS:=$_mm_conf/hours}"
# Tried quietly at load and loudly by state_value and the machine-mode CLI: fleet-dispatch's worker verbs
# load this on an ssh PATH with no jq (the fleet-agent image smoke), where machine_level must still be defined.
MACHINE_MODE_STATE="${MACHINE_MODE_STATE:-$(store_dir machine-mode.env 2>/dev/null)}"
unset _mm_conf

mode_rows() { grep -Ev '^[[:space:]]*(#|$)' "$MACHINE_MODE_MODES"; }
mode_names() { mode_rows | cut -d'|' -f1; }
mode_row() { mode_rows | awk -F'|' -v m="$1" '$1 == m { print; found = 1 } END { exit !found }'; }
state_value() { [ -n "$MACHINE_MODE_STATE" ] || MACHINE_MODE_STATE=$(store_dir machine-mode.env) || return 0; sed -n "/^$1=/{s///p;q;}" "$MACHINE_MODE_STATE" 2>/dev/null; }

hour_rows() { grep -Ev '^[[:space:]]*(#|$)' "$MACHINE_MODE_HOURS" 2>/dev/null; }

# hhmm_in <HH:MM> <from-to> -> true when the time is inside the window, which may wrap midnight.
hhmm_in() {
  local t="${1/:/}" a="${2%-*}" b="${2#*-}"
  a="${a/:/}"; b="${b/:/}"
  t=$((10#$t)) a=$((10#$a)) b=$((10#$b))
  if [ "$a" -le "$b" ]; then [ "$t" -ge "$a" ] && [ "$t" -lt "$b" ]
  else [ "$t" -ge "$a" ] || [ "$t" -lt "$b" ]; fi
}

# clock_part [HH:MM] -> the hours row whose window holds that time (MACHINE_MODE_NOW, else now, by
# default); exit 1 when none does.
clock_part() {
  local now="${1:-${MACHINE_MODE_NOW:-$(date +%H:%M)}}" row
  while IFS= read -r row; do
    IFS='|' read -r _ w _ <<< "$row"
    hhmm_in "$now" "$w" && { printf '%s\n' "$row"; return 0; }
  done < <(hour_rows)
  return 1
}


# human_here -> rc 0 unless fleet-presence says away. Unreadable counts as here: the slower rate.
human_here() { case "$(fleet-presence 2>/dev/null)" in away*) return 1 ;; esac; return 0; }

# _mm_core VERB ARGS... - one `agent-core machine-mode` call on this shell's files, passed by name
# so an unexported one in the caller's shell still reaches it.
_mm_core() {
  command -v agent-core >/dev/null || {
    echo "machine-mode: agent-core is not on PATH; build it: cargo build --release --features front --manifest-path ~/.dotfiles/.local/src/fleet/Cargo.toml" >&2
    return 127
  }
  MACHINE_MODE_MODES="$MACHINE_MODE_MODES" MACHINE_MODE_LEVELS="$MACHINE_MODE_LEVELS" \
    MACHINE_MODE_STATE="${MACHINE_MODE_STATE-}" agent-core machine-mode "$@"
}

# current_mode -> the mode in force
current_mode() {
  local m
  m="$(state_value MACHINE_MODE)"
  if [ -n "$m" ] && mode_row "$m" >/dev/null; then printf '%s' "$m"; else mode_names | tail -1; fi
}

# machine_level -> the current mode's level, mid when its row names none
machine_level() {
  local l
  l="$(mode_row "$(current_mode)" | cut -sd'|' -f2)"
  printf '%s' "${l:-mid}"
}

# level_scale KEY VALUE [KEY VALUE ...] -> each VALUE scaled by the current level's factor for
# its KEY, space-separated. A factor of 1 or a key with no column returns the value as given; an
# integer comes back a rounded integer and a decimal at most 2 places; a nonzero value never comes
# back 0. A level the levels file does not list scales nothing and says so on stderr: a bad hand
# edit must not stop dispatch (machine_level.bats checks the real files agree).
level_scale() { _mm_core scale "$@"; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
