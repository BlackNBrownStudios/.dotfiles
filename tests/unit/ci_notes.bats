#!/usr/bin/env bats
# .github/workflows/tests.yml's notes jobs: the notes-bin job builds the notes binary once through the
# notes-bin action, and the notes job's parts download it and run the bats cases that need it
# (ar-5836, ar-7074, ar-10283). The fail-before job builds it through the same action (ar-7956).
# Every bats file that needs the binary is named by a step that passes it (ar-3030, ar-11168).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  ACT="$BATS_TEST_DIRNAME/../../.github/actions/notes-bin/action.yml"
}

# notes_faults <wf> <action>: what breaks the notes job's budget (ar-5836, ar-7074, ar-10283), one
# fault a line: its guard or the notes-bin job's is not 10 minutes, either does not wait for picks or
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
for n, j in (("notes", job), ("notes-bin", build)):
    if j.get("timeout-minutes") != 10:
        print(f"{n}: timeout-minutes is {j.get('timeout-minutes')}, not 10")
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
# Each test step runs on exactly one matrix part, and each part runs a test step.
parts = job.get("strategy", {}).get("matrix", {}).get("part", [])
ran = set()
for s in steps:
    if "test-files" not in s.get("run", ""):
        continue
    on = re.fullmatch(r"matrix\.part == '([^']*)'", s.get("if", ""))
    if not on:
        print(f"{name(s)}: runs on no matrix part (want if: matrix.part == '<part>' alone)")
    elif on[1] not in parts:
        print(f"{name(s)}: runs on part {on[1]}, which the matrix lacks")
    else:
        ran.add(on[1])
for p in parts:
    if p not in ran:
        print(f"part {p}: runs no test step")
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
  # key, and a raised guard.
  sed "/^  notes:\$/,/^  [a-z]/ s/ && needs.picks.outputs.notes == 'true'//" "$WF" >"$BATS_TEST_TMPDIR/noskip.yml"
  run notes_faults "$BATS_TEST_TMPDIR/noskip.yml" "$ACT"
  assert_output 'notes: does not skip on its pick'
  sed "/^  notes-bin:\$/,/^  [a-z]/ s/ && needs.picks.outputs.notes == 'true'//" "$WF" >"$BATS_TEST_TMPDIR/binskip.yml"
  run notes_faults "$BATS_TEST_TMPDIR/binskip.yml" "$ACT"
  assert_output 'notes-bin: does not skip on its pick'
  sed 's/idle+=(notes notes-bin)/:/' "$WF" >"$BATS_TEST_TMPDIR/noidle.yml"
  run notes_faults "$BATS_TEST_TMPDIR/noidle.yml" "$ACT"
  assert_output 'picks does not name notes and notes-bin idle when it picks nothing'
  sed "/^      - name: Brief backfill, on the real notes\$/{n;s/if: .*/if: steps.pick.outputs.run == 'true'/}" "$WF" >"$BATS_TEST_TMPDIR/oldgate.yml"
  run notes_faults "$BATS_TEST_TMPDIR/oldgate.yml" "$ACT"
  assert_output "$(printf '%s\n' 'Brief backfill, on the real notes: gated on a pick step the job no longer has' 'Brief backfill, on the real notes: runs on no matrix part (want if: matrix.part == '"'"'<part>'"'"' alone)')"
  sed "s/if: matrix.part == 'plan'\$/if: matrix.part == 'triage'/" "$WF" >"$BATS_TEST_TMPDIR/nopart.yml"
  run notes_faults "$BATS_TEST_TMPDIR/nopart.yml" "$ACT"
  assert_output 'part plan: runs no test step'
  sed "/^      - name: Board to queue join, on the real notes\$/{n;s/'plan'/'plna'/}" "$WF" >"$BATS_TEST_TMPDIR/badpart.yml"
  run notes_faults "$BATS_TEST_TMPDIR/badpart.yml" "$ACT"
  assert_output 'Board to queue join, on the real notes: runs on part plna, which the matrix lacks'
  sed '/^      - run: chmod +x .local\/src\/notes-cli\/target\/debug\/notes$/a\      - run: cargo build --locked --manifest-path .local/src/notes-cli/Cargo.toml' "$WF" >"$BATS_TEST_TMPDIR/partbuild.yml"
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
  sed '/^  notes:$/,/^  [a-z]/ s/^    timeout-minutes: 10$/    timeout-minutes: 15/' "$WF" >"$BATS_TEST_TMPDIR/guard.yml"
  run notes_faults "$BATS_TEST_TMPDIR/guard.yml" "$ACT"
  assert_output 'notes: timeout-minutes is 15, not 10'
}

@test "the fail-before job builds the notes binary through the notes-bin action, and its flag and stage come from picks" {
  # The build runs only on a miss and in the rust stage; the job builds only for a flagged pull request,
  # and passes the binary to the run as a path inside the container.
  run python3 -I -c 'import sys, yaml
job = yaml.safe_load(open(sys.argv[1]))["jobs"]["fail-before"]
build = [s for s in job["steps"] if s.get("uses") == "./.github/actions/notes-bin"]
print(len(build), build[0]["if"] if build else "-")
run = [s for s in job["steps"] if "fail-before.sh" in s.get("run", "")][0]["run"]
print("NOTES_BIN=/work/.local/src/notes-cli/target/debug/notes" in run, job["timeout-minutes"])
act = yaml.safe_load(open(sys.argv[2]))["runs"]["steps"]
print([s["if"] for s in act if "cargo build" in s.get("run", "")][0])' "$WF" "$ACT"
  assert_output "$(printf '%s\n' "1 needs.picks.outputs.fail-before-notes == 'true'" 'True 10' "steps.bin.outputs.cache-hit != 'true'")"
}

# notes_bin_files <tests dir>: the bats files with a case that skips without NOTES_BIN (the real notes
# binary), relative to <tests dir>. The guard is in the file or in a helper it loads, itself or through
# another helper: a guarded setup, or a guard outside any function, counts for every file that loads it
# (inbox_triage/common.bash), another guarded function only for the files that call it
# (agent_land/common.bash's real_notes_board). A function that calls a guarded one is guarded too.
# The guard is matched at a line's start, as the picks job matches it: a fixture that prints the guard
# (fail_before.bats) is not a case.
notes_bin_files() {
  python3 -I - "$1" <<'PY'
import glob, os, re, sys
GUARD = re.compile(r'^ *\[ -n "\$\{NOTES_BIN:-\}" \] \|\| skip "NOTES_BIN', re.M)
LOAD = re.compile(r'''^ *load +['"]?([\w./-]+)''', re.M)
code = lambda text: re.sub(r"^\s*#.*", "", text, flags=re.M)

def helpers(here, text, seen):
    """The helpers a file loads, and the ones those load: a load is relative to the test's directory."""
    for h in LOAD.findall(text):
        h = os.path.normpath(os.path.join(here, h))
        for path in (h, h + ".bash"):
            if os.path.isfile(path) and path not in seen:
                seen.append(path)
                helpers(here, open(path).read(), seen)
    return seen

def functions(paths, out):
    """Each function's lines, by name; "" is what sits outside any function."""
    for path in paths:
        fn = ""
        for line in open(path):
            m = re.match(r"([\w-]+) *\(\)", line)
            fn = m[1] if m else fn
            out[fn] = out.get(fn, "") + (line[m.end():] if m else line)
            if fn and (line.startswith("}") or m and line.rstrip().endswith("}")):
                fn = ""
    return out

def names_one(text, names):
    return any(re.search(rf"(?<![\w-]){re.escape(n)}(?![\w-])", code(text)) for n in names if n)

os.chdir(sys.argv[1])
for f in sorted(glob.glob("*/*.bats") + glob.glob("*/*/*.bats")):
    text = open(f).read()
    fns = functions(helpers(os.path.dirname(f), text, []), {})
    names = {n for n, body in fns.items() if GUARD.search(body)}
    while more := {n for n, body in fns.items() if n not in names and names_one(body, names)}:
        names |= more
    if GUARD.search(text) or names & {"", "setup", "setup_file"} or names_one(text, names):
        print(f)
PY
}

# notes_bin_unlisted <wf> <tests dir>: the notes_bin_files that no NOTES_BIN step of <wf> names in its
# FILES. The fast tier skips their cases, so an unlisted one runs nowhere: agent_queue_story_row.bats's
# end to end case never ran in CI (ar-3030), nor did three inbox_triage files whose guard is in the
# common.bash they load (ar-11168). It checks files, not cases: a new NOTES_BIN case its step's --filter
# drops still runs nowhere, so name it to match that filter.
notes_bin_unlisted() {
  local need
  need=$(notes_bin_files "$2") || return 1
  [ -n "$need" ] || { echo "no file needs NOTES_BIN: the guard line changed"; return 1; }
  LC_ALL=C comm -23 <(LC_ALL=C sort <<<"$need") \
    <(grep -oE '^ *run: .*NOTES_BIN=[^ ]+ FILES="[^"]+"' "$1" | sed -E 's/.*FILES="//; s/"$//' | tr ' ' '\n' | LC_ALL=C sort -u)
}

@test "every bats file with a case that needs the real notes is run by a NOTES_BIN step" {
  run notes_bin_unlisted "$WF" "$BATS_TEST_DIRNAME/.."
  assert_success
  assert_output ''
  # Negative controls: a NOTES_BIN file dropped from its step is named, with the guard in the file or
  # in the helper it loads.
  sed 's# integ/agent_queue/agent_queue_story_row.bats##; s# integ/inbox_triage/inbox_triage_vague.bats##' "$WF" >"$BATS_TEST_TMPDIR/drop.yml"
  run notes_bin_unlisted "$BATS_TEST_TMPDIR/drop.yml" "$BATS_TEST_DIRNAME/.."
  assert_output "$(printf '%s\n' integ/agent_queue/agent_queue_story_row.bats integ/inbox_triage/inbox_triage_vague.bats)"
}

@test "a file needs the real notes when it has the guard, loads a guarded setup or calls a guarded helper" {
  local t=$BATS_TEST_TMPDIR/tests guard='  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"'
  mkdir -p "$t/integ/h" "$t/unit/g"
  printf 'setup() {\n%s\n}\n' "$guard" | tee "$t/integ/own.bats" >"$t/integ/h/common.bash"
  printf "load 'common'\n" >"$t/integ/h/via.bats"
  printf 'setup() {\n  load "h/common.bash"\n}\n' >"$t/integ/rel.bats"
  printf 'setup() {\n  :\n}\nreal_board() {\n%s\n}\nother() { :; }\n' "$guard" >"$t/unit/g/common.bash"
  printf 'load common\n@test "a" {\n  real_board\n}\n' >"$t/unit/g/calls.bats"
  # The guard one step further off: a setup that calls a guarded function, a helper that loads the guarded one.
  mkdir -p "$t/integ/far"
  printf 'real() {\n%s\n}\nsetup() { real; }\n' "$guard" >"$t/integ/far/common.bash"
  printf "load 'common'\n" | tee "$t/integ/far/calls.bats" >"$t/integ/far/main.bash"
  printf "load 'main'\n" >"$t/integ/far/chain.bats"
  # Not one: the helper is loaded and its guarded function only named in a comment, or the guard only quoted.
  printf 'load common\n# real_board is for calls.bats\n@test "a" {\n  other\n}\n' >"$t/unit/g/loads.bats"
  printf "printf '%%s' '%s'\n" "$guard" >"$t/unit/quotes.bats"
  run notes_bin_files "$t"
  assert_success
  assert_output "$(printf '%s\n' integ/far/calls.bats integ/far/chain.bats integ/h/via.bats integ/own.bats integ/rel.bats unit/g/calls.bats)"
}
