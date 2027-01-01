#!/usr/bin/env bash
# fleet-pulse waybar module - one glyph for whole-fleet liveness.
#
# How many machines are up is the hub-core Health card's figure, read through hub-figure
# (health_machines_up of health_machines_total): the icon colour and the hover header are that
# count, never one of this script's own (docs/dashboards.md rule 2). When hub-figure cannot read
# it the header says `?` and nothing here counts instead.
#
# Gatus says which host is not up, for the dots and the hosts the hover names. It polls the
# gatus statuses API, looks at the "fleet" group (machines that push
# check-ins by curl -K ~/.config/fleet-pulse/curl.conf), and judges freshness HERE
# rather than trusting gatus: a host is healthy only if its last result is a
# success AND newer than $FLEET_STALE_AFTER seconds. That way a pusher that dies
# leaves a stale last-result and correctly shows amber.
#
# The roster is what makes that honest. Gatus only materializes an external-endpoint
# once it receives its FIRST push, so a machine that has never enrolled is absent
# from the API entirely - not stale, just missing. Counting the API's own rows would
# take the denominator from the same set as the numerator and render green while
# half the fleet was never heard from. The roster is the independent list of who
# SHOULD be reporting; absent from the API means amber.
#
#   green  = the Health card has every machine up: no chip unless a token draws a dot
#   amber  = the Health card has a machine not up, or its figure could not be read
#   red    = statuses API unreachable
#
# Emits waybar JSON {text, tooltip, class} with Pango-colored glyph (Catppuccin).

set -u
here="$(dirname "$(realpath "${BASH_SOURCE[0]}")")"

# The machines figures are the Health card's, and the fleet settings and roster are
# `hub-figure fleet_pulse`'s; a test points this at a stub.
FIGURE="${FLEET_PULSE_FIGURE:-$here/../../.local/bin/hub-figure}"

# The endpoint (machine-local, this repo is public: GATUS_BASE=https://fleet.your.lan in
# ~/.config/fleet-pulse/env), the stale window, and who is counted (ROSTER) and how the bar
# draws it (PULSE_DISPLAY), from $GATUS_BASE/roster, rendered from the home-config inventory.
# One read of the fleet crate's src/figure/pulse.rs, which keeps the defaults and the roster
# cache for both bars. It exits 1, roster empty, when no roster was ever fetched. Each read
# sets its name, empty at the end of the output, so a missing hub-figure reads as an
# unreachable API below.
{ IFS= read -r GATUS_BASE; IFS= read -r STALE_AFTER; IFS= read -r PULSE_ROSTER; IFS= read -r PULSE_DISPLAY; } \
    < <("$FIGURE" fleet_pulse 2>/dev/null)

# The tooltip always lists everyone. A healthy fleet is the icon alone; a token that
# is not up adds its labeled dot. Only the unhappy ones, because four dots cost 180px
# and pushed the clock off a 1920 screen. Ordered, space-separated tokens:
#   <name>=<label>    ONE machine (gp-mac=gp). A box that stops reporting goes red
#                     here instead of silently vanishing.
#   @<group>=<label>  a gatus group as a single dot: amber when some members are up,
#                     red only when NONE are (@k3s=k3s -> one dot for the pi cluster).
#   ~<name>=<label>   a machine off the roster (a phone): it never draws a dot, up or
#                     not. It still shows in the tooltip, and a name gatus has never
#                     heard of is still a `?`.
# A rostered host with no token draws no dot; the tooltip names it. The icon colour is
# the Health card's count, not this roster's. Groups with no token stay in the tooltip only.

# Written as a \U escape, not the raw glyph: the literal character has been
# silently stripped from this file once already (it was ICON="", which rendered
# an empty span and made the module invisible).
ICON=$'\U000F0430' # nf-md-pulse

# Bar theme (Jackie Brown) colors, not Catppuccin: the pale Catppuccin amber was
# invisible on the dark bar. These match the module background pills in style.css.
C_GRN="#a6e34a" # bright green
C_YEL="#ffcc2f" # bright gold - the amber that now actually shows
C_RED="#ef5734" # orange-red

emit() { # text_color class tooltip
    printf '{"text": "<span color=\x27%s\x27>%s</span>", "tooltip": "%s", "class": "%s"}\n' \
        "$1" "$ICON" "$3" "$2"
}

# Human-readable age from seconds.
fmt_age() {
    local s="$1"
    if ((s < 0)); then echo "?"; return; fi
    if ((s < 60)); then echo "${s}s"; return; fi
    if ((s < 3600)); then echo "$((s / 60))m"; return; fi
    echo "$((s / 3600))h$(((s % 3600) / 60))m"
}

json="$(curl -fsS -m 8 "${GATUS_BASE}/api/v1/endpoints/statuses" 2>/dev/null)" || json=""

if [[ -z "$json" ]]; then
    emit "$C_RED" "unreachable" "Fleet: status API unreachable"
    exit 0
fi

# name<TAB>success<TAB>timestamp for the LAST result of EVERY endpoint.
#
# No group filter: GATUS_BASE points at the machines-only instance, so the whole
# instance IS the fleet and groups (workplace/homelab/k3s/android/iot) are just
# presentation. The roster does the selecting - which also means this works
# uniformly for pushed hosts and polled ones, since both surface a `name` here.
rows="$(echo "$json" | jq -r '
    .[] | . as $e
    | (($e.results // []) | last) as $r
    | [$e.name, ($e.group // ""), (($r.success // false) | tostring), ($r.timestamp // "")] | @tsv
' 2>/dev/null)"

# With no roster ever fetched, fall back to whoever the API knows about. That cannot see a never-enrolled host, so the tooltip says as much rather
# than quietly reporting on a subset.
note=""
if [[ -n "$PULSE_ROSTER" ]]; then
    ROSTER="$PULSE_ROSTER"
else
    ROSTER="$(cut -f1 <<< "$rows" | tr '\n' ' ')"
    note="\\n  (no roster from ${GATUS_BASE}/roster: reporting hosts only)"
fi

if [[ -z "${ROSTER// /}" ]]; then
    emit "$C_YEL" "pending" "Fleet: no hosts reporting yet"
    exit 0
fi

now="$(date +%s)"

# rows are name<TAB>group<TAB>success<TAB>timestamp (last result per endpoint).
row_of()   { awk -F'\t' -v n="$1" '$1 == n { print; exit }' <<< "$rows"; }
members_of() { awk -F'\t' -v g="$1" '$2 == g { print $1 }' <<< "$rows"; }  # API hosts in a group

# name -> up | stale | down (down folds in missing / no-data: anything not fresh-ok).
classify() {
    local n="$1" row success ts age epoch
    row="$(row_of "$n")"
    [[ -z "$row" ]] && { echo down; return; }      # never reported
    success="$(cut -f3 <<< "$row")"
    ts="$(cut -f4 <<< "$row")"
    age=-1
    if [[ -n "$ts" ]]; then
        epoch="$(date -d "$ts" +%s 2>/dev/null || echo "")"
        [[ -n "$epoch" ]] && age=$((now - epoch))
    fi
    if [[ "$success" == "true" ]] && ((age >= 0 && age < STALE_AFTER)); then echo up
    elif [[ "$success" == "true" ]] && ((age >= 0)); then echo stale
    else echo down; fi
}

# name -> human status for the tooltip.
status_text() {
    local n="$1" row success ts age epoch
    row="$(row_of "$n")"
    [[ -z "$row" ]] && { echo "NEVER REPORTED"; return; }
    success="$(cut -f3 <<< "$row")"
    ts="$(cut -f4 <<< "$row")"
    age=-1
    if [[ -n "$ts" ]]; then
        epoch="$(date -d "$ts" +%s 2>/dev/null || echo "")"
        [[ -n "$epoch" ]] && age=$((now - epoch))
    fi
    if [[ "$success" == "true" ]] && ((age >= 0 && age < STALE_AFTER)); then echo "up ($(fmt_age "$age") ago)"
    elif ((age < 0)); then echo "no data"
    elif [[ "$success" != "true" ]]; then echo "DOWN ($(fmt_age "$age") ago)"
    else echo "STALE ($(fmt_age "$age") ago)"; fi
}

# not-up state -> pango-colored dot. Filled when reporting, hollow when not.
#
# `ghost` is NOT a fleet state, it is a CONFIG state: the token names a host or
# group that exists nowhere - not on the roster, not in the API. Rendering it as
# a red ○ like every other absence is what let a decommissioned machine sit on
# the bar indefinitely looking like an outage nobody had got round to fixing. A
# `?` reads as "this dot is lying to you", which is the actual situation.
dot() {
    case "$1" in
        stale)   printf "<span color='%s'>●</span>" "$C_YEL" ;;
        partial) printf "<span color='%s'>●</span>" "$C_YEL" ;;
        ghost)   printf "<span color='%s'>?</span>" "$C_YEL" ;;
        *)       printf "<span color='%s'>○</span>" "$C_RED" ;;
    esac
}
rank() { case "$1" in up) echo 1 ;; stale) echo 2 ;; *) echo 3 ;; esac; }
worst_of() {  # names... -> worst state (down > stale > up); empty -> down
    local best=0 st=down s rk
    for s in "$@"; do local c; c="$(classify "$s")"; rk="$(rank "$c")"; ((rk > best)) && { best=$rk; st=$c; }; done
    echo "$st"
}

# A GROUP is not one machine and must not be scored like one. worst_of() was doing
# exactly that: one member down painted the whole group red, so `k3s○` claimed the
# cluster was down when 8 of 9 nodes were fine and the ninth was a workstation
# somebody had switched off. Red then means "one or more of these is unhappy",
# which is not information - it is red almost always, so it stops being read.
#
#   every member up      -> green ●
#   some up, some not    -> amber ● (degraded: the tooltip says who)
#   NONE up              -> red ○   (the group really is gone)
#
# Red is reserved for the case that actually warrants walking to the rack.
group_state() {  # names... -> up | partial | down
    local any_up=0 any_down=0 s
    for s in "$@"; do
        if [[ "$(classify "$s")" == "up" ]]; then any_up=1; else any_down=1; fi
    done
    ((any_up)) || { echo down; return; }       # none up, or nothing rostered: no claim to make
    ((any_down)) && { echo partial; return; }
    echo up
}

# Roster membership set (the expected fleet), for filtering.
declare -A in_roster=()
for m in $ROSTER; do [[ -n "$m" ]] && in_roster[$m]=1; done

# Machines up of total, the Health card's (drives the module class + icon color), independent of
# what the bar chooses to display. A figure hub-figure cannot read is `?`: the icon goes amber with
# class `unknown`, never green, and nothing is counted in its place.
figure() { local v; v="$("$FIGURE" "$1" 2>/dev/null)"; [[ "$v" =~ ^[0-9]+$ ]] && echo "$v" || echo "?"; }
healthy="$(figure health_machines_up)"
total="$(figure health_machines_total)"
if [[ "$healthy" == "?" || "$total" == "?" ]]; then cls="unknown"; icon_col="$C_YEL"
elif ((healthy == total)); then cls="healthy"; icon_col="$C_GRN"
else cls="degraded"; icon_col="$C_YEL"; fi

# --- bar text: the pulse icon, then a dot per display token not up -----------
#
# Every token is checked for EXISTENCE before it is checked for health, because
# those two failures are visually identical otherwise (both were a red ○) and
# only one of them is about a machine. A ghost token is collected so the tooltip
# can name it - a `?` on the bar tells you something is wrong, the tooltip tells
# you which token to look at.
ghosts=()
text="$(printf "<span color='%s'>%s</span>" "$icon_col" "$ICON")"
transient=()
for tok in $PULSE_DISPLAY; do
    lbl="${tok#*=}"; key="${tok%%=*}"
    if [[ "$key" == "~"* ]]; then
        key="${key#"~"}"; transient+=("$key")
        if [[ -z "${in_roster[$key]:-}" && -z "$(row_of "$key")" ]]; then
            ghosts+=("~$key"); text="${text} ${lbl}$(dot ghost)"
        fi
        continue
    fi
    if [[ "$key" == @* ]]; then
        # collapse a group: worst of its API members that are also on the roster
        grp="${key#@}"
        mem=(); while IFS= read -r m; do [[ -n "${in_roster[$m]:-}" ]] && mem+=("$m"); done < <(members_of "$grp")
        if [[ -z "$(members_of "$grp")" ]]; then
            st=ghost; ghosts+=("$key")           # no such group anywhere in the API
        else
            st="$(group_state "${mem[@]}")"
        fi
    elif [[ -z "${in_roster[$key]:-}" && -z "$(row_of "$key")" ]]; then
        st=ghost; ghosts+=("$key")               # named by nothing: retired, or a typo
    else
        st="$(classify "$key")"
    fi
    [[ "$st" == up ]] || text="${text} ${lbl}$(dot "$st")"
done
# A fleet with nothing to say is no chip at all: custom/health already carries "all is well",
# so the pulse appears beside it only when a host is not up or a token is a ghost. Empty text
# is what hide-empty-text drops; the class and tooltip still go out for anything reading them.
[[ "$cls" == healthy && "$text" == "$(printf "<span color='%s'>%s</span>" "$C_GRN" "$ICON")" ]] && text=""

# --- tooltip: the Health card's count, then by gatus group the hosts that are not up ----
#
# A bold header with the Health card's machines up of total, coloured green when all are up, amber
# when some are, red when none are. Then one bold line per gatus group that has a host not up, and
# under it those hosts, each behind its bar dot; a group with every host up is not listed. Listing
# every host (24 rows of "up") buried the two that were down. A group carries no count of its own:
# the one machines count is the Health card's.
count_colour() { # up total -> colour
    if [[ "$1" == "?" || "$2" == "?" ]]; then echo "$C_YEL"
    elif (($1 == $2)); then echo "$C_GRN"; elif (($1 == 0)); then echo "$C_RED"; else echo "$C_YEL"; fi
}
host_line() { # name [suffix] -> "\n  <dot> name: STATUS"; only a transient host is listed while up
    local st d; st="$(classify "$1")"
    if [[ "$st" == up ]]; then d="<span color='$C_GRN'>●</span>"; else d="$(dot "$st")"; fi
    printf '\\n  %s %s%s: %s' "$d" "$1" "${2:-}" "$(status_text "$1")"
}
tooltip="<b>Fleet pulse</b>  <span color='$(count_colour "$healthy" "$total")'>${healthy} of ${total} up</span>"
while IFS= read -r g; do
    [[ -z "$g" ]] && continue
    section=""
    while IFS= read -r m; do
        [[ -n "${in_roster[$m]:-}" ]] || continue
        [[ "$(classify "$m")" == up ]] || section="${section}$(host_line "$m")"
    done < <(members_of "$g" | sort)
    [[ -n "$section" ]] && tooltip="${tooltip}\\n<b>${g}</b>${section}"
done < <(cut -f2 <<< "$rows" | sort -u)
# transient hosts are off the roster by design, so list them on their own, up or not
for m in "${transient[@]}"; do
    [[ -n "${in_roster[$m]:-}" || -z "$(row_of "$m")" ]] && continue
    tooltip="${tooltip}$(host_line "$m" " (only shown when online)")"
done
# rostered hosts the API has never materialized (no group to file them under)
for m in $ROSTER; do
    [[ -z "$m" ]] && continue
    [[ -z "$(row_of "$m")" ]] && tooltip="${tooltip}\\n  $(dot down) ${m}: NEVER REPORTED"
done
# Display tokens that name nothing. Last, and labelled as config rather than
# fleet, so it never reads as another machine being down.
if ((${#ghosts[@]})); then
    tooltip="${tooltip}\\n<b>Display tokens that name nothing</b>"
    for g in "${ghosts[@]}"; do tooltip="${tooltip}\\n  $(dot ghost) ${g}: not on the roster, unknown to gatus"; done
fi

printf '{"text": "%s", "tooltip": "%s", "class": "%s"}\n' "$text" "${tooltip}${note}" "$cls"
# Rust or bash: Bash: not agent system (a desktop bar module: it draws what our tools print and decides nothing) | carried by: stays | system: views
