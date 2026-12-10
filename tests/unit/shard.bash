# shellcheck shell=bash
# The setup and helpers shard.bats and its parts share, so CI shards can spread the parts (ar-8486).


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


# every_file_in_one_shard <remainder>: every real file of each tier is in exactly one shard, for the shard
# counts n from 1 to the CI's most with n % 3 == <remainder>. The three tests below split the counts by that
# remainder: one test over every n ran 528 shard.sh picks of the unit tier, 484 s, a shard by itself (ar-8486).
every_file_in_one_shard() {
  unset SHARD_DIR SHARD_WEIGHTS
  local tests="$BATS_TEST_DIRNAME/.." top want
  for tier in unit integ editors; do
    top=$(fast_shards "$tests/../.github/workflows/tests.yml" | awk -v t="$tier" '$1 == t { print $2 }')
    [[ $top =~ ^[0-9]+$ ]] || fail "no $tier shard count read from tests.yml's FAST_SHARDS"
    for ((n = 1; n <= top; n++)); do
      ((n % 3 == $1)) || continue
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


# runners <matrix json>: the runner of each shard in order, space separated
runners() { jq -r 'map(.runner) | join(" ")' <<<"$1"; }


# pools <matrix json>: each shard's pool_shards, space separated
pools() { jq -r 'map(.pool_shards) | join(" ")' <<<"$1"; }
