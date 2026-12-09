# shellcheck shell=bash
# claude-acct lib/usage.sh: Reading every usage source (Claude rate limits, Codex, agy, the gateway routes and budgets) into usage_json and ranking the accounts (scores, best).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# usage_probe -> fetch's 1-token call, whose answer's headers carry the plan's windows. Its model is
# harnesses.json models.claude.haiku, the one home of the model ids; a file without it is no call.
usage_probe() {
    jq -ce '.models.claude.haiku | strings | {model: ., max_tokens: 1,
        system: "You are Claude Code, Anthropic'"'"'s official CLI for Claude.", messages: [{role: "user", content: "hi"}]}' \
        "$HARNESSES" 2>/dev/null
}

# source_host <name> -> the host that reads the source, when the row's host= names hosts that are not this
# one: the first it names. Nothing when this host reads it, or the row names no host.
source_host() {
    [[ -f "$SRC_CONF" ]] || return 0
    awk -v me="${CLAUDE_ACCT_HOST:-${HOSTNAME%%.*}}" -v n="$1" '
        /^[ \t]*#/ || NF < 3 || $1 != n { next }
        { for (i = 4; i <= NF; i++) if ($i ~ /^host=/) { h = substr($i, 6); if (index("," h ",", "," me ",") == 0) { split(h, a, ","); print a[1] } exit } }' "$SRC_CONF"
}

# read_remote <host> <name> -> the source's usage JSON as its host reads it: `claude-acct usage-source` there,
# over fleet_host_run, told it is <host> so it reads the row itself. A host= row's login (agy, codex) is on its
# host only, and the fleet lease holder paces the runs it places there wherever it runs: razer-laptop holding
# the lease read no agy row, so the agy trainee lanes stood shut from 2026-12-02 (ar-7623). The call is bounded
# there (CLAUDE_ACCT_REMOTE_TIMEOUT, 45 s: past agy's own 30), and a host that did not answer (ssh 255, or that
# bound) is remembered for TTL ($CACHE/host-<host>.failed), so its rows cost one wait a TTL, not one each a call.
read_remote() {
    local out rc=0 failed="$CACHE/host-$1.failed"
    if [[ -f "$failed" ]] && (( $(date +%s) - $(stat -c %Y "$failed") < TTL )); then
        echo "claude-acct: $2: its host $1 did not answer $(( $(date +%s) - $(stat -c %Y "$failed") )) s ago (exit $(cat "$failed")); asked again after ${TTL} s" >&2
        return 1
    fi
    declare -F fleet_host_run >/dev/null || . "$ACCT_BIN/../lib/fleet-hosts.sh" ||
        { echo "claude-acct: $2: no fleet-hosts.sh, so its host $1 cannot be asked" >&2; return 1; }
    out=$(fleet_host_run "$1" timeout -k 5 "${CLAUDE_ACCT_REMOTE_TIMEOUT:-45}" env CLAUDE_ACCT_HOST="$1" claude-acct usage-source "$2") || rc=$?   # mechanism: a guard past agy's own bound
    if (( rc == 255 || rc == 124 )) && mkdir -p "$CACHE"; then echo "$rc" > "$failed"; fi
    if (( rc != 0 )) || ! jq -e 'type == "object"' <<< "$out" >/dev/null 2>&1; then
        echo "claude-acct: $2: its host $1 did not read it (exit $rc; host= in $SRC_CONF)" >&2; return 1
    fi
    printf '%s\n' "$out"
}

# sources -> "name US kind US ref US reserve US max_live US parent US alert US priority US run_usd US basis US rpd" per line of the
# sources file, max_live the computed cap (cap_of) and basis how it was reached. Each cap is the setting
# source.<name>.<opt>: a live override of one (SOURCE_OVERRIDES, `source.<name>.<opt>=<value>` words read
# once at start) is laid after the line's own tokens, so it wins. alert is on for a source the one setting
# source.ALERT names (SOURCE_ALERT, read once at start: all, none or a list of names), else off; a name in it
# that is no source is named on stderr. A line that cannot be read says so on stderr and is skipped, so a typo
# never becomes a silent row.
sources() {
    [[ -f "$SRC_CONF" ]] || return 0
    local name kind ref opts opt reserve max_live parent alert priority rpm run_rpm run_usd rpd basis seen='' alerts=${SOURCE_ALERT// /}
    while read -r name kind ref opts; do
        [[ -z "$name" || "$name" == \#* ]] && continue
        if [[ ! "$name" =~ ^[A-Za-z0-9_-]+$ || -z "$kind" || -z "$ref" ]]; then
            echo "claude-acct: $SRC_CONF: skipped '$name $kind $ref': want name kind ref" >&2; continue
        fi
        if accounts | cut -d$'\037' -f1 | grep -qxF -- "$name"; then
            echo "claude-acct: $SRC_CONF: $name is also an account; skipped" >&2; continue
        fi
        if [[ " $seen " == *" $name "* ]]; then
            echo "claude-acct: $SRC_CONF: $name is listed twice; the later line is skipped" >&2; continue
        fi
        seen+=" $name"
        reserve='' max_live='' parent='' alert=off priority='' rpm='' run_rpm='' run_usd='' rpd=''
        for opt in ${SOURCE_OVERRIDES:-}; do [[ "$opt" != "source.$name."* ]] || opts+=" ${opt#"source.$name."}"; done
        for opt in $opts; do
            case "$opt" in
                host=*) ;;   # where the row is read (source_host), not a cap
                reserve=*) reserve=${opt#reserve=} ;;
                max_live=*) max_live=${opt#max_live=} ;;
                rpm=*) rpm=${opt#rpm=} ;;
                run_rpm=*) run_rpm=${opt#run_rpm=} ;;
                run_usd=*) run_usd=${opt#run_usd=} ;;
                rpd=*) rpd=${opt#rpd=} ;;
                parent=*) parent=${opt#parent=} ;;
                priority=must|priority=low) priority=${opt#priority=} ;;
                *) echo "claude-acct: $SRC_CONF: $name: unknown option '$opt'" >&2 ;;
            esac
        done
        [[ -z "$reserve" || "$reserve" =~ ^[0-9]+(\.[0-9]+)?$ ]] || { echo "claude-acct: $SRC_CONF: $name: reserve is not a number" >&2; reserve=''; }
        [[ -z "$max_live" || "$max_live" =~ ^[0-9]+$ ]] || { echo "claude-acct: $SRC_CONF: $name: max_live is not a whole number" >&2; max_live=''; }
        [[ -z "$rpd" || "$rpd" =~ ^[1-9][0-9]*$ ]] || { echo "claude-acct: $SRC_CONF: $name: rpd is not a whole number over 0" >&2; rpd=''; }
        [[ -z "$rpd" || "$kind" == litellm-* ]] || { echo "claude-acct: $SRC_CONF: $name: rpd caps a gateway route, so a $kind source has none" >&2; rpd=''; }
        [[ -z "$run_usd" || "$run_usd" =~ $NUM_RE && ! "$run_usd" =~ ^0*\.?0*$ ]] || { echo "claude-acct: $SRC_CONF: $name: run_usd is not a number over 0" >&2; run_usd=''; }
        [[ ",$alerts," != *",all,"* && ",$alerts," != *",$name,"* ]] || alert=on
        IFS=$'\t' read -r max_live basis < <(cap_of "$name" "$max_live" "$rpm" "$run_rpm")
        printf '%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\037%s\n' "$name" "$kind" "${ref/#\~/$HOME}" "$reserve" "$max_live" "$parent" "$alert" "$priority" "$run_usd" "$basis" "$rpd"
    done < "$SRC_CONF"
}

# alert_ready: exit 0 when source.ALERT was read, naming on stderr each name in it that is no source (a
# typo); exit 1 naming why when unread, so check pace reads unknown instead of a quiet green.
alert_ready() {
    [[ -n "$SOURCE_ALERT" ]] || { echo "claude-acct: check pace: source.ALERT is unreadable, so no source can be told over pace" >&2; return 1; }
    local names name want
    names=" $(sources | cut -d $'\037' -f1 | tr '\n' ' ')"
    IFS=, read -ra want <<< "${SOURCE_ALERT// /}"
    for name in "${want[@]}"; do
        [[ "$name" == all || "$name" == none || "$names" == *" $name "* ]] || echo "claude-acct: source.ALERT names $name, which is no source in $SRC_CONF" >&2
    done
    return 0
}

# cap_of <name> <max_live> <rpm> <run_rpm> -> "max_live TAB basis": the source's live cap, the lower of max_live
# and rpm / run_rpm rounded down (1 at least: a run that alone draws past the limit still runs, the provider
# slows it), and the words saying which bound set it; both empty with neither. An rpm without its run_rpm, or
# one that is not a number over 0, is named on stderr and left out.
cap_of() {
    local by_rpm=''
    if [[ -n "$3$4" ]]; then
        if [[ "$3" =~ $NUM_RE && "$4" =~ $NUM_RE ]] && awk -v a="$3" -v b="$4" 'BEGIN { exit !(a > 0 && b > 0) }'; then
            by_rpm=$(runs_in "$3" "$4")
        else
            echo "claude-acct: $SRC_CONF: $1: rpm and run_rpm are both numbers over 0, or neither is set; the rpm cap is left out" >&2
        fi
    fi
    if [[ -n "$by_rpm" ]] && { [[ -z "$2" ]] || (( by_rpm < $2 )); }; then
        printf '%s\t%s rpm over %s a run\n' "$by_rpm" "$3" "$4"
    elif [[ -n "$2" ]]; then printf '%s\tmax_live\n' "$2"
    else printf '\t\n'; fi
}

# runs_in <total> <per run> -> the whole runs the total carries, 1 at least: the rpm cap (cap_of) and a
# priced route's starts a window (route_paced).
runs_in() { awk -v a="$1" -v b="$2" 'BEGIN { n = int(a / b); print (n < 1 ? 1 : n) }'; }

# rows_in -> "name US kind US ref US reserve US max_live US parent US alert US priority US run_usd US basis US rpd" for every row usage_json reads:
# the Claude accounts (kind claude, ref their dir), then the sources when USAGE_SOURCES=1
rows_in() {
    local name dir row
    while IFS=$'\037' read -r name dir; do
        usage_wants "$name" || continue
        printf '%s\037claude\037%s\037\037\037\037\037\037\037\037\n' "$name" "$dir"
    done < <(accounts)
    if [[ "${USAGE_SOURCES:-0}" == 1 ]]; then
        while IFS= read -r row; do
            usage_wants "${row%%$'\037'*}" && printf '%s\n' "$row"
        done < <(sources)
    fi
    return 0
}

# usage_wants <name> -> 0 when USAGE_ONLY (space-separated names) is unset or names it, so a verdict
# for one source reads that source and its parent, not every account's token and every key's gateway.
usage_wants() { [[ -z "${USAGE_ONLY:-}" ]] || [[ " $USAGE_ONLY " == *" $1 "* ]]; }

# fetch <name> -> usage JSON on stdout, in the usage endpoint's shape; exit 0 = fresh data, 1 = unread.
# Read with the account's setup token. The usage endpoint refuses that token (403, the rbw entry's
# usage_endpoint note), but every call on it answers with the plan's windows in its
# anthropic-ratelimit-unified-* headers, so one 1-token call reads them. The call must look like
# Claude Code's own (its system line and user agent): any other is refused 429 with no headers.
# A call refused at the limit still carries them, so only the headers are read.
# No token is no call: acct_token's own line (rbw locked) passes through, so a failed read names its
# fix and is not taken for a refused probe (2026-11-19: `rbw config set` stopped the agent).
fetch() {
    local name="$1" cache="$CACHE/$1.json" token ver tmp hdrs probe
    if [[ -s "$cache" ]] && (( $(date +%s) - $(stat -c %Y "$cache") < TTL )); then
        cat "$cache"
        return 0
    fi
    token=$(acct_token "$name") || return 1
    probe=$(usage_probe) || {
        printf 'claude-acct: %s usage read failed: %s names no models.claude.haiku for the probe\n' "$name" "$HARNESSES" >&2
        return 1
    }
    ver=$(claude --version 2>/dev/null | awk '{print $1}')
    mkdir -p "$CACHE"
    tmp=$(mktemp "$CACHE/.$name.XXXXXX")
    # The header goes in on stdin (-K -): argv is readable by every process on the machine.
    hdrs=$(printf 'header = "Authorization: Bearer %s"\n' "$token" |
        curl -sS -m 10 -K - -D - -o /dev/null "$MESSAGES_URL" \
            -H "anthropic-version: 2023-06-01" -H "anthropic-beta: oauth-2025-04-20" \
            -H "User-Agent: claude-cli/${ver:-2} (external, cli)" -H "x-app: cli" \
            -H "content-type: application/json" -d "$probe" 2>/dev/null)
    if ratelimit_usage <<<"$hdrs" > "$tmp"; then
        mv "$tmp" "$cache"
        cat "$cache"
        return 0
    fi
    rm -f "$tmp"
    # say why, so a refused probe (no headers) and a dead network do not read alike
    printf "claude-acct: %s usage read failed: %s\n" "$name" "$(head -n 1 <<<"$hdrs" | tr -d "\r" | grep . || echo "no answer")" >&2
    return 1
}

# ratelimit_usage < response headers -> {five_hour, seven_day, reached}: each window's utilization
# (a fraction in the header, a percent here) and resets_at (ISO), null when its header is absent;
# reached when the plan refuses calls now. Exits non-zero (jq -e) with no weekly window.
ratelimit_usage() {
    tr -d '\r' | jq -Rnce '
        [inputs | capture("^anthropic-ratelimit-unified-(?<k>[^:]+):\\s*(?<v>.*)$"; "i")
         | {key: (.k | ascii_downcase), value: .v}] | from_entries as $h
        | def win($w): if $h["\($w)-utilization"] == null then null
              else {utilization: ($h["\($w)-utilization"] | tonumber * 1000 | round / 10),
                    resets_at: ($h["\($w)-reset"] | if . == null then null else tonumber | todate end)} end;
        {five_hour: win("5h"), seven_day: win("7d"), reached: ($h.status == "rejected")}
        | select(.seven_day != null)'
}

# read_codex <sessions dir> -> the plan's rate limits from the newest rollout with a windowed record:
# every token_count event carries them as of that call, and Codex has no usage endpoint to ask. Only
# the plan's own limit counts (limit_id "codex", or none in older rollouts); Codex also logs records
# with no window (limit_id "premium"), often last, so each file is read from its end for the newest
# record with a window; a line that does not parse (a rollout mid-write) is skipped. Only rollouts
# written within the week ($WEEK) of now are read, newest first, until one has a window: no window
# outlives a week, so an older reading is unused anyway, and no rollout in the week reads as unused
# (idle). Rollouts in the week that carry neither a reading nor a refusal read as unread.
# A run refused at the usage limit ends with error codex_error_info "usage_limit_exceeded" and logs
# only a windowless record. Every rollout of the week is searched for refusals, since a concurrent
# run can write after one, and the newest is held against the reading by time: when it is newer,
# the window that can reset soonest after it (its logged reset, or the refusal plus the window's
# length when that reset had already passed) reads full and reached until then, and a run after
# that is the probe. With no reading in the week a refusal holds the shortest window Codex logs
# (5h); a refusal with no time reads unread.
# A window is named by its length, never its slot: Plus logs the 5h window as primary and the week
# as secondary, Pro logs the week as primary and no 5h window at all. Up to 6h is the 5h window and
# 10000-10200 minutes the week (rollouts log 10080 and 10081); any other length, or none, makes the
# source unread, so it blocks instead of being paced on a guess.
# A window whose reset has passed reads as unused, with no reset until a rollout says when.
# codex_refusal < rollout paths, one a line -> the epoch of the newest usage_limit_exceeded refusal in
# them, null when none, "undated" when one carries no time. The one reader of a refusal's record.
codex_refusal() {
    { xargs -r -d '\n' grep -h -F '"usage_limit_exceeded"' -- || true; } |
        jq -nR '[inputs | fromjson? | objects
                 | select(((.payload.error? | objects | .codex_error_info) // null) == "usage_limit_exceeded")
                 | .payload.completed_at // (.timestamp // "" | .[:19] + "Z" | fromdateiso8601?) // "undated"]
                | if any(.[]; . == "undated") then "undated" else max end'
}

read_codex() {
    local now="${CLAUDE_ACCT_NOW:-$(date +%s)}" found mt f reading refused
    [[ -d "$1" ]] || { echo "claude-acct: codex: no sessions dir $1" >&2; return 1; }
    found=$(find "$1" -name 'rollout-*.jsonl' -newermt "@$((now - WEEK))" -printf '%T@ %p\n') ||
        { echo "claude-acct: codex: cannot list $1" >&2; return 1; }
    if [[ -z "$found" ]]; then
        echo '{"plan":null,"five_hour":null,"seven_day":{"utilization":0,"resets_at":null},"paced":true,"reached":false}'
        return 0
    fi
    found=$(sort -rn <<< "$found")
    # Newest file first, each from its end, each behind an "@<mtime>" line that dates a record with
    # no timestamp. A torn last line gets its newline first, or tac glues it to the record before.
    # jq stops at the first reading; the writers upstream then die of the closed pipe, not a failure.
    reading=$({ while read -r mt f; do
                    printf '@%s\n' "${mt%.*}"
                    if [[ -n "$(tail -c1 -- "$f")" ]]; then { cat -- "$f"; echo; } | tac; else tac -- "$f"; fi || break
                done <<< "$found" | grep -E '^@|"rate_limits"' || true; } |
        jq -ncR 'def stamp: .[:19] + "Z" | fromdateiso8601?;
            first(foreach inputs as $l (0; if $l | startswith("@") then $l[1:] | tonumber else . end;
                . as $m | $l | select(startswith("@") | not) | fromjson? | objects | (.timestamp // "") as $ts
                | .payload.rate_limits? | objects | select((.limit_id // "codex") == "codex")
                | select(.primary or .secondary) | {r: ., at: (($ts | stamp) // $m)})) // null') || return 1
    refused=$(cut -d' ' -f2- <<< "$found" | codex_refusal) || return 1
    [[ "$refused" == '"undated"' ]] && { echo "claude-acct: codex: a refusal with no time under $1" >&2; return 1; }
    # bounded: a number, flag or timestamp
    jq -cn --argjson now "$now" --argjson read "$reading" --argjson refused "$refused" --arg dir "$1" '
        def win(w): if w == null then null
            elif (w.resets_at // 0) <= $now then {utilization: 0, resets_at: null}
            else {utilization: w.used_percent, resets_at: (w.resets_at | todate)} end;
        def name(w): w.window_minutes as $m
            | if $m == null then null elif $m <= 360 then "five_hour"
              elif $m >= 10000 and $m <= 10200 then "seven_day" else null end;
        def named(ws; n): ws | map(select(name(.) == n)) | max_by(.used_percent);
        def fail(m): "claude-acct: codex: \(m)\n" | halt_error(1);
        ($read.r // null) as $r
        # the refusal that came after the reading, if one did
        | (if $refused != null and ($read == null or $refused > $read.at) then $refused else null end) as $t
        # when a window can next reset after the refusal at $t
        | def after: if (.resets_at // 0) > $t then .resets_at else $t + .window_minutes * 60 end;
        if $r == null then
            if $t == null then fail("no reading or refusal in the rollouts of the last week under \($dir)")
            elif $t + 300 * 60 > $now then {plan: null, five_hour: null, seven_day: null, paced: true, reached: true}
            else {plan: null, five_hour: null, seven_day: {utilization: 0, resets_at: null}, paced: true, reached: false} end
        else [$r.primary, $r.secondary] | map(select(. != null)) as $ws
        | if any($ws[]; name(.) == null) then
            fail("a window of unknown length \([$ws[].window_minutes] | tojson) minutes in a rollout under \($dir)")
          else (if $t == null then null else $ws | map(after) | min end) as $hold
            | (if $hold == null then $ws
               else $ws | map(if after == $hold then .used_percent = 100 | .resets_at = $hold else . end) end) as $held
            | {plan: $r.plan_type, five_hour: win(named($held; "five_hour")),
               seven_day: win(named($held; "seven_day")), paced: true,
               reached: (($r.rate_limit_reached_type != null
                          and ($ws | map(.resets_at | select(. != null)) | min // 0) > $now)
                         or ($hold != null and $hold > $now))}
          end
        end'
}

# read_agy <bucket stem> -> one AI Pro quota group from `agy -p /usage` (a slash command: no model
# call, no quota). It lists groups of buckets, each with an id, a window (weekly or 5h), the
# remaining_fraction and its reset_time; the source's buckets are those whose id is <stem>-<window>
# (gemini: gemini-weekly and gemini-5h). A logged-out agy waits for a login instead of failing, so the
# call is bounded (CLAUDE_ACCT_AGY_TIMEOUT, 30 s: it answers in about 4), and a failed read is
# remembered for TTL ($CACHE/agy-<stem>.failed), so a logged-out agy costs one wait per TTL, not one
# per status call. No weekly bucket of the stem, a window of another name, a bucket with no number
# left, or an answer that is not SUCCESS makes the source unread, so it blocks rather than being
# paced on a guess. A bucket at 0 remaining reads reached.
read_agy() {
    local out rc=0 failed="$CACHE/agy-$1.failed"
    if [[ -f "$failed" ]] && (( $(date +%s) - $(stat -c %Y "$failed") < TTL )); then
        echo "claude-acct: agy: $(cat "$failed") (read $(( $(date +%s) - $(stat -c %Y "$failed") )) s ago; retried after ${TTL} s)" >&2
        return 1
    fi
    mkdir -p "$CACHE" || return 1
    out=$(cd "$CACHE" &&
        timeout -k 5 "${CLAUDE_ACCT_AGY_TIMEOUT:-30}" "${CLAUDE_ACCT_AGY:-agy}" --output-format json -p /usage </dev/null 2>/dev/null) || rc=$?
    if (( rc != 0 )); then
        printf '/usage failed or timed out (exit %s): not logged in, or not installed' "$rc" > "$failed"
    elif ! out=$(jq -cn --slurpfile u <(printf '%s\n' "$out") --arg stem "$1" '
        def fail(m): "\(m)" | halt_error(1);
        def win: {utilization: ((1 - .remaining_fraction) * 1000 | round / 10), resets_at: .reset_time};
        if $u[0].status != "SUCCESS" then fail("/usage answered \($u[0].status // "nothing"): \($u[0].error // "")") else . end
        | [$u[0].command.data.groups[]?.buckets[]? | select(.window as $w | .id == "\($stem)-\($w)")] as $b
        | if all($b[]; .window != "weekly") then fail("no bucket \($stem)-weekly in /usage")
          elif any($b[]; .window != "weekly" and .window != "5h") then fail("a window of unknown name \([$b[].window] | tojson) in \($stem)")
          elif any($b[]; .remaining_fraction | type != "number") then fail("a bucket of \($stem) with no remaining_fraction")
          else {plan: null, five_hour: ($b | map(select(.window == "5h")) | first | if . == null then null else win end),
                seven_day: ($b | map(select(.window == "weekly")) | first | win),
                paced: true, reached: any($b[]; .remaining_fraction <= 0)} end' 2>"$failed"); then
        [[ -s "$failed" ]] || echo "/usage answered no JSON" > "$failed"
    else
        rm -f "$failed"; printf '%s\n' "$out"; return 0
    fi
    echo "claude-acct: agy: $(cat "$failed")" >&2
    return 1
}

# gateway_curl <key file> <path> [curl args] -> the gateway's answer to that key. The key goes in on
# stdin, off the process list.
gateway_curl() {
    local url key file=$1 path=$2
    shift 2
    url=$(jq -er '.gateway.url' "$HARNESSES" 2>/dev/null) && key=$(cat "$file" 2>/dev/null) || return 1
    curl -sS -m 10 -K - "$@" "$url$path" <<< "header = \"Authorization: Bearer $key\"" 2>/dev/null
}

# gateway_get <key file> <path> -> the gateway's JSON for that key.
gateway_get() { gateway_curl "$1" "$2" -f; }

# gateway_refused <key file> <model> <team|key> -> the spend the gateway refuses this key at for that
# budget, nothing while it admits it. The gateway enforces a counter it publishes nowhere: on
# 2026-11-08 it refused at $380 with /team/info at $204, so a refusal is its only reader, and
# count_tokens passes the same check and bills nothing. The model is one the key may call, or the
# refusal would be about the model.
gateway_refused() {
    local body re='Budget has been exceeded! '
    [[ -n "$2" ]] || { echo "claude-acct: ${1##*/}: no model to run the budget probe with; the spend is the recorded one" >&2; return 0; }
    [[ "$3" == team ]] && re+='Team=[^ ]+ '
    re+='Current cost: ([0-9]+(\.[0-9]+)?([eE][+-]?[0-9]+)?),'
    body=$(gateway_curl "$1" /v1/messages/count_tokens -X POST -H 'content-type: application/json' \
        -d "$(jq -nc --arg m "$2" '{model: $m, messages: [{role: "user", content: "x"}]}')")
    if [[ "$body" =~ $re ]]; then
        printf '%s' "${BASH_REMATCH[1]}"
    elif [[ "$body" != *'Budget has been exceeded'* && ( -z "$body" || "$body" == *'"error"'* ) ]]; then
        echo "claude-acct: ${1##*/}: the budget probe could not tell; the spend is the recorded one" >&2
    fi
}

# route_refused <key file> <model> -> why the gateway refuses that model's route now, nothing while it
# admits it or cannot say. A deployment budget (litellm_params max_budget per budget_duration, which
# /v1/model/info shows the key) is the router's, not the key's: /key/info never carries it and
# count_tokens skips the router, so a run past it retried "No deployments available - crossed budget"
# while room said ok (ar-165, 2026-11-18: go (glm-5.3) at $3.05 of $2.85 per 5h, its key at $13.85 of
# $68.80). Only a route with a budget_duration, or one the gateway sheds now (route_shed), is probed,
# with one completion capped at 1 token: the router refuses it before any call when the window is spent,
# the upstream answers 429 while it rate-limits the route, and it bills a few tokens when neither.
# A plan's own window refusal ("usage limit reached (monthly, resets in 13d 5h)", OpenCode Go's
# GoUsageLimitError) refuses on any route probed (budgeted or shed): it is no passing 429, and the gateway's
# budgets mirror only Go's 5h window, so a spent month read as room and dispatch ran 24 go runs into
# it on 11-27 and 11-28 (ar-4225).
# The verdict is cached for TTL like a source's reading, so a pass's retries send one probe. A plan's
# window refusal is held until the reset it names (the epoch in <cache>.until): each probe of a spent
# route is a failed request, and one per Go route per dispatch pass was enough of a quiet hour's traffic
# to fire LiteLLMHighFailureRate (11-28 22:06Z, ar-4225). Extra Usage turned on early: delete
# $CACHE/route-* to probe again.
route_refused() {
    local info='' body cache="$CACHE/route-${2//[^A-Za-z0-9._-]/_}.txt" why='' re='crossed budget.*: ([0-9]+(\.[0-9]+)?) >= ([0-9]+[smhdw])'
    local plan_re='[Uu]sage limit reached \(([^,)]+), resets in ([^)]+)\)' now held=0 last=0 t reset until
    now=$(date +%s)
    until=$(cat "$cache.until" 2>/dev/null); [[ "$until" =~ ^[0-9]+$ ]] || until=0
    if [[ -f "$cache" ]] && (( now - $(stat -c %Y "$cache") < TTL || now < until )); then cat "$cache"; return 0; fi
    # A route with no budget that is not shed is cached as room too, so a pass asks Prometheus once a TTL.
    if ! info=$(route_info "$1" "$2"); then
        info=''
        route_shed "$1" "$2" || { mkdir -p "$CACHE" && : > "$cache"; return 0; }
    fi
    body=$(gateway_curl "$1" /v1/chat/completions -m 30 -X POST -H 'content-type: application/json' \
        -d "$(jq -nc --arg m "$2" '{model: $m, max_tokens: 1, messages: [{role: "user", content: "x"}]}')")
    if [[ "$body" =~ $re ]]; then
        why=$(printf 'the gateway refuses %s: its deployment budget of $%s per %s is spent ($%.2f)' "$2" \
            "$(jq -r '.max_budget // "?"' <<< "${info:-null}")" "${BASH_REMATCH[3]}" "${BASH_REMATCH[1]}")
    elif [[ "$body" == *'crossed budget'* ]]; then
        why="the gateway refuses $2: its deployment budget is spent"
    elif [[ "$body" =~ $plan_re ]]; then
        why="the upstream refuses $2: its ${BASH_REMATCH[1]} usage limit is spent, resets in ${BASH_REMATCH[2]}"
        reset=${BASH_REMATCH[2]}
        # "13d 5h" drops its minutes, so the hold runs one smallest unit past it rather than just short.
        local -A unit=([w]=604800 [d]=86400 [h]=3600 [m]=60 [s]=1)
        for t in $reset; do
            [[ "$t" =~ ^([0-9]+)([wdhms])$ ]] || { held=0; last=0; break; }
            last=${unit[${BASH_REMATCH[2]}]}
            held=$((held + 10#${BASH_REMATCH[1]} * last))
        done
        held=$((held + last))
        (( held > 0 )) || echo "claude-acct: ${1##*/}: $2 resets in \"$reset\", which is not read; its refusal is cached for TTL only" >&2
    # Only on a shed route: on a budgeted one a 429 that Prometheus does not show may be a passing one.
    elif [[ -z "$info" && "$body" == *RateLimitError* ]]; then
        why="the upstream refuses $2: it answers 429, a rate limit or a spent quota"
    elif [[ -z "$body" || "$body" != *'"choices"'* ]]; then
        echo "claude-acct: ${1##*/}: the route probe for $2 could not tell; its deployment budget is not read" >&2
        return 0
    fi
    mkdir -p "$CACHE" && printf '%s' "$why" > "$cache"
    if (( held > 0 )); then echo $((now + held)) > "$cache.until.$$" && mv -f "$cache.until.$$" "$cache.until"
    else rm -f "$cache.until"; fi
    printf '%s' "$why"
}

# route_entry <key file> <model> -> the route's /v1/model/info entry as {params: its litellm_params, id:
# its model_info.id}, rc 1 when the gateway lists no such route or does not answer. Cached for TTL, since
# route_refused and route_paced both ask it on one start.
route_entry() {
    local cache="$CACHE/route-entry-${2//[^A-Za-z0-9._-]/_}.json" info
    if [[ -s "$cache" ]] && (( $(date +%s) - $(stat -c %Y "$cache") < TTL )); then cat "$cache"; return 0; fi
    info=$(gateway_get "$1" /v1/model/info | jq -ce --arg m "$2" '[.data[]? | select(.model_name == $m)
        | {params: (.litellm_params // {}), id: (.model_info.id // null)}] | first // empty') || return 1
    mkdir -p "$CACHE" && printf '%s\n' "$info" > "$cache"
    printf '%s\n' "$info"
}

# route_info <key file> <model> -> the route's litellm_params when it has a deployment budget (a
# budget_duration), rc 1 when it has none or the gateway does not answer.
route_info() { route_entry "$1" "$2" | jq -ce '.params | select(.budget_duration != null)'; }

# route_shed <key file> <model> -> rc 0 when the gateway sheds the route now: Prometheus reads its
# deployment (model_info.id) at litellm_deployment_state above 0, the reading LiteLLMUpstreamUnhealthy
# fires on; rc 1 while it reads 0 or cannot be read. A free route has no budget for route_refused to
# probe, so dispatch started runs into beam-free on 11-20 and 11-21 while OpenCode answered 429 past its
# daily quota (ar-4229). A route that serves costs no probe; a shed one is probed, and the probe's first
# 200 once the upstream recovers puts the deployment back at state 0.
route_shed() {
    local id out
    id=$(route_entry "$1" "$2" | jq -re '.id // empty') && [[ "$id" =~ ^[A-Za-z0-9._-]+$ ]] || return 1
    out=$(prom_q "max(litellm_deployment_state{model_id=\"$id\"}) > 0") ||
        { echo "claude-acct: ${1##*/}: Prometheus is unreadable, so whether the gateway sheds $2 is not read" >&2; return 1; }
    jq -e '.data.result | length > 0' <<< "$out" >/dev/null 2>&1
}

# route_rpd <model> <rpd> -> the requests the gateway took on <model> (requested_model) since 00:00 UTC,
# read from Prometheus; nothing when it cannot be read, which reads as room and says so on stderr, as
# route_shed does. room --source refuses a start at <rpd> or more: beam-free 429s past about 2,000
# requests a UTC day (home-config apps/litellm/README.md), and route_shed sees that only once the
# upstream already refuses, so starts went in as the quota ran out (ar-5732). increase() extrapolates,
# and reads nothing in the first scrape or two after midnight (0), so the count is near, not exact:
# the rpd headroom under the provider's limit covers it.
route_rpd() {
    local now secs out n
    [[ "$1" != *[\"\\]* ]] || return 0
    now="${CLAUDE_ACCT_NOW:-$(date +%s)}"; secs=$(( now % 86400 )); (( secs > 0 )) || secs=1
    out=$(prom_q "sum(increase(litellm_proxy_total_requests_metric_total{requested_model=\"$1\"}[${secs}s]))" "$now") ||
        { echo "claude-acct: Prometheus is unreadable, so today's requests on $1 are not read against its rpd $2" >&2; return 0; }
    n=$(jq -r '.data.result[0].value[1] // "0" | tonumber | floor' <<< "$out" 2>/dev/null) && [[ "$n" =~ ^[0-9]+$ ]] && printf '%s' "$n"
}

# route_paced <key file> <model> <source> <run_usd> -> why the route takes no more starts this window,
# nothing while it does: its deployment budget (max_budget per budget_duration, route_info) over what
# one run costs (the source's run_usd) is the runs a window carries, 1 at least, and that many runs on
# the route started inside the last budget_duration (any state: a run that ended still spent the window).
# A run is on the route when its harness spends <source> and maps its model to <model> (harnesses.json
# models, an opencode id less its provider). The 11-19 go canary lane started 8 runs into one $2.85
# window, each refused at its first message (ar-3902): this paces every start on the source, canaries too.
route_paced() {
    local info max dur secs cap n now day
    info=$(route_info "$1" "$2") || return 0
    IFS=$'\t' read -r max dur < <(jq -r '[.max_budget // "", .budget_duration // ""] | @tsv' <<< "$info")
    [[ "$max" =~ $NUM_RE && "$dur" =~ ^([0-9]+)([smhdw])$ ]] || return 0
    local -A unit=([s]=1 [m]=60 [h]=3600 [d]=86400 [w]=604800)
    secs=$(( BASH_REMATCH[1] * unit[${BASH_REMATCH[2]}] ))
    cap=$(runs_in "$max" "$4")
    now="${CLAUDE_ACCT_NOW:-$(date +%s)}"; day=$(date -d "@$((now - secs))" +%F)
    # bounded: arithmetic, one number
    n=$(agent-queue list --json --state all --since "$day" 2>/dev/null | jq -s --slurpfile H "$HARNESSES" --arg s "$3" --arg m "$2" --argjson cut $((now - secs)) '
        [.[] | select(.started != null and ((.started | sub("\\.[0-9]+"; "") | fromdateiso8601? // 0) >= $cut))
         | ($H[0].harnesses[.agent // ""] // {}) as $h | select($h.source == $s)
         | (($h.models // {})[.model // ""] // "") | if $h.launcher == "opencode" then sub("^[^/]*/"; "") else . end
         | select(. == $m)] | length' 2>/dev/null) || return 0
    [[ "$n" =~ ^[0-9]+$ ]] && (( n >= cap )) || return 0
    printf '%s runs started on %s in the last %s, all its $%s a window carries at $%s a run' "$n" "$2" "$dur" "$max" "$4"
}

# budget_usage [refused spend] -> a LiteLLM budget object (spend, max_budget, budget_reset_at) in the
# usage shape: percent of the budget spent, the reset, no pace line. A refused spend replaces the
# recorded one, being the number the gateway acts on.
budget_usage() {
    # bounded: a number or flag with a null or zero default
    jq -ce --argjson refused "${1:-null}" '.spend = ($refused // .spend) | {seven_day: {utilization: (if (.max_budget // 0) > 0 then .spend / .max_budget * 100 else 0 end),
                         resets_at: (.budget_reset_at // null)},
             five_hour: null, paced: false, usd_used: .spend, usd_max: .max_budget}'
}

# codex_refused_since <sessions dir> <cache file> -> rc 0 when a refusal (codex_refusal) is dated after
# the cache, or cannot be dated: the cached reading predates it, and the next start must see the source
# reached (ar-1120: six starts in two minutes on 2026-11-08 behind a cached reading). Only rollouts
# written since the cache are searched; an older refusal in one of them keeps the cache.
codex_refused_since() {
    local t
    t=$(find "$1" -name 'rollout-*.jsonl' -newer "$2" 2>/dev/null | codex_refusal) || return 0
    [[ "$t" != null ]] || return 1
    [[ "$t" =~ ^[0-9]+$ ]] || return 0
    (( t >= $(stat -c %Y "$2") ))
}

# fetch_source <name> <kind> <ref> -> the usage JSON of one source, cached for TTL like fetch, except
# that a codex refusal written since the cache makes it stale (codex_refused_since). A row another host
# reads (source_host) is that host's answer (read_remote).
fetch_source() {
    local name="$1" kind="$2" ref="$3" cache="$CACHE/$1.json" out tmp info refused home
    if [[ -s "$cache" ]] && (( $(date +%s) - $(stat -c %Y "$cache") < TTL )) &&
        ! { [[ "$kind" == codex ]] && codex_refused_since "$ref" "$cache"; }; then cat "$cache"; return 0; fi
    home=$(source_host "$name")
    if [[ -n "$home" ]]; then out=$(read_remote "$home" "$name")
    else case "$kind" in
        codex) out=$(read_codex "$ref") ;;
        litellm-key|litellm-team)
            [[ -r "$ref" ]] || { echo "claude-acct: $name: no key file $ref" >&2; return 1; }
            info=$(gateway_get "$ref" /key/info | jq -e .info) ||
                { echo "claude-acct: $name: could not read the key's info from the gateway" >&2; return 1; }
            refused=$(gateway_refused "$ref" "$(jq -r '.models[0] // empty' <<< "$info")" "${kind#litellm-}")
            if [[ "$kind" == litellm-key ]]; then
                out=$(budget_usage "$refused" <<< "$info")
            else
                local team
                team=$(jq -er .team_id <<< "$info") ||
                    { echo "claude-acct: $name: the key is in no team" >&2; return 1; }
                out=$(gateway_get "$ref" "/team/info?team_id=$team" | jq -e .team_info | budget_usage "$refused") ||
                    { echo "claude-acct: $name: could not read team $team from the gateway" >&2; return 1; }
            fi ;;
        agy) out=$(read_agy "$ref") ;;
        *) echo "claude-acct: $name: unknown kind '$kind' (codex, agy, litellm-key, litellm-team)" >&2; return 1 ;;
    esac; fi || return 1
    [[ -n "$out" ]] || return 1
    mkdir -p "$CACHE"
    tmp=$(mktemp "$CACHE/.$name.XXXXXX") && printf '%s\n' "$out" > "$tmp" && mv "$tmp" "$cache" || return 1
    printf '%s\n' "$out"
}

# source_live -> {"<source>": running queue items whose harness maps to it (harnesses.json source), plus the
# pending starts (CLAUDE_ACCT_PENDING) on that harness}
source_live() {
    local agents pend
    agents=$(agent-queue list --json --state running 2>/dev/null | jq -s '[flatten[] | .agent // "claude"]' 2>/dev/null) || agents='[]'
    pend=$(cut -f1 <<< "${CLAUDE_ACCT_PENDING:-}" | jq -Rsc 'split("\n") | map(select(. != ""))')
    # bounded: the harness names of the running and pending queue items, a few dozen short words
    jq -c --slurpfile a <(printf '%s\n' "${agents:-[]}") --argjson p "${pend:-[]}" '[($a[0] + $p)[] as $x | .harnesses[$x].source // empty] | group_by(.) | map({key: .[0], value: length}) | from_entries' \
        "$HARNESSES" 2>/dev/null || echo '{}'
}

# pending_lives -> one live_of line ("@<config dir>", tab, weight 1, an Opus's) per claude start fleet-dispatch
# picked and has not launched yet. CLAUDE_ACCT_PENDING carries them, "<harness> TAB <config dir>" a line (the
# main account's dir empty). Room then counts each as live and working, so the next pick of a round of parallel
# starts reads every account and source with the round's earlier picks on it, as a serial start read the one
# before it running.
pending_lives() {
    local h d
    while IFS=$'\t' read -r h d; do
        [[ "$h" == claude ]] && printf '@%s\t1\n' "$d"
    done <<< "${CLAUDE_ACCT_PENDING:-}"
    return 0
}

# scores -> "rank US score US name US dir US note" per account that can be scored. Lower rank is
# better (see usage_json); score is the fuller of the two windows, which `move` compares to 100.
scores() {
    usage_json nospend | jq -r '
        select(.state != "unread") |
        def p: if . == null then "-" else "\(floor)%" end;
        [.rank, ([.five_hour // 0, .week_used // 0] | max), .name, .dir,
         "5h \(.five_hour | p), 7d \(.week_used | p)"]
        | map(tostring) | join("\u001f")'
}

# best -> "score US name US dir US note" of the account whose week is cheapest to spend from,
# nothing without data
best() {
    # Stable sort keeps file order on a tie, so the first account (main) wins it.
    scores | sort -s -t$'\037' -g -k1,1 | awk 'NR==1' | cut -d$'\037' -f2-
}

# live_of -> one line per running claude, "@" and the account dir it runs under, "~@" instead when
# the session registry says it is idle or waiting on the human: it spends nothing until someone
# types, so it is live but not working (busy, running a shell, or not in the registry, as a
# `claude -p` is not). A registered session whose statusUpdatedAt is older than ACTIVE_MIN (pace.conf)
# is "~@" too: a LANDED or CHAT claude left on "shell" or "busy" for hours spends nothing (ar-1018).
# A tab and its model's weight follow (weight_of). The "@" keeps the main
# account's line non-empty: a trailing empty line is lost to $(...), and none at all reads as one
# main session. A claude on the Lazer gateway spends no account, so it is not one. The claudes and
# their accounts come from one `store live` call, never one spawn per process: every agentctl-run
# call pays for this loop through pick.
live_of() {
    local rows pid dir reg mark w
    local re_updated='"statusUpdatedAt":[[:space:]]*([0-9]+)' now="${CLAUDE_ACCT_NOW:-}"
    [[ -n "$now" ]] || printf -v now '%(%s)T' -1
    rows=$(acct_store live) || return
    while IFS=$'\t' read -r pid dir; do
        [[ -n "$pid" ]] || continue
        reg="" mark="@"
        read -r -d '' reg 2>/dev/null < "$REGISTRY/$pid.json"
        [[ "$reg" =~ \"status\":[[:space:]]*\"(idle|waiting)\" ]] && mark="~@"
        [[ "$mark" == "@" && "$reg" =~ $re_updated ]] && ((now - BASH_REMATCH[1] / 1000 > ACTIVE_MIN * 60)) && mark="~@"
        weight_of "$pid" w
        printf '%s%s\t%s\n' "$mark" "$dir" "$w"
    done <<< "$rows"
}

# all_lives -> every live session's line, then the pending ones. A live_of that fails (the core is
# unbuilt) is not an idle fleet: it fails here too, so usage_json stops instead of counting 0 sessions.
all_lives() {
    live_of || return
    pending_lives
}

# weight_of <pid> <var> -- sets var to what an hour of that claude spends against an hour of Opus,
# by the --model on its command line (pace.conf MODEL_WEIGHT_*): a Sonnet or Haiku session uses less
# of the week, so burn and the rate count Opus-equivalents (ar-3230). No --model, or one it does not
# name, is 1: an unknown model is never read as cheap. Builtins only: live_of calls it per claude.
weight_of() {
    local -a args=()
    local i m=""
    mapfile -d '' -t args 2>/dev/null < "$PROC/$1/cmdline"
    for ((i = 0; i < ${#args[@]}; i++)); do
        case "${args[i]}" in
            --model) m="${args[i + 1]:-}"; break ;;
            --model=*) m="${args[i]#--model=}"; break ;;
        esac
    done
    case "${m,,}" in
        *haiku*) printf -v "$2" '%s' "$MODEL_WEIGHT_HAIKU" ;;
        *sonnet*) printf -v "$2" '%s' "$MODEL_WEIGHT_SONNET" ;;
        *) printf -v "$2" '%s' 1 ;;
    esac
}

# spend_24h -> {"email": dollars}, or null when Prometheus cannot be read: dollars are for scale,
# never load-bearing, so the percents still print
spend_24h() {
    local out
    out=$(prom_q 'sum by (user_email) (increase(claude_code_cost_usage_USD_total[24h]))' |
        jq -c '[.data.result[] | {key: (.metric.user_email // ""), value: (.value[1] | tonumber)}] | from_entries' 2>/dev/null)
    echo "${out:-null}"
}

# session_rate [nospend] [source] -> points of an account's week one working Opus session uses an hour:
# the fleet's last 6h from Prometheus, cached for RATE_TTL (a miss too), CLAUDE_SESSION_RATE when it cannot be
# read (a source's own: SESSION_RATE, the unit of a running queue item, which ACTIVE_MIN never touched). A reset inside the window reads low, never high. nospend reads the cache at any age and never
# asks Prometheus; the claude-acct-usage timer's `textfile` keeps the cache fresh. With a source name
# it is that source's own 6h change in used percent per working session, SESSION_RATE until it has history.
# Working, not live, as burn multiplies it by (live_of): a rate per live session counts idle ones in.
# The divisor is working_cost, the working sessions weighted by model (weight_of), so a Sonnet-heavy
# 6h does not read as cheap Opus (ar-3230).
# Each account is one series (max by account) before the offset and the average: a label added to the
# textfile (kind, #1488) leaves the new series no partner 6h back, and a raw subtraction reads nothing.
session_rate() {
    local f="$CACHE/session_rate" r q sel='kind=~"claude|"' dflt="$CLAUDE_SESSION_RATE"
    if [[ -n "${2:-}" ]]; then f="$CACHE/session_rate.$2" sel="account=\"$2\"" dflt="$SESSION_RATE"; fi
    q="sum(clamp_min(max by (account) (claude_account_week_used_percent{$sel}) - max by (account) (claude_account_week_used_percent{$sel} offset 6h), 0))"
    # only the accounts the numerator has a 6h-old sample for count their working sessions
    q+=" / sum(avg_over_time((max by (account) (claude_account_working_cost{$sel}))[6h:5m])"
    q+=" and on (account) max by (account) (claude_account_week_used_percent{$sel} offset 6h)) / 6"
    if [[ -s "$f" ]] && { [[ "${1:-}" == nospend ]] || (( $(date +%s) - $(stat -c %Y "$f") < RATE_TTL )); }; then
        cat "$f"; return
    fi
    if [[ "${1:-}" == nospend ]]; then echo "$dflt"; return; fi
    r=$(prom_q "$q" |
        jq -er '.data.result[0].value[1] | tonumber | select(. > 0 and . < 10)' 2>/dev/null) || r="$dflt"
    mkdir -p "$CACHE" && printf '%s\n' "$r" > "$f"
    printf '%s\n' "$r"
}

# usage_json [nospend] -> one JSON object per Claude account; with USAGE_SOURCES=1 (all_json) also
# one per source, in the same shape. state: ok or unread.
# nospend skips Prometheus, so a `cl` off the LAN does not wait out its timeout.
usage_json() {
    local name kind dir json rc state now resets start gone used over live spend lives rate slack reserve
    local own_reserve max_live parent win paced srclive row_reserve email working cost read_at run_usd basis rpd
    srclive='{}'; [[ "${USAGE_SOURCES:-0}" == 1 ]] && srclive=$(source_live)
    # The room verdict is for automatic starts, so the machine-mode level scales its slack and reserve;
    # pick's rank, which `cl` uses, keeps the conf's own reserve.
    read -r slack reserve < <(level_scale CLAUDE_ACCT_PACE_SLACK_PCT "$PACE_SLACK_PCT" CLAUDE_ACCT_RESERVE_PCT "$RESERVE_PCT")
    now="${CLAUDE_ACCT_NOW:-$(date +%s)}"
    if [[ "${1:-}" == nospend ]]; then spend=null; else spend=$(spend_24h); fi
    lives=$(all_lives) || return
    while IFS=$'\037' read -r name kind dir own_reserve max_live parent alert _ run_usd basis rpd; do
        case "$kind" in
            claude) json=$(fetch "$name"); rc=$?; rate=$(session_rate "${1:-}") ;;
            litellm-*) json=$(fetch_source "$name" "$kind" "$dir"); rc=$?; rate=$SESSION_RATE ;; # a dollar budget has no pace
            *) json=$(fetch_source "$name" "$kind" "$dir"); rc=$?; rate=$(session_rate "${1:-}" "$name") ;;
        esac
        read_at=""
        if (( rc == 0 )); then state=ok; else
            state=unread; json='{}'
            # the cache file outlives its TTL, so its age is when the account was last read
            [[ "$kind" == claude ]] && read_at=$(stat -c %Y "$CACHE/$name.json" 2>/dev/null)
        fi
        used=$(jq -r '.seven_day.utilization // empty' <<< "$json")
        resets=$(jq -r '.seven_day.resets_at // empty' <<< "$json")
        resets=$([[ -n "$resets" ]] && date -d "$resets" +%s 2>/dev/null)
        gone=""
        win=$(jq -r '.window // empty' <<< "$json"); win=${win:-$WEEK}
        paced=$(jq -r 'if .paced == false then false else true end' <<< "$json")
        if [[ -n "$resets" && -n "$used" && "$paced" == true ]]; then
            start=$((resets - win))
            gone=$(awk -v n="$now" -v s="$start" -v w="$win" 'BEGIN { g = (n - s) * 100 / w; print (g < 0 ? 0 : g > 100 ? 100 : g) }')
        fi
        if [[ "$kind" == claude ]]; then
            read -r live working cost < <(LC_ALL=C awk -F'\t' -v w="@$dir" -v i="~@$dir" '
                $1 == w { n++; c += $2 } $1 == i { l++ } END { printf "%d %d %s\n", n + l, n, c + 0 }' <<< "$lives")
            email=$(acct_store email "$dir")
        else live=$(jq -r --arg n "$name" '.[$n] // 0' <<< "$srclive"); working=$live cost=$live; email=""; fi
        # A source's own reserve is scaled by the machine-mode level like the default one.
        row_reserve=$reserve
        [[ -z "$own_reserve" ]] || read -r _ row_reserve < <(level_scale CLAUDE_ACCT_PACE_SLACK_PCT "$PACE_SLACK_PCT" CLAUDE_ACCT_RESERVE_PCT "$own_reserve")
        # bounded: a number, flag or timestamp; a number or flag with a null or zero default
        jq -cn --arg name "$name" --arg dir "$dir" --arg email "$email" --arg state "$state" \
            --arg kind "$kind" --argjson window "$win" --slurpfile paced <(printf '%s\n' "$paced") --arg parent "$parent" --arg max_live "$max_live" --arg alert "$alert" --arg basis "$basis" --arg run_usd "$run_usd" --arg rpd "$rpd" \
            --slurpfile usage <(printf '%s\n' "$json") --arg used "$used" --arg gone "$gone" \
            --arg resets "$resets" --arg read_at "$read_at" --argjson live "${live:-0}" --argjson working "${working:-0}" --argjson cost "${cost:-0}" --argjson spend "$spend" \
            --argjson now "$now" --argjson reserve "${own_reserve:-$RESERVE_PCT}" --argjson rate "$rate" \
            --argjson room_slack "$slack" --argjson room_reserve "$row_reserve" "$OVER_JQ$JQ_EPOCH"'
            def num: if . == "" then null else tonumber end;
            # What is left of the week, as points an hour to the reset, less what the live sessions
            # there already burn: lower is better. One hour per spare point, so the account whose
            # remainder would otherwise be lost at its reset gets the work. An account its sessions
            # already empty before the reset ranks behind every one with room, and among those the
            # one its sessions empty last goes first. A 5h window near full goes last.
            # Points an hour the rest of the week can carry to the reset, landing at 100% on it.
            def sustain: (100 - (.week_used // 0)) / (if .resets == null then $window / 3600 else ([(.resets - $now) / 3600, 0.1] | max) end);
            # When used falls back to the week gone plus the slack, the moment room drops `pace`:
            # with no spend the clock catches up at 100 points a week; at this burn, only when burn
            # is under that line. null when it is after the reset (the reset puts it on pace anyway).
            def on_pace($b):
                if .week_used == null or .week_gone == null then null
                elif .week_used <= .week_gone + $room_slack then $now
                else ((100 * 3600 / $window) - $b) as $g
                    | if $g <= 0 then null
                      else ($now + (.week_used - .week_gone - $room_slack) / $g * 3600 | floor) as $t
                        | if .resets != null and $t >= .resets then null else $t end
                      end
                end;
            # When the working sessions empty the window at their burn now (working x rate, the estimator
            # room judges committed by); null with no burn, or when it lasts to the reset. Past the
            # limit it is a time already gone, as capped says.
            def run_out:
                if .week_used == null or .resets == null or (.paced | not) or .burn <= 0 then null
                else ($now + (100 - .week_used) / .burn * 3600 | floor) as $t
                    | if $t >= .resets then null else $t end
                end;
            def rank:
                (.week_used // 0) as $u
                | sustain as $carry
                | (if $u >= 100 then 1e9
                   elif $carry > .burn then ([1 / ($carry - .burn), 999] | min)
                   else 1e3 + .burn / (100 - $u) end)
                  + (if (.five_hour // 0) >= 100 - $reserve then 1e6 else 0 end);
            # The verdict on an automatic start, the one place the rule is written. reasons lists every
            # refusal, in this order: unread, capped (window empty, or the plan says its limit is
            # reached), reserve (inside the last of the window), pace (past the line after slack),
            # five_hour (its window inside the reserve), committed (its working sessions already use the
            # rest of the window, past BURN_OVER_PCT), max_live (as many running items as the source allows); reason is
            # the first, or ok. A source whose parent pool is spent also gets `parent`, after reserve
            # (all_json). A dollar budget (paced false) has no pace line and no committed burn. A
            # dispatch floor may lift pace only, so it reads reasons == ["pace"]. over_points is the points past the
            # line after slack; headroom_points the same, signed (for a budget: points left before the
            # reserve) and null with no window.
            def room($slack; $reserve):
                .week_used as $u | (.week_gone // 0) as $g | (.five_hour // 0) as $f
                | (if .state == "unread" then ["unread"] else
                     [if ($u != null and $u >= 100) or .reached then "capped" else empty end,
                      if $u != null and $u >= 100 - $reserve and $u < 100 then "reserve" else empty end,
                      if .paced and $u != null and $u > $g + $slack then "pace" else empty end,
                      if $f >= 100 - $reserve then "five_hour" else empty end,
                      if .paced and sustain * over <= .burn then "committed" else empty end,
                      if .max_live != null and .live >= .max_live then "max_live" else empty end]
                   end) as $no
                | {ok: ($no == []), reason: ($no[0] // "ok"), reasons: $no,
                   over_points: (if $u == null or (.paced | not) then 0 else ([$u - $g - $slack, 0] | max) end),
                   headroom_points: (if $u == null then null elif .paced then $g + $slack - $u else 100 - $reserve - $u end),
                   capped: (($u // 0) >= 100 or $f >= 100 or .reached), slack: $slack, reserve: $reserve};
            # why: the first refusal in a sentence, for every reader that says it (room, pick,
            # dispatch); "it has room" when there is none.
            def room_why:
                def pts: ceil | "\(.) point\(if . == 1 then "" else "s" end)";
                .room as $r
                | if $r.reason == "unread" then "its usage cannot be read"
                  elif $r.reason == "capped" then "out of its week"
                  elif $r.reason == "reserve" then "\(.week_used | floor)% of its week used, inside the last \($r.reserve)% kept for the human"
                  elif $r.reason == "pace" then
                    "\($r.over_points | pts) over its weekly pace (\(.week_used | floor)% used, \((.week_gone // 0) | floor)% of its week gone, \($r.slack | pts) of slack)"
                  elif $r.reason == "five_hour" then (if (.five_hour // 0) >= 100 then "its 5h window is spent" else "its 5h window at \(.five_hour | floor)%" end)
                  elif $r.reason == "committed" then "its \(.working) working sessions use the rest of its week before the reset"
                  elif $r.reason == "max_live" then "its \(.live) live sessions are all it takes (\(if $basis == "" or $basis == "max_live" then "max_live \(.max_live)" else $basis end))"
                  else "it has room" end;
            {name: $name, kind: $kind, dir: $dir, email: $email, state: $state,
             paced: $paced[0], window: $window, reserve: $room_reserve, plan: ($usage[0].plan // null), reached: ($usage[0].reached // false),
             parent: (if $parent == "" then null else $parent end), alert: ($alert != "off"), max_live: (if $max_live == "" then null else ($max_live | tonumber) end),
             max_live_basis: (if $basis == "" then null else $basis end), run_usd: (if $run_usd == "" then null else ($run_usd | tonumber) end),
             rpd: (if $rpd == "" then null else ($rpd | tonumber) end),
             usd_used: ($usage[0].usd_used // null), usd_max: ($usage[0].usd_max // null),
             five_hour: ($usage[0].five_hour.utilization // null),
             five_hour_resets: ($usage[0].five_hour.resets_at | epoch),
             week_used: ($used | num), week_gone: ($gone | num),
             resets: ($resets | num), read_at: ($read_at | num), live: $live, working: $working, working_cost: $cost,
             # points an hour its working sessions burn: their Opus-equivalents (working_cost) times
             # the fleet rate per Opus session (an idle or waiting session spends nothing, ar-1682; a
             # Sonnet one less than an Opus one, ar-3230)
             burn: ($cost * $rate), rate: $rate,
             usd_24h: (if $email == "" or $spend == null then null else ($spend[$email] // 0) end)}
            | .sustain = (if .week_used == null or (.paced | not) then null else sustain end)
            | .run_out = run_out
            | .on_pace_idle = on_pace(0) | .on_pace_burn = on_pace(.burn)
            | .rank = rank
            | .room = room($room_slack; $room_reserve)
            | .room.why = room_why'
    done < <(rows_in)
}

# all_json [nospend] -> usage_json over the Claude accounts and the sources, a source whose parent
# pool is spent, unread or inside its reserve refused for `parent`: one key of a pool has room only
# when the pool does.
all_json() {
    USAGE_SOURCES=1 usage_json "$@" | jq -c -s '
        (INDEX(.[]; .name)) as $by
        | .[]
        | ($by[.parent // ""].room.reasons // []) as $p
        | if (.parent // "") != "" and ($by[.parent] == null) then
            .room.reasons = ["parent"] + [.room.reasons[] | select(. != "parent")]
            | .room.ok = false | .room.reason = "parent"
            | .room.why = "its parent \(.parent) is not a source in the sources file"
          elif ($p | any(. == "unread" or . == "capped" or . == "reserve")) then
            def first_group: . == "unread" or . == "capped" or . == "reserve";
            .room.reasons |= ([.[] | select(first_group)] + ["parent"] + [.[] | select(first_group | not) | select(. != "parent")])
            | .room.ok = false | .room.reason = .room.reasons[0]
            | if .room.reason == "parent" then .room.why = "its pool \(.parent) is spent or inside its reserve" else . end
          else . end'
}

# day_time <epoch> -> "Thu 19:00", "11-30 16:00" when it is more than 6 days out (a weekday would
# read as this coming one), or - when there is none
day_time() {
    local now="${CLAUDE_ACCT_NOW:-$(date +%s)}"
    if [[ -z "$1" || "$1" == null ]]; then printf -- -
    elif (( $1 - now > 6 * 86400 )); then date -d "@$1" '+%m-%d %H:%M'
    else date -d "@$1" '+%a %H:%M'; fi
}
