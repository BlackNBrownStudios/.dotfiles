#!/usr/bin/env bats
# agent-land: which item a PR lands on: the session item, --item, --supersedes, --repo, the merge proof, attribution and partial ownership.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'

# canon_gh: gh repo view answers from repo.canon.<owner>_<repo> (fails when absent), as the forge names a moved
# repo; every other call goes to the shared stub.
canon_gh() {
  mkdir -p "$BATS_TEST_TMPDIR/pre"
  cat >"$BATS_TEST_TMPDIR/pre/gh" <<'EOF'
#!/bin/bash
[ "$1 $2" = "repo view" ] || { PATH=${PATH#*:}; exec gh "$@"; }
cat "$NOTES_FIXTURE/repo.canon.${3//\//_}" || exit 1
EOF
  chmod +x "$BATS_TEST_TMPDIR/pre/gh"
  PATH="$BATS_TEST_TMPDIR/pre:$PATH"
}

@test "AGENT_QUEUE_ITEM is the default item; a board item closes its own row with lane and profile" {
  item fix-crash 'board:game:fix crash: on load' human bnb
  printf 'The change.\n\nItem: fix-crash\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  AGENT_QUEUE_ITEM=fix-crash run "$LAND" 42
  assert_success
  assert_line --index 11 'board: closed "fix crash: on load" with pr:o/r#42 commit:fedcba987654'
  run board_calls
  assert_output 'notes --profile bnb ptask game done fix crash: on load --proof pr:o/r#42 commit:fedcba987654'
}

@test "a row notes refuses for open children is un-started, and the landing passes (store row-parent-unstart)" {
  item crasher 'board:game:fix it' human
  mv "$SANDBOX/bin/notes" "$SANDBOX/notes.ok"
  # done is refused for open children; unstart and every other call succeed.
  cat >"$SANDBOX/bin/notes" <<'EOF'
#!/usr/bin/env bash
printf 'notes %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
case "$*" in
  *" done "*) echo "fix it has 2 open child row(s) (hp-1 hp-2); a parent is not closed over open children" >&2; exit 1 ;;
esac
exit 0
EOF
  chmod +x "$SANDBOX/bin/notes"
  run "$LAND" 42 --item crasher
  mv "$SANDBOX/notes.ok" "$SANDBOX/bin/notes"
  assert_success
  assert_line 'crasher: board row fix it un-started, it closes with its open children (hp-1 hp-2)'
  assert_line --index -1 'landed #42'
  run board_calls
  assert_output - <<'EOF'
notes ptask game done fix it --proof pr:o/r#42 commit:fedcba987654
notes ptask game unstart fix it
EOF
}

@test "a different notes refusal still fails the board step" {
  item crasher 'board:game:fix it' human
  mv "$SANDBOX/bin/notes" "$SANDBOX/notes.ok"
  printf '#!/usr/bin/env bash\necho "board locked" >&2; exit 1\nexec bash "$REPO_ROOT/tests/helpers/stubs/notes" "$@"\n' >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$LAND" 42 --item crasher
  mv "$SANDBOX/notes.ok" "$SANDBOX/bin/notes"
  assert_failure 1
  assert_output --partial 'board failed: board locked'
}

@test "an unstart that fails still fails the board step" {
  item crasher 'board:game:fix it' human
  mv "$SANDBOX/bin/notes" "$SANDBOX/notes.ok"
  printf '#!/usr/bin/env bash\ncase "$*" in *" done "*) echo "fix it has 2 open child row(s) (hp-1 hp-2); a parent is not closed over open children" >&2; exit 1 ;; *" unstart "*) exit 1 ;; esac\nexec bash "$REPO_ROOT/tests/helpers/stubs/notes" "$@"\n' >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$LAND" 42 --item crasher
  mv "$SANDBOX/notes.ok" "$SANDBOX/bin/notes"
  assert_failure 1
  assert_output --partial 'board failed: fix it has 2 open child row(s) (hp-1 hp-2)'
}

@test "an item taken from the session refuses a PR in another repo, before anything is touched" {
  repo_map
  ITEM_PROJECT=level item store 'board:level:store page' agent
  AGENT_QUEUE_ITEM=store run "$LAND" 42
  assert_failure 2
  assert_output --partial '#42 is in o/r (tools), and store, taken from $AGENT_QUEUE_ITEM, is a level item in game'
  assert_output --partial 'Pass --item store if this PR is that item'
  run grep -c 'pr edit\|pr checks\|pr merge\|^notes' <(not_recorded)
  assert_output 0
  run agent-queue show store --json
  assert_equal "$(jq -r '.state + " " + (.pr // "")' <<<"$output")" 'running '
}

@test "the same PR lands on that item when --item names it, and an item in the PR's repo needs no --item" {
  repo_map
  ITEM_PROJECT=level item store 'board:level:store page' agent
  AGENT_QUEUE_ITEM=other run "$LAND" 42 --item store
  assert_success
  assert_output --partial 'item: store done with pr:o/r#42'
  ITEM_PROJECT=tools item tool 'board:tools:tool fix' agent
  printf 'https://github.com/o/r/pull/43\n' >"$NOTES_FIXTURE/url"
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  # #43 is another PR, with its own body: #42's carries "Item: store" now.
  printf 'The change and why.\n\nItem: tool\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  AGENT_QUEUE_ITEM=tool run "$LAND" 43
  assert_success
  assert_output --partial 'item: tool done with pr:o/r#43'
}

@test "a sibling subagent's item that agent-queue mine returns refuses this PR, which its body does not name (ar-3047)" {
  # home-config #1195, 2026-11-18: two subagents of one coordinator share its session id; one added
  # its item and started agent-land on its PR, and the other's bare agent-land took that item.
  item qualify
  agent-queue claim qualify --sid sid-coord >/dev/null
  agent-queue set qualify open_pr=o/r#41 >/dev/null
  CLAUDE_CODE_SESSION_ID=sid-coord run "$LAND" 42
  assert_failure 2
  assert_output --partial "#42 (o/r#42) may be a side fix, not qualify's work, taken from agent-queue mine: its body has no \"Item: qualify\" line and qualify does not record it."
  untouched qualify
  # NEGATIVE CONTROL: named by --item, the same PR lands on it.
  CLAUDE_CODE_SESSION_ID=sid-coord run "$LAND" 42 --item qualify --partial
  assert_success
}

@test "an item taken from the session refuses a PR whose body names another item, and takes one that names it (ar-3047)" {
  item fix-crash
  item other-item
  printf 'The change.\n\nItem: other-item\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  AGENT_QUEUE_ITEM=fix-crash run "$LAND" 42
  assert_failure 2
  assert_output --partial 'its body names its item, other-item. Pass --item other-item for the item #42 is the work of'
  run grep -c 'pr edit\|pr checks\|pr merge\|^notes' <(not_recorded)
  assert_output 0
  # NEGATIVE CONTROL: a body that names this item lands, though its open_pr names an earlier PR.
  agent-queue set fix-crash open_pr=o/r#41 >/dev/null
  printf 'The change.\n\nItem: fix-crash\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  AGENT_QUEUE_ITEM=fix-crash run "$LAND" 42
  assert_success
  assert_output --partial 'item: fix-crash done with pr:o/r#42'
}

@test "a side fix in the item's own repo, its body naming no item, does not close the session's item (ar-3970)" {
  # unity-core-playground#2985, 2026-11-20: a coordinator's bare agent-land on an iOS side fix took
  # its overnight release watch from agent-queue mine, stamped "Item:" on the body and closed it.
  item watch-beta 'board:dotfiles:watch the beta cut'
  agent-queue claim watch-beta --sid sid-coord >/dev/null
  printf 'The iOS export fix.\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  CLAUDE_CODE_SESSION_ID=sid-coord run "$LAND" 42
  assert_failure 2
  assert_output --partial "#42 (o/r#42) may be a side fix, not watch-beta's work, taken from agent-queue mine: its body has no \"Item: watch-beta\" line"
  assert_output --partial 'add that line to the body or pass --item watch-beta; else give it its own item'
  untouched watch-beta
  # A placeholder names no item either.
  printf 'The iOS export fix.\n\nItem: <slug>\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  AGENT_QUEUE_ITEM=watch-beta run "$LAND" 42
  assert_failure 2
  assert_output --partial 'taken from $AGENT_QUEUE_ITEM: its body has no "Item: watch-beta" line'
  # NEGATIVE CONTROL: the side fix's own item, named by --item, takes it and the placeholder is rewritten.
  item ios-export
  AGENT_QUEUE_ITEM=watch-beta run "$LAND" 42 --item ios-export
  assert_success
  assert_output --partial 'item: ios-export done with pr:o/r#42'
  run grep -cx 'Item: ios-export' "$NOTES_FIXTURE/body"
  assert_output 1
  run agent-queue show watch-beta --json
  assert_equal "$(jq -r '.state + " " + (.pr // "")' <<<"$output")" 'running '
}

@test "a re-run on the PR the item records as open lands with no Item: line (ar-3047)" {
  item fix-crash
  agent-queue set fix-crash open_pr=o/r#42 >/dev/null
  AGENT_QUEUE_ITEM=fix-crash run "$LAND" 42
  assert_success
  assert_output --partial 'item: fix-crash done with pr:o/r#42'
}

@test "a re-run on one of several PRs the item records as open lands with no Item: line (ar-11430)" {
  # NEGATIVE CONTROL: own_item read open_pr: as one ref, so "o/r#42 o/p#9" never matched #42 and the landing was refused.
  item qualify
  agent-queue claim qualify --sid sid-coord >/dev/null
  agent-queue set qualify 'open_pr=o/r#42 o/p#9' >/dev/null
  CLAUDE_CODE_SESSION_ID=sid-coord run "$LAND" 42 --partial
  assert_success
  refute_output --partial 'may be a side fix'
}

@test "an item whose pr: names the repo's pre-move name lands its own PR, recorded under the forge's name (ar-8411)" {
  # NEGATIVE CONTROL: with no canonical answer from gh, old/r#42 is another open PR and settle_prior says "land it first".
  item ship
  agent-queue set ship pr=old/r#42 open_pr=old/r#42 >/dev/null
  canon_gh
  run "$LAND" 42 --item ship
  assert_failure
  assert_output --partial 'land it first'
  printf 'o/r\n' >"$NOTES_FIXTURE/repo.canon.old_r"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'land it first'
  assert_line 'landed #42'
  run agent-queue show ship --json
  assert_equal "$(jq -r '"\(.state) \(.pr) \(.closing_pr)"' <<<"$output")" 'done o/r#42 o/r#42'
}

@test "a done item whose pr: names the repo's pre-move name counts as this repo: a second PR is refused, dry run too (ar-8457)" {
  # NEGATIVE CONTROL: with no canonical answer from gh, old/r#41 reads as another repo and #43 lands beside it as 'more'.
  item ship
  agent-queue set ship pr=old/r#41 merged=fedcba9876543210fedcba9876543210fedcba98 >/dev/null
  agent-queue move ship done --status ok >/dev/null
  canon_gh
  printf 'o/r\n' >"$NOTES_FIXTURE/repo.canon.old_r"
  echo https://github.com/o/r/pull/43 >"$NOTES_FIXTURE/url"
  run "$LAND" 43 --item ship --dry-run
  assert_failure 2
  assert_output --partial 'queue item ship is done and already carries o/r#41, and an item carries one PR per repo'
  run "$LAND" 43 --item ship
  assert_failure 2
  assert_output --partial 'queue item ship is done and already carries o/r#41, and an item carries one PR per repo'
  run grep -e '^gh pr merge' "$LOG"
  assert_failure
  rm "$NOTES_FIXTURE/repo.canon.old_r"
  run "$LAND" 43 --item ship
  assert_success
  assert_line 'item: ship done with pr:o/r#43, beside old/r#41'
}

@test "an agent-lane board item closes its row with --owner agent" {
  item tidy 'board:dotfiles:tidy it' agent
  run "$LAND" 42 --item tidy --dry-run
  assert_success
  assert_line --index 21 'item: agent-queue set tidy pr=42 merged=<sha> partial= beside earlier PRs && gh api repos/<owner>/<repo>/pulls/42/files | agent-queue attribute tidy && agent-queue move tidy done --status ok'
  assert_line --index 22 'board: notes ptask dotfiles --owner agent done tidy it --proof pr:42'
  run agent-queue show tidy --json
  assert_equal "$(jq -r .state <<<"$output")" running
}

@test "an unknown or finished item is refused before the merge" {
  run "$LAND" 42 --item nope
  assert_failure 2
  assert_output --partial 'no queue item nope'
  item old
  agent-queue move old done --status ok
  run "$LAND" 42 --item old
  assert_failure 2
  assert_output --partial 'queue item old is done ok, not open'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
  run board_calls
  assert_output ''
}

# ar-8222: OtPvmy's resume ran "agent-land 3361 --item ar-2567" after reap had returned ar-2567 to its row
# behind the ask, and read "done cancelled, not open".
@test "an item returned to its row behind an answered ask is reopened and lands; a refused reopen merges nothing; a plain drop is still refused" {
  jq -n '{rows: [{project: "agent-runtime", owner: "agent", id: "ar-77", state: "open", tags_cased: ["ask/OtPvmy"]}]}' >"$NOTES_FIXTURE/board.json"
  mkdir -p "$AGENT_ASK_ROOT/dotfiles"
  printf 'id: OtPvmy\nstatus: answered\nanswer: yes\nanswered_by: human\n' >"$AGENT_ASK_ROOT/dotfiles/OtPvmy.md"
  item park 'board:agent-runtime:ar-77' agent
  # The session ended on its ask: reap's ask_home returns the item to its row.
  agent-queue return park --why "session dotfiles-agent-16 ended on ask OtPvmy: its board row waits on that ask" >/dev/null
  run agent-queue show park --json
  assert_output --partial '"end_reason":"returned"'
  printf 'The change.\n\nItem: park\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item park --dry-run
  assert_success
  assert_output --partial 'item: park was returned to its board row; a landing reopens it'
  run bash -c "agent-queue show park --json | jq -r .state"
  assert_output done
  # A row closed meanwhile: the reopen is refused, so nothing merges and the item stays done.
  jq -n '{rows: []}' >"$NOTES_FIXTURE/board.json"
  run "$LAND" 42 --item park
  assert_failure 2
  assert_output --partial 'could not be reopened, so nothing merged'
  refute_output --partial 'merge: #42 MERGED'
  run bash -c "agent-queue show park --json | jq -r .state"
  assert_output done
  jq -n '{rows: [{project: "agent-runtime", owner: "agent", id: "ar-77", state: "open", tags_cased: ["ask/OtPvmy"]}]}' >"$NOTES_FIXTURE/board.json"
  run "$LAND" 42 --item park
  assert_success
  refute_output --partial 'not open'
  assert_output --partial 'item: reopened park, returned to its board row, to land #42 under it'
  assert_output --partial 'item: park done with pr:o/r#42'
  run bash -c "agent-queue show park --json | jq -r '[.state, .status, .outcome, .pr] | join(\" \")'"
  assert_output 'done ok landed o/r#42'
  run board_calls
  assert_line 'notes ptask agent-runtime --owner agent start ar-77'
  assert_line --partial 'ptask agent-runtime --owner agent done ar-77 --proof pr:o/r#42'
  # NEGATIVE CONTROL: a cancel that is no return stays a closed decision.
  item gone 'board:agent-runtime:ar-78' agent
  agent-queue drop gone >/dev/null
  printf 'https://github.com/o/r/pull/43\n' >"$NOTES_FIXTURE/url"
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  run "$LAND" 43 --item gone
  assert_failure 2
  assert_output --partial 'queue item gone is done cancelled, not open'
}

@test "a re-run after a failed board step finds the item done with this PR and closes the row" {
  item fix 'board:game:fix it' human
  mv "$SANDBOX/bin/notes" "$SANDBOX/notes.ok"
  printf '#!/usr/bin/env bash\necho "board locked" >&2; exit 1\n' >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$LAND" 42 --item fix
  assert_failure 1
  assert_output --partial 'board failed: board locked'
  mv "$SANDBOX/notes.ok" "$SANDBOX/bin/notes"
  run "$LAND" 42 --item fix
  assert_success
  assert_line --index 1 'merge: #42 already MERGED, recording it'
  assert_line --index 5 'board: closed "fix it" with pr:o/r#42 commit:fedcba987654'
  echo https://github.com/o/r/pull/43 >"$NOTES_FIXTURE/url"
  run "$LAND" 43 --item fix
  assert_failure 2
  assert_output --partial 'queue item fix is done and already carries o/r#42, and an item carries one PR per repo'
}

@test "a task across two repos lands its second PR on its done item: one PR per repo, row closed once" {
  # NEGATIVE CONTROL: before ar-790 the second landing was refused as "done ok, not open".
  item split 'board:game:split it' human
  CLAUDE_CODE_SESSION_ID=sid-first run "$LAND" 42 --item split
  assert_success
  : >"$LOG"
  echo https://github.com/o/p/pull/552 >"$NOTES_FIXTURE/url"
  echo https://github.com/o/p.git >"$NOTES_FIXTURE/origin.url"
  printf 'abcdef0123456789abcdef0123456789abcdef01\n' >"$NOTES_FIXTURE/merge.oid"
  CLAUDE_CODE_SESSION_ID=sid-second run "$LAND" 552 --item split
  assert_success
  refute_output --partial 'could not record this session'
  assert_line 'item: split done with pr:o/p#552, beside o/r#42'
  assert_line 'board: left to its closing PR, o/r#42 (agent-land on that one closes the row if its board step failed)'
  assert_line 'landed #552'
  run board_calls
  assert_output ''
  run agent-queue show split --json
  assert_equal "$(jq -r .sessions <<<"$output")" 'sid-first sid-second'
  # Which session landed which PR, for the outcomes credit (ar-2779).
  assert_equal "$(jq -r .landed_by <<<"$output")" 'sid-first=o/r#42 sid-second=o/p#552'
  assert_equal "$(jq -r '"\(.state) \(.status) \(.pr) \(.merged)"' <<<"$output")" \
    'done ok o/r#42 o/p#552 fedcba9876543210fedcba9876543210fedcba98 abcdef0123456789abcdef0123456789abcdef01'
  # A re-run of either PR records nothing twice; a second PR in a repo the item carries is refused.
  run "$LAND" 552 --item split
  assert_success
  assert_line 'board: left to its closing PR, o/r#42 (agent-land on that one closes the row if its board step failed)'
  run agent-queue show split --json
  assert_equal "$(jq -r .pr <<<"$output")" 'o/r#42 o/p#552'
  echo https://github.com/o/p/pull/553 >"$NOTES_FIXTURE/url"
  run "$LAND" 553 --item split
  assert_failure 2
  assert_output --partial 'queue item split is done and already carries o/p#552, and an item carries one PR per repo'
}

@test "a done item with a bare pr: re-runs on its number and takes no PR from another repo" {
  item legacy
  agent-queue set legacy pr=42 merged=fedcba9876543210fedcba9876543210fedcba98 >/dev/null
  agent-queue move legacy done --status ok >/dev/null
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  touch "$NOTES_FIXTURE/head.foreign"
  run "$LAND" 42 --item legacy
  assert_success
  echo https://github.com/o/p/pull/552 >"$NOTES_FIXTURE/url"
  echo git@github.com:o/p.git >"$NOTES_FIXTURE/origin.url"
  run "$LAND" 552 --item legacy
  assert_failure 2
  assert_output --partial 'done and already carries a bare pr:42, which names no repo'
  run agent-queue show legacy --json
  assert_equal "$(jq -r .pr <<<"$output")" 42
}

@test "a bare number read against the wrong repo: a MERGED PR that is not the item's is refused, nothing recorded or edited" {
  # NEGATIVE CONTROL: before ar-886 this recorded an unrelated o/r#595 on the item (2026-11-07).
  item p3 'board:game:fill the names' human
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  echo https://github.com/o/r/pull/595 >"$NOTES_FIXTURE/url"
  printf 'agent-7\n' >"$NOTES_FIXTURE/head.ref"
  touch "$NOTES_FIXTURE/head.foreign"
  printf 'Item: some-other-item\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 595 --item p3
  assert_failure 1
  assert_output --partial 'match failed: #595 (o/r#595, from agent-7) is merged, and nothing ties it to p3'
  assert_output --partial 'with --repo <owner>/<repo>'
  refute_output --partial 'only its record is left'
  run grep -c '^gh pr edit\|^notes\|^dotfiles-autopull' <(not_recorded)
  assert_output 0
  run agent-queue show p3 --json
  assert_equal "$(jq -r '"\(.state) \(.pr // "-")"' <<<"$output")" 'running -'
}

@test "--supersedes: another session's merged PR lands the item whose own PR it replaced, which leaves pr: (bk-3)" {
  # 2026-11-11 unity-core-playground agent-17 closed #2271 for agent-5's merged #2276, whose body named agent-5's item.
  item other 'board:dotfiles:the other item'
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  touch "$NOTES_FIXTURE/head.foreign"
  printf 'The change.\nItem: other\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'If #42 replaced ship'"'"'s own PR and you closed that one: --supersedes <its number>'
  run "$LAND" 42 --item ship --supersedes 41
  assert_success
  assert_line 'supersedes: #41 closed, replaced by #42'
  assert_line 'landed #42'
  run agent-queue show ship --json
  assert_equal "$(jq -r '"\(.state) \(.status) \(.pr)"' <<<"$output")" 'done ok o/r#42'
  run grep -c 'pr edit' "$LOG"
  assert_output 0
  # an item that records its closed PR (a --pr-only run) drops it, so settle_prior does not refuse it
  item ship2 'board:dotfiles:ship it too' agent
  agent-queue set ship2 pr=o/r#41 >/dev/null
  printf '{"state":"CLOSED","headRefOid":"5eed","body":"no item line","createdAt":"2026-11-11T03:00:00Z"}\n' >"$NOTES_FIXTURE/sup.json"
  # the dry run drops it before the one-PR-per-repo gate too, as the real run does (ar-8808); without --supersedes it refuses
  run "$LAND" 42 --item ship2 --dry-run
  assert_failure 2
  assert_output --partial 'queue item ship2 is open and already carries o/r#41, and an item carries one PR per repo'
  run "$LAND" 42 --item ship2 --supersedes 41 --dry-run
  assert_success
  refute_output --partial 'one PR per repo'
  run "$LAND" 42 --item ship2 --supersedes 41
  assert_success
  run agent-queue show ship2 --json
  assert_equal "$(jq -r '"\(.state) \(.pr) \(.merged | length)"' <<<"$output")" 'done o/r#42 40'
}

@test "--supersedes refuses an open PR to land, and a superseded PR that is open, merged, not the item's or newer than the merge, touching nothing (bk-3)" {
  # NEGATIVE CONTROL: each would record #42 on ship with no tie between them.
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  touch "$NOTES_FIXTURE/head.foreign"
  printf 'Item: other\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  local args
  for args in 'OPEN|Item: ship|#41 in o/r is OPEN, not closed' 'MERGED|Item: ship|#41 merged, so nothing replaced it' \
              'CLOSED|Item: other|nothing ties #41 to ship' 'CLOSED|Item: ship|#42 merged before #41 was opened|2026-11-12T00:00:00Z'; do
    IFS='|' read -r st b want at <<<"$args"
    jq -nc --arg s "$st" --arg b "$b" --arg at "${at:-2026-11-11T03:00:00Z}" '{state: $s, headRefOid: "5eed", body: $b, createdAt: $at}' >"$NOTES_FIXTURE/sup.json"
    run "$LAND" 42 --item ship --supersedes 41
    assert_failure
    assert_output --partial "$want"
  done
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  rm "$NOTES_FIXTURE/sup.json"
  run "$LAND" 42 --item ship --supersedes 41
  assert_failure
  assert_output --partial '--supersedes takes a merged PR, and #42 is OPEN'
  run grep -c 'pr merge\|pr edit\|^notes' "$LOG"
  assert_output 0
  run agent-queue show ship --json
  assert_equal "$(jq -r '"\(.state) \(.pr // "-")"' <<<"$output")" 'running -'
}

@test "--supersedes reads when the PRs opened and merged under BSD date, which has no -d, offset or not (ar-9207)" {
  # The mac-mini's BSD date has no -d, so supersedes_mine died there: cannot read when #41 opened or #42 merged.
  local real; real=$(command -v date)
  printf '#!/usr/bin/env bash\nfor a; do case $a in -d* | --date*) echo "date: illegal option -- d" >&2; exit 1 ;; esac; done\nexec %q "$@"\n' "$real" >"$SANDBOX/bin/date"
  chmod +x "$SANDBOX/bin/date"
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  touch "$NOTES_FIXTURE/head.foreign"
  printf 'Item: other\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  # NEGATIVE CONTROL: Forgejo's -01:00 puts 08:00 at 09:00Z, after the 08:39Z merge; a parse that drops the offset passes it
  jq -nc '{state: "CLOSED", headRefOid: "5eed", body: "Item: ship", createdAt: "2026-11-11T08:00:00-01:00"}' >"$NOTES_FIXTURE/sup.json"
  run "$LAND" 42 --item ship --supersedes 41
  assert_failure
  assert_output --partial '#42 merged before #41 was opened'
  jq -nc '{state: "CLOSED", headRefOid: "5eed", body: "Item: ship", createdAt: "2026-11-11T05:00:00.5+02:00"}' >"$NOTES_FIXTURE/sup.json"
  run "$LAND" 42 --item ship --supersedes 41
  assert_success
  assert_line 'supersedes: #41 closed, replaced by #42'
  assert_line 'landed #42'
}

@test "a MERGED PR whose head is not in HEAD is the item's when its body names the item, CRLF or not" {
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  touch "$NOTES_FIXTURE/head.foreign"
  printf 'The change.\r\n\r\nItem: ship\r\nRemoved: none, a test body\r\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
}

@test "--repo: every gh pr and run call names the repo, and a checkout of another repo is refused before anything is touched" {
  echo https://github.com/o/p/pull/42 >"$NOTES_FIXTURE/url"
  run "$LAND" 42 --repo o/p --item ship
  assert_failure 1
  assert_output --partial 'repo failed: #42 is o/p#42 (--repo), but this checkout'"'"'s origin is o/r: run from a checkout of o/p, or pass --repo o/r for o/r#42'
  run grep -c '^gh pr edit\|^git -C . fetch' "$LOG"
  assert_output 0
  : >"$LOG"
  echo https://github.com/O/P/ >"$NOTES_FIXTURE/origin.url"
  run "$LAND" 42 --repo o/p --item ship
  assert_success
  assert_line 'item: ship done with pr:o/p#42'
  run grep -E '^gh (pr|run) ' "$LOG"
  refute_output --regexp '^gh (pr [a-z]+ 42|run list) (--[a-z]|$)'
  assert_output --partial 'gh pr merge 42 -R o/p --squash'
}

@test "outside a checkout with no repo known, a landing is refused before any gh call or merge (ar-2371)" {
  touch "$NOTES_FIXTURE/no.checkout"
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  run "$LAND" 42 --item ship
  assert_failure 2
  assert_output --partial 'is not a usable git checkout (fatal: not a git repository)'
  assert_output --partial 'Run it from a checkout of the PR repo'
  # only the guard's own probe ran: no gh call, no other git call
  run cat "$LOG"
  assert_output 'git rev-parse --show-toplevel'
  # a dry run reads no checkout, so it still prints its steps
  run "$LAND" 42 --repo o/r --item ship --dry-run
  assert_success
}

@test "--repo outside a checkout clones the repo sparse, enters the PR's branch, lands, and removes the clone (ar-8499)" {
  touch "$NOTES_FIXTURE/no.checkout"
  export AGENT_LAND_CLONES="$BATS_TEST_TMPDIR/clones"
  run "$LAND" 42 --repo o/r --item ship
  assert_success
  assert_output --partial "clone: no checkout of o/r here; working from $AGENT_LAND_CLONES/o--r-42 on pr-42"
  assert_line 'landed #42'
  run grep -E '^git (clone|checkout|-C .* sparse-checkout)' "$LOG"
  assert_line --index 0 "git clone -q --filter=blob:none --sparse https://github.com/o/r.git $AGENT_LAND_CLONES/o--r-42"
  assert_line --index 1 "git -C $AGENT_LAND_CLONES/o--r-42 sparse-checkout set .github .agent-land config docs scripts tests"
  assert_line --index 2 'git checkout -q -B pr-42 --track origin/pr-42'
  [ ! -e "$AGENT_LAND_CLONES/o--r-42" ]
}

@test "a re-run reuses the PR's clone, and a fork PR stays on the default branch, saying so (ar-8499)" {
  touch "$NOTES_FIXTURE/no.checkout"
  export AGENT_LAND_CLONES="$BATS_TEST_TMPDIR/clones"
  mkdir -p "$AGENT_LAND_CLONES/o--r-42/.git"
  printf 'true\n' >"$NOTES_FIXTURE/head.cross"
  run "$LAND" 42 --repo o/r --item ship --dry-run
  assert_success
  run "$LAND" 42 --repo o/r --item ship
  assert_output --partial "working from $AGENT_LAND_CLONES/o--r-42 on its default branch (the PR has no same-repo branch to enter)"
  run grep -c '^git clone' "$LOG"
  assert_output 0
}

@test "a repo the project map puts on Forgejo is not cloned from GitHub (ar-8499)" {
  touch "$NOTES_FIXTURE/no.checkout"
  export AGENT_LAND_CLONES="$BATS_TEST_TMPDIR/clones"
  export SO_FORGEJO_HOSTS=forgejo.example PROJECT_MAP_FILE="$SANDBOX/map.json"
  printf '{"forges":{"forgejo":"forgejo.example"},"trackers":{"x":{"forgejo":"o/r"}}}\n' >"$PROJECT_MAP_FILE"
  run "$LAND" 42 --repo o/r --item ship
  assert_failure 2
  assert_output --partial 'o/r lands on Forgejo, and the project map names no clone of it here, so nothing was read'
  run grep -c '^git clone' "$LOG"
  assert_output 0
}
