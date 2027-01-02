#!/usr/bin/env bats
# fleet-bench, the work chain continued from fleet_bench_chain.bats: the release link, every KPI past its bound on a fixture that breaks its link, and the chain-<key> fix watermarks.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.

load 'common'
bats_require_minimum_version 1.5.0

@test "chain: the release link counts a sheet project or a prod app its tag owns a day past its cut, and a sheet off its tag" {
  chain_fixture
  # tools ships v1.2.3 by tag; game has no tag, so its sheet counter owns it, typed game or not
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  jq -n --arg p "$SANDBOX/tools" '{paths: {($p): "tools"}, trackers: {game: {}, tools: {}}}' > "$PROJECT_MAP_FILE"
  typed() { jq --arg n "$1" --arg t "$2" '.trackers[$n].type = $t' "$PROJECT_MAP_FILE" > "$PROJECT_MAP_FILE.x" && mv "$PROJECT_MAP_FILE.x" "$PROJECT_MAP_FILE"; }
  repo() { git -C "$SANDBOX/tools" -c user.email=t@t -c user.name=t "$@"; }
  mkdir "$SANDBOX/tools"; repo init -q; repo commit -q --allow-empty -m a; repo tag v1.2.3
  cp "$PJSON" "$PJSON.ok"
  rel() { # $1=game's due_on (- for not due) $2=tools' sheet version
    jq -c --arg d "$1" --arg v "$2" '(.[] | select(.name == "game")) += {profile: "bnb", version: "v0.3.0",
        release: (if $d == "-" then {due: false} else {due: true, due_on: $d} end)}
      | (.[] | select(.name == "tools")) += {profile: "bnb", version: $v}' "$PJSON.ok" > "$PJSON"
  }
  yesterday=$(date -d "@$((T0 - 86400))" +%F) today=$(date -d "@$T0" +%F)
  # due, and a pass has had all day to cut it; typed game counts the same (ar-3450: three focus
  # games sat uncut for weeks while this read skipped a game with no tag of its own)
  typed game game; rel "$yesterday" v1.2.4
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'release_overdue 1 (max 0)'
  run "$SUBJECT" chain
  assert_line "release_overdue: bnb/game v0.3.0 due since $yesterday"
  # a profile with automation = false is no fleet debt
  jq -c '(.[] | select(.name == "game")).automation = false' "$PJSON" > "$PJSON.x" && mv "$PJSON.x" "$PJSON"
  run "$SUBJECT" chain --check
  assert_success
  # due today, or not due: no count
  rel "$today" v1.2.4
  run "$SUBJECT" chain --check
  assert_success
  # the sheet behind its tag, or further ahead than its next release, is drift; at the tag (roll
  # pending), or a next open version above it (a patch, a minor, the next major), is not
  rel - v1.2.2
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'version_tag_drift 1 (max 0)'
  run "$SUBJECT" chain
  assert_line 'version_tag_drift: bnb/tools sheet v1.2.2, tag v1.2.3'
  rel - v1.5.0
  run "$SUBJECT" chain --check
  assert_failure 1
  for v in v1.2.3 v1.2.4 v1.3.0 v2.0.0; do
    rel - "$v"
    run "$SUBJECT" chain --check
    assert_success
  done
  # a tag that is not vX.Y.Z counts as nothing
  repo tag -d v1.2.3; repo tag v0.0.1-dev-baseline; rel - v1.3.0
  run "$SUBJECT" chain --check
  assert_success
  # a human target wins over the cadence: past it counts for any owner, a future one quiets a due cadence
  repo tag v1.2.3
  target() { jq -c --arg n "$1" --arg on "$2" '(.[] | select(.name == $n)) += {target_version: "v1.3.0", target_on: $on}' "$PJSON" > "$PJSON.x" && mv "$PJSON.x" "$PJSON"; }
  rel - v1.2.4; target tools "$yesterday"
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'release_overdue 1 (max 0)'
  run "$SUBJECT" chain
  assert_line "release_overdue: bnb/tools v1.3.0 targeted for $yesterday"
  rel - v1.2.4; target tools "$today"
  run "$SUBJECT" chain --check
  assert_success
  rel "$yesterday" v1.2.4; target game "$today"
  run "$SUBJECT" chain --check
  assert_success
  # a prod app its tag owns, due a day past its cadence with no tag, counts; the same project at
  # another stage, or of another type, does not (wave-roll cannot cut a tag-owned version)
  tagdue() { jq -c --arg d "$yesterday" --arg s "$1" '(.[] | select(.name == "tools")) += {stage: $s, release: {due: true, due_on: $d}}' "$PJSON" > "$PJSON.x" && mv "$PJSON.x" "$PJSON"; }
  rel - v1.2.4; tagdue beta; typed tools app
  run "$SUBJECT" chain --check
  assert_success
  rel - v1.2.4; tagdue prod; typed tools game
  run "$SUBJECT" chain --check
  assert_success
  rel - v1.2.4; tagdue prod; typed tools app
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'release_overdue 1 (max 0)'
  run "$SUBJECT" chain
  assert_line "release_overdue: bnb/tools v1.2.4 untagged, due since $yesterday"
  # a tag that already ships the open version is a pending roll, not an untagged release
  rel - v1.2.3; tagdue prod
  run "$SUBJECT" chain --check
  assert_success
  # not due, or a human target still ahead, counts nothing
  rel - v1.2.4; jq -c '(.[] | select(.name == "tools")) += {stage: "prod", release: {due: false}}' "$PJSON" > "$PJSON.x" && mv "$PJSON.x" "$PJSON"
  run "$SUBJECT" chain --check
  assert_success
  rel - v1.2.4; tagdue prod; target tools "$today"
  run "$SUBJECT" chain --check
  assert_success
  # an unreadable project list reads ?, never 0
  BENCH_PROJECTS_CMD=false run "$SUBJECT" chain --json
  assert_equal "$(jq -c '[.release_overdue["7d"], .version_tag_drift["7d"]]' <<<"$output")" '[null,null]'
}

@test "chain: each KPI goes past its bound on a fixture that breaks its link, and only that one" {
  chain_fixture
  cp "$SANDBOX/items.jsonl" "$SANDBOX/items.ok"; cp "$DONE" "$DONE.ok"; cp "$BJSON" "$BJSON.ok"; cp "$PJSON" "$PJSON.ok"
  restore() { cp "$SANDBOX/items.ok" "$SANDBOX/items.jsonl"; cp "$DONE.ok" "$DONE"; cp "$BJSON.ok" "$BJSON"; cp "$PJSON.ok" "$PJSON"
              printf '# scanned %s night 20261107 on h\nPASS  map is valid JSON\n' "$BENCH_NOW" > "$BENCH_DOCTOR_LAST"; }
  check() { run "$SUBJECT" chain --check; assert_failure 1; assert_output "$1"; restore; }
  # a merged PR no item names
  ci_row '{repo: "o/r", number: 8, session_id: "h1", merged_epoch: ($t - 3600), ci_red: 0}'
  check 'untracked_merged_prs 1 (max 0)'
  sed -i '$d' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  # a bare number names no repo, so it credits nothing
  sed -i 's|o/other#9|9|' "$DONE"
  check 'untracked_merged_prs 1 (max 0)'
  # a started row no active item names
  orphan_row
  check 'board_orphan_started 1 (max 0)'
  # under the orphan pass's DISPATCH_REAP_GRACE a row counts only once seen orphaned on every count for the grace, the
  # pass's own first-sighting rule: one read of the queue and the board can catch a row between two writes (an item done
  # before agent-land closes its row, a start before its add, a gated owner missing from one board read; ar-6517, 8 fixes
  # that each carved out one window). Fresh sightings wait; the aged fixture above already cleared it.
  seen="$FLEET_BENCH_DIR/chain.orphans.tsv"
  rm -f "$seen"; orphan_row fresh
  run "$SUBJECT" chain --check
  assert_success
  assert_equal "$(cat "$seen")" "$(printf '%s\ngame:g-5\t%s' "$T0" "$T0")"
  BENCH_NOW=$((T0 + 300)) run "$SUBJECT" chain --check
  assert_success
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'board_orphan_started 1 (max 0)'
  # the table names the row it counts, so the watch's next fixer reads it, not a bare count
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" chain
  assert_line 'board_orphan_started: game:g-5'
  # a count that reads it owned drops the sighting, so an orphan read after that starts over
  restore
  BENCH_NOW=$((T0 + 700)) run "$SUBJECT" chain --check
  assert_success
  assert_equal "$(cat "$seen")" $((T0 + 700))
  orphan_row fresh
  BENCH_NOW=$((T0 + 900)) run "$SUBJECT" chain --check
  assert_success
  # a sighting from a count CHAIN_ORPHAN_GAP_S (2h) or more ago restarts: the counts between say nothing of the row;
  # under it, the sighting holds (negative control)
  printf '%s\ngame:g-5\t%s\n' $((T0 - 7200)) $((T0 - 7200)) > "$seen"
  run "$SUBJECT" chain --check
  assert_success
  printf '%s\ngame:g-5\t%s\n' $((T0 - 3600)) $((T0 - 7200)) > "$seen"
  check 'board_orphan_started 1 (max 0)'
  rm -f "$BENCH_INGEST"
  # while a store sync is behind (store-sync-fresh's probe fails), a row closed on another host reads as an orphan here,
  # so the KPI is unreadable, never a trip, and says which sync (ar-6517: razer-laptop's notes stalled 11:08 to 16:54)
  orphan_row
  printf '#!/usr/bin/env bash\necho "this machine: store sync current: last COMPLETE 0 min ago (limit 30)"\necho "notes store sync stuck: a merge conflict"\nexit 1\n' > "$SANDBOX/bin/sync-stub"
  chmod +x "$SANDBOX/bin/sync-stub"
  BENCH_SYNC_CMD=sync-stub run "$SUBJECT" chain --check
  assert_failure 2
  assert_output --partial 'board_orphan_started: not counted while a store sync is behind (store-sync-fresh): notes store sync stuck: a merge conflict'
  assert_output --partial 'unreadable: board_orphan_started '
  refute_output --partial 'board_orphan_started 1'
  BENCH_SYNC_CMD=sync-stub run "$SUBJECT" chain
  assert_line 'board_orphan_started: not counted while a store sync is behind (store-sync-fresh): notes store sync stuck: a merge conflict'
  # a probe that cannot say (only unreadable, or it did not run) is no proof of a sync behind: the row still counts
  printf '#!/usr/bin/env bash\necho "unreadable: /x/sync.log is missing"\nexit 1\n' > "$SANDBOX/bin/sync-stub"
  for probe in sync-stub no-such-probe; do
    BENCH_SYNC_CMD=$probe run "$SUBJECT" chain --check
    assert_failure 1
    assert_line 'board_orphan_started 1 (max 0)'
    assert_line --partial "board_orphan_started: counted, the store sync probe could not say ($probe exit"
  done
  # current again, the same row counts
  check 'board_orphan_started 1 (max 0)'
  # a plan row an active item's plan owns (dispatch queued it as the plan's chain) and a row an item takes are
  # owned, as the orphan pass reads them (row_owned); the same plan row with no item on its plan is an orphan (ar-6517)
  plan_row='{project: "game", owner: "agent", state: "doing", id: "g-6", type: "feat", tags: ["of/g-0"],
             details: ["Run the open phases of the approved plan /p/x.md in order, one PR each."]}'
  jq -c ".rows += [$plan_row, {project: \"game\", owner: \"agent\", state: \"doing\", id: \"g-7\", type: \"fix\", tags: [\"of/g-0\"]}]" "$BJSON.ok" > "$BJSON"
  item x-p2 queued normal auto:plan-row '{"plan": "/p/x.md", "row": "game:g-8", "takes": "game:g-7"}' >> "$SANDBOX/items.jsonl"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # a gated board row holding a phase of that plan owns it too
  jq -c ".rows += [$plan_row, {project: \"game\", owner: \"agent\", state: \"open\", id: \"g-9\", type: \"fix\", tags: [\"of/g-0\", \"after/g-6\"],
                   details: [\"Phase 3 of the plan /p/x.md: the last step.\"]}]" "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --check
  assert_success
  restore
  jq -c ".rows += [$plan_row]" "$BJSON.ok" > "$BJSON"
  printf '%s\ngame:g-6\t%s\n' "$T0" "$((T0 - 600))" > "$seen"
  check 'board_orphan_started 1 (max 0)'
  # a merged item whose row is still open
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  check 'merged_open_rows 1 (max 0)'
  # the table names the row and its item, alone and under the whole chain (ar-13397)
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --kpi merged_open_rows
  assert_line --regexp '^merged_open_rows: game:g-2 \(item [^)]+\)$'
  run "$SUBJECT" chain
  assert_line --regexp '^merged_open_rows: game:g-2 \(item [^)]+\)$'
  restore
  # that row reopened after the item finished is a new open (a watch row's next trip), not a lost close;
  # one reopened before it still counts, and a cancelled item never closes its row (ar-6521)
  open_g2() { jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"; }
  reopened() { printf '{"ts":"%s","action":"reopened","from":"game","lane":"agent","id":"g-2"}\n' "$1" > "$BENCH_INGEST"; }
  open_g2; jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE.ok" > "$DONE"; reopened 2026-10-27T05:00:00.25-08:00
  run "$SUBJECT" chain --check
  assert_success
  open_g2; jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE.ok" > "$DONE"; reopened 2026-10-27T03:00:00-08:00
  check 'merged_open_rows 1 (max 0)'
  rm -f "$BENCH_INGEST"
  # a reopen another host wrote is not in this host's record: the row's reopened: marker token says it (ar-6521:
  # the workstation reopened ar-4272, razer-laptop's count read a lost close); one stamped before the finish counts
  stamped() { jq -c --arg m "id:g-2 reopened:$1" '.rows += [{project: "game", owner: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"], marker: $m}]' "$BJSON.ok" > "$BJSON"; }
  stamped 2026-10-27T12:00:30Z; jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE.ok" > "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  stamped 2026-10-27T11:59:59Z; jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE.ok" > "$DONE"
  check 'merged_open_rows 1 (max 0)'
  open_g2; jq -c '.status = "cancelled" | .outcome = "cancelled"' "$DONE.ok" > "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  # an item finished before the watch's fix watermark is the fixed red's, not a new lost close (ar-6521: ar-5591,
  # reopened on razer-laptop before reopen stamped, re-tripped the watch when the lease moved to the workstation)
  open_g2; jq -c '.finished = "2026-10-27T12:00:00Z"' "$DONE.ok" > "$DONE"
  SENTINEL_SINCE=$(date -d 2026-10-27T12:00:01Z +%s) run "$SUBJECT" chain --check
  assert_success
  # the watch's own probe (--kpi, through the snapshot) counts under its watermark too, beside an hour's count without one
  run "$SUBJECT" chain --check --kpi merged_open_rows
  assert_failure 1
  SENTINEL_SINCE=$(date -d 2026-10-27T12:00:01Z +%s) run "$SUBJECT" chain --check --kpi merged_open_rows
  assert_success
  # NEGATIVE CONTROL: one finished at or after the watermark still counts
  SENTINEL_SINCE=$(date -d 2026-10-27T12:00:00Z +%s) run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'merged_open_rows 1 (max 0)'
  SENTINEL_SINCE=$(date -d 2026-10-27T12:00:00Z +%s) run "$SUBJECT" chain --check --kpi merged_open_rows
  assert_failure 1
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  # an item finished within the reap's grace (DISPATCH_REAP_GRACE, 600 here) is a landing still running: agent-land closes
  # its row just after the move to done (ar-6521: ar-7720 done 04:24:45Z, row closed 04:24:59Z, a count at 04:24:51Z read 1)
  fin_at() { open_g2; jq -c --arg f "$(date -u -d "@$((T0 - $1))" +%FT%TZ)" '.finished = $f' "$DONE.ok" > "$DONE"; }
  fin_at 599
  run "$SUBJECT" chain --check
  assert_success
  # NEGATIVE CONTROL: one finished the whole grace ago is a lost close
  fin_at 600
  check 'merged_open_rows 1 (max 0)'
  # A landing finished a second ago still owns its close.
  fin_at 1
  run "$SUBJECT" chain --check
  assert_success
  # a row another active item still works is that item's to close: agent-land leaves it open for that
  # landing (row_worker); once that item is gone the row counts again (ar-6521: ar-7212, #4377)
  restore; open_g2; item g2-again running high human '{"row":"game:g-2","session":"lab:s2"}' >> "$SANDBOX/items.jsonl"
  run "$SUBJECT" chain --check
  assert_success
  # so is one another item takes (row_worker reads takes: too), matched without case
  restore; open_g2; item g9 running high human '{"row":"game:g-9","takes":"Game:G-2","session":"lab:s9"}' >> "$SANDBOX/items.jsonl"
  run "$SUBJECT" chain --check
  assert_success
  restore; open_g2
  check 'merged_open_rows 1 (max 0)'
  # a row an open child names as its #of/ parent waits on that child: ptask done refuses its close (ar-6771).
  # The feed's open_of counts the child in any release, while .rows holds only the open one (ar-6521: ar-5600 in
  # #v0.3.1 held ar-1836 open); a child of another row frees nothing
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}] | .open_of = {"g-2": 1}' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --check
  assert_success
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]}] | .open_of = {"g-3": 1}' "$BJSON.ok" > "$BJSON"
  check 'merged_open_rows 1 (max 0)'
  # a feed with no open_of (a notes built before it) knows no parent: unreadable, never a guess either way
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "g-2", type: "fix", tags: ["of/g-0"]},
    {project: "game", owner: "agent", state: "open", id: "g-9", type: "fix", tags: ["of/g-2"]}] | del(.open_of)' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --check
  assert_failure 2
  assert_output 'unreadable: merged_open_rows could not be counted'
  restore
  # an item still in review an hour after its one PR merged is counted with the rest and named, and its store unread is no count
  item stuck review high human '{"row":"game:g-7","session":"lab:s7","pr":"o/r#77"}' >> "$SANDBOX/items.jsonl"
  merged_at() { jq -cn --arg m "$(date -u -d "@$((T0 - $1))" +%FT%TZ)" '[{repo: "o/r", number: 77, merged_at: $m}]' > "$MERGED"; }
  merged_at 3601
  run "$SUBJECT" chain --kpi merged_open_rows
  assert_line 'merged_open_rows: game:g-7 (item stuck)'
  check 'merged_open_rows 1 (max 0)'
  item stuck review high human '{"row":"game:g-7","session":"lab:s7","pr":"o/r#77"}' >> "$SANDBOX/items.jsonl"
  # NEGATIVE CONTROL: one merged 10 minutes ago is a landing still running
  merged_at 600
  run "$SUBJECT" chain --check
  assert_success
  : > "$MERGED"
  run "$SUBJECT" chain --check
  assert_failure 2
  assert_output 'unreadable: merged_open_rows could not be counted'
  echo '[]' > "$MERGED"
  restore
  # a running item no session owns
  item lost running high human '{"pr":"o/r#7"}' >> "$SANDBOX/items.jsonl"
  check 'ownerless_running 1 (max 0)'
  # one in review/ on its open PR with no session counts too, and the table names it (#909, #910)
  item parked review high human '{"pr":"o/r#8"}' >> "$SANDBOX/items.jsonl"
  run "$SUBJECT" chain
  assert_line 'ownerless_running: parked'
  check 'ownerless_running 1 (max 0)'
  # an open epic whose every leaf is done, waiting on proof of its outcome
  jq -c '.[0].epics[0].open = 0' "$PJSON.ok" > "$PJSON"
  check 'landed_unverified 1 (max 0)'
  # one a second rollup lists too (the playground's lists each game epic it holds leaves of) counts once (ar-8037)
  jq -c '.[0].epics[0].open = 0 | . + [{name: "playground", epics: [.[0].epics[0] | .done = 1]}]' "$PJSON.ok" > "$PJSON"
  check 'landed_unverified 1 (max 0)'
  # negative controls (ar-6771): a standing epic stays open by design, and an open leaf in another project
  # is one the per-project rollup cannot see
  jq -c '.[0].epics[0] += {open: 0, standing: true}' "$PJSON.ok" > "$PJSON"
  run "$SUBJECT" chain --check
  assert_success
  jq -c '.[0].epics[0].open = 0' "$PJSON.ok" > "$PJSON"
  jq -c '.rows += [{project: "tools", owner: "agent", state: "open", id: "t-8", parent: "g-0", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # the doctor failed a check
  printf '# scanned %s night 20261107 on h\nPASS  map is valid JSON\nFAIL  line 4: an epic belongs on the human sheet\n' "$BENCH_NOW" > "$BENCH_DOCTOR_LAST"
  check "$(printf '%s\n' 'doctor_fail 1 (max 0)' 'RED  line 4: an epic belongs on the human sheet')"
  # an open row whose #of/ parent is no open row
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "g-8", parent: "g-9", tags: ["of/g-9"]}]' "$BJSON.ok" > "$BJSON"
  check 'orphan_request_rows 1 (max 0)'
  # negative control: a parent open in another project is a link, ptask keeps it as written (ar-6771: ar-2487)
  jq -c '.rows += [{project: "tools", owner: "agent", state: "open", id: "t-8", parent: "g-0", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # negative control: a parent the open-version feed lacks but a later release holds open is a link (ar-6747)
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "g-8", parent: "g-9", tags: ["of/g-9"]}]' "$BJSON.ok" > "$BJSON"
  printf '{"rows":[{"project":"game","id":"g-9","state":"open","version":"v9.0.0"}]}\n' > "$SANDBOX/ids.json"
  run "$SUBJECT" chain --check
  assert_success
  # an unreadable lookup is no count, never a guess
  BENCH_BOARD_IDS_CMD=false run "$SUBJECT" chain --json
  run jq -c '.orphan_request_rows["7d"]' <<<"$output"
  assert_output 'null'
  printf '{"rows":[]}\n' > "$SANDBOX/ids.json"
  restore
  # an open row a merged item names as its subject while it worked another row
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"ga-3: the fix","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain
  assert_line 'orphan_request_rows: game:ga-3 (fin3 landed it)'
  check 'orphan_request_rows 1 (max 0)'
  # negative control: an id the title only mentions is no subject
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"fix: the part after ga-3","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # negative control: an id in brackets mid-title only mentions it too, as agent-queue named_row reads it (ar-5461)
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"fix: move (ga-3) aside and more","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # and one that ends the title is its subject
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"fix: the part [ga-3].","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain
  assert_line 'orphan_request_rows: game:ga-3 (fin3 landed it)'
  restore
  # negative control: an epic named in brackets closes on its leaves, and `<id> P<n>:` is one phase
  # of that row's plan, so neither is a row the item landed (ar-6522: hc-183, ucp-2145)
  jq -c '.rows += [{project: "game", owner: "human", state: "open", id: "ga-5", type: "epic", tags: []}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"fix: the part (ga-5)","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  restore
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin4 done high board:game:g-4 '{"title":"ga-3 P3: one phase","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # and a first word with no phase colon after it is still the subject
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin4 done high board:game:g-4 '{"title":"ga-3 p95 latency fix","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain
  assert_line 'orphan_request_rows: game:ga-3 (fin4 landed it)'
  restore
  # an empty title falls through to the task's first line, as agent-queue named_row does
  jq -c '.rows += [{project: "game", owner: "agent", state: "open", id: "ga-3", tags: ["of/g-0"]}]' "$BJSON.ok" > "$BJSON"
  item fin3 done high board:game:g-4 '{"title":"","task":"ga-3: the fix\nthe rest","merged":"def456"}' >> "$DONE"
  run "$SUBJECT" chain
  assert_line 'orphan_request_rows: game:ga-3 (fin3 landed it)'
  # negative control: a row an active item works is that item's to move, no orphan (apo-119, 2026-11-11)
  item ga3 running high human '{"row":"game:ga-3","session":"s1"}' >> "$SANDBOX/items.jsonl"
  run "$SUBJECT" chain --check
  assert_success
  restore
  # the judge skipped an open row for a split over 24h ago, and nothing split it
  jq -cn --arg at "$(date -d "@$((T0 - 90000))" +%FT%T%:z)" '{project: "tools", owner: "agent", key: "t-1", verdict: "skip", rule: "too-big", plan: true, at: $at}' > "$VERDICTS"
  run "$SUBJECT" chain
  assert_line --partial 'next_up_blocked: skipped for a split over 24h ago, oldest first: tools:t-1 (too-big '
  check 'next_up_blocked 1 (max 0)'
  # negative control: a skip that waits on the human is no split dispatch could take
  jq -cn --arg at "$(date -d "@$((T0 - 90000))" +%FT%T%:z)" '{project: "tools", owner: "agent", key: "t-1", verdict: "skip", rule: "needs-person", plan: false, at: $at}' > "$VERDICTS"
  run "$SUBJECT" chain --check
  assert_success
  # and verdicts that cannot be read are ?, never 0
  BENCH_VERDICTS_CMD=false run "$SUBJECT" chain --json
  run jq -c '.next_up_blocked["7d"]' <<<"$output"
  assert_output 'null'
  # closed rows past the Done window in a project the sweep manages
  jq -c '.projects[0].done_old = 2' "$BJSON.ok" > "$BJSON"
  check 'done_inline_old 2 (max 0)'
  # and a feed from a notes that predates done_old reads ?, never 0
  jq -c 'del(.projects[].done_old)' "$BJSON.ok" > "$BJSON"
  run "$SUBJECT" chain --json
  run jq -c '.done_inline_old["7d"]' <<<"$output"
  assert_output 'null'
}

@test "chain: resolved chain-<key> watches with their own fix watermarks run no full chain count each, only the sections that read the watermark (ar-8221)" {
  chain_fixture
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  local w k
  for w in 60 120 180; do
    for k in untracked_merged_prs merged_open_rows reds_unfixed; do
      SENTINEL_SINCE=$((T0 - w)) run "$SUBJECT" chain --check --kpi "$k"
      [ "$status" -le 2 ] || fail "$k: exit $status: $output"
    done
    # the watermark's file holds the sections that read it and nothing else: no lead-time, pipeline or local section ran
    assert_equal "$(head -1 "$FLEET_BENCH_DIR/chain.$((T0 - w)).counts")" "$T0"
    grep -q '^untracked_merged_prs=' "$FLEET_BENCH_DIR/chain.$((T0 - w)).counts" || fail "no untracked_merged_prs in the count for $w"
    grep -q '^reds_unfixed=' "$FLEET_BENCH_DIR/chain.$((T0 - w)).counts" || fail "no reds_unfixed in the count for $w"
    ! grep -qE '^(request_to_live_h|doctor_fail|chain_drift)=' "$FLEET_BENCH_DIR/chain.$((T0 - w)).counts" || fail "a full count ran for the watermark $w"
  done
  [ ! -e "$FLEET_BENCH_DIR/chain.0.counts" ] || fail "a watermark probe of fix keys took the full count"
  # a key no watermark changes still reads the one full count, taken once for any number of watermarks
  SENTINEL_SINCE=$((T0 - 60)) run "$SUBJECT" chain --check --kpi doctor_fail
  [ "$status" -le 2 ] || fail "doctor_fail: exit $status: $output"
  assert_equal "$(head -1 "$FLEET_BENCH_DIR/chain.0.counts")" "$T0"
  # a probe naming a fix key and another key under a watermark grades both: the other from the full count, the fix key from its own
  cp "$BJSON" "$BJSON.ok" && orphan_row
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  SENTINEL_SINCE=$((T0 - 60)) run "$SUBJECT" kpi --check '^(board_orphan_started|merged_open_rows)$'
  assert_failure 1
  assert_output --partial 'board_orphan_started 1 '
  refute_output --partial 'unreadable'
  grep -q '^board_orphan_started=1$' "$FLEET_BENCH_DIR/chain.0.counts" || fail "the full count lacks the other key"
}

@test "chain: only the links and reds sections read the fix watermark, so CHAIN_FIX_KEYS names each chain KPI it changes (ar-7458)" {
  # a snapshot hands a key outside CHAIN_FIX_KEYS the count taken with no watermark; a new reader must name its keys there
  # the sections live in chain_run.rs, and links in chain_links.rs
  local rs="$REPO_ROOT/.local/src/fleet/src/bench/native" readers
  readers=$(awk '/^(pub(\(super\))? )?fn / { fn = $0; sub(/.*fn /, "", fn); sub(/[(<].*/, "", fn) } !/^ *\/\// && !/r\.fix = / && /r\.fix/ { print fn }' "$rs/chain_run.rs" "$rs/chain_links.rs" | sort -u | tr '\n' ' ')
  assert_equal "$readers" "links reds "
  grep -qF 'const FIX: [&str; 2] = ["links", "reds"];' "$rs/chain_run.rs" || fail "the fix-only count no longer runs exactly the sections that read the watermark"
  grep -qF 'pub const CHAIN_FIX_KEYS: &str = "untracked_merged_prs merged_open_rows reds_unfixed";' "$rs/conf.rs" || fail "CHAIN_FIX_KEYS changed: walk the new keys in the watermark test above"
}

@test "chain: SENTINEL_SINCE starts the merged-PR links at a watch's fix, and a PR merged after the fix still trips (negative control)" {
  chain_fixture
  # an untracked PR merged two days back trips the chain
  ci_row '{repo: "o/r", number: 8, session_id: "h1", merged_epoch: ($t - 150000), ci_red: 0}'
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'untracked_merged_prs 1 (max 0)'
  # its fix merged 36h back: the PR before it no longer counts
  export SENTINEL_SINCE=$((T0 - 129600))
  run "$SUBJECT" chain --check
  assert_success
  # NEGATIVE CONTROL: one merged after the fix still counts
  ci_row '{repo: "o/r", number: 10, session_id: "h1", merged_epoch: ($t - 3600), ci_red: 0}'
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'untracked_merged_prs 1 (max 0)'
}

@test "board_orphan_started: kpi, chain and ledger print one reading in one run, held, behind or none (ar-12833)" {
  # orphans.rs `started` is its one reader: on 2026-12-31 one run printed null in kpi, 1 in chain and 0 in ledger
  chain_fixture
  cp "$BJSON" "$BJSON.ok"
  # agree <want> -- chain --json, kpi --json --live and ledger --live, read now, print <want>
  agree() {
    local chain kpi ledger
    run --separate-stderr "$SUBJECT" chain --json
    chain=$(jq -c '.board_orphan_started["7d"]' <<<"$output")
    run --separate-stderr "$SUBJECT" kpi --json --live
    kpi=$(jq -c '.board_orphan_started["7d"]' <<<"$output")
    run --separate-stderr "$SUBJECT" ledger --live
    ledger=$(sed -n 's/^board_orphan_started=//p' <<<"$output")
    assert_equal "chain=$chain kpi=$kpi ledger=$ledger" "$1"
  }
  orphan_row
  agree 'chain=1 kpi=1 ledger=1'
  run "$SUBJECT" chain
  assert_line 'board_orphan_started: game:g-5'
  # a store sync behind is no reading in all three, and the line under the table says which sync
  printf '#!/usr/bin/env bash\necho "notes store sync stuck: a merge conflict"\nexit 1\n' > "$SANDBOX/bin/sync-stub"
  chmod +x "$SANDBOX/bin/sync-stub"
  BENCH_SYNC_CMD=sync-stub agree 'chain=null kpi=null ledger=?'
  BENCH_SYNC_CMD=sync-stub run "$SUBJECT" chain
  assert_line 'board_orphan_started: not counted while a store sync is behind (store-sync-fresh): notes store sync stuck: a merge conflict'
  refute_line 'board_orphan_started: game:g-5'
  # sightings that cannot be kept (the lock cannot open) are no reading in all three, and the table names no row
  rm -f "$FLEET_BENCH_DIR/chain.orphans.lock" && mkdir "$FLEET_BENCH_DIR/chain.orphans.lock"
  agree 'chain=null kpi=null ledger=?'
  run "$SUBJECT" chain
  refute_line 'board_orphan_started: game:g-5'
  rmdir "$FLEET_BENCH_DIR/chain.orphans.lock"
  # negative control: the row owned again, all three read 0 and the table names nothing
  cp "$BJSON.ok" "$BJSON"
  agree 'chain=0 kpi=0 ledger=0'
  run "$SUBJECT" chain
  refute_output --partial 'board_orphan_started:'
}
