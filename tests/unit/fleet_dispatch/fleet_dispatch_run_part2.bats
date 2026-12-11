#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in run.bash beside it.

load 'run'

# Plan ar-3741-takeover P5: a session waiting on the human holds no slot; one carrying on past its ask is busy.
@test "NEEDS sessions waiting on the human do not count toward the pace target, a STALLED or carrying-on one does" {
  two_items
  export ACCT_FLEET_CAP=6
  fleet_state 4
  jq -c '.sessions += [{target: "lab/n1", bucket: "NEEDS", reason: "1 pending ask(s)"}, {target: "lab/n2", bucket: "NEEDS", reason: "plan awaiting approval"},
    {target: "lab/n3", bucket: "NEEDS", reason: "1 pending ask(s), carrying on"}, {target: "lab/s1", bucket: "STALLED"}]' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.total_live, .needs, .could_start, .held] | @tsv' <<<"$output")" $'6\t2\t0\tpace target: 6 live sessions, the pace target is 6'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'pace:      6 of 6 live Claude sessions (2 more wait on the human, not counted)'
  # Answering one of the two returns it to the count; with none waiting, the count is what it was.
  fleet_state 5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.total_live, .needs, .could_start] | @tsv' <<<"$output")" $'5\t0\t1'
}

# ar-4662: a CHAT session idle in plan mode waits on the human, as a NEEDS one does, and holds no pace slot.
@test "a CHAT session idle in plan mode past the idle line holds no pace slot; one under it, one not in plan mode, or no line still counts" {
  two_items
  export ACCT_FLEET_CAP=9
  fleet_state 4
  jq -c '.vocab.idle_min = 20 | .sessions += [{target: "lab/pm", bucket: "CHAT", in_plan_mode: true, idle_min: 2655},
    {target: "lab/pm-new", bucket: "CHAT", in_plan_mode: true, idle_min: 5}, {target: "lab/chat", bucket: "CHAT", in_plan_mode: false, idle_min: 900}]' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.total_live, .needs] | @tsv' <<<"$output")" $'6\t1'
  # Negative control: a document without the idle line frees none of them.
  jq -c 'del(.vocab.idle_min)' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.total_live, .needs] | @tsv' <<<"$output")" $'7\t0'
}

# ar-8000: a STALLED session the shepherd paged after a failed takeover (fleet-sessions' takeover_paged) waits on the human
# until it acts, as a NEEDS one does, and holds no pace slot; nothing closes it, so it would hold one for hours.
@test "a STALLED session paged after a failed takeover holds no pace slot; one not paged, or a stale mark off STALLED, still counts (ar-8000)" {
  two_items
  export ACCT_FLEET_CAP=9
  . "$REPO_ROOT/.local/lib/fleet-live.sh"
  fleet_state 4
  jq -c '.sessions += [{target: "lab/paged", bucket: "STALLED", takeover_paged: true}, {target: "lab/stalled", bucket: "STALLED", takeover_paged: false}]' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  assert_equal "$(fleet_live_count "$FLEET_STATE_FILE")" 5
  assert_equal "$(jq -c "$LIVE_JQ | [.live, .needs]" "$FLEET_STATE_FILE")" '[5,1]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.total_live, .needs] | @tsv' <<<"$output")" $'5\t1'
  # Negative control: the same document without the mark counts the session, one more live and none waiting.
  jq -c 'del(.sessions[].takeover_paged)' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  assert_equal "$(fleet_live_count "$FLEET_STATE_FILE")" 6
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.total_live, .needs] | @tsv' <<<"$output")" $'6\t0'
  # A mark on a row that has left STALLED (back to WORKING) frees nothing: the rule is STALLED and paged.
  jq -c '(.sessions[] | select(.target == "lab/paged")) |= (.bucket = "WORKING" | .takeover_paged = true)' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  assert_equal "$(fleet_live_count "$FLEET_STATE_FILE")" 6
}

@test "a runner-started session waiting on the human frees its run units too, one carrying on past its ask keeps them" {
  two_items
  five_of_six_units
  fleet_state 3
  # fleet-sessions writes .item as {slug, is, row}: the shape the read must match (a bare string matched in tests only, ar-4554).
  add_sessions '[{target: "lab/h1", bucket: "NEEDS", reason: "1 pending ask(s)", item: {slug: "h1", is: "own", row: null}}]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.live_runs, .slots_free, .needs] | @tsv' <<<"$output")" $'3\t3\t1'
  jq -c '(.sessions[] | select(.item.slug == "h1") | .reason) = "1 pending ask(s), carrying on"' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.live_runs, .needs] | @tsv' <<<"$output")" $'5\t0'
}

@test "a runner-started session waiting its landing turn frees its run units, one at its gate keeps them" {
  two_items
  five_of_six_units
  fleet_state 3
  add_sessions '[{target: "lab/h2", bucket: "WORKING", open_job: "queue", item: {slug: "h2", is: "own", row: null}},
    {target: "lab/l1", bucket: "WORKING", open_job: "gate", item: {slug: "l1", is: "own", row: null}}]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.live_runs, .slots_free] | @tsv' <<<"$output")" $'3\t3'
  jq -c '(.sessions[] | select(.item.slug == "h2") | .open_job) = "gate"' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.live_runs, .slots_free] | @tsv' <<<"$output")" $'5\t1'

  # A row whose item moved on to another session frees nothing: the slug is that other session's now.
  jq -c '(.sessions[] | select(.item.slug == "h2")) |= (.open_job = "queue" | .item.is = "moved")' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.live_runs, .slots_free] | @tsv' <<<"$output")" $'5\t1'
}

@test "headroom counts the busy sessions: WORKING, and a NEEDS one carrying on past its own ask; a waiting NEEDS is not counted" {
  export ACCT_FLEET_CAP=6
  fleet_state 3
  # A waiting NEEDS and the parked, finished, shepherd, codex and opencode rows fleet_state adds are not counted.
  add_sessions '[{target: "lab/s1", bucket: "STALLED", reason: "PR #9 open, CI FAIL"}, {target: "lab/c1", bucket: "CHAT"}, {target: "lab/n1", bucket: "NEEDS", reason: "1 pending ask(s)"}, {target: "lab/s2", bucket: "STALLED"}]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.total_live, .working, .needs] | @tsv' <<<"$output")" $'6\t3\t1'
  jq -c '(.sessions[] | select(.target == "lab/n1") | .reason) = "1 pending ask(s), carrying on"' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.total_live, .working, .needs] | @tsv' <<<"$output")" $'7\t4\t0'
}

@test "a heavy item waits at 5 of 6 run units while a light one behind it starts" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6
  # Two heavy and one light live session: 2 + 2 + 1 = 5 units.
  local s
  for s in h1 h2 l1; do started_item "$s" "lab:game-agent-$s" run "area-$s"; done
  sed -i '/^mode:/a weight: heavy' "$AGENT_QUEUE_DIR"/running/*-h1.md "$AGENT_QUEUE_DIR"/running/*-h2.md
  printf 'game-agent-h1\ngame-agent-h2\ngame-agent-l1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  assert_equal "$(live_units)" 5
  agent-queue add --project game --slug big-one --weight heavy "big one"
  agent-queue add --project game --slug small-one --priority low --weight light "small one"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'game: small-one'
  [ -n "$(qitem queued big-one)" ] || fail "the heavy item started past the unit budget"
  [ -n "$(qitem running small-one)" ] || fail "the light item did not start"
}

@test "an urgent light item behind an urgent heavy one that does not fit still starts" {
  five_of_six_units
  agent-queue add --project game --slug big-urgent --priority urgent --weight heavy "big urgent"
  agent-queue add --project game --slug small-urgent --priority urgent --weight light "small urgent"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem running small-urgent)" ] || fail "the urgent light item did not start"
  [ -n "$(qitem queued big-urgent)" ] || fail "the heavy item started past the unit budget"
}

@test "a heavy item alone at 5 of 6 run units is a full fleet: NOOP, not BLOCKED" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6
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
  assert_output --partial 'would queue: game (beta) human, fleet, fix crash on load'
  assert_not_called 'judge called'
  cmp -s "$SANDBOX/verdicts.before" "$FLEET_DISPATCH_DIR/verdicts.jsonl" || fail "a dry run wrote verdicts"
}

@test "run starts the queue head before any board row, on its repo, and the item records the session" {
  export ACCT_FLEET_CAP=1
  game_ready
  agent-queue add --project game --slug low-one --priority low "low"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-menu'
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game"
  assert_not_called 'ptask game start fix crash on load'
  f=$(qitem running fix-menu)
  [ -n "$f" ] || fail "fix-menu is not running"
  assert_equal "$(qfield "$f" session)" lab:game-agent-1
  assert_equal "$(qfield "$f" account)" main
  [ -n "$(qitem queued low-one)" ] || fail "only one start a pass"
}

@test "the model-lane pick reads the item's headline and #size tag, never its body or weight" {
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
}

@test "the model-lane pick carries the item's kind, and the run log the verdict's class a promotion is scoped to" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high --title "fix(menu): sides overlap" "Fix the menu sides #size/s" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in classify) echo "{\"lane\":\"opus\",\"by\":\"rule\",\"model\":\"opus\",\"dispatch_model\":\"opus\",\"class\":\"fix/s\"}" ;; log) echo run-7 ;; esac'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'model-lane classify fix(menu): sides overlap --floor sonnet --size s --kind fix'
  assert_called 'model-lane log --item fix-menu --task fix(menu): sides overlap --lane opus --by rule --picked opus --ran opus --class fix/s'
}

@test "a failing model-lane still starts the item, on opus, with no lane_run" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; exit 1'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-menu'
  assert_called 'claude --model opus'
  assert_not_called 'model-lane log'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model)" opus
  [ -z "$(qfield "$f" lane_run)" ] || fail "stamped a run that was never logged"
}

@test "triage: a run pass triages before it counts its room, and a dry run does not" {
  stub fleet-triage 'echo "fleet-triage $*" >> "$NOTES_FIXTURE/calls.log"; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_not_called 'fleet-triage triage'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_called 'fleet-triage triage'
}

@test "triage: a failed triage is named in the pass and turns a quiet pass FAILED, and the pass still runs" {
  stub fleet-triage '[ "$1" = triage ] && { echo "board unreadable"; exit 1; }; exit 0'
  TRIAGE_FAILED='board unreadable' DRY=1
  run settle NOOP 'nothing to do'
  assert_output --partial 'triage failed (board unreadable); nothing to do'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'triage failed (board unreadable)'
}

@test "triage: a pass names the watch keys fleet-triage said, so the dispatch log shows a held or rowless watch" {
  stub fleet-triage '[ "$1" = triage ] && { echo "check(watch): playground-nightly tripped since: held, notes says inboxed earlier"; echo "triage: check(watch): playground-nightly has no open board row, so no red item yet"; echo "unrelated chatter"; exit 0; }; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'triage: check(watch): playground-nightly tripped since: held, notes says inboxed earlier'
  assert_output --partial 'triage: check(watch): playground-nightly has no open board row, so no red item yet'
  refute_output --partial 'unrelated chatter'
}

@test "suggest --write: a real pass stores what suggest --json prints; a dry pass writes none; a failed read, or an empty one with notes down, keeps the last" {
  echo '{"fleet": {"max_tier": 1}}' > "$DISPATCH_WORKERS"
  project game beta "$SANDBOX/repos/game"
  row game agent 'game row' "- [ ] game row #high $T"
  verdict game agent 'game row' skip   # cached, so the pass calls no judge and promotes nothing
  snap="$HOME/.local/state/agentctl/dispatch/candidates.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  [ ! -e "$snap" ] || fail "a dry pass wrote the candidates snapshot"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(jq -r .key "$snap")" "game row"
  run cmd_suggest --json
  assert_equal "$(cat "$snap")" "$output"
  before=$(cat "$snap")
  cmd_suggest() { echo partial; return 1; }
  run candidates_write
  assert_failure
  assert_equal "$(cat "$snap")" "$before"
  cmd_suggest() { :; }
  notes() { return 1; }
  run candidates_write
  assert_failure
  assert_output --partial 'notes did not answer'
  assert_equal "$(cat "$snap")" "$before"
  # The pass writes hosts.json beside it (hosts_write), so only a candidates temp file counts.
  [ -z "$(ls "${snap%/*}" | grep '^candidates\.jsonl\.')" ] || fail "a temp file was left behind: $(ls "${snap%/*}")"
  unset -f notes
  run candidates_write
  assert_success
  [ -e "$snap" ] && [ ! -s "$snap" ] || fail "an empty list with notes up did not clear the snapshot"
}

# ar-8872: candidates.jsonl was written only at a pass's tail, so a pass the unit killed at RuntimeMaxSec, or one stalled in
# its judge, left a snapshot the bar hid past SNAPSHOT_STALE_SECS (2026-12-10, both snapshots an hour old).
@test "a pass killed in its judge has already written the candidates snapshot, and the pass steps name the write after the probe" {
  game_ready
  row game agent 'game row' "- [ ] game row #high $T"
  snap="$HOME/.local/state/agentctl/dispatch/candidates.jsonl"
  # The judge call kills the pass itself, as the unit's RuntimeMaxSec does: the outermost ancestor of its command line (its
  # subshells share it). Never `pkill -o -f`: bats --jobs runs this file's tests side by side on CI, and the oldest pass on the
  # runner was another test's (ar-5747).
  export PASS_CMD="$REPO_ROOT/.local/bin/fleet-dispatch run"
  stub judge-stub 'p=$PPID pass=; while [ "$p" -gt 1 ]; do case "$(tr "\0" " " < /proc/$p/cmdline)" in *"$PASS_CMD"*) pass=$p ;; esac; p=$(sed "s/.*) //" /proc/$p/stat | cut -d" " -f2); done; kill -KILL "$pass"; sleep 5'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure 137
  [ -s "$snap" ] || fail "a pass killed in its judge left no candidates snapshot: $output"
  jq -r .key "$snap" | grep -qx "game row" || fail "the snapshot lacks the row: $(cat "$snap")"
  # The write follows the probe and goes ahead of the asks, the starts and the judge: the pass steps say so.
  rm -f "$snap"
  stub judge-stub 'cat "$NOTES_FIXTURE/judge.out" 2>/dev/null'
  verdict game agent 'game row' skip
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  local steps; steps=$(grep -o 'pass steps: .*' <<<"$output") || fail "no pass steps line: $output"
  [[ $steps == *", room "*"s, hosts "*"s, candidates "*"s, asks "*", rest ("*", judge "* ]] || fail "the candidates snapshot was not written after the probe: $steps"
  # Negative control: no candidates step ahead of the probe.
  [[ $steps != *", candidates "*"s, room "* ]] || fail "the candidates snapshot was written before the probe: $steps"
  [ -s "$snap" ] || fail "a real pass wrote no candidates snapshot"
}

@test "a pass's tail write of the candidates snapshot runs only when the early write did not land or the judge wrote verdicts since" {
  candidates_write() { echo candidates_write >> "$BATS_TEST_TMPDIR/writes"; }
  CANDIDATES="$BATS_TEST_TMPDIR/candidates.jsonl" VERDICTS="$BATS_TEST_TMPDIR/verdicts.jsonl"
  : > "$VERDICTS"; : > "$CANDIDATES"; touch -d '-1 minute' "$VERDICTS"; SECONDS=30
  candidates_end_write
  [ ! -e "$BATS_TEST_TMPDIR/writes" ] || fail "a quiet pass wrote the snapshot twice"
  # A verdict the judge wrote since: the verdicts file is newer, so the tail reads the board again.
  touch -d '+1 minute' "$VERDICTS"
  candidates_end_write
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/writes")" 1
  # Negative control: a snapshot older than this pass (its early write failed, or the pass stopped before it) is written whole.
  touch -d '-1 minute' "$VERDICTS" "$CANDIDATES"
  candidates_end_write
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/writes")" 2
  # No snapshot at all, the same.
  rm -f "$CANDIDATES"
  candidates_end_write
  assert_equal "$(wc -l < "$BATS_TEST_TMPDIR/writes")" 3
}

@test "with no account room a pass routes a Sonnet-lane item to the source with room, and records the route" {
  export ACCT_FLEET_CAP=1
  route_ready
  srcs codex:ok:5 reserve:ok:20
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-menu on codex (sol), routed by model-lane while no account has room; alt is the closest'
  assert_equal "$(outcome)" WORKED
  assert_called 'agent-codex run -m gpt-6.1-sol'
  assert_called 'claude-acct room --source codex'
  assert_called 'model-lane log --item fix-menu --task Fix the menu sides --lane sonnet --by rule --picked sonnet --ran sol --harness codex'
  # the verdict that routed it is the one logged: model-lane is asked once, not again by cmd_start
  [ "$(grep -c '^model-lane classify' "$NOTES_FIXTURE/calls.log")" -eq 1 ]
  assert_not_called '--lane eval'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" agent) $(qfield "$f" routed) $(qfield "$f" account) $(qfield "$f" origin) $(qfield "$f" model)" 'codex codex codex run sol'
}

@test "use it or lose it: at one fit the source with the lower rank wins, claude included" {
  route_ready
  acct main:ok   # rank 1
  srcs codex:ok:0.5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-menu on codex (sol), routed by model-lane'
  refute_output --partial 'while no account'
  # Negative control: the same item with codex ranked past claude runs on claude.
  agent-queue add --project game --slug fix-next --priority high "Fix the next menu" >/dev/null
  srcs codex:ok:5
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-next'
  assert_equal "$(qfield "$(qitem running fix-next)" agent)" claude
  assert_not_called 'agent-codex'
}
