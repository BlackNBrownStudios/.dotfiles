#!/usr/bin/env bats
# A part of fleet_dispatch_reap_ended.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 156 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'fleet_dispatch_reap_ended'


# ar-9811: two runs ended without the final landing and it sat DISPATCH_ORPHAN_HOURS unreleased, so reap asks the human, and the partial waits on that
# ask in queued/, held by its ask: tag (ar-10131); the answer releases it with the partial kept.
@test "reap: a partial whose second run ended without its final landing is held on one ask, and the answer releases it" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes 'pr=o/game#12 o/game#13' open_pr=o/game#13 landed_by=s1=o/game#12 >/dev/null
  run cmd_reap
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  sed -i "1s/^[0-9]*/$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 ))/" "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  local id; id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "queue item fix-crash (ask $id, queued on ask $id)"
  grep -q 'merged as a partial and two runs ended without the final landing' "$HOME/.agent/asks/game/$id.md"
  assert_not_called 'ptask game --owner agent add'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial, .open_pr, (.tags | test("(^| )ask:'"$id"'(=| |$)"))] | join(" ")')" 'queued yes o/game#13 true'
  run agent-queue next --json
  assert_failure
  run cmd_reap
  refute_output --partial 'fix-crash'
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$id" retry && agent-ask deliver --all ) >/dev/null 2>&1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'queued yes'
  run agent-queue next --json
  assert_equal "$(jq -r .slug <<<"$output")" fix-crash
}

# ar-10202: ucp-4319 landed every PR as a partial and parked in review on 2026-12-07; its stuck marker said asked
# for the board row filed before ar-9811, the item recorded no ask, so no ask was posted and it sat there for good.
@test "reap: a parked partial whose every PR landed, with an asked marker but no ask on record, is asked and parks on it" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes 'pr=o/game#12 o/game#13' 'landed_by=s1=o/game#12 s1=o/game#13' >/dev/null
  run cmd_reap
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  sed -i "1s/^.*/$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 )) 1/" "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  local id; id=$(agent-queue show fix-crash --json | jq -r '.ask // ""')
  [ -n "$id" ] || fail 'an asked marker with no ask on the item posted none'
  assert_output --partial "queue item fix-crash (ask $id, queued on ask $id)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
}

# ar-7078: ar-4985 parked in review on 2026-11-24 01:46 with .dotfiles#3343 open; it merged at 03:02 and the
# item sat a week, its note still reading "requeued". A parked partial with no ask (agent-ask refuses its post
# here) stays in review on the rest of its PRs.
@test "reap: a parked partial says so in its note, and goes back once the rest of its PRs merged after it parked" {
  local real="$SANDBOX/bin/agent-ask.real"; cp -P "$SANDBOX/bin/agent-ask" "$real"
  stub agent-ask "[ \"\$1\" != post ] || { echo 'asks dir not writable' >&2; exit 1; }; exec '$real' \"\$@\""
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes 'pr=o/game#12 o/game#13' open_pr=o/game#13 landed_by=s1=o/game#12 >/dev/null
  run cmd_reap
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r .state <<<"$it")" review
  run note_head "$it"
  assert_output 'session game-agent-1 ended again without its final landing; parked in review until its after: item or the rest of its PRs land'
  agent-queue set fix-crash review=2026-01-01T00:00:00Z >/dev/null
  # NEGATIVE CONTROLS: its PR still open, merged before it parked, or every PR already landed: it stays parked,
  # and the park note is written once.
  echo 'OPEN -' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  echo 'MERGED 2025-12-01T00:00:00Z' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  agent-queue set fix-crash 'landed_by=s1=o/game#12 s2=O/game#13' >/dev/null
  echo 'MERGED 2026-06-01T00:00:00Z' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r .state <<<"$it")" review
  [[ "$(jq -r .note <<<"$it")" != *"ended again"*"ended again"* ]] || fail 'the park note was written twice'
  agent-queue set fix-crash landed_by=s1=o/game#12 >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial, now that o/game#13 merged)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'queued yes'
  # That run also ends without the landing: it parks again, and the merge it acted on does not send it back.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
}


# ar-6520 ran twice on ask KchbZD: a partial whose run ended on its own pending ask waits queued on that ask
# (ar-10131), the partial kept, and dispatch starts it only once the answer releases it.
@test "reap: a partial whose run ended on a pending ask waits queued on it, its partial kept" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  id=$(agent-ask post --project game --task fix-crash --options 'a=exempt it|b=keep the cap' 'exempt the gaps?')
  run cmd_reap
  grep -q "queue item fix-crash queued on ask $id: its final landing waits on it" "$FLEET_DISPATCH_JOURNAL" || fail "the hold was not logged"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial, .pr, .tags] | join(" ")')" "queued yes o/game#12 ask:$id=a+b"
  run agent-queue next --json
  assert_failure
  run cmd_reap
  refute_output --partial 'fix-crash'
}


# ar-2897: kblack0610/asset-library-hd#4, a repo gh does not know, logged "could not read PR" on every pass.
@test "reap: a gone item whose PR cannot be read is logged once, and parks on one ask once it has stood DISPATCH_ORPHAN_HOURS (ar-9811)" {
  pr_item OPEN
  : > "$NOTES_FIXTURE/pr.state"   # gh cannot read the PR
  run cmd_reap
  refute_output --partial 'ask'
  run cmd_reap
  assert_equal "$(grep -c 'could not read PR o/game#12' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_equal "$(grep -c 'session game-agent-1 gone' "$NOTES_FIXTURE/calls.log")" 0
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  # it has stood DISPATCH_ORPHAN_HOURS: one ask it waits on, no row, no page, then nothing more
  sed -i "1s/^[0-9]*/$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 ))/" "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  local id; id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "queue item fix-crash (ask $id, queued on ask $id)"
  grep -q 'reap has not read PR o/game#12' "$HOME"/.agent/asks/*/"$id".md || fail "ask $id lacks the cause"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_not_called 'ptask game --owner agent add'
  assert_equal "$(grep -c 'agent-notify' "$NOTES_FIXTURE/calls.log")" 0
  # read again, it waits on the human's answer, which releases it onto its open PR
  printf 'OPEN - 1111111111111111111111111111111111111111 PENDING\n' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "a PR read again left its stuck marker"
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$id" retry && agent-ask deliver --all ) >/dev/null 2>&1
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
}


@test "reap: a merged PR whose forge reads no merge commit is logged once, and settles once the commit reads" {
  pr_item MERGED -
  run cmd_reap
  run cmd_reap
  assert_equal "$(grep -c 'merged with no merge commit its forge could read' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" done
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "a settled item left its stuck marker"
}


# ar-8935: hp-victus froze about 07:43Z on 2026-12-10 and was power-cycled at 08:47Z; once it answered again,
# its sessions read as gone and reap closed about 11 of its items failed stopped.
@test "reap re-queues the item of a worker that rebooted after its run started, as a lost host's, from its pushed branch" {
  gone_remote_item
  sed -i 's/^session: .*/&\nsessions: sid-a/' "$(qitem running fix-crash)"
  agent-queue set fix-crash branch=feat/fix@abc123 'note=patched the parser, tests next' >/dev/null
  date -ud 2026-11-03T11:00:00Z +%s > "$NOTES_FIXTURE/ssh.btime"   # an hour after started_item's start
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (its host razer-laptop is lost to a reboot)'
  refute_output --partial 'failed queue item fix-crash'
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .salvage, .lost, .oom // "-"] | join("|")' <<<"$it")" 'queued|feat/fix@abc123|razer-laptop sid-a|-'   # a reboot is no mark on the host (place_host)
  [[ "$(jq -r .note <<<"$it")" == "session game-agent-1 lost with its host razer-laptop, which booted at 2026-11-03T11:00:00Z after the run started; requeued from feat/fix@abc123; was: patched the parser, tests next" ]] || fail "note: $(jq -r .note <<<"$it")"
  # The worker answers again, so the dead run's tree is archived there, not left holding a slot (ar-10366).
  grep -qF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log" || fail "reap left the rebooted run's tree on its worker"
}


@test "negative control: a worker that booted before the run started, or a run a reap read live after the boot, ends as any gone run does" {
  gone_remote_item
  date -ud 2026-11-03T09:00:00Z +%s > "$NOTES_FIXTURE/ssh.btime"   # an hour before fix-crash started
  # fix-two started before that boot, and a restore reopened it after: its started: is the old one, so the
  # reap that reads it live is the witness that it outlived the boot.
  started_item fix-two lab:game-agent-2 run
  sed -i 's/^started: .*/started: 2026-11-03T08:00:00Z/; s/^session: .*/&\nhost: razer-laptop/' "$(qitem running fix-two)"
  printf 'game-agent-2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  [ -z "$(qitem queued fix-crash)" ] || fail "a boot before the run started re-queued it"
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md 2>/dev/null)" ] || fail "the gone run did not settle: $output"
  [ -n "$(qitem running fix-two)" ] || fail "settled a live run"
  [ -e "$FLEET_DISPATCH_DIR/host-live/fix-two" ] || fail "no live mark for a run read live on its worker"
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-two'
  [ -z "$(qitem queued fix-two)" ] || fail "a run read live after the boot was re-queued as lost"
  [ -z "$(qitem running fix-two)" ] || fail "the gone run did not settle: $output"
}


# ar-11264: item_sessions lists a run on the lease holder itself with no host, so reap never asked about its OOM kill and
# closed it failed stopped (ar-9642, ar-9651, ar-9584 and ar-9862 on razer-laptop).
@test "reap re-queues the item whose agent scope on the lease holder itself an OOM kill ended" {
  gone_local_item
  sed -i 's/^session: .*/&\nsessions: sid-a/' "$(qitem running fix-crash)"
  agent-queue set fix-crash branch=feat/fix@abc123 >/dev/null
  printf '%s\n' 'agent-game-fix\x2dcrash-4242.scope: systemd-oomd killed 51 process(es) in this unit.' > "$NOTES_FIXTURE/ssh.journal"
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (oom-killed on state)'
  refute_output --partial 'failed queue item fix-crash'
  grep -qF "journalctl --user -u agent-*-fix\\x2dcrash-*.scope --since @$(date -ud 2026-11-03T10:00:00Z +%s)" "$NOTES_FIXTURE/calls.log" ||
    fail "this machine's journal was not read for the item's scopes since its start: $(grep journalctl "$NOTES_FIXTURE/calls.log")"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .salvage, .lost, .oom] | join("|")')" 'queued|feat/fix@abc123|state sid-a|state'
  grep -qF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log" || fail "reap left the OOM-killed run's tree"
}


@test "negative control: a run on the lease holder whose scope ended with no OOM kill closes failed" {
  gone_local_item
  printf '%s\n' 'agent-game-fix\x2dcrash-4242.scope: Deactivated successfully.' > "$NOTES_FIXTURE/ssh.journal"
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item fix-crash'
  refute_output --partial 'oom-killed'
  [ -z "$(qitem queued fix-crash)" ] || fail "a run with no OOM kill was re-queued as lost"
}


# ar-11284: the lease holder reboots too, and reap closed its runs failed: they are listed with no host.
@test "reap re-queues the item of the lease holder that rebooted after its run started" {
  gone_local_item
  echo "btime $(date -ud 2026-11-03T11:00:00Z +%s)" >> "$DISPATCH_PROC_STAT"   # an hour after started_item's start
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (its host state is lost to a reboot)'
  refute_output --partial 'failed queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .lost, .oom // "-"] | join("|")')" 'queued|state|-'
}


@test "negative control: a lease holder run a reap read live after the boot ends as any gone run does" {
  gone_local_item
  echo "btime $(date -ud 2026-11-03T11:00:00Z +%s)" >> "$DISPATCH_PROC_STAT"
  # A restore reopened both after the boot: fix-crash in its tmux session, hand in a hub window, with no session of its own.
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  started_item hand lab:game-agent-2
  sed -i 's/^session: .*/sessions: sid-x/' "$(qitem running hand)"
  sed -i 's/^session: .*/&\nsessions: sid-c/' "$(qitem running fix-crash)"
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%s,"sessionId":"sid-x"}' "$$" > "$HOME/.claude/sessions/$$.json"
  printf '{"pid":%s,"sessionId":"sid-c"}' "$PPID" > "$HOME/.claude/sessions/$PPID.json"
  run cmd_reap
  assert_success
  [ -e "$FLEET_DISPATCH_DIR/host-live/fix-crash" ] || fail "no live mark for a run whose Claude runs in its tmux session: $output"
  [ -e "$FLEET_DISPATCH_DIR/host-live/hand" ] || fail "no live mark for a run whose Claude runs with no tmux session: $output"
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  rm "$HOME/.claude/sessions/$PPID.json"   # fix-crash's run ends
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item fix-crash'
  [ -z "$(qitem queued fix-crash)" ] || fail "a run read live after the boot was re-queued as lost"
}


# ar-11284: a tmux session name comes back after a reboot, and reading it live would hide the reboot from the next pass.
@test "reap re-queues the rebooted lease holder's run whose tmux session is back without its Claude" {
  gone_local_item
  export DISPATCH_REAP_CONFIRM=0   # a miss settles on the second reap
  sed -i 's/^session: .*/&\nsessions: sid-a/' "$(qitem running fix-crash)"
  echo "btime $(date -ud 2026-11-03T11:00:00Z +%s)" >> "$DISPATCH_PROC_STAT"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"s9\"}"'
  run cmd_reap
  assert_success
  [ ! -e "$FLEET_DISPATCH_DIR/host-live/fix-crash" ] || fail "a tmux session with no Claude marked the run live"
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (its host state is lost to a reboot)'
}


# kernel_oom <task> <item unit> -- the kernel log's record of its kill of <task> in that item's agent scope.
kernel_oom() {
  local scope="agent-game-$2-4242.scope"
  printf 'oom-kill:constraint=CONSTRAINT_MEMCG,nodemask=(null),cpuset=%s,mems_allowed=0,oom_memcg=/user.slice,task_memcg=/user.slice/user-1000.slice/user@1000.service/app.slice/%s,task=%s,pid=7,uid=1000\n' \
    "$scope" "$scope" "$1" >> "$NOTES_FIXTURE/kernel.journal"
}


# ar-11284: an agent scope is OOMPolicy=continue, so a kernel kill of claude leaves it running: its unit logs only this
# line, and the kernel log names the process.
@test "reap re-queues the item whose agent scope the kernel OOM-killed in, the scope left running" {
  gone_remote_item
  printf '%s\n' 'agent-game-fix\x2dcrash-4242.scope: The kernel OOM killer killed some processes in this unit.' > "$NOTES_FIXTURE/ssh.journal"
  kernel_oom claude 'fix\x2dcrash'
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (oom-killed on razer-laptop)'
  refute_output --partial 'failed queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .oom] | join("|")')" 'queued|razer-laptop'
}


# ar-11284: a headless run killed after its replay opened reads as ended by that replay, a way of going reap asked no OOM kill about.
@test "reap re-queues the OOM-killed headless run whose replay opened on its worker" {
  gone_remote_item
  sed -i 's/^agent: claude/agent: paid/' "$(qitem running fix-crash)"
  mkdir -p "$FLEET_DISPATCH_DIR/replay"
  printf 'lab\tgame-agent-1\trazer-laptop\n' > "$FLEET_DISPATCH_DIR/replay/fix-crash@game-agent-1"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  echo fix-crash > "$NOTES_FIXTURE/tmux.option.game-agent-1.@headless"
  printf '%s\n' 'agent-game-fix\x2dcrash-4242.scope: The kernel OOM killer killed some processes in this unit.' > "$NOTES_FIXTURE/ssh.journal"
  kernel_oom opencode 'fix\x2dcrash'
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (oom-killed on razer-laptop)'
  refute_output --partial 'failed queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
}


# ar-9026: hp-victus's systemd-oomd killed ar-8589's whole agent scope at 06:31Z on 2026-12-11, and reap
# closed it failed stopped. The scope's item part is systemd-escaped, as claude-acct names it.
@test "reap re-queues the item whose agent scope on its worker an OOM kill ended, as a lost host's, from its pushed branch" {
  gone_remote_item
  sed -i 's/^session: .*/&\nsessions: sid-a/' "$(qitem running fix-crash)"
  agent-queue set fix-crash branch=feat/fix@abc123 'note=patched the parser, tests next' 'oom=hp-victus' >/dev/null   # an earlier OOM kill elsewhere stays on the list
  printf '%s\n' 'agent-game-fix\x2dcrash-4242.scope: systemd-oomd killed 51 process(es) in this unit.' \
    "agent-game-fix\\x2dcrash-4242.scope: Failed with result 'oom-kill'." > "$NOTES_FIXTURE/ssh.journal"
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (oom-killed on razer-laptop)'
  refute_output --partial 'failed queue item fix-crash'
  grep -qF "journalctl --user -u agent-*-fix\\x2dcrash-*.scope --since @$(date -ud 2026-11-03T10:00:00Z +%s)" "$NOTES_FIXTURE/calls.log" ||
    fail "the worker's journal was not read for the item's scopes since its start: $(grep journalctl "$NOTES_FIXTURE/calls.log")"
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .salvage, .lost, .oom] | join("|")' <<<"$it")" 'queued|feat/fix@abc123|razer-laptop sid-a|hp-victus razer-laptop'
  [[ "$(jq -r .note <<<"$it")" == "session game-agent-1 oom-killed on razer-laptop: an OOM kill ended its agent scope; requeued from feat/fix@abc123; was: patched the parser, tests next" ]] || fail "note: $(jq -r .note <<<"$it")"
  grep -q 'oom-killed on razer-laptop, queue item fix-crash requeued from feat/fix@abc123' "$FLEET_DISPATCH_JOURNAL" || fail 'no log line for the OOM kill'
  # ar-10366: OOM-killed runs' dirty trees, never archived, held about 40 of hp-victus's dotfiles slots, and every wt new there scanned them (18 s).
  grep -qF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log" || fail "reap left the OOM-killed run's tree on its worker"
}


# ar-9368: an oomd kill of a tmux pane scope logs only "systemd-oomd killed N process(es)", no "Failed with result"
# line (ar-9137 on razer-laptop, 2026-12-12), and reap closed it failed stopped.
@test "reap re-queues the item whose agent scope systemd-oomd killed with no Failed with result line" {
  gone_remote_item
  printf '%s\n' 'agent-game-fix\x2dcrash-4242.scope: systemd-oomd killed 28 process(es) in this unit.' \
    'agent-game-fix\x2dcrash-4242.scope: Consumed 5min 10.433s CPU time over 18h 16min wall clock time, 2G memory peak.' > "$NOTES_FIXTURE/ssh.journal"
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (oom-killed on razer-laptop)'
  refute_output --partial 'failed queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
}


# ar-11284: hp-victus's kernel killed a rustc inside agent scopes whose runs carried on; the unit logs the same line.
@test "negative control: a run whose child alone was OOM-killed ends as any gone run does" {
  gone_remote_item
  printf '%s\n' 'agent-game-fix\x2dcrash-4242.scope: The kernel OOM killer killed some processes in this unit.' > "$NOTES_FIXTURE/ssh.journal"
  kernel_oom rustc 'fix\x2dcrash'
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item fix-crash'
  refute_output --partial 'oom-killed'
  [ -z "$(qitem queued fix-crash)" ] || fail "a run that lost only a child was re-queued as lost"
}


@test "negative control: a run whose scope ended with no OOM kill, beside another item's that had one, ends as any gone run does" {
  gone_remote_item
  printf '%s\n' "agent-game-fix\\x2dcrash-4242.scope: Deactivated successfully." \
    "agent-game-fix\\x2dother-4343.scope: systemd-oomd killed 12 process(es) in this unit." \
    "agent-game-fix\\x2dother-4343.scope: The kernel OOM killer killed some processes in this unit." > "$NOTES_FIXTURE/ssh.journal"
  kernel_oom claude 'fix\x2dother'
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  refute_output --partial 'oom-killed'
  [ -z "$(qitem queued fix-crash)" ] || fail "a run with no OOM kill was re-queued as lost"
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md 2>/dev/null)" ] || fail "the gone run did not settle: $output"
}

# trainee_tail -- fix-crash is a trainee's run: run it, killed, on the pane line a sandboxed start composes for it
# (sandbox_wrap, gateway_replay), on this machine, in a linked worktree (w) that holds the half diff it left.
trainee_tail() {
  local m="$SANDBOX/main" cmd tail
  agent-queue set fix-crash trainee=paid:glm >/dev/null
  git init -q "$m" && git -C "$m" -c user.name=t -c user.email=t@t commit -qm base --allow-empty
  w="$SANDBOX/wt" && git -C "$m" worktree add -q "$w" 2>/dev/null
  printf 'half\n' > "$w/menu.md"
  echo '{"harnesses":{"paid":{"timeout_min":1}}}' > "$SANDBOX/tail-harnesses.json"
  cmd="sh -c 'exit 137'"
  HARNESSES="$SANDBOX/tail-harnesses.json" sandbox_wrap paid "$(agent-queue show fix-crash --json)" ses_tail '' '' glm
  run bash -c "cd $(printf %q "$w") && bash -c $(printf %q "$(gateway_replay "$cmd" "$tail" '' '' fix-crash true "$SANDBOX/srt.json")")"
}

# ar-11292: the tail is outside the run's agent scope, so it outlived the OOM kill and judged the half run before reap.
# This machine's item (no host:) with its replay open after the tail: reap reads that run by the replay (ar-11284).
@test "a trainee run an OOM kill ended is not judged by its tail: no patch, redo or review, and reap requeues it with oom:" {
  gone_local_item
  sed -i 's/^agent: claude/agent: paid/' "$(qitem running fix-crash)"
  mkdir -p "$FLEET_DISPATCH_DIR/replay"
  printf 'lab\tgame-agent-1\t\n' > "$FLEET_DISPATCH_DIR/replay/fix-crash@game-agent-1"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  echo fix-crash > "$NOTES_FIXTURE/tmux.option.game-agent-1.@headless"
  kernel_oom opencode 'fix\x2dcrash'
  trainee_tail
  assert_success
  assert_output --partial "run-oomed: an OOM kill ended fix-crash's run"
  refute_output --partial 'trainee-re'
  [ ! -e "$TRAINEE_DIR/fix-crash.patch" ] || fail "the half diff was saved for review"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  assert_equal "$(cat "$w/menu.md")" half   # left for reap's wt archive
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (oom-killed on state)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .oom] | join("|")')" 'queued|state'
  [ -z "$(agent-queue show review-fix-crash --json 2>/dev/null)" ] || fail "a review item for an OOM-killed run"
}

@test "negative control: a trainee run that ended with no OOM kill is judged by its tail as before" {
  gone_local_item
  trainee_tail
  assert_output --partial 'trainee-reject: fix-crash'   # this sandbox names no reviewer, so the review sends it back
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
}
