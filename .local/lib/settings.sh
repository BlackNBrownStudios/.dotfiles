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
# Every reader is Rust (agent_core::settings): each function here is a one-line wrapper over its
# `agent-core settings <verb>`, its answers held to the bash body it replaced by
# tests/fixtures/settings-answers.jsonl; settings_write alone stays bash, as its filter is a caller's
# shell function. Usage and troubleshooting: .local/src/docs/settings.md.
SETTINGS_REGISTRY="${SETTINGS_REGISTRY:-$HOME/.config/agentctl/settings.json}"
# The runner confs, one <name>.conf each: the one spelling of their dir, AGENTCTL_CONF_DIR for a test or a second roster.
AGENTCTL_CONF_DIR="${AGENTCTL_CONF_DIR:-$HOME/.config/agentctl/agents}"
# shellcheck source=agent-store.sh
declare -F store_dir >/dev/null || . "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/agent-store.sh"
# a conf path in the registry is relative to this repo's root, which also holds the registry's fixture (settings promote changes both)
_as_real "${BASH_SOURCE[0]}"
SETTINGS_REPO="${SETTINGS_REPO:-${_AS_REAL%/*/*/*}}"
# the agent-core beside this lib (its checkout's .local/bin link to the release build), never PATH's:
# a caller whose PATH lacks ~/.local/bin, a unit or a bats file, still reads, and a worktree reads its own build
_SETTINGS_CORE="${_AS_REAL%/*/*}/bin/agent-core"
# a standing override older than this many days is stale: it has outlived the reason it was set, and
# is a second default beside the conf line until `settings promote` folds it in or `settings end` drops
# it. The one home of the number: `settings --json` carries it, so the hub reads it, never restates it.
SETTINGS_STALE_DAYS=14

# _settings_core VERB ARG... -> `agent-core settings VERB`, with the settings env and the conf env names
# the registry gives exported, its stderr lines behind this script's name; 127, naming the build, when
# the checkout has no agent-core build (cargo build --release --bin agent-core, or the CI's).
_settings_core() {
    [ -x "$_SETTINGS_CORE" ] || { echo "${0##*/}: $_SETTINGS_CORE is not built; build it: cargo build --release --manifest-path ${_SETTINGS_CORE%/*/*}/src/fleet/Cargo.toml --bin agent-core" >&2; return 127; }
    # shellcheck disable=SC2086 # the names are words: the registry's env names and SETTINGS_AGENT_ENV
    ( export SETTINGS_REGISTRY SETTINGS_OVERRIDES SETTINGS_HISTORY SETTINGS_HOOK_REPORT SETTINGS_REPO SETTINGS_NOW SETTINGS_STALE_DAYS AGENTCTL_CONF_DIR $SETTINGS_AGENT_ENV $_SETTINGS_ENVS
      exec "$_SETTINGS_CORE" settings --as "${0##*/}" "$@" )
}

# Once at load: SETTINGS_OVERRIDES, SETTINGS_HISTORY and SETTINGS_HOOK_REPORT (each kept when set), the
# registry's conf env names a read must see (_SETTINGS_ENVS) and SETTINGS_AGENT_ENV, the env any one of
# which makes this run an agent session's (agent_core::settings::AGENT_ENV, its one home).
_SETTINGS_ENVS="" SETTINGS_AGENT_ENV=""
_settings_shell() { local s; s=$(_settings_core shell 2> /dev/null) && eval "$s"; }
_settings_shell || true

# settings_paths -> SETTINGS_OVERRIDES, SETTINGS_HISTORY and SETTINGS_HOOK_REPORT set (each kept when set)
settings_paths() { local s; s=$(_settings_core shell) || return 2; eval "$s"; }
# settings_now -> epoch seconds; SETTINGS_NOW is a test's clock
settings_now() { _settings_core now; }
# _settings_ready -> exit 0 when the registry can be read; 1, naming it, when it cannot
_settings_ready() { _settings_core ready; }

# Readers of the registry: each `agent-core settings <verb>` documents its answer and its exit.
settings_keys() { _settings_core keys "$@"; }                       # [GROUP] -> every key (of GROUP), in registry order
settings_has() { _settings_core has "$@"; }                         # KEY -> 0 when the registry has a row for KEY
settings_agent_session() { _settings_core agent-session "$@"; }     # -> NAME=value of the first SETTINGS_AGENT_ENV set, else 1
settings_refusal() { _settings_core refusal "$@"; }                 # KEY ACTOR -> 0 when ACTOR may set KEY, else why and 1
settings_covers() { _settings_core covers "$@"; }                   # NAME -> 0 when a row or a pending glob speaks for NAME
settings_window_max_days() { _settings_core window-max-days "$@"; } # -> the longest window `settings set` takes
settings_conf_file() { _settings_core conf-file "$@"; }             # KEY -> the conf file that holds KEY's default
settings_conf_path() { _settings_core conf-path "$@"; }             # CONF KEY -> the file of conf CONF that holds KEY
settings_conf_name() { _settings_core conf-name "$@"; }             # KEY -> the name KEY's default has in its conf
settings_conf_key() { _settings_core conf-key "$@"; }               # CONF KEY -> KEY's name in conf CONF
settings_default() { _settings_core default "$@"; }                 # KEY -> the default as written, unchecked
settings_check() { _settings_core check "$@"; }                     # KEY VALUE -> 0 when typed and in bounds, else why
settings_row_ok() { _settings_core row-ok "$@"; }                   # KEY VALUE FROM UNTIL -> 0 for a well-formed row
settings_overrides() { _settings_core overrides "$@"; }             # GROUP -> key<TAB>value of each live override
settings_get() { _settings_core get "$@"; }                         # KEY -> the value in force; empty and why on stderr
settings_require() { _settings_core require "$@"; }                 # KEY -> the value in force, else 1
settings_source() { _settings_core source "$@"; }                   # KEY -> default, override or window <until>
settings_stale() { _settings_core stale "$@"; }                     # [NOW] -> key|value|since|days of each stale override
settings_orphans() { _settings_core orphans "$@"; }                 # [NOW] -> key|value|from|until of each row with no key
settings_why() { _settings_core why "$@"; }                         # KEY -> the comment block above KEY's conf line, else 1
settings_override() { _settings_core override "$@"; }               # KEY -> the live override of KEY, nothing on its default
# GROUP FILE -> FILE with GROUP's live overrides laid in, in FILE's key order: agent-core gives the sets, jq lays them
# bounded: one [path, value] per live override of one group
settings_json_overlay() { _settings_core json-overlay "$@" | { read -r sets && jq --argjson s "$sets" 'reduce $s[] as [$q, $v] (.; setpath($q; $v))'; }; }
settings_kpi_lines() { _settings_core kpi-lines "$@"; }             # FILE -> the KPI bars with their overrides laid in
settings_conf_enabled() { _settings_core conf-enabled "$@"; }       # CONF -> CONF's ENABLED value
settings_runner_enabled() { _settings_core runner-enabled "$@"; }   # ID [CONF] -> yes, no or invalid
settings_live_rows() { _settings_core live-rows "$@"; }             # [NOW] -> stdin's rows less blanks and ended windows
settings_lines() { _settings_core lines "$@"; }                     # [GROUP] [--why] -> the `settings` list's lines
settings_meta() { _settings_core meta "$@"; }                       # KEY FIELD -> one field of KEY's registry row
settings_conf_meta() { _settings_core conf-meta "$@"; }             # CONF FIELD -> one field of registry conf CONF
settings_path_of() { _settings_core path-of "$@"; }                 # FILE DOTPATH -> the JSON path array of DOTPATH in FILE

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
# `settings history` reads: OP is set, end or refused; an empty VALUE, FROM or UNTIL is null
settings_log() { _settings_core log "$@"; }

# The hook switches: hook.<name>.MODE is deny (the hook acts), report (it logs what it would have
# denied and lets the call through) or off (it does nothing). A hook with no row, a locked row, an
# unreadable registry or value, or no agent-core runs as deny: a hook never relaxes by accident. The
# Python hooks read the same file through hooklib.hook_mode (.claude/hooks/hooklib.py), which this mirrors.
hook_mode() { _settings_core hook-mode "$@" 2> /dev/null || echo deny; }
# hook_report NAME TEXT -> one line in SETTINGS_HOOK_REPORT, the denial NAME would have made in report mode
hook_report() { _settings_core hook-report "$@" 2> /dev/null || true; }
