#!/usr/bin/env bats
# .local/lib/pr-ci.sh: CI_JQ's infra and red_runs, over a PR's statusCheckRollup as gh returns it.
# 2026-11-25: #3516, #3538 and #3576 read red with every job cancelled at ~617s on starved runners and
# the aggregate `gate` failing on its cancelled needs; fleet-dispatch spent two fix-ci tries on each.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  # shellcheck source=../../.local/lib/pr-ci.sh
  . "$BATS_TEST_DIRNAME/../../.local/lib/pr-ci.sh"
}

# job <name> <conclusion> <run> <started> <completed> -> one check run of the rollup
job() {
  jq -cn --arg n "$1" --arg c "$2" --arg r "$3" --arg s "$4" --arg e "$5" '{__typename: "CheckRun", name: $n,
    workflowName: "shell tests", status: "COMPLETED", conclusion: $c, startedAt: $s, completedAt: $e,
    detailsUrl: "https://github.com/o/r/actions/runs/\($r)/job/1"}'
}

# verdict <check json>... -> "<ci> <infra> <red_runs>" for a PR whose rollup holds those checks
verdict() { jq -sc '{statusCheckRollup: .}' <<<"$(printf '%s\n' "$@")" | jq -r "$CI_JQ"' [ci, infra, red_runs] | map(tostring) | join(" ")'; }

@test "infra: every job cut at its timeout and the aggregate failing after them is the runners' red" {
  run verdict "$(job 'fast (1/2)' CANCELLED 7 2026-11-25T15:54:24Z 2026-11-25T16:04:41Z)" \
    "$(job 'fast (2/2)' TIMED_OUT 7 2026-11-25T15:54:24Z 2026-11-25T16:04:40Z)" \
    "$(job lint SUCCESS 7 2026-11-25T15:54:24Z 2026-11-25T15:55:00Z)" \
    "$(job gate FAILURE 7 2026-11-25T16:08:00Z 2026-11-25T16:08:04Z)"
  assert_output 'FAIL true 7'
}

@test "infra: one real failure beside the cancelled jobs is a code red" {
  # NEGATIVE CONTROL: ui failed while the shards still ran, so it is no aggregate of them
  run verdict "$(job 'fast (1/2)' CANCELLED 7 2026-11-25T15:54:24Z 2026-11-25T16:04:41Z)" \
    "$(job ui FAILURE 7 2026-11-25T15:54:30Z 2026-11-25T15:59:06Z)" \
    "$(job gate FAILURE 7 2026-11-25T16:08:00Z 2026-11-25T16:08:04Z)"
  assert_output 'FAIL false 7'
  run verdict "$(job ui FAILURE 7 2026-11-25T15:54:30Z 2026-11-25T15:59:06Z)" "$(job gate FAILURE 7 2026-11-25T16:08:00Z 2026-11-25T16:08:04Z)"
  assert_output 'FAIL false 7'
}

@test "infra: an aggregate reads only the cancelled jobs of its own run, and a status with no run is a code red" {
  run verdict "$(job 'fast (1/2)' CANCELLED 7 2026-11-25T15:54:24Z 2026-11-25T16:04:41Z)" \
    "$(job 'E2E Summary' FAILURE 8 2026-11-25T16:08:00Z 2026-11-25T16:08:04Z)"
  assert_output 'FAIL false 7,8'
  run verdict "$(job 'fast (1/2)' CANCELLED 7 2026-11-25T15:54:24Z 2026-11-25T16:04:41Z)" \
    '{"__typename": "StatusContext", "context": "ci/legacy", "state": "ERROR"}'
  assert_output 'FAIL false 7'
}

@test "infra: green and running are never infra" {
  run verdict "$(job lint SUCCESS 7 2026-11-25T15:54:24Z 2026-11-25T15:55:00Z)"
  assert_output 'PASS false -'
  run verdict "$(job 'fast (1/2)' CANCELLED 7 2026-11-25T15:54:24Z 2026-11-25T16:04:41Z)" \
    '{"__typename": "CheckRun", "name": "gate", "workflowName": "shell tests", "status": "IN_PROGRESS", "conclusion": "", "detailsUrl": "https://github.com/o/r/actions/runs/7/job/2"}'
  assert_output 'PENDING false 7'
}

@test "a second agent's review status is no CI: a failure verdict leaves ci green, any other status still counts (ar-5450)" {
  # agent-land --verdict fail posts a failure REVIEW_CONTEXT status; read as red Checks it drew fix-ci to a PR with nothing to fix
  run verdict "$(job lint SUCCESS 7 2026-11-25T15:54:24Z 2026-11-25T15:55:00Z)" \
    "{\"__typename\": \"StatusContext\", \"context\": \"$REVIEW_CONTEXT\", \"state\": \"FAILURE\"}"
  assert_output 'PASS false -'
  # NEGATIVE CONTROL: another status context failing is still a red
  run verdict "$(job lint SUCCESS 7 2026-11-25T15:54:24Z 2026-11-25T15:55:00Z)" \
    "{\"__typename\": \"StatusContext\", \"context\": \"${REVIEW_CONTEXT}er\", \"state\": \"FAILURE\"}"
  assert_output 'FAIL false -'
  # A Forgejo status (so_forgejo_checks' shape: name and context, no __typename) is dropped the same way
  run verdict "$(job lint SUCCESS 7 2026-11-25T15:54:24Z 2026-11-25T15:55:00Z)" \
    "{\"name\": \"$REVIEW_CONTEXT\", \"context\": \"$REVIEW_CONTEXT\", \"state\": \"FAILURE\"}"
  assert_output 'PASS false -'
}

# ann <job id> <message>... -> the failure annotations gh api answers for that check run, the runner's own
# "Process completed" line after them, as GitHub adds it to every failed step
ann() {
  local id=$1; shift
  { printf '%s\n' "$@" "Process completed with exit code 1."; } | jq -Rsc 'split("\n")[:-1] | map({annotation_level: "failure", message: .})' > "$BATS_TEST_TMPDIR/ann.$id"
}
gh() {
  echo "gh $*" >> "$BATS_TEST_TMPDIR/calls.log"
  local id=${2#*check-runs/}; id=${id%%/*}
  [ -f "$BATS_TEST_TMPDIR/ann.$id" ] || return 1
  cat "$BATS_TEST_TMPDIR/ann.$id"
}

# 2026-11-29: 21 of the last 40 playground heads fleet-dispatch gave a fix-ci try were red only on the merge
# gate's "re-gate: main changed" line, which the train's next gate clears and no fix can (ar-6427).
@test "pr_ci_regate: a job red only on the merge gate's re-gate line is a re-gate" {
  ann 51 're-gate: main changed Assets/A.cs since run 9 tested abc123'
  run pr_ci_regate o/r 51
  assert_success
  # read across pages: a page of notices first, the gate line on the next
  { jq -cn '[range(100) | {annotation_level: "notice", message: "warm cache"}]'; cat "$BATS_TEST_TMPDIR/ann.51"; } > "$BATS_TEST_TMPDIR/ann.52"
  run pr_ci_regate o/r 52
  assert_success
  run grep -c '^gh api repos/o/r/check-runs/51/annotations?per_page=100 --paginate$' "$BATS_TEST_TMPDIR/calls.log"
  assert_output 1
}

@test "pr_ci_regate: a re-gate beside a real failure, a check that is no job, or an unreadable job is no re-gate" {
  # NEGATIVE CONTROL: a test job red too, and the gate's aggregate line naming it
  ann 51 're-gate: main changed Assets/A.cs since run 9 tested abc123' 'a Checks job ended failure'
  run pr_ci_regate o/r 51
  assert_failure 1
  ann 51 're-gate: main changed Assets/A.cs since run 9 tested abc123'
  ann 52 'Expected 3 but was 4'
  run pr_ci_regate o/r 51,52
  assert_failure 1
  # a real failure on the second page, behind a page of re-gate lines
  { jq -cn '[range(100) | {annotation_level: "failure", message: "re-gate: main changed Assets/A.cs"}]'; jq -cn '[{annotation_level: "failure", message: "Expected 3 but was 4"}]'; } > "$BATS_TEST_TMPDIR/ann.54"
  run pr_ci_regate o/r 54
  assert_failure 1
  # a job with only the runner's line names no gate problem
  ann 53
  run pr_ci_regate o/r 53
  assert_failure 1
  run pr_ci_regate o/r 51,-
  assert_failure 1
  run pr_ci_regate o/r -
  assert_failure 1
  run pr_ci_regate o/r 99
  assert_failure 2
  PR_CI_REGATE='' run pr_ci_regate o/r 51
  assert_failure 1
}
