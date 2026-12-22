#!/usr/bin/env bats
# stop-checks.d/10-git-workflow.sh: unpushed commits block a Stop, except while this
# session's own background run is still going. A live run is a process holding the run's
# output file open (<tmp>/claude-<uid>/<cwd>/<session>/tasks/<id>.output); the tests hold
# one open from the test process itself, so nothing sleeps and nothing is left running.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  CHECK="$REPO_ROOT/.claude/hooks/stop-checks.d/10-git-workflow.sh"
  # No network: the open-PR lookup finds nothing.
  gh_script 'exit 1'

  git init -q --bare "$SANDBOX/origin.git"
  REPO="$SANDBOX/repo"
  git clone -q "$SANDBOX/origin.git" "$REPO" 2>/dev/null
  git -C "$REPO" config user.email t@example.com
  git -C "$REPO" config user.name tester
  git -C "$REPO" checkout -q -b main
  echo one > "$REPO/a.txt"
  git -C "$REPO" add a.txt
  git -C "$REPO" commit -qm one
  git -C "$REPO" push -q -u origin main 2>/dev/null
  git -C "$REPO" checkout -q -b feat/x
  git -C "$REPO" push -q -u origin feat/x 2>/dev/null
  echo two >> "$REPO/a.txt"
  git -C "$REPO" commit -qam two         # one commit the remote does not have

  TASKS="$SANDBOX/claude-1000/-repo"
  # The check scans every process, and bats runs these tests in parallel, so each test's
  # session ids are its own: a run held by a sibling test must not match.
  S1="s1-$BATS_TEST_NUMBER-$$" S2="s2-$BATS_TEST_NUMBER-$$"
}

# hold <session> -- this test process holds a background run's output file open.
hold() {
  mkdir -p "$TASKS/$1/tasks"
  exec 9>"$TASKS/$1/tasks/bq1.output"
}

teardown() { exec 9>&- 2>/dev/null || true; }

check() { cd "$REPO" && STOP_SESSION_ID="${1:-}" run --separate-stderr bash "$CHECK"; }

@test "unpushed commits block with no background run" {
  check "$S1"
  assert_failure 2
  [[ "$stderr" == *"FAILED: Branch 'feat/x' has 1 unpushed commit(s)"* ]]
}

@test "unpushed commits only warn while this session's background run is live" {
  hold "$S1"
  check "$S1"
  assert_failure 1
  [[ "$stderr" == *"a background run of this session is still going"* ]]
  [[ "$stderr" != *FAILED* ]]
}

@test "another session's live run does not excuse this one" {
  hold "$S2"
  check "$S1"
  assert_failure 2
}

@test "a closed output file is a finished run" {
  hold "$S1"
  exec 9>&-
  check "$S1"
  assert_failure 2
}

@test "with no session id it blocks as before" {
  hold "$S1"
  check ''
  assert_failure 2
}

@test "a pushed branch passes" {
  git -C "$REPO" push -q 2>/dev/null
  check "$S1"
  assert_success
}

# item_session [lost] -- this is queue item fix-x's session: agent-queue is a stub that shows the item
# (with `lost:` set to the given value) and logs each set; store-sync is a stub that logs its call.
item_session() {
  export AGENT_QUEUE_ITEM=fix-x
  jq -n --arg lost "${1:-}" '{slug: "fix-x", state: "running"} + (if $lost == "" then {} else {lost: $lost} end)' > "$SANDBOX/item.json"
  printf '#!/usr/bin/env bash\ncase "$1" in show) cat %q ;; set) echo "agent-queue $*" >> %q ;; esac\n' "$SANDBOX/item.json" "$SANDBOX/calls.log" > "$SANDBOX/bin/agent-queue"
  printf '#!/bin/sh\necho "store-sync $*" >> %q\n' "$SANDBOX/calls.log" > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/store-sync"
  : > "$SANDBOX/calls.log"
}

@test "a queue item's session pushes the turn's commits and records the branch on its item" {
  item_session
  check "$S1"
  assert_success
  [[ "$stderr" == *"Pushed Branch 'feat/x' has 1 unpushed commit(s) to origin/feat/x for queue item fix-x"* ]]
  [ "$(git -C "$SANDBOX/origin.git" rev-parse feat/x)" = "$(git -C "$REPO" rev-parse HEAD)" ]
  grep -qxF "agent-queue set fix-x branch=feat/x@$(git -C "$REPO" rev-parse HEAD)" "$SANDBOX/calls.log"
  grep -qxF "store-sync --now" "$SANDBOX/calls.log"
}

@test "a queue item's branch with no upstream is pushed to origin under its own name and tracks it" {
  item_session
  git -C "$REPO" checkout -q -b feat/y
  check "$S1"
  assert_success
  [ "$(git -C "$SANDBOX/origin.git" rev-parse feat/y)" = "$(git -C "$REPO" rev-parse HEAD)" ]
  [ "$(git -C "$REPO" rev-parse --abbrev-ref '@{upstream}')" = origin/feat/y ]
  grep -qxF "agent-queue set fix-x branch=feat/y@$(git -C "$REPO" rev-parse HEAD)" "$SANDBOX/calls.log"
}

@test "the branch already recorded is not set again" {
  item_session
  jq --arg b "feat/x@$(git -C "$REPO" rev-parse HEAD)" '.branch = $b' "$SANDBOX/item.json" > "$SANDBOX/i" && mv "$SANDBOX/i" "$SANDBOX/item.json"
  check "$S1"
  assert_success
  ! grep -q 'agent-queue set' "$SANDBOX/calls.log"
}

@test "a queue item's push that fails blocks as unpushed work" {
  item_session
  git -C "$REPO" remote set-url origin "$SANDBOX/missing.git"
  check "$S1"
  assert_failure 2
  [[ "$stderr" == *"FAILED: Branch 'feat/x' has 1 unpushed commit(s), and pushing it to origin/feat/x failed"* ]]
  ! grep -q 'agent-queue set' "$SANDBOX/calls.log"
}

# pre_push -- the repo's pre-push hook is the script on stdin.
pre_push() {
  mkdir -p "$SANDBOX/githooks"
  cat > "$SANDBOX/githooks/pre-push"
  chmod +x "$SANDBOX/githooks/pre-push"
  git -C "$REPO" config core.hooksPath "$SANDBOX/githooks"
}

# coordinator -- the whole Stop: the real pre-stop-checks.sh over the real check, on a dirty tree.
coordinator() {
  mkdir -p "$HOME/.config/shared-hooks"
  ln -s "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$HOME/.config/shared-hooks/"
  echo dirty >> "$REPO/a.txt"
  export CLAUDE_PROJECT_DIR="$REPO"
  run --separate-stderr bash "$REPO_ROOT/.claude/hooks/pre-stop-checks.sh" --checks-only <<<'{}'
}

# The clock is virtual: `timeout` is a stub that ends the push, or the check around it, at once when its limit
# is under the 698 s the measured p99 pre-push takes, and otherwise runs it. So any limit too short for a slow
# push, on either level, fails here with nothing slept.
@test "a push whose pre-push runs far past 60 seconds finishes, under every limit on its way (ar-11360)" {
  item_session
  pre_push <<<$'#!/bin/sh\necho "pre-push: ok in 698s" >&2'
  cat > "$SANDBOX/bin/timeout" <<'EOS'
#!/bin/bash
limit=$1; shift
echo "$limit $*" >> "$SANDBOX/limits"
case "$*" in *"git push"* | *10-git-workflow.sh*) [ "$limit" -gt 698 ] || exit 124 ;; esac
exec "$@"
EOS
  chmod +x "$SANDBOX/bin/timeout"
  export SANDBOX
  coordinator
  assert_success
  grep -q '10-git-workflow.sh' "$SANDBOX/limits"
  [ "$(git -C "$SANDBOX/origin.git" rev-parse feat/x)" = "$(git -C "$REPO" rev-parse HEAD)" ]
}

@test "a pre-push that refuses blocks the Stop with its own reason, not only git's last line" {
  item_session
  pre_push <<<$'#!/bin/sh\necho "pre-push: lint FAILED (3s)" >&2\necho "a.txt:2: SC2086" >&2\nexit 1'
  coordinator
  assert_failure 2
  [[ "$stderr" == *"pre-push: lint FAILED (3s)"*"a.txt:2: SC2086"*"FAILED: Branch 'feat/x' has 1 unpushed commit(s), and pushing it to origin/feat/x failed (git push exit 1)"* ]]
}

# The limit's TERM goes to the check's whole process group. The pre-push sends that same signal itself, at the
# moment the push is under way, so the test waits for no clock; the timeout here only makes the group.
@test "a push the check limit cuts is reported as cut, with what it had printed" {
  item_session
  pre_push <<<$'#!/bin/sh\necho "pre-push: lint ok (200s)" >&2\nkill -TERM 0'
  cd "$REPO" && STOP_SESSION_ID="$S1" run --separate-stderr timeout 600 bash "$CHECK"
  assert_failure 2
  [[ "$stderr" == *"pre-push: lint ok (200s)"*"FAILED: Branch 'feat/x' has 1 unpushed commit(s), and pushing it to origin/feat/x failed (git push exit "*"cut by the Stop check time limit"* ]]
  ! grep -q 'agent-queue set' "$SANDBOX/calls.log"
}

@test "the push never waits on a prompt, and keeps the repo's own ssh command" {
  item_session
  printf '#!/bin/sh\necho "$* prompt=$GIT_TERMINAL_PROMPT askpass=$GIT_ASKPASS" >> %q\nexit 255\n' "$SANDBOX/ssh.log" > "$SANDBOX/bin/deploy-ssh"
  chmod +x "$SANDBOX/bin/deploy-ssh"
  git -C "$REPO" config core.sshCommand 'deploy-ssh -i key'
  git -C "$REPO" remote set-url origin ssh://git@nowhere.invalid/x.git
  check "$S1"
  assert_failure 2
  [[ "$stderr" == *"pushing it to origin/feat/x failed (git push exit "* ]]
  grep -q -- '-i key .*BatchMode=yes .*ConnectTimeout=60 .*prompt=0 askpass=false' "$SANDBOX/ssh.log"
}

@test "both harness limits on the Stop hook sit above the coordinator's limit on a check" {
  limit=$(grep -oP '\|\| CHECK_TIMEOUT=\K[0-9]+' "$REPO_ROOT/.claude/hooks/pre-stop-checks.sh")
  for f in .claude/settings.json .config/codex/hooks.json; do
    jq -e --argjson l "$limit" '[.hooks.Stop[].hooks[] | select(.command | test("pre-stop-checks"))] | length == 1 and .[0].timeout > $l' "$REPO_ROOT/$f"
  done
}

@test "a queue item's session does not push while its own background run is live" {
  item_session
  hold "$S1"
  check "$S1"
  assert_failure 1
  [ "$(git -C "$SANDBOX/origin.git" rev-parse feat/x)" != "$(git -C "$REPO" rev-parse HEAD)" ]
}

@test "a session with no queue item is asked to push, never pushed for" {
  item_session
  unset AGENT_QUEUE_ITEM
  check "$S1"
  assert_failure 2
  [ "$(git -C "$SANDBOX/origin.git" rev-parse feat/x)" != "$(git -C "$REPO" rev-parse HEAD)" ]
}

@test "a session its item names as lost is told to stop, and nothing is pushed" {
  item_session "razer-laptop $S2 $S1"
  check "$S1"
  assert_failure 2
  [[ "$stderr" == *"FAILED: queue item fix-x was re-queued to another node while razer-laptop did not answer"* ]]
  [ "$(git -C "$SANDBOX/origin.git" rev-parse feat/x)" != "$(git -C "$REPO" rev-parse HEAD)" ]
  ! grep -q 'agent-queue set' "$SANDBOX/calls.log"
}

@test "the fence reads the store's latest before a push: a lost mark that arrives by sync stops it" {
  item_session
  # The stale clone shows no mark; the sync brings in the one reap wrote while this host was down.
  printf '#!/bin/sh\njq %q %q > %q.n && mv %q.n %q\n' ".lost = \"razer-laptop $S1\"" "$SANDBOX/item.json" "$SANDBOX/item.json" "$SANDBOX/item.json" "$SANDBOX/item.json" > "$SANDBOX/bin/store-sync"
  check "$S1"
  assert_failure 2
  [[ "$stderr" == *"re-queued to another node"* ]]
  [ "$(git -C "$SANDBOX/origin.git" rev-parse feat/x)" != "$(git -C "$REPO" rev-parse HEAD)" ]
}

@test "a lost mark naming other sessions does not stop this one" {
  item_session "razer-laptop $S2"
  check "$S1"
  assert_success
}

@test "a queue item's branch cut from origin/main, tracking main, pushes to origin under its own name, never to main" {
  item_session
  main=$(git -C "$SANDBOX/origin.git" rev-parse main)
  git -C "$REPO" checkout -q -b feat/z --track origin/main
  echo three >> "$REPO/a.txt"; git -C "$REPO" commit -qam three
  check "$S1"
  assert_success
  assert_equal "$(git -C "$SANDBOX/origin.git" rev-parse main)" "$main"
  [ "$(git -C "$SANDBOX/origin.git" rev-parse feat/z)" = "$(git -C "$REPO" rev-parse HEAD)" ]
  [ "$(git -C "$REPO" rev-parse --abbrev-ref '@{upstream}')" = origin/feat/z ]
  grep -qxF "agent-queue set fix-x branch=feat/z@$(git -C "$REPO" rev-parse HEAD)" "$SANDBOX/calls.log"
}

@test "a run that started from salvage carries it forward to its own push" {
  item_session
  jq '.salvage = "feat/x@0123abc"' "$SANDBOX/item.json" > "$SANDBOX/i" && mv "$SANDBOX/i" "$SANDBOX/item.json"
  check "$S1"
  assert_success
  sha=$(git -C "$REPO" rev-parse HEAD)
  grep -qxF "agent-queue set fix-x branch=feat/x@$sha salvage=feat/x@$sha" "$SANDBOX/calls.log"
}
