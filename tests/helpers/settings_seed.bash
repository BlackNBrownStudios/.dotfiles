# shellcheck shell=bash
# seed_private_confs: the private confs the settings registry's rows default from, stubbed in the sandbox
# HOME, for settings.bats, so a fleet-wide read (settings --json) has a line for each.
seed_private_confs() {
  # the model conf, model-lane's lanes.yaml (private): the lines its rows name, at their stock values
  mkdir -p "$HOME/.claude/skills/model-lane"
  printf 'mode: auto\nlanes:\n  opus: {trial_share: 3}\n  sonnet: {trial_share: 2}\n' > "$HOME/.claude/skills/model-lane/lanes.yaml"
}
