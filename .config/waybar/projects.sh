#!/usr/bin/env bash
# Waybar module: the projects chip (custom/projects), every lab project's progress and the board.
# The bar is the icon, A: the agent board's rows and H: the human sheets' rows, every org summed
# (A: amber when the board grew over 7 days). The hover leads with one line per running sprint,
# then the projects in flight, each with its running work by category, one line naming the rest,
# then the Board: agent and human rows per org, the agent board's split and 7-day flow, and each
# project's agent rows with its 7-day net.
#
# It computes nothing: `hub projects --json` is hub-core's join (projects::gather), the same cards
# the hub Projects tab, agent-web and the phone read. The fleet lease holder's agent-mqtt-publish sends
# it retained as agents/<host>/summary/projects (every few minutes; a call here every minute cost
# about 9 CPU-s on each bar, ar-7707), and the newest `as_of` wins. Its `figures` are the Projects card's
# (in flight, the project count), which hub drops on a partial read, so those then read -. The
# board figures are the notes feed's `totals` as hub passes them: `board_open` (agent),
# `board_human`, `board_profiles` (both per org), `board_running`, `board_queued`,
# `board_waiting`, `board_epics` and `board_7d`; a project's rows are its `agent_tiers.board`.
# An unread feed reads A:? H:? in amber; no document, or one older than STALE_SECS, reads ? in amber.

set -u
here="$(dirname "$(realpath "${BASH_SOURCE[0]}")")"
# shellcheck source=pango.sh
. "$here/pango.sh"

# nf-fa-tasks, written as an escape so an editor cannot strip it.
ICON=$'\uf0ae'
title="<b>Projects</b>"

# The broker agent-mqtt-publish sends to, from the same env file it reads (needs.sh reads it the same way).
CONF="${AGENT_MQTT_CONF:-${XDG_CONFIG_HOME:-$HOME/.config}/agent-mqtt.env}"
# shellcheck disable=SC1090
[ -r "$CONF" ] && . "$CONF"
MQTT_HOST="${AGENT_MQTT_HOST:-}" MQTT_PORT="${AGENT_MQTT_PORT:-1883}"
# How long mosquitto_sub reads after connecting: the retained message arrives on connect (about 1s on the LAN).
MQTT_WAIT_SECS=2
# The publisher re-reads the document every PROJECTS_TTL (4 minutes) and keeps a cut-off read's last send
# 15 minutes, so a document past that is a stopped publisher or a hub that keeps failing.
STALE_SECS=900
NOW="${PROJECTS_NOW:-$(date +%s)}"

[ -n "$MQTT_HOST" ] || waybar_unknown "$ICON" "$title" "no broker: AGENT_MQTT_HOST is unset (~/.config/agent-mqtt.env)"
msgs="$(timeout $((MQTT_WAIT_SECS + 3)) mosquitto_sub -h "$MQTT_HOST" -p "$MQTT_PORT" \
  -t 'agents/+/summary/projects' --retained-only -W "$MQTT_WAIT_SECS" \
  -F '{"topic":"%t","doc":%p}' 2>/dev/null)"
# Each line parsed alone, so one host's unreadable payload does not hide another's document.
best="$(jq -Rcn '[inputs | fromjson? | select(type == "object" and (.doc.cards | type) == "array")]
  | max_by(.doc.as_of // 0) // empty' <<< "$msgs" 2>/dev/null)"
[ -n "$best" ] || waybar_unknown "$ICON" "$title" "no host sent agents/+/summary/projects (the lease holder's agent-mqtt-publish sends hub projects --json)"
age=$((NOW - $(jq -r '.doc.as_of // 0' <<< "$best")))
((age <= STALE_SECS)) || waybar_unknown "$ICON" "$title" "the newest document is $((age / 60))m old (from $(jq -r '.topic | split("/")[1]' <<< "$best")): agent-mqtt-publish stopped or hub projects fails"
raw="$(jq -c '.doc' <<< "$best")"

# The hover body: one row per project in flight (running or waiting), in hub's order, with its
# counts and, when it is due (on track, at risk, late), its state in its hue and its window; then one line of its
# running work by category, the system of each item's epic (hub's `running_areas`, `no epic`
# dim), the top AREAS and +N past them. A due project with nothing in flight keeps a row, so a
# late release never hides, window or not. The rest are one line of names, by stage. Names are escaped
# here, colours come from pango.sh.
AREAS=4
# The Pango helpers every jq program below starts with: escape, paint in a colour, pad right and left.
JQ_PANGO='
  def esc: gsub("&"; "&amp;") | gsub("<"; "&lt;") | gsub(">"; "&gt;");
  def paint($c): "<span color=\"\($c)\">\(.)</span>";
  def pad($n): . + (" " * ([$n - length, 0] | max));
  def lpad($n): (" " * ([$n - length, 0] | max)) + .;'
body="$(jq -r --arg g "$C_GRN" --arg y "$C_YEL" --arg r "$C_RED" --arg d "$C_DIM" --argjson top "$AREAS" "$JQ_PANGO"'
  def rank: {"prod": 0, "beta": 1, "alpha": 2, "dev": 3, "draft": 4}[.stage] // 5;
  # hub_core::projects::state, painted by its state_level; flow and parked have none.
  def hue: {"ok": $g, "warn": $y, "bad": $r}[.state_level // ""] // $d;
  # An unread queue states no card (hub_core::projects::build): a dash, not a blank.
  def st: if (.state // "") == "" then "-" else .state end;
  # A release state (hub_core::projects::state): late or at risk can come from the target day
  # with no window, so a row shows it whenever the card is due, not only with a window.
  def due: .window != null or (.state | IN("on track", "at risk", "late"));
  def run: if (.running | length) > 0 then "\(.running | length) running" else "" end;
  def wait: if .waiting > 0 then "\(.waiting) waiting" else "" end;
  # A count painted, then padded outside its span so a row ends without trailing spaces.
  def cell($c; $n): (if . == "" then "" else paint($c) end) + (" " * ([$n - length, 0] | max));
  def areas: (.running_areas // []) as $a
    | ($a | map(select(.area != "no epic"))) as $sys
    | [ ($sys[:$top][] | "\(.area | esc) \(.n)"),
        (($sys | length) - $top | select(. > 0) | "+\(.) more"),
        ($a[] | select(.area == "no epic") | "no epic \(.n)" | paint($d)) ] | join(", ");
  .cards as $all
  | [$all[] | select(.in_flight or due)] as $shown
  | ([$shown[].name | esc | length] | max // 0) as $w
  | ([$shown[] | run | length] | max // 0) as $rw
  | ([$shown[] | wait | length] | max // 0) as $ww
  | ($shown[] | ([(.name | esc | pad($w)),
        # A column no row fills (nothing waiting anywhere) is left out, not drawn as a gap.
        (if $rw > 0 then run | cell($g; $rw) else empty end),
        (if $ww > 0 then wait | cell($y; $ww) else empty end),
        (if due then (hue as $h | st | paint($h)) + " " + (.window_says | esc) else "" end)]
      | join("  ") | sub(" +$"; "")),
      (areas | select(. != "") | "  " + .)),
    ([$all[] | select((.in_flight or due) | not)] | sort_by([rank, .name]) | map(.name | esc)) as $rest
    | if ($rest | length) > 0
      then "Not running: " + ($rest[:4] | join(", ")) + (if ($rest | length) > 4 then ", +\(($rest | length) - 4)" else "" end)
      else empty end,
    (.errors[]? | "error: \(esc)" | paint($y))
' <<< "$raw")"

# Running sprints (a sprint lock holds the open window, hub's `sprint_says`): one line each, above
# the project rows. The bar shows one itself after S:, `S:v0.5.4 10/15` from its card's window
# (sprint_says implies the window), an at-risk or late one first and then amber, and +N past one
# (only #prio/focus projects run sprints, so one is the normal case).
sprints="$(jq -r --arg g "$C_GRN" --arg y "$C_YEL" --arg r "$C_RED" --arg d "$C_DIM" "$JQ_PANGO"'
  def st: if (.state // "") == "" then "-" else .state end;
  .cards[] | select(.sprint_says != null)
  | ({"ok": $g, "warn": $y, "bad": $r}[.state_level // ""] // $d) as $h
  | "\(.name | esc)  \(.sprint_says | esc)  <span color=\"\($h)\">\(st | esc)</span>"' <<< "$raw")"
read -r flying total errors agent human grew < <(jq -r '[(.figures.projects_in_flight // "-"), (.figures.projects_headline // "-"),
  (.errors | length), (.board_open // "-"), (.board_human // "-"), ((.board_7d.net // 0) > 0)] | @tsv' <<< "$raw")

# The Board block: agent and human rows, every org and then each one; the agent board's split
# and its 7-day flow in points (left out when no day-log record carries points); then one row per
# project with agent rows, the most first, with its 7-day net (`net7d_cell`), amber when it grew.
boardblock="$(jq -r --arg y "$C_YEL" "$JQ_PANGO"'
  def n: if . == null then "?" else tostring end;
  "<b>Board</b>  \(.board_open | n) agent, \(.board_human | n) human",
  (.board_profiles // []) as $o
  | ([$o[].profile | length] + [3] | max) as $w
  | if ($o | length) > 0 then "<tt>" + ([("  " + ("ORG" | pad($w)) + "  AGENT  HUMAN")]
      + [$o[] | "  " + (.profile | pad($w) | esc) + "  " + (.agent | tostring | lpad(5)) + "  " + (.human | tostring | lpad(5))]
      | join("\n")) + "</tt>"
    else empty end,
  "  agent: running \(.board_running | n), queued \(.board_queued | n), waiting \(.board_waiting | n); epics \(.board_epics | n)",
  (.board_7d | select(. != null)
    | "  7d: net \(.net | if . > 0 then "+\(.)" else tostring end) pts (\(.in) in, \(.done) done, \(.dropped) dropped)"),
  ([.cards[] | select((.agent_tiers.board // 0) > 0)] | sort_by(-.agent_tiers.board, .name)) as $b
  | ([$b[].name | length] + [7] | max) as $w
  | ([$b[].agent_tiers.board | tostring | length] + [5] | max) as $nw
  | ([$b[].net7d_cell // "-" | length] + [6] | max) as $cw
  | if ($b | length) > 0 then "<tt>" + ([("  " + ("PROJECT" | pad($w)) + "  " + ("AGENT" | lpad($nw)) + "  " + ("7D NET" | lpad($cw)))]
      + [$b[] | . as $c | (.net7d_cell // "-") as $n
        | "  " + (.name | pad($w) | esc) + "  " + (.agent_tiers.board | tostring | lpad($nw))
          + "  " + (" " * ($cw - ($n | length))) + ($n | if $c.growing then paint($y) else . end)] | join("\n")) + "</tt>"
    else empty end
' <<< "$raw")"
head="$title  $flying in flight, $total total"
# The agent board's rows (amber when it grew) and the human sheets' rows; unread reads ? in amber.
if [ "$agent" = - ] || [ "$human" = - ]; then
  counts="$(paint "$(label_colour)" A:)$(paint "$C_YEL" '?') $(paint "$(label_colour)" H:)$(paint "$C_YEL" '?')"
else
  a="$agent"
  [ "$grew" != true ] || a="$(paint "$C_YEL" "$a")"
  counts="$(paint "$(label_colour)" A:)$a $(paint "$(label_colour)" H:)$human"
fi
text="$ICON $counts"
if [ -n "$sprints" ]; then
  head+=$'\n\n'"<b>Sprint</b>"
  while IFS= read -r line; do head+=$'\n'"  $line"; done <<< "$sprints"
fi
class=ok
((errors == 0)) || class=warn
emit "$text" "$head"$'\n\n'"<tt>$body</tt>"$'\n\n'"$boardblock" "$class"
