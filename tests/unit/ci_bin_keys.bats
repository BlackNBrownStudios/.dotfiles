#!/usr/bin/env bats
# CI's binary cache, tests.yml's queue-bin-save job's: its key hashes every file outside its crates that the
# build reads, so a change to one cannot restore a stale binary (ar-8588); and the guard of the job that
# builds on the pool. The notes CLI's copy has a key of its own (FLEET_BIN_SET=notes).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/crate_embeds'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# embed_misses <yml> <job> <crate> [fleet-bin.sh]: each file <crate> reads at build time (crate_embeds) that the
# binary key of job <job> in workflow <yml> does not hash, one a line (ar-8588): a change to such a file would
# restore a stale binary. The key is the key step's (queue-bin-save's), which hashes fleet-bin.sh inputs: each
# covers itself and, as a folder, everything under it.
embed_misses() {
  local fb=${4:-$BATS_TEST_DIRNAME/../../.github/actions/fleet-bin/fleet-bin.sh}
  python3 -I - "$1" "$2" 3< <(cd "$BATS_TEST_DIRNAME/../.." && "$fb" inputs) 4< <(crate_embeds "$3") <<'PY'
import os, re, sys, yaml
yml, job = sys.argv[1:]
steps = yaml.safe_load(open(yml))["jobs"][job]["steps"]
key = next(s["with"]["key"] for s in steps if s.get("id") == "bin")
if key != "${{ steps.key.outputs.key }}":
    sys.exit(f"{job}: the bin step's key is {key}, not the key step's")
pats = [re.compile(re.escape(p) + r"(/.*)?\Z") for p in os.fdopen(3).read().split()]
for e in os.fdopen(4).read().split():
    if not any(r.match(e) for r in pats):
        print(e)
PY
}

@test "the front binary key hashes every file its crates read at build time" {
  run embed_misses "$WF" queue-bin-save .local/src/fleet
  assert_success
  assert_output ''
  # Negative controls: the agent-panel folder dropped from fleet-bin.sh inputs (the front key), and
  # the file fleet's build.rs reads dropped from it.
  # fleet-bin.sh derives its list, so a dropped input is its output with those lines filtered out.
  local fb=$BATS_TEST_DIRNAME/../../.github/actions/fleet-bin/fleet-bin.sh
  printf '#!/bin/sh\n"%s" "$@" | grep -v "^\\.config/agent-panel/"\n' "$fb" >"$BATS_TEST_TMPDIR/panel.sh"
  printf '#!/bin/sh\n"%s" "$@" | grep -vx "\\.local/lib/board-keys\\.sh"\n' "$fb" >"$BATS_TEST_TMPDIR/build.sh"
  chmod +x "$BATS_TEST_TMPDIR/panel.sh" "$BATS_TEST_TMPDIR/build.sh"
  run embed_misses "$WF" queue-bin-save .local/src/fleet "$BATS_TEST_TMPDIR/panel.sh"
  assert_output "$(printf '.config/agent-panel/%s\n' edit-tools.conf harness-prefixes.conf time-use.conf typed-prefixes.conf)"
  run embed_misses "$WF" queue-bin-save .local/src/fleet "$BATS_TEST_TMPDIR/build.sh"
  assert_output '.local/lib/board-keys.sh'
}

@test "the notes key hashes every file its crates read at build time (ar-13176)" {
  local c
  for c in .local/src/notes-cli .local/src/fleet; do
    FLEET_BIN_SET=notes run embed_misses "$WF" queue-bin-save "$c"
    assert_success
    assert_output ''
  done
  # Negative control: the fronts' key misses what notes alone reads.
  run embed_misses "$WF" queue-bin-save .local/src/notes-cli
  refute_output ''
}

# bin_guard_faults <wf>: what lets a pool pod's start and stop cut the binary job whose steps are all green
# (ar-11447): a build step with no 10-minute guard of its own, no such step found, or a job guard
# that is not that 10 plus the 13 minutes measured for the rest of the job (tests.yml, queue-bin-base).
# queue-bin runs hosted, with no pod to start or stop; unit/ci_tier_uploads.bats holds it there, and holds
# its save to its 2 minutes.
bin_guard_faults() {
  python3 -I - "$1" <<'PY'
import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
for n in ("queue-bin-base",):
    found = [s for s in jobs[n]["steps"] if "cargo build" in s.get("run", "")]
    if len(found) != 1:
        print(f"{n}: {len(found)} build steps, not 1")
    for s in found:
        if s.get("timeout-minutes") != 10:
            print(f"{n}: the build step's timeout-minutes is {s.get('timeout-minutes')}, not 10")
    if jobs[n].get("timeout-minutes") != 23:
        print(f"{n}: the job's timeout-minutes is {jobs[n].get('timeout-minutes')}, not 23")
PY
}

@test "a pool binary job guards its build step, and its own guard leaves room for the pod's start and stop (ar-11447)" {
  run bin_guard_faults "$WF"
  assert_success
  assert_output ''
  # Negative controls: the old job guard, and a build with no guard.
  sed '/^  queue-bin-base:$/,/^  skills:$/ s/^    timeout-minutes: 23$/    timeout-minutes: 10/' "$WF" >"$BATS_TEST_TMPDIR/job.yml"
  run bin_guard_faults "$BATS_TEST_TMPDIR/job.yml"
  assert_output "queue-bin-base: the job's timeout-minutes is 10, not 23"
  sed "/^      - name: Build the merge base's fronts\$/,/^        run:/ {/timeout-minutes/d}" "$WF" >"$BATS_TEST_TMPDIR/build.yml"
  run bin_guard_faults "$BATS_TEST_TMPDIR/build.yml"
  assert_output "queue-bin-base: the build step's timeout-minutes is None, not 10"
}
