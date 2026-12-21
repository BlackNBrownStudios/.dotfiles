#!/usr/bin/env bats
# .local/lib/test-pick.sh: which fast-tier test files a change can affect. tests/pick.sh (the PR
# gate) and fleet-bench's hold check both read it, so a miss here is a test that skips and a red
# that reaches main. The two tests that walk the most files are in test_pick_part2.bats and test_pick_part3.bats,
# split off to keep each file under 175 s (ar-9431).

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
}

@test "picker: a script change picks the tests that name it, and only those" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files .local/bin/fleet-bench tests/unit/fleet_bench/fleet_bench_sample.bats <"$REPO_ROOT/tests/unit/fleet_bench/fleet_bench_sample.bats"
  assert_success
  run _test_pick_files .local/bin/fleet-bench tests/unit/theme_generated.bats <"$REPO_ROOT/tests/unit/theme_generated.bats"
  assert_failure 1
}

# The judge is agent-core's `pick files` (P214): one that fails or is not built picks the test, an
# over-read, never a pick of nothing. The negative control is the test above: theme_generated.bats is
# not picked when it runs.
@test "picker: an agent-core that fails or is not built picks every test, never none (P214)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  printf '#!/bin/sh\nexit 2\n' >"$BATS_TEST_TMPDIR/core" && chmod +x "$BATS_TEST_TMPDIR/core"
  # 1 is "not picked"; another code is a call that did not run, and tests/pick.sh test_pick_files
  # then picks every file
  _UNCOMMENT_CORE=$BATS_TEST_TMPDIR/core
  run -2 _test_pick_files .local/bin/fleet-bench tests/unit/theme_generated.bats <"$REPO_ROOT/tests/unit/theme_generated.bats"
  _UNCOMMENT_CORE=$BATS_TEST_TMPDIR/missing
  run -127 _test_pick_files .local/bin/fleet-bench tests/unit/theme_generated.bats <"$REPO_ROOT/tests/unit/theme_generated.bats"
  run -127 pick_core touched "$_TEST_PICK_REPO" HEAD .local/lib/test-pick.sh
  assert_output --partial 'is not built; build it'
}

# One call judges every file it is handed (P214): the same picks as one call a file, and an
# unreadable path is skipped.
@test "picker: one pick files call judges every file it is handed, and skips one that does not read (P214)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files .local/bin/fleet-bench <<<$'tests/unit/theme_generated.bats\ntests/unit/fleet_bench/fleet_bench_sample.bats\ntests/unit/no_such.bats'
  assert_success
  assert_output tests/unit/fleet_bench/fleet_bench_sample.bats
}

# A test that globs a directory names no file in it: stop_hook_quiet.bats greps
# .claude/hooks/stop-post.d/*.sh and never names 80-session-register.sh. test-pick.sh reads
# `<dir>/` and `<dir>/*` as a reference to every file under <dir>.
@test "picker: a change under a directory picks the test that globs that directory" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files .claude/hooks/stop-post.d/80-session-register.sh tests/integ/stop_hook_quiet.bats <"$REPO_ROOT/tests/integ/stop_hook_quiet.bats"
  assert_success
}

@test "picker: a path through a directory is not a reference to the whole directory" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files .claude/hooks/stop-post.d/other.sh tests/x.bats <<<'cp "$R/.claude/hooks/stop-post.d/95-wind-down.sh" .'
  assert_failure 1
  run _test_pick_files .claude/hooks/stop-post.d/other.sh tests/x.bats <<<'cp "$R/.claude/hooks/stop-post.d/" .'
  assert_success
  run _test_pick_files docs/x.md tests/x.bats <<<'globs: ["*/.local/src/docs/*"]'
  assert_failure 1
  run _test_pick_files .claude/hooks/stop-post.d/other.sh tests/x.bats <<<'ls .claude/hooks/stop-postXd/*'
  assert_failure 1
  local root
  for root in '${R}/' '~/' '$BATS_TEST_DIRNAME/../../' '$(git rev-parse --show-toplevel)/' './'; do
    run _test_pick_files .claude/hooks/stop-post.d/other.sh tests/x.bats <<<"for f in $root.claude/hooks/stop-post.d/*; do"
    assert_success
  done
  run _test_pick_files README.md tests/x.bats <<<'ls "$R"/ ./'
  assert_failure 1
}

# ci-pr-shard-demand: #3988 changed fleet-dispatch and picked 58 unit files for 6,445 s. 10 of them
# named it as text: a fake written by redirect, an assertion's expected sentence, a runner name, a
# `--by` value, a `.conf` stem. Each is out here; every way to run it stays in (negative controls).
@test "picker: a command named as a fake, a sentence, an argument or a stem does not pick the test; a run of it does" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local t
  for t in \
    '  printf "#!/bin/sh\nexit 0\n" > "$SANDBOX/bin/fleet-dispatch"' \
    '  cat > "$SANDBOX/bin/fleet-dispatch" <<EOF' \
    '  chmod +x "$SANDBOX/bin/fleet-dispatch"' \
    "  assert_output --partial 'Merge with fleet-dispatch reap closes it'" \
    '  run_row 2026-11-29 fleet-dispatch BLOCKED' \
    '  run agentctl status --by fleet-dispatch' \
    '  echo "fleet-dispatch: held" >> "$LOG"' \
    '  [ -f "$HOME/.config/agentctl/fleet-dispatch.conf" ]'; do
    run _test_pick_files .local/bin/fleet-dispatch tests/x.bats <<<"$t"
    assert_failure 1
  done
  for t in \
    '  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick' \
    '  run fleet-dispatch kick' \
    '  run --separate-stderr fleet-dispatch kick' \
    '  fleet-dispatch kick | head -1' \
    '  FD=fleet-dispatch' \
    "  stub x 'fleet-dispatch kick'" \
    '  bash -c "fleet-dispatch kick"' \
    '  [ -x "$SANDBOX/bin/fleet-dispatch" ] && fleet-dispatch kick' \
    '  for c in fleet-dispatch agent-queue; do' \
    '  run env A=1 fleet-dispatch kick' \
    '  run timeout 10 fleet-dispatch kick' \
    '  run sudo -u bob fleet-dispatch kick' \
    '  run nice -n 5 fleet-dispatch kick' \
    '    kick) fleet-dispatch kick ;;' \
    '  printf x > "$SANDBOX/bin/fleet-dispatch" && fleet-dispatch kick' \
    '  chmod +x "$SANDBOX/bin/fleet-dispatch" && fleet-dispatch kick'; do
    run _test_pick_files .local/bin/fleet-dispatch tests/x.bats <<<"$t"
    assert_success
  done
  # A .local/bin link counts as its entry point: tmx runs servers.sh, which sources tmux-pane.sh. A
  # test that only asserts a call its recording tmx stub logged does not run it.
  run _test_pick_files .local/lib/tmux-pane.sh tests/x.bats <<<'  run tmx goto lab x'
  assert_success
  run _test_pick_files .local/lib/tmux-pane.sh tests/x.bats <<<'  assert_called "tmx goto lab x"'
  assert_failure 1
  # A changed file with no extension and no bin/ directory is data: read by name, never text.
  run _test_pick_files .config/claude-acct/accounts tests/x.bats <<<'  run cat accounts'
  assert_success
  # The real files: agent_land_item.bats gets a fleet-dispatch fake from common.bash for every test, and
  # fleet_sessions_bucket.bats asserts one sentence that names it, so neither is picked; agent_land_plan_rows.bats
  # runs `fleet-dispatch promote` once for real, so it stays.
  local f
  for f in unit/agent_land/agent_land_item unit/fleet_sessions/fleet_sessions_bucket; do
    run _test_pick_files .local/bin/fleet-dispatch "tests/$f.bats" <"$REPO_ROOT/tests/$f.bats"
    assert_failure 1
  done
  run _test_pick_files .local/bin/fleet-dispatch tests/unit/agent_land/agent_land_plan_rows.bats <"$REPO_ROOT/tests/unit/agent_land/agent_land_plan_rows.bats"
  assert_success
  # fleet_agent.bats asserts a sentence naming it, but runs tests/fleet-agent-smoke.sh, which greps
  # probe_hosts out of the script: the one-level hop reads a top-level tests/<name>.sh for that.
  run _test_pick_files .local/src/fleet-dispatch/lib/hosts.sh tests/unit/fleet_agent.bats <"$REPO_ROOT/tests/unit/fleet_agent.bats"
  assert_success
}

# ar-6824: agentctl-inbox-triage sources each part from .local/src/inbox-triage/lib/ by a literal basename.
@test "picker: a part of the inbox-triage lib picks the tests that name its entry" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local lib f
  for lib in ask route backlog sizelink seen priority; do
    run _test_pick_files ".local/src/inbox-triage/lib/$lib.sh" tests/integ/inbox_triage/inbox_triage_sweep.bats <"$REPO_ROOT/tests/integ/inbox_triage/inbox_triage_sweep.bats"
    assert_success
  done
  # Every part in the folder is sourced by name from the entry, or the list above and the entry drift apart.
  for f in "$REPO_ROOT"/.local/src/inbox-triage/lib/*.sh; do
    grep -qE "^\. .*/$(basename "$f")\"" "$REPO_ROOT/.local/bin/agentctl-inbox-triage" || fail "$f is not sourced by the entry"
  done
  run _test_pick_files .local/src/inbox-triage/lib/ask.sh tests/unit/human_ask.bats <"$REPO_ROOT/tests/unit/human_ask.bats"
  assert_failure 1
}

@test "picker: a stub's body naming its own fake does not pick the test; another name in it does (ar-3036)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files .local/bin/store-sync tests/x.bats <<<"  stub store-sync 'echo \"store-sync \$*\" >> \"\$NOTES_FIXTURE/calls.log\"'"
  assert_failure 1
  # Negative controls: the fake runs the real command, a longer name only contains it, and a
  # later line runs it.
  run _test_pick_files .local/bin/store-sync tests/x.bats <<<"  stub fleet-bench 'exec store-sync \"\$@\"'"
  assert_success
  run _test_pick_files .local/bin/store-sync tests/x.bats <<<"  stub store-sync-age 'store-sync join'"
  assert_success
  # The same stub body that only echoes the name is text (ci-pr-shard-demand).
  run _test_pick_files .local/bin/store-sync tests/x.bats <<<"  stub store-sync-age 'echo store-sync'"
  assert_failure 1
  run _test_pick_files .local/bin/store-sync tests/x.bats <<<$'  stub store-sync \'exit 0\'\n  run store-sync join'
  assert_success
  run _test_pick_files .local/bin/store-sync tests/x.bats <<<"  stub store-sync 'exit 0'; run store-sync join"
  assert_success
  # A passthrough fake runs the real script by path, so it is a use.
  run _test_pick_files .local/bin/agent-hold tests/x.bats <<<'  stub agent-hold "exec \"$REPO_ROOT/.local/bin/agent-hold\" \"\$@\""'
  assert_success
  # The real file: fleet_dispatch_judge.bats only fakes store-sync (fleet_dispatch/common.bash).
  run _test_pick_files .local/bin/store-sync tests/unit/fleet_dispatch/fleet_dispatch_judge.bats <"$REPO_ROOT/tests/unit/fleet_dispatch/fleet_dispatch_judge.bats"
  assert_failure 1
}

@test "picker: a shared basename named as the tail of another tracked file's path does not pick it (ar-3036)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local ch=.local/src/hub-core/src/projects.rs t
  [ -f "$REPO_ROOT/.local/src/notes-cli/src/projects.rs" ]
  [ -f "$REPO_ROOT/$ch" ]
  run _test_pick_files "$ch" tests/x.bats <<<'sed -n p "$REPO_ROOT/.local/src/notes-cli/src/projects.rs"'
  assert_failure 1
  # Negative controls: the changed file's own path, a path the picker cannot place, and a bare
  # parent/name all still pick it.
  for t in 'cat "$REPO_ROOT/.local/src/hub-core/src/projects.rs"' 'cat "$CRATE/src/projects.rs"' 'cat src/projects.rs'; do
    run _test_pick_files "$ch" tests/x.bats <<<"$t"
    assert_success
  done
  run _test_pick_files "$ch" tests/unit/fleet_dispatch/fleet_dispatch_candidates.bats <"$REPO_ROOT/tests/unit/fleet_dispatch/fleet_dispatch_candidates.bats"
  assert_failure 1
  run _test_pick_files .local/src/notes-cli/src/projects/shape.rs tests/unit/fleet_dispatch/fleet_dispatch_candidates.bats <"$REPO_ROOT/tests/unit/fleet_dispatch/fleet_dispatch_candidates.bats"
  assert_success
}

@test "picker: a basename many files share counts only with its parent directory" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files .claude/skills/sentinel/SKILL.md tests/x.bats <<<'grep -c x "$R/.claude/skills/ci-cost/SKILL.md"'
  assert_failure 1
  run _test_pick_files .claude/skills/sentinel/SKILL.md tests/x.bats <<<'grep -c x "$R/.claude/skills/sentinel/SKILL.md"'
  assert_success
}

# Two misses main paid for (ar-4309): questions_panel.bats runs agent-ask only as "$AGENT_ASK",
# which sandbox.bash defines, and worktree_create_hook.bats runs worktree-remove.sh, which runs
# worktree.sh by path. #2385 and #2127 changed those scripts, were not picked, and went red on main.
@test "picker: a script a shared helper names is named where the test uses its variable" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files .local/bin/agent-ask tests/x.bats <<<'run "$AGENT_ASK" list'
  assert_success
  run _test_pick_files .local/bin/agent-ask tests/x.bats <<<'run "${AGENT_ASK}" list'
  assert_success
  # Negative controls: the variable in a comment, and a longer name it only starts.
  run _test_pick_files .local/bin/agent-ask tests/x.bats <<<'# "$AGENT_ASK" is the real one'
  assert_failure 1
  run _test_pick_files .local/bin/agent-ask tests/x.bats <<<'run "$AGENT_ASK_ROOT" list'
  assert_failure 1
  run _test_pick_files .local/bin/agent-ask tests/integ/questions_panel.bats <"$REPO_ROOT/tests/integ/questions_panel.bats"
  assert_success
}

# watch_bind.bats asserts binds only through panel.bash's bind_for, which reads TMUX_CONF, so #2276's
# .tmux.conf change was not picked and passed CI against the old bind (ar-2652).
@test "picker: a test that loads a helper is picked by the repo path that helper gives as a default" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files .tmux.conf tests/integ/x.bats <<<$'load \'../helpers/panel\'\nassert_equal "$(bind_for P)" x'
  assert_success
  run _test_pick_files .tmux.conf tests/integ/watch_bind.bats <"$REPO_ROOT/tests/integ/watch_bind.bats"
  assert_success
  # A $TESTS_DIR default (panel.bash's PANEL_MANIFEST) and a directory default given to a function
  # argument (hypr.bash: "${2:-$REPO_ROOT/.config/hypr}"), for a file anywhere under it.
  run _test_pick_files tests/panels.manifest tests/integ/x.bats <<<$'load \'../helpers/panel\'\nrun true'
  assert_success
  run _test_pick_files .config/hypr/conf/x.lua tests/unit/x.bats <<<$'load \'../helpers/hypr\'\nrun hypr_dump rules'
  assert_success
  # Negative controls: the same test for another file, and a test that loads a helper with no such
  # variable (sandbox.bash names its scripts only for the tests that use them).
  run _test_pick_files .zshrc tests/integ/x.bats <<<$'load \'../helpers/panel\'\nassert_equal "$(bind_for P)" x'
  assert_failure 1
  run _test_pick_files .local/bin/agent-ask tests/integ/x.bats <<<$'load \'../helpers/sandbox\'\nrun true'
  assert_failure 1
}

# The real chain #2127 broke: worktree_create_hook.bats -> worktree-remove.sh -> worktree.sh. The fixture
# cases of the one-level hop are Rust tests in fleet (test_pick/tests.rs).
@test "picker: a test that runs worktree-remove.sh picks on worktree.sh through the one-level hop (ar-4309)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files .local/src/tmux/worktree.sh tests/integ/worktree_create_hook.bats <"$REPO_ROOT/tests/integ/worktree_create_hook.bats"
  assert_success
}

# #6419 changed dotfiles-autopull, which dotfiles-drift runs as its own sibling
# ("$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/dotfiles-autopull"), picked no dotfiles_drift.bats,
# and main went red (ar-10641). The test's own line that names autopull is left out, so the hop alone picks it.
@test "picker: a test that runs dotfiles-drift picks on dotfiles-autopull, the sibling it runs (ar-10641)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files .local/bin/dotfiles-autopull tests/integ/dotfiles_drift.bats < <(grep -v 'bin/dotfiles-autopull' "$REPO_ROOT/tests/integ/dotfiles_drift.bats")
  assert_success
}

# A miss main paid for (ar-4674): agent_web_queue.bats runs node tests from tests/agent-web, and
# readers.test.mjs reads .local/src/agent-web/src/, so #3200's change there was not picked.
@test "picker: the change #3200 made under agent-web picks agent_web_queue.bats, which runs a node test (ar-4674)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files .local/src/agent-web/src/live.rs tests/unit/agent_web_queue.bats <"$REPO_ROOT/tests/unit/agent_web_queue.bats"
  assert_success
}

@test "picker: a changed test file picks itself" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run _test_pick_files tests/unit/test_pick.bats tests/unit/test_pick.bats <"$BATS_TEST_FILENAME"
  assert_success
}

@test "picker: a change no test names picks nothing" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  # Built at runtime: written out literally, this file would name it and pick itself.
  run _test_pick_files "docs/$(printf 'unnamed%s' -doc).md" tests/unit/test_pick.bats <"$BATS_TEST_FILENAME"
  assert_failure 1
}

# ar-9359: the pick's file walk is forks, and the per-character awk of uncomment was 40% of it.
@test "uncomment: a line with no # passes through, one with a trailing comment is cut, a quoted # stays" {
  . "$REPO_ROOT/.local/lib/uncomment.sh"
  run uncomment <<<$'# whole line\nrun a "b # c" d\nrun e # tail\nplain\\ text\n  # indented'
  assert_success
  assert_output $'run a "b # c" d\nrun e \nplain\\ text'
}
