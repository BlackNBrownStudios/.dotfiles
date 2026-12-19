#!/usr/bin/env bats
# fleet-dispatch, the core-only switch (#dispatch/core, DISPATCH_CORE_PROJECTS): a core project starts a row only when its
# kind is core in kinds.json and its parent epic is a standing, stage or #core epic (do-we-have-faeture-vivid-goblet P1).
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 16 (estimated: seven tests, each a candidates walk of a small board, and one of three dry-run passes; tests/shard.sh reads it until main's table lists this file)

load 'main'

# core_row <project> <id> <row text, with its tags> -- one agent row, on the lane list and on the board feed with the
# `type` and `parent` notes gives it (the fixture feed gives neither of its own).
core_row() {
  local t="- [ ] $3 <!-- id:$2 -->" ty par
  row "$1" agent "$2" "$t"
  ty=$(sed -nE 's/^- \[.\] ([a-z]+)\(.*/\1/p' <<<"$t")
  [[ "${t%%<!--*}" =~ '#of/'([A-Za-z0-9_.-]+) ]] && par=${BASH_REMATCH[1]} || par=''
  jq -cn --arg p "$1" --arg i "$2" --arg t "$t" --arg ty "$ty" --arg par "$par" \
    --argjson tags "$(grep -oE '(^|[[:space:]])#[A-Za-z0-9_./-]+' <<<"${t%%<!--*}" | sed -E 's/^[[:space:]]*#//' | jq -Rsc 'split("\n") | map(select(. != ""))')" \
    '{profile: "bnb", project: $p, owner: "agent", id: $i, state: "open", tags: $tags, details: [], raw: $t, text: $t, rank: null,
      type: (if $ty == "" then null else $ty end), parent: (if $par == "" then null else $par end)}' >> "$NOTES_FIXTURE/board.rows"
}

# core_board -- game and web, each with the same rows under a feature epic (gm-11), a standing epic (gm-10), a #core epic
# (gm-12) and a stage epic (gm-13), plus a feature row, a fix row with no epic, and a fix row under the feature epic.
core_board() {
  board_workers
  mkdir -p "$SANDBOX/repos/game" "$SANDBOX/repos/web"
  project game beta "$SANDBOX/repos/game"
  project web beta "$SANDBOX/repos/web"
  : > "$NOTES_FIXTURE/board.rows"
  local p
  for p in game web; do
    core_row $p "$p-10" "epic(game): game to standard"
    core_row $p "$p-11" "epic(gameplay): crimes raise heat"
    core_row $p "$p-12" "epic(perf): the core is solid #core"
    core_row $p "$p-13" "epic(stage): meet the prod stage standard"
    core_row $p "$p-1" "fix(game): the story load hangs #of/$p-10"
    core_row $p "$p-2" "feat(game): a new mode #of/$p-10"
    core_row $p "$p-3" "fix(game): the jump clips #of/$p-11"
    core_row $p "$p-4" "perf(game): boot is slow #of/$p-12"
    core_row $p "$p-5" "test(game): the stage gate #of/$p-13"
    core_row $p "$p-6" "fix(game): no epic at all"
  done
}

keys() { jq -r 'select(.project == "'"$1"'") | .key' <<<"$output" | sort | paste -sd,; }

@test "core-only: a core project starts a core kind under a standing, stage or #core epic, and no feature, no row under a feature epic, no row with no epic" {
  core_board
  export DISPATCH_CORE_PROJECTS=game
  run cmd_candidates
  assert_success
  assert_equal "$(keys game)" 'game-1,game-4,game-5'
  # NEGATIVE CONTROL: a project that is not core starts every leaf row, as before.
  assert_equal "$(keys web)" 'web-1,web-2,web-3,web-4,web-5,web-6'
}

# 2026-12-09: dodginballs feat items queued before the project went core-only started anyway, as only promote read the verdict.
# ar-10596: the switch or the park pulls the item out of the queue on the board save, and a start reads no core verdict.
@test "core-only: a board save returns the core project's queued items whose rows it parks to those rows, and a core item, a hand item and a PR item stay and start (ar-8752, ar-10596)" {
  core_board
  export ACCT_FLEET_CAP=4
  agent-queue add --project game --slug feat-item "feat(game): a new mode" >/dev/null
  agent-queue add --project game --slug core-item "fix(game): the story load hangs" >/dev/null
  agent-queue add --project game --slug hand-item "feat(game): a hand add with no row" >/dev/null
  agent-queue add --project game --slug pr-item "feat(game): a new mode with a PR" >/dev/null
  agent-queue set feat-item row=game:game-2 >/dev/null
  agent-queue set core-item row=game:game-1 >/dev/null
  agent-queue set pr-item row=game:game-6 open_pr=o/game#9 >/dev/null
  queued() { agent-queue list --json --state queued 2>/dev/null | jq -r '.slug' | sort | paste -sd,; }
  # NEGATIVE CONTROL first: with no core switch the pull returns nothing.
  export DISPATCH_CORE_PROJECTS=''
  : > "$NOTES_FIXTURE/calls.log"
  core_pull
  assert_equal "$(queued)" 'core-item,feat-item,hand-item,pr-item'
  export DISPATCH_CORE_PROJECTS=game
  core_pull
  # The feat row is parked, so its item is back on the row, with the promote refused event; the core item, the hand item
  # (no row) and the item holding its own PR (row_kind) stay.
  assert_equal "$(queued)" 'core-item,hand-item,pr-item'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-feat-item.md)" end_reason)" returned
  grep -q 'reap: held item feat-item returned to its board row (core-only: game starts core work only, and a feat row is not core)' "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the return"
  grep -q -- '--stage promote --action refused --from game .*--id game-2 --why core-only: game starts core work only, and a feat row is not core' "$NOTES_FIXTURE/calls.log" || fail "no promote refused event: $(cat "$NOTES_FIXTURE/calls.log")"
  # A second pull has nothing left to return and writes no second event.
  : > "$NOTES_FIXTURE/calls.log"
  core_pull
  [ "$(grep -c -- '--action refused' "$NOTES_FIXTURE/calls.log" || true)" = 0 ] || fail "a second pull wrote another refused event"
}

# ar-10596: the start recheck is gone, so an item the pull missed is no start-time skip and writes no core-only item event.
@test "core-only: a start reads no core verdict, so a queued item on a parked row starts and writes no core-only skip (ar-10596)" {
  core_board
  export ACCT_FLEET_CAP=4
  agent-queue add --project game --slug feat-item "feat(game): a new mode" >/dev/null
  agent-queue set feat-item row=game:game-2 >/dev/null
  export DISPATCH_CORE_PROJECTS=game
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'would start queue item feat-item'
  refute_output --partial 'waits: core-only'
  ! grep -q 'gate=core-only' "$NOTES_FIXTURE/calls.log" || fail "a start wrote a core-only skip"
}

# ar-10596: a board that gives no core verdict must not read every row as parked and return the queue.
@test "core-only: a board with no readable verdicts returns no queued item" {
  core_board
  agent-queue add --project game --slug feat-item "feat(game): a new mode" >/dev/null
  agent-queue set feat-item row=game:game-2 >/dev/null
  export DISPATCH_CORE_PROJECTS=game
  core_row_ids() { :; }
  core_pull
  assert_equal "$(agent-queue list --json --state queued 2>/dev/null | jq -r '.slug')" feat-item
}

# 2026-12-11: four unity-core-playground items the core-only switch parked sat 790m with a ready and tripped queue-age (ar-4554).
@test "core-only: a queued item whose row the core project parks records it as its outside hold, so it has no ready, and is ready from the lift (ar-4554)" {
  core_board
  agent-queue add --project game --slug feat-item "feat(game): a new mode" >/dev/null
  agent-queue add --project game --slug core-item "fix(game): the story load hangs" >/dev/null
  agent-queue set feat-item row=game:game-2 >/dev/null
  agent-queue set core-item row=game:game-1 >/dev/null
  mark() { agent-queue list --json --state queued 2>/dev/null | jq -c --arg s "$1" 'select(.slug == $s) | [.outside_hold, (.ready != null and .ready == (.outside_cleared // .ready)), .hold]'; }
  export DISPATCH_CORE_PROJECTS=game
  outside_mark
  assert_equal "$(mark feat-item)" '["core-only: game starts core work only, and a feat row is not core",false,null]'
  # NEGATIVE CONTROL: the core row is not marked and stays ready.
  assert_equal "$(mark core-item)" '[null,true,null]'
  # The human lifts the switch: the mark clears, and the item is ready from that clear.
  export DISPATCH_CORE_PROJECTS=''
  outside_mark
  assert_equal "$(mark feat-item)" '["",true,null]'
  [ -n "$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.slug == "feat-item") | .outside_cleared // empty')" ] || fail "the lift left no outside_cleared stamp"
}

@test "core-only: the reason names core-only and the row's kind or its epic, and a lifted switch returns every row" {
  core_board
  export DISPATCH_CORE_PROJECTS=game
  run cmd_suggest --json
  assert_success
  assert_equal "$(jq -r 'select(.key == "game-2") | .blocked | join("; ")' <<<"$output")" 'core-only: game starts core work only, and a feat row is not core'
  assert_equal "$(jq -r 'select(.key == "game-3") | .blocked | join("; ")' <<<"$output")" "core-only: game starts core work only, and the row's parent epic is not a to-standard, stage or #core epic"
  export DISPATCH_CORE_PROJECTS=''
  run cmd_candidates
  assert_equal "$(keys game)" 'game-1,game-2,game-3,game-4,game-5,game-6'
}

@test "core-only: the off switch still wins on a project, and a core row of an off project stays off" {
  core_board
  export DISPATCH_CORE_PROJECTS=game DISPATCH_OFF_PROJECTS=game
  run cmd_candidates
  assert_equal "$(keys game)" ''
}

# 2026-12-16 (plan show-me-all-347-keen-karp P6, ar-10078): a parked row was owned by none, so the board read it as
# handled while no one would ever take it; it is unowned until its project line on the decision sheet asks the human.
@test "core-only: row-state reads a parked row as core-only and unowned until its project line on the decision sheet asks" {
  core_board
  kpi_bar 99
  stub agentctl 'exit 0'
  export DISPATCH_CORE_PROJECTS=game
  run cmd_row_state --dry-run
  assert_success
  assert_line '  game-2 (game): core-only, owner its project line on the decision sheet, by route: core-only: game starts core work only, and a feat row is not core [unowned]'
  assert_line --partial '  game-3 (game): core-only, owner its project line on the decision sheet, by route: '
  # NEGATIVE CONTROL: core work of a core project, and the same row of a project that is not core, are not parked
  refute_line --partial '  game-1 (game): core-only'
  refute_line --partial '  web-2 (web): core-only'
  local out; out=$(cmd_row_state --dry-run --json 2>/dev/null)
  [ "$(jq '.board_unowned_rows' <<<"$out")" -gt 0 ] || fail "$out"
  assert_equal "$(jq -c '[.rows[] | select(.key == "game-2") | .move, .rec, .live]' <<<"$out")" '["project","leave",false]'
}

@test "core-only: route puts a core project's parked rows on one project line, recommending leave while a row has a brief, never start, and inbox only when none has one" {
  core_board
  kpi_bar 0
  stub agentctl 'exit 0'
  sheet_asks
  export DISPATCH_CORE_PROJECTS=game
  jq -c 'if .id == "game-6" then .unbriefed = true else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  local out; out=$(cmd_row_state --dry-run --json 2>/dev/null || true)
  assert_equal "$(jq -c '[.rows[] | select(.key | IN("game-2", "game-6")) | .rec]' <<<"$out")" '["leave","inbox"]'
  run cmd_route
  assert_success
  assert_equal "$(grep -c '^agent-ask post ' "$NOTES_FIXTURE/calls.log")" 1
  # one pick settles the whole line, so one unbriefed row does not send its briefed rows to the Inbox on recs
  grep -qE '^context: Decision sheet terms: .* - game \(project, leave\): rows [^:]*game-2[^:]*: core-only: game starts core work only' \
    "$HOME/.agent/asks/game/sheet1.md" || fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
  local k
  for k in game-2 game-3 game-6; do grep -q "#ask/sheet1/project <!-- id:$k -->" "$NOTES_FIXTURE/rows.game.agent" || fail "$k not on the line"; done
  # NEGATIVE CONTROL: core work and the rows of a project that is not core stay off the sheet
  run grep -E '#ask/sheet1/project <!-- id:game-1 -->' "$NOTES_FIXTURE/rows.game.agent"
  assert_failure
  run grep -c '#ask/sheet1' "$NOTES_FIXTURE/rows.web.agent"
  assert_output 0
}

@test "core-only: a project line recommends inbox when none of its rows has a brief" {
  core_board
  kpi_bar 0
  stub agentctl 'exit 0'
  sheet_asks
  export DISPATCH_CORE_PROJECTS=game
  jq -c 'if .id | IN("game-2", "game-3", "game-6") then .unbriefed = true else . end' "$NOTES_FIXTURE/board.rows" > "$SANDBOX/b" && mv "$SANDBOX/b" "$NOTES_FIXTURE/board.rows"
  run cmd_route
  assert_success
  grep -qE '^context: Decision sheet terms: .* - game \(project, inbox\): rows [^:]*game-2[^:]*: core-only: ' \
    "$HOME/.agent/asks/game/sheet1.md" || fail "$(cat "$HOME/.agent/asks/game/sheet1.md")"
}

@test "core-only: dispatch_switches_core reads the core tags and agentctl-release-cut's off list leaves a core project on" {
  . "$REPO_ROOT/.local/lib/dispatch-conf.sh"
  sw=$'game\tdispatch\tcore\nweb\tdispatch\toff\nold\tdispatch\tbackfill\nshape\tshare\t30'
  assert_equal "$(dispatch_switches_core <<<"$sw")" 'game'
  assert_equal "$(dispatch_switches_off <<<"$sw")" 'web'
  assert_equal "$(dispatch_switches_backfill <<<"$sw")" 'old'
}
