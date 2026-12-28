-- The pin leader: Super+A opens a which-key tree of submaps, each drawn by
-- ~/.config/waybar/pin-hint.sh from its described binds (`hyprctl binds -j`).
-- A leaf runs its command, closes the hint and leaves the tree; a branch opens its
-- child's hint and submap; Escape goes back one level and q leaves.
-- Every bind in the tree is dont_inhibit, so it works over a shortcut-inhibiting client.
local k = require("conf.keys")
local dsp = hl.dsp
local HINT = "~/.config/waybar/pin-hint.sh "

-- Leaving the leader: close the hint, then drop back to the global binds.
local function leave(...)
    local steps = { ... }
    steps[#steps + 1] = dsp.exec_cmd(HINT .. "close")
    steps[#steps + 1] = dsp.submap("reset")
    return k.run(table.unpack(steps))
end
local BIN = "$HOME/.local/bin/"
local through = { dont_inhibit = true }

-- The hint's name for a submap: "main" for pinbar, X for pinbar-X.
local function hint(sm)
    return HINT .. (sm == "pinbar" and "main" or sm:gsub("^pinbar%-", ""))
end

local function open(sm)
    return k.run(dsp.exec_cmd(hint(sm)), dsp.submap(sm))
end

local function leaf(key, desc, cmd)
    k.bind(key, desc, leave(dsp.exec_cmd(cmd)),
        "exec " .. cmd, through)
end

local function branch(key, desc, sm)
    k.bind(key, desc, open(sm), "submap " .. sm, through)
end

local function exits(parent)
    if parent then
        k.bind("escape", "back", open(parent), "submap " .. parent, through)
    else
        k.bind("escape", "exit", leave(), "submap reset", through)
    end
    k.bind("q", "exit", leave(), "submap reset", through)
end

local function float(cmd) return "kitty --class floating-term -e " .. cmd end
local function paused(script) return float("sh -c '" .. script .. " ; echo ; read -r _'") end

-- The bar's panels by key (Super+A b; docs/desk.md, "Panel keys"): a custom/* chip opens its
-- dropdown, anything else is a Noctalia panel id and its context. While the submap is open
-- each of these chips shows its key in the bar.
local PANELS = {
    { "u", "needs you", "custom/needs" },
    { "z", "fleet switch", "custom/fleet-switch" },
    { "h", "health", "custom/health" }, { "j", "providers", "custom/providers" },
    { "f", "machines up", "custom/fleet" },
    { "e", "inbox", "custom/chain-inbox" }, { "p", "projects", "custom/projects" },
    { "d", "queue", "custom/chain-queued" }, { "a", "sessions", "custom/chain-running" },
    { "c", "ci", "custom/ci" }, { "g", "done", "custom/chain-done" },
    { "t", "timebox", "custom/timebox" }, { "w", "webcam", "custom/webcam" },
    { "x", "passthrough", "custom/passthrough" }, { "r", "printer", "custom/printer" },
    { "l", "load", "custom/load" }, { "s", "storage", "custom/storage" },
    { "n", "notifications", "custom/notify" },
    { "space", "control center", "control-center" }, { "v", "audio", "control-center audio" },
    { "i", "network", "control-center network" }, { "b", "bluetooth", "control-center bluetooth" },
    { "m", "media", "control-center media" }, { "k", "calendar", "control-center calendar" },
    { "o", "session", "session" }, { "y", "tray", "tray-drawer" },
}
local letters = {}
for _, p in ipairs(PANELS) do
    if p[3]:match("^custom/") then letters[#letters + 1] = p[3] .. "=" .. p[1] end
end
local LETTERS_ON = BIN .. "desk panel letters '" .. table.concat(letters, " ") .. "'"

-- Entry: Super+A, and Ctrl+Shift+A for when a client grabs Super.
k.bind("SUPER + A", "pin leader", open("pinbar"), "submap pinbar")
k.bind("CTRL + SHIFT + A", "pin leader", open("pinbar"), "submap pinbar", through)

k.submap("pinbar", function()
    leaf("space", "control menu", "kitty --class control-menu -e $HOME/.local/bin/control-menu")
    leaf("p", "toggle the pin bar", "~/.config/waybar/pin.sh toggle")
    branch("a", "agents >", "pinbar-agents")
    branch("k", "keys >", "pinbar-keys")
    branch("t", "timebox >", "pinbar-timebox")
    branch("i", "inputs >", "pinbar-input")
    branch("g", "guitar >", "pinbar-guitar")
    branch("m", "machine mode >", "pinbar-mode")
    branch("u", "utils >", "pinbar-utils")
    branch("s", "settings >", "pinbar-settings")
    branch("d", "desk parts >", "pinbar-desk")
    branch("l", "kblab panel >", "pinbar-kblab")
    k.bind("b", "bar panels >", k.run(dsp.exec_cmd(LETTERS_ON), dsp.exec_cmd(hint("pinbar-panels")),
        dsp.submap("pinbar-panels")), "submap pinbar-panels", through)
    exits(nil)
end)

-- Each of its own ways out (a key, Escape, q) clears the letters from the chips.
k.submap("pinbar-panels", function()
    local off = dsp.exec_cmd(BIN .. "desk panel letters off")
    for _, p in ipairs(PANELS) do
        local cmd = "out=$(" .. BIN .. "desk panel " .. p[3] .. ' 2>&1) || notify-send -t 3000 desk "$out"'
        k.bind(p[1], p[2], leave(off, dsp.exec_cmd(cmd)), "exec " .. cmd, through)
    end
    k.bind("escape", "back", k.run(off, dsp.exec_cmd(hint("pinbar")), dsp.submap("pinbar")), "submap pinbar", through)
    k.bind("q", "exit", leave(off), "submap reset", through)
end)

k.submap("pinbar-agents", function()
    leaf("a", "agent panel", BIN .. "tmx popup " .. BIN .. "agent-panel")
    leaf("w", "all sessions", BIN .. "tmx popup " .. BIN .. "tmx pick")
    leaf("c", "scratch claude", "$HOME/.local/src/tmux/scratch.sh popup")
    leaf("n", "pick a page", BIN .. "tmx popup " .. BIN .. "kblab notify pick")
    leaf("o", "open the newest page", BIN .. "kblab notify open")
    leaf("h", "triage the newest page", BIN .. "kblab notify triage")
    exits("pinbar")
end)

-- The kblab panel (`kblab site`): a section opens or focuses its window, by the name sites.conf
-- gives its address; a view sets the panel's geometry (views.conf).
k.submap("pinbar-kblab", function()
    for _, l in ipairs({ { "k", "overview" }, { "w", "work" }, { "a", "agents" }, { "o", "ops" } }) do
        leaf(l[1], l[2], BIN .. "kblab site open " .. l[2])
    end
    for _, l in ipairs({ { "s", "side" }, { "e", "wide" }, { "f", "full" } }) do
        leaf(l[1], "view: " .. l[2], BIN .. "kblab site view " .. l[2])
    end
    exits("pinbar")
end)

k.submap("pinbar-keys", function()
    for _, l in ipairs({ { "a", "all keys", "all" }, { "h", "hyprland keys", "hypr" },
                         { "t", "tmux keys", "tmux" }, { "n", "nvim keys", "nvim" } }) do
        leaf(l[1], l[2], "kitty --class keys -e " .. BIN .. "keys " .. l[3])
    end
    exits("pinbar")
end)

-- The inputs and their keys are the audio repo's inputs.conf, the list the input chip reads
-- ("key|bar|label|source" per line; AUDIO_INPUTS moves it, as for audio_input.sh). No list (the
-- laptop): no leaves. A changed list shows on the next config reload.
local INPUTS = os.getenv("AUDIO_INPUTS")
    or (os.getenv("XDG_CONFIG_HOME") or (os.getenv("HOME") .. "/.config")) .. "/audio/inputs.conf"

k.submap("pinbar-input", function()
    local f = io.open(INPUTS, "r")
    if f then
        for line in f:lines() do
            local key, label = line:match("^%s*([^#|%s][^|]*)|[^|]*|([^|]*)|")
            if key == "q" or key == "escape" then -- exits() owns these
                pcall(hl.notification.create, { text = INPUTS .. ": key " .. key .. " is the leader's own, input skipped", timeout = 10000, icon = "warning" })
            elseif key then
                leaf(key, label, "~/.config/waybar/audio_input.sh set " .. key)
            end
        end
        f:close()
    end
    exits("pinbar")
end)

-- The guitar sound in the open REAPER: the Boss Katana or the amp sims. guitar-mode is the audio
-- repo's bin/guitar-mode, linked by its install.sh; its answer, or why REAPER did not switch,
-- comes back as a notification, since a keybind has no terminal. No link (the laptop): no
-- leaves, as for INPUTS; a new link shows on the next config reload.
local GUITAR_MODE = (os.getenv("XDG_CONFIG_HOME") or (os.getenv("HOME") .. "/.config")) .. "/audio/guitar-mode"

k.submap("pinbar-guitar", function()
    local f = io.open(GUITAR_MODE, "r")
    if f then
        f:close()
        for _, l in ipairs({ { "k", "katana", "katana" }, { "a", "amp sim", "amp-sim" } }) do
            leaf(l[1], l[2], "notify-send -t 4000 guitar \"$(" .. GUITAR_MODE .. " " .. l[3] .. " 2>&1)\"")
        end
    end
    exits("pinbar")
end)

k.submap("pinbar-mode", function()
    for _, l in ipairs({ { "r", "reserved" }, { "s", "shared" }, { "o", "open" }, { "f", "full" } }) do
        leaf(l[1], l[2], BIN .. "kblab setting mode " .. l[2])
    end
    exits("pinbar")
end)

-- Which bar and notifier run (desk, docs/desk.md). desk's own line, or its error (a part
-- not installed), comes back as a notification, since a keybind has no terminal.
k.submap("pinbar-desk", function()
    for _, l in ipairs({
        { "c", "bar", "waybar-classic" }, { "m", "bar", "waybar-modern" }, { "n", "bar", "noctalia" },
        { "d", "notify", "dunst" }, { "s", "notify", "swaync" },
    }) do
        local use = "desk use " .. l[2] .. " " .. l[3]
        leaf(l[1], l[2] .. ": " .. l[3],
            'notify-send -t 3000 desk "$(' .. BIN .. use .. ' 2>&1 || echo "' .. use .. ' failed")"')
    end
    exits("pinbar")
end)

k.submap("pinbar-utils", function()
    leaf("h", "ssh into a host", float("$HOME/.config/waybar/machines.sh pick"))
    leaf("r", "reload the pin", "~/.config/waybar/pin.sh reload")
    branch("y", "sync >", "pinbar-sync")
    branch("g", "git >", "pinbar-git")
    exits("pinbar")
end)

k.submap("pinbar-settings", function()
    for _, l in ipairs({ { "a", "session" }, { "f", "fleet" }, { "t", "timebox" }, { "m", "machines" } }) do
        leaf(l[1], "hide/show " .. l[2], "~/.config/waybar/modules.sh toggle " .. l[2])
    end
    leaf("l", "module list", float("~/.config/waybar/modules.sh menu"))
    leaf("s", "pin size", "~/.config/waybar/pin.sh size")
    exits("pinbar")
end)

local TB = BIN .. "timebox"
local function prompt(question, verb)
    return float("sh -c 'printf \"" .. question .. "\" ; read -r op ; [ -n \"$op\" ] || exit ; "
        .. "printf \"lap [e.g. 25m, blank=default]: \" ; read -r lap ; if [ -n \"$lap\" ] ; then "
        .. TB .. " " .. verb .. " \"$op\" --lap \"$lap\" ; else " .. TB .. " " .. verb .. " \"$op\" ; fi'")
end

k.submap("pinbar-timebox", function()
    leaf("t", "task queue panel", float(BIN .. "timebox-panel"))
    leaf("a", "add a task", float(BIN .. "timebox-panel act add"))
    leaf("d", "done: next task", TB .. " done")
    leaf("l", "load a preset", float(BIN .. "timebox-panel act load"))
    leaf("s", "start an op", prompt("start op: ", "start"))
    leaf("w", "switch op", prompt("switch to op: ", "switch"))
    leaf("m", "toggle sound", 'kblab notify send -t timebox "$(' .. TB .. ' toggle sound)"')
    leaf("b", "toggle flash", 'kblab notify send -t timebox "$(' .. TB .. ' toggle flash)"')
    leaf("p", "pause", TB .. " pause")
    leaf("r", "resume", TB .. " resume")
    leaf("x", "stop all", TB .. " stop --all")
    leaf("o", "status and stats", paused(TB .. " status ; echo ; " .. TB .. " stats"))
    exits("pinbar")
end)

k.submap("pinbar-sync", function()
    leaf("d", "restow dotfiles", paused("cd $HOME/.dotfiles && stow -v . ; echo ; echo [done]"))
    leaf("n", "pull notes", paused("git -C $HOME/.notes pull --ff-only"))
    exits("pinbar-utils")
end)

k.submap("pinbar-git", function()
    leaf("p", "pull dotfiles and notes", paused('for d in $HOME/.dotfiles $HOME/.notes ; do echo "== $d ==" ; git -C "$d" pull --ff-only ; done'))
    leaf("s", "dotfiles git status", paused("git -C $HOME/.dotfiles status"))
    exits("pinbar-utils")
end)
