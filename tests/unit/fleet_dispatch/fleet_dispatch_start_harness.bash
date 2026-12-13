# shellcheck shell=bash
# The setup and helpers fleet_dispatch_start_harness.bats and its parts share, so CI shards can spread the parts (ar-9351).

# agy_ready -- an allowlisted agy harness in lane sandbox "pub" (which masks ~/), its stubbed agy on
# PATH, and fix-menu a canary of it.
agy_ready() {
  harness_ready
  harness_sandboxed paid
  harness_set '.harnesses.agy = {source: "agy", end_classifier: "agy", headless: true, timeout_min: 180, projects: ["game"], sandbox: "pub", models: {flash: "gemini-3.8-flash-medium"}}'
  export SANDBOX_AGY_STATE="$HOME/.gemini/antigravity-cli"
  mkdir -p "$SANDBOX_AGY_STATE"
  stub agy '[ "$*" != models ] || echo "Gemini 3.8 Flash (Medium)"'   # the start runs only its /usage and models checks; ~/.local/bin, on PATH here, may hold the real one
  cp "$REPO_ROOT/.local/bin/agent-agy" "$SANDBOX/bin/agent-agy"   # copied, never linked (helpers/sandbox.bash)
  mkdir -p "$HOME/.local/lib" && cp "$REPO_ROOT/.local/lib/agy-result.jq" "$HOME/.local/lib/agy-result.jq"   # item-end reads it at its default path
  canary_item fix-menu c-7
  git init -q "$SANDBOX/repos/game"
}

# trainee_start_ready -- paid sandboxed and allowlisted to game, a trainee lane naming it (model-lane
# trainee), and t-one, a one-point tier-1 row.
trainee_start_ready() {
  harness_ready
  harness_set --arg d "$SANDBOX/oc-public" '.harnesses.paid.projects = ["game"] | .harnesses.paid.config_dir = $d'
  harness_sandboxed paid
  trainee_repo "$SANDBOX/repos/game"
  sonnet_lane
  export TRAINEE_LANE='{"candidates":[{"harness":"paid","model":"glm"}],"points":1,"reviewer":"opus","reviewer_model":"opus"}'
  agent-queue add --project game --slug t-one --priority high --tags tier1 "Fix the menu title #pts/1" >/dev/null
}
