# shellcheck shell=bash
# The setup and helpers pick.bats and its parts share, so CI shards can spread the parts (ar-8486).


setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../pick.sh"
  ALL_UNIT=$(cd "$BATS_TEST_DIRNAME/.." && shopt -s nullglob && printf '%s\n' unit/*.bats unit/*/*.bats)
}


# The line of a tests.yml job's key at HEAD, for a hunk that sits in that job.
workflow_line() { git -C "$BATS_TEST_DIRNAME" show HEAD:.github/workflows/tests.yml | grep -n "^  $1:\$" | cut -d: -f1; }

workflow_hunk() { printf '@@ -%s,1 +%s,1 @@\n-old\n+new\n' "$1" "$1"; }
