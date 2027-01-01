#!/usr/bin/env bats
# .ai-rc's `claude`, as typed in a shell: a session start goes through `claude-acct run`, which gives it an
# account's setup token (claude_acct_launch.bats covers that half); the rest reaches the bare binary.
# Without the launcher Claude falls back to an old browser login and asks for /login (2026-12-29).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export DOTFILES_MACHINE_ENV="$SANDBOX/machine.env" # absent: a personal machine
  unset CLAUDE_CODE_OAUTH_TOKEN CLAUDE_CONFIG_DIR DOTFILES_ROLE CLAUDE_ORG
  printf '#!/usr/bin/env bash\n[ "$1" = token ] && echo "tok-of-$2" || echo "launcher: $*"\n' > "$SANDBOX/bin/claude-acct"
  printf '#!/usr/bin/env bash\necho "binary: $*"\n[ -z "$CLAUDE_CODE_OAUTH_TOKEN" ] || echo "token: $CLAUDE_CODE_OAUTH_TOKEN dir: ${CLAUDE_CONFIG_DIR:-main}"\n' > "$SANDBOX/bin/claude"
  chmod +x "$SANDBOX/bin/claude-acct" "$SANDBOX/bin/claude"
  HAND="$HOME/.config/claude/hand-settings.json"
  mkdir -p "${HAND%/*}" && echo '{}' > "$HAND"
}

# typed [args] -- `claude <args>` in a shell that sourced .ai-rc
typed() {
  bash -c '. "$1/.ai-rc" >/dev/null 2>&1; shift; claude "$@"' _ "$REPO_ROOT" "$@"
}

@test "a session start, --resume included, goes through the account launcher" {
  run typed --permission-mode plan --resume sid-1
  assert_success
  assert_output 'launcher: run --allow-dangerously-skip-permissions --permission-mode plan --resume sid-1'
  run typed
  assert_output 'launcher: run --allow-dangerously-skip-permissions'
}

@test "a subcommand reaches the binary and picks no account" {
  run typed mcp list
  assert_output 'binary: --allow-dangerously-skip-permissions mcp list'
  run typed update
  assert_output 'binary: --allow-dangerously-skip-permissions update'
}

@test "a caller that named an account keeps it, on that account's token" {
  CLAUDE_CONFIG_DIR=/acct/alt run typed --resume sid-1
  assert_line "binary: --settings $HAND --allow-dangerously-skip-permissions --resume sid-1"
  assert_line 'token: tok-of-/acct/alt dir: /acct/alt'
  CLAUDE_CODE_OAUTH_TOKEN=chosen run typed --resume sid-1
  assert_line 'token: chosen dir: main'
}

# The same rule as claude-acct run (is_hand_start in acct/launch.rs).
@test "on a named account, a headless run or one with its own --settings gets no hand settings" {
  local args
  for args in '-p hi' '--print hi' '--settings /own.json' '--settings=/own.json'; do
    # shellcheck disable=SC2086 # each case is a list of words
    CLAUDE_CONFIG_DIR=/acct/alt run typed $args
    assert_line "binary: --allow-dangerously-skip-permissions $args"
  done
}

@test "a work machine stays on its one login" {
  echo DOTFILES_ROLE=work > "$DOTFILES_MACHINE_ENV"
  run typed --resume sid-1
  assert_success
  assert_output 'binary: --allow-dangerously-skip-permissions --resume sid-1'
}
