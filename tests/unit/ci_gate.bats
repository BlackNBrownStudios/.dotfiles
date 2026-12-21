#!/usr/bin/env bats
# .github/workflows/tests.yml's gate job, the one check branch protection requires: its `needs`
# names every job but the ones that are not gates, and its step is red on any result but success.
# Also the one-toolchain rule: every job on the &pool runner (or &job-pod, which falls back to it), and
# no step installing a tool.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/ci_runs_on'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  # gate is the aggregate. queue-guard runs on a merge queue run alone, so gate cannot need it (a
  # skip would read red); its failure skips the root jobs, and gate reads weights and picks skipped (guarded_roots). queue-bin-base feeds fail-before alone.
  NOT_GATES='gate queue-guard queue-bin-base'
}

# tier_needers <wf>: jobs besides gate whose needs name fast or ui, one a line. Reads the
# one-line forms (`needs: ui`, `needs: [ fast, ui ]`) and the block form (`needs:` then `- ui`).
tier_needers() {
  awk 'function tier(n) { if (job != "gate" && (n == "fast" || n == "ui")) print job }
    /^jobs:$/ { j = 1; next }
    !j { next }
    /^  [A-Za-z0-9_][A-Za-z0-9_-]*:$/ { job = substr($1, 1, length($1) - 1); block = 0; next }
    /^    needs:/ { l = $0; sub(/^    needs: */, "", l); block = (l == ""); gsub(/[][ ]/, "", l)
      n = split(l, a, ","); for (i = 1; i <= n; i++) tier(a[i]); next }
    block && /^      - / { tier($2); next }
    { block = 0 }' "$1" | sort -u
}

# A job that waits on fast or ui to draw their results is a second pool wait after the tiers end,
# and on main it held the run's concurrency group that long (ar-6266): gate draws them instead.
# stalled is the one exception: it is skipped but on a merge queue run whose fast tier went red (ar-10716).
@test "no job but gate waits on the fast or ui tier" {
  run tier_needers "$WF"
  assert_success
  assert_output stalled
  run sed -n '/^  stalled:$/,/^    if:/{s/^    if: //p}' "$WF"
  assert_output "\${{ !cancelled() && github.event_name == 'merge_group' && needs.weights.result == 'success' && needs.fast.result == 'failure' }}"
  # Negative control: a standalone report job brought back is named.
  awk '/^  rust:$/ { print "  report:"; print "    needs: [fast, ui]"; print "    runs-on: *pool"; print "" } { print }' "$WF" >"$BATS_TEST_TMPDIR/report.yml"
  run tier_needers "$BATS_TEST_TMPDIR/report.yml"
  assert_line 'report'
  sed 's/^  rust:$/  late:\n    needs: ui\n&/' "$WF" >"$BATS_TEST_TMPDIR/late.yml"
  run tier_needers "$BATS_TEST_TMPDIR/late.yml"
  assert_line 'late'
  sed 's/^  rust:$/  padded:\n    needs: [ image, fast ]\n&/' "$WF" >"$BATS_TEST_TMPDIR/padded.yml"
  run tier_needers "$BATS_TEST_TMPDIR/padded.yml"
  assert_line 'padded'
  sed 's/^  rust:$/  listed:\n    needs:\n      - image\n      - ui\n&/' "$WF" >"$BATS_TEST_TMPDIR/listed.yml"
  run tier_needers "$BATS_TEST_TMPDIR/listed.yml"
  assert_line 'listed'
}

# jobs <wf>: every job id, one a line, sorted
jobs() { sed -nE '/^jobs:$/,$ s/^  ([A-Za-z0-9_][A-Za-z0-9_-]*):$/\1/p' "$1" | sort; }

# gate_needs <wf>: the gate job's needs, one a line, sorted
gate_needs() { sed -n '/^  gate:$/,/^  [a-z]/{s/^    needs: *\[\(.*\)\]$/\1/p}' "$1" | tr -d ' ' | tr ',' '\n' | sort; }

# missing <wf>: jobs that are neither in gate's needs nor named as not gates
missing() { comm -23 <(jobs "$1") <({ gate_needs "$1"; tr ' ' '\n' <<<"$NOT_GATES"; } | sort); }

# unknown <wf>: names in gate's needs that are not jobs (a renamed or deleted job)
unknown() { comm -13 <(jobs "$1") <(gate_needs "$1"); }

@test "the gate needs every job but the ones that are not gates" {
  [ -n "$(gate_needs "$WF")" ] || fail "no needs read from the gate job"
  run missing "$WF"
  assert_success
  assert_output ''
  # Negative control: a new job that nobody added to the gate is named.
  awk '/^  gate:$/ { print "  Newjob-2:"; print "    runs-on: ubuntu-24.04" } { print }' "$WF" >"$BATS_TEST_TMPDIR/new.yml"
  run missing "$BATS_TEST_TMPDIR/new.yml"
  assert_output 'Newjob-2'
}

@test "every job the gate needs exists" {
  run unknown "$WF"
  assert_success
  assert_output ''
  # Negative control: a renamed job leaves its old name in needs.
  sed 's/^  lint:$/  lints:/' "$WF" >"$BATS_TEST_TMPDIR/renamed.yml"
  run unknown "$BATS_TEST_TMPDIR/renamed.yml"
  assert_output 'lint'
}

@test "the gate step is green only when every needed job succeeded" {
  local check
  check=$(sed -n '/^  gate:$/,/^  [a-z]/{s/^ *\(jq -e .*\)$/\1/p}' "$WF")
  [ -n "$check" ] || fail "no jq -e line read from the gate job"
  for case in '{"a":{"result":"success"},"b":{"result":"success"}}:0' \
    '{"a":{"result":"success"},"b":{"result":"skipped"}}:1' \
    '{"a":{"result":"failure"}}:1' \
    '{"a":{"result":"cancelled"}}:1' \
    '{}:1'; do
    NEEDS=${case%:*} run bash -c "$check"
    [ "$status" -eq "${case##*:}" ] || fail "NEEDS=${case%:*}: exit $status, want ${case##*:}"
  done
  # A job the picks job named idle (nothing picked) passes only when it skipped; the rest still
  # must succeed.
  for case in '{"a":{"result":"success"},"b":{"result":"skipped"}}:0' \
    '{"a":{"result":"success"},"b":{"result":"success"}}:1' \
    '{"a":{"result":"success"},"b":{"result":"failure"}}:1' \
    '{"a":{"result":"skipped"},"b":{"result":"skipped"}}:1'; do
    IDLE='["b"]' NEEDS=${case%:*} run bash -c "$check"
    [ "$status" -eq "${case##*:}" ] || fail "IDLE=[b] NEEDS=${case%:*}: exit $status, want ${case##*:}"
  done
  # A queue run's fast red passes only when fast-again is green: with fast-again red, skipped or cancelled,
  # or with any other job red beside it, the gate is red (ar-10716).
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
  # The gate reads idle only from a picks job that succeeded.
  run sed -n '/^  gate:$/,/^  [a-z]/{s/^ *IDLE: *//p}' "$WF"
  assert_output "\${{ needs.picks.result == 'success' && needs.picks.outputs.idle || '[]' }}"
}

# run_stalled <jobs json> [fails]: the stalled job's step for a run of three shards, under a stub gh that fails
# its first [fails] reads (0) and then answers <jobs json> through the step's own --jq. Prints the step's
# output and then its matrix line.
run_stalled() {
  local d=$BATS_TEST_TMPDIR/st rc=0
  rm -rf "$d" && mkdir -p "$d/bin"
  python3 -I -c 'import sys, yaml
print([s for s in yaml.safe_load(open(sys.argv[1]))["jobs"]["stalled"]["steps"] if s.get("id") == "find"][0]["run"])' "$WF" >"$d/step.sh"
  printf '%s' "$1" >"$d/jobs.json"
  echo "${2:-0}" >"$d/fails"
  cat >"$d/bin/gh" <<EOF
#!/bin/bash
f=\$(<'$d/fails')
[ "\$f" -eq 0 ] || { echo \$((f - 1)) >'$d/fails'; echo 'HTTP 502' >&2; exit 1; }
[ "\$1 \$2 \$3 \$4" = 'api --paginate repos/o/r/actions/runs/7/jobs?filter=latest&per_page=100 --jq' ] || { echo "unexpected gh \$*" >&2; exit 1; }
jq -c "\$5" '$d/jobs.json'
EOF
  printf '%s\n' '#!/bin/bash' 'echo "sleep $1"' >"$d/bin/sleep"
  chmod +x "$d/bin/gh" "$d/bin/sleep"
  : >"$d/out"
  PATH="$d/bin:$PATH" GITHUB_REPOSITORY=o/r GITHUB_RUN_ID=7 GITHUB_OUTPUT="$d/out" \
    SHARDS='[{"tier":"unit","shard":"1/2","kind":"lean","runner":"pool","pool_shards":"2"},{"tier":"unit","shard":"2/2","kind":"lean","runner":"hosted","pool_shards":"2"},{"tier":"integ","shard":"1/1","kind":"full","runner":"hosted","pool_shards":"2"}]' \
    bash -e "$d/step.sh" || rc=$?
  cat "$d/out"
  return "$rc"
}

# A queue shard whose two checkouts both failed ran no test and dropped its PR from the queue (run 50542367195, ar-10716).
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

# rust_job <wf>: the whole rust job's text, to the next job
rust_job() { sed -n '/^  rust:$/,/^  [a-z][a-z-]*:$/p' "$1"; }

@test "the Rust gate runs clippy on a pull request: nothing in the rust job sets CLIPPY" {
  run rust_job "$WF"
  assert_success
  [[ "$output" == *"needs.picks.outputs.crates"* ]] || fail "the rust job was not found: $output"
  [[ "$output" != *CLIPPY* ]] || fail "the rust job sets CLIPPY, so a pull request skips or forces clippy: $output"
  # Negative control: a pull-request-only CLIPPY=0 is named.
  sed "s/^          CRATES: /          CLIPPY: \${{ github.event_name == 'pull_request' \&\& '0' || '1' }}\n          CRATES: /" "$WF" >"$BATS_TEST_TMPDIR/skip.yml"
  run rust_job "$BATS_TEST_TMPDIR/skip.yml"
  [[ "$output" == *CLIPPY* ]]
}

@test "every tests.yml job runs where the one &pool or &job-pod anchor says" {
  run runs_on "$WF"
  assert_success
  [[ "$output" == *"&pool "* ]] || fail "no job defines the &pool anchor: $output"
  [[ "$output" == *"&job-pod "* ]] || fail "no job defines the &job-pod anchor: $output"
  run off_pool "$WF"
  assert_success
  assert_output ''
  # Negative control: a job with a literal label is named.
  sed '/^  weights:$/,/^  [a-z]/ s/^    runs-on: \*pool$/    runs-on: ubuntu-24.04/' "$WF" >"$BATS_TEST_TMPDIR/literal.yml"
  run off_pool "$BATS_TEST_TMPDIR/literal.yml"
  assert_output 'weights'
  # Negative control: a job pasting the job-pod expression is named.
  jp=$(sed -nE 's/^    runs-on: &job-pod (.*)$/\1/p' "$WF")
  awk -v jp="$jp" '/^  lint:$/ { l = 1 } l && /^    runs-on: \*job-pod$/ { print "    runs-on: " jp; l = 0; next } { print }' "$WF" >"$BATS_TEST_TMPDIR/pasted.yml"
  run off_pool "$BATS_TEST_TMPDIR/pasted.yml"
  assert_output 'lint'
}

@test "the ui job runs on its fast-disk set when LINUX_RUNNER_UI is set, else the &pool choice, fork rule included (hc-2270)" {
  local pool ui
  pool=$(sed -nE '/^    runs-on: &pool /{s///p;q}' "$WF")
  ui=${pool/"&& vars.LINUX_RUNNER_LIGHT ||"/"&& vars.LINUX_RUNNER_LIGHT && (vars.LINUX_RUNNER_UI || vars.LINUX_RUNNER_LIGHT) ||"}
  [ "$ui" != "$pool" ] || fail "the &pool anchor has no pool variable to extend: $pool"
  run runs_on "$WF"
  assert_line "ui $ui"
  [ "$(set_runner "$WF" ui)" = "$ui" ] || fail "set_runner's ui choice is not the &pool choice with LINUX_RUNNER_UI"
  # Negative controls: the variable read with no pool fallback (unset would send ui hosted) is named
  # off the pool, as is a copy whose fork test drifted.
  sed '/^  ui:$/,/^  [a-z]/ s/(vars\.LINUX_RUNNER_UI || vars\.LINUX_RUNNER_LIGHT)/vars.LINUX_RUNNER_UI/' "$WF" >"$BATS_TEST_TMPDIR/nofallback.yml"
  run off_pool "$BATS_TEST_TMPDIR/nofallback.yml"
  assert_output 'ui'
  sed '/^  ui:$/,/^  [a-z]/ s/head.repo.full_name == github.repository/head.repo.fork == false/' "$WF" >"$BATS_TEST_TMPDIR/drift.yml"
  run off_pool "$BATS_TEST_TMPDIR/drift.yml"
  assert_output 'ui'
}

@test "the &job-pod anchor is the pool the image job names with its image, else the &pool choice" {
  local pool want
  pool=$(sed -nE 's/^    runs-on: &pool \$\{\{ fromJSON\((.*)\) \}\}$/\1/p' "$WF")
  [ -n "$pool" ] || fail "no expression read from the &pool anchor"
  want="    runs-on: &job-pod \${{ fromJSON(matrix.runner == 'hosted' && '\"ubuntu-24.04\"' || (needs.image.outputs.job-pod != '' && needs.image.outputs.job-pod || ($pool))) }}"
  run grep -cxF -- "$want" "$WF"
  assert_output 1
  # The image job names the pool only beside its image, so a --failed rerun reusing both agrees.
  run grep -cxF -- "      job-pod: \${{ vars.LINUX_RUNNER_JOB_POD != '' && steps.lean.outputs.ref != '' && vars.LINUX_RUNNER_JOB_POD || '' }}" "$WF"
  assert_output 1
  # Negative control: a fallback that drifted from the &pool choice is not the anchor's.
  sed "/^    runs-on: &job-pod /s/ubuntu-24.04/ubuntu-22.04/" "$WF" >"$BATS_TEST_TMPDIR/drift.yml"
  run grep -cxF -- "$want" "$BATS_TEST_TMPDIR/drift.yml"
  assert_output 0
}

# hosted_faults <wf>: what a fast shard the matrix names hosted still gets wrong: a runner other than
# GitHub-hosted, a job container (the registry is the home LAN's), or no image load of its own
hosted_faults() {
  grep -qF -- "runs-on: &job-pod \${{ fromJSON(matrix.runner == 'hosted' && '\"ubuntu-24.04\"' || " "$1" || echo "runs-on: a hosted shard is not sent to ubuntu-24.04"
  grep -qF -- "image: \${{ matrix.runner != 'hosted' && (matrix.kind == 'editors' && needs.image.outputs.editors-image || needs.image.outputs.job-image) || '' }}" "$1" || echo "container: a hosted shard keeps the job image"
  grep -qF -- "(needs.image.outputs.job-image == '' || matrix.runner == 'hosted')" "$1" || echo "test-image: a hosted shard loads no image"
  # The fork rule: the weights job asks the same fork question as the &pool anchor, and a fork
  # sends every shard hosted whatever the hosted-free count says.
  grep -qE "^      SHARD_FORK: .*head\.repo\.full_name != github\.repository" "$1" || echo "weights: no fork test on SHARD_FORK"
  grep -qxF '      HOSTED_CAP: ${{ vars.CI_HOSTED_CAP }}' "$1" || echo "weights: HOSTED_CAP is not the CI_HOSTED_CAP variable"
  grep -qF 'counts=$(tests/hosted-busy.sh $count_flags "$GITHUB_RUN_ID")' "$1" || echo "weights: the hosted-free count does not read the live hosted load"
  grep -qxF '      POOL_CAP: ${{ vars.CI_POOL_CAP }}' "$1" || echo "weights: POOL_CAP is not the CI_POOL_CAP variable"
  grep -qF 'count_flags=--with-pool' "$1" || echo "weights: the pool room is not read with the hosted count"
  grep -qF 'then export SHARD_POOL_MAX=$room; fi' "$1" || echo "weights: the pool room does not lower SHARD_POOL_MAX"
  grep -qF '::notice title=pool shards::' "$1" || echo "weights: no pool shards notice for other runs' pool count"
  # Other runs read this run's "hosted shards" notice only once its job ends, so the count follows
  # the slow pick and no step follows the notice (run 48355239007, 2026-12-09: 29 waited up to 293 s).
  awk '/tests\/pick\.sh unit \$base/ && !p { p = NR }
    /counts=\$\(tests\/hosted-busy\.sh/ && !c { c = NR }
    /::notice title=hosted shards::/ { k++; if (!n) n = NR }
    n && NR > n && /^      - / && !s { s = NR }
    n && NR > n && /^  [A-Za-z0-9_-]+:$/ && !e { e = NR }
    END {
      if (k != 1) print "weights: not one hosted shards notice"
      if (!(p && c && p < c)) print "weights: the hosted-free count is read before the pick"
      if (s && (!e || s < e)) print "weights: a step follows the hosted shards notice"
    }' "$1"
}

@test "a fast shard the matrix names hosted runs on ubuntu-24.04 with no job container, and a fork's shards all do" {
  run hosted_faults "$WF"
  assert_success
  assert_output ''
  # Negative controls: each part dropped is named.
  sed "s/matrix.runner == 'hosted' && '\"ubuntu-24.04\"' || //" "$WF" >"$BATS_TEST_TMPDIR/pool-only.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/pool-only.yml"
  assert_output --partial "runs-on: a hosted shard"
  sed "s/image: \${{ matrix.runner != 'hosted' \&\& (matrix.kind/image: \${{ (matrix.kind/" "$WF" >"$BATS_TEST_TMPDIR/container.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/container.yml"
  assert_output --partial "container: a hosted shard keeps"
  sed "s/ || matrix.runner == 'hosted')/)/" "$WF" >"$BATS_TEST_TMPDIR/noload.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/noload.yml"
  assert_output --partial "test-image: a hosted shard loads no image"
  sed "s/head.repo.full_name != github.repository/head.repo.fork == true/" "$WF" >"$BATS_TEST_TMPDIR/fork.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/fork.yml"
  assert_output --partial "weights: no fork test"
  sed '/tests\/hosted-busy.sh/d' "$WF" >"$BATS_TEST_TMPDIR/nolive.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/nolive.yml"
  assert_output --partial "weights: the hosted-free count does not read the live hosted load"
  sed '/title=pool shards/d' "$WF" >"$BATS_TEST_TMPDIR/nopool.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/nopool.yml"
  assert_output --partial "weights: no pool shards notice"
  sed 's/then export SHARD_POOL_MAX=$room; fi/then :; fi/' "$WF" >"$BATS_TEST_TMPDIR/noroom.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/noroom.yml"
  assert_output --partial "weights: the pool room does not lower"
  sed '/^      POOL_CAP:/d' "$WF" >"$BATS_TEST_TMPDIR/nocap.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/nocap.yml"
  assert_output --partial "weights: POOL_CAP is not"
  sed '/tests\/pick\.sh unit \$base/{h;d}; /::notice title=hosted shards::/G' "$WF" >"$BATS_TEST_TMPDIR/early.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/early.yml"
  assert_output --partial "weights: the hosted-free count is read before the pick"
  sed '/EOF_PICKED; } >>"\$GITHUB_OUTPUT"/a\      - run: echo late' "$WF" >"$BATS_TEST_TMPDIR/late.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/late.yml"
  assert_output --partial "weights: a step follows the hosted shards notice"
  sed '/::notice title=hosted shards::/p' "$WF" >"$BATS_TEST_TMPDIR/twice.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/twice.yml"
  assert_output --partial "weights: not one hosted shards notice"
}

# route_faults <wf>: a same-repo PR job that a label can send to GitHub-hosted, or a label event that re-runs the
# PR. A fork goes wholly hosted; a same-repo PR's fast shards fill hosted first by the live count, never by a label (ci.md, Runners).
route_faults() {
  local n
  grep -E '(runs-on|SHARD_FORK):.*labels\.\*\.name' "$1" | sed -E 's/^ +//; s/^(.{40}).*/\1/; s/^/routes on a label: /'
  ! grep -qE '^    types: \[[a-z, _]*labeled' "$1" || echo "on: a label re-runs the PR"
  n=$(grep -cE 'runs-on: .*LINUX_RUNNER_LIGHT' "$1") || true
  [ "$n" -ge 3 ] || echo "runs-on: only $n expressions read the pool variable"
}

@test "no label routes a same-repo PR's jobs to GitHub-hosted runners, and no label re-runs it (the ci-front label is gone)" {
  run route_faults "$WF"
  assert_success
  assert_output ''
  # Negative controls: the ci-front clause back on &pool, on SHARD_FORK, and the labeled trigger back.
  sed "0,/runs-on: &pool \${{ fromJSON(/s//runs-on: \&pool \${{ fromJSON(!contains(github.event.pull_request.labels.*.name, 'ci-front') \&\& /" "$WF" >"$BATS_TEST_TMPDIR/pool.yml"
  run route_faults "$BATS_TEST_TMPDIR/pool.yml"
  assert_output --partial "routes on a label"
  sed "/^      SHARD_FORK:/s/!= github.repository/!= github.repository || contains(github.event.pull_request.labels.*.name, 'ci-front')/" "$WF" >"$BATS_TEST_TMPDIR/shards.yml"
  run route_faults "$BATS_TEST_TMPDIR/shards.yml"
  assert_output --partial "routes on a label"
  sed "s/^    types: \[opened, synchronize, reopened\]/    types: [opened, synchronize, reopened, labeled]/" "$WF" >"$BATS_TEST_TMPDIR/types.yml"
  run route_faults "$BATS_TEST_TMPDIR/types.yml"
  assert_output --partial "a label re-runs the PR"
}

@test "no workflow's runs-on reads a label, and gate guard's own same-repo run reads the pool variable" {
  local wfdir="$BATS_TEST_DIRNAME/../../.github/workflows" gg='runs-on: .*full_name == github\.repository && vars\.LINUX_RUNNER_LIGHT'
  run grep -lE '(runs-on|SHARD_FORK):.*labels\.\*\.name' "$wfdir"/*.yml
  assert_output ''
  run grep -cE "$gg" "$wfdir/gate-guard.yml"
  assert_output 1
  # Negative control: gate guard's own run sent hosted again.
  sed 's/&& vars\.LINUX_RUNNER_LIGHT || /\&\& '"'"'"ubuntu-24.04"'"'"' || /' "$wfdir/gate-guard.yml" >"$BATS_TEST_TMPDIR/gg.yml"
  run grep -cE "$gg" "$BATS_TEST_TMPDIR/gg.yml"
  assert_output 0
}

@test "fleet-agent.yml's image job runs where the &pool anchor says" {
  local pool fa="$BATS_TEST_DIRNAME/../../.github/workflows/fleet-agent.yml"
  pool=$(sed -nE 's/^    runs-on: &pool (\$\{\{ fromJSON\(.*\) \}\})$/\1/p' "$WF")
  [ -n "$pool" ] || fail "no expression read from the &pool anchor"
  run grep -cxF -- "    runs-on: $pool" "$fa"
  assert_output 1
  # Negative control: a copy whose fork test drifted is not the anchor's.
  sed "/^    runs-on: /s/head.repo.full_name == github.repository/head.repo.fork == false/" "$fa" >"$BATS_TEST_TMPDIR/drift.yml"
  run grep -cxF -- "    runs-on: $pool" "$BATS_TEST_TMPDIR/drift.yml"
  assert_output 0
}

# fa_paths <wf> <trigger>: that trigger's path lines, one a line
fa_paths() { awk -v t="  $2:" '$0 == t {p=1; next} /^  [a-z_]+:/ {p=0} p && /^      - / {sub(/^      - /, ""); print}' "$1"; }

@test "fleet-agent.yml's PR trigger is the image, its build and the smoke's inputs, a subset of the push list (ar-7176)" {
  local fa="$BATS_TEST_DIRNAME/../../.github/workflows/fleet-agent.yml" p
  run fa_paths "$fa" pull_request
  set -f # the paths are literal globs
  for p in containers/fleet-agent/** .local/src/installation_scripts/** .local/bin/claude-acct tests/fleet-agent-smoke.sh .github/workflows/fleet-agent.yml; do
    assert_line -- "$p"
  done
  # The tools the image only carries run on main's push, not on a PR.
  for p in .local/src/fleet-dispatch/** .local/src/agent-web/** .local/src/agent-panel/** .local/bin/skill-deploy .local/bin/wt; do
    refute_line -- "$p"
  done
  # Every PR path is also a push path, so a merge that changes one still runs the smoke.
  run bash -c 'comm -23 <(sort <<<"$1") <(sort <<<"$2")' _ "$(fa_paths "$fa" pull_request)" "$(fa_paths "$fa" push)"
  assert_output ""
  run fa_paths "$fa" push
  assert_line -- ".local/src/fleet-dispatch/**"
  # Negative control: a PR list that regrew a hot path is caught by the same read.
  awk '{print} $0 == "      - .local/bin/fleet-node" && !d {print "      - .local/src/agent-web/**"; d=1}' "$fa" >"$BATS_TEST_TMPDIR/grown.yml"
  run fa_paths "$BATS_TEST_TMPDIR/grown.yml" pull_request
  assert_line -- ".local/src/agent-web/**"
}

# job_pod_faults <wf>: "<job>: <fault>" for a job on the job-pod anchor with no job container from
# the image job's outputs (the *job-image anchor, or an image that is one output, the notes job's
# rust-image), no need on the image job, or a test-image step that also runs inside that image
job_pod_faults() {
  awk -v q="'" '
    function done() { if (jp) { if (out == "") print job ": no job container from the image job"; if (!waits) print job ": does not need the image job" } }
    /^  [A-Za-z0-9_-]+:$/ { done(); job = $1; sub(/:$/, "", job); jp = 0; out = ""; waits = 0; next }
    /^    runs-on: [&*]job-pod( |$)/ { jp = 1 }
    /^    container: [&*]job-image$/ { out = "job-image" }
    /^      image: \$\{\{ needs\.image\.outputs\.[a-z]+-image \}\}$/ { out = $0; sub(/.*outputs\./, "", out); sub(/ .*/, "", out) }
    /^    needs:.*(\[|[ ,])image([],]|$)/ { waits = 1 }
    /^      - / { cond = "" }
    /^(      - |        )if: / { cond = $0 }
    jp && /uses: \.\/\.github\/actions\/test-image$/ && out != "" && !index(cond, "needs.image.outputs." out " == " q q) { print job ": loads the test image inside it" }
    END { done() }
  ' "$1"
}

@test "a job on the job pod runs in the image job's image and loads it only when there is none" {
  run runs_on "$WF"
  run awk '$2 ~ /^[&*]job-pod$/ { print $1 }' <<<"$output"
  assert_output "$(printf '%s\n' fast fast-again queue-bin queue-bin-base notes-bin notes lint)"
  run job_pod_faults "$WF"
  assert_success
  assert_output ''
  # Negative controls: lint without its container, and with a test-image step that always runs.
  sed '/^  lint:$/,/^  [a-z]/{/^    container: \*job-image$/d}' "$WF" >"$BATS_TEST_TMPDIR/nocontainer.yml"
  run job_pod_faults "$BATS_TEST_TMPDIR/nocontainer.yml"
  assert_output 'lint: no job container from the image job'
  sed "/^  lint:\$/,/^  [a-z]/ s/^      - if: needs.image.outputs.job-image == ''\$/      - if: always()/" "$WF" >"$BATS_TEST_TMPDIR/unguarded.yml"
  run job_pod_faults "$BATS_TEST_TMPDIR/unguarded.yml"
  assert_output 'lint: loads the test image inside it'
  # notes runs in the rust stage: its load guarded on the lean image is still a load inside it, and
  # a container image that is no output of the image job is no job container.
  sed "/^  notes:\$/,/^  [a-z]/ s/needs.image.outputs.rust-image == ''/needs.image.outputs.job-image == ''/" "$WF" >"$BATS_TEST_TMPDIR/wrongguard.yml"
  run job_pod_faults "$BATS_TEST_TMPDIR/wrongguard.yml"
  assert_output 'notes: loads the test image inside it'
  sed "/^  notes:\$/,/^  [a-z]/ s/^      image: .*/      image: debian:trixie-slim/" "$WF" >"$BATS_TEST_TMPDIR/foreign.yml"
  run job_pod_faults "$BATS_TEST_TMPDIR/foreign.yml"
  assert_output 'notes: no job container from the image job'
}

# shard_step <wf>: the Fast tier shard step's run script
shard_step() { awk '/^      - name: Fast tier shard$/ { s = 1 } s && /^        run: \|$/ { r = 1; next } r && !/^          / { exit } r { sub(/^          /, ""); print }' "$1"; }

@test "a run step gets the pool runner's bash in a container job too, and a shard that reads no files it was given fails" {
  # A container job falls back to sh for a run step with no shell; dash reads $(<file) as empty (ar-6186).
  run sed -n '/^defaults:$/,/^[a-z]/p' "$WF"
  assert_line --index 1 '  run:'
  assert_line --index 2 '    shell: bash -e {0}'
  run grep -nE '^ +shell: (/bin/|/usr/bin/)?(sh|dash)( |$)' "$WF"
  assert_failure
  run grep -n '^    defaults:' "$WF"
  assert_failure
  shard_step "$WF" >"$BATS_TEST_TMPDIR/shard.sh"
  grep -q 'files=\$(<"\$RUNNER_TEMP/files")' "$BATS_TEST_TMPDIR/shard.sh" || fail "no shard script: $(cat "$BATS_TEST_TMPDIR/shard.sh")"
  # The whole step parses: an apostrophe in a quoted ${x:-word} once unbalanced it, and every shard with files exited 2.
  run bash -n "$BATS_TEST_TMPDIR/shard.sh"
  assert_success
  : >"$BATS_TEST_TMPDIR/files"
  RUNNER_TEMP=$BATS_TEST_TMPDIR TAG='unit 1/24' PICKED_FILES=true run bash -e "$BATS_TEST_TMPDIR/shard.sh"
  assert_failure 1
  assert_output --partial '::error::the split gave unit 1/24 files'
  # The split gave none: the one empty shard of a tier that picked nothing passes.
  RUNNER_TEMP=$BATS_TEST_TMPDIR TAG='unit 1/24' PICKED_FILES='' run bash -e "$BATS_TEST_TMPDIR/shard.sh"
  assert_success
  assert_output 'nothing picked for unit 1/24'
  # Negative control: under dash the same script reads a non-empty list as empty, so the guard trips.
  command -v dash >/dev/null || skip 'no dash to show the sh fallback'
  echo unit/a.bats >"$BATS_TEST_TMPDIR/files"
  RUNNER_TEMP=$BATS_TEST_TMPDIR TAG='unit 1/24' PICKED_FILES=true run dash -e "$BATS_TEST_TMPDIR/shard.sh"
  assert_failure 1
  assert_output --partial "(shell: not bash)"
}

@test "the skills call passes the anchor's runner choice, fork rule included" {
  local cond
  cond=$(sed -nE 's/^    runs-on: &pool \$\{\{ fromJSON\((.*) && vars\.LINUX_RUNNER_LIGHT \|\| .*$/\1/p' "$WF")
  [ -n "$cond" ] || fail "no fork condition read from the &pool anchor"
  run sed -n '/^  skills:$/,/^  [a-z]/{/^      runs-on: /p}' "$WF"
  assert_success
  [[ "$output" == *"$cond && vars.LINUX_RUNNER_LIGHT"* ]] || fail "skills runs-on is not the anchor's choice ($cond): $output"
}

# host_installs <dir>: workflow and action lines that put a tool on the runner itself, outside a
# comment. A job's tools come from tests/Dockerfile, so a runner needs only docker (~/.local/src/docs/ci.md).
host_installs() {
  # GITHUB_PATH: a download put on PATH, as the bun step did before the image carried bun.
  grep -rnE '(^|[^A-Za-z0-9_-])(apt-get|apt install|dpkg -i|rustup|npm (install|ci)|pip3? install|cargo install|go install|brew install|curl [^#]*\| *(ba)?sh|GITHUB_PATH|uses: [^ ]*setup-)([^A-Za-z0-9_-]|$)' "$1" |
    grep -vE '^[^:]+:[0-9]+: *#' || true
}

@test "no workflow or action installs a tool on the runner" {
  local gh="$BATS_TEST_DIRNAME/../../.github"
  run host_installs "$gh"
  assert_success
  assert_output ''
  # Negative control: an apt step, a rustup step and a download put on PATH in a copy are all
  # named; a comment is not.
  cp -r "$gh" "$BATS_TEST_TMPDIR/gh"
  printf '      # rustup is not here\n      - run: sudo apt-get install -y stow\n      - run: rustup toolchain install 1.99.1\n      - run: echo "$RUNNER_TEMP/bun/bin" >>"$GITHUB_PATH"\n' >>"$BATS_TEST_TMPDIR/gh/workflows/tests.yml"
  run host_installs "$BATS_TEST_TMPDIR/gh"
  [ "${#lines[@]}" -eq 3 ] || fail "want the apt, rustup and GITHUB_PATH lines named: $output"
  [[ "$output" == *apt-get* && "$output" == *"rustup toolchain"* && "$output" == *GITHUB_PATH* ]]
}

# unguarded_downloads <wf>: the line of every download-artifact step with no timeout-minutes of its own
unguarded_downloads() {
  awk '
    function flush() { if (dl && !to) print start }
    /^      - / { flush(); start = NR; dl = 0; to = 0 }
    /^  [A-Za-z0-9_-]+:$/ { flush(); dl = 0; to = 0 }
    /^ {8}uses: actions\/download-artifact|^      - uses: actions\/download-artifact/ { dl = 1 }
    /^ {8}timeout-minutes:/ { to = 1 }
    END { flush() }' "$1"
}

@test "every artifact download step carries its own hang guard (run 50746921403: a hung one ate the job's clock and red the gate)" {
  run unguarded_downloads "$WF"
  assert_success
  assert_output ''
  # Negative control: a download step with no timeout-minutes is named by its line.
  printf '  probe:\n    steps:\n      - name: dl\n        uses: actions/download-artifact@v4\n' >"$BATS_TEST_TMPDIR/wf.yml"
  run unguarded_downloads "$BATS_TEST_TMPDIR/wf.yml"
  assert_output '3'
  # A download its guard cut may leave part of the trace map: the pick reads it only after a whole download.
  grep -q 'TRACE_OUTCOME: ${{ steps.trace.outcome }}' "$WF" || fail "the pick step reads no download outcome"
  run grep 'export PICK_FN_MAP=' "$WF"
  [ "${#lines[@]}" -eq 1 ] && [[ "$output" == *'"$TRACE_OUTCOME" != success ]'* ]] || fail "PICK_FN_MAP is set without the download's outcome: $output"
}

# kinds <wf>: "<job> <kind>" for every job that loads the test image, kind "-" when it names none
# A job names its stage in its env (6 spaces); the image job, which seeds every stage and the sweep's tmux versions, names one in each
# step's env (10 spaces), in the order they run.
kinds() {
  awk '
    /^  [A-Za-z0-9_-]+:$/ { if (job != "" && uses) print job, (kind == "" ? "-" : kind); job = $1; sub(/:$/, "", job); kind = ""; uses = 0 }
    /^( {6}| {10})TEST_IMAGE_KIND:/ { v = ($2 == "${{" ? "matrix" : $2); kind = (kind == "" ? v : kind "," v) }
    /uses: \.\/\.github\/actions\/test-image/ { uses = 1 }
    END { if (job != "" && uses) print job, (kind == "" ? "-" : kind) }
  ' "$1" | sort
}

@test "every job that loads the test image names its stage, and the stage has what the job runs" {
  run kinds "$WF"
  assert_success
  # The cheapest stage with the tools each job runs (tests/Dockerfile): the pool's link is shared,
  # so a job that loads more than it uses can run out its timeout in the restore (ar-5632).
  # The fast job's kind is its matrix's: lean, or editors for the files that run bun or nvim (the next test).
  assert_output "$(printf '%s\n' 'fail-before matrix' 'fast matrix' 'image lean,editors,rust,full,full,full,full,full' 'lint lean' 'notes rust' 'notes-bin rust' 'queue-bin rust' 'queue-bin-base rust' 'rust full' 'ui full')"
  # The fail-before job's kind is an expression: editors, or rust when picks flags a changed file that reads NOTES_BIN or needs the toolchain.
  run grep -F "TEST_IMAGE_KIND: \${{ (needs.picks.outputs.fail-before-notes == 'true' || needs.picks.outputs.fail-before-toolchain == 'true') && 'rust' || 'editors' }}" "$WF"
  assert_success
  # Each branch is a Dockerfile stage, so a typo cannot hide behind the "matrix" label.
  run grep -cE '^FROM .* AS (rust|editors)$' "$BATS_TEST_DIRNAME/../Dockerfile"
  assert_output 2
  # Negative control: a job with no kind is named "-".
  sed '/TEST_IMAGE_KIND: lean   # shellcheck/d' "$WF" >"$BATS_TEST_TMPDIR/nokind.yml"
  run kinds "$BATS_TEST_TMPDIR/nokind.yml"
  assert_line 'lint -'
}

@test "every test-image and cargo-cache step passes the registry address and secret, and the action hardcodes no address" {
  uses=$(grep -cE "uses: \./\.github/actions/(test-image|cargo-cache|notes-bin)\$" "$WF")
  [ "$(grep -c "uses: \./\.github/actions/cargo-cache\$" "$WF")" -eq 6 ] || fail "want the rust restore and save, queue-bin's fleet-bin restore and save, queue-bin-base's fleet-bin restore, and the pick jobs' (one step, anchored)"
  [ "$uses" -ge 12 ] || fail "want every job loading the image or the cargo cache counted, got $uses"
  run grep -c '^          registry: \${{ vars\.CI_REGISTRY }}$' "$WF"
  assert_output "$uses"
  run grep -c '^          registry-password: \${{ secrets\.CI_REGISTRY_PASSWORD }}$' "$WF"
  assert_output "$uses"
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml"
  # The address is the home LAN's and this repo is public (the sensitive-token scan): it is a repo variable.
  run grep -cE '[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+' "$ACT"
  assert_output "0"
  # Hosted runners cannot reach the LAN: the registry step is for self-hosted ones only.
  run grep -c "runner.environment == 'self-hosted'" "$ACT"
  assert_output "1"
  CC="$BATS_TEST_DIRNAME/../../.github/actions/cargo-cache"
  FB="$BATS_TEST_DIRNAME/../../.github/actions/fleet-bin"
  run grep -lE '[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+' "$CC/action.yml" "$CC/cargo-cache.sh" "$FB/action.yml" "$FB/fleet-bin.sh"
  assert_failure
  assert_output ''
  run grep -c "runner.environment == 'self-hosted'" "$CC/action.yml"
  assert_output "1"
}

# notes_bin_unlisted <wf> <tests dir>: a bats file with a case that skips without NOTES_BIN (the real
# notes binary) that no NOTES_BIN step of <wf> names in its FILES. The fast tier skips those cases, so
# an unlisted one runs nowhere: agent_queue_story_row.bats's end to end and credit_backfill.bats's FAIL criteria
# case never ran in CI (ar-3030). It checks files, not cases: a new NOTES_BIN case its step's --filter
# drops still runs nowhere, so name it to match that filter. The guard is matched at a line's start,
# as the picks job matches it: a fixture that prints the guard (fail_before.bats) is not a case.
notes_bin_unlisted() {
  comm -23 <(cd "$2" && shopt -s nullglob && grep -lE '^ *\[ -n "\$\{NOTES_BIN:-\}" \] \|\| skip "NOTES_BIN' -- */*.bats */*/*.bats | sort) \
    <(grep -oE 'NOTES_BIN=[^ ]+ FILES="[^"]+"' "$1" | sed -E 's/.*FILES="//; s/"$//' | tr ' ' '\n' | sort -u)
}

@test "every bats file with a case that needs the real notes is run by a NOTES_BIN step" {
  run notes_bin_unlisted "$WF" "$BATS_TEST_DIRNAME/.."
  assert_success
  assert_output ''
  # Negative control: a NOTES_BIN file dropped from its step is named.
  sed 's# integ/agent_queue/agent_queue_story_row.bats##' "$WF" >"$BATS_TEST_TMPDIR/drop.yml"
  run notes_bin_unlisted "$BATS_TEST_TMPDIR/drop.yml" "$BATS_TEST_DIRNAME/.."
  assert_output 'integ/agent_queue/agent_queue_story_row.bats'
}

# waits_for_image <wf>: jobs that load the test image without needing the image job (the image job itself excluded)
waits_for_image() {
  awk '
    /^  [A-Za-z0-9_-]+:$/ { if (job != "" && job != "image" && uses && !waits) print job; job = $1; sub(/:$/, "", job); uses = 0; waits = 0 }
    /^    needs:.*(\[|[ ,])image([],]|$)/ { waits = 1 }
    /uses: \.\/\.github\/actions\/test-image/ { uses = 1 }
    END { if (job != "" && job != "image" && uses && !waits) print job }
  ' "$1" | sort
}

@test "every job that loads the test image waits for the image job, so no pool pod builds it" {
  run waits_for_image "$WF"
  assert_success
  assert_output ''
  # Negative control: a lint job that dropped its needs is named.
  sed '/^  lint:$/,/^  [a-z]/{/^    needs: image$/d}' "$WF" >"$BATS_TEST_TMPDIR/nowait.yml"
  run waits_for_image "$BATS_TEST_TMPDIR/nowait.yml"
  assert_output 'lint'
}

@test "only a seed run of the test-image action pushes" {
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml"
  push=$(sed -n '/^    - id: push$/,/^    # /p' "$ACT")
  [[ "$push" == *"inputs.seed == 'true'"* ]] || fail "the push step is not seed-only: $push"
  # Negative control: a push that loses the seed condition is not seed-only.
  sed "/^    - id: push\$/,/^      shell/ s/inputs.seed == 'true' && //" "$ACT" >"$BATS_TEST_TMPDIR/push.yml"
  run sed -n '/^    - id: push$/,/^    # /p' "$BATS_TEST_TMPDIR/push.yml"
  [[ "$output" != *"inputs.seed == 'true'"* ]]
}

# unseeded <wf>: tmux versions of the ui sweep matrix, bar docker.sh's default (the image job's own
# steps), with no seed step in the image job
unseeded() {
  local v dflt
  dflt=$(sed -nE 's/^TMUX_REF="\$\{TMUX_REF:-([^}]*)\}"$/\1/p' "$BATS_TEST_DIRNAME/../docker.sh")
  [ -n "$dflt" ] || fail "no default TMUX_REF read from docker.sh"
  for v in $(grep -E "^ +tmux: .*sweep" "$1" | grep -oE '"3\.[0-9a-z]+"' | tr -d '"' | sort -u); do
    [ "$v" = "$dflt" ] || grep -qF "          tmux: '$v'" "$1" || echo "$v"
  done
}

@test "the image job seeds every tmux version the ui drift sweep loads" {
  run unseeded "$WF"
  assert_success
  assert_output ''
  # Negative control: a sweep version with no seed step is named.
  sed "/tmux: '3.6a'/d" "$WF" >"$BATS_TEST_TMPDIR/unseeded.yml"
  run unseeded "$BATS_TEST_TMPDIR/unseeded.yml"
  assert_output '3.6a'
}

# reg_step <action.yml>: the registry step's script, the one that pulls (or, for a seed, probes)
reg_step() {
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["runs"]["steps"]
print([s for s in steps if s.get("id") == "reg"][0]["run"])' "$1"
}

# run_reg <seed> <docker exit>: the registry step against a stub docker whose pull and manifest read exit with the code (login: STUB_LOGIN_RC)
run_reg() {
  local ACT="${ACTION:-$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml}"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '%s\n' '#!/bin/bash' 'case "$1" in pull | manifest) exit "$STUB_RC" ;; login) exit "${STUB_LOGIN_RC:-0}" ;; *) exit 0 ;; esac' >"$BATS_TEST_TMPDIR/bin/docker"
  chmod +x "$BATS_TEST_TMPDIR/bin/docker"
  reg_step "$ACT" >"$BATS_TEST_TMPDIR/reg.sh"
  [ -s "$BATS_TEST_TMPDIR/reg.sh" ] || fail "no reg step script read from $ACT"
  : >"$BATS_TEST_TMPDIR/out"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" STUB_LOGIN_RC="${STUB_LOGIN_RC:-0}" GITHUB_OUTPUT="$BATS_TEST_TMPDIR/out" STUB_RC="$2" SEED="$1" \
    TAG=cockpit-tests:t1 WEEK=2026-W48 REGISTRY=registry.invalid:5000 PASSWORD=x \
    bash -e -o pipefail "$BATS_TEST_TMPDIR/reg.sh"
}

@test "a pool pod's load stops at a failed pull: no cache restore, no build behind it" {
  export PULL_RETRY_DELAY=0
  run run_reg false 1
  assert_failure
  assert_output --partial "::error::registry did not serve registry.invalid:5000/kblab-ci/dotfiles/test-image:t1-2026-W48"
  run grep -c '^pulled=true$' "$BATS_TEST_TMPDIR/out"
  assert_output 0
  # A pull that works is marked, with its seconds in the log.
  run run_reg false 0
  assert_success
  assert_output --regexp 'pulled registry.invalid:5000/.* in [0-9]+ s'
  run grep -c '^pulled=true$' "$BATS_TEST_TMPDIR/out"
  assert_output 1
  # Negative control: a step whose error never exits lets the job on to the cache and the build.
  sed '/loads from the registry only/{n;d}' "$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml" >"$BATS_TEST_TMPDIR/noexit.yml"
  ACTION="$BATS_TEST_TMPDIR/noexit.yml" run run_reg false 1
  assert_success
}

@test "a seed run that finds no image in the registry warns and goes on to build it" {
  export PULL_RETRY_DELAY=0
  run run_reg true 1
  assert_success
  assert_output --partial "::warning::registry has no"
  run grep -c '^pulled=true$' "$BATS_TEST_TMPDIR/out"
  assert_output 0
  run grep -c '^login=true$' "$BATS_TEST_TMPDIR/out"
  assert_output 1
}

@test "a failed registry login stops a seed run and a load alike" {
  # The stub's login exits with STUB_LOGIN_RC.
  for seed in true false; do
    STUB_LOGIN_RC=1 run run_reg "$seed" 0
    assert_failure
    assert_output --partial "::error::registry login failed"
  done
}

@test "nothing after the registry step can load or build the image on a pool pod, and a failed push fails the seed" {
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/test-image/action.yml"
  step() { python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["runs"]["steps"]
s = [s for s in steps if s.get("id") == sys.argv[2]][0]
print(s.get("if", ""), s.get("continue-on-error", ""), s.get("run", ""), sep="\n")' "$ACT" "$1"; }
  run step reg
  [[ "$output" != *$'\n'true$'\n'* ]] || fail "the reg step continues on error: $output"
  # The cache restore and the build need the registry not to have served the image.
  for id in cache build; do
    run step "$id"
    assert_output --partial "steps.reg.outputs.pulled != 'true'"
  done
  # A load run's cache restore is for a runner with no registry: the reg step ended the others.
  run step push
  assert_output --partial "exit 1"
}

# job_step <wf> <job> <id>: the run script of step <id> in job <job>
job_step() {
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"][sys.argv[2]]["steps"]
print([s for s in steps if s.get("id") == sys.argv[3]][0]["run"])' "$1" "$2" "$3"
}

# run_step <wf> <job> <id> <event>: the clock step (weights only), the pick base step, then step <id>, of job <job>, in a scratch dir,
# under stub gh and git (any call is a fault the test sees in calls.log: no step asks GitHub for a
# base) and tests/pick.sh and shard.sh stubs. STUB_TABLE, when set, is the table the cache restore left.
# GITHUB_SHA is head0000, a merge queue run's group base (QUEUE_BASE) base0000. Every call is logged to calls.log.
run_step() {
  local d=$BATS_TEST_TMPDIR/w
  rm -rf "$d" && mkdir -p "$d/bin" "$d/tests" "$d/.git/objects"
  [ -z "${STUB_TABLE:-}" ] || printf '%s\n' "$STUB_TABLE" >"$d/.shard-weights.tsv"
  cat >"$d/bin/gh" <<'EOF'
#!/bin/bash
echo "gh $*" >>"$W/calls.log"
[ "$1 $2" = "run list" ] || exit 1
[ -z "${STUB_LIST_RC:-}" ] || exit "$STUB_LIST_RC"
e= s= q=
while [ $# -gt 0 ]; do
  case $1 in -e) e=$2; shift ;; -s) s=$2; shift ;; --jq) q=$2; shift ;; esac
  shift
done
jq --arg e "$e" --arg s "$s" \
  '[.[] | select(($e == "" or .event == $e) and ($s == "" or $s == "completed" or .conclusion == $s))]' \
  <<<"${STUB_RUNS:-[]}" | jq -r "$q"
EOF
  printf '%s\n' '#!/bin/bash' 'echo "git $*" >>"$W/calls.log"; exit "${STUB_FETCH_RC:-0}"' >"$d/bin/git"
  printf '%s\n' '#!/bin/bash' 'echo "pick $*" >>"$W/calls.log"; [ -z "${PICK_DEADLINE_S+x}" ] || echo "pick-deadline=$PICK_DEADLINE_S" >>"$W/calls.log"; [ "$1" = "${STUB_EMPTY_PICK:-}" ] || echo "$1/a.bats"' >"$d/tests/pick.sh"
  printf '%s\n' '#!/bin/bash' 'echo "shard hosted-free=${SHARD_HOSTED_FREE-unset}" >>"$W/calls.log"; echo "[]"' >"$d/tests/shard.sh"
  printf '%s\n' '#!/bin/bash' 'echo "busy deadline=$HOSTED_BUSY_DEADLINE_S" >>"$W/calls.log"; echo "${STUB_BUSY_OUT:-}"; exit "${STUB_BUSY_RC:-0}"' >"$d/tests/hosted-busy.sh"
  printf '%s\n' '#!/bin/bash' 'echo "weights-run" >>"$W/calls.log"; echo "${STUB_WR_OUT:-}"; exit "${STUB_WR_RC:-0}"' >"$d/tests/weights-run.sh"
  chmod +x "$d/bin/"* "$d/tests/"*
  # Only weights starts a clock (its plan step's hosted count reads it, ar-8947); another job runs none.
  : >"$d/clock.sh"
  [ "$2" != weights ] || job_step "$1" weights clock >"$d/clock.sh" || fail "no clock step read from $1"
  # The job's own WEIGHTS_TIMEOUT_MIN, as its env gives the plan step, unless the test sets one.
  local min=${WEIGHTS_TIMEOUT_MIN:-}
  if [ "$2" = weights ] && [ -z "$min" ]; then
    min=$(python3 -I -c 'import sys, yaml
print(yaml.safe_load(open(sys.argv[1]))["jobs"]["weights"]["env"]["WEIGHTS_TIMEOUT_MIN"])' "$1") || fail "no WEIGHTS_TIMEOUT_MIN read from $1"
  fi
  job_step "$1" "$2" base >"$d/base.sh"
  job_step "$1" "$2" "$3" >"$d/step.sh"
  [ -s "$d/step.sh" ] || fail "no $3 step read from $1"
  : >"$d/calls.log"
  : >"$d/env"
  (cd "$d" && export PATH="$d/bin:$PATH" W=$d GITHUB_EVENT_NAME=$4 GITHUB_REPOSITORY=o/r GITHUB_SHA=head0000 QUEUE_BASE=base0000 \
    RUNNER_TEMP=$d GITHUB_OUTPUT=$d/out GITHUB_STEP_SUMMARY=$d/summary GITHUB_ENV=$d/env WEIGHTS_TIMEOUT_MIN=$min &&
    bash -e clock.sh && bash -e base.sh && set -a && . "$d/env" && set +a && bash -e step.sh)
}

# The unit and integ picks run side by side (ar-10070), so their calls reach calls.log in either order: read them sorted.
sorted_calls() { grep -E '^(pick|git|gh) ' "$BATS_TEST_TMPDIR/w/calls.log" | LC_ALL=C sort; }

@test "a pull request picks against its first parent, a merge queue run against its fetched group base; the schedule and a manual run pick every file, and no push trigger is left" {
  run run_step "$WF" weights plan pull_request
  assert_success
  run sorted_calls
  assert_output "$(printf '%s\n' 'pick integ HEAD^1' 'pick unit HEAD^1')"
  # A merge queue run fetches the main tip its group sits on and picks what the whole group can affect (plan ci-queue-run-pick P2).
  run run_step "$WF" weights plan merge_group
  assert_success
  run sorted_calls
  assert_output "$(printf '%s\n' 'git fetch --no-tags --depth=1 --filter=blob:none origin base0000' 'pick integ base0000' 'pick unit base0000')"
  run python3 -I -c 'import sys, yaml
s = [s for s in yaml.safe_load(open(sys.argv[1]))["jobs"]["weights"]["steps"] if s.get("id") == "base"][0]
print(s["env"]["QUEUE_BASE"])' "$WF"
  assert_output '${{ github.event.merge_group.base_sha }}'
  # The picks job runs the same step, so its rust, notes and ui picks read the group base too.
  run run_step "$WF" picks jobs merge_group
  run grep -E '^pick rust' "$BATS_TEST_TMPDIR/w/calls.log"
  assert_output 'pick rust base0000'
  # A fetch that fails still names the base, so pick.sh's diff fails and it runs the whole tier, with a warning.
  STUB_FETCH_RC=128 run run_step "$WF" weights plan merge_group
  assert_success
  assert_output --partial '::warning::the group base base0000 did not fetch'
  run grep -E '^pick unit' "$BATS_TEST_TMPDIR/w/calls.log"
  assert_output 'pick unit base0000'
  # Negative control: a base step that leaves a merge queue run with no base is caught.
  sed 's/^              base=\$QUEUE_BASE ;;$/              ;;/' "$WF" >"$BATS_TEST_TMPDIR/full.yml"
  run run_step "$BATS_TEST_TMPDIR/full.yml" weights plan merge_group
  run grep -E '^pick unit' "$BATS_TEST_TMPDIR/w/calls.log"
  assert_output 'pick unit'
  for ev in schedule workflow_dispatch; do
    run run_step "$WF" weights plan "$ev"
    assert_success
    run sorted_calls
    assert_output "$(printf '%s\n' 'pick integ' 'pick unit')"
  done
  # The schedule is the only run on main that is not manual (ci.md: the full suite runs on main at least every three hours).
  run python3 -I -c 'import sys, yaml
on = yaml.safe_load(open(sys.argv[1]))[True]
print(sorted(on))' "$WF"
  assert_output "['merge_group', 'pull_request', 'schedule', 'workflow_dispatch']"
  # Negative control: a workflow that still has a push trigger is caught.
  sed 's/^  schedule:$/  push:\n    branches: [main]\n  schedule:/' "$WF" >"$BATS_TEST_TMPDIR/pushy.yml"
  run python3 -I -c 'import sys, yaml
on = yaml.safe_load(open(sys.argv[1]))[True]
print(sorted(on))' "$BATS_TEST_TMPDIR/pushy.yml"
  assert_output "['merge_group', 'pull_request', 'push', 'schedule', 'workflow_dispatch']"
}

# busy_deadline_faults <wf>: what is wrong with the hosted count's deadline in the plan step, run
# under a count stub that gives up. The deadline is what timeout-minutes leaves after the clock step
# less 30 s, so the fallback runs before the guard cuts the job (runs 48730403368, 48732841926, ar-8947).
busy_deadline_faults() {
  local min want got picks
  min=$(python3 -I -c 'import sys, yaml
j = yaml.safe_load(open(sys.argv[1]))["jobs"]["weights"]
print(j["timeout-minutes"] if j["env"].get("WEIGHTS_TIMEOUT_MIN") == j["timeout-minutes"] else "")' "$1")
  [ -n "$min" ] || { echo "weights: WEIGHTS_TIMEOUT_MIN is not timeout-minutes"; return; }
  HOSTED_CAP=60 WEIGHTS_TIMEOUT_MIN=$min STUB_BUSY_RC=1 run_step "$1" weights plan pull_request >"$BATS_TEST_TMPDIR/busy.out" 2>&1 ||
    { echo "weights: the plan step failed when the count gave up"; return; }
  grep -q 'could not read the load' "$BATS_TEST_TMPDIR/busy.out" || echo "weights: no warning when the count gave up"
  grep -qx 'shard hosted-free=0' "$BATS_TEST_TMPDIR/w/calls.log" || echo "weights: a count that gave up left hosted room"
  want=$((min * 60 - 30)) got=$(sed -n 's/^busy deadline=//p' "$BATS_TEST_TMPDIR/w/calls.log")
  # The clock step ran a moment before the plan step; 15 s covers a loaded pod and still tells it from 90.
  [[ $got =~ ^[0-9]+$ ]] && ((got <= want && got >= want - 15)) || echo "weights: the count's deadline is '$got', not about $want"
  # Each pick stops by the guard less 90 s, so a slow one runs the whole tier before the guard cuts the job (ar-10627).
  want=$((min * 60 - 90)) picks=$(sed -n 's/^pick-deadline=//p' "$BATS_TEST_TMPDIR/w/calls.log")
  [ "$(grep -c . <<<"$picks")" -eq 2 ] || echo "weights: $(grep -c . <<<"$picks") of the 2 picks got a deadline"
  for got in $picks; do
    [[ $got =~ ^[0-9]+$ ]] && ((got <= want && got >= want - 15)) || echo "weights: a pick's deadline is '$got', not about $want"
  done
}

@test "the hosted count gives up by what the weights job's guard leaves, and a count that gave up still ends the step green on the pool (ar-8947)" {
  run busy_deadline_faults "$WF"
  assert_success
  assert_output ''
  # A count that reads sizes hosted from it.
  HOSTED_CAP=60 WEIGHTS_TIMEOUT_MIN=5 STUB_BUSY_OUT='10 0' run run_step "$WF" weights plan pull_request
  assert_success
  run grep -x 'shard hosted-free=50' "$BATS_TEST_TMPDIR/w/calls.log"
  assert_success
  # Negative controls: a fixed deadline, and an env that is not the guard, are each named.
  sed 's/^\( *export HOSTED_BUSY_DEADLINE_S=\).*/\190/' "$WF" >"$BATS_TEST_TMPDIR/fixed.yml"
  run busy_deadline_faults "$BATS_TEST_TMPDIR/fixed.yml"
  assert_output --partial "weights: the count's deadline is '90', not about"
  sed 's/^\( *export PICK_DEADLINE_S=\).*/\1600/' "$WF" >"$BATS_TEST_TMPDIR/fixed-pick.yml"
  run busy_deadline_faults "$BATS_TEST_TMPDIR/fixed-pick.yml"
  assert_output --partial "weights: a pick's deadline is '600', not about"
  sed 's/^      WEIGHTS_TIMEOUT_MIN: \*weights-timeout$/      WEIGHTS_TIMEOUT_MIN: 3/' "$WF" >"$BATS_TEST_TMPDIR/unequal.yml"
  run busy_deadline_faults "$BATS_TEST_TMPDIR/unequal.yml"
  assert_output 'weights: WEIGHTS_TIMEOUT_MIN is not timeout-minutes'
}

@test "the picks job names a job idle exactly when its pick is empty (a schedule run has no fix check), and the ui job skips on its pick" {
  run run_step "$WF" picks jobs schedule
  assert_success
  run grep -E '^(notes|rust|ui|idle)=' "$BATS_TEST_TMPDIR/w/out"
  assert_output "$(printf '%s\n' 'rust=true' 'notes=true' 'ui=true' 'idle=["fail-before"]')"
  STUB_EMPTY_PICK=notes run run_step "$WF" picks jobs schedule
  assert_success
  run grep -E '^(notes|rust|idle)=' "$BATS_TEST_TMPDIR/w/out"
  assert_output "$(printf '%s\n' 'rust=true' 'notes=' 'idle=["notes","notes-bin","fail-before"]')"
  STUB_EMPTY_PICK=rust run run_step "$WF" picks jobs schedule
  run grep -E '^(notes|rust|idle)=' "$BATS_TEST_TMPDIR/w/out"
  assert_output "$(printf '%s\n' 'rust=' 'notes=true' 'idle=["rust","fail-before"]')"
  STUB_EMPTY_PICK=ui run run_step "$WF" picks jobs schedule
  run grep -E '^(ui|ui_files|idle)=' "$BATS_TEST_TMPDIR/w/out"
  assert_output "$(printf '%s\n' 'ui=' 'ui_files=' 'idle=["ui","fail-before"]')"
  # The ui job waits on picks and skips on its pick; negative control: the old job, which ran on
  # every pull request.
  run ui_skips "$WF"
  assert_success
  sed "/^  ui:\$/,/^  [a-z]/ s/ \&\& needs.picks.outputs.ui == 'true'//" "$WF" >"$BATS_TEST_TMPDIR/always.yml"
  run ui_skips "$BATS_TEST_TMPDIR/always.yml"
  assert_failure
}

# ar-9862: the ui job ran all 202 tests of its tier for a pick of one file of 28.
@test "the ui job runs the files the picks job picked for it, not the whole tier" {
  run run_step "$WF" picks jobs schedule
  assert_success
  run grep -E '^ui_files=' "$BATS_TEST_TMPDIR/w/out"
  assert_output 'ui_files=ui/a.bats'
  run ui_files_env "$WF"
  assert_output '${{ needs.picks.outputs.ui_files }}'
  # Negative controls: a picks job that writes no ui_files, and a ui step that does not pass them.
  sed '/echo "ui_files=/d' "$WF" >"$BATS_TEST_TMPDIR/noout.yml"
  run run_step "$BATS_TEST_TMPDIR/noout.yml" picks jobs schedule
  run grep -E '^ui_files=' "$BATS_TEST_TMPDIR/w/out"
  assert_failure
  sed '/UI_FILES: ${{ needs.picks.outputs.ui_files }}/d' "$WF" >"$BATS_TEST_TMPDIR/noenv.yml"
  run ui_files_env "$BATS_TEST_TMPDIR/noenv.yml"
  assert_output ''
}

# ui_files_env <wf>: the UI_FILES the ui job's tier step passes, empty when it passes none.
ui_files_env() {
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["ui"]["steps"]
step = next(s for s in steps if "test-ui-inner" in s.get("run", ""))
print(step.get("env", {}).get("UI_FILES", ""))' "$1"
}

# ui_skips <wf>: succeeds when the ui job needs picks and runs only on its pick.
ui_skips() {
  python3 -I -c 'import sys, yaml
job = yaml.safe_load(open(sys.argv[1]))["jobs"]["ui"]
needs = job.get("needs", [])
needs = [needs] if isinstance(needs, str) else needs
sys.exit(0 if "picks" in needs and "needs.picks.outputs.ui == '"'"'true'"'"'" in str(job.get("if", "")) else 1)' "$1"
}

@test "the weights job reads the table main saved as an artifact, and with none weighs by @test count" {
  STUB_TABLE=$(printf '# header\n22.0\tunit/a.bats\n33.0\tunit/b.bats') SAVED=77 run run_step "$WF" weights table pull_request
  assert_success
  assert_output --partial 'Shard weights: 2 files from the table saved as 77'
  run grep -v '^#' "$BATS_TEST_TMPDIR/w/weights.tsv"
  assert_output "$(printf '22.0\tunit/a.bats\n33.0\tunit/b.bats')"
  run grep -c 'unit/b.bats' "$BATS_TEST_TMPDIR/w/out"
  assert_output 1
  # No artifact ever saved: a warning, an empty table and no weights file, so the shards weigh by @test count.
  run run_step "$WF" weights table pull_request
  assert_success
  assert_output --partial '::warning::no shard-weights artifact'
  [ ! -e "$BATS_TEST_TMPDIR/w/weights.tsv" ] || fail "a cold cache wrote a weights file"
  # The table comes from the artifact API, which every runner kind reads; the Actions cache is not
  # used for it (its version hashes the compression, so a hosted runner missed a pool pod's entry,
  # run 46734186680), and a failed lookup or download fails the job (no continue-on-error).
  run python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["weights"]["steps"]
uses = [s.get("uses", "") for s in steps if s.get("id") != "bridge"]
find = [s for s in steps if s.get("id") == "find"][0]
dl = [s for s in steps if s.get("uses") == "./.github/actions/artifact-download"][0]
print(any(u.startswith("actions/cache") for u in uses), "tests/weights-run.sh" in find["run"], dl["with"]["name"], dl.get("continue-on-error", False), find.get("continue-on-error", False))' "$WF"
  assert_output 'False True shard-weights False False'
  # The one cache read left is the transition step, only while no artifact exists (ar-8047).
  run python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["weights"]["steps"]
c = [s for s in steps if s.get("uses", "").startswith("actions/cache")]
print(len(c), c[0]["id"], c[0]["if"])' "$WF"
  assert_output "1 bridge \${{ steps.find.outputs.run == '' }}"
  # The gate has the same bridge, so the first main run after this change lays its times over the
  # cache table instead of saving its few files as the whole artifact (review finding, ar-8047).
  run python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["gate"]["steps"]
c = [s for s in steps if s.get("uses", "").startswith("actions/cache")]
print(len(c), c[0]["id"], "steps.find.outputs.run == \x27\x27" in c[0]["if"])' "$WF"
  assert_output "1 bridge True"
  # A lookup that fails fails the step (an `echo "run=$(...)"` would swallow it); negative control:
  # that form exits 0 on the same stub.
  STUB_WR_RC=1 run run_step "$WF" weights find pull_request
  assert_failure
  sed 's#^          run=\$(tests/weights-run.sh)$#          echo "run=$(tests/weights-run.sh)" >>"$GITHUB_OUTPUT"#; /^          echo "run=\$run" >>"\$GITHUB_OUTPUT"$/d' "$WF" >"$BATS_TEST_TMPDIR/swallow.yml"
  STUB_WR_RC=1 run run_step "$BATS_TEST_TMPDIR/swallow.yml" weights find pull_request
  assert_success
  STUB_WR_OUT=77 run run_step "$WF" weights find pull_request
  assert_success
  run grep '^run=' "$BATS_TEST_TMPDIR/w/out"
  assert_output 'run=77'
}

# run_gate_table <wf> <full>: the gate job's table step in a scratch dir, with the real shard.sh,
# STUB_TABLE as the restored table and one unit report.xml holding a suite for each "<file>:<secs>"
# in STUB_RUN (none: no fast JUnit). FULL is <full>, as the gate's env sets it.
run_gate_table() {
  local d=$BATS_TEST_TMPDIR/g s
  rm -rf "$d" && mkdir -p "$d/tests" "$d/junit"
  cp "$BATS_TEST_DIRNAME/../shard.sh" "$d/tests/shard.sh"
  : >"$d/tests/editors.txt"
  [ -z "${STUB_TABLE:-}" ] || printf '%s\n' "$STUB_TABLE" >"$d/.shard-weights.tsv"
  if [ -n "${STUB_RUN:-}" ]; then
    mkdir -p "$d/junit/junit-unit-0/unit"
    for s in $STUB_RUN; do echo "<testsuite name=\"${s%%:*}\" tests=\"1\" time=\"${s#*:}\">"; done >"$d/junit/junit-unit-0/unit/report.xml"
  fi
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["gate"]["steps"]
print([s for s in steps if s.get("id") == "table"][0]["run"])' "$1" >"$d/step.sh"
  (cd "$d" && FULL=$2 SHARDS=${SHARDS:-} RUNNER_TEMP=$d GITHUB_STEP_SUMMARY=$d/summary bash -e step.sh)
}

@test "a main run lays its shard times over main's saved table, a full run starts it over, and a run with no JUnit saves nothing" {
  local g=$BATS_TEST_TMPDIR/g
  export STUB_TABLE
  STUB_TABLE=$(printf '# header\n5.0\tunit/a.bats\n5.0\tunit/b.bats')
  STUB_RUN='b.bats:9 n.bats:3' run run_gate_table "$WF" false
  assert_success
  assert_output --partial 'Shard weights saved: 3 files, 2 timed in this run, laid over'
  run grep -v '^#' "$g/.shard-weights.tsv"
  assert_output "$(printf '5.0\tunit/a.bats\n9.0\tunit/b.bats\n3.0\tunit/n.bats')"
  # A full run (the schedule, a manual run) is the whole table: a file it did not run is gone.
  STUB_RUN='b.bats:9 n.bats:3' run run_gate_table "$WF" true
  assert_success
  run grep -v '^#' "$g/.shard-weights.tsv"
  assert_output "$(printf '9.0\tunit/b.bats\n3.0\tunit/n.bats')"
  # A full run missing a shard's JUnit (its upload failed and did not gate, ar-8383) saves nothing.
  SHARDS='[{"tier":"unit"},{"tier":"unit"}]' STUB_RUN='b.bats:9' run run_gate_table "$WF" true
  assert_failure
  assert_output --partial '::warning::1 of 2 fast shards uploaded JUnit'
  # No saved table: this run's times alone.
  STUB_TABLE='' STUB_RUN='n.bats:3' run run_gate_table "$WF" false
  assert_success
  run grep -v '^#' "$g/.shard-weights.tsv"
  assert_output "$(printf '3.0\tunit/n.bats')"
  # No fast JUnit: the step fails, so the save skips, and the table stays as it was.
  STUB_RUN='' run run_gate_table "$WF" false
  assert_failure
  assert_output --partial '::warning::no fast JUnit in this run'
  run grep -c 'unit/a.bats' "$g/.shard-weights.tsv"
  assert_output 1
  # The table step runs before the one that renames the suites by tier (shard.sh --junit would
  # read unit/unit/<file>), and the save names the artifact the weights job reads (a rerun overwrites its own).
  run python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["gate"]["steps"]
ids = [s.get("id") for s in steps]
print(ids.index("table") < ids.index("tiers"), steps[ids.index("save")]["uses"].split("@")[0], steps[ids.index("save")]["with"]["name"])' "$WF"
  assert_output 'True actions/upload-artifact shard-weights'
  # Only main saves a table, and only a green full run starts it over: a red one may lack a shard's
  # files, so it merges. A fast tier with a shard past its timeout reads cancelled and
  # still saves the other shards' times: a run that saved nothing then never seeded a cold cache.
  # The traced sweep run saves none: the trace slows its tests.
  run python3 -I -c 'import sys, yaml
env = yaml.safe_load(open(sys.argv[1]))["jobs"]["gate"]["env"]
print(env["TABLE"]); print("needs.fast.result == '"'"'success'"'"'" in env["FULL"])' "$WF"
  assert_output "\${{ github.ref == 'refs/heads/main' && github.event_name != 'pull_request' && needs.fast.result != 'skipped' && needs.image.outputs.sweep != 'true' }}
True"
  # Negative control: a step that lays a full run over the old table keeps a deleted file.
  sed 's/\[ "\$FULL" = true \] || //' "$WF" >"$BATS_TEST_TMPDIR/keep.yml"
  STUB_RUN='b.bats:9 n.bats:3' run run_gate_table "$BATS_TEST_TMPDIR/keep.yml" true
  run grep -c 'unit/a.bats' "$g/.shard-weights.tsv"
  assert_output 1
}

# cron_hours <wf>: the UTC hours the schedule fires, one per line, sorted
cron_hours() {
  python3 -I -c 'import sys, yaml
d = yaml.safe_load(open(sys.argv[1]))
hs = set()
for e in (d.get(True) or d.get("on"))["schedule"]:
    m, h, *rest = e["cron"].split()
    assert rest == ["*", "*", "*"], e
    hs.update(int(x) for x in h.split(","))
print("\n".join(str(x) for x in sorted(hs)))' "$1"
}

@test "main's full suite runs at least every three hours, the drift sweep's run among them, and a manual run cannot cancel the pending schedule run" {
  # ci.md Tiers: the full suite runs on main at least every three hours.
  run cron_hours "$WF"
  assert_success
  gaps=$(printf '%s\n' "$output" | awk 'NR == 1 { first = $1 } NR > 1 && $1 - prev > 3 { bad = 1 } { prev = $1 } END { if (24 - prev + first > 3) bad = 1; print bad + 0 }')
  [ "$gaps" = 0 ] || fail "a gap of more than three hours between schedule runs: $output"
  # The cron SWEEP names is one the schedule lists.
  sweep=$(sed -nE "s/^      SWEEP: .*github\.event\.schedule == '([^']+)'.*/\1/p" "$WF")
  [ -n "$sweep" ] || fail "no SWEEP cron read from the image job"
  grep -qF -- "- cron: '$sweep'" "$WF" || fail "SWEEP names cron '$sweep', which no schedule entry lists"
  # One wire from SWEEP to every reader: the image job's output, its seed steps, the ui matrix,
  # and the matrix lists the five versions unseeded() reads.
  grep -qxF '      sweep: ${{ env.SWEEP }}' "$WF" || fail "the image job does not output SWEEP"
  [ "$(grep -cF "if: \${{ env.SWEEP == 'true' }}" "$WF")" = 4 ] || fail "not every sweep seed step reads SWEEP"
  [ "$(grep -E "^ +tmux: .*needs\.image\.outputs\.sweep == 'true'" "$WF" | grep -oE '"3\.[0-9a-z]+"' | wc -l)" = 6 ] || fail "the ui matrix does not read the image job's sweep"
  # The concurrency group keys on the firing cron, so a pending 04:17 sweep is not replaced by the next run.
  run sed -n '/^concurrency:$/,/^[a-z]/{s/^  group: //p}' "$WF"
  assert_output --partial '${{ github.event.schedule }}'
  # Negative control: a schedule left with only the sweep's cron (daily) leaves a gap.
  python3 -I -c 'import sys, re; s = open(sys.argv[1]).read(); open(sys.argv[2], "w").write(re.sub(r"\n    - cron: (?!." + re.escape(sys.argv[3]) + ").*", "", s))' "$WF" "$BATS_TEST_TMPDIR/daily.yml" "$sweep"
  run cron_hours "$BATS_TEST_TMPDIR/daily.yml"
  assert_output 4
  run sed -n '/^concurrency:$/,/^[a-z]/{s/^  group: //p}' "$WF"
  assert_output --partial '${{ github.event_name }}'
  # Negative control: a group without the event, as before, is caught.
  sed 's/^  group: shell-tests-\${{ github.ref }}-\${{ github.event_name }}/  group: shell-tests-${{ github.ref }}/' "$WF" >"$BATS_TEST_TMPDIR/group.yml"
  run sed -n '/^concurrency:$/,/^[a-z]/{s/^  group: //p}' "$BATS_TEST_TMPDIR/group.yml"
  refute_output --partial 'event_name'
}

# cancels_by <file> <ref|pr>: the file's concurrency block (workflow level for ref, the guard job's for pr) groups by that key and cancels in progress.
cancels_by() {
  local blk
  if [ "$2" = ref ]; then
    blk=$(sed -n '/^concurrency:$/,/^[a-z]/p' "$1")
    grep -qF 'github.ref }}' <<<"$blk" && grep -qE "cancel-in-progress: \\\$\\{\\{ github.ref != 'refs/heads/main'( && github.event_name != 'merge_group')? \\}\\}" <<<"$blk"
  else
    blk=$(sed -n '/^  guard:$/,$p' "$1" | sed -n '/^    concurrency:$/,/cancel-in-progress/p')
    grep -qF 'github.event.pull_request.number || github.run_id' <<<"$blk" && ! grep -qF 'github.ref' <<<"$blk" && grep -qF 'cancel-in-progress: true' <<<"$blk"
  fi
}

@test "a new push cancels the branch's older runs: tests and fleet-agent by ref, gate guard by PR number (ar-6899)" {
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows" f
  for f in tests fleet-agent; do cancels_by "$wf/$f.yml" ref; done
  # gate-guard's callers run it on pull_request_target, where github.ref is the base: its group is the PR number.
  cancels_by "$wf/gate-guard.yml" pr
  # Negative controls: no cancel line, a group on the ref, and a ref workflow with its cancel dropped are each caught.
  grep -v 'cancel-in-progress: true' "$wf/gate-guard.yml" >"$BATS_TEST_TMPDIR/nocancel.yml"
  run cancels_by "$BATS_TEST_TMPDIR/nocancel.yml" pr
  assert_failure
  sed 's/group: gate-guard-.*/group: gate-guard-${{ github.ref }}/' "$wf/gate-guard.yml" >"$BATS_TEST_TMPDIR/refgroup.yml"
  run cancels_by "$BATS_TEST_TMPDIR/refgroup.yml" pr
  assert_failure
  sed '/cancel-in-progress/d' "$wf/tests.yml" >"$BATS_TEST_TMPDIR/tests-nocancel.yml"
  run cancels_by "$BATS_TEST_TMPDIR/tests-nocancel.yml" ref
  assert_failure
}

# queue_safe <file>...: tests.yml never cancels a merge queue run, and every cache save there and
# in the bats-vendor action that skips a pull request skips a merge queue run too, but queue-bin's
# fleet-bin save (FLEET_BIN_SAVE): the registry keys it by tree content, so other runs read it (ar-9054).
FLEET_BIN_SAVE="        if: steps.bin.outputs.cache-hit != 'true' && github.event_name != 'pull_request'"
queue_safe() {
  grep -qF "cancel-in-progress: \${{ github.ref != 'refs/heads/main' && github.event_name != 'merge_group' }}" "$1" || return 1
  ! grep -h "github.event_name != 'pull_request'" "$@" | grep -E '^ +(- )?if:' | grep -vF "github.event_name != 'merge_group'" | grep -vxF "$FLEET_BIN_SAVE"
}

# run_queue_guard <wf> <queue json> [fails]: queue-guard's step for the queue ref of PR 42 on main, under
# a stub gh that fails its first [fails] reads (0) and then answers from <queue json>, the queue in order
# ([{number, repo, ref}], repo null for a deleted one, ref false for one whose ref the queue deleted):
# each entry's ref gh-readonly-queue/main/pr-<n>-base (the run's own is pr-42-base) heads commit c<n>, the
# compare of main to c42 lists c<n> for each entry up to #42 (c42 itself when #42 is not in the queue)
# with status QG_STATUS (ahead), and pulls/<n> has head.repo.full_name <repo>. sleep logs its seconds.
run_queue_guard() {
  local d=$BATS_TEST_TMPDIR/qg
  rm -rf "$d" && mkdir -p "$d/bin"
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-guard"]["steps"]
print([s for s in steps if s.get("id") == "guard"][0]["run"])' "$1" >"$d/step.sh"
  jq -c '[.[] | select(.ref != false) | {ref: "refs/heads/gh-readonly-queue/main/pr-\(.number)-base", object: {sha: "c\(.number)"}}]' <<<"$2" >"$d/refs.json"
  jq -c --arg st "${QG_STATUS:-ahead}" '(map(.number) | index(42)) as $i
    | [if $i == null then .[].number, 42 else .[:$i + 1][].number end | {sha: "c\(.)"}]
    | {status: $st, total_commits: length, commits: .}' <<<"$2" >"$d/compare.json"
  jq -c '.[]' <<<"$2" | while read -r e; do
    jq -c '{head: {repo: (if .repo == null then null else {full_name: .repo} end)}}' <<<"$e" >"$d/pull-$(jq -r .number <<<"$e").json"
  done
  echo "${3:-0}" >"$d/fails"
  cat >"$d/bin/gh" <<EOF
#!/bin/bash
f=\$(<'$d/fails')
[ "\$f" -eq 0 ] || { echo \$((f - 1)) >'$d/fails'; echo 'HTTP 502' >&2; exit 1; }
echo "gh \$*" >>'$d/calls'
case \$* in
  *'--paginate repos/o/r/git/matching-refs/heads/gh-readonly-queue/main/') cat '$d/refs.json' ;;
  *'repos/o/r/compare/main...c42') cat '$d/compare.json' ;;
  *repos/o/r/pulls/*) p=\${@: -1}; cat "$d/pull-\${p##*/}.json" ;;
  *) echo "unexpected gh \$*" >&2; exit 1 ;;
esac
EOF
  printf '%s\n' '#!/bin/bash' "echo \"sleep \$1\" >&2" >"$d/bin/sleep"
  chmod +x "$d/bin/gh" "$d/bin/sleep"
  (cd "$d" && PATH="$d/bin:$PATH" GITHUB_REPOSITORY=o/r RUNNER_TEMP=$d HEAD_REF=refs/heads/gh-readonly-queue/main/pr-42-base \
    HEAD_SHA=c42 BASE_REF=refs/heads/main bash -e step.sh)
}

# guarded_roots <wf>: each root job of tests.yml (one with no needs but queue-guard) needs queue-guard
# and runs only when it did not fail; queue-guard itself runs only on a merge queue run.
guarded_roots() {
  python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
assert jobs["queue-guard"]["if"] == "github.event_name == '"'"'merge_group'"'"'", "queue-guard runs on another event"
bad = [n for n, j in jobs.items() if n != "queue-guard" and (j.get("needs") in (None, "queue-guard", ["queue-guard"]))
       and (j.get("needs") not in ("queue-guard", ["queue-guard"]) or "needs.queue-guard.result != '"'"'failure'"'"'" not in str(j.get("if")))]
assert not bad, "root jobs not behind queue-guard: %s" % bad' "$1"
}

@test "a merge queue run refuses a fork head in its group before any job of the run's code starts (toasty-spindle P4)" {
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  # A fork behind #42 is not in its group's code.
  run run_queue_guard "$wf" '[{"number":41,"repo":"o/r"},{"number":42,"repo":"o/r"},{"number":43,"repo":"f/r"}]'
  assert_success
  assert_output 'merge queue: #42 and the entries ahead of it are this repo'"'"'s branches'
  # The guard reads REST only, never the GraphQL mergeQueue field an Actions token is refused.
  run grep -c graphql "$BATS_TEST_TMPDIR/qg/calls"
  assert_output 0
  run run_queue_guard "$wf" '[{"number":41,"repo":"f/r"},{"number":42,"repo":"o/r"}]'
  assert_failure
  assert_output --partial 'fork head in the group: #41 (f/r)'
  run run_queue_guard "$wf" '[{"number":42,"repo":"f/r"}]'
  assert_failure
  assert_output --partial 'fork head in the group: #42 (f/r)'
  run run_queue_guard "$wf" '[{"number":41,"repo":null},{"number":42,"repo":"o/r"}]'
  assert_failure
  assert_output --partial 'fork head in the group: #41 (a deleted repo)'
  # A run of a group the queue dropped (its own ref gone, as when an entry ahead left: ar-9445) says the
  # group is stale, before it reads the compare.
  run run_queue_guard "$wf" '[{"number":41,"repo":"o/r"}]'
  assert_failure
  assert_output --partial 'refs/heads/gh-readonly-queue/main/pr-42-base is gone (the queue dropped or merged this group)'
  run grep -c compare "$BATS_TEST_TMPDIR/qg/calls"
  assert_output 0
  # Fail closed: a commit in the group that no queue ref heads (here #41's) runs nothing.
  run run_queue_guard "$wf" '[{"number":41,"repo":"o/r","ref":false},{"number":42,"repo":"o/r"}]'
  assert_failure
  assert_output --partial 'commit c41 in the group heads no queue ref (an entry ahead may have left the queue'
  # A head not ahead of the base (a rebuilt group's stale run) runs nothing either.
  QG_STATUS=diverged run run_queue_guard "$wf" '[{"number":42,"repo":"o/r"}]'
  assert_failure
  assert_output --partial 'is diverged of main (the base moved outside the queue, or the group was rebuilt)'
  # A transient API fault is read again; one that persists fails saying so, never as a fork.
  run run_queue_guard "$wf" '[{"number":42,"repo":"o/r"}]' 2
  assert_success
  assert_line 'sleep 5'
  assert_line 'sleep 10'
  assert_line --partial 'merge queue: #42 and the entries ahead'
  run run_queue_guard "$wf" '[{"number":42,"repo":"o/r"}]' 3
  assert_failure
  assert_output --partial 'the queue refs API read failed 3 times, not a fork'
  refute_output --partial 'fork head'
  run guarded_roots "$wf"
  assert_success
  # Negative controls: a root job that does not need the guard, and one that runs past its failure, are each caught.
  sed '/^  image:$/,/^    runs-on:/{/^    needs: queue-guard$/d}' "$wf" >"$BATS_TEST_TMPDIR/unguarded.yml"
  run guarded_roots "$BATS_TEST_TMPDIR/unguarded.yml"
  assert_failure
  assert_output --partial "'image'"
  sed "s/if: \&queue-clear .*/if: \&queue-clear \${{ always() }}/" "$wf" >"$BATS_TEST_TMPDIR/always.yml"
  run guarded_roots "$BATS_TEST_TMPDIR/always.yml"
  assert_failure
}

# run_queue_reap <runs> <live>: queue-guard's dropped-group step for run 1, the queue ref
# gh-readonly-queue/main/pr-42-a, under a stub gh whose run list answers <runs> ("<id> <status> <branch>"
# lines) and logs each cancel, and a stub git whose ls-remote prints each branch of <live> (one a line).
# QR_LIST_FAIL fails the run list read, QR_GIT_FAIL the ls-remote, QR_CANCEL_FAIL=<id> that run's cancel.
run_queue_reap() {
  local d=$BATS_TEST_TMPDIR/qr
  rm -rf "$d" && mkdir -p "$d/bin"
  python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-guard"]["steps"]
print([s for s in steps if s.get("name") == "Cancel the runs of dropped groups"][0]["run"])' "$WF" >"$d/step.sh"
  printf '%s\n' "$1" >"$d/runs"
  printf '%s\n' "$2" | sed '/./s|^|sha\trefs/heads/|' >"$d/live"
  touch "$d/calls"
  cat >"$d/bin/gh" <<EOF
#!/bin/bash
case \$* in
  'api --paginate repos/o/r/actions/runs?event=merge_group&status='*)
    [ -z "\${QR_LIST_FAIL:-}" ] || exit 1
    s=\${3##*status=} s=\${s%%&*}
    awk -v s="\$s" '\$2 == s { print \$1, \$3 }' '$d/runs' ;;
  'api -X POST repos/o/r/actions/runs/'*/cancel)
    id=\${4%/cancel} id=\${id##*/}
    [ "\$id" != "\${QR_CANCEL_FAIL:-}" ] || exit 1
    echo "cancel \$id" >>'$d/calls' ;;
  *) echo "unexpected gh \$*" >&2; exit 1 ;;
esac
EOF
  cat >"$d/bin/git" <<EOF
#!/bin/bash
[ "\$*" = "ls-remote https://github.com/o/r refs/heads/gh-readonly-queue/*" ] || { echo "unexpected git \$*" >&2; exit 1; }
[ -z "\${QR_GIT_FAIL:-}" ] || exit 128
cat '$d/live'
EOF
  printf '%s\n' '#!/bin/bash' 'shift; exec "$@"' >"$d/bin/timeout"
  chmod +x "$d/bin/gh" "$d/bin/git" "$d/bin/timeout"
  PATH="$d/bin:$PATH" GITHUB_SERVER_URL=https://github.com GITHUB_REPOSITORY=o/r GITHUB_RUN_ID=1 \
    HEAD_REF=refs/heads/gh-readonly-queue/main/pr-42-a bash -e "$d/step.sh"
}

# A dropped group's run is not cancelled by GitHub and held the pool's shards for hours (ci.md, the merge queue).
@test "a merge queue run cancels the queued and running runs of dropped groups, never its own or a live group's (ar-9148)" {
  local runs='1 in_progress gh-readonly-queue/main/pr-42-a
2 queued gh-readonly-queue/main/pr-43-b
3 queued gh-readonly-queue/main/pr-41-old
4 in_progress gh-readonly-queue/main/pr-44-old
5 pending gh-readonly-queue/main/pr-45-old'
  local live='gh-readonly-queue/main/pr-42-a
gh-readonly-queue/main/pr-43-b'
  run run_queue_reap "$runs" "$live"
  assert_success
  assert_output --partial 'merge queue: cancelled 3 run(s) of dropped groups'
  run cat "$BATS_TEST_TMPDIR/qr/calls"
  assert_output $'cancel 3\ncancel 4\ncancel 5'
  # Its own run is never cancelled, even on a branch the live read lacks.
  run run_queue_reap '1 in_progress gh-readonly-queue/main/pr-9-gone' "$live"
  assert_success
  run cat "$BATS_TEST_TMPDIR/qr/calls"
  assert_output ''
  # Inert, and green, when it cannot tell live from dead: its own ref missing, either read failing.
  run run_queue_reap "$runs" 'gh-readonly-queue/main/pr-43-b'
  assert_success
  assert_output --partial "pr-42-a is not among the live queue refs, so no dropped group's run is cancelled"
  run cat "$BATS_TEST_TMPDIR/qr/calls"
  assert_output ''
  QR_GIT_FAIL=1 run run_queue_reap "$runs" "$live"
  assert_success
  assert_output --partial 'git ls-remote of the queue refs failed'
  run cat "$BATS_TEST_TMPDIR/qr/calls"
  assert_output ''
  QR_LIST_FAIL=1 run run_queue_reap "$runs" "$live"
  assert_success
  assert_output --partial 'the merge_group run list read failed'
  run cat "$BATS_TEST_TMPDIR/qr/calls"
  assert_output ''
  # A cancel that fails warns, and the rest still go.
  QR_CANCEL_FAIL=3 run run_queue_reap "$runs" "$live"
  assert_success
  assert_output --partial 'cancelling run 3 (gh-readonly-queue/main/pr-41-old) failed'
  assert_output --partial 'cancelled 2 run(s)'
  # The step can never redden the guard: it continues on error, runs after a guard failure, and the job may cancel runs.
  run python3 -I -c 'import sys, yaml
j = yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-guard"]
s = j["steps"][-1]
print(s["name"], s.get("continue-on-error"), s.get("if"), s.get("timeout-minutes"), j["permissions"].get("actions"))' "$WF"
  assert_output 'Cancel the runs of dropped groups True ${{ !cancelled() }} 1 write'
}

@test "the merge queue gate: tests.yml triggers on merge_group, never cancels a queue run, splits its fast shards by CI_HOSTED_CAP, and saves no cache from one but the fleet fronts (toasty-spindle P4, ar-9054)" {
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml" act="$BATS_TEST_DIRNAME/../../.github/actions/bats-vendor/action.yml"
  run own_triggers "$wf"
  assert_line merge_group
  run sed -n '/^  merge_group:$/,/^  [a-z_]*:$/p' "$wf"
  assert_output --partial 'types: [checks_requested]'
  run queue_safe "$wf" "$act"
  assert_success
  # The one queue save it allows is queue-bin's fleet-bin save.
  run python3 -I -c 'import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["queue-bin"]["steps"]
print([(s["name"], s["with"]["name"]) for s in steps if s.get("if") == sys.argv[2].split("if: ", 1)[1]])' "$wf" "$FLEET_BIN_SAVE"
  assert_output "[('Save the front binaries', 'fleet-bin')]"
  run grep -cxF "$FLEET_BIN_SAVE" "$wf"
  assert_output 1
  # &pool sends every event but a fork's pull request to vars.LINUX_RUNNER_LIGHT; SHARD_FORK is set for a pull request alone, so a queue run's fast shards take the CI_HOSTED_CAP split.
  run grep -c "runs-on: &pool \${{ fromJSON((github.event_name != 'pull_request' ||" "$wf"
  assert_output 1
  run grep -c "^      SHARD_FORK: \${{ github.event_name == 'pull_request' &&" "$wf"
  assert_output 1
  # Negative controls: a cancel on the ref alone, and a cache save that skips only a pull request, are each caught.
  sed "s/ \&\& github.event_name != 'merge_group' }}/ }}/" "$wf" >"$BATS_TEST_TMPDIR/cancels.yml"
  run queue_safe "$BATS_TEST_TMPDIR/cancels.yml" "$act"
  assert_failure
  sed "s/github.event_name != 'pull_request' \&\& github.event_name != 'merge_group' \&\& steps.restore/github.event_name != 'pull_request' \&\& steps.restore/" "$act" >"$BATS_TEST_TMPDIR/act.yml"
  run queue_safe "$wf" "$BATS_TEST_TMPDIR/act.yml"
  assert_failure
}

# own_triggers <file>: the event names under the workflow's top-level on:, one per line.
own_triggers() { sed -n '/^on:$/,/^[a-z]/{s/^  \([a-z_]*\):.*/\1/p}' "$1"; }

@test "gate guard runs on pull_request in this public repo: GitHub blocks pull_request_target there, every run a startup_failure (ar-7916)" {
  local gg="$BATS_TEST_DIRNAME/../../.github/workflows/gate-guard.yml"
  run own_triggers "$gg"
  assert_line pull_request
  assert_line workflow_call
  refute_line pull_request_target
  # The docs check re-runs on a body edit only while edited stays in the types.
  run sed -n '/^  pull_request:$/,/^  [a-z_]*:$/p' "$gg"
  assert_output --regexp 'types: \[[^]]*edited'
  # Negative control: the trigger before the fix is caught.
  sed 's/^  pull_request:$/  pull_request_target:/' "$gg" >"$BATS_TEST_TMPDIR/prt.yml"
  run own_triggers "$BATS_TEST_TMPDIR/prt.yml"
  assert_line pull_request_target
  refute_line pull_request
}

@test "the hosted image seeder builds every image kind the fast matrix names, on main, never on a pull request" {
  local seed="$BATS_TEST_DIRNAME/../../.github/workflows/hosted-image.yml" want got
  # The kinds the fast matrix names are the ones its hosted shards restore; a seeder on another set saves keys no shard asks for.
  grep -vE '^#|^$' "$BATS_TEST_DIRNAME/../editors.txt" >"$BATS_TEST_TMPDIR/none"   # a pick of the editors files: an editors shard exists only for one
  want=$(SHARD_SECONDS=100 "$BATS_TEST_DIRNAME/../shard.sh" --matrix "$BATS_TEST_TMPDIR/none" unit=1 integ=1 editors=1 2>/dev/null | jq -r 'map(.kind) | unique[]' | tr '\n' ' ')
  got=$(sed -nE 's/^ *kind: \[(.*)\]$/\1/p' "$seed" | tr -d ' ' | tr ',' '\n' | sort -u | tr '\n' ' ')
  [ -n "$want" ] && [ "$got" = "$want" ] || { echo "seeder kinds '$got', matrix kinds '$want'"; return 1; }
  grep -qx '      TEST_IMAGE_KIND: ${{ matrix.kind }}' "$seed" || { echo "seeder env is not the matrix kind"; return 1; }
  # A pull_request trigger would run a fork's code with this job's cache write.
  run grep -nE '^\s*pull_request(_target)?:' "$seed"
  assert_failure
  run grep -nE 'branches: \[main\]' "$seed"
  assert_success
  # Each merge would cancel the cold build before its save, so main never got a copy.
  run grep -nE 'cancel-in-progress: true' "$seed"
  assert_failure
  # Negative control: a seeder that leaves the editors kind out is not the matrix's set.
  sed 's/kind: \[lean, editors\]/kind: [lean]/' "$seed" >"$BATS_TEST_TMPDIR/lean-only.yml"
  got=$(sed -nE 's/^ *kind: \[(.*)\]$/\1/p' "$BATS_TEST_TMPDIR/lean-only.yml" | tr -d ' ' | tr ',' '\n' | sort -u | tr '\n' ' ')
  [ "$got" != "$want" ] || fail "a lean-only seeder passed"
}

# needs_editors <tests dir>: the fast-tier files that run bun or nvim: a skip-on-missing guard, a headless nvim or a bun run (this file names the pattern, so it is left out).
needs_editors() {
  (cd "$1" && grep -lE 'command -v (nvim|bun)|need_nvim|\bnvim --headless|^\s*(run )?(PATH="[^"]*" )?(nvim|bun) ' unit/*.bats integ/*.bats | grep -vx unit/ci_gate.bats | sort)
}

@test "every fast file that runs bun or nvim is in tests/editors.txt, and every entry is a real unit or integ file" {
  local tests="$BATS_TEST_DIRNAME/.." listed
  listed=$(grep -vE '^#|^$' "$tests/editors.txt" | sort)
  run needs_editors "$tests"
  assert_success
  [ -n "$output" ] || fail "the pattern found no file that runs bun or nvim"
  [ "$output" = "$listed" ] || fail "editors.txt differs from the files that run bun or nvim: $(diff <(echo "$output") <(echo "$listed"))"
  # Negative control: a file that runs nvim but is not listed is named by the same comparison.
  mkdir -p "$BATS_TEST_TMPDIR/t/unit" "$BATS_TEST_TMPDIR/t/integ"
  : >"$BATS_TEST_TMPDIR/t/integ/quiet.bats"
  printf '@test "x" {\n  nvim --headless -c q\n}\n' >"$BATS_TEST_TMPDIR/t/unit/sneaky.bats"
  run needs_editors "$BATS_TEST_TMPDIR/t"
  assert_output 'unit/sneaky.bats'
}

@test "a job container's registry password is never empty, so a fork's run (no secrets) passes Set up job (ar-9090)" {
  # One credentials block (the anchor) that every job container reuses.
  run grep -cE '^ +credentials:$' "$WF"
  assert_output 0
  run grep -cE '^ +credentials: &registry-login$' "$WF"
  assert_output 1
  [ "$(grep -cE '^ +credentials: \*registry-login$' "$WF")" -ge 2 ] || fail "want the rust-image containers (queue-bin, notes) on the anchor"
  # An empty password is "Unexpected value" at template time; the fallback keeps it non-empty.
  run grep -cE '^ +password: ' "$WF"
  assert_output 1
  run grep -cE "^ +password: \\\$\{\{ secrets\.CI_REGISTRY_PASSWORD \|\| '[^']+' \}\}\$" "$WF"
  assert_output 1
}

# run_group_alive <job> <git rc>: <job>'s first step, the merge queue's dead-group check, under a stub git
# that logs its arguments and exits <git rc>. Exit 3 with a reason when the job's first step is not that check.
run_group_alive() {
  local d=$BATS_TEST_TMPDIR/ga
  rm -rf "$d" && mkdir -p "$d/bin"
  python3 -I -c 'import sys, yaml
s = yaml.safe_load(open(sys.argv[1]))["jobs"][sys.argv[2]]["steps"][0]
ok = s.get("if") == "github.event_name == '"'"'merge_group'"'"'" and s.get("env", {}).get("HEAD_REF") == "${{ github.event.merge_group.head_ref }}"
print(s["run"] if ok else "echo \"%s: the first step is %s, not the merge group check\"; exit 3" % (sys.argv[2], s.get("name") or s.get("uses")))' "$WF" "$1" >"$d/step.sh"
  printf '%s\n' '#!/bin/bash' "echo \"git \$*\" >>'$d/calls'" "exit $2" >"$d/bin/git"
  printf '%s\n' '#!/bin/bash' 'shift; exec "$@"' >"$d/bin/timeout"
  chmod +x "$d/bin/git" "$d/bin/timeout"
  PATH="$d/bin:$PATH" GITHUB_SERVER_URL=https://github.com GITHUB_REPOSITORY=o/r HEAD_REF=refs/heads/gh-readonly-queue/main/pr-42-abc123 bash -e "$d/step.sh"
}

# A queue run whose group was dropped or rebuilt is not cancelled, and its queued jobs held the pool (ci.md, the merge queue).
@test "a merge queue run's late jobs fail at their first step once the group's ref is gone, and run on any other git answer (ar-9105)" {
  local job
  # The jobs that carry the check: each one that can start after the group is dropped. Adding or dropping one is deliberate.
  run python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
print(" ".join(n for n, j in jobs.items() if any(s.get("name") == "The merge group is still in the queue" for s in j.get("steps", []))))' "$WF"
  assert_output 'fast fast-again ui rust notes-bin notes lint'
  for job in fast fast-again ui rust notes-bin notes lint; do
    run run_group_alive "$job" 2
    assert_failure 1
    assert_output --partial 'refs/heads/gh-readonly-queue/main/pr-42-abc123 is gone'
    run cat "$BATS_TEST_TMPDIR/ga/calls"
    assert_output 'git ls-remote --exit-code https://github.com/o/r refs/heads/gh-readonly-queue/main/pr-42-abc123'
    run run_group_alive "$job" 0
    assert_success
    assert_output ''
    # A network fault or a timeout never fails a live group: the job runs.
    run run_group_alive "$job" 124
    assert_success
    assert_output --partial 'git ls-remote exited 124'
  done
}

# A queue shard cut at the 10-minute guard uploaded nothing and held its pod the whole time (ar-9105);
# the deadline stop reports each cut file as a failing testcase, so the gate reads a cut as red.
@test "the fast shard stops at its deadline on a merge queue run as on main, never on a pull request" {
  run python3 -I -c 'import sys, yaml
job = yaml.safe_load(open(sys.argv[1]))["jobs"]["fast"]
print(next(s for s in job["steps"] if s.get("name") == "Fast tier shard")["env"]["SHARD_STOP"])' "$WF"
  assert_success
  assert_output "\${{ github.event_name == 'merge_group' || (github.ref == 'refs/heads/main' && github.event_name != 'pull_request') }}"
}

# A step that runs repo code after a checkout, under !cancelled() or always(), runs after a red
# checkout too, on the workspace the action emptied: tests/docker.sh was missing and the step ended
# exit 127 under "Executing the custom container implementation failed", which hid the checkout
# (run 50422650350, ar-10595). Each such step names a step outcome, the checkout's or one that follows it.
after_checkout_unguarded() {
  python3 -I -c 'import sys, yaml
for name, job in yaml.safe_load(open(sys.argv[1]))["jobs"].items():
    cid = None
    for step in job.get("steps", []):
        if str(step.get("uses", "")).startswith("actions/checkout@"):
            cid = step.get("id") or "<no id>"
            continue
        cond = str(step.get("if", ""))
        if cid and ("run" in step or str(step.get("uses", "")).startswith("./")) and ("!cancelled()" in cond or "always()" in cond or "failure()" in cond) and ".outcome ==" not in cond:
            print("%s: %s" % (name, step.get("name", step["run"][:40])))' "$1"
}

@test "tests.yml: no step runs repo code after a failed checkout under !cancelled() without naming its outcome" {
  run after_checkout_unguarded "$WF"
  assert_success
  assert_output ''
  # Negative control: the lint job's steps with their guard dropped are named.
  sed "s/ \&\& steps.checkout.outcome == 'success' }}/ }}/" "$WF" >"$BATS_TEST_TMPDIR/unguarded.yml"
  run after_checkout_unguarded "$BATS_TEST_TMPDIR/unguarded.yml"
  assert_success
  assert_output --partial 'secret scan (gitleaks)'
}
