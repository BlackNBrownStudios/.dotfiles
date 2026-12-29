# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# self-reload.sh - a long-running bash process notices that the code it loaded changed on disk.
# A persistent runner (agentctl KIND=persistent, e.g. agentctl-inbox-triage --watch) holds every
# function it sourced for its whole life, so a merged fix to one of its libraries is not live until
# it starts again (2026-12-08: route.sh fixes #5243 and #5261 waited hours behind a 19:05 watcher).
# Source it first, so SELF_LOADED_AT is no later than any file the process loads after it.
#
#   self_files          every file that defined a function in this shell, one per line, sorted
#   self_stale [file]   prints the first of self_files (and [file], e.g. the script, which may
#                       define nothing itself) changed after SELF_LOADED_AT; fails when none did
#
# The caller decides what to do with a stale answer: the watcher closes its readers and execs itself
# with its own argv (agentctl-inbox-triage watch_fresh).

# shellcheck source=/dev/null
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../lib/stat.sh"

# The second this process loaded its code; never taken from the environment, so an exec starts fresh.
SELF_LOADED_AT="$(date +%s)"

self_files() {
  local had=0 f
  shopt -q extdebug && had=1
  shopt -s extdebug
  # With extdebug, `declare -F <name>` prints "<name> <line> <file>".
  for f in $(compgen -A function); do declare -F "$f"; done | cut -d' ' -f3- | grep '^/' | sort -u
  [ "$had" = 1 ] || shopt -u extdebug
}

self_stale() {
  local f m
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    m="$(stat_mtime "$f")" || continue
    [ "$m" -gt "$SELF_LOADED_AT" ] && { printf '%s\n' "$f"; return 0; }
  done < <({ self_files; [ -z "${1:-}" ] || readlink -f "$1"; } | sort -u)
  return 1
}
# Rust or bash: Rust, notes-cli | carried by: outbox: inbox-triage routing in Rust | system: notes
