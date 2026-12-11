#!/usr/bin/env bats
# A workflow that checks this repo out text only drops the fonts and images, most of the tree's bytes:
# a pool pod fetching them with the rest of a push's jobs ran past its timeout (tests.yml ar-5643;
# queue doc, ledger and gate guard ar-8798). The list's home is tests.yml's &text-only; a copy in
# another workflow (a YAML anchor cannot cross files) must keep every line, or a new binary type
# stays in one fetch.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  WF="$BATS_TEST_DIRNAME/../../.github/workflows"
}

# excludes FILE -> the sparse-checkout exclusion lines (`!*.ext`) in FILE, unindented, one per line.
excludes() {
  sed -nE 's/^ +(!\*\.[A-Za-z0-9]+)$/\1/p' "$1"
}

@test "every workflow's text-only exclusions equal tests.yml's &text-only list" {
  local home f n=0
  home=$(excludes "$WF/tests.yml")
  [ -n "$home" ] || fail "tests.yml has no !*.ext lines: its &text-only list moved or changed form"
  for f in "$WF"/*.yml; do
    [ "$f" != "$WF/tests.yml" ] || continue
    [ -n "$(excludes "$f")" ] || continue
    n=$((n + 1))
    # The list works only with these two: without blob:none the binaries are fetched anyway, and in
    # cone mode the ! lines are not exclusions.
    grep -qE '^ +filter: blob:none$' "$f" || fail "$(basename "$f") has the text-only list but no filter: blob:none"
    grep -qE '^ +sparse-checkout-cone-mode: false$' "$f" || fail "$(basename "$f") has the text-only list but not sparse-checkout-cone-mode: false"
    assert_equal "$(basename "$f"): $(excludes "$f" | tr '\n' ' ')" "$(basename "$f"): $(tr '\n' ' ' <<<"$home")"
  done
  ((n >= 3)) || fail "found $n workflows with a text-only copy, expected queue-doc, ledger and gate-guard at least"
}

@test "excludes reads indented !*.ext lines and nothing else" {
  printf '          sparse-checkout: |\n            /*\n            !*.ttf\n            !*.png\n      - run: echo "!*.x"\n' > "$BATS_TEST_TMPDIR/wf.yml"
  run excludes "$BATS_TEST_TMPDIR/wf.yml"
  assert_output $'!*.ttf\n!*.png'
}
