#!/usr/bin/env bash
# agentctl-inbox-triage lib: filing a routed line: the duplicate checks and route.
# Functions only, sourced by .local/bin/agentctl-inbox-triage, which owns the globals they read and the
# passes that call them. No top-level side effect, so the sourcing order does not matter.

# file_routed <src> <raw> <text> <project> <epic> <n> <row>... <args>...: file_line for one routed
# line, its n rows (`--as`) under <epic> when it names one. A new epic goes on its sheet before its
# rows and is dropped again when the board refuses them, so no epic is left with none.
# Exit 6 is the evidence gate or the board's own refusal (a pause), told apart by notes' words:
# a line the gate refuses is kept as an improvement, and one the board refuses waits in its inbox,
# LEFT_WHY set (`paused: <board>:` for a pause, which record_seen asks again once the board reopens;
# `the board refused it:` for any other, asked again the next day).
# Returns 0 filed; 2 left, or kept as an improvement (QUEUE.md "Admission"); 3 left in the Inbox by
# the board's door (DOOR_WHY, QUEUE.md "Board contract"); 1 not filed.
file_routed() {
  local src="$1" raw="$2" text="$3" p="$4" epic="$5" k="$6" eid='' made='' idf r rc words; shift 6
  local -a rows=("${@:1:k}") as=(); shift "$k"
  LEFT_WHY=""
  # Only when a row would go under it (a split's rows all carry their own parent).
  if [ -n "$epic" ] && unparented "${rows[@]}"; then
    # In this shell, not `$(...)`, so EPIC_TWIN reaches here.
    idf="$(scratch_mktemp)" || { say "$p: not filed, left in the inbox: no scratch file for its epic's id: $raw"; FAILED=$((FAILED + 1)); return 1; }
    epic_new "$p" "$(clean 150 <<<"$epic")" >"$idf" && { eid="$(<"$idf")"; [ -n "$EPIC_TWIN" ] || made="$eid"; }
    rm -f -- "$idf"
  fi
  for r in "${rows[@]}"; do
    [ -z "$eid" ] || r="$(under_epic "$r" "$eid")"
    as+=(--as "$r")
  done
  file_line "$src" "$raw" "$text" "$@" "${as[@]}"; rc=$?
  [ "$rc" = "$GATE_RC" ] || [ "$rc" = "$DOOR_RC" ] || { [ "$rc" = 0 ]; return; }
  [ -z "$made" ] || notes ptask "$p" drop --why "$([ -n "$DOOR_WHY" ] && echo "the board door" || echo "the board's intake"): its rows were not filed" -- "$made" >/dev/null \
    || say "$p: epic $made has no rows, the board refused them"
  [ "$rc" = "$GATE_RC" ] || return 3
  # The gate's words are gate.rs `GATE_MARK`, pinned by its test. Any other exit 6 is the board's
  # own (a pause) and holds an admitted line in its inbox, never in improvements (ar-6777).
  if [[ "${FILE_GATE_WHY:-}" != *"takes a session's row only as an evidenced fault"* ]]; then
    words="$(tail -n 1 <<<"${FILE_GATE_WHY:-exit 6}" | clean 160)"
    if [[ "${FILE_GATE_WHY:-}" == *"is paused for intake"* ]]; then LEFT_WHY="paused: $p: $words"; else LEFT_WHY="the board refused it: $words"; fi
    say "$p: left in its inbox, $LEFT_WHY: $raw"
    left "$src" "$text" "$LEFT_WHY"; return 2
  fi
  # A line filed as one row meets the gate's health check on the line, as improve does (filing.rs
  # followup_refusal). A line both still refuse (a verify check naming its plan file) has no home: a
  # session's is dropped, since no later sweep asks about it again (ar-10738; `inbox restore` puts it
  # back), unless a shaping session takes it (board-keys.sh shaped), and a person's is left here. A
  # blocker never gets here: blocker_row's rows pass the gate.
  if is_session "$text" && ! shaped "$text" && board_work_line "$p" "$text"; then
    drop_session "$src" "$raw" "$text" "refused: the intake gate takes no row for it, and notes improve refuses it too"
    return 1
  fi
  improve_line "$src" "$raw" "$text" "$p" "intake gate: no evidenced fault, plan phase or ask" && return 2
  return 1
}

# file_instead <dup_filed's 9 args> <how> <from>: the dest, lane, rows and how of a verdict that is
# filed as written instead: a dup of a line this sweep filed (dup_filed), an improvement verdict on
# board work, since `notes improve` refuses what the gate admits (improve.rs board_work reads the
# same admission rows) and a line left on that refusal is skipped by every later sweep, or an
# improvement or skip verdict on a blocker (blocker_of): kept or dropped, its gated row reads the
# outbox gate dead and re-dispatches with the blocker unowned (ar-8824 ran twice in 35 minutes, 2026-12-11).
file_instead() {
  local rw blk
  if rw="$(dup_filed "${@:1:9}")"; then printf '%s\x1f%s\n' "$rw" "${10}"; return 0; fi
  if { [ "$2" = improvement ] || [ "$2" = skip ]; } && blk="$(blocker_of "$5" "$6")"; then
    printf '%s\x1f%s\x1f%s\x1f%s\n' "${7:-${blk%% *}}" agent "$5" "blocks row ${blk#* }, filed as its #after gate; ${10}"
    return 0
  fi
  [ "$2" = improvement ] && is_session "$5" && board_work_line "${7:-${11}}" "$5" || return 1
  # Its leading #agent #from/ tags would hide its row type from own_row, and the filing reads them off the line.
  printf '%s\x1f%s\x1f%s\x1f%s\n' "$7" agent "$(own_row "$(sed -E 's/^(#[^[:space:]]+[[:space:]]+)+//' <<<"$5")")" "board work, not an improvement; ${10}"
}

# blocker_of <text> <board json>: "<project> <id>" of the open row a session returned gated on
# <text>'s item (`agent-queue return <item> --gate outbox/<item>`), or rc 1 when none waits on it.
# The row waits on the item's line marked #why/blocks-work, so an unmarked line is its blocker only
# while no marked line from the item waits in the board's inbox (agent-queue outbox-filed, board.rs
# outbox_regate): a nice-to-have from the same item is never filed as the blocker (ar-9166).
blocker_of() {
  local slug row l
  slug="$(follow_up_of "$1")"
  [ -n "$slug" ] || return 1
  row="$(jq -er --arg g "outbox/$slug" \
    'first(.rows[]? | select(.id != null and .project != null and .state != "done" and any((.tags_cased // .tags // [])[]; ascii_downcase == $g)) | "\(.project) \(.id)")' <<<"$2" 2>/dev/null)" || return 1
  if ! blocker_line "$1"; then
    while IFS= read -r l; do
      ! blocker_line "$l" || [ "$(follow_up_of "$l")" != "$slug" ] || return 1
    done < <(jq -r --arg f "#from/$slug" '.inbox.lines[]?.raw // empty | select(ascii_downcase | contains($f))' <<<"$2" 2>/dev/null)
  fi
  printf '%s\n' "$row"
}

# blocker_line <text>: <text> marks itself the blocker of the row its item was returned on (#why/blocks-work).
blocker_line() { [[ " ${1,,} " =~ [[:space:]]#why/blocks-work[[:space:]] ]]; }

# blocker_row <row> <text> <board>: <row> (row_checked's) as it files when <text> is a blocker
# (blocker_of), past the intake gate: its own urgent or high reason stands (the gate admits it), any
# other reason gives way to `#why/blocks-work` at `#high`, or `#urgent` when the row said so. Any
# other row, or none, as it is.
blocker_row() {
  local r="$1" slug='' lvl='' t pri='#high'
  local -a words out=()
  [ -n "$r" ] && blocker_of "$2" "$3" >/dev/null || { printf '%s\n' "$r"; return 0; }
  [[ " $r " =~ [[:space:]]#why/([a-z0-9-]+) ]] && slug="${BASH_REMATCH[1]}"
  [ -z "$slug" ] || lvl="$(reason_priority "$slug")"
  case "$slug:$lvl" in requested:* | quick-fault:*) ;; *:urgent | *:high) printf '%s\n' "$r"; return 0 ;; esac
  read -r -a words <<<"$r"
  for t in "${words[@]}"; do
    case "${t,,}" in '#urgent') pri='#urgent' ;; '#why/'* | '#high' | '#normal' | '#low') ;; *) out+=("$t") ;; esac
  done
  printf '%s %s #why/blocks-work\n' "${out[*]}" "$pri"
}

# board_work_line <project> <text>: `notes improve` refuses <text> as board work (exit 3: what the
# gate admits, improve.rs board_work), so an improvement verdict on it files it instead.
board_work_line() {
  [ "$1" != outbox ] || return 1
  local rc=0
  notes improve "$1" --check -- "$2" >/dev/null 2>&1 || rc=$?
  [ "$rc" = 3 ]
}

# has_plan_word <words>: they carry the word #plan (never a #plan/<slug> tag).
has_plan_word() { [[ " ${1,,} " =~ [[:space:]]#plan[[:space:]] ]]; }

# leave_for_plan <from> <raw> <text> <project> <lane> <how> [moved]: a line that needs a plan stays in a
# project's `## Inbox` (an outbox line is moved to <project>'s first, unless `moved` says move_out
# already did, MOVED_RAW its words there), recorded `left` with the why
# `plan: lane <lane>[; project <project>]; <how>`. agentctl-inbox-plan reads that record, plans the
# line and files it; record_seen keeps triage from asking it again. A project line whose rows belong
# on another board names that project, and the planner files it there. Returns 1 when it was not left.
leave_for_plan() {
  local from="$1" raw="$2" text="$3" p="${4:-$1}" lane="$5" how="$6" moved="${7:-}" at="$1" t="$3" on=""
  [ "$lane" = agent ] || lane=human
  if [ "$from" = outbox ]; then
    [ "$p" != outbox ] || { leave "no project"; return 1; }
    [ -n "$moved" ] || move_out "$p" "$raw" "$text" "$how" || return 1
    at="$p"
    if [ "$DRY" = 0 ]; then
      # The words the project's Inbox holds now (the move takes its `#p:` word off), the key the planner reads.
      t="$(notes ptask "$p" inbox --json 2>/dev/null | jq -r --arg r "$MOVED_RAW" 'first(.[] | select(.raw == $r) | .text) // empty')"
      [ -n "$t" ] || { say "$p: moved, but not found in its inbox to leave for the planner: $MOVED_RAW"; FAILED=$((FAILED + 1)); return 1; }
    fi
  elif [ "$p" != "$from" ]; then
    on="; project $p"
  fi
  say "$at: left in the inbox for the planner: $t"
  left "$at" "$t" "plan: lane $lane$on; $how"
}

# routed_args: onto route's args for a file line, from route's scope: the lane, and the model's
# brief (goal and check) as detail lines, which the agent board's door asks for.
routed_args() {
  [ "$lane" != agent ] || args+=(--owner agent)
  [ -z "$goal" ] || [ -z "$check" ] || args+=(--detail "goal: $(clean 200 <<<"$goal")" --detail "check: $(clean 200 <<<"$check")")
}

# unfiled <rc>: a line file_routed did not file, from route's scope (n, from, raw, text, dest,
# how): one left (2) keeps its project and why for a repeat of it, and one the board's door left
# in the Inbox (3) is left there for the planner, which writes the brief the row lacks.
unfiled() {
  case $1 in
    2) line_dest[$n]="${dest:-$from}" line_left[$n]="$LEFT_WHY" ;;
    3) leave_for_plan "$from" "$raw" "$text" "$dest" agent "the door: $DOOR_WHY; $how" moved && line_dest[$n]="${dest:-$from}" ;;
  esac
  return 0
}

# own_words_win <from> <action> <own> <dest> <board>: whether an outbox line goes where its own words
# point, read without its neighbours: they point to a project on the board other than <dest>. The
# neighbours decide only a line whose words name none.
own_words_win() {
  [ "$1" = outbox ] && [ "$2" = file ] && [ -n "$3" ] && [ "$3" != "$4" ] \
    && jq -e --arg p "$3" 'any(.projects[]; .project == $p)' <<<"$5" >/dev/null
}

# own_row <text>: a line's own words as its row when they can be one: they lead with a row type and lose
# nothing to the row's length cut (ROW_CHARS), which could halve a gate tag at the end. Any other line gets
# a #plan ahead of them, so route leaves it for the planner, which writes its row.
own_row() {
  local types; types="$(row_types)" || types=none
  [[ "$1" =~ ^(${types// /|})(\([^()]*\))?!?:[[:space:]] ]] && [ "$(clean "$ROW_CHARS" <<<"$1")" = "$(clean 100000 <<<"$1")" ] || printf '#plan '
  printf '%s\n' "$1"
}

# own_link_dup <n> <action> <of> <id> <text> <board> <dest> <lane> <rows> -> "<dest> US <lane> US
# <rows>" when the model called line <n> a dup of an open row its own words link to, which it never
# repeats, so the caller files it as its own row. The row its #of/ names is its parent (ar-5549: ar-5404's
# children were merged into tr-340, tr-414, hc-888). A row its #after/ names must close before the line's
# work starts, so joined to it the work goes when it closes (ar-11238: the follow-up of ucp-4757 was
# merged into ucp-4757, which closed 15 minutes later). A child takes its parent's lane, and so
# does a session's line; a person's line that waits on a row is theirs unless it says #agent. Fails for any other answer.
own_link_dup() {
  local n="$1" action="$2" of="$3" id="$4" text="$5" board="$6" dest="$7" lane="$8" rows="$9" parent link owner='.owner // ""'
  id="$(clean 40 <<<"$id")"
  [ "$action" = dup ] && [ -z "$of" ] && [ -n "$id" ] || return 1
  if [ "$id" = "$(parent_word "$text")" ]; then link="names $id as its own parent: filed under it"
  elif [[ " ${text,,} " == *[[:space:]]"#after/${id,,}"[[:space:]]* ]]; then
    link="waits on $id: filed as its own row"; is_session "$text" || owner='"human"'
  else return 1; fi
  parent="$(jq -c --arg id "$id" 'first(.rows[] | select(.id == $id and .state != "done")) // empty' <<<"$board")"
  [ -n "$parent" ] || return 1
  say "line $n $link, not as its dup"
  [ -n "$dest" ] || dest="$(jq -r '.project // ""' <<<"$parent")"
  [ -n "$lane" ] || { [[ " ${text,,} " == *" #agent "* ]] && lane=agent; } || lane="$(jq -r "$owner" <<<"$parent")"
  [ -n "${rows//$'\x1e'/}" ] || rows="$(own_row "$text")"
  printf '%s\x1f%s\x1f%s\n' "$dest" "$lane" "$rows"
}

# from_item <text>: the item a session's line came from (its #from/<item>), lower-cased, or empty. A systemd unit
# (agent-ask-deliver.service) is no item, as notes-cli `origin_item` reads it: its lines are not one session's.
from_item() {
  local re=' #from/([^[:space:]]+)' word; [[ " $1" =~ $re ]] || return 0
  word="${BASH_REMATCH[1],,}"
  [[ "$word" == *.service ]] || printf '%s\n' "${word%%[^a-z0-9_-]*}"
}

# follow_up_of <text>: from_item, or empty when the line also waits on that item (#outbox/<item>): a plan phase a
# session added --after outbox/<its own item> carries both, and is the row waiting on the follow-up, never the
# follow-up (fleet src/queue/board.rs line_writers, ar-10402).
follow_up_of() {
  local slug; slug="$(from_item "$1")"
  [ -n "$slug" ] && [[ " ${1,,} " != *[[:space:]]"#outbox/$slug"[[:space:]]* ]] && printf '%s\n' "$slug" || :
}

# sibling_dup <n> <action> <of> <id> <text> <board> -> the project to file on (may be empty) when
# the model called line <n> a dup of a sibling: the batch line <of>, or the open row <id> whose own
# lines (the `was:` lines under it) came from the same #from/ item in other words. One session wrote
# both as separate lines (a plan phase split into its passes), so the caller files the line as its
# own row (ar-5824). A `was:` in the same words is the line sent again, a real twin: the dup stands.
# The writer's twin check reads a sibling the same way (notes-cli `sibling`). Reads route's texts and line_dest.
sibling_dup() {
  local n="$1" action="$2" of="$3" id="$4" text="$5" board="$6" item said dest=""
  [ "$action" = dup ] || return 1
  item="$(from_item "$text")" said="$(untagged "${text,,}")"
  [ -n "$item" ] || return 1
  if [ -n "$of" ]; then
    [ "$of" -ge 1 ] 2>/dev/null && [ "$of" -le "${#texts[@]}" ] || return 1
    dest="${line_dest[$of]:-}"
    [ "$(from_item "${texts[of - 1]}")" = "$item" ] && [ "$(untagged "${texts[of - 1],,}")" != "$said" ] || return 1
  else
    id="$(clean 40 <<<"$id")"
    # shellcheck disable=SC2016 # jq source, not shell
    dest="$(jq -r --arg id "$id" --arg t "#from/$item" --arg said "$said" 'first(.rows[] | select(.id == $id and .state != "done")
      | . as $r | [(.details // [])[] | select(startswith("was: ")) | .[5:] | ascii_downcase | split(" ") | select(index($t))]
      | select(length > 0 and all(map(select(test("^#[a-z]") | not)) | join(" ") != $said)) | "=" + ($r.project // "")) // ""' <<<"$board")"
    [ -n "$dest" ] || return 1
    dest="${dest#=}"
  fi
  say "line $n and ${of:+line }${of:-$id} are two lines of $item: filed as its own row, not as a dup"
  printf '%s\n' "$dest"
}

# dup_filed <own_link_dup's args> -> dest, lane and rows (as own_link_dup prints them) when a
# model dup is filed as a row instead: of the line's own parent or gate, or of a sibling of its item
# (the line's own words when the answer has no rows).
dup_filed() {
  own_link_dup "$@" && return
  local d rows="$9"
  d="$(sibling_dup "${@:1:6}")" || return 1
  [ -n "${rows//$'\x1e'/}" ] || rows="$(own_row "$5")"
  printf '%s\x1f%s\x1f%s\n' "${7:-$d}" "$8" "$rows"
}

# route_ask <lines json> <board json>: the one model call for route's lines, its answer lines (the
# block, no markers) in route's out; a --dry-run keeps them (intake_keep), so the apply writes what it
# printed. Reads route's froms, raws, texts and epics.
route_ask() {
  local lines="$1" board="$2" names shared_repos srcs wide batch open systems types unattended
  types="$(row_types)" || return 1
  names="$(jq -r '[.projects[] | "\(.project) (\(.profile))"] | unique | join(", ")' <<<"$board")"
  shared_repos="$(shared_repos)"
  unattended="$(unattended_projects)"
  srcs="$(jq -c '[.[].from] | unique' <<<"$lines")"
  wide="$(jq 'any(.[]; .from == "outbox")' <<<"$lines")"
  batch="$(jq -r 'to_entries[] | "\(.key + 1). [\(.value.from)] \(.value.text)" + (if (.value.hint // "") != "" then " (tagged #p:\(.value.hint), which is no project; it may name one of the projects above)" else "" end) + (if (.value.near // []) != [] then " (asked before: the lines written beside it went to \(.value.near | join(" and ")))" else "" end), (.value.details[]? | "   " + .)' <<<"$lines")"
  # An outbox line can go anywhere, so with one in the batch each project shows its newest rows.
  # A project's inbox line is shown only its closest rows (below), never its whole board, which
  # on a board of a thousand rows costs more than the sweep's day budget allows.
  # bounded: a number, flag or timestamp
  open="$(jq -r --argjson wide "$wide" '
    [.rows[] | select($wide and .project != null and .state != "done" and .id != null)] | group_by(.project)[]
    | sort_by(.since // "") | reverse | .[:8][]
    | "\(.id)\t\(.project)\t\(.owner)\t\(.text)"' <<<"$board" | cut -c1-160)"
  # An inbox line's candidates for a dup: the rows closest to it by the writer's own twin scoring.
  local closest="" k
  for k in "${!froms[@]}"; do
    [ "${froms[k]}" != outbox ] || continue
    closest+="$(similar_rows "$((k + 1))" "${froms[k]}" "${texts[k]}")" || { proof_why "notes ptask similar failed"; return 1; }
    closest+=$'\n'
  done
  closest="$(sed '/^$/d' <<<"$closest" | cut -c1-200)"
  # The system lists of the projects a line can go to: its own, or every one for an outbox line.
  local -a sysp=()
  # bounded: harness names, one per harness; a number, flag or timestamp
  jq_into sysp lines -r --argjson src "$srcs" --argjson wide "$wide" \
    'if $wide then [.projects[].project] else $src - ["outbox"] end | unique[]' <<<"$board" \
    || { feed_failed "the projects to list systems for"; return 1; }
  systems="$(systems_of "${sysp[@]}")"
  # The two paragraphs rules/session.md adds: one when a line is a session's, one when it proposes an epic.
  local session_line="" proposal_line="" t
  for t in "${texts[@]}"; do
    is_session "$t" && session_line=1
    is_proposal "$t" && proposal_line=1
  done
  ask "$ROUTE_PROMPT" "${#raws[@]}" route || return
  answered route || return 1
  # `by` is set only by --change (lib/intake.sh), so a model's answer cannot claim a person chose it.
  out="$(sed -n '/^INBOX-TRIAGE-START$/,/^INBOX-TRIAGE-END$/p' <<<"$OUT" | sed '1d;$d' | jq -cR 'fromjson? | objects | del(.by)')"
  [ "$DRY" = 0 ] || intake_keep "$lines" "$out"
}

# route_lines <lines json>: route's froms, raws, texts and nears (route declares them), one entry a
# line; fails when one did not read in full, since a jq that failed reads as no lines and every line
# would count left with nothing filed (ar-8323).
route_lines() {
  local n
  mapfile -d '' -t froms < <(jq -j '.[] | .from, "\u0000"' <<<"$1")
  mapfile -d '' -t raws < <(jq -j '.[] | .raw, "\u0000"' <<<"$1")
  mapfile -d '' -t texts < <(jq -j '.[] | .text, "\u0000"' <<<"$1")
  mapfile -d '' -t nears < <(jq -j '.[] | ((.near // []) | join(",")), "\u0000"' <<<"$1")
  n="$(jq -e length <<<"$1")" && [ "${#froms[@]}" = "$n" ] && [ "${#raws[@]}" = "$n" ] && [ "${#texts[@]}" = "$n" ] && [ "${#nears[@]}" = "$n" ] \
    || { feed_failed "the lines to route"; return 1; }
}

# route <lines json> <board json> [<answer lines>]: a sweep's untyped lines, each {from, raw,
# text, details}, `from` being `outbox` or the project whose inbox holds it, filed by the one model
# call's answers, or by the answers given (a dry run's kept ones, intake_replayed).
route() {
  local lines="$1" board="$2" epics out feed
  local -a froms=() raws=() texts=() nears=()
  route_lines "$lines" || return 1
  epics="$(epics_open "$board")"
  if [ $# -ge 3 ]; then out="$3"; else route_ask "$lines" "$board" || return; fi
  local n action id of dest lane plan why how epic rows cands by goal check r from raw text src ctx k near
  local -a cv
  local -a args rowv asv
  # The row each filed line wrote (id, project, lane), by n, for a later line that repeats it, and
  # the project of every line filed or joined, by n, for an outbox line left beside it (or left: its why).
  local -A line_id=() line_dest=() left_why=() line_left=()
  # leave <why>: a line passed over. An outbox one is recorded after the loop, when every line
  # beside it is filed, with their projects (see pass).
  leave() { if [ "$from" = outbox ]; then left_why[$n]="$1"; else left "$from" "$text" "$1"; fi; }
  local filed_board=""
  local own rw
  feed="$(jq_feed -rR "$ANSWER_JQ" <<<"$out")" || { feed_failed "the model's answers"; return 1; }
  while IFS=$'\x1f' read -r n action id of dest lane plan why epic own rows cands by goal check class; do
    [ "$n" -ge 1 ] 2>/dev/null && [ "$n" -le "${#raws[@]}" ] || continue
    raw="${raws[n - 1]}" from="${froms[n - 1]}" text="${texts[n - 1]}"
    [ -n "$raw" ] || continue
    raws[n - 1]=""   # one answer per line
    why="$(clean 100 <<<"$why")"
    how="$by: ${why:-no why}"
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
    if rw="$(file_instead "$n" "$action" "$of" "$id" "$text" "$board" "$dest" "$lane" "$rows" "$how" "$from")"; then
      IFS=$'\x1f' read -r dest lane rows how <<<"$rw"; action=file id='' of=''
    fi
    case "$action" in
      file|dup)
        args=()
        if [ "$action" = dup ] && [ -n "$of" ]; then
          # A repeat of a line above joins the row that line filed. Every filing is done by now (the
          # answers are sorted), so one board read after them holds the row: its project and lane,
          # as for any dup, since the CLI may file on a lane the model did not name (`#agent`).
          id="${line_id[$of]:-}"
          [ -n "$id" ] || { leave "${line_left[$of]:-dup of line $of, which filed no row}"; continue; }
          if [ "$DRY" = 1 ]; then
            dest="${line_dest[$of]}"; args=(--dup "$id")
          else
            [ -n "$filed_board" ] || filed_board="$(notes board --json 2>/dev/null | managed_board)" || filed_board='{"rows": []}'
            dest="$(jq -r --arg id "$id" 'first(.rows[] | select(.id == $id) | .project) // ""' <<<"$filed_board")"
            args=(--dup "$id" --owner "$(jq -r --arg id "$id" 'first(.rows[] | select(.id == $id) | .owner) // "human"' <<<"$filed_board")")
          fi
        elif [ "$action" = dup ]; then
          id="$(clean 40 <<<"$id")"
          [ -n "$id" ] || { leave "dup of no row"; continue; }
          # A dup's project and lane are the open row's, never the model's word for them.
          dest="$(jq -r --arg id "$id" 'first(.rows[] | select(.id == $id) | .project) // ""' <<<"$board")"
          args=(--dup "$id" --owner "$(jq -r --arg id "$id" 'first(.rows[] | select(.id == $id) | .owner) // "human"' <<<"$board")")
        else
          # Work that needs a plan is planned before it reaches a board (QUEUE.md "Board contract"):
          # the model said so, wrote #plan into a row, or the person typed #plan. The line stays in
          # its project's Inbox for the planner, and no row is filed or tagged #plan here.
          if [ -n "$plan" ] || has_plan_word "$text" || has_plan_word "${rows//$'\x1e'/ }"; then
            leave_for_plan "$from" "$raw" "$text" "$dest" "$lane" "$how" && line_dest[$n]="${dest:-$from}"
            continue
          fi
          IFS=$'\x1e' read -r -a rowv <<<"$rows"
          asv=()
          for r in "${rowv[@]}"; do
            r="$(blocker_row "$(row_checked "$(clean "$ROW_CHARS" <<<"$r")" "${dest:-$from}" "$epics" "$text" "$board" "${#rowv[@]}")" "$text" "$board")"
            [ -n "$r" ] && asv+=("$r")
          done
          [ "${#asv[@]}" -gt 0 ] || { leave "no row"; continue; }
          routed_args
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
          || { unfiled $?; continue; }
        if [ "$action" = file ]; then
          [ "$DRY" = 1 ] && FILED_ID="<the row of line $n>"
          line_id[$n]="$FILED_ID"
        fi
        line_dest[$n]="${dest:-$from}"
        ;;
      improvement|idea)
        keep_"$action" "$from" "$raw" "$text" "$dest" "$how" "$board" && line_dest[$n]="${dest:-$from}" || continue ;;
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
      skip) route_skip "$from" "$raw" "$text" "$how" "$class" "${why:-skipped}" || continue ;;
      *) leave "${why:-skipped}" ;;
    esac
  # A repeat of a line above (field 4, line) sorts after every other answer, so the row it joins is filed first.
  done < <(LC_ALL=C sort -s -t $'\x1f' -k4,4n "$feed")
  rm -f -- "$feed"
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
# Rust or bash: Rust, notes-cli | carried by: outbox: inbox-triage routing in Rust | system: notes
