#!/usr/bin/env bats
# fleet-dispatch, what a pass starts, what holds a waiting item (starved, stopped) and the stats verb.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.

load 'main'
bats_require_minimum_version 1.5.0

@test "a queue item runs /one-shot in bypass mode, a tier3 item behind the red-fix gate, a plan item in plan mode" {
  project game beta "$SANDBOX/repos/game"
  stub wt 'printf "%s\n" "$WT_NEW_CMD" >> "$NOTES_FIXTURE/cmds.log"; echo "game-agent-1"'
  agent-queue add --project game --slug a "do a"
  agent-queue add --project game --slug n --tags tier3 "do n"
  agent-queue add --project game --slug p --mode plan "plan p"
  for s in a n p; do start_session --item "$s" >/dev/null || fail "start $s"; done
  mask_sid "$NOTES_FIXTURE/cmds.log"
  run cat "$NOTES_FIXTURE/cmds.log"
  assert_line --index 0 --partial "AGENT_QUEUE_ITEM=a AGENT_QUEUE_SID=SID ${PINNED_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID --permission-mode bypassPermissions"
  assert_output --partial '/one-shot do a'
  assert_output --partial '/one-shot do n'
  refute_output --partial -- '--pr-only'
  assert_output --partial 'This is tier 3 (harness or tooling)'
  assert_output --partial "AGENT_QUEUE_ITEM=p AGENT_QUEUE_SID=SID ${PINNED_ENV}env -u CLAUDE_CONFIG_DIR claude --model opus --disallowedTools Workflow,ScheduleWakeup,Artifact --session-id SID --permission-mode plan --allow-dangerously-skip-permissions"
  refute_output --partial '/one-shot plan p'
  # An item with no board row still names itself in its PR body, and names no Task line.
  assert_output --partial 'The PR body carries the line "Item: a".'
}

# starved.rs and its hold_tests.rs hold each rule; this is the verb: the queue, the record and the gates it reads, and STARVED_REC.
@test "starved: a high item over the limit with no run start trips, names it and records the branch; a run start in the window clears it" {
  local old; old=$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item low-old low "$old"
  run starved_run
  assert_success
  assert_output ''
  queued_item stuck high "$old"
  local sd="${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}"; mkdir -p "$sd/fleet-dispatch" "$FLEET_DISPATCH_DIR"
  [[ "$sd" == "$HOME"/* || "$sd" == "$SANDBOX"/* ]]   # never the live state dir
  echo '[t] outcome=NOOP load 30 on 24 cores is over the 0.7 pace' > "$sd/fleet-dispatch/activity.log"
  # A hand start proves nothing of the run pass.
  dispatch_started '-10 minutes' other hand
  run starved_run
  assert_failure
  assert_line --index 0 --regexp '^reason: urgent or high items sat ready over 60 min with no start'
  assert_output --partial 'stuck (high'
  assert_output --partial 'last pass: [t] outcome=NOOP load 30'
  refute_output --partial 'low-old'
  jq -e '.starve_item == 1 and .starve_hold == 0 and .starve_rows == 0' "$STARVED_REC"
  dispatch_started '-10 minutes' other2 run
  run starved_run
  assert_success
  jq -e '.starve_item == 0' "$STARVED_REC"
}

# notes_says < <body> -- the notes on PATH runs <body>, a script; $REAL_NOTES is the shared stand-in, for a call the body leaves to it.
notes_says() {
  [ -e "$SANDBOX/bin/notes.shared" ] || mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes.shared"
  stub notes "REAL_NOTES='$SANDBOX/bin/notes.shared'
$(cat)"
}

# stats.rs holds each part's counting; this is the one document the verb makes of them.
@test "stats: one document of the queue, the hour's moves, the flow, the hold and the last starved record" {
  local old; old=$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item stuck urgent "$old"
  queued_item low-new low "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  queued_item after-old urgent "$old" '' never-done   # held by its after:, so not runnable
  mkdir -p "$FLEET_DISPATCH_DIR" "${STARVED_REC%/*}"
  dispatch_started "-40 min" a run
  for m in 45 30 15; do queue_moved "-$m min" b running queued; done
  queue_moved "-110 min" old running queued
  hold_for 90 'fleet-assess says HOLD, queue item stuck waits'
  echo "{\"ts\":$(date +%s),\"starve_hold\":0,\"starve_rows\":13}" > "$STARVED_REC"
  notes_says <<'SH'
    [ "$*" = "log --steps --json" ] || { exec "$REAL_NOTES" "$@"; }
    jq -nc '{steps: [{step: "queued", in_1h: 1}, {step: "running", in_1h: 4}, {step: "done", in_1h: 7, done_failed: 2}]}'
SH
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.runnable, .runnable_urgent, .queued, .running]' <<<"$output")" '[2,1,3,0]'
  assert_equal "$(jq -c '[.reaped_1h, .flapping_items, .flapping]' <<<"$output")" '[3,1,["b"]]'
  assert_equal "$(jq -c '[.added_1h, .started_1h, .done_1h, .failed_24h]' <<<"$output")" '[1,4,7,2]'
  jq -e '.held_s >= 5400 and .held_s < 5500 and .starve_rows == 13 and .last_run_start_epoch != null' <<<"$output"
  # The verdict is the queue-starved watch's: computing it here took 18 s (ar-2310).
  jq -e 'has("starved") or has("ts") | not' <<<"$output"
  # Only numbers, booleans and the one list, so mqtt2prom keeps every fact it needs.
  assert_equal "$(jq -c '[to_entries[] | select(.value | type == "string")] | length' <<<"$output")" 0
}

@test "stats fails, saying so, when the queue is unreadable" {
  # The verb reads the queue in its own process, so the failure is one agent-queue's list itself gives.
  export AGENT_QUEUE_AGE_STEP=soon
  run dispatch_stats
  assert_failure 1
  assert_line --partial 'runnable: agent-queue list failed: agent-queue: AGENT_QUEUE_AGE_STEP must be whole minutes'
  assert_line '{"error":"agent-queue unreadable"}'
}

# stopped_line.rs holds the line's wording.
@test "stopped: a standing hold prints its line and exits 1; --json carries the line and the whole reason" {
  hold_for 90 'cluster: hc-7 (infra: k3s nodes red), hc-8 (infra: k3s nodes red), 5 more, every queue item waits'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  assert_output 'Dispatch stopped 1h30m: cluster: hc-7, hc-8, 5 more. Clears when fleet-shepherd infra reads the k3s cluster green.'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped --json
  jq -e '.runner == "fleet-dispatch" and (.line | startswith("Dispatch stopped 1h30m")) and .why == "cluster: hc-7, hc-8, 5 more"' <<<"$output"
}

@test "stats, starved, headroom, hosts, row-state and reap off the fleet lease holder answer from the holder in one hop; a holder named for this machine says no holder is known; the hop, the holder and no holder known answer here" {
  sandbox_fleet razer-laptop 3
  local verb
  # stats --room makes no hop: it reads the copy the holder pushed (part5, ar-8965).
  for verb in stats starved 'headroom --json' 'hosts --live' 'row-state --dry-run --json'; do
    # shellcheck disable=SC2086 # the verb and its flag are two words
    FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" $verb
    assert_failure 3
    assert_output 'did its own'
  done
  run cat "$NOTES_FIXTURE/calls.log"
  assert_line --index 0 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'stats'"
  assert_line --index 1 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'starved'"
  assert_line --index 2 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'headroom' '--json'"
  assert_line --index 3 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'hosts' '--live'"
  # row-state too: a worker lists only the projects it has a checkout of (hp-victus read 73 unowned rows to the holder's 1, ar-9000).
  assert_line --index 4 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'row-state' '--dry-run' '--json'"
  # reap too, after the guard's line naming the holder: an After deploy: step runs on the tools host, which need not hold the lease (after-deploy-7260).
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop FLEET_LEASE_STUB_OUT='fleet-lease: razer-laptop holds the fleet lease' run "$REPO_ROOT/.local/bin/fleet-dispatch" reap
  assert_failure 3
  assert_line --index 0 'fleet-dispatch: reap: razer-laptop holds the fleet lease'
  assert_line --index 1 'did its own'
  run tail -n 1 "$NOTES_FIXTURE/calls.log"
  assert_output --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'reap'"
  # The hop itself never hops again: a lease that moved under it fails, naming the new holder.
  FLEET_DISPATCH_HOP=1 FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop FLEET_LEASE_STUB_OUT='fleet-lease: hp-victus holds the fleet lease' run "$REPO_ROOT/.local/bin/fleet-dispatch" reap
  assert_failure 1
  assert_output 'fleet-dispatch: reap: hp-victus holds the fleet lease'
  FLEET_HOST=box FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=box run "$REPO_ROOT/.local/bin/fleet-dispatch" starved
  assert_failure 2
  assert_output --partial 'starved: no fleet lease holder known'
  # No holder known answers here, like the hop itself and the holder.
  FLEET_LEASE_STUB_RC=2 run "$REPO_ROOT/.local/bin/fleet-dispatch" stats --room
  assert_success
  # The negative controls: the hop itself, and the holder, read their own numbers and call no one.
  FLEET_DISPATCH_HOP=1 FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" stats --room
  assert_success
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stats --room
  assert_success
  [ "$(wc -l < "$NOTES_FIXTURE/calls.log")" = 6 ] || fail "an answer here called a peer: $(cat "$NOTES_FIXTURE/calls.log")"
}

# hp-victus logs in to no peer, so its hop to razer-laptop was a publickey refusal and rc 255 (after #5620, 2026-12-11).
# hosts.rs ssh_why holds each cause, starve.rs unowned_last each last-pass line.
@test "a hop whose ssh fails (rc 255) is rc 2 and an unreadable: line naming the holder and why, for every hopping verb; row-state adds the last pass's count" {
  sandbox_fleet razer-laptop 255
  local verb
  mkdir -p "$FLEET_DISPATCH_DIR"
  echo "{\"ts\":\"$(date -u -d '-20 minutes' +%Y-%m-%dT%H:%M:%SZ)\",\"board_unowned_rows\":4,\"over\":true}" > "$FLEET_DISPATCH_DIR/unowned.jsonl"
  local verb
  for verb in stats starved 'headroom --json' 'hosts --live' 'row-state --dry-run --json'; do
    # shellcheck disable=SC2086 # the verb and its flag are two words
    FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" $verb
    assert_failure 2
    assert_line --index 0 'did its own'
    assert_line --index 1 "unreadable: ${verb%% *} answers on the fleet lease holder, and razer-laptop failed over ssh, and no ssh line says why (rc 255)"
    # Only row-state adds a last-pass line (verify-ar-4364 on hp-victus, ar-9268).
    if [ "${verb%% *}" = row-state ]; then assert_line --index 2 --regexp "^last pass: board_unowned_rows=4 at [0-9T:Z-]+, (19|20|21) min ago, above its bar \(the synced KPI log $FLEET_DISPATCH_DIR/unowned.jsonl\)\$"
    else refute_output --partial 'last-pass'; refute_output --partial 'last pass'; fi
  done
}

# holder_hop keeps the hop's stderr for fleet_ssh_why on fd 3 plumbing: a hop that ssh did not fail keeps its rc,
# its stdout on stdout and its stderr on stderr, with no unreadable: line (validate-ar-9360).
@test "a hop that exits 0, 1 or 2 keeps its rc, its stdout on stdout and its stderr on stderr" {
  sandbox_fleet razer-laptop 0
  local rc
  for rc in 0 1 2; do
    printf '#!/usr/bin/env bash\n[[ "$*" == *192.0.2.40* ]] || exit 255\necho "holder out"\necho "holder err" >&2\nexit %s\n' "$rc" > "$SANDBOX/bin/ssh"
    FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run --separate-stderr "$REPO_ROOT/.local/bin/fleet-dispatch" stats
    assert_equal "$status" "$rc"
    assert_output 'holder out'
    assert_equal "$stderr" 'holder err'
  done
}

# ar-9357: a write that failed every pass left starved no record to read, so it went quiet. rowstate.rs, status.rs and
# hold_tests.rs hold the count, its page and its limits; this is the count one verb leaves for the other.
@test "starved: a row-state record that fails to write two passes in a row trips, and a written one ends the run (ar-9357)" {
  queued_item ok-one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  project game beta "$SANDBOX/repos/game"
  unread() { DISPATCH_CAPABILITIES_DOC="$SANDBOX/gone.md" run row_state_write; }
  unread
  assert_failure
  assert_output --partial "row-state: unreadable: no key in the human-only table of $SANDBOX/gone.md"
  run starved_run
  assert_success
  unread
  run starved_run
  assert_failure
  assert_line --regexp '^row-state: the record failed to write on 2 passes in a row since [0-9-]{10} [0-9:]{5}, the latest: unreadable: no key in the human-only table of .*/gone\.md$'
  jq -e '.starve_rowstate == 1' "$STARVED_REC"
  run row_state_write
  assert_success
  run starved_run
  assert_success
}
