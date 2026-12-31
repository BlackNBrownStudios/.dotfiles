#!/usr/bin/env bats
# tests/tier-cost.py: the gate job's listing of every bats file whose median case passes its tier's bar
# in .config/test-tiers/cost.conf (plan pasted-content-id-0926-4872-jazzy-music, P2).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  TC="$BATS_TEST_DIRNAME/../tier-cost.py"
  J="$BATS_TEST_TMPDIR/junit"
  CONF="$BATS_TEST_TMPDIR/cost.conf"
  printf '# bars\ntier unit 1\ntier integ 3\n' >"$CONF"
  N=0
}

# suite JOBDIR NAME TIME... -> one bats report.xml holding one suite with a case per TIME
suite() {
  local dir="$J/$1/$((++N))" name="$2" t
  shift 2
  mkdir -p "$dir"
  {
    printf '<testsuites><testsuite name="%s">' "$name"
    for t in "$@"; do printf '<testcase name="c%s" time="%s"/>' "$((++N))" "$t"; done
    printf '</testsuite></testsuites>\n'
  } >"$dir/report.xml"
}

@test "negative control: a unit file whose median case is over 1 s is listed, one at 1 s or under is not" {
  suite junit-unit-1 /work/tests/unit/slow/slow.bats 0.2 2.5 4
  suite junit-unit-2 unit/quick.bats 0.1 1 3
  run python3 "$TC" --conf "$CONF" "$J"
  assert_success
  assert_output --partial '`unit`: 1 of 2 files have a median case over 1 s'
  assert_line '| slow/slow.bats | 3 | 2.50 | 7 |'
  refute_output --partial 'quick.bats'
}

@test "each tier is judged by its own bar, and a tier with no bar is named, not dropped" {
  suite junit-integ-1 verb.bats 2 2.9
  suite junit-ui-tmux-3.8 screen.bats 30
  run python3 "$TC" --conf "$CONF" "$J"
  assert_success
  assert_output --partial '`integ`: 0 of 1 files have a median case over 3 s'
  assert_output --partial '`ui`: 1 files ran, and the conf has no bar for this tier'
}

@test "a skipped case adds no time, and a costlier file sorts first" {
  suite junit-unit-1 a.bats 2 2
  suite junit-unit-1 b.bats 5 5
  mkdir -p "$J/junit-unit-3/x"
  printf '<testsuites><testsuite name="c.bats"><testcase name="s" time="0"><skipped/></testcase><testcase name="r" time="3"/></testsuite></testsuites>\n' >"$J/junit-unit-3/x/report.xml"
  run python3 "$TC" --conf "$CONF" "$J"
  assert_success
  assert_line '| c.bats | 1 | 3.00 | 3 |'
  [[ "$output" == *'| b.bats '*'| a.bats '* ]]
}

@test "no report, a broken report or a bad conf line exits 2" {
  mkdir -p "$J"
  run -2 python3 "$TC" --conf "$CONF" "$J"
  assert_output --partial 'no bats report'
  mkdir -p "$J/junit-unit-1"
  printf '<testsuites>' >"$J/junit-unit-1/report.xml"
  run -2 python3 "$TC" --conf "$CONF" "$J"
  printf 'unit 1\n' >"$CONF"
  run -2 python3 "$TC" --conf "$CONF" "$J"
  assert_output --partial 'want `tier <name> <seconds>`'
}

@test "the repo's conf parses and carries a bar for each bats tier" {
  run python3 -c 'import importlib.util,sys; s=importlib.util.spec_from_file_location("tc",sys.argv[1]); m=importlib.util.module_from_spec(s); s.loader.exec_module(m); b=m.bars(m.CONF); print(sorted(b))' "$TC"
  assert_success
  assert_output "['integ', 'ui', 'unit']"
}
