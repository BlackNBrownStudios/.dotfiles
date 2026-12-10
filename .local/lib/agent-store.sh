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

_AGENT_STORE_LIB="$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")"

# store_registry -> the registry's path: $AGENT_STORES_REGISTRY (tests), else the one in the repo
# this file sits in, which is also what stow links at ~/.config/agent-stores/stores.json.
store_registry() {
  printf '%s\n' "${AGENT_STORES_REGISTRY:-$_AGENT_STORE_LIB/../../.config/agent-stores/stores.json}"
}

store_root() { printf '%s\n' "${AGENT_STORE_DIR:-$HOME/.agent}"; }

notes_root() { printf '%s\n' "${NOTES_DIR:-$HOME/.notes}"; }

store_dir() {
  local name="${1-}" mode="${2-}" reg writers caller w
  [ -n "$name" ] || { echo "store_dir: usage: store_dir <name> [--write]" >&2; return 2; }
  case "$mode" in '' | --write) ;; *) echo "store_dir: unknown flag '$mode'" >&2; return 2 ;; esac
  reg="$(store_registry)"
  command -v jq >/dev/null || { echo "store_dir: jq is not installed, so the registry cannot be read" >&2; return 2; }
  [ -r "$reg" ] || { echo "store_dir: cannot read the registry $reg" >&2; return 2; }
  # One line `known`, then the writers one a line; nothing when the registry has no such store.
  writers="$(jq -r --arg n "$name" '.stores[$n] // empty | "known", ((.writers // [.writer]) | map(select(. != null))[])' "$reg" 2>/dev/null)"
  [ -n "$writers" ] || { echo "store_dir: no store '$name' in $reg: add it there first (ARCHITECTURE.md, Stores)" >&2; return 2; }
  if [ "$mode" = --write ]; then
    caller="$(readlink -f "${BASH_SOURCE[1]:-/dev/null}" 2>/dev/null)"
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
