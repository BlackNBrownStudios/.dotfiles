# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# serving.sh - which Rust crates a long-lived process on this host runs: a running user unit of the binary's name
# (agent-web) or a tmux pane's root process (hub:board). served.sh orders and stops after builds by it (ar-12448,
# ar-12390). It reads AGENT_CORE, so only dotfiles-autopull sources it.

# pane_bins -> the name of each binary a tmux pane's root process runs from a build of the public checkout (hub:board),
# one a line: `agent-core autopull pane-bins`, the scan restart respawns those panes by. Without that verb (an agent-core
# not built yet, or older than it) none, so only units count.
pane_bins() {
  [ -x "$AGENT_CORE" ] || return 0
  "$AGENT_CORE" autopull pane-bins 2>/dev/null </dev/null || true
}

# served_crates -> the crate lines on stdin (rust_crates') with a binary a long-lived process runs: a running user unit of
# its name (`<bin>.service` active, agent-web) or a tmux pane's root (pane_bins, hub), each once, in their order.
served_crates() {
  local line b panes
  panes=$(pane_bins)
  while IFS= read -r line; do
    for b in $(cut -f2 <<<"$line"); do
      grep -qxF -- "$b" <<<"$panes" ||
        [ "$(systemctl --user show "$b.service" -p ActiveState --value 2>/dev/null </dev/null)" = active ] ||
        continue
      printf '%s\n' "$line"
      break
    done
  done | awk '!seen[$0]++'
}
# Rust or bash: Bash: glue, asks systemctl and agent-core to name the crates a unit or pane runs, with no store logic | carried by: stays | system: dispatch
