#!/usr/bin/env bats
# agy's jail TMPDIR (agy/runs/tmp) is shared by every agy run on a host: harness_sandbox prunes each top-level
# entry with nothing modified in AGY_TMP_KEEP_H hours before a run starts (harnesses/agy.sh, ar-10961), and so does
# agent-agy, the wrapper of every run fleet-dispatch starts, which never passes harness_sandbox (ar-12060).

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
  assert_output --partial 'AGY_TMP_KEEP_H is not a whole number above 0'
  [ -d "$T/recent" ]
  rm -rf "$T"
  run prune
  assert_success
}

@test "agent-agy prunes the jail TMPDIR its command sets before the run: a dispatched run never passes harness_sandbox (ar-12060)" {
  mkdir -p "$T/old" "$T/live"
  echo x > "$T/old/f"
  touch -d '-2 days' "$T/old/f" "$T/old"
  log="$SANDBOX/runs/agy_1.jsonl"
  run "$REPO_ROOT/.local/bin/agent-agy" run --log "$log" -- env TMPDIR="$T" sh -c 'ls "$TMPDIR"'
  assert_success
  [ ! -e "$T/old" ]
  [ -d "$T/live" ]
  # the run saw the pruned tmp: its own fresh entry and not the stale one (the log keeps CMD's stdout)
  grep -qx live "$log"
  run grep -qx old "$log"
  assert_failure
}

@test "agent-agy prunes nothing when its command sets no absolute TMPDIR (a hand run)" {
  mkdir -p "$SANDBOX/work/tmp/old"
  touch -d '-2 days' "$SANDBOX/work/tmp/old"
  cd "$SANDBOX/work"
  # NEGATIVE CONTROL: a relative log beside a stale ./tmp, and a relative TMPDIR, leave ./tmp alone
  run "$REPO_ROOT/.local/bin/agent-agy" run --log run.jsonl -- env TMPDIR=tmp true
  assert_success
  [ -d "$SANDBOX/work/tmp/old" ]
}
