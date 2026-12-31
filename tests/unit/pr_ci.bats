#!/usr/bin/env bats
# .local/lib/pr-ci.sh: pr_ci's infra and red runs, over a PR's statusCheckRollup as gh returns it.
# 2026-11-25: #3516, #3538 and #3576 read red with every job cancelled at ~617s on starved runners and
# the aggregate `gate` failing on its cancelled needs; fleet-dispatch spent two fix-ci tries on each.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/gh_annotations'
  ANN_DIR=$BATS_TEST_TMPDIR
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

# A job's own read (gh api .../actions/jobs/<id> --jq <filter>) answers $BATS_TEST_TMPDIR/job.<id>, which steps writes.
gh() {
  echo "gh $*" >> "$BATS_TEST_TMPDIR/calls.log"
  if [[ "$2" == */actions/jobs/* ]]; then [ -f "$BATS_TEST_TMPDIR/job.${2##*/}" ] || return 1; jq -r "$4" "$BATS_TEST_TMPDIR/job.${2##*/}"; return; fi
  local id=${2#*check-runs/}; id=${id%%/*}
  [ -f "$BATS_TEST_TMPDIR/ann.$id" ] || return 1
  cat "$BATS_TEST_TMPDIR/ann.$id"
}

@test "pr_ci_failures: a job's failure messages read across pages, less the runner's exit line; an unreadable job is rc 1" {
  ann 51 'Expected 3 but was 4'
  # read across pages: a page of notices first, the failure on the next
  { jq -cn '[range(100) | {annotation_level: "notice", message: "warm cache"}]'; cat "$BATS_TEST_TMPDIR/ann.51"; } > "$BATS_TEST_TMPDIR/ann.52"
  run pr_ci_failures o/r 52
  assert_success
  assert_output '["Expected 3 but was 4"]'
  run grep -c '^gh api repos/o/r/check-runs/52/annotations?per_page=100 --paginate$' "$BATS_TEST_TMPDIR/calls.log"
  assert_output 1
  # NEGATIVE CONTROL: a job gh cannot read is no list
  run pr_ci_failures o/r 99
  assert_failure 1
}

# idjob <name> <conclusion> <run> <job id> <started> <completed> -> job's check run, with its own job id
idjob() { job "$1" "$2" "$3" "$5" "$6" | jq -c --arg j "$4" '.detailsUrl |= sub("/job/1$"; "/job/\($j)")'; }
# steps <job id> <step conclusion>... -> the job as the jobs API answers it: failed, with those steps
steps() {
  local id=$1; shift
  jq -cn '{conclusion: "failure", steps: [$ARGS.positional[] | {name: "s", conclusion: .}]}' --args "$@" > "$BATS_TEST_TMPDIR/job.$id"
}
# stepped -> "<ci> <infra> <each check's stepCount, - for none>" for the PR JSON on stdin, once pr_ci_steps read it
stepped() {
  local pr said
  pr=$(pr_ci_steps o/r) || return
  said=$(reading ci <<<"$pr")
  echo "${said% *} $(jq -r '.statusCheckRollup | map(.stepCount // "-" | tostring) | join(",")' <<<"$pr")"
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

@test "pr_ci_steps: a PR whose only failure is a 0-step job reads infra, one with a failed step reads a code red" {
  local pr
  pr=$(jq -sc '{statusCheckRollup: .}' <<<"$(idjob 'fast (1/2)' FAILURE 7 11 2026-12-07T10:00:00Z 2026-12-07T10:10:00Z)
$(idjob lint SUCCESS 7 12 2026-12-07T10:00:00Z 2026-12-07T10:01:00Z)
$(idjob gate FAILURE 7 13 2026-12-07T10:10:05Z 2026-12-07T10:10:09Z)
{\"__typename\": \"StatusContext\", \"context\": \"ci/legacy\", \"state\": \"SUCCESS\"}")
  steps 11
  steps 13 success failure
  ann 13 'a shell tests job ended failure'
  run stepped <<<"$pr"
  assert_output 'FAIL true 0,-,2,-'
  # only the failed jobs are read
  run grep -c 'actions/jobs/12' "$BATS_TEST_TMPDIR/calls.log"
  assert_output 0
  # the gate's annotations gh cannot read decide nothing here: the lost shard still reads infra
  rm "$BATS_TEST_TMPDIR/ann.13"
  run stepped <<<"$pr"
  assert_output 'FAIL true 0,-,2,-'
  assert_equal "$(pr_ci_steps o/r <<<"$pr" | jq -c '[.statusCheckRollup[] | has("pullCut")]')" '[false,false,false,false]'
  ann 13 'a shell tests job ended failure'
  # NEGATIVE CONTROL: the shard ran and failed a step, so the red is the code's
  steps 11 success failure
  ann 11 'not ok 3 a pane keeps its title'
  run stepped <<<"$pr"
  assert_output 'FAIL false 2,-,2,-'
  # a job gh cannot read prints nothing, rc 1: no verdict
  rm "$BATS_TEST_TMPDIR/job.13"
  run pr_ci_steps o/r <<<"$pr"
  assert_failure 1
  assert_output ''
}

# ar-8724: PR 5268 run 48233639630: the ui tier job (148065306566) failed in its test-image step because the
# registry did not serve the image inside its cap, beside a cancelled job; it read as a code red and spent fix-ci tries.
@test "pr_ci_steps: a job red only on the test-image pull is the runners' red; beside another failure line it is the code's" {
  local pr reg='registry did not serve registry.invalid:5000/kblab-ci/dotfiles/test-image:tmux3.8-fzf0.74.1-20c6d33d33d2-2026-W50 in 306 s (cap 300 s); this job loads from the registry only (no cache restore, no build)'
  pr=$(jq -sc '{statusCheckRollup: .}' <<<"$(idjob 'ui tier (tmux 3.8, container)' FAILURE 48233639630 148065306566 2026-12-09T05:15:44Z 2026-12-09T05:21:36Z)
$(idjob 'fix tests fail on the base' CANCELLED 48233639630 148065306541 2026-12-09T05:15:45Z 2026-12-09T05:26:02Z)")
  steps 148065306566 success success failure
  ann 148065306566 "$reg"
  run stepped <<<"$pr"
  assert_output 'FAIL true 3,-'
  assert_equal "$(pr_ci_steps o/r <<<"$pr" | jq -c '[.statusCheckRollup[].pullCut]')" '[true,null]'
  # NEGATIVE CONTROL: the pull line beside a test failure, or another line alone, is the code's
  ann 148065306566 "$reg" 'not ok 3 a pane keeps its title'
  run stepped <<<"$pr"
  assert_output 'FAIL false 3,-'
  ann 148065306566 'docker build failed: COPY failed'
  run stepped <<<"$pr"
  assert_output 'FAIL false 3,-'
  ann 148065306566 "not ok 3 a pane keeps its title"$'\n'"$reg"
  run stepped <<<"$pr"
  assert_output 'FAIL false 3,-'
  # ar-10263: a fast shard's test step cut at its own timeout-minutes is a cut as the job guard's was; a
  # test failure beside it is the code's
  ann 148065306566 "The action 'Fast tier shard' has timed out after 10 minutes."
  run stepped <<<"$pr"
  assert_output 'FAIL true 3,-'
  ann 148065306566 "The action 'Fast tier shard' has timed out after 10 minutes." 'not ok 3 a pane keeps its title'
  run stepped <<<"$pr"
  assert_output 'FAIL false 3,-'
  # switched off, no annotation is read and the job is the code's
  ann 148065306566 "$reg"
  : > "$BATS_TEST_TMPDIR/calls.log"
  PR_CI_PULL_CUT='' run stepped <<<"$pr"
  assert_output 'FAIL false 3,-'
  run grep -c annotations "$BATS_TEST_TMPDIR/calls.log"
  assert_output 0
  # annotations gh cannot read, on the job that decides the verdict, print nothing, rc 1: no verdict
  rm "$BATS_TEST_TMPDIR/ann.148065306566"
  run pr_ci_steps o/r <<<"$pr"
  assert_failure 1
  assert_output ''
}

# ar-10623: #6377 run 50461303789: shards 16/64 and 20/64 ran 600 s on a starved ARC pod and ended with the container
# hook's line alone, no "timed out" line, so the red read as the code's and fleet-dispatch never reran it.
@test "pr_ci_steps: a shard whose only annotation is the container hook's failed exec is a rerunnable infra cut" {
  local pr hook='Executing the custom container implementation failed. Please contact your self hosted runner administrator.'
  pr=$(jq -sc '{statusCheckRollup: .}' <<<"$(idjob 'fast tier (unit 16/64)' FAILURE 50461303789 16 2026-12-18T10:00:00Z 2026-12-18T10:10:03Z)
$(idjob 'fast tier (unit 20/64)' FAILURE 50461303789 20 2026-12-18T10:00:00Z 2026-12-18T10:10:05Z)
$(idjob lint SUCCESS 50461303789 12 2026-12-18T10:00:00Z 2026-12-18T10:01:00Z)")
  steps 16 success success failure
  steps 20 success success failure
  ann 16 "$hook"
  ann 20 "$hook"
  run stepped <<<"$pr"
  assert_output 'FAIL true 3,3,-'
  run pr_ci red-runs <<<"$(pr_ci_steps o/r <<<"$pr")"
  assert_output 50461303789
  # the line without GitHub's trailing sentence is the same cut
  ann 16 'Executing the custom container implementation failed.'
  run stepped <<<"$pr"
  assert_output 'FAIL true 3,3,-'
  # NEGATIVE CONTROL: the line alone on a job that ran under the guard (a script failing on its own, a bad
  # entrypoint) is the code's, and so is it switched off
  local quick
  quick=$(jq -sc '{statusCheckRollup: .}' <<<"$(idjob 'fast tier (unit 16/64)' FAILURE 7 16 2026-12-18T10:00:00Z 2026-12-18T10:05:00Z)")
  run stepped <<<"$quick"
  assert_output 'FAIL false 3'
  PR_CI_HOOK_CUT='' run stepped <<<"$pr"
  assert_output 'FAIL false 3,3,-'
  # a look-alike line (a prefix, other trailing text) is no hook line
  run jq -rn --arg m 'Error: Executing the custom container implementation failed.' '$m | test($ENV.PR_CI_HOOK_CUT)'
  assert_output false
  # a test failure beside the hook's line, or on the other shard, is the code's
  ann 16 "$hook" 'not ok 3 a pane keeps its title'
  run stepped <<<"$pr"
  assert_output 'FAIL false 3,3,-'
  ann 16 "$hook"
  ann 20 'not ok 3 a pane keeps its title'
  run stepped <<<"$pr"
  assert_output 'FAIL false 3,3,-'
}

# ar-11446: 3 PR shards from 2026-12-16 to 12-18 (run 50243487040 job 154963206770) failed in seconds on an exec
# the node's kubelet never answered, so the script of that step never started.
@test "pr_ci_steps: a job whose pod exec got no answer is a rerunnable infra cut at any length" {
  local pr exec hook='Executing the custom container implementation failed. Please contact your self hosted runner administrator.'
  exec=$(sed -n '/^.*##\[error\]Error: failed to run script step: /{s/^.*##\[error\]//p;q;}' "$BATS_TEST_DIRNAME/../fixtures/ci-failures-kubelet-exec/log.txt")
  [[ "$exec" == *': EOF' ]] || fail "no exec line read from the fixture: $exec"
  pr=$(jq -sc '{statusCheckRollup: .}' <<<"$(idjob 'fast tier (integ 6/8)' FAILURE 7 16 2026-12-18T07:03:10Z 2026-12-18T07:03:54Z)")
  steps 16 success failure skipped
  ann 16 "$hook" "$exec"
  run stepped <<<"$pr"
  assert_output 'FAIL true 3'
  # NEGATIVE CONTROL: with either reading off, one of its lines names no cut
  PR_CI_HOOK_CUT='' run stepped <<<"$pr"
  assert_output 'FAIL false 3'
  PR_CI_EXEC_CUT='' run stepped <<<"$pr"
  assert_output 'FAIL false 3'
  # NEGATIVE CONTROL: a script that ran and failed, alone or beside the cut, is the code's
  ann 16 "$hook" 'Error: failed to run script step: command terminated with non-zero exit code: command terminated with exit code 1'
  run stepped <<<"$pr"
  assert_output 'FAIL false 3'
  ann 16 "$hook" "$exec" 'not ok 3 a pane keeps its title'
  run stepped <<<"$pr"
  assert_output 'FAIL false 3'
}

# ar-12680: run 52892898593 job 163750429854 (2026-12-31): the job container left its pod under the checkout-again step, so the
# step's script never started and no step of the job could run again. Its annotations are the real ones, three times over.
@test "pr_ci_steps: a job whose container vanished from its pod (container not found) is a rerunnable infra cut" {
  local pr gone hook='Executing the custom container implementation failed. Please contact your self hosted runner administrator.'
  gone='Error: failed to run script step: Internal error occurred: unable to upgrade connection: container not found ("job")'
  pr=$(jq -sc '{statusCheckRollup: .}' <<<"$(idjob 'notes bats (real notes binary, triage)' FAILURE 7 16 2026-12-31T03:23:46Z 2026-12-31T03:23:57Z)")
  steps 16 skipped failure skipped skipped skipped skipped failure
  ann 16 "$hook" "$gone" "$hook" "$gone" "$hook" "$gone"
  run stepped <<<"$pr"
  assert_output 'FAIL true 7'
  # NEGATIVE CONTROL: with the reading off, the job reads as a code red
  PR_CI_EXEC_CUT='' run stepped <<<"$pr"
  assert_output 'FAIL false 7'
  # NEGATIVE CONTROL: another container, or a test's failure beside the cut, is the code's
  ann 16 "$hook" 'Error: failed to run script step: Internal error occurred: unable to upgrade connection: container not found ("sidecar")'
  run stepped <<<"$pr"
  assert_output 'FAIL false 7'
  ann 16 "$hook" "$gone" 'not ok 3 a pane keeps its title'
  run stepped <<<"$pr"
  assert_output 'FAIL false 7'
}

# ar-11188: a step with its own timeout-minutes cut in a short pool job ends with the hook's line alone too (the
# ContainerHookManager wraps the timeout, no "has timed out" line), so the failed step's run of whole minutes is the cut.
@test "pr_ci_steps: a hook-only job under the shard guard whose failed step ran its whole timeout is a cut" {
  local pr hook='Executing the custom container implementation failed. Please contact your self hosted runner administrator.'
  stepjob() { # <job id> <failed step's seconds>
    jq -cn --argjson d "$2" '{conclusion: "failure", steps: [
      {name: "a", conclusion: "success", started_at: "2026-12-22T10:00:00Z", completed_at: "2026-12-22T10:00:10Z"},
      {name: "registry save", conclusion: "failure", started_at: "2026-12-22T10:00:10Z", completed_at: ("2026-12-22T10:00:10Z" | fromdateiso8601 + $d | todate)}]}' > "$BATS_TEST_TMPDIR/job.$1"
  }
  pr=$(jq -sc '{statusCheckRollup: .}' <<<"$(idjob 'save' FAILURE 7 16 2026-12-22T10:00:00Z 2026-12-22T10:02:15Z)")
  ann 16 "$hook"
  stepjob 16 123
  run stepped <<<"$pr"
  assert_output 'FAIL true 2'
  stepjob 16 120
  run stepped <<<"$pr"
  assert_output 'FAIL true 2'
  # NEGATIVE CONTROL: a step that failed on its own mid-minute, under a minute, or beside a test failure is the code's
  stepjob 16 95
  run stepped <<<"$pr"
  assert_output 'FAIL false 2'
  stepjob 16 40
  run stepped <<<"$pr"
  assert_output 'FAIL false 2'
  stepjob 16 123
  ann 16 "$hook" 'not ok 3 a pane keeps its title'
  run stepped <<<"$pr"
  assert_output 'FAIL false 2'
  ann 16 "$hook"
  PR_CI_HOOK_CUT='' run stepped <<<"$pr"
  assert_output 'FAIL false 2'
}

# The cut line is the runner's for a test step of tests.yml's fast and notes jobs, or the build, upload or save step of a
# binary job, at its guard, and no other step's (ar-10263, ar-11427, ar-11447). The names come from the workflow, so a renamed step reds here.
# A continue-on-error step is left out: its cut never reds the job (the JUnit upload, ar-11057).
@test "PR_CI_PULL_CUT names the test, build, upload and save steps cut at their own timeout-minutes, and no other step" {
  local lines line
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
  while IFS= read -r line; do
    run jq -rn --arg m "$line" '$m | test($ENV.PR_CI_PULL_CUT)'
    assert_output true
  done <<<"$lines"
  # NEGATIVE CONTROL: a checkout stall's timeout, kept beside a bats red that adds no line, is not a cut
  run jq -rn --arg m "The action 'Run actions/checkout@v4' has timed out after 2 minutes." '$m | test($ENV.PR_CI_PULL_CUT)'
  assert_output false
}

@test "pr_ci_steps: a Forgejo job, a status and not a PR's JSON pass through or fail, never a gh read" {
  local fj='{"statusCheckRollup": [{"name": "test", "context": "test", "state": "FAILURE", "conclusion": "FAILURE", "detailsUrl": "https://git.example.test/o/r/actions/runs/7/jobs/0"}]}'
  run pr_ci_steps o/r <<<"$fj"
  assert_success
  assert_equal "$(jq -c . <<<"$output")" "$(jq -c . <<<"$fj")"
  run pr_ci_steps o/r <<<'OPEN - abc FAIL'
  assert_failure
  [ ! -s "$BATS_TEST_TMPDIR/calls.log" ] || fail "gh was read: $(cat "$BATS_TEST_TMPDIR/calls.log")"
}

# A reader must never take a reading that did not run for a verdict: the bash can deploy before the binary that has it.
@test "pr_ci: no agent-core, one with no such reading, or stdin that is no PR's JSON is no verdict" {
  bats_require_minimum_version 1.5.0
  local verb
  bare() { PATH=/nonexistent pr_ci "$@"; }
  for verb in ci red red-runs red-list line list infra; do
    run --separate-stderr pr_ci "$verb" <<<''
    assert_equal "$status:$output" '2:'
  done
  run --separate-stderr pr_ci verdict <<<'{}'
  assert_equal "$status:$output" '64:'
  run -127 --separate-stderr bare infra <<<'{"statusCheckRollup": []}'
  assert_equal "$status:$output" '127:'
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
