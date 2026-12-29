#!/usr/bin/env bats
# machine_mode.sh: the waybar chip. What these pin: the mode's initial in every mode, open included,
# neutral because a mode is a choice and not a health state (dashboards.md rule 5); the hover is the
# command's own output, escaped; the module is wired for the toggle.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/hypr'
  sandbox_init basic
  MODULE="$REPO_ROOT/.config/waybar/machine_mode.sh"
  ICON=$'\uf1de' # nf-fa-sliders, as an escape so no editor can strip it
  export FX="$BATS_TEST_TMPDIR" AGENT_HOLD_DIR="$BATS_TEST_TMPDIR/holds"
  ln -s "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"
  mkdir -p "$HOME/.agent"
  # The module and the click call kblab by its path, as waybar's environment finds it; the stub runs machine-mode.
  mkdir -p "$HOME/.local/bin"
  ln -sf "$SANDBOX/bin/kblab" "$HOME/.local/bin/kblab"
}

mode() { printf 'MACHINE_MODE=%s\n' "$1" > "$HOME/.agent/machine-mode.env"; }

@test "the bar is the mode's initial and neutral in every mode, open included" {
  for m in reserved:R shared:S open:O full:F; do
    mode "${m%:*}"
    run "$MODULE"
    assert_success
    assert_equal "$(jq -r .text <<< "$output")" "$ICON ${m#*:}"
    assert_equal "$(jq -r .class <<< "$output")" ok
  done
}

@test "the hover is the command's own lines and the click hint" {
  mode shared
  run "$MODULE"
  tip="$(jq -r .tooltip <<< "$output")"
  [[ "$tip" == "mode: shared"* ]]
  [[ "$tip" == *"new agent sessions: as today"* ]]
  [[ "$tip" != *"local Unity runs"* ]]
  [[ "$tip" == *"click: next mode" ]]
}

@test "the module is gated, signalled and in the registry" {
  run grep -c 'modules.sh gate custom/machine-mode' "$REPO_ROOT/.config/waybar/config.base"
  assert_output 1
  run grep -c '^mode|.*|custom/machine-mode$' "$REPO_ROOT/.config/waybar/modules.registry"
  assert_output 1
  run grep -c '"custom/machine-mode",\?$' "$REPO_ROOT/.config/waybar/config.desktop"
  assert_output 1
}

@test "the chip sits right after the disk chip on the desktop bar, and not in the status group" {
  run grep -A1 '"custom/storage",' "$REPO_ROOT/.config/waybar/config.desktop"
  assert_line --partial '"custom/machine-mode",'
  run awk '/"group\/status": \{/,/\]/' "$REPO_ROOT/.config/waybar/config.base"
  refute_output --partial machine-mode
}

@test "each pinbar-mode leaf sets the mode of its own key" {
  run hypr_dump registry
  assert_success
  local reg=$output
  run jq -r '.[] | select(.submap == "pinbar-mode") | "\(.key) \(.description)|\(.dispatcher) \(.arg)"' <<<"$reg"
  for m in r:reserved s:shared o:open f:full; do
    assert_line "${m%:*} ${m#*:}|exec \$HOME/.local/bin/kblab setting mode ${m#*:}"
  done
  assert_line 'escape back|submap pinbar'
  assert_line 'q exit|submap reset'
  run jq -r '.[] | select(.submap == "pinbar" and .key == "m") | "\(.description)|\(.dispatcher) \(.arg)"' <<<"$reg"
  assert_output 'machine mode >|submap pinbar-mode'
}

# The click: switch, then one popup with was and now, Undo, Infra and CI. `desk` is a stub that
# records its arguments and answers with the action the test names (what --wait prints).
click_setup() {
  CLICK="$REPO_ROOT/.config/waybar/machine_mode_click.sh"
  mkdir -p "$HOME/.local/bin"
  ln -sf "$REPO_ROOT/.local/bin/machine-mode" "$HOME/.local/bin/machine-mode"
  printf '#!/usr/bin/env bash\nif [ "$1" = notify ]; then printf "%%s\\n" "$*" >> "$FX/desk.log"; printf "%%s" "${ACT:-}"; fi\n' > "$HOME/.local/bin/desk"
  printf '#!/usr/bin/env bash\necho "kitty $*" >> "$FX/hub.log"\n' > "$SANDBOX/bin/kitty"
  printf '#!/usr/bin/env bash\nif [ "$1" = -f ]; then shift; fi\nexec "$@"\n' > "$SANDBOX/bin/setsid"
  printf '#!/usr/bin/env bash\necho "${PRESENCE:-here 0 tmux}"\n' > "$SANDBOX/bin/fleet-presence"
  chmod +x "$HOME/.local/bin/desk" "$SANDBOX/bin/kitty" "$SANDBOX/bin/setsid" "$SANDBOX/bin/fleet-presence"
}

@test "a click switches to the next mode and the popup says was, now and who set it, with three actions" {
  click_setup
  mode shared
  run "$CLICK"
  assert_success
  assert_equal "$(sed -n 's/^MACHINE_MODE=//p' "$HOME/.agent/machine-mode.env")" open
  run cat "$FX/desk.log"
  assert_output --partial "notify show machine-mode"
  assert_output --partial "Machine mode: open"
  assert_output --partial "was shared, set by hand"
  assert_output --partial "-A undo=Undo -A infra=Infra -A ci=CI"
}

@test "the Undo action puts the mode back, Infra and CI open the hub on their tabs, no action does nothing" {
  click_setup
  mode shared
  ACT=undo run "$CLICK"
  assert_success
  assert_equal "$(sed -n 's/^MACHINE_MODE=//p' "$HOME/.agent/machine-mode.env")" shared
  ACT=infra run "$CLICK"
  ACT=ci run "$CLICK"
  run cat "$FX/hub.log"
  assert_line --partial "--tab infra machines"
  assert_line --partial "--tab infra ci"
  mode shared
  ACT= run "$CLICK"
  assert_equal "$(sed -n 's/^MACHINE_MODE=//p' "$HOME/.agent/machine-mode.env")" open
}

@test "an Undo that a newer switch outran is refused in a second popup and leaves the mode alone" {
  click_setup
  mode shared
  # The popup's wait ends in an Undo, but another switch landed while it was up.
  cat > "$HOME/.local/bin/desk" <<'STUB'
#!/usr/bin/env bash
if [ "$1" = notify ]; then
  printf '%s\n' "$*" >> "$FX/desk.log"
  case "$*" in *"Undo refused"*) ;; *) "$HOME/.local/bin/machine-mode" reserved >/dev/null; echo undo ;; esac
fi
STUB
  run "$CLICK"
  assert_success
  assert_equal "$(sed -n 's/^MACHINE_MODE=//p' "$HOME/.agent/machine-mode.env")" reserved
  run cat "$FX/desk.log"
  assert_output --partial "Undo refused"
  assert_output --partial "newer switch was made since"
}

@test "the chip's click runs the wrapper, not the bare switch" {
  run grep -F '"on-click": "$HOME/.config/waybar/machine_mode_click.sh"' "$REPO_ROOT/.config/waybar/config.base"
  assert_success
  assert_output --partial 'machine_mode_click.sh'
}
