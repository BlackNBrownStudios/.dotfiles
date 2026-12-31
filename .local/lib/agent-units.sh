# shellcheck shell=bash
# agent-units.sh - which systemd user units are agent batch work: one list for fleet-assess CAP_PROBE and `agent-core wt orphans` (fleet/src/wt/orphans.rs PANE_SCOPES carries the same two globs; worktree_orphans.bats pins them). A pane scope is a tmux
# pane's (tmux-spawn-*) or one `claude-acct scope` moved an agent session into (agent-*); an
# agentctl runner unit is batch work too, though no pane scope.
# shellcheck disable=SC2034  # read by the scripts that source this
AGENT_PANE_SCOPES=('tmux-spawn-*.scope' 'agent-*.scope')
AGENT_BATCH_UNITS=("${AGENT_PANE_SCOPES[@]}" 'agentctl@*.service')

# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: sessions
