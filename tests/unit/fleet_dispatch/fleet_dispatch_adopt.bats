#!/usr/bin/env bats
# fleet-dispatch, adopt-prs: a stranded PR that no queue item names gets an owner item (ar-4011).
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in
# fleet_dispatch/common.bash.

load 'common'

# stranded <ref> <checks> <mergeable> [url] -- one PR fleet-bench prs lists as stranded with no owner
stranded() {
  local url=${4:-https://github.com/${1%#*}/pull/${1##*#}}
  jq -nc --arg r "$1" --arg c "$2" --arg m "$3" --arg u "$url" \
    '{ref: $r, url: $u, checks: $c, mergeable: $m, title: "fix(x): work", class: "stranded", owner: null}' >> "$SANDBOX/prs.jsonl"
}

# prs_stub -- fleet-bench prs --json answers with the PRs stranded() wrote
prs_stub() {
  stub fleet-bench "[ \"\$1 \$2\" = 'prs --json' ] || exit 0; jq -sc '{prs: .}' '$SANDBOX/prs.jsonl'"
  stub gh 'echo "gh $*" >> "$NOTES_FIXTURE/calls.log"; echo 0123456789abcdef0123456789abcdef01234567'
}

@test "adopt-prs: a stranded PR with no item gets a queued owner item: green and conflicting a lander, red fix-ci" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#1 SUCCESS MERGEABLE
  stranded o/game#2 FAILURE MERGEABLE
  stranded o/game#3 FAILURE CONFLICTING
  prs_stub
  run cmd_adopt_prs
  assert_success
  assert_output --partial 'adopted o/game#1 as pr-o-game-1 (land)'
  local h=0123456789abcdef0123456789abcdef01234567
  assert_equal "$(agent-queue show pr-o-game-1 --json | jq -r '[.state, .mode, .pr, .pr_owner, .land_tries, .tags] | join("|")')" "queued|oneshot|o/game#1|land|1 $h|adopt"
  assert_equal "$(agent-queue show pr-o-game-2 --json | jq -r '[.state, .pr_owner, .fix_tries] | join("|")')" "queued|fix|1 $h"
  assert_equal "$(agent-queue show pr-o-game-3 --json | jq -r '[.state, .pr_owner, .land_tries] | join("|")')" "queued|land|1 $h conflict"
  # The brief its session gets is the one own_parked_pr's requeue gets.
  run item_brief "$(agent-queue show pr-o-game-3 --json)" claude
  assert_output --partial 'in conflict with its base'
  run item_brief "$(agent-queue show pr-o-game-2 --json)" claude
  assert_output --partial '/fix-ci o/game#2'
}

@test "adopt-prs: pending checks, a non-GitHub PR, an unmapped repo and a PR whose item closed are left alone" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#4 PENDING MERGEABLE
  stranded o/game#5 SUCCESS UNKNOWN https://git.example/o/game/pulls/5
  stranded o/nowhere#6 SUCCESS MERGEABLE
  stranded o/game#7 SUCCESS MERGEABLE
  agent-queue add --project game --slug pr-o-game-7 "chore(review): land or close stranded PR o/game#7" >/dev/null
  agent-queue move pr-o-game-7 done --status failed >/dev/null
  prs_stub
  run cmd_adopt_prs
  assert_success
  refute_output --partial adopted
  for s in pr-o-game-4 pr-o-game-5 pr-o-nowhere-6; do [ -z "$(agent-queue show "$s" --json 2>/dev/null)" ] || fail "$s was adopted"; done
  assert_equal "$(agent-queue show pr-o-game-7 --json | jq -r .state)" done
  assert_not_called 'gh pr view'
}

@test "adopt-prs: --dry-run names what it would adopt and writes nothing" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#8 FAILURE MERGEABLE
  prs_stub
  run cmd_adopt_prs --dry-run
  assert_success
  assert_output 'would adopt o/game#8 as pr-o-game-8 (fix-ci)'
  [ -z "$(agent-queue show pr-o-game-8 --json 2>/dev/null)" ] || fail "the dry run queued pr-o-game-8"
  assert [ ! -e "$FLEET_DISPATCH_DIR/adopt-prs" ]
}

@test "adopt-prs: due once for each probe while the stranded-PR watch reads TRIP" {
  export ADOPT_WATCH_DIR="$SANDBOX/watch"
  mkdir -p "$ADOPT_WATCH_DIR" "$FLEET_DISPATCH_DIR"
  echo OK > "$ADOPT_WATCH_DIR/pr-stranded.state"; touch "$ADOPT_WATCH_DIR/pr-stranded.lastrun"
  run adopt_due
  assert_failure
  echo TRIP > "$ADOPT_WATCH_DIR/pr-stranded.state"
  run adopt_due
  assert_success
  : > "$SANDBOX/prs.jsonl"; prs_stub
  cmd_adopt_prs >/dev/null
  run adopt_due
  assert_failure
  touch -d '+1 min' "$ADOPT_WATCH_DIR/pr-stranded.lastrun"
  run adopt_due
  assert_success
}

@test "adopt-prs: one PR number in two repos gets two items, and a title with a newline stays one record" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#9 SUCCESS MERGEABLE
  stranded p/game#9 SUCCESS MERGEABLE
  jq -c '.title = "fix(x): two\nlines"' <<<"$(tail -n 1 "$SANDBOX/prs.jsonl")" > "$SANDBOX/last" &&
    { sed -i '$d' "$SANDBOX/prs.jsonl"; cat "$SANDBOX/last" >> "$SANDBOX/prs.jsonl"; }
  prs_stub
  run cmd_adopt_prs
  assert_success
  assert_output --partial 'adopted o/game#9 as pr-o-game-9'
  assert_output --partial 'adopted p/game#9 as pr-p-game-9'
  assert_equal "$(agent-queue show pr-p-game-9 --json | jq -r .pr)" 'p/game#9'
}

@test "adopt-prs: two PRs of a repo whose slug passes agent-queue's 40-character cut get two items" {
  project a-long-game-repository beta "$SANDBOX/repos/long"
  : > "$SANDBOX/prs.jsonl"
  stranded someorganization/a-long-game-repository#3501 SUCCESS MERGEABLE
  stranded someorganization/a-long-game-repository#3502 FAILURE MERGEABLE
  prs_stub
  run cmd_adopt_prs
  assert_success
  refute_output --partial 'could not queue'
  local s1 s2
  s1=$(agent-queue list --json 2>/dev/null | jq -r 'select(.pr == "someorganization/a-long-game-repository#3501") | .slug')
  s2=$(agent-queue list --json 2>/dev/null | jq -r 'select(.pr == "someorganization/a-long-game-repository#3502") | .slug')
  [ -n "$s1" ] && [ -n "$s2" ] && [ "$s1" != "$s2" ] || fail "one item each was not filed: '$s1' '$s2'"
  [ "${#s1}" -le 40 ] && [[ $s1 == *-3501 ]] || fail "slug $s1 does not fit 40 or lost its PR number"
  # A second probe finds both by slug and adopts neither again.
  run cmd_adopt_prs
  refute_output --partial adopted
}

@test "adopt-prs: an argument it does not know is refused before anything is read or written" {
  : > "$SANDBOX/prs.jsonl"; prs_stub
  run cmd_adopt_prs --dry
  assert_failure 2
  assert_output --partial 'usage: fleet-dispatch adopt-prs [--dry-run]'
  assert [ ! -e "$FLEET_DISPATCH_DIR/adopt-prs" ]
}

@test "adopt-prs: a full queue stops the adoptions, so no PR is filed as a plain board row the next probe adopts again" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#10 SUCCESS MERGEABLE
  stranded o/game#11 SUCCESS MERGEABLE
  stranded o/game#12 FAILURE MERGEABLE
  prs_stub
  export AGENT_QUEUE_CAP=1
  run cmd_adopt_prs
  assert_success
  assert_output 'adopted o/game#10 as pr-o-game-10 (land)'
  grep -q 'adopt-prs: the queue is at its cap, so o/game#11 and the PRs after it wait for the next probe' "$FLEET_DISPATCH_DIR/log.md"
  for s in pr-o-game-11 pr-o-game-12; do [ -z "$(agent-queue show "$s" --json 2>/dev/null)" ] || fail "$s was queued past the cap"; done
  run grep -rl 'land or close stranded PR o/game#11' "$NOTES_FIXTURE"
  assert_failure
  assert_equal "$(grep -c 'gh pr view' "$NOTES_FIXTURE/calls.log")" 1
}

@test "adopt-prs: an add the cap holds after the room was read stops the pass; a board that refuses one PR stops only that PR" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#13 SUCCESS MERGEABLE
  stranded o/game#14 SUCCESS MERGEABLE
  stranded o/game#15 SUCCESS MERGEABLE
  prs_stub
  # o/game#13's board refuses its row (exit 6, no cap); the queue then has room for one, read as more.
  agent-queue() {
    if [ "$1" = add ] && [[ " $* " == *" pr-o-game-13 "* ]]; then echo "agent-queue: game's board refused pr-o-game-13 (the reason is above): nothing was filed or kept" >&2; return 6; fi
    command agent-queue "$@"
  }
  queue_headroom() { echo 1; }
  export AGENT_QUEUE_CAP=1
  run cmd_adopt_prs
  assert_success
  assert_output --partial 'could not queue pr-o-game-13'
  assert_output --partial 'adopted o/game#14 as pr-o-game-14 (land)'
  grep -q 'adopt-prs: the queue cap held pr-o-game-15 (o/game#15)' "$FLEET_DISPATCH_DIR/log.md"
  for s in pr-o-game-13 pr-o-game-15; do [ -z "$(command agent-queue show "$s" --json 2>/dev/null)" ] || fail "$s was queued"; done
}

@test "adopt-prs: --dry-run stops where the queue's room ends, as the real pass does" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#16 SUCCESS MERGEABLE
  stranded o/game#17 FAILURE MERGEABLE
  prs_stub
  AGENT_QUEUE_CAP=1 run cmd_adopt_prs --dry-run
  assert_success
  assert_output "$(printf '%s\n' 'would adopt o/game#16 as pr-o-game-16 (land)' 'would stop at o/game#17: the queue is at its cap')"
}

@test "adopt-prs: an off project's stranded PR gets no owner item (DISPATCH_OFF_PROJECTS)" {
  project game beta "$SANDBOX/repos/game"
  : > "$SANDBOX/prs.jsonl"
  stranded o/game#1 SUCCESS MERGEABLE
  prs_stub
  DISPATCH_OFF_PROJECTS=game run cmd_adopt_prs
  assert_success
  refute_output --partial 'adopted'
  [ -z "$(item_state pr-o-game-1)" ]
  run grep -c 'adopt-prs: PR o/game#1 is stranded, but no worker covers game' "$LOG"
  assert_output 1
  # Negative control: back on, the same PR is adopted.
  DISPATCH_OFF_PROJECTS='' run cmd_adopt_prs
  assert_output --partial 'adopted o/game#1 as pr-o-game-1 (land)'
}

# ar-7876: an adopt item settled failed on a PR closed unmerged by decision left its board row open, so
# dispatch re-promoted it (pr-kblack0610-dotfiles-3595 -> ar-6458).
@test "reap: an adopt item failed on a PR closed unmerged by decision closes its board row and is not re-queued (ar-7876)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [/] chore(review): land or close stranded PR o/game#19 <!-- id:gm-1 -->'
  started_item pr-o-game-19 lab:game-agent-1 run '' 'auto:adopt'
  agent-queue set pr-o-game-19 pr=o/game#19 row=game:gm-1 lane=agent tags=adopt >/dev/null
  # The decision is not the newest comment: a bot note after it must not hide it.
  jq -nc '{state: "CLOSED", comments: [{body: "Closing: superseded by #25. Branch kept."}, {body: "preview deploy removed"}]}' > "$NOTES_FIXTURE/pr.json"
  gh_script '
    printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
    case "$*" in
      *state,comments*) jq -r "${@: -1}" "$NOTES_FIXTURE/pr.json" ;;
      *) echo "CLOSED - 1111111111111111111111111111111111111111 NONE MERGEABLE - -" ;;
    esac'
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item pr-o-game-19 (PR o/game#19 closed unmerged)'
  assert_output --partial 'dropped game: gm-1 (queue item pr-o-game-19: PR o/game#19 closed by decision: Closing: superseded by #25. Branch kept.)'
  grep -qF -- '- [x] chore(review): land or close stranded PR o/game#19' "$NOTES_FIXTURE/rows.game.agent" ||
    fail "row not closed: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  grep -qF -- 'dropped: PR o/game#19 closed by decision: Closing: superseded by #25. Branch kept.' "$NOTES_FIXTURE/rows.game.agent" ||
    fail "drop lost the decision: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  ! grep -q ' unstart ' "$NOTES_FIXTURE/calls.log" || fail "row was un-started"
  [ ! -s "$FLEET_DISPATCH_DIR/verdicts.jsonl" ] || fail "failed verdict recorded: $(cat "$FLEET_DISPATCH_DIR/verdicts.jsonl")"
  # Idempotent on the next reap, and fill does not re-queue the closed row.
  run cmd_reap
  assert_success
  refute_output --partial 'dropped'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill
  assert_success
  assert_equal "$(agent-queue list --json --state active | jq -s length)" 0
}

@test "reap: an adopt item closed with no decision comment, or a non-adopt item closed with one, still hands its row back" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [/] chore(review): land or close stranded PR o/game#20 <!-- id:gm-1 -->'
  row game agent gm-2 '- [/] fix(game): fix crash on load <!-- id:gm-2 -->'
  started_item pr-o-game-20 lab:game-agent-1 run '' 'auto:adopt'
  agent-queue set pr-o-game-20 pr=o/game#20 row=game:gm-1 lane=agent tags=adopt >/dev/null
  started_item gm-2 lab:game-agent-2 run '' 'board:game:gm-2'
  agent-queue set gm-2 pr=o/game#21 row=game:gm-2 lane=agent >/dev/null
  # A failure note with words a loose match would read as a decision.
  jq -nc '{state: "CLOSED", comments: [{body: "Closing: CI still red on lint, duplicate import, obsolete API; not needed until rework"}]}' > "$NOTES_FIXTURE/pr.20.json"
  jq -nc '{state: "CLOSED", comments: [{body: "Closing: superseded by #99"}]}' > "$NOTES_FIXTURE/pr.21.json"
  gh_script '
    printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
    case "$*" in
      *state,comments*) jq -r "${@: -1}" "$NOTES_FIXTURE/pr.$3.json" ;;
      *) echo "CLOSED - 1111111111111111111111111111111111111111 NONE MERGEABLE - -" ;;
    esac'
  run cmd_reap
  assert_success
  assert_output --partial 'un-started game: gm-1 (queue item pr-o-game-20 ended failed)'
  assert_output --partial 'un-started game: gm-2 (queue item gm-2 ended failed)'
  grep -qF -- '- [ ] chore(review): land or close stranded PR o/game#20' "$NOTES_FIXTURE/rows.game.agent" ||
    fail "adopt row without decision was not un-started: $(cat "$NOTES_FIXTURE/rows.game.agent")"
  grep -qF -- '- [ ] fix(game): fix crash on load' "$NOTES_FIXTURE/rows.game.agent" ||
    fail "non-adopt row was not un-started: $(cat "$NOTES_FIXTURE/rows.game.agent")"
}
