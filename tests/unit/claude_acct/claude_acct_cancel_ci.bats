#!/usr/bin/env bats
# claude-acct cancel-ci: a stopped session's unstarted CI runs are cancelled, and nothing else is.
# A wrong cancel throws away a gate someone waits on, so each kept case gets a test. gh is stubbed:
# it answers from fixture files and logs every cancel.

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  export CLAUDE_ACCT_PARKED_DIR="$SANDBOX/parked" GH_FIX="$SANDBOX/gh" WT_ROOT="$SANDBOX"
  mkdir -p "$CLAUDE_ACCT_PARKED_DIR" "$GH_FIX"
  WT="$SANDBOX/wt"
  git init -q -b agent-1-x "$WT"
  git -C "$WT" remote add origin git@github.com:acme/widget.git
  # the default branch is read from the remote's refs (merge_proof_branch), so the clone has one
  git -C "$WT" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  git -C "$WT" update-ref refs/remotes/origin/main HEAD
  cat > "$SANDBOX/bin/gh" <<'EOF'
#!/usr/bin/env bash
# run list --status S -> $GH_FIX/runs for queued, nothing for the rest; api .../runs/<id>/jobs ->
# $GH_FIX/jobs.<id> (the started-job count); run cancel fails when $GH_FIX/cancel-fails exists
case "$1 $2" in
  "run list") [[ " $* " == *" --status queued "* ]] && cat "$GH_FIX/runs"; exit 0 ;;
  "run cancel") [[ -e "$GH_FIX/cancel-fails" ]] && exit 1; echo "$3" >> "$GH_FIX/cancelled" ;;
  api*) id=$(sed -n 's#.*/runs/\([0-9]*\)/jobs#\1#p' <<< "$2"); cat "$GH_FIX/jobs.$id" ;;
esac
EOF
  chmod +x "$SANDBOX/bin/gh"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/src/claude-acct/claude-acct"
  audit_append() { echo "$*" >> "$SANDBOX/audit"; }
}

# ledger <key> <why>
ledger() { printf '%s\n' "session=$1" "cwd=$WT" "why=$2" > "$CLAUDE_ACCT_PARKED_DIR/$1"; }

@test "only the run no job has started is cancelled, and the ledger lists it" {
  ledger s1 human
  printf '11\n12\n' > "$GH_FIX/runs"
  echo 0 > "$GH_FIX/jobs.11"   # no job past queued
  echo 2 > "$GH_FIX/jobs.12"   # a shard already started
  run cmd_cancel_ci s1
  assert_success
  assert_output --partial "run 12 has a started job; kept it"
  assert_output --partial "cancelled 1 unstarted run(s) on acme/widget agent-1-x: 11"
  assert_equal "$(cat "$GH_FIX/cancelled")" 11
  assert_equal "$(ledger_get "$CLAUDE_ACCT_PARKED_DIR/s1" ci_cancelled)" 11
  grep -q 'park.ci_cancelled s1 ok' "$SANDBOX/audit"
}

@test "a pr park keeps its runs" {
  ledger s2 pr
  echo 21 > "$GH_FIX/runs"; echo 0 > "$GH_FIX/jobs.21"
  run cmd_cancel_ci s2
  assert_success
  assert_output --partial "a pr park waits on its runs"
  [ ! -e "$GH_FIX/cancelled" ]
}

@test "the default branch is never cancelled" {
  git -C "$WT" checkout -q -b main
  ledger s3 human
  echo 31 > "$GH_FIX/runs"; echo 0 > "$GH_FIX/jobs.31"
  run cmd_cancel_ci s3
  assert_success
  assert_output --partial "main is the default branch"
  [ ! -e "$GH_FIX/cancelled" ]
}

@test "--all cancels only a human park's runs: pr, preempt and budget parks resume onto theirs" {
  ledger a human; ledger b pr; ledger c preempt; ledger d budget
  echo 41 > "$GH_FIX/runs"; echo 0 > "$GH_FIX/jobs.41"
  run cmd_cancel_ci --all
  assert_success
  assert_equal "$(cat "$GH_FIX/cancelled")" 41
  assert_output --partial "cancel-ci c: why=preempt resumes onto its runs; kept"
}

@test "a cancel GitHub refuses fails, and is never reported as nothing to cancel" {
  ledger s5 human
  echo 51 > "$GH_FIX/runs"; echo 0 > "$GH_FIX/jobs.51"; touch "$GH_FIX/cancel-fails"
  run cmd_cancel_ci s5
  assert_failure 1
  assert_output --partial "gh run cancel 51 -R acme/widget failed; it is still queued"
  refute_output --partial "no unstarted run"
}

@test "a checkout outside the worktree root is never read as the session's own branch" {
  ledger s6 human
  WT_ROOT="$SANDBOX/elsewhere"
  echo 61 > "$GH_FIX/runs"; echo 0 > "$GH_FIX/jobs.61"
  run cmd_cancel_ci s6
  assert_success
  assert_output --partial "is not a worktree under $SANDBOX/elsewhere"
  [ ! -e "$GH_FIX/cancelled" ]
}

@test "park refuses --cancel-ci on a pr park" {
  run park_flow park sess --why pr --pr acme/widget#3 --cancel-ci
  assert_failure 2
  assert_output --partial "--cancel-ci is for a park that is not a pr park"
}
