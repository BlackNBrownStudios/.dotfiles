# shellcheck shell=bash
# recent.sh - `tmx recent`: reopen a tmux session closed in the last 7 days. Sourced by servers.sh
# (it uses die, _enter, world_hidden and world_of_session); `tmx mark` calls _seen on every arrival.

# Sessions you were in, kept past the session: `tmx recent` reopens one that has since closed
# (a wind-down, a kill-server, a reboot). tmux keeps nothing of a closed session, so every
# arrival (cmd_mark) refreshes one record per session: "<epoch> <server> <session> <dir>".
# Its time is the last visit, which is when a session you closed was last on screen.
SEEN_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/tmx/sessions"
RECENT_DAYS=7

# The name is percent-encoded, so two session names never share a file ("a/b" and "a_b" differ).
_seen_file() {
  local name="$2" enc="" c i
  for (( i = 0; i < ${#name}; i++ )); do
    c="${name:i:1}"
    case "$c" in [A-Za-z0-9._-]) enc+="$c" ;; *) enc+="$(printf '%%%02X' "'$c")" ;; esac
  done
  printf '%s/%s__%s\n' "$SEEN_DIR" "$1" "$enc"
}

# _seen <server> <session> -- stamp now and the session's start directory. Its own temp name
# and a rename, so a reader never sees half a record.
_seen() {
  local srv="$1" sess="$2" dir f
  dir="$(tmux -L "$srv" display-message -p -t "=$sess:" '#{session_path}' 2>/dev/null)"
  [ -n "$dir" ] || return 0
  mkdir -p "$SEEN_DIR" 2>/dev/null || return 0
  f="$(_seen_file "$srv" "$sess")"
  # A dot name, which the records' glob skips, so a mark killed before the rename leaves no row.
  { printf '%s\t%s\t%s\t%s\n' "$(date +%s)" "$srv" "$sess" "$dir" > "$SEEN_DIR/.tmp.$$" && mv -f "$SEEN_DIR/.tmp.$$" "$f"; } 2>/dev/null ||
    rm -f "$SEEN_DIR/.tmp.$$"
  return 0
}

# _recent_rows -- "<epoch> <server> <session> <dir>" for each session seen in the last
# RECENT_DAYS that is not running now and whose directory still exists, newest first. Records
# older than the window are deleted here: nothing else prunes them.
_recent_rows() {
  local f t srv sess dir cut
  cut=$(( $(date +%s) - RECENT_DAYS * 86400 ))
  for f in "$SEEN_DIR"/*__*; do
    [ -f "$f" ] || continue
    IFS=$'\t' read -r t srv sess dir < "$f" || continue
    [[ "$t" =~ ^[0-9]+$ ]] && [ -n "$srv" ] && [ -n "$sess" ] || continue
    # A running session keeps its record however old: if the server dies, it is the one to bring back.
    tmux -L "$srv" has-session -t "=$sess" 2>/dev/null && continue
    if [ "$t" -lt "$cut" ]; then rm -f "$f"; continue; fi
    [ -d "$dir" ] || continue
    world_hidden "$srv" && continue
    printf '%s\t%s\t%s\t%s\n' "$t" "$srv" "$sess" "$dir"
  done | sort -t$'\t' -k1,1nr
}

# _recent_age <epoch> -- "5m", "3h", "2d" since then.
_recent_age() {
  local s=$(( $(date +%s) - $1 ))
  if   [ "$s" -lt 3600 ];  then printf '%dm' $(( s / 60 ))
  elif [ "$s" -lt 86400 ]; then printf '%dh' $(( s / 3600 ))
  else printf '%dd' $(( s / 86400 )); fi
}

# _recent_display -- the rows as "<age>  <server>/<session>  <dir>" columns, tab-led by the
# row itself so a picker can hand the whole row back.
_recent_display() {
  local t srv sess dir tilde='~'
  while IFS=$'\t' read -r t srv sess dir; do
    printf '%s\t%s\t%s\t%s\t%-4s %s/%s  %s\n' "$t" "$srv" "$sess" "$dir" "$(_recent_age "$t")" "$srv" "$sess" "${dir/#$HOME/$tilde}"
  done
}

# _reopen <server> <session> <dir> -- build the session again where it was, then go to it.
# A session its world's manifest declares is built by `land` (ensure, with its startup command
# and windows), not here: a bare shell made first would be kept as it is.
_reopen() {
  local srv="$1" sess="$2" dir="$3"
  world_hidden "$srv" && die "'$srv' is hidden on this machine ($MANIFEST_DIR/hidden)"
  world_of_session "$sess" >/dev/null ||
    tmux -L "$srv" has-session -t "=$sess" 2>/dev/null ||
    tmux -L "$srv" new-session -d -s "$sess" -c "$dir" || die "could not start $srv/$sess in $dir"
  _enter "$srv" "$sess"
}

# recent [--list | <session>] -- a session closed in the last RECENT_DAYS days, back where it
# was: the same name, on the same server, in the same directory (a world session, as its manifest
# declares it). It is a new shell: what ran in its windows is not restored. No argument picks from
# a list; a name, or <server>/<session>, takes the newest match.
cmd_recent() {
  local arg="${1:-}" rows t srv sess dir
  rows="$(_recent_rows)"
  case "$arg" in
    --list) [ -z "$rows" ] || _recent_display <<<"$rows" | cut -f5; return 0 ;;
    '')
      [ -n "$rows" ] || { echo "tmx: no session closed in the last $RECENT_DAYS days"; return 0; }
      command -v fzf >/dev/null 2>&1 || die "fzf not installed (tmx recent --list works without it)"
      local choice
      choice="$(_recent_display <<<"$rows" | fzf --reverse --border --no-sort --delimiter=$'\t' --with-nth=5 \
        --prompt='reopen > ' --header='Enter: reopen it where it was . Esc: cancel')"
      [ -n "$choice" ] || return 0
      IFS=$'\t' read -r t srv sess dir _ <<<"$choice" ;;
    *)
      local more="" first=""
      while IFS=$'\t' read -r t srv sess dir; do
        [ "$sess" = "$arg" ] || [ "$srv/$sess" = "$arg" ] || continue
        [ -z "$first" ] || { more=1; continue; }
        first="$t"$'\t'"$srv"$'\t'"$sess"$'\t'"$dir"
      done <<<"$rows"
      [ -z "$first" ] || IFS=$'\t' read -r t srv sess dir <<<"$first"
      [ -z "$more" ] || echo "tmx: more than one session named '$arg' closed; taking the newest, $srv/$sess (name one as <server>/<session>)" >&2
      [ -n "$first" ] || die "no session '$arg' closed in the last $RECENT_DAYS days (tmx recent --list)" ;;
  esac
  _reopen "$srv" "$sess" "$dir"
}

# A library: run directly it only defines these functions; sourced it returns here.
[[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
