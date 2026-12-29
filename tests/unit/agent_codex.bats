#!/usr/bin/env bats
# agent-codex: a Codex run's stream, the salvage of work its run leaves, and resume on a salvage branch.
# codex is a stub that prints a thread.started event and records its arguments; agent-queue is the real
# one on a sandbox queue; origin is a bare repo beside the checkout.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  sandbox_split_tool agent-queue
  sandbox_split_tool agent-codex
  SUBJECT="$SANDBOX/bin/agent-codex"
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_START=0 AGENT_QUEUE_ITEM=cx
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
  export CODEX_BIN="$SANDBOX/bin/codex-stub"
  codex_stub
  git init -q --bare "$SANDBOX/origin.git"
  git init -q -b main "$SANDBOX/wt"
  cd "$SANDBOX/wt"
  git remote add origin "$SANDBOX/origin.git"
  echo one > a && git add a && git commit -q -m one && git push -q origin main && git fetch -q origin
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' agent-queue add --project game --slug cx --priority high "Fix the menu" >/dev/null
  agent-queue move cx running >/dev/null
}

# codex_stub [last line] -- the stub codex: records its args, starts thread th-1, then runs the line.
codex_stub() {
  printf '#!/usr/bin/env bash\necho "codex $*" >> "$NOTES_FIXTURE/calls.log"\necho "{\\"type\\":\\"thread.started\\",\\"thread_id\\":\\"th-1\\"}"\n%s\n' "${1:-}" > "$CODEX_BIN"
  chmod +x "$CODEX_BIN"
}

item() { agent-queue show cx --json | jq -r ".$1 // empty"; }
remote_sha() { git --git-dir="$SANDBOX/origin.git" rev-parse -q --verify "refs/heads/$1"; }

@test "run claims the thread, and work left uncommitted goes to salvage/<slug> on origin, recorded on the item" {
  echo two > b
  run "$SUBJECT" run -m gpt-6.1-sol "do it"
  assert_success
  assert_output --partial 'codex thread th-1'
  assert_called 'codex exec --json -m gpt-6.1-sol do it'
  assert_equal "$(item sessions)" th-1
  sha=$(git rev-parse HEAD)
  assert_equal "$(remote_sha salvage/cx)" "$sha"
  assert_equal "$(item salvage)" "salvage/cx@$sha"
  assert_output --partial "salvaged cx to salvage/cx at ${sha:0:12}"
  [ -z "$(git status --porcelain)" ] || fail "the work was not committed"
  # A resumed run that adds more pushes it on top: the salvage branch only moves forward.
  echo three > c && git add c && git commit -q -m three
  run "$SUBJECT" resume th-1 -m gpt-6.1-sol "go on"
  assert_success
  assert_equal "$(remote_sha salvage/cx)" "$(git rev-parse HEAD)"
}

@test "nothing is salvaged for a closed item, one with a PR, a canary, or a checkout with nothing past the trunk" {
  # a checkout at the trunk: nothing to keep
  run "$SUBJECT" run "x"
  assert_success
  [ -z "$(remote_sha salvage/cx)" ] || fail "salvaged a checkout at the trunk"
  echo two > b
  AQ_PR_PROVEN=1 agent-queue set cx pr=acme/game#4 >/dev/null   # arranges an item with a PR, as agent-land records one
  run "$SUBJECT" run "x"
  [ -z "$(remote_sha salvage/cx)" ] || fail "salvaged an item with a PR"
  AGENT_QUEUE_ITEM= AQ_PR_PROVEN=1 agent-queue set cx pr= from=canary tags=canary >/dev/null   # as the human: a session takes no from: human off
  run "$SUBJECT" run "x"
  [ -z "$(remote_sha salvage/cx)" ] || fail "salvaged a canary"
  agent-queue set cx from= tags= >/dev/null
  agent-queue move cx done --status failed >/dev/null
  run "$SUBJECT" run "x"
  [ -z "$(remote_sha salvage/cx)" ] || fail "salvaged a closed item"
  [ -n "$(git status --porcelain)" ] || fail "a run with nothing to salvage committed the tree"
}

@test "the run's exit code is codex's, salvage or not" {
  codex_stub 'exit 7'
  echo two > b
  run "$SUBJECT" run "x"
  assert_failure 7
  [ -n "$(remote_sha salvage/cx)" ] || fail "a failed run's work was not salvaged"
}

@test "resume --salvage checks out the branch at its sha before codex resumes; any other tree refuses and codex never runs" {
  echo two > b && git add b && git commit -q -m two
  sha=$(git rev-parse HEAD)
  git push -q origin "HEAD:refs/heads/salvage/cx"
  git switch -q -C agent-2 origin/main
  run "$SUBJECT" resume --salvage "salvage/cx@$sha" th-1 -m gpt-6.1-sol "go on"
  assert_success
  assert_called 'codex exec resume --json th-1 -m gpt-6.1-sol go on'
  # its own branch moved to the sha: another worktree may still have salvage/cx checked out
  assert_equal "$(git branch --show-current) $(git rev-parse HEAD)" "agent-2 $sha"
  # Negative controls: a sha the branch does not hold, and a dirty tree, are not resumed.
  : > "$NOTES_FIXTURE/calls.log"
  run "$SUBJECT" resume --salvage "salvage/cx@0123456789abcdef0123456789abcdef01234567" th-1 "go on"
  assert_failure 2
  assert_output --partial 'not salvage/cx at 0123456789ab; not resuming'
  echo dirt > d
  run "$SUBJECT" resume --salvage "salvage/cx@$sha" th-1 "go on"
  assert_failure 2
  assert_not_called 'codex exec'
}

@test "a run its timeout or a closed pane signals still salvages its work, and exits with the signal's code" {
  codex_stub 'kill -TERM "$PPID"; exit 143'
  echo two > b
  run "$SUBJECT" run "x"
  assert_failure 143
  [ -n "$(remote_sha salvage/cx)" ] || fail "a signalled run's work was not salvaged"
}

@test "a run whose pane is closed still claims its thread and salvages its work" {
  # stdout is a pipe whose reader is gone, so every write fails with EPIPE (a closed fd would not:
  # Rust's stdout ignores EBADF); the run must not panic before it records and salvages
  echo two > b
  run python3 -c 'import os, subprocess, sys; r, w = os.pipe(); os.close(r); sys.exit(subprocess.call(sys.argv[1:], stdout=w))' "$SUBJECT" run "x"
  assert_success
  assert_equal "$(item sessions)" th-1
  [ -n "$(remote_sha salvage/cx)" ] || fail "a closed pane's run was not salvaged"
}

@test "work a run already pushed to a branch of its own is recorded there, with no salvage copy" {
  echo two > b && git add b && git commit -q -m two
  git push -q origin HEAD:refs/heads/feat/menu
  run "$SUBJECT" run "x"
  assert_success
  assert_equal "$(item salvage)" "feat/menu@$(git rev-parse HEAD)"
  [ -z "$(remote_sha salvage/cx)" ] || fail "pushed a salvage copy of work already on origin"
}

@test "on a worker's clone of the store, the thread a run claims reaches the dispatcher's clone of the item" {
  # The worker shape: the store is a peer clone (its own .sync/no-lease), its writes reach the dispatcher
  # only through origin (store_hook's store-sync), never by a shared file. $HOME/.agent is the dispatcher's.
  # The repo's store-sync on PATH, as tmux-world is: store_hook calls it by name, and a runner has none of its own.
  printf '#!/bin/sh\nexec "%s/.local/bin/store-sync" "$@"\n' "$REPO_ROOT" > "$SANDBOX/bin/store-sync" && chmod +x "$SANDBOX/bin/store-sync"
  export STORE_SYNC_CONF="$SANDBOX/store.env" STORE_SYNC_SSH_KEY=/nonexistent
  git init -q --bare -b master "$SANDBOX/store-origin.git"; git init -q --bare -b master "$SANDBOX/store-backup.git"
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$SANDBOX/store-origin.git" "$SANDBOX/store-backup.git" > "$STORE_SYNC_CONF"
  local lead="$HOME/.agent" worker="$SANDBOX/worker-store"
  printf '.sync/\n' > "$lead/.gitignore"
  git -C "$lead" init -q -b master && git -C "$lead" add -A && git -C "$lead" commit -q -m seed
  git -C "$lead" push -q "$SANDBOX/store-origin.git" master
  AGENT_STORE_DIR="$lead" store-sync join >/dev/null
  git clone -q "$SANDBOX/store-origin.git" "$worker"
  AGENT_STORE_DIR="$worker" store-sync join >/dev/null
  mkdir -p "$worker/.sync" && : > "$worker/.sync/no-lease"
  AGENT_STORE_DIR="$worker" AGENT_QUEUE_DIR="$worker/queue" run "$SUBJECT" run "x"
  assert_success
  # The dispatcher brings its clone up to origin as reap does before it reads an item.
  AGENT_STORE_DIR="$lead" store-sync fresh >/dev/null
  assert_equal "$(AGENT_STORE_DIR="$lead" item sessions)" th-1
}

@test "a run or resume in which codex names no thread records end_reason refused, claims nothing, and a later thread clears it" {
  # codex with no login on its host exits before its first event (razer-laptop, 2026-12-11).
  printf '#!/usr/bin/env bash\necho "Error: Not logged in. Run \\`codex login\\` or set CODEX_API_KEY."\nexit 1\n' > "$CODEX_BIN"
  run "$SUBJECT" run "x"
  assert_failure 1
  assert_equal "$(item end_reason)" refused
  assert_equal "$(item sessions)" ''
  # A resume codex turns away is refused too, and claims no thread it did not name.
  run "$SUBJECT" resume th-0 "go on"
  assert_failure 1
  assert_equal "$(item end_reason) $(item sessions)" 'refused '
  # A later call in the same run that names its thread clears the refused: its rollout says how the run ended.
  codex_stub 'exit 1'
  run "$SUBJECT" run "x"
  assert_equal "$(item end_reason) $(item sessions)" ' th-1'
  # Negative control: a run its timeout or a signal ended before codex named a thread records nothing.
  agent-queue set cx end_reason= >/dev/null
  printf '#!/usr/bin/env bash\nexit 143\n' > "$CODEX_BIN"
  run "$SUBJECT" run "x"
  assert_failure 143
  assert_equal "$(item end_reason)" ''
}

@test "a claim that fails while codex runs is made again when it ends; a resume claims its thread even when codex names none" {
  local real; real=$(command -v agent-queue)
  mkdir -p "$SANDBOX/shim"
  printf '#!/usr/bin/env bash\nif [ "$1" = claim ] && [ ! -e "%s/claimed-once" ]; then : > "%s/claimed-once"; exit 1; fi\nexec %q "$@"\n' \
    "$SANDBOX" "$SANDBOX" "$real" > "$SANDBOX/shim/agent-queue"
  chmod +x "$SANDBOX/shim/agent-queue"
  PATH="$SANDBOX/shim:$PATH" run "$SUBJECT" run "x"
  assert_success
  [ -e "$SANDBOX/claimed-once" ] || fail "the claim while codex ran was not made"
  assert_equal "$(item sessions)" th-1
  printf '#!/usr/bin/env bash\nexit 0\n' > "$CODEX_BIN"
  run "$SUBJECT" resume th-2 "go on"
  assert_success
  assert_equal "$(item sessions) $(item end_reason)" 'th-1 th-2 '
}
