#!/usr/bin/env bats
# agent-queue backfill-briefs: which open items with no row get a story row. The jq program
# (BRIEF_JQ) is read out of the script and run on stub items and an empty board, so no notes
# binary is needed (the real-vault cases are tests/integ/agent_queue_backfill.bats).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  eval "$(sed -n "/^BRIEF_JQ='/,/| out'\$/p" "$REPO_ROOT/.local/bin/agent-queue")"
}

# item <slug> <from>: one open, row-less queue item as `agent-queue list --json` prints it.
item() {
  jq -nc --arg s "$1" --arg f "$2" '{slug: $s, state: "queued", project: "game", queued: "2026-11-10T00:00:00Z", from: $f, tags: "", task: "body of \($s)", priority: "low"}'
}

@test "backfill-briefs filter: a row-less auto:epics verify, ask: or canary item gets no story row; any other item does" {
  {
    item verify-ep-3 auto:epics
    item ask-abc ask:abc
    item probe canary
    item docs-pass auto:docs-cleanup
    item plain human
  } | jq -sc . >"$BATS_TEST_TMPDIR/items"
  run bash -c 'jq -j -n --slurpfile i "$1" --argjson board "{\"rows\": []}" "\$i[0] as \$items | $2" | tr "\0" "\n"' _ "$BATS_TEST_TMPDIR/items" "$BRIEF_JQ"
  assert_success
  assert_line 'docs-pass'
  assert_line 'plain'
  refute_line 'verify-ep-3'
  refute_line 'ask-abc'
  refute_line 'probe'
}
