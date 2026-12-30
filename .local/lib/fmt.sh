# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# fmt.sh - the one definition of the small text helpers every script kept re-typing.
#
#   now_iso [<date -d spec>]   the one timestamp format, now or at an offset ("+30 minutes")
#   now_utc [<date -d spec>]   the same in UTC with a Z, for a stamp compared as a string; now forks no date
#   JQ_EPOCH                   a jq `epoch` def that reads either stamp (or +HH:MM) back to epoch seconds
#   json_esc <text>            backslash and double quote escaped, for a JSON string built by hand
#   oneline <text>             the text on one physical line: each run of newlines, tabs or spaces as one space, trimmed
#   field <file> <key>         the first value of a flat `key: value` file (the text after "key: ")
#   uri_enc <text>             the text percent-encoded for one URL query value or path segment (jq @uri)
#
# A project is `agent-core project for-path`; a path to the registry is `agent-core project map-file`.

now_iso() { date -d "${1:-now}" +%Y-%m-%dT%H:%M:%S%z; }
now_utc() {
  if [ $# -eq 0 ]; then TZ=UTC0 printf '%(%Y-%m-%dT%H:%M:%SZ)T\n' -1
  else date -u -d "$1" +%Y-%m-%dT%H:%M:%SZ; fi
}

# JQ_EPOCH: a jq def, an ISO time with its offset (Z, +HH:MM, or now_iso's +HHMM; fractional seconds too)
# to epoch seconds. A time with no offset reads as UTC; null when its first 19 characters are not a date and
# time. jq's own date parsers ignore the offset. The `iso-time` row in fleet-states.md Owners fails a hand-built
# offset sum anywhere else.
# shellcheck disable=SC2034 # read by the scripts that source this file
JQ_EPOCH='def epoch: if . == null or . == "" then null else
    (.[0:19] + "Z" | fromdateiso8601? // null) as $u | if $u == null then null else
    $u - ((.[19:] | capture("(?<s>[+-])(?<h>[0-9]{2}):?(?<m>[0-9]{2})")
           | (if .s == "-" then -1 else 1 end) * ((.h | tonumber) * 3600 + (.m | tonumber) * 60)) // 0) end end;'

json_esc() { local v="${1//\\/\\\\}"; printf '%s' "${v//\"/\\\"}"; }
oneline() { printf '%s' "$1" | tr '\n\t' '  ' | sed -E 's/  +/ /g; s/^ +//; s/ +$//'; }
field() { sed -n "/^$2: /{s///p;q;}" "$1" 2>/dev/null; }
uri_enc() { jq -rn --arg s "$1" '$s|@uri'; }
# Rust or bash: Bash: glue, a sourced helper over outside programs, paths or conf text, with no store logic | carried by: stays | system: views
