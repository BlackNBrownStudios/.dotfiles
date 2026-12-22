# shellcheck shell=bash
# gone-units.sh - stop a user timer or path unit whose file a pull deleted, before systemd reads that it
# is gone. A daemon-reload that finds an active one without its file fails it (`Unit to trigger vanished`,
# result resources), and systemd-user-failed pages for a unit deleted on purpose (ci-node-apply.timer on
# hp-victus, ar-11101). The post-merge hook calls it before its reload; dotfiles-deploy before it prunes a
# link, which covers the private checkout, whose pulls run no hook. The caller has sourced dotfiles-repos.sh.

# stop_gone_unit <path under $HOME> -> one line when it stopped the unit, on stderr when the stop failed;
# never fails the caller. Not stopped: a service, which runs on to its end without its file; a unit whose
# file still resolves or that the other checkout now has (a move: stopped, it would stay down unseen); and
# one this user's manager loaded from another path, so a scratch $HOME never stops a live unit.
stop_gone_unit() {
  local path=$1 unit=${1##*/} root
  case "$path" in .config/systemd/user/"$unit") ;; *) return 0 ;; esac
  case "$unit" in *.timer | *.path) ;; *) return 0 ;; esac
  command -v systemctl >/dev/null 2>&1 || return 0
  for root in "$HOME" "$PUB" "$PRIV"; do [ ! -e "$root/$path" ] || return 0; done
  [ "$(systemctl --user show "$unit" -p FragmentPath --value 2>/dev/null)" = "$HOME/$path" ] || return 0
  if systemctl --user stop "$unit" 2>/dev/null; then
    echo "stopped $unit, its unit file is gone"
  else
    echo "$unit lost its unit file and could not be stopped: systemctl --user stop $unit" >&2
  fi
  return 0
}
