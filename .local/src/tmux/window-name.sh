# shellcheck shell=bash
#
# Who names a tmux window. Two entry points:
#   _tmux_rename_window   sourced by ~/.zshrc and run as a precmd hook, so the name follows a
#                         checkout, not just a cd. Written to the bash/zsh common subset.
#   window-name.sh <window id>   Prefix+c: open a window right after that one.
#
# @auto_name is the last name a window got automatically. A window whose name differs was named
# by hand: the hook leaves it alone, and Prefix+c numbers the next window from it (x, x-2, x-3).
# Renaming a window back to its @auto_name hands it back to the hook.

# Name this shell's tmux window after its git branch, else its dir.
_tmux_rename_window() {
    [[ -n "$TMUX" ]] || return
    # A window tmx declared (hub.conf's hub:board) keeps its declared name, as does one named by hand.
    [[ -n "$(tmux display-message -p -t "$TMUX_PANE" \
        '#{?@tmx_window,keep,#{?@auto_name,#{?#{==:#{window_name},#{@auto_name}},,keep},}}' 2>/dev/null)" ]] && return
    local name
    if git rev-parse --is-inside-work-tree &>/dev/null; then
        name=$(git rev-parse --abbrev-ref HEAD 2>/dev/null)
    else
        name=${PWD##*/}
    fi
    # -t: THIS shell's window. Without it tmux renames the session's active window, so a
    # background shell's prompt renamed whatever window you were looking at.
    tmux rename-window -t "$TMUX_PANE" "$name" \; set-option -wF -t "$TMUX_PANE" @auto_name '#{window_name}'
}

# Open a window after <window id>; when that one was named by hand, take its name with the first
# free number. @name_base keeps the name a numbered window came from, so x-2 leads to x-3 and a
# name that ends in a number of its own (ar-12) leads to ar-12-2.
_tmux_new_window_after() {
    local win=$1 name auto base dir names n=2
    name=$(tmux display-message -p -t "$win" '#{window_name}') || return
    auto=$(tmux display-message -p -t "$win" '#{@auto_name}')
    base=$(tmux display-message -p -t "$win" '#{@name_base}')
    dir=$(tmux display-message -p -t "$win" '#{session_path}')
    # One tmux command list, so the new shell's first prompt cannot run between the steps.
    set -- new-window -a -t "$win" -c "$dir" \; set-option -wF @auto_name '#{window_name}'
    if [[ "$name" != "$auto" ]]; then
        [[ -n "$base" && "$name" == "$base"-* ]] || base=$name
        names=$(tmux list-windows -t "$win" -F '#{window_name}')
        while grep -qxF -- "$base-$n" <<<"$names"; do n=$((n + 1)); done
        # rename-window expands formats, so a # in the name is doubled.
        set -- "$@" \; set-option -w @name_base "$base" \; rename-window "${base//\#/##}-$n"
    fi
    tmux "$@"
}

# Run, not sourced (zsh has no BASH_SOURCE, so the .zshrc source stops here).
if [[ "${BASH_SOURCE[0]:-}" == "$0" ]]; then
    _tmux_new_window_after "$1"
fi
