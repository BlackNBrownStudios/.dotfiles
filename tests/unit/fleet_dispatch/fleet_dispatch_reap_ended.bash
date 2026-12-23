# shellcheck shell=bash
# The setup and helpers fleet_dispatch_reap_ended.bats and its parts share, so CI shards can spread the parts (ar-8486).


# lost_host_item -- fix-crash runs on razer-laptop, which does not answer: its Claude session sid-a
# last pushed feat/fix at abc123 and left a status note. ctl-hel1, a second
# lease home placed nowhere, answers (ssh.up), and its own fleet-host-run, this checkout's, cannot reach
# razer-laptop either, so a streak past DISPATCH_HOST_DEAD reads it lost (peer_lost).
lost_host_item() {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  remote_item fix-crash
  sed -i 's/^session: .*/&\nsessions: sid-a/' "$(qitem running fix-crash)"
  agent-queue set fix-crash branch=feat/fix@abc123 'note=patched the parser, tests next' >/dev/null
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  stub store-sync-age 'exit 0'   # this machine reached the store: its own link is up
  MISS="$FLEET_DISPATCH_DIR/host-miss/razer-laptop"
  printf '        ctl-hel1:\n          ansible_host: 192.0.2.27\n          ansible_user: kb\n          fleet_place: false\n' >> "$FLEET_INVENTORY"
  export FLEET_LEASE_STUB_HOMES='ctl-hel1 state'
  echo kb@192.0.2.27 > "$NOTES_FIXTURE/ssh.up"
  stub fleet-host-run "exec '$REPO_ROOT/.local/bin/fleet-host-run' \"\$@\""
}


# gone_local_item -- gone_remote_item's run on this machine itself, which item_sessions lists with no host.
gone_local_item() {
  gone_remote_item
  sed -i '/^host: /d' "$(qitem running fix-crash)"
}

# gone_remote_item -- fix-crash runs on razer-laptop, which answers: its tmux session is gone, as after
# the session closed its item there. This machine's store still reads the item running; the stubbed
# store-sync takes the close from origin ($NOTES_FIXTURE/origin-close, as razer-laptop's ok close) when it runs.
gone_remote_item() {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  remote_item fix-crash
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  # agent-queue syncs in the background (--bg) on every read and write; only the reap's own foreground sync reads origin here.
  stub store-sync 'echo "store-sync $*" >> "$NOTES_FIXTURE/calls.log"; case " $* " in *" --bg "*) exit 0 ;; esac
[ ! -e "$NOTES_FIXTURE/origin-down" ] || exit 1
[ -e "$NOTES_FIXTURE/origin-close" ] || exit 0
# the flag goes first: agent-queue syncs after a write, which would run this stub again
rm "$NOTES_FIXTURE/origin-close"; agent-queue set fix-crash "pr=o/game#12" "merged=abc123" >/dev/null && agent-queue move fix-crash done --status ok >/dev/null'
}


# blocked_worker <state> [<agent-queue set field>...] -- gone_remote_item, where razer-laptop has a store of its own that
# holds fix-crash in <state> with those fields, and its sync sits in a merge conflict ($NOTES_FIXTURE/worker-stuck):
# origin answers this machine and holds nothing newer than its running copy.
blocked_worker() {
  local state="$1"; shift
  gone_remote_item
  WORKER_QUEUE="$SANDBOX/worker/.agent/queue"
  mkdir -p "${WORKER_QUEUE%/*}"; cp -a "$AGENT_QUEUE_DIR" "$WORKER_QUEUE"
  [ $# -eq 0 ] || AGENT_QUEUE_DIR="$WORKER_QUEUE" agent-queue set fix-crash "$@" >/dev/null
  case "$state" in
    done) AGENT_QUEUE_DIR="$WORKER_QUEUE" agent-queue move fix-crash done --status ok >/dev/null ;;
    review) AGENT_QUEUE_DIR="$WORKER_QUEUE" agent-queue move fix-crash review >/dev/null ;;
  esac
  : > "$NOTES_FIXTURE/worker-stuck"
  stub store-sync-age '[ -n "${ON_WORKER:-}" ] && [ -e "$NOTES_FIXTURE/worker-stuck" ] || exit 0
echo "store sync stuck: a merge conflict with origin has stopped every sync"; exit 1'
  mv "$SANDBOX/bin/ssh" "$SANDBOX/ssh.worker"
  stub ssh "ON_WORKER=1 AGENT_QUEUE_DIR='$WORKER_QUEUE' exec '$SANDBOX/ssh.worker' \"\$@\""
}
