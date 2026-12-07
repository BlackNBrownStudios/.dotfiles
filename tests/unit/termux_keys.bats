#!/usr/bin/env bats
# .termux/termux.properties: the NTS key on the extra-keys row types the tmux prefix plus C-n, and
# .tmux.conf binds that to today's daily note on hub. A rebound prefix or C-n would otherwise leave
# the phone key dead with no test failing (ar-7770).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
}

@test "the NTS key types C-b C-n, the prefix .tmux.conf sets" {
  run grep -F "{macro: 'CTRL b CTRL n', display: 'NTS'}" "$ROOT/.termux/termux.properties"
  assert_success
  run grep -Ex 'set(-option)? -g prefix C-b' "$ROOT/.tmux.conf"
  assert_success
}

@test "Prefix+C-n in .tmux.conf opens today's daily note on hub" {
  run grep -E '^bind .* C-n run-shell "tmx root hub"$' "$ROOT/.tmux.conf"
  assert_success
}
