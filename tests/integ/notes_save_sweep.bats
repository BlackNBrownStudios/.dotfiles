#!/usr/bin/env bats
# markdown.lua's on-save Focus sweep: saving a daily note still files a finished task under
# Done, but the cursor and the scroll stay where they were. It used to follow the task down
# to Done (human, 2026-11-04: "moves my cursor down there, don't want that anymore").
#
# These load the real plugin config in a headless nvim (render-markdown stubbed), open a
# daily note so the Filetype hook installs the buffer autocmds, and `:write` it.
#
# Skips where nvim is absent; the test image pins it (tests/Dockerfile, NVIM_VERSION).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  command -v nvim >/dev/null || skip "nvim not installed"
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  SPEC="$REPO_ROOT/.config/nvim/lua/kennethblack/plugins/markdown.lua"
  PLUGIN="$REPO_ROOT/.config/nvim/local-plugins/notes.nvim"
  NOTE="$BATS_TEST_TMPDIR/2026-11-04.md"
  # Already in the sweep's layout, so the one thing a save changes is the finished task (row 9).
  cat > "$NOTE" <<'EOF'
# 2026-11-04

## Focus
### Urgent
- [ ] fire #c1104 #urgent

### High
- [x] finished task #c1104 #high
- [ ] next task #c1104 #high

### Normal

### Low
- [ ] someday #c1104 #low

### Parked

---
### Done
- [x] old done #c1104
EOF
}

# Open $NOTE with the plugin loaded, put the cursor on row $1 col $2, run the Lua in $3, then
# print "row col topline lines" and the buffer. BUF[i] is buffer row i, blanks kept (bats' own
# `lines` drops them).
save_run() {
  cat > "$BATS_TEST_TMPDIR/t.lua" <<EOF
vim.g.mapleader = " "
package.loaded["render-markdown"] = { setup = function() end }
dofile("$SPEC")[1].config()
vim.cmd("edit $NOTE")
vim.bo.filetype = "markdown"
vim.api.nvim_win_set_cursor(0, { $1, $2 })
$3
local c = vim.api.nvim_win_get_cursor(0)
io.stdout:write(table.concat({ c[1], c[2], vim.fn.winsaveview().topline, vim.api.nvim_buf_line_count(0) }, " ") .. "\n")
for _, l in ipairs(vim.api.nvim_buf_get_lines(0, 0, -1, false)) do io.stdout:write(l .. "\n") end
EOF
  nvim --headless -u NONE -i NONE --cmd "set rtp^=$PLUGIN" \
    -c "luafile $BATS_TEST_TMPDIR/t.lua" -c 'qa!' 2>&1
}

buf() { mapfile -t BUF <<<"$output"; }

@test "save files a finished task under Done and the cursor keeps its row" {
  run save_run 8 4 'vim.cmd "silent write"'
  assert_success
  buf
  assert_equal "${BUF[0]% *}" "8 4 1"
  assert_equal "${BUF[8]}" "- [ ] next task #c1104 #high"
  assert_equal "${BUF[19]}" "- [x] finished task #c1104 #high"
  assert_equal "${BUF[20]}" "- [x] old done #c1104"
  run grep -c 'finished task' "$NOTE"
  assert_output 1
}

@test "save keeps the scroll as well as the row" {
  run save_run 13 2 'vim.fn.winrestview { topline = 3, lnum = 13, col = 2 }; vim.cmd "silent write"'
  assert_success
  buf
  assert_equal "${BUF[0]% *}" "13 2 3"
}

@test "save clamps the cursor to the buffer when the sweep shortens it" {
  # three trailing blanks collapse to one, and the cursor sat on the last of them
  printf '\n\n\n' >> "$NOTE"
  run save_run 23 0 'vim.cmd "silent write"'
  assert_success
  buf
  local rows="${BUF[0]##* }"
  assert [ "$rows" -lt 23 ]
  # the exact top line depends on the headless window's height; it only has to show the cursor
  local row col top
  read -r row col top _ <<<"${BUF[0]}"
  assert_equal "$row $col" "$rows 0"
  assert [ "$top" -ge 1 ]
  assert [ "$top" -le "$row" ]
}

@test "the priority cycle still follows its task to the new lane" {
  # <leader>tP on "next task" (#high) raises it to #urgent, and the cursor goes with it
  run save_run 9 0 'vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<leader>tP", true, false, true), "x", false)'
  assert_success
  buf
  local row="${BUF[0]%% *}"
  assert_equal "${BUF[$row]}" "- [ ] next task #c1104 #urgent"
  assert [ "$row" -lt 9 ]
}

# The same input and expected text as the golden in focus_sweep.rs, so the two sweeps cannot
# drift. The save also stamps the tasks it finds, which the Rust sweep leaves to the rollover.
@test "a save files every line of Focus into a lane, as the Rust sweep does" {
  printf '%s' $'## Focus\n- [ ] plain top\n- [ ] task #high\n- bare bullet\n    its note\nplain line\n### Urgent\n- [ ] dropped\ntyped here\n- [ ] \n\n## Notes\nafter\n' > "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  run sed 's/ #c1104//' "$NOTE"
  assert_output "$(printf '%s' $'## Focus\n### Urgent\n- [ ] dropped #urgent\n- [ ] typed here #urgent\n\n### High\n- [ ] task #high\n\n### Normal\n\n### Low\n- [ ] plain top #low\n- [ ] bare bullet #low\n    its note\n- [ ] plain line #low\n\n### Parked\n\n---\n### Done\n\n## Notes\nafter\n')"
}

# Same input and expected text as sweep.rs golden_blank_lines_group_rows_inside_a_lane.
@test "a save keeps the blank lines that group a lane" {
  printf '%s' $'## Focus\n### High\n- [ ] h1 #high\n### Low\n- [ ] a #low\n- [x] b #low\n\n- [ ] c #urgent\n- [ ] d #low\n\n    its note\n- [ ] e #low\n\n\n- [ ] f #low\n### Urgent\n\n- [ ] u #urgent\n\n- [x] g\n\n- [x] h\n\n## Notes\n' > "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  run sed 's/ #c1104//' "$NOTE"
  assert_output "$(printf '%s' $'## Focus\n### Urgent\n- [ ] c #urgent\n- [ ] u #urgent\n\n### High\n- [ ] h1 #high\n\n### Normal\n\n### Low\n- [ ] a #low\n\n- [ ] d #low\n    its note\n- [ ] e #low\n\n- [ ] f #low\n\n### Parked\n\n---\n### Done\n- [x] b #low\n- [x] g\n- [x] h\n\n## Notes\n')"
}

# Same input and expected text as sweep.rs golden_rules_group_rows_inside_a_lane.
@test "a save keeps the rules that group a lane" {
  printf '%s' $'## Focus\n### Low\n- [ ] a #low\n---\n\n---\n- [ ] b #low\n\n---\n\n- [ ] c #low\n---\n- [x] d #low\n---\n- [ ] e #low\n---\n### High\n- [ ] h #high\n\n---\n### Done\n\n## Notes\n' > "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  run sed 's/ #c1104//' "$NOTE"
  assert_output "$(printf '%s' $'## Focus\n### Urgent\n\n### High\n- [ ] h #high\n\n### Normal\n\n### Low\n- [ ] a #low\n---\n- [ ] b #low\n---\n- [ ] c #low\n---\n- [ ] e #low\n\n### Parked\n\n---\n### Done\n- [x] d #low\n\n## Notes\n')"
}

# Same input and expected text as sweep.rs golden_in_progress_rows_sort_to_the_bottom_of_their_group.
@test "a save sorts in-progress rows to the bottom of their group" {
  printf '%s' $'## Focus\n### Urgent\n- [/] p1 #urgent\n    - [ ] p1 child\n- [ ] a #urgent\n- [/] p2 #urgent\n- [ ] b #urgent\n---\n- [/] p3 #urgent\n- [ ] c #urgent\n\n- [/] p4 #urgent\n### Low\n- [ ] l #low\n    - [/] started child\n- [ ] m #low\n\n---\n### Done\n\n## Notes\n' > "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  run sed 's/ #c1104//' "$NOTE"
  assert_output "$(printf '%s' $'## Focus\n### Urgent\n- [ ] a #urgent\n- [ ] b #urgent\n- [/] p1 #urgent\n    - [ ] p1 child\n- [/] p2 #urgent\n---\n- [ ] c #urgent\n- [/] p3 #urgent\n\n- [/] p4 #urgent\n\n### High\n\n### Normal\n\n### Low\n- [ ] l #low\n    - [/] started child\n- [ ] m #low\n\n### Parked\n\n---\n### Done\n\n## Notes\n')"
}

# Same input and expected text as sweep.rs golden_subsections_stay_in_their_lane.
@test "a save keeps a #### subsection in its lane" {
  printf '%s' $'## Focus\n#### loose\n### High\n- [ ] h0 #high\n#### A\n- [/] a1 #high\n- [ ] a2\n- [ ] a3 #low\n#### B\n- [ ] b1 #high\n    its note\n\n#### C\n### Low\n- [ ] l #low\n---\n### Done\n\n## Notes\n' > "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  run sed 's/ #c1104//' "$NOTE"
  assert_output "$(printf '%s' $'## Focus\n#### loose\n\n### Urgent\n\n### High\n- [ ] h0 #high\n#### A\n- [ ] a2 #high\n- [/] a1 #high\n#### B\n- [ ] b1 #high\n    its note\n\n#### C\n\n### Normal\n\n### Low\n- [ ] a3 #low\n- [ ] l #low\n\n### Parked\n\n---\n### Done\n\n## Notes\n')"
}

# Same input and expected text as sweep.rs golden_parked_rows_file_under_parked.
@test "a save files a #parked row under Parked, keeping its priority" {
  printf '%s' $'## Focus\n### Urgent\n- [ ] call bob #urgent #parked\n    after the launch\n- [ ] fire #urgent\n### Parked\n- [ ] typed here\n- [ ] unparked #high\n- [x] closed #parked #low\n\n## Notes\n' > "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  run sed 's/ #c1104//' "$NOTE"
  assert_output "$(printf '%s' $'## Focus\n### Urgent\n- [ ] fire #urgent\n\n### High\n- [ ] unparked #high\n\n### Normal\n\n### Low\n\n### Parked\n- [ ] call bob #urgent #parked\n    after the launch\n- [ ] typed here #parked\n\n---\n### Done\n- [x] closed #parked #low\n\n## Notes\n')"
}

@test "an indented --- is a row's note, no rule" {
  printf '%s' $'## Focus\n### Low\n- [ ] a #low\n    ---\n    more\n- [ ] b #low\n### Done\n\n## Notes\n' > "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  run sed 's/ #c1104//' "$NOTE"
  assert_output "$(printf '%s' $'## Focus\n### Urgent\n\n### High\n\n### Normal\n\n### Low\n- [ ] a #low\n    ---\n    more\n- [ ] b #low\n\n### Parked\n\n---\n### Done\n\n## Notes\n')"
}

# Same input and expected files as focus_sweep.rs golden_indented_scaffold_is_a_rows_note_like_the_nvim_buffer_sweep.
@test "a save keeps an indented --- and ### heading as a row's note" {
  cp "$REPO_ROOT/.local/src/notes-cli/tests/fixtures/focus-sweep/indented-scaffold.in.md" "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  run sed 's/ #c1104//' "$NOTE"
  assert_output "$(cat "$REPO_ROOT/.local/src/notes-cli/tests/fixtures/focus-sweep/indented-scaffold.out.md")"
}

@test "a note with an empty Focus opens on the bare lanes" {
  printf '## Focus\n- [ ] \n\n## Notes\n' > "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  run cat "$NOTE"
  assert_output "$(printf '## Focus\n### Urgent\n\n### High\n\n### Normal\n\n### Low\n\n### Parked\n\n---\n### Done\n\n## Notes\n')"
}

@test "a save stops at the rollup, whose rows are mirrored and not this note's" {
  printf '%s' $'## Focus\nloose\n<!-- rollup:start -->\n### bnb\n- [ ] row\nraw text\n\n## Refs\n' > "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  # No sed over the whole note: the mirrored row must come back without this note's created tag.
  run sed '/rollup:start/,$!s/ #c1104//' "$NOTE"
  assert_output "$(printf '%s' $'## Focus\n### Urgent\n\n### High\n\n### Normal\n\n### Low\n- [ ] loose #low\n\n### Parked\n\n---\n### Done\n\n<!-- rollup:start -->\n### bnb\n- [ ] row\nraw text\n\n## Refs\n')"
}

# Same input and expected text as focus_sweep.rs golden_tag_grammar_matches_the_nvim_buffer_sweep.
# md::tag_span reads `#high-priority` as one tag that is no priority; a `%f[%W]` match read it
# as `#high`, filed the row by it and cut `#high` out of the tag, leaving `-priority` behind.
@test "a save reads a priority tag by the CLI's tag grammar" {
  printf '%s' $'## Focus\n- [ ] a #high-priority #low\n- [ ] b #size/m #high-priority\n- [ ] c foo#urgent\n- [ ] d `#urgent` #HIGH.\n\n## Notes\n' > "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  run sed 's/ #c1104//' "$NOTE"
  assert_output "$(printf '%s' $'## Focus\n### Urgent\n\n### High\n- [ ] d `#urgent` #HIGH.\n\n### Normal\n\n### Low\n- [ ] a #high-priority #low\n- [ ] b #size/m #high-priority #low\n- [ ] c foo#urgent #low\n\n### Parked\n\n---\n### Done\n\n## Notes\n')"
}

@test "the priority cycle leaves a longer tag that starts with a level alone" {
  printf '%s' $'## Focus\n### Urgent\n\n### High\n- [ ] row #size/m #high-priority #c1104 #high\n\n### Normal\n\n### Low\n\n---\n### Done\n' > "$NOTE"
  run save_run 5 0 'vim.api.nvim_feedkeys(vim.api.nvim_replace_termcodes("<leader>tP", true, false, true), "x", false)'
  assert_success
  buf
  local row="${BUF[0]%% *}"
  assert_equal "${BUF[$row]}" "- [ ] row #size/m #high-priority #c1104 #urgent"
}

@test "a doc that is no daily note keeps the prose under its Focus heading" {
  NOTE="$BATS_TEST_TMPDIR/plan.md"
  printf '## Focus\nThis quarter is about reliability.\n- one theme\n' > "$NOTE"
  run save_run 1 0 'vim.cmd "silent write"'
  assert_success
  run cat "$NOTE"
  assert_output "$(printf '## Focus\nThis quarter is about reliability.\n- one theme\n')"
}
