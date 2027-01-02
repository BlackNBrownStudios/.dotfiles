# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# git-locks.sh - the rule for a lock file a killed git left in .git, for dotfiles-autopull (the stowed
# checkouts). store-sync's stores use its Rust form, the fleet crate's store_sync/git_lock.rs; a change to one is a change to both.
# A git killed mid-write leaves its lock, and every later write of that ref or index fails: razer-laptop's
# ~/.dotfiles stood 8 commits back behind a dead HEAD.lock on 2026-12-28 (ar-11758).

# A lock older than this is a leftover when no process holds it open and no git runs in its checkout.
GIT_LOCK_DEAD_MIN=10

# git_lock_clear <lock file> -> removes a dead lock; one line on stdout says what it did or why it stays.
# rc 0 removed, 1 it stays (young, held open, or a git runs there), 2 it stays because there is no fuser to ask.
# An open file is not proof enough: `git commit -a` closes index.lock and keeps it while its editor is open.
# git runs from the top of its checkout, and fuser lists a process by its directory. Bash 3.2 safe (macOS).
git_lock_clear() {
  local lk=$1 top=${1%%/.git/*} at pid
  [ -n "$(find "$lk" -maxdepth 0 -mmin +"$GIT_LOCK_DEAD_MIN" 2>/dev/null)" ] ||
    { echo "$lk is under ${GIT_LOCK_DEAD_MIN}m old, so it stays"; return 1; }
  command -v fuser >/dev/null 2>&1 ||
    { echo "$lk is over ${GIT_LOCK_DEAD_MIN}m old, and with no fuser to check for a holder it stays"; return 2; }
  [ -z "$(fuser "$lk" 2>/dev/null)" ] || { echo "$lk is held by a running process, so it stays"; return 1; }
  for pid in $(fuser "$top" 2>/dev/null); do
    case "$(ps -o comm= -p "$pid" 2>/dev/null)" in
      git | */git) echo "$lk stays while git runs in $top (pid $pid)"; return 1 ;;
    esac
  done
  at=$(date -r "$lk" '+%Y-%m-%d %H:%M:%S' 2>/dev/null || echo 'an unknown time')
  rm -f "$lk" 2>/dev/null || { echo "$lk is dead and could not be removed"; return 1; }
  echo "removed $lk, left at $at by a git that no longer holds it"
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: dispatch
