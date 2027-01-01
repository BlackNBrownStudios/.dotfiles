#!/usr/bin/env bats
# fleet-dispatch, record and restore of the panes of a lost server, and the batches a restore wakes.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.

load 'common'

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

@test "restore reopens a conversation with the queue item that lists it, and tags its pane, joined window or new session, with its record's time (ar-4141)" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane working "$G" conv-item
  CLAUDE_CODE_SESSION_ID=conv-item agent-queue add --project game --running --slug hub-work "hub work" >/dev/null
  local f="$FLEET_DISPATCH_DIR/panes/hub.lost.json" at
  at=$(date -d 2026-11-20T14:36:00-08:00 +%s)
  jq '.at = "2026-11-20T14:36:00-08:00"' "$f" > "$SANDBOX/record"; cp "$SANDBOX/record" "$f"
  echo %42 > "$NOTES_FIXTURE/tmux.new_pane"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_output --partial 'hub:dotfiles:working: reopened in bypassPermissions for queue item hub-work, prompted to carry on'
  # A running item's conversation gets the restore prompt as its first message, naming the item.
  assert_called "-n working -c $G AGENT_QUEUE_ITEM=hub-work AGENT_QUEUE_SID=conv-item ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --disallowedTools Workflow,ScheduleWakeup,Artifact --permission-mode bypassPermissions --resume conv-item --settings $REPO_ROOT/.config/claude/hand-settings.json fleet-dispatch\\ restore\\ reopened\\ this\\ session"
  assert_called 'Carry\ on\ with\ queue\ item\ hub-work\ from'
  assert_called "tmux -L hub set-option -pq -t %42 @fleet_restored $at"
  f=$(qitem running hub-work)
  # The human's own item (no origin) keeps none: origin=resume marks only a fleet item resumed (ar-11643).
  assert_equal "$(qfield "$f" origin)" ''
  assert_equal "$(qfield "$f" session)" ''
  # A session the server no longer has comes back as a new session, whose pane new-session -P names.
  : > "$NOTES_FIXTURE/tmux.sessions.hub"
  tmux_script 'case " $* " in *" new-session "*) echo %43 ;; esac; STUB_FALLTHROUGH=1'
  cp "$SANDBOX/record" "$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called 'new-session -d -P -F #{pane_id} -s dotfiles'
  assert_called "tmux -L hub set-option -pq -t %43 @fleet_restored $at"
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

# ar-8320: a worker's close wakes the holder's kick itself (dispatch_wake_holder) and marks it there, so the minute
# record that reads the same close wakes nothing more; a close the worker could not bring still wakes.
# ar-6548: a worker's close wakes only its own dispatch dir, where no kick runs, so the holder's minute record
# carries it to a wake here; 18 of the 91 closes no kick read within 60 s on 2026-11-28 were razer-laptop's.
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
  # Once: the next minute's record finds nothing newer.
  rm -f "$wake"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  [ ! -e "$wake" ] || fail "record woke twice for one close: $(cat "$wake")"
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

@test "restore wakes a batch of 3, holds the rest under the restore hold, and the next walk on room wakes them (2026-11-17)" {
  restore_setup
  export AGENT_HOLD_DIR="$SANDBOX/holds"
  local i LOST="$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  # agent-hold is the real one, in the sandbox
  stub agent-hold "exec '$REPO_ROOT/.local/bin/agent-hold' \"\$@\""
  # A server restore starts must not hold the restore lock: it would block every later walk.
  stub tmx 'echo "tmx $*" >> "$NOTES_FIXTURE/calls.log"; ! ls -l /proc/$$/fd | grep -q restore.lock || echo "tmx holds the restore lock" >> "$NOTES_FIXTURE/calls.log"'
  # five lost conversations, each listed by a running queue item, so each reopen is a wake
  for i in 1 2 3 4 5; do
    lost_pane "w$i" "$SANDBOX/repos/game" "conv-$i"
    CLAUDE_CODE_SESSION_ID="conv-$i" agent-queue add --project game --running --slug "item-$i" "item $i" >/dev/null
  done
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

