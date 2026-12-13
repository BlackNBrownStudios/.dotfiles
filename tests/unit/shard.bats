#!/usr/bin/env bats
# tests/shard.sh: the CI fast tier's split across runners. The invariant is that every file of a
# tier runs in exactly one shard, whatever the weights table says; balance is the second concern.
# The table itself comes from JUnit (--junit); with none, each file weighs its @test count.
# shard-seconds: 80 (134 shard.sh picks at main run 49034096808's 0.6 s a pick; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0
load 'shard'


# counts <top>: the shard counts the test below checks for a tier whose most is <top>: 1, 2 and 3,
# the prime 13, and the most less one and the most (a full pick with no table gets the most),
# each once and at most <top>
counts() {
  printf '%s\n' 1 2 3 13 "$(($1 - 1))" "$1" | awk -v top="$1" '$1 >= 1 && $1 <= top && !seen[$1]++'
}


# Every count from 1 to the most was about 1200 shard.sh picks, 723 s in main run 49034096808 even
# split over three files by n % 3 (ar-8486); the spread is 134 picks (ar-9430).
@test "every real file of each tier is in exactly one shard, for the shard counts 1, 2, 3, 13 and the CI's most and one under it" {
  unset SHARD_DIR SHARD_WEIGHTS
  local tests="$BATS_TEST_DIRNAME/.." top want n
  for tier in unit integ editors; do
    top=$(fast_shards "$tests/../.github/workflows/tests.yml" | awk -v t="$tier" '$1 == t { print $2 }')
    [[ $top =~ ^[0-9]+$ ]] || fail "no $tier shard count read from tests.yml's FAST_SHARDS"
    # unit and integ are their directory's files (a tool folder's too) but editors.txt's; editors is exactly those.
    if [ "$tier" = editors ]; then
      want=$(grep -vE '^#|^$' "$tests/editors.txt" | sort)
    else
      want=$(cd "$tests" && shopt -s nullglob && printf '%s\n' "$tier"/*.bats "$tier"/*/*.bats | sort | grep -vxFf <(grep -vE '^#|^$' editors.txt))
    fi
    for n in $(counts "$top"); do
      local all=()
      for ((i = 1; i <= n; i++)); do
        run --separate-stderr "$SUBJECT" "$tier" "$i/$n"
        assert_success
        mapfile -t -O "${#all[@]}" all <<< "$output"
      done
      assert_equal "$(printf '%s\n' "${all[@]}" | sort)" "$want"
    done
  done
}
