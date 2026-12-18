#!/usr/bin/env bats
# fleet-sessions bucket (src/sessions/bucket.rs, wrapped by lib/facts.sh): session_bucket decides which sessions the shepherd messages, so each
# bucket is pinned from facts, and the close verdict that reads the bucket and its blockers.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.
# shard-seconds: 63 (share of fleet_sessions.bats and fleet_sessions_part2.bats, 313.1 s and 150.7 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "a finished plan waits 20m idle before DONE: all phases, removed worktree, plan-less merge (ar-167)" {
  FLEET_IDLE_MIN=20
  run b idle 0 0 0 19 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output 'WORKING idle 19m'
  run b idle 0 0 0 20 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output 'DONE PR #875 merged, tree clean, all 3 phases done'
  # the removed worktree and the plan-less merged PR are DONE paths too
  run b idle 0 0 0 19 gone 0 0 - - - 1
  assert_output 'WORKING idle 19m'
  run b idle 0 0 0 20 gone 0 0 - - - 1
  assert_output 'DONE its worktree was removed'
  run b idle 0 0 0 19 1 0 0 875 MERGED PASS 1 - -
  assert_output 'WORKING idle 19m'
  run b idle 0 0 0 20 1 0 0 875 MERGED PASS 1 - -
  assert_output 'DONE PR #875 merged, tree clean, no plan file, its PR landed'
  # a background shell does not make a finished plan DONE early either
  run b shell 0 0 0 19 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output 'WORKING shell'
}

@test "waiting and busy win over the session's own work facts" {
  run b waiting 0 2 1 99 1 0 0 875 MERGED PASS 1
  assert_output --partial 'NEEDS waiting'
  run b busy 0 0 0 99 1 0 0 875 MERGED PASS 1
  assert_output 'WORKING busy'
  run b shell 0 0 0 99 1 0 0 875 MERGED PASS 1 - 1/2 x
  assert_output 'WORKING shell'
  run b busy 0 0 0 99 1 4 0 9 OPEN FAIL 1 - 1/3 x no
  assert_output 'WORKING busy'
}

@test "an idle session with a heavy child is still WORKING" {
  run b idle 0 0 1 99 1 3 0 - - - 1
  assert_output 'WORKING heavy child process'
}

@test "idle under FLEET_IDLE_MIN is WORKING, at it the facts decide" {
  run b idle 0 0 0 19 1 0 0 875 MERGED PASS 1
  assert_output 'WORKING idle 19m'
  run b idle 0 0 0 20 1 0 0 875 MERGED PASS 1 - 1/2 'ship it'
  assert_output 'LANDED PR #875 merged, tree clean, next phase: ship it'
}

@test "no PR: dirty or ahead is STALLED, clean is CHAT, a closed PR is STALLED unless one of its own merged" {
  run b idle 0 0 0 30 1 4 0 - - - 1
  assert_output 'STALLED 4 dirty file(s), no PR'
  run b idle 0 0 0 30 1 0 2 - - - 1
  assert_output 'STALLED 2 file(s) not on the default branch, no PR'
  run b idle 0 0 0 30 1 0 0 - - - 1
  assert_output "CHAT clean, nothing on the branch, no plan file, no queue item: the human's conversation"
  run b idle 0 0 0 30 1 0 0 7 CLOSED PASS 1
  assert_output 'STALLED PR #7 closed without merging'
  run work_blockers '' idle 0 0 0 30 1 0 0 7 CLOSED PASS 1
  assert_output 'PR #7 closed without merging; no plan file and nothing merged'
  # closed beside a merged PR of its own: replaced, so the plan decides as for a merge
  run b idle 0 0 0 30 1 0 0 7 CLOSED PASS 1 - - - - - - '#8'
  assert_output 'DONE PR #7 closed, its PRs #8 merged, no plan file, its PR landed'
  run b idle 0 0 0 30 1 0 0 7 CLOSED PASS 1 - 1/2 'Phase 2' - - - '#8'
  assert_output 'LANDED PR #7 closed, its PRs #8 merged, next phase: Phase 2'
  [ -z "$(work_blockers '' idle 0 0 0 30 1 0 0 7 CLOSED PASS 1 - - - - - - '#8')" ]
  run b idle 0 0 0 30 0 0 0 - - - 1
  assert_output 'CHAT not in a git repo'
}

@test "work_blockers names every reason finished is false, and nothing when it is true" {
  wb() { work_blockers "$@"; }
  run wb '' busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - 3/3 - no
  assert_output ''
  run wb 'aB12cd,Xy34zw' busy 0 2 0 0 1 3 0 875 MERGED PASS 0 'Tests' 1/3 'Phase 2' no
  assert_output 'open ask aB12cd; open ask Xy34zw; nightly red after PR #875: Tests; 3 dirty file(s); commits after merged PR #875; next phase: Phase 2'
  run wb '' busy 0 0 0 0 1 0 0 9 OPEN FAIL 1 - - - no
  assert_output 'PR #9 open, CI FAIL; no plan file and nothing merged'
  run wb '' busy 0 0 0 0 0 0 0 - - - 1 - - -
  assert_output 'not in a git repo'
  # finished and an empty blocker list are one fact: every session_finished vector agrees
  local v
  for v in '0 0 875 MERGED PASS 1 - 3/3 -' '0 0 875 MERGED PASS 1 - 2/3 x' '1 0 875 MERGED PASS 1 - 3/3 -' \
           '0 2 - - - 1 - 3/3 -' '0 0 875 MERGED PASS 0 - 3/3 -' '0 0 875 MERGED PASS 1 Tests 3/3 -' \
           '0 0 9 OPEN PASS 1 - 3/3 -' '0 0 875 MERGED PASS 1 - none -' '0 0 - - - 1 - none -' '0 0 875 MERGED PASS 1 - - -'; do
    # shellcheck disable=SC2086
    if session_finished busy 0 0 0 0 1 $v; then [ -z "$(work_blockers '' busy 0 0 0 0 1 $v)" ]
    else [ -n "$(work_blockers '' busy 0 0 0 0 1 $v)" ]; fi
  done
}

@test "repo_slug: one answer per directory a pass, a letter-or-digit key, and no two directories share a file (ar-2304)" {
  git init -q "$SANDBOX/a_b"; git -C "$SANDBOX/a_b" remote add origin 'git@github.com:o/r-1.git'
  git init -q "$SANDBOX/a"; git -C "$SANDBOX/a" remote add origin 'git@github.com:o/other.git'
  CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  run repo_slug "$SANDBOX/a_b"
  assert_output 'git_github_com_o_r_1_git'
  git -C "$SANDBOX/a_b" remote set-url origin 'git@github.com:o/changed.git'
  run repo_slug "$SANDBOX/a_b"
  assert_output 'git_github_com_o_r_1_git'   # cached for the pass
  run repo_slug "$SANDBOX/a"
  assert_output 'git_github_com_o_other_git'
  run repo_slug "$SANDBOX/no-such-dir"
  assert_failure
}

@test "end to end: a heavy child counts only for its own pane, not every window of its tmux session (ar-290)" {
  local since=$(( $(date +%s) - 3600 ))
  row() { printf '{"target":"lab/s1:%s","pane":"lab/%%%s","status":"idle","plan_mode":false,"session_id":"sid-%s","cwd":"%s","idle_since":%s,"context_tokens":5,"plan_file":""}' "$1" "$2" "$1" "$SANDBOX" "$since"; }
  printf '#!/usr/bin/env bash\necho %q\necho %q\n' "$(row 1 7)" "$(row 2 8)" > "$SANDBOX/bin/agent-panel"
  # fleet-assess as it prints: rows under the PID header, PANE last, then a blank line and the
  # blocked table, whose columns differ and must not be read as rows.
  cat > "$SANDBOX/bin/fleet-assess" <<'SH'
#!/usr/bin/env bash
echo 'verdict: OK load 1.0x cores'
echo
echo 'PID        CPU  NI  CLASS    SESSION                      WORKTREE                           COMM       PANE'
echo '4242       300   0  claude   s1                           dotfiles-agent-2                   cargo      lab/%8'
echo
echo 'PID      THR   AGE  COMM         CLASS    SESSION                      WORKTREE                           WCHAN                OPEN'
echo '4343       1   10m  rg           claude   s1                           dotfiles-agent-1                   -                    lab/%7'
SH
  gh_script 'echo "[]"'
  chmod +x "$SANDBOX/bin/agent-panel" "$SANDBOX/bin/fleet-assess"

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r 'select(.target == "lab/s1:2") | .reason' <<<"$output")" = 'heavy child process' ]
  [ "$(jq -r 'select(.target == "lab/s1:1") | .reason' <<<"$output")" != 'heavy child process' ]
}

@test "end to end: a fleet worker's session is a row with its host and a target no local session can match" {
  landed_fixture
  worker_ssh

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  assert_equal "$(jq -r 'select(.host == null) | .target' <<<"$output")" 'lab/s1:1'
  assert_equal "$(jq -r 'select(.host == "razer-laptop") | .target' <<<"$output")" 'razer-laptop@lab/s1:1'
  grep -qF "wp_main' 'fleet-worker-panel'" "$SANDBOX/ssh.log" || fail "the worker's panel was not read"
  # The pass publishes what it read, for agent-ask and agent-web to read instead of asking over ssh.
  snap="$XDG_STATE_HOME/fleet/worker-panel.json"
  assert_equal "$(jq -c '[.ttl, [.rows[].target]]' "$snap")" '[180,["razer-laptop@lab/s1:1"]]'
  assert_equal "$(jq '(now - .at) < 60' "$snap")" true
  # An unreachable worker has no rows; state.json names it silent, not an unreadable source,
  # so the Sessions table says its rows are missing instead of showing fewer as all there is.
  printf '#!/usr/bin/env bash\nexit 255\n' > "$SANDBOX/bin/ssh"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  assert_equal "$(jq -r .target <<<"$output")" 'lab/s1:1'
  # A worker that did not answer has no row in the published snapshot, which is still fresh.
  # It names that worker silent, so a reader asks it live instead of reading no rows as no sessions.
  assert_equal "$(jq -c '[.rows, .silent]' "$snap")" '[[],["razer-laptop"]]'
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_equal "$(jq -c .silent "$SANDBOX/state.json")" '[{"host":"razer-laptop","why":"did not answer"}]'
  # The document carries its own idle line, which fleet-dispatch's waits reads for a plan-mode CHAT session (ar-4662).
  assert_equal "$(jq -r .vocab.idle_min "$SANDBOX/state.json")" 20
  assert_equal "$(jq -r '.unreadable | index("agent-panel@razer-laptop")' "$SANDBOX/state.json")" null
  # A worker whose read had a gap (exit 3) keeps the rows it read (ar-916).
  printf '#!/usr/bin/env bash\n%q "$@"\nexit 3\n' "$SANDBOX/remote-panel" > "$SANDBOX/bin/ssh"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  assert_equal "$(jq -r 'select(.host == "razer-laptop") | .target' <<<"$output")" 'razer-laptop@lab/s1:1'
  # A worker that answers but whose agent-panel fails is silent with that reason, not "did not answer".
  printf '#!/usr/bin/env bash\nexit 127\n' > "$SANDBOX/bin/ssh"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_equal "$(jq -r '.silent[0].why' "$SANDBOX/state.json")" 'ran agent-panel, which exited 127'
}

@test "end to end: the workers' panels are read at once, each read timed, their rows in roster order (ar-8456)" {
  landed_fixture
  worker_ssh
  printf '        hp-victus:\n          ansible_host: 192.0.2.27\n' >> "$FLEET_INVENTORY"
  mkfifo "$SANDBOX/meet"
  # Each worker's read waits for the other's at a fifo: read one after another, the first waits out its 5 s and both read silent.
  cat > "$SANDBOX/bin/ssh" <<SH
#!/usr/bin/env bash
while [ \$# -gt 0 ]; do case "\$1" in -o|-p) shift 2 ;; -*) shift ;; *) break ;; esac; done
case "\$1" in
  *.26) timeout 5 sh -c 'echo hi > "\$0"' "$SANDBOX/meet" || exit 255 ;;
  *) timeout 5 sh -c 'read -r l < "\$0"' "$SANDBOX/meet" || exit 255 ;;
esac
shift
PATH="$SANDBOX/remote-bin:\$PATH" exec bash -c "\$*"
SH
  export FLEET_SESSIONS_PROFILE="$BATS_TEST_TMPDIR/prof.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  assert_equal "$(jq -r 'select(.host != null) | .target' <<<"$output" | paste -sd' ')" 'razer-laptop@lab/s1:1 hp-victus@lab/s1:1'
  run cut -f1 "$FLEET_SESSIONS_PROFILE"
  assert_line remote@razer-laptop
  assert_line remote@hp-victus
  assert_line rows
}

@test "end to end: carrying on is in the reason, never the fact, so a busy/idle flip pages once" {
  landed_fixture
  PANEL_STATUS=busy panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" post --project demo --session s1 'ship it?' >/dev/null

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r .reason <<<"$output")" = '1 pending ask(s), carrying on' ]
  [ "$(jq -r .fact <<<"$output")" = 'NEEDS 1 pending ask(s) @feat/x' ]
  "$REPO_ROOT/.local/bin/fleet-sessions" escalate sid-9 'NEEDS 1 pending ask(s) @feat/x'

  # its turn ends on the question: same fact, already escalated
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '1 pending ask(s)' ]
  [ "$(jq -r .fact <<<"$output")" = 'NEEDS 1 pending ask(s) @feat/x' ]
  [ "$(jq -r .escalated <<<"$output")" = true ]
}

@test "an idle row reads the same bucket whatever its harness (ar-4125)" {
  # agent-panel gives every harness one busy/idle reading (agent-core activity_status), so
  # fleet-sessions buckets the row on status and idle_since alone, never on the harness name.
  landed_fixture
  local h row old=$(( $(date +%s) - 7200 )) want='' got
  for h in claude codex opencode agy; do
    row="{\"target\":\"lab/s1:1\",\"pane\":\"lab/%7\",\"status\":\"idle\",\"plan_mode\":false,\"session_id\":\"s-$h\",\"cwd\":\"$SANDBOX/wt\",\"idle_since\":$old,\"context_tokens\":0,\"plan_file\":\"\",\"transcript\":\"\",\"edited_files\":[],\"account\":\"$h\",\"harness\":\"$h\"}"
    printf '#!/usr/bin/env bash\necho %q\nexit 0\n' "$row" > "$SANDBOX/bin/agent-panel"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    assert_success
    got=$(jq -r .bucket <<<"$output")
    [ -n "$got" ] && [ "$got" != null ]
    [ -n "$want" ] || want=$got
    [ "$got" = "$want" ] || { echo "$h read $got, claude read $want"; return 1; }
  done
  # negative control: the same (agy) row busy reads WORKING, so the bucket follows the status
  row="${row/\"status\":\"idle\"/\"status\":\"busy\"}"
  row="${row/\"idle_since\":$old/\"idle_since\":$(date +%s)}"
  printf '#!/usr/bin/env bash\necho %q\nexit 0\n' "$row" > "$SANDBOX/bin/agent-panel"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  [ "$want" != WORKING ]
}

@test "end to end: a STALLED row the shepherd paged after a failed takeover reads takeover_paged until its fact moves on (ar-8000)" {
  clean_fixture
  queue_item running lab:s1
  S="$REPO_ROOT/.local/bin/fleet-sessions"
  run "$S" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .takeover_paged <<<"$output")" = false ]
  fact="$(jq -r .fact <<<"$output")"
  mkdir -p "$FLEET_SHEPHERD_DIR"
  # negative controls first: another session's page, a page of another fact, and a close line for the branch mark nothing
  printf 'page\tsid-other\t%s\npage\tsid-9\tSTALLED PR #1 CI red @feat/y\nclose\tfeat/x\t1\tsid-9\n' "$fact" > "$FLEET_SHEPHERD_DIR/.takeover"
  run "$S" --json
  [ "$(jq -r .takeover_paged <<<"$output")" = false ]
  # takeover_sample's page line for this session and its current fact marks the row
  printf 'page\tsid-9\t%s\n' "$fact" >> "$FLEET_SHEPHERD_DIR/.takeover"
  run "$S" --json
  [ "$(jq -r .takeover_paged <<<"$output")" = true ]
  [ "$(jq -r .fact <<<"$output")" = "$fact" ]
  # the state document carries the mark, so its live count (WAITS_JQ) leaves the session out
  . "$REPO_ROOT/.local/lib/fleet-live.sh"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$S" --write
  assert_success
  [ "$(jq -r '.sessions[] | select(.session_id == "sid-9") | .takeover_paged' "$SANDBOX/state.json")" = true ]
  [ "$(fleet_live_count "$SANDBOX/state.json")" = 0 ]
  # a later fact (a file the session edited left dirty; outside ~/.worktrees only edited files count) is not the one
  # paged: the mark drops, and the session counts live again
  echo draft > "$SANDBOX/wt/f"
  panel "$SANDBOX/wt" "" "[\"$SANDBOX/wt/f\"]"
  run "$S" --json
  [ "$(jq -r .fact <<<"$output")" != "$fact" ]
  [ "$(jq -r .takeover_paged <<<"$output")" = false ]
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$S" --write
  assert_success
  [ "$(fleet_live_count "$SANDBOX/state.json")" = 1 ]
}

@test "end to end: a row whose session was typed its close reads close_sent and nudged, whatever the ledger fact says (ar-1863)" {
  clean_fixture
  S="$REPO_ROOT/.local/bin/fleet-sessions"
  run "$S" --json
  [ "$(jq -r .bucket <<<"$output")" = CHAT ]
  [ "$(jq -r .nudged <<<"$output")" = false ]
  [ "$(jq -r .close_sent <<<"$output")" = false ]
  # a held LANDED message marks its fact: that is not the close claim
  "$S" mark sid-9 'LANDED PR #875 merged, tree clean @feat/x'
  run "$S" --json
  [ "$(jq -r .close_sent <<<"$output")" = false ]
  "$S" mark --close sid-9
  run "$S" --json
  [ "$(jq -r .close_sent <<<"$output")" = true ]
  [ "$(jq -r .nudged <<<"$output")" = true ]
  # the same session DONE after working again: still close_sent, so close_sample never types a second close
  queue_item queued lab:s1
  run "$S" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .close_sent <<<"$output")" = true ]
  [ "$(jq -r .nudged <<<"$output")" = true ]
  # a session that was never typed one is unaffected
  rm "$FLEET_SHEPHERD_DIR/.closed/sid-9"
  run "$S" --json
  [ "$(jq -r .nudged <<<"$output")" = false ]
  [ "$(jq -r .close_sent <<<"$output")" = false ]
}

@test "end to end: a doc+ask kind whose doc exists and ask is filed is DONE; its ask is handed over, not open" {
  clean_fixture
  export DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json" ASK_ROOT="$HOME/.agent/asks"
  mkdir -p "$ASK_ROOT/apociseum"
  printf 'id: Rq1\nstatus: pending\nsession: s1\nclaude_session: sid-9\n' > "$ASK_ROOT/apociseum/Rq1.md"
  touch "$SANDBOX/doc.md"
  research_item done research
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'clean, nothing on the branch, no plan file, its item research-engine handed off its doc doc.md and ask Rq1' ]
  [ "$(jq -r .finished <<<"$output")" = true ]
  [ "$(jq -r '.blockers | length' <<<"$output")" = 0 ]
  # still running here: the same hand-off
  rm -r "$HOME/.agent/queue/done"; research_item running research
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  # another open question of its own still waits on the human
  printf 'id: Rq2\nstatus: pending\nsession: s1\nclaude_session: sid-9\n' > "$ASK_ROOT/apociseum/Rq2.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '1 pending ask(s)' ]
  rm "$ASK_ROOT/apociseum/Rq2.md"
  # no doc on disk: its ask is an open question (NEEDS), as at HEAD
  rm "$SANDBOX/doc.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  # a kind whose exit is a PR: its ask is an open question too
  touch "$SANDBOX/doc.md"; rm -r "$HOME/.agent/queue/running"; research_item running fix
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
}

@test "a parked session is PARKED whatever its facts, so it is never nudged" {
  run b parked 0 2 1 99 1 4 0 9 OPEN PASS 1 - 1/3 x yes
  assert_output 'PARKED claude exited to save usage; claude-acct unpark resumes it'
}

@test "a headless run's replay (agent-core status done) is DONE whatever its facts, until reap closes it" {
  run b done 0 2 1 99 1 4 0 9 OPEN PASS 1 - 1/3 x yes
  assert_output 'DONE headless run ended; its window shows the transcript until fleet-dispatch reap closes it'
}

@test "end to end: a park ledger with no live claude is a PARKED row with its git facts; a live claude wins" {
  landed_fixture
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/agent-panel"
  mkdir -p "$HOME/.agent/parked"
  printf '%s\n' session=s2 server=lab target=lab/s2:3 pane=%9 direct=0 pid=1 session_id=sid-2 \
    "cwd=$SANDBOX/wt" from= status=shell why=park "parked=$(( $(date +%s) - 1800 ))" 'resume=claude --resume sid-2' \
    > "$HOME/.agent/parked/s2"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = PARKED ]
  [ "$(jq -r .target <<<"$output")" = lab/s2:3 ]
  [ "$(jq -r .session_id <<<"$output")" = sid-2 ]
  [ "$(jq -r .pane <<<"$output")" = %9 ]
  [ "$(jq -r .activity <<<"$output")" = parked ]
  [ "$(jq -r .idle_min <<<"$output")" = 30 ]
  [ "$(jq -r .pr <<<"$output")" = 875 ]
  [ "$(jq -r .nudged <<<"$output")" = false ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_line --index 0 PARKED
  assert_line --index 1 --partial 'claude exited to save usage'

  # a claude live in that tmux session again: the stale ledger does not hide it
  sed -i 's|lab/s2:3|lab/s1:7|' "$HOME/.agent/parked/s2"
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -sr 'map(.bucket) | join(",")' <<<"$output")" = LANDED ]
}

@test "end to end: a session:%pane ledger stays PARKED beside the shared session's other live claudes; the row carries its account" {
  landed_fixture
  PANEL_ACCOUNT=alt panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  mkdir -p "$HOME/.agent/parked"
  printf '%s\n' session=s1 server=lab target=lab/s1:3 pane=%9 direct=0 pid=1 session_id=sid-2 \
    "cwd=$SANDBOX/wt" from= status=idle why=park "parked=$(( $(date +%s) - 1800 ))" 'resume=claude --resume sid-2' \
    > "$HOME/.agent/parked/s1:%9"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -sr 'map("\(.target) \(.bucket) \(.account)") | sort | join(",")' <<<"$output")" = 'lab/s1:1 LANDED alt,lab/s1:3 PARKED null' ]
  # Negative control: a claude live in that pane again makes the ledger stale, whatever window its target recorded
  sed -i 's|pane=%9|pane=%7|' "$HOME/.agent/parked/s1:%9"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -sr 'map(.bucket) | join(",")' <<<"$output")" = LANDED ]
}

@test "end to end: a park whose pane is gone, or sits in a session made after the park, is no PARKED row; an unreadable server decides nothing (ar-2679)" {
  # 2026-11-17: dotfiles-agent-2/4/6/16/17:1 and home-config-agent-10:1 ledgers outlived a lab restart (panes
  # %1156-%1325 gone), so the pace line told the shepherd to unpark a second claude into a live window.
  landed_fixture
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/agent-panel"
  mkdir -p "$HOME/.agent/parked"
  now=$(date +%s)
  printf '%s\n' session=s2 server=lab target=lab/s2:3 pane=%9 direct=1 pid=1 session_id=sid-2 \
    "cwd=$SANDBOX/wt" from= status=idle why=park "parked=$(( now - 1800 ))" 'resume=claude --resume sid-2' \
    > "$HOME/.agent/parked/s2:3"
  # the tmux stub lists the lab server's panes from this fixture, "<pane id> <session_created>" per line, and nothing without it
  rm -f "$NOTES_FIXTURE/tmux.panes"
  panes="$NOTES_FIXTURE/tmux.panes.lab"
  # the server answers nothing: nothing says the pane is gone, so the park stays
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -sr 'map(.bucket) | join(",")' <<<"$output")" = PARKED ]
  # its pane is still there, in a session made before the park; a rename of that session changes nothing
  printf '%s\n' "%1 $now" "%9 $(( now - 7200 ))" > "$panes"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -sr 'map(.bucket) | join(",")' <<<"$output")" = PARKED ]
  # the server restarted: the pane id is gone ...
  printf '%s\n' "%1 $now" "%2 $now" > "$panes"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ -z "$output" ]
  # ... or recycled by a session made after the park
  printf '%s\n' "%9 $(( now - 60 ))" > "$panes"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ -z "$output" ]
}

@test "end to end: a busy session checking its own row reads finished while its bucket is WORKING" {
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [x] Phase 2: rollout (#876)'
  PANEL_STATUS=busy panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -c '{bucket, finished}' <<<"$output")" = '{"bucket":"WORKING","finished":true}' ]

  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '{bucket, finished}' <<<"$output")" = '{"bucket":"WORKING","finished":false}' ]
}

@test "end to end: the default branch is GitHub's, not a stale origin/HEAD; the symref is the offline fallback" {
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  "${g[@]}" commit -q --allow-empty -m init
  "${g[@]}" push -q origin HEAD:main 2>/dev/null
  "${g[@]}" checkout -q -b develop
  for f in a b c; do echo "$f" > "$SANDBOX/wt/$f"; done
  "${g[@]}" add a b c; "${g[@]}" commit -q -m 'develop work'
  "${g[@]}" commit -q --allow-empty -m 'one more'
  "${g[@]}" push -q origin develop 2>/dev/null
  # the clone's main checkout is one behind origin/develop, and origin/HEAD went stale on main
  "${g[@]}" reset -q --hard HEAD~1
  "${g[@]}" remote set-head origin main
  panel "$SANDBOX/wt"
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/fleet-assess"
  gh_script 'case "$1" in repo) echo develop ;; api) echo "[]" ;; esac'
  chmod +x "$SANDBOX/bin/fleet-assess"

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .reason <<<"$output")" = "clean, nothing on the branch, no plan file, no queue item: the human's conversation" ]

  # the name is reused for FLEET_BASE_TTL across passes: gh is not asked again (the budget ran out on these)
  gh_script 'case "$1" in repo) exit 1 ;; api) echo "[]" ;; esac'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = "clean, nothing on the branch, no plan file, no queue item: the human's conversation" ]

  # gh unreachable once the name is stale: the symref decides, stale or not
  FLEET_BASE_TTL=0 run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '3 file(s) not on the default branch, no PR' ]
  # the fallback is not kept: the cache still holds the name GitHub gave
  [ "$(cat "${MAIN_CACHE:-$HOME/.cache/fleet}"/base_*)" = origin/develop ]
}

@test "close --self: a Forgejo PR merged since the store's last poll reads merged, the store asked to read the forge once (ar-2786)" {
  forgejo_stale_fixture
  CLOSE_SELF=sid-1 run prs_for "$SANDBOX/fjwt"
  assert_output "$(printf 'feat/x\t11\tMERGED\tPASS\tabc\t-')"
  [ "$(grep -c '^sync-prs --wait fj.example/o/r$' "$LEDGER_DIR/calls")" -eq 1 ]
  # the session's own PR list shares the one refresh
  CLOSE_SELF=sid-1 pr_states fj.example/o/r >/dev/null
  [ "$(grep -c '^sync-prs ' "$LEDGER_DIR/calls")" -eq 1 ]
  # NEGATIVE CONTROL: a plain pass keeps the poll's answer and never writes the store
  rm -rf "$CACHE"; mkdir -p "$CACHE"; printf 'feat/x\t11\tOPEN\tPENDING\tabc\t-\t\n' > "$LEDGER_DIR/prs_fj.example_o_r.tsv"; : > "$LEDGER_DIR/calls"
  CLOSE_SELF= run prs_for "$SANDBOX/fjwt"
  assert_output "$(printf 'feat/x\t11\tOPEN\tPENDING\tabc\t-')"
  ! grep -q '^sync-prs' "$LEDGER_DIR/calls"
}

@test "close --self: a store that cannot read the forge makes the row blind, not a stale open (ar-2786)" {
  forgejo_stale_fixture
  touch "$LEDGER_DIR/SYNC_FAIL"
  CLOSE_SELF=sid-1 prs_for "$SANDBOX/fjwt" >/dev/null
  [ -f "$CACHE/blind_row" ]
  grep -q '^PR store refresh (fj.example/o/r): fj.example/o/r: forge unreachable' "$CACHE/unreadable"
  # a later read of the same repo in the pass is blind too, and the sync is not asked again
  rm -f "$CACHE/blind_row"; : > "$LEDGER_DIR/calls"
  CLOSE_SELF=sid-1 pr_states fj.example/o/r >/dev/null
  [ -f "$CACHE/blind_row" ]
  [ ! -s "$LEDGER_DIR/calls" ] || ! grep -q '^sync-prs' "$LEDGER_DIR/calls"
  # a repo the store does not list is no fault
  rm -f "$LEDGER_DIR/SYNC_FAIL" "$CACHE/blind_row" "$CACHE"/refreshed_*
  ss_script '[ "$1" = sync-prs ] && exit 3; echo "[]"'
  rm -f "$CACHE"/*_origin
  CLOSE_SELF=sid-1 prs_for "$SANDBOX/fjwt" >/dev/null
  [ ! -f "$CACHE/blind_row" ]
}

@test "--write: a pass older than the document on disk leaves it alone" {
  landed_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json"
  mkdir -p "${doc%/*}"
  echo '{"schema":1,"generated_epoch":9999999999,"sessions":[]}' > "$doc"
  mkdir -p "$PROM_TEXTFILE_DIR"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq -r .generated_epoch "$doc")" = 9999999999 ]
  # nor does it publish its older rows to Prometheus
  [ ! -e "$PROM_TEXTFILE_DIR/fleet_sessions.prom" ]
  # negative control: an older document is replaced
  echo '{"schema":1,"generated_epoch":1,"sessions":[]}' > "$doc"
  FLEET_HOST=box run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  [ "$(jq -r '.sessions | length' "$doc")" = 1 ]
  # The document names the machine that wrote it, the host of every row that names none.
  [ "$(jq -r .host "$doc")" = box ]
}

@test "close --self: a submodule pointer in a worktree the session edited, not its own, is not its dirt (ar-5937)" {
  local g=(git -c user.email=t@t -c user.name=t -c protocol.file.allow=always) d="$HOME/.worktrees/other" sub="$SANDBOX/fsub"
  CACHE="$SANDBOX/cache"; mkdir -p "$CACHE" "$sub" "$HOME/.worktrees"
  git init -q "$sub"; "${g[@]}" -C "$sub" commit -q --allow-empty -m one
  git init -q --bare "$SANDBOX/other.git"; git clone -q "$SANDBOX/other.git" "$d" 2>/dev/null
  "${g[@]}" -C "$d" submodule add -q "$sub" module 2>/dev/null
  echo original > "$d/tracked"; git -C "$d" add tracked; "${g[@]}" -C "$d" commit -qm init
  "${g[@]}" -C "$d" push -q origin HEAD:main 2>/dev/null; git -C "$d" fetch -q origin
  # Another writer stages a pin bump: moved_pin keeps a staged pin, so the tree reads one dirty pointer.
  "${g[@]}" -C "$sub" commit -q --allow-empty -m two
  git -C "$d/module" fetch -q origin; git -C "$d/module" checkout -q --detach origin/HEAD; git -C "$d" add module
  [ "$(git -C "$d" status --porcelain)" = 'M  module' ]
  run dirty_paths "$d" "$d/tracked"; assert_output 'module'          # its own tree: every entry is its own
  run dirty_paths "$d" "$d/tracked" 1; assert_output ''              # foreign: the pointer is another writer's
  # An edit at or inside that submodule makes the pointer the session's.
  run dirty_paths "$d" "$d/module/inside" 1; assert_output 'module'
  run dirty_paths "$d" "$d/module" 1; assert_output 'module'
  # Work inside the submodule a Bash edit may have made stays dirt: a working file, a commit no remote holds.
  echo new > "$d/module/new"
  run dirty_paths "$d" "$d/tracked" 1; assert_output 'module'
  rm "$d/module/new"
  "${g[@]}" -C "$d/module" commit -q --allow-empty -m unpushed
  run dirty_paths "$d" "$d/tracked" 1; assert_output 'module'
  git -C "$d/module" reset -q --hard HEAD~1
  # An unstaged pin moved to an unpushed commit, the other shape moved_pin keeps, stays dirt too.
  git -C "$d" reset -q module; "${g[@]}" -C "$d/module" commit -q --allow-empty -m unpushed
  [ "$(git -C "$d" status --porcelain)" = ' M module' ]
  run dirty_paths "$d" "$d/tracked" 1; assert_output 'module'
  git -C "$d/module" reset -q --hard HEAD~1; git -C "$d" add module
  # A plain file beside it is still dirt in a foreign tree.
  echo x > "$d/tracked"
  run dirty_paths "$d" "$d/tracked" 1; assert_output 'tracked'
  # The close read, from another cwd: the pointer alone holds nothing, the edited file still does.
  gh_script 'exit 1'; MAIN_CACHE="$SANDBOX/main"; touch "$LEDGER_DIR/prs.tsv"
  git init -q "$SANDBOX/own"
  run edited_work_blockers "$SANDBOX/own" "$d/tracked"
  assert_output --partial "unlanded work in $d: 1 dirty file(s) (tracked)"
  git -C "$d" checkout -q tracked
  run edited_work_blockers "$SANDBOX/own" "$d/tracked"; assert_output ''
  # An edit inside the submodule keeps the pointer on the close read.
  run edited_work_blockers "$SANDBOX/own" "$(printf '%s\n' "$d/tracked" "$d/module/inside")"
  assert_output --partial "unlanded work in $d: 1 dirty file(s) (module)"
}

@test "close verdict: each step of the fleet-states.md close flow, first match wins" {
  # Not ours to judge while work is left here; with nothing left it closes like any row, on the park's age (a parked row has no claude start, so age_min is null).
  [ "$(verdict '{bucket: "PARKED", blockers: ["PR #9 open, CI PASS"]}')" = "keep: parked: its claude is gone, work is left here" ]
  [ "$(verdict '{bucket: "PARKED", blockers: ["open ask Ab12"]}')" = "keep: parked: its claude is gone, work is left here" ]
  [ "$(verdict '{bucket: "PARKED", idle_min: 9000, age_min: null}')" = "now: quiet 9000m, nothing to land" ]
  [ "$(verdict '{bucket: "PARKED", idle_min: 5, age_min: null}')" = "after: quiet 5m of 60m" ]
  [ "$(verdict '{bucket: "PARKED", idle_min: 9000, labels: ["manual"]}')" = "keep: manual: the human keeps it" ]
  [ "$(verdict '{bucket: "PARKED", idle_min: 9000, labels: ["stay"]}')" = "now: quiet 9000m, nothing to land" ]
  [ "$(verdict '{bucket: "PARKED", idle_min: 100, labels: ["stay"]}')" = "keep: stay: kept open as the human asked, quiet 100m of 24h" ]
  # An open plan phase holds nothing, as for a live row; only the item to close is left: after, for the shepherd to close.
  [ "$(verdict '{bucket: "PARKED", idle_min: 9000, blockers: ["next phase: 3"]}')" = "now: quiet 9000m, nothing to land" ]
  [ "$(verdict '{bucket: "PARKED", idle_min: 9000, blockers: ["its item s is still open with every phase done or queued"]}')" = "after: close its item s (agent-land its last PR without --partial, or agent-queue move <slug> done --status ok --why <why no PR> when it opened none; the shepherd moves it done once quiet): every phase is done or queued" ]
  [ "$(verdict '{bucket: "PARKED", blockers: ["its item s is running here"]}')" = "keep: parked: its claude is gone, work is left here" ]
  # A headless run's replay: the shepherd never types into its opencode TUI; fleet-dispatch reap closes it.
  [ "$(verdict '{activity: "done", bucket: "DONE", idle_min: 600}')" = "keep: headless run: fleet-dispatch reap closes its replay once its item leaves review" ]
  # A worker row runs the same chain: the shepherd types its close over ssh (fleet_host_run).
  # A pane restore reopened adds the quiet it had before its server died to its new claude's age (ar-4141).
  [ "$(verdict '{idle_min: 90, age_min: 10}')" = "after: quiet 10m of 60m" ]
  [ "$(verdict '{idle_min: 90, age_min: 10, quiet_before_min: 70}')" = "now: quiet 80m, nothing to land" ]
  [ "$(verdict '{idle_min: 90, age_min: 10, quiet_before_min: 20}')" = "after: quiet 30m of 60m" ]
  [ "$(verdict '{idle_min: 5, age_min: 10, quiet_before_min: 70}')" = "after: quiet 5m of 60m" ]
  [ "$(verdict '{host: "ms-a2"}')" = "now: quiet 90m, nothing to land" ]
  [ "$(verdict '{host: "ms-a2", idle_min: 5}')" = "after: quiet 5m of 60m" ]
  [ "$(SELF=s1 verdict '{host: "ms-a2", session_id: "s1", idle_min: 5}')" = "now: quiet 5m, nothing to land" ]
  # The human's explicit keep, and a prompt in its pane.
  [ "$(verdict '{labels: ["manual"]}')" = "keep: manual: the human keeps it" ]
  # The human's manual never expires, however long it is quiet (ar-4124).
  [ "$(verdict '{labels: ["manual"], idle_min: 9000, age_min: 9000}')" = "keep: manual: the human keeps it" ]
  # A session's own stay expires like chat: held until quiet FLEET_CHAT_CLOSE_H, then the rest of the chain reads it (ar-4041).
  [ "$(verdict '{labels: ["stay"], idle_min: 1439, age_min: 2000}')" = "keep: stay: kept open as the human asked, quiet 1439m of 24h" ]
  [ "$(verdict '{labels: ["stay"], idle_min: 1440, age_min: 2000}')" = "now: quiet 1440m, nothing to land" ]
  [ "$(verdict '{labels: ["stay"], idle_min: 1500, age_min: 2000, blockers: ["PR #9 open"]}')" = "keep: land it: PR #9 open" ]
  [ "$(verdict '{in_plan_mode: true}')" = "keep: plan mode: the human approves or ends it" ]
  [ "$(verdict '{bucket: "CHAT", finished: false, idle_min: 1500, age_min: 2000, in_plan_mode: true}')" = "keep: plan mode: the human approves or ends it" ]
  [ "$(verdict '{bucket: "NEEDS", finished: false, reason: "waiting on a prompt or permission", own_asks: 1, blockers: ["open ask Ab12"]}')" = "keep: a dialog waits on the human" ]
  # A turn under way.
  [ "$(verdict '{bucket: "WORKING"}')" = "keep: working" ]
  [ "$(verdict '{bucket: "NEEDS", finished: false, reason: "1 pending ask(s), carrying on", own_asks: 1, blockers: ["open ask Ab12"]}')" = "keep: working" ]
  # Unlanded work.
  [ "$(verdict '{blockers: ["2 dirty file(s) (a, b), no PR"]}')" = "keep: land it: 2 dirty file(s) (a, b), no PR" ]
  [ "$(verdict '{bucket: "STALLED", blockers: ["commits after merged PR #7"]}')" = "keep: land it: commits after merged PR #7" ]
  # A queue item still running here, or a nightly red it owns, is work left here: closing would requeue
  # the item or drop the red's owner.
  [ "$(verdict '{bucket: "STALLED", blockers: ["its item x-1 is running here"]}')" = "keep: work left here: its item x-1 is running here" ]
  [ "$(verdict '{bucket: "STALLED", blockers: ["nightly red after PR #7: tests"]}')" = "keep: work left here: nightly red after PR #7: tests" ]
  # Something it set will wake it (pending_wakes): closing would kill it, so it stays, asked by itself too; the
  # work-left steps before it still name their blocker (ar-3598: d4b20268 closed 01:03 with its 04:33 cron pending).
  local why='(CronDelete, TaskStop or ScheduleWakeup stop ends it once the work is done)'
  [ "$(verdict '{wake: "a one-shot cron a318 at Thu 04:33"}')" = "keep: it wakes itself: a one-shot cron a318 at Thu 04:33 $why" ]
  [ "$(verdict '{bucket: "CHAT", finished: false, idle_min: 300, wake: "a Monitor m1 until Thu 04:33"}')" = "keep: it wakes itself: a Monitor m1 until Thu 04:33 $why" ]
  [ "$(SELF=s1 verdict '{session_id: "s1", idle_min: 0, wake: "a recurring cron b7b7"}')" = "keep: it wakes itself: a recurring cron b7b7 $why" ]
  [ "$(verdict '{wake: "a recurring cron b7b7", blockers: ["2 dirty file(s) (a, b), no PR"]}')" = "keep: land it: 2 dirty file(s) (a, b), no PR" ]
  [ "$(verdict '{wake: null}')" = "now: quiet 90m, nothing to land" ]
  # Open plan phases are no step: fleet-dispatch reap files them once the window is gone, so a LANDED
  # row waits the timer like any other, and asked by itself it closes.
  [ "$(verdict '{bucket: "LANDED", finished: false, idle_min: 5, next_phase: "3", item: {slug: "s", is: "own"}, blockers: ["next phase: 3"]}')" = "after: quiet 5m of 60m" ]
  [ "$(verdict '{bucket: "LANDED", finished: false, next_phase: "3", item: {slug: "s", is: "own"}, blockers: ["next phase: 3"]}')" = "now: quiet 90m, nothing to land" ]
  [ "$(SELF=s1 verdict '{bucket: "LANDED", session_id: "s1", finished: false, idle_min: 0, next_phase: "3", blockers: ["next phase: 3"]}')" = "now: quiet 0m, nothing to land" ]
  [ "$(verdict '{bucket: "STALLED", finished: false, blockers: ["next phase: 3", "its item x-1 is running here"]}')" = "keep: work left here: its item x-1 is running here" ]
  [ "$(verdict '{bucket: "STALLED", finished: false, item: {slug: "s", is: "own", origin: "run"}, blockers: ["its item s is still open with every phase done or queued"]}')" = "after: close its item s (agent-land its last PR without --partial, or agent-queue move <slug> done --status ok --why <why no PR> when it opened none; the shepherd moves it done once quiet): every phase is done or queued" ]
  # A red item whose watch still trips (watch_wait_text) is parked in review, the move agent-land and move done do not refuse (ar-7901).
  [ "$(verdict '{bucket: "STALLED", finished: false, blockers: ["its item s waits until watch queue-age reads OK, every phase done or queued"]}')" = "after: park its item s in review (agent-queue move s review; the shepherd parks it once quiet): its watch queue-age still trips, so agent-land and move done refuse to close it ok, and reap closes it once the watch reads OK: every phase is done or queued" ]
  [ "$(verdict '{bucket: "STALLED", finished: false, blockers: ["its item s waits until watch queue-age reads OK, every phase done or queued"]}' | grep -c "move <slug> done")" = 0 ]
  # The timer: everything else closes once quiet 60 minutes.
  [ "$(verdict '{}')" = "now: quiet 90m, nothing to land" ]
  [ "$(verdict '{idle_min: 59}')" = "after: quiet 59m of 60m" ]
  [ "$(verdict '{idle_min: 60}')" = "now: quiet 60m, nothing to land" ]
  [ "$(verdict '{bucket: "NEEDS", finished: false, reason: "1 pending ask(s)", own_asks: 1, blockers: ["open ask Ab12"]}')" = "now: quiet 90m, its ask reopens it on an answer" ]
  [ "$(verdict '{bucket: "STALLED", finished: false, blockers: ["PR #9 closed without merging"]}')" = "now: quiet 90m, nothing to land" ]
  [ "$(verdict '{bucket: "CHAT", finished: false, idle_min: 300, blockers: ["no plan file and nothing merged"]}')" = "now: quiet 300m, nothing to land" ]
  # An unknown age is quiet 0, so a row with no age never closes on the timer.
  [ "$(verdict '{bucket: "CHAT", finished: false, idle_min: 2000, age_min: null}')" = "after: quiet 0m of 60m" ]
}

@test "close verdict: a STALLED-conflict row keeps while its PR is parked for review with its item (ar-10282)" {
  # 2026-12-17 18:51 dotfiles-agent-14 read STALLED "PR #6116 conflicts with the default branch" with the PR parked for
  # review (handed_off), quiet 60m, and its close verdict read "now: quiet 60m, nothing to land": the handoff gave no blocker.
  local row=(idle 0 0 0 60 1 0 0 6116 OPEN PASS 1 - - - yes - - - 'review:what-coudl-we-cut-tidy-fairy-p10 pr 6116') b
  run session_bucket "${row[@]}"
  assert_output "STALLED PR #6116 conflicts with the default branch"
  b="$(work_blockers '' "${row[@]}")"
  [ "$b" = "PR #6116 open, conflicts with the default branch" ]
  run verdict "$(jq -nc --arg b "$b" '{bucket: "STALLED", idle_min: 60, blockers: ($b | split("; "))}')"
  assert_output "keep: land it: PR #6116 open, conflicts with the default branch"
  # NEGATIVE CONTROL: the base merged in, the handoff holds nothing here and the row closes on the timer.
  row[15]=no
  run session_bucket "${row[@]}"
  assert_output --partial "DONE PR #6116 parked for review"
  [ -z "$(work_blockers '' "${row[@]}")" ]
  run verdict '{bucket: "DONE", idle_min: 60, blockers: []}'
  assert_output "now: quiet 60m, nothing to land"
}

@test "close verdict: an open PR in a sibling repo is unlanded work, as a same-repo one is (ar-3741)" {
  # work_blockers names a sibling repo's PR the way GitHub cross-references it (owner/repo#N); the
  # unlanded test matched only "PR #N", so 2026-11-19 a session read "now: nothing to land"
  # with a sibling-repo PR open and red, and closing its window would have stranded the PR.
  [ "$(verdict '{bucket: "STALLED", blockers: ["PR acme/widgets#2913 open, CI FAIL"]}')" = "keep: land it: PR acme/widgets#2913 open, CI FAIL" ]
  [ "$(verdict '{bucket: "STALLED", blockers: ["PR owner/repo#9 open, waiting on its train"]}')" = "keep: land it: PR owner/repo#9 open, waiting on its train" ]
  # Same-repo PR: unchanged.
  [ "$(verdict '{bucket: "STALLED", blockers: ["PR #9 open, CI FAIL"]}')" = "keep: land it: PR #9 open, CI FAIL" ]
  # A second clone the session edited names its PR after the dir (edited_work_blockers), same repo or sibling.
  [ "$(verdict '{bucket: "STALLED", blockers: ["unlanded work in /w/repo2: PR #9 open, CI FAIL"]}')" = "keep: land it: unlanded work in /w/repo2: PR #9 open, CI FAIL" ]
  [ "$(verdict '{bucket: "STALLED", blockers: ["unlanded work in /w/repo2: PR o/r#9 open, CI FAIL"]}')" = "keep: land it: unlanded work in /w/repo2: PR o/r#9 open, CI FAIL" ]
  # Negative controls: a PR that closed unmerged holds nothing; a PR number inside other prose is not an open PR of this
  # session (the anchor); a repo token with a stray space or extra slash is not a cross-reference.
  [ "$(verdict '{bucket: "STALLED", blockers: ["PR owner/repo#9 closed without merging"]}')" = "now: quiet 90m, nothing to land" ]
  [ "$(verdict '{bucket: "DONE", blockers: ["its item s waits after PR owner/repo#9 open, CI FAIL"]}')" = "now: quiet 90m, nothing to land" ]
  [ "$(verdict '{bucket: "STALLED", blockers: ["PR a/b/c#9 open"]}')" = "now: quiet 90m, nothing to land" ]
}

@test "close verdict: the work-left steps name the blocker that holds the session as close.left, no other step does" {
  left() {
    jq -nr --argjson idle_close 60 --argjson chat_close_h 24 --arg self "" \
      '{bucket: "DONE", target: "lab/x-agent-1:1", idle_min: 90, age_min: 300, finished: true, own_asks: 0,
        blockers: [], labels: [], item: null} + '"$1"' | '"$CLOSE_JQ"' | .close.left // "-"'
  }
  [ "$(left '{blockers: ["2 dirty file(s) (a, b), no PR"]}')" = "2 dirty file(s) (a, b), no PR" ]
  [ "$(left '{bucket: "LANDED", finished: false, blockers: ["next phase: 3", "its item x-1 is running here"]}')" = "its item x-1 is running here" ]
  [ "$(left '{blockers: ["open ask Ab12", "its item s is still open with every phase done or queued"]}')" = "its item s is still open with every phase done or queued" ]
  # Negative controls: the timer, a now, and a keep for another reason carry none.
  [ "$(left '{}')" = "-" ]
  [ "$(left '{idle_min: 5}')" = "-" ]
  [ "$(left '{labels: ["manual"], blockers: ["its item x-1 is running here"]}')" = "-" ]
  # The only-item step also names the slugs the shepherd closes (close.items); no other step does.
  items() {
    jq -nr --argjson idle_close 60 --argjson chat_close_h 24 --arg self "" \
      '{bucket: "STALLED", target: "lab/x-agent-1:1", idle_min: 90, age_min: 300, own_asks: 0, labels: [], item: null} + '"$1"' | '"$CLOSE_JQ"' | .close.items // [] | join(",")'
  }
  [ "$(items '{blockers: ["its item a is still open with every phase done or queued", "its item b is still open with every phase done or queued"]}')" = "a,b" ]
  [ "$(items '{blockers: ["its item a is still open with every phase done or queued", "2 dirty file(s) (a, b), no PR"]}')" = "" ]
  [ "$(items '{blockers: ["its item x-1 is running here"]}')" = "" ]
}

@test "close verdict: no keep for the human's presence or a plan's coordinator (2026-11-17)" {
  # The human asked for one timer: typing in a window keeps it from going quiet, so presence is not
  # read, and critical work is queued, not watched. These facts no longer change a verdict.
  [ "$(verdict '{human_ago_min: 5, on_screen: true}')" = "now: quiet 90m, nothing to land" ]
  [ "$(verdict '{bucket: "DONE", blockers: ["coordinating its plan while its phases run as items: p2"]}')" = "now: quiet 90m, nothing to land" ]
}

@test "close verdict: a session in manual permission mode is kept as the manual label is, however quiet (2026-11-30)" {
  [ "$(verdict '{in_manual_mode: true}')" = "keep: manual: the human keeps it" ]
  [ "$(verdict '{bucket: "LANDED", in_manual_mode: true, idle_min: 5000, age_min: 6000}')" = "keep: manual: the human keeps it" ]
  [ "$(SELF=s1 verdict '{session_id: "s1", idle_min: 0, in_manual_mode: true}')" = "keep: manual: the human keeps it" ]
  [ "$(verdict '{labels: ["manual"]}')" = "keep: manual: the human keeps it" ]
  # Negative control: out of the mode, the same rows close on the 60-minute timer.
  [ "$(verdict '{in_manual_mode: false}')" = "now: quiet 90m, nothing to land" ]
  [ "$(verdict '{bucket: "LANDED", in_manual_mode: false, idle_min: 5000, age_min: 6000}')" = "now: quiet 5000m, nothing to land" ]
}

@test "close verdict: a session labelled chat stays until quiet FLEET_CHAT_CLOSE_H, then closes like any other (2026-11-18)" {
  [ "$(verdict '{bucket: "CHAT", labels: ["chat"]}')" = "keep: chat: quiet 90m of 24h" ]
  [ "$(verdict '{labels: ["chat"], idle_min: 1439, age_min: 2000}')" = "keep: chat: quiet 1439m of 24h" ]
  [ "$(verdict '{bucket: "CHAT", labels: ["chat"], idle_min: 1440, age_min: 2000}')" = "now: quiet 1440m, nothing to land" ]
  # Past the chat timer every other keep still holds it.
  [ "$(verdict '{labels: ["chat"], idle_min: 1500, age_min: 2000, blockers: ["PR #9 open"]}')" = "keep: land it: PR #9 open" ]
  # Asked by itself (the typed /wind-down auto, mid-turn and quiet 0), it reads past the timer, as every quiet step does.
  [ "$(SELF=s1 verdict '{bucket: "WORKING", session_id: "s1", idle_min: 0, labels: ["chat"]}')" = "now: quiet 0m, nothing to land" ]
  # Negative control: the same rows with no label, or another label, close on the 60-minute timer.
  [ "$(verdict '{bucket: "CHAT"}')" = "now: quiet 90m, nothing to land" ]
  [ "$(verdict '{bucket: "CHAT", labels: ["chatty"]}')" = "now: quiet 90m, nothing to land" ]
}

@test "close verdict: session.KEEP_HAND_OPEN off (the registry default) releases a stay or chat label once the row is DONE with no ask open, on holds it to the 24h timer (ar-8242, ar-8545)" {
  local lab want
  for lab in stay chat; do
    # On (the default): the label holds to the 24h timer, DONE or not.
    want="keep: chat: quiet 90m of 24h"; [ "$lab" = stay ] && want="keep: stay: kept open as the human asked, quiet 90m of 24h"
    [ "$(KEEP_HAND_OPEN=true verdict "{labels: [\"$lab\"]}")" = "$want" ]
    # Off: a DONE row reads like any session, so it closes on the idle timer, and not before it.
    [ "$(KEEP_HAND_OPEN=false verdict "{labels: [\"$lab\"]}")" = "now: quiet 90m, nothing to land" ]
    [ "$(KEEP_HAND_OPEN=false verdict "{labels: [\"$lab\"], idle_min: 5}")" = "after: quiet 5m of 60m" ]
    # Off, but the work is not queued or landed (LANDED: a phase no item holds; CHAT: nothing yet), or an ask is open: it keeps.
    [[ "$(KEEP_HAND_OPEN=false verdict "{bucket: \"LANDED\", finished: false, labels: [\"$lab\"]}")" == "keep: $lab:"* ]]
    [[ "$(KEEP_HAND_OPEN=false verdict "{bucket: \"CHAT\", labels: [\"$lab\"]}")" == "keep: $lab:"* ]]
    [[ "$(KEEP_HAND_OPEN=false verdict "{labels: [\"$lab\"], own_asks: 1}")" == "keep: $lab:"* ]]
    [[ "$(KEEP_HAND_OPEN=false verdict "{labels: [\"$lab\"], blockers: [\"open ask Ab12\"]}")" == "keep: $lab:"* ]]
    # Off, released: every later keep still holds it (unlanded work, manual).
    [ "$(KEEP_HAND_OPEN=false verdict "{labels: [\"$lab\"], blockers: [\"PR #9 open\"]}")" = "keep: land it: PR #9 open" ]
    [ "$(KEEP_HAND_OPEN=false verdict "{labels: [\"$lab\", \"manual\"]}")" = "keep: manual: the human keeps it" ]
  done
  # Without the argument (an older caller, fleet-close-diff on an old tree) the switch reads as its default, off: a DONE label closes (ar-8545).
  [[ "$(jq -nr --argjson idle_close 60 --argjson chat_close_h 24 --arg self "" \
    '{bucket: "DONE", idle_min: 90, age_min: 300, own_asks: 0, blockers: [], labels: ["stay"]} | '"$CLOSE_JQ"' | .close.verdict' )" == now ]]
}

@test "close verdict: a coordinator's stay holds with session.KEEP_HAND_OPEN off, its own item done (2026-12-18: the ar-8003 coordinator was closed mid-ledger)" {
  # The 5dee01b6 row: DONE, its item done, no ask of its own, quiet 66m, labels stay and coordinator.
  [ "$(KEEP_HAND_OPEN=false verdict '{labels: ["stay", "coordinator"], idle_min: 66}')" = "keep: stay: kept open as the human asked, quiet 66m of 24h" ]
  # Past the 24h timer the coordinator closes like any session.
  [ "$(KEEP_HAND_OPEN=false verdict '{labels: ["stay", "coordinator"], idle_min: 1500, age_min: 1500}')" = "now: quiet 1500m, nothing to land" ]
  # Negative control: the same row with stay alone is released and closes on the idle timer.
  [ "$(KEEP_HAND_OPEN=false verdict '{labels: ["stay"], idle_min: 66}')" = "now: quiet 66m, nothing to land" ]
}

@test "close verdict: one chain whoever started the session" {
  local row hand
  for hand in '{}' '{bucket: "NEEDS", finished: false, reason: "1 pending ask(s)", own_asks: 1, blockers: ["open ask Ab12"]}' \
              '{bucket: "LANDED", finished: false, next_phase: "3", blockers: ["next phase: 3"]}' \
              '{bucket: "CHAT", finished: false, idle_min: 300, blockers: ["no plan file and nothing merged"]}'; do
    for row in "$hand + {dispatch: \"p: s\"}" "$hand + {item: {slug: \"s\", is: \"own\", origin: \"run\"}}"; do
      [ "$(verdict "$hand")" = "$(verdict "$row")" ]
    done
  done
}

@test "close verdict: a session asking about itself reads as at the end of its turn, the timer already run" {
  # Mid-turn it always reads WORKING and quiet 0: neither the working keep nor the timer is asked
  # (the shepherd's nudge came after the quiet time).
  [ "$(SELF=s1 verdict '{bucket: "WORKING", session_id: "s1", idle_min: 0}')" = "now: quiet 0m, nothing to land" ]
  [ "$(SELF=s1 verdict '{session_id: "s1", bucket: "NEEDS", finished: false, reason: "1 pending ask(s), carrying on", own_asks: 1, blockers: ["open ask Ab12"], idle_min: 0}')" = "now: quiet 0m, its ask reopens it on an answer" ]
  # Negative control: the same rows read by anyone else, or for another session, still keep.
  [ "$(verdict '{bucket: "WORKING", session_id: "s1"}')" = "keep: working" ]
  [ "$(SELF=s2 verdict '{bucket: "WORKING", session_id: "s1"}')" = "keep: working" ]
  [ "$(SELF=s2 verdict '{session_id: "s1", idle_min: 5}')" = "after: quiet 5m of 60m" ]
  # Every other keep still holds it.
  [ "$(SELF=s1 verdict '{bucket: "WORKING", session_id: "s1", labels: ["manual"], idle_min: 9000, age_min: 9000}')" = "keep: manual: the human keeps it" ]
  [ "$(SELF=s1 verdict '{bucket: "WORKING", session_id: "s1", labels: ["stay"]}')" = "keep: stay: kept open as the human asked, quiet 90m of 24h" ]
  [ "$(SELF=s1 verdict '{bucket: "WORKING", session_id: "s1", in_plan_mode: true}')" = "keep: plan mode: the human approves or ends it" ]
  [ "$(SELF=s1 verdict '{bucket: "WORKING", session_id: "s1", blockers: ["PR #9 open"]}')" = "keep: land it: PR #9 open" ]
}

@test "close --self: its verdict and blockers from a fresh collect, exit 0 only on now" {
  bats_require_minimum_version 1.5.0
  CLOSE_SELF=sid-45
  run close_self "$(age_row 45)"
  assert_success
  assert_output "now: quiet 5m, nothing to land"
  json_rows() { echo '{"session_id": "sid-45", "close": {"verdict": "keep", "why": "land it: PR #9 open"}, "blockers": ["PR #9 open"]}'; }
  run close_self $'WORKING\thub/d:45\tsid-45'
  assert_failure 1
  assert_line --index 0 "keep: land it: PR #9 open"
  assert_line --index 1 "blocker: PR #9 open"
  json_rows() { echo '{"session_id": "sid-45", "close": {"verdict": "now", "why": "only its own ask is open"}, "blockers": ["open ask Ab12"]}'; }
  run close_self $'DONE\thub/d:45\tsid-45'
  assert_success
  assert_line --index 0 "now: only its own ask is open"
  assert_line --index 1 "blocker: open ask Ab12"
  CLOSE_SELF=sid-9
  run --separate-stderr close_self "$(age_row 45)"
  assert_failure 2
  [[ "$stderr" == *"no live session sid-9"* ]]
}

@test "close --self on a fleet worker: the lease holder's pushed row answers it (ar-3356)" {
  rm -f "$SANDBOX/lease-held"
  bats_require_minimum_version 1.5.0
  export CLAUDE_CODE_SESSION_ID=sid-w FLEET_HOST=razer-laptop FLEET_STATE_FILE="$SANDBOX/state/state.json"
  mkdir -p "$SANDBOX/state"
  local f="$SANDBOX/state/state.json" now; now="$(date +%s)"
  worker_ssh
  # The holder's row for this session: working, nothing left. The session closes itself, so the
  # worker step does not keep it (the shepherd cannot type into its pane, but it needs no one to).
  holder_doc() { jq -nc --argjson t "$1" --argjson r "$2" '{generated_epoch: $t, sessions: [$r]}' > "$f"; }
  holder_doc "$now" '{"session_id":"sid-w","host":"razer-laptop","bucket":"WORKING","idle_min":0,"blockers":[]}'
  # This machine's own pass would read blind (no PR store, no run ledger): the answer is the holder's.
  ss_script 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_output "now: quiet 0m, nothing to land"
  # The holder reads no worker transcript: what will wake this session is read here (ar-3598).
  local tx="$SANDBOX/tx.jsonl" at=$(( now + 3600 ))
  result_line "$(date -u -d "@$(( now - 60 ))" +%Y-%m-%dT%H:%M:%SZ)" 'Scheduled one-shot task a318 (x). Next run: x. Session-only (not written to disk).' \
    "{\"nextFireAt\":${at}000}" > "$tx"
  printf '#!/usr/bin/env bash\necho %s\n' "'{\"session_id\":\"sid-w\",\"transcript\":\"$tx\",\"started_at\":$(( now - 600 ))}'" > "$SANDBOX/bin/panel-w"
  chmod +x "$SANDBOX/bin/panel-w"
  AGENT_PANEL="$SANDBOX/bin/panel-w" run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_output --partial "keep: it wakes itself: a one-shot cron a318 at "
  # An armed Monitor keeps it until TaskStop ends it (ar-4158, ar-4304).
  result_line "$(date -u -d "@$(( now - 60 ))" +%Y-%m-%dT%H:%M:%SZ)" 'Monitor started (task m1, expires in 30m unless the source ends first).' \
    '{"taskId":"m1","timeoutMs":1800000,"persistent":false}' > "$tx"
  AGENT_PANEL="$SANDBOX/bin/panel-w" run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_output --partial "keep: it wakes itself: a Monitor m1 until "
  result_line "$(date -u -d "@$(( now - 30 ))" +%Y-%m-%dT%H:%M:%SZ)" 'Successfully stopped task: m1' '{}' >> "$tx"
  AGENT_PANEL="$SANDBOX/bin/panel-w" run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_output "now: quiet 0m, nothing to land"
  # Every other step still holds it, and the row's blockers are named.
  holder_doc "$now" '{"session_id":"sid-w","host":"razer-laptop","bucket":"WORKING","blockers":["PR #9 open"]}'
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: land it: PR #9 open"
  assert_line --index 1 "blocker: PR #9 open"
  # The row can be minutes old: files the checkout holds now are read where it is, and block.
  local w="$HOME/.worktrees/w"
  git init -q -b main "$w" && git -C "$w" -c user.name=t -c user.email=t@t commit -q --allow-empty -m base
  git -C "$w" update-ref refs/remotes/origin/main HEAD
  local row='{"session_id":"sid-w","host":"razer-laptop","bucket":"WORKING","blockers":[],"cwd":"'"$w"'"}'
  holder_doc "$now" "$row"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  echo x > "$w/new.txt"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 --partial "keep: land it: 1 dirty file(s) here since the lease holder last read"
  git -C "$w" add new.txt && git -C "$w" -c user.name=t -c user.email=t@t commit -q -m work
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 --partial "keep: land it: 1 file(s) not on the default branch here since the lease holder last read"
  # A row older than FLEET_STATE_STALE_SECS is a wait, not an answer.
  holder_doc "$(( now - 1200 ))" '{"session_id":"sid-w","host":"razer-laptop","bucket":"DONE","blockers":[]}'
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_output --partial "after: the lease holder's state is 20m old"
  # Neither is a file the holder never sent, nor a holder that has no row for this session.
  rm "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_output --partial "after: the lease holder has sent no state"
  holder_doc "$now" '{"session_id":"other","host":"razer-laptop","bucket":"DONE"}'
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_output --partial "after: the lease holder has not read session sid-w yet"
  # NEGATIVE CONTROL: the lease holder itself, or a machine outside the roster, reads its own pass.
  : > "$SANDBOX/lease-held"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  [[ "$stderr" == *"no live session sid-w"* ]]
  rm "$SANDBOX/lease-held"
  rm "$f"
  FLEET_HOST=elsewhere run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  [[ "$stderr" == *"no live session sid-w"* ]]
}

# ar-7707: the holder's close --self ran a whole pass, a queue listing among it, about 10 s each time.
@test "close --self on the lease holder: its own tick's now answers it with no pass; any other answer runs the fresh collect (ar-7707)" {
  bats_require_minimum_version 1.5.0
  export CLAUDE_CODE_SESSION_ID=sid-h FLEET_STATE_FILE="$SANDBOX/state/state.json"
  mkdir -p "$SANDBOX/state"
  local f="$SANDBOX/state/state.json" now; now="$(date +%s)"
  tick_doc() { jq -nc --argjson t "$1" --argjson r "$2" '{generated_epoch: $t, sessions: [$r]}' > "$f"; }
  # Every agent-queue run is logged: a pass lists the queue, the tick's row does not.
  printf '#!/usr/bin/env bash
echo "$*" >> %q
exec %q "$@"
' "$SANDBOX/aq.calls" "$REPO_ROOT/.local/bin/agent-queue" > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  tick_doc "$now" '{"session_id":"sid-h","bucket":"DONE","idle_min":0,"blockers":[]}'
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_output "now: quiet 0m, nothing to land"
  [ ! -e "$SANDBOX/aq.calls" ] || ! grep -q '^list' "$SANDBOX/aq.calls"
  # NEGATIVE CONTROL: a tick row that keeps it is not the answer: the fresh collect is, and this
  # sandbox's pass has no such session.
  tick_doc "$now" '{"session_id":"sid-h","bucket":"WORKING","blockers":["PR #9 open"]}'
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 2
  [[ "$stderr" == *"no live session sid-h"* ]]
  grep -q '^list' "$SANDBOX/aq.calls"
  # Nor is a stale tick, or one with no row for this session.
  tick_doc "$(( now - 1200 ))" '{"session_id":"sid-h","bucket":"DONE","blockers":[]}'
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  [[ "$stderr" == *"no live session sid-h"* ]]
  tick_doc "$now" '{"session_id":"other","bucket":"DONE","blockers":[]}'
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  [[ "$stderr" == *"no live session sid-h"* ]]
  # Nor a tick that could not read a source: its rows kept their last cells (ar-2839).
  jq -nc --argjson t "$now" '{generated_epoch: $t, unreadable: ["agent-queue"], sessions: [{session_id: "sid-h", bucket: "DONE", blockers: []}]}' > "$f"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  [[ "$stderr" == *"no live session sid-h"* ]]
}

@test "close --self on a fleet worker: a PR merged since the holder's store polled reads merged here (ar-5947)" {
  rm -f "$SANDBOX/lease-held"
  bats_require_minimum_version 1.5.0
  export CLAUDE_CODE_SESSION_ID=sid-w FLEET_HOST=razer-laptop FLEET_STATE_FILE="$SANDBOX/state/state.json"
  mkdir -p "$SANDBOX/state"
  local f="$SANDBOX/state/state.json" now; now="$(date +%s)"
  worker_ssh
  # This worker's store polled before the merge; its refresh reads PR #11 MERGED (after_sync_).
  forgejo_stale_fixture
  local w="$SANDBOX/fjwt"
  git -C "$w" -c user.name=t -c user.email=t@t commit -q --allow-empty -m base
  git -C "$w" update-ref refs/remotes/origin/main HEAD
  # The holder's row still reads the PR open, from its own store.
  jq -nc --argjson t "$now" --arg w "$w" '{generated_epoch: $t, sessions: [{session_id: "sid-w", host: "razer-laptop",
    bucket: "DONE", cwd: $w, pr: "11", pr_state: "OPEN", ci: "PENDING", blockers: ["PR #11 open, CI PENDING"]}]}' > "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_output "now: quiet 0m, nothing to land"
  [ "$(grep -c '^sync-prs --wait fj.example/o/r$' "$LEDGER_DIR/calls")" -eq 1 ]
  # A store that cannot read the forge is a wait, never the stale OPEN taken as fact.
  printf 'feat/x\t11\tOPEN\tPENDING\tabc\t-\t\n' > "$LEDGER_DIR/prs_fj.example_o_r.tsv"; touch "$LEDGER_DIR/SYNC_FAIL"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_output --partial "after: this worker could not read PR store refresh (fj.example/o/r)"
  # A PR closed unmerged says so, and a plan-less "nothing merged" stays: only a merge settles it.
  rm "$LEDGER_DIR/SYNC_FAIL"
  printf 'feat/x\t11\tCLOSED\tPASS\tabc\t-\t\n' > "$LEDGER_DIR/after_sync_fj.example_o_r.tsv"
  jq -c '.sessions[0].blockers += ["no plan file and nothing merged"]' "$f" > "$f.new" && mv "$f.new" "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_line "blocker: PR #11 closed without merging"
  assert_line "blocker: no plan file and nothing merged"
  refute_line --partial "PR #11 open"
  # NEGATIVE CONTROL: a PR the refreshed store still reads open keeps the holder's blocker.
  printf 'feat/x\t11\tOPEN\tPENDING\tabc\t-\t\n' > "$LEDGER_DIR/prs_fj.example_o_r.tsv"
  rm "$LEDGER_DIR/after_sync_fj.example_o_r.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: land it: PR #11 open, CI PENDING"
}

@test "close --self on a fleet worker: a landing the holder has not read yet (no PR, item running) reads landed here (hc-1550)" {
  rm -f "$SANDBOX/lease-held"
  bats_require_minimum_version 1.5.0
  export CLAUDE_CODE_SESSION_ID=sid-w FLEET_HOST=razer-laptop FLEET_STATE_FILE="$SANDBOX/state/state.json"
  mkdir -p "$SANDBOX/state"
  local f="$SANDBOX/state/state.json" now; now="$(date +%s)"
  worker_ssh
  # This worker's refreshed store reads the branch's PR #11 MERGED (after_sync_); the holder's store never listed it.
  forgejo_stale_fixture
  local w="$SANDBOX/fjwt" d="$HOME/.agent/queue/done/$(date +%F)"
  git -C "$w" -c user.name=t -c user.email=t@t commit -q --allow-empty -m base
  git -C "$w" update-ref refs/remotes/origin/main HEAD
  git -C "$w" checkout -q -b feat/x
  git -C "$w" -c user.name=t -c user.email=t@t commit -q --allow-empty -m work
  local head; head="$(git -C "$w" rev-parse HEAD)"
  printf 'feat/x\t11\tMERGED\tPASS\t%s\t-\t\n' "$head" > "$LEDGER_DIR/after_sync_fj.example_o_r.tsv"
  # agent-land moved the item done here; the holder's queue read predates the store sync (home-config#1996, hc-1547).
  mkdir -p "$d"
  printf 'slug: hc-x\nproject: demo\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-03T08:29:08Z\nsessions: sid-w\n---\nfix x\n' \
    > "$d/20261203-082908-hc-x.md"
  jq -nc --argjson t "$now" --arg w "$w" '{generated_epoch: $t, sessions: [{session_id: "sid-w", host: "razer-laptop",
    bucket: "STALLED", cwd: $w, branch: "feat/x", pr: "-", blockers: ["4 file(s) not on the default branch, no PR",
    "no plan file and nothing merged", "its item hc-x is running here"]}]}' > "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_output "now: quiet 0m, nothing to land"
  [ "$(grep -c '^sync-prs --wait fj.example/o/r$' "$LEDGER_DIR/calls")" -eq 1 ]
  # NEGATIVE CONTROL: an item the queue here still reads running keeps the holder's blocker.
  mkdir -p "$HOME/.agent/queue/running"; mv "$d/20261203-082908-hc-x.md" "$HOME/.agent/queue/running/"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: work left here: its item hc-x is running here"
  refute_line --partial "no PR"
  # Of two items, only the one the queue reads done is dropped; the other's wording ("still open") too.
  mv "$HOME/.agent/queue/running/20261203-082908-hc-x.md" "$d/"
  sed 's/hc-x/hc-y/' "$d/20261203-082908-hc-x.md" > "$HOME/.agent/queue/running/20261203-082908-hc-y.md"
  jq -c '.sessions[0].blockers = ["4 file(s) not on the default branch, no PR", "its item hc-x is still open with every phase done or queued",
    "its item hc-y is running here"]' "$f" > "$f.new" && mv "$f.new" "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: work left here: its item hc-y is running here"
  refute_line --partial "hc-x"
  # A red item's watch-wait wording (watch_wait_text, ar-7901) is dropped the same way once its item reads done.
  jq -c '.sessions[0].blockers[1] = "its item hc-x waits until watch w reads OK, every phase done or queued"' "$f" > "$f.new" && mv "$f.new" "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: work left here: its item hc-y is running here"
  refute_line --partial "hc-x"
  # So is a failed item's wording (item_failed_text, ar-8417).
  jq -c '.sessions[0].blockers[1] = "its item hc-x failed: its PR o/r#5 closed without merging"' "$f" > "$f.new" && mv "$f.new" "$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: work left here: its item hc-y is running here"
  refute_line --partial "hc-x"
  rm "$HOME/.agent/queue/running/20261203-082908-hc-y.md"
  # NEGATIVE CONTROL: a reused branch name whose merged PR's head is not in HEAD is not this work's PR.
  git -C "$w" reset -q --hard HEAD~1 && git -C "$w" -c user.name=t -c user.email=t@t commit -q --allow-empty -m other
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: land it: 4 file(s) not on the default branch, no PR"
  # NEGATIVE CONTROL: a branch the refreshed store lists no PR for keeps the holder's no-PR blocker.
  printf 'feat/other\t11\tMERGED\tPASS\tabc\t-\t\n' > "$LEDGER_DIR/after_sync_fj.example_o_r.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 "keep: land it: 4 file(s) not on the default branch, no PR"
}

@test "close --self on a fleet worker: a submodule pin behind master is not unlanded work (ar-2445)" {
  rm -f "$SANDBOX/lease-held"
  bats_require_minimum_version 1.5.0
  export CLAUDE_CODE_SESSION_ID=sid-w FLEET_HOST=razer-laptop FLEET_STATE_FILE="$SANDBOX/state/state.json"
  mkdir -p "$SANDBOX/state"
  local f="$SANDBOX/state/state.json" now; now="$(date +%s)"
  worker_ssh
  holder_doc() { jq -nc --argjson t "$1" --argjson r "$2" '{generated_epoch: $t, sessions: [$r]}' > "$f"; }

  load '../../helpers/submodule'
  local sub="$HOME/.worktrees/sup/module"
  pinned_submodule "$HOME/.worktrees/sup"

  # The lease holder's row for this session in the submodule
  holder_doc "$now" '{"session_id":"sid-w","host":"razer-laptop","bucket":"WORKING","blockers":[],"cwd":"'"$sub"'"}'
  ss_script 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_output "now: quiet 0m, nothing to land"

  # Negative control: extra unlanded work in the submodule blocks close
  unpinned_commit "$sub"
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 1
  assert_line --index 0 --partial "keep: land it: 1 file(s) not on the default branch here since the lease holder last read"
}

@test "the lease holder pushes each worker the whole document from its side, as its state.json" {
  rm -f "$SANDBOX/lease-held"
  export FLEET_HOST=state FLEET_STATE_FILE="$SANDBOX/holder/state.json" XDG_STATE_HOME="$SANDBOX/worker-state"
  mkdir -p "$SANDBOX/holder" "$XDG_STATE_HOME/fleet"
  worker_ssh
  : > "$XDG_STATE_HOME/fleet/holder-state.json"
  jq -nc '{generated_epoch: 1000, host: "state", silent: [], sessions: [
    {session_id: "a", host: "razer-laptop", target: "razer-laptop@lab/a:1"},
    {session_id: "b", host: null, target: "hub/b:3"},
    {session_id: "c", host: "asus", target: "asus@lab/c:1"}]}' > "$FLEET_STATE_FILE"
  # Not the holder: nothing leaves.
  worker_state_push "$FLEET_STATE_FILE"
  [ ! -e "$SANDBOX/ssh.log" ]
  : > "$SANDBOX/lease-held"
  worker_state_push "$FLEET_STATE_FILE"
  local got="$XDG_STATE_HOME/fleet/state.json"
  # The worker's rows are local there, the holder's carry its name, a third machine's are as they were.
  assert_equal "$(jq -c '[.generated_epoch, .host, .written_by, [.sessions[] | [.session_id, .host, .target]]]' "$got")" \
    '[1000,"razer-laptop","state",[["a",null,"lab/a:1"],["b","state","state@hub/b:3"],["c","asus","asus@lab/c:1"]]]'
  [ ! -e "$got.tmp" ]
  [ ! -e "$XDG_STATE_HOME/fleet/holder-state.json" ]
  # A worker the pass could not read gets nothing.
  rm -f "$SANDBOX/ssh.log"
  jq -c '.silent = [{host: "razer-laptop", why: "x"}]' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.n" && mv "$FLEET_STATE_FILE.n" "$FLEET_STATE_FILE"
  worker_state_push "$FLEET_STATE_FILE"
  [ ! -e "$SANDBOX/ssh.log" ]
  # A view that comes out empty never replaces the worker's document.
  jq -c '.silent = []' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.n" && mv "$FLEET_STATE_FILE.n" "$FLEET_STATE_FILE"
  worker_view() { :; }
  worker_state_push "$FLEET_STATE_FILE"
  assert_equal "$(jq -r .written_by "$got")" state
  unset -f worker_view
  # A worker that does not answer is left as it was, and the pass goes on.
  printf '#!/usr/bin/env bash\nexit 255\n' > "$SANDBOX/bin/ssh"
  jq -c '.generated_epoch = 2000 | .silent = []' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.n" && mv "$FLEET_STATE_FILE.n" "$FLEET_STATE_FILE"
  run worker_state_push "$FLEET_STATE_FILE"
  assert_success
  assert_equal "$(jq -r .generated_epoch "$got")" 1000
}

@test "close --self collects only its own row, and no repo rows" {
  local since=$(( $(date +%s) - 3600 ))
  row() { printf '{"target":"lab/s1:%s","pane":"lab/%%%s","status":"idle","plan_mode":false,"session_id":"sid-%s","cwd":"%s","idle_since":%s,"context_tokens":5,"plan_file":""}' "$1" "$2" "$1" "$SANDBOX" "$since"; }
  printf '#!/usr/bin/env bash\necho %q\necho %q\n' "$(row 1 7)" "$(row 2 8)" > "$SANDBOX/bin/agent-panel"
  gh_script 'echo "[]"'
  chmod +x "$SANDBOX/bin/agent-panel"
  CACHE="$(mktemp -d)"
  run collect
  assert_success
  [ "$(cut -f3 <<<"$output" | grep -c '^sid-')" = 2 ]
  CLOSE_SELF=sid-2 run collect
  assert_success
  assert_equal "$(cut -f3 <<<"$output")" sid-2
  rm -rf "$CACHE"
}

@test "close --self reads its open job from live processes, not the asking call its transcript still holds open (ar-8415)" {
  # 2026-12-08 unity-core-playground-agent-24 ran `gh pr view ...; fleet-sessions close --self` in one call: the transcript
  # read that open call as a gate, handed_off refused the base-red owner that lands the PR, and the verdict read keep "land it".
  local since=$(( $(date +%s) - 3600 ))
  row() { printf '{"target":"lab/s1:%s","pane":"lab/%%%s","status":"busy","plan_mode":false,"session_id":"sid-%s","cwd":"%s","idle_since":%s,"context_tokens":5,"plan_file":"","open_job":"%s"}' "$1" "$2" "$1" "$SANDBOX" "$since" "${3:-gate}"; }
  printf '#!/usr/bin/env bash\necho %q\n' "$(row 2 8)" > "$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  gh_script 'echo "[]"'
  CACHE="$(mktemp -d)"
  CLOSE_SELF=sid-2 run collect
  assert_success
  assert_equal "$(cut -f57 <<<"$output")" none
  # Negative controls: any other pass keeps the transcript's class, and a subagent (no Bash call, so never the asking one) stays.
  run collect
  assert_success
  assert_equal "$(cut -f57 <<<"$output")" gate
  printf '#!/usr/bin/env bash\necho %q\n' "$(row 2 8 agent)" > "$SANDBOX/bin/agent-panel"
  CLOSE_SELF=sid-2 run collect
  assert_success
  assert_equal "$(cut -f57 <<<"$output")" agent
  rm -rf "$CACHE"
}

# ar-646 (why: FLEET_ROW_SHARDS). Rows sid-1 and sid-2 meet on a fifo as their row starts: each open blocks until
# the other side's, so they meet only when two rows are built at once (no sleep; timeout bounds the serial case).
@test "a pass builds its rows in FLEET_ROW_SHARDS shards at once, in the panel's order, each blind row its own (ar-646)" {
  local since=$(( $(date +%s) - 3600 )) i
  row() { printf '{"target":"lab/s%s:1","pane":"lab/%%%s","status":"idle","plan_mode":false,"session_id":"sid-%s","cwd":"%s","idle_since":%s,"context_tokens":5,"plan_file":""}' "$1" "$1" "$1" "$SANDBOX" "$since"; }
  for i in 1 2 3 4 5 6; do row "$i"; echo; done > "$SANDBOX/panel.jsonl"
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/panel.jsonl" > "$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  gh_script 'echo "[]"'
  mkfifo "$SANDBOX/meet"; : > "$SANDBOX/met"
  eval "orig_$(declare -f collect_fields)"
  collect_fields() {
    orig_collect_fields
    case "$sid" in
      sid-1) timeout "$MEET_SECS" bash -c 'read -r _ < "$1"' _ "$SANDBOX/meet" && echo met >> "$SANDBOX/met" ;;
      sid-2) timeout "$MEET_SECS" bash -c 'echo go > "$1"' _ "$SANDBOX/meet" && echo met >> "$SANDBOX/met" ;;
      sid-5) blind_row ;;
    esac
  }
  CACHE="$(mktemp -d)"
  MEET_SECS=20 FLEET_ROW_SHARDS=3 run collect
  assert_success
  assert_equal "$(cut -f3 <<<"$output" | paste -sd' ')" "sid-1 sid-2 sid-3 sid-4 sid-5 sid-6"
  assert_equal "$(wc -l < "$SANDBOX/met")" 2
  assert_equal "$(grep '^sid-' "$CACHE/blind" | paste -sd' ')" sid-5
  # The negative control: one shard builds sid-1 alone, so it never meets sid-2.
  rm -rf "$CACHE"; : > "$SANDBOX/met"; CACHE="$(mktemp -d)"
  MEET_SECS=2 FLEET_ROW_SHARDS=1 run collect
  assert_success
  assert_equal "$(cut -f3 <<<"$output" | paste -sd' ')" "sid-1 sid-2 sid-3 sid-4 sid-5 sid-6"
  assert_equal "$(wc -l < "$SANDBOX/met")" 0
  rm -rf "$CACHE"
}

@test "pass_fill fills a pass cache once while shards miss it at once, and its file is whole when seen (ar-646)" {
  CACHE="$(mktemp -d)"
  fill() { echo x >> "$CACHE/fills"; printf 'a\n'; printf 'b\n'; }
  local i
  for i in 1 2 3 4 5 6 7 8; do { pass_fill "$CACHE/f" fill; cat "$CACHE/f" > "$CACHE/read.$i"; } & done
  wait
  assert_equal "$(wc -l < "$CACHE/fills")" 1
  for i in 1 2 3 4 5 6 7 8; do assert_equal "$(paste -sd, "$CACHE/read.$i")" a,b; done
  # A command that fails part way leaves the file empty, and still marks the fill done, so a failed read is not
  # retried by every row.
  pass_fill "$CACHE/g" sh -c 'echo partial; exit 1'
  [ -e "$CACHE/g" ]
  [ ! -s "$CACHE/g" ]
  rm -rf "$CACHE"
}

@test "close verdict: pct from the checklist, null without one, and no verdict on a repo row" {
  [ "$(jq -c --argjson idle_close 60 --argjson chat_close_h 24 \
       '{bucket: "DONE", phases_done: 2, phases_total: 3} | '"$CLOSE_JQ"' | .pct' <<<null)" = 66 ]
  [ "$(jq -c --argjson idle_close 60 --argjson chat_close_h 24 \
       '{bucket: "DONE"} | '"$CLOSE_JQ"' | .pct' <<<null)" = null ]
  [ "$(jq -c --argjson idle_close 60 --argjson chat_close_h 24 \
       '{bucket: "NIGHTLY"} | '"$CLOSE_JQ"' | .close' <<<null)" = null ]
  run json_rows < <(age_row 45)
  assert_success
  [ "$(jq -r '.close.verdict' <<<"$output")" != null ]
}

@test "close: lists the state document by verdict, close-now first, oldest quiet first" {
  export FLEET_STATE_FILE="$SANDBOX/state.json"
  STATE_FILE="$FLEET_STATE_FILE"
  jq -n --argjson t "$(date +%s)" '{generated_epoch: $t, sessions: [
    {target: "lab/a:1", bucket: "WORKING", idle_min: 1, close: {verdict: "keep", why: "working"}},
    {target: "lab/b:1", bucket: "DONE", idle_min: 30, phases_done: 1, phases_total: 2, pct: 50, close: {verdict: "now", why: "w1"}},
    {target: "lab/c:1", bucket: "DONE", idle_min: 90, close: {verdict: "now", why: "w2"}},
    {target: "hub/hub:4", bucket: "WORKING", labels: ["shepherd"], close: {verdict: "keep", why: "working"}},
    {target: "lab/d:1", bucket: "LANDED", idle_min: 5, close: {verdict: "after", why: "w3"}}]}' > "$STATE_FILE"
  run close_view
  assert_success
  assert_line --index 0 "now 2, after 1, keep 1"
  [[ "${lines[1]}" == "now"*"c:1"*"w2" ]]
  [[ "${lines[2]}" == "now"*"b:1"*"1/2 50%"*"w1" ]]
  [[ "${lines[3]}" == "after"*"d:1"* ]]
  [[ "${lines[4]}" == "keep"*"a:1"* ]]
  [ "${#lines[@]}" = 5 ]
  run close_view --json
  [ "$(jq -sr 'map(.target) | join(" ")' <<<"$output")" = "lab/c:1 lab/b:1 lab/d:1 lab/a:1" ]
}

@test "close: the stale age is FLEET_STATE_STALE_SECS in state.conf, a conf without it reads stale and says so" {
  bats_require_minimum_version 1.5.0
  export FLEET_STATE_FILE="$SANDBOX/state.json"
  STATE_FILE="$FLEET_STATE_FILE"
  # the shipped conf: 4m old is fresh, 6m old is named
  jq -n --argjson t "$(( $(date +%s) - 240 ))" '{generated_epoch: $t, sessions: [{target: "lab/a:1", bucket: "DONE", idle_min: 1, close: {verdict: "now"}}]}' > "$STATE_FILE"
  run --separate-stderr close_view
  [[ "$stderr" != *"is fleet-state.timer running"* ]]
  jq -n --argjson t "$(( $(date +%s) - 360 ))" '{generated_epoch: $t, sessions: [{target: "lab/a:1", bucket: "DONE", idle_min: 1, close: {verdict: "now"}}]}' > "$STATE_FILE"
  run --separate-stderr close_view
  [[ "$stderr" == *"the state document is 6m old: is fleet-state.timer running?"* ]]
  # the number is the conf's: 600 makes 6m fresh
  printf 'FLEET_STATE_STALE_SECS=600\n' > "$SANDBOX/state.conf"
  FLEET_STATE_CONF="$SANDBOX/state.conf" run --separate-stderr close_view
  [[ "$stderr" != *"is fleet-state.timer running"* ]]
  # NEGATIVE CONTROL: no number in the conf reads stale and names the file, never a default
  printf '# nothing\n' > "$SANDBOX/state.conf"
  FLEET_STATE_CONF="$SANDBOX/state.conf" run --separate-stderr close_view
  [[ "$stderr" == *"FLEET_STATE_STALE_SECS is not set to a number in $SANDBOX/state.conf"* ]]
  [[ "$stderr" == *"is fleet-state.timer running?"* ]]
  # even a document written this second
  jq -n --argjson t "$(date +%s)" '{generated_epoch: $t, sessions: [{target: "lab/a:1", bucket: "DONE", idle_min: 1, close: {verdict: "now"}}]}' > "$STATE_FILE"
  FLEET_STATE_CONF="$SANDBOX/state.conf" run --separate-stderr close_view
  [[ "$stderr" == *"is fleet-state.timer running?"* ]]
}

@test "close: a stale document or one without verdicts is named on stderr" {
  bats_require_minimum_version 1.5.0
  export FLEET_STATE_FILE="$SANDBOX/state.json"
  STATE_FILE="$FLEET_STATE_FILE"
  jq -n '{generated_epoch: 1, sessions: [{target: "lab/a:1", bucket: "DONE", idle_min: 1}]}' > "$STATE_FILE"
  run --separate-stderr close_view
  assert_success
  [[ "$stderr" == *"m old: is fleet-state.timer running?"* ]]
  [[ "$stderr" == *"1 session(s) carry no verdict"* ]]
  assert_line --index 0 "now 0, after 0, keep 0"
}

@test "bare fleet-sessions renders the state document: age first, buckets in order, rows by target, no pass" {
  bats_require_minimum_version 1.5.0
  export FLEET_STATE_FILE="$SANDBOX/state.json"
  list_doc 125 > "$FLEET_STATE_FILE"
  # a pass would read agent-panel, which this sandbox lacks: the view must not start one
  printf '#!/usr/bin/env bash\necho pass-ran >&2; exit 9\n' > "$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  AGENT_PANEL="$SANDBOX/bin/agent-panel" run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions"
  assert_success
  [ -z "$stderr" ]
  assert_line --index 0 --regexp '^state document 2m old.*--fresh'
  assert_line --index 1 NIGHTLY
  assert_line --index 2 --regexp '^  dots +- +- +0m  main CI red$'
  assert_line --index 3 NEEDS
  assert_line --index 4 --regexp '^  n1:2 +feat/c +- +40m  1 pending ask\(s\)$'
  assert_line --index 5 WORKING
  assert_line --index 6 --regexp '^  w1:1 +feat/a +12 +1m  idle 1m  \(nudged\)  \[dispatch: run\]  \[labels: stay\]$'
  assert_line --index 7 --regexp '^  w2:1 +feat/b +- +3m  busy$'
  [ "${#lines[@]}" = 8 ]
}

@test "bare fleet-sessions on a stale or missing document exits 1 naming --fresh and the timer, and runs no pass" {
  bats_require_minimum_version 1.5.0
  export FLEET_STATE_FILE="$SANDBOX/state.json"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions"
  assert_failure 1
  [[ "$stderr" == *"no state document"*"--fresh"*"fleet-state.timer"* ]]
  list_doc 400 > "$FLEET_STATE_FILE"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions"
  assert_failure 1
  [[ "$stderr" == *"is 6m old"*"--fresh"*"fleet-state.timer"* ]]
  [ -z "$output" ]
}

@test "bare fleet-sessions on a worker reads the document the lease holder pushed" {
  bats_require_minimum_version 1.5.0
  export FLEET_STATE_FILE="$SANDBOX/state/state.json"
  mkdir -p "$SANDBOX/state"
  rm -f "$SANDBOX/lease-held"
  list_doc 30 | jq '.sessions |= map(select(.target == "lab/w2:1")) | .main = [] | .written_by = "cachyos"' > "$FLEET_STATE_FILE"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions"
  assert_success
  assert_line --index 0 --regexp "^state document 0m old \(pushed by the lease holder\)"
  assert_line --index 1 WORKING
  [ "${#lines[@]}" = 3 ]
}

@test "bare fleet-sessions: a worker with no pushed rows says so, a backslash and an old main row print as they are, --help lists the usage" {
  bats_require_minimum_version 1.5.0
  export FLEET_STATE_FILE="$SANDBOX/state/state.json"
  mkdir -p "$SANDBOX/state"
  rm -f "$SANDBOX/lease-held"
  export FLEET_HOST=razer-laptop
  worker_ssh
  # no pushed document, but on the roster: a worker, told to wait for the holder and not to run --fresh
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions"
  assert_failure 1
  [[ "$stderr" == *"no state document"*"lease holder"* ]]
  [[ "$stderr" != *'run `fleet-sessions --fresh`'* ]]
  # a backslash is kept once, and a main row without `fact` is still a NIGHTLY row
  : > "$SANDBOX/lease-held"
  unset FLEET_INVENTORY
  jq -n --argjson t "$(date +%s)" '{generated_epoch: $t, main: [{repo: "o/dots", reason: "red"}],
    sessions: [{target: "lab/a:1", bucket: "WORKING", branch: "b", pr: "-", idle_min: 1, reason: "C:\\x"}]}' > "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-sessions"
  assert_success
  assert_line --index 1 NIGHTLY
  assert_line --index 2 --regexp '^  dots +- +- +0m  red$'
  assert_line --index 4 --regexp '^  a:1 +b +- +1m  C:\\x$'
  # a document that is not one names the file and --fresh, not a bash error
  printf '{"sessions": ' > "$FLEET_STATE_FILE"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions"
  assert_failure 1
  [[ "$stderr" == *"is not a state document"*"--fresh"* ]]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --help
  assert_success
  assert_output --partial 'fleet-sessions --fresh'
  assert_output --partial 'fleet-sessions stages'
}

@test "a turn that ended on an API Error at an idle prompt is STALLED, not WORKING (ar-2143)" {
  landed_fixture
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl"
  api_error_transcript "$SANDBOX/t.jsonl"
  # idle 5m is under FLEET_IDLE_MIN, so before this the row read WORKING idle 5m
  PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'turn ended on API Error 403' ]
  [ "$(jq -r .fact <<<"$output")" = 'STALLED turn ended on API Error 403 @feat/x at 2026-11-13T09:51' ]
  # Negative controls: a later message (the nudge worked), just stopped (under the grace), a busy
  # row, and prose that quotes the text without the CLI's marker.
  api_error_transcript "$SANDBOX/t.jsonl" after
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  api_error_transcript "$SANDBOX/t.jsonl"
  PANEL_IDLE_S=60 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  PANEL_STATUS=busy PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'busy' ]
  # a background subagent running: its result wakes the session
  PANEL_JOB=agent PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  # an error line with no code (a usage limit) is the limit watch's, not this row's
  sed 's/API Error: 403/Usage limit reached/' "$SANDBOX/t.jsonl" > "$SANDBOX/t2.jsonl"
  PANEL_TRANSCRIPT="$SANDBOX/t2.jsonl" PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
  sed -i 's/"isApiErrorMessage":true,//' "$SANDBOX/t.jsonl"
  PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
}

@test "a fleet worker's session that ended on an API Error reads it from the worker's transcript, not 'clean, nothing on the branch' (ar-8599)" {
  landed_fixture
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl"
  api_error_transcript "$SANDBOX/t.jsonl"
  # no PR, a clean tree, nothing ahead and idle: the row hp-victus dotfiles-agent-7 filed as clean (2026-12-09)
  : > "$LEDGER_DIR/prs.tsv"
  PANEL_IDLE_S=3600 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  worker_ssh
  # its running item joins the worker's row by session id (ar-5878), so the row reads "its item is running here", not CHAT
  queue_item running lab:s1
  sed -i '/^---$/i sessions: sid-9' "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  # the worker row carries `end`: the workstation cannot read a transcript that lives on the worker
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r 'select(.host == "razer-laptop") | .bucket' <<<"$output")" = STALLED ]
  [ "$(jq -r 'select(.host == "razer-laptop") | .reason' <<<"$output")" = 'turn ended on API Error 403' ]
  [ "$(jq -r 'select(.host == "razer-laptop") | .fact' <<<"$output")" = 'STALLED turn ended on API Error 403 at 2026-11-13T09:51' ]
  # negative controls: a later message (the nudge worked), and a last line that is not the CLI's error marker
  api_error_transcript "$SANDBOX/t.jsonl" after
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.host == "razer-laptop") | .reason' <<<"$output")" != 'turn ended on API Error 403' ]
  api_error_transcript "$SANDBOX/t.jsonl"
  sed -i 's/"isApiErrorMessage":true,//' "$SANDBOX/t.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r 'select(.host == "razer-laptop") | .reason' <<<"$output")" != 'turn ended on API Error 403' ]
}

@test "a local session at a clean, idle branch whose transcript ended on an API Error is STALLED on it too (ar-8599)" {
  landed_fixture
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl"
  api_error_transcript "$SANDBOX/t.jsonl"
  : > "$LEDGER_DIR/prs.tsv"
  PANEL_IDLE_S=3600 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .reason <<<"$output")" = 'turn ended on API Error 403' ]
  sed -i 's/"isApiErrorMessage":true,//' "$SANDBOX/t.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" != 'turn ended on API Error 403' ]
}

@test "a second API Error at a later minute is a new fact, and a finished session is left to DONE (ar-2143)" {
  landed_fixture
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl"
  api_error_transcript "$SANDBOX/t.jsonl"
  sed -i 's/09:51:03/10:12:03/' "$SANDBOX/t.jsonl"
  PANEL_IDLE_S=300 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .fact <<<"$output")" = 'STALLED turn ended on API Error 403 @feat/x at 2026-11-13T10:12' ]
  # every phase ticked and the PR merged: finished, so not this row's
  phases_plan '- [x] Phase 1: fleet-sessions (#875)'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = WORKING ]
}

@test "watch_wait_text: a held own red item whose watch reads TRIP or ERROR waits on its watch; OK, exempt, no PR or not red keeps the close reason (ar-7901)" {
  export SENTINEL_STATE="$SANDBOX/watch-state"; mkdir -p "$SENTINEL_STATE"; echo TRIP > "$SENTINEL_STATE/queue-age.state"
  watch_route_owned() { return 1; }; watch_quarantine() { return 1; }
  q_items() { jq -nc --arg s "$1" '{state: "running", slug: $s, pr: (if $s == "nopr" then "" else "o/r#1" end),
    tags: (if $s == "plain" then "fix" else "red watch" end), title: "check(watch): queue-age tripped since 2026-12-06"}'; }
  held() { printf 'its item %s is still open with every phase done or queued' "$1"; }
  run watch_wait_text own:ar-1,plain,nopr "$(held ar-1); $(held plain); $(held nopr)"
  assert_output "its item ar-1 waits until watch queue-age reads OK, every phase done or queued; $(held plain); $(held nopr)"
  run watch_wait_text own:ar-1 "STALLED PR #1 merged, $(held ar-1)"
  assert_output "STALLED PR #1 merged, its item ar-1 waits until watch queue-age reads OK, every phase done or queued"
  # Not its own item: nothing to read.
  run watch_wait_text moved:ar-1 "$(held ar-1)"
  assert_output "$(held ar-1)"
  # A probe that errors refuses the close too (watch_probe), so ERROR waits like TRIP.
  echo ERROR > "$SENTINEL_STATE/queue-age.state"
  run watch_wait_text own:ar-1 "$(held ar-1)"
  assert_output "its item ar-1 waits until watch queue-age reads OK, every phase done or queued"
  # A watch routed to alert or owned: closes ok while it trips, so it keeps the close reason.
  watch_route_owned() { echo alert; }
  run watch_wait_text own:ar-1 "$(held ar-1)"
  assert_output "$(held ar-1)"
  watch_route_owned() { return 1; }
  # Negative control: the watch reads OK, so the item closes as any other.
  echo OK > "$SENTINEL_STATE/queue-age.state"
  run watch_wait_text own:ar-1 "$(held ar-1)"
  assert_output "$(held ar-1)"
}

@test "item_failed_text: a held own item whose recorded PR closed unmerged reads failed, never closed done (ar-8417)" {
  # 2026-12-08: dotfiles-agent-49's land item ask-ktwlyo-2026-12-08-answered-take-all read STALLED "every phase done
  # or queued" with its PR #5233 closed unmerged, and close_items_sample could move it done ok.
  CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  printf 'agent-49\t5233\tCLOSED\tPASS\tabc\t-\t\nold\t5100\tMERGED\tPASS\tdef\t-\t\nopen\t5300\tOPEN\tPASS\tghi\t-\t\n' > "$LEDGER_DIR/prs.tsv"
  local s=ask-ktwlyo-2026-12-08-answered-take-all
  local q="{\"slug\":\"$s\",\"state\":\"running\",\"sessions\":\"sidA\",\"pr\":\"o/r#5233\"}
{\"slug\":\"train\",\"state\":\"running\",\"sessions\":\"sidA\",\"pr\":\"o/r#5233 o/r#5100\"}
{\"slug\":\"open\",\"state\":\"running\",\"sessions\":\"sidA\",\"open_pr\":\"o/r#5300\"}
{\"slug\":\"nopr\",\"state\":\"running\",\"sessions\":\"sidA\"}
{\"slug\":\"fresh\",\"state\":\"running\",\"sessions\":\"sidA\",\"pr\":\"o/r#5233\",\"open_pr\":\"o/r#5400\"}
{\"slug\":\"gone\",\"state\":\"done\",\"sessions\":\"sidA\",\"pr\":\"o/r#5233\"}"
  held() { printf 'its item %s is still open with every phase done or queued' "$1"; }
  run item_closed_pr "$q" "$s"
  assert_output 'o/r#5233'
  run item_failed_text "own:$s" "$q" "STALLED clean, nothing on the branch, all 1 phases done, $(held "$s")"
  assert_output "STALLED clean, nothing on the branch, all 1 phases done, its item $s failed: its PR o/r#5233 closed without merging"
  # The close verdict keeps it as work left here: no items, so close_items_sample never moves it done.
  run verdict "{bucket: \"STALLED\", finished: false, blockers: [\"its item $s failed: its PR o/r#5233 closed without merging\"]}"
  assert_output "keep: work left here: its item $s failed: its PR o/r#5233 closed without merging"
  run jq -nc --argjson idle_close 60 --argjson chat_close_h 24 '{bucket: "STALLED", idle_min: 90, age_min: 300, finished: false,
    blockers: ["its item s failed: its PR o/r#5233 closed without merging"]} | '"$CLOSE_JQ"' | .close.items // []'
  assert_output '[]'
  # Negative control: the held reason alone is the only-item step, whose items close_items_sample moves done.
  run jq -nc --argjson idle_close 60 --argjson chat_close_h 24 '{bucket: "STALLED", idle_min: 90, age_min: 300, finished: false,
    blockers: ["its item s is still open with every phase done or queued"]} | '"$CLOSE_JQ"' | .close.items // []'
  assert_output '["s"]'
  # Negative controls: replaced by a merged PR (a train), an open PR, no PR, a recorded PR the store does not list yet,
  # a done item, and a store that cannot answer.
  for x in train open nopr fresh gone; do
    run item_failed_text "own:$x" "$q" "$(held "$x")"
    assert_output "$(held "$x")"
  done
  rm -rf "$CACHE"; mkdir -p "$CACHE"; touch "$LEDGER_DIR/PRS_FAIL"
  run item_failed_text "own:$s" "$q" "$(held "$s")"
  assert_output "$(held "$s")"
}
