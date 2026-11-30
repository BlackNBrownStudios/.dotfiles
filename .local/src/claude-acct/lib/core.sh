# shellcheck shell=bash
# claude-acct lib/core.sh: Shared helpers: usage, the accounts list, each account's email, config dir, env and gateway.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

usage() {
    sed -n '3,/^$/s/^# \{0,1\}//p' "$0"
}

# accounts -> "name US dir" lines (US = \037, never collapsed like a tab), dir empty = default
accounts() {
    [[ -f "$CONF" ]] || return 0
    local name dir
    while read -r name dir; do
        [[ -z "$name" || "$name" == \#* ]] && continue
        [[ "$dir" == "-" ]] && dir=""
        printf '%s\037%s\n' "$name" "${dir/#\~/$HOME}"
    done < "$CONF"
}

# email_of <dir> -> the address that account is logged in as, empty if unknown
email_of() {
    local f="$HOME/.claude.json"
    [[ -n "$1" ]] && f="$1/.claude.json"
    jq -r '.oauthAccount.emailAddress // empty' "$f" 2>/dev/null
}

# norm_dir <dir> -> the account dir as accounts() spells it: empty for the main account
norm_dir() {
    local d="${1%/}"
    [[ "$d" == "$MAIN_DIR" ]] && d=""
    printf '%s' "$d"
}

# config_dir_of <pid> -> the CLAUDE_CONFIG_DIR that process runs under, empty = main
config_dir_of() {
    norm_dir "$(env_of "$1" CLAUDE_CONFIG_DIR)"
}

# gateway_of <pid> -> the ANTHROPIC_BASE_URL that process runs on (claude-lazer), empty = an account
gateway_of() {
    env_of "$1" ANTHROPIC_BASE_URL
}

# env_of <pid> <name> -> the first value of that variable in the process environment, read with
# builtins (live_of calls it for every running claude)
env_of() {
    local kv
    while IFS= read -r -d '' kv || [[ -n "$kv" ]]; do
        [[ "$kv" == "$2="* ]] && { printf '%s' "${kv#"$2="}"; return 0; }
    done 2>/dev/null < "$PROC/$1/environ"
    return 0
}
