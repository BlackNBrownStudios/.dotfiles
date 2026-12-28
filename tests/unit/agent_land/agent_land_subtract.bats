#!/usr/bin/env bats
# agent-land: the subtract gate (land/body.rs removed): a PR body's one Removed: line names
# in backticks what the diff deletes, or says why nothing could go, with a Cleanup: line when it adds code. gh,
# git and notes are stubbed (common.bash); hunks.head is what `git diff -U0 <merge-base> HEAD -- :/` prints, head.files what `git diff --summary` does.

load 'common'

@test "subtract: a body with no Removed: line stops the landing before the checks, naming the fix" {
  printf 'The change.\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'subtract failed: no "Removed:" line in the PR body (Subtract First'
  assert_output --partial 'Removed: none, <why>'
  run grep -c 'pr checks\|pr merge' "$LOG"
  assert_output 0
}

@test "subtract: a name on a deleted line or a deleted file lands, and the line says what went" {
  printf 'The change.\n\n- Removed: `old_fn` and `lib/old.sh` (row `ar-12`)\n' >"$NOTES_FIXTURE/body"
  printf 'diff --git a/lib/old.sh b/lib/old.sh\ndeleted file mode 100644\nBinary files a/lib/old.sh and /dev/null differ\ndiff --git a/a.sh b/a.sh\n--- a/a.sh\n+++ b/a.sh\n@@ -3 +3 @@\n-old_fn() { :; }\n+new_fn() { :; }\n' >"$NOTES_FIXTURE/hunks.head"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'subtract: old_fn, lib/old.sh gone'
  assert_output --partial 'merge: #42 MERGED'
}

@test "subtract: a name the diff only adds or never touches is refused, naming it" {
  printf 'The change.\n\nRemoved: `old_fn`, `kept_fn`\n' >"$NOTES_FIXTURE/body"
  printf 'diff --git a/a.sh b/a.sh\n--- a/a.sh\n+++ b/a.sh\n@@ -3 +3 @@\n-old_fn() { :; }\n+kept_fn() { :; }\n' >"$NOTES_FIXTURE/hunks.head"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'subtract failed: "Removed:" names kept_fn but this change deletes no line of it, or neither deletes nor shrinks its file'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "subtract: a named file the change leaves whole is refused though a deleted caller line names it (ar-11173)" {
  printf 'The change.\n\nRemoved: `lib/old.sh`\n' >"$NOTES_FIXTURE/body"
  printf 'lib/old.sh\nmain.sh\n' >"$NOTES_FIXTURE/tree"
  printf 'diff --git a/main.sh b/main.sh\n--- a/main.sh\n+++ b/main.sh\n@@ -1 +1 @@\n-. lib/old.sh\n+. lib/new.sh\n' >"$NOTES_FIXTURE/hunks.head"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'subtract failed: "Removed:" names lib/old.sh but'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "subtract: none needs a why, prose with no backticked name is refused, and two lines are one too many" {
  printf 'The change.\n\nRemoved: none\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'gives no why'
  printf 'The change.\n\nRemoved: the jq bodies of those five\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'names nothing in backticks'
  printf 'The change.\n\nRemoved: `a`\nRemoved: none, it adds a verb\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial '2 "Removed:" lines in the PR body: keep one'
  printf 'The change.\n\nRemoved: nothing, the fix edits one guard in place\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'subtract: none, the fix edits one guard in place'
}

@test "subtract: none on a diff that adds a code file is refused until a Cleanup: line covers it (ar-11172)" {
  printf ' create mode 100644 lib/new.sh\n' >"$NOTES_FIXTURE/head.files"
  mkdir -p "$HOME/.notes/lab/projects/current/x"
  printf -- '- [ ] refactor: delete old_fn #high <!-- id:hc-1 -->\n- [ ] refactor: delete old_fn #normal <!-- id:hc-2 -->\n' >"$HOME/.notes/lab/projects/current/x/README.md"
  printf 'The change.\n\nRemoved: none, the old path stays for now\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'subtract failed: "Removed: none" but this change adds lib/new.sh: name what it replaces'
  printf 'The change.\n\nRemoved: none, the old path stays for now\nCleanup: hc-2 old_fn\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'subtract failed: Cleanup: hc-2 is not #high'
  run grep -c 'pr checks\|pr merge' "$LOG"
  assert_output 0
  printf 'The change.\n\nRemoved: none, the old path stays for now\nCleanup: hc-1 old_fn\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'subtract: none, the old path stays for now; hc-1 owes old_fn'
  assert_output --partial 'merge: #42 MERGED'
}

@test "subtract: a Cleanup: line naming a row this landing closes is refused, one a --partial leaves open is not" {
  printf ' create mode 100644 lib/new.sh\n' >"$NOTES_FIXTURE/head.files"
  mkdir -p "$HOME/.notes/lab/projects/current/x"
  printf -- '- [ ] refactor: delete old_fn #high <!-- id:hc-1 -->\n' >"$HOME/.notes/lab/projects/current/x/README.md"
  item ship human '' '' x:hc-1
  printf 'The change.\n\nRemoved: none, the old path stays for now\nCleanup: hc-1 old_fn\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'subtract failed: Cleanup: hc-1 is a row this landing closes'
  run "$LAND" 42 --item ship --partial
  assert_success
  assert_output --partial 'hc-1 owes old_fn'
}

@test "subtract: a new feature with no old path lands on Cleanup: none and its why" {
  printf ' create mode 100644 lib/new.sh\n' >"$NOTES_FIXTURE/head.files"
  printf 'The change.\n\nRemoved: none, a new verb\nCleanup: none, nothing did this before\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'subtract: none, a new verb; no old path: nothing did this before'
}

@test "subtract: a PR already merged is only recorded, so its body is not held to the line" {
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  printf 'The change.\n' >"$NOTES_FIXTURE/body"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'subtract'
}
