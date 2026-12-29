#!/usr/bin/env bats
# The row id on dispatch and agent-land chain events (ar-10586): fleet-dispatch's dispatch_event (.local/src/fleet-dispatch/lib/core.sh)
# and agent-land's land_failed and merged (.local/src/fleet/src/land/) name a queue item's board row (--id, chain_row_key in
# .local/lib/chain-event.sh) as well as the item, so a coord-watch ledger that names only the row id matches them.
# shard-seconds: 3 (an estimate, never measured)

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

# emit <slug>: one dispatch `started` event (fleet-dispatch's dispatch_event) and one agent-land `land-failed` event (its pin
# gate, in a directory with no base to compare) for the item, with `notes ingest record` writing each as the record keeps it.
emit() {
  cat >"$STUBS/notes" <<'EOF'
#!/usr/bin/env bash
[ "$1 $2" = 'ingest record' ] || exit 0
shift 2
printf '%s\0' "$@" | jq -Rsc 'split("\u0000")[:-1] as $a | ($a | index("--")) as $e
  | reduce range(0; $e; 2) as $i ({}; .[$a[$i] | ltrimstr("--")] = $a[$i + 1]) | .text = $a[$e + 1]' >>"$LOG"
EOF
  chmod +x "$STUBS/notes"
  PATH="$STUBS:$PATH" LOG=$LOG bash -c '
    SPLIT_BIN=$1/.local/bin; . "$1/.local/lib/chain-event.sh"; . "$1/.local/src/fleet-dispatch/lib/core.sh"
    dispatch_event started game "fix the x" --item "$2" --to lab:game-agent-1 --why origin=run' _ "$REPO_ROOT" "$1"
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

@test "a row from a from: board: line counts, and a caller's own --id is kept, never doubled" {
  emit fix-b
  run jq -r '.id // "-"' "$LOG"
  assert_output $'gm-5\ngm-5'
  PATH="$STUBS:$PATH" LOG=$LOG bash -c 'SPLIT_BIN=$1/.local/bin; . "$1/.local/lib/chain-event.sh"; . "$1/.local/src/fleet-dispatch/lib/core.sh"
    notes() { printf "%s\n" "$*" >"$LOG.raw"; }
    dispatch_event reaped game "session gone" --item fix-x --id ar-9 --why "item was running"' _ "$REPO_ROOT"
  run cat "$LOG.raw"
  assert_output 'ingest record --stage dispatch --action reaped --from game --item fix-x --id ar-9 --why item was running --by fleet-dispatch -- session gone'
}

@test "negative control: an item with no row names no row id, and the ledger naming ar-77 matches neither event" {
  emit loose
  run jq -r '"\(.action) \(.id // "")."' "$LOG"
  assert_output $'started .\nland-failed .'
  run bash -c 'PATH="$3:$PATH" "$1" filter "$2" <"$4"' _ "$REPO_ROOT/.local/bin/coord-watch" "$PLAN" "$STUBS" "$LOG"
  assert_success
  assert_output ''
}
