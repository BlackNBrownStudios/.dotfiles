# shellcheck shell=bash
# inbox-triage lib: the ask, note and file helpers a sweep files a line with, and the session-proposal and dup checks.
# Functions and constants only, sourced by .local/bin/agentctl-inbox-triage, which owns the globals they read
# and the modes that call them. No top-level side effect, so the sourcing order does not matter.

# clean <width>: model text as one printable ASCII line, punctuation folded rather than dropped.
clean() { md_ascii | tr -cd ' -~' | cut -c1-"$1"; }

# ask <template> <items> <label> [cmd [sized]]: one model call over <items> lines or rows, its
# prompt <template> filled from the caller's variables (agentctl-run records the template's sha),
# its answer in OUT. A template that does not render is this script's fault, so the pass fails and
# no line is refused. A failed call keeps its stderr in the log and its first words (a usage limit,
# an auth error) as the pass's reason; one stopped at the per-call cap (CALLS_RC_CAPPED) halves the
# next batch, and a clean one lets it grow. It runs from an empty directory, so no repo's Stop hook
# answers in place of the model. A call with its own <cmd> (a #ask answer) leaves the batch size
# alone, unless it passes sized (a --backlog, --priority, --link or --size batch).
ask() {
  local wd err rc first prompt cmd="${4:-$INBOX_TRIAGE_CMD}" sized=1
  [ -n "${4:-}" ] && [ "${5:-}" != sized ] && sized=0
  if ! prompt_render_into prompt "$1"; then
    say "$3: its prompt $1 did not render"
    proof_why "$3: its prompt did not render"
    return 1
  fi
  wd="$(mktemp -d)"; err="$(mktemp)"
  # shellcheck disable=SC2086 # a word list by design, overridable in tests
  OUT="$(cd "$wd" && $cmd --rendered-prompt "$1" -p <<<"$prompt" 2>"$err")"; rc=$?
  [ -s "$err" ] && head -n 20 "$err" >&2
  case "$rc" in
    0) [ "$sized" = 1 ] && budget_batch_note "$NAME" ok "$2" ;;
    "$CALLS_RC_CAPPED")
      if [ "$sized" = 1 ]; then
        budget_batch_note "$NAME" capped "$2"
        say "$3: the call stopped at its per-call cap with $2 items; the next carries $(budget_batch "$NAME" "$INBOX_TRIAGE_MAX")"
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
    [ "$rc" = "$CALLS_RC_CAPPED" ] && { note refused outbox "the answer call stopped at the per-call cap" "$text"; FAILED=$((FAILED + 1)); }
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

# One model answer line -> n, action, id, line, project, lane, plan (1 or empty), why, epic, own,
# rows (joined by RS), projects (an ask's, joined by commas), split by US.
# shellcheck disable=SC2016 # jq source, not shell
ANSWER_JQ='def s: (. // "") | tostring | gsub("[[:cntrl:]]"; " ");
  fromjson? | select(type == "object" and (.n | type) == "number")
  | [(.n | floor | tostring), (.action | s), (.id | s),
     (.line | if type == "number" then floor | tostring else "" end), (.project | s), (.lane | s),
     (if .plan == true then "1" else "" end), (.why | s), (.epic | s), (.own | s),
     ([.rows[]? | strings | s] | join("\u001e")), ([.projects[]? | strings | s] | join(","))] | join("\u001f")'

# note <action> <from> <why> <text> [near]: a left or refused line in the ingest record, which keeps
# it out of later sweeps until its words change (a left one, until this script changes; see pass).
# near: the projects the lines written beside it were filed to, comma-separated.
note() {
  [ "$DRY" = 1 ] && return 0
  local -a near=()
  [ -z "${5:-}" ] || near=(--near "$5")
  notes ingest record --action "$1" --from "$2" --why "$3" "${near[@]}" -- "$4" >/dev/null 2>&1 \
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
  errf="$(mktemp)"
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
# fault, or any board's row past its daily cap, QUEUE.md "Admission"), which records nothing and
# returns GATE_RC for the caller to hold the line (the cap) or keep it as an improvement (the gate).
GATE_RC=6
file_line() {
  local p="$1" raw="$2" text="$3" out err errf rc; shift 3
  FILED_ID="" FILED_ROWS=0
  if [ "$DRY" = 1 ]; then
    printf 'would file [%s] %s:' "$p" "$raw"; printf ' %q' "$@"; echo; FILED=$((FILED + 1))
    FILED_ROWS="$(printf '%s\n' "$@" | grep -cx -- --as)"; [ "$FILED_ROWS" -gt 0 ] || FILED_ROWS=1; return 0
  fi
  errf="$(mktemp)"
  if out="$(notes ptask "$p" --exact file "$@" -- "$raw" 2>"$errf")"; then
    rm -f -- "$errf"
    printf '%s\n' "$out"
    # A written row's marker, never the echoed `filed <words>` line, which holds the person's words.
    FILED_ID="$(sed -n '/^  - \[ \] .*<!-- id:\([a-z][a-z0-9]*-[0-9][0-9]*\).*/{s//\1/p;q;}' <<<"$out")"
    # A row that twinned an open one was joined to it, not written: the open row's id stands for it.
    [ -n "$FILED_ID" ] || FILED_ID="$(sed -n 's/^  twin of open row \([a-z][a-z0-9]*-[0-9][0-9]*\)$/\1/p' <<<"$out")"
    FILED_ROWS="$(grep -c '^  - \[ \] .*<!-- id:' <<<"$out")"   # the rows written; a twin writes none
    FILED=$((FILED + 1))
  else
    rc=$?; err="$(<"$errf")"; rm -f -- "$errf"
    [ -n "$out" ] && printf '%s\n' "$out"
    [ "$rc" = "$GATE_RC" ] && return "$GATE_RC"
    say "$p: not filed, left in the inbox: $raw${err:+ ($err)}"
    note refused "$p" "$(tail -n 1 <<<"${err:-refused}" | clean 160)" "$text"
    FAILED=$((FAILED + 1)); return 1
  fi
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
  errf="$(mktemp)"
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

# An outbox line that answers an open row: `<id>: <words>`.
# shellcheck disable=SC2016 # jq source, not shell
ID_LINE_RE='^(?<id>[a-z][a-z0-9]*-[0-9]+):\s'

# A session's follow-up carries `#from/<writer>` (the writer adds it): not the person's words, so
# it is never typed-and-filed with no model, never #requested, and a skip drops it.
# One pattern for bash (is_session) and jq (`test`): POSIX classes work in both.
SESSION_RE='(^|[[:space:]])#from/[^[:space:]]'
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
  local -a args=(--lane human) rowv
  PROPOSAL_DEST=""
  case "$action" in
    file|dup) ;;
    skip|improvement)
      [ -n "$why" ] || { leave "$action of an epic proposal with no why"; return 1; }
      if [ "$action" = skip ]; then drop_session "$from" "$raw" "$text" "$how" || return 1
      else keep_improvement "$from" "$raw" "$text" "$dest" "$how" "$board" || return 1; fi
      PROPOSAL_DEST="${dest:-$from}"; return 0 ;;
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
    idf="$(mktemp)"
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

# INBOX_SIMILAR_TOP: how many of the closest open rows an inbox line is shown (`notes ptask similar`).
: "${INBOX_SIMILAR_TOP:=10}"

# similar_rows <n> <project> <text>: the open rows closest to a project's inbox line, as
# `n<TAB>id<TAB>percent<TAB>lane<TAB>text`, best first, from both boards of the project (a line
# may repeat a row on either lane). A failed read fails the call: a line shown no candidates
# would be filed with no dedupe.
similar_rows() {
  local n="$1" p="$2" text="$3" out="" got lane
  local -a on
  for lane in human agent; do
    on=(); [ "$lane" = agent ] && on=(--agent)
    got="$(notes ptask "$p" "${on[@]}" similar --top "$INBOX_SIMILAR_TOP" -- "$text" 2>&1)" || {
      say "$p: notes ptask similar failed (an old notes? notes-bootstrap --build-only): $(tail -n 1 <<<"$got")"
      return 1
    }
    [ -z "$got" ] || out+="$(awk -F'\t' -v n="$n" -v l="$lane" '$1 != "-" { printf "%s\t%s\t%s\t%s\t%s\n", n, $1, $2, l, $3 }' <<<"$got")"$'\n'
  done
  sort -s -t $'\t' -k3,3nr <<<"$out" | awk -v top="$INBOX_SIMILAR_TOP" 'NF && ++k <= top'
}

# remove_line <from> <raw> <text> <why>: a session line leaves its outbox or inbox, recorded
# `dropped` with the reason. The one removal, for a skip (drop_session) and an improvement.
remove_line() {
  local from="$1" raw="$2" text="$3" why="$4"
  if [ "$from" = outbox ]; then
    notes outbox drop --why "$why" -- "$raw" >/dev/null
  else
    notes ptask "$from" --exact file --skip --why "$why" -- "$raw" >/dev/null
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
  # Health work (a stage criterion, a missing test, a CI/perf/alert fault with a number) is no
  # nice-to-have: `notes improve` refuses it with exit 3 and the line stays for a row to be filed.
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
  row="$(jq -r --arg id "$id" 'first(.rows[] | select(.id == $id and (.lane == "human" or .lane == "agent"))
    | [.project, .lane, (.type // "-")] | join("\u001f")) // ""' <<<"$4")"
  [ -n "$row" ] || { left outbox "$text" "no open row $id"; return 0; }
  IFS=$'\x1f' read -r p lane ty <<<"$row"
  move_out "$p" "$raw" "$text" "$how" || return 1
  raw="$MOVED_RAW"
  file_line "$p" "$raw" "$text" --dup "$id" --lane "$lane" --why "$how" || return 1
  [ "$ty" = decide ] || return 0
  pt "$p" "$lane" done "$id" --proof "ingest:$(date +%F)"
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

# file_routed <src> <raw> <text> <project> <epic> <n> <row>... <args>...: file_line for one routed
# line, its n rows (`--as`) under <epic> when it names one. A new epic goes on its sheet before its
# rows and is dropped again when the intake gate refuses them, so no epic is left with none. A daily
# quota (the board's cap, the door's allowance) holds the line in its inbox, HELD_WHY set, and never
# demotes it: a quota is no verdict on the row. 0 filed, 2 held, or kept as an improvement because
# the gate refused it (QUEUE.md "Admission"), 1 not filed.
file_routed() {
  local src="$1" raw="$2" text="$3" p="$4" epic="$5" k="$6" eid='' made='' idf r rc new=0; shift 6
  local -a rows=("${@:1:k}") as=(); shift "$k"
  HELD_WHY=""
  agent_new "$raw $text ${rows[*]}" "$@" && new=$((k > 0 ? k : 1))
  # The door's own allowance (door-allowance.sh) and the board's cap, before an epic is made for rows they would refuse.
  if door_held "$raw $text ${rows[*]}" "$@"; then
    say "$p: held, $(door_reason): $raw"
    hold "$src" "$text" "door $DOOR_NAME: $(door_reason)"; return 2
  fi
  if [ "$new" -gt 0 ] && cap_full "$p" "$new"; then
    say "$p: held, its board has room for $(cap_room "$p") new agent rows today (intake_daily_cap): $raw"
    hold "$src" "$text" "cap $p: no room today for $new new agent rows (intake_daily_cap)"; return 2
  fi
  # Only when a row would go under it (a split's rows all carry their own parent).
  if [ -n "$epic" ] && unparented "${rows[@]}"; then
    # In this shell, not `$(...)`, so EPIC_TWIN reaches here.
    idf="$(mktemp)"
    epic_new "$p" "$(clean 150 <<<"$epic")" >"$idf" && { eid="$(<"$idf")"; [ -n "$EPIC_TWIN" ] || made="$eid"; }
    rm -f -- "$idf"
  fi
  for r in "${rows[@]}"; do
    [ -z "$eid" ] || r="$(under_epic "$r" "$eid")"
    as+=(--as "$r")
  done
  file_line "$src" "$raw" "$text" "$@" "${as[@]}"; rc=$?
  # Counted as the record will count it (a written row); a dup writes none, and a twin is counted anyway, never fewer.
  [ "$rc" != 0 ] || [[ " $* " == *" --dup "* ]] || DOOR_TAKEN=$((DOOR_TAKEN + ${#rows[@]} + (${#rows[@]} == 0)))
  [ "$rc" != 0 ] || [ "$new" = 0 ] || CAP_TAKEN[$p]=$((${CAP_TAKEN[$p]:-0} + FILED_ROWS))
  [ "$rc" = "$GATE_RC" ] || { [ "$rc" = 0 ]; return; }
  [ -z "$made" ] || notes ptask "$p" drop --why "intake gate: its rows were not filed" -- "$made" >/dev/null \
    || say "$p: epic $made has no rows, the intake gate refused them"
  # Exit 6 is the gate or the cap: a board another writer filled since the pass read it is the cap.
  cap_load
  if [ "$new" -gt 0 ] && cap_full "$p" "$new"; then
    say "$p: held, its board took its last new agent row today while this pass ran (intake_daily_cap): $raw"
    hold "$src" "$text" "cap $p: no room today for $new new agent rows (intake_daily_cap)"; return 2
  fi
  improve_line "$src" "$raw" "$text" "$p" "intake gate: no evidenced fault, plan phase or ask" && return 2
  return 1
}

# own_words_win <from> <action> <own> <dest> <board>: whether an outbox line goes where its own words
# point, read without its neighbours: they point to a project on the board other than <dest>. The
# neighbours decide only a line whose words name none.
own_words_win() {
  [ "$1" = outbox ] && [ "$2" = file ] && [ -n "$3" ] && [ "$3" != "$4" ] \
    && jq -e --arg p "$3" 'any(.projects[]; .project == $p)' <<<"$5" >/dev/null
}

# own_parent_dup <n> <action> <of> <id> <text> <board> <dest> <lane> <rows> -> "<dest> US <lane> US
# <rows>" when the model called line <n> a dup of the open row its own #of/ names. A split line is a
# child of that row, never a repeat of it, so the caller files it under that row (ar-5549: ar-5404's
# children were merged into tr-340, tr-414, hc-888). Fails for any other answer.
own_parent_dup() {
  local n="$1" action="$2" of="$3" id="$4" text="$5" board="$6" dest="$7" lane="$8" rows="$9" parent
  [ "$action" = dup ] && [ -z "$of" ] && [ -n "$id" ] && [ "$(clean 40 <<<"$id")" = "$(parent_word "$text")" ] || return 1
  parent="$(jq -c --arg id "$id" 'first(.rows[] | select(.id == $id and .state != "done")) // empty' <<<"$board")"
  [ -n "$parent" ] || return 1
  say "line $n names $id as its own parent: filed under it, not as its dup"
  [ -n "$dest" ] || dest="$(jq -r '.project // ""' <<<"$parent")"
  [ -n "$lane" ] || { [[ " ${text,,} " == *" #agent "* ]] && lane=agent; } || lane="$(jq -r '.lane // ""' <<<"$parent")"
  [ -n "${rows//$'\x1e'/}" ] || rows="$text"
  printf '%s\x1f%s\x1f%s\n' "$dest" "$lane" "$rows"
}

# from_item <text>: the item a session's line came from (its #from/<item>), lower-cased, or empty.
from_item() { local re=' #from/([A-Za-z0-9_-]+)'; [[ " $1" =~ $re ]] && printf '%s\n' "${BASH_REMATCH[1],,}" || :; }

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

# dup_filed <own_parent_dup's args> -> dest, lane and rows (as own_parent_dup prints them) when a
# model dup is filed as a row instead: the line's own parent, or a sibling of its item (the line's
# own words when the answer has no rows).
dup_filed() {
  own_parent_dup "$@" && return
  local d rows="$9"
  d="$(sibling_dup "${@:1:6}")" || return 1
  [ -n "${rows//$'\x1e'/}" ] || rows="$5"
  printf '%s\x1f%s\x1f%s\n' "${7:-$d}" "$8" "$rows"
}

