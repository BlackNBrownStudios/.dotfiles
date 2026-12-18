#!/usr/bin/env bats
# pr-land (.local/bin): checks, a merge pinned to the head that passed, and the wait for MERGED,
# against a gh stub that answers from fixtures and logs every call.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  PL="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)/.local/bin/pr-land"
  S="$BATS_TEST_TMPDIR"
  mkdir -p "$S/bin"
  : >"$S/calls"
  # gh: pr checks prints $S/checks and exits with $S/checks.rc; pr merge exits with $S/merge.rc; api
  # graphql prints $S/view on its first call (the read before the merge), then the first line of
  # $S/states, dropping it.
  cat >"$S/bin/gh" <<EOF
#!/usr/bin/env bash
S="$S"
printf '%s\n' "\$*" >>"\$S/calls"
case "\$1 \$2" in
  "repo view") echo own/repo ;;
  "pr checks") cat "\$S/checks" 2>/dev/null; exit "\$(cat "\$S/checks.rc" 2>/dev/null || echo 0)" ;;
  "pr merge") exit "\$(cat "\$S/merge.rc" 2>/dev/null || echo 0)" ;;
  "api graphql") if [ ! -e "\$S/viewed" ]; then touch "\$S/viewed"; cat "\$S/view"; else head -1 "\$S/states"; sed -i.bak 1d "\$S/states"; fi ;;
  *) echo "gh stub: unexpected \$*" >&2; exit 9 ;;
esac
EOF
  chmod +x "$S/bin/gh"
  export PATH="$S/bin:$PATH" PR_LAND_POLL=0
  open_pr
}

# open_pr [MERGEABLE] [DRAFT]: the PR as the read before the merge sees it.
open_pr() {
  rm -f "$S/viewed"
  pr_json '{"state":"OPEN","isDraft":'"${2:-false}"',"headRefOid":"abc123def456","baseRefName":"main","mergeable":"'"${1:-MERGEABLE}"'","mergeCommit":null}' >"$S/view"
}

# pr_json PR: PR wrapped as GitHub's GraphQL answers it.
pr_json() { printf '{"data":{"repository":{"pullRequest":%s}}}\n' "$1"; }

# state STATE QUEUED [AUTO]: one graphql answer for the wait.
state() {
  local auto=null
  [ -z "${3:-}" ] || auto='{"enabledAt":"t"}'
  printf '{"data":{"repository":{"pullRequest":{"state":"%s","isInMergeQueue":%s,"autoMergeRequest":%s,"mergeCommit":%s}}}}\n' \
    "$1" "$2" "$auto" "$([ "$1" = MERGED ] && echo '{"oid":"m3rg3d"}' || echo null)" >>"$S/states"
}

@test "green checks merge pinned to the head and print the merge sha" {
  state MERGED false
  run "$PL" 42
  assert_success
  assert_output --partial 'landed #42 m3rg3d'
  run grep -c 'pr merge 42 --repo own/repo --squash --match-head-commit abc123def456' "$S/calls"
  assert_output 1
}

@test "a queued PR is waited on until the queue merges it" {
  state OPEN true
  state OPEN false auto
  state MERGED false
  run "$PL" 42 --repo own/repo
  assert_success
  assert_output --partial 'landed #42 m3rg3d'
  run grep -c '^api graphql' "$S/calls"
  assert_output 4
  run grep -c '^repo view' "$S/calls"
  assert_output 0
}

@test "a red check exits 1 and never merges" {
  echo 'tests  fail  1m  https://x' >"$S/checks"
  echo 1 >"$S/checks.rc"
  run "$PL" 42
  assert_failure 1
  assert_output --partial 'has a red check'
  run grep -c '^pr merge' "$S/calls"
  assert_output 0
}

@test "a PR with no checks at all still lands" {
  echo "no checks reported on the 'x' branch" >"$S/checks"
  echo 1 >"$S/checks.rc"
  state MERGED false
  run "$PL" 42
  assert_success
  assert_output --partial 'landed #42'
}

@test "a conflict with the base exits 3 before the checks" {
  open_pr CONFLICTING
  run "$PL" 42
  assert_failure 3
  assert_output --partial 'conflicts with main'
  run grep -c '^pr checks' "$S/calls"
  assert_output 0
}

@test "a PR the queue removed exits 1 after two reads, a one-read blip does not" {
  state OPEN false
  state OPEN true
  state OPEN false
  state OPEN false
  run "$PL" 42
  assert_failure 1
  assert_output --partial 'merge queue removed #42'
  run grep -c '^api graphql' "$S/calls"
  assert_output 5
}

@test "an unreadable PR exits 1 and names it" {
  echo 'Could not resolve to a PullRequest' >"$S/view"
  run "$PL" 42
  assert_failure 1
  assert_output --partial 'could not read #42 in own/repo'
}

@test "a refused merge exits 1 and says why" {
  echo 1 >"$S/merge.rc"
  run "$PL" 42
  assert_failure 1
  assert_output --partial 'was refused'
}

@test "already merged, draft, closed and --dry-run" {
  pr_json '{"state":"MERGED","mergeCommit":{"oid":"old"}}' >"$S/view"
  run "$PL" 42
  assert_success
  assert_output 'landed #42 old'
  rm -f "$S/viewed"
  pr_json '{"state":"CLOSED"}' >"$S/view"
  run "$PL" 42
  assert_failure 1
  open_pr MERGEABLE true
  run "$PL" 42
  assert_failure 1
  assert_output --partial 'is a draft'
  open_pr
  : >"$S/calls"
  run "$PL" 42 --dry-run
  assert_success
  assert_output --partial 'would run: gh pr merge 42 --repo own/repo --squash --match-head-commit abc123def456'
  run grep -cE '^pr (checks|merge)' "$S/calls"
  assert_output 0
}

@test "usage errors exit 2" {
  run "$PL"
  assert_failure 2
  run "$PL" 1 2
  assert_failure 2
  run "$PL" --bogus 1
  assert_failure 2
}
