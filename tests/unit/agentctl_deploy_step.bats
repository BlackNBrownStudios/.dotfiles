#!/usr/bin/env bats
# agentctl-deploy-step (ar-10195): one After deploy: command step agent-land filed as a job item runs in its repo's
# checkout on the tools host once that checkout holds the merge, and reads WORKED or FAILED from the step's exit code.
# The tools host is this machine (the sandbox's fleet-lease stub holds every lease), the item is an agent-queue stub,
# and the checkout is a throwaway git repo that project-name maps every repo to.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  STEP_BIN="$REPO_ROOT/.local/bin/agentctl-deploy-step"
  export AGENTCTL_INBOX="$SANDBOX/inbox" CHECKOUT="$SANDBOX/checkout" FLEET_HOST=state
  git init -q "$CHECKOUT"
  git -C "$CHECKOUT" -c user.name=t -c user.email=t@t commit -q --allow-empty -m one
  MERGE=$(git -C "$CHECKOUT" rev-parse HEAD)
  # project-name: every repo is the one checkout.
  export PROJECT_NAME_LIB="$SANDBOX/project-name.sh"
  printf 'project_canonical() { echo "$1"; }\nproject_repo_path() { echo "%s"; }\n' "$CHECKOUT" > "$PROJECT_NAME_LIB"
  # agent-queue show <slug> --json -> the item whose task $SANDBOX/task holds; no file, no item.
  cat > "$SANDBOX/bin/agent-queue" <<'EOF'
#!/usr/bin/env bash
[ "$1" = show ] && [ -e "$SANDBOX/task" ] || exit 1
jq -n --rawfile t "$SANDBOX/task" '{task: $t}'
EOF
  chmod +x "$SANDBOX/bin/agent-queue"
  # dotfiles-autopull --now <dir>: logs its call and fast-forwards <dir> to $SANDBOX/pull.to when that is set.
  cat > "$SANDBOX/bin/dotfiles-autopull" <<'EOF'
#!/usr/bin/env bash
echo "$*" >> "$SANDBOX/pulls"
[ ! -e "$SANDBOX/pull.to" ] || git -C "$2" merge -q --ff-only "$(cat "$SANDBOX/pull.to")"
EOF
  chmod +x "$SANDBOX/bin/dotfiles-autopull"
  export SANDBOX
}

# side_commit: a commit on a side branch of the checkout, which stays on its first branch; prints its sha.
side_commit() {
  git -C "$CHECKOUT" checkout -q -b side
  git -C "$CHECKOUT" -c user.name=t -c user.email=t@t commit -q --allow-empty -m two
  git -C "$CHECKOUT" rev-parse HEAD
  git -C "$CHECKOUT" checkout -q -
}

# task <step> [sha]: the item agent-land files for a step of o/r#42 merged at <sha> (default the checkout's HEAD).
task() { printf 'Run the step.\no/r#42 (merge %s) left this step for once its change is live: %s\n' "${2:-$MERGE}" "$1" > "$SANDBOX/task"; }

@test "a step that exits 0 in the checkout holding the merge is WORKED, run in that checkout and logged" {
  task 'pwd > ran.txt && echo step-said-hi'
  run "$STEP_BIN" after-deploy-42-x
  assert_success
  assert_output --partial 'step-said-hi'
  assert_output --partial 'deploy-step: WORKED: pwd > ran.txt'
  assert_equal "$(cat "$CHECKOUT/ran.txt")" "$CHECKOUT"
  run grep -cx step-said-hi "$AGENTCTL_INBOX/after-deploy-42-x.log"
  assert_output 1
}

@test "a step that exits non-zero is FAILED with its exit code and its output" {
  task 'echo boom; exit 3'
  run "$STEP_BIN" after-deploy-42-x
  assert_failure 1
  assert_output --partial 'boom'
  assert_output --partial 'deploy-step: FAILED: exit 3 on state: echo boom; exit 3'
}

@test "a checkout that does not hold the merge runs nothing and is FAILED as not live" {
  task 'touch ran.txt' "$(side_commit)"
  run "$STEP_BIN" after-deploy-42-x
  assert_failure 1
  assert_output --partial 'FAILED: the change is not live on state'
  assert [ ! -e "$CHECKOUT/ran.txt" ]
  # it pulled once before giving up
  assert_equal "$(cat "$SANDBOX/pulls")" "--now $CHECKOUT"
}

@test "a checkout behind the merge is pulled once, then the step runs" {
  ahead=$(side_commit)
  echo "$ahead" > "$SANDBOX/pull.to"
  task 'touch ran.txt' "$ahead"
  run "$STEP_BIN" after-deploy-42-x
  assert_success
  assert [ -e "$CHECKOUT/ran.txt" ]
  assert_equal "$(cat "$SANDBOX/pulls")" "--now $CHECKOUT"
  # NEGATIVE CONTROL: a checkout already holding the merge is not pulled
  rm "$SANDBOX/pulls" "$CHECKOUT/ran.txt"
  run "$STEP_BIN" after-deploy-42-x
  assert_success
  assert [ ! -e "$SANDBOX/pulls" ]
}

@test "no slug, no item, no step line or no tools lease holder is FAILED before anything runs" {
  run "$STEP_BIN"
  assert_failure 1
  assert_output --partial 'FAILED: no item slug given'
  run "$STEP_BIN" no-such-item
  assert_failure 1
  assert_output --partial 'FAILED: queue item no-such-item has no task'
  printf 'just prose, no step line\n' > "$SANDBOX/task"
  run "$STEP_BIN" after-deploy-42-x
  assert_failure 1
  assert_output --partial 'names no After deploy: step'
  task 'touch ran.txt'
  FLEET_LEASE_TOOLS_HOLDER=none run "$STEP_BIN" after-deploy-42-x
  assert_failure 1
  assert_output --partial 'FAILED: no tools lease holder is known'
  assert [ ! -e "$CHECKOUT/ran.txt" ]
}
