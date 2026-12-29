#!/usr/bin/env bats
# md-render.sh md_ascii: the Unicode-to-ASCII fold agentctl-inbox-plan and agentctl-inbox-triage run text through.
# Inputs are written as printf byte escapes so this file stays plain ASCII.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # shellcheck source=/dev/null
  . "$MD_RENDER_LIB"
}

@test "Unicode punctuation is folded, never dropped" {
  # iconv on its own DELETES an em dash and joins the two words it separated, which is why
  # the named substitutions run first and iconv is only the backstop.
  run bash -c '. "$MD_RENDER_LIB"; printf "left\xE2\x80\x94right and a \xE2\x86\x92 arrow\n" | md_ascii'
  assert_success
  assert_output 'left - right and a -> arrow'
}

@test "no non-ASCII byte comes out" {
  local out
  out="$(printf 'curly \xE2\x80\x98quotes\xE2\x80\x99 an ellipsis\xE2\x80\xA6 a bullet \xE2\x80\xA2 a middot \xC2\xB7 a \xC3\xA9\n' | md_ascii)"
  assert_equal "$out" "curly 'quotes' an ellipsis... a bullet - a middot - a "
}
