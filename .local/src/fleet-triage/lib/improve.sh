# shellcheck shell=bash
# fleet-triage lib/improve.sh: One KPI past its threshold at a time with a check written first: the improve subcommand (file, claim, list) and the retro verdicts on claims whose PR landed.
# Function definitions only, and TRIAGE_WRITER; the entry point sources it (docs/architecture.md "Fleet code").

# The writer fleet-bench's caused rows name (their origin), and the runner name notes must see to take that
# --origin and to let it retire them.
TRIAGE_WRITER=fleet-bench # mechanism: the runner name notes vouches an origin by, no operator choice

# improve_closes <live claims json> -> the record of how each claim's subject closed, one notes-log
# line each: the log since the oldest claim, plus for a row the log has no close for, its close from
# the feed (`notes board --json --id`, whose marker holds every close however it was made). Why:
# ar-579 and ar-596 closed with no log line, so their claims never got a verdict and held the cap
# (ar-4768). Fails when the log cannot be read; an unreadable feed adds nothing.
improve_closes() {
  local days log feed='{"rows":[]}' i
  local -a ids=()
  # bounded: a number, flag or timestamp
  days=$(jq -r --argjson now "$(now)" 'if length == 0 then 1 else ($now - (map(.at) | min)) / 86400 | floor + 2 end' <<<"$1") || return 1
  log=$($BENCH_LOG_CMD --days "$days") || return 1
  while IFS= read -r i; do ids+=(--id "$i"); done < <(jq -r '[.[].subject | select(startswith("item:") | not)] | unique | .[]' <<<"$1")
  [ "${#ids[@]}" = 0 ] || feed=$($BENCH_NOTES_CMD board --json "${ids[@]}" 2>/dev/null) || feed='{"rows":[]}'
  jq -e '.rows | type == "array"' >/dev/null 2>&1 <<<"$feed" || feed='{"rows":[]}'
  # A row with an open copy has not closed (a reopened row's old close stays in its version note). A
  # feed close is a date, so it is read as that day's end, which never starts the verdict wait early.
  jq -c --slurpfile log <(printf '%s\n' "$log") '
    ($log | map(select(.action | IN("done", "dropped", "dup")) | .id)) as $logged
    | [.rows[] | select(.state != "done") | .id] as $reopened
    | $log[], (.rows[] | select(.state == "done" and .closed != null and (.id | IN($logged[]) | not) and (.id | IN($reopened[]) | not))
        | {id, ts: "\(.closed)T23:59:59Z",
           action: (if ((.marker // "") | test("(^| )dropped")) then "dropped" elif .dup then "dup" else "done" end),
           why: (if (.prs // []) == [] then null else "pr:\(.prs[-1])" end)})' <<<"$feed"
}

# improve_live_closes -> improve_closes for the live claims; [] when none or the log cannot be read
improve_live_closes() {
  local claims
  claims=$(effect_lines | jq -sc "$IMPROVE_JQ"'live') && [ "$claims" != "[]" ] && improve_closes "$claims" || true
}

# improve_pick <kpi json> -> the KPI furthest past its threshold that no live claim owns, as
# {kpi, value, threshold, bound, last}; nothing when none is.
# board_days and board_open are never picked: a session whose job is shrinking the board would
# delete rows the human filled on purpose. Nor is
# systems_no_skill: it is report-only, since a system with no skill yet is a gap to read, not a red.
# The churn_* rows are report-only too: a row filed to bring runtime merges down is itself runtime churn,
# and the runtime-churn watch is what reports them.
improve_pick() {
  jq -c --slurpfile e <(effect_lines) --slurpfile waiting <(improve_waiting) "$IMPROVE_JQ"'
    ($e | live | map(.kpi) + $waiting[0]) as $owned
    | [to_entries[] | select(.value.status == "past" and (.key | IN("board_days", "board_open", "systems_no_skill") | not) and (.key | startswith("churn_") | not) and (.key | IN($owned[]) | not))
       | {kpi: .key, value: .value["7d"], threshold: .value.threshold, bound: .value.bound, gap: (.value | gap)}]
    | sort_by(-.gap) | first // empty
    | del(.gap) | . + {last: (.kpi as $k | $e | last_verdict($k))}' <<<"$1"
}

# improve_target <kpi json> <kpi> -> the KPI as {kpi, value, threshold, bound}, or a why and a failure:
# it must be past its threshold and unclaimed. One subject may claim each KPI its lever moves.
improve_target() {
  local why
  why=$(jq -r --arg k "$2" --slurpfile e <(effect_lines) --slurpfile waiting <(improve_waiting) "$IMPROVE_JQ"'
    ($e | live) as $live | .[$k] as $v
    | if $v == null then "no KPI named \($k)"
      elif $v.status != "past" then "\($k) is not past its threshold (\($v.status))"
      elif ($live | any(.kpi == $k)) then "\($k) is already claimed by \([$live[] | select(.kpi == $k) | .subject] | first)"
      elif ($waiting[0] | index($k)) then "a row tagged #kpi/\($k) waits in the outbox; fleet-triage improve claims it once inbox-triage gives it an id"
      else empty end' <<<"$1") || return 1
  [ -z "$why" ] || { say "improve: $why"; return 1; }
  jq -c --arg k "$2" '.[$k] | {kpi: $k, value: .["7d"], threshold, bound}' <<<"$1"
}

# improve_claim_write <subject> <{kpi, value, threshold, bound}>: append the claim, its baseline
improve_claim_write() {
  mkdir -p "$DIR"
  # bounded: a number, flag or timestamp
  jq -c --argjson at "$(now)" --arg s "$1" \
    '{type: "claim", at: $at, kpi, subject: $s, from: .value, bound, threshold}' <<<"$2" >> "$EFFECT"
}

# improve_add <text> <detail> [<reason>] [<cause>] -> the new row's id on the agent board; 3 when its twin
# is open, or when the queue item that owns its cause refused it (owner-check). A <reason> is a slug of
# priority-reasons.tsv for the priority the text names; with none the row is filed as the text says, and
# the priority pass judges it. A <cause> (retro's kpi rows, which retro_retire closes) is filed as
# fleet-bench's; with none the row is the caller's, as `improve file` from a session is.
improve_add() {
  local out rc=0 why=() cause=() name=${AGENTCTL_NAME:-}
  [ -z "${3:-}" ] || why=(--why "$3")
  [ -z "${4:-}" ] || { cause=(--cause "$4"); name=$TRIAGE_WRITER; }
  out=$(AGENTCTL_NAME=$name $BENCH_NOTES_CMD ptask "$KPI_BOARD" --owner agent add "$1" --detail "$2" "${why[@]}" --origin "$TRIAGE_WRITER" "${cause[@]}") || rc=$?
  [ "$rc" = 0 ] || return "$rc"
  grep -oE '<!-- id:[a-z]+-[0-9]+' <<<"$out" | awk 'NR==1' | sed 's/^<!-- id://' | grep . ||
    { say "improve: the row was added but notes printed no id, so nothing claims it"; return 1; }
}

# improve_kpis -> the KPI json, once each row tagged #kpi/<k> is claimed (improve_adopt)
improve_kpis() {
  local json
  json=$(kpi_now "$(now)") || { say "improve: kpi unreadable"; return 2; }
  improve_adopt "$json"
  printf '%s\n' "$json"
}

# improve_waiting -> the KPIs an outbox line waiting for inbox-triage is tagged #kpi/<k> for, as a json
# array: that line owns its KPI until it has an id and improve_adopt claims it. [] when the outbox
# cannot be read.
improve_waiting() {
  { $BENCH_NOTES_CMD outbox list 2>/dev/null || true; } | grep -oE '#kpi/[a-z0-9_]+' | sed 's|^#kpi/||' | jq -Rnc '[inputs] | unique'
}

# improve_adopt <kpi json>: claim each KPI past its threshold that no live claim owns, for a row of
# this fleet's board lane (KPI_BOARD, agent, BENCH_PROFILE) the feed tags #kpi/<k> and no claim has
# named: an open row before a closed one, then the newest. The tag is the row's claim, so a row
# `improve file` sent to the outbox (notes add exit 4, no id yet) and a row filed by hand are claimed
# once they have an id. The baseline is the row's own `check: kpi <k> from <v>` detail, written when it
# was filed; an open row without one starts from the 7d value now, and a closed one without one, or a
# dup, is left: its fix already moved the number. Why: ar-11979, three passes each filed a cost_per_pr
# row to the outbox and none was claimed, so the improve line stayed due and tripped shepherd-stuck.
# Writes nothing when the feed cannot be read.
improve_adopt() {
  local feed c
  bench_profile || return 0
  feed=$($BENCH_BOARD_CMD 2>/dev/null) || return 0
  jq -c --slurpfile e <(effect_lines) --slurpfile k <(printf '%s\n' "$1") --arg p "$KPI_BOARD" --arg prof "$BENCH_PROFILE" "$IMPROVE_JQ"'
    $k[0] as $k | ($e | map("\(.subject) \(.kpi)")) as $seen | ($e | live | map(.kpi)) as $owned
    | [((.rows // [])[] | {open: true} + .), ((.done // [])[] | {open: false} + .)
       | select(.project == $p and .owner == "agent" and .profile == $prof and .dup == null)
       | select((.id // "") | test("^[a-z]+-[0-9]+$")) | . as $r
       | (.tags // [])[] | select(startswith("kpi/")) | ltrimstr("kpi/") as $kpi
       | select($k[$kpi].status == "past" and ($kpi | IN($owned[]) | not) and ("\($r.id) \($kpi)" | IN($seen[]) | not))
       | ([($r.details // [])[] | capture("^check: kpi \($kpi) from (?<v>-?[0-9.]+) ") | .v | tonumber] | first) as $from
       | select($from != null or $r.open)
       | {kpi: $kpi, subject: $r.id, open: $r.open, n: ($r.id | sub("^[a-z]+-"; "") | tonumber), value: ($from // $k[$kpi]["7d"])}]
    | sort_by(.open, .n) | reduce .[] as $c ({}; .[$c.kpi] = $c) | .[]
    | {subject, kpi, value, threshold: $k[.kpi].threshold, bound: $k[.kpi].bound}' <<<"$feed" 2>/dev/null |
  while IFS= read -r c; do
    improve_claim_write "$(jq -r .subject <<<"$c")" "$c"
  done
}

# improve [--json]: the pick; exit 1 when nothing is due
improve_show() {
  local json pick
  json=$(improve_kpis) || return 2
  pick=$(improve_pick "$json") || return 2
  [ -n "$pick" ] || return 1
  if [ "$1" = --json ]; then printf '%s\n' "$pick"; return 0; fi
  jq -r '"\(.kpi) 7d \(.value) past \(.bound) \(.threshold)" + (if .last then ", last \(.last.subject) \(.last.verdict)" else "" end)' <<<"$pick"
}

# improve file <kpi> <text>: add the row tagged #kpi/<kpi> with its check as a detail line, and
# claim it with the KPI's 7d value now as the baseline. A KPI past its bar is a measured fault, so the row
# carries --why runtime-fault, one of the reasons the agent-runtime admission gate takes from a session (private .config/agentctl/QUEUE.md, "Admission"; fault and feature are not among them)
improve_file() {
  local json t text id rc=0
  json=$(improve_kpis) || return 2
  t=$(improve_target "$json" "$1") || return 1
  text="$2 #kpi/$1"
  row_size_default text
  # bounded: a numeric setting
  id=$(improve_add "$text" "$(jq -r --argjson d "$BENCH_EFFECT_DAYS" \
    '"check: kpi \(.kpi) from \(.value) (\(.bound) \(.threshold)), read \($d)d after the PR lands; kpi-thresholds is not edited"' <<<"$t")" runtime-fault) || rc=$?
  case $rc in
    0) ;;
    3) say "improve: a row with that text is already open; claim it: fleet-triage improve claim $1 <its id>"; return 3 ;;
    4) say "improve: the row went to the outbox for inbox-triage; fleet-triage improve claims it by its #kpi/$1 tag once it has an id"; return 0 ;;
    *) say "improve: the add failed ($rc)"; return 1 ;;
  esac
  improve_claim_write "$id" "$t"
  printf '%s claims %s from %s\n' "$id" "$1" "$(jq -r .value <<<"$t")"
}

# improve claim <kpi> <ar-N|item:slug>: record a row or queue item that already owns the KPI; the
# board is not written
improve_claim() {
  local json t
  [[ "$2" =~ ^([a-z]+-[0-9]+|item:[a-z0-9][a-z0-9-]*)$ ]] || { say "improve: claim takes a row id (ar-N) or item:<slug>, not $2"; return 2; }
  json=$(improve_kpis) || return 2
  t=$(improve_target "$json" "$1") || return 1
  improve_claim_write "$2" "$t"
  printf '%s claims %s from %s\n' "$2" "$1" "$(jq -r .value <<<"$t")"
}

# improve list [--json]: the live claims with their age, and the newest verdicts
improve_list() {
  local rows
  # bounded: a number, flag or timestamp
  rows=$(effect_lines | jq -sc --argjson now "$(now)" --slurpfile c <(improve_live_closes) "$IMPROVE_JQ"'
    (open_live($c) | map(.subject)) as $open
    | {live: (live | map(. + {age_d: (($now - .at) / 86400 | floor), open: (.subject | IN($open[]))})), open_n: ($open | length),
     verdicts: (map(select(.type == "verdict")) | sort_by(.at) | reverse | .[:20])}') || return 1
  if [ "$1" = --json ]; then printf '%s\n' "$rows"; return 0; fi
  jq -r '"live claims: \(.live | length), \(.open_n) on open work",
    (.live[] | "  \(.subject) \(.kpi) from \(.from) (\(.bound) \(.threshold)), \(.age_d)d\(if .open then "" else ", closed: waits for its verdict" end)"),
    "verdicts:", (.verdicts[] | "  \(.subject) \(.kpi) \(.verdict) \(.from) -> \(.after // "-")\(if .pr then " (pr:\(.pr))" else "" end)")' <<<"$rows"
}

# improve_check: retro's read of each live claim. A row closed with a PR, or an item moved to done
# with one, BENCH_EFFECT_DAYS or more ago gets a verdict from the KPI's 7d value now against the
# claim's (move, the bound gives the direction); one closed with no PR, dropped, a dup or cancelled
# is unproven; one still open stays live. Regressed files one #high find-the-cause row and claims it when the add gives an id;
# flat and unproven end the claim, so the pick names the KPI again. Leaves IMPROVE_LINE (the outcome
# part), IMPROVE_WHY (when nothing was checked) and IMPROVE_FAIL.
# A row close's marker holds a bare `pr:N`, so the verdict's pr is the done queue item that landed
# the row (its `row` and each `<owner/repo>#N` in `pr` ending in #N, joined by "or") when one does; else it stays N, and the
# row says "PR N (repo unknown)". Why: a bare "revert 1765" named no repo and no proof the PR moved
# the KPI, and #1765 was the drain for landed_unverified, not its cause (ar-8315).
improve_check() {
  local claims log json since items v line verdict id n=0 imp=0 flt=0 reg=0 unp=0
  IMPROVE_LINE='' IMPROVE_WHY='' IMPROVE_FAIL=''
  claims=$(effect_lines | jq -sc "$IMPROVE_JQ"'live') || { IMPROVE_FAIL="effect ledger unreadable"; return 1; }
  if [ "$claims" = "[]" ]; then IMPROVE_WHY="no live improvement claim"; return 0; fi
  log=$(improve_closes "$claims") || { IMPROVE_FAIL="notes log unreadable"; return 1; }
  json=$(kpi_now "$(now)") || { IMPROVE_FAIL="kpi unreadable"; return 1; }
  # The done items from a day before the oldest live claim: a claim made at landing may follow its item's close.
  # bounded: a number, flag or timestamp
  since=$(date -d "@$(jq -r --argjson now "$(now)" '(map(.at) | min // $now) - 86400' <<<"$claims")" +%F)
  items=$(bench_read $BENCH_DONE_ITEMS_CMD --since "$since" 2>/dev/null | jq -c 'if type == "array" then .[] else . end') ||
    { say "retro: the queue's done items are unreadable, so a row close's PR keeps its bare number"; items=''; }
  # bounded: a number, flag or timestamp; a numeric setting; one number per KPI, a fixed set
  v=$(jq -c --argjson now "$(now)" --argjson d "$BENCH_EFFECT_DAYS" --argjson flat "$BENCH_EFFECT_FLAT" \
      --argjson k "$json" --slurpfile log <(printf '%s\n' "$log") --slurpfile items <(printf '%s\n' "$items") "$JQ_LIB"'
    .[] | . as $c | ($c.subject | ltrimstr("item:")) as $slug | ($c.subject | startswith("item:")) as $item
    | [$log[] | select(if $item then .item == $slug and ((.action == "item-moved" and .to == "done") or .action == "item-cancelled")
                       else .id == $c.subject and (.action | IN("done", "dropped", "dup")) end)
       | {at: (.ts | epoch),
          pr: (if $item then .pr else first((.why // "") | capture("pr:(?<p>[^ ;]+)") | .p) end // null)}]
    | (sort_by(.at) | last) as $close
    | (if $close == null or $item or (($close.pr // "") | tostring | test("^[0-9]+$") | not) then $close
       else ([$items[] | select(((.row // "") | split(":") | last) == $c.subject) | (.pr // "") | tostring | split(" ")[]
              | select(endswith("#\($close.pr)"))] | unique) as $named
         | if $named == [] then $close else $close + {pr: ($named | join(" or "))} end end) as $close
    | if $close == null then empty
      elif $close.pr == null then {verdict: "unproven", after: null}
      elif $now < $close.at + $d * 86400 then empty
      else (($k[$c.kpi] // {})["7d"]) as $a
        | move($c.from; $a; (if $c.bound == "max" then -1 else 1 end); $flat) as $m
        | if $m == "-" then empty else {verdict: $m, after: $a} end end
    | {type: "verdict", at: $now, kpi: $c.kpi, subject: $c.subject, from: $c.from, pr: $close.pr,
       bound: $c.bound, threshold: $c.threshold} + .' <<<"$claims") || { IMPROVE_FAIL="check unreadable"; return 1; }
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    verdict=$(jq -r .verdict <<<"$line") id=''
    if [ "$verdict" = regressed ]; then
      local rc=0 text
      text=$(jq -r '(.pr | tostring | if contains("#") then . else "PR \(.) (repo unknown)" end) as $p
        | "fix(kpi): find why \(.kpi) went from \(.from) to \(.after) after \($p); revert it only if it is the cause #kpi/\(.kpi) #high #size/s"' <<<"$line")
      # bounded: a numeric setting
      id=$(improve_add "$text" "$(jq -r --argjson d "$BENCH_EFFECT_DAYS" \
        '"check: kpi \(.kpi) from \(.after) (\(.bound) \(.threshold)), read \($d)d after the PR lands; kpi-thresholds is not edited"' <<<"$line")" runtime-fault "kpi:$(jq -r .kpi <<<"$line")") || rc=$?
      # 3 (a twin is open) and 4 (the row waits in the outbox) print no id: the verdict still ends this claim, or each pass files the row again (ar-10995).
      case $rc in 0|3|4) ;; *) IMPROVE_FAIL="the find-the-cause row for $(jq -r .subject <<<"$line") failed"; return 1 ;; esac
    fi
    printf '%s\n' "$line" >> "$EFFECT"
    [ -z "$id" ] || improve_claim_write "$id" "$(jq -c '{kpi, value: .after, threshold, bound}' <<<"$line")"
    n=$((n + 1))
    case $verdict in improved) imp=$((imp + 1)) ;; flat) flt=$((flt + 1)) ;; regressed) reg=$((reg + 1)) ;; *) unp=$((unp + 1)) ;; esac
  done <<<"$v"
  if [ "$n" = 0 ]; then IMPROVE_WHY="$(jq length <<<"$claims") improvement claims not yet due"; return 0; fi
  IMPROVE_LINE="$n checked: $imp improved, $flt flat, $reg regressed, $unp unproven"
}

# improve [--json] | file <kpi> <text> | claim <kpi> <ar-N|item:slug> | list [--json]
cmd_improve() {
  local usage="usage: fleet-triage improve [--json] | file <kpi> <text> | claim <kpi> <ar-N|item:slug> | list [--json]"
  case "${1:-}" in
    ""|--json) improve_show "${1:-}" ;;
    file) [ $# -eq 3 ] && [ -n "$3" ] || { say "$usage"; return 2; }; improve_file "$2" "$3" ;;
    claim) [ $# -eq 3 ] || { say "$usage"; return 2; }; improve_claim "$2" "$3" ;;
    list) improve_list "${2:-}" ;;
    *) say "$usage"; return 2 ;;
  esac
}

# retro_guard_rows -> one "check(lesson): guard <hash>:<TAB>text<TAB>priority" line per lesson whose sig
# hit in BENCH_GUARD_RECUR or more sessions after it was written, or that the dream
# sweep found again in BENCH_GUARD_SEEN or more sweeps (its seen marker, keyed by its file and title; a
# lesson with a sig is measured by its sig alone, so one lesson never has two rows):
# a lesson the fleet keeps relearning wants a hook, test or lint, and the lesson goes once that lands.
# Both kinds come from BENCH_LESSONS_CMD --seen, which exits non-zero when the lessons cannot be parsed.
# The text up to its first ", " is the row's title, the rest its detail line (upsert_split), so a
# ", " in the claim is written "; " to keep the claim and its count in the title.
# rc 3 when a lesson file did not read: the rows are those of the lessons that did.
retro_guard_rows() {
  local doc sig claim since file n key title last
  doc=$($BENCH_LESSONS_CMD --seen) && jq -e '.lessons and .seen' <<<"$doc" >/dev/null || return 1
  # bounded: a numeric setting
  jq -r --argjson min "$BENCH_GUARD_SEEN" '.lessons as $sigs | .seen[] | select(.seen >= $min)
    | select(.claim as $c | all($sigs[]; .claim != $c)) | [.title, .claim, .file, .last, .seen] | @tsv' <<<"$doc" |
  while IFS=$'\t' read -r title claim file last n; do
    key="check(lesson): guard $(printf '%s %s' "$file" "$title" | sha1sum | cut -c1-8):"
    printf '%s\t%s lesson "%s" was found again in %s dream sweeps, from %s, last %s; make it a hook, test or lint, then delete the lesson\t%s\n' \
      "$key" "$key" "${claim//, /; }" "$n" "$file" "$last" "$( [ "$n" -ge $((BENCH_GUARD_SEEN * 2)) ] && echo '#high' || echo '#low')"
  done
  # bounded: a numeric setting
  jq -r --argjson min "$BENCH_GUARD_RECUR" --slurpfile o <(outcomes_newest) '
    .lessons[] as $s | ([$o[] | select(((.lesson_hits // {})[$s.sig] // 0) > 0)] | length) as $n
    | select($n >= $min) | [$s.sig, $s.claim, $s.since, "\($s.project).md", $n] | @tsv' <<<"$doc" |
  while IFS=$'\t' read -r sig claim since file n; do
    key="check(lesson): guard $(printf '%s' "$sig" | sha1sum | cut -c1-8):"
    printf '%s\t%s lesson "%s" recurred in %s sessions, from %s, written %s; make it a hook, test or lint, then delete the lesson\t%s\n' \
      "$key" "$key" "${claim//, /; }" "$n" "$file" "$since" "$( [ "$n" -ge $((BENCH_GUARD_RECUR * 2)) ] && echo '#high' || echo '#low')"
  done
  # a lesson file that did not read: the rows above are those of the lessons that did
  ! jq -e '.unread' <<<"$doc" >/dev/null || return 3
}

# retro_retire <guard rows> [part]: closes each open lesson row whose lesson left retro_guard_rows, and each
# find-the-cause row (cause kpi:<kpi>) whose KPI's 7d value is back to the from of its newest regressed
# verdict (move reads flat or improved), by their causes. Retro files both as fleet-bench, as triage does,
# so each retire names its own prefix (--within). An unreadable kpi or effect ledger closes no kpi row,
# and a lesson file that did not read (part) no lesson row: its lesson is not known to have left.
retro_retire() {
  local keep=() k c json verdicts
  while IFS=$'\t' read -r k _; do
    [ -n "$k" ] && c=$(key_cause "$k") && keep+=("$c")
  done <<<"$1"
  [ -n "${2:-}" ] || AGENTCTL_NAME=$TRIAGE_WRITER $BENCH_NOTES_CMD ptask "$KPI_BOARD" --owner agent retire --origin "$TRIAGE_WRITER" --within 'check.lesson:' --keep "${keep[@]}" >/dev/null ||
    say "retro: the cleared lesson rows were not all retired"
  json=$(kpi_now "$(now)") && verdicts=$(effect_lines | jq -sc '[.[] | select(.type == "verdict" and .verdict == "regressed")]') ||
    { say "retro: kpi or the effect ledger unreadable, so no kpi row retires"; return 0; }
  # bounded: a numeric setting; one line per KPI, a fixed set
  mapfile -t keep < <(jq -r --argjson k "$json" --argjson flat "$BENCH_EFFECT_FLAT" "$JQ_LIB"'
    group_by(.kpi)[] | max_by(.at) | . as $v | (($k[$v.kpi] // {})["7d"]) as $a
    | select(move($v.from; $a; (if $v.bound == "max" then -1 else 1 end); $flat) | IN("flat", "improved") | not)
    | "kpi:\($v.kpi)"' <<<"$verdicts")
  AGENTCTL_NAME=$TRIAGE_WRITER $BENCH_NOTES_CMD ptask "$KPI_BOARD" --owner agent retire --origin "$TRIAGE_WRITER" --within 'kpi:' --keep "${keep[@]}" >/dev/null ||
    say "retro: the cleared kpi rows were not all retired"
}

# retro reads each live improvement claim (improve_check), queues no canary (fleet-dispatch
# keeps DISPATCH_CANARY_KEEP canaries queued, canary_top_up), and keeps exactly one open agent-board row per lesson that keeps recurring
# (`check(lesson): guard <hash>:`), closing the rest (retro_retire). A KPI past its threshold gets
# no row here: `fleet-triage improve` names one at a time, and its row carries the check.
cmd_retro() {
  local grows rc=0 part="" why=()
  improve_check || { report_outcome FAILED "$IMPROVE_FAIL"; return 1; }
  if [ -n "$IMPROVE_LINE" ]; then say "$IMPROVE_LINE"; else why+=("$IMPROVE_WHY"); fi
  grows=$(retro_guard_rows) || rc=$?
  case $rc in 0) ;; 3) part="a lesson file did not read, so no lesson row retires" ;; *) report_outcome FAILED "lesson sigs or seen markers unreadable"; return 1 ;; esac
  if [ -z "$grows" ]; then
    why+=("no lesson recurred" ${part:+"$part"})
    retro_retire "" "$part"
    if [ -n "$IMPROVE_LINE" ]; then report_outcome WORKED "$IMPROVE_LINE${part:+; $part}"; return 0; fi
    say "${why[*]}"
    report_outcome NOOP "$(IFS=';'; echo "${why[*]}")"
    return 0
  fi
  # A guard row is fleet-bench's, as triage's are: notes takes its --origin and --cause only from the runner it names.
  AGENTCTL_NAME=$TRIAGE_WRITER board_upsert "$grows" || return 1
  retro_retire "$grows" "$part"
  upsert_report "$grows" "$IMPROVE_LINE" "$part"
}
# Rust or bash: Rust, `src/bench/` beside the routes and reds it acts on | carried by: outbox P23 remainder | system: telemetry
