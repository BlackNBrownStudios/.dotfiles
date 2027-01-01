#!/usr/bin/env bats
# The factory definition (ar-11656, .local/src/docs/factory.md) through the CLI that reads it: the public
# fixture is valid, a planted fault is named with exit 1, and the private overlay's own file is valid
# against its real roles, harnesses, settings and project map and equals the fixture. The overlay's cases
# skip where it is absent, as in public CI; the queue-doc workflow runs them, and a skip fails that run.
# The loader's own rules are the crate's tests (agent-core/src/factory/tests.rs).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/private'
  sandbox_init basic
  FIXTURE="$TESTS_DIR/fixtures/factory/factory"
  PRIVATE="${DOTFILES_PRIVATE:-$REAL_HOME/.dotfiles-private}"
  REAL="$PRIVATE/.config/agentctl/factory"
}

# need_real -> skips with no overlay checkout, fails when the overlay has no definition
need_real() {
  has_private || skip "private: $PRIVATE is not a checkout, factory.json unchecked"
  [ -f "$REAL/factory.json" ] || fail "no $REAL/factory.json: the overlay must carry the definition"
}

@test "the fixture is a valid definition" {
  AGENT_FACTORY_DIR="$FIXTURE" run agent-core factory check
  assert_success
}

@test "negative control: a definition with no redmain, an unknown stage, an endless review loop or no pipeline states fails the check" {
  local top="$BATS_TEST_TMPDIR/agentctl" edit says
  while IFS=$'\t' read -r edit says; do
    rm -rf "$top"; cp -r "$TESTS_DIR/fixtures/factory" "$top"
    jq "$edit" "$FIXTURE/factory.json" > "$top/factory/factory.json"
    AGENT_FACTORY_DIR="$top/factory" run agent-core factory check
    assert_failure 1
    assert_output --partial "$says"
  done <<'CASES'
.gates.order -= ["redmain"]	redmain is required after checks
.stages.plan.to[0].stage = "ghost"	"ghost", which is no stage
del(.stages.review.max_runs)	a loop through land, review has no limit
.pipeline.states = []	pipeline: it lists no states
CASES
}

@test "the overlay's definition is valid against its own roles, harnesses and project map" {
  need_real
  AGENT_FACTORY_DIR="$REAL" PROJECT_MAP_FILE="$PRIVATE/.config/shared-hooks/project-map.json" run agent-core factory check
  assert_success
}

@test "the overlay's base definition equals the fixture" {
  need_real
  run diff <(jq -S . "$FIXTURE/factory.json") <(jq -S . "$REAL/factory.json")
  assert_success
}

# own_tree <project> <patch filter> -- a fixture tree where that project's file is the filter's output on the base
own_tree() {
  local top="$BATS_TEST_TMPDIR/agentctl"
  rm -rf "$top"; cp -r "$TESTS_DIR/fixtures/factory" "$top"; mkdir "$top/factory/projects"
  jq "$2" "$FIXTURE/factory.json" > "$top/factory/projects/$1.json"
  export AGENT_FACTORY_DIR="$top/factory" PROJECT_MAP_FILE="$BATS_TEST_TMPDIR/map.json"
  printf '%s' '{"trackers":{"app":{"lab":"home"},"rc":{"owner":"app"},"game":{"lab":"home"}}}' > "$PROJECT_MAP_FILE"
}

@test "a project's file changes that project alone, and a repo another project owns reads its owner's (ar-11662)" {
  own_tree app '{stages: {review: {max_runs: 2}}}'
  run agent-core factory check
  assert_success
  run agent-core factory diff game
  assert_output 'game runs on the base definition'
  local p
  for p in app rc; do
    run agent-core factory diff "$p"
    assert_output 'stages.review.max_runs: 5 -> 2'
    run agent-core factory show "$p"
    assert_line 'stages.review.max_runs = 2  (projects/app.json)'
  done
}

@test "negative control: a file named for a repo another project owns fails the check, as no item reads it (ar-11662)" {
  own_tree rc '{stages: {review: {max_runs: 2}}}'
  run agent-core factory check
  assert_failure 1
  assert_output 'projects/rc.json: its work runs as app, so name it app.json'
}

# lost_rules <base.json> <effective.json> -- the base's land rules the other lacks, its sample rule aside
lost_rules() {
  jq -cn --slurpfile b "$1" --slurpfile p "$2" \
    '[$b[0].stages.land.to[] | select(.when.sample | not)] - $p[0].definition.stages.land.to | .[]'
}

@test "negative control: lost_rules names a base land rule a project's list lacks (ar-11662)" {
  own_tree app '{stages: {land: {to: [.stages.land.to[] | select(.when.unproven | not)]}}}'
  agent-core factory show app --json > "$BATS_TEST_TMPDIR/app.json"
  run lost_rules "$FIXTURE/factory.json" "$BATS_TEST_TMPDIR/app.json"
  assert_output --partial '"unproven":true'
  own_tree app '{stages: {land: {to: [.stages.land.to[] | if .when.sample then .when.sample = 2 else . end]}}}'
  agent-core factory show app --json > "$BATS_TEST_TMPDIR/app.json"
  run lost_rules "$FIXTURE/factory.json" "$BATS_TEST_TMPDIR/app.json"
  assert_success
  assert_output ''
}

@test "each of the overlay's project files changes something and keeps the base's land rules (ar-11662)" {
  need_real
  export AGENT_FACTORY_DIR="$REAL" PROJECT_MAP_FILE="$PRIVATE/.config/shared-hooks/project-map.json"
  local f p
  for f in "$REAL"/projects/*.json; do
    [ -e "$f" ] || continue
    p=$(basename "$f" .json)
    run agent-core factory diff "$p"
    assert_success
    refute_output "$p runs on the base definition"
    agent-core factory show "$p" --json > "$BATS_TEST_TMPDIR/own.json"
    run lost_rules "$REAL/factory.json" "$BATS_TEST_TMPDIR/own.json"
    assert_success
    assert_output ''
  done
}
