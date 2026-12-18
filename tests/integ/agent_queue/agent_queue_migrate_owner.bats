#!/usr/bin/env bats
# .local/src/agent-queue/migrate/lane-to-owner.sh (ar-7683 P7): the one pass that renames a queue item's
# `lane:` to `owner:` and a dispatch verdict's `lane` key to `owner`, run once by the PR's After deploy line.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  MIG="$BATS_TEST_DIRNAME/../../../.local/src/agent-queue/migrate/lane-to-owner.sh"
  Q="$BATS_TEST_TMPDIR/queue" V="$BATS_TEST_TMPDIR/verdicts.jsonl"
  mkdir -p "$Q/queued" "$Q/done/2026-12-05"
  printf 'slug: a\nlane: agent\nprofile: bnb\n---\nlane: a body line is left alone\n' > "$Q/queued/a.md"
  printf 'slug: b\nlane: human\nowner: ucp-4318 (Melee quarantine)\n---\n' > "$Q/done/2026-12-05/b.md"
  printf 'slug: c\nlane: agent work the old judge mis-keyed\n---\n' > "$Q/done/2026-12-05/c.md"
  printf 'slug: d\nproject: p\n---\n' > "$Q/queued/d.md"
  touch -d 2026-01-02 "$Q/queued/a.md"
  printf '%s\n' '{"project":"p","lane":"agent","key":"k","verdict":"skip"}' 'not json' \
    '{"project":"p","owner":"human","key":"k2"}' > "$V"
}

@test "lane-to-owner renames the item head and the verdict key, keeps the body and the mtime, and a second run changes nothing" {
  run "$MIG" --queue "$Q" --verdicts "$V"
  assert_success
  assert_output 'lane-to-owner: 3 queue items, 1 verdict lines rewritten'
  run cat "$Q/queued/a.md"
  assert_output "$(printf 'slug: a\nowner: agent\nprofile: bnb\n---\nlane: a body line is left alone')"
  [ "$(stat -c %Y "$Q/queued/a.md")" = "$(date -d 2026-01-02 +%s)" ] || fail "the item's mtime moved"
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
  assert_output 'lane-to-owner: 3 queue items, 1 verdict lines rewritten'
  run tail -c 25 "$V"
  assert_output '{"project":"p","lane":"hu'
  [ "$(wc -l < "$V")" = 3 ] || fail "the torn line was split or a newline was added: $(cat "$V")"
}
