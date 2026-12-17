#!/usr/bin/env bats
# agent-web/docs/flow.md names each Flow element's code as `path:line symbol`, paths under
# .local/src. Each must resolve: the file exists and the symbol is on that line, so a moved or
# renamed writer fails here instead of leaving the doc pointing at the wrong line. The doc's refs
# span hub-core, agent-web and fleet-dispatch, which the picker cannot see, so this file is in
# tests/broad.txt; a red names the line the symbol moved to.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SRC="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)/.local/src"
  DOC="$SRC/agent-web/docs/flow.md"
}

# refs <doc> -> one `path line symbol` per line (symbol may be empty)
refs() {
  grep -oE '`[a-z0-9_./-]+\.(rs|js|sh):[0-9]+( [A-Za-z_][A-Za-z0-9_]*)?`' "$1" | tr -d '`' | sed -E 's/:([0-9]+)/ \1/'
}

# check <src root> <doc>: prints each ref that does not resolve, fails when any does not
check() {
  local root=$1 doc=$2 path line sym n at bad=0
  while read -r path line sym; do
    if [ ! -f "$root/$path" ]; then echo "no file: $path"; bad=1; continue; fi
    n=$(wc -l < "$root/$path")
    if [ "$line" -gt "$n" ]; then echo "past the end: $path:$line ($n lines)"; bad=1; continue; fi
    [ -n "$sym" ] || continue
    if sed -n "${line}p" "$root/$path" | grep -qw -- "$sym"; then continue; fi
    at=$(grep -nw -- "$sym" "$root/$path" | head -1 | cut -d: -f1)
    if [ -n "$at" ]; then echo "moved: $path:$line $sym is now at line $at; update agent-web/docs/flow.md"
    else echo "no symbol: $path $sym"; fi
    bad=1
  done < <(refs "$doc")
  return "$bad"
}

@test "flow.md: names at least 40 code refs" {
  [ "$(refs "$DOC" | wc -l)" -ge 40 ]
}

@test "flow.md: every path:line symbol resolves" {
  run check "$SRC" "$DOC"
  assert_success
  assert_output ''
}

@test "flow.md negative control: a missing file, a line past the end, a moved and an unknown symbol fail" {
  printf '%s\n' '`hub-core/src/no_such.rs:1 x`' '`hub-core/src/flow.rs:999999 worst`' '`hub-core/src/flow.rs:1 not_a_symbol_here`' '`hub-core/src/flow.rs:1 STALE_SECS`' > "$BATS_TEST_TMPDIR/bad.md"
  run check "$SRC" "$BATS_TEST_TMPDIR/bad.md"
  assert_failure
  assert_line --partial 'no file: hub-core/src/no_such.rs'
  assert_line --partial 'past the end: hub-core/src/flow.rs:999999'
  assert_line --partial 'no symbol: hub-core/src/flow.rs not_a_symbol_here'
  assert_line --partial 'moved: hub-core/src/flow.rs:1 STALE_SECS is now at line'
}
