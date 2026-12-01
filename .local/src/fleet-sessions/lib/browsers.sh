# shellcheck shell=bash
# agent_browsers_reap: close the agent's Playwright browser windows that sit idle or pile up.
# Sourced by fleet-sessions, whose tick runs it every minute (fleet-state.service).
#
# A Playwright MCP session opens a headed browser on a profile under ~/.cache/ms-playwright/mcp-*, and
# it stays open after the session ends (a window per finished session, 2026-11-30, ar-6856). The tick
# closes, in order: every browser idle for AGENT_BROWSER_IDLE_MIN, then the least recently used ones
# beyond AGENT_BROWSER_CAP that have been idle AGENT_BROWSER_CAP_GRACE_MIN too. Idle is the newest write to the profile's history, cookies and session
# store, so a page the agent is still driving keeps its window. A task of over an hour on one page, with no
# navigation, reads as idle: the price of a signal that needs no compositor. Closing is SIGTERM to the browser's
# main process, which is what closing its window does: the MCP opens a new one on its next call.
# The compositor is not asked (a systemd unit has no Hyprland socket), so this runs anywhere /proc does.
# Only processes of this user whose profile is under the Playwright root match, so the human's own browser never does.

# shellcheck source=../../../lib/settings.sh
declare -F settings_get >/dev/null || . "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../lib/settings.sh"   # settings_get: session.AGENT_BROWSER_CAP, and fleet-sessions' session.FLEET_IDLE_* below
: "${AGENT_BROWSER_IDLE_MIN:=60}"   # provisional, 2026-11-30: the human's ask is 1h idle; revisit if a window closes mid-task
: "${AGENT_BROWSER_CAP:=$(settings_get session.AGENT_BROWSER_CAP)}"   # session.AGENT_BROWSER_CAP in the settings registry (the human's ask, 2026-11-30: at most 4 windows); the env wins
: "${AGENT_BROWSER_CAP_GRACE_MIN:=10}"   # provisional, 2026-11-30: the cap spares a browser used this recently, so a busy fleet loses no live one
: "${AGENT_BROWSER_ROOT:=${PLAYWRIGHT_BROWSERS_PATH:-$HOME/.cache/ms-playwright}}"
: "${AGENT_BROWSER_PROC:=/proc}"

# agent_browsers_list: "<last activity epoch> <pid> <profile dir>" for each agent browser's main process.
agent_browsers_list() {
  local d pid prev arg profile f act t
  for d in "$AGENT_BROWSER_PROC"/[0-9]*; do
    pid="${d##*/}"
    [ -O "$d" ] || continue
    profile="" prev=""
    while IFS= read -r -d '' arg; do
      case "$arg" in
        --type=*|-contentproc) profile=""; break ;;
        --user-data-dir=*) profile="${arg#--user-data-dir=}" ;;
        *) case "$prev" in -profile|--profile|--user-data-dir) profile="$arg" ;; esac ;;
      esac
      prev="$arg"
    done 2>/dev/null < "$d/cmdline"
    case "$profile" in "$AGENT_BROWSER_ROOT"/mcp-*) ;; *) continue ;; esac
    act=0
    for f in places.sqlite places.sqlite-wal cookies.sqlite-wal sessionstore-backups/recovery.jsonlz4 \
             History Cookies "Default/History" "Default/Cookies"; do
      t="$(stat -c %Y "$profile/$f" 2>/dev/null)" || continue
      [ "$t" -le "$act" ] || act="$t"
    done
    # no profile write yet: a browser just opened counts from its start
    [ "$act" != 0 ] || act="$(stat -c %Y "$d" 2>/dev/null)" || continue
    printf '%s %s %s\n' "$act" "$pid" "$profile"
  done
}

# agent_browsers_reap: one pass. Prints one line a browser closed, with the reason, on stderr.
agent_browsers_reap() {
  local now idle_s keep=0 act pid profile why
  now="$(date +%s)"; idle_s=$(( AGENT_BROWSER_IDLE_MIN * 60 ))
  # one browser a profile: a wrapper or helper on the same profile is not a second window
  while read -r act pid profile; do
    if [ $(( now - act )) -ge "$idle_s" ]; then why="idle $(( (now - act) / 60 ))m"
    elif [ "$keep" -ge "$AGENT_BROWSER_CAP" ] && [ $(( now - act )) -ge $(( AGENT_BROWSER_CAP_GRACE_MIN * 60 )) ]; then why="over the cap of $AGENT_BROWSER_CAP"
    else keep=$(( keep + 1 )); continue; fi
    echo "fleet-sessions: closed agent browser pid $pid (${profile##*/}): $why" >&2
    kill -TERM "$pid" 2>/dev/null || true
  done < <(agent_browsers_list | sort -rn | awk '{ k = $0; sub(/^[^ ]+ [^ ]+ /, "", k) } !seen[k]++')
}
