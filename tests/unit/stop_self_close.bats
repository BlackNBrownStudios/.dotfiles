#!/usr/bin/env bats
# stop-post.d/94-self-close.sh: a dispatched session whose queue item is closed and whose close
# verdict is now is told to run /wind-down auto in that turn, rather than wait an hour for the
# shepherd to type it into a cold context. Every other session passes untouched.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  CHECK="$REPO_ROOT/.claude/hooks/stop-post.d/94-self-close.sh"
  export CLAUDE_CODE_SESSION_ATTENDED=1 AGENT_QUEUE_ITEM=item-1 AGENT_SPIN_DOWN_DIR="$SANDBOX/spin" XDG_STATE_HOME="$SANDBOX/state" CALLS="$SANDBOX/calls"
  mkdir -p "$AGENT_SPIN_DOWN_DIR" "$SANDBOX/bin"
  : > "$CALLS"
  # agent-queue show <slug> --json --sid <id>: the item's state, sessions and session, from $ITEM_STATE,
  # $ITEM_SESSIONS and $ITEM_SESSION, or exit 3 (SHOW_UNSEEN) when $ITEM_UNSEEN is set; claim only logs.
  cat > "$SANDBOX/bin/agent-queue" <<'EOF'
#!/bin/bash
echo "agent-queue $*" >> "$CALLS"
[ "$1" = claim ] && exit 0
[ "$1 $2" = "show item-1" ] || exit 1
[ -z "${ITEM_UNSEEN:-}" ] || exit 3
jq -n --arg st "$ITEM_STATE" --arg s "$ITEM_SESSIONS" --arg w "${ITEM_SESSION:-}" --arg x "${ITEM_WINDOW:-}" '{slug: "item-1", state: $st, sessions: $s, session: $w, window: $x}'
EOF
  # tmux display-message -p -t <pane> '#{session_name} #{window_id}': this pane's tmux session and
  # window, from $TMUX_SESSION_NAME and $TMUX_WINDOW_ID; exits 1 when $TMUX_FAIL is set.
  cat > "$SANDBOX/bin/tmux" <<'EOF'
#!/bin/bash
echo "tmux $*" >> "$CALLS"
[ -z "${TMUX_FAIL:-}" ] || exit 1
printf '%s %s\n' "${TMUX_SESSION_NAME:-}" "${TMUX_WINDOW_ID:-@1}"
EOF
  # fleet-sessions close --self <sid>: prints $VERDICT, exit 0 only on now.
  cat > "$SANDBOX/bin/fleet-sessions" <<'EOF'
#!/bin/bash
echo "fleet-sessions $*" >> "$CALLS"
printf '%s\nblocker: none\n' "$VERDICT"
case "$VERDICT" in now*) exit 0 ;; *) exit 1 ;; esac
EOF
  chmod +x "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/fleet-sessions" "$SANDBOX/bin/tmux"
  export AGENT_QUEUE_BIN="$SANDBOX/bin/agent-queue" FLEET_SESSIONS_BIN="$SANDBOX/bin/fleet-sessions"
  export ITEM_STATE=done ITEM_SESSIONS="other-sid sid-1" VERDICT="now: DONE PR #12 merged, tree clean"
  unset TMUX TMUX_PANE
}

why_log() { cat "$XDG_STATE_HOME"/self-close/why-*.log 2>/dev/null; }

# in_window <tmux session> [window id]: run as a pane of the lab server.
in_window() { export TMUX="/tmp/tmux-1000/lab,123,0" TMUX_PANE=%5 TMUX_SESSION_NAME="$1" TMUX_WINDOW_ID="${2:-@1}" PATH="$SANDBOX/bin:$PATH"; }

stop_payload() { printf '{"session_id":"%s","stop_hook_active":%s}' "${1:-sid-1}" "${2:-false}"; }

@test "a dispatched session with its item closed and a now verdict is blocked with /wind-down auto" {
  run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  [ "$(jq -r .decision <<<"$output")" = block ]
  [[ "$(jq -r .reason <<<"$output")" == "self-close: "*"item-1"*"now: DONE PR #12 merged, tree clean"*"/wind-down auto"* ]]
  grep -qxF "fleet-sessions close --self sid-1" "$CALLS"
  grep -qxF "agent-queue show item-1 --json --sid sid-1" "$CALLS"
}

@test "hook.self-close.MODE report: the block is still printed, but the item is not claimed and no marker is written" {
  printf 'hook.self-close.MODE|report|0||t\n' > "$SETTINGS_OVERRIDES"
  in_window dotfiles-agent-5
  ITEM_SESSIONS="old-sid" ITEM_SESSION="lab:dotfiles-agent-5" run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  [ "$(jq -r .decision <<<"$output")" = block ]
  run grep -q "agent-queue claim" "$CALLS"
  assert_failure
  [ ! -e "$XDG_STATE_HOME/self-close/sid-1" ]
}

@test "a session the human opened (no queue item) passes and reads nothing" {
  unset AGENT_QUEUE_ITEM
  run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  [ ! -s "$CALLS" ]
}

@test "an item still running, or in review, passes without the slow close check; review says why" {
  ITEM_STATE=running run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  [ -z "$(why_log)" ]
  ITEM_STATE=review run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  ! grep -q fleet-sessions "$CALLS"
  [[ "$(why_log)" == *" sid-1 item-1 item is review, not done:"* ]]
  ITEM_STATE=review run bash "$CHECK" <<<"$(stop_payload)"
  [ "$(why_log | wc -l)" -eq 1 ]
}

@test "it blocks once per session: a resumed finished session is not told again" {
  run bash "$CHECK" <<<"$(stop_payload)"
  [ "$(jq -r .decision <<<"$output")" = block ]
  : > "$CALLS"
  run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  [ ! -s "$CALLS" ]
}

@test "an unattended (headless) run passes and reads nothing" {
  CLAUDE_CODE_SESSION_ATTENDED=0 run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  [ ! -s "$CALLS" ]
}

@test "an item that does not name this session (an inherited env) passes without the close check, and says why" {
  ITEM_SESSIONS="other-sid" run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  ! grep -q fleet-sessions "$CALLS"
  [[ "$(why_log)" == *" sid-1 item-1 item is done but names neither this id nor session - -" ]]
}

@test "a restart in the item's own tmux session, under an id the item never claimed, claims it and is blocked" {
  in_window dotfiles-agent-5
  ITEM_SESSIONS="old-sid" ITEM_SESSION="lab:dotfiles-agent-5" run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  [ "$(jq -r .decision <<<"$output")" = block ]
  grep -qxF "tmux display-message -p -t %5 #{session_name} #{window_id}" "$CALLS"
  grep -qxF "agent-queue claim item-1 --sid sid-1" "$CALLS"
  grep -qxF "fleet-sessions close --self sid-1" "$CALLS"
}

# ar-9019 (2026-12-11): dispatch sent a reopened red's new run into the session of its first, landed run before
# the new start reached this clone or origin; the hook claimed the new id onto the first run's done copy.
@test "this run's start not yet on this clone or origin (show exits 3) passes: nothing is claimed onto an earlier run's done copy" {
  in_window dotfiles-agent-5
  ITEM_UNSEEN=1 ITEM_SESSIONS="old-sid" ITEM_SESSION="lab:dotfiles-agent-5" run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  run grep -E "agent-queue claim|fleet-sessions" "$CALLS"
  assert_failure
  [ ! -e "$XDG_STATE_HOME/self-close/sid-1" ]
}

@test "a hand start in a shared tmux session matches only its own window" {
  in_window dotfiles @7
  ITEM_SESSIONS="old-sid" ITEM_SESSION="lab:dotfiles" ITEM_WINDOW=@7 run bash "$CHECK" <<<"$(stop_payload)"
  [ "$(jq -r .decision <<<"$output")" = block ]
  : > "$CALLS"
  in_window dotfiles @9
  ITEM_SESSIONS="old-sid" ITEM_SESSION="lab:dotfiles" ITEM_WINDOW=@7 run bash "$CHECK" <<<"$(stop_payload sid-2)"
  assert_success
  assert_output ''
  ! grep -q -e "agent-queue claim" -e fleet-sessions "$CALLS"
  [[ "$(why_log)" == *"sid-2 item-1 item is done but names neither this id nor session lab:dotfiles @9" ]]
}

@test "a tmux that fails leaves the session unmatched, and the item passes" {
  in_window dotfiles-agent-5; export TMUX_FAIL=1
  ITEM_SESSIONS="old-sid" ITEM_SESSION="lab:dotfiles-agent-5" run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  ! grep -q fleet-sessions "$CALLS"
  [[ "$(why_log)" == *"names neither this id nor session - -" ]]
}

@test "a keep verdict on a session matched by its window claims nothing" {
  in_window dotfiles-agent-5
  VERDICT="keep: unlanded work: PR #12 open" ITEM_SESSIONS="old-sid" ITEM_SESSION="lab:dotfiles-agent-5" run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  grep -qxF "fleet-sessions close --self sid-1" "$CALLS"
  ! grep -q "agent-queue claim" "$CALLS"
}

@test "negative control: a claude in another tmux session with the same inherited item is not matched" {
  in_window dotfiles-agent-6
  ITEM_SESSIONS="old-sid" ITEM_SESSION="lab:dotfiles-agent-5" run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  ! grep -q -e "agent-queue claim" -e fleet-sessions "$CALLS"
  [[ "$(why_log)" == *"names neither this id nor session lab:dotfiles-agent-6 @1" ]]
}

@test "a keep or after verdict passes, the shepherd stays the backstop, and the verdict is logged" {
  VERDICT="keep: unlanded work: PR #12 open" run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  VERDICT="after: close its item" run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  [[ "$(why_log)" == *"item-1 close --self: keep: unlanded work: PR #12 open"* ]]
  [[ "$(why_log)" == *"item-1 close --self: after: close its item"* ]]
}

@test "a Stop already blocked this turn, or one with wind-down armed, passes and reads nothing" {
  run bash "$CHECK" <<<"$(stop_payload sid-1 true)"
  assert_success
  assert_output ''
  : > "$AGENT_SPIN_DOWN_DIR/sid-1.request"
  run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
  [ ! -s "$CALLS" ]
}

@test "an unknown item or a broken queue passes" {
  AGENT_QUEUE_ITEM=gone run bash "$CHECK" <<<"$(stop_payload)"
  assert_success
  assert_output ''
}
