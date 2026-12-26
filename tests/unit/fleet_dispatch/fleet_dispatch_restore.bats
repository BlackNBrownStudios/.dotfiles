#!/usr/bin/env bats
# fleet-dispatch, record and restore of the panes of a lost server, and the batches a restore wakes.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 67 (estimated from the 215 s its source file measured over 87 tests; tests/shard.sh reads it until main's table lists this file)

load 'common'

# paced_restore <n> -- n lost conversations, each listed by a running queue item, so each reopen is
# a wake (the restore prompt); agent-hold is the real one in the sandbox.
paced_restore() {
  restore_setup
  G="$SANDBOX/repos/game"
  export AGENT_HOLD_DIR="$SANDBOX/holds"
  LOST="$FLEET_DISPATCH_DIR/panes/hub.lost.json"; mkdir -p "${LOST%/*}"
  stub agent-hold "exec '$REPO_ROOT/.local/bin/agent-hold' \"\$@\""
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"'
  # A server restore starts must not hold the restore lock: it would block every later walk.
  stub tmx 'echo "tmx $*" >> "$NOTES_FIXTURE/calls.log"; ! ls -l /proc/$$/fd | grep -q restore.lock || echo "tmx holds the restore lock" >> "$NOTES_FIXTURE/calls.log"'
  local i
  for ((i = 1; i <= $1; i++)); do
    lost_pane "w$i" "$G" "conv-$i"
    CLAUDE_CODE_SESSION_ID="conv-$i" agent-queue add --project game --running --slug "item-$i" "item $i" >/dev/null
  done
}

@test "record keeps each pane's session, window and cwd, with the conversation found under the pane" {
  record_setup
  world '10 1000' "$PANE1" "$PANE2"
  echo '{"pane":"lab/%2","session_id":"another-world","cwd":"/x"}' >> "$NOTES_FIXTURE/panel.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_equal "$(jq -c '[.server, .instance]' "$RECORD")" '["hub","10 1000"]'
  assert_equal "$(jq -c '.panes[0]' "$RECORD")" '{"session":"dotfiles","window":"crash","cwd":"/work/tree","claude":"conv-1"}'
  assert_equal "$(jq -c '.panes[1]' "$RECORD")" '{"session":"dotfiles","window":"zsh","cwd":"/plain/dir","claude":""}'
  assert_not_called 'agent-notify'
}

@test "record: a codex, opencode or agy row in a pane is no Claude conversation, so restore never resumes it as one (ar-4125)" {
  record_setup
  world '10 1000' "$PANE1" "$PANE2"
  # agent-panel lists every harness; only the claude row's session id is a conversation to reopen
  printf '%s\n' '{"pane":"hub/%1","harness":"claude","session_id":"conv-1","cwd":"/work/tree"}' \
    '{"pane":"hub/%2","harness":"codex","session_id":"thread-9","cwd":"/plain/dir"}' > "$NOTES_FIXTURE/panel.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_equal "$(jq -c '[.panes[].claude]' "$RECORD")" '["conv-1",""]'
  # negative control: the same pane as a claude row is recorded
  printf '%s\n' '{"pane":"hub/%2","harness":"claude","session_id":"conv-2","cwd":"/plain/dir"}' > "$NOTES_FIXTURE/panel.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_equal "$(jq -c '[.panes[].claude]' "$RECORD")" '["","conv-2"]'
}

@test "record keeps the last record when agent-panel fails, and still sees a server die" {
  record_setup
  world '10 1000' "$PANE1"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  stub agent-panel 'exit 1'
  world '10 1000' "$PANE2"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_output --partial 'agent-panel failed'
  assert_equal "$(jq -r '.panes[0].claude' "$RECORD")" conv-1
  world ''
  "$REPO_ROOT/.local/bin/fleet-dispatch" record 2>/dev/null
  assert_called 'tmux hub server died 1 conversation(s)'
  [ -f "$LOST" ] || fail "record not kept as lost"
}

@test "record pages once when a server dies and keeps its last record for restore" {
  record_setup
  world '10 1000' "$PANE1"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  world ''
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_called 'agent-notify -p high -t tmux hub server died 1 conversation(s) were on it'
  [ -f "$LOST" ] && [ ! -f "$RECORD" ] || fail "record not kept as lost"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_equal "$(grep -c 'agent-notify' "$NOTES_FIXTURE/calls.log")" 1
}

@test "a planned reboot (the session-snapshot marker, older than the boot) keeps the lost record and does not page" {
  record_setup
  : > "$HOME/.agent/maintenance"
  touch -d '-10 minutes' "$HOME/.agent/maintenance"
  export FLEET_BOOT_TIME=$(( $(date +%s) - 120 ))
  world '10 1000' "$PANE1"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  world ''
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  [ -f "$LOST" ] || fail "record not kept as lost"
  ! grep -q 'agent-notify' "$NOTES_FIXTURE/calls.log" || fail "a planned reboot paged"
}

@test "a marker newer than the boot (down, no reboot yet) still pages a server death" {
  record_setup
  : > "$HOME/.agent/maintenance"
  export FLEET_BOOT_TIME=$(( $(date +%s) - 3600 ))
  world '10 1000' "$PANE1"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  world ''
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_called 'agent-notify -p high -t tmux hub server died'
}

@test "record sees a server restarted between two records, and a later empty death keeps the lost record" {
  record_setup
  world '10 1000' "$PANE1"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  world '11 2000' "$PANE2"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_called 'tmux hub server died 1 conversation(s)'
  assert_equal "$(jq -r '.panes[0].claude' "$LOST")" conv-1
  assert_equal "$(jq -r .instance "$RECORD")" '11 2000'
  world ''
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_called 'tmux hub server died 0 conversation(s)'
  assert_equal "$(jq -r '.panes[0].claude' "$LOST")" conv-1
  [ ! -f "$RECORD" ] || fail "an empty record stayed"
}

@test "restore keeps a record that grew during its walk, so a rerun reopens the new death's conversations" {
  restore_setup
  lost_pane one "$SANDBOX/repos/game" conv-1
  # A death world_lost adds while the restore walks the record.
  stub tmx 'echo "tmx $*" >> "$NOTES_FIXTURE/calls.log"
    f="$FLEET_DISPATCH_DIR/panes/hub.lost.json"; jq ".panes += [{session: \"dotfiles\", window: \"two\", cwd: \"/x\", claude: \"conv-2\"}]" "$f" > "$f.n" && mv "$f.n" "$f"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_failure
  assert_output --partial 'hub: its record grew during the restore'
  assert_equal "$(jq -r '.panes[1].claude' "$FLEET_DISPATCH_DIR/panes/hub.lost.json")" conv-2
}

@test "restore reopens nothing and keeps the record while the running sessions cannot be read" {
  restore_setup
  lost_pane one "$SANDBOX/repos/game" conv-1
  mkdir -p "$HOME/.claude-x"; ln -s sessions "$HOME/.claude-x/sessions"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_failure
  assert_output --partial 'the running sessions cannot be read'
  refute_output --partial 'already running'
  assert_not_called '--resume conv-1'
  [ -f "$FLEET_DISPATCH_DIR/panes/hub.lost.json" ] || fail "the record was consumed"
  [ -e "$FLEET_DISPATCH_DIR/panes/.restore-owed" ] || fail "a record it could not walk lost its retry"
  # The unit's walk is retried each minute, so its page carries one key while the records are the same.
  FLEET_RESTORE_PAGE=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  FLEET_RESTORE_PAGE=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_equal "$(grep -o -- '-d restore-unread:[^ ]*' "$NOTES_FIXTURE/calls.log" | uniq -c | awk '{print $1}')" 2
  # No reopen was tried, so none is said to have failed, and the key a failed reopen pages under is unspent.
  assert_not_called 'a reopen failed'
  assert_not_called 'restore-failed:'
  # Negative control: once the registry reads, the same record reopens and nothing is owed.
  rm "$HOME/.claude-x/sessions"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called '--resume conv-1'
  [ ! -e "$FLEET_DISPATCH_DIR/panes/.restore-owed" ] || fail "the owed marker outlived the restore"
}

@test "a restore whose running sessions stop reading mid-walk keeps the record and its retry, and calls no pane running" {
  restore_setup
  lost_pane one "$SANDBOX/repos/game" conv-1
  lost_pane two "$SANDBOX/repos/game" conv-2
  f="$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  jq '.at = "2026-11-20T14:36:00-08:00"' "$f" > "$f.new" && mv "$f.new" "$f"
  echo %42 > "$NOTES_FIXTURE/tmux.new_pane"
  # The registry breaks once the first pane is back (its tag is the last call of its reopen).
  tmux_script 'case " $* " in *" @fleet_restored "*) mkdir -p "$HOME/.claude-x"; ln -s sessions "$HOME/.claude-x/sessions" ;; esac; STUB_FALLTHROUGH=1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_failure
  assert_called '--resume conv-1'
  assert_not_called '--resume conv-2'
  refute_output --partial 'already running'
  assert_output --partial 'hub: reopened 1, failed 0, stopped early'
  [ -f "$f" ] || fail "the record was consumed with conv-2 not reopened"
  [ -e "$FLEET_DISPATCH_DIR/panes/.restore-owed" ] || fail "the pane it did not reach lost its retry"
}

@test "restore reopens each conversation in its last mode and skips what must not come back" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane planned "$G" conv-plan
  lost_pane working "$G" conv-work
  lost_pane armed "$G" conv-armed
  lost_pane closed "$G" conv-closed
  lost_pane alive "$G" conv-alive
  lost_pane moved "$SANDBOX/no-such-dir" conv-moved
  lost_pane shell "$G" ''
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "wt: not a worktree path" >&2; exit 1'
  transcript conv-plan '{"permissionMode":"bypassPermissions"}
{"type":"permission-mode","permissionMode":"plan"}'
  transcript conv-work '{"permissionMode":"bypassPermissions"}'
  : > "$HOME/.agent/spin-down/conv-armed.request"
  : > "$HOME/.agent/spin-down/conv-closed.fired"
  lost_pane otheracct "$G" conv-other
  mkdir -p "$HOME/.claude-work/sessions"
  printf '{"pid":%s,"sessionId":"conv-other"}' "$$" > "$HOME/.claude-work/sessions/$$.json"
  printf '{"pid":%s,"sessionId":"conv-alive"}' "$$" > "$HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called 'tmx ensure hub'
  assert_called "-n planned -c $G ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode plan --allow-dangerously-skip-permissions --resume conv-plan"
  assert_called "-n working -c $G ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode bypassPermissions --resume conv-work"
  for skipped in conv-armed conv-closed conv-alive conv-other conv-moved; do assert_not_called "--resume $skipped"; done
  assert_output --partial 'hub:dotfiles:armed: wound down on purpose, skipped'
  assert_output --partial 'hub:dotfiles:closed: wound down on purpose, skipped'
  assert_output --partial 'hub:dotfiles:alive: already running, skipped'
  assert_output --partial 'hub:dotfiles:otheracct: already running, skipped'
  assert_output --partial 'hub:dotfiles:moved: '"$SANDBOX/no-such-dir"' is gone and wt could not put it back (wt: not a worktree path), skipped (claude --resume conv-moved)'
  assert_output --partial 'hub:dotfiles:shell: no conversation, not reopened'
  assert_output --partial 'hub: reopened 2, failed 0'
  [ -f "$FLEET_DISPATCH_DIR/panes/hub.restored.json" ] && [ ! -f "$FLEET_DISPATCH_DIR/panes/hub.lost.json" ] ||
    fail "a finished restore left its record"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_output --partial 'no lost server on record'
}

@test "restore puts a reaped worktree back with wt revive, on the branch its conversation last ran on, before the resume (ar-2902)" {
  restore_setup
  W="$SANDBOX/reaped-wt"
  lost_pane back "$W" conv-back
  transcript conv-back '{"gitBranch":"main","type":"user"}
{"type":"user","message":{"content":"quotes \"gitBranch\":\"decoy\""},"gitBranch":"agent-1-branch"}'
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; mkdir -p "$2"; echo "revived x on agent-1-branch"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_success
  assert_output --partial "would reopen conv-back in $W (gone: wt revive is tried first)"
  assert_not_called "wt revive"
  [ ! -d "$W" ] || fail "a dry run put the tree back"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called "wt revive $W --branch agent-1-branch"
  assert_called "-n back -c $W "
  assert_called "--resume conv-back"
  assert_output --partial 'hub:dotfiles:back: revived x on agent-1-branch'
  assert_output --partial 'hub: reopened 1, failed 0'
}

@test "restore sends a linked worktree that is still there through wt revive, and skips one wt new re-cut for another branch (ar-7353)" {
  restore_setup
  M="$SANDBOX/main-repo"
  git init -q "$M" && git -C "$M" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  git -C "$M" worktree add -q "$SANDBOX/slot-9" -b agent-9-new
  git -C "$M" worktree add -q "$SANDBOX/slot-8" -b agent-8-kept
  lost_pane taken "$SANDBOX/slot-9" conv-taken
  lost_pane kept "$SANDBOX/slot-8" conv-kept
  transcript conv-taken '{"type":"user","gitBranch":"agent-9-old"}'
  transcript conv-kept '{"type":"user","gitBranch":"agent-8-kept"}'
  lost_pane trunk "$M" conv-trunk
  transcript conv-trunk '{"type":"user","gitBranch":"master"}'
  # wt revive as it answers a tree still there: kept on its conversation's branch, refused on any other.
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; [ "$(git -C "$2" branch --show-current)" = "$4" ] && echo "kept ${2##*/}" && exit 0; echo "wt: ${2##*/} is taken: another tree is there now" >&2; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_output --partial "would reopen conv-taken in $SANDBOX/slot-9 (a linked worktree: wt revive checks its branch first)"
  assert_not_called "wt revive"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  # The main checkout is no slot wt cuts: it resumes with no wt call.
  assert_not_called "wt revive $M "
  assert_called "--resume conv-trunk"
  assert_called "wt revive $SANDBOX/slot-9 --branch agent-9-old"
  assert_called "wt revive $SANDBOX/slot-8 --branch agent-8-kept"
  assert_not_called "--resume conv-taken"
  assert_called "--resume conv-kept"
  assert_output --partial "hub:dotfiles:taken: $SANDBOX/slot-9 is on another branch than its conversation now (wt: slot-9 is taken: another tree is there now), skipped (claude --resume conv-taken)"
  assert_output --partial 'hub:dotfiles:kept: kept slot-8'
  assert_output --partial 'hub: reopened 2, failed 0'
}

@test "restore reopens a conversation that several queue items list, with the running one updated last (ar-2676)" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane working "$G" conv-two
  CLAUDE_CODE_SESSION_ID=conv-two agent-queue add --project game --running --slug hub-old "hub old" >/dev/null
  agent-queue add --project game --running --slug hub-new "hub new" >/dev/null
  agent-queue claim hub-new --sid conv-two >/dev/null
  touch -d '2 hours ago' "$(qitem running hub-old)"
  # A review item written last (a PR poller) still loses to a running one.
  agent-queue add --project game --running --slug hub-pr "hub pr" >/dev/null
  agent-queue claim hub-pr --sid conv-two >/dev/null
  agent-queue move hub-pr review >/dev/null
  touch "$(qitem review hub-pr)"
  # The ambiguity mine reports to every other caller stays.
  run agent-queue mine --sid conv-two
  assert_failure 2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_success
  assert_output --partial "hub:dotfiles:working: would reopen conv-two in $G (bypassPermissions) for queue item hub-new, prompted to carry on"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_output --partial 'hub:dotfiles:working: reopened in bypassPermissions for queue item hub-new'
  assert_called 'AGENT_QUEUE_ITEM=hub-new'
  # A hand resume with no --item takes the same one instead of refusing.
  touch -d '3 hours ago' "$(qitem running hub-new)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server hub --session dotfiles --window hand --cwd "$G" --resume conv-two
  assert_success
  assert_called 'AGENT_QUEUE_ITEM=hub-old'
}

@test "restore reopens a conversation with the queue item that lists it, and a joined window takes no session" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane working "$G" conv-item
  CLAUDE_CODE_SESSION_ID=conv-item agent-queue add --project game --running --slug hub-work "hub work" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_output --partial 'hub:dotfiles:working: reopened in bypassPermissions for queue item hub-work, prompted to carry on'
  # A running item's conversation gets the restore prompt as its first message, naming the item.
  assert_called "-n working -c $G AGENT_QUEUE_ITEM=hub-work AGENT_QUEUE_SID=conv-item ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --disallowedTools Workflow,ScheduleWakeup,Artifact --permission-mode bypassPermissions --resume conv-item fleet-dispatch\\ restore\\ reopened\\ this\\ session"
  assert_called 'Carry\ on\ with\ queue\ item\ hub-work\ from'
  f=$(qitem running hub-work)
  assert_equal "$(qfield "$f" origin)" resume
  assert_equal "$(qfield "$f" session)" ''
}

@test "restore tags each pane it reopens @fleet_restored with its record's time, joined window or new session, so its close timer runs on (ar-4141)" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane mine "$G" conv-human
  f="$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  jq '.at = "2026-11-20T14:36:00-08:00"' "$f" > "$f.new" && mv "$f.new" "$f"
  at=$(date -d 2026-11-20T14:36:00-08:00 +%s)
  echo %42 > "$NOTES_FIXTURE/tmux.new_pane"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called "tmux -L hub set-option -pq -t %42 @fleet_restored $at"
  # A session the server no longer has comes back as a new session, whose pane new-session -P names.
  : > "$NOTES_FIXTURE/tmux.sessions.hub"
  : > "$NOTES_FIXTURE/calls.log"
  tmux_script 'case " $* " in *" new-session "*) echo %43 ;; esac; STUB_FALLTHROUGH=1'
  lost_pane mine "$G" conv-human
  jq '.at = "2026-11-20T14:36:00-08:00"' "$f" > "$f.new" && mv "$f.new" "$f"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called 'new-session -d -P -F #{pane_id} -s dotfiles'
  assert_called "tmux -L hub set-option -pq -t %43 @fleet_restored $at"
  # A hand resume tags nothing: the human just opened it, so its age floor stands (negative control).
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server hub --session other --cwd "$G" --resume conv-human
  assert_success
  assert_not_called '@fleet_restored'
}

@test "restore prompts no conversation whose item is in review, nor one with no item" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane parked "$G" conv-wait
  lost_pane mine "$G" conv-human
  CLAUDE_CODE_SESSION_ID=conv-wait agent-queue add --project game --running --slug hub-wait "hub wait" >/dev/null
  agent-queue move hub-wait review >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_success
  assert_output --partial "hub:dotfiles:parked: would reopen conv-wait in $G (bypassPermissions) for queue item hub-wait"
  refute_output --partial 'prompted'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called '--resume conv-wait'
  assert_called '--resume conv-human'
  assert_not_called 'restore\ reopened'
}

@test "restore prompts a conversation only for the item whose newest Claude it is, and keeps a restarted item's mode" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane moved "$G" conv-old
  lost_pane owed "$G" conv-owed
  CLAUDE_CODE_SESSION_ID=conv-old agent-queue add --project game --running --slug hub-moved "hub moved" >/dev/null
  CLAUDE_CODE_SESSION_ID=conv-owed agent-queue add --project game --running --slug hub-owed "hub owed" >/dev/null
  # Dispatch restarted hub-moved after the death: its newest Claude is conv-new, not the record's conv-old.
  f=$(qitem running hub-moved)
  sed -i -e 's/^sessions: .*/sessions: conv-old conv-new/' -e 's/^mode: .*/mode: plan/' "$f"
  grep -q '^sessions: conv-old conv-new$' "$f" || fail "fixture did not set sessions"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_success
  assert_output --partial "hub:dotfiles:moved: would reopen conv-old in $G (plan)"
  refute_output --partial 'for queue item hub-moved'
  # Control: the record's Claude is hub-owed's newest, so it is reopened for its item and prompted.
  assert_output --partial "hub:dotfiles:owed: would reopen conv-owed in $G (bypassPermissions) for queue item hub-owed, prompted to carry on"
}

@test "restore keeps the record when a reopen fails, so a rerun finishes it" {
  restore_setup
  lost_pane one "$SANDBOX/repos/game" conv-1
  tmux_script 'case "$*" in *new-window*) exit 1 ;; *has-session*) exit 0 ;; esac'
  stub agent-notify 'echo "agent-notify $*" >> "$NOTES_FIXTURE/calls.log"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_failure
  assert_output --partial 'hub: reopened 0, failed 1'
  [ -f "$FLEET_DISPATCH_DIR/panes/hub.lost.json" ] || fail "lost the record"
  # A hand restore prints its failure to the one who ran it, and pages nothing.
  assert_not_called 'reopen failed'
  # In fleet-restore.service nobody reads the walk, so the failure pages (ar-3601).
  FLEET_RESTORE_PAGE=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_failure
  assert_called 'agent-notify -p normal -t restore: a reopen failed on'
  assert_called '1 conversation(s) are still on lost pane records'
  assert_called '-d restore-failed:'
}

@test "a walk keeps the owed marker for a lost record it never read, and clears it once every record was walked (ar-3601)" {
  paced_restore 0
  # The walk read hub's record; a lab record that appeared while it ran was not in it.
  echo '{"server":"lab","panes":[{"session":"s","window":"w","cwd":"/x","claude":"c"}]}' > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  echo '{"server":"hub","panes":[]}' > "$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  RESTORE_OWED=() RESTORE_WALKED=("$FLEET_DISPATCH_DIR/panes/hub.lost.json")
  run restore_pace   # run: no hold makes agent-hold show exit 1, which bats -e would take for a failure
  assert_success
  [ -e "$FLEET_DISPATCH_DIR/panes/.restore-owed" ] || fail "a record the walk never read lost its retry"
  RESTORE_WALKED+=("$FLEET_DISPATCH_DIR/panes/lab.lost.json")
  run restore_pace
  assert_success
  [ ! -e "$FLEET_DISPATCH_DIR/panes/.restore-owed" ] || fail "the marker outlived a walk of every record"
}

@test "restore --dry-run says what it would do and touches nothing" {
  restore_setup
  lost_pane one "$SANDBOX/repos/game" conv-1
  transcript conv-1 '{"permissionMode":"plan"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_success
  assert_output --partial "would reopen conv-1 in $SANDBOX/repos/game (plan)"
  assert_not_called 'tmx ensure'
  assert_not_called '--resume'
  [ -f "$FLEET_DISPATCH_DIR/panes/hub.lost.json" ] || fail "a dry run consumed the record"
}

# 2026-11-19: a walk inside session-snapshot-up.service reopened 12 of 23 before its 600s start timeout
# killed up with dispatch held and agentctl paused (ar-3601). --defer walks nothing in its caller.
@test "restore --defer hands the walk to fleet-restore.service, owes it, and reopens nothing itself" {
  restore_setup
  local i
  for ((i = 1; i <= 23; i++)); do lost_pane "w$i" "$SANDBOX/repos/game" "conv-$i"; done
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --defer
  assert_success
  assert_output --partial 'restore: handed 23 conversation(s) on 1 lost record(s) to fleet-restore.service'
  assert_called 'systemctl --user start --no-block fleet-restore.service'
  assert_not_called '--resume'
  assert_not_called 'tmx ensure'
  assert_equal "$(cat "$FLEET_DISPATCH_DIR/panes/.restore-owed")" 23
  [ -f "$FLEET_DISPATCH_DIR/panes/hub.lost.json" ] || fail "a handed-over walk consumed the record"
  # A marker that cannot be written is said and fails the verb, and the walk still starts.
  rm "$FLEET_DISPATCH_DIR/panes/.restore-owed"; mkdir "$FLEET_DISPATCH_DIR/panes/.restore-owed"; : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --defer
  assert_failure 1
  assert_output --partial 'the owed marker cannot be written'
  assert_called 'systemctl --user start --no-block fleet-restore.service'
  rmdir "$FLEET_DISPATCH_DIR/panes/.restore-owed"
  # A unit that will not start is said, and owed still, so a hand restore finishes it.
  stub systemctl 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --defer
  assert_failure 1
  assert_output --partial 'could not start fleet-restore.service; 23 conversation(s) still wait'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --defer --server hub
  assert_failure 2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --defer --dry-run
  assert_failure 2
}

@test "restore --defer with no lost record starts no walk" {
  restore_setup
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --defer
  assert_success
  assert_output --partial 'restore: no lost server on record'
  assert_not_called 'fleet-restore'
  [ ! -e "$FLEET_DISPATCH_DIR/panes/.restore-owed" ] || fail "nothing lost, yet a walk is owed"
}

@test "record on the lease holder runs on every other worker with --here, says nothing of one that does not answer, and fails on one that fails" {
  record_setup
  world '10 1000' "$PANE1"
  sandbox_fleet --self hp 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_output 'hp: did its own'
  assert_called '192.0.2.40 PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env '\''fleet-dispatch'\'' '\''record'\'' '\''--here'\'''
  assert_called 'idle-worker PATH='
  assert_not_called ' state PATH='
  [ -f "$RECORD" ] || fail "this machine's own record was not kept"
  # --here, the call a worker gets, asks no one.
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record --here
  assert_success
  assert_not_called 'ssh'
  # A machine that does not hold the fleet lease keeps its own record and asks no one: the holder fans out.
  : > "$NOTES_FIXTURE/calls.log"
  FLEET_LEASE_STUB_RC=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_not_called 'ssh'
  sandbox_fleet --self hp 4
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_failure
  assert_output --partial 'record: hp exited 4'
}

@test "record on the lease holder takes each worker's queue-item events into this record from that worker's cursor, and a worker that does not answer keeps its cursor (ar-4993)" {
  record_setup
  world '10 1000' "$PANE1"
  sandbox_fleet --self hp 0
  # hp reads its record for the awk call and does its own pane record for the rest; idle-worker is not reached.
  stub ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"; [[ "$*" == *192.0.2.40* ]] || exit 255
case "${@: -1}" in *awk*) eval "${@: -1}" ;; *) echo "did its own" ;; esac'
  export WORKER_RECORD_DIR="$SANDBOX/cursors"
  # What `notes ingest import` is told: the stub keeps its stdin and answers with the newest instant it saw.
  stub notes 'cat > "$NOTES_FIXTURE/imported.log"; echo 2026-11-23T12:05:00.000000000-08:00'
  mkdir -p "$HOME/.local/state/notes"
  printf '%s\n' '{"ts":"2026-11-23T12:00:00.000000000-08:00","item":"a"}' \
    '{"ts":"2026-11-23T12:05:00.000000000-08:00","item":"b"}' > "$HOME/.local/state/notes/ingest.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_equal "$(jq -r .item "$NOTES_FIXTURE/imported.log" | paste -sd,)" "a,b"
  assert_equal "$(cat "$WORKER_RECORD_DIR/hp")" "2026-11-23T12:05:00.000000000-08:00"
  [ ! -e "$WORKER_RECORD_DIR/idle-worker" ] || fail "a worker that did not answer got a cursor"
  # The next read starts at the cursor: the line before it is not asked for again.
  printf '%s\n' '{"ts":"2026-11-23T12:07:00.000000000-08:00","item":"c"}' >> "$HOME/.local/state/notes/ingest.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_equal "$(jq -r .item "$NOTES_FIXTURE/imported.log" | paste -sd,)" "b,c"
  # --here, the call a worker gets, reads nothing; neither does a machine without the lease.
  : > "$NOTES_FIXTURE/imported.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record --here
  FLEET_LEASE_STUB_RC=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  [ ! -s "$NOTES_FIXTURE/imported.log" ] || fail "read a worker's record without the lease"
}

@test "record on the lease holder ends every call to a worker that never returns at a local deadline, skips it after, and keeps its cursor (ar-8759)" {
  record_setup
  world '10 1000' "$PANE1"
  sandbox_fleet --self hp 0
  # hp's sshd answers and its commands hang, as hp-victus did: the read and its own record call both.
  stub ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"; [[ "$*" == *192.0.2.40* ]] || exit 255; exec sleep 30'
  stub notes 'cat >/dev/null; echo "notes $*" >> "$NOTES_FIXTURE/calls.log"; echo 2026-11-23T12:05:00.000000000-08:00'
  export WORKER_RECORD_DIR="$SANDBOX/cursors" WORKER_CALL_SECS=2 FLEET_SSH_WEDGED_DIR="$SANDBOX/wedged"
  unset FLEET_SSH_DEADLINE
  mkdir -p "$WORKER_RECORD_DIR"
  echo 2026-11-23T12:00:00.000000000-08:00 > "$WORKER_RECORD_DIR/hp"
  SECONDS=0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  [ "$SECONDS" -lt 15 ] || fail "the record took ${SECONDS}s past a worker that never returned"
  assert_success
  assert_equal "$(cat "$WORKER_RECORD_DIR/hp")" "2026-11-23T12:00:00.000000000-08:00"
  # One call reached the worker; the wedge mark skipped the record call after it.
  assert_equal "$(grep -c '^ssh .*192.0.2.40' "$NOTES_FIXTURE/calls.log")" 1
  compgen -G "$FLEET_SSH_WEDGED_DIR/*" >/dev/null || fail "a call past its deadline left no wedge mark"
}

# ar-6548: a worker's close wakes only its own dispatch dir, where no kick runs; 18 of the 91 closes no kick read
# within 60 s on 2026-11-28 were razer-laptop's. The holder's minute record carries them to a wake here.
@test "record on the lease holder wakes a kick for a worker's close or add, once each, and never for a start (ar-6548)" {
  record_setup
  world '10 1000' "$PANE1"
  sandbox_fleet --self hp 0
  stub ssh '[[ "$*" == *192.0.2.40* ]] || exit 255
case "${@: -1}" in *awk*) eval "${@: -1}" ;; *) echo "did its own" ;; esac'
  export WORKER_RECORD_DIR="$SANDBOX/cursors"
  stub notes 'cat > /dev/null'   # no cursor: every read sees every line again, as the two-hour repeat does
  mkdir -p "$HOME/.local/state/notes"
  local f="$HOME/.local/state/notes/ingest.jsonl" wake="$FLEET_DISPATCH_DIR/.wake"
  # Negative control: a start on the worker frees no slot and adds nothing, so it wakes nothing.
  echo '{"ts":"2026-11-28T10:00:00.000000000-08:00","action":"item-moved","to":"running","stage":"queue","item":"a"}' > "$f"
  rm -f "$wake"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  [ ! -e "$wake" ] || fail "a worker's start woke a kick: $(cat "$wake")"
  echo '{"ts":"2026-11-28T10:01:00.000000000-08:00","action":"item-moved","to":"done","stage":"queue","item":"a"}' >> "$f"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  run cat "$wake"
  assert_output --regexp '^[0-9]+ record: hp closed or queued an item \(2026-11-28T10:01:00\.000000000-08:00\)$'
  # The next read sees the close again and wakes nothing for it.
  rm -f "$wake"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  [ ! -e "$wake" ] || fail "a repeated line woke a kick again: $(cat "$wake")"
  echo '{"ts":"2026-11-28T10:02:00.000000000-08:00","action":"item-added","to":"queued","stage":"queue","item":"b"}' >> "$f"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  grep -qF '(2026-11-28T10:02:00.000000000-08:00)' "$wake" || fail "a worker's add woke no kick"
}

# ar-8320: a worker's close wakes the holder's kick itself (dispatch_wake_holder) and marks it there, so the minute
# record that reads the same close wakes nothing more; a close the worker could not bring still wakes.
@test "record wakes no kick for a worker's close the worker already woke the holder for, and still does for a later one (ar-8320)" {
  record_setup
  world '10 1000' "$PANE1"
  sandbox_fleet --self hp 0
  stub ssh '[[ "$*" == *192.0.2.40* ]] || exit 255
case "${@: -1}" in *awk*) eval "${@: -1}" ;; *) echo "did its own" ;; esac'
  export WORKER_RECORD_DIR="$SANDBOX/cursors"
  stub notes 'cat > /dev/null'
  mkdir -p "$HOME/.local/state/notes"
  local f="$HOME/.local/state/notes/ingest.jsonl" wake="$FLEET_DISPATCH_DIR/.wake"
  echo '{"ts":"2026-11-28T10:01:00.000000000-08:00","action":"item-moved","to":"done","stage":"queue","item":"a"}' > "$f"
  # The worker's own call, as fleet-host-run runs it on the holder, a moment after the close's line.
  run bash -c '. "$1" && dispatch_wake_worker hp "$(date -d 2026-11-28T10:01:00.5-08:00 +%s%N)" "hp: item-moved a"' _ "$REPO_ROOT/.local/lib/dispatch-wake.sh"
  assert_success
  run cat "$wake"
  assert_output --regexp '^[0-9]+ hp: item-moved a$'
  rm -f "$wake"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  [ ! -e "$wake" ] || fail "record woke again for a close the worker woke for: $(cat "$wake")"
  # A close whose call never came (a worker the holder's ssh refuses) is the record's to wake for.
  echo '{"ts":"2026-11-28T10:03:00.000000000-08:00","action":"item-moved","to":"done","stage":"queue","item":"b"}' >> "$f"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  grep -qF 'record: hp closed or queued an item (2026-11-28T10:03:00.000000000-08:00)' "$wake" || fail "a close no call brought woke no kick"
  # A worker name that is not a file name marks nothing.
  run bash -c '. "$1" && dispatch_wake_worker ../x 99999999999999999 why' _ "$REPO_ROOT/.local/lib/dispatch-wake.sh"
  [ ! -e "$SANDBOX/x.woke" ] || fail "a worker name wrote outside the cursor dir"
}

# ar-8165: agent-land pulls only the machine that merged, so with razer-laptop holding the lease its own
# landings never reached the workstation. The holder's record reads its own landings too and pulls each peer.
@test "record on a lease holder that merged a dotfiles PR itself pulls that checkout on each peer in the same pass (ar-8165)" {
  record_setup
  world '10 1000' "$PANE1"
  sandbox_fleet --self hp 0
  stub ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"; [[ "$*" == *192.0.2.40* ]] || exit 255
case "${@: -1}" in *awk*) eval "${@: -1}" ;; *dotfiles-autopull*) echo "pulled on hp: ${@: -1}" >> "$NOTES_FIXTURE/calls.log" ;; *) echo "did its own" ;; esac'
  stub notes 'cat > /dev/null'
  stub autopull 'echo "autopull here $*" >> "$NOTES_FIXTURE/calls.log"'
  export WORKER_RECORD_DIR="$SANDBOX/cursors" DOTFILES_AUTOPULL="$SANDBOX/bin/autopull" DOTFILES="$SANDBOX/dot"
  git init -q "$DOTFILES" && git -C "$DOTFILES" remote add origin git@github.com:Me/.dotfiles.git
  mkdir -p "$HOME/.local/state/notes"
  local f="$HOME/.local/state/notes/ingest.jsonl"
  echo '{"ts":"2026-12-07T14:00:00.000000000-08:00","action":"item-moved","to":"running","stage":"queue","item":"a"}' > "$f"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_not_called 'pulled on hp'
  # This machine's own agent-land closes the item: its line is in this record, read by no worker read.
  echo '{"ts":"2026-12-07T14:01:00.000000000-08:00","action":"done","pr":"Me/.dotfiles#8165","stage":"backlog"}' >> "$f"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_called "pulled on hp: 'sh' '-c' 'command -v dotfiles-autopull >/dev/null || exit 127"
  assert_called "nohup dotfiles-autopull --now \"\$HOME/\$1\" --bg </dev/null >/dev/null 2>&1 &' 'pull' '.dotfiles'"
  assert_called "autopull here --now $DOTFILES --bg"
  # One pass pulls it once: the next record reads nothing new.
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_not_called 'pulled on hp'
  assert_not_called 'autopull here'
}

@test "restore reopens each worker's own sessions there with its flags, and a worker that does not answer is said, not failed" {
  restore_setup
  sandbox_fleet --self hp 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --server hub --dry-run
  assert_success
  assert_called '192.0.2.40 PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env '\''fleet-dispatch'\'' '\''restore'\'' '\''--here'\'' '\''--server'\'' '\''hub'\'' '\''--dry-run'\'''
  assert_not_called ' state PATH='
  assert_line 'hp: did its own'
  assert_output --partial 'restore: idle-worker did not answer; its own record stays there'
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --here
  assert_success
  assert_not_called 'ssh'
  sandbox_fleet --self hp 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_failure
  assert_output --partial 'restore: hp exited 1'
}

@test "a server that dies again keeps the lost record a restore only part finished, and adds the new conversations once" {
  record_setup
  PANE3=$'%3\tdotfiles\tfresh\t/fresh/dir'
  echo '{"pane":"hub/%3","session_id":"conv-3","cwd":"/fresh"}' >> "$NOTES_FIXTURE/panel.json"
  world '10 1000' "$PANE1" "$PANE2"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  sed -i 's|/work/tree|/moved/tree|' "$NOTES_FIXTURE/panel.json"
  world '11 2000' "$PANE1" "$PANE3" "$PANE2"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_equal "$(jq -c '[.panes[].claude]' "$LOST")" '["conv-1",""]'
  world ''
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_equal "$(jq -c '[.panes[].claude]' "$LOST")" '["","conv-1","conv-3"]'
  assert_equal "$(jq -r '.panes[] | select(.claude == "conv-1") | .cwd' "$LOST")" /moved/tree
  [ ! -f "$RECORD" ] || fail "the dead record stayed"
}

@test "restore wakes a batch of 3, holds the rest under the restore hold, and the next walk on room wakes them (2026-11-17)" {
  paced_restore 5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_equal "$(grep -c 'restore\\ reopened' "$NOTES_FIXTURE/calls.log")" 3
  assert_output --partial 'hub:dotfiles:w4: waits for the wake budget (queue item item-4)'
  assert_output --partial 'hub: 2 wait for a wake batch'
  assert_output --partial 'restore: 2 wait for the wake budget'
  assert_not_called 'holds the restore lock'
  run agent-hold show restore
  assert_output --partial 'kind: load'
  assert_output --partial 'roster: conv-4,conv-5'
  assert_equal "$(cat "$FLEET_DISPATCH_DIR/panes/.restore-owed")" 2
  [ -f "$LOST" ] || fail "a restore with wakes owed consumed its record"
  # The budget is spent: a walk inside the settle window wakes nothing more.
  printf '{"pid":%s,"sessionId":"conv-%s"}' "$$" 1 > "$HOME/.claude/sessions/1.json"
  printf '{"pid":%s,"sessionId":"conv-%s"}' "$$" 2 > "$HOME/.claude/sessions/2.json"
  printf '{"pid":%s,"sessionId":"conv-%s"}' "$$" 3 > "$HOME/.claude/sessions/3.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_output --partial 'restore: 2 wait for the wake budget'
  assert_equal "$(grep -c 'restore\\ reopened' "$NOTES_FIXTURE/calls.log")" 3
  # One wake ages out: the next walk wakes one, and the hold's roster follows what still waits.
  sed -i '1s/^[0-9]*/1/' "$XDG_STATE_HOME/wake-pace/wakes"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_output --partial 'restore: 1 wait for the wake budget'
  run agent-hold show restore
  assert_output --partial 'roster: conv-5'
  printf '{"pid":%s,"sessionId":"conv-%s"}' "$$" 4 > "$HOME/.claude/sessions/4.json"
  # The settle window passes: the next walk wakes the last one, lifts its hold and consumes the record.
  sed -i 's/^[0-9]*/1/' "$XDG_STATE_HOME/wake-pace/wakes"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_output --partial 'released the restore hold'
  assert_called '--resume conv-5'
  assert_equal "$(grep -c 'restore\\ reopened' "$NOTES_FIXTURE/calls.log")" 5
  run agent-hold show restore
  assert_failure
  [ ! -e "$FLEET_DISPATCH_DIR/panes/.restore-owed" ] || fail "the owed marker outlived the restore"
  [ -f "$FLEET_DISPATCH_DIR/panes/hub.restored.json" ] && [ ! -f "$LOST" ] || fail "a finished restore left its record"
}

@test "restore leaves a restore hold it did not set where it is" {
  paced_restore 1
  agent-hold set restore --by someone "their own pause" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  run agent-hold show restore
  assert_output --partial 'by: someone'
}

# minute_tick -> this machine's minute record, which is what wakes a paced restore's next batch
minute_tick() {
  stub agent-panel 'exit 0'
  TMUX_SERVERS_DIR="$SANDBOX/no-servers" run "$REPO_ROOT/.local/bin/fleet-dispatch" record --here
}

@test "the minute record starts the next batch only while wakes are owed and the budget has room" {
  paced_restore 0
  stub fleet-assess '[ -e "$NOTES_FIXTURE/hot" ] && exit 1; exit 0'
  minute_tick
  assert_not_called 'fleet-restore'
  echo 2 > "$FLEET_DISPATCH_DIR/panes/.restore-owed"
  touch "$NOTES_FIXTURE/hot"
  minute_tick
  assert_not_called 'fleet-restore'
  rm "$NOTES_FIXTURE/hot"
  minute_tick
  assert_called 'systemctl --user start --no-block fleet-restore.service'
}

@test "the minute record says an unreadable wake budget each tick and starts no batch on it" {
  paced_restore 0
  echo 2 > "$FLEET_DISPATCH_DIR/panes/.restore-owed"
  stub agent-core 'echo "agent-core: wake: pace.WAKE_SETTLE_MIN is not set" >&2; exit 2'
  minute_tick
  assert_success
  assert_output --partial 'restore: the wake budget is unreadable (agent-core wake room exit 2), so 2 still wait'
  refute_output --partial 'integer expression'
  assert_not_called 'fleet-restore'
}
