#!/usr/bin/env bats
# `sessions list <project>` for a lab project that shares a repo's checkout (notes-cockpit, agent-runtime):
# a session registers under the repo it ran in (dotfiles), so the project lists the ones the queue credits
# to it, never every session of the repo.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SUBJECT="$REPO_ROOT/.local/bin/sessions"
  mkdir -p "$HOME/.agent/sessions/dotfiles" "$HOME/.agent/sessions/notes-cockpit"
  rmdir "$HOME/.agent/sessions/notes-cockpit"
  now="$(date +%s)"
  for id in aaaa1111 bbbb2222; do
    printf '{"session_id":"%s","project":"dotfiles","updated":%s,"edits":3,"first_prompt":"work %s"}\n' \
      "$id" "$now" "$id" >> "$HOME/.agent/sessions/dotfiles/sessions.jsonl"
  done
  export PROJECT_MAP_FILE="$BATS_TEST_TMPDIR/project-map.json"
  cat > "$PROJECT_MAP_FILE" <<'JSON'
{"trackers": {"dotfiles": {}, "notes-cockpit": {"repo": "dotfiles"}}}
JSON
  # shellcheck disable=SC2016
  printf '#!/bin/sh\nprintf "%%s\\n" "{\\"slug\\":\\"nc-1\\",\\"project\\":\\"notes-cockpit\\",\\"sessions\\":\\"aaaa1111\\"}" "{\\"slug\\":\\"ar-1\\",\\"project\\":\\"agent-runtime\\",\\"sessions\\":\\"bbbb2222\\"}"\n' \
    > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
}

@test "a project sharing a checkout lists the sessions the queue credits to it, not the repo's others" {
  run "$SUBJECT" list notes-cockpit
  assert_success
  assert_output --partial 'aaaa1111'
  refute_output --partial 'bbbb2222'
}

@test "a project with no credited session says it has none" {
  printf '#!/bin/sh\nexit 0\n' > "$SANDBOX/bin/agent-queue"
  run "$SUBJECT" list notes-cockpit
  assert_success
  assert_output --partial "No registered sessions for 'notes-cockpit'"
}

@test "the repo's own listing is unchanged" {
  run "$SUBJECT" list dotfiles
  assert_success
  assert_output --partial 'aaaa1111'
  assert_output --partial 'bbbb2222'
}
