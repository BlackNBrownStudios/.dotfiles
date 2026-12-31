#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.
# P239d: the pick and round cases moved to Rust with the bash: held.rs (the tally), route.rs (an OOM-killed worker is
# passed over), pick.rs (an OOM kill here holds), runnow.rs (the round pool). The ask a pass files stays here.

load 'fleet_dispatch_run_holds'

# ar-11286: a red only the lease holder can run, OOM-killed there, waited until someone read the pass output.
@test "an item OOM-killed here that no worker takes asks the human once and waits on that ask" {
  agent-queue add --project game --slug fix-crash "fix the crash" >/dev/null
  agent-queue set fix-crash "oom=state razer-laptop hp-victus" >/dev/null
  item() { agent-queue show fix-crash --json; }
  asks() { agent-ask list --all --open | grep -c . || true; }
  # A dry pass asks nobody.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_equal "$(asks)" 0
  # No worker takes it: one approval ask, the item held on it, and only this machine leaves oom:.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  local id; id=$(item | jq -r .ask)
  assert_equal "$(asks)" 1
  run agent-ask show "$id"
  assert_line 'kind: approval'
  assert_line 'blocker: fleet-dispatch/game:oom-killed-here-fix-crash'
  assert_equal "$(item | jq -r .tags)" "ask/$id/retry/close"
  assert_equal "$(item | jq -r .oom)" 'razer-laptop hp-victus'
  # A later pass holds it on that ask: no new ask.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(asks)" 1
  # A second item's kill is its own ask.
  agent-queue add --project game --slug fix-two "fix the other crash" >/dev/null
  agent-queue set fix-two oom=state >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(asks)" 2
  refute [ "$(agent-queue show fix-two --json | jq -r .ask)" = "$id" ]
}
