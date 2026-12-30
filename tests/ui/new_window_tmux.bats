#!/usr/bin/env bats
# Tier 3: Prefix+c opens a window at the end and Prefix+C opens it beside the current one.
# The commands come from .tmux.conf's own binds and run against a REAL tmux server under the
# sandbox's $TMUX_TMPDIR, inside the container and nowhere else (agent_glyph_tmux.bats pattern).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_passthrough_shim

  # The conf's own hooks stamp each window's automatic name.
  t start-server \; set-option -g exit-empty off
  grep -E '^set-hook -g after-new-(window|session) ' "$REPO_ROOT/.tmux.conf" > "$SANDBOX/hooks.conf"
  [ "$(wc -l < "$SANDBOX/hooks.conf")" -eq 2 ] || fail "want the two naming hooks in .tmux.conf"
  t source-file "$SANDBOX/hooks.conf"
  t new-session -d -s one -n w1
  t set-option -g base-index 1
  t set-option -g renumber-windows on
  t set-option -g automatic-rename off
  t move-window -r -t '=one:'
  local n
  for n in w2 w3 w4; do t new-window -d -t '=one:' -n "$n"; done
  t select-window -t '=one:2'
}

teardown() {
  tmux_kill_named default
  return 0
}

t() { "$REAL_TMUX" -L default -f /dev/null "$@"; }

# press <key>: run the command .tmux.conf binds to that prefix key, parsed by tmux itself.
press() {
  sed -n "s/^bind -N \"[^\"]*\" $1 //p" "$REPO_ROOT/.tmux.conf" > "$SANDBOX/press.conf"
  [ "$(wc -l < "$SANDBOX/press.conf")" -eq 1 ] || fail "want one bind for $1 in .tmux.conf"
  # The bind reads its script from $HOME; the sandbox runs the repo's.
  sed -i "s|\$HOME/.local/src|$REPO_ROOT/.local/src|" "$SANDBOX/press.conf"
  local before; before=$(t list-windows -t '=one:' | wc -l)
  t source-file "$SANDBOX/press.conf"
  # source-file does not wait for a run-shell job, so wait for its window.
  wait_until "window_count_is $((before + 1))"
}
window_count_is() { [ "$(t list-windows -t '=one:' | wc -l)" -eq "$1" ]; }
names() { t list-windows -t '=one:' -F '#{window_name}' | paste -sd' ' -; }

# order: the windows in list order, the one the key opened shown as NEW.
order() {
  t list-windows -t '=one:' -F '#{window_name}' | sed '/^w[1-4]$/!s/.*/NEW/' | paste -sd' ' -
}

@test "Prefix+C opens a window right after the current one" {
  press C
  assert_equal "$(order)" "w1 w2 NEW w3 w4"
  assert_equal "$(t display-message -p -t '=one:' '#{window_index}')" 3
}

@test "Prefix+c opens a window at the end" {
  press c
  assert_equal "$(order)" "w1 w2 w3 w4 NEW"
  assert_equal "$(t display-message -p -t '=one:' '#{window_index}')" 5
}

@test "Prefix+c opens at the end when the window numbers have a hole" {
  t set-option -g renumber-windows off
  t kill-window -t '=one:3'
  press c
  assert_equal "$(order)" "w1 w2 w4 NEW"
}

@test "Prefix+C from a window named by hand numbers the next ones from its name" {
  t rename-window -t '=one:2' 'BAD #CI'
  press C
  press C
  assert_equal "$(names)" "w1 BAD #CI BAD #CI-2 BAD #CI-3 w3 w4"
}

@test "a hand-given name that ends in a number gets its own suffix" {
  t rename-window -t '=one:2' ar-12
  press C
  assert_equal "$(names)" "w1 ar-12 ar-12-2 w3 w4"
}

@test "a window made with a name by a script is not numbered from, in any session window" {
  press C
  t select-window -t '=one:1'
  press C
  refute_regex "$(names)" 'w[12]-2'
}

@test "a numbered window renamed by hand starts its own numbers" {
  t rename-window -t '=one:2' x
  press C
  t rename-window -t '=one:3' x-logs
  press C
  assert_equal "$(names)" "w1 x x-logs x-logs-2 w3 w4"
}

@test "a # in the session's directory is not expanded" {
  mkdir -p "$SANDBOX/C#Proj"
  t new-session -d -s two -c "$SANDBOX/C##Proj"
  t set-option -g base-index 1
  # The current window decides where the bind acts, so make two the only session.
  t kill-session -t '=one'
  t rename-session -t '=two' one
  press C
  assert_equal "$(t display-message -p -t '=one:' '#{pane_start_path}')" "$SANDBOX/C#Proj"
}

@test "the prompt hook keeps a numbered name and still renames an automatic one" {
  t rename-window -t '=one:2' x
  press C
  source "$REPO_ROOT/.local/src/tmux/window-name.sh"
  mkdir -p "$SANDBOX/proj"; cd "$SANDBOX/proj"
  local TMUX="$TMUX_TMPDIR/tmux-$(id -u)/default,0,0" TMUX_PANE
  TMUX_PANE=$(t display-message -p -t '=one:3' '#{pane_id}'); _tmux_rename_window
  TMUX_PANE=$(t display-message -p -t '=one:4' '#{pane_id}'); _tmux_rename_window
  assert_equal "$(names)" "w1 x x-2 proj w4"
}
