# shellcheck shell=bash
# The setup and helpers shard.bats and shard_part3.bats share (ar-8486).


setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../shard.sh"
  # tests.yml exports SHARD_HOSTED_SPEED and SHARD_POOL_SECONDS to every step, this run's too: each case sets its own.
  unset SHARD_HOSTED_SPEED SHARD_POOL_SECONDS SHARD_POOL_SHARDS SHARD_HOSTED_FREE SHARD_FORK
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
# the queue-bin job's FAST_SHARDS
fast_shards() {
  sed -nE 's/^ *FAST_SHARDS: *(.*)$/\1/p' "$1" | tr ' ' '\n' | grep . | tr '=' ' '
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
