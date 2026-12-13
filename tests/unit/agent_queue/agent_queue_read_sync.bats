#!/usr/bin/env bats
# agent-queue starts a store sync as it exits only for a verb that can write: a read verb (AQ_READ_VERBS) starts
# none, since every status reader polls them, unless it wrote (show's phases: rewrite) (ar-7705). A show that
# finds no item here, or with --sid a copy not naming that session, reads origin (store-sync fresh) and looks again (ar-8035, ar-9389). store-sync is a stub that logs each call; agent-queue is the
# real one on a sandbox queue inside the sandbox store ($HOME/.agent), where the hook is armed.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  sandbox_split_tool agent-queue
  AQ="$REPO_ROOT/.local/src/agent-queue/agent-queue"
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_START=0
  unset AGENT_STORE_DIR AGENT_STORE_HOOK
  SYNC_LOG="$SANDBOX/sync.log"
  printf '#!/usr/bin/env bash\necho "store-sync $*" >> "%s"\n' "$SYNC_LOG" > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,waiting,review,done}
  printf 'slug: one\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-05T10:00:00Z\n---\nfix the menu\n' \
    > "$AGENT_QUEUE_DIR/queued/20261205-100000-one.md"
  : > "$SYNC_LOG"
}

@test "no read verb starts a store sync, whether it succeeds or dies on its arguments" {
  for v in $(sed -n 's/^AQ_READ_VERBS="\(.*\)"$/\1/p' "$AQ") -h --help; do
    agent-queue "$v" </dev/null >/dev/null 2>&1 || true
  done
  agent-queue list --json --state all >/dev/null
  agent-queue show one --json >/dev/null
  agent-queue stats --json >/dev/null
  agent-queue gate after/none >/dev/null 2>&1 || true
  agent-queue >/dev/null
  run cat "$SYNC_LOG"
  assert_output ''
}

@test "show that rewrites an active plan item's phases: syncs that write; one that leaves it as it is does not" {
  printf '# p\n\n## Phases\n\n- [ ] Alpha one\n- [ ] Beta two\n' > "$SANDBOX/plan.md"
  printf 'slug: pl\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nplan: %s\nphases: 1\nphase_keys: ["Beta two"]\nqueued: 2026-12-05T10:00:00Z\n---\nphase\n' \
    "$SANDBOX/plan.md" > "$AGENT_QUEUE_DIR/queued/20261205-100000-pl.md"
  agent-queue show pl >/dev/null 2>&1
  [ "$(agent-queue show pl --json | jq -r .phases)" = 2 ]
  run cat "$SYNC_LOG"
  assert_output 'store-sync --now --bg'
  : > "$SYNC_LOG"
  agent-queue show pl >/dev/null 2>&1
  run cat "$SYNC_LOG"
  assert_output ''
}

# A claim in flight on another host: the dispatcher started item two on this worker, and origin holds its running
# copy while this clone has never pulled it. The stub's `fresh` is that pull (pmp-427, 2026-12-06, ar-8035).
claimed_on_origin() {
  cat > "$SANDBOX/bin/store-sync" <<STUB
#!/usr/bin/env bash
echo "store-sync \$*" >> "$SYNC_LOG"
[ "\$1 \${2:-}" = "fresh two" ] && [ -z "\${ORIGIN_EMPTY:-}" ] || exit 0
printf 'slug: two\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-06T22:15:45Z\nsession: lab:game-agent-4\nhost: worker\nstarted: 2026-12-06T22:34:32Z\n---\nfix the save\n' \\
  > "$AGENT_QUEUE_DIR/running/20261206-141545-two.md"
STUB
  chmod +x "$SANDBOX/bin/store-sync"
}

@test "show of an item claimed on another host and not yet pulled here reads origin and prints it running" {
  claimed_on_origin
  run agent-queue show two
  assert_success
  assert_line 'state: running'
  assert_line "file: $AGENT_QUEUE_DIR/running/20261206-141545-two.md"
  assert_line 'session: lab:game-agent-4'
  run cat "$SYNC_LOG"
  assert_output 'store-sync fresh two'
}

@test "show of an item origin lacks too still says no item, after one read of origin (negative control)" {
  claimed_on_origin
  ORIGIN_EMPTY=1 run agent-queue show two
  assert_failure
  assert_output --partial 'no item: two'
  run cat "$SYNC_LOG"
  assert_output 'store-sync fresh two'
}

# show --sid <id> (ar-9389): the Stop hooks ask for the copy naming their session. Here item two's done copy is an
# earlier run's (old-sid); origin, when not ORIGIN_EMPTY, holds the running copy of run new-sid.
reopened_on_origin() {
  unset AGENT_QUEUE_SID AGENT_QUEUE_ITEM
  mkdir -p "$AGENT_QUEUE_DIR/done/2026-12-11"
  printf 'slug: two\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-11T04:59:59Z\nsessions: old-sid\nstatus: ok\nfinished: 2026-12-11T10:00:00Z\n---\nfix the save\n' \
    > "$AGENT_QUEUE_DIR/done/2026-12-11/20261211-045959-two.md"
  cat > "$SANDBOX/bin/store-sync" <<STUB
#!/usr/bin/env bash
echo "store-sync \$*" >> "$SYNC_LOG"
[ "\$1 \${2:-}" = "fresh two" ] && [ -z "\${ORIGIN_EMPTY:-}" ] || exit 0
printf 'slug: two\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-11T17:50:00Z\nsessions: new-sid\nstarted: 2026-12-11T17:50:34Z\n---\nfix the save again\n' \\
  > "$AGENT_QUEUE_DIR/running/20261211-175000-two.md"
STUB
  chmod +x "$SANDBOX/bin/store-sync"
}

@test "show --sid whose copy here names another session reads origin and prints the copy naming it" {
  reopened_on_origin
  run agent-queue show two --json --sid new-sid
  assert_success
  [ "$(jq -r '.state + " " + .sessions' <<<"$output")" = "running new-sid" ]
  run cat "$SYNC_LOG"
  assert_output 'store-sync fresh two'
}

@test "show --sid whose copy here names that session reads no origin (negative control: plain show reads none either)" {
  reopened_on_origin
  [ "$(agent-queue show two --json --sid old-sid | jq -r .state)" = done ]
  [ "$(agent-queue show two --json | jq -r .state)" = done ]
  run cat "$SYNC_LOG"
  assert_output ''
}

@test "show --sid with origin lacking the run: the copy found, unless the id is the run dispatch started for the item (exit 3)" {
  reopened_on_origin
  export ORIGIN_EMPTY=1
  [ "$(agent-queue show two --json --sid new-sid | jq -r .state)" = done ]
  AGENT_QUEUE_ITEM=two AGENT_QUEUE_SID=new-sid run agent-queue show two --json --sid new-sid
  [ "$status" -eq 3 ]
  assert_output --partial 'its start has not reached this clone'
  # It still prints the earlier copy, for the keys a run keeps (91-item-open's auto:train exemption).
  rc=0; out=$(AGENT_QUEUE_ITEM=two AGENT_QUEUE_SID=new-sid agent-queue show two --json --sid new-sid 2>/dev/null) || rc=$?
  [ "$rc" -eq 3 ]
  [ "$(jq -r '.state + " " + .sessions' <<<"$out")" = "done old-sid" ]
  # Another item's run, or a claude started from the pane under another id, gets the copy found.
  [ "$(AGENT_QUEUE_ITEM=one AGENT_QUEUE_SID=new-sid agent-queue show two --json --sid new-sid | jq -r .state)" = done ]
  [ "$(AGENT_QUEUE_ITEM=two AGENT_QUEUE_SID=child agent-queue show two --json --sid new-sid | jq -r .state)" = done ]
  # An item found nowhere reads the same: unseen for its own run, no item for any other.
  AGENT_QUEUE_ITEM=gone AGENT_QUEUE_SID=x run agent-queue show gone --json --sid x
  [ "$status" -eq 3 ]
  AGENT_QUEUE_ITEM=gone AGENT_QUEUE_SID=y run agent-queue show gone --json --sid x
  assert_failure 1
  assert_output --partial 'no item: gone'
}

@test "a write verb still pushes as it exits (negative control: set starts store-sync --now --bg)" {
  agent-queue set one note=hi >/dev/null
  run cat "$SYNC_LOG"
  assert_output 'store-sync --now --bg'
}

@test "every read verb is one the entry point dispatches, so a renamed verb cannot linger in the list" {
  verbs=$(sed -n 's/^AQ_READ_VERBS="\(.*\)"$/\1/p' "$AQ")
  [ -n "$verbs" ]
  dispatched=$(sed -n '/^command -v jq/,/^esac/s/^  \([a-z| -]*\)).*/\1/p' "$AQ" | tr '|' '\n' | tr -d ' ')
  grep -qx add <<<"$dispatched" && grep -qx list <<<"$dispatched" && grep -qx set <<<"$dispatched"
  for v in $verbs; do grep -qx -- "$v" <<<"$dispatched" || fail "not dispatched: $v"; done
  run grep -qx -- nosuchverb <<<"$dispatched"
  assert_failure
}
