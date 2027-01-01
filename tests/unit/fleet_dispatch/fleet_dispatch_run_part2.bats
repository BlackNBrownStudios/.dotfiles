#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in run.bash beside it.

load 'run'

@test "a runner-started session waiting on the human frees its run units too, one carrying on past its ask keeps them" {
  two_items
  five_of_six_units
  fleet_state 3
  # fleet-sessions writes .item as {slug, is, row}: the shape the read must match (a bare string matched in tests only, ar-4554).
  add_sessions '[{target: "lab/h1", bucket: "NEEDS", reason: "1 pending ask(s)", item: {slug: "h1", is: "own", row: null}}]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.live_runs, .units_max, .needs] | @tsv' <<<"$output")" $'3\t4\t1'
  jq -c '(.sessions[] | select(.item.slug == "h1") | .reason) = "1 pending ask(s), carrying on"' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.live_runs, .needs] | @tsv' <<<"$output")" $'5\t0'
}

@test "a heavy item alone at 5 of 6 run units is a full fleet: NOOP, not BLOCKED" {
  project game beta "$SANDBOX/repos/game"
  run_room 1
  local s
  for s in h1 h2 l1; do started_item "$s" "lab:game-agent-$s" run "area-$s"; done
  sed -i '/^mode:/a weight: heavy' "$AGENT_QUEUE_DIR"/running/*-h1.md "$AGENT_QUEUE_DIR"/running/*-h2.md
  printf 'game-agent-h1\ngame-agent-h2\ngame-agent-l1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  agent-queue add --project game --slug big-one --weight heavy "big one"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'heavy needs 2 run units, 1 free'
  assert_not_called 'wt new'
  assert_equal "$(outcome)" NOOP
  [ -n "$(qitem queued big-one)" ] || fail "the heavy item left the queue"
}

@test "a pass whose judge fails still starts its queue item, and says it could not judge" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' "- [ ] fix crash $T"
  echo 'not the schema object' > "$NOTES_FIXTURE/judge.out"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'could not judge the new rows'
  assert_called 'judge called'
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game"
  # The pass then tops the queue up from the board, where the failed judge is its last word.
  assert_equal "$(outcome)" FAILED
}

@test "run --dry-run never calls the judge and leaves verdicts.jsonl as it was" {
  game_ready
  pr_lane_ready
  row game human 'add a new map' "- [ ] add a new map $T"
  row agent-runtime agent 'unjudged tier3' '- [ ] fix the unjudged tier3 row #tier/3'
  cp "$FLEET_DISPATCH_DIR/verdicts.jsonl" "$SANDBOX/verdicts.before"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'would queue: game (beta) human, board, fix crash on load'
  assert_not_called 'judge called'
  cmp -s "$SANDBOX/verdicts.before" "$FLEET_DISPATCH_DIR/verdicts.jsonl" || fail "a dry run wrote verdicts"
}

# ar-12890: every start of a multi-pick round paid the whole pick phase (p90 23 s) before its first launch; a local pick
# now launches as it is placed. The pick's account read (`room --json`, which only a pick makes: a start carries
# START_ORIGIN) is slowed, and each launch and each read's end is stamped.
@test "run starts the queue head before any board row, on its repo, and the item records the session; each pick launches once it is placed, before the next pick ends (ar-12890)" {
  run_room 2
  game_ready
  agent-queue add --project game --slug low-one --priority low "low"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides"
  agent-queue add --project game --slug fix-sound --priority high "Fix the sound"
  sed -i '2i if [ "$1 ${2:-}" = "room --json" ] \&\& [ -z "${START_ORIGIN:-}" ]; then command -p sleep 3; echo "pick-read-end $(date +%s.%N)" >> "$NOTES_FIXTURE/stamps.log"; fi' "$SANDBOX/bin/claude-acct"
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "wt-new $(date +%s.%N)" >> "$NOTES_FIXTURE/stamps.log"; echo "game-agent-1"'
  # NEGATIVE CONTROL: the load gate holds the pass, so no pick launches however slow its reads
  echo "$(( $(nproc) * 20 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'over the'
  assert_not_called 'wt new'
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-menu'
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-sound"
  assert_not_called 'ptask game start fix crash on load'
  f=$(qitem running fix-menu)
  [ -n "$f" ] || fail "fix-menu is not running"
  assert_equal "$(qfield "$f" session)" lab:game-agent-1
  assert_equal "$(qfield "$f" account)" main
  [ -n "$(qitem queued low-one)" ] || fail "more starts than the room of 2"
  local first last
  first=$(awk '$1 == "wt-new" { print $2; exit }' "$NOTES_FIXTURE/stamps.log")
  last=$(awk '$1 == "pick-read-end" { t = $2 } END { print t }' "$NOTES_FIXTURE/stamps.log")
  [ -n "$first" ] && [ -n "$last" ] || fail "no stamps: $(cat "$NOTES_FIXTURE/stamps.log")"
  awk -v a="$first" -v b="$last" 'BEGIN { exit !(a < b) }' || fail "the first launch ($first) came after the last pick's read ended ($last)"
}

@test "the model-lane pick reads the item's headline and #size tag, never its body or weight; the run logs the headline's area as its role (ar-10710)" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high --weight heavy --title "fix(menu): sides overlap" \
    "Fix the menu sides #size/s. Repo note: dotfiles-land says which repo; merge and deploy when done." >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in classify) echo "{\"lane\":\"sonnet\",\"by\":\"llm\",\"model\":\"sonnet\",\"dispatch_model\":\"sonnet\"}" ;; log) echo run-7 ;; esac'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'model-lane classify fix(menu): sides overlap --floor sonnet --size s'
  assert_not_called 'model-lane classify Fix the menu sides'
  assert_not_called 'weight'
  assert_called 'model-lane log --item fix-menu --task fix(menu): sides overlap --lane sonnet'
  # and classify reads it, to leave out a pair model-lane score holds off the role (ar-11083)
  run grep -E '^model-lane classify .* --role menu$' "$NOTES_FIXTURE/calls.log"
  assert_success
  # fleet-bench models --by role reads the run's role for an item no outcome row names a system for
  run grep -E '^model-lane log .* --role menu$' "$NOTES_FIXTURE/calls.log"
  assert_success
}
