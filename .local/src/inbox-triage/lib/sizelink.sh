#!/usr/bin/env bash
# agentctl-inbox-triage lib: the --link pass.
# Functions only, sourced by .local/bin/agentctl-inbox-triage, which owns the globals they read and the
# passes that call them. No top-level side effect, so the sourcing order does not matter.

# link_cache <project>: the answers a --link --dry-run got, one `{owner, raw, system, of, epic}`
# per line. The next run reuses each whose row is still byte for byte the same, so the apply
# writes what the dry run printed and a dry run stopped at its budget resumes; only rows changed
# since go to the model. The apply removes the file after.
link_cache() { triage_cache link "$1"; }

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
  jq_into raws nul -j '.[] | .raw, "\u0000"' <<<"$batch" \
    && listing="$(jq -r 'to_entries[] | "\(.key + 1). [\(.value.id)] \(.value.text)"' <<<"$batch")" \
    || { feed_failed "$p ($lane) link batch"; return 1; }
  listing="$(cut -c1-300 <<<"$listing")"
  project_systems="$(systems_of "$p")"
  feature_epics="$(epics_of "$p" "$epics" | grep -viE ' to standard$')"
  ask "$LINK_PROMPT" "${#raws[@]}" "$p ($lane) link" "$INBOX_TRIAGE_CMD" sized || return
  answered "$p ($lane) link" || return 1
  cache="$(link_cache "$p")"
  local -a seen=()
  local feed
  feed="$(answer_feed "$LINK_JQ")" || { feed_failed "the model's link answers"; return 1; }
  while IFS=$'\x1f' read -r n sys of epic; do
    [ "$n" -ge 1 ] 2>/dev/null && [ "$n" -le "${#raws[@]}" ] || continue
    [ -z "${seen[n]:-}" ] || continue   # one answer per row
    seen[n]=1
    sys="$(clean 40 <<<"$sys")" of="$(clean 40 <<<"$of")"
    [ "$DRY" = 1 ] && jq -cn --arg l "$lane" --arg r "${raws[n - 1]}" --arg s "$sys" --arg o "$of" --arg e "$epic" \
      '{owner: $l, raw: $r, system: $s, of: $o, epic: $e}' >>"$cache"
    link_row "$p" "$lane" "${raws[n - 1]}" "$sys" "$of" "$epic" "$epics" "$tsv"
  done <"$feed"
  rm -f -- "$feed"
  for ((n = 1; n <= ${#raws[@]}; n++)); do [ -n "${seen[n]:-}" ] || KEPT=$((KEPT + 1)); done
  return 0
}

# The --link pass: each managed project's open, typed, unparented leaves on both boards, the
# project with the most first. A project with no system list is passed over: there is no
# standing epic to fall back on.
link_pass() {
  local board epics rows p lane tsv cache kept failed mine total off size r rc=0 raw sys of epic feed batch
  local -a projects
  read_board || return 1
  board="$(managed_board <<<"$BOARD")"
  epics="$(epics_open "$board")"
  # shellcheck disable=SC2016 # jq source, not shell
  rows="$(jq -c --arg only "$ONLY" '[.rows[]
    | select(.owner != null and .id != null and (.state == "open" or .state == "doing")
             and .type != null and .type != "epic" and (.tags | any(startswith("of/")) | not)
             and (.raw | test("^\\s") | not)
             and ($only == "" or .project == $only))]' <<<"$board")" || { feed_failed "the link rows"; return 1; }
  jq_into projects lines -r 'group_by(.project) | sort_by(-length) | .[][0].project' <<<"$rows" || { feed_failed "the link rows' projects"; return 1; }
  for p in "${projects[@]}"; do
    [ -n "$p" ] || continue
    tsv="$(project-stage-check "$p" --list 2>/dev/null)"
    [ -n "$tsv" ] || { say "$p: no system list, passed over"; continue; }
    agentctl report --name "$NAME" "item=$p" >/dev/null 2>&1 || true
    cache="$(link_cache "$p")" failed="$FAILED"
    kept="$(answers_kept "$cache" "$p" <<<"$rows")" || { feed_failed "$p's cached link answers"; rc=1; continue; }
    if [ -n "$kept" ]; then
      feed="$(jq_feed -r '[.owner, .raw, .system, .of, .epic] | join("\u001f")' <<<"$kept")" || { feed_failed "$p's cached link answers"; rc=1; continue; }
      while IFS=$'\x1f' read -r lane raw sys of epic; do
        link_row "$p" "$lane" "$raw" "$sys" "$of" "$epic" "$epics" "$tsv"
      done <"$feed"
      rm -f -- "$feed"
    fi
    for lane in human agent; do
      # shellcheck disable=SC2016 # jq source, not shell
      mine="$(jq -c --arg p "$p" --arg l "$lane" --slurpfile have <(printf '%s\n' "$kept") \
        '($have | map("\(.owner)\u0000\(.raw)") | INDEX(.)) as $h
        | [.[] | select(.project == $p and .owner == $l and ($h["\(.owner)\u0000\(.raw)"] | not))] | sort_by(.line)' <<<"$rows")" \
        && total="$(jq length <<<"$mine")" || { feed_failed "$p ($lane) rows"; rc=1; continue; }
      off=0
      answers_left "$cache" "$p" "$lane" "$total" && continue
      while [ "$off" -lt "$total" ]; do
        size="$(agent-core budget batch "$NAME" "$INBOX_TRIAGE_MAX")"
        batch="$(jq -c --slurpfile o <(printf '%s\n' "$off") --slurpfile m <(printf '%s\n' "$size") '.[$o[0]:$o[0] + $m[0]]' <<<"$mine")" \
          || { feed_failed "$p ($lane) batch"; rc=1; break; }
        link_batch "$p" "$lane" "$batch" "$epics" "$tsv"; r=$?
        [ "$r" = "$EX_CAPPED" ] && [ "$size" -gt 1 ] && continue
        [ "$r" = "$EX_BUDGET" ] && break 3
        [ "$r" = 0 ] || rc=1
        off=$((off + size))
      done
    done
    answers_done "$p" "$cache" "$failed"
  done
  [ "$rc" = 0 ] && [ "$BUDGET_STOP" = 1 ] && rc="$EX_BUDGET"
  return "$rc"
}
# Rust or bash: Rust, notes-cli | carried by: outbox: inbox-triage routing in Rust | system: notes
