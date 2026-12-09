#!/usr/bin/env bats
# tests/shard.sh: the CI fast tier's split across runners. The invariant is that every file of a
# tier runs in exactly one shard, whatever the weights table says; balance is the second concern.
# The table itself comes from JUnit (--junit); with none, each file weighs its @test count.
# shard-seconds: 162 (main run 48349454627's JUnit measured 484 s for the one all-counts test, now three; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0
load 'shard'


@test "every real file of each tier is in exactly one shard, for the shard counts 3, 6, 9... up to the CI's most" {
  every_file_in_one_shard 0
}
