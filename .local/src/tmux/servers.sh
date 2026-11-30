#!/usr/bin/env bash
# servers.sh — the SERVER layer. On PATH as `tmx`.
#
# tmux has four layers; this repo only ever used the bottom three:
#
#   server   one per SOCKET   <- this script
#     session   hub, lab, ...
#       window
#         pane
#
# Every session used to live in ONE server on the default socket, which made them
# siblings rather than separate systems. That is not just untidy: a single
# `tmux kill-server` — from a stray test teardown, a wedged client, anything — takes
# out every session at once, because they share one process. Splitting hub / lab /
# work into their own sockets makes that blast radius exactly one server wide.
#
# What survives the split, verified:
#   - Inside a `-L foo` session $TMUX is set, so a bare `tmux ls` reports foo's
#     sessions, not the default server's.
#
# What does NOT survive: tmux cannot move a live session between servers. There is no
# `move-session -L`. Switching a session to another server means recreating it.
#
# Hopping between servers is `detach-client -E`: tmux has no cross-server
# switch-client (switch-client is session-scoped, within one server), but -E runs a
# command after the client detaches, so detach+attach reads as a single hop.
#
# Each server holds a SET of sessions, declared in .config/tmux-servers/<name>.conf.
# `ensure` creates only the ones that are missing, keyed on session name, so booting a
# world and repairing one are the same command. Which world a directory, session or agent
# belongs to is worlds.sh's answer, not this file's.
#
# Because sessions are per-socket, `Prefix+w` (choose-tree) inside a server can only
# ever list that server's sessions. That is the whole point and needs no code:
# choose-tree is server-scoped by construction.
#
# Verbs: <name> · ensure <name> [<session>] · ls · pick · rows · hop <name> · toggle · client
#        · popup <cmd> [arg...]
#        · root <name> · goto <name> <session> · open <name> <file> [line]
#        - goto <host>@<server>/<session>[:<window>]  (a fleet worker's session, over ssh)
#        · land <name> <last|root|session[:window]> · back · mark
#        - recent [--list | <session>]  (reopen a session closed in the last 7 days, where it was)
#        - hop-take <token>  (reads what a world key pressed in a hopped worker session asked for)
#        - board (Prefix+i), sessionize (Prefix+f)
#        · reload

set -uo pipefail

SELF="$(realpath "${BASH_SOURCE[0]}")"
. "${SELF%/*}/panel-lib.sh" || exit 1
. "${SELF%/*}/worlds.sh" || exit 1
# shellcheck source=../../lib/tmux-pane.sh
. "${SELF%/*}/../../lib/tmux-pane.sh" || exit 1

# The servers we always offer, even when not yet running. DISCOVERED from
# $MANIFEST_DIR/*.conf rather than hardcoded, so dropping in a manifest creates a
# world with no code change — that is what makes a per-client world a one-line
# config edit, in a manifest that can live in the private overlay. hub and lab are
# seeded first so the picker order stays stable no matter what else appears; the
# rest follow in glob (alphabetical) order.
#
# This replaced a hardcoded KNOWN_SERVERS=(hub lab), whose comment claimed a third
# "work" server was "tried and dropped as noise" — the noise was one shared socket,
# which is exactly what per-world sockets fixed.
known_servers() {
  local seed=(hub lab) out=() f n
  # Seeded UNCONDITIONALLY, not gated on the manifest existing: hub and lab are the
  # two fundamental worlds and `ls` must offer them even when nothing is running and
  # even if a manifest is missing (cmd_ensure has its own no-manifest fallback).
  for n in "${seed[@]}"; do world_hidden "$n" || out+=("$n"); done
  for f in "$MANIFEST_DIR"/*.conf; do
    [ -r "$f" ] || continue          # unmatched glob stays literal; -r rejects it
    n="${f##*/}"; n="${n%.conf}"
    world_hidden "$n" && continue
    case " ${out[*]} " in *" $n "*) continue ;; esac
    out+=("$n")
  done
  [ ${#out[@]} -gt 0 ] && printf '%s\n' "${out[@]}"
  return 0
}

die() { printf 'tmx: %s\n' "$*" >&2; exit 1; }

command -v tmux >/dev/null 2>&1 || die "tmux not installed"


session_count() { tmux -L "$1" list-sessions 2>/dev/null | wc -l | tr -d ' '; }

# _all_servers -- every world to offer: the declared ones, then any other live server.
_all_servers() {
  local s seen=" "
  while IFS= read -r s; do
    [ -n "$s" ] || continue
    world_hidden "$s" && continue
    case "$seen" in *" $s "*) continue ;; esac
    seen="$seen$s "
    printf '%s\n' "$s"
  done < <(known_servers; tmux_live_servers)
}

# ls -- every known server plus any live one, with session counts.
cmd_ls() {
  local s n
  while IFS= read -r s; do
    [ -n "$s" ] || continue
    n="$(session_count "$s")"
    if [ "$n" -gt 0 ]; then
      printf '%-10s %s session(s)\n' "$s" "$n"
    else
      printf '%-10s (not running)\n' "$s"
    fi
  done < <(_all_servers)
}

# _declared_world <server> <session[:window]> -- the world that declares that session, else
# <server>. A session has one home, so naming it on the wrong world still reaches that home.
_declared_world() {
  world_of_session "${2%%:*}" || printf '%s\n' "$1"
}

# ensure <name> [<session>] -- create every session in the manifest that is not already there.
# Idempotent and additive: it never renames, moves or kills an existing session, so
# running it against a live world is safe and is also how you repair one.
#
# A name written `?name` is ON DEMAND: declared (so Prefix+f still routes its directory to
# this world) but not booted, so closing it sticks instead of coming back on the next hop
# in. It is created only when asked for by name - the optional <session>, which is how
# `land`/`goto` wake it.
cmd_ensure() {
  local srv="${1:?ensure needs a server name}" want="${2:-}"
  [ -z "$want" ] || srv="$(_declared_world "$srv" "$want")"
  local manifest="$MANIFEST_DIR/$srv.conf"
  local made=0 kept=0 skipped=0 deferred=0

  if [ ! -r "$manifest" ]; then
    # No manifest is not an error: an ad-hoc server just gets its default session.
    tmux -L "$srv" new-session -A -d -s "$srv" -c "$HOME" 2>/dev/null
    printf 'tmx: %s has no manifest (%s); booted a single "%s" session\n' \
      "$srv" "$manifest" "$srv" >&2
    return 0
  fi

  local name dir cmd sess win ondemand
  while read -r name dir cmd; do
    [ -n "$dir" ] || continue
    dir="${dir/#\~/$HOME}"           # manifests are written with ~
    # `<session>:<window>` adds a named window to a session declared on an earlier line
    # (hub.conf's `hub:board`, the hub board beside the daily note). It never
    # creates the session: an undeclared or skipped session skips its windows too.
    if [[ "$name" == *:* ]]; then
      sess="${name%%:*}" win="${name#*:}"
      if ! tmux -L "$srv" has-session -t "=$sess" 2>/dev/null || [ ! -d "$dir" ]; then
        skipped=$((skipped + 1)); continue
      fi
      # Found by @tmx_window, not by name. A name is not identity: the zsh prompt hook
      # renames windows to the git branch, and while that hook renamed the ACTIVE window
      # rather than its own, a just-selected declared window became `main` and the next
      # ensure built a second one. The name is the fallback for windows made before the tag.
      if tmux -L "$srv" list-windows -t "=$sess" -F '#{?@tmx_window,#{@tmx_window},#{window_name}}' 2>/dev/null |
          grep -qxF -- "$win"; then
        kept=$((kept + 1)); continue
      fi
      local wid
      wid="$(tmux -L "$srv" new-window -d -P -F '#{window_id}' -t "$sess:" -n "$win" -c "$dir" 2>/dev/null)" || continue
      # Before the startup command, so the shell's first prompt already sees it and the
      # rename hook leaves the declared name alone.
      tmux -L "$srv" set-option -w -t "$wid" @tmx_window "$win"
      made=$((made + 1))
      [ -n "$cmd" ] && tmux -L "$srv" send-keys -t "$wid" "$cmd" Enter
      continue
    fi
    ondemand=0
    [[ "$name" == '?'* ]] && { name="${name#\?}"; ondemand=1; }
    if tmux -L "$srv" has-session -t "=$name" 2>/dev/null; then
      kept=$((kept + 1))
      continue
    fi
    if [ "$ondemand" = 1 ] && [ "$name" != "$want" ]; then
      deferred=$((deferred + 1)); continue
    fi
    # A declared dir that does not exist means "this session does not belong on this
    # machine": e.g. lab.conf names ~/dev/bnb/platform,
    # which is Linux-only, so a manifest can stay identical on every machine.
    #
    # This used to be `[ -d "$dir" ] || dir="$HOME"`, which created a junk session
    # rooted at $HOME on every machine that lacked the repo — that is why a
    # home-config window opened on the Mac. Skipping keeps the original intent (one
    # bad line must not cost you the rest of the manifest — `continue` drops one line
    # and keeps looping) while COUNTING it, so a typo'd path still surfaces in the
    # summary instead of vanishing silently.
    [ -d "$dir" ] || { skipped=$((skipped + 1)); continue; }
    # -d so ensure never steals the terminal.
    tmux -L "$srv" new-session -d -s "$name" -c "$dir" 2>/dev/null || continue
    made=$((made + 1))
    # send-keys rather than `new-session <cmd>`: as a session command, quitting the
    # editor would kill the session. As keystrokes it lands back in a shell.
    #
    # Target MUST be "$name:" and not "=$name". The `=` exact-match prefix is only
    # valid for SESSION targets (has-session -t =x); against a pane target tmux
    # fails with "can't find pane", which silently no-ops every startup command.
    [ -n "$cmd" ] && tmux -L "$srv" send-keys -t "$name:" "$cmd" Enter
  done < <(world_entries "$manifest")

  printf 'tmx: %s — %d created, %d already up, %d skipped (no dir), %d on demand\n' \
    "$srv" "$made" "$kept" "$skipped" "$deferred"
}

# The world's root page: the FIRST booted entry in its manifest. `root` attaches to it and
# resume EXCLUDES it, so they must agree, and it is derived in one place. An on-demand `?name` is never a landing page,
# so a world whose manifest opens with one (lab, since the notes moved to hub) has none and
# its root resumes instead.
_landing() {
  awk '!/^[[:space:]]*[#@?]/ && NF {print $1; exit}' "$MANIFEST_DIR/$1.conf" 2>/dev/null
}

# The landing session's OWN window: the first one that is not a declared board. The board
# (hub:board) is a window of the landing session too, and a session remembers its
# last-selected window, so after Prefix+i a bare attach to hub opened the board, not the
# daily. Identity is the one ensure finds declared windows by: @tmx_window,
# else the name. One list-windows for the whole session.
_landing_window() {
  local srv="$1" sess="$2"
  tmux -L "$srv" list-windows -t "=$sess" \
      -F '#{window_index} #{?@tmx_window,#{@tmx_window},#{window_name}}' 2>/dev/null |
    awk -v s="$sess" '
      NR == FNR { if (!/^[[:space:]]*#/ && NF) { n = $1; sub(/^\?/, "", n); board[n] = 1 }; next }
      { i = $1; sub(/^[^ ]* /, ""); if (!((s ":" $0) in board)) { print i; exit } }
    ' "$MANIFEST_DIR/$srv.conf" -
}

# The manifest's startup command for one session, e.g. `nvim "$(notes path)"`.
_startup_cmd() {
  awk -v s="$2" \
    '!/^[[:space:]]*#/ && $1 == s { $1=""; $2=""; sub(/^[[:space:]]+/, ""); print; exit }' \
    "$MANIFEST_DIR/$1.conf" 2>/dev/null
}

# The FILE a world's startup command opens, resolved fresh right now, or "" when the
# command opens no single file.
#
# Resolved rather than pattern-matched because the two worlds name their page in
# different ways and both have to work: lab's is a literal path, hub's is
# `nvim "$(notes path)"` - a DATE-DERIVED page that is only correct if it is
# re-evaluated at press time. Expanding it is no more trust than this file already
# places in the manifest: the shell case below sends the whole line to a shell.
_startup_page() {
  local startup arg
  startup="$(_startup_cmd "$1" "$2")"
  case "$startup" in *nvim\ *) ;; *) return 0 ;; esac
  arg="${startup##*nvim }"
  # A leading flag means this opens something other than one plain file (`nvim -p a b`).
  # Everything else is expanded and then filtered by the caller's `-e` test, which is the
  # honest check - rejecting on a SPACE would also reject a vault path that has one.
  case "$arg" in -*) return 0 ;; esac
  eval "printf '%s' $arg" 2>/dev/null
}

# A landing session is long-lived, so whatever its editor opened on creation stays open.
# `root` means "take me to the top of this world", so it has to put that page back:
# at a SHELL, re-run the startup command; under nvim, `:e` the world's own page.
#
# The page comes from the MANIFEST, not from a hardcoded shape. Keying on a
# `journal/daily` title only ever worked for hub, and left every other world on the
# leave-it-alone branch - which is why `tmx root lab` never restored index.md. Hub's
# stale-daily swap now falls out of the same rule, since its page re-resolves to today.
#
# The `:e` is unconditional: `pane_title` is whatever plugin nvim is showing, and three
# worlds' pages are all named `index.md`, so "are we already there" cannot be answered
# reliably. Re-editing the current file is harmless, and nvim refuses `:e` on a modified
# buffer, which is what stops this discarding unsaved work.
_refresh_landing() {
  local srv="$1" sess="$2" pane cmd page startup

  pane="$(tmux -L "$srv" list-panes -t "$sess" -F '#{pane_id}' 2>/dev/null | awk 'NR==1')"
  [ -n "$pane" ] || return 0
  cmd="$(tmux -L "$srv" display-message -p -t "$pane" '#{pane_current_command}' 2>/dev/null)"

  # Case 1: back at a shell -> re-run the manifest's startup command for this entry.
  case "$cmd" in
    sh|bash|zsh|fish)
      startup="$(_startup_cmd "$srv" "$sess")"
      [ -n "$startup" ] || return 0
      _type "$srv" "$sess:" "$startup" Enter
      return 0
      ;;
  esac

  # Case 2: an editor sitting on something that is not this world's page.
  [ "$cmd" = "nvim" ] || return 0
  page="$(_startup_page "$srv" "$sess")"
  [ -n "$page" ] && [ -e "$page" ] || return 0

  _vim_edit "$srv" "$sess:" "$page"
}

# _vim_edit <server> <target> <file> [line] -- `:e` a file in the nvim at <target>.
# Backslash-escaped, not quoted: this is typed at vim's command line, where a bare space
# splits one path into two filenames and `:e "a b"` opens a file literally named with the
# quotes. A vault path with a space in it is ordinary.
_vim_edit() {
  local srv="$1" t="$2" file="$3" line="${4:-}"
  _type "$srv" "$t" Escape || return 1
  tmux -L "$srv" send-keys -t "$t" ":e ${line:++$line }${file// /\\ }" Enter
}

# _type <server> <target> <key>... -- send-keys into a pane that already exists, out of any
# tmux mode first (leave_mode says why); a pane that will not leave one gets nothing typed.
# A pane ensure has only just made is in no mode, so its startup send-keys skips this.
_type() {
  local srv="$1" t="$2"; shift 2
  leave_mode "$srv" "$t" || { echo "tmx: $t is stuck in a tmux mode, or its mode cannot be read; typed nothing" >&2; return 1; }
  tmux -L "$srv" send-keys -t "$t" "$@"
}

# open <server> <file> [line] -- show a file in the world's landing editor and go there.
# The projects popup's `e`: a project's sheet in the hub notes nvim. The landing window is
# named explicitly, never "$sess:", which is the session's CURRENT window and so is the
# board whenever the board was the last thing looked at.
cmd_open() {
  local srv="${1:?open needs a server name}" file="${2:?open needs a file}" line="${3:-1}"
  local landing lwin t cmd
  # Named, not a path, so Prefix+H hands a worker's hop over without expanding `notes path` there:
  # the lab projects index (the rule notes.nvim's get_projects_anchor uses).
  [ "$file" != @projects-index ] || file="$(dirname "$(notes path projects)")/index.md"
  [ -e "$file" ] || die "no such file: $file"
  cmd_ensure "$srv" >/dev/null
  landing="$(_landing "$srv")"
  lwin="$(_landing_window "$srv" "$landing")"
  [ -n "$landing" ] && [ -n "$lwin" ] || die "$srv has no landing window"
  t="$landing:$lwin"
  cmd="$(tmux -L "$srv" display-message -p -t "$t" '#{pane_current_command}' 2>/dev/null)"
  case "$cmd" in
    nvim) _vim_edit "$srv" "$t" "$file" "$line" ;;
    sh|bash|zsh|fish) _type "$srv" "$t" "nvim +$line $(printf '%q' "$file")" Enter ;;
    *) die "$t is running ${cmd:-nothing}, not nvim or a shell" ;;
  esac
  _enter "$srv" "$t"
}

# Where this client is now, as "<server>\t<session>\t<window>\t<client tty>". Non-zero
# outside tmux, or when tmux cannot resolve a current client.
_current_loc() {
  [ -n "${TMUX:-}" ] || return 1
  local loc sock sess win tty
  # One display-message, not four: the fields have to describe the SAME moment.
  loc="$(tmux display-message -p "#{socket_path}"$'\t'"#{session_name}"$'\t'"#{window_index}"$'\t'"#{client_tty}" 2>/dev/null)" || return 1
  IFS=$'\t' read -r sock sess win tty <<<"$loc"
  [ -n "$sock" ] && [ -n "$sess" ] || return 1
  printf '%s\t%s\t%s\t%s\n' "${sock##*/}" "$sess" "$win" "$tty"   # socket path -> server name
}

# Prefix+L: the last PLACE this terminal was, a session and window on any world. tmux's own
# switch-client -l cannot answer that: it is per server, so a cross-world hop (a fresh client)
# has nothing, and per session, so a window jump inside one session (the agent panel, muxpoon)
# is skipped. The hooks in .tmux.conf call `mark` on every arrival; `back` goes to the place
# before. Keyed by tty, which survives a hop while the client does not.
PLACES_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/tmx/places"
# How long a mark waits on the places lock. The holder runs one list-clients; past this a
# server is wedged, and the mark fails loudly rather than queue every later hook behind it.
MARK_LOCK_SECS=5

_places_file() { printf '%s/%s\n' "$PLACES_DIR" "${1//\//_}"; }

# _mark_one <tty> <server> <session> <window_id> -- the file holds "now" then "before". The
# caller holds the places lock; the temp name is this process's own, so a rename never takes
# another mark's half-written file.
_mark_one() {
  local f here now
  f="$(_places_file "$1")" here="$2"$'\t'"$3"$'\t'"$4"
  now="$(head -1 "$f" 2>/dev/null)"
  [ "$now" = "$here" ] && return 0
  { printf '%s\n%s\n' "$here" "$now" > "$f.$$" && mv -f "$f.$$" "$f"; } 2>/dev/null ||
    { rm -f "$f.$$"; return 1; }
}

# mark <socket_path> <session> <window_id> [<tty>] -- this terminal is now here. With no tty
# (session-window-changed has no client), every terminal attached to that session.
#
# Hooks fire several marks per arrival, and a hop fires them on two servers at once, so each
# mark reads and rewrites the file under one lock. It records only a client that list-clients
# shows on that window right now: a hook that ran late, after the client moved on (a hop to
# another world, a second jump), would otherwise make the place it left "now", and L would go
# nowhere. The move's own hook records where the client went; a place left before its hook
# ran is skipped.
cmd_mark() {
  local sock="${1:-}" sess="${2:-}" win="${3:-}" tty="${4:-}" srv t w
  [ -n "$sock" ] && [ -n "$sess" ] && [ -n "$win" ] || return 0
  srv="${sock##*/}"
  mkdir -p "$PLACES_DIR" 2>/dev/null || return 0
  local arrived=""
  {
    flock -w "$MARK_LOCK_SECS" 9 || return 1
    while IFS=$'\t' read -r t w; do
      [ -n "$t" ] && [ "$w" = "$win" ] && { [ -z "$tty" ] || [ "$t" = "$tty" ]; } &&
        { arrived=1; _mark_one "$t" "$srv" "$sess" "$win"; }
    done < <(tmux -L "$srv" list-clients -t "=$sess" -F '#{client_tty}'$'\t''#{window_id}' 2>/dev/null)
  } 9>>"$PLACES_DIR/.lock"
  # A visit only when a client is on that window now: a hook that ran late is not one.
  [ -z "$arrived" ] || _seen "$srv" "$sess"
  return 0
}

# Sessions you were in, kept past the session: `tmx recent` reopens one that has since closed
# (a wind-down, a kill-server, a reboot). tmux keeps nothing of a closed session, so every
# arrival (cmd_mark) refreshes one record per session: "<epoch> <server> <session> <dir>".
# Its time is the last visit, which is when a session you closed was last on screen.
SEEN_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/tmx/sessions"
RECENT_DAYS=7

# The name is percent-encoded, so two session names never share a file ("a/b" and "a_b" differ).
_seen_file() {
  local name="$2" out="" c i
  for (( i = 0; i < ${#name}; i++ )); do
    c="${name:i:1}"
    case "$c" in [A-Za-z0-9._-]) out+="$c" ;; *) out+="$(printf '%%%02X' "'$c")" ;; esac
  done
  printf '%s/%s__%s\n' "$SEEN_DIR" "$1" "$out"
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

# _age <epoch> -- "5m", "3h", "2d" since then.
_age() {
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
    printf '%s\t%s\t%s\t%s\t%-4s %s/%s  %s\n' "$t" "$srv" "$sess" "$dir" "$(_age "$t")" "$srv" "$sess" "${dir/#$HOME/$tilde}"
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
      local n=0 first=""
      while IFS=$'\t' read -r t srv sess dir; do
        [ "$sess" = "$arg" ] || [ "$srv/$sess" = "$arg" ] || continue
        n=$(( n + 1 ))
        [ -n "$first" ] || first="$t"$'\t'"$srv"$'\t'"$sess"$'\t'"$dir"
      done <<<"$rows"
      [ -z "$first" ] || IFS=$'\t' read -r t srv sess dir <<<"$first"
      [ "$n" -lt 2 ] || echo "tmx: $n sessions named '$arg' closed; taking the newest, $srv/$sess (name one as <server>/<session>)" >&2
      [ -n "$first" ] || die "no session '$arg' closed in the last $RECENT_DAYS days (tmx recent --list)" ;;
  esac
  _reopen "$srv" "$sess" "$dir"
}

# back -- Prefix+L: go to the place before this one. A window that has closed since means its
# session, on whatever window it shows now.
cmd_back() {
  local loc tty="" srv="" sess="" win=""
  loc="$(_current_loc)" && IFS=$'\t' read -r _ _ _ tty <<<"$loc"
  [ -n "$tty" ] && { read -r _ && IFS=$'\t' read -r srv sess win; } 2>/dev/null < "$(_places_file "$tty")"
  if [ -z "$srv" ] || [ -z "$sess" ] || ! tmux -L "$srv" has-session -t "=$sess" 2>/dev/null; then
    # A message, not a failure: run-shell shows a non-zero exit as a broken-key popup.
    tmux display-message "tmx: no last place"
    return 0
  fi
  tmux -L "$srv" list-windows -t "=$sess" -F '#{window_id}' 2>/dev/null | grep -qxF -- "$win" || win=""
  _enter "$srv" "$sess${win:+:$win}"
}

# tmux commands the next _arrive runs once its client is attached (cmd_land sets it for a hop request).
_ARRIVE_CHAIN=()

# _arrive <server> [<session>] -- the last step of land: attach this terminal, or, when the
# client is already on <server> (TMX_ARRIVE=switch), switch it there rather than replace it. TMX_CLIENT names the client to switch; empty means tmux's current one.
_arrive() {
  local srv="$1" sess="${2:-}"
  if [ "${TMX_ARRIVE:-}" = switch ]; then
    exec tmux -L "$srv" switch-client ${TMX_CLIENT:+-c "$TMX_CLIENT"} ${sess:+-t "=$sess"}
  fi
  # $TMUX is still set after a detach -E (see _enter); attach refuses to nest while it is.
  unset TMUX
  exec tmux -L "$srv" attach ${sess:+-t "=$sess"} "${_ARRIVE_CHAIN[@]}"
}

# Two ways to arrive in a world, on purpose:
#
#   hop   resume where you left off  -> flip back and forth between two pieces of work
#   root  the world's landing page   -> "take me to the top of hub"
#
# hop is the one you want bound to a key you hit all day; root is the deliberate
# "start from the beginning" move.
_enter() {
  local target="${1:?needs a server name}" mode="${2:-last}"

  if world_hidden "$target"; then
    # A message, not a failure, from a key: run-shell turns a non-zero exit into a
    # "returned 1" popup that reads as a broken binding.
    [ -n "${TMUX:-}" ] || die "'$target' is hidden on this machine ($MANIFEST_DIR/hidden)"
    tmux display-message "tmx: '$target' is hidden on this machine ($MANIFEST_DIR/hidden)"
    return 0
  fi

  if [ -n "${TMUX:-}" ]; then
    local loc srv=""
    loc="$(_current_loc)" && srv="${loc%%$'\t'*}"
    # Already on that server: no socket to cross, so switch the client instead of replacing it
    # with a fresh attach, which blanks the terminal for nothing.
    if [ "$srv" = "$target" ]; then
      ( TMX_ARRIVE=switch cmd_land "$target" "$mode" )
      return 0
    fi
    # -E runs after this client detaches, so the two halves read as one motion.
    #
    # It MUST dispatch to `land`, not back to hop/root. tmux does NOT clear $TMUX
    # for the -E command — it stays set, pointing at the server you just left. So a
    # hop/root on the far side would see $TMUX, take this same branch, and recurse
    # instead of attaching: you end up detached, and the next `ensure` leaves a
    # stray session behind. `land` never looks at $TMUX.
    # $mode is quoted too: pick passes "<session>" or "<session>:<window>",
    # and a session name is free to contain spaces.
    # A fleet worker's server is ssh in this terminal: carry the local place so a detach there comes back.
    local back=""
    if [[ "$target" == *@* ]]; then
      local bsrv bsess bwin
      IFS=$'\t' read -r bsrv bsess bwin _ <<<"$loc"
      [ -z "$bsess" ] || back="TMX_BACK=$(printf '%q' "$bsrv/$bsess:$bwin") "
    fi
    tmux detach-client -E \
      "$back$(printf '%q' "$SELF") land $(printf '%q' "$target") $(printf '%q' "$mode")"
    return 0
  fi

  # Outside tmux with no terminal of our own (a Hyprland key, a waybar click, the pin): the
  # hop belongs in the terminal you were typing in, not in a new window. Same move as above,
  # aimed at that client by name.
  if [ ! -t 0 ]; then
    _drive_newest "$target" "$mode" && return 0
  fi
  cmd_land "$target" "$mode"
}

# _newest_client -- "<server> <client> <pid>" of the client typed in most recently, across
# every live world. Empty when no terminal is attached anywhere.
_newest_client() {
  local s
  while IFS= read -r s; do
    [ -n "$s" ] && tmux -L "$s" list-clients \
      -F "#{client_activity} $s #{client_name} #{client_pid}" 2>/dev/null
  done < <(tmux_live_servers) | sort -rn | awk 'NR==1' | cut -d' ' -f2-
}

# _drive_newest <server> <mode> -- hop the newest client to <server> and focus its terminal.
# With no client anywhere, a new terminal is the only place left to land.
_drive_newest() {
  local target="$1" mode="$2" srv client pid
  read -r srv client pid < <(_newest_client)
  if [ -z "${client:-}" ]; then
    command -v kitty >/dev/null 2>&1 && [ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ] || return 1
    setsid -f kitty -e "$SELF" land "$target" "$mode" >/dev/null 2>&1
    return 0
  fi
  if [ "$srv" = "$target" ]; then
    ( TMX_ARRIVE=switch TMX_CLIENT="$client" cmd_land "$target" "$mode" ) || return 1
    _focus_terminal "$pid"
    return 0
  fi
  tmux -L "$srv" detach-client -t "$client" -E \
    "$(printf '%q' "$SELF") land $(printf '%q' "$target") $(printf '%q' "$mode")" || return 1
  _focus_terminal "$pid"
  return 0
}

# _focus_terminal <pid> -- on Hyprland, focus the window whose process is an ancestor of
# <pid> (the tmux client runs under the terminal's shell). Nothing elsewhere, or over ssh.
_focus_terminal() {
  local pid="$1" wins
  [ -n "${HYPRLAND_INSTANCE_SIGNATURE:-}" ] && command -v hyprctl >/dev/null 2>&1 || return 0
  wins=" $(hyprctl clients -j 2>/dev/null | jq -r '.[].pid' 2>/dev/null | tr '\n' ' ')"
  while [ -n "$pid" ] && [ "$pid" -gt 1 ] 2>/dev/null; do
    case "$wins" in *" $pid "*) hyprctl dispatch "hl.dsp.focus({ window = \"pid:$pid\" })" >/dev/null 2>&1; return 0 ;; esac
    pid="$(ps -o ppid= -p "$pid" 2>/dev/null | tr -d ' ')"
  done
  return 0
}

# popup <cmd> [arg...] -- run <cmd> in a popup on the terminal you typed in last and focus it,
# so a desktop key (Super+A) shows a tool where you work. No terminal attached: one floating kitty.
cmd_popup() {
  [ $# -gt 0 ] || die "popup needs a command"
  local srv client pid
  read -r srv client pid < <(_newest_client)
  if [ -z "${client:-}" ]; then
    command -v kitty >/dev/null 2>&1 && [ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ] ||
      die "no tmux client is attached and no display to open a terminal on"
    setsid -f kitty --class floating-term -e "$@" >/dev/null 2>&1
    return 0
  fi
  tmux -L "$srv" display-popup -c "$client" -E -w 95% -h 95% "$(printf '%q ' "$@")" || return 1
  _focus_terminal "$pid"
}

# client -- "<server> <client>" of the terminal you typed in last, so another script can
# aim display-popup -c or switch-client -c at it (scratch.sh popup).
cmd_client() {
  local srv client pid
  read -r srv client pid < <(_newest_client)
  [ -n "${client:-}" ] || die "no tmux client is attached to any world"
  printf '%s %s\n' "$srv" "$client"
}

# A world key pressed in a session reached by goto <host>@<server>: that tmux belongs to the worker,
# so its keys would act on the worker's worlds (Prefix+N lands in the worker's own hub). cmd_land
# starts the attach with TMX_HOP_TOKEN in the client's environment. A world verb on the worker finds
# that token on the client that pressed the key, records the verb and its arguments under it, and
# detaches that client with HOP_RC (75, EX_TEMPFAIL), which the ssh hands back. cmd_land reads the
# request (hop-take), attaches home again and runs it in that client, as if pressed there.
HOP_RC=75
HOP_DIR="${XDG_STATE_HOME:-$HOME/.local/state}/tmx/hop"

_hop_token_ok() { [[ "$1" =~ ^[A-Za-z0-9._-]+$ ]]; }

# _hop_client -- "<client tty>\t<token>" when the client that pressed the key was hopped here. A
# client's environment is /proc/<pid>/environ, so anywhere without it (macOS) a key acts as before.
_hop_client() {
  [ -n "${TMUX:-}" ] || return 1
  local info pid tty tok
  info="$(tmux display-message -p "#{client_pid}"$'\t'"#{client_tty}" 2>/dev/null)" || return 1
  IFS=$'\t' read -r pid tty <<<"$info"
  [ -n "$pid" ] && [ -n "$tty" ] && [ -r "/proc/$pid/environ" ] || return 1
  tok="$(tr '\0' '\n' <"/proc/$pid/environ" 2>/dev/null | sed -n 's/^TMX_HOP_TOKEN=//p')"
  tok="${tok%%$'\n'*}"
  _hop_token_ok "$tok" || return 1
  printf '%s\t%s\n' "$tty" "$tok"
}

# _hop_redirect <verb> [arg...] -- on a hop client, hand the verb to the machine the client came
# from and return 0; anywhere else return 1 and the caller runs it here. One request per token,
# one argument per line.
_hop_redirect() {
  local c tty tok a f
  for a in "$@"; do [[ "$a" != *$'\n'* ]] || return 1; done
  c="$(_hop_client)" || return 1
  IFS=$'\t' read -r tty tok <<<"$c"
  mkdir -p "$HOP_DIR" || return 1
  find "$HOP_DIR" -type f -mtime +1 -delete 2>/dev/null   # a request the home side never read
  f="$HOP_DIR/$tok"
  { printf '%s\n' "$@" > "$f.$$" && mv -f "$f.$$" "$f"; } || { rm -f "$f.$$"; return 1; }
  tmux detach-client -t "$tty" -E "exit $HOP_RC" || { rm -f "$f"; return 1; }
}

# _hop_request_ok <verb> [arg...] -- rc 0 for what a world key sends (_hop_redirect). The worker wrote
# the request, so this machine runs nothing else: no popup command but tmx's own two, no stray verb.
_hop_request_ok() {
  case "${1:-}" in
    root|hop|toggle|back|board|open) return 0 ;;
    popup) [ $# -eq 3 ] && [ "$2" = tmx ] && { [ "$3" = pick ] || [ "$3" = sessionize ]; } ;;
    *) [ $# -eq 1 ] && _is_world "$1" ;;       # `tmx <world>`
  esac
}

# hop-take <token> -- print the recorded request and delete it. Run on the worker by cmd_land.
cmd_hop_take() {
  local f="$HOP_DIR/${1:-}"
  _hop_token_ok "${1:-}" && [ -f "$f" ] || return 0
  cat "$f" && rm -f "$f"
}

# land <server> [last|root|<session>|<session>:<window>] -- the far side of a hop.
# Never consults $TMUX, because it is reached from `detach-client -E`, where $TMUX is
# still set to the OLD server.
cmd_land() {
  local target="${1:?land needs a server name}" mode="${2:-last}" want=""

  # A fleet worker's server (cmd_goto): attach to it over ssh, in this terminal.
  if [[ "$target" == *@* ]]; then
    local at=() back="${TMX_BACK:-}" rc=0 host="${target%%@*}" tok="$$.$RANDOM$RANDOM" req=()
    unset TMX_BACK                 # read once: a later land in this process is not a hop back
    # last and root: that server's most recent session, which is what tmux attach picks.
    case "$mode" in last|root) ;; *) at=(-t "=$mode") ;; esac
    _fleet_lib || die "cannot read fleet-hosts.sh"
    # The token marks this client as a hop client: a world key pressed over there records its
    # request under it and detaches with HOP_RC (_hop_redirect), and the request is read back here.
    FLEET_SSH_TTY=1 fleet_host_run "$host" env "TMX_HOP_TOKEN=$tok" tmux -L "${target#*@}" attach "${at[@]}" || rc=$?
    if [ "$rc" = "$HOP_RC" ]; then
      mapfile -t req < <(fleet_host_run "$host" tmx hop-take "$tok" 2>/dev/null)
      if [ ${#req[@]} -gt 0 ] && ! _hop_request_ok "${req[@]}"; then
        printf 'tmx: %s asked for a request this machine does not run: %s\n' "$host" "${req[*]}" >&2
        req=()
      fi
      [ ${#req[@]} -eq 0 ] || rc=0
    fi
    # No place to return to (a goto typed in a bare terminal): the key runs here, where it was meant.
    [ ${#req[@]} -eq 0 ] || [ -n "$back" ] || exec "$SELF" "${req[@]}"
    [ -n "$back" ] || return "$rc"
    # Any end there, a detach, a dropped link or a session gone, returns to the local place the hop
    # left (_enter sets TMX_BACK), not a bare shell. A failure waits for Enter so it can be read.
    if [ "$rc" != 0 ]; then
      printf 'tmx: attach to %s %s ended with rc %s; Enter goes back to %s\n' "$target" "$mode" "$rc" "$back" >&2
      read -r _ || true
    fi
    # A world key pressed over there runs in this client the moment it is attached, as if pressed here.
    [ ${#req[@]} -eq 0 ] || _ARRIVE_CHAIN=(\; run-shell "$(_fh_sq "$SELF" "${req[@]}")")
    cmd_land "${back%%/*}" "${back#*/}"
  fi

  # An explicit session is passed through so ensure wakes it if it is on demand
  # (`?name`): that is how `goto` and Prefix+f reach one that is not running.
  case "$mode" in
    last|root) ;;
    *)         want="${mode%%:*}" ;;
  esac
  cmd_ensure "$target" "$want" >/dev/null

  # Every session in the manifest was skipped as not-on-this-machine, so there is
  # nothing to attach to. Say so, rather than falling through to `exec tmux attach`
  # and dying on tmux's "no sessions" — a client world reached from a machine that
  # does not hold any of that client's repos is the case that gets here.
  # tmux must open on any machine with this config: when none of the world's repos are
  # cloned here, land on one shell in ~, as an ad-hoc world with no manifest does.
  if [ "$(session_count "$target")" -eq 0 ]; then
    tmux -L "$target" new-session -A -d -s "$target" -c "$HOME" 2>/dev/null
    printf 'tmx: nothing %s boots exists on this machine; opened a shell in ~\n' "$target" >&2
  fi

  # An explicit target from pick. Anything that is not one of the two keywords
  # is a session name, optionally with a window after a colon.
  case "$mode" in
    last|root) ;;
    *)
      local want_sess="${mode%%:*}" want_win=""
      case "$mode" in *:*) want_win="${mode#*:}" ;; esac
      if tmux -L "$target" has-session -t "=$want_sess" 2>/dev/null; then
        # select-window before attaching: it sets the session's current window, so
        # the client opens on the row that was picked rather than wherever the
        # session was left.
        [ -n "$want_win" ] &&
          tmux -L "$target" select-window -t "$want_sess:$want_win" 2>/dev/null
        _arrive "$target" "$want_sess"
      fi
      # Picked a session that died between listing and landing — fall through to
      # resume rather than dumping the user on an error.
      mode=last
      ;;
  esac

  if [ "$mode" = "root" ]; then
    local landing
    landing="$(_landing "$target")"
    if [ -n "$landing" ] && tmux -L "$target" has-session -t "=$landing" 2>/dev/null; then
      # Select the page's window FIRST: _refresh_landing types into the current window,
      # which would otherwise be whichever board was last open.
      local lwin
      lwin="$(_landing_window "$target" "$landing")"
      [ -n "$lwin" ] && tmux -L "$target" select-window -t "$landing:$lwin" 2>/dev/null
      _refresh_landing "$target" "$landing"
      _arrive "$target" "$landing"
    fi
  fi

  # Resume: the most recently used session that is NOT the landing page.
  #
  # Two things had to be got right here.
  #
  # A bare `attach` is not good enough: tmux's documented rule is that it "will
  # prefer the most recently used UNATTACHED session", so a session that still has a
  # client on it — a second terminal, another window on the same world — gets
  # skipped and you land somewhere else. Pick explicitly by last_attached instead.
  #
  # And the landing page must be EXCLUDED. Visiting the root with N/M updates its
  # last_attached like any other visit, so a literal "most recent" reading sends you
  # back to the daily rather than to the work you were doing — resume felt random
  # because a quick N poisoned the next resume. Resume means "what I was working
  # on"; the root page is never that. Falls back to the landing (then to a plain
  # attach) when the world genuinely has nothing else.
  local landing_name last
  landing_name="$(_landing "$target")"
  last="$(_recent_session "$target")"

  # Nothing but the root in this world — go there rather than nowhere.
  [ -n "$last" ] || last="$landing_name"

  if [ -n "$last" ] && tmux -L "$target" has-session -t "=$last" 2>/dev/null; then
    _arrive "$target" "$last"
  fi
  _arrive "$target"
}

# _recent_session <server> [exclude] -- the session you were last working on in a world:
# most recent last_attached, never the landing page, never <exclude>. Empty when the world
# holds nothing else.
_recent_session() {
  local srv="$1" exclude="${2:-}"
  tmux -L "$srv" list-sessions \
      -F '#{session_last_attached} #{session_name}' 2>/dev/null \
    | sort -rn | cut -d' ' -f2- \
    | grep -vxF -e "$(_landing "$srv")" -e "$exclude" | awk 'NR==1'
}

# A world is a known name or a running server, hidden ones included: _enter explains those.
# grep without -q: an early exit would SIGPIPE the writer, which pipefail reads as no match.
_is_world() {
  world_hidden "$1" && return 0
  known_servers | grep -Fx -- "$1" >/dev/null && return 0
  tmux_live_servers | grep -Fx -- "$1" >/dev/null
}

# Anything else is a typo or a key still bound to a removed verb. It stops here: _enter
# would detach the client and boot an empty server of that name, which kicks you out.
cmd_hop() {
  local target="${1:?hop needs a server name}"
  if ! _is_world "$target"; then
    [ -n "${TMUX:-}" ] || die "no world or command '$target' (tmx ls lists the worlds)"
    tmux display-message "tmx: no world or command '$target'"
    return 0
  fi
  _enter "$target" last
}

# toggle -- Prefix+C-h. On hub, resume lab; anywhere else (lab, another world, outside tmux),
# resume hub. The two worlds every manifest and README names, so there is no knob to swap.
cmd_toggle() {
  local cur_srv
  cur_srv="$(_current_loc | cut -f1)" || cur_srv=""
  if [ "$cur_srv" = hub ]; then cmd_hop lab; else cmd_hop hub; fi
}

# root <server> -- the world's landing page (Prefix+N: hub's daily), put back if you wandered off it.
cmd_root() {
  _enter "${1:?root needs a server name}" root
}

# goto <server> <session> -- hop to a world and land on a NAMED session.
#
# The third way to arrive, beside hop (resume) and root (landing page): "take me to THIS
# session, wherever it lives". `pick` has always done it by calling _enter with an
# explicit session; this only gives that a name so another surface can ask for it.
# sessionizer.sh is the caller: a directory belongs in the world worlds.sh routes it to, and
# creating it here instead would be a second session on one dir. A session some manifest
# declares goes to that world, whichever world was named.
#
# Deliberately NOT a `land` call. land is the FAR side of the hop and never looks at
# $TMUX, so calling it from inside a live client skips the detach entirely (see _enter).
#
# A server on another machine is <host>@<server>, the way fleet-sessions and agent-panel name
# a fleet worker's rows (<host>@<server>/<session>:<window>, fleet-hosts.sh fleet_host_panel):
# `goto <host>@<server> <session>[:<window>]`, or the row's target as one word. It hops like
# a local world: inside tmux this client detaches and `land` runs the ssh attach in its
# terminal, so the worker's tmux is never nested inside a pane here.
cmd_goto() {
  local world="${1:?goto needs a server name}" sess="${2:-}"
  if [[ "$world" == *@* ]]; then
    if [ -z "$sess" ] && [[ "$world" == */* ]]; then sess="${world#*/}"; world="${world%%/*}"; fi
    _remote_ok "$world" "$sess" || return 0
    _enter "$world" "$sess"
    return
  fi
  sess="${2:?goto needs a session name}"
  _enter "$(_declared_world "$world" "$sess")" "$sess"
}

# board -- Prefix+i: ask the hub for its Home tab, then go to its window. A verb of its own, not two
# commands in the key, so a hopped worker session hands both to the home machine.
cmd_board() {
  "$HOME/.local/bin/hub" tab home
  cmd_goto hub hub:board
}

# _fleet_lib -- source fleet-hosts.sh, the fleet roster and its one ssh path. Only a remote
# target needs it, so no other verb pays for it.
_fleet_lib() {
  declare -F fleet_host_run >/dev/null && return 0
  # shellcheck source=../../lib/fleet-hosts.sh
  . "${FLEET_HOSTS_LIB:-${SELF%/*}/../../lib/fleet-hosts.sh}"
}

# _remote_ok <host>@<server> <session> -- rc 0 when the server and session are named and
# <host> is in the fleet roster. Else say why the way cmd_hop does (a message inside tmux, an
# error outside) and return 1, before anything detaches or dials.
_remote_ok() {
  local host="${1%%@*}" srv="${1#*@}" why=""
  if [ -z "$host" ] || [ -z "$srv" ] || [ -z "$2" ]; then
    why="goto $1 needs <host>@<server>/<session>[:<window>]"
  elif ! _fleet_lib; then
    why="cannot read fleet-hosts.sh"
  else
    fleet_hosts >/dev/null
    fleet_host "$host" >/dev/null ||
      why="$host is not a fleet worker ($FLEET_HOSTS_GROUP in home-config's inventory)${FLEET_ROSTER_ERR:+: $FLEET_ROSTER_ERR}"
  fi
  [ -n "$why" ] || return 0
  [ -n "${TMUX:-}" ] || die "$why"
  tmux display-message "tmx: $why"
  return 1
}

# How old the fleet state may be before Prefix+P stops trusting it. fleet-state.service
# writes it every minute, so five minutes means the writer has stopped.
FLEET_STATE_MAX_AGE=300
# The widest a row may be: the hub runs in an 80-column tmux pane (dashboards rule 11).
ROW_WIDTH=80
SESSION_NAME_WIDTH=30
# A favourite session's mark (tags.sh fav), a star and a space: two cells, the width of the
# indent it replaces. Written as UTF-8 bytes, since $'\u...' depends on the caller's locale.
FAV_MARK=$'\xe2\x98\x85 '

declare -gA FLEET=() FLEET_SESSIONS=() FLEET_TOPIC=()
FLEET_EPOCH=0

# _fleet_load -- read the fleet state document into FLEET (<world>/<session>:<window> ->
# bucket, idle minutes) and FLEET_SESSIONS. Agent state is read here, never recomputed.
# Returns 1 when the document cannot be trusted: missing, old, or written by a pass that
# could not read agent-panel, whose session list is empty rather than true. Every agent
# would then look stranded, and the human closes what that list shows.
_fleet_load() {
  local file="${FLEET_STATE_FILE:-${XDG_STATE_HOME:-$HOME/.local/state}/fleet/state.json}"
  local epoch target bucket idle topic
  epoch="$(jq -r 'select((.unreadable // []) | index("agent-panel") | not) | .generated_epoch // 0' \
    "$file" 2>/dev/null)"
  [ -n "$epoch" ] && [ $(( $(date +%s) - epoch )) -le "$FLEET_STATE_MAX_AGE" ] || return 1
  FLEET_EPOCH="$epoch"
  FLEET=() FLEET_SESSIONS=() FLEET_TOPIC=()
  while IFS=$'\t' read -r target bucket idle topic; do
    [ -n "$target" ] || continue
    FLEET["$target"]="$bucket"$'\t'"$idle"
    FLEET_SESSIONS["${target%:*}"]=1
    # A fleet worker's row (<host>@<server>/<session>:<window>) has no local pane to title it.
    [[ "$target" != *@* ]] || FLEET_TOPIC["$target"]="$topic"
  done < <(jq -r '.sessions[] | select(.target) | [.target, .bucket, (.idle_min // 0), (.topic // "")] | @tsv' \
    "$file" 2>/dev/null)
}

# _remote_rows -> _ROWS: a world per fleet worker server (<host>@<server>) and a row per agent
# on it, from the fleet state, the same rows fleet-sessions read over ssh. Nothing here dials a
# worker: Enter on a row is the hop (cmd_goto), and the state document is what says it is live.
_remote_rows() {
  local t w sess n disp keyed=""
  local -A count=()
  _ROWS=""
  for t in "${!FLEET[@]}"; do
    [[ "$t" == *@*/* ]] || continue
    w="${t%%/*}"; sess="${t#*/}"
    # The row names its window: a session can hold more than one agent.
    _fleet_col "$t"; _mid "$sess" "$SESSION_NAME_WIDTH"
    printf -v disp '  %-*s %s  %s' "$SESSION_NAME_WIDTH" "$_MID" "$_COL" "${FLEET_TOPIC["$t"]:-}"
    _row "$w" "${sess%:*}" "${sess##*:}" "$disp"
    keyed+="$w"$'\t'1$'\t'"$sess"$'\t'"$_ROW"$'\n'
    count["$w"]=$(( ${count["$w"]:-0} + 1 ))
  done
  [ "${#count[@]}" -gt 0 ] || return 0
  for w in "${!count[@]}"; do
    n=agents; [ "${count["$w"]}" = 1 ] && n=agent
    _row "$w" '' '' "$w  ${count["$w"]} $n  (fleet worker)"
    keyed+="$w"$'\t'0$'\t'$'\t'"$_ROW"$'\n'
  done
  # One sort for every worker: the hash order is random, and a world's row must head its own.
  _ROWS="$(printf '%s' "$keyed" | sort -t$'\t' -k1,1 -k2,2 -k3,3 | cut -f4-)"$'\n'
}

# The row helpers set a variable (_IDLE, _COL, _MID, _ROW) instead of printing it: a $(...)
# is a fork, _all_rows formats every window, and on a loaded machine a fork costs
# milliseconds, so Prefix+P took seconds to open with thirty agent sessions on lab.

# _idle_text <minutes> -> _IDLE: 45m, 8h, 2d.
_idle_text() {
  if [ "$1" -lt 60 ]; then _IDLE="${1}m"
  elif [ "$1" -lt 1440 ]; then _IDLE="$(( $1 / 60 ))h"
  else _IDLE="$(( $1 / 1440 ))d"
  fi
}

# _fleet_col <target> -> _COL: "NEEDS    8h", or empty for a window with no agent.
_fleet_col() {
  local v="${FLEET["$1"]:-}"
  _COL=""
  [ -n "$v" ] || return 0
  _idle_text "${v##*$'\t'}"
  printf -v _COL '%-7s %3s' "${v%%$'\t'*}" "$_IDLE"
}

# _mid <text> <width> -> _MID, cut from the middle: the tail of an agent session name is the
# -agent-N that tells it from its siblings.
_mid() {
  if [ "${#1}" -le "$2" ]; then _MID="$1"
  else _MID="${1:0:$2-11}~${1: -10}"
  fi
}

# _row <server> <session> <window> <display> -> _ROW, one list row cut to ROW_WIDTH, no newline.
_row() {
  local d="$4"
  [ "${#d}" -le "$ROW_WIDTH" ] || d="${d:0:ROW_WIDTH-1}~"
  printf -v _ROW '%s\t%s\t%s\t%s' "$1" "$2" "$3" "$d"
}

# _all_rows -- every world, session and window, in one list, what needs a look first.
#
# This is the one view no other tool here can give you. choose-tree (Prefix+w) is
# server-scoped by construction. Seeing hub and lab at once
# has to be assembled from outside both, which is what this does.
#
# There is no preview pane. Everything worth knowing is ON the row, because a preview
# only describes whatever the cursor happens to be sitting on -- you have to arrow
# through the list to learn what is in it. The list itself has to answer "what is this".
#
# Stranded rows come first: a session with no agent that no manifest declares, or a live
# server with no manifest. Nothing else will ever come back for those. A stranded session
# shows there only, as one row.
#
# A session with one window is one row, since the window row would only repeat it. An
# agent's row reads as its state, idle time and task. A session with several windows
# keeps a row per window. A world that is down gets a row, and Enter starts it.
#
# Emits TAB-separated: <server> <session> <window-or-empty> <display>. fzf renders
# only field 4 (--with-nth=4) and the first three are the machine target. A heading has
# all three empty, and Enter on one does nothing. Kept separate from the fzf call so it
# can be tested without a terminal.
#
# Three tmux calls per world, whatever it holds: list-sessions, list-panes -a and
# list-windows -a, read into per-session maps before the session loop. Nothing in the loops
# forks (tests/integ/tmx_rows_cost.bats pins it).
_all_rows() {
  local s n sess wins att spath created activity idx wname wact pcmd ptitle line m1
  local disp mark what col title need body="" rows word known now fleet_ok=0 name f fav
  local -a stranded=() sessions=()
  local -A declared=() what_of=() wrows_of=() col_of=() title_of=() need_of=()

  printf -v now '%(%s)T' -1
  known=" $(known_servers | tr '\n' ' ') "
  if _fleet_load; then
    fleet_ok=1
    # A session some manifest declares is never stranded, hidden worlds included: the
    # same list `tmux-close protected` reads, loaded once instead of asked per session.
    while read -r name f; do declared["$name"]=1; done <<< "$(world_declared)"
  fi

  while IFS= read -r s; do
    [ -n "$s" ] || continue

    mapfile -t sessions < <(tmux -L "$s" list-sessions -F \
      "#{session_name}"$'\t'"#{session_windows}"$'\t'"#{session_attached}"$'\t'"#{session_path}"$'\t'"#{session_created}"$'\t'"#{session_activity}"$'\t'"#{?@fav,1,0}" 2>/dev/null)
    n="${#sessions[@]}"
    if [ "$n" -eq 0 ]; then
      _row "$s" '' '' "$s  not running"; body+="$_ROW"$'\n'
      continue
    fi

    # The simple explanation of a session: WHERE it is and WHAT is running in it. Both are
    # derived, so an ad-hoc session gets described as well as a declared one and no manifest
    # has to be kept in sync with this. WHAT is its panes' commands, most common first.
    what_of=()
    while IFS=$'\t' read -r sess what; do
      [ -n "$sess" ] && what_of["$sess"]="$what"
    done < <(tmux -L "$s" list-panes -a -F "#{session_name}"$'\t'"#{pane_current_command}" 2>/dev/null \
      | awk -F'\t' -v OFS='\t' '{ n[$1 FS $2]++ } END { for (k in n) { split(k, f, FS); print f[1], n[k], f[2] } }' \
      | sort -t$'\t' -k1,1 -k2,2nr -k3,3r \
      | awk -F'\t' '
          $1 != s { if (NR > 1) { sub(/, $/, "", w); print s "\t" w }; s = $1; w = "" }
          { c = $3; sub(/[ \t].*/, "", c); w = w c ($2 > 1 ? " x" $2 : "") ", " }
          END { if (NR) { sub(/, $/, "", w); print s "\t" w } }')

    # One row per window. pane_current_command and pane_title resolve against the window's
    # ACTIVE pane, which is what makes these rows worth reading: the command says what is
    # running, the title is where a program puts its context (claude puts the task there,
    # nvim the filename). A session's last window also gives its one-row agent state.
    wrows_of=(); col_of=(); title_of=(); need_of=()
    while IFS=$'\t' read -r sess idx wname wact pcmd ptitle; do
      [ -n "$idx" ] || continue
      mark=' '; [ "$wact" = "1" ] && mark='*'
      # Window names here are usually git branches, which run long enough to shove every
      # later column off screen. Truncate rather than let the row wrap.
      [ ${#wname} -gt 16 ] && wname="${wname:0:15}~"
      ptitle="${ptitle% - Nvim}"          # nvim suffixes every title; it says nothing
      ptitle="${ptitle#[!a-zA-Z0-9~/]* }" # claude leads with a status glyph
      _fleet_col "$s/$sess:$idx"
      col_of["$sess"]="$_COL"; title_of["$sess"]="$ptitle"
      case "$_COL" in NEEDS*) need_of["$sess"]=$(( ${need_of["$sess"]:-0} + 1 )) ;; esac
      printf -v disp '      %2s%s %-16s %-11s %s' "$idx" "$mark" "$wname" "${_COL:-$pcmd}" "$ptitle"
      _row "$s" "$sess" "$idx" "$disp"; wrows_of["$sess"]+="$_ROW"$'\n'
    # An empty window name would collapse under read, shifting every field after it.
    done < <(tmux -L "$s" list-windows -a -F \
      "#{session_name}"$'\t'"#{window_index}"$'\t'"#{?#{==:#{window_name},},-,#{window_name}}"$'\t'"#{window_active}"$'\t'"#{pane_current_command}"$'\t'"#{pane_title}" \
      2>/dev/null)

    rows=""; need=0
    for line in "${sessions[@]}"; do
      IFS=$'\t' read -r sess wins att spath created activity fav <<< "$line"
      [ -n "$sess" ] || continue
      spath="${spath/#$HOME/\~}"
      what="${what_of["$sess"]:-}"

      # A session newer than the document cannot be in it yet, so it is not stranded.
      if [ "$fleet_ok" = 1 ] && [ -z "${FLEET_SESSIONS["$s/$sess"]:-}" ] \
        && [ "$created" -le "$FLEET_EPOCH" ] && [ -z "${declared["$sess"]:-}" ]; then
        _mid "$sess" "$SESSION_NAME_WIDTH"; _idle_text "$(( (now - activity) / 60 ))"
        printf -v disp '  %s  %-*s %s  idle %s  stranded' "$s" "$SESSION_NAME_WIDTH" "$_MID" "$what" "$_IDLE"
        [ "$fav" = "1" ] && disp="$FAV_MARK${disp:2}"
        _row "$s" "$sess" '' "$disp"; stranded+=("$_ROW")
        continue
      fi

      col="${col_of["$sess"]:-}"; title="${title_of["$sess"]:-}"
      need=$(( need + ${need_of["$sess"]:-0} ))
      _mid "$sess" "$SESSION_NAME_WIDTH"
      if [ "$wins" = "1" ] && [ -n "$col" ]; then
        printf -v disp '  %-*s %s  %s' "$SESSION_NAME_WIDTH" "$_MID" "$col" "$title"
      else
        m1="$_MID"; _mid "$spath" "$SESSION_NAME_WIDTH"
        printf -v disp '  %-13s %-22s %2s win  %s' "$m1" "$_MID" "$wins" "$what"
      fi
      [ "$att" = "1" ] && disp="$disp  (attached)"
      # A favourite (Prefix+t f, the session's @fav) leads with a star in place of the indent.
      [ "$fav" = "1" ] && disp="$FAV_MARK${disp:2}"
      _row "$s" "$sess" '' "$disp"; rows+="$_ROW"$'\n'
      [ "$wins" = "1" ] || rows+="${wrows_of["$sess"]:-}"
    done

    # The server itself, so one list replaces both this and the old server picker.
    word=sessions; [ "$n" = "1" ] && word=session
    disp="$s  $n $word"
    [ "$need" -gt 0 ] && disp="$disp  $need need you"
    case "$known" in
      *" $s "*) ;;
      *) disp="$disp  (no manifest)"
         [ "$fleet_ok" = 1 ] && { _row "$s" '' '' "  $s  (no manifest)  stranded"; stranded+=("$_ROW"); } ;;
    esac
    _row "$s" '' '' "$disp"; body+="$_ROW"$'\n'"$rows"
  done < <(_all_servers)

  if [ "$fleet_ok" != 1 ]; then
    _row '' '' '' 'fleet state is old: no agent state, no stranded marks'; printf '%s\n' "$_ROW"
  fi
  if [ "${#stranded[@]}" -gt 0 ]; then
    _row '' '' '' "STRANDED  ${#stranded[@]}  no agent, no manifest"; printf '%s\n' "$_ROW"
    printf '%s\n' "${stranded[@]}"
  fi
  printf '%s' "$body"
  if [ "$fleet_ok" = 1 ]; then _remote_rows; printf '%s' "$_ROWS"; fi
}

# pick -- Prefix+P, and a bare `tmx`. The one place to find a world, session or window.
#
# A tree over `_all_rows`: it opens collapsed to one row per world (the compact view), Enter
# or a click on a world opens its sessions and windows beneath it, and Enter or a click on a
# session or window goes there. Typing searches every row, open or not. The stranded block is
# one collapsed STRANDED row after the worlds. The rows are read once per open into a scratch
# dir, so opening and closing a world is instant and the next open starts collapsed again.
cmd_pick() {
  command -v fzf >/dev/null 2>&1 || die "fzf not installed"
  local dir q choice srv sess win
  dir="$(mktemp -d)" || die "no temp dir"
  _all_rows > "$dir/rows"
  [ -s "$dir/rows" ] || { rm -rf "$dir"; die "no tmux servers are running"; }
  : > "$dir/open"
  q="$(printf '%q' "$SELF")"
  export TMX_PICK_DIR="$dir"

  # No --preview on purpose: the rows say where each session is and what runs in it.
  choice="$(_tree_rows | fzf --reverse --border --no-sort \
    --delimiter=$'\t' --with-nth=4 \
    --prompt='worlds > ' \
    --header='Enter/click: go there . Tab/right-click: fold or unfold a world . Esc: cancel' \
    --bind "enter:transform:$q tree-enter {5}" \
    --bind "left-click:transform:$q tree-enter {5}" \
    --bind "tab:transform:$q tree-fold {5}" \
    --bind "right-click:transform:$q tree-fold {5}" \
    --bind 'double-click:ignore' \
    --bind "change:reload:$q tree-rows {q}")"
  rm -rf "$dir"                    # before the hop: _enter may exec tmux
  [ -n "$choice" ] || return 0

  # Cut by hand, not `IFS=$'\t' read`: a tab is IFS whitespace, so read folds a world row's
  # empty session and window and hands its display text back as the session. Every row has its
  # tabs; a line without them is not a row, and is not guessed at.
  [[ "$choice" == *$'\t'*$'\t'*$'\t'* ]] || return 0
  srv="${choice%%$'\t'*}"; choice="${choice#*$'\t'}"
  sess="${choice%%$'\t'*}"; choice="${choice#*$'\t'}"
  win="${choice%%$'\t'*}"
  [ -n "$srv" ] || return 0
  if [ -z "$sess" ] && [[ "$srv" == *@* ]]; then
    _enter "$srv" last             # a fleet worker's world: its most recent session, over ssh
  elif [ -z "$sess" ]; then
    cmd_hop "$srv"                 # a world row: resume where you were on it, starting it if down
  elif [ -n "$win" ]; then
    _enter "$srv" "$sess:$win"
  else
    _enter "$srv" "$sess"
  fi
}

# _tree_rows [query] -- the picker's rows: <server> <session> <window> <display> <key>.
# <key> names what Tab on that row opens or closes (a world, or STRANDED); an empty key
# means there is nothing to fold. Reads $TMX_PICK_DIR/rows and its `open` list; with a query, every
# row is shown so fzf can search all of them.
_tree_rows() {
  local dir="${TMX_PICK_DIR:?tree-rows runs inside tmx pick}"
  awk -F'\t' -v OFS='\t' -v all="${1:+1}" -v openf="$dir/open" '
    BEGIN { while ((getline k < openf) > 0) open[k] = 1 }
    function shown(k) { return all || (k in open) }
    function mark(k)  { return shown(k) ? "- " : "+ " }
    # A world row: a server, no session, display not indented. Ends any stranded block.
    $1 != "" && $2 == "" && $4 !~ /^ / {
      grp = $1
      if ($4 ~ / not running$/) print $1, "", "", "  " $4, ""
      else                      print $1, "", "", mark($1) $4, $1
      next
    }
    $1 == "" && $4 ~ /^STRANDED/ { grp = "STRANDED"; tail[++nt] = "\t\t\t" mark(grp) $4 "\tSTRANDED"; next }
    $1 == "" { note[++nn] = $0 "\t"; next }
    grp == "STRANDED" { if (shown(grp)) tail[++nt] = $0 "\t"; next }
    shown(grp) { print $0, "" }
    END { for (i = 1; i <= nt; i++) print tail[i]; for (i = 1; i <= nn; i++) print note[i] }
  ' "$dir/rows"
}

# tree-enter <key> -- the fzf action for Enter or a click: go there, a world included (it
# resumes where you were on it). STRANDED is a group, not a place, so it folds instead.
_tree_enter() {
  [ "${1:-}" = STRANDED ] && { _tree_fold STRANDED; return; }
  echo accept
}

# tree-fold <key> -- the fzf action for Tab or a right-click: open or close <key>, a world or
# STRANDED. A row with no key (a session or window) has nothing to fold.
_tree_fold() {
  local dir="${TMX_PICK_DIR:?tree-fold runs inside tmx pick}" key="${1:-}"
  [ -n "$key" ] || return 0
  if grep -qxF -- "$key" "$dir/open"; then
    grep -vxF -- "$key" "$dir/open" > "$dir/open.new"; mv "$dir/open.new" "$dir/open"
  else
    printf '%s\n' "$key" >> "$dir/open"
  fi
  printf 'reload:%q tree-rows\n' "$SELF"
}

# reload -- Prefix+r. Source the config into EVERY live server, not just this one. Each
# world is its own server and reads the config only when it starts, so a one-server reload
# leaves the others on old bindings: after the world keys flipped (#372), a hub started
# before it still had C-h -> lab while lab had C-h -> hub, and C-h bounced between them.
# Hidden worlds included on purpose: a running one should not keep stale keys either.
cmd_reload() {
  local s conf="${TMUX_CONF:-$HOME/.tmux.conf}"
  while IFS= read -r s; do
    [ -n "$s" ] && tmux -L "$s" source-file "$conf"
  done < <(tmux_live_servers)
  [ -n "${TMUX:-}" ] && tmux display-message "tmx: reloaded $conf on every server"
  return 0
}

main() {
  local verb="${1:-pick}"
  # A world key pressed in a hopped worker session runs at home (see _hop_redirect). The popup
  # verbs ask for a popup there: the worker's popup closes with the detach.
  case "$verb" in
    # goto stays on the worker: its one key caller is muxpoon, whose sessions are that machine's.
    ls|list|client|popup|land|mark|ensure|rows|tree-rows|tree-enter|tree-fold|reload|hop-take|goto|-h|--help) ;;
    pick|sessionize) _hop_redirect popup tmx "$verb" && return 0 ;;
    *)    _hop_redirect "$@" && return 0 ;;
  esac
  case "$verb" in
    ls|list)      cmd_ls ;;
    hop)          shift; cmd_hop "${1:-}" ;;
    toggle)       cmd_toggle ;;
    client)       cmd_client ;;
    popup)        shift; cmd_popup "$@" ;;
    root)         shift; cmd_root "${1:-}" ;;
    goto)         shift; cmd_goto "${1:-}" "${2:-}" ;;
    open)         shift; cmd_open "${1:-}" "${2:-}" "${3:-}" ;;
    land)         shift; cmd_land "${1:-}" "${2:-last}" ;;
    back)         cmd_back ;;
    recent)       shift; cmd_recent "${1:-}" ;;
    board)        cmd_board ;;
    hop-take)     shift; cmd_hop_take "${1:-}" ;;
    sessionize)   shift; exec "${SELF%/*}/sessionizer.sh" "$@" ;;
    mark)         shift; cmd_mark "$@" ;;
    ensure)       shift; cmd_ensure "${1:-}" "${2:-}" ;;
    pick)         cmd_pick ;;
    rows)         _all_rows ;;
    tree-rows)    shift; _tree_rows "${1:-}" ;;
    tree-enter)   shift; _tree_enter "${1:-}" ;;
    tree-fold)    shift; _tree_fold "${1:-}" ;;
    reload)       cmd_reload ;;
    -h|--help)    sed -n '2,/^$/p' "$SELF" ;;   # the header comment, to its first blank line
    *)            cmd_hop "$verb" ;;   # `tmx hub` is the common case
  esac
}

# Sourced (by the test suite) rather than run: stop here with every function defined but
# `main` never invoked. The default arm of main's dispatch is `cmd_hop`, so without this
# guard sourcing the file would try to SWITCH the caller's tmux client.
[[ "${BASH_SOURCE[0]}" != "$0" ]] && return 0

main "$@"
