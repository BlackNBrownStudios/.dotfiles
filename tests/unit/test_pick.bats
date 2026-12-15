#!/usr/bin/env bats
# .local/lib/test-pick.sh: which fast-tier test files a change can affect. tests/pick.sh (the PR
# gate) and fleet-bench's hold check both read it, so a miss here is a test that skips and a red
# that reaches main.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
}

@test "picker: a script change picks the tests that name it, and only those" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run test_picked .local/bin/fleet-bench tests/unit/fleet_bench/fleet_bench_sample.bats <"$REPO_ROOT/tests/unit/fleet_bench/fleet_bench_sample.bats"
  assert_success
  run test_picked .local/bin/fleet-bench tests/unit/theme_generated.bats <"$REPO_ROOT/tests/unit/theme_generated.bats"
  assert_failure
}

# A test that globs a directory names no file in it: stop_hook_quiet.bats greps
# .claude/hooks/stop-post.d/*.sh and never names 80-session-register.sh. test-pick.sh reads
# `<dir>/` and `<dir>/*` as a reference to every file under <dir>.
@test "picker: a change under a directory picks the test that globs that directory" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run test_picked .claude/hooks/stop-post.d/80-session-register.sh tests/integ/stop_hook_quiet.bats <"$REPO_ROOT/tests/integ/stop_hook_quiet.bats"
  assert_success
}

@test "picker: a path through a directory is not a reference to the whole directory" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run test_picked .claude/hooks/stop-post.d/other.sh tests/x.bats <<<'cp "$R/.claude/hooks/stop-post.d/95-wind-down.sh" .'
  assert_failure
  run test_picked .claude/hooks/stop-post.d/other.sh tests/x.bats <<<'cp "$R/.claude/hooks/stop-post.d/" .'
  assert_success
  run test_picked docs/x.md tests/x.bats <<<'globs: ["*/.local/src/docs/*"]'
  assert_failure
  run test_picked .claude/hooks/stop-post.d/other.sh tests/x.bats <<<'ls .claude/hooks/stop-postXd/*'
  assert_failure
  local root
  for root in '${R}/' '~/' '$BATS_TEST_DIRNAME/../../' '$(git rev-parse --show-toplevel)/' './'; do
    run test_picked .claude/hooks/stop-post.d/other.sh tests/x.bats <<<"for f in $root.claude/hooks/stop-post.d/*; do"
    assert_success
  done
  run test_picked README.md tests/x.bats <<<'ls "$R"/ ./'
  assert_failure
}

@test "picker: a name a test only stubs, mentions in prose, or uses as a directory does not pick it" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local t
  for t in '  stub agentctl "exit 0"' '# the agentctl conf' '@test "agentctl says no" {' \
    'mkdir -p "$HOME/.config/agentctl/"' 'systemctl --user start agentctl@inbox.service'; do
    run test_picked .local/bin/agentctl tests/x.bats <<<"$t"
    assert_failure
  done
  # A trailing comment and a path in another directory (ar-3036): fleet_dispatch/common.bash had
  # both for fleet-bench, which picked all ten fleet_dispatch*.bats files for a fleet-bench change.
  for t in '  export X=0   # so no pass asks agentctl' 'mkdir -p "$HOME/.config/agentctl"' \
    'cat "$SANDBOX/state/agentctl" "x/agentctl"' 'run /opt/tool/agentctl'; do
    run test_picked .local/bin/agentctl tests/x.bats <<<"$t"
    assert_failure
  done
  # The same name run for real still picks it (negative controls): after a code `#` that starts
  # no word, by a path in its own directory or through a variable, before a trailing comment, and
  # after a ` #` inside quotes.
  for t in '  stub fleet-bench "exit 0"; run agentctl list' '  [ $# -gt 0 ] && agentctl list' \
    'run "$REPO_ROOT/.local/bin/agentctl" list' 'run "$BIN/agentctl"' 'run ${BIN}/agentctl' \
    'run ./agentctl' '  agentctl list   # the real one' \
    '  printf "%s\n" "issue #12" | agentctl add' "  echo 'a #1'; agentctl list"; do
    run test_picked .local/bin/agentctl tests/x.bats <<<"$t"
    assert_success
  done
  # A file changed at the repo root sits in no directory, so `<dir>/<name>` is another file.
  run test_picked rootcmd tests/x.bats <<<'bash scripts/rootcmd'
  assert_failure
  run test_picked rootcmd tests/x.bats <<<'bash "$REPO_ROOT/rootcmd"'
  assert_success
  # The real file: a fleet-bench change leaves fleet_dispatch_reap_settle.bats out, which only loads
  # common.bash and so names fleet-bench in a stub, a comment and a config directory.
  run test_picked .local/bin/fleet-bench tests/unit/fleet_dispatch/fleet_dispatch_reap_settle.bats <"$REPO_ROOT/tests/unit/fleet_dispatch/fleet_dispatch_reap_settle.bats"
  assert_failure
  # The real files: an agentctl change leaves the fleet_dispatch*.bats files out; a fleet-dispatch
  # change, sourced only in the fleet_dispatch/common.bash they load, picks every one.
  local f n=0
  for f in "$REPO_ROOT"/tests/unit/fleet_dispatch/*.bats; do
    n=$((n + 1))
    run test_picked .local/bin/agentctl "tests/unit/fleet_dispatch/${f##*/}" <"$f"
    assert_failure
    run test_picked .local/bin/fleet-dispatch "tests/unit/fleet_dispatch/${f##*/}" <"$f"
    assert_success
    run test_picked tests/unit/fleet_dispatch/common.bash "tests/unit/fleet_dispatch/${f##*/}" <"$f"
    assert_success
    run test_picked tests/helpers/sandbox.bash "tests/unit/fleet_dispatch/${f##*/}" <"$f"
    assert_success
  done
  [ "$n" -gt 1 ]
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
    run test_picked .local/bin/fleet-dispatch tests/x.bats <<<"$t"
    assert_failure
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
    run test_picked .local/bin/fleet-dispatch tests/x.bats <<<"$t"
    assert_success
  done
  # A .local/bin link counts as its entry point: tmx runs servers.sh, which sources tmux-pane.sh. A
  # test that only asserts a call its recording tmx stub logged does not run it.
  run test_picked .local/lib/tmux-pane.sh tests/x.bats <<<'  run tmx goto lab x'
  assert_success
  run test_picked .local/lib/tmux-pane.sh tests/x.bats <<<'  assert_called "tmx goto lab x"'
  assert_failure
  # A changed file with no extension and no bin/ directory is data: read by name, never text.
  run test_picked .config/claude-acct/accounts tests/x.bats <<<'  run cat accounts'
  assert_success
  # The real files: agent_land_item.bats gets a fleet-dispatch fake from common.bash for every test, and
  # fleet_sessions_bucket.bats asserts one sentence that names it, so neither is picked; agent_land_plan_rows.bats
  # runs `fleet-dispatch promote` once for real, so it stays.
  local f
  for f in unit/agent_land/agent_land_item unit/fleet_sessions/fleet_sessions_bucket; do
    run test_picked .local/bin/fleet-dispatch "tests/$f.bats" <"$REPO_ROOT/tests/$f.bats"
    assert_failure
  done
  run test_picked .local/bin/fleet-dispatch tests/unit/agent_land/agent_land_plan_rows.bats <"$REPO_ROOT/tests/unit/agent_land/agent_land_plan_rows.bats"
  assert_success
  # fleet_agent.bats asserts a sentence naming it, but runs tests/fleet-agent-smoke.sh, which greps
  # probe_hosts out of the script: the one-level hop reads a top-level tests/<name>.sh for that.
  run test_picked .local/src/fleet-dispatch/lib/hosts.sh tests/unit/fleet_agent.bats <"$REPO_ROOT/tests/unit/fleet_agent.bats"
  assert_success
}

# ar-6824: agentctl-inbox-triage sources each part from .local/src/inbox-triage/lib/ by a literal basename.
@test "picker: a part of the inbox-triage lib picks the tests that name its entry" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local lib f
  for lib in ask route backlog sizelink seen priority; do
    run test_picked ".local/src/inbox-triage/lib/$lib.sh" tests/integ/inbox_triage/inbox_triage_sweep.bats <"$REPO_ROOT/tests/integ/inbox_triage/inbox_triage_sweep.bats"
    assert_success
  done
  # Every part in the folder is sourced by name from the entry, or the list above and the entry drift apart.
  for f in "$REPO_ROOT"/.local/src/inbox-triage/lib/*.sh; do
    grep -qE "^\. .*/$(basename "$f")\"" "$REPO_ROOT/.local/bin/agentctl-inbox-triage" || fail "$f is not sourced by the entry"
  done
  run test_picked .local/src/inbox-triage/lib/ask.sh tests/unit/human_ask.bats <"$REPO_ROOT/tests/unit/human_ask.bats"
  assert_failure
}

@test "picker: a stub's body naming its own fake does not pick the test; another name in it does (ar-3036)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run test_picked .local/bin/store-sync tests/x.bats <<<"  stub store-sync 'echo \"store-sync \$*\" >> \"\$NOTES_FIXTURE/calls.log\"'"
  assert_failure
  # Negative controls: the fake runs the real command, a longer name only contains it, and a
  # later line runs it.
  run test_picked .local/bin/store-sync tests/x.bats <<<"  stub fleet-bench 'exec store-sync \"\$@\"'"
  assert_success
  run test_picked .local/bin/store-sync tests/x.bats <<<"  stub store-sync-age 'store-sync join'"
  assert_success
  # The same stub body that only echoes the name is text (ci-pr-shard-demand).
  run test_picked .local/bin/store-sync tests/x.bats <<<"  stub store-sync-age 'echo store-sync'"
  assert_failure
  run test_picked .local/bin/store-sync tests/x.bats <<<$'  stub store-sync \'exit 0\'\n  run store-sync join'
  assert_success
  run test_picked .local/bin/store-sync tests/x.bats <<<"  stub store-sync 'exit 0'; run store-sync join"
  assert_success
  # A passthrough fake runs the real script by path, so it is a use.
  run test_picked .local/bin/agent-hold tests/x.bats <<<'  stub agent-hold "exec \"$REPO_ROOT/.local/bin/agent-hold\" \"\$@\""'
  assert_success
  # The real file: fleet_dispatch_judge.bats only fakes store-sync (fleet_dispatch/common.bash).
  run test_picked .local/bin/store-sync tests/unit/fleet_dispatch/fleet_dispatch_judge.bats <"$REPO_ROOT/tests/unit/fleet_dispatch/fleet_dispatch_judge.bats"
  assert_failure
}

@test "picker: a fixture change picks the tests that name its entry, not the whole tier; basic is the harness (ar-3036)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local ch=tests/fixtures/comms/lab-status/fail/new.txt t
  for t in 'for f in "$REPO_ROOT"/tests/fixtures/comms/*/*/*; do' 'ls "$REPO_ROOT/tests/fixtures/comms"' \
    'cp "$BATS_TEST_DIRNAME/../fixtures/comms/x" .' '  sandbox_init comms'; do
    run test_picked "$ch" tests/x.bats <<<"$t"
    assert_success
  done
  # Negative controls: a longer entry name and a test that names no fixture.
  for t in 'ls "$REPO_ROOT/tests/fixtures/comms-old"' '  sandbox_init basic; run comms-lint'; do
    run test_picked "$ch" tests/x.bats <<<"$t"
    assert_failure
  done
  # sandbox_init seeds every sandbox from basic by default, so it still picks every file.
  run test_picked tests/fixtures/basic/notes.md tests/x.bats <<<'run true'
  assert_success
  # The real files, through tests/pick.sh: comms_lint.bats in, fleet_dispatch_candidates.bats out, and no full run.
  run env PICK_CHANGED="$ch" "$REPO_ROOT/tests/pick.sh" unit HEAD
  assert_success
  assert_line unit/comms_lint.bats
  refute_line unit/fleet_dispatch/fleet_dispatch_candidates.bats
  refute_output --partial 'full:'
}

@test "picker: a shared basename named as the tail of another tracked file's path does not pick it (ar-3036)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local ch=.local/src/hub-core/src/projects.rs t
  [ -f "$REPO_ROOT/.local/src/notes-cli/src/projects.rs" ]
  [ -f "$REPO_ROOT/$ch" ]
  run test_picked "$ch" tests/x.bats <<<'sed -n p "$REPO_ROOT/.local/src/notes-cli/src/projects.rs"'
  assert_failure
  # Negative controls: the changed file's own path, a path the picker cannot place, and a bare
  # parent/name all still pick it.
  for t in 'cat "$REPO_ROOT/.local/src/hub-core/src/projects.rs"' 'cat "$CRATE/src/projects.rs"' 'cat src/projects.rs'; do
    run test_picked "$ch" tests/x.bats <<<"$t"
    assert_success
  done
  run test_picked "$ch" tests/unit/fleet_dispatch/fleet_dispatch_candidates.bats <"$REPO_ROOT/tests/unit/fleet_dispatch/fleet_dispatch_candidates.bats"
  assert_failure
  run test_picked .local/src/notes-cli/src/projects/shape.rs tests/unit/fleet_dispatch/fleet_dispatch_candidates.bats <"$REPO_ROOT/tests/unit/fleet_dispatch/fleet_dispatch_candidates.bats"
  assert_success
}

@test "picker: a file a test loads picks it, with or without .bash, and so does a file that one loads" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _TEST_PICK_REPO="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$_TEST_PICK_REPO/tests/unit/lib"
  printf "load 'lib/inner'\n" > "$_TEST_PICK_REPO/tests/unit/lib/outer.bash"
  printf "load 'lib/outer'\n" > "$_TEST_PICK_REPO/tests/unit/lib/inner.bash"   # a cycle ends
  printf 'run fleet-dispatch\n' > "$_TEST_PICK_REPO/tests/unit/lib/plain"
  local t
  for t in "load 'lib/outer'" "load 'lib/outer.bash'" 'load lib/outer'; do
    run test_picked tests/unit/lib/inner.bash tests/unit/x.bats <<<"$t"
    assert_success
  done
  run test_picked tests/unit/lib/plain tests/unit/x.bats <<<"load 'lib/plain'"
  assert_success
  run test_picked .local/bin/fleet-dispatch tests/unit/x.bats <<<"load 'lib/plain'"
  assert_success
  # Negative controls: a file the test does not load, and a load of another directory's file.
  run test_picked tests/unit/lib/inner.bash tests/unit/x.bats <<<"load 'lib/plain'"
  assert_failure
  run test_picked tests/unit/lib/inner.bash tests/integ/x.bats <<<"load 'lib/outer'"
  assert_failure
}

@test "picker: a basename many files share counts only with its parent directory" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run test_picked .claude/skills/sentinel/SKILL.md tests/x.bats <<<'grep -c x "$R/.claude/skills/ci-cost/SKILL.md"'
  assert_failure
  run test_picked .claude/skills/sentinel/SKILL.md tests/x.bats <<<'grep -c x "$R/.claude/skills/sentinel/SKILL.md"'
  assert_success
}

# Two misses main paid for (ar-4309): questions_panel.bats runs agent-ask only as "$AGENT_ASK",
# which sandbox.bash defines, and worktree_create_hook.bats runs worktree-remove.sh, which runs
# worktree.sh by path. #2385 and #2127 changed those scripts, were not picked, and went red on main.
@test "picker: a script a shared helper names is named where the test uses its variable" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run test_picked .local/bin/agent-ask tests/x.bats <<<'run "$AGENT_ASK" list'
  assert_success
  run test_picked .local/bin/agent-ask tests/x.bats <<<'run "${AGENT_ASK}" list'
  assert_success
  # Negative controls: the variable in a comment, and a longer name it only starts.
  run test_picked .local/bin/agent-ask tests/x.bats <<<'# "$AGENT_ASK" is the real one'
  assert_failure
  run test_picked .local/bin/agent-ask tests/x.bats <<<'run "$AGENT_ASK_ROOT" list'
  assert_failure
  run test_picked .local/bin/agent-ask tests/integ/questions_panel.bats <"$REPO_ROOT/tests/integ/questions_panel.bats"
  assert_success
}

# watch_bind.bats asserts binds only through panel.bash's bind_for, which reads TMUX_CONF, so #2276's
# .tmux.conf change was not picked and passed CI against the old bind (ar-2652).
@test "picker: a test that loads a helper is picked by the repo path that helper gives as a default" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run test_picked .tmux.conf tests/integ/x.bats <<<$'load \'../helpers/panel\'\nassert_equal "$(bind_for P)" x'
  assert_success
  run test_picked .tmux.conf tests/integ/watch_bind.bats <"$REPO_ROOT/tests/integ/watch_bind.bats"
  assert_success
  # A $TESTS_DIR default (panel.bash's PANEL_MANIFEST) and a directory default given to a function
  # argument (hypr.bash: "${2:-$REPO_ROOT/.config/hypr}"), for a file anywhere under it.
  run test_picked tests/panels.manifest tests/integ/x.bats <<<$'load \'../helpers/panel\'\nrun true'
  assert_success
  run test_picked .config/hypr/conf/x.lua tests/unit/x.bats <<<$'load \'../helpers/hypr\'\nrun hypr_dump rules'
  assert_success
  # Negative controls: the same test for another file, and a test that loads a helper with no such
  # variable (sandbox.bash names its scripts only for the tests that use them).
  run test_picked .zshrc tests/integ/x.bats <<<$'load \'../helpers/panel\'\nassert_equal "$(bind_for P)" x'
  assert_failure
  run test_picked .local/bin/agent-ask tests/integ/x.bats <<<$'load \'../helpers/sandbox\'\nrun true'
  assert_failure
}

@test "picker: a script the test runs by path is read one level down for the repo paths it names" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  # A fixture repo, so the controls do not ride on what a live hook happens to say.
  local repo="$BATS_TEST_TMPDIR/repo" hook='bash "$REPO_ROOT/hooks/remove.sh"'
  mkdir -p "$repo/hooks"
  cat >"$repo/hooks/remove.sh" <<'EOF'
# .local/src/tmux/fleet.sh is only named in a comment
jq -r . "$1"
wt list
"$(dirname "$0")/../.local/src/tmux/worktree.sh" remove "$1"
EOF
  _TEST_PICK_REPO=$repo run test_picked .local/src/tmux/worktree.sh tests/x.bats <<<"$hook"
  assert_success
  # Negative controls: a path only its comments name, and commands it runs by bare name.
  _TEST_PICK_REPO=$repo run test_picked .local/src/tmux/fleet.sh tests/x.bats <<<"$hook"
  assert_failure
  _TEST_PICK_REPO=$repo run test_picked .local/bin/jq tests/x.bats <<<"$hook"
  assert_failure
  _TEST_PICK_REPO=$repo run test_picked .local/bin/wt tests/x.bats <<<"$hook"
  assert_failure
  # The real chain #2127 broke: worktree_create_hook.bats -> worktree-remove.sh -> worktree.sh.
  run test_picked .local/src/tmux/worktree.sh tests/integ/worktree_create_hook.bats <"$REPO_ROOT/tests/integ/worktree_create_hook.bats"
  assert_success
}

# ar-6686: pick.sh ui ran 8h41m in uncomment's per-character awk on a built binary a test names.
@test "picker: the one-level hop skips a binary or an oversized file a test names" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local repo="$BATS_TEST_TMPDIR/repo" t='run "$REPO_ROOT/target/tool"'
  mkdir -p "$repo/target"
  # A binary that names the changed path, and a text file over the cap that does: neither is read.
  printf 'x\0 .local/src/tmux/worktree.sh\n' >"$repo/target/tool"
  _TEST_PICK_REPO=$repo run test_picked .local/src/tmux/worktree.sh tests/x.bats <<<"$t"
  assert_failure
  # Positive controls: the same text without the NUL is read, and so is one with a Latin-1 byte.
  printf 'x .local/src/tmux/worktree.sh\n' >"$repo/target/tool"
  _TEST_PICK_REPO=$repo run test_picked .local/src/tmux/worktree.sh tests/x.bats <<<"$t"
  assert_success
  printf '\xe9 .local/src/tmux/worktree.sh\n' >"$repo/target/tool"
  _TEST_PICK_REPO=$repo run test_picked .local/src/tmux/worktree.sh tests/x.bats <<<"$t"
  assert_success
  _TEST_PICK_HOP_MAX=10 _TEST_PICK_REPO=$repo run test_picked .local/src/tmux/worktree.sh tests/x.bats <<<"$t"
  assert_failure
}

# A miss main paid for (ar-4674): agent_web_queue.bats runs node tests from tests/agent-web, and
# readers.test.mjs reads .local/src/agent-web/src/, so #3200's change there was not picked.
@test "picker: a node test the bats file runs from a sibling test directory counts for its directories" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local repo="$BATS_TEST_TMPDIR/repo" t='run node --test "$BATS_TEST_DIRNAME/../web/r.test.mjs"'
  mkdir -p "$repo/tests/web"
  printf '%s\n' 'const dir = new URL("../../src/web/", import.meta.url);' 'run("agent-ask list")' >"$repo/tests/web/r.test.mjs"
  _TEST_PICK_REPO=$repo run test_picked src/web/live.rs tests/unit/x.bats <<<"$t"
  assert_success
  _TEST_PICK_REPO=$repo run test_picked tests/web/r.test.mjs tests/unit/x.bats <<<"$t"
  assert_success
  # Negative controls: a word only the node test quotes, and a directory it does not name.
  _TEST_PICK_REPO=$repo run test_picked .local/bin/agent-ask tests/unit/x.bats <<<"$t"
  assert_failure
  _TEST_PICK_REPO=$repo run test_picked src/other/live.rs tests/unit/x.bats <<<"$t"
  assert_failure
  # The real change #3200 made.
  run test_picked .local/src/agent-web/src/live.rs tests/unit/agent_web_queue.bats <"$REPO_ROOT/tests/unit/agent_web_queue.bats"
  assert_success
}

@test "picker: a changed test file picks itself" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  run test_picked tests/unit/test_pick.bats tests/unit/test_pick.bats <"$BATS_TEST_FILENAME"
  assert_success
}

@test "picker: a change no test names picks nothing" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  # Built at runtime: written out literally, this file would name it and pick itself.
  run test_picked "docs/$(printf 'unnamed%s' -doc).md" tests/unit/test_pick.bats <"$BATS_TEST_FILENAME"
  assert_failure
}

# A temp repo with a changed lib: l.sh defines l_one and l_two; alpha-tool calls l_one, beta-tool
# l_two, gamma-tool calls m_wrap from m.sh (which sources l.sh and calls l_two), delta-tool sources
# l.sh and calls neither. The base commit is BASE; each case commits one change on top.
_lib_repo() {
  R="$BATS_TEST_TMPDIR/r"
  mkdir -p "$R/.local/lib" "$R/.local/bin"
  git -C "$R" init -q
  printf '%s\n' '# l.sh: two functions' 'l_one() {' '  cat <<EOF' 'one' '# data' 'EOF' '}' 'l_two() {' '  echo two' '}' >"$R/.local/lib/l.sh"
  printf '%s\n' '. "$D/l.sh"' 'm_wrap() {' '  l_two' '}' >"$R/.local/lib/m.sh"
  printf '%s\n' '. "$D/../lib/l.sh"' 'l_one' >"$R/.local/bin/alpha-tool"
  printf '%s\n' '. "$D/../lib/l.sh"' 'l_two' >"$R/.local/bin/beta-tool"
  printf '%s\n' '. "$D/../lib/m.sh"' 'm_wrap' >"$R/.local/bin/gamma-tool"
  printf '%s\n' '. "$D/../lib/l.sh"' 'echo plain' >"$R/.local/bin/delta-tool"
  git -C "$R" add -A && git -C "$R" -c user.name=t -c user.email=t@t commit -qm base
  BASE=$(git -C "$R" rev-parse HEAD)
}

# _lib_change <sed script>: applies it to l.sh and commits.
_lib_change() {
  _file_change .local/lib/l.sh "$1"
}

# _lib_add <path> <line>...: writes the file (lines appended to an existing one) and makes it the base.
_lib_add() {
  local f=$1
  shift
  mkdir -p "$(dirname "$R/$f")"
  printf '%s\n' "$@" >>"$R/$f"
  git -C "$R" add -A && git -C "$R" -c user.name=t -c user.email=t@t commit -qm add
  BASE=$(git -C "$R" rev-parse HEAD) TEST_PICK_BASE=$BASE
}

# _lib_picks [tool]...: the tools (default the four of _lib_repo) whose run picks a test, for a
# change to l.sh, one a line.
_lib_picks() {
  local t
  [ "$#" -gt 0 ] || set -- alpha-tool beta-tool gamma-tool delta-tool
  for t in "$@"; do
    test_picked .local/lib/l.sh tests/x.bats <<<"run $t" && echo "$t"
  done
  return 0
}

@test "picker: a lib change picks the scripts that call a function it touched, through other libs too (ar-7129)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R TEST_PICK_BASE=$BASE
  _lib_change 's/echo two/echo TWO/'
  run _lib_picks
  assert_output $'beta-tool\ngamma-tool'
  # delta-tool sources l.sh: a test that runs it picks only when it calls l_two itself.
  run test_picked .local/lib/l.sh tests/x.bats <<<$'run delta-tool\nl_two'
  assert_success
  run test_picked .local/lib/l.sh tests/x.bats <<<$'run delta-tool\nl_one'
  assert_failure
}

@test "picker: a call through a default, a built name, a top-level line or a file two sources away is a call (ar-7129)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  _lib_add .local/bin/eps-tool '. "$D/../lib/l.sh"' '"${FN:-l_two}"'
  _lib_add .local/lib/k.sh 'k_wrap() {' '  l_two' '}' 'cmd_go() {' '  l_two' '}'
  _lib_add .local/bin/zeta-tool '. "$D/../lib/l.sh"' '. "$D/../lib/k.sh"' '"cmd_$1"'
  _lib_add .local/lib/n.sh '. "$D/k.sh"'
  _lib_add .local/bin/eta-tool '. "$D/../lib/l.sh"' '. "$D/../lib/n.sh"' 'k_wrap'
  _lib_add .local/lib/p.sh '. "$D/l.sh"' 'P_X=$(l_two)'
  _lib_add .local/bin/theta-tool '. "$D/../lib/p.sh"' 'echo plain'
  _lib_change 's/echo two/echo TWO/'
  run _lib_picks eps-tool zeta-tool eta-tool theta-tool delta-tool
  assert_output $'eps-tool\nzeta-tool\neta-tool\ntheta-tool'
}

@test "picker: a comment-only lib change picks no script; a top-level change or no base picks every one (ar-7129)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R TEST_PICK_BASE=$BASE
  _lib_change 's/two functions/both functions/'
  run _lib_picks
  assert_output ''
  _lib_change '1a L_X=1'
  run _lib_picks
  assert_output $'alpha-tool\nbeta-tool\ngamma-tool\ndelta-tool'
  unset TEST_PICK_BASE
  _lib_repo
  _TEST_PICK_REPO=$R
  run _lib_picks
  assert_output $'alpha-tool\nbeta-tool\ngamma-tool\ndelta-tool'
}

@test "picker: a '#' line inside a heredoc is data, so changing it touches its function (ar-7129)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R TEST_PICK_BASE=$BASE
  _lib_change 's/^# data/# other data/'
  run _lib_picks
  assert_output 'alpha-tool'
}

@test "picker: a '#' or blank line inside a quote is data; a quote left open or two heredocs on a line read as the whole lib (ar-7129)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  _lib_add .local/lib/l.sh 'l_three() {' "  echo \"it's" '# title' '' "\" | sed 's/x/y/'" '}'
  _lib_add .local/bin/eps-tool '. "$D/../lib/l.sh"' 'l_three'
  _lib_change 's/^# title/# heading/'
  run _lib_picks eps-tool beta-tool
  assert_output 'eps-tool'
  _lib_change '/^# heading/{n;s/^$/x/}'
  run _lib_picks eps-tool beta-tool
  assert_output 'eps-tool'
  _lib_add .local/lib/l.sh 'l_open() {' '  echo "open' '}'
  _lib_change 's/echo two/echo TWO/'
  run _lib_picks
  assert_output $'alpha-tool\nbeta-tool\ngamma-tool\ndelta-tool'
  _lib_repo
  _TEST_PICK_REPO=$R
  _lib_add .local/lib/l.sh 'l_cat() {' '  cat <<A <<B' 'a' 'A' 'b' 'B' '}'
  _lib_change 's/echo two/echo TWO/'
  run _lib_picks
  assert_output $'alpha-tool\nbeta-tool\ngamma-tool\ndelta-tool'
}

# _file_change <path> <sed script>: applies it to a file of the temp repo and commits.
_file_change() {
  sed -i "$2" "$R/$1"
  git -C "$R" -c user.name=t -c user.email=t@t commit -qam change
}

@test "picker: a source line names the lib by its path, so a lib another tool folder shares a basename with picks only its own tool (ar-7619)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  _lib_add .local/src/aa/lib/s.sh 's_go() {' '  echo a' '}'
  _lib_add .local/src/aa/aa '. "$D/lib/s.sh"' 's_go'
  _lib_add .local/src/bb/lib/s.sh 's_go() {' '  echo b' '}'
  _lib_add .local/src/bb/bb '. "$D/lib/s.sh"' 's_go'
  _file_change .local/src/aa/lib/s.sh 's/echo a/echo A/'
  run test_picked .local/src/aa/lib/s.sh tests/x.bats <<<'run aa'
  assert_success
  run test_picked .local/src/aa/lib/s.sh tests/x.bats <<<'run bb'
  assert_failure
}

# #4622 moved one comment in .config/shared-hooks/project-name.sh, a lib outside .local/lib that
# scripts source by path or through PROJECT_NAME_LIB, and picked 140 unit files (ar-7619).
@test "picker: a lib outside the lib folders is narrowed too, through a variable it is sourced by and a test's pointer at it (ar-7619)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  _lib_add .config/hooks/pn.sh '# pn.sh: a hook lib' 'pn_one() {' '  echo one' '}' 'pn_two() {' '  echo two' '}'
  _lib_add .local/bin/iota-tool '. "$HOME/.config/hooks/pn.sh"' 'pn_one'
  _lib_add .local/bin/kappa-tool 'PN_LIB="${PN_LIB:-$HOME/.config/hooks/pn.sh}"' '. "$PN_LIB"' 'pn_two'
  _lib_add .local/bin/mu-tool 'L="$HOME/.config/hooks/pn.sh"' 'PN_LIB="${PN_LIB:-$L}"' '. "$PN_LIB"' 'pn_two'
  _lib_add .local/bin/lambda-tool 'pn_two'
  local hop='run "$REPO_ROOT/.local/bin/kappa-tool"' ptr=$'export PN_LIB="$REPO_ROOT/.config/hooks/pn.sh"\nrun kappa-tool'
  _file_change .config/hooks/pn.sh 's/a hook lib/the hook lib/'
  local t
  for t in 'run iota-tool' "$hop" "$ptr"; do
    run test_picked .config/hooks/pn.sh tests/x.bats <<<"$t"
    assert_failure
  done
  _file_change .config/hooks/pn.sh 's/echo two/echo TWO/'
  for t in "$hop" "$ptr"; do
    run test_picked .config/hooks/pn.sh tests/x.bats <<<"$t"
    assert_success
  done
  # mu-tool names the lib in a second variable; lambda-tool calls pn_two but never loads the lib.
  run test_picked .config/hooks/pn.sh tests/x.bats <<<'run mu-tool'
  assert_success
  for t in 'run iota-tool' 'run "$REPO_ROOT/.local/bin/lambda-tool"'; do
    run test_picked .config/hooks/pn.sh tests/x.bats <<<"$t"
    assert_failure
  done
  # A test that uses the pointer's variable itself keeps the line.
  run test_picked .config/hooks/pn.sh tests/x.bats <<<$'export PN_LIB="$REPO_ROOT/.config/hooks/pn.sh"\n. "$PN_LIB"'
  assert_success
}

@test "picker: a copy's destination is not a reference to the directory it names; its source is (ar-7619)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local c=.config/shared-hooks/zz-none.sh
  run test_picked "$c" tests/x.bats <<<'cp "$REPO_ROOT/.config/shared-hooks/claude-telemetry.sh" "$HOME/.config/shared-hooks/"'
  assert_failure
  run test_picked "$c" tests/x.bats <<<'mkdir -p d && ln -s "$REPO_ROOT/x.sh" "$HOME/.config/shared-hooks/"'
  assert_failure
  run test_picked "$c" tests/x.bats <<<'cp -r "$REPO_ROOT/.config/shared-hooks/" "$HOME/.config/"'
  assert_success
  run test_picked "$c" tests/x.bats <<<'ls "$HOME/.config/shared-hooks/"'
  assert_success
  run test_picked "$c" tests/x.bats <<<'cp a b && ls "$HOME/.config/shared-hooks/"'
  assert_success
}

# A changed script nothing sources runs as a command: one function changed in it still picks a test
# that runs a script which runs it by path (worktree-remove.sh runs worktree.sh, ar-4309).
@test "picker: a function change in a script that is run by path, not sourced, still picks through the one-level hop (ar-7619)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  _lib_add .local/src/tt/tt.sh 't_go() {' '  echo a' '}' '"$@"'
  _lib_add .local/bin/runner '"$HOME/.local/src/tt/tt.sh" "$@"'
  _file_change .local/src/tt/tt.sh 's/echo a/echo A/'
  run test_picked .local/src/tt/tt.sh tests/x.bats <<<'run "$REPO_ROOT/.local/bin/runner"'
  assert_success
}

# #4692 changed forge_marked in origin-repo.sh and picked 218 of 347 unit files (ar-8039). Three
# causes: a name a script defines is read as one function across every script (two tools' `main`),
# a word in a trailing comment is read as a call, and a lib 124 files source is followed through
# every caller of every caller.
@test "picker: a trailing comment that names a touched function is not a call; the same word as code is (ar-8039)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  _lib_add .local/lib/q.sh '. "$D/l.sh"' 'q_note() {' '  echo hi   # same as l_two' '}'
  _lib_add .local/bin/iota-tool '. "$D/../lib/q.sh"' 'q_note'
  _lib_add .local/lib/u.sh '. "$D/l.sh"' 'u_call() {' '  echo hi && l_two' '}'
  _lib_add .local/bin/kappa-tool '. "$D/../lib/u.sh"' 'u_call'
  _lib_change 's/echo two/echo TWO/'
  run _lib_picks iota-tool kappa-tool
  assert_output 'kappa-tool'
}

@test "picker: two scripts that each define main are two functions; a call in one does not touch the other (ar-8039)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  _lib_add .local/bin/lam-tool '. "$D/../lib/l.sh"' 'main() {' '  l_two' '}' 'main'
  _lib_add .local/bin/mu-tool '. "$D/../lib/l.sh"' 'main() {' '  echo plain' '}' 'main'
  _lib_change 's/echo two/echo TWO/'
  run _lib_picks lam-tool mu-tool
  assert_output 'lam-tool'
  run test_picked .local/lib/l.sh tests/x.bats <<<'run mu-tool'
  assert_failure
}

# A lib more than _TEST_PICK_HOT files source is followed to its direct callers only: gamma-tool
# reaches l_two through m_wrap, one hop further than beta-tool, and the same change with the limit
# raised picks it (the ar-7129 case above).
@test "picker: a lib many files source is followed to its direct callers, and a lib few files source to every depth (ar-8039)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R TEST_PICK_BASE=$BASE
  _lib_change 's/echo two/echo TWO/'
  _TEST_PICK_HOT=1
  run _lib_picks beta-tool gamma-tool
  assert_output 'beta-tool'
  _TEST_PICK_HOT=40
  run _lib_picks beta-tool gamma-tool
  assert_output $'beta-tool\ngamma-tool'
}

@test "picker: a tool lib of a lib many files source reaching a touched function picks that tool's own tests (ar-8039)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  _lib_add .local/src/my-tool/lib/w.sh '. "$D/../../../lib/l.sh"' 'w_run() {' '  l_two' '}'
  _lib_add .local/src/my-tool/my-tool '. "$D/lib/w.sh"' 'w_run'
  _lib_change 's/echo two/echo TWO/'
  _TEST_PICK_HOT=1
  run test_picked .local/lib/l.sh tests/unit/my_tool/x.bats <<<'run plain'
  assert_success
  run test_picked .local/lib/l.sh tests/unit/other_tool/x.bats <<<'run plain'
  assert_failure
  _TEST_PICK_HOT=40
  run test_picked .local/lib/l.sh tests/unit/my_tool/x.bats <<<'run plain'
  assert_failure
}

# nocomment() is hand-rolled: a `#` inside a quote, after a backslash, in `$#` or `${#a[@]}` is not a
# comment, so the call after it is still a call.
@test "picker: a '#' that is not a comment start does not hide the call after it (ar-8039)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  _lib_add .local/lib/v.sh '. "$D/l.sh"' 'v_a() {' '  echo "a # b" && l_two' '}' 'v_b() {' '  echo $# ${#x[@]} \# && l_two' '}' 'v_c() {' '  echo "it'"'"'s" # l_two' '}'
  _lib_add .local/bin/nu-tool '. "$D/../lib/v.sh"' 'v_a'
  _lib_add .local/bin/xi-tool '. "$D/../lib/v.sh"' 'v_b'
  _lib_add .local/bin/omi-tool '. "$D/../lib/v.sh"' 'v_c'
  _lib_change 's/echo two/echo TWO/'
  run _lib_picks nu-tool xi-tool omi-tool
  assert_output $'nu-tool\nxi-tool'
}

# A word a line only carries as data is no call (ar-9354): a jq program in a single quote, a
# multi-word string, the names after local or read, the arguments of a hyphenated command, a case
# label. Under the same words as code (a quote a shell runs, a `$(`, a one-word quote, the code
# after the closing quote, an arm's body) a call is still a call. Each data word put an edge to
# `gate` in fleet-dispatch's closure and picked most fleet_dispatch files.
@test "picker: a touched name carried as data is not a call; the same name as code is (ar-9354)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  local q="'" f t data=() code=() i=0
  # Each body is one function, called by one tool; @ splits its lines.
  for f in "jq -r $q@  .a | l_two@$q f" "jq -c $q@  l_two@$q f" 'echo "then l_two runs"' 'local a l_two' 'read -r l_two' \
    'git-thing l_two' 'case $1 in@  l_two) echo x ;;@esac'; do
    i=$((i + 1)); t=d$i-tool; data+=("$t")
    _lib_add .local/lib/d$i.sh '. "$D/l.sh"' "d$i() {" "${f//@/$'\n'}" '}'
    _lib_add .local/bin/$t ". \"\$D/../lib/d$i.sh\"" "d$i"
  done
  for f in "bash -c $q@  l_two@$q" "flock -w 1 f -c $q@  l_two@$q" 'echo "got $(l_two)"' '"l_two"' 'git-thing "$(l_two)"' \
    "jq -r $q@  .a@$q f; l_two" 'case $1 in@  go) l_two ;;@esac'; do
    i=$((i + 1)); t=c$i-tool; code+=("$t")
    _lib_add .local/lib/c$i.sh '. "$D/l.sh"' "c$i() {" "${f//@/$'\n'}" '}'
    _lib_add .local/bin/$t ". \"\$D/../lib/c$i.sh\"" "c$i"
  done
  _lib_change 's/echo two/echo TWO/'
  run _lib_picks "${data[@]}" "${code[@]}"
  assert_output "$(printf '%s\n' "${code[@]}")"
}

# The shapes the data rules must not swallow: a shell run on a line with a `$(`, a quote reopened as
# shell code, a `-c` on a continuation line, a call that closes a subshell. Its own case: one more
# sourcer would make l.sh hot (_TEST_PICK_HOT) and cut the depth the case above needs.
@test "picker: a quote a shell runs, or a call that closes a subshell, stays a call (ar-9354)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  local q="'" f t code=() i=0
  for f in "x=\$(date); bash -c ${q}l_two a$q" "jq -n $q@  .a@$q | bash -c $q@  l_two@$q" \
    "flock -w 1 f \\@  -c $q@  l_two@$q" '(@  cd /tmp@  l_two)'; do
    i=$((i + 1)); t=c$i-tool; code+=("$t")
    _lib_add .local/lib/c$i.sh '. "$D/l.sh"' "c$i() {" "${f//@/$'\n'}" '}'
    _lib_add .local/bin/$t ". \"\$D/../lib/c$i.sh\"" "c$i"
  done
  _lib_change 's/echo two/echo TWO/'
  run _lib_picks "${code[@]}"
  assert_output "$(printf '%s\n' "${code[@]}")"
}

# A lib in the change that few files source keeps the whole closure, even next to a hot one.
@test "picker: one small lib among the changed libs keeps every depth (ar-8039)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  _lib_add .local/lib/z.sh 'z_one() {' '  echo z' '}'
  _lib_add .local/bin/pi-tool '. "$D/../lib/z.sh"' 'z_one'
  TEST_PICK_BASE=$BASE
  sed -i 's/echo two/echo TWO/' "$R/.local/lib/l.sh"
  sed -i 's/echo z/echo Z/' "$R/.local/lib/z.sh"
  git -C "$R" -c user.name=t -c user.email=t@t commit -qam change
  _TEST_PICK_HOT=1
  run test_picked $'.local/lib/l.sh\n.local/lib/z.sh' tests/x.bats <<<'run gamma-tool'
  assert_success
  run test_picked .local/lib/l.sh tests/x.bats <<<'run gamma-tool'
  assert_failure
}

# A tool whose main is a verb dispatcher: `dd record` reaches cmd_record, `dd status` cmd_status. A
# change to cmd_record picked every test that names dd, 99 of the 112 fleet_dispatch files (ar-8506).
# _disp_repo adds the tool dd to the _lib_repo and makes that the base.
_disp_repo() {
  _lib_repo
  _TEST_PICK_REPO=$R
  mkdir -p "$R/.local/src/dd/lib"
  printf '%s\n' 'main() {' '  case "${1:-}" in' '    record) cmd_record "$@" ;;' '    status | st) cmd_status ;;' '  esac' '}' >"$R/.local/src/dd/lib/core.sh"
  printf '%s\n' 'cmd_record() {' '  echo rec' '}' 'cmd_status() {' '  echo st' '}' >"$R/.local/src/dd/lib/verbs.sh"
  printf '%s\n' '#!/usr/bin/env bash' '. "$D/lib/core.sh"' '. "$D/lib/verbs.sh"' 'if [ "${BASH_SOURCE[0]}" = "$0" ]; then main "$@"; fi' >"$R/.local/src/dd/dd"
  chmod +x "$R/.local/src/dd/dd"
  git -C "$R" add -A && git -C "$R" -c user.name=t -c user.email=t@t commit -qm dd
  BASE=$(git -C "$R" rev-parse HEAD) TEST_PICK_BASE=$BASE
}

@test "picker: a change a dispatcher verb reaches picks the tests that run that verb, not the ones that run another (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _disp_repo
  _file_change .local/src/dd/lib/verbs.sh 's/echo rec/echo REC/'
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd record'
  assert_success
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd status'
  assert_failure
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd st'
  assert_failure
}

@test "picker: a run of the tool the picker cannot read as a verb stays picked (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _disp_repo
  _file_change .local/src/dd/lib/verbs.sh 's/echo rec/echo REC/'
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd "$verb"'
  assert_success
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd'
  assert_success
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd newverb'
  assert_success
}

@test "picker: a change to a function every verb reaches picks every test that runs the tool (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _disp_repo
  printf '%s\n' 'shared() {' '  echo s' '}' >>"$R/.local/src/dd/lib/verbs.sh"
  sed -i 's/echo rec/shared/; s/echo st$/shared/' "$R/.local/src/dd/lib/verbs.sh"
  git -C "$R" -c user.name=t -c user.email=t@t commit -qam shared
  BASE=$(git -C "$R" rev-parse HEAD) TEST_PICK_BASE=$BASE
  _file_change .local/src/dd/lib/verbs.sh 's/echo s$/echo S/'
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd record'
  assert_success
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd status'
  assert_success
}

@test "picker: a test that only sources a guarded tool runs no verb, and one that calls the touched function is picked (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _disp_repo
  _file_change .local/src/dd/lib/verbs.sh 's/echo rec/echo REC/'
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'. "$ROOT/.local/src/dd/dd"; cmd_status'
  assert_failure
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'. "$ROOT/.local/src/dd/dd"; cmd_record'
  assert_success
}

@test "picker: a helper function that names the tool is read only when the test calls it (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _disp_repo
  _file_change .local/src/dd/lib/verbs.sh 's/echo rec/echo REC/'
  mkdir -p "$R/tests"
  printf '%s\n' 'setup() {' '  :' '}' 'rec_it() {' '  dd record' '}' 'st_it() {' '  dd status' '}' >"$R/tests/helper.bash"
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<$'load helper\n@test "a" {\n  st_it\n}'
  assert_failure
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<$'load helper\n@test "a" {\n  rec_it\n}'
  assert_success
}

@test "picker: a change that is only a trailing comment on a code line touches nothing; a changed code line does (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R TEST_PICK_BASE=$BASE
  _file_change .local/lib/l.sh 's/^  echo two$/  echo two # a note/'
  run _lib_picks
  assert_output ''
  _lib_change 's/echo two # a note/echo TWO # a note/'
  run _lib_picks beta-tool alpha-tool
  assert_output 'beta-tool'
}

@test "picker: a directory named only in a comment of a loaded helper is not a reference to it; named in code it is (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  mkdir -p "$R/tests/unit/zz" "$R/tests/unit/yy"
  printf '%s\n' '# shared by tests/unit/zz/*.bats' 'zz_help() { :; }' >"$R/tests/unit/yy/common.bash"
  git -C "$R" add -A && git -C "$R" -c user.name=t -c user.email=t@t commit -qm zz
  BASE=$(git -C "$R" rev-parse HEAD) TEST_PICK_BASE=$BASE
  run test_picked tests/unit/zz/changed.bats tests/unit/yy/other.bats <<<$'load common\n@test "a" {\n  zz_help\n}'
  assert_failure
  printf '%s\n' 'zz_dir() { ls tests/unit/zz/; }' >>"$R/tests/unit/yy/common.bash"
  run test_picked tests/unit/zz/changed.bats tests/unit/yy/other.bats <<<$'load common\n@test "a" {\n  zz_help\n}'
  assert_success
}

# agent-queue's entry has no main: a top-level `case` whose one arm lists most verbs and calls "cmd_$v".
# A change to cmd_move in a lib, and only a comment in the entry, picked no test that ran `agent-queue move` (ar-8506).
@test "picker: an entry with a top-level case and a computed call keeps every verb of that arm, and drops the other arms; its own comment change picks no run (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _lib_repo
  _TEST_PICK_REPO=$R
  mkdir -p "$R/.local/src/ee/lib"
  printf '%s\n' 'cmd_move() {' '  echo mv' '}' 'cmd_list() {' '  echo ls' '}' 'cmd_add() {' '  echo add' '}' >"$R/.local/src/ee/lib/verbs.sh"
  printf '%s\n' '#!/usr/bin/env bash' '# the entry' '. "$D/lib/verbs.sh"' 'case "${1:-}" in' '  add) shift; cmd_add "$@" ;;' '  list | move) v="$1"; shift; "cmd_$v" "$@" ;;' 'esac' >"$R/.local/src/ee/ee"
  chmod +x "$R/.local/src/ee/ee"
  git -C "$R" add -A && git -C "$R" -c user.name=t -c user.email=t@t commit -qm ee
  BASE=$(git -C "$R" rev-parse HEAD) TEST_PICK_BASE=$BASE
  sed -i 's/^# the entry$/# the entry, a note/' "$R/.local/src/ee/ee"
  sed -i 's/echo mv/echo MV/' "$R/.local/src/ee/lib/verbs.sh"
  git -C "$R" -c user.name=t -c user.email=t@t commit -qam change
  run test_picked $'.local/src/ee/ee\n.local/src/ee/lib/verbs.sh' tests/x.bats <<<'run ee move a'
  assert_success
  run test_picked $'.local/src/ee/ee\n.local/src/ee/lib/verbs.sh' tests/x.bats <<<'run ee list'
  assert_success
  run test_picked $'.local/src/ee/ee\n.local/src/ee/lib/verbs.sh' tests/x.bats <<<'run ee add'
  assert_failure
}

# fleet-dispatch's entry has its own `case` for a few verbs (run | kick | hosts | record) that sets a bound and
# falls through to main, whose arm for record calls the touched cmd_record. The entry's arm reaches nothing,
# so reading each dispatcher alone dropped `fleet-dispatch record`, the run of the test that failed on main (ar-8506).
@test "picker: a verb one dispatcher of the tool reaches stays picked though another dispatcher of it lists the verb and reaches nothing (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _disp_repo
  printf '%s\n' '#!/usr/bin/env bash' '. "$D/lib/core.sh"' '. "$D/lib/verbs.sh"' 'case "${1:-}" in' '  run | record) bound=1 ;;' 'esac' 'if [ "${BASH_SOURCE[0]}" = "$0" ]; then main "$@"; fi' >"$R/.local/src/dd/dd"
  git -C "$R" -c user.name=t -c user.email=t@t commit -qam entry
  BASE=$(git -C "$R" rev-parse HEAD) TEST_PICK_BASE=$BASE
  _file_change .local/src/dd/lib/verbs.sh 's/echo rec/echo REC/'
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd record'
  assert_success
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd run'
  assert_failure
}

@test "picker: a comment-only change to the entry does not hide a verb a changed lib reaches through main (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _disp_repo
  sed -i 's/^#!\/usr\/bin\/env bash$/&\n# the entry, a note/' "$R/.local/src/dd/dd"
  _file_change .local/src/dd/lib/verbs.sh 's/echo rec/echo REC/'
  run test_picked $'.local/src/dd/dd\n.local/src/dd/lib/verbs.sh' tests/x.bats <<<'run dd record'
  assert_success
  run test_picked $'.local/src/dd/dd\n.local/src/dd/lib/verbs.sh' tests/x.bats <<<'run dd status'
  assert_failure
  run test_picked .local/src/dd/dd tests/x.bats <<<'run dd record'
  assert_failure
}

@test "picker: a comment-only change to the entry still picks a test that reads the entry with sed or grep (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _disp_repo
  sed -i 's/^#!\/usr\/bin\/env bash$/&\n# the entry, a note/' "$R/.local/src/dd/dd"
  git -C "$R" -c user.name=t -c user.email=t@t commit -qam note
  run test_picked .local/src/dd/dd tests/x.bats <<<'run grep -c main "$ROOT/.local/src/dd/dd"'
  assert_success
  run test_picked .local/src/dd/dd tests/x.bats <<<'run sed -n 1p "$ROOT/.local/src/dd/dd"'
  assert_success
  run test_picked .local/src/dd/dd tests/x.bats <<<'run dd status'
  assert_failure
}

@test "picker: an entry arm that rewrites the arguments hides no verb, and a word like --case in an arm is no case (ar-8506)" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  _disp_repo
  sed -i 's/^if \[ "\${BASH_SOURCE/case "${1:-}" in kick) set -- record ;; esac\n&/' "$R/.local/src/dd/dd"
  git -C "$R" -c user.name=t -c user.email=t@t commit -qam alias
  BASE=$(git -C "$R" rev-parse HEAD) TEST_PICK_BASE=$BASE
  _file_change .local/src/dd/lib/verbs.sh 's/echo rec/echo REC/'
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd kick'
  assert_success
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd status'
  assert_failure
  sed -i 's/^    status | st) cmd_status ;;$/    list) ls .\/case.d --case-x ;;\n&/' "$R/.local/src/dd/lib/core.sh"
  git -C "$R" -c user.name=t -c user.email=t@t commit -qam flag
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd status'
  assert_failure
  run test_picked .local/src/dd/lib/verbs.sh tests/x.bats <<<'run dd record'
  assert_success
}

# ar-9359: the pick's file walk is forks, and the per-character awk of uncomment was 40% of it.
@test "uncomment: a line with no # passes through, one with a trailing comment is cut, a quoted # stays" {
  . "$REPO_ROOT/.local/lib/uncomment.sh"
  run uncomment <<<$'# whole line\nrun a "b # c" d\nrun e # tail\nplain\\ text\n  # indented'
  assert_success
  assert_output $'run a "b # c" d\nrun e \nplain\\ text'
}

# The hop's reading of a script is kept for one change list; a new list reads the file again.
@test "picker: the one-level hop keeps a script's text for one change list and reads it again for the next" {
  . "$REPO_ROOT/.local/lib/test-pick.sh"
  local repo="$BATS_TEST_TMPDIR/repo" t='run "$REPO_ROOT/scripts/tool.sh"'
  mkdir -p "$repo/scripts"
  printf 'x .local/src/tmux/worktree.sh\n' >"$repo/scripts/tool.sh"
  _TEST_PICK_REPO=$repo test_picked .local/src/tmux/worktree.sh tests/x.bats <<<"$t"
  printf 'x .local/src/tmux/other.sh\n' >"$repo/scripts/tool.sh"
  _TEST_PICK_REPO=$repo test_picked .local/src/tmux/other.sh tests/x.bats <<<"$t"
  # The same list again reads the kept text, not the file: with the script gone it still picks.
  rm "$repo/scripts/tool.sh"
  _TEST_PICK_REPO=$repo test_picked .local/src/tmux/other.sh tests/x.bats <<<"$t"
}
