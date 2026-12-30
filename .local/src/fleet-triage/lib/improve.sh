# shellcheck shell=bash
# fleet-triage lib/improve.sh: retro, the verdicts on improve's claims whose PR landed, and its guard rows. The improve verb is native (src/triage in the fleet crate); retro reads the effect ledger and files its rows through that code's store ops.
# Function definitions only, and TRIAGE_WRITER; the entry point sources it (docs/architecture.md "Fleet code").

# The writer fleet-bench's caused rows name (their origin), and the runner name notes must see to take that
# --origin and to let it retire them.
TRIAGE_WRITER=fleet-bench # mechanism: the runner name notes vouches an origin by, no operator choice

# The ledger and board ops retro shares with the native improve verb (src/triage/mod.rs).
improve_closes() { bench_store improve-closes <<<"$1"; }
improve_claim_write() { bench_store improve-claim "$1" <<<"$2"; }
improve_add() { bench_store improve-add --why "${3:-}" --cause "${4:-}" -- "$1" "$2"; }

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
  claims=$(bench_store improve-live) || { IMPROVE_FAIL="effect ledger unreadable"; return 1; }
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

# retro_guard_rows -> one "check(lesson): guard <hash>:<TAB>text<TAB>priority" line per lesson whose sig
# hit in BENCH_GUARD_RECUR or more sessions after it was written, or that the dream
# sweep found again in BENCH_GUARD_SEEN or more sweeps (its seen marker, keyed by its file and title; a
# lesson with a sig is measured by its sig alone, so one lesson never has two rows):
# a lesson the fleet keeps relearning wants a hook, test or lint, and the lesson goes once that lands.
# Both kinds come from BENCH_LESSONS_CMD --seen, which exits non-zero when the lessons cannot be parsed.
# The text up to its first ", " is the row's title, the rest its detail line (fleet src/triage/upsert.rs split), so a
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

# retro reads each live improvement claim (improve_check), queues no canary, and keeps exactly one open agent-board row per lesson that keeps recurring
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
  # A guard row is fleet-bench's, as triage's are: the upsert's add names that runner itself (upsert_run.rs add), so a
  # failed pass is recorded under this runner's own name.
  board_upsert "$grows" || return 1
  retro_retire "$grows" "$part"
  upsert_report "$grows" "$IMPROVE_LINE" "$part"
}
# Rust or bash: Rust, `src/triage/` beside improve | carried by: hamster P296 | system: telemetry
