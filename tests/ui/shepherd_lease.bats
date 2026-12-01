#!/usr/bin/env bats
# Tier 3: `fleet-shepherd lease` tags the tmux pane it ran in with @shepherd, against REAL
# tmux servers. The lease sweeps every server in the socket dir, so this uses
# tmux_passthrough_shim (the servers_isolation.bats pattern): two named servers under the
# sandbox's $TMUX_TMPDIR, inside the container and nowhere else.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_passthrough_shim

  SH="$REPO_ROOT/.local/bin/fleet-shepherd"
  agent_conf_seed
  export FLEET_SHEPHERD_DIR="$HOME/.agent/shepherd" FLEET_SHEPHERD_LEASE_MIN=30
  SRV_A="batsalpha$$"
  SRV_B="batsbeta$$"
  SOCK_A="$TMUX_TMPDIR/tmux-$(id -u)/$SRV_A"
  for s in one two; do t "$SRV_A" new-session -d -s "$s"; done
  for s in three; do t "$SRV_B" new-session -d -s "$s"; done
  PANE_ONE="$(t "$SRV_A" list-panes -t '=one:' -F '#{pane_id}')"
  # Two more agents in the shepherd's own session, the way a repo's session holds them.
  PANE_SIB="$(t "$SRV_A" new-window -d -P -F '#{pane_id}' -t '=one:')"
  PANE_SIB2="$(t "$SRV_A" new-window -d -P -F '#{pane_id}' -t '=one:')"
  PANE_TWO="$(t "$SRV_A" list-panes -t '=two:' -F '#{pane_id}')"
  PANE_THREE="$(t "$SRV_B" list-panes -t '=three:' -F '#{pane_id}')"
  # A tag left on another pane, on each server, by an earlier shepherd.
  t "$SRV_A" set-option -p -t "$PANE_TWO" @shepherd 1
  t "$SRV_B" set-option -p -t "$PANE_THREE" @shepherd 1
}

teardown() {
  tmux_kill_named "${SRV_A:-}" "${SRV_B:-}"
  return 0
}

t() { local srv="$1"; shift; "$REAL_TMUX" -L "$srv" -f /dev/null "$@"; }
# panel_rows <server> <home session> <home window>: every pane with agent-panel's own shepherd
# tag expression (read from tmux.rs, not a copy), the clock and the home window filled in.
panel_rows() {
  local expr
  expr="$(grep -o '#{?#{||:#{e|<:NOW,#{@shepherd}}.*,shepherd ,}' "$REPO_ROOT/.local/src/agent-core/src/tmux.rs")"
  [ -n "$expr" ] || fail "tmux.rs no longer has the shepherd expression"
  expr="${expr//NOW/$(date +%s)}"; expr="${expr//HOME_SESSION/$2}"; expr="${expr//HOME_WINDOW/$3}"
  t "$1" list-panes -a -F "#{pane_id} $expr"
}
# tag <server> <pane>: what a format in that pane reads, inherited values included.
tag() { t "$1" display-message -p -t "$2" '#{@shepherd}'; }

# lease_from <holder> [pane]: a pass run inside pane (on server A), or outside tmux.
lease_from() {
  if [ -n "${2:-}" ]; then
    TMUX="$SOCK_A,1,0" TMUX_PANE="$2" FLEET_SHEPHERD_HOLDER="$1" "$SH" lease
  else
    FLEET_SHEPHERD_HOLDER="$1" "$SH" lease
  fi
}

@test "an interactive lease tags its own pane with the expiry and clears every other one" {
  local before; before="$(date +%s)"
  run lease_from interactive "$PANE_ONE"
  assert_success
  local at; at="$(tag "$SRV_A" "$PANE_ONE")"
  [ "$at" -ge $(( before + 30 * 60 )) ] && [ "$at" -le $(( $(date +%s) + 30 * 60 )) ] ||
    fail "one carries '$at', not the lease expiry"
  assert_equal "$(tag "$SRV_A" "$PANE_TWO")" ''
  assert_equal "$(tag "$SRV_B" "$PANE_THREE")" ''
}

@test "a lease tags only the shepherd's pane in a session holding several agents" {
  run lease_from interactive "$PANE_SIB"
  assert_success
  assert_equal "$(tag "$SRV_A" "$PANE_ONE")" ''
  assert_equal "$(tag "$SRV_A" "$PANE_SIB2")" ''
  local rows
  rows="$(panel_rows "$SRV_A" hub shepherd)"
  assert_equal "$(grep -c shepherd <<<"$rows")" 1
  assert_equal "$(grep shepherd <<<"$rows" | cut -d' ' -f1)" "$PANE_SIB"
}

@test "a pass idle past its lease stays tagged while it sits in the shepherd's home window" {
  local home rows
  home="$(t "$SRV_A" new-window -d -P -F '#{pane_id}' -n shepherd -t '=two:')"
  # No live lease anywhere: the stale tag on PANE_TWO is all there is.
  rows="$(panel_rows "$SRV_A" two shepherd)"
  assert_equal "$(grep -c shepherd <<<"$rows")" 1
  assert_equal "$(grep shepherd <<<"$rows" | cut -d' ' -f1)" "$home"
  # Negative control: another home window, so nothing on this server is the shepherd.
  rows="$(panel_rows "$SRV_A" hub shepherd)"
  assert_equal "$(grep -c shepherd <<<"$rows")" 0
}

@test "the runner's pass in its tmux window is tagged too; a lease outside tmux tags nothing and still clears" {
  run lease_from runner "$PANE_ONE"
  assert_success
  [ -n "$(tag "$SRV_A" "$PANE_ONE")" ] || fail "the runner's pass pane is not tagged"
  assert_equal "$(tag "$SRV_A" "$PANE_TWO")" ''
  assert_equal "$(tag "$SRV_B" "$PANE_THREE")" ''

  t "$SRV_B" set-option -p -t "$PANE_THREE" @shepherd 1
  run lease_from interactive
  assert_success
  assert_equal "$(tag "$SRV_B" "$PANE_THREE")" ''
}

@test "the .tmux.conf formats show [shepherd] only while the lease is fresh" {
  # The conf's own lines, not a copy: @shepherd_live and the status-right that reads it.
  grep -E "^set -g (@shepherd_live|status-right) " "$REPO_ROOT/.tmux.conf" > "$SANDBOX/shepherd.conf"
  [ "$(wc -l < "$SANDBOX/shepherd.conf")" -eq 2 ] || fail "conf lines moved: $(cat "$SANDBOX/shepherd.conf")"
  t "$SRV_A" source-file "$SANDBOX/shepherd.conf"
  local now; now="$(date +%s)"
  t "$SRV_A" set-option -p -t "$PANE_ONE" @shepherd $(( now + 600 ))
  t "$SRV_A" set-option -p -t "$PANE_TWO" @shepherd $(( now - 600 ))
  assert_equal "$(t "$SRV_A" display-message -p -t "$PANE_ONE" '#{T:status-right}' | grep -c shepherd)" 1
  assert_equal "$(t "$SRV_A" display-message -p -t "$PANE_TWO" '#{T:status-right}' | grep -c shepherd)" 0
  assert_equal "$(t "$SRV_A" display-message -p -t "$PANE_SIB" '#{T:status-right}' | grep -c shepherd)" 0
}
