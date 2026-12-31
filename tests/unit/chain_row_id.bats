#!/usr/bin/env bats
# The row id on dispatch and agent-land chain events (ar-10586): agent-land's land_failed and merged (.local/src/fleet/src/land/)
# name a queue item's board row (--id) as well as the item, so a coord-watch ledger that names only the row id matches them. The
# dispatch event's id is fleet src/dispatch/switch.rs row_id, pinned by its own test; here its line is the one it writes.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  LOG="$BATS_TEST_TMPDIR/ingest.jsonl"
  STUBS="$BATS_TEST_TMPDIR/stubs"; mkdir -p "$STUBS"
  # fix-x works row agent-runtime:ar-77, fix-b came from board row game:gm-5, loose works none.
  cat >"$STUBS/agent-queue" <<'EOF'
#!/bin/sh
[ "$1" = show ] && [ "${3:-}" = --json ] || exit 0
case "$2" in
  fix-x) echo '{"slug":"fix-x","row":"agent-runtime:ar-77"}' ;;
  fix-b) echo '{"slug":"fix-b","from":"board:game:gm-5"}' ;;
  *) echo "{\"slug\":\"$2\",\"from\":\"item:other\"}" ;;
esac
EOF
  chmod +x "$STUBS/agent-queue"
  PLAN="$BATS_TEST_TMPDIR/plan.md"
  printf '# a plan\n## Follow-through\n- [ ] ar-77 the row, not its item\n' >"$PLAN"
  export AGENT_QUEUE_ITEM= CLAUDE_CODE_SESSION_ID=abcdef12-0000-0000-0000-000000000000
}

# emit <slug>: one dispatch `started` event as fleet-dispatch writes it (switch.rs dispatch_event, the row id row_id reads off
# the item: ar-77 for fix-x, gm-5 for fix-b, none for any other) and one agent-land `land-failed` event (its pin gate, in a
# directory with no base to compare) for the item, with `notes ingest record` writing the land one as the record keeps it.
emit() {
  cat >"$STUBS/notes" <<'EOF'
#!/usr/bin/env bash
[ "$1 $2" = 'ingest record' ] || exit 0
shift 2
printf '%s\0' "$@" | jq -Rsc 'split("\u0000")[:-1] as $a | ($a | index("--")) as $e
  | reduce range(0; $e; 2) as $i ({}; .[$a[$i] | ltrimstr("--")] = $a[$i + 1]) | .text = $a[$e + 1]' >>"$LOG"
EOF
  chmod +x "$STUBS/notes"
  local id=''
  case $1 in fix-x) id=ar-77 ;; fix-b) id=gm-5 ;; esac
  jq -cn --arg i "$1" --arg id "$id" '{stage: "dispatch", action: "started", from: "game", item: $i, to: "lab:game-agent-1",
    why: "origin=run", by: "fleet-dispatch", text: "fix the x"} + (if $id == "" then {} else {id: $id} end)' >>"$LOG"
  mkdir -p "$BATS_TEST_TMPDIR/bare"
  (cd "$BATS_TEST_TMPDIR/bare" && export PATH="$STUBS:$PATH" LOG && "$REPO_ROOT/.local/bin/agent-land" store gate -- pin) <<EOF || true
{"pr":"42","project":"game","item":"$1","base":"main","dry":false,"it":$("$STUBS/agent-queue" show "$1" --json)}
EOF
}

@test "dispatch and land-failed events carry the item's row id, and a ledger naming only that id matches both" {
  emit fix-x
  run jq -r '"\(.action) \(.item) \(.id // "-")"' "$LOG"
  assert_output $'started fix-x ar-77\nland-failed fix-x ar-77'
  run bash -c 'PATH="$3:$PATH" "$1" filter "$2" <"$4"' _ "$REPO_ROOT/.local/bin/coord-watch" "$PLAN" "$STUBS" "$LOG"
  assert_success
  assert_line --index 0 --partial 'started ar-77 item=fix-x '
  assert_line --index 1 --partial 'land-failed ar-77 item=fix-x '
  assert_equal "${#lines[@]}" 2
}

@test "a row from a from: board: line counts" {
  emit fix-b
  run jq -r '.id // "-"' "$LOG"
  assert_output $'gm-5\ngm-5'
}

@test "negative control: an item with no row names no row id, and the ledger naming ar-77 matches neither event" {
  emit loose
  run jq -r '"\(.action) \(.id // "")."' "$LOG"
  assert_output $'started .\nland-failed .'
  run bash -c 'PATH="$3:$PATH" "$1" filter "$2" <"$4"' _ "$REPO_ROOT/.local/bin/coord-watch" "$PLAN" "$STUBS" "$LOG"
  assert_success
  assert_output ''
}
