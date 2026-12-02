#!/usr/bin/env bats
# kblab-menu: the site list comes from home-config with the panel's sections first, the picked
# line is cut back to its url and handed to kblab-app, and a cancelled menu opens nothing. Every
# external command is a stub; kblab-app's own behaviour is kblab_app.bats.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SUBJECT="$REPO_ROOT/.local/bin/kblab-menu"
  BIN="$SANDBOX/menu-bin"; OPENED="$SANDBOX/opened"; FOCUSED="$SANDBOX/focused"; NOTES="$SANDBOX/notes"
  mkdir -p "$BIN" "$SANDBOX/hc/scripts/ingress"
  export HOME_CONFIG="$SANDBOX/hc" PATH="$BIN:$PATH" OPENED FOCUSED NOTES
  export KBLAB_APP_CONF="$SANDBOX/conf" XDG_STATE_HOME="$SANDBOX/state" XDG_DATA_HOME="$SANDBOX/data"
  mkdir -p "$KBLAB_APP_CONF"
  cp "$REPO_ROOT/.config/kblab-app/views.conf" "$KBLAB_APP_CONF/"
  cat >"$HOME_CONFIG/scripts/ingress/gen-ha-launcher.py" <<'EOF'
#!/usr/bin/env bash
[ "$1" = --list-sites ] || exit 2
printf 'Zeta\tOps\thttps://zeta.example\nAgents\tOther\thttps://agents.example\n'
EOF
  chmod +x "$HOME_CONFIG/scripts/ingress/gen-ha-launcher.py"
  stub chromium 'for a; do case "$a" in --app=*) echo "${a#--app=}" >>"$OPENED" ;; esac; done'
  stub setsid 'shift; "$@"'
  stub hyprctl 'case "$1" in
    monitors) echo "[{\"name\":\"M\",\"focused\":true,\"width\":1920,\"height\":1080,\"scale\":1,\"specialWorkspace\":{\"name\":\"\"}}]" ;;
    clients) echo "[]" ;;
    *) echo "$*" >>"$FOCUSED" ;;
  esac'
  stub notify-send 'echo "$2" >>"$NOTES"'
}

stub() { printf '#!/usr/bin/env bash\n%s\n' "$2" >"$BIN/$1"; chmod +x "$BIN/$1"; }

@test "the picked site opens in the kblab panel, not in Firefox" {
  stub wofi 'grep Agents'
  stub xdg-open 'echo "xdg-open $1" >>"$OPENED"'
  run "$SUBJECT"
  assert_success
  assert_equal "$(cat "$OPENED")" "https://agents.example"
  run cat "$FOCUSED"
  assert_line "dispatch hl.dsp.workspace.toggle_special('kblab')"
  refute_line --partial firefox
}

@test "the panel's sections come first, and a site that is a section is listed once" {
  printf '%s\n' 'front https://front.example' 'section agents HTTPS://Agents.example/' >"$KBLAB_APP_CONF/sites.conf"
  stub wofi 'cat >"$OPENED.menu"; exit 1'
  run "$SUBJECT"
  assert_success
  run cat "$OPENED.menu"
  assert_equal "${lines[0]}" "agents  |  section  |  HTTPS://Agents.example/"
  assert_equal "${lines[1]}" "Zeta  |  Ops  |  https://zeta.example"
  assert_equal "${#lines[@]}" 2
}

@test "the menu lists sites sorted with name, group and url" {
  stub wofi 'cat >"$OPENED.menu"; exit 1'
  run "$SUBJECT"
  assert_success
  assert_equal "$(head -1 "$OPENED.menu")" "Agents  |  Other  |  https://agents.example"
}

@test "a cancelled menu opens nothing" {
  stub wofi 'cat >/dev/null; exit 1'
  run "$SUBJECT"
  assert_success
  assert [ ! -e "$OPENED" ]
}

@test "a missing home-config says so and opens nothing" {
  stub wofi 'grep Agents'
  HOME_CONFIG="$SANDBOX/nope" run "$SUBJECT"
  assert_failure
  assert [ ! -e "$OPENED" ]
  run cat "$NOTES"
  assert_output --partial "home-config not found"
}
