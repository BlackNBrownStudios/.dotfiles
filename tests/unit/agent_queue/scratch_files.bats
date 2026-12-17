#!/usr/bin/env bats
# agent-queue's scratch files have no name (anon_file, lib/core.sh): a listing killed mid-run, by TERM or KILL,
# leaves nothing in TMPDIR. A killed listing's record files were 5,518 of 10 MB in razer's tmpfs /tmp, and the user
# slice was OOM-killed 21 times (2026-12-12 to 12-16, ar-10138). A `jq` stub holds the listing at its board
# reader of the record file, the row feed open too, and says so on a fifo, so the kill lands mid-run.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  sandbox_split_tool agent-queue
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$SANDBOX/queue" AGENT_QUEUE_START=0
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,waiting,review,done} "$SANDBOX/scratch"
  printf 'slug: one\nproject: game\nmode: oneshot\npriority: high\nfrom: board:ar:ar-1\nagent: claude\nqueued: 2026-12-05T10:00:00Z\n---\nfix the menu\n' \
    > "$AGENT_QUEUE_DIR/queued/20261205-100000-one.md"
  mkfifo "$SANDBOX/held" "$SANDBOX/go"
  # The record file is read by the one jq -Rsc (snap_json): the stub holds there, the row feed open too.
  local jq_bin
  jq_bin="$(command -v jq)"
  cat > "$SANDBOX/bin/jq" <<STUB
#!/usr/bin/env bash
if [ "\$1" = -Rsc ] && [ ! -e "$SANDBOX/let-go" ]; then
  echo held > "$SANDBOX/held"
  read -r _ < "$SANDBOX/go"
  touch "$SANDBOX/let-go"
fi
exec "$jq_bin" "\$@"
STUB
  chmod +x "$SANDBOX/bin/jq"
}

# kill_listing <signal> [list args...]: start a listing, wait for the stub to hold it, note what TMPDIR holds
# while it runs, kill its process group with <signal> and wait for it, then check that note was empty. The
# kill comes before any assert: a failed assert first would leave the held listing alive, and bats waits
# on it forever (the fail-before-fix run hung 10 min on main, #6092). The listing closes fd 3 for that reason.
kill_listing() {
  local sig=$1 pid during
  shift
  TMPDIR="$SANDBOX/scratch" setsid agent-queue list "$@" >/dev/null 2>&1 3>&- &
  pid=$!
  read -r _ < "$SANDBOX/held"
  during="$(ls -A "$SANDBOX/scratch")"
  kill "-$sig" -- "-$pid"
  wait "$pid" || true
  assert_equal "$during" ''
}

@test "a listing killed by TERM mid-run leaves no scratch file" {
  kill_listing TERM
  run ls -A "$SANDBOX/scratch"
  assert_output ''
}

@test "a listing killed by KILL mid-run leaves no scratch file" {
  kill_listing KILL --state all
  run ls -A "$SANDBOX/scratch"
  assert_output ''
}

@test "a listing let go still reads its items (negative control: the record file is read through its fd)" {
  ( read -r _ < "$SANDBOX/held"; echo go > "$SANDBOX/go" ) 3>&- &
  TMPDIR="$SANDBOX/scratch" run agent-queue list --json --state all
  assert_success
  assert_output --partial '"slug":"one"'
  run ls -A "$SANDBOX/scratch"
  assert_output ''
}
