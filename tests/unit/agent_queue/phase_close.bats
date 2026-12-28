#!/usr/bin/env bats
# A plan-phase item closes done ok only with its phase ticked or a PR (ar-9096): ar-8827, P5 of a plan, found the
# same reds on its second run and closed ok with no PR and P5 still "- [ ]", so nothing was left to run P5.
# Negative controls: a ticked box "(no PR: ...)", a landed PR, and a failed close all close.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  sandbox_split_tool agent-queue
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_START=0
  unset AGENT_STORE_DIR AGENT_STORE_HOOK AGENT_QUEUE_ITEM
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,review,done}
  PLAN="$SANDBOX/ucp.md"
}

# plan <P5 line> -- the plan: P4 landed, then the given P5 line, carrying row ar-5 as add --plan marks it.
plan() { printf '%s\n' '# ucp' '' '## Phases' '' '- [x] P4: readmit (#10)' "$1 <!-- row:ar-5 -->" > "$PLAN"; }

# item <slug> <extra header lines> <body> -- a running item; add --plan's own adds plan:, phases: and row:.
item() {
  printf 'slug: %s\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\n%squeued: 2026-12-06T10:00:00Z\nstarted: 2026-12-06T10:05:00Z\n---\n%s\n' \
    "$1" "$2" "$3" > "$AGENT_QUEUE_DIR/running/20261206-100000-$1.md"
}

plan_item() { item "$1" "plan: $PLAN"$'\n'"phases: 5"$'\n''row: game:ar-5'$'\n'"$2" 'phase'; }

@test "done ok with no pr: on a phase whose box is open is refused and names the hold" {
  plan '- [ ] P5: extended readmit'
  plan_item ucp-p5 ''
  run agent-queue move ucp-p5 done --status ok
  assert_failure 9
  assert_output --partial "ucp-p5 is phase 5 of $PLAN, still \"- [ ]\" there, and has no pr:"
  assert_output --partial "agent-ask post --task ucp-p5"
  assert_output --partial 'done --status cancelled --why'
  [ -n "$(ls "$AGENT_QUEUE_DIR"/running/*-ucp-p5.md)" ] || fail "the refused item left running"
  # NEGATIVE CONTROL: a failed close is left alone
  run agent-queue move ucp-p5 done --status failed
  assert_success
}

@test "a board-row phase (its brief names the plan) with a box open is refused the same way" {
  plan '- [ ] P5: extended readmit'
  item ar-8827 '' "Phase 5 of the plan $PLAN: extended readmit"
  run agent-queue move ar-8827 done --status ok
  assert_failure 9
  assert_output --partial "ar-8827 is phase 5 of $PLAN"
  # Two phases in one brief: P4 is ticked, so only P5 is named.
  item ar-8828 '' "Phases 4 and 5 of the plan $PLAN: readmit"
  run agent-queue move ar-8828 done --status ok
  assert_failure 9
  assert_output --partial "ar-8828 is phase 5 of $PLAN"
}

@test "NEGATIVE CONTROL: a ticked box with no PR, or an open box with a landed PR, closes ok" {
  plan '- [x] P5: extended readmit (no PR: both Multi lanes red, nothing to change)'
  plan_item ucp-p5 ''
  run agent-queue move ucp-p5 done --status ok
  assert_success
  plan '- [ ] P5: extended readmit'
  plan_item ucp2-p5 'pr: o/r#12'$'\n''merged: 0123abcd'$'\n'
  run agent-queue move ucp2-p5 done --status ok
  assert_success
}

@test "NEGATIVE CONTROL: a report:, a plan that is gone, or a row no line carries is not judged" {
  plan '- [ ] P5: extended readmit'
  plan_item rep-p5 'report: docs/briefs/readmit.md'$'\n'
  run agent-queue move rep-p5 done --status ok
  assert_success
  plan_item gone-p5 ''
  sed -i "s|^plan: .*|plan: $SANDBOX/gone.md|" "$AGENT_QUEUE_DIR"/running/*-gone-p5.md
  run agent-queue move gone-p5 done --status ok
  assert_success
  # Its row's mark lost: phases: 1 now names another open line, which is not judged by number.
  printf '%s\n' '# ucp' '' '## Phases' '' '- [ ] another phase entirely' > "$PLAN"
  item word-p1 "plan: $PLAN"$'\n'"phases: 1"$'\n''row: game:ar-1'$'\n' 'phase'
  run agent-queue move word-p1 done --status ok
  assert_success
}

@test "a failed close settles with no bare temp a kill leaves in TMPDIR (#6089 review)" {
  # move ran the bash cmd_settle_after in a subshell with no SCRATCH: scratch_mktemp then fell back to $TMPDIR/tmp.XXXXXX,
  # which only a trailing rm removed. settle-after is native now (P219); a mktemp stub logs every template any helper is given.
  local real
  real="$(command -v mktemp)"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "${@: -1}" >> "%s/mktemp.log"\nexec "%s" "$@"\n' "$SANDBOX" "$real" > "$SANDBOX/bin/mktemp"
  chmod +x "$SANDBOX/bin/mktemp"
  plan '- [ ] P5: extended readmit'
  plan_item ucp-p5 ''
  : > "$SANDBOX/mktemp.log"
  run agent-queue move ucp-p5 done --status failed
  assert_success
  run grep -cxF "${TMPDIR:-/tmp}/tmp.XXXXXX" "$SANDBOX/mktemp.log"
  assert_output 0
  assert_equal "$(compgen -G "${TMPDIR:-/tmp}/agent-queue.*" || :)" ''
}

# board_rows <json rows> [<closed rows>] -- what the `notes` stub prints for `notes board --json` (open rows) and `--id` (those, plus
# the closed ones: a split parent is dropped, so only --id finds it).
board_rows() { printf '{"today":"2026-12-18","rows":%s,"done":%s}\n' "$1" "${2:-[]}" > "$NOTES_FIXTURE/board.json"; }

# split_parent <row id> <child ids> -- the closed row `notes ptask split` leaves: stamped dropped: split -> <ids>.
split_parent() { printf '[{"id":"%s","state":"done","marker":"id:%s filed:2026-12-17 dropped: split -> %s","tags":[]}]' "$1" "$1" "$2"; }

@test "a phase item whose row was split (an open child #from/<its row>) closes done ok with its box open (ar-10561)" {
  plan '- [ ] P5: extended readmit'
  plan_item ucp-p5 ''
  # plan_item works row ar-5: notes ptask split stamps that row and tags its children #from/ar-5.
  board_rows '[{"id":"ar-1","state":"open","tags":["from/ar-5"]}]' "$(split_parent ar-5 ar-1)"
  run agent-queue move ucp-p5 done --status ok
  assert_success
  [ -z "$(ls "$AGENT_QUEUE_DIR"/running/*-ucp-p5.md 2>/dev/null)" ] || fail "the split item stayed running"
  # A started child counts too, and so does one of several.
  plan_item ucp2-p5 ''
  board_rows '[{"id":"ar-2","state":"doing","tags":["from/ar-5"]}]' "$(split_parent ar-5 'ar-0, ar-2')"
  run agent-queue move ucp2-p5 done --status ok
  assert_success
}

@test "NEGATIVE CONTROL: no split, a follow-up row only, a closed or other item's child, or an unreadable board still refuses" {
  plan '- [ ] P5: extended readmit'
  plan_item nochild-p5 ''
  board_rows '[]'
  run agent-queue move nochild-p5 done --status ok
  assert_failure 9
  # An outbox follow-up carries #from/<its row> too, but its parent row was never split.
  board_rows '[{"id":"ar-3","state":"open","tags":["from/ar-5","why/blocks-work"]}]'
  run agent-queue move nochild-p5 done --status ok
  assert_failure 9
  # Split, but the only child is closed, or the open row is no child of this item.
  board_rows '[{"id":"ar-6","state":"open","tags":["from/other-item"]}]' "$(split_parent ar-5 ar-6)"
  run agent-queue move nochild-p5 done --status ok
  assert_failure 9
  board_rows '[]' "$(split_parent ar-5 ar-4)"
  run agent-queue move nochild-p5 done --status ok
  assert_failure 9
  rm -f "$NOTES_FIXTURE/board.json"
  run agent-queue move nochild-p5 done --status ok
  assert_failure 9
}
