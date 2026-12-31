#!/usr/bin/env bats
# The declarations that compile hub-tui's kept-view tests (src/app/tests/kept_views.rs, the views
# the human asked to keep) into its test build: app.rs `#[cfg(test)] mod tests;` and tests.rs `mod kept_views;`. Drop or
# gate off either and the kept views lose their tests without kept_views.rs changing. tests.rs changes
# too often to review each time, so the land rules in factory.json send this file to a second agent instead.
# A #[test] inside either file could not hold the line: dropping it drops that test too.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  APP="$ROOT/.local/src/hub-tui/src/app.rs"
  TESTS="$ROOT/.local/src/hub-tui/src/app/tests.rs"
}

# declared FILE NAME ATTRS: exit 0 when FILE declares `mod NAME;` on a line of its own, outside any
# block comment, with exactly the attributes ATTRS ("" for none, else one line such as `#[cfg(test)]`)
# above it, and has no inner `#![cfg` that gates the whole file; else print why and exit 1. Between the
# `mod` and the item before it (a line ending in `;`, `{` or `}`) only blank lines, `//` comments and
# whole one-line attributes may stand: any other line fails, so no attribute hides above it.
declared() {
  awk -v name="$2" -v want="$3" '
    function count(s, pat,   n) { n = 0; while ((i = index(s, pat)) > 0) { n++; s = substr(s, i + length(pat)) } return n }
    /^[[:space:]]*#!\[cfg/ { inner = 1 }
    {
      line[NR] = $0
      if ($0 == "mod " name ";" && depth == 0) at = NR
      code = $0; gsub(/"([^"\\]|\\.)*"/, "", code); sub(/\/\/.*/, "", code)
      depth += count(code, "/*") - count(code, "*/")
    }
    END {
      if (inner) { print FILENAME ": an inner #![cfg] gates the whole file"; exit 1 }
      if (!at) { print FILENAME ": no uncommented `mod " name ";` line"; exit 1 }
      attrs = ""
      for (j = at - 1; j > 0; j--) {
        l = line[j]; sub(/^[[:space:]]+/, "", l)
        if (l == "" || l ~ /^\/\//) continue
        if (l ~ /^#\[.*\]$/) { attrs = l (attrs == "" ? "" : "\n" attrs); continue }
        if (l !~ /^#/ && l ~ /[;{}]$/) break
        print FILENAME ": line " j " above `mod " name ";` is neither an item end, a comment nor a one-line attribute: " l; exit 1
      }
      if (attrs != want) { print FILENAME ": `mod " name ";` has attributes [" attrs "], want [" want "]"; exit 1 }
    }' "$1"
}

@test "kept views: app.rs compiles tests.rs into the test build" {
  run declared "$APP" tests '#[cfg(test)]'
  assert_success
}

@test "kept views: tests.rs declares kept_views with nothing gating it off" {
  run declared "$TESTS" kept_views ''
  assert_success
}

@test "kept views: a dropped, commented, gated or wrapped declaration fails" {
  f="$BATS_TEST_TMPDIR/tests.rs"
  for body in 'mod entered;' '// mod kept_views;' '    mod kept_views;' $'#[cfg(any())]\nmod kept_views;' \
    $'#[cfg(any())]\n/// doc\nmod kept_views;' $'/*\nmod kept_views;\n*/' $'#![cfg(any())]\nmod kept_views;' \
    $'#[cfg(\n    any()\n)]\nmod kept_views;' $'#[cfg(any())]\n/* x */\nmod kept_views;'; do
    printf '%s\n' "$body" >"$f"
    run declared "$f" kept_views ''
    assert_failure
  done
  printf '%s\n' '// reads src/*.rs, "/*"' 'mod entered;' 'mod kept_views;' >"$f"
  run declared "$f" kept_views ''
  assert_success
  printf 'mod tests;\n' >"$f"
  run declared "$f" tests '#[cfg(test)]'
  assert_failure
  printf '#[cfg(not(test))]\nmod tests;\n' >"$f"
  run declared "$f" tests '#[cfg(test)]'
  assert_failure
}
