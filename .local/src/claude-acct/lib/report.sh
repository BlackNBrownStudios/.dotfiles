# shellcheck shell=bash
# claude-acct lib/report.sh: The read-only reports: status, textfile, gateway, room, models, check and cost.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# cost -> {"<session id>": dollars} for every session with spend in the window. increase(), not
# the counter's value, so a session resumed in a new process (its counter restarted) still sums
# its whole spend. Exit 2 when Prometheus cannot be read: no answer is not "spent nothing".
cmd_cost() {
    local out
    out=$(prom_q "sum by (session_id) (increase(claude_code_cost_usage_USD_total[${CLAUDE_ACCT_COST_WINDOW:-7d}]))" |
        jq -ce '[.data.result[] | select(.metric.session_id != null)
                 | {key: .metric.session_id, value: (.value[1] | tonumber * 100 | round / 100)}] | from_entries' 2>/dev/null) ||
        { echo "claude-acct: cost: cannot read Prometheus" >&2; return 2; }
    printf '%s\n' "$out"
}

cmd_status() {
    if [[ "${1:-}" == --json ]]; then
        all_json | jq -s .
        return
    fi
    local line state rows
    rows=$(all_json)
    printf '%-8s %-4s %-5s %-5s %-11s %-11s %-5s %-7s %-6s %-7s %-11s %-10s %-13s %s\n' \
        SOURCE 5H WEEK GONE RUNS-OUT RESETS LIVE '24H-$' BURN/H KEEPS/H ON-PACE ROOM KIND DETAIL
    while IFS= read -r line; do
        [[ -n "$line" ]] || continue
        state=$(jq -r .state <<< "$line")
        if [[ "$state" != ok ]]; then
            printf '%-8s fetch failed (%s live)\n' "$(jq -r .name <<< "$line")" "$(jq -r .live <<< "$line")"
            continue
        fi
        printf '%-8s %-4s %-5s %-5s %-11s %-11s %-5s %-7s %-6s %-7s %-11s %-10s %-13s %s\n' \
            "$(jq -r .name <<< "$line")" \
            "$(jq -r 'if .five_hour == null then "-" else "\(.five_hour | floor)%" end' <<< "$line")" \
            "$(jq -r 'if .week_used == null then "-" else "\(.week_used | floor)%" end' <<< "$line")" \
            "$(jq -r 'if .week_gone == null then "-" else "\(.week_gone | floor)%" end' <<< "$line")" \
            "$(day_time "$(jq -r .run_out <<< "$line")")" \
            "$(day_time "$(jq -r .resets <<< "$line")")" \
            "$(jq -r .live <<< "$line")" \
            "$(jq -r 'if .usd_24h == null then "-" else "$\(.usd_24h | floor)" end' <<< "$line")" \
            "$(jq -r '.burn * 100 | round / 100' <<< "$line")" \
            "$(jq -r 'if .sustain == null then "-" else (.sustain * 100 | round / 100) end' <<< "$line")" \
            "$(on_pace_word "$(jq -r .on_pace_burn <<< "$line")" "$(jq -r .resets <<< "$line")")" \
            "$(jq -r 'if .room.ok then "ok" else .room.reason end' <<< "$line")" \
            "$(jq -r .kind <<< "$line")" \
            "$(jq -r 'if .usd_max != null then "$\(.usd_used * 100 | round / 100) of $\(.usd_max | floor)" elif .kind == "claude" then .email else .plan // "-" end' <<< "$line")"
    done <<< "$rows"
    fleet_line "$rows"
}

# on_pace_word <epoch|null> <resets|null> -> "now", "Sat 01:00", or "after-reset" when it is not
# before the reset at this burn
on_pace_word() {
    local now="${CLAUDE_ACCT_NOW:-$(date +%s)}"
    if [[ -z "$1" || "$1" == null ]]; then
        [[ -n "$2" && "$2" != null ]] && printf after-reset || printf -
    elif (( $1 <= now )); then printf now
    else day_time "$1"; fi
}

# allowance_text -> the allowance in force and where it comes from, for the fleet line: "400%
# (default)", "300% (override)", or "300% to Tue 22:00" for a window
allowance_text() {
    case "$BURN_OVER_SRC" in
        window\ *) printf '%s%% to %s' "$CLAUDE_ACCT_BURN_OVER_PCT" "$(date -d "@${BURN_OVER_SRC#window }" '+%a %H:%M')" ;;
        *) printf '%s%% (%s)' "$CLAUDE_ACCT_BURN_OVER_PCT" "$BURN_OVER_SRC" ;;
    esac
}

# fleet_line <usage rows> -> the Claude accounts in one line (`store fleet`): live sessions, burn against
# what the windows can carry, how many sessions that is at the allowance in force, and when the
# first one is back on pace, at this burn and with every session stopped.
fleet_line() {
    local j now="${CLAUDE_ACCT_NOW:-$(date +%s)}"
    j=$(acct_store fleet --now "$now" <<< "$1") || return 0
    # bounded: a number, flag or timestamp
    j=$(jq -c '{live, working, working_cost, rate, burn: (.burn // 0), keeps: (.keeps // 0), spare, runs_out, unread,
           burn_at: ([.rows[] | select(.on_pace_burn != null) | {name, t: .on_pace_burn}] | min_by(.t)),
           idle_at: ([.rows[] | select(.on_pace_idle != null) | {name, t: .on_pace_idle}] | min_by(.t))}' <<< "$j") || return 0
    # bounded: a number, flag or timestamp
    jq -r --argjson now "$now" --arg allow "$(allowance_text)" '
        def at: if .t <= $now then "\(.name) now" else "\(.name) \(.t | strflocaltime("%a %H:%M"))" end;
        "fleet: \(.live) live (\(.working) working"
        + (if (.working_cost * 10 | round) != .working * 10 then ", \(.working_cost * 10 | round / 10) at Opus cost" else "" end)
        + "), burn \(.burn * 10 | round / 10)/h vs \(.keeps * 10 | round / 10)/h sustainable"
        + " (" + ([if .keeps > 0 then "\(.burn / .keeps * 10 | round / 10)x" else empty end,
                  if .rate != null and .rate > 0 then "carries ~\(.keeps / .rate | floor) Opus" else empty end,
                  "allowance \($allow)",
                  if .spare == null then empty elif .spare > 0 then "room for ~\(.spare) more" else "no room" end]
                 | join(", ")) + ")"
        + (if .runs_out != null then ", into the reserve \(.runs_out | strflocaltime("%a %H:%M")) before the resets"
           else ", lasts to the resets" end)
        + ", back on pace: "
        + (if .burn_at != null then (.burn_at | at) else "not at this burn" end)
        + (if .idle_at != null then "; if idle \(.idle_at | at)" else "" end)
        + (.unread | map("; \(.name) unread"
            + (if .since != null then " since \(.since as $s | $s | strflocaltime(if $now - $s < 72000 then "%H:%M" else "%a %H:%M" end))" else "" end)
            + (if .working > 0 then ", its \(.working) working session\(if .working == 1 then "" else "s" end) not in the burn" else "" end)) | join(""))' <<< "$j"
}

# textfile [dir]: written to a temp file and renamed, so a scrape never reads half. With no dir
# it is the machine's collector dir (prom-textfile.sh), and a machine with none is skipped.
# With no dir it is also a fleet singleton: the file holds every source and the fleet sum, and
# the hub merges the series by account, so a second host's copy overwrites the first. Only the
# fleet-lease holder publishes; on another machine `fleet-lease renew` removes the copy, with the
# other singletons' textfiles (a fleet worker, with setup tokens only, read every source unread
# and blanked every Burn row, 2026-11-18), and one that cannot tell leaves it.
cmd_textfile() {
    local dir tmp lease=0 rows fleet
    dir=$(prom_textfile_target "${1:-}") || return 0
    if [[ -z "${1:-}" ]]; then
        # the units' own path (ExecCondition=%h/.local/bin/fleet-lease): a fleet worker's systemd
        # PATH has no ~/.local/bin, and a PATH lookup's 127 kept its stale copy
        "$HOME/.local/bin/fleet-lease" claude-acct-usage >/dev/null 2>&1 || lease=$?
        (( lease == 1 )) && return 0
        (( lease == 0 )) || { echo "claude-acct: textfile skipped, fleet-lease cannot tell who holds the lease (exit $lease)" >&2; return 0; }
    fi
    tmp=$(mktemp "$dir/.claude_acct.prom.XXXXXX") || return 1
    if rows=$(all_json) && fleet=$(acct_store fleet --now "${CLAUDE_ACCT_NOW:-$(date +%s)}" <<< "$rows") &&
        # bounded: the fleet pool object, a dozen scalars and the runs_out step
        jq -rs --argjson fleet "$fleet" '
        # the Anthropic account rides every series as email, so usage history follows the account and
        # not the folder name; a row with no known email (non-Claude kinds, a logged-out dir) has none
        def lbls: "account=\"\(.name)\",kind=\"\(.kind)\"" + (if (.email // "") != "" then ",email=\"\(.email | gsub("\\\\"; "\\\\") | gsub("\""; "\\\"") | gsub("\n"; "\\n"))\"" else "" end);
        def rows($metric; f):
            .[] | f as $v | select($v != null) | "\($metric){\(lbls)} \($v)";
        (rows("claude_account_read_ok"; if .state == "unread" then 0 else 1 end)),
        (rows("claude_account_week_used_percent"; .week_used)),
        (rows("claude_account_week_gone_percent"; .week_gone)),
        (rows("claude_account_room"; if .state == "unread" then null elif .room.ok then 1 else 0 end)),
        (rows("claude_account_room_headroom_points"; .room.headroom_points)),
        (rows("claude_account_reserve_percent"; .room.reserve)),
        # 0 for a dollar budget, which has no pace line: its burn, keeps and back-on-pace are not read
        (rows("claude_account_paced"; if .paced == false then 0 else 1 end)),
        (.[] | select(.parent != null) | "claude_account_parent{\(lbls),parent=\"\(.parent)\"} 1"),
        # each refusal as a label, 1 on every reason that holds the account now (ok when it has room)
        (.[] | select(.state != "unread") | lbls as $l | (.room.reasons | if . == [] then ["ok"] else . end)[]
            | "claude_account_room_reason{\($l),reason=\"\(.)\"} 1"),
        (rows("claude_account_five_hour_percent"; .five_hour)),
        (rows("claude_account_five_hour_resets_timestamp_seconds"; .five_hour_resets)),
        (rows("claude_account_resets_timestamp_seconds"; .resets)),
        (rows("claude_account_run_out_timestamp_seconds"; .run_out)),
        (rows("claude_account_live_sessions"; .live)),
        (rows("claude_account_working_cost"; .working_cost)),
        (rows("claude_account_burn_points_per_hour"; if .week_used == null then null else .burn end)),
        (rows("claude_account_sustain_points_per_hour"; .sustain)),
        (rows("claude_account_on_pace_idle_timestamp_seconds"; .on_pace_idle)),
        (rows("claude_account_on_pace_burn_timestamp_seconds"; .on_pace_burn)),
        # the fleet sum (`store fleet`); no burn or sustain line when no Claude account was summed
        ($fleet | (.rate // empty | "claude_fleet_session_rate_points_per_hour \(.)"),
            "claude_fleet_live_sessions \(.live)",
            (.burn // empty | "claude_fleet_burn_points_per_hour \(.)"),
            (.keeps // empty | "claude_fleet_sustain_points_per_hour \(.)"),
            # the allowance in force times what the pool sustains, and the sessions more it carries
            # (spare, the pace target of dispatch), so a surface shows them without a second formula
            (.allowed // empty | "claude_fleet_allowed_points_per_hour \(.)"),
            (.spare // empty | "claude_fleet_spare_sessions \(.)"),
            (.runs_out // empty | "claude_fleet_run_out_timestamp_seconds \(.)")),
        (rows("claude_account_cost_24h_usd"; .usd_24h)),
        (rows("claude_account_usd_used"; .usd_used)),
        (rows("claude_account_usd_budget"; .usd_max))' <<< "$rows" >> "$tmp" &&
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
# named fields are copied, so a key's secret and token hash never reach the file. Written to a temp
# file and renamed; a team or key list that cannot be read leaves the old snapshot and exits 1.
cmd_gateway() {
    local out="$CACHE/gateway.json" reader teams keys conf routing=null srcs tmp name kind ref reserve parent priority alias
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
    # One page of 100 keys covers the gateway many times over; a second page fails loudly rather
    # than show a Consumers table with keys missing.
    if jq -e '(.total_pages // 1) > 1 or (.total_count // 0) > ((.keys // []) | length)' <<<"$keys" >/dev/null 2>&1; then
        echo "claude-acct: gateway: more keys than one page (size=100); $out is unchanged" >&2; return 1
    fi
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
    # bounded: harness names, one per harness; gateway aliases and fallbacks from one config; a number, flag or timestamp
    if jq -n --slurpfile teams <(printf '%s\n' "$teams") --slurpfile keys <(printf '%s\n' "$keys") --argjson srcs "$srcs" --argjson routing "$routing" \
        --arg url "$(jq -r .gateway.url "$HARNESSES")" --arg conf "$conf" --argjson at "${CLAUDE_ACCT_NOW:-$(date +%s)}" '
        def budget: {spend, max_budget, blocked: (.blocked // false), budget_duration, budget_reset_at};
        ($teams[0] | if type == "array" then . else (.teams // .data // []) end) as $t
        | ($t | map({(.team_id): .team_alias}) | add // {}) as $alias
        | {at: $at, url: $url, config: (if $conf == "" then null else $conf end),
           teams: [$t[] | {alias: .team_alias, id: .team_id} + budget
                   + {priority: .metadata.priority, note: .metadata.note}],
           keys: [($keys[0].keys // [])[] | select(type == "object") | {alias: .key_alias, team: $alias[.team_id // ""]} + budget
                  + {models: (.models // []), consumer: .metadata.consumer, priority: .metadata.priority, note: .metadata.note}],
           sources: $srcs, aliases: $routing.aliases, fallbacks: $routing.fallbacks}' > "$tmp"; then
        mv "$tmp" "$out"
    else
        rm -f "$tmp"; echo "claude-acct: gateway: the answer was not the expected JSON; $out is unchanged" >&2; return 1
    fi
}

# room_source <name> [--json] -> the verdict of one source (a Claude account or a row of the sources
# file) as a sentence on stdout: "<name>: room, ..." and exit 0, or why not and exit 1 (2 when it cannot
# be read, 3 when no such source). A refused `parent` says which pool. --json prints the source's row
# instead (its room.reasons: agentctl-run refuses a headless call on some reasons only), same exit.
room_source() {
    local name="$1" json='' model='' row parent='' kind='' ref='' why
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
    # The model's own route: a spent deployment window refuses a start the key's budget admits.
    if [[ -n "$model" && "$kind" == litellm-* ]] && jq -e .room.ok <<< "$row" >/dev/null &&
        why=$(acct_route route-refused "$ref" "$model") && [[ -n "$why" ]]; then
        row=$(jq -c --arg w "$why" '.room += {ok: false, reason: "route", reasons: ((.room.reasons // []) + ["route"]), why: $w}' <<< "$row")
    fi
    # The route's pace: a window budget carries so many runs at the source's run_usd (store route-paced).
    local run_usd
    run_usd=$(jq -r '.run_usd // empty' <<< "$row")
    if [[ -n "$model" && -n "$run_usd" && "$kind" == litellm-* ]] && jq -e .room.ok <<< "$row" >/dev/null &&
        why=$(acct_route route-paced "$ref" "$model" "$name" "$run_usd") && [[ -n "$why" ]]; then
        row=$(jq -c --arg w "$why" '.room += {ok: false, reason: "route_pace", reasons: ((.room.reasons // []) + ["route_pace"]), why: $w}' <<< "$row")
    fi
    # The route's daily request cap: rpd requests since 00:00 UTC (store route-rpd); the count rides on the row.
    local rpd n
    rpd=$(jq -r '.rpd // empty' <<< "$row")
    if [[ -n "$model" && -n "$rpd" && "$kind" == litellm-* ]] && jq -e .room.ok <<< "$row" >/dev/null &&
        n=$(acct_route route-rpd "$model" "$rpd") && [[ -n "$n" ]]; then
        # bounded: a number, flag or timestamp
        row=$(jq -c --argjson n "$n" --arg m "$model" '.rpd_used = $n | if $n >= .rpd then .room += {ok: false, reason: "route_rpd",
            reasons: ((.room.reasons // []) + ["route_rpd"]),
            why: "\($n) requests on \($m) since 00:00 UTC, at its rpd of \(.rpd); it takes starts again after midnight UTC"} else . end' <<< "$row")
    fi
    if [[ -n "$json" ]]; then jq -c . <<< "$row"
    else jq -r '"\(.name): " + (if .room.ok then "room, \(.week_used // 0 | floor)% of its window used"
        + (if .usd_max != null then " ($\(.usd_used * 100 | round / 100) of $\(.usd_max | floor))" else "" end)
        + (if .rpd_used != null then ", \(.rpd_used) of its rpd \(.rpd) requests today" else "" end)
        else .room.why end)' <<< "$row"
    fi
    jq -e '.room.ok' <<< "$row" >/dev/null && return 0
    [[ "$(jq -r .room.reason <<< "$row")" == unread ]] && return 2
    return 1
}

# room [--json]: where an automatic start may go. Only automatic starts ask this: `cl`, a running
# session and a hand start are never refused. The verdict is each usage row's `room` object, written
# once in usage_json; this picks the best account whose room is ok and says why when none is. --json
# prints the same answer for readers: {pick (that account's name, or null), why (the refusal
# sentence, or null), accounts (every account's name, dir, state, rank, live and room), sources (every
# row of the sources file, the same fields with its kind: fleet-dispatch routes over them), fleet
# (the fleet sum's keeps, rate, burn, working_cost and spare, and carries: the working Opus sessions the
# accounts sustain at pace, null unread; spare is fleet-dispatch's pace target)}.
cmd_room() {
    local all rows json=0 pick pdir pline unread closest cwhy within why=''
    case "${1:-}" in
        "") ;;
        --json) json=1 ;;
        --source) shift; room_source "${1:?usage: claude-acct room --source <name> [--model <gateway model>] [--json]}" "${@:2}"; return ;;
        *) echo "usage: claude-acct room [--json | --source <name> [--model <gateway model>] [--json]]" >&2; return 3 ;;
    esac
    # Only --json has a reader for the sources; the sentence is about the accounts alone.
    if (( json )); then all=$(all_json nospend | jq -s .); else all=$(usage_json nospend | jq -s .); fi
    rows=$(jq '[.[] | select(.kind == "claude")]' <<< "$all")
    # One read: the best account with room, whether one is unread, and the account a refused start
    # would fall back to (pick's best) with its own why and clock (tail: the RUNS-OUT or RESETS column
    # of status, from the same row). `within` adds, in rank order, every other account refused while
    # within its weekly pace (its live sessions, 5h window or max_live alone): a committed account
    # ranks behind every paced one, so naming the closest alone hid why a mostly unused week was
    # refused. Only a committed one carries the week clock, which is what refuses it. \x1f, not a
    # tab: read collapses a run of tabs, so an empty field would shift the rest.
    # bounded: a number, flag or timestamp
    IFS=$'\x1f' read -r pick pdir pline unread closest cwhy within < <(jq -r --argjson now "${CLAUDE_ACCT_NOW:-$(date +%s)}" '
        def at: if . - $now > 518400 then strflocaltime("%m-%d %H:%M") else strflocaltime("%a %H:%M") end;
        def tail: if .run_out != null then ", runs out \(.run_out | at) at this rate"
                  elif .resets != null then ", lasts to its reset \(.resets | at)" else "" end;
        ([.[] | select(.room.ok)] | sort_by(.rank) | first) as $p
        | ([.[] | select(.state != "unread")] | sort_by(.rank) | first) as $c
        | [($p.name // ""), ($p.dir // ""),
           ($p // {} | "\(.name) (\(.week_used // "?")% of its week, \(.week_gone // "?" | if type == "number" then floor else . end)% gone)"),
           any(.[]; .state == "unread"), ($c.name // ""), ($c // {} | if .room == null then "" else .room.why + tail end),
           ([.[] | select(.state != "unread" and .name != $c.name and (.room.ok | not)
                          and (.room.reasons - ["committed", "five_hour", "max_live"]) == [])]
            | sort_by(.rank)
            | map("; \(.name) is within its weekly pace but \(.room.why)\(if .room.reason == "committed" then tail else "" end)")
            | join(""))]
        | map(tostring) | join("\u001f")' <<< "$rows")
    if [[ -n "$pick" ]]; then :
    elif [[ "$unread" == true ]]; then why="no account has room and one cannot be read"
    elif [[ -z "$closest" ]]; then why="no account has room under its weekly pace and after its working sessions"
    else
        # Name the account a start would fall back to and why room refused it, from its own row: "no
        # account has room" alone read as every account being full (2026-11-05).
        why="no account has room; $closest is the closest, $cwhy$within"
    fi
    if (( json )); then
        # bounded: a number, flag or timestamp
        jq --arg p "$pick" --arg w "$why" --argjson fleet "$(acct_store fleet --now "${CLAUDE_ACCT_NOW:-$(date +%s)}" <<< "$all")" '{pick: (if $p == "" then null else $p end), why: (if $w == "" then null else $w end),
            accounts: [.[] | select(.kind == "claude") | {name, dir, state, rank, live, week_used, week_gone, five_hour, room}],
            sources: [.[] | select(.kind != "claude") | {name, kind, state, rank, live, max_live, max_live_basis, alert, week_used, week_gone, room}],
            fleet: ($fleet | {keeps, rate, burn, working_cost, spare, carries: (if .keeps != null and (.rate // 0) > 0 then (.keeps / .rate | floor) else null end)})}' <<< "$all"
    elif [[ -n "$pick" ]]; then
        echo "claude-acct: room on $pline" >&2
        printf '%s\n' "$pdir"
    else
        echo "claude-acct: $why" >&2
    fi
    [[ -n "$pick" ]] && return 0
    [[ "$unread" == true ]] && return 2
    return 1
}

# models <source>: the ids the source's key may call, one a line, from the gateway's /v1/models (ladder-scout's catalog).
cmd_models() {
    local name="${1:?usage: claude-acct models <source>}" kind='' ref='' out
    IFS=$'\037' read -r _ kind ref _ < <(sources 2>/dev/null | awk -F'\037' -v n="$name" '$1 == n')
    if [[ "$kind" != litellm-key ]]; then
        echo "claude-acct: no litellm-key source '$name' in $SRC_CONF" >&2
        return 3
    fi
    out=$(acct_route gateway-get "$ref" /v1/models | jq -r '.data | map(.id) | .[]') || {
        echo "claude-acct: could not read $name's models from the gateway" >&2
        return 1
    }
    [[ -z "$out" ]] || printf '%s\n' "$out"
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

# check pace's input: {pool, rows}, the Claude pool's runs_out step (`store fleet`) and each row's
# unread and over-pace reasons. Non-zero when the rows or the pool sum cannot be read, never a quiet null.
pace_rows() {
    local now="${CLAUDE_ACCT_NOW:-$(date +%s)}" all fleet pool
    all=$(all_json nospend) || return 1
    fleet=$(acct_store fleet --now "$now" <<< "$all") || return 1
    pool=$(jq -c .runs_out <<< "$fleet") || return 1
    # bounded: the runs_out step, a few scalars or null
    jq -sc --argjson out "$pool" '{pool: $out, rows: [.[] | {name, unread: (.state == "unread" and .kind != "claude"),
            over: (if .alert and .kind != "claude" then [(.room.reasons // [])[] | select(. == "pace" or . == "reserve" or . == "capped")] else [] end)}]}' <<< "$all"
}

# check pace's input: {pool, rows}, the Claude pool's runs_out step (`store fleet`) and each row's
# unread and over-pace reasons. Non-zero when the rows or the pool sum cannot be read, never a quiet null.
pace_rows() {
    local now="${CLAUDE_ACCT_NOW:-$(date +%s)}" all fleet pool
    all=$(all_json nospend) || return 1
    fleet=$(acct_store fleet --now "$now" <<< "$all") || return 1
    pool=$(jq -c .runs_out <<< "$fleet") || return 1
    # bounded: the runs_out step, a few scalars or null
    jq -sc --argjson out "$pool" '{pool: $out, rows: [.[] | {name, unread: (.state == "unread" and .kind != "claude"),
            over: (if .alert and .kind != "claude" then [(.room.reasons // [])[] | select(. == "pace" or . == "reserve" or . == "capped")] else [] end)}]}' <<< "$all"
}

# check usage: can every account be read? A failed read sends every start to the default account
# without a word, which is how the 2026-10-30 API change went two days unseen. `check tokens` is the
# binary's own (the fleet crate's src/acct/token.rs) and never reaches here.
cmd_check() {
    local rows
    case "${1:-}" in
        usage)
            # TTL=0 in the subshell: every account is read live, so a read that fails now trips even
            # while an earlier success is still cached (the cache is for starts, not for this judge)
            rows=$(TTL=0; usage_json nospend | jq -s .)
            jq -r 'map(select(.state == "unread") | .name) as $bad |
                if ($bad | length) > 0 then "cannot read usage of \($bad | join(", "))"
                else "usage read on \(length) accounts" end' <<< "$rows"
            [[ "$(jq 'any(.state == "unread")' <<< "$rows")" == false ]] ;;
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
            rows=$(pace_rows) || return 2
            jq -r '.pool as $out | .rows | (map(select(.unread) | .name)) as $u | (map(select(.over != [])) | map("\(.name) \(.over | join("+"))")) as $o
                | if length == 0 then "no sources read"
                  elif $u == [] and $o == [] and $out == null then "every source on pace (\(length) sources)"
                  else [if $u != [] then "unread: \($u | join(", "))" else empty end,
                        if $out != null then "the Claude accounts run into the reserve \($out | strflocaltime("%a %H:%M")), before the resets" else empty end,
                        if $o != [] then "over pace: \($o | join(", "))" else empty end] | join("; ") end' <<< "$rows"
            # no row at all is nothing read, never a quiet green
            [[ "$(jq '.pool == null and (.rows | length > 0 and all(.unread == false and .over == []))' <<< "$rows")" == true ]] ;;
        underuse)
            # The other side of pace: a plan source (Codex) whose week resets within UNDERUSE_HOURS
            # with its use UNDERUSE_GAP_PCT or more points under the week gone loses that use at the
            # reset. Names the sources to judge (default every paced source); an unread one is
            # check pace's, and a name not in the sources is nothing read, never a quiet green.
            local hours gap now="${CLAUDE_ACCT_NOW:-$(date +%s)}"
            hours=$(settings_get pace.UNDERUSE_HOURS); gap=$(settings_get pace.UNDERUSE_GAP_PCT)
            [[ -n "$hours" && -n "$gap" ]] || return 2
            shift
            # bounded: a number, flag or timestamp
            rows=$(all_json nospend | jq -s --argjson now "$now" --argjson hours "$hours" --argjson gap "$gap" --args '
                ($ARGS.positional) as $want
                | [.[] | select(.kind != "claude" and .paced and (($want == []) or (.name as $n | $want | index($n))))] as $rs
                | {missing: [$want[] | select(. as $n | $rs | map(.name) | index($n) | not)],
                   under: [$rs[] | select(.state != "unread" and .resets != null and .week_used != null and .week_gone != null
                       and (.resets - $now) <= $hours * 3600 and (.week_gone - .week_used) >= $gap)
                     | "\(.name) \(.week_used | floor)% used, \(.week_gone | floor)% of its week gone, resets in \((.resets - $now) / 3600 | floor)h"],
                   n: ($rs | length)}' "$@")
            jq -r 'if .missing != [] then "not a paced source: \(.missing | join(", "))"
                elif .n == 0 then "no sources read"
                elif .under != [] then "under-used near its reset: \(.under | join("; "))"
                else "no source under-used near its reset (\(.n) sources)" end' <<< "$rows"
            [[ "$(jq '.missing == [] and .n > 0 and .under == []' <<< "$rows")" == true ]] ;;
        *) echo "usage: claude-acct check usage|pace|underuse|tokens [source...]" >&2; return 2 ;;
    esac
}
