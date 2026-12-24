#!/usr/bin/env bats
# A part of fleet_dispatch_run.bats (see its header), split off fleet_dispatch_run_part2.bats so neither weighs past the 220 s a file may (ci.md, ar-9862).
# shard-seconds: 200 (main run 49717914442's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'run'

@test "the model-lane pick carries the item's kind, and the run log the verdict's class a promotion is scoped to" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high --title "fix(menu): sides overlap" "Fix the menu sides #size/s" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in classify) echo "{\"lane\":\"opus\",\"by\":\"rule\",\"model\":\"opus\",\"dispatch_model\":\"opus\",\"class\":\"fix/s\"}" ;; log) echo run-7 ;; esac'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'model-lane classify fix(menu): sides overlap --floor sonnet --size s --kind fix --role menu'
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

@test "triage: a red an open row covers is named with that row in the pass log, and the pass is not failed (ar-11377)" {
  stub fleet-triage '[ "$1" = triage ] && { echo "fleet-bench: triage: open row ar-777 covers check(watch): links tripped since, so no new row"; exit 0; }; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'triage: open row ar-777 covers check(watch): links tripped since, so no new row'
  refute_output --partial 'triage failed'
}

@test "triage: a failed row write is named with its key and notes error under fleet-bench's own prefix, as the real triage says it (ar-10755)" {
  stub fleet-triage '[ "$1" = triage ] && { echo "Error: board refused the row"; echo "fleet-bench: add failed for fix(runner): tmp-gc is"; echo "fleet-bench: triage: check(watch): links has no open board row, so no red item yet"; echo "fleet-bench: 3 rows due: 0 added"; echo "fleet-bench: board write failed for fix(runner): tmp-gc is"; exit 1; }; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'triage: Error: board refused the row'
  assert_output --partial 'triage: add failed for fix(runner): tmp-gc is'
  assert_output --partial 'triage: board write failed for fix(runner): tmp-gc is'
  assert_output --partial 'triage: check(watch): links has no open board row, so no red item yet'
  refute_output --partial 'triage: 3 rows due'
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
  stub notes 'exit 1'   # the walk cannot read the board
  run candidates_write
  assert_failure
  assert_output --partial 'suggest failed'
  assert_equal "$(cat "$snap")" "$before"
  # A feed with no row and no project lists nothing, which only --stats can tell from notes being down.
  empty='case "$*" in *"board --json"*) echo "{\"rows\":[],\"done\":[],\"open_of\":{}}" ;;'
  stub notes "$empty *--stats*) exit 1 ;; esac"
  run candidates_write
  assert_failure
  assert_output --partial 'notes did not answer'
  assert_equal "$(cat "$snap")" "$before"
  # The pass writes hosts.json beside it (hosts_write), so only a candidates temp file counts.
  [ -z "$(ls "${snap%/*}" | grep '^candidates\.jsonl\.')" ] || fail "a temp file was left behind: $(ls "${snap%/*}")"
  stub notes "$empty esac"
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
  # The front (.local/bin/fleet-dispatch) execs the bash entry by its canonical path, so the pass process carries that
  # path: pwd -P, since REPO_ROOT may reach the checkout through a symlink.
  export PASS_CMD="$(cd "$REPO_ROOT" && pwd -P)/.local/src/fleet-dispatch/fleet-dispatch run"
  stub judge-stub 'p=$PPID pass=; while [ "$p" -gt 1 ]; do case "$(tr "\0" " " < /proc/$p/cmdline)" in *"$PASS_CMD"*) pass=$p ;; esac; p=$(sed "s/.*) //" /proc/$p/stat | cut -d" " -f2); done; kill -KILL "$pass"; sleep 5'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure 137
  [ -s "$snap" ] || fail "a pass killed in its judge left no candidates snapshot: $output"
  grep -qx "game row" <<<"$(jq -r .key "$snap")" || fail "the snapshot lacks the row: $(cat "$snap")"
  # The write follows the probe and goes ahead of the promote, the starts and the judge: the pass steps say so.
  rm -f "$snap"
  stub judge-stub 'cat "$NOTES_FIXTURE/judge.out" 2>/dev/null'
  verdict game agent 'game row' skip
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  local steps; steps=$(grep -o 'pass steps: .*' <<<"$output") || fail "no pass steps line: $output"
  [[ $steps == *", room "*"s, hosts "*"s, candidates "*"s, promote "*", rest ("*", judge "* ]] || fail "the candidates snapshot was not written after the probe: $steps"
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
