#!/usr/bin/env bats
# fleet-dispatch, epics: the verify item reconcile_epics queues for each landed epic (epics.sh), and its task.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.

load 'common'

# epics_fixture <json> -- what `notes projects --stats --json` prints (the notes stub reads it).
epics_fixture() { printf '%s\n' "$1" > "$NOTES_FIXTURE/stats.json"; }

@test "reap queues one verify item per epic whose leaves have all landed, once per landing round" {
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "bnb"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [
      {"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3},
      {"id": "gm-6", "title": "still building", "system": "ui", "open": 1, "done": 2},
      {"id": "gm-7", "title": "childless", "system": "", "open": 0, "done": 0},
      {"id": "gm-4", "title": "ui to standard", "system": "ui", "open": 0, "done": 5, "standing": true},
      {"id": "gm-9", "title": "shared login", "system": "ui", "open": 0, "done": 2}]},
    {"name": "game", "profile": "work", "automation": false, "epics": [{"id": "gm-8", "title": "off", "open": 0, "done": 1}]}]'
  # gm-9's last open leaf sits on another project's board, where its own rollup cannot see it
  printf 'k\t%s\n' '- [ ] fix(auth): token refresh #of/gm-9 <!-- id:hc-1 -->' > "$NOTES_FIXTURE/rows.home.agent"
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-3'
  # its story row is filed under the epic it checks (the real notes: "end to end: the verify row ...")
  # the brief is several lines, so the add is matched across them
  tr '\n' ' ' <"$NOTES_FIXTURE/calls.log" | grep -q -- '--agent add --detail=Verify epic gm-5 .* -- .*#of/gm-5 ' || fail "the verify row names no epic: $(cat "$NOTES_FIXTURE/calls.log")"
  it=$(agent-queue show verify-gm-5-3 --json)
  assert_equal "$(jq -r '[.title, .tags, .from, .priority, .project] | join("|")' <<<"$it")" 'check(epics): verify gm-5 ranked matches|verify|auto:epics|high|game'
  run jq -r .task <<<"$it"
  assert_output --partial 'Verify epic gm-5 on game: "ranked matches".'
  assert_output --partial 'notes --profile bnb ptask game done gm-5 --proof "<evidence>"'
  assert_output --partial 'post one agent-ask'
  # once: the next pass, and one after the item was cancelled, add nothing
  reconcile_epics
  agent-queue cancel verify-gm-5-3 >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  # a gap row landing raises the done count: the next round gets its own check
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 4}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-4'
  # a hand return keeps the slug spent (negative control); an item the queue cap bumped unrun is
  # queued again, once (ar-5968)
  agent-queue return verify-gm-5-4 --why 'not now' >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 5}]}]'
  reconcile_epics
  agent-queue return verify-gm-5-5 --why 'made room for high x: the queue is at its cap of 30' >/dev/null
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  reconcile_epics
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-5'
}

@test "reap: a game with a playtest.md puts the look on that sheet, never an ask (zAXQz5)" {
  project game beta "$SANDBOX/repos/game"
  mkdir -p "$SANDBOX/lab/game" && : > "$SANDBOX/lab/game/playtest.md"
  epics_fixture '[{"name": "game", "profile": "bnb", "dir": "'"$SANDBOX/lab/game"'", "epics": [{"id": "gm-5", "title": "hub", "system": "ui", "open": 0, "done": 3}]}]'
  reconcile_epics
  run jq -r .task <<<"$(agent-queue show verify-gm-5-3 --json)"
  assert_output --partial 'never ask: add one playtest row'
  assert_output --partial 'notes --profile bnb ptask game --playtest add --game'
  refute_output --partial 'post one agent-ask'
}

@test "reap names the daily cap's reason once a pass for the verify adds it held, not 'the reason is above' (ar-6520)" {
  project game beta "$SANDBOX/repos/game"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [
      {"id": "gm-5", "title": "ranked matches", "open": 0, "done": 3},
      {"id": "gm-9", "title": "shared login", "open": 0, "done": 2}]}]'
  # agent-queue's story_refused output: the cap's reason, then a last line that only points above
  stub agent-queue '[ "$1" = add ] || exit 1
echo "game has taken its 10 new agent rows for today" >&2
echo "agent-queue: no story row filed on game: game has taken its 10 new agent rows for today" >&2
echo "agent-queue: x is not queued: its board row was refused by the daily cap or the gate (the reason is above)" >&2
exit 6'
  run reconcile_epics
  assert_success
  assert_output --partial 'held the verify of 2 landed epic(s) (gm-5 gm-9): game has taken its 10 new agent rows for today'
  assert_equal "$(grep -c 'held the verify' <<<"$output")" 1
  refute_output --partial 'the reason is above'
  # NEGATIVE CONTROL: any other refusal still names its epic on its own line
  stub agent-queue '[ "$1" = add ] || exit 1
echo "agent-queue: something else broke" >&2; exit 1'
  run reconcile_epics
  assert_output --partial 'could not queue the verify of epic gm-5 on game: agent-queue: something else broke'
  refute_output --partial 'held the verify'
}

@test "reap queues no verify item when it is off or the epics, the board or the queue cannot be read" {
  project game beta "$SANDBOX/repos/game"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "open": 0, "done": 3}]}]'
  DISPATCH_EPIC_VERIFY=0 run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  epics_fixture 'not json'
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  # an unread board could hide an open leaf in another project
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "open": 0, "done": 3}]}]'
  echo 'not json' > "$NOTES_FIXTURE/board.rows"
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  # negative control: the same fixtures readable queue it
  rm "$NOTES_FIXTURE/board.rows"
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-3'
}
