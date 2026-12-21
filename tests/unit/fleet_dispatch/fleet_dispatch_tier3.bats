#!/usr/bin/env bats
# fleet-dispatch's tier-3 gate against the judge's tier: which rows t3_ready takes when the judge and the row disagree.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (fleet_dispatch.bats and its
# part2 are past shape-grow's 1,500 lines); the setup and fixtures they share are in main.bash beside it.

load 'main'

@test "tier3 gate: a row whose own tier is 3 goes to the gate when the judge dispatches it at a lower tier; an untagged one does not (ar-6987)" {
  pr_lane_ready
  echo '{"board": {"max_tier": 2, "lane": "agent", "untagged": true}}' > "$DISPATCH_WORKERS"
  row agent-runtime agent 'record the finding' '- [ ] docs(docs): record the drive-wear finding #tier/3'
  # a ci type is tier 3 over its #tier/2 tag (walk.rs tier), as nc-30 was
  row agent-runtime agent 'close the plan' '- [ ] chore(ci): finish the plan, 2 phases left #tier/2'
  row agent-runtime agent 'untagged row' '- [ ] docs(docs): note the untagged thing'
  verdict agent-runtime agent 'record the finding' dispatch S 1 docs
  verdict agent-runtime agent 'close the plan' dispatch S 2 ci
  verdict agent-runtime agent 'untagged row' dispatch S 1 docs

  run picks "$(all_open)" 5
  refute_output --partial 'record the finding'
  refute_output --partial 'close the plan'
  run t3_ready "$(t3_rows '')"
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'close the plan,record the finding'
  # with no untagged worker on the lane, the untagged row is the gate's too (the walk's nobody: tier3 only)
  echo '{"fleet": {"max_tier": 2, "lane": "agent"}}' > "$DISPATCH_WORKERS"
  run t3_ready "$(t3_rows '')"
  assert_equal "$(jq -r .key <<<"$output" | sort | paste -sd,)" 'close the plan,record the finding,untagged row'
}
