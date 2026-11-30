#!/usr/bin/env bats
# `tmx recent`: a session closed in the last 7 days comes back where it was.
#
# tmx mark (every arrival) writes one record per session under $XDG_STATE_HOME/tmx/sessions;
# recent lists the records whose session is no longer running. servers.sh is sourced and tmux is
# the recording stub: its body here answers has-session from $HOME/live, session_path from
# $HOME/dir, and records new-session; every other verb falls through to the shared stub.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export TMUX_SERVERS_DIR="$SANDBOX/manifests"
  mkdir -p "$TMUX_SERVERS_DIR" "$HOME/proj"
  printf 'daily ~ nvim\n' > "$TMUX_SERVERS_DIR/hub.conf"
  printf 'projects ~ nvim\n' > "$TMUX_SERVERS_DIR/lab.conf"
  : > "$HOME/live"
  echo "$HOME/proj" > "$HOME/dir"
  tmux_script 'case "$*" in
  *new-session*) echo "tmux $*" >> "$NOTES_FIXTURE/calls.log"; exit 0 ;;
  *session_path*) echo "tmux $*" >> "$NOTES_FIXTURE/calls.log"; cat "$HOME/dir"; exit 0 ;;
  *has-session*) all="$*"; grep -qxF -- "${all##*-t =}" "$HOME/live"; exit ;;
esac
STUB_FALLTHROUGH=1'
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/src/tmux/servers.sh"
}

# seen <server> <session> <age in days> -- a record as _seen writes it, that old.
seen() {
  mkdir -p "$SEEN_DIR"
  printf '%s\t%s\t%s\t%s\n' "$(( $(date +%s) - $3 * 86400 ))" "$1" "$2" "$HOME/proj" > "$(_seen_file "$1" "$2")"
}

@test "an arrival records the session's directory" {
  run cmd_mark /tmp/tmux-1000/hub daily @1 /dev/pts/9
  assert_success
  run cut -f2- "$(_seen_file hub daily)"
  assert_output "hub	daily	$HOME/proj"
}

@test "a session closed within 7 days is listed with its age, newest first" {
  seen hub older 3
  seen lab newer 1
  run cmd_recent --list
  assert_success
  assert_line --index 0 --regexp '^1d +lab/newer +~/proj$'
  assert_line --index 1 --regexp '^3d +hub/older +~/proj$'
}

@test "a session still running is not listed" {
  seen hub daily 1
  echo daily > "$HOME/live"
  run cmd_recent --list
  assert_output ""
}

@test "a record past 7 days is not listed and is deleted" {
  seen hub old 8
  run cmd_recent --list
  assert_output ""
  [ ! -e "$(_seen_file hub old)" ]
}

@test "a record whose directory is gone is not listed" {
  seen hub gone 1
  rmdir "$HOME/proj"
  run cmd_recent --list
  assert_output ""
}

@test "a name rebuilds the session in its directory on its server, then goes there" {
  seen lab fix-thing 2
  export TMUX="/tmp/fake,1,0" STUB_SOCKET="/tmp/tmux-1000/hub" STUB_SESSION=daily STUB_WINDOW_INDEX=0
  run cmd_recent fix-thing
  assert_success
  assert_called "tmux -L lab new-session -d -s fix-thing -c $HOME/proj"
  assert_called "land lab fix-thing"
}

@test "a name nothing closed under is an error, and starts nothing" {
  seen lab fix-thing 2
  run cmd_recent nosuch
  assert_failure
  assert_output --partial "no session 'nosuch'"
  assert_not_called "new-session"
}
