#!/usr/bin/env bats
# .local/lib/agent-units.sh is the one list of agent batch units that fleet-assess CAP_PROBE
# and worktree.sh read (the Rust agent-hold keeps its own copy, hold/lower.rs BATCH_UNITS) (ar-4869).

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
