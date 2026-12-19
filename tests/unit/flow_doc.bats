#!/usr/bin/env bats
# agent-web/docs/flow.md names each Flow element's code as `path symbol`, paths under .local/src,
# with no line number: a line number went stale whenever a PR moved code above it, a red on a PR
# that never touched the doc. Each ref must resolve: the file exists and holds the symbol, so a
# deleted file or a renamed or removed writer fails here. The doc's refs span hub-core, agent-web
# and fleet-dispatch, which the picker cannot see, so this file is in tests/broad.txt.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SRC="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)/.local/src"
  DOC="$SRC/agent-web/docs/flow.md"
}

# refs <doc> -> one `path symbol` per line (symbol may be empty)
refs() {
  grep -oE '`[a-z0-9_./-]+/[a-z0-9_.-]+\.(rs|js|sh)( [A-Za-z_][A-Za-z0-9_]*)?`' "$1" | tr -d '`'
}

# check <src root> <doc>: prints each ref that does not resolve, fails when any does not
check() {
  local root=$1 doc=$2 path sym bad=0
  while read -r path sym; do
    if [ ! -f "$root/$path" ]; then echo "no file: $path"; bad=1; continue; fi
    [ -n "$sym" ] || continue
    grep -qw -- "$sym" "$root/$path" && continue
    echo "no symbol: $path $sym; update agent-web/docs/flow.md"
    bad=1
  done < <(refs "$doc")
  return "$bad"
}

@test "flow.md: names at least 40 code refs" {
  [ "$(refs "$DOC" | wc -l)" -ge 40 ]
}

@test "flow.md: every path symbol resolves" {
  run check "$SRC" "$DOC"
  assert_success
  assert_output ''
}

@test "flow.md negative control: a missing file and a renamed symbol fail" {
  printf '%s\n' '`hub-core/src/no_such.rs x`' '`hub-core/src/flow.rs STALE_SECS_RENAMED`' > "$BATS_TEST_TMPDIR/bad.md"
  run check "$SRC" "$BATS_TEST_TMPDIR/bad.md"
  assert_failure
  assert_line --partial 'no file: hub-core/src/no_such.rs'
  assert_line --partial 'no symbol: hub-core/src/flow.rs STALE_SECS_RENAMED'
}

@test "flow.md: lines added above a symbol leave its ref resolving" {
  mkdir -p "$BATS_TEST_TMPDIR/src/a"
  printf 'fn keep() {}\n' > "$BATS_TEST_TMPDIR/src/a/m.rs"
  printf '%s\n' '`a/m.rs keep`' > "$BATS_TEST_TMPDIR/doc.md"
  run check "$BATS_TEST_TMPDIR/src" "$BATS_TEST_TMPDIR/doc.md"
  assert_success
  printf '// new\n// lines\n%s\n' "$(cat "$BATS_TEST_TMPDIR/src/a/m.rs")" > "$BATS_TEST_TMPDIR/src/a/m.rs"
  run check "$BATS_TEST_TMPDIR/src" "$BATS_TEST_TMPDIR/doc.md"
  assert_success
  assert_output ''
}
