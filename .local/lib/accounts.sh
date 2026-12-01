# shellcheck shell=bash
# This file is SOURCED, never executed.
#
# accounts.sh - the one reader of the Claude accounts file (`<name> <config dir>` a line, `-` for the
# default ~/.claude), sourced by claude-acct, fleet-dispatch and agent-queue. The name an item's
# `account=` records is the file's name, and no tool calls another tool to learn it (shape-grow coupling).
#
#   accounts        "<name> US <dir>" lines (US = \037, never collapsed like a tab), dir empty = default, ~ expanded
#   name_of <dir>   the account's name in the file, or the dir itself (`default` for an empty dir the file lacks)
#   dir_of <name>   that account's config dir (empty for the default one); rc 1, said on stderr, for a name it lacks

ACCOUNTS_FILE="${CLAUDE_ACCT_CONFIG:-${XDG_CONFIG_HOME:-$HOME/.config}/claude-acct/accounts}"

accounts() {
    [[ -f "$ACCOUNTS_FILE" ]] || return 0
    local name dir
    while read -r name dir; do
        [[ -z "$name" || "$name" == \#* ]] && continue
        [[ "$dir" == "-" ]] && dir=""
        printf '%s\037%s\n' "$name" "${dir/#\~/$HOME}"
    done < "$ACCOUNTS_FILE"
}

name_of() {
    local name dir
    while IFS=$'\037' read -r name dir; do
        [[ "$dir" == "$1" ]] && { printf '%s' "$name"; return; }
    done < <(accounts)
    printf '%s' "${1:-default}"
}

dir_of() {
    local name dir
    while IFS=$'\037' read -r name dir; do
        [[ "$name" == "$1" ]] && { printf '%s\n' "$dir"; return 0; }
    done < <(accounts)
    echo "no account '$1' in $ACCOUNTS_FILE (have: $(accounts | cut -d$'\037' -f1 | paste -sd' '))" >&2
    return 1
}
