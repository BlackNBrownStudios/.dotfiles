# shellcheck shell=bash
# The setup and fixtures tests/unit/fleet_dispatch/fleet_dispatch_run_holds.bats and its _part* siblings load, so CI shards can spread them.

load 'common'

# share_history <game> <app> -- items started and closed today: <game> on game and <app> on app, the day's
# starts a project share once counted (it went 2026-12-18: load and cost alone bound starts).
# Each call's slugs carry its own call number. Why: numbered by a count of done items, a call after
# midnight UTC counted 0 and reused the first call's slug, which agent-queue refuses (CI run 47947959837).
share_history() {
  local i n; SHARE_CALLS=$((${SHARE_CALLS:-0} + 1)) n=$SHARE_CALLS
  for i in $(seq 1 "$1"); do agent-queue add --project game --slug "h-game-$n-$i" "done game $i" >/dev/null; done
  for i in $(seq 1 "$2"); do agent-queue add --project app --slug "h-app-$n-$i" "done app $i" >/dev/null; done
  agent-queue list --json 2>/dev/null | jq -r 'select(.slug | startswith("h-")) | select(.state != "done") | .slug' | while read -r s; do
    agent-queue move "$s" running >/dev/null; agent-queue move "$s" done --status ok >/dev/null
  done
}

# ar-5022: each pass ends in one passes.jsonl line, {ts, outcome, gate, started, floor, paced}, so fleet-bench never
# reads activity.log's words. The gate is held_short once, here, at the writer.
last_pass() { tail -n 1 "$HOME/.local/state/agentctl/fleet-dispatch/passes.jsonl" | jq -c 'del(.ts)'; }
