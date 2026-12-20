#!/usr/bin/env bats
# fleet-sessions close verdict (CLOSE_JQ in fleet-sessions, the close flow in .local/src/docs/fleet-states.md) for labelled rows;
# the rest of the close verdict tests are in fleet_sessions_bucket.bats, which is at its line cap.
# shard-seconds: 2

load 'common'

@test "close verdict: a coordinator's stay holds with session.KEEP_HAND_OPEN off, its own item done (2026-12-18: the ar-8003 coordinator was closed mid-ledger)" {
  # The 5dee01b6 row: DONE, its item done, no ask of its own, quiet 66m, labels stay and coordinator.
  [ "$(KEEP_HAND_OPEN=false verdict '{labels: ["stay", "coordinator"], idle_min: 66}')" = "keep: stay: kept open as the human asked, quiet 66m of 24h" ]
  # Past the 24h timer the coordinator closes like any session.
  [ "$(KEEP_HAND_OPEN=false verdict '{labels: ["stay", "coordinator"], idle_min: 1500, age_min: 1500}')" = "now: quiet 1500m, nothing to land" ]
  # Negative control: the same row with stay alone is released and closes on the idle timer.
  [ "$(KEEP_HAND_OPEN=false verdict '{labels: ["stay"], idle_min: 66}')" = "now: quiet 66m, nothing to land" ]
}

@test "close verdict: a DONE session whose item is back in the queue closes now, not after the quiet timer (ar-10637)" {
  # The dotfiles-agent-5 row (razer 2026-12-19): its validate failed and requeued p122, quiet 41m; dispatch held p122 while it lived.
  [ "$(verdict '{item: {slug: "p122", is: "moved", at: "queued"}, idle_min: 41, age_min: 41}')" = "now: its item p122 is back in the queue and fleet-dispatch holds it while this session lives" ]
  # Negative controls: an item done or running elsewhere holds nothing back, so the quiet timer still decides.
  [ "$(verdict '{item: {slug: "p122", is: "moved", at: "done"}, idle_min: 41, age_min: 41}')" = "after: quiet 41m of 60m" ]
  [ "$(verdict '{item: {slug: "p122", is: "moved", at: "running in hub:x"}, idle_min: 41, age_min: 41}')" = "after: quiet 41m of 60m" ]
  # A session not DONE, or with work left, keeps its earlier step.
  [ "$(verdict '{bucket: "WORKING", item: {slug: "p122", is: "moved", at: "queued"}, idle_min: 2}')" = "keep: working" ]
  [ "$(verdict '{item: {slug: "p122", is: "moved", at: "queued"}, idle_min: 41, blockers: ["2 dirty files"]}')" = "keep: land it: 2 dirty files" ]
}
