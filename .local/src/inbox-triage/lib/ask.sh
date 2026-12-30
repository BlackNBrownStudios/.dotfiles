#!/usr/bin/env bash
# agentctl-inbox-triage lib: the ask, file and move helpers for one line: ask, answer, move_out, apply_proposal, the improvement and project asks.
# Functions only, sourced by .local/bin/agentctl-inbox-triage, which owns the globals they read and the
# passes that call them. No top-level side effect, so the sourcing order does not matter.

# clean <width>: model text as one printable ASCII line, punctuation folded rather than dropped, cut to
# <width> at a word's end, never inside one: a row cut mid-tag kept the stub (`#o` of `#of/<id>`, `#w`,
# `#c12`) beside the whole tag the filer carries back (ar-12175). One word wider than <width> is cut at it.
clean() { md_ascii | tr -cd ' -~' | awk -v n="$1" 'length($0) > n { s = substr($0, 1, n); if (substr($0, n + 1, 1) != " " && (i = match(s, / [^ ]*$/))) s = substr(s, 1, i - 1); sub(/ +$/, "", s); $0 = s } { print }'; }

# ask <template> <items> <label> [cmd [sized]]: one model call over <items> lines or rows, its
# prompt <template> filled from the caller's variables (agentctl-run records the template's sha),
# its answer in OUT. A template that does not render is this script's fault, so the pass fails and
# no line is refused. A failed call keeps its stderr in the log and its first words (a usage limit,
# an auth error) as the pass's reason; one stopped at the per-call cap (EX_CAPPED) halves the
# next batch, and a clean one lets it grow. It runs from an empty directory, so no repo's Stop hook
# answers in place of the model. A call with its own <cmd> (a #ask answer) leaves the batch size
# alone, unless it passes sized (a --backlog --priority or --link batch).
ask() {
  local wd err rc first prompt cmd="${4:-$INBOX_TRIAGE_CMD}" sized=1
  [ -n "${4:-}" ] && [ "${5:-}" != sized ] && sized=0
  # The template's values go to the renderer on stdin as NUL-ended name=value records; the x keeps a trailing newline.
  if ! prompt="$(for _v in $(agent-core prompt vars "$1"); do [ -z "${!_v+x}" ] || printf '%s=%s\0' "$_v" "${!_v}"; done | agent-core prompt render "$1" && printf x)"; then
    say "$3: its prompt $1 did not render"
    proof_why "$3: its prompt did not render"
    return 1
  fi
  prompt="${prompt%x}" wd="$(scratch_mktemp -d)" && err="$(scratch_mktemp)" || { [ -z "$wd" ] || rm -rf -- "$wd"; say "$3: no scratch dir for the model call"; proof_why "$3: no scratch dir for the model call"; return 1; }
  # shellcheck disable=SC2086 # a word list by design, overridable in tests
  OUT="$(cd "$wd" && $cmd --rendered-prompt "$1" -p <<<"$prompt" 2>"$err")"; rc=$?
  [ -s "$err" ] && head -n 20 "$err" >&2
  case "$rc" in
    0) [ "$sized" = 1 ] && agent-core budget batch-note "$NAME" ok "$2" ;;
    "$EX_CAPPED")
      if [ "$sized" = 1 ]; then
        agent-core budget batch-note "$NAME" capped "$2"
        say "$3: the call stopped at its per-call cap with $2 items; the next carries $(agent-core budget batch "$NAME" "$INBOX_TRIAGE_MAX")"
      else
        say "$3: the call stopped at its per-call cap"
      fi
      proof_why "$3: a call of $2 stopped at the per-call cap" ;;
    "$EX_BUDGET")
      BUDGET_STOP=1
      say "$3: stopped at its budget"
      proof_why "stopped at its budget" ;;
    *)
      first="$(cat - "$err" <<<"$OUT" | grep -m1 '[^[:space:]]' | clean 120)"
      say "$3: model call failed: ${first:-no output}"
      proof_why "model call failed: ${first:-no output}" ;;
  esac
  rm -rf -- "$wd" "$err"
  return "$rc"
}

# answered <label>: OUT holds an answer block, else the pass's reason says it did not.
answered() {
  grep -qx 'INBOX-TRIAGE-START' <<<"$OUT" && return 0
  say "$1: model returned no answer block"
  proof_why "$1: the model returned no answer block"
  return 1
}

# ask_line <look> <raw> <question> <text> <details>: an outbox line marked for a look (`notes outbox
# list --json` .look, its .question the text without its tags): `ask`, a quick answer, or
# `investigate`, a longer look with more turns and lines.
# One read-only call answers it, `notes outbox answer` writes question and answer to today's notes
# inbox and takes the line out of the outbox. A failed call leaves the line to the next sweep; an
# answer that came back without its block, a call too big for its cap, or a line with no question
# is recorded refused so the line waits for the person.
ask_line() {
  local look="$1" raw="$2" text="$4" details="$5" q reply rc cmd lines investigate="" evidence_lines
  case "$look" in
    investigate) cmd="$INBOX_INVESTIGATE_CMD" lines=30 investigate=1 ;;
    *)           cmd="$INBOX_ASK_CMD" lines=12 ;;
  esac
  evidence_lines=$((lines - 4))
  q="$(md_ascii <<<"$3" | tr -cd ' -~' | sed -E 's/[[:space:]]+/ /g; s/^ //; s/ $//')"
  if [ -z "$q" ]; then note refused outbox "the #$look line holds no question" "$text"; FAILED=$((FAILED + 1)); return 1; fi
  if [ "$DRY" = 1 ]; then printf 'would %s [outbox] %s\n' "${look/#ask/answer}" "$raw"; ANSWERED=$((ANSWERED + 1)); return 0; fi
  ask "$ASK_PROMPT" 1 "$look" "$cmd"; rc=$?
  if [ "$rc" != 0 ]; then
    # A cap is recorded refused; any other failure (a usage limit, the budget) leaves the line for the next sweep.
    [ "$rc" = "$EX_CAPPED" ] && { note refused outbox "the answer call stopped at the per-call cap" "$text"; FAILED=$((FAILED + 1)); }
    return "$rc"
  fi
  reply="$(sed -n '/^INBOX-ANSWER-START$/,/^INBOX-ANSWER-END$/p' <<<"$OUT" | sed '1d;$d' | md_ascii | tr -cd '\n -~' | cut -c1-300 | awk -v n="$lines" 'NR<=n')"
  if [ -z "$(tr -d '[:space:]' <<<"$reply")" ]; then
    say "outbox: the answer came back with no block, left: $raw"
    note refused outbox "the model returned no answer block" "$text"
    FAILED=$((FAILED + 1)); return 1
  fi
  if notes outbox answer -- "$raw" <<<"$reply" >/dev/null; then
    ANSWERED=$((ANSWERED + 1))
  else
    say "outbox: not answered, left in the outbox: $raw"
    FAILED=$((FAILED + 1)); return 1
  fi
}

# note <action> <from> <why> <text> [near]: a left or refused line in the chain event log, which keeps
# it out of later sweeps until its words change (a left one, until this script changes; see pass).
# near: the projects the lines written beside it were filed to, comma-separated.
note() {
  [ "$DRY" = 1 ] && return 0
  local -a near=()
  [ -z "${5:-}" ] || near=(--near "$5")
  notes ingest record --action "$1" --from "$2" --why "$3" "${near[@]}" -- "$4" >/dev/null \
    || say "$2: not recorded as $1: $4"
}

# left <from> <text> <why> [near]: a line the model passed over, counted and recorded.
left() { KEPT=$((KEPT + 1)); note left "$1" "$3" "$2" "${4:-}"; }

# ask_project <text> <why> <context> <project...>: the human asked which project an outbox line is
# for, or to drop it, as an approval (the judge never answers one: only the human knows what they meant).
# Recorded as `asked` with the ask's id, which keeps the line out of later routing and is how
# --answer finds it. Over the sweep's cap the line is not recorded, only held for the rest of the
# sweep (DEFERRED), so the next sweep asks it: answering an ask moves a line, and that save wakes
# one. A failed post leaves the line with why.
ask_project() {
  local text="$1" why="$2" context="$3" p opts="" q t id errf
  shift 3
  [ "$#" -gt 0 ] || { left outbox "$text" "${why:-unclear which project}"; return 0; }
  if [ "$ASKED" -ge "$INBOX_ASK_PROJECT_MAX" ]; then
    KEPT=$((KEPT + 1)); DEFERRED="$(jq -c --arg t "$text" '. + [$t]' <<<"$DEFERRED")"; return 0
  fi
  for p in "$@"; do opts+="$p=file it on $p|"; done
  # Names every option's project, so a name like zmk_config is not refused as an undefined term.
  context+="${context:+. }The projects it could go to: $*"
  opts+="drop=take the line out of the outbox, it needs no row"
  t="$text"; [ "${#t}" -le 100 ] || t="${t:0:97}..."
  q="Which project is this outbox line for: \"$t\"?"
  if [ "$DRY" = 1 ]; then printf 'would ask [%s] %s\n' "$*" "$q"; ASKED=$((ASKED + 1)); return 0; fi
  # Not this runner's session or pane: the ask is the line's, and the triage runner must not read
  # as blocked on it.
  errf="$(scratch_mktemp)" || { say "outbox: the which-project ask did not post: no scratch file for its stderr"; left outbox "$text" "unclear which project (likeliest $1); the ask did not post"; return 1; }
  if id="$(env -u CLAUDE_CODE_SESSION_ID -u TMUX -u TMUX_PANE -u AGENTCTL_NAME agent-ask post --kind approval --project "$1" \
      --options "$opts" --recommend "$1" --why "${why:-the likeliest of the projects it could be}" --context "$context" \
      --resume 'run:agentctl-inbox-triage --answer' -- "$q" 2>"$errf" | tail -n 1)" && [ -n "$id" ]; then
    rm -f -- "$errf"
    note asked outbox "$id" "$text"
    ASKED=$((ASKED + 1))
  else
    say "outbox: the which-project ask did not post: $(tail -n 1 "$errf")"; rm -f -- "$errf"
    left outbox "$text" "unclear which project (likeliest $1); the ask did not post"
  fi
}

# want_channel <from>: the channel a filed line came in by - the outbox, or a project's own inbox (the human's).
want_channel() { if [ "$1" = outbox ]; then echo outbox; else echo human; fi; }

# file_line <project> <raw> <text> <args...>: one `ptask file`, counted, FILED_ID set to the id of
# the first row it wrote (the CLI prints the rows on stdout). A refusal is recorded with the CLI's reason,
# except the intake gate's (exit GATE_RC: a session's row a gated board takes only as an evidenced
# fault, or the board's own refusal such as a pause, QUEUE.md "Admission"), which records nothing and
# returns GATE_RC with FILE_GATE_WHY set to notes' words, for the caller to leave the line (the board's) or
# keep it as an improvement (the gate),
# and the board's door's (DOOR_RC: a row not ready, QUEUE.md "Board contract"), which records
# nothing, sets DOOR_WHY and returns DOOR_RC for the caller to leave the line for the planner.
# The row is linked and regated on the board it was filed on: `--project`'s, else <project>'s. Why: a line
# in agent-runtime's inbox filed on home-config was linked as agent-runtime:hc-2138, so its item's close
# missed the row and dispatch promoted it again (ar-9700).
file_line() {
  local p="$1" raw="$2" text="$3" out err errf rc on; shift 3
  on="$(opt_arg --project "$@")"; on="${on:-$p}"
  FILED_ID="" DOOR_WHY="" FILE_GATE_WHY=""
  if [ "$DRY" = 1 ]; then
    printf 'would file [%s] %s:' "$p" "$raw"; printf ' %q' "$@"; echo; FILED=$((FILED + 1)); return 0
  fi
  errf="$(scratch_mktemp)" || { say "$p: not filed, left in the inbox: no scratch file for notes ptask's stderr: $raw"; FAILED=$((FAILED + 1)); return 1; }
  if out="$(notes ptask "$p" --exact file "$@" -- "$raw" 2>"$errf")"; then
    rm -f -- "$errf"
    printf '%s\n' "$out"
    # A written row's marker, never the echoed `filed <words>` line, which holds the person's words.
    FILED_ID="$(sed -n '/^  - \[ \] .*<!-- id:\([a-z][a-z0-9]*-[0-9][0-9]*\).*/{s//\1/p;q;}' <<<"$out")"
    # A row that twinned an open one was joined to it, not written: the open row's id stands for it.
    [ -n "$FILED_ID" ] || FILED_ID="$(sed -n 's/^  twin of open row \([a-z][a-z0-9]*-[0-9][0-9]*\)$/\1/p' <<<"$out")"
    # So does the row `--dup` joined, which the CLI does not print: a blocker joined to an open row still regates.
    [ -n "$FILED_ID" ] || FILED_ID="$(opt_arg --dup "$@")"
    FILED=$((FILED + 1))
    link_item "$on" "$out"
    regate_outbox "$on" "$raw" "$FILED_ID"
  else
    rc=$?; err="$(<"$errf")"; rm -f -- "$errf"
    [ -n "$out" ] && printf '%s\n' "$out"
    if [ "$rc" = "$GATE_RC" ]; then FILE_GATE_WHY="$err"; return "$GATE_RC"; fi
    if [ "$rc" = "$DOOR_RC" ]; then DOOR_WHY="$(tail -n 1 <<<"$err" | clean 160)"; return "$DOOR_RC"; fi
    say "$p: not filed, left in the inbox: $raw${err:+ ($err)}"
    note refused "$p" "$(tail -n 1 <<<"${err:-refused}" | clean 160)" "$text"
    FAILED=$((FAILED + 1)); return 1
  fi
}

# link_item <project> <ptask file output>: a row written with the detail `item: <slug>` is agent-queue's story
# row for an item that ran with none (file_story, its row waited in the outbox), so the item works it now:
# `agent-queue link` marks it by the item's state, started, running or closed when it is done, and refuses an
# item that has a row by then. file_story writes the item line last, so the last one is read. A twin writes no
# row and links nothing: the open row it joined may be another item's. A failed link says so and never fails
# the filing; the row stands as filed. A row for an item that already works another row is a second copy of its
# story (its outbox line came back after a store-sync merge), so it is dropped: left open it read as new work,
# and dispatch promoted it after the item had closed (ar-8254 beside ar-8249, ar-8401). As for a twin, the row
# the item works then stands for it in file_line's FILED_ID (empty when on another board), and FILED_ROWS reads
# none written, so regate_outbox and the daily cap never count the dropped row.
link_item() {
  local p="$1" slug id prof out had
  slug="$(sed -n 's/^ \{4,\}item: \([a-z0-9][a-z0-9.-]*\)$/\1/p' <<<"$2" | tail -n 1)"
  id="$(sed -n '/^  - \[ \] .*<!-- id:\([a-z][a-z0-9]*-[0-9][0-9]*\).*/{s//\1/p;q;}' <<<"$2")"
  [ -n "$slug" ] && [ -n "$id" ] || return 0
  had="$(agent-queue show "$slug" --json 2>/dev/null </dev/null | jq -r '.row // empty' 2>/dev/null)" || had=''
  if [ -n "$had" ] && [ "$had" != "$p:$id" ]; then
    if out="$(notes ptask "$p" --owner agent drop --why "a second story row of item $slug, which works $had" -- "$id" 2>&1 </dev/null)"; then
      say "$p: $id dropped, a second story row of item $slug, which works $had"
      FILED_ROWS=0 FILED_ID=''
      [ "${had%%:*}" != "$p" ] || FILED_ID="${had#*:}"
    else
      say "$p: $id is a second story row of item $slug, which works $had, and was not dropped ($(tail -n 1 <<<"$out")): notes ptask $p --owner agent drop --why \"a second story row of item $slug\" -- $id"
    fi
    return 0
  fi
  prof="$(jq -r --arg p "$p" 'first(.projects[]? | select(.project == $p) | .profile // empty) // empty' <<<"${BOARD:-}" 2>/dev/null)"
  if out="$(agent-queue link "$slug" "$p:$id" ${prof:+"profile=$prof"} 2>&1 </dev/null)"; then
    say "$p: $id is the row of item $slug"
  else
    say "$p: $id not linked to item $slug ($(tail -n 1 <<<"$out")): agent-queue link $slug $p:$id${prof:+ profile=$prof}"
  fi
}

# regate_outbox <project> <raw> <row id>: a line filed with `#from/<slug>` is the prerequisite a returned row of item <slug>
# waits on (`agent-queue return --gate outbox/<slug>`), so each open row gated #outbox/<slug> now waits #after/<row id>
# (`agent-queue outbox-filed`). A line marked #why/blocks-work is passed as the blocker (`blocker=yes`): the row waits on
# it, not on an unmarked line from the same item (ar-9166). A line with no `#from/`, one that waits on its own item
# (follow_up_of), or no row (a refused or skipped one) changes nothing, and a failed move says so and never fails the
# filing: the gate reads dead (agent-queue gate), so the row stays unstarted until it is moved.
regate_outbox() {
  local p="$1" slug id="$3" prof out blk=''
  slug="$(follow_up_of "$2")"
  [ -n "$slug" ] && [ -n "$id" ] || return 0
  ! blocker_line "$2" || blk=blocker=yes
  prof="$(jq -r --arg p "$p" 'first(.projects[]? | select(.project == $p) | .profile // empty) // empty' <<<"${BOARD:-}" 2>/dev/null)"
  if out="$(agent-queue outbox-filed "$slug" "$p:$id" ${prof:+"profile=$prof"} ${blk:+"$blk"} 2>&1 </dev/null)"; then
    [ -z "$out" ] || say "$p: $id filed from $slug: $(tr '\n' ' ' <<<"$out")"
  else
    say "$p: rows gated #outbox/$slug not moved to #after/$id ($(tail -n 1 <<<"$out")): agent-queue outbox-filed $slug $p:$id${prof:+ profile=$prof}"
  fi
}

# opt_arg <flag> <ptask file args>: the value `<flag> <value>` among them gives (the open row `--dup` joins, the
# board `--project` files on); empty for none. A free-text value (--why, --as, --want) is skipped, so one that
# reads as a flag is never taken for it.
opt_arg() {
  local flag=$1; shift
  while [ $# -gt 1 ]; do
    case "$1" in
      "$flag") printf '%s\n' "$2"; return 0 ;;
      --why | --as | --want) shift ;;
    esac
    shift
  done
}

# move_out <project> <raw> <text> <why> [tagged]: one outbox line into <project>'s inbox, with <why>
# (how the project was picked) on its `moved` event, and MOVED_RAW set to the line as the inbox
# now holds it. A name that is no project (the CLI exits 3) is recorded as refused and the line
# stays in the outbox, unless the line was `tagged` with it: then it is the caller's to route, so
# nothing is recorded or counted.
move_out() {
  local p="$1" raw="$2" text="$3" why="$4" tagged="${5:-}" out err rc errf
  MOVED_RAW="$raw"
  if [ "$DRY" = 1 ]; then printf 'would move [outbox -> %s] %s\n' "$p" "$raw"; ROUTED=$((ROUTED + 1)); return 0; fi
  errf="$(scratch_mktemp)" || { say "outbox: not moved to $p, left in the outbox: no scratch file for notes' stderr: $raw"; FAILED=$((FAILED + 1)); return 1; }
  if out="$(notes outbox move --project "$p" --why "$why" -- "$raw" 2>"$errf")"; then
    rm -f -- "$errf"
    printf '%s\n' "$out"
    # The line as the inbox holds it now: the `#p:` word is gone, so this is what to file.
    MOVED_RAW="$(sed -n '/^  line: /{s///p;q;}' <<<"$out")"; MOVED_RAW="${MOVED_RAW:-$raw}"
    ROUTED=$((ROUTED + 1))
  else
    rc=$?; err="$(<"$errf")"; rm -f -- "$errf"
    if [ -n "$tagged" ] && [ "$rc" = "$EX_NO_PROJECT" ]; then return "$EX_NO_PROJECT"; fi
    say "outbox: not moved to $p, left in the outbox: $raw${err:+ ($err)}"
    note refused outbox "$(tail -n 1 <<<"${err:-not moved}" | clean 160)" "$text"
    FAILED=$((FAILED + 1)); return 1
  fi
}

is_session() { [[ "$1" =~ $SESSION_RE ]]; }

# An epic a session proposes: a session line whose words are `epic(<system>): <outcome>`. An
# unattended writer's epic reaches the outbox as one (`notes ptask add` exits 4), never the sheet.
is_proposal() { is_session "$1" && [[ "$(untagged "$1")" == epic\(* ]]; }

# apply_proposal <action> <id> <project> <rows> <why> <how> <epics> <board>: the model's verdict on
# an epic proposal, with route's line (n, from, raw, text) in scope. file: the epic goes through
# epic_new, so `notes ptask add` checks it as triage's (a listed system, no standing title, an open
# twin's id instead of a second epic), and the line joins it as its `was:` words; dup: the line joins
# the open epic the model names, never a row that is no epic; skip and improvement say why. Every
# outcome keeps the line's words, so a `#plan/<slug>` on it is on the event that holds the verdict.
# PROPOSAL_DEST is the epic's project once the line has left; returns 1 when it stays.
apply_proposal() {
  local action="$1" id="$2" dest="$3" rows="$4" why="$5" how="$6" epics="$7" board="$8"
  local p r epic eid rc src="$from" idf
  local -a args=(--owner human) rowv
  PROPOSAL_DEST=""
  case "$action" in
    file|dup) ;;
    skip|improvement)
      [ -n "$why" ] || { leave "$action of an epic proposal with no why"; return 1; }
      # An improvement `notes improve` refuses as board work is filed as the epic, as file_instead
      # does for a row: left on that refusal, every later sweep skips it and its plan never queues
      # (are-seesoin-getign-stuck-zany-locket, 2026-12-16).
      if [ "$action" = improvement ] && board_work_line "${dest:-$from}" "$text"; then
        action=file how="board work, not an improvement; $how"
      else
        if [ "$action" = skip ]; then drop_session "$from" "$raw" "$text" "$how" || return 1
        else keep_improvement "$from" "$raw" "$text" "$dest" "$how" "$board" || return 1; fi
        PROPOSAL_DEST="${dest:-$from}"; return 0
      fi ;;
    *) leave "${why:-skipped}"; return 1 ;;
  esac
  if [ "$action" = dup ]; then
    eid="$(clean 40 <<<"$id")"
    p="$(awk -F'\t' -v i="$eid" '$1 == i { print $2; exit }' <<<"$epics")"
    [ -n "$eid" ] && [ -n "$p" ] || { leave "dup of ${eid:-no row}, which is no open epic"; return 1; }
    how="epic proposal: joins open epic $eid; $how"
  else
    p="$dest"; [ -n "$p" ] || [ "$from" = outbox ] || p="$from"
    [ -n "$p" ] || { leave "no project"; return 1; }
    # The epic the model wrote, else the line's own words.
    IFS=$'\x1e' read -r -a rowv <<<"$rows"
    epic=""
    for r in "${rowv[@]}"; do [[ "$(untagged "$r")" == epic\(* ]] && { epic="$r"; break; }; done
    idf="$(scratch_mktemp)" || { say "$from: epic proposal not filed, left: $raw (no scratch file for its id)"; FAILED=$((FAILED + 1)); return 1; }
    # In this shell, not `$(...)`, so EPIC_TWIN and EPIC_WHY reach here.
    epic_new "$p" "$(clean 150 <<<"${epic:-$text}")" >"$idf"; rc=$?
    eid="$(<"$idf")"; rm -f -- "$idf"
    case "$rc" in
      0) if [ -n "$EPIC_TWIN" ]; then how="epic proposal: twin of open epic $eid; $how"
         else how="epic proposal: filed as new epic $eid; $how"; fi ;;
      2) eid="<the new epic>" how="epic proposal: filed as a new epic; $how" ;;
      *) say "$from: epic proposal not filed, left: $raw ($EPIC_WHY)"
         note refused "$from" "epic proposal not filed: $EPIC_WHY" "$text"
         FAILED=$((FAILED + 1)); return 1 ;;
    esac
  fi
  if [ "$from" = outbox ]; then
    move_out "$p" "$raw" "$text" "$how" || return 1
    raw="$MOVED_RAW" src="$p"
  elif [ "$p" != "$from" ]; then
    args+=(--project "$p")
  fi
  file_line "$src" "$raw" "$text" --dup "$eid" "${args[@]}" --why "$how" || return 1
  PROPOSAL_DEST="$p"
}

# similar_rows <n> <project> <text>: the open rows closest to a project's inbox line, as
# `n<TAB>id<TAB>percent<TAB>lane<TAB>text`, best first, from the project's sheet; the lane is the
# row's owner (`#owner/agent` in its text, else the human). A failed read fails the call: a line
# shown no candidates would be filed with no dedupe.
similar_rows() {
  local n="$1" p="$2" text="$3" got
  got="$(notes ptask "$p" similar --top "$INBOX_SIMILAR_TOP" -- "$text" 2>&1)" || {
    say "$p: notes ptask similar failed (an old notes? notes-bootstrap --build-only): $(tail -n 1 <<<"$got")"
    return 1
  }
  [ -n "$got" ] || return 0
  awk -F'\t' -v n="$n" '$1 != "-" {
    l = ($3 ~ /(^| )#owner\/agent( |$)/) ? "agent" : "human"
    printf "%s\t%s\t%s\t%s\t%s\n", n, $1, $2, l, $3 }' <<<"$got" |
    sort -s -t $'\t' -k3,3nr | awk -v top="$INBOX_SIMILAR_TOP" 'NF && ++k <= top'
}

# remove_line <from> <raw> <text> <why>: a session line leaves its outbox or inbox, recorded
# `dropped` with the reason. The one removal, for a skip (drop_session) and an improvement.
remove_line() {
  local from="$1" raw="$2" text="$3" why="$4"
  if [ "$from" = outbox ]; then
    notes outbox drop --exact --why "$why" -- "$raw" >/dev/null
  else
    notes ptask "$from" --exact inbox drop --why "$why" -- "$raw" >/dev/null
  fi || {
    say "$from: not dropped, left: $raw"
    # A refused record keeps the line out of later sweeps; <quiet> leaves none, so a line whose
    # write already happened is tried again.
    [ -n "${5:-}" ] || note refused "$from" "the skip could not be applied" "$text"
    FAILED=$((FAILED + 1)); return 1
  }
}

# drop_session <from> <raw> <text> <why>: a session line the model skipped leaves its outbox or
# inbox, recorded `dropped` with the reason, so a follow-up nobody reads never waits there.
drop_session() {
  local from="$1" raw="$2" text="$3" why="$4"
  if [ "$DRY" = 1 ]; then printf 'would drop [%s] %s (%s)\n' "$from" "$raw" "$why"; LINES_DROPPED=$((LINES_DROPPED + 1)); return 0; fi
  remove_line "$from" "$raw" "$text" "$why" || return 1
  LINES_DROPPED=$((LINES_DROPPED + 1))
}

# keep_improvement <from> <raw> <text> <project> <why> <board>: the `improvement` verdict. Only a
# session's follow-up on a project of the board is kept (a person's line is a want, never a
# nice-to-have to shelve); anything else is left. An outbox line names its project, an inbox line
# is about its own. Returns 1 when the line was left or could not be kept.
keep_improvement() {
  local from="$1" raw="$2" text="$3" dest="$4" why="$5" board="$6"
  is_session "$text" || { leave "improvement verdict on a line that is not a session's"; return 1; }
  [ "$from" != outbox ] && dest="${dest:-$from}"
  jq -e --arg p "$dest" 'any(.projects[]; .project == $p)' <<<"$board" >/dev/null \
    || { leave "improvement of no project on the board: ${dest:-none}"; return 1; }
  improve_line "$from" "$raw" "$text" "$dest" "$why"
}

# keep_idea <from> <raw> <text> <project> <why> <board>: the `idea` verdict. Only the person's own
# outbox line about a project on the board moves, word for word, to that project's ideas.md;
# `notes outbox idea` is the one judge of whose line it is and refuses an agent's, a look or a plan
# (exit 2) or an unknown project (3), and such a line is left, not counted failed. Returns 1 when
# the line was left or could not be moved. route calls it as keep_"$action", beside keep_improvement.
keep_idea() {
  local from="$1" raw="$2" dest="$4" board="$6" rc=0
  [ "$from" = outbox ] || { leave "idea verdict on a line that is not in the outbox"; return 1; }
  jq -e --arg p "$dest" 'any(.projects[]; .project == $p)' <<<"$board" >/dev/null \
    || { leave "idea of no project on the board: ${dest:-none}"; return 1; }
  if [ "$DRY" = 1 ]; then printf 'would keep idea [%s] %s\n' "$dest" "$raw"; return 0; fi
  notes outbox idea --project "$dest" -- "$raw" >/dev/null || rc=$?
  case "$rc" in
    0) return 0 ;;
    2 | 3) leave "idea refused by notes outbox idea (exit $rc)"; return 1 ;;
    *) say "outbox: idea not moved, left: $raw"; FAILED=$((FAILED + 1)); return 1 ;;
  esac
}

# ask_context <n> <text>: what the person wrote around outbox line <n>, so an answer to the
# project question can be given from its card alone. Reads route's froms and texts.
ask_context() {
  local n="$1" ctx="Your outbox line: $2" k
  for k in $((n - 1)) $((n + 1)); do
    [ "$k" -ge 1 ] && [ "$k" -le "${#texts[@]}" ] && [ "${froms[k - 1]}" = outbox ] || continue
    ctx+=". Written $([ "$k" -lt "$n" ] && echo before || echo after) it: ${texts[k - 1]}"
  done
  printf '%s' "$ctx"
}

# improve_line <from> <raw> <text> <project> <why>: a session's nice-to-have goes to <project>'s
# improvements.md (`notes improve`, the one writer, which never touches ideas.md) and leaves its
# outbox or inbox. The write comes first: a failed removal leaves the line, and the retry finds
# it already kept.
improve_line() {
  local from="$1" raw="$2" text="$3" dest="$4" why="$5"
  # Health work (a stage criterion, a missing test, a CI/perf/alert fault with a number, a security
  # fault or broken behaviour; the list is `notes improve`'s, improve.rs health) is no
  # nice-to-have: `notes improve` refuses it with exit 3. route files a verdict's such line first
  # (board_work_line), so a refusal here leaves a line the gate and improve both refused.
  local rc=0
  if [ "$DRY" = 1 ]; then
    notes improve "$dest" --check -- "$text" >/dev/null 2>&1 || rc=$?
    [ "$rc" != 3 ] || { leave "board work, not an improvement"; return 1; }
    printf 'would improve [%s -> %s] %s (%s)\n' "$from" "$dest" "$raw" "$why"; IMPROVED=$((IMPROVED + 1)); return 0
  fi
  # A failed write records nothing (an older notes with no `improve` verb is fixed by
  # notes-bootstrap --build-only): the line stays and the next sweep asks again.
  notes improve "$dest" --why "$why" -- "$text" >/dev/null || rc=$?
  [ "$rc" != 3 ] || { leave "board work, not an improvement"; return 1; }
  [ "$rc" = 0 ] || {
    say "$from: not kept as an improvement of $dest (an old notes? notes-bootstrap --build-only), left: $raw"
    proof_why "notes improve failed"
    FAILED=$((FAILED + 1)); return 1
  }
  remove_line "$from" "$raw" "$text" "improvement: kept in $dest improvements.md" quiet || return 1
  IMPROVED=$((IMPROVED + 1))
}

# answer <id> <raw> <text> <board json>: an outbox line `<id>: <words>`, with no model. Its words
# join the open row as a dup does (moved to the row's project, then `file --dup`, which keeps them
# as the row's `was:` line), and a decide row is closed by it. No open row is `left`, with why.
answer() {
  local id="$1" raw="$2" text="$3" row p lane ty how="id answer: $1"
  row="$(jq -r --arg id "$id" 'first(.rows[] | select(.id == $id and .owner != null)
    | [.project, .owner, (.type // "-")] | join("\u001f")) // ""' <<<"$4")"
  [ -n "$row" ] || { left outbox "$text" "no open row $id"; return 0; }
  IFS=$'\x1f' read -r p lane ty <<<"$row"
  move_out "$p" "$raw" "$text" "$how" || return 1
  raw="$MOVED_RAW"
  file_line "$p" "$raw" "$text" --dup "$id" --owner "$lane" --why "$how" || return 1
  [ "$ty" = decide ] || return 0
  pt "$p" "$lane" done "$id" --proof "ingest:$(date +%F)"
}

# ask_project_of <text>: the project of the asks a line names by id (a word of six letters and
# digits, agent-ask's mktemp name, found in the store), when all of them are on that one project.
# Fails when it names no ask, or asks on two projects.
ask_project_of() {
  local w f p="" words
  read -r -a words <<<"${1//[^A-Za-z0-9_-]/ }"
  for w in "${words[@]}"; do
    [[ "$w" =~ ^[A-Za-z0-9]{6}$ ]] || continue
    f="$(ask_file "$w")" || continue
    f="${f%/*}"; f="${f##*/}"
    [ -z "$p" ] || [ "$p" = "$f" ] || return 1
    p="$f"
  done
  [ -n "$p" ] && printf '%s\n' "$p"
}

# asks_out <seen> <missed> <asked> <fresh>: pass's outbox lines (its `ob`) that name asks of one
# project move there with no model, as a `#p:` tag does, and leave `ob`: the ask already says
# where its work is, and asking the person which project kept both waiting (ar-7529). Only the
# person's lines, not yet seen or asked about: a session's line goes to the model, since it may be
# about the ask system itself. A line that does not move (an ask on no project the CLI knows, a
# failed move) stays in `ob` for the model.
# 0, 1 when a move failed (the pass goes on), 2 when a jq failed (the pass stops).
asks_out() {
  local named='[]' raw text ap mrc rc=0 feed
  feed="$(jq_feed -j --slurpfile seen <(printf '%s' "$1") --slurpfile missed <(printf '%s' "$2") --slurpfile asked <(printf '%s' "$3") --arg re "$ID_LINE_RE" --arg session "$SESSION_RE" "\$seen[0] as \$seen | \$missed[0] as \$missed | \$asked[0] as \$asked | .[]
    | select(((.project | not) or (.raw as \$r | \$missed | index(\$r) != null)) and (.text | test(\$re) or test(\$session) | not) and (\$asked[.text] | not))
    | {from: \"outbox\", raw, text} | $4 | .raw, \"\u001f\", .text, \"\u0000\"" <<<"$ob")" \
    || { feed_failed "the outbox lines naming asks"; return 2; }
  while IFS=$'\x1f' read -r -d '' raw text; do
    ap="$(ask_project_of "$text")" || continue
    [ -z "$ONLY" ] || [ "$ap" = "$ONLY" ] || continue
    move_out "$ap" "$raw" "$text" "names an ask on $ap" tagged; mrc=$?
    [ "$mrc" = 0 ] || { [ "$mrc" = "$EX_NO_PROJECT" ] || rc=1; continue; }
    # A moved line left in ob would reach the model and be filed twice, so the pass stops.
    named="$(jq -c --arg raw "$raw" '. + [$raw]' <<<"$named")" || { feed_failed "the moved ask lines"; rm -f -- "$feed"; return 2; }
  done <"$feed"
  rm -f -- "$feed"
  ob="$(jq -c --slurpfile n <(printf '%s' "$named") '$n[0] as $n | [.[] | select(.raw as $r | $n | index($r) | not)]' <<<"$ob")" \
    || { feed_failed "the outbox lines left after the asks"; return 2; }
  return "$rc"
}

# The flag every notes inbox writer touches (`ptask add`, the Focus sweep): its stamp, or empty.
flag_state() { [ -n "$FLAG" ] && cat "$FLAG" 2>/dev/null; }

# shared_repos: the projects whose code lives in another project's repo, "name (in repo)", from the
# registry: rules/homes.md says where a row about one of them, or the code they share, belongs.
shared_repos() {
  jq -r '[.trackers // {} | to_entries[] | select((.value.repo // .key) != .key) | "\(.key) (in \(.value.repo))"] | join(", ")' "$(project_map_file)" 2>/dev/null
}

# row_types: the types a row may take, from the grammar's one home (`notes row types`). An
# empty list would let the model file any type, so a failure stops the call.
row_types() {
  local t
  t="$(notes row types 2>/dev/null)" && [ -n "$t" ] && { printf '%s\n' "$t"; return 0; }
  say "notes row types failed (an old notes? notes-bootstrap --build-only)"
  proof_why "notes row types failed"; return 1
}
# Rust or bash: Rust, notes-cli: the router parses and files board lines, which notes-cli owns, and repeats that parse in jq | carried by: outbox: inbox-triage asks and backlog passes in Rust | system: notes
