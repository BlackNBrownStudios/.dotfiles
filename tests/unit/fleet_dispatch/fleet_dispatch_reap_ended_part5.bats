#!/usr/bin/env bats
# A part of fleet_dispatch_reap_ended.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 228 (main run 48349454627's per-test JUnit times for these tests, plus about 15 for the ar-8628 test, 5 for the ar-10097 one, 15 for the three ar-10186 ones and 25 for the five ar-11170 ones; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'fleet_dispatch_reap_ended'

# pull_fixture <pub> <priv> -> the record reads these two checkouts and $NOTES_INGEST. Its pane half has no
# world to read here, and a peer's own `record --here` is not under test.
pull_fixture() {
  stub agent-panel 'exit 0'
  stub fleet-dispatch 'exit 0'
  export DOTFILES=$1 DOTFILES_PRIVATE=$2 DISPATCH_NOTES_INGEST="$SANDBOX/ingest.jsonl"
  NOTES_INGEST=$DISPATCH_NOTES_INGEST
}
# pull_read <dir> -> the lease holder's record with its worker cursors in <dir>: the read that pulls the dotfiles
pull_read() { WORKER_RECORD_DIR="$1" run "$REPO_ROOT/.local/bin/fleet-dispatch" record; }


@test "reap: a host that answers between misses clears its mark, and a gap longer than DISPATCH_HOST_DEAD starts the count again" {
  lost_host_item
  run cmd_reap
  [ -s "$MISS" ] || fail "no mark for the host that did not answer"
  # It answers, its session alive: the mark goes.
  rm "$NOTES_FIXTURE/ssh.rc"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  [ ! -e "$MISS" ] || fail "a host that answered kept its mark"
  [ -n "$(qitem running fix-crash)" ] || fail "re-queued an item whose host answered"
  # Unanswered again, but the last miss before this one is older than the window: no reap saw it
  # down in between, so the count starts over instead of re-queueing.
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  echo $(( $(date +%s) - 2 * DISPATCH_HOST_DEAD )) > "$MISS"
  touch -d "-$(( DISPATCH_HOST_DEAD + 100 )) seconds" "$MISS"
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "a gap in the misses re-queued the item"
  [ "$(cat "$MISS")" -gt $(( $(date +%s) - 60 )) ] || fail "the count did not start over"
}


@test "reap: an item on a lost host with an open PR is requeued without salvage, its brief continuing the PR" {
  lost_host_item
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"dispatch_model\":\"opus\"}"'
  agent-queue set fix-crash pr=o/game#12 lane_run=r-lost >/dev/null
  printf "OPEN -\n" > "$NOTES_FIXTURE/pr.state"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/pr.state"'
  run cmd_reap
  echo $(( $(date +%s) - DISPATCH_HOST_DEAD - 100 )) > "$MISS"
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (its host razer-laptop is lost)'
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .salvage // "-", .lost] | join("|")' <<<"$it")" 'queued|-|razer-laptop sid-a'
  # Its tree stays on the host that does not answer: an archive would wait on its dead ssh (reap_settle, ar-9532).
  if grep -q "fix-crash's tree" "$FLEET_DISPATCH_JOURNAL"; then fail "reap tried to archive a tree on a lost host"; fi
  # The run went with the machine: counted by its cause, never scored (ar-4725).
  assert_called 'model-lane outcome r-lost unrated --cause lost'
  run item_brief "$it"
  assert_output --partial 'already opened o/game#12'
  refute_output --partial 'left its unfinished work on branch'
}


@test "reap: a review item on a lost host stays parked in review" {
  lost_host_item
  agent-queue move fix-crash review >/dev/null
  sed -i 's/^session: .*/&\nhost: razer-laptop/' "$(qitem review fix-crash)"
  run cmd_reap
  echo $(( $(date +%s) - DISPATCH_HOST_DEAD - 100 )) > "$MISS"
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  [ -n "$(qitem review fix-crash)" ] || fail "a parked review item was requeued for its lost host"
}


@test "reap counts no miss for a worker while this machine itself has not reached the store: the fault may be here" {
  lost_host_item
  stub store-sync-age 'exit 1'
  mkdir -p "${MISS%/*}"; echo $(( $(date +%s) - DISPATCH_HOST_DEAD - 100 )) > "$MISS"; touch -d '-100 seconds' "$MISS"
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  [ -n "$(qitem running fix-crash)" ] || fail "a dispatcher cut off re-queued a worker's item"
  grep -q 'this machine has not synced the store in 30 minutes either' "$FLEET_DISPATCH_JOURNAL" || fail 'no log line for the missing witness'
}


# The ctl-hel1-to-workstation shape (2026-12-17): the lease holder could not resolve the workstation's house-only .lan
# name, so its reap read the workstation lost while every other home reached it and its sessions ran on.
@test "reap re-queues no item of a worker only this machine cannot reach: a lease home that reaches it keeps it running (ar-10186)" {
  lost_host_item
  stub fleet-host-run 'exit 0'   # ctl-hel1's own ssh to razer-laptop answers
  mkdir -p "${MISS%/*}"; echo $(( $(date +%s) - DISPATCH_HOST_DEAD - 100 )) > "$MISS"; touch -d '-100 seconds' "$MISS"
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  [ -n "$(qitem running fix-crash)" ] || fail "re-queued a live item its host's other lease home still reaches"
  grep -q 'ssh .*kb@192.0.2.27' "$NOTES_FIXTURE/calls.log" || fail 'ctl-hel1 was never asked'
  grep -q "razer-laptop has not answered here for ${DISPATCH_HOST_DEAD}s but answers ctl-hel1, so this machine's link to it is the fault" "$FLEET_DISPATCH_JOURNAL" || fail 'no log line naming the peer that reaches it'
}


@test "reap re-queues no item of a lost-looking worker while no other lease home answers to confirm it (ar-10186)" {
  lost_host_item
  rm "$NOTES_FIXTURE/ssh.up"   # ctl-hel1 does not answer this machine either
  mkdir -p "${MISS%/*}"; echo $(( $(date +%s) - DISPATCH_HOST_DEAD - 100 )) > "$MISS"; touch -d '-100 seconds' "$MISS"
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  [ -n "$(qitem running fix-crash)" ] || fail "re-queued an item with no second witness that its host is down"
  grep -q 'no other lease home answered to confirm it is down' "$FLEET_DISPATCH_JOURNAL" || fail 'no log line for the missing second witness'
}


@test "reap takes no second lease home's miss as a witness when that home cannot resolve the worker's name either (ar-10186 review)" {
  lost_host_item
  stub fleet-host-run 'echo "ssh: Could not resolve hostname pc-home.lan: Name or service not known" >&2; exit 255'
  mkdir -p "${MISS%/*}"; echo $(( $(date +%s) - DISPATCH_HOST_DEAD - 100 )) > "$MISS"; touch -d '-100 seconds' "$MISS"
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "a home that shares this machine's resolver fault confirmed a live worker lost"
  grep -q 'no other lease home answered to confirm it is down' "$FLEET_DISPATCH_JOURNAL" || fail 'counted a resolver fault as a witness'
}


@test "a dotfiles PR landed on any host is pulled on every roster host, the lease holder and each peer, once, and a peer that does not answer is tried until it does (ar-2453, ar-8165)" {
  local pub="$SANDBOX/dot" priv="$SANDBOX/dot-private" dir="$SANDBOX/cursors" d
  for d in "$pub" "$priv"; do git init -q "$d"; done
  git -C "$pub" remote add origin git@github.com:Me/.dotfiles.git
  git -C "$priv" remote add origin https://github.com/Me/.dotfiles-private
  mkdir -p "$dir"
  # This machine is `state`; hp answers over ssh (its calls log under $SANDBOX/hp); idle-worker does not (255).
  sandbox_fleet --self hp
  stub autopull 'echo "autopull $*" >> "$NOTES_FIXTURE/calls.log"; [ ! -e "$NOTES_FIXTURE/down" ]'
  stub dotfiles-autopull 'echo "dotfiles-autopull $*" >> "$NOTES_FIXTURE/calls.log"'
  pull_fixture "$pub" "$priv"
  export DOTFILES_AUTOPULL="$SANDBOX/bin/autopull"
  unset INVOCATION_ID
  echo '{"ts":"2026-11-23T20:00:00-08:00","action":"done","pr":"Me/.dotfiles#3"}' > "$NOTES_INGEST"
  # The first read starts at the end of the record: what landed before it pulls nothing.
  pull_read "$dir"
  assert_success
  assert_not_called "autopull --now $SANDBOX/dot"
  # A landing this machine merged (razer-laptop holding the lease) or one imported from a worker: the
  # record holds both, and the read pulls the checkout here and on every peer.
  printf '%s\n' '{"ts":"2026-11-23T21:03:17-08:00","action":"done","pr":"me/.dotfiles-private#1312"}' \
    '{"ts":"2026-11-23T21:04:00-08:00","action":"item-set","pr":"Me/.dotfiles#4"}' \
    '{"ts":"2026-11-23T21:05:00-08:00","action":"done","pr":"Me/home-config#9 1080"}' >> "$NOTES_INGEST"
  pull_read "$dir"
  assert_success
  refute_output --partial 'failed to start'
  assert_called "autopull --now $priv --bg"
  NOTES_FIXTURE="$SANDBOX/hp" assert_called_soon "dotfiles-autopull --now $HOME/.dotfiles-private --bg"
  # An item-set naming a PR pulls nothing, nor does a repo with no stowed checkout.
  assert_not_called "autopull --now $pub --bg"
  NOTES_FIXTURE="$SANDBOX/hp" assert_not_called "--now $HOME/.dotfiles "
  assert_equal "$(cat "$dir/pull.pending")" 'idle-worker priv'
  # The next read with nothing new pulls nothing that started, and asks idle-worker again.
  : > "$NOTES_FIXTURE/calls.log"; : > "$SANDBOX/hp/calls.log"
  pull_read "$dir"
  assert_not_called "autopull --now $SANDBOX/dot"
  assert_called 'idle-worker'
  NOTES_FIXTURE="$SANDBOX/hp" assert_not_called 'dotfiles-autopull'
  # A failed start here is said and stays pending; a host gone from the roster is dropped.
  sandbox_fleet --self hp
  sed -i '/idle-worker/,/fleet_place/d' "$FLEET_INVENTORY"
  touch "$NOTES_FIXTURE/down"
  echo '{"ts":"2026-11-23T22:00:00-08:00","action":"done","pr":"Me/.dotfiles#5"}' >> "$NOTES_INGEST"
  pull_read "$dir"
  assert_output --partial "record: dotfiles-autopull of pub on state failed to start (rc 1); the next read tries again"
  NOTES_FIXTURE="$SANDBOX/hp" assert_called_soon "dotfiles-autopull --now $HOME/.dotfiles --bg"
  assert_equal "$(cat "$dir/pull.pending")" 'state pub 1'
  # A new landing for a pair already pending keeps its count; one that keeps failing is said and dropped.
  echo '{"ts":"2026-11-23T22:01:00-08:00","action":"done","pr":"Me/.dotfiles#55"}' >> "$NOTES_INGEST"
  pull_read "$dir"
  assert_equal "$(cat "$dir/pull.pending")" 'state pub 2'
  pull_read "$dir"
  assert_output --partial "record: dotfiles-autopull of pub on state failed to start 3 times (rc 1); dropped; run there: dotfiles-autopull --now ~/.dotfiles"
  [ ! -s "$dir/pull.pending" ] || fail "a pair past its tries stayed pending: $(cat "$dir/pull.pending")"
  echo 'state pub 1' > "$dir/pull.pending"
  rm "$NOTES_FIXTURE/down"; : > "$NOTES_FIXTURE/calls.log"
  pull_read "$dir"
  assert_called "autopull --now $pub --bg"
  [ ! -s "$dir/pull.pending" ] || fail "a started pull stayed pending: $(cat "$dir/pull.pending")"
  # A line still being appended is read once it is whole.
  : > "$NOTES_FIXTURE/calls.log"
  printf '%s' '{"ts":"2026-11-23T22:20:00-08:00","action":"done","pr":"Me/.dot' >> "$NOTES_INGEST"
  pull_read "$dir"
  assert_not_called "autopull --now $SANDBOX/dot"
  # A line jq cannot read drops no done line after it.
  printf '%s\n' 'files-private#7"}' 'not json {' '{"ts":"2026-11-23T22:21:00-08:00","action":"done","pr":"Me/.dotfiles#8"}' >> "$NOTES_INGEST"
  pull_read "$dir"
  assert_called "autopull --now $priv --bg"
  assert_called "autopull --now $pub --bg"
  # Under a unit the pull here starts in a scope that unloads if a stop kills systemd-run before the
  # manager attaches it, so a lost start leaves no failed run-p*.scope for triage (ar-6516).
  # The scope outlives the unit, so it keeps no TMPDIR inside the unit's RuntimeDirectory, which systemd
  # removes on the stop (fleet-state's TMPDIR=%t/fleet-state failed every rustc of the pass, ar-8416).
  stub systemd-run 'echo "systemd-run $*" >> "$NOTES_FIXTURE/calls.log"; echo "scope TMPDIR=${TMPDIR-unset} RUNTIME_DIRECTORY=${RUNTIME_DIRECTORY-unset}" >> "$NOTES_FIXTURE/calls.log"'
  # Exported as globals, as systemd hands them over: unset on a prefix assignment drops only that
  # layer and shows the sandbox's TMPDIR beneath it.
  mkdir -p "$SANDBOX/run/other" "$SANDBOX/run/fleet-state" "$SANDBOX/tmp/own"
  local sandbox_tmp=$TMPDIR
  export RUNTIME_DIRECTORY="$SANDBOX/run/other:$SANDBOX/run/fleet-state" TMPDIR="$SANDBOX/run/fleet-state"
  : > "$NOTES_FIXTURE/calls.log"
  echo '{"ts":"2026-11-23T22:30:00-08:00","action":"done","pr":"Me/.dotfiles#6"}' >> "$NOTES_INGEST"
  INVOCATION_ID=abc pull_read "$dir"
  assert_success
  assert_called "systemd-run --user --scope --expand-environment=no --quiet --collect $SANDBOX/bin/autopull --now $pub --bg"
  assert_called "scope TMPDIR=unset RUNTIME_DIRECTORY=unset"
  # A TMPDIR of the unit's own choosing outside its runtime dir stays.
  export RUNTIME_DIRECTORY="$SANDBOX/run/fleet-state" TMPDIR="$SANDBOX/tmp/own"
  : > "$NOTES_FIXTURE/calls.log"
  echo '{"ts":"2026-11-23T22:31:00-08:00","action":"done","pr":"Me/.dotfiles#9"}' >> "$NOTES_INGEST"
  INVOCATION_ID=abc pull_read "$dir"
  assert_success
  assert_called "scope TMPDIR=$SANDBOX/tmp/own RUNTIME_DIRECTORY=unset"
  unset RUNTIME_DIRECTORY
  export TMPDIR=$sandbox_tmp
}


# A headless gateway run's pane opens its transcript after its tail (gateway.rs); reap closes it
# by the record start_session left in $DIR/replay, since a move to queued drops the item's session.
@test "reap closes a headless run's replay once its item leaves review, keeps it in review on its session, and settles a running item whose replay opened" {
  project game beta "$SANDBOX/repos/game"
  printf '%s\n' '{"harnesses": {"paid": {"launcher": "opencode", "sandbox": "pub"}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  stub agent-panel 'exit 0'
  stub agent-ask 'exit 0'
  # landed: done, replay open. parked: in review on it. requeued: back in queued/, so no session.
  # ended: its session is gone, so no mark either. taken: done, its session live but not the replay (no mark).
  # opened: still running, its replay open: the tail did not move it.
  # old: an older run of parked whose replay is still open, since parked was requeued and restarted.
  mkdir -p "$FLEET_DISPATCH_DIR/replay"
  rec() { echo "$FLEET_DISPATCH_DIR/replay/${1%%:*}@game-agent-${1#*:}"; }
  for s in landed parked requeued ended taken opened; do
    started_item "$s" "lab:game-agent-$s"
    printf 'lab\tgame-agent-%s\t\n' "$s" > "$(rec "$s:$s")"
    case $s in taken | ended) ;; *) printf "%s\n" "$s" > "$NOTES_FIXTURE/tmux.option.game-agent-$s.@headless" ;; esac
  done
  sed -i 's/^agent: claude/agent: paid/' "$AGENT_QUEUE_DIR"/running/*.md
  agent-queue move landed done --status ok >/dev/null
  agent-queue move taken done --status ok >/dev/null
  agent-queue move parked review >/dev/null
  agent-queue move requeued queued >/dev/null
  printf 'lab\tgame-agent-old\t\n' > "$(rec parked:old)"; echo parked > "$NOTES_FIXTURE/tmux.option.game-agent-old.@headless"
  printf 'game-agent-%s\n' landed parked requeued taken opened old > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_success
  for s in landed:landed requeued:requeued opened:opened parked:old; do
    assert_called "tmux-close -L lab session game-agent-${s#*:}"
    [ ! -e "$(rec "$s")" ] || fail "the record of $s outlived its close"
  done
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-opened.md)" status)" failed
  grep -q 'closed game-agent-landed: the headless run of queue item landed left its run (done)' "$FLEET_DISPATCH_JOURNAL"
  # NEGATIVE CONTROL: a close by the record alone would kill a session another run now holds.
  for s in parked taken ended; do assert_not_called "tmux-close -L lab session game-agent-$s"; done
  [ -n "$(qitem review parked)" ] || fail "a replay in review moved its item"
  [ -e "$(rec parked:parked)" ] && [ -e "$(rec taken:taken)" ] || fail "a kept replay lost its record"
  [ ! -e "$(rec ended:ended)" ] || fail "a gone session kept its record"
  # An item in review on its replay's session (a run that asked from review) keeps it too.
  started_item asked lab:game-agent-asked '' '' human review
  printf 'lab\tgame-agent-asked\t\n' > "$(rec asked:asked)"; echo asked > "$NOTES_FIXTURE/tmux.option.game-agent-asked.@headless"
  echo game-agent-asked >> "$NOTES_FIXTURE/tmux.sessions.lab"
  run reap_replays
  assert_not_called "tmux-close -L lab session game-agent-asked"
  # A Claude item's open session is never read as a replay, whatever its tmux options say.
  started_item live lab:game-agent-live
  echo game-agent-live >> "$NOTES_FIXTURE/tmux.sessions.lab"
  echo live > "$NOTES_FIXTURE/tmux.option.game-agent-live.@headless"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-live:1\",\"status\":\"busy\",\"session_id\":\"sl\"}"'
  run cmd_reap
  [ -n "$(qitem running live)" ] || fail "a Claude item was settled by a replay mark"
}


@test "reap reads a peer host's item from origin first: one its session closed ok there is not failed here (ar-4091)" {
  gone_remote_item
  : > "$NOTES_FIXTURE/origin-close"
  run cmd_reap
  assert_success
  # An origin read (`fresh`): a clean `--now` fetches nothing (ar-6542), and a full sync waits on the backup push (ar-8263).
  grep -qx 'store-sync fresh' "$NOTES_FIXTURE/calls.log" || fail "reap did not read origin in the foreground before settling"
  # The agent store alone: reap reads the queue, so a notes remote that is down holds no item.
  ! grep -q -- '--store notes' "$NOTES_FIXTURE/calls.log" || fail "reap read the notes store"
  refute_output --partial 'failed queue item fix-crash'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status)" ok
  assert_equal "$(qfield "$f" merged)" abc123
  # The pass listed it running, so its worker reads ahead of that list, not of this store's fresh read (ar-11170 review).
  ! grep -q 'left for a later pass' "$FLEET_DISPATCH_JOURNAL" || fail "a close this pass pulled read as a worker ahead of this store"
  grep -qF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log" || fail "reap left the closed run's tree on its worker"
}


@test "reap leaves a peer host's item running while this store cannot reach origin, and fails it once it can" {
  gone_remote_item
  : > "$NOTES_FIXTURE/origin-down"
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "settled a peer host's item from a store that could not read origin"
  grep -q 'queue item fix-crash left for the next pass' "$FLEET_DISPATCH_JOURNAL" || fail 'no log line for the skipped item'
  rm "$NOTES_FIXTURE/origin-down"
  run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept an item whose remote session is gone once origin answered"
}


@test "reap counts a store that could not be read at origin as not fresh, so it settles no peer host's item" {
  gone_remote_item
  stub store-sync 'exit 1'
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "settled a peer host's item with no COMPLETE sync"
}


# 2026-12-21 (ar-11170): hp-victus closed can-we-right P256 ok at 14:09 with #6705 while its store sat in a merge conflict,
# and razer-laptop's reap, its own store level with origin, failed the item at 14:17.
@test "reap never fails an item its worker closed ok while that worker's store cannot reach origin, and the ok close stands (ar-11170)" {
  blocked_worker "done" "pr=o/game#12" "merged=abc123"
  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item fix-crash'
  [ -n "$(qitem running fix-crash)" ] || fail "settled an item its worker's store holds closed"
  run cmd_reap
  assert_equal "$(grep -c "queue item fix-crash left for a later pass: razer-laptop's store reads it done with PR o/game#12" "$FLEET_DISPATCH_JOURNAL")" 1
  # The conflict is resolved: the worker's sync pushes, and this store takes the close from origin.
  rm "$NOTES_FIXTURE/worker-stuck"; : > "$NOTES_FIXTURE/origin-close"
  run cmd_reap
  assert_success
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status)" ok
  assert_equal "$(qfield "$f" pr)" 'o/game#12'
}


@test "reap leaves an item its worker parked in review on a PR this store has not seen (ar-11170)" {
  blocked_worker review "pr=o/game#12"
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "settled an item its worker's store holds in review"
  grep -q "razer-laptop's store reads it review with PR o/game#12" "$FLEET_DISPATCH_JOURNAL" || fail 'no log line names the PR'
}


@test "reap leaves a worker's running item while that worker's store cannot reach origin, and fails it once it can (ar-11170)" {
  blocked_worker running
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "settled an item whose worker cannot push"
  grep -q "razer-laptop's store has not reached origin.*merge conflict" "$FLEET_DISPATCH_JOURNAL" || fail 'no log line says why'
  # Negative control: the same item, its worker's store current and still reading it running, is a run that never closed it.
  rm "$NOTES_FIXTURE/worker-stuck"
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash'
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "the mark outlived the wait"
}


@test "reap leaves a worker's item when the worker does not say what its store holds (ar-11170)" {
  blocked_worker running
  rm "$NOTES_FIXTURE/worker-stuck"
  rm "$(ls "$WORKER_QUEUE"/running/*-fix-crash.md)"
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "settled an item its worker said nothing about"
  grep -q 'razer-laptop did not say what its store holds' "$FLEET_DISPATCH_JOURNAL" || fail 'no log line says why'
}


@test "reap: a worker wait that stood DISPATCH_ORPHAN_HOURS asks once, and its end drops that ask and settles the item (ar-11170)" {
  blocked_worker running
  run cmd_reap
  sed -i "1s/^[0-9]*/$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 ))/" "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  local id; id=$(agent-queue show fix-crash --json | jq -r '.ask // ""')
  [ -n "$id" ] || fail "no ask after DISPATCH_ORPHAN_HOURS: $output"
  assert_equal "$(sed -n 's/^status: //p' "$HOME"/.agent/asks/*/"$id".md)" pending
  [ -n "$(qitem running fix-crash)" ] || fail "the wait's ask moved the item"
  rm "$NOTES_FIXTURE/worker-stuck"
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash'
  refute_output --partial "on ask $id"
  ! grep -qx 'status: pending' "$HOME"/.agent/asks/*/"$id".md || fail "ask $id outlived the wait it was filed for"
}


# ar-4452: ar-4025 started at once, was requeued after a partial landing, then waited on load behind agent items.
@test "reap: a requeued item of the human's goes back through agent-queue start" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes from=human >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash'
  [ -e "$AGENT_QUEUE_DIR/events/fix-crash.start" ] || fail 'the requeue asked dispatch for no start'
}


@test "reap: the same requeue of an item an agent filed starts nothing (negative control)" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes from=auto:filer >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash'
  [ ! -e "$AGENT_QUEUE_DIR/events/fix-crash.start" ] || fail 'the requeue asked dispatch for a start'
}


@test "reap: a requeued item of the human's keeps add's guards: a low one waits and says so" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes from=human priority=low >/dev/null
  run cmd_reap
  assert_success
  [ ! -e "$AGENT_QUEUE_DIR/events/fix-crash.start" ] || fail 'the requeue asked dispatch for a start'
  assert_output --partial 'fix-crash is low priority, so a dispatch pass starts it in its turn'
}


@test "reap: a human item requeued after a usage limit is not hand-started into the same limit (negative control)" {
  codex_end_item th-lim '{"type":"task_complete","error":{"message":"x","codex_error_info":"usage_limit_exceeded"}}'
  agent-queue set cx from=human >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item cx'
  [ ! -e "$AGENT_QUEUE_DIR/events/cx.start" ] || fail 'the requeue asked dispatch for a start'
}


# 2026-12-09 (ar-8628): ar-8356 ran on hp-victus with Claude ids and a tmux session recorded, and its session ended
# with the item running and its PR in open_pr:. The holder's store could not reach origin for 40 minutes (the conflict #5382 fixed), so
# every reap left it; the first pass after the store merged origin parked it in review on its open PR.
@test "reap parks a worker's item whose tmux session is gone in review on its open PR once this store reaches origin (ar-8628)" {
  pr_item OPEN
  worker '2.0 16 1 50'
  f=$(qitem running fix-crash)
  sed -i 's/^pr: /open_pr: /; s/^session: .*/&\nhost: razer-laptop\nsessions: aaa-1 aaa-2/' "$f"
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub store-sync 'case " $* " in *" --bg "*) exit 0 ;; esac; [ ! -e "$NOTES_FIXTURE/origin-down" ]'
  : > "$NOTES_FIXTURE/origin-down"
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "settled a worker's item from a store that could not read origin"
  grep -q 'queue item fix-crash left for the next pass' "$FLEET_DISPATCH_JOURNAL" || fail 'the item was not left by the freshness skip'
  rm "$NOTES_FIXTURE/origin-down"
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "a worker's item whose tmux session is gone was not released once origin answered"
  grep -qF 'queue item fix-crash in review on its open PR o/game#12' "$FLEET_DISPATCH_JOURNAL" || fail "no log line for the review park"
}


@test "a done line a catch-up import put in behind the read's offset is read from the record's rewind mark, and the next read goes on from its offset (ar-10097)" {
  local pub="$SANDBOX/dot" priv="$SANDBOX/dot-private" dir="$SANDBOX/cursors" d z a w b
  for d in "$pub" "$priv"; do git init -q "$d"; done
  git -C "$pub" remote add origin git@github.com:Me/.dotfiles.git
  git -C "$priv" remote add origin https://github.com/Me/.dotfiles-private
  mkdir -p "$dir"
  sandbox_fleet --self hp
  stub autopull 'echo "autopull $*" >> "$NOTES_FIXTURE/calls.log"'
  stub dotfiles-autopull 'echo "dotfiles-autopull $*" >> "$NOTES_FIXTURE/calls.log"'
  pull_fixture "$pub" "$priv"
  export DOTFILES_AUTOPULL="$SANDBOX/bin/autopull"
  unset INVOCATION_ID
  a='{"ts":"2026-12-16T18:00:00-08:00","action":"item-set","pr":"Me/.dotfiles#2"}'
  b='{"ts":"2026-12-16T21:00:00-08:00","action":"item-set","pr":"Me/.dotfiles#3"}'
  z='{"ts":"2026-12-16T17:00:00-08:00","action":"done","pr":"Me/.dotfiles-private#6"}'
  printf '%s\n' "$z" "$a" "$b" > "$NOTES_INGEST"
  # The first read starts at the end even with a mark: a whole worker record imported before it is not news.
  echo 0 > "$SANDBOX/ingest.rewound"
  pull_read "$dir"
  assert_not_called "autopull --now $priv"
  [ ! -e "$SANDBOX/ingest.rewound" ] && [ ! -e "$dir/pull.rewound" ] || fail "the first read kept the mark"
  assert_equal "$(cat "$dir/pull.offset")" "$(stat -c %s "$NOTES_INGEST")"
  # A worker back after hours: notes ingest import puts its done line in at its stamp, behind the
  # offset, and marks the byte it rewrote from (ingest.rs `rewound`).
  w='{"ts":"2026-12-16T19:00:00-08:00","action":"done","pr":"Me/.dotfiles-private#7"}'
  printf '%s\n' "$z" "$a" "$w" "$b" > "$NOTES_INGEST"
  echo "$(( ${#z} + ${#a} + 2 ))" > "$SANDBOX/ingest.rewound"
  pull_read "$dir"
  assert_success
  assert_called "autopull --now $priv --bg"
  [ ! -e "$SANDBOX/ingest.rewound" ] && [ ! -e "$dir/pull.rewound" ] || fail "the rewind mark outlived the read that took it"
  assert_equal "$(cat "$dir/pull.offset")" "$(stat -c %s "$NOTES_INGEST")"
  # The next read with nothing new goes on from its offset and pulls nothing.
  : > "$NOTES_FIXTURE/calls.log"
  pull_read "$dir"
  assert_not_called "autopull --now $priv"
  # A mark a killed read took but did not finish is read by the next one.
  : > "$NOTES_FIXTURE/calls.log"
  printf '%s\n' "$z" "$a" "$w" '{"ts":"2026-12-16T20:00:00-08:00","action":"done","pr":"Me/.dotfiles#4"}' "$b" > "$NOTES_INGEST"
  echo "$(( ${#z} + ${#a} + ${#w} + 3 ))" > "$dir/pull.rewound"
  pull_read "$dir"
  assert_called "autopull --now $pub --bg"
  [ ! -e "$dir/pull.rewound" ] || fail "a finished read kept the taken mark"
}
