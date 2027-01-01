#!/usr/bin/env bats
# schedules-sync, the exporter feed and the nightly: feed paging, direct reads, jobs, quarantine lanes and the night set.
# One of the tests/unit/schedules_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# quarantine_files: o/game's base has scripts/test/quarantine.py, a stand-in that reports the
# list's line count and the --today it was given, and a two-entry config/ci/quarantine.txt beside
# nightly.json; results.py, which nothing imports, has no blob.
quarantine_files() {
  QUAR="$XDG_STATE_HOME/ci/quarantine.json"
  serve 'repos/o/game/contents/scripts/test?ref=main' <<'EOF'
[{"name":"quarantine.py","sha":"q1","type":"file"},{"name":"results.py","sha":"q3","type":"file"}]
EOF
  serve 'repos/o/game/contents/config/ci?ref=main' <<'EOF'
[{"name":"quarantine.txt","sha":"q2","type":"file"},{"name":"nightly.json","sha":"q7","type":"file"}]
EOF
  blob o/game q1 'import json, sys
a = sys.argv
n = sum(1 for l in open(a[a.index("--file") + 1]) if l.strip())
print(json.dumps({"today": a[a.index("--today") + 1], "entries": n, "rows": [{"row": "ucp-1", "entries": n, "ends": "2025-11-10", "days_left": 4}]}))'
  blob o/game q2 'P.A.one  2025-11-10  ucp-1 leak
P.A.two  2025-11-10  ucp-1 leak'
  blob o/game q7 '{"core":[]}'
}

# The nightly 50 stored its summary and suite output in the home store; 51, newer, skipped (no summary).
# o/game's clone has a stub artifact.py lister: `ls "" --run N` prints run N's artifacts (the
# entries of store/N), `get <name> --run N --dir D` copies that artifact's files into D, and a
# listed name that is not a directory fails its get; every call is logged to store/calls.
nightly_artifacts() {
  local c="$SANDBOX/clone" s="$SANDBOX/clone/store"
  mkdir -p "$c/.github/actions/artifact" "$s/51" "$s/50/playmode-summary" "$s/50/test-runs-playmode-1/suite-1" \
    "$s/50/test-runs-playmode-1/run" "$s/50/test-runs-editmode/suite-2" "$s/50/ui-shots-1"
  cat > "$c/.github/actions/artifact/artifact.py" <<'PY'
import os, shutil, sys
a = sys.argv[1:]
here = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..", "store")
with open(os.path.join(here, "calls"), "a") as f:
    f.write(os.environ["GITHUB_REPOSITORY"] + " " + " ".join(a) + "\n")
run = a[a.index("--run") + 1]
d = os.path.join(here, run)
if a[0] == "ls":
    for n in sorted(os.listdir(d)):
        print(n, run, "2025-11-13", 100)
elif os.path.isdir(os.path.join(d, a[1])):
    shutil.copytree(os.path.join(d, a[1]), a[a.index("--dir") + 1], dirs_exist_ok=True)
else:
    sys.exit("artifact: no such artifact " + a[1])
PY
  printf '%s\n' 'ok    A  ==> 3/5 passed, 0 failed, 2 known red, 0 skipped' 'FAIL  B  ==> 1/3 passed, 1 failed, 1 known red, 0 skipped' \
    'NOT RUN C  never started' > "$s/50/playmode-summary/summary.txt"
  echo '12 P.A' > "$s/50/playmode-summary/durations.txt"
  printf '%s\n' '==> known red now passes, take it off /w/config/ci/quarantine.txt: P.A.one' '  KNOWN    P.B.four (2.5s)' \
    '  Passed   P.A.one (0.3s)' '==> 3/5 passed' > "$s/50/test-runs-playmode-1/suite-1/A.txt"
  printf '%s\n' '==> known red now passes, take it off /w/config/ci/quarantine.txt: P.A.one' \
    '==> known red now passes, take it off /w/config/ci/quarantine.txt: P.A.two' > "$s/50/test-runs-playmode-1/suite-1/batch-1.txt"
  printf '%s\n' '==> known red now passes, take it off /w/config/ci/quarantine.txt: P.Log.ignored' \
    '  KNOWN    P.Log.ignored (1.0s)' > "$s/50/test-runs-playmode-1/run/editor.log"
  printf '%s\n' '==> known red now passes, take it off /w/config/ci/quarantine.txt: P.E.three("a b")' \
    '  KNOWN    P.E.five("x (y)") (10.0s)' '  KNOWN    P.B.four (2.4s)' > "$s/50/test-runs-editmode/suite-2/E.txt"
  jq --arg c "$c" '.paths = {($c): "game"} | .trackers.game.artifactStore = ".github/actions/artifact/artifact.py"' "$PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP"
}

nightly_runs() {
  runs "$(gh_run 51 .github/workflows/test.yml 2025-11-06T10:01:00Z completed success 1 workflow_dispatch '' 'Tests (all)')" \
       "$(gh_run 50 .github/workflows/test.yml 2025-11-05T10:01:00Z completed failure 1 schedule '' 'Tests (all)')" \
       "$(gh_run 49 .github/workflows/test.yml 2025-11-05T09:00:00Z completed failure 1 push '' 'Tests (affected)')" \
       "$(gh_run 48 .github/workflows/test.yml 2025-11-04T10:01:00Z completed cancelled 1 schedule '' 'Tests (all)')" "$@" | page1
}

# night_file <sha> <json>: o/game's config/ci/nightly.json on main, as the contents API answers it
night_file() {
  printf '{"sha":"%s","content":"%s"}' "$1" "$(printf '%s' "$2" | base64 -w0)" | serve 'repos/o/game/contents/config/ci/nightly.json?ref=main'
}

@test "feed: the exporter's records reach the archive, paged by cursor; its repos are not asked of GitHub in its window, older runs are" {
  game_files
  feed 0 e1 2 true "$(frec 30 1 true 2025-11-06T10:01:00Z "$JOB")" \
    "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" \
    "$(gh_run 10 .github/workflows/checks.yml 2025-11-04T10:00:00Z completed success 1 push)"
  feed 2 e1 3 false "$(frec 31 1 false 2025-11-06T11:00:00Z)"
  echo '{"jobs":[{"id":1,"name":"a","conclusion":"success","steps":[]}],"total_count":1}' | serve 'repos/o/game/actions/runs/10/attempts/1/jobs?per_page=30'
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.run_id, .source, .complete, (.jobs | map(.name))])' "$JOBS"
  assert_output '[[30,"exporter",true,["Feed fail"]],[31,"exporter",false,[]],[10,"github",true,["a"]]]'
  run jq -c '.[0].jobs[0] | [.url, .runner_name, .steps]' <(jq -s . "$JOBS")
  assert_output '["https://gh/j/7","hp-victus-1",[{"number":1,"name":"Set up job","conclusion":"success","started_at":"2025-11-06T10:02:00Z","completed_at":"2025-11-06T10:02:05Z"}]]'
  run grep -c '/jobs' "$GHD/calls"
  assert_output 1
  run jq -c '.repos[0].workflows[0].runs | map([.id, .failed_jobs])' "$STATE"
  assert_output '[[30,["Feed fail"]]]'
  run jq -c '.exporter | [.epoch, .cursor, .repos, .error]' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '["e1",3,["o/game","o/empty"],null]'
  # warm: reads on from cursor 3, appends nothing it has
  feed 3 e1 3 false ''
  : > "$KD/calls"; before=$(wc -l < "$JOBS")
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run cat "$KD/calls"
  assert_output --partial 'cursor=3&limit=100'
  refute_output --partial 'cursor=0'
  [ "$(wc -l < "$JOBS")" -eq "$before" ]
}

# late_feed <first run with no record> [time the runs were created]: o/game's runs 101 to 120, the ones before <first> with a complete job record
late_feed() {
  local recs='' r at="${2:-2025-11-06T10:01:00Z}"; local -a fed=()
  for r in $(seq 101 120); do
    fed+=("$(gh_run "$r" .github/workflows/checks.yml "$at" completed success 1 push)")
    [ "$r" -ge "$1" ] || recs+="${recs:+,}$(frec "$r" 1 true "$at" "$JOB")"
  done
  feed 0 e1 2 false "$recs" "${fed[@]}"
}

@test "feed (ar-13425): a feed that serves runs with no job detail is the repo's jobs_error, with the feed's own error null; it clears once the records come" {
  game_files
  late_feed 105
  run "$SUBJECT"
  assert_success
  assert_output --partial 'o/game: no job detail for 16 of 20 runs that ended over 60m ago'
  run jq -c '[.exporter.error, .repos["github:o/game"].error, (.repos["github:o/game"].jobs_error | startswith("no job detail for 16 of 20 runs"))]' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '[null,null,true]'
  late_feed 121
  rm "$XDG_STATE_HOME/ci/sync.json"
  run "$SUBJECT"
  assert_success
  run jq -c '.repos["github:o/game"].jobs_error' "$XDG_STATE_HOME/ci/sync.json"
  assert_output null
}

@test "negative control: a few runs with no job detail, or many that only just ended, are no jobs_error" {
  game_files
  late_feed 116
  run "$SUBJECT"
  assert_success
  run jq -c '.repos["github:o/game"].jobs_error' "$XDG_STATE_HOME/ci/sync.json"
  assert_output null
  rm -r "$XDG_STATE_HOME/ci"
  late_feed 101 2025-11-06T11:50:00Z
  run "$SUBJECT"
  assert_success
  run jq -c '.repos["github:o/game"].jobs_error' "$XDG_STATE_HOME/ci/sync.json"
  assert_output null
}

@test "feed: a new epoch (the exporter restarted) reads its window again from 0 without duplicating rows" {
  game_files
  feed 0 e1 1 false "$(frec 30 1 true 2025-11-06T10:01:00Z "$JOB")"
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  run "$SUBJECT"
  assert_success
  feed 1 e2 1 false ''
  feed 0 e2 1 false "$(frec 30 1 true 2025-11-06T10:01:00Z "$JOB")"
  : > "$KD/calls"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run grep -c cursor= "$KD/calls"
  assert_output 2
  run jq -c '.exporter | [.epoch, .cursor]' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '["e2",1]'
  run wc -l < "$JOBS"
  assert_output 1
}

@test "negative control: a feed that is down is recorded, and its repos' runs and jobs wait instead of being read from GitHub" {
  game_files
  feed 0 e1 1 false "$(frec 30 1 true 2025-11-06T10:01:00Z "$JOB")" "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)"
  run "$SUBJECT"
  assert_success
  touch "$KD/down"
  runs "$(gh_run 32 .github/workflows/test.yml 2025-11-06T11:40:00Z completed failure)" | page1
  : > "$GHD/calls"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success  # one missed pass is no failure: the error is recorded, the repo is 10 minutes old (ar-3605)
  assert_output --partial 'o/game: exporter feed'
  run jq -r '.exporter.error, .repos["github:o/game"].error, .repos["github:o/game"].synced_at' "$XDG_STATE_HOME/ci/sync.json"
  assert_line --index 0 --partial 'no endpoints available'
  assert_line --index 1 --partial 'exporter feed'
  assert_line --index 2 2025-11-06T12:00:00Z
  run grep -cE '/jobs|o/game/actions/runs' "$GHD/calls"
  assert_output 0
  run jq -sc 'map(.id)' "$LEDGER"
  assert_output '[30]'
  run jq -c '.repos[0] | [.error != null, (.workflows[0].runs | map([.id, .failed_jobs]))]' "$STATE"
  assert_output '[true,[[30,["Feed fail"]]]]'
  # still down once the last good sync is past 30 minutes: now the pass fails
  SCHEDULES_NOW=1762432800 run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'o/game: exporter feed'
  # with no feed ever read there is no repo list: nothing is read from GitHub
  rm "$JOBS" "$XDG_STATE_HOME/ci/sync.json"
  : > "$GHD/calls"
  SCHEDULES_NOW=1762431600 run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'no repo list'
  [ ! -s "$GHD/calls" ]
}

@test "negative control: a feed that fails after a page keeps that page's runs in the ledger and the state, and records the error" {
  game_files
  feed 0 e1 2 true '' "$(gh_run 40 .github/workflows/test.yml 2025-11-06T11:50:00Z in_progress null)"
  touch "$KD/down-2"
  run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'o/game: exporter feed'
  run jq -sc 'map([.id, .status])' "$LEDGER"
  assert_output '[[40,"in_progress"]]'
  run jq -c '.repos[0] | [.error != null, (.workflows[0].runs | map(.id))]' "$STATE"
  assert_output '[true,[40]]'
  run jq -c '[.exporter.cursor, .repos["github:o/game"].error != null]' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '[2,true]'
  # the page answers again: the error clears and run 40 stays
  rm "$KD/down-2"; feed 2 e1 2 false ''
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.error, (.workflows[0].runs | map(.id))]' "$STATE"
  assert_output '[null,[40]]'
}

@test "feed runs: a run the ledger holds open since before the feed's window, gone from its status's list, is read by id and closes; a fresh open one is not" {
  game_files
  feed 0 e1 1 false '' "$(gh_run 20 .github/workflows/test.yml 2025-11-04T10:00:00Z in_progress null)" \
    "$(gh_run 21 .github/workflows/test.yml 2025-11-06T11:00:00Z in_progress null)"
  gh_run 20 .github/workflows/test.yml 2025-11-04T10:00:00Z completed success | serve 'repos/o/game/actions/runs/20'
  runs "$(gh_run 21 .github/workflows/test.yml 2025-11-06T11:00:00Z in_progress null)" \
    | serve 'repos/o/game/actions/runs?status=in_progress&per_page=100&page=1'
  run "$SUBJECT"
  assert_success
  run grep -c 'actions/runs' "$GHD/calls"
  assert_output 0   # served this pass by the feed: not asked
  feed 1 e1 1 false ''
  : > "$GHD/calls"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run grep -c 'actions/runs?status=in_progress' "$GHD/calls"
  assert_output 1
  run grep -c 'actions/runs/20$' "$GHD/calls"
  assert_output 1
  run grep -c 'actions/runs/21$' "$GHD/calls"
  assert_output 0
  run "$SUBJECT" runs o/game
  run jq -c 'map([.id, .status])' <<<"$output"
  assert_output '[[20,"completed"],[21,"in_progress"]]'
}

@test "feed runs (ar-10373): a fed run reaches the ledger though its repo's GitHub reads fail in a pass that saves the cursor past it" {
  game_files
  # run 20 is held open since before the feed's window, so the next pass lists in_progress runs for o/game
  feed 0 e1 1 false '' "$(gh_run 20 .github/workflows/test.yml 2025-11-04T10:00:00Z in_progress null)"
  run "$SUBJECT"
  assert_success
  # the feed serves merge_group red 41 once; that listing fails, o/empty passes and saves the cursor at 2
  feed 1 e1 2 false '' "$(gh_run 41 .github/workflows/test.yml 2025-11-06T11:50:00Z completed failure 1 merge_group)"
  touch "$GHD/fail-o_game"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_output --partial 'o/game: '
  run jq -c '[.exporter.cursor, (.repos["github:o/game"].error != null)]' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '[2,true]'
  run "$SUBJECT" runs o/game --since 2025-11-06T11:00:00Z
  assert_success
  run jq -c 'map([.id, .event, .conclusion])' <<<"$output"
  assert_output '[[41,"merge_group","failure"]]'
}

@test "feed runs: stale open runs cost one status listing per pass, not a read each; a rerun's old attempt is read once and closes" {
  game_files
  # 20 and 22 stay queued, 23 is in progress; 24's and 25's attempt 1 were superseded by a finished attempt 2
  feed 0 e1 1 false '' "$(gh_run 20 .github/workflows/test.yml 2025-11-04T10:00:00Z queued null)" \
    "$(gh_run 22 .github/workflows/test.yml 2025-11-04T10:05:00Z queued null)" \
    "$(gh_run 23 .github/workflows/test.yml 2025-11-04T10:10:00Z in_progress null)" \
    "$(gh_run 24 .github/workflows/test.yml 2025-11-04T10:15:00Z in_progress null)" \
    "$(gh_run 24 .github/workflows/test.yml 2025-11-04T10:15:00Z completed success 2)" \
    "$(gh_run 25 .github/workflows/test.yml 2025-11-04T10:20:00Z in_progress null)" \
    "$(gh_run 25 .github/workflows/test.yml 2025-11-04T10:20:00Z completed success 2)"
  for r in 24 25; do echo '{"jobs":[],"total_count":0}' | serve "repos/o/game/actions/runs/$r/attempts/2/jobs?per_page=30"; done
  runs "$(gh_run 20 .github/workflows/test.yml 2025-11-04T10:00:00Z queued null)" \
       "$(gh_run 22 .github/workflows/test.yml 2025-11-04T10:05:00Z queued null)" \
    | serve 'repos/o/game/actions/runs?status=queued&per_page=100&page=1'
  runs "$(gh_run 23 .github/workflows/test.yml 2025-11-04T10:10:00Z in_progress null)" \
    | serve 'repos/o/game/actions/runs?status=in_progress&per_page=100&page=1'
  run "$SUBJECT"
  assert_success
  feed 1 e1 1 false ''
  # ar-4126: no listing serves attempt 1 again, so it is read from its attempt, once
  gh_run 24 .github/workflows/test.yml 2025-11-04T10:15:00Z completed cancelled | serve 'repos/o/game/actions/runs/24/attempts/1'
  echo '{"jobs":[],"total_count":0}' | serve "repos/o/game/actions/runs/24/attempts/1/jobs?per_page=30"
  : > "$GHD/calls"
  SCHEDULES_NOW=1762430700 run "$SUBJECT"
  assert_success
  run grep -c 'actions/runs/24/attempts/1$' "$GHD/calls"
  assert_output 1
  run jq -sc 'map(select(.id == 24)) | group_by(.attempt) | map(last | [.attempt, .status, .conclusion])' "$LEDGER"
  assert_output '[[1,"completed","cancelled"],[2,"completed","success"]]'
  # 25's attempt 1 is gone from GitHub (a 404): it closes, unknown and gone, once, and no pass asks
  # its jobs; left open, gone attempts took every read a pass and the rest never closed
  run grep -c 'actions/runs/25/attempts/1' "$GHD/calls"
  assert_output 1
  run jq -sc 'map(select(.id == 25)) | group_by(.attempt) | map(last | [.attempt, .status, .conclusion, .gone])' "$LEDGER"
  assert_output '[[1,"completed",null,true],[2,"completed","success",null]]'
  rows=$(wc -l < "$LEDGER")
  for pass in 1762431000 1762431600; do
    : > "$GHD/calls"
    SCHEDULES_NOW=$pass run "$SUBJECT"
    assert_success
    run grep -c 'actions/runs' "$GHD/calls"
    assert_output 2   # one listing per open status, nothing by id
  done
  [ "$(wc -l < "$LEDGER")" = "$rows" ]   # an unchanged run writes no row
  # negative control: a listing that fails errors the repo; nothing is read by id or closed
  touch "$GHD/$(key 'repos/o/game/actions/runs?status=queued&per_page=100&page=1').fail"
  : > "$GHD/calls"
  SCHEDULES_NOW=1762432200 run "$SUBJECT"
  assert_success  # the repo synced 10 minutes ago: a missed pass, not a failed one (ar-3605)
  run jq -r '.repos["github:o/game"].error' "$XDG_STATE_HOME/ci/sync.json"
  assert_output 'HTTP 502'
  run grep -c 'actions/runs/' "$GHD/calls"
  assert_output 0
  [ "$(wc -l < "$LEDGER")" = "$rows" ]
}

@test "feed runs: a status listing stops paging once it has every stale run; a stale row with no status is read by id" {
  game_files
  feed 0 e1 1 false '' "$(gh_run 20 .github/workflows/test.yml 2025-11-04T10:00:00Z queued null)" \
    "$(gh_run 25 .github/workflows/test.yml 2025-11-04T10:20:00Z queued null | jq -c 'del(.status)')"
  run "$SUBJECT"
  assert_success
  jq -nc "{workflow_runs: ([$(gh_run 20 .github/workflows/test.yml 2025-11-04T10:00:00Z queued null)] + [range(1000;1099) | {id: ., status: \"queued\"}])}" \
    | serve 'repos/o/game/actions/runs?status=queued&per_page=100&page=1'
  feed 1 e1 1 false ''
  : > "$GHD/calls"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run cat "$GHD/calls"
  assert_line 'repos/o/game/actions/runs?status=queued&per_page=100&page=1'
  refute_line --partial 'page=2'
  assert_line 'repos/o/game/actions/runs/25'
  refute_line 'repos/o/game/actions/runs/20'
}

@test "feed runs: a repo's runs come from the feed alone, and its scheduled runs reach the state; actions/runs is never listed" {
  game_files
  R30="$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z in_progress null)"
  P31="$(gh_run 31 .github/workflows/checks.yml 2025-11-06T10:05:00Z completed success 1 push)"
  feed 0 e1 1 false '' "$R30" "$P31"
  # a runs page GitHub would serve: never asked, so run 99 never lands
  runs "$(gh_run 99 .github/workflows/test.yml 2025-11-06T11:00:00Z completed success)" \
    | serve 'repos/o/game/actions/runs?per_page=100&page=1'
  run "$SUBJECT"
  assert_success
  run grep -c 'actions/runs?' "$GHD/calls"
  assert_output 0
  run jq -sc 'map([.repo, .id, .status, .path, .title, .event])' "$LEDGER"
  assert_output '[["o/game",30,"in_progress",".github/workflows/test.yml","t30","schedule"],["o/game",31,"completed",".github/workflows/checks.yml","t31","push"]]'
  run jq -c '.repos[0].workflows[0].runs | map([.id, .status])' "$STATE"
  assert_output '[[30,"in_progress"]]'
  run "$SUBJECT" runs o/game
  assert_success
  run jq -c 'map(.id)' <<<"$output"
  assert_output '[30,31]'
  # the run finishes and the feed serves its new state: the ledger and the state take it
  feed 1 e1 2 false '' "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run "$SUBJECT" runs o/game --branch main
  run jq -c 'map([.id, .status, .conclusion])' <<<"$output"
  assert_output '[[30,"completed","failure"],[31,"completed","success"]]'
  run jq -c '.repos[0].workflows[0].runs | map([.id, .conclusion])' "$STATE"
  assert_output '[[30,"failure"]]'
  [ ! -e "$XDG_STATE_HOME/ci/runs-feed.jsonl" ]
  run "$SUBJECT" compare-feed
  assert_failure 2
}

# gap_pass <now> [args...]: a pass at <now> whose feed serves nothing new
gap_pass() { local at=$1; shift; feed 1 e1 1 false ''; : > "$GHD/calls"; SCHEDULES_NOW=$at run "$SUBJECT" "$@"; }

# no_gap <from>..<to>: o/empty, the feed's other repo, ran nothing in that range
no_gap() { runs | serve "repos/o/empty/actions/runs?created=$1&per_page=100&page=1"; }

@test "feed gap (ar-5591): a repo last read before the feed's window reads the runs created in between from GitHub, once" {
  game_files
  feed 0 e1 1 false '' "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed success)"
  run "$SUBJECT"
  assert_success
  # two days pass with the lease on another machine: run 40 started and ended, and the feed's window moved past it
  runs "$(gh_run 40 .github/workflows/checks.yml 2025-11-07T08:00:00Z completed success 1 push)" \
    | serve 'repos/o/game/actions/runs?created=2025-11-06T11:00:00Z..2025-11-07T14:00:00Z&per_page=100&page=1'
  echo '{"jobs":[],"total_count":0}' | serve 'repos/o/game/actions/runs/40/attempts/1/jobs?per_page=30'
  no_gap 2025-11-06T11:00:00Z..2025-11-07T14:00:00Z
  gap_pass 1762606800   # 2025-11-08T13:00Z
  assert_success
  run grep -c 'o/game/actions/runs?created=' "$GHD/calls"
  assert_output 1
  run jq -sc 'map(select(.id == 40)) | last | [.status, .conclusion, .event]' "$LEDGER"
  assert_output '["completed","success","push"]'
  # negative control: the next pass was read ten minutes ago, so nothing is listed
  gap_pass 1762607400
  assert_success
  run grep -c 'actions/runs?' "$GHD/calls"
  assert_output 0
  # a gap a pass already stepped over is read on request, from the time given to an hour into the window
  runs | serve 'repos/o/game/actions/runs?created=2025-11-06T00:00:00Z..2025-11-07T14:10:00Z&per_page=100&page=1'
  no_gap 2025-11-06T00:00:00Z..2025-11-07T14:10:00Z
  gap_pass 1762607400 sync --fill-since 2025-11-06T00:00:00Z
  assert_success
  run grep -c 'o/game/actions/runs?created=2025-11-06T00:00:00Z..2025-11-07T14:10:00Z&per_page=100&page=1' "$GHD/calls"
  assert_output 1
  gap_pass 1762607400 sync --fill-since yesterday
  assert_failure 2
  assert_output --partial 'usage: schedules-sync sync [--fill-since'
}

@test "feed gap: a created range that fills GitHub's 1,000-run cap is halved, oldest half first, within a per-pass budget; a dead feed reads no gap" {
  game_files
  feed 0 e1 1 false '' "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed success)"
  run "$SUBJECT"
  assert_success
  for page in $(seq 1 10); do
    jq -nc --argjson p "$page" '{workflow_runs: [range(0;100) | {id: (1000 + ($p - 1) * 100 + .), status: "completed"}]}' \
      | serve "repos/o/game/actions/runs?created=2025-11-06T11:00:00Z..2025-11-07T14:00:00Z&per_page=100&page=$page"
  done
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T20:00:00Z completed success 1 push)" \
    | serve 'repos/o/game/actions/runs?created=2025-11-06T11:00:00Z..2025-11-07T00:30:00Z&per_page=100&page=1'
  runs "$(gh_run 42 .github/workflows/checks.yml 2025-11-07T09:00:00Z completed failure 1 push)" \
    | serve 'repos/o/game/actions/runs?created=2025-11-07T00:30:00Z..2025-11-07T14:00:00Z&per_page=100&page=1'
  for r in 41 42; do echo '{"jobs":[],"total_count":0}' | serve "repos/o/game/actions/runs/$r/attempts/1/jobs?per_page=30"; done
  no_gap 2025-11-06T11:00:00Z..2025-11-07T14:00:00Z
  # negative control first: with the feed down, the repos wait and ask GitHub for nothing
  touch "$KD/down"
  : > "$GHD/calls"
  SCHEDULES_NOW=1762606800 run "$SUBJECT"
  assert_failure
  run grep -c 'actions/runs?created=' "$GHD/calls"
  assert_output 0
  rm "$KD/down"
  # a pass spends one full range's calls past the first range it reads: the older half now, the rest next pass
  SCHEDULES_GAP_CALLS=10 gap_pass 1762606800
  assert_success
  run grep -c 'o/game/actions/runs?created=2025-11-06T11:00:00Z..2025-11-07T14:00:00Z' "$GHD/calls"
  assert_output 10
  run jq -r '.repos["github:o/game"].gap_since' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '2025-11-07T00:30:00Z'
  run jq -sc '[.[] | select(.id >= 41) | .id] | unique' "$LEDGER"
  assert_output '[41]'
  # the next pass starts where it stopped, to an hour into the moved window, and the gap is closed
  runs "$(gh_run 42 .github/workflows/checks.yml 2025-11-07T09:00:00Z completed failure 1 push)" \
    | serve 'repos/o/game/actions/runs?created=2025-11-07T00:30:00Z..2025-11-07T14:10:00Z&per_page=100&page=1'
  SCHEDULES_GAP_CALLS=10 gap_pass 1762607400
  assert_success
  run grep -c 'actions/runs?created=2025-11-06T11:00:00Z' "$GHD/calls"
  assert_output 0
  run jq -r '.repos["github:o/game"].gap_since // "none"' "$XDG_STATE_HOME/ci/sync.json"
  assert_output none
  run jq -sc '[.[] | select(.id >= 41) | .id] | unique' "$LEDGER"
  assert_output '[41,42]'
}

@test "direct: a run of 130 jobs pages through in pages of 30; a page that fails after the first keeps the read jobs as partial" {
  game_files
  runs "$(gh_run 40 .github/workflows/checks.yml 2025-11-04T11:00:00Z completed success 1 push)" \
       "$(gh_run 41 .github/workflows/checks.yml 2025-11-04T11:10:00Z completed success 1 push)" | page1
  # jobs_page <n>: page n of a 130-job attempt, 30 a page
  jobs_page() { jq -nc --argjson p "$1" '{total_count: 130, jobs: [range(($p - 1) * 30; [$p * 30, 130] | min) | {id: ., name: "j\(.)", conclusion: "success"}]}'; }
  jobs_page 1 | serve 'repos/o/game/actions/runs/40/attempts/1/jobs?per_page=30'
  for p in 2 3 4 5; do jobs_page "$p" | serve "repos/o/game/actions/runs/40/attempts/1/jobs?per_page=30&page=$p"; done
  jobs_page 1 | serve 'repos/o/game/actions/runs/41/attempts/1/jobs?per_page=30'
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.run_id, .complete, (.jobs | length)])' "$JOBS"
  assert_output '[[30,true,3],[41,false,30],[40,true,130]]'  # 30 is game_files' feed record
  # the partial one is asked again next pass, the complete one is not
  : > "$GHD/calls"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  run grep -c 'runs/41/attempts' "$GHD/calls"
  assert_output 2
  run grep -c 'runs/40/attempts' "$GHD/calls"
  assert_output 0
}

@test "direct: runs past the feed's window spend at most the backfill budget a pass, newest first; the rest waits; the feed's own are never read" {
  game_files
  runs "$(gh_run 40 .github/workflows/checks.yml 2025-11-04T11:00:00Z completed success 1 push)" \
       "$(gh_run 41 .github/workflows/checks.yml 2025-11-04T11:10:00Z completed success 1 push)" \
       "$(gh_run 42 .github/workflows/checks.yml 2025-11-04T11:20:00Z completed success 1 push)" \
       "$(gh_run 43 .github/workflows/checks.yml 2025-11-06T11:50:00Z completed success 1 push)" | page1
  for r in 40 41 42 43; do echo '{"jobs":[],"total_count":0}' | serve "repos/o/game/actions/runs/$r/attempts/1/jobs?per_page=30"; done
  SCHEDULES_BACKFILL_CALLS=2 run "$SUBJECT"
  assert_success
  run jq -sc 'map(.run_id)' "$JOBS"
  assert_output '[30,42,41]'
  SCHEDULES_BACKFILL_CALLS=2 SCHEDULES_NOW=1762431000 run "$SUBJECT"
  run jq -sc 'map(.run_id) | sort' "$JOBS"
  assert_output '[30,40,41,42]'
  run grep -c 'runs/43/' "$GHD/calls"
  assert_output 0  # in the window: the feed's, never asked of GitHub
}

@test "jobs: one repo's records in created order, by run and since; fails closed with no archive or bad usage" {
  run "$SUBJECT" jobs o/game
  assert_failure 1
  game_files
  feed 0 e1 2 false "$(frec 30 1 true 2025-11-06T10:01:00Z "$JOB"),$(frec 31 1 false 2025-11-06T11:00:00Z)"
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  run "$SUBJECT"
  run "$SUBJECT" jobs o/game
  assert_success
  run jq -c 'map([.run_id, .attempt, .complete])' <<<"$output"
  assert_output '[[30,1,true],[31,1,false]]'
  run "$SUBJECT" jobs O/Game --since 2025-11-06T10:30:00Z
  run jq -c 'map(.run_id)' <<<"$output"
  assert_output '[31]'
  run "$SUBJECT" jobs o/game --run 30
  run jq -c 'map(.run_id)' <<<"$output"
  assert_output '[30]'
  run "$SUBJECT" jobs o/empty
  assert_output '[]'
  run "$SUBJECT" jobs o/game --run x
  assert_failure 2
  run "$SUBJECT" jobs
  assert_failure 2
}

@test "jobs holds the job archive packed and writes its rows one at a time: its peak memory grows by less than half the archive's size (ar-13088)" {
  holds_archive_packed "$SUBJECT" jobs o/game
  run bash -c '"$1" jobs o/game | jq -c "[length, (map(.jobs | length) | unique)]"' _ "$SUBJECT"
  assert_output '[2000,[6]]'
}

@test "jobs --since picks by the run's created_at before parsing a line: a job's later time never keeps an old run, a run with none is kept" {
  mkdir -p "$(dirname "$JOBS")"
  rec() { printf '{"forge":"github","repo":"o/game","run_id":%s,"attempt":1,"created_at":%s,"source":"exporter","complete":true,"jobs":[{"id":1,"created_at":"2025-11-06T09:00:00Z"}]}\n' "$@"; }
  # the last line is outside the window and stops a parse of it (its repo is no string): picked out, it is never parsed
  { rec 50 '"2025-11-06T01:00:00Z"'; rec 51 null; rec 52 '"2025-11-06T05:00:00Z"'; echo '{"repo":"o/game", torn'
    echo '{"forge":"github","repo":7,"run_id":53,"attempt":1,"created_at":"2025-11-06T02:00:00Z","jobs":[{"repo":"o/game"}]}'; } > "$JOBS"
  run "$SUBJECT" jobs o/game --since 2025-11-06T03:00:00Z
  assert_success
  run jq -c 'map(.run_id)' <<<"$output"
  assert_output '[51,52]'
  run "$SUBJECT" jobs o/game --run 5 --since 2025-11-06T00:00:00Z
  assert_output '[]'
}

@test "a moved repo: its rows under the old slug, in any case, are refiled under the new one, which the ledger lists one of its run ids under" {
  mkdir -p "$(dirname "$JOBS")"
  run_row() { printf '{"forge":"github","repo":"%s","id":%s,"attempt":1,"status":"completed","conclusion":"success","created_at":"2025-11-06T0%s:00:00Z"}\n' "$@"; }
  rec() { printf '{"forge":"%s","repo":"%s","run_id":%s,"attempt":1,"created_at":"2025-11-06T0%s:00:00Z","source":"exporter","complete":true,"jobs":[]}\n' "$@"; }
  # run 20 is listed under both slugs, as a pass re-lists a moved repo's runs; 21, 23 (another spelling) and Gone/Repo's 22
  # only under their old one; the new slug's own record of 20 is incomplete, so the old complete one wins
  { run_row O/Game 20 1; run_row Old/Game 20 1; run_row Old/Game 21 2; run_row Gone/Repo 22 3; run_row old/game 23 4; } > "$LEDGER"
  { rec github Old/Game 20 1; rec github Old/Game 21 2; rec github Gone/Repo 22 3; rec forgejo Old/Game 20 4; rec github old/game 23 5
    rec github O/Game 20 1 | jq -c '.complete = false'; } > "$JOBS"
  game_files
  feed 0 e1 1 false ''
  runs | page1
  run "$SUBJECT"
  assert_success
  assert_output --partial "schedules-sync: refiled Old/Game under O/Game, old/game under O/Game"
  run jq -sc 'map(select(.id < 30) | [.repo, .id]) | sort' "$LEDGER"
  assert_output '[["Gone/Repo",22],["O/Game",20],["O/Game",21],["O/Game",23]]'
  run jq -sc 'map(select(.run_id < 30) | [.forge, .repo, .run_id, .complete]) | sort' "$JOBS"
  assert_output '[["forgejo","Old/Game",20,true],["github","Gone/Repo",22,true],["github","O/Game",20,true],["github","O/Game",21,true],["github","O/Game",23,true]]'
  run "$SUBJECT" jobs o/game
  run jq -c 'map(select(.run_id < 30) | .run_id) | sort' <<<"$output"
  assert_output '[20,21,23]'
  # once: the next pass has nothing left to refile
  run "$SUBJECT"
  refute_output --partial "refiled"
}

@test "jobs --run reads a moved repo's record archived under its old slug, before a pass refiles it" {
  mkdir -p "$(dirname "$JOBS")"
  run_row() { printf '{"forge":"github","repo":"%s","id":%s,"attempt":1,"status":"completed","conclusion":"success","created_at":"2025-11-06T0%s:00:00Z"}\n' "$@"; }
  rec() { printf '{"forge":"%s","repo":"%s","run_id":%s,"attempt":1,"created_at":"2025-11-06T0%s:00:00Z","source":"exporter","complete":true,"jobs":[]}\n' "$@"; }
  # run 20 is in the ledger under O/Game and archived under Old/Game; run 22 is Gone/Repo's, a repo that did not move
  { run_row O/Game 20 1; run_row Gone/Repo 22 3; } > "$LEDGER"
  { rec github Old/Game 20 1; rec github Gone/Repo 22 3; } > "$JOBS"
  run "$SUBJECT" jobs o/game --run 20
  assert_success
  run jq -c 'map([.repo, .run_id])' <<<"$output"
  assert_output '[["O/Game",20]]'
  run "$SUBJECT" jobs o/game --run 20 --since 2025-11-06T02:00:00Z
  assert_output '[]'
  run "$SUBJECT" jobs o/game --run 22
  assert_output '[]'
  run "$SUBJECT" jobs o/game
  assert_output '[]'
}

@test "quarantine: a lane per repo with quarantine.py and quarantine.txt on its base: its report, and the last nightly's KNOWN and now-passing counts" {
  game_files; quarantine_files; nightly_artifacts; nightly_runs
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos | map([.repo, .base, .error, .report.today, .report.entries, .report.rows[0].row, .files])' "$QUAR"
  assert_output '[["o/game","main",null,"2025-11-06",2,"ucp-1",{"scripts/test/quarantine.py":"q1","config/ci/quarantine.txt":"q2","config/ci/nightly.json":"q7"}]]'
  # 51 has no summary (a skipped night), so 50 is the last nightly; an editor.log is not read,
  # and a test named in a batch and alone counts once.
  run jq -c '.repos[0] | [.nightly.run_id, .nightly.known, .nightly.now_passing, .nightly.now_passing_tests, .nightly.logs, .no_summary]' "$QUAR"
  assert_output '[50,3,3,["P.A.one","P.A.two","P.E.three(\"a b\")"],2,["51:1"]]'
  # the quarantined tests results.py marked KNOWN (failed), once each; a test in neither list did not run
  run jq -c '.repos[0].nightly.known_tests' "$QUAR"
  assert_output '["P.B.four","P.E.five(\"x (y)\")"]'
  # a repo with no quarantine is no lane, and is asked again a day later, not every pass
  run jq -c '.absent' "$QUAR"
  assert_output '{"o/empty":"2025-11-06T12:00:00Z"}'

  : > "$GHD/calls"
  TZ=UTC run "$SUBJECT"
  assert_success
  # warm: each unchanged listing is a 304, no blob is asked again, o/empty waits
  run grep -E 'scripts/test|config/ci\?|blobs/q|artifacts' "$GHD/calls"
  assert_output 'repos/o/game/contents/scripts/test?ref=main (conditional)
repos/o/game/contents/config/ci?ref=main (conditional)'
  run jq -c '.repos[0] | [.nightly.run_id, .nightly.now_passing, .report.entries, .error]' "$QUAR"
  assert_output '[50,3,2,null]'

  # a day later the report's today moves with no new read of the list
  : > "$GHD/calls"
  SCHEDULES_NOW=$((SCHEDULES_NOW + 86400)) TZ=UTC run "$SUBJECT"
  run jq -c '[.repos[0].report.today, .absent]' "$QUAR"
  assert_output '["2025-11-07",{"o/empty":"2025-11-07T12:00:00Z"}]'
  run grep -c 'blobs/q' "$GHD/calls"
  assert_output 0
}

@test "quarantine: a lane from before the repo paths drops its bare file names" {
  game_files; quarantine_files; nightly_artifacts; nightly_runs
  mkdir -p "$(dirname "$QUAR")"
  printf '%s' '{"repos":[{"repo":"o/game","base":"main","etag":"old","files":{"quarantine.py":"q1","quarantine.txt":"q2"},"report":{"today":"2025-11-05"}}]}' > "$QUAR"
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos[0].files' "$QUAR"
  assert_output '{"scripts/test/quarantine.py":"q1","config/ci/quarantine.txt":"q2","config/ci/nightly.json":"q7"}'
}

@test "quarantine: the nightly's test-runs come from the store, never GitHub's artifacts API" {
  game_files; quarantine_files; nightly_artifacts; nightly_runs
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.nightly.run_id, .nightly.known, .nightly.logs, .no_summary, .error]' "$QUAR"
  assert_output '[50,3,2,["51:1"],null]'
  run grep -c 'artifacts' "$GHD/calls"
  assert_output 0
  run cat "$SANDBOX/clone/store/calls"
  assert_line 'o/game ls  --run 51'
  assert_line --partial 'o/game get test-runs-playmode-1 --run 50 --dir '
  # warm: the run attempt is read once, so the next pass asks the store nothing
  : > "$SANDBOX/clone/store/calls"
  TZ=UTC run "$SUBJECT"
  assert_success
  run cat "$SANDBOX/clone/store/calls"
  assert_output ''
  run jq -c '.repos[0] | [.nightly.run_id, .error]' "$QUAR"
  assert_output '[50,null]'
}

@test "negative control: a repo with no artifactStore has no nightly read, and GitHub's artifacts API is never asked" {
  game_files; quarantine_files; nightly_runs
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.nightly, .error, (.no_summary | length > 0)]' "$QUAR"
  assert_output '[null,null,true]'
  run grep -c 'artifacts' "$GHD/calls"
  assert_output 0
}

@test "negative control: an artifactStore the map cannot place in a clone is the lane's error, and GitHub is not asked instead" {
  game_files; quarantine_files; nightly_artifacts; nightly_runs
  jq '.paths = {}' "$PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP"
  TZ=UTC run "$SUBJECT"
  assert_success
  run grep -c 'artifacts' "$GHD/calls"
  assert_output 0
  run jq -c '.repos[0] | (.error | test("artifactStore"))' "$QUAR"
  assert_output true
}

@test "quarantine: on a machine without the artifactStore's clone the lane has its report and no nightly read, with no error" {
  game_files; quarantine_files; nightly_artifacts; nightly_runs
  jq --arg c "$SANDBOX/no-clone" '.paths = {($c): "game"}' "$PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP"
  TZ=UTC run "$SUBJECT"
  assert_success
  refute_output --partial 'artifact store'
  # no run is judged summary-less, so a later pass with the clone still reads them
  run jq -c '.repos[0] | [.report.entries, .nightly, .no_summary, .error]' "$QUAR"
  assert_output '[2,null,[],null]'
  run cat "$SANDBOX/clone/store/calls"
  assert_failure
}

@test "negative control: a nightly read that fails keeps the last good lane with the error, and the pass still exits 0" {
  game_files; quarantine_files; nightly_artifacts; nightly_runs
  TZ=UTC run "$SUBJECT"
  assert_success
  # a newer nightly whose listed summary cannot be fetched
  mkdir -p "$SANDBOX/clone/store/52" && touch "$SANDBOX/clone/store/52/playmode-summary"
  nightly_runs "$(gh_run 52 .github/workflows/test.yml 2025-11-06T11:00:00Z completed success 1 workflow_dispatch '' 'Tests (all)')"
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.nightly.run_id, .nightly.known, .report.entries, (.error | test("no such artifact"))]' "$QUAR"
  assert_output '[50,3,2,true]'
  # a report that fails is the lane's error too, never a blank
  blob o/game q1b 'import sys; sys.exit("quarantine.txt:3: needs a date")'
  sed -i 's/"q1"/"q1b"/' "$GHD/$(key 'repos/o/game/contents/scripts/test?ref=main')"
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.report.entries, .error]' "$QUAR"
  assert_output '[2,"quarantine.py report: quarantine.txt:3: needs a date"]'
}

@test "quarantine: a report that imports siblings, which read a table by its repo-root path, runs from the cache" {
  game_files; quarantine_files; nightly_artifacts; nightly_runs
  # as the playground's: quarantine.py imports flake_patterns.py, which reads config/ci/flake-causes.json
  # at the path config_paths.py gives, from the repo root two levels above itself, and imports
  # playmode_dirs.py, which opens playmode-dirs.txt beside itself by a string literal (ar-9503)
  serve 'repos/o/game/contents/scripts/test?ref=main' <<'EOF'
[{"name":"quarantine.py","sha":"q4","type":"file"},{"name":"flake_patterns.py","sha":"q5","type":"file"},
 {"name":"config_paths.py","sha":"q8","type":"file"},{"name":"playmode_dirs.py","sha":"q9","type":"file"},
 {"name":"playmode-dirs.txt","sha":"q10","type":"file"}]
EOF
  serve 'repos/o/game/contents/config/ci?ref=main' <<'EOF'
[{"name":"quarantine.txt","sha":"q2","type":"file"},{"name":"flake-causes.json","sha":"q6","type":"file"}]
EOF
  blob o/game q4 'import json, sys
import flake_patterns
a = sys.argv
print(json.dumps({"today": a[a.index("--today") + 1], "entries": 2, "rows": [], "causes": flake_patterns.names()}))'
  blob o/game q5 'import json
import config_paths
from playmode_dirs import PLAYMODE
def names():
    with open(config_paths.FLAKE_CAUSES) as f:
        return [c["name"] for c in json.load(f)["causes"]]'
  blob o/game q8 'import os
ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", ".."))
FLAKE_CAUSES = os.path.join(ROOT, "config/ci/flake-causes.json")'
  blob o/game q9 'import os
with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "playmode-dirs.txt")) as f:
    PLAYMODE = tuple(s for s in f.read().split() if s)'
  blob o/game q10 'Assets/Tests/PlayMode'
  blob o/game q6 '{"causes":[{"name":"frame-timing"}]}'
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.error, .report.causes, (.files | keys)]' "$QUAR"
  assert_output '[null,["frame-timing"],["config/ci/flake-causes.json","config/ci/quarantine.txt","scripts/test/config_paths.py","scripts/test/flake_patterns.py","scripts/test/playmode-dirs.txt","scripts/test/playmode_dirs.py","scripts/test/quarantine.py"]]'

  # a day later both listings are a 304: the report runs again from the cached siblings, no blob read
  : > "$GHD/calls"
  SCHEDULES_NOW=$((SCHEDULES_NOW + 86400)) TZ=UTC run "$SUBJECT"
  run jq -c '.repos[0] | [.error, .report.today, .report.causes]' "$QUAR"
  assert_output '[null,"2025-11-07",["frame-timing"]]'
  run grep -c 'blobs/q' "$GHD/calls"
  assert_output 0

  # a lane cached under the older closure rule, without the literal-named table, lists again though both listings
  # would be a 304, and reads only the two blobs it lacks (ar-9503)
  jq '.repos[0] |= (del(.closure) | .files |= with_entries(select(.key | test("playmode") | not)))' "$QUAR" > "$SANDBOX/q" && mv "$SANDBOX/q" "$QUAR"
  rm "$XDG_STATE_HOME/ci/quarantine/o/game/scripts/test/playmode_dirs.py" "$XDG_STATE_HOME/ci/quarantine/o/game/scripts/test/playmode-dirs.txt"
  : > "$GHD/calls"
  SCHEDULES_NOW=$((SCHEDULES_NOW + 86400)) TZ=UTC run "$SUBJECT"
  run jq -c '.repos[0] | [.error, .report.causes, (.files | keys | map(select(test("playmode"))))]' "$QUAR"
  assert_output '[null,["frame-timing"],["scripts/test/playmode-dirs.txt","scripts/test/playmode_dirs.py"]]'
  run grep -o 'blobs/q[0-9a-z]*' "$GHD/calls"
  assert_output 'blobs/q9
blobs/q10'

  # the table moves: only its blob is read again
  blob o/game q6b '{"causes":[{"name":"frame-timing"},{"name":"scene-load"}]}'
  sed -i 's/"q6"/"q6b"/' "$GHD/$(key 'repos/o/game/contents/config/ci?ref=main')"
  : > "$GHD/calls"
  SCHEDULES_NOW=$((SCHEDULES_NOW + 86400)) TZ=UTC run "$SUBJECT"
  run jq -c '.repos[0] | [.error, .report.causes]' "$QUAR"
  assert_output '[null,["frame-timing","scene-load"]]'
  run grep -o 'blobs/q[0-9a-z]*' "$GHD/calls"
  assert_output 'blobs/q6b'

  # a sibling the base drops leaves the cache, so it is never imported or read from there
  quarantine_files
  SCHEDULES_NOW=$((SCHEDULES_NOW + 86400)) TZ=UTC run "$SUBJECT"
  run bash -c 'cd "$1" && find scripts/test config/ci -maxdepth 1 -type f | sort' _ "$XDG_STATE_HOME/ci/quarantine/o/game"
  assert_output 'config/ci/nightly.json
config/ci/quarantine.txt
scripts/test/quarantine.py'
}

@test "quarantine: a module the reader newly imports, at any depth, is cached from the listing with no hand list" {
  game_files; quarantine_files; nightly_artifacts; nightly_runs
  TZ=UTC run "$SUBJECT"
  assert_success
  # the base's reader gains a sibling that imports another, as the playground's flake_patterns.py gained
  # playmode_dirs (#3739): one in a function, one by `from x import`
  serve 'repos/o/game/contents/scripts/test?ref=main' <<'EOF'
[{"name":"quarantine.py","sha":"q9","type":"file"},{"name":"rows.py","sha":"q10","type":"file"},
 {"name":"playmode_dirs.py","sha":"q11","type":"file"},{"name":"results.py","sha":"q3","type":"file"}]
EOF
  blob o/game q9 'import json, sys
def main():
    import rows
    a = sys.argv
    print(json.dumps({"today": a[a.index("--today") + 1], "entries": 2, "rows": [{"row": rows.ROW}]}))
main()'
  blob o/game q10 'from playmode_dirs import PLAYMODE
ROW = PLAYMODE'
  blob o/game q11 'PLAYMODE = "ucp-9"'
  : > "$GHD/calls"
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.error, .report.rows[0].row, (.files | keys)]' "$QUAR"
  assert_output '[null,"ucp-9",["config/ci/nightly.json","config/ci/quarantine.txt","scripts/test/playmode_dirs.py","scripts/test/quarantine.py","scripts/test/rows.py"]]'
  # only the moved reader and its new imports are read; results.py, which nothing imports, never is
  run bash -c 'grep -o "blobs/q[0-9a-z]*" "$1" | sort' _ "$GHD/calls"
  assert_output 'blobs/q10
blobs/q11
blobs/q9'
}

@test "negative control: a base with quarantine.py but no config/ci/quarantine.txt has no lane" {
  game_files; quarantine_files; nightly_runs
  echo '[{"name":"nightly.json","sha":"q7","type":"file"}]' | serve 'repos/o/game/contents/config/ci?ref=main'
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '[.repos, (.absent | keys)]' "$QUAR"
  assert_output '[[],["o/empty","o/game"]]'
}

@test "night set: config/ci/nightly.json (core, wide, extended) is kept on the repo's entry as night, wide, held, an unchanged one is a 304, a missing one is asked again a day later" {
  game_files; runs | page1
  night_file n1 '{"_comment": "x", "core": {"test.yml": "Tests (all)"}, "wide": {"hd.yml": "HD (all)"}, "extended": {"multi.yml": "Multi (all)"}}'
  run "$SUBJECT"
  assert_success
  run jq -c '.repos | map([.repo, .night.night, .night.wide, .night.held, .night.sha, .night_absent])' "$STATE"
  assert_output '[["o/game",{"test.yml":"Tests (all)"},{"hd.yml":"HD (all)"},{"multi.yml":"Multi (all)"},"n1",null],["o/empty",null,null,null,null,"2025-11-06T12:00:00Z"]]'

  # warm: the same file is a conditional 304 and keeps its night; o/empty is not asked for a day
  : > "$GHD/calls"
  run "$SUBJECT"
  assert_success
  run grep nightly.json "$GHD/calls"
  assert_output 'repos/o/game/contents/config/ci/nightly.json?ref=main (conditional)'
  run jq -c '.repos[0].night | [.night, .sha]' "$STATE"
  assert_output '[{"test.yml":"Tests (all)"},"n1"]'

  # a moved sha is read again; a day on, o/empty is asked again and still has none
  night_file n2 '{"core": {"test.yml": "Tests (all)", "soak.yml": "Soak (all)"}}'
  : > "$GHD/calls"
  SCHEDULES_NOW=$((SCHEDULES_NOW + 86400)) run "$SUBJECT"
  assert_success
  run jq -c '.repos | map([.night.night, .night.held, .night.sha, .night_absent])' "$STATE"
  assert_output '[[{"test.yml":"Tests (all)","soak.yml":"Soak (all)"},{},"n2",null],[null,null,null,"2025-11-07T12:00:00Z"]]'
  run grep -c 'o/empty/contents/config/ci/nightly.json' "$GHD/calls"
  assert_output 1
}

@test "night set: a failed read of nightly.json keeps the last set with its error, and the repo's sync stays good" {
  game_files; runs | page1
  night_file n1 '{"core": {"test.yml": "Tests (all)"}}'
  run "$SUBJECT"
  assert_success
  touch "$GHD/repos_o_game_contents_config_ci_nightly.json_ref_main.fail"
  run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.error, .night.night, .night.sha, .night.error]' "$STATE"
  assert_output '[null,{"test.yml":"Tests (all)"},"n1","HTTP 502"]'
  # The next good read (a 304) clears it: a kept error held every nightly: item on the repo for good.
  rm "$GHD/repos_o_game_contents_config_ci_nightly.json_ref_main.fail"
  run "$SUBJECT"
  assert_success
  run jq -c '.repos[0].night | [.night, .sha, has("error")]' "$STATE"
  assert_output '[{"test.yml":"Tests (all)"},"n1",false]'
}

@test "negative control: a nightly.json that is not a JSON object is kept with its error, never read as an empty night" {
  game_files; runs | page1
  night_file n3 '["test.yml"]'
  run "$SUBJECT"
  assert_success
  run jq -c '.repos[0].night | [.night, .held, .sha, .error]' "$STATE"
  assert_output '[{},{},"n3","config/ci/nightly.json: not a JSON object"]'
  # Unchanged on the next pass, it stays broken.
  run "$SUBJECT"
  run jq -c '.repos[0].night.error' "$STATE"
  assert_output '"config/ci/nightly.json: not a JSON object"'
}
