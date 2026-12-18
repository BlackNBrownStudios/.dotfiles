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

# sources -> "name US kind US ref US reserve US max_live US parent US alert US priority US run_usd US basis US rpd" per line of the
# sources file, max_live the cap a provider's request limit sets (cap_of, empty when none) and basis how it was reached. Each cap is the setting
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
        if grep -qxF -- "$name" <<<"$(accounts | cut -d$'\037' -f1)"; then
            echo "claude-acct: $SRC_CONF: $name is also an account; skipped" >&2; continue
        fi
        if [[ " $seen " == *" $name "* ]]; then
            echo "claude-acct: $SRC_CONF: $name is listed twice; the later line is skipped" >&2; continue
        fi
        seen+=" $name"
        reserve='' parent='' alert=off priority='' rpm='' run_rpm='' run_usd='' rpd=''
        for opt in ${SOURCE_OVERRIDES:-}; do [[ "$opt" != "source.$name."* ]] || opts+=" ${opt#"source.$name."}"; done
        for opt in $opts; do
            case "$opt" in
                host=*) ;;   # where the row is read (store source-host), not a cap
                reserve=*) reserve=${opt#reserve=} ;;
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
        [[ -z "$rpd" || "$rpd" =~ ^[1-9][0-9]*$ ]] || { echo "claude-acct: $SRC_CONF: $name: rpd is not a whole number over 0" >&2; rpd=''; }
        [[ -z "$rpd" || "$kind" == litellm-* ]] || { echo "claude-acct: $SRC_CONF: $name: rpd caps a gateway route, so a $kind source has none" >&2; rpd=''; }
        [[ -z "$run_usd" || "$run_usd" =~ $NUM_RE && ! "$run_usd" =~ ^0*\.?0*$ ]] || { echo "claude-acct: $SRC_CONF: $name: run_usd is not a number over 0" >&2; run_usd=''; }
        [[ ",$alerts," != *",all,"* && ",$alerts," != *",$name,"* ]] || alert=on
        IFS=$'\t' read -r max_live basis < <(cap_of "$name" "$rpm" "$run_rpm")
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

# cap_of <name> <rpm> <run_rpm> -> "max_live TAB basis": the live cap a provider's request limit sets, rpm /
# run_rpm rounded down (1 at least: a run that alone draws past the limit still runs, the provider slows it),
# and the words saying so; both empty with neither. No hand-set count caps a source: its pace, budget and
# provider limits do (the human, 2026-12-08, ar-8419). An rpm without its run_rpm, or one that is not a
# number over 0, is named on stderr and left out.
cap_of() {
    [[ -n "$2$3" ]] || { printf '\t\n'; return; }
    if [[ "$2" =~ $NUM_RE && "$3" =~ $NUM_RE ]] && awk -v a="$2" -v b="$3" 'BEGIN { exit !(a > 0 && b > 0) }'; then
        printf '%s\t%s rpm over %s a run\n' "$(runs_in "$2" "$3")" "$2" "$3"
    else
        echo "claude-acct: $SRC_CONF: $1: rpm and run_rpm are both numbers over 0, or neither is set; the rpm cap is left out" >&2
        printf '\t\n'
    fi
}

# runs_in <total> <per run> -> the whole runs the total carries, 1 at least: the rpm cap (cap_of) and a
# priced route's starts a window (claude-acct store route-paced, acct/route.rs).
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
# No token is no call: `claude-acct token`'s own line (rbw locked) passes through, so a failed read names its
# fix and is not taken for a refused probe (2026-11-19: `rbw config set` stopped the agent).
fetch() {
    local name="$1" cache="$CACHE/$1.json" token ver tmp hdrs probe
    if [[ -s "$cache" ]] && (( $(date +%s) - $(stat -c %Y "$cache") < TTL )); then
        cat "$cache"
        return 0
    fi
    token=$("$ACCT_BIN/claude-acct" token "$name") || return 1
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
# reads (store source-host) is that host's answer (store read-remote).
fetch_source() {
    local name="$1" kind="$2" ref="$3" cache="$CACHE/$1.json" out tmp info refused home
    if [[ -s "$cache" ]] && (( $(date +%s) - $(stat -c %Y "$cache") < TTL )) &&
        ! { [[ "$kind" == codex ]] && codex_refused_since "$ref" "$cache"; }; then cat "$cache"; return 0; fi
    home=$(acct_route source-host "$name")
    if [[ -n "$home" ]]; then out=$(acct_route read-remote "$home" "$name")
    else case "$kind" in
        codex) out=$(read_codex "$ref") ;;
        litellm-key|litellm-team)
            [[ -r "$ref" ]] || { echo "claude-acct: $name: no key file $ref" >&2; return 1; }
            info=$(acct_route gateway-get "$ref" /key/info | jq -e .info) ||
                { echo "claude-acct: $name: could not read the key's info from the gateway" >&2; return 1; }
            refused=$(acct_route gateway-refused "$ref" "$(jq -r '.models[0] // empty' <<< "$info")" "${kind#litellm-}")
            if [[ "$kind" == litellm-key ]]; then
                out=$(budget_usage "$refused" <<< "$info")
            else
                local team
                team=$(jq -er .team_id <<< "$info") ||
                    { echo "claude-acct: $name: the key is in no team" >&2; return 1; }
                out=$(acct_route gateway-get "$ref" "/team/info?team_id=$team" | jq -e .team_info | budget_usage "$refused") ||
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

# running_agents -> the harness of each running queue item, a JSON array on one line (agent-queue list, 0.33 s)
running_agents() {
    local agents   # a variable, so a failed agent-queue under pipefail prints one array, not jq's and the fallback
    agents=$(agent-queue list --json --state running 2>/dev/null | jq -sc '[flatten[] | .agent // "claude"]' 2>/dev/null) || agents='[]'
    printf '%s\n' "${agents:-[]}"
}

# source_live <agents> -> {"<source>": the running queue items (<agents>, running_agents) whose harness maps to it
# (harnesses.json source), plus the pending starts (CLAUDE_ACCT_PENDING) on that harness}
source_live() {
    local pend
    pend=$(cut -f1 <<< "${CLAUDE_ACCT_PENDING:-}" | jq -Rsc 'split("\n") | map(select(. != ""))')
    # bounded: the harness names of the running and pending queue items, a few dozen short words
    jq -c --argjson a "${1:-[]}" --argjson p "${pend:-[]}" '[($a + $p)[] as $x | .harnesses[$x].source // empty] | group_by(.) | map({key: .[0], value: length}) | from_entries' \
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

# usage_base_wanted [nospend] -> 0 when this read may share its inputs through CLAUDE_ACCT_BASE: the file is named and
# the read is a whole nospend one (all_json nospend, what `room --json` reads), so a `room --source` (USAGE_ONLY, two
# rows) or a spend read (live Prometheus rates) neither writes a base the next whole read would take nor reads one.
usage_base_wanted() {
    [[ -n "${CLAUDE_ACCT_BASE:-}" && -z "${USAGE_ONLY:-}" && "${USAGE_SOURCES:-0}" == 1 && "${1:-}" == nospend ]]   # mechanism: unset reads the accounts alone (all_json sets it)
}

# usage_inputs [nospend] -> what usage_json reads that no pending start changes, one US-separated line each, its
# first field the tag: "read" and the seconds the read took (last, so a reader sees it whole), "agents" and the
# running queue items' harnesses (running_agents, with USAGE_SOURCES=1), "live" and a live_of line, and "row" and a
# row's name and its reads: rc, the usage JSON on one line, rate, read_at and email (its settings stay rows_in's). A live_of that
# fails (the core is unbuilt) is not an idle fleet: it fails here too, so usage_json stops instead of counting 0.
usage_inputs() {
    local name kind dir json rc rate read_at email lives line t0=${EPOCHREALTIME/[.,]/} us   # microseconds, any locale's radix
    [[ "${USAGE_SOURCES:-0}" == 1 ]] && printf 'agents\037%s\n' "$(running_agents)"   # mechanism: unset reads the accounts alone (all_json sets it)
    lives=$(live_of) || return
    while IFS= read -r line; do [[ -z "$line" ]] || printf 'live\037%s\n' "$line"; done <<< "$lives"
    while IFS=$'\037' read -r name kind dir _; do
        case "$kind" in
            claude) json=$(fetch "$name"); rc=$?; rate=$(session_rate "${1:-}") ;;
            litellm-*) json=$(fetch_source "$name" "$kind" "$dir"); rc=$?; rate=$SESSION_RATE ;; # a dollar budget has no pace
            *) json=$(fetch_source "$name" "$kind" "$dir"); rc=$?; rate=$(session_rate "${1:-}" "$name") ;;
        esac
        read_at="" email=""
        # the cache file outlives its TTL, so its age is when the account was last read
        (( rc == 0 )) || [[ "$kind" != claude ]] || read_at=$(stat -c %Y "$CACHE/$name.json" 2>/dev/null)
        [[ "$kind" != claude ]] || email=$(acct_store email "$dir")
        printf 'row\037%s\037%s\037%s\037%s\037%s\037%s\n' "$name" "$rc" "${json//$'\n'/ }" "$rate" "$read_at" "$email"
    done < <(rows_in)
    us=$(( ${EPOCHREALTIME/[.,]/} - t0 ))
    printf 'read\037%d.%03d\n' $(( us / 1000000 )) $(( us / 1000 % 1000 ))
}

# usage_base [nospend] -> usage_inputs, shared through the file CLAUDE_ACCT_BASE names (usage_base_wanted): a file
# there is read in their place, and with none they are read live and written there (a temp file and a rename, so a
# reader never takes half). fleet-dispatch names one for a round of picks, which share these reads, while each
# pick's verdict counts the round's earlier picks (CLAUDE_ACCT_PENDING, usage_json): a pick changes no input.
usage_base() {
    local base=${CLAUDE_ACCT_BASE:-} inputs tmp
    usage_base_wanted "${1:-}" || { usage_inputs "${1:-}"; return; }
    if [[ -s "$base" ]]; then printf '%s\n' "$(<"$base")"; return; fi
    inputs=$(usage_inputs "${1:-}") || return
    tmp=$(mktemp "$base.XXXXXX" 2>/dev/null) && printf '%s\n' "$inputs" > "$tmp" && mv -f "$tmp" "$base" ||
        { [[ -z "$tmp" ]] || rm -f "$tmp"; echo "claude-acct: the inputs could not be shared in $base; this read was live" >&2; }
    printf '%s\n' "$inputs"
}

# usage_json [nospend] -> one JSON object per Claude account; with USAGE_SOURCES=1 (all_json) also
# one per source, in the same shape. state: ok or unread. The row is the Rust core's (`store usage-row`,
# acct/usage.rs: sustain, on_pace, run_out, rank, room and its why, the week gone, the reset times);
# this reads each source (usage_base) and hands it the numbers the settings and the lives give, the pending
# starts (CLAUDE_ACCT_PENDING: pending_lives, source_live) laid on the lives here, never in the inputs.
# nospend skips Prometheus, so a `cl` off the LAN does not wait out its timeout.
usage_json() {
    local name kind dir json rc state now live spend lives='' rate slack reserve inputs line agents='[]'
    local -A reads=()
    local own_reserve max_live parent srclive row_reserve email working cost read_at run_usd basis rpd alert
    inputs=$(usage_base "${1:-}") || return
    while IFS= read -r line; do
        case "${line%%$'\037'*}" in
            agents) agents=${line#*$'\037'} ;;
            live) lives+=${line#*$'\037'}$'\n' ;;
            row) line=${line#*$'\037'}; reads[${line%%$'\037'*}]=${line#*$'\037'} ;;
        esac
    done <<< "$inputs"
    lives+=$(pending_lives)
    srclive='{}'; [[ "${USAGE_SOURCES:-0}" == 1 ]] && srclive=$(source_live "$agents")
    # The room verdict is for automatic starts, so the machine-mode level scales its slack and reserve;
    # pick's rank, which `cl` uses, keeps the conf's own reserve.
    read -r slack reserve < <(level_scale CLAUDE_ACCT_PACE_SLACK_PCT "$PACE_SLACK_PCT" CLAUDE_ACCT_RESERVE_PCT "$RESERVE_PCT")
    now="${CLAUDE_ACCT_NOW:-$(date +%s)}"
    if [[ "${1:-}" == nospend ]]; then spend=null; else spend=$(spend_24h); fi
    while IFS=$'\037' read -r name kind dir own_reserve max_live parent alert _ run_usd basis rpd; do
        # a row the base lacks (the conf gained it mid-round) is unread this round, at the default pace
        IFS=$'\037' read -r rc json rate read_at email <<< "${reads[$name]-1$'\037'$'\037'$SESSION_RATE}"
        if (( rc == 0 )); then state=ok; else state=unread json='{}'; fi
        if [[ "$kind" == claude ]]; then
            read -r live working cost < <(LC_ALL=C awk -F'\t' -v w="@$dir" -v i="~@$dir" '
                $1 == w { n++; c += $2 } $1 == i { l++ } END { printf "%d %d %s\n", n + l, n, c + 0 }' <<< "$lives")
        else live=$(jq -r --arg n "$name" '.[$n] // 0' <<< "$srclive"); working=$live cost=$live; fi
        # A source's own reserve is scaled by the machine-mode level like the default one.
        row_reserve=$reserve
        [[ -z "$own_reserve" ]] || read -r _ row_reserve < <(level_scale CLAUDE_ACCT_PACE_SLACK_PCT "$PACE_SLACK_PCT" CLAUDE_ACCT_RESERVE_PCT "$own_reserve")
        acct_store usage-row --name "$name" --kind "$kind" --dir "$dir" --email "$email" --state "$state" \
            --parent "$parent" --max-live "$max_live" --alert "$alert" --basis "$basis" --run-usd "$run_usd" --rpd "$rpd" \
            --read-at "$read_at" --live "${live:-0}" --working "${working:-0}" --cost "${cost:-0}" --spend "$spend" \
            --now "$now" --reserve "${own_reserve:-$RESERVE_PCT}" --rate "$rate" --slack "$slack" --room-reserve "$row_reserve" \
            --week "$WEEK" <<< "$json"
    done < <(rows_in)
}

# all_json [nospend] -> usage_json over the Claude accounts and the sources, a source whose parent
# pool is spent, unread or inside its reserve refused for `parent`: one key of a pool has room only
# when the pool does (`store fold`).
all_json() {
    USAGE_SOURCES=1 usage_json "$@" | acct_store fold
}
