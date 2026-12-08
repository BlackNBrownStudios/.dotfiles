#!/usr/bin/env bats
# agentctl-inbox-triage link_item: a row `ptask file` wrote with the detail `item: <slug>` (agent-queue's story
# row for an item that ran with none, filed from the outbox) becomes that item's row through `agent-queue link`;
# a twin, a row with no item line and a failed link never fail the filing (ar-7103). Sourced with agent-queue
# stubbed; the link's own marking is tests/integ/agent_queue/agent_queue_story_row.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  LOG="$BATS_TEST_TMPDIR"
  say() { printf '%s\n' "$*" >>"$LOG/said"; }
  agent-queue() { printf '%s\n' "$*" >>"$LOG/aq"; }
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

# ar-7957: a line filed with #from/<slug> is what a returned row gated #outbox/<slug> waits on.
@test "a filed line with a #from writer moves the rows gated #outbox/<writer> to #after/<its row>, on the project's profile (ar-7957)" {
  regate_outbox level '- [ ] #agent #from/menus feat(menu): menus #size/s' lv-9
  run cat "$LOG/aq"
  assert_output 'outbox-filed menus level:lv-9 profile=bnb'
  : > "$LOG/aq"
  regate_outbox level '- [ ] #agent #from/menus. feat(menu): menus' lv-9
  run cat "$LOG/aq"
  assert_output 'outbox-filed menus level:lv-9 profile=bnb'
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
