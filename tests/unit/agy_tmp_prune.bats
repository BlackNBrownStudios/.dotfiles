#!/usr/bin/env bats
# agy's jail TMPDIR (agy/runs/tmp) is shared by every agy run on a host: harness_sandbox prunes each top-level
# entry with nothing modified in AGY_TMP_KEEP_H hours before a run starts (harnesses/agy.sh, ar-10961).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  T="$SANDBOX/runs/tmp"
  mkdir -p "$T"
}

prune() { bash -c '. "$1/.local/src/agent-run/harnesses/agy.sh" && agy_tmp_prune "$2"' _ "$REPO_ROOT" "$T"; }

@test "agy_tmp_prune removes a finished run's entry and keeps one any file of which is newer than the keep (ar-10961)" {
  mkdir -p "$T/old/nested" "$T/live/nested" "$T/.hidden-old"
  echo x > "$T/old/nested/f"
  echo x > "$T/live/nested/f"
  echo x > "$T/stale-file"
  touch -d '-2 days' "$T/old/nested/f" "$T/old/nested" "$T/old" "$T/stale-file" "$T/.hidden-old"
  # a run still writing deep inside an entry whose own mtime is old: the newest file decides
  touch -d '-2 days' "$T/live/nested" "$T/live"
  run prune
  assert_success
  [ ! -e "$T/old" ]
  [ ! -e "$T/stale-file" ]
  [ ! -e "$T/.hidden-old" ]
  [ -f "$T/live/nested/f" ]
  [ -d "$T" ]
}

@test "agy_tmp_prune keeps an entry inside AGY_TMP_KEEP_H, and an empty or missing dir is a no-op" {
  mkdir -p "$T/recent"
  touch -d '-2 days' "$T/recent"
  # NEGATIVE CONTROL: a keep longer than the entry's age keeps it
  AGY_TMP_KEEP_H=72 run prune
  assert_success
  [ -d "$T/recent" ]
  # a keep that is no whole number prunes nothing and says so
  AGY_TMP_KEEP_H=soon run prune
  assert_success
  assert_output --partial 'session.AGY_TMP_KEEP_H is not a whole number above 0'
  [ -d "$T/recent" ]
  rm -rf "$T"
  run prune
  assert_success
}
