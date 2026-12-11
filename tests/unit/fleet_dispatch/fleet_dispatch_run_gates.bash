# shellcheck shell=bash
# The setup and helpers fleet_dispatch_run_gates.bats and its parts share, so CI shards can spread the parts (ar-8486).


# backfill_ready: game (set to backfill) and app each with a row the judge reads as dispatch.
backfill_ready() {
  game_ready
  project app beta "$SANDBOX/repos/app"
  row app human 'fix app crash' "- [ ] fix app crash #high $T"
  verdict app human 'fix app crash' dispatch
  export DISPATCH_BACKFILL_PROJECTS=game
}
