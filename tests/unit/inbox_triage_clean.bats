#!/usr/bin/env bats
# inbox-triage clean: route cuts a model's row to ROW_CHARS with it, so the cut ends at a word, never inside
# one. A cut inside `#of/<id>` left `#o` on the filed row beside the whole tag the filer carried back (ar-12175).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/lib/md-render.sh"
  # shellcheck source=/dev/null
  . "$REPO_ROOT/.local/src/inbox-triage/lib/ask.sh"
}

@test "a row over the width is cut at the last whole word, so no tag is left half written (ar-12175)" {
  local row='#agent #from/verify-gm-3-1 fix(ui): the menu flickers when a scene loads over the last one and the pause screen opens at the same time, too #size/s #of/gm-3 #owner/agent'
  run clean 150 <<<"$row"
  assert_success
  assert_output '#agent #from/verify-gm-3-1 fix(ui): the menu flickers when a scene loads over the last one and the pause screen opens at the same time, too #size/s'
  # negative control: the old character cut is what left the stub
  assert_equal "$(cut -c1-150 <<<"$row")" '#agent #from/verify-gm-3-1 fix(ui): the menu flickers when a scene loads over the last one and the pause screen opens at the same time, too #size/s #o'
}

@test "a cut that falls on a space keeps the word before it and no trailing space" {
  run clean 5 <<<'ab cd ef'
  assert_output 'ab cd'
  run clean 7 <<<'ab cd  ef'
  assert_output 'ab cd'
}

@test "text within the width is kept whole, and one word wider than it is cut at the width" {
  run clean 40 <<<'fix(ui): a row #size/s'
  assert_output 'fix(ui): a row #size/s'
  run clean 5 <<<'abcdefgh'
  assert_output 'abcde'
}

@test "clean still makes one printable ASCII line" {
  run clean 20 < <(printf 'a\tb\nc')
  assert_output 'abc'
}
