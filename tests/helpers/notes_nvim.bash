# shellcheck shell=bash
# lua_run <chunk>: run a Lua chunk in a headless nvim with notes.nvim on the runtimepath; it prints with io.stdout:write.
PLUGIN="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/.config/nvim/local-plugins/notes.nvim"
lua_run() {
  printf '%s\n' "$1" > "$BATS_TEST_TMPDIR/t.lua"
  nvim --headless -u NONE -i NONE --cmd "set rtp^=$PLUGIN" \
    -c "luafile $BATS_TEST_TMPDIR/t.lua" -c 'qa!' 2>&1
}
