-- hypr-lua-dump.lua <config-dir> <binds|registry|rules|press|open> [keys] [window] [others]: load the real Hyprland Lua config under
-- plain Lua with a stub `hl`, so tests read what it declares without a running Hyprland.
--   binds     every hl.bind call as submap<TAB>keys<TAB>description, in call order
--   rules     every hl.window_rule as name<TAB>match (key=value, sorted)<TAB>workspace<TAB>other
--             effects (key=value, sorted), in call order
--   registry  hypr_binds_json(), the registry hypr-binds reads over `hyprctl repl`
--   press     what the global bind on [keys] dispatches, one call per line, with [window], a Lua
--             table, as the focused window and [others], a list of them, as the rest; a window's
--             group:add(w) prints as "group:add <address> to the stack of <address>"
--   open      what opening [window] with [others] there dispatches, in the same form
-- Any hl.* not stubbed below is a no-op that returns a value describing itself.
local dir, mode = arg[1], arg[2]
package.path = dir .. "/?.lua;" .. package.path

local function show(v)
    if type(v) ~= "table" then return tostring(v) end
    local kv = {}
    for k, x in pairs(v) do kv[#kv + 1] = k .. "=" .. tostring(x) end
    table.sort(kv)
    return table.concat(kv, " ")
end

local function stub(path)
    return setmetatable({}, {
        __index = function(t, k)
            local v = stub(path .. "." .. k)
            rawset(t, k, v)
            return v
        end,
        __call = function(_, a) return a == nil and path or path .. " " .. show(a) end,
    })
end

hl = stub("hl")
local submap, out, rules, actions, events = "", {}, {}, {}, {}
hl.on = function(event, fn) events[event] = fn end
hl.dispatch = print
hl.bind = function(keys, action, opts)
    if submap == "" then actions[keys] = action end
    out[#out + 1] = table.concat({ submap, keys, (opts or {}).description or "" }, "\t")
end
hl.window_rule = function(r)
    local m = {}
    for k, v in pairs(r.match or {}) do m[#m + 1] = k .. "=" .. tostring(v) end
    table.sort(m)
    local e = {}
    for k, v in pairs(r) do
        if k ~= "name" and k ~= "match" and k ~= "workspace" then e[#e + 1] = k .. "=" .. tostring(v) end
    end
    table.sort(e)
    rules[#rules + 1] = table.concat({ r.name or "", table.concat(m, " "), r.workspace or "", table.concat(e, " ") }, "\t")
end
hl.define_submap = function(name, a, b)
    local outer = submap
    submap = name
    ;(b or a)()
    submap = outer
end

-- conf/theme.lua is rendered by theme-switch and gitignored, so a fresh clone (CI) has none;
-- the colors do not matter to a bind dump.
local theme = io.open(dir .. "/conf/theme.lua")
if theme then
    theme:close()
else
    package.preload["conf.theme"] = function() return setmetatable({}, { __index = function() return "00000000" end }) end
end

dofile(dir .. "/hyprland.lua")

if mode == "binds" then
    for _, l in ipairs(out) do print(l) end
elseif mode == "registry" then
    print(hypr_binds_json())
elseif mode == "rules" then
    for _, l in ipairs(rules) do print(l) end
elseif mode == "press" or mode == "open" then
    local function value(code) return assert(load("return " .. (code or "nil")))() end
    local window, all = value(arg[4]), value(arg[5]) or {}
    if window then table.insert(all, 1, window) end
    for _, w in ipairs(all) do
        if w.group then w.group.add = function(_, added) print("group:add " .. added.address .. " to the stack of " .. w.address) end end
    end
    hl.get_active_window = function() return window end
    hl.get_windows = function(filter)
        local hits = {}
        for _, w in ipairs(all) do
            local f = filter or {}
            if (f.floating == nil or f.floating == w.floating)
                and (f.workspace == nil or f.workspace == w.workspace.addressable_name) then hits[#hits + 1] = w end
        end
        return hits
    end
    hl.get_window = function(selector)
        for _, w in ipairs(all) do if "address:" .. w.address == selector then return w end end
    end
    if mode == "open" then events["window.open"](window)
    else assert(actions[arg[3]], "no global bind on " .. tostring(arg[3]))() end
else
    io.stderr:write("usage: hypr-lua-dump.lua <config-dir> <binds|registry|rules|press|open> [keys] [window] [others]\n")
    os.exit(2)
end
