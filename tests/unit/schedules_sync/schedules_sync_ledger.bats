#!/usr/bin/env bats
# schedules-sync, the run ledger: workflows, pending, ledger rows, Forgejo reads, job logs and runs.
# One of the tests/unit/schedules_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# pending: the nightly:<repo> hold's answer, from a hand-written state file and run ledger. The
# desk is in Los Angeles (PST in 2026-11): the night runner starts a pass at 22:00 local, 06:00 UTC
# the next day. Only the night set counts: drop-closed-gates.yml fires every 10 minutes all day.
# pstate <synced_at> [<night set JSON>]
pstate() {
  mkdir -p "$(dirname "$STATE")"
  local set_='{"night": {"test.yml": "Tests (all)"}, "wide": {}, "held": {"soak.yml": "Soak (all)"}}'
  jq -n --arg s "$1" --argjson n "${2:-$set_}" \
    '{repos: [{repo: "o/game", base: "main", synced_at: $s, night: $n, workflows: [
    {path: ".github/workflows/drop-closed-gates.yml", crons: ["*/10 * * * *"], timeout_min: 5,
     runs: [{id: 90, created_at: $s, status: "in_progress"}]}]}]}' > "$STATE"
}

# lrun <id> <file> <title> <branch> <created_at> <status> [<ended_at>]: one ledger row
lrun() {
  mkdir -p "$(dirname "$LEDGER")"
  jq -nc --argjson id "$1" --arg p ".github/workflows/$2" --arg w "$3" --arg b "$4" --arg c "$5" --arg st "$6" --arg e "${7:-}" \
    '{forge: "github", repo: "o/game", id: $id, attempt: 1, workflow: $w, path: $p, title: $w, branch: $b,
      event: "workflow_dispatch", status: $st, created_at: $c, ended_at: (if $e == "" then null else $e end)}' >> "$LEDGER"
}

pnow() { TZ=America/Los_Angeles date -d "$1" +%s; }

# fj_web <repo> <run> <job> <json>: the run page's answer for one job (see curl-stub)
fj_web() { echo "$4" > "$FJD/$(echo "fj.test/$1/actions/runs/$2/jobs/$3/attempt/1" | tr '/?&=' '____')"; }

# fj_public <repo>: the repo's page answers without a login
fj_public() { echo '<html>' > "$FJD/$(echo "fj.test/$1" | tr '/?&=' '____')"; }

# fj_state <jobs json> <steps json>: the page's JSON for one job: the run's jobs and this job's steps
fj_state() {
  printf '{"state":{"run":{"jobs":%s},"currentJob":{"allAttempts":[{"time_since_started_html":"<relative-time datetime=\\"2025-11-06T10:00:00Z\\">x</relative-time>"}],"steps":%s}},"logs":{"stepsLog":[]}}' "$1" "$2"
}

FJ_JOBS='[{"id":11,"name":"build","status":"failure","duration":"12s"},{"id":12,"name":"deploy","status":"skipped","duration":"0s"}]'

FJ_STEPS='[{"summary":"Set up job","duration":"1s","status":"success"},{"summary":"Test","duration":"1m5s","status":"failure"}]'

fj_one_run() {  # run 4 of o/fj, finished with a failed job
  fj_list o/fj
  fj_page "$(fj_task 7 4 failure 2025-11-06T10:00:00Z)" "$(fj_task 6 4 skipped 2025-11-06T10:00:00Z)" | fj_serve 1
  fj_run 4 2025-11-06T10:02:00Z
}

# lrow <id> <attempt> <branch> <created> <conclusion>: one ledger row of o/game
lrow() {
  printf '{"forge":"github","repo":"o/game","id":%s,"attempt":%s,"workflow":"T","branch":"%s","status":"completed","conclusion":"%s","created_at":"%s"}\n' \
    "$1" "$2" "$3" "$5" "$4" >> "$LEDGER"
}

@test "a pass records each scheduled workflow: cron, critical-path timeout, purpose, jobs, runs newest first" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" \
       "$(gh_run 29 .github/workflows/other.yml 2025-11-06T09:00:00Z completed failure)" \
       "$(gh_run 20 .github/workflows/test.yml 2025-11-05T10:01:00Z completed success)" | page1
  run "$SUBJECT"
  assert_success
  assert_output "$STATE"
  run jq -c '.repos[0] | [.repo, .synced_at, .error, (.workflows | map(.path))]' "$STATE"
  assert_output '["o/game","2025-11-06T12:00:00Z",null,[".github/workflows/test.yml"]]'
  run jq -c '.repos[0].workflows[0] | [.name, .crons, .timeout_min, .purpose]' "$STATE"
  # plan 10 -> play 120 -> report (no timeout: GitHub's 360) is the longest path
  assert_output '["Tests",["0 10 * * *"],490,"Nightly on main: every class. 10:00 UTC is 03:00 at the desk."]'
  run jq -c '.repos[0].workflows[0].jobs | map([.id, .needs, .timeout_min])' "$STATE"
  assert_output '[["plan",[],10],["play",["plan"],120],["report",["play"],360],["lint",[],5]]'
  run jq -c '.repos[0].workflows[0].runs | map([.id, .conclusion, .ended_at, .failed_jobs, .url])' "$STATE"
  assert_output '[[30,"failure","2025-11-06T10:01:00Z",["PlayMode 2","PlayMode 8"],"https://gh/r/30"],[20,"success","2025-11-05T10:01:00Z",[],"https://gh/r/20"]]'
}

@test "negative control: a repo with no workflows dir, or none scheduled, is an empty list; its runs still reach the ledger" {
  game_files
  rm "$GHD/$(key repos/o/game/git/blobs/s1)"
  blob o/game s1 "$PUSHONLY"
  runs "$(gh_run 40 .github/workflows/checks.yml 2025-11-06T11:00:00Z completed failure 1 push)" | page1
  run "$SUBJECT"
  assert_success
  run jq -c '.repos | map([.repo, .error, .workflows])' "$STATE"
  assert_output '[["o/game",null,[]],["o/empty",null,[]]]'
  run jq -sc 'map([.repo, .id, .event, .conclusion])' "$LEDGER"
  assert_output '[["o/game",40,"push","failure"]]'
}

@test "each finished run's jobs are read once into the archive; failed jobs come from it (SCHEDULES_RUNS)" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" \
       "$(gh_run 20 .github/workflows/test.yml 2025-11-05T10:01:00Z completed failure)" | page1
  echo '{"jobs":[]}' | serve 'repos/o/game/actions/runs/20/attempts/1/jobs?per_page=30'
  SCHEDULES_RUNS=1 run "$SUBJECT"
  assert_success
  run jq -c '.repos[0].workflows[0].runs | map([.id, .failed_jobs])' "$STATE"
  assert_output '[[30,["PlayMode 2","PlayMode 8"]]]'
  run grep -c '/jobs' "$GHD/calls"
  assert_output 1  # 30 is the feed's; 20, past its window, is read from GitHub
  run jq -sc 'map([.run_id, .attempt, .source, .complete, (.jobs | length)])' "$JOBS"
  assert_output '[[30,1,"exporter",true,3],[20,1,"github",true,0]]'
  : > "$GHD/calls"
  run "$SUBJECT"
  run grep -c '/jobs' "$GHD/calls"
  assert_output 0
}

@test "a warm pass rereads no unchanged file and no finished run's jobs, but a run that finished since is refreshed" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" \
       "$(gh_run 31 .github/workflows/test.yml 2025-11-06T11:30:00Z in_progress null)" | page1
  run "$SUBJECT"
  assert_success
  run jq -c '.repos[0].workflows[0].runs | map([.id, .status, .conclusion, .ended_at, .failed_jobs])' "$STATE"
  assert_output '[[31,"in_progress",null,null,[]],[30,"completed","failure","2025-11-06T10:01:00Z",["PlayMode 2","PlayMode 8"]]]'

  : > "$GHD/calls"
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" \
       "$(gh_run 31 .github/workflows/test.yml 2025-11-06T11:30:00Z completed failure)" | page1
  fedjobs 31 2025-11-06T11:30:00Z '{"name":"Plan","conclusion":"failure"}'
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run jq -c '.repos[0].workflows[0].runs | map([.id, .conclusion, .failed_jobs])' "$STATE"
  assert_output '[[31,"failure",["Plan"]],[30,"failure",["PlayMode 2","PlayMode 8"]]]'
  run grep -cE 'git/blobs|runs/30/' "$GHD/calls"
  assert_output 0
}

@test "a repo gh cannot read keeps its last good entry with the error; the pass exits 1 once that entry is past 30 minutes" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  run "$SUBJECT"
  assert_success
  touch "$GHD/fail-o_game"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success  # a missed pass: the next one rides out an upstream blip, so the unit does not fail (ar-3605)
  assert_output --partial 'o/game: gh api'
  run jq -c '.generated_at, (.repos | map([.repo, .synced_at, (.error != null), (.workflows | length)]))' "$STATE"
  assert_line --index 0 '"2025-11-06T12:10:00Z"'
  assert_line --index 1 '[["o/game","2025-11-06T12:00:00Z",true,1],["o/empty","2025-11-06T12:10:00Z",false,0]]'
  SCHEDULES_NOW=1762432200 run "$SUBJECT"
  assert_success  # 30 minutes to the second: not yet past
  SCHEDULES_NOW=1762432260 run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'o/game: gh api'
}

@test "a read the gh wrapper defers for the REST reserve keeps the last state with one short error, and the pass exits 0" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  run "$SUBJECT"
  assert_success
  touch "$GHD/defer"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  assert_output --partial 'kept for gates and merges'
  run jq -c '.repos | map_values(.error)' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '{"github:o/game":"GitHub REST budget under the reserve: waits for the reset","github:o/empty":"GitHub REST budget under the reserve: waits for the reset"}'
  run jq -c '.repos | map([.repo, .synced_at, (.workflows | length)])' "$STATE"
  assert_output '[["o/game","2025-11-06T12:00:00Z",1],["o/empty","2025-11-06T12:00:00Z",0]]'
  rm "$GHD/defer"; touch "$GHD/fail-o_game"
  SCHEDULES_NOW=1762432800 run "$SUBJECT"
  assert_failure 1  # a deferred read moved no synced_at: 12:00 is past 30 minutes now
}

@test "a read the gh wrapper holds for the GitHub App's back-off names the App, not the user's reserve (ar-13061)" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  run "$SUBJECT"
  assert_success
  echo "gh: the GitHub App's budget for o is rate limited, backing off until 14:31:27; schedules-sync waits, since only GH_RESERVE_CALLERS and a terminal without a pipe use your token" > "$GHD/defer"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run jq -c '[.repos[].error] | unique' "$STATE"
  assert_output '["GitHub App budget for o is rate limited, backing off until 14:31:27: waits for it"]'
  run jq -c '.repos | map_values([.error_shared, .error_reset])' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '{"github:o/game":["app",null],"github:o/empty":["app",null]}'
}

@test "a pass starts no repo past SCHEDULES_PASS_BUDGET_S: the repos left keep their state, and fail the pass once past 30 minutes (ar-3605)" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  run "$SUBJECT"
  assert_success
  : > "$GHD/calls"
  SCHEDULES_PASS_BUDGET_S=0 SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  assert_output --partial 'pass budget of 0s spent, 2 repo(s) left to the next pass: o/game, o/empty'
  [ ! -s "$GHD/calls" ]  # no repo was started
  run jq -c '.repos | map([.repo, .synced_at, (.workflows | length)])' "$STATE"
  assert_output '[["o/game","2025-11-06T12:00:00Z",1],["o/empty","2025-11-06T12:00:00Z",0]]'
  SCHEDULES_PASS_BUDGET_S=0 SCHEDULES_NOW=1762432800 run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'pass budget of 0s spent'
  # the oldest sync goes first, so a repo left behind starts the next pass; the state keeps the list's order
  touch "$GHD/fail-o_game"
  SCHEDULES_NOW=1762433400 run "$SUBJECT"
  rm "$GHD/fail-o_game"; : > "$GHD/calls"
  SCHEDULES_NOW=1762434000 run "$SUBJECT"
  assert_success
  run grep -m1 -oE 'o/(game|empty)' "$GHD/calls"
  assert_output o/game
  run jq -c '.repos | map(.repo)' "$STATE"
  assert_output '["o/game","o/empty"]'
}

@test "no repo list: a feed that never answered, or no project map, is exit 1 and no state file" {
  touch "$KD/down"
  run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'no repo list'
  [ ! -e "$STATE" ]
  rm "$KD/down" "$PROJECT_MAP"
  run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'no repo list'
  [ ! -e "$STATE" ]
}

@test "repos: the feed's GitHub and Forgejo repos with each tracker's base, host and clone, then prs-only trackers" {
  fj_list o/fj; echo '["o/game","o/empty"]' > "$KD/repos"
  jq '.trackers.work = {github: "o/work", branch: "trunk", prsOnly: true}' "$PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP"
  run "$SUBJECT" repos
  assert_failure 1  # no feed has answered yet
  assert_output --partial 'exporter feed has never answered'
  "$SUBJECT" >/dev/null || true
  run "$SUBJECT" repos
  assert_success
  assert_equal "$(jq -c 'map([.forge, .repo, .base, .host, .clone])' <<<"$output")" \
    '[["github","o/game","main",null,"/home/u/x"],["github","o/empty","main",null,null],["forgejo","o/fj","develop","fj.test",null],["prs-only","o/work","trunk",null,null]]'
  # NEGATIVE CONTROL: a tracker with no branch, or no ciCost, takes main and no clone
  jq 'del(.trackers.fj.branch) | del(.trackers.game.ciCost)' "$PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP"
  run "$SUBJECT" repos
  assert_equal "$(jq -c 'map([.repo, .base, .clone])' <<<"$output")" '[["o/game","main",null],["o/empty","main",null],["o/fj","main",null],["o/work","trunk",null]]'
  echo '{' > "$PROJECT_MAP"
  run "$SUBJECT" repos
  assert_failure 1
}

@test "pending waits on the night set only: a finished night releases while drop-closed-gates.yml fires all day" {
  export TZ=America/Los_Angeles
  pstate 2026-11-06T21:55:00Z
  lrun 1 test.yml "Tests (all)" main 2026-11-06T06:00:00Z completed 2026-11-06T07:10:00Z
  lrun 90 drop-closed-gates.yml "Drop closed gates" main 2026-11-06T21:50:00Z in_progress
  # A PR's run of the same file, and a full run on another branch, are not the night.
  lrun 2 test.yml "Tests (affected)" train/x 2026-11-06T08:00:00Z in_progress
  lrun 3 test.yml "Tests (all)" fix/x 2026-11-06T07:00:00Z in_progress
  SCHEDULES_NOW="$(pnow '2026-11-06 14:00')" run "$SUBJECT" pending game
  assert_success
  assert_output ''
  # NEGATIVE CONTROL: the night member still running holds.
  lrun 1 test.yml "Tests (all)" main 2026-11-06T06:00:00Z in_progress
  pstate 2026-11-06T17:55:00Z
  SCHEDULES_NOW="$(pnow '2026-11-06 09:59')" run "$SUBJECT" pending o/game
  assert_failure 1
  assert_output 'test.yml running'
  # A run unfinished NIGHT_TIMEOUT (12 h) after its start is the watch's red, not a hold.
  SCHEDULES_NOW="$(pnow '2026-11-06 10:00')" run "$SUBJECT" pending game
  assert_success
}

@test "pending --day judges the full runs created that date, waiting until the day is over for one not started" {
  export TZ=America/Los_Angeles
  # The 11-05 night (22:00 local, 06:00 UTC on 11-06) is not the 11-06 one.
  lrun 1 test.yml "Tests (all)" main 2026-11-06T06:00:00Z completed 2026-11-06T07:10:00Z
  pstate 2026-11-07T03:55:00Z
  SCHEDULES_NOW="$(pnow '2026-11-06 20:00')" run "$SUBJECT" pending game --day 2026-11-06
  assert_failure 1
  assert_output 'test.yml not started'
  # The 22:00 pass is judged on its own night after midnight too.
  lrun 4 test.yml "Tests (all)" main 2026-11-07T06:00:00Z in_progress
  pstate 2026-11-07T08:55:00Z
  SCHEDULES_NOW="$(pnow '2026-11-07 01:00')" run "$SUBJECT" pending game --day 2026-11-06
  assert_failure 1
  assert_output 'test.yml running'
  lrun 4 test.yml "Tests (all)" main 2026-11-07T06:00:00Z completed 2026-11-07T07:30:00Z
  SCHEDULES_NOW="$(pnow '2026-11-07 01:00')" run "$SUBJECT" pending game --day 2026-11-06
  assert_success
  assert_output ''
  # A night with no run (night.sh skipped it: already passed) releases once its day is over.
  SCHEDULES_NOW="$(pnow '2026-11-07 01:00')" run "$SUBJECT" pending game --day 2026-11-04
  assert_success
  run "$SUBJECT" pending game --day 11-06
  assert_failure 2
  run "$SUBJECT" pending game --when 2026-11-06
  assert_failure 2
}

@test "pending finds a night title with a quote or non-ASCII, escaped or raw in the ledger" {
  export TZ=America/Los_Angeles
  pstate 2026-11-06T16:55:00Z '{"night": {"test.yml": "Tests \"all\" \u00e9"}, "wide": {}, "held": {}}'
  # jq writes the title raw (UTF-8), where the ledger writer escapes it: both must be found.
  lrun 1 test.yml "Tests \"all\" "$'\u00e9' main 2026-11-06T06:00:00Z in_progress
  SCHEDULES_NOW="$(pnow '2026-11-06 09:00')" run "$SUBJECT" pending game
  assert_failure 1
  assert_output 'test.yml running'
  : > "$LEDGER"
  printf '%s\n' '{"forge":"github","repo":"o/game","id":1,"attempt":1,"workflow":"Tests \"all\" \u00e9","path":".github/workflows/test.yml","title":"x","branch":"main","event":"schedule","status":"in_progress","created_at":"2026-11-06T06:00:00Z","ended_at":null}' >> "$LEDGER"
  SCHEDULES_NOW="$(pnow '2026-11-06 09:00')" run "$SUBJECT" pending game
  assert_failure 1
  assert_output 'test.yml running'
  # NEGATIVE CONTROL: the same title on another repo's row is not this night.
  sed -i 's#"repo":"o/game"#"repo":"o/other"#' "$LEDGER"
  SCHEDULES_NOW="$(pnow '2026-11-06 09:00')" run "$SUBJECT" pending game
  assert_failure 1
  assert_output --partial 'has no full run'
}

@test "pending: a wide member waits for the core step, then its own run, and a skipped one releases after WIDE_START" {
  export TZ=America/Los_Angeles
  set_='{"night": {"test.yml": "Tests (all)"}, "wide": {"multi.yml": "Multi (all)"}, "held": {}}'
  lrun 5 multi.yml "Multi (all)" main 2026-11-06T07:30:00Z completed 2026-11-06T08:00:00Z
  lrun 6 test.yml "Tests (all)" main 2026-11-07T06:00:00Z in_progress
  pstate 2026-11-07T07:00:00Z "$set_"
  SCHEDULES_NOW="$(pnow '2026-11-06 23:05')" run "$SUBJECT" pending game
  assert_output 'test.yml running'
  # Core done at 23:10; last night's Multi run is not this pass's.
  lrun 6 test.yml "Tests (all)" main 2026-11-07T06:00:00Z completed 2026-11-07T07:10:00Z
  pstate 2026-11-07T07:15:00Z "$set_"
  SCHEDULES_NOW="$(pnow '2026-11-06 23:20')" run "$SUBJECT" pending game
  assert_failure 1
  assert_output 'multi.yml not started'
  pstate 2026-11-07T07:35:00Z "$set_"
  SCHEDULES_NOW="$(pnow '2026-11-06 23:40')" run "$SUBJECT" pending game
  assert_success
  lrun 7 multi.yml "Multi (all)" main 2026-11-07T07:12:00Z in_progress
  SCHEDULES_NOW="$(pnow '2026-11-06 23:40')" run "$SUBJECT" pending game
  assert_failure 1
  assert_output 'multi.yml running'
}

@test "pending fails closed: no file, a repo not in it, a stale sync, no night set, no full run, no ledger" {
  export TZ=America/Los_Angeles
  SCHEDULES_NOW="$(pnow '2026-11-06 12:00')" run "$SUBJECT" pending game
  assert_failure 1; assert_output 'no schedules state'
  pstate 2026-11-06T19:40:00Z
  SCHEDULES_NOW="$(pnow '2026-11-06 12:00')" run "$SUBJECT" pending game
  assert_failure 1; assert_output --partial 'no run ledger at'
  lrun 1 test.yml "Tests (all)" main 2026-11-06T06:00:00Z completed 2026-11-06T07:10:00Z
  SCHEDULES_NOW="$(pnow '2026-11-06 12:00')" run "$SUBJECT" pending other
  assert_failure 1; assert_output 'other not in the schedules state'
  SCHEDULES_NOW="$(pnow '2026-11-06 12:00')" run "$SUBJECT" pending game
  assert_success
  SCHEDULES_NOW="$(pnow '2026-11-06 12:11')" run "$SUBJECT" pending game
  assert_failure 1; assert_output 'schedules state for game stale since 2026-11-06T19:40:00Z'
  # No night set never falls back to the crons, and never releases.
  jq '.repos[0] |= (del(.night) | .night_absent = "2026-11-06T00:00:00Z")' "$STATE" > "$STATE.x" && mv "$STATE.x" "$STATE"
  SCHEDULES_NOW="$(pnow '2026-11-06 12:00')" run "$SUBJECT" pending game
  assert_failure 1; assert_output 'no night set for game (no config/ci/nightly.json)'
  pstate 2026-11-06T19:40:00Z '{"night": {}, "wide": {}, "held": {}, "sha": "s", "error": "config/ci/nightly.json: not a JSON object"}'
  SCHEDULES_NOW="$(pnow '2026-11-06 12:00')" run "$SUBJECT" pending game
  assert_failure 1; assert_output 'no night set for game: config/ci/nightly.json unreadable (not a JSON object)'
  pstate 2026-11-06T19:40:00Z '{"night": {}, "wide": {}, "held": {"soak.yml": "Soak (all)"}}'
  SCHEDULES_NOW="$(pnow '2026-11-06 12:00')" run "$SUBJECT" pending game
  assert_failure 1; assert_output 'no night set for game (config/ci/nightly.json names no night workflow)'
  pstate 2026-11-06T19:40:00Z '{"night": {"hd.yml": "HD tests (main)"}, "wide": {}, "held": {}}'
  SCHEDULES_NOW="$(pnow '2026-11-06 12:00')" run "$SUBJECT" pending game
  assert_failure 1; assert_output 'hd.yml has no full run (HD tests (main)) in the ledger'
  run "$SUBJECT" pending
  assert_failure 2
}

# ---- the run ledger ----
@test "ledger: one row per run of every event, with branch and queue wait; a run's PRs are the PR store's to join" {
  game_files
  runs "$(gh_run 31 .github/workflows/checks.yml 2025-11-06T11:30:00Z in_progress null 1 pull_request 7)" \
       "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.forge, .repo, .id, .attempt, .event, .status, .conclusion, .ended_at])' "$LEDGER"
  assert_output '[["github","o/game",31,1,"pull_request","in_progress",null,null],["github","o/game",30,1,"schedule","completed","failure","2025-11-06T10:01:00Z"]]'
  run jq -sc '.[1] | keys_unsorted' "$LEDGER"
  assert_output '["forge","repo","id","attempt","workflow","path","title","branch","event","sha","status","conclusion","created_at","started_at","ended_at","queue_wait_s","url","class","cost_min","cost_usd","setup_only","pending_only"]'
  run jq -sc '.[1] | [.workflow, .path, .title, .branch, .sha, .created_at, .started_at, .queue_wait_s, .url]' "$LEDGER"
  assert_output '["T",".github/workflows/test.yml","t30","main","abc","2025-11-06T10:01:00Z","2025-11-06T10:01:00Z",0,"https://gh/r/30"]'
  run jq -c '.repos | map_values(.error)' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '{"github:o/game":null,"github:o/empty":null}'
}

@test "ledger: a re-run adds a row only for what changed, and a rerun attempt is its own key" {
  game_files
  runs "$(gh_run 31 .github/workflows/checks.yml 2025-11-06T11:30:00Z in_progress null 1 push)" \
       "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  run "$SUBJECT"
  assert_success
  runs "$(gh_run 31 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed success 1 push)" \
       "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  runs "$(gh_run 31 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed success 1 push)" \
       "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed success 2)" | page1
  echo '{"jobs":[]}' | serve 'repos/o/game/actions/runs/30/attempts/2/jobs?per_page=30'
  SCHEDULES_NOW=1762431600 run "$SUBJECT"
  assert_success
  run jq -sc 'map([.id, .attempt, .status])' "$LEDGER"
  assert_output '[[31,1,"in_progress"],[30,1,"completed"],[31,1,"completed"],[30,2,"completed"]]'
  # what a reader sees: the last row per key
  run jq -sc 'group_by([.forge, .repo, .id, .attempt]) | map(last | [.id, .attempt, .conclusion])' "$LEDGER"
  assert_output '[[30,1,"failure"],[30,2,"success"],[31,1,"success"]]'
}

@test "ledger: state.json is byte-for-byte what the schedule-only fetch wrote (golden from main, plus night_absent)" {
  game_files
  # The golden was written by the event=schedule version of this script from these runs alone;
  # the all-events page adds a push run on the same workflow and a run of another workflow.
  runs "$(gh_run 31 .github/workflows/test.yml 2025-11-06T11:30:00Z in_progress null)" \
       "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" \
       "$(gh_run 20 .github/workflows/test.yml 2025-11-05T10:01:00Z completed success)" \
       | serve 'repos/o/game/actions/runs?event=schedule&per_page=100&page=1'
  runs "$(gh_run 32 .github/workflows/test.yml 2025-11-06T11:40:00Z completed failure 1 push)" \
       "$(gh_run 31 .github/workflows/test.yml 2025-11-06T11:30:00Z in_progress null)" \
       "$(gh_run 29 .github/workflows/other.yml 2025-11-06T10:30:00Z completed failure)" \
       "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" \
       "$(gh_run 20 .github/workflows/test.yml 2025-11-05T10:01:00Z completed success)" | page1
  run "$SUBJECT"
  assert_success
  run diff "$TESTS_DIR/fixtures/schedules-sync/state.golden.json" "$STATE"
  assert_success
}

@test "negative control: a repo gh refuses (403) is errored in sync.json while the others land" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  runs "$(gh_run 50 .github/workflows/ci.yml 2025-11-06T11:00:00Z completed success 1 push)" | fed o/empty
  echo 'gh: Resource not accessible by integration (HTTP 403)' > "$GHD/fail-o_game"
  run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'o/game: gh api'
  run jq -c '.repos | map_values(.error != null)' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '{"github:o/game":true,"github:o/empty":false}'
  run jq -r '.repos["github:o/game"].error' "$XDG_STATE_HOME/ci/sync.json"
  assert_output --partial 'HTTP 403'
  run jq -sc 'map([.repo, .id]) | sort' "$LEDGER"   # the feed's runs are written before any repo's: order is not the loop's
  assert_output '[["o/empty",50],["o/game",30]]'  # o/game's runs are the feed's, kept though gh refused it
}

@test "a rate limit is stored as one short line that reads the same for every repo" {
  game_files
  msg='gh: API rate limit exceeded for user ID 1. If you reach out to GitHub Support for help, please include the request ID AB:CD and timestamp 2026-11-10 19:27:27 UTC.'
  echo "$msg" > "$GHD/fail-o_game"; echo "$msg" > "$GHD/fail-o_empty"
  run "$SUBJECT"
  assert_failure 1
  run jq -c '.repos | map_values(.error)' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '{"github:o/game":"GitHub API rate limit hit","github:o/empty":"GitHub API rate limit hit"}'
}

@test "a logged-out gh is stored as the fix to run, and a JSON error body as its message" {
  game_files
  printf 'gh: Bad credentials (HTTP 401)\n' > "$GHD/fail-o_game"
  run "$SUBJECT"
  assert_failure 1
  run jq -c '.repos | map_values(.error)' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '{"github:o/game":"gh is not logged in: run gh auth login","github:o/empty":null}'
  printf '{\n  "message": "Server Error"\n}\n' > "$GHD/fail-o_game"
  run "$SUBJECT"
  run jq -r '.repos["github:o/game"].error' "$XDG_STATE_HOME/ci/sync.json"
  assert_output 'Server Error'
}

@test "ledger: a run that aged past 30 days is pruned by a rewrite" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  mkdir -p "$(dirname "$LEDGER")"
  printf '%s\n' '{"forge":"github","repo":"o/game","id":1,"attempt":1,"status":"completed","created_at":"2025-10-01T00:00:00Z"}' > "$LEDGER"
  printf '{"forge":"github","repo":"o/game","id":2' >> "$LEDGER"   # a torn last line
  run "$SUBJECT"
  assert_success
  run jq -sc 'map(.id)' "$LEDGER"
  assert_output '[30]'
}

@test "ledger: a torn last line (a writer cut mid-row) does not swallow the next appended row" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  mkdir -p "$(dirname "$LEDGER")"
  printf '%s\n' '{"forge":"github","repo":"o/x","id":1,"attempt":1,"status":"completed","created_at":"2025-11-06T09:00:00Z"}' > "$LEDGER"
  printf '{"forge":"github","repo":"o/x","id":2' >> "$LEDGER"
  run "$SUBJECT"
  assert_success
  run jq -Rc 'fromjson? | [.repo, .id]' "$LEDGER"
  assert_output $'["o/x",1]\n["o/game",30]'
}

@test "forgejo: jobs group into one row per run, failed when one job failed; the token goes in on stdin" {
  fj_list o/fj
  fj_page "$(fj_task 9 5 running 2025-11-06T11:50:00Z)" "$(fj_task 8 5 success 2025-11-06T11:49:00Z)" \
          "$(fj_task 7 4 failure 2025-11-06T11:00:00Z)" "$(fj_task 6 4 success 2025-11-06T10:59:00Z)" | fj_serve 1
  fj_run 4 2025-11-06T11:00:00Z
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.forge, .repo, .id, .attempt, .status, .conclusion, .created_at, .ended_at, .workflow, .url])' "$LEDGER"
  assert_output '[["forgejo","o/fj",5,1,"in_progress",null,"2025-11-06T11:49:00Z",null,"ci.yml","https://git.x/o/fj/actions/runs/5"],["forgejo","o/fj",4,1,"completed","failure","2025-11-06T10:59:00Z","2025-11-06T11:00:00Z","ci.yml","https://git.x/o/fj/actions/runs/4"]]'
  run grep -c 'stdin: header = "Authorization: token fjtok"' "$FJD/calls"
  assert_output 3  # the jobs page, run 4's stop and the PR page
  run grep -c 'argv: [^|]*fjtok' "$FJD/calls"
  assert_output 0
  run grep -c 'argv: .* https://fj.test/api/v1/repos/o/fj/actions/tasks?limit=50&page=1 |' "$FJD/calls"
  assert_output 1
  run jq '.repos' "$STATE"
  assert_output '[]'
}

@test "forgejo: no token still reads a public repo; a private one is errored, naming the missing token" {
  fj_list o/fj o/private
  touch "$FJD/locked"
  fj_page "$(fj_task 7 4 success 2025-11-06T11:00:00Z)" | fj_serve 1
  fj_run 4 2025-11-06T11:00:00Z
  run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'no token'
  run grep -c 'Authorization' "$FJD/calls"
  assert_output 0
  run jq -sc 'map([.repo, .id])' "$LEDGER"
  assert_output '[["o/fj",4]]'
}

@test "forgejo: a fleet worker's token file answers when rbw does not (a worker has none)" {
  fj_list o/fj
  touch "$FJD/locked"
  mkdir -p "$HOME/.config/forgejo"; echo worker-tok > "$HOME/.config/forgejo/token"
  fj_page "$(fj_task 7 4 success 2025-11-06T11:00:00Z)" | fj_serve 1
  fj_run 4 2025-11-06T11:00:00Z
  run "$SUBJECT"
  assert_success
  run grep -c 'stdin: header = "Authorization: token worker-tok"' "$FJD/calls"
  refute_output 0
}

@test "forgejo: a read the bouncer refuses (a plain Forbidden) is sent again; out of tries it names the proxy; Forgejo's own 403 is not sent again" {
  fj_list o/fj
  fj_page "$(fj_task 7 4 success 2025-11-06T11:00:00Z)" | fj_serve 1
  fj_run 4 2025-11-06T11:00:00Z
  tasks="$FJD/$(echo 'repos/o/fj/actions/tasks?limit=50&page=1' | tr '/?&=' '____')"
  echo 2 > "$tasks.forbid"
  SCHEDULES_FJ_GATE_WAIT=0 run "$SUBJECT"
  assert_success
  run grep -c 'actions/tasks?limit=50&page=1 |' "$FJD/calls"
  assert_output 3
  run jq -sc 'map([.repo, .id])' "$LEDGER"
  assert_output '[["o/fj",4]]'
  : > "$FJD/calls"; echo 9 > "$tasks.forbid"
  echo 9 > "$FJD/$(echo 'repos/o/fj/pulls?state=all&sort=recentupdate&limit=50&page=1' | tr '/?&=' '____').forbid"
  SCHEDULES_NOW=1762432800 SCHEDULES_FJ_GATE_WAIT=0 run "$SUBJECT"  # past 30 minutes, so the refusal fails the pass
  assert_failure 1
  assert_output --partial 'the proxy in front of Forgejo refused it 4 time(s)'
  assert_output --partial 'the CrowdSec bouncer: a banned IP, or a stale decision sync'
  run grep -c 'actions/tasks?limit=50&page=1 |' "$FJD/calls"
  assert_output 4
  run grep -c 'pulls?state=all&sort=recentupdate&limit=50&page=1 |' "$FJD/calls"
  assert_output 1  # the bouncer is known down for the rest of the pass: one try, not four
  rm "$FJD"/*pulls*.forbid
  : > "$FJD/calls"; rm "$tasks.forbid"; touch "$tasks.403"
  SCHEDULES_NOW=1762432800 SCHEDULES_FJ_GATE_WAIT=0 run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'error: 403'
  refute_output --partial 'proxy'
  run grep -c 'actions/tasks?limit=50&page=1 |' "$FJD/calls"
  assert_output 1
}

@test "forgejo: paging stops at the last sync, leaving out the run the page edge may cut" {
  fj_list o/fj
  mkdir -p "$XDG_STATE_HOME/ci"; : > "$LEDGER"
  echo '{"repos":{"forgejo:o/fj":{"synced_at":"2025-11-06T11:50:00Z"}}}' > "$XDG_STATE_HOME/ci/sync.json"
  page=(); for i in $(seq 50 -1 1); do page+=("$(fj_task $((100 + i)) $((i / 2)) success "$(date -ud "@$((1762430400 - (50 - i) * 120))" +%FT%TZ)")"); done
  fj_page "${page[@]}" | fj_serve 1
  for n in $(seq 0 25); do fj_run "$n" 2025-11-06T11:00:00Z; done
  run "$SUBJECT"
  assert_success
  run grep -c 'page=2' "$FJD/calls"
  assert_output 0
  # page 1 reaches 10:22, past the 10:50 stop; run 0 (its last job) may have more on page 2
  run jq -sc 'map(.id) | [length, max, min]' "$LEDGER"
  assert_output '[25,25,1]'
}

@test "forgejo: a finished run ends when the run stopped, not when a log transfer rewrote a job; read once" {
  fj_list o/fj
  # job 7's updated_at is the next midnight, when transfer_lingering_logs moved its log
  fj_page "$(fj_task 7 4 success 2025-11-06T10:01:00Z ci.yml 2025-11-08T00:00:00Z)" \
          "$(fj_task 6 4 success 2025-11-06T10:00:00Z)" | fj_serve 1
  fj_run 4 2025-11-06T10:05:00Z
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.id, .status, .ended_at])' "$LEDGER"
  assert_output '[[4,"completed","2025-11-06T10:05:00Z"]]'
  # the next pass keeps the recorded end and asks the run no more
  rm "$FJD/$(echo 'repos/o/fj/actions/runs?run_number=4' | tr '/?&=' '____')"
  run "$SUBJECT"
  assert_success
  run grep -c 'run_number=4' "$FJD/calls"
  assert_output 1
  run jq -sc 'map(.ended_at) | unique' "$LEDGER"
  assert_output '["2025-11-06T10:05:00Z"]'
}

@test "forgejo: a run whose job no runner took stays open, then is abandoned, not a day-long success" {
  fj_list o/fj
  # run 4's build job ran; its deploy job never got a runner, so actions/tasks never lists it
  fj_page "$(fj_task 6 4 success 2025-11-06T10:00:00Z)" | fj_serve 1
  fj_run 4 0001-01-01T00:00:00Z waiting
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.id, .status, .conclusion, .ended_at])' "$LEDGER"
  assert_output '[[4,"queued",null,null]]'
  # a day on, Forgejo's abandoned-job cron cancels the waiting job and the run stops
  fj_run 4 2025-11-07T11:00:00Z cancelled
  run "$SUBJECT"
  assert_success
  run jq -sc 'last | [.status, .conclusion, .ended_at]' "$LEDGER"
  assert_output '["completed","abandoned","2025-11-07T11:00:00Z"]'
  # the next pass keeps the ledger's verdict; a run cancelled while its job ran is a plain cancel,
  # and one finished by its own status but with no stop is completed with no end
  fj_page "$(fj_task 8 6 success 2025-11-06T13:00:00Z)" "$(fj_task 7 5 cancelled 2025-11-06T12:00:00Z)" \
          "$(fj_task 6 4 success 2025-11-06T10:00:00Z)" | fj_serve 1
  fj_run 5 2025-11-06T12:05:00Z cancelled
  fj_run 6 0001-01-01T00:00:00Z success
  run "$SUBJECT"
  assert_success
  run jq -sc 'group_by(.id) | map(last | [.id, .status, .conclusion, .ended_at])' "$LEDGER"
  assert_output '[[4,"completed","abandoned","2025-11-07T11:00:00Z"],[5,"completed","cancelled","2025-11-06T12:05:00Z"],[6,"completed","success",null]]'
}

@test "forgejo jobs: a public repo's run is archived with its jobs, steps and what each took, once" {
  fj_one_run; fj_public o/fj
  fj_web o/fj 4 0 "$(fj_state "$FJ_JOBS" "$FJ_STEPS")"
  fj_web o/fj 4 1 "$(fj_state "$FJ_JOBS" '[{"summary":"Skipped","duration":"0s","status":"skipped"}]')"
  run "$SUBJECT"
  assert_success
  run jq -c '[.forge, .repo, .run_id, .attempt, .source, .complete, (.jobs | map(.name))]' "$JOBS"
  assert_output '["forgejo","o/fj",4,1,"forgejo",true,["build","deploy"]]'
  run jq -c '.jobs[0] | [.id, .conclusion, .started_at, .completed_at, .url, (.steps | map([.number, .name, .conclusion, .started_at, .completed_at]))]' "$JOBS"
  assert_output '[1,"failure","2025-11-06T10:00:00Z","2025-11-06T10:00:12Z","https://fj.test/o/fj/actions/runs/4/jobs/0",[[1,"Set up job","success","2025-11-06T10:00:00Z","2025-11-06T10:00:01Z"],[2,"Test","failure","2025-11-06T10:00:01Z","2025-11-06T10:01:06Z"]]]'
  run grep -c 'attempt/1' "$FJD/calls"
  assert_output 2  # one call a job
  run "$SUBJECT"
  assert_success
  run grep -c 'attempt/1' "$FJD/calls"
  assert_output 2  # a complete record is never read again
  run grep -c 'Authorization' <(grep 'attempt/1' "$FJD/calls")
  assert_output 0  # no token reaches a run page
  run "$SUBJECT" jobs o/fj
  assert_success
  assert_output --partial '"run_id":4'
}

@test "forgejo jobs: a private repo's run page 404s to every caller, so its jobs come from the tasks list, with no steps and no page" {
  fj_one_run
  run "$SUBJECT"
  assert_success
  run jq -c '[.source, .complete, (.jobs | map([.id, .name, .conclusion, .url, .steps]))]' "$JOBS"
  assert_output '["forgejo-tasks",true,[[7,"job7","failure",null,[]],[6,"job6","skipped",null,[]]]]'
  run grep -c 'attempt/1' "$FJD/calls"
  assert_output 0
}

@test "forgejo jobs: a run the page no longer has falls back to the tasks list; a run with neither stays unarchived" {
  fj_one_run; fj_public o/fj
  mkdir -p "$(dirname "$LEDGER")"  # run 3 is on the ledger but no longer on the tasks list
  echo '{"forge":"forgejo","repo":"o/fj","id":3,"attempt":1,"workflow":"ci.yml","status":"completed","conclusion":"success","created_at":"2025-11-05T10:00:00Z"}' > "$LEDGER"
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.run_id, .source])' "$JOBS"
  assert_output '[[4,"forgejo-tasks"]]'
}

@test "forgejo jobs: a repo page that answers 403 is not a private repo, so nothing is archived stepless; a page without state.run is an error, not a crash" {
  fj_one_run; fj_public o/fj
  echo 403 > "$FJD/$(echo 'fj.test/o/fj' | tr '/?&=' '____').code"
  run "$SUBJECT"
  assert_success
  [ ! -s "$JOBS" ]
  run jq -r '.repos["forgejo:o/fj"].jobs_error' "$XDG_STATE_HOME/ci/sync.json"
  assert_output --partial '403'
  rm "$FJD"/*.code
  fj_web o/fj 4 0 '{"state":{"other":1}}'
  run "$SUBJECT"
  assert_success
  [ ! -s "$JOBS" ]
  run jq -r '.repos["forgejo:o/fj"].jobs_error' "$XDG_STATE_HOME/ci/sync.json"
  assert_output --partial 'not the run page'
}

@test "forgejo jobs: the pass's call budget is shared by the repos, newest run first; a 503 ends the reads and is recorded, not the repo's runs" {
  fj_list o/fj
  fj_page "$(fj_task 9 5 success 2025-11-06T11:00:00Z)" "$(fj_task 7 4 success 2025-11-06T10:00:00Z)" | fj_serve 1
  fj_run 4 2025-11-06T10:02:00Z; fj_run 5 2025-11-06T11:02:00Z
  fj_public o/fj
  fj_web o/fj 5 0 "$(fj_state '[{"id":1,"name":"a","status":"success","duration":"1s"}]' '[]')"
  fj_web o/fj 4 0 "$(fj_state '[{"id":1,"name":"a","status":"success","duration":"1s"}]' '[]')"
  SCHEDULES_FJ_JOB_CALLS=1 run "$SUBJECT"
  assert_success
  run jq -sc 'map(.run_id)' "$JOBS"
  assert_output '[5]'
  run jq -sc 'map(.id) | sort' "$LEDGER"
  assert_output '[4,5]'
  echo 503 > "$FJD/$(echo 'fj.test/o/fj/actions/runs/4/jobs/0/attempt/1' | tr '/?&=' '____').code"
  run "$SUBJECT"
  assert_success
  run jq -sc 'map(.run_id)' "$JOBS"
  assert_output '[5]'
  run jq -r '.repos["forgejo:o/fj"].jobs_error' "$XDG_STATE_HOME/ci/sync.json"
  assert_output --partial '503'
  rm "$FJD"/*.code
  run "$SUBJECT"
  assert_success
  run jq -sc 'map(.run_id) | sort' "$JOBS"
  assert_output '[4,5]'
  run jq -r '.repos["forgejo:o/fj"].jobs_error' "$XDG_STATE_HOME/ci/sync.json"
  assert_output null
}

@test "job-log: a failed job gives its failed steps' lines, a green one every step's; a private repo, a gone run and an expired log say so, not fail" {
  fj_public o/fj
  fj_web o/fj 4 0 "$(fj_state "$FJ_JOBS" "$FJ_STEPS")"
  echo "$(fj_state "$FJ_JOBS" "$FJ_STEPS")" | jq -c '.logs.stepsLog = [{"step":1,"cursor":9,"lines":[{"index":1,"message":"FAIL: x","timestamp":1},{"index":2,"message":"exit 1","timestamp":2}]}]' \
    > "$FJD/$(echo 'fj.test/o/fj/actions/runs/4/jobs/0/attempt/1' | tr '/?&=' '____').logs"
  run "$SUBJECT" job-log o/fj --run 4 --job 0
  assert_success
  assert_output $'== Test (failure, 1m5s) ==\nFAIL: x\nexit 1'
  # no failed step: every step is asked
  fj_web o/fj 5 0 "$(fj_state '[{"id":1,"name":"a","status":"success","duration":"1s"}]' '[{"summary":"Only","duration":"1s","status":"success"}]')"
  run "$SUBJECT" job-log o/fj --run 5 --job 0
  assert_success
  assert_output --partial 'holds no log'  # the stub's page carries no lines: retention passed
  run grep -c '"step": 0' "$FJD/calls"
  assert_output 1
  run "$SUBJECT" job-log o/fj --run 6 --job 0
  assert_success
  assert_output --partial 'no longer holds run 6'
  run "$SUBJECT" job-log o/private --run 4 --job 0
  assert_success
  assert_output --partial 'is private'
  echo 503 > "$FJD/$(echo 'fj.test/o/fj/actions/runs/4/jobs/0/attempt/1' | tr '/?&=' '____').code"
  run "$SUBJECT" job-log o/fj --run 4 --job 0
  assert_failure 1
  assert_output --partial '503'
  run "$SUBJECT" job-log o/fj --run 4
  assert_failure 2
  run "$SUBJECT" job-log '../x' --run 4 --job 0
  assert_failure 2
}

@test "runs: the newest attempt of each run, in created order, filtered by branch, since and until" {
  mkdir -p "$(dirname "$LEDGER")"
  echo '{"repos":{"github:o/game":{"synced_at":"2025-11-06T11:55:00Z"}}}' > "$XDG_STATE_HOME/ci/sync.json"
  lrow 2 1 main 2025-11-06T10:00:00Z failure
  lrow 1 1 feat/x 2025-11-06T09:00:00Z success
  lrow 2 2 main 2025-11-06T10:00:00Z success
  lrow 3 1 main 2025-11-06T11:00:00Z failure
  run "$SUBJECT" runs o/game
  assert_success
  run jq -c 'map([.id, .attempt, .conclusion])' <<<"$output"
  assert_output '[[1,1,"success"],[2,2,"success"],[3,1,"failure"]]'
  run "$SUBJECT" runs O/Game --branch main --since 2025-11-06T10:00:00Z --until 2025-11-06T10:30:00Z
  assert_success
  run jq -c 'map(.id)' <<<"$output"
  assert_output '[2]'
  # a future --until reads what the ledger has; it cannot be later than the sync
  run "$SUBJECT" runs o/game --until 2025-11-07T00:00:00Z
  assert_success
}

@test "work: each finished run's queue-free critical chain and its pool jobs' queue, null until the archive holds the attempt" {
  mkdir -p "$(dirname "$LEDGER")"
  echo '{"repos":{"github:o/game":{"synced_at":"2025-11-06T11:55:00Z"}}}' > "$XDG_STATE_HOME/ci/sync.json"
  lrow 1 1 main 2025-11-06T10:00:00Z success
  lrow 2 1 main 2025-11-06T10:10:00Z failure
  lrow 2 2 main 2025-11-06T10:10:00Z success
  lrow 4 1 main 2025-11-06T10:30:00Z success
  printf '{"forge":"github","repo":"o/game","id":3,"attempt":1,"status":"in_progress","created_at":"2025-11-06T10:20:00Z"}\n' >> "$LEDGER"
  # Run 1 took 180 s: a (30 s) releases b, c and e at 10:00:40; b waits 60 s on the pool, then works
  # 60 s; e never started; d (10 s) follows b. Queue out, the chain is a, b, d: 100 s. s was skipped
  # and k ran in an earlier attempt (it ended before this one created it): neither queued or worked.
  j() { printf '{"name":"%s","labels":["%s"],"created_at":"2025-11-06T10:%s","started_at":%s,"completed_at":"2025-11-06T10:%s"}' "$@"; }
  printf '{"forge":"github","repo":"O/Game","run_id":1,"attempt":1,"complete":true,"jobs":[%s,%s,%s,%s,%s,%s,%s]}\n' \
    "$(j a ubuntu-24.04 00:00Z '"2025-11-06T10:00:10Z"' 00:40Z)" \
    "$(j s self-hosted 00:40Z '"2025-11-06T10:00:40Z"' 00:40Z | sed 's/^{/{"conclusion":"skipped",/')" \
    "$(j k self-hosted 02:40Z '"2025-11-06T09:00:00Z"' 00:10Z | sed 's/T10:00:10Z/T09:30:00Z/')" \
    "$(j b self-hosted 00:40Z '"2025-11-06T10:01:40Z"' 02:40Z)" \
    "$(j c self-hosted 00:40Z '"2025-11-06T10:00:45Z"' 01:05Z)" \
    "$(j e self-hosted 00:40Z null 00:50Z)" \
    "$(j d ubuntu-24.04 02:40Z '"2025-11-06T10:02:50Z"' 03:00Z)" > "$JOBS"
  # Run 2's newest attempt is read, not its first; run 4's record is not complete yet.
  printf '{"forge":"github","repo":"o/game","run_id":2,"attempt":1,"complete":true,"jobs":[%s]}\n' \
    "$(j a self-hosted 10:00Z '"2025-11-06T10:10:10Z"' 15:00Z)" >> "$JOBS"
  printf '{"forge":"github","repo":"o/game","run_id":2,"attempt":2,"complete":true,"jobs":[%s]}\n' \
    "$(j a ubuntu-24.04 20:00Z '"2025-11-06T10:20:05Z"' 20:35Z)" >> "$JOBS"
  printf '{"forge":"github","repo":"o/game","run_id":4,"attempt":1,"complete":false,"jobs":[%s]}\n' \
    "$(j a ubuntu-24.04 30:00Z '"2025-11-06T10:30:10Z"' 30:40Z)" >> "$JOBS"
  # A later copy of run 2's attempt 2 that only a parse sees (its run_id key escaped): the run-id pick
  # skips it, so work parses only the lines naming its runs (ar-8488); parsed, run 2 would work 999 s.
  printf '{"forge":"github","repo":"o/game","run_\\u0069d":2,"attempt":2,"complete":true,"jobs":[%s]}\n' \
    "$(j a ubuntu-24.04 40:00Z '"2025-11-06T10:40:05Z"' 56:44Z)" >> "$JOBS"
  run "$SUBJECT" work o/game
  assert_success
  run jq -c 'map([.id, .attempt, .work_s, .pool_queue_s])' <<<"$output"
  assert_output '[[1,1,100,[60,5]],[2,2,30,[]],[4,1,null,null]]'
  # A window still finds each of its runs' newest attempt.
  run "$SUBJECT" work o/game --since 2025-11-06T10:05:00Z
  run jq -c 'map([.id, .work_s, .pool_queue_s])' <<<"$output"
  assert_output '[[2,30,[]],[4,null,null]]'
  run "$SUBJECT" work o/other
  assert_failure 3
  run "$SUBJECT" work o/game --bogus 1
  assert_failure 2
  assert_output --partial 'work: unknown option'
}

@test "work holds the job archive packed: its peak memory grows by less than half the archive's size, not the 3x a parsed archive takes (ar-12946)" {
  mkdir -p "$(dirname "$LEDGER")"
  echo '{"repos":{"github:o/game":{"synced_at":"2025-11-06T11:55:00Z"}}}' > "$XDG_STATE_HOME/ci/sync.json"
  # 2,000 finished runs, each with a complete record of 6 jobs of 20 steps, about 20 MB: the shape of the live archive.
  seed() {
    python3 -I - "$1" "$LEDGER" "$JOBS" <<'PY'
import json, sys
n, ledger, jobs = int(sys.argv[1]), sys.argv[2], sys.argv[3]
step = lambda i: {"number": i, "name": f"Run step {i}", "conclusion": "success", "started_at": "2025-11-06T09:00:00Z", "completed_at": "2025-11-06T09:01:00Z"}
job = lambda i: {"id": i, "name": f"job {i}", "conclusion": "success", "labels": ["self-hosted"], "created_at": "2025-11-06T09:00:00Z",
                 "started_at": "2025-11-06T09:00:00Z", "completed_at": "2025-11-06T09:20:00Z", "steps": [step(s) for s in range(20)]}
with open(ledger, "w") as lf, open(jobs, "w") as jf:
    for r in range(n):
        print(json.dumps({"forge": "github", "repo": "o/game", "id": 1000 + r, "attempt": 1, "branch": "main", "status": "completed",
                          "conclusion": "success", "created_at": "2025-11-06T09:00:00Z"}, separators=(",", ":")), file=lf)
        print(json.dumps({"forge": "github", "repo": "o/game", "run_id": 1000 + r, "attempt": 1, "complete": True,
                          "jobs": [job(j) for j in range(6)]}, separators=(",", ":")), file=jf)
PY
  }
  peak_kb() {
    python3 -I -c 'import resource, subprocess, sys; subprocess.run(sys.argv[1:], stdout=subprocess.DEVNULL, check=True); print(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)' "$SUBJECT" work o/game
  }
  seed 1
  base=$(peak_kb)
  seed 2000
  size_kb=$(( $(stat -c %s "$JOBS") / 1024 ))
  [ "$size_kb" -gt 15000 ]
  full=$(peak_kb)
  echo "archive ${size_kb} KB, peak ${base} -> ${full} KB" >&3
  [ $(( full - base )) -lt $(( size_kb / 2 )) ]
  # negative control: every run still gets its chain from the packed jobs
  run "$SUBJECT" work o/game
  run jq -c '[length, (map(.work_s) | unique)]' <<<"$output"
  assert_output '[2000,[1200]]'
}

@test "work: a job cancelled while still queued waited until its cancel, and did no work (ar-11260)" {
  mkdir -p "$(dirname "$LEDGER")"
  echo '{"repos":{"github:o/game":{"synced_at":"2025-11-06T11:55:00Z"}}}' > "$XDG_STATE_HOME/ci/sync.json"
  lrow 1 1 main 2025-11-06T10:00:00Z cancelled
  # The shape of dotfiles run 51006065972: a (7 s) releases q and r, no runner takes q for 666 s and the
  # run is cancelled. GitHub stamps q's started_at with its created_at. r had a runner when it was
  # cancelled, so it queued 20 s and worked 60 s. n was created by the cancel, a second after its end.
  j() { printf '{"name":"%s","conclusion":"%s","runner_name":%s,"steps":%s,"labels":["self-hosted"],"created_at":"2025-11-06T10:%s","started_at":"2025-11-06T10:%s","completed_at":"2025-11-06T10:%s"}' "$@"; }
  printf '{"forge":"github","repo":"o/game","run_id":1,"attempt":1,"complete":true,"jobs":[%s,%s,%s,%s]}\n' \
    "$(j a success '"pod-a"' '[{"name":"x"}]' 00:00Z 00:02Z 00:09Z)" \
    "$(j q cancelled '""' '[]' 00:10Z 00:10Z 11:16Z)" \
    "$(j r cancelled '"pod-b"' '[{"name":"x"}]' 00:10Z 00:30Z 01:30Z)" \
    "$(j n cancelled null '[]' 11:17Z 11:17Z 11:16Z)" > "$JOBS"
  run "$SUBJECT" work o/game
  assert_success
  run jq -c 'map([.work_s, .pool_queue_s])' <<<"$output"
  assert_output '[[67,[2,666,20]]]'
}

@test "work: a job waits only on the needs the workflow names, not on one that merely ended first (ar-10772)" {
  mkdir -p "$(dirname "$LEDGER")" "$(dirname "$STATE")"
  echo '{"repos":{"github:o/game":{"synced_at":"2025-11-06T11:55:00Z"}}}' > "$XDG_STATE_HOME/ci/sync.json"
  local id
  for id in 1 2 3; do lrow "$id" 1 main "2025-11-06T10:0$id:00Z" success; done
  sed -i 's/^{/{"path":".github\/workflows\/t.yml",/' "$LEDGER"
  # fast needs bin, and no job needs rust. bin waited 100 s on the pool, so rust (200 s of work) ended
  # before fast was created: the chain is bin then fast, 90 s, and rust alone, 200 s, is the longer.
  # Counting rust as a need read 260 s.
  j() { printf '{"name":"%s","labels":[],"created_at":"2025-11-06T10:%s","started_at":"2025-11-06T10:%s","completed_at":"2025-11-06T10:%s"}' "$@"; }
  local jobs fast='fast tier (unit 1)'
  jobs="$(j 'rust crates' 00:00Z 00:00Z 03:20Z),$(j 'front (x)' 00:00Z 03:00Z 03:30Z),$(j "$fast" 03:30Z 03:30Z 04:30Z)"
  arch() { printf '{"forge":"github","repo":"o/game","run_id":%s,"attempt":1,"complete":true,"jobs":[%s]}\n' "$1" "$2"; }
  # Run 2's fast is a job the graph does not name, and run 3 (an older graph) created fast before bin
  # ended: each takes every job that ended first as a need.
  { arch 1 "$jobs"
    arch 2 "${jobs/"$fast"/slow tier}"
    arch 3 "$(j 'rust crates' 00:00Z 00:00Z 03:20Z),$(j 'front (x)' 00:00Z 03:00Z 04:00Z),$(j "$fast" 03:30Z 03:30Z 04:30Z)"; } > "$JOBS"
  works() { "$SUBJECT" work o/game | jq -c 'map(.work_s)'; }
  # No graph on record: every run reads by the times alone.
  run works
  assert_output '[260,260,260]'
  jq -n '{repos: [{repo: "O/Game", workflows: [{path: ".github/workflows/t.yml", jobs: [
    {id: "rust", name: "rust crates", needs: []},
    {id: "bin", name: "front (x)", needs: []},
    {id: "fast", name: "fast tier (${{ matrix.tier }} ${{ matrix.shard }})", needs: ["bin"]}]}]}]}' > "$STATE"
  run works
  assert_output '[200,260,260]'
  # A run lists a reusable workflow's job under its caller's name, and a plain name's matrix values after it.
  sed -i '1s/front (x)/front (x) \/ build/' "$JOBS"
  run works
  assert_output '[200,260,260]'
  sed -i '1s/front (x) \/ build/front (x) (unit, 1)/' "$JOBS"
  run works
  assert_output '[200,260,260]'
}

@test "work: a need the workflow on record does not explain still counts (ar-10772)" {
  mkdir -p "$(dirname "$LEDGER")" "$(dirname "$STATE")"
  echo '{"repos":{"github:o/game":{"synced_at":"2025-11-06T11:55:00Z"}}}' > "$XDG_STATE_HOME/ci/sync.json"
  local id
  for id in 1 2 3 4; do lrow "$id" 1 main "2025-11-06T10:0$id:00Z" success; done
  sed -i 's/^{/{"path":".github\/workflows\/t.yml",/' "$LEDGER"
  jq -n '{repos: [{repo: "o/game", workflows: [{path: ".github/workflows/t.yml", jobs: [
    {id: "pre", name: null, needs: []}, {id: "n", name: 7, needs: []}, {id: "other", name: "other", needs: []},
    {id: "any", name: "${{ matrix.name }}", needs: []}, {id: "leg", name: "leg${{ matrix.sfx }}", needs: []},
    {id: "call", name: "call", needs: ["pre"]}, {id: "end", name: "end", needs: ["pre", "leg"]}]}]}]}' > "$STATE"
  j() { printf '{"name":"%s","labels":[],"created_at":"2025-11-06T10:%s","started_at":"2025-11-06T10:%s","completed_at":"2025-11-06T10:%s"}' "$@"; }
  arch() { printf '{"forge":"github","repo":"o/game","run_id":%s,"attempt":1,"complete":true,"jobs":[%s]}\n' "$1" "$2"; }
  # A name YAML reads as empty (pre) or a number (n) is no crash.
  # 1: the pull request made other a need of end, which was created as other ended, not pre.
  # 2: a job of no name on record (an all-expression name matches nothing) ended just before pre did.
  # 3: call's second job waits on its first, inside the reusable workflow.
  # 4: leg's suffix is empty and its work came off the queue late: end waits on it, not on other.
  { arch 1 "$(j pre 00:00Z 00:00Z 00:10Z),$(j other 00:00Z 00:00Z 01:40Z),$(j end 01:40Z 01:40Z 01:45Z)"
    arch 2 "$(j pre 00:00Z 01:35Z 01:41Z),$(j new 00:00Z 00:00Z 01:40Z),$(j end 01:41Z 01:41Z 01:46Z)"
    arch 3 "$(j pre 00:00Z 00:00Z 00:10Z),$(j 'call / one' 00:10Z 00:10Z 01:50Z),$(j 'call / two' 01:50Z 01:50Z 03:30Z)"
    arch 4 "$(j leg 00:00Z 03:00Z 03:20Z),$(j other 00:00Z 00:00Z 03:00Z),$(j end 03:20Z 03:20Z 04:00Z)"; } > "$JOBS"
  run bash -c '"$1" work o/game | jq -c "map(.work_s)"' _ "$SUBJECT"
  assert_output '[105,105,210,180]'
}

@test "runs fails closed: 3 for a repo it does not sync, 1 when stale, 4 for a window past the sync, 2 for bad usage" {
  mkdir -p "$(dirname "$LEDGER")"
  echo '{"repos":{"github:o/game":{"synced_at":"2025-11-06T11:55:00Z"},"github:o/old":{"synced_at":"2025-11-06T11:00:00Z","error":"HTTP 502"}}}' > "$XDG_STATE_HOME/ci/sync.json"
  lrow 1 1 main 2025-11-06T09:00:00Z success
  run "$SUBJECT" runs o/other
  assert_failure 3
  run "$SUBJECT" runs o/old
  assert_failure 1
  assert_output --partial 'HTTP 502'
  run "$SUBJECT" runs o/game --until 2025-11-06T11:58:00Z
  assert_failure 4
  run "$SUBJECT" runs o/game --until 2025-11-06T11:50:00Z
  assert_success
  run "$SUBJECT" runs o/game --branch
  assert_failure 2
  run "$SUBJECT" runs o/game --until yesterday
  assert_failure 2
  run "$SUBJECT" runs o/game --branch main --branch feat/x
  assert_failure 2
  run "$SUBJECT" runs o/game --branch --until
  assert_failure 2
  run "$SUBJECT" runs o/game --since 2025-10-01T00:00:00Z
  assert_failure 1
  assert_output --partial 'keeps 30 days'
}

@test "runs exits 5, ledger down, for a staleness every repo shares: a rate limit with its reset, the exporter feed, no sync pass; a repo's own error stays 1 (ar-230)" {
  mkdir -p "$(dirname "$LEDGER")"
  echo '{"generated_at":"2025-11-06T11:55:00Z","repos":{"github:o/rl":{"synced_at":"2025-11-06T11:00:00Z","error":"GitHub API rate limit hit","error_shared":"budget","error_reset":"2025-11-06T11:40:00Z"},"github:o/nr":{"synced_at":"2025-11-06T11:00:00Z","error":"GitHub API rate limit hit","error_shared":"budget"},"github:o/feed":{"synced_at":"2025-11-06T11:00:00Z","error":"exporter feed: HTTP 503","error_shared":"feed"},"github:o/old":{"synced_at":"2025-11-06T11:00:00Z","error":"HTTP 502"}}}' > "$XDG_STATE_HOME/ci/sync.json"
  lrow 1 1 main 2025-11-06T09:00:00Z success
  # the reset the pass kept, past or not: the row naming it stays one fact until a good read
  run "$SUBJECT" runs o/rl
  assert_failure 5
  assert_output 'ledger down: GitHub API rate limit hit, resets 2025-11-06T11:40:00Z'
  run "$SUBJECT" runs o/nr
  assert_failure 5
  assert_output 'ledger down: GitHub API rate limit hit'
  run "$SUBJECT" runs o/feed
  assert_failure 5
  assert_output 'ledger down: exporter feed: HTTP 503'
  # negative control: a repo's own error is its own staleness
  run "$SUBJECT" runs o/old
  assert_failure 1
  assert_output --partial 'HTTP 502'
  # no pass in STALE: every repo is down for it, its own error or none
  jq '.generated_at = "2025-11-06T11:00:00Z"' "$XDG_STATE_HOME/ci/sync.json" > "$SANDBOX/s" && mv "$SANDBOX/s" "$XDG_STATE_HOME/ci/sync.json"
  run "$SUBJECT" runs o/old
  assert_failure 5
  assert_output 'ledger down: no sync pass since 2025-11-06T11:00:00Z (schedules-sync.timer)'
}

@test "a pass that hits a rate limit or the reserve marks each repo's error shared; a good read clears it (ar-230)" {
  game_files
  export GH_CALLS_DIR="$SANDBOX/gh-calls"; mkdir -p "$GH_CALLS_DIR"
  echo "0 $((SCHEDULES_NOW + 1200)) $SCHEDULES_NOW" > "$GH_CALLS_DIR/budget"
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  echo 'gh: API rate limit exceeded for user ID 1.' > "$GHD/fail-o_game"
  run "$SUBJECT"
  run jq -c '.repos | map_values([.error_shared, .error_reset])' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '{"github:o/game":["budget","2025-11-06T12:20:00Z"],"github:o/empty":[null,null]}'
  rm "$GHD/fail-o_game"; touch "$GHD/defer"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  run jq -c '.repos | map_values(.error_shared)' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '{"github:o/game":"budget","github:o/empty":"budget"}'
  # negative control: a repo's own error is not shared, and a good read clears the mark and the reset
  rm "$GHD/defer"; echo 'HTTP 502' > "$GHD/fail-o_game"
  SCHEDULES_NOW=1762431600 run "$SUBJECT"
  run jq -c '.repos | map_values([.error_shared, .error_reset])' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '{"github:o/game":[null,null],"github:o/empty":[null,null]}'
}

@test "runs: a window that closed before the last sync is complete even when that sync is stale" {
  mkdir -p "$(dirname "$LEDGER")"
  echo '{"repos":{"github:o/game":{"synced_at":"2025-11-06T11:00:00Z"}}}' > "$XDG_STATE_HOME/ci/sync.json"
  lrow 1 1 main 2025-11-06T09:00:00Z success
  run "$SUBJECT" runs o/game --until 2025-11-06T10:30:00Z
  assert_success
  run jq -c 'map(.id)' <<<"$output"
  assert_output '[1]'
  run "$SUBJECT" runs o/game --until 2025-11-06T11:30:00Z
  assert_failure 4
  run "$SUBJECT" runs o/game
  assert_failure 1
}

@test "a pass holds the job archive packed: its peak memory grows by less than half the archive's size, not the 3x a parsed archive takes (ar-9664)" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed success)" | page1
  # 2,000 records of 6 jobs with 20 steps each, about 20 MB: the shape of the live archive, where steps are most of the bytes.
  seed() {
    mkdir -p "$(dirname "$JOBS")"
    python3 -I - "$1" > "$JOBS" <<'PY'
import json, sys
step = lambda i: {"number": i, "name": f"Run step {i}", "conclusion": "success", "started_at": "2025-11-06T09:00:00Z", "completed_at": "2025-11-06T09:01:00Z"}
job = lambda i: {"id": i, "name": f"job {i}", "conclusion": "success", "runner_name": "r1", "labels": ["self-hosted"], "created_at": "2025-11-06T09:00:00Z",
                 "started_at": "2025-11-06T09:00:00Z", "completed_at": "2025-11-06T09:20:00Z", "url": f"https://gh/j/{i}", "steps": [step(s) for s in range(20)]}
for r in range(int(sys.argv[1])):
    print(json.dumps({"forge": "github", "repo": "o/game", "run_id": 1000 + r, "attempt": 1, "created_at": "2025-11-06T09:00:00Z", "source": "github",
                      "complete": True, "fetched_at": "2025-11-06T09:30:00Z", "jobs": [job(j) for j in range(6)]}, separators=(",", ":")))
PY
  }
  peak_kb() {
    python3 -I -c 'import resource, subprocess, sys; subprocess.run(sys.argv[1:], stdout=subprocess.DEVNULL, check=True); print(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)' "$SUBJECT"
  }
  seed 1
  base=$(peak_kb)
  seed 2000
  size_kb=$(( $(stat -c %s "$JOBS") / 1024 ))
  [ "$size_kb" -gt 15000 ]
  full=$(peak_kb)
  echo "archive ${size_kb} KB, peak ${base} -> ${full} KB" >&3
  [ $(( full - base )) -lt $(( size_kb / 2 )) ]
  run jq -s 'map(select(.run_id >= 1000 and (.jobs | length) == 6)) | length' "$JOBS"
  assert_output 2000
}
