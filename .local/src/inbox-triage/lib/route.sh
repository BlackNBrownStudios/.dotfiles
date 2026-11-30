# shellcheck shell=bash
# inbox-triage lib: route: the one model call for a sweep's untyped lines, and its answer parse.
# Functions and constants only, sourced by .local/bin/agentctl-inbox-triage, which owns the globals they read
# and the modes that call them. No top-level side effect, so the sourcing order does not matter.

# route <lines json> <board json>: the one model call for a sweep's untyped lines, each
# {from, raw, text, details}, `from` being `outbox` or the project whose inbox holds it.
route() {
  local lines="$1" board="$2" names shared_repos srcs wide batch open epics systems out types unattended
  types="$(row_types)" || return 1
  names="$(jq -r '[.projects[] | "\(.project) (\(.profile))"] | unique | join(", ")' <<<"$board")"
  shared_repos="$(shared_repos)"
  unattended="$(unattended_projects)"
  srcs="$(jq -c '[.[].from] | unique' <<<"$lines")"
  wide="$(jq 'any(.[]; .from == "outbox")' <<<"$lines")"
  local -a froms=() raws=() texts=() nears=()
  mapfile -d '' -t froms < <(jq -j '.[] | .from, "\u0000"' <<<"$lines")
  mapfile -d '' -t raws < <(jq -j '.[] | .raw, "\u0000"' <<<"$lines")
  mapfile -d '' -t texts < <(jq -j '.[] | .text, "\u0000"' <<<"$lines")
  mapfile -d '' -t nears < <(jq -j '.[] | ((.near // []) | join(",")), "\u0000"' <<<"$lines")
  batch="$(jq -r 'to_entries[] | "\(.key + 1). [\(.value.from)] \(.value.text)" + (if (.value.hint // "") != "" then " (tagged #p:\(.value.hint), which is no project; it may name one of the projects above)" else "" end) + (if (.value.near // []) != [] then " (asked before: the lines written beside it went to \(.value.near | join(" and ")))" else "" end), (.value.details[]? | "   " + .)' <<<"$lines")"
  # An outbox line can go anywhere, so with one in the batch each project shows its newest rows.
  # A project's inbox line is shown only its closest rows (below), never its whole board, which
  # on a board of a thousand rows costs more than the sweep's day budget allows.
  open="$(jq -r --argjson wide "$wide" '
    [.rows[] | select($wide and .project != null and .state != "done" and .id != null)] | group_by(.project)[]
    | sort_by(.since // "") | reverse | .[:8][]
    | "\(.id)\t\(.project)\t\(.lane)\t\(.text)"' <<<"$board" | cut -c1-160)"
  # An inbox line's candidates for a dup: the rows closest to it by the writer's own twin scoring.
  local closest="" k
  for k in "${!froms[@]}"; do
    [ "${froms[k]}" != outbox ] || continue
    closest+="$(similar_rows "$((k + 1))" "${froms[k]}" "${texts[k]}")" || { proof_why "notes ptask similar failed"; return 1; }
    closest+=$'\n'
  done
  closest="$(sed '/^$/d' <<<"$closest" | cut -c1-200)"
  epics="$(epics_open "$board")"
  # The system lists of the projects a line can go to: its own, or every one for an outbox line.
  local -a sysp=()
  mapfile -t sysp < <(jq -r --argjson src "$srcs" --argjson wide "$wide" \
    'if $wide then [.projects[].project] else $src - ["outbox"] end | unique[]' <<<"$board")
  systems="$(systems_of "${sysp[@]}")"
  # The two paragraphs rules/session.md adds: one when a line is a session's, one when it proposes an epic.
  local session_line="" proposal_line="" t
  for t in "${texts[@]}"; do
    is_session "$t" && session_line=1
    is_proposal "$t" && proposal_line=1
  done
  ask "$ROUTE_PROMPT" "${#raws[@]}" route || return
  answered route || return 1
  out="$OUT"
  local n action id of dest lane plan why how epic rows cands r from raw text src ctx k near go own_plan
  local -a cv
  local -a args rowv asv
  # The row each filed line wrote (id, project, lane), by n, for a later line that repeats it, and
  # the project of every line filed or joined, by n, for an outbox line left beside it (or held: its why).
  local -A line_id=() line_dest=() left_why=() line_held=()
  # leave <why>: a line passed over. An outbox one is recorded after the loop, when every line
  # beside it is filed, with their projects (see pass).
  leave() { if [ "$from" = outbox ]; then left_why[$n]="$1"; else left "$from" "$text" "$1"; fi; }
  local filed_board=""
  local own rw
  while IFS=$'\x1f' read -r n action id of dest lane plan why epic own rows cands; do
    [ "$n" -ge 1 ] 2>/dev/null && [ "$n" -le "${#raws[@]}" ] || continue
    raw="${raws[n - 1]}" from="${froms[n - 1]}" text="${texts[n - 1]}"
    [ -n "$raw" ] || continue
    raws[n - 1]=""   # one answer per line
    why="$(clean 100 <<<"$why")"
    how="model: ${why:-no why}"
    dest="$(clean 60 <<<"$dest")"
    own="$(clean 60 <<<"$own")"
    if own_words_win "$from" "$action" "$own" "$dest" "$board"; then
      say "outbox: line $n's own words point to $own, its neighbours to ${dest:-none}: filed on $own"
      dest="$own"
      how="own words: $own; model: ${why:-no why}"
    fi
    src="$from"
    if is_proposal "$text"; then
      apply_proposal "$action" "$id" "$dest" "$rows" "$why" "$how" "$epics" "$board" && line_dest[$n]="$PROPOSAL_DEST"
      continue
    fi
    if rw="$(dup_filed "$n" "$action" "$of" "$id" "$text" "$board" "$dest" "$lane" "$rows")"; then
      IFS=$'\x1f' read -r dest lane rows <<<"$rw"; action=file id='' of=''
    fi
    case "$action" in
      file|dup)
        args=()
        if [ "$action" = dup ] && [ -n "$of" ]; then
          # A repeat of a line above joins the row that line filed. Every filing is done by now (the
          # answers are sorted), so one board read after them holds the row: its project and lane,
          # as for any dup, since the CLI may file on a lane the model did not name (`#agent`).
          id="${line_id[$of]:-}"
          [ -n "$id" ] || { [ -z "${line_held[$of]:-}" ] || HELD=$((HELD + 1)); leave "${line_held[$of]:-dup of line $of, which filed no row}"; continue; }
          if [ "$DRY" = 1 ]; then
            dest="${line_dest[$of]}"; args=(--dup "$id")
          else
            [ -n "$filed_board" ] || filed_board="$(notes board --json 2>/dev/null | managed_board)" || filed_board='{"rows": []}'
            dest="$(jq -r --arg id "$id" 'first(.rows[] | select(.id == $id) | .project) // ""' <<<"$filed_board")"
            args=(--dup "$id" --lane "$(jq -r --arg id "$id" 'first(.rows[] | select(.id == $id) | .lane) // "human"' <<<"$filed_board")")
          fi
        elif [ "$action" = dup ]; then
          id="$(clean 40 <<<"$id")"
          [ -n "$id" ] || { leave "dup of no row"; continue; }
          # A dup's project and lane are the open row's, never the model's word for them.
          dest="$(jq -r --arg id "$id" 'first(.rows[] | select(.id == $id) | .project) // ""' <<<"$board")"
          args=(--dup "$id" --lane "$(jq -r --arg id "$id" 'first(.rows[] | select(.id == $id) | .lane) // "human"' <<<"$board")")
        else
          IFS=$'\x1e' read -r -a rowv <<<"$rows"
          asv=()
          # The person's own #plan and #go are theirs, not the model's to drop: #plan plans the row
          # first, and #go lets a requested row's plan run with no review (agentctl-inbox-plan).
          # Every row filed here is requested, so the rule is: a row's #plan holds it for review
          # only when the person typed #plan and no #go; any other #plan gets #go beside it.
          own_plan=''; [[ " ${text,,} " == *" #plan "* ]] && own_plan=1 plan=1
          go=1; [ -n "$own_plan" ] && [[ " ${text,,} " != *" #go "* ]] && go=''
          for r in "${rowv[@]}"; do
            r="$(row_checked "$(clean 150 <<<"$r")" "${dest:-$from}" "$epics" "$text" "$board" "${#rowv[@]}")"
            if [ -n "$plan" ] && [ "${#asv[@]}" = 0 ] && [[ " $r " != *" #plan "* ]]; then r="$r #plan"; fi
            if [ -n "$go" ] && [[ " $r " == *" #plan "* && " $r " != *" #go "* ]]; then r="$r #go"; fi
            [ -n "$r" ] && asv+=("$r")
          done
          [ "${#asv[@]}" -gt 0 ] || { leave "no row"; continue; }
          [ "$lane" = agent ] && args+=(--lane agent)
          # A routed line is a want: the writer stamps it, so no row text here carries #requested.
          # A session's follow-up is no one's want, so it carries no channel and the row no stamp.
          is_session "$text" || args+=(--want "$(want_channel "$from")")
        fi
        if [ "$from" = outbox ]; then
          [ -n "$dest" ] || { leave "no project"; continue; }
          move_out "$dest" "$raw" "$text" "$how" || continue
          raw="$MOVED_RAW"
          src="$dest"
        elif [ -n "$dest" ] && [ "$dest" != "$from" ]; then
          args+=(--project "$dest")
        fi
        [ "$action" = file ] || { asv=(); epic=''; }
        file_routed "$src" "$raw" "$text" "${dest:-$from}" "$epic" "${#asv[@]}" "${asv[@]}" "${args[@]}" --why "$how" \
          || { [ $? = 2 ] && line_dest[$n]="${dest:-$from}" && line_held[$n]="$HELD_WHY"; continue; }
        if [ "$action" = file ]; then
          [ "$DRY" = 1 ] && FILED_ID="<the row of line $n>"
          line_id[$n]="$FILED_ID"
        fi
        line_dest[$n]="${dest:-$from}"
        ;;
      improvement)
        keep_improvement "$from" "$raw" "$text" "$dest" "$how" "$board" && line_dest[$n]="${dest:-$from}" || continue ;;
      ask)
        [ "$from" = outbox ] && ! is_session "$text" || { left "$from" "$text" "${why:-skipped}"; continue; }
        # Only projects on the board, at most three, in the model's order.
        cv=()
        IFS=, read -r -a rowv <<<"$cands"
        for r in "${rowv[@]}"; do
          r="$(clean 60 <<<"$r")"
          [ "${#cv[@]}" -lt 3 ] && [ -n "$r" ] && [[ " ${cv[*]} " != *" $r "* ]] || continue
          jq -e --arg p "$r" 'any(.projects[]; .project == $p)' <<<"$board" >/dev/null && cv+=("$r")
        done
        # What the person wrote around it, so the answer can be given from the card alone.
        ask_project "$text" "$why" "$(clean 600 <<<"$(ask_context "$n" "$text")")" "${cv[@]}"
        ;;
      skip)
        # A session's follow-up that asks for no work leaves, with the reason; anyone else's stays.
        if is_session "$text"; then drop_session "$from" "$raw" "$text" "$how" || continue
        else leave "${why:-skipped}"; fi
        ;;
      *) leave "${why:-skipped}" ;;
    esac
  # A repeat of a line above (field 4, line) sorts after every other answer, so the row it joins is filed first.
  done < <(sed -n '/^INBOX-TRIAGE-START$/,/^INBOX-TRIAGE-END$/p' <<<"$out" | sed '1d;$d' | jq -rR "$ANSWER_JQ" | LC_ALL=C sort -s -t $'\x1f' -k4,4n)
  # A left outbox line names the projects of the nearest outbox lines filed above and below it.
  # One asked again keeps what its first sweep named, since its neighbours then were the person's.
  local m up down
  for n in "${!left_why[@]}"; do
    near="${nears[n - 1]}"
    if [ -z "$near" ]; then
      up="" down=""
      for ((m = n - 1; m >= 1; m--)); do [ "${froms[m - 1]}" = outbox ] && [ -n "${line_dest[$m]:-}" ] && { up="${line_dest[$m]}"; break; }; done
      for ((m = n + 1; m <= ${#froms[@]}; m++)); do [ "${froms[m - 1]}" = outbox ] && [ -n "${line_dest[$m]:-}" ] && { down="${line_dest[$m]}"; break; }; done
      near="$up"; [ -n "$down" ] && [ "$down" != "$up" ] && near="${near:+$near,}$down"
    fi
    left outbox "${texts[n - 1]}" "${left_why[$n]}" "$near"
  done
  # A line with no answer is not recorded: the next sweep asks again.
  for raw in "${raws[@]}"; do [ -n "$raw" ] && KEPT=$((KEPT + 1)); done
  return 0
}
