#!/usr/bin/env bats
# .githooks/post-merge restarts noctalia.service when a merge in the stowed checkout changed the
# Noctalia plugins: Noctalia's hot reload misses a file git replaced, so without the restart a
# pulled chip.luau never loads. It also reloads systemd --user when a merge changed a user unit,
# reloads a running sketchybar when a merge changed its config, links a Hyprland file a merge added and reloads a running Hyprland, renders Codex's hooks when a merge changed them, and re-renders a missing generated theme file, and a merge anywhere else does none of these. Each test merges in a throwaway repo with a stub systemctl.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export FX="$BATS_TEST_TMPDIR"
  printf '#!/usr/bin/env bash\necho "systemctl $*" >> "$FX/calls.log"\n{ [ "${NOCTALIA_ACTIVE:-1}" = 1 ] || [ "$2" != is-active ]; } && { [ "${RELOAD_FAILS:-0}" = 0 ] || [ "$2" != daemon-reload ]; }\n' > "$SANDBOX/bin/systemctl"
  chmod +x "$SANDBOX/bin/systemctl"
  printf '#!/usr/bin/env bash\necho "sketchybar $*" >> "$FX/calls.log"\n[ "${BAR_RUNNING:-1}" = 1 ]\n' > "$SANDBOX/bin/sketchybar"
  chmod +x "$SANDBOX/bin/sketchybar"
  printf '#!/usr/bin/env bash\necho "hyprctl $*" >> "$FX/calls.log"\n[ "${HYPR_RUNNING:-1}" = 1 ]\n' > "$SANDBOX/bin/hyprctl"
  chmod +x "$SANDBOX/bin/hyprctl"
  REPO="$SANDBOX/repo"
  git init -q -b main "$REPO"
  # not in the repo's config: its pre-commit refuses a clone-local identity (local-identity)
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
  git -C "$REPO" config core.hooksPath "$REPO_ROOT/.githooks"
  mkdir -p "$REPO/.local/share/noctalia/plugins/dotfiles-chips" "$REPO/docs" "$REPO/.config/systemd/user" "$REPO/.config/environment.d"
  echo one > "$REPO/.local/share/noctalia/plugins/dotfiles-chips/chip.luau"
  echo one > "$REPO/.config/systemd/user/demo.service"
  echo one > "$REPO/docs/desk.md"
  echo one > "$REPO/.config/environment.d/10-path.conf"
  mkdir -p "$REPO/.config/sketchybar"
  echo one > "$REPO/.config/sketchybar/sketchybarrc"
  mkdir -p "$REPO/.config/hypr/conf" "$REPO/.local/bin"
  echo one > "$REPO/.config/hypr/conf/rules.lua"
  printf '#!/bin/sh\necho "deploy $*" >> "$FX/calls.log"\nexit "${DEPLOY_RC:-0}"\n' > "$REPO/.local/bin/dotfiles-deploy"
  chmod +x "$REPO/.local/bin/dotfiles-deploy"
  mkdir -p "$REPO/.config/codex" "$HOME/.codex"
  unset CODEX_HOME
  echo one > "$REPO/.config/codex/hooks.json"
  printf '#!/bin/sh\necho "codex-sync $(cat "$DOTFILES/.config/codex/hooks.json")" >> "$FX/calls.log"\nexit "${SYNC_RC:-0}"\n' > "$REPO/.config/codex/sync-codex-home.sh"
  chmod +x "$REPO/.config/codex/sync-codex-home.sh"
  git -C "$REPO" add -A && git -C "$REPO" commit -qm base
  export DOTFILES="$REPO"
}

# merge_change <path>: change <path> on a branch, then fast-forward main onto it in $REPO.
merge_change() {
  git -C "$REPO" checkout -q -b change
  echo two > "$REPO/$1"
  git -C "$REPO" add -A && git -C "$REPO" commit -qm change
  git -C "$REPO" checkout -q main
  : > "$FX/calls.log"
  (cd "$REPO" && git merge -q --ff-only change)
}

restarts() { grep -c 'restart noctalia.service' "$FX/calls.log" || true; }

@test "a merge that changes a plugin restarts noctalia" {
  run merge_change .local/share/noctalia/plugins/dotfiles-chips/chip.luau
  assert_success
  assert_output --partial 'restarting noctalia.service'
  [ "$(restarts)" = 1 ]
}

@test "a merge that leaves the plugins alone restarts nothing" {
  run merge_change docs/desk.md
  assert_success
  [ "$(restarts)" = 0 ]
}

@test "a stopped noctalia is not started by a merge" {
  export NOCTALIA_ACTIVE=0
  run merge_change .local/share/noctalia/plugins/dotfiles-chips/chip.luau
  assert_success
  [ "$(restarts)" = 0 ]
}

@test "a merge outside the stowed checkout restarts nothing" {
  export DOTFILES="$SANDBOX/elsewhere"
  mkdir -p "$DOTFILES"
  run merge_change .local/share/noctalia/plugins/dotfiles-chips/chip.luau
  assert_success
  [ "$(restarts)" = 0 ]
}

bar_reloads() { grep -c 'sketchybar --reload' "$FX/calls.log" || true; }

@test "a merge that changes the sketchybar config reloads the running bar" {
  run merge_change .config/sketchybar/sketchybarrc
  assert_success
  assert_output --partial 'reloading sketchybar'
  [ "$(bar_reloads)" = 1 ]
}

@test "a merge that leaves the sketchybar config alone does not reload the bar" {
  run merge_change docs/desk.md
  assert_success
  [ "$(bar_reloads)" = 0 ]
}

@test "a bar that is not running is not reloaded by a merge" {
  export BAR_RUNNING=0
  run merge_change .config/sketchybar/sketchybarrc
  assert_success
  [ "$(bar_reloads)" = 0 ]
}

reloads() { grep -c 'systemctl --user daemon-reload' "$FX/calls.log" || true; }

@test "a merge that changes a user unit reloads systemd --user" {
  run merge_change .config/systemd/user/demo.service
  assert_success
  assert_output --partial 'reloading systemd --user'
  [ "$(reloads)" = 1 ]
}

@test "a merge that changes environment.d reloads systemd --user" {
  run merge_change .config/environment.d/10-path.conf
  assert_success
  assert_output --partial 'reloading systemd --user'
  [ "$(reloads)" = 1 ]
}

@test "a merge that leaves the user units alone reloads nothing" {
  run merge_change docs/desk.md
  assert_success
  [ "$(reloads)" = 0 ]
}

@test "a merge outside the stowed checkout reloads nothing" {
  export DOTFILES="$SANDBOX/elsewhere"
  mkdir -p "$DOTFILES"
  run merge_change .config/systemd/user/demo.service
  assert_success
  [ "$(reloads)" = 0 ]
}

@test "a failed daemon-reload says so and does not fail the merge" {
  export RELOAD_FAILS=1
  run merge_change .config/systemd/user/demo.service
  assert_success
  assert_output --partial 'daemon-reload failed; run it by hand'
}

codex_syncs() { grep -c '^codex-sync' "$FX/calls.log" || true; }

@test "a merge that changes Codex's hooks renders the merged file for it (ar-11360)" {
  run merge_change .config/codex/hooks.json
  assert_success
  grep -qx 'codex-sync two' "$FX/calls.log"
  [ "$(codex_syncs)" = 1 ]
}

@test "a merge that leaves Codex's hooks alone, or on a host with no Codex, renders nothing" {
  run merge_change docs/desk.md
  assert_success
  [ "$(codex_syncs)" = 0 ]
  git -C "$REPO" branch -q -d change
  rmdir "$HOME/.codex"
  run merge_change .config/codex/hooks.json
  assert_success
  [ "$(codex_syncs)" = 0 ]
}

@test "a failed Codex sync says so and does not fail the merge" {
  export SYNC_RC=1
  run merge_change .config/codex/hooks.json
  assert_success
  assert_output --partial 'Codex sync failed'
}

# theme_switch_stub <root>: a theme-switch under <root> that logs its call instead of rendering.
theme_switch_stub() {
  mkdir -p "$1/.local/src/theme"
  printf '#!/usr/bin/env bash\necho "theme-switch $*" >> "$FX/calls.log"\n' > "$1/.local/src/theme/theme-switch"
  chmod +x "$1/.local/src/theme/theme-switch"
}

@test "a merge in the stowed checkout re-renders a missing generated theme file" {
  theme_switch_stub "$REPO"
  run merge_change docs/desk.md
  assert_success
  assert_output --partial 're-rendering'
  run grep -c '^theme-switch batman --only .*hyprland' "$FX/calls.log"
  assert_output 1
}

# A worktree merge ran the main checkout's theme-switch, which reloads the live Hyprland, on every
# merge while main lacked a new render (ar-3266). The merge runs in a linked worktree of the stowed
# repo, which has the theme-switch and is missing every render.
@test "a merge in a worktree of the stowed checkout renders no theme and restarts nothing" {
  theme_switch_stub "$REPO"
  local wt="$SANDBOX/wt"
  git -C "$REPO" worktree add -q -b wt-base "$wt"
  git -C "$wt" checkout -q -b wt-change
  echo two > "$wt/.local/share/noctalia/plugins/dotfiles-chips/chip.luau"
  git -C "$wt" commit -qam change
  git -C "$wt" checkout -q wt-base
  : > "$FX/calls.log"
  run bash -c 'cd "$1" && git merge -q --ff-only wt-change' _ "$wt"
  assert_success
  refute_output --partial 're-rendering'
  run grep -cE '^theme-switch|restart noctalia' "$FX/calls.log"
  assert_output 0
}

# The live config required conf/pip.lua before anything had linked it into ~/.config (ar-1292).
@test "a merge that adds a Hyprland module links it, then reloads Hyprland, a failed link elsewhere included" {
  export DEPLOY_RC=1
  run merge_change .config/hypr/conf/pip.lua
  assert_success
  run grep -E '^(deploy|hyprctl .* reload)' "$FX/calls.log"
  assert_output $'deploy --apply --missing\nhyprctl --instance 0 reload'
}

@test "a changed Hyprland file, or no running Hyprland, links and reloads nothing" {
  run merge_change .config/hypr/conf/rules.lua
  assert_success
  run grep -cE '^(deploy|hyprctl .* reload)' "$FX/calls.log"
  assert_output 0
  git -C "$REPO" branch -qD change
  export HYPR_RUNNING=0
  run merge_change .config/hypr/conf/pip.lua
  assert_success
  run grep -cE '^(deploy|hyprctl .* reload)' "$FX/calls.log"
  assert_output 0
}
