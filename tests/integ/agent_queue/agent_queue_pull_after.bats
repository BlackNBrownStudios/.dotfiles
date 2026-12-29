#!/usr/bin/env bats
# fleet-dispatch pull-after end to end on the real notes: the rows gated #after/ a closed row, out of ## Waiting.
# shard-seconds: 3

load 'common'
load 'real_notes'

# 2026-12-21 (ar-11149): pull-after read the board's rows alone, so a plan's next phase, held in Waiting, sat until a
# pass ran release-waiting.
@test "end to end: pull-after queues the phase gated on the closed row out of Waiting, and leaves there a later phase and a later release's row" {
  real_notes_game
  printf '# M\n\n## Phases\n\n- [ ] P1 fix(menu): the back button\n- [ ] P2 feat(menu): the settings page (after 1; needs the button)\n- [ ] P3 feat(menu): the sound page (after 2; needs the settings page)\n' >"$SANDBOX/menu.md"
  run "$AQ" add --plan "$SANDBOX/menu.md" --project game --phase P1,P2,P3 --repeat --from shepherd --priority low
  assert_success
  assert_line --partial '-> game:gm-2 (#after/gm-1)'
  assert_line --partial '-> game:gm-3 (#after/gm-2)'
  awk '{ print } $0 == "## Waiting" { print "- [ ] feat(menu): the credits #low #owner/agent #v2.0.0 #after/gm-1 <!-- id:gm-7 -->" }' \
    "$dir/README.md" >"$dir/README.new" && mv "$dir/README.new" "$dir/README.md"
  notes --profile personal ptask game --owner agent "done" gm-1 --proof pr:o/r#42 >/dev/null
  # its item closes with it: both phases name the plan file, which the item would else still have
  "$AQ" drop menu-p1 --why "landed" >/dev/null
  for id in gm-2 gm-3 gm-7; do [[ " $(gm_ids waiting) " == *" $id "* ]] || fail "$id is not in Waiting: $(cat "$dir/README.md")"; done

  # A refused add puts the row back in Waiting, un-started, its gate still on it. promote runs the add in
  # its own process, so the refusal is a queue it cannot write.
  chmod a-w "$AGENT_QUEUE_DIR/queued"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" pull-after gm-1
  chmod u+w "$AGENT_QUEUE_DIR/queued"
  assert_output --partial 'could not queue game row, un-started: gm-2 ('
  [[ " $(gm_ids waiting) " == *" gm-2 "* ]] || fail "the refused gm-2 is not back in Waiting: $(cat "$dir/README.md")"

  run "$REPO_ROOT/.local/bin/fleet-dispatch" pull-after gm-1
  assert_success
  assert_output --partial 'queued game: gm-2'
  assert_output --partial 'pull-after gm-1: gm-2 is low priority, so a pass starts it in its turn'
  [ -n "$(item queued gm-2)" ] || fail "gm-2 was not queued: $output"
  [[ "$(gm_row 'settings page')" == '- [/] '* ]] || fail "gm-2 is not started on Tasks: $(cat "$dir/README.md")"
  # NEGATIVE CONTROLS: gm-3 waits on gm-2, and gm-7 is aimed past the open v1.0.0; neither was tried.
  for id in gm-3 gm-7; do
    [[ " $(gm_ids waiting) " == *" $id "* ]] || fail "$id left Waiting: $(cat "$dir/README.md")"
    refute_output --partial "$id"
  done
}
