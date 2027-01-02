#!/usr/bin/env bats
# agent-queue add --plan: phases, chains, markers, waiting on each after: and starting each phase.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.

load 'common'

@test "an ok close asks for a pull of the rows gated on its row; a failed close and a rowless item ask for nothing; AGENT_QUEUE_START=0 still asks, for a pull that queues and starts none" {
  story_notes
  "$AQ" add --project level --running --slug ph1 "phase 1" >/dev/null
  run "$AQ" move ph1 done --status ok
  assert_success
  assert_equal "$(asked)" 'pull lv-9'
  served
  # NEGATIVE CONTROL: a failed close pulls nothing. An item with no row pulls the rows gated on its slug (ar-12084).
  "$AQ" add --project level --running --slug f1 "fails" >/dev/null
  "$AQ" move f1 done --status failed >/dev/null
  "$AQ" add --project game --running --slug g1 "no row" >/dev/null
  assert_equal "$(asked)" ''
  "$AQ" move g1 done --status ok >/dev/null
  assert_equal "$(asked)" 'pull g1'
  served
  # The shepherd's idle close (AGENT_QUEUE_START=0) pulls too: its chain's next phase waited 10h on a pass
  # when it did not (2026-11-21, ar-4357); its event says queue-only, so the pull starts none.
  AGENT_QUEUE_START=0 "$AQ" add --project level --running --slug z1 "parent" >/dev/null
  AGENT_QUEUE_START=0 "$AQ" move z1 done --status ok >/dev/null
  assert_equal "$(asked)" 'pull lv-11 queue-only'   # ph1 lv-9, f1 lv-10: the stub mints a new id a row
  rm -r "$AGENT_QUEUE_DIR/events"; : > "$AGENT_QUEUE_DIR/events"   # no dir, so no event can be written
  # A pull that cannot be asked for leaves the rows to the next pass, and the close stands.
  "$AQ" add --project level --running --slug x1 "parent" >/dev/null
  run "$AQ" move x1 done --status ok
  assert_success
  assert_output --partial 'the rows after lv-12 were not asked for now, so the next dispatch pass promotes them'
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-x1.md)" status)" = ok ]
}

@test "a close leaves a queued phase alone when its plan phase is [-] and its at: tag is still ahead (ar-2413)" {
  plan_fixture
  "$AQ" add --project game --running --slug base "the work before the phase" >/dev/null
  # 2026-11-14: a close read the [-] box (phase 3, deferred to a date) as landed and closed the next item ok,
  # ahead of its at: hold. That path is gone (#2485); this pins that a close never reads plan boxes again.
  # Written by hand: a gated add queues nothing now, so only an old record can hold both an after: and an at:.
  mkdir -p "$AGENT_QUEUE_DIR/queued"
  printf '%s\n' --- 'slug: my-plan-p3' 'project: game' 'mode: oneshot' 'priority: high' 'weight: light' \
    "plan: $SANDBOX/my-plan.md" 'phases: 3' 'from: human' 'agent: claude' 'queued: 2026-11-16T18:57:46Z' \
    'after: base' 'tags: at:2099-12-15T10:00' --- 'Phase 3 of the plan: not before 2099-12-15 10:00.' \
    > "$AGENT_QUEUE_DIR/queued/20261116-105746-my-plan-p3.md"
  run "$AQ" move base done --status ok
  assert_success
  [ -e "$AGENT_QUEUE_DIR/queued/20261116-105746-my-plan-p3.md" ]
  [ -z "$(ls "$AGENT_QUEUE_DIR"/done/*/*-my-plan-p3.md 2>/dev/null)" ]
  refute_asked 'my-plan-p3'
}

@test "add --plan --after takes an open board row id as add does, and refuses an id no row or item has (ar-8388)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  jq -n '{rows: [{project: "level", profile: "bnb", owner: "agent", id: "lv-7", state: "open", tags: [], details: ["the blocker"]}], done: []}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --after lv-7 --dry-run
  assert_success
  assert_line --index 0 --regexp '^would queue my-plan-p2	phases 2	after lv-7$'
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --after lv-99 --dry-run
  assert_failure
  assert_output --partial "--after lv-99"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ]
}

@test "add --plan queues the startable phase and files each later one as its own row gated #after/ the row before; --dry-run writes nothing (ar-10518)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  "$AQ" add --project level --slug base "the work before the plan" >/dev/null
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --after base --dry-run
  assert_success
  assert_line --index 0 --regexp '^would queue my-plan-p2	phases 2	after base$'
  assert_line --index 2 --regexp '^would queue my-plan-p4	phases 4 5	after my-plan-p2$'
  assert_line --index 4 --regexp '^would queue my-plan-p6	phases 6	after my-plan-p4$'
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 1 ]
  AGENT_QUEUE_START=0 "$AQ" move base done --status ok >/dev/null
  served; : > "$NOTES_FIXTURE/calls.log"   # the close's own pull is not the add's
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --after base --priority high --tags ui
  assert_success
  # P2 can start, so it alone is queued; each phase whose line names another is its own board row, gated #after/ the row it waits on.
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 1 ]
  f="$(item queued my-plan-p2)"
  [ "$(field "$f" mode)" = oneshot ]
  [ "$(field "$f" after)" = base ]
  [ "$(field "$f" plan)" = "$SANDBOX/my-plan.md" ]
  [ "$(field "$f" phases)" = 2 ]
  [ "$(field "$f" priority)" = high ]
  [ "$(field "$f" tags)" = ui ]
  [ "$(field "$f" title)" = "Second thing: details (P2, A plan)" ]
  [ "$(field "$f" row)" = level:lv-2 ]
  grep -qF "Phase 2 of the plan $SANDBOX/my-plan.md: Second thing. Read the plan whole, then do ONLY this phase, to merged." "$f"
  # Three rows: P2's story row lv-2, then lv-3 and lv-4, each carrying #after/ of the one before (ar-10518).
  assert_line "held my-plan-p4 -> level:lv-3 (#after/lv-2)"
  assert_line "held my-plan-p6 -> level:lv-4 (#after/lv-3)"
  assert_called '--detail=item: my-plan-p2 --origin plan -- Second thing: details (P2, A plan) #high'
  assert_called '--origin plan -- Fourth thing. More words; Fifth thing: shares the branch of 4 (P4+5) #high #after/lv-2'
  assert_called '--origin plan -- Sixth thing (P6, A plan) #high #after/lv-3'
  # NEGATIVE CONTROL: a held phase is a row, not an item, and P2's row is no gated one.
  run "$AQ" show my-plan-p4 --json
  assert_failure
  assert_not_called 'Second thing: details (P2, A plan) #high #after/'
  # The row carries the phase's whole brief, which is how promote knows it for the plan's phase.
  grep -qF "Phases 4 and 5 of the plan $SANDBOX/my-plan.md: Fourth thing; Fifth thing. Read the plan whole, then do ONLY these phases, on one branch" "$NOTES_FIXTURE/calls.log"
  # Each held row's brief carries a goal: and a check: line, so notes' ready door keeps it on the board, not the Inbox (ar-10634).
  # The goal and check lead the brief; the phase line runs straight into --origin plan, so the row has no item: line.
  grep -qF -- "--detail=goal: Fourth thing. More words; Fifth thing: shares the branch of 4, merged as the plan lays out" "$NOTES_FIXTURE/calls.log"
  grep -qxF "check: the plan's Phases checklist ticks phases 4 and 5 with the PR that landed them, and its checks ran green" "$NOTES_FIXTURE/calls.log"
  grep -q "^Phases 4 and 5 of the plan .* --origin plan -- Fourth thing\." "$NOTES_FIXTURE/calls.log"
  grep -qF -- "--detail=goal: Sixth thing, merged as the plan lays out" "$NOTES_FIXTURE/calls.log"
  grep -qxF "check: the plan's Phases checklist ticks phase 6 with the PR that landed it, and its checks ran green" "$NOTES_FIXTURE/calls.log"
  grep -q "^Phase 6 of the plan .* --origin plan -- Sixth thing (P6, A plan)" "$NOTES_FIXTURE/calls.log"
  assert_equal "$(asked)" ''
}

@test "add --plan --keep: the kept phase is written running and never started, the rest queue behind it, and a second add or an item carrying a phase files it once (ar-8289)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --keep 3
  assert_failure
  assert_output --partial "--keep 3: it is not the first phase the chain of $SANDBOX/my-plan.md starts (phase 2 is)"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --keep 4
  assert_failure
  assert_output --partial "--keep 4: it is not the first phase the chain of $SANDBOX/my-plan.md starts (phase 2 is)"
  [ "$(ls "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/running" 2>/dev/null | grep -c md)" -eq 0 ]
  run "$AQ" add --project level --keep 2 "one task"
  assert_failure
  assert_output --partial "--keep goes with --plan"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --keep 2
  assert_success
  f="$(item running my-plan-p2)"
  [ "$(field "$f" plan)" = "$SANDBOX/my-plan.md" ]
  [ "$(field "$f" phases)" = 2 ]
  # Later phases are rows gated on the kept phase's row; none is a second item for phase 2 (ar-10518).
  [ "$(field "$f" row)" = level:lv-1 ]
  assert_line "held my-plan-p4 -> level:lv-2 (#after/lv-1)"
  [ "$(ls "$AGENT_QUEUE_DIR"/*/*my-plan-p2.md | wc -l)" -eq 1 ]
  assert_equal "$(asked)" ''
  # Approved again: the chain is whole (P2's item, the gated rows of the rest on the board), nothing is filed twice.
  jq -n --arg p "$SANDBOX/my-plan.md" '{rows: [
    {project: "level", owner: "agent", id: "lv-2", state: "open", tags: ["after/lv-1"], details: ["Phases 4 and 5 of the plan \($p): Fourth thing; Fifth thing."]},
    {project: "level", owner: "agent", id: "lv-3", state: "open", tags: ["after/lv-2"], details: ["Phase 6 of the plan \($p): Sixth thing."]}], done: []}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --keep 2
  assert_failure 9
  assert_output --partial "nothing was added: the phases of"
  assert_output --partial "lv-2"
  [ "$(ls "$AGENT_QUEUE_DIR"/*/*my-plan-p2.md | wc -l)" -eq 1 ]
}

@test "add --plan --keep takes a joined first group by either number (ar-8289)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  printf '# J\n\nepic: lv-1\n\n## Phases\n\n- [ ] P1 first\n- [ ] P2 second (with 1)\n- [ ] P3 third (after 1; needs first)\n' > "$SANDBOX/j.md"
  run "$AQ" add --plan "$SANDBOX/j.md" --project level --keep 1
  assert_success
  [ "$(field "$(item running j-p1)" phases)" = "1 2" ]
  assert_line "held j-p3 -> level:lv-2 (#after/lv-1)"
}

@test "add --plan leaves out a phase an active item of the plan already carries under another slug (ar-8289)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  "$AQ" add --running --project level --slug mine "Phase 2 of the plan $SANDBOX/my-plan.md: Second thing." >/dev/null
  "$AQ" set mine "plan=$SANDBOX/my-plan.md" phases=2 >/dev/null
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_success
  assert_output --partial "kept mine, which holds phase 2 of"
  [ ! -e "$AGENT_QUEUE_DIR/queued"/*-my-plan-p2.md ]
  # The phase after mine's is gated on mine's row, the next on that phase's row (ar-10518).
  assert_line "held my-plan-p4 -> level:lv-2 (#after/lv-1)"
  assert_line "held my-plan-p6 -> level:lv-3 (#after/lv-2)"
}

@test "add --plan keeps a phase whose row was promoted by hand on that row's item, read by its #of/<epic> and label, and refuses until the item is here (ar-10444)" {
  story_notes; echo 20 > "$NOTES_FIXTURE/story.seq"
  P="$SANDBOX/kb.md"
  printf '# K\n\nepic: lv-1\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two (after 1; needs one)\n- [ ] P3 three (after 2; needs two)\n' > "$P"
  # P1's row, retitled by triage down to its label and epic, was promoted on another host: started, its item not pulled here yet.
  jq -n '{rows: [{project: "level", profile: "bnb", owner: "agent", id: "lv-7", state: "doing", tags: ["of/lv-1"],
    text: "feat(x): the first thing, reworded (P1, K)", details: []},
    {project: "level", profile: "bnb", owner: "agent", id: "lv-8", state: "doing", tags: ["of/lv-1"],
    text: "another plan of the epic (P2, Other)", details: []}], done: []}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" add --plan "$P" --project level --priority normal
  assert_failure
  assert_output --partial "row lv-7 stands for phases 1 of $P and is started, but no item in this queue works it"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/ 2>/dev/null)" ]
  # store-sync pulls it: the item is named after the row and came from it, with no plan: field and no brief.
  mkdir -p "$AGENT_QUEUE_DIR/queued"
  printf '%s\n' 'slug: lv-7' 'project: level' 'mode: oneshot' 'priority: normal' 'from: board:level:lv-7' 'agent: claude' \
    'queued: 2026-12-18T18:16:47Z' --- 'feat(x): the first thing, reworded (P1, K)' > "$AGENT_QUEUE_DIR/queued/20261218-101647-lv-7.md"
  run "$AQ" add --plan "$P" --project level --priority normal
  assert_success
  assert_output --partial "kept lv-7, which holds phase 1 of"
  # NEGATIVE CONTROL: no second item for phase 1, and phase 2 waits on the real one; lv-8, another plan's P2 under the
  # same epic, holds nothing of this one.
  [ -z "$(find "$AGENT_QUEUE_DIR" -name '*-kb-p1.md')" ]
  [ "$(field "$(item queued kb-p2)" after)" = lv-7 ]
  # P3 is filed as its own row gated on P2's story row (ar-10518), no item.
  assert_output --partial "held kb-p3 -> level:lv-21 (#after/lv-20)"
}

@test "add --plan queues afresh a phase whose started row's item closed not ok, warning how to return the row (ar-10444)" {
  story_notes; echo 20 > "$NOTES_FIXTURE/story.seq"
  P="$SANDBOX/kb.md"
  printf '# K\n\nepic: lv-1\n\n## Phases\n\n- [ ] P1 one\n- [ ] P2 two (after 1; needs one)\n' > "$P"
  jq -n '{rows: [{project: "level", profile: "bnb", owner: "agent", id: "lv-7", state: "doing", tags: ["of/lv-1"],
    text: "feat(x): the first thing, reworded (P1, K)", details: []}], done: []}' > "$NOTES_FIXTURE/board.json"
  # The row's item is here and was cancelled: the row is stale, not on its way from another host.
  mix_done 2026-12-17 lv-7 board:level:lv-7 "feat(x): the first thing, reworded (P1, K)"
  run "$AQ" add --plan "$P" --project level --priority normal
  assert_success
  assert_output --partial "its item lv-7 closed not ok: queued the phase afresh (notes ptask level unstart lv-7 returns the row)"
  [ -n "$(item queued kb-p1)" ]
  assert_output --partial "held kb-p2 -> level:lv-21 (#after/lv-20)"
}

@test "add --plan --phase on a phase whose gated row holds it and no item does refuses naming the row, with no shell error" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  # the phase waits on its board row behind an at/ gate, as a phase whose first run cancelled for no data does
  jq -n --arg d "Phase 2 of the plan $SANDBOX/my-plan.md: Second thing." \
    '{rows: [{project: "level", profile: "bnb", owner: "agent", id: "lv-9", state: "open", tags: ["at/2099-12-23/0900"], details: [$d]}], done: []}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --phase 2
  assert_failure 9
  assert_output --partial "named by --phase are on the board or in the queue already"
  assert_output --partial "on the board  lv-9"
  refute_output --partial "unbound variable"
}

# The plans step of fleet-dispatch reap, and the adds it still holds.
reap_plans() { run "$REPO_ROOT/.local/bin/fleet-dispatch" store reconcile-plans </dev/null; assert_success; }
held_adds() { find "$HELD_ADDS" -type f 2>/dev/null | wc -l; }

@test "add --plan: an epic: new proposal holds the chain in triage but not the phase --keep names, refuses it dropped or unproposed, and the reap queues it once filed (ar-12624, ar-13267)" {
  HELD_ADDS="$AGENT_QUEUE_DIR/plans-epic-held"
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  sed -i '1a epic: new epic(ui): a lobby' "$SANDBOX/my-plan.md"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --dry-run
  assert_failure
  assert_output --partial 'never proposed'
  # A dry run posts no ask. A real one posts one approval ask whose approve runs agent-queue plan-epic-answer, and a
  # second add finds it pending and posts none (2026-11-30: such a plan was parked in improvements.md).
  printf '#!/usr/bin/env bash\necho "$*" >> "%s/ask.log"\necho AbC123\n' "$SANDBOX" > "$SANDBOX/ask-stub"
  chmod +x "$SANDBOX/ask-stub"
  export AGENT_ASK="$SANDBOX/ask-stub"
  [ ! -e "$SANDBOX/ask.log" ]
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_failure
  assert_output --partial 'ask AbC123 asks the human to approve it'
  grep -q -- "post --project level --kind approval" "$SANDBOX/ask.log"
  grep -qF -- "--resume run: agent-queue plan-epic-answer $SANDBOX/my-plan.md level" "$SANDBOX/ask.log"
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/level"
  printf 'id: XyZ789\nstatus: answered\nkind: approval\nresume: run: agent-queue plan-epic-answer %s level\nquestion: Approve?\n' "$SANDBOX/my-plan.md" > "$AGENT_ASK_ROOT/level/XyZ789.md"
  : > "$SANDBOX/ask.log"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_output --partial 'ask XyZ789 asks the human'
  ! grep -q '^post' "$SANDBOX/ask.log"
  unset AGENT_ASK
  touch "$NOTES_FIXTURE/trace.fail"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  [ "$status" -eq 5 ]
  assert_output --partial 'could not be read'
  rm "$NOTES_FIXTURE/trace.fail"
  echo '{"action":"added","text":"epic(ui): a lobby #plan/my-plan"}' > "$NOTES_FIXTURE/trace"
  # The hand session builds phase 2 (plan-approved's --keep): the hold files that one running, no other.
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --keep 2
  [ "$status" -eq 5 ]
  assert_output --partial 'waits on its epic: new proposal'
  assert_output --partial 'phase 2 is kept on this session'
  [ "$(field "$(item running my-plan-p2)" phases)" = 2 ]
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ]
  refute_output --partial 'my-plan-p4'
  echo '{"action":"dropped","text":"epic(ui): a lobby #plan/my-plan","why":"a fix, not a capability"}' >> "$NOTES_FIXTURE/trace"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --dry-run
  assert_failure
  assert_output --partial 'was dropped (a fix, not a capability)'
  echo '{"action":"dup","id":"lv-50","text":"epic(ui): a lobby #plan/my-plan","why":"epic proposal: joins open epic lv-50"}' >> "$NOTES_FIXTURE/trace"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --dry-run
  assert_success
  grep -q '^epic: new' "$SANDBOX/my-plan.md"
  # No hand add after the verdict: the reap runs the held one again (ar-13267), without its --keep, and still never
  # queues phase 2 beside its session.
  reap_plans
  grep -qx 'epic: lv-50' "$SANDBOX/my-plan.md"
  [ "$(ls "$AGENT_QUEUE_DIR"/*/*my-plan-p2.md | wc -l)" -eq 1 ]
  [ -n "$(item running my-plan-p2)" ]
  assert_equal "$(held_adds)" 0
  # ar-13267: a headless session's add, with no approval on the ledger, sat a day with its epic filed.
  chain_plan lone; sed -i '1a epic: new epic(ui): a room' "$SANDBOX/lone.md"
  echo '{"action":"added","text":"epic(ui): a room #plan/lone"}' > "$NOTES_FIXTURE/trace"
  run "$AQ" add --plan "$SANDBOX/lone.md" --project level --dry-run
  [ "$status" -eq 5 ]
  assert_equal "$(held_adds)" 0
  run "$AQ" add --plan "$SANDBOX/lone.md" --project level --priority high
  [ "$status" -eq 5 ]
  reap_plans # the epic still waits: nothing is queued and the add is kept
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ]
  assert_equal "$(held_adds)" 1
  cp "$NOTES_FIXTURE/trace" "$SANDBOX/trace.held"; cp -r "$HELD_ADDS" "$SANDBOX/held"
  echo '{"action":"dropped","text":"epic(ui): a room #plan/lone","why":"a fix"}' >> "$NOTES_FIXTURE/trace"
  reap_plans # a dropped epic ends the retry
  assert_equal "$(held_adds)" 0
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ]
  cp "$SANDBOX/trace.held" "$NOTES_FIXTURE/trace"; cp "$SANDBOX/held"/* "$HELD_ADDS/"
  echo '{"action":"dup","id":"lv-51","text":"epic(ui): a room #plan/lone","why":"epic proposal: joins open epic lv-51"}' >> "$NOTES_FIXTURE/trace"
  reap_plans
  [ "$(field "$(item queued lone-p1)" priority)" = high ]
  grep -q 'row:lv-' "$SANDBOX/lone.md"
  grep -qx 'epic: lv-51' "$SANDBOX/lone.md"
  assert_equal "$(held_adds)" 0
  [ ! -s "$HOME/.agent/plans/approved.jsonl" ]
  reap_plans # and the next pass files nothing twice
  [ "$(ls "$AGENT_QUEUE_DIR"/*/*lone-p1.md | wc -l)" -eq 1 ]
}

# 2026-12-15: the human interrupted the turn while agent-queue plan-approved ran, after its ledger line and before its
# proposal, and every reconcile pass refused the approved plan until plans_unqueued tripped.
@test "add --plan: an approved plan whose epic: new was never proposed is proposed by the add; an approval older than notes' record asks (ar-11552)" {
  story_notes; echo 50 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  sed -i '1a epic: new epic(ui): a lobby' "$SANDBOX/my-plan.md"
  printf '#!/usr/bin/env bash\necho "$*" >> "%s/ask.log"\necho AbC123\n' "$SANDBOX" > "$SANDBOX/ask-stub"
  chmod +x "$SANDBOX/ask-stub"
  export AGENT_ASK="$SANDBOX/ask-stub" PLAN_LEDGER="$SANDBOX/approved.jsonl"
  approve() { jq -nc --arg p "$HOME/.claude-x/plans/my-plan.md" --argjson e "$(($(date +%s) - $1 * 86400))" '{epoch: $e, plan: $p, project: "level", session: "gone"}' > "$PLAN_LEDGER"; }
  # NEGATIVE CONTROL: notes keeps a proposal 7 days, so an older approval may have been proposed and dropped: it asks
  approve 8
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_failure 1
  assert_output --partial 'ask AbC123 asks the human to approve it'
  ! grep -qF 'ptask level add' "$NOTES_FIXTURE/calls.log"
  # a dry run says what a real one would do, and proposes nothing
  approve 0; : > "$SANDBOX/ask.log"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --dry-run
  assert_failure 5
  assert_output --partial 'a real run proposes it'
  ! grep -qF 'ptask level add' "$NOTES_FIXTURE/calls.log"
  # an ask that stands for the plan decides it: one the human answered drop is never proposed over
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/level"
  printf 'id: XyZ789\nstatus: answered\nkind: approval\nanswer: drop\nresume: run: agent-queue plan-epic-answer %s level\nquestion: Approve?\n' "$SANDBOX/my-plan.md" > "$AGENT_ASK_ROOT/level/XyZ789.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_failure 1
  ! grep -qF 'ptask level add' "$NOTES_FIXTURE/calls.log"
  rm "$AGENT_ASK_ROOT/level/XyZ789.md"
  # sent to triage: the chain is held for its verdict, and nobody is asked
  # (the add runs for another project: the epic still goes on the board of the approval's own)
  echo 4 > "$NOTES_FIXTURE/story.rc"; echo 'to the outbox' > "$NOTES_FIXTURE/story.out"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game
  assert_failure 5
  grep -qF 'ptask level add -- epic(ui): a lobby #plan/my-plan' "$NOTES_FIXTURE/calls.log"
  [ ! -s "$SANDBOX/ask.log" ]
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ]
  # filed at once: its id is on the plan and the chain is queued in the same run
  rm "$NOTES_FIXTURE/story.rc"; echo 50 > "$NOTES_FIXTURE/story.seq"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_success
  grep -qx 'epic: lv-50' "$SANDBOX/my-plan.md"
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 1 ]
  [ ! -s "$SANDBOX/ask.log" ]
}

# 2026-12-23: four "Approve the plan X and its new epic" asks stayed pending after each plan was approved at
# ExitPlanMode and its epic: line settled, so the human was asked for an approval already given.
@test "add --plan: an approved plan's epic, settled or in triage, closes its pending approve ask and no other (ar-11557)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  export AGENT_ASK_ROOT="$SANDBOX/asks"; mkdir -p "$AGENT_ASK_ROOT/level"
  ask_file() { printf 'id: %s\nstatus: %s\nkind: approval\nresume: run: agent-queue plan-epic-answer %s level\nquestion: Approve?\n' "$1" "$2" "$3" > "$AGENT_ASK_ROOT/level/$1.md"; }
  ask_file Pend01 pending "$SANDBOX/my-plan.md"
  ask_file Answ01 answered "$SANDBOX/my-plan.md"
  ask_file Othr01 pending "$SANDBOX/other-plan.md"
  # proposed and waiting in triage: the approval is given, so the ask is moot, but a dry run closes nothing
  sed -i '1a epic: new epic(ui): a lobby' "$SANDBOX/my-plan.md"
  echo '{"action":"added","text":"epic(ui): a lobby #plan/my-plan"}' > "$NOTES_FIXTURE/trace"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --dry-run
  assert_failure 5
  grep -qx 'status: pending' "$AGENT_ASK_ROOT/level/Pend01.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_failure 5
  assert_output --partial 'ask Pend01 closed: the plan was approved and its epic waits in inbox-triage'
  grep -qx 'status: cancelled' "$AGENT_ASK_ROOT/level/Pend01.md"
  grep -qx 'closed_by: agent-queue' "$AGENT_ASK_ROOT/level/Pend01.md"
  grep -qx 'status: answered' "$AGENT_ASK_ROOT/level/Answ01.md"
  grep -qx 'status: pending' "$AGENT_ASK_ROOT/level/Othr01.md"
  # settled on the plan (the four asks of 2026-12-23): the add closes the ask and queues the chain. The ask
  # names the plan's _live/ mirror and the add its account path: one plan
  sed -i 's/^epic: new .*/epic: lv-50/' "$SANDBOX/my-plan.md"
  ask_file Pend02 pending "$SANDBOX/_live/my-plan.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_success
  assert_output --partial 'ask Pend02 closed: the plan was approved and its epic is lv-50'
  grep -qx 'status: cancelled' "$AGENT_ASK_ROOT/level/Pend02.md"
  grep -qx 'status: pending' "$AGENT_ASK_ROOT/level/Othr01.md"
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 1 ]
  # its epic: new line rewritten to none (4QiDWm): the gate passes the plan, so the ask is moot too
  sed -i 's/^epic: lv-50/epic: none, one item/' "$SANDBOX/my-plan.md"
  ask_file Pend03 pending "$SANDBOX/my-plan.md"
  # (the chain is queued already: the add keeps what it queued)
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_success
  assert_output --partial 'ask Pend03 closed: the plan was approved and its epic is no new one'
  grep -qx 'status: cancelled' "$AGENT_ASK_ROOT/level/Pend03.md"
  grep -qx 'status: pending' "$AGENT_ASK_ROOT/level/Othr01.md"
  # NEGATIVE CONTROL: another project's plan of the same file name is another plan; its ask stays
  sed -i 's/^epic: none, one item/epic: lv-50/' "$SANDBOX/my-plan.md"
  ask_file Same01 pending "$SANDBOX/elsewhere/my-plan.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  grep -qx 'status: pending' "$AGENT_ASK_ROOT/level/Same01.md"
}

@test "add --plan: the epic a board row names on a was: line is the verdict, though this machine's log still reads pending (ar-8334)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan_fixture
  sed -i '1a epic: new epic(ui): a lobby' "$SANDBOX/my-plan.md"
  # Triage ran on another machine: this log holds only the proposal, and a fix row that quotes the tag is no epic.
  echo '{"action":"added","text":"epic(ui): a lobby #plan/my-plan"}' > "$NOTES_FIXTURE/trace"
  jq -n '{rows: [{id: "lv-9", type: "fix", state: "open", text: "fix(x): y", details: ["was: fix(x): reads epic(ui): a lobby #plan/my-plan"]},
                 {id: "lv-50", type: "epic", state: "open", text: "epic(ui): lobby, filed", details: ["was: epic(ui): a lobby #plan/my-plan", "was: other words"]}], done: []}' > "$NOTES_FIXTURE/board.json"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level
  assert_success
  grep -qx 'epic: lv-50' "$SANDBOX/my-plan.md"
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 1 ]
}

@test "add --plan: an unmarked line and (independent) wait on --after alone, (after N) on phase N's item (ar-10422)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  cat > "$SANDBOX/marked.md" <<'EOF'
## Phases

- [x] 1. Landed thing
- [ ] 2. Second thing
- [ ] 3. Third thing (independent): runs beside 2
- [ ] 4. Fourth thing (after 2; needs the parser from 2)
- [ ] 5. Fifth thing (with 4)
- [ ] 6. Sixth thing
- [ ] 7. Seventh thing (after 5; needs the item 5 joins)
- [ ] 8. Eighth thing (after 1; needs the landed first thing)
EOF
  "$AQ" add --project level --slug base "the work before the plan" >/dev/null
  run "$AQ" add --plan "$SANDBOX/marked.md" --project level --after base --dry-run
  assert_success
  assert_line --index 0 --regexp '^would queue marked-p2	phases 2	after base$'
  assert_line --index 2 --regexp '^would queue marked-p3	phases 3	after base$'
  assert_line --index 4 --regexp '^would queue marked-p4	phases 4 5	after marked-p2$'
  # An unmarked line waits on --after alone: its place below 4 and 5 is no wait (ar-10422).
  assert_line --index 6 --regexp '^would queue marked-p6	phases 6	after base$'
  # (after 5) is phase 5's item, which is 4's; (after 1) names a landed phase, so --after alone.
  assert_line --index 8 --regexp '^would queue marked-p7	phases 7	after marked-p4$'
  assert_line --index 10 --regexp '^would queue marked-p8	phases 8	after base$'
  # With no --after, 2, 3, 6 and 8 can start and are queued; the rest are rows, each gated on the row it waits on.
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/marked.md" --project level
  assert_success
  f="$(item queued marked-p3)"
  [ "$(field "$f" after)" = "" ]
  [ "$(field "$f" title)" = "Third thing: runs beside 2 (P3)" ]
  [ "$(field "$(item queued marked-p8)" after)" = "" ]
  [ "$(field "$(item queued marked-p6)" after)" = "" ]
  # NEGATIVE CONTROL: a marked line still waits on the phase it names, by that phase's row.
  assert_line "held marked-p4 -> level:lv-4 (#after/lv-2)"
  assert_line "held marked-p7 -> level:lv-6 (#after/lv-4)"
  assert_equal "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" 5   # base, 2, 3, 6 and 8
  assert_not_called 'Third thing: runs beside 2 (P3) #after/'
  # A marker that cannot be honoured is refused whole, naming the line; nothing is queued.
  bad() {
    printf '## Phases\n\n- [-] 1. Deferred\n- [ ] 2. Two\n- [ ] 3. %s\n' "$1" > "$SANDBOX/bad.md"
    run "$AQ" add --plan "$SANDBOX/bad.md" --project level --slug bad --dry-run
    assert_failure
    assert_output "agent-queue: --plan $SANDBOX/bad.md: could not read its Phases checklist: phase 3: $2"
  }
  bad "Three (after 3; needs three)" "(after 3) names the phase itself"
  bad "Three (after 9; needs nine)" "(after 9) names no phase of the checklist"
  bad "Three (after 1; needs one)" "(after 1) waits on a deferred phase; undefer it or drop the marker"
  bad "Three (independent) (after 2; needs two)" "(independent) and (after 2) contradict"
  bad "Three (with 2) (independent)" "a (with 2) line takes the wait of phase 2's item; mark that line"
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 5 ]
}

@test "add --plan: a phase that takes a row is ranked by it, the higher of the plan's priority and the row's" {
  # the rows P3 and P4 file are minted past the board's, as notes does: one live item a row (story_owner)
  story_notes; echo 5 > "$NOTES_FIXTURE/story.seq"
  jq -n '{rows: [{project: "level", id: "lv-1", state: "open", priority: "urgent"},
                 {project: "level", id: "lv-2", state: "open", priority: "low"},
                 {project: "level", id: "lv-3", state: "done", priority: "urgent"}]}' > "$NOTES_FIXTURE/board.json"
  cat > "$SANDBOX/takes.md" <<'EOF2'
## Phases

- [ ] P1 First (independent): takes board row lv-1
- [ ] P2 Second (independent): takes lv-2 and documents `takes <row-id>`
- [ ] P3 Third (independent), takes lv-3
- [ ] P4 Fourth (independent)
EOF2
  run "$AQ" add --plan "$SANDBOX/takes.md" --project level --priority high --dry-run
  assert_success
  assert_line --regexp '^would queue takes-p1	phases 1	after -	takes lv-1	priority urgent$'
  # NEGATIVE CONTROL: a lower row never lowers the plan's priority; a closed row is no source; no marker, no change.
  assert_line --regexp '^would queue takes-p2	phases 2	after -	takes lv-2	priority high$'
  assert_line --regexp '^would queue takes-p3	phases 3	after -	takes lv-3	priority high$'
  assert_line --regexp '^would queue takes-p4	phases 4	after -$'
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/takes.md" --project level --priority high
  assert_success
  [ "$(field "$(item queued takes-p1)" priority)" = urgent ]
  [ "$(field "$(item queued takes-p2)" priority)" = high ]
  [ "$(field "$(item queued takes-p4)" priority)" = high ]
}

@test "add --plan: close-out phases for loose rows each wait on --after alone, so a taken row gated on a later one forms no cycle (ar-10183)" {
  # 2026-12-17: plan_file_loose chained close-out phases serially (p11 after p10, ... p14 after p13), and a row p11
  # took carried its own #after on p14's row: p14 waited on p11, which waited on p14.
  story_notes; echo 5 > "$NOTES_FIXTURE/story.seq"
  jq -n '{rows: [range(1; 5) | {project: "level", id: "lv-\(.)", state: "open", priority: "normal"}]}' > "$NOTES_FIXTURE/board.json"
  # The phase text plans::loose_phase_text writes (reapplans.rs plan_file_loose).
  { printf '## Phases\n\n- [x] P9 Landed\n- [ ] P10 Open work\n'
    for i in 1 2 3 4; do
      printf -- '- [ ] P%s close out lv-%s: fix(x): found lv-%s (takes lv-%s) (independent)\n' "$((10 + i))" "$i" "$i" "$i"
    done; } > "$SANDBOX/loose.md"
  grep -qxF -- '- [ ] P11 close out lv-1: fix(x): found lv-1 (takes lv-1) (independent)' "$SANDBOX/loose.md"
  run "$AQ" add --plan "$SANDBOX/loose.md" --project level --dry-run
  assert_success
  assert_line --regexp '^would queue loose-p10	phases 10	after -$'
  for i in 1 2 3 4; do assert_line --regexp "^would queue loose-p1$i	phases 1$i	after -	takes lv-$i	priority "; done
  # Unmarked, the same lines wait on --after alone too: a line's place gives no wait (ar-10422), so no spine forms.
  sed -i 's/ (independent)$//' "$SANDBOX/loose.md"
  run "$AQ" add --plan "$SANDBOX/loose.md" --project level --dry-run
  assert_success
  assert_line --regexp '^would queue loose-p11	phases 11	after -	takes lv-1	priority '
  assert_line --regexp '^would queue loose-p14	phases 14	after -	takes lv-4	priority '
}

@test "add --plan: a phase runs on the rows it takes and files no stand-in: the rest wait on its row, a closed one adds nothing (ar-6672)" {
  story_notes; echo 7 > "$NOTES_FIXTURE/story.seq"
  jq -n '{rows: [{project: "level", id: "lv-1", state: "open", priority: "low"},
                 {project: "level", id: "lv-2", state: "open", priority: "low"},
                 {project: "level", id: "lv-3", state: "done", priority: "low"},
                 {project: "level", id: "lv-4", state: "open", priority: "low"}]}' > "$NOTES_FIXTURE/board.json"
  printf '## Phases\n\n- [ ] P1 First (independent): takes board row lv-1\n- [ ] P2 Second (independent), takes lv-2 and takes lv-4\n- [ ] P3 Third (independent), takes lv-3\n- [ ] P4 Fourth (independent)\n' > "$SANDBOX/tk.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/tk.md" --project level --priority high
  assert_success
  # P1 runs on lv-1; P2 runs on lv-2, and lv-4 waits on lv-2 until P2's landing closes it.
  [ "$(field "$(item queued tk-p1)" row)" = level:lv-1 ]
  [ "$(field "$(item queued tk-p2)" row)" = level:lv-2 ]
  run grep -c 'ptask level --owner agent tag --add after/lv-2 lv-4$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # NEGATIVE CONTROL: a phase whose taken row is closed, and one that takes none, file their own row, and no row is a stand-in.
  [ "$(field "$(item queued tk-p3)" row)" = level:lv-7 ]
  run grep '^notes --profile bnb ptask level --owner agent add' "$NOTES_FIXTURE/calls.log"
  assert_equal "${#lines[@]}" 2
  refute_output --partial '#takes/'
}

@test "add --plan: a held phase runs on the row it takes, held on its item, the row ungated; a row being worked is not taken (ar-6672)" {
  story_notes; echo 7 > "$NOTES_FIXTURE/story.seq"
  jq -n '{rows: [{project: "level", id: "lv-1", state: "open", priority: "low"},
                 {project: "level", id: "lv-2", state: "open", priority: "low"},
                 {project: "level", id: "lv-3", state: "doing", priority: "low"}]}' > "$NOTES_FIXTURE/board.json"
  printf '## Phases\n\n- [ ] P1 First (independent): takes board row lv-1\n- [ ] P2 Second (after 1; needs its fix), takes lv-2\n- [ ] P3 Third (independent), takes lv-3\n' > "$SANDBOX/tg.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/tg.md" --project level --priority high
  assert_success
  # P2 waits on P1: it is queued on the row it takes, held on P1's item, and the row takes no gate.
  assert_equal "$("$AQ" show tg-p2 --json | jq -r '"\(.row)|\(.hold)"')" "level:lv-2|after tg-p1"
  assert_not_called 'after/lv-1'
  # NEGATIVE CONTROL: a row already being worked is not taken; the phase files its own row, no stand-in.
  [ "$(field "$(item queued tg-p3)" row)" = level:lv-7 ]
  run grep '^notes --profile bnb ptask level --owner agent add' "$NOTES_FIXTURE/calls.log"
  assert_equal "${#lines[@]}" 1
  refute_output --partial '#takes/'
}

@test "add --plan: a phase that takes a row refuses when the board cannot be read, and queues nothing" {
  story_notes
  rm -f "$NOTES_FIXTURE/board.json"
  printf '## Phases\n\n- [ ] P1 First (independent): takes board row lv-1\n' > "$SANDBOX/takes.md"
  run "$AQ" add --plan "$SANDBOX/takes.md" --project level --priority high --dry-run
  assert_failure
  assert_output --partial "notes board --json --waiting failed"
}

@test "add --plan: an (after) must name the result it consumes; a shared file, no needs or no parse is refused" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  plan() { printf '## Phases\n\n- [x] 1. Landed\n- [ ] 2. Two\n- [ ] 3. Three\n- [ ] 4. %s\n' "$1" > "$SANDBOX/m.md"; }
  # POSITIVE CONTROL: after 1, needs, passes; a comma list waits on every open phase it names, a landed one drops out.
  plan "Four (after 2, 3; needs both outputs)"
  run "$AQ" add --plan "$SANDBOX/m.md" --project level --slug m --dry-run
  assert_success
  assert_line --regexp '^would queue m-p4	phases 4	after m-p2,m-p3$'
  assert_output --partial "Phase 4 of the plan $SANDBOX/m.md: Four. "
  plan "Four (after 1, 3; needs the third thing)"
  run "$AQ" add --plan "$SANDBOX/m.md" --project level --slug m --dry-run
  assert_success
  assert_line --regexp '^would queue m-p4	phases 4	after m-p3$'
  # A result named in `needs` may use a word the shared-file test reads before it (edit, conflicts); a
  # parenthesis that is not a marker (prose) is no marker; a sub-phase line's prose is no marker either.
  plan "Four (after 2; needs the edit-session API and the conflicts report)"
  run "$AQ" add --plan "$SANDBOX/m.md" --project level --slug m --dry-run
  assert_success
  assert_line --regexp '^would queue m-p4	phases 4	after m-p2$'
  plan "Four (after the outreach call)"
  run "$AQ" add --plan "$SANDBOX/m.md" --project level --slug m --dry-run
  assert_success
  assert_line --regexp '^would queue m-p4	phases 4	after -$'
  # A run of one phase's sub-phases is read as those phases (ar-12455), not left to make the plan unreadable.
  printf '## Phases\n\n- [ ] 1. One\n- [ ] 1a. A\n- [ ] 1b. B\n- [ ] 1c. C\n- [ ] 2. Two (after 1a-1c; needs their output)\n' > "$SANDBOX/m.md"
  run "$AQ" add --plan "$SANDBOX/m.md" --project level --slug m --dry-run
  assert_success
  printf '## Phases\n\n- [ ] 1. One\n- [ ] 1b. Tidy (after the release)\n- [ ] 2. Two\n' > "$SANDBOX/m.md"
  run "$AQ" add --plan "$SANDBOX/m.md" --project level --slug m --dry-run
  assert_success
  bad() {
    plan "$1"
    run "$AQ" add --plan "$SANDBOX/m.md" --project level --slug m --dry-run
    assert_failure
    assert_output --partial "could not read its Phases checklist: phase 4: "
    assert_output --partial "$2"
  }
  bad "Four (after 2)" "2) names no result it consumes; write (after 2; needs"
  bad "Four (after 2; needs)" "2; needs) names no result it consumes"
  bad "Four (after 2, since it edits ship.sh)" "2, since it edits ship.sh) waits on a shared file"
  bad "Four (after 2; needs the same file as 2)" "2; needs the same file as 2) waits on a shared file"
  bad "Four (after 2; needs foo() helper)" "2; needs foo() has a parenthesis inside the marker"
  bad "Four (after 2 and 3)" "2 and 3) does not parse"
  bad "Four (after 3-1; needs x)" "3-1; needs x) holds a range this cannot read"
  # A wait on another plan's phase, a PR or a row names no phase of this one, and is no prose either (ar-11241).
  bad "Four (after outreach Phase 2)" "(after outreach Phase 2) names no phase number"
  bad "Four (after #6784; needs its build_run)" "(after #6784; needs its build_run) names no phase number"
  bad "Four (after ar-7)" "(after ar-7) names no phase number"
  bad "Four (after 3; needs x) (after 2; needs y)" "more than one (after ...) marker"
  [ ! -e "$AGENT_QUEUE_DIR/queued" ] || [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 0 ]
  # The markers are read before the queue: a project the queue cannot resolve still shows the marker error.
  plan "Four (after 2 and 3)"
  run "$AQ" add --plan "$SANDBOX/m.md" --project nowhere --dry-run
  assert_failure
  assert_output --partial "does not parse"
}

@test "add --plan: a marker may carry a note, and P<N> labels number the phases, not their place" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  cat > "$SANDBOX/labelled.md" <<'EOF2'
## Phases

- [x] P1 Landed thing (#9)
- [ ] P7 Check a thing first (independent; queued elsewhere, ar-1)
- [x] P9 Landed out of order (independent) (a note)
- [ ] P8 Later thing (after 7; needs the check)
- [ ] P10 Last thing (after 8; needs the later thing)
EOF2
  "$AQ" add --project level --slug base "the work before the plan" >/dev/null
  run "$AQ" add --plan "$SANDBOX/labelled.md" --project level --after base --dry-run
  assert_success
  # NEGATIVE CONTROL: by position these would be p2, p4 and p5; by label they are p7, p8 and p10.
  assert_line --index 0 --regexp '^would queue labelled-p7	phases 7	after base$'
  assert_line --index 2 --regexp '^would queue labelled-p8	phases 8	after labelled-p7$'
  assert_line --index 4 --regexp '^would queue labelled-p10	phases 10	after labelled-p8$'
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/labelled.md" --project level
  assert_success
  [ "$(field "$(item queued labelled-p7)" phases)" = 7 ]
  [ "$(field "$(item queued labelled-p7)" title)" = "Check a thing first (P7)" ]
  assert_line "held labelled-p8 -> level:lv-3 (#after/lv-2)"
  assert_line "held labelled-p10 -> level:lv-4 (#after/lv-3)"
  # The ticked box and the open phase are read by the same number: p9 landed, p8 did not.
  [ "$("$AQ" store plan-phase-list -- "$SANDBOX/labelled.md" | jq -c 'map(.n)')" = "[1,7,9,8,10]" ]
  printf '## Phases\n\n- [ ] P2 Two\n- [ ] P2 Again\n' > "$SANDBOX/dup.md"
  run "$AQ" add --plan "$SANDBOX/dup.md" --project level --slug dup --dry-run
  assert_failure
  assert_output --partial "two phases carry the same number"
  # A P0 phase is a phase like any other (it once read as an `(with 0)` on every later line), a
  # label's punctuation leaves the title, and a repeated number among landed phases is harmless.
  printf '## Phases\n\n- [x] P2 Done once (#1)\n- [x] P2 Done twice (#2)\n- [ ] P0. Preflight\n- [ ] P3 Three (after 0; needs the preflight)\n' > "$SANDBOX/zero.md"
  run "$AQ" add --plan "$SANDBOX/zero.md" --project level --slug zero --dry-run
  assert_success
  assert_line --index 0 --regexp '^would queue zero-p0	phases 0	after -$'
  assert_line --index 1 --partial ': Preflight. Read the plan whole'
  assert_line --index 2 --regexp '^would queue zero-p3	phases 3	after zero-p0$'
}

@test "add --plan: an (at <date> <HH:MM>) phase waits on that time alone, at no more than high (ar-3833)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  cat > "$SANDBOX/timed.md" <<'EOF'
## Phases

- [ ] P1 Build the thing
- [ ] P2 Cut the build (independent) (at 2099-01-01 21:00; the release window)
- [ ] P3 Write it up (independent)
EOF
  run "$AQ" add --plan "$SANDBOX/timed.md" --project level --priority urgent --dry-run
  assert_success
  assert_line --index 2 --regexp '^would queue timed-p2	phases 2	after -	at:2099-01-01T21:00 high$'
  assert_line --index 3 --partial 'of the plan '"$SANDBOX"'/timed.md: Cut the build. Read the plan whole'
  # NEGATIVE CONTROL: an unmarked phase keeps the plan's priority and has no at: hold.
  assert_line --index 4 --regexp '^would queue timed-p3	phases 3	after -$'
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/timed.md" --project level --priority urgent
  assert_success
  assert_equal "$("$AQ" show timed-p2 --json | jq -r '"\(.state)|\(.tags)|\(.priority)"')" "queued|at/2099-01-01/2100|high"
  [ -n "$("$AQ" show timed-p2 --json | jq -r '.hold // empty')" ]
  assert_not_called '#at/'
  [ "$(field "$(item queued timed-p1)" priority)" = urgent ]
  [ "$(field "$(item queued timed-p3)" priority)" = urgent ]
  [ "$(field "$(item queued timed-p3)" tags)" = "" ]
  # A (with N) line takes its item's wait, so a time on it is refused like any other marker.
  printf '## Phases\n\n- [ ] 1. One\n- [ ] 2. Two (with 1) (at 2099-01-01 21:00)\n' > "$SANDBOX/bad.md"
  run "$AQ" add --plan "$SANDBOX/bad.md" --project level --slug bad --dry-run
  assert_failure
  assert_output --partial "phase 2: a (with 1) line takes the wait of phase 1's item; mark that line"
}

@test "add --plan carries a phase line's needs, size and start tags onto its item, and refuses a gate it cannot carry (ar-11450, ar-11986)" {
  cat > "$SANDBOX/tagged.md" <<'EOF'
## Phases

- [ ] P1 Build the thing
- [ ] P2 Restart the server (independent) #size/s #needs/cluster #at/2099-01-01/2100
EOF
  run "$AQ" add --plan "$SANDBOX/tagged.md" --project level --dry-run
  assert_success
  assert_line --regexp '^would queue tagged-p2	phases 2	after -	at:2099-01-01T21:00 [a-z]+	needs:cluster$'
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/tagged.md" --project level
  assert_success
  assert_equal "$("$AQ" show tagged-p2 --json | jq -r '.tags')" "needs:cluster size/s at/2099-01-01/2100"
  [ -n "$("$AQ" show tagged-p2 --json | jq -r '.hold // empty')" ]
  # NEGATIVE CONTROL: the untagged phase carries neither.
  [ "$(field "$(item queued tagged-p1)" tags)" = "" ]
  printf '## Phases\n\n- [ ] 1. One\n- [ ] 2. Two (independent) #after/ar-7\n' > "$SANDBOX/gated.md"
  run "$AQ" add --plan "$SANDBOX/gated.md" --project level --slug gated --dry-run
  assert_failure
  assert_output --partial "phase 2: #after/ar-7 is a board gate add --plan does not carry onto the phase's item"
}

@test "bump to urgent names an after: hold and the set that lifts it, and never lifts it" {
  "$AQ" add --project game --slug first "first"
  legacy second "after: first" --project game "second"
  run "$AQ" bump second urgent
  assert_success
  assert_output --partial "second -> urgent"
  assert_output --partial "second is held after first: it starts when that lands; agent-queue set second after= runs it now"
  [ "$(field "$(item queued second)" after)" = first ]
  # NEGATIVE CONTROL: no after:, or a bump below urgent, says nothing more.
  run "$AQ" bump first urgent
  assert_output "first -> urgent"
  run "$AQ" bump second high
  assert_output "second -> high"
  # An after: that released leaves a pr: hold, which bump does not name (ar-39 review).
  "$AQ" move first done --status ok >/dev/null
  sed -i '/^from: /i tags: pr:Org/game#11' "$(item queued second)"
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  gh_script "cat \"$SANDBOX/pr-\$3\""
  echo CLOSED > "$SANDBOX/pr-11"
  [[ "$("$AQ" show second --json | jq -r .hold)" == "pr:Org/game#11 closed unmerged"* ]]
  run "$AQ" bump second urgent
  assert_output "second -> urgent"
}

@test "add --plan writes nothing when a slug is taken, and refuses what it cannot expand" {
  plan_fixture
  "$AQ" add --project game --slug my-plan-p6 "already queued by hand" >/dev/null
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game
  assert_failure
  assert_output --partial "already in the queue: my-plan-p6 (nothing was added)"
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 1 ]
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game --slug other "a task too"
  assert_failure
  assert_output --partial "pass no task with it"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game --slug other --mode plan
  assert_failure
  printf '# no checklist\n' > "$SANDBOX/empty.md"
  run "$AQ" add --plan "$SANDBOX/empty.md" --project game
  assert_failure
  assert_output --partial "no unchecked phase"
  run "$AQ" add --plan "$SANDBOX/missing.md" --project game
  assert_failure
  run "$AQ" add --project game --dry-run "a task"
  assert_failure
  assert_output --partial "--dry-run and --check go with --plan"
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 1 ]
}

@test "add --plan keeps each open phase a live item holds, under any slug, and queues the rest after it; an item on no open phase refuses nothing (ar-8003)" {
  plan_fixture
  # mine names ticked phase 1, so it holds no open phase and is not in the way
  "$AQ" add --project game --slug mine --running "phase 1 of $SANDBOX/my-plan.md" >/dev/null
  # queued by hand from the plan's copy in another directory: the file name matches, so by-hand holds phase 2
  "$AQ" add --project game --slug by-hand "Phase 2 of /home/x/.agent/plans/game/my-plan.md" >/dev/null
  AGENT_QUEUE_ITEM=mine run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game --dry-run
  assert_success
  assert_output --partial "kept by-hand, which holds phase 2 of"
  refute_output --partial "would queue my-plan-p2"
  assert_line --partial "would queue my-plan-p4	phases 4 5	after by-hand"
  # A phase promoted from its board row runs under the row's id, its add_plan brief on line 3 under the row
  # title (ar-8087): it holds phases 4 and 5, so only phase 6 is queued, after it.
  "$AQ" add --project game --slug gm-77 "$(printf 'feat(x): fourth thing (P4)\nwas: #agent P4\nPhases 4 and 5 of the plan %s: Fourth thing.' "/home/x/.agent/plans/game/my-plan.md")" >/dev/null
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game
  assert_success
  assert_output --partial "kept gm-77, which holds phases 4 and 5 of"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued | grep -E -- "-my-plan-p[24]\.md$")" ]
  assert_equal "$("$AQ" show my-plan-p6 --json | jq -r .hold)" "after gm-77"
  # Run again: every open phase is held now, so nothing is added.
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game --dry-run
  assert_failure 9
  assert_output --partial "nothing was added: the phases of"
}

@test "add --plan: a canary replaying a phase's task holds no phase of the plan, and an item by hand still does" {
  plan_fixture
  # add refuses --from canary now (ar-12170), so the history item is written as the deleted canary command wrote it
  mkdir -p "$AGENT_QUEUE_DIR/queued"
  printf '%s\n' 'slug: canary-replay' 'project: game' 'mode: oneshot' 'priority: low' 'from: canary' 'queued: 2026-11-10T00:00:00Z' --- \
    "Plan my-plan P2 ($SANDBOX/my-plan.md): Phase 2 of $SANDBOX/my-plan.md" > "$AGENT_QUEUE_DIR/queued/20261110-000000-canary-replay.md"
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game --dry-run
  assert_success
  assert_line --partial "would queue my-plan-p2	phases 2	after -"
  refute_output --partial "kept canary-replay"
  # negative control: the same task queued by hand holds phase 2 (a brief's path is read up to the first space, so the plan's copy
  # in another directory, as a promoted row or a hand add carries it, not the spaced sandbox)
  "$AQ" add --project game --slug by-hand "Phase 2 of /home/x/.agent/plans/game/my-plan.md" >/dev/null
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game --dry-run
  assert_success
  assert_output --partial "kept by-hand, which holds phase 2"
  refute_output --partial "would queue my-plan-p2"
  # fleet-sessions reads the same (Item::holds_plan in src/queue/owners.rs, its canary case tested there)
}

@test "add --plan resumes a chain an earlier add left part way, and still refuses a chain already whole" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  printf '# pp\n\n## Phases\n\n- [ ] 1. one\n- [ ] 2. two (independent)\n' > "$SANDBOX/pp.md"
  AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/pp.md" --project level --from shepherd --priority low >/dev/null
  # negative control: the whole chain is queued, so a second add refuses and writes nothing
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/pp.md" --project level --from shepherd --priority low
  assert_failure 9; assert_output --partial "nothing was added: the phases of $SANDBOX/pp.md are on the board or in the queue already"
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 2 ]
  # The plan grew to a chain of four, and an add from before the queue held no gated work left its
  # first two items queued, pp-p2 after pp-p1 (it stopped on a lock it timed out on, ar-2922).
  chain_plan pp
  sed -i '/^from: /i after: pp-p1' "$(item queued pp-p2)"
  # a kept item queued with other phases than the plan gives it now is refused, nothing added
  "$AQ" set pp-p2 phases=3 >/dev/null
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/pp.md" --project level --from shepherd --priority low
  assert_failure; assert_output --partial "pp-p2 is queued with other phases than"
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 2 ]
  # but a chain slug that claims no phase (no phases: line, ar-8409) is the item of the phase its slug stands for: kept, not refused,
  # unless its task names another phase of the plan
  sed -i '/^phases: /d' "$(item queued pp-p2)"
  sed -i 's/Phase 2 of/Phase 1 of/' "$(item queued pp-p2)"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/pp.md" --project level --from shepherd --priority low
  assert_failure; assert_output --partial "pp-p2 is queued with other phases than"
  sed -i 's/Phase 1 of/Phase 2 of/' "$(item queued pp-p2)"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/pp.md" --project level --from shepherd --priority low
  assert_success
  assert_output --partial "kept pp-p1, queued by an earlier add of"
  assert_output --partial "kept pp-p2, queued by an earlier add of"
  # The rest are rows, each gated on the row before it (ar-10518).
  r2="$(field "$(item queued pp-p2)" row)"; r2="${r2#*:}"
  assert_line --regexp "^held pp-p3 -> level:lv-[0-9]+ \(#after/$r2\)$"
  assert_line --regexp '^held pp-p4 -> level:lv-[0-9]+ \(#after/lv-[0-9]+\)$'
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 2 ]
}

# A phase session splits its phase: it writes the new line under its own and queues it with --phase in the
# same command, never through the outbox (planning.md, Found work:; ar-8003 lost hours twice to that wait).
@test "add --plan --phase: a phase a running session splits off is queued at once, after that session's item, and its own plan is left as it is (ar-8003)" {
  story_notes
  P="$SANDBOX/split.md"
  printf '# S\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P2 two\n- [ ] P3 three\n' > "$P"
  "$AQ" add --running --project level --slug split-p2 "Phase 2 of the plan $P: two." >/dev/null
  "$AQ" set split-p2 "plan=$P" phases=2 >/dev/null
  "$AQ" add --project level --slug split-p3 --after split-p2 "Phase 3 of the plan $P: three." >/dev/null
  "$AQ" set split-p3 "plan=$P" phases=3 >/dev/null
  own="$HOME/.claude/plans/split-p2.md"
  mkdir -p "${own%/*}"
  printf '# my part of %s\n\n## Phases\n\n- [ ] build P2\n' "$P" > "$own"
  # The session splits P2: P4 and P5 go under its line, each naming the phase it needs, P3 still waits at the end.
  printf '# S\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P2 two\n- [ ] P4 the half P2 leaves (after 2; needs the split of P2)\n- [ ] P5 after P4 (after 4; needs the half)\n- [ ] P3 three\n' > "$P"
  run "$AQ" add --project level --phase P4 "a task"
  assert_failure; assert_output --partial "--phase goes with --plan"
  AGENT_QUEUE_ITEM=split-p2 run "$AQ" add --plan "$P" --project level --phase P9
  assert_failure; assert_output --partial "has no open phase 9"
  AGENT_QUEUE_ITEM=split-p2 run "$AQ" add --plan "$P" --project level --phase P3
  assert_failure 9; assert_output --partial "named by --phase are on the board or in the queue already"
  # P5 alone would wait on split-p4, which no item holds and --phase does not name: refused, nothing written.
  AGENT_QUEUE_ITEM=split-p2 run "$AQ" add --plan "$P" --project level --phase P5
  assert_failure; assert_output --partial "waits on split-p4, the item of an open phase no item holds"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued | grep -- "-split-p5\.md$")" ]
  AGENT_QUEUE_ITEM=split-p2 run "$AQ" add --plan "$P" --project level --phase P4,P5
  assert_success
  assert_output --partial "kept split-p2, this session's own item"
  assert_output --partial "kept split-p3, queued by an earlier add of"
  # Each is a row gated on the row before: P4 on the session's own, P5 on P4's (ar-10518).
  r2="$(field "$(item running split-p2)" row)"; r2="${r2#*:}"
  assert_line --regexp "^held split-p4 -> level:(lv-[0-9]+) \(#after/$r2\)$"
  assert_line --regexp '^held split-p5 -> level:lv-[0-9]+ \(#after/lv-[0-9]+\)$'
  # The session still works P2, so its own plan is not turned into a pointer.
  [ ! -e "$own.queued" ]
  run grep -c '^- \[ \] build P2$' "$own"
  assert_output 1
}

@test "add --plan --dry-run starts nothing, even when some of its phases are already queued; the same add without it starts them (ar-7328)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  printf '# pp\n\n## Phases\n\n- [ ] 1. one\n- [ ] 2. two (independent)\n' > "$SANDBOX/pp.md"
  AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/pp.md" --project level --from shepherd --priority high >/dev/null
  # the plan grew: two phases are kept as queued, two are new
  chain_plan pp
  sed -i '/^from: /i after: pp-p1' "$(item queued pp-p2)"
  # a hand add, so the start guard (the hand caller) is open and only --dry-run can stop it
  unset AGENT_CALLER_FAKE; export CLAUDE_CODE_ENTRYPOINT=cli
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --plan "$SANDBOX/pp.md" --project level --from human --priority high --dry-run
  assert_success
  assert_output --partial "kept pp-p1, queued by an earlier add of"
  refute_asked start
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 2 ]
  # NEGATIVE CONTROL: the same add without --dry-run still starts the kept phase
  run "$AQ" add --plan "$SANDBOX/pp.md" --project level --from human --priority high
  assert_success
  assert_asked 'start pp-p1'
}

# ar-2922: the add took the lock once per phase and gave up on the first busy one, so one busy queue left P1 only.
@test "add --plan waits on a held lock and queues every phase once it frees; one that never frees exits 75, not 1" {
  printf '# wl\n\n## Phases\n\n- [ ] 1. one\n- [ ] 2. two (independent)\n- [ ] 3. three (independent)\n' > "$SANDBOX/wl.md"
  mkdir -p "$AGENT_QUEUE_DIR"
  # The add's stderr is a fifo opened read-write here, so the first lock miss it reports is the event
  # the lock is freed on: no sleep, and a writer that never reports fails the read's timeout.
  mkfifo "$SANDBOX/err.fifo"
  exec 6<> "$SANDBOX/err.fifo"
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  AGENT_QUEUE_LOCK_WAIT=1 AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/wl.md" --project game --from shepherd --priority low \
    > "$SANDBOX/add.out" 2> "$SANDBOX/err.fifo" 9>&- 6>&- &
  WRITER=$!
  read -t 20 -r -u 6 line
  [[ "$line" == *"locked by another writer"* ]]
  flock -u 9
  wait "$WRITER" || { cat "$SANDBOX/add.out"; timeout 1 cat <&6; false; }
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 3 ]
  # negative control: a lock that never frees writes nothing and exits 75, not 1 (before: 1, "queued 0 of 3")
  printf "# w2\n\n## Phases\n\n- [ ] 1. one\n- [ ] 2. two (independent)\n" > "$SANDBOX/w2.md"
  flock 9
  AGENT_QUEUE_LOCK_WAIT=1 AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/w2.md" --project game --from shepherd --priority low 9>&-
  assert_failure 75
  assert_output --partial "the queue is busy; adding the plan again (1 of 6 tries)"
  assert_output --partial "run the same add again"
  flock -u 9
  exec 9>&- 6>&-
}

# ar-9990: agent-queue plan-approved's add filled the hook's 120 s timeout on a busy queue (6 tries of two LOCK_WAITs), so the
# hook was killed with nothing told or logged. Now it tries twice, tells the session and logs each outcome.
@test "plan-approved on a locked queue gives up after two tries, tells the session and logs timed out; freed, it logs filed" {
  printf '# hk\n\n## Phases\n\n- [ ] 1. one\n- [ ] 2. two (independent)\n' > "$SANDBOX/hk.md"
  mkdir -p "$AGENT_QUEUE_DIR" "$HOME/.config/shared-hooks" "$SANDBOX/aq"
  printf '#!/bin/sh\nexec "%s" "$@"\n' "$AQ" > "$SANDBOX/aq/agent-queue"
  chmod +x "$SANDBOX/aq/agent-queue"
  hook() {
    jq -nc --arg f "$SANDBOX/hk.md" --arg c "$REPO" '{session_id: "s-1", cwd: $c, tool_name: "ExitPlanMode", tool_response: {filePath: $f}}' \
      | PROJECT_MAP_FILE="$AGENT_QUEUE_PROJECT_MAP" PATH="$SANDBOX/aq:$PATH" AGENT_QUEUE_LOCK_WAIT=1 "$AQ" plan-approved 9>&-
  }
  LOG="$HOME/.agent/plans/approved-chains.jsonl"
  exec 9> "$AGENT_QUEUE_DIR/.lock"
  flock 9
  run hook
  assert_success
  assert_output --partial 'was not queued: agent-queue gave up'
  assert_output --partial 'the queue stayed locked'
  assert_output --partial 'fleet-dispatch reap files it'
  run jq -c '[.outcome, .open, .rc, .project]' "$LOG"
  assert_output $'["started",2,null,"game"]\n["timed out",2,75,"game"]'
  # two tries, not six: each logs at least one lock miss, so six tries would leave six or more
  [ "$(wc -l < "$AGENT_QUEUE_DIR/lock-miss.jsonl")" -lt 6 ] || fail "misses: $(wc -l < "$AGENT_QUEUE_DIR/lock-miss.jsonl")"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ]
  flock -u 9
  exec 9>&-
  run hook
  assert_success
  assert_output --partial 'the chain of'
  run jq -c 'select(.outcome == "filed") | [.open, .rc]' "$LOG"
  assert_output '[2,0]'
  [ "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" -eq 2 ]
}

@test "a 1b sub-phase takes no place: items keep their phase numbers, and an open 1b is an item by its label (ar-11893)" {
  plan_fixture
  run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game --dry-run
  assert_line --regexp '^would queue my-plan-p6	phases 6	after my-plan-p4$'
  # Someone adds a 1b under the landed phase 1 after the items were queued, and phase 5 lands. By
  # position 5 would now be "4. Fourth" and 6 would be "5. Fifth", ticked: p6 would close, never worked.
  sed -i 's/^- \[x\] 1\. Landed thing: details/&\n- [x] 1b. Follow-up of phase 1 (#7)/; s/^- \[ \] 5\. Fifth/- [x] 5. Fifth/' "$SANDBOX/my-plan.md"
  # NEGATIVE CONTROL: by position this list would be [1,2,3,4,5,6,7] and p6 would read ticked.
  [ "$("$AQ" store plan-phase-list -- "$SANDBOX/my-plan.md" | jq -c 'map(.n)')" = '[1,"1b",2,3,4,5,6]' ]
  # An open 1b is a queue item of its own (`phases: 1b`), phase 2 keeps its number, and a phase
  # that names it waits on its item (ar-11893: hc-2407 started before its P1b ran).
  printf '## Phases\n\n- [x] 1. One (#1)\n- [ ] 1b. Follow-up\n- [ ] 2. Two (after 1b; needs the follow-up)\n' > "$SANDBOX/sub.md"
  run "$AQ" add --plan "$SANDBOX/sub.md" --project game --slug sub --dry-run
  assert_success
  refute_output --partial "skipped open sub-phase"
  assert_line --regexp '^would queue sub-p1b	phases 1b	after -$'
  assert_line --regexp '^would queue sub-p2	phases 2	after sub-p1b$'
  assert_output --partial "Phase 1b of the plan $SANDBOX/sub.md: Follow-up. Read the plan whole"
  # A `P3a` / `P3b` label is a sub-phase too (ar-4970): by position the open P3b was 4, the same as
  # the P4 after it, and the add refused the whole plan with "two phases carry the same number".
  # NEGATIVE CONTROL: before the fix this list read [1,2,3,4,4] and the add below failed.
  printf '## Phases\n\n- [x] P1 One (#1)\n- [ ] P2 Two\n- [x] P3a Three A (#2)\n- [ ] P3b Three B\n- [ ] P4 Four (after 2; needs two)\n' > "$SANDBOX/letter.md"
  [ "$("$AQ" store plan-phase-list -- "$SANDBOX/letter.md" | jq -c 'map(.n)')" = '[1,2,"3a","3b",4]' ]
  run "$AQ" add --plan "$SANDBOX/letter.md" --project game --slug letter --dry-run
  assert_success
  assert_line --regexp '^would queue letter-p2	phases 2	after -$'
  assert_line --regexp '^would queue letter-p3b	phases 3b	after -$'
  assert_line --regexp '^would queue letter-p4	phases 4	after letter-p2$'
  # Names that only look like a label are phases with a place: `P2P sync`, `3D models`, `2D. Layout`.
  printf '## Phases\n\n- [ ] P2P sync\n- [ ] 3D models\n- [ ] 2D. Layout\n' > "$SANDBOX/look.md"
  [ "$("$AQ" store plan-phase-list -- "$SANDBOX/look.md" | jq -c 'map(.n)')" = '[1,2,3]' ]
}

# The stub that replaces a session's own plan names the phase the add queued, not the plan's first open one
# (ar-10606: queuing P117 wrote "Phase 89" into ar-8090's plan while the item read phases 117).
@test "add --plan --phase from a session that is not working a phase: its own plan becomes a stub at the phase it queued, not the plan's first open phase (ar-10606)" {
  story_notes
  P="$SANDBOX/big.md"
  printf '# B\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P89 eighty-nine\n- [ ] P117 one-seventeen\n' > "$P"
  "$AQ" add --running --project level --slug sess "queue the rest of big.md" >/dev/null
  own="$HOME/.claude/plans/sess.md"
  mkdir -p "${own%/*}"
  printf '# my own plan\n\n## Phases\n\n- [ ] queue it\n' > "$own"
  AGENT_QUEUE_ITEM=sess run "$AQ" add --plan "$P" --project level --phase P117
  assert_success
  assert_output --partial "now points at phase 117 of"
  grep -qx "Phase 117 of $P" "$own"
  run grep -c "^Phase 89 " "$own"
  assert_output 0
  [ -e "$own.queued" ]
}

# A phase session finds work its plan needs and adds it as a phase line (planning.md, Found work:): the add
# again keeps what is filed, files the new line once and gates the phase that names it on that line's row.
@test "add --plan on a filed chain, from a dispatched phase's own session: the new phase line is queued on the row it takes, held on its item, and the later phase's row waits on it (ar-6672)" {
  story_notes
  echo 20 > "$NOTES_FIXTURE/story.seq"
  P="$SANDBOX/mid.md"
  printf '# M\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P2 two\n- [ ] P4 fix what P2 found, takes lv-50 (after 2; needs what P2 found)\n- [ ] P3 three (after 4; needs the fix P4 lands)\n' > "$P"
  "$AQ" add --running --project level --row lv-5 --slug mid-p2 "Phase 2 of the plan $P: two." >/dev/null
  "$AQ" set mid-p2 "plan=$P" phases=2 origin=run >/dev/null
  board() {
    jq -n --arg p "$P" '{rows: ([{project: "level", owner: "agent", id: "lv-9", state: "open", tags: ["after/lv-5"],
      details: ["Phase 3 of the plan \($p): three."]}, {project: "level", profile: "bnb", owner: "agent", id: "lv-50", state: "open", tags: [], details: ["the blocker"]}] + $ARGS.positional), done: []}' \
      --jsonargs "$@" > "$NOTES_FIXTURE/board.json"
  }
  board
  AGENT_QUEUE_ITEM=mid-p2 run "$AQ" add --plan "$P" --project level --priority normal --dry-run
  assert_success
  assert_line --partial 'would queue mid-p4	phases 4	after mid-p2	takes lv-50'
  assert_line 'would gate row lv-9 (mid-p3) on after/<row of mid-p4>'
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_QUEUE_ITEM=mid-p2 run "$AQ" add --plan "$P" --project level --priority normal
  assert_success
  assert_output --partial "kept mid-p2, this session's own item"
  # The new phase takes the open row lv-50 and is queued on it, held on P2's item: no stand-in row beside it.
  assert_equal "$("$AQ" show mid-p4 --json | jq -r '"\(.state)|\(.row)|\(.hold)"')" "queued|level:lv-50|after mid-p2"
  assert_output --partial "kept mid-p3 on its board row lv-9"
  assert_line 'gated row lv-9 (mid-p3) on after/lv-50'
  # lv-9 has no profile, so the tag call carries none (a tab-split read once shifted the lane into it).
  run grep -x 'notes ptask level --owner agent tag --add after/lv-50 lv-9' "$NOTES_FIXTURE/calls.log"
  assert_success
  # No row: not for the new phase, the plan, or the phases already filed.
  run grep -c ' add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # Run again with lv-50 held on the board: it files nothing twice (the taken row keeps its own brief, so
  # the rerun puts the same gate on it again, which changes nothing).
  board "$(jq -nc '{project: "level", profile: "bnb", owner: "agent", id: "lv-50", state: "open", tags: ["after/lv-5"], details: ["the blocker"]}')"
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_QUEUE_ITEM=mid-p2 run "$AQ" add --plan "$P" --project level --priority normal
  run grep -c ' add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# A row filed for phases joined by (with N) holds them all; once the plan splits them and a partner gets its own
# row, the next add narrows the joined row instead of refusing the whole plan (ar-10460 held P124-127, ar-10497).
# Each line carries the id of the row it is (ar-11368): the split moves P3's mark to its own row.
@test "add --plan narrows a row filed for joined phases once the plan splits them and a partner has its own row; a dropped phase on no row refuses, naming the row and its fix (ar-10497)" {
  story_notes
  echo 20 > "$NOTES_FIXTURE/story.seq"
  P="$SANDBOX/split.md"
  split() { printf '# Split\n\n## Phases\n\n- [x] P1 one (#1)\n- [ ] P2 two <!-- row:lv-9 -->\n- [ ] P3 three <!-- row:%s -->\n- [ ] P4 four\n' "$1" > "$P"; }
  split lv-9
  board() {
    jq -n --arg p "$P" '{rows: ([{project: "level", owner: "agent", id: "lv-9", state: "open", tags: ["after/lv-5"],
      text: "two; three (P2+3, Split) #after/lv-5", details: ["Phases 2 and 3 of the plan \($p): two; three. Read the plan whole.", "item: split-p2"]}] + $ARGS.positional), done: []}' \
      --jsonargs "$@" > "$NOTES_FIXTURE/board.json"
  }
  # Phase 3 is on the joined row and the plan queues phase 2 alone, and no other row or item has phase 3: nothing is written.
  board
  run "$AQ" add --plan "$P" --project level --priority normal
  assert_failure
  assert_output --partial "row lv-9 holds phases 2 3 of $P, which gives split-p2 phases 2 now, and phase(s) 3 it would drop are on no other row or item"
  assert_output --partial "narrow it: notes ptask level --owner agent edit lv-9 --allow-unbriefed --brief"
  run grep -cE ' (add|edit) ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # Phase 3 has its own row now: the joined row is narrowed to phase 2, both rows are kept, and phase 4 is queued.
  split lv-10
  board "$(jq -nc --arg p "$P" '{project: "level", owner: "agent", id: "lv-10", state: "open", tags: ["after/lv-9"], text: "three (P3, Split) #after/lv-9", details: ["Phase 3 of the plan \($p): three."]}')"
  run "$AQ" add --plan "$P" --project level --priority normal --dry-run
  assert_success
  assert_line "would narrow row lv-9 (split-p2) from phases 2 and 3 to 2 of $P"
  assert_line --partial 'would queue split-p4	phases 4'
  run grep -c ' edit ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run "$AQ" add --plan "$P" --project level --priority normal
  assert_success
  assert_output --partial "narrowed row lv-9 (split-p2) from phases 2 and 3 to 2 of $P"
  assert_output --partial "kept split-p2 on its board row lv-9"
  assert_output --partial "kept split-p3 on its board row lv-10"
  refute_output --partial "holds phases"
  [ "$("$AQ" show split-p4 --json | jq -r .state)" = queued ]
  # The brief the plan gives phase 2 alone replaces the joined one, its other lines stay, and the P label follows.
  run grep -F "edit lv-9 --allow-unbriefed --brief=goal: two" "$NOTES_FIXTURE/calls.log"
  assert_success
  run grep -F "Phase 2 of the plan $P: two. Read the plan whole, then do ONLY this phase" "$NOTES_FIXTURE/calls.log"
  assert_success
  run grep -Fx "item: split-p2" "$NOTES_FIXTURE/calls.log"
  assert_success
  run grep -Fx "notes ptask level --owner agent edit lv-9 --text=two; three (P2, Split) #after/lv-5" "$NOTES_FIXTURE/calls.log"
  assert_success
  # A joined brief split over two detail lines: the scan reads it, but no one line can be swapped, so the add
  # refuses before it writes anything instead of rewriting the brief unchanged and calling it narrowed.
  "$AQ" move split-p4 done --status cancelled >/dev/null
  jq --arg p "$P" '.rows[0].details = ["Phases 2 and 3 of the plan", "\($p): two; three."]' "$NOTES_FIXTURE/board.json" > "$SANDBOX/b.json" && mv "$SANDBOX/b.json" "$NOTES_FIXTURE/board.json"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --plan "$P" --project level --priority normal
  assert_failure
  assert_output --partial "row lv-9 holds phases 2 3 of $P, which gives split-p2 phases 2 now, and no one detail line of the row names those phases"
  refute_output --partial "narrowed row"
  run grep -cE ' (add|edit) ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# recut_plan <file> <P3 line> -- the plan as re-cut: P2 is new work, and P3 carries the words P2 had.
recut_plan() {
  printf '# Recut\n\n## Phases\n\n- [x] one (#1)\n- [ ] draw the hub page\n- [ ] %s\n- [ ] measure the queue lag again\n' "$2" > "$1"
}

# recut_brief <file> <N> <title> -- the brief add --plan writes for one phase.
recut_brief() { printf 'Phase %s of the plan %s: %s. Read the plan whole, then do ONLY this phase, to merged.' "$2" "$1" "$3"; }

# ar-11367: a phase line names its board row, so nothing has to match its words.
@test "add --plan ends each phase line in its board row's id, puts back one a rewrite lost, and writes none on --dry-run (ar-11367)" {
  story_notes
  echo 20 > "$NOTES_FIXTURE/story.seq"
  P="$SANDBOX/recut.md"
  recut_plan "$P" "port the writer"
  cp "$P" "$SANDBOX/before.md"
  run "$AQ" add --plan "$P" --project level --priority normal --dry-run
  assert_success
  cmp "$P" "$SANDBOX/before.md"
  touch -d '2026-01-02 03:04:05' "$P"
  run "$AQ" add --plan "$P" --project level --priority normal
  assert_success
  run cat "$P"
  assert_line -- "- [x] one (#1)"
  assert_line -- "- [ ] draw the hub page <!-- row:lv-20 -->"
  assert_line -- "- [ ] port the writer <!-- row:lv-21 -->"
  assert_line -- "- [ ] measure the queue lag again <!-- row:lv-22 -->"
  assert_equal "$(date -r "$P" +%F)" 2026-01-02
  # A rewrite that lost one id: the same add has nothing to file and writes it again.
  cp "$P" "$SANDBOX/after.md"
  sed -i 's/ <!-- row:lv-21 -->//' "$P"
  run "$AQ" add --plan "$P" --project level --priority normal
  assert_failure 9
  assert_output --partial "nothing was added"
  cmp "$P" "$SANDBOX/after.md"
}

# ar-11368: a row or item is placed by the line that carries its id, never by its words. One no line carries
# stands at the phases it was filed for, and the add marks that line with its id.
@test "add --plan follows a row whose marked line moved, and keeps one whose id no line carries at its filed phase (ar-11368)" {
  story_notes
  echo 20 > "$NOTES_FIXTURE/story.seq"
  P="$SANDBOX/recut.md"
  # lv-5 was filed as P2; a line went in above it, so its mark sits on P3 now.
  printf '# Recut\n\n## Phases\n\n- [x] one (#1)\n- [ ] draw the hub page\n- [ ] port the writer <!-- row:lv-5 -->\n' > "$P"
  board() {
    jq -n --arg old "$(recut_brief "$P" 2 "port the writer")" --argjson more "${1:-[]}" '
      {rows: ([{project: "level", owner: "agent", id: "lv-5", state: "open", section: "tasks", tags: [], text: "lv-5", details: [$old]}] + $more), done: [], waiting: []}' > "$NOTES_FIXTURE/board.json"
  }
  board
  run "$AQ" add --plan "$P" --project level --priority normal --dry-run
  assert_success
  assert_line "would move row lv-5 (recut-p3) from phases 2 to 3 of $P"
  assert_line --partial 'would queue recut-p2	phases 2'
  refute_output --partial 'would queue recut-p3'
  # A row filed for P2 whose mark is gone stands at P2: no second row is filed for it, and the add marks P2.
  board "$(jq -nc --arg d "$(recut_brief "$P" 2 "draw the hub page")" '[{project: "level", owner: "agent", id: "lv-9", state: "open", section: "tasks", tags: [], text: "lv-9", details: [$d]}]')"
  run "$AQ" add --plan "$P" --project level --priority normal --dry-run
  assert_success
  refute_output --partial 'would queue recut-p2'
  refute_output --partial "no line of it carries"
}

@test "add --plan files no item or row for a phase whose board row is done, its box open and its item failed; a phase after it starts at once (ar-11112)" {
  story_notes
  echo 20 > "$NOTES_FIXTURE/story.seq"
  P="$SANDBOX/merged.md"
  merged() { printf '# Merged\n\n## Phases\n\n- [x] one (#1)\n- [ ] port the reader <!-- row:%s -->\n- [ ] port the writer (after 2; needs the reader)\n- [ ] flip every remote over\n' "$1" > "$P"; }
  merged lv-5
  # P2 merged from another host, whose ok close never reached this store: the item here reads failed.
  d="$AGENT_QUEUE_DIR/done/2026-12-21"; mkdir -p "$d"
  printf 'slug: merged-p2\nproject: level\nmode: oneshot\nrow: level:lv-5\nplan: %s\nphases: 2\nstatus: failed\nend_reason: stopped\nfinished: 2026-12-21T22:17:12Z\n---\n%s\n' \
    "$P" "$(recut_brief "$P" 2 "port the reader")" > "$d/20261221-140000-merged-p2.md"
  # lv-6 is done too, but no line carries its id: it says nothing of the P4 there now.
  done_board() { # <open rows, a JSON list>
    jq -n --argjson rows "$1" --arg two "$(recut_brief "$P" 2 "port the reader")" --arg lost "$(recut_brief "$P" 4 "measure the queue lag")" '
      def row($id; $d): {project: "level", owner: "agent", id: $id, state: "done", section: "done", tags: [], prs: ["BNB/x#2"], text: $id, details: [$d]};
      {rows: $rows, done: [row("lv-5"; $two), row("lv-6"; $lost)], waiting: []}' > "$NOTES_FIXTURE/board.json"
  }
  done_board '[]'
  # NEGATIVE CONTROLS: --repeat files it again, and so does an add on a board with no done row.
  run "$AQ" add --plan "$P" --project level --priority normal --repeat --dry-run
  assert_success
  assert_line --partial 'would queue merged-p2	phases 2'
  jq '.done = []' "$NOTES_FIXTURE/board.json" > "$SANDBOX/b.json" && mv "$SANDBOX/b.json" "$NOTES_FIXTURE/board.json"
  run "$AQ" add --plan "$P" --project level --priority normal --dry-run
  assert_success
  assert_line --partial 'would queue merged-p2	phases 2'
  # An open row filed again for the phase, its id on the line now, outranks its done one: it is kept, not skipped.
  merged lv-8
  done_board "$(jq -nc --arg d "$(recut_brief "$P" 2 "port the reader")" '[{project: "level", owner: "agent", id: "lv-8", state: "open", section: "tasks", tags: [], text: "lv-8", details: [$d]}]')"
  run "$AQ" add --plan "$P" --project level --priority normal --dry-run
  assert_success
  assert_output --partial "kept merged-p2 on its board row lv-8"
  merged lv-5
  done_board '[]'
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --plan "$P" --project level --priority normal
  assert_success
  assert_output --partial "skipped phase 2 of merged.md already landed on row lv-5; tick its box in $P"
  # One row each for P3 and P4, none for P2.
  run grep -c ' ptask level --owner agent add ' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-merged-p2*.md 2>/dev/null)" ] || fail "the merged phase was queued again"
  for n in 3 4; do
    [ "$("$AQ" show "merged-p$n" --json | jq -r '.state + " " + (.after // "")')" = "queued " ] || fail "merged-p$n is held or not queued"
  done
}

@test "a plan phase after a live item with an open PR waits for it to close ok, a check or build phase alike; closed failed it is a dead hold (ar-10426)" {
  stack_gh
  printf '# P\n' > "$SANDBOX/p.md"
  "$AQ" add --project game --slug base --running "a"
  legacy second "after: base" --project game "Phase 2 of the plan $SANDBOX/p.md: b"
  legacy chk "after: base" --project game --title "check(game): measure live" "Phase 3 of the plan $SANDBOX/p.md: measure live"
  legacy hand "after: base" --project game "b, once base lands"
  [ "$(field "$(ls "$AGENT_QUEUE_DIR"/queued/*-chk.md)" type)" = check ]
  # open_pr: is what agent-land records while the PR is open. It is no base: every dependent waits for the merge.
  "$AQ" set base open_pr=Org/game#7
  for s in second chk hand; do
    run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"$s\") | \"\\(.hold) \\(.stacked_on // \"none\")\"'"
    assert_output "after base none"
  done
  [ "$("$AQ" next --json | jq -r '.slug // ""')" != second ]
  # The add under way waits the same: a --running phase after it is refused.
  run "$AQ" add --project game --slug b2 --running --after base "Phase 4 of the plan $SANDBOX/p.md: c"
  assert_failure
  assert_output --partial "b2 waits on after base"
  # NEGATIVE CONTROL: the landing releases the phase.
  "$AQ" move base done --status ok
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | \"[\\(.hold // \"\")] \\(.stacked_on // \"none\")\"'"
  assert_output "[] none"
  # A dependency that closed failed is a dead hold, whatever it recorded.
  "$AQ" add --project game --slug base2 --running "a2"
  "$AQ" set base2 open_pr=Org/game#7
  legacy third "after: base2" --project game "Phase 5 of the plan $SANDBOX/p.md: d"
  "$AQ" move base2 done --status failed
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"third\") | .hold'"
  assert_output --partial "after base2 closed failed, dead"
}

@test "gate after/<row-id> stays pending for a plan phase's row while the row's item has an open PR, and clears once the row is done (ar-10426)" {
  stack_gh
  printf '# P\n' > "$SANDBOX/p.md"
  "$AQ" add --project game --slug base --running "a"
  "$AQ" set base row=level:ar-2
  "$AQ" set base open_pr=Org/game#7
  st() { jq -r 'select(.tag == "after/ar-2") | "\(.state)|\(.why)"' <<<"$output"; }
  jq -n --arg d "Phase 2 of the plan $SANDBOX/p.md: b" '{rows: [{id: "ar-1", state: "open", tags: ["after/ar-2"], details: [$d]},
    {id: "ar-2", state: "doing", tags: []}], done: []}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" gate --json --all
  assert_failure 3
  assert_equal "$(st)" "pending|after ar-2 (open)"
  run "$AQ" gate --json after/ar-2
  assert_failure 3
  assert_equal "$(st)" "pending|after ar-2 (open)"
  # NEGATIVE CONTROL: the row closed done clears the gate.
  jq '.rows[1].state = "done"' "$NOTES_FIXTURE/board.json" > "$SANDBOX/b.json" && mv "$SANDBOX/b.json" "$NOTES_FIXTURE/board.json"
  run "$AQ" gate --json after/ar-2
  assert_success
  assert_equal "$(st)" "clear|"
}

@test "an after: on two items that each have an open PR stays held: one worktree has one base (ar-3852)" {
  stack_gh
  echo OPEN > "$SANDBOX/pr-8"
  "$AQ" add --project game --slug base-a --running "a"
  "$AQ" add --project game --slug base-b --running "b"
  "$AQ" set base-a open_pr=Org/game#7
  "$AQ" set base-b open_pr=Org/game#8
  legacy second "after: base-a base-b" --project game "c"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"second\") | \"\\(.hold) \\(.stacked_on // \"none\")\"'"
  assert_output "after base-a base-b none"
}

@test "add --plan files each phase row with a #why/ reason: the plan's --why at its priority, else epic-turn at normal, else none (ar-9450)" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  # phase_add <slug> [<title>]: the notes call that filed <slug>'s row: a queued phase's names its item, a held one's
  # (ar-10518) is known by its title.
  phase_add() { grep -F -- "--detail=item: $1 --" "$NOTES_FIXTURE/calls.log" || grep -F -- "-- $2" "$NOTES_FIXTURE/calls.log"; }
  plan_fixture
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project level --priority normal
  assert_success
  for s in my-plan-p2:Second my-plan-p4:Fourth my-plan-p6:Sixth; do
    [ -n "$(phase_add "${s%:*}" "${s#*:}")" ] || { echo "no row filed for ${s%:*}" >&2; false; }
    grep -qF -- '--why epic-turn --' <<<"$(phase_add "${s%:*}" "${s#*:}")"
  done
  # The plan's own reason wins while the phase keeps the plan's priority; a phase an at: hold lowers to high
  # gets none, as an urgent reason on a high row is one notes refuses.
  : > "$NOTES_FIXTURE/calls.log"
  cat > "$SANDBOX/timed.md" <<'EOF2'
## Phases

- [ ] P1 Build the thing
- [ ] P2 Cut the build (independent) (at 2099-01-01 21:00; the release window)
EOF2
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/timed.md" --project level --priority urgent --why outage
  assert_success
  grep -qF -- '--why outage --' <<<"$(phase_add timed-p1)"
  run phase_add timed-p2
  assert_success
  refute_output --partial '--why'
  # NEGATIVE CONTROL: a plan at high with no --why names no reason, since no high reason fits every phase.
  : > "$NOTES_FIXTURE/calls.log"
  printf '## Phases\n\n- [ ] P1 One\n' > "$SANDBOX/hi.md"
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/hi.md" --project level --priority high
  assert_success
  run phase_add hi-p1
  assert_success
  refute_output --partial '--why'
}

@test "add --plan: a phase inserted mid-list where a finished phase's chain slug sat is filed under a new slug, and only a landed phase is told to tick its box (ar-10705)" {
  local plan="$SANDBOX/mp.md" canon d="$AGENT_QUEUE_DIR/done/2026-12-08"
  canon=$(realpath -m "$plan")
  mkdir -p "$d"
  # done_rec <slug> <phases> <row id> [<pr>]: a done ok item add --plan filed from this plan, on board row <row id>.
  done_rec() {
    local pr=""
    [ -z "${4:-}" ] || pr="pr: $4"$'\n'
    printf 'slug: %s\nproject: game\nmode: oneshot\nstatus: ok\nrow: game:%s\nplan: %s\nphases: %s\n%sfinished: 2026-12-08T10:00:00Z\n---\nPhase %s of the plan %s: %s\n' \
      "$1" "$3" "$canon" "$2" "$pr" "$2" "$canon" "$3" > "$d/20261208-100000-$1.md"
  }
  # The chain was filed when the plan read: the reader, the writer, docs. Then a step went in after the reader,
  # so the writer's item mp-p2 (landed, its box left open) now holds line 3, and mp-p4 (docs) closed ok with no PR.
  mp() { printf '%s\n' '# mp' '' '## Phases' '' '- [x] the reader' "- [ ] a new step$1" '- [ ] the writer <!-- row:gm-2 -->' '- [ ] docs <!-- row:gm-4 -->' > "$plan"; }
  mp ' <!-- row:gm-9 -->'
  done_rec mp-p4 4 gm-4
  # NEGATIVE CONTROL: an mp-p2 whose row the line at 2 carries is that phase's own item: no new slug, refused as
  # finished, and with no PR it landed nothing, so no box is named to tick.
  done_rec mp-p2 2 gm-9
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$plan" --project game --dry-run
  assert_success
  assert_line --partial "skipped mp-p2 already finished ok"
  refute_output --partial "mp-p2-2"
  refute_line --regexp "skipped mp-p[24] .*tick its box"
  mp ''
  done_rec mp-p2 2 gm-2 'BNB/x#2'
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$plan" --project game
  assert_success
  assert_output --partial "phase 2 of mp.md is filed as mp-p2-2: mp-p2 is a done item of another line of it"
  refute_output --partial "skipped mp-p2 already finished ok"
  # The writer landed: its box is the one to tick. docs finished with no PR: pass --repeat, no box to tick.
  assert_line "agent-queue: skipped phase 3 of mp.md already landed on item mp-p2; tick its box in $canon"
  assert_line --partial "skipped mp-p4 already finished ok"
  refute_line --regexp "skipped mp-p4 .*tick its box"
  # The new phase is filed at the number its line has now.
  [ "$(field "$(item queued mp-p2-2)" phases)" = 2 ]
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-mp-p[34].md 2>/dev/null)" ] || fail "a finished phase was queued again"
  # NEGATIVE CONTROL: a row that joins the done item's own line with a new one ((with N)) is that item's work, not
  # another line's: it keeps the slug and finished_ok reads it, so its landed work is not queued again.
  plan="$SANDBOX/rg.md"; canon=$(realpath -m "$plan")
  printf '%s\n' '# rg' '' '## Phases' '' '- [ ] one <!-- row:gm-5 -->' '- [ ] two (with 1)' > "$plan"
  done_rec rg-p1 1 gm-5 'BNB/x#5'
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$plan" --project game --dry-run
  refute_output --partial "rg-p1-2"
  assert_output --partial "skipped rg-p1 already finished ok"
}
