#!/usr/bin/env bats
# Throwaway proof for ar-10940, never merged: fills the shard's /tmp past the limit.
@test "fills /tmp on purpose" {
  head -c 900000000 /dev/zero > "$BATS_TEST_TMPDIR/fill"
}
