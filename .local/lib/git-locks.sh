# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# git-locks.sh - the one rule for a lock file a killed git left in .git, for store-sync (its stores)
# and dotfiles-autopull (the stowed checkouts).
# A git killed mid-write leaves its lock, and every later write of that ref or index fails: razer-laptop's
# ~/.dotfiles stood 8 commits back behind a dead HEAD.lock on 2026-12-28 (ar-11758).

# A lock older than this that no process holds open is a leftover: a live git holds its lock for seconds.
GIT_LOCK_DEAD_MIN=10

# git_lock_clear <lock file> -> removes a dead lock; one line on stdout says what it did or why it stays.
# rc 0 removed, 1 it stays (young, or held open), 2 it stays because there is no fuser to ask for a holder.
# git closes a ref lock before renaming it, so for those the age is the guard. Bash 3.2 safe (macOS).
git_lock_clear() {
  local lk=$1 at
  [ -n "$(find "$lk" -maxdepth 0 -mmin +"$GIT_LOCK_DEAD_MIN" 2>/dev/null)" ] ||
    { echo "$lk is under ${GIT_LOCK_DEAD_MIN}m old, so it stays"; return 1; }
  command -v fuser >/dev/null 2>&1 ||
    { echo "$lk is over ${GIT_LOCK_DEAD_MIN}m old, and with no fuser to check for a holder it stays"; return 2; }
  [ -z "$(fuser "$lk" 2>/dev/null)" ] || { echo "$lk is held by a running process, so it stays"; return 1; }
  at=$(date -r "$lk" '+%Y-%m-%d %H:%M:%S' 2>/dev/null || echo 'an unknown time')
  rm -f "$lk" 2>/dev/null || { echo "$lk is dead and could not be removed"; return 1; }
  echo "removed $lk, left at $at by a git that no longer holds it"
}
