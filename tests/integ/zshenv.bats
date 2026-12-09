#!/usr/bin/env bats
# .zshenv: the one file an `ssh <node> <command>` zsh reads. It puts the tools dirs on PATH, sources a
# machine's cloud-creds loader only when one exists and the token is not already set, and prints nothing.
# HOME is a stub with a stub loader, so nothing of this account's runs.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  command -v zsh >/dev/null || skip "zsh not installed"
  export HOME="$BATS_TEST_TMPDIR" ZDOTDIR="$BATS_TEST_TMPDIR" PATH=/usr/bin:/bin
  unset DIGITALOCEAN_ACCESS_TOKEN
  ln -s "$BATS_TEST_DIRNAME/../../.zshenv" "$HOME/.zshenv"
  LOADER="$HOME/.config/secrets/load-secrets.sh"
}

stub_loader() {
  mkdir -p "${LOADER%/*}"
  printf 'export DIGITALOCEAN_ACCESS_TOKEN=from-loader\n' > "$LOADER"
}

@test "no loader: rc 0, tools dirs lead PATH, nothing printed" {
  run zsh -c 'echo "rc=$? path=$PATH tok=${DIGITALOCEAN_ACCESS_TOKEN:-unset}"'
  assert_success
  assert_output "rc=0 path=$HOME/.local/bin:$HOME/.cargo/bin:/usr/bin:/bin tok=unset"
}

@test "a loader present is sourced" {
  stub_loader
  run zsh -c 'echo "tok=$DIGITALOCEAN_ACCESS_TOKEN"'
  assert_success
  assert_output 'tok=from-loader'
}

@test "a token the caller set wins: the loader is not sourced" {
  stub_loader
  DIGITALOCEAN_ACCESS_TOKEN=caller run zsh -c 'echo "tok=$DIGITALOCEAN_ACCESS_TOKEN"'
  assert_success
  assert_output 'tok=caller'
}

@test "a tools dir already on PATH is not listed twice" {
  PATH="$HOME/.cargo/bin:/usr/bin:/bin" run zsh -c 'echo "$PATH"'
  assert_success
  assert_output "$HOME/.local/bin:$HOME/.cargo/bin:/usr/bin:/bin"
}
