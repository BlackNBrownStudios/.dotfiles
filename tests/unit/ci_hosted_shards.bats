#!/usr/bin/env bats
# .github/workflows/tests.yml's fast shards on GitHub-hosted: the runner, image load and fork rule of a
# shard the matrix names hosted, and the queue-bin step that splits the shards between hosted and the pool.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# hosted_faults <wf>: what a fast shard the matrix names hosted still gets wrong: a runner other than
# GitHub-hosted, a job container (the registry is the home LAN's), or no image load of its own
hosted_faults() {
  grep -qF -- "runs-on: &job-pod \${{ fromJSON(matrix.runner == 'hosted' && '\"ubuntu-24.04\"' || " "$1" || echo "runs-on: a hosted shard is not sent to ubuntu-24.04"
  grep -qF -- "image: \${{ matrix.runner != 'hosted' && (matrix.kind == 'editors' && needs.image.outputs.editors-image || needs.image.outputs.job-image) || '' }}" "$1" || echo "container: a hosted shard keeps the job image"
  grep -qF -- "(needs.image.outputs.job-image == '' || matrix.runner == 'hosted')" "$1" || echo "test-image: a hosted shard loads no image"
  # The fork rule: the queue-bin job asks the same fork question as the &pool anchor, and a fork
  # sends every shard hosted whatever the hosted-free count says.
  grep -qF 'counts=$(tests/hosted-busy.sh "$GITHUB_RUN_ID")' "$1" || echo "queue-bin: the hosted-free count does not read the live hosted load"
  grep -qF '::notice title=pool shards::' "$1" || echo "queue-bin: no pool shards notice for other runs' home line"
  grep -qF '::notice title=home set::$HOME_LABELS' "$1" || echo "queue-bin: no home set notice, so other runs cannot tell whose line its shards join"
  # The shards wait for nothing past this step, so the count is minutes fresher than a plan made in the
  # weights job (run 51228814002: 186 of the cap 60 read, hosted with room when its shards were created).
  python3 -I - "$1" <<'EOF'
import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
holders = [n for n, j in jobs.items() if any("title=hosted shards" in str(s.get("run")) for s in j.get("steps", []))]
q = jobs["queue-bin"]
# The step's env over the job's: a setting left on another job reaches the split empty.
env = {**q.get("env", {}), **(q["steps"][-1].get("env") or {})}
if "head.repo.full_name != github.repository" not in str(env.get("SHARD_FORK")): print("queue-bin: no fork test on SHARD_FORK")
if env.get("HOME_LABELS") != "${{ needs.image.outputs.job-pod != '' && needs.image.outputs.job-pod || vars.LINUX_RUNNER_LIGHT }}": print("queue-bin: HOME_LABELS is not the set the pool shards take")
if env.get("HOSTED_CAP") != "${{ vars.CI_HOSTED_CAP }}": print("queue-bin: HOSTED_CAP is not the CI_HOSTED_CAP variable")
if env.get("WEIGHTS_TABLE") != "${{ needs.weights.outputs.table }}": print("queue-bin: the split gets no weights table")
if q.get("permissions", {}).get("checks") != "read": print("queue-bin: it cannot read other runs' notices (checks: read)")
if holders != ["queue-bin"]: print("queue-bin: the hosted shards notice is in", holders)
if "::notice title=hosted shards::" not in str(q["steps"][-1].get("run")): print("queue-bin: a step follows the split")
if str(q["steps"][-1].get("run")).count("::notice title=hosted shards::") > 1: print("queue-bin: not one hosted shards notice")
if "weights" in str(q.get("if")): print("queue-bin: a failed pick takes the fronts from ui, notes and fail-before too")
if q["steps"][-1].get("if") != "${{ needs.weights.result == 'success' }}": print("queue-bin: the split does not skip on a failed pick")
up = next(s for s in q["steps"] if (s.get("with") or {}).get("name") == "fleet-bin")
if up["with"].get("overwrite") is not True: print("queue-bin: a rerun after a failed split cannot upload the fronts again")
if "weights" not in q["needs"]: print("queue-bin: it does not wait for the pick")
if "queue-bin" not in jobs["fast"]["needs"]: print("fast: it does not wait for the split")
for n in jobs["fast"]["needs"]:
    if n != "queue-bin" and n not in q["needs"]: print(f"fast: it waits for {n}, which may end after the split")
EOF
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
  assert_output --partial "queue-bin: no fork test"
  sed '/tests\/hosted-busy.sh/d' "$WF" >"$BATS_TEST_TMPDIR/nolive.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/nolive.yml"
  assert_output --partial "queue-bin: the hosted-free count does not read the live hosted load"
  sed '/title=pool shards/d' "$WF" >"$BATS_TEST_TMPDIR/nopool.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/nopool.yml"
  assert_output --partial "queue-bin: no pool shards notice"
  sed '/title=home set/d' "$WF" >"$BATS_TEST_TMPDIR/noset.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/noset.yml"
  assert_output --partial "queue-bin: no home set notice"
  sed "/^      HOME_LABELS:/s/needs.image.outputs.job-pod != '' && needs.image.outputs.job-pod || //" "$WF" >"$BATS_TEST_TMPDIR/prset.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/prset.yml"
  assert_output --partial "queue-bin: HOME_LABELS is not the set"
  sed 's/^    needs: \[image, weights\]$/    needs: image/' "$WF" >"$BATS_TEST_TMPDIR/early.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/early.yml"
  assert_output --partial "queue-bin: it does not wait for the pick"
  assert_output --partial "fast: it waits for weights, which may end after the split"
  sed "/^        id: split$/,/^        env:$/{/^        if:/d}" "$WF" >"$BATS_TEST_TMPDIR/noskip.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/noskip.yml"
  assert_output "queue-bin: the split does not skip on a failed pick"
  sed "/^  queue-bin:$/,/^    runs-on:/s/needs.image.result == 'success' }}/needs.image.result == 'success' \&\& needs.weights.result == 'success' }}/" "$WF" >"$BATS_TEST_TMPDIR/whole.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/whole.yml"
  assert_output "queue-bin: a failed pick takes the fronts from ui, notes and fail-before too"
  sed '/The split after this can fail the job/{n;d}' "$WF" >"$BATS_TEST_TMPDIR/once.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/once.yml"
  assert_output "queue-bin: a rerun after a failed split cannot upload the fronts again"
  # A setting moved to the weights job, where the split does not run, is named.
  python3 -I - "$WF" "$BATS_TEST_TMPDIR" <<'EOF'
import sys, yaml
for key in ("HOSTED_CAP", "HOME_LABELS", "SHARD_FORK", "checks"):
    wf = yaml.safe_load(open(sys.argv[1]))
    kind = "permissions" if key == "checks" else "env"
    q, w = wf["jobs"]["queue-bin"], wf["jobs"]["weights"]
    w.setdefault(kind, {})[key] = q[kind].pop(key)
    yaml.safe_dump(wf, open(f"{sys.argv[2]}/moved-{key}.yml", "w"), width=100000)
EOF
  local key
  for key in HOSTED_CAP HOME_LABELS SHARD_FORK checks; do
    run hosted_faults "$BATS_TEST_TMPDIR/moved-$key.yml"
    assert_output --regexp "queue-bin: .*$key"
  done
  sed '/::notice title=home set::/a\      - run: echo late' "$WF" >"$BATS_TEST_TMPDIR/late.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/late.yml"
  assert_output --partial "queue-bin: a step follows the split"
  sed '/::notice title=hosted shards::/p' "$WF" >"$BATS_TEST_TMPDIR/twice.yml"
  run hosted_faults "$BATS_TEST_TMPDIR/twice.yml"
  assert_output --partial "queue-bin: not one hosted shards notice"
}
