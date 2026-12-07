#!/usr/bin/env bats
# Tier 3: Prefix+a pins a window and M-1/M-2 jump to the pins, with the real .tmux.conf.
#
# Asked 2026-12-03 (nc-154, from nc-6): does Prefix+a pin the window, and do M-1 and M-2 jump?
# muxpoon's own repo tests the plugin; what only this repo can break is the config around it: the
# submodule it loads, the options it reads, a later bind that takes a or M-1, and `keys wrap-tmux`
# rebinding every key last. So the server sources the real .tmux.conf, untouched, with $HOME/.dotfiles
# pointing at this checkout, and the keys go through a client attached inside an outer pane.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_passthrough_shim

  # An empty submodule would read as "Prefix+a misses": say what is missing instead.
  [ -x "$REPO_ROOT/.local/src/muxpoon/muxpoon.tmux" ] ||
    { echo "the muxpoon submodule is not checked out (git submodule update --init .local/src/muxpoon)" >&2; return 1; }

  SRV="batspin$$" OUT="batspino$$"
  # The server's own HOME, which the config's $HOME reads. Space-free, unlike the sandbox's: the
  # run-shell lines leave $HOME unquoted for the shell, as a real home needs.
  SHOME="$(mktemp -d /tmp/muxpin.XXXXXX)"
  ln -s "$REPO_ROOT" "$SHOME/.dotfiles"
  mkdir -p "$SHOME/.local/bin"
  ln -s "$REPO_ROOT/.local/bin/keys" "$SHOME/.local/bin/keys"

  HOME="$SHOME" tmux -L "$SRV" -f /dev/null new-session -d -s s -x 120 -y 40 "sleep 600"
  # The image's errors (no zsh for default-shell) are not the subject; the plugin or the wrap failing is.
  local err
  err="$(tmux -L "$SRV" source-file "$REPO_ROOT/.tmux.conf" 2>&1)" || true
  printf '%s\n' "$err" >&2
  ! grep -qE 'muxpoon\.tmux|keys wrap-tmux' <<<"$err" || { echo "the muxpoon or keys line of .tmux.conf failed" >&2; return 1; }
  # The pin file the config names, read back from tmux, not copied here.
  PINS="$(tmux -L "$SRV" show-option -gqv @muxpoon-file)"
  [ -n "$PINS" ] || { echo ".tmux.conf set no @muxpoon-file" >&2; return 1; }
  # After the config, so its base-index applies; ids, not indexes, name them below.
  W1="$(tmux -L "$SRV" display-message -p -t '=s:' '#{window_id}')"
  W2="$(tmux -L "$SRV" new-window -d -P -F '#{window_id}' -t '=s:' "sleep 600")"
  W3="$(tmux -L "$SRV" new-window -d -P -F '#{window_id}' -t '=s:' "sleep 600")"

  tmux -L "$OUT" -f /dev/null new-session -d -s o -x 130 -y 45 "TMUX= tmux -L $SRV attach -t s"
  wait_until '[ -n "$(tmux -L "$SRV" list-clients)" ]'
}

teardown() {
  tmux_kill_named "${OUT:-}" "${SRV:-}"
  [ -z "${SHOME:-}" ] || rm -rf "$SHOME"
  return 0
}

active() { tmux -L "$SRV" display-message -p -t '=s:' '#{window_id}'; }
pinned() { awk 'END { print NR }' "$PINS" 2>/dev/null || echo 0; }
press() { tmux -L "$OUT" send-keys -t o "$@"; }
# bind_of <table> <key>: the key's bind line. Not `list-keys -T <table> <key>`: tmux 3.7b shows a
# listing of one bind as a status message, so stdout is empty.
bind_of() {
  tmux -L "$SRV" list-keys -T "$1" |
    awk -v k="$2" '{ for (i = 1; i < NF; i++) if ($i == "-T") { if ($(i + 2) == k) print; break } }'
}

@test "the real config binds Prefix+a and M-1/M-2 to muxpoon, through the keys wrap" {
  run bind_of prefix a
  assert_output --partial 'muxpoon toggle'
  assert_output --partial 'hit tmux'
  run bind_of root M-1
  assert_output --partial 'muxpoon jump 1'
  run bind_of root M-2
  assert_output --partial 'muxpoon jump 2'
}

@test "Prefix+a in two windows pins both, and M-1 and M-2 jump to them" {
  [ "$(active)" = "$W1" ]
  press C-b a
  wait_until '[ "$(pinned)" -eq 1 ]'

  tmux -L "$SRV" select-window -t "$W3"
  wait_until '[ "$(active)" = "$W3" ]'
  press C-b a
  wait_until '[ "$(pinned)" -eq 2 ]'

  # The slots, in pin order: this server, session s, the window ids.
  run cut -f2-3 "$PINS"
  assert_output "$(printf 's\t%s\ns\t%s' "$W1" "$W3")"

  # From the unpinned window, each jump names its own window: three windows, so a jump that
  # went nowhere, or to the wrong slot, cannot pass.
  tmux -L "$SRV" select-window -t "$W2"
  wait_until '[ "$(active)" = "$W2" ]'
  press M-1
  wait_until '[ "$(active)" = "$W1" ]'
  press M-2
  wait_until '[ "$(active)" = "$W3" ]'
  press M-1
  wait_until '[ "$(active)" = "$W1" ]'
}
