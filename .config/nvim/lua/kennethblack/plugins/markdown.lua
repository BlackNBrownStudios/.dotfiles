-- Markdown: in-editor rendering + live browser preview.
-- See ~/.dotfiles/.local/bin/md-export for file export (pandoc HTML/PDF)
-- and the `marp-slide` skill / `marp` CLI for slide decks.
return {
  -- 1) In-editor rendering (headers, tables, code blocks) ---------------------
  {
    "MeanderingProgrammer/render-markdown.nvim",
    ft = { "markdown" }, -- only load when opening a markdown file
    config = function()
      -- Headings. A terminal grid has exactly one cell size, so no plugin can render a
      -- taller `#` -- "size" has to be faked with weight instead: a full-width tinted bar
      -- per level, a distinct accent color, and a thick border above/below H1/H2 so the
      -- top-level sections read as slabs. For real font sizes use <leader>mo (export to
      -- browser) or <leader>mp (live preview).
      local HEADING_FG = { "#7aa2f7", "#bb9af7", "#7dcfff", "#9ece6a", "#e0af68", "#f7768e" }
      -- Bar opacity falls off with depth, so H1 is loudest and H6 is barely a tint.
      local HEADING_ALPHA = { 0.32, 0.26, 0.21, 0.17, 0.13, 0.10 }
      -- tokyonight is configured `transparent = true`, so Normal has no bg to blend
      -- against -- pin the palette's night bg explicitly.
      local HEADING_BASE = "#1a1b26"
      -- Bullet glyph per nesting level; deeper levels cycle back to the first.
      local LIST_GLYPHS = { "●", "○", "◆", "◇" }

      -- Blend `hex` toward `base` (alpha 1.0 = pure `hex`), returning "#rrggbb".
      local function blend(hex, base, alpha)
        local function chan(s, i)
          return tonumber(s:sub(i, i + 1), 16)
        end
        local out = "#"
        for i = 2, 6, 2 do
          out = out .. string.format("%02x", math.floor(chan(hex, i) * alpha + chan(base, i) * (1 - alpha) + 0.5))
        end
        return out
      end

      -- render-markdown declares its own RenderMarkdown* groups with `default = true`,
      -- linked to Diff*/Visual -- which tokyonight renders almost invisibly, hence
      -- "headings look like nothing happened". A plain nvim_set_hl outranks a default
      -- link. Re-run on ColorScheme, which clears explicitly-set groups.
      local function set_heading_colors()
        for i, fg in ipairs(HEADING_FG) do
          vim.api.nvim_set_hl(0, "RenderMarkdownH" .. i, { fg = fg, bold = true })
          vim.api.nvim_set_hl(0, "RenderMarkdownH" .. i .. "Bg", { bg = blend(fg, HEADING_BASE, HEADING_ALPHA[i]) })
          -- The heading TEXT is treesitter's group, not the plugin's; match it so the
          -- level is legible from the words, not only from the bar behind them.
          vim.api.nvim_set_hl(0, "@markup.heading." .. i .. ".markdown", { fg = fg, bold = true })
        end
        -- List markers take the heading accents by nesting level (level 1 = H1 blue, 2 = H2
        -- purple, ...), so a list reads as part of the same system as the bars above it. The
        -- plugin's own RenderMarkdownBullet links to Normal, i.e. no colour at all.
        for i = 1, #LIST_GLYPHS do
          vim.api.nvim_set_hl(0, "RenderMarkdownListBullet" .. i, { fg = HEADING_FG[i] })
          vim.api.nvim_set_hl(0, "RenderMarkdownListNumber" .. i, { fg = HEADING_FG[i], bold = true })
        end
      end
      set_heading_colors()
      vim.api.nvim_create_autocmd("ColorScheme", {
        group = vim.api.nvim_create_augroup("MarkdownHeadingColors", {}),
        callback = set_heading_colors,
      })

      require("render-markdown").setup {
        file_types = { "markdown" },
        render_modes = { "n", "v", "V", "i", "c" }, -- render markdown in all modes
        heading = {
          sign = false, -- the bar carries the level; no need for a gutter glyph too
          width = "full", -- bar spans the window, not just the heading text
          left_pad = 1,
          right_pad = 1,
          border = { true, false, false, false, false, false }, -- slab rules on H1 only
        },
        code = {
          sign = false,
          style = "normal",
          width = "block",
        },
        -- `-` bullets and `1.` numbers. Checkbox items conceal their bullet and keep the
        -- `checkbox` look, so none of this reaches a task line.
        bullet = {
          icons = LIST_GLYPHS,
          highlight = function(ctx)
            local lvl = (ctx.level - 1) % #LIST_GLYPHS + 1
            local ordered = ctx.value:match "%d" ~= nil
            return (ordered and "RenderMarkdownListNumber" or "RenderMarkdownListBullet") .. lvl
          end,
        },
        -- `[/]` (in progress, see STATUS_NEXT) is not in the markdown grammar, so without this
        -- it renders as a list bullet followed by a literal "/" and would take the bullet colour.
        checkbox = {
          custom = {
            in_progress = { raw = "[/]", rendered = "󰦖 ", highlight = "RenderMarkdownTodo" },
          },
        },
      }

      -- A wrapped list item hangs under its own text instead of under the marker.
      -- `breakindent` is already on globally; `list:-1` indents by the length of the
      -- 'formatlistpat' match. Checkbox items are excluded from the pattern (the `\@!`), so a
      -- wrapped task keeps the continuation it has always had.
      vim.api.nvim_create_autocmd("FileType", {
        group = vim.api.nvim_create_augroup("MarkdownListIndent", {}),
        pattern = "markdown",
        callback = function()
          vim.opt_local.formatlistpat = [[^\s*\%([-*+]\s\+\%(\[.\]\s\)\@!\|\d\+[.)]\s\+\)]]
          vim.opt_local.breakindentopt = "list:-1"
        end,
      })

      -- Task priority tags. These are plain `#hashtags` at the END of a task
      -- line, so the `notes` CLI indexes them (discoverable via `notes tags` /
      -- <leader>nt, greppable via `notes tags urgent`) and they never collide
      -- with markdown `# headings` (which are line-start only).
      --   Levels:  #low  #normal  #high  #urgent
      --   Keymaps: <leader>tP raise / <leader>tp lower (cursor follows the task),
      --            stopping at either end of low -> normal -> high -> urgent
      local PRIORITIES = { "low", "normal", "high", "urgent" }
      local PRIORITY_RANK = { low = 1, normal = 2, high = 3, urgent = 4 }

      -- Every inline hashtag on `line`, plus where the scan began. Mirrors md::for_each_tag and
      -- md::tag_span, the one tag grammar, so this file and the `notes` CLI agree on where a tag
      -- ends: the body runs over letters, digits and `_-/.`, and a trailing `-/.` is not part of
      -- the name. So `#high-priority` is its own tag rather than `#high`, and a sentence-final
      -- `#high.` still names `high`. A `#` glued to a word (`foo#high`, `[[a#high]]`), inside a
      -- code span, or opening a heading starts no tag. Each tag is
      -- `{ hash, from, to, scan }`: the `#`, the first and last byte of its name, and the byte
      -- after the body the scan stopped at.
      local function each_tag(line)
        local start = 1
        local indent = #line:match "^%s*"
        local marker = line:match("^#+ ", indent + 1)
        if marker then
          start = indent + #marker + 1
        end
        local tags, i, in_code = {}, start, false
        while i <= #line do
          local c = line:sub(i, i)
          if c == "`" then
            in_code = not in_code
          elseif
            c == "#"
            and not in_code
            and not (i > 1 and line:sub(i - 1, i - 1):match "[%w_/.%[#]")
            and line:sub(i + 1, i + 1):match "%a"
          then
            local k = i + 1
            while k <= #line and line:sub(k, k):match "[%w_%-/.]" do
              k = k + 1
            end
            local e = k - 1
            while e > i + 1 and line:sub(e, e):match "[%-/.]" do
              e = e - 1
            end
            tags[#tags + 1] = { hash = i, from = i + 1, to = e, scan = k }
            i = k - 1
          end
          i = i + 1
        end
        return tags, start
      end

      -- Return (base_without_tag, current_level_or_nil): strip every priority tag wherever it
      -- sits and trim trailing whitespace; the level is the most urgent one. Cuts as
      -- md::split_priority cuts: each tag goes with one neighbouring space (the one before it,
      -- else the one after), and a trailing `.` is given back to the prose. Unlike the CLI it
      -- trims an untagged line too, which task_key and set_priority rely on.
      --
      -- Deliberately NOT anchored to end-of-line: a release tag follows the priority tag
      -- (`#high #v0.0.2`), and an anchored match read such a task as untagged.
      local function strip_priority(line)
        local tags, start = each_tag(line)
        local level, rank, out, cursor = nil, 0, {}, 1
        for _, t in ipairs(tags) do
          local name = line:sub(t.from, t.to):lower()
          local r = PRIORITY_RANK[name]
          if r then
            if r > rank then
              level, rank = name, r
            end
            local cs, ce = t.hash, t.scan - 1
            while ce > t.to and line:sub(ce, ce) == "." do
              ce = ce - 1
            end
            if cs > start and line:sub(cs - 1, cs - 1) == " " then
              cs = cs - 1
            elseif line:sub(ce + 1, ce + 1) == " " then
              ce = ce + 1
            end
            out[#out + 1] = line:sub(cursor, cs - 1)
            cursor = math.max(cursor, ce + 1) -- two tags can claim the space between them
          end
        end
        if not level then
          return (line:gsub("%s+$", "")), nil
        end
        out[#out + 1] = line:sub(cursor)
        return (table.concat(out):gsub("%s+$", "")), level
      end

      -- Set the priority tag on a range to `level` ("urgent"/"high"/"normal"/"low"), or clear it
      -- when `level` is nil. Non-task lines are left alone.
      local function set_priority(line1, line2, level)
        for lnum = line1, line2 do
          local raw = vim.fn.getline(lnum)
          if raw:match "^%s*%- %[" then
            local base = strip_priority(raw)
            if level then
              local tag = "#" .. level
              vim.fn.setline(lnum, base == "" and tag or (base .. " " .. tag))
            else
              vim.fn.setline(lnum, base)
            end
          end
        end
      end

      -- The level a task has when nobody has said otherwise. Mirrors md::DEFAULT_PRIORITY.
      -- Every task carries a priority, so there is no "no tag" state to cycle through.
      local DEFAULT_PRIORITY = "normal"
      -- The level of a `## Focus` task nobody placed in a lane. Mirrors md::FOCUS_DEFAULT_PRIORITY.
      local FOCUS_DEFAULT_PRIORITY = "low"

      -- Ladder of priority levels, least -> most urgent. `step_priority` walks one rung in
      -- `dir` (+1 toward urgent, -1 toward low) and CLAMPS at either end rather than
      -- wrapping: one press too many should not flip a task from most-urgent to least. The
      -- old ring had a `false` slot for "clear the tag"; clearing now means "default", which
      -- is a real level, so the slot is gone. Matches the tW/tw release ladder.
      local function step_priority(current, dir)
        local idx
        for i, lvl in ipairs(PRIORITIES) do
          if lvl == current then
            idx = i
            break
          end
        end
        idx = idx or (function()
          for i, lvl in ipairs(PRIORITIES) do
            if lvl == DEFAULT_PRIORITY then
              return i
            end
          end
          return 1
        end)()
        local nxt = idx + dir
        if nxt < 1 or nxt > #PRIORITIES then
          return current or DEFAULT_PRIORITY -- clamped: stay put
        end
        return PRIORITIES[nxt]
      end

      -- Overlay colors for the priority tags (matchadd draws above treesitter).
      -- `default = true` yields to any user/colorscheme override.
      vim.api.nvim_set_hl(0, "TaskPriorityUrgent", { link = "DiagnosticError", default = true })
      vim.api.nvim_set_hl(0, "TaskPriorityHigh", { link = "DiagnosticWarn", default = true })
      vim.api.nvim_set_hl(0, "TaskPriorityNormal", { link = "DiagnosticInfo", default = true })
      vim.api.nvim_set_hl(0, "TaskPriorityLow", { link = "Comment", default = true })
      -- The project tag `#p:<name>` (tag_source.lua): green, a colour no priority uses.
      vim.api.nvim_set_hl(0, "TaskProjectTag", { link = "DiagnosticOk", default = true })

      -- Task status = the checkbox state. `<leader>ts` cycles it:
      --   [ ] todo -> [/] in progress -> [x] done -> [ ] todo
      -- `<leader>tS` sets it straight back to `[ ]` todo from any state.
      -- `[/]` carries across days until you flip it, and sorts below the `[ ]` rows of
      -- its lane (in_progress_last below). Finishing a Focus task also files it under a
      -- `--- / ### Done` block at the foot of the section (see sweep_focus below).
      -- Replaces the old obsidian.nvim :ObsidianToggleCheckbox.
      local STATUS_NEXT = { ["[ ]"] = "[/]", ["[/]"] = "[x]", ["[x]"] = "[ ]", ["[X]"] = "[ ]" }
      local STATUS_PAT = "%[[ /xX]%]"
      local STATUS_TODO = "[ ]"

      -- Priority lanes, most-urgent first. Mirrors the `notes` CLI (md::PRIORITIES, the
      -- shared source of truth) so the on-save sweep here and `notes focus sweep` produce
      -- identical output. Same set as the cycle keymap: low -> normal -> high -> urgent.
      local LANES = {
        { "urgent", "### Urgent" },
        { "high", "### High" },
        { "normal", "### Normal" },
        { "low", "### Low" },
      }

      -- A task set aside until its #due follow-up files under `### Parked`, below the lanes,
      -- whatever its priority, which it keeps. Mirrors md::PARKED and the CLI's parked bucket.
      local PARKED_TAG, PARKED_HEADING = "#parked", "### Parked"
      local PARKED = #LANES + 2 -- bucket index: the lanes, the no-task bucket, then Parked

      local function is_parked(line)
        for _, t in ipairs((each_tag(line))) do
          if line:sub(t.from, t.to):lower() == "parked" then
            return true
          end
        end
        return false
      end

      -- Any `### `-heading / `---` rule this sweep owns (stripped, re-emitted only where a
      -- lane is non-empty). An unrelated authored heading is preserved as content.
      local function is_scaffold(l)
        if l:match "^%-%-%-%s*$" or l:match "^###%s+Done%s*$" or l:lower():match "^###%s+parked%s*$" then
          return true
        end
        for _, lane in ipairs(LANES) do
          if l:lower():match("^###%s+" .. lane[1] .. "%s*$") then
            return true
          end
        end
        return false
      end

      -- Append `tag` to a task line, BEFORE any trailing `<!-- ... -->` marker. Mirrors
      -- md::add_tag in the notes CLI, and the position is not cosmetic: the display path
      -- truncates at the first `<!--` and only then strips tags, so a tag written past the
      -- marker survives as raw text onto board rows and cockpit lines. No-op when the line
      -- already carries the tag, so a re-sweep cannot double it.
      local function add_tag(line, tag)
        for w in line:gmatch "%S+" do
          if w == tag then
            return line
          end
        end
        local head, marker = line:match "^(.-)%s*(<!%-%-.*%-%->)%s*$"
        if head then
          return head .. " " .. tag .. " " .. marker
        end
        return (line:gsub("%s+$", "")) .. " " .. tag
      end

      -- Index of the lane named `level`.
      local function lane_index(level)
        for i, lane in ipairs(LANES) do
          if lane[1] == level then
            return i
          end
        end
      end

      -- The open task a line of text in `## Focus` stands for, nil for a blank, a task, a heading,
      -- a rule or a comment. An empty bullet comes back as the `- [ ]` slot the sweep drops.
      -- Mirrors md::loose_task.
      local function loose_task(l)
        local t = l:match "^%s*(.-)%s*$"
        if t == "" or t:match "^%- %[.%]" or t:match "^#+ " or t:match "^%-%-%-" or t:match "^<!%-%-" then
          return nil
        end
        if t:match "^[-*+]$" then
          return "- [ ] "
        end
        local text = t:match "^[-*+]%s+(.*)$" or t
        -- `* [x] done` is a checklist in another bullet: it keeps its box.
        return (text:match "^%[.%]" and "- " or "- [ ] ") .. text
      end

      -- Which bucket this scaffold line opens (a LANES index, or PARKED), or nil if it's a
      -- non-lane scaffold (`---`, `### Done`) that closes the priority region.
      local function scaffold_lane(l)
        if l:lower():match "^###%s+parked%s*$" then
          return PARKED
        end
        for i, lane in ipairs(LANES) do
          if l:lower():match("^###%s+" .. lane[1] .. "%s*$") then
            return i
          end
        end
        return nil
      end

      -- A Focus subsection (sweep::is_subsection): a column-0 `#### <name>` line, kept in the lane
      -- it sits in, at its place, opening a group for the rows after it. Indented, it is a note.
      local function is_subsection(l)
        return l:match "^####%s+%S" ~= nil
      end

      -- One lane with its in-progress `[/]` rows moved below its open `[ ]` rows, each kind in
      -- its own order, inside every group a break (a blank, a `---` or a subsection) marks off. A row's
      -- indented lines move with it. Mirrors sweep::in_progress_last.
      local function in_progress_last(lane)
        local out, open, started, cur = {}, {}, {}, nil
        local function flush()
          for _, blocks in ipairs { open, started } do
            for _, b in ipairs(blocks) do
              vim.list_extend(out, b)
            end
          end
          open, started, cur = {}, {}, nil
        end
        for _, l in ipairs(lane) do
          if l == "" or l == "---" then
            flush()
            out[#out + 1] = l
          elseif is_subsection(l) then
            -- A subsection opens a group: its rows sort below it, never across it.
            flush()
            cur = { l }
            open[#open + 1] = cur
          elseif l:match "^%s" and cur then
            cur[#cur + 1] = l
          else
            cur = { l }
            local into = l:match "^%s*%- %[/%]" and started or open
            into[#into + 1] = cur
          end
        end
        flush()
        return out
      end

      -- Pure rebuild of the `## Focus` body, grouped by priority + status:
      -- `### Urgent`/`### High`/`### Normal`/`### Low` (open tasks), a #parked one under `### Parked`
      -- whatever its priority, finished (`[x]`) under `--- / ### Done`;
      -- an in-progress `[/]` keeps its mark and sorts below the open rows of its lane. ALL lane headers + Done are emitted
      -- even when empty, so the columns stay put as stable drop targets, and the empty `- [ ]`
      -- slot goes. A task's #tag is the source of truth, but an untagged task sitting under a
      -- lane header inherits that lane's tag (drop-to-tag) when `inherit` is set. Inherit is ON
      -- for the on-save sweep (you dragged a task into a column) and OFF for the interactive
      -- cursor-follow cycle (so clearing a tag actually clears it instead of the task
      -- re-inheriting the lane it still sits under). Idempotent.
      --
      -- `kind` says which list this is. "daily" is a daily note's Focus (sweep::Layout::Focus):
      -- a line of text is a task, a task in no lane files under Low, and the lanes are always
      -- there. nil is any other markdown with a `## Focus` heading: its prose stays, and `nil` comes back when
      -- there is nothing to organize (no priority-tagged open task, no done, no scaffold).
      local function rebuild_focus_body(body, inherit, kind)
        local daily = kind == "daily"
        local default = lane_index(daily and FOCUS_DEFAULT_PRIORITY or DEFAULT_PRIORITY)
        local open, done, placeholder, had_scaffold = {}, {}, nil, false
        for _ = 1, PARKED do
          open[#open + 1] = {}
        end
        local cur_lane = nil -- LANES index (or PARKED) of the header we're under, else nil
        -- Which bucket the last top-level line went to, so its indented children follow it.
        -- `last` is a LANES index, or 0 meaning the done bucket.
        local last = nil
        -- Group breaks (daily only), mirroring sweep::bucket: a blank after a row marks a break
        -- in the lane it sits in (its heading, else the lane of the open row above it), kept
        -- before the next row that lands in that lane when one is already there. The human's own
        -- `---` between rows is the same break, kept as a rule (sweep::is_group_rule): it is
        -- theirs when, past any more rules, the next non-blank line is no scaffold and no `## `
        -- heading. It sits at column 0: an indented `---` is a row's note.
        local pending, last_open = {}, nil
        local function is_rule(l)
          return l:match "^%-%-%-%s*$" ~= nil
        end
        local function is_group_rule(n)
          if not is_rule(body[n]) then
            return false
          end
          for k = n + 1, #body do
            if body[k]:match "%S" and not is_rule(body[k]) then
              return not body[k]:match "^## " and not is_scaffold(body[k])
            end
          end
          return false
        end
        local function land(i, row)
          if pending[i] and #open[i] > 0 then
            table.insert(open[i], pending[i])
          end
          pending[i] = nil
          table.insert(open[i], row)
          last_open = i
        end
        for n, l in ipairs(body) do
          local rule = daily and is_group_rule(n)
          if daily and (rule or not l:match "%S") then
            if last_open then
              local i = cur_lane or last_open
              if pending[i] ~= "---" then -- a rule outranks the blanks padding it
                pending[i] = rule and "---" or ""
              end
            end
          elseif is_scaffold(l) then
            had_scaffold = true
            cur_lane = scaffold_lane(l)
            last = nil
            pending, last_open = {}, nil
          elseif daily and is_subsection(l) and (cur_lane or last_open) then
            -- A subsection lands in its lane like a row, after the break pending there. Above
            -- every lane and below no row it has no lane, and stays above the lanes as before.
            local i = cur_lane or last_open
            land(i, l)
            last = i
          elseif l:match "^%s" and l:match "%S" and last then
            pending = {} -- a blank before a row's indented note is no break
            -- An indented line belongs to the task above it: a wrapped continuation, or a
            -- subtask. Bucketing it alone would tear it off its parent and float it to the
            -- top of the list.
            if last == 0 then
              done[#done + 1] = l
            else
              table.insert(open[last], l)
            end
          else
            -- Past the indent check, so a note under a task stays a note.
            l = daily and loose_task(l) or l
            if l:match "^%s*%- %[[xX]%]" then
              done[#done + 1] = l
              last = 0
            elseif l:match "^%s*%- %[ %]%s*$" then
              placeholder = l
              last = nil
            elseif l:match "^%s*%- %[" then
              local _, lvl = strip_priority(l)
              if is_parked(l) then
                land(PARKED, l) -- parked whatever its priority, which it keeps
                last = PARKED
              elseif lvl then
                local i = lane_index(lvl)
                land(i, l) -- tag is the source of truth
                last = i
              else
                -- Untagged: inherit the lane it was dropped under, else take the default.
                -- Either way it leaves here TAGGED - an open task with no stated priority used
                -- to sort above `### Urgent`, outranking one explicitly marked urgent.
                -- `### Parked` gives `#parked`.
                local i = (inherit and cur_lane) or default
                land(i, add_tag(l, i == PARKED and PARKED_TAG or "#" .. LANES[i][1]))
                last = i
              end
            elseif l:match "%S" then
              land(#LANES + 1, l)
              last = #LANES + 1
            end
          end
        end
        local tagged = #open[PARKED] > 0
        for i = 1, #LANES do
          if #open[i] > 0 then
            tagged = true
          end
        end
        if not kind and not tagged and #done == 0 and not had_scaffold then
          return nil
        end
        local out = {}
        for _, l in ipairs(open[#LANES + 1]) do -- what is no task, above the lanes
          out[#out + 1] = l
        end
        for i, lane in ipairs(LANES) do -- every lane header, even when empty (drop targets)
          if #out > 0 then
            out[#out + 1] = ""
          end
          out[#out + 1] = lane[2]
          vim.list_extend(out, in_progress_last(open[i]))
        end
        out[#out + 1] = "" -- Parked and Done are always present too
        out[#out + 1] = PARKED_HEADING
        vim.list_extend(out, in_progress_last(open[PARKED]))
        out[#out + 1] = ""
        out[#out + 1] = "---"
        out[#out + 1] = "### Done"
        for _, l in ipairs(done) do
          out[#out + 1] = l
        end
        return out, placeholder
      end

      -- ---- project sheets ----------------------------------------------------------
      -- A project sheet's `## Tasks` is laid out by the notes CLI (`notes sheet-sweep`), its one
      -- writer. A row's release is its `#vX.Y.Z` tag, a filter rather than a section; the
      -- helpers below serve the tW/tw release ladder.
      local VERSION_PAT = "#v%d+%.%d+%.%d+"

      local function parse_ver(s)
        local a, b, c = tostring(s):match "^v(%d+)%.(%d+)%.(%d+)$"
        if not a then
          return nil
        end
        return { tonumber(a), tonumber(b), tonumber(c) }
      end

      local function ver_str(v)
        return string.format("v%d.%d.%d", v[1], v[2], v[3])
      end

      -- -1 / 0 / 1, so releases sort the way versions order rather than the way strings do.
      local function ver_cmp(x, y)
        for i = 1, 3 do
          if x[i] ~= y[i] then
            return x[i] < y[i] and -1 or 1
          end
        end
        return 0
      end

      local function version_of(line)
        local t = line:match("(" .. VERSION_PAT .. ")")
        return t and parse_ver(t:sub(2)) or nil
      end

      local function strip_version(line)
        return (line:gsub("%s?" .. VERSION_PAT, ""):gsub("%s+$", ""))
      end

      -- Canonical tag order: text, priority, release, then the marker. Mirrors md::normalize_tags.
      -- Two paths add tags at different points, so without one order the same task is spelled
      -- two ways and the editor and the CLI stop producing the same bytes.
      local function normalize_tags(line)
        if not line:match "^%s*%- %[" then
          return line
        end
        local version = line:match("(" .. VERSION_PAT .. ")")
        -- No tags to reorder: return the line untouched rather than round-tripping it through
        -- the strippers, which would also eat the `- [ ] ` placeholder's trailing space.
        if not version and not select(2, strip_priority(line)) then
          return line
        end
        local base, prio = strip_priority(strip_version(line))
        if prio then
          base = add_tag(base, "#" .. prio)
        end
        if version then
          base = add_tag(base, version)
        end
        return base
      end

      -- The open version: what the sheet's own `Version:` line declares. An agent board has no
      -- such line, so it reads nil and its tags stay as they are.
      --
      -- The stage tag shares this line (`Version: v1.7.0 #prod`), so stop at the first `#`.
      -- Mirrors projects::sheet_version. Anchoring the match at end-of-line instead read
      -- every tagged sheet as having no version, and both callers treat that as "not a
      -- sheet" and return silently - so the save sweep and the tW/tw ladder were dead on
      -- every sheet at once, with nothing said.
      local function sheet_version(lines)
        for _, l in ipairs(lines) do
          local rest = l:match "^%s*Version:%s*([^#]*)"
          if rest then
            local v = parse_ver(vim.trim(rest))
            if v then
              return v
            end
          end
        end
        return nil
      end

      -- First line past the section starting at `s` (notes.datetag owns the bounds).
      local function section_end(lines, s)
        return require("notes.datetag").section_end(lines, s)
      end

      -- Line of the first heading `pat` matches, or nil.
      local function find_heading(lines, pat)
        for i, l in ipairs(lines) do
          if l:match(pat) then
            return i
          end
        end
      end

      local TASKS_PAT = "^##%s+Tasks%s*$"

      -- Given all buffer lines, return (new_lines, changed): `## Tasks` laid out in Now / Next up /
      -- Board (an agent board) / Backlog / Done by `notes sheet-sweep`, the same writer every CLI verb uses. `save` is the
      -- save sweep (hand-ticked rows dated, old closes rolled off into the version note); the
      -- live cycles only re-sort. Any failure (no CLI, an error, a timeout) leaves the buffer as
      -- it is, so a save is never blocked.
      local function sweep_tasks(lines, save)
        local path = vim.api.nvim_buf_get_name(0)
        if path == "" or vim.fn.executable "notes" == 0 then
          return lines, false
        end
        local cmd = { "notes", "sheet-sweep", "--stdin", path }
        if not save then
          table.insert(cmd, 4, "--layout-only")
        end
        local ok, res = pcall(function()
          return vim.system(cmd, { stdin = table.concat(lines, "\n") .. "\n", text = true }):wait(5000)
        end)
        if not ok or res.code ~= 0 or not res.stdout or res.stdout == "" then
          return lines, false
        end
        local out = vim.split(res.stdout:gsub("\n$", ""), "\n", { plain = true })
        return out, table.concat(out, "\n") ~= table.concat(lines, "\n")
      end

      -- Pure: given all buffer lines, return (new_lines, changed). Only the `## Focus`
      -- section is rewritten; everything else is passed through untouched. `inherit` gates
      -- drop-to-tag and `kind` picks the list (see rebuild_focus_body): inherit is ON for the
      -- save sweep, OFF for the live cycle.
      local function sweep_focus(lines, inherit, kind)
        local s = find_heading(lines, "^##%s+Focus%s*$")
        if not s then
          return lines, false
        end
        local e = section_end(lines, s)
        local body = {}
        for i = s + 1, e - 1 do
          body[#body + 1] = lines[i]
        end
        while #body > 0 and body[#body]:match "^%s*$" do
          table.remove(body)
        end
        local rebuilt = rebuild_focus_body(body, inherit, kind)
        if not rebuilt then
          return lines, false
        end
        rebuilt[#rebuilt + 1] = "" -- one blank line before the next section / EOF
        local out = {}
        for i = 1, s do
          out[#out + 1] = lines[i]
        end
        for _, l in ipairs(rebuilt) do
          out[#out + 1] = l
        end
        for i = e, #lines do
          out[#out + 1] = lines[i]
        end
        return out, table.concat(out, "\n") ~= table.concat(lines, "\n")
      end

      -- A buffer is a project SHEET when it holds both `## Inbox` and `## Tasks`, the pair every
      -- sheet carries; `## Tasks` alone is too common a heading for a sweep that runs on every
      -- markdown save. Anything else with a `## Focus` gets the Focus sweep, and only a note named
      -- as a day is a daily note: any other doc can have a `## Focus` heading over prose. One
      -- dispatcher so the keymaps and the save hook cannot disagree about which sweep a buffer gets.
      local function sweep_buffer(lines, inherit)
        if find_heading(lines, TASKS_PAT) and find_heading(lines, "^##%s+Inbox%s*$") then
          return sweep_tasks(lines, inherit)
        end
        local daily = require("notes.datetag").note_date(vim.api.nvim_buf_get_name(0))
        return sweep_focus(lines, inherit, daily and "daily" or nil)
      end

      -- A task line with its priority and release tags removed, so a line and the copy the sweep
      -- re-tagged (`#high` appended to an untagged task, a release tag moved) compare equal.
      local function task_key(line)
        return (strip_priority(strip_version(line)))
      end

      -- Sweep, then put the cursor on wherever the line currently at `track_lnum` ended up,
      -- so the cursor stays on the task it was on instead of on the old row number. Matched
      -- by exact text first, then by `task_key` (the save sweep rewrites tags). Falls back to
      -- a row-clamp when the line can't be found, or is blank (a blank would match the first
      -- blank anywhere). No-op when the sweep changes nothing. Used by the live cycles, so
      -- drop-to-tag is OFF (see rebuild_focus_body); the save sweep is file_focus_done.
      local function sweep_and_follow(track_lnum)
        local target = vim.fn.getline(track_lnum)
        local lines = vim.api.nvim_buf_get_lines(0, 0, -1, false)
        local out, changed = sweep_buffer(lines, false)
        if not changed then
          return
        end
        local col = vim.api.nvim_win_get_cursor(0)[2]
        vim.api.nvim_buf_set_lines(0, 0, -1, false, out)
        local row
        if target:match "%S" then
          for i, l in ipairs(out) do
            if l == target then
              row = i
              break
            end
          end
          if not row and target:match "^%s*%- %[" then
            local key = task_key(target)
            for i, l in ipairs(out) do
              if task_key(l) == key then
                row = i
                break
              end
            end
          end
        end
        row = row or math.min(track_lnum, vim.api.nvim_buf_line_count(0))
        pcall(vim.api.nvim_win_set_cursor, 0, { row, col })
      end

      -- The on-save sweep: drop-to-tag ON, and the window does not move. A finished task
      -- still goes to Done, but the cursor keeps its row (clamped to the buffer) and the
      -- view its scroll, instead of following the task down there like the cycles do.
      local function file_focus_done()
        local out, changed = sweep_buffer(vim.api.nvim_buf_get_lines(0, 0, -1, false), true)
        if not changed then
          return
        end
        local view = vim.fn.winsaveview()
        vim.api.nvim_buf_set_lines(0, 0, -1, false, out)
        local last = vim.api.nvim_buf_line_count(0)
        view.lnum = math.min(view.lnum, last)
        view.topline = math.min(view.topline, last)
        vim.fn.winrestview(view)
      end

      -- Date a hand-typed task the day it was written: in a daily note, every open Focus
      -- task without a created tag gets `#cMMDD` of the note's date (notes.datetag owns the
      -- format, mirroring md::created_tag). Without this a typed task stayed bare until the
      -- next carry stamped it with the previous day. Only the stamped rows are rewritten.
      local function stamp_created(buf, file)
        local datetag = require "notes.datetag"
        local date = datetag.note_date(file)
        if not date then
          return
        end
        local out, changed = datetag.stamp_focus(vim.api.nvim_buf_get_lines(buf, 0, -1, false), date)
        for _, i in ipairs(changed) do
          vim.api.nvim_buf_set_lines(buf, i - 1, i, false, { out[i] })
        end
      end

      -- Cycle the priority tag on a range by `dir` (+1 raise / -1 lower). The next level is
      -- computed from the FIRST line so a selection converges, then the note re-sweeps and the
      -- cursor follows the task to its new lane.
      local function cycle_priority(line1, line2, dir)
        local _, first = strip_priority(vim.fn.getline(line1))
        set_priority(line1, line2, step_priority(first, dir))
        sweep_and_follow(line1)
      end

      -- Step a task one release in `dir` (-1 sooner, +1 later), then re-sweep and follow it.
      --
      -- A ladder, not a ring, unlike the priority cycle: sooner CLAMPS at the open version (a
      -- closed release cannot take work), later MINTS the next patch past the end of the
      -- roadmap. The rungs are the releases open rows are aimed at. Mirrors
      -- project_sweep::step_version. A board has no `Version:` line; a step there goes through
      -- `notes ptask --owner agent promote|demote`, which reads the human sheet's.
      local function cycle_version(line1, line2, dir)
        local lines = vim.api.nvim_buf_get_lines(0, 0, -1, false)
        local cur = sheet_version(lines)
        local s = find_heading(lines, TASKS_PAT)
        if not cur or not s then
          return
        end
        local ladder = {}
        for i = s + 1, section_end(lines, s) - 1 do
          local v = lines[i]:match "^%s*%- %[[ /]%]" and version_of(lines[i])
          if v and ver_cmp(v, cur) > 0 then
            ladder[#ladder + 1] = v
          end
        end
        local at = version_of(vim.fn.getline(line1)) or cur
        if ver_cmp(at, cur) < 0 then
          at = cur
        end
        local to
        if dir < 0 then
          if ver_cmp(at, cur) <= 0 then
            vim.notify("already in " .. ver_str(cur) .. " - nothing sooner", vim.log.levels.WARN)
            return
          end
          for _, v in ipairs(ladder) do
            if ver_cmp(v, at) < 0 and ver_cmp(v, cur) >= 0 and (not to or ver_cmp(v, to) > 0) then
              to = v
            end
          end
          to = to or cur
        else
          for _, v in ipairs(ladder) do
            if ver_cmp(v, at) > 0 and (not to or ver_cmp(v, to) < 0) then
              to = v
            end
          end
          if not to then
            local top = at
            for _, v in ipairs(ladder) do
              if ver_cmp(v, top) > 0 then
                top = v
              end
            end
            to = { top[1], top[2], top[3] + 1 }
          end
        end
        local is_cur = ver_cmp(to, cur) == 0
        for lnum = line1, line2 do
          local raw = vim.fn.getline(lnum)
          if raw:match "^%s*%- %[" then
            local line = strip_version(raw)
            if not is_cur and select(2, strip_priority(line)) == "urgent" then
              line = add_tag((strip_priority(line)), "#high")
            end
            vim.fn.setline(lnum, normalize_tags(add_tag(line, "#" .. ver_str(to))))
          end
        end
        sweep_and_follow(line1)
      end

      -- Cycle checkbox status on a range. The next state is computed from the FIRST
      -- line and applied to every line, so a visual selection converges to one state.
      -- The edit is applied in place; the Focus sweep (regroup into lanes / Done)
      -- runs on save, so tasks don't jump around under the cursor as you cycle.
      -- `to` sets that state on every task in the range instead (`<leader>tS`), so the
      -- first line need not be a task.
      local function cycle_status(line1, line2, to)
        local first = vim.fn.getline(line1):match(STATUS_PAT)
        local nxt = to or STATUS_NEXT[first]
        if not nxt then
          return
        end
        for lnum = line1, line2 do
          local line = vim.fn.getline(lnum)
          if line:match(STATUS_PAT) then
            vim.fn.setline(lnum, (line:gsub(STATUS_PAT, nxt, 1)))
          end
        end
      end

      -- Smart task line, for turning bullets/prose into tasks on the fly, by loose_task's
      -- rules. Prose or a bullet is converted in place, a blank line becomes `- [ ] `; a
      -- task gets an indented subtask beneath it, so repeated presses build a tree; a
      -- heading, rule or comment gets a task below it. The cursor lands in insert mode
      -- where the task's text goes.
      local function smart_task()
        local lnum = vim.api.nvim_win_get_cursor(0)[1]
        local line = vim.fn.getline(lnum)
        local indent = line:match "^%s*"
        local task = loose_task(line) or (not line:match "%S" and "- [ ] ")
        if task then
          vim.fn.setline(lnum, indent .. task)
        else
          local sub = line:match "^%s*%- %[.%]" and "  " or ""
          vim.fn.append(lnum, indent .. sub .. "- [ ] ")
          lnum = lnum + 1
        end
        vim.api.nvim_win_set_cursor(0, { lnum, 0 })
        vim.cmd "startinsert!"
      end
      -- Only allow keybindings in markdown files
      vim.api.nvim_create_autocmd("Filetype", {
        pattern = "markdown",
        callback = function()
          local buf = vim.api.nvim_get_current_buf()
          vim.api.nvim_buf_set_keymap(
            buf,
            "n",
            "<leader>mt",
            "<CMD>RenderMarkdown toggle<CR>",
            { desc = "Markdown toggle", silent = true }
          )
          vim.api.nvim_buf_set_keymap(
            buf,
            "n",
            "<leader>me",
            "<CMD>RenderMarkdown enable<CR>",
            { desc = "Markdown enable", silent = true }
          )
          vim.api.nvim_buf_set_keymap(
            buf,
            "n",
            "<leader>md",
            "<CMD>RenderMarkdown disable<CR>",
            { desc = "Markdown disable", silent = true }
          )
          -- Export the current note to standalone, themed HTML and open it in the
          -- browser. Unlike <leader>mp this needs no node server and produces a file
          -- you can email; unlike the in-editor render it has real heading sizes.
          -- Output goes to a tempfile so exports never land next to the note.
          vim.keymap.set("n", "<leader>mo", function()
            local src = vim.api.nvim_buf_get_name(0)
            if src == "" then
              return vim.notify("markdown: buffer has no file to export", vim.log.levels.ERROR)
            end
            for cmd, hint in pairs { ["md-export"] = "~/.dotfiles/.local/bin", pandoc = "pacman -S pandoc-cli" } do
              if vim.fn.executable(cmd) == 0 then
                return vim.notify(("markdown: %s not found (%s)"):format(cmd, hint), vim.log.levels.ERROR)
              end
            end
            vim.cmd "silent write"
            local out = vim.fn.tempname() .. ".html"
            vim.system({ "md-export", "html", src, out }, { text = true }, function(res)
              vim.schedule(function()
                if res.code ~= 0 then
                  vim.notify("md-export failed: " .. (res.stderr or ""), vim.log.levels.ERROR)
                else
                  vim.ui.open(out)
                end
              end)
            end)
          end, { buffer = buf, desc = "Markdown export -> browser", silent = true })
          -- Task ops, all under the `<leader>t` (tasks) group:
          --   ts  status cycle    [ ] -> [/] -> [x] -> [ ]
          --   tS  status reset    back to [ ] todo, from any state
          --   tt  convert line to task, or add an indented subtask if already one;
          --       the cursor lands in insert where the text goes. Visual: convert the lines.
          --   tP  raise priority  low -> high -> urgent, stops at urgent
          --   tp  lower priority  (the same ladder, the other way, stops at low)
          --   tW  push one release later   tw  pull one release sooner  (project sheets)
          --   tb  move to the backlog (task + its indented lines, or the selection)
          -- `tt`, not `tc`: notes.nvim binds `<leader>tc` globally to the task cockpit,
          -- and a buffer-local map shadows it, so `tc` here made the cockpit unreachable
          -- from every markdown buffer -- the one place you most want it.
          -- Current line (normal) / selection (visual).
          for _, m in ipairs {
            { "s", nil, "Cycle task status ([ ]/[/]/[x])" },
            { "S", STATUS_TODO, "Reset task status to todo ([ ])" },
          } do
            local key, to, desc = m[1], m[2], m[3]
            vim.keymap.set("n", "<leader>t" .. key, function()
              local lnum = vim.api.nvim_win_get_cursor(0)[1]
              cycle_status(lnum, lnum, to)
            end, { buffer = buf, desc = desc, silent = true })
            vim.keymap.set("x", "<leader>t" .. key, function()
              -- Leave visual mode so '< and '> marks are set, then apply to the range.
              vim.cmd "normal! \27"
              cycle_status(vim.fn.line "'<", vim.fn.line "'>", to)
            end, { buffer = buf, desc = desc, silent = true })
          end

          -- Convert current line to a task, or add an indented subtask if it's
          -- already one.
          vim.keymap.set(
            "n",
            "<leader>tt",
            smart_task,
            { buffer = buf, desc = "Convert line to task / add subtask", silent = true }
          )
          -- Visual: convert the selected prose and bullets; blanks, tasks, headings,
          -- rules and comments are left alone (loose_task returns nil for them).
          vim.keymap.set("x", "<leader>tt", function()
            vim.cmd "normal! \27"
            for lnum = vim.fn.line "'<", vim.fn.line "'>" do
              local line = vim.fn.getline(lnum)
              local task = loose_task(line)
              if task then
                vim.fn.setline(lnum, line:match "^%s*" .. task)
              end
            end
          end, { buffer = buf, desc = "Convert lines to tasks", silent = true })

          -- Task priority: tP raises toward urgent, tp lowers, along low -> high -> urgent,
          -- stopping at either end. Each press re-sweeps and follows the task
          -- to its new lane so the cursor rides along. Current line (normal) / selection (visual).
          for _, m in ipairs { { "P", 1, "Raise task priority" }, { "p", -1, "Lower task priority" } } do
            local key, dir, desc = m[1], m[2], m[3]
            vim.keymap.set("n", "<leader>t" .. key, function()
              local lnum = vim.api.nvim_win_get_cursor(0)[1]
              cycle_priority(lnum, lnum, dir)
            end, { buffer = buf, desc = desc, silent = true })
            vim.keymap.set("x", "<leader>t" .. key, function()
              vim.cmd "normal! \27"
              cycle_priority(vim.fn.line "'<", vim.fn.line "'>", dir)
            end, { buffer = buf, desc = desc, silent = true })
          end

          -- Release step, on a project sheet: tW pushes a task one release LATER (out to the
          -- roadmap), tw pulls it one release SOONER. Same shape as the priority cycle, but a
          -- bounded ladder rather than a ring: sooner stops at the open version, later opens
          -- the next patch version. A no-op in a buffer with no `Version:` line.
          for _, m in ipairs { { "W", 1, "Push task one release later" }, { "w", -1, "Pull task one release sooner" } } do
            local key, dir, desc = m[1], m[2], m[3]
            vim.keymap.set("n", "<leader>t" .. key, function()
              local lnum = vim.api.nvim_win_get_cursor(0)[1]
              cycle_version(lnum, lnum, dir)
            end, { buffer = buf, desc = desc, silent = true })
            vim.keymap.set("x", "<leader>t" .. key, function()
              vim.cmd "normal! \27"
              cycle_version(vim.fn.line "'<", vim.fn.line "'>", dir)
            end, { buffer = buf, desc = desc, silent = true })
          end

          -- Backlog: tb moves the task under the cursor (with the lines indented under it), or
          -- the selection, into the backlog. `notes backlog --add` files and stamps it; the lines
          -- leave this buffer only once it succeeds, and it refuses a range holding prose whole.
          -- After 90 days there, `notes today` hands the task back to Focus at #low.
          local function to_backlog(line1, line2)
            if vim.fn.executable "notes" == 0 then
              return vim.notify("notes: CLI not on PATH", vim.log.levels.ERROR)
            end
            -- In the backlog itself the CLI finds the task already there, and deleting it here
            -- would then write the task out of the file on the next save.
            local target = vim.trim(vim.system({ "notes", "path", "backlog" }, { text = true }):wait().stdout or "")
            if vim.fn.resolve(vim.api.nvim_buf_get_name(0)) == vim.fn.resolve(target) then
              return vim.notify("Already in the backlog", vim.log.levels.WARN)
            end
            local block = vim.api.nvim_buf_get_lines(0, line1 - 1, line2, false)
            local res = vim
              .system({ "notes", "backlog", "--add" }, { stdin = table.concat(block, "\n") .. "\n", text = true })
              :wait()
            if res.code ~= 0 then
              return vim.notify("notes backlog --add: " .. vim.trim(res.stderr or ""), vim.log.levels.ERROR)
            end
            vim.api.nvim_buf_set_lines(0, line1 - 1, line2, false, {})
            vim.notify(("Moved %d line(s) to the backlog"):format(#block))
          end
          vim.keymap.set("n", "<leader>tb", function()
            local lnum = vim.api.nvim_win_get_cursor(0)[1]
            local lines = vim.api.nvim_buf_get_lines(0, lnum - 1, -1, false)
            local own, last = #lines[1]:match "^%s*", lnum
            for i = 2, #lines do
              if not (lines[i]:match "%S" and #lines[i]:match "^%s*" > own) then
                break
              end
              last = lnum + i - 1
            end
            to_backlog(lnum, last)
          end, { buffer = buf, desc = "Move task to backlog", silent = true })
          vim.keymap.set("x", "<leader>tb", function()
            vim.cmd "normal! \27"
            to_backlog(vim.fn.line "'<", vim.fn.line "'>")
          end, { buffer = buf, desc = "Move tasks to backlog", silent = true })

          -- Sweep `## Focus` on save too, so the note lands organized however a task
          -- was edited (typing a #tag by hand, pasting, etc.), not only via the cycles.
          -- No-op when there is no `## Focus` section or nothing changed. New tasks are
          -- dated first, so the sweep files them already stamped.
          vim.api.nvim_create_autocmd("BufWritePre", {
            buffer = buf,
            callback = function(args)
              stamp_created(args.buf, args.file)
              file_focus_done()
            end,
          })

          -- After save, push ClickUp status edits up: a `[/]`/`[x]` on a cu-linked Focus
          -- item flows to ClickUp (the write-back half of the bridge). Fires only for a
          -- daily note (`YYYY-MM-DD.md`); async via jobstart so the save never blocks; and
          -- inherently a no-op when the profile has no `clickup_list`, the cache is empty,
          -- or nothing changed (`notes clickup push` decides — this just triggers it).
          vim.api.nvim_create_autocmd("BufWritePost", {
            buffer = buf,
            callback = function(args)
              local base = vim.fn.fnamemodify(args.file, ":t")
              if base:match "^%d%d%d%d%-%d%d%-%d%d%.md$" and vim.fn.executable "notes" == 1 then
                vim.fn.jobstart { "notes", "clickup", "push" }
              end
            end,
          })
        end,
      })

      -- The board's words beside a project sheet, as virtual text that is never written to the
      -- file: `hub board --json` (hub_core::sheet_view) gives each project's head line (version,
      -- stage, done share and ETA) and each row's words (its queue state, its
      -- forecast day on Next up, an epic's leaf rollup), each `text` a hub_core::display::Shown
      -- ({role, text, full}). Read async when a sheet is read and after each save, so the lines
      -- match the file; no `hub`, a failed read, or a line that is no Shown draws nothing.
      local board_ns = vim.api.nvim_create_namespace "board_hints"
      local function draw_board(buf, data)
        if not vim.api.nvim_buf_is_valid(buf) or vim.bo[buf].modified then
          return
        end
        vim.api.nvim_buf_clear_namespace(buf, board_ns, 0, -1)
        local path = vim.api.nvim_buf_get_name(buf)
        local n = vim.api.nvim_buf_line_count(buf)
        for _, h in ipairs(data.heads or {}) do
          if type(h.text) == "table" and (path == h.dir .. "/README.md" or path == h.dir .. "/agent/README.md") then
            local head = { { h.project .. "  " .. h.text.text, "Comment" } }
            vim.api.nvim_buf_set_extmark(buf, board_ns, 0, 0, { virt_lines = { head }, virt_lines_above = true })
          end
        end
        for _, h in ipairs(data.hints or {}) do
          if type(h.text) == "table" and h.sheet == path and h.line >= 1 and h.line <= n then
            vim.api.nvim_buf_set_extmark(buf, board_ns, h.line - 1, 0, { virt_text = { { "  " .. h.text.text, "Comment" } } })
          end
        end
      end
      -- One read at a time, drawn on every README waiting for it; a save during a read reads
      -- again after it, so the lines match the saved file. `sheets` (the head dirs of the last
      -- read that had any) keeps a README outside every project from starting one.
      local waiting, again, sheets = nil, false, nil
      local function is_sheet(path)
        for _, d in ipairs(sheets or {}) do
          if path == d .. "/README.md" or path == d .. "/agent/README.md" then
            return true
          end
        end
        return sheets == nil
      end
      local function read_board(args)
        local path = vim.api.nvim_buf_get_name(args.buf)
        if vim.fn.fnamemodify(path, ":t") ~= "README.md" or vim.fn.executable "hub" == 0 or not is_sheet(path) then
          return
        end
        if waiting then
          waiting[args.buf] = true
          again = again or args.event == "BufWritePost"
          return
        end
        waiting = { [args.buf] = true }
        vim.system({ "hub", "board", "--json" }, { text = true }, function(res)
          local ok, data = pcall(vim.json.decode, res.code == 0 and res.stdout or "")
          vim.schedule(function()
            local bufs, rerun = waiting, again
            waiting, again = nil, false
            if rerun then
              for buf in pairs(bufs) do
                read_board { buf = buf, event = "reread" }
              end
              return
            end
            if not ok or type(data) ~= "table" then
              return
            end
            if data.heads and #data.heads > 0 then
              sheets = {}
              for _, h in ipairs(data.heads) do
                table.insert(sheets, h.dir)
              end
            end
            for buf in pairs(bufs) do
              draw_board(buf, data)
            end
          end)
        end)
      end
      -- FileType, not BufReadPost: this config loads on the first markdown FileType, after that
      -- buffer's read, and lazy re-fires FileType for it.
      vim.api.nvim_create_autocmd("FileType", { pattern = "markdown", callback = read_board })
      vim.api.nvim_create_autocmd("BufWritePost", { pattern = "README.md", callback = read_board })

      -- Color the priority and project tags. matchadd is window-local, so (re)apply it once
      -- per window showing a markdown buffer; a window flag prevents duplicates.
      -- BufWinEnter fires whenever the buffer is displayed in a window (open,
      -- split), which is exactly when a fresh window needs its matches.
      vim.api.nvim_create_autocmd("BufWinEnter", {
        pattern = "*.md",
        callback = function()
          if vim.w.task_priority_matched then
            return
          end
          vim.w.task_priority_matched = true
          -- each_tag's glue and run-on rules, any case: no `#` glued to a word, and no tag
          -- that runs on (`#high-priority` is not `#high`, a sentence-final `#high.` is).
          -- A regex cannot see code spans, so `` `#high` `` still colours.
          for _, lvl in ipairs(PRIORITIES) do
            local group = "TaskPriority" .. lvl:sub(1, 1):upper() .. lvl:sub(2)
            vim.fn.matchadd(group, [[\c\%([[:alnum:]_/.[#]\)\@<!#]] .. lvl .. [[\%([-/.]*[[:alnum:]_]\)\@!]])
          end
          -- `#p:<name>`, the same glue and run-on rules; the name is a project word (letters, digits, `-`, `_`).
          vim.fn.matchadd("TaskProjectTag", [[\c\%([[:alnum:]_/.[#]\)\@<!#p:[[:alnum:]_-]\+\%([-/.]*[[:alnum:]_]\)\@!]])
        end,
      })
    end,
  },

  -- 2) Live browser preview (scroll-synced) — best for client screen-share ----
  {
    "iamcco/markdown-preview.nvim",
    ft = { "markdown" },
    -- A `build = function() vim.fn["mkdp#util#install"]() end` fails with E117 under
    -- `Lazy! build` (the plugin's autoload isn't on rtp yet), which is how this silently
    -- shipped with no app/bin and a dead <leader>mp. The ":"-prefixed form makes lazy
    -- source the plugin first. Manual fallback, if it ever regresses:
    --   cd ~/.local/share/nvim/lazy/markdown-preview.nvim/app
    --   ./install.sh v$(node -p "require('../package.json').version")
    build = ":call mkdp#util#install()",
    keys = {
      { "<leader>mp", "<cmd>MarkdownPreviewToggle<cr>", desc = "Markdown preview (browser)", ft = "markdown" },
    },
    init = function()
      vim.g.mkdp_auto_close = 1
      vim.g.mkdp_theme = "dark" -- match tokyonight
      -- vim.g.mkdp_browser = "..."  -- optional: pin a presentation browser/profile
    end,
  },
}
