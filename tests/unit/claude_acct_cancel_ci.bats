#!/usr/bin/env bats
# claude-acct cancel-ci: a stopped session's unstarted CI runs are cancelled, and nothing else is.
# A wrong cancel throws away a gate someone waits on, so each kept case gets a test. gh is stubbed:
# it answers from fixture files and logs every cancel.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export CLAUDE_ACCT_PARKED_DIR="$SANDBOX/parked" GH_FIX="$SANDBOX/gh"
  mkdir -p "$CLAUDE_ACCT_PARKED_DIR" "$GH_FIX"
  WT="$SANDBOX/wt"
  git init -q -b agent-1-x "$WT"
  git -C "$WT" remote add origin git@github.com:acme/widget.git
  cat > "$SANDBOX/bin/gh" <<'EOF'
#!/usr/bin/env bash
# run list -> $GH_FIX/runs (ids, one per line, already filtered); api .../runs/<id>/jobs -> $GH_FIX/jobs.<id>
case "$1 $2" in
  "run list") cat "$GH_FIX/runs" ;;
  "run cancel") echo "$3" >> "$GH_FIX/cancelled" ;;
  api*) id=$(sed -n 's#.*/runs/\([0-9]*\)/jobs#\1#p' <<< "$2"); cat "$GH_FIX/jobs.$id" ;;
esac
EOF
  chmod +x "$SANDBOX/bin/gh"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/bin/claude-acct"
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

@test "--all skips the pr park and cancels the rest" {
  ledger a human; ledger b pr
  echo 41 > "$GH_FIX/runs"; echo 0 > "$GH_FIX/jobs.41"
  run cmd_cancel_ci --all
  assert_success
  assert_equal "$(cat "$GH_FIX/cancelled")" 41
}

@test "park refuses --cancel-ci on a pr park" {
  run park_flow park sess --why pr --pr acme/widget#3 --cancel-ci
  assert_failure 2
  assert_output --partial "--cancel-ci cancels the runs a pr park waits on"
}
