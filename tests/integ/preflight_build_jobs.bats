#!/usr/bin/env bats
# session-preflight.sh: a session's own cargo runs get the host's build job count through
# CLAUDE_ENV_FILE. About 9 sessions on razer-laptop ran cargo at its default, a job per CPU each, and
# paged NodeLoadHigh (ar-11107).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  export CLAUDE_PROJECT_DIR="$SANDBOX/repo" CLAUDE_ENV_FILE="$SANDBOX/env.sh"
  export FLEET_CAP_DROPIN_DIR="$SANDBOX/dropins" DOTFILES_AUTOPULL_BUILD_MEM_MB=64000
  unset CARGO_BUILD_JOBS DOTFILES_AUTOPULL_BUILD_CPUS BUILD_SCOPE_LIB
  mkdir -p "$CLAUDE_PROJECT_DIR"
  git -C "$CLAUDE_PROJECT_DIR" init -q .
  printf '#!/bin/sh\necho 8\n' >"$SANDBOX/bin/nproc"
  chmod +x "$SANDBOX/bin/nproc"
}

preflight() { bash "$REPO_ROOT/.config/shared-hooks/session-preflight.sh" </dev/null; }

@test "a session's Bash commands get the host's build job count, written once and beside what another hook wrote" {
  echo 'export OTHER=1' >"$CLAUDE_ENV_FILE"
  run preflight
  assert_success
  run preflight
  assert_success
  run cat "$CLAUDE_ENV_FILE"
  assert_output $'export OTHER=1\nexport CARGO_BUILD_JOBS=4'
}

@test "a job count already set is left alone" {
  CARGO_BUILD_JOBS=7 run preflight
  assert_success
  [ ! -e "$CLAUDE_ENV_FILE" ]
}

@test "with no build-scope.sh the session still gets its preflight, and stderr says why there is no count" {
  BUILD_SCOPE_LIB="$SANDBOX/none.sh" run --separate-stderr preflight
  assert_success
  assert_output --partial 'Session Preflight'
  [[ "$stderr" == *'no build job count from'* ]]
  [ ! -e "$CLAUDE_ENV_FILE" ]
}

# /clear and a fork start a new session id with an empty env file: they get the count, and no context.
@test "a /clear or a fork gets the job count and injects nothing, and settings.json runs the hook on both" {
  local src
  for src in clear fork; do
    rm -f "$CLAUDE_ENV_FILE"
    run --separate-stderr bash "$REPO_ROOT/.config/shared-hooks/session-preflight.sh" \
      <<<'{"hook_event_name":"SessionStart","source":"'"$src"'","session_id":"s1"}'
    assert_success
    assert_output ''
    run cat "$CLAUDE_ENV_FILE"
    assert_output 'export CARGO_BUILD_JOBS=4'
    run jq -e --arg s "$src" '[.hooks.SessionStart[].matcher | split("|")[]] | index($s) != null' "$REPO_ROOT/.claude/fleet/settings.json"
    assert_success
  done
}
