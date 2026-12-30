#!/usr/bin/env bats
# `agent-core release` is the ONE implementation of "what is waiting / what is open / which version
# is higher" for a shell (core_cli/release.rs over release_state::tags). It replaces seven copies of
# these rules that disagreed with each other, and the disagreements were all SILENT: an empty
# shipping-next list looks like a quiet week, a string compare looks like a version compare.
#
# So every test here asserts an EXACT value, and the ones that matter most are NEGATIVE CONTROLS
# against the specific wrong answers the deleted copies gave (behind_origin fails against every
# `..HEAD` copy; the version compare against every string compare).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  REPO="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$REPO"
  git -C "$REPO" init -q -b main
  git -C "$REPO" config user.email t@example.com
  git -C "$REPO" config user.name t
}

# commit <subject> [path] - one commit, optionally touching a specific path
commit() {
  local subj="$1" path="${2:-file.txt}"
  mkdir -p "$REPO/$(dirname "$path")"
  echo "$subj" >> "$REPO/$path"
  git -C "$REPO" add -A
  git -C "$REPO" commit -qm "$subj"
}

tag() { git -C "$REPO" tag "$1"; }

# shipping-next

@test "shipping-next: lists PR-numbered subjects since the tag, newest first" {
  commit base; tag v1.0.0
  commit 'fix: one (#11)'
  commit 'feat: two (#12)'
  run agent-core release shipping-next "$REPO" v1.0.0 main
  assert_success
  assert_line --index 0 'feat: two (#12)'
  assert_line --index 1 'fix: one (#11)'
  assert_equal "${#lines[@]}" 2
}

@test "shipping-next: drops subjects with no PR number and plumbing merges" {
  commit base; tag v1.0.0
  commit 'chore: no pr number here'
  commit 'Merge branch release/1.1 (#20)'
  commit 'fix: real (#21)'
  run agent-core release shipping-next "$REPO" v1.0.0 main
  assert_success
  assert_output 'fix: real (#21)'
}

@test "shipping-next: reads origin/<branch>, not the local branch" {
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

  run agent-core release shipping-next "$REPO" v1.0.0 develop
  assert_success
  assert_output 'feat: pushed (#30)'

  # Prove the control is real: HEAD genuinely cannot see it.
  run git -C "$REPO" log 'v1.0.0..HEAD' --pretty='%s'
  assert_output ''
}

@test "shipping-next: honours a pathfilter" {
  commit base; tag v1.0.0
  commit 'feat: in scope (#41)' apps/alpha/x.ts
  commit 'feat: out of scope (#42)' apps/beta/y.ts
  run agent-core release shipping-next "$REPO" v1.0.0 main apps/alpha
  assert_success
  assert_output 'feat: in scope (#41)'
  # blank-separated paths are each a pathspec, as the registry's pathFilter names a monorepo app's dirs
  commit 'feat: elsewhere (#43)' apps/gamma/z.ts
  run agent-core release shipping-next "$REPO" v1.0.0 main 'apps/alpha apps/beta'
  assert_output "$(printf 'feat: out of scope (#42)\nfeat: in scope (#41)')"
}

@test "shipping-next: honours the limit" {
  commit base; tag v1.0.0
  local i
  for i in 1 2 3 4; do commit "fix: c$i (#$i)"; done
  run agent-core release shipping-next "$REPO" v1.0.0 main '' 2
  assert_success
  assert_equal "${#lines[@]}" 2
}

@test "shipping-next: an empty tag is empty and successful" {
  commit base
  run agent-core release shipping-next "$REPO" '' main
  assert_success
  assert_output ''
}

# open-prs

@test "open-prs: open non-draft PRs from the PR store by the origin's owner/repo, title-filtered and capped" {
  ss_stub
  git -C "$REPO" remote add origin git@github.com:acme/game.git
  ss_answer out '[{"number":9,"title":"app: nine","draft":false},{"number":8,"title":"app: draft","draft":true},{"number":7,"title":"web: seven","draft":false},{"number":6,"title":"app: six","draft":false},{"number":5,"title":"app: five","draft":false}]'
  run agent-core release open-prs "$REPO"
  assert_success
  assert_output "$(printf '#9 app: nine\n#7 web: seven\n#6 app: six\n#5 app: five')"
  run agent-core release open-prs "$REPO" '^app:' 2
  assert_output "$(printf '#9 app: nine\n#6 app: six')"
  run calls
  assert_line 'schedules-sync prs acme/game --state open'
}

@test "open-prs: a non-GitHub origin is keyed host/owner/repo; a store that cannot answer is empty and successful" {
  ss_stub
  git -C "$REPO" remote add origin https://git.example.test/o/r.git
  ss_answer rc 1
  run agent-core release open-prs "$REPO"
  assert_success
  assert_output ''
  run calls
  assert_output 'schedules-sync prs git.example.test/o/r --state open'
}

@test "open-prs: a path that is not a repo is empty and successful" {
  run agent-core release open-prs "$BATS_TEST_TMPDIR/nope"
  assert_success
  assert_output ''
}

# versions

@test "version-ge: compares numerically across tag and bare shapes" {
  run agent-core release version-ge v1.10.0 v1.9.3
  assert_success
  run agent-core release version-ge shipper-v1.11.0 1.11.0
  assert_success
  # a `-v` inside a suffix is not a product prefix
  run agent-core release tag-version v1.2.0-vnext
  assert_output '1.2.0-vnext'
  run agent-core release tag-version my-vapp-v1.0.0
  assert_output '1.0.0'
  # NEGATIVE CONTROL: a string compare ranks 1.10.0 below 1.9.3
  run agent-core release version-ge v1.9.3 v1.10.0
  assert_failure
}

@test "version-max: the highest version as given, blanks skipped" {
  run agent-core release version-max <<<"$(printf 'v1.9.3\n\nv1.10.0\nv1.2.0\n')"
  assert_output 'v1.10.0'
  run agent-core release version-max </dev/null
  assert_output ''
}

@test "tag-date: the day of git's creatordate" {
  at() { GIT_COMMITTER_DATE="@$1 +0000" git -C "$REPO" tag -a -m "$2" "$2"; }
  commit a; at 86400 v1.0.0
  run agent-core release tag-date "$REPO" v1.0.0
  assert_output '1970-01-02'
  # NEGATIVE CONTROL: a missing tag is empty, never a date
  run agent-core release tag-date "$REPO" v9.9.9
  assert_success
  assert_output ''
}

@test "version-next-ok: above the tag and at most its next release" {
  # the table release_state::tags' own test reads too; its no rows are the negative controls
  local want shipped v yes=0 no=0
  while IFS=$'\t' read -r want shipped v; do
    case "$want" in "#"*) continue ;; esac
    run agent-core release version-next-ok "$shipped" "$v"
    if [ "$want" = yes ]; then assert_success; yes=$((yes + 1)); else assert_failure; no=$((no + 1)); fi
  done < "$REPO_ROOT/tests/fixtures/version-next-ok.tsv"
  [ "$yes" -gt 0 ] && [ "$no" -gt 0 ]
}

@test "checkout: a submodule is a checkout, a worktree of it or of a repo is not" {
  agent-core release checkout "$REPO"
  commit "one"
  git -C "$REPO" worktree add -q "$BATS_TEST_TMPDIR/wt"
  run ! agent-core release checkout "$BATS_TEST_TMPDIR/wt"
  git init -q "$BATS_TEST_TMPDIR/parent"
  git -C "$BATS_TEST_TMPDIR/parent" -c protocol.file.allow=always submodule add -q "$REPO" sub
  agent-core release checkout "$BATS_TEST_TMPDIR/parent/sub"
  git -C "$BATS_TEST_TMPDIR/parent/sub" worktree add -q "$BATS_TEST_TMPDIR/subwt"
  run ! agent-core release checkout "$BATS_TEST_TMPDIR/subwt"
  run ! agent-core release checkout "$BATS_TEST_TMPDIR"
  run ! agent-core release checkout ""
}
