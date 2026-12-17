#!/usr/bin/env bats
# notes.nvim stale-today guard: a daily opened as today and left open past midnight moves to
# today's daily on FocusGained or BufEnter when unmodified, and raises an ERROR when modified;
# any past daily carries a winbar marker. Drives require('notes').setup() in a real headless
# nvim with os.date stubbed; a `notes` stub that always fails puts the daily dir on the
# ~/.notes fallback under a temp HOME, where the next day's daily is made up front. The live
# hub nvim is never touched.
#
# Skips where nvim is absent; the test image pins it (tests/Dockerfile, NVIM_VERSION).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  command -v nvim >/dev/null || skip "nvim not installed"
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  PLUGIN="$REPO_ROOT/.config/nvim/local-plugins/notes.nvim"
  export HOME="$BATS_TEST_TMPDIR/home"
  DAILY="$HOME/.notes/journal/daily"
  mkdir -p "$DAILY" "$BATS_TEST_TMPDIR/bin"
  printf '# 12-07\n' > "$DAILY/2026-12-07.md"
  printf '# 12-05\n' > "$DAILY/2026-12-05.md"
  printf '# 12-08\n' > "$DAILY/2026-12-08.md"
  printf '#!/bin/sh\nexit 1\n' > "$BATS_TEST_TMPDIR/bin/notes"
  chmod +x "$BATS_TEST_TMPDIR/bin/notes"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"

  # The clock starts at 2026-12-07 23:50; `tick()` moves it an hour, past midnight.
  # `flush()` runs every callback scheduled so far (vim.schedule is FIFO). `report()` prints
  # the current buffer, its winbar and each notify as LEVEL:message.
  PRELUDE="$BATS_TEST_TMPDIR/prelude.lua"
  cat > "$PRELUDE" <<EOF
local real_date = os.date
local now = os.time({ year = 2026, month = 12, day = 7, hour = 23, min = 50 })
os.date = function(fmt, t) return real_date(fmt, t or now) end
function tick() now = now + 3600 end
local seen = {}
vim.notify = function(msg, level) table.insert(seen, level .. ":" .. msg) end
function flush()
  local done = false
  vim.schedule(function() done = true end)
  vim.wait(5000, function() return done end)
end
function report()
  io.stdout:write("buf=" .. vim.fn.expand("%:t") .. "\n")
  io.stdout:write("winbar=" .. vim.wo.winbar .. "\n")
  for _, n in ipairs(seen) do io.stdout:write("notify=" .. n .. "\n") end
end
DAILY = "$DAILY/"
require("notes").setup()
EOF
}

# Run the given Lua after the prelude, then report().
day() {
  printf '%s\nreport()\n' "$1" > "$BATS_TEST_TMPDIR/body.lua"
  nvim --headless -u NONE -i NONE --cmd "set rtp^=$PLUGIN" \
    -c "luafile $PRELUDE" -c "luafile $BATS_TEST_TMPDIR/body.lua" -c 'qa!' 2>/dev/null
}

@test "today's daily left open past midnight moves to the new day on FocusGained" {
  run day "vim.cmd.edit(DAILY .. '2026-12-07.md'); tick(); vim.cmd('doautocmd FocusGained'); flush()"
  assert_success
  assert_line 'buf=2026-12-08.md'
  assert_line 'winbar='
  assert_line 'notify=3:Day turned: left 2026-12-07, now on 2026-12-08'
}

@test "the same move happens on BufEnter, coming back from another buffer" {
  run day "vim.cmd.edit(DAILY .. '2026-12-07.md'); vim.cmd.enew(); tick()
           vim.cmd.buffer(vim.fn.bufnr(DAILY .. '2026-12-07.md')); flush()"
  assert_success
  assert_line 'buf=2026-12-08.md'
}

@test "a modified stale daily is not swapped: ERROR notify and the past-day winbar" {
  run day "vim.cmd.edit(DAILY .. '2026-12-07.md'); vim.api.nvim_buf_set_lines(0, 0, 0, false, { 'x' })
           tick(); vim.cmd('doautocmd FocusGained'); flush(); vim.cmd('doautocmd FocusGained'); flush()"
  assert_success
  assert_line 'buf=2026-12-07.md'
  assert_line --partial 'PAST DAY 2026-12-07 (today 2026-12-08)'
  assert_line --partial 'notify=4:This is 2026-12-07, a past day (today is 2026-12-08)'
  assert_equal "$(grep -c '^notify=' <<<"$output")" 1
  refute_line --partial 'Day turned'
}

@test "when today's daily cannot be made, the stale one stays, marked, with one ERROR" {
  rm "$DAILY/2026-12-08.md"
  run day "vim.cmd.edit(DAILY .. '2026-12-07.md'); tick(); vim.cmd('doautocmd FocusGained'); flush()
           vim.cmd('doautocmd FocusGained'); flush()"
  assert_success
  assert_line 'buf=2026-12-07.md'
  assert_line --partial 'PAST DAY 2026-12-07 (today 2026-12-08)'
  assert_line --partial 'could not be created'
  assert_equal "$(grep -c '^notify=' <<<"$output")" 1
}

@test "a past daily opened on purpose is marked, never swapped" {
  run day "tick(); vim.cmd.edit(DAILY .. '2026-12-05.md'); vim.cmd('doautocmd FocusGained'); flush()"
  assert_success
  assert_line 'buf=2026-12-05.md'
  assert_line --partial 'PAST DAY 2026-12-05 (today 2026-12-08)'
  refute_line --partial 'notify='
}

@test "after the move, going back to the old daily keeps it there with the marker" {
  run day "vim.cmd.edit(DAILY .. '2026-12-07.md'); tick(); vim.cmd('doautocmd FocusGained'); flush()
           vim.cmd.buffer(vim.fn.bufnr(DAILY .. '2026-12-07.md')); flush()"
  assert_success
  assert_line 'buf=2026-12-07.md'
  assert_line --partial 'PAST DAY 2026-12-07 (today 2026-12-08)'
}

@test "a date-named file outside the daily dir is left alone" {
  mkdir -p "$HOME/elsewhere"
  printf 'x\n' > "$HOME/elsewhere/2026-12-07.md"
  run day "vim.cmd.edit('$HOME/elsewhere/2026-12-07.md'); tick(); vim.cmd('doautocmd FocusGained'); flush()"
  assert_success
  assert_line 'buf=2026-12-07.md'
  assert_line 'winbar='
}
