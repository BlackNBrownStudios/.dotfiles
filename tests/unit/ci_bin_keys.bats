#!/usr/bin/env bats
# CI's binary caches, the notes-bin action's (the notes-bin job builds the notes binary through it) and
# tests.yml's queue-bin-save job's: each key hashes every file outside its crates that the build reads, so a
# change to one cannot restore a stale binary (ar-8588); and the guards of the jobs that build them on the pool. The notes crate list: unit/ci_notes.bats.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# embed_misses <yml> <job> <crate> [fleet-bin.sh]: each file that <crate> or a path dependency of it,
# at any depth, reads at build time and the binary key (the step with id bin of job <job> in workflow
# <yml>, or of the composite action <yml>, where <job> is -) does not hash, one
# a line (ar-8588): a change to such a file would restore a stale binary. Read at build time is the
# literal path of an include_str! or include_bytes!, resolved from its source file as rustc does, or a
# literal "../" path in a build.rs naming a file, resolved from the crate (fleet's board-keys.sh). A
# path built by concat! or env! is not seen. A key pattern is a hashFiles glob; its last match wins.
# A key from the key step (queue-bin-save's) hashes fleet-bin.sh inputs instead: each covers itself and,
# as a folder, everything under it.
embed_misses() {
  local fb=${4:-$BATS_TEST_DIRNAME/../../.github/actions/fleet-bin/fleet-bin.sh}
  python3 -I - "$1" "$2" "$3" "$BATS_TEST_DIRNAME/../.." <<<"$(cd "$BATS_TEST_DIRNAME/../.." && "$fb" inputs)" 3<&0 <<'PY'
import os, re, sys, yaml
yml, job, crate, root = sys.argv[1:]
doc = yaml.safe_load(open(yml))
steps = doc["runs"]["steps"] if job == "-" else doc["jobs"][job]["steps"]
key = next(s["with"]["key"] for s in steps if s.get("id") == "bin")
def rx(p):
    g = re.escape(p).replace(r"\*\*", "\0").replace(r"\*", "[^/]*").replace("\0", ".*").replace(r"\?", "[^/]")
    return re.compile(g + r"\Z")
if key == "${{ steps.key.outputs.key }}":
    pats = [(False, re.compile(re.escape(p) + r"(/.*)?\Z")) for p in os.fdopen(3).read().split()]
else:
    pats = [(p.startswith("!"), rx(p.lstrip("!"))) for call in re.findall(r"hashFiles\(([^)]*)\)", key)
            for p in re.findall(r"'([^']*)'", call)]
crates, todo = [], [crate]
while todo:
    c = os.path.normpath(todo.pop())
    if c in crates:
        continue
    crates.append(c)
    text = re.sub(r"#.*", "", open(os.path.join(root, c, "Cargo.toml")).read())
    todo += [d for p in re.findall(r'path *= *"([^"]*)"', text)
             if os.path.isfile(os.path.join(root, d := os.path.join(c, p), "Cargo.toml"))]
embeds = set()
for c in crates:
    for d, subs, files in os.walk(os.path.join(root, c)):
        subs[:] = [s for s in subs if s != "target"]
        for f in (f for f in files if f.endswith(".rs")):
            for p in re.findall(r'include_(?:str|bytes)!\(\s*"([^"]*)"', open(os.path.join(d, f)).read()):
                embeds.add(os.path.relpath(os.path.normpath(os.path.join(d, p)), root))
    build = os.path.join(root, c, "build.rs")
    if os.path.isfile(build):
        for p in re.findall(r'"(\.\./[^"]*)"', open(build).read()):
            if os.path.isfile(f := os.path.normpath(os.path.join(root, c, p))):
                embeds.add(os.path.relpath(f, root))
for e in sorted(embeds):
    hashed = False
    for neg, r in pats:
        if r.match(e):
            hashed = not neg
    if not hashed:
        print(e)
PY
}

@test "the notes and front binary keys hash every file their crates read at build time" {
  local act=$BATS_TEST_DIRNAME/../../.github/actions/notes-bin/action.yml
  run embed_misses "$act" - .local/src/notes-cli
  assert_success
  assert_output ''
  run embed_misses "$WF" queue-bin-save .local/src/fleet
  assert_success
  assert_output ''
  # Negative controls: an embedded conf dropped from the notes key, the target of a multi-line
  # include dropped from it, the agent-panel confs dropped from fleet-bin.sh inputs (the front
  # key), and the file fleet's build.rs reads dropped from it.
  sed "s#, '.config/priority/priorities.json'##" "$act" >"$BATS_TEST_TMPDIR/conf.yml"
  run embed_misses "$BATS_TEST_TMPDIR/conf.yml" - .local/src/notes-cli
  assert_success
  assert_output '.config/priority/priorities.json'
  sed "s#, '.config/inbox-triage/rules/priority-reasons.tsv'##" "$act" >"$BATS_TEST_TMPDIR/multi.yml"
  run embed_misses "$BATS_TEST_TMPDIR/multi.yml" - .local/src/notes-cli
  assert_output '.config/inbox-triage/rules/priority-reasons.tsv'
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

# bin_guard_faults <wf>: what lets a pool pod's start and stop cut a binary job whose steps are all green
# (ar-11447): a build step with no 10-minute guard of its own, no such step found, or a job guard
# that is not that 10 plus the 13 minutes measured for the rest of the job (tests.yml, queue-bin-base).
# queue-bin runs hosted, with no pod to start or stop; unit/ci_tier_uploads.bats holds it there, and holds
# the two jobs' saves to their 2 minutes.
bin_guard_faults() {
  python3 -I - "$1" <<'PY'
import sys, yaml
jobs = yaml.safe_load(open(sys.argv[1]))["jobs"]
for n in ("queue-bin-base", "notes-bin"):
    found = [s for s in jobs[n]["steps"] if any(m in s.get("run", "") + s.get("uses", "") for m in ("cargo build", "actions/notes-bin"))]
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
  # Negative controls: the old job guard, and a build with no guard in either job.
  sed '/^  queue-bin-base:$/,/^  notes-bin:$/ s/^    timeout-minutes: 23$/    timeout-minutes: 10/' "$WF" >"$BATS_TEST_TMPDIR/job.yml"
  run bin_guard_faults "$BATS_TEST_TMPDIR/job.yml"
  assert_output "queue-bin-base: the job's timeout-minutes is 10, not 23"
  sed "/^      - name: Build the merge base's fronts\$/,/^        run:/ {/timeout-minutes/d}" "$WF" >"$BATS_TEST_TMPDIR/build.yml"
  run bin_guard_faults "$BATS_TEST_TMPDIR/build.yml"
  assert_output "queue-bin-base: the build step's timeout-minutes is None, not 10"
  sed '/^      - name: Restore or build the notes binary$/,/^        with:/ {/timeout-minutes/d}' "$WF" >"$BATS_TEST_TMPDIR/notes.yml"
  run bin_guard_faults "$BATS_TEST_TMPDIR/notes.yml"
  assert_output "notes-bin: the build step's timeout-minutes is None, not 10"
}
