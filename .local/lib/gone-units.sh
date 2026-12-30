# shellcheck shell=bash
# gone-units.sh - stop a user timer or path unit whose file a pull deleted, before systemd reads that it
# is gone. A daemon-reload that finds an active one without its file fails it (`Unit to trigger vanished`,
# result resources), and systemd-user-failed pages for a unit deleted on purpose (ci-node-apply.timer on
# hp-victus, ar-11101). The post-merge hook calls it before its reload; dotfiles-deploy before it prunes a
# link, which covers the private checkout, whose pulls run no hook.
#
# A unit that moves between the checkouts also loses its file for a while, and systemd may still hold its old
# start time once it is back, so nothing would start it. Each stop leaves a note, an empty file named after
# the unit in the user's runtime dir (a reboot starts every wanted unit and clears it), and each
# dotfiles-autopull pass starts a noted unit whose file is back (`agent-core autopull attach missing`,
# .local/src/fleet/src/core_cli/autopull/units.rs back_units, which reads this dir by the same rule).

GONE_UNITS_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/gone-units"

# stop_gone_unit <path under $HOME> -> one line when it stopped the unit, on stderr when the stop failed;
# never fails the caller. Left alone: a service, which runs on to its end without its file; a unit whose
# file still resolves; one that is not active; and one this user's manager loaded from another path, so a
# scratch $HOME never stops a live unit.
stop_gone_unit() {
  local path=$1 unit=${1##*/}
  case "$path" in .config/systemd/user/"$unit") ;; *) return 0 ;; esac
  case "$unit" in *.timer | *.path) ;; *) return 0 ;; esac
  [ ! -e "$HOME/$path" ] && command -v systemctl >/dev/null 2>&1 || return 0
  [ "$(systemctl --user show "$unit" -p FragmentPath --value 2>/dev/null)" = "$HOME/$path" ] || return 0
  [ "$(systemctl --user show "$unit" -p ActiveState --value 2>/dev/null)" = active ] || return 0
  if systemctl --user stop "$unit" 2>/dev/null; then
    mkdir -p "$GONE_UNITS_DIR" && : >"$GONE_UNITS_DIR/$unit"
    echo "stopped $unit, its unit file is gone"
  else
    echo "$unit lost its unit file and could not be stopped: systemctl --user stop $unit" >&2
  fi
  return 0
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
