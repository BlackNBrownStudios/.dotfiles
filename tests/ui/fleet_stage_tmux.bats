#!/usr/bin/env bats
# Tier 3: `fleet-sessions` copies each session's stage and labels onto its tmux window
# (`store publish`), and .tmux.conf's @fleet_fmt and window trees render them, against REAL tmux servers under the
# sandbox's $TMUX_TMPDIR, inside the container and nowhere else (shepherd_lease.bats pattern).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_passthrough_shim

  export FLEET_SHEPHERD_DIR="$HOME/.agent/shepherd"
  export FLEET_LEASE=false   # not the holder: publishing sets the windows and copies nothing to a metrics file or a worker
  SRV="batsfleet$$"
  t new-session -d -s one
  t new-window -d -t '=one:'
  t new-session -d -s two
  # A stage left on a window whose session has gone, by an earlier tick.
  t set-option -w -t '=two:0' @fleet_stage DONE
  # The repo's own format, not a copy.
  t set-option -g @fleet_fmt "$(sed -n "s/^set -g @fleet_fmt '\(.*\)'$/\1/p" "$REPO_ROOT/.tmux.conf")"
  DOC="$SANDBOX/state.json"
  jq -n --arg s "$SRV" '{sessions: [
    {session_id: "a", target: "\($s)/one:0", bucket: "STALLED", labels: ["manual"]},
    {session_id: "b", target: "\($s)/one:1", bucket: "WORKING", labels: []}]}' > "$DOC"
}

# publish: what a --write does with its new document.
publish() { "$REPO_ROOT/.local/bin/fleet-sessions" store publish --state "$DOC"; }

teardown() {
  tmux_kill_named "${SRV:-}"
  return 0
}

t() { "$REAL_TMUX" -L "$SRV" -f /dev/null "$@"; }
# shown <window>: what @fleet_fmt renders there, styles stripped.
shown() { t display-message -p -t "$1" '#{E:@fleet_fmt}' | sed 's/#\[[^]]*\]//g'; }

@test "a tick puts stage and labels on each session's window and clears a window with none" {
  [ -n "$(t display-message -p '#{@fleet_fmt}')" ] || fail "@fleet_fmt not found in .tmux.conf"
  publish
  assert_equal "$(t show-options -wv -t '=one:0' @fleet_stage)" STALLED
  assert_equal "$(t show-options -wv -t '=one:0' @fleet_labels)" manual
  assert_equal "$(t show-options -wv -t '=one:1' @fleet_stage)" WORKING
  assert_equal "$(t show-options -wqv -t '=one:1' @fleet_labels)" ''
  assert_equal "$(t show-options -wqv -t '=two:0' @fleet_stage)" ''
  assert_equal "$(shown '=one:0')" 'STALLED [manual] '
  assert_equal "$(shown '=one:1')" ''
}

@test "a worker marks its own windows from the copy it was sent, past tmux's argument limit" {
  # 300 closed windows first: as one command line this is "command too long", and a missing target ends the chain.
  jq --arg s "$SRV" '.sessions = [range(300) | {session_id: "x\(.)", target: "\($s)/closed-session-\(.):0", bucket: "WORKING", labels: ["stay"]}] + .sessions' \
    "$DOC" > "$DOC.big"
  FLEET_STATE_FILE="$DOC.big" run "$REPO_ROOT/.local/bin/fleet-sessions" store windows
  assert_success
  refute_output --partial failed
  assert_equal "$(t show-options -wv -t '=one:0' @fleet_stage)" STALLED
  assert_equal "$(t show-options -wv -t '=one:0' @fleet_labels)" manual
  assert_equal "$(t show-options -wqv -t '=two:0' @fleet_stage)" ''
}

@test "a label change lands on the window at once, without a tick" {
  publish
  export FLEET_STATE_FILE="$DOC"
  # the live session `label` resolves b to
  printf '#!/bin/sh\necho %s\n' "'{\"session_id\":\"b\",\"target\":\"$SRV/one:1\"}'" > "$SANDBOX/bin/panel-b"
  chmod +x "$SANDBOX/bin/panel-b"
  export AGENT_PANEL="$SANDBOX/bin/panel-b"
  run "$REPO_ROOT/.local/bin/fleet-sessions" store label -- b +quality:x
  assert_success
  assert_output quality:x
  assert_equal "$(t show-options -wv -t '=one:1' @fleet_labels)" quality:x
  run "$REPO_ROOT/.local/bin/fleet-sessions" store label -- b -quality:x
  assert_equal "$output" -
  assert_equal "$(t show-options -wqv -t '=one:1' @fleet_labels)" ''
}

# tree_bind <key>: the command tmux itself holds for that key's prefix bind. The whole table is
# listed: tmux 3.7b prints a listing of one key as a status message, not on stdout.
tree_bind() { t list-keys -T prefix | sed -nE "s/^bind-key +(-r +)?-T prefix +$1 +//p"; }

@test "Prefix+w and Prefix+C-w end a window's row in its stage and labels, and leave a bare row alone" {
  grep -E '^%hidden TREE_FMT=|^bind .*choose-tree' "$REPO_ROOT/.tmux.conf" > "$SANDBOX/tree.conf"
  assert_equal "$(wc -l < "$SANDBOX/tree.conf")" 3
  t source-file "$SANDBOX/tree.conf"
  t select-pane -t '=one:0.0' -T busy
  t select-pane -t '=one:1.0' -T quiet
  t rename-window -t '=one:0' w0
  t rename-window -t '=one:1' w1
  publish

  # Run the bind's own words through list-windows, which takes the same -F and -f as the tree.
  local all tagged
  all="$(tree_bind w)" tagged="$(tree_bind C-w)"
  assert_equal "${all%% *}" choose-tree
  assert_equal "${tagged%% *}" choose-tree
  printf '%s\n' "${all/choose-tree -Zw/list-windows -t =one:}" > "$SANDBOX/all.conf"
  printf '%s\n' "${tagged/choose-tree -Zw/list-windows -t =one:}" > "$SANDBOX/tagged.conf"

  run bash -c "sed 's/#\[[^]]*\]//g' <<<\"\$('$REAL_TMUX' -L '$SRV' source-file '$SANDBOX/all.conf')\""
  assert_line --regexp '^w0.* \(1 panes\) "busy" STALLED \[manual\] $'
  # Negative control: WORKING with no label adds nothing, not even a space.
  assert_line --regexp '^w1.* \(1 panes\) "quiet"$'

  run bash -c "sed 's/#\[[^]]*\]//g' <<<\"\$('$REAL_TMUX' -L '$SRV' source-file '$SANDBOX/tagged.conf')\""
  assert_line --partial '[manual]'
  refute_line --partial '"quiet"'
}
