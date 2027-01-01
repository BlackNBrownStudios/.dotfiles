#!/usr/bin/env bash
set -euo pipefail

err() {
    notify-send -u critical "Display mode" "$1" || true
    echo "display-mode: $1" >&2
}

mapfile -t MONITORS < <(hyprctl monitors all -j | jq -r '
    sort_by((.focused | not), .id) | .[].name
')

if (( ${#MONITORS[@]} == 0 )); then
    err "No monitors reported by hyprctl"
    exit 2
fi

PRIMARY="${MONITORS[0]}"
SECONDARY="${MONITORS[1]:-}"

# The picked mode, one line "<only|mirror> <keep> <other>": conf/monitors.lua turns it into
# rules on every config load, so this script only saves it and reloads.
STATE="${XDG_STATE_HOME:-$HOME/.local/state}/hypr/display-mode"

# save_mode <line>: replace the saved mode, or clear it with no argument, then reload.
save_mode() {
    mkdir -p "${STATE%/*}"
    if (( $# )); then
        printf '%s\n' "$1" >"$STATE.tmp"
        mv -f "$STATE.tmp" "$STATE"
    else
        rm -f "$STATE"
    fi
    hyprctl reload >/dev/null || { err "hyprctl reload failed; the mode applies at the next reload"; exit 2; }
}

apply() {
    local mode="$1"
    case "$mode" in
        mirror)
            [[ -z "$SECONDARY" ]] && { err "Mirror needs 2 displays"; exit 2; }
            save_mode "mirror $PRIMARY $SECONDARY"
            ;;
        extend)
            # Both screens is the config's own layout (the Sceptre left of the desk).
            [[ -z "$SECONDARY" ]] && { err "Extend needs 2 displays"; exit 2; }
            save_mode
            ;;
        primary-only)
            if [[ -n "$SECONDARY" ]]; then save_mode "only $PRIMARY $SECONDARY"; else save_mode; fi
            ;;
        secondary-only)
            [[ -z "$SECONDARY" ]] && { err "Secondary-only needs 2 displays"; exit 2; }
            save_mode "only $SECONDARY $PRIMARY"
            ;;
        *)
            err "Unknown mode: $mode"
            exit 2
            ;;
    esac
    notify-send "Display mode" "Applied: $mode"
}

if (( $# > 0 )); then
    apply "$1"
    exit 0
fi

# No arg → wofi picker. Build the menu based on connected count.
build_menu() {
    if [[ -n "$SECONDARY" ]]; then
        printf '%s\n' \
            "Mirror ($PRIMARY ↔ $SECONDARY)|mirror" \
            "Extend ($PRIMARY + $SECONDARY)|extend" \
            "$PRIMARY only|primary-only" \
            "$SECONDARY only|secondary-only"
    else
        printf '%s\n' "$PRIMARY only|primary-only"
    fi
}

choice="$(build_menu | wofi --dmenu --prompt 'Display mode' --width 420 --height 220 \
    | awk -F'|' 'NF==2 {print $2}')"

if [[ -z "$choice" ]]; then
    exit 1
fi

apply "$choice"
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
