# shellcheck shell=bash
# fleet-bench lib/findings.sh: Conclusions over counted facts and what answered them: the findings, respond, loop and health subcommands.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# health: the fleet's parts joined to the watches that probe them. The parts list and each watch's
# `flows:` names come from sentinel-manifest, a watch's reading from Sentinel's own <watch>.state
# (the files triage reads), so this runs no probe and asks no model. A watch with no reading yet
# (state "new") is not a live probe: it shows beside its part but does not make it covered.
# Rows: "<part> TAB <OK|TRIP/Q|TRIP|ERROR|UNCOVERED> TAB <watch=STATE, ...>", then "! TAB <watch> TAB <name>"
# for a `flows:` name that is no part (a renamed Flows row, or a part left out of the list).
health_rows() {
  local parts tags w p s lastrun err
  err=$(mktemp) || return 1
  # stderr stays out of the data and is shown only when the command fails
  parts=$($HEALTH_MANIFEST_CMD parts 2>"$err") || { say "health: cannot read the parts list: $(cat "$err")"; rm -f "$err"; return 1; }
  [ -n "$parts" ] || { rm -f "$err"; say "health: the parts list is empty"; return 1; }
  tags=$($HEALTH_MANIFEST_CMD tags "$TRIAGE_WATCHES" 2>"$err") || { say "health: cannot read the watch tags: $(cat "$err")"; rm -f "$err"; return 1; }
  rm -f "$err"
  # A dead Sentinel leaves every .state frozen, so a reading older than the watch's poll window
  # (sentinel-watch.sh, the rule every reader of a watch shares) is STALE, and counts as ERROR.
  tags=$(while IFS=$'\t' read -r w p; do
    [ -n "$w" ] || continue
    s=new; [ -r "$TRIAGE_WATCH_STATE/$w.state" ] && read -r s <"$TRIAGE_WATCH_STATE/$w.state"
    lastrun=""; [ -r "$TRIAGE_WATCH_STATE/$w.lastrun" ] && read -r lastrun <"$TRIAGE_WATCH_STATE/$w.lastrun"
    case "$s" in OK|TRIP|ERROR) watch_is_stale "$TRIAGE_WATCHES/$w.yaml" "$lastrun" "${BENCH_NOW:-}" && s=STALE ;; esac
    # A quarantined red (sentinel-watch.sh) is a warning, TRIP/Q: above OK, below TRIP, and the verdict
    # reads GAPS, not RED. A STALE reading still wins over it: a dead Sentinel is an ERROR.
    [ "$s" != TRIP ] || ! watch_quarantined "$TRIAGE_WATCH_STATE" "$w" "${BENCH_NOW:-}" || s=TRIP/Q
    printf '%s\t%s\t%s\n' "$w" "$p" "${s:-new}"
  done <<<"$tags")
  awk -F'\t' -v OFS='\t' '
    NR == FNR { if ($0 != "") order[++n] = $0; known[$0] = 1; next }
    { if (!($2 in known)) { stale[++ns] = $1 OFS $2; next }
      list[$2] = list[$2] (list[$2] == "" ? "" : ", ") $1 "=" $3
      r = ($3 == "ERROR" || $3 == "STALE") ? 4 : ($3 == "TRIP") ? 3 : ($3 == "TRIP/Q") ? 2 : ($3 == "OK") ? 1 : 0
      if (r > worst[$2]) worst[$2] = r }
    END {
      split("UNCOVERED OK TRIP/Q TRIP ERROR", name, " ")
      for (i = 1; i <= n; i++) print order[i], name[worst[order[i]] + 1], (order[i] in list ? list[order[i]] : "-")
      for (i = 1; i <= ns; i++) print "!", stale[i]
    }' <(printf '%s\n' "$parts") <(printf '%s' "$tags")
}

cmd_health() {
  local rows cov=0 verdict
  while [ $# -gt 0 ]; do
    case "$1" in
      --coverage) cov=1 ;;
      *) say "usage: fleet-bench health [--coverage]"; return 2 ;;
    esac
    shift
  done
  rows=$(health_rows) || return 1
  if [ "$cov" = 1 ]; then
    rows=$(awk -F'\t' '$1 == "!" { print "stale flows name: " $2 " names " $3; next } $2 == "UNCOVERED" { print $1 }' <<<"$rows")
    [ -z "$rows" ] || { echo "$rows"; return 1; }
    return 0
  fi
  verdict=$(awk -F'\t' '
    $1 == "!" { stale++; next }
    { n++; c[$2]++; if ($2 == "TRIP" || $2 == "ERROR") bad = bad (bad == "" ? "" : ", ") $1
      if ($2 == "TRIP/Q") q = q (q == "" ? "" : ", ") $1 }
    END {
      v = (c["TRIP"] + c["ERROR"] > 0) ? "RED" : (c["UNCOVERED"] + c["TRIP/Q"] + stale > 0) ? "GAPS" : "GREEN"
      printf "fleet health %s: %d parts, %d OK, %d TRIP, %d ERROR, %d UNCOVERED", v, n, c["OK"], c["TRIP"], c["ERROR"], c["UNCOVERED"]
      if (c["TRIP/Q"] > 0) printf ", %d TRIP/Q", c["TRIP/Q"]
      if (bad != "") printf " (down: %s)", bad
      if (q != "") printf " (quarantined: %s)", q
      if (stale > 0) printf ", %d stale flows names", stale
      printf "\n" }' <<<"$rows")
  awk -F'\t' '{ a[NR] = $1; b[NR] = $2; c[NR] = $3; if ($1 != "!" && length($1) > w) w = length($1) }
    END { for (i = 1; i <= NR; i++)
      if (a[i] == "!") printf "%-*s  %-9s  %s\n", w, "?", "STALE", b[i] " names " c[i]
      else printf "%-*s  %-9s  %s\n", w, a[i], b[i], c[i] }' <<<"$rows"
  echo "$verdict"
  grep -qE $'\t(TRIP|ERROR)\t' <<<"$rows" && return 1
  return 0
}

finding_limits() {
  local file='{}'
  [ -r "$KPI_THRESHOLDS" ] && file=$(kpi_lines | grep -E '^finding_[a-z_]+=' | kv_json)
  # bounded: d is the rule defaults and f the limits conf, both conf-sized
  jq -cn --argjson d "$FINDING_DEFAULTS" --argjson f "$file" '$d + ($f | with_entries(select(.value != null)))'
}

# finding_facts <now> -> everything the rules read, as one object; a source that could not be read is
# null. Demand is the time average of live sessions, so a straggler on an empty project is not a full load.
finding_facts() {
  local t="$1" s0 s1 s2 merges live=''
  s0=$(prom_snapshot "$t" match) && s1=$(prom_snapshot $((t - FINDING_SAMPLE_S))) && s2=$(prom_snapshot $((t - 2 * FINDING_SAMPLE_S))) \
    || s0='null' s1='null' s2='null'
  merges=$(merge_rows "$t")
  # bounded: since and t are epochs
  live=$(jq -c --argjson since $((t - 86400)) --argjson t "$t" \
    'select(.epoch > $since and .epoch <= $t and (.bucket == "WORKING" or .bucket == "STALLED")) | {epoch, project}' <(progress_cat)) || return 1
  # bounded: t and every are numbers; the snapshots, merges and live rows ride files
  jq -cn --argjson t "$t" --slurpfile s0 <(printf '%s\n' "$s0") --slurpfile s1 <(printf '%s\n' "$s1") --slurpfile s2 <(printf '%s\n' "$s2") --rawfile m <(printf '%s\n' "$merges") \
      --argjson every "$FINDING_SAMPLE_S" --slurpfile p <(printf '%s\n' "$live") '
    def avg_live($span): map(select(.epoch > $t - $span)) | length * $every / $span;
    ($m | split("\n") | map(select(. != "") | split("\t"))) as $rows
    | {t: $t, prom: [$s0[0], $s1[0], $s2[0]],
       unfetched: [$rows[] | select(.[0] | startswith("!")) | .[0][1:]],
       merges: ($rows | map(select(.[0] | startswith("!") | not)) | group_by(.[0]) | map({key: .[0][0], value: map(.[1] | tonumber)}) | from_entries),
       live: ($p | group_by(.project) | map({key: .[0].project, value: {avg_24h: avg_live(86400), avg_2h: avg_live(7200)}}) | from_entries)}'
}

# A pool whose own cc:pool_slots is 0 is switched off (a scale set at maxRunners 0, Unity off 2026-11-29): no job in it
# can start, so its starved row is a report that says so, with the pool's own slots, never the fleet slots read as
# demand (ar-7201: 0/580) and never the human's after the hour (finding_stamp).
# own_slots: with no matching slots read, a starved pool reads its own slots and the jobs of its kind running. The
# fleet sum ($fu) counts slots no job of the kind can take (2026-12-01: unity read 22/640 with 12 slots of its own,
# hc-1457), so it stands in only for a pool with no slots row. A slot runs every kind its caps take, so the kind
# can fill fewer slots than are taken (ar-3729): finding_rows reads a low share as unread, never as labels.
FINDING_JQ='def pool_off($n): "pool off, \($n) jobs queued: its scale set max is 0, so none can start; switched off, not short of capacity";
def own_slots($a; $pool; $fu): ($a["cc:pool_slots"][$pool]) as $s | if $s != null then {u: (($a["cc:pool_busy"][$pool]) // 0), s: $s} else $fu end;'

# finding_rows <facts> -> one object per rule firing now. Pure: the same facts give the same rows.
finding_rows() {
  jq -c --slurpfile l <(finding_limits) --slurpfile required <(printf '%s\n' "$FINDING_REQUIRED") "$JQ_LIB$FINDING_JQ"'
    $l[0] as $l | $required[0] as $required | def pct: . * 100 | round;
    def row($rule; $scope; $class; $numbers; $window; $source; $conclusion; $cost):
      {rule: $rule, scope: $scope, decision_class: $class, evidence: {numbers: $numbers, window: $window, source: $source},
       conclusion: $conclusion, cost: $cost};
    def units: if . == null then "?" else round1 end;
    .t as $t | .prom as $p | .
    | ( .unfetched[] | row("blind"; "merges:\(.)"; "report"; {}; "now"; "git log";
          "merges for \(.) unreadable (no mapped repo, or the fetch failed), so throughput-drop is off for it"; "") ),
      ( if $p[0] == null then row("blind"; "prom"; "report"; {}; "now"; "prometheus";
          "prometheus unreadable, so starved and host-overload are off"; "") else empty end ),
      ( select($p[0] != null) | $p[0] as $a | $required[] | select($a[.] == null)
        | row("blind"; "prom:\(.)"; "report"; {}; "now"; "prometheus"; "\(.) is missing, so the rules that read it are off"; "") ),
      ( select($p[0] != null) | $p[0] as $a | $p[1] as $b | $p[2] as $c
        # The fleet slots: the pools cc:pool_slots lists; pool="gates" has a busy row and no slots (ar-1836).
        | ($a["cc:pool_slots"] // {}) as $ps
        | (if ($ps | length) > 0 then {u: (($a["cc:pool_busy"] // {}) | del(.gates) | add // 0), s: ($ps | add)} else {u: null, s: null} end) as $fu
        | ( ($a["cc:pool_oldest_wait_seconds"] // {}) | to_entries[] | .key as $pool | .value as $w
            | (($a["cc:pool_waiting"][$pool]) // 0) as $n
            | select($w >= $l.finding_pool_wait_s and $n > 0)
            | ([($a["cc:pool_waiting_repo"] // {}) | keys[] | select(startswith($pool + "/")) | ltrimstr($pool + "/")]
               | if length > 0 then . else null end) as $repos
            # The slots that can take the waiting jobs, when the reader could tell: the other slots of
            # the pool may lack their labels, so its total busy/slots says nothing about those jobs.
            | ($a["cc:pool_match_slots"][$pool]) as $ms | ($a["cc:pool_match_busy"][$pool]) as $mu | ($a["cc:pool_match_runners"][$pool]) as $mr
            | ([($a["cc:pool_match_labels"] // {}) | keys[] | select(startswith($pool + "/")) | ltrimstr($pool + "/")] | first) as $want
            | ($ms == null and $a["cc:pool_match_unread"] != null) as $unread
            | ($ps[$pool]) as $s | own_slots($a; $pool; $fu) as $own
            | ($s == 0) as $off | (if ($off | not) and $ms != null and $mu != null then {u: $mu, s: $ms} else $own end) as $k
            # A pool or fleet total covers hosts that cannot take the job, so it never decides labels: only the matching slots do.
            # bind: capacity when the slots that fit are full, labels when slots sit free, none can
            # take the job, or the jobs carry no pool label (pool "other": pinned to one host, say), so
            # more sessions add no demand to it. admission when the slots that fit are full but most runners
            # with the labels are parked or offline: on 2026-11-18 a playground gate waited 4h41m on 3
            # admitted of about 13 Unity runners, read as demand, and nobody looked at the hosts (ar-3132).
            | (if $off then "off" elif $pool == "other" or ($ms != null and $k.s == 0 and $mr == 0) or ($ms != null and $mu != null and $k.s > 0 and ($k.u / $k.s) < $l.finding_pool_idle_share)
               then "labels"
               elif $ms != null and $mr != null and $mr > 0 and ($ms / $mr) < $l.finding_pool_admitted_share then "admission"
               else "capacity" end) as $bind
            # Jobs pinned to a host (a host-<name> label) wait on the slots of that host by choice:
            # with those all busy, no label or admission is wrong.
            | ($pool == "other" and $ms != null and $ms > 0 and $mu >= $ms
               and (($want // "") | split(" | ") | length > 0 and all(.[]; test("(^|,)host-")))) as $pinned
            | row("starved"; "pool:\($pool)"; (if $off then "report" else "shepherd" end); {waiting: $n, busy: $k.u, slots: $k.s, oldest_s: $w}
                + (if $ms != null then (if $s == null then {fleet_busy: $own.u, fleet_slots: $own.s} else {pool_busy: $own.u, pool_slots: $own.s} end) + {labels: $want, runners: $mr} elif $unread then {match_unread: 1} else {} end); "now"; "cc:pool_*";
                (if $off then pool_off($n) else "oldest job waited \($w | dur) with \($k.u | units)/\($k.s | units) slots busy"
                + (if $unread then " (the slots matching its labels unread)" else "" end)
                + (if $s == null and $ms == null then " in the fleet (the pool has no slots row)" else "" end)
                + (if $ms != null then " among those matching its labels (\($want // "?")), \($own.u | units)/\($own.s | units) \(if $s == null then "in the fleet" else "in the pool" end)" else "" end) + ": "
                + (if $pinned then "the jobs are pinned to a host, so the slots of the pin bind, not the pool" elif $bind == "labels" then "admission or labels bind, not capacity" elif $bind == "admission" then "only \($ms) of the \($mr) runners with its labels take jobs, the rest parked or offline: admission or host health binds, not demand" elif $ms == null and $s != null and $s > 0 and ($k.u / $k.s) < $l.finding_pool_idle_share then "its own jobs hold \($k.u | units) of its \($k.s | units) slots; jobs of other kinds may hold the rest, or labels bind, unread" else "demand is over the \(if $ms != null then "matching slots'"'"'" else "pool'"'"'s" end) capacity" end) end);
                "\($n) jobs waiting") + {repos: $repos, bind: $bind} ),
          ( ($a["cc:host_load1"] // {}) | to_entries[] | .key as $h | .value as $v | ($a["cc:host_cores"][$h]) as $n
            | select($n != null and $n > 0)
            | [$v, ($b["cc:host_load1"][$h]), ($c["cc:host_load1"][$h])] as $vs
            | select(($vs | all(. != null and . / $n >= $l.finding_host_load_per_core)))
            | row("host-overload"; $h; "report"; {load: $v, cores: $n, per_core: ($v / $n | round1)}; "3 samples"; "cc:host_load1, cc:host_cores";
                "load \($v | round1) on \($n) cores for 20m (\($v / $n | round1)x)"; "") ) ),
      ( .unfetched as $u | .live as $live | .merges | to_entries[] | .key as $proj | .value as $e
        | select(($u | index($proj)) == null) | ($live[$proj]) as $d
        | ($e | map(select(. > $t - 86400 and . <= $t)) | length / 24) as $base
        | ($e | map(select(. > $t - 7200 and . <= $t)) | length / 2) as $now
        | select($d != null and $base >= $l.finding_merge_floor_h and $now < $l.finding_merge_ratio * $base
                 and $d.avg_2h >= $l.finding_live_floor and $d.avg_2h >= $l.finding_demand_ratio * $d.avg_24h)
        | row("throughput-drop"; $proj; "human"; {merges_h_2h: $now, merges_h_24h: ($base | round1), live_2h: ($d.avg_2h | round1), live_24h: ($d.avg_24h | round1)};
            "2h against 24h"; "git log --first-parent, progress.jsonl";
            "merges \($now)/h against \($base | round1)/h with sessions still working (\($d.avg_2h | round1) live, usual \($d.avg_24h | round1)): something between gate and merge binds";
            "\(($base - $now) * 2 | round) merges behind in 2h") )' <<<"$1"
}

# finding_stamp <now> -> rows on stdin with their episode. An episode is the time a rule first fired
# for a scope, and it outlives a gap shorter than finding_clear_min, so a rule that flickers is one
# episode and a recurrence is a new one. The fact is what the ledger pages once.
finding_stamp() {
  local t="$1" prior=/dev/null
  [ -s "$FINDINGS" ] && prior=$FINDINGS
  # bounded: t is an epoch, l the limits conf
  jq -c --argjson t "$t" --argjson l "$(finding_limits)" --slurpfile p "$prior" "$JQ_LIB"'
    ($p | map(select(.epoch < $t and .epoch >= $t - $l.finding_clear_min * 60)) | group_by([.rule, .scope])
     | map(max_by(.epoch) | {key: "\(.rule)/\(.scope)", value: .}) | from_entries) as $last
    | ($last["\(.rule)/\(.scope)"].episode // $t) as $ep
    | . + {epoch: $t, at: ($t | iso), episode: $ep, fact: "\(.rule) \(.scope) @\($ep)"}
    | if (.rule == "starved" or .rule == "host-overload") and .bind != "off" and $t - $ep >= $l.finding_human_after_min * 60
      then .decision_class = "human" else . end'
}

# finding_blind <scope> <source> <conclusion> -> one unstamped row, for a source no rule could read
finding_blind() {
  jq -cn --arg s "$1" --arg src "$2" --arg c "$3" \
    '{rule: "blind", scope: $s, decision_class: "report", evidence: {numbers: {}, window: "now", source: $src}, conclusion: $c, cost: ""}'
}

# findings_run <now>: evaluate and append. Never fails the sample that calls it, and a failed evaluation
# leaves a row, because no rows is what a healthy pass looks like.
findings_run() {
  local facts rows
  mkdir -p "$DIR"
  { facts=$(finding_facts "$1") && [ -n "$facts" ] && rows=$(finding_rows "$facts" | finding_stamp "$1"); } \
    || rows=$(finding_blind findings "fleet-bench" "the rules could not be evaluated, so nothing here is a healthy read" | finding_stamp "$1")
  [ -z "$rows" ] || printf '%s\n' "$rows" >> "$FINDINGS"
  printf '%s\n' "$1" > "$FINDINGS_PASS"
}

# findings_open <now> -> the newest row of each finding still inside its episode, worst class first. A
# store nobody has evaluated lately says so first, because its emptiness is not health.
findings_open() {
  local t="$1" limits last store=/dev/null
  limits=$(finding_limits)
  [ -s "$FINDINGS" ] && store=$FINDINGS
  last=$(cat "$FINDINGS_PASS" 2>/dev/null)
  if [ $((t - ${last:-0})) -gt "$(jq '.finding_clear_min * 60 | floor' <<<"$limits")" ]; then
    # bounded: a number (epoch seconds, count or limit), not a collection
    finding_blind sampler "findings.last" "no evaluation since $(jq -rn --argjson e "${last:-0}" "$JQ_LIB"'$e | if . == 0 then "ever" else hm end'), so this list is not current" | finding_stamp "$t"
  fi
  # bounded: t is an epoch, l the limits conf
  jq -cn --argjson t "$t" --argjson l "$limits" --slurpfile f "$store" '
    $f | map(select(.epoch <= $t)) | group_by([.rule, .scope]) | map(max_by(.epoch))
    | map(select($t - .epoch <= $l.finding_clear_min * 60))
    | sort_by(({human: 0, shepherd: 1, report: 2}[.decision_class]), .episode) | .[]'
}

cmd_findings() {
  case "${1:-}" in
    --run) findings_run "$(now)"; return ;;
    --json) findings_open "$(now)"; return ;;
    ""|--open) ;;
    *) say "usage: fleet-bench findings [--open|--json|--run]"; return 2 ;;
  esac
  local rows
  rows=$(findings_open "$(now)")
  [ -n "$rows" ] || { echo "findings: none open"; return 0; }
  jq -r "$JQ_LIB"'[.decision_class, .rule, .scope, "since \(.episode | hm)", .conclusion + (if .cost != "" then " (\(.cost))" else "" end)] | @tsv' <<<"$rows" |
    awk -F'\t' '{ printf "%-8s %-15s %-24s %-15s %s\n", $1, $2, $3, $4, $5 }'
}

cmd_respond() {
  local fact="${1:-}" actor="${2:-}" action="${3:-}" ref="${4:-}"
  if ! [[ "$fact" =~ ^[a-z-]+\ [^\ ]+\ @[0-9]+$ ]] || [ -z "$actor" ] || [[ " $RESPONSE_ACTIONS " != *" $action "* ]]; then
    say "usage: fleet-bench respond '<rule> <scope> @<episode>' <actor> <${RESPONSE_ACTIONS// /|}> [ref]"
    return 2
  fi
  mkdir -p "$DIR"
  # bounded: a number (epoch seconds, count or limit), not a collection
  jq -cn --argjson t "$(now)" --arg f "$fact" --arg a "$actor" --arg x "$action" --arg r "$ref" \
    '{epoch: $t, fact: $f, actor: $a, action: $x, ref: $r}' >> "$RESPONSES"
}

# loop_episodes <now> <since> -> one object per finding episode begun since <since> and seen on two
# samples or more (one is noise, as fleet-lead reads it), report class left out: when it reached class
# human, its responses, minutes from the episode to its first response that is not a page, whether
# it still fires, and dark.
loop_episodes() {
  local f=/dev/null r=/dev/null
  [ -s "$FINDINGS" ] && f=$FINDINGS
  [ -s "$RESPONSES" ] && r=$RESPONSES
  # bounded: t and since are epochs, l the limits conf
  jq -cn --argjson t "$1" --argjson since "$2" --argjson l "$(finding_limits)" --slurpfile f "$f" --slurpfile r "$r" '
    ($r | map(select(.epoch <= $t)) | group_by(.fact) | map({key: .[0].fact, value: .}) | from_entries) as $resp
    | $f | map(select(.decision_class != "report" and .episode >= $since and .epoch <= $t)) | group_by(.fact)[]
    | select(length > 1)
    | (map(select(.decision_class == "human")) | min_by(.epoch) | .epoch?) as $human
    | ($resp[.[0].fact] // []) as $rs
    | ($rs | map(select(.action != "paged")) | min_by(.epoch) | .epoch?) as $acted
    | (max_by(.epoch) | .epoch) as $last
    | {fact: .[0].fact, rule: .[0].rule, scope: .[0].scope, episode: .[0].episode, last: $last,
       open: ($t - $last <= $l.finding_clear_min * 60), human_at: $human, responses: ($rs | sort_by(.epoch) | map(.action)),
       first_response_min: (if $acted == null then null else ($acted - .[0].episode) / 60 | round end),
       dark: ($human != null and $acted == null)}'
}

cmd_loop() {
  local t rows
  case "${1:-}" in ""|--json|--firing) ;; *) say "usage: fleet-bench loop [--json|--firing]"; return 2 ;; esac
  t=$(now)
  rows=$(loop_episodes "$t" $((t - LOOP_WINDOW_S))) || return 1
  if [ "${1:-}" = --json ]; then [ -z "$rows" ] || printf '%s\n' "$rows"; return 0; fi
  # The daily briefing's Needs you line: one sentence per dark episode still firing, nothing when none.
  if [ "${1:-}" = --firing ]; then
    # bounded: a number (epoch seconds, count or limit), not a collection
    [ -z "$rows" ] || jq -rs --argjson t "$t" 'sort_by(.episode)[] | select(.dark and .open)
      | "Finding \(.fact) has been yours for \((($t - .human_at) / 60) | floor)m and still fires, with nothing done but a page. Run fleet-bench loop."' <<<"$rows"
    return 0
  fi
  [ -n "$rows" ] || { echo "loop: no finding episodes in 7d"; return 0; }
  jq -rs "$JQ_LIB"'
    "loop, 7d: \(length) episodes, \(map(select(.dark)) | length) dark (\(map(select(.dark and .open)) | length) still firing), \(map(.first_response_min | numbers) | median | if . == null then "no act recorded" else "first response after \(.)m median" end)",
    (sort_by(.episode)[] | [(if .dark then "DARK" elif .first_response_min != null then "\(.first_response_min)m" else "-" end),
       (if .open then "firing" else "cleared" end), .fact,
       (.responses | if length == 0 then "no response" else join(",") end)] | @tsv)' <<<"$rows" |
    awk -F'\t' 'NR == 1 { print; next } { printf "%-6s %-8s %-40s %s\n", $1, $2, $3, $4 }'
}
