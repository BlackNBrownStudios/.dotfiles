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
# The runner confs, one <name>.conf each: the one spelling of their dir, AGENTCTL_CONF_DIR for a test or a second roster.
AGENTCTL_CONF_DIR="${AGENTCTL_CONF_DIR:-$HOME/.config/agentctl/agents}"
# shellcheck source=agent-store.sh
declare -F store_dir >/dev/null || . "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/agent-store.sh"
# settings_paths -> SETTINGS_OVERRIDES, SETTINGS_HISTORY and SETTINGS_HOOK_REPORT set, or 2, naming why,
# when the store registry cannot say where they live. Tried quietly at load, as _settings_ready is, and
# again loudly by each reader and writer: a sourcer that touches no override (skill-drift --lint, from
# a checkout of the tool alone with no registry beside it) still loads.
settings_paths() {
    local d
    [[ -n "${SETTINGS_OVERRIDES-}" ]] || { d=$(store_dir settings --write) || return 2; SETTINGS_OVERRIDES=$d/overrides; }
    local dir=${SETTINGS_OVERRIDES%/*}
    [[ $SETTINGS_OVERRIDES == */* ]] || dir=.
    SETTINGS_HISTORY="${SETTINGS_HISTORY:-$dir/history.jsonl}"
    SETTINGS_HOOK_REPORT="${SETTINGS_HOOK_REPORT:-$dir/hook-report.jsonl}"
}
settings_paths 2>/dev/null || true
# a conf path in the registry is relative to this repo's root, which also holds the registry's fixture (settings promote changes both)
_as_real "${BASH_SOURCE[0]}"
SETTINGS_REPO="${SETTINGS_REPO:-${_AS_REAL%/*/*/*}}"
# a standing override older than this many days is stale: it has outlived the reason it was set, and
# is a second default beside the conf line until `settings promote` folds it in or `settings end` drops
# it. The one home of the number: `settings --json` carries it, so the hub reads it, never restates it.
SETTINGS_STALE_DAYS=14

# settings_now -> epoch seconds; SETTINGS_NOW is a test's clock
settings_now() { printf '%s' "${SETTINGS_NOW:-${EPOCHSECONDS:-$(date +%s)}}"; }

# The registry, read once per process at source time (a $(...) reader inherits it) and again only
# when SETTINGS_REGISTRY names another file. US separates the fields: read collapses runs of a
# whitespace IFS, so an empty field would shift the columns.
declare -gA _ST_TYPE=() _ST_MIN=() _ST_MAX=() _ST_VALUES=() _ST_CONF=() _ST_DEF=() _ST_WHO=() _ST_RULE=() _ST_REASON=() _ST_FILE=() _SC_PATH=() _SC_ENV=() _SC_DIR=() _SC_FILE=() _SC_FORM=() _SC_PREFIX=() _ST_PATH=()
declare -ga _ST_KEYS=() _ST_PENDING=()
_ST_FROM="" _ST_DAYS=""

_settings_load() {
    local US=$'\x1f' tag a b c d e f g h i j k out
    _ST_TYPE=() _ST_MIN=() _ST_MAX=() _ST_VALUES=() _ST_CONF=() _ST_DEF=() _ST_WHO=() _ST_RULE=() _ST_REASON=() _ST_FILE=() _SC_PATH=() _SC_ENV=() _SC_DIR=() _SC_FILE=() _SC_FORM=() _SC_PREFIX=() _ST_PATH=() _ST_KEYS=() _ST_PENDING=()
    _ST_FROM="" _ST_DAYS=""
    out=$(jq -r '
        def s: if . == null then "" elif type == "array" then join(",") else tostring end;
        "@days\u001f\(.window_max_days | s)",
        (.confs // {} | to_entries[] | "@conf\u001f\(.key)\u001f\(.value.path | s)\u001f\(.value.env | s)\u001f\(.value.dir | s)\u001f\(.value.file | s)\u001f\(if .value.json then "json" elif .value.yaml then "yaml" elif .value.opts then "opts" else "" end)\u001f\(.value.prefix | s)"),
        ((.pending // [])[] | "@pending\u001f\(.)"),
        (.settings[] | [.key, .type, (.min | s), (.max | s), (.values | s), (.conf | s),
            (if has("default") then "=\(.default | s)" else "" end), (.path | s),
            (.who | s), (.rule | s), (.file | s), (.reason | s)] | join("\u001f"))
        ' "$SETTINGS_REGISTRY" 2>/dev/null) || return 1
    while IFS=$US read -r tag a b c d e f g h i j k; do
        case "$tag" in
            @days) _ST_DAYS=$a ;;
            @pending) _ST_PENDING+=("$a") ;;
            @conf) _SC_PATH[$a]=$b; _SC_ENV[$a]=$c; _SC_DIR[$a]=$d; _SC_FILE[$a]=$e
                   [[ -z "$f" ]] || _SC_FORM[$a]=$f
                   _SC_PREFIX[$a]=$g ;;
            *) _ST_KEYS+=("$tag"); _ST_TYPE[$tag]=$a; _ST_MIN[$tag]=$b; _ST_MAX[$tag]=$c
               _ST_VALUES[$tag]=$d; _ST_CONF[$tag]=$e
               _ST_WHO[$tag]=$h; _ST_RULE[$tag]=$i; _ST_FILE[$tag]=$j; _ST_REASON[$tag]=$k
               # a row with a default is set here only, so [[ -v ]] tells it from a conf key's
               [[ -z "$f" ]] || _ST_DEF[$tag]=${f#=}
               [[ -z "$g" ]] || _ST_PATH[$tag]=$g ;;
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

# A sourcer that reads a setting in a few verbs only (agent-queue) sets _SETTINGS_LAZY first: the registry
# is 120 KB and costs about 50 ms to read, and every reader calls _settings_ready itself.
[[ -n ${_SETTINGS_LAZY-} ]] || _settings_ready 2>/dev/null || true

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

# settings_locked KEY -> exit 0 when KEY's row is a locked one: a safety switch the registry shows with
# its reason and file, which no one sets; it changes only by a PR to that file
settings_locked() { settings_has "$1" && [[ "${_ST_TYPE[$1]}" == locked ]]; }

# settings_who_human KEY -> exit 0 when KEY's row is who: human (settings_refusal's rule)
settings_who_human() { settings_has "$1" && [[ "${_ST_WHO[$1]}" == human ]]; }

# settings_locked_words KEY -> why KEY cannot be set, for a message
settings_locked_words() {
    echo "$1 is locked: ${_ST_REASON[$1]:-its row gives no reason} It changes only by a PR to ${_ST_FILE[$1]:-its file} (rule ${_ST_RULE[$1]:-none})"
}

# The env a session's harness sets in its shell, one place for every CLI: Claude Code, Codex, Gemini,
# opencode, and a dispatched queue item. Any one of them set makes this run an agent session's.
SETTINGS_AGENT_ENV="CLAUDE_CODE_SESSION_ID CLAUDECODE CODEX_THREAD_ID GEMINI_CLI OPENCODE AGENT_QUEUE_ITEM"

# settings_agent_session -> NAME=value of the first SETTINGS_AGENT_ENV variable set in this run, exit 1
# when none is (a hand run, or a unit's)
settings_agent_session() {
    local v
    for v in $SETTINGS_AGENT_ENV; do
        [[ -n "${!v:-}" ]] && { printf '%s=%s' "$v" "${!v}"; return 0; }
    done
    return 1
}

# settings_refusal KEY ACTOR -> exit 0 when ACTOR (settings' actor: agent-web or hand) may set or end
# KEY; else print why. A locked key is refused to everyone. A who: human key is refused to an agent
# session: it loosens a check on the agent, raises spend, or changes what reaches the human, so the
# human sets it on agent-web's Settings page (the audited route, ACTOR agent-web). The env test is a
# floor, not a wall: a session that strips its env is not stopped by it (settings.md, "Who may set a key").
settings_refusal() {
    local session
    settings_has "$1" || return 0
    # gate: settings-authority
    if settings_locked "$1"; then settings_locked_words "$1"; return 1; fi
    [[ "${_ST_WHO[$1]}" == human && "$2" != agent-web ]] || return 0
    session=$(settings_agent_session) || return 0
    echo "$1 is who: human, and this is an agent session ($session): the human sets it on agent-web's Settings page; ask with agent-ask post (rule ${_ST_RULE[$1]:-settings-who-human})"
    return 1
}

# settings_has_row NAME -> exit 0 when a registry row is NAME or under NAME; one match over the joined keys, as
# a caller runs it per surface
settings_has_row() {
    _settings_ready && [[ -n "${1:-}" ]] || return 1
    local IFS=$'\n'
    local all=$'\n'"${_ST_KEYS[*]}"$'\n'
    [[ "$all" == *$'\n'"$1"$'\n'* || "$all" == *$'\n'"$1".* ]]
}

# settings_covers NAME -> exit 0 when the registry speaks for NAME, the key a surface would have (a
# hook, guard, stop script, runner conf line or KPI bar: settings_coverage.bats): a row of NAME or
# under it, or a glob of the registry's `pending` list, the surfaces with no row yet, which only
# shrinks
settings_covers() {
    settings_has_row "$1" && return 0
    (( ${#_ST_PENDING[@]} )) || return 1
    # every pending glob in one @(a|b) match; settings_registry.bats keeps each entry a key with * globs
    local IFS='|'
    # shellcheck disable=SC2053 # the pending entries are globs
    [[ "$1" == @(${_ST_PENDING[*]}) ]]
}

# settings_window_max_days -> the longest window `settings set` takes, from the registry
settings_window_max_days() { _settings_ready && printf '%s' "$_ST_DAYS"; }

# settings_conf_file KEY -> the conf file that holds KEY's default (its registry conf's env names a
# test's copy); empty for a key whose default is its registry row. A conf with a `dir` is one file
# a key group-id: runner.<id>.<NAME> reads <NAME> from the conf's `file` for <id> in that dir (env
# names a test's dir), ~ meaning $HOME. A `path` is in this repo, or under $HOME when it starts ~/
# (a stowed private file, such as fleet-dispatch.conf).
settings_conf_file() {
    settings_has "$1" || return 0
    [[ -z "${_ST_CONF[$1]}" ]] || settings_conf_path "${_ST_CONF[$1]}" "$1"
}

# settings_conf_path CONF KEY -> the file of registry conf CONF that holds KEY, as settings_conf_file
# reads it; for a row with its own default, the file of its group's conf is where `settings promote`
# writes the line that becomes its default
settings_conf_path() {
    local c=$1 env rest dir
    env=${_SC_ENV[$c]:-}
    if [[ -n "${_SC_DIR[$c]:-}" ]]; then
        rest=${2#*.}; dir=${_SC_DIR[$c]}
        [[ -n "$env" && -n "${!env:-}" ]] && dir=${!env}
        dir=${dir/#\~/$HOME}
        printf '%s/%s' "$dir" "${_SC_FILE[$c]//\{id\}/${rest%.*}}"
    elif [[ -n "$env" && -n "${!env:-}" ]]; then printf '%s' "${!env}"
    elif [[ "${_SC_PATH[$c]:-}" == \~/* ]]; then printf '%s/%s' "$HOME" "${_SC_PATH[$c]#\~/}"
    else printf '%s/%s' "$SETTINGS_REPO" "${_SC_PATH[$c]:-}"; fi
}

# settings_conf_name KEY -> the name KEY's default has in its conf: the key after its group (after its
# id, for a conf with a dir), behind the conf's `prefix` (dispatch.MAX_LOAD is the
# DISPATCH_MAX_LOAD line); for an `opts` conf, <name>.<opt> (source.codex.reserve is the reserve=
# token on the line whose first word is codex, in claude-acct's sources); for a `json` or `yaml` conf, a dot path into the file (kinds.feat.enabled is
# .feat.enabled), or the row's own `path` when it has one (classes.bug.share is the path classes.bug.share:
# an array's element is named by its `name`, SETTINGS_JQ_PATH). Empty for a key whose default is its registry row.
settings_conf_name() {
    settings_has "$1" || return 0
    [[ -n "${_ST_CONF[$1]}" ]] || return 0
    [[ -z "${_ST_PATH[$1]:-}" ]] || { printf '%s' "${_ST_PATH[$1]}"; return 0; }
    settings_conf_key "${_ST_CONF[$1]}" "$1"
}

# settings_conf_key CONF KEY -> KEY's name in registry conf CONF, as settings_conf_name reads it
settings_conf_key() {
    local name=${2#*.}
    [[ -z "${_SC_DIR[$1]:-}" ]] || name=${2##*.}
    printf '%s%s' "${_SC_PREFIX[$1]:-}" "$name"
}

# The jq def both json readers share: path_of($doc; "a.b.c") -> the path array of that dot path in $doc, an
# array's element taken by its `name` (classes.bug.share is .classes[<the element named bug>].share); null
# when a step before the last is not in $doc, so a row whose class or worker left the file reads no default and
# lays no override (it never creates one).
SETTINGS_JQ_PATH='def path_of($d; $p): ($p | split(".")) as $ss | reduce range(0; $ss | length) as $i ([];
    if . == null then null else . as $q | $ss[$i] as $s | ($d | getpath($q)) as $cur
    | if ($cur | type) == "array" then ($cur | map(type == "object" and .name == $s) | index(true)) as $n | if $n == null then null else $q + [$n] end
      elif ($cur | type) == "object" and ($i == ($ss | length) - 1 or ($cur | has($s))) then $q + [$s] else null end end);'

# settings_default KEY -> the default as written, unchecked: the conf line settings_conf_name names
# (quotes dropped), the opt= token of an opts conf's line, the value at that path of a json or yaml conf, or the registry row's own default; empty
# when there is none
settings_default() {
    settings_has "$1" || return 0
    if [[ -v _ST_DEF[$1] ]]; then printf '%s' "${_ST_DEF[$1]}"; return 0; fi
    local file name
    name=$(settings_conf_name "$1"); file=$(settings_conf_file "$1")
    [[ -n "$file" ]] || return 0
    local get=' . as $d | path_of($d; $p) as $q | if $q == null then empty else $d | getpath($q) | if . == null then empty else tostring end end'
    case "${_SC_FORM[${_ST_CONF[$1]}]:-}" in
        json) jq -j --arg p "$name" "$SETTINGS_JQ_PATH$get" "$file" 2>/dev/null ;;
        yaml) _settings_yaml_json "$file" | jq -j --arg p "$name" "$SETTINGS_JQ_PATH$get" 2>/dev/null ;;
        opts) awk -v s="${name%.*}" -v o="${name##*.}=" '$1 == s { for (i = 4; i <= NF; i++) if (index($i, o) == 1) { printf "%s", substr($i, length(o) + 1); exit } }' "$file" 2>/dev/null ;;
        *) sed -n "/^$name=/{s///p;q;}" "$file" 2>/dev/null | tr -d "\"'" ;;
    esac
    return 0
}

# _settings_yaml_json FILE -> FILE, a yaml conf (model-lane's lanes.yaml), as JSON for the dot path reader; python3
# and its yaml module, which model-lane needs too, since no yaml reader is installed for the shell. A file it cannot
# read, or no yaml module, is one stderr line naming the file and why, so an empty default is never a silent one.
_settings_yaml_json() {
    python3 -I -c '
import json, sys
try:
    import yaml
    with open(sys.argv[1]) as f:
        json.dump(yaml.safe_load(f), sys.stdout)
except Exception as e:
    sys.exit(f"settings: cannot read the yaml conf {sys.argv[1]}: {e}")' "$1"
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
    # class_cfg --mix refuses a file whose starve days pass its window days, which stops the mix and every
    # project floor behind it, so the pair is checked against the other's value in force
    local other
    case "$1" in
        classes.window_days) other=$(settings_get classes.starve_days 2>/dev/null) || other=
            [[ -z "$other" ]] || awk -v v="$2" -v o="$other" 'BEGIN {exit !(v + 0 >= o + 0)}' ||
                { echo "classes.window_days $2 is under classes.starve_days $other: the mix needs the starve days inside its window"; return 1; } ;;
        classes.starve_days) other=$(settings_get classes.window_days 2>/dev/null) || other=
            [[ -z "$other" ]] || awk -v v="$2" -v o="$other" 'BEGIN {exit !(v + 0 <= o + 0)}' ||
                { echo "classes.starve_days $2 is over classes.window_days $other: the mix needs the starve days inside its window"; return 1; } ;;
    esac
    return 0
}

# settings_row_ok KEY VALUE FROM UNTIL -> exit 0 when a row is well formed: a namespaced key, a value
# of its type (any non-empty value for a key the registry no longer has), an epoch from, and an until
# that is empty or an epoch
settings_row_ok() {
    [[ "$1" =~ ^[a-z][a-z0-9_-]*\.[A-Za-z0-9_.-]+$ && -n "$2" && "$3" =~ ^[0-9]+$ && "$4" =~ ^([0-9]+)?$ ]] || return 1
    settings_has "$1" || return 0
    settings_type_ok "$1" "$2"
}

# _settings_scan KEY|GROUP. -> one "<key>\t<value>\t<source>" line, in registry order, for KEY (or
# each registry key of GROUP, an argument ending in a dot) that has a window in force now (source
# `window <until>`) or else a standing override (`override`); nothing for the rest. One read of the
# overrides file, so a reader of a whole group pays once. On a malformed row of one it prints only
# "!<key>" and exits 1, which settings_get turns into the stop a bad conf line is.
_settings_scan() {
    local now k v f u by
    local -A win=() std=()
    settings_paths || return 2
    [[ -r "$SETTINGS_OVERRIDES" ]] || return 0
    now=$(settings_now)
    while IFS='|' read -r k v f u by || [[ -n "$k" ]]; do
        if [[ "$1" == *. ]]; then [[ "$k" == "$1"* ]] || continue; else [[ "$k" == "$1" ]] || continue; fi
        # a row of a locked key is no override: nothing sets one, and a hand-written one must not stop its group
        ! settings_locked "$k" || continue
        settings_row_ok "$k" "$v" "$f" "$u" || { printf '!%s' "$k"; return 1; }
        if [[ -z "$u" ]]; then std[$k]=$v
        elif ((f <= now && now < u)); then win[$k]="$v"$'\twindow '"$u"
        fi
    done < "$SETTINGS_OVERRIDES"
    # one key reads its own row, not a walk of every registry key: `settings --json` scans twice a key,
    # so the walk made it quadratic (ar-10212)
    if [[ "$1" != *. ]]; then
        if [[ -v win[$1] ]]; then printf '%s\t%s\n' "$1" "${win[$1]}"
        elif [[ -v std[$1] ]]; then printf '%s\t%s\toverride\n' "$1" "${std[$1]}"
        fi
        return 0
    fi
    for k in "${_ST_KEYS[@]}"; do
        if [[ -v win[$k] ]]; then printf '%s\t%s\n' "$k" "${win[$k]}"
        elif [[ -v std[$k] ]]; then printf '%s\t%s\toverride\n' "$k" "${std[$k]}"
        fi
    done
}

# _settings_bad_row KEY -> the one stderr line for a malformed override row of KEY
_settings_bad_row() {
    echo "${0##*/}: a $1 row in $SETTINGS_OVERRIDES is not key|value|from|until|by of its type (settings end $1 drops it, or delete the line)" >&2
}

# _settings_in_force KEY -> "<value>\t<source>" for KEY from _settings_scan; nothing when it runs on
# its default; exit 1 on a malformed row of KEY
_settings_in_force() {
    local row
    row=$(_settings_scan "$1") || return 1
    printf '%s' "${row#*$'\t'}"
}

# settings_overrides GROUP -> one "<key>\t<value>" line for each GROUP.* key with a live override or
# window in force, in registry order; nothing for a key on its default. For a reader that holds a
# whole group's defaults already (fleet-dispatch's conf lines) and lays the live layer over them in
# one read. Exit 1, naming the file and the key, on a malformed row of one.
settings_overrides() {
    local out
    _settings_ready || return 1
    out=$(_settings_scan "$1.") || { _settings_bad_row "${out#!}"; return 1; }
    [[ -z "$out" ]] || cut -f1,2 <<< "$out"
}

# settings_get KEY -> the value in force; empty and a line naming the file when it is not set or not
# of its type, which stops the caller: a missing value must not quietly become a default. The check
# is the same whichever source the value came from.
settings_get() {
    local v row src
    _settings_ready || return 0
    settings_has "$1" || { echo "${0##*/}: $1 is not a setting in $SETTINGS_REGISTRY" >&2; return 0; }
    if settings_locked "$1"; then echo "${0##*/}: $(settings_locked_words "$1")" >&2; return 0; fi
    row=$(_settings_in_force "$1") || { _settings_bad_row "$1"; return 0; }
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
    settings_paths || return 2
    [[ -r "$SETTINGS_OVERRIDES" ]] || return 0
    awk -F'|' -v now="${1:-$(settings_now)}" -v max="$SETTINGS_STALE_DAYS" '
        NF && $4 == "" && $3 ~ /^[0-9]+$/ && now - $3 > max * 86400 {
            printf "%s|%s|%s|%d\n", $1, $2, $3, (now - $3) / 86400
        }' "$SETTINGS_OVERRIDES"
}

# settings_orphans [NOW] -> one key|value|from|until line for each override row not ended by NOW whose key
# the registry no longer has: nothing reads it, so it is listed by `settings stale` until `settings end`
# drops it. Nothing when none, or when the file is not there; exit 1 when the registry cannot be read.
settings_orphans() {
    local k v f u by
    settings_paths || return 2
    _settings_ready || return 1
    [[ -r "$SETTINGS_OVERRIDES" ]] || return 0
    while IFS='|' read -r k v f u by; do
        [[ -n "$k" ]] && ! settings_has "$k" && printf '%s|%s|%s|%s\n' "$k" "$v" "$f" "$u"
    done < <(settings_live_rows "${1:-$(settings_now)}" < "$SETTINGS_OVERRIDES")
    return 0
}

# settings_why KEY -> the reason KEY's default is what it is: the contiguous comment block directly above
# its line in its conf, each line's leading `# ` dropped (an opts conf's line is the one whose first word
# is the source). Exit 1, printing nothing, when there is none: no comment above the line, or a default
# with no comment to hold it (a registry row's own, a json or yaml conf).
settings_why() {
    local file name opts=""
    settings_has "$1" || return 1
    file=$(settings_conf_file "$1"); name=$(settings_conf_name "$1")
    [[ -n "$file" && -r "$file" ]] || return 1
    case "${_SC_FORM[${_ST_CONF[$1]}]:-}" in
        json|yaml) return 1 ;;
        opts) opts=1 name=${name%.*} ;;
    esac
    awk -v n="$name" -v opts="$opts" '
        /^[ \t]*#/ { sub(/^[ \t]*# ?/, ""); b = b $0 "\n"; next }
        (opts ? $1 == n : index($0, n "=") == 1) { printf "%s", b; f = (b != ""); exit }
        { b = "" }
        END { exit !f }' "$file"
}

# settings_override KEY -> the value of the override or window in force for KEY, nothing when it runs
# on its default; exit 1, naming the file, on a malformed row of KEY. For a reader that already holds
# the default (agentctl has sourced the runner's conf) and takes only a live layer over it.
settings_override() {
    settings_has "$1" || return 0
    local row
    row=$(_settings_in_force "$1") || { _settings_bad_row "$1"; return 1; }
    printf '%s' "${row%%$'\t'*}"
}

# settings_json_overlay GROUP FILE -> FILE, a json conf, with each live override of a GROUP.* key laid
# at its path (settings_conf_name) as its type: a bool or a number as JSON, the rest as a string. The
# file stays the default; a reader takes this in its place (kinds.json under kinds.*, classes.json
# under classes.*). Exit 1 on a malformed row of one, or when FILE is not JSON.
settings_json_overlay() {
    local rows k v sets=''
    rows=$(settings_overrides "$1") || return 1
    while IFS=$'\t' read -r k v; do
        [[ -n "$k" ]] || continue
        sets+="$(settings_conf_name "$k")"$'\t'"${_ST_TYPE[$k]}"$'\t'"$v"$'\n'
    done <<< "$rows"
    jq --arg s "$sets" "$SETTINGS_JQ_PATH"'reduce ($s | split("\n")[] | select(. != "") | split("\t")) as [$p, $t, $v]
        (.; path_of(.; $p) as $q | if $q == null then . else setpath($q; if $t | IN("bool", "int", "float") then $v | fromjson else $v end) end)' "$2"
}

# settings_kpi_lines FILE -> FILE's bare `name=value` lines (the kpi-thresholds bars, comments and blanks
# dropped), each value replaced by the live override or window of its kpi.<name> row: the one reading of
# the bars, so fleet-bench, comms-lint and skill-drift agree with the Settings page. A locked bar (a
# ratchet) has no override, so its line is the file's. A bar with no row (buzzes_per_day_max: notify.) is
# the file's too. A burn-down bar, `name=<base> -<n>/week from <YYYY-MM-DD>`, reads <base> less <n> for each
# whole week since that UTC date (settings_now), never below 0, so it steps down with no PR.
# Exit 1, naming the row, on a malformed override; nothing for an unreadable FILE.
settings_kpi_lines() {
    local ov k v map=''
    ov=$(settings_overrides kpi) || return 1
    while IFS=$'\t' read -r k v; do
        [[ -z "$k" ]] || map+="${k#kpi.}=$v"$'\n'
    done <<< "$ov"
    awk -v ov="$map" -v today="$(( $(settings_now) / 86400 ))" '
        # days(y, m, d) -> days since 1970-01-01 (the civil-from-days inverse; mawk has no mktime)
        function days(y, m, d) { y -= (m <= 2); return int(y / 400) * 146097 + (y % 400) * 365 + int((y % 400) / 4) - int((y % 400) / 100) + int((153 * (m > 2 ? m - 3 : m + 9) + 2) / 5) + d - 1 - 719468 }
        # bar(v) -> v, or a burn-down bar stepped to today
        function bar(v,   f, d, w) {
            if (v !~ /^[0-9]+ -[0-9]+\/week from [0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$/) return v
            split(v, f, " "); split(f[4], d, "-")
            w = int((today - days(d[1] + 0, d[2] + 0, d[3] + 0)) / 7)
            v = f[1] - (w > 0 ? w : 0) * substr(f[2], 2, index(f[2], "/") - 2)
            return v > 0 ? v : 0
        }
        BEGIN { n = split(ov, a, "\n"); for (i = 1; i <= n; i++) if ((p = index(a[i], "="))) o[substr(a[i], 1, p - 1)] = substr(a[i], p + 1) }
        /^[a-z0-9_]+=/ { p = index($0, "="); k = substr($0, 1, p - 1); print k "=" ((k in o) ? o[k] : bar(substr($0, p + 1))) }' "$1" 2>/dev/null
    return 0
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
    settings_paths || return 2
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
# `settings history` reads: OP is set, end or refused (a set or end settings_refusal stopped); an empty
# VALUE, FROM or UNTIL is null
settings_log() {
    settings_paths || return 2
    mkdir -p "$(dirname "$SETTINGS_HISTORY")" || return 1
    # bounded: a number, flag or timestamp
    jq -cn --argjson at "$(settings_now)" --arg op "$1" --arg key "$2" --arg value "$3" \
        --arg from "$4" --arg until "$5" --arg by "$6" '
        def n: if . == "" then null else tonumber end;
        {at: $at, op: $op, key: $key, value: (if $value == "" then null else $value end),
         from: ($from | n), until: ($until | n), by: $by}' >> "$SETTINGS_HISTORY"
}

# The hook switches: hook.<name>.MODE is deny (the hook acts), report (it logs what it would have
# denied and lets the call through) or off (it does nothing). A hook with no row, a locked row or an
# unreadable registry or value runs as deny: a hook never relaxes by accident. The Python hooks read the
# same file through hooklib.hook_mode (.claude/hooks/hooklib.py), which this mirrors; settings_paths
# sets SETTINGS_HOOK_REPORT.

# hook_mode NAME -> deny, report or off, for hook.NAME.MODE
hook_mode() {
    local m
    settings_has "hook.$1.MODE" && ! settings_locked "hook.$1.MODE" || { echo deny; return 0; }
    m=$(settings_get "hook.$1.MODE" 2>/dev/null) || m=
    case "$m" in report | off) echo "$m" ;; *) echo deny ;; esac
}

# hook_report NAME TEXT -> one line in SETTINGS_HOOK_REPORT, the denial NAME would have made in report
# mode, kept under the hook's name (a deny is counted from the transcript, which a report never reaches)
hook_report() {
    settings_paths 2>/dev/null && mkdir -p "$(dirname "$SETTINGS_HOOK_REPORT")" 2>/dev/null || return 0
    # bounded: a number, flag or timestamp
    jq -cn --argjson at "$(settings_now)" --arg hook "$1" --arg text "${2:0:500}" \
        --arg sid "${CLAUDE_CODE_SESSION_ID:-}" '{at: $at, hook: $hook, mode: "report", session: $sid, text: $text}' \
        >> "$SETTINGS_HOOK_REPORT" 2>/dev/null || true
}
