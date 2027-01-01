#!/usr/bin/env bash
# Waybar click on the machine mode chip: switch to the next mode, then say what changed in one
# popup (was, now, who set the one it replaced) with Undo, Infra and CI on it. Undo is
# `kblab setting mode undo`, which refuses once anything else has moved the mode; Infra and CI open the
# hub on those tabs, where the machines and runners the mode paces show. The popup is one per tag,
# so a second click replaces it, and the wait ends when it closes unanswered.

set -u
kb="$HOME/.local/bin/kblab"
desk="$HOME/.local/bin/desk"
# How long the popup stays up, in milliseconds.
TOAST_MS=10000
hub() { setsid -f kitty --class floating-term -e "$HOME/.local/bin/hub" --popup --tab "$1" >/dev/null 2>&1; }

was="$("$kb" setting mode --json 2>/dev/null)"
"$kb" setting mode next >/dev/null || exit 1
now="$("$kb" setting mode --json 2>/dev/null)" || exit 0
at="$(jq -r .undo_at <<< "$now")"

# bounded: a number or flag with a null or zero default
body="$(jq -rn --argjson was "${was:-null}" \
  '"was \($was.mode // "?"), set \(if $was.by == "hand" then "by hand" else "by the clock" end)"')"
act="$("$desk" notify show machine-mode -a "Machine mode" -t "$TOAST_MS" -w \
  -A undo=Undo -A infra=Infra -A ci=CI \
  "Machine mode: $(jq -r .mode <<< "$now")" "$body" 2>/dev/null)" || exit 0

case "$act" in
  undo) if ! err="$("$kb" setting mode undo "$at" 2>&1 >/dev/null)"; then
          "$desk" notify show machine-mode -a "Machine mode" -t "$TOAST_MS" "Undo refused" "${err#machine-mode: }" >/dev/null 2>&1
        fi ;;
  infra) hub 'infra machines' ;;
  ci) hub 'infra ci' ;;
esac
# Rust or bash: Bash: not agent system (a desktop bar module: it draws what our tools print and decides nothing) | carried by: stays | system: views
