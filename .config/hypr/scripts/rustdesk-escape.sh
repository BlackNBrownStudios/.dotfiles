#!/usr/bin/env bash
# rustdesk-escape.sh — one-way escape from the RustDesk remote session back to
# the last real local window.
#
# Why this exists: RustDesk keeps Wayland keyboard focus even when the pointer
# leaves its window (follow_mouse only re-focuses when the cursor lands ON another
# window, not on empty space / an empty monitor). This binds a single key that
# deterministically reclaims local keyboard focus. It is a NO-OP unless RustDesk
# is currently focused, so the same key can never pull you *into* the session.
set -euo pipefail

active_class=$(hyprctl activewindow -j | jq -r '.class // empty')
[ "${active_class,,}" = "rustdesk" ] || exit 0

# Most-recently-used non-RustDesk window. The class is "rustdesk" on Wayland, "Rustdesk" on XWayland.
target=$(hyprctl clients -j | jq -r '
  [ .[] | select((.class | ascii_downcase) != "rustdesk") ] | sort_by(.focusHistoryID) | .[0].address // empty')

if [ -n "$target" ]; then
  hyprctl dispatch "hl.dsp.focus({ window = \"address:$target\" })"
else
  # No other window anywhere — fall back to a known-empty home workspace.
  hyprctl dispatch 'hl.dsp.focus({ workspace = 1 })'
fi
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
