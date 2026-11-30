# shellcheck shell=bash
# inbox-triage lib: the intake sweep, the ask answers and --watch.
# Functions and constants only, sourced by .local/bin/agentctl-inbox-triage, which owns the globals they read
# and the modes that call them. No top-level side effect, so the sourcing order does not matter.

# split_waiting: lists become one line per ask, before anything reads them: everything after this
# treats one line as one item. Every sheet is asked, not only those the board counts, because a
# block indented as a whole counts 0 until it is moved left. Writes, so a dry run skips it.
split_waiting() {
  local p sheets rc=0
  [ "$DRY" = 1 ] && return 0
  [ -n "$ONLY" ] || notes outbox split >&2 || { say "notes outbox split failed"; proof_why "notes outbox split failed"; rc=1; }
  read_board || return 1
  sheets="$(managed_board <<<"$BOARD" | jq -r '.projects[].project' | sort -u)"
  while IFS= read -r p; do
    [ -n "$p" ] || continue
    [ -z "$ONLY" ] || [ "$p" = "$ONLY" ] || continue
    notes ptask "$p" split >&2 || { say "$p: cannot split the inbox"; proof_why "$p: cannot split the inbox"; rc=1; }
  done <<<"$sheets"
  return "$rc"
}

# unattended_projects: the projects an agent-lane worker takes with no tags, as dispatch reads them
# (`fleet-dispatch covered`: stage, repo, off list): there an agent does the work unattended, so
# rules/agent-run.md files a line where the worker reads.
unattended_projects() {
  fleet-dispatch covered 2>/dev/null | paste -sd, - | sed 's/,/, /g'
}

# One sweep's pass: lists split, the outbox, then every inbox.
pass() {
  local ob board all seen near rc=0 mrc p lines from raw text size r details
  split_waiting || rc=1
  ob="$(notes outbox list --json 2>/dev/null)" || { say "notes outbox list failed"; proof_why "notes outbox list failed"; return 1; }
  # What the record says was left, held or refused, and the neighbours of a left outbox line (held.sh).
  cap_load
  local rec; rec="$(record_seen "$HERE/agentctl-inbox-triage")"
  seen="$(jq -c .seen <<<"$rec")" near="$(jq -c .near <<<"$rec")"
  local fresh='select($seen[.from + "\t" + .text] | not)'
  # An outbox line the human was asked about waits for the answer while `asked` is its newest
  # outbox record (an answer that could not be applied records `left` after it, which the seen map
  # reads), and a line over this sweep's ask cap waits for the next sweep. A #p: tag the human adds
  # meanwhile still moves it: the tagged path reads neither.
  local asked='{}'
  [ -s "$RECORD" ] && asked="$(jq -cn '[inputs | select(.from == "outbox")] | group_by(.text)
    | map(select(last.action == "asked") | {key: .[0].text, value: true}) | from_entries' "$RECORD" 2>/dev/null || echo '{}')"
  asked="$(jq -c --argjson d "$DEFERRED" '. + ($d | map({key: ., value: true}) | from_entries)' <<<"$asked")"
  # A `#ask` or `#investigate` line is a question, not work: it is answered and leaves the outbox, and goes no further.
  while IFS=$'\x1f' read -r -d '' look raw question text details; do
    ask_line "$look" "$raw" "$question" "$text" "$details"; mrc=$?
    [ "$mrc" = 0 ] || [ "$mrc" = "$EX_BUDGET" ] || rc=1
    [ "$BUDGET_STOP" = 1 ] && break
  done < <(jq -j --argjson seen "$seen" --arg only "$ONLY" ".[] | select(.look and \$only == \"\") | {from: \"outbox\", look, raw, question, text, details} | $fresh
    | .look, \"\u001f\", .raw, \"\u001f\", .question, \"\u001f\", .text, \"\u001f\", ((.details // []) | map(\"  \" + .) | join(\"\\n\")), \"\u0000\"" <<<"$ob")
  ob="$(jq -c '[.[] | select(.look | not)]' <<<"$ob")"
  # A `#p:` line that names a project exactly moves with no model and is triaged from that inbox.
  # One that names none (a typo, a short name) is not refused: it goes to the model with the word
  # as a hint, like a line with no tag.
  local missed='[]'
  while IFS=$'\x1f' read -r -d '' p raw text; do
    move_out "$p" "$raw" "$text" "#p: tag" tagged; mrc=$?
    if [ "$mrc" = "$EX_NO_PROJECT" ]; then
      say "outbox: #p:$p names no project, left for the model: $raw"
      missed="$(jq -c --arg raw "$raw" '. + [$raw]' <<<"$missed")"
    elif [ "$mrc" != 0 ]; then rc=1; fi
  done < <(jq -j --argjson seen "$seen" --arg only "$ONLY" ".[] | select(.project and (\$only == \"\" or .project == \$only))
    | {from: \"outbox\", raw, text, project} | $fresh | .project, \"\u001f\", .raw, \"\u001f\", .text, \"\u0000\"" <<<"$ob")

  read_board || return 1
  board="$(managed_board <<<"$BOARD")"
  # A `<id>: <words>` line answers its open row, with no model.
  [ -z "$ONLY" ] && while IFS=$'\x1f' read -r -d '' p raw text; do
    answer "$p" "$raw" "$text" "$board" || rc=1
  done < <(jq -j --argjson seen "$seen" --arg re "$ID_LINE_RE" --argjson missed "$missed" ".[] | select(((.project | not) or (.raw as \$r | \$missed | index(\$r) != null)) and (.text | test(\$re)))
    | {from: \"outbox\", raw, text} | $fresh | (.text | capture(\$re).id), \"\u001f\", .raw, \"\u001f\", .text, \"\u0000\"" <<<"$ob")
  all='[]'
  [ -z "$ONLY" ] && all="$(jq -c --arg re "$ID_LINE_RE" --argjson missed "$missed" --argjson asked "$asked" --argjson near "$near" '[.[]
    | select(((.project | not) or (.raw as $r | $missed | index($r) != null)) and (.text | test($re) | not) and ($asked[.text] | not))
    | {from: "outbox", raw, text, details, typed: false, hint: (.project // ""), near: ($near[.text] // [] | unique)}]' <<<"$ob")"
  while IFS= read -r p; do
    [ -n "$ONLY" ] && [ "$p" != "$ONLY" ] && continue
    agentctl report --name "$NAME" "item=$p" >/dev/null 2>&1 || true
    lines="$(notes ptask "$p" inbox --json 2>/dev/null)" || { say "$p: cannot read the inbox"; proof_why "$p: cannot read the inbox"; rc=1; continue; }
    all="$(jq -c --arg p "$p" --argjson all "$all" '$all + [.[] | {from: $p, raw, text, details, typed}]' <<<"$lines")"
  done < <(jq -r '.projects[] | select(.inbox > 0) | .project' <<<"$board" | sort -u)
  all="$(jq -c --argjson seen "$seen" --arg re "$SESSION_RE" "[.[] | $fresh | .session = (.text | test(\$re))]" <<<"$all")"

  # Typed already (the CLI reads the row grammar, so this script holds no copy of it): `file`
  # with no --as files it as written. A session's follow-up is never filed this way: the typed
  # path skips the twin check, so it goes to the model with the rows closest to it.
  while IFS=$'\x1f' read -r -d '' from raw text; do
    file_line "$from" "$raw" "$text" --want "$(want_channel "$from")" --why "typed"
  done < <(jq -j '.[] | select(.typed and (.session | not)) | .from, "\u001f", .raw, "\u001f", .text, "\u0000"' <<<"$all")
  size="$(budget_batch "$NAME" "$INBOX_TRIAGE_MAX")"
  all="$(jq -c --argjson max "$size" '[.[] | select((.typed | not) or .session)] | {take: .[:$max], over: (.[$max:] | length)}' <<<"$all")"
  local over; over="$(jq .over <<<"$all")"
  [ "$over" -gt 0 ] && { KEPT=$((KEPT + over)); OVER=1; }
  [ "$(jq '.take | length' <<<"$all")" -gt 0 ] || return "$rc"
  route "$(jq -c .take <<<"$all")" "$board"; r=$?
  # Capped: the next pass asks the same lines at the halved size. One line that caps alone is
  # refused, so it waits for the person instead of being asked again every sweep.
  # CAPPED holds until a call fits, so a sweep whose passes all capped ends FAILED.
  CAPPED=0
  if [ "$r" = "$CALLS_RC_CAPPED" ]; then
    if [ "$size" -gt 1 ]; then
      CAPPED=1; KEPT=$((KEPT + $(jq '.take | length' <<<"$all"))); OVER=1
    else
      FAILED=$((FAILED + 1))
      note refused "$(jq -r '.take[0].from' <<<"$all")" "too big for one call at the per-call cap" "$(jq -r '.take[0].text' <<<"$all")"
    fi
  elif [ "$r" = "$EX_BUDGET" ]; then
    KEPT=$((KEPT + $(jq '.take | length' <<<"$all")))
  elif [ "$r" != 0 ]; then
    rc=1
  fi
  return "$rc"
}

# One sweep: passes until the inbox flag holds still and nothing is over the cap, then the
# inbox page and the proof.
sweep() {
  local k before rc=0 verdict
  FILED=0; KEPT=0; FAILED=0; ROUTED=0; CAPPED=0; BUDGET_STOP=0; ANSWERED=0; ASKED=0; DEFERRED='[]'; LINES_DROPPED=0; IMPROVED=0; HELD=0
  if [ "$WATCH" = 1 ] && [ -e "$PAUSED" ]; then say "the fleet is paused; the sweep waits for the resume"; return 0; fi
  door_load "$NAME" "$RECORD" || say "the door allowance is unread (no ingest record): the board cap alone holds"
  for ((k = 1; k <= INBOX_TRIAGE_PASSES; k++)); do
    before="$(flag_state)"; OVER=0
    pass || rc=1
    [ "$DRY" = 1 ] || [ "$BUDGET_STOP" = 1 ] && break
    [ "$OVER" = 0 ] && [ "$(flag_state)" = "$before" ] && break
  done
  [ "$CAPPED" = 0 ] || rc=1
  [ "$rc" = 0 ] && [ "$BUDGET_STOP" = 1 ] && rc="$EX_BUDGET"
  SUMMARY="moved $ROUTED from the outbox, filed $FILED, left $KEPT, refused $FAILED, answered $ANSWERED, asked you $ASKED, dropped $LINES_DROPPED, improvements $IMPROVED, held $HELD, batch $(budget_batch "$NAME" "$INBOX_TRIAGE_MAX")"
  say "$SUMMARY"
  [ "$DRY" = 1 ] && return "$rc"
  notes ingest page >/dev/null 2>&1 || say "notes ingest page failed"
  # A row waits for its plan: the planner runs as its own unit, so intake never waits on it.
  "$HERE/agentctl-inbox-plan" --kick || true
  verdict=NOOP
  local handled=$((FILED + ROUTED + ANSWERED + ASKED + LINES_DROPPED + IMPROVED))
  [ "$handled" -gt 0 ] && verdict=WORKED
  [ "$rc" = "$EX_BUDGET" ] && { verdict=BLOCKED; SUMMARY="budget: $SUMMARY"; }
  [ "$rc" = 1 ] && verdict=FAILED
  # A sweep that handled a line says so in the record, stopped or not, so its moves and filings
  # read as one run.
  [ $((handled + KEPT + FAILED)) -gt 0 ] \
    && chain_event intake sweep outbox "inbox sweep" --why "$SUMMARY"
  if [ "$rc" != 0 ]; then
    # A stopped sweep leaves its lines waiting: the pipeline line's inbox node reads it from the record.
    local why; why="$(proof_reasons)"
    chain_event intake sweep-stopped outbox "inbox sweep" --why "${why:-$SUMMARY}"
  fi
  proof_report "$NAME" "$verdict" "$SUMMARY"
  agentctl report --name "$NAME" "detail=$SUMMARY" next= >/dev/null 2>&1 || true
  return "$rc"
}

# answer_ask <id>: the human's answer to a which-project ask (ask-resume runs this, no model). A
# project moves the line to its inbox, where the next sweep files it (the move's save wakes the
# runner); `drop` takes it out of the outbox. Any other answer leaves it, with why.
answer_ask() {
  local id="$1" ans text raw p
  ans="$(agent-ask show "$id" 2>/dev/null | sed -n 's/^answer: //p' | awk 'NR==1')"
  # The first word, as a slug: `Scratch.` and `scratch, the menu one` both answer scratch.
  ans="$(awk '{print tolower($1)}' <<<"$ans" | tr -cd 'a-z0-9_-')"
  [ -n "$ans" ] || { say "ask $id: no answer yet"; return 1; }
  text="$(jq -rn --arg id "$id" '[inputs | select(.action == "asked" and .why == $id) | .text] | last // ""' "$RECORD" 2>/dev/null)"
  [ -n "$text" ] || { say "ask $id: no outbox line was asked about with it"; return 1; }
  raw="$(notes outbox list --json 2>/dev/null | jq -r --arg t "$text" 'first(.[] | select(.text == $t) | .raw) // ""')"
  [ -n "$raw" ] || { say "ask $id: the line is no longer in the outbox: $text"; return 0; }
  if [ "$ans" = drop ]; then
    [ "$DRY" = 1 ] && { printf 'would drop [outbox] %s\n' "$raw"; return 0; }
    notes outbox drop -- "$raw" >/dev/null || { left outbox "$text" "the answer drop could not be applied (notes outbox drop failed)"; return 1; }
    say "ask $id: dropped $text"; return 0
  fi
  p="$(notes board --json 2>/dev/null | managed_board | jq -r --arg p "$ans" 'first(.projects[] | select(.project == $p) | .project) // ""')"
  if [ -z "$p" ]; then
    left outbox "$text" "the answer '$ans' names no project; tag it #p:<project>"; return 0
  fi
  move_out "$p" "$raw" "$text" "ask answer: $id"
}

# The directories whose saves wake a sweep: the outbox's, each project's (its human sheet holds
# the inbox; agent boards have none), and the fleet state dir, for PAUSED going away.
watch_dirs() {
  { dirname "$OUTBOX"; dirname "$PAUSED"
    notes board --json 2>/dev/null | jq -r '.projects[].dir'
  } | while IFS= read -r d; do [ -d "$d" ] && printf '%s\n' "$d"; done | sort -u
}

# watch_sweep: one sweep, then WAIT for --watch: 0 after a clean sweep, else the backoff from
# INBOX_RETRY_S, doubling to INBOX_RETRY_MAX_S, so a failed sweep is retried with no save. A sweep
# stopped at its budget takes the same backoff: a refused call costs nothing, and the retry is what
# notices a raise or midnight, which send no event.
watch_sweep() {
  local rc
  sweep; rc=$?
  if [ "$rc" = 0 ]; then WAIT=0; return 0; fi
  if [ "$WAIT" = 0 ]; then WAIT=$INBOX_RETRY_S; else WAIT=$((WAIT * 2)); fi
  [ "$WAIT" -le "$INBOX_RETRY_MAX_S" ] || WAIT=$INBOX_RETRY_MAX_S
  if [ "$rc" = "$EX_BUDGET" ]; then say "the sweep stopped at its budget; it runs again in ${WAIT}s unless a save comes first"
  else say "the sweep failed; it runs again in ${WAIT}s unless a save comes first"; fi
  local at; at=$(($(date +%s) + WAIT))
  agentctl report --name "$NAME" "detail=$SUMMARY; retry $(date -d "@$at" +%H:%M)" "next=$at" >/dev/null 2>&1 || true
}

# --watch: a sweep now, then one after each burst of saves, and again on the backoff after a failure. Writers (notes, nvim) replace a file
# by rename, so the directories are watched, not the files. Returns 1 when inotifywait ends, so
# systemd restarts the runner.
watch() {
  command -v inotifywait >/dev/null || { say "--watch needs inotifywait (inotify-tools)"; return 1; }
  local dirs fd pid got
  local -a d
  while :; do
    dirs="$(watch_dirs)"
    mapfile -t d <<<"$dirs"
    exec {fd}< <(exec inotifywait -m -q -e close_write,moved_to,delete --format '%w%f' \
      --include '/(README\.md|outbox\.md|PAUSED)$' "${d[@]}")
    pid=$!
    watch_sweep
    got=0
    while :; do
      if [ "$WAIT" -gt 0 ]; then
        # A failed sweep (a usage limit, a broken call) has no event that says it would now pass,
        # so it runs again on the backoff when no save comes first.
        read -r -t "$WAIT" -u "$fd" _; got=$?
        if [ "$got" -gt 128 ]; then watch_sweep; continue; fi
      else
        read -r -u "$fd" _; got=$?
      fi
      [ "$got" = 0 ] || break
      # The debounce: each read returns on the next save, or times out once the saves stop.
      while :; do read -r -t "$INBOX_SWEEP_QUIET" -u "$fd" _ || { got=$?; break; }; done
      watch_sweep
      [ "$got" -gt 128 ] || break
      [ "$(watch_dirs)" = "$dirs" ] || { got=dirs; break; }
    done
    exec {fd}<&-
    kill "$pid" 2>/dev/null
    [ "$got" = dirs ] || { say "inotifywait ended"; return 1; }
    say "a project came or went; watching the new set"
  done
}

