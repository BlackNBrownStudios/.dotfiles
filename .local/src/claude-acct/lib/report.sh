# shellcheck shell=bash
# claude-acct lib/report.sh: The read-only reports: status, textfile, gateway, room, models, check and cost.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").
#
# The numbers and the words of each report are the Rust core's (`claude-acct store`, the fleet crate's
# src/acct/report.rs); what stays here is the reading and the writing: the usage readers (usage.sh), the
# Prometheus query, the sources file, the gateway's /key/info and config yaml, the textfile's lease and its
# temp file and rename, and each verb's arguments.

# now_s -> the clock a report reads: CLAUDE_ACCT_NOW, else date +%s (the mac-mini bash may predate 5)
now_s() { printf '%s' "${CLAUDE_ACCT_NOW:-$(date +%s)}"; }

# allowance_text -> the allowance in force and where it comes from, for the fleet line (`store allowance`)
allowance_text() { acct_store allowance --src "$BURN_OVER_SRC" --pct "$CLAUDE_ACCT_BURN_OVER_PCT"; }

# cost -> {"<session id>": dollars} for every session with spend in the window (`store cost`). increase(), not
# the counter's value, so a session resumed in a new process (its counter restarted) still sums
# its whole spend. Exit 2 when Prometheus cannot be read: no answer is not "spent nothing".
cmd_cost() {
    prom_q "sum by (session_id) (increase(claude_code_cost_usage_USD_total[${CLAUDE_ACCT_COST_WINDOW:-7d}]))" | acct_store cost
    return "${PIPESTATUS[1]}"
}

# status [--json]: one row a source and the fleet line under them (`store status`)
cmd_status() {
    if [[ "${1:-}" == --json ]]; then
        all_json | jq -s .
        return
    fi
    all_json | acct_store status --now "$(now_s)" --allow "$(allowance_text)"
}

# textfile [dir]: written to a temp file and renamed, so a scrape never reads half. With no dir
# it is the machine's collector dir (prom-textfile.sh), and a machine with none is skipped.
# With no dir it is also a fleet singleton: the file holds every source and the fleet sum, and
# the hub merges the series by account, so a second host's copy overwrites the first. Only the
# fleet-lease holder publishes; on another machine `fleet-lease renew` removes the copy, with the
# other singletons' textfiles (a fleet worker, with setup tokens only, read every source unread
# and blanked every Burn row, 2026-11-18), and one that cannot tell leaves it.
cmd_textfile() {
    local dir tmp lease=0 rows
    dir=$(prom_textfile_target "${1:-}") || return 0
    if [[ -z "${1:-}" ]]; then
        # the units' own path (ExecCondition=%h/.local/bin/fleet-lease): a fleet worker's systemd
        # PATH has no ~/.local/bin, and a PATH lookup's 127 kept its stale copy
        "$HOME/.local/bin/fleet-lease" claude-acct-usage >/dev/null 2>&1 || lease=$?
        (( lease == 1 )) && return 0
        (( lease == 0 )) || { echo "claude-acct: textfile skipped, fleet-lease cannot tell who holds the lease (exit $lease)" >&2; return 0; }
    fi
    tmp=$(mktemp "$dir/.claude_acct.prom.XXXXXX") || return 1
    if rows=$(all_json) && acct_store textfile --now "$(now_s)" <<< "$rows" >> "$tmp" &&
        chmod 0644 "$tmp" && mv -f "$tmp" "$dir/claude_acct.prom"; then
        return 0
    fi
    rm -f "$tmp"
    return 1
}

# gateway [--out FILE] -> one JSON snapshot of who spends on the gateway, read with the viewer key
# (harnesses.json gateway.reader_key_file): teams and keys with their spend, budget and the
# metadata.consumer and metadata.priority the keys were minted with; the sources file's rows; and the
# config's model_group_alias and fallbacks (the viewer key reads neither, so they come from
# apps/litellm/config.yaml at the home-config clone's upstream tip, ${HOME_CONFIG:-~/dev/home/home-config},
# not its working tree, which may sit on a branch; CLAUDE_ACCT_GATEWAY_CONFIG names a file instead;
# null when neither reads). Only
# named fields are copied (`store gateway-snapshot`), so a key's secret and token hash never reach the file. Written to a temp
# file and renamed; a team or key list that cannot be read leaves the old snapshot and exits 1.
cmd_gateway() {
    local out="$CACHE/gateway.json" reader teams keys conf routing=null srcs tmp name kind ref reserve parent priority alias rc
    case "${1:-}" in
        --out) out=${2:?usage: claude-acct gateway [--out FILE]} ;;
        "") ;;
        *) echo "usage: claude-acct gateway [--out FILE]" >&2; return 2 ;;
    esac
    reader=$(jq -er '.gateway.reader_key_file' "$HARNESSES" 2>/dev/null) ||
        { echo "claude-acct: gateway: $HARNESSES names no gateway.reader_key_file" >&2; return 1; }
    reader=${reader/#\~/$HOME}
    teams=$(acct_route gateway-get "$reader" /team/list) && keys=$(acct_route gateway-get "$reader" "/key/list?return_full_object=true&size=100") ||
        { echo "claude-acct: gateway: the team or key list could not be read; $out is unchanged" >&2; return 1; }
    local hc=${HOME_CONFIG:-$HOME/dev/home/home-config} yml
    if [[ -n "${CLAUDE_ACCT_GATEWAY_CONFIG:-}" ]]; then
        conf=$CLAUDE_ACCT_GATEWAY_CONFIG; yml=$(cat "$conf" 2>/dev/null)
    else
        conf="$hc @{upstream}:apps/litellm/config.yaml"; yml=$(git -C "$hc" show '@{upstream}:apps/litellm/config.yaml' 2>/dev/null)
    fi
    if [[ -z "$yml" ]]; then
        echo "claude-acct: gateway: $conf could not be read; aliases and fallbacks are null" >&2; conf=''
    elif ! routing=$(python3 -I -c '
import json, sys, yaml
r = (yaml.safe_load(sys.stdin) or {}).get("router_settings") or {}
fb = {}
for edge in r.get("fallbacks") or []:
    fb.update(edge)
print(json.dumps({"aliases": r.get("model_group_alias") or {}, "fallbacks": fb}))' <<<"$yml" 2>/dev/null); then
        echo "claude-acct: gateway: $conf could not be read; aliases and fallbacks are null" >&2; routing=null; conf=''
    fi
    # A litellm-key source names its key by file; its alias, which the key list carries, comes from
    # /key/info on that key, so the Consumers row of the key can show the source's room.
    srcs=$(sources | while IFS=$'\037' read -r name kind ref reserve _ parent _ priority _; do
        alias=''
        [[ "$kind" == litellm-key ]] && alias=$(acct_route gateway-get "$ref" /key/info | jq -r '.info.key_alias // empty' 2>/dev/null)
        jq -nc --arg name "$name" --arg kind "$kind" --arg reserve "$reserve" --arg parent "$parent" \
            --arg priority "$priority" --arg key "$alias" 'def n: if . == "" then null else . end;
            {name: $name, kind: $kind, reserve: ($reserve | tonumber? // null), parent: ($parent | n),
             priority: ($priority | n), key: ($key | n)}'
    done | jq -s .)
    mkdir -p "$(dirname "$out")" || return 1
    tmp=$(mktemp "$(dirname "$out")/.gateway.json.XXXXXX") || return 1
    # The four documents, in order: teams, keys, sources and the routing (null when the config was not read).
    printf '%s\n%s\n%s\n%s\n' "$teams" "$keys" "$srcs" "$routing" |
        acct_store gateway-snapshot --url "$(jq -r .gateway.url "$HARNESSES")" --conf "$conf" --at "$(now_s)" > "$tmp"
    rc=${PIPESTATUS[1]}
    if (( rc == 0 )); then
        mv "$tmp" "$out"
        return
    fi
    rm -f "$tmp"
    # One page of 100 keys covers the gateway many times over; a second page fails loudly rather
    # than show a Consumers table with keys missing.
    if (( rc == 3 )); then echo "claude-acct: gateway: more keys than one page (size=100); $out is unchanged" >&2
    else echo "claude-acct: gateway: the answer was not the expected JSON; $out is unchanged" >&2; fi
    return 1
}

# room_source <name> [--json] -> the verdict of one source (a Claude account or a row of the sources
# file) as a sentence on stdout: "<name>: room, ..." and exit 0, or why not and exit 1 (2 when it cannot
# be read, 3 when no such source). A refused `parent` says which pool. --json prints the source's row
# instead (its room.reasons: agentctl-run refuses a headless call on some reasons only), same exit.
# With --model, the model's own route can refuse it too: the deployment window, the window's pace at
# the source's run_usd and the daily request cap (`store room-source`).
room_source() {
    local name="$1" json='' model='' row parent='' kind='' ref=''
    shift
    while (( $# )); do
        case "$1" in
            --json) json=1 ;;
            --model) model=${2:?usage: claude-acct room --source <name> [--model <gateway model>] [--json]}; shift ;;
            *) echo "usage: claude-acct room --source <name> [--model <gateway model>] [--json]" >&2; return 3 ;;
        esac
        shift
    done
    IFS=$'\037' read -r _ kind ref _ _ parent _ < <(sources 2>/dev/null | awk -F'\037' -v n="$name" '$1 == n')
    row=$(USAGE_ONLY="$name $parent" all_json nospend | jq -c --arg n "$name" 'select(.name == $n)')
    if [[ -z "$row" ]]; then
        echo "claude-acct: no source '$name' in $ACCOUNTS_FILE or $SRC_CONF" >&2
        return 3
    fi
    acct_probe room-source --kind "$kind" --key "$ref" --model "$model" ${json:+--json} -- "$name" <<< "$row"
}

# room [--json]: where an automatic start may go. Only automatic starts ask this: `cl`, a running
# session and a hand start are never refused. The verdict is each usage row's `room` object, written
# once in usage_json; `store room` picks the best account whose room is ok and says why when none is. --json
# prints the same answer for readers: {pick (that account's name, or null), why (the refusal
# sentence, or null), accounts (every account's name, dir, state, rank, live and room), sources (every
# row of the sources file, the same fields with its kind: fleet-dispatch routes over them), fleet
# (the fleet sum's keeps, rate, burn, working_cost and spare, and carries: the working Opus sessions the
# accounts sustain at pace, null unread; spare is fleet-dispatch's pace target)}.
cmd_room() {
    local json='' rows=usage_json
    case "${1:-}" in
        "") ;;
        --json) json=1 rows=all_json ;;
        --source) shift; room_source "${1:?usage: claude-acct room --source <name> [--model <gateway model>] [--json]}" "${@:2}"; return ;;
        *) echo "usage: claude-acct room [--json | --source <name> [--model <gateway model>] [--json]]" >&2; return 3 ;;
    esac
    # Only --json has a reader for the sources (all_json); the sentence is about the accounts alone.
    "$rows" nospend | acct_store room --now "$(now_s)" ${json:+--json}
    return "${PIPESTATUS[1]}"
}

# models <source>: the ids the source's key may call, one a line, from the gateway's /v1/models (ladder-scout's catalog).
cmd_models() {
    local name="${1:?usage: claude-acct models <source>}" kind='' ref=''
    IFS=$'\037' read -r _ kind ref _ < <(sources 2>/dev/null | awk -F'\037' -v n="$name" '$1 == n')
    if [[ "$kind" != litellm-key ]]; then
        echo "claude-acct: no litellm-key source '$name' in $SRC_CONF" >&2
        return 3
    fi
    acct_route gateway-get "$ref" /v1/models | acct_store model-ids || {
        echo "claude-acct: could not read $name's models from the gateway" >&2
        return 1
    }
}

# usage-source <name>: the usage JSON of one row of the sources file (fetch_source), for store read-remote: another host's
# claude-acct asks the host its row names (host=) this, with CLAUDE_ACCT_HOST set to that host so it reads the row itself.
cmd_usage_source() {
    local name='' kind='' ref=''
    IFS=$'\037' read -r name kind ref _ < <(sources 2>/dev/null | awk -F'\037' -v n="${1:-}" '$1 == n')
    [[ -n "$name" ]] || { echo "claude-acct: no source '${1:-}' in $SRC_CONF" >&2; return 3; }
    fetch_source "$name" "$kind" "$ref"
}

# source-host <name>: the host that reads the source when its host= names others than this one (store source-host), nothing
# when this host reads it: fleet-dispatch places a harness on that source there, never here (here_harness_why).
cmd_source_host() { acct_route source-host "${1:?usage: claude-acct source-host <name>}"; }

# check usage: can every account be read? A failed read sends every start to the default account
# without a word, which is how the 2026-10-30 API change went two days unseen. `check tokens` is the
# binary's own (the fleet crate's src/acct/token.rs) and never reaches here. The verdicts are `store
# check-usage`, `check-pace` and `check-underuse`.
cmd_check() {
    local all hours gap
    case "${1:-}" in
        usage)
            # TTL=0 in the subshell: every account is read live, so a read that fails now trips even
            # while an earlier success is still cached (the cache is for starts, not for this judge)
            (TTL=0; usage_json nospend) | acct_store check-usage
            return "${PIPESTATUS[1]}" ;;
        pace)
            # A source past its line is the room verdict's own words (pace, reserve, capped), never a
            # second formula. The Claude accounts are one pool (`store fleet`): one account past its own
            # line trips nothing while the pool lasts to the resets, since a session moves and each
            # reset refills it; the pool running into the reserve before then trips. An unread source
            # cannot be told on pace, so it trips too; a Claude account's unread is check usage's (the
            # claude-acct-usage watch), so it is not named twice. A source source.ALERT leaves out (one
            # whose pace line dispatch rides) is never over pace here, though an unread one still trips: dispatch keeps to its
            # room either way.
            alert_ready || return 2
            all=$(all_json nospend) || return 2
            acct_store check-pace --now "$(now_s)" <<< "$all" ;;
        underuse)
            # The other side of pace: a plan source (Codex) whose week resets within UNDERUSE_HOURS
            # with its use UNDERUSE_GAP_PCT or more points under the week gone loses that use at the
            # reset. Names the sources to judge (default every paced source); an unread one is
            # check pace's, and a name not in the sources is nothing read, never a quiet green.
            hours=$(settings_get pace.UNDERUSE_HOURS); gap=$(settings_get pace.UNDERUSE_GAP_PCT)
            [[ -n "$hours" && -n "$gap" ]] || return 2
            shift
            all=$(all_json nospend) || return 2
            acct_store check-underuse --now "$(now_s)" --hours "$hours" --gap "$gap" -- "$@" <<< "$all" ;;
        *) echo "usage: claude-acct check usage|pace|underuse|tokens [source...]" >&2; return 2 ;;
    esac
}
