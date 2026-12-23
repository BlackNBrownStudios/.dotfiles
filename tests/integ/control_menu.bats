#!/usr/bin/env bats
# control-menu: every waybar chip's hover from the keyboard (leader Space). What these pin: the
# rows are modules.registry and nothing else; what a chip runs and what a click does come from the
# waybar config, so a hidden chip still lists and previews; a registry row the config lacks is
# shown, never dropped; a failing chip shows why; Pango becomes terminal text; the window rows are
# the described exec binds with the chord that reaches each. The real-config test parses
# config.base and config.pin-full, so a comment added mid-line fails here first.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  MENU="$REPO_ROOT/.local/bin/control-menu"
  W="$XDG_CONFIG_HOME/waybar"
  mkdir -p "$W" "$XDG_STATE_HOME/waybar"
  cp "$REPO_ROOT/.config/waybar/pango.sh" "$W/"
  export FX="$BATS_TEST_TMPDIR"
  cat > "$W/modules.registry" <<'EOF'
# key|label|ids
ok|A good chip|custom/ok
bad|A failing chip|custom/bad
gone|Not in the config|custom/gone
EOF
  cat > "$FX/ok.sh" <<'EOF'
#!/usr/bin/env bash
jq -cn '{text: "<b>OK</b> 3", tooltip: "<b>Head</b> <span color='"'"'#ff0000'"'"'>red</span> after\nline two &amp; more", class: "ok"}'
EOF
  printf '#!/usr/bin/env bash\necho "prometheus down" >&2\nexit 4\n' > "$FX/bad.sh"
  chmod +x "$FX/ok.sh" "$FX/bad.sh"
  # hyprctl: `repl` serves the bind registry from $FX/binds.json (no binds unless a test writes
  # some), anything else is logged, so no test reaches the live compositor.
  echo '[]' > "$FX/binds.json"
  cat > "$SANDBOX/bin/hyprctl" <<'EOF'
#!/usr/bin/env bash
[ "$*" = "repl return hypr_binds_json()" ] && exec cat "$FX/binds.json"
printf '%s\n' "$*" >> "$FX/dispatched"
EOF
  chmod +x "$SANDBOX/bin/hyprctl"
  # hub: `tabs` lists two, `--once --tab X` prints a page; kitty logs what it would open.
  export HUB="$FX/hub"
  cat > "$HUB" <<'EOF'
#!/usr/bin/env bash
[ "$*" = tabs ] && exec printf 'home\tHome\tWhat needs me?\nqueue\tQueue\tWhat will agents do next?\n'
echo "hub page: $* at ${COLUMNS:-?} columns"
EOF
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "$FX/opened"\n' > "$SANDBOX/bin/kitty"
  chmod +x "$HUB" "$SANDBOX/bin/kitty"
  # The gate prefix points at a modules.sh that does not exist: the menu must run what is behind it.
  cat > "$W/config.base" <<EOF
// -*- mode: jsonc -*-
{
    // a whole-line comment
    "custom/ok": {
        "exec": "\$HOME/.config/waybar/modules.sh gate custom/ok $FX/ok.sh",
        "on-click": "echo left > $FX/clicked",
        "on-click-right": "echo right > $FX/clicked"
    },
    "custom/bad": {
        "exec": "\$HOME/.config/waybar/modules.sh gate custom/bad $FX/bad.sh",
        "on-click": "xdg-open https://example.com/x"
    }
}
EOF
}

@test "rows are the registry in order; a chip the config lacks is named, not dropped" {
  run "$MENU" rows
  assert_success
  assert_equal "$(cut -f1 <<< "$output" | tr '\n' ' ')" "ok bad gone hub hub "
  assert_line --partial "(not in the waybar config: custom/gone)"
}

@test "rows --live carry each chip's bar text without markup; a chip hidden on the bar still lists" {
  echo custom/ok > "$XDG_STATE_HOME/waybar/modules.off"
  run "$MENU" rows --live
  assert_success
  assert_line --regexp $'^ok\tok +A good chip +OK 3 +\\(hidden on bar\\)$'
  assert_line --regexp $'^bad\t.*A failing chip +-$'
}

@test "rows --live: a chip whose exec hangs is marked timed out at the cap; the others keep their text" {
  # The hung chip leaves a child holding a fifo's write end open. The reader sees EOF only once the
  # whole process group is dead, so a kill that spares the child fails here without a sleep.
  mkfifo "$FX/held"
  echo 'hang|A hung chip|custom/hang' >> "$W/modules.registry"
  printf '#!/usr/bin/env bash\nexec 9>"$FX/held"\nsleep 60 &\nwait\n' > "$FX/hang.sh"
  chmod +x "$FX/hang.sh"
  sed -i '$d' "$W/config.base"
  cat >> "$W/config.base" <<EOF
    ,
    "custom/hang": { "exec": "\$HOME/.config/waybar/modules.sh gate custom/hang $FX/hang.sh" }
}
EOF
  timeout 30 cat "$FX/held" >/dev/null &
  local reader=$!
  export CONTROL_MENU_CHIP_CAP=2
  # The outer timeout is the bound: uncapped, the chip runs 60 s and this returns 124.
  run timeout 20 "$MENU" rows --live
  assert_success
  assert_line --regexp $'^hang\thang +A hung chip +\\(timed out\\)$'
  assert_line --regexp $'^ok\tok +A good chip +OK 3 *$'
  wait "$reader"
}

@test "preview runs the command behind the gate and turns Pango into terminal colour" {
  run "$MENU" preview ok
  assert_success
  assert_line --index 0 $'\e[1mHead\e[0m \e[38;2;255;0;0mred\e[0m after'
  assert_line --index 1 "line two & more"
  assert_line "enter: echo left > $FX/clicked"
  assert_line "alt-enter: echo right > $FX/clicked"
}

@test "a failing chip's preview says its exit code and stderr, not a blank pane" {
  run "$MENU" preview bad
  assert_success
  assert_line "custom/bad: exit 4, no output"
  assert_line "prometheus down"
  assert_line "enter: xdg-open https://example.com/x"
  refute_line --partial "alt-enter"
}

@test "click runs the chip's on-click, and right runs its on-click-right" {
  mkfifo "$FX/clicked"
  run "$MENU" click ok
  assert_success
  run timeout 5 cat "$FX/clicked"
  assert_output left
  run "$MENU" click ok right
  run timeout 5 cat "$FX/clicked"
  assert_output right
}

@test "a click the chip does not have fails and says so" {
  run "$MENU" click bad right
  assert_failure
  assert_output "bad has no on-click-right"
}

# Super+D, the leader entry (two chords reach it; the first wins), a nested leaf, an Esc back to
# a parent that must not count as the way in, an undescribed bind, and a non-exec described one.
write_binds() {
  jq -n '[
    {submap: "", modmask: 64, key: "D", dispatcher: "exec", arg: "wofi --show drun", has_description: true, description: "app launcher"},
    {submap: "", modmask: 64, key: "Q", dispatcher: "killactive", arg: "", has_description: false, description: ""},
    {submap: "", modmask: 72, key: "R", dispatcher: "exec", arg: "gungan stream", has_description: true, description: "stream transcription"},
    {submap: "", modmask: 64, key: "A", dispatcher: "submap", arg: "pinbar", has_description: true, description: "pin leader"},
    {submap: "", modmask: 5, key: "A", dispatcher: "submap", arg: "pinbar", has_description: true, description: "pin leader"},
    {submap: "pinbar", modmask: 0, key: "a", dispatcher: "exec", arg: "kitty -e agent-panel", has_description: true, description: "agent panel"},
    {submap: "pinbar", modmask: 0, key: "t", dispatcher: "submap", arg: "pinbar-timebox", has_description: true, description: "timebox >"},
    {submap: "pinbar-timebox", modmask: 0, key: "escape", dispatcher: "submap", arg: "pinbar", has_description: true, description: "back"},
    {submap: "pinbar-timebox", modmask: 0, key: "p", dispatcher: "exec", arg: "timebox pause", has_description: true, description: "pause"}
  ]' > "$FX/binds.json"
}

@test "window rows: each described exec bind after the chips, with the chord that reaches it" {
  write_binds
  run "$MENU" rows
  assert_success
  assert_equal "$(cut -f1 <<< "$output" | tr '\n' ' ')" "ok bad gone hub hub win win win win "
  assert_line $'win\twindow    app launcher                       Super+D\twofi --show drun'
  assert_line --regexp $'^win\twindow +stream transcription +Super\\+Alt\\+R\tgungan stream$'
  assert_line --regexp $'^win\twindow +agent panel +Super\\+A a\tkitty -e agent-panel$'
  assert_line --regexp $'^win\twindow +pause +Super\\+A t p\ttimebox pause$'
  refute_output --partial "pin-hint.sh close"
  refute_output --partial "timebox >"
}

@test "a window row's Enter runs its bind through hyprctl dispatch exec_cmd; its preview names it" {
  write_binds
  run "$MENU" preview win "timebox pause"
  assert_success
  assert_line "timebox pause"
  run "$MENU" click win left "timebox pause"
  assert_success
  assert_equal "$(cat "$FX/dispatched")" "dispatch hl.dsp.exec_cmd([==[timebox pause]==])"
  run "$MENU" click win left
  assert_failure
}

@test "hub rows are hub tabs; the preview is that tab's page and Enter opens it as a popup" {
  run "$MENU" rows
  assert_success
  assert_line --regexp $'^hub\thub +Queue +What will agents do next\\?\tqueue$'
  FZF_PREVIEW_COLUMNS=61 run "$MENU" preview hub queue
  assert_success
  assert_line "hub page: --once --tab queue at 61 columns"
  assert_line "enter: hub --popup --tab queue"
  run "$MENU" click hub left queue
  assert_success
  assert_output --partial "hub page: --popup --tab queue"
  [ ! -e "$FX/opened" ]
}

# The 11-05 ask: walk the dropdowns from the keyboard and Esc back out. A click that opens a
# terminal window runs in the menu's own window and fzf comes back to the list (execute); one
# that goes elsewhere is launched and the menu closes (become).
@test "a terminal dropdown runs in place and comes back to the list; anything else closes the menu" {
  write_binds
  jq '. + {"custom/term": {"exec": "true", "on-click": "kitty --class floating-term -e sh -c '"'"'echo dropped > \"$FX/inline\"'"'"'"}}' \
    <(sed '/^[[:space:]]*\/\//d' "$W/config.base") > "$FX/conf" && mv "$FX/conf" "$W/config.base"
  echo 'term|A dropdown chip|custom/term' >> "$W/modules.registry"

  run "$MENU" action term left
  assert_output "execute($MENU click {1} left {3})"
  run "$MENU" action hub left queue
  assert_output "execute($MENU click {1} left {3})"
  run "$MENU" action win left "kitty --class floating-term -e agent-panel"
  assert_output "execute($MENU click {1} left {3})"

  # Negative control: a shell click, a URL and a non-terminal bind close the menu.
  run "$MENU" action ok left
  assert_output "become($MENU click {1} left {3})"
  run "$MENU" action bad left
  assert_output "become($MENU click {1} left {3})"
  run "$MENU" action win left "timebox pause"
  assert_output "become($MENU click {1} left {3})"

  # In place means this process, not a new kitty.
  run "$MENU" click term
  assert_success
  assert_equal "$(cat "$FX/inline")" dropped
  [ ! -e "$FX/opened" ]
}

@test "ctrl-d and ctrl-u scroll the chip's hover on the keys every panel shares" {
  # A stub fzf records every --bind the menu hands it.
  cat > "$SANDBOX/bin/fzf" <<'EOF'
#!/usr/bin/env bash
for a in "$@"; do
  case "$a" in --bind=*) printf '%s\n' "${a#--bind=}" >> "$FX/binds" ;; esac
done
EOF
  chmod +x "$SANDBOX/bin/fzf"
  run "$MENU" menu
  assert_success
  run cat "$FX/binds"
  assert_line 'ctrl-d:preview-half-page-down,ctrl-u:preview-half-page-up,page-down:preview-page-down,page-up:preview-page-up'
  # Negative control: the menu's own keys are still there beside them.
  assert_line "ctrl-r:transform($MENU on ctrl-r)"
}

# fzf can drop a read's final result when a search is asked for during the read, and a `wait` on it
# never ends (ar-11540). The race needs both in one matcher pickup, which no test can force, so
# these pin what rules it out: no wait and no search while a read is in flight.
@test "an Enter during a read only marks the prompt; the load runs it, and no key waits on a read" {
  local p k
  export CONTROL_MENU_MARK="$FX/mark" FZF_POS=1 FZF_QUERY=
  for p in 'control opening' 'control loading'; do
    for k in enter alt-enter; do
      FZF_PROMPT="$p> " run "$MENU" on "$k"
      assert_output "change-prompt($p, then $k> )"
    done
    # The last key pressed wins; ctrl-r starts no second read during one.
    FZF_PROMPT="$p, then enter> " run "$MENU" on alt-enter
    assert_output "change-prompt($p, then alt-enter> )"
    FZF_PROMPT="$p> " run "$MENU" on ctrl-r
    assert_output refresh-preview
  done

  # The first list's load starts the live read and keeps the mark.
  FZF_PROMPT='control opening, then enter> ' run "$MENU" on load
  assert_output "change-prompt(control loading, then enter> )+reload-sync($MENU rows --live)"
  # The live load searches again, then runs the marked key, or none.
  local idle='change-prompt(control> )+toggle-sort+toggle-sort'
  FZF_PROMPT='control loading> ' run "$MENU" on load
  assert_output "$idle"
  FZF_PROMPT='control loading, then enter> ' run "$MENU" on load
  assert_output "$idle+wait+transform($MENU action {1} left {3})"
  FZF_PROMPT='control loading, then alt-enter> ' run "$MENU" on load
  assert_output "$idle+wait+transform($MENU action {1} right {3})"

  # A cursor move or an edit after the Enter drops it: the click never runs on another row.
  FZF_POS=2 FZF_PROMPT='control loading, then enter> ' run "$MENU" on load
  assert_output "$idle"
  FZF_QUERY=x FZF_PROMPT='control loading, then enter> ' run "$MENU" on load
  assert_output "$idle"

  # Negative control: with no read in flight the keys act at once.
  FZF_PROMPT='control> ' run "$MENU" on enter
  assert_output "$idle+wait+transform($MENU action {1} left {3})"
  FZF_PROMPT='control> ' run "$MENU" on ctrl-r
  assert_output "change-prompt(control loading> )+reload-sync($MENU rows --live)+refresh-preview"
}

@test "the menu opens in the reading state, and no key bind waits by itself" {
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$@" > "$FX/args"\n' > "$SANDBOX/bin/fzf"
  chmod +x "$SANDBOX/bin/fzf"
  run "$MENU" menu
  assert_success
  run cat "$FX/args"
  assert_line '--prompt=control opening> '
  for k in load ctrl-r enter alt-enter; do assert_line "--bind=$k:transform($MENU on $k)"; done
  refute_output --regexp '--bind=.*wait'
}

@test "pango_ansi: a close restores the tag still open; NO_COLOR strips; entities decode" {
  . "$W/pango.sh"
  run pango_ansi <<< "<b>a <span alpha='60%'>b</span> c</b> &lt;x&gt;"
  assert_output $'\e[1ma \e[2mb\e[0m\e[1m c\e[0m <x>'
  NO_COLOR=1 run pango_ansi <<< "<tt><b>a</b> <span color='#a6e34a'>b</span></tt>"
  assert_output "a b"
}

@test "the real waybar config parses, and every registry chip has an exec in it" {
  for f in config.base config.pin-full modules.registry; do
    ln -sf "$REPO_ROOT/.config/waybar/$f" "$W/$f"
  done
  run "$MENU" rows
  assert_success
  refute_output --partial "not in the waybar config"
  assert_equal "$(grep -cvE $'^(hub|win)\t' <<< "$output")" "$(grep -cvE '^[[:space:]]*(#|$)' "$REPO_ROOT/.config/waybar/modules.registry")"
}
