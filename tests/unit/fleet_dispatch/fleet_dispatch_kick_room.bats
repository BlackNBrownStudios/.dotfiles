#!/usr/bin/env bats
# fleet-dispatch, the kick's room read (pass_room, ar-10364): where a kick keeps its reads. That it asks a worker session
# it found live once is `store room-sessions`' own test (fleet src/dispatch/snap.rs).
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.

load 'main'
bats_require_minimum_version 1.5.0

