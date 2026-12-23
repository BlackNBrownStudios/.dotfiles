#!/usr/bin/env bats
# fleet-shepherd close (src/shepherd/close.rs, say.rs, takeover.rs): close_sample, say and takeover: typing /wind-down, closing a window, and the rows a pass leaves alone.
# fleet-shepherd is the scheduled shepherd's gate; every collaborator is a stub. The setup and stubs every fleet_shepherd_*.bats loads are in fleet_shepherd/common.bash.
# shard-seconds: 38 (share of fleet_shepherd.bats, 227.5 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "a CHAT row gets no pass line, close-now (close_sample types it) or not, and one that stayed after its close is not escalated either" {
  doc "[$(chat a false false 60), $(chat b false false 1440 5000 now), $(chat c false false 2000 30 after)]"
  run "$SH" due
  assert_failure
  assert_output ''
  doc "[$(chat b true false 1500)]"
  run "$SH" due
  assert_failure
  assert_output ''
  doc "[$(chat b true true 3000)]"
  run "$SH" due
  assert_failure
  assert_output ''
}

# worker_ssh: a fleet_host_run stand-in that logs the host and runs the command here; a call matching
# STUB_SSH_FAIL exits 255 as ssh does.
worker_ssh() {
  printf '%s\n' 'fleet_hosts() { :; }' 'fleet_host_run() { local h="$1"; shift; echo "$h $*" >> "$HOME/ssh.calls"' \
    '  [ -n "${STUB_SSH_FAIL:-}" ] && [[ "$*" =~ $STUB_SSH_FAIL ]] && return 255; "$@"; }' > "$SANDBOX/fleet-hosts.sh"
  export FLEET_HOSTS_LIB="$SANDBOX/fleet-hosts.sh"
}

# wrow <sid> <bucket> [extra-json]: a row on worker razer-laptop's lab server
wrow() { crow "$1" "$2" keep "$(jq -c -n --arg s "$1" --argjson x "${3:-{\}}" \
  '{target:"razer-laptop@lab/dotfiles-agent-\($s):1", host:"razer-laptop"} + $x')"; }

@test "check types /wind-down auto into a DONE or CLOSE session on a close-now verdict, /wind-down quiet into a CHAT one, then refreshes the document" {
  doc "[$(crow 1 DONE now), $(crow 2 CHAT now), $(crow 3 NEEDS now '{"own_asks":1}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  # Typed, it refreshes the document again, so the due lines (shepherd/due.rs) read those rows as close_sent.
  [ "$(wc -l < "$HOME/refresh.calls")" = 2 ]
  run typed
  assert_line 'send --wait 0 --pane lab/%1 /wind-down auto'
  assert_line 'send --wait 0 --pane lab/%2 /wind-down quiet'
  assert_line 'send --wait 0 --pane lab/%3 /wind-down auto'
  [ "$(typed | wc -l)" = 3 ]
  # No keys of its own: agent-panel send presses the Enter once the paste is drawn.
  run grep -c 'send-keys' "$HOME/tmux.calls"
  assert_output 0
  # Each is claimed through the one-per-session close claim first, never the fact ledger.
  grep -qx 'mark --close 1' "$HOME/sessions.calls"
  grep -qx 'mark --close 3' "$HOME/sessions.calls"
  ! grep -q '^mark [^-]' "$HOME/sessions.calls"
  grep -q 'close: lab/1:1 DONE: typed /wind-down auto (DONE f-1)' "$FLEET_SHEPHERD_DIR/log.md"
  grep -q 'close: lab/3:1 CLOSE: typed /wind-down auto' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "a close whose pane another send holds (agent-panel send exit 75) types no keys of its own and gives its claim back" {
  doc "[$(crow 1 DONE now)]"
  STUB_PANEL_RC=75 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed
  assert_output 'send --wait 0 --pane lab/%1 /wind-down auto'
  grep -q 'close: lab/1:1 DONE: another send held its pane; the next check types it' "$FLEET_SHEPHERD_DIR/log.md"
  # The claim goes back through fleet-sessions (a stub here), which logs the release (ar-461).
  grep -qx 'mark --release 1' "$HOME/sessions.calls"
  ! grep -q 'typed /wind-down' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -c 'send-keys' "$HOME/tmux.calls"
  assert_output 0
  # An Enter the pane did not take (exit 3) leaves the text in its box: logged as such.
  doc "[$(crow 2 DONE now)]"
  STUB_PANEL_RC=3 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  grep -q 'close: lab/2:1 DONE: typed /wind-down auto, but its Enter was not taken; the window close, 60m on if it is still due, carries it' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "close_sample reads the quiet again before it acts: a prompt since the pass read it keeps the session (2026-11-30)" {
  # hub/dotfiles:1 was closed within two minutes of the human typing: the pass read its idle first.
  fresh() { printf '{"pane":"lab/%%%s","idle_since":%s}' "$1" "$(( $(date +%s) - $2 ))"; }
  : > "$HOME/wind-down.calls"; doc "[$(crow 1 DONE now)]"
  STUB_PANEL_LIST="$(fresh 1 120)" STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(typed)" ]
  ! grep -q '^mark ' "$HOME/sessions.calls"
  grep -q 'close: lab/1:1: active since this pass read it' "$FLEET_SHEPHERD_DIR/log.md"
  # Its window close (a prompt that takes no keys) is held the same way.
  doc "[$(crow 2 DONE now)]"
  STUB_PANEL_LIST="$(fresh 2 120)" STUB_PANE='a dialog: 1. Yes  2. No' "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  # A failed list with no row for the pane is no news of activity: the verdict stands, typed as before.
  doc "[$(crow 3 DONE now)]"
  STUB_PANEL_LIST_RC=3 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed; assert_output 'send --wait 0 --pane lab/%3 /wind-down auto'
  : > "$HOME/panel.calls"
  # Negative control: quiet past the timer on the fresh read, it is typed its close as before.
  doc "[$(crow 4 DONE now)]"
  STUB_PANEL_LIST="$(fresh 4 7200)" STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed; assert_output 'send --wait 0 --pane lab/%4 /wind-down auto'
}

@test "a close-now row whose prompt takes no keys (a draft, copy mode, a dialog) has its window closed, typed nothing, handing a pass no line" {
  draft="${IDLE/$'\xc2\xa0'/$'\xc2\xa0'half a thought}"
  for screen in "$draft" 'a dialog: 1. Yes  2. No'; do
    : > "$HOME/wind-down.calls"; doc "[$(crow 1 DONE now)]"
    STUB_PANE="$screen" run checked
    refute_output --partial 'lab/1:1'
    run closes; assert_output 'close --server lab --pane %1 --sid 1'
  done
  : > "$HOME/wind-down.calls"
  STUB_IN_MODE=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes; assert_output 'close --server lab --pane %1 --sid 1'
  grep -q 'close: lab/1:1: closed its window, its prompt not idle (a draft, a dialog, tmux mode or an unreadable screen), kept in its saved scrollback (DONE f-1)' "$FLEET_SHEPHERD_DIR/log.md"
  [ -z "$(typed)" ]
  ! grep -q '^mark ' "$HOME/sessions.calls"
  # Held: a window a client shows, another program in front (an editor's unsaved buffer), a running
  # turn in the footer. Typed nothing either.
  : > "$HOME/wind-down.calls"
  STUB_SHOWN="1 1" STUB_PANE="$draft" "$SH" check >/dev/null || true
  STUB_FG=nvim STUB_PANE="$draft" "$SH" check >/dev/null || true
  STUB_PANE="${IDLE/cycle)/cycle) · esc to interrupt}" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  [ -z "$(typed)" ]
  # The words quoted above the box, not its footer, are no running turn: typed as any idle prompt.
  STUB_PANE="${IDLE/text above/the closer skips esc to interrupt}" "$SH" check >/dev/null || true
  run typed; assert_output 'send --wait 0 --pane lab/%1 /wind-down auto'
}

@test "a fleet worker's close-now row is read and typed over ssh, and a worker that does not answer gives its claim back (ar-3924)" {
  worker_ssh
  doc "[$(crow 7 DONE now '{"target":"razer@lab/7:1","host":"razer"}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed
  assert_output 'send --wait 0 --pane lab/%7 /wind-down auto'
  grep -qx 'razer agent-panel send --wait 0 --pane lab/%7 /wind-down auto' "$HOME/ssh.calls"
  grep -q '^razer tmux -L lab capture-pane' "$HOME/ssh.calls"
  grep -q 'close: razer@lab/7:1 DONE: typed /wind-down auto' "$FLEET_SHEPHERD_DIR/log.md"
  # ssh failing (255): nothing typed, the claim is given back for the next check.
  : > "$HOME/panel.calls"
  doc "[$(crow 8 DONE now '{"target":"razer@lab/8:1","host":"razer"}')]"
  STUB_SSH_FAIL='agent-panel send' STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(typed)" ]
  grep -qx 'mark --release 8' "$HOME/sessions.calls"
  grep -q 'close: razer@lab/8:1 DONE: its machine did not answer over ssh; the next check types it' "$FLEET_SHEPHERD_DIR/log.md"
  # A local row never goes through ssh.
  : > "$HOME/ssh.calls"; doc "[$(crow 9 DONE now)]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ ! -s "$HOME/ssh.calls" ]
}

@test "a fleet worker's window is closed by its own wind-down.sh over ssh, and an ssh failure retries instead of failing the close (ar-3924)" {
  worker_ssh
  # The worker's stowed wind-down.sh, at its path under the worker's HOME (this HOME here).
  mkdir -p "$HOME/.local/src/tmux"
  printf '#!/usr/bin/env bash\necho "worker $*" >> "$HOME/wind-down.calls"\n' > "$HOME/.local/src/tmux/wind-down.sh"
  chmod +x "$HOME/.local/src/tmux/wind-down.sh"
  nudged_ago 3 7
  doc "[$(crow 7 DONE now '{"target":"razer@lab/7:1","host":"razer","nudged":true,"close_sent":true,"idle_min":2000}')]"
  STUB_SSH_FAIL=wind-down STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'close: razer@lab/7:1: its machine did not answer over ssh; the next check closes its window' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -qx 7 "$FLEET_SHEPHERD_DIR/.close-failed"; assert_failure
  # ssh back: the next check closes it with the worker's script, not this machine's.
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes
  assert_output 'worker close --server lab --pane %7 --sid 7'
}

@test "a fleet worker's nudge line ends in the say call that delivers it; this machine's keeps no tail (ar-3987)" {
  doc "[$(wrow 12 STALLED), $(crow 13 STALLED keep),
        $(wrow 14 NEEDS '{"own_asks":1,"activity":"idle","idle_min":300,"escalated":true}')]"
  run "$SH" due
  assert_success
  assert_line 'nudge STALLED: razer-laptop@lab/dotfiles-agent-12:1 [%12] STALLED f-12; then: fleet-shepherd say razer-laptop@lab/%12 "<the nudge>"'
  assert_line 'nudge STALLED: lab/13:1 [%13] STALLED f-13'
  assert_line 'nudge NEEDS: razer-laptop@lab/dotfiles-agent-14:1 [%14] NEEDS f-14; then: fleet-shepherd say razer-laptop@lab/%14 "<the nudge>"'
  # The tail is no part of the line's key, so a skip copied with it holds the line.
  "$SH" check >/dev/null || true
  run "$SH" skip 'nudge STALLED: razer-laptop@lab/dotfiles-agent-12:1 [%12] STALLED f-12; then: fleet-shepherd say razer-laptop@lab/%12 "<the nudge>"' 'w'
  assert_success
}

@test "say types the nudge into a worker's pane over ssh and marks it only once sent; an unreachable worker is left unmarked (ar-3987)" {
  worker_ssh
  doc "[$(wrow 12 STALLED)]"
  STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR, then carry on with your plan."
  assert_success
  assert_output 'said: razer-laptop@lab/dotfiles-agent-12:1'
  grep -qx 'razer-laptop agent-panel send --wait 0 --pane lab/%12 Shepherd nudge: Open the PR, then carry on with your plan.' "$HOME/ssh.calls"
  grep -qx 'mark 12 STALLED f-12' "$HOME/sessions.calls"
  # The target names the same row.
  : > "$HOME/sessions.calls"
  STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/dotfiles-agent-12:1 "again"
  assert_success
  # ssh's 255, on the probe or on the send: nothing marked, so the next pass sends it.
  for fail in tmux agent-panel; do
    : > "$HOME/sessions.calls"; : > "$HOME/panel.calls"
    STUB_SSH_FAIL=$fail STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
    assert_equal "$status" 75
    assert_output 'unreachable: razer-laptop'
    run grep -q '^mark' "$HOME/sessions.calls"; assert_failure
  done
  [ ! -s "$HOME/panel.calls" ]
  # Sent, but the mark not recorded: an exit of its own, so a pass never reads it as unsent and types it again.
  stub fleet-sessions '[ "$1" != mark ] && [ "$1" != nudged ]'
  STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_equal "$status" 4
}

@test "say types the nudge into a pane whose box holds only the 'Resend your message' hint after an API error, and still refuses a real draft (ar-8599)" {
  worker_ssh
  doc "[$(wrow 12 STALLED)]"
  # hp-victus dotfiles-agent-7 %53, 2026-12-09: the hint is the CLI's placeholder, not typed text
  HINT="${IDLE/$'\xe2\x9d\xaf\xc2\xa0'/$'\xe2\x9d\xaf\xc2\xa0Resend your message to try again'}"
  STUB_PANE="$HINT" run "$SH" say razer-laptop@lab/%12 "Open the PR, then carry on with your plan."
  assert_success
  assert_output 'said: razer-laptop@lab/dotfiles-agent-12:1'
  grep -qx 'razer-laptop agent-panel send --wait 0 --pane lab/%12 Shepherd nudge: Open the PR, then carry on with your plan.' "$HOME/ssh.calls"
  grep -qx 'mark 12 STALLED f-12' "$HOME/sessions.calls"
  # negative controls: a draft that holds the hint's words among others is still a draft, and so is a typed one
  for box in 'Resend your message to try again, then Open the PR' 'half typed'; do
    : > "$HOME/sessions.calls"; : > "$HOME/panel.calls"
    STUB_PANE="${IDLE/$'\xe2\x9d\xaf\xc2\xa0'/$'\xe2\x9d\xaf '$box}" run "$SH" say razer-laptop@lab/%12 "Open the PR."
    assert_equal "$status" 75
    assert_output --partial 'busy: razer-laptop@lab/dotfiles-agent-12:1'
    [ ! -s "$HOME/panel.calls" ]
    run grep -q '^mark' "$HOME/sessions.calls"; assert_failure
  done
}

@test "say leaves the tmux mode of a worker's unwatched pane on that worker, then nudges and marks it; a shown or stuck one is left (ar-11566)" {
  worker_ssh
  mkdir -p "$HOME/.local/lib"; ln -s "$REPO_ROOT/.local/lib/tmux-pane.sh" "$HOME/.local/lib/tmux-pane.sh"
  doc "[$(wrow 12 STALLED)]"
  # cachyos hub/dotfiles:5, 2026-12-23: copy mode on a window nobody showed read busy on every pass for 5h
  STUB_IN_MODE=1 STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_success
  assert_output 'said: razer-laptop@lab/dotfiles-agent-12:1'
  grep -q '^razer-laptop sh -c .*tmux-pane leave-mode lab %12$' "$HOME/ssh.calls"
  grep -q 'copy-mode -q -t %12' "$HOME/tmux.calls"
  grep -qx 'mark 12 STALLED f-12' "$HOME/sessions.calls"
  grep -q 'mode-left: razer-laptop@lab/%12: left its tmux mode on an unwatched pane' "$FLEET_SHEPHERD_DIR/log.md"
  # Negative controls: a pane a client shows keeps its mode, and one that will not leave is typed nothing.
  rm -f "$HOME/.mode-left"; : > "$HOME/tmux.calls"; : > "$HOME/sessions.calls"; : > "$HOME/panel.calls"
  STUB_SHOWN="1 1" STUB_IN_MODE=1 STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_equal "$status" 75
  run grep -c 'copy-mode' "$HOME/tmux.calls"; assert_output 0
  STUB_MODE_STICKY=1 STUB_IN_MODE=1 STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_equal "$status" 75
  [ ! -s "$HOME/panel.calls" ]
  run grep -q '^mark' "$HOME/sessions.calls"; assert_failure
}

@test "say sends nothing and marks nothing to a prompt that takes no keys, a held pane, a nudged row or the placeholder (ar-3987)" {
  worker_ssh
  doc "[$(wrow 12 STALLED)]"
  # a draft in the box
  STUB_PANE="${IDLE/$'\xe2\x9d\xaf\xc2\xa0'/$'\xe2\x9d\xaf half typed'}" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_equal "$status" 75
  assert_output --partial 'busy: razer-laptop@lab/dotfiles-agent-12:1'
  [ ! -s "$HOME/panel.calls" ]
  # another send holds the pane
  STUB_PANEL_RC=75 STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_equal "$status" 75
  # the Enter not taken: unmarked, exit 3
  STUB_PANEL_RC=3 STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_equal "$status" 3
  run grep -q '^mark' "$HOME/sessions.calls"; assert_failure
  : > "$HOME/panel.calls"
  STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "<the nudge>"
  assert_equal "$status" 2
  # already in the ledger for this fact (a retry before the document refreshed)
  STUB_NUDGED=1 STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_failure 1
  STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%99 "Open the PR."
  assert_failure 2
  [ ! -s "$HOME/panel.calls" ]
  run grep -q '^mark' "$HOME/sessions.calls"; assert_failure
}

@test "check types /wind-down auto into a close-now row whose bucket nudge was held unseen (2026-11-18: hub/dotfiles:4 and :8)" {
  # The pass marked LANDED and its SendMessage waited for approval in a manual-mode session; that
  # fact mark is not the close claim, so the close is still typed.
  # The fact only names the close in the log, so a row without one is typed too.
  doc "[$(crow 4 LANDED now '{"nudged":true}'), $(crow 8 STALLED now '{"nudged":true, "escalated":true}'), $(crow 9 DONE now '{"fact":null}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed
  assert_line 'send --wait 0 --pane lab/%4 /wind-down auto'
  assert_line 'send --wait 0 --pane lab/%8 /wind-down auto'
  assert_line 'send --wait 0 --pane lab/%9 /wind-down auto'
  grep -qx 'mark --close 4' "$HOME/sessions.calls"
}

@test "check types nothing for a manual, close-sent, keep or after row, a row another writer claimed, or a session off the lease" {
  doc "[$(crow 1 DONE keep '{"labels":["manual"]}'), $(crow 2 DONE now '{"close_sent":true, "nudged":true}'), $(crow 3 DONE keep),
        $(crow 4 CHAT after), $(crow 5 LANDED after), $(crow 6 NEEDS after '{"own_asks":1}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(typed)" ]
  # A stay row the close flow reads now (quiet FLEET_CHAT_CLOSE_H, ar-4041) is typed its close like any row;
  # a manual row never reads now (ar-4124, fleet_sessions_bucket.bats close verdict).
  doc "[$(crow 8 DONE now '{"labels":["stay"]}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed
  assert_line 'send --wait 0 --pane lab/%8 /wind-down auto'
  : > "$HOME/panel.calls"
  # mark --close exits 1 when the session already holds its close claim: another check got there first.
  stub fleet-sessions 'echo "$*" >> "$HOME/sessions.calls"; [ "$1" != mark ]'
  doc "[$(crow 7 DONE now)]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(typed)" ]
  # A session that is not the lease holder never acts for the shepherd.
  stub fleet-sessions 'echo "$*" >> "$HOME/sessions.calls"'
  printf 'x %s other-pass x\n' "$(date +%s)" > "$FLEET_SHEPHERD_DIR/.lease"
  printf 'other-pass %s 1 %%9\n' "$(date +%s)" > "$FLEET_SHEPHERD_DIR/.pass"
  CLAUDE_CODE_SESSION_ID=me STUB_PANE="$IDLE" "$SH" check >/dev/null 2>&1 || true
  [ -z "$(typed)" ]
}

closes() { cat "$HOME/wind-down.calls" 2>/dev/null; }

# nudged_ago <hours> <sid>...: each session was typed its close (the .closed claim) and escalated
# <hours> ago
nudged_ago() {
  local h="$1" s; shift; mkdir -p "$FLEET_SHEPHERD_DIR/.closed"
  for s in "$@"; do
    printf 'fact: x\nescalated: x\nat: %s\n' "$(date -Iseconds -d "$h hours ago")" > "$FLEET_SHEPHERD_DIR/$s"
    touch -d "$h hours ago" "$FLEET_SHEPHERD_DIR/.closed/$s"
  done
}

@test "check closes the window of a nudged session whose verdict is still now, then refreshes the document, and pages only a close that fails" {
  nudged_ago 30 1 2 3
  # The refresh drops a closed session's row, as the real collect does once its window is gone.
  cat > "$HOME/refresh.hook" <<'HOOK'
#!/usr/bin/env bash
[ -s "$HOME/wind-down.calls" ] || exit 0
jq --rawfile c "$HOME/wind-down.calls" '.sessions |= map(select(.pane as $p | $c | contains("--pane \($p) ") | not))' \
  "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.n" && mv "$FLEET_STATE_FILE.n" "$FLEET_STATE_FILE"
HOOK
  chmod +x "$HOME/refresh.hook"
  row1="$(crow 1 DONE now '{"nudged":true,"close_sent":true,"escalated":true,"idle_min":2000}')"
  doc "[$row1, $(crow 2 CHAT now '{"nudged":true,"close_sent":true,"idle_min":2000}'),
       $(crow 3 LANDED now '{"nudged":true,"close_sent":true,"next_phase":"P2","idle_min":2000}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes
  assert_line 'close --server lab --pane %1 --sid 1'
  assert_line 'close --server lab --pane %2 --sid 2'
  # Open plan phases hold no window: reap files them once it is gone.
  assert_line 'close --server lab --pane %3 --sid 3'
  grep -q 'close: lab/1:1: closed its window, still due 60m after its close was typed (DONE f-1)' "$FLEET_SHEPHERD_DIR/log.md"
  [ "$(wc -l < "$HOME/refresh.calls")" = 2 ]
  [ -z "$(typed)" ]
  # Negative control: a close that fails (a protected window) is logged and paged once per fact.
  run grep -q 'its window will not close' "$HOME/pages"; assert_failure
  : > "$HOME/wind-down.calls"; doc "[$row1]"
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ "$(grep -c 'close: lab/1:1: closing its window failed' "$FLEET_SHEPHERD_DIR/log.md")" = 1 ]
  [ "$(grep -c . "$HOME/wind-down.calls")" = 1 ]
  [ "$(grep -c 'its window will not close' "$HOME/pages")" = 1 ]
  grep -q 'Closing the window of lab/1:1 failed' "$HOME/pages"
  grep -q 'close-failed: lab/1:1: paged' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "a refused close page is tried again at the next check, and a paged close is not paged twice" {
  nudged_ago 30 1
  doc "[$(crow 1 DONE now '{"nudged":true,"close_sent":true,"idle_min":2000}')]"
  STUB_NOTIFY_FAIL=1 STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run grep -q 'its window will not close' "$HOME/pages"; assert_failure
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ "$(grep -c 'its window will not close' "$HOME/pages")" = 1 ]
}

@test "check closes the window of a NEEDS row that turned down its close, setting its own asks to reopen it first" {
  stub agent-ask 'echo "$CLAUDE_CODE_SESSION_ID $*" >> "$HOME/ask.calls"; [ -z "${STUB_ASK_FAIL:-}" ]'
  nudged_ago 30 3
  doc "[$(crow 3 NEEDS now '{"nudged":true,"close_sent":true,"own_asks":2,"asks":2,"idle_min":2000,"blockers":["open ask Ab12","open ask Cd34"]}')]"
  # Negative control: an ask that cannot be set to reopen it keeps the window, logged once.
  STUB_ASK_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_ASK_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  [ "$(grep -c 'close: lab/3:1: its asks (Ab12,Cd34) could not be set to reopen it' "$FLEET_SHEPHERD_DIR/log.md")" = 1 ]
  # The failure does not latch: once the asks can be set, the next check closes the window.
  : > "$HOME/ask.calls"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run cat "$HOME/ask.calls"
  assert_line '3 reopen-on-answer Ab12'
  assert_line '3 reopen-on-answer Cd34'
  run closes
  assert_line 'close --server lab --pane %3 --sid 3'
}

@test "check keeps the window of a row whose blockers name fewer asks than it holds" {
  stub agent-ask 'echo "$CLAUDE_CODE_SESSION_ID $*" >> "$HOME/ask.calls"'
  nudged_ago 30 3
  doc "[$(crow 3 NEEDS now '{"nudged":true,"close_sent":true,"own_asks":2,"asks":2,"idle_min":2000,"blockers":["open ask Ab12"]}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  [ ! -s "$HOME/ask.calls" ]
  grep -q 'close: lab/3:1: its asks (Ab12) could not be set to reopen it' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "check closes the window of a row whose only ask a queue item holds, setting no reopen (ar-4271)" {
  # lab/dotfiles-agent-4 (2026-11-26): item ar-3447 held ask poGHJB, so the row read own_asks 1, asks 0,
  # no ask blocker, and every check refused its close with "its asks (-) could not be set to reopen it".
  stub agent-ask 'echo "$CLAUDE_CODE_SESSION_ID $*" >> "$HOME/ask.calls"'
  nudged_ago 30 3
  doc "[$(crow 3 DONE now '{"nudged":true,"close_sent":true,"own_asks":1,"asks":0,"idle_min":2000,"blockers":[]}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ ! -s "$HOME/ask.calls" ]
  run grep -q 'could not be set to reopen it' "$FLEET_SHEPHERD_DIR/log.md"; assert_failure 1
  run closes
  assert_line 'close --server lab --pane %3 --sid 3'
}

@test "check closes no window for a row not yet nudged, nudged under an hour ago, manual, not now, shown or mid-turn" {
  nudged_ago 30 2 6 7 8 9
  nudged_ago 0 10
  doc "[$(crow 1 DONE now), $(crow 2 DONE keep '{"nudged":true,"close_sent":true,"labels":["manual"]}'),
        $(crow 6 DONE after '{"nudged":true,"close_sent":true}'), $(crow 7 DONE keep '{"nudged":true,"close_sent":true}'), $(crow 8 WORKING now '{"nudged":true,"close_sent":true}'),
        $(crow 10 DONE now '{"nudged":true,"close_sent":true,"idle_min":120}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  # The un-nudged row is typed into instead: close_sample owns the first nudge.
  run typed
  assert_line 'send --wait 0 --pane lab/%1 /wind-down auto'
  # A window a client shows, or a turn running in its footer, holds the close.
  doc "[$(crow 9 DONE now '{"nudged":true,"close_sent":true,"idle_min":2000}')]"
  STUB_SHOWN="1 1" STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_PANE="${IDLE/cycle)/cycle) · esc to interrupt}" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  # Unshown and between turns, it is closed whatever its prompt holds.
  STUB_PANE="${IDLE/$'\xc2\xa0'/$'\xc2\xa0'half a thought}" "$SH" check >/dev/null || true
  [ -n "$(closes)" ]
  # A stay row quiet past FLEET_CHAT_CLOSE_H reads now and is closed like any other (ar-4041).
  : > "$HOME/wind-down.calls"
  nudged_ago 30 11
  doc "[$(crow 11 DONE now '{"nudged":true,"close_sent":true,"idle_min":2000,"labels":["stay"]}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -n "$(closes)" ]
}

@test "a PARKED row with nothing left to land has its window closed, nothing typed, whatever runs in its pane (2026-11-18: agent-2 sat 6 days merged)" {
  doc "[$(crow 1 PARKED now)]"
  STUB_FG=bash STUB_PANE='$ ' run checked
  run closes; assert_output 'close --server lab --pane %1 --sid 1'
  [ -z "$(typed)" ]
  ! grep -q '^mark ' "$HOME/sessions.calls"
  grep -q 'close: lab/1:1: closed its window, parked: its claude is gone and nothing is left to land' "$FLEET_SHEPHERD_DIR/log.md"
  # Held: its window shown, or a parked row whose verdict is keep (work left here).
  : > "$HOME/wind-down.calls"; doc "[$(crow 1 PARKED now)]"
  STUB_SHOWN="1 1" STUB_FG=bash "$SH" check >/dev/null || true
  doc "[$(crow 2 PARKED keep)]"
  STUB_FG=bash "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
}

@test "a row whose only blocker is its own item, every phase done, quiet the close timer, has the item moved done; a busy, waking, worker or refused one is left (2026-11-18: agent-22 sat 7h on its item)" {
  stub agent-queue 'echo "$AGENT_QUEUE_START $*" >> "$HOME/aq.calls"; [ "$2" != refused ] || { echo "agent-queue: refused has a partial landing" >&2; exit 1; }; exit 0'
  items='{"idle_min":90,"age_min":300,"close":{"verdict":"after","why":"w","items":["fin-1"]}}'
  doc "[$(crow 1 STALLED after "$items"),
        $(crow 2 STALLED after "$(jq -c '.idle_min = 5' <<<"$items")"),
        $(crow 3 STALLED after "$(jq -c '.host = "ms-a2"' <<<"$items")"),
        $(crow 4 STALLED after "$(jq -c '.close.items = ["refused"]' <<<"$items")"),
        $(crow 5 STALLED keep "$(jq -c '.close = {verdict: "keep", why: "work left here"}' <<<"$items")"),
        $(crow 6 STALLED after "$(jq -c '.wake = "a recurring cron"' <<<"$items")"),
        $(crow 7 PARKED after "$(jq -c '.age_min = null | .close.items = ["parked-1"]' <<<"$items")")]"
  "$SH" check >/dev/null || true
  run bash -c 'grep -h " move " "$HOME/aq.calls" | sort'
  assert_output "0 move fin-1 done --status ok --if running --why shepherd close: every phase of its plan is done or queued, nothing left to land
0 move parked-1 done --status ok --if running --why shepherd close: every phase of its plan is done or queued, nothing left to land
0 move refused done --status ok --if running --why shepherd close: every phase of its plan is done or queued, nothing left to land"
  grep -q 'close: lab/1:1: closed its item fin-1' "$FLEET_SHEPHERD_DIR/log.md"
  grep -q 'close: lab/4:1: could not close its item refused (agent-queue: refused has a partial landing)' "$FLEET_SHEPHERD_DIR/log.md"
  # The refusal is logged once.
  : > "$HOME/aq.calls"; "$SH" check >/dev/null || true
  run bash -c 'grep -h " move " "$HOME/aq.calls"'; assert_output "0 move fin-1 done --status ok --if running --why shepherd close: every phase of its plan is done or queued, nothing left to land
0 move parked-1 done --status ok --if running --why shepherd close: every phase of its plan is done or queued, nothing left to land"
}

@test "an item refused because its watch still trips (exit 6) or its PR waits on a validate verdict (exit 7) is parked in review, not retried done; a park that fails is logged once (ar-7901, ar-8576)" {
  stub agent-queue 'echo "$AGENT_QUEUE_START $*" >> "$HOME/aq.calls"; [ "$3" != done ] || { [ "$2" != val-1 ] || exit 7; echo "agent-queue: $2 is a red item for watch w" >&2; exit 6; }; [ "$2" != stuck ] || exit 1; exit 0'
  items='{"idle_min":90,"age_min":300,"close":{"verdict":"after","why":"w","items":["red-1"]}}'
  doc "[$(crow 1 STALLED after "$items"), $(crow 2 STALLED after "$(jq -c '.close.items = ["stuck"]' <<<"$items")"), $(crow 3 STALLED after "$(jq -c '.close.items = ["val-1"]' <<<"$items")")]"
  "$SH" check >/dev/null || true
  run bash -c 'grep -h " move " "$HOME/aq.calls" | sort'
  assert_output "0 move red-1 done --status ok --if running --why shepherd close: every phase of its plan is done or queued, nothing left to land
0 move red-1 review --if running
0 move stuck done --status ok --if running --why shepherd close: every phase of its plan is done or queued, nothing left to land
0 move stuck review --if running
0 move val-1 done --status ok --if running --why shepherd close: every phase of its plan is done or queued, nothing left to land
0 move val-1 review --if running"
  grep -q 'close: lab/1:1: parked its item red-1 in review, its watch still trips' "$FLEET_SHEPHERD_DIR/log.md"
  grep -q 'close: lab/2:1: its item stuck could not be parked in review (its watch still trips' "$FLEET_SHEPHERD_DIR/log.md"
  grep -q "close: lab/3:1: parked its item val-1 in review, its PR waits on its validate item's verdict" "$FLEET_SHEPHERD_DIR/log.md"
  # The failed park waits the close timer; the parked item is tried again only while the row still names it.
  : > "$HOME/aq.calls"; doc "[$(crow 2 STALLED after "$(jq -c '.close.items = ["stuck"]' <<<"$items")")]"
  "$SH" check >/dev/null || true
  [ -z "$(grep -h " move " "$HOME/aq.calls")" ]
}

@test "a session typed its close an hour ago and still due has its window closed, whatever it did since: refused it in manual mode, or worked" {
  # Manual mode refuses /wind-down auto; its prompt is empty, so it is typed like any other.
  manual="${IDLE/bypass permissions on (shift+tab to cycle)/⏸ manual mode on · ? for shortcuts}"
  doc "[$(crow 1 DONE now)]"
  STUB_PANE="$manual" "$SH" check >/dev/null || true
  run typed; assert_output 'send --wait 0 --pane lab/%1 /wind-down auto'
  # Its refusal was a reply (quiet 90m of the claim's 3h): still due, so its window closes, no second close typed.
  : > "$HOME/panel.calls"; nudged_ago 3 1
  doc "[$(crow 1 DONE now '{"nudged":true,"close_sent":true,"idle_min":90}')]"
  STUB_PANE="$manual" "$SH" check >/dev/null || true
  [ -z "$(typed)" ]
  run closes; assert_output 'close --server lab --pane %1 --sid 1'
  # Negative control: typed under the hour ago, it waits.
  : > "$HOME/wind-down.calls"; nudged_ago 0 2
  doc "[$(crow 2 DONE now '{"nudged":true,"close_sent":true,"idle_min":90}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
}

# takeover: the window of a STALLED row whose nudge survived is closed so a fresh agent takes it over
# (ar-3741 phase 4). A real checkout with a pushed branch stands in for the session's worktree.
takeover_checkout() { # <dir> [unpushed]
  git init -q --bare "$HOME/remote.git" 2>/dev/null
  git init -q -b agent-9-x "$1" && git -C "$1" -c user.email=t@t -c user.name=t commit -q --allow-empty -m one
  git -C "$1" remote add origin "$HOME/remote.git" && git -C "$1" push -q origin agent-9-x
  [ -z "${2:-}" ] || git -C "$1" -c user.email=t@t -c user.name=t commit -q --allow-empty -m two
}

# trow <sid> [extra json]: a STALLED row, nudged, quiet 400m, on a branch with an item of its own
trow() { crow "$1" STALLED keep "$(jq -c -n --argjson x "${2:-{\}}" --arg d "$HOME/wt" \
  '{nudged:true, idle_min:400, cwd:$d, branch:"agent-9-x", dirty:0, host:null, in_plan_mode:false, item:{slug:"it-1", is:"own"}} + $x')"; }

# nudge_ago <minutes> <sid>: its nudge is that old
nudge_ago() { printf 'fact: STALLED f-%s\nat: %s\n' "$2" "$(date -Iseconds -d "$1 minutes ago")" > "$FLEET_SHEPHERD_DIR/$2"; }

@test "takeover closes the window of a STALLED row whose nudge survived, notes the try, and pages nobody" {
  takeover_checkout "$HOME/wt"; nudge_ago 120 1
  doc "[$(trow 1)]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes
  assert_output 'close --server lab --pane %1 --sid 1'
  grep -q 'takeover: lab/1:1: closed its window, quiet 400m past its nudge; item it-1 takes branch agent-9-x over (try 1 of 2)' "$FLEET_SHEPHERD_DIR/log.md"
  run cat "$FLEET_SHEPHERD_DIR/.takeover"
  assert_output --regexp '^close	agent-9-x	[0-9]+	1$'
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
  assert_equal "$("$SH" stats | jq -c '[.takeovers_24h, .takeovers_failed_24h]')" '[1,0]'
}

@test "takeover leaves the tmux mode of an unwatched pane (copy mode, tree mode) before it closes, and keeps a shown or stuck one" {
  takeover_checkout "$HOME/wt"; nudge_ago 120 1
  doc "[$(trow 1)]"
  STUB_IN_MODE=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  grep -q 'copy-mode -q -t %1' "$HOME/tmux.calls"
  run closes
  assert_output 'close --server lab --pane %1 --sid 1'
  grep -q 'mode-left: lab/%1: left its tmux mode on an unwatched pane' "$FLEET_SHEPHERD_DIR/log.md"
  # takeovers_24h counts the one closed window, not the leave-mode line (ar-4619).
  assert_equal "$("$SH" stats | jq -c '[.takeovers_24h, .takeovers_failed_24h]')" '[1,0]'
  # Negative controls: a pane shown to a client keeps its mode, and a mode that will not leave closes nothing.
  rm -f "$HOME/.mode-left" "$HOME/tmux.calls" "$HOME/wind-down.calls" "$FLEET_SHEPHERD_DIR/.takeover"
  STUB_SHOWN="1 1" STUB_IN_MODE=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  run grep -c 'copy-mode' "$HOME/tmux.calls"; assert_output 0
  rm -f "$HOME/.mode-left" "$HOME/tmux.calls"
  STUB_MODE_STICKY=1 STUB_IN_MODE=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'copy-mode -q -t %1' "$HOME/tmux.calls"
  # #{pane_in_mode} counts stacked modes: tree mode over copy mode that will not leave reads 2, still in one (ar-3942).
  rm -f "$HOME/.mode-left" "$HOME/tmux.calls"
  STUB_MODE_STICKY=1 STUB_IN_MODE=2 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'copy-mode -q -t %1' "$HOME/tmux.calls"
  # A mode left on a pane that is then not at an idle prompt closes nothing and is no takeover (ar-4619).
  rm -f "$HOME/.mode-left" "$HOME/tmux.calls" "$FLEET_SHEPHERD_DIR/log.md" "$FLEET_SHEPHERD_DIR/.takeover"
  STUB_IN_MODE=1 STUB_PANE="working on it" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'mode-left: lab/%1' "$FLEET_SHEPHERD_DIR/log.md"
  assert_equal "$("$SH" stats | jq -c '[.takeovers_24h, .takeovers_failed_24h]')" '[0,0]'
}

@test "takeover leaves a row alone that is not its to move: manual, stay, plan mode, an ask, not yet old enough, a draft in the prompt" {
  takeover_checkout "$HOME/wt"; nudge_ago 120 1; nudge_ago 120 2; nudge_ago 120 3; nudge_ago 120 4; nudge_ago 30 5; nudge_ago 120 6
  doc "[$(trow 1 '{"labels":["manual"]}'), $(trow 2 '{"in_plan_mode":true}'), $(trow 3 '{"labels":["stay"]}'), $(trow 4 '{"own_asks":1}'),
        $(trow 5), $(trow 6 '{"idle_min":20}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  ! grep -q 'not taken over' "$HOME/pages"
  # Old enough, but its prompt holds a draft: not closed, not paged, the next check looks again.
  nudge_ago 120 7
  doc "[$(trow 7)]"
  STUB_PANE=$'───────────── name ─\n\xe2\x9d\xaf\xc2\xa0half a sentence\n─────────────' "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
}

@test "takeover leaves a blind STALLED row alone, closing nothing and paging nobody, and takes a sighted one over (ar-8381)" {
  takeover_checkout "$HOME/wt"; nudge_ago 120 1; nudge_ago 120 2
  doc "[$(trow 1 '{"blind":true}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
  doc "[$(trow 1 '{"blind":true}'), $(trow 2 '{"blind":false}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes
  assert_output 'close --server lab --pane %2 --sid 2'
}

@test "takeover reaches a fleet worker's STALLED row over ssh, closing it with the worker's wind-down.sh, and an ssh failure neither closes nor pages (ar-4973)" {
  worker_ssh
  mkdir -p "$HOME/.local/src/tmux"
  printf '#!/usr/bin/env bash\necho "worker $*" >> "$HOME/wind-down.calls"\n' > "$HOME/.local/src/tmux/wind-down.sh"
  chmod +x "$HOME/.local/src/tmux/wind-down.sh"
  takeover_checkout "$HOME/wt"; nudge_ago 120 7
  doc "[$(trow 7 '{"target":"razer@lab/7:1","host":"razer"}')]"
  # The worker does not answer, at the checkout read and then at the close: nothing closed, nothing paged, no try counted.
  STUB_SSH_FAIL=rev-parse STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_SSH_FAIL=wind-down STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
  run grep -c '^close' "$FLEET_SHEPHERD_DIR/.takeover"; assert_output 0
  # It answers: its checkout is read there and its own wind-down.sh closes the window.
  : > "$HOME/ssh.calls"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes
  assert_output 'worker close --server lab --pane %7 --sid 7'
  grep -q "^razer git -C $HOME/wt branch -r --contains HEAD" "$HOME/ssh.calls"
  grep -q '^razer tmux -L lab capture-pane' "$HOME/ssh.calls"
  grep -q 'takeover: razer@lab/7:1: closed its window, quiet 400m past its nudge; item it-1 takes branch agent-9-x over (try 1 of 2)' "$FLEET_SHEPHERD_DIR/log.md"
  # A worker's checkout with unpushed commits is paged, not closed, like a local one.
  rm -rf "$HOME/wt" "$HOME/remote.git" "$HOME/wind-down.calls"; takeover_checkout "$HOME/wt" unpushed; nudge_ago 120 8
  doc "[$(trow 8 '{"target":"razer@lab/8:1","host":"razer"}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'razer@lab/8:1 has sat STALLED 400m past its nudge and no fresh agent can take it over: its commits are not pushed' "$HOME/pages"
}

@test "takeover pages once, and closes nothing, for a row no agent can take over, naming why" {
  takeover_checkout "$HOME/wt"
  nudge_ago 120 1; nudge_ago 120 2; nudge_ago 120 3
  doc "[$(trow 1 '{"dirty":2}'), $(trow 2 '{"item":null}'), $(trow 3 '{"branch":"main"}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  [ "$(grep -c 'stalled and not taken over' "$HOME/pages")" = 3 ]
  grep -q 'lab/1:1 has sat STALLED 400m past its nudge and no fresh agent can take it over: its tree has uncommitted changes' "$HOME/pages"
  grep -q 'no queue item owns it' "$HOME/pages"
  grep -q 'it holds no branch of its own' "$HOME/pages"
  [ "$(grep -c 'takeover-failed:' "$FLEET_SHEPHERD_DIR/log.md")" = 3 ]
  # Commits that are not on any remote are work a closed window would strand.
  nudge_ago 120 4
  rm -rf "$HOME/wt" "$HOME/remote.git" "$HOME/pages"; takeover_checkout "$HOME/wt" unpushed
  doc "[$(trow 4)]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'its commits are not pushed' "$HOME/pages"
}

# hrow <n> [extra json]: a STALLED headless opencode run (fleet-dispatch gateway_launch), never nudged, on pane %<n>
hrow() { trow "ses_eval$1" "$(jq -c -n --arg n "$1" --argjson x "${2:-{\}}" \
  '{target:"lab/\($n):1", pane:"%\($n)", harness:"opencode", nudged:false} + $x')"; }

@test "takeover closes a quiet STALLED headless opencode run with no nudge and no prompt, and pages the human for one with work to save (ar-9347)" {
  # No nudge reaches `opencode run --auto` (stdin /dev/null, no inbox, no prompt), so no nudge mark is waited on
  # and no idle prompt is asked for: quiet TAKEOVER_MIN, its window closes for a fresh agent.
  takeover_checkout "$HOME/wt"
  doc "[$(hrow 1)]"
  STUB_PANE="> running bats -r tests/unit" "$SH" check >/dev/null || true
  run closes
  assert_output 'close --server lab --pane %1 --sid ses_eval1'
  grep -q 'takeover: lab/1:1: closed its window, quiet 400m as a headless run no nudge reaches; item it-1 takes branch agent-9-x over (try 1 of 2)' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
  # Its tree is dirty (lab/dotfiles-agent-65, 8 files): the human is paged, the channel that reaches someone.
  : > "$HOME/wind-down.calls"
  doc "[$(hrow 2 '{"dirty":8}')]"
  STUB_PANE="> running bats -r tests/unit" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'lab/2:1 has sat STALLED 400m as a headless run no nudge reaches and no fresh agent can take it over: its tree has uncommitted changes' "$HOME/pages"
  # Negative controls: one quiet under TAKEOVER_MIN waits, and an unnudged STALLED Claude row is the pass's to nudge first.
  rm -f "$HOME/pages"
  doc "[$(hrow 3 '{"idle_min":20}'), $(trow 4 '{"nudged":false}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
}

@test "a session stalling twice on the same fact is paged both times: its page line goes once it works again (ar-8341)" {
  # check's refresh stamps the document generated now, so idle_min alone says when the session was last active.
  takeover_checkout "$HOME/wt"; nudge_ago 120 1
  doc "[$(trow 1 '{"dirty":2}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  # Quiet on the paged fact the whole time: paged once, its line kept with the page's epoch.
  [ "$(grep -c 'stalled and not taken over' "$HOME/pages")" = 1 ]
  grep -qP '^page\t1\tSTALLED f-1\t[0-9]+$' "$FLEET_SHEPHERD_DIR/.takeover"
  # It works again (another fact): the line goes, and nothing is paged while it works.
  doc "[$(crow 1 WORKING keep '{"idle_min":0}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run grep -c '^page' "$FLEET_SHEPHERD_DIR/.takeover"; assert_output 0
  # Back on the same STALLED fact and quiet past the takeover wait: paged a second time.
  doc "[$(trow 1 '{"dirty":2}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ "$(grep -c 'stalled and not taken over' "$HOME/pages")" = 2 ]
  # Active after the page with no check seeing another fact (same fact, quiet 0m): the line goes too,
  # and quiet past the wait again it is paged a third time.
  doc "[$(trow 1 '{"dirty":2,"idle_min":0}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ "$(grep -c 'stalled and not taken over' "$HOME/pages")" = 2 ]
  run grep -c '^page' "$FLEET_SHEPHERD_DIR/.takeover"; assert_output 0
  doc "[$(trow 1 '{"dirty":2}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ "$(grep -c 'stalled and not taken over' "$HOME/pages")" = 3 ]
  # Kept: a line written before ar-8341 (no epoch), one for a session the document does not show, one for a
  # row with no idle_min, and a malformed line, which does not stop the others from being read.
  printf 'page\t1\tSTALLED f-1\npage\tgone\tSTALLED f-gone\t1\npage\t2\tSTALLED f-2\t1\npage\n' > "$FLEET_SHEPHERD_DIR/.takeover"
  doc "[$(trow 1 '{"dirty":2,"idle_min":0}'), $(trow 2 '{"dirty":2,"idle_min":null}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run grep -c '^page' "$FLEET_SHEPHERD_DIR/.takeover"; assert_output 4
  # The same ledger with an epoch on the first line: that one goes, the rest stay.
  printf 'page\t1\tSTALLED f-1\t1\npage\tgone\tSTALLED f-gone\t1\npage\t2\tSTALLED f-2\t1\npage\n' > "$FLEET_SHEPHERD_DIR/.takeover"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run grep -c '^page' "$FLEET_SHEPHERD_DIR/.takeover"; assert_output 3
  run grep -c '^page.1.STALLED f-1' "$FLEET_SHEPHERD_DIR/.takeover"; assert_output 0
}

@test "takeover closes a canary eval's window with no branch of its own and dirty, and pages nobody (ar-5878)" {
  # A canary runs on a detached HEAD with a throwaway diff by design: "it holds no branch of its own" paged 6 of 7
  # times for one, and hp-victus agent-1 sat STALLED 7h on that page (2026-12-07).
  mkdir -p "$HOME/wt"; nudge_ago 120 1
  doc "[$(trow 1 '{"branch":"HEAD","dirty":2,"item":{"slug":"ar-2","is":"own","canary":"canary-x-2026w50-haiku-ma"}}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes
  assert_output 'close --server lab --pane %1 --sid 1'
  grep -q 'takeover: lab/1:1: closed its window, quiet 400m past its nudge; canary canary-x-2026w50-haiku-ma has no work to save, reap settles it' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
  # Negative control: the same row with no running canary (none, or a sandboxed lane's) pages, as before.
  : > "$HOME/wind-down.calls"; nudge_ago 120 2
  doc "[$(trow 2 '{"branch":"HEAD","dirty":2,"item":{"slug":"canary-x-2026w50-haiku-ma","is":"own"}}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'lab/2:1 has sat STALLED 400m past its nudge and no fresh agent can take it over: it holds no branch of its own' "$HOME/pages"
}

@test "a pane left at Claude Code's 'Autocompact is thrashing' placeholder takes its nudge, marked, and takeover closes it once that nudge is old (ar-10309)" {
  # hp-victus lab %181, canary-tags-vocab-tests-2026w51-haiku-ma, 2026-12-18: say read the placeholder as a draft
  # and exited 75 busy on every pass, so the nudge was never marked and takeover_sample never closed the pane.
  # capture-pane -e drew the box text dim with the cursor on its first letter: Claude Code's, not typed.
  THRASH=$'\xe2\x88\xb7 Autocompact is thrashing: the context refilled to the limit within 3\n  turns of the previous compact, 3 times in a row.\n\n─────────────────\n\xe2\x9d\xaf\xc2\xa0Once fixed, send a message\n─────────────────\n  bypass permissions on (shift+tab to cycle)              auto-compact next'
  # Pass 1: say types the nudge and marks it.
  worker_ssh
  doc "[$(wrow 12 STALLED)]"
  STUB_PANE="$THRASH" run "$SH" say razer-laptop@lab/%12 "Run /clear, then carry on with your plan."
  assert_success
  assert_output 'said: razer-laptop@lab/dotfiles-agent-12:1'
  grep -qx 'mark 12 STALLED f-12' "$HOME/sessions.calls"
  # Pass 2: the row reads nudged, its nudge 120m old and still on the placeholder: takeover closes its window.
  mkdir -p "$HOME/wt"; nudge_ago 120 1
  doc "[$(trow 1 '{"branch":"HEAD","dirty":2,"item":{"slug":"ar-2","is":"own","canary":"canary-x-2026w51-haiku-ma"}}')]"
  STUB_PANE="$THRASH" "$SH" check >/dev/null || true
  run closes
  assert_output 'close --server lab --pane %1 --sid 1'
  grep -q 'takeover: lab/1:1: closed its window, quiet 400m past its nudge; canary canary-x-2026w51-haiku-ma has no work to save' "$FLEET_SHEPHERD_DIR/log.md"
  # Negative control: a draft that holds the placeholder's words among others is still a draft, so say sends nothing.
  : > "$HOME/sessions.calls"; : > "$HOME/panel.calls"
  doc "[$(wrow 12 STALLED)]"
  STUB_PANE="${THRASH/send a message/send a message about the PR}" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_equal "$status" 75
  run grep -q '^mark' "$HOME/sessions.calls"; assert_failure
}

@test "takeover pages instead of closing a third time, and instead of closing when the close fails, once each" {
  takeover_checkout "$HOME/wt"; nudge_ago 120 1
  printf 'close\tagent-9-x\t1\told1\nclose\tagent-9-x\t2\told2\n' > "$FLEET_SHEPHERD_DIR/.takeover"
  doc "[$(trow 1)]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  [ "$(grep -c 'branch agent-9-x was taken over 2 times and stalled again' "$HOME/pages")" = 1 ]
  # A close that fails (a protected window) pages with the exit code, once, and counts no try.
  : > "$FLEET_SHEPHERD_DIR/.takeover"; : > "$HOME/pages"
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ "$(grep -c 'closing its window failed (exit 1)' "$HOME/pages")" = 1 ]
  [ "$(grep -c '^close' "$FLEET_SHEPHERD_DIR/.takeover")" = 0 ]
}

@test "a LANDED or STALLED row whose close verdict is now gets no bucket nudge: close_sample types its close" {
  # The one quiet timer closes a stalled session with nothing to land; it is typed /wind-down auto,
  # not told to fix a state the close flow already reads as closable.
  doc "[$(row a STALLED false false '[]' now), $(row b STALLED false false '[]' now), $(row c STALLED false false)]"
  run "$SH" due
  assert_success
  assert_output 'nudge STALLED: c f-c'
}
