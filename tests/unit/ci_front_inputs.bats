#!/usr/bin/env bats
# What the fleet fronts build from (ar-8489, ar-9054): .github/actions/fleet-bin/fleet-bin.sh inputs is
# the one list. queue-bin keys its registry copy on it, and picks reads it to decide whether a fix's
# fail-before job gets the merge base's own fronts (queue-bin-base) or this run's.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  FB="$BATS_TEST_DIRNAME/../../.github/actions/fleet-bin/fleet-bin.sh"
}

# wiring <wf>: one line per way tests.yml fails to read the fronts' list from fleet-bin.sh
wiring() {
  python3 -I - "$1" <<'PY'
import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
pick = next(s for s in jobs["picks"]["steps"] if s.get("id") == "jobs")
if "FRONT_INPUTS" in pick.get("env", {}):
    print("picks keeps its own FRONT_INPUTS list")
if ".github/actions/fleet-bin/fleet-bin.sh inputs" not in pick["run"]:
    print("picks does not read fleet-bin.sh inputs")
steps = jobs["queue-bin"]["steps"]
key = next((s for s in steps if s.get("id") == "key"), {}).get("run", "")
for m in ("key", "fronts"):
    if f".github/actions/fleet-bin/fleet-bin.sh {m}" not in key:
        print(f"queue-bin's key step does not run fleet-bin.sh {m}")
cache = [s for s in steps if s.get("uses") == "./.github/actions/cargo-cache" and s.get("with", {}).get("name") == "fleet-bin"]
if [s.get("with", {}).get("mode", "restore") for s in cache] != ["restore", "save"]:
    print("queue-bin does not restore then save fleet-bin through cargo-cache")
for s in cache:
    w = s["with"]
    if w.get("key") != "${{ steps.key.outputs.key }}" or w.get("paths") != "${{ steps.key.outputs.paths }}":
        print(f"queue-bin's {w.get('mode', 'restore')} is not keyed by the key step: {w}")
PY
}

@test "picks and queue-bin read what the fronts build from off fleet-bin.sh, no copy (ar-8489, ar-9054)" {
  run wiring "$WF"
  assert_success
  assert_output ''
  # Negative controls: picks back on a list of its own, and the save keyed by hand.
  sed 's#\$(\.github/actions/fleet-bin/fleet-bin\.sh inputs)#".local/src/fleet"#' "$WF" >"$BATS_TEST_TMPDIR/pick.yml"
  run wiring "$BATS_TEST_TMPDIR/pick.yml"
  assert_output --partial 'picks does not read fleet-bin.sh inputs'
  awk '/name: Save the front binaries/ { s = 1 } s && /key: \$\{\{ steps.key.outputs.key \}\}/ { sub(/steps.key.outputs.key/, "github.sha"); s = 0 } 1' "$WF" >"$BATS_TEST_TMPDIR/save.yml"
  run wiring "$BATS_TEST_TMPDIR/save.yml"
  assert_output --partial "queue-bin's save is not keyed by the key step"
}

# outside_inputs <fleet-bin.sh> <rust-inputs>: each path tests/rust-inputs.txt lists for the fronts'
# crates that fleet-bin.sh inputs does not cover, one a line. An input covers itself and, as a folder,
# everything under it. That file is the one list of a crate's outside inputs (unit/pick_part3.bats
# holds it to the sources). A tests/ fixture, and project-name.sh (read only by project-map's
# project_for_path_matches_the_shell), reach a test alone, never the build.
outside_inputs() {
  python3 -I - "$2" <<<"$("$1" inputs)" 3<&0 <<'PY'
import os, sys
inputs = os.fdopen(3).read().split()
crates = (".local/src/agent-core", ".local/src/project-map", ".local/src/fleet")
out = set()
for line in open(sys.argv[1]):
    f = line.split()
    if len(f) < 2 or f[0] not in crates:
        continue
    p = f[1].rstrip("/")
    if p.startswith("tests/") or p == ".config/shared-hooks/project-name.sh" or any(p == i or p.startswith(i + "/") for i in inputs):
        continue
    out.add(p)
print("\n".join(sorted(out)))
PY
}

@test "every outside path the fronts' crates build from is in fleet-bin.sh inputs (ar-8489)" {
  run outside_inputs "$FB" "$BATS_TEST_DIRNAME/../rust-inputs.txt"
  assert_success
  assert_output ''
  # Negative control: the confs' folder dropped from the list names each conf it covered.
  sed 's# \.config/agent-panel # #' "$FB" >"$BATS_TEST_TMPDIR/fleet-bin.sh"
  chmod +x "$BATS_TEST_TMPDIR/fleet-bin.sh"
  run outside_inputs "$BATS_TEST_TMPDIR/fleet-bin.sh" "$BATS_TEST_DIRNAME/../rust-inputs.txt"
  assert_line '.config/agent-panel/edit-tools.conf'
  assert_line '.config/agent-panel/time-use.conf'
}

# fronts_named <wf> <action> <fleet-bin.sh>: queue-bin's uploaded binaries (fleet-bin.sh fronts, by
# its key step's output), queue-bin-base's uploaded and --version-checked ones, the action's chmod list
# and fleet-bin.sh fronts, each sorted on one line
fronts_named() {
  python3 -I - "$1" "$2" <<<"$("$3" fronts)" 3<&0 <<'PY'
import os, re, sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
fronts = sorted(p.rsplit("/", 1)[-1] for p in os.fdopen(3).read().split())
def up(job):
    s = next(s for s in jobs[job]["steps"] if str(s.get("uses", "")).startswith("actions/upload-artifact"))
    if s["with"]["path"].strip() == "${{ steps.key.outputs.paths }}":
        return fronts
    return sorted(l.strip().rsplit("/", 1)[-1] for l in s["with"]["path"].splitlines() if l.strip())
loop = next(s for s in jobs["queue-bin-base"]["steps"] if s.get("id") == "match")["run"]
checked = sorted(re.search(r"for b in ([^;]+); do", loop).group(1).split())
chmod = next(s for s in yaml.safe_load(open(sys.argv[2]))["runs"]["steps"] if "chmod" in s.get("run", ""))["run"]
print(" ".join(up("queue-bin")))
print(" ".join(up("queue-bin-base")))
print(" ".join(checked))
print(" ".join(sorted(re.findall(r'"\$DIR/([^"]+)"', chmod))))
print(" ".join(fronts))
PY
}

@test "queue-bin, queue-bin-base, the action's chmod and fleet-bin.sh name the same fronts (ar-9635)" {
  run fronts_named "$WF" "$BATS_TEST_DIRNAME/../../.github/actions/queue-bin/action.yml" "$FB"
  assert_success
  [ "${#lines[@]}" -eq 5 ] || fail "want five lists: $output"
  [ "${lines[0]}" = "${lines[1]}" ] || fail "queue-bin-base uploads other fronts than queue-bin: $output"
  [ "${lines[0]}" = "${lines[2]}" ] || fail "queue-bin-base checks other fronts than queue-bin uploads: $output"
  [ "${lines[0]}" = "${lines[3]}" ] || fail "the action's chmod names other fronts than queue-bin uploads: $output"
  [ "${lines[0]}" = "${lines[4]}" ] || fail "fleet-bin.sh fronts (the registry copy) names other fronts than queue-bin uploads: $output"
  # Negative controls: a front dropped from the base's upload, and one from fleet-bin.sh, are seen.
  sed 's#^ *base/.local/src/fleet/target/release/fleet-forge$##' "$WF" >"$BATS_TEST_TMPDIR/drop.yml"
  run fronts_named "$BATS_TEST_TMPDIR/drop.yml" "$BATS_TEST_DIRNAME/../../.github/actions/queue-bin/action.yml" "$FB"
  [ "${lines[0]}" != "${lines[1]}" ] || fail "a dropped front went unseen: $output"
  sed 's# fleet-forge\([ ;]\)#\1#' "$FB" >"$BATS_TEST_TMPDIR/fleet-bin.sh"
  chmod +x "$BATS_TEST_TMPDIR/fleet-bin.sh"
  run fronts_named "$WF" "$BATS_TEST_DIRNAME/../../.github/actions/queue-bin/action.yml" "$BATS_TEST_TMPDIR/fleet-bin.sh"
  [ "${lines[0]}" != "${lines[1]}" ] || fail "a front dropped from fleet-bin.sh went unseen: $output"
}
