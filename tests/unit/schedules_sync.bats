#!/usr/bin/env bats
# schedules-sync: the one writer of GitHub scheduled-run facts and of the CI run ledger. gh and
# curl (Forgejo) are stubs that serve files from $GHD and $FJD by API path and log each call, so
# a test can count what a pass asked for.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SUBJECT="$REPO_ROOT/.local/bin/schedules-sync"
  GHD="$SANDBOX/gh"; mkdir -p "$GHD"
  FJD="$SANDBOX/fj"; mkdir -p "$FJD"
  unset FORGEJO_TOKEN
  export PROJECT_MAP="$SANDBOX/project-map.json" SCHEDULES_NOW=1762430400  # 2025-11-06T12:00Z
  export SCHEDULES_CURL=curl-stub SCHEDULES_RBW=rbw-stub SCHEDULES_KUBECTL=kube-stub
  export SCHEDULES_RUN_CLASSES="$REPO_ROOT/.config/ci/run-classes.toml"  # the worktree's rules, not the stowed ones
  KD="$SANDBOX/kube"; mkdir -p "$KD"
  JOBS="$XDG_STATE_HOME/ci/jobs.jsonl"
  STATE="$XDG_STATE_HOME/schedules/state.json"
  LEDGER="$XDG_STATE_HOME/ci/runs.jsonl"
  PRS="$HOME/.agent/prs"
  # gh api [-i] [-H "If-None-Match: <etag>"] <path>: serves $GHD/<path with / ? & = as _>,
  # with -i behind an ETag of the file's md5 (and a 304, exit 1, when the caller already has it).
  # A missing file is GitHub's 404; $GHD/fail-<owner>_<name> fails every call for that repo
  # with its content as the error, HTTP 502 when empty; $GHD/<path>.fail fails that one path.
  gh_script <<EOF
shift; inc=; inm=
while [ \$# -gt 1 ]; do case "\$1" in -i) inc=1 ;; -H) shift; inm="\${1#If-None-Match: }" ;; esac; shift; done
echo "\$1\${inm:+ (conditional)}" >> "$GHD/calls"
r="\$(echo "\$1" | cut -d/ -f2-3 | tr / _)"
[ -e "$GHD/defer" ] && { echo "gh: 528 REST calls left, under the 1000 kept for gates and merges; schedules-sync waits for the reset at 21:00" >&2; exit 75; }
[ -e "$GHD/fail-\$r" ] && { [ -s "$GHD/fail-\$r" ] && cat "$GHD/fail-\$r" >&2 || echo "HTTP 502" >&2; exit 1; }
f="$GHD/\$(echo "\$1" | tr '/?&=' '____')"
[ -e "\$f.fail" ] && { echo "HTTP 502" >&2; exit 1; }
if [ -f "\$f" ]; then
  if [ -n "\$inc" ]; then
    tag="W/\\"\$(md5sum < "\$f" | cut -c1-32)\\""
    [ "\$inm" = "\$tag" ] && { printf 'HTTP/2.0 304 Not Modified\\r\\nEtag: %s\\r\\n\\r\\n' "\$tag"; echo "gh: HTTP 304" >&2; exit 1; }
    printf 'HTTP/2.0 200 OK\\r\\nEtag: %s\\r\\n\\r\\n' "\$tag"
  fi
  exec cat "\$f"
fi
[ -n "\$inc" ] && printf 'HTTP/2.0 404 Not Found\\r\\n\\r\\n'
echo '{"message":"Not Found","status":"404"}'; exit 1
EOF
  # curl-stub ... <url>: serves $FJD/<path after /api/v1/ with / ? & = as _>, else curl -f's 22.
  # It logs argv and its stdin config apart, so a test can see where the token went. A call with
  # -w (the anonymous run-page reads) is answered as curl -w "\n%{http_code}" does, from
  # $FJD/<url without https:// as above>: its code is 200 for a file, else 404, or what <file>.code
  # holds; a POST that asks a step's log (a "step" in its body) is served <file>.logs when it exists.
  # An API path with <file>.forbid holding N > 0 is refused N more times as the bouncer refuses (a
  # plain-text 403 "Forbidden"); <file>.403 is Forgejo's own JSON 403, served every time.
  cat > "$SANDBOX/bin/curl-stub" <<EOF
#!/usr/bin/env bash
url="\${@: -1}"
echo "argv: \$* | stdin: \$(cat)" >> "$FJD/calls"
case " \$* " in *" -w "*)
  f="$FJD/\$(echo "\${url#https://}" | tr '/?&=' '____')"
  case "\$*" in *'"step"'*) [ -f "\$f.logs" ] && f="\$f.logs" ;; esac
  code=404; [ -f "\$f" ] && code=200; [ -f "\$f.code" ] && code="\$(cat "\$f.code")"
  case " \$* " in *" -o /dev/null "*) ;; *) [ -f "\$f" ] && cat "\$f" ;; esac
  printf '\\n%s' "\$code"; exit 0 ;;
esac
f="$FJD/\$(echo "\${url#*/api/v1/}" | tr '/?&=' '____')"
if [ -f "\$f.forbid" ] && [ "\$(cat "\$f.forbid")" -gt 0 ]; then
  echo \$((\$(cat "\$f.forbid") - 1)) > "\$f.forbid"; printf Forbidden
  echo "curl: (22) The requested URL returned error: 403" >&2; exit 22
fi
[ -f "\$f.403" ] && { echo '{"message":"user should have a permission"}'; echo "curl: (22) The requested URL returned error: 403" >&2; exit 22; }
[ -f "\$f" ] && exec cat "\$f"
echo "curl: (22) The requested URL returned error: 404" >&2; exit 22
EOF
  # rbw-stub get <entry>: a fake token, or nothing when $FJD/locked exists (rbw locked)
  cat > "$SANDBOX/bin/rbw-stub" <<EOF
#!/usr/bin/env bash
[ -e "$FJD/locked" ] && exit 1
[ "\$2" = forgejo_repo_admin ] && echo fjtok
EOF
  # kube-stub get --raw <path>: the exporter feed. Serves $KD/feed-<cursor>, else a feed that stays
  # at cursor 0, collects $KD/repos (GitHub) and $KD/forgejo_repos and serves the job records in
  # $KD/records-* and the runs in $KD/runs-*;
  # $KD/down fails every call, $KD/down-<cursor> that page's. Calls are logged to $KD/calls.
  cat > "$SANDBOX/bin/kube-stub" <<EOF
#!/usr/bin/env bash
echo "\$3" >> "$KD/calls"
c="\$(echo "\$3" | sed -n 's/.*cursor=\([0-9]*\).*/\1/p')"
[ -e "$KD/down" ] || [ -e "$KD/down-\$c" ] && { echo "Error from server (ServiceUnavailable): no endpoints available" >&2; exit 1; }
[ -f "$KD/feed-\$c" ] && exec cat "$KD/feed-\$c"
printf '{"epoch":"e0","next":0,"more":false,"repos":%s,"forgejo_repos":%s,"window_secs":86400,"records":%s,"runs":%s}' \
  "\$(cat "$KD/repos")" "\$(cat "$KD/forgejo_repos")" "\$(cat "$KD"/records-* 2>/dev/null | jq -sc 'add // []')" \
  "\$(cat "$KD"/runs-* 2>/dev/null | jq -sc 'add // []')"
EOF
  chmod +x "$SANDBOX/bin/curl-stub" "$SANDBOX/bin/rbw-stub" "$SANDBOX/bin/kube-stub"
  # The repo list: the feed names the CI repos, the project map their base, host, clone and prs-only.
  echo '["o/game","o/empty"]' > "$KD/repos"; echo '[]' > "$KD/forgejo_repos"
  cat > "$PROJECT_MAP" <<'EOF'
{"forges": {"forgejo": "fj.test"},
 "trackers": {"game": {"github": "o/game", "ciCost": true},
              "fj": {"forgejo": "o/fj", "branch": "develop"}, "private": {"forgejo": "o/private", "branch": "develop"},
              "gone": {"forgejo": "o/gone", "branch": "develop"}},
 "paths": {"/home/u/x": "game"}}
EOF
  # Every listed repo's PRs are read into the PR store each pass: none, unless a test serves some.
  for r in o/game o/empty; do echo '[]' | serve "$(pulls "$r" 1)"; done
  echo '[]' > "$FJD/$(key "$(fj_pulls o/fj 1)")"
}

# pulls <repo> <page> / fj_pulls <repo> <page>: the PR list page a pass asks GitHub / Forgejo for
pulls() { echo "repos/$1/pulls?state=all&sort=updated&direction=desc&per_page=100&page=$2"; }
fj_pulls() { echo "repos/$1/pulls?state=all&sort=recentupdate&limit=50&page=$2"; }

key() { echo "$1" | tr '/?&=' '____'; }
serve() { cat > "$GHD/$(key "$1")"; }

# blob <repo> <sha> <yaml>: the git/blobs answer for one workflow file
blob() { printf '{"content":"%s"}' "$(printf '%s' "$3" | base64 -w0)" | serve "repos/$1/git/blobs/$2"; }

NIGHTLY='name: Tests
# Names the scope, not the purpose.
run-name: Tests (all)

# Nightly on main: every class.
# 10:00 UTC is 03:00 at the desk.
on:
  schedule:
    - cron: "0 10 * * *"
  workflow_dispatch:
jobs:
  plan:
    timeout-minutes: 10
  play:
    name: PlayMode ${{ matrix.n }}
    needs: plan
    timeout-minutes: 120
  report:
    needs: [play]
  lint:
    timeout-minutes: 5'

PUSHONLY='name: Checks
on: [push]
jobs:
  a:
    timeout-minutes: 5'

# gh_run <id> <path> <created> <status> <conclusion> [attempt] [event] [pr] [title]
gh_run() {
  printf '{"id":%s,"run_attempt":%s,"name":"T","path":"%s","html_url":"https://gh/r/%s","head_sha":"abc","head_branch":"main","display_title":"%s","event":"%s","pull_requests":[%s],"created_at":"%s","run_started_at":"%s","updated_at":"%s","status":"%s","conclusion":%s}' \
    "$1" "${6:-1}" "$2" "$1" "${9:-t$1}" "${7:-schedule}" "${8:+{\"number\":$8\}}" "$3" "$3" "$3" "$4" "$( [ "$5" = null ] && echo null || echo "\"$5\"")"
}
runs() { local IFS=,; printf '{"workflow_runs":[%s]}' "$*"; }

game_files() {
  serve 'repos/o/game/contents/.github/workflows?ref=main' <<'EOF'
[{"name":"test.yml","path":".github/workflows/test.yml","sha":"s1","type":"file"},
 {"name":"checks.yml","path":".github/workflows/checks.yml","sha":"s2","type":"file"},
 {"name":"README.md","path":".github/workflows/README.md","sha":"s3","type":"file"}]
EOF
  blob o/game s1 "$NIGHTLY"
  blob o/game s2 "$PUSHONLY"
  fedjobs 30 2025-11-06T10:01:00Z '{"name":"PlayMode 2","conclusion":"failure"}' '{"name":"Plan","conclusion":"success"}' \
    '{"name":"PlayMode 8","conclusion":"timed_out"}'
}
# fedjobs <run> <created> <job json>...: the feed's finished record of o/game's run, attempt 1
fedjobs() { local r=$1 at=$2; shift 2; echo "[$(frec "$r" 1 true "$at" "$@")]" > "$KD/records-$r"; }

# fed <repo>: the runs page on stdin ({"workflow_runs": [...]}) is that repo's runs in the feed;
# page1 is o/game's. fj_list <repo>...: the feed collects those Forgejo repos and no GitHub one.
fed() { jq -c --arg r "$1" '[.workflow_runs[] | {forge: "github", repo: $r, run: .}]' > "$KD/runs-${1//\//_}"; }
page1() { fed o/game; }
fj_list() { echo '[]' > "$KD/repos"; printf '%s\n' "$@" | jq -Rsc 'split("\n") | map(select(length > 0))' > "$KD/forgejo_repos"; }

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
  echo '{"jobs":[]}' | serve 'repos/o/game/actions/runs/20/attempts/1/jobs?per_page=100'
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

@test "a repo gh cannot read keeps its last good entry with the error, and the pass exits 1" {
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  run "$SUBJECT"
  assert_success
  touch "$GHD/fail-o_game"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'o/game: gh api'
  run jq -c '.generated_at, (.repos | map([.repo, .synced_at, (.error != null), (.workflows | length)]))' "$STATE"
  assert_line --index 0 '"2025-11-06T12:10:00Z"'
  assert_line --index 1 '[["o/game","2025-11-06T12:00:00Z",true,1],["o/empty","2025-11-06T12:10:00Z",false,0]]'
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
  SCHEDULES_NOW=1762431600 run "$SUBJECT"
  assert_failure 1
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
  assert_output '["forge","repo","id","attempt","workflow","path","title","branch","event","sha","status","conclusion","created_at","started_at","ended_at","queue_wait_s","url","class","cost_min","cost_usd"]'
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
  echo '{"jobs":[]}' | serve 'repos/o/game/actions/runs/30/attempts/2/jobs?per_page=100'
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
  run jq -sc 'map([.repo, .id])' "$LEDGER"
  assert_output '[["o/game",30],["o/empty",50]]'  # o/game's runs are the feed's, kept though gh refused it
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

# ---- Forgejo ----

# fj_task <id> <run> <status> <created> [workflow] [updated]
fj_task() {
  printf '{"id":%s,"name":"job%s","head_branch":"develop","head_sha":"f00","run_number":%s,"event":"push","display_title":"r%s","status":"%s","workflow_id":"%s","url":"https://git.x/o/fj/actions/runs/%s","created_at":"%s","updated_at":"%s","run_started_at":"%s"}' \
    "$1" "$1" "$2" "$2" "$3" "${5:-ci.yml}" "$2" "$4" "${6:-$4}" "$4"
}
fj_page() { local IFS=,; printf '{"total_count":0,"workflow_runs":[%s]}' "$*"; }
fj_serve() { cat > "$FJD/$(echo "repos/o/fj/actions/tasks?limit=50&page=$1" | tr '/?&=' '____')"; }
# fj_run <run> <stopped> [status]: serves o/fj's actions/runs?run_number=<run>
fj_run() {
  printf '{"total_count":1,"workflow_runs":[{"index_in_repo":%s,"status":"%s","stopped":"%s"}]}' "$1" "${3:-success}" "$2" \
    > "$FJD/$(echo "repos/o/fj/actions/runs?run_number=$1" | tr '/?&=' '____')"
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
  SCHEDULES_FJ_GATE_WAIT=0 run "$SUBJECT"
  assert_failure 1
  assert_output --partial 'the proxy in front of Forgejo refused it 4 time(s)'
  run grep -c 'actions/tasks?limit=50&page=1 |' "$FJD/calls"
  assert_output 4
  run grep -c 'pulls?state=all&sort=recentupdate&limit=50&page=1 |' "$FJD/calls"
  assert_output 1  # the bouncer is known down for the rest of the pass: one try, not four
  rm "$FJD"/*pulls*.forbid
  : > "$FJD/calls"; rm "$tasks.forbid"; touch "$tasks.403"
  SCHEDULES_FJ_GATE_WAIT=0 run "$SUBJECT"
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

# lrow <id> <attempt> <branch> <created> <conclusion>: one ledger row of o/game
lrow() {
  printf '{"forge":"github","repo":"o/game","id":%s,"attempt":%s,"workflow":"T","branch":"%s","status":"completed","conclusion":"%s","created_at":"%s"}\n' \
    "$1" "$2" "$3" "$5" "$4" >> "$LEDGER"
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

# feed <cursor> <epoch> <next> <more> <records json> [<run json>...]: one page of the exporter feed,
# collecting $KD/repos; each run json is one of o/game's runs as GitHub lists it
feed() {
  local c=$1 e=$2 n=$3 m=$4 recs=$5; shift 5
  local IFS=, runs=() r
  for r in "$@"; do runs+=("{\"forge\":\"github\",\"repo\":\"O/Game\",\"run\":$r}"); done
  printf '{"epoch":"%s","next":%s,"more":%s,"repos":%s,"window_secs":86400,"records":[%s],"runs":[%s]}' "$e" "$n" "$m" "$(cat "$KD/repos")" "$recs" "${runs[*]}" > "$KD/feed-$c"
}
# frec <run> <attempt> <complete> <created> <job json>...: one feed record
frec() {
  local run=$1 att=$2 done=$3 at=$4; shift 4
  local IFS=,
  printf '{"forge":"github","repo":"O/Game","run_id":%s,"attempt":%s,"complete":%s,"run":{"id":%s,"created_at":"%s"},"jobs":[%s]}' "$run" "$att" "$done" "$run" "$at" "$*"
}
JOB='{"id":7,"name":"Feed fail","conclusion":"failure","runner_name":"hp-victus-1","labels":["self-hosted"],"created_at":"2025-11-06T10:01:00Z","started_at":"2025-11-06T10:02:00Z","completed_at":"2025-11-06T10:30:00Z","html_url":"https://gh/j/7","steps":[{"number":1,"name":"Set up job","conclusion":"success","started_at":"2025-11-06T10:02:00Z","completed_at":"2025-11-06T10:02:05Z","log":"x"}]}'

@test "feed: the exporter's records reach the archive, paged by cursor; its repos are not asked of GitHub in its window, older runs are" {
  game_files
  feed 0 e1 2 true "$(frec 30 1 true 2025-11-06T10:01:00Z "$JOB")" \
    "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" \
    "$(gh_run 10 .github/workflows/checks.yml 2025-11-04T10:00:00Z completed success 1 push)"
  feed 2 e1 3 false "$(frec 31 1 false 2025-11-06T11:00:00Z)"
  echo '{"jobs":[{"id":1,"name":"a","conclusion":"success","steps":[]}],"total_count":1}' | serve 'repos/o/game/actions/runs/10/attempts/1/jobs?per_page=100'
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
  assert_failure 1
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
  for r in 24 25; do echo '{"jobs":[],"total_count":0}' | serve "repos/o/game/actions/runs/$r/attempts/2/jobs?per_page=100"; done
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
  echo '{"jobs":[],"total_count":0}' | serve "repos/o/game/actions/runs/24/attempts/1/jobs?per_page=100"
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
  assert_failure 1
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

@test "direct: a run of 130 jobs pages through; a page that fails after the first keeps the read jobs as partial" {
  game_files
  runs "$(gh_run 40 .github/workflows/checks.yml 2025-11-04T11:00:00Z completed success 1 push)" \
       "$(gh_run 41 .github/workflows/checks.yml 2025-11-04T11:10:00Z completed success 1 push)" | page1
  jobs100=$(jq -nc '[range(100) | {id: ., name: "j\(.)", conclusion: "success"}]')
  jobs30=$(jq -nc '[range(100;130) | {id: ., name: "j\(.)", conclusion: "success"}]')
  echo "{\"total_count\":130,\"jobs\":$jobs100}" | serve 'repos/o/game/actions/runs/40/attempts/1/jobs?per_page=100'
  echo "{\"total_count\":130,\"jobs\":$jobs30}" | serve 'repos/o/game/actions/runs/40/attempts/1/jobs?per_page=100&page=2'
  echo "{\"total_count\":130,\"jobs\":$jobs100}" | serve 'repos/o/game/actions/runs/41/attempts/1/jobs?per_page=100'
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.run_id, .complete, (.jobs | length)])' "$JOBS"
  assert_output '[[30,true,3],[41,false,100],[40,true,130]]'  # 30 is game_files' feed record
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
  for r in 40 41 42 43; do echo '{"jobs":[],"total_count":0}' | serve "repos/o/game/actions/runs/$r/attempts/1/jobs?per_page=100"; done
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

# quarantine_files: o/game's base has scripts/test/quarantine.py, a stand-in that reports the
# list's line count and the --today it was given, and a two-entry quarantine.txt.
quarantine_files() {
  QUAR="$XDG_STATE_HOME/ci/quarantine.json"
  serve 'repos/o/game/contents/scripts/test?ref=main' <<'EOF'
[{"name":"quarantine.py","sha":"q1","type":"file"},{"name":"quarantine.txt","sha":"q2","type":"file"},{"name":"results.py","sha":"q3","type":"file"}]
EOF
  blob o/game q1 'import json, sys
a = sys.argv
n = sum(1 for l in open(a[a.index("--file") + 1]) if l.strip())
print(json.dumps({"today": a[a.index("--today") + 1], "entries": n, "rows": [{"row": "ucp-1", "entries": n, "ends": "2025-11-10", "days_left": 4}]}))'
  blob o/game q2 'P.A.one  2025-11-10  ucp-1 leak
P.A.two  2025-11-10  ucp-1 leak'
}

# zip_art <id> <member> <text> [<member> <text> ...]: artifact <id>'s zip, served at its /zip path
zip_art() {
  local id="$1"; shift
  python3 - "$GHD/$(key "repos/o/game/actions/artifacts/$id/zip")" "$@" <<'EOF'
import sys, zipfile
with zipfile.ZipFile(sys.argv[1], "w") as z:
    for name, text in zip(sys.argv[2::2], sys.argv[3::2]):
        z.writestr(name, text)
EOF
}

# The nightly 50 uploaded its summary and suite output; 51, newer, skipped (no summary).
nightly_artifacts() {
  echo '{"artifacts":[]}' | serve 'repos/o/game/actions/runs/51/artifacts?per_page=100&page=1'
  serve 'repos/o/game/actions/runs/50/artifacts?per_page=100&page=1' <<'EOF'
{"artifacts":[{"id":7,"name":"playmode-summary"},{"id":8,"name":"test-runs-playmode-1"},
 {"id":9,"name":"test-runs-editmode"},{"id":10,"name":"ui-shots-1"},{"id":11,"name":"test-runs-playmode-2","expired":true}]}
EOF
  zip_art 7 summary.txt 'ok    A  ==> 3/5 passed, 0 failed, 2 known red, 0 skipped
FAIL  B  ==> 1/3 passed, 1 failed, 1 known red, 0 skipped
NOT RUN C  never started' durations.txt '12 P.A'
  zip_art 8 suite-1/A.txt '==> known red now passes, take it off /w/scripts/test/quarantine.txt: P.A.one
  KNOWN    P.B.four (2.5s)
  Passed   P.A.one (0.3s)
==> 3/5 passed' suite-1/batch-1.txt '==> known red now passes, take it off /w/scripts/test/quarantine.txt: P.A.one
==> known red now passes, take it off /w/scripts/test/quarantine.txt: P.A.two' \
    run/editor.log '==> known red now passes, take it off /w/scripts/test/quarantine.txt: P.Log.ignored
  KNOWN    P.Log.ignored (1.0s)'
  zip_art 9 suite-2/E.txt '==> known red now passes, take it off /w/scripts/test/quarantine.txt: P.E.three("a b")
  KNOWN    P.E.five("x (y)") (10.0s)
  KNOWN    P.B.four (2.4s)'
}

nightly_runs() {
  runs "$(gh_run 51 .github/workflows/test.yml 2025-11-06T10:01:00Z completed success 1 workflow_dispatch '' 'Tests (all)')" \
       "$(gh_run 50 .github/workflows/test.yml 2025-11-05T10:01:00Z completed failure 1 schedule '' 'Tests (all)')" \
       "$(gh_run 49 .github/workflows/test.yml 2025-11-05T09:00:00Z completed failure 1 push '' 'Tests (affected)')" \
       "$(gh_run 48 .github/workflows/test.yml 2025-11-04T10:01:00Z completed cancelled 1 schedule '' 'Tests (all)')" "$@" | page1
}

@test "quarantine: a lane per repo with quarantine.py on its base: its report, and the last nightly's KNOWN and now-passing counts" {
  game_files; quarantine_files; nightly_artifacts; nightly_runs
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos | map([.repo, .base, .error, .report.today, .report.entries, .report.rows[0].row, .files])' "$QUAR"
  assert_output '[["o/game","main",null,"2025-11-06",2,"ucp-1",{"quarantine.py":"q1","quarantine.txt":"q2"}]]'
  # 51 has no summary (a skipped night), so 50 is the last nightly; an editor.log is not read,
  # an expired artifact is not asked for, and a test named in a batch and alone counts once.
  run jq -c '.repos[0] | [.nightly.run_id, .nightly.known, .nightly.now_passing, .nightly.now_passing_tests, .nightly.logs, .no_summary]' "$QUAR"
  assert_output '[50,3,3,["P.A.one","P.A.two","P.E.three(\"a b\")"],2,["51:1"]]'
  # the quarantined tests results.py marked KNOWN (failed), once each; a test in neither list did not run
  run jq -c '.repos[0].nightly.known_tests' "$QUAR"
  assert_output '["P.B.four","P.E.five(\"x (y)\")"]'
  # a repo with no quarantine is no lane, and is asked again a day later, not every pass
  run jq -c '.absent' "$QUAR"
  assert_output '{"o/empty":"2025-11-06T12:00:00Z"}'
  run grep -c 'artifacts/11' "$GHD/calls"
  assert_output 0

  : > "$GHD/calls"
  TZ=UTC run "$SUBJECT"
  assert_success
  # warm: an unchanged listing is a 304, no blob, artifact or zip is asked again, o/empty waits
  run grep -E 'scripts/test|blobs/q|artifacts' "$GHD/calls"
  assert_output 'repos/o/game/contents/scripts/test?ref=main (conditional)'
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

# A clone whose artifact.py is a stub lister: `ls "" --run N` prints run N's artifacts, `get <name> --run N --dir D`
# copies that artifact's files into D; every call is logged. Run 50 holds the nightly, 51 nothing.
store_artifacts() {
  local c="$SANDBOX/clone" s="$SANDBOX/clone/store"
  mkdir -p "$c/.github/actions/artifact" "$s/51" "$s/50/playmode-summary" "$s/50/test-runs-playmode-1/suite-1"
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
  printf 'ok  A  ==> 3/5 passed, 0 failed, 2 known red, 0 skipped\n' > "$s/50/playmode-summary/summary.txt"
  printf '==> known red now passes, take it off q.txt: P.A.one\n  KNOWN    P.B.four (2.5s)\n' > "$s/50/test-runs-playmode-1/suite-1/A.txt"
  jq --arg c "$c" '.paths = {($c): "game"} | .trackers.game.artifactStore = ".github/actions/artifact/artifact.py"' "$PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP"
}

@test "quarantine: a repo with an artifactStore reads the nightly's test-runs from the store, never GitHub's artifacts API" {
  game_files; quarantine_files; nightly_runs
  store_artifacts
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.nightly.run_id, .nightly.known, .nightly.now_passing_tests, .nightly.known_tests, .nightly.logs, .no_summary, .error]' "$QUAR"
  assert_output '[50,2,["P.A.one"],["P.B.four"],1,["51:1"],null]'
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

@test "negative control: an artifactStore the map cannot place in a clone is the lane's error, and GitHub is not asked instead" {
  game_files; quarantine_files; nightly_runs
  store_artifacts
  jq '.paths = {}' "$PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP"
  TZ=UTC run "$SUBJECT"
  assert_success
  run grep -c 'artifacts' "$GHD/calls"
  assert_output 0
  run jq -c '.repos[0] | (.error | test("artifactStore"))' "$QUAR"
  assert_output true
}

@test "negative control: a nightly read that fails keeps the last good lane with the error, and the pass still exits 0" {
  game_files; quarantine_files; nightly_artifacts; nightly_runs
  TZ=UTC run "$SUBJECT"
  assert_success
  # a newer nightly with a summary whose zip is gone
  echo '{"artifacts":[{"id":12,"name":"playmode-summary"}]}' | serve 'repos/o/game/actions/runs/52/artifacts?per_page=100&page=1'
  nightly_runs "$(gh_run 52 .github/workflows/test.yml 2025-11-06T11:00:00Z completed success 1 workflow_dispatch '' 'Tests (all)')"
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.nightly.run_id, .nightly.known, .report.entries, (.error | test("Not Found"))]' "$QUAR"
  assert_output '[50,3,2,true]'
  # a report that fails is the lane's error too, never a blank
  blob o/game q1b 'import sys; sys.exit("quarantine.txt:3: needs a date")'
  sed -i 's/"q1"/"q1b"/' "$GHD/$(key 'repos/o/game/contents/scripts/test?ref=main')"
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.report.entries, .error]' "$QUAR"
  assert_output '[2,"quarantine.py report: quarantine.txt:3: needs a date"]'
}

@test "quarantine: a report that imports a sibling, which reads a table by its repo-root path, runs from the cache" {
  game_files; quarantine_files; nightly_artifacts; nightly_runs
  # as the playground's: quarantine.py imports flake_patterns.py, which reads
  # scripts/test/flake-causes.json from the repo root two levels above itself
  serve 'repos/o/game/contents/scripts/test?ref=main' <<'EOF'
[{"name":"quarantine.py","sha":"q4","type":"file"},{"name":"quarantine.txt","sha":"q2","type":"file"},
 {"name":"flake_patterns.py","sha":"q5","type":"file"},{"name":"flake-causes.json","sha":"q6","type":"file"}]
EOF
  blob o/game q4 'import json, sys
import flake_patterns
a = sys.argv
print(json.dumps({"today": a[a.index("--today") + 1], "entries": 2, "rows": [], "causes": flake_patterns.names()}))'
  blob o/game q5 'import json, os
ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
def names():
    with open(os.path.join(ROOT, "scripts", "test", "flake-causes.json")) as f:
        return [c["name"] for c in json.load(f)["causes"]]'
  blob o/game q6 '{"causes":[{"name":"frame-timing"}]}'
  TZ=UTC run "$SUBJECT"
  assert_success
  run jq -c '.repos[0] | [.error, .report.causes, (.files | keys)]' "$QUAR"
  assert_output '[null,["frame-timing"],["flake-causes.json","flake_patterns.py","quarantine.py","quarantine.txt"]]'

  # a day later the listing is a 304: the report runs again from the cached siblings, no blob read
  : > "$GHD/calls"
  SCHEDULES_NOW=$((SCHEDULES_NOW + 86400)) TZ=UTC run "$SUBJECT"
  run jq -c '.repos[0] | [.error, .report.today, .report.causes]' "$QUAR"
  assert_output '[null,"2025-11-07",["frame-timing"]]'
  run grep -c 'blobs/q' "$GHD/calls"
  assert_output 0

  # the table moves: only its blob is read again
  blob o/game q6b '{"causes":[{"name":"frame-timing"},{"name":"scene-load"}]}'
  sed -i 's/"q6"/"q6b"/' "$GHD/$(key 'repos/o/game/contents/scripts/test?ref=main')"
  : > "$GHD/calls"
  SCHEDULES_NOW=$((SCHEDULES_NOW + 86400)) TZ=UTC run "$SUBJECT"
  run jq -c '.repos[0] | [.error, .report.causes]' "$QUAR"
  assert_output '[null,["frame-timing","scene-load"]]'
  run grep -o 'blobs/q[0-9a-z]*' "$GHD/calls"
  assert_output 'blobs/q6b'

  # a sibling the base drops leaves the cache, so it is never imported from there
  quarantine_files
  SCHEDULES_NOW=$((SCHEDULES_NOW + 86400)) TZ=UTC run "$SUBJECT"
  run bash -c 'find "$1" -maxdepth 1 -type f -printf "%f\n" | sort' _ "$XDG_STATE_HOME/ci/quarantine/o/game/scripts/test"
  assert_output 'quarantine.py
quarantine.txt'
}

# night_file <sha> <json>: o/game's config/ci/nightly.json on main, as the contents API answers it
night_file() {
  printf '{"sha":"%s","content":"%s"}' "$1" "$(printf '%s' "$2" | base64 -w0)" | serve 'repos/o/game/contents/config/ci/nightly.json?ref=main'
}

@test "night set: config/ci/nightly.json is kept on the repo's entry, an unchanged one is a 304, a missing one is asked again a day later" {
  game_files; runs | page1
  night_file n1 '{"_comment": "x", "night": {"test.yml": "Tests (all)"}, "wide": {"hd.yml": "HD (all)"}, "held": {"multi.yml": "Multi (all)"}}'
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
  night_file n2 '{"night": {"test.yml": "Tests (all)", "soak.yml": "Soak (all)"}}'
  : > "$GHD/calls"
  SCHEDULES_NOW=$((SCHEDULES_NOW + 86400)) run "$SUBJECT"
  assert_success
  run jq -c '.repos | map([.night.night, .night.held, .night.sha, .night_absent])' "$STATE"
  assert_output '[[{"test.yml":"Tests (all)","soak.yml":"Soak (all)"},{},"n2",null],[null,null,null,"2025-11-07T12:00:00Z"]]'
  run grep -c 'o/empty/contents/config/ci/nightly.json' "$GHD/calls"
  assert_output 1
}

@test "night set: the core and extended tiers read as the state's night and held" {
  game_files; runs | page1
  night_file n1 '{"core": {"test.yml": "Tests (all)"}, "wide": {}, "extended": {"multi.yml": "Multi (all)"}}'
  run "$SUBJECT"
  assert_success
  run jq -c '.repos[0].night | [.night, .wide, .held, .sha]' "$STATE"
  assert_output '[{"test.yml":"Tests (all)"},{},{"multi.yml":"Multi (all)"},"n1"]'
}

@test "night set: a failed read of nightly.json keeps the last set with its error, and the repo's sync stays good" {
  game_files; runs | page1
  night_file n1 '{"night": {"test.yml": "Tests (all)"}}'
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

# ---- PR store ----

# gh_pr <n> <state> <merged_at|null> <branch> [title] [body] [head sha]: one GitHub pulls entry
gh_pr() {
  jq -nc --argjson n "$1" --arg s "$2" --argjson m "$( [ "$3" = null ] && echo null || echo "\"$3\"")" --arg b "$4" \
    --arg t "${5:-pr $1}" --arg body "${6:-}" --arg h "${7:-h$1}" '{number: $n, state: $s, title: $t, body: $body,
      merged_at: $m, merge_commit_sha: (if $m then "m\($n)" else "stale\($n)" end), draft: false,
      head: {ref: $b, sha: $h}, base: {ref: "main"}, user: {login: "alice"}, html_url: "https://github.com/o/game/pull/\($n)",
      created_at: "2025-11-05T09:00:00Z", updated_at: "2025-11-06T\(if $n < 10 then "0" else "" end)\($n):00:00+00:00", closed_at: $m}'
}
prs_page() { local r="$1" IFS=,; shift; printf '[%s]' "$*" | serve "$(pulls "$r" 1)"; runs | page1; }

@test "PR store: a pass writes one row per PR with its merge, links, items and revert; an unchanged first page is a 304 that writes nothing; an older row shape reads it all again" {
  prs_page o/game "$(gh_pr 8 closed 2025-11-06T11:00:00Z revert-x 'Revert "feat: x"' $'Reverts #7\n\nThis reverts commit abcdef1.')" \
    "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x 'feat: x' $'https://claude.ai/code/session_abc\nItem: ar-1\nTask: ar-1' | jq -c '.labels = [{name: "landing-queue"}]')" \
    "$(gh_pr 5 closed null dead-end)"
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.forge, .repo, .number, .branch, .base, .state, .merged_at, .merge_sha, .author, .links, .items, .revert, .labels])' "$PRS/o__game.jsonl"
  assert_output '[["github","o/game",8,"revert-x","main","MERGED","2025-11-06T11:00:00Z","m8","alice",[],[],{"title":"feat: x","prs":[7],"shas":["abcdef1"]},[]],["github","o/game",7,"feat-x","main","MERGED","2025-11-06T10:00:00Z","m7","alice",["session_abc"],["ar-1"],null,["landing-queue"]],["github","o/game",5,"dead-end","main","CLOSED",null,null,"alice",[],[],null,[]]]'
  run jq -c '.repos["o/game"] | [.synced_at, .error, (.etag | length > 0)]' "$PRS/sync.json"
  assert_output '["2025-11-06T12:00:00Z",null,true]'
  : > "$GHD/calls"
  run "$SUBJECT"
  assert_success
  run grep -c 'o/game/pulls.*(conditional)' "$GHD/calls"
  assert_output 1
  run wc -l < "$PRS/o__game.jsonl"
  assert_output 3
  jq 'del(.repos["o/game"].row)' "$PRS/sync.json" > "$PRS/s" && mv "$PRS/s" "$PRS/sync.json"
  : > "$GHD/calls"
  run "$SUBJECT" sync-prs o/game
  assert_success
  run grep -c 'o/game/pulls.*(conditional)' "$GHD/calls"
  assert_output 1
  run jq -c '.repos["o/game"].row' "$PRS/sync.json"
  assert_output null
  : > "$GHD/calls"
  run "$SUBJECT"
  assert_success
  run grep -c 'o/game/pulls.*(conditional)' "$GHD/calls"
  assert_output 0
  run jq -c '.repos["o/game"].row' "$PRS/sync.json"
  assert_output 3
}

@test "PR store: a revert names only the PRs right after its word or in its quoted title, not a ref later in the line (ar-2636)" {
  prs_page o/game "$(gh_pr 9 closed 2025-11-06T11:00:00Z restore 'chore: restore burst-3' $'Reverts #1509: burst-3 goes back. The volume from #1510 is unchanged.')" \
    "$(gh_pr 8 closed 2025-11-06T10:00:00Z revert-y 'Revert "feat: y (#6)"')" \
    "$(gh_pr 7 closed 2025-11-06T09:00:00Z pair fix $'This reverts PR #3 and o/r#4; see #2 for why.')" \
    "$(gh_pr 5 closed 2025-11-06T08:00:00Z colon 'Revert: pr #1 (#5)')" \
    "$(gh_pr 4 closed 2025-11-06T07:00:00Z squash 'revert: fix x (#4)')"
  run "$SUBJECT"
  assert_success
  # A colon and a lower-case pr read as the revert word's; a squash title's own (#N) is not a ref.
  run jq -sc 'map([.number, .revert.prs])' "$PRS/o__game.jsonl"
  assert_output '[[9,[1509]],[8,[6]],[7,[3,4]],[5,[1]],[4,[]]]'
}

@test "PR store, forgejo: a merged PR keeps the branch the store had once head.ref reads refs/pull/N/head" {
  fj_list o/fj
  fj_page | fj_serve 1
  page() { jq -nc --arg r "$1" '[{number: 3, state: "closed", merged: true, merged_at: "2025-11-06T10:00:00Z", merge_commit_sha: "f3",
    title: "fix", labels: [{name: "landing-queue"}, {name: "bug"}, {name: "bug"}], head: {ref: $r, sha: "h3"}, base: {ref: "develop"}, user: {login: "bob"}, updated_at: "2025-11-06T10:00:00Z"}]' \
    > "$FJD/$(key "$(fj_pulls o/fj 1)")"; }
  page fix-y
  run "$SUBJECT"
  assert_success
  page refs/pull/3/head
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs fj.test/o/fj
  assert_success
  assert_output '[{"forge":"forgejo","repo":"fj.test/o/fj","number":3,"branch":"fix-y","base":"develop","state":"MERGED","draft":false,"title":"fix","author":"bob","labels":["bug","landing-queue"],"created_at":null,"updated_at":"2025-11-06T10:00:00Z","closed_at":null,"merged_at":"2025-11-06T10:00:00Z","merge_sha":"f3","head_sha":"h3","url":null,"links":[],"items":[],"revert":null}]'
}

@test "PR store, forgejo: an OPEN PR the forge deleted (a 404) or closed out of the read's window stops reading OPEN" {
  fj_list o/fj
  fj_page | fj_serve 1
  pr() { jq -nc --argjson n "$1" --arg s "$2" --arg u "$3" '{number: $n, state: $s, merged: false, title: "t\($n)",
    head: {ref: "b\($n)", sha: "h\($n)"}, base: {ref: "main"}, user: {login: "o"}, updated_at: $u}'; }
  pr 1 open 2025-11-06T10:00:00Z > "$SANDBOX/p1"; pr 2 open 2025-11-06T10:00:00Z > "$SANDBOX/p2"; pr 3 open 2025-11-06T10:00:00Z > "$SANDBOX/p3"
  jq -sc . "$SANDBOX/p1" "$SANDBOX/p2" "$SANDBOX/p3" > "$FJD/$(key "$(fj_pulls o/fj 1)")"
  run "$SUBJECT"
  assert_success
  # a day on: the window read sees none of them; 1 is still open, 2 was deleted (no file: a 404), 3 closed
  echo '[]' > "$FJD/$(key "$(fj_pulls o/fj 1)")"
  jq -sc . "$SANDBOX/p1" > "$FJD/$(key "repos/o/fj/pulls?state=open&limit=50&page=1")"
  pr 3 closed 2025-11-06T11:00:00Z > "$FJD/$(key repos/o/fj/pulls/3)"
  SCHEDULES_NOW=1762520000 run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs fj.test/o/fj --state open
  assert_success
  [ "$(jq -c '[.[].number]' <<<"$output")" = '[1]' ]
  run "$SUBJECT" prs fj.test/o/fj
  [ "$(jq -c 'map({number, state}) | sort_by(.number)' <<<"$output")" = '[{"number":1,"state":"OPEN"},{"number":2,"state":"CLOSED"},{"number":3,"state":"CLOSED"}]' ]
  # a third pass reads no PR alone: 2 and 3 are no longer OPEN, and 1 is on the open list
  : > "$FJD/calls"
  SCHEDULES_NOW=1762600000 run "$SUBJECT"
  assert_success
  ! grep -q 'pulls/[0-9]' "$FJD/calls"
}

@test "PR store, forgejo: a failed open-list or single read keeps the held PR OPEN and never loses the rows the window read" {
  fj_list o/fj
  fj_page | fj_serve 1
  pr() { jq -nc --argjson n "$1" --arg u "$2" '{number: $n, state: "open", merged: false, title: "t\($n)",
    head: {ref: "b\($n)", sha: "h\($n)"}, base: {ref: "main"}, user: {login: "o"}, updated_at: $u}'; }
  pr 4 2025-11-06T10:00:00Z | jq -sc . > "$FJD/$(key "$(fj_pulls o/fj 1)")"
  run "$SUBJECT"
  assert_success
  # the window read brings a new PR 5; 4 is off the open list but its own read fails (not JSON, no 404)
  pr 5 2025-11-07T10:00:00Z | jq -sc . > "$FJD/$(key "$(fj_pulls o/fj 1)")"
  echo '[]' > "$FJD/$(key "repos/o/fj/pulls?state=open&limit=50&page=1")"
  echo 'upstream 500' > "$FJD/$(key repos/o/fj/pulls/4)"
  SCHEDULES_NOW=1762520000 run "$SUBJECT"
  assert_success
  assert_output --partial 'PRs of fj.test/o/fj: #4:'
  run "$SUBJECT" prs fj.test/o/fj --state open
  assert_success
  [ "$(jq -c '[.[].number] | sort' <<<"$output")" = '[4,5]' ]
  # the open list itself fails: nothing held changes, the sync still succeeds
  rm "$FJD/$(key "repos/o/fj/pulls?state=open&limit=50&page=1")"
  echo '{"name":"fj","has_pull_requests":true}' > "$FJD/$(key repos/o/fj)"
  SCHEDULES_NOW=1762600000 run "$SUBJECT"
  assert_success
  assert_output --partial 'open list:'
  run "$SUBJECT" prs fj.test/o/fj --state open
  assert_success
  [ "$(jq -c '[.[].number] | sort' <<<"$output")" = '[4,5]' ]
}

@test "PR store, forgejo: a pull mirror with PRs off is synced with none, not stale; another 404 stays an error" {
  fj_list o/fj o/gone
  fj_page | fj_serve 1
  rm "$FJD/$(key "$(fj_pulls o/fj 1)")"  # a mirror's pulls list is a 404
  echo '{"name":"fj","mirror":true,"has_pull_requests":false}' > "$FJD/$(key repos/o/fj)"
  echo '{"name":"gone","mirror":false,"has_pull_requests":true}' > "$FJD/$(key repos/o/gone)"
  run "$SUBJECT"
  run "$SUBJECT" prs fj.test/o/fj
  assert_success
  assert_output '[]'
  run "$SUBJECT" prs fj.test/o/gone
  assert_failure 1
}

@test "prs: newest first, filtered by state, since and branch; fails closed: 3 unlisted, 1 stale, 2 bad usage" {
  prs_page o/game "$(gh_pr 9 open null feat-z)" "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x)" "$(gh_pr 4 closed 2025-11-06T09:00:00Z feat-x)"
  "$SUBJECT"
  run "$SUBJECT" prs O/Game
  assert_success
  assert_equal "$(jq -c 'map(.number)' <<<"$output")" '[9,7,4]'
  run "$SUBJECT" prs o/game --state merged --since 2025-11-06T06:00:00Z
  assert_equal "$(jq -c 'map(.number)' <<<"$output")" '[7]'
  run "$SUBJECT" prs o/game --state open
  assert_equal "$(jq -c 'map(.number)' <<<"$output")" '[9]'
  run "$SUBJECT" prs o/game --branch feat-x
  assert_equal "$(jq -c 'map(.number)' <<<"$output")" '[7,4]'
  run "$SUBJECT" prs o/nope
  assert_failure 3
  run "$SUBJECT" prs o/game --state weird
  assert_failure 2
  run "$SUBJECT" prs o/game --since yesterday
  assert_failure 2
  SCHEDULES_NOW=$((1762430400 + 3600)) run "$SUBJECT" prs o/game
  assert_failure 1
  assert_output 'o/game: PRs last synced 2025-11-06T12:00:00Z, older than 30m'
}

@test "prs all: a stale repo is named on stderr with exit 1, and every other repo still prints" {
  prs_page o/game "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x)"
  "$SUBJECT"
  jq '.repos["o/empty"].synced_at = "2025-11-06T10:00:00Z" | .repos["o/empty"].error = "HTTP 502"' "$PRS/sync.json" > "$SANDBOX/s" && mv "$SANDBOX/s" "$PRS/sync.json"
  run sh -c '"$1" prs all 2>"$2"' _ "$SUBJECT" "$SANDBOX/err"
  assert_failure 1
  assert_equal "$(jq -c 'map([.repo, .number])' <<<"$output")" '[["o/game",7]]'
  run cat "$SANDBOX/err"
  assert_output 'o/empty: PRs last synced 2025-11-06T10:00:00Z, older than 30m: HTTP 502'
  jq '.exporter.repos = ["o/game"]' "$XDG_STATE_HOME/ci/sync.json" > "$SANDBOX/s" && mv "$SANDBOX/s" "$XDG_STATE_HOME/ci/sync.json"  # a repo dropped from the list is not read, so never stale
  run "$SUBJECT" prs all
  assert_success
}

@test "PR store: a pass drops the sync entry of a repo no longer on the list, keeps its rows, and never prunes to an empty list" {
  prs_page o/game "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x)"
  "$SUBJECT"
  jq '.repos["o/retired"] = {synced_at: "2025-11-06T08:00:00Z", error: null}' "$PRS/sync.json" > "$SANDBOX/s" && mv "$SANDBOX/s" "$PRS/sync.json"
  run "$SUBJECT"
  assert_equal "$(jq -c '.repos | keys' "$PRS/sync.json")" '["o/empty","o/game"]'
  assert_output --partial 'o/retired left the list'
  echo '["o/game"]' > "$KD/repos"
  "$SUBJECT"
  assert_equal "$(jq -c '.repos | keys' "$PRS/sync.json")" '["o/game"]'
  [ -s "$PRS/o__game.jsonl" ]
  echo '[]' > "$KD/repos"
  run "$SUBJECT"
  assert_success
  assert_equal "$(jq -c '.repos | keys' "$PRS/sync.json")" '["o/game"]'
}

@test "ledger sync: a pass drops the entry and error of a repo no longer on the list, and never prunes a forge whose list is empty" {
  "$SUBJECT"
  jq '.repos["github:o/retired"] = {error: "HTTP 404"} | .repos["forgejo:o/fj"] = {synced_at: "2025-11-06T11:50:00Z"}' \
    "$XDG_STATE_HOME/ci/sync.json" > "$SANDBOX/s" && mv "$SANDBOX/s" "$XDG_STATE_HOME/ci/sync.json"
  run "$SUBJECT"
  assert_output --partial 'run ledger: github:o/retired left the list'
  refute_output --partial 'forgejo:o/fj left the list'  # the feed listed no Forgejo repo: a page without them, not a retirement
  assert_equal "$(jq -c '.repos | [has("github:o/retired"), has("forgejo:o/fj")]' "$XDG_STATE_HOME/ci/sync.json")" '[false,true]'
  before=$(jq -c '.repos | keys' "$XDG_STATE_HOME/ci/sync.json")
  echo '[]' > "$KD/repos"
  run "$SUBJECT"
  assert_equal "$(jq -c '.repos | keys' "$XDG_STATE_HOME/ci/sync.json")" "$before"
}

@test "prs --checks: each PR's CI on its head from the run ledger, red job ids only once every run finished" {
  prs_page o/game "$(gh_pr 9 open null a)" "$(gh_pr 8 open null b)" "$(gh_pr 7 open null c)" "$(gh_pr 6 open null d)"
  "$SUBJECT"
  row() { jq -nc --argjson id "$1" --arg sha "$2" --arg s "$3" --arg c "$4" --arg p "$5" '{forge: "github", repo: "o/game", id: $id, attempt: 1,
    sha: $sha, status: $s, conclusion: (if $c == "" then null else $c end), path: $p, event: "pull_request", created_at: "2025-11-06T11:0\($id):00Z"}'; }
  { row 1 h9 completed failure a.yml; row 2 h9 in_progress '' b.yml
    row 3 h8 completed failure a.yml; row 4 h8 completed success b.yml
    row 5 h7 completed failure a.yml; row 6 h7 completed success a.yml; } >> "$LEDGER"
  { jq -nc '{forge: "github", repo: "o/game", run_id: 3, attempt: 1, jobs: [{id: 55, conclusion: "failure"}, {id: 56, conclusion: "success"}]}'
    jq -nc '{forge: "github", repo: "o/game", run_id: 1, attempt: 1, jobs: [{id: 11, conclusion: "failure"}]}'; } >> "$JOBS"
  run "$SUBJECT" prs o/game --checks
  assert_success
  assert_equal "$(jq -c 'map([.number, .ci, .red])' <<<"$output")" '[[9,"PENDING","-"],[8,"FAIL","55"],[7,"PASS","-"],[6,"NONE","-"]]'
}

@test "PR store: a stored OPEN PR that reads MERGED wakes a fleet-dispatch kick once; a cold read or an unchanged PR wakes nothing (ar-5872)" {
  local wake="$HOME/.agent/dispatch/.wake"
  prs_page o/game "$(gh_pr 7 open null feat-x)" "$(gh_pr 6 closed 2025-11-06T05:00:00Z old)"
  run "$SUBJECT"
  assert_success
  [ ! -e "$wake" ] || fail "a cold read woke dispatch: $(cat "$wake")"
  run "$SUBJECT"
  [ ! -e "$wake" ] || fail "an unchanged page woke dispatch: $(cat "$wake")"
  prs_page o/game "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x)" "$(gh_pr 6 closed 2025-11-06T05:00:00Z old)"
  run "$SUBJECT"
  assert_success
  run cat "$wake"
  assert_output --regexp '^[0-9]+ pr-event o/game #7 merged$'
  rm "$wake"
  run "$SUBJECT"
  [ ! -e "$wake" ] || fail "the merged PR woke dispatch again: $(cat "$wake")"
}

@test "PR store: a run that finishes red on an open PR's head wakes a fleet-dispatch kick once; a pending or passed run wakes nothing (ar-5872)" {
  local wake="$HOME/.agent/dispatch/.wake"
  game_files
  prs_page o/game "$(gh_pr 9 open null feat-y 'pr 9' '' abc)"
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:30:00Z in_progress null 1 pull_request 9)" | page1
  run "$SUBJECT"
  [ ! -e "$wake" ] || fail "a pending run woke dispatch: $(cat "$wake")"
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed failure 1 pull_request 9)" | page1
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  run cat "$wake"
  assert_output --regexp '^[0-9]+ pr-event o/game #9 red$'
  rm "$wake"
  SCHEDULES_NOW=1762431600 run "$SUBJECT"
  [ ! -e "$wake" ] || fail "the same red woke dispatch again: $(cat "$wake")"
  # The negative control: a rerun attempt that passes leaves the head green, and wakes nothing.
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed failure 1 pull_request 9)" \
       "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:40:00Z completed success 2 pull_request 9)" | page1
  echo '{"jobs":[]}' | serve 'repos/o/game/actions/runs/41/attempts/2/jobs?per_page=100'
  SCHEDULES_NOW=1762432200 run "$SUBJECT"
  [ ! -e "$wake" ] || fail "a green rerun woke dispatch: $(cat "$wake")"
}

@test "PR store: a red head the run ledger never saw running (a cold or rebuilt ledger) wakes nothing (ar-5872)" {
  local wake="$HOME/.agent/dispatch/.wake"
  game_files
  prs_page o/game "$(gh_pr 9 open null feat-y 'pr 9' '' abc)"
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed failure 1 pull_request 9)" | page1
  run "$SUBJECT"
  [ ! -e "$wake" ] || fail "a red the ledger never saw running woke dispatch: $(cat "$wake")"
}

@test "sync-prs: refreshes the named repo now; 3 for one the list does not sync; a failed read keeps the last rows" {
  prs_page o/game "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x)"
  run "$SUBJECT" sync-prs o/game
  assert_failure 1  # no feed has named the list yet
  assert_output --partial 'no repo list'
  mkdir -p "$XDG_STATE_HOME/ci"; echo '{"exporter":{"repos":["o/game","o/empty"]}}' > "$XDG_STATE_HOME/ci/sync.json"
  run "$SUBJECT" sync-prs o/game
  assert_success
  run "$SUBJECT" prs o/game
  assert_equal "$(jq -c 'map(.number)' <<<"$output")" '[7]'
  [ ! -e "$LEDGER" ]  # only the PR store, not a whole pass
  run "$SUBJECT" sync-prs o/nope
  assert_failure 3
  assert_output --partial 'o/nope not in the repo list'
  echo 'HTTP 502' > "$GHD/fail-o_game"
  run "$SUBJECT" sync-prs o/game
  assert_failure 1
  run jq -r '.repos["o/game"].error' "$PRS/sync.json"
  assert_output --partial 'HTTP 502'
  run "$SUBJECT" prs o/game
  assert_success
  assert_equal "$(jq -c 'map(.number)' <<<"$output")" '[7]'
  rm "$GHD/fail-o_game"; mkdir -p "$PRS"
  run timeout 30 flock "$PRS/.lock" "$SUBJECT" sync-prs o/game  # a pass holds the store: agent-land never waits on it
  assert_failure 1
  assert_output 'o/game: a pass holds the PR store'
}

@test "sync-prs runs on a python without PyYAML; only a pass that reads workflow files needs it (tr-469)" {
  # A yaml package first on PYTHONPATH that fails as a missing PyYAML does (the mac-mini's python).
  mkdir -p "$SANDBOX/noyaml/yaml"
  echo "raise ModuleNotFoundError(\"No module named 'yaml'\", name='yaml')" > "$SANDBOX/noyaml/yaml/__init__.py"
  mkdir -p "$XDG_STATE_HOME/ci"; echo '{"exporter":{"repos":["o/game"]}}' > "$XDG_STATE_HOME/ci/sync.json"
  prs_page o/game "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x)"
  PYTHONPATH="$SANDBOX/noyaml" run "$SUBJECT" sync-prs o/game
  assert_success
  run "$SUBJECT" prs o/game
  assert_equal "$(jq -c 'map(.number)' <<<"$output")" '[7]'
  # NEGATIVE CONTROL: the shim really hides PyYAML, so a pass that parses a workflow file fails on it.
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  PYTHONPATH="$SANDBOX/noyaml" run "$SUBJECT"
  assert_failure
  assert_output --partial "No module named 'yaml'"
  # With PyYAML, an unparseable file is unscheduled, not a failed pass.
  serve 'repos/o/game/contents/.github/workflows?ref=main' <<'EOF'
[{"name":"test.yml","path":".github/workflows/test.yml","sha":"s1","type":"file"},
 {"name":"broken.yml","path":".github/workflows/broken.yml","sha":"s4","type":"file"}]
EOF
  blob o/game s4 'on: {schedule: [unclosed'
  run "$SUBJECT"
  assert_success
  run jq -c '[(.repos[0].workflows | map(.path)), (.repos[0].unscheduled | keys)]' "$STATE"
  assert_output '[[".github/workflows/test.yml"],[".github/workflows/broken.yml"]]'
}

@test "sync-prs: a lagging page's row updated before the stored one, or one read earlier in the pass, is dropped, so a merged PR never reads OPEN again (ar-3413)" {
  # NEGATIVE CONTROL: without newest_prs in sync_prs, #7's OPEN row from the lagging page is appended
  # after its MERGED row, `prs` reads it OPEN, and no later window re-reads a PR nothing updates;
  # #9, read twice in one pass (pages shift as they are read), keeps its older OPEN copy.
  mkdir -p "$XDG_STATE_HOME/ci"; echo '{"exporter":{"repos":["o/game"]}}' > "$XDG_STATE_HOME/ci/sync.json"
  prs_page o/game "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x)"
  run "$SUBJECT" sync-prs o/game
  assert_success
  printf '[%s,%s,%s,%s]' "$(gh_pr 9 closed 2025-11-06T09:00:00Z feat-z)" "$(gh_pr 8 open null feat-y)" \
    "$(gh_pr 7 open null feat-x '' '' old7 | jq -c '.updated_at = "2025-11-06T06:30:00Z"')" \
    "$(gh_pr 9 open null feat-z '' '' old9 | jq -c '.updated_at = "2025-11-06T08:30:00Z"')" | serve "$(pulls o/game 1)"
  run "$SUBJECT" sync-prs o/game
  assert_success
  assert_output --partial 'o/game: #7 read at 2025-11-06T06:30:00Z, older than 2025-11-06T07:00:00Z: dropped'
  run "$SUBJECT" prs o/game
  assert_success
  assert_equal "$(jq -c 'map([.number, .state, .head_sha])' <<<"$output")" '[[9,"MERGED","h9"],[8,"OPEN","h8"],[7,"MERGED","h7"]]'
  run wc -l < "$PRS/o__game.jsonl"
  assert_output 3
}

@test "PR store: an older OPEN row a store-sync merge put after the MERGED one never wins, and the next sync rewrites the file (ar-5949)" {
  # NEGATIVE CONTROL: with read_ledger keeping each PR's last line, `prs` reads #7 OPEN; and with no
  # rewrite, the unchanged page appends nothing, so the file keeps the OPEN line last (dotfiles#3387).
  mkdir -p "$XDG_STATE_HOME/ci"; echo '{"exporter":{"repos":["o/game"]}}' > "$XDG_STATE_HOME/ci/sync.json"
  prs_page o/game "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x)"
  run "$SUBJECT" sync-prs o/game
  assert_success
  # the union merge appends a peer's rows, read before the merge, after ours
  gh_pr 7 open null feat-x | jq -c '{forge: "github", repo: "o/game", number, state: "OPEN", updated_at: "2025-11-06T06:30:00Z"}' >> "$PRS/o__game.jsonl"
  # and an OPEN copy of the MERGED row's own time (Forgejo's CLOSED on a 404 keeps the OPEN row's time)
  gh_pr 7 open null feat-x | jq -c '{forge: "github", repo: "o/game", number, state: "OPEN", updated_at: "2025-11-06T07:00:00Z"}' >> "$PRS/o__game.jsonl"
  run "$SUBJECT" prs o/game
  assert_success
  assert_equal "$(jq -c 'map([.number, .state])' <<<"$output")" '[[7,"MERGED"]]'
  run "$SUBJECT" sync-prs o/game
  assert_success
  assert_output --partial 'o/game: #7: an older row after the newest (a store-sync merge): rewritten'
  run jq -sc 'map([.number, .state])' "$PRS/o__game.jsonl"
  assert_output '[[7,"MERGED"]]'
  run "$SUBJECT" sync-prs o/game
  refute_output --partial 'rewritten'
}

@test "sync-prs --wait waits out a pass that holds the store, and refreshes it once the pass lets go" {
  # NEGATIVE CONTROL: with wait=False here, as agent-land's sync-prs runs, this fails at once with
  # "a pass holds the PR store", and a boot catch-up of fleet-bench review reads a stale store.
  command -v inotifywait >/dev/null || skip "inotify-tools not installed"
  prs_page o/game "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x)"
  mkdir -p "$XDG_STATE_HOME/ci" "$PRS"; echo '{"exporter":{"repos":["o/game"]}}' > "$XDG_STATE_HOME/ci/sync.json"
  local f=$BATS_TEST_TMPDIR
  mkfifo "$f/held" "$f/go" "$f/watch"
  # the pass: it takes the lock, says so, and lets go on "go"
  flock "$PRS/.lock" sh -c 'echo > "$1"; read _ < "$2"' _ "$f/held" "$f/go" 3>&- &
  read -r _ < "$f/held"
  # a watch on the lock file, armed before sync-prs starts, sees sync-prs open it to take the lock
  inotifywait -e open "$PRS/.lock" 2> "$f/watch" > /dev/null 3>&- & watcher=$!
  exec 5< "$f/watch"; read -r _ <&5; read -r _ <&5   # "Setting up watches." "Watches established."
  "$SUBJECT" sync-prs --wait o/game > "$f/out" 2>&1 3>&- & pid=$!
  wait "$watcher"
  echo > "$f/go"
  local rc=0; wait "$pid" || rc=$?
  assert_equal "$rc:$(cat "$f/out")" '0:'
  run "$SUBJECT" prs o/game
  assert_success
  assert_equal "$(jq -c 'map(.number)' <<<"$output")" '[7]'
  run "$SUBJECT" sync-prs --wait
  assert_failure 2
}

@test "sync-prs: GitHub names are case-blind, so a list that changed a repo's case keeps its store file and name" {
  # NEGATIVE CONTROL: keyed by the list's casing, this wrote a second store, o__game.jsonl, beside the old one.
  prs_page o/game "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x)"
  mkdir -p "$PRS" "$XDG_STATE_HOME/ci"
  echo '{"exporter":{"repos":["o/game"]}}' > "$XDG_STATE_HOME/ci/sync.json"
  echo '{"forge":"github","repo":"O/Game","number":6,"state":"MERGED"}' > "$PRS/O__Game.jsonl"
  echo '{"repos":{"O/Game":{"synced_at":"2025-11-06T09:00:00Z"}}}' > "$PRS/sync.json"
  run "$SUBJECT" sync-prs o/game
  assert_success
  [ ! -e "$PRS/o__game.jsonl" ]
  run jq -sc 'map([.repo, .number])' "$PRS/O__Game.jsonl"
  assert_output '[["O/Game",6],["O/Game",7]]'
  run jq -c '.repos | keys' "$PRS/sync.json"
  assert_output '["O/Game"]'
}

@test "a pass keys sync.json case-blind, so a list that respelled a repo leaves no stale twin for runs to read" {
  # NEGATIVE CONTROL: keyed by the list's casing, the pass wrote github:o/game beside the old
  # github:O/Game, and runs read the stale one first: "not yet past".
  mkdir -p "$XDG_STATE_HOME/ci"; : > "$LEDGER"
  echo '{"repos":{"github:O/Game":{"synced_at":"2025-11-05T09:00:00Z"},"github:o/game":{"synced_at":"2025-11-06T11:59:00Z"}}}' > "$XDG_STATE_HOME/ci/sync.json"
  run "$SUBJECT" runs o/game --until 2025-11-06T11:00:00Z
  assert_success  # before any pass, runs reads the newest twin
  game_files
  runs "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)" | page1
  mkdir -p "$XDG_STATE_HOME/ci"; : > "$LEDGER"
  echo '{"repos":{"github:O/Game":{"synced_at":"2025-11-05T09:00:00Z","error":null}}}' > "$XDG_STATE_HOME/ci/sync.json"
  run "$SUBJECT"
  assert_success
  run jq -c '.repos | keys' "$XDG_STATE_HOME/ci/sync.json"
  assert_output '["github:o/empty","github:o/game"]'
  run "$SUBJECT" runs o/game --until 2025-11-06T11:00:00Z
  assert_success
}

@test "prs-only: a tracker with prsOnly feeds the PR store and sync-prs, never its runs, schedules or state" {
  # o/game is a CI repo, which reads its PRs already
  jq '.trackers.work = {github: "o/work", prsOnly: true} | .trackers.game.prsOnly = true' "$PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP"
  prs_page o/work "$(gh_pr 4 closed 2025-11-06T10:00:00Z feat-w)"
  : > "$GHD/calls"
  run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs o/work
  assert_success
  assert_equal "$(jq -c 'map(.number)' <<<"$output")" '[4]'
  run grep -c 'o/game/pulls' "$GHD/calls"
  assert_output 1
  run grep -v -e '/pulls?' -e 'o/game' -e 'o/empty' "$GHD/calls"
  assert_failure  # o/work: no runs, workflows or quarantine read
  run jq -c '[.repos[].repo]' "$STATE"
  assert_output '["o/game","o/empty"]'
  run "$SUBJECT" runs o/work
  assert_failure 3
  run "$SUBJECT" sync-prs o/work
  assert_success
}

# logzip <run id> <line>...: the run's log zip, one job file per line, as actions/runs/<id>/logs
logzip() {
  local id="$1"; shift
  python3 -c 'import sys,zipfile
with zipfile.ZipFile(sys.argv[1], "w") as z:
    for i, l in enumerate(sys.argv[2:]): z.writestr(f"{i}_job.txt", f"2026-11-11T09:59:18.1Z Run x\n2026-11-11T09:59:18.2Z   {l}\n")' \
    "$GHD/$(key "repos/o/game/actions/runs/$id/logs")" "$@"
}

@test "run-tags: a finished dispatched release run's log names its tag or upload, appended once; the ledger is untouched" {
  mkdir -p "$(dirname "$LEDGER")"
  rt() { printf '{"forge":"github","repo":"o/game","id":%s,"attempt":1,"workflow":"%s","path":".github/workflows/%s","event":"%s","status":"%s"}\n' "$@" >> "$LEDGER"; }
  rt 1 "Release builds" release.yml workflow_dispatch completed
  rt 2 Steam steam.yml workflow_dispatch completed
  rt 3 "Release builds of v1-b" release.yml workflow_dispatch completed
  rt 4 "Release builds" release.yml push completed
  rt 5 "Release builds" release.yml workflow_dispatch in_progress
  rt 6 Tests test.yml workflow_dispatch completed
  rt 7 "Release builds" release.yml workflow_dispatch completed
  rt 8 "Release builds" release.yml workflow_dispatch completed
  rt 9 "Release builds" release.yml workflow_dispatch completed
  logzip 1 "TAG: v1-a" "TAG: v1-a"
  logzip 2 "RUN_ID: 1"
  logzip 8 "TAG: v1-a" "TAG: v1-c"
  # a release run that uploads its own build: its own RUN_ID names nothing, the Steam input names the tag
  logzip 9 "RUN_ID: 9" "tag: v1-d"
  before="$(md5sum < "$LEDGER")"
  run "$SUBJECT" run-tags o/game .github/workflows/release.yml .github/workflows/steam.yml
  assert_failure 1
  assert_output --partial '7: log not read'
  assert_output --partial '8: the log names no tag'
  run jq -sc 'map([.id, .tag, .of])' "$XDG_STATE_HOME/ci/run-tags.jsonl"
  assert_output '[[1,"v1-a",null],[2,null,1],[8,null,null],[9,"v1-d",null]]'
  run grep -c '/logs$' "$GHD/calls"
  assert_output 5
  # a second call asks only the log it could not read, and the ledger was never rewritten
  run "$SUBJECT" run-tags o/game .github/workflows/release.yml .github/workflows/steam.yml
  run grep -c '/logs$' "$GHD/calls"
  assert_output 6
  run jq -sc 'length' "$XDG_STATE_HOME/ci/run-tags.jsonl"
  assert_output 4
  [ "$(md5sum < "$LEDGER")" = "$before" ]
  run "$SUBJECT" run-tags o/game
  assert_failure 2
}

@test "the service unit sends stderr to the journal, so a failed pass names its repo" {
  # StandardOutput=null alone leaves StandardError=inherit: every "schedules-sync: <repo>: <why>"
  # line is dropped, and the watch's journalctl action shows only "status=1/FAILURE".
  run grep -c '^StandardError=journal$' "$REPO_ROOT/.config/systemd/user/schedules-sync.service"
  assert_output 1
}

# ---- run classes (ar-6126) ----

# rules <toml>: the rule file a pass reads, in place of the repo's own
rules() { printf '%s\n' "$1" > "$SANDBOX/classes.toml"; export SCHEDULES_RUN_CLASSES="$SANDBOX/classes.toml"; }
RULES='classes = ["gate", "full", "maintenance", "checks"]
[[rule]]
class = "gate"
event = "pull_request"
file = "checks.yml"
[[rule]]
class = "maintenance"
event = "schedule"
[[rule]]
class = "checks"
repo = "o/fj"'
# one pass over a PR run and a scheduled run of o/game, the scheduled one with a job record
class_pass() {
  game_files
  feed 0 e1 1 false "$(frec 30 1 true 2025-11-06T10:01:00Z "$JOB")" \
    "$(gh_run 31 .github/workflows/checks.yml 2025-11-06T11:30:00Z in_progress null 1 pull_request 7)" \
    "$(gh_run 30 .github/workflows/test.yml 2025-11-06T10:01:00Z completed failure)"
}

@test "class: every run row and job record carries its run's class, the first rule that matches" {
  rules "$RULES"
  class_pass
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.id, .class])' "$LEDGER"
  assert_output '[[31,"gate"],[30,"maintenance"]]'
  run jq -sc 'map([.run_id, .class])' "$JOBS"
  assert_output '[[30,"maintenance"]]'
}

@test "class: a Forgejo run is classed by the same rules" {
  rules "$RULES"
  fj_list o/fj
  fj_page "$(fj_task 9 5 success 2025-11-06T11:50:00Z)" | fj_serve 1
  fj_run 5 2025-11-06T11:51:00Z
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.forge, .id, .class])' "$LEDGER"
  assert_output '[["forgejo",5,"checks"]]'
}

@test "class: a run no rule names is unclassed, and removing the rule that named one unclasses it (negative control)" {
  rules "$RULES"
  class_pass
  run "$SUBJECT"
  assert_success
  rules 'classes = ["gate"]
[[rule]]
class = "gate"
event = "pull_request"
file = "checks.yml"'
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run jq -sc 'map([.id, .class]) | sort' "$LEDGER"
  assert_output '[[30,"unclassed"],[31,"gate"]]'
  run jq -sc 'map([.run_id, .class])' "$JOBS"
  assert_output '[[30,"unclassed"]]'
}

@test "class: an edit to a rule reclassifies the rows already on disk, rewriting each file once" {
  rules "$RULES"
  class_pass
  run "$SUBJECT"
  assert_success
  rules "${RULES//maintenance/full}"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run jq -sc 'map([.id, .class]) | sort' "$LEDGER"
  assert_output '[[30,"full"],[31,"gate"]]'
  run jq -sc 'map([.run_id, .class])' "$JOBS"
  assert_output '[[30,"full"]]'
  run jq -sc 'length' "$LEDGER"
  assert_output 2
}

@test "class: a ledger written before class existed is backfilled by the next pass" {
  rules "$RULES"
  mkdir -p "$(dirname "$LEDGER")"
  echo '{"forge":"github","repo":"o/game","id":5,"attempt":1,"workflow":"T","path":".github/workflows/checks.yml","event":"pull_request","status":"completed","conclusion":"success","created_at":"2025-11-06T09:00:00Z"}' > "$LEDGER"
  echo '{"forge":"github","repo":"o/game","run_id":5,"attempt":1,"created_at":"2025-11-06T09:00:00Z","source":"github","complete":true,"fetched_at":"2025-11-06T09:30:00Z","jobs":[]}' > "$JOBS"
  game_files
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.id, .class])' "$LEDGER"
  assert_output --partial '[5,"gate"]'
  run jq -sc 'map([.run_id, .class])' "$JOBS"
  assert_output --partial '[5,"gate"]'
}

@test "class: an unknown class, an unknown key or a rule with no match key is exit 2 naming the rule, and no row is written" {
  for bad in 'classes = ["gate"]
[[rule]]
class = "gates"
event = "push"' 'classes = ["gate"]
[[rule]]
class = "gate"
evnt = "push"' 'classes = ["gate"]
[[rule]]
class = "gate"'; do
    rules "$bad"
    class_pass
    run "$SUBJECT"
    assert_failure 2
    assert_output --partial 'class rules'
    assert_output --partial 'rule 1'
    [ ! -e "$LEDGER" ]
  done
  rm -f "$SANDBOX/classes.toml"
  run "$SUBJECT"
  assert_failure 2
}

@test "class: the repo's own rule file puts a PR gate run, a release, a schedule, a push and an unnamed dispatch each in its class" {
  run python3 -I - "$SUBJECT" <<'PY'
import importlib.machinery, importlib.util, sys
l = importlib.machinery.SourceFileLoader("ss", sys.argv[1])
m = importlib.util.module_from_spec(importlib.util.spec_from_loader("ss", l)); l.exec_module(m)
row = lambda repo, path, event, name="x": {"repo": repo, "path": path, "event": event, "workflow": name}
for want, r in [
    ("gate", row("o/dot", ".github/workflows/tests.yml", "pull_request")),
    ("gate", row("o/fj", "checks.yaml", "pull_request")),
    ("gate", row("o/game", ".github/workflows/test.yml", "workflow_dispatch", "Tests (affected, frame 250 ms)")),
    ("full", row("o/game", ".github/workflows/test.yml", "workflow_dispatch", "Tests (all)")),
    ("release", row("o/game", ".github/workflows/release.yml", "workflow_dispatch", "Release builds of v0.5.4")),
    ("maintenance", row("o/other", ".github/workflows/release-drift.yml", "schedule")),
    ("checks", row("o/dot", ".github/workflows/tests.yml", "push")),
    ("unclassed", row("o/dot", ".github/workflows/tests.yml", "workflow_dispatch")),
]:
    got = m.run_classes().of(r)
    assert got == want, (r, got, want)
print("ok")
PY
  assert_success
  assert_output ok
}

@test "class: a job record whose run left the run ledger keeps the class the archive holds, else is unclassed" {
  run python3 -I - "$REPO_ROOT/.local/lib/ci-run-classes.py" "$REPO_ROOT/.config/ci/run-classes.toml" <<'PY'
import importlib.util, sys
spec = importlib.util.spec_from_file_location("c", sys.argv[1]); m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
key = lambda r: (r["forge"], r["repo"].lower(), r["run_id"], r["attempt"])
job = lambda i: {"forge": "github", "repo": "o/r", "run_id": i, "attempt": 1}
kept = {key(job(1)): {"class": "release"}}
got = m.RunClasses(sys.argv[2]).stamp_jobs([job(1), job(2), job(3)], [{**job(3), "id": 3, "class": "gate"}], key, kept)
assert [r["class"] for r in got] == ["release", "unclassed", "gate"], got
print("ok")
PY
  assert_success
  assert_output ok
}

KINDS='[rate]
home = 0.002
hosted-linux = 0.008
[[kind]]
kind = "home"
label = "self-hosted"
[[kind]]
kind = "hosted-linux"
label = "ubuntu-*"'

@test "class: a job record prices each job, its minutes rounded up, and a rate edit reprices the rows on disk (negative control)" {
  rules "$RULES
$KINDS"
  class_pass
  run "$SUBJECT"
  assert_success
  run jq -c '.jobs[] | [.kind, .billed_min, .cost_usd]' "$JOBS"
  assert_output '["home",28,0.056]'
  rules "${RULES}
${KINDS/0.002/0.01}"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run jq -c '.jobs[] | [.kind, .billed_min, .cost_usd]' "$JOBS"
  assert_output '["home",28,0.28]'
  rules "$RULES"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run jq -c '.jobs[] | [.kind, .cost_usd]' "$JOBS"
  assert_output '["unknown",null]'
}

@test "class: kind and cost of a hosted job, a skipped one, one with no end, a Forgejo one and one no rule names" {
  run python3 -I - "$REPO_ROOT/.local/lib/ci-run-classes.py" "$REPO_ROOT/.config/ci/run-classes.toml" <<'PY'
import importlib.util, sys
spec = importlib.util.spec_from_file_location("c", sys.argv[1]); m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
def job(labels, start="2025-11-06T10:00:00Z", end="2025-11-06T10:01:01Z"):
    return {"labels": labels, "started_at": start, "completed_at": end}
rec = lambda forge, *jobs: {"forge": forge, "jobs": list(jobs)}
c = m.RunClasses(sys.argv[2])
cases = [
    ("github", job(["ubuntu-24.04"]), ("hosted-linux", 2, 0.016)),
    ("github", job(["windows-latest"]), ("hosted-windows", 2, 0.032)),
    ("github", job(["macos-14"]), ("hosted-macos", 2, 0.16)),
    ("github", job(["self-hosted", "linux", "light"]), ("home", 2, 0)),
    ("github", job(["unity", "unity-gate"]), ("home", 2, 0)),
    ("github", {**job(["ubuntu-24.04"], start=None, end=None), "conclusion": "skipped"}, ("hosted-linux", 0, 0)),
    ("github", job(["ubuntu-24.04"], start=None, end=None), ("hosted-linux", None, None)),
    ("github", job(["ubuntu-24.04"], start="garbage"), ("hosted-linux", None, None)),
    ("github", job(["ubuntu-24.04"], start="2025-11-06T10:00:00"), ("hosted-linux", None, None)),
    ("github", job(["ubuntu-24.04"], end=None), ("hosted-linux", None, None)),
    ("forgejo", job([], end=None), ("forgejo", None, None)),
    ("github", job(["some-other"]), ("unknown", 2, None)),
]
for forge, j, want in cases:
    r = rec(forge, j)
    c.price(r)
    got = (r["jobs"][0]["kind"], r["jobs"][0]["billed_min"], r["jobs"][0]["cost_usd"])
    assert got == want, (j, got, want)
print("ok")
PY
  assert_success
  assert_output ok
}

@test "cost: a run row carries the minutes and dollars of its complete job record, null while it is not; a rate edit reprices it (negative control)" {
  rules "$RULES
$KINDS"
  class_pass
  run "$SUBJECT"
  assert_success
  run jq -sc 'sort_by(.id) | map([.id, .cost_min, .cost_usd])' "$LEDGER"
  assert_output '[[30,28,0.056],[31,null,null]]'
  local rows; rows=$(wc -l < "$LEDGER")
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  [ "$(wc -l < "$LEDGER")" = "$rows" ]  # a second pass over the same facts appends no row
  rules "${RULES}
${KINDS/0.002/0.01}"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run jq -sc 'sort_by(.id) | map([.id, .cost_min, .cost_usd])' "$LEDGER"
  assert_output '[[30,28,0.28],[31,null,null]]'
  rules "$RULES"  # no kind rule: the job is unpriced, so its run's minutes stay and its dollars go
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run jq -sc 'sort_by(.id) | map([.id, .cost_min, .cost_usd])' "$LEDGER"
  assert_output '[[30,28,null],[31,null,null]]'
}

@test "cost: a run sums its jobs, and is null unless it completed with a whole job record and every job priced" {
  run python3 -I - "$REPO_ROOT/.local/lib/ci-run-classes.py" "$REPO_ROOT/.config/ci/run-classes.toml" <<'PY'
import importlib.util, sys
spec = importlib.util.spec_from_file_location("c", sys.argv[1]); m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
c = m.RunClasses(sys.argv[2])
key = lambda r: (r["forge"], r["repo"], r["run_id"], r["attempt"])
def job(labels, end="2025-11-06T10:02:30Z"):
    return {"labels": labels, "started_at": "2025-11-06T10:00:00Z", "completed_at": end}
def rec(*jobs, complete=True):
    r = {"forge": "github", "repo": "o/r", "run_id": 1, "attempt": 1, "complete": complete, "jobs": list(jobs)}
    c.price(r)
    return r
run = {"forge": "github", "repo": "o/r", "id": 1, "attempt": 1, "status": "completed"}
two = rec(job(["ubuntu-24.04"]), job(["ubuntu-24.04"], end="2025-11-06T10:00:10Z"), job(["self-hosted"]))
assert c.cost(run, two) == {"cost_min": 7, "cost_usd": 0.032}, c.cost(run, two)
assert c.cost(run, rec(job(["ubuntu-24.04"], end=None))) == {"cost_min": None, "cost_usd": None}
assert c.cost(run, rec(job(["some-other"]))) == {"cost_min": 3, "cost_usd": None}
assert c.cost(run, rec(job(["ubuntu-24.04"]), complete=False)) == {"cost_min": None, "cost_usd": None}
assert c.cost(run, None) == {"cost_min": None, "cost_usd": None}
assert c.cost({**run, "status": "in_progress"}, two) == {"cost_min": None, "cost_usd": None}
assert c.cost(run, rec()) == {"cost_min": None, "cost_usd": None}  # a complete record with no jobs is no answer
# price_runs returns a row only when its cost changes: one with no cost keys yet, then none once it has them
got = c.price_runs([run], {key(two): two}, key)
assert got == [{**run, "cost_min": 7, "cost_usd": 0.032}], got
assert c.price_runs(got, {key(two): two}, key) == []
assert c.price_runs(got, {}, key) == [{**run, "cost_min": None, "cost_usd": None}]
print("ok")
PY
  assert_success
  assert_output ok
}

@test "class: a kind with no rate, or a rate for no kind, is exit 2 naming it" {
  for bad in "$KINDS
[[kind]]
kind = \"hosted-arm\"
label = \"x\"" "${KINDS/hosted-linux = 0.008/hosted-linx = 0.008}"; do
    rules "$RULES
$bad"
    class_pass
    run "$SUBJECT"
    assert_failure 2
    assert_output --partial 'class rules'
    [ ! -e "$LEDGER" ]
  done
}
