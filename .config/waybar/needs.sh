#!/usr/bin/env bash
# Waybar module: the Needs you chip (custom/needs), first in the status group. It lays out Home's
# Needs you card (`hub_core::cards::needs`, over `Home::waiting` and `Home::split`), the one count
# of what only the human can do, so the bar, the hub, agent-web and the phone cannot disagree.
# The card rides `hub phone --json`, which agent-mqtt-publish sends retained as
# agents/<host>/summary/overview from every host with `hub`; a host off the fleet lease counts from a
# state file that stopped, so the newest `as_of` (the fleet state's generated_epoch) wins.
# Bar: "!:N" coloured by the card's level (green 0, amber above). The hover: the count and its kind
# split, the oldest rows, and when and where it was counted. No card, or one older than RETAINED_STALE_SECS (retained.sh),
# reads "!:?" in amber, never a 0 (dashboards.md rule 6). Click opens the hub on Home.

set -u
here="$(dirname "$(realpath "${BASH_SOURCE[0]}")")"
# shellcheck source=pango.sh
. "$here/pango.sh"

# shellcheck source=retained.sh
. "$here/retained.sh"

unread() { emit "$(paint "$C_YEL" '!:?')" "<b>Needs you</b>  not read: $1" warn; exit 0; }
# The publisher sends hub phone --json from every host with hub; its as_of is the fleet state's
# generated_epoch, which fleet-state.timer writes every minute.
retained_newest overview '.needs != null' 'Needs you card' ||
  unread "$RETAINED_WHY (agent-mqtt-publish sends hub phone --json; is it or fleet-state.timer stopped?)"
best="$RETAINED" host="$RETAINED_HOST" as_of="$RETAINED_AS_OF"

# Joined on the unit separator: it is not IFS whitespace, so an empty split (count 0) keeps its place.
IFS=$'\x1f' read -r count level split error < <(jq -r '.doc.needs
  | [.big, .level, ([.parts[] | "\(.label) \(.value)"] | join(", ")), (.error // "")]
  | map(tostring | gsub("[\u001f\n]"; " ")) | join("\u001f")' <<< "$best")
case "$level" in ok) lv=0 ;; red) lv=2 ;; *) lv=1 ;; esac

tip="<b>Needs you</b>  $count waiting on you"
[ -n "$split" ] && tip+=$'\n'"$(pango_esc "$split")"
[ -n "$error" ] && tip+=$'\n'"$(paint "$C_YEL" "$(pango_esc "not all read: $error")")"
rows="$(jq -r '.doc.needs.lists[]? | select(.head == "Oldest") | .rows[] | "\(.text)\t\(.sub)"' <<< "$best")"
if [ -n "$rows" ]; then
  tip+=$'\n\n'"<b>Oldest</b>"
  while IFS=$'\t' read -r text sub; do
    tip+=$'\n'"$(pango_esc "$text")$([ -n "$sub" ] && printf '  %s' "$(paint "$C_DIM" "$(pango_esc "$sub")")")"
  done <<< "$rows"
fi
tip+=$'\n\n'"$(paint "$C_DIM" "counted $(date -d "@$as_of" +%H:%M) on $(pango_esc "$host"); click for the hub")"

emit "$(paint "${LEVEL_COLOUR[$lv]}" "!:$count")" "$tip" "${LEVEL_CLASS[$lv]}"
