# shellcheck shell=bash
# fleet-shepherd lib/core.sh: Shared plumbing: die, the lease (cmd_lease, write_lease, cmd_holds, tag_pane) and the shepherd log (cmd_log, log_rundown); backs the holds, lease and log subcommands.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

die() { echo "fleet-shepherd: $*" >&2; exit 2; }

# lease: "<holder> <epoch> <session id>". The runner exports FLEET_SHEPHERD_HOLDER=runner to its
# pass, so the Shepherd tab tells a pass from a human's loop. The session id is the claude session
# that holds it (`-` from outside claude): the runner writes the new pass's at launch, and the pass
# renews it at its step 0. Only that session acts (cmd_holds).
cmd_lease() {
  mkdir -p "$LEDGER" || die "cannot create $LEDGER"
  write_lease "${FLEET_SHEPHERD_HOLDER:-interactive}" "${CLAUDE_CODE_SESSION_ID:--}"
  tag_pane $(( $(date +%s) + FLEET_SHEPHERD_LEASE_MIN * 60 ))
}

write_lease() { printf '%s %s %s\n' "$1" "$(date +%s)" "$2" > "$LEASE"; }

# holds: exit 0 when the calling session may act for the shepherd: it holds the lease, nothing live
# holds it, or the caller is no claude session (a shell or a script is not a pass). Otherwise exit 3,
# naming the pass that holds it. Identity is the claude session id, not the pane: a resume moves a
# pass to another pane and keeps its id. The pass the runner just started holds it before its claude
# registers, for a lease window, so the pass it replaced cannot act in those seconds.
cmd_holds() {
  local me="${CLAUDE_CODE_SESSION_ID:-}" id at cur
  [ -n "$me" ] || return 0
  { read -r _ at id _; } 2>/dev/null < "$LEASE" || return 0
  [ -n "${id:-}" ] && [ "$id" != - ] && [ "$id" != "$me" ] || return 0
  if [ "$(pass_status "$id")" = gone ]; then
    { read -r cur _; } 2>/dev/null < "$PASS" || cur=""
    [ "$id" = "$cur" ] && [ $(( $(date +%s) - ${at:-0} )) -lt $(( FLEET_SHEPHERD_LEASE_MIN * 60 )) ] || return 0
  fi
  echo "fleet-shepherd: refused: pass ${id:0:8} holds the shepherd lease, not this session (${me:0:8}), and only the holder acts. The pass running now is in window $WINDOW of session $SESSION (Prefix P, its shepherd row); do nothing more here." >&2
  return 3
}

# tag_pane <expires> [pane]: exactly one tmux pane carries @shepherd, the one an interactive
# lease was taken from, and its value is the epoch the lease goes stale. A pane option, because
# one tmux session holds many agents, and a session option reads as set on every pane in it.
# Readers show the tag only while that is in the future (.tmux.conf @shepherd_live, agent-panel),
# so a shepherd that stopped renewing drops its tag with no cleanup. Every server in the socket
# dir is swept, found by tmux_servers_all. The pane argument is a
# pane on $SERVER: the runner tags the pass it starts, so the tag is there before the pass's own
# lease call. A lease taken outside tmux has no pane, so it only clears.
tag_pane() {
  local srv pid val
  while IFS= read -r srv; do
    tmux -L "$srv" list-panes -a -F '#{pane_id} #{@shepherd}' 2>/dev/null |
      while read -r pid val; do
        [ -z "$val" ] || tmux -L "$srv" set-option -p -t "$pid" -u @shepherd 2>/dev/null
      done
  done < <(tmux_servers_all)
  if [ -n "${2:-}" ]; then
    tmux -L "$SERVER" set-option -p -t "$2" @shepherd "$1" 2>/dev/null || true
    return 0
  fi
  [ -n "${TMUX:-}" ] || return 0
  # Bare tmux under $TMUX is the server this pass runs in; $TMUX_PANE names its pane.
  tmux set-option -p ${TMUX_PANE:+-t "$TMUX_PANE"} @shepherd "$1" 2>/dev/null || true
}

# log [--heading] <text>: the rundown's only writer of times. A model that types the time
# guesses it: on 2026-10-28 entries stamped 00:55 and 01:00 UTC 10-29 were written at 23:44 UTC.
cmd_log() {
  local heading=0
  [ "${1:-}" = --rundown ] && { shift; log_rundown "$@"; return; }
  [ "${1:-}" = --heading ] && { heading=1; shift; }
  if [ "$*" = - ]; then
    local line
    while IFS= read -r line; do [ -z "$line" ] || cmd_log "$line"; done
    return 0
  fi
  [ -n "$*" ] || die "usage: fleet-shepherd log [--heading] <text>"
  mkdir -p "$LEDGER" || die "cannot create $LEDGER"
  if [ "$heading" = 1 ]; then
    printf '\n## %s %s\n' "$(date -u '+%F %H:%M UTC')" "$*" >> "$LEDGER/log.md"
  else
    printf -- '- %s: %s\n' "$(date -u '+%H:%M UTC %m-%d')" "$*" >> "$LEDGER/log.md"
  fi
}

# log --rundown <title> < body: one record per rundown or chat answer. The body is read
# before anything is written, so an empty one leaves no file and no log line. The human's requests
# go in here, not in the body: the 22:50Z rundown of 2026-11-04 was a narrow answer that left out
# the CI cleanup they had just asked for. They are read before the new file exists, because
# `requests` counts finished ones from the last rundown.
log_rundown() {
  [ -n "$*" ] || die "usage: fleet-shepherd log --rundown <title> < body"
  local body requests stamp name f n=1
  body="$(cat)"
  [ -n "${body//[[:space:]]/}" ] || die "log --rundown: the body comes on stdin and was empty"
  requests="$(fleet-bench requests 2>&1)" || requests="## Your requests

Unreadable, so this record does not say what the human is waiting on: $requests"
  stamp="$(date -u '+%F %H:%M UTC')"
  name="$(printf '%s' "$stamp" | sed -E 's/^([0-9-]+) ([0-9]{2}):([0-9]{2}).*/\1T\2\3Z/')"
  mkdir -p "$LEDGER/rundowns" || die "cannot create $LEDGER/rundowns"
  f="$LEDGER/rundowns/$name.md"
  while [ -e "$f" ]; do n=$((n + 1)); f="$LEDGER/rundowns/$name-$n.md"; done
  printf '# %s\n\n%s\n\n%s\n\n%s\n' "$*" "$stamp" "$requests" "$body" > "$f.tmp" && mv "$f.tmp" "$f" \
    || die "cannot write $f"
  printf -- '- %s: rundown: %s (rundowns/%s)\n' "$(date -u '+%H:%M UTC %m-%d')" "$*" "${f##*/}" >> "$LEDGER/log.md"
  echo "$f"
}
