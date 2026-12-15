# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# langfuse.sh - the one push to Langfuse's ingestion API, and session-outcomes' marked pushes of its
# session scores and the judge lanes' verdict scores (lf_push), which read the runner's settings. Scores in Langfuse are a view: the
# rows they come from stay canonical, so a failed push is retried by the caller's mark.

LF_BATCH=100   # events per ingestion request

# lf_ingest <curl> <url> <key> <events file> <workdir>: post the events (one JSON event per
# line) in batches. Sets LF_SENT to the events Langfuse accepted and LF_STATUS to the HTTP code
# of the first batch not taken whole (else the last). Returns 1 when any event was not taken,
# with the reason on stderr. A batch Langfuse answered with per-event errors (a 207) took the
# rest, so the next batch still goes: one bad event never stops the others being sent. The
# caller's mark still holds, so the rejected event is retried and stays on stderr until its
# builder is fixed. A batch Langfuse did not answer stops the push there.
lf_ingest() {
  local curl="$1" url="$2" key="$3" events="$4" work="$5" batch n=0 total rejected failed=""
  LF_SENT=0 LF_STATUS=""
  # bounded: a numeric setting
  jq -cn --argjson b "$LF_BATCH" '[inputs] | range(0; length; $b) as $i | {batch: .[$i:$i + $b]}' \
    < "$events" > "$work/lf.batches" || { echo "langfuse: could not batch the events" >&2; return 1; }
  while IFS= read -r batch; do
    n=$((n + 1))
    printf '%s' "$batch" > "$work/lf.body"
    # The key goes in on stdin (-K -), never argv, where any `ps` would show it.
    LF_STATUS="$(printf 'user = "%s"\n' "$key" | "$curl" -sS -K - -o "$work/lf.resp" -w '%{http_code}' \
      --max-time 30 -H 'Content-Type: application/json' \
      --data-binary @"$work/lf.body" "$url/api/public/ingestion" 2>"$work/lf.err")" || LF_STATUS=000
    rejected="$(jq '.errors | length' "$work/lf.resp" 2>/dev/null)" || rejected=""
    # 207 is the normal answer: per-event results, any of which can be an error.
    if { [ "$LF_STATUS" = 200 ] || [ "$LF_STATUS" = 207 ]; } && [[ "$rejected" =~ ^[0-9]+$ ]]; then
      total="$(jq '.batch | length' "$work/lf.body")"
      LF_SENT=$((LF_SENT + total - rejected))
      [ "$rejected" = 0 ] && continue
      failed="${failed:-$LF_STATUS}"
      # The first rejection's id, message and the field its schema check names (`error` is the
      # issue list, sent as a JSON string today).
      echo "langfuse: batch $n: $rejected of $total event(s) rejected (HTTP $LF_STATUS), first: $(jq -r '.errors[0]
        | "\(.id) \(.status // "") \(.message // ""), field \(((.error | if type == "string" then fromjson else . end
            | .[0].path | map(tostring) | join("."))? // "?"))"' "$work/lf.resp" 2>/dev/null)" >&2
    else
      echo "langfuse: batch $n failed (HTTP $LF_STATUS): $(head -c 300 "$work/lf.resp" "$work/lf.err" 2>/dev/null)" >&2
      return 1
    fi
  done < "$work/lf.batches"
  [ -z "$failed" ] || { LF_STATUS="$failed"; return 1; }
}

# lf_delete <curl> <url> <key> <ids file> <workdir>: delete each score id (one per line) via
# DELETE /api/public/scores/<id>. Any 2xx is a deletion (Langfuse answers 202, "Score deletion
# queued successfully"); 404 is treated as already absent. Sets LF_DELETED to the count of 2xx
# deletions and LF_STATUS to the last HTTP code. Returns 1 on any other code.
lf_delete() {
  local curl="$1" url="$2" key="$3" ids="$4" work="$5" id code
  LF_DELETED=0 LF_STATUS=""
  while IFS= read -r id; do
    [ -n "$id" ] || continue
    : > "$work/lf.del.resp"
    code="$(printf 'user = "%s"\n' "$key" | "$curl" -sS -K - -X DELETE -o "$work/lf.del.resp" -w '%{http_code}' \
      --max-time 30 "$url/api/public/scores/$id" 2>"$work/lf.del.err")" || code=000
    LF_STATUS="$code"
    if [[ "$code" == 2[0-9][0-9] ]]; then
      LF_DELETED=$((LF_DELETED + 1))
    elif [ "$code" != 404 ]; then
      echo "langfuse: delete $id failed (HTTP $code): $(head -c 300 "$work/lf.del.resp" "$work/lf.del.err" 2>/dev/null)" >&2
      return 1
    fi
  done < "$ids"
}

# lf_cap ALL DUE - the rows of DUE one push sends: all of them with --all or when they fit in
# LF_MAX_ROWS, else the oldest runs through the one that reaches the cap. That run goes whole, so the
# mark (the newest observed sent) never splits a run, and --all's mark is the newest of all.
lf_cap() {
  local cut
  if [ "$1" = --all ] || [ "$(wc -l < "$2")" -le "$LF_MAX_ROWS" ]; then
    cat "$2"
    return
  fi
  cut="$(jq -r .observed "$2" | LC_ALL=C sort | sed -n "${LF_MAX_ROWS}p")" || return 1
  jq -c --arg cut "$cut" 'select(.observed <= $cut)' "$2"
}

# lf_push [--all] WORKDIR - send every session's newest row observed after the mark (all
# of them with --all) to Langfuse, at most LF_MAX_ROWS of them (lf_cap), then move the mark past
# what went; then the same for the judge lanes' verdicts (lf_push_judge). Prints one status phrase
# for the run's report. Never fails the run: the outcome rows are already written and are the
# record; a push that failed says so on stderr and in the report, and is retried next run.
lf_push() {
  local all="$1" work="$2" key mark since
  local mark_file
  mark_file="$LF_MARK_DIR/mark"
  if [ -z "$LF_URL" ]; then
    printf 'langfuse: no URL (SO_LF_URL)'
    return 0
  fi
  key="$({ tr -d '[:space:]' <"${LF_KEY_FILE:-/dev/null}"; } 2>/dev/null)" || key=""
  if [ -z "$key" ]; then
    printf 'langfuse: no key (%s)' "${LF_KEY_FILE:-no SO_LF_KEY_FILE}"
    return 0
  fi
  mark=""
  [ "$all" = --all ] || mark="$(cat "$mark_file" 2>/dev/null)"
  since=$((NOW - LF_TTL_DAYS * 86400))
  local left
  if [ "$all" != --all ] && ! [[ "$LF_MAX_ROWS" =~ ^[1-9][0-9]*$ ]]; then
    printf "langfuse: FAILED, SO_LF_MAX_ROWS='%s' is not a whole number of rows" "$LF_MAX_ROWS"
    lf_push_judge "$all" "$work" "$key" "$since"
    return 0
  fi
  # bounded: a number, flag or timestamp
  if ! so_latest "$OUT" | jq -c --arg m "$mark" --argjson since "$since" \
    'select(.observed > $m and .updated_epoch >= $since)' > "$work/lf.due" \
    || ! lf_cap "$all" "$work/lf.due" > "$work/lf.rows"; then
    echo "$NAME: langfuse: could not read $OUT" >&2
    printf 'langfuse: FAILED reading outcomes'
    return 0
  fi
  LF_SENT=0 LF_DELETED=0   # a push with only deletes, or none, sends no score
  if [ ! -s "$work/lf.rows" ]; then
    printf 'langfuse: nothing new'
  elif ! so_langfuse_events < "$work/lf.rows" > "$work/lf.events" \
    || ! so_langfuse_deletes < "$work/lf.rows" > "$work/lf.deletes"; then
    echo "$NAME: langfuse: could not build score events" >&2
    printf 'langfuse: FAILED building events'
  elif { [ -s "$work/lf.events" ] && ! lf_ingest "$CURL" "$LF_URL" "$key" "$work/lf.events" "$work"; } \
    || { [ -s "$work/lf.deletes" ] && ! lf_delete "$CURL" "$LF_URL" "$key" "$work/lf.deletes" "$work"; }; then
    printf 'langfuse: FAILED (HTTP %s) after %s score(s), retried next run' "$LF_STATUS" "$LF_SENT"
  else
    mkdir -p "${mark_file%/*}" && jq -rs 'map(.observed) | max' "$work/lf.rows" > "$mark_file"
    left=$(($(wc -l < "$work/lf.due") - $(wc -l < "$work/lf.rows")))
    printf 'langfuse: %s score(s) for %s session(s)%s%s' "$LF_SENT" "$(wc -l < "$work/lf.rows")" \
      "$([ "$LF_DELETED" -gt 0 ] && printf ', %s deleted' "$LF_DELETED")" \
      "$([ "$left" -gt 0 ] && printf ', %s left for the next run (SO_LF_MAX_ROWS=%s)' "$left" "$LF_MAX_ROWS")"
  fi
  lf_push_judge "$all" "$work" "$key" "$since"
}

# lf_push_judge ALL WORKDIR KEY SINCE - each judge verdict judged after its own mark, as a score
# on the session its call ran as (judge_langfuse_events). Appends "; judge: ..." to the report,
# and nothing when there was no verdict to send.
lf_push_judge() {
  local all="$1" work="$2" key="$3" since="$4" mark_file mark=0
  mark_file="$LF_MARK_DIR/judge-mark"
  [ "$all" = --all ] || mark="$(cat "$mark_file" 2>/dev/null || echo 0)"
  judge_verdicts "$SO_ASKS" "$SO_VERDICTS" |
    judge_langfuse_events "$AGENTCTL_CALLS" "$since" "${mark:-0}" > "$work/jv.events" 2>/dev/null || {
    printf '; judge: FAILED building events'
    return 0
  }
  [ -s "$work/jv.events" ] || return 0
  jq -c 'del(.epoch)' "$work/jv.events" > "$work/jv.send"
  if lf_ingest "$CURL" "$LF_URL" "$key" "$work/jv.send" "$work"; then
    mkdir -p "${mark_file%/*}" && jq -s 'map(.epoch) | max' "$work/jv.events" > "$mark_file"
    printf '; judge: %s score(s)' "$LF_SENT"
  else
    printf '; judge: FAILED (HTTP %s) after %s score(s), retried next run' "$LF_STATUS" "$LF_SENT"
  fi
}
