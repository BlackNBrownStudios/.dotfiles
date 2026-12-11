#!/usr/bin/env bats
# A part of shard.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 162 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0
load 'shard'


@test "every real file of each tier is in exactly one shard, for the shard counts 1, 4, 7... up to the CI's most" {
  every_file_in_one_shard 1
}
