-- notes.nvim — the user's `~/.notes` integration, extracted from the config into
-- a proper plugin. Shells out to the profile-aware `notes` Rust CLI (source at
-- ~/.dotfiles/.local/src/notes-cli) and degrades gracefully when harpoon / neo-tree
-- / snacks aren't loaded (every dep is `require`d lazily behind a pcall/executable
-- guard). `M.setup()` (called from the lazy spec) registers the autocmds, keymaps,
-- and the two `_G.open_*_in_neotree` globals that harpoon.lua binds.
--
-- The tag finder lives in `notes.tags` (require("notes.tags")).

local M = {}

-- ============================================
-- Shared helpers
-- ============================================

local function is_in_notes_dir()
  local cwd = vim.fn.getcwd()
  local notes_dir = vim.fn.expand("~/.notes")
  return cwd:find(notes_dir, 1, true) == 1
end

-- Resolve a profile-aware notes path via the `notes` CLI, falling back to the
-- personal-vault layout when the binary isn't on PATH. This keeps editor nav
-- (daily note, refs) pointed at whichever profile this machine uses — e.g. on
-- the acme-playground box it resolves into employment/jobs/AcmeCorp/.
local function notes_path(target, fallback)
  if vim.fn.executable("notes") == 1 then
    local out = vim.fn.system({ "notes", "path", target })
    if vim.v.shell_error == 0 then
      out = vim.trim(out)
      if out ~= "" then return out end
    end
  end
  return fallback
end

local function get_journal_path(date_str)
  return vim.fn.expand("~/.notes/journal/daily/" .. date_str .. ".md")
end

local function get_today_journal()
  return notes_path("daily", get_journal_path(os.date("%Y-%m-%d")))
end

local function get_today_refs_dir()
  return notes_path("refs-today", vim.fn.expand("~/.notes/journal/refs/" .. os.date("%Y-%m-%d")))
end

local function file_exists(path)
  local stat = vim.uv.fs_stat(path)
  return stat ~= nil
end

local function read_file(path)
  local file = io.open(path, "r")
  if not file then return nil end
  local content = file:read("*all")
  file:close()
  return content
end

local function write_file(path, content)
  local file = io.open(path, "w")
  if not file then return false end
  file:write(content)
  file:close()
  return true
end

local function create_daily_journal()
  local journal_path = get_today_journal()
  if file_exists(journal_path) then return end
  -- `notes today` is profile-aware (creates the note in the active profile's
  -- daily dir + links refs/backlogs).
  if vim.fn.executable("notes") == 1 then
    vim.fn.system({ "notes", "today" })
  else
    vim.notify("notes CLI is not built here; run notes-bootstrap --build-only", vim.log.levels.ERROR)
  end
end

local function ensure_today_refs_dir()
  local refs_dir = get_today_refs_dir()
  if file_exists(refs_dir) then return end
  vim.fn.mkdir(refs_dir, "p")
end

local function get_today_refs_anchor()
  return get_today_refs_dir() .. "/_index.md"
end

local function ensure_today_refs_anchor()
  ensure_today_refs_dir()

  local anchor = get_today_refs_anchor()
  if file_exists(anchor) then return anchor end

  local lines = {
    "---",
    "id: \"" .. os.date("%Y-%m-%d") .. "-refs\"",
    "tags: [refs]",
    "---",
    "",
    "# Refs " .. os.date("%Y-%m-%d"),
    "",
  }

  write_file(anchor, table.concat(lines, "\n"))
  return anchor
end


-- Profile-aware, like every other nav target. This alone was hardcoded to the personal
-- vault's layout with no profile lookup at all, so opening projects from a note in any
-- other org silently landed you in personal's — the editor equivalent of "where did my
-- projects go". It could not ask before: `notes path` had no `projects` target until it
-- gained one so lab-roots.sh could stop restating the same paths.
local function get_projects_dir()
  return notes_path("projects", vim.fn.expand("~/.notes/lab/projects/current"))
end

-- The projects front door. ONE file, the same one tmux Prefix+H opens in the hub editor and the same one
-- `notes` reads the `## Current` lane out of (notes-cli config.rs derives it as
-- `<projects-dir>/../index.md`).
--
-- This used to point at `current/_index.md` and SCAFFOLD it when absent, which is how
-- there came to be two "projects index" files saying different things: index.md was
-- being maintained while _index.md sat unchanged for months documenting a `dev/projects/`
-- layout that no longer existed — and deleting it just made this function write it back.
local function get_projects_anchor()
  -- Derived from the resolved projects dir, the same way notes-cli does it
  -- (`<projects-dir>/../index.md`), so it follows the org rather than naming one.
  local dir = get_projects_dir()
  local parent = vim.fn.fnamemodify(dir, ":h")
  if parent ~= "" and parent ~= dir then
    return parent .. "/index.md"
  end
  return vim.fn.expand("~/.notes/lab/projects/index.md")
end

-- Reveal target. Never creates anything: the index is owned by the vault and by
-- lab-sync, and an editor plugin quietly minting a second one is the bug above.
local function ensure_projects_anchor()
  local anchor = get_projects_anchor()
  if file_exists(anchor) then return anchor end
  return get_projects_dir()
end

-- Lab is the parent of the projects dir's parent (`<lab>/projects/index.md`), so it
-- follows the resolved org the same way the anchor does.
local function is_in_lab()
  local lab_root = vim.fn.fnamemodify(get_projects_anchor(), ":h:h")
  local cwd = vim.fn.getcwd()
  return cwd == lab_root or cwd:find(lab_root .. "/", 1, true) == 1
end

-- Lab's stage roster for notes.harpoon, or {} when the CLI cannot answer (the list
-- then keeps only the index pin plus the user's own items).
local function project_stats()
  if vim.fn.executable("notes") ~= 1 then return {} end
  local lines = vim.fn.systemlist({ "notes", "projects", "--stats" })
  if vim.v.shell_error ~= 0 then return {} end
  return lines
end

-- Rebuild the cwd's harpoon list. In lab: the projects index, then every beta and alpha
-- project sheet, then whatever the user added (order in notes.harpoon.lab_slots).
-- Everywhere else in ~/.notes (the hub): today's daily, the projects index, then the user's
-- pins in their order; a new day only swaps the daily (notes.harpoon.hub_slots).
local function sync_notes_harpoon_slots()
  if not is_in_notes_dir() then return end

  vim.defer_fn(function()
    create_daily_journal()
    ensure_today_refs_dir()

    local ok, harpoon = pcall(require, "harpoon")
    if not ok then return end

    local list = harpoon:list()
    local items = {}
    for i = 1, list:length() do
      if list.items[i] then table.insert(items, list.items[i]) end
    end

    local slots
    if is_in_lab() then
      local index = get_projects_anchor()
      slots = require("notes.harpoon").lab_slots(items, project_stats(), {
        index = index,
        lab_root = vim.fn.fnamemodify(index, ":h:h"),
        daily_dir = vim.fn.fnamemodify(get_today_journal(), ":h") .. "/",
      })
    else
      slots = require("notes.harpoon").hub_slots(items, {
        daily = get_today_journal(),
        index = get_projects_anchor(),
      })
    end

    list:clear()
    for _, item in ipairs(slots) do
      list:add(item)
    end
  end, 100)
end

-- ============================================
-- Link current buffer to daily note
-- Adds a [[wiki link]] to today's journal and jumps there
-- ============================================
local function link_to_daily()
  local current_file = vim.fn.expand("%:p")
  local notes_dir = vim.fn.expand("~/.notes")

  -- Create relative link if in notes dir, otherwise use filename
  local link_text
  if current_file:find(notes_dir, 1, true) then
    link_text = current_file:sub(#notes_dir + 2):gsub("%.md$", "")
  else
    link_text = vim.fn.expand("%:t:r") -- filename without extension
  end

  -- Ensure journal exists
  create_daily_journal()

  local journal_path = get_today_journal()
  local content = read_file(journal_path) or ""

  -- Append link under ## Notes section
  local link_line = "- [[" .. link_text .. "]]"
  local new_content = content:gsub("(## Notes\n)", "%1" .. link_line .. "\n")

  write_file(journal_path, new_content)

  -- Open the daily directly: slot 1 is the projects index when in lab.
  vim.cmd.edit(vim.fn.fnameescape(journal_path))

  vim.notify("Linked: " .. link_text, vim.log.levels.INFO)
end

-- ============================================
-- Quick-create note menu (<leader>nn)
-- Floating picker over the profile-aware `notes` CLI — meetings, zettels,
-- daily, inbox captures, backlogs. The CLI owns every template (source of
-- truth); this is just a front door that opens whatever it creates.
-- ============================================

-- Run a `notes` subcommand that prints the created/target file path on stdout
-- (logs go to stderr) and open that file. Notifies on failure.
local function notes_run_open(args)
  local cmd = { "notes" }
  vim.list_extend(cmd, args)
  local out = vim.trim(vim.fn.system(cmd))
  if vim.v.shell_error ~= 0 or out == "" then
    vim.notify("notes " .. table.concat(args, " ") .. " failed:\n" .. out, vim.log.levels.ERROR)
    return
  end
  vim.cmd("edit " .. vim.fn.fnameescape(out))
end

-- Prompt for free text, then run `notes <args...> <text>` and open the result.
local function notes_create_titled(prompt, args)
  vim.ui.input({ prompt = prompt }, function(input)
    if not input or vim.trim(input) == "" then return end
    local full = vim.deepcopy(args)
    table.insert(full, input)
    notes_run_open(full)
  end)
end

local function new_note_menu()
  if vim.fn.executable("notes") ~= 1 then
    vim.notify("`notes` CLI not found on PATH (build ~/.dotfiles/.local/src/notes-cli)", vim.log.levels.ERROR)
    return
  end

  local items = {
    { label = "🤝 Meeting log", action = function() notes_create_titled("Meeting title: ", { "meeting", "new" }) end },
    { label = "🗓️  Daily note", action = function()
      create_daily_journal()
      vim.cmd("edit " .. vim.fn.fnameescape(get_today_journal()))
    end },
    { label = "🧠 Zettel / permanent", action = function() notes_create_titled("Zettel title: ", { "zettel", "new" }) end },
    { label = "📥 Inbox capture", action = function()
      vim.ui.input({ prompt = "Capture: " }, function(input)
        if not input or vim.trim(input) == "" then return end
        local out = vim.trim(vim.fn.system({ "notes", "inbox", "add", input }))
        if vim.v.shell_error ~= 0 then
          vim.notify("notes inbox add failed:\n" .. out, vim.log.levels.ERROR)
        else
          vim.notify("Captured to inbox", vim.log.levels.INFO)
        end
      end)
    end },
    { label = "🎯 Backlog", action = function() notes_run_open({ "backlog" }) end },
    { label = "↪️  Carryover backlog", action = function() notes_run_open({ "backlog", "carryover" }) end },
  }

  vim.ui.select(items, {
    prompt = "New note",
    format_item = function(item) return item.label end,
  }, function(choice)
    if choice then choice.action() end
  end)
end

-- ============================================
-- Stale-today guard
-- ============================================
-- The hub nvim lives for days, so a buffer opened as today's daily is a past day after
-- midnight, and nothing said so (2026-12-08: a whole day of edits went into 12-07). The day
-- is resolved at the event (FocusGained, BufEnter), never by a pinned path.

-- The date of a daily note, or nil for any other file. The name check runs first because
-- BufEnter fires on every buffer switch; the profile's daily dir is stable per session.
local daily_dir
local function daily_date(file)
  local date = vim.fn.fnamemodify(file, ":t"):match("^(%d%d%d%d%-%d%d%-%d%d)%.md$")
  if not date then return nil end
  -- Resolved on both sides, so a symlinked ~/.notes still matches.
  daily_dir = daily_dir or vim.fn.resolve(vim.fn.fnamemodify(get_today_journal(), ":h"))
  if vim.fn.resolve(vim.fn.fnamemodify(file, ":p:h")) ~= daily_dir then return nil end
  return date
end

-- A past daily in the current window gets a winbar marker, so one opened on purpose is
-- still obvious; when the window shows anything else, its own winbar comes back.
local function mark_past_day(date, today)
  local win = vim.api.nvim_get_current_win()
  if date and date < today then
    if not vim.w[win].notes_past_day then vim.w[win].notes_prev_winbar = vim.wo[win].winbar end
    vim.wo[win].winbar = ("%%#ErrorMsg# PAST DAY %s (today %s) "):format(date, today)
    vim.w[win].notes_past_day = true
  elseif vim.w[win].notes_past_day then
    vim.wo[win].winbar = vim.w[win].notes_prev_winbar or ""
    vim.w[win].notes_past_day = nil
    vim.w[win].notes_prev_winbar = nil
  end
end

-- A daily that was today when opened and is not any more: swap it for today's daily when it
-- is unmodified (the swap's BufEnter re-pins harpoon slot 1), raise an ERROR once when it is
-- not; the winbar marker stays. The flag goes with the swap, so going back to the old day
-- stays there, and a past daily opened on purpose never had it.
local function check_day_turn()
  local buf = vim.api.nvim_get_current_buf()
  local date = daily_date(vim.api.nvim_buf_get_name(buf))
  local today = os.date("%Y-%m-%d")
  if date == today then vim.b[buf].notes_opened_as_today = today end
  mark_past_day(date, today)
  if not date or date == today or not vim.b[buf].notes_opened_as_today then return end
  if vim.bo[buf].modified then
    if vim.b[buf].notes_past_warned == today then return end
    vim.b[buf].notes_past_warned = today
    vim.notify(("This is %s, a past day (today is %s): save it, then open today's daily"):format(date, today),
      vim.log.levels.ERROR)
    return
  end
  vim.schedule(function()
    if vim.api.nvim_get_current_buf() ~= buf or vim.bo[buf].modified then return end
    vim.b[buf].notes_opened_as_today = nil
    create_daily_journal()
    local target = get_today_journal()
    if not file_exists(target) then
      vim.notify(("This is %s, a past day, and today's daily %s could not be created"):format(date, target),
        vim.log.levels.ERROR)
      return
    end
    vim.cmd("edit " .. vim.fn.fnameescape(target))
    vim.notify(("Day turned: left %s, now on %s"):format(date, today), vim.log.levels.WARN)
  end)
end

-- ============================================
-- Setup: register autocmds, globals, and keymaps. Called from the lazy spec.
-- ============================================
function M.setup()
  local augroup = vim.api.nvim_create_augroup
  local autocmd = vim.api.nvim_create_autocmd

  -- Daily Journal Harpoon Integration — pins today's note when in ~/.notes.
  local journal_harpoon_group = augroup("journal_harpoon", { clear = true })

  autocmd("DirChanged", {
    desc = "Sync notes harpoon slots in notes directory",
    group = journal_harpoon_group,
    callback = sync_notes_harpoon_slots,
  })

  autocmd("VimEnter", {
    desc = "Sync notes harpoon slots if starting in notes",
    group = journal_harpoon_group,
    callback = sync_notes_harpoon_slots,
  })

  -- The hub nvim lives for days, so VimEnter alone leaves yesterday's daily pinned. Prefix+C-n
  -- (`tmx root hub`) and the stale-today guard (check_day_turn) `:e` today's daily; entering that
  -- file is the day-turn event, so slot 1 swaps to today's daily there rather than on a timer.
  -- Lab keeps its own list and is left alone.
  autocmd("BufEnter", {
    desc = "Re-pin the hub harpoon list on entering today's daily",
    group = journal_harpoon_group,
    callback = function(args)
      -- Cheap checks first: this fires on every buffer switch in every nvim, and the
      -- get_today_journal/is_in_lab lookups each spawn the notes CLI.
      if not is_in_notes_dir() then return end
      if vim.fn.fnamemodify(args.file, ":t") ~= os.date("%Y-%m-%d") .. ".md" then return end
      if is_in_lab() then return end
      if vim.fn.fnamemodify(args.file, ":p") ~= get_today_journal() then return end
      sync_notes_harpoon_slots()
    end,
  })

  autocmd({ "BufEnter", "FocusGained" }, {
    desc = "Move a daily left open past midnight to today's, or mark it as a past day",
    group = augroup("notes_day_turn", { clear = true }),
    callback = check_day_turn,
  })

  -- Neo-tree reveal globals (bound to <C-n>/<C-p> in plugins/harpoon.lua).
  _G.open_today_refs_in_neotree = function()
    local anchor = ensure_today_refs_anchor()
    vim.api.nvim_command(
      "Neotree show current reveal_force_cwd reveal_file=" .. vim.fn.fnameescape(anchor)
    )
  end

  _G.open_dev_projects_in_neotree = function()
    local anchor = ensure_projects_anchor()
    vim.api.nvim_command(
      "Neotree show current reveal_force_cwd reveal_file=" .. vim.fn.fnameescape(anchor)
    )
  end

  -- <leader>n* notes keymaps
  vim.keymap.set("n", "<leader>nl", link_to_daily, { desc = "Link to daily note" })
  vim.keymap.set("n", "<leader>nn", new_note_menu, { desc = "New note (notes menu)" })
  vim.keymap.set("n", "<leader>nt", function()
    require("notes.tags").pick()
  end, { desc = "Find notes by tag" })
  vim.keymap.set("n", "<leader>nk", function()
    require("notes.find").pick()
  end, { desc = "Find knowledge: ranked search over notes (tmux Prefix+k)" })
  vim.keymap.set("n", "<leader>np", function()
    require("notes.cockpit").open_projects()
  end, { desc = "Projects popup (tmux Prefix+p)" })
  -- Task cockpit — reachable as <leader>nc (notes group) and <leader>tc (tasks
  -- group; one-handed). Both open the same global cross-profile cockpit.
  local open_cockpit = function()
    require("notes.cockpit").open()
  end
  vim.keymap.set("n", "<leader>nc", open_cockpit, { desc = "Task cockpit (all profiles + projects)" })
  vim.keymap.set("n", "<leader>tc", open_cockpit, { desc = "Task cockpit (all profiles + projects)" })

  -- Make `gf` follow [[wikilinks]] under ~/.notes. The `notes` CLI writes links
  -- relative to the ACTIVE PROFILE ROOT: a personal note links vault-root-relative
  -- (e.g. [[journal/backlogs/fun]] → ~/.notes/journal/backlogs/fun.md), but a work
  -- note links relative to its profile root (e.g. [[backlogs/scheduled]] →
  -- employment/jobs/AcmeCorp/backlogs/scheduled.md). So add BOTH the profile
  -- root and ~/.notes to 'path' — otherwise a corporate profile's links are
  -- unresolvable because ~/.notes/backlogs/scheduled.md does not exist. No
  -- wikilink plugin — vanilla gf does the work via 'path' + 'suffixesadd'.
  -- The active profile root is stable per session, so resolve it once and cache.
  local profile_root
  autocmd({ "BufRead", "BufNewFile" }, {
    group = augroup("notes_gf_wikilinks", { clear = true }),
    pattern = "*.md",
    callback = function(args)
      local notes_dir = vim.fn.expand("~/.notes")
      local fname = vim.fn.fnamemodify(args.file, ":p")
      if fname:sub(1, #notes_dir) == notes_dir then
        vim.opt_local.suffixesadd:prepend(".md")
        vim.opt_local.path:append(notes_dir)
        if profile_root == nil then
          profile_root = notes_path("root", "")
        end
        -- Prepend so profile-relative links win; skip when it equals ~/.notes
        -- (the personal profile, where the two conventions coincide).
        if profile_root ~= "" and profile_root ~= notes_dir then
          vim.opt_local.path:prepend(profile_root)
        end
        -- The lookup above only works for a link with no space and no `|alias`; this gf
        -- takes the whole [[target]] and falls back to the builtin off a link.
        vim.keymap.set("n", "gf", require("notes.wikilink").follow, {
          buffer = args.buf,
          desc = "Follow [[wikilink]] or file under cursor",
        })
      end
    end,
  })

  -- If config loaded after VimEnter (lazy timing), sync once now — the function
  -- self-guards on is_in_notes_dir() and defers, so this is a no-op elsewhere.
  sync_notes_harpoon_slots()
end

-- Rebuild the notes harpoon slots for the cwd; a no-op outside ~/.notes. plugins/harpoon.lua's
-- clear calls it, so a clear keeps the daily and the index (lab: the index and stage sheets).
M.sync_harpoon = sync_notes_harpoon_slots

-- Expose the neo-tree reveal helpers on the module too (in addition to the `_G`
-- shims), so callers can migrate to require("notes").open_today_refs() over time.
M.open_today_refs = function()
  if _G.open_today_refs_in_neotree then _G.open_today_refs_in_neotree() end
end
M.open_dev_projects = function()
  if _G.open_dev_projects_in_neotree then _G.open_dev_projects_in_neotree() end
end

return M
