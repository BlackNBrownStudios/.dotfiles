#!/usr/bin/env bats
# hypr-trace (.local/bin/hypr-trace): each workspace switch gets the bind, script, dispatch or window
# event that fired it. No Hyprland is involved: a fake socket2 serves the events, a stub hyprctl takes
# the repl calls, and the hook Lua runs under plain Lua against a fake `hl`. Built to pin the WoW pull
# to workspace 10 (hc-2377).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  TRACE="$BATS_TEST_DIRNAME/../../.local/bin/hypr-trace"
  export HOME="$BATS_TEST_TMPDIR/home" XDG_RUNTIME_DIR="$BATS_TEST_TMPDIR/run" HYPRLAND_INSTANCE_SIGNATURE=fake
  export STUB_LOG="$BATS_TEST_TMPDIR/hyprctl.log"
  mkdir -p "$HOME" "$XDG_RUNTIME_DIR/hypr/fake" "$BATS_TEST_TMPDIR/bin"
  # The repl calls each land in their own file, so a test can run the Lua that was sent.
  cat >"$BATS_TEST_TMPDIR/bin/hyprctl" <<'EOF'
#!/usr/bin/env bash
if [ "$1" = repl ]; then
  n=$(find "$BATS_TEST_TMPDIR" -maxdepth 1 -name 'repl-*.lua' | wc -l)
  printf '%s\n' "$2" >"$BATS_TEST_TMPDIR/repl-$((n + 1)).lua"
  case "$2" in *'return "on"'*) cp -r "$XDG_RUNTIME_DIR/hypr-trace/bin" "$BATS_TEST_TMPDIR/shim"; echo on ;; *) echo off ;; esac
else
  printf '%s\n' "$*" >>"$STUB_LOG"
fi
EOF
  printf '#!/bin/sh\nprintf "Super+0\\tworkspace 10\\tworkspace\\t10\\nSuper+Shift+0\\tsend the window to workspace 10\\tmovetoworkspace\\t10\\nSuper+1\\tworkspace 1\\tworkspace\\t1\\n"\n' \
    >"$BATS_TEST_TMPDIR/bin/hypr-binds"
  chmod +x "$BATS_TEST_TMPDIR/bin/"*
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

# feed <epoch> <event> ...: stamped lines, as record hands them to annotate.
feed() {
  while [ $# -gt 0 ]; do printf '%s\t%s\t%s\n' "$1" "t$1" "$2"; shift 2; done
}

@test "a key press in the same breath as the switch names the binds that target that workspace" {
  run "$TRACE" annotate < <(feed 100.000 'custom>>hypr-trace>>key' 100.001 'workspace>>10' 100.001 'workspacev2>>10,10')
  assert_success
  assert_line --index 0 $'t100.000\ttrace>>key'
  assert_line --index 1 $'t100.001\tworkspace>>10\tbind Super+0, Super+Shift+0 (key press 1 ms before)'
  assert_line --index 2 $'t100.001\tworkspacev2>>10,10'
}

@test "a script's caller line names the script, even after a key press" {
  run "$TRACE" annotate < <(feed 100.000 'custom>>hypr-trace>>key' 100.020 'custom>>hypr-trace>>caller ~/.local/bin/wow-focus' \
    100.023 'custom>>hypr-trace>>dispatch focus' 100.023 'workspace>>10')
  assert_line --index 3 $'t100.023\tworkspace>>10\tscript ~/.local/bin/wow-focus (3 ms before)'
}

@test "an openwindow that Hyprland sends right after the switch names it as a window event" {
  run "$TRACE" annotate < <(feed 100.000 'workspace>>2' 100.000 'workspacev2>>2,2' 100.001 'openwindow>>563e,2,hc2414probe,Alacritty' 100.200 'activewindow>>x,y')
  assert_line --index 0 $'t100.000\tworkspace>>2\twindow openwindow>>563e,2,hc2414probe,Alacritty (with the switch)'
  assert_line --index 1 $'t100.000\tworkspacev2>>2,2'
  assert_line --index 2 $'t100.001\topenwindow>>563e,2,hc2414probe,Alacritty'
  assert_line --index 3 $'t100.200\tactivewindow>>x,y'
}

@test "an urgent window just before the switch names it" {
  run "$TRACE" annotate < <(feed 100.000 'urgent>>563e' 100.004 'workspace>>10')
  assert_line --index 1 $'t100.004\tworkspace>>10\twindow urgent>>563e (4 ms before)'
}

@test "markers that arrive while a switch is held do not change its trigger" {
  run "$TRACE" annotate < <(feed 100.000 'custom>>hypr-trace>>dispatch focus' 100.000 'workspace>>2' \
    100.004 'custom>>hypr-trace>>caller /tmp/pull.sh' 100.007 'custom>>hypr-trace>>dispatch focus' 100.007 'workspace>>10')
  assert_line --index 1 $'t100.000\tworkspace>>2\tdispatch focus (0 ms before, no named caller)'
  assert_line --index 4 $'t100.007\tworkspace>>10\tscript /tmp/pull.sh (3 ms before)'
}

@test "an openwindow with the switch beats a script that ran long before it" {
  run "$TRACE" annotate < <(feed 100.000 'custom>>hypr-trace>>caller /tmp/pull.sh' 100.003 'custom>>hypr-trace>>dispatch focus' \
    100.480 'workspace>>2' 100.481 'openwindow>>563e,2,hc2414probe,Alacritty')
  assert_line --index 2 $'t100.480\tworkspace>>2\twindow openwindow>>563e,2,hc2414probe,Alacritty (with the switch)'
}

@test "a dispatch with no caller and no key names the dispatcher: a daemon or a shell started before the trace" {
  run "$TRACE" annotate < <(feed 100.000 'custom>>hypr-trace>>key' 101.500 'custom>>hypr-trace>>dispatch focus' 101.500 'workspace>>10')
  assert_line --index 2 $'t101.500\tworkspace>>10\tdispatch focus (0 ms before, no named caller)'
}

@test "a switch with nothing just before it says none: a key press or a dispatch long before is not its trigger" {
  run "$TRACE" annotate < <(feed 100.000 'custom>>hypr-trace>>key' 100.100 'custom>>hypr-trace>>dispatch exec_cmd' 100.400 'workspace>>10')
  assert_line --index 2 $'t100.400\tworkspace>>10\tnone'
}

@test "a key press older than a window event loses to the window event" {
  run "$TRACE" annotate < <(feed 100.000 'custom>>hypr-trace>>key' 100.005 'openwindow>>563e,10,steam_app_0,World of Warcraft' 100.010 'workspace>>10')
  assert_line --index 2 $'t100.010\tworkspace>>10\twindow openwindow>>563e,10,steam_app_0,World of Warcraft (5 ms before)'
}

@test "a key press newer than a dispatch that changed nothing names the bind" {
  run "$TRACE" annotate < <(feed 100.000 'custom>>hypr-trace>>dispatch focus' 100.013 'custom>>hypr-trace>>key' 100.013 'workspace>>10')
  assert_line --index 2 $'t100.013\tworkspace>>10\tbind Super+0, Super+Shift+0 (key press 0 ms before)'
}

@test "a Lua function bind that dispatches after its key reads as that bind" {
  run "$TRACE" annotate < <(feed 100.000 'custom>>hypr-trace>>key' 100.001 'custom>>hypr-trace>>dispatch workspace.move' 100.002 'workspace>>1')
  assert_line --index 2 $'t100.002\tworkspace>>1\tbind Super+1 (key press 2 ms before, then dispatch workspace.move)'
}

@test "record reads the fake socket, installs the hooks, annotates, and removes the hooks on exit" {
  local sock="$XDG_RUNTIME_DIR/hypr/fake/.socket2.sock" ready="$BATS_TEST_TMPDIR/ready"
  printf '%s\n' 'custom>>hypr-trace>>key' 'workspace>>10' 'openwindow>>563e,10,steam_app_0,World of Warcraft' >"$BATS_TEST_TMPDIR/events"
  mkfifo "$ready"
  # Serves the events to the first client and closes; "ready" says it listens, so no wait is guessed.
  python3 -I -c '
import socket, sys
s = socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(1)
print("ready", flush=True)
c, _ = s.accept(); c.sendall(open(sys.argv[2], "rb").read()); c.close()' "$sock" "$BATS_TEST_TMPDIR/events" >"$ready" &
  read -r _ <"$ready"
  run "$TRACE" -t 20 -o "$BATS_TEST_TMPDIR/out"
  assert_success
  assert_line --partial $'workspace>>10\tbind Super+0, Super+Shift+0 (key press'
  assert_line --partial 'openwindow>>563e,10,steam_app_0,World of Warcraft'
  run grep -c 'workspace>>10' "$BATS_TEST_TMPDIR/out"
  assert_output 1
  run grep -c 'return "on"' "$BATS_TEST_TMPDIR/repl-1.lua"
  assert_output 1
  run grep -c 'return "off"' "$BATS_TEST_TMPDIR/repl-2.lua"
  assert_output 1
  assert [ ! -e "$XDG_RUNTIME_DIR/hypr-trace" ]
}

@test "the hooks emit a key press with no key code, mark each dispatch, and come out whole" {
  local sock="$XDG_RUNTIME_DIR/hypr/fake/.socket2.sock" ready="$BATS_TEST_TMPDIR/ready"
  : >"$BATS_TEST_TMPDIR/events"
  mkfifo "$ready"
  python3 -I -c '
import socket, sys
s = socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(1)
print("ready", flush=True)
c, _ = s.accept(); c.close()' "$sock" >"$ready" &
  read -r _ <"$ready"
  run "$TRACE" -t 20
  assert_success
  run lua - "$BATS_TEST_TMPDIR/repl-1.lua" "$BATS_TEST_TMPDIR/repl-2.lua" <<'EOF'
local out = {}
local function D(name, ev) return setmetatable({ name = name, ev = ev }, { __tostring = function() return "HL.Dispatcher(" .. name .. ")" end }) end
local real = function(d) out[#out + 1] = d.ev and ("event " .. d.ev) or ("ran " .. d.name) end
local cb
hl = {
  dsp = { event = function(s) return D("event", s) end },
  dispatch = real,
  env = function(k, v) out[#out + 1] = "env " .. k .. "=" .. v end,
  on = function(name, f) cb = f; return { remove = function() out[#out + 1] = "removed " .. name end } end,
}
os.getenv = function() return "/usr/bin" end
local function run(file) local f = io.open(file); local s = f:read("a"); f:close(); return assert(load(s))() end
local on = run(arg[1]); out[#out + 1] = on
cb(38, 123456, 1)            -- a press of key code 38
cb(38, 123460, 0)            -- its release
hl.dispatch(D("focus"))
hl.dispatch(hl.dsp.event("other"))
local off = run(arg[2]); out[#out + 1] = off
out[#out + 1] = tostring(hl.dispatch == real)
print(table.concat(out, "\n"))
EOF
  assert_success
  assert_output "env PATH=$XDG_RUNTIME_DIR/hypr-trace/bin:/usr/bin
on
event hypr-trace>>key
event hypr-trace>>dispatch focus
ran focus
event other
removed input.keyboard.key
env PATH=/usr/bin
off
true"
}

@test "the shim names the script that called hyprctl dispatch, then runs the real dispatch" {
  local sock="$XDG_RUNTIME_DIR/hypr/fake/.socket2.sock" ready="$BATS_TEST_TMPDIR/ready"
  mkfifo "$ready"
  python3 -I -c '
import socket, sys
s = socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(1)
print("ready", flush=True)
c, _ = s.accept(); c.close()' "$sock" >"$ready" &
  read -r _ <"$ready"
  run "$TRACE" -t 20
  assert_success
  printf '#!/bin/sh\nhyprctl dispatch "hl.dsp.focus({ workspace = 10 })"\nhyprctl -j clients\n' >"$HOME/wow-pull.sh"
  chmod +x "$HOME/wow-pull.sh"
  PATH="$BATS_TEST_TMPDIR/shim:$PATH" "$HOME/wow-pull.sh"
  run cat "$STUB_LOG"
  assert_output 'dispatch hl.dsp.event("hypr-trace>>caller ~/wow-pull.sh")
dispatch hl.dsp.focus({ workspace = 10 })
-j clients'
}

@test "off removes the hooks a killed run left" {
  mkdir -p "$XDG_RUNTIME_DIR/hypr-trace/bin"
  run "$TRACE" off
  assert_success
  assert_output "hypr-trace: hooks removed"
  run grep -c 'HYPR_TRACE = nil' "$BATS_TEST_TMPDIR/repl-1.lua"
  assert_output 1
  assert [ ! -e "$XDG_RUNTIME_DIR/hypr-trace" ]
}
