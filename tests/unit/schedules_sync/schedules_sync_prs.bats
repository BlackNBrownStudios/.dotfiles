#!/usr/bin/env bats
# schedules-sync, the PR store and run classes: PR rows, sync-prs, prs-only, run-tags, class and cost.
# One of the tests/unit/schedules_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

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

# logzip <run id> <line>...: the run's log zip, one job file per line, as actions/runs/<id>/logs
logzip() {
  local id="$1"; shift
  python3 -c 'import sys,zipfile
with zipfile.ZipFile(sys.argv[1], "w") as z:
    for i, l in enumerate(sys.argv[2:]): z.writestr(f"{i}_job.txt", f"2026-11-11T09:59:18.1Z Run x\n2026-11-11T09:59:18.2Z   {l}\n")' \
    "$GHD/$(key "repos/o/game/actions/runs/$id/logs")" "$@"
}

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

KINDS='[rate]
home = 0.002
hosted-linux = 0.008
[[kind]]
kind = "home"
label = "self-hosted"
[[kind]]
kind = "hosted-linux"
label = "ubuntu-*"'

@test "PR store: a pass writes one row per PR with its merge, links, items and revert; an unchanged first page is a 304 that writes nothing; an older row shape reads it all again" {
  prs_page o/game "$(gh_pr 8 closed 2025-11-06T11:00:00Z revert-x 'Revert "feat: x"' $'Reverts #7\n\nThis reverts commit abcdef1.')" \
    "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x 'feat: x' $'https://claude.ai/code/session_abc\nItem: ar-1\nItem: ar-0\nItem: ar-1\nTask: ar-1' | jq -c '.labels = [{name: "release"}]')" \
    "$(gh_pr 5 closed null dead-end)"
  run "$SUBJECT"
  assert_success
  run jq -sc 'map([.forge, .repo, .number, .branch, .base, .state, .merged_at, .merge_sha, .author, .links, .items, .revert, .labels])' "$PRS/o__game.jsonl"
  assert_output '[["github","o/game",8,"revert-x","main","MERGED","2025-11-06T11:00:00Z","m8","alice",[],[],{"title":"feat: x","prs":[7],"shas":["abcdef1"]},[]],["github","o/game",7,"feat-x","main","MERGED","2025-11-06T10:00:00Z","m7","alice",["session_abc"],["ar-1","ar-0"],null,["release"]],["github","o/game",5,"dead-end","main","CLOSED",null,null,"alice",[],[],null,[]]]'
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

@test "PR store: an open PR in GitHub's merge queue reads merge_queue true; a failed queue read keeps the last answer until STALE and the sync OK; no open PR asks nothing (ar-9157)" {
  prs_page o/game "$(gh_pr 8 open null feat-a)" "$(gh_pr 7 open null feat-b)" "$(gh_pr 5 closed 2025-11-06T05:00:00Z feat-c)"
  echo '{"data":{"repository":{"mergeQueue":{"url":"https://github.com/o/game/queue/main","entries":{"nodes":[{"position":2,"state":"UNMERGEABLE","enqueuedAt":"2025-11-06T11:50:00Z","estimatedTimeToMerge":810,"pullRequest":{"number":5,"title":"five","url":"https://github.com/o/game/pull/5"}},{"position":1,"state":"AWAITING_CHECKS","enqueuedAt":"2025-11-06T11:40:00Z","estimatedTimeToMerge":641,"pullRequest":{"number":8,"title":"eight","url":"https://github.com/o/game/pull/8"}}]}}}}}' > "$GHD/graphql-o_game"
  run "$SUBJECT"
  assert_success
  # kept in merge order, not by number, with what the Flow tab draws
  run jq -c '.repos["o/game"] | [.merge_queue_url, .merge_queue_entries[0], (.merge_queue_entries[1] | [.number, .state])]' "$PRS/sync.json"
  assert_output '["https://github.com/o/game/queue/main",{"number":8,"title":"eight","url":"https://github.com/o/game/pull/8","position":1,"state":"AWAITING_CHECKS","enqueued_at":"2025-11-06T11:40:00Z","eta_s":641},[5,"UNMERGEABLE"]]'
  run "$SUBJECT" prs o/game
  assert_success
  assert_equal "$(jq -c 'map([.number, .merge_queue])' <<<"$output")" '[[8,true],[7,null],[5,null]]'
  run grep -c '^graphql o/game$' "$GHD/calls"
  assert_output 1
  # a failed read keeps the last answer, so one bad call does not flip a queued PR to STALLED
  touch "$GHD/graphql-o_game.fail"
  run "$SUBJECT" sync-prs o/game
  assert_success
  run jq -c '.repos["o/game"] | [(.merge_queue_entries | map(.number)), .error]' "$PRS/sync.json"
  assert_output '[[8,5],null]'
  run "$SUBJECT" prs o/game
  assert_equal "$(jq -c 'map(.merge_queue)' <<<"$output")" '[true,null,null]'
  # negative control: an answer past STALE reads as no queue
  jq '.repos["o/game"].merge_queue_at = "2020-01-01T00:00:00Z"' "$PRS/sync.json" > "$PRS/sync.tmp" && mv "$PRS/sync.tmp" "$PRS/sync.json"
  run "$SUBJECT" prs o/game
  assert_equal "$(jq -c 'map(.merge_queue)' <<<"$output")" '[null,null,null]'
  # a GraphQL answer with errors names their cause, not "no output"
  rm "$GHD/graphql-o_game.fail"
  echo '{"data":null,"errors":[{"type":"FORBIDDEN","message":"Resource not accessible by integration"}]}' > "$GHD/graphql-o_game"
  run "$SUBJECT" sync-prs o/game
  assert_success
  assert_output --partial 'merge queue of o/game'
  assert_output --partial 'Resource not accessible by integration'
  # a repo with no merge queue keeps none of its keys, so no reader takes it for an empty queue
  echo '{"data":{"repository":{"mergeQueue":null}}}' > "$GHD/graphql-o_game"
  run "$SUBJECT" sync-prs o/game
  assert_success
  run jq -c '.repos["o/game"] | with_entries(select(.key | startswith("merge_queue")))' "$PRS/sync.json"
  assert_output '{}'
  # a store with no open PR never asks for the queue
  prs_page o/empty "$(gh_pr 4 closed 2025-11-06T04:00:00Z feat-d)"
  : > "$GHD/calls"
  run "$SUBJECT" sync-prs o/empty
  assert_success
  run grep -c '^graphql' "$GHD/calls"
  assert_output 0
}

@test "PR store: once the last open PR closes, a known merge queue reads empty and fresh, never unread, and GitHub is not asked (#7957)" {
  prs_page o/game "$(gh_pr 8 open null feat-a)"
  echo '{"data":{"repository":{"mergeQueue":{"url":"https://github.com/o/game/queue/main","entries":{"nodes":[{"position":1,"state":"QUEUED","pullRequest":{"number":8}}]}}}}}' > "$GHD/graphql-o_game"
  run "$SUBJECT"
  assert_success
  jq '.repos["o/game"].merge_queue_at = "2020-01-01T00:00:00Z"' "$PRS/sync.json" > "$PRS/sync.tmp" && mv "$PRS/sync.tmp" "$PRS/sync.json"
  prs_page o/game "$(gh_pr 8 closed 2025-11-06T11:59:00Z feat-a)"
  : > "$GHD/calls"
  run "$SUBJECT" sync-prs o/game
  assert_success
  run jq -c '.repos["o/game"] | [.merge_queue_url, .merge_queue_entries, .merge_queue_at > "2025"]' "$PRS/sync.json"
  assert_output '["https://github.com/o/game/queue/main",[],true]'
  run grep -c '^graphql' "$GHD/calls"
  assert_output 0
}

@test "PR store: a revert names only the PRs right after its word or in its quoted title, not a ref later in the line (ar-2636)" {
  prs_page o/game "$(gh_pr 9 closed 2025-11-06T11:00:00Z restore 'chore: restore burst-3' $'Reverts #1509: burst-3 goes back. The volume from #1510 is unchanged.')" \
    "$(gh_pr 8 closed 2025-11-06T10:00:00Z revert-y 'Revert "feat: y (#6)"')" \
    "$(gh_pr 7 closed 2025-11-06T09:00:00Z pair fix $'This reverts PR #3 and o/r#4; see #2 for why.')" \
    "$(gh_pr 5 closed 2025-11-06T08:00:00Z colon 'Revert: pr #1 (#5)')" \
    "$(gh_pr 4 closed 2025-11-06T07:00:00Z squash 'revert: fix x (#4)')" \
    "$(gh_pr 3 closed 2025-11-06T06:00:00Z safe 'docs: revert-safe parsing' $'Follows #1.\nWe may revert this later.')" \
    "$(gh_pr 2 closed 2025-11-06T05:00:00Z again 'feat: x again' 'Re-applies #1 (reverted in #3).')"
  run "$SUBJECT"
  assert_success
  # revert-safe is no revert word, a later line's names no ref, and "reverted in #N" names the reverter.
  # A colon and a lower-case pr read as the revert word's; a squash title's own (#N) is not a ref.
  run jq -sc 'map([.number, .revert.prs])' "$PRS/o__game.jsonl"
  assert_output '[[9,[1509]],[8,[6]],[7,[3,4]],[5,[1]],[4,[]],[3,[]],[2,null]]'
}

@test "PR store, forgejo: a merged PR keeps the branch the store had once head.ref reads refs/pull/N/head" {
  fj_list o/fj
  fj_page | fj_serve 1
  page() { jq -nc --arg r "$1" '[{number: 3, state: "closed", merged: true, merged_at: "2025-11-06T10:00:00Z", merge_commit_sha: "f3",
    title: "fix", labels: [{name: "release"}, {name: "bug"}, {name: "bug"}], head: {ref: $r, sha: "h3"}, base: {ref: "develop"}, user: {login: "bob"}, updated_at: "2025-11-06T10:00:00Z"}]' \
    > "$FJD/$(key "$(fj_pulls o/fj 1)")"; }
  page fix-y
  run "$SUBJECT"
  assert_success
  page refs/pull/3/head
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs fj.test/o/fj
  assert_success
  assert_output '[{"forge":"forgejo","repo":"fj.test/o/fj","number":3,"branch":"fix-y","base":"develop","state":"MERGED","draft":false,"title":"fix","author":"bob","labels":["bug","release"],"created_at":null,"updated_at":"2025-11-06T10:00:00Z","closed_at":null,"merged_at":"2025-11-06T10:00:00Z","merge_sha":"f3","head_sha":"h3","url":null,"links":[],"items":[],"revert":null}]'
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

@test "PR store: a failed read fails the pass only once the store's last sync is past 30 minutes (ar-3605)" {
  fj_list o/fj
  fj_page | fj_serve 1
  run "$SUBJECT"
  assert_success
  touch "$FJD/$(key "$(fj_pulls o/fj 1)").403"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success  # the runs synced and the store is 10 minutes old: a missed pass
  assert_output --partial 'PRs of fj.test/o/fj:'
  run jq -c '.repos["fj.test/o/fj"] | [.synced_at, (.error != null)]' "$PRS/sync.json"
  assert_output '["2025-11-06T12:00:00Z",true]'
  SCHEDULES_NOW=1762432800 run "$SUBJECT"
  assert_failure 1
  run jq -r '.repos["forgejo:o/fj"].synced_at' "$XDG_STATE_HOME/ci/sync.json"
  assert_output 2025-11-06T12:40:00Z  # the runs are fresh: the PR store alone failed it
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

@test "prs --stale-ok: a repo past 30 minutes prints its last rows and its age on stderr, exit 0, while a pass runs; no pass or no store file still fails (ar-9975)" {
  prs_page o/game "$(gh_pr 9 open null feat-z)" "$(gh_pr 7 closed 2025-11-06T10:00:00Z feat-x)"
  "$SUBJECT"
  export SCHEDULES_NOW=$((1762430400 + 3600))
  # no pass since the repo's last sync: its rows date from when the store stopped, not when its forge did
  run "$SUBJECT" prs o/game --stale-ok
  assert_failure 1
  assert_output 'o/game: PRs last synced 2025-11-06T12:00:00Z, older than 30m, not read: no PR sync pass since 2025-11-06T12:00:00Z'
  # passes still run and fail to read the repo (its forge down): its last rows stand in
  jq '.generated_at = "2025-11-06T12:55:00Z" | .repos["o/game"].error = "HTTP 502"' "$PRS/sync.json" >"$PRS/s" && mv "$PRS/s" "$PRS/sync.json"
  run sh -c '"$1" prs o/game --state open --stale-ok 2>"$2"' _ "$SUBJECT" "$SANDBOX/err"
  assert_success
  assert_equal "$(jq -c 'map(.number)' <<<"$output")" '[9]'
  run cat "$SANDBOX/err"
  assert_output 'o/game: PRs last synced 2025-11-06T12:00:00Z, older than 30m: HTTP 502, read as last synced (--stale-ok)'
  run sh -c '"$1" prs all --stale-ok --by-repo 2>/dev/null' _ "$SUBJECT"
  assert_success
  assert_equal "$(jq -c '.["o/game"] | map(.number)' <<<"$output")" '[9,7]'
  rm "$PRS"/o__game.jsonl
  run "$SUBJECT" prs o/game --stale-ok
  assert_failure 1
  assert_output --partial 'o/game: no PR store at '
}

@test "prs: a listed repo the store holds nothing of is unread (exit 1), never not listed (exit 3) (ar-11305)" {
  prs_page o/game "$(gh_pr 9 open null feat-z)"
  "$SUBJECT"
  echo '{broken' > "$PRS/sync.json"
  run "$SUBJECT" prs o/game --state open --stale-ok
  assert_failure 1
  assert_output "o/game: no PRs synced yet ($PRS/sync.json)"
  rm "$PRS/sync.json"
  run "$SUBJECT" prs O/Game
  assert_failure 1
  run "$SUBJECT" prs o/nope
  assert_failure 3
  rm "$XDG_STATE_HOME/ci/sync.json" # no list either: nothing says the repo is off it
  run "$SUBJECT" prs o/nope
  assert_failure 1
}

@test "prs: a bare repo name reads the one listed repo it names; two listed repos with it fail 3 and list both (ar-10114)" {
  prs_page o/game "$(gh_pr 9 open null feat-z)"
  "$SUBJECT"
  run "$SUBJECT" prs game --state open
  assert_success
  assert_equal "$(jq -c 'map([.repo, .number])' <<<"$output")" '[["o/game",9]]'
  run "$SUBJECT" prs nope
  assert_failure 3
  jq '.repos["x/game"] = .repos["o/game"]' "$PRS/sync.json" > "$SANDBOX/s" && mv "$SANDBOX/s" "$PRS/sync.json"
  run "$SUBJECT" prs game
  assert_success  # x/game is stored but no longer listed, so it is no second match
  jq '.exporter.repos = ["o/game", "x/game"]' "$XDG_STATE_HOME/ci/sync.json" > "$SANDBOX/s" && mv "$SANDBOX/s" "$XDG_STATE_HOME/ci/sync.json"
  run "$SUBJECT" prs game
  assert_failure 3
  assert_output 'game is ambiguous in the PR store: o/game, x/game'
  run "$SUBJECT" prs o/game --state open
  assert_success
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

@test "PR store: a map with no Forgejo host reads its GitHub repos and keeps every Forgejo entry, named none None/ (ar-12844)" {
  echo '["o/fj"]' > "$KD/forgejo_repos"
  fj_page | fj_serve 1
  "$SUBJECT"
  assert_equal "$(jq -c '.repos | keys' "$PRS/sync.json")" '["fj.test/o/fj","o/empty","o/game"]'
  jq 'del(.forges)' "$PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  assert_output --partial 'no forges.forgejo host'
  refute_output --partial 'left the list'
  assert_equal "$(jq -c '.repos | keys' "$PRS/sync.json")" '["fj.test/o/fj","o/empty","o/game"]'
  assert_equal "$(jq -r '.repos["o/game"].synced_at' "$PRS/sync.json")" 2025-11-06T12:10:00Z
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
  assert_equal "$(jq -c 'map(.red_workflows)' <<<"$output")" '[[],["a.yml"],[],[]]'
}

@test "prs --checks: a run of a PR_CI_NO_VERDICT workflow is neither red nor pending (ar-11308)" {
  prs_page o/game "$(gh_pr 9 open null a)" "$(gh_pr 8 open null b)" "$(gh_pr 7 open null c)"
  "$SUBJECT"
  row() { jq -nc --argjson id "$1" --arg sha "$2" --arg s "$3" --arg c "$4" --arg w "$5" '{forge: "github", repo: "o/game", id: $id, attempt: 1,
    sha: $sha, status: $s, conclusion: (if $c == "" then null else $c end), workflow: $w, path: "\($w).yml", event: "pull_request", created_at: "2025-11-06T11:0\($id):00Z"}'; }
  { row 1 h9 completed success Checks; row 2 h9 completed cancelled 'Drop closed gates'
    row 3 h8 completed success Checks; row 4 h8 queued '' 'Drop closed gates'
    row 5 h7 completed success Checks; row 6 h7 completed cancelled 'Drop closed gates too'; } >> "$LEDGER"
  run "$SUBJECT" prs o/game --checks
  assert_success
  assert_equal "$(jq -c 'map([.number, .ci])' <<<"$output")" '[[9,"PASS"],[8,"PASS"],[7,"FAIL"]]'
  # empty is off: the same runs count
  PR_CI_NO_VERDICT='' run "$SUBJECT" prs o/game --checks
  assert_equal "$(jq -c 'map([.number, .ci])' <<<"$output")" '[[9,"FAIL"],[8,"PENDING"],[7,"FAIL"]]'
}

@test "prs --checks: a cancelled run never replaces the twin created in the same second, whatever its id (ar-11108)" {
  game_files
  prs_page o/game "$(gh_pr 9 open null feat-y 'pr 9' '' abc)"
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed success 1 pull_request 9)" \
       "$(gh_run 42 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed cancelled 1 pull_request 9)" | page1
  run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs o/game --checks
  assert_success
  assert_equal "$(jq -r '.[0].ci' <<<"$output")" PASS
  # NEGATIVE CONTROL: a run cancelled that was created later is the newest one's verdict
  runs "$(gh_run 43 .github/workflows/checks.yml 2025-11-06T11:40:00Z completed cancelled 1 pull_request 9)" | page1
  echo '{"jobs":[]}' | serve 'repos/o/game/actions/runs/43/attempts/1/jobs?per_page=30'
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs o/game --checks
  assert_equal "$(jq -r '.[0].ci' <<<"$output")" FAIL
}

@test "prs --checks: a rerun cancelled before its twin's rerun passed is no verdict, though its run was created later (ar-11519)" {
  # ucp runs 47916461713 (attempt 5 passed) and 47916470594 (created 3 s later, attempt 4 cancelled while 5 ran)
  game_files
  prs_page o/game "$(gh_pr 9 open null feat-y 'pr 9' '' abc)"
  runs "$(gh_run 47916461713 .github/workflows/checks.yml 2025-11-06T11:30:52Z completed success 5 pull_request 9 '' 2025-11-06T13:58:31Z 2025-11-06T14:28:46Z)" \
       "$(gh_run 47916470594 .github/workflows/checks.yml 2025-11-06T11:30:55Z completed cancelled 4 pull_request 9 '' 2025-11-06T13:41:56Z 2025-11-06T14:05:21Z)" | page1
  run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs o/game --checks
  assert_success
  assert_equal "$(jq -r '.[0].ci' <<<"$output")" PASS
  # NEGATIVE CONTROL: its next rerun, cancelled once the pass had ended, is the verdict, though it never started
  runs "$(gh_run 47916470594 .github/workflows/checks.yml 2025-11-06T11:30:55Z completed cancelled 5 pull_request 9 '' '' 2025-11-06T15:16:46Z | jq -c '.run_started_at = null')" | page1
  echo '{"jobs":[]}' | serve 'repos/o/game/actions/runs/47916470594/attempts/5/jobs?per_page=30'
  SCHEDULES_NOW=1762442400 run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs o/game --checks
  assert_equal "$(jq -r '.[0].ci' <<<"$output")" FAIL
}

@test "prs --checks: a same-second twin that skipped every job never clears a cancelled run, whatever its id (ar-11535)" {
  # fleet src/pr_ci.rs outweighed clears a cancel only for a twin with a passed job; GitHub concludes an all-skipped run `skipped`
  game_files
  prs_page o/game "$(gh_pr 9 open null feat-y 'pr 9' '' abc)"
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed skipped 1 pull_request 9 '' 2025-11-06T11:30:02Z 2025-11-06T11:30:20Z)" \
       "$(gh_run 42 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed cancelled 1 pull_request 9 '' 2025-11-06T11:30:05Z 2025-11-06T11:30:30Z)" | page1
  echo '{"jobs":[]}' | serve 'repos/o/game/actions/runs/42/attempts/1/jobs?per_page=30'
  run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs o/game --checks
  assert_success
  assert_equal "$(jq -r '.[0].ci' <<<"$output")" FAIL
}

@test "prs --checks: a higher-id twin that skipped every job does not replace a cancelled run of the same second (ar-11535)" {
  game_files
  prs_page o/game "$(gh_pr 9 open null feat-y 'pr 9' '' abc)"
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed cancelled 1 pull_request 9 '' 2025-11-06T11:30:05Z 2025-11-06T11:30:30Z)" \
       "$(gh_run 42 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed skipped 1 pull_request 9 '' 2025-11-06T11:30:02Z 2025-11-06T11:30:20Z)" | page1
  echo '{"jobs":[]}' | serve 'repos/o/game/actions/runs/41/attempts/1/jobs?per_page=30'
  run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs o/game --checks
  assert_success
  assert_equal "$(jq -r '.[0].ci' <<<"$output")" FAIL
  # NEGATIVE CONTROL: a skipped run created later, beside the same pair, is the newest one's verdict
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed cancelled 1 pull_request 9 '' 2025-11-06T11:30:05Z 2025-11-06T11:30:30Z)" \
       "$(gh_run 42 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed skipped 1 pull_request 9 '' 2025-11-06T11:30:02Z 2025-11-06T11:30:20Z)" \
       "$(gh_run 43 .github/workflows/checks.yml 2025-11-06T11:40:00Z completed skipped 1 pull_request 9)" | page1
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs o/game --checks
  assert_equal "$(jq -r '.[0].ci' <<<"$output")" PASS
}

@test "prs --checks: a pending run beside a passed gate guard reads PENDING, not PASS (ar-11306)" {
  prs_page o/game "$(gh_pr 9 open null a)"
  "$SUBJECT"
  row() { jq -nc --argjson id "$1" --arg s "$2" --arg c "$3" --arg p "$4" '{forge: "github", repo: "o/game", id: $id, attempt: 1,
    sha: "h9", status: $s, conclusion: (if $c == "" then null else $c end), path: $p, event: "pull_request", created_at: "2025-11-06T11:0\($id):00Z"}'; }
  { row 1 completed success gate-guard.yml; row 2 pending '' tests.yml; } >> "$LEDGER"
  run "$SUBJECT" prs o/game --checks
  assert_success
  assert_equal "$(jq -c 'map([.number, .ci])' <<<"$output")" '[[9,"PENDING"]]'
}

@test "prs --checks --by-repo: an object of the repo's PRs under its store name, with the same checks as the array (ar-7952)" {
  prs_page o/game "$(gh_pr 9 open null a)" "$(gh_pr 8 open null b)"
  "$SUBJECT"
  row() { jq -nc --argjson id "$1" --arg sha "$2" --arg c "$3" '{forge: "github", repo: "o/game", id: $id, attempt: 1,
    sha: $sha, status: "completed", conclusion: $c, path: "a.yml", event: "pull_request", created_at: "2025-11-06T11:0\($id):00Z"}'; }
  { row 1 h9 failure; row 2 h8 success; } >> "$LEDGER"
  jq -nc '{forge: "github", repo: "o/game", run_id: 1, attempt: 1, jobs: [{id: 11, conclusion: "failure"}]}' >> "$JOBS"
  run "$SUBJECT" prs all --checks --by-repo
  assert_success
  assert_equal "$(jq -c 'map_values(map([.number, .ci, .red]))' <<<"$output")" '{"o/empty":[],"o/game":[[9,"FAIL","11"],[8,"PASS","-"]]}'
  run "$SUBJECT" prs all --checks
  assert_equal "$(jq -c 'map([.number, .ci, .red])' <<<"$output")" '[[9,"FAIL","11"],[8,"PASS","-"]]'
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

@test "PR store: a run that finishes red or green on an open PR's head wakes a fleet-dispatch kick once; a pending run wakes nothing (ar-5872, ar-11873)" {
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
  [ ! -e "${wake%/*}/.green" ] || fail "a red head left the green marker"
  rm "$wake"
  SCHEDULES_NOW=1762431600 run "$SUBJECT"
  [ ! -e "$wake" ] || fail "the same red woke dispatch again: $(cat "$wake")"
  # A rerun attempt that passes leaves the head green: a wake of its own, so the kick's reap lands it (store green-reap, greenreap.rs).
  # The pass sees the attempt running first: only a run seen running before is one that finished this pass.
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:40:00Z in_progress null 2 pull_request 9)" | page1
  SCHEDULES_NOW=1762431900 run "$SUBJECT"
  [ ! -e "$wake" ] || fail "a running rerun woke dispatch: $(cat "$wake")"
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:40:00Z completed success 2 pull_request 9)" | page1
  echo '{"jobs":[]}' | serve 'repos/o/game/actions/runs/41/attempts/2/jobs?per_page=30'
  SCHEDULES_NOW=1762432200 run "$SUBJECT"
  run cat "$wake"
  assert_output --regexp '^[0-9]+ pr-event o/game #9 green$'
  assert [ -e "${wake%/*}/.green" ]   # the marker the kick's reap clears (dispatch-wake green)
  rm "$wake" "${wake%/*}/.green"
  SCHEDULES_NOW=1762432800 run "$SUBJECT"
  [ ! -e "$wake" ] || fail "the same green woke dispatch again: $(cat "$wake")"
}

@test "PR store: a fed run that finishes red wakes its PR though the repo's GitHub reads fail in that pass (ar-10373)" {
  local wake="$HOME/.agent/dispatch/.wake"
  game_files
  prs_page o/game "$(gh_pr 9 open null feat-y 'pr 9' '' abc)"
  # run 40, open on another head since before the feed's window, makes the next pass list open runs for o/game
  runs "$(gh_run 40 .github/workflows/test.yml 2025-11-04T10:00:00Z in_progress null | jq -c '.head_sha = "def"')" \
       "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:30:00Z in_progress null 1 pull_request 9)" | page1
  run "$SUBJECT"
  runs "$(gh_run 41 .github/workflows/checks.yml 2025-11-06T11:30:00Z completed failure 1 pull_request 9)" | page1
  touch "$GHD/$(key 'repos/o/game/actions/runs?status=in_progress&per_page=100&page=1').fail"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_output --partial 'o/game: '
  run cat "$wake"
  assert_output --regexp '^[0-9]+ pr-event o/game #9 red$'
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
  # last read 27h ago, before the feed's window: the pass reads that gap (ar-5591), and it ran nothing
  runs | serve 'repos/o/game/actions/runs?created=2025-11-05T08:00:00Z..2025-11-05T13:00:00Z&per_page=100&page=1'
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

@test "sync --local: off the lease holder a pass writes the ledger and state, never the PR store or a wake (ar-7618)" {
  jq '.trackers.work = {github: "o/work", prsOnly: true}' "$PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$PROJECT_MAP"
  prs_page o/game "$(gh_pr 4 closed 2025-11-06T10:00:00Z feat-g)"
  prs_page o/work "$(gh_pr 5 closed 2025-11-06T10:00:00Z feat-w)"
  : > "$GHD/calls"
  run "$SUBJECT" sync --local
  assert_success
  assert_output "$STATE"
  run jq -r '.repos | keys | join(" ")' "$XDG_STATE_HOME/ci/sync.json"
  assert_output 'github:o/empty github:o/game'
  run jq -c '[.repos[].repo]' "$STATE"
  assert_output '["o/game","o/empty"]'
  run grep -c '/pulls?' "$GHD/calls"
  assert_output 0
  [ ! -e "$PRS" ]
  # the holder's pass, the negative control: the same fixtures fill the PR store
  run "$SUBJECT"
  assert_success
  run "$SUBJECT" prs o/work
  assert_success
  assert_equal "$(jq -c 'map(.number)' <<<"$output")" '[5]'
  # a machine off the lease refills its own ledger with both, in either order, still without the PR store (ar-10373)
  : > "$GHD/calls"
  run "$SUBJECT" sync --fill-since 2025-11-06T00:00:00Z --local
  assert_success
  run grep -c '/pulls?' "$GHD/calls"
  assert_output 0
  run "$SUBJECT" sync --local --local
  assert_failure 2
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
  assert_output '[[9,"v1-d",null],[8,null,null],[2,null,1],[1,"v1-a",null]]'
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

@test "run-tags in the pass (ar-8054): a release workflow's untagged dispatched runs are read once, within the budget, stopped by a shared cause; other files and repos are not" {
  runs "$(gh_run 1 .github/workflows/release.yml 2025-11-06T10:00:00Z completed success 1 workflow_dispatch)" \
    "$(gh_run 2 .github/workflows/steam.yml 2025-11-06T10:01:00Z completed success 1 workflow_dispatch)" \
    "$(gh_run 3 .github/workflows/shots.yml 2025-11-06T10:02:00Z completed success 1 workflow_dispatch)" \
    "$(gh_run 4 .github/workflows/release.yml 2025-11-06T10:03:00Z completed success 1 push)" \
    "$(gh_run 5 .github/workflows/test.yml 2025-11-06T10:04:00Z completed success 1 workflow_dispatch)" | page1
  for r in 1 3 4 5; do logzip "$r" "TAG: v1-a"; done
  logzip 2 "RUN_ID: 1"
  # negative control: a tracker that names no release workflow has no log read
  run "$SUBJECT"
  assert_success
  run grep -c '/logs$' "$GHD/calls"
  assert_output 0
  [ ! -e "$XDG_STATE_HOME/ci/run-tags.jsonl" ]
  jq '.trackers.game += {"buildWorkflows": [".github/workflows/release.yml"],
    "deployWorkflows": {".github/workflows/steam.yml": ["game-steam"], ".github/workflows/shots.yml": "screenshots, not a deploy"}}' \
    "$PROJECT_MAP" > "$SANDBOX/map" && mv "$SANDBOX/map" "$PROJECT_MAP"
  # a spent budget leaves the logs to the next pass
  : > "$GHD/calls"
  SCHEDULES_PASS_BUDGET_S=0 run "$SUBJECT"
  assert_success
  run grep -c '/logs$' "$GHD/calls"
  assert_output 0
  [ ! -e "$XDG_STATE_HOME/ci/run-tags.jsonl" ]
  # a shared cause (the REST reserve) stops the reads at the first: one call, nothing written
  touch "$GHD/defer"; : > "$GHD/calls"
  run "$SUBJECT"
  run grep -c '/logs$' "$GHD/calls"
  assert_output 1
  [ ! -e "$XDG_STATE_HOME/ci/run-tags.jsonl" ]
  rm "$GHD/defer"
  # a log that fails is skipped, the pass stays green, and the next pass asks it alone
  touch "$GHD/$(key repos/o/game/actions/runs/2/logs).fail"
  run "$SUBJECT"
  assert_success
  assert_output --partial 'o/game run tags: 2: log not read'
  assert_output --partial 'o/game run tags: 1: tag v1-a'
  rm "$GHD/$(key repos/o/game/actions/runs/2/logs).fail"
  : > "$GHD/calls"
  run "$SUBJECT"
  assert_success
  run grep -c '/logs$' "$GHD/calls"
  assert_output 1
  run jq -sc 'map([.id, .tag, .of])' "$XDG_STATE_HOME/ci/run-tags.jsonl"
  assert_output '[[1,"v1-a",null],[2,null,1]]'
  # each log is read once: the next pass asks none
  : > "$GHD/calls"
  run "$SUBJECT"
  assert_success
  run grep -c '/logs$' "$GHD/calls"
  assert_output 0
}

@test "the service unit sends stderr to the journal, so a failed pass names its repo" {
  # StandardOutput=null alone leaves StandardError=inherit: every "schedules-sync: <repo>: <why>"
  # line is dropped, and the watch's journalctl action shows only "status=1/FAILURE".
  run grep -c '^StandardError=journal$' "$REPO_ROOT/.config/systemd/user/schedules-sync.service"
  assert_output 1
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

@test "class: an edit to a rule reclassifies the rows already on disk, rewriting each file once with every job intact" {
  rules "$RULES"
  class_pass
  run "$SUBJECT"
  assert_success
  jobs_before=$(jq -c '.jobs' "$JOBS")
  [ "$(jq -c '.jobs | length' "$JOBS")" = 1 ]
  rules "${RULES//maintenance/full}"
  SCHEDULES_NOW=1762431000 run "$SUBJECT"
  assert_success
  run jq -sc 'map([.id, .class]) | sort' "$LEDGER"
  assert_output '[[30,"full"],[31,"gate"]]'
  run jq -sc 'map([.run_id, .class])' "$JOBS"
  assert_output '[[30,"full"]]'
  # The archive is held packed in the pass (ar-9664): the whole-file rewrite still writes each job as read.
  run jq -c '.jobs' "$JOBS"
  assert_output "$jobs_before"
  run jq -c 'select(.id == 30) | [.cost_min, .setup_only]' "$LEDGER"
  assert_output '[28,false]'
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
    ("full", row("o/dot", ".github/workflows/tests.yml", "schedule")),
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
    # ar-8357: GitHub stamps started_at on a queued job; cancelled or skipped with no runner and no step, it never ran
    ("github", {**job(["ubuntu-24.04"], end="2025-11-06T10:03:00Z"), "conclusion": "cancelled", "runner_name": "", "steps": []}, ("hosted-linux", 0, 0)),
    ("github", {**job(["ubuntu-24.04"]), "conclusion": "skipped", "runner_name": None, "steps": []}, ("hosted-linux", 0, 0)),
    # NEGATIVE CONTROLS: a cancelled job a runner took, or one with a step, a finished job with no runner, a Forgejo one
    ("github", {**job(["ubuntu-24.04"]), "conclusion": "cancelled", "runner_name": "GitHub Actions 1", "steps": []}, ("hosted-linux", 2, 0.016)),
    ("github", {**job(["ubuntu-24.04"]), "conclusion": "cancelled", "runner_name": "", "steps": [{"name": "Set up job"}]}, ("hosted-linux", 2, 0.016)),
    ("github", {**job(["ubuntu-24.04"]), "conclusion": "success", "runner_name": "", "steps": []}, ("hosted-linux", 2, 0.016)),
    ("github", {**job(["ubuntu-24.04"]), "conclusion": "cancelled", "runner_name": ""}, ("hosted-linux", 2, 0.016)),  # a record with no step list says nothing
    ("forgejo", {**job([]), "conclusion": "cancelled"}, ("forgejo", 2, 0)),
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
# ar-8357: a job queued and cancelled before a runner took it adds nothing to its run's minutes
queued = {**job(["ubuntu-24.04"], end="2025-11-06T10:09:00Z"), "conclusion": "cancelled", "runner_name": "", "steps": []}
assert c.cost(run, rec(job(["ubuntu-24.04"]), queued)) == {"cost_min": 3, "cost_usd": 0.024}, c.cost(run, rec(job(["ubuntu-24.04"]), queued))
# price_runs returns a row only when its cost changes: one with no cost keys yet, then none once it has them
got = c.price_runs([run], {key(two): two}, key)
assert got == [{**run, "cost_min": 7, "cost_usd": 0.032, "setup_only": False, "pending_only": False}], got
assert c.price_runs(got, {key(two): two}, key) == []
assert c.price_runs(got, {}, key) == [{**run, "cost_min": None, "cost_usd": None, "setup_only": False, "pending_only": False}]
print("ok")
PY
  assert_success
  assert_output ok
}

@test "setup_only: a failed run whose every failed step is a [setup] step (verdict steps aside) is true, any other red false (ar-8046)" {
  run python3 -I - "$REPO_ROOT/.local/lib/ci-run-classes.py" "$REPO_ROOT/.config/ci/run-classes.toml" <<'PY'
import importlib.util, sys
spec = importlib.util.spec_from_file_location("c", sys.argv[1]); m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
c = m.RunClasses(sys.argv[2])
def job(*failed, conclusion="failure"):
    return {"conclusion": conclusion, "steps": [{"name": "Set up job", "conclusion": "success"}, *({"name": n, "conclusion": "failure"} for n in failed)]}
rec = lambda *jobs, complete=True: {"complete": complete, "jobs": [job(conclusion="success"), *jobs]}
run = {"status": "completed", "conclusion": "failure"}
# 2026-11-30, run 46504212196: a GnuTLS fetch in one shard's checkout, and the gate job that restates it
assert c.setup_only(run, rec(job("Run actions/checkout@v4"), job("Every gating job passed")))
# run 46507473803: a container-hook TypeError in the post-checkout and artifact steps
assert c.setup_only(run, rec(job("Upload JUnit", "Post Run actions/checkout@v4"), job("Every gating job passed")))
assert c.setup_only(run, rec(job("Run actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1")))
assert c.setup_only({**run, "conclusion": "timed_out"}, rec(job("Initialize containers")))
# run 50542367195 (ar-10716): both checkouts of a shard stalled, so the retry step is the one that failed
assert c.setup_only(run, rec(job("Check out again after a stalled checkout"), job("Every gating job passed")))
# run 48238134664 job 148084186622 (ar-8530): the bats-vendor cache restore died on the container hook; the steps after it skipped
vendor = job("Run ./.github/actions/bats-vendor"); vendor["steps"] += [{"name": "Fast tier shard", "conclusion": "skipped"}, {"name": "Upload JUnit", "conclusion": "success"}]
assert c.setup_only(run, rec(vendor))
assert not c.setup_only(run, rec(job("Run ./.github/actions/bats-vendor", "Fast tier shard")))
# the job record names the whole composite, so a bootstrap.sh fault inside it reads setup too: accepted, the PR's own gate still goes red
# NEGATIVE CONTROLS: a test step, a verdict alone, a red job with no failed step, a mixed run, a
# record that is not whole, a run that is not red or not done: none is setup only
assert not c.setup_only(run, rec(job("Fast tier shard")))
assert not c.setup_only(run, rec(job("Run actions/checkout@v4"), job("Fast tier shard")))
assert not c.setup_only(run, rec(job("Run actions/checkout@v4", "Fast tier shard")))
assert not c.setup_only(run, rec(job("Every gating job passed")))
# a test step a job timeout cancelled, then an artifact step that failed for want of its output
timed = job("Upload JUnit"); timed["steps"].insert(1, {"name": "Fast tier shard", "conclusion": "cancelled"})
assert not c.setup_only(run, rec(timed))
# a cancelled setup step beside a failed one is still setup
post = job("Run actions/checkout@v4"); post["steps"].append({"name": "Post Run actions/checkout@v4", "conclusion": "cancelled"})
assert c.setup_only(run, rec(post))
assert not c.setup_only(run, rec(job("Run actions/checkout@v4"), job()))
assert not c.setup_only(run, rec(job("Run actions/checkout@v4"), complete=False))
assert not c.setup_only(run, None)
assert not c.setup_only({**run, "conclusion": "success"}, rec(job("Run actions/checkout@v4")))
assert not c.setup_only({**run, "conclusion": "cancelled"}, rec(job("Run actions/checkout@v4")))
assert not c.setup_only({**run, "status": "in_progress"}, rec(job("Run actions/checkout@v4")))
assert c.facts(run, rec(job("Run actions/checkout@v4")))["setup_only"] is True
print("ok")
PY
  assert_success
  assert_output ok
}

@test "pending_only: a failed run whose every failed step is a [pending] step is true, any other red false (ar-8879)" {
  run python3 -I - "$REPO_ROOT/.local/lib/ci-run-classes.py" "$REPO_ROOT/.config/ci/run-classes.toml" <<'PY'
import importlib.util, sys
spec = importlib.util.spec_from_file_location("c", sys.argv[1]); m = importlib.util.module_from_spec(spec); spec.loader.exec_module(m)
c = m.RunClasses(sys.argv[2])
def job(*failed, conclusion="failure", cancelled=()):
    return {"conclusion": conclusion, "steps": [{"name": "Set up job", "conclusion": "success"}, *({"name": n, "conclusion": "failure"} for n in failed),
                                                *({"name": n, "conclusion": "cancelled"} for n in cancelled)]}
rec = lambda *jobs, complete=True: {"complete": complete, "jobs": [job(conclusion="success"), *jobs]}
run = {"status": "completed", "conclusion": "failure"}
# unity-core-playground Checks on a PR pushed before its gate: only the gate line is red
assert c.pending_only(run, rec(job("Merge gate line")))
assert c.facts(run, rec(job("Merge gate line"))) == {"cost_min": None, "cost_usd": None, "setup_only": False, "pending_only": True}
# NEGATIVE CONTROLS: a PlayMode shard red, the gate line beside a real red in another job or in the
# same one, the summary step over cancelled siblings, a verdict step, a setup red, a cancelled test
# step, a record that is not whole, a run that is not red: none is pending only
assert not c.pending_only(run, rec(job("PlayMode tests")))
assert not c.pending_only(run, rec(job("Merge gate line"), job("PlayMode tests")))
assert not c.pending_only(run, rec(job("Merge gate line", "Every check passed")))
assert not c.pending_only(run, rec(job("Merge gate line"), job("Every gating job passed")))
assert not c.pending_only(run, rec(job("Run actions/checkout@v4")))
assert not c.pending_only(run, rec(job("Merge gate line", cancelled=["PlayMode tests"])))
assert not c.pending_only(run, rec(job("Merge gate line"), complete=False))
assert not c.pending_only(run, None)
assert not c.pending_only({**run, "conclusion": "cancelled"}, rec(job("Merge gate line")))
assert not c.setup_only(run, rec(job("Merge gate line")))
print("ok")
PY
  assert_success
  assert_output ok
}

@test "class: a bad [setup] is exit 2 naming it (ar-8046)" {
  for bad in "$RULES
$KINDS
[setup]
step = [\"x\"]" "$RULES
$KINDS
[setup]
steps = [1]" "setup = \"x\"
$RULES
$KINDS"; do
    rules "$bad"
    run "$SUBJECT"
    assert_failure 2
    assert_output --partial '[setup]'
  done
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
