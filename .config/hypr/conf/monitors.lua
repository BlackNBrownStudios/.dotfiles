-- One rule for every output: its preferred mode, placed automatically.
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })

-- The Sceptre sits left of the desk: matched by its description, so any port works.
hl.monitor({ output = "desc:Sceptre Tech Inc Sceptre J20", mode = "preferred", position = "auto-left", scale = 1 })

-- The mode picked in scripts/display-mode.sh (Super+P) is saved as named-output rules and
-- loaded last, so a config reload (a pull, the theme timers) or a hotplug keeps it.
local state = (os.getenv("XDG_STATE_HOME") or (os.getenv("HOME") .. "/.local/state")) .. "/hypr/display-mode.lua"
local f = io.open(state, "r")
if f then
    f:close()
    local ok, err = pcall(dofile, state)
    if not ok then
        pcall(hl.notification.create, { text = "display-mode.lua failed: " .. tostring(err), timeout = 10000, icon = "warning" })
    end

    -- The screen it kept on was unplugged: drop the saved mode so the rest come back.
    local function rescue()
        if #hl.get_monitors() == 0 then
            os.remove(state)
            hl.dispatch(hl.dsp.reload_config())
        end
    end
    hl.on("monitor.removed", rescue)
    hl.on("config.reloaded", rescue)
end
