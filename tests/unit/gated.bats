#!/usr/bin/env bats
# tests/gated.sh: whether a push to main may skip the shell-test suite. It says skip=true only
# when main moved by one squash commit of a PR head with a green pull_request run, the head either
# up to date with main's tree or behind it by files that can affect no test its run picked (the real
# tests/pick.sh), and main holds every cache named; anything else, a gh error included, is a full
# run. The gh here answers from JSON files, one per API path.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../gated.sh"
  export GH_FIX="$BATS_TEST_TMPDIR/api"
  mkdir -p "$GH_FIX" "$BATS_TEST_TMPDIR/bin"
  cat >"$BATS_TEST_TMPDIR/bin/gh" <<'EOF'
#!/usr/bin/env bash
# gh api <path> --jq <filter>: the fixture for <path>, or a 404 like gh's
[ "$1" = api ] && [ "$3" = --jq ] || { echo "fake gh: unexpected $*" >&2; exit 9; }
f="$GH_FIX/$(printf '%s' "$2" | tr '/?&=' '____').json"
[ -f "$f" ] || { echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
jq -r "$4" "$f"
EOF
  chmod +x "$BATS_TEST_TMPDIR/bin/gh"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  R=o/r WF=tests.yml
  SHA=$(printf 'a%.0s' {1..40}) BEFORE=$(printf 'b%.0s' {1..40}) HEAD=$(printf 'c%.0s' {1..40})
  TREE=$(printf 'd%.0s' {1..40})
  KEY=cargo-target-Linux-1-2
  # The passing case; each test breaks one fact.
  fix "repos/$R/commits/$SHA" "{\"commit\":{\"tree\":{\"sha\":\"$TREE\"}},\"parents\":[{\"sha\":\"$BEFORE\"}]}"
  fix "repos/$R/commits/$SHA/pulls" "[{\"number\":7,\"merge_commit_sha\":\"$SHA\",\"merged_at\":\"2026-11-29T00:00:00Z\",\"head\":{\"sha\":\"$HEAD\"}}]"
  fix "repos/$R/commits/$HEAD" "{\"commit\":{\"tree\":{\"sha\":\"$TREE\"}},\"parents\":[{\"sha\":\"$BEFORE\"}]}"
  fix "repos/$R/compare/$BEFORE...$HEAD" '{"behind_by":0,"ahead_by":1}'
  fix "repos/$R/actions/workflows/$WF/runs?event=pull_request&status=success&head_sha=$HEAD&per_page=1" '{"workflow_runs":[{"id":55}]}'
  fix "repos/$R/actions/caches?ref=refs/heads/main&key=$KEY" "{\"actions_caches\":[{\"key\":\"$KEY\"}]}"
}

# fix <api path> <json>: what the fake gh answers for that path
fix() { printf '%s\n' "$2" >"$GH_FIX/$(printf '%s' "$1" | tr '/?&=' '____').json"; }

gated() { run --separate-stderr "$SUBJECT" "$R" "$WF" "$SHA" "$BEFORE" "$@"; }

@test "a squash commit with the tree of a green, up-to-date PR head skips, and says which" {
  gated "$KEY"
  assert_success
  assert_output 'skip=true'
  [[ $stderr == *"PR #7 head $HEAD"* && $stderr == *"tree $TREE"* && $stderr == *"run 55"* ]] || fail "stderr: $stderr"
}

@test "a head that was behind main, so its tree is not main's, runs in full" {
  fix "repos/$R/commits/$HEAD" "{\"commit\":{\"tree\":{\"sha\":\"$(printf 'e%.0s' {1..40})\"}}}"
  gated "$KEY"
  assert_success
  assert_output 'skip=false'
  [[ $stderr == *"is not PR #7 head"* ]] || fail "stderr: $stderr"
}

@test "a failed gh call runs in full and names the call" {
  rm "$GH_FIX/$(printf '%s' "repos/$R/commits/$SHA/pulls" | tr '/?&=' '____').json"
  gated
  assert_success
  assert_output 'skip=false'
  [[ $stderr == *"gh api repos/$R/commits/$SHA/pulls failed"* ]] || fail "stderr: $stderr"
}

@test "a push of more than one commit, or a merge commit, runs in full" {
  fix "repos/$R/commits/$SHA" "{\"commit\":{\"tree\":{\"sha\":\"$TREE\"}},\"parents\":[{\"sha\":\"$(printf 'f%.0s' {1..40})\"}]}"
  gated
  assert_output 'skip=false'
  [[ $stderr == *"more than one commit"* ]] || fail "stderr: $stderr"
  fix "repos/$R/commits/$SHA" "{\"commit\":{\"tree\":{\"sha\":\"$TREE\"}},\"parents\":[{\"sha\":\"$BEFORE\"},{\"sha\":\"$HEAD\"}]}"
  gated
  assert_output 'skip=false'
  [[ $stderr == *"2 parents"* ]] || fail "stderr: $stderr"
}

@test "a commit no merged PR names, or a head main is not an ancestor of, runs in full" {
  fix "repos/$R/commits/$SHA/pulls" "[{\"number\":8,\"merge_commit_sha\":\"$HEAD\",\"merged_at\":null,\"head\":{\"sha\":\"$HEAD\"}}]"
  gated
  assert_output 'skip=false'
  [[ $stderr == *"no merged pull request"* ]] || fail "stderr: $stderr"
  setup
  fix "repos/$R/compare/$BEFORE...$HEAD" '{"behind_by":2,"ahead_by":1}'
  gated
  assert_output 'skip=false'
  [[ $stderr == *"names no merge base"* ]] || fail "stderr: $stderr"
}

# behind <moved file> <own file>: the head is 2 commits behind main, which changed <moved> since the
# merge base while the head changed <own>; main's tree is the squash, not the head's.
OWN=".local/bin/$(printf 'zz%s' -untested-tool)"
behind() {
  fix "repos/$R/commits/$HEAD" "{\"commit\":{\"tree\":{\"sha\":\"$(printf 'e%.0s' {1..40})\"}}}"
  fix "repos/$R/compare/$BEFORE...$HEAD" "{\"behind_by\":2,\"merge_base_commit\":{\"sha\":\"$TREE\"},\"files\":[{\"filename\":\"$2\"}]}"
  fix "repos/$R/compare/$HEAD...$BEFORE" "{\"files\":[{\"filename\":\"$1\"}]}"
  fix "repos/$R/compare/$BEFORE...$SHA" "{\"files\":[{\"filename\":\"$2\"}]}"
}

@test "a head behind main lands a squash gated skips when main's new files can affect no test the head's run picked" {
  # The real picker, over this checkout: no bats file names either path, this one included, which
  # is why each is built here and never written whole.
  behind "docs/$(printf 'zz%s' -untested-note.md)" "$OWN"
  gated "$KEY"
  assert_success
  assert_output 'skip=true'
  [[ $stderr == *"PR #7 head $HEAD plus 2 commits of main since $TREE"* && $stderr == *"run 55"* ]] || fail "stderr: $stderr"
}

@test "a head behind main runs in full when main's new files reach a test the head's run picked, or the gate's own files" {
  behind .local/bin/agent-land .local/bin/agent-land
  gated "$KEY"
  assert_output 'skip=false'
  [[ $stderr == *"can affect a test its run picked"* ]] || fail "stderr: $stderr"
  setup
  behind .github/workflows/tests.yml "$OWN"
  gated "$KEY"
  assert_output 'skip=false'
  [[ $stderr == *"can affect a test its run picked"* ]] || fail "stderr: $stderr"
  # A squash that changes a file the head did not is a tree no run saw.
  setup
  behind docs/x.md "$OWN"
  fix "repos/$R/compare/$BEFORE...$SHA" '{"files":[{"filename":"docs/y.md"}]}'
  gated "$KEY"
  assert_output 'skip=false'
  [[ $stderr == *"does not (docs/y.md)"* ]] || fail "stderr: $stderr"
  # A compare at the API's 300-file cap may be cut short.
  setup
  behind docs/x.md "$OWN"
  fix "repos/$R/compare/$HEAD...$BEFORE" "{\"files\":[$(for i in $(seq 300); do printf '{"filename":"d/%s"},' "$i"; done | sed 's/,$//')]}"
  gated "$KEY"
  assert_output 'skip=false'
  [[ $stderr == *"300 files or more"* ]] || fail "stderr: $stderr"
}

@test "a head with no green pull_request run, or main missing a cache, runs in full" {
  fix "repos/$R/actions/workflows/$WF/runs?event=pull_request&status=success&head_sha=$HEAD&per_page=1" '{"workflow_runs":[]}'
  gated "$KEY"
  assert_output 'skip=false'
  [[ $stderr == *"no green pull_request run"* ]] || fail "stderr: $stderr"
  setup
  # The key parameter is a prefix match: a longer key is not this one.
  fix "repos/$R/actions/caches?ref=refs/heads/main&key=$KEY" "{\"actions_caches\":[{\"key\":\"$KEY-9\"}]}"
  gated "$KEY"
  assert_output 'skip=false'
  [[ $stderr == *"main holds no cache $KEY"* ]] || fail "stderr: $stderr"
}

@test "a missing argument or a value that is not a sha or a key is a usage error" {
  run --separate-stderr "$SUBJECT" "$R" "$WF" "$SHA"
  assert_failure 2
  run --separate-stderr "$SUBJECT" "$R" "$WF" "$SHA" 'b"; .x'
  assert_failure 2
  gated 'key with space'
  assert_failure 2
}
