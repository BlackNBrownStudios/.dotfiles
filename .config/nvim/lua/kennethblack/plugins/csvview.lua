return {
  "hat0uma/csvview.nvim",
  ft = { "csv", "tsv" },
  cmd = { "CsvViewEnable", "CsvViewDisable", "CsvViewToggle" },
  config = function()
    local csvview = require "csvview"
    csvview.setup()

    -- ft-loading fires after the first FileType, which lazy.nvim replays once this
    -- config has run, so the autocmd below also catches the buffer that triggered the load.
    vim.api.nvim_create_autocmd("FileType", {
      group = vim.api.nvim_create_augroup("kennethblack_csvview", { clear = true }),
      pattern = { "csv", "tsv" },
      callback = function(args)
        csvview.enable(args.buf)
      end,
    })
  end,
}
