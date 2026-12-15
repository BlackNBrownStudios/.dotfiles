# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# agent-store.sh - the one place a shell tool gets the path of a ~/.agent store. The registry
# .config/agent-stores/stores.json names every store and the file that writes it; this resolves a
# name against it, so a store nobody registered has no path, and a write goes only through its
# writer. agent-core's `store` module is the Rust side, agent_store.py the Python one, `agent-store-check` the check that counts
# every file still spelling a store path by hand. How to add a store: ARCHITECTURE.md, "Stores".
#
#   store_root                    the store: $AGENT_STORE_DIR, else ~/.agent
#   notes_root                    the notes vault, store-sync's second store: $NOTES_DIR, else ~/.notes
#   store_dir <name> [--write]    <root>/<name>; exit 2 for a name the registry lacks, 3 for --write
#                                 from a file the store does not name as its writer
#
# The writer is the file whose code calls store_dir (BASH_SOURCE), matched by its path inside its
# repo. `private:<path>` names one in the private overlay; `skill:<name>` is a session writing by
# hand under that skill, which no script resolves for writing. caller.sh says what kind of process
# runs (human, session, dispatch), not which file asks, so it cannot answer this.

# Loaded once a shell: a lib that needs this one sources it only while store_dir is undefined, so a tool that
# loads six libs reads it and the registry once, not six times (each load was two forks and a jq; ar-8600).
declare -F store_dir >/dev/null && return 0

# _as_real <path> -> _AS_REAL, the physical path of a file, with no exec: only a symlinked file costs a
# readlink, a directory is resolved by a subshell's cd -P. Set, not printed, so a caller pays one fork, not two.
_as_real() {
  local p=$1 d
  if [[ -L $p ]]; then _AS_REAL=$(readlink -f -- "$p"); return 0; fi
  [[ $p == */* ]] || p=./$p
  d=$(cd -P -- "${p%/*}/" 2>/dev/null && pwd -P) || { _AS_REAL=$1; return 0; }
  _AS_REAL="${d%/}/${p##*/}"
}
_as_real "${BASH_SOURCE[0]}"
_AGENT_STORE_LIB=${_AS_REAL%/*}

# store_registry -> the registry's path: $AGENT_STORES_REGISTRY (tests), else the one in the repo
# this file sits in, which is also what stow links at ~/.config/agent-stores/stores.json.
store_registry() { _as_registry; printf '%s\n' "$_AS_REGPATH"; }
# _as_registry -> _AS_REGPATH, the same path store_registry prints, with no fork for a caller inside a function
_as_registry() { _AS_REGPATH=${AGENT_STORES_REGISTRY:-$_AGENT_STORE_LIB/../../.config/agent-stores/stores.json}; }

# store_prime -- read the registry once, in the shell that sources this file, so each store_dir inside a
# $(...) finds its store's writers in the inherited table instead of forking a jq of its own: a tool that
# loads settings, plans, machine-mode and asks asked it five times. The table is per process, as settings.sh's is; it holds the registry path it was
# read from; a registry named later (a test's AGENT_STORES_REGISTRY), a store the table lacks or a missing jq
# fall back to store_dir's own read, so a priming that finds nothing changes nothing.
declare -gA _AS_WRITERS=()
_AS_REG=''
store_prime() {
  local reg out line name rest
  _as_registry; reg=$_AS_REGPATH
  _AS_WRITERS=() _AS_REG=''
  command -v jq >/dev/null && [[ -r $reg ]] || return 0
  out=$(jq -r '.stores | to_entries[] | select(.value != null and .value != false)
    | .key + "\u001f" + ([.value | (.writers // [.writer])[] | select(. != null)] | join("\u001f"))' "$reg" 2>/dev/null) || return 0
  while IFS= read -r line; do
    name=${line%%$'\x1f'*}
    rest=${line#"$name"}
    # `known`, then the writers one a line, as store_dir's own read gives them.
    _AS_WRITERS[$name]="known${rest//$'\x1f'/$'\n'}"
  done <<<"$out"
  _AS_REG=$reg
}

store_root() { printf '%s\n' "${AGENT_STORE_DIR:-$HOME/.agent}"; }

notes_root() { printf '%s\n' "${NOTES_DIR:-$HOME/.notes}"; }

store_dir() {
  local name="${1-}" mode="${2-}" reg writers caller w
  [ -n "$name" ] || { echo "store_dir: usage: store_dir <name> [--write]" >&2; return 2; }
  case "$mode" in '' | --write) ;; *) echo "store_dir: unknown flag '$mode'" >&2; return 2 ;; esac
  _as_registry; reg=$_AS_REGPATH
  command -v jq >/dev/null || { echo "store_dir: jq is not installed, so the registry cannot be read" >&2; return 2; }
  [ -r "$reg" ] || { echo "store_dir: cannot read the registry $reg" >&2; return 2; }
  # One line `known`, then the writers one a line; nothing when the registry has no such store.
  if [[ $_AS_REG == "$reg" && -n ${_AS_WRITERS[$name]+x} ]]; then writers=${_AS_WRITERS[$name]}
  else writers="$(jq -r --arg n "$name" '.stores[$n] // empty | "known", ((.writers // [.writer]) | map(select(. != null))[])' "$reg" 2>/dev/null)"; fi
  [ -n "$writers" ] || { echo "store_dir: no store '$name' in $reg: add it there first (ARCHITECTURE.md, Stores)" >&2; return 2; }
  if [ "$mode" = --write ]; then
    _as_real "${BASH_SOURCE[1]:-/dev/null}"
    caller=$_AS_REAL
    local ok=''
    while IFS= read -r w; do
      case "$w" in known | skill:* | '') continue ;; esac
      w="${w#private:}"
      [[ "$caller" == */"$w" ]] && { ok=1; break; }
    done <<<"$writers"
    [ -n "$ok" ] || {
      echo "store_dir: ${caller:-this shell} does not write '$name'; its writer is $(sed 1d <<<"$writers" | paste -sd, -) ($reg)" >&2
      return 3
    }
  fi
  printf '%s/%s\n' "$(store_root)" "$name"
}

store_prime
