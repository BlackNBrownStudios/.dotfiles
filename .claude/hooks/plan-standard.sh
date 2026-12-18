#!/usr/bin/env bash
# plan-standard.sh - holds plans to four rules of ~/.local/src/docs/planning.md (Epic and its one board, Phases,
# Chain, Owners), read at the two moments a plan forms, and its phase markers at every later edit:
#   UserPromptSubmit in plan mode: inject those rules.
#   PreToolUse on ExitPlanMode: deny, naming each gap, before the human sees the plan.
#   PreToolUse on Edit, Write or MultiEdit of a plan file: deny an edit that breaks its Phases checklist.
# The doc's Sections table is the written standard and is not checked here (the human released
# that gate, 2026-11-22). A rule that must be recalled at a trigger does not hold, which is why
# these four are a check. Fails open: a missing doc or an empty plan passes. "plan-standard:"
# opens every deny; session outcomes count on it.

DOC="$HOME/.local/src/docs/planning.md"

INPUT=$(cat)
# An edit tool reaches the marker check only on a plan file; any other edit leaves here, before any setup.
edit_path=''
case $(jq -r '.tool_name // empty' <<<"$INPUT" 2>/dev/null) in
  Edit | Write | MultiEdit)
    edit_path=$(jq -r '.tool_input.file_path // empty' <<<"$INPUT" 2>/dev/null)
    case "$edit_path" in */.agent/plans/*.md | */.claude*/plans/*.md) ;; *) exit 0 ;; esac ;;
esac
# hook.plan-standard.MODE: off does nothing, report logs the gaps it would have denied on and allows
# shellcheck source=/dev/null
. "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../.local/lib/settings.sh" 2>/dev/null || hook_mode() { echo deny; }
MODE=$(hook_mode plan-standard)
[ "$MODE" != off ] || exit 0
# deny <reason>: the PreToolUse deny, or in report mode the logged line and an allow.
deny() {
  [ "$MODE" != report ] || { hook_report plan-standard "$1"; exit 0; }
  # gate: hook-plan-standard
  jq -nc --arg r "$1" \
    '{hookSpecificOutput: {hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: $r}}'
  exit 0
}

# The phase markers: `agent-queue add --plan --check` is the one parser that files phases, so a marker it
# would refuse (an `(after N)` with no `needs`, a shared-file reason, one on a deferred phase, one that does
# not parse) is denied here too. marker_error <plan file> prints only its Phases-checklist error (a marker, or
# two phases with one number): any other failure of the tool leaves the plan to pass.
aq="$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../../.local/bin/agent-queue"
marker_error() {
  [ -x "$aq" ] || return 0
  "$aq" add --plan "$1" --check 2>&1 >/dev/null | grep -m1 -oE 'could not read its Phases checklist: .*' |
    sed 's/^could not read its Phases checklist: //'
}

# An approved plan is edited after ExitPlanMode (a phase deferred [-], a marker changed), and nothing parsed
# it again until dispatch filed its next phase: ar-9742's P1 was deferred while P7 still waited on it
# (after 1), and the chain failed at dispatch (ar-9988). So an edit is checked on the file as it would leave
# it. Only one that turns a passing checklist into a failing one is denied: a plan already failing can be
# fixed an edit at a time, and a new file is ExitPlanMode's to check. Fails open: no file, an edit that does
# not apply (the tool refuses it anyway) or a jq error allows.
if [ -n "$edit_path" ]; then
  [ "$(jq -r '.hook_event_name // "PreToolUse"' <<<"$INPUT" 2>/dev/null)" = PreToolUse ] || exit 0
  [ -f "$edit_path" ] && [ -r "$edit_path" ] || exit 0
  # The text after the edit: Write's content, or Edit's and MultiEdit's replacements applied in order,
  # matched as literal strings (split/join) as the tools match them.
  after=$(jq -r --rawfile cur "$edit_path" '
    def rep($s; $o; $n; $all):
      if ($o // "") == "" then error("no old_string")
      elif $all then $s | split($o) | join($n)
      else ($s | split($o)) as $p
        | if ($p | length) < 2 then error("no match") else $p[0] + $n + ($p[1:] | join($o)) end
      end;
    .tool_input as $i
    | if .tool_name == "Write" then $i.content // error("no content")
      elif .tool_name == "Edit" then rep($cur; $i.old_string; $i.new_string // ""; $i.replace_all // false)
      else reduce ($i.edits // [])[] as $e ($cur; rep(.; $e.old_string; $e.new_string // ""; $e.replace_all // false))
      end' <<<"$INPUT" 2>/dev/null) || exit 0
  awk '/^```/ {f = !f} !f && /^## Phases[ \t]*$/ {found = 1} END {exit !found}' <<<"$after" || exit 0
  tmpd=$(mktemp -d) || exit 0
  trap 'rm -rf "$tmpd"' EXIT
  printf '%s\n' "$after" > "$tmpd/after.md"
  broke=$(marker_error "$tmpd/after.md")
  [ -n "$broke" ] || exit 0
  [ -z "$(marker_error "$edit_path")" ] || exit 0
  deny "plan-standard: this edit leaves the Phases checklist of $edit_path one agent-queue add --plan refuses, so its chain would stop at dispatch: $broke. Edit it so the checklist still parses; agent-queue add --plan <file> --check is the test."
fi

event=$(jq -r '.hook_event_name // empty' <<<"$INPUT" 2>/dev/null)
case "$event" in
  UserPromptSubmit) [ "$(jq -r '.permission_mode // empty' <<<"$INPUT")" = plan ] || exit 0 ;;
  PreToolUse) ;;
  *) exit 0 ;;
esac
[ -r "$DOC" ] || exit 0
# shellcheck source=/dev/null
. "$HOME/.config/shared-hooks/project-name.sh" 2>/dev/null || exit 0

cwd=$(jq -r '.cwd // empty' <<<"$INPUT")
[ -n "$cwd" ] || cwd=$PWD
project=$(resolve_project_name "$cwd")
label=$project

# epic_checked: the Epic: rule applies only to a project with a board (client work is tracked
# elsewhere) on a machine with lab sheets to check the id against (not a fleet worker).
epic_checked() { [ -n "$(project_board "$project")" ] && [ -d "$HOME/.notes/lab" ]; }

if [ "$event" = UserPromptSubmit ]; then
  # Once per session: every later plan-mode prompt would re-send the same text, and the
  # ExitPlanMode check below names any gap anyway.
  tp=$(jq -r '.transcript_path // empty' <<<"$INPUT")
  [ -n "$tp" ] && [ -r "$tp" ] && grep -qF "Plan standard for $label." "$tp" && exit 0
  # A rule's "Why:" history is for editing the doc; the deny below names any gap.
  rules=$(grep -E '^(Chain|Phases|Owners): ' "$DOC")
  ! epic_checked || rules+=$'\n'$(grep -E '^Epic: ' "$DOC")
  rules=$(sed -E 's/ Why: .*//' <<<"$rules")
  verb="ExitPlanMode is denied unless the plan meets these rules:"
  [ "$MODE" != report ] || verb="A plan that does not meet these rules is logged (report mode, nothing is denied):"
  # The Overlap: shortlist the ExitPlanMode check holds an `epic: new` plan to, as far as the prompt
  # can tell: shown here the session reads it before it writes the plan, not first in the denial
  # (ar-8073). Fails open: no notes or an empty shortlist adds nothing.
  NEAR_TIMEOUT=5 # seconds: a stuck notes must not hold the prompt
  if epic_checked && command -v notes >/dev/null 2>&1; then
    board=$(project_board "$project")
    q=$(jq -r '.prompt // empty' <<<"$INPUT" | tr -s '[:space:]' ' ' | cut -c1-300)
    near=''
    [ -z "${q// /}" ] || near=$(timeout "$NEAR_TIMEOUT" notes ptask "$board" similar --epic --json -- "$q" 2>/dev/null |
      jq -r '[.[]? | select(.id | type == "string" and . != "")] | .[:8][]
        | "- \(.id) (\(.owner // .kind), \(.percent // 0)%)" + ((.text // "") | tostring | gsub("\\s+"; " ") | if . == "" then "" else ": " + .[:100] end)' 2>/dev/null)
    [ -z "$near" ] || rules+=$'\n'"The $board rows, epics and plans closest to this prompt (the top 8; the check names every id of the shortlist for your epic title, on the board your plan's rows name, so for an epic: new run notes ptask <board> similar --epic -- \"<your epic title>\" first):"$'\n'"$near"
  fi
  jq -nc --arg c "Plan standard for $label. $verb
$rules
Full text and where to look: $DOC" \
    '{hookSpecificOutput: {hookEventName: "UserPromptSubmit", additionalContext: $c}}'
  exit 0
fi

plan=$(jq -r '.tool_input.plan // empty' <<<"$INPUT")
[ -n "$plan" ] || exit 0

# phased: a `## Phases` heading outside code fences, so a heading in an example is no section.
phased=$(awk '/^```/ {f = !f} !f && /^## Phases[ \t]*$/' <<<"$plan" | head -n1)
# multi: a plan with more than one phase is a feature (planning.md, Phases). The one-phase checklist
# one-shot writes on every plan is not, so it may name a standing epic.
# shellcheck source=/dev/null
. "$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../../.local/lib/plan-phases.sh" 2>/dev/null
# The rows a plan names pick its project, so a session in one repo can plan another's work; the cwd
# stands only when it names none (plan_project).
target=''
! declare -F plan_project >/dev/null || target=$(plan_project <<<"$plan")
[ -z "$target" ] || { project=$target label=$target; }
# Phases are read outside code fences, so an example checklist in a fence is no phase.
unfenced=$(awk '/^```/ {f = !f; next} !f' <<<"$plan")
open_phases=''
[ -z "${_PLAN_PHASES_AWK:-}" ] || open_phases=$(awk -v mode=list "$_PLAN_PHASES_AWK" <<<"$unfenced" | sed -n 's/^open\t//p')
multi=''
if [ -n "${_PLAN_PHASES_AWK:-}" ]; then
  [ "$(awk -v mode=count "$_PLAN_PHASES_AWK" <<<"$unfenced" | cut -f2)" -gt 1 ] 2>/dev/null && multi=1
else
  multi=$phased   # no parser: the stricter old rule, never a silent pass
fi
gaps=()

# The doc's Chain: rule. Only a sentence that runs, does or takes the work in one session
# counts, read outside code, quotes and backticks and never a negated one, so "answers given in
# this session", "never run them in one session" or a quoted old rule passes, and so does a
# plan with one open phase. Open phases are counted by the queue's own parser.
open=$(grep -c . <<<"$open_phases")
if [ "$open" -gt 1 ]; then
  re='(^|[^[:alpha:]])(run|runs|running|do|does|doing|take|takes|taking)[^[:alpha:]][^.]*[^[:alpha:]](in|within) (this|one|a single|the same) session([^[:alpha:]]|$)'
  one=$(sed -E 's/"[^"]*"//g; s/`[^`]*`//g' <<<"$unfenced" \
    | grep -oiE "[^.]*$re" | grep -viE "(^|[^[:alpha:]])(never|not|no|don't|nothing)[^[:alpha:]]" \
    | grep -m1 -oiE "$re" | sed -nE '1{s/^[^[:alpha:]]//; s/[^[:alpha:]]$//; p;}')
  [ -n "$one" ] && gaps+=("$open open phases run as a chain, a fresh session per phase: file them with agent-queue add --plan and stop, never \"${one:0:200}\"")
fi

# The doc's Epic: rule, one board per plan: agent-queue add --plan files every phase on the plan's
# board, so an open phase that names another board's project first ("P1 (independent) binks: ...")
# would land there as this board's row (2026-11-30: the binks and trader cleanup became ar rows).
# Only a project name ending in a colon counts, and only one whose board differs from this one.
own_board=$(project_board "$project")
if [ -n "$own_board" ] && [ -n "${_PLAN_PHASES_AWK:-}" ]; then
  while IFS= read -r ph; do
    w=$(sed -nE 's/^(P[0-9]+[a-z]?[[:space:]]+)?(\([^)]*\)[[:space:]]+)?([[:alnum:]._-]+):.*/\3/p' <<<"$ph" | tr "[:upper:]" "[:lower:]")
    { [ -n "$w" ] && project_known "$w"; } || continue
    b=$(project_board "$w")
    [ -z "$b" ] || [ "$b" = "$own_board" ] ||
      gaps+=("phase \"${ph:0:80}\" changes $w: split it into its own plan on the $b board, under an epic there; a plan files every phase on one board ($own_board)")
  done <<<"$open_phases"
fi

# The doc's Phases rule, each phase S or M: agent-queue add --plan files a phase as one board row, and
# the board's ready check (notes-cli ready.rs) keeps a row sized L or larger off the board, so an L
# phase is split into more phases here (plan mighty-dawn P2, ar-7752). The size is read by the one
# shell reader of the tag (row-tags.sh row_size_set, fleet-states.md `size-tag`).
# shellcheck source=/dev/null
if . "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../.local/lib/row-tags.sh" 2>/dev/null; then
  while IFS= read -r ph; do
    row_size_set "$ph"
    case $SIZE in L | XL) gaps+=("phase \"${ph:0:80}\" is sized $SIZE: split it into phases sized S or M (planning.md Phases)") ;; esac
  done <<<"$open_phases"
fi

# The doc's Chain: rule on waits. An open phase with no marker waits on the one above it (plan_groups dep
# "chain"), so a long plan left unmarked runs as one serial line nobody chose: ar-8003's 29 rows idled
# behind one head row for a week (plan swift-panda P4). Past CHAIN_UNMARKED_MAX open phases every one
# declares its wait: (independent), (after N; needs <result>), or (with N), which joins phase N's item and
# takes its wait. This reads only that a marker is there; whether it parses is marker_error's, below.
CHAIN_UNMARKED_MAX=3 # open phases: the human's bound in that plan; up to 3 a serial default stays short
if [ "$open" -gt "$CHAIN_UNMARKED_MAX" ]; then
  unmarked=$(grep -vE '\((independent([;,][^)]*)?|after [Pp]?[0-9][^)]*|with [0-9]+([;,][^)]*)?)\)' <<<"$open_phases")
  if [ -n "$unmarked" ]; then
    um=$(grep -c . <<<"$unmarked")
    first=$(head -n3 <<<"$unmarked" | cut -c1-60 | sed 's/.*/"&"/' | paste -sd, | sed 's/,/, /g')
    gaps+=("$um of $open open phases declare no wait ($first$([ "$um" -le 3 ] || echo ", ...")): a chain over $CHAIN_UNMARKED_MAX open phases marks every one (independent), (after N; needs <result>) or (with N), so a serial line is chosen, never the default")
  fi
fi

# The phase markers, by the one parser that files phases (marker_error, above).
if [ -n "$phased" ] && tmpd=$(mktemp -d); then
  trap 'rm -rf "$tmpd"' EXIT
  printf '%s\n' "$plan" > "$tmpd/plan.md"
  marker=$(marker_error "$tmpd/plan.md")
  [ -z "$marker" ] || gaps+=("Phases checklist: $marker")
fi

# The doc's Owners: rule. A plan whose ## Changes names code under .local/bin, .local/lib or .local/src
# (the private repo's bin is the same path) needs an `Owners:` line; a line that is there is checked
# either way. A name is a row key or writer file of the Owners table, or a store of the registry, read by
# `fact-owners names`, its one parser; `none:` carries its search. Fails open with no table, no fact-owners or a names that fails (a broken store registry).
fo="$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../../.local/bin/fact-owners"
owners_doc="$HOME/.local/src/docs/fleet-states.md"
if declare -F plan_owners_line >/dev/null && [ -x "$fo" ] && [ -r "$owners_doc" ] &&
  known=$("$fo" names --doc "$owners_doc" 2>/dev/null) && [ -n "$known" ]; then
  touched=$(awk '/^```/ { f = !f; next } !f && /^## / { on = ($0 ~ /^## Changes[[:space:]]*$/); next } !f && on' <<<"$plan" |
    grep -oE '(^|[^[:alnum:]_.-])\.local/(bin|lib|src)(/[^[:space:]`,;:)]*)?([^[:alnum:]_/-]|$)' | sed -E 's/[^[:alnum:]_\/]*$//' | sed -E 's/^[^.]*//' | grep -vE "^\.local/src/docs(/|$)" | head -n1)
  if owners=$(plan_owners_line <<<"$plan"); then
    if [[ "$owners" == none:* ]]; then
      grep -qE '^none:[[:space:]]+rg[[:space:]]+[^[:space:]]' <<<"$owners" ||
        gaps+=("Owners: line says \"$owners\": a none: names the search that found no owner, as \"none: rg <query>\", never free text")
    elif [ -z "$owners" ]; then
      gaps+=("Owners: line is empty: name the Owners-table rows and the stores this plan reads or writes, or \"none: rg <query>\"")
    else
      unknown=$(grep -vxFf <(printf '%s\n' "$known") <<<"$owners" | paste -sd, | sed 's/,/, /g')
      [ -z "$unknown" ] ||
        gaps+=("Owners: line names $unknown, no row key or writer file of the Owners table and no store (fact-owners names lists them): fix the name, or say \"none: rg <query>\"")
    fi
  elif [ -n "$touched" ]; then
    gaps+=("## Changes names $touched but ## Reviewed has no Owners: line: name the Owners-table rows (fleet-states.md) and the stores (stores.json) this change reads or writes, or \"none: rg <query>\" for the search that found none")
  fi
fi

# The doc's Epic: rule (epic_checked, above). The id must be an epic( row on some lab sheet, open
# or closed; a plan with more than one phase is a feature, so its epic is not a standing
# "epic(<system>): <system> to standard" one.
# epic_new_gaps <proposal> -> one gap a line for an `epic: new` (plan_epic_new), before the approval
# files it through notes' one intake path (plan-approved.sh). The shortlist is the CLI's
# own (`similar --epic`, project_tasks/similar.rs shortlist): the rows of both lanes, and the open epics and live
# plans most like it, every id of which the plan names on Overlap:, its review of them.
epic_new_gaps() {
  local t="$1" board sys ids sim short missing rows
  board=$(project_board "$project")
  if ! [[ "$t" =~ ^epic\(([a-z0-9-]+)\):[[:space:]]*[^[:space:]] ]]; then
    echo "epic: new $t is no epic(<system>): <outcome>"; return
  fi
  sys=${BASH_REMATCH[1]}
  grep -qiE '^epic\([^)]*\):.* to standard([[:space:]]+#[^[:space:]]+)*$' <<<"$t" &&
    echo "epic: new $t is a standing \"to standard\" title, which notes and project-stage-check file, never a plan"
  ! grep -qE '(^|[[:space:]])#(urgent|high|normal|low)([[:space:]]|$)' <<<"$t" ||
    echo "epic: new $t carries a priority, which notes refuses on an epic: it ranks as its most urgent open row, so drop the tag"
  if ! ids=$(project-stage-check "$board" --list --json 2>/dev/null | jq -er '.[].id' 2>/dev/null); then
    echo "epic: new: project-stage-check $board --list --json printed no system list, so epic($sys) cannot be checked"
  elif ! grep -qxF -- "$sys" <<<"$ids"; then
    echo "epic: new names epic($sys), no system of $board: one of $(paste -sd, <<<"$ids")$([ -n "$target" ] || echo "; $board is this session's board, so a plan for another project names only that project's rows on Overlap:")"
  fi
  if ! sim=$(notes ptask "$board" similar --epic --json -- "$t" 2>/dev/null) || [ -z "$sim" ] ||
    ! short=$(jq -r 'if type == "array" then .[].id | select(type == "string" and . != "") else error("no list") end' <<<"$sim" 2>/dev/null); then
    echo "epic: new: notes ptask $board similar --epic --json printed no shortlist, so Overlap: cannot be checked against it"; return
  fi
  missing=$(comm -23 <(sort -u <<<"$short" | awk 'NF') <(plan_overlap_ids <<<"$plan"))
  [ -n "$missing" ] || return 0
  # Each missing row inline, its first hit in the CLI's order, so writing Overlap: needs no lookup.
  rows=$(jq -r --arg m "$missing" '($m | split("\n")) as $want | [.[] | select(.id as $i | $want | any(. == $i))]
    | reduce .[] as $h ([]; if any(.[]; .id == $h.id) then . else . + [$h] end)
    | map("\(.id) (\(.owner // .kind), \(.percent)%)" + ((.text // "") | tostring | gsub("\\s+"; " ") | gsub("^ | $"; "")
      | if . == "" then "" elif length > 100 then ": " + .[:100] + "..." else ": " + . end))
    | join("; ")' <<<"$sim" 2>/dev/null) || rows=$(paste -sd' ' <<<"$missing")
  echo "epic: new: Overlap: under ## Reviewed does not name these rows most like it on $board; give each its id there with why it is other work, or put the one that is this work on the epic: line: $rows"
}

if epic_checked; then
  epic=$(_epic_line epic <<<"$plan")
  row='' proposal=''
  [ -z "$epic" ] || row=$(lab_row "$epic" | grep -m1 'epic(')
  [ -n "$epic" ] || proposal=$(plan_epic_new <<<"$plan")
  if [ -n "$proposal" ]; then
    mapfile -t -O "${#gaps[@]}" gaps < <(epic_new_gaps "$proposal")
  elif [ -z "$epic" ]; then
    gaps+=("No epic: <id> line: name the epic this plan serves, or its system's standing \"epic(<system>): <system> to standard\" row, or propose a new one as epic: new epic(<system>): <outcome>")
  elif [ -z "$row" ]; then
    gaps+=("epic: $epic is not an epic( row on any sheet under ~/.notes/lab")
  elif [ -n "$multi" ] && grep -qE 'epic\([^)]*\):[[:space:]]*[^[:space:]]+ to standard([[:space:]]|$)' <<<"$row"; then
    gaps+=("epic: $epic is a standing \"to standard\" epic, and a plan with more than one phase is a feature: propose its own as epic: new epic(<system>): <outcome>")
  fi
fi

[ "${#gaps[@]}" -gt 0 ] || exit 0
reason="plan-standard: ${#gaps[@]} gap(s) for $label. Fix the plan file and call ExitPlanMode again."
for g in "${gaps[@]}"; do reason+=$'\n'"- $g"; done
reason+=$'\n'"Standard: $DOC"
deny "$reason"
