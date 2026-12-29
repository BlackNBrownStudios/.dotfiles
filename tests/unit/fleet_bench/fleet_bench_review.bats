#!/usr/bin/env bats
# fleet-bench, CI history of PRs (src/bench/native/review.rs and prs.rs): review's reds per merged PR, Forgejo PRs, sections, and the prs reader of open PRs and branches.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 27 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

# --- review: CI reds before merge on merged PRs ---

# A gh stand-in: pr view served from $GHD, every call logged, and a schedules-sync stand-in: `runs`
# serves $GHD/runs-<branch>.json (gh run list field names) as run ledger rows (stamped pending_only, from pendingOnly else false, as the ledger stamps every row), exit 3 while
# $GHD/unsynced exists (for the slugs it lists, when it lists any), 4 while $GHD/later does; `gh api repos/o/r` answers $GHD/moved, the slug o/r moved to (a 502 while $GHD/api-fails exists); `prs` serves $GHD/repo-prs.json as the PR store,
# each row's merged_at its own or its pr-<n>.json's mergedAt, exit 1 while $GHD/prs-stale exists;
# `sync-prs` clears prs-stale, or fails while $GHD/sync-fails exists. agentctl-run is stubbed too, so a test can prove
# the count never launches a model.
docs_prs() { local n; for n in "$@"; do printf 'docs/a.md\n' > "$GHD/files-$n"; done; }

drop_sections() { jq -c 'del(.sections)' "$FLEET_BENCH_DIR/pr-ci.jsonl" > "$SANDBOX/c" && mv "$SANDBOX/c" "$FLEET_BENCH_DIR/pr-ci.jsonl"; }

stub_review() {
  GHD="$SANDBOX/gh"; mkdir -p "$GHD"
  { printf 'D=%q\n' "$GHD"; cat <<'GH'
echo "gh $*" >> "$D/calls.log"
[ -e "$D/fail" ] && exit 1
case "$1 $2" in
  "pr view") cat "$D/pr-$3.json" ;;
  "api repos/o/r") [ ! -e "$D/api-fails" ] || { echo 'gh: Server Error (HTTP 502)' >&2; exit 1; }; [ ! -e "$D/moved" ] || cat "$D/moved" ;;
  "api --paginate") case $3 in
      repos/o/r/commits/*) n=${3#repos/o/r/commits/sha}; cat "$D/files-${n%%\?*}" ;;
      *) echo 'gh: Sorry, this diff is taking too long to generate. (HTTP 422)' >&2; exit 1 ;;
    esac ;;
esac
GH
  } | gh_script
  printf '#!/usr/bin/env bash\nD=%q\n' "$GHD" > "$SANDBOX/bin/agentctl-run"
  cat >> "$SANDBOX/bin/agentctl-run" <<'AR'
echo "agentctl-run $*" >> "$D/reviewer.log"
AR
  export SS_FIXTURE="$GHD" BENCH_SO_LIB="$REPO_ROOT/.local/lib/forge-pr.sh"   # review reads a PR through forge-pr view
  ss_script <<'SS'
D=$_dir
if [ "$1" = sync-prs ]; then
  [ ! -e "$D/sync-fails" ] || { echo "schedules-sync: PRs of $3: HTTP 502" >&2; exit 1; }
  rm -f "$D/prs-stale"; exit 0
fi
if [ "$1" = prs ]; then
  [ ! -e "$D/prs-stale" ] || { echo "$2: PRs last synced 2026-10-01T00:00:00Z, older than 30m" >&2; exit 1; }
  jq -c --slurpfile pv <(for f in "$D"/pr-*.json; do [ ! -e "$f" ] || jq -c '{key: (.headRefName | ltrimstr("b")), value: .mergedAt}' "$f"; done) \
    '($pv | from_entries) as $m | map(. + {state: "MERGED", merged_at: (.merged_at // $m[.number | tostring])})' "$D/repo-prs.json"
  exit
fi
[ -e "$D/unsynced" ] && { [ ! -s "$D/unsynced" ] || grep -qx -- "$2" "$D/unsynced"; } && { echo "$2 is not in the run ledger" >&2; exit 3; }
[ -e "$D/later" ] && { echo "$2 not yet past $6" >&2; exit 4; }
[ -e "$D/down" ] && { echo "ledger down: GitHub API rate limit hit" >&2; exit 5; }
[ "$1 $3 $5" = "runs --branch --until" ] || exit 2
jq -c 'map({workflow: .workflowName, path, sha: .headSha, status: "completed", conclusion,
  created_at: .createdAt, started_at: .startedAt, ended_at: .updatedAt, pending_only: (.pendingOnly // false)})' "$D/runs-$4.json"
SS
  chmod +x "$SANDBOX/bin/agentctl-run"
  mkdir -p "$HOME/.agent/outcomes/game"
}

# merged_pr <session> <number> <add+del lines> [merged offset, default -3600]: the outcome
# row lists it, gh knows it (opened an hour before merge, first commit ten minutes before
# that), and its branch ran CI once green
merged_pr() {
  local m=$((T0 + ${4:--3600}))
  jq -cn --arg s "$1" --argjson n "$2" --arg at "$(iso "$m")" \
    '{session_id: $s, prs: [{repo: "o/r", number: $n, state: "MERGED", merged_at: $at}]}' \
    >> "$HOME/.agent/outcomes/game/2026-10.jsonl"
  jq -cn --argjson n "$2" --argjson l "$3" --arg c "$(iso $((m - 3600)))" --arg at "$(iso "$m")" \
    --arg first "$(iso $((m - 4200)))" \
    '{headRefName: "b\($n)", createdAt: $c, mergedAt: $at, additions: $l, deletions: 0,
      commits: [{committedDate: $first}], mergeCommit: {oid: "sha\($n)"}}' > "$GHD/pr-$2.json"
  jq -cn --arg c "$(iso $((m - 60)))" '[{conclusion: "success", createdAt: $c}]' > "$GHD/runs-b$2.json"
}

@test "review counts CI reds from first commit to merge, once per PR, and launches no model" {
  stub_review
  merged_pr s1 7 35                                          # first commit T0-7800, opened T0-7200
  # b7: a red from a reused branch name (not counted), a red pushed before the PR opened, a red
  # and a cancelled while open, then green
  jq -cn --arg a "$(iso $((T0 - 90000)))" --arg e "$(iso $((T0 - 7500)))" --arg b "$(iso $((T0 - 5000)))" \
         --arg c "$(iso $((T0 - 4500)))" --arg d "$(iso $((T0 - 4000)))" \
    '[{conclusion: "failure", createdAt: $a}, {conclusion: "failure", createdAt: $e},
      {conclusion: "failure", createdAt: $b}, {conclusion: "cancelled", createdAt: $c},
      {conclusion: "success", createdAt: $d}]' > "$GHD/runs-b7.json"
  merged_pr s2 10 10
  merged_pr s2 8 10 -108000                                  # merged 30h ago: outside the window
  echo '{"session_id":"s2","prs":[{"repo":"o/r","number":9,"state":"OPEN","merged_at":null}]}' \
    >> "$HOME/.agent/outcomes/game/2026-10.jsonl"            # s2's newest row: only that one counts
  merged_pr s2 10 10                                         # newest again, listing #10
  ROUTE=leftover-route BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  assert_output --partial '2 PRs counted, 2 CI reds'
  run jq -sc 'sort_by(.number) | map([.number, .ci_red, .ci_runs])' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[[7,2,4],[10,0,1]]'
  [ ! -e "$GHD/reviewer.log" ]
  run outcome
  assert_output WORKED
  BENCH_NOW=$((T0 + 60)) run "$SUBJECT" review
  assert_success
  [ "$(wc -l < "$FLEET_BENCH_DIR/pr-ci.jsonl")" -eq 2 ]
  run outcome
  assert_output NOOP
}

@test "gh failing while counting is FAILED with exit 1 and writes nothing" {
  stub_review
  merged_pr s1 7 35
  touch "$GHD/fail"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_failure
  [ ! -s "$FLEET_BENCH_DIR/pr-ci.jsonl" ]
  run outcome
  assert_output FAILED
}

@test "one PR gh cannot count is FAILED, the rest are counted, and the next run picks it up" {
  stub_review
  merged_pr s1 7 35
  merged_pr s2 8 35
  merged_pr s3 9 35
  mv "$GHD/pr-8.json" "$GHD/held"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_failure
  run jq -s -c 'map(.number) | sort' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[7,9]'
  run outcome
  assert_output FAILED
  mv "$GHD/held" "$GHD/pr-8.json"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  run jq -s -c 'map(.number) | sort' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[7,8,9]'
}

@test "a run ledger down for every repo (runs exit 5) is a PR it cannot count now, never one its forge calls gone (ar-230)" {
  stub_review
  merged_pr s1 7 35
  touch "$GHD/down"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_failure
  assert_output --partial 'cannot count'
  refute_output --partial 'no such PR'
  rm "$GHD/down"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  run jq -s -c 'map(.number)' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[7]'
}

# stub_forgejo: session-outcomes names git.example.test/o/audio#12, merged an hour ago; its API
# answers with head.ref as a merged PR's deleted branch reads, and the ledger files its runs under
# #12: one red, one green, and one before the PR opened, which is out of the count
stub_forgejo() {
  export BENCH_SO_LIB="$REPO_ROOT/.local/lib/forge-pr.sh" SO_CURL=curl-fj SO_FORGEJO_HOSTS=git.example.test
  export RBW_FIXTURE="$SANDBOX/rbw"; mkdir -p "$RBW_FIXTURE"
  printf 'sekret-token' > "$RBW_FIXTURE/forgejo_repo_admin"
  cat > "$SANDBOX/bin/curl-fj" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$BATS_TEST_TMPDIR/fj.argv"
cat >> "$BATS_TEST_TMPDIR/fj.stdin"
[ ! -e "$BATS_TEST_TMPDIR/fj.fail" ] || { echo "curl: (22) The requested URL returned error: 502" >&2; exit 22; }
url=${*: -1}
# fj.gone-N: pulls/N is a 404; fj.private: so is the pull list, as for a repo the token cannot see
case $url in
  *'/pulls?'*) [ ! -e "$BATS_TEST_TMPDIR/fj.private" ] || { echo '{"message":"The target couldn'"'"'t be found."}'; echo "curl: (22) The requested URL returned error: 404" >&2; exit 22; }
    echo '[]'; exit 0 ;;
esac
[ ! -e "$BATS_TEST_TMPDIR/fj.gone-${url##*/pulls/}" ] && [ ! -e "$BATS_TEST_TMPDIR/fj.private" ] ||
  { echo '{"message":"The target couldn'"'"'t be found."}'; echo "curl: (22) The requested URL returned error: 404" >&2; exit 22; }
jq --argjson n "${url##*/pulls/}" '.number = $n' "$BATS_TEST_TMPDIR/fj.pr"
STUB
  chmod +x "$SANDBOX/bin/curl-fj"
  jq -cn --arg c "$(iso $((T0 - 7200)))" --arg m "$(iso $((T0 - 3600)))" \
    '{created_at: $c, merged_at: $m, additions: 3, deletions: 4, merge_commit_sha: "abc",
      head: {ref: "refs/pull/12/head", label: "fix/x"}}' > "$BATS_TEST_TMPDIR/fj.pr"
  jq -cn --arg a "$(iso $((T0 - 9000)))" --arg b "$(iso $((T0 - 6000)))" --arg c "$(iso $((T0 - 5000)))" \
    '[{conclusion: "failure", createdAt: $a}, {conclusion: "failure", createdAt: $b}, {conclusion: "success", createdAt: $c}]' > "$GHD/runs-#12.json"
  forgejo_outcome s1 12
}

# forgejo_outcome <session> <number>: session-outcomes lists the Forgejo PR as merged an hour ago
forgejo_outcome() {
  jq -cn --arg s "$1" --argjson n "$2" --arg at "$(iso $((T0 - 3600)))" \
    '{session_id: $s, prs: [{repo: "git.example.test/o/audio", number: $n, state: "MERGED", merged_at: $at}]}' \
    >> "$HOME/.agent/outcomes/game/2026-10.jsonl"
}

@test "review: a Forgejo PR is read through its API, not gh; its runs come from the ledger under #N, and the row keeps the outcomes' name" {
  stub_review
  stub_forgejo
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  assert_output --partial '1 PRs counted, 1 CI reds'
  run jq -c '[.repo, .number, .session_id, .ci_runs, .ci_red, .additions, .deletions]' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '["git.example.test/o/audio",12,"s1",2,1,3,4]'
  grep -q -- "^schedules-sync runs forgejo:o/audio --branch #12 --until $(iso $((T0 - 3600)))$" "$GHD/calls.log"
  run grep -c '^gh ' "$GHD/calls.log"
  assert_output 0
  grep -q 'https://git.example.test/api/v1/repos/o/audio/pulls/12' "$BATS_TEST_TMPDIR/fj.argv"
  # the token goes in on stdin, never argv
  grep -q sekret-token "$BATS_TEST_TMPDIR/fj.stdin"
  run grep -c sekret-token "$BATS_TEST_TMPDIR/fj.argv"
  assert_output 0
  # counted once: the outcomes' name is the row's key, so the next review has nothing to do
  BENCH_NOW=$((T0 + 60)) run "$SUBJECT" review
  assert_success
  run outcome
  assert_output NOOP
  [ "$(wc -l < "$FLEET_BENCH_DIR/pr-ci.jsonl")" -eq 1 ]
}

@test "review: two Forgejo PRs read the token once, and a token that cannot be read is asked for once" {
  stub_review
  stub_forgejo
  forgejo_outcome s2 13
  cp "$GHD/runs-#12.json" "$GHD/runs-#13.json"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  assert_output --partial '2 PRs counted, 2 CI reds'
  run grep -c '^rbw get' "$RBW_FIXTURE/calls.log"
  assert_output 1
  rm "$FLEET_BENCH_DIR/pr-ci.jsonl" "$RBW_FIXTURE/forgejo_repo_admin" "$RBW_FIXTURE/calls.log"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_failure
  assert_output --partial 'no token: FORGEJO_TOKEN unset'
  run grep -c '^rbw get' "$RBW_FIXTURE/calls.log"
  assert_output 1
}

@test "review: a Forgejo PR whose API read fails is FAILED, and the next run counts it" {
  stub_review
  stub_forgejo
  touch "$BATS_TEST_TMPDIR/fj.fail"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_failure
  assert_output --partial 'cannot count git.example.test/o/audio#12'
  [ ! -s "$FLEET_BENCH_DIR/pr-ci.jsonl" ]
  run outcome
  assert_output FAILED
  rm "$BATS_TEST_TMPDIR/fj.fail"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  assert_output --partial '1 PRs counted, 1 CI reds'
}

@test "review: a Forgejo PR its forge no longer has is named and left out, holds no cursor, and fails nothing; a 404 on the pull list too is FAILED" {
  stub_review
  stub_forgejo
  forgejo_outcome s2 13
  cp "$GHD/runs-#12.json" "$GHD/runs-#13.json"
  touch "$BATS_TEST_TMPDIR/fj.gone-13"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  assert_output --partial 'git.example.test/o/audio#13 left out: its forge says no such PR (pulls/13 is a 404)'
  assert_output --partial '1 PRs counted, 1 CI reds, 1 left out that their forge no longer has'
  refute_output --partial 'cannot count'
  run jq -c .number "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output 12
  run outcome
  assert_output WORKED
  [ "$(cat "$FLEET_BENCH_DIR/review.last")" -eq "$T0" ]
  # a token that cannot see the repo 404s the pull list as well: that is a failed read, not a lost PR
  rm "$FLEET_BENCH_DIR/pr-ci.jsonl"
  touch "$BATS_TEST_TMPDIR/fj.private"
  BENCH_NOW=$T0 run "$SUBJECT" review --days 1
  assert_failure
  assert_output --partial 'cannot count git.example.test/o/audio#12'
  assert_output --partial 'cannot count git.example.test/o/audio#13'
  refute_output --partial 'left out: its forge'
}

@test "review: a Forgejo host not listed gets no call, and a Forgejo repo the ledger does not sync is left out" {
  stub_review
  stub_forgejo
  SO_FORGEJO_HOSTS=git.other.test BENCH_NOW=$T0 run "$SUBJECT" review
  assert_failure
  assert_output --partial 'git.example.test is not in SO_FORGEJO_HOSTS'
  [ ! -e "$BATS_TEST_TMPDIR/fj.argv" ]
  touch "$GHD/unsynced"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  assert_output --partial 'is not in the run ledger'
  assert_output --partial '1 PRs left out: their repos are not in the run ledger (schedules-sync repos)'
}

@test "review: a PR of a repo that moved is read from the ledger under its new slug and keeps the slug it was recorded under (ar-9067)" {
  stub_review
  merged_pr s1 7 35
  echo o/r > "$GHD/unsynced"; echo n/r > "$GHD/moved"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  assert_output --partial '1 PRs counted'
  refute_output --partial 'left out'
  refute_output --partial 'o/r is not in the run ledger'
  grep -q -- "^schedules-sync runs n/r --branch b7 " "$GHD/calls.log"
  run jq -c '[.repo, .number, .ci_runs]' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '["o/r",7,1]'
}

@test "review: a PR of an unsynced repo GitHub cannot answer for is one it cannot count now, so a later run counts it (ar-9067)" {
  stub_review
  merged_pr s1 7 35
  echo o/r > "$GHD/unsynced"; echo n/r > "$GHD/moved"; touch "$GHD/api-fails"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_failure
  assert_output --partial 'cannot count'
  assert_output --partial 'o/r is not in the run ledger'
  refute_output --partial 'left out'
  rm "$GHD/api-fails"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  run jq -c '[.repo, .number]' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '["o/r",7]'
}

# sections_map: o/r has sections, its gate is the workflow file test.yml
sections_map() {
  export BENCH_PROJECT_MAP="$SANDBOX/project-map.json"
  jq -cn '{trackers: {_comment_wiring: "a string, not a tracker", plain: {lab: "x"},
    r: {sections: {repo: "o/r", gate: ".github/workflows/test.yml", roots: ["Assets/Games/*", "docs"]}}}}' > "$BENCH_PROJECT_MAP"
  echo '[]' > "$GHD/repo-prs.json"
}

# gate_runs_of <pr> <t offset>: on test.yml, a red run and a green one on head a and a green one on
# head b after main moved, each titled by its run-name; a red lint run titled "Tests", which is not the gate
gate_runs_of() {
  local s e; s=$(iso $((T0 - 3500))); e=$(iso $((T0 - 2900)))
  jq -cn --arg s "$s" --arg e "$e" '
    {createdAt: $s, startedAt: $s, updatedAt: $e} as $r
    | ".github/workflows/test.yml" as $t
    | [$r + {workflowName: "Tests (affected)", path: $t, conclusion: "failure", headSha: "a"},
       $r + {workflowName: "Tests (delta of 42)", path: $t, conclusion: "success", headSha: "a"},
       $r + {workflowName: "Tests (all)", path: $t, conclusion: "success", headSha: "b"},
       $r + {workflowName: "Tests", path: ".github/workflows/lint.yml", conclusion: "failure", headSha: "b"}]' > "$GHD/runs-b$1.json"
}

@test "review: a repo the run ledger does not sync is left out with a count, and one merged after its last sync waits, past the 24h window" {
  stub_review
  merged_pr s1 7 35
  touch "$GHD/unsynced"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  # a repo that did not move still says why it is left out
  assert_output --partial 'o/r is not in the run ledger'
  assert_output --partial '1 PRs left out: their repos are not in the run ledger (schedules-sync repos)'
  [ ! -s "$FLEET_BENCH_DIR/pr-ci.jsonl" ]
  # the ledger is asked up to the merge, so a run that ends just before it is in the count
  grep -q -- "^schedules-sync runs o/r --branch b7 --until $(iso $((T0 - 3600)))$" "$GHD/calls.log"
  # an unsynced repo holds no cursor
  [ "$(cat "$FLEET_BENCH_DIR/review.last")" -eq "$T0" ]
  rm "$GHD/unsynced"; touch "$GHD/later"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  assert_output --partial '1 PRs merged after the run ledger'"'"'s last sync, left for the next review'
  [ ! -s "$FLEET_BENCH_DIR/pr-ci.jsonl" ]
  [ "$(cat "$FLEET_BENCH_DIR/review.last")" -eq $((T0 - 3600)) ]
  # two days on, the held cursor still reaches it
  rm "$GHD/later"
  BENCH_NOW=$((T0 + 2 * 86400)) run "$SUBJECT" review
  assert_success
  run jq -sc 'map([.number, .ci_runs])' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[[7,1]]'
  [ "$(cat "$FLEET_BENCH_DIR/review.last")" -eq $((T0 + 2 * 86400)) ]
}

@test "review reaches back to its last pass: a failed night is counted by a later one, the first reads 24h, a held cursor reaches back BENCH_REVIEW_MAX_DAYS" {
  stub_review
  merged_pr s1 7 35
  merged_pr s2 8 35 -108000                                  # 30h ago: past the first window
  merged_pr s4 10 35 -$((10 * 86400))                        # 10 days ago
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  run jq -sc 'map(.number)' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[7]'
  [ "$(cat "$FLEET_BENCH_DIR/review.last")" -eq "$T0" ]
  # a failed night: #9 is not counted and holds the cursor at its merge
  merged_pr s3 9 35 3600
  touch "$GHD/fail"
  BENCH_NOW=$((T0 + 86400)) run "$SUBJECT" review
  assert_failure
  [ "$(cat "$FLEET_BENCH_DIR/review.last")" -eq $((T0 + 3600)) ]
  # two nights missed after it, and the next pass still counts #9
  rm "$GHD/fail"
  BENCH_NOW=$((T0 + 3 * 86400)) run "$SUBJECT" review
  assert_success
  run jq -sc 'map(.number) | sort' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[7,9]'
  # a cursor older than BENCH_REVIEW_MAX_DAYS (7) reads 7 days: #8 (4 days back) counts, #10 (13) does not
  echo 1 > "$FLEET_BENCH_DIR/review.last"
  BENCH_NOW=$((T0 + 3 * 86400)) run "$SUBJECT" review
  assert_success
  run jq -sc 'map(.number) | sort' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[7,8,9]'
  # --days reaches past it, and moves the cursor since its window covered it
  BENCH_NOW=$((T0 + 3 * 86400 + 60)) run "$SUBJECT" review --days 30
  assert_success
  run jq -sc 'map(.number) | sort' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[7,8,9,10]'
  [ "$(cat "$FLEET_BENCH_DIR/review.last")" -eq $((T0 + 3 * 86400 + 60)) ]
}

@test "review: a repo with sections gets each PR's sections and gate runs, a path in no root is other" {
  stub_review
  sections_map
  merged_pr s1 7 35 -3000
  gate_runs_of 7
  printf '%s\n' Assets/Games/Duel/A.cs Assets/Games/Duel/B.cs Assets/Games/Hub/C.cs docs/ops/x.md \
    Assets/Games/Loose.meta README.md > "$GHD/files-7"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  run jq -c '[.sections, .gate_runs, .gate_red, .gate_min, .green_lost, .ci_runs, .ci_red]' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[["Assets/Games/Duel","Assets/Games/Hub","docs","other"],3,1,30,1,4,2]'
}

@test "review: a repo with no sections makes no extra call and keeps its row shape" {
  stub_review
  merged_pr s1 7 35
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  run jq -c 'has("sections")' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output false
  run grep -cE '^gh (api|pr list)' "$GHD/calls.log"
  assert_output 0
}

@test "review: a PR no session claims is counted from the repo, once, with no session" {
  stub_review
  sections_map
  merged_pr s1 7 35
  merged_pr s1 8 10
  head -n 1 "$HOME/.agent/outcomes/game/2026-10.jsonl" > "$SANDBOX/o" && mv "$SANDBOX/o" "$HOME/.agent/outcomes/game/2026-10.jsonl"
  echo '[{"number":7},{"number":8}]' > "$GHD/repo-prs.json"
  docs_prs 7 8
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  run jq -sc 'sort_by(.number) | map([.number, .session_id])' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[[7,"s1"],[8,""]]'
  run "$SUBJECT" stats --json
  refute_output --partial '"session_id":""'
  # an unclaimed PR left for later holds the cursor at its own merge, and counts with no session
  merged_pr s1 9 10 -1800
  head -n 1 "$HOME/.agent/outcomes/game/2026-10.jsonl" > "$SANDBOX/o" && mv "$SANDBOX/o" "$HOME/.agent/outcomes/game/2026-10.jsonl"
  echo '[{"number":7},{"number":8},{"number":9}]' > "$GHD/repo-prs.json"
  docs_prs 9
  touch "$GHD/later"
  BENCH_NOW=$((T0 + 60)) run "$SUBJECT" review
  assert_success
  [ "$(cat "$FLEET_BENCH_DIR/review.last")" -eq $((T0 - 1800)) ]
  rm "$GHD/later"
  BENCH_NOW=$((T0 + 2 * 86400)) run "$SUBJECT" review
  assert_success
  run jq -sc 'sort_by(.number) | map([.number, .session_id])' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[[7,"s1"],[8,""],[9,""]]'
}

@test "a PR no session claims stays out of the KPIs" {
  mkdir -p "$FLEET_BENCH_DIR" "$HOME/.agent/outcomes/game"
  ci_row '{session_id: "s1", repo: "o/r", number: 7, merged_epoch: ($t - 60), ci_runs: 1, ci_red: 1}'
  ci_row '{session_id: "", repo: "o/r", number: 8, merged_epoch: ($t - 60), ci_runs: 1, ci_red: 9}'
  BENCH_NOW=$T0 run "$SUBJECT" kpi --json
  assert_success
  run jq -c '.ci_red_per_pr["7d"]' <<<"$output"
  assert_output 1
}

@test "review: a PR a session claims after it was counted takes that session; a recount keeps one outcomes dropped" {
  stub_review
  sections_map
  merged_pr s1 7 35
  merged_pr s1 8 35
  cp "$HOME/.agent/outcomes/game/2026-10.jsonl" "$SANDBOX/both"
  head -n 1 "$SANDBOX/both" > "$HOME/.agent/outcomes/game/2026-10.jsonl"
  echo '[{"number":7},{"number":8}]' > "$GHD/repo-prs.json"
  docs_prs 7 8
  BENCH_NOW=$T0 "$SUBJECT" review
  cp "$SANDBOX/both" "$HOME/.agent/outcomes/game/2026-10.jsonl"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  run jq -sc 'sort_by(.number) | map([.number, .session_id])' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[[7,"s1"],[8,"s1"]]'
  drop_sections
  : > "$HOME/.agent/outcomes/game/2026-10.jsonl"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  run jq -sc 'sort_by(.number) | map([.number, .session_id, .sections])' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[[7,"s1",["docs"]],[8,"s1",["docs"]]]'
}

@test "review: a recount killed part way leaves one row per PR" {
  stub_review
  sections_map
  merged_pr s1 7 35
  merged_pr s2 8 35
  echo '[]' > "$GHD/repo-prs.json"
  docs_prs 7 8
  BENCH_NOW=$T0 "$SUBJECT" review
  drop_sections
  # the second PR's file list kills this one review, as a timeout would; by pid, since the unit
  # tier runs other reviews beside it
  cat >> "$NOTES_FIXTURE/gh.script" <<'GH'
[ "$3" != 'repos/o/r/commits/sha8?per_page=100' ] || kill -TERM "$(cat "$D/pid")"
GH
  BENCH_NOW=$T0 run bash -c 'echo $$ > "$1"; exec "$2" review' _ "$GHD/pid" "$SUBJECT"
  assert_failure 143
  run jq -sc 'map(.number) | sort' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[7,8]'
}

@test "review: a sections repo's merges come from the PR store, refreshed first, only those merged in the window; a store it cannot refresh fails" {
  stub_review
  sections_map
  merged_pr s1 7 35
  echo '[{"number":7},{"number":9,"merged_at":"2020-01-01T00:00:00Z"}]' > "$GHD/repo-prs.json"
  docs_prs 7
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  run jq -sc 'map(.number)' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[7]'
  grep -q "^schedules-sync prs o/r --state merged --since $(iso $((T0 - 86400)))\$" "$GHD/calls.log"
  grep -q "^schedules-sync sync-prs --wait o/r\$" "$GHD/calls.log"
  # a boot catch-up: the store is hours stale, and the refresh brings it current
  touch "$GHD/prs-stale"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  [ ! -e "$GHD/prs-stale" ]
  # negative control: a store the refresh cannot bring current still fails the run
  touch "$GHD/prs-stale" "$GHD/sync-fails"
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_failure
  assert_output --partial 'HTTP 502'
  assert_output --partial 'older than 30m'
  run outcome
  assert_output FAILED
}

@test "review --days recounts rows from before sections and replaces them, and only those" {
  stub_review
  merged_pr s0 7 35 -200000                                  # two days back: outside the 24h window
  merged_pr s1 8 35
  BENCH_NOW=$T0 "$SUBJECT" review --days 3
  [ "$(wc -l < "$FLEET_BENCH_DIR/pr-ci.jsonl")" -eq 2 ]
  sections_map
  docs_prs 7 8
  BENCH_NOW=$T0 run "$SUBJECT" review
  assert_success
  run jq -sc 'sort_by(.number) | map([.number, .sections])' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[[7,null],[8,["docs"]]]'
  BENCH_NOW=$T0 run "$SUBJECT" review --days 3
  assert_success
  run jq -sc 'sort_by(.number) | map([.number, .sections])' "$FLEET_BENCH_DIR/pr-ci.jsonl"
  assert_output '[[7,["docs"]],[8,["docs"]]]'
  BENCH_NOW=$T0 run "$SUBJECT" review --days 3
  run outcome
  assert_output NOOP
  run "$SUBJECT" review --days soon
  assert_failure 2
}

@test "sections: joins each PR to the session claiming it now, splits a session's cost, and counts a PR in each section" {
  mkdir -p "$HOME/.agent/outcomes/game"
  jq -cn '{session_id: "s1", cost_usd: 10, tokens_total: 1000, time_use: {work_min: 40},
           prs: [{repo: "o/r", number: 1, state: "MERGED"}, {repo: "o/r", number: 2, state: "MERGED"},
                 {repo: "o/r", number: 9, state: "OPEN"}]}' > "$HOME/.agent/outcomes/game/2026-10.jsonl"
  # no price and no time_use: out of those means, never counted as free
  jq -cn '{session_id: "s2", cost_usd: null, tokens_total: 100, prs: [{repo: "o/r", number: 3, state: "MERGED"}]}' \
    >> "$HOME/.agent/outcomes/game/2026-10.jsonl"
  mkdir -p "$FLEET_BENCH_DIR"
  ci_row '{repo: "o/r", number: 1, session_id: "", merged_epoch: ($t - 60), sections: ["a", "b"], gate_runs: 2, gate_red: 1, gate_min: 60, green_lost: 1}'
  ci_row '{repo: "o/r", number: 2, session_id: "s1", merged_epoch: ($t - 60), sections: ["a"], gate_runs: 1, gate_red: 0, gate_min: 30, green_lost: 0}'
  ci_row '{repo: "o/r", number: 3, session_id: "", merged_epoch: ($t - 60), sections: ["b"], gate_runs: 0, gate_red: 0, gate_min: 0, green_lost: 0}'
  ci_row '{repo: "o/r", number: 4, session_id: "", merged_epoch: ($t - 864000), sections: ["a"], gate_runs: 1, gate_red: 1, gate_min: 900, green_lost: 0}'
  ci_row '{repo: "o/x", number: 5, session_id: "", merged_epoch: ($t - 60), ci_runs: 1, ci_red: 1}'
  BENCH_NOW=$T0 run "$SUBJECT" sections --json
  assert_success
  json=$output
  run jq -c '[.all.prs, .all.gated, .all.with_session, .all.first_try, .all.reds_per_pr, .all.gate_min_per_pr]' <<<"$json"
  assert_output '[3,2,3,0.5,0.5,45]'
  run jq -c '.sections | map([.section, .prs, .gated, .first_try, .green_lost, .cost_per_pr, .tokens_per_pr, .work_min_per_pr])' <<<"$json"
  assert_output '[["a",2,2,0.5,1,5,500,20],["b",2,1,0,1,5,300,20]]'
  BENCH_NOW=$T0 run "$SUBJECT" sections
  assert_line --partial '| All PRs | 3 | 0.5 |'
  assert_line --partial 'A PR counts in every section it touches'
  run "$SUBJECT" sections --days x
  assert_failure 2
}

@test "first_pass_share counts only PRs that ran a gate, so a repo with none cannot hide a red one" {
  mkdir -p "$FLEET_BENCH_DIR" "$HOME/.agent/outcomes/game"
  ci_row '{session_id: "s1", repo: "o/r", number: 1, merged_epoch: ($t - 60), ci_runs: 3, ci_red: 1, gate_runs: 1, gate_red: 0}'
  ci_row '{session_id: "s1", repo: "o/r", number: 2, merged_epoch: ($t - 60), ci_runs: 3, ci_red: 0, gate_runs: 2, gate_red: 1}'
  ci_row '{session_id: "s1", repo: "o/x", number: 3, merged_epoch: ($t - 60), ci_runs: 1, ci_red: 0}'
  ci_row '{session_id: "s1", repo: "o/x", number: 4, merged_epoch: ($t - 60), ci_runs: 1, ci_red: 0}'
  ci_row '{session_id: "s1", repo: "o/x", number: 5, merged_epoch: ($t - 60), ci_runs: 0, ci_red: 0}'
  ci_row '{session_id: "s1", repo: "o/r", number: 6, merged_epoch: ($t - 60), ci_runs: 2, ci_red: 0, gate_runs: 0, gate_red: 0}'
  BENCH_NOW=$T0 run "$SUBJECT" kpi --json
  assert_success
  run jq -c '.first_pass_share["7d"]' <<<"$output"
  assert_output 0.5
}

@test "scorecard and headline carry CI reds, and no review section" {
  stub_review
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  rowj 'session_id: "s1", phases_done: 1' > "$SNAP"; sample_at 0
  merged_pr s1 7 35
  jq -cn --arg b "$(iso $((T0 - 5000)))" '[{conclusion: "failure", createdAt: $b}]' > "$GHD/runs-b7.json"
  BENCH_NOW=$((T0 + 60)) run "$SUBJECT" scorecard
  assert_success
  BENCH_NOW=$((T0 + 60)) "$SUBJECT" review
  BENCH_NOW=$((T0 + 120)) run "$SUBJECT" headline
  assert_output --partial '1 failed CI runs before merge in 1 merged PRs'
  refute_output --partial 'review:'
  BENCH_NOW=$((T0 + 120)) "$SUBJECT" scorecard
  run cat "$HOME/lab/bench/latest.md"
  assert_output --partial '| 1 | - | - |'
  refute_output --partial 'Review sample'
}

# prs_fixture: open PRs, canned as the GraphQL search returns them, at T0; ages are hours before T0
prs_fixture() {
  iso() { date -u -d "@$((T0 - $1 * 3600))" +%Y-%m-%dT%H:%M:%SZ; }
  pr() { jq -cn --arg r "$1" --argjson d "$2" --arg c "$(iso "$3")" --arg u "$(iso "$4")" --arg m "$5" --arg k "$6" \
    '{ref: $r, title: "t \($r)", draft: $d, created: $c, updated: $u, mergeable: $m, checks: $k}'; }
  {
    pr o/r#1 false 100 30 MERGEABLE SUCCESS    # stranded: no item, idle 30h
    pr o/r#2 false 100 30 MERGEABLE FAILURE    # stranded too, its review item's session is gone
    pr o/r#3 false 100 30 MERGEABLE SUCCESS    # owned by a running item whose PR the human merges: never stranded or blocked
    pr o/r#4 false 10 5 CONFLICTING SUCCESS    # blocked: conflicts, idle 5h, no item
    pr o/r#5 false 10 5 MERGEABLE FAILURE      # red but its fix is queued: not blocked
    pr o/r#6 false 10 5 MERGEABLE PENDING      # blocked: checks pending 5h, even with a running owner
    pr o/r#7 false 10 2 MERGEABLE FAILURE      # red, idle only 2h: none yet
    pr o/r#8 true 100 90 MERGEABLE FAILURE     # a draft nobody works: aged, listed rather than dropped
    pr o/r#9 false 2000 900 MERGEABLE SUCCESS  # opened before the window, nobody works it: aged
    pr o/r#10 false 100 30 MERGEABLE FAILURE   # in open_pr: of a running item, as agent-land records it: none
    pr o/r#11 false 100 30 MERGEABLE FAILURE   # a review item listed after the running one: the running one owns it
    pr o/r#12 false 10 5 MERGEABLE SUCCESS     # blocked: green 5h and its running item never lands it
  } > "$SANDBOX/prs.jsonl"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/prs.jsonl" > "$SANDBOX/bin/prs-stub"
  chmod +x "$SANDBOX/bin/prs-stub"
  items_stub '{"slug":"a","state":"review","pr":"o/r#2"}' '{"slug":"b","state":"running","pr":"o/x#9 o/r#3","pr_owner":"human"}' \
    '{"slug":"c","state":"queued","pr":"o/r#5"}' '{"slug":"d","state":"running","pr":"o/r#6"}' '{"slug":"e","state":"queued"}' \
    '{"slug":"f","state":"running","pr":"o/p#1","open_pr":"o/r#10"}' '{"slug":"g","state":"running","pr":"o/r#11"}' \
    '{"slug":"h","state":"review","pr":"o/r#11"}' '{"slug":"i","state":"running","pr":"o/r#12"}'
  # mergeable-stub <ref>: the REST read of one PR, logged; answers $SANDBOX/mergeable/<N> (true, false or
  # null, as gh api --jq .mergeable prints), and fails with no file
  mkdir -p "$SANDBOX/mergeable"
  cat > "$SANDBOX/bin/mergeable-stub" <<STUB
#!/usr/bin/env bash
echo "\$1" >> "$SANDBOX/mergeable.log"
cat "$SANDBOX/mergeable/\${1##*#}"
STUB
  chmod +x "$SANDBOX/bin/mergeable-stub"
  export BENCH_PRS_CMD=prs-stub BENCH_ITEMS_CMD=items-stub BENCH_DONE_ITEMS_CMD=true BENCH_NOW=$T0 BENCH_MERGEABLE_CMD=mergeable-stub
}

# lane_fixture: three of the repo's open PRs through prs_search's own jq (a gh stand-in answers the graphql
# search), each idle 5h. #4017 is pending only on the Landing lane, which #4012 holds; #4012 is open and its own
# CI is still running (a stuck holder); #4020 waits on #3999, which is not open (a stale status).
lane_fixture() {
  local c=$(date -u -d "@$((T0 - 5 * 3600))" +%Y-%m-%dT%H:%M:%SZ)
  jq -cn --arg c "$c" '
    def lane($n): {context: "Landing lane", state: "PENDING", description: "waiting for lane, #\($n) holds it"};
    def node($n; $nodes): {number: $n, title: "t", isDraft: false, createdAt: $c, updatedAt: $c, mergeable: "MERGEABLE", isInMergeQueue: false,
      url: "u", headRefName: "b\($n)", headRefOid: "s\($n)", repository: {nameWithOwner: "o/ucp"},
      commits: {nodes: [{commit: {committedDate: $c, statusCheckRollup: {state: "PENDING", contexts: {totalCount: ($nodes | length), nodes: $nodes}}}}]}};
    {data: {search: {pageInfo: {hasNextPage: false}, nodes: [
      node(4017; [{name: "Checks (harness)", status: "COMPLETED"}, lane(4012)]),
      node(4012; [{name: "Checks (harness)", status: "IN_PROGRESS"}]),
      node(4020; [lane(3999)])]}}}' > "$SANDBOX/search.json"
  # gh api graphql --paginate ... --jq <expr>: the file read through the expression, as gh does
  printf '#!/usr/bin/env bash\nwhile [ $# -gt 0 ]; do [ "$1" = --jq ] && q=$2; shift; done\njq -c "$q" "%s"\n' "$SANDBOX/search.json" > "$SANDBOX/bin/gh"
  chmod +x "$SANDBOX/bin/gh"
  items_stub '{"slug":"z","state":"done"}'
  ss_answer repos.out '[]'   # the native search reads the Forgejo repos too: none here
  export BENCH_PRS_CMD= BENCH_ITEMS_CMD=items-stub BENCH_DONE_ITEMS_CMD=true BENCH_NOW=$T0 BENCH_MERGEABLE_CMD=true
}

@test "prs: a PR pending only on the Landing lane another open PR holds is not blocked as CI that never started; a stuck holder, or a holder no longer open, still is (ar-10620)" {
  lane_fixture
  run "$SUBJECT" prs --json
  assert_success
  # the head each PR's checks were read at, which adopt-prs holds it to
  assert_equal "$(jq -c '[.prs[].head]' <<<"$output")" '["s4017","s4012","s4020"]'
  [ "$(jq -c '[.prs[] | [.ref, .checks, .lane_holder, .class]]' <<<"$output")" = \
    '[["o/ucp#4017","LANE",4012,"none"],["o/ucp#4012","PENDING",null,"blocked"],["o/ucp#4020","PENDING",null,"blocked"]]' ]
  run "$SUBJECT" prs
  assert_success
  assert_line --partial 'o/ucp#4012 idle 5h, no item, checks pending'
  refute_output --partial 'o/ucp#4017 idle'
  # NEGATIVE CONTROL: the same wait with the holder's own PR gone from the open list pages as before
  jq -c '.data.search.nodes |= map(select(.number != 4012))' "$SANDBOX/search.json" > "$SANDBOX/s2" && mv "$SANDBOX/s2" "$SANDBOX/search.json"
  run "$SUBJECT" prs --json
  [ "$(jq -c '[.prs[] | [.ref, .class]]' <<<"$output")" = '[["o/ucp#4017","blocked"],["o/ucp#4020","blocked"]]' ]
}

@test "prs --check queued: a PR in GitHub's merge queue past pr_queued_h_max since its enqueue is RED, read from the search's mergeQueueEntry (ar-10559)" {
  lane_fixture
  # #6074's shape: green, its last commit 5h old and enqueued then, behind a red merge group; #6080 was
  # enqueued 2h ago, #6081 reads in the queue before its entry does
  jq -c --arg q5 "$(date -u -d "@$((T0 - 5 * 3600))" +%FT%TZ)" --arg q2 "$(date -u -d "@$((T0 - 2 * 3600))" +%FT%TZ)" '
    def queued($n; $at): .data.search.nodes[0] + {number: $n, isInMergeQueue: true, mergeQueueEntry: (if $at then {enqueuedAt: $at} else null end),
      commits: {nodes: [{commit: {committedDate: $q5, statusCheckRollup: {state: "SUCCESS", contexts: {totalCount: 0, nodes: []}}}}]}};
    .data.search.nodes = [queued(6074; $q5), queued(6080; $q2), queued(6081; null)]' "$SANDBOX/search.json" > "$SANDBOX/s2"
  mv "$SANDBOX/s2" "$SANDBOX/search.json"
  run "$SUBJECT" prs --check queued
  assert_failure 1
  assert_output $'1 queued PR\nRED o/ucp#6074 idle 5h, no item, in the merge queue 5h: t'
  # NEGATIVE CONTROLS: none of the three is blocked or stranded, and a bound past its age clears it
  run "$SUBJECT" prs --check blocked
  assert_success
  printf 'pr_queued_h_max=6\n' >> "$KPI_THRESHOLDS"
  run "$SUBJECT" prs --check queued
  assert_success
  assert_output ''
}

@test "prs --check: a PR no live item owns is stranded after a day idle, one that cannot land and nobody works, or green that its running item never lands, is blocked after 4h" {
  prs_fixture
  run "$SUBJECT" prs --json
  assert_success
  [ "$(jq -c '[.prs[] | [.ref, .class]]' <<<"$output")" = \
    '[["o/r#1","stranded"],["o/r#2","stranded"],["o/r#3","none"],["o/r#4","blocked"],["o/r#5","none"],["o/r#6","blocked"],["o/r#7","none"],["o/r#8","aged"],["o/r#9","aged"],["o/r#10","none"],["o/r#11","none"],["o/r#12","blocked"]]' ]
  [ "$(jq -c '.prs[] | select(.ref == "o/r#11") | .owner' <<<"$output")" = '{"slug":"g","state":"running"}' ]
  # the read is also the bench store's report, which dispatch's adopt-prs acts on
  assert_equal "$(jq -c '.prs' "$FLEET_BENCH_DIR/prs.json")" "$(jq -c '.prs' <<<"$output")"
  run "$SUBJECT" prs
  assert_success
  assert_line --partial 'open PRs: 12,'
  assert_line 'stranded: 2'
  assert_line '  o/r#4 idle 5h, no item, conflicts: t o/r#4'
  run "$SUBJECT" prs --check stranded
  assert_failure 1
  assert_line '2 stranded PRs'
  assert_line 'RED o/r#2 idle 30h, item a (review), checks red: t o/r#2'
  assert_line 'RED o/r#1 idle 30h, no item: t o/r#1'
  run "$SUBJECT" prs --check blocked
  assert_failure 1
  assert_line 'RED o/r#4 idle 5h, no item, conflicts: t o/r#4'
  assert_line 'RED o/r#6 idle 5h, item d (running), checks pending: t o/r#6'
  assert_line 'RED o/r#12 idle 5h, item i (running), green, not landed: t o/r#12'
  # the bounds come from kpi-thresholds: a stranded bound past a red PR's age leaves it to blocked
  printf 'pr_idle_h_max=48\npr_blocked_h_max=6\n' >> "$KPI_THRESHOLDS"
  run "$SUBJECT" prs --check blocked
  assert_output $'1 blocked PR\nRED o/r#2 idle 30h, item a (review), checks red: t o/r#2'
  # NEGATIVE CONTROL: with both bounds past every PR's age, nothing trips
  echo pr_blocked_h_max=48 >> "$KPI_THRESHOLDS"
  for c in stranded blocked; do
    run "$SUBJECT" prs --check "$c"
    assert_success
    assert_output ''
  done
  run "$SUBJECT" prs --check
  assert_failure 2
  export BENCH_PRS_CMD=false
  run "$SUBJECT" prs --check stranded
  assert_failure 2
  assert_output --partial 'unreadable:'
}

@test "prs: an item returned to its board row still owns its PR while that row is open; a closed row, or a done queue or board that cannot be read, does not (ar-12038)" {
  prs_fixture
  # #7086's shape: its item went back to its row behind an ask, closed done cancelled returned
  printf '#!/usr/bin/env bash\necho "$*" >> "%s"\necho %q\n' "$SANDBOX/done.log" \
    '{"slug":"r1","state":"done","status":"cancelled","end_reason":"returned","pr":"o/r#1","row":"agent-runtime:ar-1","profile":"personal"}' > "$SANDBOX/bin/done-stub"
  # notes --profile P board --json --id K: the row as the board reads it, its state from $SANDBOX/row-state
  echo open > "$SANDBOX/row-state"
  cat > "$SANDBOX/bin/notes" <<STUB
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/notes.log"
state=\$(cat "$SANDBOX/row-state")
[ -n "\$state" ] || exit 1
echo "{\\"rows\\":[{\\"id\\":\\"ar-1\\",\\"project\\":\\"agent-runtime\\",\\"state\\":\\"\$state\\"}]}"
STUB
  chmod +x "$SANDBOX/bin/done-stub" "$SANDBOX/bin/notes"
  export BENCH_DONE_ITEMS_CMD=done-stub
  run "$SUBJECT" prs --json
  assert_success
  assert_equal "$(jq -c '.prs[] | select(.ref == "o/r#1") | [.class, .owner.returned]' <<<"$output")" '["none","agent-runtime:ar-1"]'
  # it reads the done days of the PR window (30d by default), and the row in the item's profile
  assert_equal "$(cat "$SANDBOX/done.log")" "--keys slug state status end_reason pr open_pr pr_owner tags merge_ask row profile --since $(date -d "@$((T0 - 30 * 86400))" +%F)"
  assert_equal "$(cat "$SANDBOX/notes.log")" '--profile personal board --json --id ar-1'
  run "$SUBJECT" prs
  assert_success
  assert_line 'stranded: 1'
  # NEGATIVE CONTROL: a row closed or dropped since never reopens its item, so its PR strands
  echo done > "$SANDBOX/row-state"
  run "$SUBJECT" prs --json
  assert_success
  assert_equal "$(jq -c '.prs[] | select(.ref == "o/r#1") | [.class, .owner]' <<<"$output")" '["stranded",null]'
  # NEGATIVE CONTROL: read as no owner, its PR would go to adopt-prs, so an unreadable board or done queue fails
  : > "$SANDBOX/row-state"
  run "$SUBJECT" prs --json
  assert_failure
  assert_output --partial 'the board rows of the returned items cannot be read'
  export BENCH_DONE_ITEMS_CMD=false
  run "$SUBJECT" prs --json
  assert_failure
  assert_output --partial 'the done queue items cannot be read'
}

@test "prs --check blocked: a GitHub PR nobody works whose search mergeable reads UNKNOWN is read on its own: a conflict is RED, one GitHub is still computing is unreadable, never clear (ar-9893)" {
  prs_fixture
  iso() { date -u -d "@$((T0 - $1 * 3600))" +%Y-%m-%dT%H:%M:%SZ; }
  jq -cn --arg c "$(iso 10)" --arg u "$(iso 5)" \
    '{ref: "o/r#13", title: "t o/r#13", draft: false, created: $c, updated: $u, mergeable: "UNKNOWN", checks: "SUCCESS"}' >> "$SANDBOX/prs.jsonl"
  # in GitHub's merge queue: worked, never read on its own, never unread
  jq -cn --arg c "$(iso 10)" --arg u "$(iso 5)" \
    '{ref: "o/r#14", title: "t o/r#14", draft: false, created: $c, updated: $u, mergeable: "UNKNOWN", merge_queue: true, checks: "SUCCESS"}' >> "$SANDBOX/prs.jsonl"
  # the search's UNKNOWN that reads false (a conflict) on its own is blocked like any conflict
  echo false > "$SANDBOX/mergeable/13"
  run "$SUBJECT" prs --check blocked
  assert_failure 1
  assert_line 'RED o/r#4 idle 5h, no item, conflicts: t o/r#4'
  assert_line 'RED o/r#13 idle 5h, no item, conflicts: t o/r#13'
  refute_output --partial 'o/r#14'
  refute_output --partial 'GitHub has not computed'
  [ "$(cat "$SANDBOX/mergeable.log")" = 'o/r#13' ]
  # with no RED line, one GitHub is still computing (null) makes the pass unreadable, never clear
  grep -F -e '"o/r#13"' -e '"o/r#14"' "$SANDBOX/prs.jsonl" > "$SANDBOX/only13" && mv "$SANDBOX/only13" "$SANDBOX/prs.jsonl"
  echo null > "$SANDBOX/mergeable/13"
  run "$SUBJECT" prs --check blocked
  assert_failure 2
  assert_line --partial 'unreadable: GitHub has not computed whether o/r#13 conflict'
  # a read that fails is unreadable too
  rm "$SANDBOX/mergeable/13"
  run "$SUBJECT" prs --check blocked
  assert_failure 2
  assert_output --partial 'unreadable:'
  # past the read budget no read starts: the PR stays unread, so the pass is unreadable, never clear
  echo true > "$SANDBOX/mergeable/13"
  : > "$SANDBOX/mergeable.log"
  BENCH_MERGEABLE_BUDGET_S=0 run "$SUBJECT" prs --check blocked
  assert_failure 2
  assert_line --partial 'unreadable: GitHub has not computed whether o/r#13 conflict'
  [ ! -s "$SANDBOX/mergeable.log" ]
  # NEGATIVE CONTROL: read mergeable (true) on its own, the check is clear
  run "$SUBJECT" prs --check blocked
  assert_success
  assert_output ''
}

@test "prs: a Forgejo PR and its GitHub mirror's PR of one owner/repo#N are two refs; the item's bare ref owns only the Forgejo one, and the mirror's is class mirror (ar-9023)" {
  items_stub '{"slug":"w","state":"running","pr":"o/fj#44"}'
  export BENCH_PRS_CMD= BENCH_FORGEJO_CMD= BENCH_ITEMS_CMD=items-stub BENCH_DONE_ITEMS_CMD=true BENCH_NOW=$T0
  local c k
  c=$(date -u -d "@$((T0 - 100 * 3600))" +%FT%TZ) k=$(date -u -d "@$((T0 - 30 * 3600))" +%FT%TZ)
  # GitHub's search answers the mirror's own open #44 of the same owner/repo
  gh_script "$(printf 'jq -cn %q' "{ref: \"o/fj#44\", branch: \"m\", title: \"mirror\", draft: false, created: \"$c\", updated: \"$k\", commit: \"$k\", mergeable: \"MERGEABLE\", url: \"https://github.com/o/fj/pull/44\", checks: \"SUCCESS\"}")"
  ss_answer repos.out '[{"forge":"forgejo","host":"git.example","repo":"o/fj"}]'
  ss_answer prs.rc 2
  ss_answer prs.git.example_o_fj.rc 0
  printf '[{"number":44,"author":"o","branch":"fix/x","title":"forgejo","draft":false,"created_at":"%s","updated_at":"%s","url":"u","ci":"PASS"}]\n' "$c" "$k" > "$SS_FIXTURE/ss.prs.git.example_o_fj.out"
  run "$SUBJECT" prs --json
  assert_success
  [ "$(jq -c '[.prs[] | [.ref, .owner.slug, .class]]' <<<"$output")" = '[["o/fj#44",null,"mirror"],["git.example/o/fj#44","w","blocked"]]' ]
  # the mirror's PR is nobody's to land: never stranded, so adopt-prs and pr-stranded leave it
  run "$SUBJECT" prs --check stranded
  assert_success
  assert_output ''
  run "$SUBJECT" prs
  assert_line 'mirror: 1'
  assert_line '  o/fj#44 idle 30h, no item: mirror'
  # NEGATIVE CONTROL: with o/fj a GitHub repo, the same bare ref owns the GitHub PR again
  ss_answer repos.out '[{"forge":"github","repo":"o/fj"}]'
  run "$SUBJECT" prs --json
  assert_success
  [ "$(jq -c '[.prs[] | [.ref, .owner.slug, .class]]' <<<"$output")" = '[["o/fj#44","w","blocked"]]' ]
}

@test "prs: a PR of a project the human turned off is class off, so pr-stranded and pr-blocked never name it (ar-7109)" {
  prs_fixture
  iso() { date -u -d "@$((T0 - $1 * 3600))" +%Y-%m-%dT%H:%M:%SZ; }
  jq -cn --arg c "$(iso 100)" --arg u "$(iso 30)" '{ref: "o/game#1", title: "t", draft: false, created: $c, updated: $u, mergeable: "CONFLICTING", checks: "FAILURE"}' > "$SANDBOX/prs.jsonl"
  jq -cn --arg c "$(iso 100)" --arg u "$(iso 30)" '{ref: "o/r#1", title: "t", draft: false, created: $c, updated: $u, mergeable: "MERGEABLE", checks: "SUCCESS"}' >> "$SANDBOX/prs.jsonl"
  DISPATCH_OFF_PROJECTS=game run "$SUBJECT" prs --json
  assert_success
  [ "$(jq -c '[.prs[] | [.ref, .class]]' <<<"$output")" = '[["o/game#1","off"],["o/r#1","stranded"]]' ]
  DISPATCH_OFF_PROJECTS=game run "$SUBJECT" prs --check stranded
  assert_output $'1 stranded PR\nRED o/r#1 idle 30h, no item: t'
  DISPATCH_OFF_PROJECTS=game run "$SUBJECT" prs
  assert_line 'off: 1'
  # NEGATIVE CONTROL: with the project on, the same PR is stranded again
  run "$SUBJECT" prs --check stranded
  assert_failure 1
  assert_line '2 stranded PRs'
}

@test "prs: a PR of a client's project this machine hides is class off, so pr-blocked never names the human's work PR (ar-9893)" {
  prs_fixture
  iso() { date -u -d "@$((T0 - $1 * 3600))" +%Y-%m-%dT%H:%M:%SZ; }
  jq -cn --arg c "$(iso 100)" --arg u "$(iso 9)" '{ref: "Client/work#1187", title: "t", draft: false, created: $c, updated: $u, mergeable: "CONFLICTING", checks: "SUCCESS"}' > "$SANDBOX/prs.jsonl"
  jq -cn --arg c "$(iso 100)" --arg u "$(iso 9)" '{ref: "o/r#4", title: "t", draft: false, created: $c, updated: $u, mergeable: "CONFLICTING", checks: "SUCCESS"}' >> "$SANDBOX/prs.jsonl"
  export BENCH_PROJECT_MAP="$SANDBOX/client-map.json" PROJECT_MACHINE_PROFILE=personal
  jq -n '{paths: {"/x/work": "work", "/x/r": "r"}, clients: {acme: {profile: "acme"}},
    trackers: {work: {github: "Client/work", client: "acme", prsOnly: true}, r: {github: "o/r"}}}' > "$BENCH_PROJECT_MAP"
  run "$SUBJECT" prs --json
  assert_success
  [ "$(jq -c '[.prs[] | [.ref, .class]]' <<<"$output")" = '[["Client/work#1187","off"],["o/r#4","blocked"]]' ]
  run "$SUBJECT" prs --check blocked
  assert_output $'1 blocked PR\nRED o/r#4 idle 9h, no item, conflicts: t'
  # NEGATIVE CONTROL: on the client's own machine the project is listed, and its PR is blocked again
  PROJECT_MACHINE_PROFILE=acme run "$SUBJECT" prs --check blocked
  assert_failure 1
  assert_line '2 blocked PRs'
}

@test "prs: idle counts from the last commit, so a comment or CI churn does not reset it (ar-4470)" {
  prs_fixture
  # o/r#1 was last updated 30h ago; a commit 2h ago makes it a live PR, a comment 1h ago on a 30h-old commit does not
  iso() { date -u -d "@$((T0 - $1 * 3600))" +%Y-%m-%dT%H:%M:%SZ; }
  jq -cn --arg c "$(iso 100)" --arg u "$(iso 1)" --arg k "$(iso 30)" \
    '{ref: "o/r#20", title: "t", draft: false, created: $c, updated: $u, commit: $k, mergeable: "MERGEABLE", checks: "SUCCESS"}' > "$SANDBOX/prs.jsonl"
  jq -cn --arg c "$(iso 100)" --arg u "$(iso 1)" --arg k "$(iso 2)" \
    '{ref: "o/r#21", title: "t", draft: false, created: $c, updated: $u, commit: $k, mergeable: "MERGEABLE", checks: "SUCCESS"}' >> "$SANDBOX/prs.jsonl"
  run "$SUBJECT" prs --json
  assert_success
  [ "$(jq -c '[.prs[] | [.ref, .idle_h, .class]]' <<<"$output")" = '[["o/r#20",30,"stranded"],["o/r#21",2,"none"]]' ]
}

@test "prs --check aged lists a draft or a PR past the window that no live item works, and not one a running item owns" {
  prs_fixture
  run "$SUBJECT" prs --check aged
  assert_failure 1
  assert_line '2 aged PRs'
  assert_line 'RED o/r#9 idle 900h, no item: t o/r#9'
  assert_line 'RED o/r#8 idle 90h, no item, checks red: t o/r#8'
  # NEGATIVE CONTROL: a running item on the old PR takes it out of the class
  items_stub '{"slug":"w","state":"running","pr":"o/r#9"}' '{"slug":"x","state":"queued","pr":"o/r#8"}'
  run "$SUBJECT" prs --check aged
  assert_success
  assert_output ''
}

@test "prs reads the open PRs of the Forgejo repos in the PR store, with checks mapped and mergeable unknown (ar-4470)" {
  items_stub
  export BENCH_PRS_CMD= BENCH_DONE_ITEMS_CMD=true BENCH_NOW=$T0
  gh_script 'true'   # GitHub's search finds no open PR: only the Forgejo ones count here
  # #7 is the owner's; #8 is a bot's, which is not the fleet's to land and so never listed
  ss_answer repos.out '[{"forge":"github","repo":"o/gh"},{"forge":"forgejo","host":"git.example","repo":"o/fj"}]'
  ss_answer prs.rc 2
  ss_answer prs.git.example_o_fj.rc 0
  printf '[{"number":7,"author":"o","branch":"fix/x","title":"bump x","draft":false,"created_at":"%s","updated_at":"%s","url":"u","ci":"FAIL"},{"number":8,"author":"renovate","branch":"renovate/y","title":"bump y","draft":false,"created_at":"%s","updated_at":"%s","url":"u","ci":"PASS"}]\n' \
    "$(date -u -d "@$((T0 - 400 * 3600))" +%FT%TZ)" "$(date -u -d "@$((T0 - 300 * 3600))" +%FT%TZ)" \
    "$(date -u -d "@$((T0 - 400 * 3600))" +%FT%TZ)" "$(date -u -d "@$((T0 - 300 * 3600))" +%FT%TZ)" > "$SS_FIXTURE/ss.prs.git.example_o_fj.out"
  run "$SUBJECT" prs --json
  assert_success
  [ "$(jq -c '[.prs[] | [.ref, .idle_h, .checks, .mergeable, .class]]' <<<"$output")" = '[["git.example/o/fj#7",300,"FAILURE","UNKNOWN","stranded"]]' ]
  # a store that cannot be read is unreadable, never an empty list
  rm -f "$SS_FIXTURE"/ss.prs.*
  ss_answer repos.out '[{"forge":"forgejo","host":"h","repo":"o/fj"}]'
  ss_answer prs.rc 1
  run "$SUBJECT" prs --check aged
  assert_failure 2
  assert_output --partial 'unreadable:'
}

@test "prs lists a pushed branch no open or merged PR owns, salvage/* marked, and not a merged or owned or fresh one (ar-4470)" {
  items_stub
  export BENCH_PRS_CMD=true BENCH_DONE_ITEMS_CMD=true BENCH_NOW=$T0
  local origin="$SANDBOX/o.git" clone="$SANDBOX/c" old new
  git init -q --bare -b main "$origin"
  git init -q -b main "$clone"
  git -C "$clone" -c user.name=t -c user.email=t@e commit -q --allow-empty -m seed
  git -C "$clone" remote add origin "https://example.com/o/r.git"
  git -C "$clone" fetch -q "$origin" 2>/dev/null || true
  git -C "$clone" update-ref refs/remotes/origin/main main
  git -C "$clone" symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/main
  # committed in UTC-8: the branch listing must read an offset date, which jq's date parser would refuse
  old="@$((T0 - 100 * 3600)) -0800"
  new="@$((T0 - 2 * 3600)) -0800"
  mkbranch() { # <name> <git date>
    GIT_AUTHOR_DATE=$2 GIT_COMMITTER_DATE=$2 git -C "$clone" -c user.name=t -c user.email=t@e commit -q --allow-empty -m "$1" --only
    git -C "$clone" update-ref "refs/remotes/origin/$1" HEAD
    git -C "$clone" reset -q --hard main
  }
  mkbranch salvage/a "$old"
  mkbranch loose "$old"
  mkbranch owned "$old"
  mkbranch squashed "$old"
  mkbranch fresh "$new"
  git -C "$clone" update-ref refs/remotes/origin/merged main
  printf '{"paths":{"%s":"r"}}\n' "$clone" > "$SANDBOX/map.json"
  export BENCH_PROJECT_MAP="$SANDBOX/map.json" BENCH_BRANCHES_CMD=
  # o/r is a Forgejo repo here: the store names it host/owner/repo, so asking for o/r would read as unsynced
  ss_answer repos.out '[{"forge":"forgejo","host":"git.example","repo":"o/r"}]'
  ss_answer prs.rc 3
  ss_answer prs.git.example_o_r.rc 0
  jq -cn --arg s "$(git -C "$clone" rev-parse refs/remotes/origin/squashed)" \
    '[{branch: "owned", state: "OPEN", head_sha: "x"}, {branch: "squashed", state: "MERGED", head_sha: $s},
      {branch: null, state: "OPEN", head_sha: "y"}, {branch: null, state: "MERGED", head_sha: "z"}]' > "$SS_FIXTURE/ss.prs.git.example_o_r.out"
  # the null branches are PRs whose head branch was deleted: they name no branch and must not abort the read
  run "$SUBJECT" prs --check branches
  assert_failure 1
  assert_line '2 unowned branches'
  assert_line 'RED o/r salvage/a (salvage) idle 100h'
  assert_line 'RED o/r loose (pushed) idle 100h'
  refute_output --partial 'r owned'
  refute_output --partial 'r fresh'
  refute_output --partial 'r merged'
  refute_output --partial 'r squashed'
  # a repo the PR store does not sync lists nothing: without its PRs every branch would read unowned
  rm -f "$SS_FIXTURE"/ss.prs.*
  ss_answer repos.out '[]'
  ss_answer prs.rc 3
  run "$SUBJECT" prs --check branches
  assert_success
  assert_output ''
}

@test "prs lists the 20 oldest unowned branches and counts the rest, --check branches all of them (ar-4470)" {
  prs_fixture
  cat > "$SANDBOX/bin/branches-stub" <<'STUB'
#!/usr/bin/env bash
for i in $(seq 1 22); do printf '{"repo":"o/r","branch":"b%s","sha":"s","commit":"2026-01-01T00:00:00Z","kind":"pushed"}\n' "$i"; done
STUB
  chmod +x "$SANDBOX/bin/branches-stub"
  export BENCH_BRANCHES_CMD=branches-stub   # on PATH: the sandbox path has a space
  run "$SUBJECT" prs
  assert_success
  assert_line 'unowned branches (land, open a PR or delete): 22'
  assert_line '  and 2 more: fleet-bench prs --check branches'
  [ "$(grep -c '^  o/r b' <<<"$output")" = 20 ]
  run "$SUBJECT" prs --check branches
  [ "$(grep -c '^RED o/r b' <<<"$output")" = 22 ]
}
