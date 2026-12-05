return {
    "ThePrimeagen/harpoon",
    lazy = false,
    branch = "harpoon2",
    config = function()
        local harpoon = require "harpoon"
        harpoon:setup {
            settings = {
                save_on_toggle = true, -- Save items deleted/changed on the UI when you close
            },
            default = {
                select = function(list_item, list, options)
                    if list_item == nil then
                        return
                    end
                    local bufnr = vim.fn.bufnr(list_item.value)
                    local set_position = false
                    if bufnr == -1 then
                        set_position = true
                        bufnr = vim.fn.bufadd(list_item.value)
                    end
                    vim.api.nvim_set_current_buf(bufnr)
                    vim.bo[bufnr].buflisted = true
                    local context = list_item.context or {}
                    if set_position and context.row and context.col then
                        vim.api.nvim_win_set_cursor(0, { context.row, context.col })
                    end
                end,
            },
        }

        local harpoon_extensions = require("harpoon.extensions")
        harpoon:extend(harpoon_extensions.builtins.highlight_current_file())

        -- Clear the list. In ~/.notes the notes sync puts its fixed slots back (hub: today's
        -- daily and the projects index; lab: the index and stage sheets); elsewhere it stays empty.
        local function clear()
            harpoon:list():clear()
            local ok, notes = pcall(require, "notes")
            if ok and notes.sync_harpoon then notes.sync_harpoon() end
            vim.notify("harpoon: list cleared")
        end
        vim.api.nvim_create_user_command("HarpoonClear", clear, { desc = "Harpoon: clear the list" })

        -- Keys in the quick menu only: X closes the menu (which saves its lines) and then clears,
        -- so the save cannot land over the clear; J/K move the row under the cursor, saved on close.
        -- ? lists them: the X/J/K rows come from menu_keys, the rest are harpoon's and vim's own keys.
        local menu_keys = {
            { "X", function()
                harpoon.ui:toggle_quick_menu()
                clear()
            end, "clear the list" },
            { "J", "<cmd>silent! move .+1<CR>", "move row down" },
            { "K", "<cmd>silent! move .-2<CR>", "move row up" },
        }
        local help = { "<CR>  open the file", "dd    remove the row", "q/Esc save and close (save_on_toggle)" }
        for _, k in ipairs(menu_keys) do table.insert(help, ("%-5s %s"):format(k[1], k[3])) end
        harpoon:extend({
            UI_CREATE = function(cx)
                for _, k in ipairs(menu_keys) do
                    vim.keymap.set("n", k[1], k[2], { buffer = cx.bufnr, silent = true, desc = "Harpoon menu: " .. k[3] })
                end
                vim.keymap.set("n", "?", function()
                    vim.notify(table.concat(help, "\n"), vim.log.levels.INFO, { title = "harpoon menu" })
                end, { buffer = cx.bufnr, silent = true, desc = "Harpoon menu: list the menu keys" })
            end,
        })
        vim.keymap.set("n", "<leader>a", function() harpoon:list():add() end, { desc = "Harpoon: add file" })
        vim.keymap.set(
            "n",
            "<C-e>",
            function()
                harpoon.ui:toggle_quick_menu(harpoon:list(), {
                    border = "rounded",
                    title_pos = "center",
                    ui_width_ratio = 0.4,
                })
            end,
            { desc = "Harpoon: quick menu" }
        )
        vim.keymap.set("n", "<C-n>", function() _G.open_today_refs_in_neotree() end, {
            desc = "Open today's refs in Neo-tree",
        })
        vim.keymap.set("n", "<C-p>", function() _G.open_dev_projects_in_neotree() end, {
            desc = "Reveal the projects index in Neo-tree",
        })
        -- Kitty hack, these are bound to alt, but kitty is binding ctrl + KEY to send this as well
        -- see kitty.conf
        vim.keymap.set("n", "<C-h>", function() harpoon:list():select(1) end, { desc = "Harpoon: to file 1" })
        vim.keymap.set("n", "<C-j>", function() harpoon:list():select(2) end, { desc = "Harpoon: to file 2" })
        vim.keymap.set("n", "<C-k>", function() harpoon:list():select(3) end, { desc = "Harpoon: to file 3" })
        vim.keymap.set("n", "<C-l>", function() harpoon:list():select(4) end, { desc = "Harpoon: to file 4" })
    end,
    dependencies = { "nvim-lua/plenary.nvim" },

}
