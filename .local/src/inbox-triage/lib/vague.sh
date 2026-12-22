# shellcheck shell=bash
# vague.sh - the vague class of a skip: a line the person wrote that the sweep cannot read. Sourced by
# agentctl-inbox-triage, which owns the globals it reads (RECORD, DRY, KEPT, ASKED, LINES_DROPPED, FAILED,
# ANSWERED, INBOX_VAGUE_ASK_DAYS) and sets VAGUE_LINES=() and VAGUE_SWEPT=0 at the top of each sweep. No top-level side effect.
#
# The flow: route holds a vague skip (vague_hold); the sweep posts ONE approval ask for all of them
# after its passes (vague_post), one numbered entry per line, and records each as `asked`, to `vague`, with
# the ask's id, which keeps the line out of later sweeps (record_seen). An answer edits each line in
# place (vague_answer, from --answer) and the next sweep files it, or drops it on `drop`. A sweep that
# finds the ask still unanswered after INBOX_VAGUE_ASK_DAYS closes it and drops its lines (vague_expire);
# the watcher is woken at that time (vague_wake), so no sweep polls for it.

# A line's ask is open until a later `dropped` or `left` record of the same words: a drop and an
# outbox edit write the first themselves, a project inbox edit has vague_edit write it, and
# vague_answer leaves the line with the second.

# vague_now: the epoch now. INBOX_NOW stubs the clock in tests.
vague_now() { printf '%s\n' "${INBOX_NOW:-$(date +%s)}"; }

# route_skip <from> <raw> <text> <how> <class> <why>: route's skip verdict (it runs inside route, whose
# leave it calls). A session's follow-up that asks for no work leaves, with the reason; a vague line
# of the person's own is put to them in the sweep's one ask; any other stays.
route_skip() {
  if is_session "$3"; then drop_session "$1" "$2" "$3" "$4" || return 1
  elif [ "$5" = vague ]; then vague_hold "$1" "$2" "$3" "$6"
  else leave "$6"; fi
}

# vague_hold <from> <raw> <text> <why>: route's verdict on a vague line. It waits for the sweep's one
# ask; a later pass of the same sweep that meets the line again holds it once.
vague_hold() {
  local from="$1" text="$3" why="$4" k
  for k in "${VAGUE_LINES[@]}"; do
    [[ "$k" == "$from"$'\x1f'"$text"$'\x1f'* ]] && return 0
  done
  VAGUE_LINES+=("$from"$'\x1f'"$text"$'\x1f'"$why")
}

# vague_post: the sweep's one ask for every held line, an approval (only the human knows what a
# line meant). Not this runner's session or pane: the ask is the lines', and the triage runner must
# not read as blocked on it. A failed post records nothing, so the next sweep meets the lines again.
vague_post() {
  local n="${#VAGUE_LINES[@]}" i from text why t ctx="" q errf id proj="" entry
  [ "$n" -gt 0 ] || return 0
  for ((i = 0; i < n; i++)); do
    IFS=$'\x1f' read -r from text why <<<"${VAGUE_LINES[i]}"
    t="$(clean 100 <<<"$text")"; [ "${#text}" -le 100 ] || t="${t:0:97}..."
    entry="$((i + 1)). [$from] $t"
    [ -z "$why" ] || entry+=" ($(clean 60 <<<"$why"))"
    ctx+="${ctx:+; }$entry"
    [ -n "$proj" ] || [ "$from" = outbox ] || proj="$from"
  done
  q="$n line(s) of yours are too vague to act on: what did each mean, or drop it?"
  if [ "$DRY" = 1 ]; then printf 'would ask [vague] %s: %s\n' "$q" "$ctx"; ASKED=$((ASKED + 1)); return 0; fi
  ctx="inbox-triage could not tell what these lines ask. Lines: $ctx. Answer drop to drop all of them, or one entry per line, like '1: what I meant; 2: drop'. An unanswered ask drops them after ${INBOX_VAGUE_ASK_DAYS} days."
  errf="$(scratch_mktemp)" || { say "vague: the ask did not post: no scratch file for its stderr"; return 1; }
  if id="$(env -u CLAUDE_CODE_SESSION_ID -u TMUX -u TMUX_PANE -u AGENTCTL_NAME agent-ask post --kind approval --project "${proj:-$INBOX_VAGUE_ASK_PROJECT}" \
      --options "drop=drop every line listed|reply=answer one entry per line: its new words, or drop" \
      --recommend drop --why "a line nobody can read is cheaper dropped than guessed at" --context "$ctx" \
      --resume 'run:agentctl-inbox-triage --answer' -- "$q" 2>"$errf" | tail -n 1)" && [ -n "$id" ]; then
    rm -f -- "$errf"
    for ((i = 0; i < n; i++)); do
      IFS=$'\x1f' read -r from text why <<<"${VAGUE_LINES[i]}"
      vague_note "$from" "$id" "$text"
    done
    ASKED=$((ASKED + 1))
  else
    say "vague: the ask did not post: $(tail -n 1 "$errf")"; rm -f -- "$errf"
    return 1
  fi
}

# vague_note <from> <id> <text>: the line is put to the person in ask <id>. The `asked` record of the
# which-project ask, told apart by its `to` (vague).
vague_note() {
  [ "$DRY" = 1 ] && return 0
  notes ingest record --action asked --from "$1" --to vague --why "$2" -- "$3" >/dev/null || say "$1: not recorded as asked: $3"
}

# vague_records [id]: the lines put to the person, one per vague `asked` record, as
# `id US index US from US text US open US asked-epoch`; index is the line's entry number in its ask,
# open is true until a `dropped` or `left` record of the same words follows.
vague_records() {
  [ -s "$RECORD" ] || return 0
  # shellcheck disable=SC2016 # jq source, not shell
  jq -rn --arg id "${1:-}" "$JQ_EPOCH"'
    [inputs | select((.action == "dropped" or .action == "left" or (.action == "asked" and .to == "vague"))
                     and (.text | type) == "string" and (.why // "" | type) == "string")] as $r
    | [$r[] | select(.action == "asked" and ($id == "" or .why == $id))] as $a
    | ($a | map(.why) | unique[]) as $w
    | [$a[] | select(.why == $w)] | to_entries[]
    | .key as $i | .value as $v
    | ($r | map(select(.from == $v.from and .text == $v.text)) | last | .action == "asked") as $open
    | [$w, ($i + 1 | tostring), ($v.from // ""), $v.text, ($open | tostring), ((($v.ts | epoch) // 0) | tostring)] | join("\u001f")' "$RECORD"
}

# vague_ask_known <id>: whether the ask is a vague ask (answer_ask routes it here).
vague_ask_known() { [ -n "$(vague_records "$1" | awk 'NR<=1')" ]; }

# vague_edit <from> <text> <reply>: the line's words become what the person meant, in place; the
# next sweep routes it as a new line.
vague_edit() {
  local from="$1" text="$2" reply="$3"
  if [ "$DRY" = 1 ]; then printf 'would edit [%s] %s -> %s\n' "$from" "$text" "$reply"; return 0; fi
  if [ "$from" = outbox ]; then
    notes outbox edit --exact --to "$reply" -- "$text" >/dev/null
  else
    # an outbox edit records the old words as dropped itself; a sheet's inbox edit does not
    notes ptask "$from" --exact inbox edit --to "$reply" -- "$text" >/dev/null && note dropped "$from" "edited by the vague ask's answer" "$text"
  fi || {
    say "$from: not edited, left: $text"
    note refused "$from" "the vague ask's answer could not be applied" "$text"
    FAILED=$((FAILED + 1)); return 1
  }
}

# vague_gone <id> <from> <text>: true when no open line holds these words any more (removed, reworded
# or ticked by hand), and records that `dropped`: no later sweep retries an edit that cannot be made,
# and the same words typed again are new. notes exits 1 for this as for any failure, so only its
# `no ... line matches` counts.
vague_gone() {
  local id="$1" from="$2" text="$3" err
  if [ "$from" = outbox ]; then err="$(notes outbox show --exact -- "$text" 2>&1 >/dev/null)"
  else err="$(notes ptask "$from" --exact inbox show -- "$text" 2>&1 >/dev/null)"; fi
  grep -qE '^no (outbox|inbox) line matches ' <<<"$err" || return 1
  say "$from: ask $id's line is no longer there: $text"
  note dropped "$from" "vague (ask $id): the line was already gone" "$text"
}

# vague_replies <answer>: the per-line replies in a free-text answer, `<n> US <words>` each. An entry
# is `<n>: <words>` (a colon and a space, so a time like 3:00 is words); entries end at the next one.
vague_replies() {
  # shellcheck disable=SC2016 # jq source, not shell
  jq -rn --arg a "$1" '$a | [scan("(?:^|\\s)(\\d+):\\s+(.*?)(?=\\s+\\d+:\\s|$)")][] | [.[0], (.[1] | sub("[;\\s]+$"; ""))] | join("\u001f")'
}

# vague_answer <id>: the person's answer to a vague ask (ask-resume runs this through --answer, no
# model). `drop` alone drops every line; otherwise each line's entry says its new words or `drop`.
# A line the answer names no entry for stays as it was, left with why.
vague_answer() {
  local id="$1" show ans first n i from text open reply whole="" rec
  local -A rep=()
  show="$(agent-ask show "$id" 2>/dev/null)" || { say "ask $id: cannot read it"; return 1; }
  ans="$(sed -n 's/^answer: //p' <<<"$show" | awk 'NR==1')"
  [ -n "$ans" ] || { say "ask $id: no answer yet"; return 1; }
  first="$(awk '{print tolower($1)}' <<<"$ans" | tr -cd 'a-z0-9_-')"
  rec="$(vague_records "$id")"
  n="$(grep -c . <<<"$rec")"
  if [ "$first" = drop ] && [ -z "$(vague_replies "$ans")" ]; then whole=drop
  else
    while IFS=$'\x1f' read -r i reply; do [ -z "$i" ] || rep[$i]="$reply"; done < <(vague_replies "$ans")
    # One line asked: its answer is the whole text, with or without the number.
    [ "$n" != 1 ] || [ -n "${rep[1]:-}" ] || rep[1]="$ans"
  fi
  while IFS=$'\x1f' read -r _ i from text open _; do
    [ "$open" = true ] || continue
    ! vague_gone "$id" "$from" "$text" || continue
    reply="${rep[$i]:-}"; reply="$(tr -d '[:cntrl:]' <<<"$reply")"
    if [ "$whole" = drop ] || [ "$(awk '{print tolower($1)}' <<<"$reply" | tr -cd 'a-z0-9_-')" = drop ]; then
      drop_session "$from" "$text" "$text" "vague (ask $id answered drop)" || true
    elif [ -n "$reply" ]; then
      if vague_edit "$from" "$text" "$reply"; then ANSWERED=$((ANSWERED + 1)); fi
    else
      left "$from" "$text" "ask $id named no entry $i for this line"
    fi
  done <<<"$rec"
}

# vague_expire: before a sweep's passes, each open vague ask is settled. An answered one whose resume
# did not finish is finished here; a pending one older than INBOX_VAGUE_ASK_DAYS is closed (`agent-ask drop`,
# status cancelled) and then its lines are dropped as `vague (ask <id> unanswered <n>d)`; a cancelled one
# leaves its lines, with why, unless this expiry closed it and a line did not drop: that drop is tried
# again, unless the line is gone (vague_gone). An ask that would not close keeps its lines for a later
# sweep, and returns 1. Sets VAGUE_SWEPT.
vague_expire() {
  local now id i from text open at show status why k err failed=0
  local -A seen_ask=()
  now="$(vague_now)"; VAGUE_SWEPT="$now"
  while IFS=$'\x1f' read -r id i from text open at; do
    [ "$open" = true ] && [ -z "${seen_ask[$id]:-}" ] || continue
    seen_ask[$id]=1
    show="$(agent-ask show "$id" 2>/dev/null)"
    status="$(sed -n 's/^status: //p' <<<"$show" | awk 'NR==1')"
    [ "$status" != cancelled ] || ! grep -q '^closed_reason: vague: unanswered' <<<"$show" || status=expired
    case "$status" in
      answered) vague_answer "$id" || true ;;
      pending | expired)
        why="vague (ask $id unanswered ${INBOX_VAGUE_ASK_DAYS}d)"
        if [ "$status" = pending ]; then
          [ $((now - at)) -ge $((INBOX_VAGUE_ASK_DAYS * 86400)) ] || continue
          if [ "$DRY" != 1 ] && ! err="$(agent-ask drop "$id" "vague: unanswered ${INBOX_VAGUE_ASK_DAYS}d, its lines dropped" 2>&1 >/dev/null)"; then
            say "ask $id: not closed, so its lines wait: $(tail -n 1 <<<"$err")"
            proof_why "ask $id did not close"; FAILED=$((FAILED + 1)); failed=1; continue
          fi
        fi
        while IFS=$'\x1f' read -r _ _ from text open _; do
          [ "$open" = true ] || continue
          ! vague_gone "$id" "$from" "$text" || continue
          drop_session "$from" "$text" "$text" "$why" || true
        done < <(vague_records "$id") ;;
      "") say "ask $id: cannot read it; its vague lines wait" ;;
      *)
        while IFS=$'\x1f' read -r _ _ from text open _; do
          [ "$open" = true ] || continue
          left "$from" "$text" "its vague ask $id ended $status with no answer"
        done < <(vague_records "$id") ;;
    esac
  done < <(vague_records)
  return "$failed"
}

# vague_wake: the epoch the earliest open vague ask runs out, empty with none. The watcher sleeps
# until then (watch_sweep), the one moment no save announces. An ask already past its days when
# vague_expire looked (VAGUE_SWEPT) could not be settled: the next save tries it, not a wake a second.
vague_wake() {
  local id i from text open at first=""
  while IFS=$'\x1f' read -r id i from text open at; do
    [ "$open" = true ] && [ $((at + INBOX_VAGUE_ASK_DAYS * 86400)) -gt "$VAGUE_SWEPT" ] || continue
    if [ -z "$first" ] || [ "$at" -lt "$first" ]; then first="$at"; fi
  done < <(vague_records)
  [ -z "$first" ] || printf '%s\n' $((first + INBOX_VAGUE_ASK_DAYS * 86400))
}
