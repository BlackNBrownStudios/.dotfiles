#!/usr/bin/env bats
# kblab-app: a site's url maps to the app id Chromium gives its --app window (the forms below were
# read off real windows), a view maps to the panel's gaps, and every Hyprland and Chromium call is
# a stub. The negative control: with views.conf missing it says so and touches no window.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SUBJECT="$REPO_ROOT/.local/bin/kblab-app"
  BIN="$SANDBOX/app-bin"; CALLS="$SANDBOX/calls"; NOTES="$SANDBOX/notes"
  export KBLAB_APP_CONF="$SANDBOX/conf" XDG_STATE_HOME="$SANDBOX/state" XDG_DATA_HOME="$SANDBOX/data"
  export HOME_CONFIG="$SANDBOX/hc" PATH="$BIN:$PATH" CALLS NOTES SPECIAL="" CLIENTS='[]'
  mkdir -p "$BIN" "$KBLAB_APP_CONF" "$HOME_CONFIG/scripts/ingress"
  cp "$REPO_ROOT/.config/kblab-app/views.conf" "$KBLAB_APP_CONF/"
  printf '%s\n' 'front https://lab.example/' 'section overview https://lab.example/' \
    'section agents https://agents.lab.example/' 'section ops https://ops.lab.example/' >"$KBLAB_APP_CONF/sites.conf"
  printf '#!/usr/bin/env bash\nprintf "Agents\\tOther\\thttps://agents.lab.example\\n"\n' \
    >"$HOME_CONFIG/scripts/ingress/gen-ha-launcher.py"
  chmod +x "$HOME_CONFIG/scripts/ingress/gen-ha-launcher.py"
  stub hyprctl 'case "$1" in
    monitors) printf "[{\"name\":\"M\",\"focused\":true,\"width\":3840,\"height\":2160,\"scale\":2,\"specialWorkspace\":{\"name\":\"%s\"}}]" "$SPECIAL" ;;
    clients) printf "%s" "$CLIENTS" ;;
    *) printf "%s\n" "$*" >>"$CALLS" ;;
  esac'
  stub chromium 'echo "chromium $*" >>"$CALLS"'
  stub firefox 'echo "firefox $*" >>"$CALLS"'
  stub setsid 'shift; "$@"'
  stub notify-send 'echo "$2" >>"$NOTES"'
}

stub() { printf '#!/usr/bin/env bash\n%s\n' "$2" >"$BIN/$1"; chmod +x "$BIN/$1"; }

@test "a url maps to Chromium's app id: host, then the path with / as _" {
  . "$SUBJECT"
  assert_equal "$(app_id https://example.com/)" chrome-example.com__-kblab
  assert_equal "$(app_id https://example.org/a/b)" chrome-example.org__a_b-kblab
  assert_equal "$(app_id https://example.com)" chrome-example.com__-kblab
  assert_equal "$(app_id 'https://Agents.Example:8443/x?y=1#z')" chrome-agents.example__x-kblab
}

@test "each view sets the panel's gaps from views.conf, in percent of the monitor plus the pad" {
  . "$SUBJECT"
  assert_equal "$(view_gaps side 1920 1080)" "12 12 12 1068"
  assert_equal "$(view_gaps wide 1920 1080)" "12 12 12 588"
  assert_equal "$(view_gaps full 1920 1080)" "12 12 12 12"
  run view_gaps nope 1920 1080
  assert_failure
}

@test "cycle walks the views in file order and wraps" {
  . "$SUBJECT"
  assert_equal "$(next_view side)" wide
  assert_equal "$(next_view wide)" full
  assert_equal "$(next_view full)" side
  assert_equal "$(next_view gone)" side
}

@test "a site not open launches its app window in the kblab profile and shows the panel" {
  run "$SUBJECT" open https://agents.lab.example/
  assert_success
  run cat "$CALLS"
  assert_line --partial "set_enabled(false)"
  assert_line --partial "left = 1068"
  assert_line "dispatch hl.dsp.workspace.toggle_special('kblab')"
  assert_line "chromium --user-data-dir=$SANDBOX/data/kblab-app --profile-directory=kblab --no-first-run --no-default-browser-check --app=https://agents.lab.example/"
}

@test "a site already open is focused by its address, with no second window" {
  export SPECIAL=special:kblab CLIENTS='[{"class":"kitty","address":"0x1"},{"class":"chrome-agents.lab.example__-kblab","address":"0x2"}]'
  run "$SUBJECT" open https://agents.lab.example/
  assert_success
  run cat "$CALLS"
  assert_line "dispatch hl.dsp.focus({ window = 'address:0x2' })"
  refute_line --partial chromium
  refute_line --partial toggle_special
}

@test "view cycle saves the next view and applies its gaps" {
  run "$SUBJECT" view cycle
  assert_success
  assert_equal "$(cat "$XDG_STATE_HOME/kblab-app/view")" wide
  run grep -c "left = 588" "$CALLS"
  assert_output 1
}

@test "toggle hides a shown panel, and an empty panel opens the front door" {
  SPECIAL=special:kblab run "$SUBJECT" toggle
  assert_success
  assert_equal "$(cat "$CALLS")" "dispatch hl.dsp.workspace.toggle_special('kblab')"
  rm "$CALLS"
  run "$SUBJECT" toggle
  assert_success
  run cat "$CALLS"
  assert_line --partial "--app=https://lab.example/"
}

@test "a section not served yet says so and opens nothing" {
  run "$SUBJECT" section ops
  assert_success
  assert_equal "$(cat "$NOTES")" "ops is not served yet"
  assert [ ! -e "$CALLS" ]
  run "$SUBJECT" section agents
  assert_success
  run cat "$CALLS"
  assert_line --partial "--app=https://agents.lab.example/"
}

@test "views.conf missing: a note names the file and no window is touched" {
  rm "$KBLAB_APP_CONF/views.conf"
  for verb in toggle "view side" "open https://agents.lab.example/"; do
    # shellcheck disable=SC2086 # verb is the words of one call
    run "$SUBJECT" $verb
    assert_failure
  done
  run cat "$NOTES"
  assert_line "views.conf missing: $KBLAB_APP_CONF/views.conf"
  assert [ ! -e "$CALLS" ]
}

@test "route: the front door's host and hosts under it open in the panel, any other in the browser" {
  for url in https://lab.example/x https://Agents.lab.example/a?b=1 HTTPS://ops.lab.example/; do
    run "$SUBJECT" route "$url"
    assert_success
  done
  for url in https://example.org/ 'https://evil.example/?u=lab.example' 'https://evillab.example/' \
    'https://evil.example\@lab.example/' file:///tmp/a.html; do
    run "$SUBJECT" route "$url"
    assert_success
  done
  run grep -o -- "--app=.*" "$CALLS"
  assert_output "--app=https://lab.example/x
--app=https://Agents.lab.example/a?b=1
--app=https://ops.lab.example/"
  run grep '^firefox' "$CALLS"
  assert_output "firefox https://example.org/
firefox https://evil.example/?u=lab.example
firefox https://evillab.example/
firefox https://evil.example\\@lab.example/
firefox file:///tmp/a.html"
}

@test "route with sites.conf missing: a note names the file and the link still opens in the browser" {
  rm "$KBLAB_APP_CONF/sites.conf"
  run "$SUBJECT" route https://lab.example/x
  assert_success
  assert_equal "$(cat "$NOTES")" "sites.conf missing: $KBLAB_APP_CONF/sites.conf"
  assert_equal "$(cat "$CALLS")" "firefox https://lab.example/x"
}

@test "route: a kblab link the panel cannot open still opens in the browser after the note" {
  stub hyprctl 'exit 1'
  run "$SUBJECT" route https://agents.lab.example/x
  assert_success
  assert_equal "$(cat "$NOTES")" "could not read the focused monitor from hyprctl"
  assert_equal "$(cat "$CALLS")" "firefox https://agents.lab.example/x"
}

@test "route refuses a views.conf browser that would hand the link back to the default browser" {
  sed -i 's/^browser .*/browser xdg-open/' "$KBLAB_APP_CONF/views.conf"
  run "$SUBJECT" route https://example.org/
  assert_failure
  assert_equal "$(cat "$NOTES")" "views.conf browser must name a browser, not an opener: xdg-open"
  assert [ ! -e "$CALLS" ]
}

@test "kblab-open.desktop hands http and https links to kblab-app route" {
  local entry="$REPO_ROOT/.local/share/applications/kblab-open.desktop"
  run grep -x 'Exec=kblab-app route %u' "$entry"
  assert_success
  run grep -x 'MimeType=x-scheme-handler/http;x-scheme-handler/https;' "$entry"
  assert_success
}

@test "route refuses an argument that is not a link, so the browser never reads it as an option" {
  run "$SUBJECT" route --kiosk
  assert_failure
  assert_equal "$(cat "$NOTES")" "not a link: --kiosk"
  assert [ ! -e "$CALLS" ]
}

@test "a site listed with an empty group still counts as served" {
  printf '#!/usr/bin/env bash\nprintf "Ops\\t\\thttps://ops.lab.example\\n"\n' \
    >"$HOME_CONFIG/scripts/ingress/gen-ha-launcher.py"
  run "$SUBJECT" section ops
  assert_success
  run cat "$CALLS"
  assert_line --partial "--app=https://ops.lab.example/"
}
