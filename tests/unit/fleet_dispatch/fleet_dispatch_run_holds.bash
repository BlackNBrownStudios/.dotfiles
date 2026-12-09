# shellcheck shell=bash
# The setup and fixtures tests/unit/fleet_dispatch/fleet_dispatch_run_holds.bats and its _part2 to _part11 siblings load, so CI shards can spread them.

load 'common'

# share_history <capped> <other> -- items started and closed today: <capped> on game (the capped project in
# these tests, DISPATCH_PROJECT_SHARE=game:30) and <other> on app, the starts the project share counts.
# Each call's slugs carry its own call number. Why: numbered by a count of done items, a call after
# midnight UTC counted 0 and reused the first call's slug, which agent-queue refuses (CI run 47947959837).
share_history() {
  local i n; SHARE_CALLS=$((${SHARE_CALLS:-0} + 1)) n=$SHARE_CALLS
  for i in $(seq 1 "$1"); do agent-queue add --project game --slug "h-game-$n-$i" "done game $i" >/dev/null; done
  for i in $(seq 1 "$2"); do agent-queue add --project app --slug "h-app-$n-$i" "done app $i" >/dev/null; done
  agent-queue list --json 2>/dev/null | jq -r 'select(.slug | startswith("h-")) | select(.state != "done") | .slug' | while read -r s; do
    agent-queue move "$s" running >/dev/null; agent-queue move "$s" done --status ok >/dev/null
  done
  export DISPATCH_PROJECT_SHARE=game:30
}

# classes.json min_live (ar-3943): a class under its minimum of live sessions has its first item ranked
# ahead inside its bucket (agent-queue marks it `short`), and when that item waits only on run units it
# keeps the free ones like an urgent one, so light work of a class over its minimum cannot starve it.
min_live_classes() {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  # bounded: a test fixture value
  jq -n --argjson m "$1" '{on: true, window_days: 7, classes: [
    {name: "rest", share: 10, default: true},
    {name: "heavy-game", share: 10, tags: ["gamework"], min_live: $m}]}' > "$AGENT_QUEUE_CLASSES"
}

# ar-5793 (ask wkvV3B): ar-5373 waited 114m at 34-49 live against a target of 25, and tripped chain-lag (ar-4436).
# chain_phase <slug> <priority> -- <slug> queued behind a closed item, a plan phase of its own plan.
chain_phase() {
  local b="${1%-p1}"
  agent-queue add --project game --slug "$b-one" --priority high --from session "$b phase one" >/dev/null
  agent-queue move "$b-one" running >/dev/null; agent-queue move "$b-one" done --status ok >/dev/null
  printf '# %s\n\n## Phases\n\n- [ ] two\n' "$b" > "$SANDBOX/$b.md"
  agent-queue add --plan "$SANDBOX/$b.md" --project game --priority "$2" --from session --after "$b-one" >/dev/null
}

# ar-5022: each pass ends in one passes.jsonl line, {ts, outcome, gate, started, floor}, so fleet-bench never
# reads activity.log's words. The gate is held_short once, here, at the writer.
last_pass() { tail -n 1 "$HOME/.local/state/agentctl/fleet-dispatch/passes.jsonl" | jq -c 'del(.ts)'; }
