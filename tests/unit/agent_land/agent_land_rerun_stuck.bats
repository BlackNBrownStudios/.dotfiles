#!/usr/bin/env bats
# agent-land: a re-run GitHub took but never started (rerun_stuck), a first run whose job never starts on a workflow the base has since fixed (stale_workflow_run), and no "checks: green" while the base's required check is missing (green_held).
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'

# PR #4530: `gh run rerun --failed` on run 46930091495 set its startedAt to the request and its status to
# queued, but attempt 2 never came; the watch listed only the passed checks and the job list held only
# attempt 1's jobs, done before the request, gate failed among them (2026-12-02, ar-7472).
PASSED_ONLY='[{"name":"shard weights","bucket":"pass","workflow":"shell tests"},{"name":"ui tier","bucket":"pass","workflow":"shell tests"}]'
GATE_RULE='[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}}]'

# stuck_run <seconds ago>: run 46930091495 of shell tests, queued at attempt 1 since that many seconds
stuck_run() { printf '[{"databaseId":46930091495,"status":"queued","workflowName":"shell tests","attempt":1,"startedAt":"%s"}]' "$(date -u -d "-$1 sec" +%FT%TZ)"; }

# run_jobs <json>: what `gh run view <id> --json jobs` prints for any run; every other gh call goes to
# common.bash's stub, which this wraps.
run_jobs() {
  printf '%s\n' "$1" >"$NOTES_FIXTURE/run.jobs"
  [ -f "$NOTES_FIXTURE/gh.main" ] || mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<'EOF'
if [ "$1 $2" = 'run view' ]; then printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/run.jobs"; exit 0; fi
. "$NOTES_FIXTURE/gh.main"
EOF
}

# old_jobs: attempt 1's jobs, all completed 40 minutes ago, gate and a rust crate failed
old_jobs() {
  local done
  done=$(date -u -d '-40 min' +%FT%TZ)
  run_jobs "$(printf '{"jobs":[{"name":"shard weights","status":"completed","conclusion":"success","completedAt":"%s"},{"name":"rust (crates)","status":"completed","conclusion":"failure","completedAt":"%s"},{"name":"gate","status":"completed","conclusion":"failure","completedAt":"%s"}]}' "$done" "$done" "$done")"
}

@test "a re-run that never started, past the budget: stops at checks naming the run, the wait and its failed jobs, never green or merged (ar-7472, #4530 replay)" {
  echo "$GATE_RULE" >"$NOTES_FIXTURE/rules.json"
  printf '%s\n' "$PASSED_ONLY" >"$NOTES_FIXTURE/checks.cancelled"
  stuck_run 1800 >"$NOTES_FIXTURE/runs.open"
  old_jobs
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: the re-run of shell tests run 46930091495, asked for 30m ago, never started: it is still attempt 1 with no new job, past the 9.5m CI budget, so its failed jobs stand: rust (crates), gate. gh run cancel 46930091495, then gh run rerun 46930091495 --failed'
  refute_output --partial 'checks: green'
  refute_output --partial 'never registered'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a re-run not started yet inside the budget: it says so and waits, then lands once the new attempt runs and passes (ar-7472)" {
  printf '%s\n' "$PASSED_ONLY" "$PASSED_ONLY" "$PASSED_ONLY" >"$NOTES_FIXTURE/checks.cancelled"
  { stuck_run 60; echo; echo '[{"databaseId":46930091495,"status":"in_progress","workflowName":"shell tests","attempt":2}]'; } >"$NOTES_FIXTURE/runs.open"
  old_jobs
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'has not started (still attempt 1, no new job); waiting up to 9.5m'
  assert_line 'landed #42'
  run grep -c '^sleep 60$' "$LOG"
  assert_output 2
}

@test "a queued first run whose jobs have not run is no stuck re-run: it lands as before (ar-7472, negative control)" {
  printf '%s\n' "$PASSED_ONLY" >"$NOTES_FIXTURE/checks.cancelled"
  stuck_run 1800 >"$NOTES_FIXTURE/runs.open"
  run_jobs '{"jobs":[{"name":"gate","status":"queued","conclusion":null,"completedAt":null}]}'
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'never started'
  refute_output --partial 'has not started'
  assert_line 'landed #42'
}

@test "a timed-out watch whose rollup passes without the required gate is never green: it stops at checks naming gate, never merged (ar-7472)" {
  echo "$GATE_RULE" >"$NOTES_FIXTURE/rules.json"
  twin_rollup "$(twin_entry 'shard weights' 'shell tests' SUCCESS 100 7)" "$(twin_entry 'gate guard' 'gate guard' SUCCESS 101 8)"
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: required check gate never registered on the head'
  refute_output --partial 'checks: green'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a timed-out watch whose rollup passes beside an open re-run lands: a check left IN_PROGRESS keeps its run open (ar-7472 review)" {
  echo "$GATE_RULE" >"$NOTES_FIXTURE/rules.json"
  twin_rollup "$(twin_entry 'gate' 'shell tests' SUCCESS 100 7)"
  echo '[{"databaseId":100,"status":"in_progress","workflowName":"shell tests","attempt":2}]' >"$NOTES_FIXTURE/runs.open"
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'green so far'
  assert_line 'checks: green'
  assert_line 'landed #42'
}

# skill_lint_run: run 48000000001 of skill lint on the head, created 20 minutes ago at attempt 1 with its
# one job still queued, as a PR cut before #5113 waited on it (ar-8382). The rollup lists that job
# pending; gh run view lists it queued, gh api names its workflow file, and gh run cancel turns the
# rollup green, as the merged-up head's new run would. merged_at: the merged_at gh api prints for a base
# commit's PR (no merged PR when absent); pulls.fail: that read fails. The base commit 9a07c38c69 moves that job from
# the label no runner has to ubuntu-24.04.
skill_lint_run() {
  local made
  made=$(date -u -d '-20 min' +%FT%TZ)
  printf '[{"databaseId":48000000001,"status":"queued","workflowName":"skill lint","attempt":1,"createdAt":"%s","startedAt":"%s"}]\n' "$made" "$made" >"$NOTES_FIXTURE/runs.open"
  printf '{"statusCheckRollup":[{"name":"skill lint","workflowName":"skill lint","status":"QUEUED","conclusion":null,"detailsUrl":"https://github.com/o/r/actions/runs/48000000001/job/1"}]}\n' >"$NOTES_FIXTURE/checks.rollup"
  printf '{"statusCheckRollup":[{"name":"skill lint","workflowName":"skill lint","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://github.com/o/r/actions/runs/48000000002/job/2"}]}\n' >"$NOTES_FIXTURE/rollup.after"
  printf '{"jobs":[{"name":"skill lint","status":"queued","conclusion":null,"startedAt":"%s","completedAt":null}]}\n' "$made" >"$NOTES_FIXTURE/run.jobs"
  mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<'EOF'
case "$1 $2" in
'run view') printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/run.jobs"; exit 0 ;;
'run cancel') printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"; cp "$NOTES_FIXTURE/rollup.after" "$NOTES_FIXTURE/checks.rollup"; exit 0 ;;
'api repos/o/r/actions/runs/48000000001') printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"; echo .github/workflows/skill-lint.yml; exit 0 ;;
'api repos/o/r/commits/'*'/pulls') printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
  [ ! -f "$NOTES_FIXTURE/pulls.fail" ] || { echo 'gh: Server Error (HTTP 502)' >&2; exit 1; }
  cat "$NOTES_FIXTURE/merged_at" 2>/dev/null; exit 0 ;;
esac
. "$NOTES_FIXTURE/gh.main"
EOF
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  lint_workflow '^' no-such-label 2
  lint_workflow '' ubuntu-24.04 2
}

# lint_workflow <^ or nothing> <runner> <workers>: skill-lint.yml at 9a07c38c69's parent or at it, skill lint on RUNNER
# and another job, copies, whose step runs WORKERS
lint_workflow() {
  printf 'jobs:\n  lint:\n    name: skill lint\n    runs-on: %s\n    steps:\n      - run: lint\n  copies:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: jscpd --workers %s\n' "$2" "$3" \
    >"$NOTES_FIXTURE/show.9a07c38c69aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa$1:.github_workflows_skill-lint.yml"
}

@test "a first run whose job sat queued past the budget on a workflow the base fixed since: it is cancelled and the base merged up and pushed, then the new run lands (ar-8382)" {
  skill_lint_run
  # git log HEAD..origin/main -- <the workflow>: #5113, committed 5 minutes ago, after the run was created
  mkdir -p "$NOTES_FIXTURE/msg..github/workflows"
  printf '9a07c38c69aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa %s fix(ci): skill lint runs on the ubuntu-24.04 label (#5113)\n' "$(date -d '-5 min' +%s)" >"$NOTES_FIXTURE/msg..github/workflows/skill-lint.yml"
  date -u -d '-5 min' +%FT%TZ >"$NOTES_FIXTURE/merged_at"
  printf '%s\n' 0 2 >"$NOTES_FIXTURE/behind.seq"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'checks: skill lint run 48000000001 on the head has had its job skill lint queued 20m, past the 9.5m CI budget, and origin/main changed that job in .github/workflows/skill-lint.yml or what it calls after the run was created (9a07c38c69 fix(ci): skill lint runs on the ubuntu-24.04 label (#5113)): merging origin/main up for a run on the fixed workflow'
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
  assert_line 'checks: pushed the merge 0123456789abcdef of origin/main for skill lint run 48000000001, and cancelled it'
  assert_line 'landed #42'
  run grep -c '^gh run cancel 48000000001' "$LOG"
  assert_output 1
  run grep -c '^git merge -q --no-edit origin/main' "$LOG"
  assert_output 1
  run grep -c '^git push -q origin HEAD:refs/heads/' "$LOG"
  assert_output 1
  # the cancel waits for the push, so a merge that conflicts leaves the run standing
  run grep -nE '^git push -q origin HEAD:refs/heads/|^gh run cancel 48000000001' "$LOG"
  assert_line --index 0 --regexp ':git push '
  assert_line --index 1 --regexp ':gh run cancel 48000000001'
}

# playground #4255 lost two Checks runs, one with five of six jobs green, to #4257 (jscpd workers), which moved no job's
# runner (2026-12-31).
@test "a first run whose job sat queued past the budget while the base changed another job's step: no cancel, no merge, it waits on (ar-8382, ar-13309, negative control)" {
  skill_lint_run
  lint_workflow '^' ubuntu-24.04 2
  lint_workflow '' ubuntu-24.04 4
  mkdir -p "$NOTES_FIXTURE/msg..github/workflows"
  printf '9a07c38c69aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa %s fix(ci): jscpd runs four workers (#4257)\n' "$(date -d '-5 min' +%s)" >"$NOTES_FIXTURE/msg..github/workflows/skill-lint.yml"
  date -u -d '-5 min' +%FT%TZ >"$NOTES_FIXTURE/merged_at"
  printf '%s\n' 0 2 >"$NOTES_FIXTURE/behind.seq"
  fake_sleep
  AGENT_LAND_CHECKS_WAIT_TIMEOUT=2 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: timed out waiting for checks after 2s'
  refute_output --partial 'merging origin/main up'
  run grep -c '^git log --format=%H %ct %s HEAD..origin/main -- .github/workflows/skill-lint.yml$' "$LOG"
  assert_output 1
  # both sides of the commit were read, so the run stands on the comparison and not on a failed read
  run grep -cE '^git show 9a07c38c69a+\^?:.github/workflows/skill-lint.yml$' "$LOG"
  assert_output 2
  run grep -cE '^gh run cancel|^git merge -q|^git push|^gh pr merge' "$LOG"
  assert_output 0
}

# PR #6990 (shape of ar-11458): the merge queue built the fix 30 minutes ago, before the run was created 20 minutes
# ago, and merged it 5 minutes ago. Its commit time reads as before the run; its PR's merged_at is after it.
@test "a workflow fix the merge queue built before the run and merged after it counts: the run is cancelled and the base merged up (ar-11462)" {
  skill_lint_run
  mkdir -p "$NOTES_FIXTURE/msg..github/workflows"
  printf '9a07c38c69aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa %s fix(ci): skill lint runs on the ubuntu-24.04 label (#6990)\n' "$(date -d '-30 min' +%s)" >"$NOTES_FIXTURE/msg..github/workflows/skill-lint.yml"
  date -u -d '-5 min' +%FT%TZ >"$NOTES_FIXTURE/merged_at"
  printf '%s\n' 0 2 >"$NOTES_FIXTURE/behind.seq"
  fake_sleep
  # bounded, so on the base, where the fix reads as before the run, the case fails rather than waits on
  AGENT_LAND_CHECKS_WAIT_TIMEOUT=30 run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'and origin/main changed that job in .github/workflows/skill-lint.yml or what it calls after the run was created (9a07c38c69 fix(ci): skill lint runs on the ubuntu-24.04 label (#6990)): merging origin/main up'
  assert_line 'checks: pushed the merge 0123456789abcdef of origin/main for skill lint run 48000000001, and cancelled it'
  assert_line 'landed #42'
  refute_output --partial 'dating it by its commit time'
  run grep -c '^gh api repos/o/r/commits/9a07c38c69aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/pulls' "$LOG"
  assert_output 1
  run grep -c '^gh run cancel 48000000001' "$LOG"
  assert_output 1
}

@test "a failed read of a base commit's PR is named and counts as no fix, never dated by its commit time: no cancel, it waits on (ar-11462)" {
  skill_lint_run
  mkdir -p "$NOTES_FIXTURE/msg..github/workflows"
  printf '9a07c38c69aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa %s fix(ci): skill lint runs on the ubuntu-24.04 label (#6990)\n' "$(date -d '-5 min' +%s)" >"$NOTES_FIXTURE/msg..github/workflows/skill-lint.yml"
  touch "$NOTES_FIXTURE/pulls.fail"
  printf '%s\n' 0 2 >"$NOTES_FIXTURE/behind.seq"
  fake_sleep
  AGENT_LAND_CHECKS_WAIT_TIMEOUT=2 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks: reading the PR of base commit 9a07c38c69 for a stale workflow failed: gh: Server Error (HTTP 502)'
  refute_output --partial 'merging origin/main up'
  run grep -cE '^gh run cancel|^git merge -q|^gh pr merge' "$LOG"
  assert_output 0
}

@test "a base commit with no PR and no (#N) in its subject is a direct push, dated by its commit time and said so (ar-11462)" {
  skill_lint_run
  mkdir -p "$NOTES_FIXTURE/msg..github/workflows"
  printf '9a07c38c69aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa %s fix(ci): skill lint runs on the ubuntu-24.04 label\n' "$(date -d '-5 min' +%s)" >"$NOTES_FIXTURE/msg..github/workflows/skill-lint.yml"
  printf '%s\n' 0 2 >"$NOTES_FIXTURE/behind.seq"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'checks: base commit 9a07c38c69 has no merged PR; dating it by its commit time'
  assert_line 'checks: pushed the merge 0123456789abcdef of origin/main for skill lint run 48000000001, and cancelled it'
  assert_line 'landed #42'
}

@test "a (#N) commit GitHub lists no merged PR for yet is a failed read, never dated by its commit time: no cancel (ar-11462)" {
  skill_lint_run
  mkdir -p "$NOTES_FIXTURE/msg..github/workflows"
  printf '9a07c38c69aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa %s fix(ci): skill lint runs on the ubuntu-24.04 label (#6990)\n' "$(date -d '-5 min' +%s)" >"$NOTES_FIXTURE/msg..github/workflows/skill-lint.yml"
  printf '%s\n' 0 2 >"$NOTES_FIXTURE/behind.seq"
  fake_sleep
  AGENT_LAND_CHECKS_WAIT_TIMEOUT=2 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks: reading the PR of base commit 9a07c38c69 for a stale workflow failed: GitHub lists no merged PR for it yet'
  refute_output --partial 'dating it by its commit time'
  run grep -cE '^gh run cancel|^git merge -q|^gh pr merge' "$LOG"
  assert_output 0
}
