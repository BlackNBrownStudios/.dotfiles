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

@test "each settings key the overlay's definition samples by is in its settings registry" {
  need_real
  local keys k
  keys=$(jq -r '.. | objects | .sample? | strings' "$REAL"/factory.json)
  [ -n "$keys" ] || fail "the definition names no settings key, so this checked nothing"
  for k in $keys; do
    jq -e --arg k "$k" 'any(.settings[]; .key == $k)' "$PRIVATE/.config/agentctl/settings.json" || fail "no setting $k"
  done
}

@test "the overlay's base definition equals the fixture" {
  need_real
  run diff <(jq -S . "$FIXTURE/factory.json") <(jq -S . "$REAL/factory.json")
  assert_success
}
