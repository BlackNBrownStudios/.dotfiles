# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# agent-web-key.sh - how a script on this host opens agent-web's /widget.json: the one definition
# agent-mqtt-publish (summary/cards, the push poke) and hub-figure (the card figures) share.
#
#   AGENT_WEB      this host's agent-web: $AGENT_WEB_URL, else http://127.0.0.1:8790
#   web_base       the fleet's agent-web, for a reader on any host: $AGENT_WEB_URL when set, else
#                  the fleet lease holder's (its unit runs only there: ExecCondition fleet-lease),
#                  this host's loopback when it holds the lease, another holder at its roster address
#                  (fleet-hosts.sh); rc 1 when no holder or address is known
#   web_key        rc 0 and the curl options that send agent-web's widget key as a bearer header,
#                  one a line, when the key file holds a key of token characters; rc 1 with none.
#                  curl reads the key from the file itself (--variable), so it is never in argv.

# shellcheck disable=SC2034 # read by the scripts that source this
AGENT_WEB="${AGENT_WEB_URL:-http://127.0.0.1:8790}"

web_key() {
    local f="${XDG_CONFIG_HOME:-$HOME/.config}/agent-web/widget.token" key
    key="$(cat "$f" 2>/dev/null)" || return 1
    # A key with anything but token characters (a newline inside it) would forge a second header.
    case "$key" in "" | *[!A-Za-z0-9_-]*) return 1 ;; esac
    command -v curl >/dev/null 2>&1 || return 1
    printf '%s\n' --variable "key@$f" --expand-header 'Authorization: Bearer {{key:trim}}'
}

web_base() {
    [ -n "${AGENT_WEB_URL:-}" ] && { printf '%s\n' "$AGENT_WEB_URL"; return 0; }
    local h addr
    fleet-lease held >/dev/null 2>&1 && { printf '%s\n' "$AGENT_WEB"; return 0; }
    h="$(fleet-lease holder 2>/dev/null)" && [ -n "$h" ] || return 1
    # shellcheck source=fleet-hosts.sh
    . "$(dirname "${BASH_SOURCE[0]}")/fleet-hosts.sh" || return 1
    addr="$(fleet_host "$h" | jq -r '.dest // empty | sub("^.*@"; "")')" && [ -n "$addr" ] || return 1
    printf 'http://%s:8790\n' "$addr"
}
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: views
