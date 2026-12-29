#!/usr/bin/env bats
# notes.nvim `notes.tag_source`: the dropdown of known tags on `#`. These run the real module in
# a headless nvim with a stub `notes` on PATH; the menu itself needs a real editor.
#
# Skips where nvim is absent; the test image pins it (tests/Dockerfile, NVIM_VERSION).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/notes_nvim'
  command -v nvim >/dev/null || skip "nvim not installed"
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat > "$BATS_TEST_TMPDIR/bin/notes" <<'STUB'
#!/bin/sh
case "$1 $2 $3" in
  "tags --kind task")  printf 'high\t40\nsize/s\t9\nsize/m\t7\nv0.5.0\t2\n' ;;
  "tags --kind topic") printf 'software\t77\nai\t5\n' ;;
  "projects --stats ") printf 'personal\ttrader\tbeta\tv0.1.3\t4\t0\t0\t0\t0\t1\t/t.md\nbnb\tDodginBalls\talpha\tv0.1.0\t12\t0\t1\t2\t0\t3\t/s.md\n' ;;
  *) exit 2 ;;
esac
STUB
  chmod +x "$BATS_TEST_TMPDIR/bin/notes"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

# The labels the source offers for the buffer `lines`, cursor at the end of the last one.
LABELS='
local src = require("notes.tag_source").new()
local function labels(lines)
  vim.api.nvim_buf_set_lines(0, 0, -1, false, lines)
  local line = lines[#lines]
  local got
  src:get_completions({ bufnr = 0, line = line, cursor = { #lines, #line } }, function(r) got = r end)
  vim.wait(2000, function() return got ~= nil end, 5)
  local out = {}
  for _, i in ipairs(got.items) do out[#out + 1] = i.label end
  return table.concat(out, " ")
end
'

@test "a task row offers task tags first, in the CLI's order, then projects, then topics" {
  run lua_run "$LABELS"'io.stdout:write(labels({ "- [ ] ship it #" }))'
  assert_output '#high #size/s #size/m #v0.5.0 #p:dodginballs #p:trader #software #ai'
}

@test "#p: offers projects only, filtered on the name, replacing from the hash" {
  run lua_run "$LABELS"'
local s = require("notes.tag_source")
io.stdout:write(labels({ "- [ ] x #p:" }), "|", labels({ "- [ ] x #p:d" }), "|")
local ctx = s.context("- [ ] x #p:d", false)
local out = s.items(ctx, { { tag = "high", count = 1 }, { tag = "p:dodginballs", count = 2 } }, 0, 12)
io.stdout:write(#out, " ", out[1].filterText, " ", out[1].textEdit.newText, " ",
  out[1].textEdit.range.start.character, "-", out[1].textEdit.range["end"].character)'
  assert_output '#p:dodginballs #p:trader|#p:dodginballs #p:trader|1 dodginballs #p:dodginballs 8-12'
}

@test "a project at a bare hash filters on its name, so #dod finds it without the p" {
  run lua_run '
local s = require("notes.tag_source")
local out = s.items(s.context("- [ ] x #dod", false), { { tag = "p:dodginballs", count = 2 } }, 0, 12)
io.stdout:write(out[1].filterText, " ", out[1].textEdit.newText)'
  assert_output 'dodginballs #p:dodginballs'
}

@test "past a slash or dot on a row the projects are not fetched" {
  run lua_run '
local s = require("notes.tag_source")
io.stdout:write(table.concat(s.context("- [ ] x #size/", false).kinds, ","), " ",
  table.concat(s.context("- [ ] x #v0.", false).kinds, ","))'
  assert_output 'task,topic task,topic'
}

@test "prose offers no projects, and a colon in any other tag offers nothing" {
  run lua_run "$LABELS"'io.stdout:write(labels({ "a thought #" }), "|[", labels({ "- [ ] x #foo:" }), "][", labels({ "- [ ] x #p:a:b" }), "]")'
  assert_output '#software #ai|[][]'
}

@test "prose offers topics only" {
  run lua_run "$LABELS"'io.stdout:write(labels({ "some thought about #" }))'
  assert_output '#software #ai'
}

@test "frontmatter tags offer topics with no hash, and only inside the fence" {
  run lua_run "$LABELS"'
io.stdout:write(labels({ "---", "tags: [" }), "|", labels({ "---", "a: b", "---", "tags: [" }))'
  assert_output 'software ai|'
}

@test "a closed frontmatter tag list offers nothing past its bracket" {
  run lua_run '
local s = require("notes.tag_source")
io.stdout:write(tostring(s.context("tags: [a, so", true) ~= nil), " ",
  tostring(s.context("tags: [a] so", true) ~= nil))'
  assert_output 'true false'
}

@test "past a slash only the tags under it remain, filtered on the part after it" {
  run lua_run '
local s = require("notes.tag_source")
local ctx = s.context("- [ ] x #size/", false)
local out = s.items(ctx, { { tag = "high", count = 1 }, { tag = "size/s", count = 2 } }, 3, 14)
io.stdout:write(#out, " ", out[1].filterText, " ", out[1].textEdit.newText, " ",
  out[1].textEdit.range.start.character, "-", out[1].textEdit.range["end"].character)'
  assert_output '1 s #size/s 8-14'
}

@test "what is not a tag offers nothing: headings, glued hashes, code spans, numbers" {
  run lua_run "$LABELS"'
for _, l in ipairs({ "## Fo", "#", "  #", "##", "a#b", "see `#x", "issue #12", "[#", "plain words" }) do
  io.stdout:write("[", labels({ l }), "]")
end'
  assert_output '[][][][][][][][][]'
}

@test "a closed code span does not hide the tag after it" {
  run lua_run "$LABELS"'io.stdout:write(labels({ "use `x` here #" }))'
  assert_output '#software #ai'
}

@test "a CLI too old for --kind offers nothing and raises no error" {
  printf '#!/bin/sh\necho "unexpected argument --kind" >&2\nexit 2\n' > "$BATS_TEST_TMPDIR/bin/notes"
  run lua_run "$LABELS"'io.stdout:write("[", labels({ "- [ ] x #" }), "]")'
  assert_output '[]'
}

@test "enabled only in markdown under ~/.notes" {
  run lua_run '
local s = require("notes.tag_source").new()
local function on(name, ft)
  vim.cmd("enew!")
  vim.api.nvim_buf_set_name(0, vim.fn.expand(name))
  vim.bo.filetype = ft
  return tostring(s:enabled())
end
io.stdout:write(on("~/.notes/a.md", "markdown"), " ", on("~/.notes-other/b.md", "markdown"), " ",
  on("~/.notes/c.lua", "lua"))'
  assert_output 'true false false'
}

# marksman indexes the whole vault and can sit on a request for seconds. blink waits for every
# sync provider, so a sync lsp froze the menu on an older token and `#size/m` accepted as `#size/s`.
@test "the lsp provider never holds up the menu in the vault, and stays sync elsewhere" {
  run lua_run '
local spec = dofile("'"$REPO_ROOT"'/.config/nvim/lua/kennethblack/plugins/blink.lua")
local async = spec[1].opts.sources.providers.lsp.async
local function on(name, ft)
  vim.cmd("enew!")
  vim.api.nvim_buf_set_name(0, vim.fn.expand(name))
  vim.bo.filetype = ft
  return tostring(async())
end
io.stdout:write(on("~/.notes/a.md", "markdown"), " ", on("/tmp/repo/README.md", "markdown"), " ",
  on("~/.notes/c.lua", "lua"))'
  assert_output 'true false false'
}

# An async lsp that returns no items emits twice, and blink then starts its buffer fallback twice;
# the dropped first run never resolves, so `#` typed after a space opened no menu at all.
@test "the lsp provider has no fallback in the vault, and falls back to buffer elsewhere" {
  run lua_run '
local spec = dofile("'"$REPO_ROOT"'/.config/nvim/lua/kennethblack/plugins/blink.lua")
local fallbacks = spec[1].opts.sources.providers.lsp.fallbacks
local function on(name, ft)
  vim.cmd("enew!")
  vim.api.nvim_buf_set_name(0, vim.fn.expand(name))
  vim.bo.filetype = ft
  return table.concat(fallbacks(), ",")
end
io.stdout:write("[", on("~/.notes/a.md", "markdown"), "] [", on("/tmp/repo/README.md", "markdown"), "]")'
  assert_output '[] [buffer]'
}
