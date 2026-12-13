#!/usr/bin/env bats
# tests/split-bats.py: a slow bats file split into contiguous parts by its per-test JUnit times, its helpers
# moved to the family .bash that every part loads (ar-9351).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SPLIT="$BATS_TEST_DIRNAME/../split-bats.py"
  D="$BATS_TEST_TMPDIR/t"
  mkdir -p "$D/junit/junit-unit-0"
  # %test: bats rewrites an @test line even inside a heredoc.
  sed 's/^%test/@test/' >"$D/x_part2.bats" <<'EOF'
#!/usr/bin/env bats
# x, part two.
# shard-seconds: 9 (old)
load 'common'
# make_it -- a helper the tests share
make_it() {
  echo made
}

# the first test's comment
%test "one" {
  make_it
}

%test "two \"quoted\"" {
  true
}
once() { true; }

%test "three" {
  once
}

%test "four" {
  true
}
EOF
  cat >"$D/junit/junit-unit-0/report.xml" <<'EOF'
<testsuites><testsuite name="x_part2.bats">
<testcase name="one" time="60"/><testcase name="two &quot;quoted&quot;" time="50"/>
<testcase name="three" time="40"/>
</testsuite></testsuites>
EOF
}

@test "the file keeps its first tests, the next part takes the rest, and the helpers move to the family .bash" {
  run python3 "$SPLIT" "$D/x_part2.bats" "$D/junit" --run 7 --item ar-1 --target 100
  assert_success
  assert_output --partial "'four' is not in the JUnit; it weighs 0 s"
  # 150 s at a 100 s target is two parts, split where the larger is smallest: 60 | 50+40+0.
  assert_line --regexp '^ +60.0 s +1 tests .*/x_part2.bats$'
  assert_line --regexp '^ +90.0 s +3 tests .*/x_part3.bats$'
  sed 's/^%test/@test/' <<'EOF' | diff - "$D/x_part2.bats"
#!/usr/bin/env bats
# x, part two.
# shard-seconds: 60 (main run 7's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'common'
load 'x'

# the first test's comment
%test "one" {
  make_it
}
EOF
  run cat "$D/x_part3.bats"
  assert_line --index 1 "# A part of x.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-1)."
  assert_line --index 2 "# shard-seconds: 90 (main run 7's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)"
  assert_line --index 3 "load 'common'"
  assert_line --index 4 "load 'x'"
  assert_line --index 5 '@test "two \"quoted\"" {'
  refute_output --partial 'once()'
  run cat "$D/x.bash"
  assert_line '# make_it -- a helper the tests share'
  assert_line 'make_it() {'
  assert_line 'once() { true; }'
}

@test "negative control: a family .bash already there stops the split before it writes anything" {
  : >"$D/x.bash"
  cp "$D/x_part2.bats" "$D/before"
  run python3 "$SPLIT" "$D/x_part2.bats" "$D/junit" --run 7 --item ar-1 --target 100
  assert_failure
  assert_output --partial 'x.bash exists: move them into it by hand'
  cmp "$D/before" "$D/x_part2.bats"
  [ ! -e "$D/x_part3.bats" ]
}

@test "negative control: a column-0 } inside a test's heredoc stops the split, never lifting the test's tail into the .bash" {
  sed 's/^%test/@test/' >"$D/y.bats" <<'EOF'
#!/usr/bin/env bats
load 'common'

%test "one" {
  cat >f <<'X'
}
X
  run cat f
}

%test "two" {
  true
}
EOF
  printf '<testsuites><testsuite name="y.bats"><testcase name="one" time="90"/><testcase name="two" time="90"/></testsuite></testsuites>\n' >"$D/junit/junit-unit-0/report.xml"
  run python3 "$SPLIT" "$D/y.bats" "$D/junit" --run 7 --item ar-1 --target 100
  assert_failure
  assert_output --partial "y.bats:7: a top-level line that is no function or assignment ('X')"
  [ ! -e "$D/y.bash" ] && [ ! -e "$D/y_part2.bats" ]
}
