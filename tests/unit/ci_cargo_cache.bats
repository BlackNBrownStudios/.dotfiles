#!/usr/bin/env bats
# .github/workflows/tests.yml's shared cargo cache: the notes-bin action restores it with the one key the
# rust job saves, and no --release build restores it, since it holds debug-profile artifacts (ar-9862).
# The cargo-cache action puts the build's directory on both (ar-11381). Its registry inputs: unit/ci_gate.bats.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/notes-bin/action.yml"
}

# cargo_keys <file>...: the cargo cache key each restore uses, one a line; cargo_restore_keys the same for restore-keys
cargo_keys() { grep -hE '^ +key: cargo-target-' "$@" | sed 's/^ *//'; }
cargo_restore_keys() { grep -hE '^ +restore-keys: cargo-target-' "$@" | sed 's/^ *//'; }

@test "the rust job and the notes-bin action restore the same cargo cache key" {
  run cargo_keys "$WF" "$ACT"
  assert_success
  [ "$(wc -l <<<"$output")" -eq 2 ] || fail "want the rust job's and the notes-bin action's restores: $output"
  [ "$(sort -u <<<"$output" | wc -l)" -eq 1 ] || fail "the cargo cache keys differ: $output"
  # Negative control: an action key that drifted is named.
  sed 's/cargo-target-\${{ runner.os }}/cargo-target-x-${{ runner.os }}/' "$ACT" >"$BATS_TEST_TMPDIR/drift.yml"
  run cargo_keys "$WF" "$BATS_TEST_TMPDIR/drift.yml"
  [ "$(sort -u <<<"$output" | wc -l)" -gt 1 ]
}

@test "the rust job and the notes-bin action fall back to the same cargo cache prefix" {
  # A miss on the full key restores the newest cache under this prefix; a drifted one makes the
  # action's cold build compile every crate from scratch.
  run cargo_restore_keys "$WF" "$ACT"
  assert_success
  [ "$(wc -l <<<"$output")" -eq 2 ] || fail "want the rust job's and the notes-bin action's restore-keys: $output"
  [ "$(sort -u <<<"$output" | wc -l)" -eq 1 ] || fail "the cargo cache restore-keys differ: $output"
  # Negative control: an action restore-keys that drifted is named.
  sed '/restore-keys:/ s/cargo-target-\${{ runner.os }}/cargo-target-x-${{ runner.os }}/' "$ACT" >"$BATS_TEST_TMPDIR/rdrift.yml"
  run cargo_restore_keys "$WF" "$BATS_TEST_TMPDIR/rdrift.yml"
  [ "$(sort -u <<<"$output" | wc -l)" -gt 1 ]
}

# release_cached <wf> <action>: each job of <wf> that restores the cargo cache and also builds --release, one a
# line, then "notes-bin action" when the composite action does both (its steps are one unit, not jobs)
release_cached() {
  awk '/^  [a-z][a-z-]*:$/ { if (c && r) print job; job = $1; c = r = 0 }
    /^ +key: cargo-target-/ { c = 1 } /cargo build --release/ { r = 1 }
    END { if (c && r) print job }' "$1"
  awk '/^ +key: cargo-target-/ { c = 1 } /cargo build --release/ { r = 1 }
    END { if (c && r) print "notes-bin action" }' "$2"
}

@test "no job restores the debug cargo cache for a --release build" {
  # The rust job saves debug-profile artifacts, so a --release build behind its restore compiled
  # every crate anyway: queue-bin paid 34 s a run for it on the critical chain (ar-9862).
  run release_cached "$WF" "$ACT"
  assert_success
  assert_output ''
  # Negative controls: a release build in the notes-bin action, and one in the rust job, are named.
  sed 's/--run cargo build --locked --manifest-path .local\/src\/notes-cli/--run cargo build --release --locked --manifest-path .local\/src\/notes-cli/' "$ACT" >"$BATS_TEST_TMPDIR/rel-act.yml"
  run release_cached "$WF" "$BATS_TEST_TMPDIR/rel-act.yml"
  assert_output 'notes-bin action'
  sed '/^  rust:$/a\    # run: cargo build --release' "$WF" >"$BATS_TEST_TMPDIR/rel-wf.yml"
  run release_cached "$BATS_TEST_TMPDIR/rel-wf.yml" "$ACT"
  assert_output 'rust:'
}

# unhashed <file>...: each cargo cache key or restore-keys line that does not hash tests/cargo-ci.env
unhashed() { grep -hE '^ +(key|restore-keys): cargo-target-' "$@" | grep -vF "'tests/cargo-ci.env'" || true; }

@test "the cargo cache key and its prefix hash tests/cargo-ci.env, the profile every CI cargo run takes" {
  # tests/docker.sh gives every CI cargo run those settings; a change to them under an unchanged key
  # restored artifacts of the old profile, rebuilt every crate, and main never saved a new cache (ar-10636).
  [ "$(cat "$WF" "$ACT" | grep -cE '^ +(key|restore-keys): cargo-target-')" -eq 4 ]
  run unhashed "$WF" "$ACT"
  assert_output ''
  # Negative control: a key that drops the file is named.
  sed "/: cargo-target-/ s/, 'tests\/cargo-ci.env'//" "$ACT" >"$BATS_TEST_TMPDIR/nohash.yml"
  run unhashed "$BATS_TEST_TMPDIR/nohash.yml"
  [ "$(wc -l <<<"$output")" -eq 2 ]
}

# unrooted <action>: each KEY, RESTORE_KEYS, key or restore-keys line the cargo-cache action hands the
# registry script or actions/cache that does not carry the build's directory. The outputs keep the raw
# inputs, so the save that follows a restore is prefixed once.
unrooted() {
  awk '/^runs:$/ { r = 1 } r && /^ +(KEY|RESTORE_KEYS|key|restore-keys): / && !/steps\.paths\.outputs\.root/' "$1"
}

# root_written <action>: the step the keys read their prefix from writes the script's answer
root_written() { grep -qE '^ +echo "root=\$\("\$GITHUB_ACTION_PATH/cargo-cache\.sh" root\)" >>"\$GITHUB_OUTPUT"$' "$1"; }

@test "a cargo cache built under one directory is not an exact hit under another" {
  SUBJECT="$BATS_TEST_DIRNAME/../../.github/actions/cargo-cache/cargo-cache.sh"
  CC="$BATS_TEST_DIRNAME/../../.github/actions/cargo-cache/action.yml"
  # A job container builds in the checkout, a `docker run` at /work: the prefixes differ.
  run env COCKPIT_TEST_DISPOSABLE=1 GITHUB_WORKSPACE=/__w/r/r CACHE_PATHS= "$SUBJECT" root
  assert_success
  assert_output '/__w/r/r:'
  run env -u COCKPIT_TEST_DISPOSABLE GITHUB_WORKSPACE=/home/runner/r CACHE_PATHS= "$SUBJECT" root
  assert_success
  assert_output '/work:'
  # A cache of its own paths (fleet-bin) keeps its caller's key, which other repos fetch by.
  run env COCKPIT_TEST_DISPOSABLE=1 GITHUB_WORKSPACE=/__w/r/r CACHE_PATHS=a/b "$SUBJECT" root
  assert_success
  assert_output ''
  # /work is docker.sh's mount of the checkout: a move there moves it here.
  grep -qE -- '^  --workdir /work$' "$BATS_TEST_DIRNAME/../docker.sh"
  run unrooted "$CC"
  assert_success
  assert_output ''
  run root_written "$CC"
  assert_success
  # Negative control: without that line every prefix is empty.
  sed '/echo "root=/d' "$CC" >"$BATS_TEST_TMPDIR/noroot.yml"
  run root_written "$BATS_TEST_TMPDIR/noroot.yml"
  assert_failure
  # Negative control: a restore that takes the raw input is named.
  sed 's/^\( *KEY: \).*/\1${{ inputs.key }}/' "$CC" >"$BATS_TEST_TMPDIR/raw.yml"
  run unrooted "$BATS_TEST_TMPDIR/raw.yml"
  assert_output --partial 'KEY: ${{ inputs.key }}'
}

# hosted_save <action>: each step the cargo-cache action runs for a save off the registry: the action it
# uses, its key, whether a missing key fails it, and whether it runs for a key of the run alone
hosted_save() {
  python3 -I -c 'import sys, yaml
off = "steps.reg.outcome == \x27skipped\x27 && inputs.mode == \x27save\x27"
for s in yaml.safe_load(open(sys.argv[1]))["runs"]["steps"]:
    if s.get("if", "").startswith(off):
        w = s["with"]
        print(s["uses"], w["key"], w.get("lookup-only", False), w.get("fail-on-cache-miss", False), s["if"][len(off):] or "every key")' "$1"
}

@test "a handoff's save that failed on the Actions cache fails its step, a shared key's does not (ar-11057)" {
  # actions/cache/save only warns, so the job that saves stayed green and a failed-jobs rerun could not
  # recover. Two runs saving one shared key at once is no fault: the second finds it reserved, not saved.
  CC="$BATS_TEST_DIRNAME/../../.github/actions/cargo-cache/action.yml"
  run hosted_save "$CC"
  assert_success
  assert_output "$(printf '%s\n' 'actions/cache/save@0057852bfaa89a56745cba8c7296529d2fc39830 ${{ steps.paths.outputs.root }}${{ inputs.key }} False False every key' 'actions/cache/restore@0057852bfaa89a56745cba8c7296529d2fc39830 ${{ steps.paths.outputs.root }}${{ inputs.key }} True True  && contains(inputs.key, github.run_id)')"
  # Negative controls: a lookup that lets a missing key pass, and one that runs for a shared key.
  sed '/fail-on-cache-miss: true/d' "$CC" >"$BATS_TEST_TMPDIR/warns.yml"
  run hosted_save "$BATS_TEST_TMPDIR/warns.yml"
  assert_line --partial 'actions/cache/restore@0057852bfaa89a56745cba8c7296529d2fc39830 ${{ steps.paths.outputs.root }}${{ inputs.key }} True False'
  sed 's/ && contains(inputs.key, github.run_id)//' "$CC" >"$BATS_TEST_TMPDIR/shared.yml"
  run hosted_save "$BATS_TEST_TMPDIR/shared.yml"
  assert_line 'actions/cache/restore@0057852bfaa89a56745cba8c7296529d2fc39830 ${{ steps.paths.outputs.root }}${{ inputs.key }} True True every key'
}
