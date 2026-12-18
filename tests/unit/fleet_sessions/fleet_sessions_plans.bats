#!/usr/bin/env bats
# fleet-sessions plans (lib/state.sh): plan_phases, the phases a queue item holds, a plan stub or a missing plan,
# and what the plan decides when nothing is left to land.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.
# shard-seconds: 57 (share of fleet_sessions.bats and fleet_sessions_part2.bats, 313.1 s and 150.7 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "a pending ask or plan mode is NEEDS" {
  run b idle 0 1 0 99 1 0 0 - - - 1
  assert_output --partial 'NEEDS 1 pending ask'
  run b waiting 1 0 0 99 1 0 0 - - - 1
  assert_output 'NEEDS plan awaiting approval'
}

@test "a clean session with no plan file, no merged PR and no queue item is CHAT, and so is one outside git" {
  # 2026-11-05: hub/dotfiles:3 and :17, the human's own Q&A, read UNCLEAR and were escalated once
  # and never acted on. CHAT names whose they are; the close verdict waits FLEET_IDLE_CLOSE_MIN.
  run b idle 0 0 0 30 1 0 0 - - - 1
  assert_output "CHAT clean, nothing on the branch, no plan file, no queue item: the human's conversation"
  run b idle 0 0 0 30 0 0 0 - - - 1
  assert_output 'CHAT not in a git repo'
  # not finished, so a self-initiated /wind-down auto refuses it; only the shepherd's CHAT nudge closes it
  ! session_finished idle 0 0 0 30 1 0 0 - - - 1
  # under FLEET_IDLE_MIN it is still WORKING: the human may be mid-thought
  run b idle 0 0 0 5 1 0 0 - - - 1
  assert_output 'WORKING idle 5m'
}

@test "a session's queue item decides a clean branch with no plan: moved on is DONE, still running here is STALLED" {
  # 2026-11-05: agent-21's item was requeued and agent-26's moved on; both read UNCLEAR for a day
  local q='moved:dbr-p8 moved on (queued)'
  run b idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - "$q"
  assert_output 'DONE clean, nothing on the branch, no plan file, its item dbr-p8 moved on (queued)'
  session_finished idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - "$q"
  [ -z "$(work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - "$q")" ]
  run b idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:dbr-p8'
  assert_output 'STALLED clean, nothing on the branch, no plan file, its item dbr-p8 is running here'
  ! session_finished idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:dbr-p8'
  run work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - 'own:dbr-p8'
  assert_output 'no plan file and nothing merged; its item dbr-p8 is running here'
  # unlanded work and a plan still win over the item
  run b idle 0 0 0 30 1 3 0 - - - 1 - - - - - - - "$q"
  assert_output 'STALLED 3 dirty file(s), no PR'
  run b idle 0 0 0 30 1 0 0 - - - 1 - 1/2 'Phase 2' - - - - "$q"
  assert_output 'LANDED clean, nothing on the branch, next phase: Phase 2'
  # a removed worktree has nothing left to land
  run b idle 0 0 0 30 gone 0 0 - - - 1
  assert_output 'DONE its worktree was removed'
  session_finished idle 0 0 0 30 gone 0 0 - - - 1
  [ -z "$(work_blockers '' idle 0 0 0 30 gone 0 0 - - - 1)" ]
  run b idle 0 0 0 5 gone 0 0 - - - 1
  assert_output 'WORKING idle 5m'
}

@test "no PR on the branch, but the transcript's own PRs all merged: the plan decides, as for a merged PR" {
  # a session in the main checkout lands from worktrees; 2026-11-05 hub/dotfiles:9 read UNCLEAR
  # for 7h after #975 merged, and the shepherd escalated it once and never wound it down
  run b idle 0 0 0 30 1 0 0 - - - 1 - - - - - - '#975'
  assert_output 'DONE clean, nothing on the branch, its PRs #975 merged, no plan file, its PR landed'
  run b idle 0 0 0 30 1 0 0 - - - 1 - 1/2 'Phase 2' - - - '#975,#976'
  assert_output 'LANDED clean, nothing on the branch, its PRs #975,#976 merged, next phase: Phase 2'
  # no PRs of its own (a conversation) is the human's CHAT
  run b idle 0 0 0 30 1 0 0 - - - 1 - - - - - - -
  assert_output "CHAT clean, nothing on the branch, no plan file, no queue item: the human's conversation"
  # dirty still wins
  run b idle 0 0 0 30 1 3 0 - - - 1 - - - - - - '#975'
  assert_output 'STALLED 3 dirty file(s), no PR'
  session_finished idle 0 0 0 30 1 0 0 - - - 1 - - - - - - '#975'
  [ -z "$(work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - - - - - - '#975')" ]
  run work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - - - - - - -
  assert_output 'no plan file and nothing merged'
  # A merged PR of its own beside an unsettled one (landed stays -): the blocker names the merge, never "nothing merged" (ar-165)
  run work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - - - - - - - - - - '#7,#9'
  assert_output 'no plan file and only #7,#9 merged'
  run work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - none - - - - - - - - '#7'
  assert_output 'plan has no ## Phases checklist and only #7 merged'
}

@test "the plan decides once nothing is unlanded: all phases ticked is DONE, one left is LANDED" {
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output 'DONE PR #875 merged, tree clean, all 3 phases done'
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 2/3 'Phase 3: rollout'
  assert_output 'LANDED PR #875 merged, tree clean, next phase: Phase 3: rollout'
  # a plan with no checklist, or no plan file, is one phase: its merged PR finishes it
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - none -
  assert_output 'DONE PR #875 merged, tree clean, single-phase plan, its PR landed'
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - - -
  assert_output 'DONE PR #875 merged, tree clean, no plan file, its PR landed'
  # with nothing merged there is no landed phase to go on
  run b idle 0 0 0 30 1 0 0 - - - 1 - none -
  assert_output 'LANDED clean, nothing on the branch, plan has no ## Phases checklist'
  # no PR and a clean tree: the plan decides the same way (a phase landed from main)
  run b idle 0 0 0 30 1 0 0 - - - 1 - 1/4 'docs'
  assert_output 'LANDED clean, nothing on the branch, next phase: docs'
  run b idle 0 0 0 30 1 0 0 - - - 1 - 4/4 -
  assert_output --partial 'DONE clean'
}

@test "a plan whose unchecked phases are queue items is DONE once this phase lands, and finished" {
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/3 'queued:x-p2,x-p3'
  assert_output 'DONE PR #875 merged, tree clean, its next phases are queue items: x-p2,x-p3'
  session_finished idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/3 'queued:x-p2,x-p3'
  [ -z "$(work_blockers '' idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - 1/3 'queued:x-p2,x-p3')" ]
  # unlanded work still comes first
  run b idle 0 0 0 30 1 2 0 875 MERGED PASS 1 - 1/3 'queued:x-p2'
  assert_output --partial 'STALLED PR #875 merged, 2 dirty file(s) left'
}

@test "nothing open is part of DONE: an ask, plan mode, a prompt or unlanded work blocks it" {
  run b idle 0 1 0 30 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output 'NEEDS 1 pending ask(s)'
  run b waiting 1 0 0 30 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output 'NEEDS plan awaiting approval'
  run b waiting 0 0 0 30 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output --partial 'NEEDS waiting'
  run b idle 0 0 0 30 1 1 0 875 MERGED PASS 1 - 3/3 -
  assert_output --partial STALLED
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 0 - 3/3 -
  assert_output --partial STALLED
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 1 'Tests' 3/3 -
  assert_output --partial STALLED
  run b idle 0 0 0 19 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output 'WORKING idle 19m'
}

@test "session_finished is DONE's work half: it ignores status, plan mode, heavy and idle" {
  # mid-turn self-check: the row reads WORKING busy, the work is finished all the same
  run b busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_output 'WORKING busy'
  run session_finished busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_success
  run session_finished waiting 1 0 1 0 1 0 0 - - - 1 - 2/2 -
  assert_success
  # the work conditions still block it
  run session_finished busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - 2/3 'Phase 3'
  assert_failure
  run session_finished busy 0 1 0 0 1 0 0 875 MERGED PASS 1 - 3/3 -
  assert_failure
  run session_finished busy 0 0 0 0 1 1 0 875 MERGED PASS 1 - 3/3 -
  assert_failure
  run session_finished busy 0 0 0 0 1 0 2 - - - 1 - 3/3 -
  assert_failure
  run session_finished busy 0 0 0 0 1 0 0 875 MERGED PASS 0 - 3/3 -
  assert_failure
  run session_finished busy 0 0 0 0 1 0 0 875 MERGED PASS 1 'Tests' 3/3 -
  assert_failure
  run session_finished busy 0 0 0 0 1 0 0 9 OPEN PASS 1 - 3/3 -
  assert_failure
  run session_finished busy 0 0 0 0 1 0 0 875 MERGED PASS 1 - none -
  assert_success
  run session_finished busy 0 0 0 0 1 0 0 - - - 1 - none -
  assert_failure
}

@test "a phase the session marked [-] counts as done: every phase done or queued holds the item open (ar-2244)" {
  # 2026-11-13 agent-32, fuzzy-napping-music-p3: the session parked its phase with [-] under a board row.
  cat > "$SANDBOX/plan.md" <<'MD'
## Phases

- [x] Phase 1: core night (#2337)
- [-] Phase 2: prove: blocked on ucp-1949, queue item p3
MD
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf '2\t2\t-')"
  run b idle 0 0 0 30 1 0 0 2337 MERGED PASS 1 - 2/2 - - - - - 'own:fuzzy-napping-music-p3'
  assert_output 'STALLED PR #2337 merged, tree clean, its item fuzzy-napping-music-p3 is still open with every phase done or queued'
}

@test "plan_phases counts the ## Phases checklist: [x] and [-] done, the first [ ] is next" {
  cat > "$SANDBOX/plan.md" <<'MD'
# A plan

## Context

- [ ] not a phase: outside the section

## Phases

- [x] Phase 1: fleet-sessions (#519)
- [-] Phase 2: dashboard: deferred by the human, board row "fleet dashboard"
- [ ] Phase 3: rollout
  - [ ] a step inside phase 3, not a phase
- [ ] Phase 4: cleanup

## Results

- [ ] not a phase either
MD
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf '2	4	Phase 3: rollout')"

  sed -i 's/^- \[ \] Phase/- [x] Phase/' "$SANDBOX/plan.md"
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf '4	4	-')"

  printf '# A plan\n\n## Steps\n\n- [ ] one\n' > "$SANDBOX/plan.md"
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf -- '-	-	-')"
  printf '## Phases\n\nprose, no checklist\n' > "$SANDBOX/plan.md"
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf -- '-	-	-')"
  run plan_phases "$SANDBOX/missing.md"
  assert_output "$(printf -- '-	-	-')"
}

@test "a superseded plan reports every phase closed through plan_phases, plan_phase_list and plan_left (ar-3466)" {
  printf '# A plan\n\nSuperseded by #9\n\n## Phases\n\n- [x] one (#1)\n- [ ] two\n- [ ] three\n' > "$SANDBOX/plan.md"
  run plan_phases "$SANDBOX/plan.md"
  assert_output "$(printf '3	3	-')"
  run plan_left "$SANDBOX/plan.md"
  assert_output 0
  run plan_phase_list "$SANDBOX/plan.md"
  assert_output '[{"state":"done","name":"one (#1)","n":1},{"state":"deferred","name":"two","n":2},{"state":"deferred","name":"three","n":3}]'
  # Negative control: the same checklist without the line is open work.
  sed -i '/^Superseded/d' "$SANDBOX/plan.md"
  run plan_left "$SANDBOX/plan.md"
  assert_output 2
  run plan_left "$SANDBOX/missing.md"
  [ "$output" = - ]
}

@test "plan_phase_list names every phase in order with its state, from the same parse" {
  cat > "$SANDBOX/plan.md" <<'MD'
## Phases

- [x] Phase 1: sessions (#519)
- [-] Phase 2: dashboard: deferred
- [ ] Phase 3: rollout
  - [ ] a step, not a phase
- [ ] Phase 4: cleanup

## Results

- [ ] not a phase
MD
  run plan_phase_list "$SANDBOX/plan.md"
  assert_output '[{"state":"done","name":"Phase 1: sessions (#519)","n":1},{"state":"deferred","name":"Phase 2: dashboard: deferred","n":2},{"state":"open","name":"Phase 3: rollout","n":3},{"state":"open","name":"Phase 4: cleanup","n":4}]'
  run plan_phase_list "$SANDBOX/missing.md"
  assert_output '[]'
}

@test "the store's plan-facts reads a plan as plan_phases and plan_phase_list do (items.rs plan_facts twins plan-phases.sh)" {
  mkdir -p "$SANDBOX/c"
  local f="$SANDBOX/plan.md" p done total next _word plist plj
  for body in \
    '## Phases\n\n- [x] P1 one (#5)\n- [X] 1b. sub\n- [-] P2b two: deferred\n- [ ] P3 three (o/r#5, #6)\n  - [ ] a step\n* [ ] four\n\n## Results\n- [ ] not one\n' \
    '# A plan\n\nSuperseded by #9\n\n## Phases\n\n- [x] one (#1)\n- [ ] two\n' \
    '## Phases\n\nprose, no checklist\n' \
    '# A plan\n\n## Steps\n\n- [ ] one\n'; do
    printf "$body" > "$f"
    IFS=$'\037' read -r p done total next _word plist plj \
      < <(sess_store plan-facts --store "$SANDBOX/s" --cache "$SANDBOX/c" -- lab - - "$f" 0)
    assert_equal "$p $plist" "$f $f"
    assert_equal "$(printf '%s\t%s\t%s' "$done" "$total" "$next")" "$(plan_phases "$f")"
    assert_equal "$plj" "$(plan_phase_list "$f")"
  done
}

@test "end to end: plan mode with no approval dialog open is not NEEDS plan awaiting approval" {
  landed_fixture
  PANEL_PLAN_MODE=true panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  # The mode still keeps it open: the row carries it, and the close verdict reads it (ask 4RSfMg).
  [ "$(jq -r '"\(.in_plan_mode) \(.close.verdict): \(.close.why)"' <<<"$output")" = "true keep: plan mode: the human approves or ends it" ]
  # a rejected plan leaves ExitPlanMode as the last tool call, but the session is idle: no dialog
  PANEL_PLAN_MODE=true PANEL_DOING=ExitPlanMode panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  # the dialog open: waiting, ExitPlanMode the last call
  PANEL_STATUS=waiting PANEL_PLAN_MODE=true PANEL_DOING=ExitPlanMode panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = NEEDS ]
  [ "$(jq -r .reason <<<"$output")" = 'plan awaiting approval' ]
  # waiting on some other prompt in plan mode keeps the generic reason
  PANEL_STATUS=waiting PANEL_PLAN_MODE=true PANEL_DOING='Bash: ls' panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'waiting on a prompt or permission' ]
}

@test "end to end: a landed session whose next phases are other queue items is DONE once its own item is done; that item is not a next phase" {
  landed_fixture
  # its own item names the plan: still LANDED, told to queue the rest
  queue_item running lab:s1
  printf 'plan: %s\n' "$SANDBOX/plan.md" > "$SANDBOX/hdr"
  sed -i "/^session:/r $SANDBOX/hdr" "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  # phase 2 queued by hand, its task naming the plan's file from the other plans dir
  mkdir -p "$HOME/.agent/queue/queued"
  printf 'slug: rollout\nproject: apociseum\nmode: oneshot\npriority: high\nafter: fix-wave-save\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\n---\nPhase 2 of /elsewhere/plans/plan.md: rollout\n' \
    > "$HOME/.agent/queue/queued/20261103-100000-rollout.md"
  # its own item still running is an unrecorded landing (agent-land moves it to done), never DONE;
  # with every other phase queued, closing that item is the one step left (the requeued case)
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its item fix-wave-save is still open with every phase done or queued' ]
  [ "$(jq -r .finished <<<"$output")" = false ]
  [ "$(jq -r .close.verdict <<<"$output")" = after ]
  "$SANDBOX/bin/agent-queue" move fix-wave-save done --status ok >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .finished <<<"$output")" = true ]
  [ "$(jq -r .next_phase <<<"$output")" = 'Phase 2: rollout' ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: rollout' ]
}

@test "end to end: a running item the session owns by sessions: alone does not hold the plan's phase; another session's does (ar-475)" {
  # 2026-11-05 dotfiles-agent-4 read DONE while P4 was its own item credit-games-p4.
  landed_fixture
  mkdir -p "$HOME/.agent/queue/running"
  printf 'slug: own-p2\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nsessions: sid-9\nplan: %s\nphases: 2\n---\nPhase 2 of the plan\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/running/20261103-100000-own-p2.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, next phase: Phase 2: rollout' ]
  # a second own item (own:a,b) holds nothing either; a foreign queued item holds the phase alone
  sed 's/^slug: own-p2/slug: own-p2b/' "$HOME/.agent/queue/running/20261103-100000-own-p2.md" > "$HOME/.agent/queue/running/20261103-100001-own-p2b.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  mkdir -p "$HOME/.agent/queue/queued"
  printf 'slug: foreign-p2\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nplan: %s\nphases: 2\n---\nPhase 2 of the plan\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/20261103-100000-foreign-p2.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its item own-p2 is still open with every phase done or queued' ]
  # negative control: the item running in another session holds the phase
  rm "$HOME/.agent/queue/running/20261103-100001-own-p2b.md" "$HOME/.agent/queue/queued/20261103-100000-foreign-p2.md"
  sed -i 's/^sessions: sid-9/session: lab:other\nsessions: sid-other/' "$HOME/.agent/queue/running/20261103-100000-own-p2.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: own-p2' ]
}

@test "end to end: an item that records phases: holds only those; the next phase it does not hold is still this session's (ar-267)" {
  # 2026-11-04 agent-2 read DONE mid-phase 3 because phases 4 and on were queue items.
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout' '- [ ] Phase 3: docs'
  mkdir -p "$HOME/.agent/queue/queued"
  # phase_item <phases>: phase 3 (or what <phases> names) queued from the plan
  phase_item() {
    printf 'slug: docs\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nplan: %s\nphases: %s\n---\nphase of the plan\n' \
      "$SANDBOX/plan.md" "$1" > "$HOME/.agent/queue/queued/20261103-100000-docs.md"
  }
  phase_item 3
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, next phase: Phase 2: rollout' ]
  # an item holding the next phase but not a later one leaves that one this session's
  phase_item 2
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, next phase: Phase 3: docs' ]
  # holding every open phase, the plan is queued
  phase_item '2 3'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: docs' ]
}

@test "end to end: items holding phases 5 and 7 plus two plan: items with no phases: hold every open phase: the plan reads queued, next_phase stays its first open phase (ar-2905)" {
  landed_fixture
  phases_plan '- [x] 1. Two light slots (#875)' '- [x] 2. Topology' '- [ ] 3. Governor live on home hosts' '- [ ] 4. One ci-host role' '- [ ] 5. unity-build on LAN hosts' '- [x] 6. Forgejo runners' '- [ ] 7. Measure against the baseline'
  mkdir -p "$HOME/.agent/queue/queued"
  plan_item() {
    printf 'slug: %s\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nplan: %s\n%s---\n%s\n' \
      "$1" "$SANDBOX/plan.md" "$3" "$2" > "$HOME/.agent/queue/queued/20261103-100000-$1.md"
  }
  plan_item plan-p5 'Phase 5 of the plan plan.md' $'phases: 5\n'
  plan_item plan-p7 'Phase 7 of the plan plan.md' $'phases: 7\n'
  plan_item plan-p3-live "plan phase 3 go-live (plan ~/.claude/plans/plan.md, phase 3): replay, then go live" ''
  plan_item plan-p4-apply "plan p4 apply (plan ~/.claude/plans/plan-p4-rest.md): run ansible, report rc to the plan plan.md" ''
  # The queued verdict is the bucket and reason; next_phase stays the plan's first open phase, so a row that is
  # WORKING (no verdict) shows no queued reading.
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: plan-p3-live,plan-p4-apply,plan-p5,plan-p7' ]
  [ "$(jq -r .next_phase <<<"$output")" = '3. Governor live on home hosts' ]
  # without the two plan:-only items phases 3 and 4 are free: the same session is LANDED with phase 3 next
  rm "$HOME/.agent/queue/queued/20261103-100000-plan-p3-live.md" "$HOME/.agent/queue/queued/20261103-100000-plan-p4-apply.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, next phase: 3. Governor live on home hosts' ]
}

@test "end to end: the plan-items op reads the item holding the open phases, and a good read names nothing unreadable (ar-2905)" {
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout' '- [ ] Phase 3: docs'
  mkdir -p "$HOME/.agent/queue/queued"
  printf 'slug: docs\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nplan: %s\nphases: 2 3\n---\nphase of the plan\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/20261103-100000-docs.md"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  [ "$(jq -r '.sessions[0].reason' "$SANDBOX/state.json")" = 'PR #875 merged, tree clean, its next phases are queue items: docs' ]
  [ "$(jq -r '(.unreadable // []) | map(select(startswith("plan phases"))) | length' "$SANDBOX/state.json")" = 0 ]
  # a failed read (its holders file or phase list) names the plan unreadable and blinds the row: plan_items.rs's
  # a_holders_file_or_phase_list_it_cannot_read_names_the_plan_and_blinds_the_row
}

@test "names_plan reads an item's plan field or a task that cites the plan, and a canary's replay names none (ar-8853)" {
  . "$REPO_ROOT/.local/lib/plan-phases.sh"
  local items='[{plan:"/a/p.md"},{task:"Phase 2 of /a/p.md"},{task:"Phases 2 and 3 of the plan ~/x/p.md: go"},{from:"canary",task:"Phase 1 of /a/p.md"},
    {task:"Execute /a/p.md"},{task:"phase 2: see /a/p.md"},{plan:""},{task:"Phase 2 of /a/q.md"}]'
  # which of these hold a plan's phases (holds_plan, holds_any_plan) is owners.rs's, tested there
  # names_plan, and the split epics_json's join reads it by (plan_names once per item, names_base per plan; ar-8853)
  assert_equal "$(jq -nc "$PLAN_ITEMS_JQ $items"' | map(names_plan("/b/p.md"))')" '[true,true,true,false,true,true,false,false]'
  assert_equal "$(jq -nc "$PLAN_ITEMS_JQ $items"' | map(plan_names | names_base("p.md"))')" '[true,true,true,false,true,true,false,false]'
}

@test "end to end: phase_runner names the session running the item that holds the open phase, and nothing else (ar-1497)" {
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout' '- [ ] Phase 3: docs'
  mkdir -p "$HOME/.agent/queue/queued" "$HOME/.agent/queue/running"
  # phase_item <dir> <phases> <session line>: an item holding those phases of the plan
  phase_item() {
    printf 'slug: rollout\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\n%splan: %s\nphases: %s\n---\nphase of the plan\n' \
      "$3" "$SANDBOX/plan.md" "$2" > "$HOME/.agent/queue/$1/20261103-100000-rollout.md"
  }
  # queued, so no session runs it
  phase_item queued 2 ''
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .phase_runner <<<"$output")" = null ]
  # running in another session: that session is the runner
  rm "$HOME/.agent/queue/queued/20261103-100000-rollout.md"
  phase_item running 2 $'session: lab:other-agent\n'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .phase_runner <<<"$output")" = lab/other-agent ]
  # an item running a later phase does not run the open one
  phase_item running 3 $'session: lab:other-agent\n'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .phase_runner <<<"$output")" = null ]
}

@test "end to end: a session plan symlinked to the plan its phases were queued under reads them as queued" {
  # 2026-11-13 binks-front-doors: plan mode wrote id-liek-...md, a symlink to binks-front-doors.md,
  # whose phases 2 to 5 were queue items; the row read keep, next phase, because names differed.
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout'
  ln -s plan.md "$SANDBOX/alias.md"
  panel "$SANDBOX/wt" "$SANDBOX/alias.md"
  mkdir -p "$HOME/.agent/queue/queued"
  printf 'slug: rollout\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nplan: %s\nphases: 2\n---\nphase of the plan\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/20261103-100000-rollout.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: rollout' ]
  # the row still reports the plan by the name the pane wrote
  [ "$(jq -r .plan_file <<<"$output")" = "$SANDBOX/alias.md" ]
  # an item that names the alias matches too
  sed -i "s|^plan: .*|plan: $SANDBOX/alias.md|" "$HOME/.agent/queue/queued/20261103-100000-rollout.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
}

@test "end to end: a planner chat with no PR whose symlinked plan's phases are all items reads DONE, never LANDED (ar-1429 hub/dotfiles:15)" {
  # 2026-11-10 hub/dotfiles:15 opened no PR; its plan-mode file was a symlink to the plan its phases were
  # queued under (db-tune-speed-p1..p5, p1 running elsewhere). Read by file name only, phase 1 was free:
  # LANDED "queue phase 1", which the session took for a merge it never made. #2091 (the symlink) and
  # #2259 (plan_copy_of) each fixed it alone; this pins the row.
  clean_fixture
  mkdir -p "$SANDBOX/canon"
  phases_plan '- [ ] Phase 1: tunable data' '- [ ] Phase 2: throw numbers' '- [ ] Phase 3: sim speed'
  mv "$SANDBOX/plan.md" "$SANDBOX/canon/tune-speed.md"
  ln -s "$SANDBOX/canon/tune-speed.md" "$SANDBOX/bubbly-rocket.md"
  panel "$SANDBOX/wt" "$SANDBOX/bubbly-rocket.md"
  phase_item running tune-p1 "$SANDBOX/canon/tune-speed.md" "Phase 1 of the plan $SANDBOX/canon/tune-speed.md: tunable data" $'phases: 1\nsession: lab:ucp-agent-10\n'
  phase_item queued tune-p2 "$SANDBOX/canon/tune-speed.md" "Phase 2 of the plan $SANDBOX/canon/tune-speed.md: throw numbers" $'phases: 2\n'
  phase_item queued tune-p3 "$SANDBOX/canon/tune-speed.md" "Phase 3 of the plan $SANDBOX/canon/tune-speed.md: sim speed" $'phases: 3\n'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [[ "$(jq -r .reason <<<"$output")" == 'clean, nothing on the branch, its next phases are queue items: '* ]]
  [ "$(jq -r .finished <<<"$output")" = true ]
  due_has_no_landed_line
}

@test "end to end: a next phase whose done item still has an open PR is in flight elsewhere, not LANDED (ar-1429 hub/dotfiles:9)" {
  # 2026-11-10 hub/dotfiles:9: P3 rode urgent-runs-now-p2 as private #733. agent-land closed that item done
  # on public #1727 while #733 was open, done items held no phase, and the row read LANDED "queue P3".
  clean_fixture
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  phases_plan '- [x] P1 declare deps (#1725)' '- [x] P2 urgent preempts (#1727)' '- [ ] P3 the rule, private repo (after 2)'
  phase_item done runs-p2 "$SANDBOX/plan.md" "Phases P2 and P3 of the plan $SANDBOX/plan.md" \
    "$(printf 'session: lab:dotfiles-agent-4\npr: o/pub#1727 o/priv#733\nstatus: ok\nfinished: %s\n' "$(date -u +%FT%TZ)")"$'\n'
  printf 'feat/p2\t1727\tMERGED\tPASS\tabc\n' > "$LEDGER_DIR/prs_o_pub.tsv"
  printf 'feat/p3\t733\tOPEN\tPASS\tdef\n' > "$LEDGER_DIR/prs_o_priv.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'clean, nothing on the branch, its next phases are queue items: runs-p2' ]
  due_has_no_landed_line
  # negative control: once #733 merged the item holds nothing, and an unticked P3 is this plan's next phase
  printf 'feat/p3\t733\tMERGED\tPASS\tdef\n' > "$LEDGER_DIR/prs_o_priv.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .next_phase <<<"$output")" = 'P3 the rule, private repo (after 2)' ]
}

@test "end to end: a session whose next phase add --plan filed on its board row behind a gate reads DONE; an ungated row is no phase (ar-3121)" {
  # A phase gated on a board row stays a row: add --plan files one that waits on another row's id as its
  # board row, gated #after/<row>, its brief naming the plan. A plan read through the queue alone read LANDED,
  # next phase, and the shepherd would have asked the session to queue it again.
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout'
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  printf '{"rows":[{"project":"apociseum","id":"apo-7","state":"open","tags":["after/apo-6"],"details":["Phase 2 of the plan %s: rollout."]}],"done":[]}\n' \
    "$SANDBOX/plan.md" > "$NOTES_FIXTURE/board.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: apo-7' ]
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  # Negative control: the same row with no gate is an un-started return, not this plan's queued phase.
  sed -i 's|"after/apo-6"|"size/s"|' "$NOTES_FIXTURE/board.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
}

@test "end to end: a session whose plan add --plan filed as one board row reads DONE while that row waits for dispatch (ar-5445)" {
  # A dispatched session's add --plan files the whole plan as one row (plan_row_task's brief) that
  # dispatch later turns into its chain. Until then the row holds every open phase.
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout' '- [ ] Phase 3: docs'
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  printf '{"rows":[{"project":"apociseum","id":"apo-8","state":"open","tags":["size/m"],"details":["Run the open phases of the approved plan %s in order, one PR each, marking each done in the plan ## Phases."]}],"done":[]}\n' \
    "$SANDBOX/plan.md" > "$NOTES_FIXTURE/board.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: apo-8' ]
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  # Negative control: the row closed (promoted or dropped), nothing holds Phase 2.
  sed -i 's|"state":"open"|"state":"done"|' "$NOTES_FIXTURE/board.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
}

@test "end to end: a session whose plan's phases are queued reads DONE, whatever its plan says about a coordinator" {
  # 2026-11-17: critical work is queued and run by dispatch; no window stays to watch it, so a
  # `Coordinator:` line left in a plan changes nothing.
  landed_fixture
  phases_plan 'Coordinator: d4e8f86f-7eb9-4aba-ab31-65ffb6089a82' '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout'
  mkdir -p "$HOME/.agent/queue/queued"
  printf 'slug: rollout\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nplan: %s\nphases: 2\n---\nphase of the plan\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/20261103-100000-rollout.md"
  PANEL_SID=d4e8f86f-7eb9-4aba-ab31-65ffb6089a82 panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r '"\(.bucket) \(.close.verdict)"' <<<"$output")" = 'DONE now' ]
  # With no item holding Phase 2 it is LANDED, and still closes on the quiet timer: fleet-dispatch reap
  # files the phase once the window is gone, so the session has no queue step of its own.
  rm "$HOME/.agent/queue/queued/20261103-100000-rollout.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r '"\(.bucket) \(.close.verdict)"' <<<"$output")" = 'LANDED now' ]
  # Negative control: quiet under FLEET_IDLE_CLOSE_MIN it waits the timer out.
  FLEET_IDLE_CLOSE_MIN=120 run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r '"\(.bucket) \(.close.verdict)"' <<<"$output")" = 'LANDED after' ]
}

@test "end to end: the requeued case: an own item whose plan is all ticked by other items reads after, close the item (ucp-agent-82)" {
  # 2026-11-11 ucp-agent-82: apo-120 stayed running after a partial landing while its phases 3 and
  # 4 landed as their own items in other sessions; the row read LANDED, queue the next phases.
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [x] Phase 2: rollout (#880)'
  queue_item running lab:s1
  printf 'origin: run\n' > "$SANDBOX/hdr"
  sed -i "/^session:/r $SANDBOX/hdr" "$HOME/.agent/queue/running/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its item fix-wave-save is still open with every phase done or queued' ]
  [ "$(jq -r '.blockers | join("; ")' <<<"$output")" = 'its item fix-wave-save is still open with every phase done or queued' ]
  [ "$(jq -r '"\(.close.verdict): \(.close.why)"' <<<"$output")" = 'after: close its item fix-wave-save (agent-land its last PR without --partial, or agent-queue move <slug> done --status ok --why <why no PR> when it opened none; the shepherd moves it done once quiet): every phase is done or queued' ]
  # negative control: a phase left that no item holds is this session's work, not a close step
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout'
  FLEET_IDLE_CLOSE_MIN=120 run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, next phase: Phase 2: rollout' ]
  [ "$(jq -r '.blockers | join("; ")' <<<"$output")" = 'next phase: Phase 2: rollout; its item fix-wave-save is running here' ]
  [ "$(jq -r '"\(.close.verdict): \(.close.why)"' <<<"$output")" = 'keep: work left here: its item fix-wave-save is running here' ]
}

@test "end to end: the plan's checklist decides DONE, LANDED with next_phase, or null phases" {
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .next_phase <<<"$output")" = 'Phase 2: rollout' ]
  [ "$(jq -c '[.phases_done, .phases_total]' <<<"$output")" = '[1,2]' ]

  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [-] Phase 2: rollout: deferred, board row "rollout"'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, all 2 phases done' ]
  [ "$(jq -c '[.phases_done, .phases_total, .next_phase]' <<<"$output")" = '[2,2,null]' ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_line --index 0 DONE

  printf '# Plan\n\nNo checklist.\n' > "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -c '[.phases_done, .phases_total, .next_phase, .blockers]' <<<"$output")" = '[null,null,null,[]]' ]

  panel "$SANDBOX/wt" ""
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .phases_total <<<"$output")" = null ]
}

@test "phase_queued: a plan whose next phase is held only by queued items says so, one being worked does not (ar-528)" {
  landed_fixture
  mkdir -p "$HOME/.agent/queue/queued" "$HOME/.agent/queue/running"
  local f=20261103-100000-rollout.md
  printf 'slug: rollout\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nafter: other-item\nplan: %s\nphases: 2\n---\nphase of the plan\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .phase_queued <<<"$output")" = true ]
  # started: someone works the phase, so its age counts again
  sed 's/^after: other-item/session: lab:other-agent/' "$HOME/.agent/queue/queued/$f" > "$HOME/.agent/queue/running/$f"
  rm "$HOME/.agent/queue/queued/$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .phase_queued <<<"$output")" = false ]
  rm "$HOME/.agent/queue/running/$f"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .phase_queued <<<"$output")" = false ]   # no item holds it: the session's own phase
}

@test "pr_made_here: its own PR by session_prs, plan Phases, URL or a push of the branch; nothing else (ar-455)" {
  git init -q "$SANDBOX/r"; git -C "$SANDBOX/r" remote add origin https://github.com/O/R.git
  echo '{"type":"user","message":{"content":"nothing about it"}}' > "$SANDBOX/t.jsonl"
  phases_plan '- [x] Phase 1: work (#8750)'
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" "$SANDBOX/plan.md"
  assert_failure
  run pr_made_here "$SANDBOX/r" 875 feat/x '[{"repo":"o/r","number":875}]' "$SANDBOX/t.jsonl" -
  assert_success
  run pr_made_here "$SANDBOX/r" 875 feat/x '[{"repo":"o/other","number":875}]' "$SANDBOX/t.jsonl" -
  assert_failure
  phases_plan '- [x] Phase 1: work (o/other#875)'
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" "$SANDBOX/plan.md"
  assert_failure
  phases_plan '- [x] Phase 1: work (#875)'
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" "$SANDBOX/plan.md"
  assert_success
  echo '{"content":"see https://github.com/o/r/pull/8750 and https://github.com/o/r2/pull/875"}' > "$SANDBOX/t.jsonl"
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" -
  assert_failure
  echo '{"content":"opened https://github.com/o/r/pull/875"}' > "$SANDBOX/t.jsonl"
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" -
  assert_success
  echo '{"input":{"command":"git push -u origin feat/xy"}}' > "$SANDBOX/t.jsonl"
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" -
  assert_failure
  echo '{"content":"   abc..def  feat/x -> origin/feat/x"}' > "$SANDBOX/t.jsonl" # a pull, not a push
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" -
  assert_failure
  echo '{"content":"To github.com:o/r.git\n * [new branch]      HEAD -> feat/x\n"}' > "$SANDBOX/t.jsonl" # a bare git push
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" -
  assert_success
  for c in 'git push -u origin feat/x' 'git push origin HEAD:feat/x' 'git push origin refs/heads/feat/x'; do
    printf '{"input":{"command":"%s"}}\n' "$c" > "$SANDBOX/t.jsonl"
    run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" -
    assert_success
  done
}

@test "pr_made_here: a PR another window's plan names served that plan, unless this plan names it too (ar-492)" {
  git init -q "$SANDBOX/r"; git -C "$SANDBOX/r" remote add origin https://github.com/O/R.git
  # calm-lagoon ran `gh pr view` on velvet-pine's #875 and once pushed the recycled branch name.
  echo '{"content":"https://github.com/o/r/pull/875"}' > "$SANDBOX/t.jsonl"
  echo '{"input":{"command":"git push -u origin feat/x"}}' >> "$SANDBOX/t.jsonl"
  mkdir -p "$SANDBOX/a" "$SANDBOX/b"
  printf '# v\n\n## Phases\n- [x] 5 FreqAI (#875)\n' > "$SANDBOX/b/velvet.md"
  phases_plan '- [x] Phase 1: costs (#20)' '- [ ] Phase 2: walk-forward'
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" "$SANDBOX/plan.md" "$SANDBOX/b/velvet.md"
  assert_failure
  # Opening or merging it is this session's own act: no other plan overrides that.
  run pr_made_here "$SANDBOX/r" 875 feat/x '[{"repo":"o/r","number":875}]' "$SANDBOX/t.jsonl" "$SANDBOX/plan.md" "$SANDBOX/b/velvet.md"
  assert_success
  # Another plan naming #8750, or none at all, leaves the session's own evidence standing.
  printf '# v\n\n## Phases\n- [x] 5 FreqAI (#8750)\n' > "$SANDBOX/b/velvet.md"
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" "$SANDBOX/plan.md" "$SANDBOX/b/velvet.md"
  assert_success
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" "$SANDBOX/plan.md" ""
  assert_success
  # Its own plan naming #875 wins.
  printf '# v\n\n## Phases\n- [x] 5 FreqAI (#875)\n' > "$SANDBOX/b/velvet.md"
  phases_plan '- [x] Phase 1: costs (#875)'
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" "$SANDBOX/plan.md" "$SANDBOX/b/velvet.md"
  assert_success
  # A plan with this plan's file name under another dir is its account copy: no veto, even when
  # only the copy has #875 ticked; with no plan of its own the other window's plan vetoes.
  cp "$SANDBOX/b/velvet.md" "$SANDBOX/a/plan.md"
  phases_plan '- [ ] Phase 1: costs'
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" "$SANDBOX/plan.md" "$SANDBOX/a/plan.md"
  assert_success
  run pr_made_here "$SANDBOX/r" 875 feat/x '[]' "$SANDBOX/t.jsonl" - "$SANDBOX/a/plan.md"
  assert_failure
}

@test "end to end: a session plan that is a pointer stub reads the canonical plan's queued phases as queued (ar-2421)" {
  # 2026-11-14 school-front-foliage-cleanup, camera-npc-pan-beats, hometown-town-simulation: each
  # session's plan was a stub ("Phase 2 of <plan>.md") under another name, and its phase was a
  # queue item of the canonical plan, so the row read LANDED and drew a queue-next-phases nudge.
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout' '- [ ] Phase 3: docs'
  stub() { printf '# stub\n\n%s\n\n## Phases\n\n- [ ] rollout\n' "$1" > "$SANDBOX/stub.md"; }
  panel "$SANDBOX/wt" "$SANDBOX/stub.md"
  mkdir -p "$HOME/.agent/queue/queued"
  printf 'slug: rollout\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nplan: %s\nphases: 2\n---\nphase of the plan\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/20261103-100000-rollout.md"
  # negative control: a stub that points nowhere is its own plan, and nothing names it
  stub 'Phase 2 of /nowhere/plan.md'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  # pointing at the canonical plan, whose phase 2 is the queued item
  stub "Phase 2 of $SANDBOX/plan.md (Phase 1 landed in #875)"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: rollout' ]
  # the stub's phase is the canonical's phase N: an item holding another phase does not hold it
  stub "Phase 3 of $SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
}

@test "plan_phase_title: the phase name leads, then (P<n>, heading); no session slug, cut to 80 (ar-5462)" {
  . "$REPO_ROOT/.local/lib/plan-phases.sh"
  printf '# Pasted intake gate\n\n## Phases\n' > "$SANDBOX/pasted-content-id-0d29-d-cozy-kahn.md"
  t="$(plan_phase_title "$SANDBOX/pasted-content-id-0d29-d-cozy-kahn.md" 2 "Intake gate")"
  [ "$t" = "Intake gate (P2, Pasted intake gate)" ]
  [[ "$t" != *cozy-kahn* ]]
  [ "$(plan_phase_title "$SANDBOX/pasted-content-id-0d29-d-cozy-kahn.md" "4 5" "Fourth; Fifth")" = "Fourth; Fifth (P4+5, Pasted intake gate)" ]
  # A long heading is cut at a word to what the phase name leaves; the phase name is never cut for it.
  printf '# %s\n' "$(printf 'word %.0s' $(seq 1 30))" > "$SANDBOX/long.md"
  t="$(plan_phase_title "$SANDBOX/long.md" 3 "Intake gate")"
  [ "${#t}" -le 80 ]
  [[ "$t" == "Intake gate (P3, word word "*"word)" ]]
  # A phase name that leaves under 12 characters drops the heading; one over 80 is cut with its tag whole.
  n="$(printf 'x%.0s' $(seq 1 70))"
  [ "$(plan_phase_title "$SANDBOX/long.md" 3 "$n")" = "$n (P3)" ]
  t="$(plan_phase_title "$SANDBOX/long.md" 3 "$(printf 'word %.0s' $(seq 1 30))")"
  [ "${#t}" -le 80 ]
  [[ "$t" == *" (P3)" ]]
  # A name carrying a tag, a marker or non-ASCII is cleaned as the heading is, or notes would read it as a gate.
  [ "$(plan_phase_title "$SANDBOX/long.md" 3 "wire #after/lv-2 <gate> $(printf '\303\251')" | cut -c1-30)" = "wire after/lv-2 gate (P3, word" ]
  # NEGATIVE CONTROL: a plan with no heading gets the name and the tag only.
  printf '## Phases\n' > "$SANDBOX/bare.md"
  [ "$(plan_phase_title "$SANDBOX/bare.md" 2 "Intake gate")" = "Intake gate (P2)" ]
}

@test "plan_phase_title: a cut never leaves a paren or a backtick span open (ar-10402)" {
  . "$REPO_ROOT/.local/lib/plan-phases.sh"
  printf '## Phases\n' > "$SANDBOX/bare.md"
  # The P3 name of ucp-readmit-extended.md as the Rust queue hands it over, already cut to 80.
  n='Multi two-process proof runs (playground branch `readmit-multi-ucp-3444`, multi'
  [ "$(plan_phase_title "$SANDBOX/bare.md" 3 "$n")" = "Multi two-process proof runs (P3)" ]
  [ "$(plan_phase_title "$SANDBOX/bare.md" 3 'Run the gate on `scripts/ci-gate.sh --lane')" = "Run the gate on (P3)" ]
  [ "$(title_cut 'Fix the (very long) parser' 15)" = "Fix the" ]
  # NEGATIVE CONTROL: closed spans stay whole, and a name that is one open span stays as it is.
  [ "$(plan_phase_title "$SANDBOX/bare.md" 3 'Gate (P2 first) on `ci-gate.sh`')" = 'Gate (P2 first) on `ci-gate.sh` (P3)' ]
  [ "$(title_balance '(all of it')" = '(all of it' ]
}

@test "plan_pointer: a stub is short, takes a zero-padded N, and ends the path at .md" {
  . "$REPO_ROOT/.local/lib/plan-phases.sh"
  printf '# canon\n' > "$SANDBOX/canon.md"
  printf 'Phase 02 of %s.\n\n## Phases\n\n- [ ] x\n' "$SANDBOX/canon.md" > "$SANDBOX/s.md"
  [ "$(plan_pointer "$SANDBOX/s.md")" = "$(printf '%s\t2' "$(realpath "$SANDBOX/canon.md")")" ]
  # a plan with a body of its own that opens the same way is not a stub
  { cat "$SANDBOX/s.md"; seq 1 60; } > "$SANDBOX/long.md"
  [ -z "$(plan_pointer "$SANDBOX/long.md")" ]
}

@test "phases_word: no plan, a missing recorded plan, plan mode before the plan is written, no checklist, a count (ar-2368, ar-3918)" {
  printf '# Plan\n' > "$SANDBOX/p.md"
  [ "$(phases_word - 0 - -)" = - ]
  [ "$(phases_word "$SANDBOX/nowhere.md" 0 - -)" = missing ]
  [ "$(phases_word "$SANDBOX/nowhere.md" 1 - -)" = - ]
  [ "$(phases_word "$SANDBOX/p.md" 1 - -)" = none ]
  [ "$(phases_word "$SANDBOX/p.md" 0 1 3)" = 1/3 ]
}

@test "a recorded plan file that is missing is its own verdict: STALLED, never DONE, unless its item moved on (ar-2368)" {
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - missing -
  assert_output 'STALLED PR #875 merged, tree clean, its plan file is missing'
  run session_finished idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - missing -
  [ "$status" -ne 0 ]
  run work_blockers '' idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - missing -
  assert_output 'its plan file is missing'
  # an item still running here is never read as every phase done or queued
  run work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - missing - - - - - 'own:x-1'
  assert_output 'its plan file is missing; its item x-1 is running here'
  # negative control: no plan recorded at all is still one phase, DONE once its PR merged
  run b idle 0 0 0 30 1 0 0 875 MERGED PASS 1 - - -
  assert_output 'DONE PR #875 merged, tree clean, no plan file, its PR landed'
  # an item that moved on took the work with it
  run b idle 0 0 0 30 1 0 0 - - - 1 - missing - - - - - 'moved:x-1 moved on (done)'
  assert_output 'DONE clean, nothing on the branch, its plan file is missing, its item x-1 moved on (done)'
  [ -z "$(work_blockers '' idle 0 0 0 30 1 0 0 - - - 1 - missing - - - - - 'moved:x-1 moved on (done)')" ]
}

@test "end to end: a recorded plan file that does not exist reads STALLED, and the session closes on the quiet timer (ar-2368)" {
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  rm "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its plan file is missing' ]
  [ "$(jq -r .finished <<<"$output")" = false ]
  [[ "$(jq -r .close.why <<<"$output")" == quiet* ]]
}

@test "end to end: a plan-mode session with no plan written yet is not STALLED plan file missing (ar-3918)" {
  clean_fixture
  PANEL_PLAN_MODE=true panel "$SANDBOX/wt" "$SANDBOX/not-written-yet.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = CHAT ]
  [ "$(jq -r .reason <<<"$output")" = "clean, nothing on the branch, no plan file, no queue item: the human's conversation" ]
  [ "$(jq -r '"\(.in_plan_mode) \(.close.verdict): \(.close.why)"' <<<"$output")" = "true keep: plan mode: the human approves or ends it" ]
}

@test "end to end: an item whose task names one phase of the plan holds that phase only (ar-2368)" {
  # 2026-11-14 forgejo-hetzner-tailnet ("Phase Tailnet of ~/.claude/plans/virtual-strolling-nova.md",
  # no phases:) held all six open phases, and two shepherds told the plan's session to close.
  landed_fixture
  phases_plan '- [x] Provision (#875)' '- [ ] Tailnet: VM joined' '- [ ] Seed: rsync the data'
  mkdir -p "$HOME/.agent/queue/queued"
  # task_item <slug> <task>: an item queued by hand, its task naming the plan's file, no phases:
  task_item() {
    printf 'slug: %s\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\n---\n%s\n' \
      "$1" "$2" > "$HOME/.agent/queue/queued/20261103-100000-$1.md"
  }
  task_item tailnet "Phase Tailnet of $SANDBOX/plan.md: mint the key"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, next phase: Seed: rsync the data' ]
  # by number, it holds the checklist's phase N
  task_item tailnet "Phase 3 of $SANDBOX/plan.md: seed"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, next phase: Tailnet: VM joined' ]
  # every open phase named by an item: the plan is queued
  task_item seed "Phase seed of $SANDBOX/plan.md"
  task_item tailnet "Phase Tailnet of $SANDBOX/plan.md: mint the key"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  # a name is matched as a whole first word, past a "Phase N:" prefix: "seed" is not "seeding"
  phases_plan '- [x] Provision (#875)' '- [ ] Phase 2: Tailnet joined' '- [ ] Seeding: rsync the data'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, next phase: Seeding: rsync the data' ]
  # a task that only cites the plan's path and names no phase holds none: the session keeps its next
  # phase (ar-288: "Start from the running plan" made hub/dotfiles:5 read DONE with P7a, P7c open)
  rm "$HOME/.agent/queue/queued/20261103-100000-seed.md"
  task_item tailnet "Execute $SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, next phase: Phase 2: Tailnet joined' ]
  # a phase mention that is not "Phase N of <this plan>" does not make a cited path a holder
  task_item tailnet "fix: reads DONE when phase 2 of the rollout is open; see $SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  # negative control: the same task with a plan: field is the plan's item and holds every open phase
  printf 'slug: tailnet\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nplan: %s\n---\nExecute it\n' \
    "$SANDBOX/plan.md" > "$HOME/.agent/queue/queued/20261103-100000-tailnet.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
}

@test "end to end: an item whose task names this session is a report about it and holds none of its phases (ar-2452)" {
  # 2026-11-15 03:28Z: the bug-report item ar-2449 quoted session 81b68e13's plan path and named no
  # phase, so it held P3, and close --self told the coordinator "plan finished, nothing open".
  landed_fixture
  mkdir -p "$HOME/.agent/queue/queued"
  report() {
    printf 'slug: report\nproject: agent-runtime\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\n---\n%s\n' \
      "$1" > "$HOME/.agent/queue/queued/20261103-100000-report.md"
  }
  # by session id, or by its target, after a non-ASCII character too: the phase is still the session's next one
  for who in 'session sid-9' 'coordinator lab/s1:1,' 'caf\xc3\xa9 \xe2\x80\x94 lab/s1:1'; do
    who="$(printf '%b' "$who")"
    report "fix(fleet-sessions): $who reads finished while Phase 2 of $SANDBOX/plan.md is unchecked"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .bucket <<<"$output")" = LANDED ]
    [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, next phase: Phase 2: rollout' ]
    [ "$(jq -r .finished <<<"$output")" = false ]
  done
  # negative controls: another session's target (lab/s1:12, xlab/s1:1) or id (xsid-9) is not this
  # one, so the item still holds the phase it names
  for other in lab/s1:12 xlab/s1:1 xsid-9; do
    report "fix(fleet-sessions): $other misreads Phase 2 of $SANDBOX/plan.md"
    run "$REPO_ROOT/.local/bin/fleet-sessions" --json
    [ "$(jq -r .bucket <<<"$output")" = DONE ]
  done
}

@test "end to end: a plan-mode copy of a queued plan under another name reads that plan's queued phases (ar-2426)" {
  # 2026-11-14 hub/dotfiles:8, :9 and :13: a planner chat's plan was plan mode's random file, its
  # phases queue items of a named copy (school-front-p*, outskirts-p1, db-soccer-p*), so the row read
  # LANDED with a next phase and was told to queue them again.
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout' '- [ ] Phase 3: docs'
  copy() { { printf '# Plan\n\n## Phases\n\n'; printf '%s\n' "$@"; } > "$SANDBOX/quirky-donut.md"; }
  copy '- [ ] Phase 1: fleet-sessions' '- [ ] Phase 2: rollout' '- [ ] Phase 3: docs'
  panel "$SANDBOX/wt" "$SANDBOX/quirky-donut.md"
  mkdir -p "$HOME/.agent/queue/queued"
  item() { printf 'slug: %s\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nplan: %s\nphases: %s\n---\nphase of the plan\n' \
    "$1" "$2" "$3" > "$HOME/.agent/queue/queued/20261103-100000-$1.md"; }
  item rollout "$SANDBOX/plan.md" 2
  item docs "$SANDBOX/plan.md" 3
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its next phases are queue items: docs,rollout' ]
  [ "$(jq -c '[.phases_done, .phases_total]' <<<"$output")" = '[1,3]' ]
  # negative controls: a phase the named plan has free is next, and a copy whose phases differ is its own plan
  rm "$HOME/.agent/queue/queued/20261103-100000-docs.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.bucket, .reason]' <<<"$output")" = '["LANDED","PR #875 merged, tree clean, next phase: Phase 3: docs"]' ]
  item docs "$SANDBOX/plan.md" 3
  copy '- [ ] Phase 1: fleet-sessions' '- [ ] Phase 2: rollout' '- [ ] Phase 3: docs and more'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.bucket, .next_phase]' <<<"$output")" = '["LANDED","Phase 1: fleet-sessions"]' ]
  # a tick the session made in its own copy counts when the named plan lacks it
  phases_plan '- [ ] Phase 1: fleet-sessions' '- [ ] Phase 2: rollout' '- [ ] Phase 3: docs'
  copy '- [x] Phase 1: fleet-sessions (#875)' '- [ ] Phase 2: rollout' '- [ ] Phase 3: docs'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.bucket, .phases_done, .phases_total]' <<<"$output")" = '["DONE",1,3]' ]
  # a copy whose phases match two named plans is its own
  cp "$SANDBOX/plan.md" "$SANDBOX/other.md"; item other "$SANDBOX/other.md" 2
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.bucket, .reason]' <<<"$output")" = '["LANDED","PR #875 merged, tree clean, next phase: Phase 2: rollout"]' ]
  rm "$HOME/.agent/queue/queued/20261103-100000-other.md"
  # a plan an item names by its own file name is never read through a copy
  copy '- [ ] Phase 1: fleet-sessions' '- [ ] Phase 2: rollout' '- [ ] Phase 3: docs'
  item own "$SANDBOX/quirky-donut.md" 1
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.bucket, .reason]' <<<"$output")" = '["LANDED","PR #875 merged, tree clean, next phase: Phase 2: rollout"]' ]
}

@test "end to end: the plan named for the session's item slug beats the plan its transcript landed against (ar-379)" {
  # 2026-11-10 agent-34 (item p7-leftovers-..., own plan fully ticked) ticked P7 in submit-logical-spindle.md
  # through agent-land --plan, so its pane plan was that one and it read LANDED on that plan's P4.
  local d
  landed_fixture   # the pane's plan: plan.md, phase 2 open
  mkdir -p "$HOME/.claude/plans" "$HOME/.agent/queue/running"
  printf 'slug: p7-leftovers\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nsessions: sid-9\n---\nleftovers\n' \
    > "$HOME/.agent/queue/running/20261103-100000-p7-leftovers.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.bucket, .next_phase]' <<<"$output")" = '["LANDED","Phase 2: rollout"]' ]
  # its own plan, fully ticked, is the one the row reads
  printf '# Own\n\n## Phases\n\n- [x] P7 leftovers (#875)\n' > "$HOME/.claude/plans/p7-leftovers.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.plan_file, .phases_done, .phases_total]' <<<"$output")" = "[\"$HOME/.claude/plans/p7-leftovers.md\",1,1]" ]
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, tree clean, its item p7-leftovers is still open with every phase done or queued' ]
  # a plan older than this claude is an earlier run's of a reused slug
  touch -d '2020-01-01' "$HOME/.claude/plans/p7-leftovers.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .plan_file <<<"$output")" = "$SANDBOX/plan.md" ]
  touch "$HOME/.claude/plans/p7-leftovers.md"
  # with several items here, the first one that has a plan names it
  printf 'slug: side-fix\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T09:00:00Z\nsessions: sid-9\n---\nside\n' \
    > "$HOME/.agent/queue/running/20261103-090000-side-fix.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .plan_file <<<"$output")" = "$HOME/.claude/plans/p7-leftovers.md" ]
  rm "$HOME/.agent/queue/running/20261103-090000-side-fix.md"
  # an item that moved on (done, as after its landing) still names its plan
  d="$HOME/.agent/queue/done/$(date +%F)"; mkdir -p "$d"
  mv "$HOME/.agent/queue/running/20261103-100000-p7-leftovers.md" "$d/"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -c '[.item.is, .plan_file]' <<<"$output")" = "[\"moved\",\"$HOME/.claude/plans/p7-leftovers.md\"]" ]
  rm "$d/20261103-100000-p7-leftovers.md"
  # negative control: an item of another session names no plan
  printf 'slug: p7-leftovers\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nsessions: sid-other\n---\nleftovers\n' \
    > "$HOME/.agent/queue/running/20261103-100000-p7-leftovers.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .plan_file <<<"$output")" = "$SANDBOX/plan.md" ]
}

@test "landed_named keeps only the PRs a plan's Phases section names" {
  phases_plan '- [x] Phase 1: scoring (#875)' '- [x] Phase 2: docs (o/r#42, #43)' '- [ ] Phase 3: rollout'
  printf '# Plan\n\nIgnored prose names #2118.\n' > "$SANDBOX/other.md"
  run landed_named '#2118' "$SANDBOX/plan.md"; [ "$output" = - ]
  run landed_named '#2118,#875,#42' "$SANDBOX/plan.md"; assert_output '#875'   # a cross-repo o/r#42 is not this repo's #42
  run landed_named '#87' "$SANDBOX/plan.md"; [ "$output" = - ]   # #875 is not #87
  run landed_named '#43' - "$SANDBOX/missing.md" "$SANDBOX/plan.md"; assert_output '#43'
  run landed_named '#2118' "$SANDBOX/other.md"; [ "$output" = - ]
}

@test "end to end: a merged PR no phase of the plan names is not claimed by the row (ar-2606)" {
  # 2026-11-16 hub/dotfiles:1 read "its PRs #2118 merged, next phase: P3": #2118 was a chore item of the
  # session, named by no phase, so the row said a phase landed that did not.
  landed_fixture
  local d="$HOME/.agent/queue/done/$(date +%F)"
  : > "$LEDGER_DIR/prs.tsv"
  mkdir -p "$d"
  printf 'slug: chore-x\nproject: p\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-08T02:51:57Z\nsessions: sid-9\npr: o/r#2118\nmerged: abc\nstatus: ok\noutcome: landed\nfinished: %s\n---\nchore\n' \
    "$(date -u +%FT%TZ)" > "$d/20261108-025157-chore-x.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [[ "$(jq -r .reason <<<"$output")" != *2118* ]]
  # the plan naming it makes it the phase's landing
  phases_plan '- [x] Phase 1: fleet-sessions (#875, #2118)' '- [ ] Phase 2: rollout'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [[ "$(jq -r .reason <<<"$output")" == *"its PRs #2118 merged"* ]]
}

@test "end to end: a plan-mode copy under ~/.claude*/plans reads its phases from the canonical ~/.agent/plans plan (ar-3465)" {
  # 2026-11-18 the tilecast coordinator read 0/5 overdue from a copy while 2/5 had landed in the canonical plan.
  landed_fixture
  local cp="$HOME/.claude/plans/quirky-donut.md" live="$HOME/.agent/plans/_live" proj="$HOME/.agent/plans/lab"
  mkdir -p "$HOME/.claude/plans" "$live" "$proj"
  copy() { local f="$1"; shift; { printf '# Plan\n\n## Phases\n\n'; printf '%s\n' "$@"; } > "$f"; }
  copy "$cp" '- [ ] P1 a' '- [ ] P2 b' '- [ ] P3 c'
  panel "$SANDBOX/wt" "$cp"
  read_plan() { run "$REPO_ROOT/.local/bin/fleet-sessions" --json; jq -c '[.plan_file, .phases_done, .phases_total]' <<<"$output"; }
  # no canonical plan: the copy is all there is
  [ "$(read_plan)" = "[\"$cp\",0,3]" ]
  # a canonical plan in _live wins, unless it is older than the copy (an earlier run's plan of a reused slug)
  copy "$live/quirky-donut.md" '- [x] P1 a (#1)' '- [x] P2 b (#2)' '- [ ] P3 c'
  touch -d '2020-01-01' "$live/quirky-donut.md"
  [ "$(read_plan)" = "[\"$cp\",0,3]" ]
  touch "$live/quirky-donut.md"
  [ "$(read_plan)" = "[\"$live/quirky-donut.md\",2,3]" ]
  # so does the one project dir that holds a real file of that name
  rm "$live/quirky-donut.md"; copy "$proj/quirky-donut.md" '- [x] P1 a (#1)' '- [ ] P2 b' '- [ ] P3 c'
  [ "$(read_plan)" = "[\"$proj/quirky-donut.md\",1,3]" ]
  # a project plan that is a link is found too
  mv "$proj/quirky-donut.md" "$SANDBOX/real.md"; ln -s "$SANDBOX/real.md" "$proj/quirky-donut.md"
  [ "$(read_plan)" = "[\"$proj/quirky-donut.md\",1,3]" ]
  # negative controls: two project dirs hold it, so which is canonical is unknown
  mkdir -p "$HOME/.agent/plans/other"; cp "$SANDBOX/real.md" "$HOME/.agent/plans/other/quirky-donut.md"
  [ "$(read_plan)" = "[\"$cp\",0,3]" ]
  # a plan already linked into ~/.agent/plans is read where it is, and a plan outside ~/.claude*/plans is untouched
  rm "$cp"; ln -s "$proj/quirky-donut.md" "$cp"
  [ "$(read_plan)" = "[\"$cp\",1,3]" ]
  panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  [ "$(read_plan | jq -r '.[0]')" = "$SANDBOX/plan.md" ]
}
