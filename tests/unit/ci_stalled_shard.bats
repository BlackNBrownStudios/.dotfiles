#!/usr/bin/env bats
# tests.yml's `stalled` and `fast-again` jobs: a merge queue shard cut before any test ran (both checkouts
# failed, ar-10716, or the exec into its job pod got no answer, ar-11446) runs again on a fresh runner, and
# the gate takes its first red only when that run is green.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# run_stalled <jobs json> [fails]: the stalled job's step for a run of three shards, under a stub gh that fails
# its first [fails] reads (0) and then answers <jobs json>, or a job's annotations as `ann` wrote them, through
# the step's own --jq. A read with no 15 s cut fails, since one that hangs would leave no second try. Prints the step's output and then its matrix line.
run_stalled() {
  local d=$BATS_TEST_TMPDIR/st rc=0
  rm -rf "$d" && mkdir -p "$d/bin"
  python3 -I -c 'import sys, yaml
print([s for s in yaml.safe_load(open(sys.argv[1]))["jobs"]["stalled"]["steps"] if s.get("id") == "find"][0]["run"])' "$WF" >"$d/step.sh"
  printf '%s' "$1" >"$d/jobs.json"
  echo "${2:-0}" >"$d/fails"
  cat >"$d/bin/gh" <<EOF
#!/bin/bash
[ "\$CUT" = 15 ] || { echo "gh read with no 15 s cut" >&2; exit 1; }
f=\$(<'$d/fails')
[ "\$f" -eq 0 ] || { echo \$((f - 1)) >'$d/fails'; echo 'HTTP 502' >&2; exit 1; }
case "\$1 \$2 \$3 \$4" in
  'api --paginate repos/o/r/actions/runs/7/jobs?filter=latest&per_page=100 --jq') jq -c "\$5" '$d/jobs.json' ;;
  'api --paginate repos/o/r/check-runs/'*'/annotations?per_page=100 --jq')
    id=\${3#*check-runs/}; echo "read \${id%%/*}" >&2
    jq -r "\$5" '$BATS_TEST_TMPDIR/ann.'"\${id%%/*}" ;;
  *) echo "unexpected gh \$*" >&2; exit 1 ;;
esac
EOF
  # On stderr: the step captures the stdout of the read it waits in.
  printf '%s\n' '#!/bin/bash' 'echo "sleep $1" >&2' >"$d/bin/sleep"
  printf '%s\n' '#!/bin/bash' 'CUT=$1 exec "${@:2}"' >"$d/bin/timeout"
  chmod +x "$d/bin/gh" "$d/bin/sleep" "$d/bin/timeout"
  : >"$d/out"
  PATH="$d/bin:$PATH" GITHUB_REPOSITORY=o/r GITHUB_RUN_ID=7 GITHUB_OUTPUT="$d/out" \
    SHARDS='[{"tier":"unit","shard":"1/2","kind":"lean","runner":"pool","pool_shards":"2"},{"tier":"unit","shard":"2/2","kind":"lean","runner":"hosted","pool_shards":"2"},{"tier":"integ","shard":"1/1","kind":"full","runner":"hosted","pool_shards":"2"}]' \
    bash -e "$d/step.sh" || rc=$?
  cat "$d/out"
  return "$rc"
}

# ann <job id> <message>... -> the failure annotations the API answers for that job
ann() {
  local id=$1; shift
  jq -cn '[$ARGS.positional[] | {annotation_level: "failure", message: .}]' --args "$@" >"$BATS_TEST_TMPDIR/ann.$id"
}

# Such a shard ran no test and dropped its PR from the queue (run 50542367195).
@test "a merge queue run runs a shard again on a fresh runner only when every red shard lost both its checkouts" {
  local again='Check out again after a stalled checkout' ok st red jobs
  ok='{"name":"fast tier (unit 1/2)","conclusion":"success","steps":[]}'
  st='{"name":"fast tier (unit 2/2)","conclusion":"failure","steps":[{"name":"'$again'","conclusion":"failure"},{"name":"Fast tier shard","conclusion":"skipped"}]}'
  red='{"name":"fast tier (integ 1/1)","conclusion":"failure","steps":[{"name":"'$again'","conclusion":"skipped"},{"name":"Fast tier shard","conclusion":"failure"}]}'
  # The step name the script looks for is the one fast's retry step has.
  run python3 -I -c 'import sys, yaml
print([s.get("name") for s in yaml.safe_load(open(sys.argv[1]))["jobs"]["fast"]["steps"]].count(sys.argv[2]))' "$WF" "$again"
  assert_output 1
  # One stalled shard: its own matrix entry, unchanged. A red job outside the fast tier is the gate's to read.
  run run_stalled "{\"jobs\":[$ok,$st,${red/fast tier (integ 1\/1)/lint},${ok/unit 1\/2/integ 1/1}]}"
  assert_success
  assert_line 'matrix=[{"tier":"unit","shard":"2/2","kind":"lean","runner":"hosted","pool_shards":"2"}]'
  assert_line --partial 'run again on a fresh runner: unit 2/2'
  # A test red beside it, a cancelled shard, a shard missing from the list: nothing runs again.
  for jobs in "$ok,$st,$red" "$ok,$st,{\"name\":\"fast tier (integ 1/1)\",\"conclusion\":\"cancelled\",\"steps\":[]}" "$ok,$st" "$ok,$red,${ok/unit 1\/2/unit 2/2}"; do
    run run_stalled "{\"jobs\":[$jobs]}"
    assert_success
    assert_line 'matrix=[]'
  done
  # A failed read is tried again; one that persists fails the job with no matrix.
  run run_stalled "{\"jobs\":[$ok,$st,${ok/unit 1\/2/integ 1/1}]}" 2
  assert_success
  assert_line 'sleep 10'
  assert_line --partial '"shard":"2/2"'
  run run_stalled "{\"jobs\":[$ok]}" 3
  assert_failure
  refute_line --partial 'matrix='
}

# Run 51177669957 job 158072889502: the kubelet never answered the exec that starts the clock step, so the test
# step was skipped and the PR left the queue. The same cut hit the bats-vendor and queue-bin steps of others.
@test "a merge queue run runs a shard again when the exec into its job pod got no answer before any test ran" {
  local ok ok3 cut st exec hook='Executing the custom container implementation failed. Please contact your self hosted runner administrator.' code='Process completed with exit code 1.'
  exec=$(sed -n '/^.*##\[error\]Error: failed to run script step: /{s/^.*##\[error\]//p;q;}' "$BATS_TEST_DIRNAME/../fixtures/ci-failures-kubelet-exec/log.txt")
  [[ "$exec" == *': EOF' ]] || fail "no exec line read from the fixture: $exec"
  ok='{"id":11,"name":"fast tier (unit 1/2)","conclusion":"success","steps":[]}'
  ok3='{"id":13,"name":"fast tier (integ 1/1)","conclusion":"success","steps":[]}'
  cut='{"id":12,"name":"fast tier (unit 2/2)","conclusion":"failure","steps":[{"name":"Run ./.github/actions/bats-vendor","conclusion":"failure"},{"name":"Fast tier shard","conclusion":"skipped"}]}'
  ann 12 "$hook" "$code" "$exec"
  run run_stalled "{\"jobs\":[$ok,$cut,$ok3]}"
  assert_success
  assert_line 'matrix=[{"tier":"unit","shard":"2/2","kind":"lean","runner":"hosted","pool_shards":"2"}]'
  assert_line --partial 'run again on a fresh runner: unit 2/2'
  # Beside a shard that lost both checkouts, both run again, and only the exec cut's annotations are read.
  st='{"id":13,"name":"fast tier (integ 1/1)","conclusion":"failure","steps":[{"name":"Check out again after a stalled checkout","conclusion":"failure"},{"name":"Fast tier shard","conclusion":"skipped"}]}'
  run run_stalled "{\"jobs\":[$ok,$cut,$st]}"
  assert_success
  assert_line --partial 'run again on a fresh runner: unit 2/2, integ 1/1'
  refute_line 'read 13'
  # NEGATIVE CONTROLS. The test step ran: its red stands whatever the annotations say, and none is read.
  run run_stalled "{\"jobs\":[$ok,${cut/skipped/failure},$ok3]}"
  assert_success
  assert_line 'matrix=[]'
  refute_line 'read 12'
  # So it does beside an exec cut: one real red leaves the whole list empty.
  run run_stalled "{\"jobs\":[$ok,$cut,{\"id\":13,\"name\":\"fast tier (integ 1/1)\",\"conclusion\":\"failure\",\"steps\":[{\"name\":\"Fast tier shard\",\"conclusion\":\"failure\"}]}]}"
  assert_success
  assert_line 'matrix=[]'
  # A step before the tests that ran and failed on its own, alone and beside the cut, and the hook's line alone.
  local ran='Error: failed to run script step: command terminated with non-zero exit code: command terminated with exit code 1' case
  for case in ran both hook; do
    case $case in
      ran) ann 12 "$hook" "$code" "$ran" ;;
      both) ann 12 "$hook" "$code" "$exec" "$ran" ;;
      hook) ann 12 "$hook" "$code" ;;
    esac
    run run_stalled "{\"jobs\":[$ok,$cut,$ok3]}"
    assert_success
    assert_line 'read 12'
    assert_line 'matrix=[]'
  done
  # Annotations that cannot be read fail the job with no matrix, so the red stands.
  rm "$BATS_TEST_TMPDIR/ann.12"
  run run_stalled "{\"jobs\":[$ok,$cut,$ok3]}"
  assert_failure
  refute_line --partial 'matrix='
}

@test "stalled may read annotations, and names fast's test step and pr-ci.sh's exec cut" {
  # shellcheck source=../../.local/lib/pr-ci.sh
  . "$BATS_TEST_DIRNAME/../../.local/lib/pr-ci.sh"
  run python3 -I -c 'import re, sys, yaml
j = yaml.safe_load(open(sys.argv[1]))["jobs"]
run = next(s["run"] for s in j["stalled"]["steps"] if s.get("id") == "find")
step = re.search(r"def untested: .*?\.name == \"([^\"]+)\"", run).group(1)
assert [s.get("name") for s in j["fast"]["steps"]].count(step) == 1, step
assert re.search(r"^EXEC_CUT=\x27(.*)\x27$", run, re.M).group(1) == sys.argv[2], "the two regexes differ"
print(j["stalled"]["permissions"])' "$WF" "$PR_CI_EXEC_CUT"
  assert_success
  assert_output "{'actions': 'read', 'checks': 'read'}"
}

@test "fast-again runs fast's own steps, image and guard on the shards stalled names" {
  run python3 -I -c 'import sys, yaml
j = yaml.safe_load(open(sys.argv[1]))["jobs"]
f, a = j["fast"], j["fast-again"]
for k in ("steps", "runs-on", "container", "timeout-minutes", "env"):
    assert a[k] == f[k], k
assert set(f["needs"]) <= set(a["needs"]), "a need fast reads is missing"
assert a["strategy"] == {"fail-fast": False, "matrix": {"include": "${{ fromJSON(needs.stalled.outputs.matrix) }}"}}, a["strategy"]
assert not a["name"].startswith("fast tier ("), "tests/hosted-busy.sh and stalled would count it as a first-run shard"' "$WF"
  assert_success
}

@test "the gate takes the fast tier's failure only when fast-again is green" {
  local check
  check=$(sed -n '/^  gate:$/,/^  [a-z]/{s/^ *\(jq -e .*\)$/\1/p}' "$WF")
  [ -n "$check" ] || fail "no jq -e line read from the gate job"
  # Results of fast, stalled, fast-again and any other job, then the exit wanted.
  local fast stalled again b want
  while read -r fast stalled again b want; do
    NEEDS=$(jq -nc --arg f "$fast" --arg s "$stalled" --arg a "$again" --arg b "$b" \
      '{fast: {result: $f}, stalled: {result: $s}, "fast-again": {result: $a}, b: {result: $b}}') run bash -c "$check"
    [ "$status" -eq "$want" ] || fail "fast $fast, stalled $stalled, fast-again $again, b $b: exit $status, want $want"
  done <<'EOF'
success skipped skipped success 0
failure success success success 0
failure success failure success 1
failure success cancelled success 1
failure success skipped success 1
failure failure skipped success 1
failure skipped skipped success 1
failure success success failure 1
cancelled success success success 1
skipped skipped skipped success 1
EOF
}
