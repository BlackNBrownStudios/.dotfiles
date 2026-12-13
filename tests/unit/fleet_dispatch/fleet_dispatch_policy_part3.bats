#!/usr/bin/env bats
# A part of fleet_dispatch_policy.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 81 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'main'


@test "sprint rank: a row an open sprint holds is picked ahead of an urgent row of another project, and its item carries the sprint tag" {
  export DISPATCH_PROFILES=bnb
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  # app sorts before game on a tie, so the sprint row belongs to game: only the sprint rank can put it first.
  row app human ap-1 "- [ ] fix(app): menu text #urgent $T <!-- id:ap-1 -->"
  row game human gm-9 "- [ ] fix(game): crash on load #high $T <!-- id:gm-9 -->"
  verdict app human ap-1 dispatch S 1 menu
  verdict game human gm-9 dispatch S 1 crash
  # Negative control: with no sprint in the feed the other project's row is next.
  [[ "$(DRY=1 JUDGE_RC='' fill_day 1)" == *ap-1* ]] || fail "no sprint: ap-1 should be next: $(DRY=1 JUDGE_RC='' fill_day 1)"
  # A sprint of game with the row open and one done, and a queued sprint of app that has not started.
  jq -nc '[{project: "game", queued: false, tasks: [{id: "gm-9", state: "open"}, {id: "gm-8", state: "done"}]},
           {project: "app", queued: true, tasks: [{id: "ap-1", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  DRY=0 JUDGE_RC='' fill_day 1
  [ -n "$(qitem queued gm-9)" ] || fail "the sprint row was not queued first: $(ls "$AGENT_QUEUE_DIR/queued")"
  [ -z "$(qitem queued ap-1)" ] || fail "a queued sprint's row ranked as the open sprint's"
  grep -q '^tags:.*sprint' "$(qitem queued gm-9)" || fail "the item has no sprint tag: $(cat "$(qitem queued gm-9)")"
}

@test "sprint rank: an open-version row the window left out ranks as sprint once it unblocks, with no relock, after the committed row" {
  export DISPATCH_PROFILES=bnb
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row app human ap-1 "- [ ] fix(app): menu text #urgent $T <!-- id:ap-1 -->"
  # gm-7 waited #after/ a row that has since closed, so the lock left it out. It is #urgent and on the sheet
  # and its area sorts first (picks breaks a tie by area), so only the committed-first key puts gm-9 ahead.
  row game agent gm-7 "- [ ] fix(game): unblocked row #urgent $T <!-- id:gm-7 -->"
  row game agent gm-9 "- [ ] fix(game): committed row #high $T <!-- id:gm-9 -->"
  verdict game agent gm-7 dispatch S 1 boot
  verdict app human ap-1 dispatch S 1 menu
  verdict game agent gm-9 dispatch S 1 crash
  # NEGATIVE CONTROL: a sprint read from its snapshot alone ranks the unblocked row behind the other project's.
  jq -nc '[{project: "game", queued: false, tasks: [{id: "gm-9", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  assert_equal "$(picks_order)" 'gm-9 ap-1 gm-7'
  # The feed lists it under the open sprint's `uncommitted`: the next pass ranks it as sprint, no relock run.
  jq -nc '[{project: "game", queued: false, tasks: [{id: "gm-9", state: "open"}], uncommitted: ["gm-7", "gm-9"]},
           {project: "app", queued: true, tasks: [], uncommitted: ["ap-1"]}]' > "$NOTES_FIXTURE/board.sprints"
  assert_equal "$(picks_order)" 'gm-9 gm-7 ap-1'
  [[ "$(DRY=1 JUDGE_RC='' fill_day 4)" == *'open sprint, uncommitted'* ]] || fail "the why does not name it: $(DRY=1 JUDGE_RC='' fill_day 4)"
  DRY=0 JUDGE_RC='' fill_day 2
  grep -q '^tags:.*sprint' "$(qitem queued gm-7)" || fail "the uncommitted row's item has no sprint tag: $(cat "$(qitem queued gm-7)")"
}

@test "sprint-stalled: an open sprint row with no item, session or open gate for an hour trips, named with its verdict; gated, parent, started, human-lane and out-of-sprint rows do not; queued it clears (ar-4333)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): committed and unowned $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): waits on gm-1 $T #after/gm-1 <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] fix(game): left out at the lock, unowned $T <!-- id:gm-3 -->"
  row game agent gm-4 "- [ ] feat(game): a parent $T <!-- id:gm-4 -->"
  row game agent gm-5 "- [ ] fix(game): the parent's child #of/gm-4 $T #after/gm-1 <!-- id:gm-5 -->"
  row game agent gm-6 "- [/] fix(game): a session holds it $T <!-- id:gm-6 -->"
  row game agent gm-7 "- [ ] fix(game): not in the sprint $T <!-- id:gm-7 -->"
  row game human gm-8 "- [ ] fix(game): the human's own $T <!-- id:gm-8 -->"
  verdict game agent gm-1 skip
  jq -nc '[{project: "game", queued: false, tasks: [{id: "gm-1", state: "open"}, {id: "gm-2", state: "open"}, {id: "gm-4", state: "open"},
           {id: "gm-6", state: "doing"}, {id: "gm-8", state: "open"}], uncommitted: ["gm-3", "gm-5"]}]' > "$NOTES_FIXTURE/board.sprints"
  # The first sighting starts the clock: under the hour nothing trips.
  run cmd_sprint_stalled
  assert_success
  assert_output --partial '(2 unowned for less)'
  assert_equal "$(cut -f2 "$FLEET_DISPATCH_DIR/sprint-stalled.tsv" | paste -sd,)" 'gm-1,gm-3'
  age_sightings 61
  run cmd_sprint_stalled
  assert_failure
  assert_output --partial '  gm-1 (game, 61 min); last verdict skip: r'
  assert_output --partial '  gm-3 (game, uncommitted, 61 min); never judged'
  assert_line --index -1 '2 open sprint row(s) stalled: gm-1, gm-3 (fleet-dispatch suggest says why each waits)'
  for k in gm-2 gm-4 gm-5 gm-6 gm-7 gm-8; do refute_output --partial "  $k ("; done
  # Queued, the row is owned: it drops out, and the other still trips.
  board_item gm-1 "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  run cmd_sprint_stalled
  assert_failure
  refute_output --partial '  gm-1 ('
  assert_line --index -1 '1 open sprint row(s) stalled: gm-3 (fleet-dispatch suggest says why each waits)'
  # A row that leaves the sprint and comes back counts from its new sighting.
  jq -nc '[{project: "game", queued: false, tasks: [], uncommitted: []}]' > "$NOTES_FIXTURE/board.sprints"
  run cmd_sprint_stalled
  assert_success
  jq -nc '[{project: "game", queued: false, tasks: [], uncommitted: ["gm-3"]}]' > "$NOTES_FIXTURE/board.sprints"
  run cmd_sprint_stalled
  assert_success
  # A dispatch hold is on purpose: nothing trips, and the clock restarts.
  age_sightings 61
  stub agent-hold 'exit 1'
  run cmd_sprint_stalled
  assert_success
  assert_output --partial 'dispatch is held (agent-hold)'
  [ ! -e "$FLEET_DISPATCH_DIR/sprint-stalled.tsv" ] || fail "the sightings outlived the hold"
}

@test "sprint-stalled: a queue or gate read that fails is unreadable (rc 2), never a trip" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): unowned $T <!-- id:gm-1 -->"
  jq -nc '[{project: "game", queued: false, tasks: [{id: "gm-1", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  stub agent-queue 'exit 1'
  run cmd_sprint_stalled
  assert_failure 2
  assert_output --partial 'unreadable: agent-queue gate --all failed'
  unset GATES_LOADED
  stub_list='case "$1" in list) exit 1 ;; *) exec "'"$SANDBOX"'/bin/aq-real" "$@" ;; esac'
  sandbox_split_tool agent-queue
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/aq-real"
  stub agent-queue "$stub_list"
  run cmd_sprint_stalled
  assert_failure 2
  assert_output --partial 'unreadable: agent-queue list --json failed'
  # An empty worker table or a board feed with no sprints reads as no rows to cmd_candidates: rc 2, and
  # an hour of sightings that would trip survives it.
  stub agent-queue 'exec "'"$SANDBOX"'/bin/aq-real" "$@"'
  printf 'game\tgm-1\t%s\n' "$(( $(date +%s) - 61 * 60 ))" > "$FLEET_DISPATCH_DIR/sprint-stalled.tsv"
  cp "$DISPATCH_WORKERS" "$SANDBOX/workers.keep"
  echo '{}' > "$DISPATCH_WORKERS"
  run cmd_sprint_stalled
  assert_failure 2
  assert_output --partial 'unreadable: no workers in'
  cp "$SANDBOX/workers.keep" "$DISPATCH_WORKERS"
  cp "$SANDBOX/bin/notes" "$SANDBOX/notes.keep"
  stub notes 'case "$1" in board) echo "{\"rows\": []}" ;; *) exit 1 ;; esac'
  run cmd_sprint_stalled
  assert_failure 2
  assert_output --partial 'unreadable: notes board --json failed or has no sprints'
  grep -q "^game$(printf '\t')gm-1$(printf '\t')" "$FLEET_DISPATCH_DIR/sprint-stalled.tsv" || fail "an unreadable pass wiped the sightings"
  # Control: with both reads restored the same sightings trip.
  cp "$SANDBOX/notes.keep" "$SANDBOX/bin/notes"
  run cmd_sprint_stalled
  assert_failure 1
  assert_output --partial '  gm-1 (game, 61 min)'
}

@test "requested-stalled: a human-asked #requested agent row 72h or more old with no queue item trips, named with why; fresh, unrequested, agent-asked, started, queued, gated and held rows do not (ar-6888)" {
  NOTES_INGEST="$SANDBOX/ingest.jsonl"
  project game beta "$SANDBOX/repos/game"
  local old fresh; old=$(date -u -d '-4 days' +%F) fresh=$(date -u -d '-2 days' +%F)
  row game agent gm-1 "- [ ] fix(game): old ask, skipped #requested since:$old $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] fix(game): old ask, never judged #requested since:$old $T <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] fix(game): fresh ask #requested since:$fresh $T <!-- id:gm-3 -->"
  row game agent gm-4 "- [ ] fix(game): old, not asked for since:$old $T <!-- id:gm-4 -->"
  row game agent gm-5 "- [ ] fix(game): old ask an agent filed #requested since:$old $T <!-- id:gm-5 -->"
  row game agent gm-6 "- [/] fix(game): old ask a session holds #requested since:$old $T <!-- id:gm-6 -->"
  row game agent gm-7 "- [ ] fix(game): old ask, queued #requested since:$old $T <!-- id:gm-7 -->"
  row game agent gm-8 "- [ ] fix(game): old ask, waits on gm-1 #requested since:$old $T #after/gm-1 <!-- id:gm-8 -->"
  row game agent gm-9 "- [ ] feat(game): old ask, a parent #requested since:$old $T <!-- id:gm-9 -->"
  row game agent gm-10 "- [ ] fix(game): old ask, a child #requested since:$old $T #of/gm-9 #after/gm-1 <!-- id:gm-10 -->"
  row game agent gm-11 "- [ ] fix(game): old ask, a human hold #requested since:$old $T #hold/critical <!-- id:gm-11 -->"
  verdict game agent gm-1 skip
  jq -cn '{id: "gm-5", action: "added", want: "human", by: "agent", session_id: "s-1"}' > "$NOTES_INGEST"
  board_item gm-7 "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  run cmd_requested_stalled
  assert_failure 1
  assert_output --regexp '  gm-1 \(game, (9[6-9]|1[0-1][0-9])h\): .*; last verdict skip: r'
  assert_output --regexp '  gm-2 \(game, (9[6-9]|1[0-1][0-9])h\): .*; never judged'
  assert_line --index -1 '2 requested row(s) unstarted past 72h: gm-1, gm-2 (fleet-dispatch suggest says why each waits)'
  for k in gm-3 gm-4 gm-5 gm-6 gm-7 gm-8 gm-9 gm-10 gm-11; do refute_output --partial "  $k ("; done
  # Negative control: the same rows aged under the line trip nothing.
  sed -i "s/since:$old/since:$fresh/" "$NOTES_FIXTURE"/rows.game.agent
  run cmd_requested_stalled
  assert_success
  assert_output --partial 'no open requested row has sat 72h unstarted'
}

@test "requested-stalled: a row of an off project trips nothing (ar-7109), a dispatch hold is deliberate, and a failed read is unreadable (rc 2), never a trip (ar-6888)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): old ask #requested since:$(date -u -d '-4 days' +%F) $T <!-- id:gm-1 -->"
  DISPATCH_OFF_PROJECTS=game run cmd_requested_stalled
  assert_success
  assert_output 'every requested row past 72h is started, queued, held on purpose or on an off project'
  # NEGATIVE CONTROL: the project on, the same row is named
  DISPATCH_OFF_PROJECTS='' run cmd_requested_stalled
  assert_failure 1
  assert_output --regexp '  gm-1 \(game, [0-9]+h\): '
  stub agent-hold 'exit 1'
  run cmd_requested_stalled
  assert_success
  assert_output --partial 'dispatch is held (agent-hold)'
  stub agent-hold 'exit 0'
  cp "$SANDBOX/bin/notes" "$SANDBOX/notes.keep"
  stub notes 'case "$1" in board) echo "{}" ;; *) exit 1 ;; esac'
  run cmd_requested_stalled
  assert_failure 2
  assert_output --partial 'unreadable: notes board --json failed or has no rows'
  cp "$SANDBOX/notes.keep" "$SANDBOX/bin/notes"
  # A candidates read that fails is unreadable, not "dispatch does not list it" for every row.
  cmd_candidates() { return 1; }
  run cmd_requested_stalled
  assert_failure 2
  assert_output --partial 'unreadable: fleet-dispatch candidates failed'
  unset -f cmd_candidates; source "$REPO_ROOT/.local/src/fleet-dispatch/lib/row-facts.sh"
  stub agent-queue 'exit 1'
  run cmd_requested_stalled
  assert_failure 2
}

@test "requested-stalled: a #plan row says inbox-plan is off when the human switched it off; on, it only waits on it (ar-6987)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] fix(game): old ask #requested since:$(date -u -d '-4 days' +%F) $T <!-- id:gm-1 -->"
  cmd_candidates() { jq -cn '{project: "game", lane: "agent", key: "gm-1", plan: true}'; }
  stub agentctl '[ "$1 $2" = "enabled inbox-plan" ] && { echo "inbox-plan is off (ENABLED=no); agentctl enable inbox-plan turns it on" >&2; exit 1; }; exit 0'
  run cmd_requested_stalled
  assert_failure 1
  assert_output --regexp '  gm-1 \(game, [0-9]+h\): #plan, waits on inbox-plan, but inbox-plan is off \(ENABLED=no\), agentctl enable inbox-plan turns it on; never judged'
  # Negative control: with the runner on, the row only waits on it.
  stub agentctl 'exit 0'
  run cmd_requested_stalled
  assert_failure 1
  assert_output --regexp '  gm-1 \(game, [0-9]+h\): #plan, waits on inbox-plan; never judged'
  unset -f cmd_candidates; source "$REPO_ROOT/.local/src/fleet-dispatch/lib/row-facts.sh"
}

@test "idle pool rank: fill reads the pool from prometheus and picks a row on an idle pool ahead of another project's on a tie, naming and logging it; a busy pool or no knob gives no boost" {
  export DISPATCH_PROFILES=bnb DISPATCH_CLASSES="$SANDBOX/classes.json"
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  # These fixture rows carry no feed rank, so they tie, and app sorts before game: only the term puts game's first.
  row app human ap-1 "- [ ] fix(app): menu text #high $T <!-- id:ap-1 -->"
  row game human gm-9 "- [ ] fix(game): crash on load #high $T <!-- id:gm-9 -->"
  verdict app human ap-1 dispatch S 1 menu
  verdict game human gm-9 dispatch S 1 crash
  pool_prom
  echo '{"idle_pool": {"pools": ["unity"], "busy_below": 0.5}}' > "$DISPATCH_CLASSES"
  # Negative controls: a busy pool (12 of 14), then an idle one with no knob, leave app's row first.
  echo 12 > "$NOTES_FIXTURE/busy"
  [ "$(picks_order)" = "ap-1 gm-9" ] || fail "busy pool: $(picks_order)"
  grep -q 'cc:pool_busy{pool=~"unity"} / cc:pool_slots{pool=~"unity"} < 0.5' "$NOTES_FIXTURE/curl.log" || fail "idle query: $(cat "$NOTES_FIXTURE/curl.log")"
  echo 3 > "$NOTES_FIXTURE/busy"
  [ "$(DISPATCH_CLASSES=/dev/null picks_order)" = "ap-1 gm-9" ] || fail "no knob: $(DISPATCH_CLASSES=/dev/null picks_order)"
  [ "$(picks_order)" = "gm-9 ap-1" ] || fail "idle pool: $(picks_order)"
  [[ "$(DRY=1 JUDGE_RC='' fill_day 1)" == *"gm-9 [idle pool unity,"* ]] || fail "why: $(DRY=1 JUDGE_RC='' fill_day 1)"
  # A real pick logs the term.
  DRY=0 JUDGE_RC='' fill_day 1
  [ -n "$(qitem queued gm-9)" ] || fail "gm-9 was not queued: $(ls "$AGENT_QUEUE_DIR/queued")"
  grep -q 'rank term idle pool unity: game human row gm-9' "$FLEET_DISPATCH_JOURNAL" || fail "no rank-term log line: $(cat "$FLEET_DISPATCH_JOURNAL")"
}

@test "idle pool rank: the term breaks ties inside one head of the feed rank (due, priority, #requested), above age, and moves no row past another head; with no pool idle the feed order stands" {
  # frank is head * 1e6 + created day (notes-cli Rank::key): head 19 #urgent, 21 #high, 23 #low, no due date.
  r() { jq -cn --arg k "$1" --arg p "$2" --argjson fr "$3" --arg pi "$4" \
        '{project: $p, stage: "beta", lane: "human", key: $k, frank: $fr} + (if $pi != "" then {pool_idle: $pi} else {} end)'; }
  rows=$(r ap-1 app 21020000 ''; r gm-9 game 21020010 unity; r gm-7 game 23019000 unity; r ap-2 app 19020020 ''; r ap-3 app 21020005 '')
  order() { jq -sr "$RANK_JQ"'rank | map(.key) | join(" ")'; }
  assert_equal "$(order <<<"$rows")" "ap-2 gm-9 ap-1 ap-3 gm-7"
  # Negative control: no row on an idle pool, so the feed's own order.
  assert_equal "$(jq -c 'del(.pool_idle)' <<<"$rows" | order)" "ap-2 ap-1 ap-3 gm-9 gm-7"
}

@test "runnable: a board item is runnable while the human is here, red or plain, and counts from when it was queued" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug p --from board:game:p "plain"
  agent-queue add --project game --slug r --from board:game:r --tags 'red cause:ab12' "red one"
  stub fleet-presence 'echo here 0 x'
  run next_items
  assert_success
  assert_equal "$(jq -r .slug <<<"$output" | sort | tr '\n' ' ')" 'p r '
  assert_equal "$(jq -r 'select(.t == (.queued | fromdateiso8601)) | .slug' <<<"$output" | sort | tr '\n' ' ')" 'p r '
}
