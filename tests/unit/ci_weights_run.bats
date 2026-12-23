#!/usr/bin/env bats
# tests/weights-run.sh, which finds the main run that saved an artifact (shard-weights, fn-trace), and
# the tests.yml steps that trace the daily sweep run and read the function trace map back. The rest of
# the workflow's gate: unit/ci_gate.bats.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# weights_run <json>: tests/weights-run.sh with a stub curl that answers the artifact list with <json>
# (STUB_CURL_RC, when set, is curl's exit code and prints nothing).
weights_run() {
  local d=$BATS_TEST_TMPDIR/wr
  rm -rf "$d" && mkdir -p "$d/bin"
  printf '%s\n' '#!/bin/bash' 'echo "curl $*" >>"$W/calls.log"' '[ -z "${STUB_CURL_RC:-}" ] || exit "$STUB_CURL_RC"' 'printf "%s\n" "$STUB_JSON"' >"$d/bin/curl"
  chmod +x "$d/bin/curl"
  PATH="$d/bin:$PATH" W=$d STUB_JSON=$1 GH_TOKEN=t GITHUB_REPOSITORY=o/r "$BATS_TEST_DIRNAME/../weights-run.sh" "${@:2}"
}

@test "weights-run.sh names the run of the newest live shard-weights artifact, nothing when none exists, and fails when the API cannot be read" {
  run weights_run '{"artifacts":[{"created_at":"2026-12-01T01:00:00Z","expired":false,"workflow_run":{"id":11,"head_branch":"main","head_repository_id":7,"repository_id":7}},{"created_at":"2026-12-03T01:00:00Z","expired":false,"workflow_run":{"id":33,"head_branch":"main","head_repository_id":7,"repository_id":7}},{"created_at":"2026-12-05T01:00:00Z","expired":true,"workflow_run":{"id":55,"head_branch":"main","head_repository_id":7,"repository_id":7}},{"created_at":"2026-12-02T01:00:00Z","expired":false,"workflow_run":{"id":22,"head_branch":"main","head_repository_id":7,"repository_id":7}}]}'
  assert_success
  assert_output 33
  run grep -c 'name=shard-weights' "$BATS_TEST_TMPDIR/wr/calls.log"
  assert_output 1
  # A newer artifact from a branch run or a fork run is never read: only a main run of this repo.
  run weights_run '{"artifacts":[{"created_at":"2026-12-01T01:00:00Z","expired":false,"workflow_run":{"id":11,"head_branch":"main","head_repository_id":7,"repository_id":7}},{"created_at":"2026-12-09T01:00:00Z","expired":false,"workflow_run":{"id":99,"head_branch":"feature","head_repository_id":7,"repository_id":7}},{"created_at":"2026-12-09T02:00:00Z","expired":false,"workflow_run":{"id":98,"head_branch":"main","head_repository_id":8,"repository_id":7}}]}'
  assert_success
  assert_output 11
  # Nothing saved yet, or every artifact expired: no output and success, the weights job warns.
  run weights_run '{"artifacts":[]}'
  assert_success
  assert_output ''
  run weights_run '{"artifacts":[{"created_at":"2026-12-05T01:00:00Z","expired":true,"workflow_run":{"id":55,"head_branch":"main","head_repository_id":7,"repository_id":7}}]}'
  assert_success
  assert_output ''
  # A failed call or an answer that is not the list is a failure, never "no table".
  STUB_CURL_RC=22 run weights_run '{}'
  assert_failure
  assert_output --partial 'could not list the shard-weights artifacts'
  run weights_run '<html>502</html>'
  assert_failure
}

@test "the function trace map: the daily sweep run traces its shards and the gate builds the map, a PR's pick reads it, and a missing map never fails weights (ci-queue-run-pick P5)" {
  # weights-run.sh looks up the artifact it is named, and refuses a name it would put in the URL unchecked.
  run weights_run '{"artifacts":[{"created_at":"2026-12-01T01:00:00Z","expired":false,"workflow_run":{"id":11,"head_branch":"main","head_repository_id":7,"repository_id":7}}]}' fn-trace
  assert_success
  assert_output 11
  run grep -c 'name=fn-trace&' "$BATS_TEST_TMPDIR/wr/calls.log"
  assert_output 1
  run weights_run '{}' 'x&name=y'
  assert_failure 2
  run python3 -I -c 'import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
w = {s.get("id"): s for s in jobs["weights"]["steps"]}
order = [s.get("id") for s in jobs["weights"]["steps"]]
fast = [s for s in jobs["fast"]["steps"] if s.get("name") == "Fast tier shard"][0]
up = [s for s in jobs["fast"]["steps"] if s.get("name") == "Upload the function trace"][0]
g = {s.get("id"): s for s in jobs["gate"]["steps"]}
print(w["find-trace"]["run"].count("tests/weights-run.sh fn-trace"), w["find-trace"].get("continue-on-error"), w["trace"].get("continue-on-error"),
  order.index("trace") < order.index("plan"), "PICK_FN_MAP=" in w["plan"]["run"])
sweep = "needs.image.outputs.sweep == " + chr(39) + "true" + chr(39)
print(sweep in fast["env"]["FN_TRACE"], sweep in up["if"], up["with"]["path"])
print("env.FULL" not in g["traces"]["if"] and "github.event_name" not in g["traces"]["if"] and sweep in g["traces"]["if"] and "steps.junit.outcome == " in g["traces"]["if"],
  "tests/fn-trace.sh --junit junit fn-trace" in g["trace-map"]["run"], g["trace-map"].get("continue-on-error"))
# The map needs agent-core in this job, and the gate step is red on a sweep that saved none (ar-11226).
ids = [s.get("id") for s in jobs["gate"]["steps"]]
last = jobs["gate"]["steps"][-1]
print("queue-bin" in jobs["gate"]["needs"], g["trace-core"]["uses"], ids.index("traces") < ids.index("trace-core") < ids.index("trace-map") < ids.index("trace-save"),
  "steps.trace-core.outcome == " in g["trace-map"]["if"], g["trace-save"]["with"]["name"])
print(last.get("if"), last.get("continue-on-error"), sweep in last["env"]["MAP_LOST"], "steps.trace-save.outcome != " in last["env"]["MAP_LOST"])
open(sys.argv[2], "w").write(last["run"])' "$WF" "$BATS_TEST_TMPDIR/gate.sh"
  assert_output "$(printf '%s\n' '1 True True True True' 'True True tests/artifacts/fn-trace/' 'True True True' \
    'True ./.github/actions/queue-bin True True fn-trace' 'None None True True')"
  # The step itself: every job green, with the map saved, then lost; a red job stays red and still names the lost map.
  export NEEDS='{"a":{"result":"success"}}' MAP_STEPS='map failure'
  MAP_LOST=false run bash -e "$BATS_TEST_TMPDIR/gate.sh"
  assert_success
  refute_output --partial '::error::'
  MAP_LOST=true run bash -e "$BATS_TEST_TMPDIR/gate.sh"
  assert_failure
  assert_output --partial 'saved no function trace map'
  NEEDS='{"a":{"result":"failure"}}' MAP_LOST=true run bash -e "$BATS_TEST_TMPDIR/gate.sh"
  assert_failure
  assert_output --partial 'map failure'
  # run-bats.sh writes the traces where that upload reads them.
  run grep -c 'trace_dir=$trace_root/tests/artifacts/fn-trace$' "$BATS_TEST_DIRNAME/../run-bats.sh"
  assert_output 1
}
