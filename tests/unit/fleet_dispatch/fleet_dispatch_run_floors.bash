# shellcheck shell=bash
# The setup and fixtures tests/unit/fleet_dispatch/fleet_dispatch_run_floors.bats and fleet_dispatch_run_floors_part2.bats both load, so CI shards can spread the two halves.

load 'common'

# plan_queued <name> <checklist> [agent-queue add flags] -- the plan's open phases queued as the human
# queues an approved plan (agent-queue add --plan), slugs <name>-p<n>.
plan_queued() {
  local name=$1 body=$2; shift 2
  printf '# %s\n\n## Phases\n\n%b\n' "$name" "$body" > "$SANDBOX/$name.md"
  agent-queue add --plan "$SANDBOX/$name.md" --project game --priority high "$@" >/dev/null
}

# A fleet past its pace target, the floors that pass it off (trainee, other sources): only
# urgent items preempt, so a high item waits for room, as the 8 playground phases did from 11-13 (ar-2832).
full_fleet() {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6 DISPATCH_PER_PASS=3
  fleet_state 8
}

# pace_shut -- room under the pace target, but the one account is refused for its weekly pace alone:
# only the human floor starts.
pace_shut() {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=6 DISPATCH_PER_PASS=3
  fleet_state 0
  acct alt:pace:/home/u/.claude-personal
}
