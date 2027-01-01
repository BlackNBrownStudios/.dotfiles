#!/usr/bin/env bash
# Waybar module: is the fleet on (custom/fleet-switch), first in the status group. It lays out `.fleet`
# of `hub bar --json` (hub-core fleet_switch.rs, from the holds, `kblab hold list`), which the lease holder sends
# retained as agents/<host>/summary/bar, and works out nothing itself (dashboards.md rule 8).
# Bar: ON in green; PAUSED in blue, with `until HH:MM` when it ends by itself; PARTLY in blue when only
# part of the fleet is held; `?` in amber when the holds or the document could not be read, never ON.
# Hover: each hold with who set it, since when, when it ends and why, then what still runs.
# Env: retained.sh's (AGENT_MQTT_HOST, CHAIN_CACHE, CHAIN_NOW).

set -u
here="$(dirname "$(realpath "${BASH_SOURCE[0]}")")"
# shellcheck source=pango.sh
. "$here/pango.sh"
# shellcheck source=retained.sh
. "$here/retained.sh"

# nf-fa-power_off and nf-fa-pause, written as escapes so an editor cannot strip them.
ICON_ON=$'\uf011' ICON_HELD=$'\uf04c'
title="<b>Fleet</b>"
now="${CHAIN_NOW:-$EPOCHSECONDS}"

# when_at <epoch>: HH:MM today, else with its day.
when_at() {
  if [ "$(date -d "@$1" +%F)" = "$(date -d "@$now" +%F)" ]; then date -d "@$1" +%H:%M; else date -d "@$1" '+%a %d %b %H:%M'; fi
}

retained_bar || waybar_unknown "$ICON_ON" "$title  not read:" "$RETAINED_WHY"

# Joined on the unit separator: it is not IFS whitespace, so an empty field keeps its place.
IFS=$'\x1f' read -r state until runs error < <(jq -r '.fleet // {}
  | [.state // "", .until // "", (.runs // [] | join(", ")), .error // ""]
  | map(tostring | gsub("[\u001f\n]"; " ")) | join("\u001f")' <<< "$BAR_DOC")

# hold_lines <held|paced>: a line per hold, each led by a newline.
hold_lines() {
  local holds='' resource by since ends why
  while IFS=$'\x1f' read -r resource by since ends why; do
    holds+=$'\n'"<b>$(pango_esc "$resource")</b> held by $(pango_esc "${by:-nobody named}")"
    [ -z "$since" ] || holds+=" since $(when_at "$since")"
    if [ -n "$ends" ]; then holds+=", ends $(when_at "$ends")"; else holds+=", until released"; fi
    [ -z "$why" ] || holds+=": $(pango_esc "$why")"
  # bounded: at most the four resources hub-core names
  done < <(jq -r --arg k "$1" '.fleet[$k][]? | [.resource, .by, .since // "", .until // "", .why // ""]
    | map(tostring | gsub("[\u001f\n]"; " ")) | join("\u001f")' <<< "$BAR_DOC")
  printf '%s' "$holds"
}
holds="$(hold_lines held)" paced="$(hold_lines paced)"
paced="${paced:+$'\n\n'The fleet holds back by itself:$paced}"
still="${runs:+$'\n\n'Still on: $(pango_esc "$runs")}"

case "$state" in
  on) emit "$(paint "$C_GRN" "$ICON_ON ON")" "$title  on${paced:-$'\n'Nothing is held}${paced:+$still}" ok ;;
  paused)
    end="${until:+ until $(when_at "$until")}"
    emit "$(paint "$C_PAUSED" "$ICON_HELD PAUSED$end")" "$title  paused on purpose${end:-, until released}"$'\n'"$holds$paced$still" held ;;
  partly) emit "$(paint "$C_PAUSED" "$ICON_HELD PARTLY")" "$title  partly held"$'\n'"$holds$paced$still" held ;;
  *) waybar_unknown "$ICON_ON" "$title  not read:" "${error:-summary/bar has no fleet state yet: the lease holder runs an older hub}" ;;
esac
# Rust or bash: Bash: not agent system (a desktop bar module: it draws what our tools print and decides nothing) | carried by: stays | system: views
