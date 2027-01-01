# shellcheck shell=bash
# The setup and fixtures tests/unit/fleet_dispatch/fleet_dispatch_run.bats and its _part2 to _part10 siblings load, so CI shards can spread them.

load 'common'
bats_require_minimum_version 1.5.0
