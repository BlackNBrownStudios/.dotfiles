#!/usr/bin/env bash
# Waybar module: the agents chip (custom/ai-agents), the one overview of live agent sessions.
# The bar is the robot, the fleet total and each non-zero part of it, "<robot> 31  ~12 !6 x4 <check>3 c4":
# ~ working (amber), ! waiting on the human and x stuck (yellow), the check mark ready to close (LANDED
# or DONE, green), c chat (the human's own idle conversations) and + any other bucket (dim; ? stays the unread mark). The parts
# are the Sessions card's, which split every live session with no overlap, so they always sum to the
# total; a part at 0 is not shown. The robot is the fleet's health: red when every fleet_sessions.prom is
# older than STATE_LATE_SECS, amber with a STALLED session, no session numbers or a stale file beside a
# fresh one (a former lease holder's leftover), green otherwise.
# The hover opens with one sentence, the same parts in words from the same figures, then any warning, then the Machines
# block (one line per machine: its sessions, a worker's free slots or else its tmux spaces, the count
# per model, the stuck ones), then a section per stage, worst first, each row ending in its model and
# a short host tag, filled to the bar channel's line cap (summary_bar.sh); a last line counts what was
# cut and points at the click (agent-panel, every session).
# The counts are hub-core's Sessions card figures (agent-web's `/widget.json?figures=true`: headline, working,
# need_you, stalled, ready_to_close, chat, other; every host, less the fleet's own), which summary/cards carries to
# Prometheus, live topics only, as health.sh reads its Health figures; this script counts no session.
# Rows and the Machines lines are `hub bar --json` (`.sessions`, `.hosts`) from the summary/bar topic,
# which carries the task and reason no label can; hub-core counts the Machines figures, not this script.
# A missing topic is one amber line and the counts still show; counts nobody publishes read ? in amber.
# fleet_sessions.prom is read for its age alone: the tick that writes the state the card counts.
# Prometheus unreadable reads ? in amber.
# Sources and states: .local/src/docs/fleet-states.md, the custom/ai-agents row.

set -u
here="$(dirname "$(realpath "${BASH_SOURCE[0]}")")"
# shellcheck source=../../.local/lib/prom.sh
. "${PROM_LIB:-$here/../../.local/lib/prom.sh}" 2>/dev/null || . "$HOME/.local/lib/prom.sh"
# shellcheck source=pango.sh
. "$here/pango.sh"
# shellcheck source=summary_bar.sh
. "$here/summary_bar.sh"

# nf-md-robot and a check mark, written as escapes so an editor cannot strip them.
ICON=$'\U000f06a9' READY=$'\u2713'
# fleet-state.timer ticks every minute; five missed ticks is a stopped timer, not a slow one.
STATE_LATE_SECS=300

now="${AGENTS_NOW:-$(date +%s)}"
title="<b>Sessions:</b>"
MTIME='node_textfile_mtime_seconds{file=~".*/fleet_sessions.prom"}'
q="$MTIME"' or ({__name__=~"mqtt_figures_sessions_(headline|working|need_you|stalled|ready_to_close|chat|other)", topic=~"agents_.+_summary_cards"} and on (topic) cc:agents_topic_live)'

if ! raw="$(prom_q "$q")"; then
  emit "$ICON $(paint "$C_YEL" '?')" "$title cannot read $PROM_URL" warn
  exit 0
fi

level=0 why=()
flag() { ((level < $1)) && level=$1; why+=("$(paint "${LEVEL_COLOUR[$1]}" "$2")"); }

# A host with no host label (a textfile dir the k3s node-exporter scrapes) is named by its instance.
fresh=0 stale=()
while IFS=$'\t' read -r host age; do
  [ -n "$host" ] || continue
  if ((age > STATE_LATE_SECS)); then stale+=("$host"$'\t'"$age"); else fresh=1; fi
done < <(jq -r --argjson now "$now" '[.data.result[]
    | select(.metric.__name__ == "node_textfile_mtime_seconds")
    | {h: (.metric.host // .metric.instance // "?"), a: ($now - (.value[1] | tonumber | floor))}]
  | group_by(.h)[] | [.[0].h, (map(.a) | min)] | @tsv' <<< "$raw")
# A stale file beside a fresh one is a leftover (amber); with no fresh one the tick stopped (red).
for s in "${stale[@]}"; do
  IFS=$'\t' read -r host age <<< "$s"
  flag $((fresh ? 1 : 2)) "fleet_sessions.prom on $host is $(prom_dur "$age") old; is fleet-state.timer running there, or is it a leftover to delete?"
done

# The Sessions card's figures as published, each - when no live topic sends it. Only the lease holder
# sends summary/cards; while a lease move leaves two topics live that disagree, a figure is !, since
# Prometheus does not say which is newer.
fig() {
  jq -r --arg l "$1" '[.data.result[] | select(.metric.__name__ == "mqtt_figures_sessions_" + $l)
      | .value[1] | tonumber | floor] | unique | if length > 1 then "!" else .[0] // "-" end' <<< "$raw"
}
total=$(fig headline) n_work=$(fig working) n_wait=$(fig need_you) n_stalled=$(fig stalled) n_ready=$(fig ready_to_close)
n_chat=$(fig chat) n_other=$(fig other)
figs_ok=1 in_progress=0
for v in "$total" "$n_work" "$n_wait" "$n_stalled" "$n_ready" "$n_chat" "$n_other"; do
  [[ "$v" =~ ^[0-9]+$ ]] || figs_ok=0
done
if ((figs_ok)); then
  # in progress is what an agent or the human still has to move: working, waiting and stalled
  in_progress=$((n_work + n_wait + n_stalled))
else
  total='?' n_work='?' n_wait='?' n_stalled='?' n_ready='?' n_chat='?' n_other='?'
fi

# No textfile on Prometheus at all is a missing feed, not an empty fleet.
if ! jq -e 'any(.data.result[]; .metric.__name__ == "node_textfile_mtime_seconds")' <<< "$raw" >/dev/null; then
  flag 1 "no fleet_sessions.prom on Prometheus: fleet-sessions tick writes it"
fi
((figs_ok)) || flag 1 "no published session counts (summary/cards), or two machines publish different ones"
# A stalled session is the robot's amber; the Stuck section says which and why.
((figs_ok)) && ((n_stalled > 0)) && ((level < 1)) && level=1

bar_caps
summary_read "$now" bar
# One line per part: figure, bar glyph, hover words, colour. The bar and the hover's first sentence
# both show each non-zero part, so the two read the same and add up to the total.
bar_parts='' tip_parts=''
if ((figs_ok)); then
  while IFS='|' read -r v glyph words colour; do
    ((v > 0)) || continue
    bar_parts+="  $(paint "$colour" "$glyph$v")"
    tip_parts+="${tip_parts:+, }$(paint "$colour" "$v $words")"
  done <<EOP
$n_work|~|working|$C_YEL
$n_wait|!|waiting on you|$C_YEL
$n_stalled|x|stuck|$C_YEL
$n_ready|$READY|ready to close|$C_GRN
$n_chat|c|chat|$C_DIM
$n_other|+|other|$C_DIM
EOP
  tip="$title $total = ${tip_parts:-none}."
else
  bar_parts="  $(paint "$C_YEL" '?')"
  tip="$title the counts are not published."
fi
# The rows below come from summary/bar, a separate send that can lag the figures by a pass.
[ -z "$BAR" ] || tip+=" Rows as of $(date -d "@$BAR_AT" +%H:%M)."
while IFS= read -r l; do why+=("$l"); done < <(bar_detail session)
for w in "${why[@]}"; do tip+=$'\n'"$w"; done

# The Machines block and the stage sections from summary/bar, in the lines the cap leaves: Machines
# first (a heading and one line per machine), then Waiting, Stuck, Working, each worst first as
# hub-core sorts them, then a line for what was cut and one for the rest.
if [ -n "$BAR" ]; then
  tip+="$(jq -r --argjson lines $((BAR_LINES - 1 - ${#why[@]})) --argjson width "$BAR_WIDTH" \
    --arg yel "$C_YEL" --arg sq "'" "$BAR_JQ"'
  [.sessions[] | . + {project: (.project | clean), task: (.task | clean),
      why: ((if .bucket == "WORKING" then .activity else .reason end) // "" | clean),
      on: (.runs_on // "-" | clean), at: (.host // "" | clean | split("-")[0] // "")}] as $s
  | [{name: "Waiting", b: "NEEDS", c: $yel}, {name: "Stuck", b: "STALLED", c: $yel}, {name: "Working", b: "WORKING", c: ""}] as $defs
  | ($defs | map(. as $sec | . + {rows: [$s[] | select(.bucket == $sec.b)]}) | map(select(.rows | length > 0))) as $secs
  | def counts: group_by(.bucket) | map("\(length) \(.[0].bucket | ascii_downcase)");
  ([$s[] | select(.done)] | counts) as $done
  | ([$s[] | select((.done | not) and (.bucket | IN($defs[].b) | not))] | counts) as $rest
  | ((if ($done | length) > 0 then ["Ready to close \($done | map(split(" ")[0] | tonumber) | add) (\($done | join(", ")))"] else [] end)
     + (if ($rest | length) > 0 then ["also \($rest | join(", "))"] else [] end) | join("; ")) as $tail
  | [.hosts // [] | .[] | {name: (.name | clean), live, stuck,
      where: (if .max_live != null and .free != null then "\(.free) of \(.max_live) slots free"
        else .spaces | map("\(.name | clean) \(.n)") | join(", ") end),
      on: (.models | map("\(.name | clean) \(.n)") | join("  ")),
      note: ((.note // "") | clean)}
      | . + {h: (if .note == "" then 1 else 2 end)}] as $hosts
  | ($lines - 2 * ($secs | length) - (if $tail == "" then 0 else 2 end) - 1) as $left
  | ([$hosts | foreach .[] as $x (0; . + $x.h)] | map(select(. <= $left - 2)) | length) as $hn
  | ($hosts | {shown: .[:$hn], cut: (length - $hn)}) as $mach
  | ($left - (if $hn > 0 then 2 + ($mach.shown | map(.h) | add) else 0 end)) as $room
  | (reduce $secs[] as $sec ({left: ([$room, 0] | max), out: []};
      ([($sec.rows | length), .left] | min) as $n
      | .out += [$sec + {shown: $sec.rows[:$n], cut: (($sec.rows | length) - $n)}] | .left -= $n)
    | .out) as $alloc
  | [$alloc[].shown[]] as $all
  | ([$all[].project | length] + [0] | max | [., 13] | min) as $pw
  | ([$all[].why | length] + [0] | max | [., 24] | min) as $rw
  | ([$all[].on | length] + [0] | max | [., 14] | min) as $mw
  | ([$all[].at | length] + [0] | max | [., 10] | min) as $hw
  | ([$width - 2 - $pw - 2 - 2 - $rw - 2 - 6 - 2 - $mw - (if $hw > 0 then 2 + $hw else 0 end), 12] | max) as $tw
  | def row: ("  " + (.project | fit($pw) | pad($pw)) + "  " + (.task | fit($tw) | pad($tw)) + "  "
      + (.why | fit($rw) | pad($rw)) + "  " + (.idle_min | mins | pad(6)) + "  " + (.on | fit($mw) | pad($mw))
      + "  " + (.at | fit($hw))) | sub(" +$"; "") | esc;
    ([$mach.shown[].name | length] + [0] | max | [., 20] | min) as $nw
  | ([$mach.shown[].where | length] + [0] | max | [., 24] | min) as $ww
  | ([$mach.shown[] | select(.stuck > 0) | "\(.stuck) stuck" | length + 2] + [0] | max) as $sw
  | ([$mach.shown[].on | length] + [0] | max | [., ([$width - 2 - $nw - 2 - 3 - 2 - $ww - 2 - $sw, 12] | max)] | min) as $ow
  | def mrow: . as $h | ("  " + (.name | fit($nw) | pad($nw)) + "  " + (.live | lpad(3)) + "  "
      + (.where | fit($ww) | pad($ww)) + "  " + (.on | fit($ow) | pad($ow))
      | if $h.stuck > 0 then esc + "  <span color=\($sq)\($yel)\($sq)>\($h.stuck) stuck</span>" else sub(" +$"; "") | esc end)
      + (if $h.note == "" then "" else "\n" + ("    " + ($h.note | fit([$width - 4, 12] | max)) | esc) end);
    (if $hn > 0 then ["", "<b>Machines</b>", "<tt>" + ($mach.shown | map(mrow) | join("\n")) + "</tt>"] else [] end)
    + [$alloc[] | "", "<b>" + (if .c == "" then .name else "<span color=\($sq)\(.c)\($sq)>\(.name)</span>" end) + "</b>  \(.rows | length)",
      (if (.shown | length) > 0 then "<tt>" + (.shown | map(row) | join("\n")) + "</tt>" else empty end)]
    + ((if $mach.cut > 0 then ["\($mach.cut) more machine\(if $mach.cut == 1 then "" else "s" end)"] else [] end)
      + [$alloc[] | select(.cut > 0) | "\(.cut) more \(.name | ascii_downcase)"] | if length > 0 then ["+" + join(", ") + ": click for every session (agent-panel)"] else [] end)
    + (if $tail == "" then [] else ["", $tail] end)
  | map("\n" + .) | join("")' <<< "$BAR")"
fi

text="$(paint "${LEVEL_COLOUR[$level]}" "$ICON") $total$bar_parts"
class="${LEVEL_CLASS[$level]}"
((level == 0 && in_progress == 0)) && class=inactive
emit "$text" "$tip" "$class"
