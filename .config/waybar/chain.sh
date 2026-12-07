#!/usr/bin/env bash
# Waybar module: one stage of the work chain, custom/chain-<state> (plan jsut-vectorized-crown P3).
# They sit after the heart, Needs and Projects, in flow.json order, each its flow.json chip icon:
#   <mail> 1.4k | <list> 49 | <robot> 27 x2 | CI r:7 q:3 | <check> 10 (the board is on Projects, CI is ci_runners.sh)
# It lays out one node of `hub bar --json` .chain (hub-core chain.rs), which the fleet lease
# holder's agent-mqtt-publish sends retained as agents/<host>/summary/bar, and counts nothing
# (dashboards.md rule 8): the count, its sub-count, its tone, why and the dropdown rows are hub-core's.
# Bar: the node's chip word in the label colour and its count, amber past its age bound, red when
# stopped or unread, plain otherwise; a count over 999 is shortened (1.4k), and a sub-count of
# stuck runs shows as xN. A count hub-core could not read is `-`, never 0. No document, or one
# older than LATE_SECS, reads `?` in amber with why (rule 6).
# Hover: the stage and its count, why when not ok, the node's summary lines (the Running node's one
# line per machine, from hub-core's `.hosts` figures), the node's rows (worst first, at most 8, then
# +N more) with its list as a column table under hub-core's head, and what hub-core could not read.
#
# Usage: chain.sh <state>    a flow.json state id with a chip (inbox queued running done). The
#                          bar has no review chip: a PR is its session's (the sessions PR column), and
#                          the CI place is custom/ci, the runner view (ci_runners.sh).
#
# Env: AGENT_MQTT_HOST/AGENT_MQTT_PORT (else ~/.config/agent-mqtt.env), AGENT_FLOW_FILE (the chip
# word when no document came), CHAIN_CACHE, CHAIN_NOW, COMMS_CHANNELS.

set -u
here="$(dirname "$(realpath "${BASH_SOURCE[0]}")")"
# shellcheck source=pango.sh
. "$here/pango.sh"

key="${1:?usage: chain.sh <state>}"
now="${CHAIN_NOW:-$EPOCHSECONDS}"

# The publisher resends the document every minute with a new as_of, so five missed runs is a
# stopped publisher, not a slow one.
LATE_SECS=300
# How long mosquitto_sub listens at most once subscribed; --retained-only ends it sooner. Retained
# copies arrive with the subscribe, so 1s reads them all (2.0s a read from the workstation, 1.0s of it the connect, 2026-11-21).
WAIT_SECS=1
# The chain chips tick together: the first takes the broker read under the lock and the rest take its
# copy while it is this young, so a tick is one read, not one per chip.
SHARE_SECS=10
# A chip waits this long for another chip's read before it reads on its own.
LOCK_SECS=5
CACHE="${CHAIN_CACHE:-${XDG_RUNTIME_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}}/waybar-chain.$UID}"

# The hover's caps: the comms-lint bar channel's max_lines and max_line (comms-standard rule 12),
# the shipped numbers when channels.toml cannot be read.
LINES='' WIDTH=''
while IFS='=' read -r k v; do
  case "${k// /}" in
    max_lines) v="${v%%#*}"; LINES="${v//[!0-9]/}" ;;
    max_line) v="${v%%#*}"; WIDTH="${v//[!0-9]/}" ;;
  esac
done < <(sed -n '/^\[channel\.bar\]/,/^\[/{/^max_line/p}' \
  "${COMMS_CHANNELS:-$here/../comms-lint/channels.toml}" 2>/dev/null)
LINES="${LINES:-45}" WIDTH="${WIDTH:-120}"

# broker_read: "ok <as_of>" then the newest retained summary/bar document, or "no <why>". Only the
# lease holder sends it, but a former holder switched off keeps its retained copy, so the newest
# as_of wins. mosquitto_sub exits 27 when -W ends, and 1 when it cannot connect.
broker_read() {
  local conf="${AGENT_MQTT_CONF:-${XDG_CONFIG_HOME:-$HOME/.config}/agent-mqtt.env}" host port raw rc best
  host="${AGENT_MQTT_HOST:-$(sed -n 's/^AGENT_MQTT_HOST=//p' "$conf" 2>/dev/null)}"
  port="${AGENT_MQTT_PORT:-$(sed -n 's/^AGENT_MQTT_PORT=//p' "$conf" 2>/dev/null)}"
  [ -n "$host" ] || { echo "no no broker: set AGENT_MQTT_HOST in $conf"; return; }
  command -v mosquitto_sub >/dev/null 2>&1 || { echo "no mosquitto_sub is not installed"; return; }
  raw="$(timeout $((WAIT_SECS + 3)) mosquitto_sub -h "$host" -p "${port:-1883}" -v \
    -t 'agents/+/summary/bar' --retained-only -W "$WAIT_SECS" 2>/dev/null)"
  rc=$?
  if [ -z "$raw" ] && ((rc != 0 && rc != 27)); then echo "no cannot reach the broker $host:${port:-1883}"; return; fi
  best="$(jq -rnR '[inputs | capture("^agents/[^/ ]+/summary/bar (?<m>.*)$")? | .m | fromjson? | objects
    | select(.as_of | type == "number")] | max_by(.as_of) // empty | "ok \(.as_of | floor)", tojson' <<< "$raw")"
  printf '%s\n' "${best:-no no summary/bar on $host}"
}

# The shared copy: a young one is read as it is (mv replaces it whole); an old one is re-read under
# the lock, so the chips that start with this one wait for its read and take it.
fresh() { ((EPOCHSECONDS - $(stat -c %Y "$CACHE" 2>/dev/null || echo 0) <= SHARE_SECS)); }
if ! fresh; then
  exec 9>"$CACHE.lock"
  flock -w "$LOCK_SECS" 9 || true
  fresh || { broker_read > "$CACHE.tmp.$$"; mv -f "$CACHE.tmp.$$" "$CACHE"; }
  exec 9>&-
fi
{ read -r status at; IFS= read -rd '' doc; } < "$CACHE"

# The chip word with no document: the registry's, else the state id.
word() {
  local w
  w="$(jq -r --arg k "$key" '.states[]? | select(.id == $k) | .chip // empty' \
    "${AGENT_FLOW_FILE:-$HOME/.config/agentctl/flow.json}" 2>/dev/null)"
  printf '%s' "${w:-$key}"
}
# not_read <why>: the chip as `<word> ?` in amber, the hover why (pango.sh waybar_unknown exits 0).
not_read() {
  local w
  w="$(pango_esc "$(word)")"
  waybar_unknown "$w" "<b>$w</b>  not read:" "$1"
}
# On a failed read the line after the status is the why.
[ "${status:-}" = ok ] || not_read "${at:-cannot read the shared copy $CACHE}"
((now - at > LATE_SECS)) && not_read "summary/bar is $(((now - at) / 60))m old: is agent-mqtt-publish running on the lease holder?"

# The node and what is around it, a line each on the unit separator (it is not IFS whitespace, so
# an empty field keeps its place): node, sum, row, err.
JQ='
def clean: tostring | gsub("[\n\t\u001f]"; " ") | gsub("[^ -~]"; "?");
def fit($n): if length > $n then .[:([$n - 3, 0] | max)] + "..." else . end;
def esc: gsub("&"; "&amp;") | gsub("<"; "&lt;") | gsub(">"; "&gt;");
(.chain.nodes // [] | map(select(.key == $k)) | first) as $n
| (if $n then
    (["node", $n.chip, $n.label, ($n.count // ""), ($n.sub // ""), $n.tone, ($n.why // "" | clean | fit($w - 1)),
      ($n.more // 0 | tostring)] | join("\u001f")),
    ($n.summary // [] | .[] | "sum\u001f" + (clean | fit($w - 2) | esc)),
    # The list rows hub-core sent as cells line up in columns under its head (one tab block); the
    # lead and the Rail lines stay prose. The last column takes what the width leaves.
    ($n.table // [] | map(map(clean))) as $t
    | ($n.head // [] | map(clean)) as $h
    | ($n.table_at // 0) as $at
    | ([$h] + $t) as $all
    | ([range(0; ($h | length))] | map(. as $i | [$all[] | .[$i] // "" | length] | max)) as $cw
    | def line: . as $r | [range(0; ($r | length)) as $i | $r[$i] | if $i < ($r | length) - 1 then . + (" " * ($cw[$i] - length)) else . end] | join("  ") | fit($w - 2) | esc;
    (range(0; ($n.rows | length)) as $i
      | if ($t | length) > 0 and $i == $at then
          "tab\u001f" + ($h | line | "<b>" + . + "</b>"), ($t[] | "tab\u001f" + line)
        elif ($t | length) > 0 and $i > $at and $i < $at + ($t | length) then empty
        else $n.rows[$i] | "row\u001f" + (clean | fit($w - 2) | esc) end)
  else empty end),
  ((.chain.error // empty), .errors[]? | "err\u001f" + (clean | fit($w - 14)))'
node='' sums=() rows=() errs=()
while IFS=$'\x1f' read -r kind a b c d e f g; do
  case "$kind" in
    node) node=1 chip="$a" label="$b" count="$c" sub="$d" tone="$e" why="$f" more="$g" ;;
    sum) sums+=("$a") ;;
    row) rows+=("$a") ;;
    tab) rows+=($'\x02'"$a") ;;
    err) errs+=("$a") ;;
  esac
# bounded: a number (epoch seconds, count or limit), not a collection
done < <(jq -r --arg k "$key" --argjson w "$WIDTH" "$JQ" <<< "$doc")
[ -n "$node" ] || not_read "summary/bar has no $key node in .chain${errs[0]:+: ${errs[0]}}"

case "$tone" in warn) lv=1 ;; bad) lv=2 ;; *) lv=0 ;; esac
# The count as drawn: - when unread, 1.4k past 999 (a shorter number, not a new one).
count="${count:--}" n="$count"
if [[ "$n" =~ ^[0-9]+$ ]]; then
  if ((n > 9999)); then n="$((n / 1000))k"; elif ((n > 999)); then n="$((n / 1000)).$((n % 1000 / 100))k"; fi
fi
[[ "$sub" =~ ^([0-9]+)\ stuck$ ]] && n+=" x${BASH_REMATCH[1]}"
shown="$(pango_esc "$n")"
((lv > 0)) && shown="$(paint "${LEVEL_COLOUR[$lv]}" "$shown")"
text="$(paint "$(label_colour)" "$(pango_esc "$chip")") $shown"

tip="<b>$(pango_esc "${label^}")</b>  $(pango_esc "$count")${sub:+, $(pango_esc "$sub")}"
((lv > 0)) && [ -n "$why" ] && tip+=$'\n'"$(paint "${LEVEL_COLOUR[$lv]}" "$(pango_esc "${why^}.")")"
# The summary and the rows, as many as the channel's line cap leaves: the hover is the head's lines,
# a blank and the summary lines, a blank, the rows, +N more (both kinds cut) and the errors. A stale document never
# gets here (not_read above), so no as-of line.
nl="${tip//[!$'\n']/}"
room=$((LINES - (${#nl} + 1) - 1 - 1 - ${#errs[@]}))
shown_sums=()
((room > 1)) && shown_sums=("${sums[@]:0:room-1}")
if ((${#shown_sums[@]} > 0)); then
  tip+=$'\n'
  for l in "${shown_sums[@]}"; do tip+=$'\n'"$l"; done
  nl="${tip//[!$'\n']/}"
  room=$((LINES - (${#nl} + 1) - 1 - 1 - ${#errs[@]}))
fi
((room < 0)) && room=0
nrows=${#rows[@]}
((nrows > 0)) && tip+=$'\n'
# A table row (marked \x02) opens a <tt> block that the next prose row or the end closes.
intt=0
for r in "${rows[@]:0:room}"; do
  if [[ "$r" == $'\x02'* ]]; then
    ((intt)) || tip+=$'\n'"<tt>"
    ((intt)) && tip+=$'\n'
    tip+="${r#$'\x02'}" intt=1
  else
    ((intt)) && tip+="</tt>" intt=0
    tip+=$'\n'"$r"
  fi
done
((intt)) && tip+="</tt>"
# A summary line the cap cut is counted with the rows it cut, so a short hover never looks whole.
more=$((${more:-0} + (nrows > room ? nrows - room : 0) + ${#sums[@]} - ${#shown_sums[@]}))
((more > 0)) && tip+=$'\n'"+$more more"
# hub's read errors already say `not read: ...` (reading.rs); one that does not gets the prefix.
for e in "${errs[@]}"; do
  [[ "$e" == "not read: "* ]] || e="not read: $e"
  tip+=$'\n'"$(paint "$C_YEL" "$(pango_esc "${e^}")")"
done

emit "$text" "$tip" "${LEVEL_CLASS[$lv]}"
