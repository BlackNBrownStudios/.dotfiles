#!/usr/bin/env bats
# A part of pick.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 153 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0
load 'pick'


@test "a shard.sh change picks the tests that name it, not the whole tier; ui and notes keep the whole tier" {
  PICK_CHANGED=tests/shard.sh run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  assert_line unit/shard.bats
  [ "${#lines[@]}" -lt "$(wc -l <<<"$ALL_UNIT")" ]
  [[ "$stderr" == *"unit: picked ${#lines[@]} of "* ]]
  PICK_CHANGED=tests/shard.sh run --separate-stderr "$SUBJECT" ui HEAD
  [[ "$stderr" == *"full: the change touches the test harness"* ]]
}


# The real read of the diff and of tests.yml, with no seam: a fixture repo whose workflow has three
# jobs, one of them the gate's.
@test "tests.yml: the committed diff decides, and a change list without its diff runs the whole tier" {
  local fix="$BATS_TEST_TMPDIR/repo" wf
  mkdir -p "$fix/tests/unit" "$fix/.local/lib" "$fix/.github/workflows"
  cp "$SUBJECT" "$fix/tests/pick.sh"
  cp "$BATS_TEST_DIRNAME/../../.local/lib/test-pick.sh" "$BATS_TEST_DIRNAME/../../.local/lib/uncomment.sh" "$fix/.local/lib/"
  : >"$fix/tests/broad.txt"
  printf '@test "a" {\n  run tests.yml\n}\n' >"$fix/tests/unit/a.bats"
  printf '@test "b" {\n  run nothing\n}\n' >"$fix/tests/unit/b.bats"
  wf="$fix/.github/workflows/tests.yml"
  printf 'name: t\non: [push]\njobs:\n  fast: # the gate\n    steps:\n      - run: one\n  rust:\n    steps:\n      - run: two\n' >"$wf"
  git -C "$fix" init -q -b main
  git -C "$fix" add -A
  git -C "$fix" -c user.name=t -c user.email=t@t commit -qm base
  sed -i 's/run: two/run: two2/' "$wf"
  git -C "$fix" -c user.name=t -c user.email=t@t commit -qam rust
  run --separate-stderr "$fix/tests/pick.sh" unit HEAD~1
  assert_success
  assert_output unit/a.bats
  # The negative control: the same edit in the job after a key with a trailing comment is the gate's.
  sed -i 's/run: one/run: one2/' "$wf"
  git -C "$fix" -c user.name=t -c user.email=t@t commit -qam fast
  run --separate-stderr "$fix/tests/pick.sh" unit HEAD~1
  [ "${#lines[@]}" -eq 2 ]
  [[ "$stderr" == *"full: the change touches the jobs that run the fast tier"* ]]
  # A list given by PICK_CHANGED (the Makefile's local gate) has no diff to read.
  sed -i 's/run: two2/run: two3/' "$wf"
  git -C "$fix" -c user.name=t -c user.email=t@t commit -qam rust2
  PICK_CHANGED=.github/workflows/tests.yml run --separate-stderr "$fix/tests/pick.sh" unit HEAD~1
  [ "${#lines[@]}" -eq 2 ]
  [[ "$stderr" == *"full: the change touches the jobs that run the fast tier"* ]]
}


# A moved file's old path must reach the picker: the diff runs without rename detection (ar-5655).
@test "a pull request's change list is read with rename detection off" {
  # The diff is stubbed; every other git call (the picker's ls-files and grep) is the real git.
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/bin/sh\nif [ "$1 $3" = "-C diff" ]; then printf "%%s\\n" "$*" >>%q/git_args; echo .local/bin/fleet-dispatch; else exec %q "$@"; fi\n' \
    "$BATS_TEST_TMPDIR" "$(command -v git)" >"$BATS_TEST_TMPDIR/bin/git"
  chmod +x "$BATS_TEST_TMPDIR/bin/git"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  assert_line unit/fleet_dispatch/fleet_dispatch_candidates.bats
  run grep -c -- ' diff --no-renames --name-only HEAD HEAD$' "$BATS_TEST_TMPDIR/git_args"
  assert_output 1
}


@test "rust: main runs every crate; a pull request runs the crates it touches and their path dependents" {
  local all n
  all=$(cd "$BATS_TEST_DIRNAME/../.." && tests/rust-crates.sh)
  n=$(wc -l <<<"$all")
  run --separate-stderr "$SUBJECT" rust
  assert_success
  [ "$output" = "$all" ]
  [[ "$stderr" == *"rust: all $n crates (full: not a pull request)"* ]]
  # agent-panel, hub-core, agent-web, notes-cli and timebox (timebox-cli, feature cli) name agent-core by path, hub-tui names hub-core: two levels.
  PICK_CHANGED=.local/src/agent-core/src/lib.rs run --separate-stderr "$SUBJECT" rust HEAD
  assert_success
  assert_line .local/src/agent-core
  assert_line .local/src/agent-panel
  assert_line .local/src/hub-core
  assert_line .local/src/hub-tui
  assert_line .local/src/agent-web
  assert_line .local/src/notes-cli
  assert_line .local/src/timebox
  [[ "$stderr" == *"rust: picked ${#lines[@]} of $n crates for 1 changed"* ]]
  PICK_CHANGED=.local/src/timebox/crates/timebox-core/src/lib.rs run --separate-stderr "$SUBJECT" rust HEAD
  [ "$output" = .local/src/timebox ]
  PICK_CHANGED=.local/src/web-kit/shell.css run --separate-stderr "$SUBJECT" rust HEAD
  [ "$output" = .local/src/agent-web ]
  # hub-core's reading test scans agent-web and hub-tui sources by a join("..") the
  # rust-inputs guard cannot see: #2981 changed releases.js, ran agent-web only, and went red
  # on main in hub-core (ar-4309).
  PICK_CHANGED=.local/src/agent-web/static/releases.js run --separate-stderr "$SUBJECT" rust HEAD
  assert_line .local/src/hub-core
  PICK_CHANGED=.local/src/hub-tui/src/main.rs run --separate-stderr "$SUBJECT" rust HEAD
  assert_line .local/src/hub-core
  PICK_CHANGED=$'.local/bin/agent-land\ntests/helpers/sandbox.bash' run --separate-stderr "$SUBJECT" rust HEAD
  assert_success
  [ -z "$output" ]
  [[ "$stderr" == *"rust: picked 0 of $n crates for 2 changed"* ]]
}


@test "rust: a change to the rust gate runs every crate" {
  local c all
  all=$(cd "$BATS_TEST_DIRNAME/../.." && tests/rust-crates.sh)
  for c in tests/rust.sh tests/rust-crates.sh tests/rust-inputs.txt tests/rust-toolchain tests/pick.sh tests/Makefile .github/workflows/tests.yml \
    .github/actions/cargo-cache/action.yml .github/actions/cargo-cache/cargo-cache.sh .github/actions/notes-bin/action.yml; do
    PICK_CHANGED=$c run --separate-stderr "$SUBJECT" rust HEAD
    assert_success
    [ "$output" = "$all" ]
    [[ "$stderr" == *"(full: the change touches the rust gate)"* ]]
  done
}


# A path a crate source names outside its own directory: include_str!/include_bytes! resolve
# from the source file, a CARGO_MANIFEST_DIR path from the crate. A literal that lands on the
# repo root (a test that then names files under it) is listed by hand and skipped here.
@test "rust-inputs.txt lists every outside path a crate source names, and each entry exists" {
  local root c f line lit base path cov p missing=""
  root=$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)
  while read -r c p; do
    [ -e "$root/$p" ] || missing+=" stale:$c:$p"
  done < <(grep -v '^#' "$BATS_TEST_DIRNAME/../rust-inputs.txt" | grep .)
  for c in $(cd "$root" && tests/rust-crates.sh); do
    while IFS=: read -r f _ line; do
      while read -r lit; do
        lit=${lit//\"/}
        if [[ "$line" == *include_str!* || "$line" == *include_bytes!* ]]; then
          base=$(dirname "$root/$f")
        elif [[ "$lit" == /* || "$line" == *CARGO_MANIFEST_DIR* ]]; then
          base=$root/$c
        else
          continue
        fi
        path=$(realpath -m "$base/${lit#/}")
        [[ "$path/" == "$root/$c/"* || "$path" == "$root" ]] && continue
        cov=0
        while read -r p; do
          [[ "${path#"$root"/}/" == "$p"* ]] && cov=1
        done < <(sed -n "s#^${c}[[:space:]]\{1,\}\([^[:space:]]*\).*#\1#p" "$BATS_TEST_DIRNAME/../rust-inputs.txt")
        [ "$cov" = 1 ] || missing+=" $f:${path#"$root"/}"
      done < <(grep -oE '"/?(\.\./)+[^"{}]*"' <<<"$line")
    done < <(git -C "$root" grep -n -E '"/?(\.\./)+' -- "$c/*.rs")
  done
  [ -z "$missing" ] || fail "not in tests/rust-inputs.txt:$missing"
}

# The guard above runs only when picked: #6029 added an unlisted include_str! path, picked no part3,
# merged green and reddened #5361 (ar-10088). A fixture repo, so the real committed diff is read.
@test "a change that adds an outside path to a crate source, or deletes a listed one, picks the rust-inputs guard" {
  local fix="$BATS_TEST_TMPDIR/repo" src
  mkdir -p "$fix/tests/unit" "$fix/tests/fixtures" "$fix/.local/lib" "$fix/.local/src/c/src"
  cp "$SUBJECT" "$fix/tests/pick.sh"
  # crate-links.sh too: a .rs change reaches fronts, which sources it (no .local/bin link, no front).
  cp "$BATS_TEST_DIRNAME/../../.local/lib/"{test-pick,uncomment,crate-links}.sh "$fix/.local/lib/"
  : >"$fix/tests/broad.txt"
  printf '.local/src/c tests/fixtures/listed.txt\n' >"$fix/tests/rust-inputs.txt"
  printf '@test "a" {\n  run nothing\n}\n' | tee "$fix/tests/unit/a.bats" >"$fix/tests/unit/pick_part3.bats"
  : >"$fix/tests/fixtures/listed.txt"
  src="$fix/.local/src/c/src/lib.rs"
  printf 'pub fn a() -> u8 { 1 }\n' >"$src"
  git -C "$fix" init -q -b main
  git -C "$fix" add -A
  git -C "$fix" -c user.name=t -c user.email=t@t commit -qm base
  # The negative control: a source change that names no outside path picks nothing.
  sed -i 's/1 }/2 }/' "$src"
  git -C "$fix" -c user.name=t -c user.email=t@t commit -qam plain
  run --separate-stderr "$fix/tests/pick.sh" unit HEAD~1
  assert_success
  assert_output ''
  printf 'const N: &str = include_str!("../../../../tests/fixtures/new.txt");\n' >>"$src"
  git -C "$fix" -c user.name=t -c user.email=t@t commit -qam include
  run --separate-stderr "$fix/tests/pick.sh" unit HEAD~1
  assert_success
  assert_output unit/pick_part3.bats
  [[ "$stderr" == *"the rust-inputs guard (unit/pick_part3.bats) runs"* ]] || fail "stderr: $stderr"
  # A change list with no diff (PICK_CHANGED) reads the source whole.
  PICK_CHANGED=.local/src/c/src/lib.rs run --separate-stderr "$fix/tests/pick.sh" unit HEAD
  assert_output unit/pick_part3.bats
  git -C "$fix" rm -q tests/fixtures/listed.txt
  git -C "$fix" -c user.name=t -c user.email=t@t commit -qm delete
  run --separate-stderr "$fix/tests/pick.sh" unit HEAD~1
  assert_success
  assert_output unit/pick_part3.bats
}


# A test runs agent-queue, never src/queue/hold.rs: #5705's hold.rs change picked no agent_queue file
# and went green while two agent_queue_holds.bats tests failed (ar-9382).
@test "a change the fleet crate compiles in picks the tests that run its fronts; a bash tool tree it only hashes does not" {
  local f
  PICK_CHANGED=.local/src/fleet/src/queue/hold.rs run --separate-stderr "$SUBJECT" integ HEAD
  assert_success
  # agent-ask too: queue adds methods to call::Call, which ask uses (crate_bins, impl_edges), and agent-core uses
  # call::EX_USAGE.
  [[ "$stderr" == *"rebuilds .local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-sessions .local/bin/fleet-shepherd,"* ]] || fail "stderr: $stderr"
  [[ "$stderr" == *"for 1 changed"* ]]
  for f in "$BATS_TEST_DIRNAME"/../integ/agent_queue/*.bats; do assert_line "integ/agent_queue/${f##*/}"; done
  # A path dependency (agent-core), an input fleet's build.rs embeds (board-keys.sh) and one its
  # dependency embeds (agent-core's priorities.json) rebuild the fronts too.
  for f in .local/src/agent-core/src/lib.rs .local/lib/board-keys.sh .config/priority/priorities.json; do
    PICK_CHANGED=$f run --separate-stderr "$SUBJECT" integ HEAD
    [[ "$stderr" == *"rebuilds .local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue"* ]] || fail "$f: stderr: $stderr"
    assert_line integ/agent_queue/agent_queue_holds.bats
  done
  PICK_CHANGED=.local/src/agent-queue/agent-queue run --separate-stderr "$SUBJECT" integ HEAD
  assert_success
  [[ "$stderr" != *rebuilds* ]] || fail "stderr: $stderr"
}

@test "a change to the fleet crate's own modules rebuilds only the fronts whose module closure reaches it" {
  local c want
  # module -> the fronts that name it, directly or through another module (the shepherd reads a
  # session transcript through ask::session, ar-10306; claude-acct reads its settings through
  # shepherd::conf's settings_bash, which every front reaches through acct, until P170); lib.rs, build.rs and
  # a dependency rebuild every front, and so does a crate-only change mixed with a dependency's.
  while IFS='|' read -r c want; do
    PICK_CHANGED=$(tr ' ' '\n' <<<"$c") run --separate-stderr "$SUBJECT" integ HEAD
    assert_success
    [[ "$stderr" == *"rebuilds $want,"* ]] || fail "$c: stderr: $stderr"
  done <<'EOF2'
.local/src/fleet/src/bench/reds.rs|.local/bin/fleet-bench
.local/src/fleet/src/ask/due.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/src/bin/agent-ask.rs|.local/bin/agent-ask
.local/src/fleet/src/acct/core.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/src/forge.rs|.local/bin/fleet-forge
.local/src/fleet/src/lib.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-forge .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/build.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-forge .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/src/bench/reds.rs .local/src/agent-core/src/lib.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-forge .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/src/sessions/git.rs|.local/bin/fleet-sessions
.local/src/fleet/src/shepherd/close.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/src/core_cli/session.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-sessions .local/bin/fleet-shepherd
EOF2
}


@test "every broad.txt entry is a real fast-tier file" {
  local f n=0
  while read -r f; do
    [ -f "$BATS_TEST_DIRNAME/../$f" ] || fail "broad.txt names $f, which does not exist"
    n=$((n + 1))
  done < <(sed -n 's#^\([a-z]*/[^[:space:]#]*\.bats\).*#\1#p' "$BATS_TEST_DIRNAME/../broad.txt")
  [ "$n" -gt 0 ]
}


# The ui job runs its whole tier when this picks any file, and skips when it picks none (plan ar-7120 P5).
@test "ui: main runs the whole tier; a docs-only change picks none; the image, the suite setup or what agent-panel builds from picks all" {
  local all n c
  all=$(cd "$BATS_TEST_DIRNAME/.." && printf '%s\n' ui/*.bats)
  n=$(wc -l <<<"$all")
  run --separate-stderr "$SUBJECT" ui
  assert_success
  [ "$output" = "$all" ]
  PICK_CHANGED=.claude/skills/ops/board-cleanup/SKILL.md run --separate-stderr "$SUBJECT" ui HEAD
  assert_success
  assert_output ''
  [[ "$stderr" == *"ui: picked 0 of $n files for 1 changed"* ]] || fail "stderr: $stderr"
  for c in tests/Dockerfile tests/docker.sh .github/actions/test-image/action.yml tests/ui/setup_suite.bash .local/src/agent-panel/src/main.rs .local/src/agent-core/src/agent.rs .local/src/tmux/panel-lib.sh .github/workflows/tests.yml; do
    PICK_CHANGED=$c run --separate-stderr "$SUBJECT" ui HEAD
    assert_success
    [ "$output" = "$all" ] || fail "$c did not pick the whole tier"
  done
  # A script a ui file drives picks that file, not the whole tier.
  PICK_CHANGED=.local/bin/fleet-shepherd run --separate-stderr "$SUBJECT" ui HEAD
  assert_success
  [ -n "$output" ] || fail "fleet-shepherd picked no ui file"
  [ "$output" != "$all" ] || fail "fleet-shepherd picked the whole ui tier"
}


# The notes job's files, the FILES of its steps in tests.yml (ar-5836).
@test "notes: main runs the whole job; a docs-only change runs none; the notes binary or the image runs all" {
  local all n c f
  run --separate-stderr "$SUBJECT" notes
  assert_success
  all=$output n=${#lines[@]}
  [ "$n" -ge 5 ] || fail "too few notes job files read: $all"
  for f in $all; do [ -f "$BATS_TEST_DIRNAME/../$f" ] || fail "the notes job names $f, which is no file"; done
  [[ "$stderr" == *"notes: all $n files of the notes job"*"(full: not a pull request)"* ]]
  # PR #3541's one file: its notes job ran 611 s and was cut.
  PICK_CHANGED=.claude/skills/ops/board-cleanup/SKILL.md run --separate-stderr "$SUBJECT" notes HEAD
  assert_success
  [ -z "$output" ]
  [[ "$stderr" == *"notes: picked 0 of $n files for 1 changed"* ]]
  # notes-cli, and project-map, which it builds from by path.
  for c in .local/src/notes-cli/src/main.rs .local/src/project-map/src/lib.rs; do
    PICK_CHANGED=$c run --separate-stderr "$SUBJECT" notes HEAD
    assert_success
    [ "$output" = "$all" ]
    [[ "$stderr" == *"(full: the change can reach the notes binary)"* ]]
  done
  for c in tests/docker.sh tests/Dockerfile .github/actions/test-image/action.yml; do
    PICK_CHANGED=$c run --separate-stderr "$SUBJECT" notes HEAD
    assert_success
    [ "$output" = "$all" ]
    [[ "$stderr" == *"(full: the change touches the test image)"* ]]
  done
  # A crate the binary is not built from is no full pick: only the files test_picked takes
  # run (CI run 45759647694 took unit/prepush_hook.bats for this one).
  PICK_CHANGED=.local/src/hub-tui/src/main.rs run --separate-stderr "$SUBJECT" notes HEAD
  assert_success
  refute_line unit/agent_land/agent_land_plan_rows.bats
  [[ "$stderr" != *"(full:"* ]]
}


@test "notes: a script the job tests picks its file, not the rest" {
  PICK_CHANGED=.local/bin/agent-land run --separate-stderr "$SUBJECT" notes HEAD
  assert_success
  assert_line unit/agent_land/agent_land_plan_rows.bats
  refute_line integ/inbox_triage/inbox_triage_sweep.bats
  refute_line integ/inbox_triage/inbox_triage_outbox.bats
  refute_line integ/inbox_triage/inbox_triage_session.bats
}
