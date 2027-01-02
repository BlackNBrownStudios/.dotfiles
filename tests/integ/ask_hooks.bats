#!/usr/bin/env bats
# agent-ask settle-hook (ask/settlehook.rs) closes a session's asks when the human answers or it ends. The Stop
# step that blocks a turn asking the human with nothing filed is the fleet crate's stop_hook/waits.rs.
# 2026-10-28: agent-27 waited on a `! ssh` step asked only in the chat, and agent-2's ask stayed
# pending after its session was gone.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # the board settle-session reads for #ask/<id> gates: empty, so no row waits on an ask (a missing one reads unreadable)
  printf '{"rows":[]}\n' > "$NOTES_FIXTURE/board.json"
  # The UserPromptSubmit hook, payload on stdin (ask/settlehook.rs).
  settle_hook() { "$AGENT_ASK" settle-hook "$@"; }
  : > "$SANDBOX/t.jsonl"
}

@test "a prompt typed into the session answers its asks; ending the session leaves the rest pending" {
  local a b
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo 'merge it?')"
  b="$(CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo 'ship it?')"
  run settle_hook answered <<<'{"session_id":"sid-1","prompt":"merge it"}'
  assert_success
  run "$AGENT_ASK" show "$a"
  assert_line 'status: answered'
  assert_line 'answer: in session: merge it'
  run "$AGENT_ASK" show "$b"
  assert_line 'status: pending'
  # The old SessionEnd call: it no longer closes anything or copies the question to a board.
  run settle_hook stale <<<'{"session_id":"sid-2","reason":"prompt_input_exit"}'
  assert_success
  run "$AGENT_ASK" show "$b"
  assert_line 'status: pending'
  assert_not_called 'ptask'
}

@test "a message sent while the turn that posted an ask still runs leaves it pending" {
  local a t="$HOME/.claude/projects/p/sid-1.jsonl"
  mkdir -p "${t%/*}"
  settle() { printf '{"session_id":"sid-1","transcript_path":"%s","prompt":"%s"}' "$t" "$1" | settle_hook answered; }
  ask() { CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post "$@"; }
  # The turn under way: its prompt a minute ago, then the call that posts the ask.
  printf '%s\n' "{\"type\":\"user\",\"timestamp\":\"$(date -u -d '1 minute ago' +%FT%TZ)\",\"message\":{\"content\":\"go\"}}" \
    '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash"}]}}' >"$t"
  # 2026-12-31 E2Sm4c: a message about a widget cancelled the ask 2 seconds after it was posted.
  a="$(ask --options 'yes=ship it|no=wait' --recommend yes 'let the lane ship?')"
  run settle 'the widgets look better'
  assert_success
  assert_output --partial "ask $a (\"let the lane ship?\") stays pending"
  run "$AGENT_ASK" show "$a"; assert_line 'status: pending'
  # A picked option answers it, turn or no turn.
  settle 'no'
  run "$AGENT_ASK" show "$a"; assert_line 'status: answered'; assert_line 'answer: no'
  # An ask an earlier turn posted was on the human's list, so the message still takes it off.
  a="$(ask --no-recommend knowledge --options 'a=do it|b=skip it' 'bar chip?')"
  sed -i 's/^created: .*/created: 2026-10-01T10:00:00+0000/' "$HOME"/.agent/asks/*/"$a.md"
  run settle 'the widgets look better'
  assert_output --partial "ask $a (\"bar chip?\") was cancelled"
  # An ask with no options takes no answer mid-turn; once the turn ends, the next message is one.
  a="$(ask 'which name?')"
  run settle 'the widgets look better'
  assert_output --partial "ask $a (\"which name?\") stays pending"
  printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"text","text":"Which name?"}]}}' >>"$t"
  settle 'binks'
  run "$AGENT_ASK" show "$a"; assert_line 'status: answered'; assert_line 'answer: in session: binks'
}

@test "a reply that cancels an ask tells the session; an answer and a pending ask say nothing" {
  local a b
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --options 'a=do it|b=skip it' "bar chip?")"
  # 2026-11-17 qAlEej: cancelled in silence, the session kept saying "still ask qAlEej".
  run settle_hook answered <<<'{"session_id":"sid-1","prompt":"i already clicked that"}'
  assert_success
  assert_output --partial "ask $a"
  assert_output --partial "was cancelled"
  assert_output --partial "do not say the ask is still pending"
  # ar-7267: the line answers in chat and stops inviting the same ask again.
  assert_output --partial "Answer the human's message in chat"
  refute_output --partial "ask again with agent-ask post"
  run "$AGENT_ASK" show "$a"
  assert_line 'status: cancelled'
  # Negative control: an answer naming an option cancels nothing, so the hook prints nothing.
  b="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --options 'a=do it|b=skip it' "bar chip?")"
  run settle_hook answered <<<'{"session_id":"sid-1","prompt":"b"}'
  assert_success
  assert_output ''
  run "$AGENT_ASK" show "$b"
  assert_line 'status: answered'
  # No ask, no output.
  run settle_hook answered <<<'{"session_id":"sid-1","prompt":"thanks"}'
  assert_output ''
}

@test "a task notification or a peer message is not the human answering" {
  local a
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post "ship it?")"
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"<task-notification> <task-id>x</task-id>"}'
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"<cross-session-message from=\"uds:/run/x.sock\"> do not arm"}'
  # 2026-11-18 this harness notice cancelled TjCYY9
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"[Cross-session delivery notice] Your message to another session was held by that session"}'
  # 2026-11-18 idle notices cancelled JC28Rf and PaIYoy as naming none of their options (ar-3487)
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"[Cross-session idle notice] \"dotfiles-0b\", which you asked to be notified about, is idle now"}'
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"<agent-message from=\"acc2396b552cd67b1\"> Heads-up from the fixer"}'
  run "$AGENT_ASK" show "$a"
  assert_line 'status: pending'
  # With no harness table to tell, nothing settles: losing an ask is the worse side.
  HARNESS_PREFIXES="$SANDBOX/none.conf" settle_hook answered <<<'{"session_id":"sid-1","prompt":"yes, arm it"}'
  run "$AGENT_ASK" show "$a"
  assert_line 'status: pending'
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"yes, arm it"}'
  run "$AGENT_ASK" show "$a"
  assert_line 'status: answered'
}

@test "/wind-down closing the window leaves the session's asks pending" {
  local a
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --options 'a=set it up|b=retire it' "phone widget?")"
  # 2026-11-16 fleet-shepherd typed this into a finished window and it cancelled the ask unseen.
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"/wind-down auto"}'
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"/wind-down"}'
  settle_hook answered <<<'{"session_id":"sid-1","prompt":" /wind-down\nauto"}'
  run "$AGENT_ASK" show "$a"
  assert_line 'status: pending'
  # Negative control: another slash command still takes the ask off the list.
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"/wind-downs"}'
  run "$AGENT_ASK" show "$a"
  assert_line 'status: cancelled'
}

@test "a restore, a dispatch brief or a resume the fleet typed leaves the session's asks pending" {
  local a
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --options 'a=merge it|b=close it' "merge #12?")"
  # Taken as the human, each names none of the options and would cancel the ask.
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"fleet-dispatch restore reopened this session after its tmux server was lost (a crash or reboot). Carry on with queue item x: merge it once CI is green."}'
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"/one-shot close it\n\nThis is agent-queue item x, and that item is its only record."}'
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"This session was parked to save Claude usage, and it is now resumed on the alt account."}'
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"You were signed out and are signed in again. Carry on with what you were doing."}'
  # With no table to tell, nothing settles: losing an ask is the worse side.
  TYPED_PREFIXES="$SANDBOX/none.conf" settle_hook answered <<<'{"session_id":"sid-1","prompt":"b"}'
  run "$AGENT_ASK" show "$a"
  assert_line 'status: pending'
  # Negative control: the human naming an option answers it.
  settle_hook answered <<<'{"session_id":"sid-1","prompt":"a"}'
  run "$AGENT_ASK" show "$a"
  assert_line 'status: answered'
}

@test "a prompt a /loop or cron fired before is not the human answering, in either form" {
  local a
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post "dispatch is starting nothing; lift the gate?")"
  # The transcript records the schedule's earlier fires: a slash command and a plain prompt.
  {
    echo '{"type":"user","turnOrigin":"human","message":{"role":"user","content":"yes, arm it"}}'
    echo '{"type":"user","turnOrigin":"scheduled","message":{"role":"user","content":"<command-message>fleet-lead</command-message>\n<command-name>/fleet-lead</command-name>\n<command-args>pass</command-args>"}}'
    echo '{"type":"user","turnOrigin":"scheduled","message":{"role":"user","content":[{"type":"text","text":"check the deploy"}]}}'
  } > "$SANDBOX/t.jsonl"
  settle() { printf '{"session_id":"sid-1","transcript_path":"%s","prompt":"%s"}' "$SANDBOX/t.jsonl" "$1" | settle_hook answered; }
  settle '/fleet-lead pass'
  settle 'check the deploy '
  run "$AGENT_ASK" show "$a"
  assert_line 'status: pending'
  # Negative control: a prompt the human typed once before is still an answer.
  settle 'yes, arm it'
  run "$AGENT_ASK" show "$a"
  assert_line 'status: answered'
}

@test "an answer whose ask gates an open board row files no second row" {
  local a sheet="$HOME/.notes/lab/projects/current/demo/README.md"
  a="$(CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo 'ship it?')"
  mkdir -p "$(dirname "$sheet")"
  printf -- '- [ ] fix(x): retry landing #size/s #ask/%s <!-- id:dm-1 -->\n' "$a" > "$sheet"
  "$AGENT_ASK" answer "$a" now 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_not_called 'chore(ask)'
  # negative control: a gate on another option never starts, so the answer is still filed
  local c; c="$(CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo 'third?')"
  printf -- '- [ ] fix(x): retry landing #size/s #ask/%s/yes <!-- id:dm-3 -->\n' "$c" > "$sheet"
  "$AGENT_ASK" answer "$c" no 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "(ask $c) #size/s"
  # negative control: the row is closed, so the answer is filed as work again
  printf -- '- [x] fix(x): retry landing #size/s #ask/%s <!-- id:dm-1 -->\n' "$a" > "$sheet"
  local b; b="$(CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo 'again?')"
  printf -- '- [x] fix(x): retry landing #size/s #ask/%s <!-- id:dm-2 -->\n' "$b" >> "$sheet"
  "$AGENT_ASK" answer "$b" now 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "ptask demo --owner agent add chore(ask): again? -> answered: now (ask $b) #size/s"
}

@test "an answer no live session takes and nothing resumes becomes one typed board row" {
  local a
  a="$(CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo 'ship #it?')"
  run "$AGENT_ASK" answer "$a" now
  assert_success
  assert_not_called 'ptask demo'
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "ptask demo --owner agent add chore(ask): ship it? -> answered: now (ask $a) #size/s"
  # The human's answer files on the ask channel, which the daily intake cap never refuses.
  assert_called "(ask $a) #size/s --origin agent-ask --want ask"
  # Its brief, so the agent board's door files it instead of holding it in the Inbox (ar-12244).
  assert_called "--want ask --detail goal: the answer to ask $a is carried out"
  assert_called "--detail check: the work the answer decides is merged or filed as its own row"
  [ "$(calls | grep -c 'ptask demo --owner agent add')" -eq 1 ]
  assert_not_called '#it'
}

# reflective-penguin P2: a refused row was swallowed (|| true), so the answer reached nobody and
# the delivery read done.
@test "a board that refuses the answer's row fails the delivery and says so; a twin or the outbox carries it" {
  local a b
  a="$(CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo 'ship it?')"
  "$AGENT_ASK" answer "$a" now 2>/dev/null
  printf '#!/bin/sh\nexit 5\n' > "$SANDBOX/bin/notes"
  run "$AGENT_ASK" deliver --all
  assert_output --partial "$a not delivered"
  run "$AGENT_ASK" show "$a"
  assert_line 'delivery: failed'
  assert_line 'delivery_note: no live session, resume or held item takes it, and the demo board refused its row (notes exit 5)'
  # NEGATIVE CONTROL: exit 4 (a runner's add, sent to the outbox) is carried, as 0 and 3 are
  printf '#!/bin/sh\nexit 4\n' > "$SANDBOX/bin/notes"
  b="$(CLAUDE_CODE_SESSION_ID=sid-3 "$AGENT_ASK" post --project demo 'ship two?')"
  "$AGENT_ASK" answer "$b" now 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  run "$AGENT_ASK" show "$b"
  assert_line 'delivery: done'
  assert_line 'delivery_note: a board row: no live session, resume or held item takes it'
}

@test "an answer the pane did not take and the board refused names both" {
  local a
  printf '{"session_id":"sid-1","pane":"lab/%%1","status":"idle"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  : > "$NOTES_FIXTURE/agent-panel.unsent"
  printf '#!/bin/sh\nexit 1\n' > "$SANDBOX/bin/notes"
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --session dotfiles 'one?')"
  "$AGENT_ASK" answer "$a" yes 2>/dev/null
  SETTINGS_OVERRIDES=/dev/null "$AGENT_ASK" deliver "$a" 2>/dev/null
  run "$AGENT_ASK" show "$a"
  assert_line 'delivery: failed'
  assert_line "delivery_note: it did not submit in dotfiles; the answer is in that session's input box; the demo board refused its row (notes exit 1)"
}

@test "an answer a live session takes or a resume consumes files no row, and neither does a cancel" {
  local live resumed dropped
  printf '{"session_id":"sid-1","pane":"lab/%%1","status":"idle"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  live="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo 'one?')"
  resumed="$("$AGENT_ASK" post --project demo --resume '/captain resume' 'two?')"
  dropped="$("$AGENT_ASK" post --project demo 'three?')"
  "$AGENT_ASK" answer "$live" yes 2>/dev/null
  "$AGENT_ASK" answer "$resumed" yes 2>/dev/null
  "$AGENT_ASK" drop "$dropped" 'on the human sheet' 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_not_called 'ptask'
}

@test "an answer to a live session is typed into its pane through agent-panel send" {
  local a
  printf '{"session_id":"sid-1","pane":"lab/%%1","status":"idle"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --session dotfiles 'one?')"
  "$AGENT_ASK" answer "$a" yes 2>/dev/null
  assert_not_called "agent-panel send"
  # The sandbox switches ask-resume off: that stops the model resume only, so the answer is still typed in.
  run "$AGENT_ASK" deliver "$a"
  assert_success
  assert_called "agent-panel send --pane lab/%1 Answer to ask $a: yes"
  refute_output --partial 'did not submit'
  run "$AGENT_ASK" show "$a"
  assert_line 'delivery: done'; assert_line 'delivery_note: typed into dotfiles'
}

@test "an answer the pane did not take still records, and says where the text is" {
  local a
  printf '{"session_id":"sid-1","pane":"lab/%%1","status":"idle"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  : > "$NOTES_FIXTURE/agent-panel.unsent"
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --session dotfiles 'one?')"
  "$AGENT_ASK" answer "$a" yes 2>/dev/null
  # The sandbox switches ask-resume off, which also skips typing into the session.
  SETTINGS_OVERRIDES=/dev/null run "$AGENT_ASK" deliver "$a"
  assert_success
  assert_output --partial "did not submit in dotfiles"
  run "$AGENT_ASK" show "$a"
  assert_line 'status: answered'; assert_line 'delivery: failed'
  assert_line "delivery_note: it did not submit in dotfiles; the answer is in that session's input box; a board row carries it"
  # The session never read it, and no resume takes it, so it is filed as work (2026-11-20: fVKDIo).
  assert_called "ptask demo --owner agent add chore(ask): one? -> answered: yes (ask $a) #size/s"
}

@test "an answer whose pane another send holds (agent-panel send exit 75) records that nothing was typed" {
  local a
  printf '{"session_id":"sid-1","pane":"lab/%%1","status":"idle"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  : > "$NOTES_FIXTURE/agent-panel.busy"
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --session dotfiles 'one?')"
  "$AGENT_ASK" answer "$a" yes 2>/dev/null
  SETTINGS_OVERRIDES=/dev/null run "$AGENT_ASK" deliver "$a"
  assert_success
  refute_output --partial 'input box'
  run "$AGENT_ASK" show "$a"
  assert_line 'delivery: failed'
  assert_line "delivery_note: another send held dotfiles's pane, so the answer was not typed into it; a board row carries it"
}

@test "an answer to a session live on a fleet worker is typed in there, through that worker's agent-panel send" {
  local a
  sandbox_fleet hp
  printf '{"session_id":"sid-1","target":"lab/dotfiles:1","pane":"lab/%%1","status":"idle"}\n' > "$SANDBOX/hp/agent-panel.list"
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --session dotfiles 'one?')"
  "$AGENT_ASK" answer "$a" 'yes; ship' 2>/dev/null
  # As the lease holder's delivery unit runs it.
  SETTINGS_OVERRIDES=/dev/null run "$AGENT_ASK" deliver "$a"
  assert_success
  grep -qF "agent-panel send --pane lab/%1 Answer to ask $a: yes; ship" "$SANDBOX/hp/calls.log" || fail "not typed on hp: $(cat "$SANDBOX/hp/calls.log")"
  ! grep -q '^agent-panel send' "$NOTES_FIXTURE/calls.log" || fail 'typed into a pane here'
  assert_not_called 'ptask demo'
  run "$AGENT_ASK" show "$a"
  assert_line 'delivery: done'; assert_line 'delivery_note: typed into dotfiles on hp'
}

@test "a worker that does not answer the send fails the delivery saying so; one down for the read files the board row" {
  local a b
  sandbox_fleet hp
  printf '{"session_id":"sid-1","target":"lab/dotfiles:1","pane":"lab/%%1","status":"idle"}\n' > "$SANDBOX/hp/agent-panel.list"
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --session dotfiles 'one?')"
  "$AGENT_ASK" answer "$a" yes 2>/dev/null
  # The send's own words as ssh carries them: the read's script text says "sends" too.
  echo "'agent-panel' 'send'" > "$SANDBOX/hp/down"
  SETTINGS_OVERRIDES=/dev/null run "$AGENT_ASK" deliver "$a"
  run "$AGENT_ASK" show "$a"
  assert_line 'status: answered'; assert_line 'delivery: failed'
  assert_line 'delivery_note: hp did not answer, so the answer was not typed into dotfiles; a board row carries it'
  # Down for the read too: no session is seen live, so the answer becomes the typed board row.
  : > "$SANDBOX/hp/down"
  b="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo 'two?')"
  "$AGENT_ASK" answer "$b" now 2>/dev/null
  SETTINGS_OVERRIDES=/dev/null "$AGENT_ASK" deliver "$b" 2>/dev/null
  assert_called "ptask demo --owner agent add chore(ask): two? -> answered: now (ask $b)"
}

# -- delivery: the answer is recorded at once and delivered in the background --

delivery() { sed -n 's/^delivery: //p' "$HOME/.agent/asks/demo/$1.md"; }

@test "answer records and queues the delivery, rewrites its trigger, and delivers nothing itself" {
  local a; a="$("$AGENT_ASK" post --project demo 'ship it?')"
  rm -f "$HOME/.agent/asks/.deliver"
  "$AGENT_ASK" answer "$a" now 2>/dev/null
  assert [ -e "$HOME/.agent/asks/.deliver" ]
  assert_equal "$(delivery "$a")" queued
  assert_not_called 'ptask'
  run "$AGENT_ASK" trace "$a"
  assert_output --partial 'queued      waiting for agent-ask deliver'
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_equal "$(delivery "$a")" done
  run "$AGENT_ASK" trace "$a"
  assert_output --partial 'delivered   a board row'
}

@test "deliver runs an answer once: a second run, or one on an ask answered before deliveries, does nothing" {
  local a old; a="$("$AGENT_ASK" post --project demo 'ship it?')"
  old="$("$AGENT_ASK" post --project demo 'from before?')"
  "$AGENT_ASK" answer "$a" now 2>/dev/null
  "$AGENT_ASK" answer "$old" yes 2>/dev/null
  sed -i '/^delivery/d' "$HOME/.agent/asks/demo/$old.md"
  "$AGENT_ASK" deliver --all 2>/dev/null
  "$AGENT_ASK" deliver --all 2>/dev/null
  run --separate-stderr "$AGENT_ASK" deliver "$a"
  assert_success; [[ "$stderr" == *"$a has no delivery waiting"* ]]
  [ "$(calls | grep -c 'ptask demo --owner agent add')" -eq 1 ]
  assert_not_called "(ask $old)"
}

@test "deliver leaves a fresh claim to its run, takes a stale one, and keeps an answer queued during its run" {
  local a f; a="$("$AGENT_ASK" post --project demo 'ship it?')"; f="$HOME/.agent/asks/demo/$a.md"
  "$AGENT_ASK" answer "$a" now 2>/dev/null
  sed -i 's/^delivery: queued/delivery: delivering/' "$f"
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_not_called 'ptask'
  AGENT_ASK_DELIVERY_STALE=0 "$AGENT_ASK" deliver --all 2>/dev/null
  assert_equal "$(delivery "$a")" done
  [ "$(calls | grep -c 'ptask demo --owner agent add')" -eq 1 ]
  # An answer queued while a run delivers stays queued for the next pass, which --all runs.
  local real; real="$(command -v notes)"
  printf '#!/usr/bin/env bash\n[ -e %q ] || { : > %q; sed -i "s/^delivery: delivering/delivery: queued/" %q; }\nexec %q "$@"\n' \
    "$SANDBOX/once" "$SANDBOX/once" "$f" "$real" > "$SANDBOX/notes"; chmod +x "$SANDBOX/notes"
  sed -i 's/^delivery: done/delivery: queued/' "$f"
  PATH="$SANDBOX:$PATH" "$AGENT_ASK" deliver --all 2>/dev/null
  assert_equal "$(delivery "$a")" done
  [ "$(calls | grep -c 'ptask demo --owner agent add')" -eq 3 ]
}

@test "a failed delivery stays on the record until the human reads it" {
  local a
  printf '{"session_id":"sid-1","pane":"lab/%%1","status":"waiting"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --session dotfiles 'one?')"
  "$AGENT_ASK" answer "$a" yes 2>/dev/null
  SETTINGS_OVERRIDES=/dev/null "$AGENT_ASK" deliver --all 2>/dev/null
  assert_not_called 'agent-panel send'
  assert_equal "$(delivery "$a")" failed
  run "$AGENT_ASK" show "$a"; assert_line 'delivery_note: its session is in a dialog, so the answer was not typed into it; a board row carries it'
  "$AGENT_ASK" delivery-seen "$a"
  assert_equal "$(delivery "$a")" seen
  run "$AGENT_ASK" trace "$a"; assert_output --partial 'the human read it'
  # negative control: a delivered ask is not marked seen
  local b; b="$("$AGENT_ASK" post --project demo 'two?')"
  "$AGENT_ASK" answer "$b" yes 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  "$AGENT_ASK" delivery-seen "$b"
  assert_equal "$(delivery "$b")" done
}

@test "list --undelivered adds the answers still sending or not delivered, and none that went" {
  local a b c d o f
  a="$("$AGENT_ASK" post --project demo 'sending?')"; b="$("$AGENT_ASK" post --project demo 'failed?')"
  c="$("$AGENT_ASK" post --project demo 'went?')"; d="$("$AGENT_ASK" post --project demo 'from before?')"
  o="$("$AGENT_ASK" post --project demo 'open?')"
  for f in "$a" "$b" "$c" "$d"; do "$AGENT_ASK" answer "$f" yes 2>/dev/null; done
  sed -i 's/^delivery: queued/delivery: failed/' "$HOME/.agent/asks/demo/$b.md"
  sed -i 's/^delivery: queued/delivery: done/' "$HOME/.agent/asks/demo/$c.md"
  sed -i '/^delivery/d' "$HOME/.agent/asks/demo/$d.md"
  run bash -c '"$AGENT_ASK" list demo --open --undelivered | cut -f1 | sort'
  assert_output "$(printf '%s\n' "$a" "$b" "$o" | sort)"
  # negative control: without the flag, only the open question
  run bash -c '"$AGENT_ASK" list demo --open | cut -f1'
  assert_output "$o"
}

@test "wait-delivered blocks while the answer is queued, returns where it ended, and its guard gives up" {
  command -v inotifywait >/dev/null || skip 'no inotifywait'
  local a pid; a="$("$AGENT_ASK" post --project demo 'ship it?')"
  "$AGENT_ASK" answer "$a" now 2>/dev/null
  AGENT_ASK_WAIT_TIMEOUT=1 run "$AGENT_ASK" wait-delivered "$a"
  assert_output queued
  AGENT_ASK_WAIT_TIMEOUT=30 "$AGENT_ASK" wait-delivered "$a" >"$BATS_TEST_TMPDIR/w" &
  pid=$!
  kill -0 "$pid"
  "$AGENT_ASK" deliver --all 2>/dev/null
  wait "$pid"
  assert_equal "$(cat "$BATS_TEST_TMPDIR/w")" done
  local old; old="$("$AGENT_ASK" post --project demo 'from before?')"
  run "$AGENT_ASK" wait-delivered "$old"
  assert_output none
  run "$AGENT_ASK" wait-delivered nosuch
  assert_failure 2
}

@test "a human answer beside a judge answer still queued delivers the judge's first, then the human's" {
  local a; a="$("$AGENT_ASK" post --project demo --options 'fix=fix it|wait=wait' 'fix it?')"
  "$AGENT_ASK" answer --by judge "$a" fix 2>/dev/null
  "$AGENT_ASK" answer "$a" wait 2>/dev/null
  assert_called "fix it? -> answered: fix (the judge; to override"
  assert_not_called "fix it? -> answered: wait"
  run "$AGENT_ASK" show "$a"
  assert_line 'answer: fix'; assert_line 'delivery_answer: wait'; assert_line 'delivery: queued'
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "fix it? -> answered: wait (ask $a)"
  assert_equal "$(delivery "$a")" done
  # The human's text is spent once it went, and the note names only the place it went.
  run "$AGENT_ASK" show "$a"
  assert_line 'delivery_answer: '; assert_line 'delivery_note: a board row: no live session, resume or held item takes it'
}

@test "an answer typed in its own session queues no delivery" {
  local a; a="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --no-recommend knowledge --project demo --options 'yes=do it|no=leave it' 'arm it?')"
  printf '{"session_id":"sid-1","transcript_path":"%s","prompt":"yes"}' "$SANDBOX/t.jsonl" | settle_hook answered
  run "$AGENT_ASK" show "$a"; assert_line 'status: answered'; refute_line --partial 'delivery'
}

@test "a board that refuses the row does not fail the answer" {
  local a
  a="$("$AGENT_ASK" post --project demo 'ship it?')"
  printf '#!/bin/sh\nexit 1\n' > "$SANDBOX/bin/notes"
  run "$AGENT_ASK" answer "$a" yes
  assert_success
  run "$AGENT_ASK" show "$a"
  assert_line 'status: answered'
}

@test "the settle hook never fails its caller" {
  run settle_hook answered <<<'not json'
  assert_success
  run settle_hook bogus </dev/null
  assert_success
}
