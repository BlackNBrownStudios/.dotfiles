#!/usr/bin/env bats
# A part of fleet_dispatch_reap.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 75 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'common'
load 'fleet_dispatch_reap'


@test "a loose-row failure leaves a plan with an open phase filed as before; its filing is not held by it (P3)" {
  plan_reconcile_fixture
  touch "$NOTES_FIXTURE/log.fail"
  run reconcile_plans
  assert_success
  assert_equal "$(adds)" 1
}

@test "reap files a plan again only when a phase it did not file is open; an old bare record holds it (ar-4900)" {
  plan_reconcile_fixture
  run reconcile_plans
  run reconcile_plans
  # its rows went (done or dropped) with the same phases open: not filed again
  assert_equal "$(adds)" 1
  # phase 2 landed and the human dropped phase 3's row: 3 was filed once, so it stays dropped
  sed -i 's/^- \[ \] two/- [x] two/' "$SANDBOX/orphan.md"
  run reconcile_plans
  assert_equal "$(adds)" 1
  # a phase added since the filing is open and carried by nothing: filed again, once
  printf -- '- [ ] four\n' >> "$SANDBOX/orphan.md"
  run reconcile_plans
  run reconcile_plans
  assert_equal "$(adds)" 2
  grep -qxF "$SANDBOX/orphan.md"$'\t'"3,4" "$FLEET_DISPATCH_DIR/plans-filed"
  # a record written before ar-4900 names the plan alone: it covers whatever is open
  printf '%s\n' "$HOME/.claude-x/plans/orphan.md" > "$FLEET_DISPATCH_DIR/plans-filed"
  printf -- '- [ ] five\n' >> "$SANDBOX/orphan.md"
  run reconcile_plans
  assert_equal "$(adds)" 2
}

@test "reap records a plan whose open phases all landed unticked, so it is not retried each pass (ar-6523)" {
  plan_reconcile_fixture
  stub agent-queue 'case "$1" in add) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "agent-queue: every phase of x.md already landed; tick its boxes (nothing was added)" >&2; exit 4 ;; esac; exit 0'
  run reconcile_plans
  assert_success
  refute_output --partial 'could not file the phases of'
  grep -q 'left orphan.md: its open phases (2,3) already landed on items; tick its boxes' "$FLEET_DISPATCH_JOURNAL"
  grep -qxF "$SANDBOX/orphan.md"$'\t'"2,3" "$FLEET_DISPATCH_DIR/plans-filed"
  run reconcile_plans
  assert_equal "$(adds)" 1
}

# 2026-12-08: the switch and the day cap only rationed old plans; filing at approval leaves none (merry-wondering-gizmo P9).
@test "reconcile_plans files every orphan approved since the cutover in one pass, with no day cap; one approved before it never" {
  plan_reconcile_fixture
  approved_plan big gone-big '- [ ] one\n- [ ] two\n- [ ] three\n- [ ] four\n- [ ] five\n- [ ] six\n- [ ] seven'
  approved_plan old gone-old '- [x] one\n- [ ] two'
  PLAN_CUTOVER_EPOCH=$(( $(date +%s) - 3600 ))
  jq -c --argjson t "$PLAN_CUTOVER_EPOCH" 'if (.plan | endswith("/old.md")) then .epoch = $t - 60 else . end' \
    "$PLAN_LEDGER" > "$PLAN_LEDGER.new" && mv "$PLAN_LEDGER.new" "$PLAN_LEDGER"
  run reconcile_plans
  assert_success
  # big's 7 phases and orphan's 2 go in the same pass: no day budget holds either
  assert_equal "$(adds)" 2
  grep -q -- "--plan $SANDBOX/big.md " "$NOTES_FIXTURE/aq-adds"
  grep -q -- "--plan $SANDBOX/orphan.md " "$NOTES_FIXTURE/aq-adds"
  run grep -c -- "--plan $SANDBOX/old.md " "$NOTES_FIXTURE/aq-adds"
  assert_output 0
  [ ! -e "$FLEET_DISPATCH_DIR/plans-held" ] || fail "a pass wrote the retired plans-held record"
  # the next pass: both carried by their filing records, old still never filed
  run reconcile_plans
  assert_equal "$(adds)" 2
  # NEGATIVE CONTROL: the same plan approved at the cutover is filed
  PLAN_CUTOVER_EPOCH=$(( PLAN_CUTOVER_EPOCH - 60 ))
  run reconcile_plans
  assert_equal "$(adds)" 3
  grep -q -- "--plan $SANDBOX/old.md " "$NOTES_FIXTURE/aq-adds"
}

@test "plans_orphaned keys a plan by its file name: one approved from two account dirs is one line (ar-6523)" {
  stub agent-ask 'echo other-session'
  stub agent-queue 'true'
  approved_plan orphan gone-session
  jq -nc --arg p "$HOME/.claude-x/plans/orphan.md" --argjson e "$(( $(date +%s) + 1 ))" \
    '{epoch: $e, plan: $p, project: "game", session: "new-session", cwd: "/x"}' >> "$PLAN_LEDGER"
  mkdir -p "$HOME/.claude-x/plans"; ln -s "$SANDBOX/orphan.md" "$HOME/.claude-x/plans/orphan.md"
  run plans_orphaned
  assert_success
  assert_equal "$(grep -c . <<<"$output")" 1
  assert_equal "$(jq -r .plan <<<"$output")" "$HOME/.claude-x/plans/orphan.md"
  # the older approval's session still runs: it holds the plan, whichever approval is newer
  stub agent-ask 'echo gone-session'
  run plans_orphaned
  assert_success
  assert_equal "$output" ''
}

# 2026-11-29: one find a reap reads every transcript written inside PLAN_QUIET_MIN, where one a plan ran 106 times (ar-6530).
@test "plans_orphaned skips a plan whose session wrote its transcript inside PLAN_QUIET_MIN, and reports it once the transcript is older" {
  stub agent-ask 'echo other-session'
  stub agent-queue 'true'
  approved_plan orphan quiet-session
  mkdir -p "$HOME/.claude-x/projects/p"
  touch "$HOME/.claude-x/projects/p/quiet-session.jsonl"
  PLAN_QUIET_MIN=30 run plans_orphaned
  assert_success; assert_output ''
  touch -d '-2 hours' "$HOME/.claude-x/projects/p/quiet-session.jsonl"
  PLAN_QUIET_MIN=30 run plans_orphaned
  assert_success
  assert_equal "$(jq -r .session <<<"$output")" quiet-session
}

@test "reap files nothing when the board cannot be read (ar-4900)" {
  plan_reconcile_fixture
  stub notes 'exit 1'
  run reconcile_plans
  assert_success
  stub notes 'exit 0'
  run reconcile_plans
  stub notes 'echo "{\"today\": \"\"}"'
  run reconcile_plans
  assert_equal "$(adds)" 0
  # NEGATIVE CONTROL: an empty board that reads carries nothing, so the plan is filed
  stub notes 'echo "{\"rows\": []}"'
  run reconcile_plans
  assert_equal "$(adds)" 1
}

@test "reap queues nothing for a live session, a recent transcript, a finished plan or a plan an item names" {
  stub agent-ask 'echo live-session'
  approved_plan live live-session
  approved_plan fresh fresh-session
  mkdir -p "$HOME/.claude-x/projects/p"; : > "$HOME/.claude-x/projects/p/fresh-session.jsonl"
  approved_plan finished gone-session '- [x] one\n- [-] two'
  approved_plan none gone-session 'no checklist here'
  approved_plan named gone-session
  agent-queue add --project game --from shepherd --slug peer "carry on with $SANDBOX/named.md" >/dev/null
  run reconcile_plans
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" peer
}

@test "reap reads a queue too big for one argument: plans_orphaned finds the orphan and honours an item that names a plan" {
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session
  approved_plan named gone-session
  # 600 items of about 1 KB each: past MAX_ARG_STRLEN (128 KB), so --argjson would fail with E2BIG
  stub agent-queue 'pad=$(head -c 1000 /dev/zero | tr "\0" x)
for i in $(seq 600); do printf "{\"slug\":\"i%s\",\"task\":\"%s\"}\n" "$i" "$pad"; done
printf "{\"slug\":\"last\",\"task\":\"carry on with %s/named.md\"}\n" "'"$SANDBOX"'"'
  run plans_orphaned
  assert_success
  assert_equal "$(jq -r .plan <<<"$output")" "$SANDBOX/orphan.md"
}

@test "plans_orphaned skips a superseded plan: its open phases are another plan's now" {
  stub agent-ask 'echo other-session'
  stub agent-queue 'true'
  approved_plan orphan gone-session
  approved_plan gone gone-session
  sed -i '1a\\nSuperseded by #42' "$SANDBOX/gone.md"
  run plans_orphaned
  assert_success
  assert_equal "$(jq -r .plan <<<"$output")" "$SANDBOX/orphan.md"
}

@test "reap acts on nothing when it cannot read the sessions" {
  approved_plan orphan gone-session
  stub agent-ask 'exit 1'
  run reconcile_plans
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  # NEGATIVE CONTROL: the sessions read, so the orphan is filed
  stub agent-ask 'echo other-session'
  run reconcile_plans
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug | sort | paste -sd,)" 'orphan-p2,orphan-p3'
}

@test "reap queues a plan once: a phase that failed or was cancelled does not come back" {
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session '- [x] one\n- [ ] two (independent)\n- [ ] three (independent)'
  reconcile_plans
  agent-queue cancel orphan-p3 >/dev/null
  agent-queue cancel orphan-p2 >/dev/null
  run reconcile_plans
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
}

@test "reap queues one verify item per epic whose leaves have all landed, once per landing round" {
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "bnb"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [
      {"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3},
      {"id": "gm-6", "title": "still building", "system": "ui", "open": 1, "done": 2},
      {"id": "gm-7", "title": "childless", "system": "", "open": 0, "done": 0},
      {"id": "gm-4", "title": "ui to standard", "system": "ui", "open": 0, "done": 5, "standing": true},
      {"id": "gm-9", "title": "shared login", "system": "ui", "open": 0, "done": 2}]},
    {"name": "game", "profile": "work", "automation": false, "epics": [{"id": "gm-8", "title": "off", "open": 0, "done": 1}]}]'
  # gm-9's last open leaf sits on another project's board, where its own rollup cannot see it
  printf 'k\t%s\n' '- [ ] fix(auth): token refresh #of/gm-9 <!-- id:hc-1 -->' > "$NOTES_FIXTURE/rows.home.agent"
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-3'
  # its story row is filed under the epic it checks (the real notes: "end to end: the verify row ...")
  # the brief is several lines, so the add is matched across them
  tr '\n' ' ' <"$NOTES_FIXTURE/calls.log" | grep -q -- '--agent add --detail=Verify epic gm-5 .* -- .*#of/gm-5 ' || fail "the verify row names no epic: $(cat "$NOTES_FIXTURE/calls.log")"
  it=$(agent-queue show verify-gm-5-3 --json)
  assert_equal "$(jq -r '[.title, .tags, .from, .priority, .project] | join("|")' <<<"$it")" 'check(epics): verify gm-5 ranked matches|verify|auto:epics|high|game'
  run jq -r .task <<<"$it"
  assert_output --partial 'Verify epic gm-5 on game: "ranked matches".'
  # a count of started or unowned rows is row-state's, not a hand match of item: slugs (ar-8725)
  assert_output --partial 'fleet-dispatch row-state --dry-run --json'
  assert_output --partial 'notes --profile bnb ptask game done gm-5 --proof "<evidence>"'
  assert_output --partial 'post one agent-ask'
  # each gap row the verify files carries both brief lines, or the board's ready check keeps it in the Inbox (ar-8313)
  assert_output --partial 'ptask game --agent add --detail "goal: <the outcome that gap must reach>" --detail "check: <a command or observable state that proves it>" -- "fix(<area>): <gap>'
  assert_output --partial 'Every gap row carries both the goal: and the check: line'
  # once: the next pass, and one after the item was cancelled, add nothing
  reconcile_epics
  agent-queue cancel verify-gm-5-3 >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  # a gap row landing raises the done count: the next round gets its own check
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 4}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-4'
  # a returned item keeps the slug spent
  agent-queue return verify-gm-5-4 --why 'not now' >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
}

@test "reap queues one verify for an epic two rollups list, on its home project, however many passes run (ar-8037)" {
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "bnb"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
  # the playground's rollup lists the game epic it holds leaves of, with its own count, and comes first
  # (bar-93 on 2026-12-06: shape-city done 4, unity-core-playground done 1, queued as verify-bar-93-4 and -1)
  epics_fixture '[{"name": "playground", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 1}]},
    {"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3}]}]'
  run reconcile_epics
  assert_success
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-4'
  it=$(agent-queue show verify-gm-5-4 --json)
  assert_equal "$(jq -r .project <<<"$it")" game
  run jq -r .task <<<"$it"
  assert_output --partial 'notes --profile bnb ptask game done gm-5 --proof "<evidence>"'
  # a leaf landing in either rollup raises the summed count: the next round gets its one check
  epics_fixture '[{"name": "playground", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 2}]},
    {"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3}]}]'
  agent-queue cancel verify-gm-5-4 >/dev/null
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-5'
  # the home rollup still holding a leaf open holds it, however landed the playground's reads; a childless
  # home listing (no leaves of its own there) does not, and the verify is still the home's: its epic row is there
  agent-queue cancel verify-gm-5-5 >/dev/null
  epics_fixture '[{"name": "playground", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 4}]},
    {"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 2, "done": 3}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  epics_fixture '[{"name": "playground", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 6}]},
    {"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 1, "done": 0, "childless": true}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-6'
  assert_equal "$(agent-queue show verify-gm-5-6 --json | jq -r .project)" game
  # an automation-off home is the epic's home still: the playground's rollup never takes its verify
  agent-queue cancel verify-gm-5-6 >/dev/null
  epics_fixture '[{"name": "playground", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 1}]},
    {"name": "game", "profile": "bnb", "automation": false, "epics": [{"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
}

@test "reap queues an epic's verify again when its session died, DISPATCH_FIX_TRIES runs in all (ar-7592)" {
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "bnb"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [
      {"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3},
      {"id": "gm-6", "title": "lobby", "system": "ui", "open": 0, "done": 2}]}]'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug | sort | paste -sd,)" 'verify-gm-5-3,verify-gm-6-2'
  # gm-5's session died: its next try has its own slug; gm-6 failed for another reason and stays spent
  # (negative control), as does a died note that is only an older run's (`was:`)
  died verify-gm-5-3 'session game-agent-3 ended before it closed the item (end_reason: stopped)'
  died verify-gm-6-2 'PR o/r#1 closed unmerged; session game-agent-4 ended; was: session game-agent-4 ended before it closed the item'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-3-t2'
  run agent-queue show verify-gm-6-2-t2 --json
  assert_failure
  assert_equal "$(jq -r '[.title, .from] | join("|")' <<<"$(agent-queue show verify-gm-5-3-t2 --json)")" 'check(epics): verify gm-5 ranked matches|auto:epics'
  # the same pass again adds nothing: the try is queued
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-3-t2'
  # DISPATCH_FIX_TRIES (2) runs died: the slug is spent until the done count moves
  died verify-gm-5-3-t2
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  DISPATCH_FIX_TRIES=3 reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-3-t3'
}

@test "reap checks an epic again when its verify closed ok and no gap it filed is live, DISPATCH_FIX_TRIES runs in all (ar-6520)" {
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "bnb"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [
      {"id": "gm-5", "title": "ranked matches", "system": "ui", "open": 0, "done": 3},
      {"id": "gm-6", "title": "lobby", "system": "ui", "open": 0, "done": 2},
      {"id": "gm-7", "title": "rank cards", "system": "ui", "open": 0, "done": 4},
      {"id": "gm-8", "title": "replays", "system": "ui", "open": 0, "done": 1},
      {"id": "gm-9", "title": "shared login", "system": "ui", "open": 0, "done": 2}]}]'
  stub agent-ask 'cat "$NOTES_FIXTURE/asks" 2>/dev/null'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug | sort | paste -sd,)" 'verify-gm-5-3,verify-gm-6-2,verify-gm-7-4,verify-gm-8-1,verify-gm-9-2'
  # each check closed ok and left its epic open; gm-5's gaps all closed unlanded, while gm-6's waits in the
  # outbox, gm-7's in another project's Inbox (routed by its #p:) and gm-8 on an open ask; gm-9's was
  # cancelled by hand. An ask naming verify-gm-5-3 does not name gm-5.
  for s in verify-gm-5-3 verify-gm-6-2 verify-gm-7-4 verify-gm-8-1; do agent-queue move "$s" done --status ok >/dev/null; done
  agent-queue cancel verify-gm-9-2 >/dev/null
  printf '7\tfix(ui): lobby join button #p:game #of/gm-6\n' > "$NOTES_FIXTURE/outbox"
  echo '- fix(ui): rank card missing #p:home #of/gm-7' > "$NOTES_FIXTURE/inbox.home"
  printf 'Ab12Cd\tgame\tbnb\tpending\tquestion\tClose epic gm-8 as it is?\nEf34Gh\tgame\tbnb\tpending\tquestion\tWhy did verify-gm-5-3 end?\n' > "$NOTES_FIXTURE/asks"
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-3-t2'
  run jq -r .task <<<"$(agent-queue show verify-gm-5-3-t2 --json)"
  assert_output --partial 'Verify epic gm-5 on game'
  assert_output --partial 'The last one (verify-gm-5-3) closed with the epic open'
  assert_output --partial 'Do not file a closed gap again'
  # a first check's brief carries no such line (NEGATIVE CONTROL for the line above)
  run jq -r .task <<<"$(agent-queue show verify-gm-5-3 --json)"
  refute_output --partial 'second check'
  # DISPATCH_FIX_TRIES (2) runs closed ok: gm-5 is spent until its done count moves; a failed read of the asks
  # holds the others, as a live gap would
  agent-queue move verify-gm-5-3-t2 done --status ok >/dev/null
  rm "$NOTES_FIXTURE/outbox" "$NOTES_FIXTURE/inbox.home" "$NOTES_FIXTURE/asks"
  stub agent-ask 'exit 1'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  # their gaps gone too, each gets its second check; the cancelled gm-9 stays spent
  stub agent-ask 'true'
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug | sort | paste -sd,)" 'verify-gm-6-2-t2,verify-gm-7-4-t2,verify-gm-8-1-t2'
}

@test "reap: a game with a playtest.md files no playtest row, the lane is retired (ar-7223)" {
  project game beta "$SANDBOX/repos/game"
  mkdir -p "$SANDBOX/lab/game" && : > "$SANDBOX/lab/game/playtest.md"
  epics_fixture '[{"name": "game", "profile": "bnb", "dir": "'"$SANDBOX/lab/game"'", "epics": [{"id": "gm-5", "title": "hub", "system": "ui", "open": 0, "done": 3}]}]'
  reconcile_epics
  run jq -r .task <<<"$(agent-queue show verify-gm-5-3 --json)"
  assert_success
  # NEGATIVE CONTROL: the verify item was queued, so an empty task cannot pass the refutes
  assert_output --partial 'Verify epic gm-5 on game'
  refute_output --partial 'playtest'
  assert_output --partial 'post one agent-ask'
}

@test "reap names the daily cap's reason once a pass for the verify adds it held, not 'the reason is above' (ar-6520)" {
  project game beta "$SANDBOX/repos/game"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [
      {"id": "gm-5", "title": "ranked matches", "open": 0, "done": 3},
      {"id": "gm-9", "title": "shared login", "open": 0, "done": 2}]}]'
  # agent-queue's story_refused output: the cap's reason, then a last line that only points above
  stub agent-queue '[ "$1" = add ] || exit 1
echo "game has taken its 10 new agent rows for today" >&2
echo "agent-queue: no story row filed on game: game has taken its 10 new agent rows for today" >&2
echo "agent-queue: x is not queued: its board row was refused by the daily cap or the gate (the reason is above)" >&2
exit 6'
  run reconcile_epics
  assert_success
  assert_output --partial 'held the verify of 2 landed epic(s) (gm-5 gm-9): game has taken its 10 new agent rows for today'
  assert_equal "$(grep -c 'held the verify' <<<"$output")" 1
  refute_output --partial 'the reason is above'
  # NEGATIVE CONTROL: any other refusal still names its epic on its own line
  stub agent-queue '[ "$1" = add ] || exit 1
echo "agent-queue: something else broke" >&2; exit 1'
  run reconcile_epics
  assert_output --partial 'could not queue the verify of epic gm-5 on game: agent-queue: something else broke'
  refute_output --partial 'held the verify'
}

@test "reap queues no verify item when it is off or the epics, the board or the queue cannot be read" {
  project game beta "$SANDBOX/repos/game"
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "open": 0, "done": 3}]}]'
  DISPATCH_EPIC_VERIFY=0 run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  epics_fixture 'not json'
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  # an unread board could hide an open leaf in another project
  epics_fixture '[{"name": "game", "profile": "bnb", "epics": [{"id": "gm-5", "title": "ranked matches", "open": 0, "done": 3}]}]'
  echo 'not json' > "$NOTES_FIXTURE/board.rows"
  run reconcile_epics
  assert_success
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" ''
  # negative control: the same fixtures readable queue it
  rm "$NOTES_FIXTURE/board.rows"
  reconcile_epics
  assert_equal "$(agent-queue list --json --state queued | jq -r .slug)" 'verify-gm-5-3'
}

@test "a task that merely names an .md file outside plans/ makes no plan a candidate; a backslash in a title survives; a plan with no Phases section is left alone (P3 review)" {
  loose_plan '- [x] P1 one' ''
  sed -i '/^epic:/d' "$SANDBOX/orphan.md"
  stub agent-queue 'case "$*" in
"list --json --state all") echo "{\"slug\":\"item-a\",\"plan\":\"\",\"row\":\"ar-90\",\"task\":\"update docs/orphan.md\"}" ;;
add*) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "held orphan-p2 -> game:gm-1"; exit 5 ;;
esac; exit 0'
  loose_row ar-92 '' 'fix(x): the item found this'
  printf '%s\n' '{"action":"filed","lane":"agent","id":"ar-92","text":"#agent #from/item-a fix(x): the item found this"}' > "$NOTES_FIXTURE/log.jsonl"
  run plan_open_loose_rows "$SANDBOX/orphan.md"
  assert_success
  assert_output ''
  # the control: the same task naming the plan under plans/ makes it a candidate
  stub agent-queue 'case "$*" in
"list --json --state all") echo "{\"slug\":\"item-a\",\"plan\":\"\",\"row\":\"ar-90\",\"task\":\"Phase 1 of the plan /h/.claude/plans/orphan.md: x\"}" ;;
esac; exit 0'
  run plan_open_loose_rows "$SANDBOX/orphan.md"
  assert_output 'ar-92'
  # a backslash in the text is kept, one line, and the file keeps its blank last line
  printf '# Plan\n\n## Phases\n\n- [x] P1 one\n\n' > "$SANDBOX/bs.md"
  plan_phase_append "$SANDBOX/bs.md" 'P2 close out ar-1: C:\new\temp (takes ar-1)'
  grep -qxF -- '- [ ] P2 close out ar-1: C:\new\temp (takes ar-1)' "$SANDBOX/bs.md"
  assert_equal "$(wc -l < "$SANDBOX/bs.md")" 7
  # no ## Phases section: plans_orphaned does not return the plan for its loose rows
  loose_plan
  sed -i '/^## Phases/,$d;/^epic:/d' "$SANDBOX/orphan.md"
  : > "$NOTES_FIXTURE/board.rows"
  loose_row ar-92 '' 'fix(x): the item found this'
  printf '%s\n' '{"action":"filed","lane":"agent","id":"ar-92","text":"#agent #from/item-a fix(x): the item found this"}' > "$NOTES_FIXTURE/log.jsonl"
  run reconcile_plans
  assert_equal "$(adds)" 0
}

# 2026-12-09: 55 of 80 failed closes with no end_reason were the died close: a session gone with no PR and no
# transcript item_end could read (ar-8380).
@test "reap: a session gone with no PR and no transcript closes its item failed with end_reason stopped (ar-8380)" {
  project game beta "$SANDBOX/repos/game"
  started_item lost-pane lab:game-agent-1
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item lost-pane (game-agent-1 ended without closing it, end_reason stopped)'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-lost-pane.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" end_reason)" 'failed stopped'
  assert_equal "$(qfield "$f" note)" 'session game-agent-1 ended before it closed the item (end_reason: stopped)'
}
