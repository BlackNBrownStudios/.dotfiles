#!/usr/bin/env bats
# hand_methods.py: the PreToolUse guard that denies a hand-typed form a skill's metadata.replaces
# names. Every allow case is the negative control for the deny case above it.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO="$BATS_TEST_DIRNAME/../.."
  GUARD="$REPO/.claude/hooks/hand_methods.py"
  export CLAUDE_SKILLS="$BATS_TEST_TMPDIR/skills" XDG_CACHE_HOME="$BATS_TEST_TMPDIR/cache"
  mkdir -p "$CLAUDE_SKILLS"
  # The real row this PR moved out of block-poll.py, read from the skill that owns it.
  ln -s "$REPO/.claude/skills/ops/gh-workflows" "$CLAUDE_SKILLS/gh-workflows"
  mkdir -p "$CLAUDE_SKILLS/fixture"
  cat >"$CLAUDE_SKILLS/fixture/SKILL.md" <<'EOF'
---
name: fixture
description: test fixture
metadata:
  replaces:
    - match: '\s-executeMethod\s'
      use: scripts/authoring/unity-method.sh <Method>
      where: unity-core-playground
      unless: 'cd [^;&|]*asset-library'
      why: a bare -batchmode skips the run slots
    - match: 'affected-classes\.py'
      use: scripts/test/gate-and-land.sh
      where: nowhere
    - match: '(unclosed'
      use: broken row, skipped
---
body
EOF
}

run_guard() { # <command> [cwd] [background]
  jq -nc --arg c "$1" --arg d "${2:-/tmp}" --argjson b "${3:-false}" \
    '{tool_name:"Bash", cwd:$d, tool_input:{command:$c, run_in_background:$b}}' | python3 "$GUARD"
}

# the reason leads with the hook's name: session-outcomes counts a denial by it (guards)
denied() { assert_success; assert_output --partial '"permissionDecision": "deny"'; assert_output --partial '"permissionDecisionReason": "hand-methods: '; }
allowed() { assert_success; assert_output ""; }

@test "gh run watch is denied, foreground or background, and names agent-land and gh-run-wait" {
  run run_guard 'gh run watch 123456 --exit-status'
  denied
  assert_output --partial 'agent-land <N>'
  assert_output --partial 'gh-run-wait <run-id>'
  assert_output --partial 'gh-workflows'
  run run_guard 'cd x && gh run watch' /tmp true
  denied
  run run_guard "bash -c 'gh run watch 1'"
  denied
}

@test "gh pr checks --watch is denied, foreground or background; one read of the checks is allowed (ar-11002)" {
  run run_guard 'timeout 590 gh pr checks 12 -R o/r --watch --fail-fast 2>&1 | tail -5'
  denied
  assert_output --partial 'gh-run-wait <run-id>'
  run run_guard 'gh pr checks --watch 12' /tmp true
  denied
  run run_guard 'gh -R o/r pr checks 12 --watch'
  denied
  run run_guard 'gh --repo=o/r run watch 5'
  denied
  run run_guard 'gh pr checks 12 2>&1 --watch'
  denied
  run run_guard 'gh pr checks 12 && foo --watch'
  allowed
  run run_guard 'gh pr checks 12'
  allowed
  run run_guard 'gh pr checks 12 | grep -- --watch'
  allowed
  run run_guard 'git commit -m "deny gh pr checks 12 --watch"'
  allowed
}

@test "gh run view, gh run list, a quoted pgrep pattern and a commit message are allowed" {
  run run_guard "pgrep -fc 'gh run watch'"
  allowed
  run run_guard 'gh run view 123456 --log-failed | tail -n 40'
  allowed
  run run_guard 'gh run list --limit 5'
  allowed
  run run_guard 'git commit -m "deny gh run watch"'
  allowed
}

@test "gh run rerun and gh api .../rerun are denied unless the command names the infra fault" {
  run run_guard 'gh run rerun 1 --failed'
  denied
  assert_output --partial 'fix-ci'
  assert_output --partial '# infra: <fault>'
  run run_guard 'gh api -X POST repos/o/r/actions/runs/1/rerun-failed-jobs'
  denied
  run run_guard 'gh api -X POST repos/o/r/actions/jobs/2/rerun'
  denied
  run run_guard 'cd x && gh run rerun 1'
  denied
  # a quoted endpoint, a query string and a path-qualified gh do not slip past
  run run_guard 'gh api -X POST "repos/$R/actions/runs/$ID/rerun-failed-jobs"'
  denied
  run run_guard "gh api 'repos/o/r/actions/runs/1/rerun' --method POST"
  denied
  run run_guard 'gh api -X POST repos/o/r/actions/runs/1/rerun?x=1'
  denied
  run run_guard '/usr/bin/gh run rerun 1'
  denied
  # a quoted plain word is bare to the kill rows, but the rerun row still reads it as a quoted endpoint (ar-4588)
  run run_guard "gh api 'user' -X POST"
  denied
  run run_guard "gh api -X POST 'graphql'"
  denied
  # a bare marker with no fault, and a marker inside quotes, are not a named fault
  run run_guard 'gh run rerun 1 --failed  # infra:'
  denied
  run run_guard "echo '# infra: runner lost'; gh run rerun 1"
  denied
  # a retitle marker clears only a whole-run rerun, and only with both titles (ar-10908)
  run run_guard 'gh run rerun 1 --failed  # retitle: chore -> fix'
  denied
  run run_guard 'gh run rerun 1 --job 2  # retitle: chore -> fix'
  denied
  run run_guard 'gh run rerun 1 -j 2  # retitle: chore -> fix'
  denied
  run run_guard 'gh run rerun 1 --failed; gh run rerun 2  # retitle: chore -> fix'
  denied
  run run_guard 'gh run rerun 1 --failed && gh run rerun 2  # retitle: chore -> fix'
  denied
  run run_guard 'gh run rerun 1  # retitle:'
  denied
  run run_guard 'gh run rerun 1  # retitle: chore'
  denied
  run run_guard "echo '# retitle: chore -> fix'; gh run rerun 1"
  denied
  run run_guard 'gh api -X POST repos/o/r/actions/runs/1/rerun  # retitle: chore -> fix'
  denied
}

@test "a whole-run rerun that names its retitle is allowed" {
  run run_guard 'gh run rerun 1  # retitle: chore -> fix'
  allowed
  run run_guard 'gh run rerun 1 -R o/r  # retitle: chore(x): a -> fix(x): a'
  allowed
}

@test "a rerun that names its infra fault, and gh run view or a quoted mention, are allowed" {
  run run_guard 'gh run rerun 1 --failed  # infra: runner lost'
  allowed
  run run_guard 'gh api -X POST repos/o/r/actions/runs/1/rerun-failed-jobs # infra: registry 503'
  allowed
  run run_guard 'gh run view 1 --log-failed | tail -n 40'
  allowed
  run run_guard 'gh api repos/o/r/actions/runs/1'
  allowed
  run run_guard 'gh api repos/o/r/contents/rerun'
  allowed
  run run_guard 'gh api -X POST repos/o/r/issues/1/comments -f body="rerun"'
  allowed
  run run_guard 'git commit -m "no blind gh run rerun"'
  allowed
}

@test "gh run cancel and gh api .../runs/<id>/cancel are denied unless the command says own or stuck" {
  run run_guard 'gh run cancel 1'
  denied
  run run_guard 'for r in $(gh run list -q ".[].databaseId"); do gh run cancel "$r"; done'
  denied
  run run_guard 'gh api -X POST repos/o/r/actions/runs/1/cancel'
  denied
  run run_guard 'gh api -X POST repos/o/r/actions/runs/1/force-cancel'
  denied
  run run_guard '/usr/bin/gh run cancel 1 # own:'
  denied
  run run_guard 'gh run cancel 1 -R o/r'
  denied
  run run_guard 'gh -R o/r run cancel 1'
  denied
  run run_guard 'gh --repo=o/r run cancel 1'
  denied
  run run_guard 'gh api -X POST "repos/o/r/actions/runs/1/cancel"'
  denied
}

@test "the cancel denial carries its full why" {
  run run_guard 'gh run cancel 1'
  denied
  assert_output --partial 'ar-3299'
}

@test "a cancel that names its own superseded run or a stuck step is allowed; view and quoted mentions are too" {
  run run_guard 'gh run cancel 1  # own: #2526 superseded'
  allowed
  run run_guard 'gh api -X POST repos/o/r/actions/runs/1/cancel # stuck: Run tests, 40 min'
  allowed
  run run_guard 'gh run cancel 12 -R o/r # own: 2526'
  allowed
  run run_guard 'gh run view 1'
  allowed
  run run_guard 'gh api repos/o/r/actions/runs/1'
  allowed
  run run_guard 'git commit -m "never gh run cancel another PR"'
  allowed
}

# Stub git and gh on PATH: each logs its args; git exits $1 (2: no such ref, 0: live, 128: no
# access), gh prints $2 as the run's "<event>\t<head branch>".
REF=gh-readonly-queue/main/pr-42-0123abc
stub_live() { # <git rc> [gh output]
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/bin/sh\necho "git $*" >>"%s/calls.log"\nexit %s\n' "$BATS_TEST_TMPDIR" "$1" >"$BATS_TEST_TMPDIR/bin/git"
  printf '#!/bin/sh\necho "gh $*" >>"%s/calls.log"\nprintf "%%b\\n" "%s"\n' "$BATS_TEST_TMPDIR" "${2:-merge_group\\t$REF}" >"$BATS_TEST_TMPDIR/bin/gh"
  chmod +x "$BATS_TEST_TMPDIR/bin/git" "$BATS_TEST_TMPDIR/bin/gh"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  rm -f "$BATS_TEST_TMPDIR/calls.log"
}

@test "a dead-queue-ref cancel passes when its ref is gone and the run is that ref's merge_group run" {
  stub_live 2
  run run_guard "gh run cancel 7 -R O/r  # dead-queue-ref: $REF"
  allowed
  run cat "$BATS_TEST_TMPDIR/calls.log"
  assert_line --index 0 "git ls-remote --exit-code https://github.com/o/r refs/heads/$REF"
  assert_line --index 1 "gh api repos/o/r/actions/runs/7 --jq [.event, .head_branch] | @tsv"
  stub_live 2
  run run_guard "gh api -X POST repos/o/r/actions/runs/7/cancel # dead-queue-ref: refs/heads/$REF"
  allowed
}

@test "a dead-queue-ref cancel is still denied when the ref exists or the run is another one" {
  stub_live 0
  run run_guard "gh run cancel 7 -R o/r  # dead-queue-ref: $REF"
  denied
  assert_output --partial 'exited 0: the ref is live'
  run cat "$BATS_TEST_TMPDIR/calls.log"
  assert_output "git ls-remote --exit-code https://github.com/o/r refs/heads/$REF"
  stub_live 128
  run run_guard "gh run cancel 7 -R o/r  # dead-queue-ref: $REF"
  denied
  assert_output --partial 'exited 128'
  # the ref is gone, but run 7 is a pull_request run, or another queue entry's
  stub_live 2 'pull_request\tfeature'
  run run_guard "gh run cancel 7 -R o/r  # dead-queue-ref: $REF"
  denied
  assert_output --partial 'not the merge_group run of'
  stub_live 2 'merge_group\tgh-readonly-queue/main/pr-43-fff'
  run run_guard "gh run cancel 7 -R o/r  # dead-queue-ref: $REF"
  denied
}

@test "a dead-queue-ref cancel that does not pin one run on one named repo never reaches the network" {
  stub_live 2
  for c in \
    'gh run cancel 7 -R o/r  # dead-queue-ref: main' \
    'gh run cancel 7 -R o/r  # dead-queue-ref: gh-readonly-queue/main/pr-42' \
    "gh run cancel 7 -R o/r  # dead-queue-ref: $REF." \
    'gh run cancel 7 -R o/r  # dead-queue-ref:' \
    "gh run cancel 7  # dead-queue-ref: $REF" \
    "gh run cancel 6 -R o/r; gh run cancel 7 -R o/r  # dead-queue-ref: $REF" \
    $'gh run cancel 6 -R o/r\ngh run cancel 7 -R o/r  # dead-queue-ref: '"$REF" \
    'for r in 6 7; do gh run cancel "$r" -R o/r; done  # dead-queue-ref: '"$REF" \
    "gh run cancel 7 -R o/r  # dead-queue-ref: $REF -R o/s" \
    "GH_HOST=ghe.example gh run cancel 7 -R o/r  # dead-queue-ref: $REF"; do
    run run_guard "$c"
    denied
  done
  [ ! -e "$BATS_TEST_TMPDIR/calls.log" ]
}

@test "the replay reader excuses a well-formed dead-queue-ref cancel, offline, and keeps a malformed one" {
  stub_live 0
  count() { python3 -c 'import sys; sys.path.insert(0, sys.argv[1]); import hand_methods as h
print(len(h.matches(sys.argv[2], "/tmp", h.load_rules())))' "$REPO/.claude/hooks" "$1"; }
  run count "gh run cancel 7 -R o/r # dead-queue-ref: $REF"
  assert_output 0
  run count 'gh run cancel 7 -R o/r # dead-queue-ref: x'
  assert_output 1
  [ ! -e "$BATS_TEST_TMPDIR/calls.log" ]
}

@test "an unless_live that is not a known check name is a row problem, not a crash" {
  run python3 -c 'import sys; sys.path.insert(0, sys.argv[1]); import hand_methods as h
print(h.row_problems({"match": "x", "use": "y", "unless_live": ["dead-queue-ref"]}))' "$REPO/.claude/hooks"
  assert_success
  assert_output --partial 'unless_live must be one of dead-queue-ref'
}

@test "a substitution inside single quotes is literal; one inside double quotes runs" {
  run run_guard "git commit -m 'drop \`gh run watch\` and \$(gh run watch)'"
  allowed
  run run_guard 'echo "$(gh run watch 1)"'
  denied
  run run_guard 'echo `gh run watch 1`'
  denied
}

@test "frontmatter ends only at a line that is exactly ---, CRLF too" {
  printf -- '---\r\nname: crlf\r\ndescription: x\r\nmetadata:\r\n  replaces:\r\n    - match: zzcrlf\r\n      use: y\r\n---\r\nbody\r\n' > "$CLAUDE_SKILLS/fixture/SKILL.md"
  run python3 "$GUARD" --list
  assert_output --partial 'fixture#1'
  printf -- '---\nname: f\ndescription: x\nmetadata:\n  replaces:\n    - match: zzdash\n      use: y\n      why: "----"\n---\n' > "$CLAUDE_SKILLS/fixture/SKILL.md"
  run python3 "$GUARD" --check "$CLAUDE_SKILLS/fixture/SKILL.md"
  assert_output ""
  run python3 "$GUARD" --list
  assert_output --partial 'zzdash'
}

@test "a rebuild that could not read a skill is not cached, so the next call retries" {
  chmod 000 "$CLAUDE_SKILLS/fixture/SKILL.md"
  run run_guard 'gh run watch 1'
  denied
  run bash -c 'ls "$XDG_CACHE_HOME"/claude-hooks/replaces-*.json'
  assert_failure
  chmod 644 "$CLAUDE_SKILLS/fixture/SKILL.md"
  run run_guard 'U -batchmode -executeMethod A.B.C' /x/unity-core-playground
  denied
  run bash -c 'ls "$XDG_CACHE_HOME"/claude-hooks/replaces-*.json'
  assert_success
}

@test "where scopes a row to a working directory" {
  run run_guard 'U -batchmode -executeMethod A.B.C -quit' /home/u/.worktrees/unity-core-playground-x
  denied
  assert_output --partial 'unity-method.sh'
  assert_output --partial 'Why: a bare -batchmode skips the run slots'
  run run_guard 'U -batchmode -executeMethod A.B.C -quit' /home/u/dev/other-game
  allowed
}

@test "a playground run cancel goes through gh-run-cancel.sh, even with own or stuck" {
  ln -s "$REPO/.claude/skills/ops/playground-headless-test" "$CLAUDE_SKILLS/playground-headless-test"
  run run_guard 'gh run cancel 46041044210 # own: ucp-1456 superseded by 285c' /home/u/.worktrees/unity-core-playground-agent-3
  denied
  assert_output --partial 'gh-run-cancel.sh'
  run run_guard 'gh api -X POST repos/{owner}/{repo}/actions/runs/1/cancel # stuck: Run tests' /x/unity-core-playground
  denied
  run run_guard 'gh run cancel 45277619723 -R org/unity-core-playground # own: 9acd867773' /tmp
  denied
  run run_guard 'gh -R org/unity-core-playground run cancel 1 # own: #2' /tmp
  denied
  run run_guard 'gh api -X POST repos/org/unity-core-playground/actions/runs/1/cancel # own: #2' /tmp
  denied
  run run_guard 'scripts/test/gh-run-cancel.sh 1 "superseded by 285c"' /x/unity-core-playground
  allowed
  run run_guard 'gh run cancel 1 -R o/other # own: #2' /tmp
  allowed
  run run_guard 'GH_REPO=org/unity-core-playground gh run cancel 1 # own: #2' /tmp
  denied
  run run_guard 'cd ~/dev/unity-core-playground && gh run cancel 1 # own: x' /tmp
  denied
  run run_guard 'gh run cancel 1 -Rorg/unity-core-playground # own: #2' /tmp
  denied
  run run_guard 'gh --repo=org/unity-core-playground run cancel 1' /tmp
  denied
  run run_guard 'gh api -X POST repos/{owner}/{repo}/actions/runs/1/force-cancel' /x/unity-core-playground
  denied
  run run_guard 'gh run cancel 1 # own: #2' /home/u/.worktrees/other
  allowed
  run run_guard 'gh run cancel 9 -R o/other # own: #1' /x/unity-core-playground
  allowed
  run run_guard 'gh workflow run cancel.yml --ref x' /x/unity-core-playground
  allowed
  run run_guard 'gh run view 1 --json status' /x/unity-core-playground
  allowed
}

@test "unless lets a named exception through" {
  run run_guard 'cd ~/.worktrees/asset-library-fx && U -batchmode -executeMethod A.B.C' /x/unity-core-playground
  allowed
}

@test "a grep for the form is not the form" {
  run run_guard 'grep -n " -executeMethod " scripts/x.sh' /x/unity-core-playground
  allowed
}

@test "a row scoped elsewhere and an invalid row never deny" {
  run run_guard 'scripts/test/affected-classes.py "$b" HEAD > Logs/classes.txt'
  allowed
  run run_guard 'echo (unclosed'
  allowed
}

@test "--list prints the valid rows and skips the invalid one" {
  run python3 "$GUARD" --list
  assert_success
  assert_output --partial 'gh-workflows#1'
  assert_output --partial 'fixture#1'
  assert_output --partial 'fixture#2'
  refute_output --partial 'fixture#3'
}

@test "the cache follows a SKILL.md edit" {
  run run_guard 'scripts/test/affected-classes.py x' /tmp
  allowed
  sed -i '/where: nowhere/d' "$CLAUDE_SKILLS/fixture/SKILL.md"
  touch -d '+1 second' "$CLAUDE_SKILLS/fixture/SKILL.md"
  run run_guard 'scripts/test/affected-classes.py x' /tmp
  denied
}

@test "fail-open: bad input, no skills dir, a non-Bash tool" {
  run bash -c "echo 'not json' | python3 '$GUARD'"
  allowed
  run bash -c "CLAUDE_SKILLS=/nonexistent; export CLAUDE_SKILLS; jq -nc '{tool_name:\"Bash\",tool_input:{command:\"gh run watch\"}}' | python3 '$GUARD'"
  allowed
  run bash -c "jq -nc '{tool_name:\"Read\",tool_input:{file_path:\"gh run watch\"}}' | python3 '$GUARD'"
  allowed
}

@test "a row with an old key (setting:, mode:) is invalid, and an old hook.<name>.MODE off override skips no row (ar-11682)" {
  export SETTINGS_REGISTRY="$REPO/tests/fixtures/settings/settings.json" SETTINGS_OVERRIDES="$BATS_TEST_TMPDIR/overrides"
  cat >"$CLAUDE_SKILLS/fixture/SKILL.md" <<'EOS'
---
name: fixture
description: test fixture
metadata:
  replaces:
    - match: 'run-everything'
      use: let CI run it
    - match: 'old-setting'
      use: x
      setting: test-suite
    - match: 'old-key'
      use: x
      mode: deny
---
body
EOS
  run run_guard 'run-everything now'
  denied
  run run_guard 'old-setting now'
  allowed
  run run_guard 'old-key now'
  allowed
  printf 'hook.test-suite.MODE|off|0||t\nhook.hand-methods.MODE|off|0||t\n' > "$SETTINGS_OVERRIDES"
  run run_guard 'run-everything now'
  denied
}

# The one-shot writes: row over a throwaway HOME, so the store is real and empty.
plan_rows() {
  ln -s "$REPO/.claude/skills/workstreams/one-shot" "$CLAUDE_SKILLS/one-shot"
  export HOME="$BATS_TEST_TMPDIR/home"
  mkdir -p "$HOME/.agent/plans/dotfiles" "$HOME/.agent/plans/_live"
}

@test "a .md put at the top of the plan store by redirect or tee is denied (ar-9974)" {
  plan_rows
  for c in $'cat > ~/.agent/plans/ar-1-pr.md <<\'E\'\nbody\nE' 'cat > "$HOME/.agent/plans/a.md"' \
    "echo x >>'$HOME/.agent/plans/a.md'" 'echo x >| $HOME/.agent/plans/a.md' 'echo x >& ~/.agent/plans/a.md' \
    'echo x | tee /tmp/body.md "${HOME}/.agent/plans/a.md"' 'cat > ~/.agent/plans/pr-$(date +%s).md' \
    'cat > ~/.agent/plans/pr-`date +%F`.md' 'cd ~/.agent/plans && cat > a.md' "bash -c 'echo x > ~/.agent/plans/a.md'" \
    $'# the body, it\'s long\ncat > ~/.agent/plans/a.md' 'echo "$body">"$HOME/.agent/plans/a.md"' '(cat x)>~/.agent/plans/a.md'; do
    echo "$c"
    run run_guard "$c"
    denied
    assert_output --partial 'one-shot'
    assert_output --partial '~/.claude/plans/<slug>.md'
  done
  run run_guard 'echo x > a.md' "$HOME/.agent/plans"
  denied
}

@test "a plan write below the top, another store, a non-md, a read and a move out of the top all pass" {
  plan_rows
  for c in 'cat > ~/.agent/plans/dotfiles/ar-1.md' 'echo x >> ~/.agent/plans/_live/ar-1.md' \
    'echo x > ~/.agent/plans/$(basename "$PWD")/ar-1.md' 'echo x > ~/.agent/plans/list.txt' \
    'echo x > /tmp/fx/.agent/plans/a.md' 'grep ">" ~/.agent/plans/note.md' 'cat ~/.agent/plans/note.md > /tmp/note.md' \
    'mv -n ~/.agent/plans/note.md ~/.agent/plans/_archive/_root/note.md' 'git commit -m "no > ~/.agent/plans/x.md"' \
    'echo hi # later (maybe > ~/.agent/plans/a.md)' \
    $'gh pr create --body "$(cat <<\'E\'\necho x > ~/.agent/plans/x.md\nE\n)"'; do
    echo "$c"
    run run_guard "$c"
    allowed
  done
}

@test "the Write tool cannot put a .md at the top of the plan store either" {
  plan_rows
  write() { jq -nc --arg p "$1" '{tool_name:"Write", cwd:"/tmp", tool_input:{file_path:$p, content:"x"}}' | python3 "$GUARD"; }
  run write "$HOME/.agent/plans/ar-1-note.md"
  denied
  run write "$HOME/.agent/plans/dotfiles/ar-1.md"
  allowed
  run jq -r '.hooks.PreToolUse[] | select(.matcher == "Write") | .hooks[].command' "$REPO/.claude/fleet/settings.json"
  assert_output 'python3 ~/.claude/hooks/hand_methods.py || true'
}

@test "a row takes one of match and writes" {
  run python3 -B -c 'import sys; sys.path.insert(0, sys.argv[1]); import hand_methods as h
print(h.row_problems({"match": "x", "writes": "~/a/*.md", "use": "y"}), h.row_problems({"use": "y"}))
print(h.row_problems({"writes": "*.md", "use": "y"}), h.row_problems({"writes": "~/*/x.md", "use": "y"}))' "$REPO/.claude/hooks"
  assert_line "['replaces row needs one non-empty match or writes'] ['replaces row needs one non-empty match or writes']"
  assert_line "['replaces writes must be an absolute or ~/ folder, then a name glob'] ['replaces writes must be an absolute or ~/ folder, then a name glob']"
}

@test "a row reads a tmux pane payload only with panes: true, so a nudge that names a form passes (ar-11974)" {
  mkdir -p "$CLAUDE_SKILLS/panes"
  printf '%s\n' '---' 'name: panes' 'description: test fixture' 'metadata:' '  replaces:' \
    "    - match: '(?:^|\\s)paned-form(?:\\s|\$)'" '      panes: true' '      use: the paned tool' '---' >"$CLAUDE_SKILLS/panes/SKILL.md"
  run run_guard "tmux send-keys -t x 'paned-form now' Enter"
  denied
  run run_guard "tmux new-window -t s 'paned-form now'"
  denied
  run run_guard "tmux send-keys -t w 'stop using gh run watch, use gh-run-wait' Enter"
  allowed
  run run_guard "tmux send-keys -t x 'ls' Enter"
  allowed
}

@test "a row with inline: true reads a shell payload together with the command that runs it" {
  cat >"$CLAUDE_SKILLS/fixture/SKILL.md" <<'EOS'
---
name: fixture
description: test fixture
metadata:
  replaces:
    - match: 'box-run\s[^;&|\n]*?(?:sh -c\s+\x02(?:[^\x03]*[;&|(\x02])?\s*)?crunch\b'
      inline: true
      use: x
    - match: 'plain-run\s[^;&|\n]*sh -c [^;&|\n]*crunch'
      use: x
    - match: 'old-run'
      inline: yes please
      use: x
---
body
EOS
  run run_guard 'box-run crunch'
  denied
  run run_guard "box-run sh -c 'cd /x && crunch y'"
  denied
  run run_guard "bash -c \"box-run sh -c 'crunch y'\""
  denied
  run run_guard "box-run /bin/sh -c 'crunch y'"
  denied
  run run_guard "bash -euo pipefail -c 'box-run crunch'"
  denied
  # the payload ends at its quote: the same word after it, in another command, is not in the box
  run run_guard "box-run sh -c 'ls' | crunch"
  allowed
  run run_guard "box-run sh -c 'ls'; sh -c 'crunch'"
  allowed
  run run_guard "box-run sh -c 'echo crunched'"
  allowed
  # a row without the key still reads each payload only on its own
  run run_guard "plain-run sh -c 'crunch y'"
  allowed
  run run_guard 'old-run now'
  allowed
  run python3 "$GUARD" --check "$CLAUDE_SKILLS/fixture/SKILL.md"
  assert_output --partial 'replaces inline must be true, or left out'
}

@test "panes takes a boolean" {
  run python3 -B -c 'import sys; sys.path.insert(0, sys.argv[1]); import hand_methods as h
print(h.row_problems({"match": "x", "use": "y", "panes": "yes"}), h.row_problems({"match": "x", "use": "y", "panes": True}))' "$REPO/.claude/hooks"
  assert_output "['replaces panes must be true or false'] []"
}
