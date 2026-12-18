#!/usr/bin/env bats
# .local/src/agent-queue/migrate/lane-to-owner.sh (ar-7683 P7): the one pass that renames a queue item's
# `lane:` to `owner:` and a dispatch verdict's `lane` key to `owner`, run once by the PR's After deploy line.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  MIG="$BATS_TEST_DIRNAME/../../.local/src/agent-queue/migrate/lane-to-owner.sh"
  Q="$BATS_TEST_TMPDIR/queue" V="$BATS_TEST_TMPDIR/verdicts.jsonl"
  mkdir -p "$Q/queued" "$Q/done/2026-12-05"
  printf 'slug: a\nlane: agent\nprofile: bnb\n---\nlane: a body line is left alone\n' > "$Q/queued/a.md"
  printf 'slug: b\nlane: human\nowner: ucp-4318 (Melee quarantine)\n---\n' > "$Q/done/2026-12-05/b.md"
  printf 'slug: c\nlane: agent work the old judge mis-keyed\n---\n' > "$Q/done/2026-12-05/c.md"
  printf 'slug: d\nproject: p\n---\n' > "$Q/queued/d.md"
  printf 'slug: e\nlane: human' > "$Q/queued/e.md"
  touch -d 2026-01-02 "$Q/queued/a.md"
  chmod 600 "$Q/queued/a.md"
  printf '%s\n' '{"project":"p","lane":"agent","key":"k","verdict":"skip"}' 'not json' \
    '{"project":"p","owner":"human","key":"k2"}' > "$V"
}

@test "lane-to-owner renames the item head and the verdict key, keeps the body and the mtime, and a second run changes nothing" {
  run "$MIG" --queue "$Q" --verdicts "$V"
  assert_success
  assert_output 'lane-to-owner: 4 queue items, 1 verdict lines rewritten'
  run cat "$Q/queued/a.md"
  assert_output "$(printf 'slug: a\nowner: agent\nprofile: bnb\n---\nlane: a body line is left alone')"
  [ "$(stat -c %Y "$Q/queued/a.md")" = "$(date -d 2026-01-02 +%s)" ] || fail "the item's mtime moved"
  [ "$(stat -c %a "$Q/queued/a.md")" = 600 ] || fail "the item's mode moved: $(stat -c %a "$Q/queued/a.md")"
  # An item with no trailing newline gets none added, so the second run below does not rewrite it again.
  [ "$(cat "$Q/queued/e.md")" = "$(printf 'slug: e\nowner: human')" ] && [ "$(tail -c 1 "$Q/queued/e.md")" = n ] ||
    fail "e.md: $(od -c "$Q/queued/e.md")"
  # A free-text owner: is kept as a note, so no reader takes it for an owner; a free-text lane: likewise.
  run cat "$Q/done/2026-12-05/b.md"
  assert_output "$(printf 'slug: b\nowner: human\nowner_note: ucp-4318 (Melee quarantine)\n---')"
  run cat "$Q/done/2026-12-05/c.md"
  assert_output "$(printf 'slug: c\nlane_note: agent work the old judge mis-keyed\n---')"
  run cat "$V"
  assert_output "$(printf '%s\n' '{"project":"p","owner":"agent","key":"k","verdict":"skip"}' 'not json' '{"project":"p","owner":"human","key":"k2"}')"
  # NEGATIVE CONTROL: the second run finds nothing left to rename.
  run "$MIG" --queue "$Q" --verdicts "$V"
  assert_success
  assert_output 'lane-to-owner: 0 queue items, 0 verdict lines rewritten'
}

@test "lane-to-owner leaves a torn last verdict line as it was, so a cut append is neither split nor lost" {
  printf '%s' '{"project":"p","lane":"hu' >> "$V"
  run "$MIG" --queue "$Q" --verdicts "$V"
  assert_success
  assert_output 'lane-to-owner: 4 queue items, 1 verdict lines rewritten'
  run tail -c 25 "$V"
  assert_output '{"project":"p","lane":"hu'
  [ "$(wc -l < "$V")" = 3 ] || fail "the torn line was split or a newline was added: $(cat "$V")"
}

@test "lane-to-owner's queue pass runs no tool per item, so the queue lock is held for one process, not one per item" {
  # Queue writers give up on the lock after 10 s; a per-item awk, cmp, touch and mv held it 36 s over 15128 items.
  mkdir -p "$BATS_TEST_TMPDIR/stub"
  for t in awk cmp touch mv grep; do
    printf '#!/bin/sh\necho %s >> "%s"\nexit 1\n' "$t" "$BATS_TEST_TMPDIR/calls" > "$BATS_TEST_TMPDIR/stub/$t"
    chmod +x "$BATS_TEST_TMPDIR/stub/$t"
  done
  PATH="$BATS_TEST_TMPDIR/stub:$PATH" run "$MIG" --queue "$Q" --verdicts "$BATS_TEST_TMPDIR/none.jsonl"
  assert_success
  assert_output 'lane-to-owner: 4 queue items, 0 verdict lines rewritten'
  [ ! -e "$BATS_TEST_TMPDIR/calls" ] || fail "the queue pass ran per-item tools: $(sort "$BATS_TEST_TMPDIR/calls" | uniq -c)"
}

@test "lane-to-owner follows a queue dir given as a symlink, as the store path may be one" {
  ln -s "$Q" "$BATS_TEST_TMPDIR/qlink"
  run "$MIG" --queue "$BATS_TEST_TMPDIR/qlink" --verdicts "$V"
  assert_success
  assert_output 'lane-to-owner: 4 queue items, 1 verdict lines rewritten'
  run cat "$Q/queued/a.md"
  assert_line 'owner: agent'
}
