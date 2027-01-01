#!/usr/bin/env bats
# agent-ask deliver: reopen on answer, the worktree and the queue item it runs under, and a session live on a fleet worker.
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.

load 'common'

@test "reopen-on-answer: the answer reopens the ended session with it, unless it runs or the queue holds the ask" {
  local id other loose
  sandbox_worlds
  mkdir -p "$HOME/.dotfiles" "$HOME/.claude/projects/p"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-8"}\n' "$HOME/.dotfiles" >"$HOME/.claude/projects/p/sid-8.jsonl"
  printf '#!/usr/bin/env bash\nprintf "fleet-dispatch %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/fleet-dispatch"
  printf '#!/usr/bin/env bash\n[ "${1:-}" != caller ] || exec bash "%s/tests/helpers/stubs/agent-panel" "$@"\n[ -f "$NOTES_FIXTURE/unread" ] && exit 3\n[ -f "$NOTES_FIXTURE/live" ] && echo "{\\"session_id\\":\\"sid-8\\",\\"pane\\":\\"%%1\\"}"; exit 0\n' "$REPO_ROOT" >"$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/fleet-dispatch" "$SANDBOX/bin/agent-panel"
  id="$(CLAUDE_CODE_SESSION_ID=sid-8 post demo 'ship it?')"
  run "$AGENT_ASK" reopen-on-answer "$id"
  assert_success
  assert_line --partial "$id reopens its session on the answer"
  grep -qx 'resume: run: agent-ask reopen' "$(ask_file "$id")"
  run "$AGENT_ASK" reopen-on-answer "$id"
  assert_success
  run "$AGENT_ASK" card "$id"
  assert_output --partial 'session gone: the answer reopens the session with it'
  # The resume is the answer's route, so no board row is filed for it.
  "$AGENT_ASK" answer "$id" go >/dev/null 2>&1
  assert_not_called 'chore(ask)'
  queue_stub
  run "$AGENT_ASK" reopen "$id"
  assert_success
  # On an item it is agent work: lab, its own session, never a window in the main checkout's hub one (ar-6754).
  assert_called "fleet-dispatch start --project demo --server lab --session dotfiles-ask-$id --window ask-$id --cwd $HOME/.dotfiles --resume sid-8 --prompt Answer to ask $id: go"
  assert_called "--item ask-$id"
  assert_not_called "--server hub"
  # Negative controls: a live session already had the answer typed in; nothing starts.
  : >"$NOTES_FIXTURE/calls.log"; : >"$NOTES_FIXTURE/live"
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_output --partial 'is live'
  assert_not_called 'fleet-dispatch start'
  assert_not_called 'agent-queue add'
  rm "$NOTES_FIXTURE/live"
  # ar-8356: a panel that cannot be read shows no session, and unseen is not gone: nothing reopens a second copy.
  # The resume that runs reopen is spent, so a board row carries the answer and names the rerun.
  : >"$NOTES_FIXTURE/calls.log"; : >"$NOTES_FIXTURE/unread"
  run "$AGENT_ASK" reopen "$id"
  assert_failure
  assert_output --partial 'is unseen'
  assert_called "ship it? -> answered: go; the live sessions could not be read, so sid-8 went unseen and did not reopen: agent-ask reopen $id once it reads"
  assert_not_called 'fleet-dispatch start'
  assert_not_called 'agent-queue add'
  : >"$NOTES_FIXTURE/calls.log"
  run "$AGENT_ASK" target --reopen "$id"
  assert_failure
  assert_output --partial 'unseen, not ended'
  assert_not_called 'fleet-dispatch start'
  rm "$NOTES_FIXTURE/unread"
  # A queue item tagged with the ask is the queue's to restart.
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  "$AGENT_ASK_QUEUE_CMD" add --project demo --slug held --tags "ask:$id" "the next phase" >/dev/null
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_output --partial 'a queue item holds it'
  assert_not_called 'fleet-dispatch start'
  # A reopen that fails puts the answer's item in the queue, which starts a fresh session on it: one
  # record, so no board row besides it.
  local failed; failed="$(CLAUDE_CODE_SESSION_ID=sid-8 post demo 'and this?')"
  "$AGENT_ASK" reopen-on-answer "$failed" 2>/dev/null
  "$AGENT_ASK" answer "$failed" yes >/dev/null 2>&1
  printf '#!/usr/bin/env bash\nexit 1\n' >"$SANDBOX/bin/fleet-dispatch"
  queue_stub
  run "$AGENT_ASK" reopen "$failed"
  assert_success
  assert_output --partial "its queue item ask-$failed is queued for a fresh session"
  assert_called "agent-queue move ask-$failed queued"
  assert_not_called 'did not reopen: claude --resume'
  # With no item filed, the answer gets the board row naming the conversation to resume.
  local refused; refused="$(CLAUDE_CODE_SESSION_ID=sid-8 post demo 'and that?')"
  "$AGENT_ASK" reopen-on-answer "$refused" 2>/dev/null
  "$AGENT_ASK" answer "$refused" yes >/dev/null 2>&1
  AQ_REFUSE=1 run "$AGENT_ASK" reopen "$refused"
  assert_failure
  assert_output --partial "agent-queue filed no item for session sid-8"
  assert_called 'and that? -> answered: yes; its session ended and did not reopen: claude --resume sid-8'
  # An ask that already resumes some other way keeps its resume and succeeds: ask-resume runs it
  # headless on the answer, so a close over it loses nothing (ar-4271: the shepherd kept that window).
  other="$(CLAUDE_CODE_SESSION_ID=sid-8 "$AGENT_ASK" post --project demo --resume '/captain resume' 'other?')"
  run "$AGENT_ASK" reopen-on-answer "$other"
  assert_success
  assert_output --partial 'already resumes with: /captain resume; the answer runs that'
  grep -qx 'resume: /captain resume' "$(ask_file "$other")"
  run grep -c '^reopen: ' "$(ask_file "$other")"
  assert_output 0
  run "$AGENT_ASK" reopen-on-answer "$("$AGENT_ASK" post --project demo --resume 'run: elsewhere' 'loose with resume?')"
  assert_success
  # Refused: one with no session, one not pending.
  loose="$(post demo 'loose?')"
  run "$AGENT_ASK" reopen-on-answer "$loose"
  assert_failure
  assert_output --partial 'names no session'
  run "$AGENT_ASK" reopen-on-answer "$id"
  assert_failure
  assert_output --partial 'answered, not pending'
}

@test "reopen-on-answer: a worktree reaped at the close is put back on its branch before the reopen" {
  # ucp-11 ask AB1Dru: wind-down reaped the clean tree, so the answer found the cwd gone and
  # filed a board row; claude --resume finds a conversation only in the directory it ran in.
  local id taken main wt
  sandbox_worlds
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
  export WT_ROOT="$SANDBOX/worktrees" WT_PROJECT_MAP="$SANDBOX/map.json"
  : >"$NOTES_FIXTURE/tmux.no-session"
  main="$SANDBOX/demo" wt="$WT_ROOT/demo-agent-3"
  git init --quiet --bare -b main "$SANDBOX/origin.git"
  git init --quiet -b main "$main"
  git -C "$main" commit --quiet --allow-empty -m seed
  git -C "$main" remote add origin "$SANDBOX/origin.git"
  git -C "$main" push --quiet -u origin main
  printf '{"paths":{"%s":"demo"}}\n' "$main" >"$WT_PROJECT_MAP"
  # The session's branch survives only on origin: reap took the local one.
  git -C "$main" worktree add --quiet "$wt" -b agent-3-x
  git -C "$wt" commit --quiet --allow-empty -m work
  git -C "$wt" push --quiet -u origin agent-3-x
  git -C "$main" worktree remove "$wt"
  git -C "$main" branch --quiet -D agent-3-x
  mkdir -p "$HOME/.claude/projects/p"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-7","gitBranch":"main"}\n{"type":"user","cwd":"%s","sessionId":"sid-7","gitBranch":"agent-3-x"}\n' \
    "$wt" "$wt" >"$HOME/.claude/projects/p/sid-7.jsonl"
  # A message that quotes the key is not the branch the session ran on.
  printf '{"type":"assistant","message":{"content":[{"type":"tool_use","input":{"gitBranch":"quoted"}}]}}\n' \
    >>"$HOME/.claude/projects/p/sid-7.jsonl"
  printf '#!/usr/bin/env bash\nprintf "fleet-dispatch %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/fleet-dispatch"
  printf '#!/usr/bin/env bash\n[ "${1:-}" != caller ] || exec bash "%s/tests/helpers/stubs/agent-panel" "$@"\nexit 0\n' "$REPO_ROOT" >"$SANDBOX/bin/agent-panel"
  sandbox_split_tool wt shared # the repo's wt, never the stowed copy
  chmod +x "$SANDBOX/bin/fleet-dispatch" "$SANDBOX/bin/agent-panel"
  id="$(CLAUDE_CODE_SESSION_ID=sid-7 post demo 'ship it?')"
  "$AGENT_ASK" reopen-on-answer "$id" 2>/dev/null
  "$AGENT_ASK" answer "$id" go >/dev/null 2>&1
  queue_stub
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_equal "$(git -C "$wt" branch --show-current)" agent-3-x
  assert_called "fleet-dispatch start --project demo --server lab --session demo-agent-3 --window ask-$id --cwd $wt --resume sid-7 --prompt Answer to ask $id: go"
  assert_not_called 'chore(ask)'
  # Negative control: a slot wt new re-cut for another session is not resumed into; the answer's
  # item goes to the queue for a fresh session instead.
  git -C "$wt" switch --quiet -c agent-3-other main
  : >"$NOTES_FIXTURE/calls.log"
  taken="$(CLAUDE_CODE_SESSION_ID=sid-7 post demo 'and this?')"
  "$AGENT_ASK" reopen-on-answer "$taken" 2>/dev/null
  "$AGENT_ASK" answer "$taken" yes >/dev/null 2>&1
  run "$AGENT_ASK" reopen "$taken"
  assert_success
  assert_output --partial 'demo-agent-3 is taken'
  assert_not_called 'fleet-dispatch start'
  assert_called "agent-queue move ask-$taken queued"
  assert_not_called 'chore(ask)'
}

# ar-4670: KERild (judge: split) reopened its shepherd session with the answer and no queue item; the
# session closed without building the split, nothing recorded the work, and the red re-tripped daily.
@test "reopen: the reopened session works the answer under a queue item from the ask; one with a live item keeps it" {
  local id
  sandbox_worlds
  mkdir -p "$HOME/.dotfiles" "$HOME/.claude/projects/p"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-8"}\n' "$HOME/.dotfiles" >"$HOME/.claude/projects/p/sid-8.jsonl"
  cat >"$SANDBOX/bin/fleet-dispatch" <<'STUB'
#!/usr/bin/env bash
printf 'fleet-dispatch %s START_ORIGIN=%s\n' "$*" "${START_ORIGIN:-}" >>"$NOTES_FIXTURE/calls.log"
STUB
  printf '#!/usr/bin/env bash\n[ "${1:-}" != caller ] || exec bash "%s/tests/helpers/stubs/agent-panel" "$@"\nexit 0\n' "$REPO_ROOT" >"$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/fleet-dispatch" "$SANDBOX/bin/agent-panel"
  id="$(CLAUDE_CODE_SESSION_ID=sid-8 post demo 'beam-free trips a red daily; which way?')"
  "$AGENT_ASK" reopen-on-answer "$id" 2>/dev/null
  "$AGENT_ASK" answer "$id" split >/dev/null 2>&1
  queue_stub
  CLAUDE_CODE_SESSION_ID=answerer AGENT_QUEUE_ITEM=answerer-item run "$AGENT_ASK" reopen "$id"
  assert_success
  # The item is the ask's, not the caller's, and its task is the decision.
  assert_called "agent-queue add --running --repeat --project demo --from ask:$id --slug ask-$id --title chore(asks): carry out the answer to ask $id Carry out the answer to ask $id: beam-free trips a red daily; which way? Answer: split. Build,"
  run grep '^agent-queue add' "$NOTES_FIXTURE/calls.log"
  assert_output --partial ' | sid= item='
  assert_called "agent-queue set ask-$id origin=ask"
  assert_called "agent-queue claim ask-$id --sid sid-8"
  # The session starts on it as the ask's work, and its first message names it.
  assert_called "--resume sid-8 --prompt Answer to ask $id: split. Queue item ask-$id holds the work this answer decides"
  assert_called "--item ask-$id START_ORIGIN=ask"
  # Negative control: a session a live item records keeps that item; fleet-dispatch start --resume
  # re-attaches it, so none is filed and none is passed.
  : >"$NOTES_FIXTURE/calls.log"
  AQ_MINE=ar-12 run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_not_called 'agent-queue add'
  assert_called "--resume sid-8 --prompt Answer to ask $id: split START_ORIGIN="
  assert_not_called '--item'
  # A second reopen reuses the item the first filed: a running one is started on again, a queued one
  # is the queue's to start.
  : >"$NOTES_FIXTURE/calls.log"
  AQ_SHOW=running run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_not_called 'agent-queue add'
  assert_called "--item ask-$id START_ORIGIN=ask"
  : >"$NOTES_FIXTURE/calls.log"
  AQ_SHOW=queued run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_output --partial "its queue item ask-$id is queued; the queue starts it"
  assert_not_called 'agent-queue add'
  assert_not_called 'fleet-dispatch start'
  # A process still holding the session outside tmux gets no item, so no second worker; its answer is a row.
  : >"$NOTES_FIXTURE/calls.log"
  mkdir -p "$HOME/.claude/sessions"
  printf '{"sessionId":"sid-8"}\n' >"$HOME/.claude/sessions/$$.json"
  run "$AGENT_ASK" reopen "$id"
  assert_failure
  assert_output --partial 'session sid-8 still runs outside tmux'
  assert_not_called 'agent-queue add'
  assert_not_called 'fleet-dispatch start'
  # A registry that cannot be read (a sessions path linked to itself) leaves it unseen, not ended.
  rm "$HOME/.claude/sessions/$$.json"
  mkdir -p "$HOME/.claude-x"; ln -s sessions "$HOME/.claude-x/sessions"
  run "$AGENT_ASK" reopen "$id"
  assert_failure
  assert_output --partial 'session sid-8 is unseen (the running sessions could not be read'
  refute_output --partial 'still runs outside tmux'
  assert_not_called 'fleet-dispatch start'
}

@test "a session live on a fleet worker is never reopened here, and target says where it runs" {
  local id
  sandbox_worlds
  sandbox_fleet hp
  mkdir -p "$HOME/.dotfiles" "$HOME/.claude/projects/p"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-9"}\n' "$HOME/.dotfiles" >"$HOME/.claude/projects/p/sid-9.jsonl"
  printf '#!/usr/bin/env bash\nprintf "fleet-dispatch %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  printf '{"session_id":"sid-9","target":"lab/dotfiles:2","pane":"lab/%%4"}\n' >"$SANDBOX/hp/agent-panel.list"
  id="$(CLAUDE_CODE_SESSION_ID=sid-9 post demo 'ship it?')"
  run --separate-stderr "$AGENT_ASK" target --reopen "$id"
  assert_failure
  assert_equal "$stderr" "session runs on hp at hp@lab/dotfiles:2; go to it there"
  "$AGENT_ASK" answer "$id" go >/dev/null 2>&1
  queue_stub
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_output --partial 'is live'
  assert_not_called 'fleet-dispatch start'
  # Negative control: once it is gone from the worker too, the reopen starts it here.
  : >"$SANDBOX/hp/agent-panel.list"
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_called "fleet-dispatch start --project demo --server lab --session dotfiles-ask-$id --window ask-$id"
  # Negative control: the human's own jump (target --reopen) carries no item and keeps the route, hub.
  : >"$NOTES_FIXTURE/calls.log"
  run "$AGENT_ASK" target --reopen "$id"
  assert_success
  assert_called "fleet-dispatch start --project demo --server hub --session dotfiles --window ask-$id"
  assert_not_called "--item"
}

@test "a live read of a worker's session marks a worker past the ssh deadline, and the run's next read skips it (ar-646)" {
  local id
  sandbox_worlds
  sandbox_fleet hp
  mkdir -p "$HOME/.dotfiles" "$HOME/.claude/projects/p"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-9"}\n' "$HOME/.dotfiles" >"$HOME/.claude/projects/p/sid-9.jsonl"
  printf '#!/usr/bin/env bash\nprintf "fleet-dispatch %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/fleet-dispatch"
  # hp hangs as a worker out of memory does; the other worker does not answer, which marks nothing.
  printf '#!/usr/bin/env bash\necho "ssh $*" >>"$NOTES_FIXTURE/calls.log"\n[[ "$*" == *192.0.2.40* ]] || exit 255\nexec sleep 5\n' >"$SANDBOX/bin/ssh"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  id="$(CLAUDE_CODE_SESSION_ID=sid-9 post demo 'ship it?')"
  : >"$NOTES_FIXTURE/calls.log"
  export FLEET_SSH_DEADLINE=1 FLEET_SSH_WEDGED_DIR="$BATS_TEST_TMPDIR/wedged"
  for _ in first second; do
    "$AGENT_ASK" target --reopen "$id" >/dev/null 2>&1 || true
    compgen -G "$FLEET_SSH_WEDGED_DIR/*192.0.2.40" >/dev/null || fail "a live read past its deadline left no wedge mark"
    assert_equal "$(grep -c '192.0.2.40.*worker-panel' "$NOTES_FIXTURE/calls.log")" 1
  done
}

@test "a worker's session is read from the published snapshot, with no ssh to read it" {
  local id
  sandbox_worlds
  sandbox_fleet hp
  mkdir -p "$HOME/.dotfiles" "$HOME/.claude/projects/p" "$XDG_STATE_HOME/fleet"
  printf '{"type":"user","cwd":"%s","sessionId":"sid-9"}\n' "$HOME/.dotfiles" >"$HOME/.claude/projects/p/sid-9.jsonl"
  printf '#!/usr/bin/env bash\nprintf "fleet-dispatch %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  printf '{"at":%s,"ttl":180,"rows":[{"session_id":"sid-9","target":"hp@lab/dotfiles:2","pane":"lab/%%4","host":"hp"}]}\n' \
    "$(date +%s)" >"$XDG_STATE_HOME/fleet/worker-panel.json"
  id="$(CLAUDE_CODE_SESSION_ID=sid-9 post demo 'ship it?')"
  : >"$NOTES_FIXTURE/calls.log"
  run --separate-stderr "$AGENT_ASK" target --reopen "$id"
  assert_failure
  assert_equal "$stderr" "session runs on hp at hp@lab/dotfiles:2; go to it there"
  assert_not_called 'ssh'
}
