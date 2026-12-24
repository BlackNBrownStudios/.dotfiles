#!/usr/bin/env bats
# claude-acct move, park and unpark: exit a session's claude and resume it on the account
# with room, in the same pane (move), or exit it and leave a ledger (park) that resumes it
# later (unpark). No tmux server and no real claude: tmux is a stub that plays the pane (it
# "exits" the fake claude when /exit is entered, shows the background-shell dialog when
# asked to, and "starts" a claude when a resume is typed or respawned), and /proc is a
# directory the test writes. The same flow against a real tmux server is
# tests/ui/claude_acct_move.bats, container only.

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  ACCT="$REPO_ROOT/.local/bin/claude-acct"
  ALT="$HOME/.claude-alt"
  REG="$HOME/.claude/sessions"
  export CLAUDE_ACCT_PROC="$SANDBOX/proc" CLAUDE_ACCT_POLL=0.01 CLAUDE_ACCT_MOVE_TIMEOUT=3
  export CLAUDE_ACCT_CONFIG="$SANDBOX/accounts" FIX="$SANDBOX/fx"
  mkdir -p "$REG" "$ALT" "$XDG_CACHE_HOME/claude-acct" "$CLAUDE_ACCT_PROC" "$FIX" "$HOME/wt"
  printf 'main -\nalt %s\n' "$ALT" > "$CLAUDE_ACCT_CONFIG"
  printf '#!/usr/bin/env bash\nexit 22\n' > "$SANDBOX/bin/curl"
  printf '#!/usr/bin/env bash\necho "2.1.0 (Claude Code)"\n' > "$SANDBOX/bin/claude"
  chmod +x "$SANDBOX/bin/curl" "$SANDBOX/bin/claude"
  usage main 30 100
  usage alt 5 10
  write_tmux_stub
  # unpark --all draws on the wake budget (agent_core::wake), which asks fleet-assess: the machine reads OK here.
  printf '#!/usr/bin/env bash\n[ ! -e "$FIX/hot" ] || exit 1\necho OK\n' > "$SANDBOX/bin/fleet-assess"; chmod +x "$SANDBOX/bin/fleet-assess"
}

usage() {
  printf '{"five_hour":{"utilization":%s},"seven_day":{"utilization":%s}}\n' "$2" "$3" \
    > "$XDG_CACHE_HOME/claude-acct/$1.json"
}

# proc <pid> <ppid> [config dir] [argv...] -- a live process
proc() {
  local pid="$1" ppid="$2" dir="${3:-}"
  shift 3 2>/dev/null || shift $#
  mkdir -p "$CLAUDE_ACCT_PROC/$pid"
  echo "$pid (claude) S $ppid $pid $pid 0 -1" > "$CLAUDE_ACCT_PROC/$pid/stat"
  if [ -n "$dir" ]; then printf 'CLAUDE_CONFIG_DIR=%s\0' "$dir"; else printf 'TERM=x\0'; fi > "$CLAUDE_ACCT_PROC/$pid/environ"
  printf '%s\0' claude "$@" > "$CLAUDE_ACCT_PROC/$pid/cmdline"
}

# [QUEUE_ITEM=<slug>] session <server> <name> <pane> <pane pid> <claude pid> <status> [config dir] [argv...]
# The pane is in window $WIN (index; its name is w$WIN) when that is set, as in a hub session
# that holds many claudes, one per window.
session() {
  local server="$1" name="$2" pane="$3" ppid="$4" pid="$5" status="$6" dir="${7:-}"
  shift 7 2>/dev/null || shift $#
  grep -qxF "$name" "$FIX/sessions.$server" 2>/dev/null || echo "$name" >> "$FIX/sessions.$server"
  echo "$pane $ppid${WIN:+ $WIN w$WIN}" >> "$FIX/panes.$server.$name"
  echo "$pid" > "$FIX/claude.pid.$pane"
  [ "$ppid" = "$pid" ] || proc "$ppid" 1 ""
  proc "$pid" "$ppid" "$dir" "$@"
  # A dispatched claude by default (a plain park takes no other); QUEUE_ITEM= is a hand start.
  [ -z "${QUEUE_ITEM-queued}" ] || printf 'AGENT_QUEUE_ITEM=%s\0' "${QUEUE_ITEM-queued}" >> "$CLAUDE_ACCT_PROC/$pid/environ"
  jq -n --argjson pid "$pid" --arg st "$status" --arg cwd "$HOME/wt" \
    '{pid: $pid, sessionId: "sid-1", cwd: $cwd, status: $st}' > "$REG/$pid.json"
  echo "$pid" > "$FIX/claude.pid"
}

# The pane. send-keys Enter after `-l /exit` ends the claude, or shows the dialog when
# $FIX/dialog holds one; a digit picks from it. A typed command (send-keys -l, then Enter) or
# a respawn-pane command "starts" claude: a new pid registered under the same session id,
# on whatever CLAUDE_CONFIG_DIR the command names.
write_tmux_stub() {
  tmux_script <<'STUB'
printf 'tmux %s\n' "$*" >> "$FIX/calls.log"
server=""; [ "$1" = -L ] && { server="$2"; shift 2; }
verb="$1"; shift
target=""; prev=""; last=""
for a in "$@"; do [ "$prev" = -t ] && target="$a"; prev="$a"; last="$a"; done
start_claude() {
  local dir pid=900 cmd="$1"
  case "$cmd" in
    *"env -u CLAUDE_CONFIG_DIR "*) dir="" ;;   # the main account
    *) eval "set -- ${1#*CLAUDE_CONFIG_DIR=}"   # the command's own shell words; the first is the dir
       dir="$1" ;;
  esac
  [ -f "$FIX/wrong-account" ] && dir=$(cat "$FIX/wrong-account")
  mkdir -p "$CLAUDE_ACCT_PROC/$pid"
  printf 'CLAUDE_CONFIG_DIR=%s\0' "$dir" > "$CLAUDE_ACCT_PROC/$pid/environ"
  printf '{"pid":%s,"sessionId":"sid-1","cwd":"x","status":"busy"}\n' "$pid" > "$HOME/.claude/sessions/$pid.json"
  printf '%s\n' "$cmd" > "$FIX/started"
}
end_claude() {
  local pid; pid=$(cat "$FIX/claude.pid.$target" 2>/dev/null || cat "$FIX/claude.pid")
  rm -rf "${CLAUDE_ACCT_PROC:?}/$pid" "$HOME/.claude/sessions/$pid.json" "$FIX/screen"
}
case "$verb" in
  has-session) grep -qxF -- "${target#=}" "$FIX/sessions.$server" 2>/dev/null; exit ;;
  list-panes) t="${target#=}"; cat "$FIX/panes.$server.${t%:}" 2>/dev/null ;;
  list-windows) t="${target#=}"; awk 'NF > 2 { print $3, $4 }' "$FIX/panes.$server.${t%:}" 2>/dev/null ;;
  # $FIX/exit-lag N: after its answer the claude lives N more captures, its dialog still drawn
  capture-pane) cat "$FIX/screen" 2>/dev/null
    if [ -f "$FIX/exiting" ]; then
      n=$(cat "$FIX/exiting"); if [ "$n" -le 1 ]; then rm -f "$FIX/exiting"; end_claude; else echo $((n - 1)) > "$FIX/exiting"; fi
    fi
    exit 0 ;;
  display-message)
    if [ "$last" = '#{pane_in_mode}' ]; then [ -f "$FIX/mode" ] && echo 1 || echo 0; fi
    if [ "$last" = '#{window_index} #{window_name}' ]; then cat "$FIX/window.$target" 2>/dev/null; exit 0; fi   # a test's renumbered window
    if [ "$last" = '#{pane_dead}' ]; then [ -f "$FIX/pane_dead" ] && echo 1 || echo 0; fi
    if [ "$last" = '#{session_created}' ]; then [ -f "$FIX/pane_gone" ] && exit 1; [ -f "$FIX/session_created" ] && cat "$FIX/session_created"; exit 0; fi
    if [ "$last" = '#{session_name}' ]; then
      for f in "$FIX/panes.$server".*; do
        [ -f "$f" ] && grep -q "^$target " "$f" && { echo "${f##*/panes.$server.}"; exit 0; }
      done
      exit 1
    fi
    exit 0 ;;
  send-keys)
    # a pane in a mode takes every key, logged so a test can assert none reached one
    if [ -f "$FIX/mode" ]; then printf '%s\n' "$last" >> "$FIX/mode-keys"; exit 0; fi
    if [ "$2" = -l ] || [ "$3" = -l ]; then printf '%s' "$last" > "$FIX/typed"; exit 0; fi
    case "$last" in
      Enter)
        typed=$(cat "$FIX/typed" 2>/dev/null); : > "$FIX/typed"
        if [ "$typed" = /exit ]; then
          if [ -f "$FIX/dialog" ]; then cp "$FIX/dialog" "$FIX/screen"; else end_claude; fi
        elif [ -n "$typed" ] && [ -f "$FIX/trust" ]; then
          # an account new to the folder asks to trust it first; "No, exit" is the default
          printf '%s' "$typed" > "$FIX/pending"; mv "$FIX/trust" "$FIX/screen"
        elif [ -n "$typed" ]; then start_claude "$typed"
        elif [ -f "$FIX/pending" ] && [ -f "$FIX/down" ]; then
          rm -f "$FIX/screen" "$FIX/down"; start_claude "$(cat "$FIX/pending")"; rm -f "$FIX/pending"
          # the started claude draws its mode footer, when the test gave one
          [ -f "$FIX/ready" ] && cp "$FIX/ready" "$FIX/screen"
        fi ;;
      # Down on the trust prompt moves its cursor from "No, exit" to "Yes"
      Down) touch "$FIX/down"
        grep -qF 'Yes, I trust this folder' "$FIX/screen" 2>/dev/null &&
          printf ' Quick safety check: Is this a project you created or one you trust?\n   No, exit\n \xe2\x9d\xaf Yes, I trust this folder\n' > "$FIX/screen" ;;
      [0-9]) if [ "$last" = "$(cat "$FIX/bg-option" 2>/dev/null)" ]; then
               if [ -f "$FIX/exit-lag" ]; then cp "$FIX/exit-lag" "$FIX/exiting"; else end_claude; fi
             fi ;;
    esac ;;
  # copy-mode -q leaves any mode, unless the test made it stick
  copy-mode) [ "$1" = -q ] && [ ! -f "$FIX/mode-stuck" ] && rm -f "$FIX/mode"; exit 0 ;;
  respawn-pane) start_claude "$last" ;;
esac
exit 0
STUB
}

q() { printf %q "$1"; }

# socket <server> -- a socket file where tmux_servers_all looks; nothing listens on it
socket() {
  mkdir -p "$TMUX_TMPDIR/tmux-$(id -u)"
  unix_sock "$TMUX_TMPDIR/tmux-$(id -u)/$1"
}

# Not `calls`: the sandbox helper defines that one, over the fixture dir the stock stubs use.
tmux_calls() { cat "$FIX/calls.log"; }
# parked_files -> what the park dir holds besides its .lock.<session> files: ledgers and any temp file left
parked_files() { ls -A "$HOME/.agent/parked" | grep -v "^\.lock\." || true; }


@test "a claude under the pane's shell is exited and resumed there, on the account with room" {
  session lab agent-1 %5 100 101 idle "" --permission-mode bypassPermissions 'old brief'
  run "$ACCT" move agent-1 --server lab
  assert_success
  assert_output --partial 'from main to alt (5h 5%, 7d 10%)'
  assert_output --partial 'claude-acct: moved agent-1 to alt: claude 900, busy'
  assert_called 'agent-notify -p low -t park: agent-1 moved from main to alt (by '
  run tmux_calls
  assert_line 'tmux -L lab send-keys -t %5 Escape'
  assert_line 'tmux -L lab send-keys -t %5 -l /exit'
  refute_output --partial 'remain-on-exit'
  refute_output --partial 'respawn-pane'
  run cat "$FIX/started"
  assert_output --partial "cd $(q "$HOME/wt") && CLAUDE_CONFIG_DIR=$(q "$ALT") claude --permission-mode bypassPermissions --resume sid-1 This\ session\ was\ moved\ from\ the\ main\ Claude\ account\ to\ alt"
  refute_output --partial 'old brief'
  refute_output --partial 'background\ shells'
}

@test "a claude that is the pane's own process is respawned in a pane held open" {
  QUEUE_ITEM= session lab agent-2 %7 200 200 idle "" --model opus
  run "$ACCT" move agent-2 --server lab
  assert_success
  run tmux_calls
  assert_line 'tmux -L lab set-option -p -t %7 remain-on-exit on'
  assert_line --partial "tmux -L lab respawn-pane -t %7 -c $HOME/wt CLAUDE_CONFIG_DIR=$(q "$ALT") claude --model opus --resume sid-1"
  assert_line 'tmux -L lab set-option -p -u -t %7 remain-on-exit'
  # held open before the exit, released after the respawn
  local on exit respawn off
  on=$(grep -n 'remain-on-exit on' "$FIX/calls.log" | cut -d: -f1)
  exit=$(grep -n -- '-l /exit' "$FIX/calls.log" | cut -d: -f1)
  respawn=$(grep -n respawn-pane "$FIX/calls.log" | cut -d: -f1)
  off=$(grep -n 'remain-on-exit$' "$FIX/calls.log" | cut -d: -f1)
  (( on < exit && exit < respawn && respawn < off ))
}

@test "a respawned pane claude keeps its queue item and the launch env, and drops a parent Claude session's identity" {
  # The pane ran no rc file: fleet-dispatch's launch line carried these, and a respawn without them
  # exports no cost and loses the item.
  session lab agent-2 %7 200 200 idle "" --model opus
  printf 'AGENT_QUEUE_ITEM=fix-menu\0' > "$CLAUDE_ACCT_PROC/200/environ"
  mkdir -p "$HOME/.config/shared-hooks"
  ln -s "$REPO_ROOT/.config/shared-hooks/claude-telemetry.sh" "$HOME/.config/shared-hooks/"   # a link, so it finds the agent-core beside it
  ln -s "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$HOME/.config/shared-hooks/"
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/getent"; chmod +x "$SANDBOX/bin/getent"
  run "$ACCT" move agent-2 --server lab
  assert_success
  run tmux_calls
  assert_line --partial "respawn-pane -t %7 -c $HOME/wt CLAUDE_CONFIG_DIR=$(q "$ALT") AGENT_QUEUE_ITEM=fix-menu claude-acct scope env -u CLAUDECODE"
  assert_line --partial 'OTEL_EXPORTER_OTLP_ENDPOINT=http://hp-victus:4318'
  assert_line --partial 'queue.item=fix-menu'
  assert_line --partial 'claude --model opus --resume sid-1'
}

@test "a parked pane claude's ledger keeps its queue item, not a launch env, and unpark builds the env then" {
  session lab agent-2 %7 200 200 idle "" --model opus
  printf 'AGENT_QUEUE_ITEM=fix-menu\0' > "$CLAUDE_ACCT_PROC/200/environ"
  mkdir -p "$HOME/.config/shared-hooks"
  ln -s "$REPO_ROOT/.config/shared-hooks/claude-telemetry.sh" "$HOME/.config/shared-hooks/"   # a link, so it finds the agent-core beside it
  ln -s "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$HOME/.config/shared-hooks/"
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/getent"; chmod +x "$SANDBOX/bin/getent"
  run "$ACCT" park agent-2 --server lab
  assert_success
  run cat "$(PARKED_LEDGER agent-2)"
  assert_line 'item=fix-menu'
  assert_line 'resume=claude --model opus --resume sid-1'
  run "$ACCT" unpark agent-2
  assert_success
  run tmux_calls
  assert_line --partial "respawn-pane -t %7 -c $HOME/wt CLAUDE_CONFIG_DIR=$(q "$ALT") AGENT_QUEUE_ITEM=fix-menu claude-acct scope env -u CLAUDECODE"
  assert_line --partial 'OTEL_EXPORTER_OTLP_ENDPOINT=http://hp-victus:4318'
}

@test "a moved session the fleet started keeps the model pin of its launch line (ar-11600)" {
  session lab agent-2 %7 200 200 idle "" --model opus
  printf 'AGENT_QUEUE_ITEM=fix-menu\0' > "$CLAUDE_ACCT_PROC/200/environ"
  export AGENT_QUEUE_DIR="$SANDBOX/queue"
  mkdir -p "$AGENT_QUEUE_DIR/running"
  printf 'slug: fix-menu\norigin: %s\n\nfix it\n' run > "$AGENT_QUEUE_DIR/running/20261223-110302-fix-menu.md"
  run "$ACCT" move agent-2 --server lab
  assert_success
  run tmux_calls
  assert_line --partial "AGENT_QUEUE_ITEM=fix-menu ANTHROPIC_DEFAULT_OPUS_MODEL=claude-opus-5-5 ANTHROPIC_DEFAULT_SONNET_MODEL=claude-sonnet-5-5 claude --model opus --resume sid-1"
}

@test "a respawn says so when it cannot build the launch env, and still carries the queue item" {
  session lab agent-2 %7 200 200 idle "" --model opus
  printf 'AGENT_QUEUE_ITEM=fix-menu\0' > "$CLAUDE_ACCT_PROC/200/environ"
  run "$ACCT" move agent-2 --server lab
  assert_success
  assert_output --partial 'no launch env from'
  run tmux_calls
  assert_line --partial "respawn-pane -t %7 -c $HOME/wt CLAUDE_CONFIG_DIR=$(q "$ALT") AGENT_QUEUE_ITEM=fix-menu claude --model opus --resume sid-1"
}

@test "a session with background shells is refused, and the shells are listed" {
  session lab agent-3 %9 300 301 shell ""
  proc 302 301 ""
  printf '/bin/zsh\0-c\0source /s/shell-snapshots/x.sh && eval '"'"'scripts/test/suite.sh'"'"'\0' > "$CLAUDE_ACCT_PROC/302/cmdline"
  run "$ACCT" move agent-3 --server lab
  assert_failure
  assert_output --partial 'background shells are running; move it once they finish, or pass --stop-shells'
  assert_output --partial "shell 302  scripts/test/suite.sh"
  run tmux_calls
  refute_output --partial 'send-keys'
}

@test "--stop-shells answers the exit dialog with Exit and stop tasks, never Move to background" {
  session lab agent-3 %9 300 301 shell ""
  printf '  1. Stay\n  2. Move to background and exit\n  3. Exit and stop tasks\n' > "$FIX/dialog"
  echo 3 > "$FIX/bg-option"
  run "$ACCT" move agent-3 --server lab --stop-shells
  assert_success
  assert_output --partial "--stop-shells: answer /exit's dialog with 'Exit and stop tasks'"
  run tmux_calls
  assert_line 'tmux -L lab send-keys -t %9 3'
  refute_line 'tmux -L lab send-keys -t %9 2'
  run cat "$FIX/started"
  assert_output --partial 'The\ move\ stopped\ your\ background\ shells'
}

@test "--stop-shells answers the dialog once, though the claude takes polls to exit (ar-5592)" {
  # A second answer would reach the shell once claude is gone and run ahead of the typed resume.
  session lab agent-3 %9 300 301 shell ""
  printf '  1. Exit and stop tasks\n  2. Move to background and exit\n' > "$FIX/dialog"
  echo 1 > "$FIX/bg-option"
  echo 3 > "$FIX/exit-lag"
  run "$ACCT" move agent-3 --server lab --stop-shells
  assert_success
  [ "$(grep -cx 'tmux -L lab send-keys -t %9 1' "$FIX/calls.log")" -eq 1 ]
}

@test "a claude that never exits is reported, its dialog closed, and a held pane released" {
  session lab agent-4 %11 400 400 shell ""
  printf '  1. Stay\n  2. Move to background and exit\n' > "$FIX/dialog"
  CLAUDE_ACCT_MOVE_TIMEOUT=1 run "$ACCT" move agent-4 --server lab --stop-shells
  assert_failure
  assert_output --partial 'did not exit'
  run tmux_calls
  assert_line 'tmux -L lab set-option -p -u -t %11 remain-on-exit'
  refute_output --partial 'respawn-pane'
  refute_line --partial 'send-keys -t %11 1'
  refute_line --partial 'send-keys -t %11 2'
  [ "$(grep -c 'send-keys -t %11 Escape' "$FIX/calls.log")" -eq 2 ]
}

@test "an idle session's unexpected dialog is never answered" {
  session lab agent-7 %17 700 701 idle ""
  printf '  1. Exit and stop tasks\n  2. Move to background and exit\n' > "$FIX/dialog"
  CLAUDE_ACCT_MOVE_TIMEOUT=1 run "$ACCT" move agent-7 --server lab
  assert_failure
  run tmux_calls
  refute_line --partial 'send-keys -t %17 1'
  refute_line --partial 'send-keys -t %17 2'
}

@test "a resume that comes up on another account is not a move" {
  session lab agent-6 %15 600 601 idle ""
  echo "$HOME/.claude" > "$FIX/wrong-account"
  CLAUDE_ACCT_MOVE_TIMEOUT=1 run "$ACCT" move agent-6 --server lab
  assert_failure
  assert_output --partial 'resume did not register'
  refute_output --partial 'moved agent-6'
}

@test "dry-run says what it would do and touches nothing" {
  session lab agent-5 %13 500 501 idle ""
  socket lab; socket hub
  run "$ACCT" move agent-5 --dry-run
  assert_success
  assert_output --partial 'claude-acct: move agent-5 (lab %13, claude 501, idle)'
  assert_output --partial 'claude runs under the pane'
  assert_output --partial "then: cd $(q "$HOME/wt") && CLAUDE_CONFIG_DIR=$(q "$ALT") claude --resume sid-1"
  run tmux_calls
  refute_output --partial 'send-keys'
  refute_output --partial 'set-option'
  [ ! -L "$ALT/sessions" ]
}

@test "refusals: busy, a dialog, already on the pick, no room, no data" {
  session lab busy %1 10 11 busy ""
  run "$ACCT" move busy --server lab
  assert_failure; assert_output 'claude-acct: move busy: busy mid-turn; move it once the turn ends'
  session lab ask %2 20 21 waiting ""
  run "$ACCT" move ask --server lab
  assert_failure; assert_output --partial 'permission or question dialog'
  session lab onalt %3 30 31 idle "$ALT"
  run "$ACCT" move onalt --server lab
  assert_failure; assert_output --partial 'already on alt, the account with the most room'
  usage alt 100 40
  run "$ACCT" move onalt --server lab
  assert_failure; assert_output --partial 'no account has room (the best is alt: 5h 100%, 7d 40%)'
  rm "$XDG_CACHE_HOME"/claude-acct/*.json
  run "$ACCT" move onalt --server lab
  assert_failure; assert_output --partial 'no usage data'
  run tmux_calls
  refute_output --partial 'send-keys'
}

@test "refusals: no session, no claude, two claudes, a name on two servers" {
  run "$ACCT" move nope --server lab
  assert_failure; assert_output --partial 'no such session on server lab'
  run "$ACCT" move nope
  assert_failure; assert_output --partial 'no tmux server has that session'
  echo bare >> "$FIX/sessions.lab"; echo '%4 40' > "$FIX/panes.lab.bare"
  run "$ACCT" move bare --server lab
  assert_failure; assert_output --partial 'no live claude in its panes'
  session lab two %5 50 51 idle ""
  session lab two %6 60 61 idle ""
  run "$ACCT" move two --server lab
  assert_failure; assert_output --partial 'more than one claude'
  # both servers have a socket and a session named dup
  for s in hub lab; do socket "$s"; echo dup >> "$FIX/sessions.$s"; done
  run "$ACCT" move dup
  assert_failure; assert_output --partial 'on servers hub lab; pass --server'
}

@test "a window or pane target moves one claude out of a shared session and leaves the rest" {
  # hub session dotfiles holds a claude per window, as on 2026-11-05 when every move refused it
  WIN=2 session hub dotfiles %5 50 51 idle ""
  WIN=3 session hub dotfiles %6 60 61 idle ""
  run "$ACCT" move dotfiles --server hub
  assert_failure; assert_output --partial 'more than one claude in its panes; name the window (dotfiles:N) or the pane'
  run "$ACCT" move hub/dotfiles:2
  assert_success
  assert_output --partial 'claude-acct: move dotfiles:%5 (hub %5, claude 51, idle) from main to alt'
  assert_output --partial 'claude-acct: moved dotfiles:%5 to alt: claude 900, busy'
  assert_called 'agent-notify -p low -t park: dotfiles:%5 moved from main to alt (by '
  [ ! -d "$CLAUDE_ACCT_PROC/51" ]
  [ -d "$CLAUDE_ACCT_PROC/61" ]
  run tmux_calls
  assert_line 'tmux -L hub send-keys -t %5 -l /exit'
  refute_line --partial 'send-keys -t %6'
  [ -z "$(parked_files)" ]

  # a window by name, and a pane id found on whichever server has it
  rm -f "$FIX/calls.log" "$HOME/.claude/sessions/900.json"; rm -rf "$CLAUDE_ACCT_PROC/900"
  run "$ACCT" move dotfiles:w3 --server hub --dry-run
  assert_success; assert_output --partial 'move dotfiles:%6 (hub %6, claude 61'
  socket hub
  run "$ACCT" move %6 --dry-run
  assert_success; assert_output --partial 'move dotfiles:%6 (hub %6, claude 61'
}

@test "a window or pane target is refused when it does not name one live claude" {
  WIN=2 session hub dotfiles %5 50 51 idle ""
  WIN=4 session hub dotfiles %7 70 71 idle ""
  WIN=4 session hub dotfiles %8 80 81 idle ""
  echo '%9 90 5 w5' >> "$FIX/panes.hub.dotfiles"
  run "$ACCT" move hub/dotfiles:7
  assert_failure; assert_output 'claude-acct: move hub/dotfiles:7: no window 7 in session dotfiles on server hub'
  run "$ACCT" move hub/dotfiles:5
  assert_failure; assert_output 'claude-acct: move hub/dotfiles:5: no live claude in its panes'
  run "$ACCT" move hub/dotfiles:4
  assert_failure; assert_output --partial 'more than one claude in that window; name the pane'
  run "$ACCT" move %8 --server hub --dry-run
  assert_success; assert_output --partial 'move dotfiles:%8 (hub %8, claude 81'
  run "$ACCT" move %42 --server hub
  assert_failure; assert_output --partial 'no such pane on server hub'
  run "$ACCT" move lab/dotfiles:2 --server hub
  [ "$status" -eq 2 ]; assert_output --partial "'lab/dotfiles:2' names server lab, --server hub"
  for bad in a/b/c dotfiles: /dotfiles %x; do
    run "$ACCT" park "$bad"
    [ "$status" -eq 2 ]; assert_output --partial 'is not [server/]session[:window] or a pane id'
  done
  run tmux_calls
  refute_output --partial 'send-keys'
}

@test "park and unpark one window of a shared session: its ledger is session:%pane, and the other claudes do not block the resume" {
  WIN=2 session hub dotfiles %5 50 51 idle ""
  WIN=3 session hub dotfiles %6 60 61 idle ""
  run "$ACCT" park hub/dotfiles:2
  assert_success
  assert_output --partial "claude-acct: parked dotfiles:%5: $(PARKED_LEDGER dotfiles:%5); claude-acct unpark dotfiles:%5 resumes it"
  run cat "$(PARKED_LEDGER dotfiles:%5)"
  assert_line 'session=dotfiles'
  assert_line 'target=hub/dotfiles:2'
  assert_line 'pane=%5'
  # parking it again, or another pane of the window, finds no claude there now
  run "$ACCT" park hub/dotfiles:2
  assert_failure; assert_output --partial 'no live claude in its panes'
  # a server prefix must be the ledger's server
  run "$ACCT" unpark lab/dotfiles:2
  assert_failure; assert_output --partial 'parked on server hub, not lab'
  [ -e "$(PARKED_LEDGER dotfiles:%5)" ]
  # the claude in window 3 is live, and does not count against window 2's resume
  run "$ACCT" unpark hub/dotfiles:2
  assert_success
  assert_output --partial 'claude-acct: unparked dotfiles:%5 on alt'
  [ ! -e "$(PARKED_LEDGER dotfiles:%5)" ]
  [ -d "$CLAUDE_ACCT_PROC/61" ]
  run tmux_calls
  refute_line --partial 'send-keys -t %6'

  # by pane id: the ledger that holds that pane
  rm -f "$HOME/.claude/sessions/900.json"; rm -rf "$CLAUDE_ACCT_PROC/900"
  run "$ACCT" park %6 --server hub
  assert_success; [ -e "$(PARKED_LEDGER dotfiles:%6)" ]
  run "$ACCT" unpark %7
  assert_failure; assert_output --partial 'not parked: no ledger holds that pane'
  run "$ACCT" unpark %6
  assert_success; assert_output --partial 'claude-acct: unparked dotfiles:%6 on alt'
}

@test "a window ledger follows its pane when a window closes and the index renumbers; its name is the pane id" {
  WIN=3 session hub dotfiles %6 60 61 idle ""
  run "$ACCT" park hub/dotfiles:3
  assert_success
  [ -e "$(PARKED_LEDGER dotfiles:%6)" ]
  [ ! -e "$(PARKED_LEDGER dotfiles:3)" ]
  # window 2 closed: the pane is window 2 now, the ledger still says 3. tmux answers for the pane.
  echo "2 w2" > "$FIX/window.%6"
  run "$ACCT" unpark hub/dotfiles:3
  assert_failure; assert_output --partial 'not parked'
  [ -e "$(PARKED_LEDGER dotfiles:%6)" ]
  # a new claude parks in what is now window 3: a different pane, so a different ledger
  WIN=3 session hub dotfiles %8 80 81 idle ""
  echo "3 w3" > "$FIX/window.%8"
  run "$ACCT" park %8 --server hub
  assert_success
  [ -e "$(PARKED_LEDGER dotfiles:%6)" ]; [ -e "$(PARKED_LEDGER dotfiles:%8)" ]
  run "$ACCT" unpark hub/dotfiles:2
  assert_success; assert_output --partial 'claude-acct: unparked dotfiles:%6 on alt'
  [ ! -e "$(PARKED_LEDGER dotfiles:%6)" ]; [ -e "$(PARKED_LEDGER dotfiles:%8)" ]
  # unpark takes the ledger's own name, which fleet-dispatch's preempt resume passes
  run "$ACCT" unpark hub/dotfiles:%8
  assert_success; assert_output --partial 'claude-acct: unparked dotfiles:%8 on alt'
}

@test "park refuses a window whose pane id key holds another session's ledger, as after a tmux restart reused the id" {
  WIN=3 session hub dotfiles %6 60 61 idle ""
  mkdir -p "$HOME/.agent/parked"
  printf '%s\n' session=dotfiles server=hub target=hub/dotfiles:2 pane=%6 direct=0 pid=1 session_id=sid-old "cwd=$HOME/wt" status=idle why=park 'resume=claude --resume sid-old' > "$(PARKED_LEDGER dotfiles:%6)"
  run "$ACCT" park hub/dotfiles:3
  assert_failure; assert_output --partial 'holds another session'
  grep -q sid-old "$(PARKED_LEDGER dotfiles:%6)"
  run tmux_calls
  refute_output --partial 'send-keys'
}

@test "move takes one session and known flags only" {
  run "$ACCT" move
  [ "$status" -eq 2 ]; assert_output --partial 'name the tmux session'
  run "$ACCT" move a b
  [ "$status" -eq 2 ]; assert_output --partial 'one session at a time'
  run "$ACCT" move a --force
  [ "$status" -eq 2 ]; assert_output --partial "unknown flag '--force'"
  run "$ACCT" move a --server
  [ "$status" -eq 2 ]
}

@test "move --to resumes on the named account, not the one with the most room" {
  usage main 20 30
  usage alt 5 10
  session lab agent-8 %19 800 801 idle "$ALT"
  run "$ACCT" move agent-8 --server lab --to main
  assert_success
  assert_output --partial 'from alt to main (5h 20%, 7d 30%)'
  run cat "$FIX/started"
  assert_output --partial "cd $(q "$HOME/wt") && env -u CLAUDE_CONFIG_DIR claude --resume sid-1"
}

@test "move --to refuses an unknown account before touching tmux, and a full or current one" {
  run "$ACCT" move agent-9 --server lab --to nobody
  [ "$status" -eq 2 ]; assert_output --partial "no account 'nobody'"
  run "$ACCT" move agent-9 --server lab --to
  [ "$status" -eq 2 ]; assert_output --partial '--to needs an account name'
  run "$ACCT" park agent-9 --server lab --to alt
  [ "$status" -eq 2 ]; assert_output --partial '--to is for move'
  [ ! -f "$FIX/calls.log" ]
  session lab agent-9 %21 900 901 idle "$ALT"
  run "$ACCT" move agent-9 --server lab --to alt
  assert_failure; assert_output --partial 'already on alt (5h 5%, 7d 10%)'
  usage main 100 40
  run "$ACCT" move agent-9 --server lab --to main
  assert_failure; assert_output --partial 'main has no room (5h 100%, 7d 40%)'
  run tmux_calls
  refute_output --partial 'send-keys'
}


# --- park and unpark ---

PARKED_LEDGER() { printf '%s' "$HOME/.agent/parked/$1"; }

@test "park exits the claude, leaves the pane at its shell, and writes the ledger" {
  session lab agent-1 %5 100 101 idle "" --model opus 'old brief'
  run "$ACCT" park agent-1 --server lab
  assert_success
  assert_output --partial 'claude-acct: park agent-1 (lab %5, claude 101, idle) on main'
  assert_output --partial "claude-acct: parked agent-1: $(PARKED_LEDGER agent-1); claude-acct unpark agent-1 resumes it"
  # a park is a fleet action like a hold: one low page, which is its record in agent-notify's log
  assert_called 'agent-notify -p low -t park: agent-1 parked on main (idle) (by '
  # and a dispatch step on the chain record, so `notes log --item` shows the stop
  assert_called 'notes ingest record --stage dispatch --action parked --from - --item  --why agent-1 --by claude-acct -- parked on main (idle)'
  [ ! -d "$CLAUDE_ACCT_PROC/101" ]
  [ ! -f "$FIX/started" ]
  run tmux_calls
  assert_line 'tmux -L lab send-keys -t %5 -l /exit'
  refute_output --partial 'remain-on-exit'
  refute_output --partial 'respawn-pane'
  run cat "$(PARKED_LEDGER agent-1)"
  assert_line 'session=agent-1'
  assert_line 'server=lab'
  assert_line 'target=lab/agent-1'
  assert_line 'pane=%5'
  assert_line 'direct=0'
  assert_line 'pid=101'
  assert_line 'session_id=sid-1'
  assert_line "cwd=$HOME/wt"
  assert_line 'from='
  assert_line 'status=idle'
  assert_line 'why=park'
  assert_line 'resume=claude --model opus --resume sid-1'
  assert_line --regexp '^parked=[0-9]+$'
  refute_output --partial 'old brief'
  # renamed into place: no temp file is left beside it
  [ "$(parked_files)" = agent-1 ]
}

@test "park --why and --for land in the ledger and the page, and a preempt resume says why it was parked" {
  session lab agent-1 %5 100 101 idle ""
  run "$ACCT" park agent-1 --server lab --why preempt --for now-one
  assert_success
  assert_called 'agent-notify -p low -t park: agent-1 parked on main (idle), preempt for now-one (by '
  run cat "$(PARKED_LEDGER agent-1)"
  assert_line 'why=preempt'
  assert_line 'for=now-one'
  run "$ACCT" unpark agent-1
  assert_success
  run cat "$FIX/started"
  assert_output --partial 'so\ an\ urgent\ queue\ item\ could\ take\ its\ run\ unit'
  # move and a bad word are refused before tmux is touched
  run "$ACCT" move agent-1 --server lab --why preempt
  assert_failure 2
  assert_output 'claude-acct: move: --why is for park'
  run "$ACCT" park agent-1 --server lab --for 'two words'
  assert_failure 2
  assert_output 'claude-acct: park: --for needs a lowercase word'
}

# on_gateway <claude pid>: that claude runs on the Lazer gateway, as claude-lazer exports it
on_gateway() { printf 'ANTHROPIC_BASE_URL=https://llm.example\0ANTHROPIC_AUTH_TOKEN=sk-x\0' > "$CLAUDE_ACCT_PROC/$1/environ"; }

# queue_item <slug> <state> <agent> [session id]: the queue holds that item in <state>, on <agent>, worked by the session
queue_item() {
  local dir="$HOME/.agent/queue/$2"
  mkdir -p "$dir"
  {
    printf 'slug: %s\nproject: demo\nmode: oneshot\npriority: high\nfrom: human\nagent: %s\nqueued: 2026-11-03T10:00:00Z\n' "$1" "$3"
    [ -z "${4:-}" ] || printf 'sessions: %s\n' "$4"
    printf -- '---\nfix the nightly\n'
  } > "$dir/20261103-100000-$1.md"
}

# item_header <slug> <key>: that header of the running item
item_header() { sed -n "/^---$/q; s/^$2: //p" "$HOME/.agent/queue/running/20261103-100000-$1.md"; }

@test "park refuses a claude on the Lazer gateway: it is on no account, a resume would put it on one" {
  session lab spill-1 %7 70 71 idle ""
  on_gateway 71
  run "$ACCT" park spill-1 --server lab
  assert_failure
  assert_output --partial "claude-acct: park spill-1: it runs on the Lazer gateway, not an account"
  [ -d "$CLAUDE_ACCT_PROC/71" ]
  [ ! -e "$(PARKED_LEDGER spill-1)" ]
  run tmux_calls
  refute_output --partial 'send-keys'
}

@test "move takes a claude off the Lazer gateway onto the best account, even main, with the gateway dropped from its resume" {
  queue_item ucp-816 running lazer sid-1
  # main is the best account, and a gateway claude has no CLAUDE_CONFIG_DIR: it must not read as already there
  usage main 5 10
  usage alt 20 30
  session lab spill-1 %7 70 71 idle "" --model sonnet
  on_gateway 71
  run "$ACCT" move spill-1 --server lab
  assert_success
  assert_output --partial 'from gateway to main (5h 5%, 7d 10%)'
  assert_output --partial 'claude-acct: moved spill-1 to main'
  run cat "$FIX/started"
  assert_output --partial 'env -u CLAUDE_CONFIG_DIR env -u ANTHROPIC_BASE_URL -u ANTHROPIC_AUTH_TOKEN claude --model sonnet --resume sid-1'
  assert_output --partial 'moved\ from\ the\ Lazer\ gateway\ to\ main'
  # its item stops holding the gateway source's slot
  [ "$(item_header ucp-816 agent) $(item_header ucp-816 account)" = 'claude main' ]
}

@test "move --to names the account for a gateway claude; a move off an account leaves its item alone" {
  queue_item ucp-772 running lazer sid-1
  session lab spill-2 %8 80 81 idle ""
  on_gateway 81
  run "$ACCT" move spill-2 --server lab --to alt
  assert_success
  assert_output --partial 'from gateway to alt'
  [ "$(item_header ucp-772 agent) $(item_header ucp-772 account)" = 'claude alt' ]
  # Negative control: an account session's item is not relabelled
  queue_item ucp-772 running lazer sid-1
  session lab agent-1 %5 100 101 idle ""
  run "$ACCT" move agent-1 --server lab
  assert_success
  [ "$(item_header ucp-772 agent)|$(item_header ucp-772 account)" = 'lazer|' ]
}

@test "park never refuses over accounts: already on the best one, or no usage data at all" {
  session lab onalt %3 30 31 idle "$ALT"
  rm "$XDG_CACHE_HOME"/claude-acct/*.json
  run "$ACCT" park onalt --server lab
  assert_success
  run cat "$(PARKED_LEDGER onalt)"
  assert_line "from=$ALT"
  # parked again, it has no claude to exit, and says where it is
  run "$ACCT" park onalt --server lab
  assert_failure
  assert_output --partial 'it is parked (claude-acct unpark onalt)'
}

@test "park --stop-shells stops remote waits, and refuses a local run without writing a ledger" {
  session lab wait %9 300 301 shell ""
  proc 302 301 ""
  printf '/bin/zsh\0-c\0source /s/shell-snapshots/x.sh && eval '"'"'until gh pr checks 9 | grep -q pass; do sleep 60; done'"'"'\0' > "$CLAUDE_ACCT_PROC/302/cmdline"
  printf '  1. Stay\n  2. Move to background and exit\n  3. Exit and stop tasks\n' > "$FIX/dialog"
  echo 3 > "$FIX/bg-option"
  run "$ACCT" park wait --server lab
  assert_failure; assert_output --partial 'pass --stop-shells'
  run "$ACCT" park wait --server lab --stop-shells
  assert_success
  assert_line --partial '    302  until gh pr checks 9'
  run tmux_calls
  assert_line 'tmux -L lab send-keys -t %9 3'
  run cat "$(PARKED_LEDGER wait)"
  assert_line 'status=shell'

  session lab gate %11 400 401 shell ""
  proc 402 401 ""
  printf '/bin/zsh\0-c\0source /s/shell-snapshots/x.sh && eval '"'"'scripts/test/ci-gate.sh --pr 9'"'"'\0' > "$CLAUDE_ACCT_PROC/402/cmdline"
  : > "$FIX/calls.log"
  run "$ACCT" park gate --server lab --stop-shells
  assert_failure
  assert_output --partial 'claude-acct: park gate: a local gate or suite is running (402: scripts/test/ci-gate.sh --pr 9'
  assert_output --partial 'stopping it throws the run away, so park it once the run ends'
  assert_output --partial 'shell 402  scripts/test/ci-gate.sh'
  [ ! -e "$(PARKED_LEDGER gate)" ]
  run tmux_calls
  refute_output --partial 'send-keys'
}

@test "park --dry-run says what it would do and writes nothing" {
  session lab agent-5 %13 500 501 idle ""
  run "$ACCT" park agent-5 --server lab --dry-run
  assert_success
  assert_not_called 'agent-notify'
  assert_output --partial "then: write $(PARKED_LEDGER agent-5); claude-acct unpark agent-5 resumes it with claude --resume sid-1"
  [ ! -e "$HOME/.agent/parked" ]
  run tmux_calls
  refute_output --partial 'send-keys'
}

@test "unpark resumes in the same pane on the account with room now, and deletes the ledger" {
  session lab agent-1 %5 100 101 idle "$ALT" --permission-mode bypassPermissions
  run "$ACCT" park agent-1 --server lab
  assert_success
  # parked on alt; by unpark time main has the room
  usage main 5 10
  usage alt 90 95
  run "$ACCT" unpark agent-1
  assert_success
  assert_output 'claude-acct: unparked agent-1 on main (5h 5%, 7d 10%): claude 900, busy'
  assert_called 'agent-notify -p low -t park: agent-1 unparked on main (by '
  assert_called 'notes ingest record --stage dispatch --action unparked --from - --item  --why agent-1 --by claude-acct -- unparked on main'
  run cat "$FIX/started"
  assert_output --partial "cd $(q "$HOME/wt") && env -u CLAUDE_CONFIG_DIR claude --permission-mode bypassPermissions --resume sid-1 This\ session\ was\ parked\ to\ save\ Claude\ usage"
  assert_output --partial 're-check\ it'
  [ ! -e "$(PARKED_LEDGER agent-1)" ]
}

@test "unpark answers the trust prompt of an account new to the folder, once, and resumes" {
  session lab agent-3 %8 300 301 idle "$ALT" --permission-mode bypassPermissions
  run "$ACCT" park agent-3 --server lab
  assert_success
  usage main 5 10
  usage alt 90 95
  printf ' Quick safety check: Is this a project you created or one you trust?\n \xe2\x9d\xaf No, exit\n   Yes, I trust this folder\n' > "$FIX/trust"
  run "$ACCT" unpark agent-3
  assert_success
  assert_output 'claude-acct: unparked agent-3 on main (5h 5%, 7d 10%): claude 900, busy'
  [ "$(grep -c 'send-keys -t %8 Down' "$FIX/calls.log")" -eq 1 ]
  [ ! -e "$(PARKED_LEDGER agent-3)" ]
}

# trust_prompt -- the pane shows the trust prompt of a claude that was started with a task
trust_prompt() {
  printf ' Quick safety check: Is this a project you created or one you trust?\n \xe2\x9d\xaf No, exit\n   Yes, I trust this folder\n' > "$FIX/screen"
  printf 'plan the thing' > "$FIX/pending"
}

@test "trust: a fresh claude at the trust prompt gets Down, then Enter, and is ready on its mode footer" {
  trust_prompt
  printf '  \xe2\x8f\xb8 plan mode on (shift+tab to cycle)\n' > "$FIX/ready"
  run "$ACCT" trust lab =new-1: "plan mode on"
  assert_success
  [ "$(grep -c 'send-keys -t =new-1: Down' "$FIX/calls.log")" -eq 1 ]
  [ "$(grep -c 'send-keys -t =new-1: Enter' "$FIX/calls.log")" -eq 1 ]
  # Enter only after the redraw put the cursor on Yes
  [ "$(grep -n 'send-keys' "$FIX/calls.log" | awk 'NR<=1' | grep -c Down)" -eq 1 ]
  grep -qF 'plan the thing' "$FIX/started"
}

@test "trust: a claude already trusted with the folder gets no key" {
  printf '  \xe2\x8f\xb5\xe2\x8f\xb5 bypass permissions on (shift+tab to cycle)\n' > "$FIX/screen"
  run "$ACCT" trust lab =new-2: "bypass permissions on"
  assert_success
  run grep -c send-keys "$FIX/calls.log"
  assert_output 0
}

@test "trust: a pane that never shows the mode footer times out" {
  echo 'bash: claude: command not found' > "$FIX/screen"
  CLAUDE_ACCT_MOVE_TIMEOUT=1 run "$ACCT" trust lab =new-3: "plan mode on"
  assert_failure
  assert_output --partial 'timed out after 1s waiting for claude in lab =new-3: to show "plan mode on"'
}

@test "trust: a pane stuck in copy mode gets no key" {
  trust_prompt
  touch "$FIX/mode" "$FIX/mode-stuck"
  CLAUDE_ACCT_MOVE_TIMEOUT=1 run "$ACCT" trust lab =new-4: "plan mode on"
  assert_failure
  [ ! -e "$FIX/mode-keys" ]
  run grep -c send-keys "$FIX/calls.log"
  assert_output 0
}

@test "unpark leaves copy mode in a scrolled pane before it types the resume" {
  session lab agent-4 %10 400 401 idle "$ALT" --permission-mode bypassPermissions
  run "$ACCT" park agent-4 --server lab
  assert_success
  usage main 5 10
  usage alt 90 95
  echo copy-mode > "$FIX/mode"
  run "$ACCT" unpark agent-4
  assert_success
  assert_output 'claude-acct: unparked agent-4 on main (5h 5%, 7d 10%): claude 900, busy'
  run tmux_calls
  assert_line 'tmux -L lab copy-mode -q -t %10'
  [ ! -e "$FIX/mode-keys" ]
  [ ! -e "$(PARKED_LEDGER agent-4)" ]
}

@test "unpark closes the session picker (tree mode) before it types the resume" {
  session lab agent-4 %10 400 401 idle "$ALT" --permission-mode bypassPermissions
  run "$ACCT" park agent-4 --server lab
  assert_success
  usage main 5 10
  usage alt 90 95
  echo tree-mode > "$FIX/mode"
  run "$ACCT" unpark agent-4
  assert_success
  run tmux_calls
  assert_line 'tmux -L lab copy-mode -q -t %10'
  [ ! -e "$FIX/mode-keys" ]
  [ ! -e "$(PARKED_LEDGER agent-4)" ]
}

@test "unpark types nothing into a pane mode that will not close, and keeps the ledger" {
  session lab agent-4 %10 400 401 idle "$ALT" --permission-mode bypassPermissions
  run "$ACCT" park agent-4 --server lab
  assert_success
  usage main 5 10
  usage alt 90 95
  echo tree-mode > "$FIX/mode"; touch "$FIX/mode-stuck"
  run "$ACCT" unpark agent-4
  assert_failure
  assert_output --partial 'in a tmux mode that did not close, or its mode cannot be read; typed nothing'
  [ ! -e "$FIX/mode-keys" ]
  [ -e "$(PARKED_LEDGER agent-4)" ]
}

@test "park closes the session picker before it types /exit" {
  session lab agent-5 %11 500 501 idle "$ALT" --permission-mode bypassPermissions
  echo tree-mode > "$FIX/mode"
  run "$ACCT" park agent-5 --server lab
  assert_success
  [ ! -e "$FIX/mode-keys" ]
  [ -e "$(PARKED_LEDGER agent-5)" ]
}

@test "park types nothing into a pane mode that will not close, and writes no ledger" {
  session lab agent-5 %11 500 501 idle "$ALT" --permission-mode bypassPermissions
  echo tree-mode > "$FIX/mode"; touch "$FIX/mode-stuck"
  run "$ACCT" park agent-5 --server lab
  assert_failure
  assert_output --partial 'in a tmux mode that did not close, or its mode cannot be read; typed nothing'
  [ ! -e "$FIX/mode-keys" ]
  [ ! -e "$(PARKED_LEDGER agent-5)" ]
}

@test "unpark respawns a pane that was its claude, held open while parked" {
  session lab agent-2 %7 200 200 idle "" --model opus
  run "$ACCT" park agent-2 --server lab
  assert_success
  run tmux_calls
  assert_line 'tmux -L lab set-option -p -t %7 remain-on-exit on'
  refute_line 'tmux -L lab set-option -p -u -t %7 remain-on-exit'
  run cat "$(PARKED_LEDGER agent-2)"
  assert_line 'direct=1'
  run "$ACCT" unpark agent-2
  assert_success
  run tmux_calls
  assert_line --partial "tmux -L lab respawn-pane -t %7 -c $HOME/wt CLAUDE_CONFIG_DIR=$(q "$ALT") AGENT_QUEUE_ITEM=queued claude --model opus --resume sid-1 This\ session\ was\ parked"
  assert_line 'tmux -L lab set-option -p -u -t %7 remain-on-exit'
  [ ! -e "$(PARKED_LEDGER agent-2)" ]
}

@test "unpark refuses a session not parked, one whose tmux session is gone, and one already live" {
  run "$ACCT" unpark nope
  assert_failure; assert_output "claude-acct: unpark nope: not parked: no $(PARKED_LEDGER nope)"
  mkdir -p "$HOME/.agent/parked"
  printf '%s\n' session=ghost server=lab pane=%1 direct=0 pid=1 session_id=sid-1 "cwd=$HOME/wt" status=idle why=park 'resume=claude --resume sid-1' > "$(PARKED_LEDGER ghost)"
  run "$ACCT" unpark ghost
  assert_failure; assert_output --partial "its tmux session is gone from server lab; resume it by hand in $HOME/wt with claude --resume sid-1"
  [ -e "$(PARKED_LEDGER ghost)" ]
  session lab live %3 30 31 idle ""
  sed 's/^session=ghost$/session=live/' "$(PARKED_LEDGER ghost)" > "$(PARKED_LEDGER live)"
  run "$ACCT" unpark live
  assert_failure; assert_output --partial 'a claude is already live in its panes'
  run tmux_calls
  refute_output --partial 'send-keys'
}

@test "unpark drops a ledger whose worktree is gone, and types no resume" {
  session lab agent-1 %5 100 101 idle ""
  run "$ACCT" park agent-1 --server lab
  assert_success
  rmdir "$HOME/wt"
  run "$ACCT" unpark agent-1
  assert_success
  assert_output --partial "its worktree $HOME/wt is gone, so session sid-1 cannot resume; dropped $(PARKED_LEDGER agent-1)"
  assert_called 'agent-notify -p low -t park: agent-1 dropped: worktree '
  [ ! -e "$(PARKED_LEDGER agent-1)" ]
  run tmux_calls
  refute_output --partial '--resume'
  refute_output --partial 'respawn-pane'
}

@test "unpark drops a ledger whose tmux session is gone once its item has left running, and keeps one still running" {
  mkdir -p "$HOME/.agent/parked"
  printf '%s\n' session=ghost server=lab pane=%1 direct=1 pid=1 session_id=sid-4 "cwd=$HOME/wt" status=idle why=preempt item=land-1 'resume=claude --resume sid-4' > "$(PARKED_LEDGER ghost)"
  for st in running ''; do   # still running, or an item the queue does not hold: kept
    rm -rf "$HOME/.agent/queue"
    [ -z "$st" ] || queue_item land-1 "$st" claude
    run "$ACCT" unpark ghost
    assert_failure; assert_output --partial "its tmux session is gone from server lab; resume it by hand in $HOME/wt"
    [ -e "$(PARKED_LEDGER ghost)" ]
  done
  cp "$(PARKED_LEDGER ghost)" "$SANDBOX/ghost.ledger"
  queue_item land-1 queued claude
  run "$ACCT" unpark ghost
  assert_success; assert_output --partial "its item land-1 is queued, so nothing resumes session sid-4; dropped"
  cp "$SANDBOX/ghost.ledger" "$(PARKED_LEDGER ghost)"
  rm -rf "$HOME/.agent/queue"
  queue_item land-1 review claude
  run "$ACCT" unpark ghost
  assert_success
  assert_output --partial "its tmux session is gone from server lab and its item land-1 is review, so nothing resumes session sid-4; dropped $(PARKED_LEDGER ghost) (it was: claude --resume sid-4)"
  [ ! -e "$(PARKED_LEDGER ghost)" ]
  assert_called 'agent-notify -p low -t park: ghost dropped: tmux session gone, item land-1 review'
  run tmux_calls
  refute_output --partial 'respawn-pane'
}

@test "unpark drops a ledger whose worktree and tmux session are both gone, and --all goes on past it" {
  mkdir -p "$HOME/.agent/parked"
  printf '%s\n' session=ghost server=lab pane=%1 direct=0 pid=1 session_id=sid-9 "cwd=$HOME/nowhere" status=idle why=park 'resume=claude --resume sid-9' > "$(PARKED_LEDGER ghost)"
  run "$ACCT" unpark --all
  assert_success
  assert_output --partial "its worktree $HOME/nowhere is gone, so session sid-9 cannot resume; dropped $(PARKED_LEDGER ghost) (it was: claude --resume sid-9)"
  [ ! -e "$(PARKED_LEDGER ghost)" ]
  assert_called 'agent-notify -p low -t park: ghost dropped: worktree '
}

@test "unpark of a worktree-gone direct pane kills the dead held-open pane" {
  session lab agent-2 %7 200 200 idle ""
  run "$ACCT" park agent-2 --server lab
  assert_success
  rmdir "$HOME/wt"
  touch "$FIX/pane_dead"
  run "$ACCT" unpark agent-2
  assert_success
  run tmux_calls
  assert_line 'tmux -L lab kill-pane -t %7'
  [ ! -e "$(PARKED_LEDGER agent-2)" ]
}

@test "unpark --all resumes every parked session, and says so when none is" {
  run "$ACCT" unpark --all
  assert_success; assert_output 'claude-acct: unpark: nothing is parked'
  session lab a1 %5 100 101 idle ""
  "$ACCT" park a1 --server lab
  session lab a2 %6 110 111 idle ""
  "$ACCT" park a2 --server lab
  run "$ACCT" unpark --all
  assert_success
  assert_line --partial 'claude-acct: unparked a1 on alt'
  assert_line --partial 'claude-acct: unparked a2 on alt'
  [ -z "$(parked_files)" ]
}

@test "a plain park refuses a hand-started session; a dispatched one parks, and budget and the human's park take a hand start" {
  # 2026-11-18: a cpu hold parked the human's own hub windows, which read as /exit.
  QUEUE_ITEM= session lab hand %5 100 101 idle ""
  for args in "" "--dry-run"; do
    run "$ACCT" park hand --server lab $args
    assert_failure
    assert_output --partial 'it is a hand-started session (its claude has no AGENT_QUEUE_ITEM)'
  done
  [ -d "$CLAUDE_ACCT_PROC/101" ]
  [ ! -e "$(PARKED_LEDGER hand)" ]
  run tmux_calls
  refute_output --partial 'send-keys'
  # negative control: the same fixture with its queue item parks
  session lab disp %6 110 111 idle ""
  run "$ACCT" park disp --server lab
  assert_success
  run cat "$(PARKED_LEDGER disp)"; assert_line 'why=park'
  # budget and the human's own park are not a load park: both take the hand start
  run "$ACCT" park hand --server lab --why budget
  assert_success
  run cat "$(PARKED_LEDGER hand)"; assert_line 'why=budget'
  QUEUE_ITEM= session lab hand2 %7 120 121 idle ""
  run "$ACCT" park hand2 --server lab --why human
  assert_success
  run cat "$(PARKED_LEDGER hand2)"; assert_line 'why=human'
  # and unpark --all leaves the human's park to the human
  run "$ACCT" unpark --all
  assert_success
  assert_line --partial 'claude-acct: unparked disp on alt'
  assert_line 'claude-acct: unpark: left to its owner: hand2 (human: claude-acct unpark hand2)'
  [ -e "$(PARKED_LEDGER hand2)" ]
  run "$ACCT" unpark hand2
  assert_success
  run tmux_calls
  assert_output --partial 'parked\ by\ the\ human'
}

@test "unpark --all leaves a preempt park to fleet-dispatch and a budget park to an unpark by name" {
  session lab a1 %5 100 101 idle ""
  "$ACCT" park a1 --server lab --why preempt --for now-one
  session lab a2 %6 110 111 idle ""
  "$ACCT" park a2 --server lab --why budget
  session lab a3 %7 120 121 idle ""
  "$ACCT" park a3 --server lab
  run "$ACCT" unpark --all
  assert_success
  assert_line --partial 'claude-acct: unparked a3 on alt'
  assert_line 'claude-acct: unpark: left to its owner: a1 (preempt: fleet-dispatch resumes it)'
  assert_line 'claude-acct: unpark: left to its owner: a2 (budget: claude-acct unpark a2)'
  [ -e "$(PARKED_LEDGER a1)" ] || fail "--all resumed fleet-dispatch's preempt"
  [ -e "$(PARKED_LEDGER a2)" ] || fail "--all resumed a budget park"
  # By name it is the caller's choice, and the resume says why it was parked.
  run "$ACCT" unpark a2
  assert_success
  assert_line --partial 'claude-acct: unparked a2 on alt'
  run tmux_calls
  assert_output --partial 'parked\ at\ a\ budget\ checkpoint'
}

# store_open1: schedules-sync prs answers for o/r with PR 1 open, and for any other repo that it lists none
store_open1() {
  printf '#!/usr/bin/env bash\n[ "$2" = o/r ] || exit 3\nprintf %%s %s\n' "'[{\"repo\":\"o/r\",\"number\":1,\"state\":\"OPEN\"}]'" > "$SANDBOX/bin/schedules-sync"
  chmod +x "$SANDBOX/bin/schedules-sync"
}

@test "park --why pr --pr writes why=pr and pr=<ref> to the ledger, and a resume by name says which PR it waited on" {
  store_open1
  session lab agent-1 %5 100 101 idle ""
  run "$ACCT" park agent-1 --server lab --why pr --pr o/r#1
  assert_success
  assert_called 'agent-notify -p low -t park: agent-1 parked on main (idle), pr o/r#1 (by '
  run cat "$(PARKED_LEDGER agent-1)"
  assert_line 'why=pr'
  assert_line 'pr=o/r#1'
  run "$ACCT" unpark agent-1
  assert_success
  run cat "$FIX/started"
  assert_output --partial 'waiting\ on\ o/r#1'
  assert_output --partial 'Re-read\ o/r#1'
}

@test "unpark --event names what woke a pr park: merged winds down, red is fix-ci; a bad event resumes nothing" {
  store_open1
  session lab agent-1 %5 100 101 idle ""
  "$ACCT" park agent-1 --server lab --why pr --pr o/r#1
  run "$ACCT" unpark agent-1 --event sideways
  assert_failure 2; assert_output 'claude-acct: unpark: --event is merged, closed or red'
  [ -e "$(PARKED_LEDGER agent-1)" ] || fail "a bad --event resumed the park"
  run "$ACCT" unpark agent-1 --event merged
  assert_success
  run cat "$FIX/started"
  assert_output --partial 'Your\ PR\ o/r#1\ merged:\ settle'
  refute_output --partial 'Re-read'
  session lab agent-2 %6 110 111 idle ""
  "$ACCT" park agent-2 --server lab --why pr --pr o/r#1
  run "$ACCT" unpark agent-2 --event red
  assert_success
  run cat "$FIX/started"
  assert_output --partial 'Your\ PR\ o/r#1\ is\ red:\ fix-ci'
}

@test "park --why pr is refused without a PR, with another why, on a bad ref, on a closed PR, and on a hand start; each types nothing" {
  store_open1
  session lab agent-1 %5 100 101 idle ""
  run "$ACCT" park agent-1 --server lab --why pr
  assert_failure 2; assert_output 'claude-acct: park: --why pr needs --pr <owner>/<repo>#<N>'
  run "$ACCT" park agent-1 --server lab --pr o/r#1
  assert_failure 2; assert_output 'claude-acct: park: --pr goes with --why pr'
  run "$ACCT" park agent-1 --server lab --why human --pr o/r#1
  assert_failure 2; assert_output 'claude-acct: park: --pr goes with --why pr'
  run "$ACCT" park agent-1 --server lab --why pr --pr o/r
  assert_failure 2; assert_output 'claude-acct: park: --pr needs <owner>/<repo>#<N>'
  run "$ACCT" move agent-1 --server lab --pr o/r#1
  assert_failure 2; assert_output 'claude-acct: move: --pr is for park'
  # a PR the store does not hold open (merged or closed rows are not in its open list)
  run "$ACCT" park agent-1 --server lab --why pr --pr o/r#2
  assert_failure; assert_output --partial 'o/r#2 is not open'
  # a store that cannot answer
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/schedules-sync"
  run "$ACCT" park agent-1 --server lab --why pr --pr o/r#1
  assert_failure; assert_output --partial 'cannot tell whether o/r#1 is open'
  # a hand-started session
  store_open1
  QUEUE_ITEM= session lab hand-1 %6 110 111 idle ""
  run "$ACCT" park hand-1 --server lab --why pr --pr o/r#1
  assert_failure; assert_output --partial 'hand-started session'
  [ -d "$CLAUDE_ACCT_PROC/111" ] && [ -d "$CLAUDE_ACCT_PROC/101" ]
  [ -z "$(parked_files)" ]
  run tmux_calls
  refute_output --partial 'send-keys'
}

@test "park --dry-run --why pr --pr prints the plan and writes nothing" {
  store_open1
  session lab agent-1 %5 100 101 idle ""
  run "$ACCT" park agent-1 --server lab --why pr --pr o/r#1 --dry-run
  assert_success
  assert_output --partial '(why=pr, pr=o/r#1)'
  [ -z "$(parked_files)" ]
  run tmux_calls
  refute_output --partial 'send-keys'
}

@test "unpark --all resumes a why=park ledger and leaves a why=pr one to the PR event" {
  store_open1
  session lab a1 %5 100 101 idle ""
  "$ACCT" park a1 --server lab --why pr --pr o/r#1
  session lab a2 %6 110 111 idle ""
  "$ACCT" park a2 --server lab
  run "$ACCT" unpark --all
  assert_success
  assert_line --partial 'claude-acct: unparked a2 on alt'
  assert_line 'claude-acct: unpark: left to its owner: a1 (pr o/r#1: fleet-dispatch resumes it on its merge or red)'
  [ -e "$(PARKED_LEDGER a1)" ] || fail "--all resumed a pr park"
  run "$ACCT" unpark a1
  assert_success
  assert_line --partial 'claude-acct: unparked a1 on alt'
}

@test "a park or unpark of a session another one holds the lock for waits, then is refused and types nothing" {
  session lab agent-1 %5 100 101 idle ""
  mkdir -p "$HOME/.agent/parked"
  # flock holds the session's park lock while the claude-acct inside it runs, as a second actor would.
  CLAUDE_ACCT_MOVE_TIMEOUT=0 run flock -n "$HOME/.agent/parked/.lock.agent-1" "$ACCT" park agent-1 --server lab
  assert_failure
  assert_output --partial 'claude-acct: park agent-1: another park or unpark of agent-1 still runs after 0s; try again once it ends'
  run tmux_calls
  refute_output --partial 'send-keys'
  [ -z "$(parked_files)" ]
  # Negative control: the lock free, the same park parks.
  run "$ACCT" park agent-1 --server lab
  assert_success
  CLAUDE_ACCT_MOVE_TIMEOUT=0 run flock -n "$HOME/.agent/parked/.lock.agent-1" "$ACCT" unpark agent-1
  assert_failure
  assert_output --partial 'claude-acct: unpark agent-1: another park or unpark of agent-1 still runs'
  [ -e "$(PARKED_LEDGER agent-1)" ]
  # Another session's lock does not hold this one.
  run flock -n "$HOME/.agent/parked/.lock.agent-2" "$ACCT" unpark agent-1
  assert_success
  assert_line --partial 'claude-acct: unparked agent-1 on alt'
}

@test "unpark --all wakes only what the wake budget has room for, and a hand unpark of one is never paced" {
  session lab a1 %5 100 101 idle ""
  "$ACCT" park a1 --server lab
  session lab a2 %6 110 111 idle ""
  "$ACCT" park a2 --server lab
  export WAKE_PACE_LEDGER="$BATS_TEST_TMPDIR/wakes"
  printf '%s\tprior\twake\n' "$(date +%s)" "$(date +%s)" > "$WAKE_PACE_LEDGER"
  run "$ACCT" unpark --all
  assert_success
  assert_line --partial 'claude-acct: unparked a1 on alt'
  assert_output --partial 'claude-acct: unpark: 1 stay parked: the wake budget is 3 per 5 min'
  [ -e "$(PARKED_LEDGER a2)" ] || fail "a2 woke past the budget"
  touch "$FIX/hot"
  run "$ACCT" unpark a2
  assert_success
  assert_line --partial 'claude-acct: unparked a2 on alt'
}

@test "unpark takes one session or --all and nothing else" {
  run "$ACCT" unpark
  [ "$status" -eq 2 ]; assert_output --partial 'name the tmux session, or --all'
  run "$ACCT" unpark a b
  [ "$status" -eq 2 ]; assert_output --partial 'one session at a time'
  run "$ACCT" unpark --all a
  [ "$status" -eq 2 ]
  run "$ACCT" unpark --force
  [ "$status" -eq 2 ]; assert_output --partial "unknown flag '--force'"
  for bad in a/b/c x: /x %x; do
    run "$ACCT" unpark "$bad"
    [ "$status" -eq 2 ]; assert_output --partial 'is not [server/]session[:window] or a pane id'
  done
}

@test "move leaves no ledger; a move whose resume fails keeps one that unpark finishes" {
  session lab agent-1 %5 100 101 idle ""
  run "$ACCT" move agent-1 --server lab
  assert_success
  [ ! -e "$HOME/.agent/parked/agent-1" ]

  session lab agent-6 %15 600 601 idle ""
  echo "$HOME/.claude" > "$FIX/wrong-account"
  CLAUDE_ACCT_MOVE_TIMEOUT=1 run "$ACCT" move agent-6 --server lab
  assert_failure
  assert_output --partial "$(PARKED_LEDGER agent-6) is kept for claude-acct unpark"
  run cat "$(PARKED_LEDGER agent-6)"
  assert_line 'why=move'
  rm "$FIX/wrong-account" "$HOME/.claude/sessions/900.json"
  rm -rf "$CLAUDE_ACCT_PROC/900"
  run "$ACCT" unpark agent-6
  assert_success
  run cat "$FIX/started"
  assert_output --partial 'This\ session\ was\ moved\ from\ the\ main\ Claude\ account\ to\ alt'
  [ ! -e "$(PARKED_LEDGER agent-6)" ]
}

@test "unpark refuses a pane gone since a server restart, or in a session made after the park, and types nothing (ar-2679)" {
  mkdir -p "$HOME/.agent/parked"
  session lab agent-1 %3 30 31 idle ""
  printf '%s\n' session=agent-1 server=lab pane=%3 direct=0 pid=1 session_id=sid-1 "cwd=$HOME/wt" status=idle why=park parked=1000 'resume=claude --resume sid-1' > "$(PARKED_LEDGER agent-1)"
  rm -f "$REG"/*.json; rm -rf "$CLAUDE_ACCT_PROC/31"
  touch "$FIX/pane_gone"
  run "$ACCT" unpark agent-1
  assert_failure; assert_output --partial "its pane %3 is gone from session agent-1 since the server restarted; resume it by hand in $HOME/wt with claude --resume sid-1"
  rm "$FIX/pane_gone"; echo 2000 > "$FIX/session_created"
  run "$ACCT" unpark agent-1
  assert_failure; assert_output --partial 'its tmux session was made after the park, so pane %3 is not the parked one'
  [ -e "$(PARKED_LEDGER agent-1)" ]
  run tmux_calls
  refute_output --partial 'send-keys'
  refute_output --partial 'respawn-pane'
  # Negative control: a session made before the park resumes
  echo 500 > "$FIX/session_created"
  run "$ACCT" unpark agent-1
  assert_success; assert_output --partial 'claude-acct: unparked agent-1'
}
