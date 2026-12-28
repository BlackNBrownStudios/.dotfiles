-- hypr-lua-dump.lua <config-dir> <binds|registry|rules|press> [keys] [window]: load the real Hyprland Lua config under
-- plain Lua with a stub `hl`, so tests read what it declares without a running Hyprland.
--   binds     every hl.bind call as submap<TAB>keys<TAB>description, in call order
--   rules     every hl.window_rule as name<TAB>match (key=value, sorted)<TAB>workspace<TAB>other
--             effects (key=value, sorted), in call order
--   registry  hypr_binds_json(), the registry hypr-binds reads over `hyprctl repl`
--   press     what the global bind on [keys] dispatches, one call per line, with [window], a Lua
--             table, as the focused window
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
local submap, out, rules, actions = "", {}, {}, {}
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
elseif mode == "press" then
    local window = assert(load("return " .. (arg[4] or "nil")))()
    hl.get_active_window = function() return window end
    assert(actions[arg[3]], "no global bind on " .. tostring(arg[3]))()
else
    io.stderr:write("usage: hypr-lua-dump.lua <config-dir> <binds|registry|rules|press> [keys] [window]\n")
    os.exit(2)
end
