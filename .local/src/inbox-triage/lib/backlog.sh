#!/usr/bin/env bash
# agentctl-inbox-triage lib: the --backlog pass: batches, rows, the answers kept, the report.
# Functions only, sourced by .local/bin/agentctl-inbox-triage, which owns the globals they read and the
# passes that call them. No top-level side effect, so the sourcing order does not matter.

# pt <project> <lane> <ptask args...>: one ptask write on a lane, or its echo under --dry-run.
pt() {
  local p="$1" lane="$2"; shift 2
  local -a on=()
  [ "$lane" = agent ] && on=(--agent)
  if [ "$DRY" = 1 ]; then printf 'would run: notes ptask'; printf ' %q' "$p" "${on[@]}" "$@"; echo; return 0; fi
  notes ptask "$p" "${on[@]}" "$@" >/dev/null || { say "$p ($lane): refused: $*"; proof_why "$p ($lane): ptask refused an edit"; FAILED=$((FAILED + 1)); return 1; }
}

# backlog_cache <project>: the answers a plain --backlog --dry-run got, one `{lane, raw, action, id,
# project, row, why, epic, priority}` per line, as link_cache is for --link: the next run replays each whose
# row is still byte for byte the same, so the apply writes what the dry run printed (and a person
# checked). A dry run asks the model about the rest; an apply leaves them as they are, since no one
# reviewed an answer for them. The apply removes the file after.
backlog_cache() { printf '%s/inbox-triage/backlog-%s.jsonl' "$STATE" "$1"; }

# backlog <project> <lane> <board json> <project names> <shared repos> [kept]: one lane's open rows, the
# cached answers in <kept> replayed first, the rest in batches (or left, see answers_left).
backlog() {
  local p="$1" lane="$2" board="$3" names="$4" shared_repos="$5" kept="${6:-}" rows ids mine total off=0 size r rc=0 epics
  local raw own state kids action id dest row why epic prio
  epics="$(epics_open "$board")"
  # Each row with its child rows (the indented open rows under it on the sheet), which the
  # model sees as context and which go wherever the row goes.
  # shellcheck disable=SC2016 # jq source, not shell
  rows="$(jq -c --arg p "$p" --arg l "$lane" '[.rows[] | select(.project == $p and .lane == $l and .state != "done")] | sort_by(.line) as $all
    | [$all | to_entries[] | select(.value.id != null and (.value.state == "open" or .value.state == "doing")) | .key as $k
       | .value + {kids: ($all[$k + 1:] | (map(.raw | test("^\\s") | not) | index(true)) as $stop
                         | (if $stop == null then . else .[:$stop] end) | map(.text))}]
    | sort_by(.text | ascii_downcase)' <<<"$board")"
  ids="$(jq -r '.[].id' <<<"$rows")"   # a dup names one of these
  if [ -n "$kept" ]; then
    # shellcheck disable=SC2016 # jq source, not shell
    while IFS=$'\x1f' read -r raw own state kids action id dest row why epic prio; do
      backlog_row "$p" "$lane" "$raw" "$own" "$state" "$kids" "$epics" "$ids" "$action" "$id" "$dest" "$row" "$why" "$epic" "$prio"
    done < <(jq -r --arg l "$lane" --slurpfile live <(printf '%s\n' "$rows") '(($live[0] // []) | INDEX(.raw)) as $by
      | select(.lane == $l) | $by[.raw] as $r | select($r)
      | [.raw, $r.id, $r.state, ($r.kids | length | tostring), .action, .id, .project, .row, .why, .epic, (.priority // "")] | join("\u001f")' <<<"$kept")
  fi
  # shellcheck disable=SC2016 # jq source, not shell
  mine="$(jq -c --arg l "$lane" --slurpfile have <(printf '%s\n' "$kept") \
    '($have | map(select(.lane == $l) | .raw) | INDEX(.)) as $h | map(select($h[.raw] | not))' <<<"$rows")"
  total="$(jq length <<<"$mine")"
  answers_left "$(backlog_cache "$p")" "$p" "$lane" "$total" && { KEPT=$((KEPT + total)); return 0; }
  # Each call carries budget_batch rows; one stopped at the cap asks the same rows again at the
  # halved size, and a single row that caps alone is passed over.
  while [ "$off" -lt "$total" ]; do
    size="$(budget_batch "$NAME" "$INBOX_TRIAGE_MAX")"
    backlog_batch "$p" "$lane" "$(jq -c --argjson o "$off" --argjson m "$size" '.[$o:$o + $m]' <<<"$mine")" "$names" "$shared_repos" "$epics"; r=$?
    [ "$r" = "$CALLS_RC_CAPPED" ] && [ "$size" -gt 1 ] && continue
    [ "$r" = "$EX_BUDGET" ] && break
    [ "$r" = 0 ] || rc=1
    off=$((off + size))
  done
  return "$rc"
}

# backlog_batch <project> <lane> <batch json> <names> <shared repos> <epics>: one call
# over the batch, each answer applied by backlog_row; a --dry-run keeps the answers in backlog_cache.
backlog_batch() {
  local p="$1" lane="$2" batch="$3" names="$4" shared_repos="$5" epics="$6" listing out cache
  local types="$TYPES" project_systems project_epics
  local -a raws ids states kids
  mapfile -d '' -t raws < <(jq -j '.[] | .raw, "\u0000"' <<<"$batch")
  mapfile -t ids < <(jq -r '.[] | .id' <<<"$batch")
  mapfile -t states < <(jq -r '.[] | .state' <<<"$batch")
  mapfile -t kids < <(jq -r '.[] | .kids | length' <<<"$batch")
  # A row's own priority follows its text (none shown: untriaged), so a raise can be judged against it.
  listing="$(jq -r 'to_entries[] | "\(.key + 1). [\(.value.id)]\(if .value.state == "doing" then " (doing)" else "" end)\(if .value.untriaged or .value.priority == null then "" else " (#" + .value.priority + ")" end) \(.value.text)", (.value.kids[] | "   - " + .)' <<<"$batch" | cut -c1-400)"
  project_systems="$(systems_of "$p")"; project_epics="$(epics_of "$p" "$epics")"
  ask "$BACKLOG_PROMPT" "${#raws[@]}" "$p ($lane)" "$INBOX_BACKLOG_CMD" sized || return
  answered "$p ($lane)" || return 1
  out="$OUT" cache="$(backlog_cache "$p")"
  local n action id dest row why epic prio all
  local -a seen=()
  all="$(printf '%s\n' "${ids[@]}")"   # a dup names another row of this batch
  while IFS=$'\x1f' read -r n action id dest row why epic prio; do
    [ "$n" -ge 1 ] 2>/dev/null && [ "$n" -le "${#raws[@]}" ] || continue
    [ -z "${seen[n]:-}" ] || continue   # one answer per row
    seen[n]=1
    backlog_row "$p" "$lane" "${raws[n - 1]}" "${ids[n - 1]}" "${states[n - 1]}" "${kids[n - 1]}" "$epics" "$all" "$action" "$id" "$dest" "$row" "$why" "$epic" "$prio"
    # The verdict as printed, after backlog_row's guards, so the replay writes what the dry run showed.
    [ "$DRY" = 1 ] && jq -cn --arg l "$lane" --arg r "${raws[n - 1]}" --arg a "$VERDICT" --arg i "$id" --arg d "$VDEST" \
      --arg w "$row" --arg y "$why" --arg e "$epic" --arg pr "$VPRIO" '{lane: $l, raw: $r, action: $a, id: $i, project: $d, row: $w, why: $y, epic: $e, priority: $pr}' >>"$cache"
  done < <(sed -n '/^INBOX-TRIAGE-START$/,/^INBOX-TRIAGE-END$/p' <<<"$out" | sed '1d;$d' | jq -rR "$BACKLOG_JQ")
  for ((n = 1; n <= ${#raws[@]}; n++)); do [ -n "${seen[n]:-}" ] || KEPT=$((KEPT + 1)); done
  return 0
}

# row_priority <raw>: the row's own priority tag (urgent, high, normal, low), or empty when it has none.
row_priority() { [[ " $1 " =~ [[:space:]]#(urgent|high|normal|low)[[:space:]] ]] && echo "${BASH_REMATCH[1]}"; return 0; }

# prio_rank <priority>: the rubric's order, an untagged or unknown priority lowest.
prio_rank() { case "$1" in urgent) echo 4 ;; high) echo 3 ;; normal) echo 2 ;; low) echo 1 ;; *) echo 0 ;; esac; }

# improve_words <raw>: a backlog row's words, no checkbox, tags or marker.
improve_words() { sed -E 's/^[[:space:]]*- \[.\] //; s/[[:space:]]*<!--.*-->[[:space:]]*$//; s/(^|[[:space:]])#[A-Za-z][^[:space:]]*//g; s/^[[:space:]]+//' <<<"$1"; }

# improve_ok <project> <raw> [<was>]: whether a row's words may go to improvements.md, asked of
# `notes improve --check` (writes nothing) before backlog_row drops the row. <was> is the row's
# `was:` session line (ROW_WAS), whose #from/ a verify pass's gap is known by (ar-6520). Exit 3 is
# board work (health work or a verify gap), which stays on the board: no failure, the row is kept.
improve_ok() {
  local p="$1" words rc=0
  words="$(improve_words "$2")"
  [ -n "$words" ] || return 1
  notes improve "$p" --check --line="$2 ${3-}" -- "$words" >/dev/null 2>&1 || rc=$?
  case "$rc" in
    0) return 0 ;;
    3) say "$p: board work, not an improvement, kept: $2" ;;
    *) say "$p: not kept as an improvement (an old notes? notes-bootstrap --build-only): $2"
       [ "$DRY" = 1 ] || { proof_why "notes improve --check failed"; FAILED=$((FAILED + 1)); } ;;
  esac
  return 1
}

# improve_row <project> <raw> <why>: the words of a row backlog_row has just dropped, kept in the
# project's improvements.md by `notes improve`, the one writer, which never touches ideas.md. It runs
# after the drop, so a drop ptask refuses (a parent with open #of/ children, ar-5182) copies nothing.
improve_row() {
  local p="$1" words
  words="$(improve_words "$2")"
  if [ "$DRY" = 1 ]; then printf 'would run: notes improve'; printf ' %q' "$p" --why "$3" -- "$words"; echo; return 0; fi
  notes improve "$p" --why "$3" -- "$words" >/dev/null || {
    say "$p: dropped as an improvement but not written to improvements.md: $2"
    proof_why "notes improve failed after the drop"; FAILED=$((FAILED + 1)); return 1
  }
}

# sibling_rows <a> <b>: whether open rows <a> and <b> were filed from two differently worded lines
# of one #from/ item (ROW_WAS), a plan phase's passes, which are never each other's dup (ar-5824).
sibling_rows() {
  local a="${ROW_WAS[$1]-}" b="${ROW_WAS[$2]-}"
  [ -n "$a" ] && [ -n "$b" ] && [ "$(from_item "$a")" = "$(from_item "$b")" ] \
    && [ "$(untagged "${a,,}")" != "$(untagged "${b,,}")" ]
}

# backlog_row <project> <lane> <raw> <own id> <state> <child count> <epics> <lane ids>
#   <action> <id> <project> <row> <why> <epic> <priority>: one backlog answer applied through ptask.
# A row in progress is only kept, rewritten or raised, a heading over child rows is never closed,
# and a dup names another of <ids> (a live answer: its batch's; a replay: the board's open rows).
# VERDICT, VDEST and VPRIO say what it wrote, or under --dry-run would write: keep when a guard or
# ptask said no.
backlog_row() {
  local p="$1" lane="$2" raw="$3" own="$4" state="$5" nkids="$6" epics="$7" all="$8"
  local action="$9" id="${10}" dest="${11}" row="${12}" why="${13}" epic="${14}" prio="${15:-}" eid
  VERDICT=keep VDEST="" VPRIO=""
  dest="$(clean 60 <<<"$dest")"
  [ "$dest" = "$p" ] && dest=""
  if [ "$state" = doing ]; then
    dest=""
    [ "$action" = rewrite ] || [ "$action" = raise ] || action=keep
  fi
  # a heading over child rows is never closed: its children would sit under a ticked row
  [ "$nkids" -gt 0 ] && [[ $action =~ ^(drop|dup|done|improvement)$ ]] && action=keep
  # a row an open row waits on (#after/<id>, WAITERS) is never dropped, closed done (a drop --why here)
  # or moved to improvements.md: that gate reads dropped and never clears, and queue-starved pages on it
  # (ar-3172: the 2026-11-24 pass left 12). A dup still applies: the gate follows the fold.
  if [ -n "$own" ] && [ -n "${WAITERS[$own]-}" ] && [[ $action =~ ^(drop|done|improvement)$ ]]; then
    say "$p ($lane): $own kept: ${WAITERS[$own]} wait on it (#after/$own)"
    action=keep
  fi
  case "$action" in
    rewrite)
      # The parent the rewrite names (an open epic it kept, else a new one it proposed) goes on with
      # `tag` after the edit and any move (reparent_args): edit refuses an #of/ naming another parent.
      local of cur tags=()
      row="$(epic_checked "$(clean 150 <<<"$row")" "${dest:-$p}" "$epics")"
      of="$(parent_word "$row")" row="$(no_parent "$row")"
      if [ -n "$row" ] && [ -n "$epic" ] && eid="$(epic_new "${dest:-$p}" "$(clean 150 <<<"$epic")")"; then
        # the board read before the epic was filed lacks it, and reparent_args checks against it
        [ -n "$of" ] || { of="$eid"; epics+=$'\n'"$eid"$'\t'"${dest:-$p}"$'\t'"$(untagged "$epic")"; }
      fi
      if [ -n "$row" ] && pt "$p" "$lane" --exact edit --was --text "$row" -- "$raw"; then
        REWROTE=$((REWROTE + 1)) VERDICT=rewrite
        # the row's line changed, so the move names it by its id
        [ -n "$dest" ] && pt "$p" "$lane" move --project "$dest" "$own" && MOVED=$((MOVED + 1)) VDEST="$dest"
        # A move drops a parent that names no row in the new project, so a moved row has none.
        cur="$(parent_word "$raw")"; [ -n "$VDEST" ] && cur=""
        if [ -n "$of" ] && [ -n "$own" ] && { [ -z "$dest" ] || [ -n "$VDEST" ]; } &&
          mapfile -t tags < <(reparent_args "${VDEST:-$p}" "$cur" "$of" "$epics") && [ "${#tags[@]}" -gt 0 ]; then
          pt "${VDEST:-$p}" "$lane" tag "${tags[@]}" "$own"
        fi
      else
        KEPT=$((KEPT + 1))
      fi
      ;;
    dup)
      id="$(clean 40 <<<"$id")"
      if [ -n "$own" ] && [ -n "$id" ] && sibling_rows "$own" "$id"; then
        say "$p ($lane): $own kept: $id is a sibling from $(from_item "${ROW_WAS[$own]}"), not its twin"
        KEPT=$((KEPT + 1))
      elif [ -n "$id" ] && [ "$id" != "$own" ] && grep -qxF -- "$id" <<<"$all" &&
        pt "$p" "$lane" --exact drop --dup "$id" -- "$raw"; then
        DROPPED=$((DROPPED + 1)) VERDICT=dup
      else
        KEPT=$((KEPT + 1))
      fi
      ;;
    drop)
      why="$(clean 100 <<<"$why")"
      if [ -n "$why" ] && pt "$p" "$lane" --exact drop --why "triage: $why" -- "$raw"; then
        DROPPED=$((DROPPED + 1)) VERDICT=drop
      else
        KEPT=$((KEPT + 1))
      fi
      ;;
    done)
      # The row says it is done, but names nothing checkable, so it closes undelivered with the reason.
      why="$(clean 100 <<<"$why")"
      if [ -n "$why" ] && pt "$p" "$lane" --exact drop --why "triage: done: $why" -- "$raw"; then
        CLOSED_DONE=$((CLOSED_DONE + 1)) VERDICT=done
      else
        KEPT=$((KEPT + 1))
      fi
      ;;
    raise)
      # Only up, by the rubric's order; `ptask tag` replaces the row's own priority.
      prio="$(clean 10 <<<"$prio")"
      if [ "$(prio_rank "$prio")" -gt "$(prio_rank "$(row_priority "$raw")")" ] && [ "$prio" != low ] &&
        pt "$p" "$lane" tag --add "$prio" "$own"; then
        RAISED=$((RAISED + 1)) VERDICT=raise VPRIO="$prio"
      else
        KEPT=$((KEPT + 1))
      fi
      ;;
    improvement)
      # The human's own board and a row they asked for are theirs: never an improvement.
      why="$(clean 100 <<<"$why")"
      if [ "$lane" = agent ] && [ -n "$why" ] && ! [[ " $raw " =~ [[:space:]]#requested[[:space:]] ]] &&
        improve_ok "$p" "$raw" "${own:+${ROW_WAS[$own]-}}" &&
        pt "$p" "$lane" --exact drop --why "triage: improvement: kept in improvements.md" -- "$raw"; then
        # A write that fails after the drop reopens the row, so its words stay on the board.
        if improve_row "$p" "$raw" "$why"; then
          IMPROVED=$((IMPROVED + 1)) VERDICT=improvement
        elif [ -n "$own" ] && pt "$p" "$lane" reopen --why "triage: the improvements.md write failed" "$own"; then
          KEPT=$((KEPT + 1))
        else
          say "$p: dropped, not in improvements.md and not reopened: $raw"
          DROPPED=$((DROPPED + 1)) VERDICT=drop
        fi
      else
        KEPT=$((KEPT + 1))
      fi
      ;;
    *)
      if [ -n "$dest" ] && pt "$p" "$lane" --exact move --project "$dest" -- "$raw"; then
        MOVED=$((MOVED + 1)) VDEST="$dest"
      else
        KEPT=$((KEPT + 1))
      fi
      ;;
  esac
}

# answers_kept <cache> <project>: the cached --dry-run answers (one JSON object a line) whose row,
# by lane and raw, is still among the rows on stdin (a JSON array; those of <project> count), one
# a line. A line cut short (a run killed mid-write) is dropped alone, never the whole cache. A dry
# run rewrites the cache to those, and appends its new answers after. The rows go in on stdin and
# the answers as a file: either can pass the 128 KB an argument holds.
answers_kept() {
  local cache="$1" p="$2" kept=''
  mkdir -p "$(dirname "$cache")"
  # shellcheck disable=SC2016 # jq source, not shell
  [ -s "$cache" ] && kept="$(jq -c --arg p "$p" --rawfile c "$cache" '(map(select(.project == $p) | "\(.lane)\u0000\(.raw)") | INDEX(.)) as $live
    | $c | split("\n")[] | fromjson? | select($live["\(.lane)\u0000\(.raw)"])')"
  [ "$DRY" = 1 ] && printf '%s' "${kept:+$kept$'\n'}" >"$cache"
  printf '%s' "$kept"
}

# answers_left <cache> <project> <lane> <rows>: an apply after a dry run writes only the answers
# that run kept, so the <rows> new or changed since are left for the next dry run, not asked
# afresh with no one to review them. True when it left any.
answers_left() {
  [ "$DRY" = 0 ] && [ "$4" -gt 0 ] && [ -s "$1" ] || return 1
  say "$2 ($3): $4 rows new or changed since the dry run left as they are; a dry run asks about them"
}

# answers_done <project> <cache> <refused before>: a dry run names its cache; an apply removes it,
# unless a write was refused since, so the retry writes the same verdicts rather than new ones.
answers_done() {
  if [ "$DRY" = 1 ]; then
    say "$1: answers kept in $2; the apply writes them, and deleting the file asks afresh"
  elif [ "$FAILED" -eq "$3" ]; then
    rm -f -- "$2"
  fi
}

# backlog_report: the answers every board's plain --backlog --dry-run kept (backlog_cache), by
# verdict, each row's id, text and why, then the agent rows open past 30 days, for a person to
# confirm a bucket before the apply writes it. No model call and no write. The counts add up to the
# open rows read (judged plus not yet judged); an answer whose row changed since counts as not yet
# judged, since the apply leaves that row too. The board goes to jq as a file: it passes 128 KB.
backlog_report() {
  local board caches=() f p
  read_board || return 1
  board="$(backlog_board <<<"$BOARD")"
  while IFS= read -r p; do
    [ -z "$ONLY" ] || [ "$p" = "$ONLY" ] || continue
    f="$(backlog_cache "$p")"
    [ -s "$f" ] && caches+=("$f")
  done < <(jq -r '[.rows[].project | select(. != null)] | unique[]' <<<"$board")
  # shellcheck disable=SC2016 # jq source, not shell
  jq -rn --slurpfile b <(printf '%s' "$board") --arg cut "$(date -d '30 days ago' +%F)" --arg today "$(date +%F)" --arg only "$ONLY" '
    def cell: tostring | gsub("[|\n]"; "/");
    def bucket: .a.action as $x
      | if $x == "keep" and (.a.project // "") != "" then "move"
        elif $x == "drop" then "not a task" else $x end;
    def why: if .a.action == "dup" then "dup of \(.a.id)"
      elif .a.action == "raise" then "#\(.a.priority): \(.a.why)"
      elif .a.action == "rewrite" then "-> \(.a.row)\(if (.a.project // "") != "" then " (to \(.a.project))" else "" end)"
      elif bucket == "move" then "to \(.a.project)"
      else .a.why // "" end;
    [$b[0].rows[] | select(.id != null and (.lane == "human" or .lane == "agent") and (.state == "open" or .state == "doing") and ($only == "" or .project == $only))] as $live
    | ($live | INDEX("\(.lane)\u0000\(.raw)")) as $by
    | [inputs | select(type == "object") | . as $a | $by["\(.lane)\u0000\(.raw)"] | select(.) | . + {a: $a}]
    | unique_by(.id) as $judged
    | ($judged | INDEX(.id)) as $verdict
    | ["raise", "improvement", "done", "not a task", "dup", "rewrite", "move", "keep"] as $order
    | ($live | map(select(.lane == "agent" and (.since // .filed // "9999") < $cut)) | sort_by(.since // .filed)) as $old
    | (($live | length) - ($judged | length)) as $left
    | "# Backlog audit, \($today)",
      "",
      "Open rows read: \($live | length) (agent \($live | map(select(.lane == "agent")) | length), human \($live | map(select(.lane == "human")) | length)) on \($live | map(.project) | unique | length) projects. Judged: \($judged | length). Not judged yet: \($left).",
      "",
      "| verdict | rows |", "|---|---|",
      ($order[] as $o | "| \($o) | \($judged | map(select(bucket == $o)) | length) |"),
      "| not judged yet | \($left) |",
      ($order[] as $o | ($judged | map(select(bucket == $o)) | sort_by(.project, .id)) as $rs | select($rs | length > 0)
        | "", "## \($o) (\($rs | length))", "", "| project | id | lane | row | why |", "|---|---|---|---|---|",
          ($rs[] | "| \(.project) | \(.id) | \(.lane) | \(.text | cell) | \(why | cell) |")),
      "", "## Agent rows open since before \($cut) (\($old | length))", "",
      "| project | id | since | row | verdict |", "|---|---|---|---|---|",
      ($old[] | "| \(.project) | \(.id) | \(.since // .filed) | \(.text | cell) | \($verdict[.id] | if . then bucket else "not judged yet" end) |")
  ' "${caches[@]}" </dev/null
}

# The --backlog pass: every project's two boards, the most open rows first.
backlog_pass() {
  local board names shared_repos rc=0 p lane cache kept failed
  read_board || return 1
  board="$(backlog_board <<<"$BOARD")"
  names="$(jq -r '[.projects[].project] | unique | join(", ")' <<<"$board")"
  shared_repos="$(shared_repos)"
  TYPES="$(row_types)" || return 1   # once a pass, read by every backlog_batch
  # Each row id an open row of any project waits on with #after/<id>, and those rows: backlog_row keeps it.
  # A doing row's gate is spent, so only open rows count; tags_cased keeps the id as the row writes it.
  local w g
  while read -r w g; do WAITERS[$g]+="${WAITERS[$g]:+ }$w"; done < <(jq -r '.rows[]? | select(.state == "open" and .id != null)
    | .id as $w | (.tags_cased // .tags // [])[] | select(startswith("after/") and length > 6) | "\($w) \(.[6:])"' <<<"$BOARD")
  # Each row's session line, for a dup between two lines of one item (sibling_rows).
  while IFS=$'\x1f' read -r w g; do ROW_WAS[$w]="$g"; done < <(jq -r '.rows[]? | select(.id != null and .state != "done")
    | [.id, first((.details // [])[] | select(startswith("was: ") and test("(^| )#from/"; "i")) | .[5:])] | join("\u001f")' <<<"$BOARD")
  while IFS= read -r p; do
    [ -n "$ONLY" ] && [ "$p" != "$ONLY" ] && continue
    agentctl report --name "$NAME" "item=$p" >/dev/null 2>&1 || true
    cache="$(backlog_cache "$p")" failed="$FAILED"
    kept="$(jq -c '[.rows[] | select(.id != null and (.state == "open" or .state == "doing"))]' <<<"$board" | answers_kept "$cache" "$p")"
    for lane in human agent; do
      backlog "$p" "$lane" "$board" "$names" "$shared_repos" "$kept" || rc=1
      [ "$BUDGET_STOP" = 0 ] || break 2
    done
    answers_done "$p" "$cache" "$failed"
  done < <(jq -r '[.rows[] | select(.project != null and (.lane == "human" or .lane == "agent") and .state != "done")]
    | group_by(.project) | sort_by(-length) | .[][0].project' <<<"$board")
  [ "$rc" = 0 ] && [ "$BUDGET_STOP" = 1 ] && rc="$EX_BUDGET"
  return "$rc"
}

# The rows board automation may touch: none of a profile with `automation = false`.
managed_board() { jq -c '.rows |= map(select(.automation != false)) | .projects |= map(select(.automation != false))
  | if .later then .later |= map(select(.automation != false)) else . end'; }

# The rows the plain --backlog pass and its --report read: managed_board less each row fleet-bench
# keys by its prefix (BOARD_KEY_ERE). A rewrite loses the prefix fleet-bench refreshes and closes
# it by, and its next pass writes the row's text back anyway, so such a row is never asked about,
# a cached answer for one is never replayed or reported, and no row can be called its dup.
backlog_board() { managed_board | jq -c --arg keys "$BOARD_KEY_ERE" '.rows |= map(select((.text // "") | test($keys) | not))'; }

# lane_batches <batch fn> <rows json>: each project and lane's rows, the most first, go to
# `<batch fn> <project> <lane> <batch json>` in batches budget_batch sizes; a capped call is retried
# smaller and a budget stop ends the pass. rc 1 when a batch failed, EX_BUDGET on a budget stop.
lane_batches() {
  local fn="$1" rows="$2" p lane total off size r rc=0
  while IFS=$'\t' read -r p lane; do
    [ -n "$p" ] || continue
    local mine; mine="$(jq -c --arg p "$p" --arg l "$lane" '[.[] | select(.project == $p and .lane == $l)] | sort_by(.line)' <<<"$rows")"
    total="$(jq length <<<"$mine")"; off=0
    agentctl report --name "$NAME" "item=$p" >/dev/null 2>&1 || true
    while [ "$off" -lt "$total" ]; do
      size="$(budget_batch "$NAME" "$INBOX_TRIAGE_MAX")"
      "$fn" "$p" "$lane" "$(jq -c --argjson o "$off" --argjson m "$size" '.[$o:$o + $m]' <<<"$mine")"; r=$?
      [ "$r" = "$CALLS_RC_CAPPED" ] && [ "$size" -gt 1 ] && continue
      [ "$r" = "$EX_BUDGET" ] && break 2
      [ "$r" = 0 ] || rc=1
      off=$((off + size))
    done
  done < <(jq -r 'group_by([.project, .lane]) | sort_by(-length) | .[] | [.[0].project, .[0].lane] | @tsv' <<<"$rows")
  [ "$rc" = 0 ] && [ "$BUDGET_STOP" = 1 ] && rc="$EX_BUDGET"
  return "$rc"
}
