-- One rule for every output: its preferred mode, placed automatically.
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })

-- The Sceptre sits left of the desk: matched by its description, so any port works.
hl.monitor({ output = "desc:Sceptre Tech Inc Sceptre J20", mode = "preferred", position = "auto-left", scale = 1 })

-- The mode picked in scripts/display-mode.sh (Super+P), one line "<only|mirror> <keep> <other>".
-- Loaded on every config load, so a reload (a pull, the theme timers) or a hotplug keeps it.
local STATE = (os.getenv("XDG_STATE_HOME") or (os.getenv("HOME") .. "/.local/state")) .. "/hypr/display-mode"

local function read_saved()
    local f = io.open(STATE, "r")
    if not f then return nil end
    local line = f:read("l") or ""
    f:close()
    local mode, keep, other = line:match("^(%S+)%s+(%S+)%s+(%S+)")
    if mode == "only" or mode == "mirror" then return { mode = mode, keep = keep, other = other } end
    pcall(hl.notification.create, { text = STATE .. ": unreadable line, ignored: " .. line, timeout = 10000, icon = "warning" })
end

-- Whether <name> is plugged in, enabled or not; <gone> is an output being removed right now.
local function connected(name, gone)
    for _, m in ipairs(hl.get_monitors({ all = true })) do
        if m.name == name and m.name ~= gone then return true end
    end
    return false
end

local saved = read_saved()
if saved then
    -- Only while the screen it keeps on is connected: otherwise every screen stays on, so an
    -- unplug, a reboot on another desk or a first load before outputs appear is never black.
    local applied = connected(saved.keep)
    if applied then
        hl.monitor({ output = saved.keep, mode = "preferred", position = "auto", scale = 1 })
        if saved.mode == "only" then
            hl.monitor({ output = saved.other, disabled = true })
        else
            hl.monitor({ output = saved.other, mode = "preferred", position = "auto", scale = 1, mirror = saved.keep })
        end
    end

    -- A reload is the only way to wake a disabled output, so reload when the kept screen comes or goes.
    hl.on("monitor.removed", function(m)
        local ok, gone = pcall(function() return m.name end)
        if applied and not connected(saved.keep, ok and gone or nil) then hl.dispatch(hl.dsp.reload_config()) end
    end)
    hl.on("monitor.added", function()
        if not applied and connected(saved.keep) then hl.dispatch(hl.dsp.reload_config()) end
    end)
end
