#!/usr/bin/env bats
# The `## Doc files` picture in layout.md and the `docs` rows of systems.md are one standard:
# every docs row has a `[row: <start of its criterion>]` tag in the picture, every tag names a
# docs row, and every entry of the picture names its owner in brackets. Each negative control
# changes a copy of one file and the same check must fail.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  DOCS="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)/.local/src/docs"
  SYSTEMS="$DOCS/systems.md"
  LAYOUT="$DOCS/layout.md"
}

# docs_rows <systems.md>: the criterion of each docs row, backticks dropped.
docs_rows() {
  awk -F'|' '/^## /{ on = ($0 == "## Criteria") } on && $2 ~ /^ *docs *$/ { c = $4; gsub(/`/, "", c); gsub(/^ +| +$/, "", c); print c }' "$1"
}

# picture <layout.md>: the lines of the `## Doc files` code block.
picture() {
  awk '/^## /{ on = ($0 == "## Doc files") } on && /^```/{ fence = !fence; next } on && fence' "$1"
}

# picture_check <systems.md> <layout.md>: one line per defect, nothing when the two agree.
picture_check() {
  local rows tags row tag n
  rows="$(docs_rows "$1")"
  tags="$(picture "$2" | grep -o '\[row: [^]]*\]' | sed 's/^\[row: //; s/\]$//')"
  [ -n "$rows" ] || { echo "no docs rows in $1"; return; }
  while IFS= read -r row; do
    grep -qxF -- "$row" <<<"$(while IFS= read -r tag; do [[ $row == "$tag"* ]] && echo "$row"; done <<<"$tags")" ||
      echo "docs row has no picture line: $row"
  done <<<"$rows"
  while IFS= read -r tag; do
    [ -n "$tag" ] || continue
    n=$(while IFS= read -r row; do [[ $row == "$tag"* ]] && echo x; done <<<"$rows" | wc -l)
    [ "$n" -eq 1 ] || echo "picture tag names $n docs rows: $tag"
  done <<<"$tags"
  picture "$2" | awk '
    function close_entry() { if (entry != "" && entry !~ /\[/ && entry !~ /^[^ ]+\/ *$/) print "picture entry names no row or owner: " entry }
    /^ {2,4}[^ ]/ { close_entry(); entry = $0; sub(/^ +/, "", entry); next }
    /^ {5,}/ && entry != "" { entry = entry " " $0; next }
    { close_entry(); entry = "" }
    END { close_entry() }'
}

@test "the picture and the docs rows of systems.md agree" {
  run picture_check "$SYSTEMS" "$LAYOUT"
  assert_success
  assert_output ''
}

@test "the picture has entries, so the check above is not vacuous" {
  [ "$(docs_rows "$SYSTEMS" | wc -l)" -ge 8 ]
  [ "$(picture "$LAYOUT" | grep -o '\[row: ' | wc -l)" -ge 8 ]
}

@test "NEGATIVE CONTROL: a docs row added to systems.md with no picture line fails" {
  sed 's/^## Changing this doc/| docs | base | A changelog nobody pictured | `doc CHANGELOG.md` | test |\n\n&/' "$SYSTEMS" > "$BATS_TEST_TMPDIR/systems.md"
  run picture_check "$BATS_TEST_TMPDIR/systems.md" "$LAYOUT"
  assert_output --partial 'docs row has no picture line: A changelog nobody pictured'
}

@test "NEGATIVE CONTROL: a row tag naming no docs row fails" {
  sed 's/\[row: A docs index\]/[row: A docs index nobody wrote]/' "$LAYOUT" > "$BATS_TEST_TMPDIR/layout.md"
  run picture_check "$SYSTEMS" "$BATS_TEST_TMPDIR/layout.md"
  assert_output --partial 'picture tag names 0 docs rows: A docs index nobody wrote'
  assert_output --partial 'docs row has no picture line: A docs index'
}

@test "NEGATIVE CONTROL: an entry with no bracket fails" {
  sed 's/^  \.mcp\.json .*/  .mcp.json            the MCP servers this repo uses/' "$LAYOUT" > "$BATS_TEST_TMPDIR/layout.md"
  run picture_check "$SYSTEMS" "$BATS_TEST_TMPDIR/layout.md"
  assert_output --partial 'picture entry names no row or owner: .mcp.json'
}
