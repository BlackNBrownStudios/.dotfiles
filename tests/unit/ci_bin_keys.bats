#!/usr/bin/env bats
# .github/workflows/tests.yml's binary caches, the notes job's and queue-bin's: each key hashes every
# file outside its crates that the build reads, so a change to one cannot restore a stale binary
# (ar-8588). The crate list and the notes-bin action's copy of the key: unit/ci_gate.bats.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
}

# embed_misses <wf> <job> <crate>: each file that <crate> or a path dependency of it, at any depth,
# reads at build time and the job's binary key (its step with id bin) does not hash, one a line
# (ar-8588): a change to such a file would restore a stale binary. Read at build time is the literal
# path of an include_str! or include_bytes!, resolved from its source file as rustc does, or a
# literal "../" path in a build.rs naming a file, resolved from the crate (fleet's board-keys.sh). A
# path built by concat! or env! is not seen. A key pattern is a hashFiles glob; its last match wins.
embed_misses() {
  python3 -I - "$1" "$2" "$3" "$BATS_TEST_DIRNAME/../.." <<'PY'
import os, re, sys, yaml
wf, job, crate, root = sys.argv[1:]
steps = yaml.safe_load(open(wf))["jobs"][job]["steps"]
key = next(s["with"]["key"] for s in steps if s.get("id") == "bin")
def rx(p):
    g = re.escape(p).replace(r"\*\*", "\0").replace(r"\*", "[^/]*").replace("\0", ".*").replace(r"\?", "[^/]")
    return re.compile(g + r"\Z")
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
  run embed_misses "$WF" notes .local/src/notes-cli
  assert_success
  assert_output ''
  run embed_misses "$WF" queue-bin .local/src/fleet
  assert_success
  assert_output ''
  # Negative controls: an embedded conf dropped from the notes key, the target of a multi-line
  # include dropped from it, the agent-panel glob dropped from the front key, and the file fleet's
  # build.rs reads dropped from it.
  sed "/^  notes:\$/,/^  [a-z]/ s#, '.config/priority/priorities.json'##" "$WF" >"$BATS_TEST_TMPDIR/conf.yml"
  run embed_misses "$BATS_TEST_TMPDIR/conf.yml" notes .local/src/notes-cli
  assert_success
  assert_output '.config/priority/priorities.json'
  sed "/^  notes:\$/,/^  [a-z]/ s#, '.config/inbox-triage/rules/priority-reasons.tsv'##" "$WF" >"$BATS_TEST_TMPDIR/multi.yml"
  run embed_misses "$BATS_TEST_TMPDIR/multi.yml" notes .local/src/notes-cli
  assert_output '.config/inbox-triage/rules/priority-reasons.tsv'
  sed "/^  queue-bin:\$/,/^  [a-z]/ s#, '.config/agent-panel/\*.conf'##" "$WF" >"$BATS_TEST_TMPDIR/glob.yml"
  run embed_misses "$BATS_TEST_TMPDIR/glob.yml" queue-bin .local/src/fleet
  assert_output "$(printf '.config/agent-panel/%s\n' edit-tools.conf harness-prefixes.conf time-use.conf typed-prefixes.conf)"
  sed "/^  queue-bin:\$/,/^  [a-z]/ s#, '.local/lib/board-keys.sh'##" "$WF" >"$BATS_TEST_TMPDIR/build.yml"
  run embed_misses "$BATS_TEST_TMPDIR/build.yml" queue-bin .local/src/fleet
  assert_output '.local/lib/board-keys.sh'
}
