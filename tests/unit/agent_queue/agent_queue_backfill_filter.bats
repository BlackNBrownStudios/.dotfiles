#!/usr/bin/env bats
# agent-queue backfill-briefs: which open items with no row get a story row. The jq program
# (BRIEF_JQ) is read from the sourced script and run on stub items and an empty board, so no notes
# binary is needed (the real-vault cases are tests/integ/agent_queue_backfill.bats).

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  source "$REPO_ROOT/.local/src/agent-queue/agent-queue"
}

# stub_item <slug> <from>: one open, row-less queue item as `agent-queue list --json` prints it.
stub_item() {
  jq -nc --arg s "$1" --arg f "$2" '{slug: $s, state: "queued", project: "game", queued: "2026-11-10T00:00:00Z", from: $f, tags: "", task: "body of \($s)", priority: "low"}'
}

# filter <outboxed json> [<board json>]: the kind and key of each record BRIEF_JQ prints for the stub items (an empty board by default).
filter() {
  jq -j -n --slurpfile i "$BATS_TEST_TMPDIR/items" --argjson board "${2:-{\"rows\": []\}}" --argjson outboxed "$1" \
    "\$i[0] as \$items | $BRIEF_JQ" | tr '\0' '\n' | paste -d' ' - - - - - - - - - | cut -d' ' -f1,2
}

@test "backfill-briefs filter: a row-less auto:epics verify, ask: or canary item gets no story row; any other item does" {
  {
    stub_item verify-ep-3 auto:epics
    stub_item ask-abc ask:abc
    stub_item probe canary
    stub_item docs-pass auto:docs-cleanup
    stub_item plain human
  } | jq -sc . >"$BATS_TEST_TMPDIR/items"
  run filter "[]"
  assert_success
  assert_line 'new docs-pass'
  assert_line 'new plain'
  refute_line --partial 'verify-ep-3'
  refute_line --partial 'ask-abc'
  refute_line --partial 'probe'
}

# An automated add's row goes to the outbox with an `item: <slug>` line, and inbox-triage links it when
# it files the line: until then the item is not row-less, so --check fails on nothing and a write files
# no copy (ar-6518: the adopt item pr-kblack0610-dotfiles-private-1488 tripped chain-doctor_fail).
@test "backfill-briefs filter: an item whose row waits in the outbox gets no story row" {
  {
    stub_item adopt-pr auto:adopt
    stub_item plain human
  } | jq -sc . >"$BATS_TEST_TMPDIR/items"
  run filter '["adopt-pr"]'
  assert_success
  assert_line 'outbox adopt-pr'
  assert_line 'new plain'
  refute_line 'new adopt-pr'
}

# A row triage filed whose `agent-queue link` failed carries the item's line but the item has no row: a
# second row would be a copy of it, so the item waits like an outboxed one.
@test "backfill-briefs filter: an item named by a board row's item: line it is not linked to gets no story row" {
  stub_item adopt-pr auto:adopt | jq -sc . >"$BATS_TEST_TMPDIR/items"
  run filter '[]' '{"rows": [{"lane": "human", "details": ["item: adopt-pr"]}]}'
  assert_success
  assert_line 'outbox adopt-pr'
  refute_line 'new adopt-pr'
}
