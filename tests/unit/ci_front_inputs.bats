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

# outside_includes <wf> <root>: each file a front's crates embed with include_str! that sits outside
# FRONT_INPUTS, one a line (test-only fixtures under a tests/ directory aside)
outside_includes() {
  python3 -I - "$1" "$2" <<'PY'
import os, re, sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
inputs = next(s for s in jobs["weights"]["steps"] if s.get("id") == "jobs")["env"]["FRONT_INPUTS"].split()
root = os.path.realpath(sys.argv[2])
out = set()
for crate in ("agent-core", "project-map", "fleet"):
    for d, _, fs in os.walk(os.path.join(root, ".local/src", crate, "src")):
        for f in fs:
            if not f.endswith(".rs"):
                continue
            for m in re.findall(r'include_str!\("([^"]+)"\)', open(os.path.join(d, f)).read()):
                p = os.path.relpath(os.path.normpath(os.path.join(d, m)), root)
                if "/tests/" in "/" + p or any(p == i or p.startswith(i + "/") for i in inputs):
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
}

@test "every file the fronts' crates embed is in FRONT_INPUTS (ar-8489)" {
  run outside_includes "$WF" "$BATS_TEST_DIRNAME/../.."
  assert_success
  assert_output ''
  # Negative control: an embedded conf dropped from FRONT_INPUTS is named.
  sed "s# .config/agent-panel/edit-tools.conf # #" "$WF" >"$BATS_TEST_TMPDIR/inputs.yml"
  run outside_includes "$BATS_TEST_TMPDIR/inputs.yml" "$BATS_TEST_DIRNAME/../.."
  assert_output '.config/agent-panel/edit-tools.conf'
}
