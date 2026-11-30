#!/usr/bin/env bash
# agentctl-inbox-triage lib: the --size and --link passes.
# Functions only, sourced by .local/bin/agentctl-inbox-triage, which owns the globals they read and the
# passes that call them. No top-level side effect, so the sourcing order does not matter.

# size_batch <project> <lane> <batch json>: one call gives each row its points, and `ptask tag`
# writes each (`--add pts/<n>`, which also sets the row's #size/ to their band).
size_batch() {
  local p="$1" lane="$2" batch="$3" listing n pts
  local -a ids
  mapfile -t ids < <(jq -r '.[] | .id' <<<"$batch")
  listing="$(jq -r 'to_entries[] | "\(.key + 1). [\(.value.id)] \(.value.text)" + (([.value.details[] | select(. != "")]) as $d | if ($d | length) > 0 then "\n   " + ($d[:4] | join("\n   ")) else "" end)' <<<"$batch" | cut -c1-300)"
  ask "$SIZE_PROMPT" "${#ids[@]}" "$p ($lane) size" "$INBOX_SIZE_CMD" sized || return
  answered "$p ($lane) size" || return 1
  local -a seen=()
  while IFS=$'\x1f' read -r n pts; do
    [ "$n" -ge 1 ] 2>/dev/null && [ "$n" -le "${#ids[@]}" ] || continue
    case "$pts" in 1|2|3|5|8|13) ;; *) continue ;; esac   # off the scale: the row is left
    [ -z "${seen[n]:-}" ] || continue   # one answer per row
    seen[n]=1
    # The ingest record names the writer inbox-size, whoever ran the pass, as --priority does.
    AGENTCTL_NAME=inbox-size AGENT_QUEUE_ITEM='' CLAUDE_CODE_SESSION_ID='' \
      pt "$p" "$lane" tag --add "pts/$pts" "${ids[n - 1]}" && SCORED=$((SCORED + 1))
  done < <(sed -n '/^INBOX-TRIAGE-START$/,/^INBOX-TRIAGE-END$/p' <<<"$OUT" | sed '1d;$d' | jq -rR "$SIZE_JQ")
  for ((n = 1; n <= ${#ids[@]}; n++)); do [ -n "${seen[n]:-}" ] || KEPT=$((KEPT + 1)); done
  return 0
}

# The --size pass: every managed board's open top-level rows with no points (epics excepted: an
# epic weighs what its leaves do; child steps too, as --link skips them), in batches, the boards
# with the most such rows first. A row's old #size/, a hand-set one included, is in its text the
# model reads, and the points replace it: the stamp from machine load was no estimate.
size_pass() {
  local board rows
  read_board || return 1
  board="$(managed_board <<<"$BOARD")"
  # shellcheck disable=SC2016 # jq source, not shell
  rows="$(jq -c --arg only "$ONLY" '[.rows[]
    | select((.lane == "human" or .lane == "agent") and .id != null and (.state == "open" or .state == "doing")
             and .type != "epic" and .points == null and (.raw | test("^\\s") | not)
             and ($only == "" or .project == $only))]' <<<"$board")"
  lane_batches size_batch "$rows"
}

# link_cache <project>: the answers a --link --dry-run got, one `{lane, raw, system, of, epic}`
# per line. The next run reuses each whose row is still byte for byte the same, so the apply
# writes what the dry run printed and a dry run stopped at its budget resumes; only rows changed
# since go to the model. The apply removes the file after.
link_cache() { printf '%s/inbox-triage/link-%s.jsonl' "$INBOX_STATE" "$1"; }

# system_named <word> <systems tsv>: the id of the system the word names, by its id or an alias.
system_named() {
  [ -n "$1" ] || return 0
  awk -F'\t' -v a="${1,,}" 'tolower($1) == a { print $1; exit } { n = split(tolower($3), w, ","); for (i = 1; i <= n; i++) if (w[i] == a) { print $1; exit } }' <<<"$2"
}

# link_row <project> <lane> <raw> <system> <of> <new epic> <epics> <systems tsv>: one row under
# an epic. An area that already names a system (its id or an alias) stays; any other area becomes
# the model's system id. Then the row takes the open epic the model named, else the new epic it
# proposed (epic_new), else its system's standing epic through `edit --link`. A row with neither
# an open epic nor a system of the project is left as it is, and so is a row whose text does not
# start with its `type(area):` (a tag first, say), since its area cannot be swapped in place.
link_row() {
  local p="$1" lane="$2" raw="$3" sys="$4" of="$5" epic="$6" epics="$7" tsv="$8" text ty area rest own eid r
  text="$(sed -E 's/^[[:space:]]*- \[.\] //; s/[[:space:]]*<!--.*-->[[:space:]]*$//' <<<"$raw")"
  # The type and area come from the grammar's one home, `notes row parse`.
  IFS=$'\t' read -r ty area _ < <(notes row parse <<<"$text")
  [ "$area" = - ] && area=""
  own="$(system_named "$area" "$tsv")"
  if [ -n "$own" ]; then
    sys="$own"
  else
    sys="$(system_named "$sys" "$tsv")"
    rest="${text#"$ty${area:+($area)}:"}"
    if [ -n "$sys" ] && [ "$rest" != "$text" ]; then
      text="$ty($sys): ${rest#"${rest%%[! ]*}"}"
    else
      sys=""
    fi
  fi
  epic_known "$of" "$p" "$epics" || of=""
  # A dry run files no epic (epic_new exits 2 on one it would file), so its row prints under the
  # placeholder `#of/<new>`. A proposal counts once a pass, however many rows it takes.
  if [ -z "$of" ] && [ -n "$sys" ] && [ -n "$epic" ]; then
    epic="$(clean 150 <<<"$epic")" r=0
    eid="$(epic_new "$p" "$epic")" || r=$?
    case "$r" in 0) of="$eid" ;; 2) of='<new>' ;; esac
    if [ -n "$of" ] && [ -z "${NEW_SEEN["$p $epic"]:-}" ]; then NEW_SEEN["$p $epic"]=1; NEW_EPICS=$((NEW_EPICS + 1)); fi
  fi
  if [ -n "$of" ]; then
    pt "$p" "$lane" --exact edit --text "$(under_epic "$text" "$of")" -- "$raw" && LINKED=$((LINKED + 1))
  elif [ -n "$sys" ]; then
    pt "$p" "$lane" --exact edit --link --text "$text" -- "$raw" && STANDING=$((STANDING + 1))
  else
    KEPT=$((KEPT + 1))
  fi
}

# link_batch <project> <lane> <batch json> <epics> <systems tsv>: one call names each row's system
# and epic; a --dry-run keeps the answers in link_cache.
link_batch() {
  local p="$1" lane="$2" batch="$3" epics="$4" tsv="$5" listing n sys of epic cache project_systems feature_epics
  local -a raws
  mapfile -d '' -t raws < <(jq -j '.[] | .raw, "\u0000"' <<<"$batch")
  listing="$(jq -r 'to_entries[] | "\(.key + 1). [\(.value.id)] \(.value.text)"' <<<"$batch" | cut -c1-300)"
  project_systems="$(systems_of "$p")"
  feature_epics="$(epics_of "$p" "$epics" | grep -viE ' to standard$')"
  ask "$LINK_PROMPT" "${#raws[@]}" "$p ($lane) link" "$INBOX_PRIORITY_CMD" sized || return
  answered "$p ($lane) link" || return 1
  cache="$(link_cache "$p")"
  local -a seen=()
  while IFS=$'\x1f' read -r n sys of epic; do
    [ "$n" -ge 1 ] 2>/dev/null && [ "$n" -le "${#raws[@]}" ] || continue
    [ -z "${seen[n]:-}" ] || continue   # one answer per row
    seen[n]=1
    sys="$(clean 40 <<<"$sys")" of="$(clean 40 <<<"$of")"
    [ "$DRY" = 1 ] && jq -cn --arg l "$lane" --arg r "${raws[n - 1]}" --arg s "$sys" --arg o "$of" --arg e "$epic" \
      '{lane: $l, raw: $r, system: $s, of: $o, epic: $e}' >>"$cache"
    link_row "$p" "$lane" "${raws[n - 1]}" "$sys" "$of" "$epic" "$epics" "$tsv"
  done < <(sed -n '/^INBOX-TRIAGE-START$/,/^INBOX-TRIAGE-END$/p' <<<"$OUT" | sed '1d;$d' | jq -rR "$LINK_JQ")
  for ((n = 1; n <= ${#raws[@]}; n++)); do [ -n "${seen[n]:-}" ] || KEPT=$((KEPT + 1)); done
  return 0
}

# The --link pass: each managed project's open, typed, unparented leaves on both boards, the
# project with the most first. A project with no system list is passed over: there is no
# standing epic to fall back on.
link_pass() {
  local board epics rows p lane tsv cache kept failed mine total off size r rc=0 raw sys of epic
  read_board || return 1
  board="$(managed_board <<<"$BOARD")"
  epics="$(epics_open "$board")"
  # shellcheck disable=SC2016 # jq source, not shell
  rows="$(jq -c --arg only "$ONLY" '[.rows[]
    | select((.lane == "human" or .lane == "agent") and .id != null and (.state == "open" or .state == "doing")
             and .type != null and .type != "epic" and (.tags | any(startswith("of/")) | not)
             and (.raw | test("^\\s") | not)
             and ($only == "" or .project == $only))]' <<<"$board")"
  while IFS= read -r p; do
    [ -n "$p" ] || continue
    tsv="$(project-stage-check "$p" --list 2>/dev/null)"
    [ -n "$tsv" ] || { say "$p: no system list, passed over"; continue; }
    agentctl report --name "$NAME" "item=$p" >/dev/null 2>&1 || true
    cache="$(link_cache "$p")" failed="$FAILED"
    kept="$(answers_kept "$cache" "$p" <<<"$rows")"
    if [ -n "$kept" ]; then
      while IFS=$'\x1f' read -r lane raw sys of epic; do
        link_row "$p" "$lane" "$raw" "$sys" "$of" "$epic" "$epics" "$tsv"
      done < <(jq -r '[.lane, .raw, .system, .of, .epic] | join("\u001f")' <<<"$kept")
    fi
    for lane in human agent; do
      # shellcheck disable=SC2016 # jq source, not shell
      mine="$(jq -c --arg p "$p" --arg l "$lane" --slurpfile have <(printf '%s\n' "$kept") \
        '($have | map("\(.lane)\u0000\(.raw)") | INDEX(.)) as $h
        | [.[] | select(.project == $p and .lane == $l and ($h["\(.lane)\u0000\(.raw)"] | not))] | sort_by(.line)' <<<"$rows")"
      total="$(jq length <<<"$mine")"; off=0
      answers_left "$cache" "$p" "$lane" "$total" && continue
      while [ "$off" -lt "$total" ]; do
        size="$(budget_batch "$NAME" "$INBOX_TRIAGE_MAX")"
        link_batch "$p" "$lane" "$(jq -c --argjson o "$off" --argjson m "$size" '.[$o:$o + $m]' <<<"$mine")" "$epics" "$tsv"; r=$?
        [ "$r" = "$CALLS_RC_CAPPED" ] && [ "$size" -gt 1 ] && continue
        [ "$r" = "$EX_BUDGET" ] && break 3
        [ "$r" = 0 ] || rc=1
        off=$((off + size))
      done
    done
    answers_done "$p" "$cache" "$failed"
  done < <(jq -r 'group_by(.project) | sort_by(-length) | .[][0].project' <<<"$rows")
  [ "$rc" = 0 ] && [ "$BUDGET_STOP" = 1 ] && rc="$EX_BUDGET"
  return "$rc"
}
