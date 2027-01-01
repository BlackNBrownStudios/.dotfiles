#!/usr/bin/env bats
# agent-queue codex-stop (fleet src/queue/codexstop.rs), the Codex Stop hook: a fleet Codex run whose item is still
# running with no PR gets one block naming how to close it; every other Stop goes through. The item and the asks are
# real files in the sandbox's queue and asks stores, read in process. Only stdout is the hook's answer, so each run keeps
# stderr apart.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  sandbox_split_tool agent-queue
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_START=0 AGENT_QUEUE_ITEM=cx
  # A miss reads no origin: the sandbox has none.
  export AGENT_STORE_HOOK=1
  unset AGENT_STORE_DIR
  ASKS="$HOME/.agent/asks"
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,review,done/2026-12-30} "$ASKS"
  item running 'sessions: th-0 th-1'
}

# item <state dir> [header line]... -- the one copy of item cx, in that state.
item() {
  local dir="$1"; shift
  find "$AGENT_QUEUE_DIR" -name '*-cx.md' -delete
  { printf 'slug: cx\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: codex\nqueued: 2026-12-30T10:00:00Z\n'
    printf '%s\n' "$@" '---' 'fix the menu'; } > "$AGENT_QUEUE_DIR/$dir/20261230-100000-cx.md"
}

# ask <task> [status] -- an ask filed for that task (task:), pending unless told.
ask() {
  mkdir -p "$ASKS/game"
  printf -- '---\nid: a1\nproject: game\nstatus: %s\ntask: %s\nquestion: which way?\n---\n' "${2:-pending}" "$1" > "$ASKS/game/a1.md"
}

stop() { run --separate-stderr agent-queue codex-stop <<<"{\"hook_event_name\": \"Stop\", \"session_id\": \"${1:-th-1}\", \"stop_hook_active\": ${2:-false}}"; }

@test "the item's own thread stopping with the item running and no PR is blocked once, with each way to close it" {
  stop
  assert_success
  assert_equal "$(jq -r .decision <<<"$output")" block
  run jq -r .reason <<<"$output"
  assert_output --partial 'agent-land <N> --item cx'
  assert_output --partial 'agent-ask post --task cx'
  assert_output --partial 'agent-queue move cx done --status failed'
  stop th-1 true
  assert_success; assert_output ''
}

# ar-7309: a run that posted its ask for the item and stops has closed it its way; reap returns the item behind the ask.
@test "a run that filed its ask for the item stops through; an open ask for another task or a closed one still blocks (negative control)" {
  ask cx; stop
  assert_success; assert_output ''
  ask other; stop
  assert_equal "$(jq -r .decision <<<"$output")" block
  ask cx answered; stop
  assert_equal "$(jq -r .decision <<<"$output")" block
}

@test "every other Stop goes through: a closed, parked or PR'd item, another thread, no item, an unreadable queue" {
  item done/2026-12-30 'sessions: th-1' 'status: ok'; stop; assert_success; assert_output ''
  item queued 'sessions: th-1'; stop; assert_success; assert_output ''
  item running 'pr: o/r#4' 'sessions: th-1'; stop; assert_success; assert_output ''
  # a Claude session's item reaches any codex it runs, through the env: not this thread's to close
  item running 'sessions: claude-sid'; stop; assert_output ''
  item running 'sessions: th-1'
  AGENT_QUEUE_ITEM=gone stop; assert_success; assert_output ''
  AGENT_QUEUE_DIR="$SANDBOX/nowhere" stop; assert_success; assert_output ''
  AGENT_QUEUE_ITEM= run --separate-stderr agent-queue codex-stop <<<'{"session_id": "th-1", "stop_hook_active": false}'; assert_output ''
  run --separate-stderr agent-queue codex-stop <<<'not json'; assert_success; assert_output ''
}
