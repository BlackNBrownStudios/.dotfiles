#!/usr/bin/env bats
# fleet-sessions state, the command-line half (src/sessions/driver/, tick.rs, views.rs, shepherd/marks.rs): tick and --write as processes (lease, signals, timeouts,
# the dispatch wake, a failing source), the label and explain verbs, and --help. The logic under them is tested in Rust beside its code.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.

load 'common'

# live_count <state document> -- its live sessions, as fleet-dispatch's run units count them.
live_count() { "$REPO_ROOT/.local/bin/fleet-dispatch" store live-counts --file "$1" | jq .live; }

@test "end to end: a row with an empty field keeps every later field in its slot (ar-1500)" {
  # 2026-11-10 fleet-bench: jq "string (\"-\") cannot be parsed as a number". read collapses an empty
  # tab field, so a park ledger with no cwd shifted plan_file's "-" into context_tokens and
  # the pass's row reader died, taking every row of that pass with it.
  landed_fixture
  printf '#!/usr/bin/env bash\n' > "$SANDBOX/bin/agent-panel"
  mkdir -p "$HOME/.agent/parked"
  printf '%s\n' session=s2 server=lab target=lab/s2:3 pane=%9 direct=0 pid=1 session_id=sid-2 \
    cwd= from= status=shell why=park "parked=$(( $(date +%s) - 1800 ))" 'resume=claude --resume sid-2' \
    > "$HOME/.agent/parked/s2"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = PARKED ]
  [ "$(jq -r .session_id <<<"$output")" = sid-2 ]
  [ "$(jq -r .idle_min <<<"$output")" = 30 ]
  [ "$(jq -r .context_tokens <<<"$output")" = 0 ]
  # a live panel row whose numbers are empty strings and whose cwd is empty reads the same way
  rm "$HOME/.agent/parked/s2"
  printf '#!/usr/bin/env bash\necho %q\n' \
    '{"target":"lab/s3:1","pane":"lab/%4","status":"idle","plan_mode":false,"session_id":"sid-3","cwd":"","idle_since":"","context_tokens":"","plan_file":""}' \
    > "$SANDBOX/bin/agent-panel"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .session_id <<<"$output")" = sid-3 ]
  [ "$(jq -r .pane <<<"$output")" = %4 ]
  [ "$(jq -r .context_tokens <<<"$output")" = 0 ]
  [ "$(jq -r .plan_file <<<"$output")" = - ]
}

@test "label adds, removes and prints a session's labels, by target, tmux session or self" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" label s1:1 +manual
  assert_output manual
  run "$REPO_ROOT/.local/bin/fleet-sessions" label s1 +quality:simplifying
  assert_output manual,quality:simplifying
  CLAUDE_CODE_SESSION_ID=sid-9 run "$REPO_ROOT/.local/bin/fleet-sessions" label self -manual
  assert_output quality:simplifying
  # manual is the human's: a session cannot add it to itself, and is pointed at stay (ar-4124)
  CLAUDE_CODE_SESSION_ID=sid-9 run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" label self +manual
  assert_failure 2
  [[ "$stderr" == *"takes +stay"* ]]
  CLAUDE_CODE_SESSION_ID=sid-9 run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" label self ^manual
  assert_failure 2
  CLAUDE_CODE_SESSION_ID=sid-9 run "$REPO_ROOT/.local/bin/fleet-sessions" label self +stay
  assert_output quality:simplifying,stay
  CLAUDE_CODE_SESSION_ID=sid-9 run "$REPO_ROOT/.local/bin/fleet-sessions" label self -stay
  assert_output quality:simplifying
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c .labels <<<"$output")" = '["quality:simplifying"]' ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" label lab/s1:1 -quality:simplifying
  [ "$output" = - ]
  [ ! -e "$FLEET_SHEPHERD_DIR/labels/sid-9" ]
}

@test "label ^name flips a label, and a change lands on the session's tmux window" {
  landed_fixture
  export FLEET_STATE_FILE="$SANDBOX/state.json"
  echo '{"sessions":[{"session_id":"sid-9","target":"lab/s1:1","bucket":"WORKING","labels":[]}]}' > "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-sessions" label s1:1 ^manual
  assert_output manual
  grep -qxF "tmux -L lab set-option -wq -t =s1:1 @fleet_labels manual" "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-sessions" label s1:1 ^manual
  [ "$output" = - ]
  grep -qxF "tmux -L lab set-option -wqu -t =s1:1 @fleet_labels" "$NOTES_FIXTURE/calls.log"
  [ ! -e "$FLEET_SHEPHERD_DIR/labels/sid-9" ]
}

@test "end to end: tick writes the state document and logs a change once, on the next tick" {
  landed_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  assert_output ''
  [ "$(jq -r '.sessions[0].bucket' "$doc")" = LANDED ]
  [ "$(jq -r '.sessions[0] | has("eta")' "$doc")" = false ]
  [ -s "$FLEET_SHEPHERD_DIR/watch.state" ]
  [ -z "$(watch_log)" ]

  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 +quality:simplifying >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  run watch_log
  assert_line --regexp '^[0-9-]+ [0-9:]+  s1:1  quality - -> simplifying$'
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(watch_log | wc -l)" -eq 1 ]
}

@test "a tick its unit's timeout stops still logs its line, as stopped, with the steps that finished (ar-8456)" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  export FLEET_SESSIONS_PROFILE="$BATS_TEST_TMPDIR/prof.tsv"
  # The unit's timeout, played by agent-panel: once it has answered, it sends TERM to this test's tick, by the pid
  # the tick recorded as it started (exec keeps it), never by a name another test's tick shares.
  mv "$SANDBOX/bin/agent-panel" "$SANDBOX/bin/agent-panel.real"
  printf '#!/usr/bin/env bash\n%q "$@"\nkill -TERM "$(cat %q)"\n' "$SANDBOX/bin/agent-panel.real" "$SANDBOX/tick.pid" > "$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  run --separate-stderr bash -c 'echo $$ > "$1"; exec "$2" tick' _ "$SANDBOX/tick.pid" "$REPO_ROOT/.local/bin/fleet-sessions"
  assert_failure 143
  [ "$(grep -c 'fleet-sessions: tick' <<<"$stderr")" -eq 1 ] || fail "$stderr"
  [[ "$stderr" =~ "fleet-sessions: tick was stopped after "[0-9.]+"s wall "[0-9.]+"s cpu; per step" ]] || fail "$stderr"
}

# The state document counts a session as live until a write drops it, so the wake an item's close writes can reach
# a kick that still sees it (ar-5046). seed_live <n>: the previous tick's document, n sessions live in it.
seed_live() {
  mkdir -p "$XDG_STATE_HOME/fleet"
  jq -cn --argjson n "$1" '{generated_epoch: 1, vocab: {finished: ["DONE", "LANDED"]},
    sessions: [range($n) | {target: "old/s:\(.)", bucket: "WORKING"}]}' > "$XDG_STATE_HOME/fleet/state.json"
}

@test "a state write wakes a fleet-dispatch kick when it lowers the live count, tick and --write alike, and only then (ar-5046)" {
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  local wake="$FLEET_DISPATCH_DIR/.wake"
  landed_fixture   # one LANDED session: finished, so the document counts none live

  # no document before: nothing to compare, nothing to wake
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ ! -e "$wake" ] || fail "the first tick woke a kick: $(cat "$wake")"

  # the same count as the last tick: no wake
  seed_live 0
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ ! -e "$wake" ] || fail "an unchanged count woke a kick: $(cat "$wake")"

  # two live before, none now: the wake names the drop, and the document it points at already holds the new count
  seed_live 2
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ -s "$wake" ] || fail "a drop from 2 to 0 woke no kick"
  grep -qF 'fleet-sessions: live sessions 2 -> 0' "$wake"
  [ "$(live_count "$XDG_STATE_HOME/fleet/state.json")" = 0 ]

  # a hand --write that lowers the count wakes it too, so the next tick's baseline is not a swallowed drop
  rm -f "$wake"
  seed_live 3
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  grep -qF 'fleet-sessions: live sessions 3 -> 0' "$wake"

  # NEGATIVE CONTROLS: one STALLED session now. The same count is no event, and neither is a rise
  rm -f "$wake"
  panel "$SANDBOX/wt"; rm "$LEDGER_DIR/prs.tsv"   # clean_fixture past its landed_fixture, which this test ran already
  queue_item running lab:s1
  seed_live 1
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(live_count "$XDG_STATE_HOME/fleet/state.json")" = 1 ]
  [ ! -e "$wake" ] || fail "an equal nonzero count woke a kick: $(cat "$wake")"
  seed_live 0
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(live_count "$XDG_STATE_HOME/fleet/state.json")" = 1 ]
  [ ! -e "$wake" ] || fail "a rise in the live count woke a kick: $(cat "$wake")"
}

@test "tick on a machine that does not hold the fleet lease leaves the shared ledger alone (ar-3439)" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  cp "$FLEET_SHEPHERD_DIR/watch.state" "$SANDBOX/holder.state"
  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 +quality:simplifying >/dev/null
  rm "$SANDBOX/lease-held"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [[ "$stderr" == *"tick skipped: this machine does not hold the fleet lease"* ]]
  cmp "$SANDBOX/holder.state" "$FLEET_SHEPHERD_DIR/watch.state"
  [ -z "$(watch_log)" ]
  # NEGATIVE CONTROL: the holder's tick logs the same change.
  : > "$SANDBOX/lease-held"
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  grep -q 'quality - -> simplifying' <<<"$(watch_log)"
}

@test "a tick whose lease lapses during its pass leaves the shared ledger alone (ar-3439)" {
  bats_require_minimum_version 1.5.0
  landed_fixture
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  cp "$FLEET_SHEPHERD_DIR/watch.state" "$SANDBOX/holder.state"
  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 +quality:simplifying >/dev/null
  # Held for the first read only (the entry check), lapsed by the write.
  printf '#!/usr/bin/env bash\n[ -e %q ] || exit 1\nrm %q\n' "$SANDBOX/lease-once" "$SANDBOX/lease-once" > "$SANDBOX/bin/fleet-lease"
  : > "$SANDBOX/lease-once"
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [[ "$stderr" == *"tick skipped: the fleet lease moved during this pass"* ]]
  cmp "$SANDBOX/holder.state" "$FLEET_SHEPHERD_DIR/watch.state"
  [ -z "$(watch_log)" ]
}

@test "SIGINT to fleet-sessions alone ends the pass at once, its children with it (nc-42)" {
  interrupt_pass INT
}

@test "SIGTERM to fleet-sessions alone leaves no orphan of the pass and no scratch dir (nc-42)" {
  interrupt_pass TERM
}

@test "--write: rows that get no close verdict keep the last document, here a mistyped FLEET_CHAT_CLOSE_H" {
  landed_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json"
  "$REPO_ROOT/.local/bin/fleet-sessions" --write >/dev/null
  cp "$doc" "$SANDBOX/before.json"
  FLEET_CHAT_CLOSE_H=x run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_failure 1
  assert_output --partial 'FLEET_CHAT_CLOSE_H "x" is not a number'
  cmp "$doc" "$SANDBOX/before.json"
}

@test "--write: a TERM during a step ends the write before the rename, with the document kept" {
  landed_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json"
  "$REPO_ROOT/.local/bin/fleet-sessions" --write >/dev/null
  jq '.kept = true' "$doc" > "$SANDBOX/marked.json" && cp "$SANDBOX/marked.json" "$doc"
  # the stub's parent is the pass itself, so the signal lands while the pass waits on this step
  printf '#!/usr/bin/env bash\nkill -TERM "$PPID"\n' > "$SANDBOX/bin/fleet-bench"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_failure 143
  jq -e .kept "$doc" >/dev/null || fail "a signalled pass wrote the document"
}

@test "--write: a session says who started it (by, its item's origin) and carries its overdue verdict; an unread fleet-bench eta is named unreadable" {
  landed_fixture
  local doc="$XDG_STATE_HOME/fleet/state.json" since=$(( $(date +%s) - 200 * 60 ))
  bench_eta "{\"session_id\":\"sid-9\",\"phases_done\":1,\"phases_total\":2,\"finished\":false,\"phase_min\":40,\"phase_since_epoch\":$since,\"phase_active_base\":0,\"basis\":\"b\"}"
  PANEL_TIME='{"work_min":150,"jobs_min":60,"human_min":600,"parked_min":90}' panel "$SANDBOX/wt" "$SANDBOX/plan.md"   # 210m worked
  "$REPO_ROOT/.local/bin/fleet-sessions" --write >/dev/null
  [ "$(jq -r '.sessions[0].by' "$doc")" = hand ]   # no item: the human's
  queue_item running lab:s1
  sed -i 's/^from: human/from: human\norigin: run/' "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  "$REPO_ROOT/.local/bin/fleet-sessions" --write >/dev/null
  [ "$(jq -r '.sessions[0].by' "$doc")" = dispatch ]
  [ "$(jq -r '.sessions[0].item.origin' "$doc")" = null ]   # one field: the item's raw origin is not copied
  [ "$(jq -r '.sessions[0].overdue | "\(.phase) \(.expected_min) \(.age_min >= 200)"' "$doc")" = 'phase 2/2 40 true' ]
  [ "$(jq -r '.sessions[0].active_min' "$doc")" = 210 ]   # the human's 600m and 90m parked never count
  jq -e '(.unreadable // []) | index("fleet-bench eta") | not' "$doc" >/dev/null
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/fleet-bench"
  "$REPO_ROOT/.local/bin/fleet-sessions" --write >/dev/null
  jq -e '.unreadable | index("fleet-bench eta")' "$doc" >/dev/null
  [ "$(jq -r '.sessions[0].overdue' "$doc")" = null ]
}

@test "explain: a name that matches nothing, a missing argument and no state document are errors" {
  explain_state
  run explain nobody
  assert_failure 2
  assert_output --partial "matches 'nobody'"
  run explain
  assert_failure 2
  FLEET_STATE_FILE="$SANDBOX/absent"
  run explain s1
  assert_failure 1
}

@test "end to end: the state row carries a session's PRs, time and last action" {
  landed_fixture
  pr_transcript "$SANDBOX/t.jsonl"
  local since=$(( $(date +%s) - 60 ))
  printf '#!/usr/bin/env bash\necho %q\n' \
    "{\"target\":\"lab/s1:1\",\"pane\":\"lab/%7\",\"status\":\"busy\",\"plan_mode\":false,\"session_id\":\"sid-9\",\"cwd\":\"$SANDBOX/wt\",\"idle_since\":$since,\"started_at\":$since,\"context_tokens\":5,\"plan_file\":\"\",\"edited_files\":[],\"transcript\":\"$SANDBOX/t.jsonl\",\"summary\":\"the-topic\",\"time_use\":{\"work_min\":190,\"gate_min\":900,\"test_min\":7,\"jobs_min\":5,\"human_min\":5,\"parked_min\":620},\"doing\":\"Bash: Run the gate\",\"said\":\"Going.\",\"compactions\":2}" \
    > "$SANDBOX/bin/agent-panel"
  printf -- '-\t7\tMERGED\tPASS\t-\t-\t2026-10-30T12:00:00Z\n' > "$LEDGER_DIR/prs_o_one.tsv"
  printf -- '-\t9\tOPEN\tNONE\t-\t-\n' > "$LEDGER_DIR/prs_o_two.tsv"
  export XDG_CACHE_HOME="$SANDBOX/xdg"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -c '[.prs[].number, .time.gate_min, .time.test_min, .time.parked_min, .compactions, .doing]' <<<"$output")" = '[7,9,900,7,620,2,"Bash: Run the gate"]' ]
}

@test "end to end: a source that fails for one repo holds only that repo's rows; every other row still logs (ar-1116)" {
  landed_fixture
  local oid line1
  oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  # a second session, s2 (sid-8), in a clone of another repo
  git init -q --bare "$SANDBOX/origin2.git"
  git clone -q "$SANDBOX/origin2.git" "$SANDBOX/wt2" 2>/dev/null
  git -C "$SANDBOX/wt2" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  git -C "$SANDBOX/wt2" push -q origin HEAD:main 2>/dev/null
  line1="$("$SANDBOX/bin/agent-panel")"
  printf '#!/usr/bin/env bash\necho %q\necho %q\n' "$line1" \
    "$(jq -c --arg c "$SANDBOX/wt2" '.target = "lab/s2:1" | .pane = "lab/%8" | .session_id = "sid-8" | .cwd = $c | .plan_file = ""' <<<"$line1")" \
    > "$SANDBOX/bin/agent-panel"
  # the store answers for wt, and for wt2 only while its PRS_FAIL_ file is absent
  printf 'feat/x\t875\tMERGED\tPASS\t%s\n' "$oid" > "$LEDGER_DIR/prs.tsv"
  local down="$LEDGER_DIR/PRS_FAIL_origin2"
  local doc="$XDG_STATE_HOME/fleet/state.json"
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(cut -f1 "$FLEET_SHEPHERD_DIR/watch.state" | sort | paste -sd' ')" = 'sid-8 sid-9' ]
  grep -P '^sid-8\t' "$FLEET_SHEPHERD_DIR/watch.state" > "$SANDBOX/s2.ok"

  touch "$down"
  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 +quality:simplifying >/dev/null
  "$REPO_ROOT/.local/bin/fleet-sessions" label s2 +quality:reviewing >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -r '.unreadable | length' "$doc")" = 1 ]
  grep -q '^PR store (.*/origin2)$' <<<"$(jq -r '.unreadable[]' "$doc")"
  # the doc marks the row a failed source fed blind, so fleet-bench never counts it as a stall (ar-5878)
  [ "$(jq -c '.sessions[] | select(.session_id == "sid-8") | .blind' "$doc")" = true ]
  [ "$(jq -c '.sessions[] | select(.session_id == "sid-9") | .blind' "$doc")" = false ]
  run watch_log
  # s1 read clean, so its change is logged; s2 read a failed source, so it keeps its last cells
  assert_line --regexp '^[0-9-]+ [0-9:]+  s1:1  quality - -> simplifying$'
  refute_line --partial 's2:1'
  grep -P '^sid-8\t' "$FLEET_SHEPHERD_DIR/watch.state" | cmp - "$SANDBOX/s2.ok"

  # NEGATIVE CONTROL: the read comes back, and s2's change is logged then, once
  rm "$down"
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  "$REPO_ROOT/.local/bin/fleet-sessions" tick
  [ "$(watch_log | grep -c 's2:1  quality - -> reviewing$')" = 1 ]
  [ "$(jq -c '[.sessions[] | .blind] | unique' "$doc")" = '[false]' ]
  [ "$(watch_log | wc -l)" -eq 2 ]

  # agent-panel exit 3 lists s1 only: s1's change is logged, s2 is a gap, not gone
  printf '#!/usr/bin/env bash\necho %q\nexit 3\n' "$line1" > "$SANDBOX/bin/agent-panel"
  "$REPO_ROOT/.local/bin/fleet-sessions" label s1 -quality:simplifying >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-sessions" tick
  assert_success
  [ "$(jq -c .unreadable "$doc")" = '["agent-panel"]' ]
  run watch_log
  assert_line --regexp '^[0-9-]+ [0-9:]+  s1:1  quality simplifying -> -$'
  refute_line --partial 's2:1  gone'
  grep -qP '^sid-8\t' "$FLEET_SHEPHERD_DIR/watch.state"
}

@test "--write: the state document holds the --json rows, their activity, and pending asks" {
  landed_fixture
  PANEL_STATUS=shell panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  CLAUDE_CODE_SESSION_ID=sid-9 "$AGENT_ASK" post --project demo --session s1 \
    --options 'a=ship|b=hold' --recommend a 'ship it?' >/dev/null
  local doc="$XDG_STATE_HOME/fleet/state.json"

  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  # stdout is the --json contract, so fleet-bench sample can read it unchanged
  [ "$(jq -r .session_id <<<"$output")" = sid-9 ]
  [ "$(jq -r .activity <<<"$output")" = shell ]
  [ "$(jq -r .schema "$doc")" = 2 ]
  [ "$(jq -r '.sessions | length' "$doc")" = 1 ]
  [ "$(jq -r '.sessions[0].activity' "$doc")" = shell ]
  # its own ask outranks the background shell: the agent-12 shape from 2026-10-28
  [ "$(jq -r '.sessions[0].bucket' "$doc")" = NEEDS ]
  [ "$(jq -r '.sessions[0].reason' "$doc")" = '1 pending ask(s), carrying on' ]
  [ "$(jq -r '.sessions[0].asks' "$doc")" = 1 ]
  [ "$(jq -r '.sessions[0].blockers[0]' "$doc")" = "open ask $(jq -r '.asks[0].id' "$doc")" ]
  [ "$(jq -r '.asks[0].question' "$doc")" = 'ship it?' ]
  [ "$(jq -r '.asks[0].session' "$doc")" = s1 ]
  # hub Home joins an ask to its session by this id, never by the tmux name above
  [ "$(jq -r '.asks[0].claude_session' "$doc")" = sid-9 ]
  [ "$(jq -r '.asks[0].claude_session' "$doc")" = "$(jq -r '.sessions[0].session_id' "$doc")" ]
  # what hub_core::home::needs scores and shows: the judge's verdict and the recommendation
  [ "$(jq -r '.asks[0].recommend' "$doc")" = a ]
  [ "$(jq -r '.asks[0] | has("judge")' "$doc")" = true ]
  [ "$(jq -r '.unreadable | length' "$doc")" = 0 ]
  # no temp file left beside it
  [ "$(find "$XDG_STATE_HOME/fleet" -name '.state.*' | wc -l)" = 0 ]
}

@test "--write: a machine without the fleet lease writes the document but no fleet_sessions.prom (ar-4375)" {
  landed_fixture
  mkdir -p "$PROM_TEXTFILE_DIR"
  rm "$SANDBOX/lease-held"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ -e "$XDG_STATE_HOME/fleet/state.json" ]
  [ ! -e "$PROM_TEXTFILE_DIR/fleet_sessions.prom" ]
  # negative control: the holder publishes
  : > "$SANDBOX/lease-held"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ -e "$PROM_TEXTFILE_DIR/fleet_sessions.prom" ]
}

@test "--write: an unreadable agent-panel is named, not passed off as an empty fleet" {
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  [ "$(jq -r '.unreadable[0]' "$XDG_STATE_HOME/fleet/state.json")" = agent-panel ]
}

# A fake agent browser: a process whose arguments carry `-profile <dir>`, as Playwright launches Firefox. $1 is the
# profile dir, $2 how many minutes ago its history was last written.
@test "a verb's --help prints the usage and writes no ledger entry (ar-9604)" {
  # 2026-12-13: `fleet-sessions escalate --help` died on 'state.sh line 89: $2: unbound variable'.
  local before
  mkdir -p "$FLEET_SHEPHERD_DIR"
  before="$(ls -A "$FLEET_SHEPHERD_DIR")"
  for verb in escalate mark nudged label explain close tick --fresh; do
    for flag in --help -h; do
      run "$REPO_ROOT/.local/bin/fleet-sessions" "$verb" "$flag"
      assert_success
      assert_output --partial 'fleet-sessions escalate <sid> <fact>'
      refute_output --partial 'unbound variable'
    done
  done
  [ "$(ls -A "$FLEET_SHEPHERD_DIR")" = "$before" ]
  # stages hands --help to fleet-stages.py, whose own usage it prints
  run "$REPO_ROOT/.local/bin/fleet-sessions" stages --help
  assert_success
  assert_output --partial 'usage: fleet-sessions stages'
  refute_output --partial 'fleet-sessions escalate <sid> <fact>'
}

@test "escalate and mark missing their fact say their usage, exit 2, and write nothing (ar-9604)" {
  run escalate sid-1
  assert_failure 2
  assert_output 'usage: fleet-sessions escalate <sid> <fact>'
  run mark sid-1
  assert_failure 2
  assert_output 'usage: fleet-sessions mark <sid> <fact>'
  [ ! -e "$FLEET_SHEPHERD_DIR/sid-1" ]
}

@test "gone-coordinators reads the segmented watch.log, and what it cannot check is never exit 1 (ar-13451)" {
  mkdir -p "$FLEET_SHEPHERD_DIR/labels" "${FLEET_STATE_FILE%/*}"
  echo coordinator > "$FLEET_SHEPHERD_DIR/labels/co-1"
  echo '{"sessions":[{"session_id":"co-1"}]}' > "$FLEET_STATE_FILE"
  echo '2026-12-01 10:00  hub/x:1  gone sid=co-1' | "$REPO_ROOT/.local/bin/agent-core" seglog append "$FLEET_SHEPHERD_DIR/watch.log"
  assert [ ! -e "$FLEET_SHEPHERD_DIR/watch.log" ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" gone-coordinators
  assert_success
  assert_output ''
  # a setting only the passes use does not reach the probe
  FLEET_IDLE_MIN=soon run "$REPO_ROOT/.local/bin/fleet-sessions" gone-coordinators
  assert_success
  FLEET_COORDINATOR_GONE_MIN=soon run "$REPO_ROOT/.local/bin/fleet-sessions" gone-coordinators
  assert_failure 2
  assert_output --partial 'unreadable: FLEET_COORDINATOR_GONE_MIN'
  # NEGATIVE CONTROL: the same log with the session out of the document is a coordinator gone
  echo '{"sessions":[]}' > "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-sessions" gone-coordinators
  assert_failure 1
  assert_output --partial 'co-1 (hub/x:1, gone 2026-12-01 10:00)'
}
