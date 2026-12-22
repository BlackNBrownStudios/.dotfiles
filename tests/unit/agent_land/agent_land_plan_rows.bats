#!/usr/bin/env bats
# agent-land: the board side of a landing: --plan ticks, the rows a phase closes, --item and its row, end-to-end joins on the real notes, submodule pins.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.
# shard-seconds: 44 (split from the old agent_land.bats and agent_land_part2.bats, pro rata to their measured seconds)

load 'common'

@test "--plan ticks exactly the named phase" {
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "6. agent-land"
  assert_success
  run cat "$PLAN"
  assert_output - <<'EOF'
## Phases

- [x] 1. done already (#1)
- [x] 6. agent-land (#42)
- [ ] 7. gate-then-land
- [ ] 6b. not this one
EOF
}

@test "the plan's rows: close with the PR's proof on its last phase only, each on its own board and lane" {
  printf '%s\n' '# plan' 'epic: ar-1' 'rows: ucp-134, AR-9 zz-77' '' '## Phases' '' '- [ ] 1. first' '- [ ] 2. last' >"$PLAN"
  jq -n '{rows: [{profile: "bnb", project: "game", owner: "human", id: "ucp-134", state: "open"},
    {profile: "personal", project: "agent-runtime", owner: "agent", id: "ar-9", state: "doing"},
    {profile: "personal", project: "dotfiles", owner: "agent", id: "ar-1", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  item one 'board:dotfiles:first' agent
  run "$LAND" 42 --item one --plan "$PLAN" --phase "1. first"
  assert_success
  refute_output --partial 'rows:'
  run grep -c 'done ucp-134\|done ar-9' "$LOG"
  assert_output 0
  item two 'board:dotfiles:last' agent
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  : >"$LOG"
  run "$LAND" 42 --item two --plan "$PLAN" --phase "2. last"
  assert_success
  assert_line 'rows: closed ar-9 on agent-runtime'
  assert_line 'rows: closed ucp-134 on game'
  assert_line 'rows: zz-77 is not one open row on any board, left as is'
  assert_line --index -1 'landed #42'
  run grep -E 'done (ucp-134|ar-9|ar-1)' "$LOG"
  assert_output - <<'EOF2'
notes --profile personal ptask agent-runtime --owner agent done ar-9 --proof pr:o/r#42 commit:fedcba987654
notes --profile bnb ptask game done ucp-134 --proof pr:o/r#42 commit:fedcba987654
EOF2
}

@test "an item's takes: closes with its own PR, not the plan's last phase; dry-run names them (ar-6921)" {
  printf '%s\n' '# plan' '' '## Phases' '' '- [ ] 1. first (independent), takes board row ucp-134' '- [ ] 2. last' >"$PLAN"
  jq -n '{rows: [{profile: "bnb", project: "game", owner: "human", id: "ucp-134", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  item one 'board:dotfiles:first' agent '' 'game:ucp-134'
  run "$LAND" 42 --item one --plan "$PLAN" --phase "1. first" --dry-run
  assert_line 'rows: close ucp-134 with pr:42, the rows the item takes (takes:)'
  # NEGATIVE CONTROL: an item with no takes: closes nothing, whatever its plan line says.
  item two 'board:dotfiles:last' agent
  run "$LAND" 42 --item two --plan "$PLAN" --phase "2. last" --dry-run
  refute_output --partial 'rows:'
  run "$LAND" 42 --item one --plan "$PLAN" --phase "1. first"
  assert_success
  assert_line 'rows: closed ucp-134 on game'
  run grep -E 'done ucp-134' "$LOG"
  assert_output 'notes --profile bnb ptask game done ucp-134 --proof pr:o/r#42 commit:fedcba987654'
  # A real landing of an item with no takes: still ticks its phase.
  run "$LAND" 43 --item two --plan "$PLAN" --phase "2. last"
  assert_success
  assert_line 'plan: ticked "2. last"'
  assert_line --index -1 'landed #43'
}

@test "an item's takes: close before its move to done pulls the rows after it, one held in Waiting too (ar-11160)" {
  # add --plan gates a phase's other rows #after/ the row it runs on, so they wait there and the move pulls them.
  jq -n '{rows: [{project: "agent-runtime", owner: "agent", id: "ar-7", state: "doing"},
                 {project: "agent-runtime", owner: "agent", id: "ar-8", state: "open", tags: ["after/ar-7"]}],
          waiting: [{project: "agent-runtime", owner: "agent", id: "ar-9", state: "open", section: "waiting", tags: ["after/ar-7"]},
                    {project: "agent-runtime", owner: "agent", id: "ar-10", state: "open", section: "waiting", tags: ["after/ar-7"]}]}' >"$NOTES_FIXTURE/board.json"
  item phase 'board:agent-runtime:ar-7' agent '' 'agent-runtime:ar-8 agent-runtime:ar-9'
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-queue.real"
  printf '%s\n' '#!/usr/bin/env bash' '[ "$1" != move ] || printf "aq %s\n" "$*" >>"$NOTES_FIXTURE/calls.log"' 'exec "${0%/*}/agent-queue.real" "$@"' >"$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  run "$LAND" 42 --item phase
  assert_success
  assert_line 'rows: closed ar-8 on agent-runtime'
  assert_line 'rows: closed ar-9 on agent-runtime'
  # NEGATIVE CONTROL: ar-10 waits on the same row, but the item does not take it.
  run grep -oE '^aq move phase done|done ar-[0-9]+' "$LOG"
  assert_output $'done ar-8\ndone ar-9\naq move phase done\ndone ar-7'
}

@test "a re-run on an item already done closes the rows it takes that the first run left open (ar-11160)" {
  jq -n '{rows: [{project: "agent-runtime", owner: "agent", id: "ar-7", state: "doing"}]}' >"$NOTES_FIXTURE/board.json"
  item phase 'board:agent-runtime:ar-7' agent '' 'agent-runtime:ar-8'
  run "$LAND" 42 --item phase
  assert_success
  # NEGATIVE CONTROL: the first run's board feed held no ar-8, so it closed none.
  run grep -c 'done ar-8' "$LOG"
  assert_output 0
  jq -n '{rows: [{project: "agent-runtime", owner: "agent", id: "ar-8", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  run "$LAND" 42 --item phase
  assert_success
  assert_line 'rows: closed ar-8 on agent-runtime'
}

@test "loose: a phase whose item filed open rows no phase line takes is refused before the merge, naming both ways out" {
  loose_fixture
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "2. last"
  assert_failure 1
  assert_output --partial "agent-land: loose failed: ship filed open row(s) ar-77 ar-78 that no phase of $PLAN takes. Two ways out: take each into the plan"
  assert_output --partial "or ask the human to drop it (agent-ask post)"
  run grep -c 'pr merge' "$LOG"
  assert_output 0
  run grep -c '^- \[x\] 2. last' "$PLAN"
  assert_output 0
}

@test "loose: with each row taken, by a phase line or the plan's rows: line, it lands" {
  loose_fixture
  printf '%s\n' '# plan' 'rows: ar-78' '' '## Phases' '' '- [x] 1. first (#1)' '- [ ] 3. fix the blocker, takes ar-77 (after 1)' '- [ ] 2. last' >"$PLAN"
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "2. last"
  assert_success
  assert_line --index -1 'landed #42'
  run grep -c 'pr merge' "$LOG"
  assert_output 1
}

@test "loose: a record it cannot read refuses rather than pass a loose row; --partial and an item of no plan are not checked" {
  loose_fixture
  touch "$NOTES_FIXTURE/log.fail"
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "2. last"
  assert_failure 1
  assert_output --partial 'loose failed: could not read the rows ship filed (notes log, notes board)'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
  run "$LAND" 42 --item ship --dry-run
  assert_line --partial "loose: plan_loose_rows $PLAN ship"
  run "$LAND" 42 --item ship --partial --dry-run
  refute_line --partial 'loose: '
}

@test "loose: the plan in the item, not --plan, is what it reads: an item with no plan: lands with loose rows on the record" {
  loose_fixture
  item two 'board:dotfiles:two' agent
  jq -nc '{action: "added", id: "ar-77", lane: "agent", by: "two", to: "agent-runtime", text: "two filed it too"}' >>"$NOTES_FIXTURE/log.jsonl"
  run "$LAND" 42 --item two
  assert_success
  refute_output --partial 'loose'
}

@test "a row another open item still works stays open for that item's landing (ar-1793)" {
  item twin 'board:dotfiles:ship it' agent
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'board: left "ship it" open, twin still works it (its landing closes it; if it is dropped: notes ptask dotfiles --owner agent done ship it --proof pr:o/r#42 commit:fedcba987654)'
  assert_line --index -1 'landed #42'
  run board_calls
  assert_output ''
  # NEGATIVE CONTROL: the last item on the row to land closes it.
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item twin
  assert_success
  assert_line 'board: closed "ship it" with pr:o/r#42 commit:fedcba987654'
  run board_calls
  assert_output 'notes ptask dotfiles --owner agent done ship it --proof pr:o/r#42 commit:fedcba987654'
}

@test "a plan or phase row another open item still works stays open; the rest close (ar-1793)" {
  printf '%s\n' '# plan' 'rows: ucp-134 ar-9' '' '## Phases' '' '- [ ] 1. only' >"$PLAN"
  jq -n '{rows: [{profile: "bnb", project: "game", owner: "human", id: "ucp-134", state: "open"},
    {profile: "personal", project: "agent-runtime", owner: "agent", id: "ar-9", state: "doing"}]}' >"$NOTES_FIXTURE/board.json"
  item fixer 'board:game:UCP-134' human bnb
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "1. only"
  assert_success
  assert_line 'rows: ucp-134 left open, fixer still works it (if it is dropped: notes --profile bnb ptask game done ucp-134 --proof pr:o/r#42 commit:fedcba987654)'
  assert_line 'rows: closed ar-9 on agent-runtime'
  run grep -E 'done (ucp-134|ar-9)' "$LOG"
  assert_output 'notes --profile personal ptask agent-runtime --owner agent done ar-9 --proof pr:o/r#42 commit:fedcba987654'
}

@test "a plan row another open item holds only through its takes: stays open, matched without case (ar-10893)" {
  printf '%s\n' '# plan' 'rows: ar-9' '' '## Phases' '' '- [ ] 1. only' >"$PLAN"
  jq -n '{rows: [{profile: "personal", project: "agent-runtime", owner: "agent", id: "ar-9", state: "doing"}]}' >"$NOTES_FIXTURE/board.json"
  item taker human '' '' 'agent-runtime:AR-9'
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "1. only"
  assert_success
  assert_line 'rows: ar-9 left open, taker still works it (if it is dropped: notes --profile personal ptask agent-runtime --owner agent done ar-9 --proof pr:o/r#42 commit:fedcba987654)'
  run grep -c ' done ar-9' "$LOG"
  assert_output 0
}

@test "a queue that cannot be read past the merge leaves the rows open with the command, and the plan still ticks (ar-1793)" {
  printf '%s\n' '# plan' 'rows: ar-9' '' '## Phases' '' '- [ ] 1. only' >"$PLAN"
  jq -n '{rows: [{profile: "personal", project: "agent-runtime", owner: "agent", id: "ar-9", state: "doing"}]}' >"$NOTES_FIXTURE/board.json"
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-queue.real"
  printf '%s\n' '#!/usr/bin/env bash' '[ "$1" != owner-check ] || exit 1' '[ "$1" != close-merged ] || exit 75' 'exec "${0%/*}/agent-queue.real" "$@"' >"$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "1. only"
  assert_success
  assert_line 'board: agent-queue owner-check failed, so "ship it" is not known free of another open item; close by hand: notes ptask dotfiles --owner agent done ship it --proof pr:o/r#42 commit:fedcba987654'
  assert_line 'plan: ticked "1. only"'
  assert_line 'rows: agent-queue close-merged failed (exit 75); close by hand: ar-9'
  assert_line --index -1 'landed #42'
  run grep -c ' done ' <(board_calls)
  assert_output 0
}

@test "the plan's rows: a deferred phase leaves them open; --dry-run names them only on the last phase" {
  printf '%s\n' 'rows: ucp-134' '## Phases' '- [ ] 1. first' '- [ ] 2. last' >"$PLAN"
  jq -n '{rows: [{profile: "bnb", project: "game", owner: "human", id: "ucp-134", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "1. first" --dry-run
  refute_output --partial 'rows:'
  sed -i 's/^- \[ \] 1. first/- [x] 1. first (#41)/' "$PLAN"
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "2. last" --dry-run
  assert_line 'rows: close ucp-134 with pr:42, the plan'"'"'s last phase'
  sed -i 's/^- \[x\] 1. first (#41)/- [-] 1. first: deferred, ar-2/' "$PLAN"
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "2. last"
  assert_success
  assert_line 'rows: left open, the plan deferred a phase: ucp-134'
  run grep -c 'done ucp-134' "$LOG"
  assert_output 0
}

@test "the plan's rows: a superseded plan's last phase does not close them, its other phases are another plan's (ar-3466)" {
  printf '%s\n' '# Plan' '' 'Superseded by #7' 'rows: ucp-134' '## Phases' '- [ ] 1. first' '- [ ] 2. last' >"$PLAN"
  jq -n '{rows: [{profile: "bnb", project: "game", owner: "human", id: "ucp-134", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "2. last" --dry-run
  refute_output --partial 'rows: close ucp-134'
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "2. last"
  assert_success
  assert_line 'rows: left open, the plan is superseded: ucp-134'
}

@test "the plan's rows: a board step that fails is a line with the command, and the landing still finishes" {
  printf '%s\n' 'rows: ucp-134' '## Phases' '- [ ] 6. agent-land' >"$PLAN"
  jq -n '{rows: [{profile: "bnb", project: "game", owner: "human", id: "ucp-134", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  cat >"$SANDBOX/bin/notes" <<EOF2
#!/usr/bin/env bash
case "\$*" in *'done ucp-134'*) echo 'no open row ucp-134' >&2; exit 1 ;; esac
exec bash "$REPO_ROOT/tests/helpers/stubs/notes" "\$@"
EOF2
  chmod +x "$SANDBOX/bin/notes"
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "6. agent-land"
  assert_success
  assert_line 'rows: ucp-134 not closed (no open row ucp-134): notes --profile bnb ptask game done ucp-134 --proof pr:o/r#42 commit:fedcba987654'
  assert_line --index -1 'landed #42'
}

@test "a phase that matches no unchecked line is refused before anything runs" {
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "9. missing"
  assert_failure 2
  assert_output --partial '0 unchecked lines'
  run ran
  assert_output ''
}

@test "--dry-run prints every step and runs nothing" {
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "6. agent-land" --dry-run
  assert_success
  assert_line --index 0 --partial 'item-line: gh pr view 42 --json body, then gh pr edit 42 --body-file -'
  assert_line --index 1 --partial 'head: git rev-parse HEAD must equal the PR'
  assert_line --index 2 --partial 'review: fleet-dispatch item-tier ship'
  assert_line --index 3 --partial 'workflow: gh api repos/<owner>/<repo>/pulls/42/files  (a PR that changes .github/workflows waits on a second agent'
  assert_line --index 4 --partial 'pin: git diff --raw origin/<base>...HEAD'
  assert_line --index 5 --partial 'quarantine: python3 scripts/test/quarantine.py report --json'
  assert_line --index 6 --partial 'shape: shape-grow --body - $(git merge-base HEAD origin/<base>) HEAD, unless a workflow at HEAD runs it'
  assert_line --index 7 --partial 'dups: skill-drift --dups --json --file <each doc the PR adds a line to>, on a .dotfiles .dotfiles-private PR'
  assert_line --index 8 --partial 'checks: gh pr checks 42, every 60s while one is pending'
  assert_line --index 9 --partial 'fetch: git fetch origin'
  assert_line --index 10 --partial 'overlay: on a BlackNBrownStudios/.dotfiles PR, the suites .github/workflows/queue-doc.yml names, run with the head against private main'
  assert_line --index 11 --partial 'validate: gh api repos/<owner>/<repo>/pulls/42/files | judge_work_level'
  assert_line --index 12 --partial 'red-main: on a GitHub base with a merge_queue rule and no --admin, pr_files | hub-cases red-main'
  assert_line --index 13 --partial 'merge: gh pr merge 42 --squash --match-head-commit'
  assert_line --index 14 --partial 'body: gh pr view 42 --json body | comms-lint --channel pr-body -'
  assert_line --index 15 --partial 'proof: gh pr view 42 --json mergeCommit'
  assert_line --index 16 --partial 'live: dotfiles-autopull --now .'
  assert_line --index 17 --partial 'prs: schedules-sync sync-prs <owner>/<repo>'
  assert_line --index 18 --partial 'mirror: POST <the forgejo_mirror the project map names for <owner>/<repo>; none, no step>/mirror-sync on Forgejo'
  assert_line --index 19 --partial 'split: gh search prs --owner <owner> --state open --match body -- "Item: ship"'
  assert_line --index 20 'item: agent-queue set ship pr=42 merged=<sha> partial= beside earlier PRs && gh api repos/<owner>/<repo>/pulls/42/files | agent-queue attribute ship && agent-queue move ship done --status ok'
  assert_line --index 21 'board: notes ptask dotfiles --owner agent done ship it --proof pr:42'
  assert_line --index 22 --partial 'plan: tick'
  run ran
  assert_output ''
  run grep -c '^- \[x\] 6' "$PLAN"
  assert_output 0
}

@test "an already merged PR is recorded without a second merge" {
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item ship
  assert_success
  assert_line --index 1 'merge: #42 already MERGED, recording it'
  run grep -c 'pr merge\|pr checks\|rev-list\|^git merge \|^git push' "$LOG"
  assert_output 0
}

@test "--item: the item gets the PR and moves to done; an item with no row closes none" {
  item tidy-loader
  CLAUDE_CODE_SESSION_ID=sid-l run "$LAND" 42 --item tidy-loader
  assert_success
  assert_line --index 9 'item: tidy-loader done with pr:o/r#42'
  assert_line --index 10 'landed #42'
  run board_calls
  assert_output ''
  run agent-queue show tidy-loader --json
  assert_equal "$(jq -r '"\(.state) \(.status) \(.pr) \(.sessions)"' <<<"$output")" 'done ok o/r#42 sid-l'
}

@test "an item with no row links the row its PR body's Task: line names and closes it on landing" {
  item tidy-loader
  printf 'The change.\nTask: ar-1\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  jq -n '{rows: [{profile: "personal", project: "dotfiles", owner: "agent", id: "ar-1", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  run "$LAND" 42 --item tidy-loader
  assert_success
  assert_line 'board: closed "ar-1" with pr:o/r#42 commit:fedcba987654'
  assert_line 'landed #42'
  run board_calls
  assert_output --partial 'notes --profile personal ptask dotfiles --owner agent done ar-1 --proof pr:o/r#42 commit:fedcba987654'
  # The link marks the row run first (agent-queue link), so a landing that stops short leaves it taken, not open
  # for a promote to queue a second item on (ar-6521).
  assert_output --partial 'notes --profile personal ptask dotfiles --owner agent run ar-1'
  run jq -r .row <<<"$(agent-queue show tidy-loader --json)"
  assert_output 'dotfiles:ar-1'
}

@test "a row linked to the item while it lands closes at the board step (ar-9890)" {
  item shape-grow
  # inbox-triage links the outbox row of an `add --running` item whenever its line lands: here during the merge.
  mkdir -p "$BATS_TEST_TMPDIR/pre"
  cat >"$BATS_TEST_TMPDIR/pre/gh" <<'EOF'
#!/bin/bash
[ "$1 $2" != "pr merge" ] || agent-queue link shape-grow agent-runtime:ar-9867 owner=agent >/dev/null
PATH=${PATH#*:}; exec gh "$@"
EOF
  chmod +x "$BATS_TEST_TMPDIR/pre/gh"
  PATH="$BATS_TEST_TMPDIR/pre:$PATH" run "$LAND" 42 --item shape-grow
  assert_success
  assert_line 'board: closed "ar-9867" with pr:o/r#42 commit:fedcba987654'
  run board_calls
  assert_output --partial 'notes ptask agent-runtime --owner agent done ar-9867 --proof pr:o/r#42 commit:fedcba987654'
}

@test "an item with no row links the row on another project named by Task: in its PR body" {
  item foamy-nyg-p16
  printf 'The change.\nTask: ar-4306\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  jq -n '{rows: [{profile: "personal", project: "agent-runtime", owner: "agent", id: "ar-4306", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  run "$LAND" 42 --item foamy-nyg-p16
  assert_success
  assert_line 'board: closed "ar-4306" with pr:o/r#42 commit:fedcba987654'
  assert_line 'landed #42'
  run board_calls
  assert_output --partial 'notes --profile personal ptask agent-runtime --owner agent done ar-4306 --proof pr:o/r#42 commit:fedcba987654'
  run jq -r .row <<<"$(agent-queue show foamy-nyg-p16 --json)"
  assert_output 'agent-runtime:ar-4306'
}

@test "an item with no row whose Task: names no row on any board lands with nothing linked (ar-4231)" {
  item tidy-loader
  printf 'The change.\nTask: ar-77\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  jq -n '{rows: [{profile: "personal", project: "dotfiles", owner: "agent", id: "ar-1", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  run "$LAND" 42 --item tidy-loader
  assert_success
  assert_line 'item-row: Task: ar-77 is not one open row, nor one done or dropped row, on any board, left unlinked'
  assert_line 'landed #42'
  run board_calls
  refute_output --partial ' done '
  run jq -r '.row // ""' <<<"$(agent-queue show tidy-loader --json)"
  assert_output ''
}

@test "an item with no row whose Task: names a row closed before it landed records that row and leaves it closed (ar-5591)" {
  item pr-o-r-42
  printf 'The change.\nTask: ucp-1925\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  jq -n '{rows: [], done: [{profile: "bnb", project: "unity-core-playground", owner: "agent", id: "ucp-1925", state: "done"}]}' >"$NOTES_FIXTURE/board.json"
  run "$LAND" 42 --item pr-o-r-42
  assert_success
  assert_line 'item-row: recorded unity-core-playground:ucp-1925 from the body'"'"'s Task: line, a row already closed'
  assert_line 'landed #42'
  run jq -r '"\(.row) \(.owner) \(.profile)"' <<<"$(agent-queue show pr-o-r-42 --json)"
  assert_output 'unity-core-playground:ucp-1925 agent bnb'
  # set, never link: the closed row is not marked run, nor reopened
  run board_calls
  refute_output --partial ' run ucp-1925'
  refute_output --partial 'reopen'
}

@test "a done item with no row links no Task: row on its second PR, since its board step leaves rows to the closing PR (ar-4231)" {
  item tidy-loader
  run "$LAND" 42 --item tidy-loader
  assert_success
  printf 'The change.\nTask: ar-1\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  jq -n '{rows: [{profile: "personal", project: "dotfiles", owner: "agent", id: "ar-1", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  : >"$LOG"
  echo https://github.com/o/p/pull/552 >"$NOTES_FIXTURE/url"
  echo https://github.com/o/p.git >"$NOTES_FIXTURE/origin.url"
  run "$LAND" 552 --item tidy-loader
  assert_success
  assert_line 'landed #552'
  refute_output --partial 'item-row:'
  run jq -r '.row // ""' <<<"$(agent-queue show tidy-loader --json)"
  assert_output ''
}

@test "an item that already has a row does not link a different row from Task: in the body" {
  printf 'The change.\nTask: ar-1\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  jq -n '{rows: [{profile: "personal", project: "dotfiles", owner: "agent", id: "ar-1", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'board: closed "ship it" with pr:o/r#42 commit:fedcba987654'
  run jq -r .row <<<"$(agent-queue show ship --json)"
  assert_output 'dotfiles:ship it'
}

@test "a PR URL that names no repo lands with no landed_by, since agent-queue refuses a bare #N there (ar-2779)" {
  item tidy-loader
  echo https://example.test/merge-request/42 >"$NOTES_FIXTURE/url"
  CLAUDE_CODE_SESSION_ID=sid-l run "$LAND" 42 --item tidy-loader
  assert_success
  assert_line 'landed #42'
  run agent-queue show tidy-loader --json
  assert_equal "$(jq -r '"\(.state) \(.status) \(.landed_by // "none")"' <<<"$output")" 'done ok none'
}

@test "a human item closes the story row agent-queue add filed for it, like a board item" {
  # NEGATIVE CONTROL: before P2 agent-land closed only `from: board:` rows, so this row stayed open.
  item menus human agent bnb
  agent-queue set menus row=db:db-12
  run "$LAND" 42 --item menus
  assert_success
  assert_line --index 10 'board: closed "db-12" with pr:o/r#42 commit:fedcba987654'
  run board_calls
  assert_output 'notes --profile bnb ptask db --owner agent done db-12 --proof pr:o/r#42 commit:fedcba987654'
}

@test "a row moved to another project's board closes where it sits by id, and the item follows it (ar-2751)" {
  # NEGATIVE CONTROL: agent-land closed on the recorded board only, so ucp-1594, moved to shape-city
  # after its promotion, failed the landing with "no open task matches" (#2836).
  # A closed copy of the id on the old board and a longer id beside it do not count.
  jq -n '{rows: [{profile: "personal", project: "shape-city", owner: "agent", id: "ucp-1594", state: "doing"},
    {profile: "personal", project: "unity-core-playground", owner: "agent", id: "ucp-1594", state: "done"},
    {profile: "personal", project: "unity-core-playground", owner: "agent", id: "ucp-15940", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  item cyl 'board:unity-core-playground:ucp-1594'
  run "$LAND" 42 --item cyl
  assert_success
  assert_line 'board: closed "ucp-1594" with pr:o/r#42 commit:fedcba987654, on shape-city, agent lane (recorded on unity-core-playground, agent lane)'
  assert_line 'item: cyl row: shape-city:ucp-1594'
  assert_line --index -1 'landed #42'
  run board_calls
  assert_output 'notes --profile personal ptask shape-city --owner agent done ucp-1594 --proof pr:o/r#42 commit:fedcba987654'
  run agent-queue show cyl --json
  assert_equal "$(jq -r '"\(.state) \(.row) \(.owner) \(.profile)"' <<<"$output")" 'done shape-city:ucp-1594 agent personal'
}

@test "a row on its recorded board, or on none, closes as recorded and leaves the item's row alone (ar-2751)" {
  jq -n '{rows: [{profile: "bnb", project: "db", owner: "agent", id: "db-12", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  item menus human agent bnb
  agent-queue set menus row=db:db-12
  run "$LAND" 42 --item menus
  assert_success
  assert_line 'board: closed "db-12" with pr:o/r#42 commit:fedcba987654'
  refute_output --partial 'row:'
  # No one open row carries the id (two boards do): the recorded board answers, as before.
  jq -n '{rows: [{profile: "bnb", project: "a", owner: "agent", id: "db-13", state: "open"}, {profile: "bnb", project: "b", owner: "agent", id: "db-13", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  item soup human agent bnb
  agent-queue set soup row=db:db-13
  : >"$LOG"
  run "$LAND" 42 --item soup
  assert_success
  refute_output --partial 'row:'
  run board_calls
  assert_output 'notes --profile bnb ptask db --owner agent done db-13 --proof pr:o/r#42 commit:fedcba987654'
  # A row on a lane with no ptask flag of its own (focus) is not followed: the recorded board answers.
  jq -n '{rows: [{profile: "bnb", project: "db", owner: null, id: "db-15", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  item stock human agent bnb
  agent-queue set stock row=db:db-15
  : >"$LOG"
  run "$LAND" 42 --item stock
  assert_success
  refute_output --partial 'row:'
  run board_calls
  assert_output 'notes --profile bnb ptask db --owner agent done db-15 --proof pr:o/r#42 commit:fedcba987654'
}

@test "a row moved to the human lane of its own board closes there, and the item takes the lane (ar-2751)" {
  jq -n '{rows: [{profile: "bnb", project: "db", owner: "human", id: "db-14", state: "open"}]}' >"$NOTES_FIXTURE/board.json"
  item stew human agent bnb
  agent-queue set stew row=db:db-14
  run "$LAND" 42 --item stew
  assert_success
  assert_line 'board: closed "db-14" with pr:o/r#42 commit:fedcba987654, on db, human lane (recorded on db, agent lane, profile bnb)'
  run board_calls
  assert_output 'notes --profile bnb ptask db done db-14 --proof pr:o/r#42 commit:fedcba987654'
  run agent-queue show stew --json
  assert_equal "$(jq -r '"\(.row) \(.owner)"' <<<"$output")" 'db:db-14 human'
}

@test "a hand-started session's own item is the record: no --item needed" {
  printf 'dotfiles-agent-9\n' >"$NOTES_FIXTURE/tmux.session"
  export TMUX="$SANDBOX/tmp/tmux-1000/default,123,0"
  item by-hand
  agent-queue set by-hand session=default:dotfiles-agent-9
  printf 'The change.\n\nItem: by-hand\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42
  assert_success
  assert_line --index 9 'item: by-hand done with pr:o/r#42'
  run agent-queue show by-hand --json
  assert_equal "$(jq -r '"\(.state) \(.pr)"' <<<"$output")" 'done o/r#42'
}

@test "two items recording this session are refused before the merge" {
  printf 'dotfiles-agent-9\n' >"$NOTES_FIXTURE/tmux.session"
  export TMUX="$SANDBOX/tmp/tmux-1000/default,123,0"
  item one
  item two
  agent-queue set one session=default:dotfiles-agent-9
  agent-queue set two session=default:dotfiles-agent-9
  rm "$AGENT_QUEUE_DIR"/running/*-ship.md
  run "$LAND" 42
  assert_failure
  assert_output --partial 'pass --item'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

# The real notes against a sandbox vault, because the stubs on both sides of the join would agree
# on a text key too. The CI rust job builds it and sets NOTES_BIN; a stale binary left in target/
# must not fail the Stop tier, so nothing here looks for one.
@test "end to end: a promoted row closes by id after its text was edited" {
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  ln -sf "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"   # the tools this drives ask `agent-hold` by name (stage and runners holds), on the sandbox HOME; notes reads none
  sheet="$HOME/.notes/lab/projects/current/game/README.md"
  mkdir -p "${sheet%/*}" "$HOME/.config/notes"
  : >"${sheet%/*}/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' '- [ ] fix the crash on load #low' '- [ ] fix the crash on save' >"$sheet"
  export PROJECT_MAP_FILE="$SANDBOX/map.json" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  echo '{"paths": {"/x/game": "game"}, "trackers": {"game": {"code": "gm"}}}' >"$PROJECT_MAP_FILE"

  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --raw '- [ ] fix the crash on load #low'
  assert_success
  assert_output --partial 'queued game: gm-1'
  run agent-queue show gm-1 --json
  assert_equal "$(jq -r '"\(.state) \(.priority) \(.from)"' <<<"$output")" 'queued low board:game:gm-1'
  grep -qF -- '- [/] fix the crash on load #low' "$sheet" || fail "row not started"

  agent-queue move gm-1 running
  sed -i 's/fix the crash on load/stop the load crash/' "$sheet"
  run "$LAND" 42 --item gm-1
  assert_success
  assert_output --partial 'board: closed "gm-1" with pr:o/r#42'
  run agent-queue show gm-1 --json
  assert_equal "$(jq -r .state <<<"$output")" done
  run notes ptask game list
  assert_output --partial 'fix the crash on save'
  refute_output --partial 'stop the load crash'
  grep -qE -- '- \[x\] stop the load crash .*id:gm-1' "$sheet" || fail "the edited row did not close: $(cat "$sheet")"
}

@test "end to end: a promoted phase item's other rows, held in Waiting, close as it lands and none starts as a session (ar-11160)" {
  real_notes_board
  ln -sf "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"
  sheet="$dir/README.md"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' '- [ ] feat(menu): the map #high' >"$sheet"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --raw '- [ ] feat(menu): the map #high'
  assert_success
  assert_output --partial 'queued game: gm-1'
  # The rows its phase also takes, as add --plan leaves them, and one it does not take.
  sed -i 's/^## Tasks$/## Waiting\n- [ ] feat(menu): the doors #high #after\/gm-1 <!-- id:gm-2 -->\n- [ ] feat(menu): the paint #high #after\/gm-1 <!-- id:gm-3 -->\n- [ ] feat(menu): the roof #high #at\/2099-01-01T00:00 <!-- id:gm-4 -->\n\n&/' "$sheet"
  agent-queue move gm-1 running
  # Set once it runs: the start gate holds an item on a taken row's #after/ its own row until #6780 (ar-11151).
  sed -i 's/^slug: gm-1$/&\ntakes: game:gm-2 game:gm-3/' "$AGENT_QUEUE_DIR"/running/*gm-1.md
  run "$LAND" 42 --item gm-1
  assert_success
  assert_output --partial 'board: closed "gm-1" with pr:o/r#42'
  for id in gm-1 gm-2 gm-3; do
    grep -qE -- "- \[x\] .*id:$id\b" "$sheet" || fail "$id did not close: $(cat "$sheet")"
  done
  grep -qE -- '- \[ \] .*id:gm-4\b' "$sheet" || fail "a row the item does not take closed: $(cat "$sheet")"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" pull-after gm-1
  assert_success
  # ship is the item setup runs in every case; pull-after adds none beside it.
  assert_equal "$(for st in queued running; do agent-queue list --state "$st" --json; done | jq -r .slug)" ship
}

@test "end to end: a hand item's story is filed started under its epic by add and closed by agent-land" {
  real_notes_board; export AGENT_CALLER_FAKE='{"kind":"human"}' # a person's own rows are filed, a runner's go to the outbox

  run agent-queue add --running --project game --epic gm-1 --slug title "feat(menu): the title screen"
  assert_success
  assert_line 'story gm-2 on the game agent board, under gm-1'
  grep -qE -- '^- \[/\] feat\(menu\): the title screen #of/gm-1 .*id:gm-2' "$dir/README.md" ||
    fail "no started story: $(cat "$dir/README.md")"

  run "$LAND" 42 --item title
  assert_success
  assert_output --partial 'board: closed "gm-2" with pr:o/r#42'
  grep -qE -- '^- \[x\] feat\(menu\): the title screen .*gm-2' "$dir/README.md" ||
    fail "the story did not close: $(cat "$dir/README.md")"
}

@test "end to end: --row links a filed row, files no second one, and agent-land closes it" {
  real_notes_board; export AGENT_CALLER_FAKE='{"kind":"human"}' # a person's own rows are filed, a runner's go to the outbox
  notes --profile personal ptask game --owner agent add --detail 'goal: the menu returns to the screen before it' --detail 'check: the menu test passes' -- 'fix(menu): the back button #size/s' >/dev/null
  run agent-queue add --running --project game --row gm-2 --slug back "work the filed row"
  assert_success
  grep -qE -- '^- \[/\] fix\(menu\): the back button .*id:gm-2' "$dir/README.md" ||
    fail "the row was not started: $(cat "$dir/README.md")"
  # the item's task is on the row as a detail line, so a plain return would keep it (ar-3159)
  grep -qF 'work the filed row' "$dir/README.md" || fail "the task is not on the row: $(cat "$dir/README.md")"
  run "$LAND" 42 --item back
  assert_success
  assert_output --partial 'board: closed "gm-2" with pr:o/r#42'
  grep -qE -- '^- \[x\] fix\(menu\): the back button .*gm-2' "$dir/README.md" ||
    fail "the linked row did not close: $(cat "$dir/README.md")"
  [ "$(grep -c 'back button' "$dir/README.md")" = 1 ] || fail "a second row was filed"

  # NEGATIVE CONTROL: the row is closed now, so the real notes refuses it and nothing is written.
  run agent-queue add --running --project game --row gm-2 --slug again "work it twice"
  assert_failure
  assert_output --partial '--row gm-2: not an open row on the game agent board'
  run agent-queue show again --json
  assert_failure
}

@test "end to end: a title naming a filed row works it, and the plan's rows: close with the last phase" {
  real_notes_board; export AGENT_CALLER_FAKE='{"kind":"human"}' # a person's own rows are filed, a runner's go to the outbox
  notes --profile personal ptask game --owner agent add --detail 'goal: the menu returns to the screen before it' --detail 'check: the menu test passes' -- 'fix(menu): the back button #size/s' >/dev/null
  printf '%s\n' '- [ ] feat(menu): a settings page the human asked for #size/s <!-- id:gm-9 -->' >>"$dir/README.md"
  run agent-queue add --running --project game --slug back "gm-2: fix the back button"
  assert_success
  assert_output --partial 'back works row gm-2, which its title names'
  # rows only: the item's task goes on the row as a detail line (brief_to_row, ar-3159), and it names the button too
  [ "$(grep -c '^- \[.\] .*back button' "$dir/README.md")" = 1 ] || fail "a second row was filed: $(cat "$dir/README.md")"
  grep -qxF '  gm-2: fix the back button' "$dir/README.md" || fail "the task is not on the row: $(cat "$dir/README.md")"
  printf '%s\n' '# plan' 'rows: gm-9' '' '## Phases' '' '- [ ] 1. the back button' >"$PLAN"
  run "$LAND" 42 --item back --plan "$PLAN" --phase "1. the back button"
  assert_success
  assert_output --partial 'board: closed "gm-2" with pr:o/r#42'
  assert_line 'rows: closed gm-9 on game'
  grep -qE -- '^- \[x\] feat\(menu\): a settings page .*gm-9' "$dir/README.md" ||
    fail "the plan's row did not close: $(cat "$dir/README.md")"
  grep -qE -- '^- \[ \] epic\(menu\): live menus' "$dir/README.md" || fail "the epic closed: $(cat "$dir/README.md")"
}

# ar-10649: a session or hand-queued item with no row landed unity-core-playground #3792, #3795 and #3804, and no
# closed row named them, so the version roll and `hub releases check` could not.
@test "end to end: an item with no row gets a done row from its title, recorded on it and closed with the PR; a canary or job item gets none" {
  real_notes_board; export AGENT_CALLER_FAKE='{"kind":"human"}' # a person's own rows are filed, a runner's go to the outbox
  rowless() { # rowless <slug> <from> <mode>: a running game item with a title and no row
    mkdir -p "$AGENT_QUEUE_DIR/running"
    printf 'slug: %s\nproject: game\nmode: %s\npriority: high\nfrom: %s\nagent: claude\ntitle: fix(menu): the save crash\nqueued: 2026-11-03T10:00:00Z\nstarted: 2026-11-03T10:00:00Z\n---\nfix the save crash\n' \
      "$1" "$3" "$2" >"$AGENT_QUEUE_DIR/running/20261103-100000-$1.md"
  }
  cp "$NOTES_FIXTURE/body" "$BATS_TEST_TMPDIR/body.open"
  rowless saved session oneshot
  run "$LAND" 42 --item saved
  assert_success
  assert_line 'item-row: added game:gm-2 for #42, an item with no row'
  assert_output --partial 'board: closed "gm-2" with pr:o/r#42 commit:'
  grep -qE -- '^- \[x\] fix\(menu\): the save crash #size/s .*#high .*id:gm-2' "$dir/README.md" ||
    fail "no done row: $(cat "$dir/README.md")"
  grep -qxF '  item: saved' "$dir/README.md" || fail "the row does not name its item: $(cat "$dir/README.md")"
  assert_equal "$(agent-queue show saved --json | jq -r '[.row, .owner, .profile, .state] | join(" ")')" 'game:gm-2 agent personal done'
  # NEGATIVE CONTROLS: work with a record of its own gets no row, as agent-queue's add files it none.
  for c in 'canaried canary oneshot' 'jobbed session job'; do
    read -r slug from mode <<<"$c"
    rowless "$slug" "$from" "$mode"
    printf 'OPEN\n' >"$NOTES_FIXTURE/state" # each control lands its own open PR, not the one saved merged
    cp "$BATS_TEST_TMPDIR/body.open" "$NOTES_FIXTURE/body"
    run "$LAND" 42 --item "$slug"
    assert_success
    refute_output --partial 'item-row: added'
    refute_output --partial 'gets no row'
    assert_equal "$(agent-queue show "$slug" --json | jq -r '.row // ""')" ''
  done
  [ "$(grep -c 'the save crash' "$dir/README.md")" = 1 ] || fail "a second row was filed: $(cat "$dir/README.md")"
}

@test "submodule: a clean checkout on the old pin moves to the merged pin, fetching it (ucp-671 #2506)" {
  sub_fixture
  run follow
  assert_success
  assert_output "submodule: moved sub from ${C1:0:8} to the new pin ${C2:0:8}"
  [ "$(git -C sub rev-parse HEAD)" = "$C2" ]
  run git status --porcelain
  assert_output ''
}

@test "submodule: a checkout with uncommitted changes stays on the old pin and says so" {
  sub_fixture
  echo two >sub/a.txt
  run follow
  assert_success
  assert_output --partial "submodule: left sub on the old pin ${C1:0:8}: it has uncommitted changes"
  [ "$(git -C sub rev-parse HEAD)" = "$C1" ]
  [ "$(cat sub/a.txt)" = two ]
}

@test "submodule: a checkout on a commit of its own stays there and says so" {
  sub_fixture
  git -C sub commit -q --allow-empty -m local-only
  local mine
  mine=$(git -C sub rev-parse HEAD)
  run follow
  assert_success
  assert_output --partial "submodule: left sub on ${mine:0:8}, neither the old pin ${C1:0:8} nor the new ${C2:0:8}"
  [ "$(git -C sub rev-parse HEAD)" = "$mine" ]
}

@test "submodule: an uninitialized submodule and an unchanged pin print nothing" {
  sub_fixture
  git submodule deinit -q -f sub
  run follow
  assert_success
  assert_output ''
  [ ! -e sub/.git ]
}

@test "submodule: a checkout already on the new pin is left alone, silently" {
  sub_fixture
  git -C sub fetch -q origin && git -C sub checkout -q "$C2"
  run follow
  assert_success
  assert_output ''
}

@test "submodule: run from a subdirectory, the paths are read from the toplevel and the checkout still moves" {
  sub_fixture
  mkdir deep && git merge -q --no-edit main && cd deep
  . "$REPO_ROOT/.local/lib/submodule-follow.sh"
  run submodule_follow "$PRE"
  assert_success
  assert_output "submodule: moved sub from ${C1:0:8} to the new pin ${C2:0:8}"
  [ "$(git -C ../sub rev-parse HEAD)" = "$C2" ]
}

@test "submodule: a checkout on a branch at the old pin stays on that branch and says so" {
  sub_fixture
  git -C sub checkout -q -b wip
  run follow
  assert_success
  assert_output "submodule: left sub on branch wip at the old pin ${C1:0:8}: move it by hand to the new pin ${C2:0:8}"
  [ "$(git -C sub symbolic-ref --short HEAD)" = wip ]
}

@test "submodule: an old rev that is not a commit says nothing was compared" {
  sub_fixture
  . "$REPO_ROOT/.local/lib/submodule-follow.sh"
  run submodule_follow deadbeef
  assert_success
  assert_output --partial 'submodule: no pins compared, deadbeef is not a commit'
}

# pin_gate (ar-8166): #4432, a stale branch, put .local/src/muxpoon back from b335dfa to 40c0d50. In
# sub_fixture main pins sub at C2 and the PR branch at C1, the stale checkout a merge leaves behind.
# pins_back runs the shipped gate, with origin/main at main, from the current directory.
pins_back() {
  . "$REPO_ROOT/.local/lib/submodule-follow.sh"
  source_untraced "$REPO_ROOT/.local/src/agent-land/agent-land"
  remote=origin base=main pr=42
  # The failure line as the entry prints it, without its record on the pipeline.
  fail() { printf 'agent-land: %s failed: %s\n' "$1" "$2" >&2; exit 1; }
  git update-ref refs/remotes/origin/main main
  pin_gate
}

# stale_pin: the PR merges main, then commits the stale checkout it left on C1, as `git add -A` would.
stale_pin() { git merge -q --no-edit main && git add sub && git commit -q -m 'stale pin'; }

@test "pin: a PR that moves sub back to an ancestor of main's pin is refused, naming both pins (ar-8166)" {
  sub_fixture
  stale_pin
  run pins_back
  assert_failure 1
  assert_output --partial "pin failed: sub pins ${C1:0:8}, an ancestor of origin/main's ${C2:0:8}; merged, the PR would undo submodule work main landed"
}

@test "pin: a PR that moves sub forward past main's pin passes, fetching the new commit" {
  sub_fixture
  git -C "$SANDBOX/subwork" commit -q --allow-empty -m c3
  C3=$(git -C "$SANDBOX/subwork" rev-parse HEAD)
  git -C "$SANDBOX/subwork" push -q origin main
  git merge -q --no-edit main
  git update-index --cacheinfo "160000,$C3,sub"
  git commit -q -m 'sub at c3'
  run pins_back
  assert_success
  assert_output ''
  git -C sub cat-file -e "$C3^{commit}"
}

@test "pin: a branch merely behind main's pin, never touching it, passes" {
  sub_fixture
  run pins_back
  assert_success
  assert_output ''
}

@test "pin: a pin beside main's, neither containing the other, is refused" {
  sub_fixture
  git -C sub commit -q --allow-empty -m side
  git add sub && git commit -q -m 'sub on a side commit'
  run pins_back
  assert_failure 1
  assert_output --partial "which does not contain origin/main's ${C2:0:8}"
}

@test "pin: a moved pin with no submodule checkout to compare it in is refused, naming the init, and the checkout is left as it was" {
  sub_fixture
  stale_pin
  git submodule deinit -q -f sub
  run pins_back
  assert_failure 1
  assert_output --partial "its checkout cannot compare them (git submodule update --init -- sub)"
  [ ! -e sub/.git ]
}

@test "pin: in agent-land's own clone an uninitialised submodule is initialised, then compared (ar-8499)" {
  sub_fixture
  stale_pin
  git submodule deinit -q -f sub
  clone_dir=$SANDBOX/clone run pins_back
  assert_failure 1
  assert_output --partial "pin failed: sub pins ${C1:0:8}, an ancestor of origin/main's ${C2:0:8}"
  [ -e sub/.git ]
}

@test "pin: in agent-land's own clone a submodule that cannot be initialised is refused, naming the init" {
  sub_fixture
  stale_pin
  git submodule deinit -q -f sub
  rm -rf .git/modules/sub
  sed -i "s#url = .*#url = $SANDBOX/missing.git#" .gitmodules
  clone_dir=$SANDBOX/clone run pins_back
  assert_failure 1
  assert_output --partial "its checkout cannot compare them (git submodule update --init -- sub)"
}

@test "pin: a base the head shares no history with stops the landing, so an unread diff never passes" {
  sub_fixture
  git checkout -q --orphan lone && git commit -q --allow-empty -m lone && git branch -q -f main lone && git checkout -q pr
  run pins_back
  assert_failure 1
  assert_output --partial "pin failed: no merge base of origin/main and HEAD, so the pins HEAD moves cannot be read"
}

@test "pin: run from a subdirectory, the pin is still read from the toplevel" {
  sub_fixture
  stale_pin
  mkdir deep && cd deep
  run pins_back
  assert_failure 1
  assert_output --partial "sub pins ${C1:0:8}, an ancestor"
}

@test "--plan on a pointer stub ticks the canonical plan, and the stub's own line beside it (ar-2513)" {
  printf '%s\n' '## Phases' '' '- [x] 1. first (#1)' '- [ ] 2. gate-then-land' '- [ ] 3. last' >"$SANDBOX/canon.md"
  printf '%s\n' "Phase 2 of $SANDBOX/canon.md" '' '## Phases' '' '- [ ] 2. gate-then-land' >"$SANDBOX/stub.md"
  run "$LAND" 42 --item ship --plan "$SANDBOX/stub.md" --phase "2. gate-then-land"
  assert_success
  assert_line "plan: $SANDBOX/stub.md is a pointer stub; its phases are in $SANDBOX/canon.md"
  run cat "$SANDBOX/canon.md"
  assert_output - <<'EOF2'
## Phases

- [x] 1. first (#1)
- [x] 2. gate-then-land (#42)
- [ ] 3. last
EOF2
  run grep -c '^- \[x\] 2. gate-then-land (#42)$' "$SANDBOX/stub.md"
  assert_output 1
  # negative control: a phase the canonical plan lacks is refused, whatever the stub says
  printf '%s\n' "Phase 2 of $SANDBOX/canon.md" '' '## Phases' '' '- [ ] 9. nope' >"$SANDBOX/stub.md"
  run "$LAND" 42 --item ship --plan "$SANDBOX/stub.md" --phase "9. nope"
  assert_failure
  assert_output --partial "plan: 0 unchecked lines"
}

@test "board step on a row already ticked still lands and ticks --plan (ar-4189)" {
  item fix 'board:game:gm-1' human
  jq -n '{rows: [], done: [{project: "game", owner: "human", id: "gm-1", state: "done"}]}' >"$NOTES_FIXTURE/board.json"
  mv "$SANDBOX/bin/notes" "$SANDBOX/notes.ok"
  printf '#!/usr/bin/env bash\ncase " $* " in *" done "*) echo "no open task matches '\''gm-1'\'' in game" >&2; exit 1 ;; esac\nexec "%s" "$@"\n' "$SANDBOX/notes.ok" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$LAND" 42 --item fix --plan "$PLAN" --phase "6. agent-land"
  mv "$SANDBOX/notes.ok" "$SANDBOX/bin/notes"
  assert_success
  assert_line 'board: "gm-1" was already closed, left as is'
  assert_line 'plan: ticked "6. agent-land"'
  assert_line --index -1 'landed #42'
}

@test "board step on a row no board lists as done on its project, or one dropped, lands as a line and still ticks --plan (ar-4189)" {
  item fix 'board:game:gm-1' human
  jq -n '{rows: [], done: [{project: "other", owner: "human", id: "gm-1", state: "done", marker: "id:gm-1 done:2026-11-01"},
    {project: "game", owner: "human", id: "gm-1", state: "done", marker: "id:gm-1 dropped:2026-11-02"}]}' >"$NOTES_FIXTURE/board.json"
  mv "$SANDBOX/bin/notes" "$SANDBOX/notes.ok"
  printf '#!/usr/bin/env bash\ncase " $* " in *" done "*) echo "no open task matches '\''gm-1'\'' in game" >&2; exit 1 ;; esac\nexec "%s" "$@"\n' "$SANDBOX/notes.ok" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$LAND" 42 --item fix --plan "$PLAN" --phase "6. agent-land"
  mv "$SANDBOX/notes.ok" "$SANDBOX/bin/notes"
  assert_success
  assert_line 'board: "gm-1" is neither open nor done on game (no open task matches '\''gm-1'\'' in game), left as is'
  refute_output --partial 'was already closed'
  assert_line 'plan: ticked "6. agent-land"'
  assert_line --index -1 'landed #42'
}

# hand_plan (ar-8335): an item that names no plan, landed with no --plan, ticks the one approved plan its board row has.
hand_plan_fixture() {
  HP_STORE="$HOME/.agent/plans"
  mkdir -p "$HP_STORE/_live"
  : >"$HP_STORE/approved.jsonl"
  item hand 'board:dotfiles:ar-7074' agent
}

@test "hand_plan: a plan named for the row, with one open phase, is ticked with the PR (ar-8335)" {
  hand_plan_fixture
  printf '%s\n' '# the work' '' '## Phases' '' '- [ ] 1. only phase' >"$HP_STORE/_live/ar-7074.md"
  run "$LAND" 42 --item hand
  assert_success
  assert_line --partial "is the approved plan for ar-7074; its one open phase is ticked"
  assert_line 'plan: ticked "1. only phase"'
  run grep -F -- '- [x] 1. only phase (#42)' "$HP_STORE/_live/ar-7074.md"
  assert_success
}

@test "hand_plan: an approved plan whose title names the row is ticked; a ledger plan that does not is left (ar-8335)" {
  hand_plan_fixture
  printf '%s\n' '# ar-7074: the notes job' '' '## Phases' '' '- [ ] 1. build it' >"$HP_STORE/_live/some-slug.md"
  printf '%s\n' '# ar-70741: another' '' '## Phases' '' '- [ ] 1. other' >"$HP_STORE/_live/other-slug.md"
  printf '%s\n' '{"epoch":1,"plan":"/x/.claude/plans/some-slug.md"}' '{"epoch":2,"plan":"/y/.claude/plans/other-slug.md"}' >"$HP_STORE/approved.jsonl"
  run "$LAND" 42 --item hand
  assert_success
  assert_line 'plan: ticked "1. build it"'
  run grep -c '(#42)' "$HP_STORE/_live/other-slug.md"
  assert_output 0
}

@test "hand_plan: no tick when it is not plain: a plan not in the ledger, two open phases, a superseded plan, two plans, --partial, an item that names a plan (ar-8335)" {
  hand_plan_fixture
  # a title naming the row in a plan the ledger never approved
  printf '%s\n' '# ar-7074 draft' '' '## Phases' '' '- [ ] 1. only' >"$HP_STORE/_live/draft.md"
  run "$LAND" 42 --item hand --dry-run
  assert_success
  refute_output --partial 'approved plan for'
  # NEGATIVE CONTROL: the same plan, approved, is found.
  printf '%s\n' '{"epoch":1,"plan":"/x/draft.md"}' >"$HP_STORE/approved.jsonl"
  run "$LAND" 42 --item hand --dry-run
  assert_line --partial "draft.md is the approved plan for ar-7074"
  # a title that only mentions the row, and a finished plan that opens with it
  printf '%s\n' '# Follow-up to ar-7074' '' '## Phases' '' '- [ ] 1. other' >"$HP_STORE/_live/draft.md"
  run "$LAND" 42 --item hand --dry-run
  refute_output --partial 'approved plan for'
  printf '%s\n' '# ar-7074 part 1' '' '## Phases' '' '- [x] 1. done (#9)' >"$HP_STORE/_live/draft.md"
  run "$LAND" 42 --item hand --dry-run
  refute_output --partial 'approved plan for'
  # two open phases: the PR may be either
  printf '%s\n' '# ar-7074' '' '## Phases' '' '- [ ] 1. a' '- [ ] 2. b' >"$HP_STORE/_live/ar-7074.md"
  rm "$HP_STORE/_live/draft.md"
  run "$LAND" 42 --item hand --dry-run
  refute_output --partial 'approved plan for'
  # superseded
  printf '%s\n' '# ar-7074' '' 'Superseded by other.md' '' '## Phases' '' '- [ ] 1. a' >"$HP_STORE/_live/ar-7074.md"
  run "$LAND" 42 --item hand --dry-run
  refute_output --partial 'approved plan for'
  # two different plans: the file named for the row and a ledger plan naming it
  printf '%s\n' '# ar-7074' '' '## Phases' '' '- [ ] 1. a' >"$HP_STORE/_live/ar-7074.md"
  printf '%s\n' '# ar-7074 too' '' '## Phases' '' '- [ ] 1. b' >"$HP_STORE/_live/two.md"
  printf '%s\n' '{"epoch":1,"plan":"/x/two.md"}' >"$HP_STORE/approved.jsonl"
  run "$LAND" 42 --item hand --dry-run
  refute_output --partial 'approved plan for'
  # --partial finishes no phase
  rm "$HP_STORE/_live/two.md"; : >"$HP_STORE/approved.jsonl"
  run "$LAND" 42 --item hand --partial --dry-run
  refute_output --partial 'approved plan for'
  # NEGATIVE CONTROL: with none of those, the dry run names the tick.
  run "$LAND" 42 --item hand --dry-run
  assert_line --partial 'ar-7074.md is the approved plan for ar-7074'
  assert_line --partial 'plan: tick "- [ ] 1. a"'
  # an item that names a plan of its own keeps it
  "$SANDBOX/bin/agent-queue" set hand "plan=$PLAN" >/dev/null
  run "$LAND" 42 --item hand --dry-run
  refute_output --partial 'approved plan for'
}

@test "a plan or taken row notes refuses for open children is un-started, not left started or failed (ar-8343)" {
  printf '%s\n' '# plan' 'rows: ar-9' '' '## Phases' '' '- [ ] 1. only' >"$PLAN"
  jq -n '{rows: [{profile: "personal", project: "agent-runtime", owner: "agent", id: "ar-9", state: "doing"}]}' >"$NOTES_FIXTURE/board.json"
  mv "$SANDBOX/bin/notes" "$SANDBOX/notes.ok"
  printf '#!/usr/bin/env bash\ncase "$*" in *" done ar-9 "*) printf "notes %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"; echo "ar-9 has 2 open child row(s) (ar-10 ar-11); a parent is not closed over open children" >&2; exit 1 ;; esac\nexec bash "$REPO_ROOT/tests/helpers/stubs/notes" "$@"\n' >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "1. only"
  mv "$SANDBOX/notes.ok" "$SANDBOX/bin/notes"
  assert_success
  assert_line 'ship: board row ar-9 un-started, it closes with its open children (ar-10 ar-11)'
  refute_output --partial 'rows: ar-9 not closed'
  assert_line --index -1 'landed #42'
  run grep -E ' (done|unstart) ar-9' "$LOG"
  assert_output - <<'EOF2'
notes --profile personal ptask agent-runtime --owner agent done ar-9 --proof pr:o/r#42 commit:fedcba987654
notes --profile personal ptask agent-runtime --owner agent unstart ar-9
EOF2
}

@test "a close notes refuses for another reason is still a line with the command, never an un-start (ar-8343)" {
  printf '%s\n' '# plan' 'rows: ar-9' '' '## Phases' '' '- [ ] 1. only' >"$PLAN"
  jq -n '{rows: [{profile: "personal", project: "agent-runtime", owner: "agent", id: "ar-9", state: "doing"}]}' >"$NOTES_FIXTURE/board.json"
  mv "$SANDBOX/bin/notes" "$SANDBOX/notes.ok"
  printf '#!/usr/bin/env bash\ncase "$*" in *" done ar-9 "*) echo "board locked" >&2; exit 1 ;; esac\nexec bash "$REPO_ROOT/tests/helpers/stubs/notes" "$@"\n' >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "1. only"
  mv "$SANDBOX/notes.ok" "$SANDBOX/bin/notes"
  assert_success
  assert_line 'rows: ar-9 not closed (board locked): notes --profile personal ptask agent-runtime --owner agent done ar-9 --proof pr:o/r#42 commit:fedcba987654'
  run grep -c ' unstart ' "$LOG"
  assert_output 0
}
