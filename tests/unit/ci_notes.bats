#!/usr/bin/env bats
# .github/workflows/tests.yml's notes jobs: the notes-bin job builds the notes binary once through the
# notes-bin action, and the notes job's parts download it and run the bats cases that need it
# (ar-5836, ar-7074, ar-10283). The fail-before job builds it through the same action (ar-7956).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/notes-bin/action.yml"
}

# notes_faults <wf> <action>: what breaks the notes job's budget (ar-5836, ar-7074, ar-10283), one
# fault a line: its guard is not 21 minutes, its test steps' or the notes-bin job's is not 10, either does not wait for picks or
# skip on its pick, the picks job does not run the pick or name both idle when it picks nothing (the
# gate would read the skip as red), a pick step or a gate on one is left in the job, a part restores
# the cargo cache or builds notes (the notes-bin job builds once and the parts download its artifact),
# the parts do not wait on notes-bin or download its artifact, the action's restore or build or the
# job's save runs on a binary cache hit, the save's key is not the action's, or the binary key misses
# a crate the binary is built from (its path dependencies in Cargo.toml, at any depth).
notes_faults() {
  python3 -I - "$1" "$2" "$BATS_TEST_DIRNAME/../.." <<'PY'
import os, re, sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
action = yaml.safe_load(open(sys.argv[2]))
act = action["runs"]["steps"]
job, build, picks = jobs["notes"], jobs["notes-bin"], jobs["picks"]
root = sys.argv[3]
name = lambda s: s.get("name") or s.get("uses") or s.get("run")
for n, j, want in (("notes", job, 21), ("notes-bin", build, 10)):
    if j.get("timeout-minutes") != want:
        print(f"{n}: timeout-minutes is {j.get('timeout-minutes')}, not {want}")
    needs = j.get("needs", [])
    if "picks" not in ([needs] if isinstance(needs, str) else needs):
        print(f"{n}: does not need picks")
    if "needs.picks.outputs.notes == 'true'" not in str(j.get("if", "")):
        print(f"{n}: does not skip on its pick")
if "notes-bin" not in job.get("needs", []) or "needs.notes-bin.result == 'success'" not in str(job.get("if", "")):
    print("notes: does not wait on the notes-bin job's success")
pick = next((s for s in picks["steps"] if "tests/pick.sh notes" in s.get("run", "")), None)
if pick is None:
    print("picks does not run tests/pick.sh notes")
elif "idle+=(notes notes-bin)" not in pick["run"]:
    print("picks does not name notes and notes-bin idle when it picks nothing")
if "notes" not in picks.get("outputs", {}):
    print("picks has no notes output")
steps = job["steps"]
for s in steps:
    if "tests/pick.sh notes" in s.get("run", ""):
        print(f"{name(s)}: picks in the job, which the picks job does")
    if "steps.pick" in s.get("if", ""):
        print(f"{name(s)}: gated on a pick step the job no longer has")
    if s.get("uses") in ("./.github/actions/cargo-cache", "./.github/actions/notes-bin") or "cargo build" in s.get("run", ""):
        print(f"{name(s)}: a part builds notes, which the notes-bin job does once")
if not any(s.get("uses") == "./.github/actions/artifact-download" and s.get("with", {}).get("name") == "notes-bin" for s in steps):
    print("notes: does not download the notes-bin artifact")
for s in act:
    what = "the cargo restore" if s.get("uses") == "./.github/actions/cargo-cache" else "the build" if "cargo build" in s.get("run", "") else None
    if what and "steps.bin.outputs.cache-hit != 'true'" not in s.get("if", ""):
        print(f"notes-bin action: {what} runs on a binary cache hit")
if [s.get("id") for s in build["steps"] if s.get("uses") == "./.github/actions/notes-bin"] != ["bin"]:
    print("notes-bin: does not run the notes-bin action once, as step bin")
if action.get("outputs", {}).get("key", {}).get("value") != "${{ steps.bin.outputs.cache-primary-key }}":
    print("notes-bin action: its key output is not the restore's primary key")
for s in build["steps"]:
    if s.get("uses", "").startswith("actions/cache/save@"):
        if "steps.bin.outputs.cache-hit != 'true'" not in s.get("if", ""):
            print(f"notes-bin: {name(s)} runs on a binary cache hit")
        if s.get("with", {}).get("key") != "${{ steps.bin.outputs.key }}":
            print(f"notes-bin: {name(s)} saves under a key that is not the action's")
# Each test step runs on exactly one matrix part under its own guard, and each part runs one test step,
# so that guard bounds the part's tests and the job's bounds only the pod and the setup (ar-11427).
parts = job.get("strategy", {}).get("matrix", {}).get("part", [])
ran = []
for s in steps:
    if "test-files" not in s.get("run", ""):
        continue
    if s.get("timeout-minutes") != 10:
        print(f"{name(s)}: its timeout-minutes is {s.get('timeout-minutes')}, not 10")
    on = re.fullmatch(r"matrix\.part == '([^']*)'", s.get("if", ""))
    if not on:
        print(f"{name(s)}: runs on no matrix part (want if: matrix.part == '<part>' alone)")
    elif on[1] not in parts:
        print(f"{name(s)}: runs on part {on[1]}, which the matrix lacks")
    else:
        ran.append(on[1])
for p in parts:
    if ran.count(p) != 1:
        print(f"part {p}: runs {ran.count(p) or 'no'} test step{'s' * (ran.count(p) > 1)}")
key = next((s["with"]["key"] for s in act if s.get("id") == "bin"), "")
crates, todo = [], [".local/src/notes-cli"]
while todo:
    c = os.path.normpath(todo.pop())
    if c in crates:
        continue
    crates.append(c)
    text = re.sub(r"#.*", "", open(os.path.join(root, c, "Cargo.toml")).read())
    # A [[bin]] or [lib] path is a source file, not a crate: only a directory with a manifest is one.
    todo += [d for p in re.findall(r'path *= *"([^"]*)"', text)
             if os.path.isfile(os.path.join(root, d := os.path.join(c, p), "Cargo.toml"))]
for c in crates:
    if f"'{c}/**'" not in key:
        print(f"the notes binary key misses {c}")
PY
}

@test "the notes job runs only what the picks job picks for it, and only the notes-bin job builds the binary" {
  run notes_faults "$WF" "$ACT"
  assert_success
  assert_output ''
  # Negative controls: no skip on its pick (either job), a picks job that does not name them idle,
  # a step gated on the old in-job pick, a part that builds, a part that does not wait on or
  # download the binary, the build or the save run on a hit, a path dependency left out of the
  # key, a job guard with no room for the pod's start and stop, and a test step with no guard.
  sed "/^  notes:\$/,/^  [a-z]/ s/ && needs.picks.outputs.notes == 'true'//" "$WF" >"$BATS_TEST_TMPDIR/noskip.yml"
  run notes_faults "$BATS_TEST_TMPDIR/noskip.yml" "$ACT"
  assert_output 'notes: does not skip on its pick'
  sed "/^  notes-bin:\$/,/^  [a-z]/ s/ && needs.picks.outputs.notes == 'true'//" "$WF" >"$BATS_TEST_TMPDIR/binskip.yml"
  run notes_faults "$BATS_TEST_TMPDIR/binskip.yml" "$ACT"
  assert_output 'notes-bin: does not skip on its pick'
  sed 's/idle+=(notes notes-bin)/:/' "$WF" >"$BATS_TEST_TMPDIR/noidle.yml"
  run notes_faults "$BATS_TEST_TMPDIR/noidle.yml" "$ACT"
  assert_output 'picks does not name notes and notes-bin idle when it picks nothing'
  sed "/^      - name: Notes bats (triage)\$/{n;s/if: .*/if: steps.pick.outputs.run == 'true'/}" "$WF" >"$BATS_TEST_TMPDIR/oldgate.yml"
  run notes_faults "$BATS_TEST_TMPDIR/oldgate.yml" "$ACT"
  assert_output "$(printf '%s\n' 'Notes bats (triage): gated on a pick step the job no longer has' 'Notes bats (triage): runs on no matrix part (want if: matrix.part == '"'"'<part>'"'"' alone)' 'part triage: runs no test step')"
  sed "s/if: matrix.part == 'plan'\$/if: matrix.part == 'triage'/" "$WF" >"$BATS_TEST_TMPDIR/nopart.yml"
  run notes_faults "$BATS_TEST_TMPDIR/nopart.yml" "$ACT"
  assert_output "$(printf '%s\n' 'part triage: runs 2 test steps' 'part plan: runs no test step')"
  sed "/^      - name: Notes bats (plan)\$/{n;s/'plan'/'plna'/}" "$WF" >"$BATS_TEST_TMPDIR/badpart.yml"
  run notes_faults "$BATS_TEST_TMPDIR/badpart.yml" "$ACT"
  assert_output "$(printf '%s\n' 'Notes bats (plan): runs on part plna, which the matrix lacks' 'part plan: runs no test step')"
  sed '/^      - run: chmod +x .local\/src\/target\/debug\/notes$/a\      - run: cargo build --locked --manifest-path .local/src/notes-cli/Cargo.toml' "$WF" >"$BATS_TEST_TMPDIR/partbuild.yml"
  run notes_faults "$BATS_TEST_TMPDIR/partbuild.yml" "$ACT"
  assert_output 'cargo build --locked --manifest-path .local/src/notes-cli/Cargo.toml: a part builds notes, which the notes-bin job does once'
  sed 's/^    needs: \[image, picks, queue-bin, notes-bin\]$/    needs: [image, picks, queue-bin]/' "$WF" >"$BATS_TEST_TMPDIR/nowait.yml"
  run notes_faults "$BATS_TEST_TMPDIR/nowait.yml" "$ACT"
  assert_output "notes: does not wait on the notes-bin job's success"
  sed '/^  notes:$/,/^  [a-z]/ s/^          name: notes-bin$/          name: notes-bun/' "$WF" >"$BATS_TEST_TMPDIR/nodl.yml"
  run notes_faults "$BATS_TEST_TMPDIR/nodl.yml" "$ACT"
  assert_output 'notes: does not download the notes-bin artifact'
  sed "/^    - if: steps.bin.outputs.cache-hit != 'true'\$/{N;/shell: bash/s/steps.bin.outputs.cache-hit != 'true'/always()/}" "$ACT" >"$BATS_TEST_TMPDIR/hit.yml"
  run notes_faults "$WF" "$BATS_TEST_TMPDIR/hit.yml"
  assert_output 'notes-bin action: the build runs on a binary cache hit'
  sed "/^      - name: Save the notes binary\$/{n;s/steps.bin.outputs.cache-hit != 'true' && //}" "$WF" >"$BATS_TEST_TMPDIR/save.yml"
  run notes_faults "$BATS_TEST_TMPDIR/save.yml" "$ACT"
  assert_output 'notes-bin: Save the notes binary runs on a binary cache hit'
  sed "s#, '.local/src/project-map/\*\*'##" "$ACT" >"$BATS_TEST_TMPDIR/key.yml"
  run notes_faults "$WF" "$BATS_TEST_TMPDIR/key.yml"
  assert_output 'the notes binary key misses .local/src/project-map'
  sed '/^  notes:$/,/^  [a-z]/ s/^    timeout-minutes: 21$/    timeout-minutes: 10/' "$WF" >"$BATS_TEST_TMPDIR/guard.yml"
  run notes_faults "$BATS_TEST_TMPDIR/guard.yml" "$ACT"
  assert_output 'notes: timeout-minutes is 10, not 21'
  sed '/^      - name: Notes bats (plan)$/,/^        run:/ {/timeout-minutes/d}' "$WF" >"$BATS_TEST_TMPDIR/stepguard.yml"
  run notes_faults "$BATS_TEST_TMPDIR/stepguard.yml" "$ACT"
  assert_output 'Notes bats (plan): its timeout-minutes is None, not 10'
}

@test "the fail-before job builds the notes binary through the notes-bin action, and its flag and stage come from picks" {
  # The build runs only on a miss and in the rust stage; the job builds only for a flagged pull request,
  # and passes the binary to the run as a path inside the container.
  run python3 -I -c 'import sys, yaml
job = yaml.safe_load(open(sys.argv[1]))["jobs"]["fail-before"]
build = [s for s in job["steps"] if s.get("uses") == "./.github/actions/notes-bin"]
print(len(build), build[0]["if"] if build else "-")
run = [s for s in job["steps"] if "fail-before.sh" in s.get("run", "")][0]["run"]
print("NOTES_BIN=/work/.local/src/target/debug/notes" in run, job["timeout-minutes"])
act = yaml.safe_load(open(sys.argv[2]))["runs"]["steps"]
print([s["if"] for s in act if "cargo build" in s.get("run", "")][0])' "$WF" "$ACT"
  assert_output "$(printf '%s\n' "1 needs.picks.outputs.fail-before-notes == 'true'" 'True 10' "steps.bin.outputs.cache-hit != 'true'")"
}
