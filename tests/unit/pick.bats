#!/usr/bin/env bats
# tests/pick.sh: the files one CI run of the fast tier tests. A pull request gets the picked set
# plus tests/broad.txt; anything the picker cannot judge gets the whole tier, and says why.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../pick.sh"
  ALL_UNIT=$(cd "$BATS_TEST_DIRNAME/.." && shopt -s nullglob && printf '%s\n' unit/*.bats unit/*/*.bats)
}

@test "no base (main, the schedule, a manual run) runs the whole tier" {
  run --separate-stderr "$SUBJECT" unit
  assert_success
  [ "$output" = "$ALL_UNIT" ]
  [[ "$stderr" == *"full: not a pull request"* ]]
}

@test "a pull request runs the files its change can affect plus the broad set" {
  PICK_CHANGED=.local/bin/fleet-dispatch run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  assert_line unit/fleet_dispatch/fleet_dispatch_candidates.bats
  assert_line unit/smoke.bats
  refute_line unit/shard.bats
  [ "${#lines[@]}" -lt "$(wc -l <<<"$ALL_UNIT")" ]
  [[ "$stderr" == *"unit: picked ${#lines[@]} of "* ]]
}

@test "a change the picker cannot judge runs the whole tier, and says why" {
  local c
  for c in tests/helpers/sandbox.bash tests/run-bats.sh tests/bootstrap.sh tests/cpus.sh tests/pick.sh tests/broad.txt .local/lib/test-pick.sh; do
    PICK_CHANGED=$c run --separate-stderr "$SUBJECT" unit HEAD
    assert_success
    [ "$output" = "$ALL_UNIT" ]
    [[ "$stderr" == *"full: the change touches the test harness"* ]]
  done
  PICK_CHANGED='' run --separate-stderr "$SUBJECT" unit HEAD
  [ "$output" = "$ALL_UNIT" ]
  [[ "$stderr" == *"full: no change against HEAD"* ]]
  run --separate-stderr "$SUBJECT" unit no-such-rev
  assert_success
  [ "$output" = "$ALL_UNIT" ]
  [[ "$stderr" == *"full: git diff no-such-rev failed"* ]]
}

# The line of a tests.yml job's key at HEAD, for a hunk that sits in that job.
workflow_line() { git -C "$BATS_TEST_DIRNAME" show HEAD:.github/workflows/tests.yml | grep -n "^  $1:\$" | cut -d: -f1; }
workflow_hunk() { printf '@@ -%s,1 +%s,1 @@\n-old\n+new\n' "$1" "$1"; }

# Plan ar-7175 P4: 39 of 398 main commits in 48 h touched the harness and ran all 31 shards.
@test "a tests.yml change runs the whole tier only when it reaches the jobs that run the fast tier" {
  local job n
  for job in weights image fast; do
    n=$(workflow_line $job)
    PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF=$(workflow_hunk $((n + 3))) run --separate-stderr "$SUBJECT" unit HEAD
    assert_success
    [ "$output" = "$ALL_UNIT" ]
    [[ "$stderr" == *"full: the change touches the jobs that run the fast tier"* ]]
  done
  # Outside every job, a job added or removed, a key edited: the whole tier.
  PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF=$(workflow_hunk 5) run --separate-stderr "$SUBJECT" integ HEAD
  [ "$output" = "$(cd "$BATS_TEST_DIRNAME/.." && shopt -s nullglob && printf '%s\n' integ/*.bats integ/*/*.bats)" ]
  n=$(workflow_line rust)
  PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF=$(printf '@@ -%s,0 +%s,1 @@\n+  newjob:\n' "$n" "$((n + 1))") run --separate-stderr "$SUBJECT" unit HEAD
  [ "$output" = "$ALL_UNIT" ]
  # A diff that cannot be read counts as reaching.
  PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF='' run --separate-stderr "$SUBJECT" unit HEAD
  [ "$output" = "$ALL_UNIT" ]
  # The jobs that run the other tiers and the lint cannot change what a unit file does.
  for job in rust notes lint ui gate; do
    n=$(workflow_line $job)
    PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF=$(workflow_hunk $((n + 3))) run --separate-stderr "$SUBJECT" unit HEAD
    assert_success
    [ "${#lines[@]}" -lt "$(wc -l <<<"$ALL_UNIT")" ]
    [[ "$stderr" == *"unit: picked ${#lines[@]} of "* ]]
  done
  # The ui and notes tiers still take every change to the file.
  n=$(workflow_line rust)
  PICK_CHANGED=.github/workflows/tests.yml PICK_WORKFLOW_DIFF=$(workflow_hunk $((n + 3))) run --separate-stderr "$SUBJECT" ui HEAD
  [[ "$stderr" == *"full: the change touches the test harness"* ]]
}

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

# A test names release-state, not the store-auth.sh it sources (ar-2508).
@test "a changed .local/lib script picks the tests of the scripts that source it, to any depth" {
  local f
  # One pick of store-auth.sh answers all four sourcers and the two refutes below: a pick scans
  # every test file, about 20 s each, and this test ran it six times for one input.
  PICK_CHANGED=.local/lib/store-auth.sh run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  for f in store_sales release_state store_reviews sentry_issues; do
    assert_line "unit/$f.bats"
  done
  # A test that names neither the lib nor a script that sources it stays out.
  refute_line unit/fleet_dispatch/fleet_dispatch_candidates.bats
  # The scripts count as changed files, not as changed .local/bin/ directories: fleet_lease.bats
  # names that directory and no store script.
  refute_line unit/fleet_lease.bats
  # A lib a lib sources: agent-queue sources session-outcomes.sh, which sources origin-repo.sh,
  # and agent_queue/agent_queue_admission.bats names agent-queue only.
  run grep -c origin-repo "$BATS_TEST_DIRNAME/agent_queue/agent_queue_admission.bats"
  assert_output 0
  PICK_CHANGED=.local/lib/origin-repo.sh run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  assert_line unit/agent_queue/agent_queue_admission.bats
}

# A tool-folder lib (ar-6689): agentctl-run sources lib/role.sh, and agent_run_stdin.bats names
# neither; before, a change to it picked no agent_run test.
@test "a changed tool-folder lib picks its tool's tests, and a .local/bin link counts as its entry point" {
  run grep -c 'role\.sh' "$BATS_TEST_DIRNAME/../integ/agent_run_stdin.bats"
  assert_output 0
  PICK_CHANGED=.local/src/agent-run/lib/role.sh run --separate-stderr "$SUBJECT" integ HEAD
  assert_success
  assert_line integ/agent_run_stdin.bats
  # tmx links to .local/src/tmux/servers.sh, which sources tmux-pane.sh; tmx_hop.bats runs it. The
  # picker reading a bare `tmx` as that entry point is in test_pick.bats; sessionizer.bats only
  # asserts calls the recording tmx stub logged, so it is not picked (ci-pr-shard-demand).
  PICK_CHANGED=.local/lib/tmux-pane.sh run --separate-stderr "$SUBJECT" integ HEAD
  assert_success
  assert_line integ/tmx_hop.bats
  refute_line integ/sessionizer.bats
}

# A Python tool's package (ar-6827): tests/unit/schedules_sync/*.bats name `.local/bin/schedules-sync`, never a part.
@test "a changed part of a tool folder's Python package picks the tests that name its command" {
  PICK_CHANGED=.local/src/schedules-sync/schedules_sync/ledger.py run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  assert_line unit/schedules_sync/schedules_sync_ledger.bats
  assert_line unit/schedules_sync/schedules_sync_feed.bats
  assert_line unit/schedules_sync/schedules_sync_prs.bats
}

# A tool folder (ar-6698): tests/unit/<tool>/x.bats is a file of the tier, so main runs it and a
# change that names it picks it.
@test "a test file in a tool folder is in the tier and is picked by what it names" {
  run --separate-stderr "$SUBJECT" unit
  assert_success
  assert_line unit/agent_land/agent_land_plan_rows.bats
  PICK_CHANGED=.local/lib/chain-event.sh run --separate-stderr "$SUBJECT" unit HEAD
  assert_success
  assert_line unit/agent_land/agent_land_plan_rows.bats
  # The folder's own helper is not a test file.
  refute_line unit/agent_land/common.bash
}

@test "rust: main runs every crate; a pull request runs the crates it touches and their path dependents" {
  local all n
  all=$(cd "$BATS_TEST_DIRNAME/../.." && tests/rust-crates.sh)
  n=$(wc -l <<<"$all")
  run --separate-stderr "$SUBJECT" rust
  assert_success
  [ "$output" = "$all" ]
  [[ "$stderr" == *"rust: all $n crates (full: not a pull request)"* ]]
  # agent-panel, hub-core, agent-web and notes-cli name agent-core by path, hub-tui names hub-core: two levels.
  PICK_CHANGED=.local/src/agent-core/src/lib.rs run --separate-stderr "$SUBJECT" rust HEAD
  assert_success
  assert_line .local/src/agent-core
  assert_line .local/src/agent-panel
  assert_line .local/src/hub-core
  assert_line .local/src/hub-tui
  assert_line .local/src/agent-web
  assert_line .local/src/notes-cli
  refute_line .local/src/timebox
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
