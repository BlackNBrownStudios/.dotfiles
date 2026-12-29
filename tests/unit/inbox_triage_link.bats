#!/usr/bin/env bats
# agentctl-inbox-triage link_item: a row `ptask file` wrote with the detail `item: <slug>` (agent-queue's story
# row for an item that ran with none, filed from the outbox) becomes that item's row through `agent-queue link`;
# a twin, a row with no item line and a failed link never fail the filing (ar-7103); a second story row of an
# item that already works a row is dropped, never left open for dispatch to promote (ar-8401); the link names the
# board the row was filed on, never the inbox it came from (ar-9700). Sourced with
# agent-queue and notes stubbed; the link's own marking is tests/integ/agent_queue/agent_queue_story_row.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  source_untraced "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  say() { printf '%s\n' "$*" >>"$LOG/said"; }
  # `show` prints the item's row, ROW (none by default); every other verb is logged.
  agent-queue() {
    if [ "$1" = show ]; then printf '{"slug":"%s","row":%s}\n' "$2" "$(jq -n --arg r "${ROW:-}" '$r | select(. != "") // null')"; return; fi
    printf '%s\n' "$*" >>"$LOG/aq"
  }
  notes() { printf '%s\n' "$*" >>"$LOG/notes"; }
  BOARD='{"projects":[{"project":"level","profile":"bnb"}]}'
}

written() { printf 'filed feat(menu): menus\n  - [ ] feat(menu): menus #size/s <!-- id:lv-9 -->\n    the brief\n    item: %s\n' "$1"; }

@test "a written story row is linked to the item its detail names, on the project's profile" {
  link_item level "$(written menus)"
  run cat "$LOG/aq"
  assert_output 'link menus level:lv-9 profile=bnb'
}

@test "file_story writes the item line last: an item line the brief carried before it is not the one linked" {
  link_item level $'filed feat(menu): menus\n  - [ ] feat(menu): menus <!-- id:lv-9 -->\n    item: other\n    item: menus'
  run cat "$LOG/aq"
  assert_output 'link menus level:lv-9 profile=bnb'
}

@test "a twin, a row with no item line, or an item word inside the brief links nothing (negative control)" {
  link_item level $'filed feat(menu): menus\n  twin of open row lv-4'
  link_item level $'filed feat(menu): menus\n  - [ ] feat(menu): menus <!-- id:lv-9 -->\n    the brief'
  link_item level $'filed feat(menu): menus\n  - [ ] feat(menu): menus <!-- id:lv-9 -->\n    see item: menus for more'
  [ ! -e "$LOG/aq" ] || fail "linked: $(cat "$LOG/aq")"
}

@test "a failed link is said with the command and never fails the filing" {
  agent-queue() { echo "agent-queue: no item: menus" >&2; return 1; }
  run link_item level "$(written menus)"
  assert_success
  run cat "$LOG/said"
  assert_output --partial 'lv-9 not linked to item menus (agent-queue: no item: menus): agent-queue link menus level:lv-9 profile=bnb'
}

# ar-8401: a store-sync merge put a validate item's outbox line back after triage filed it as ar-8249, the item's
# row; filed again as ar-8254 and refused by the link, it stood open and dispatch promoted it as new work.
@test "a second story row of an item that already works a row is dropped, not linked or left open (ar-8401)" {
  ROW=level:lv-4
  link_item level "$(written menus)"
  [ ! -e "$LOG/aq" ] || fail "linked: $(cat "$LOG/aq")"
  run cat "$LOG/notes"
  assert_output 'ptask level --owner agent drop --why a second story row of item menus, which works level:lv-4 -- lv-9'
  run cat "$LOG/said"
  assert_output --partial 'lv-9 dropped, a second story row of item menus, which works level:lv-4'
}

@test "file_line after a dropped second story row: the item's row stands for it, no row counts as written, and the gate moves to that row (ar-8401)" {
  ROW=level:lv-4
  notes() {
    printf '%s\n' "$*" >>"$LOG/notes"
    case " $* " in *" file "*) written menus ;; esac
  }
  file_line level '- [ ] #agent #from/menus feat(menu): menus' 'feat(menu): menus'
  [ "$FILED_ID" = lv-4 ] || fail "FILED_ID=$FILED_ID"
  [ "$FILED_ROWS" = 0 ] || fail "FILED_ROWS=$FILED_ROWS"
  run cat "$LOG/aq"
  assert_output 'outbox-filed menus level:lv-4 profile=bnb'
  : >"$LOG/aq"
  ROW=other:ot-2
  file_line level '- [ ] #agent #from/menus feat(menu): menus' 'feat(menu): menus'
  [ -z "$FILED_ID" ] && [ "$FILED_ROWS" = 0 ] || fail "on another board: FILED_ID=$FILED_ID FILED_ROWS=$FILED_ROWS"
  [ ! -s "$LOG/aq" ] || fail "regated: $(cat "$LOG/aq")"
}

@test "the item's own row filed again, or an item with no row, is linked and nothing is dropped (negative control, ar-8401)" {
  ROW=level:lv-9
  link_item level "$(written menus)"
  ROW=''
  link_item level "$(written menus)"
  [ ! -e "$LOG/notes" ] || fail "dropped: $(cat "$LOG/notes")"
  run cat "$LOG/aq"
  assert_output $'link menus level:lv-9 profile=bnb\nlink menus level:lv-9 profile=bnb'
}

@test "a second story row whose drop fails is said with the command and never fails the filing (ar-8401)" {
  ROW=level:lv-4
  notes() { echo "notes: no open row lv-9" >&2; return 1; }
  run link_item level "$(written menus)"
  assert_success
  run cat "$LOG/said"
  assert_output --partial 'lv-9 is a second story row of item menus, which works level:lv-4, and was not dropped (notes: no open row lv-9): notes ptask level --owner agent drop'
}

# ar-7957: a line filed with #from/<slug> is what a returned row gated #outbox/<slug> waits on.
@test "a filed line with a #from writer moves the rows gated #outbox/<writer> to #after/<its row>, on the project's profile (ar-7957)" {
  regate_outbox level '- [ ] #agent #from/menus feat(menu): menus #size/s' lv-9
  run cat "$LOG/aq"
  assert_output 'outbox-filed menus level:lv-9 profile=bnb'
  : > "$LOG/aq"
  regate_outbox level '- [ ] #agent #from/menus. feat(menu): menus' lv-9
  run cat "$LOG/aq"
  assert_output 'outbox-filed menus level:lv-9 profile=bnb'
  # ar-9166: a line marked the blocker says so, so the row waits on it and not on a nice-to-have from the same item.
  : > "$LOG/aq"
  regate_outbox level '- [ ] #agent #from/menus fix(menu): menus #high #WHY/blocks-work' lv-9
  run cat "$LOG/aq"
  assert_output 'outbox-filed menus level:lv-9 profile=bnb blocker=yes'
}

@test "a line with no #from writer or no row changes nothing, and a failed move never fails the filing (ar-7957)" {
  regate_outbox level '- [ ] feat(menu): menus #size/s' lv-9
  regate_outbox level '- [ ] #from/menus feat(menu): menus #size/s' ""
  [ ! -e "$LOG/aq" ]
  agent-queue() { echo "row lv-3 did not move" >&2; return 1; }
  run regate_outbox level '- [ ] #from/menus feat(menu): menus' lv-9
  assert_success
  run cat "$LOG/said"
  assert_output --partial 'not moved to #after/lv-9'
}

# ar-10402: session ar-10387 ran `agent-queue add --plan ... --after outbox/ar-10387`; notes stamped the phase's line
# #from/ar-10387, so it read as the follow-up it waits on.
@test "a filed line that waits on its own writer (#outbox/<writer>) is no follow-up: no row moves onto it, and it is no blocker (ar-10402)" {
  regate_outbox level '- [ ] #agent #from/ar-10387 feat(x): P3 runs #high #outbox/AR-10387 #why/blocks-work' lv-9
  [ ! -e "$LOG/aq" ]
  local board='{"rows":[{"id":"lv-3","project":"level","state":"open","tags":["outbox/ar-10387"]}],"inbox":{"lines":[]}}'
  run blocker_of '- [ ] #from/ar-10387 feat(x): P3 runs #outbox/ar-10387 #why/blocks-work' "$board"
  assert_failure
  # NEGATIVE CONTROL: the real follow-up from the same item is still filed as the blocker and moves the gate.
  run blocker_of '- [ ] #from/ar-10387 fix(ci): the disk floor #why/blocks-work' "$board"
  assert_output 'level lv-3'
  regate_outbox level '- [ ] #agent #from/ar-10387 fix(ci): the disk floor #high' lv-10
  run cat "$LOG/aq"
  assert_output 'outbox-filed ar-10387 level:lv-10 profile=bnb'
}

# ar-9700: agent-land added after-deploy-2431-36100b9-home-config on agent-runtime (the landed item ar-9669's
# project); its story row went to the outbox, and triage filed it from agent-runtime's inbox onto home-config as
# hc-2138, then linked it as agent-runtime:hc-2138. The item's close missed the row and dispatch promoted it again.
@test "a row filed on another board (--project) is linked and regated on that board, so the item's close reaches it (ar-9700)" {
  BOARD='{"projects":[{"project":"agent-runtime","profile":"personal"},{"project":"home-config","profile":"personal"}]}'
  notes() {
    printf '%s\n' "$*" >>"$LOG/notes"
    case " $* " in *" file "*) printf 'filed check(deploy): recheck\n  - [ ] check(deploy): recheck #high <!-- id:hc-2138 -->\n    item: after-deploy-2431-36100b9-home-config\n' ;; esac
  }
  file_line agent-runtime '- [ ] #agent #from/ar-9669 #origin/agent-queue check(deploy): recheck #high' 'check(deploy): recheck' \
    --owner agent --project home-config --why 'model: an ops recheck'
  [ "$FILED_ID" = hc-2138 ] || fail "FILED_ID=$FILED_ID"
  run cat "$LOG/notes"
  assert_output --partial 'ptask agent-runtime --exact file --owner agent --project home-config'
  run cat "$LOG/aq"
  assert_output $'link after-deploy-2431-36100b9-home-config home-config:hc-2138 profile=personal\noutbox-filed ar-9669 home-config:hc-2138 profile=personal'
  # NEGATIVE CONTROL: with no --project the row is filed on the inbox's own board, and linked there.
  : >"$LOG/aq"
  notes() { case " $* " in *" file "*) printf 'filed check(deploy): recheck\n  - [ ] check(deploy): recheck <!-- id:ar-9701 -->\n    item: after-deploy-2431-36100b9-home-config\n' ;; esac; }
  file_line agent-runtime '- [ ] #agent #from/ar-9669 check(deploy): recheck' 'check(deploy): recheck' --owner agent
  run cat "$LOG/aq"
  assert_output $'link after-deploy-2431-36100b9-home-config agent-runtime:ar-9701 profile=personal\noutbox-filed ar-9669 agent-runtime:ar-9701 profile=personal'
}

@test "a second story row filed on another board is dropped on that board, and a free-text value naming a flag is not read as it (ar-9700)" {
  ROW=home-config:hc-1
  BOARD='{"projects":[{"project":"home-config","profile":"personal"}]}'
  notes() {
    printf '%s\n' "$*" >>"$LOG/notes"
    case " $* " in *" file "*) printf 'filed x\n  - [ ] check(deploy): recheck <!-- id:hc-2138 -->\n    item: menus\n' ;; esac
  }
  file_line agent-runtime '- [ ] #agent #from/menus check(deploy): recheck' 'check(deploy): recheck' \
    --as --project --project home-config --why --dup
  [ "$FILED_ID" = hc-1 ] || fail "FILED_ID=$FILED_ID"
  run grep -- ' drop ' "$LOG/notes"
  assert_output 'ptask home-config --owner agent drop --why a second story row of item menus, which works home-config:hc-1 -- hc-2138'
  run cat "$LOG/aq"
  assert_output 'outbox-filed menus home-config:hc-1 profile=personal'
}
