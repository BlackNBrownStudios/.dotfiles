#!/usr/bin/env bats
# A repo's default branch, shell side: every row of tests/fixtures/merge-proof-refs.tsv answers
# through merge_proof_ref and merge_proof_branch in .local/lib/agent-merge-proof.sh as the
# agent-core crate's cargo test reads from the same rows (merge_proof::merge_proof_ref and
# merge_proof_branch), so the fleet's in-process read and the bash one cannot diverge.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
  TSV="$REPO_ROOT/tests/fixtures/merge-proof-refs.tsv"
  # shellcheck source=../../.local/lib/agent-merge-proof.sh
  . "$REPO_ROOT/.local/lib/agent-merge-proof.sh"
}

# fixture_repo <dir> <refs> <heads> -- one commit, each of refs (remote/branch, comma-separated) at
# it and each of heads (remote=remote/branch) as that remote's HEAD symref.
fixture_repo() {
  local dir=$1 r rem
  rm -rf "$dir"
  git init -q "$dir"
  git -C "$dir" -c user.name=t -c user.email=t@t commit -q --allow-empty -m x
  for r in ${2//,/ }; do git -C "$dir" update-ref "refs/remotes/$r" HEAD; done
  for r in ${3//,/ }; do
    rem=${r%%=*}
    git -C "$dir" symbolic-ref "refs/remotes/$rem/HEAD" "refs/remotes/${r#*=}"
  done
}

# check_rows <tsv> -- each row through both functions (`-` is the empty argument or the no-answer,
# which is exit 1); prints the misses and fails when there is one, or when the file holds fewer
# than 15 rows.
check_rows() {
  local n=0 bad="" refs heads remote branch want_ref want_branch got rc
  while IFS=$'\t' read -r refs heads remote branch want_ref want_branch; do
    [ "$refs" = - ] && refs=""
    [ "$heads" = - ] && heads=""
    fixture_repo "$SANDBOX/repo" "$refs" "$heads"
    unset MERGE_PROOF_REMOTE MERGE_PROOF_BRANCH
    [ "$remote" = - ] || export MERGE_PROOF_REMOTE="$remote"
    [ "$branch" = - ] || export MERGE_PROOF_BRANCH="$branch"
    got="$(merge_proof_ref "$SANDBOX/repo")" && rc=0 || rc=$?
    [ "$rc" = 0 ] || got=-
    [ "$got" = "$want_ref" ] || bad="${bad}ref $refs $heads $remote $branch -> $got (want $want_ref)"$'\n'
    got="$(merge_proof_branch "$SANDBOX/repo")" && rc=0 || rc=$?
    [ "$rc" = 0 ] || got=-
    [ "$got" = "$want_branch" ] || bad="${bad}branch $refs $heads $remote $branch -> $got (want $want_branch)"$'\n'
    n=$((n + 1))
  done < <(grep -v '^#' "$1" | grep -v '^$')
  unset MERGE_PROOF_REMOTE MERGE_PROOF_BRANCH
  [ "$n" -ge 15 ] || { echo "the fixture lost its rows: $n"; return 1; }
  [ -z "$bad" ] || { printf '%s' "$bad"; return 1; }
}

@test "every merge-proof row answers through agent-merge-proof.sh as the Rust twin does" {
  run check_rows "$TSV"
  assert_success
}

@test "negative control: develop over the remote's HEAD fails the check and is named" {
  { cat "$TSV"; printf 'origin/develop,origin/main\torigin=origin/main\t-\t-\torigin/develop\tdevelop\n'; } > "$SANDBOX/bad.tsv"
  run check_rows "$SANDBOX/bad.tsv"
  assert_failure
  assert_output "ref origin/develop,origin/main origin=origin/main - - -> origin/main (want origin/develop)
branch origin/develop,origin/main origin=origin/main - - -> main (want develop)"
}
