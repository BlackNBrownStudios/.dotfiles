-- Picture in picture: one window at a time, 640x360, pinned into a top corner. The chord pins the
-- focused window; pressed again with any window focused, on any workspace, it puts that window back
-- as it was (workspace, tile or float, stack, fullscreen) and goes there with it.
local k = require("conf.keys")
local stack = require("conf.stack")
local dsp, win = hl.dsp, hl.dsp.window
local M = {}

-- What to go back to is a tag on the window, because a config reload clears Lua variables and
-- keeps tags: pip:<float>:<stacked>:<the stack's other windows>:<fullscreen>:<client fullscreen>
-- :<x>:<y>:<w>:<h>:<workspace>
local FORMAT = "pip:%d:%d:%s:%d:%d:%d:%d:%d:%d:%s"
local PATTERN = "^pip:(%d):(%d):([%w,]*):(%d):(%d):(%-?%d+):(%-?%d+):(%d+):(%d+):(.+)$"

local function bit(v) return v and 1 or 0 end

local function tag_of(w)
    for _, tag in ipairs(w.tags or {}) do
        if tag:match(PATTERN) then return tag end
    end
end

-- A window unpinned by something else keeps its tag, so the tag alone does not make it the one.
local function pinned()
    for _, w in ipairs(hl.get_windows()) do
        local tag = w.pinned and tag_of(w)
        if tag then return w, tag end
    end
end

-- Hyprland refuses to pin a tiled, fullscreen or maximized window, and floating a stacked one
-- floats its whole stack, so each state is set, never toggled, and the window leaves its stack first.
local function pin(w, side)
    local id = "address:" .. w.address
    local stale = tag_of(w)
    if stale then hl.dispatch(win.tag({ tag = "-" .. stale, window = id })) end
    local tag = FORMAT:format(bit(w.floating), bit(w.group), table.concat(stack.peers(w), ","), w.fullscreen or 0, w.fullscreen_client or 0,
        w.at.x, w.at.y, w.size.x, w.size.y, w.workspace.addressable_name)
    k.run(
        win.tag({ tag = "+" .. tag, window = id }),
        win.fullscreen_state({ internal = 0, client = 0, window = id }))()
    if w.group then hl.dispatch(win.move({ out_of_group = true, window = id })) end
    k.run(
        win.float({ action = "enable", window = id }),
        win.resize({ x = 640, y = 360, window = id }),
        win.move({ direction = side, window = id }),
        win.move({ direction = "up", window = id }),
        win.pin({ action = "enable", window = id }))()
end

local function put_back(w, tag)
    local id = "address:" .. w.address
    local float, stacked, peers, internal, client, x, y, width, height, ws = tag:match(PATTERN)
    k.run(
        win.tag({ tag = "-" .. tag, window = id }),
        win.pin({ action = "disable", window = id }),
        win.move({ workspace = ws, window = id }),
        dsp.focus({ window = id }))()
    if float == "1" then
        k.run(
            win.resize({ x = tonumber(width), y = tonumber(height), window = id }),
            win.move({ x = tonumber(x), y = tonumber(y), window = id }))()
    else
        hl.dispatch(win.float({ action = "disable", window = id }))
    end
    if stacked == "1" and not stack.rejoin(w, peers) and (float == "1" or not stack.join(w)) then
        hl.dispatch(dsp.group.toggle({ window = id }))
    end
    if internal ~= "0" or client ~= "0" then
        hl.dispatch(win.fullscreen_state({ internal = tonumber(internal), client = tonumber(client), window = id }))
    end
    -- Last, so it measures the window as it was left.
    if w.xwayland then hl.dispatch(dsp.exec_cmd("~/.config/hypr/scripts/pip-measure.sh " .. w.address)) end
end

function M.toggle(side)
    local w, tag = pinned()
    if w then return put_back(w, tag) end
    w = hl.get_active_window()
    if w then pin(w, side) end
end

return M
