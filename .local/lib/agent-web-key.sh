# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# agent-web-key.sh - how a script on this host opens agent-web's /widget.json, for
# agent-mqtt-publish (summary/cards, the push poke). hub-figure's Rust reads it the same way in
# fleet src/agent_web.rs; keep the two in step until agent-mqtt-publish is ported.
#
#   AGENT_WEB      this host's agent-web: $AGENT_WEB_URL, else http://127.0.0.1:8790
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

# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: views
