# shellcheck shell=bash
# priority.sh - the --priority pass: priority_pass, priority_batch and the answer parser they share.
# Sourced by agentctl-inbox-triage, whose board reads, ask, answered, budget seams and flags it uses,
# and reason_priority (inbox-epics.sh).

# One --priority answer line -> n, priority, why (the reason slug), split by US.
# shellcheck disable=SC2016 # jq source, not shell
PRIORITY_JQ='fromjson? | select(type == "object" and (.n | type) == "number")
  | [(.n | floor | tostring), ((.priority // "") | tostring), ((.why // "") | tostring)] | join("\u001f")'

# reason_levels: {<priority>: "<slug>, <slug>"}, each priority's reasons in list order, for the listing.
reason_levels() {
  awk -F'\t' '$1 !~ /^#/ && NF >= 2 { print $2 "\t" $1 }' "$REASONS_TSV" \
    | jq -Rnc '[inputs | split("\t")] | group_by(.[0]) | map({key: .[0][0], value: (map(.[1]) | join(", "))}) | from_entries'
}

# closest_reason <why> <target_priority>: the reason of <target_priority> closest in kind to <why>
# (ask 90S7AX: keep the row's own level, give it the closest reason). Falls back to the first
# listed reason of <target_priority> in REASONS_TSV.
closest_reason() {
  local why="${1//_/-}" target="$2" kind cand=""   # a model's runtime_fault is the slug runtime-fault
  case "$why" in
    outage|quick-fault|red-main|runtime-fault|firing-alert|fault|minor-fault) kind=fault ;;
    live-exposure|access-hole) kind=sec ;;
    *) kind=work ;;
  esac
  case "$kind:$target" in
    sec:urgent) cand=live-exposure ;;
    sec:high) cand=access-hole ;;
    fault:urgent|work:urgent) cand=outage ;;
    fault:high) cand=runtime-fault ;;
    work:high) cand=blocks-work ;;
    fault:normal|sec:normal) cand=fault ;;
    work:normal) cand=feature ;;
    fault:low|sec:low) cand=minor-fault ;;
    work:low) cand=upkeep ;;
  esac
  if [ -n "$cand" ] && [ "$(reason_priority "$cand")" = "$target" ]; then
    printf '%s\n' "$cand"
    return 0
  fi
  awk -F'\t' -v p="$target" '$1 !~ /^#/ && $2 == p { print $1; exit }' "$REASONS_TSV"
}

# kept_level <row> <level>: --reasons keeps the row's own <level> when its second answer (the
# caller's prio and why) still names another level. It says so and sets prio, why and want so the
# caller writes <level> with that level's closest reason, or nothing when the level lists none.
kept_level() {
  local closest what; closest="$(closest_reason "$why" "$2")"
  what="would go #$2 -> #$prio (#why/$why)"
  [ -n "$(reason_priority "$why")" ] || what="answered #why/${why:-none}, which is not on the reasons list"
  say "$1 $what: --reasons keeps a row's own priority${closest:+, written #$2 #why/$closest}"
  prio="$2" want="${closest:+$2}" why="$closest"
}

# priority_columns <batch json>: the columns priority_batch reads, into its arrays ids, raws, cur, curwhy and st.
priority_columns() {
  jq_into ids lines -r '.[] | .id // "line \(.line) (\(.text | .[0:40]))"' <<<"$1" \
    && jq_into raws nul -j '.[] | (if .id == null then .raw else "" end), "\u0000"' <<<"$1" \
    && jq_into cur lines -r '.[] | if .untriaged then "" else .priority end' <<<"$1" \
    && jq_into curwhy lines -r '.[] | .prio_why // ""' <<<"$1" \
    && jq_into st lines -r '.[] | .state' <<<"$1"
}

# priority_batch <project> <lane> <batch json> [again]: one call gives each row a priority and its
# reason, and one `ptask tag --why` writes both (a new priority and reason replace the old). A row
# with no id is written by its raw line (`ptask --exact`): a hand row the person wrote has none, and
# it ranks by default like any other (ar-6525). An answer whose priority is not its reason's, or
# whose reason is not on the list, writes nothing, except under --reasons (below). A started row is only ever raised (ar-4436).
# --reasons keeps a priority a row has unless --retag names it: the listing names that priority's
# reasons, an answer with one of them is written at the row's priority whatever priority it says,
# and the rows answered with another level's reason or an unknown one are asked once more on their own (`again`),
# whose wrong answers are said and written with that level's closest reason (ask 90S7AX: keep the
# level, give it the closest reason). Even under --retag the human lane's lowering is said, never
# written.
priority_batch() {
  local p="$1" lane="$2" batch="$3" again="${4:-}" listing n prio why want levels label feed
  local -a ids raws cur curwhy st redo=()
  priority_columns "$batch" || { feed_failed "$p ($lane) priority batch"; return "$JQ_RC"; }
  levels="$(reason_levels)"
  # A row whose priority --reasons keeps says so, with that priority's reasons, ahead of its text,
  # which carries no tags, and so does an untagged started row, which ranks as normal and is never
  # lowered: the model answers what this pass can write for it.
  # bounded: one row per end reason
  listing="$(jq -r --argjson reasons "$REASONS" --arg retag "$RETAG" --slurpfile lv <(printf '%s\n' "$levels") 'to_entries[]
    | (if .value.untriaged then "" else .value.priority // "" end) as $cur
    | "\(.key + 1). [\(.value.id // "-")] " + (if $reasons == 1 and $cur != "" and $cur != $retag then "(keeps #\($cur): \($lv[0][$cur] // "")) "
        elif .value.state == "doing" and $cur == "" then "(started, never below #normal) " else "" end)
      + .value.text | .[0:300]' <<<"$batch")" || { feed_failed "$p ($lane) priority listing"; return "$JQ_RC"; }
  label="$p ($lane) priority${again:+, asked again}"
  ask "$PRIORITY_PROMPT" "${#ids[@]}" "$label" "$INBOX_TRIAGE_CMD" "${again:-sized}" || return
  answered "$label" || return 1
  local -a seen=()
  feed="$(answer_feed "$PRIORITY_JQ")" || { feed_failed "the model's priority answers"; return "$JQ_RC"; }
  while IFS=$'\x1f' read -r n prio why; do
    [ "$n" -ge 1 ] 2>/dev/null && [ "$n" -le "${#ids[@]}" ] || continue
    [ -z "${seen[n]:-}" ] || continue   # one answer per row
    seen[n]=1
    want="$(reason_priority "$why")"
    # --reasons adds a reason and keeps the priority a row has, whoever set it, unless --retag
    # names that priority: its reason is written at it, any other (an unknown slug too) is asked again.
    if [ "$REASONS" = 1 ] && [ -n "${cur[n - 1]}" ] && [ "${cur[n - 1]}" != "$RETAG" ]; then
      if [ -n "$want" ] && [ "$want" = "${cur[n - 1]}" ]; then
        prio="$want"
      elif [ -z "$again" ]; then
        redo+=("$((n - 1))"); continue
      else
        kept_level "$p ($lane): ${ids[n - 1]}" "${cur[n - 1]}"
      fi
    fi
    [ -n "$want" ] && [ "$prio" = "$want" ] || continue
    [ "$prio" = "${cur[n - 1]}" ] && [ "$why" = "${curwhy[n - 1]}" ] && continue
    if [ "$REASONS" = 1 ] && [ "$lane" = human ] && [ -n "${cur[n - 1]}" ] && [ "$(prio_sort_rank "$prio")" -gt "$(prio_sort_rank "${cur[n - 1]}")" ]; then
      say "$p (human): ${ids[n - 1]} would go #${cur[n - 1]} -> #$prio (#why/$why): lowering a person's row needs the person"; continue
    fi
    # An untagged started row ranks as normal, so a low answer would lower it too.
    [ "${st[n - 1]}" = open ] || [ "$(prio_sort_rank "$prio")" -le "$(prio_sort_rank "${cur[n - 1]:-normal}")" ] || continue
    # The pass runs as a machine (agent-panel caller), so the chain event log names the runner, not a
    # session or queue item: judge-eval reads a tag by inbox-triage that sets a priority as the pass's, not a
    # correction of a filed row (pass_only), and fleet-bench's prio_default finds the last pass by it.
    local -a sel=(tag --why "$why" "${ids[n - 1]}")
    [ -z "${raws[n - 1]}" ] || sel=(--exact tag --why "$why" -- "${raws[n - 1]}")
    AGENTCTL_NAME=inbox-triage \
      pt "$p" "$lane" "${sel[@]}" && TAGGED=$((TAGGED + 1))
  done <"$feed"
  rm -f -- "$feed"
  for ((n = 1; n <= ${#ids[@]}; n++)); do [ -n "${seen[n]:-}" ] || KEPT=$((KEPT + 1)); done
  [ "${#redo[@]}" -gt 0 ] || return 0
  # The second ask is smaller than the batch `agent-core budget batch` sized, so a cap or a failed answer on it
  # is not the batch's, whose answers are written: its rows wait for the next pass. Only a budget
  # stop carries up, so lane_batches stops there.
  local r=0 again_batch
  again_batch="$(jq -c '. as $b | [$ARGS.positional[] | $b[tonumber]]' --args "${redo[@]}" <<<"$batch")" \
    || { feed_failed "$p ($lane) rows asked again"; return "$JQ_RC"; }
  priority_batch "$p" "$lane" "$again_batch" again || r=$?
  [ "$r" = "$EX_BUDGET" ] || [ "$r" = "$JQ_RC" ] || r=0
  return "$r"
}

# The --priority pass: every managed board's open rows with no priority tag (and with
# --retag <word> its open rows tagged #<word>), in batches, the boards with the most such rows first.
# A row with no id is asked too, and written by its raw line, unless that line has a twin in its
# lane: `ptask --exact` cannot tell twins apart, so the write would fail every night.
# A started row is never asked unless --reasons is on: agent-queue ranks its live item by the row's priority, and a
# re-judge that turned a high plan phase #low queued the next phase behind every other item (ar-4436), so
# priority_batch only ever raises it. --reasons adds every open or started row with no #why/, and keeps its priority.
# An epic is never asked either: it ranks as its most urgent open row, and `ptask tag` refuses it a tag.
# A row aimed at a later release (the feed's `later`, read with --later) is asked too: the board
# holds the open version only, so such a row surfaced untriaged the day its release opened, already
# older than the pass (20 rows at the v0.5.8 roll, 2026-11-30, ar-6525). So is a row in `## Waiting` (the
# feed's `waiting`): its release puts it on the board, and dispatch starts it, with no pass between (ar-11096).
priority_pass() {
  local board rows
  read_board --later --waiting || return 1
  board="$(managed_board <<<"$BOARD")"
  # shellcheck disable=SC2016 # jq source, not shell
  # bounded: one row per end reason
  rows="$(jq -c --arg retag "$RETAG" --arg only "$ONLY" --argjson reasons "$REASONS" '
    (.rows + (.later // []) + (.waiting // [])) as $all
    | (reduce ($all[] | select(.id == null) | "\(.project)\u0000\(.owner)\u0000\(.raw)") as $k ({}; .[$k] += 1)) as $twins
    | [$all[]
    | select(.id != null or $twins["\(.project)\u0000\(.owner)\u0000\(.raw)"] == 1)
    | select(.owner != null and .type != "epic" and ($only == "" or .project == $only)
             and ((.state == "open" and (.untriaged or ($retag != "" and .priority == $retag)))
                  or ($reasons == 1 and (.state == "open" or .state == "doing") and ((.prio_why // "") == ""))))]' <<<"$board")" || { feed_failed "the priority rows"; return 1; }
  lane_batches priority_batch "$rows"
}
# Rust or bash: Rust, notes-cli: the router parses and files board lines, which notes-cli owns, and repeats that parse in jq | carried by: outbox: inbox-triage asks and backlog passes in Rust | system: notes
