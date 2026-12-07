#!/usr/bin/env bats
# Tier 3: `keys wrap-tmux` makes every tmux bind log its presses, and `keys --usage` reads them back.
#
# Asked 2026-12-02: which tmux keys do I use least? Nothing recorded a press, so .tmux.conf now
# ends with `keys wrap-tmux`, which rebinds each bind as a `keys hit` then its own command. What
# can go wrong is tmux's, not text: a note dropped by the rebind, a key name that does not survive
# list-keys' quoting, a mouse or copy-mode key counted. So a real server holds the binds, and the
# presses go through a client attached inside an outer pane, the way a person types them.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_passthrough_shim

  KEYS="$REPO_ROOT/.local/bin/keys"
  SRV="batskeys$$" OUT="batskeyso$$"
  LOG="$XDG_STATE_HOME/keys/usage.tsv"
  # Binds whose names list-keys escapes (\; \" \# \') and one with two commands, beside tmux's
  # own; the notes carry a quote and a $ that a careless rebind would expand.
  cat > "$SANDBOX/binds.conf" <<'EOF'
bind -N "semi" \; display-message semi
bind -N "dq \"quoted\" $HOME" "\"" display-message dq
bind -N "hash" "#" display-message "#{session_name}"
bind -N "sq" "'" display-message sq
bind -N "two commands" Y display-message a \; display-message b
bind -n -N "root key" M-l select-pane -R
bind -T tags i display-message tag
EOF
  tmux -L "$SRV" -f /dev/null new-session -d -s s -x 120 -y 40 "sleep 600"
  tmux -L "$SRV" source-file "$SANDBOX/binds.conf"
  SOCK="$(tmux -L "$SRV" display-message -p '#{socket_path}')"
}

teardown() {
  tmux_kill_named "${OUT:-}" "${SRV:-}"
  return 0
}

wrap() { tmux -L "$SRV" run-shell "'$KEYS' wrap-tmux"; }
# The noted binds only: under -aN a bind with no note shows its command, which the wrap changes on
# purpose, and tmux 3.4 and 3.5a ship Prefix < and > with no note.
notes() { tmux -L "$SRV" list-keys -N | sort; }
# The binds that should be counted: every table but copy mode, no mouse key.
counted() {
  tmux -L "$SRV" list-keys |
    awk '{ for (i = 1; i < NF; i++) if ($i == "-T") { t = $(i + 1); k = $(i + 2); break } }
         t !~ /^copy-mode/ && k !~ /Mouse|Wheel|Click/'
}

attach() {
  tmux -L "$OUT" -f /dev/null new-session -d -s o -x 130 -y 45 "TMUX= tmux -L $SRV attach -t s"
  wait_until '[ -n "$(tmux -L "$SRV" list-clients)" ]'
}
lines() { wc -l < "$LOG" 2>/dev/null || echo 0; }
press() { local n; n="$(lines)"; tmux -L "$OUT" send-keys -t o "$@"; wait_until "[ \"\$(lines)\" -gt $n ]"; }

@test "wrap-tmux wraps every counted bind once and keeps every note" {
  local before; before="$(notes)"
  wrap
  [ "$(counted | grep -c 'hit tmux')" -eq "$(counted | wc -l)" ]
  [ "$(notes)" = "$before" ]
  # The ones list-keys escapes log their plain name.
  run tmux -L "$SRV" list-keys -T prefix
  assert_output --partial "hit tmux 'prefix' ';'\" \\; display-message semi"
  assert_output --partial "display-message a \\; display-message b"
}

@test "a second wrap changes nothing, so re-sourcing the config is safe" {
  wrap
  local once; once="$(tmux -L "$SRV" list-keys)"
  wrap
  [ "$(tmux -L "$SRV" list-keys)" = "$once" ]
}

@test "copy-mode and mouse binds are left as tmux has them" {
  local copy mouse
  copy="$(tmux -L "$SRV" list-keys -T copy-mode-vi)"
  mouse="$(tmux -L "$SRV" list-keys -T root | grep Mouse)"
  wrap
  [ "$(tmux -L "$SRV" list-keys -T copy-mode-vi)" = "$copy" ]
  [ "$(tmux -L "$SRV" list-keys -T root | grep Mouse)" = "$mouse" ]
}

@test "a press through a real client logs one line per key, with its table and name" {
  wrap
  attach
  press C-b Y
  press C-b '#'
  press C-b "'"
  press M-l
  press C-b %                    # tmux's own split: % next to a format's # in the run-shell text
  run cut -f3- "$LOG"
  assert_output "$(printf 'tmux\tprefix\tY\ntmux\tprefix\t#\ntmux\tprefix\t'"'"'\ntmux\troot\tM-l\ntmux\tprefix\t%%')"
}

@test "a copy-mode key logs nothing" {
  # The negative control for the press test: copy mode's keys are tmux's own and not wrapped.
  tmux -L "$SRV" set-option -g mode-keys vi
  wrap
  attach
  press C-b '['
  wait_until '[ "$(tmux -L "$SRV" display-message -p -t s "#{pane_in_mode}")" = 1 ]'
  tmux -L "$OUT" send-keys -t o q
  wait_until '[ "$(tmux -L "$SRV" display-message -p -t s "#{pane_in_mode}")" = 0 ]'
  run cut -f3- "$LOG"
  assert_output "$(printf 'tmux\tprefix\t[')"
}

@test "--usage lists every counted key, the never-pressed ones at 0 above the pressed one" {
  wrap
  attach
  press C-b Y
  press C-b Y
  TMUX="$SOCK,0,0" run "$KEYS" --usage
  assert_success
  assert_line --regexp '^ +2 +0d +tmux  Prefix Y +two commands$'
  assert_line --regexp '^ +0 +never +tmux  Prefix ; +semi$'
  assert_line --regexp '^ +0 +never +tmux  tags: i '
  refute_output --partial 'Mouse'
  # A copy-mode table row, by its key column: tmux 3.4 and 3.5a's unnoted Prefix > shows its menu
  # command, which runs copy-mode -q.
  refute_line --regexp '^ +[0-9]+ +[^ ]+ +tmux  copy-mode'
  [ "$(printf '%s\n' "$output" | tail -n 1 | grep -c 'Prefix Y')" -eq 1 ]
}

@test ".tmux.conf runs the wrap last, after every bind and plugin" {
  run bash -c "grep -v '^[[:space:]]*\(#\|$\)' '$REPO_ROOT/.tmux.conf' | tail -n 1"
  assert_output 'run-shell "$HOME/.local/bin/keys wrap-tmux"'
}
