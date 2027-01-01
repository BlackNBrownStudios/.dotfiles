#!/usr/bin/env bats
# A part of fleet_dispatch_reap_settle.bats (see its header), split so each part fits one shard (ar-8486): reads of a gone
# item, lost records, archives, then the held items heldrows.rs returns and the merges settle_queued_merged closes.

load 'common'

# Confirmed gone stays gone: settle_item leaves an item whose PR is open parked in review, and it must not
# re-enter the mark-then-confirm cycle, logging a fresh miss and settling half as often.
@test "reap keeps a confirmed miss for an item it parks in review on its open PR" {
  pr_item OPEN
  sed -i 's/^agent: claude$/agent: claude\nsessions: old-1/' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\",\"session_id\":\"new-1\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0
  for _ in 1 2 3 4; do cmd_reap >/dev/null; done
  [ -n "$(qitem review fix-crash)" ] || fail "the item did not park in review"
  [ -e "$FLEET_DISPATCH_DIR/reap-miss/fix-crash" ] || fail "the confirmed mark was dropped"
  run grep -c 'is not on agent-panel' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
}

@test "reap reads the server from the item: a live session on default is kept, one gone from it is settled" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash default:game-agent-1 run '' 'board:game:fix crash'
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  stub agent-panel 'exit 0'; stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "reaped a session live on the server its item names"
  assert_not_called 'start'

  # The same name live on lab only is not this session.
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept an item whose session is gone from its server"
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "row still started"
}

@test "reap: a recorded session restore has not reopened yet is not reaped, until restore consumes its record (ar-2140)" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_REAP_CONFIRM=0   # the second witness has its own test
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  started_item other lab:game-agent-2 run
  # A hub item records no tmux session, only the Claude that works it.
  started_item hub-work '' run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-hub/' "$AGENT_QUEUE_DIR"/running/*-hub-work.md
  mkdir -p "$FLEET_DISPATCH_DIR/panes"
  jq -n '{server: "lab", instance: "1 1", panes: [{session: "game-agent-1", window: "w", cwd: "/x", claude: "conv-1"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  jq -n '{server: "hub", instance: "2 2", panes: [{session: "dotfiles", window: "h", cwd: "/x", claude: "conv-hub"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  # A record that will not read holds every session of its server.
  started_item odd default:game-agent-5 run
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  echo '{"server": "default", "pan' > "$FLEET_DISPATCH_DIR/panes/default.lost.json"
  # A miss from before the death is no witness once the record holds the item.
  mkdir -p "$FLEET_DISPATCH_DIR/reap-miss" && date +%s > "$FLEET_DISPATCH_DIR/reap-miss/hub-work"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"someone-else\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap; run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "reaped a session its lost record still owes a reopen"
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "un-started the row of a session owed a reopen"
  [ -n "$(qitem running hub-work)" ] || fail "reaped a hub conversation its lost record still owes a reopen"
  [ ! -e "$FLEET_DISPATCH_DIR/reap-miss/hub-work" ] || fail "kept a miss mark while the record held the item"
  [ -n "$(qitem running odd)" ] || fail "an unreadable lost record let reap settle its server's session"
  # Negative control: a session no record holds is gone as before.
  [ -z "$(qitem running other)" ] || fail "kept a gone session no lost record holds"

  # Restore consumed the records: a session still missing now is gone.
  mv "$FLEET_DISPATCH_DIR/panes/lab.lost.json" "$FLEET_DISPATCH_DIR/panes/lab.restored.json"
  mv "$FLEET_DISPATCH_DIR/panes/hub.lost.json" "$FLEET_DISPATCH_DIR/panes/hub.restored.json"
  run cmd_reap; run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept a gone session after restore finished"
  [ -z "$(qitem running hub-work)" ] || fail "kept a gone hub conversation after restore finished"
}

@test "tier3 gate: a cleanup row ranks first and promotes high, a feat or a deps bump merges behind the same gate, an L row is left to route" {
  pr_lane_ready
  row agent-runtime agent 'drop the dead timer' '- [ ] chore(timer): drop the dead timer #tier/3 #low'
  row agent-runtime agent 'prune the hooks' '- [ ] refactor(hooks): prune the dead hooks #tier/3'
  row agent-runtime agent 'add a panel' '- [ ] feat(panel): add a timer panel #tier/3'
  # A chore that bumps a dependency is shared infrastructure (DISPATCH_CLEANUP_NOT), not cleanup.
  row agent-runtime agent 'bump jq' '- [ ] chore(deps): bump jq to 1.8 #tier/3'
  pr_lane_verdict 'drop the dead timer' timer; pr_lane_verdict 'prune the hooks' hooks false L; pr_lane_verdict 'add a panel' panel; pr_lane_verdict 'bump jq' jq

  fill --dry-run --json
  # Cleanup ranks first (its #low lifted to high); every S or M tier-3 row is the one gate's.
  assert_equal "$(jq -r 'select(.state == "ready" and .worker == "tier3") | .key' <<<"$output" | paste -sd, -)" 'drop the dead timer,bump jq,add a panel'
  fill
  assert_success
  f=$(agent-queue list --json --state queued,held | jq -r 'select(.title | test("drop the dead timer")) | .slug')
  [ -n "$f" ] || fail "the cleanup row was not queued"
  run agent-queue show "$f" --json
  assert_equal "$(jq -r '"\(.tags) | \(.priority) | \(.hold // "")"' <<<"$output")" 'cleanup tier3 | high | '
  run item_brief "$output"
  refute_output --partial -- '--pr-only'
  assert_output --partial 'agent-land refuses a tier-3 PR without that line'
  assert_output --partial 'Merge with agent-land'
  # The L row the judge skipped is neither started nor queued by fill: route gives it a shaping item (route_rows).
  [ "$(state_of 'prune the hooks')" = '- [ ]' ] || fail "an L cleanup row was started"
  assert_equal "$(pr_lane_keys)" 'add a panel,bump jq'
  g=$(agent-queue list --json --state queued,held | jq -r 'select(.title | test("add a timer panel")) | .slug')
  run item_brief "$(agent-queue show "$g" --json)"
  refute_output --partial -- '--pr-only'
  assert_output --partial 'agent-land refuses a tier-3 PR without that line'
}

@test "tier3 gate: a tier-3 cleanup pick ranks as a day pick does, and a focus project adds nothing" {
  pr_lane_ready
  focus_on agent-runtime
  row agent-runtime agent 'drop the dead timer' '- [ ] chore(timer): drop the dead timer #tier/3'
  pr_lane_verdict 'drop the dead timer' timer
  run t3_taken
  assert_success
  assert_equal "$(jq -r .why <<<"$output")" 'cleanup, tier3, #normal, alpha'
}

@test "reap closes a queue item whose session ended: ok with a PR, failed without; a closed one is left alone" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug a "do a"
  agent-queue add --project game --slug b "do b"
  agent-queue add --project game --slug c "do c"
  stub wt 'echo "game-$WT_N"'
  for s in a b c; do WT_N=$s start_session --item "$s" >/dev/null; done
  agent-queue set a pr=12 merged=0123abcd
  agent-queue move c done --status ok
  printf 'game-c\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item b'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-a.md)" status)" ok
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-b.md)" status)" failed
}

# The exit that held about 20 of razer's 36 dotfiles trees (ar-9532): a run's session died mid-work, reap
# settled its item and left the tree. Reap archives it once the item is out of running.
@test "reap archives a gone run's tree once its item leaves running, and keeps the note settle wrote" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-1
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" != archive ] || echo "archived $2 to /x/archive/$2@T.bundle"'
  run cmd_reap
  assert_success
  [ -z "$(qitem running fix-crash)" ] || fail "the gone session's item stayed running"
  grep -qxF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log" || fail "reap did not archive the gone run's tree"
  f=$(find "$AGENT_QUEUE_DIR" -name "*-fix-crash.md" -print -quit)
  [[ "$(qfield "$f" note)" == *"$REAP_DIED_NOTE"* && "$(qfield "$f" note)" != *archived* ]] ||
    fail "the archive rewrote the note settle wrote: $(qfield "$f" note)"
  grep -qF "reaped game-agent-1: queue item fix-crash's tree archived to /x/archive/game-agent-1@T.bundle; wt revive puts it back" "$FLEET_DISPATCH_JOURNAL" ||
    fail "the journal does not name the bundle"
}

# A review item's PR head is pushed and its lander works in gh pr checkout, so its gone run's tree goes too:
# review items held 13 of hp-victus's 66 dotfiles trees with no session (2026-12-15). Reap settles a review
# item every pass, so the archive is tried once a session, not an ssh and a fetch each pass.
@test "reap archives a review item's gone tree once, leaves a slot another item holds, and logs a refused archive" {
  pr_item OPEN
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  # A try that never reached wt (ssh down: 255) is tried again next pass; one wt answered is not.
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; exit 255'
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "the open PR did not park the item in review"
  grep -qxF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log" || fail "reap did not archive the review item's gone tree"
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" != archive ] || echo "archived $2 to /x/archive/$2@T.bundle"'
  run cmd_reap
  assert_success
  run grep -cxF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "the item left review"
  run grep -cxF 'wt archive game-agent-1' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  # A tree wt keeps (landed, occupied) stays, with wt's reason in the journal.
  started_item other lab:game-agent-2
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "wt: game-agent-2 is landed; nothing to archive" >&2; exit 1'
  run cmd_reap
  assert_success
  grep -qxF 'wt archive game-agent-2' "$NOTES_FIXTURE/calls.log" || fail "reap did not try the second tree"
  grep -qF "reaped game-agent-2: queue item other's tree not archived (wt archive rc 1): wt: game-agent-2 is landed; nothing to archive" "$FLEET_DISPATCH_JOURNAL" ||
    fail "the journal does not give wt's reason"
  # A recycled slot: game-agent-3 is live with a later item's Claude, so the earlier item's run is gone but the tree is the later one's.
  started_item early lab:game-agent-3
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-old/' "$AGENT_QUEUE_DIR"/running/*-early.md
  started_item later lab:game-agent-3
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-new/' "$AGENT_QUEUE_DIR"/running/*-later.md
  printf 'game-agent-3\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-3:1\",\"status\":\"busy\",\"session_id\":\"conv-new\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0
  run cmd_reap; run cmd_reap
  assert_success
  [ -z "$(qitem running early)" ] || fail "the earlier item's gone Claude was not reaped"
  [ -n "$(qitem running later)" ] || fail "reaped the item whose Claude is live"
  if grep -qxF 'wt archive game-agent-3' "$NOTES_FIXTURE/calls.log"; then fail "reap archived a slot a running item holds"; fi
  grep -qF "reaped game-agent-3: queue item early's tree not archived: queue item later holds that slot now" "$FLEET_DISPATCH_JOURNAL" ||
    fail "the journal does not say which item holds the slot"
}

# ar-10197: on 2026-12-17, 20 queued items were held on an at: days out.
# An item with its own PR returns too: the PR stays on its returned item (ar-11992).
# An at: hours away returns as well (hc-2407, ar-12064). NEGATIVE CONTROLS: an item with no row a machine filer
# files again when due (a hand add with none gets one filed, ar-12084), a red item, and one whose row another live
# item shares stay queued.
@test "reap: a queued item held on an at: goes back to its board row, however near; an item with a PR, one another item filed or a red returns too; no row or a validate keeps it (ar-10197, ar-12145, ar-12801)" {
  project game beta "$SANDBOX/repos/game"
  # q <slug> <row id or -> [tags]
  q() {
    agent-queue add --project game --slug "$1" "work $1" >/dev/null
    [ "$2" = - ] || agent-queue set "$1" "row=game:$2" >/dev/null
    [ -z "${3:-}" ] || agent-queue set "$1" "tags=$3" >/dev/null
  }
  far=$(date -d '+3 days' +%Y-%m-%dT%H:00) near=$(date -d '+2 hours' +%Y-%m-%d/%H00)
  fat=at/$(date -d '+3 days' +%Y-%m-%d/%H00)
  q later gm-2 "$fat"
  q soon gm-3 "at/$near"
  q norow - "$fat"
  agent-queue set norow from=auto:plans >/dev/null
  q owned gm-4 "$fat"
  agent-queue set owned open_pr=o/game#4 >/dev/null
  q redi gm-5 "red $fat"
  q vali gm-8 "validate $fat"
  q step gm-6 "$fat"
  agent-queue set step from=item:later >/dev/null
  # return un-starts the row with no owner check, so a row another live item works stays (an ask-resume item on its asker's row).
  q shared gm-7 "$fat"
  q sharer -
  agent-queue set sharer row=game:gm-7 >/dev/null || fail "the second item did not take the shared row"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  grep -q "reap: held item later returned to its board row (held until $far)" "$FLEET_DISPATCH_JOURNAL" || fail "no journal line for the at: return"
  grep -q "tag --add at/.* gm-2" "$NOTES_FIXTURE/calls.log" || fail "the at: row was not gated #at/"
  # by their absence first: the fail-before check reads a missing done file as a missing piece
  for s in later soon owned step redi; do [ -z "$(qitem queued "$s")" ] || fail "$s stayed in the queue"; done
  for s in later soon owned step redi; do assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-"$s".md)" end_reason)" returned; done
  for s in norow vali shared; do [ -n "$(qitem queued "$s")" ] || fail "$s left the queue"; done
}

# ar-12084: db-1034 sat queued after ar-12305, a board row no item had: the return carries that as the row's own
# #after/ gate (writers.rs after_gates), but the reap only knew live items with a row. NEGATIVE CONTROL: after an
# id no board row has stays queued.
@test "reap: a queued item held after an open board row no item has goes back to its row gated #after/ on it (ar-12084)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-9 '- [ ] the ninth part <!-- id:gm-9 -->'
  row game agent gm-3 '- [/] the third part <!-- id:gm-3 -->'
  agent-queue add --project game --slug onrow "work onrow" >/dev/null
  agent-queue set onrow row=game:gm-3 after=gm-9 >/dev/null
  agent-queue add --project game --slug lone "work lone" >/dev/null
  agent-queue add --project game --slug onlone "work onlone" >/dev/null
  agent-queue set onlone after=lone >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_called 'tag --add after/gm-9 gm-3'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-onrow.md)" end_reason)" returned
  [ -n "$(qitem queued onlone)" ] || fail "onlone left the queue"
}

# ar-10197: the queue holds only work that can start now, so starved trips on a held item a row could carry.
@test "starved: a queued item with a row held over the window trips the held branch, and so does one with no row, since no step moves it (ar-10197, ar-12146)" {
  project game beta "$SANDBOX/repos/game"
  q() {
    agent-queue add --project game --slug "$1" "work $1" >/dev/null
    [ "$2" = - ] || agent-queue set "$1" "row=game:$2" >/dev/null
    [ -z "${3:-}" ] || agent-queue set "$1" "tags=$3" >/dev/null
    sed -i 's/^queued: .*/queued: 2026-11-01T10:00:00Z/' "$(qitem queued "$1")"
  }
  q norow - "at/2099-01-01/0900"
  q base gm-4
  agent-queue set base open_pr=o/game#4 >/dev/null
  q stacked gm-5
  agent-queue set stacked after=base >/dev/null
  cut=$(date +%s)
  # One stacked after an item with an open PR is held like any other: its row's #after/ gate waits on that row (ar-12145).
  run dispatch_store held-queued --cut "$cut"
  assert_success
  assert_line 'stacked (after base, queued 2026-11-01T10:00:00Z)'
  assert_line 'norow (at/2099-01-01/0900, queued 2026-11-01T10:00:00Z)'
  q later gm-2 "at/2099-01-01/0900"
  run dispatch_store held-queued --cut "$cut"
  assert_line 'later (at/2099-01-01/0900, queued 2026-11-01T10:00:00Z)'
  # An item with a PR whose row can carry its ask is what the reap-ask-held store op returns (ar-11992), so it trips once over the window.
  ask=$(agent-ask post --project game --task asked --options 'a=go|b=stop' "which way for asked?")
  q asked gm-6 "ask/$ask/a/b"
  agent-queue set asked open_pr=o/game#6 >/dev/null
  run dispatch_store held-queued --cut "$cut"
  assert_output --partial "asked (ask/$ask/a/b (pending)"
  run starved_run
  assert_failure
  assert_line --index 0 --partial 'queue items held over'
  assert_output --partial '  later (at/2099-01-01/0900'
  assert_equal "$(jq .starve_held "$STARVED_REC")" 1
  assert_output --partial '  norow (at/2099-01-01/0900'
}

# ar-11157: validate-ar-9908-b1ba450f, stacked on Kblack0610/freelance#1, sat 139 passes over 4 days on the `checkout` gate on
# razer-laptop with no page, as any run start inside the window read healthy. NEGATIVE CONTROL: a stamp 59 minutes old does not trip.
@test "starved: an item held on checkout over the window trips with its repo named, even while other items start (ar-11157)" {
  project game beta "$SANDBOX/repos/nogame"
  rm -rf "$SANDBOX/repos/nogame"
  agent-queue add --project game --slug held1 --priority low "work held1" >/dev/null
  dispatch_event started game "other work" --item other --why "origin=run"
  mkdir -p "${ITEM_SKIPS%/*}"
  printf 'held1\tcheckout\t%s\n' "$(( $(date +%s) - 61 * 60 ))" > "$ITEM_SKIPS"
  run starved_run
  assert_failure
  assert_line --index 0 --partial 'queue items held over 60 min for a missing checkout'
  assert_output --partial "  held1 (held since "
  assert_output --partial "this machine has no checkout of $SANDBOX/repos/nogame)"
  assert_equal "$(jq .starve_checkout "$STARVED_REC")" 1
  printf 'held1\tcheckout\t%s\n' "$(( $(date +%s) - 59 * 60 ))" > "$ITEM_SKIPS"
  run starved_run
  assert_success
  assert_equal "$(jq .starve_checkout "$STARVED_REC")" 0
}

# ucp-4534: requeued to land unity-core-playground#3821 (open_pr: and pr:), then held queued by a start gate, it sat 6 days
# after the PR merged, since the reap read the PR of no queued item (ar-10522). NEGATIVE CONTROLS: an open PR, a split
# whose second PR is still open, a partial item and a job stay queued with no merged: recorded.
@test "reap: a queued item held by a start gate whose PR merged goes to one headless agent-land, which records the merge; an open PR, a split, a partial or a job waits (ucp-4534, ar-10522, ar-12298)" {
  pr_item MERGED
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"; false'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  q="$AGENT_QUEUE_DIR/queued"; mkdir -p "$q"
  mv "$AGENT_QUEUE_DIR"/running/*-fix-crash.md "$q/"
  sed -i '/^session: /d; /^started: /d; /^queued: /a open_pr: o/game#12\npr_owner: land\noutside_hold: cluster fleet-shepherd infra' "$q"/*-fix-crash.md
  # w <slug> <header line>... -- a queued item with those header lines.
  w() { local s=$1; shift; queued_item "$s" high 2026-12-11T14:59:05Z; for h in "$@"; do sed -i "/^queued: /a $h" "$q"/*-"$s".md; done; }
  w opn 'open_pr: o/game#7'
  w split 'pr: o/game#12' 'open_pr: o/game#7'
  w part 'pr: o/game#12' 'partial: yes'
  w job 'pr: o/game#12'
  sed -i 's/^mode: oneshot$/mode: job/' "$q"/*-job.md
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.12"; printf 'OPEN -\n' > "$NOTES_FIXTURE/pr.7"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/pr.$3"'
  run cmd_reap
  assert_success
  # agent-land's finish records the merge, files its After deploy: steps and closes the item; a bare close here skipped them.
  grep -q '^systemd-run --user --unit fleet-land-fix-crash .*agent-land 12 --repo o/game --item fix-crash$' "$NOTES_FIXTURE/calls.log" || fail "no headless agent-land for fix-crash"
  f=$(qitem queued fix-crash) && [ -n "$f" ] || fail "fix-crash left the queue before agent-land recorded it"
  assert_equal "$(qfield "$f" headless_land | cut -d' ' -f1)|$(qfield "$f" merged)" "$OID|"
  for s in opn split part job; do
    [ -n "$(qitem queued "$s")" ] || fail "$s left the queue"
    [ -z "$(qfield "$(qitem queued "$s")" merged)" ] || fail "$s recorded merged:"
  done
  # A second pass starts no second agent-land on the same merge.
  run cmd_reap
  assert_success
  assert_equal "$(grep -c '^systemd-run --user --unit fleet-land-' "$NOTES_FIXTURE/calls.log")" 1
}

# #6372 and #6632 left main's merge queue after their lander sessions ended, dispatch closed both items itself, and
# both plan boxes stayed open (ar-10505). Both of its closes tick: a gone session's (settle_item), and a queued item's
# (store start-merged), whose plan its task brief alone names, so that plan's rows: close must find it too. A queued
# item's close is now its headless agent-land's (ar-12298), whose finish closes it with the same move.
@test "reap: an item dispatch closes on its merged PR ticks its plan's phase box and closes a finished plan's row (ar-10505)" {
  pr_item MERGED
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"; false'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  q="$AGENT_QUEUE_DIR/queued"; mkdir -p "$q"
  plan="$SANDBOX/tick-plan.md" brief="$SANDBOX/brief-plan.md"
  printf '# p\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two\n' > "$plan"
  printf '# b\n\nrows: gm-9\n\n## Phases\n\n- [x] P1 one\n- [ ] P2 two\n' > "$brief"
  printf 'gm-9\t- [ ] chore(x): the plan row <!-- id:gm-9 -->\n' >> "$NOTES_FIXTURE/rows.game.agent"
  agent-queue set fix-crash plan="$plan" phases=1 >/dev/null
  queued_item held high 2026-12-11T14:59:05Z
  sed -i "/^queued: /a pr: o/game#12" "$q"/*-held.md
  sed -i "\$a Phase 2 of the plan $brief: two." "$q"/*-held.md
  run cmd_reap
  assert_success
  run cat "$plan"
  assert_line '- [x] P1 one (o/game#12)'
  assert_line '- [ ] P2 two'
  grep -q '^systemd-run --user --unit fleet-land-held .*agent-land 12 --repo o/game --item held$' "$NOTES_FIXTURE/calls.log" || fail "no headless agent-land for the queued item"
  # agent-land's finish: the merge recorded on the item, then its move to done.
  agent-queue set held pr=o/game#12 "merged=$OID" >/dev/null
  agent-queue move held done --status ok >/dev/null
  run cat "$brief"
  assert_line '- [x] P2 two (o/game#12)'
  grep -qF 'done gm-9 --proof pr:o/game#12' "$NOTES_FIXTURE/calls.log" || fail "the finished plan's row did not close"
}

@test "reap: a PR GitHub merged with no session ticks the plan its item never named, the one kept under the item's name (ar-11443)" {
  local plan="$HOME/.agent/plans/_live/fix-crash.md"
  pr_item MERGED
  mkdir -p "${plan%/*}"
  printf '# p\n\n## Phases\n\n- [ ] the crash is fixed\n' > "$plan"
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
  run cat "$plan"
  assert_line '- [x] the crash is fixed (o/game#12)'
}
