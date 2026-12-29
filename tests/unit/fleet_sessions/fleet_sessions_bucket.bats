#!/usr/bin/env bats
# fleet-sessions bucket (src/sessions/bucket.rs): end-to-end rows and the close verdict that reads the bucket and its blockers.
# The classifier itself (session_bucket, work_blockers, session_finished from facts alone) is pinned in Rust:
# src/sessions/bucket.rs tests and src/sessions/bucket/classifier_tests.rs, the same for every fleet_sessions_*.bats (ar-11827).
# The close verdict's steps are pinned in src/sessions/close.rs tests, named as the cases they replaced (ar-11838); what stays here is the command line.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.
# shard-seconds: 63 (share of fleet_sessions.bats and fleet_sessions_part2.bats, 313.1 s and 150.7 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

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
  # the state document carries the mark, which takes the session out of the live count (fleet_dispatch_run_part2.bats)
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$S" --write
  assert_success
  [ "$(jq -r '.sessions[] | select(.session_id == "sid-9") | .takeover_paged' "$SANDBOX/state.json")" = true ]
  # a later fact (a file the session edited left dirty; outside ~/.worktrees only edited files count) is not the one
  # paged: the mark drops
  echo draft > "$SANDBOX/wt/f"
  panel "$SANDBOX/wt" "" "[\"$SANDBOX/wt/f\"]"
  run "$S" --json
  [ "$(jq -r .fact <<<"$output")" != "$fact" ]
  [ "$(jq -r .takeover_paged <<<"$output")" = false ]
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$S" --write
  assert_success
  [ "$(jq -r '.sessions[] | select(.session_id == "sid-9") | .takeover_paged' "$SANDBOX/state.json")" = false ]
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
  "$S" store mark-close -- sid-9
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

  # the name is reused for an hour across passes: gh is not asked again (the budget ran out on these)
  gh_script 'case "$1" in repo) exit 1 ;; api) echo "[]" ;; esac'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = "clean, nothing on the branch, no plan file, no queue item: the human's conversation" ]

  # gh unreachable once the name is stale: the symref decides, stale or not
  touch -d '2 hours ago' "${MAIN_CACHE:-$HOME/.cache/fleet}"/base_*
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = '3 file(s) not on the default branch, no PR' ]
  # the fallback is not kept: the cache still holds the name GitHub gave
  [ "$(cat "${MAIN_CACHE:-$HOME/.cache/fleet}"/base_*)" = origin/develop ]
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
  mkdir -p "$sub" "$HOME/.worktrees"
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
  # The close read through edited_work_blockers: stops.rs edited_work_skips_a_foreign_submodule_pin_but_not_an_edit_beside_or_inside_it
}

@test "close verdict: a stay or chat label is released once the row is DONE with no ask open (ar-8242, ar-8545)" {
  # The label steps are close.rs a_stay_or_chat_label_is_released_once_the_row_is_done_with_no_ask_open; this is
  # the command line's proof: with no FLEET_* env at all, close --judge reads its own conf and a DONE label closes (ar-8545).
  [[ "$(jq -nc '{bucket: "DONE", idle_min: 90, age_min: 300, own_asks: 0, blockers: [], labels: ["stay"]}' |
    fs close --judge | jq -r .close.verdict)" == now ]]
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
  # Every fleet-assess run is logged: a pass asks it for the heavy panes, the tick's row does not.
  printf '#!/usr/bin/env bash\necho run >> %q\n' "$SANDBOX/assess.calls" > "$SANDBOX/bin/fleet-assess"
  chmod +x "$SANDBOX/bin/fleet-assess"
  tick_doc "$now" '{"session_id":"sid-h","bucket":"DONE","idle_min":0,"blockers":[]}'
  run "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_success
  assert_output "now: quiet 0m, nothing to land"
  [ ! -e "$SANDBOX/assess.calls" ]
  # NEGATIVE CONTROL: a tick row that keeps it is not the answer: the fresh collect is, and this
  # sandbox's pass has no such session.
  tick_doc "$now" '{"session_id":"sid-h","bucket":"WORKING","blockers":["PR #9 open"]}'
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" close --self
  assert_failure 2
  [[ "$stderr" == *"no live session sid-h"* ]]
  [ -s "$SANDBOX/assess.calls" ]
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
  "$REPO_ROOT/.local/bin/fleet-sessions" store publish --state "$FLEET_STATE_FILE"
  [ ! -e "$SANDBOX/ssh.log" ]
  : > "$SANDBOX/lease-held"
  "$REPO_ROOT/.local/bin/fleet-sessions" store publish --state "$FLEET_STATE_FILE"
  local got="$XDG_STATE_HOME/fleet/state.json"
  # The worker's rows are local there, the holder's carry its name, a third machine's are as they were.
  assert_equal "$(jq -c '[.generated_epoch, .host, .written_by, [.sessions[] | [.session_id, .host, .target]]]' "$got")" \
    '[1000,"razer-laptop","state",[["a",null,"lab/a:1"],["b","state","state@hub/b:3"],["c","asus","asus@lab/c:1"]]]'
  [ ! -e "$got.tmp" ]
  [ ! -e "$XDG_STATE_HOME/fleet/holder-state.json" ]
  # A worker the pass could not read gets nothing.
  rm -f "$SANDBOX/ssh.log"
  jq -c '.silent = [{host: "razer-laptop", why: "x"}]' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.n" && mv "$FLEET_STATE_FILE.n" "$FLEET_STATE_FILE"
  "$REPO_ROOT/.local/bin/fleet-sessions" store publish --state "$FLEET_STATE_FILE"
  [ ! -e "$SANDBOX/ssh.log" ]
  # A view that comes out empty never replaces the worker's document: one with no session list has no view.
  jq -c '.silent = [] | del(.sessions)' "$FLEET_STATE_FILE" > "$SANDBOX/no-view.json"
  "$REPO_ROOT/.local/bin/fleet-sessions" store publish --state "$SANDBOX/no-view.json"
  assert_equal "$(jq -r .generated_epoch "$got")" 1000
  assert_equal "$(jq -c '.sessions | length' "$got")" 3
  # A worker that does not answer is left as it was, and the pass goes on.
  printf '#!/usr/bin/env bash\nexit 255\n' > "$SANDBOX/bin/ssh"
  jq -c '.generated_epoch = 2000 | .silent = []' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.n" && mv "$FLEET_STATE_FILE.n" "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-sessions" store publish --state "$FLEET_STATE_FILE"
  assert_success
  assert_equal "$(jq -r .generated_epoch "$got")" 1000
}

@test "close --self collects only its own row, and no repo rows" {
  local since=$(( $(date +%s) - 3600 ))
  row() { printf '{"target":"lab/s1:%s","pane":"lab/%%%s","status":"idle","plan_mode":false,"session_id":"sid-%s","cwd":"%s","idle_since":%s,"context_tokens":5,"plan_file":""}' "$1" "$2" "$1" "$SANDBOX" "$since"; }
  printf '#!/usr/bin/env bash\necho %q\necho %q\n' "$(row 1 7)" "$(row 2 8)" > "$SANDBOX/bin/agent-panel"
  gh_script 'echo "[]"'
  chmod +x "$SANDBOX/bin/agent-panel"
  bats_require_minimum_version 1.5.0
  run --separate-stderr rows
  assert_success
  [ "$(cut -f3 <<<"$output" | grep -c '^sid-')" = 2 ]
  CLOSE_SELF=sid-2 run --separate-stderr rows
  assert_success
  assert_equal "$(cut -f3 <<<"$output")" sid-2
}

@test "close --self reads its open job from live processes, not the asking call its transcript still holds open (ar-8415)" {
  # 2026-12-08 unity-core-playground-agent-24 ran `gh pr view ...; fleet-sessions close --self` in one call: the transcript
  # read that open call as a gate, handed_off refused the base-red owner that lands the PR, and the verdict read keep "land it".
  local since=$(( $(date +%s) - 3600 ))
  row() { printf '{"target":"lab/s1:%s","pane":"lab/%%%s","status":"busy","plan_mode":false,"session_id":"sid-%s","cwd":"%s","idle_since":%s,"context_tokens":5,"plan_file":"","open_job":"%s"}' "$1" "$2" "$1" "$SANDBOX" "$since" "${3:-gate}"; }
  printf '#!/usr/bin/env bash\necho %q\n' "$(row 2 8)" > "$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  gh_script 'echo "[]"'
  bats_require_minimum_version 1.5.0
  CLOSE_SELF=sid-2 run --separate-stderr rows
  assert_success
  assert_equal "$(cut -f57 <<<"$output")" none
  # Negative controls: any other pass keeps the transcript's class, and a subagent (no Bash call, so never the asking one) stays.
  run --separate-stderr rows
  assert_success
  assert_equal "$(cut -f57 <<<"$output")" gate
  printf '#!/usr/bin/env bash\necho %q\n' "$(row 2 8 agent)" > "$SANDBOX/bin/agent-panel"
  CLOSE_SELF=sid-2 run --separate-stderr rows
  assert_success
  assert_equal "$(cut -f57 <<<"$output")" agent
}

@test "close: the stale age is FLEET_STATE_STALE_SECS in state.conf, a conf without it reads stale and says so" {
  bats_require_minimum_version 1.5.0
  export FLEET_STATE_FILE="$SANDBOX/state.json"
  # the shipped conf: 4m old is fresh, 6m old is named
  jq -n --argjson t "$(( $(date +%s) - 240 ))" '{generated_epoch: $t, sessions: [{target: "lab/a:1", bucket: "DONE", idle_min: 1, close: {verdict: "now"}}]}' > "$FLEET_STATE_FILE"
  run --separate-stderr close_view
  [[ "$stderr" != *"is fleet-state.timer running"* ]]
  jq -n --argjson t "$(( $(date +%s) - 360 ))" '{generated_epoch: $t, sessions: [{target: "lab/a:1", bucket: "DONE", idle_min: 1, close: {verdict: "now"}}]}' > "$FLEET_STATE_FILE"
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
  jq -n --argjson t "$(date +%s)" '{generated_epoch: $t, sessions: [{target: "lab/a:1", bucket: "DONE", idle_min: 1, close: {verdict: "now"}}]}' > "$FLEET_STATE_FILE"
  FLEET_STATE_CONF="$SANDBOX/state.conf" run --separate-stderr close_view
  [[ "$stderr" == *"is fleet-state.timer running?"* ]]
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

