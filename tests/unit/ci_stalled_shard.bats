#!/usr/bin/env bats
# tests.yml's `stalled` and `fast-again` jobs: a merge queue shard whose two checkouts both failed runs
# again on a fresh runner, and the gate takes its first red only when that run is green (ar-10716).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# run_stalled <jobs json> [fails]: the stalled job's step for a run of three shards, under a stub gh that fails
# its first [fails] reads (0) and then answers <jobs json> through the step's own --jq. A read with no 15 s
# cut fails, since one that hangs would leave no second try. Prints the step's output and then its matrix line.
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
[ "\$1 \$2 \$3 \$4" = 'api --paginate repos/o/r/actions/runs/7/jobs?filter=latest&per_page=100 --jq' ] || { echo "unexpected gh \$*" >&2; exit 1; }
jq -c "\$5" '$d/jobs.json'
EOF
  printf '%s\n' '#!/bin/bash' 'echo "sleep $1"' >"$d/bin/sleep"
  printf '%s\n' '#!/bin/bash' 'CUT=$1 exec "${@:2}"' >"$d/bin/timeout"
  chmod +x "$d/bin/gh" "$d/bin/sleep" "$d/bin/timeout"
  : >"$d/out"
  PATH="$d/bin:$PATH" GITHUB_REPOSITORY=o/r GITHUB_RUN_ID=7 GITHUB_OUTPUT="$d/out" \
    SHARDS='[{"tier":"unit","shard":"1/2","kind":"lean","runner":"pool","pool_shards":"2"},{"tier":"unit","shard":"2/2","kind":"lean","runner":"hosted","pool_shards":"2"},{"tier":"integ","shard":"1/1","kind":"full","runner":"hosted","pool_shards":"2"}]' \
    bash -e "$d/step.sh" || rc=$?
  cat "$d/out"
  return "$rc"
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
