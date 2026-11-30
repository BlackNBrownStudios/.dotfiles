#!/usr/bin/env bats
# claude-cloud-run: a cloud session's PR is found in the PR store by the exact `Item:` slug, and never through gh (ar-1703).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  RUN="$REPO_ROOT/.local/bin/claude-cloud-run"
  export CLAUDE_BIN="$SANDBOX/bin/claude-stub" CLOUD_POLL_SEC=0 CLOUD_TIMEOUT_MIN=1
  printf '#!/usr/bin/env bash\nexit 0\n' > "$CLAUDE_BIN"; chmod +x "$CLAUDE_BIN"
  printf '#!/usr/bin/env bash\necho "agent-queue $*" >> "$NOTES_FIXTURE/aq.log"\n' > "$SANDBOX/bin/agent-queue"; chmod +x "$SANDBOX/bin/agent-queue"
  gh_script 'echo "gh $*" >> "$NOTES_FIXTURE/gh.log"; exit 1'
}

@test "the PR whose Items name the slug, created since the run began, is recorded; a longer slug's and an older PR are not" {
  ss_answer prs.out '[
    {"number": 31, "created_at": "2999-01-01T00:00:00Z", "items": ["a-b-c"]},
    {"number": 20, "created_at": "2000-01-01T00:00:00Z", "items": ["a-b"]},
    {"number": 30, "created_at": "2999-01-01T00:00:00Z", "items": ["x", "a-b"]}]'
  run "$RUN" a-b o/r 'do it'
  assert_success
  assert_output --partial 'o/r#30 is open'
  grep -q '^agent-queue set a-b pr=o/r#30$' "$NOTES_FIXTURE/aq.log"
  grep -q '^schedules-sync prs o/r --state all --since ' "$SS_FIXTURE/calls.log"
  [ ! -e "$NOTES_FIXTURE/gh.log" ]
}

@test "a repo the PR store does not sync is refused before any session is created" {
  ss_answer prs.rc 3
  run "$RUN" a-b o/unlisted 'do it'
  assert_failure 2
  assert_output --partial 'is not a repo the PR store syncs'
  [ ! -e "$NOTES_FIXTURE/aq.log" ]
}
