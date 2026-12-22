#!/usr/bin/env bats
# .github/workflows/tests.yml's shared cargo cache: the notes-bin action restores it with the one key the
# rust job saves, and no --release build restores it, since it holds debug-profile artifacts (ar-9862).
# The cargo-cache action's registry inputs: unit/ci_gate.bats.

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

# saves <wf> <event> <green> <cache-hit> <every crate> <runner> <registry> [prune outcome]: whether the
# rust job's Prune cargo and Save cargo steps run there, read from their own `if:` ("True True" when both do).
saves() {
  python3 -I -c 'import re, sys, yaml
wf, event, green, hit, every, runner, registry, pruned = (sys.argv[1:] + ["success"])[:8]
v = {"github.event_name": event, "steps.cargo.outcome": "success", "steps.cargo.outputs.cache-hit": hit,
     "steps.crates.outputs.all": every, "runner.environment": runner, "vars.CI_REGISTRY": registry}
steps = {s.get("name"): s for s in yaml.safe_load(open(wf))["jobs"]["rust"]["steps"]}
def runs(cond):
    e = cond.strip().removeprefix("${{").removesuffix("}}").strip()
    e = re.sub(r"[a-z]+(?:\.[\w-]+)+", lambda m: repr(v[m[0]]), e)
    e = e.replace("!cancelled()", "True").replace("success()", str(green == "green")).replace("&&", " and ").replace("||", " or ")
    return bool(eval(e))
prune = runs(steps["Prune cargo"]["if"])
v["steps.prune.outcome"] = pruned if prune else "skipped"
print(prune, runs(steps["Save cargo"]["if"]))' "$@"
}

@test "the merge queue run that changes the cargo cache key saves the new cache, so the runs after it are warm (ar-11138)" {
  # Only main's three-hourly run saved it, so each key change left every pull request's rust job
  # compiling cold until then, and the gate past its budget (watch dotfiles-gate-budget).
  run saves "$WF" merge_group green false true self-hosted 10.0.0.1:5000
  assert_output 'True True'
  # Not a red run, a part of the crates (main would never replace it), a key already saved, a hosted
  # runner or no registry (its Actions cache is read by no other run).
  run saves "$WF" merge_group red false true self-hosted 10.0.0.1:5000
  assert_output 'False False'
  run saves "$WF" merge_group green false false self-hosted 10.0.0.1:5000
  assert_output 'False False'
  run saves "$WF" merge_group green true true self-hosted 10.0.0.1:5000
  assert_output 'False False'
  run saves "$WF" merge_group green false true github-hosted 10.0.0.1:5000
  assert_output 'False False'
  run saves "$WF" merge_group green false true self-hosted ''
  assert_output 'False False'
  # A failed prune leaves the cache whole: continue-on-error hides it in the queue, so the save reads its outcome.
  run saves "$WF" merge_group green false true self-hosted 10.0.0.1:5000 failure
  assert_output 'True False'
  run saves "$WF" schedule green false true self-hosted 10.0.0.1:5000 failure
  assert_output 'True False'
  # Main saves on a red too, whatever it picked; a pull request never does.
  run saves "$WF" schedule red false false github-hosted ''
  assert_output 'True True'
  run saves "$WF" pull_request green false true self-hosted 10.0.0.1:5000
  assert_output 'False False'
  # Neither step can fail or hold up the merge.
  run python3 -I -c 'import sys, yaml
for s in yaml.safe_load(open(sys.argv[1]))["jobs"]["rust"]["steps"]:
    if s.get("name") in ("Prune cargo", "Save cargo"): print(s.get("continue-on-error"), s.get("timeout-minutes"))' "$WF"
  assert_line --index 0 --partial "\${{ github.event_name == 'merge_group' }}"
  assert_line --index 1 "\${{ github.event_name == 'merge_group' }} \${{ github.event_name == 'merge_group' && 4 || 20 }}"
}

@test "a change to any file in the cargo cache key's prefix runs every crate, so its queue run can save the cache (ar-11138)" {
  local root="$BATS_TEST_DIRNAME/../.." all f n=0
  all=$(cd "$root" && tests/rust-crates.sh)
  while read -r f; do
    n=$((n + 1))
    PICK_CHANGED=$f run --separate-stderr "$root/tests/pick.sh" rust HEAD
    assert_success
    [ "$output" = "$all" ] || fail "$f is in the key's prefix, and a change to it picks: ${output:-no crate}"
  done < <(cargo_restore_keys "$WF" | grep -oE "'tests/[^']+'" | tr -d "'")
  [ "$n" -ge 3 ] || fail "read $n files from the restore-keys line"
}

@test "the rust job's crates step says whether the pick is every crate (ar-11138)" {
  local root="$BATS_TEST_DIRNAME/../.." all step="$BATS_TEST_TMPDIR/step.sh"
  all=$(cd "$root" && tests/rust-crates.sh)
  python3 -I -c 'import sys, yaml
print(next(s["run"] for s in yaml.safe_load(open(sys.argv[1]))["jobs"]["rust"]["steps"] if s.get("id") == "crates"))' "$WF" >"$step"
  picked() { : >"$BATS_TEST_TMPDIR/out" && (cd "$root" && CRATES=$1 RUNNER_TEMP=$BATS_TEST_TMPDIR GITHUB_OUTPUT=$BATS_TEST_TMPDIR/out bash -e "$step") && cat "$BATS_TEST_TMPDIR/out"; }
  run picked "$(sort -r <<<"$all")"
  assert_output 'all=true'
  run picked "$(sed 1d <<<"$all")"
  assert_output 'all=false'
}
