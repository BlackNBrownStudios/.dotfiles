#!/usr/bin/env bats
# Tier 3: the control menu (leader Space) through real fzf on a real tmux server. The first
# chip's hover is in the preview on open, moving the cursor moves the preview to the next chip,
# Enter runs that chip's click and closes (pressed while the bar texts load, once they land), Esc
# closes; a dropdown chip's Enter runs it in this window and comes back to the list; Enter runs
# the row the cursor moved to; typing finds a window row, whose Enter dispatches its bind.
# Container only.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_shim
  ln -sf "${REAL_FZF:?no real fzf}" "$SANDBOX/bin/fzf"
  W="$XDG_CONFIG_HOME/waybar"
  mkdir -p "$W"
  cp "$REPO_ROOT/.config/waybar/pango.sh" "$W/"
  export FX="$BATS_TEST_TMPDIR"
  printf 'ok|A good chip|custom/ok\nbad|A failing chip|custom/bad\nterm|A dropdown chip|custom/term\n' > "$W/modules.registry"
  cat > "$FX/ok.sh" <<'EOF'
#!/usr/bin/env bash
jq -cn '{text: "OK 3", tooltip: "<b>Good hover</b> line one\nline two", class: "ok"}'
EOF
  printf '#!/usr/bin/env bash\necho "prometheus down" >&2\nexit 4\n' > "$FX/bad.sh"
  chmod +x "$FX/ok.sh" "$FX/bad.sh"
  # hyprctl: `repl` serves one described launcher; anything else is logged.
  cat > "$SANDBOX/bin/hyprctl" <<'EOF'
#!/usr/bin/env bash
[ "$*" = "repl return hypr_binds_json()" ] && exec echo '[{"submap":"","modmask":64,"key":"D","dispatcher":"exec","arg":"wofi --show drun","has_description":true,"description":"app launcher"}]'
printf '%s\n' "$*" >> "$FX/dispatched"
EOF
  chmod +x "$SANDBOX/bin/hyprctl"
  cat > "$W/config.base" <<EOF
{
    "custom/ok": {"exec": "\$HOME/.config/waybar/modules.sh gate custom/ok $FX/ok.sh", "on-click": "echo left > $FX/clicked"},
    "custom/bad": {"exec": "$FX/bad.sh"},
    "custom/term": {"exec": "$FX/ok.sh", "on-click": "kitty --class floating-term -e sh -c 'echo inline >> $FX/inline'"}
}
EOF
}

teardown() { ui_teardown; }

open_menu() { TM_WIDTH=140 TM_HEIGHT=30 tmux_start "$REPO_ROOT/.local/bin/control-menu"; }
keep_screen() { mkdir -p "$REPO_ROOT/tests/artifacts"; screen >"$REPO_ROOT/tests/artifacts/control_menu_$1.screen"; }
gone() { ! _tm has-session 2>/dev/null; }

@test "the first chip's hover shows on open, the cursor moves the preview, Esc closes" {
  open_menu
  wait_until 'screen_has "Good hover line one"'
  wait_until 'screen_matches "A good chip +OK 3"'
  screen_has "enter click (a dropdown opens here, esc comes back)"
  keep_screen open
  tmux_keys Down
  wait_until 'screen_has "prometheus down"'
  screen_has "custom/bad: exit 4, no output"
  screen_lacks "Good hover"
  tmux_keys Escape
  wait_until gone
}

@test "Enter runs the selected chip's click and closes the menu" {
  # The bar texts have landed before Enter: an Enter landing the instant the live read ends can lose
  # its search in fzf and hang (control-menu's settle comment). Enter during the load: next test.
  open_menu
  wait_until 'screen_has "Good hover"'
  wait_until 'screen_matches "A good chip +OK 3"'
  tmux_keys Enter
  wait_until gone
  wait_until '[ -s "$FX/clicked" ]'
  assert_equal "$(cat "$FX/clicked")" left
}

# gated_load: a chip whose exec waits on a fifo holds the live reload open until the test writes to fd 9.
gated_load() {
  mkfifo "$FX/gate"
  printf '#!/usr/bin/env bash\nread -r _ < "%s"\necho {}\n' "$FX/gate" > "$FX/slow.sh"
  chmod +x "$FX/slow.sh"
  printf 'slow|A slow chip|custom/slow\n' >> "$W/modules.registry"
  jq --arg e "$FX/slow.sh" '. + {"custom/slow": {exec: $e}}' "$W/config.base" > "$FX/conf" &&
    mv "$FX/conf" "$W/config.base"
  # fd 9 holds the fifo open read-write for the whole test (fd 3 is bats'), so the release written
  # after Enter waits in the pipe whenever the chip opens it, and opening it never blocks here.
  exec 9<>"$FX/gate"
}

@test "Enter while the bar texts still load runs the chip once they land" {
  gated_load
  open_menu
  wait_until 'screen_has "A slow chip"'
  wait_until 'screen_has "Good hover"'
  run screen_matches "A good chip +OK 3"
  assert_failure
  tmux_keys Enter
  # The Enter is marked, not waiting in fzf, whose read may drop the result it would wait for.
  wait_until 'screen_has "control loading, then enter>"'
  keep_screen loading
  printf 'go\n' >&9
  wait_until gone
  wait_until '[ -s "$FX/clicked" ]'
  exec 9>&-
  assert_equal "$(cat "$FX/clicked")" left
}

@test "a cursor move after an Enter during the load drops it: no click runs, the menu stays" {
  gated_load
  open_menu
  wait_until 'screen_has "Good hover"'
  tmux_keys Enter
  wait_until 'screen_has "control loading, then enter>"'
  tmux_keys Down
  wait_until 'screen_has "prometheus down"'
  printf 'go\n' >&9
  wait_until 'screen_matches "A good chip +OK 3"'
  # The load has run once the prompt is back to idle.
  wait_until 'screen_has "control>"'
  exec 9>&-
  run gone
  assert_failure
  [ ! -e "$FX/clicked" ]
  # Negative control: back on the first row, an Enter now acts at once.
  tmux_keys Up Enter
  wait_until gone
  wait_until '[ -s "$FX/clicked" ]'
}

@test "a dropdown chip's Enter runs in this window and the list comes back" {
  open_menu
  # Type once the live reload has landed: the tests above cover an Enter during the load.
  wait_until 'screen_matches "A good chip +OK 3"'
  tmux_type dropdown
  # The row shows before the query filters the list, so this Enter lands while the search for
  # "dropdown" may still run: the menu's Enter searches again and waits rather than act on the
  # first row, so a final result the "dropdown" search lost cannot hang it.
  wait_until 'screen_matches "A dropdown chip"'
  tmux_keys Enter
  wait_until '[ -s "$FX/inline" ]'
  wait_until 'screen_has "control>"'
  ! gone
  tmux_keys Escape
  wait_until gone
}

@test "Enter runs the row the cursor moved to, not the first one" {
  open_menu
  wait_until 'screen_matches "A good chip +OK 3"'
  # Enter searches again before it acts (ar-9367); the cursor must stay on the row it was moved to.
  tmux_keys Down Down
  wait_until 'screen_has "enter: kitty --class floating-term"'
  tmux_keys Enter
  wait_until '[ -s "$FX/inline" ]'
  [ ! -e "$FX/clicked" ]
  tmux_keys Escape
  wait_until gone
}

@test "typing finds a window row; its preview names the bind and Enter dispatches it" {
  open_menu
  # The live reload lands before typing, as in the dropdown test above.
  wait_until 'screen_matches "A good chip +OK 3"'
  tmux_type launcher
  wait_until 'screen_matches "app launcher +Super\\+D"'
  wait_until 'screen_has "wofi --show drun"'
  tmux_keys Enter
  wait_until gone
  wait_until '[ -s "$FX/dispatched" ]'
  assert_equal "$(cat "$FX/dispatched")" "dispatch hl.dsp.exec_cmd([==[wofi --show drun]==])"
}
