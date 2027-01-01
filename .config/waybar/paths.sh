# shellcheck shell=bash disable=SC2034 # each is read by the script that sources this
# Sourced, never executed. Where the bar's files live: the one definition modules.sh, pin.sh and
# control-menu share, so a path moves in one place.

CONF_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/waybar"
REGISTRY="$CONF_DIR/modules.registry"
# Line 1 is the pin's pid, written by `modules.sh pin-up`; the main bar reads the same file.
PIN_SHOWN="${XDG_RUNTIME_DIR:-/tmp}/waybar-pin.shown"
# Rust or bash: Bash: not agent system (desktop, installer, product or personal tool) | carried by: stays | system: none
