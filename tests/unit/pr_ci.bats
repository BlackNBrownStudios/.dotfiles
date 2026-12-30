#!/usr/bin/env bats
# agent-core pr-ci: its infra and red runs over a PR's statusCheckRollup as gh returns it, and its gh-reading verbs steps
# and regate end to end (their cases are the Rust tests of fleet src/pr_ci/jobs.rs).
# 2026-11-25: #3516, #3538 and #3576 read red with every job cancelled at ~617s on starved runners and
# the aggregate `gate` failing on its cancelled needs; fleet-dispatch spent two fix-ci tries on each.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/gh_annotations'
  ANN_DIR=$BATS_TEST_TMPDIR
  CONF=$BATS_TEST_DIRNAME/../../.local/src/fleet/src/pr_ci/defaults.conf
  REVIEW_CONTEXT=$(sed -n 's/^REVIEW_CONTEXT=//p' "$CONF")
}

pr_ci() { agent-core pr-ci "$@"; }

# job <name> <conclusion> <run> <started> <completed> -> one check run of the rollup
job() {
  jq -cn --arg n "$1" --arg c "$2" --arg r "$3" --arg s "$4" --arg e "$5" '{__typename: "CheckRun", name: $n,
    workflowName: "shell tests", status: "COMPLETED", conclusion: $c, startedAt: $s, completedAt: $e,
    detailsUrl: "https://github.com/o/r/actions/runs/\($r)/job/1"}'
}

# verdict <check json>... -> "<ci> <infra> <red_runs>" for a PR whose rollup holds those checks
verdict() { jq -sc '{statusCheckRollup: .}' <<<"$(printf '%s\n' "$@")" | reading red-runs; }
# reading <verb> -> "<ci> <infra> <verb's reading>" of the PR JSON on stdin; an infra with no verdict reads as its rc
reading() {
  local pr infra=true rc=0
  pr=$(cat)
  pr_ci infra <<<"$pr" || rc=$?
  case $rc in 0) ;; 1) infra=false ;; *) infra="rc=$rc" ;; esac
  echo "$(pr_ci ci <<<"$pr") $infra $(pr_ci "$1" <<<"$pr")"
}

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


# ar-8164: a job GitHub failed having run no step (its runner lost before it began) read as a code red,
# so fleet-dispatch spent a fix-ci try on it; the `gate` aggregate fails beside it on its needs.
@test "infra: a job that failed having run no step is the runners' red, and so is the gate after it" {
  local lost gate
  lost=$(job 'fast (1/2)' FAILURE 7 2026-12-07T10:00:00Z 2026-12-07T10:10:00Z | jq -c '. + {stepCount: 0}')
  gate=$(job gate FAILURE 7 2026-12-07T10:10:05Z 2026-12-07T10:10:09Z | jq -c '. + {stepCount: 2}')
  run verdict "$lost" "$(job lint SUCCESS 7 2026-12-07T10:00:00Z 2026-12-07T10:01:00Z)" "$gate"
  assert_output 'FAIL true 7'
  run verdict "$lost"
  assert_output 'FAIL true 7'
  # NEGATIVE CONTROL: a job that failed in a step is the code's, alone or beside the lost one
  run verdict "$(job 'fast (2/2)' FAILURE 7 2026-12-07T10:00:00Z 2026-12-07T10:04:00Z | jq -c '. + {stepCount: 5}')" "$gate"
  assert_output 'FAIL false 7'
  run verdict "$lost" "$(job ui FAILURE 7 2026-12-07T10:00:00Z 2026-12-07T10:04:00Z | jq -c '. + {stepCount: 5}')" "$gate"
  assert_output 'FAIL false 7'
  # a failure whose steps nobody read (no stepCount, as the rollup comes) is the code's, as before
  run verdict "$(job 'fast (1/2)' FAILURE 7 2026-12-07T10:00:00Z 2026-12-07T10:10:00Z)" "$gate"
  assert_output 'FAIL false 7'
}


# The cut line is the runner's for a test step of tests.yml's fast and notes jobs, or the build, upload or save step of a
# binary job, at its guard, and no other step's (ar-10263, ar-11427, ar-11447). The names come from the workflow, so a renamed step reds here.
# A continue-on-error step is left out: its cut never reds the job (the JUnit upload, ar-11057).
@test "PR_CI_PULL_CUT names the test, build, upload and save steps cut at their own timeout-minutes, and no other step" {
  local lines line ere
  ere=$(sed -n 's/^PR_CI_PULL_CUT=//p' "$CONF")
  [ -n "$ere" ]
  lines=$(python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
for j in ("fast", "notes", "queue-bin", "queue-bin-base", "notes-bin"):
    for s in jobs[j]["steps"]:
        does = s.get("run", "") + s.get("uses", "")
        saves = s.get("with", {}).get("mode") == "save"
        if (saves or any(w in does for w in ("test-files", "cargo build", "actions/notes-bin", "upload-artifact"))) and "timeout-minutes" in s and not s.get("continue-on-error"):
            # the runner names no step when the cut lands inside a composite action (CompositeActionHandler.cs)
            print("The action has timed out." if s.get("uses", "").startswith("./") else "The action \x27%s\x27 has timed out after %d minutes." % (s["name"], s["timeout-minutes"]))' "$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml")
  assert_equal "$(wc -l <<<"$lines")" 8   # queue-bin's upload alone: its build has the job's guard, hosted (ar-11145)
  # grep -E is POSIX ERE, as agent-core's regexec reads it
  while IFS= read -r line; do
    grep -Eq -- "$ere" <<<"$line" || fail "not a cut: $line"
  done <<<"$lines"
  # NEGATIVE CONTROL: a checkout stall's timeout, kept beside a bats red that adds no line, is not a cut
  ! grep -Eq -- "$ere" <<<"The action 'Run actions/checkout@v4' has timed out after 2 minutes."
}

# gh on PATH answers a check run's annotations from $ANN_DIR/ann.<id> (gh_annotations' ann) and logs each call.
gh_stub() {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat >"$BATS_TEST_TMPDIR/bin/gh" <<STUB
#!/usr/bin/env bash
echo "gh \$*" >>"$BATS_TEST_TMPDIR/calls.log"
id=\${2#*check-runs/}; id=\${id%%/*}
[ -f "$ANN_DIR/ann.\$id" ] || exit 1
cat "$ANN_DIR/ann.\$id"
STUB
  chmod +x "$BATS_TEST_TMPDIR/bin/gh"
  PATH=$BATS_TEST_TMPDIR/bin:$PATH
}

# 2026-11-29: 21 of the last 40 playground heads fleet-dispatch gave a fix-ci try were red only on the merge
# gate's "re-gate: main changed" line, which the train's next gate clears and no fix can (ar-6427).
@test "pr-ci regate: 0 when every red job is red only on the re-gate line, 1 beside a real failure, 2 unread" {
  gh_stub
  ann 51 're-gate: main changed Assets/A.cs since run 9 tested abc123'
  ann 52 'Expected 3 but was 4'
  run pr_ci regate o/r 51
  assert_success
  run grep -c '^gh api repos/o/r/check-runs/51/annotations?per_page=100 --paginate$' "$BATS_TEST_TMPDIR/calls.log"
  assert_output 1
  run pr_ci regate o/r 51,52
  assert_failure 1
  run pr_ci regate o/r 53
  assert_failure 2
}

@test "pr-ci steps: a Forgejo job passes through with no gh read, and stdin that is no PR's JSON is no verdict" {
  bats_require_minimum_version 1.5.0
  gh_stub
  local fj='{"statusCheckRollup": [{"name": "test", "context": "test", "state": "FAILURE", "conclusion": "FAILURE", "detailsUrl": "https://git.example.test/o/r/actions/runs/7/jobs/0"}]}'
  run pr_ci steps o/r <<<"$fj"
  assert_success
  assert_equal "$(jq -c . <<<"$output")" "$(jq -c . <<<"$fj")"
  run --separate-stderr pr_ci steps o/r <<<'OPEN - abc FAIL'
  assert_equal "$status:$output" '2:'
  [ ! -s "$BATS_TEST_TMPDIR/calls.log" ] || fail "gh was read: $(cat "$BATS_TEST_TMPDIR/calls.log")"
}

# A reader must never take a reading that did not run for a verdict: the bash can deploy before the binary that has it.
@test "pr_ci: a verb with no such reading, or stdin that is no PR's JSON, is no verdict" {
  bats_require_minimum_version 1.5.0
  local verb
  for verb in ci red red-runs red-list line list infra; do
    run --separate-stderr pr_ci "$verb" <<<''
    assert_equal "$status:$output" '2:'
  done
  run --separate-stderr pr_ci verdict <<<'{}'
  assert_equal "$status:$output" '64:'
}

# #6713: a push and a body edit in one second, and concurrency cancelled the run with the HIGHER id (ar-11108)
CUT_HIGH=(CANCELLED 50916521236 2026-12-21T22:38:49Z 2026-12-21T22:38:50Z)
PASS_LOW=(SUCCESS 50916519708 2026-12-21T22:40:00Z 2026-12-21T22:40:10Z)

@test "twins: a cancelled job of the higher run id is no verdict once the lower id's run passed after it (ar-11108)" {
  run verdict "$(job 'gate guard' "${CUT_HIGH[@]}")" "$(job 'gate guard' "${PASS_LOW[@]}")"
  assert_output 'PASS false -'
}

@test "twins: the higher id's cancelled run goes whole, its failed aggregate and unexpanded matrix job too (ar-11108)" {
  run verdict "$(job 'fast (${{ matrix.n }})' "${CUT_HIGH[@]}")" \
    "$(job gate FAILURE 50916521236 2026-12-21T22:38:52Z 2026-12-21T22:38:55Z)" \
    "$(job 'fast (1)' "${PASS_LOW[@]}")" "$(job gate "${PASS_LOW[@]}")" \
    "$(job 'ui (${{ matrix.tmux }})' "${CUT_HIGH[@]}")" \
    "$(job 'ui (${{ matrix.tmux }})' SKIPPED 50916519708 2026-12-21T22:40:00Z 2026-12-21T22:40:00Z)"
  assert_output 'PASS false -'
}

@test "twins: an if-failure aggregate of the cancelled run goes when the passed twin skipped it (ar-11108)" {
  run verdict "$(job test "${CUT_HIGH[@]}")" \
    "$(job alert FAILURE 50916521236 2026-12-21T22:38:52Z 2026-12-21T22:38:55Z)" \
    "$(job test "${PASS_LOW[@]}")" \
    "$(job alert SKIPPED 50916519708 2026-12-21T22:40:11Z 2026-12-21T22:40:11Z)"
  assert_output 'PASS false -'
}

@test "twins: a run cancelled after the older pass started stays the verdict (ar-11108)" {
  # NEGATIVE CONTROL: a newer run cancelled by hand, so the old pass is no later evidence
  run verdict "$(job lint SUCCESS 7 2026-12-21T22:00:00Z 2026-12-21T22:01:00Z)" \
    "$(job lint CANCELLED 8 2026-12-21T23:00:00Z 2026-12-21T23:00:01Z)"
  assert_output 'FAIL true 8'
}

@test "twins: a failure with no cancelled job in its run is not outweighed by a lower id's later pass (ar-11108)" {
  run verdict "$(job lint FAILURE 8 2026-12-21T22:00:00Z 2026-12-21T22:01:00Z)" \
    "$(job lint SUCCESS 7 2026-12-21T22:05:00Z 2026-12-21T22:06:00Z)"
  assert_output 'FAIL false 8'
}

@test "twins: a lower id's run that did not pass whole, or passed without that job, outweighs nothing (ar-11108)" {
  run verdict "$(job 'gate guard' "${CUT_HIGH[@]}")" "$(job 'gate guard' "${PASS_LOW[@]}")" \
    "$(job lint FAILURE 50916519708 2026-12-21T22:40:00Z 2026-12-21T22:40:10Z)"
  assert_output 'FAIL false 50916519708,50916521236'
  run verdict "$(job 'gate guard' "${CUT_HIGH[@]}")" "$(job lint "${PASS_LOW[@]}")" \
    "$(job 'gate guard' SKIPPED 50916519708 2026-12-21T22:40:00Z 2026-12-21T22:40:00Z)"
  assert_output 'FAIL true 50916521236'
}

@test "twins: a failure beside the cancelled jobs of its run stays red though another run passed later (ar-11108)" {
  # NEGATIVE CONTROL: fail-fast, so the failed shard ended before its sibling's cancel did
  run verdict "$(job 'fast (1)' FAILURE 8 2026-12-21T22:00:00Z 2026-12-21T22:01:00Z)" \
    "$(job 'fast (2)' CANCELLED 8 2026-12-21T22:00:00Z 2026-12-21T22:01:05Z)" \
    "$(job 'fast (1)' SUCCESS 7 2026-12-21T22:05:00Z 2026-12-21T22:06:00Z)" \
    "$(job 'fast (2)' SUCCESS 7 2026-12-21T22:05:00Z 2026-12-21T22:06:00Z)"
  assert_output 'FAIL false 8'
}

@test "twins: while the lower id's job is still queued the higher id's cancelled one is no verdict (ar-11108)" {
  run verdict "$(job 'gate guard' "${CUT_HIGH[@]}")" \
    "$(job 'gate guard' '' 50916519708 0001-01-01T00:00:00Z 0001-01-01T00:00:00Z)"
  assert_output 'PENDING false -'
}

@test "twins: a higher id's job cancelled while the lower id's ran and failed leaves that failure a code red (ar-11519)" {
  run verdict "$(job lint FAILURE 7 2026-12-21T22:00:00Z 2026-12-21T22:05:00Z)" \
    "$(job lint CANCELLED 8 2026-12-21T22:00:01Z 2026-12-21T22:00:02Z)"
  assert_output 'FAIL false 7'
  # NEGATIVE CONTROL: a cancel begun once the failure had ended is the newest run's verdict
  run verdict "$(job lint FAILURE 7 2026-12-21T22:00:00Z 2026-12-21T22:05:00Z)" \
    "$(job lint CANCELLED 8 2026-12-21T22:10:00Z 2026-12-21T22:10:01Z)"
  assert_output 'FAIL true 8'
}
