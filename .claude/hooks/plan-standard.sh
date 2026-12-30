#!/usr/bin/env bash
# plan-standard.sh - holds plans to six rules of ~/.local/src/docs/planning.md (Epic and its one board, Phases,
# Chain, Owners, Removes, Rejected), read at the two moments a plan forms, and its phase markers at every later edit:
#   UserPromptSubmit in plan mode: inject those rules.
#   PreToolUse on ExitPlanMode: deny, naming each gap, before the human sees the plan.
#   PreToolUse on Edit, Write or MultiEdit of a plan file: deny an edit that breaks its Phases checklist,
#   or that leaves open a phase already ticked there (a new plan on a used path gets a fresh name).
# The doc's Sections table is the written standard and is not checked here (the human released
# that gate, 2026-11-22). A rule that must be recalled at a trigger does not hold, which is why
# these six are a check. Fails open: a missing doc or an empty plan passes. "plan-standard:"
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
# deny <reason>: the PreToolUse deny.
deny() {
  # gate: hook-plan-standard
  jq -nc --arg r "$1" \
    '{hookSpecificOutput: {hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: $r}}'
  # the one denial record (hooklib.py record), fail-open
  python3 "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/hooklib.py" record "$1" <<<"$INPUT" 2>/dev/null; exit 0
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
  fresh=${edit_path%.md} n=2
  while [ -e "$fresh-$n.md" ]; do n=$((n + 1)); done
  fresh="$fresh-$n.md"
  how="In plan mode, ExitPlanMode shows only this file, so either add the new work as new phases after the landed ones and keep their boxes ticked, or ask the human to start a fresh session (it gets a new plan file)."
  # An edit of a missing file the tool refuses anyway. A Write that makes one at a path done items still
  # name (an archived plan) would have dispatch read the new text's phases by the numbers those items
  # landed (planscan::plan_landed), so it is denied; any other new file has no box to keep.
  if [ ! -e "$edit_path" ]; then
    # shellcheck source=/dev/null
    qdone=$(. "$(dirname "$(realpath "${BASH_SOURCE[0]}")")/../../.local/lib/agent-store.sh" && store_dir queue)/done || exit 0
    [ "$(jq -r '.tool_name' <<<"$INPUT")" = Write ] && [ -d "$qdone" ] \
      && grep -rqF -e "$edit_path" -e "~/${edit_path#"$HOME"/}" "$qdone" 2>/dev/null \
      && deny "plan-standard: done items still name the plan path $edit_path, so dispatch would read a new plan written there as landing their phases (ar-10607). Write it to $fresh."
    exit 0
  fi
  cur=$edit_path
  # The text after the edit: Write's content, or Edit's and MultiEdit's replacements applied in order,
  # matched as literal strings (split/join) as the tools match them.
  after=$(jq -r --rawfile cur "$cur" '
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
  tmpd=$(mktemp -d) || exit 0
  trap 'rm -rf "$tmpd"' EXIT
  printf '%s\n' "$after" > "$tmpd/after.md"
  # A box is ticked only by the close of the item that landed it (agent-queue move done, plantick.rs), so a
  # ticked box is a landed phase. A write that leaves one open or gone would have dispatch read the new
  # text's phase there as landed: what happened when a session wrote a second plan to its one plan file
  # (Claude Code keeps one per session, ar-10607). A box is matched by its `<!-- row:<id> -->`, which
  # dispatch finds it by, so a step inserted above it passes; one with no row mark by its number, as
  # plan_landed places it.
  reopened=$(awk '
    FNR == 1 {file++; n = 0; inp = 0; f = 0}
    /^```/ {f = !f; next}
    f {next}
    /^## / {inp = ($0 ~ /^## Phases[ \t]*$/); next}
    inp && /^[-*] \[[ xX-]\] / {
      n++
      k = match($0, /<!-- row:[^ ]+ -->/) ? substr($0, RSTART, RLENGTH) : "n" n
      if (substr($0, 4, 1) !~ /[xX]/) next
      if (file == 1) {at[++m] = n; key[m] = k} else done[k] = 1
    }
    END {for (i = 1; i <= m; i++) if (!(key[i] in done)) printf "%sP%d", (s++ ? ", " : ""), at[i]}
  ' "$cur" "$tmpd/after.md")
  [ -z "$reopened" ] || deny "plan-standard: the plan at $edit_path has $reopened ticked as landed, and this write leaves those boxes open, so dispatch would read the new text's phases there as landed (ar-10607). If this is a new plan, write it to $fresh. $how If this is the same plan, keep each landed phase's box ticked, and its number when it has no row mark."
  awk '/^```/ {f = !f} !f && /^## Phases[ \t]*$/ {found = 1} END {exit !found}' <<<"$after" || exit 0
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
command -v agent-core >/dev/null 2>&1 || exit 0

cwd=$(jq -r '.cwd // empty' <<<"$INPUT")
[ -n "$cwd" ] || cwd=$PWD
project=$(agent-core project for-path "$cwd")
label=$project

# epic_checked: the Epic: rule applies only to a project with a board (client work is tracked
# elsewhere) on a machine with lab sheets to check the id against (not a fleet worker).
epic_checked() { [ -n "$(agent-core project board "$project")" ] && [ -d "$HOME/.notes/lab" ]; }

if [ "$event" = UserPromptSubmit ]; then
  # Once per session: every later plan-mode prompt would re-send the same text, and the
  # ExitPlanMode check below names any gap anyway.
  tp=$(jq -r '.transcript_path // empty' <<<"$INPUT")
  [ -n "$tp" ] && [ -r "$tp" ] && grep -qF "Plan standard for $label." "$tp" && exit 0
  # A rule's "Why:" history is for editing the doc; the deny below names any gap.
  rules=$(grep -E '^(Chain|Phases|Owners|Removes|Rejected): ' "$DOC")
  ! epic_checked || rules+=$'\n'$(grep -E '^Epic: ' "$DOC")
  rules=$(sed -E 's/ Why: .*//' <<<"$rules")
  # The Overlap: shortlist the ExitPlanMode check holds an `epic: new` plan to, as far as the prompt
  # can tell: shown here the session reads it before it writes the plan, not first in the denial
  # (ar-8073). Fails open: no notes or an empty shortlist adds nothing.
  NEAR_TIMEOUT=5 # seconds: a stuck notes must not hold the prompt
  if epic_checked && command -v notes >/dev/null 2>&1; then
    board=$(agent-core project board "$project")
    q=$(jq -r '.prompt // empty' <<<"$INPUT" | tr -s '[:space:]' ' ' | cut -c1-300)
    near=''
    [ -z "${q// /}" ] || near=$(timeout "$NEAR_TIMEOUT" notes ptask "$board" similar --epic --json -- "$q" 2>/dev/null |
      jq -r '[.[]? | select(.id | type == "string" and . != "")] | .[:8][]
        | "- \(.id) (\(.owner // .kind), \(.percent // 0)%)" + ((.text // "") | tostring | gsub("\\s+"; " ") | if . == "" then "" else ": " + .[:100] end)' 2>/dev/null)
    [ -z "$near" ] || rules+=$'\n'"The $board rows, epics and plans closest to this prompt (the top 8; the check names every id of the shortlist for your epic title, on the board your plan's rows name, so for an epic: new run notes ptask <board> similar --epic -- \"<your epic title>\" first):"$'\n'"$near"
  fi
  jq -nc --arg c "Plan standard for $label. ExitPlanMode is denied unless the plan meets these rules:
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
multi=''
# The checklist is read by the queue's own parser (plan_phase_list, plan_phases), which takes a file: the plan goes
# to a scratch file for the two reads. Without the parser (the lib or its binary missing) the stricter old rule stands.
counts='' parsed=''
if declare -F plan_phase_list >/dev/null && declare -F _pp_store >/dev/null && [ -x "${_PP_AQ:-}" ]; then
  pf=$(mktemp) && printf '%s\n' "$unfenced" >"$pf"
  # plan_phases hides a failed call as "no checklist", so the hook asks the store itself: parsed only on a count line.
  counts=$(_pp_store plan-phases -- "$pf" 2>/dev/null) || counts=''
  if [[ "$counts" == *$'\t'*$'\t'* ]]; then
    list=$(_pp_store plan-phase-list -- "$pf" 2>/dev/null) || list=''
    if [[ "$list" == '['* ]]; then   # both reads answered, or neither counts
      open_phases=$(jq -r '.[] | select(.state == "open") | .name' <<<"$list")
      [ "$(cut -f2 <<<"$counts")" -gt 1 ] 2>/dev/null && multi=1
      parsed=1
    fi
  fi
  rm -f "$pf"
fi
if [ -z "${parsed-}" ]; then
  parsed='' multi=$phased   # no parser, or a stale binary: the stricter old rule, never a silent pass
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
own_board=$(agent-core project board "$project")
if [ -n "$own_board" ] && [ -n "$parsed" ]; then
  while IFS= read -r ph; do
    w=$(sed -nE 's/^(P[0-9]+[a-z]?[[:space:]]+)?(\([^)]*\)[[:space:]]+)?([[:alnum:]._-]+):.*/\3/p' <<<"$ph" | tr "[:upper:]" "[:lower:]")
    { [ -n "$w" ] && agent-core project known "$w"; } || continue
    b=$(agent-core project board "$w")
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

# The doc's Removes: rule, Subtract First at plan time: `## Changes` carries a `Removes:` line, the items
# the plan deletes or `none: <why>`. The label opens a line or a bullet, or follows a sentence; one in a
# code fence, or itself inside backticks, is prose about the rule, not the line. A backticked span in the
# value is a named item (`foo.sh`), and a bare label takes the bullet on the next line as its value.
# Each value prints as "R:<value>", so a label with no value still counts as a line.
plan_section() { awk -v h="$1" '/^```/ { f = !f; next } !f && /^## / { sub(/[[:space:]]+$/, ""); on = ($0 == "## " h); next } !f && on'; }
labelled() { # labelled <label>: the "R:<value>" lines of a section on stdin
  sed -E 's/`[^`]*`/x/g' | awk -v label="$1" '
    pend && /^[[:space:]]*$/ { next }
    pend { pend = 0; if (sub(/^[[:space:]]*[-*+][[:space:]]+/, "")) { print "R:" $0; next } print "R:" }
    match($0, "(^[[:space:]]*([-*+][[:space:]]+)?|[.;][[:space:]]+)[*_]*" label "[*_]*:") {
      v = substr($0, RSTART + RLENGTH); sub(/^[*_]*[[:space:]]*/, "", v); sub(/[[:space:]]+$/, "", v)
      if (v == "") pend = 1; else print "R:" v
    }
    END { if (pend) print "R:" }'
}
changes=$(plan_section Changes <<<"$plan")
removes=$(labelled Removes <<<"$changes")
removes_gap() {
  local r why
  [ -n "$removes" ] || { echo "## Changes has no Removes: line: name what this plan deletes (the files, functions or paths it replaces), or write Removes: none: <why nothing goes>"; return; }
  while IFS= read -r r; do
    r=${r#R:}
    [ -n "$r" ] || continue
    if grep -qiE '^(none|nothing|n/a|-+)([^[:alnum:]]|$)' <<<"$r"; then
      # The reason follows the none word and its separator (":", "," or "-"), in any case.
      why=$(tr '[:upper:]' '[:lower:]' <<<"$r" | sed -nE 's#^(none|nothing|n/a)[[:space:]]*[:,-][[:space:]]*##p')
      [ "$(wc -w <<<"$why")" -lt 3 ] || return 0
    else
      return 0
    fi
  done <<<"$removes"
  r=$(head -n1 <<<"$removes"); r=${r#R:}
  if [ -z "$r" ]; then
    echo "Removes: line is empty: name what this plan deletes, or give the reason nothing goes as Removes: none: <why>, a few words"
  else
    echo "Removes: line says \"${r:0:80}\": name what this plan deletes, or give the reason nothing goes as Removes: none: <why>, a few words"
  fi
}
rm_gap=$(removes_gap)
[ -z "$rm_gap" ] || gaps+=("$rm_gap")

# The script-tree paths ## Changes names (its docs excepted): the Owners: rule reads the first, the Rejected: rule
# the first that is no docs or data file.
touched_all=$(grep -oE '(^|[^[:alnum:]_.-])\.local/(bin|lib|src)(/[^[:space:]`,;:)]*)?([^[:alnum:]_/-]|$)' <<<"$changes" |
  sed -E 's/[^[:alnum:]_\/]*$//; s/^[^.]*//' | grep -vE "^\.local/src/docs(/|$)")
touched=$(head -n1 <<<"$touched_all")

# The doc's Rejected: rule: a plan that changes code names, under ## Approach, the easier option it turned
# down, so the human sees a shortcut before approving it. A few words, never `none`.
code=$(grep -vE '/docs(/|$)|\.(md|txt|json|jsonl|toml|conf|ya?ml|lock|list|svg)$' <<<"$touched_all" | head -n1)
code_ext='sh|bash|zsh|fish|bats|ps1|py|rs|tsx?|jsx?|[cm]js|[cm]ts|vue|svelte|cs|c|cc|cpp|h|hpp|java|kt|swift|go|rb|php|gd|lua|sql'
# Else a file with a code extension, or a script with none, by its place: under a scripts or .githooks directory.
code=${code:-$(grep -oE "[[:alnum:]_./~*-]+\.($code_ext)([^[:alnum:]_]|\$)|(^|[^[:alnum:]_-])(\.githooks|scripts)/[[:alnum:]_/-]*[[:alnum:]_]([^[:alnum:]_./-]|\.[[:space:]]|\.?\$)" <<<"$changes" | sed -E 's/[^[:alnum:]_]+$//; s/^[^[:alnum:]_.~*\/-]+//' | head -n1)}
if [ -n "$code" ] && ! plan_section Approach <<<"$plan" | labelled Rejected | sed 's/^R://' |
  grep -viE '^(none|nothing|n/a|-+)([^[:alnum:]]|$)' | awk 'NF >= 3 { ok = 1 } END { exit !ok }'; then
  gaps+=("## Changes names $code but ## Approach has no filled Rejected: line: name the easiest fix and what it leaves broken, or, when this plan is the smaller option, the fuller design and why not")
fi

# The doc's Phases rule, a phase that replaces something deletes what it replaces: an open phase that
# keeps an old path alive (a wrapper, shim, compat layer, fallback, "keep the old", "for now", a depth
# band) is denied unless it names the caller that still needs it and the open phase that deletes it,
# "(wrapper for <caller>, deleted in P<n>)". A delete or a negation in the three words before it ("drop the
# shim", "no fallback"), or a passive one right after it ("the wrapper is deleted"), removes the path, so it
# passes. Read outside backticks and quotes.
keep_re='(wrappers?|shims?|compat(ibility)?|fall(s|ing)?[ -]?backs?|keep(s|ing)? the old|for now|depth band|depth[ -]?[0-9]+)'
gone_re='(^|[^[:alpha:]])(delete[sd]?|deleting|remove[sd]?|removing|drop(s|ped|ping)?|retire[sd]?|retiring|kill(s|ed|ing)?|cut(s|ting)?|goes|gone|no|without|never|replaces?|replacing)([^[:alpha:]]|$)'
gone_after='[[:space:]]+((is|are|gets?|being)[[:space:]]+)?(deleted|removed|dropped|retired|gone|goes)'
open_labels=$(sed -nE 's/^(P[0-9]+[a-z]?)[[:space:]].*/\1/p' <<<"$open_phases")
while IFS= read -r ph; do
  [ -n "$ph" ] || continue
  rest=$(sed -E 's/`[^`]*`//g; s/"[^"]*"//g' <<<"$ph")
  own=$(sed -nE 's/^(P[0-9]+[a-z]?)[[:space:]].*/\1/p' <<<"$ph")
  # Each "(... for <caller>, deleted in P<n>)" names an open phase of this plan, not this one; it is
  # then taken out, and what is left is read for a kept path.
  bad=''
  while read -r n; do
    [ -n "$n" ] || continue
    if [ "$n" = "$own" ] || ! grep -qxF -- "$n" <<<"$open_labels"; then bad=$n; break; fi
  done < <(grep -oE '\([^()]*[^[:alpha:]]for [^,()]+,[[:space:]]*deleted in P[0-9]+[a-z]?\)' <<<"$rest" | sed -E 's/.*deleted in (P[0-9]+[a-z]?)\)$/\1/')
  if [ -n "$bad" ]; then
    gaps+=("phase \"${ph:0:80}\" says its old path is deleted in $bad, which is $([ "$bad" = "$own" ] && echo "this phase" || echo "no open phase of this plan"): name the open phase that deletes it (planning.md Phases)")
    continue
  fi
  rest=$(sed -E 's/\([^()]*[^[:alpha:]]for [^,()]+,[[:space:]]*deleted in P[0-9]+[a-z]?\)//g; s/deleted in P[0-9]+[a-z]?//g' <<<"$rest")
  kept=''
  while IFS= read -r m; do
    [ -n "$m" ] || continue
    grep -qiE "$gone_re" <<<"$m" || { kept=$m; break; }
  done < <(grep -oiE "([[:alnum:]'/-]+[^[:alnum:]]+){0,3}$keep_re($gone_after|[^[:alpha:]]|\$)" <<<"$rest")
  kept=$(sed -E 's/[^[:alnum:]]+$//' <<<"$kept")
  [ -z "$kept" ] ||
    gaps+=("phase \"${ph:0:80}\" keeps an old path alive (\"$kept\"): a phase that replaces something deletes what it replaces, cut per caller or verb (planning.md Phases); if a caller still needs it, name that caller and the open phase that deletes it as (wrapper for <caller>, deleted in P<n>)")
done <<<"$open_phases"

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
  board=$(agent-core project board "$project")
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
  [ -z "$epic" ] || row=$(grep -rhE --include='*.md' "[[:space:]]id:$epic([[:space:]]|-->)" "$HOME/.notes/lab" 2>/dev/null | grep -m1 'epic(')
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
# Rust or bash: Rust: plan phase reads and the plan hooks' decisions over the plan store | carried by: outbox: the plan hooks and plan-phases.sh in Rust | system: dispatch
