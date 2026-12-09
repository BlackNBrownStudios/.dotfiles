#!/usr/bin/env bats
# tests/shard.sh: the CI fast tier's split across runners. The invariant is that every file of a
# tier runs in exactly one shard, whatever the weights table says; balance is the second concern.
# The table itself comes from JUnit (--junit); with none, each file weighs its @test count.
# shard-seconds: 295 (main run 47749452614's JUnit measured 258 s over 21 tests, scaled to 24; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../shard.sh"
  # tests.yml exports SHARD_HOSTED_SPEED and SHARD_POOL_SECONDS to every step, this run's too: each case sets its own.
  unset SHARD_HOSTED_SPEED SHARD_POOL_SECONDS SHARD_POOL_SHARDS SHARD_POOL_MAX SHARD_FORK
  export SHARD_DIR="$BATS_TEST_TMPDIR/t"
  export SHARD_WEIGHTS="$SHARD_DIR/w.tsv"
  mkdir -p "$SHARD_DIR/unit" "$SHARD_DIR/integ"
  : > "$SHARD_DIR/editors.txt"
}

# fixture <file> <test name>...: a bats file with those @test names
fixture() {
  local f=$1
  shift
  : > "$SHARD_DIR/$f"
  for t in "$@"; do printf '@test "%s" {\n  true\n}\n' "$t" >> "$SHARD_DIR/$f"; done
}

# fast_shards <tests.yml>: each fast tier's most shards, "<tier> <max>", one tier a line, from
# the weights job's FAST_SHARDS
fast_shards() {
  sed -nE 's/^ *FAST_SHARDS: *(.*)$/\1/p' "$1" | tr ' ' '\n' | grep . | tr '=' ' '
}

@test "every real file of each tier is in exactly one shard, for 1 to the CI's most shards" {
  unset SHARD_DIR SHARD_WEIGHTS
  local tests="$BATS_TEST_DIRNAME/.." top want
  for tier in unit integ editors; do
    top=$(fast_shards "$tests/../.github/workflows/tests.yml" | awk -v t="$tier" '$1 == t { print $2 }')
    [[ $top =~ ^[0-9]+$ ]] || fail "no $tier shard count read from tests.yml's FAST_SHARDS"
    for ((n = 1; n <= top; n++)); do
      local all=()
      for ((i = 1; i <= n; i++)); do
        run --separate-stderr "$SUBJECT" "$tier" "$i/$n"
        assert_success
        mapfile -t -O "${#all[@]}" all <<< "$output"
      done
      # unit and integ are their directory's files (a tool folder's too) but editors.txt's; editors is exactly those.
      if [ "$tier" = editors ]; then
        want=$(grep -vE '^#|^$' "$tests/editors.txt" | sort)
      else
        want=$(cd "$tests" && shopt -s nullglob && printf '%s\n' "$tier"/*.bats "$tier"/*/*.bats | sort | grep -vxFf <(grep -vE '^#|^$' editors.txt))
      fi
      [ "$(printf '%s\n' "${all[@]}" | sort)" = "$want" ]
    done
  done
}

# whole <matrix json>: each of unit and integ lists exactly 1/n to n/n of its one n, so no shard
# of a split is missing; prints "<tier> <n>" a line
whole() {
  jq -re 'group_by(.tier) | map({tier: .[0].tier, n: length, s: map(.shard)}) |
    select(length == 2 and all(.[]; . as $t | $t.s == [range(1; $t.n + 1) | "\(.)/\($t.n)"]))[] | "\(.tier) \(.n)"' <<<"$1"
}

@test "--matrix gives each tier a shard per SHARD_SECONDS of its pick, 1 at least, its max at most, every shard of the split once" {
  export SHARD_SECONDS=100
  for f in a b c d; do fixture "unit/$f.bats" "t$f"; done
  fixture integ/x.bats tx
  printf '250\tunit/a.bats\n120\tunit/b.bats\n30\tunit/c.bats\n10\tinteg/x.bats\n' > "$SHARD_WEIGHTS"
  local list="$BATS_TEST_TMPDIR/list" json
  # unit 250+120+30 = 400 s is 4 shards, past unit's max of 3; integ 10 s is 1.
  printf 'unit/a.bats\nunit/b.bats\nunit/c.bats\ninteg/x.bats\n' > "$list"
  run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_success
  assert_equal "$(whole "$output")" "$(printf 'integ 1\nunit 3')"
  [[ $stderr == *"unit: 3 of at most 3 shards for 400s predicted, one per 100s"* ]] || fail "stderr: $stderr"
  # 120+30 = 150 s rounds up to 2. d is not in the table and weighs the unit p90, 250 s:
  # 250 s at 100 s per shard is 3 shards.
  printf 'unit/b.bats\nunit/c.bats\n' > "$list"
  run --separate-stderr "$SUBJECT" --matrix "$list" unit=12 integ=4
  assert_success
  assert_equal "$(whole "$output")" "$(printf 'integ 1\nunit 2')"
  printf 'unit/d.bats\n' > "$list"
  run --separate-stderr "$SUBJECT" --matrix "$list" unit=12 integ=4
  assert_equal "$(whole "$output")" "$(printf 'integ 1\nunit 3')"
  # No table: a test count predicts no time, so every tier with a pick gets its max.
  printf 'unit/c.bats\n' > "$list"
  SHARD_WEIGHTS= run --separate-stderr "$SUBJECT" --matrix "$list" unit=5 integ=4
  assert_success
  assert_equal "$(whole "$output")" "$(printf 'integ 1\nunit 5')"
  # A header-only table (--junit over JUnit with no suites) lists no unit file: also the max,
  # not the 1 s p90's one shard. A table listing only integ sizes integ but not unit.
  printf '# header\n' > "$SHARD_WEIGHTS"
  run --separate-stderr "$SUBJECT" --matrix "$list" unit=5 integ=4
  assert_success
  assert_equal "$(whole "$output")" "$(printf 'integ 1\nunit 5')"
  printf '# header\n10\tinteg/x.bats\n' > "$SHARD_WEIGHTS"
  printf 'unit/c.bats\ninteg/x.bats\n' > "$list"
  run --separate-stderr "$SUBJECT" --matrix "$list" unit=5 integ=4
  assert_equal "$(whole "$output")" "$(printf 'integ 1\nunit 5')"
  # Negative controls on whole: a dropped last shard, a count one short, a tier missing.
  json='[{"tier":"unit","shard":"1/2"},{"tier":"unit","shard":"2/2"},{"tier":"integ","shard":"1/1"}]'
  whole "$json" >/dev/null || fail "the good matrix failed"
  ! whole '[{"tier":"unit","shard":"1/2"},{"tier":"integ","shard":"1/1"}]' || fail "a dropped shard passed"
  ! whole '[{"tier":"unit","shard":"1/1"},{"tier":"unit","shard":"2/2"},{"tier":"integ","shard":"1/1"}]' || fail "a short count passed"
  ! whole '[{"tier":"unit","shard":"1/1"}]' || fail "a missing tier passed"
}

# A tool folder (ar-6698): tests/unit/<tool>/x.bats is a file of the tier, weighed by the table's
# <tier>/x.bats row, since bats names a suite by its basename.
@test "a test file in a tool folder is sharded and weighed by its basename" {
  fixture unit/a.bats ta
  mkdir -p "$SHARD_DIR/unit/tool"
  fixture unit/tool/x.bats tx
  printf '10\tunit/a.bats\n250\tunit/x.bats\n' > "$SHARD_WEIGHTS"
  run --separate-stderr "$SUBJECT" unit 1/2
  assert_success
  assert_output unit/tool/x.bats
  run --separate-stderr "$SUBJECT" unit 2/2
  assert_output unit/a.bats
  # Negative control: with no row for x.bats it is not in the table, whatever another file's row says.
  printf '10\tunit/a.bats\n250\tunit/other.bats\n' > "$SHARD_WEIGHTS"
  run --separate-stderr "$SUBJECT" unit 1/1
  assert_success
  [[ $stderr == *"unit/tool/x.bats is not in the table"* ]] || fail "stderr: $stderr"
}

# runners <matrix json>: the runner of each shard in order, space separated
runners() { jq -r 'map(.runner) | join(" ")' <<<"$1"; }

# pools <matrix json>: each shard's pool_shards, space separated
pools() { jq -r 'map(.pool_shards) | join(" ")' <<<"$1"; }

@test "--matrix names each shard's runner: all pool with no SHARD_HOSTED_FREE, at most that many hosted when set, all hosted for a fork" {
  export SHARD_SECONDS=100
  for f in a b c d; do fixture "unit/$f.bats" "t$f"; done
  fixture integ/x.bats tx
  printf '250\tunit/a.bats\n120\tunit/b.bats\n30\tunit/c.bats\n10\tinteg/x.bats\n' > "$SHARD_WEIGHTS"
  local list="$BATS_TEST_TMPDIR/list"
  printf 'unit/a.bats\nunit/b.bats\nunit/c.bats\ninteg/x.bats\n' > "$list"
  # unit 400 s is 3 shards (max 3), integ 1: four shards in all.
  run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_success
  assert_equal "$(runners "$output")" "pool pool pool pool"
  assert_equal "$(pools "$output")" "3 3 3 1"
  SHARD_HOSTED_FREE= run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "pool pool pool pool"
  # 2 free: two hosted, the two past them on the pool, both to unit, the tier with more hosted
  # shards left, taking its last shards; the first shards of the run on the pool (unit 1/3 holds
  # the 250 s file) is the regression.
  SHARD_HOSTED_FREE=2 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted pool pool hosted"
  assert_equal "$(pools "$output")" "2 2 2 0"
  assert_equal "$(whole "$output")" "$(printf 'integ 1\nunit 3')"
  [[ $stderr == *"hosted has 2 slots free; this pick has 4 shards, 2 hosted and 2 on the pool"* ]] || fail "stderr: $stderr"
  # 3 free: one shard on the pool.
  SHARD_HOSTED_FREE=3 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted pool hosted"
  assert_equal "$(pools "$output")" "1 1 1 0"
  # 1 free: three on the pool; the third seat ties unit (1 hosted left) with integ (1): the
  # earlier tier takes it.
  SHARD_HOSTED_FREE=1 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "pool pool pool hosted"
  # Free past the matrix is all hosted; 0 free (hosted at its cap) is all pool.
  SHARD_HOSTED_FREE=9 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted hosted hosted"
  assert_equal "$(pools "$output")" "0 0 0 0"
  SHARD_HOSTED_FREE=0 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "pool pool pool pool"
  assert_equal "$(pools "$output")" "3 3 3 1"
  [[ $stderr == *"hosted has 0 slots free; this pick has 4 shards, 0 hosted and 4 on the pool"* ]] || fail "stderr: $stderr"
  # A fork (tests.yml sets SHARD_FORK for it): every shard hosted, whatever the count says, and with none.
  SHARD_FORK=1 SHARD_HOSTED_FREE=0 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted hosted hosted"
  SHARD_FORK=1 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted hosted hosted"
  assert_equal "$(pools "$output")" "0 0 0 0"
  # Not a number: refused, never read as 0 (all pool) or unset (all pool).
  for bad in two -1 1.5; do
    SHARD_HOSTED_FREE=$bad run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
    assert_failure 2
  done
  # Every shard names a runner, "pool" or "hosted", and its tier's pool count is its pool shards;
  # negative control: one with no field fails the check.
  for n in "" 0 1 2 3 9; do
    SHARD_HOSTED_FREE=$n run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
    jq -e 'all(.[]; .runner | IN("pool", "hosted"))' <<<"$output" >/dev/null || fail "a shard has no runner"
    jq -e 'group_by(.tier) | all(.[]; (map(select(.runner == "pool")) | length) as $p | all(.[]; .pool_shards == $p))' <<<"$output" >/dev/null ||
      fail "free=$n: a tier's pool_shards is not its pool count"
  done
  ! jq -e 'all(.[]; .runner | IN("pool", "hosted"))' <<<'[{"tier":"unit","shard":"1/1"}]' >/dev/null || fail "a shard with no runner passed"
}

@test "--matrix with SHARD_HOSTED_FREE: a small pick runs hosted only when hosted has a slot, never queues behind its cap" {
  export SHARD_SECONDS=100
  for f in a b c d; do fixture "unit/$f.bats" "t$f"; done
  fixture integ/x.bats tx
  printf '250\tunit/a.bats\n120\tunit/b.bats\n30\tunit/c.bats\n10\tinteg/x.bats\n' > "$SHARD_WEIGHTS"
  local list="$BATS_TEST_TMPDIR/list"
  printf 'unit/a.bats\nunit/b.bats\nunit/c.bats\ninteg/x.bats\n' > "$list"
  # The 2026-12-07 regression: a one-shard pick went hosted whatever hosted's queue held, and waited
  # 16 minutes for a slot with the pool idle. Now hosted at its cap sends it to the pool (one unit
  # shard and integ's empty one).
  printf 'unit/c.bats\n' > "$BATS_TEST_TMPDIR/small"
  SHARD_HOSTED_FREE=0 run --separate-stderr "$SUBJECT" --matrix "$BATS_TEST_TMPDIR/small" unit=3 integ=2
  assert_success
  assert_equal "$(runners "$output")" "pool pool"
  SHARD_HOSTED_FREE=5 run --separate-stderr "$SUBJECT" --matrix "$BATS_TEST_TMPDIR/small" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted"
  # A full pick, unit 3 and integ 2 shards at one per second, 3 free: both pool seats to unit (the
  # tie at 2 hosted left goes to the earlier tier).
  SHARD_SECONDS=1 SHARD_HOSTED_FREE=3 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted pool pool hosted hosted"
  [[ $stderr == *"hosted has 3 slots free; this pick has 5 shards, 3 hosted and 2 on the pool"* ]] || fail "stderr: $stderr"
}

@test "--matrix with a live hosted count and no SHARD_POOL_MAX grows pool shards no further than a full pick (the pod quota, ar-6373)" {
  export SHARD_SECONDS=100 SHARD_HOSTED_SPEED=2
  local list="$BATS_TEST_TMPDIR/list" i
  : >"$SHARD_WEIGHTS"
  : >"$list"
  for i in $(seq 1 12); do
    fixture "unit/f$i.bats" "t$i"
    printf '20\tunit/f%s.bats\n' "$i" >>"$SHARD_WEIGHTS"
    printf 'unit/f%s.bats\n' "$i" >>"$list"
  done
  fixture integ/x.bats tx
  printf '10\tinteg/x.bats\n' >>"$SHARD_WEIGHTS"
  echo integ/x.bats >>"$list"
  # Hosted full: unit's 3 shards (240 s) and integ's 1 all go to the pool. At 30 s unit wants
  # 240/30 = 8 units of speed (a pool shard is 1, a hosted one 2), but a full pick is 5 shards, so
  # unit grows to 4 pool shards: 4 units from the pool, and the other 4 from 2 hosted shards, so
  # the pool holds no shard past the budget. The run has 7 shards, 5 of them on the pool.
  SHARD_HOSTED_FREE=0 SHARD_POOL_SECONDS=30 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_success
  assert_equal "$(whole "$output" | tr '\n' ' ')" "integ 1 unit 6 "
  assert_equal "$(runners "$output")" "hosted hosted pool pool pool pool pool"
  [[ $stderr == *"unit: 4 pool shards, where 8 would keep each at most 30s of 240s predicted, 2 hosted at 2x;"*"hosted shards added for the rest: 2"* ]] || fail "stderr: $stderr"
  # Negative control: with hosted free for all of it, nothing goes to the pool and nothing grows.
  SHARD_HOSTED_FREE=9 SHARD_POOL_SECONDS=30 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted hosted hosted"
}

@test "--matrix with SHARD_POOL_SECONDS adds pool shards past a tier's max until each carries the budget, within SHARD_POOL_MAX and three times the max" {
  export SHARD_SECONDS=100 SHARD_POOL_MAX=2 SHARD_HOSTED_SPEED=2
  for f in a b c; do fixture "unit/$f.bats" "t$f"; done
  fixture integ/x.bats tx
  printf '250\tunit/a.bats\n120\tunit/b.bats\n30\tunit/c.bats\n10\tinteg/x.bats\n' > "$SHARD_WEIGHTS"
  local list="$BATS_TEST_TMPDIR/list" json i all
  printf 'unit/a.bats\nunit/b.bats\nunit/c.bats\ninteg/x.bats\n' > "$list"
  # Unit is 3 shards for 400 s (its max), integ 1; hosted fits 3 of a full pick's 5, so unit's
  # last shard is the pool's: 2 hosted at speed 2 and 1 pool carry 80 s a unit.
  run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted pool hosted"
  # At 100 s that fits, so nothing changes.
  SHARD_POOL_SECONDS=100 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_success
  assert_equal "$(runners "$output")" "hosted hosted pool hosted"
  # At 50 s unit wants 400/50 - 2*2 = 4 pool shards, but N=2 leaves it one more seat: 2 pool in
  # all, and the run's pool shards stay at N (ar-6373). 400/50 = 8 units of speed: 2 from the
  # pool, so the other 6 take 3 hosted shards at speed 2, where unit had 2: one is added.
  SHARD_POOL_SECONDS=50 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_success
  json=$output
  assert_equal "$(runners "$json")" "hosted hosted hosted pool pool hosted"
  assert_equal "$(pools "$json")" "2 2 2 2 2 0"
  assert_equal "$(whole "$json" | tr '\n' ' ')" "integ 1 unit 5 "
  [[ $stderr == *"unit: 2 pool shards, where 4 would keep each at most 50s of 400s predicted, 3 hosted at 2x; a full pick's pool seats or three times the max hold it there; hosted shards added for the rest: 1"* ]] || fail "stderr: $stderr"
  [[ $stderr == *"this pick has 6, 2 of them on the pool"* ]] || fail "stderr: $stderr"
  # Every file is in exactly one of those 5 shards.
  all=$(for i in 1 2 3 4 5; do SHARD_POOL_SHARDS=2 "$SUBJECT" unit "$i/5" "$list" 2>/dev/null; done | sort)
  assert_equal "$all" "$(printf 'unit/%s.bats\n' a b c)"
  # With N=6 hosted fits none of the pick's 4 shards, but a (250 s) and b (120 s) each weigh more
  # than 100 s, so unit keeps two hosted shards for them and its third on the pool, and
  # 400/100 - 2*2 wants no more.
  SHARD_POOL_MAX=6 SHARD_POOL_SECONDS=100 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted pool pool"
  [[ $stderr == *"unit: keeps 2 of its 3 shards hosted, one per picked file heavier than the pool budget of 100s"* ]] || fail "stderr: $stderr"
  # At 50 s unit wants 400/50 - 2*2 = 4 pool shards, and gets them: with integ's one that is a
  # full pick's 5, the most any run holds.
  SHARD_POOL_MAX=6 SHARD_POOL_SECONDS=50 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted pool pool pool pool pool"
  [[ $stderr == *"unit: 4 pool shards to keep each at most 50s of 400s predicted, 2 hosted at 2x"* ]] || fail "stderr: $stderr"
  # Every unit file heavier than the budget: unit runs all hosted and grows no pool shard, and the
  # pool seat it cannot take goes to integ (x, 10 s, is not over it).
  SHARD_SECONDS=10 SHARD_POOL_SECONDS=10 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=1
  assert_equal "$(runners "$output")" "hosted hosted hosted pool"
  [[ $stderr == *"unit: keeps 3 of its 3 shards hosted"* ]] || fail "stderr: $stderr"
  # More such files than shards: they share the hosted shards, and the log says so.
  SHARD_SECONDS=10 SHARD_POOL_SECONDS=10 run --separate-stderr "$SUBJECT" --matrix "$list" unit=2 integ=1
  assert_equal "$(runners "$output")" "hosted hosted pool"
  [[ $stderr == *"unit: keeps 2 of its 2 shards hosted, one per picked file heavier than the pool budget of 10s; its 3 such files share them"* ]] || fail "stderr: $stderr"
  # With no N (every shard pool, the hosted keep off) at 10 s it would take 40; three times the
  # max (9) is the ceiling.
  SHARD_POOL_MAX= SHARD_POOL_SECONDS=10 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(whole "$output" | tr '\n' ' ')" "integ 1 unit 9 "
  assert_equal "$(jq -r 'map(select(.tier == "unit")) | .[0].pool_shards' <<<"$output")" 9
  # A fork runs all hosted, and a tier with no pool shard keeps its count.
  SHARD_FORK=1 SHARD_POOL_SECONDS=10 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted hosted hosted"
  SHARD_POOL_MAX=0 SHARD_POOL_SECONDS=10 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted hosted hosted"
  for bad in 0 ten -5; do
    SHARD_POOL_SECONDS=$bad run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
    assert_failure 2
  done
}

@test "--matrix: the hosted shards added for the load a capped pool cannot carry stop at three times the tier's max" {
  export SHARD_SECONDS=100 SHARD_POOL_MAX=2 SHARD_HOSTED_SPEED=2
  local list="$BATS_TEST_TMPDIR/list" i
  : >"$SHARD_WEIGHTS"
  : >"$list"
  for i in $(seq 1 12); do
    fixture "unit/f$i.bats" "t$i"
    printf '20\tunit/f%s.bats\n' "$i" >>"$SHARD_WEIGHTS"
    printf 'unit/f%s.bats\n' "$i" >>"$list"
  done
  fixture integ/x.bats tx
  printf '10\tinteg/x.bats\n' >>"$SHARD_WEIGHTS"
  echo integ/x.bats >>"$list"
  # unit=1, integ=1, N=2: both tiers take one pool seat. At 25 s unit wants 240/25 = 9.6 units of
  # speed, the pool gives 1, and 5 hosted shards would carry the rest, but unit stops at 3 shards.
  SHARD_POOL_SECONDS=25 run --separate-stderr "$SUBJECT" --matrix "$list" unit=1 integ=1
  assert_success
  assert_equal "$(whole "$output" | tr '\n' ' ')" "integ 1 unit 3 "
  assert_equal "$(runners "$output")" "hosted hosted pool pool"
  # With the runner split off nothing is added: every shard is where &job-pod says.
  SHARD_POOL_MAX= SHARD_POOL_SECONDS=25 run --separate-stderr "$SUBJECT" --matrix "$list" unit=1 integ=1
  assert_equal "$(runners "$output")" "pool pool pool pool"
}

@test "--matrix with a live hosted count: a pool seat a tier's heavy files hold back goes to the next tier, so it does not stay hosted with hosted full" {
  # Runs 48212213827 and 48212092763 (2026-12-09) each read 15 hosted slots free and sent 33 shards
  # hosted: unit's 26 heavy files took back the pool seats unit was given, and integ and editors,
  # which had none, stayed hosted.
  export SHARD_SECONDS=100 SHARD_HOSTED_SPEED=2 SHARD_POOL_SECONDS=100
  for f in a b c; do fixture "unit/$f.bats" "t$f"; done
  fixture integ/x.bats tx
  printf '250\tunit/a.bats\n120\tunit/b.bats\n30\tunit/c.bats\n10\tinteg/x.bats\n' > "$SHARD_WEIGHTS"
  local list="$BATS_TEST_TMPDIR/list"
  printf 'unit/a.bats\nunit/b.bats\nunit/c.bats\ninteg/x.bats\n' > "$list"
  # 1 slot free, 4 shards, so 3 pool seats: unit can give one (a and b keep two hosted), integ
  # takes the next, and the third has no shard to take; 2 hosted, 1 past the free slots.
  SHARD_HOSTED_FREE=1 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_success
  assert_equal "$(runners "$output")" "hosted hosted pool pool"
  assert_equal "$(pools "$output")" "1 1 1 1"
  [[ $stderr == *"unit: keeps 2 of its 3 shards hosted, one per picked file heavier than the pool budget of 100s"* ]] || fail "stderr: $stderr"
  [[ $stderr == *"hosted has 1 slots free; this pick has 4 shards, 2 hosted (1 past the free slots) and 2 on the pool"* ]] || fail "stderr: $stderr"
  # Negative control: with 2 free the pool seats are 2, unit gives one and integ the other, and
  # nothing is past the free slots.
  SHARD_HOSTED_FREE=2 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted pool pool"
  [[ $stderr == *"this pick has 4 shards, 2 hosted and 2 on the pool"* ]] || fail "stderr: $stderr"
  # Room for all: no seat is wanted, so no tier says it keeps a shard.
  SHARD_HOSTED_FREE=9 run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2
  assert_equal "$(runners "$output")" "hosted hosted hosted hosted"
  [[ $stderr != *"keeps"* ]] || fail "stderr: $stderr"
}

@test "a pool shard over SHARD_POOL_SECONDS names its heaviest file; a hosted one or one under it says nothing more" {
  for f in a b c d e; do fixture "unit/$f.bats" "t$f"; done
  printf '300\tunit/a.bats\n100\tunit/b.bats\n100\tunit/c.bats\n100\tunit/d.bats\n100\tunit/e.bats\n' > "$SHARD_WEIGHTS"
  export SHARD_POOL_SHARDS=1 SHARD_HOSTED_SPEED=2
  SHARD_POOL_SECONDS=150 run --separate-stderr "$SUBJECT" unit 2/2
  assert_success
  assert_equal "$stderr" "shard.sh: unit 2/2: 2 files, predicted 200s of 700s, a pool shard
shard.sh: unit 2/2: over the pool budget of 150s; its heaviest file, unit/b.bats, weighs 100s"
  SHARD_POOL_SECONDS=200 run --separate-stderr "$SUBJECT" unit 2/2
  assert_equal "$stderr" "shard.sh: unit 2/2: 2 files, predicted 200s of 700s, a pool shard"
  SHARD_POOL_SECONDS=150 run --separate-stderr "$SUBJECT" unit 1/2
  assert_equal "$stderr" "shard.sh: unit 1/2: 3 files, predicted 500s of 700s, a hosted shard"
}

@test "a file heavier than SHARD_POOL_SECONDS runs on a hosted shard, and --matrix with N keeps one hosted for each" {
  # The table's seconds are hosted timings; on a one-core pool pod tests/unit/pick.bats (383 s
  # predicted) ran about 600 s and hit the guard alone (fix-ci-pool-fast-shards-are-cut-at-the-1).
  for f in a b c d; do fixture "unit/$f.bats" "t$f"; done
  printf '300\tunit/a.bats\n300\tunit/b.bats\n100\tunit/c.bats\n100\tunit/d.bats\n' > "$SHARD_WEIGHTS"
  export SHARD_POOL_SHARDS=2 SHARD_HOSTED_SPEED=1
  # With no budget, b goes to the pool shard 2/3, where it would end sooner than behind a.
  run --separate-stderr "$SUBJECT" unit 2/3
  assert_output unit/b.bats
  # With one, a and b are over it, so both go to the hosted shard, and the pool shards take the rest.
  SHARD_POOL_SECONDS=250 run --separate-stderr "$SUBJECT" unit 1/3
  assert_success
  assert_equal "$(tr '\n' ' ' <<<"$output")" "unit/a.bats unit/b.bats "
  local i all
  all=$(for i in 1 2 3; do SHARD_POOL_SECONDS=250 "$SUBJECT" unit "$i/3" 2>/dev/null; done | sort)
  assert_equal "$all" "$(printf 'unit/%s.bats\n' a b c d)"
  # With no hosted shard the file has nowhere else to go: the pool shard takes it and says so.
  SHARD_POOL_SHARDS=3 SHARD_POOL_SECONDS=250 run --separate-stderr "$SUBJECT" unit 1/3
  assert_output unit/a.bats
  [[ $stderr == *"over the pool budget of 250s; its heaviest file, unit/a.bats, weighs 300s"* ]] || fail "stderr: $stderr"
  SHARD_POOL_SECONDS=25x run --separate-stderr "$SUBJECT" unit 1/3
  assert_failure 2
  # --matrix: a pick of one 383 s file and four light ones, with N past every shard (hosted fits
  # none), went all pool; with the budget one shard stays hosted, and the split puts the file there.
  unset SHARD_POOL_SHARDS
  export SHARD_SECONDS=180 SHARD_HOSTED_SPEED=3
  for f in l1 l2 l3 l4; do fixture "unit/$f.bats" "t$f"; done
  printf '383\tunit/a.bats\n60\tunit/l1.bats\n60\tunit/l2.bats\n60\tunit/l3.bats\n60\tunit/l4.bats\n' > "$SHARD_WEIGHTS"
  local list="$BATS_TEST_TMPDIR/list"
  printf 'unit/%s.bats\n' a l1 l2 l3 l4 > "$list"
  SHARD_POOL_MAX=9 run --separate-stderr "$SUBJECT" --matrix "$list" unit=4
  assert_equal "$(runners "$output")" "pool pool pool pool"
  SHARD_POOL_MAX=9 SHARD_POOL_SECONDS=250 run --separate-stderr "$SUBJECT" --matrix "$list" unit=4
  assert_success
  assert_equal "$(runners "$output")" "hosted pool pool pool"
  assert_equal "$(pools "$output")" "3 3 3 3"
  [[ $stderr == *"unit: keeps 1 of its 4 shards hosted, one per picked file heavier than the pool budget of 250s"* ]] || fail "stderr: $stderr"
  SHARD_POOL_SHARDS=3 SHARD_POOL_SECONDS=250 run --separate-stderr "$SUBJECT" unit 1/4 "$list"
  assert_output unit/a.bats
  # No N: every shard runs where the workflow says, so nothing stays hosted.
  SHARD_POOL_SECONDS=250 run --separate-stderr "$SUBJECT" --matrix "$list" unit=4
  assert_equal "$(runners "$output")" "pool pool pool pool"
}

@test "--matrix puts exactly min(SHARD_POOL_MAX, shards) on the pool for a full pick at tests.yml's FAST_SHARDS, with its SHARD_* numbers in the env" {
  # N (the repo variable CI_POOL_SHARDS) is the ceiling on a run's pool pods: 80 pool shards a run
  # on the 88-pod arc-repo-room quota fired CiSmallJobQueuedTooLong pool=personal (ar-6373). The
  # workflow's numbers ride in the env, so a split knob added there is held to N with no edit here.
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml" list="$BATS_TEST_TMPDIR/list" tier top i n total=0 args=()
  local -a tuning
  mapfile -t tuning < <(sed -nE 's/^ +(SHARD_[A-Z_]+): ([0-9.]+)( .*)?$/\1=\2/p' "$wf")
  printf '%s\n' "${tuning[@]}" | grep -q '^SHARD_SECONDS=' || fail "no SHARD_SECONDS number read from $wf"
  : > "$SHARD_WEIGHTS" && : > "$list"
  # Each tier gets its most shards' worth of files at the pool budget each, past SHARD_SECONDS, so
  # the pick is a full one, and no heavier, so no file keeps a shard hosted; editors files live in
  # unit/ and editors.txt names them.
  local weight
  weight=$(printf '%s\n' "${tuning[@]}" | sed -n 's/^SHARD_POOL_SECONDS=//p')
  [ -n "$weight" ] || fail "no SHARD_POOL_SECONDS number read from $wf"
  (($(printf '%s\n' "${tuning[@]}" | sed -n 's/^SHARD_SECONDS=//p') < weight)) || fail "SHARD_SECONDS is not under SHARD_POOL_SECONDS, so these files make no full pick"
  while read -r tier top; do
    [[ $top =~ ^[1-9][0-9]*$ ]] || fail "no $tier shard count read from tests.yml's FAST_SHARDS"
    for ((i = 1; i <= top; i++)); do
      local f="${tier/editors/unit}/$tier-$i.bats"
      fixture "$f" "t$i"
      printf '%s\t%s\n' "$weight" "$f" >> "$SHARD_WEIGHTS"
      echo "$f" >> "$list"
      [ "$tier" != editors ] || echo "$f" >> "$SHARD_DIR/editors.txt"
    done
    args+=("$tier=$top") total=$((total + top))
  done < <(fast_shards "$wf")
  # With the live hosted count too: 0 free (hosted at its cap, PR #4893's run 47910697827, where
  # all 39 shards went pool at a hosted shard's load and 17 hit the guard) still holds N there.
  local free
  for free in "" 0; do
    for n in 0 1 24 $((total + 5)); do
      run --separate-stderr env "${tuning[@]}" SHARD_POOL_MAX=$n SHARD_HOSTED_FREE=$free "$SUBJECT" --matrix "$list" "${args[@]}"
      assert_success
      assert_equal "$(jq length <<<"$output")" "$total"
      assert_equal "free=$free N=$n: $(jq '[.[] | select(.runner == "pool")] | length' <<<"$output") on the pool" "free=$free N=$n: $((n < total ? n : total)) on the pool"
    done
  done
}

@test "the split loads a pool shard at 1/SHARD_HOSTED_SPEED of a hosted one, every file still in exactly one shard" {
  for f in a b c d e; do fixture "unit/$f.bats" "t$f"; done
  printf '300\tunit/a.bats\n100\tunit/b.bats\n100\tunit/c.bats\n100\tunit/d.bats\n100\tunit/e.bats\n' > "$SHARD_WEIGHTS"
  # Shard 2 of 2 is the pool's, hosted 1 runs twice as fast. Each file goes where it would end
  # soonest: a on hosted (300/2 against 300), b on the pool (100 against 400/2), c on hosted (a
  # tie at 200, to the lower shard), d on the pool (200 against 500/2), e on hosted (250 against 300).
  SHARD_POOL_SHARDS=1 SHARD_HOSTED_SPEED=2 run --separate-stderr "$SUBJECT" unit 2/2
  assert_success
  assert_equal "$(tr '\n' ' ' <<<"$output")" "unit/b.bats unit/d.bats "
  assert_equal "$stderr" "shard.sh: unit 2/2: 2 files, predicted 200s of 700s, a pool shard"
  SHARD_POOL_SHARDS=1 SHARD_HOSTED_SPEED=2 run --separate-stderr "$SUBJECT" unit 1/2
  assert_equal "$(sort <<<"$output" | tr '\n' ' ')" "unit/a.bats unit/c.bats unit/e.bats "
  assert_equal "$stderr" "shard.sh: unit 1/2: 3 files, predicted 500s of 700s, a hosted shard"
  # One speed for every shard is the plain split: no pool count, all pool, none pool, or no speed.
  run --separate-stderr "$SUBJECT" unit 2/2
  local plain=$output
  assert_equal "$(sort <<<"$plain" | tr '\n' ' ')" "unit/b.bats unit/c.bats unit/d.bats "
  for env in "SHARD_POOL_SHARDS=2 SHARD_HOSTED_SPEED=2" "SHARD_POOL_SHARDS=0 SHARD_HOSTED_SPEED=2" "SHARD_POOL_SHARDS=1" "SHARD_POOL_SHARDS=5 SHARD_HOSTED_SPEED=3"; do
    run --separate-stderr env $env "$SUBJECT" unit 2/2
    assert_equal "$output" "$plain"
  done
  # Every file in exactly one shard, at each pool count and speed.
  local k h i all
  for h in 1 2 3.5; do
    for k in 0 1 2 3; do
      all=$(for i in 1 2 3; do SHARD_POOL_SHARDS=$k SHARD_HOSTED_SPEED=$h "$SUBJECT" unit "$i/3" 2>/dev/null; done | sort)
      assert_equal "$all" "$(printf 'unit/%s.bats\n' a b c d e)"
    done
  done
  # A bad pool count or speed fails the split instead of running some other one.
  for env in SHARD_POOL_SHARDS=two SHARD_POOL_SHARDS=-1 "SHARD_POOL_SHARDS=1 SHARD_HOSTED_SPEED=0" "SHARD_POOL_SHARDS=1 SHARD_HOSTED_SPEED=fast"; do
    run --separate-stderr env $env "$SUBJECT" unit 1/2
    assert_failure 2
  done
}

@test "--matrix fails without SHARD_SECONDS, on a bad <tier>=<max> and on an unknown tier" {
  printf 'unit/a.bats\n' > "$BATS_TEST_TMPDIR/list"
  fixture unit/a.bats ta
  printf '5\tunit/a.bats\n' > "$SHARD_WEIGHTS"
  run --separate-stderr "$SUBJECT" --matrix "$BATS_TEST_TMPDIR/list" unit=3
  assert_failure 2
  export SHARD_SECONDS=100
  for bad in unit=0 unit nope=3; do
    run --separate-stderr "$SUBJECT" --matrix "$BATS_TEST_TMPDIR/list" "$bad"
    assert_failure 2
  done
  run --separate-stderr "$SUBJECT" --matrix "$BATS_TEST_TMPDIR/list" unit=3
  assert_success
}

@test "CI sizes the fast matrix with --matrix from the weights job, for each tier" {
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  assert_equal "$(fast_shards "$wf" | awk '{ print $1 }' | sort | tr '\n' ' ')" "editors integ unit "
  grep -q 'include: ${{ fromJSON(needs.weights.outputs.matrix) }}' "$wf" || fail "fast does not read the weights job's matrix"
  grep -q 'tests/shard.sh --matrix "$RUNNER_TEMP/picked" $FAST_SHARDS' "$wf" || fail "weights does not size the matrix"
  grep -qxF '          SHARD_POOL_SHARDS: ${{ matrix.pool_shards }}' "$wf" || fail "the split does not read the matrix's pool count"
  grep -qE '^  SHARD_HOSTED_SPEED: [0-9.]+$' "$wf" || fail "the split and the matrix have no hosted speed"
  grep -qE '^  SHARD_POOL_SECONDS: [1-9][0-9]*$' "$wf" || fail "the matrix has no pool budget"
  ! grep -qE '^ *- *\{ *tier: *[a-z]+, *shard:' "$wf" || fail "a hand-listed shard is back in the matrix"
}

@test "the heaviest file gets a shard of its own and the rest balance behind it" {
  for f in a b c d; do fixture "unit/$f.bats" "t$f"; done
  printf '# header\n10\tunit/a.bats\n4\tunit/b.bats\n3\tunit/c.bats\n3\tunit/d.bats\n9\tinteg/x.bats\n' > "$SHARD_WEIGHTS"
  run --separate-stderr "$SUBJECT" unit 1/2
  assert_success
  assert_output 'unit/a.bats'
  run --separate-stderr "$SUBJECT" unit 2/2
  assert_output "$(printf '%s\n' unit/b.bats unit/c.bats unit/d.bats)"
}

@test "a shard lists its heaviest file first, so bats --jobs starts it first" {
  for f in a b c d; do fixture "unit/$f.bats" "t$f"; done
  printf '1\tunit/a.bats\n5\tunit/b.bats\n9\tunit/c.bats\n5\tunit/d.bats\n' > "$SHARD_WEIGHTS"
  run --separate-stderr "$SUBJECT" unit 1/1
  assert_success
  assert_output "$(printf '%s\n' unit/c.bats unit/b.bats unit/d.bats unit/a.bats)"
  # the CI path: a picked list on stdin in any order, split two ways (c+a | b+d)
  run --separate-stderr "$SUBJECT" unit 1/2 - <<<"$(printf '%s\n' unit/a.bats unit/d.bats unit/c.bats unit/b.bats)"
  assert_success
  assert_output "$(printf '%s\n' unit/c.bats unit/a.bats)"
}

@test "a file the table does not list weighs the tier's p90, said on stderr; no table weighs @test counts" {
  for f in a b c d; do fixture "unit/$f.bats" "t$f"; done
  printf '8\tunit/a.bats\n2\tunit/b.bats\n1\tunit/c.bats\n100\tinteg/x.bats\n' > "$SHARD_WEIGHTS"
  # d weighs 8, the p90 of 8, 2 and 1 (the integ row is another tier's): a+b | c+d
  run --separate-stderr "$SUBJECT" unit 2/2
  assert_success
  assert_output "$(printf '%s\n' unit/d.bats unit/c.bats)"
  [[ $stderr == *'unit/d.bats is not in the table; it weighs the p90, 8s'* ]]
  [[ $stderr == *'unit 2/2: 2 files, predicted 9s of 19s'* ]]
  # nearest-rank p90 of ten rows is the ninth, not the max: d weighs 9 of 1..10
  : > "$SHARD_WEIGHTS"
  for i in $(seq 1 10); do printf '%s\tunit/w%s.bats\n' "$i" "$i" >> "$SHARD_WEIGHTS"; done
  run --separate-stderr "$SUBJECT" unit 1/1
  assert_success
  [[ $stderr == *'unit/d.bats is not in the table; it weighs the p90, 9s'* ]] || fail "stderr: $stderr"
  # no table: a has three tests, the rest one each, so a alone balances b+c+d
  fixture unit/a.bats one two three
  unset SHARD_WEIGHTS
  run --separate-stderr "$SUBJECT" unit 1/2
  assert_success
  assert_output 'unit/a.bats'
  [[ $stderr == *'no weights table'*'unit 1/2: 1 files, predicted 3 tests of 6 tests'* ]]
  # a table that is named but cannot be read is a broken caller, not a fallback
  export SHARD_WEIGHTS="$SHARD_DIR/missing.tsv"
  run --separate-stderr "$SUBJECT" unit 1/2
  assert_failure 2
  [[ $stderr == *'cannot read the weights table'* ]]
}

@test "a file the table does not list weighs the seconds it declares, and the table wins once it lists it (ar-5740)" {
  for f in a b c d; do fixture "unit/$f.bats" "t$f"; done
  printf '#!/usr/bin/env bats\n# half of a\n# shard-seconds: 20 (measured)\n\n@test "td" {\n  true\n}\n' > "$SHARD_DIR/unit/d.bats"
  printf '8\tunit/a.bats\n2\tunit/b.bats\n1\tunit/c.bats\n' > "$SHARD_WEIGHTS"
  # d declares 20, over the p90 8: it goes first, alone against a+b+c (11)
  run --separate-stderr "$SUBJECT" unit 1/2
  assert_success
  assert_output 'unit/d.bats'
  [[ $stderr == *'unit/d.bats is not in the table; it weighs its declared 20s'* ]]
  # a declaration below the first 15 lines is prose, not a weight: d weighs the p90 again
  printf '#!/usr/bin/env bats\n%s\n# shard-seconds: 9\n@test "td" {\n  true\n}\n' "$(seq 1 16 | sed 's/^/# /')" > "$SHARD_DIR/unit/d.bats"
  run --separate-stderr "$SUBJECT" unit 2/2
  assert_success
  [[ $stderr == *'unit/d.bats is not in the table; it weighs the p90, 8s'* ]]
  # the table lists it now: its seconds count, and the run says to delete the line
  printf '#!/usr/bin/env bats\n# shard-seconds: 9\n@test "td" {\n  true\n}\n' > "$SHARD_DIR/unit/d.bats"
  printf '3\tunit/d.bats\n' >> "$SHARD_WEIGHTS"
  run --separate-stderr "$SUBJECT" unit 1/2
  assert_success
  [[ $stderr == *'unit/d.bats declares shard-seconds and the table lists it: delete the declaration'* ]]
  [[ $stderr == *'predicted 8s of 14s'* ]]
}

@test "a bad spec, an unknown tier and an empty shard fail instead of running nothing" {
  fixture unit/a.bats ta
  : > "$SHARD_WEIGHTS"
  run --separate-stderr "$SUBJECT" unit 01/08
  assert_success
  assert_output 'unit/a.bats'
  for spec in 0/2 3/2 2 x/2; do
    run --separate-stderr "$SUBJECT" unit "$spec"
    assert_failure 2
  done
  run --separate-stderr "$SUBJECT" nope 1/1
  assert_failure 2
  run --separate-stderr "$SUBJECT" unit 2/2
  assert_failure 2
  [[ $stderr == *'has no files'* ]]
  run --separate-stderr "$SUBJECT" integ 1/1
  assert_failure 2
  [[ $stderr == *'has no .bats files'* ]]
}

@test "--junit sums each suite's time per file, labelled with the tier it is given" {
  local d="$BATS_TEST_TMPDIR/junit"
  mkdir -p "$d/junit-unit-0/unit" "$d/junit-unit-1/unit"
  cat > "$d/junit-unit-0/unit/report.xml" <<'XML'
<?xml version="1.0" encoding="UTF-8"?>
<testsuites time="12.500">
<testsuite name="b.bats" tests="2" failures="1" errors="0" skipped="0" time="10.250" timestamp="2026-11-11T00:32:41" hostname="r">
    <testcase classname="b.bats" name="one" time="10.000" />
    <testcase classname="b.bats" name="two, failing" time="0.250">
        <failure type="failure">(in test file b.bats, line 3)
time="99.0" in a failure body is not a suite</failure>
    </testcase>
</testsuite>
<testsuite name="a.bats" tests="1" failures="0" errors="0" skipped="0" time="2.250" timestamp="2026-11-11T00:32:51" hostname="r">
    <testcase classname="a.bats" name="three" time="2.250" />
</testsuite>
</testsuites>
XML
  cat > "$d/junit-unit-1/unit/report.xml" <<'XML'
<testsuites time="0.400">
<testsuite name="c.bats" tests="1" failures="0" errors="0" skipped="1" time="0.400" timestamp="2026-11-11T00:32:41" hostname="r">
    <testcase classname="c.bats" name="four" time="0.400"><skipped/></testcase>
</testsuite>
</testsuites>
XML
  run --separate-stderr "$SUBJECT" --junit unit "$d"/junit-unit-*
  assert_success
  assert_line --index 0 --partial '# seconds'
  assert_line --index 1 "$(printf '2.2\tunit/a.bats')"
  assert_line --index 2 "$(printf '10.2\tunit/b.bats')"
  assert_line --index 3 "$(printf '0.4\tunit/c.bats')"
  [ "${#lines[@]}" -eq 4 ]
  # the table it writes is the one the split reads
  "$SUBJECT" --junit unit "$d" > "$SHARD_WEIGHTS"
  for f in a b c; do fixture "unit/$f.bats" "t$f"; done
  run --separate-stderr "$SUBJECT" unit 1/2
  assert_output 'unit/b.bats'
  run --separate-stderr "$SUBJECT" --junit unit
  assert_failure 2
}

@test "--junit keys a suite bats names by an absolute path by its basename, so the split finds it" {
  mkdir -p "$BATS_TEST_TMPDIR/j" "$SHARD_DIR/unit/tool"
  printf '<testsuite name="/__w/r/r/tests/unit/tool/x.bats" tests="1" time="7.0">\n<testsuite name="/work/tests/unit/a.bats" tests="1" time="2.0">\n' > "$BATS_TEST_TMPDIR/j/report.xml"
  run --separate-stderr "$SUBJECT" --junit unit "$BATS_TEST_TMPDIR/j"
  assert_success
  assert_line --index 1 $'2.0\tunit/a.bats'
  assert_line --index 2 $'7.0\tunit/x.bats'
  [ "${#lines[@]}" -eq 3 ]
  # A table keyed by those paths matched no file, so shard unit 24/24 of #4107 ran 604 s predicted at 90 s (ar-7572).
  "$SUBJECT" --junit unit "$BATS_TEST_TMPDIR/j" > "$SHARD_WEIGHTS"
  fixture unit/a.bats ta
  fixture unit/tool/x.bats tx
  run --separate-stderr "$SUBJECT" unit 1/2
  assert_success
  assert_output unit/tool/x.bats
  [[ $stderr != *"not in the table"* ]] || fail "stderr: $stderr"
}

@test "--merge keeps every file of the tables, a later table's seconds winning for a file both list" {
  printf '# old\n2.0\tunit/a.bats\n5.0\tunit/b.bats\n1.0\tinteg/a.bats\n' > "$BATS_TEST_TMPDIR/old.tsv"
  printf '# new\n9.0\tunit/b.bats\n3.0\tunit/n.bats\n' > "$BATS_TEST_TMPDIR/new.tsv"
  run --separate-stderr "$SUBJECT" --merge "$BATS_TEST_TMPDIR/old.tsv" "$BATS_TEST_TMPDIR/new.tsv"
  assert_success
  assert_line --index 0 --partial '# seconds'
  assert_line --index 1 "$(printf '1.0\tinteg/a.bats')"
  assert_line --index 2 "$(printf '2.0\tunit/a.bats')"
  assert_line --index 3 "$(printf '9.0\tunit/b.bats')"
  assert_line --index 4 "$(printf '3.0\tunit/n.bats')"
  [ "${#lines[@]}" -eq 5 ]
  # Negative control: the other order lets the older seconds win.
  run --separate-stderr "$SUBJECT" --merge "$BATS_TEST_TMPDIR/new.tsv" "$BATS_TEST_TMPDIR/old.tsv"
  assert_line --index 3 "$(printf '5.0\tunit/b.bats')"
  run --separate-stderr "$SUBJECT" --merge
  assert_failure 2
}

@test "a list splits only its own tier's files, every one in exactly one shard, and a shard may be empty" {
  for f in a b c; do fixture "unit/$f.bats" "t$f"; done
  printf '3\tunit/a.bats\n2\tunit/b.bats\n1\tunit/c.bats\n' > "$SHARD_WEIGHTS"
  printf 'unit/a.bats\nunit/c.bats\ninteg/x.bats\n' > "$BATS_TEST_TMPDIR/list"
  local all=() i
  for i in 1 2 3; do
    run --separate-stderr "$SUBJECT" unit "$i/3" "$BATS_TEST_TMPDIR/list"
    assert_success
    [ -z "$output" ] || mapfile -t -O "${#all[@]}" all <<< "$output"
  done
  [ "$(printf '%s\n' "${all[@]}" | sort)" = "$(printf 'unit/a.bats\nunit/c.bats')" ]
  run --separate-stderr "$SUBJECT" unit 1/1 - <<<'integ/x.bats'
  assert_success
  assert_output ''
}

@test "the editors tier takes the files editors.txt names from both tiers, and unit and integ leave them out" {
  printf '# why\nunit/h.bats\ninteg/n.bats\n' > "$SHARD_DIR/editors.txt"
  fixture unit/a.bats ta
  fixture unit/h.bats th
  fixture integ/n.bats tn
  fixture integ/y.bats ty
  local list="$BATS_TEST_TMPDIR/list"
  printf 'unit/a.bats\nunit/h.bats\ninteg/n.bats\ninteg/y.bats\n' > "$list"
  unset SHARD_WEIGHTS
  run --separate-stderr "$SUBJECT" unit 1/1 "$list"
  assert_output 'unit/a.bats'
  run --separate-stderr "$SUBJECT" integ 1/1 "$list"
  assert_output 'integ/y.bats'
  run --separate-stderr "$SUBJECT" editors 1/1 "$list"
  assert_output --regexp '^(unit/h.bats|integ/n.bats)'
  [ "$(sort <<<"$output")" = "$(printf 'integ/n.bats\nunit/h.bats')" ] || fail "editors: $output"
  # With no list, each tier is its directory's files minus the editors', editors the listed ones.
  run --separate-stderr "$SUBJECT" unit 1/1
  assert_output 'unit/a.bats'
  run --separate-stderr "$SUBJECT" editors 1/1
  [ "$(sort <<<"$output")" = "$(printf 'integ/n.bats\nunit/h.bats')" ] || fail "editors whole: $output"
  # A list holding none of the tier's files gives an empty shard.
  printf 'unit/a.bats\n' > "$list"
  run --separate-stderr "$SUBJECT" editors 1/1 "$list"
  assert_success
  assert_output ''
}

@test "--matrix names each shard's image kind: editors for the editors tier, lean for the others, and the editors files weigh by the table" {
  export SHARD_SECONDS=100
  printf 'unit/h.bats\ninteg/n.bats\n' > "$SHARD_DIR/editors.txt"
  fixture unit/a.bats ta
  fixture unit/h.bats th
  fixture integ/n.bats tn
  printf '150\tunit/a.bats\n90\tunit/h.bats\n130\tinteg/n.bats\n' > "$SHARD_WEIGHTS"
  local list="$BATS_TEST_TMPDIR/list"
  printf 'unit/a.bats\nunit/h.bats\ninteg/n.bats\n' > "$list"
  run --separate-stderr "$SUBJECT" --matrix "$list" unit=3 integ=2 editors=3
  assert_success
  # unit: a alone, 150 s is 2; integ: nothing left, 1 empty shard; editors: 90 + 130 = 220 s is 3.
  assert_equal "$(jq -c 'map([.tier, .shard, .kind])' <<<"$output")" '[["unit","1/2","lean"],["unit","2/2","lean"],["integ","1/1","lean"],["editors","1/3","editors"],["editors","2/3","editors"],["editors","3/3","editors"]]'
  [[ $stderr == *"editors: 3 of at most 3 shards for 220s predicted"* ]] || fail "stderr: $stderr"
  # The editors tier's weights come from the whole table: no file of its own prefix, so a table of
  # integ times only still sizes it by those, and a header-only table gives it its max.
  printf '# header only\n' > "$SHARD_WEIGHTS"
  run --separate-stderr "$SUBJECT" --matrix "$list" editors=2
  assert_equal "$(jq -c 'map(.shard)' <<<"$output")" '["1/2","2/2"]'
}

@test "--junit editors maps a suite's basename to its editors.txt path, and leaves out a file the list does not name" {
  printf 'unit/h.bats\ninteg/n.bats\n' > "$SHARD_DIR/editors.txt"
  mkdir -p "$BATS_TEST_TMPDIR/j"
  printf '<testsuite name="h.bats" tests="1" time="2.5">\n<testsuite name="n.bats" tests="1" time="4.0">\n<testsuite name="z.bats" tests="1" time="9.0">\n' > "$BATS_TEST_TMPDIR/j/report.xml"
  run --separate-stderr "$SUBJECT" --junit editors "$BATS_TEST_TMPDIR/j"
  assert_success
  assert_line --index 1 $'4.0\tinteg/n.bats'
  assert_line --index 2 $'2.5\tunit/h.bats'
  refute_output --partial z.bats
}

@test "a pick with no editors file gets no editors shard, and a basename two editors.txt lines share is refused" {
  export SHARD_SECONDS=100
  printf 'unit/h.bats\ninteg/n.bats\n' > "$SHARD_DIR/editors.txt"
  fixture unit/a.bats ta
  printf 'unit/a.bats\n' > "$BATS_TEST_TMPDIR/list"
  unset SHARD_WEIGHTS
  run --separate-stderr "$SUBJECT" --matrix "$BATS_TEST_TMPDIR/list" unit=2 editors=2
  assert_success
  assert_equal "$(jq -c 'map(.tier) | unique' <<<"$output")" '["unit"]'
  # Two paths with one basename cannot be told apart in JUnit.
  printf 'unit/h.bats\ninteg/h.bats\n' > "$SHARD_DIR/editors.txt"
  mkdir -p "$BATS_TEST_TMPDIR/j"
  printf '<testsuite name="h.bats" tests="1" time="2.5">\n' > "$BATS_TEST_TMPDIR/j/report.xml"
  run --separate-stderr "$SUBJECT" --junit editors "$BATS_TEST_TMPDIR/j"
  assert_failure 2
  [[ $stderr == *"two files named h.bats"* ]] || fail "stderr: $stderr"
}

@test "--unfinished reports each file no suite names as cut, sharing the run's slot time left by @test count" {
  local j="$BATS_TEST_TMPDIR/j"
  mkdir -p "$j/files"
  printf '<testsuite name="/work/tests/unit/a.bats" tests="1" failures="0" errors="0" skipped="0" time="30.0" timestamp="t" hostname="r">\n' > "$j/files/report.xml"
  fixture unit/a.bats ta
  fixture unit/b.bats tb1 tb2 tb3
  fixture unit/c.bats tc
  cd "$SHARD_DIR"
  # 50 s on 2 jobs is 100 s of slots; a.bats finished in 30, so b and c share 70 by 3 tests to 1,
  # and b's 52.5 is capped at the 50 s wall, which it cannot have run past.
  run --separate-stderr "$SUBJECT" --unfinished 50 2 "$j" unit/a.bats unit/b.bats unit/c.bats
  assert_success
  assert_line --index 0 --partial '<?xml'
  run grep '^<testsuite ' <<<"$output"
  assert_line --index 0 '<testsuite name="unit/b.bats" tests="1" failures="1" errors="0" skipped="0" time="50.0" cut="true">'
  assert_line --index 1 '<testsuite name="unit/c.bats" tests="1" failures="1" errors="0" skipped="0" time="17.5" cut="true">'
  [ "${#lines[@]}" -eq 2 ]
  # --junit reads it back as cut, beside the finished suite
  mkdir "$j/cut"
  "$SUBJECT" --unfinished 50 2 "$j" unit/a.bats unit/b.bats unit/c.bats > "$j/cut/report.xml"
  run --separate-stderr "$SUBJECT" --junit unit "$j"
  assert_success
  assert_line --index 1 $'30.0\tunit/a.bats'
  assert_line --index 2 $'50.0\tunit/b.bats\tcut'
  assert_line --index 3 $'17.5\tunit/c.bats\tcut'
  [ "${#lines[@]}" -eq 4 ]
  # Past the first <jobs> unfinished files, a file was still queued at the stop: 0 s, a floor that raises nothing.
  run --separate-stderr "$SUBJECT" --unfinished 50 1 "$j/files" unit/a.bats unit/b.bats unit/c.bats
  run grep '^<testsuite ' <<<"$output"
  assert_line --index 0 --partial 'name="unit/b.bats" tests="1" failures="1" errors="0" skipped="0" time="20.0" cut="true"'
  assert_line --index 1 --partial 'name="unit/c.bats" tests="1" failures="1" errors="0" skipped="0" time="0.0" cut="true"'
  # One file running alone while the other slot idled: its share of the slots is capped at the wall.
  run --separate-stderr "$SUBJECT" --unfinished 50 4 "$j/files" unit/a.bats unit/c.bats
  run grep '^<testsuite ' <<<"$output"
  assert_line --index 0 --partial 'name="unit/c.bats" tests="1" failures="1" errors="0" skipped="0" time="50.0" cut="true"'
  [ "${#lines[@]}" -eq 1 ]
  run --separate-stderr "$SUBJECT" --unfinished 50 0 "$j" unit/a.bats
  assert_failure 2
  run --separate-stderr "$SUBJECT" --unfinished 50 2 "$j"
  assert_failure 2
}

@test "--merge takes a cut line's seconds only to raise a file's, and a timed line still replaces them" {
  printf '# old\n100.0\tunit/a.bats\n10.0\tunit/b.bats\n' > "$BATS_TEST_TMPDIR/old.tsv"
  printf '# run\n40.0\tunit/a.bats\tcut\n60.0\tunit/b.bats\tcut\n5.0\tunit/n.bats\tcut\n0.0\tunit/q.bats\tcut\n' > "$BATS_TEST_TMPDIR/run.tsv"
  run --separate-stderr "$SUBJECT" --merge "$BATS_TEST_TMPDIR/old.tsv" "$BATS_TEST_TMPDIR/run.tsv"
  assert_success
  assert_line --index 1 $'100.0\tunit/a.bats'
  assert_line --index 2 $'60.0\tunit/b.bats'
  assert_line --index 3 $'5.0\tunit/n.bats'
  # A 0 s cut line, a file still queued at the stop, stays out: listed at 0 it would weigh nothing.
  refute_output --partial 'unit/q.bats'
  [ "${#lines[@]}" -eq 4 ]
  # Negative control: a timed line, the run that finished the file, replaces even a higher floor.
  printf '# next\n70.0\tunit/a.bats\n' > "$BATS_TEST_TMPDIR/next.tsv"
  run --separate-stderr "$SUBJECT" --merge "$BATS_TEST_TMPDIR/old.tsv" "$BATS_TEST_TMPDIR/run.tsv" "$BATS_TEST_TMPDIR/next.tsv"
  assert_line --index 1 $'70.0\tunit/a.bats'
}

@test "the fast step's SHARD_GUARD is the fast job's timeout-minutes in seconds, so the deadline stops bats inside the guard" {
  run python3 -I - "$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml" <<'PY'
import sys, yaml
job = yaml.safe_load(open(sys.argv[1]))["jobs"]["fast"]
env = next(s for s in job["steps"] if s.get("name") == "Fast tier shard")["env"]
print(int(env["SHARD_GUARD"]) == 60 * int(job["timeout-minutes"]), 0 < int(env["SHARD_STOP_MARGIN"]) < int(env["SHARD_GUARD"]))
PY
  assert_success
  assert_output "True True"
}
