#!/usr/bin/env bats
# agent-queue makes every temp under one scratch dir its EXIT trap removes (scratch_open, .local/lib/scratch.sh), so a
# listing a timeout or a SIGPIPE kills leaves nothing behind. Before, list's records dump and row feed were plain mktemp
# files freed by a trailing rm, and killed listings left 4,600 of them, 8.3 GiB, in tmpfs /tmp (ar-10121). list is native
# now (src/queue/lists.rs): its one temp, the order's board feed, is unlinked as it is made; the bash verbs keep the scratch dir.

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  sandbox_split_tool agent-queue
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_START=0
  unset AGENT_STORE_DIR AGENT_STORE_HOOK
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,review,done}
  printf 'slug: one\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-05T10:00:00Z\nrow: game:gm-1\n---\nfix the menu\n' \
    > "$AGENT_QUEUE_DIR/queued/20261205-100000-one.md"
  # The run's own temp dir, empty, so anything left in it is the listing's.
  RUN_TMP="$SANDBOX/run-tmp"
  mkdir -p "$RUN_TMP"
}

@test "a listing that runs to the end leaves its TMPDIR empty" {
  TMPDIR="$RUN_TMP" run agent-queue list
  assert_success
  assert_output --partial one
  run find "$RUN_TMP" -mindepth 1
  assert_output ''
}

# The listing's order reads the board through `notes board --json` once an item names a row, which is after the feed
# file is made, so the kill lands while the feed exists; the stub says so on a second fifo. Both fifos are outside the
# run's TMPDIR. The listing runs in its own process group (setsid), the way timeout runs it.
list_stopped() {
  local fd line
  reached="$SANDBOX/reached" go="$SANDBOX/go"
  mkfifo "$reached" "$go"
  cat > "$SANDBOX/bin/notes" <<STUB
#!/usr/bin/env bash
[ "\$1" != board ] || { echo stopped > "$reached"; read -r _ < "$go"; }
echo '{"rows":[]}'
STUB
  chmod +x "$SANDBOX/bin/notes"
  TMPDIR="$RUN_TMP" setsid agent-queue list >/dev/null 2>&1 3>&- &
  pid=$!
  exec {fd}<>"$reached"
  read -r -t 60 -u "$fd" line
  exec {fd}<&-
  [ "$line" = stopped ]
  # The leak window: the feed is made and unlinked, so the dir holds nothing.
  run find "$RUN_TMP" -mindepth 1
  assert_output ''
}

# release_jq -> the stopped notes goes on, so nothing the listing started outlives the test.
release_jq() {
  local fd
  exec {fd}<>"$go"
  echo go >&"$fd"
  exec {fd}>&-
}

@test "a listing a TERM stops partway through leaves its TMPDIR empty once its child ends" {
  local reached go pid rc=0
  list_stopped
  kill -TERM "$pid"
  release_jq
  wait "$pid" || rc=$?
  assert_equal "$rc" 143
  run find "$RUN_TMP" -mindepth 1
  assert_output ''
}

# timeout sends TERM to the child and then to its whole group: the second TERM ended bash with no EXIT trap run until
# scratch.sh trapped it to an exit (ar-10335).
@test "a listing killed partway through by a TERM and then a TERM to its group leaves its TMPDIR empty" {
  local reached go pid rc=0
  list_stopped
  kill -TERM "$pid"
  kill -TERM -- "-$pid"
  wait "$pid" || rc=$?
  assert_equal "$rc" 143
  run find "$RUN_TMP" -mindepth 1
  assert_output ''
  release_jq
}

# A TMPDIR that is gone stops only a verb that makes a temp: the rest warn and run.
@test "with no usable TMPDIR a verb that makes no temp still runs, and says why on stderr" {
  TMPDIR="$SANDBOX/gone" run --separate-stderr agent-queue --help
  assert_success
  assert_output --partial 'agent-queue'
  [[ "$stderr" == *"no scratch dir under $SANDBOX/gone"* ]]
}
