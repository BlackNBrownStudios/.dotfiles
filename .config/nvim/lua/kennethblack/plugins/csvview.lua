return {
  "hat0uma/csvview.nvim",
  ft = { "csv", "tsv" },
  cmd = { "CsvViewEnable", "CsvViewDisable", "CsvViewToggle" },
  config = function()
    local csvview = require "csvview"
    csvview.setup()

    local function enable(buf)
      -- picker previews and other special buffers have a buftype; only real files get the view
      if vim.bo[buf].buftype == "" then
        csvview.enable(buf)
      end
    end

    vim.api.nvim_create_autocmd("FileType", {
      group = vim.api.nvim_create_augroup("kennethblack_csvview", { clear = true }),
      pattern = { "csv", "tsv" },
      callback = function(args)
        enable(args.buf)
      end,
    })

    -- the FileType that loaded this plugin has already fired, so enable that buffer directly
    if vim.bo.filetype == "csv" or vim.bo.filetype == "tsv" then
      enable(vim.api.nvim_get_current_buf())
    end
  end,
}
