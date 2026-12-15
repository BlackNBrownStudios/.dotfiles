#!/usr/bin/env bats
# .github/workflows/tests.yml's FRONT_INPUTS (ar-8489): the paths the fleet fronts build from, which
# decide whether a fix's fail-before job gets the merge base's own fronts (queue-bin-base) or this run's.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# front_inputs <wf>: the weights jobs step's FRONT_INPUTS, then queue-bin's cache key inputs, each sorted on one line
front_inputs() {
  python3 -I - "$1" <<'PY'
import re, sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
inputs = next(s for s in jobs["weights"]["steps"] if s.get("id") == "jobs")["env"]["FRONT_INPUTS"]
key = next(s for s in jobs["queue-bin"]["steps"] if s.get("id") == "bin")["with"]["key"]
globs = re.findall(r"'([^']+)'", key.split("hashFiles(")[-1])
print(" ".join(sorted(inputs.split())))
print(" ".join(sorted(g.removesuffix("/**") for g in globs if not g.startswith("!"))))
PY
}

# outside_inputs <wf> <rust-inputs>: each path tests/rust-inputs.txt lists for the fronts' crates that
# FRONT_INPUTS does not cover, one a line. A glob covers a path at its own depth, as hashFiles reads it. That file is the one list of a crate's outside inputs
# (unit/pick_part3.bats holds it to the sources). A tests/ fixture, and project-name.sh (read only by
# project-map's project_for_path_matches_the_shell), reach a test alone, never the build.
outside_inputs() {
  python3 -I - "$1" "$2" <<'PY'
import fnmatch, sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
inputs = next(s for s in jobs["weights"]["steps"] if s.get("id") == "jobs")["env"]["FRONT_INPUTS"].split()
crates = (".local/src/agent-core", ".local/src/project-map", ".local/src/fleet")
out = set()
for line in open(sys.argv[2]):
    f = line.split()
    if len(f) < 2 or f[0] not in crates:
        continue
    p = f[1].rstrip("/")
    if p.startswith("tests/") or p == ".config/shared-hooks/project-name.sh" or any(p == i or p.startswith(i + "/") or (fnmatch.fnmatch(p, i) and p.count("/") == i.count("/")) for i in inputs):
        continue
    out.add(p)
print("\n".join(sorted(out)))
PY
}

@test "a fix touching what the fronts build from gets the base's own fronts, the same paths queue-bin's key reads (ar-8489)" {
  run front_inputs "$WF"
  assert_success
  [ "${#lines[@]}" -eq 2 ] && [ -n "${lines[0]}" ] || fail "want two lists: $output"
  [ "${lines[0]}" = "${lines[1]}" ] || fail "FRONT_INPUTS and the key differ: $output"
  # Negative control: a path the key reads and FRONT_INPUTS lacks is caught.
  sed "s# .local/src/project-map # #" "$WF" >"$BATS_TEST_TMPDIR/inputs.yml"
  run front_inputs "$BATS_TEST_TMPDIR/inputs.yml"
  [ "${lines[0]}" != "${lines[1]}" ] || fail "a dropped input went unseen: $output"
  # The confs' glob dropped from FRONT_INPUTS alone (the key quotes it) is caught too.
  sed 's# .config/agent-panel/[*].conf # #' "$WF" >"$BATS_TEST_TMPDIR/glob.yml"
  run front_inputs "$BATS_TEST_TMPDIR/glob.yml"
  [ "${lines[0]}" != "${lines[1]}" ] || fail "a dropped glob went unseen: $output"
}

@test "every outside path the fronts' crates build from is in FRONT_INPUTS (ar-8489)" {
  run outside_inputs "$WF" "$BATS_TEST_DIRNAME/../rust-inputs.txt"
  assert_success
  assert_output ''
  # Negative control: the confs' glob dropped from FRONT_INPUTS names each conf it covered.
  sed 's# .config/agent-panel/[*].conf # #' "$WF" >"$BATS_TEST_TMPDIR/inputs.yml"
  run outside_inputs "$BATS_TEST_TMPDIR/inputs.yml" "$BATS_TEST_DIRNAME/../rust-inputs.txt"
  assert_line '.config/agent-panel/edit-tools.conf'
  assert_line '.config/agent-panel/time-use.conf'
}
