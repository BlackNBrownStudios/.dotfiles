#!/usr/bin/env bash
# Waybar module: the projects chip (custom/projects), every lab project's progress and the board.
# The bar is the icon, then `N:4 P:40 S:14 H:20 x2`: the agent rows next, planned (behind other agent work) and
# scheduled, every org summed, then H, the one number about the human (Home's Needs you count: what they have to do,
# not the rows that holds up), with `xN` for stuck rows only when there are any. The human chose these letters: H went once (#7773), and came back beside a
# second Needs you chip (#7853); it is one number now, so never drop it or add another. Rows of an off or draft project are not drawn. The hover leads with Needs you and its kind split, then the Board:
# those groups with why rows wait and which start next by date, then how many are worked on now, then the human's own
# rows, because the dropdown shows about 25 lines before it scrolls. Then one line per running sprint, the projects in flight, each with
# its running work by category, one line naming the rest, and last the open rows: agent and human per
# org, the 7-day flow, and each project's with its 7-day net.
#
# It computes nothing: `hub projects --json` is hub-core's join (projects::gather), the same cards
# the hub Projects tab, agent-web and the phone read. The fleet lease holder's agent-mqtt-publish sends
# it retained as agents/<host>/summary/projects (every few minutes; a call here every minute cost
# about 9 CPU-s on each bar, ar-7707), and the newest `as_of` wins. Its `figures` are the Projects card's
# (in flight, the project count), which hub drops on a partial read, so those then read -. The
# board counts are `board` (agent_core::board_count::BoardCount, the notes feed's `totals.board`): dispatch
# sorts the rows, and every surface prints this one count. The other board figures are the feed's
# `totals` as hub passes them: `board_human`, `board_profiles` (both per org), `board_epics` and
# `board_7d`; a project's rows are its `agent_tiers.board`.
# An unread figure reads ? in amber: the groups when dispatch's record is unread or old (`board.why`
# says which) beside a total that still shows, and the total too from an unread feed. No document, or one older than
# RETAINED_STALE_SECS (retained.sh), reads ? in amber.

set -u
here="$(dirname "$(realpath "${BASH_SOURCE[0]}")")"
# shellcheck source=pango.sh
. "$here/pango.sh"

# nf-fa-tasks, written as an escape so an editor cannot strip it.
ICON=$'\uf0ae'
title="<b>Projects</b>"

# shellcheck source=retained.sh
. "$here/retained.sh"
# H and its hover lines: the Needs you card (`hub_core::cards::needs`) as sent, in its level's colour. It rides
# `hub phone --json`, sent retained as agents/<host>/summary/overview. No card or a stale one reads ?, never 0.
needs_level=warn needs_class=warn
if retained_newest overview '.needs != null' 'Needs you card'; then
  # Joined on the unit separator: it is not IFS whitespace, so an empty split (count 0) keeps its place.
  IFS=$'\x1f' read -r needs needs_level split unread < <(jq -r '
    # A hub_core display::Shown as its uncut words; a plain string (an older host) as it is.
    def words: if type == "object" then (.full // .text) else . end;
    .doc.needs
    | [(.big | words), .level, ([.parts[] | "\(.label | words) \(.value | words)"] | join(", ")), (.error | words // "")]
    | map(tostring | gsub("[\u001f\n]"; " ")) | join("\u001f")' <<< "$RETAINED")
  needsblock="<b>Needs you</b>  $needs to do${split:+$'\n'"$(pango_esc "$split")"}"
  if [ -n "$unread" ]; then
    needsblock+=$'\n'"$(paint "$C_YEL" "$(pango_esc "not all read: $unread")")"
  else
    needs_class=ok
  fi
  needsblock+=$'\n'"$(paint "$C_DIM" "counted $(date -d "@$RETAINED_AS_OF" +%H:%M) on $(pango_esc "$RETAINED_HOST"); middle click for the list")"
else
  needs='?' needsblock="<b>Needs you</b>  not read: $(pango_esc "$RETAINED_WHY")"
fi
case "$needs_level" in ok) lv=0 ;; red) lv=2 ;; *) lv=1 ;; esac
human="$(paint "$(label_colour)" H:)$(paint "${LEVEL_COLOUR[$lv]}" "$needs")"

# An unread projects document costs the board counts, never H.
if ! retained_newest projects '.cards | type == "array"' 'projects document'; then
  emit "$(paint "$C_YEL" "$ICON ?") $human" "$needsblock"$'\n\n'"$title"$'\n'"$(pango_esc "$RETAINED_WHY (the lease holder's agent-mqtt-publish sends hub projects --json; is it stopped, or does hub projects fail there?)")" warn
  exit 0
fi
raw="$(jq -c '.doc' <<< "$RETAINED")"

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
# bounded: a numeric setting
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
    (.errors[]? | (if type == "object" then (.full // .text) else . end) | "error: \(esc)" | paint($y))
' <<< "$raw")"

# Running sprints (a sprint lock holds the open window, hub's `sprint_says`): one line each, above
# the project rows. The bar shows none.
sprints="$(jq -r --arg g "$C_GRN" --arg y "$C_YEL" --arg r "$C_RED" --arg d "$C_DIM" "$JQ_PANGO"'
  def st: if (.state // "") == "" then "-" else .state end;
  .cards[] | select(.sprint_says != null)
  | ({"ok": $g, "warn": $y, "bad": $r}[.state_level // ""] // $d) as $h
  | "\(.name | esc)  \(.sprint_says | esc)  <span color=\"\($h)\">\(st | esc)</span>"' <<< "$raw")"
read -r flying total errors next planned scheduled stuck < <(jq -r '[(.figures.projects_in_flight // "-"), (.figures.projects_lab_projects // "-"),
  (.errors | length), (.board.sorted | .next // "-", .planned // "-", .scheduled // "-", .stuck // 0)] | @tsv' <<< "$raw")

# The Board block: the agent rows nobody has started (what the OPEN columns add up to), then the groups that add
# up to them, with the dated rows that start soonest, why the others wait, then the rows worked on now, which are not open. What waits on the human is counted once, in the Needs you block. The human's own rows and the epics are outside that total, so they come after it.
boardblock="$(jq -r --arg y "$C_YEL" "$JQ_PANGO"'
  def n: if . == null then "?" else tostring end;
  def cut($n): if length > $n then .[:$n - 3] + "..." else . end;
  def line($name; $v): "  " + ($name | pad(16)) + ($v | n | lpad(4));
  "<b>Board</b>  \(.board.open | n) open agent rows",
  (.board.sorted as $s
    | def sub($n; $says): "    " + ($n | tostring | lpad(4)) + "  " + ($says | esc);
      def why($g): $s.reasons // [] | .[] | select(.group == $g) | sub(.n; .says);
    "<tt>" + ([
      line("next"; $s.next),
      (select(($s.unsorted // 0) > 0) | line("unsorted"; $s.unsorted)),
      line("planned"; $s.planned),
      why("planned"),
      (($s.ends_on_you // 0) | select(. > 0) | sub(.; "planned and stuck rows end at something that waits on you")),
      line("scheduled"; $s.scheduled),
      ($s.dates // [] | .[] | "    " + (.at | esc) + "  " + (.id | esc) + "  " + (.title | cut(44) | esc)),
      (select(($s.stuck // 0) > 0) | (line("stuck"; $s.stuck) | paint($y)), why("stuck"))] | join("\n")) + "</tt>"),
  "Worked on now: \(.board.sorted.started | n)",
  "Your own rows: \(.board_human | n), epics: \(.board_epics | n)",
  (.board | select(. != null and .sorted == null) | "  " + (.why // "dispatch has not sorted the rows" | esc | paint($y)))
' <<< "$raw")"

# The open rows: each org's agent and human rows; the board's 7-day flow in points, amber when it grew
# (left out when no day-log record carries points); then one row per project with open agent rows, the
# most first, with its 7-day net (`net7d_cell`), amber when it grew.
openrows="$(jq -r --arg y "$C_YEL" "$JQ_PANGO"'
  (.board_profiles // []) as $o
  | ([$o[].profile | length] + [3] | max) as $w
  | if ($o | length) > 0 then "<tt>" + ([("  " + ("ORG" | pad($w)) + "  " + ("OPEN" | lpad(5)) + "  HUMAN")]
      + [$o[] | "  " + (.profile | pad($w) | esc) + "  " + (.agent | tostring | lpad(5)) + "  " + (.human | tostring | lpad(5))]
      | join("\n")) + "</tt>"
    else empty end,
  (.board_7d | select(. != null)
    | "  7d: net \(.net | if . > 0 then "+\(.)" | paint($y) else tostring end) pts (\(.in) in, \(.done) done, \(.dropped) dropped)"),
  ([.cards[] | select((.agent_tiers.board // 0) > 0)] | sort_by(-.agent_tiers.board, .name)) as $b
  | ([$b[].name | length] + [7] | max) as $w
  | ([$b[].agent_tiers.board | tostring | length] + [5] | max) as $nw
  | ([$b[].net7d_cell // "-" | length] + [6] | max) as $cw
  | if ($b | length) > 0 then "<tt>" + ([("  " + ("PROJECT" | pad($w)) + "  " + ("OPEN" | lpad($nw)) + "  " + ("7D NET" | lpad($cw)))]
      + [$b[] | . as $c | (.net7d_cell // "-") as $n
        | "  " + (.name | pad($w) | esc) + "  " + (.agent_tiers.board | tostring | lpad($nw))
          + "  " + (" " * ($cw - ($n | length))) + ($n | if $c.growing then paint($y) else . end)] | join("\n")) + "</tt>"
    else empty end
' <<< "$raw")"
head="$title  $flying in flight, $total total"
# One letter per group of rows not started, then H. Each reads ? in amber when dispatch has not sorted the rows.
counts=""
for pair in "N:$next" "P:$planned" "S:$scheduled"; do
  n="${pair#?:}"
  [ "$n" != - ] || n="$(paint "$C_YEL" '?')"
  counts+="${counts:+ }$(paint "$(label_colour)" "${pair:0:2}")$n"
done
counts+=" $human"
# A stuck row is a fault to repair, so it has a place on the bar only while there is one.
((stuck == 0)) || counts+=" $(paint "$C_YEL" "x$stuck")"
text="$ICON $counts"
if [ -n "$sprints" ]; then
  head+=$'\n\n'"<b>Sprint</b>"
  while IFS= read -r line; do head+=$'\n'"  $line"; done <<< "$sprints"
fi
class="$needs_class"
((errors == 0)) || class=warn
emit "$text" "$needsblock"$'\n\n'"$boardblock"$'\n\n'"$head"$'\n\n'"<tt>$body</tt>${openrows:+$'\n\n<b>Open rows</b>\n'"$openrows"}" "$class"
# Rust or bash: Bash: not agent system (a desktop bar module: it draws what our tools print and decides nothing) | carried by: stays | system: views
