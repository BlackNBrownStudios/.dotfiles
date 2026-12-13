#!/usr/bin/env bats
# A part of fleet_dispatch_starved_stats.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 75 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'main'


@test "starved: runnable under the low water with a row a pass would pick and no run start in twice the limit trips it; a recent start, low water 0 or nothing to pick does not" {
  game_ready
  stub fleet-presence 'echo "here 0 tmux"'
  run cmd_starved
  assert_failure
  assert_output --partial 'runnable 0 under the low water 3 with no run start since'
  assert_output --partial '1 board row(s) a pass would pick'
  DISPATCH_LOW_WATER=0 run cmd_starved
  assert_success
  # A run start 90 minutes ago: past the item limit but inside twice it, so the top-up is turning.
  mkdir -p "$FLEET_DISPATCH_DIR"
  dispatch_started '-90 min' x run
  run cmd_starved
  assert_success
  sed -i '/"stage":"dispatch"/d' "$NOTES_FIXTURE/log.jsonl"
  # Nothing a pass would pick: the row was judged a skip.
  verdict game human 'fix crash on load' skip
  run cmd_starved
  assert_success
}

# 2026-12-08: 33 passes in a row held their fill on a board behind origin while the queue's own items still started,
# so the low water branch never tripped and the queue drained to 5 (plan why-th-fuck-is-polymorphic-llama P2).
@test "starved: a fill held on every pass over the limit with a row to pick trips it, run starts or not; a shorter or old run of held passes, or nothing to pick, does not" {
  local now lim n first last
  now=$(date +%s) lim=$(( DISPATCH_STARVED_MIN * 60 ))
  game_ready
  stub fleet-presence 'echo "here 0 tmux"'
  # A run start in the window clears the item and low water branches, so only the fill can trip.
  dispatch_started '-5 min' x run
  run cmd_starved
  assert_success
  # Each held pass adds one and keeps the run's first time; a fresh pass ends the run.
  FRESH_BOARD=no fill_held_record; FRESH_BOARD=no fill_held_record
  read -r n first last < "$FILL_HELD_REC"
  assert_equal "$n" 2
  [ "$first" -le "$last" ] || fail "the run's first pass is after its last: $first $last"
  # Held only since inside the limit: not yet.
  run cmd_starved
  assert_success
  # Held since before the limit, the last pass now: it trips, run start or not.
  echo "5 $(( now - lim - 60 )) $now" > "$FILL_HELD_REC"
  run starved_run
  assert_failure
  assert_line --index 0 "reason: the fill held on every pass over $DISPATCH_STARVED_MIN min on a board behind origin, with rows to pick"
  assert_output --partial 'the fill held on 5 passes in a row since'
  assert_output --partial '1 board row(s) a pass would pick wait unpromoted'
  assert_equal "$(jq -c '[.starve_fill, .starve_low, .starve_item]' "$STARVED_REC")" '[1,0,0]'
  # A held pass carries that run on.
  FRESH_BOARD=no fill_held_record
  read -r n first last < "$FILL_HELD_REC"
  assert_equal "$n $first" "6 $(( now - lim - 60 ))"
  # A pass that read no board (a promote hold) leaves the run as it is; one whose board was fresh ends it.
  FRESH_BOARD='' fill_held_record
  assert_equal "$(cut -d' ' -f1-2 "$FILL_HELD_REC")" "6 $(( now - lim - 60 ))"
  FRESH_BOARD=yes fill_held_record
  assert_equal "$(cut -d' ' -f1 "$FILL_HELD_REC")" 0
  run cmd_starved
  assert_success
  # A run whose last pass is over the limit old neither trips nor carries on: the next held pass is the first.
  echo "9 $(( now - 3 * lim )) $(( now - lim - 60 ))" > "$FILL_HELD_REC"
  run cmd_starved
  assert_success
  FRESH_BOARD=no fill_held_record
  assert_equal "$(cut -d' ' -f1 "$FILL_HELD_REC")" 1
  # NEGATIVE CONTROL: held long enough, but nothing to pick (the row was judged a skip).
  echo "5 $(( now - lim - 60 )) $now" > "$FILL_HELD_REC"
  run cmd_starved
  assert_failure
  verdict game human 'fix crash on load' skip
  run cmd_starved
  assert_success
}

@test "stats: the low water and whether runnable is under it" {
  local new
  new=$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)
  queued_item one high "$new"
  mkdir -p "$FLEET_DISPATCH_DIR"
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '{low_water, under_low_water}' <<<"$output")" '{"low_water":3,"under_low_water":1}'
  DISPATCH_LOW_WATER=1 run dispatch_stats
  assert_equal "$(jq -c '.under_low_water' <<<"$output")" 0
  # The water is DISPATCH_LOW_WATER as set, with no cap under it (2026-12-06).
  DISPATCH_LOW_WATER=500 run dispatch_stats
  assert_equal "$(jq -c '{low_water, under_low_water}' <<<"$output")" '{"low_water":500,"under_low_water":1}'
}

@test "stats: moves that follow a session, a start or the session's own park are not a flap; reap making one move twice is" {
  mkdir -p "$FLEET_DISPATCH_DIR"
  # 11-10: a hand session asked, was answered, asked again, was answered: reap followed it each time.
  queue_moved "-50 min" asked running waiting
  queue_moved "-40 min" asked waiting running
  queue_moved "-30 min" asked running waiting
  queue_moved "-20 min" asked waiting running
  # Something put it back in running between reap's two moves to waiting.
  queue_moved "-45 min" undone running waiting
  queue_moved "-35 min" undone running waiting
  queue_moved "-25 min" undone waiting running
  # A redispatch start sets running, and the session parking itself in review is its own move.
  queue_moved "-48 min" restarted running waiting
  dispatch_started "-44 min" restarted resume
  queue_moved "-38 min" restarted running waiting
  queue_moved "-33 min" restarted waiting running
  queue_moved "-42 min" parked waiting running
  queue_moved "-32 min" parked review waiting
  queue_moved "-22 min" parked waiting review
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.reaped_1h, .flapping_items, .flapping]' <<<"$output")" '[13,1,["undone"]]'
}

@test "stats: runnable work and its age, reap moves in the last hour, flapping items" {
  local old new
  old=$(date -u -d '-2 hours' +%Y-%m-%dT%H:%M:%SZ); new=$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)
  queued_item stuck urgent "$old"
  queued_item low-new low "$new"
  queued_item after-old urgent "$old" '' never-done   # held by its after:, so not runnable
  mkdir -p "$FLEET_DISPATCH_DIR"
  dispatch_started "-120 min" old run
  queue_moved "-110 min" old running waiting
  dispatch_started "-40 min" a run
  dispatch_started "-30 min" b hand
  dispatch_started "-20 min" c resume
  for m in 45 30 15; do queue_moved "-$m min" b running waiting; done
  queue_moved "-10 min" a waiting running
  queue_moved "-5 min" z running done
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.runnable, .runnable_urgent]' <<<"$output")" '[2,1]'
  # ar-2310: the starved verdict is the queue-starved watch's; recomputing it here cost 18s.
  jq -e 'has("starved") | not' <<<"$output"
  assert_equal "$(jq -c '[.reaped_1h, .flapping_items, .flapping]' <<<"$output")" '[5,1,["b"]]'
  # The oldest runnable item is the 2h one, give or take the test's own runtime.
  jq -e '.oldest_runnable_s >= 7190 and .oldest_runnable_s <= 7300 and .oldest_urgent_s == .oldest_runnable_s' <<<"$output"
  jq -e '.last_run_start_epoch != null' <<<"$output"
  # The whole queue rides along, as agent-queue counts it: 3 queued, and no hold count: gated work is a board row.
  assert_equal "$(jq -c '[.queued, .running, .waiting, has("held"), has("held_after")]' <<<"$output")" '[3,0,0,false,false]'
  # Only numbers, booleans and the one list, so mqtt2prom keeps every fact it needs.
  assert_equal "$(jq -c '[to_entries[] | select(.value | type == "string")] | length' <<<"$output")" 0
}

# ar-5886: the flow by the hour is the chain record's (notes log --steps), not agent-queue's own replay.
@test "stats: added, started and done by the hour and failed_24h come from notes log --steps; an unreadable record leaves them out, never 0" {
  queued_item one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  mkdir -p "$FLEET_DISPATCH_DIR"
  notes() {
    [ "$*" = "log --steps --json" ] || { command notes "$@"; return; }
    jq -nc '{steps: [{step: "queued", in_1h: 1, in_6h: 2, in_24h: 3}, {step: "running", in_1h: 4, in_6h: 5, in_24h: 6},
      {step: "done", in_1h: 7, in_6h: 8, in_24h: 9, done_ok: 6, done_failed: 2, done_cancelled: 1}]}'
  }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.added_1h, .added_6h, .added_24h, .started_1h, .started_6h, .started_24h, .done_1h, .done_6h, .done_24h, .failed_24h]' <<<"$output")" '[1,2,3,4,5,6,7,8,9,2]'
  # The queue's own counts still ride along beside it.
  assert_equal "$(jq -r .queued <<<"$output")" 1
  # NEGATIVE CONTROL: no record, no flow keys, and the rest of stats still reads.
  notes() { [ "$*" = "log --steps --json" ] && return 1; command notes "$@"; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[has("done_1h"), has("added_24h"), has("failed_24h"), .runnable]' <<<"$output")" '[false,false,false,1]'
}

@test "stats: a queue bigger than one argument may be still reads (the real one was 361 KB)" {
  local new i body
  new=$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)
  body=$(head -c 2000 /dev/zero | tr '\0' x)
  for i in $(seq 1 80); do queued_item "big-$i" low "$new"; printf '%s\n' "$body" >> "$AGENT_QUEUE_DIR/queued/20261103-100000-big-$i.md"; done
  mkdir -p "$FLEET_DISPATCH_DIR"
  [ "$(agent-queue list --json --state queued | wc -c)" -gt 131072 ] || skip "agent-queue list --json no longer carries the body"
  run dispatch_stats
  assert_success
  assert_equal "$(jq -r .runnable <<<"$output")" 80
}

@test "stats: runnable_urgent counts only urgent items a start would take: a gateway agent's is, high ones and chained ones are not" {
  local old
  old=$(date -u -d '-3 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item urgent-ok urgent "$old"
  queued_item urgent-chained urgent "$old" '' never-done
  queued_item high-a high "$old"
  queued_item high-b high "$old"
  queued_item urgent-gateway urgent "$old"
  sed -i 's/^agent: claude$/agent: opencode/' "$AGENT_QUEUE_DIR"/queued/*-urgent-gateway.md
  export DISPATCH_STARVED_MIN=100000
  mkdir -p "$FLEET_DISPATCH_DIR"
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.runnable_urgent, .runnable_high]' <<<"$output")" '[2,2]'
  jq -e '.oldest_urgent_s >= 10790 and .oldest_urgent_s <= 10900 and .oldest_high_s >= 10790 and .oldest_high_s <= 10900' <<<"$output"
  # No urgent item a start would take: none counted and no age, not the high ones' age.
  rm "$AGENT_QUEUE_DIR"/queued/*-urgent-ok.md "$AGENT_QUEUE_DIR"/queued/*-urgent-gateway.md
  run dispatch_stats
  assert_equal "$(jq -c '[.runnable_urgent, .runnable_high, .oldest_urgent_s]' <<<"$output")" '[0,2,null]'
  jq -e '.oldest_high_s >= 10790' <<<"$output"
  # A fresh ask counts as urgent and not as high, since it runs now as one does (runs_now, ar-3468).
  sed -i "s/^queued: /asked: $(date +%F)\ntags: requested\nqueued: /" "$AGENT_QUEUE_DIR"/queued/*-high-a.md
  run dispatch_stats
  assert_equal "$(jq -c '[.runnable_urgent, .runnable_high]' <<<"$output")" '[1,1]'
}

@test "promote: the promoted row leaves the candidates snapshot at once, every other row stays" {
  project game beta "$SANDBOX/repos/game"
  row game human 'urgent one' '- [ ] urgent one #urgent <!-- id:gm-7 -->'
  mkdir -p "${CANDIDATES%/*}"
  printf '%s\n' '{"project":"game","lane":"human","key":"gm-7"}' '{"project":"game","lane":"agent","key":"gm-7"}' \
    '{"project":"game","lane":"human","key":"gm-8"}' > "$CANDIDATES"
  touch -d '2026-11-09 08:07' "$CANDIDATES"
  run promote "$(jq -cn '{profile: "bnb", project: "game", lane: "human", key: "gm-7"}')" "" task
  assert_success
  assert_equal "$(jq -r '.lane + ":" + .key' "$CANDIDATES" | paste -sd' ')" "agent:gm-7 human:gm-8"
  assert_equal "$(date -r "$CANDIDATES" +%H:%M)" 08:07   # `as of` stays the pass's time
}

@test "stats: Board is the agent board from notes board totals, whatever else the totals carry; an unreadable or older board leaves them out, never 0" {
  queued_item one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  mkdir -p "$FLEET_DISPATCH_DIR"
  notes() { echo '{"rows":[{"lane":"agent","state":"open"}],"totals":{"open":4,"doing":1,"human":1,"agent":2,"playtest":1,"backlog":3,"sprint":{"open":5,"committed":9}}}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.board_agent, has("board_backlog")]' <<<"$output")" '[2,false]'
  # Sprints are per project (the projects chip), and all-lane totals live on the hub: not on the feed.
  assert_equal "$(jq -c '[has("board_total"), has("board_sprint_open")]' <<<"$output")" '[false,false]'
  notes() { echo '{"rows":[{"lane":"agent","state":"open"}]}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c 'has("board_agent")' <<<"$output")" false
  notes() { return 1; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c 'has("board_agent")' <<<"$output")" false
}

@test "stats: board_projects is each project's open agent rows, filed and shipped today and days left; the keys sum to board_agent, no shipped row leaves days_left null, no today leaves the key out" {
  queued_item one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  mkdir -p "$FLEET_DISPATCH_DIR"
  notes() {
    echo '{"today":"2026-11-30","totals":{"open":5,"agent":4},
      "rows":[{"lane":"agent","project":"ops","state":"open","filed":"2026-11-30","since":null},
              {"lane":"agent","project":"ops","state":"doing","filed":null,"since":"2026-11-20"},
              {"lane":"agent","project":"game","state":"open","filed":null,"since":"2026-11-01"},
              {"lane":"agent","project":null,"state":"open"},
              {"lane":"human","project":"ops","state":"open","filed":"2026-11-30"}],
      "done":[{"lane":"agent","project":"ops","state":"done","filed":"2026-11-30","closed":"2026-11-30","prs":["o/r#1"]},
              {"lane":"agent","project":"ops","state":"done","filed":null,"since":"2026-11-10","closed":"2026-11-24","prs":["o/r#2"]},
              {"lane":"agent","project":"ops","state":"done","closed":"2026-11-30","prs":[],"dup":"ops-1"},
              {"lane":"human","project":"game","state":"done","closed":"2026-11-30","prs":["o/r#3"]}]}'
  }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '.board_projects' <<<"$output")" '{"-":{"open":1,"filed_today":0,"closed_today":0,"closed_7d":0,"days_left":null},"game":{"open":1,"filed_today":0,"closed_today":0,"closed_7d":0,"days_left":null},"ops":{"open":2,"filed_today":2,"closed_today":1,"closed_7d":2,"days_left":7}}'
  assert_equal "$(jq -c '(.board_projects | map(.open) | add) == .board_agent' <<<"$output")" true
  # No row shipped in the window: days_left is null, the counts stay.
  notes() { echo '{"today":"2026-11-30","totals":{"open":1,"agent":1},"rows":[{"lane":"agent","project":"ops","state":"open"}],"done":[{"lane":"agent","project":"ops","state":"done","closed":"2026-11-28","prs":[]}]}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '.board_projects.ops' <<<"$output")" '{"open":1,"filed_today":0,"closed_today":0,"closed_7d":0,"days_left":null}'
  # No `today` (an older notes) leaves the key out, so a reader shows -, never 0.
  notes() { echo '{"totals":{"open":1,"agent":1},"rows":[{"lane":"agent","project":"ops","state":"open"}]}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[has("board_agent"), has("board_projects")]' <<<"$output")" '[true,false]'
}

@test "stats: sprints is one object per open sprint, with size, rows in and out and days left; a queued one is not listed, no due day or slots is null, an unreadable board leaves it out, never []" {
  queued_item one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  mkdir -p "$FLEET_DISPATCH_DIR"
  notes() {
    echo '{"today":"2026-11-27","totals":{"open":4,"agent":2},"sprints":[
      {"project":"game","version":"v1","committed":5,"done":2,"due":"2026-11-30","opened":"2026-11-25","queued":false,"slots":3,"uncommitted":["gm-9"],"tasks":[]},
      {"project":"web","version":"v2","committed":3,"done":0,"due":"2026-12-10","opened":"2026-12-01","queued":true,"uncommitted":[],"tasks":[]},
      {"project":"ops","version":"v3","committed":1,"done":1,"due":null,"opened":"2026-11-20","queued":false,"uncommitted":[],"tasks":[]}]}'
  }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '.sprints' <<<"$output")" '[{"project":"game","version":"v1","size":5,"rows_in":1,"rows_out":2,"opened":"2026-11-25","due":"2026-11-30","slots":3,"days_left":3},{"project":"ops","version":"v3","size":1,"rows_in":0,"rows_out":1,"opened":"2026-11-20","due":null,"slots":null,"days_left":null}]'
  # No `today`, or a due day that is not a plain date, costs only that sprint's days_left: the totals stay.
  notes() { echo '{"totals":{"open":4,"agent":2},"sprints":[{"project":"game","version":"v1","committed":5,"done":2,"due":"2026-11-30T10:00","opened":"2026-11-25","queued":false,"uncommitted":[],"tasks":[]}]}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[.board_agent, .sprints[0].size, .sprints[0].days_left]' <<<"$output")" '[2,5,null]'
  # A board without sprints, or one that fails, leaves the key out: a reader shows -, never 0.
  notes() { echo '{"today":"2026-11-27","totals":{"open":4,"agent":2}}'; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c '[has("board_agent"), has("sprints")]' <<<"$output")" '[true,false]'
  notes() { return 1; }
  run dispatch_stats
  assert_success
  assert_equal "$(jq -c 'has("sprints")' <<<"$output")" false
}

@test "stats fails, saying so, when the queue is unreadable" {
  stub agent-queue 'exit 1'
  run dispatch_stats
  assert_failure
  assert_output '{"error":"agent-queue unreadable"}'
}

@test "stats, starved, headroom, hosts and row-state off the fleet lease holder answer from the holder in one hop; a holder named for this machine says no holder is known; the hop, the holder and no holder known answer here" {
  sandbox_fleet razer-laptop 3
  local verb
  for verb in 'stats --room' starved 'headroom --json' 'hosts --live' 'row-state --dry-run --json'; do
    # shellcheck disable=SC2086 # the verb and its flag are two words
    FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" $verb
    assert_failure 3
    assert_output 'did its own'
  done
  run cat "$NOTES_FIXTURE/calls.log"
  assert_line --index 0 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'stats' '--room'"
  assert_line --index 1 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'starved'"
  assert_line --index 2 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'headroom' '--json'"
  assert_line --index 3 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'hosts' '--live'"
  # row-state too: a worker lists only the projects it has a checkout of (hp-victus read 73 unowned rows to the holder's 1, ar-9000).
  assert_line --index 4 --partial "'env' 'FLEET_DISPATCH_HOP=1' 'fleet-dispatch' 'row-state' '--dry-run' '--json'"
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
  [ "$(wc -l < "$NOTES_FIXTURE/calls.log")" = 5 ] || fail "an answer here called a peer: $(cat "$NOTES_FIXTURE/calls.log")"
}

# hp-victus logs in to no peer, so its hop to razer-laptop was a publickey refusal and rc 255 (after #5620, 2026-12-11).
@test "a hop whose ssh fails (rc 255) is rc 2 and an unreadable: line naming the holder, for every hopping verb; any other rc of the hop passes through" {
  sandbox_fleet razer-laptop 255
  local verb
  for verb in 'stats --room' starved 'headroom --json' 'hosts --live' 'row-state --dry-run --json'; do
    # shellcheck disable=SC2086 # the verb and its flag are two words
    FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" $verb
    assert_failure 2
    assert_line --index 0 'did its own'
    assert_line --index 1 "unreadable: ${verb%% *} answers on the fleet lease holder razer-laptop, and ssh to it failed (rc 255)"
  done
  sandbox_fleet razer-laptop 1
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_HOLDER=razer-laptop run "$REPO_ROOT/.local/bin/fleet-dispatch" row-state --dry-run --json
  assert_failure 1
  assert_output 'did its own'
}

# validate-ar-8107-225b6ad6 sat in two queued files for 4h on 2026-12-08: agent-queue refused every op on it, so no
# pass could start it, and starved read the queue as moving since passes started other items (fix-queue-twin-item-write).
@test "starved: a slug in two active queue files trips, names both files and records starve_twin, under a dispatch hold too" {
  queued_item ok-one high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  run starved_run
  assert_success
  jq -e '.starve_twin == 0' "$STARVED_REC"
  queued_item twin high "$(date -u -d '-5 minutes' +%Y-%m-%dT%H:%M:%SZ)"
  mkdir -p "$AGENT_QUEUE_DIR/running"
  cp "$AGENT_QUEUE_DIR/queued/20261103-100000-twin.md" "$AGENT_QUEUE_DIR/running/20261103-100040-twin.md"
  run starved_run
  assert_failure
  assert_line --index 0 --regexp '^reason: .*a queue item in two active files, which no pass can start'
  assert_output --partial "twin is one item in 2 active files: $AGENT_QUEUE_DIR/queued/20261103-100000-twin.md $AGENT_QUEUE_DIR/running/20261103-100040-twin.md"
  refute_output --partial 'ok-one is one item'
  jq -e '.starve_twin == 1 and .starve_item == 0' "$STARVED_REC"
  # A dispatch hold clears no twin: no pass starts it once the hold lifts either.
  stub agent-hold 'exit 1'
  run starved_run
  assert_failure
  # The probe alone said nothing starved, so the twin replaces that body and is the last line triage files under.
  refute_output --partial 'so nothing is starved'
  [[ "${lines[-1]}" == 'twin is one item in 2 active files'* ]]
  # Negative control: one copy gone, nothing trips.
  rm "$AGENT_QUEUE_DIR/running/20261103-100040-twin.md"
  run starved_run
  assert_success
  jq -e '.starve_twin == 0' "$STARVED_REC"
}
