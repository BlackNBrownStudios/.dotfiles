# shellcheck shell=bash
# fleet-dispatch lib/ladder.sh: The ladder's other rungs and run outcomes: direct runs and their landing, provider holds, run ends, the canary close and the rollup of non-landing causes (direct-land, provider-holds, item-end, record-end, backfill-end, canary-close, run-log, run-result, rollup).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

live_canaries() { live_where "$CANARY_JQ"' canary_item'; }

# direct_why <item json> <harness> <model> <verdict> -> why the pair cannot run the item directly, rc 1,
# or nothing. A trainee pair that model-lane score promoted for a class (the ladder's third rung) is in
# the verdict's `direct` for that class, apart from a lane's `promoted`, which is no licence to land
# unreviewed; it runs a row ladder_row_why lets through, of any #pts, still in its sandbox, tier-capped
# and inside the harness's ladder slots (ladder_open_why), and its diff lands on CI with no review (cmd_direct_land).
direct_why() {
  local it="$1" pair="$2:$3" verdict="${4:-}"
  [ -n "$(harness_sandbox "$2")" ] || { echo "$2 runs in no lane sandbox"; return 1; }
  jq -e --arg p "$pair" 'any(.direct[]?; . == $p)' <<<"${verdict:-null}" >/dev/null 2>&1 ||
    { echo "model-lane promoted $pair for no class of this item"; return 1; }
  ladder_row_why "$it" "a direct run" || return 1
  trainee_load
  ladder_open_why "$2"
}

# ladder_row_why <item json> <who> [tiers] [tier3 share] -> why no sandboxed ladder run (a trainee's or
# a direct one) takes the item, rc 1, or nothing: it takes a row whose kind opens a PR at a tier in
# <tiers> (default 1), not a plan, a canary, a verify or review item, one that names its own model, or
# one a ladder run took before (`trainee:` or `direct:`, or a lane trainee run in model-lane's log under its
# slug, so a rejected or failed row goes to claude).
# With a share N above 0, a tier-3 row tier3_pick takes is let through too. <who> names the run.
ladder_row_why() {
  local it="$1" who="$2" tiers="${3:-1}" share="${4:-0}" tags tier prev
  tags=" $(jq -r '.tags // ""' <<<"$it") "
  ! is_canary "$it" && [[ "$tags" != *" trainee-review "* && "$tags" != *" verify "* && "$tags" != *" validate "* ]] ||
    { echo "it is a canary, verify, validate or review item"; return 1; }
  prev=$(jq -r '.trainee // .direct // empty' <<<"$it")
  [ -z "$prev" ] || { echo "a ladder run took it once already ($prev)"; return 1; }
  trainee_load
  [ -z "$TRAINEE_TRIED" ] || ! grep -qxF -- "$(jq -r '.slug // "-"' <<<"$it")" <<<"$TRAINEE_TRIED" || { echo "a ladder run took it once already (model-lane's run log)"; return 1; }
  [ -z "$(claude_pin "$it")" ] || { echo "it names its own model"; return 1; }
  [ "$(jq -r .mode <<<"$it")" != plan ] || { echo "it is a plan item"; return 1; }
  tier=$(item_tier "$it")
  if [[ " $tiers " != *" $tier "* ]] && ! { [ "$tier" = 3 ] && tier3_pick "$it" "$share"; }; then
    echo "it is tier $tier, and $who takes tier ${tiers// /, } only$([ "$share" -gt 0 ] && echo ", and one tier-3 cleanup row in $share")"
    return 1
  fi
  load_kinds
  kind_opens_pr "$it" || [ "${KIND_EXIT[$(item_kind "$it")]:-}" = report ] || { echo "its kind $(item_kind "$it") opens no PR"; return 1; }
}

# tier3_pick <item json> <share> -> rc 0 when a ladder run takes the tier-3 row: share is above 0,
# cleanup_row accepts it (a fix, chore or deleting refactor on a cleanup project that names no shared
# infrastructure), and the cksum of its slug (salted) is a multiple of share, so one such row in share trains.
tier3_pick() {
  local n
  [ "${2:-0}" -gt 0 ] || return 1
  [ "$(cleanup_row "$(jq -r '.project // ""' <<<"$1")" "$(jq -r '[.title // empty, .task // empty] | join(" ")' <<<"$1")")" = 0 ] || return 1
  # Salted, so the sample is apart from route's model pick, which takes the bare slug's cksum.
  n=$(cksum <<<"tier3:$(jq -r .slug <<<"$1")" | cut -d' ' -f1)
  [ $((n % $2)) = 0 ]
}

# ladder_counts <harness> -> the rows a ladder run took on the harness (trainee: or direct:) whose run has
# ended and that wait, in review or on an ask, to be landed or sent back; rc 1 when the queue is unreadable.
# A waiting diff spends nothing on its source, so it holds no live slot (trainee-steady-queue P1); the live
# ones are the source's (claude-acct room --source).
ladder_counts() {
  shared_read active-queue agent-queue list --json --state active 2>/dev/null | jq -sre --arg h "$1" '[.[] | select(.state != "queued" and .state != "running" and .agent == $h
    and ((.trainee // .direct // "") | startswith($h + ":")))] | length'
}

# provider_hold_why <source> -> why the source takes no start, rc 0, or nothing, rc 1: a run on it ended
# on a provider refusal (end_reason provider) and its window has not reset (provider_hold_scan). It holds
# route and the ladder floors only; a hand `start --harness` ignores it, like every room check. The
# 11-19 canary lane sent 8 runs into one spent 5h budget, each dying at its first message.
provider_hold_why() {
  local until
  [ -n "$1" ] && [ -r "$PROVIDER_ENDS" ] || return 1
  until=$(awk -F'\t' -v s="$1" '$2 == s && $3 > m { m = $3 } END { print m + 0 }' "$PROVIDER_ENDS")
  [ "$until" -gt "$(date +%s)" ] || return 1
  echo "a run on $1 ended on a provider refusal, so it takes no start until $(date -d "@$until" "+%F %H:%M")"
}

# cmd_provider_holds -> a JSON object, source name -> provider_hold_why, for each source a harness names
# whose hold stands ({} when none), as of the last pass's provider_hold_scan (a refusal since then shows at
# the next pass): the one reader of the ledger for fleet-bench sources, so a held source
# does not read as free beside its room.
cmd_provider_holds() {
  local src why
  while IFS= read -r src; do
    if why=$(provider_hold_why "$src"); then jq -nc --arg s "$src" --arg w "$why" '{($s): $w}'; fi
  done < <(jq -r '[.harnesses[].source // empty] | unique[]' "$HARNESSES" 2>/dev/null) | jq -sc 'add // {}'
}

# provider_hold_scan -- once a pass: the runs of the last hold window that ended (done, in review, or requeued on a
# provider end, whose end is its requeued: stamp, ar-3463) on
# an opencode harness with a source, each classified once by item_end into PROVIDER_ENDS. A run that
# ended `provider` holds its source until its end plus the harness's provider_hold_min
# (DISPATCH_PROVIDER_HOLD_MIN when it names none). One ledger row a run, dropped once the run is older
# than the window; a queued item a trainee or direct run was sent back from (ladder_back, agent claude) is read as a run on its
# `trainee:`/`direct:` harness, its hold counted from the requeue that follows the end within minutes; a run item_end cannot read (a worker that does not answer) is asked again next pass.
# The scan is the dispatcher's, so a hold covers runs on every fleet worker, which a worker's own tail could not.
provider_hold_scan() {
  local win now it slug src agent end ended hold file sessions reason key
  local -A seen=() keep=()
  # bounded: a numeric setting
  win=$(jq -r --argjson d "$DISPATCH_PROVIDER_HOLD_MIN" '[.harnesses[] | select(.source != null) | .provider_hold_min // $d] | max // empty' "$HARNESSES" 2>/dev/null) || return 0
  [[ "$win" =~ ^[0-9]+$ ]] || return 0
  now=$(date +%s)
  # A hold still standing is kept whatever the queue read says, so an unreadable queue never lifts one.
  [ ! -r "$PROVIDER_ENDS" ] || while IFS=$'\t' read -r key src hold; do
    seen[$key]="$src	$hold"; [ "${hold:-0}" -le "$now" ] || keep[$key]="$src	$hold"
  done <"$PROVIDER_ENDS"
  while IFS= read -r it; do
    [ -n "$it" ] || continue
    IFS=$'\t' read -r slug agent file ended sessions reason < <(jq -r '[.slug, .agent, .file // "-", (if .state == "queued" then .requeued else .finished end) // "-", .sessions // "-", .end_reason // "-"] | @tsv' <<<"$it")
    if [ "$ended" != - ]; then ended=$(date -d "$ended" +%s 2>/dev/null) || continue
    else ended=$(stat -c %Y "$file" 2>/dev/null) || continue; fi
    [ "$ended" -gt $(( now - win * 60 )) ] || continue
    key="$slug@${sessions##* }"   # a requeued slug runs under a new session id, so each run is read once
    keep[$key]="${seen[$key]:-}"
    [ -z "${seen[$key]:-}" ] || continue
    src=$(harness_source "$agent")
    if [ "$reason" != - ]; then end=$reason; else end=$(item_end "$it"); fi
    [ -n "$end" ] || continue   # unread: asked again next pass
    hold=0
    # bounded: a numeric setting
    [ "$end" != provider ] || hold=$(( ended + $(jq -r --arg h "$agent" --argjson d "$DISPATCH_PROVIDER_HOLD_MIN" '.harnesses[$h].provider_hold_min // $d' "$HARNESSES") * 60 ))
    keep[$key]="$src	$hold"
    [ "$hold" = 0 ] || logline "provider hold: $slug ended on a provider refusal, so $src takes no start until $(date -d "@$hold" "+%F %H:%M")"
  done < <({ agent-queue list --json --state done --since "$(date -d "-$win minutes" +%F)" 2>/dev/null; agent-queue list --json --state review 2>/dev/null
    agent-queue list --json --state queued 2>/dev/null | jq -c 'select(.end_reason == "provider")'; } |
    jq -c --slurpfile H "$HARNESSES" '
      # A ladder run sent back (ladder_back) is on claude, its harness the `trainee:` or `direct:` stamp: with that stamp, one
      # session (only the ladder run has run, its id no claude uuid) and the end recorded provider, the run on the stamp'"'"'s harness is what ended. A
      # second session is a claude run, whose own end is no refusal of the ladder'"'"'s source (ar-4264: 9 ocfree trainee runs
      # ended on a refusal with no hold, since the scan read the claude item).
      (if .state == "queued" and .end_reason == "provider" and (([.trainee, .direct] | map(select(. != null and . != "")) | first // "") != "") and ((.sessions // "" | tostring | split(" ") | map(select(. != "")) | (length <= 1 and (last // "" | test("^[0-9a-f]{8}-[0-9a-f]{4}-") | not))))
        then .agent = ([.trainee, .direct] | map(select(. != null and . != "")) | first | split(":")[0]) else . end)
      | select(.agent != null and ($H[0].harnesses[.agent].source // null) != null and (($H[0].harnesses[.agent].launcher // "") | IN("opencode", "agy")))' 2>/dev/null)
  mkdir -p "${PROVIDER_ENDS%/*}" && for key in "${!keep[@]}"; do [ -z "${keep[$key]}" ] || printf '%s\t%s\n' "$key" "${keep[$key]}"; done >"$PROVIDER_ENDS.tmp" &&
    mv "$PROVIDER_ENDS.tmp" "$PROVIDER_ENDS"
}

# ladder_open_why <harness> -> why the harness takes no more ladder rows, rc 1, or nothing. It is open when:
#  - lanes.yaml has a trainee block (model-lane prints {} when it is off or malformed), so the off switch,
#    `candidates: []`, stops a direct run too, which lands with no review,
#  - its source is not held (provider_hold_why),
#  - its source has room (`claude-acct room --source`): the source's cap, computed in the sources file from
#    the provider's published limit, less every item live on it, canaries and other harnesses included,
#    so a trainee's slots are what the canaries leave (trainee-steady-queue P3); a source with no such cap
#    takes trainees while its pace and budget have room (no hand-set count, ar-8419),
#  - no route of its trainee models is refused (ladder_route_why),
#  - it holds fewer waiting diffs than the block's `max_waiting` (2 when unset), so a review that waits on
#    claude stops a harness only once that many of its diffs wait, never at its first.
ladder_open_why() {
  local h="$1" waiting max src hold why row rc
  jq -e '[.candidates[]?] | length > 0' <<<"${TRAINEE_CONF:-null}" >/dev/null 2>&1 ||
    { echo "lanes.yaml has no trainee: lane (model-lane trainee)"; return 1; }
  src=$(harness_source "$h")
  [ -n "$src" ] || { echo "$h has no source in $HARNESSES"; return 1; }
  hold=$(provider_hold_why "$src") && { echo "$h: $hold"; return 1; }
  row=$(claude-acct room --source "$src" --json 2>/dev/null); rc=$?
  why=$(jq -r 'if .room.ok | not then .room.why // empty else empty end' <<<"$row" 2>/dev/null) || why=''
  [ "$rc" = 0 ] && [ -z "$why" ] || { echo "$h: $src: ${why:-claude-acct room --source gave no answer}"; return 1; }
  why=$(ladder_route_why "$h") || { echo "$h: $why"; return 1; }
  waiting=$(ladder_counts "$h") || { echo "the queue is unreadable, so $h's ladder rows are unknown"; return 1; }
  max=$(jq -r '.max_waiting // 2' <<<"$TRAINEE_CONF")
  [ "$waiting" -lt "$max" ] || { echo "$h holds $waiting waiting diffs, its max_waiting in lanes.yaml"; return 1; }
}

# ladder_route_why <harness> -> the first refusal of a route among the harness's trainee models (lanes.yaml
# candidates), route_held_why's answer, the one gateway_launch and the canary top-up read, rc 1, or nothing.
# One refused route shuts the harness: route picks its model by the slug, so a row the floor promoted
# could draw the refused one and wait in the queue. Go's monthly limit refused every go route while
# trainee-pool read go open (ar-7867).
ladder_route_why() {
  local m src why
  src=$(harness_source "$1")
  while IFS= read -r m; do
    why=$(route_held_why "$1" "$m" "$src") && { echo "$why"; return 1; }
  done < <(jq -r --arg h "$1" '.candidates[]? | select(.harness == $h) | .model // empty' <<<"$TRAINEE_CONF" 2>/dev/null)
  return 0
}

# cmd_run_result <slug> -- one line on what a headless run left, for its replay's agent-panel row
# (gateway_launch, AGENT_RUN_RESULT): the patch its review hand-off wrote, by files and lines, else
# its item's PR, else its note, else its state. Run in the pane, after the tail, on the run's machine.
cmd_run_result() {
  [[ "${1:-}" =~ ^[A-Za-z0-9._-]+$ ]] || { say "run-result: no slug"; return 2; }
  local it
  if [ -s "$TRAINEE_DIR/$1.patch" ]; then
    awk '/^diff --git /{f++; h=1; next} /^@@/{h=0; next} h{next} /^\+/{a++} /^-/{d++}
      END{printf "patch written, %d file%s, +%d -%d\n", f, (f == 1 ? "" : "s"), a, d}' "$TRAINEE_DIR/$1.patch"
    return
  fi
  it=$(agent-queue show "$1" --json 2>/dev/null) && [ -n "$it" ] || { echo "no queue item"; return; }
  jq -r 'if (.pr // "") != "" then "PR \(.pr), \(.state)"
    elif (.note // "") != "" then (.note | gsub("\\s+"; " ") | if length > 120 then .[:117] + "..." else . end)
    else .state + (if (.status // "") != "" then " (\(.status))" else "" end) end' <<<"$it"
}

# cmd_item_end <harness> <session id>... -- why the run of that harness that claimed those ids ended,
# from this machine's record of it (item_end); nothing when none is found. A dispatcher runs it on the
# worker a run was placed on (item_end).
cmd_item_end() {
  local agent=${1:-} id
  [[ "$agent" =~ ^[a-z0-9-]+$ ]] || { say "item-end: no harness"; return 2; }
  shift
  for id in "$@"; do [[ "$id" =~ ^[A-Za-z0-9_-]+$ ]] || { say "item-end: $id is not a session id"; return 2; }; done
  item_end "$(jq -nc --arg a "$agent" --arg s "$*" '{agent: $a, sessions: $s}')"
}

# cmd_record_end <slug> <harness> <session id>... -- cmd_item_end, written to the item's end_reason: the one record
# of why a run ended, which the canary tail's score reads (fleet-bench canary_score). An end no record gives
# leaves the item as it is (it keeps no default; backfill-end gives the failed ones `stopped`).
cmd_record_end() {
  local slug=${1:-} why
  [ -n "$slug" ] || { say "record-end: no item"; return 2; }
  shift
  why=$(cmd_item_end "$@") || { [ $? -ne 2 ] || return 2; }
  [ -z "$why" ] || agent-queue set "$slug" "end_reason=$why" >/dev/null
}

# cmd_canary_close <slug> -- the canary tail's last step, after the score: the item closes by the oracle's verdict
# (fleet-bench canary verdict): ok when the oracle passed, failed when it did not, ok for a run the score reads not run
# or instrument (the model did not fail it). A run that ended outside the model (its profile's outside_ends: a provider fault, a
# refusal, a limit, a cut, a timeout) is queued again with that end, filed unrated, so a later run scores the task.
# Once: an item already queued again (first_started) closes ok on a second such end, whose score row reads not run, so
# a task that always times out holds no slot for ever. A run with no score row stays open.
# --no-start <output>: `fleet-bench canary start` failed (a dirty tree, no base commit), so no run began; the
# item closes cancelled with that output as its why, its run filed unrated (cause cancel), and the next
# canary top-up files the task again.
cmd_canary_close() {
  local slug=${1:-} it end first cause='' verdict why
  [ -n "$slug" ] || { say "canary-close: no item"; return 2; }
  it=$(agent-queue show "$slug" --json 2>/dev/null) && [ -n "$it" ] || { say "canary-close: no queue item $slug"; return 1; }
  if [ "${2:-}" = --no-start ]; then
    why=$(tr -s '\n' ' ' <<<"${3:-}" | sed 's/^ *//; s/ *$//' | cut -c1-200)
    agent-queue move "$slug" done --status cancelled --why "canary start failed: ${why:-it printed nothing}" >/dev/null || return
    say "canary-close: $slug's canary start failed, so it closes cancelled: ${why:-it printed nothing}"
    return 0
  fi
  IFS=$'\t' read -r end first < <(jq -r '[.end_reason // "-", .first_started // "-"] | @tsv' <<<"$it")
  run_types_ok || return 1
  if run_type_item_outside_end "$it" "$end" && [ "$first" = - ]; then
    unrated_end "$end" || cause=$end   # an UNRATED_ENDS end files itself unrated; a timeout names its cause
    agent-queue move "$slug" queued --end "$end" ${cause:+--cause "$cause"} >/dev/null || return
    say "canary-close: $slug's run ended outside the model ($end), so it is queued again"
    return 0
  fi
  verdict=$(fleet-bench canary verdict "$slug") || { say "canary-close: $slug has no score, so it stays open"; return 1; }
  if [ "$verdict" = fail ]; then
    agent-queue move "$slug" done --status failed --why "fleet-bench canary verdict $slug reported fail"
  else
    agent-queue move "$slug" done --status ok
  fi
}

# cmd_run_log <harness> <session id>... -- the lines of the harness's opencode log (its run dir's, one file
# every run appends to and opencode rotates) that the run claiming those ids wrote: the runs whose "cli
# starting" line names one as --session, every line of which carries run=<id>. A rotated log, or a harness
# with no run dir, prints nothing. The canary tail's score keeps them beside its log (BENCH_CANARY_RUN_LOG).
cmd_run_log() {
  local h=${1:-} run log id
  [[ "$h" =~ ^[a-z0-9-]+$ ]] || { say "run-log: no harness"; return 2; }
  shift
  for id in "$@"; do [[ "$id" =~ ^[A-Za-z0-9_-]+$ ]] || { say "run-log: $id is not a session id"; return 2; }; done
  run=$(harness_run_dir "$HARNESSES" "$h") && [ -n "$run" ] || return 0
  log="$run/data/opencode/log/opencode.log"
  [ -r "$log" ] || return 0
  awk -v ids="$*" '
    BEGIN { split(ids, want, " ") }
    function rid() { return match($0, / run=[^ ]+ /) ? substr($0, RSTART + 5, RLENGTH - 6) : "" }
    NR == FNR { if (index($0, "message=\"cli starting\"")) for (i in want) if (index($0, "\\\"--session\\\",\\\"" want[i] "\\\"") && rid() != "") keep[rid()] = 1; next }
    rid() in keep' "$log" "$log"
}

# cmd_backfill_end [days] -- the items that closed failed in the last <days> (30) with no end_reason, or the `stopped`
# agent-queue records for a failed close that named none (close_default, ar-9764), each given the
# one item_end reads from its harness's record, where a record is still there: the same classifier reap runs, so
# an item closed before a harness had one (Claude's before ar-5427) holds the cause its run left. A record that
# is gone (a Claude transcript on another machine, for an item that recorded no host:), or that says nothing,
# takes `stopped` (failed_end), as a failed close now does. An item of a run type fleet-bench judges is left out: its
# failure is the oracle's verdict. Each end is written to the item's own file (`agent-queue set --file`), so an
# older run of a reused slug takes its own end, never the later run's (ar-8502). Prints one line per item it wrote,
# the count, and how many the queue refused to write.
cmd_backfill_end() {
  local days=${1:-30} it slug why mode file n=0 refused=0
  [[ "$days" =~ ^[0-9]+$ ]] || { say "backfill-end: days is a number, not $days"; return 2; }
  run_types_ok || return 1   # once here, so the readers in the loop's subshells inherit the check
  while IFS= read -r it; do
    slug=$(jq -r .slug <<<"$it")
    mode=$(run_type_item_mode "$it") || return
    [ -z "$mode" ] || ! run_type_bench_scored "$mode" || continue
    why=$(item_end "$it") || true
    why=$(failed_end "$why")   # a failed run the harness record cannot read still ended: stopped, as every failed close now records
    [ "$why" != "$(jq -r '.end_reason // ""' <<<"$it")" ] || continue
    file=$(jq -r '.file // ""' <<<"$it")
    agent-queue set "$slug" --file "$file" "end_reason=$why" >/dev/null || { refused=$((refused + 1)); continue; }
    echo "$slug end_reason=$why"; n=$((n + 1))
  done < <(agent-queue list --json --state done --since "${days}d" | jq -c 'select(.status == "failed" and ((.end_reason // "") | . == "" or . == "stopped"))')
  echo "backfill-end: $n item(s) of the last ${days}d given an end_reason"
  [ "$refused" -eq 0 ] || echo "backfill-end: $refused item(s) left as they are: agent-queue set --file refused them (its error is above)"
}

# rollup_causes <since> <stamps json> -> the trainee rejects in LANE_RUNS since <since>. A reject is a lane
# trainee run with an outcome of redo or failed. Its cause is the `(end <reason>)` trainee_empty_why writes,
# "no diff or marker" for a run that stopped with no diff and no .no-diff it could read (and the "left no diff" older runs wrote, while they are in the window), "no reason recorded" for a run with no `why`, "touch a file the sandbox
# cannot build" for a diff trainee_diff_why refused (whatever the file), else the reviewer's first four
# words; at most 40 characters, so the title fits the board's 80. A line of the log that is no JSON (a torn
# append) is skipped, and a run the union merge of ~/.agent doubled counts once, by its newest rating
# (lib/lane-runs.jq).
rollup_causes() {
  local fold
  fold="$(grep -v '^#' "$HERE/../lib/lane-runs.jq")" || return 1
  jq -Rnr --arg since "$1" --slurpfile stamps <(printf '%s\n' "$2") "$fold"'
    def words: ascii_downcase | gsub("[^a-z0-9]+"; " ") | ltrimstr(" ") | rtrimstr(" ") | split(" ") | .[0:4] | join(" ");
    def fit: if length <= 40 then . else .[0:40] | sub(" [^ ]*$"; "") end;
    [[inputs | fromjson? // empty | objects] | lane_runs[]
      | select(.lane == "trainee" and (.outcome == "redo" or .outcome == "failed") and ((.ts // "")[0:19] >= $since))
      | ((.harness // "claude") + ":" + (.ran // "-")) as $pair
      | ((.why // "") | ltrimstr($pair + "'"'"'s ") | ltrimstr($pair + " ")) as $w
      | ([$w | capture("\\(end (?<e>[a-z-]+)").e] | first) as $e
      | {pair: $pair, harness: (.harness // "claude"), ts: .ts[0:19], why: (.why // "no reason recorded (outcome \(.outcome))"),
         cause: (if $e then "keep ending on end " + $e elif ($w == "left no diff" or ($w | startswith("stopped with no diff and"))) then "keep stopping with no diff or marker"
                 elif $w == "" then "end with no reason recorded"
                 elif ($w | test("^its diff touches .* which is no markdown file")) then "touch a file the sandbox cannot build"
                 else "are rejected for " + ($w | words) end | fit)}]
    | group_by(.cause)[]
    | . as $all | $all[0].cause as $c
    | [$all[] | select(.ts > ($stamps[0][$c] // ""))] as $new
    | select($new | length > 0)
    | ($all | map(.pair) | unique) as $pairs
    | ["trainee", $c, "fix(trainee): " + (if ($pairs | length) == 1 then $pairs[0] else "trainee" end) + " runs " + $c,
       ($new | length), ($new | group_by(.pair) | map("\(.[0].pair) \(length)") | join(", ")),
       ($new | map(.harness) | unique | join(", ")), ($new | last | .why)] | @tsv' "$LANE_RUNS"
}

# rollup_ends <since> <stamps json> -> the non-landings of any harness and account, Claude included: a done
# item whose agent-queue `outcome` is failed or no-pr, grouped by the `end_reason` it ended on (a failed item
# with none reads "fail with no reason recorded", a no-pr one "close with no PR"; a no-pr row's why carries the close_why: of its close, ar-9097). An unrated or cancelled
# item says nothing about the work, so it is no non-landing. Returns agent-queue's status when it cannot list.
rollup_ends() {
  local items
  items=$(agent-queue list --json --state done --since "${1%%T*}" 2>/dev/null) || return 1
  jq -sr --arg since "$1" --slurpfile stamps <(printf '%s\n' "$2") '
    def fit: if length <= 40 then . else .[0:40] | sub(" [^ ]*$"; "") end;
    [.[] | select((.outcome == "failed" or .outcome == "no-pr") and ((.finished // "")[0:19] >= $since))
      | {pair: ((.agent // "claude") + ":" + (.model // "-")), harness: (.agent // "claude"), ts: .finished[0:19],
         why: ((.slug) + " " + (.outcome) + " on " + (.account // "no account") + (if (.end_reason // "") != "" then " (end " + .end_reason + ")" else "" end) + (if (.close_why // "") != "" then ": " + .close_why else "" end)),
         cause: (if (.end_reason // "") != "" then "end on " + .end_reason
                 elif .outcome == "failed" then "fail with no reason recorded" else "close with no PR" end | fit)}]
    | group_by(.cause)[]
    | . as $all | $all[0].cause as $c
    | [$all[] | select(.ts > ($stamps[0][$c] // ""))] as $new
    | select($new | length > 0)
    | ($all | map(.pair) | unique) as $pairs
    | ["runs", $c, "fix(runs): " + (if ($pairs | length) == 1 then $pairs[0] else "fleet" end) + " runs " + $c,
       ($new | length), ($new | group_by(.pair) | map("\(.[0].pair) \(length)") | join(", ")),
       ($new | map(.harness) | unique | join(", ")), ($new | last | .why)] | @tsv' <<<"$items"
}

# rollup_events <since> <stamps json> -> the model-lane demotes and retirements since <since> that no later
# promote undid: its demotions.jsonl, whose newest event per (lane, class, candidate) is demoted or retired.
# A trainee-lane demote (a promoted class sent back to review) is no row: it is only a page, and its undo would
# restore the direct landing it lost. Each is one cause with one event, and its why carries the command that undoes it. model-lane pages when it
# records one and files no row itself; this is the row.
rollup_events() {
  [ -r "$LANE_EVENTS" ] || return 0
  jq -Rnr --arg since "$1" --slurpfile stamps <(printf '%s\n' "$2") '
    [inputs | fromjson? // empty | select(type == "object" and (.event // "") != "")]
    | group_by([.lane, (.class // ""), (.candidate // "")])[] | last
    | select((.event == "demoted" or .event == "retired") and ((.ts // "")[0:19] >= $since) and (.lane != "trainee" or .event == "retired"))
    | (.candidate // ("lane " + .lane)) as $who
    | (if .event == "retired" then "left the trainee roster"
       elif (.class // "") == "" then "went back to opus"
       elif .class == "*" then "left lane " + .lane
       else "left lane " + .lane + " for " + .class end) as $what
    | ("model-lane promote " + (if .event == "retired" then "trainee --class - --candidate " + .candidate
        else .lane + (if (.class // "") != "" then " --class \u0027" + .class + "\u0027" else "" end) + (if (.candidate // "") != "" then " --candidate " + .candidate else "" end) end)) as $undo
    | select((.ts[0:19]) > ($stamps[0][$who + " " + $what] // ""))
    | ["lane", $who + " " + $what, ("fix(model-lane): " + $who + " " + $what)[0:72], 1, $who + " 1", ((.candidate // .lane) | split(":")[0]),
       (.why + ". Undo: " + $undo)] | @tsv' "$LANE_EVENTS"
}

# cmd_rollup [--dry] -- each recurring cause of a run that did not land made one fix row, so the fleet
# stops paying for the same failure night after night (why-are-more-trainees-twinkling P4, widened by
# are-teher-nay-acount-effervescent-thompson P11): the rollup_* inputs over the last DISPATCH_ROLLUP_DAYS, and
# a cause seen DISPATCH_ROLLUP_MIN times or more (a model-lane demote or retire, which already cleared its own
# bar, once) files one row on the DISPATCH_ROLLUP_BOARD agent board with its cause (rollup_cause), or joins the
# open row there with that cause, whichever pair it names, so a cause that spreads to a second pair joins the
# row the first pair opened. Each cause filed or joined is stamped in $DIR/rollup.tsv (cause TAB UTC time; a
# stamp older than the window is dropped), so the next night counts only newer events: the stamp says which
# events are new, never which row is a cause's. Once every input reads, a cause with no event left in the
# window (a lane pair no longer demoted) has its row retired (rollup_retire).
# fleet-dispatch is a runner, so the row waits in the outbox (exit 4, said as filed) until inbox-triage files
# it, or notes files it at once while inbox-triage is off; it goes through the queue and review like any other row, and nothing here patches anything. nightly-measure runs it, so each pass declares its
# outcome (rollup_done): WORKED when it filed or joined a row, NOOP when no cause cleared the bar or the
# board's daily cap held every row, FAILED. A row the cap holds (notes exit 6, EXIT_GATED) is not stamped,
# so the next night files it again, as fleet-bench's triage does.
cmd_rollup() {
  local dry=0 stamps since board lines c cause title n pairs hs why kind min hit where what evidence rc rwhy out=0 acted=0 held=0 now f="$DIR/rollup.tsv" part
  [ "${1:-}" != --dry ] || dry=1
  stamps=$(jq -Rsc 'split("\n") | map(select(length > 0) | split("\t") | {(.[0]): .[1]}) | add // {}' "$f" 2>/dev/null) || stamps='{}'
  now=$(date -u +%FT%T)
  since=$(date -u -d "@$(( $(date +%s) - DISPATCH_ROLLUP_DAYS * 86400 ))" +%FT%T)
  lines=
  # a source it cannot read is skipped and fails the pass at the end: the others still file their rows
  for part in rollup_causes rollup_ends rollup_events; do
    if lines+=$("$part" "$since" "$stamps"); then lines+=$'\n'; else say "rollup: $part could not read its input"; out=1; fi
  done
  lines=$(grep . <<<"$lines" || true)
  [ "$out" != 0 ] || rollup_retire "$since" "$dry" || out=1
  if [ -z "$lines" ]; then
    echo "rollup: no new cause since ${since%T*}"
    if [ "$out" != 0 ]; then rollup_done "$dry" FAILED "an input could not be read"; else rollup_done "$dry" NOOP "no new cause"; fi
    return
  fi
  board=$(notes ptask "$DISPATCH_ROLLUP_BOARD" --owner agent list 2>/dev/null) || { say "rollup: cannot read the $DISPATCH_ROLLUP_BOARD board, so no row is filed"; rollup_done "$dry" FAILED "cannot read the $DISPATCH_ROLLUP_BOARD board"; return; }
  while IFS=$'\t' read -r kind cause title n pairs hs why; do
    min=$DISPATCH_ROLLUP_MIN; [ "$kind" != lane ] || min=1
    if [ "$n" -lt "$min" ]; then echo "under the bar ($n of $min): $title ($pairs)"; continue; fi
    c=$(rollup_cause "$kind" "$cause"); hit=$(rollup_open "$c" "$board")
    if [ -n "$hit" ]; then
      echo "joined $(sed -n 's/.*<!-- id:\([^ ]*\).*/\1/p' <<<"$hit" | grep . || echo 'its open row'): $title ($n since ${since%T*}: $pairs)"
    elif [ "$dry" = 1 ]; then
      echo "would file: $title ($n since ${since%T*}: $pairs)"; continue
    else
      case "$kind" in
        trainee)
          what="trainee rejects"
          evidence="jq -c 'select(.lane == \"trainee\" and (.outcome == \"redo\" or .outcome == \"failed\"))' $LANE_RUNS"
          if [[ "$title" == "fix(trainee): trainee runs "* ]]; then where="the harness or source ($hs): more than one model hits it"
          else where="how ${pairs% *} runs, or drop the pair (model-lane): no other model hits it"; fi ;;
        runs)
          what="runs that did not land"
          evidence="agent-queue list --json --state done --since ${DISPATCH_ROLLUP_DAYS}d | jq -c 'select(.outcome == \"failed\" or .outcome == \"no-pr\")'"
          if [[ "$title" == "fix(runs): fleet runs "* ]]; then where="the harness or source ($hs): more than one model hits it"
          else where="why ${pairs% *} ends this way, in its brief, its harness or its source"; fi ;;
        *)
          what="model-lane demote or retire"
          evidence="model-lane demoted"
          where="why the pair failed its bar: read \`model-lane report 7d\`, then undo it only once that is fixed" ;;
      esac
      rc=0
      # The reason follows the priority the conf's tags name (priority-reasons.tsv); a priority with no fit here files untagged.
      case " $DISPATCH_ROLLUP_TAGS " in
        *' #low '*) rwhy=(--why minor-fault) ;; *' #normal '*) rwhy=(--why fault) ;; *' #high '*) rwhy=(--why runtime-fault) ;; *) rwhy=() ;;
      esac
      notes ptask "$DISPATCH_ROLLUP_BOARD" --owner agent add "${rwhy[@]}" "$title $DISPATCH_ROLLUP_TAGS" --origin fleet-dispatch --cause "$c" \
        --detail "$n $what since ${since%T*}: $pairs. Fix it in $where." \
        --detail "e.g. $why" \
        --detail "evidence: $evidence; filed by fleet-dispatch rollup" \
        >/dev/null 2>&1 || rc=$?
      case "$rc" in
        0|4) echo "filed: $title ($n since ${since%T*}: $pairs)"; logline "rollup: filed $title ($n: $pairs)" ;;
        3) echo "joined its twin, which notes refused it as (or the item that owns its cause holds it): $title" ;;
        6) echo "held by the $DISPATCH_ROLLUP_BOARD board's daily cap, filed again next night: $title"; logline "rollup: held by the daily cap $title ($n: $pairs)"; held=$((held + 1)); continue ;;
        *) say "rollup: the $DISPATCH_ROLLUP_BOARD board refused $title (notes exit $rc)"; out=1; continue ;;
      esac
    fi
    stamps=$(jq -c --arg c "$cause" --arg n "$now" '.[$c] = $n' <<<"$stamps")
    acted=$((acted + 1))
  done <<<"$lines"
  [ "$dry" = 1 ] && return "$out"
  { mkdir -p "$DIR" && jq -r --arg s "$since" 'to_entries[] | select(.value >= $s) | [.key, .value] | @tsv' <<<"$stamps" > "$f.tmp" && mv -f "$f.tmp" "$f"; } ||
    { say "rollup: could not write $f"; out=1; }
  if [ "$out" != 0 ]; then rollup_done 0 FAILED "the $DISPATCH_ROLLUP_BOARD board refused a row, or $f was not written"
  elif [ "$acted" -gt 0 ]; then rollup_done 0 WORKED "$acted cause(s) filed or joined$([ "$held" = 0 ] || echo ", $held held by the board's daily cap")"
  elif [ "$held" -gt 0 ]; then rollup_done 0 NOOP "$held cause(s) held by the board's daily cap, filed again next night"
  else rollup_done 0 NOOP "no cause reached $DISPATCH_ROLLUP_MIN events"; fi
}

# rollup_cause <kind> <cause> -> the row's cause: rollup:<kind>:<12 hex of the cause's sha1>, one word notes
# takes whatever the cause's words are, the same for every pair that names that cause.
rollup_cause() { printf 'rollup:%s:%s\n' "$1" "$(printf '%s' "$2" | sha1sum | cut -c1-12)"; }

# rollup_open <cause> <board> -> the open or started row (a `ptask list` line, its text field 4) fleet-dispatch
# filed with that cause, by its marker, whatever its title says now; nothing when none is.
rollup_open() {
  awk -F'\t' -v c="$1" 'match($4, /<!--.*-->/) { m = " " substr($4, RSTART + 4, RLENGTH - 7) " "
    if (index(m, " cause:" c " ") && index(m, " origin:fleet-dispatch ")) { print $4; exit } }' <<<"$2"
}

# rollup_retire <since> <dry> -- closes each open rollup row (cause rollup:...) whose cause has no event in
# the window: every input read again with no stamps, so a cause filed earlier still counts its old events, and
# the lane events read over all time, so a pair stays live while its demote stands. Fails, closing nothing,
# when an input cannot be read; a close notes refuses is said.
rollup_retire() {
  local lines keep=() kind cause dry=()
  [ "$2" != 1 ] || dry=(--dry-run)
  lines=$(rollup_causes "$1" '{}') && lines+=$'\n'$(rollup_ends "$1" '{}') && lines+=$'\n'$(rollup_events 0000-01-01T00:00:00 '{}') ||
    { say "rollup: an input could not be read, so no row retires"; return 1; }
  while IFS=$'\t' read -r kind cause _; do
    [ -n "$kind" ] && keep+=("$(rollup_cause "$kind" "$cause")")
  done <<<"$lines"
  notes ptask "$DISPATCH_ROLLUP_BOARD" --owner agent retire --origin fleet-dispatch --within rollup: --keep "${keep[@]}" "${dry[@]}" ||
    say "rollup: the $DISPATCH_ROLLUP_BOARD board did not retire every cleared row"
}

# rollup_done <dry> <verdict> <words> -- a rollup pass's outcome under agentctl, which reads a step
# that declares none as STALLED (agentctl-steps), and its status: 1 for FAILED, else 0. --dry declares nothing.
rollup_done() {
  if [ "$1" = 0 ]; then
    # shellcheck source=/dev/null
    . "$HOME/.local/lib/agent-proof.sh" 2>/dev/null && proof_runner_outcome "$2" "$3" 2>/dev/null
  fi
  [ "$2" != FAILED ]
}

# ladder_back <slug> <note> [cause] -- a ladder run's row back to the normal queue on claude, the note saying
# why; agent-queue move reads the running -> queued step as a redo on the run, which model-lane counts, with
# that cause (MOVE_CAUSES; requeue when none). An [end] (an outside_ends one) is recorded on the item, and an UNRATED_ENDS
# one files the run unrated by itself.
ladder_back() {
  agent-queue set "$1" agent=claude model= routed= "note=$2" >/dev/null && agent-queue move "$1" queued ${3:+--cause "$3"} ${4:+--end "$4"} >/dev/null
}

# cmd_direct_land <slug> [--rc <n>] -- the tail of a direct run (gateway_launch), outside its sandbox,
# in its worktree, given the run's exit status: the diff a run that ended clean left is committed on the
# worktree's branch, pushed, opened as a PR and landed by agent-land once checks that ran are green
# (--ran-checks), with no review; agent-land records the PR on the item and closes its row. A run that
# exited non-zero, no diff, a diff on DIRECT_GUARDED paths, or a commit, push, PR or landing that fails
# closes the PR and sends the row back (direct_back); a PR that merged before agent-land failed stays.
cmd_direct_land() {
  local slug="${1:?direct-land: needs a slug}" rc=0 it drc base branch guard hp bad title key url pr
  [ "${2:-}" != --rc ] || rc="${3:-1}"
  it=$(agent-queue show "$slug" --json 2>/dev/null) && [ -n "$it" ] || { say "direct-land: no queue item $slug"; return 1; }
  drc=$(jq -r '.direct // empty' <<<"$it")
  [ -n "$drc" ] || { say "direct-land: no direct run took $slug"; return 2; }
  [ "$(jq -r .state <<<"$it")" = running ] || { say "direct-land: $slug is $(jq -r .state <<<"$it"), not running"; return 2; }
  # direct_back resets the worktree, so this runs only in a linked worktree, never a main checkout.
  base=$(linked_base) || { say "direct-land: $PWD is no linked worktree"; return 1; }
  [ "$rc" = 0 ] || { direct_back "the run exited $rc (a timeout, crash or provider error)"; return; }
  branch=$(git symbolic-ref --short -q HEAD) || { direct_back "its worktree is on no branch"; return; }
  git add -A || { direct_back "its diff could not be staged"; return; }
  ! git diff --cached --quiet || { direct_back "it left no diff"; return; }
  guard=$DIRECT_GUARDED
  hp=$(git config --local core.hooksPath) && guard="$guard|^${hp%/}/"
  bad=$(git diff --cached --name-only | grep -E "$guard" | awk 'NR<=3' | paste -sd, -)
  [ -z "$bad" ] || { direct_back "its diff touches hook or CI paths ($bad), which a direct run may not"; return; }
  # The board's trailing tags (#pts/3 #size/s) are no part of a commit or PR title.
  title=$(item_headline "$it" | sed -E 's/([[:space:]]+#[^[:space:]]+)+[[:space:]]*$//')
  key=$(cut -d$'\x1f' -f4 <<<"$(item_board_row "$it")")
  # The commit runs the repo's own hooks (the token scan), which the sandboxed run could not reach.
  git commit -q -m "$title" -m "Direct: $drc" || { direct_back "the commit failed (the repo's hooks)"; return; }
  git push -q -u origin "$branch" || { direct_back "the push of $branch failed"; return; }
  url=$(gh pr create --head "$branch" --title "$title" --body "$(direct_pr_body "$it" "$drc" "$key")") ||
    { git push -q origin --delete "$branch"; direct_back "gh pr create failed"; return; }
  pr=${url##*/}
  local lrc=0
  dispatch_land - "$pr" --item "$slug" --ran-checks || lrc=$?
  [ "$lrc" != 0 ] || { say "direct-land: $slug landed as #$pr, by $drc with no review"; return 0; }
  # Exit 5: the PR waits on its validate item (critical, gate-change or a sampled tier-3 item), whose session lands it; the PR stays open.
  if [ "$lrc" = 5 ]; then
    agent-queue move "$slug" review >/dev/null || say "direct-land: could not park $slug in review; it stays running"
    say "direct-land: #$pr waits on a second agent's review; $slug is in review"; return 0
  fi
  # agent-land can fail after its merge (the record, the row); the work is in, so nothing is redone.
  [ "$(so_pr_view "$pr" "$PWD" state .state 2>/dev/null)" != MERGED ] ||
    { say "direct-land: #$pr merged, but agent-land failed after it; $slug stays running: agent-land $pr --item $slug records it"; return 1; }
  gh pr close "$pr" --delete-branch --comment "agent-land refused or failed this direct run of $drc; the row goes back to the queue, on claude." >/dev/null ||
    say "direct-land: could not close #$pr"
  direct_back "agent-land #$pr failed"
}

# direct_pr_body <item json> <pair> <task key> -> a direct run's PR body: the row it ran and the Task:
# line the board reads (agent-land stamps the Item: line).
direct_pr_body() {
  jq -r .task <<<"$1"
  echo
  echo "Direct run: $2, which model-lane score promoted for this class. It ran in its lane sandbox, and this PR lands on its checks with no review."
  echo
  [ -z "$3" ] || echo "Task: $3"
}

# direct_back <why> -- a direct run that did not land, read from cmd_direct_land's slug, drc and base: the
# row goes back on claude (ladder_back), and the worktree back at its base so wt reaps it; its `direct:`
# stays, so no ladder run takes it again (ladder_row_why).
direct_back() {
  ladder_back "$slug" "direct run $drc did not land: $1" || { say "direct-land: could not send $slug back to the queue ($1)"; return 1; }
  git reset -q --hard "$base" && git clean -fdq || say "direct-land: could not put $PWD back at $base, so wt reap leaves it"
  say "direct-land: $slug is back in the queue, on claude: $1"
}

# harness_end_classifier <harness> -> which classifier reads why its runs ended: its `end_classifier` in the map
# (codex, opencode, agy or claude), else the `end_classifier` of its run type (run-types.json). The map's claude entry
# states only its ready and capabilities (ar-6693), so claude's classifier is its profile's; reading the map alone gave
# every Claude reap and backfill no end_reason from 2026-11-30 to 2026-12-08. Nothing when neither names one.
# harness_contract.bats holds the map's key and `reports.end_reason` to each other, fleet_dispatch_run_types.bats the
# map and the profiles.
harness_end_classifier() {
  local c
  c=$(jq -r --arg h "$1" '.harnesses[$h].end_classifier // empty' "$HARNESSES" 2>/dev/null) || c=''
  if [ -n "$c" ]; then echo "$c"; else run_type_end_classifier "$1" 2>/dev/null | grep -vx none || true; fi
}

# item_end <item json> -> why an item's run ended (end_reason), from its harness's own record, by the
# classifier harnesses.json names for it: a Codex rollout (codex-rollout.jq), an opencode session
# (opencode-session.jq), an agy run's log (agy-result.jq) or a Claude transcript (claude-end.sh), the one
# classifier for each.
# Nothing for an item whose harness names none, or one whose record cannot be found: no evidence is not a
# reason, and such an end rates as before (reap's failed closes then record `stopped`: failed_end). The item's `sessions:` hold the ids its run claimed; the
# launcher's timeout tells a timeout from a cut. A run on a fleet worker (`host:`) left its record in
# the worker's ~/.codex, opencode.db or ~/.claude, so the worker classifies it (cmd_item_end); a worker that does
# not answer, or an older one without item-end, gives nothing. A `host:` naming this machine is read here.
# A Codex run in which codex named no thread left no rollout; agent-codex recorded `end_reason: refused` on the
# item for it (record_thread), which a start clears, so it is this run's end on any host, ahead of an older
# run's thread still on `sessions:` (ar-9391).
item_end() {
  local agent f t host classifier
  IFS=$'\t' read -r agent host < <(jq -r --arg me "${FLEET_HOST:-}" '[.agent // "claude", (.host // "" | if . == $me then "" else . end)] | @tsv' <<<"$1")
  classifier=$(harness_end_classifier "$agent")
  [ -n "$classifier" ] || return 0
  [ "$classifier" != codex ] || [ "$(jq -r '.end_reason // ""' <<<"$1")" != refused ] || { echo refused; return 0; }
  if [ -n "$host" ]; then
    # shellcheck disable=SC2046  # the ids, one word each (cmd_item_end checks them)
    fleet_host_run "$host" fleet-dispatch item-end "$agent" $(jq -r '.sessions // ""' <<<"$1") 2>/dev/null |
      awk 'NR == 1 && /^[a-z_-]+$/'
    return 0
  fi
  t=$(jq -r --arg h "$agent" '(.harnesses[$h].timeout_min // 0) * 60' "$HARNESSES" 2>/dev/null) || t=0
  case "$classifier" in
    opencode) item_oc_end "$1" "${t:-0}" ;;
    agy) item_agy_end "$1" "${t:-0}" ;;
    claude) item_claude_end "$1" ;;
    codex)
      read -r _ f < <(item_rollout "$1") && [ -n "$f" ] || return 0
      # bounded: a number or flag with a null or zero default
      jq -rs --argjson timeout_s "${t:-0}" -f "$CODEX_ROLLOUT_JQ" "$f" 2>/dev/null ;;
  esac
}

# item_claude_end <item json> -> the end_reason of the newest Claude session the item claimed whose transcript
# is on disk (any account's), when that transcript ends on the CLI's own error line (claude_end): provider for
# an API error, limit for the plan's usage limit; stopped for a transcript with an assistant message that ends any
# other way, as the codex, opencode and agy classifiers say of a run that ended with no error (an older session's
# error is not how the run ended). Nothing when no transcript of the item's sessions is on disk, or the newest has
# no assistant message (opencode's reader says the same): no record is not a reason.
# Only an id of one word of [A-Za-z0-9_-] passes: the id names a file.
item_claude_end() {
  local id t why
  for id in $(jq -r '(.sessions // "") | split(" ") | reverse | .[]' <<<"$1"); do
    [[ "$id" =~ ^[A-Za-z0-9_-]+$ ]] || continue
    t=$(compgen -G "$CLAUDE_PROJECTS/*/$id.jsonl" | awk 'NR == 1')
    [ -n "$t" ] || continue
    IFS=$'\t' read -r why _ < <(claude_end "$t") || true
    [ -n "$why" ] || ! grep -qm1 '"type":"assistant"' "$t" || why=stopped
    [ -z "$why" ] || echo "$why"
    return 0
  done
}

# item_oc_end <item json> <timeout seconds> -> the end_reason of the newest opencode session the item
# claimed that an opencode.db holds: the shared one, then each lane-sandboxed harness's own (ocfree's runs
# never reach the shared one). The id comes from the item and goes into SQL, so only ses_<alnum> passes.
item_oc_end() {
  local id db rows why
  for id in $(jq -r '(.sessions // "") | split(" ") | reverse | .[]' <<<"$1"); do
    [[ "$id" =~ ^ses_[A-Za-z0-9]+$ ]] || continue
    while IFS= read -r db; do
      [ -r "$db" ] || continue
      rows=$(sqlite3 -readonly -json "$db" "SELECT type, time_created, time_updated, json_extract(data, '\$.finish') AS finish,
        json_extract(data, '\$.error.type') AS etype FROM session_message WHERE session_id = '$id' ORDER BY seq" 2>/dev/null) || continue
      [ -n "$rows" ] || continue
      # bounded: a number, flag or timestamp
      why=$(jq -r --argjson timeout_s "$2" -f "$OC_SESSION_JQ" <<<"$rows" 2>/dev/null)
      [ -z "$why" ] || { echo "$why"; return 0; }
    done < <(printf '%s\n' "$OC_DB"; harness_run_dbs "$HARNESSES")
  done
}

# item_agy_end <item json> <timeout seconds> -> the end_reason of the newest agy run the item claimed
# whose log (agent-agy's, AGY_RUNS/<id>.jsonl) is on disk. Only agy_<digits> passes: the id names a file.
item_agy_end() {
  local id why
  for id in $(jq -r '(.sessions // "") | split(" ") | reverse | .[]' <<<"$1"); do
    [[ "$id" =~ ^agy_[0-9]+$ ]] && [ -r "$AGY_RUNS/$id.jsonl" ] || continue
    # bounded: a number, flag or timestamp
    why=$(jq -rnR --argjson timeout_s "$2" -f "$AGY_RESULT_JQ" "$AGY_RUNS/$id.jsonl" 2>/dev/null)
    [ -z "$why" ] || { echo "$why"; return 0; }
  done
}

# item_rollout <item json> -> "<thread id> <rollout file>" of the newest thread its last run, on a Codex
# launcher, claimed in `sessions:` whose rollout is on disk; nothing for another launcher or no rollout.
item_rollout() {
  local id f
  [ "$(harness_launcher "$(jq -r '.agent // "claude"' <<<"$1")")" = codex ] || return 0
  for id in $(jq -r '(.sessions // "") | split(" ") | reverse | .[]' <<<"$1"); do
    f=$(find "$CODEX_SESSIONS" -name "rollout-*-$id.jsonl" -type f -print -quit 2>/dev/null)
    [ -z "$f" ] || { echo "$id $f"; return 0; }
  done
}

# canary_top_up -- hold DISPATCH_CANARY_KEEP canary items queued or running: the ones missing are
# queued by `fleet-triage canary queue --max N` as dispatch's own pull (kind dispatch: it runs under fleet-dispatch, so
# agent-queue takes them), one task a lane a round, so a week's set trickles in as each one finishes
# instead of sitting in the queue whole (the queue age counts every queued item). They start
# in queue order like any item, the class mix (classes.json `cleanup`, tag `canary`) keeping their class
# from falling behind. A Claude lane's canary of a project whose share is full would wait at the cap, so
# the full projects go to the top-up as --off-claude <projects>: the Claude lanes skip those projects' tasks only
# (the cap holds an item by its own project, share_held), and every other task and lane queues (ar-5406). A canary the share
# holds is not in `have`. Skipped in a dry run, at 0, and
# while floor_gate is shut (a red cluster with the gateway down), dispatch's hold included; a failure is said once, never the end of the pass. A top-up that queued nothing is not asked again in
# its ISO week for DISPATCH_CANARY_IDLE_MIN (canary_idle).
canary_top_up() {
  local live have want out rc=0 note='' FLOOR_WHY
  [ "$DRY" = 0 ] && [ "${DISPATCH_CANARY_KEEP:-0}" -gt 0 ] 2>/dev/null || return 0
  # A canary the project share holds is not counted: it cannot start, so it keeps no lane busy.
  share_state
  # bounded: one row per project, the share table
  have=$(agent-queue list --json --state queued 2>/dev/null | jq -s --argjson s "$SHARE_STATE" "$SHARE_JQ"'[.[] | select(canary_item) | select(share_held($s) | not)] | length') || have=
  [[ "$have" =~ ^[0-9]+$ ]] || { say "canary top-up: the queue is unreadable, so none is queued"; return 0; }
  live=$(live_canaries | grep -c . || true)
  want=$(( DISPATCH_CANARY_KEEP - have - live ))
  [ "$want" -gt 0 ] || return 0
  canary_idle && return 0
  floor_gate; [ -z "$FLOOR_WHY" ] || return 0   # only when canaries are missing: it reads gate and the gateway
  # A Claude lane's canary of a project whose share is full would wait in queued/ (SHARE_JQ), so the top-up leaves those projects out of its Claude lanes.
  local off=() full; full=$(jq -r '[.projects // {} | to_entries[] | select(.value.full) | .key] | join(",")' <<<"$SHARE_STATE" 2>/dev/null) || full=
  if [ -n "$full" ]; then off=(--off-claude "$full"); note+=", Claude lanes skip the full share of $full"; fi
  out=$(fleet-triage canary queue --max "$want" "${off[@]}" 2>&1) || rc=$?
  [ "$rc" = 0 ] || note="$note, not every lane queued"
  [ -n "$out" ] || [ "$rc" = 0 ] || out="fleet-triage exited $rc"
  [ -z "$out" ] || say "canary top-up (keep $DISPATCH_CANARY_KEEP, $have queued, $want wanted$note): ${out//$'\n'/; }"
  # A top-up that failed (rc not 0: an unreadable queue or scores, a lane that could not queue) is not
  # stamped, so the next pass asks again; one that ran and queued nothing waits (canary_idle).
  if grep -qE ': [1-9][0-9]* queued for ' <<<"$out"; then rm -f "$DIR/canary-idle"
  elif [ "$rc" = 0 ]; then printf '%s %s\n' "$(date +%Gw%V)" "$(date +%s)" >"$DIR/canary-idle"; fi
}

# canary_idle -> rc 0 while the last canary top-up queued nothing, in this ISO week, under
# DISPATCH_CANARY_IDLE_MIN ago ($DIR/canary-idle: "<week> <epoch>"). Every lane it skipped waits on a
# source's room, a provider hold, a spent monthly quota or a lane with no source, and its week's set
# queued already, none of which sends a signal dispatch could wait on, so the top-up asks again on this
# cadence instead of every pass: each ask reads the whole 10-day queue and each lane's room, about 20s
# (ar-7459). A new week asks at once, since its set is not queued yet, and so does the pass after
# canary_return sends a canary back to its lane.
canary_idle() {
  local week at
  read -r week at 2>/dev/null <"$DIR/canary-idle" || return 1   # stderr first: redirects apply left to right, so a missing stamp stays out of the runner log (ar-10208)
  [ "$week" = "$(date +%Gw%V)" ] && [[ "$at" =~ ^[0-9]+$ ]] && [ $(( $(date +%s) - at )) -lt $(( DISPATCH_CANARY_IDLE_MIN * 60 )) ]
}
