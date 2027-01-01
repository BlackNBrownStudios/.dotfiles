#!/usr/bin/env bats
# `sessions prompts`, behind Alt+u in a Claude pane and ctrl-t in `sessions search`: one row per prompt the human typed, oldest
# first, with tool results, meta records and harness wrappers left out; a slash command
# shows as its name. Piped, it prints the plain list. `_jump`, enter on a row, goes to the live
# pane in copy mode at that prompt, or reads the session in less when it is open nowhere.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  SUBJECT="$REPO_ROOT/.local/bin/sessions"
  export TZ=UTC
  T="$HOME/.claude/projects/-w/dddddddd-1.jsonl"
  E="$HOME/.claude/projects/-w/eeeeeeee-2.jsonl"
  mkdir -p "$(dirname "$T")" "$HOME/.agent/sessions/proj"
  {
    printf '%s\n' '{"type":"user","timestamp":"2026-11-20T09:12:00.100Z","message":{"role":"user","content":"set up aerc for my gmail"}}'
    printf '%s\n' '{"type":"assistant","timestamp":"2026-11-20T09:12:05.000Z","message":{"role":"assistant","content":[{"type":"text","text":"ok"}]}}'
    printf '%s\n' '{"type":"user","timestamp":"2026-11-20T09:12:06.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"x","content":"tool noise"}]}}'
    printf '%s\n' '{"type":"user","isMeta":true,"timestamp":"2026-11-20T09:13:00.000Z","message":{"role":"user","content":"meta noise"}}'
    printf '%s\n' '{"type":"user","timestamp":"2026-11-20T09:14:00.000Z","message":{"role":"user","content":"<local-command-stdout>wrapper noise</local-command-stdout>"}}'
    printf '%s\n' '{"type":"user","isSidechain":true,"timestamp":"2026-11-20T09:15:00.000Z","message":{"role":"user","content":"subagent noise"}}'
    printf '%s\n' '{"type":"user","timestamp":"2026-11-20T09:40:00.000Z","message":{"role":"user","content":[{"type":"text","text":"make the labels\nshow as folders"}]}}'
    printf '%s\n' '{"type":"user","timestamp":"2026-11-20T10:31:00.000Z","message":{"role":"user","content":"<command-name>/one-shot</command-name><command-args>ship it</command-args>"}}'
    printf '%s\n' '{"type":"user","timestamp":"2026-11-20T10:40:00.000Z","message":{"role":"user","content":"<command-message>fix-ci</command-message>\n<command-name>/fix-ci</command-name>\n<command-args>2861 <b>red</b>\nnow</command-args>"}}'
    printf '%s\n' '{"type":"user","isCompactSummary":true,"timestamp":"2026-11-20T10:45:00.000Z","message":{"role":"user","content":"This session is being continued, compact noise"}}'
    printf '%s\n' '{"type":"user","timestamp":"2026-11-20T10:46:00.000Z","message":{"role":"user","content":"<task-notification>agent noise</task-notification>"}}'
    printf '%s\n' '{"type":"user","timestamp":"2026-11-20T10:50:00.000Z","message":{"role":"user","content":"<div class=\"chip\"> why does this overflow"}}'
    printf '%s\n' '{"type":"user","timestamp":"2026-11-20T10:55:00.000Z","message":{"role":"user","content":"<bash-input>git status</bash-input>"}}'
    printf '%s\n' '{"type":"attachment","timestamp":"2026-11-20T10:57:00.000Z","attachment":{"type":"queued_command","prompt":"sent while it worked","commandMode":"prompt","origin":{"kind":"human"}}}'
    printf '%s\n' '{"type":"attachment","timestamp":"2026-11-20T10:58:00.000Z","attachment":{"type":"queued_command","prompt":"peer noise","commandMode":"prompt","origin":{"kind":"peer"}}}'
  } > "$T"
  printf '%s\n' '{"type":"assistant","timestamp":"2026-11-20T09:00:00.000Z","message":{"role":"assistant","content":[{"type":"text","text":"hi"}]}}' > "$E"
  for s in "dddddddd-1:$T" "eeeeeeee-2:$E"; do
    jq -nc --arg id "${s%%:*}" --arg t "${s#*:}" '{session_id:$id, transcript:$t, project:"proj", updated:1}'
  done > "$HOME/.agent/sessions/proj/sessions.jsonl"
}

@test "lists only the prompts the human typed, oldest first" {
  run "$SUBJECT" prompts dddddddd
  assert_success
  assert_equal "${#lines[@]}" 7
  assert_line --index 0 '11-20 09:12  set up aerc for my gmail'
  assert_line --index 1 '11-20 09:40  make the labels show as folders'
  assert_line --index 2 '11-20 10:31  /one-shot ship it'
  assert_line --index 3 '11-20 10:40  /fix-ci 2861 <b>red</b> now'
  assert_line --index 4 '11-20 10:50  <div class="chip"> why does this overflow'
  assert_line --index 5 '11-20 10:55  ! git status'
  assert_line --index 6 '11-20 10:57  sent while it worked'
  refute_output --partial 'noise'
}

@test "claude-recall show and search carry a message sent while the session worked, so ctrl-r opens at it" {
  run env CLAUDE_TRANSCRIPTS="$HOME/.claude/projects" "$REPO_ROOT/.local/bin/claude-recall" show dddddddd
  assert_success
  assert_line 'USER 2026-11-20 10:57:00'
  assert_line 'sent while it worked'
  refute_output --partial 'peer noise'
  run env CLAUDE_TRANSCRIPTS="$HOME/.claude/projects" "$REPO_ROOT/.local/bin/claude-recall" search 'while it worked'
  assert_success
  assert_output --partial '1 match(es)'
}

@test "the time column is local time" {
  TZ=America/New_York run "$SUBJECT" prompts dddddddd
  assert_line --index 0 '11-20 04:12  set up aerc for my gmail'
}

@test "no id prints nothing and succeeds" {
  run "$SUBJECT" prompts
  assert_success
  assert_output ''
}

@test "a session with no typed prompt prints nothing and succeeds" {
  run "$SUBJECT" prompts eeeeeeee
  assert_success
  assert_output ''
}

@test "an unknown id fails" {
  run "$SUBJECT" prompts ffffffff
  assert_failure
}

@test "enter jumps to the prompt in the live pane: copy mode, search back for its first line" {
  mkdir -p "$HOME/.claude/sessions"
  printf '{"sessionId":"dddddddd-1","pid":%d,"cwd":"/w"}\n' "$$" > "$HOME/.claude/sessions/$$.json"   # a running pid: agent-core live lists no dead one
  printf '%s work:2 %%7\n' "$$" > "$NOTES_FIXTURE/tmux.panes"
  TMUX=/tmp/sock,1,0 run "$SUBJECT" _jump dddddddd-1 '2026-11-20 09:40:00' 'make the labels'
  assert_success
  run cat "$NOTES_FIXTURE/calls.log"
  assert_output --partial 'select-window -t work:2 ; select-pane -t %7 ; switch-client -t work ; copy-mode -t %7 ; send-keys -t %7 -X history-bottom ; send-keys -t %7 -X search-backward-text make the labels'
  assert_output --partial 'display-popup -C'
}

@test "--pane lists the prompts of the session in that pane, never a neighbour's" {
  mkdir -p "$HOME/.claude/sessions"
  sleep 300 & local other=$!
  printf '{"sessionId":"eeeeeeee-2","pid":%d,"cwd":"/w"}\n' "$other" > "$HOME/.claude/sessions/$other.json"
  printf '{"sessionId":"dddddddd-1","pid":%d,"cwd":"/w"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  printf '%s work:3 %%8\n%s work:2 %%7\n' "$other" "$$" > "$NOTES_FIXTURE/tmux.panes"
  TMUX=/tmp/sock,1,0 run "$SUBJECT" prompts --pane %7
  assert_success
  assert_line --index 0 '11-20 09:12  set up aerc for my gmail'
  # the neighbour's session has no typed prompt, so its pane lists none
  TMUX=/tmp/sock,1,0 run "$SUBJECT" prompts --pane %8
  kill "$other"
  assert_success
  assert_output ''
}

@test "--pane is the session on screen, not a claude -p it started, and a session name may hold a space" {
  # The child is listed first (its account dir sorts first), so the first match would be it.
  mkdir -p "$HOME/.claude/sessions" "$HOME/.claude-x/sessions"
  sleep 300 & local child=$!
  printf '{"sessionId":"eeeeeeee-2","pid":%d,"cwd":"/w"}\n' "$child" > "$HOME/.claude/sessions/$child.json"
  printf '{"sessionId":"dddddddd-1","pid":%d,"cwd":"/w"}\n' "$$" > "$HOME/.claude-x/sessions/$$.json"
  printf '%s my project:2 %%7\n' "$$" > "$NOTES_FIXTURE/tmux.panes"
  TMUX=/tmp/sock,1,0 run "$SUBJECT" prompts --pane %7
  kill "$child"
  assert_success
  assert_line --index 0 '11-20 09:12  set up aerc for my gmail'
}

@test "--pane on a pane with no live session says so and fails" {
  printf '%s work:2 %%7\n' "$$" > "$NOTES_FIXTURE/tmux.panes"
  TMUX=/tmp/sock,1,0 run "$SUBJECT" prompts --pane %7
  assert_failure
  assert_output --partial 'no live session in pane %7'
}

@test "enter on a session open nowhere reads it in less from that prompt" {
  printf '#!/bin/sh\nprintf "USER 2026-11-20 09:40:00\\nthe body\\n"\n' > "$SANDBOX/bin/recall-stub"
  chmod +x "$SANDBOX/bin/recall-stub"
  TMUX= CLAUDE_RECALL="$SANDBOX/bin/recall-stub" run "$SUBJECT" _jump dddddddd-1 '2026-11-20 09:40:00' 'make the labels'
  assert_success
  assert_output --partial 'the body'
  run grep -s copy-mode "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "sessions live lists a running session from any account and leaves out a dead pid (agent-core live)" {
  mkdir -p "$HOME/.claude/sessions" "$HOME/.claude-x/sessions"
  printf '{"sessionId":"dddddddd-1","pid":%d,"cwd":"/w","status":"busy"}\n' "$$" > "$HOME/.claude-x/sessions/$$.json"
  printf '%s\n' '{"sessionId":"eeeeeeee-2","pid":999999999,"cwd":"/w","status":"busy"}' > "$HOME/.claude/sessions/999999999.json"
  run "$SUBJECT" live
  assert_success
  assert_output --partial 'dddddddd'
  refute_output --partial 'eeeeeeee'
  # negative control: the dead pid's session, once running, is listed too
  printf '{"sessionId":"eeeeeeee-2","pid":%d,"cwd":"/w","status":"busy"}\n' "$$" > "$HOME/.claude/sessions/999999999.json"
  run "$SUBJECT" live
  assert_output --partial 'eeeeeeee'
}
