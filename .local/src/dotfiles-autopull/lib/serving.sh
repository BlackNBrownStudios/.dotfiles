# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# serving.sh - which Rust crates a long-lived process on this host runs: a running user unit of the binary's name
# (agent-web) or a tmux pane's root process (hub:board). served.sh orders and stops after builds by it (ar-12448,
# ar-12390). It reads REPOS, phys, capped and tmux_servers_all, so only dotfiles-autopull sources it.

# pane_bins -> the name of each binary in a target/release of the public checkout's .local/src that the root process of a
# tmux pane runs (hub:board), that build or one a build since replaced (" (deleted)"), one a line. Only a pane's root
# counts: a one-shot run (kblab inside a landing) is no long-lived server (code review, ar-12390). DOTFILES_AUTOPULL_PROC
# stands in for /proc, as for `agent-core autopull restart`, which respawns those panes. No tmux: none.
pane_bins() {
  local co srv pid e
  command -v tmux >/dev/null 2>&1 || return 0
  co=$(phys "${REPOS[0]}") || return 0
  while IFS= read -r srv; do
    capped "$TMUX_SECS" tmux -L "$srv" list-panes -a -F '#{pane_pid}' </dev/null 2>/dev/null
  done < <(tmux_servers_all) | while IFS= read -r pid; do
    e=$(readlink "${DOTFILES_AUTOPULL_PROC:-/proc}/$pid/exe" 2>/dev/null) || continue
    e=${e% (deleted)}
    case $e in "$co"/.local/src/*target/release/*) printf '%s\n' "${e##*/}" ;; esac
  done | sort -u
}
TMUX_SECS=10 # mechanism: a guard on a wedged tmux server, as restart's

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
# Rust or bash: Bash: glue, runs systemctl and tmux and reads /proc to name the crates a unit or pane runs, with no store logic | carried by: stays | system: dispatch
