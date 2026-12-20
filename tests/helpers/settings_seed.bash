# shellcheck shell=bash
# seed_runner_confs: the private confs the settings registry's rows default from, stubbed in the sandbox
# HOME, for settings.bats and settings_answers.bats.

# A runner row's default is its own runner's conf line, and those confs are private, so a fleet-wide read
# (settings --json) needs one stub per conf-backed row: the key set to a value of its type.
seed_runner_confs() {
  local k id key
  while IFS= read -r k; do
    id=${k#runner.}; key=${id#*.}; id=${id%%.*}
    [[ "$key" == ENABLED ]] && printf 'ENABLED=yes\n' >> "$AGENTCTL_CONF_DIR/$id.conf" || printf '%s=1\n' "$key" >> "$AGENTCTL_CONF_DIR/$id.conf"
  done < <(jq -r '.settings[] | select(.conf == "runner") | .key' "$SETTINGS_REGISTRY")
  # the kpi conf, the KPI thresholds file: the buzz budget, then one line of 1 for every other bar a row reads
  mkdir -p "$HOME/.config/agentctl"
  printf 'buzzes_per_day_max=15\n' >> "$HOME/.config/agentctl/kpi-thresholds"
  while IFS= read -r k; do
    [[ "$k" == buzzes_per_day_max ]] || printf '%s=1\n' "$k" >> "$HOME/.config/agentctl/kpi-thresholds"
  done < <(jq -r '.settings[] | select(.conf == "kpi") | .key | split(".")[-1]' "$SETTINGS_REGISTRY")
  # the model conf, model-lane's lanes.yaml (private): the lines its rows name, at their stock values
  mkdir -p "$HOME/.claude/skills/model-lane"
  printf 'mode: auto\nlanes:\n  opus: {trial_share: 3, probation_share: 12}\n  sonnet: {trial_share: 2, probation_share: 8}\nfill:\n  codex:sol: {source: codex, target: 90}\n' > "$HOME/.claude/skills/model-lane/lanes.yaml"
}
