#!/usr/bin/env bats
# agent-ask blockers: one ask per blocker, shared across sessions, its answer typed into each, reopen on answer for them, and an ask's check: a gh-login ask against the live login, any ask against its own.
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.

load 'common'

# -- one ask per blocker --
# 2026-11-16: GitHub billing on .dotfiles-private drew 9 pending asks, one per session.

blocked() { # <sid> <project> <blocker> [more post flags...]
  local sid="$1" project="$2" key="$3"; shift 3
  CLAUDE_CODE_SESSION_ID="$sid" "$AGENT_ASK" post --no-recommend knowledge --project "$project" --blocker "$key" \
    --options 'fix=fix billing|wait=wait for the runners' "$@" 'GitHub billing blocks the private checks: fix it?'
}

@test "post --blocker: a joined post adds its context to the ask once, so one card lists every held case" {
  local first
  first="$(blocked sid-1 demo kblack0610/fleet:gate-label --context 'dotfiles#1: label it' 2>/dev/null)"
  blocked sid-2 demo kblack0610/fleet:gate-label --context 'platform#2: label it' >/dev/null 2>&1
  blocked sid-3 demo kblack0610/fleet:gate-label --context 'dotfiles#1: label it' >/dev/null 2>&1
  # A ref that only ends like a listed one is its own entry; one with a listed key replaces it.
  blocked sid-4 demo kblack0610/fleet:gate-label --context 'x/dotfiles#1: label it' >/dev/null 2>&1
  blocked sid-5 demo kblack0610/fleet:gate-label --context 'platform#2: re-add it' >/dev/null 2>&1
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" '1'
  run "$AGENT_ASK" show "$first"
  assert_line 'context: dotfiles#1: label it; x/dotfiles#1: label it; platform#2: re-add it'
}

@test "post --blocker: a second session on the same blocker is recorded on the first ask, not a new one" {
  local first id
  first="$(blocked sid-1 demo Kblack0610/.dotfiles-private:billing 2>/dev/null)"
  run --separate-stderr blocked sid-2 other 'https://github.com/kblack0610/.dotfiles-private.git:Billing'
  assert_success
  assert_output "$first"
  [[ "$stderr" == *"already ask $first"* ]]
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" '1'
  run "$AGENT_ASK" show "$first"
  assert_line 'blocker: kblack0610/.dotfiles-private:billing'
  assert_line 'claude_session: sid-1'
  assert_line 'claude_session: sid-2'
  # Once per session, and the asker stays first.
  blocked sid-2 other kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  assert_equal "$(grep -c '^claude_session: sid-2$' "$(ask_file "$first")")" 1
  assert_equal "$("$AGENT_ASK" show "$first" | sed -n 's/^claude_session: //p' | awk 'NR<=1')" sid-1
  # A blocker ask is not the session's own question: it can still ask one.
  run env CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project other 'ship it?'
  assert_success
  # Negative controls: another cause, a post with its own resume, and a blocker no ask is pending on.
  id="$(blocked sid-3 demo kblack0610/.dotfiles-private:quota 2>/dev/null)"; [ "$id" != "$first" ]
  id="$(blocked sid-4 demo kblack0610/.dotfiles-private:billing --resume '/captain resume' 2>/dev/null)"; [ "$id" != "$first" ]
  "$AGENT_ASK" answer "$first" wait 2>/dev/null
  id="$(blocked sid-5 demo kblack0610/.dotfiles-private:billing 2>/dev/null)"; [ "$id" != "$first" ]
  run "$AGENT_ASK" post --project demo --blocker billing 'no repo?'
  assert_failure 2
  assert_output --partial '<owner/repo>:<cause>'
  run "$AGENT_ASK" post --project demo --blocker foo:bar 'no owner?'
  assert_failure 2
  # A session already waiting on one blocker is refused a second, different one.
  run blocked sid-5 demo git@github.com:kblack0610/.dotfiles-private.git:outage
  assert_failure 2
  assert_output --partial "already has pending ask $id"
}

@test "human-actions.conf: every blocker cause opens with a key of the capabilities.md human-only table" {
  local keys row cause k ok
  keys="$(sed -n '/^## The human/,$p' "$REPO_ROOT/.local/src/docs/capabilities.md" | sed -n 's/^| `\([a-z0-9-]*\)` |.*/\1/p')"
  [ -n "$keys" ]
  while IFS= read -r row; do
    cause="${row%%=*}"; cause="${cause#*:}"; ok=""
    for k in $keys; do if [[ "$cause" == "$k" || "$cause" == "$k"-* ]]; then ok=1; fi; done
    [ -n "$ok" ] || { echo "human-actions.conf cause $cause opens with no capabilities.md key" >&2; return 1; }
  done < <(grep -v '^#' "$REPO_ROOT/.config/agent-ask/human-actions.conf" | grep .)
}

@test "post: two sessions asking for the same human-only action share one ask, with no --blocker" {
  export AGENT_ASK_ACTIONS_CONF="$REPO_ROOT/.config/agent-ask/human-actions.conf"
  export AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md"
  local first id
  scope() { # <sid> <project> [more post flags...] <question>: the same action, worded two ways
    local sid="$1" project="$2"; shift 2
    CLAUDE_CODE_SESSION_ID="$sid" "$AGENT_ASK" post --no-recommend knowledge --project "$project" --options 'run=you run it|skip=leave it' "$@"
  }
  first="$(scope sid-1 demo 'Run gh auth refresh -s workflow on the workstation so PR 1413 can merge?' 2>/dev/null)"
  run --separate-stderr scope sid-2 other 'Add the workflow scope to the workstation GitHub login?'
  assert_success
  assert_output "$first"
  [[ "$stderr" == *"already ask $first"* ]]
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" 1
  run "$AGENT_ASK" show "$first"
  assert_line 'blocker: kblack0610/fleet:local-auth-state-gh-workflow'
  # A question that only mentions the scope, and a post the human floor makes an approval, stay their own ask.
  id="$(scope sid-8 demo 'Should the release workflow scope cover the docs job?' 2>/dev/null)"; [ "$id" != "$first" ]
  id="$(scope sid-9 demo 'Run gh auth refresh -s workflow and raise the DELAY_RULES limit?' 2>/dev/null)"; [ "$id" != "$first" ]
  assert_line 'claude_session: sid-2'
  # Negative controls: another action, one ask naming two actions, a post with its own resume,
  # and an unrelated question each stay their own ask.
  id="$(scope sid-3 demo 'Label PR 3737 with the gate-change label?' 2>/dev/null)"; [ "$id" != "$first" ]
  id="$(scope sid-4 demo 'Run gh auth refresh -s workflow and apply the gate-change label?' 2>/dev/null)"; [ "$id" != "$first" ]
  id="$(scope sid-5 demo --resume 'run: agent-land 9' 'Run gh auth refresh -s workflow on the workstation?' 2>/dev/null)"; [ "$id" != "$first" ]
  id="$(scope sid-6 demo 'Which name should the new queue lane take?' 2>/dev/null)"; [ "$id" != "$first" ]
  run "$AGENT_ASK" show "$id"
  refute_line --regexp '^blocker: '
  # With no conf the post is its own ask, as before.
  id="$(AGENT_ASK_ACTIONS_CONF=/nonexistent scope sid-7 demo 'Run gh auth refresh -s workflow on the workstation?' 2>/dev/null)"
  [ "$id" != "$first" ]
}

# ar-10083: asks XU0Qdb and dKGEOX waited on the human for the gh workflow scope while a fleet worker held it.
@test "post: a queue session blocked on the gh workflow scope tags its item needs:workflow-scope and requeues it, filing no ask" {
  export AGENT_ASK_ACTIONS_CONF="$REPO_ROOT/.config/agent-ask/human-actions.conf"
  export AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md"
  export AGENT_ASK_HOSTS_SNAP="$BATS_TEST_TMPDIR/hosts.json"
  echo '[{"name":"w1","kit":["claude"]},{"name":"w2","kit":["claude","ghwf"]},{"name":"ws","holder":true}]' >"$AGENT_ASK_HOSTS_SNAP"
  queue_stub
  export AQ_SHOW=running AQ_TAGS=tier3
  local bl=kblack0610/fleet:local-auth-state-gh-workflow
  asks() { find "$HOME/.agent/asks" -name '*.md' | wc -l; }
  wf() { CLAUDE_CODE_SESSION_ATTENDED='' CLAUDE_CODE_SESSION_ID=${SID:-sid-1} AGENT_QUEUE_ITEM=wf-1 "$AGENT_ASK" post --no-recommend knowledge --project demo --options 'run=you run it|skip=leave it' "$@"; }
  run --separate-stderr wf --blocker "$bl" 'Grant the workflow scope so PR 12 can push?'
  assert_failure 2
  [[ "$stderr" == *"no ask filed"*"wf-1 is tagged needs:workflow-scope"* ]]
  assert_called 'agent-queue set wf-1 tags=tier3 needs:workflow-scope'
  assert_called 'agent-queue move wf-1 queued --cause blocked --if running'
  assert_equal "$(asks)" 0
  # A blocker derived from words that name the gh scope takes the same route.
  : >"$NOTES_FIXTURE/calls.log"
  run wf 'Run gh auth refresh -s workflow on the workstation so PR 12 can merge?'
  assert_failure 2
  assert_called 'agent-queue move wf-1 queued --cause blocked --if running'
  assert_equal "$(asks)" 0
  # A review stacked on an open PR moves to a scoped worker like any other item (ar-12597).
  : >"$NOTES_FIXTURE/calls.log"
  AQ_AFTER=ar-1 run wf --blocker "$bl" 'Grant the workflow scope so PR 12 can push?'
  assert_failure 2
  assert_called 'agent-queue move wf-1 queued --cause blocked --if running'
  assert_equal "$(asks)" 0
  # A move that fails puts the tags back and files the ask.
  : >"$NOTES_FIXTURE/calls.log"
  SID=sid-2 AQ_MOVE_FAIL=1 run --separate-stderr wf --blocker "$bl" 'Grant the workflow scope so PR 12 can push?'
  assert_success
  [[ "$stderr" == *"could not move wf-1 back to the queue, so put its tags back"* ]]
  assert_called 'agent-queue set wf-1 tags=tier3'
  assert_equal "$(asks)" 1
  # Negative controls, each filing the ask (joining the one above) and touching no item: an item already
  # tagged, one not running, a red item (dispatch keeps it here), an attended session, a
  # derived blocker from words that name no gh scope, a snapshot with no ghwf worker, no item at all.
  : >"$NOTES_FIXTURE/calls.log"
  SID=sid-3 AQ_TAGS=needs:workflow-scope run wf --blocker "$bl" 'Grant the workflow scope so PR 12 can push?'
  assert_success
  SID=sid-4 AQ_SHOW=queued run wf --blocker "$bl" 'Grant the workflow scope so PR 12 can push?'
  assert_success
  SID=sid-5 AQ_TAGS=red run wf --blocker "$bl" 'Grant the workflow scope so PR 12 can push?'
  assert_success
  CLAUDE_CODE_SESSION_ATTENDED=1 CLAUDE_CODE_SESSION_ID=sid-7 AGENT_QUEUE_ITEM=wf-1 run "$AGENT_ASK" post --no-recommend knowledge --project demo --options 'run=you run it|skip=leave it' --blocker "$bl" 'Grant the workflow scope so PR 12 can push?'
  assert_success
  SID=sid-8 run wf 'Should I add a lint for the workflow scope of reusable workflows?'
  assert_success
  echo '[{"name":"w1","kit":["claude"]}]' >"$AGENT_ASK_HOSTS_SNAP"
  SID=sid-9 run wf --blocker "$bl" 'Grant the workflow scope so PR 12 can push?'
  assert_success
  rm "$AGENT_ASK_HOSTS_SNAP"
  SID=sid-10 run wf --blocker "$bl" 'Grant the workflow scope so PR 12 can push?'
  assert_success
  echo '[{"name":"w2","kit":["ghwf"]}]' >"$AGENT_ASK_HOSTS_SNAP"
  CLAUDE_CODE_SESSION_ATTENDED='' CLAUDE_CODE_SESSION_ID=sid-11 run "$AGENT_ASK" post --no-recommend knowledge --project demo --options 'run=you run it|skip=leave it' --blocker "$bl" 'Grant the workflow scope so PR 12 can push?'
  assert_success
  assert_not_called 'agent-queue move'
  assert_not_called 'agent-queue set'
  # One ask on the blocker, the derived control's included: each control took the ask path on this blocker.
  assert_equal "$(asks)" 1
}

@test "sessions that hit one blocker at once file one ask between them" {
  local s
  for s in 1 2 3 4 5 6; do blocked "sid-$s" demo kblack0610/.dotfiles-private:billing >/dev/null 2>&1 & done
  wait
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" 1
  assert_equal "$(grep -c '^claude_session: ' "$(find "$HOME/.agent/asks" -name '*.md')")" 6
}

@test "a session that joins a blocker ask during the judge's call has the judge's live answer delivered" {
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  sandbox_runner_on ask-judge; sandbox_runner_on ask-resume
  printf '{"session_id":"sid-1","pane":"%%1","status":"idle"}\n{"session_id":"sid-2","pane":"%%2","status":"idle"}\n' \
    > "$NOTES_FIXTURE/agent-panel.list"
  # The judge's call is where the second session joins: it posts the same blocker mid-call.
  cat > "$BATS_TEST_TMPDIR/judge" <<SH
#!/usr/bin/env bash
CLAUDE_CODE_SESSION_ID=sid-2 SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project other \
  --blocker kblack0610/.dotfiles-private:billing 'GitHub billing blocks the private checks: fix it?' >/dev/null 2>&1
printf '%s\n' '$(score ship_deploy)'
SH
  chmod +x "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
  local id; id="$(blocked sid-1 demo kblack0610/.dotfiles-private:billing --recommend fix 2>/dev/null)"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
  assert_line 'claude_session: sid-2'
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "agent-panel send --pane %2 "
  # The asker read the answer at post; it is not typed in again.
  assert_not_called "agent-panel send --pane %1 "
}

@test "a shared blocker ask's answer is typed into every live session waiting on it" {
  sandbox_runner_on ask-resume
  printf '{"session_id":"sid-1","pane":"%%1","status":"idle"}\n{"session_id":"sid-2","pane":"%%2","status":"idle"}\n' \
    > "$NOTES_FIXTURE/agent-panel.list"
  local id; id="$(blocked sid-1 demo kblack0610/.dotfiles-private:billing 2>/dev/null)"
  blocked sid-2 other kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  "$AGENT_ASK" answer "$id" wait 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "agent-panel send --pane %1 Answer to ask $id: wait"
  assert_called "agent-panel send --pane %2 Answer to ask $id: wait"
  run "$AGENT_ASK" show "$id"
  assert_line 'delivery_note: typed into the 2 live sessions waiting on its blocker'
  assert_not_called 'chore(ask)'
}

@test "settle-session: a reply in an attached session answers the shared ask, or takes only that session off" {
  local id; id="$(blocked sid-1 demo kblack0610/.dotfiles-private:billing 2>/dev/null)"
  blocked sid-2 other kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  blocked sid-3 other kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  run "$AGENT_ASK" settle-session sid-2 answered "whats going on here?"
  assert_success
  assert_output --partial 'no longer waits on blocker ask'
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  refute_line 'claude_session: sid-2'
  # The asker going off hands the ask to the next session on it.
  "$AGENT_ASK" settle-session sid-1 answered "not now" >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_equal "$(sed -n "s/^claude_session: //p" "$(ask_file "$id")" | awk 'NR<=1')" sid-3
  # A mention of an option is no pick: sid-3 still comes off the shared ask, as on any other reply.
  blocked sid-4 other kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  "$AGENT_ASK" settle-session sid-4 answered "still no reason to wait on billing" >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  refute_line 'claude_session: sid-4'
  # The last session on it: a reply naming an option answers it.
  "$AGENT_ASK" settle-session sid-3 answered "fix" >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answer: fix'
}

@test "settle-session: the last session that asked for a reopen leaving clears the reopen resume" {
  local id; id="$(blocked sid-1 demo kblack0610/.dotfiles-private:billing 2>/dev/null)"
  blocked sid-2 demo kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" reopen-on-answer "$id" 2>/dev/null
  grep -qx 'resume: run: agent-ask reopen' "$(ask_file "$id")"
  "$AGENT_ASK" settle-session sid-1 answered "not now" >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  # sid-2 never asked to be reopened, so nothing is left for the answer to reopen.
  refute_line --partial 'reopen'
  # Negative control: sid-2 asking for it sets the resume again.
  CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" reopen-on-answer "$id" 2>/dev/null
  grep -qx 'reopen: sid-2' "$(ask_file "$id")"
}

@test "reopen-on-answer: every session that closed over a shared blocker ask is reopened with the answer" {
  local id
  sandbox_worlds
  mkdir -p "$HOME/.dotfiles" "$HOME/.claude/projects/p"
  for s in sid-8 sid-9 sid-10; do
    printf '{"type":"user","cwd":"%s","sessionId":"%s"}\n' "$HOME/.dotfiles" "$s" >"$HOME/.claude/projects/p/$s.jsonl"
  done
  printf '#!/usr/bin/env bash\nprintf "fleet-dispatch %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/fleet-dispatch"
  printf '#!/usr/bin/env bash\n[ "${1:-}" != caller ] || exec bash "%s/tests/helpers/stubs/agent-panel" "$@"\nexit 0\n' "$REPO_ROOT" >"$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/fleet-dispatch" "$SANDBOX/bin/agent-panel"
  id="$(blocked sid-8 demo kblack0610/.dotfiles-private:billing 2>/dev/null)"
  blocked sid-9 demo kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  blocked sid-10 demo kblack0610/.dotfiles-private:billing >/dev/null 2>&1
  CLAUDE_CODE_SESSION_ID=sid-9 run "$AGENT_ASK" reopen-on-answer "$id"
  assert_success
  CLAUDE_CODE_SESSION_ID=sid-8 run "$AGENT_ASK" reopen-on-answer "$id"
  assert_success
  grep -qx 'resume: run: agent-ask reopen' "$(ask_file "$id")"
  "$AGENT_ASK" answer "$id" wait >/dev/null 2>&1
  queue_stub
  run "$AGENT_ASK" reopen "$id"
  assert_success
  assert_called "--window ask-$id --cwd $HOME/.dotfiles --resume sid-8 --prompt Answer to ask $id: wait"
  assert_called "--window ask-$id-sid-9 --cwd $HOME/.dotfiles --resume sid-9 --prompt Answer to ask $id: wait"
  # Each session works the answer under its own item.
  assert_called "--item ask-$id-sid-9"
  # Negative control: a session that never closed over it is left alone (its window still has it).
  assert_not_called '--resume sid-10'
}

# -- a gh-login ask is checked against the live login --
# 2026-11-17: gh was back by 16:30, and asks filed at 17:00, 17:02 and 18:18 saying it was signed out
# waited 6h on the human (uvpJYi, WZSUYM, mPaMUq, G0quqU).

@test "post: an ask that says gh is signed out is refused while gh auth status is clean, and filed while it is not" {
  local q='gh is signed out on the workstation: can you run gh auth login so the soccer work can land?'
  run --separate-stderr "$AGENT_ASK" post --project demo "$q"
  [ "$status" -eq 2 ]
  [[ "$stderr" == *"its check passes on"*"(gh auth status --hostname github.com --active)"*"Rerun the step that failed"* ]]
  [ -z "$(ls "$HOME/.agent/asks/demo" 2>/dev/null)" ]
  assert_called 'gh auth status --hostname github.com --active'
  # A blocker on the gh login is the same ask, whatever its question says.
  run --separate-stderr "$AGENT_ASK" post --project demo --blocker ws/gh:auth 'can you sign the workstation in?'
  [ "$status" -eq 2 ]
  [[ "$stderr" == *"its check passes on"* ]]
  [ -z "$(ls "$HOME/.agent/asks/demo" 2>/dev/null)" ]
  touch "$GH_FIXTURE/auth.fail"
  local id; id="$(FLEET_HOST=ws "$AGENT_ASK" post --project demo "$q")"
  run "$AGENT_ASK" show "$id"
  assert_line 'check: gh auth status --hostname github.com --active'
  assert_line 'host: ws'
  # Negative controls: an ask about anything else, one that quotes someone saying it, an approval
  # and an audit neither run gh nor carry the fields.
  : > "$NOTES_FIXTURE/calls.log"; rm "$GH_FIXTURE/auth.fail"
  for q in 'should fleet-node print gh auth status?' 'should fleet-bootstrap run gh auth login on new workers?' \
    'the judge answered "gh is signed out: will you run gh auth login?" with "a"; your pick?'; do
    id="$("$AGENT_ASK" post --project other "$q")"
    run "$AGENT_ASK" show "$id"
    refute_line --partial 'check:'
  done
  id="$("$AGENT_ASK" post --project other --kind approval 'gh is signed out: approve rotating the runner token?')"
  "$AGENT_ASK" post --project other --audit-of "$id" 'gh is signed out: was that right?' >/dev/null
  assert_not_called 'gh auth'
}

@test "assume-due answers a pending gh-login ask as the judge once gh auth status is clean on its host" {
  touch "$GH_FIXTURE/auth.fail"
  local id; id="$(FLEET_HOST=ws "$AGENT_ASK" post --project demo 'gh is logged out here: will you run gh auth login?')"
  FLEET_HOST=ws "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  rm "$GH_FIXTURE/auth.fail"
  # Another machine's ask is not this one's to check: it stays pending here (the roster has no ws).
  sandbox_fleet
  "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  # A parked ask is answered too: what it waits on is done. The post-time judge's cell goes, so an
  # override of this answer counts against no type.
  park_ask "$id" 2099-01-01
  grep -q '^parked_until: 2099' "$HOME/.agent/asks/demo/$id.md"
  printf 'judge_type: engineering_design\njudge_level: repo\n' >> "$HOME/.agent/asks/demo/$id.md"
  FLEET_HOST=ws "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answered_by: judge'
  assert_line 'judge_rule: check'
  refute_line --partial 'judge_type:'
  refute_line --partial 'judge_level:'
  assert_line --regexp '^answer: done: its check passed on ws at [0-9:]+ \(gh auth status --hostname github\.com --active\)\. Rerun the step that needed it\.$'
  assert_line 'delivery: queued'
}

@test "a gh-login ask from a roster worker is checked there, and sweep answers it too" {
  sandbox_fleet w1 1
  touch "$GH_FIXTURE/auth.fail"
  local id; id="$(FLEET_HOST=w1 "$AGENT_ASK" post --project demo 'GitHub CLI lost its login on w1: run gh auth login?')"
  "$AGENT_ASK" assume-due
  assert_called 'ssh'
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  sandbox_fleet w1 0
  run "$AGENT_ASK" sweep demo
  assert_output --partial "$id	answered check	check	its check passed on w1 at"
  run "$AGENT_ASK" show "$id"
  assert_line 'answered_by: judge'
}

# -- any ask against its own check --
# 2026-12-03: ask Rc359I's why said razer ssh worked since 12-02 14:20, a claim no pass re-ran; the
# judge sent it to the human, and the high H2 item held on it waited until 12-03 10:36 (ar-7494).

@test "check: an ask the judge sent to the human is answered with its recommendation once the asker's check passes, and the item held on it is released" {
  fake_judge "$(SCORE_TYPE=engineering_design score knowledge)"
  # A queue stand-in: ask-holds prints the holds file; nothing else is held or the human's.
  cat > "$BATS_TEST_TMPDIR/aq" <<FAKE
#!/usr/bin/env bash
case "\$1" in ask-holds) cat "$SANDBOX/holds" 2>/dev/null ;; esac
exit 0
FAKE
  chmod +x "$BATS_TEST_TMPDIR/aq"
  export AGENT_ASK_QUEUE_CMD="$BATS_TEST_TMPDIR/aq" FLEET_HOST=ws
  local id ok="$BATS_TEST_TMPDIR/ssh ok"
  id="$("$AGENT_ASK" post --project demo --options 'fixed=I restored the key; ssh works|leave=razer stays unreachable' \
    --recommend fixed --why 'ssh to razer works again' 'Will you restore the workstation ssh key on razer?' 2>/dev/null)"
  printf 'h2-p1\t%s\tfixed\n' "$id" > "$SANDBOX/holds"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge: human'
  # The asker may not answer it, and the refusal names its pick, not a check.
  run "$AGENT_ASK" answer --by agent "$id" fixed
  assert_failure
  assert_output --partial "agent-ask recommend $id"
  refute_output --partial "agent-ask check $id"
  # A check that fails now is kept, and the ask stays pending.
  run "$AGENT_ASK" check "$id" "test -f '$ok'"
  assert_success
  assert_output --partial 'keeps its check'
  "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line "check: test -f '$ok'"
  assert_line 'host: ws'
  touch "$ok"
  "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'answer: fixed'
  assert_line 'answered_by: judge'
  assert_line 'judge_rule: check'
  assert_line --regexp "^judge_reason: its check passed on ws at [0-9:]+: test -f '.*ssh ok'$"
  assert_line 'delivery: queued'
}

@test "check: refused on an approval, a judge-authority ask, a wait on a build, more than one command word, and an ask with options or post while it passes; with no options it answers done; a held item it would not release keeps the ask" {
  cat > "$BATS_TEST_TMPDIR/aq" <<FAKE
#!/usr/bin/env bash
case "\$1" in ask-holds) cat "$SANDBOX/holds" 2>/dev/null ;; esac
exit 0
FAKE
  chmod +x "$BATS_TEST_TMPDIR/aq"
  export AGENT_ASK_QUEUE_CMD="$BATS_TEST_TMPDIR/aq" FLEET_HOST=ws
  local id run_check
  id="$("$AGENT_ASK" post --project demo --kind approval 'approve the deploy?' 2>/dev/null)"
  run "$AGENT_ASK" check "$id" true
  assert_failure 2
  run "$AGENT_ASK" post --project demo --kind approval --check true 'approve the deploy?'
  assert_failure 2
  # An ask naming the judge's own authority is the human's, whatever a check says: one posted before
  # that rule (its question edited in here, since post now makes it an approval) is refused too.
  id="$("$AGENT_ASK" post --project demo 'may I widen the gate?' 2>/dev/null)"
  sed -i 's/^question: .*/question: may I widen judge.rs so it answers approvals?/' "$(ask_file "$id")"
  AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md" run "$AGENT_ASK" check "$id" true
  assert_failure 2
  assert_output --partial "names judge.rs"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  # An ask that only waits on a build is refused, naming the ci/ gate; one only a person can end files (ar-13254).
  run_check='gh run view 53039176996 --json conclusion --jq .conclusion | grep -qx success'
  run "$AGENT_ASK" post --project demo --kind gate --options 'retry=land it|close=drop it' --check "$run_check" \
    'Resume landing PR #7746 after its main-branch CI build is green, or close it?'
  assert_failure 2
  assert_output --partial 'agent-ask post: this asks the human nothing'
  assert_output --partial '--gate ci/<owner>/<repo>/<workflow file>/<sha>'
  # Filed with no check and words that name no wait, it is refused once the check says what it waits on.
  id="$("$AGENT_ASK" post --project demo --kind gate --options 'resume=go on|hold=stay' 'Resume the landing?' 2>/dev/null)"
  run "$AGENT_ASK" check "$id" "$run_check"
  assert_failure 2
  assert_output --partial 'agent-ask check: this asks the human nothing'
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  refute_line --regexp '^check: '
  run "$AGENT_ASK" post --project demo --kind gate --options 'fix=new PSU and SD card|retire=take it down' --check false \
    'The bedroom speaker Pi is dead (bad supply, failed SD card): fix it with a new PSU and SD card, or retire it?'
  assert_success
  # The command is one quoted argument, kept as typed: unquoted words are refused, not joined.
  id="$("$AGENT_ASK" post --project demo --options 'a=do a|b=do b' 'a or b?' 2>/dev/null)"
  run "$AGENT_ASK" check "$id" test -f '/tmp/a b'
  assert_failure 2
  assert_output --partial "one quoted line"
  # With options, a check that passes already is refused and leaves the ask as it was (ar-13577).
  cp "$(ask_file "$id")" "$BATS_TEST_TMPDIR/before"
  run "$AGENT_ASK" check "$id" true
  assert_failure 2
  assert_output --partial "$id has options and its check passes on ws already (true)"
  run diff "$BATS_TEST_TMPDIR/before" "$(ask_file "$id")"
  assert_success
  # With no options, a passing check answers done, as the gh check always has.
  id="$("$AGENT_ASK" post --project demo 'is the new key on razer?' 2>/dev/null)"
  run "$AGENT_ASK" check "$id" 'test  -n x'
  assert_success
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'
  assert_line 'check: test  -n x'
  assert_line --regexp '^answer: done: its check passed on ws at [0-9:]+ \(test -n x\)\. Rerun the step that needed it\.$'
  # post refuses an ask whose check passes already: it would wait on nothing.
  run --separate-stderr "$AGENT_ASK" post --project demo --options 'a=do a|b=do b' --recommend a --check true 'which port, a or b?'
  [ "$status" -eq 2 ]
  [[ "$stderr" == *"its check passes on ws (true)"* ]]
  # A held item that only `b` releases: answering `a` would leave it held, so the ask stays pending.
  local act="$BATS_TEST_TMPDIR/act"
  id="$("$AGENT_ASK" post --project demo --options 'a=do a|b=do b' --recommend a --check "test -f '$act'" 'which disk, a or b?' 2>/dev/null)"
  printf 'item-1\t%s\tb\n' "$id" > "$SANDBOX/holds"
  touch "$act"
  "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line "check: test -f '$act'"
  : > "$SANDBOX/holds"
  "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'answer: a'
}

# loop_ask <machine>: the loop ask of one spent red, posted as that machine's triage pass does. The ask store and the
# notes are shared (HOME); the spent and held files are the machine's own. A process of its own, so it opens its
# scratch dir as fleet-triage's entry point does.
loop_ask() {
  env -u CLAUDE_CODE_SESSION_ID TRIAGE_ASK_CMD="$AGENT_ASK" KPI_BOARD=demo \
    TRIAGE_SPENT_FILE="$BATS_TEST_TMPDIR/$1/spent" TRIAGE_HELD_FILE="$BATS_TEST_TMPDIR/$1/held" \
    "$REPO_ROOT/.local/bin/fleet-triage" store triage-spent-ask --cause c1 --key "check(watch): gate-budget tripped since" --slugs "ar-1 o/r#5, ar-2 o/r#6" --final ar-2 --found "the bound counts idle hours" --closes 2 <<<"[]"
}

# 2026-12-22 (ar-11439): dotfiles-gate-budget was asked as sOxfME on one machine and as aJA7Kr on another while
# the row the first answer filed was open, so ar-11407 repeated its work.
@test "a loop question answered on one machine is not asked again from another while the row its answer filed is open (ar-11439)" {
  fake_judge "$(score ship_deploy "" "a fix that can be reverted.")"
  queue_stub   # a queue that reads, with no work of the human's: unread, it holds an ask with a drop option for them
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  local first
  first="$(loop_ask razer)"
  assert_regex "$first" '^[A-Za-z0-9]{6}$'
  run "$AGENT_ASK" show "$first"
  assert_line 'status: answered'
  assert_line 'blocker: fleet-bench/triage:gate-budget'
  # answered, its row not filed yet: the second machine posts nothing and records no id, so a later pass asks again
  run --separate-stderr loop_ask cachyos
  assert_success
  assert_output ''
  assert_regex "$stderr" "was answered \"fix\" in ask $first"
  assert_equal "$(the_ask | wc -l)" 1
  "$AGENT_ASK" deliver --all 2>/dev/null
  assert_called "(ask $first)"
  # the row as inbox-triage leaves it, retitled over its was: line (the notes stub writes none)
  local sheet="$HOME/.notes/lab/projects/current/demo/README.md"
  mkdir -p "$(dirname "$sheet")"
  printf -- '- [ ] fix(ci): fix the gate-budget check <!-- id:sh-9 -->\n  was: #agent chore(ask): Fix the check, wait or drop? -> answered: fix (ask %s) #size/s\n' "$first" > "$sheet"
  local before; before="$(cat "$(ask_file "$first")")"
  run --separate-stderr loop_ask cachyos
  assert_output ''
  assert_regex "$stderr" "was answered \"fix\" in ask $first"
  assert_equal "$(the_ask | wc -l)" 1
  # an answered ask is a record: the later post adds nothing to it
  assert_equal "$(cat "$(ask_file "$first")")" "$before"
  # negative control: a session waits for an answer of its own, so its post on the blocker is a new ask
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-a "$AGENT_ASK" post --project demo --blocker fleet-bench/triage:gate-budget 'is the gate budget right?'
  assert_success
  refute_output "$first"
  assert_equal "$(the_ask | wc -l)" 2
  rm "$(ask_file "$output")"
  # negative control: another question of the same family (its options differ) is not held by that answer
  run --separate-stderr env -u CLAUDE_CODE_SESSION_ID "$AGENT_ASK" post --file-answer --project demo --blocker fleet-bench/triage:gate-budget \
    --options 'keep=the bound stays as it is|raise=the bound goes up' --recommend keep --why 'it holds' 'Keep the gate budget bound or raise it?'
  assert_success
  refute_output "$first"
  assert_equal "$(the_ask | wc -l)" 2
  rm "$(ask_file "$output")"
  # negative control: the row closed and the red is back, so the answer was tried and the question is new
  close_row demo
  run --separate-stderr loop_ask cachyos
  assert_success
  assert_regex "$output" '^[A-Za-z0-9]{6}$'
  refute_output "$first"
  assert_equal "$(the_ask | wc -l)" 2
}
