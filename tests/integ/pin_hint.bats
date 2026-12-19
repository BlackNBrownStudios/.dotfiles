#!/usr/bin/env bats
# pin-hint.sh: the leader's which-key popup is the submap's described binds, read from
# `hyprctl binds -j`, so leader.lua is the only list of leader keys. What these pin: an
# undescribed bind never shows; keys sharing a description share an entry; a submap with no
# described binds says so instead of an empty popup; and every key in the real leader.lua's
# submaps has exactly one described bind, so a leaf added without one fails here.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/hypr'
  sandbox_init basic
  HINT="$REPO_ROOT/.config/waybar/pin-hint.sh"
  export FX="$BATS_TEST_TMPDIR"
  cat > "$SANDBOX/bin/hyprctl" <<'EOF'
#!/usr/bin/env bash
[ "$*" = "binds -j" ] && exec cat "$FX/binds.json"
exit 1
EOF
  # notify-send (reached through the real desk): the popup's arguments, one per line, and a
  # server id; gdbus logs what drop closes. Never the real desktop.
  cat > "$SANDBOX/bin/notify-send" <<'EOF'
#!/usr/bin/env bash
printf '%s\n' "$@" > "$FX/shown"
echo 41
EOF
  cat > "$SANDBOX/bin/gdbus" <<'EOF'
#!/usr/bin/env bash
[[ "$*" == *GetNameOwner* ]] && { echo "(':1.7',)"; exit; }
echo "gdbus ${*: -1}" >> "$FX/closed"
EOF
  chmod +x "$SANDBOX/bin/hyprctl" "$SANDBOX/bin/notify-send" "$SANDBOX/bin/gdbus"
  mkdir -p "$HOME/.local/bin" && ln -s "$REPO_ROOT/.local/bin/desk" "$HOME/.local/bin/desk"
  export XDG_RUNTIME_DIR="$FX/run"
  jq -n '[
    {submap: "", key: "A", dispatcher: "submap", arg: "pinbar", has_description: true, description: "pin leader"},
    {submap: "pinbar", key: "space", dispatcher: "exec", arg: "control-menu", has_description: true, description: "control menu"},
    {submap: "pinbar", key: "a", dispatcher: "exec", arg: "agent-panel", has_description: true, description: "agent panel"},
    {submap: "pinbar", key: "a", dispatcher: "exec", arg: "pin-hint.sh close", has_description: false, description: ""},
    {submap: "pinbar", key: "u", dispatcher: "submap", arg: "pinbar-utils", has_description: true, description: "utils >"},
    {submap: "pinbar", key: "escape", dispatcher: "submap", arg: "reset", has_description: true, description: "exit"},
    {submap: "pinbar", key: "q", dispatcher: "submap", arg: "reset", has_description: true, description: "exit"},
    {submap: "pinbar-git", key: "s", dispatcher: "exec", arg: "git status", has_description: true, description: "dotfiles git status"},
    {submap: "pinbar-guitar", key: "k", dispatcher: "exec", arg: "guitar-mode katana", has_description: true, description: "katana"}
  ]' > "$FX/binds.json"
}

# notify-send -p -h HINT -t MS -u low TITLE BODY: the title is argument 8, the body the rest.
title() { sed -n 8p "$FX/shown"; }
body() { sed -n '9,$p' "$FX/shown"; }

@test "the popup carries the replace hint, and close shuts the id the server gave it" {
  run "$HINT" main
  assert_success
  assert_equal "$(sed -n 3p "$FX/shown")" "string:x-canonical-private-synchronous:pin-hint"
  run "$HINT" close
  assert_success
  assert_equal "$(cat "$FX/closed")" "gdbus 41"
  # Nothing left to close: a second close calls nothing.
  run "$HINT" close
  assert_equal "$(wc -l < "$FX/closed")" 1
}

@test "the main popup is pinbar's described binds, two to a line, esc and q sharing 'exit'" {
  run "$HINT" main
  assert_success
  assert_equal "$(title)" " pin leader"
  assert_equal "$(body)" "space control menu      a agent panel
u utils >               esc/q exit"
  refute_output --partial "pin-hint.sh close"
}

@test "a sub-level reads its own submap and title" {
  run "$HINT" git
  assert_success
  assert_equal "$(title)" " pin / git"
  assert_equal "$(body)" "s dotfiles git status"
}

@test "any submap leader.lua adds shows, with no list in pin-hint.sh to extend" {
  run "$HINT" guitar
  assert_success
  assert_equal "$(title)" " pin / guitar"
  assert_equal "$(body)" "k katana"
}

@test "a submap with no described binds says so, not a blank popup" {
  run "$HINT" sync
  assert_success
  assert_equal "$(body)" "no described binds in submap pinbar-sync (hyprctl binds -j)"
  run "$HINT" ../nope
  assert_failure 2
}

# undescribed [config-dir]: each leader submap key whose described-bind count is not exactly one.
undescribed() {
  hypr_dump binds "$@" | awk -F'\t' '
    $1 ~ /^pinbar/ { k = $1 " " $2; n[k] += 0; if ($3 != "") n[k]++ }
    END { for (k in n) if (n[k] != 1) { print k ": " n[k] " described"; bad = 1 } exit bad }'
}

@test "every key in the real leader submaps has exactly one described bind" {
  run undescribed
  assert_success
  # The same check fails a leaf with no description.
  cp -r "$REPO_ROOT/.config/hypr" "$FX/hypr"
  sed -i 's/leaf("a", "agent panel",/leaf("a", "",/' "$FX/hypr/conf/leader.lua"
  run undescribed "$FX/hypr"
  assert_failure
  assert_output "pinbar-agents a: 0 described"
}
