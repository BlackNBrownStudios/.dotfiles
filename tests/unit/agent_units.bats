#!/usr/bin/env bats
# .local/lib/agent-units.sh is the one list of agent batch units that fleet-assess CAP_PROBE
# and worktree.sh read; the Rust agent-hold keeps a copy, hold/lower.rs BATCH_UNITS, which the last test holds equal (ar-4869).

setup() {
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  . "$ROOT/.local/lib/agent-units.sh"
}

@test "the pane scopes are a subset of the batch units, so every reader sees the same pane globs" {
  local g
  for g in "${AGENT_PANE_SCOPES[@]}"; do
    [[ " ${AGENT_BATCH_UNITS[*]} " == *" $g "* ]] || { echo "pane scope $g is not a batch unit" >&2; return 1; }
  done
}

@test "fleet-assess CAP_PROBE lists the pane scopes from the lib" {
  run bash -c 'set -e; . "$1/.local/lib/agent-units.sh"; eval "$(grep "^CAP_PROBE=" "$1/.local/bin/fleet-assess")"; printf "%s" "$CAP_PROBE"' _ "$ROOT"
  [ "$status" -eq 0 ]
  local g
  for g in "${AGENT_PANE_SCOPES[@]}"; do
    [[ "$output" == *"\"$g\" "* ]] || { echo "CAP_PROBE does not list $g" >&2; return 1; }
  done
}

@test "the Rust agent-hold BATCH_UNITS lists the same globs as AGENT_BATCH_UNITS" {
  local rs="$ROOT/.local/src/fleet/src/hold/lower.rs" rust lib
  rust="$(sed -n '/^const BATCH_UNITS/,/^];/p' "$rs" | sed -n 's/^ *("\([^"]*\)", "\([^"]*\)"),$/\1*\2/p' | sort)"
  lib="$(printf '%s\n' "${AGENT_BATCH_UNITS[@]}" | sort)"
  [ -n "$rust" ]
  [ "$rust" = "$lib" ] || { printf 'hold/lower.rs BATCH_UNITS:\n%s\nagent-units.sh AGENT_BATCH_UNITS:\n%s\n' "$rust" "$lib" >&2; return 1; }
}
