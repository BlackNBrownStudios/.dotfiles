# shellcheck shell=bash
# This file is SOURCED, never executed. The one reader and writer of the settings layer: a setting's
# metadata (type, bounds, where its default lives) is a row of the registry, SETTINGS_REGISTRY
# (~/.config/agentctl/settings.json, private; a test's copy is tests/fixtures/settings/settings.json);
# its default is the conf line the registry names (pace.conf for the pace.* group) or the row's own
# `default`; an override lays over it from SETTINGS_OVERRIDES (~/.agent/settings/overrides, synced by
# store-sync). One override per line, key|value|from|until|by, times in epoch seconds: an empty until
# is the key's standing override, a set one a window. settings_get takes a window in force now, else
# the standing override, else the default, so a window that ends falls back by itself with no timer
# (a read-time expiry). The `settings` CLI sets and ends overrides; nothing else writes the file.
# Usage and troubleshooting: .local/src/docs/settings.md.
SETTINGS_REGISTRY="${SETTINGS_REGISTRY:-$HOME/.config/agentctl/settings.json}"
SETTINGS_OVERRIDES="${SETTINGS_OVERRIDES:-$HOME/.agent/settings/overrides}"
SETTINGS_HISTORY="${SETTINGS_HISTORY:-$(dirname "$SETTINGS_OVERRIDES")/history.jsonl}"
# a conf path in the registry is relative to this repo's root (settings promote cuts its PR from it)
SETTINGS_REPO="${SETTINGS_REPO:-$(readlink -f "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../..")}"
# a standing override older than this many days is stale: it has outlived the reason it was set, and
# is a second default beside the conf line until `settings promote` folds it in or `settings end` drops
# it. The one home of the number: `settings --json` carries it, so the hub reads it, never restates it.
SETTINGS_STALE_DAYS=14

# settings_now -> epoch seconds; SETTINGS_NOW is a test's clock
settings_now() { printf '%s' "${SETTINGS_NOW:-${EPOCHSECONDS:-$(date +%s)}}"; }

# The registry, read once per process at source time (a $(...) reader inherits it) and again only
# when SETTINGS_REGISTRY names another file. US separates the fields: read collapses runs of a
# whitespace IFS, so an empty field would shift the columns.
declare -gA _ST_TYPE=() _ST_MIN=() _ST_MAX=() _ST_VALUES=() _ST_CONF=() _ST_DEF=() _SC_PATH=() _SC_ENV=() _SC_DIR=() _SC_FILE=()
declare -ga _ST_KEYS=()
_ST_FROM="" _ST_DAYS=""

_settings_load() {
    local US=$'\x1f' tag a b c d e f out
    _ST_TYPE=() _ST_MIN=() _ST_MAX=() _ST_VALUES=() _ST_CONF=() _ST_DEF=() _SC_PATH=() _SC_ENV=() _SC_DIR=() _SC_FILE=() _ST_KEYS=()
    _ST_FROM="" _ST_DAYS=""
    out=$(jq -r '
        def s: if . == null then "" elif type == "array" then join(",") else tostring end;
        "@days\u001f\(.window_max_days | s)",
        (.confs // {} | to_entries[] | "@conf\u001f\(.key)\u001f\(.value.path | s)\u001f\(.value.env | s)\u001f\(.value.dir | s)\u001f\(.value.file | s)"),
        (.settings[] | [.key, .type, (.min | s), (.max | s), (.values | s), (.conf | s),
            (if has("default") then "=\(.default | s)" else "" end)] | join("\u001f"))
        ' "$SETTINGS_REGISTRY" 2>/dev/null) || return 1
    while IFS=$US read -r tag a b c d e f; do
        case "$tag" in
            @days) _ST_DAYS=$a ;;
            @conf) _SC_PATH[$a]=$b; _SC_ENV[$a]=$c; _SC_DIR[$a]=$d; _SC_FILE[$a]=$e ;;
            *) _ST_KEYS+=("$tag"); _ST_TYPE[$tag]=$a; _ST_MIN[$tag]=$b; _ST_MAX[$tag]=$c
               _ST_VALUES[$tag]=$d; _ST_CONF[$tag]=$e
               # a row with a default is set here only, so [[ -v ]] tells it from a conf key's
               [[ -z "$f" ]] || _ST_DEF[$tag]=${f#=} ;;
        esac
    done <<< "$out"
    _ST_FROM=$SETTINGS_REGISTRY
}

# _settings_ready -> exit 0 once the registry is read; 1, naming it, when it cannot be
_settings_ready() {
    [[ "$_ST_FROM" == "$SETTINGS_REGISTRY" && -n "$_ST_FROM" ]] && return 0
    _settings_load && return 0
    echo "${0##*/}: cannot read the settings registry $SETTINGS_REGISTRY" >&2
    return 1
}

_settings_ready 2>/dev/null || true

# settings_keys [GROUP] -> every registry key (of GROUP, the part before the first dot), in its order
settings_keys() {
    _settings_ready || return 1
    local k
    for k in "${_ST_KEYS[@]}"; do
        [[ -z "${1:-}" || "${k%%.*}" == "$1" ]] && printf '%s\n' "$k"
    done
    return 0
}

# settings_has KEY -> exit 0 when the registry has a row for KEY
settings_has() { [[ -n "${1:-}" ]] && _settings_ready 2>/dev/null && [[ -n "${_ST_TYPE[$1]+x}" ]]; }

# settings_window_max_days -> the longest window `settings set` takes, from the registry
settings_window_max_days() { _settings_ready && printf '%s' "$_ST_DAYS"; }

# settings_conf_file KEY -> the conf file that holds KEY's default (its registry conf's env names a
# test's copy); empty for a key whose default is its registry row. A conf with a `dir` is one file
# a key group-id: runner.<id>.<NAME> reads <NAME> from the conf's `file` for <id> in that dir (env
# names a test's dir), ~ meaning $HOME.
settings_conf_file() {
    settings_has "$1" || return 0
    local c=${_ST_CONF[$1]} env rest dir
    [[ -n "$c" ]] || return 0
    env=${_SC_ENV[$c]:-}
    if [[ -n "${_SC_DIR[$c]:-}" ]]; then
        rest=${1#*.}; dir=${_SC_DIR[$c]}
        [[ -n "$env" && -n "${!env:-}" ]] && dir=${!env}
        dir=${dir/#\~/$HOME}
        printf '%s/%s' "$dir" "${_SC_FILE[$c]//\{id\}/${rest%.*}}"
    elif [[ -n "$env" && -n "${!env:-}" ]]; then printf '%s' "${!env}"
    else printf '%s/%s' "$SETTINGS_REPO" "${_SC_PATH[$c]:-}"; fi
}

# settings_default KEY -> the default as written, unchecked: the conf line (the key after its group,
# or after its id for a conf with a dir; quotes dropped) or the registry row's own default; empty when
# there is none
settings_default() {
    settings_has "$1" || return 0
    if [[ -v _ST_DEF[$1] ]]; then printf '%s' "${_ST_DEF[$1]}"; return 0; fi
    local file name=${1#*.} c=${_ST_CONF[$1]}
    [[ -z "${_SC_DIR[$c]:-}" ]] || name=${1##*.}
    file=$(settings_conf_file "$1")
    [[ -n "$file" ]] && sed -n "/^$name=/{s///p;q;}" "$file" 2>/dev/null | tr -d "\"'"
    return 0
}

# settings_type_ok KEY VALUE -> exit 0 when VALUE reads as KEY's type: int, float, bool (true or
# false), enum (one of its values) or list (comma-separated, each of its values when it has them)
settings_type_ok() {
    settings_has "$1" || return 1
    local v=$2 item
    case "${_ST_TYPE[$1]}" in
        # no leading zero: bash arithmetic reads 08 as a bad octal and 010 as 8
        int) [[ "$v" =~ ^-?(0|[1-9][0-9]*)$ ]] ;;
        float) [[ "$v" =~ ^-?(0|[1-9][0-9]*)(\.[0-9]+)?$ ]] ;;
        bool) [[ "$v" == true || "$v" == false ]] ;;
        enum) [[ -n "$v" && ",${_ST_VALUES[$1]}," == *",$v,"* ]] ;;
        list)
            # an empty list is refused as every other type's empty value is: empty is what
            # settings_get prints when a value cannot be read
            [[ -n "$v" && "$v" != *'|'* && "$v" != *$'\n'* ]] || return 1
            [[ -n "${_ST_VALUES[$1]}" ]] || return 0
            local -a items
            IFS=, read -ra items <<< "$v"
            for item in "${items[@]}"; do [[ ",${_ST_VALUES[$1]}," == *",$item,"* ]] || return 1; done ;;
        *) return 1 ;;
    esac
}

# settings_type_words KEY -> what KEY's type takes, for a message
settings_type_words() {
    case "${_ST_TYPE[$1]:-}" in
        int) echo "a whole number" ;;
        float) echo "a number" ;;
        bool) echo "true or false" ;;
        enum) echo "one of ${_ST_VALUES[$1]//,/, }" ;;
        list) echo "a comma-separated list${_ST_VALUES[$1]:+ of ${_ST_VALUES[$1]//,/, }}" ;;
        *) echo "a value its registry row cannot type" ;;
    esac
}

# settings_check KEY VALUE -> exit 0 when VALUE is typed and inside KEY's bounds; else print why
# (for a set: the read path checks the type only, so a bound tightened later never stops a reader)
settings_check() {
    settings_has "$1" || { echo "'$1' is not a setting in $SETTINGS_REGISTRY (settings lists them)"; return 1; }
    settings_type_ok "$1" "$2" || { echo "$1 takes $(settings_type_words "$1"), not '$2'"; return 1; }
    local min=${_ST_MIN[$1]} max=${_ST_MAX[$1]}
    if [[ -n "$min" ]] && ! awk -v v="$2" -v m="$min" 'BEGIN {exit !(v + 0 >= m + 0)}'; then
        echo "$2 is under $1's min of $min (its row in $SETTINGS_REGISTRY)"; return 1
    fi
    if [[ -n "$max" ]] && ! awk -v v="$2" -v m="$max" 'BEGIN {exit !(v + 0 <= m + 0)}'; then
        echo "$2 is over $1's max of $max (its row in $SETTINGS_REGISTRY)"; return 1
    fi
}

# settings_row_ok KEY VALUE FROM UNTIL -> exit 0 when a row is well formed: a namespaced key, a value
# of its type (any non-empty value for a key the registry no longer has), an epoch from, and an until
# that is empty or an epoch
settings_row_ok() {
    [[ "$1" =~ ^[a-z][a-z0-9_-]*\.[A-Za-z0-9_.-]+$ && -n "$2" && "$3" =~ ^[0-9]+$ && "$4" =~ ^([0-9]+)?$ ]] || return 1
    settings_has "$1" || return 0
    settings_type_ok "$1" "$2"
}

# _settings_in_force KEY -> "<value>\t<source>" from the overrides file: source is `window <until>` for
# a window in force now, else `override` for the standing one; nothing when neither. Exit 1 on a
# malformed row of KEY, which settings_get turns into the stop a bad conf line is.
_settings_in_force() {
    local now k v f u by win="" std=""
    [[ -r "$SETTINGS_OVERRIDES" ]] || return 0
    now=$(settings_now)
    while IFS='|' read -r k v f u by || [[ -n "$k" ]]; do
        [[ "$k" == "$1" ]] || continue
        settings_row_ok "$k" "$v" "$f" "$u" || return 1
        if [[ -z "$u" ]]; then std="$v"$'\toverride'
        elif ((f <= now && now < u)); then win="$v"$'\twindow '"$u"
        fi
    done < "$SETTINGS_OVERRIDES"
    printf '%s' "${win:-$std}"
}

# settings_get KEY -> the value in force; empty and a line naming the file when it is not set or not
# of its type, which stops the caller: a missing value must not quietly become a default. The check
# is the same whichever source the value came from.
settings_get() {
    local v row src
    _settings_ready || return 0
    settings_has "$1" || { echo "${0##*/}: $1 is not a setting in $SETTINGS_REGISTRY" >&2; return 0; }
    if ! row=$(_settings_in_force "$1"); then
        echo "${0##*/}: a $1 row in $SETTINGS_OVERRIDES is not key|value|from|until|by of its type (settings end $1 drops it, or delete the line)" >&2
        return 0
    fi
    if [[ -n "$row" ]]; then v=${row%%$'\t'*}; src=$SETTINGS_OVERRIDES
    else
        v=$(settings_default "$1")
        if [[ -v _ST_DEF[$1] ]]; then src=$SETTINGS_REGISTRY; else src=$(settings_conf_file "$1"); fi
    fi
    if ! settings_type_ok "$1" "$v"; then
        echo "${0##*/}: $1 is not set to $(settings_type_words "$1") in $src" >&2
        return 0
    fi
    printf '%s' "$v"
}

# settings_require KEY -> the value in force, or exit 1 when settings_get could not read one (it says
# why on stderr and prints nothing): for a script with no default of its own to fall back on
settings_require() {
    local v
    v=$(settings_get "$1") && [[ -n "$v" ]] || { echo "${0##*/}: no readable value for $1" >&2; return 1; }
    printf '%s' "$v"
}

# settings_source KEY -> where settings_get's value comes from: `default` (its conf line or registry
# row), `override` (a standing override) or `window <until epoch>`; empty when a row of KEY is
# malformed or KEY is not a setting
settings_source() {
    local row
    settings_has "$1" || return 0
    row=$(_settings_in_force "$1") || return 0
    if [[ -z "$row" ]]; then echo default; else echo "${row#*$'\t'}"; fi
}

# settings_stale [NOW] -> one key|value|since|days line for each standing override older than
# SETTINGS_STALE_DAYS (days is whole days old), from the overrides file; nothing when none, or when the
# file is not there. A window is never stale: it ends by itself.
settings_stale() {
    [[ -r "$SETTINGS_OVERRIDES" ]] || return 0
    awk -F'|' -v now="${1:-$(settings_now)}" -v max="$SETTINGS_STALE_DAYS" '
        NF && $4 == "" && $3 ~ /^[0-9]+$/ && now - $3 > max * 86400 {
            printf "%s|%s|%s|%d\n", $1, $2, $3, (now - $3) / 86400
        }' "$SETTINGS_OVERRIDES"
}

# settings_override KEY -> the value of the override or window in force for KEY, nothing when it runs
# on its default; exit 1, naming the file, on a malformed row of KEY. For a reader that already holds
# the default (agentctl has sourced the runner's conf) and takes only a live layer over it.
settings_override() {
    settings_has "$1" || return 0
    local row
    row=$(_settings_in_force "$1") || {
        echo "${0##*/}: a $1 row in $SETTINGS_OVERRIDES is not key|value|from|until|by of its type (settings end $1 drops it)" >&2
        return 1
    }
    printf '%s' "${row%%$'\t'*}"
}

# settings_conf_enabled CONF -> CONF's ENABLED value, empty when it has no such line
settings_conf_enabled() { sed -n '/^ENABLED=/{s///p;q;}' "$1" 2>/dev/null | tr -d "\"' "; }

# settings_runner_enabled ID CONF -> yes, no or invalid: CONF's ENABLED line (yes when it has none)
# under a live override of runner.ID.ENABLED. The one reading of whether a runner is on, for a caller
# that is not agentctl's load_agent (fleet-bench, the unit's start check).
settings_runner_enabled() {
    local v o
    v=$(settings_conf_enabled "${2:-/dev/null}")
    o=$(settings_override "runner.$1.ENABLED" 2>/dev/null) || { printf invalid; return 0; }
    printf '%s' "${o:-${v:-yes}}"
}

# settings_live_rows [NOW] -> stdin's rows to stdout, less blank lines and windows ended by NOW
# (default settings_now): what `settings` lists and what settings_write keeps
settings_live_rows() { awk -F'|' -v now="${1:-$(settings_now)}" 'NF && !($4 ~ /^[0-9]+$/ && $4 + 0 <= now)'; }

# settings_write FILTER [ARG...] -> under the lock, FILTER reads the overrides file's rows on stdin and
# prints the new ones. Ended windows are dropped (a malformed row is kept, so it still stops its
# readers until `settings end` drops it), and the file is replaced whole (tmp + mv, as machine-mode's
# write_state does), so a reader never sees half a write. A FILTER that fails leaves the file as it
# was, and settings_write returns its failure.
settings_write() {
    mkdir -p "$(dirname "$SETTINGS_OVERRIDES")" || return 1
    (
        set -o pipefail
        flock -w 10 9 || { echo "${0##*/}: $SETTINGS_OVERRIDES.lock is held by another write" >&2; exit 1; }
        tmp=$(mktemp "$SETTINGS_OVERRIDES.XXXXXX") || exit 1
        trap 'rm -f "$tmp"' EXIT
        { [[ ! -r "$SETTINGS_OVERRIDES" ]] || cat "$SETTINGS_OVERRIDES"; } | "$@" \
            | settings_live_rows > "$tmp" || exit 1
        mv -f "$tmp" "$SETTINGS_OVERRIDES"
    ) 9>>"$SETTINGS_OVERRIDES.lock"
}

# settings_log OP KEY VALUE FROM UNTIL BY -> one line appended to SETTINGS_HISTORY, the record
# `settings history` reads: OP is set or end; an empty VALUE, FROM or UNTIL is null
settings_log() {
    mkdir -p "$(dirname "$SETTINGS_HISTORY")" || return 1
    jq -cn --argjson at "$(settings_now)" --arg op "$1" --arg key "$2" --arg value "$3" \
        --arg from "$4" --arg until "$5" --arg by "$6" '
        def n: if . == "" then null else tonumber end;
        {at: $at, op: $op, key: $key, value: (if $value == "" then null else $value end),
         from: ($from | n), until: ($until | n), by: $by}' >> "$SETTINGS_HISTORY"
}
