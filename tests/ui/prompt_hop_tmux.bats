#!/usr/bin/env bats
# Tier 3: Alt+Up and Alt+Down hop between the prompts typed in a Claude pane, and Alt+u opens their
# list. The binds are .tmux.conf's own, sourced into a REAL tmux server under the sandbox's
# $TMUX_TMPDIR, inside the container and nowhere else (agent_glyph_tmux.bats pattern). The pane runs
# a copy of cat named `claude`, so tmux reads its command as it reads the CLI's.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1
  tmux_passthrough_shim

  grep -E '^%hidden (IN_CLAUDE|PROMPT_MARK)=|^bind -N "[^"]*" -n M-(u|Up|Down) ' "$REPO_ROOT/.tmux.conf" \
    > "$SANDBOX/hop.conf"
  [ "$(wc -l < "$SANDBOX/hop.conf")" -eq 5 ] || fail "want the two constants and three binds in .tmux.conf"

  # A conversation: three prompts, 40 lines of answer after each, a quoted mark that is not at
  # column 0, then the input box, whose mark is followed by a no-break space.
  local p i
  { for p in one two three; do
      printf '❯ prompt %s\n' "$p"
      for i in $(seq 40); do printf 'answer %s %s, quoting ❯ prompt\n' "$p" "$i"; done
    done
    printf '❯\302\240input box\n'; } > "$SANDBOX/talk"
  cp "$(command -v cat)" "$SANDBOX/bin/claude"

  t start-server \; set-option -g exit-empty off
  t source-file "$SANDBOX/hop.conf"
  t set-option -g mode-keys vi
  # Started by its bare name, as the CLI is: tmux cuts a command's name at a space, which the sandbox
  # path has, and keeps the directory of a relative one.
  t new-session -d -x 80 -y 12 -s one -c "$SANDBOX" 'export PATH="$PWD/bin:$PATH"; exec claude talk -'
  wait_until 'shows "input box"'
  assert_equal "$(t display-message -p -t '=one:' '#{pane_current_command}')" claude
}

teardown() {
  tmux_kill_named outer
  tmux_kill_named default
  [ -z "${PLAIN:-}" ] || rm -rf "$PLAIN"
  return 0
}

t() { "$REAL_TMUX" -L default -f /dev/null "$@"; }
shows() { grep -q "$1" <<<"$(t capture-pane -p -t '=one:')"; }
mode() { t display-message -p -t '=one:' '#{pane_in_mode}'; }
# press <key>: run what the root table binds to it, on the pane, as a press would. The whole table is
# listed: tmux 3.7b prints a listing of one key as a status message, not on stdout.
press() {
  t list-keys -T root | sed -nE "s/^bind-key +-T root +$1 +//p" > "$SANDBOX/press.conf"
  [ -s "$SANDBOX/press.conf" ] || fail "$1 is not bound"
  t source-file "$SANDBOX/press.conf"
}
# at: the line copy mode's cursor is on. On the top row, tmux before 3.7 reads its position counter
# (`19:04 [31/113]`, right-aligned) as part of the line.
at() { t display-message -p -t '=one:' '#{copy_cursor_line}' | sed -E 's/ {3,}[0-9].*\[[0-9]+\/[0-9]+\].*$//'; }

@test "Alt+Up goes back a prompt at a time and stops at the first" {
  press M-Up; assert_equal "$(at)" '❯ prompt three'
  press M-Up; assert_equal "$(at)" '❯ prompt two'
  assert_equal "$(t display-message -p -t '=one:' '#{copy_cursor_y}')" 0
  press M-Up; assert_equal "$(at)" '❯ prompt one'
  press M-Up; assert_equal "$(at)" '❯ prompt one'
}

@test "Alt+Down goes forward a prompt at a time and stops at the last, never on the input box" {
  press M-Up; press M-Up; press M-Up
  press M-Down; assert_equal "$(at)" '❯ prompt two'
  press M-Down; assert_equal "$(at)" '❯ prompt three'
  press M-Down; assert_equal "$(at)" '❯ prompt three'
}

@test "a hop starts from where copy mode already is, and leaves wrap-search as it was" {
  t copy-mode -t '=one:'
  t send-keys -t '=one:' -X history-top
  press M-Down; assert_equal "$(at)" '❯ prompt two'
  assert_equal "$(t show-options -w -t '=one:' wrap-search)" ''
}

@test "Alt+u typed in a Claude pane opens the popup with that pane's id" {
  # A stand-in for sessions that writes down what it was called with, in a HOME with no space, as the
  # popup's command needs. The key is typed at a real client, attached inside an outer pane.
  PLAIN="$(mktemp -d /tmp/hop.XXXXXX)"
  mkdir -p "$PLAIN/.local/bin"
  printf '#!/bin/sh\nprintf "%%s\\n" "$*" > "%s/args"\n' "$PLAIN" > "$PLAIN/.local/bin/sessions"
  chmod +x "$PLAIN/.local/bin/sessions"
  t set-environment -g HOME "$PLAIN"
  "$REAL_TMUX" -L outer -f /dev/null new-session -d -s o -x 100 -y 30 "TMUX= '$REAL_TMUX' -L default attach -t one"
  wait_until 'attached'
  "$REAL_TMUX" -L outer send-keys -t o M-u
  wait_until '[ -s "$PLAIN/args" ]'
  assert_equal "$(cat "$PLAIN/args")" "prompts --pane $(t display-message -p -t '=one:' '#{pane_id}')"
}
attached() { [ -n "$(t list-clients)" ]; }

@test "in a pane that is not Claude the keys go to the program" {
  t respawn-pane -k -t '=one:' 'cat -v'
  wait_until 'is_cat'
  press M-Up; press M-Down; press M-u
  wait_until 'shows "\\^\\[u"'
  assert_equal "$(mode)" 0
}
is_cat() { [ "$(t display-message -p -t '=one:' '#{pane_current_command}')" = cat ]; }

@test "on the live screen of a Claude pane Alt+Down opens nothing" {
  press M-Down
  assert_equal "$(mode)" 0
}
