#!/usr/bin/env bats
# `tmx root <world>` -- Prefix+C-n (hub's landing page, today's daily), "take me to this page";
# `tmx page <world>` -- Prefix+N, the same window left on whatever note was open.
#
# integ tier: tmx runs as a subprocess against the recording tmux stub, so every
# assertion is "which tmux command did it actually issue". Nothing here needs a real
# server -- the whole decision is made from the manifest plus two display-message reads,
# both of which the stub owns. tmx drives several REAL servers by -L, so it is
# container-only in the ui tier (see the harness skill); this is the tier that can run
# anywhere.
#
# The contract under test: a landing session is long-lived, so `root` has to RESTORE the
# world's page rather than just attach to whatever the pane was last used for. The page
# is whatever the manifest's startup command opens, which differs per world -- a literal
# path for lab, a date-derived one for hub.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  TMX="$(realpath "$REPO_ROOT/.local/bin/tmx")"  # its own path, as it names itself
  export TMX

  export TMUX_SERVERS_DIR="$SANDBOX/manifests"
  mkdir -p "$TMUX_SERVERS_DIR"

  # The manifest is whitespace-separated (`<name> <dir> [cmd...]`), so the DIR column
  # cannot contain a space - that is a property of the format, not of this change. The
  # sandbox root has one on purpose, so root the manifest dirs one level up.
  BASE="$(dirname "$SANDBOX")/worlds"
  mkdir -p "$BASE/bin"

  # The two real shapes, because the bug was that only the first one worked:
  #   hub  -> a DATE-DERIVED page, resolved by a command substitution at press time
  #   lab  -> a LITERAL path
  # Both pages carry a SPACE in their own filename: everything after the dir column is
  # the command, so the format allows it, and it is what catches an unescaped `:e`.
  LAB_PAGE="$BASE/lab projects/index.md"
  HUB_PAGE="$BASE/journal daily/today.md"
  export LAB_PAGE HUB_PAGE BASE
  mkdir -p "$(dirname "$LAB_PAGE")" "$(dirname "$HUB_PAGE")"
  : > "$LAB_PAGE"; : > "$HUB_PAGE"

  printf 'hub %s nvim "$(fake_notes_path)"\nnotes %s\n' "$BASE" "$BASE" \
    > "$TMUX_SERVERS_DIR/hub.conf"
  printf 'lab %s nvim "%s"\nplatform %s\n' "$BASE" "$LAB_PAGE" "$BASE" \
    > "$TMUX_SERVERS_DIR/lab.conf"

  # Stands in for `notes path`, so the hub case exercises a REAL command substitution
  # rather than a literal that happens to look like one.
  cat > "$BASE/bin/fake_notes_path" <<EOF
#!/usr/bin/env bash
printf '%s' "$HUB_PAGE"
EOF
  chmod +x "$BASE/bin/fake_notes_path"
  PATH="$BASE/bin:$PATH"; export PATH

  # The landing pane. Without it `list-panes` returns nothing and _refresh_landing
  # returns early, which would make every assertion below pass vacuously.
  printf '%%1\n' > "$NOTES_FIXTURE/tmux.panes"

  # `land`, not `root`: with $TMUX set, `root` to another world detaches with
  # `-E ... land <world> root`. The far side is where _refresh_landing actually runs, so
  # that is the subject. TMUX stays UNSET for the same reason land ignores it.
  unset TMUX
}

# The page as it is typed at vim's command line: spaces backslash-escaped. The sandbox
# path contains one on purpose.
vim_path() { printf '%s' "${1// /\\ }"; }

# What the subject actually told tmux to do.
calls() { cat "$NOTES_FIXTURE/calls.log" 2>/dev/null; }

# in <world> <session> -- the client is sitting on that world's landing session, so
# `root` refreshes in place instead of hopping.
in_landing() {
  export STUB_SOCKET="/tmp/tmux-1000/$1" STUB_SESSION="$2" STUB_WINDOW_INDEX=0
}

# --- the page comes from the manifest, per world ---

@test "root lab reopens the projects index when nvim is on some other file" {
  # THE BUG. The old rule only fired on a `journal/daily` pane title and only to swap a
  # stale daily for today's, so lab -- whose page is not a daily -- fell through to
  # "leave it alone" and the lab root key never restored the index.
  in_landing lab lab
  STUB_PANE_CMD=nvim STUB_PANE_TITLE="neo-tree filesystem - (~/.notes/lab) - Nvim" \
    run "$TMX" land lab root
  assert_success
  run bash -c "cat '$NOTES_FIXTURE/calls.log'"
  assert_output --partial ":e $(vim_path "$LAB_PAGE")"
}

@test "root hub reopens today's daily, resolved at press time" {
  # The behaviour the old rule had, kept: the page is a command substitution, so a
  # long-lived session showing last week's note still lands on today's.
  in_landing hub hub
  STUB_PANE_CMD=nvim STUB_PANE_TITLE="2026-05-01.md" run "$TMX" land hub root
  assert_success
  run bash -c "cat '$NOTES_FIXTURE/calls.log'"
  assert_output --partial ":e $(vim_path "$HUB_PAGE")"
}

@test "the page is escaped out of insert mode before it is opened" {
  # `:e` typed into insert mode inserts the literal text into the buffer.
  in_landing lab lab
  STUB_PANE_CMD=nvim run "$TMX" land lab root
  assert_success
  run bash -c "grep -n 'send-keys' '$NOTES_FIXTURE/calls.log'"
  # Escape has to be the first send-keys, before the one carrying `:e`.
  esc=$(printf '%s\n' "$output" | grep -n 'Escape' | awk 'NR<=1' | cut -d: -f1)
  edit=$(printf '%s\n' "$output" | grep -n ':e ' | awk 'NR<=1' | cut -d: -f1)
  [ -n "$esc" ] && [ -n "$edit" ] && [ "$esc" -lt "$edit" ]
}

# left_mode_first: the subject left any tmux mode before it typed its first key. A failed
# run-shell left the hub pane in view mode, where `:` is goto-line: send-keys opened that
# prompt and blocked on it, and `tmx root hub` froze.
left_mode_first() {
  local log quit keys
  log=$(grep -E 'copy-mode|send-keys' "$NOTES_FIXTURE/calls.log")
  quit=$(grep -n 'copy-mode -q' <<<"$log" | awk 'NR<=1' | cut -d: -f1)
  keys=$(grep -n 'send-keys' <<<"$log" | awk 'NR<=1' | cut -d: -f1)
  [ -n "$quit" ] && [ -n "$keys" ] && [ "$quit" -lt "$keys" ]
}

@test "the editor pane leaves copy or view mode before any key is typed into it" {
  in_landing lab lab
  STUB_PANE_CMD=nvim run "$TMX" land lab root
  assert_success
  left_mode_first
}

@test "a pane stuck in a tmux mode gets nothing typed into it" {
  in_landing lab lab
  STUB_PANE_CMD=nvim STUB_PANE_IN_MODE=1 run "$TMX" land lab root
  assert_output --partial 'stuck in a tmux mode'
  run calls
  refute_output --partial 'send-keys'
}

@test "a pane stuck in stacked tmux modes, or one whose mode cannot be read, gets nothing typed into it" {
  local m
  # #{pane_in_mode} counts the stacked modes (tree mode over copy mode reads 2, ar-3942); only 0 is out of every one.
  for m in 2 ''; do
    in_landing lab lab
    : > "$NOTES_FIXTURE/calls.log"
    STUB_PANE_CMD=nvim STUB_PANE_IN_MODE="$m" run "$TMX" land lab root
    assert_output --partial 'stuck in a tmux mode'
    run calls
    refute_output --partial 'send-keys'
  done
}

# --- the shell case, unchanged ---

@test "a pane back at a shell re-runs the manifest's startup command" {
  in_landing lab lab
  STUB_PANE_CMD=bash run "$TMX" land lab root
  assert_success
  run bash -c "cat '$NOTES_FIXTURE/calls.log'"
  assert_output --partial "nvim \"$LAB_PAGE\""
  # The shell branch RUNS the command; it must not also try to drive an editor.
  refute_output --partial ":e "
  left_mode_first
}

# --- what it must NOT do ---

@test "a world whose landing entry opens no file is left alone" {
  # A bare dir with no startup command. Nothing to restore, so root must attach and issue
  # no send-keys rather than invent a page. It has to be the FIRST entry: that is what
  # `_landing` resolves, regardless of which session the client is sitting on.
  printf 'lab %s\nplatform %s\n' "$BASE" "$BASE" > "$TMUX_SERVERS_DIR/lab.conf"
  in_landing lab lab
  STUB_PANE_CMD=nvim run "$TMX" land lab root
  assert_success
  run bash -c "grep -c 'send-keys' '$NOTES_FIXTURE/calls.log' || true"
  assert_output "0"
}

@test "a page the manifest names but that is missing is not opened" {
  # Better to leave the editor alone than to drop it into an empty unnamed buffer that
  # silently is not the index.
  rm -f "$LAB_PAGE"
  in_landing lab lab
  STUB_PANE_CMD=nvim run "$TMX" land lab root
  assert_success
  run bash -c "grep -c ':e ' '$NOTES_FIXTURE/calls.log' || true"
  assert_output "0"
}

@test "a pane running something that is not an editor is left alone" {
  # A long-running process in the landing pane is work, not a stale page.
  in_landing lab lab
  STUB_PANE_CMD=htop run "$TMX" land lab root
  assert_success
  run bash -c "grep -c 'send-keys' '$NOTES_FIXTURE/calls.log' || true"
  assert_output "0"
}

@test "a startup command with flags is not treated as a page" {
  # `nvim -p a b` opens two files; there is no single page to restore, and sending
  # `:e -p` would be nonsense.
  printf 'lab %s nvim -p "%s" "%s"\n' "$BASE" "$LAB_PAGE" "$HUB_PAGE" \
    > "$TMUX_SERVERS_DIR/lab.conf"
  in_landing lab lab
  STUB_PANE_CMD=nvim run "$TMX" land lab root
  assert_success
  run bash -c "grep -c ':e ' '$NOTES_FIXTURE/calls.log' || true"
  assert_output "0"
}

# --- the page's window, not a board beside it ---
#
# The board (hub:board) is a declared window of the landing session, and a session remembers
# its last-selected window. Prefix+i leaves hub on hub:board, so a root that only attached to
# the session landed on the board instead of the daily, and the shell branch typed the
# daily's startup command into the board.

# windows <index ident>... -- the landing session's windows, in index order.
windows() { printf '%s\n' "$@" > "$NOTES_FIXTURE/tmux.window_idents"; }

boards_declared() {
  printf 'hub:board %s hub\n' "$BASE" >> "$TMUX_SERVERS_DIR/hub.conf"
}

@test "root selects the page's window when the session was left on a board" {
  boards_declared
  windows "1 master" "2 board"
  in_landing hub hub
  STUB_PANE_CMD=nvim run "$TMX" land hub root
  assert_success
  run bash -c "cat '$NOTES_FIXTURE/calls.log'"
  assert_output --partial "select-window -t hub:1"
}

@test "the page's window is found by identity, not by being first" {
  boards_declared
  windows "1 board" "2 main"
  in_landing hub hub
  STUB_PANE_CMD=nvim run "$TMX" land hub root
  assert_success
  run bash -c "cat '$NOTES_FIXTURE/calls.log'"
  assert_output --partial "select-window -t hub:2"
}

@test "the window is selected before the page is restored into it" {
  # _refresh_landing types into the session's CURRENT window, so selecting after it
  # would still have sent the keys to the board.
  boards_declared
  windows "1 board" "2 master"
  in_landing hub hub
  STUB_PANE_CMD=bash run "$TMX" land hub root
  assert_success
  run bash -c "grep -n 'select-window\|send-keys' '$NOTES_FIXTURE/calls.log'"
  sel=$(printf '%s\n' "$output" | grep -n 'select-window' | awk 'NR<=1' | cut -d: -f1)
  send=$(printf '%s\n' "$output" | grep -n 'send-keys -t hub:' | awk 'NR<=1' | cut -d: -f1)
  [ -n "$sel" ] && [ -n "$send" ] && [ "$sel" -lt "$send" ]
}

# --- tmx open: a file in the world's landing editor (projects popup `e`) ---

@test "open types the file into the landing editor's window, never the board's" {
  boards_declared
  windows "1 board" "2 master"
  in_landing hub hub
  STUB_PANE_CMD=nvim run "$TMX" open hub "$LAB_PAGE" 7
  assert_success
  run calls
  assert_output --partial "send-keys -t hub:2 :e +7 $(vim_path "$LAB_PAGE") Enter"
  refute_output --partial "send-keys -t hub:1"
  assert_output --partial "select-window -t hub:2"
}

@test "open at a shell starts nvim on the file" {
  in_landing hub hub
  windows "1 master"
  STUB_PANE_CMD=bash run "$TMX" open hub "$LAB_PAGE"
  assert_success
  run calls
  assert_output --partial "nvim +1 $(printf '%q' "$LAB_PAGE")"
  refute_output --partial ':e '
  left_mode_first
}

@test "open leaves a pane running something else alone, and says so" {
  in_landing hub hub
  windows "1 master"
  STUB_PANE_CMD=htop run "$TMX" open hub "$LAB_PAGE"
  assert_failure
  assert_output --partial 'not nvim or a shell'
  run bash -c "grep -c 'send-keys' '$NOTES_FIXTURE/calls.log' || true"
  assert_output "0"
}

@test "open refuses a file that does not exist" {
  in_landing hub hub
  run "$TMX" open hub "$BASE/nope.md"
  assert_failure
  assert_output --partial 'no such file'
}

# --- the real manifests' shape: hub boots its daily, lab boots nothing ---

real_shape() {
  printf 'hub %s nvim "$(fake_notes_path)"\n' "$BASE" > "$TMUX_SERVERS_DIR/hub.conf"
  printf '?platform %s\n@agents\n' "$BASE" > "$TMUX_SERVERS_DIR/lab.conf"
}

@test "an on-demand entry is never a world's landing page" {
  # Before the fix _landing returned `?platform` literally and root attached to a session
  # by that name. A world with no booted entry resumes instead.
  real_shape
  printf 'dotfiles-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  STUB_PANE_CMD=nvim run "$TMX" land lab root
  assert_success
  run calls
  refute_output --partial "?platform"
  refute_output --partial ":e "
  assert_output --partial "attach -t =dotfiles-agent-1"
}

# --- page: the landing window as you left it (Prefix+N) ---

@test "page hub selects the notes window and types nothing into it" {
  # Prefix+N's contract: you come back to the note you had open, so the editor gets no keys.
  # The root case above is the control: same session, same pane, and root does type.
  boards_declared
  windows "1 board" "2 master"
  in_landing hub hub
  STUB_PANE_CMD=nvim STUB_PANE_TITLE="some other note.md" run "$TMX" land hub page
  assert_success
  run bash -c "cat '$NOTES_FIXTURE/calls.log'"
  assert_output --partial "select-window -t hub:2"
  # The refresh types into the session's window as `send-keys -t hub:` (the root tests read the
  # same); ensure building the declared board sends its own keys to that window's id.
  refute_output --partial "send-keys -t hub:"
  refute_output --partial ":e "
}

@test "page on a pane back at a shell still restarts the notes editor" {
  # Only the :e is root's; an editor that exited comes back on N too, or N lands on a bare shell.
  in_landing hub hub
  STUB_PANE_CMD=bash run "$TMX" land hub page
  assert_success
  run bash -c "cat '$NOTES_FIXTURE/calls.log'"
  assert_output --partial 'send-keys -t hub: nvim "$(fake_notes_path)" Enter'
  refute_output --partial ":e "
}

@test "page from another world hops there with page, not root" {
  # Inside tmux on lab, page must detach into `land hub page`: a far side running root
  # would reset the note the key exists to keep.
  export TMUX="/tmp/tmux-1000/lab,1,0" STUB_SOCKET="/tmp/tmux-1000/lab" STUB_SESSION=lab
  run "$TMX" page hub
  assert_success
  run bash -c "cat '$NOTES_FIXTURE/calls.log'"
  assert_output --regexp "detach-client -E .*land hub page"
}
