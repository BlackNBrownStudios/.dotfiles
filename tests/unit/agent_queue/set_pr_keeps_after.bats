#!/usr/bin/env bats
# `agent-queue set <slug> pr=<ref>` (kblab item set) leaves the item's after: hold as it was (ar-12698: ar-12683's
# after: was empty once its session set pr=). Each state an item sets a pr on is tried; AQ_PR_PROVEN skips the forge
# read a session's pr= makes, as agent-land and fleet-dispatch skip it, so the sandbox needs no gh.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  sandbox_split_tool agent-queue
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_START=0 AQ_PR_PROVEN=1
  unset AGENT_STORE_DIR AGENT_STORE_HOOK AGENT_QUEUE_ITEM
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,review,done}
}

# item <state> <slug> <after> -- an item holding after: <after>, as add --after files it.
item() {
  printf 'slug: %s\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nafter: %s\nqueued: 2026-12-30T10:00:00Z\n---\nthe task\n' \
    "$2" "$3" > "$AGENT_QUEUE_DIR/$1/20261230-100000-$2.md"
}

field() { sed -n "s/^$2: //p" "$AGENT_QUEUE_DIR/$1"/*-"$3".md; }

@test "set pr= keeps the after: hold of a running item" {
  item running ar-2 'ar-1 pasted-p1'
  run agent-queue set ar-2 pr=o/r#7
  assert_success
  [ "$(field running pr ar-2)" = 'o/r#7' ]
  [ "$(field running after ar-2)" = 'ar-1 pasted-p1' ]
}

@test "set pr= with open_pr= keeps the after: hold of a queued item" {
  item queued ar-3 ar-1
  run agent-queue set ar-3 pr=o/r#8 open_pr=o/r#8
  assert_success
  [ "$(field queued after ar-3)" = ar-1 ]
}

@test "NEGATIVE CONTROL: set after= changes the hold, so the asserts above read the field" {
  item running ar-4 ar-1
  run agent-queue set ar-4 after=ar-9
  assert_success
  [ "$(field running after ar-4)" = ar-9 ]
}
