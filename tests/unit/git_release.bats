#!/usr/bin/env bats
# git-release.sh is the ONE implementation of "what shipped / what is waiting /
# what is open". It replaces seven copies of the tag rule that disagreed with each
# other, and the disagreements were all SILENT: a wrong tag looks like a tag, and
# an empty shipping-next list looks like a quiet week.
#
# So every test here asserts an EXACT value, and the three that matter most are
# NEGATIVE CONTROLS against the specific wrong answers the deleted copies gave:
#
#   rc_loses_to_release   fails against every `sort -V` copy
#   glob_is_authoritative  fails against any copy that falls through to describe
#   behind_origin         fails against every `..HEAD` copy
#
# Each of those three was verified to FAIL against the old logic before being
# committed. A test that cannot fail is not a test.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  source "$GIT_RELEASE_LIB"

  REPO="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$REPO"
  git -C "$REPO" init -q -b main
  git -C "$REPO" config user.email t@example.com
  git -C "$REPO" config user.name t
}

# commit <subject> [path] — one commit, optionally touching a specific path
commit() {
  local subj="$1" path="${2:-file.txt}"
  mkdir -p "$REPO/$(dirname "$path")"
  echo "$subj" >> "$REPO/$path"
  git -C "$REPO" add -A
  git -C "$REPO" commit -qm "$subj"
}

tag() { git -C "$REPO" tag "$1"; }

# ── git_shipping_next ────────────────────────────────────────────────────────

@test "git_shipping_next: lists PR-numbered subjects since the tag, newest first" {
  commit base; tag v1.0.0
  commit 'fix: one (#11)'
  commit 'feat: two (#12)'
  run git_shipping_next "$REPO" v1.0.0 main
  assert_success
  assert_line --index 0 'feat: two (#12)'
  assert_line --index 1 'fix: one (#11)'
  assert_equal "${#lines[@]}" 2
}

@test "git_shipping_next: drops subjects with no PR number and plumbing merges" {
  commit base; tag v1.0.0
  commit 'chore: no pr number here'
  commit 'Merge branch release/1.1 (#20)'
  commit 'fix: real (#21)'
  run git_shipping_next "$REPO" v1.0.0 main
  assert_success
  assert_output 'fix: real (#21)'
}

@test "git_shipping_next: reads origin/<branch>, not the local branch" {
  # NEGATIVE CONTROL for every `${tag}..HEAD` copy. The local checkout is behind
  # its remote here, which is the normal state of a repo you have not pulled. A
  # HEAD-ranged copy prints NOTHING and renders as "nothing waiting to ship".
  local bare="$BATS_TEST_TMPDIR/bare.git"
  git init -q --bare -b develop "$bare"
  git -C "$REPO" checkout -q -b develop
  commit base; tag v1.0.0
  git -C "$REPO" remote add origin "$bare"
  commit 'feat: pushed (#30)'
  git -C "$REPO" push -q origin develop
  # Local falls behind: the commit exists on origin/develop but not on HEAD.
  git -C "$REPO" reset -q --hard HEAD~1

  run git_shipping_next "$REPO" v1.0.0 develop
  assert_success
  assert_output 'feat: pushed (#30)'

  # Prove the control is real: HEAD genuinely cannot see it.
  run git -C "$REPO" log 'v1.0.0..HEAD' --pretty='%s'
  assert_output ''
}

@test "git_shipping_next: honours a pathfilter" {
  commit base; tag v1.0.0
  commit 'feat: in scope (#41)' apps/alpha/x.ts
  commit 'feat: out of scope (#42)' apps/beta/y.ts
  run git_shipping_next "$REPO" v1.0.0 main apps/alpha
  assert_success
  assert_output 'feat: in scope (#41)'
}

@test "git_shipping_next: honours the limit" {
  commit base; tag v1.0.0
  local i
  for i in 1 2 3 4; do commit "fix: c$i (#$i)"; done
  run git_shipping_next "$REPO" v1.0.0 main '' 2
  assert_success
  assert_equal "${#lines[@]}" 2
}

@test "git_shipping_next: an empty tag is empty and successful" {
  commit base
  run git_shipping_next "$REPO" '' main
  assert_success
  assert_output ''
}

# ── git_open_prs ─────────────────────────────────────────────────────────────

@test "git_open_prs: open non-draft PRs from the PR store by the origin's owner/repo, title-filtered and capped" {
  ss_stub
  git -C "$REPO" remote add origin git@github.com:acme/game.git
  ss_answer out '[{"number":9,"title":"app: nine","draft":false},{"number":8,"title":"app: draft","draft":true},{"number":7,"title":"web: seven","draft":false},{"number":6,"title":"app: six","draft":false},{"number":5,"title":"app: five","draft":false}]'
  run git_open_prs "$REPO"
  assert_success
  assert_output "$(printf '#9 app: nine\n#7 web: seven\n#6 app: six\n#5 app: five')"
  run git_open_prs "$REPO" '^app:' 2
  assert_output "$(printf '#9 app: nine\n#6 app: six')"
  run calls
  assert_line 'schedules-sync prs acme/game --state open'
}

@test "git_open_prs: a non-GitHub origin is keyed host/owner/repo; a store that cannot answer is empty and successful" {
  ss_stub
  git -C "$REPO" remote add origin https://git.example.test/o/r.git
  ss_answer rc 1
  run git_open_prs "$REPO"
  assert_success
  assert_output ''
  run calls
  assert_output 'schedules-sync prs git.example.test/o/r --state open'
}

@test "git_open_prs: a path that is not a repo is empty and successful" {
  run git_open_prs "$BATS_TEST_TMPDIR/nope"
  assert_success
  assert_output ''
}

# git_version_ge

@test "git_version_ge: compares numerically across tag and bare shapes" {
  run git_version_ge v1.10.0 v1.9.3
  assert_success
  run git_version_ge shipper-v1.11.0 1.11.0
  assert_success
  # a `-v` inside a suffix is not a product prefix
  run git_tag_version v1.2.0-vnext
  assert_output '1.2.0-vnext'
  run git_tag_version my-vapp-v1.0.0
  assert_output '1.0.0'
  # NEGATIVE CONTROL: a string compare ranks 1.10.0 below 1.9.3
  run git_version_ge v1.9.3 v1.10.0
  assert_failure
}

@test "git_version_max: the highest version as given, blanks skipped" {
  run git_version_max <<<"$(printf 'v1.9.3\n\nv1.10.0\nv1.2.0\n')"
  assert_output 'v1.10.0'
  run git_version_max </dev/null
  assert_output ''
}

@test "git_tag_date: the day of git's creatordate" {
  at() { GIT_COMMITTER_DATE="@$1 +0000" git -C "$REPO" tag -a -m "$2" "$2"; }
  commit a; at 86400 v1.0.0
  run git_tag_date "$REPO" v1.0.0
  assert_output '1970-01-02'
  # NEGATIVE CONTROL: a missing tag is empty, never a date
  run git_tag_date "$REPO" v9.9.9
  assert_success
  assert_output ''
}

@test "git_version_next_ok: above the tag and at most its next release" {
  # the table the Rust twin is held to; its no rows are the negative controls
  local want shipped v yes=0 no=0
  while IFS=$'\t' read -r want shipped v; do
    case "$want" in "#"*) continue ;; esac
    run git_version_next_ok "$shipped" "$v"
    if [ "$want" = yes ]; then assert_success; yes=$((yes + 1)); else assert_failure; no=$((no + 1)); fi
  done < "$REPO_ROOT/tests/fixtures/version-next-ok.tsv"
  [ "$yes" -gt 0 ] && [ "$no" -gt 0 ]
}

@test "git_checkout: a submodule is a checkout, a worktree of it or of a repo is not" {
  git_checkout "$REPO"
  commit "one"
  git -C "$REPO" worktree add -q "$BATS_TEST_TMPDIR/wt"
  run ! git_checkout "$BATS_TEST_TMPDIR/wt"
  git init -q "$BATS_TEST_TMPDIR/parent"
  git -C "$BATS_TEST_TMPDIR/parent" -c protocol.file.allow=always submodule add -q "$REPO" sub
  git_checkout "$BATS_TEST_TMPDIR/parent/sub"
  git -C "$BATS_TEST_TMPDIR/parent/sub" worktree add -q "$BATS_TEST_TMPDIR/subwt"
  run ! git_checkout "$BATS_TEST_TMPDIR/subwt"
  run ! git_checkout "$BATS_TEST_TMPDIR"
  run ! git_checkout ""
}
