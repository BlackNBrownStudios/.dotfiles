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
    '{profile: "bnb", project: $p, lane: "agent", id: $i, state: "open", tags: $tags, details: [], raw: $t, text: $t, rank: null,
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
@test "core-only: a queued item whose row the core project parks waits at the start, while a core item and a hand item still start (ar-8752)" {
  core_board
  export ACCT_FLEET_CAP=4
  agent-queue add --project game --slug feat-item "feat(game): a new mode" >/dev/null
  agent-queue add --project game --slug core-item "fix(game): the story load hangs" >/dev/null
  agent-queue add --project game --slug hand-item "feat(game): a hand add with no row" >/dev/null
  agent-queue set feat-item row=game:game-2 >/dev/null
  agent-queue set core-item row=game:game-1 >/dev/null
  # NEGATIVE CONTROL first: with no core switch the pass starts all three.
  export DISPATCH_CORE_PROJECTS=''
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_equal "$(grep -o 'would start queue item [a-z-]*' <<<"$output" | sort | paste -sd,)" 'would start queue item core-item,would start queue item feat-item,would start queue item hand-item'
  export DISPATCH_CORE_PROJECTS=game
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'queue item feat-item waits: core-only: game starts core work only, and a feat row is not core'
  assert_equal "$(grep -o 'would start queue item [a-z-]*' <<<"$output" | sort | paste -sd,)" 'would start queue item core-item,would start queue item hand-item'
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

@test "core-only: row-state reads a parked row as core-only, owned by none, not unowned" {
  core_board
  kpi_bar 99
  stub agentctl 'exit 0'
  export DISPATCH_CORE_PROJECTS=game
  run cmd_row_state --dry-run
  assert_line '  game-2 (game): core-only, owner none while the project is core-only: core-only: game starts core work only, and a feat row is not core'
  assert_line --partial '  game-3 (game): core-only,'
  refute_line --partial '  game-1 (game): core-only'
  refute_line --partial '  web-2 (web): core-only'
}

@test "core-only: dispatch_switches_core reads the core tags and agentctl-release-cut's off list leaves a core project on" {
  . "$REPO_ROOT/.local/lib/dispatch-conf.sh"
  sw=$'game\tdispatch\tcore\nweb\tdispatch\toff\nold\tdispatch\tbackfill\nshape\tshare\t30'
  assert_equal "$(dispatch_switches_core <<<"$sw")" 'game'
  assert_equal "$(dispatch_switches_off <<<"$sw")" 'web'
  assert_equal "$(dispatch_switches_backfill <<<"$sw")" 'old'
}
