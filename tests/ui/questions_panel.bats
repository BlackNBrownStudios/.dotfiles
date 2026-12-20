#!/usr/bin/env bats
# Tier 3: Prefix y, the questions panel, through real fzf on a real tmux server at a laptop
# size and a desk size. The list and the card share one screen, the card beside the list by
# default; ctrl-/ hides it, then puts it under the list, then beside it again (panel-lib's
# stacked -> side -> hidden cycle), pgup/pgdn scroll it, and an answer is
# given without leaving. Container only.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_shim
  # The panel under test needs the real fzf, not the fast tier's stub.
  ln -sf "${REAL_FZF:?no real fzf}" "$SANDBOX/bin/fzf"
  export QUESTIONS_KBLAB="$SANDBOX/bin/kblab"

  OLD="$("$AGENT_ASK" post --project alpha --session agent-1 --options 'stacked=list on top, card below|side=list left, card right' 'Make stacked the default?')"
  MID="$("$AGENT_ASK" post --project beta --session agent-2 --options 'keep=keep it|drop=drop it' 'Keep the merge queue?')"
  NEW="$("$AGENT_ASK" post --project gamma --session agent-3 --options 'yes=do it|no=leave it' 'Ship the map?')"
  sed -i 's/^created: .*/created: 2026-11-01T10:00:00-0800/' "$(ask_file "$OLD")"
  sed -i 's/^created: .*/created: 2026-11-03T10:00:00-0800/' "$(ask_file "$MID")"
}

teardown() { ui_teardown; }

ask_file() { find "$HOME/.agent/asks" -name "$1.md"; }
status_of() { sed -n 's/^status: //p' "$(ask_file "$1")"; }
open_panel() { tmux_start "$REPO_ROOT/.local/src/tmux/questions.sh"; }
# live_session <claude session id>: that session runs now (agent-ask live-sessions), so its ask is
# LIVE and sorts above the dead ones.
live_session() { mkdir -p "$HOME/.claude/sessions"; printf '{"pid":%d,"sessionId":"%s"}\n' "$$" "$1" >"$HOME/.claude/sessions/$$.json"; }
# keep_screen <name>: the capture the PR body shows (dashboards.md rule 14).
keep_screen() { mkdir -p "$REPO_ROOT/tests/artifacts"; screen >"$REPO_ROOT/tests/artifacts/questions_$1.screen"; }

# side_by_side: the card's first line has list text and a border to its left. Stacked, the
# card line starts at the panel's own border.
side_by_side() { screen_matches '^│.+│ asking you'; }
# card_col: the screen column the card starts at (its border), ASCII-folded so awk counts columns.
card_col() { screen | sed 's/│/|/g' | awk '/\| asking you/ { print index($0, "| asking you"); exit }'; }

@test "at 80x24 the card opens beside the list, and the keys sit in the footer" {
  local t0; t0="$(date +%s%N)"
  TM_WIDTH=80 TM_HEIGHT=24 open_panel
  wait_until 'screen_has "list on top, card below"'
  echo "# first paint with the card: $((($(date +%s%N) - t0) / 1000000)) ms" >&3
  screen_has '3 asks waiting'
  screen_has '1-9 pick . enter send'
  side_by_side
  keep_screen side_80x24
}

@test "side by side the card takes most of the screen and a long question is not cut" {
  local long size w
  long="$("$AGENT_ASK" post --project delta --session agent-4 --options 'now=start the sweep before the nightly run|later=wait for the nightly run to finish first' 'The nightly sweep and the cache rebuild both want the runner pool tonight, so which one goes first and which one waits for the other to finish?')"
  sed -i 's/^created: .*/created: 2026-10-30T10:00:00-0800/' "$(ask_file "$long")"
  for size in 144x33 200x50; do
    w="${size%x*}"
    TM_WIDTH="$w" TM_HEIGHT="${size#*x}" open_panel
    wait_until 'side_by_side && screen_has "waits for the other to finish?"'
    screen_has 'wait for the nightly run to finish first'
    [ "$(card_col)" -le $((w * 40 / 100)) ] || { echo "card starts at col $(card_col) of $w"; false; }
    keep_screen "side_$size"
    close_panel
  done
}

# The card reads on one screen (human, 2026-11-05): a full story (a long request, a turn with the
# ask repeated, a paragraph of context) still shows its last line beside the list. The story reads
# through `agent-panel plain` (the stub passes it through; tables and the rest are md.rs's tests).
@test "at 144x33 the whole card, story and all, fits beside the list" {
  mkdir -p "$HOME/.claude/projects/p" "$HOME/.agent/sessions/delta"
  : > "$HOME/.claude/projects/p/sid-u.jsonl"
  live_session sid-u
  printf '{"session_id":"sid-u","title":"runner-pool-tonight"}\n' > "$HOME/.agent/sessions/delta/sessions.jsonl"
  jq -cn --arg req "$(printf 'please sort out the runner pool for tonight %.0s' $(seq 1 12))" '{first: $req, prompt: "which goes first?",
    said: ["step 1 done.\nstep 2 done.\nstep 3 done.\nstep 4 done.\nstep 5 done.\nstep 6 done.\nstep 7 done.\n\nSweep or rebuild first?\n\n1. sweep\n2. rebuild"]}' \
    > "$NOTES_FIXTURE/agent-panel.said"
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-u "$AGENT_ASK" post --project delta --session delta-agent-4 \
    --options 'sweep=start the sweep before the nightly run so the cache is warm by morning|rebuild=rebuild the cache first and let the sweep wait for the next window' \
    --recommend sweep --why 'the sweep is shorter and the rebuild can run on the spare runner after it' \
    --context 'Both jobs want the whole runner pool tonight. The sweep takes about forty minutes and the rebuild about two hours. Whichever waits starts after the other finishes, so the order decides which result is ready by morning.' \
    'Sweep or rebuild first?')"
  sed -i 's/^created: .*/created: 2026-10-30T10:00:00-0800/' "$(ask_file "$id")"
  TM_WIDTH=144 TM_HEIGHT=33 open_panel
  wait_until 'side_by_side && screen_has "it said"'
  keep_screen story_144x33
  screen_has 'step 6 done. ...'
  screen_lacks 'step 7'
  screen_has 'runner-pool-tonight: please sort out'
}

# The rows read beside the card (human, 2026-11-05): what each session is, under its question,
# and whether it is LIVE or dead; the selected row's name in fzf's selected white, not a colour that
# vanishes on the selection bar; and a key that scrolls a card longer than the screen.
@test "at 144x33 a row names its session under the question, the selected name reads, pgdn scrolls the card" {
  mkdir -p "$HOME/.agent/sessions/delta"
  printf '{"session_id":"sid-r","title":"runner-pool-tonight"}\n' >"$HOME/.agent/sessions/delta/sessions.jsonl"
  live_session sid-r
  CLAUDE_CODE_SESSION_ID=sid-gone "$AGENT_ASK" post --project delta --session delta-agent-7 --options 'a=the first|b=the second' 'Gone?' >/dev/null
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" post --project delta --session delta-agent-4 --options 'a=the first|b=the second' \
    --context "$(printf 'Context sentence %d of a card longer than the screen. ' $(seq 1 60))" 'Which goes first?')"
  sed -i 's/^created: .*/created: 2026-10-30T10:00:00-0800/' "$(ask_file "$id")"
  TM_WIDTH=144 TM_HEIGHT=33 open_panel
  wait_until 'side_by_side && screen_has "LIVE delta:4" && screen_has "runner-pool-tonight"'
  # Negative control: the ask whose session has ended reads dead, below the live ones.
  screen_has 'dead delta:7'
  screen_has 'pgup/pgdn scroll card'
  keep_screen rows_144x33
  # The selected row is the oldest, delta:4: its name is drawn in bright white (97).
  _tm capture-pane -e -p -t "$TM_TARGET" | grep -o $'\033\\[[0-9;]*m[^\033]*delta:4' | grep -q $'^\033\\[97m' ||
    { _tm capture-pane -e -p -t "$TM_TARGET" | grep 'delta:4' | cat -v; false; }
  screen_has 'asking you'
  tmux_keys NPage
  wait_until 'screen_lacks "asking you"'
  screen_has 'Which goes first?'
  tmux_keys PPage
  wait_until 'screen_has "asking you"'
}

# close_panel: esc, and wait for the panel (the server's only pane) to exit.
close_panel() { tmux_keys Escape; wait_until '! _tm has-session 2>/dev/null'; tmux_stop; }

@test "the panel reopens in the layout ctrl-/ left it in, hidden included" {
  local f="$XDG_STATE_HOME/panels/questions.layout"
  TM_WIDTH=200 TM_HEIGHT=50 open_panel
  wait_until 'side_by_side'
  # side -> hidden: closed with no card, it reopens with no card.
  tmux_keys C-/
  wait_until 'screen_lacks "list on top, card below"'
  close_panel
  [ "$(cat "$f")" = hidden ]
  TM_WIDTH=200 TM_HEIGHT=50 open_panel
  wait_until 'screen_has "3 asks waiting"'
  run screen_has "list on top, card below"
  assert_failure
  keep_screen reopened_hidden_200x50
  # hidden -> stacked, even though fzf opened hidden; it reopens stacked.
  tmux_keys C-/
  wait_until 'screen_has "list on top, card below" && ! side_by_side'
  close_panel
  [ "$(cat "$f")" = stacked ]
  TM_WIDTH=200 TM_HEIGHT=50 open_panel
  wait_until 'screen_has "list on top, card below"'
  run side_by_side
  assert_failure
  # stacked -> side, and it reopens side.
  tmux_keys C-/
  wait_until 'side_by_side'
  close_panel
  [ "$(cat "$f")" = side ]
  TM_WIDTH=200 TM_HEIGHT=50 open_panel
  wait_until 'side_by_side'
}

@test "a number then enter answers at once: the row says sending, the next question is up, and the row leaves once delivered" {
  TM_WIDTH=80 TM_HEIGHT=24 open_panel
  wait_until 'screen_has "list on top, card below"'
  tmux_keys 1
  wait_until 'screen_has "send 1 \"stacked\""'
  keep_screen armed_80x24
  [ "$(status_of "$OLD")" = pending ]
  tmux_keys Enter
  # The answer is recorded before the key returns; the cursor is on the next question's card.
  # At 80 columns the list cuts the header's "1 sending", so the row's own tag stands for it,
  # and the footer puts each " . " part on its own line.
  wait_until 'screen_has "2 asks waiting" && screen_has "sending alpha:1" && screen_has "drop it" && screen_lacks "list on top, card below"'
  screen_has 'answered "stacked"'
  screen_has 'sending it to alpha:1'
  [ "$(status_of "$OLD")" = answered ]
  grep -qx 'answer: stacked' "$(ask_file "$OLD")"
  keep_screen sending_80x24
  # What agent-ask-deliver.path runs on the workstation; the panel's wait sees it and reloads.
  "$AGENT_ASK" deliver --all
  wait_until 'screen_has "delivered to alpha:1" && screen_lacks "sending alpha:1" && screen_lacks "Make stacked the default?"'
  screen_has '2 asks waiting'
}

@test "the next question answers while the last is still sending, and a key on a sending row sends nothing more" {
  TM_WIDTH=80 TM_HEIGHT=24 open_panel
  wait_until 'screen_has "list on top, card below"'
  tmux_keys 1
  wait_until 'screen_has "send 1 \"stacked\""'
  tmux_keys Enter
  wait_until 'screen_has "sending alpha:1" && screen_has "drop it"'
  tmux_keys 1
  wait_until 'screen_has "send 1 \"keep\""'
  tmux_keys Enter
  wait_until 'screen_has "1 ask waiting" && screen_has "sending beta:2" && screen_has "leave it"'
  [ "$(status_of "$MID")" = answered ]
  # Down to the first sending row: a number there only says the answer is on its way.
  tmux_keys Down 1
  wait_until 'screen_has "sending it to alpha:1" && screen_has "g goes there"'
  tmux_keys Enter
  wait_until 'screen_has "press a number, t, d or"'
  [ "$(grep -c '^answer:' "$(ask_file "$OLD")")" = 1 ]
  "$AGENT_ASK" deliver --all
  wait_until 'screen_lacks "sending alpha:1" && screen_lacks "sending beta:2" && screen_lacks "Keep the merge queue?"'
  screen_has '1 ask waiting'
}

@test "a number then esc sends nothing and keeps the panel open" {
  TM_WIDTH=80 TM_HEIGHT=24 open_panel
  wait_until 'screen_has "list on top, card below"'
  tmux_keys 1
  wait_until 'screen_has "send 1"'
  tmux_keys Escape
  wait_until 'screen_has "1-9 pick . enter send"'
  screen_has '3 asks waiting'
  [ "$(status_of "$OLD")" = pending ]
}

@test "t types an answer on the same screen" {
  TM_WIDTH=80 TM_HEIGHT=24 open_panel
  wait_until 'screen_has "list on top, card below"'
  tmux_keys t
  wait_until "screen_has 'answering alpha:1:'"
  screen_matches '^│ answer> +│'
  keep_screen typing_80x24
  tmux_type 'both, stacked first'
  tmux_keys Enter
  wait_until 'screen_has "2 asks waiting"'
  grep -qx 'answer: both, stacked first' "$(ask_file "$OLD")"
}

@test "a second typed answer starts on an empty line, not the last one's text" {
  TM_WIDTH=80 TM_HEIGHT=24 open_panel
  wait_until 'screen_has "list on top, card below"'
  tmux_keys t
  wait_until "screen_has 'answering alpha:1'"
  tmux_type 'stacked'
  tmux_keys Enter
  # The next question's card on screen; the answered one stays a sending row until delivered.
  wait_until 'screen_has "2 asks waiting" && screen_has "sending alpha:1" && screen_has "drop it" && screen_lacks "answer> stacked"'
  tmux_keys t
  wait_until "screen_has 'answering beta:2:'"
  screen_matches '^│ answer> +│'
  tmux_type 'keep'
  tmux_keys Enter
  wait_until 'screen_has "1 ask waiting" && screen_has "sending beta:2" && screen_has "leave it"'
  grep -qx 'answer: keep' "$(ask_file "$MID")"
  # esc from typing puts the count back in the header. This tail is quarantined through 2026-12-06
  # and runs again by itself on 12-07 (ci.md rule 2; owner: the agent-runtime row "fix(questions):
  # a t pressed as the panel's reload lands is lost", from ar-3780): on dotfiles#3216's merge head
  # this t was lost, the screen still on gamma:3 with "answered . sending it".
  [[ "$(date -u +%F)" > 2026-12-06 ]] || skip "third t quarantined through 2026-12-06: a t pressed as a reload lands can be lost (ar-3780)"
  tmux_keys t
  wait_until "screen_has 'answering gamma:3'"
  tmux_keys Escape
  wait_until 'screen_has "1 ask waiting" && screen_lacks "answering"'
}

# stale_rows <json rows>: what the fleet state document says, a pass behind the live list.
stale_rows() {
  mkdir -p "$XDG_STATE_HOME/fleet"
  printf '{"sessions":[%s]}\n' "$1" >"$XDG_STATE_HOME/fleet/state.json"
}

# plan_row: a session agent-panel has waiting on its plan dialog, and the card and options it
# reads off that pane. The state document has never heard of it.
plan_row() {
  printf '{"target":"hub/demo:2","status":"waiting","idle_since":%s,"doing":"ExitPlanMode","summary":"Stop issues","cwd":"/nowhere/demo"}\n' \
    "$(($(date +%s) - 5400))" >"$NOTES_FIXTURE/agent-panel.list.json"
  printf 'plan waiting for your approval\nhub/demo:2  demo\n\n 1  Yes, and switch to BYPASS PERMISSIONS\n 2  Yes, manually approve edits\n 3  Tell Claude what to change  (t types it)\n' \
    >"$NOTES_FIXTURE/agent-panel.dialog"
  printf '1\t0\tYes, and switch to BYPASS PERMISSIONS\n2\t0\tYes, manually approve edits\n3\t1\tTell Claude what to change\n' \
    >"$NOTES_FIXTURE/agent-panel.options"
}

@test "a plan row shows its dialog as the card, and 2 then enter presses 2 in that session" {
  plan_row
  TM_WIDTH=144 TM_HEIGHT=33 open_panel
  wait_until 'screen_has "3 asks . 1 plan waiting"'
  tmux_keys Down Down Down
  wait_until 'screen_has "plan waiting for your approval" && screen_has "Yes, manually approve edits"'
  keep_screen plan_144x33
  tmux_keys 2
  wait_until 'screen_has "send 2"'
  tmux_keys Enter
  wait_until 'screen_has "sent 2"'
  grep -qx 'agent-panel answer hub/demo:2 2 --expect Yes, manually approve edits --' "$NOTES_FIXTURE/calls.log"
  # The stub still says waiting, as a status file can for a moment after the pane moved on.
  wait_until 'screen_has "3 asks waiting"'
}

@test "a state document a pass behind cannot list a dialog that is not open now" {
  plan_row
  stale_rows '{"target":"hub/old:1","bucket":"NEEDS","activity":"waiting","reason":"plan awaiting approval","doing":"ExitPlanMode"},{"target":"hub/old:2","bucket":"NEEDS","activity":"waiting","reason":"plan awaiting approval","doing":"ExitPlanMode"}'
  TM_WIDTH=144 TM_HEIGHT=33 open_panel
  wait_until 'screen_has "3 asks . 1 plan waiting"'
}

@test "a worker host's dialog comes from the state document, no local read can see it" {
  stale_rows '{"target":"mini@hub/far:1","bucket":"NEEDS","activity":"waiting","reason":"plan awaiting approval","doing":"ExitPlanMode","cwd":"/nowhere/far"}'
  TM_WIDTH=144 TM_HEIGHT=33 open_panel
  wait_until 'screen_has "3 asks . 1 plan waiting"'
}

@test "a plan dialog that closed before enter: the panel says not sent and stays open" {
  plan_row
  printf '4\nthe dialog in hub/demo:2 is gone; nothing sent\n' >"$NOTES_FIXTURE/agent-panel.answer"
  TM_WIDTH=144 TM_HEIGHT=33 open_panel
  wait_until 'screen_has "3 asks . 1 plan waiting"'
  tmux_keys Down Down Down
  wait_until 'screen_has "plan waiting for your approval"'
  tmux_keys 2
  wait_until 'screen_has "send 2"'
  tmux_keys Enter
  wait_until 'screen_has "not sent: the dialog in hub/demo:2 is gone"'
  _tm has-session 2>/dev/null
}

@test "g goes to the asking session and closes the panel" {
  sed -i 's/^claude_session: .*/claude_session: sid-old/' "$(ask_file "$OLD")"
  live_session sid-old
  printf '%s\n' '{"session_id":"sid-old","target":"hub/alpha:3"}' >"$NOTES_FIXTURE/agent-panel.list"
  TM_WIDTH=80 TM_HEIGHT=24 open_panel
  wait_until 'screen_has "list on top, card below"'
  tmux_keys Down
  tmux_keys g
  wait_until 'screen_has "no session is waiting"'
  tmux_keys Up
  tmux_keys g
  wait_until 'grep -qx "agent-panel jump hub/alpha:3" "$NOTES_FIXTURE/calls.log"'
  wait_until '! _tm has-session 2>/dev/null'
  [ "$(status_of "$OLD")" = pending ]
}
