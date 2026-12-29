#!/usr/bin/env bats
# agent-land's board side: the joins of a landing with the real notes and agent-queue, end to end, and the hand plan close (ar-11443). Each other case is a Rust test (land::run::finish::{plan,rows}_tests, land::gate::{item,pin}, land::run::submodules).
# gh and git are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.
# shard-seconds: 7 (the old 44, pro rata to the 7 of 48 cases left)

load 'common'

@test "--plan on an item that names none leaves the plan kept for its row alone; with no --plan the close ticks that one (ar-11443)" {
  local own="$HOME/.agent/plans/_live/ar-7074.md"
  mkdir -p "${own%/*}"
  printf '%s\n' '# later work' '' '## Phases' '' '- [ ] 1. later' >"$own"
  item hand 'board:dotfiles:ar-7074' agent
  run "$LAND" 42 --item hand --plan "$PLAN" --phase "6. agent-land"
  assert_success
  assert_line 'plan: ticked "6. agent-land"'
  run tail -n 1 "$own"
  assert_output '- [ ] 1. later'
  # NEGATIVE CONTROL: a landing that names no plan has the close tick it.
  item bare 'board:dotfiles:ar-7074' agent
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  run "$LAND" 43 --item bare
  assert_success
  run tail -n 1 "$own"
  assert_output --partial '- [x] 1. later ('
}

# The real notes against a sandbox vault, because the stubs on both sides of the join would agree
# on a text key too. The CI rust job builds it and sets NOTES_BIN; a stale binary left in target/
# must not fail the Stop tier, so nothing here looks for one.
@test "end to end: a promoted row closes by id after its text was edited" {
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  ln -sf "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"   # the tools this drives ask `agent-hold` by name (stage and runners holds), on the sandbox HOME; notes reads none
  sheet="$HOME/.notes/lab/projects/current/game/README.md"
  mkdir -p "${sheet%/*}" "$HOME/.config/notes"
  : >"${sheet%/*}/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' '- [ ] fix the crash on load #low' '- [ ] fix the crash on save' >"$sheet"
  export PROJECT_MAP_FILE="$SANDBOX/map.json" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  echo '{"paths": {"/x/game": "game"}, "trackers": {"game": {"code": "gm"}}}' >"$PROJECT_MAP_FILE"

  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --raw '- [ ] fix the crash on load #low'
  assert_success
  assert_output --partial 'queued game: gm-1'
  run agent-queue show gm-1 --json
  assert_equal "$(jq -r '"\(.state) \(.priority) \(.from)"' <<<"$output")" 'queued low board:game:gm-1'
  grep -qF -- '- [/] fix the crash on load #low' "$sheet" || fail "row not started"

  agent-queue move gm-1 running
  sed -i 's/fix the crash on load/stop the load crash/' "$sheet"
  run "$LAND" 42 --item gm-1
  assert_success
  assert_output --partial 'board: closed "gm-1" with pr:o/r#42'
  run agent-queue show gm-1 --json
  assert_equal "$(jq -r .state <<<"$output")" done
  run notes ptask game list
  assert_output --partial 'fix the crash on save'
  refute_output --partial 'stop the load crash'
  grep -qE -- '- \[x\] stop the load crash .*id:gm-1' "$sheet" || fail "the edited row did not close: $(cat "$sheet")"
}

@test "end to end: a promoted phase item's other rows, held in Waiting, close as it lands and none starts as a session (ar-11160)" {
  real_notes_board
  ln -sf "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"
  sheet="$dir/README.md"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' '- [ ] feat(menu): the map #high' >"$sheet"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --raw '- [ ] feat(menu): the map #high'
  assert_success
  assert_output --partial 'queued game: gm-1'
  # The rows its phase also takes, as add --plan leaves them, and one it does not take.
  sed -i 's/^## Tasks$/## Waiting\n- [ ] feat(menu): the doors #high #after\/gm-1 <!-- id:gm-2 -->\n- [ ] feat(menu): the paint #high #after\/gm-1 <!-- id:gm-3 -->\n- [ ] feat(menu): the roof #high #at\/2099-01-01T00:00 <!-- id:gm-4 -->\n\n&/' "$sheet"
  agent-queue move gm-1 running
  # Set by hand: these rows were filed after the promote, so it recorded none of them.
  sed -i 's/^slug: gm-1$/&\ntakes: game:gm-2 game:gm-3/' "$AGENT_QUEUE_DIR"/running/*gm-1.md
  run "$LAND" 42 --item gm-1
  assert_success
  assert_output --partial 'board: closed "gm-1" with pr:o/r#42'
  for id in gm-1 gm-2 gm-3; do
    grep -qE -- "- \[x\] .*id:$id\b" "$sheet" || fail "$id did not close: $(cat "$sheet")"
  done
  grep -qE -- '- \[ \] .*id:gm-4\b' "$sheet" || fail "a row the item does not take closed: $(cat "$sheet")"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" pull-after gm-1
  assert_success
  # ship is the item setup runs in every case; pull-after adds none beside it.
  assert_equal "$(for st in queued running; do agent-queue list --state "$st" --json; done | jq -r .slug)" ship
}

@test "end to end: a hand item's story is filed started under its epic by add and closed by agent-land" {
  real_notes_board; export AGENT_CALLER_FAKE='{"kind":"human"}' # a person's own rows are filed, a runner's go to the outbox

  run agent-queue add --running --project game --epic gm-1 --slug title "feat(menu): the title screen"
  assert_success
  assert_line 'story gm-2 on the game agent board, under gm-1'
  grep -qE -- '^- \[/\] feat\(menu\): the title screen #of/gm-1 .*id:gm-2' "$dir/README.md" ||
    fail "no started story: $(cat "$dir/README.md")"

  run "$LAND" 42 --item title
  assert_success
  assert_output --partial 'board: closed "gm-2" with pr:o/r#42'
  grep -qE -- '^- \[x\] feat\(menu\): the title screen .*gm-2' "$dir/README.md" ||
    fail "the story did not close: $(cat "$dir/README.md")"
}

@test "end to end: --row links a filed row, files no second one, and agent-land closes it" {
  real_notes_board; export AGENT_CALLER_FAKE='{"kind":"human"}' # a person's own rows are filed, a runner's go to the outbox
  notes --profile personal ptask game --owner agent add --detail 'goal: the menu returns to the screen before it' --detail 'check: the menu test passes' -- 'fix(menu): the back button #size/s' >/dev/null
  run agent-queue add --running --project game --row gm-2 --slug back "work the filed row"
  assert_success
  grep -qE -- '^- \[/\] fix\(menu\): the back button .*id:gm-2' "$dir/README.md" ||
    fail "the row was not started: $(cat "$dir/README.md")"
  # the item's task is on the row as a detail line, so a plain return would keep it (ar-3159)
  grep -qF 'work the filed row' "$dir/README.md" || fail "the task is not on the row: $(cat "$dir/README.md")"
  run "$LAND" 42 --item back
  assert_success
  assert_output --partial 'board: closed "gm-2" with pr:o/r#42'
  grep -qE -- '^- \[x\] fix\(menu\): the back button .*gm-2' "$dir/README.md" ||
    fail "the linked row did not close: $(cat "$dir/README.md")"
  [ "$(grep -c 'back button' "$dir/README.md")" = 1 ] || fail "a second row was filed"

  # NEGATIVE CONTROL: the row is closed now, so the real notes refuses it and nothing is written.
  run agent-queue add --running --project game --row gm-2 --slug again "work it twice"
  assert_failure
  assert_output --partial '--row gm-2: not an open row on the game agent board'
  run agent-queue show again --json
  assert_failure
}

@test "end to end: a title naming a filed row works it, and the plan's rows: close with the last phase" {
  real_notes_board; export AGENT_CALLER_FAKE='{"kind":"human"}' # a person's own rows are filed, a runner's go to the outbox
  notes --profile personal ptask game --owner agent add --detail 'goal: the menu returns to the screen before it' --detail 'check: the menu test passes' -- 'fix(menu): the back button #size/s' >/dev/null
  printf '%s\n' '- [ ] feat(menu): a settings page the human asked for #size/s <!-- id:gm-9 -->' >>"$dir/README.md"
  run agent-queue add --running --project game --slug back "gm-2: fix the back button"
  assert_success
  assert_output --partial 'back works row gm-2, which its title names'
  # rows only: the item's task goes on the row as a detail line (brief_to_row, ar-3159), and it names the button too
  [ "$(grep -c '^- \[.\] .*back button' "$dir/README.md")" = 1 ] || fail "a second row was filed: $(cat "$dir/README.md")"
  grep -qxF '  gm-2: fix the back button' "$dir/README.md" || fail "the task is not on the row: $(cat "$dir/README.md")"
  printf '%s\n' '# plan' 'rows: gm-9' '' '## Phases' '' '- [ ] 1. the back button' >"$PLAN"
  run "$LAND" 42 --item back --plan "$PLAN" --phase "1. the back button"
  assert_success
  assert_output --partial 'board: closed "gm-2" with pr:o/r#42'
  assert_line 'rows: closed gm-9 on game'
  grep -qE -- '^- \[x\] feat\(menu\): a settings page .*gm-9' "$dir/README.md" ||
    fail "the plan's row did not close: $(cat "$dir/README.md")"
  grep -qE -- '^- \[ \] epic\(menu\): live menus' "$dir/README.md" || fail "the epic closed: $(cat "$dir/README.md")"
}

# ar-10649: a session or hand-queued item with no row landed unity-core-playground #3792, #3795 and #3804, and no
# closed row named them, so the version roll and `hub releases check` could not.
@test "end to end: an item with no row gets a done row from its title, recorded on it and closed with the PR; a canary or job item gets none" {
  real_notes_board; export AGENT_CALLER_FAKE='{"kind":"human"}' # a person's own rows are filed, a runner's go to the outbox
  rowless() { # rowless <slug> <from> <mode>: a running game item with a title and no row
    mkdir -p "$AGENT_QUEUE_DIR/running"
    printf 'slug: %s\nproject: game\nmode: %s\npriority: high\nfrom: %s\nagent: claude\ntitle: fix(menu): the save crash\nqueued: 2026-11-03T10:00:00Z\nstarted: 2026-11-03T10:00:00Z\n---\nfix the save crash\n' \
      "$1" "$3" "$2" >"$AGENT_QUEUE_DIR/running/20261103-100000-$1.md"
  }
  cp "$NOTES_FIXTURE/body" "$BATS_TEST_TMPDIR/body.open"
  rowless saved session oneshot
  run "$LAND" 42 --item saved
  assert_success
  assert_line 'item-row: added game:gm-2 for #42, an item with no row'
  assert_output --partial 'board: closed "gm-2" with pr:o/r#42 commit:'
  grep -qE -- '^- \[x\] fix\(menu\): the save crash #size/s .*#high .*id:gm-2' "$dir/README.md" ||
    fail "no done row: $(cat "$dir/README.md")"
  grep -qxF '  item: saved' "$dir/README.md" || fail "the row does not name its item: $(cat "$dir/README.md")"
  assert_equal "$(agent-queue show saved --json | jq -r '[.row, .owner, .profile, .state] | join(" ")')" 'game:gm-2 agent personal done'
  # NEGATIVE CONTROLS: work with a record of its own gets no row, as agent-queue's add files it none.
  for c in 'canaried canary oneshot' 'jobbed session job'; do
    read -r slug from mode <<<"$c"
    rowless "$slug" "$from" "$mode"
    printf 'OPEN\n' >"$NOTES_FIXTURE/state" # each control lands its own open PR, not the one saved merged
    cp "$BATS_TEST_TMPDIR/body.open" "$NOTES_FIXTURE/body"
    run "$LAND" 42 --item "$slug"
    assert_success
    refute_output --partial 'item-row: added'
    refute_output --partial 'gets no row'
    assert_equal "$(agent-queue show "$slug" --json | jq -r '.row // ""')" ''
  done
  [ "$(grep -c 'the save crash' "$dir/README.md")" = 1 ] || fail "a second row was filed: $(cat "$dir/README.md")"
}
