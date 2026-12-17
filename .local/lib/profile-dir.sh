# shellcheck shell=bash disable=SC2034 # each is read by the script that sources this
# Sourced, never executed, by bash (profile-switch) and zsh (profile-apply, run by .zprofile).
# Where the startup profiles live: the one definition both tools read.

PROFILE_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/profile"
PROFILES_DIR="$PROFILE_DIR/profiles"
