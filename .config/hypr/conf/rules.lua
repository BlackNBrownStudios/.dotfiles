-- Window rules. match fields are regexes; each rule is named so `hyprctl` errors point here.
local stack = require("conf.stack")

local function rule(name, match, effects)
    effects.name  = name
    effects.match = match
    hl.window_rule(effects)
end

local function floating(name, class, w, h)
    rule(name, { class = "^(" .. class .. ")$" }, { float = true, size = { w, h }, center = true })
end

-- Popups launched by binds and the pin leader.
floating("floating-term", "floating-term", 720, 460)
floating("control-menu",  "control-menu",  1400, 820)
floating("storage-term",  "storage-term",  1100, 760)
floating("oculante",      "oculante",      1400, 900)
rule("keys", { class = "^(keys)$" }, { fullscreen = true })

-- Home workspaces.
rule("kitty-ws1",    { class = "^(kitty)$" },                     { workspace = "1" })
rule("firefox-ws2",  { class = "^(firefox)$" },                   { workspace = "2" })
rule("freerdp-ws4",  { class = "^(com\\.freerdp\\.client\\.sdl3)$" }, { workspace = "4" })
-- The Mac remote screen lives on 5: RustDesk (class Rustdesk under XWayland), or VNC.
rule("mac-remote-ws5", { class = "^([Rr]ustdesk|Vncviewer)$" },   { workspace = "5" })
rule("chat-ws8",     { class = "^(slack|discord|[Ss]potify|REAPER)$" }, { workspace = "8" })
rule("chat-group",   { class = "^(slack|discord|[Ss]potify|REAPER)$", float = false }, { group = "set" })
rule("unityhub-ws9", { class = "^([Uu]nity[Hh]ub)$" },            { workspace = "9" })
rule("unity-tiled-ws3", { class = "^([Uu]nity([Hh]ub)?-.*)$", float = false }, { workspace = "3" })
rule("unity-ws3",    { class = "^([Uu]nity)$" },                  { workspace = "3 silent" })
rule("scrcpy-ws7",   { class = "^(scrcpy)$" },                    { workspace = "7", group = "barred" })

-- Remote screens draw fully opaque: decoration's 0.9/0.8 window opacity lets the 4-pass blur
-- show through, which smears the remote desktop.
rule("remote-screen-opaque", { class = "^([Rr]ustdesk|com\\.freerdp\\.client\\.sdl3|Vncviewer|scrcpy|com\\.moonlight_stream\\.Moonlight)$" }, { opaque = true })

-- Steam on 9, games on 10 (Super+0); each takes you there. Steam's floating dialogs and toasts
-- stay on the focused workspace, so a friend-online popup never pulls you away. Proton and
-- Steam-launched games map as steam_app_<appid>; a standalone game has no shared class, so it is
-- caught only when it sets the Wayland content type to game.
rule("steam-ws9",       { class = "^(steam)$", float = false }, { workspace = "9" })
rule("steam-game-ws10", { class = "^(steam_app_.+)$" },         { workspace = "10" })
rule("game-ws10",       { content = "game" },                   { workspace = "10" })
-- Games open as tabs of one stack, never over what is there: a game's own maximize and fullscreen
-- requests are ignored, and Super+F still works. Popups float, so they match neither rule.
rule("steam-game-stack", { class = "^(steam_app_.+)$", float = false },
    { group = "set", suppress_event = "maximize fullscreen" })
-- WoW would open floating: its rule tiles it, and no_max_size keeps it tiled when it opens with a
-- largest size below the tile's, which Hyprland otherwise floats again. It also asks X11 for its old full size each time it gains focus, and
-- Hyprland grants that to any floating X11 window, so a pinned one (Super+Shift+P) would refill
-- the screen. Only the game window: Battle.net's popups share the class and place themselves this way.
rule("wow-stack", { class = "^(steam_app_.+)$", initial_title = "^(World of Warcraft)$" },
    { float = false, no_max_size = true, group = "set", suppress_event = "maximize fullscreen x11configurerequest" })
-- Hyprland adds a new window to a stack only when that stack has the focus.
hl.on("window.open", function(w)
    if w and w.class:match("^steam_app_.") and not w.floating then stack.join(w) end
end)

-- The kblab panel (kblab-app): every Chromium app window of its kblab profile, app id
-- chrome-<host>__<path>-kblab, drops into special:kblab, stacked in one group.
rule("kblab-panel", { class = "^(chrome-.+-kblab)$" },                 { workspace = "special:kblab" })
rule("kblab-group", { class = "^(chrome-.+-kblab)$", float = false }, { group = "set" })
-- kblab-app's view is a workspace rule it adds at runtime, keyed in these globals; each config
-- load clears them, so the next show sets the view's rule again.
KBLAB_VIEW, KBLAB_VIEW_KEY = nil, nil

-- Automation windows land on 7 without stealing focus.
local quiet = function() return { workspace = "7", no_initial_focus = true, suppress_event = "activate" } end
rule("playwright-ws7", { class = "^(chromium|Chromium|chrome|Chrome|google-chrome|Google-chrome)$", title = ":.*Playwright.*" }, quiet())
rule("firefox-default-ws7", { class = "^(firefox-default)$" }, quiet())
rule("emulator-ws7", { class = "^([Ee]mulator(64)?(-arm)?|qemu-system)$" }, quiet())
