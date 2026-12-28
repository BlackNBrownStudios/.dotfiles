#!/usr/bin/env bats
# agent-land: the PR body and the shape gate: the happy path, the Item line, body scoring and scratch copies, tier 3 and shape-grow.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.
# shard-seconds: 27 (split from the old agent_land.bats and agent_land_part2.bats, pro rata to their measured seconds)

load 'common'

@test "a --partial merge that fails leaves no partial marker (ar-2904)" {
  touch "$NOTES_FIXTURE/merge.fail"
  run "$LAND" 42 --item ship --partial
  assert_failure 1
  assert_output --partial 'merge failed: GraphQL: Pull request is not mergeable'
  run agent-queue show ship --json
  assert_equal "$(jq -r '.partial // ""' <<<"$output")" ''
}

@test "a merge that does not read MERGED stops before the board step" {
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'merge failed: #42 reads OPEN, not MERGED'
  run grep -c '^notes' <(not_recorded)
  assert_output 0
}

@test "happy path: each step once, in order, one line each" {
  run "$LAND" 42 --item ship --plan "$PLAN" --phase "6. agent-land"
  assert_success
  assert_output - <<'EOF'
item-line: added "Item: ship" to the body
shape: clean
subtract: none, a test body
checks: green
fetch: current with origin/main
protected: no protected file changed
validate: repo work, no second agent needed
merge: #42 MERGED at 01234567
body: passes comms-lint --channel pr-body
proof: evidence commit 0123456789abcdef is an ancestor of origin/main
item: ship done with pr:o/r#42
board: closed "ship it" with pr:o/r#42 commit:fedcba987654
plan: ticked "6. agent-land"
landed #42
EOF
  run cat "$LOG"
  assert_output - <<'EOF'
git rev-parse --show-toplevel
git -C . rev-parse --show-toplevel
gh pr view 42 --json state,baseRefName,url,headRefOid,isCrossRepository,headRefName -q .state + " " + .baseRefName + " " + .url + " " + .headRefOid + " " + (.isCrossRepository | tostring) + " " + .headRefName
git -C . rev-parse --show-toplevel
git -C . remote get-url origin
gh search prs --owner o --state open --match body --limit 100 --json number,repository,body -- Item: ship
git rev-parse HEAD
gh pr view 42 --json body -q .body
gh pr edit 42 --body-file -
notes ingest record --stage queue --action item-set --from dotfiles --item ship --id ship it --pr  --sha  --why open_pr=o/r#42 -- ship
gh api repos/o/r/rules/branches/main
gh api repos/o/r/branches/main/protection
git -C . rev-parse --path-format=absolute --git-common-dir
git -C . fetch -q origin
git merge-base --is-ancestor origin/main HEAD
git -C . rev-parse --path-format=absolute --git-common-dir
git -C . fetch -q origin
git rev-list --count HEAD..origin/main
gh api repos/o/r/pulls/42/files --paginate --jq .[] | .filename, (.previous_filename // empty)
git merge-base origin/main HEAD
git diff --raw -z --no-abbrev --no-renames origin/main...HEAD
git ls-tree --full-tree --name-only HEAD -- scripts/test/quarantine.py config/ci/quarantine.txt
git grep -qF shape-grow HEAD -- .github/workflows .forgejo/workflows
git merge-base HEAD origin/main
shape-grow --body - 5eedbase5eedbase HEAD
git merge-base HEAD origin/main
git diff --summary -M 5eedbase5eedbase HEAD
gh pr checks 42
gh pr checks 42 --json name,bucket,workflow
git rev-parse HEAD
gh run list --commit 0123456789abcdef --limit 100 --json databaseId,status,conclusion,workflowName,attempt,startedAt,createdAt
git -C . rev-parse --path-format=absolute --git-common-dir
git -C . fetch -q origin
git rev-list --count HEAD..origin/main
git log -1 --format=%B HEAD
git merge-base HEAD origin/main
git diff --name-only --no-renames 5eedbase5eedbase HEAD
git rev-parse HEAD
git merge-base origin/main HEAD
git diff --raw -z --no-abbrev --no-renames origin/main...HEAD
git ls-tree --full-tree --name-only HEAD -- scripts/test/quarantine.py config/ci/quarantine.txt
gh api repos/o/r/pulls/42/files --paginate --jq .[] | .filename, (.previous_filename // empty)
git merge-base --all origin/main HEAD
git diff --name-only -z --no-renames --no-relative --ignore-submodules=none origin/main...HEAD
gh pr view 42 --json labels -q [.labels[].name] | join(" ")
git rev-list --first-parent --merges origin/main..HEAD
gh pr merge 42 --squash --match-head-commit 0123456789abcdef
gh pr view 42 --json state -q .state
gh pr view 42 --json body -q .body
comms-lint --channel pr-body -
gh pr view 42 --json mergeCommit -q .mergeCommit.oid
git -C . rev-parse --git-dir
git -C . rev-parse --path-format=absolute --git-common-dir
git -C . fetch -q origin +refs/heads/main:refs/remotes/origin/main
git -C . rev-parse --verify --quiet refs/remotes/origin/main
git -C . rev-parse --verify --quiet fedcba9876543210fedcba9876543210fedcba98^{commit}
git -C . merge-base --is-ancestor fedcba9876543210fedcba9876543210fedcba98 refs/remotes/origin/main
git -C . rev-parse --short fedcba9876543210fedcba9876543210fedcba98
dotfiles-autopull --now . --bg
schedules-sync sync-prs o/r
notes ptask agent-runtime --owner agent retire --origin agent-land --within ledger:o/r:unlisted --keep
notes ingest record --stage land --action merged --from dotfiles --item ship --id ship it --pr o/r#42 --sha fedcba9876543210fedcba9876543210fedcba98 -- ship
gh pr view 42 --json body -q .body
git show origin/main:.agent-land/after-merge
notes ingest record --stage queue --action item-set --from dotfiles --item ship --id ship it --pr o/r#42 --sha fedcba9876543210fedcba9876543210fedcba98 --why pr=o/r#42 merged=fedcba9876543210fedcba9876543210fedcba98 partial= open_pr= closing_pr=o/r#42 -- ship
notes ingest record --stage queue --action item-moved --from dotfiles --item ship --id ship it --pr o/r#42 --sha fedcba9876543210fedcba9876543210fedcba98 --to done --why running -> done (ok) -- ship
notes ptask dotfiles --owner agent done ship it --proof pr:o/r#42 commit:fedcba987654
EOF
}

@test "a body with findings is scored after the merge and the landing still finishes" {
  printf '  lead-too-long: 170 chars before the first sentence ends, budget 140\n\n1 finding(s) for channel pr-body.\n' >"$NOTES_FIXTURE/lint.out"
  echo 1 >"$NOTES_FIXTURE/lint.rc"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'body: 1 finding(s) for channel pr-body. First: lead-too-long: 170 chars before the first sentence ends, budget 140'
  assert_line 'landed #42'
  run cat "$NOTES_FIXTURE/linted.txt"
  assert_output - <<'EOF'
The change and why.
Removed: none, a test body

Item: ship
EOF
}

@test "the scratch copy of the merged body in ~/.cache is deleted; other files stay" {
  mkdir -p "$HOME/.cache/tool"
  long=$(printf 'The change and why, at the length a real body has. %.0s' 1 2 3 4)
  printf '%s\nRemoved: none, a test body\n' "$long" >"$NOTES_FIXTURE/body"
  # the file gh pr create was given: no Item line (item-line added it), CRLF, a trailing blank
  printf '%s\r\nRemoved: none, a test body\r\n\n' "$long" >"$HOME/.cache/ship-pr.md"
  printf '%s\nRemoved: none, a test body\nItem: stale\n' "$long" >"$HOME/.cache/ship-pr.txt"
  printf '%s Edited later.\n' "$long" >"$HOME/.cache/other-pr.md"
  printf '%s\n' "$long" >"$HOME/.cache/ship.log"
  printf '%s\n' "$long" >"$HOME/.cache/tool/ship-pr.md"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "scratch: deleted $HOME/.cache/ship-pr.md, a copy of the merged body"
  assert_line "scratch: deleted $HOME/.cache/ship-pr.txt, a copy of the merged body"
  assert_line 'landed #42'
  run bash -c 'find "$HOME/.cache" -type f \( -name "*ship*" -o -name "other*" \) | sort'
  assert_output - < <(printf '%s\n' "$HOME/.cache/other-pr.md" "$HOME/.cache/ship.log" "$HOME/.cache/tool/ship-pr.md" | sort)
}

@test "a short merged body deletes no scratch file (negative control)" {
  # a short generic body ("Fix typo.") may be another session's unsent draft too
  mkdir -p "$HOME/.cache"
  printf 'The change and why.\n' >"$HOME/.cache/short.md"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'scratch:'
  assert [ -f "$HOME/.cache/short.md" ]
}

@test "a body of only its Item line deletes no blank scratch file (negative control)" {
  printf 'Item: ship\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  mkdir -p "$HOME/.cache"
  printf '\n\n' >"$HOME/.cache/blank.md"
  printf 'Item: ship\n' >"$HOME/.cache/item-only.md"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
  refute_output --partial 'scratch:'
  assert [ -f "$HOME/.cache/blank.md" ]
  assert [ -f "$HOME/.cache/item-only.md" ]
}

@test "item-line: a body that names the item is not edited" {
  printf 'The change.\n\nItem: ship\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_line --index 0 'item-line: present'
  run grep -c 'pr edit' "$LOG"
  assert_output 0
}

@test "item-line: a stale Item line is rewritten in place, not added twice" {
  printf 'The change.\nItem: old-slug\nTask: ar-1\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  run cat "$NOTES_FIXTURE/body"
  assert_output - <<'EOF'
The change.
Item: ship
Task: ar-1
Removed: none, a test body
EOF
}

@test "item-line: a MERGED PR's Item line naming another item is left alone (ar-4252)" {
  # NEGATIVE CONTROL: before ar-4252 this rewrote #42's "Item: old-slug" to "Item: ship", cutting old-slug's link.
  item old-slug 'board:dotfiles:the first item'
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  printf 'The change.\nItem: old-slug\nTask: ar-1\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_output --partial 'item-line: merged body names another item (old-slug), left as is'
  run grep -c 'pr edit' "$LOG"
  assert_output 0
  run cat "$NOTES_FIXTURE/body"
  assert_output - <<'EOF2'
The change.
Item: old-slug
Task: ar-1
Removed: none, a test body
EOF2
}

@test "item-line: a MERGED PR's placeholder or unknown Item line is still rewritten (ar-4252)" {
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  printf 'The change.\nItem: <slug>\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  refute_output --partial 'left as is'
  run grep -cx 'Item: ship' "$NOTES_FIXTURE/body"
  assert_output 1
  printf 'The change.\nItem: no-such-item\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  run grep -cx 'Item: ship' "$NOTES_FIXTURE/body"
  assert_output 1
}

@test "item-line: a body that cannot be edited stops before the checks and the merge" {
  cp "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.real"
  gh_script <<'EOF'
[ "$1 $2" != 'pr edit' ] || { printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"; echo 'HTTP 403' >&2; exit 1; }
. "$NOTES_FIXTURE/gh.real"
EOF
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'item-line failed: gh pr edit: HTTP 403'
  run grep -c 'pr checks\|pr merge\|^notes' <(not_recorded)
  assert_output 0
}

@test "a body that cannot be scored says why and does not fail the landing" {
  printf 'comms-lint: prose checker not found: nope.py (set COMMS_PROSE_CHECK)\n' >"$NOTES_FIXTURE/lint.out"
  echo 2 >"$NOTES_FIXTURE/lint.rc"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'body: not scored (comms-lint: prose checker not found: nope.py (set COMMS_PROSE_CHECK))'
  assert_line 'landed #42'
}

@test "a failing check never reaches the body score (negative control)" {
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.out"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  run "$LAND" 42 --item ship
  assert_failure 1
  run grep -c 'comms-lint' "$LOG"
  assert_output 0
}

@test "a stopped landing is on the record with its step and cause; a refusal and a dry run are not" {
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.out"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  run "$LAND" 42 --item ship
  assert_failure 1
  run grep -- '--action land-failed' "$LOG"
  assert_success
  assert_output --partial '--item ship --id ship it --pr o/r#42 --why checks: Checks'
  : >"$LOG"
  run "$LAND" 42 --item ship --dry-run --no-such-flag
  assert_failure 2
  run "$LAND" 42 --item ship --dry-run
  run grep -c -- '--action land-failed' "$LOG"
  assert_output 0
}

# The tier-3 gate rides on the item, not on how it was queued: a session's `agent-queue add` on a
# harness project skips the judge, so its untiered item still needs review and checks that ran.
@test "tier 3: a hand-added cleanup item on agent-runtime needs a Review: line and green checks to merge" {
  ITEM_PROJECT=agent-runtime item prune 'human'
  run "$LAND" 42 --item prune
  assert_failure 1
  assert_output --partial 'review failed: tier-3 item prune: no "Review: /code-review <level>, <what it found and what you did>" line in the PR body'
  run grep -c 'pr checks\|pr merge' "$LOG"
  assert_output 0

  # A Review: line that names no /code-review pass, or says n/a, is no review.
  for line in 'Review: n/a' 'Review: /code-review high, n/a' 'Review: /code-review high,' 'Review: looked at it'; do
    printf 'The change.\n\n%s\n' "$line" >"$NOTES_FIXTURE/body"
    run "$LAND" 42 --item prune
    assert_failure 1
    assert_output --partial "review failed: tier-3 item prune: no \"Review: /code-review <level>"
    assert_output --partial "(found: $line)"
  done
  run grep -c 'pr merge' "$LOG"
  assert_output 0

  # A Review: line, but no checks ever ran: the local gate is not enough for tier 3.
  printf 'The change.\n\nReview: /code-review high, 2 findings fixed\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  : >"$LOG"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 run "$LAND" 42 --item prune
  assert_failure 1
  assert_output --partial 'review: present (tier 3)'
  assert_output --partial 'checks failed: none reported, and a tier-3 item lands only on checks that ran green'
  run grep -c 'pr merge' "$LOG"
  assert_output 0

  # Review plus green checks: it lands.
  rm "$NOTES_FIXTURE/checks.out"
  run "$LAND" 42 --item prune
  assert_success
  assert_output --partial 'checks: green'
  assert_output --partial 'merge: #42 MERGED'
}

@test "shape: a clean change prints shape: clean, measured from the merge-base with the body on stdin" {
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'shape: clean'
  run grep -c "^shape-grow --body - 5eedbase5eedbase HEAD$" "$LOG"
  assert_output 1
  run cat "$NOTES_FIXTURE/shape.body"
  assert_output --partial 'The change and why.'
}

@test "shape: a repo whose CI runs shape-grow leaves it to the checks and does not run it" {
  : >"$NOTES_FIXTURE/ci.shape"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'shape: CI runs shape-grow, so the checks carry its verdict'
  run grep -c '^shape-grow' "$LOG"
  assert_output 0
}

@test "shape: a Forgejo repo whose checks run shape-grow (home-config) leaves it to the checks too" {
  echo .forgejo/workflows >"$NOTES_FIXTURE/ci.shape.dir"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'shape: CI runs shape-grow, so the checks carry its verdict'
  run grep -c '^shape-grow' "$LOG"
  assert_output 0
}

@test "shape: a grown function or a copy stops the landing before the checks, naming it" {
  printf 'a.py:10 decide 247->269\nb.sh:3 copy function run_it, also c.sh:9\nshape-grow: fix each line above in this change.\n' >"$NOTES_FIXTURE/shape.out"
  printf '1\n' >"$NOTES_FIXTURE/shape.rc"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'shape failed: a.py:10 decide 247->269; b.sh:3 copy function run_it, also c.sh:9. fix each line above in this change.'
  run grep -c 'pr checks\|pr merge' "$LOG"
  assert_output 0
}

@test "shape: a Dup: line naming an open or started row that names what it lists lets it land" {
  printf 'b.sh:3 copy function run_it, also c.sh:9 [Dup: hc-1205]\n' >"$NOTES_FIXTURE/shape.out"
  mkdir -p "$HOME/.notes/lab/projects/current/x"
  printf -- '- [/] refactor(gov): split decide and handle #of/hc-1 <!-- id:hc-1204 filed:2026-11-18 -->\n- [ ] fold run_it into c.sh <!-- id:hc-1205 -->\n' >"$HOME/.notes/lab/projects/current/x/README.md"
  printf 'The change.\n\nDup: hc-1205 run_it\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'shape: clean, covered: b.sh:3 copy function run_it, also c.sh:9 [Dup: hc-1205]'
  assert_output --partial 'merge: #42 MERGED'
}

@test "shape: an escape row that is no row, a done row, lists nothing or misses a name is refused, whoever runs shape-grow" {
  : >"$NOTES_FIXTURE/ci.shape"
  mkdir -p "$HOME/.notes/lab/projects/current/x"
  printf -- '- [x] refactor: split decide and run <!-- id:hc-7 -->\n- [ ] refactor: split decide, rerun later <!-- id:hc-8 -->\n- [ ] refactor: split decide and run <!-- id:ar-10 -->\n' >"$HOME/.notes/lab/projects/current/x/README.md"
  printf 'The change.\n\nDup: ar-1 decide\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'shape failed: Dup: ar-1 is not an open or started row on any sheet under ~/.notes/lab'
  printf 'The change.\n\nDup: hc-7 decide\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'shape failed: Dup: hc-7 is not an open or started row'
  printf 'The change.\n\nDup: hc-8\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'shape failed: Dup: hc-8 lists nothing it covers'
  printf 'The change.\n\nDup: hc-8 decide run\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'shape failed: Dup: hc-8 does not name run:'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "shape: a Bash: line is checked like a Dup: line, its row open and naming each tool it lists" {
  : >"$NOTES_FIXTURE/ci.shape"
  mkdir -p "$HOME/.notes/lab/projects/current/x"
  printf -- '- [ ] refactor(fleet): carry fleet-bench pick to Rust <!-- id:ar-11 -->\n' >"$HOME/.notes/lab/projects/current/x/README.md"
  printf 'The change.\n\nBash: ar-11 fleet-bench fleet-dispatch\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'shape failed: Bash: ar-11 does not name fleet-dispatch:'
  printf 'The change.\n\nBash: ar-11 fleet-bench\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'merge: #42 MERGED'
}

@test "shape: a Split: line is no escape and no row is checked for it (ar-6688 P11)" {
  : >"$NOTES_FIXTURE/ci.shape"
  printf 'The change.\n\nSplit: ar-1 decide\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'shape: CI runs shape-grow, so the checks carry its verdict'
  refute_output --partial 'Split'
}

@test "shape: a shape-grow error stops the landing instead of passing it" {
  printf 'shape-grow: git diff origin/main HEAD: bad revision\n' >"$NOTES_FIXTURE/shape.out"
  printf '2\n' >"$NOTES_FIXTURE/shape.rc"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'shape failed: shape-grow 5eedbase5eedbase HEAD: shape-grow: git diff origin/main HEAD: bad revision'
}

@test "tier 3: a playground fix(ci) item the tier-3 gate queued is refused without a Review: line, and lands with one and green checks" {
  ITEM_PROJECT=unity-core-playground item fix-ci-probe 'human'
  agent-queue set fix-ci-probe tags=tier3 >/dev/null
  run "$LAND" 42 --item fix-ci-probe
  assert_failure 1
  assert_output --partial 'review failed: tier-3 item fix-ci-probe: no "Review: /code-review <level>'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
  printf 'fix(ci): retry the flaky runner probe\n\nReview: /code-review high, 1 finding fixed\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item fix-ci-probe
  assert_success
  assert_output --partial 'review: present (tier 3)'
  assert_output --partial 'checks: green'
  assert_output --partial 'merge: #42 MERGED'
}

@test "tier 3: an item tagged tier1 on agent-runtime, or an untiered one elsewhere, lands without a Review: line" {
  ITEM_PROJECT=agent-runtime item small 'human'
  agent-queue set small tags=tier1 >/dev/null
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=1 run "$LAND" 42 --item small
  assert_success
  refute_output --partial 'review:'
  assert_output --partial 'checks: none reported'
}

@test "tier 3: item-tier reads the dispatcher's conf, so a DISPATCH_CLEANUP_PROJECTS override there moves the gate" {
  dispatch_conf 'DISPATCH_CLEANUP_PROJECTS="dotfiles"'
  item mine 'human'
  run "$LAND" 42 --item mine
  assert_failure 1
  assert_output --partial 'review failed: tier-3 item mine'
  ITEM_PROJECT=agent-runtime item theirs 'human'
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=1 run "$LAND" 42 --item theirs
  assert_success
  refute_output --partial 'review:'
}
