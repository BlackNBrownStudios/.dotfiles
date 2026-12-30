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
  assert_line 'binary: --allow-dangerously-skip-permissions --resume sid-1'
  assert_line 'token: tok-of-/acct/alt dir: /acct/alt'
  CLAUDE_CODE_OAUTH_TOKEN=chosen run typed --resume sid-1
  assert_line 'token: chosen dir: main'
}

@test "a work machine stays on its one login" {
  echo DOTFILES_ROLE=work > "$DOTFILES_MACHINE_ENV"
  run typed --resume sid-1
  assert_success
  assert_output 'binary: --allow-dangerously-skip-permissions --resume sid-1'
}

# hand [args] -- `cl <args>` in a shell that sourced .ai-rc
hand() {
  bash -c '. "$1/.ai-rc" >/dev/null 2>&1; shift; cl "$@"' _ "$REPO_ROOT" "$@"
}

@test "cl starts on the hand settings, whose compaction window is wider than a dispatched session's" {
  run hand --acct alt -r sid-1
  assert_success
  assert_output "launcher: run --acct alt --settings $HOME/.dotfiles/.config/claude/hand-settings.json --permission-mode plan --allow-dangerously-skip-permissions -r sid-1"
  run jq -en --slurpfile hand "$REPO_ROOT/.config/claude/hand-settings.json" \
    --slurpfile shared "$REPO_ROOT/.claude/settings.json" '$hand[0].autoCompactWindow > $shared[0].autoCompactWindow'
  assert_success
}

@test "a typed claude and cl --lazer stay on the shared settings" {
  printf '#!/usr/bin/env bash\necho "lazer: $*"\n' > "$SANDBOX/bin/claude-lazer"
  chmod +x "$SANDBOX/bin/claude-lazer"
  run hand --lazer
  assert_output 'lazer: --permission-mode plan --allow-dangerously-skip-permissions'
  run typed
  refute_output --partial '--settings'
}
