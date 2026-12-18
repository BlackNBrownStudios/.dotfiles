# shellcheck shell=bash
# This file is SOURCED, never executed. One reader for a plan's `## Phases` checklist, used by
# fleet-sessions (live sessions), fleet-dispatch (plans whose session has gone) and regen-anchor (Active plans).

# The plan store: `_live/` holds every session's plan (`~/.claude/plans` links there), `<project>/` each project's.
# shellcheck source=agent-store.sh
declare -F store_dir >/dev/null || . "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/agent-store.sh"
# plan_store_ready -> PLAN_STORE and _PP_DISPATCH set, or 2, naming why. Tried quietly at load (once a load,
# not per plan: plan_carried runs once each plan in a reconcile pass) and loudly by each
# reader: fleet-dispatch's worker verbs load this on an ssh PATH with no jq (the fleet-agent image smoke).
plan_store_ready() {
  local d
  [ -n "${PLAN_STORE-}" ] || { d=$(store_dir plans --write) || return 2; PLAN_STORE=$d; }
  [ -n "${_PP_DISPATCH-}" ] || { d=$(store_dir dispatch) || return 2; _PP_DISPATCH=$d; }
}
plan_store_ready 2>/dev/null || true

# The one parse of the checklist: `- [x]` landed and `- [-]` deferred count as done, `- [ ]`
# does not. Only unindented items are phases; an indented item is a step inside one.
# mode=count prints "done \t total \t first unchecked"; mode=list prints "state \t name" per
# phase in file order, state one of done, deferred, open. With sup=1 (a superseded plan, plan_superseded)
# an unchecked phase is another plan's now: it counts as done, and lists as deferred.
# With multi=1, list reads many files and leads each line with "file \t"; supf names a file listing the
# superseded ones (sup per file), so one pass reads every plan (epic_plans).
# Twin: .local/src/fleet/src/plans.rs reads the same checklist for fleet-sessions; change both together.
_PLAN_PHASES_AWK='
  BEGIN { if (supf != "") while ((getline l < supf) > 0) S[l] = 1 }
  FNR == 1 { inp = 0; pre = (multi ? FILENAME "\t" : ""); if (supf != "") sup = (FILENAME in S) }
  /^## / { inp = ($0 ~ /^## Phases([[:space:]]|$)/); next }
  !inp { next }
  /^[-*] \[[xX-]\] / {
    d++; t++
    if (mode == "list") { n = $0; st = (n ~ /^[-*] \[-\] / ? "deferred" : "done")
      sub(/^[-*] \[[xX-]\] /, "", n); gsub(/\t/, " ", n); printf "%s%s\t%s\n", pre, st, n }
    next
  }
  /^[-*] \[ \] / {
    t++; n = $0; sub(/^[-*] \[ \] /, "", n); gsub(/\t/, " ", n)
    if (sup) { d++; if (mode == "list") printf "%sdeferred\t%s\n", pre, n; next }
    if (mode == "list") printf "%sopen\t%s\n", pre, n
    if (nx == "") nx = n
  }
  END { if (mode == "count" && t) printf "%d\t%d\t%s\n", d, t, (nx == "" ? "-" : nx) }'

# plan_phases <plan file> -> "done \t total \t first unchecked". A missing file, no such
# section, or a section with no checklist lines prints "- \t - \t -". A superseded plan reports every
# phase done (_plan_sup): every reader of the checklist inherits that, none checks for it itself.
plan_phases() {
  local out=""
  [ -f "$1" ] && out="$(awk -v mode=count -v sup="$(_plan_sup "$1")" "$_PLAN_PHASES_AWK" "$1")"
  if [ -n "$out" ]; then printf '%s\n' "$out"; else printf -- '-\t-\t-\n'; fi
}

# plan_has_open_phase <plan file> -> succeeds when a phase of the plan is unchecked; a plan with no `## Phases`
# checklist (or no file) has none. plans_orphaned asks it; whether a plan is live work at all is plan_open.
plan_has_open_phase() {
  plan_phases "$1" | awk -F'\t' '$1 != "-" && $1 < $2 { ok = 1 } END { exit !ok }'
}

# plan_superseded <plan file> -> succeeds when the first line under its `# ` title says `Superseded by`
# (`~/.local/src/docs/planning.md`, Phases), in any case: its open phases are another plan's now.
# _PLAN_SUP_AWK prints each superseded file of those it reads, so one pass judges many (epic_plans).
# Twin: .local/src/fleet/src/plans.rs reads the same superseded line for fleet-sessions; change both together.
_PLAN_SUP_AWK='FNR == 1 { t = 0; seen = 0 } seen { next } !t { t = /^# /; next } /^[[:space:]]*$/ { next }
  { seen = 1; if (tolower($0) ~ /^[>*_ ]*superseded by/) print FILENAME }'
plan_superseded() {
  [ -f "$1" ] && [ -n "$(awk "$_PLAN_SUP_AWK" "$1")" ]
}

# plan_left <plan file> -> how many phases are not done yet (0 once all are, and for a superseded plan), or
# "-" with no checklist: the one "all phases done" test, `[ "$(plan_left "$f")" = 0 ]`.
plan_left() {
  local d t
  IFS=$'\t' read -r d t _ < <(plan_phases "$1")
  if [ "$t" = - ]; then echo -; else echo $((t - d)); fi
}

# _plan_sup <plan file> -> 1 for a superseded plan, else 0: the awk's sup flag.
_plan_sup() { if plan_superseded "$1"; then echo 1; else echo 0; fi; }

# plan_open <plan file> -> succeeds while the plan is live work: a file, not superseded, and a phase still
# unchecked, or no checklist and no `## Results` yet (a single-change plan gets one when it lands). A
# pointer stub is judged as the plan it names (plan_pointer).
plan_open() {
  local f p
  f=$(plan_canon "$1")
  [ -f "$f" ] && ! plan_superseded "$f" || return 1
  p=$(plan_phases "$f")
  case "$p" in
    -*) ! grep -qi '^## results' "$f" ;;
    *) awk -F'\t' '{ exit !($1 < $2) }' <<<"$p" ;;
  esac
}

# plan_phase_key <plan file> -> its checklist's phase names, one line each, without the PR numbers a
# landed tick appends (` (#2651)`, ` (o/r#5, #6)`), so a copy and the plan it was copied from have one
# key however far each is ticked; nothing for a plan with fewer than two phases, too little to tell
# two plans apart.
# Twin: .local/src/fleet/src/plans.rs reads the same phase key for fleet-sessions; change both together.
plan_phase_key() {
  [ -f "$1" ] || return 0
  awk -v mode=list -v sup=0 "$_PLAN_PHASES_AWK" "$1" | cut -f2- \
    | sed -E 's/([[:space:]]*\([^()]*#[0-9]+[^()]*\))+[[:space:]]*$//' | awk '{ k[NR] = $0 } END { if (NR >= 2) for (i = 1; i <= NR; i++) print k[i] }'
}

# A jq def: does this queue item (agent-queue list --json) carry phases of plan $p? By file name,
# since a plan is read from ~/.claude*/plans/ and its cache in ~/.agent/plans/<project>/: its
# `plan:` field (agent-queue add --plan), or a task that names the plan's file (queued by hand). A canary
# replays a landed phase's task word for word and owns no phase, so its task never names the plan
# (a canary is filed with no `plan:` field, so that branch needs no guard).
# names_plan and holds_plan have a Rust copy in .local/src/fleet/src/queue/owners.rs (Item::names_plan, holds_phase) until
# P7 and P47 of plesa-wlak-me-through-expressive-hamster port these readers: change both together.
# plan_names and names_base split names_plan in two, so a caller that tests many plans against many items makes
# each item's keys once (epics_json's join, ar-8853).
# shellcheck disable=SC2016,SC2034  # literal jq; read by the scripts that source this file
PLAN_ITEMS_JQ='def replay: (.from // "") == "canary";
  def plan_names: {b: ((.plan // "") | split("/") | last), t: (if replay then "" else (.task // "") end)};
  def names_base($b): .b == $b or (.t | contains("/" + $b));
  def names_plan($p): plan_names | names_base($p | split("/") | last);
  def holds_plan($p): ($p | split("/") | last) as $b
  | (((.plan // "") | split("/") | last) == $b)
    or ((replay | not) and ([(.task // "") | match("(?i)\\bphases? [^\\s:,]+(?: and [^\\s:,]+)* of (the plan )?([~/][^\\n]*)"; "g").captures[1].string
         | (index("/" + $b)) as $i | select($i != null and (.[:$i] | test("[:;] |\\.md ") | not))] | length > 0));
  def holds_any_plan: ((.plan // "") != "")
    or ((replay | not) and ((.task // "") | test("(?i)\\bphases? [^\\s:,]+(?: and [^\\s:,]+)* of (the plan )?[~/]")));'
# A jq def, the one rule for who owns a started board row, read by fleet-dispatch's orphan pass and fleet-bench's
# board_orphan_started so the two agree (ar-6517): an item of $items (active items plus plan_gated_rows) of its owner
# names it as its `row` or the board:<project>:<id> it came from, or in its `takes` (either owner); or it is a plan
# row (row_plan, the jq form of plan_row_plan) whose plan an item names, closed by agent-land with the last phase.
# shellcheck disable=SC2016,SC2034  # literal jq; read by the scripts that source this file
ROW_OWNED_JQ="$PLAN_ITEMS_JQ"'def row_plan: (.details // []) | if type == "array" then join(" ") else tostring end
  | capture("Run the open phases of the approved plan (?<p>/.+?[.]md) in order") | .p;
  def row_owned($items): "\(.project):\(.id // (.text // "" | ascii_downcase))" as $k | .owner as $l | (first(row_plan) // null) as $p
  | any($items[]; ((.owner // "agent") == $l and ((.row // ((.from // "") | select(startswith("board:")) | ltrimstr("board:"))) // "") == $k)
      or any(.takes // "" | if type == "array" then .[] else tostring | split(" ")[] end; . == $k)
      or ($p != null and names_plan($p)));'
# holds_plan (above): does the item hold phases of plan $p for a session reading its own plan's open
# phases? Its `plan:` field, or a task whose "Phase N of <plan path>" names a phase of this plan. A task
# that only cites the path (a bug report quoting it, "Execute <plan>", "start from the running plan"), or
# mentions a phase elsewhere in its text, holds none: 2026-11-05 hub/dotfiles:5 read DONE with P7a and
# P7c open because such an item cited its plan (ar-288). The plural ("Phases 2 and 3 of
# the plan ...") is a phase promoted from its row, add_plan's brief under the row title (owners.rs holds_phase).
# holds_any_plan: true of every item holds_plan is true of for some plan (its test without the file name), so
# fleet-sessions keeps only those once a pass and runs holds_plan per row on them alone (ar-8333). A prefilter
# with no Rust copy: widen it with holds_plan.

# A jq def, the one test of an urgent or high chain successor: a queue item with an `after:` key that is a plan
# phase (a `plan:` line or a phase brief, agent-queue's PHASE_BRIEF_RE) or a `validate` item, the jq form of
# agent-queue's stack_dependent (src/queue/hold.rs). It is the next step of work already started, and chain-lag times its handoff
# (chain_handoff_p90_max). Read by agent-queue's ORDER (first in its tier) and fleet-dispatch's SHARE_JQ (the
# `chain` share door) and fleet-dispatch pass_order, so the order and the gates agree on which items they are (ar-4436).
# shellcheck disable=SC2016,SC2034  # literal jq; read by the scripts that source this file
CHAIN_JQ='def chain_high: (.after // "") != "" and ((.priority // "") | test("^(urgent|high)$"))
  and ((.plan // "") != "" or ((.tags // "") | if type == "array" then join(" ") else tostring end | " \(.) " | contains(" validate "))
    or ((.task // "") | test("(^|\\s)Phases? [0-9]+( and [0-9]+)* of the plan /[^:]+\\.md:")));'

# A jq def, the one test of a board row that waits on a gate (a `notes board --json` row with an after/, at/, ask/, pr/,
# hold/, rbw/, nightly/ or outbox/ tag), read by plan_gated_rows and fleet-sessions' gated_row_owner.
# BOARD_GATED_RE is the tag ERE itself, which fleet-sessions' Rust core (src/sessions/handed.rs) is handed.
# shellcheck disable=SC2034  # read by the scripts that source this file
BOARD_GATED_RE='^(after|at|ask|pr|hold|rbw|nightly|outbox)/'
# shellcheck disable=SC2016,SC2034  # literal jq; read by the scripts that source this file
BOARD_GATED_JQ='def gated: any(.tags[]?; test("'"$BOARD_GATED_RE"'"));'

# plan_gated_rows -> each open board row that waits on a gate (BOARD_GATED_JQ), one
# queue-item-shaped JSON line ({slug: the row id, task: its brief}) for PLAN_ITEMS_JQ: agent-queue add --plan
# files a phase whose wait is not met on its row, its brief naming the plan, so the row holds that phase as
# a queued item did. Nothing when the board cannot be read. Why: a phase that waits on a row id is a row, not an item (ar-3121).
# [<board json>]: a `notes board --json` feed the caller already read, instead of reading it again.
plan_gated_rows() {
  { if [ $# -gt 0 ]; then printf '%s\n' "$1"; else notes board --json 2>/dev/null; fi; } | jq -c "$BOARD_GATED_JQ"'.rows[]? | select(.state == "open")
    | select(gated)
    | {slug: .id, task: ((.details // []) | if type == "array" then join("\n") else tostring end)}' 2>/dev/null || true
}

# plan_whole_rows [<board json>] -> each open board row agent-queue add --plan filed for a whole plan (its brief
# is the plan_row_task sentence), one {slug: the row id, plan: the path} line for PLAN_ITEMS_JQ: dispatch
# promotes the row into the plan's chain, so until then the row holds every open phase of that plan, as
# the chain's items will. A session that queued its plan from a dispatched run (one-shot step 1a) read
# WORKING while its row waited (ar-5445). Nothing when the board cannot be read.
plan_whole_rows() {
  { if [ $# -gt 0 ]; then printf '%s\n' "$1"; else notes board --json 2>/dev/null; fi; } | jq -c "$ROW_OWNED_JQ"'.rows[]? | select(.state == "open")
    | {slug: .id, plan: first(row_plan)}' 2>/dev/null || true
}

# plan_pointer <plan file> -> "<canonical plan path> TAB <N>" when the file is a pointer stub, whose
# opening lines say `Phase N of <path>.md` (a phase plan agent-queue wrote into ~/.claude*/plans/),
# and that plan exists; else nothing. The queue items name the canonical plan, not the stub, and
# hold its phase numbers, so a stub's open phase is the canonical's phase N. 2026-11-14: three
# sessions with a stub read LANDED, next phase, while their phases were queue items.
plan_pointer() {
  [ -f "$1" ] || return 0
  local path n
  # A stub is short (agent-queue writes about ten lines); a longer plan that opens the same way is its own.
  [ "$(wc -l <"$1")" -le 40 ] || return 0
  IFS=$'\t' read -r n path < <(awk 'NR <= 8' "$1" | sed -nE '/^Phase ([0-9]+) of ((~|\/)[^(:]*\.md).*$/{s//\1\t\2/p;q;}')
  [ -n "${path:-}" ] || return 0
  path="${path/#\~/$HOME}"
  [ -f "$path" ] || return 0
  printf '%s\t%s\n' "$(realpath -q -- "$path" || printf '%s' "$path")" "$((10#$n))"
}

# plan_canon <plan file> -> the plan a pointer stub names (plan_pointer), else the file itself.
plan_canon() {
  local canon
  IFS=$'\t' read -r canon _ < <(plan_pointer "$1") || true
  printf '%s\n' "${canon:-$1}"
}

# _md_path <text> <ERE> -> the shortest start of <text> that ends in ".md" with <ERE> matching right after it; rc 1
# with none. Shortest, so a directory with a space in it still reads and a later ".md" in the line is never taken.
_md_path() {
  local s=$1 i=0 pre
  while [[ "${s:i}" == *.md* ]]; do
    pre=${s:i}; pre=${pre%%.md*}; i=$((i + ${#pre} + 3))
    [[ "${s:i}" =~ ^($2) ]] && { printf '%s\n' "${s:0:i}"; return 0; }
  done
  return 1
}

# task_plan_phases <text> -> "<plan path> TAB <N>[ <M>...]" for the plan phases a task or row brief says it runs, one
# plan a line: a first line opening "P6 of <plan>" or "Phase 6 of the plan <plan>", or carrying "Plan: <plan> phase P3";
# else each line opening "Phase 6 of the plan <plan>" or "Phases 6 and 7 of the plan <plan>" (add_plan's brief, and the
# line add --plan writes on a phase's board row). A follow-up that cites a phase inside a line is not that phase. The
# one parse of that brief: plan_landed and agent-land's landed_phases read it; fleet's owners.rs task_plan_phase is
# its Rust twin. A path is as written (a leading ~ unexpanded).
task_plan_phases() {
  local first=${1%%$'\n'*} line p n end='[.,;:) ]|$'
  if [[ "$first" =~ ^(Phase |P)([0-9]+)\ of\ (the\ plan\ )?(.*)$ ]]; then
    n=${BASH_REMATCH[2]}
    p=$(_md_path "${BASH_REMATCH[4]}" "$end") && { printf '%s\t%s\n' "$p" "$((10#$n))"; return 0; }
  fi
  if [[ "$first" == *"Plan: "* ]]; then
    line=${first#*Plan: }
    if p=$(_md_path "$line" ' phase P?[0-9]+') && [[ "${line:${#p}}" =~ ^\ phase\ P?([0-9]+) ]]; then
      printf '%s\t%s\n' "$p" "$((10#${BASH_REMATCH[1]}))"; return 0
    fi
  fi
  while IFS= read -r line; do
    [[ "$line" =~ ^Phases?\ ([0-9]+(\ and\ [0-9]+)*)\ of\ the\ plan\ (.*)$ ]] || continue
    n=${BASH_REMATCH[1]// and / }
    p=$(_md_path "${BASH_REMATCH[3]}" "$end") && printf '%s\t%s\n' "$p" "$n"
  done <<<"$1"
  return 0   # a brief line with no .md path is no phase, never a failed parse (set -e callers)
}

# plan_session_phases <plan file> -> plan_phase_list of the phases the session on this plan works: the
# file's own, or for a pointer stub only the canonical plan's phase N (the stub owns no checklist).
plan_session_phases() {
  local tgt n
  IFS=$'\t' read -r tgt n < <(plan_pointer "$1") || true
  if [ -z "${tgt:-}" ]; then plan_phase_list "$1"; return; fi
  # bounded: a number, flag or timestamp
  plan_phase_list "$tgt" | jq -c --argjson n "$n" 'if $n < 1 then [] else [first(.[] | select(.n == $n)) // empty] end'
}

# plan_epic <plan file> -> the `<code>-<N>` of the plan's lowercase `epic:` line, or nothing. An
# `epic: new` proposal reads as the epic inbox-triage filed or joined it to (plan_epic_verdict), and
# as nothing while it waits or once it was dropped. epic_plans applies the same rule to many plans at once.
plan_epic() {
  local id v
  id=$(_epic_line epic "$1")
  if [ -n "$id" ]; then printf '%s\n' "$id"; return 0; fi
  v=$(plan_epic_verdict "$1")
  [[ "$v" != "epic "* ]] || printf '%s\n' "${v#epic }"
}

# plan_epic_new [<plan file>] -> the epic a plan proposes on its `epic: new epic(<system>): <outcome>`
# line (planning.md, Epic:), outside code fences, or nothing. Reads stdin with no file:
# plan-standard.sh holds the plan as text.
plan_epic_new() {
  [ $# -eq 0 ] || [ -f "$1" ] || return 0
  awk '/^```/ { f = !f; next } !f && /^epic:[[:space:]]*new[[:space:]]+epic\(/ {
    sub(/^epic:[[:space:]]*new[[:space:]]+/, ""); sub(/[[:space:]]+$/, ""); print; exit }' "$@"
}

# plan_overlap_ids [<plan file>] -> each row id on the `Overlap:` line of the plan's `## Reviewed` and the
# lines under it, up to the next label (`Existing:`, any capitalized word and a colon) or heading. An
# `epic: new` names every row of its shortlist there (plan-standard.sh). Reads stdin with no file.
plan_overlap_ids() {
  [ $# -eq 0 ] || [ -f "$1" ] || return 0
  awk '/^```/ { f = !f; next } f { next }
    /^## / { inr = ($0 ~ /^## Reviewed([[:space:]]|$)/); on = 0; next }
    !inr { next }
    { lab = $0; sub(/^[[:space:]]*([-*][[:space:]]+)?(\*\*)?/, "", lab)
      if (lab ~ /^Overlap:/) on = 1; else if (lab ~ /^[A-Z][A-Za-z ]*:/) on = 0 }
    on' "$@" | grep -oE '\b[a-z][a-z0-9]*-[0-9]+\b' | sort -u
}

# plan_owners_line [<plan file>] -> the plan's `Owners:` line under `## Reviewed` (planning.md, Owners:), its
# continuation lines joined: `none: <search>` when it says none, else each name on it, one a line, backticks
# stripped, split on commas and spaces. Status 1 when the plan has no such line (an empty one prints nothing, status 0). The names are checked against
# `fact-owners names`. Reads stdin with no file.
plan_owners_line() {
  [ $# -eq 0 ] || [ -f "$1" ] || return 1
  local txt
  txt=$(awk '/^```/ { f = !f; next } f { next }
    /^## / { inr = ($0 ~ /^## Reviewed([[:space:]]|$)/); on = 0; next }
    !inr { next }
    { lab = $0; sub(/^[[:space:]]*([-*][[:space:]]+)?(\*\*)?/, "", lab)
      if (lab ~ /^Owners:/) { on = 1; got = 1; sub(/^Owners:(\*\*)?[[:space:]]*/, "", lab); line = lab; next }
      if (lab ~ /^[A-Z][A-Za-z ]*:/) on = 0 }
    on && !NF { on = 0 }
    on { line = line " " $0 }
    END { if (got) print "x " line }' "$@") || return 1
  [ -n "$txt" ] || return 1
  txt=$(sed -E 's/^x //; s/`//g; s/^[[:space:]]+//; s/[[:space:]]+$//' <<<"$txt")
  if [[ "$txt" == none:* ]]; then printf '%s\n' "$txt"; return 0; fi
  tr ', ' '\n\n' <<<"${txt%.}" | awk 'NF'
}

# plan_project [<plan file>] -> the project whose rows the plan names: the id on its `epic: <id>` line,
# else, for an `epic: new` proposal, the ids on its Overlap: line, each read by its code (project_of_code,
# so the caller has sourced project-name.sh). Overlap counts only there, because elsewhere it lists other
# work. Nothing when it names no known id, or ids of more than one project: the caller then takes the
# session's cwd. Why: a dotfiles session planning dodginballs work was checked on the agent-runtime
# board (ar-5288). Reads stdin with no file.
plan_project() {
  [ $# -eq 0 ] || [ -f "$1" ] || return 0
  local text ids p
  text=$(cat "$@")
  ids=$(_epic_line epic <<<"$text")
  [ -n "$ids" ] || [ -z "$(plan_epic_new <<<"$text")" ] || ids=$(plan_overlap_ids <<<"$text")
  [ -n "$ids" ] || return 0
  p=$(while read -r id; do project_of_code "${id%-*}"; done <<<"$ids" | grep -v '^$' | sort -u)
  [ -n "$p" ] && [ "$(wc -l <<<"$p")" -eq 1 ] && printf '%s\n' "$p"
  return 0
}

# plan_epic_tag <plan file>... -> `#plan/<slug>` for each, one a line: the tag plan-approved.sh puts on a proposal
# and plan_epic_verdict finds its verdict by. No fork, as plan_epic_verdicts tags dozens of plans a read.
plan_epic_tag() { local f b; for f; do b=${f##*/}; printf '#plan/%s\n' "${b%.md}"; done; }

# plan_epic_verdict <plan file> -> where its `epic: new` proposal stands, newest verdict first: "epic <id>" once
# the epic is filed or joined (read from the board, see plan_epic_board), "dropped <why>" once triage dropped it,
# "pending" while its line waits, "none" when nothing was proposed, "unknown" when the record could not be read
# (notes missing or failing; with --json, nothing matched is an empty stream and exit 0, ingest.rs trace()). The
# last three come from the chain event log of the tag the approval put on it (`notes log --trace '#plan/<slug>'`,
# plan-approved.sh), which only the machine that ran inbox-triage holds. Nothing for a plan with no `epic: new` line.
plan_epic_verdict() { plan_epic_verdicts "$1" | cut -f2-; }

# plan_epic_board <tag>... -> "tag \t id" for each plan tag that an epic row of the board names: the epic's own
# text, or a `was:` detail line (triage's file and dup verdicts keep the proposal's words there, so the row holds
# its `#plan/<slug>`). The board is the synced notes vault, so a plan approved on one machine reads the epic that
# inbox-triage filed on another (ar-8334: razer ruled a plan a dup of ar-8003 and the workstation read pending
# for 25 minutes from its own log). An open epic wins over a closed one, then the last in sheet order. A closed epic
# the sweep already rolled into versions/ is not in the feed, and a board that cannot be read prints nothing:
# the caller then reads the log. One pass over the epics' words indexes the asked tags, the later epic
# overwriting: a scan of every epic per tag was 0.8 s of each fleet-bench epics read over 35 tags (ar-8371).
# It reads `notes board --json --epics`, the epic rows alone: the whole feed was 1.7 s on hp-victus, the epics
# 0.35 s (ar-9144). --board <file> takes that read from a caller that started it earlier (epic_plans, ar-8853).
plan_epic_board() {
  local board=
  if [ "${1:-}" = --board ]; then board=$2; shift 2; fi
  # shellcheck disable=SC2016  # literal jq
  { if [ -n "$board" ]; then cat -- "$board"; else notes board --json --epics; fi; } 2>/dev/null | jq -r --args '
    ($ARGS.positional | map({key: ., value: true}) | from_entries) as $want
    | reduce (((.done // []) + (.rows // []))[] | select(.type == "epic" and (.id // "") != "")) as $r ({};
        reduce ([$r.text // "", (($r.details // [])[] | strings | select(startswith("was: ")))][] | splits("\\s+")
                | select($want[.])) as $t (.; .[$t] = $r.id))
    | . as $hit | $ARGS.positional[] | select($hit[.] != null) | "\(.)\t\($hit[.])"' "$@" 2>/dev/null
}

# plan_epic_verdicts <plan file>... -> "file \t verdict" (plan_epic_verdict) for each plan with an `epic: new`
# line. One board read settles every plan whose epic is filed; the rest read the record once: many plans trace
# the tags' shared prefix `#plan/`, whose events hold every one of theirs, and each verdict reads only the
# events whose words hold its own tag. A trace per plan was 0.47 s each, ten of them on every fleet-bench epics
# read (ar-7871). One awk pass finds the plans with that line (plan_epic_new's test), not a fork per plan.
# --board <file>: plan_epic_board's. --log <file>, after it: the `notes log --trace '#plan/' --json` read a caller
# started earlier (epic_plans, ar-9942); a file that is not there is a record that could not be read.
plan_epic_verdicts() {
  local f have=() files=() tags=() rest=() restags=() board=() trace log i t id logf=
  local -A filed=()
  if [ "${1:-}" = --board ]; then board=(--board "$2"); shift 2; fi
  if [ "${1:-}" = --log ]; then logf=$2; shift 2; fi
  for f; do [ ! -f "$f" ] || have+=("$f"); done
  [ "${#have[@]}" -gt 0 ] || return 0
  mapfile -t files < <(awk 'FNR == 1 { fc = 0 } /^```/ { fc = !fc; next } !fc && /^epic:[[:space:]]*new[[:space:]]+epic\(/ { print FILENAME; nextfile }' "${have[@]}")
  [ "${#files[@]}" -gt 0 ] || return 0
  mapfile -t tags < <(plan_epic_tag "${files[@]}")
  while IFS=$'\t' read -r t id; do filed[$t]=$id; done < <(plan_epic_board "${board[@]}" "${tags[@]}")
  for i in "${!files[@]}"; do
    if [ -n "${filed[${tags[i]}]:-}" ]; then printf '%s\tepic %s\n' "${files[i]}" "${filed[${tags[i]}]}"
    else rest+=("${files[i]}"); restags+=("${tags[i]}"); fi
  done
  [ "${#rest[@]}" -gt 0 ] || return 0
  if [ "${#rest[@]}" -eq 1 ]; then trace=${restags[0]}; else trace='#plan/'; fi
  # a record read the caller started earlier holds the prefix's events, which every plan's own filter reads alike
  if { [ -n "$logf" ] && [ -f "$logf" ] && log=$(cat -- "$logf"); } || { [ -z "$logf" ] && log=$(notes log --trace "$trace" --json 2>/dev/null); }; then :; else
    for f in "${rest[@]}"; do printf '%s\tunknown\n' "$f"; done
    return 0
  fi
  # shellcheck disable=SC2016  # literal jq
  jq -rsc --args 'def verdict($t): map(select((.text // "") | contains($t) and any(splits("\\s+"); . == $t)))
      | if length == 0 then "none" else
          (map(select((.action == "dup" and (.id // "") != "")
                   or (.action == "added" and (.lane // "") != "" and (.id // "") != "" and (.text | test("(^|\\s)epic\\(")))
                   or .action == "dropped")) | last) as $v
          | if $v == null then "pending"
            elif $v.action == "dropped" then "dropped \($v.why // "no why")"
            else "epic \($v.id)" end
        end;
    $ARGS.positional as $a | ($a | length / 2) as $n
    | range(0; $n) as $i | "\($a[$i])\t" + verdict($a[$n + $i])' "${rest[@]}" "${restags[@]}" <<<"$log" 2>/dev/null \
    || for f in "${rest[@]}"; do printf '%s\tunknown\n' "$f"; done
}

# plan_epic_settle <plan file> <id>: the plan's `epic: new` line becomes `epic: <id>`, so the epic reads
# from the plan itself once settled, not from a log that keeps a week (notes log --trace).
plan_epic_settle() {
  local tmp
  [ -f "$1" ] && [[ "$2" =~ ^[a-z][a-z0-9]*-[0-9]+$ ]] || return 1
  tmp=$(mktemp "$1.XXXXXX") || return 1
  awk -v id="$2" '/^```/ { f = !f } !f && !done && /^epic:[[:space:]]*new[[:space:]]+epic\(/ { print "epic: " id; done = 1; next } { print }' "$1" >"$tmp" &&
    cat "$tmp" >"$1"
  local rc=$?
  rm -f "$tmp"
  return "$rc"
}

# plan_epic_propose <plan file> <project> <title>: files the plan's `epic: new` line through notes' one
# intake path (plan-approved.sh at an approval, plan-epic-answer when the human approves an ask) and prints
# one sentence on what happened: filed (the plan's line now reads `epic: <id>`), or sent to the outbox
# (agent-queue add --plan holds the phases until inbox-triage's verdict), both status 0; or why it was not
# filed, status 1, so a caller never queues a plan whose epic is not there. The caller
# sourced project-name.sh (project_board) and holds the session id notes' intake reads.
plan_epic_propose() {
  local plan="$1" project="$2" title="$3" board tag text out rc id=''
  board=$(project_board "$project")
  [ -n "$board" ] || { echo "epic: new $title was not proposed: this project has no board. Name an epic by id on the epic: line."; return 1; }
  tag=$(plan_epic_tag "$plan")
  text="$title $tag"
  out=$(notes ptask "$board" add -- "$text" 2>&1)
  rc=$?
  [[ "$out" =~ '<!-- id:'([a-z][a-z0-9]*-[0-9]+)' -->' ]] && id=${BASH_REMATCH[1]}
  case "$rc" in
    0) if [ -z "$id" ]; then echo "epic: new was filed on $board but its id was not in the output, so the plan still says epic: new. Find it with notes log --trace '$tag' and write epic: <id>. Output: $out"; return 1
       elif plan_epic_settle "$plan" "$id"; then echo "epic: new filed as $id on $board, and the plan's line now reads epic: $id."
       else echo "epic: new filed as $id on $board, but the plan could not be rewritten: write epic: $id on its epic: line."; return 1
       fi ;;
    4) echo "epic: new went to the outbox for inbox-triage: agent-queue add --plan holds its phases until the verdict, which notes log --trace '$tag' shows." ;;
    *) echo "epic: new was not filed (notes exit $rc). Fix the plan (name the twin on the epic: line), then run: notes ptask $board add -- \"$text\", and write its id on the epic: line. Output: $out"; return 1 ;;
  esac
}

# The plan stores an epic's plans are read from, in order. The first file of a name wins, so a plan
# in ~/.claude/plans (the _live store) is read once; ~/.agent/plans adds the plans only a project holds.
# PLAN_STORE is unset only where the load could not resolve it (no jq), which reads ~/.claude/plans alone.
: "${PLAN_DIRS:=$HOME/.claude/plans:$HOME/.claude-personal/plans${PLAN_STORE:+:$PLAN_STORE}}"

# epic_plans -> one JSON line per plan whose `epic:` line names an epic: {file, epic, phases}, from
# the colon-separated PLAN_DIRS, each store read once (a link inside a store is skipped by `-type f`; the linked dirs are PLAN_DIRS entries of their own).
# fleet-bench epics and fleet-dispatch take_epic both read an epic's plans here. Each parser makes one
# pass over every plan (_PLAN_SUP_AWK, _EPIC_LINE_AWK, _PLAN_PHASES_AWK) and one jq numbers every phase
# list (PHASE_LIST_JQ); an `epic: new` plan takes its verdict from one record read (plan_epic_verdicts).
# Five forks a plan, chunked side by side, was 4.7 s over 655 plans (ar-1737, ar-7871).
epic_plans() {
  # seen is a map, not a string matched by glob: the glob grew with every name, 1.1 s over 3551 plans (ar-8371)
  local d f r e dirs files=() noid=() board=() tmp bpid= lpid= rc=0 excl=() real=()
  local -A seen=() scanned=()
  IFS=: read -ra dirs <<<"$PLAN_DIRS"
  for d in "${dirs[@]}"; do
    [ -d "$d" ] || continue
    # ~/.claude/plans and ~/.claude-personal/plans are links to ~/.agent/plans/_live, which ~/.agent/plans holds too:
    # a store read once is not read again by the dir that links or holds it, 2 of the 3 greps over 9300 files (ar-9942)
    r=$(readlink -f -- "$d") || continue
    [ -z "${scanned["$r"]+x}" ] || continue
    scanned["$r"]=1
    # a store inside one already read is read in full by that read
    for e in "${real[@]}"; do
      case $r in "$e"/*) continue 2 ;; esac
    done
    # a store held inside this one is pruned by its path, not its name: _archive/_live is another store
    excl=()
    for e in "${real[@]}"; do
      case $e in "$r"/*) excl+=(-path "$(printf '%s' "${d%/}/${e#"$r"/}" | sed 's/[][*?\\]/\\&/g')" -prune -o) ;; esac
    done
    real+=("$r")
    while IFS= read -r f; do
      [ -z "${seen["${f##*/}"]+x}" ] || continue
      seen["${f##*/}"]=1
      files+=("$f")
    done < <(find -H "$d" "${excl[@]}" -type f -name '*.md' -print0 2>/dev/null | xargs -0 -r grep -l '^epic:' 2>/dev/null | sort)
  done
  [ "${#files[@]}" -gt 0 ] || return 0
  tmp=$(mktemp -d) || return 1
  # an `epic: new` plan's verdict reads the board's epics (plan_epic_board): start it now, beside the parsers below,
  # and not after them (ar-8853). A plan inside a code fence makes this a read no verdict uses, never a missed one.
  if grep -qE '^epic:[[:space:]]*new[[:space:]]+epic\(' "${files[@]}" 2>/dev/null; then
    notes board --json --epics >"$tmp/board" 2>/dev/null &
    bpid=$!
    # and the record read their verdicts fall back to, 0.36 s of the section when it ran after the board (ar-9942):
    # a read no verdict uses costs a fork's CPU, never a wrong answer
    ( notes log --trace '#plan/' --json >"$tmp/log" 2>/dev/null || rm -f -- "$tmp/log" ) &
    lpid=$!
  fi
  awk "$_PLAN_SUP_AWK" "${files[@]}" >"$tmp/sup"
  awk -v k=epic -v multi=1 "$_EPIC_LINE_AWK" "${files[@]}" >"$tmp/epic"
  # a plan with no epic id may name one through its `epic: new` verdict (plan_epic)
  # the ids are read in BEGIN, not by NR == FNR: with no id at all that test would hold for the list too
  mapfile -t noid < <(printf '%s\n' "${files[@]}" | awk -v ef="$tmp/epic" \
    'BEGIN { while ((getline l < ef) > 0) { split(l, a, "\t"); id[a[1]] = 1 } } !($0 in id)')
  awk -v mode=list -v multi=1 -v supf="$tmp/sup" "$_PLAN_PHASES_AWK" "${files[@]}" >"$tmp/phases"
  if [ -n "$bpid" ]; then wait "$bpid" "$lpid"; board=(--board "$tmp/board" --log "$tmp/log"); fi
  plan_epic_verdicts "${board[@]}" "${noid[@]}" \
    | awk -F'\t' '$2 ~ /^epic / { sub(/^epic /, "", $2); print $1 "\t" $2 }' >>"$tmp/epic"
  printf '%s\n' "${files[@]}" | jq -cRn --rawfile ep "$tmp/epic" --rawfile ph "$tmp/phases" "$PHASE_LIST_JQ"'
    def tsv2: index("\t") as $i | [.[:$i], .[$i + 1:]];
    ($ep | split("\n") | map(select(. != "") | tsv2 | {key: .[0], value: .[1]}) | from_entries) as $E
    | (reduce ($ph | split("\n")[] | select(. != "") | tsv2) as $l ({}; .[$l[0]] += [$l[1]])) as $P
    | inputs | select($E[.] != null) | {file: ., epic: $E[.], phases: ($P[.] // [] | phase_list)}' || rc=$?
  rm -rf -- "$tmp"
  return "$rc"
}

# plan_rows <plan file> -> each `<code>-<N>` on the plan's lowercase `rows:` line, one a line: the
# open rows the plan answers (a request row like ucp-134), which close once the plan's last phase
# lands (plan_rows_due), so the row the human filed closes with the work and not by hand.
plan_rows() {
  [ -f "$1" ] || return 0
  sed -nE '/^rows: *(.*)$/{s//\1/p;q;}' "$1" | tr -cs 'A-Za-z0-9-' '\n' | { grep -xiE '[a-z0-9]+-[0-9]+' || true; } | tr 'A-Z' 'a-z' | sort -u
}

# plan_rows_due <plan file> -> its rows (plan_rows) once nothing of the plan is left to run, the one test of
# when a plan's rows close: agent-land once it ticks the last phase, and agent-queue when an item closes ok on a
# plan already finished (a last phase other work landed, closed by its session or settle_landed; ar-6517).
# rc 0 with the ids; 1 with a phase open or no rows: line; 2 superseded; 3 a deferred phase (its rows wait).
plan_rows_due() {
  local ids
  ids=$(plan_rows "$1") && [ -n "$ids" ] && [ "$(plan_left "$1")" = 0 ] || return 1
  ! plan_superseded "$1" || return 2
  ! plan_phase_list "$1" | jq -e 'any(.[]; .state == "deferred")' >/dev/null || return 3
  printf '%s\n' "$ids"
}

# phase_takes <phase text> -> each board row the phase line says it takes (`takes ucp-2701`, `takes board
# row ucp-2701`, `takes row ucp-2701`), lowercase, one a line. The one reader of that marker: agent-queue
# add --plan ranks the phase by those rows, and agent-land closes them when the phase merges. A bare
# `takes <row-id>` in prose names no row (an id needs digits), so a plan that documents the marker is safe.
phase_takes() {
  printf '%s\n' "$1" | { grep -oiE '(^|[^a-z])takes (board )?(row )?[a-z]{2,4}-[0-9]+' || true; } |
    { grep -oiE '[a-z]{2,4}-[0-9]+$' || true; } | tr 'A-Z' 'a-z' | awk '!seen[$0]++'
}

# plan_taken_rows <plan file> -> each board row the plan owns, one a line: what every phase line takes, ticked
# or not (phase_takes), and its `rows:` line (plan_rows), which its last phase closes. The one taken-row
# query: agent-land's loose_gate and the loose-row detector read it.
plan_taken_rows() {
  [ -f "$1" ] || return 0
  { phase_takes "$(awk -v mode=list -v sup=0 "$_PLAN_PHASES_AWK" "$1" | cut -f2-)"; plan_rows "$1"; } | sort -u
}

# item_filed_rows <item> -> each agent-lane board row queue item <item> filed in the record's week (KEEP_DAYS in notes-cli ingest.rs), one id
# a line: one it added itself (`added`, by it) and one inbox-triage filed from its outbox line (`filed`, the
# line's `#from/<item>`). The board keeps no `#from/` tag (triage strips it), so the chain event log (`notes
# log`) is the one place that says who filed a row. Fails when the record cannot be read.
item_filed_rows() {
  local out st
  # Streamed, not held in a variable: the record's week runs to tens of MB.
  out="$(notes log --days 7 --json 2>/dev/null | jq -r --arg i "$1" 'select((.id // "") != "" and .lane == "agent")
    | select((.action == "added" and .by == $i)
        or (.action == "filed" and any((.text // "") | splits("\\s+"); . == "#from/" + $i)))
    | .id'; st=("${PIPESTATUS[@]}"); [ "${st[0]}" = 0 ] && [ "${st[1]}" = 0 ])" || return 1
  [ -z "$out" ] || awk '!seen[$0]++' <<<"$out"
}

# A board row agent-queue add --plan filed for a plan's phase, or for a whole plan: its brief opens with one of
# these sentences. Such a row is the plan's own chain, never a loose row.
_PLAN_PHASE_ROW_RE='(^|\s)(Phases? [0-9]+( and [0-9]+)* of the plan |Run the open phases of the approved plan )'

# plan_loose_rows <plan file> <item> [<own row id>] -> each row <item> filed (item_filed_rows) still open on the
# agent lane that no phase of the plan takes (plan_taken_rows): no phase or plan row of any plan (agent-queue
# add --plan files those), and not <own row id>, the row the item works. A found blocker the plan does not
# own. Fails when the record or the board cannot be read.
plan_loose_rows() {
  local filed id board taken ids=()
  filed="$(item_filed_rows "$2")" || return 1
  [ -n "$filed" ] || return 0
  for id in $filed; do ids+=(--id "$id"); done
  board="$(notes board --json "${ids[@]}" 2>/dev/null)" && [ -n "$board" ] || return 1
  taken="$(plan_taken_rows "$1" | jq -Rsc 'split("\n") | map(select(. != ""))')"
  jq -r --arg own "${3:-}" --arg phase_re "$_PLAN_PHASE_ROW_RE" --slurpfile taken <(printf '%s\n' "$taken") '.rows[]?
    | select(.state == "open" and .owner == "agent" and .id != $own and (.id | IN($taken[0][]) | not))
    | select((.details // []) | if type == "array" then join("\n") else tostring end
        | test($phase_re) | not)
    | .id' <<<"$board"
}

# plan_for_row <row id> [<item>] -> the one approved plan a hand session worked for a board row, else nothing: the
# plan file named for the row or the item (_live/<id>.md), or one in the approved ledger whose `# ` title opens with
# the row id (`# ar-7074: ...`, not a title that merely mentions it). Only a plan with an open phase counts, and a
# pointer stub never does (its phase N is another plan's), so two live plans, or none, name no plan and a caller ticks
# only where the answer is plain. agent-land reads it when an item and its call name no plan (ar-8335).
plan_for_row() {
  local id="${1,,}" it="${2,,}" ledger f c
  local -a cand=() led=()
  plan_store_ready 2>/dev/null || return 0
  ledger="${PLAN_LEDGER:-$PLAN_STORE/approved.jsonl}"
  for f in "$id" "$it"; do
    [[ "$f" =~ ^[a-z0-9][a-z0-9._-]*$ ]] && [ -f "$PLAN_STORE/_live/$f.md" ] && cand+=("$PLAN_STORE/_live/$f.md")
  done
  if [[ "$id" =~ ^[a-z0-9]+-[0-9]+$ ]] && [ -s "$ledger" ]; then
    # The ledger names each plan by the file a session wrote; _live holds them all (~/.claude*/plans link there).
    mapfile -t led < <(jq -r '.plan // empty | split("/") | last' "$ledger" 2>/dev/null | sort -u)
    for f in "${led[@]}"; do
      [ -f "$PLAN_STORE/_live/$f" ] || continue
      # the file's first `# ` line only: a `# ` comment in a code block is no title
      awk -v id="$id" 'BEGIN { rc = 1 } /^# / { rc = !(tolower($0) ~ ("^# " id "([^a-z0-9-]|$)")); exit } END { exit rc }' "$PLAN_STORE/_live/$f" && cand+=("$PLAN_STORE/_live/$f")
    done
  fi
  local -A seen=()
  for c in "${cand[@]}"; do
    c=$(readlink -f -- "$c")
    [ -z "${seen[$c]-}" ] || continue
    seen[$c]=1
    [ -z "$(plan_pointer "$c")" ] && ! plan_superseded "$c" && plan_has_open_phase "$c" && printf '%s\n' "$c"
  done | awk 'NR == 1 { p = $0 } END { if (NR == 1) print p }'
}

# plan_phase_append <plan file> <phase text> -- add `- [ ] <phase text>` after the last line of the plan's
# `## Phases` section, so no existing phase moves (a chain in the queue carries `phases: <position>`). Written
# in place, so a link stays a link. Fails with no such section.
plan_phase_append() {
  [ -f "$1" ] || return 1
  local tmp
  tmp="$(mktemp "${1}.XXXXXX")" || return 1
  # The read and the write hold a lock on the plan file itself, as agent-land's phase tick does: a box ticked between
  # them would be written back open (ar-9122). The text goes by environment: awk -v reads a backslash in it as an escape.
  if ( flock -w 10 9 || exit 1
    ADD="- [ ] $2" awk '
    { line[NR] = $0 }
    END {
      for (i = 1; i <= NR; i++) if (line[i] ~ /^## Phases([[:space:]]|$)/) { s = i; break }
      if (!s) exit 1
      e = NR + 1
      for (i = s + 1; i <= NR; i++) if (line[i] ~ /^## /) { e = i; break }
      at = s
      for (i = s + 1; i < e; i++) if (line[i] !~ /^[[:space:]]*$/) at = i
      for (i = 1; i <= NR; i++) { print line[i]; if (i == at) print ENVIRON["ADD"] }
    }' "$1" > "$tmp" &&
    # cat, not mv: the plan may be a link, and a link stays a link; the lock is on the inode cat keeps
    cat "$tmp" > "$1" ) 9<"$1"; then
    rm -f "$tmp"
  else
    rm -f "$tmp"; return 1
  fi
}

# plan_next_label <plan file> -> the number after the highest phase number the plan's checklist has, for a new
# `P<n>` line (plan_phase_list numbers a sub-phase like 3a by its digits).
plan_next_label() {
  plan_phase_list "$1" | jq -r '[.[] | .n | tostring | capture("^(?<d>[0-9]+)") | .d | tonumber] | (max // 0) + 1'
}

# plans_loose [<plan file>] -> one JSON line {plan, row, project, title} for each open agent-lane board row an
# approved plan owns no phase for: a row tagged `#of/<its epic:>` while the plan still has an open phase, or one a
# queue item naming the plan filed (`#from/<item>` in the chain event log), that no plan's phase takes
# (plan_taken_rows). Found work a plan has not taken: dispatch files it a phase (reconcile_plans), and fleet-bench
# counts it (plan_rows_loose). A finished plan (plan_open: every phase landed, or no checklist and a `## Results`)
# claims no row of its epic: that row is the epic's own work and already waits on the board, so a phase for it was a
# twin (2026-11-29: 96 filed, 92 dropped as dups). Nor does a plan claim the rows of a standing epic it names. The plans are
# the newest approval of each file name within PLAN_LEDGER_DAYS and since PLAN_CUTOVER_EPOCH, newest first, none superseded; a row goes to
# the first plan that claims it, so two plans of one epic do not both take it. Not rows of a plan's own chain
# (_PLAN_PHASE_ROW_RE), an epic, a check(epics) verify row, or the row an item of the plan works. With a plan file, that plan
# alone, ledger or not. Nothing, and success, when no plan has an epic or an item. Fails when the board, the
# chain event log or the queue cannot be read: a blind pass finds none.
plans_loose() {
  local tmp rc=0
  plan_store_ready || return 2
  tmp="$(mktemp -d)" || return 1
  _plans_loose "$tmp" "$@" || rc=$?
  rm -rf -- "$tmp"
  return "$rc"
}

# _board_standing_epics <board json file> -> a JSON array of the id of each system's standing epic, `epic(<system>):
# <system> to standard` (notes-cli standing.rs). Every typed row with no feature epic is linked under one, so a plan
# naming one (no feature epic fit its one change) claims only the rows its items filed, never the whole system's
# (2026-12-08: 62 of 77 loose rows sat under six standing epics). Fails when the board does not parse.
_board_standing_epics() {
  jq -c '[.rows[] | select(.type == "epic" and (.id // "") != "")
    | ((.text // "") | sub("^- \\[.\\] "; "") | sub("<!--.*$"; "") | gsub("(^|\\s)#[^\\s]+"; "")
       | capture("^epic\\((?<a>[^)]+)\\):\\s*(?<t>.*[^\\s])\\s*$")) as $c
    | select(($c.t | ascii_downcase) == (($c.a | ascii_downcase) + " to standard")) | .id]' "$1"
}

# _plans_loose_ledger <ledger> -> the plan of each file name's newest approval within PLAN_LEDGER_DAYS, newest first.
# A plan whose newest approval predates PLAN_CUTOVER_EPOCH is left out: reconcile_plans never files it, so no agent
# link can give its rows a phase, and a hand phase only moved an orphan onto plans_unqueued (ar-9112: three trips of
# an agent watch on rows of such plans). Its rows stay open agent rows that dispatch runs as they are.
_plans_loose_ledger() {
  # bounded: arithmetic and the cutover, one number each
  jq -sr --argjson since "$(( $(date +%s) - PLAN_LEDGER_DAYS * 86400 ))" --argjson cut "$PLAN_CUTOVER_EPOCH" 'map(select(.epoch >= $since))
    | group_by(.plan | split("/") | last) | map(max_by(.epoch) | select(.epoch >= $cut)) | sort_by(-.epoch) | .[].plan' "$1"
}

_plans_loose() {
  local tmp="$1" ledger="${PLAN_LEDGER:-$PLAN_STORE/approved.jsonl}" p base epic st open
  shift
  if [ $# -gt 0 ]; then printf '%s\n' "$1" > "$tmp/files"
  else
    [ -s "$ledger" ] || return 0
    _plans_loose_ledger "$ledger" > "$tmp/files" || return 1
  fi
  # the queue first: an item naming a plan makes it a candidate, as an epic: line does
  $PLAN_QUEUE_CMD --state all > "$tmp/items.raw" 2>/dev/null || return 1
  jq -sc 'reduce .[] as $i ({by_base: {}, row: {}};
      ([($i.plan // "" | split("/") | last // "")] + [($i.task // "") | match("/plans/(?:[^/\\s]+/)*([^/\\s]+\\.md)"; "g").captures[0].string]
        | map(select(. != "")) | unique) as $bs
      | reduce $bs[] as $b (.; .by_base[$b] += [$i.slug])
      | .row[$i.slug] = ($i.row // ""))' "$tmp/items.raw" > "$tmp/items" 2>/dev/null || return 1
  : > "$tmp/plans"
  while IFS= read -r p; do
    [ -f "$p" ] || continue
    base="${p##*/}"; epic=""
    if grep -q '^epic:' "$p" 2>/dev/null; then epic="$(_epic_line epic "$p")"; fi
    [ -n "$epic" ] || jq -e --arg b "$base" '(.by_base[$b] // []) | length > 0' "$tmp/items" >/dev/null || continue
    plan_superseded "$p" && continue
    # a finished plan (plan_open's one test) owns no row of its epic: the epic's later rows are its own work, already
    # on the board (2026-12-08: one-change plans with Results held 58 of 113 loose rows)
    open=true; plan_open "$p" || open=false
    # bounded: a flag
    jq -nc --arg p "$p" --arg b "$base" --arg e "$epic" --argjson o "$open" '{plan: $p, base: $b, epic: $e, open: $o}' >> "$tmp/plans"
  done < "$tmp/files"
  [ -s "$tmp/plans" ] || return 0
  notes board --json > "$tmp/board" 2>/dev/null && [ -s "$tmp/board" ] && _board_standing_epics "$tmp/board" > "$tmp/standing" || return 1
  jq -c --arg phase_re "$_PLAN_PHASE_ROW_RE" '
    if (.rows | type) != "array" then error("no rows") else
    [.rows[] | select(.state == "open" and .owner == "agent" and .type != "epic" and (.id // "") != "")
      | select(((.text // "") | test("^(- \\[.\\] )?check\\(epics\\)")) | not)
      | select((.details // []) | if type == "array" then join("\n") else tostring end | test($phase_re) | not)
      | {id, project, parent: (.parent // ""),
         title: ((.text // "") | sub("^- \\[.\\] "; "") | sub("<!--.*$"; "") | gsub("(^|\\s)#[^\\s]+"; "") | gsub("[^ -~]"; "")
                 | gsub("(?i)takes "; "takes_") | gsub("\\s+"; " ") | sub("^ "; "") | sub(" $"; "") | .[0:90])}] end' "$tmp/board" > "$tmp/rows" || return 1
  # who filed what: item slug -> rows, from the week's chain event log
  notes log --days 7 --json 2>/dev/null | jq -nc 'reduce (inputs | select(.lane == "agent" and (.id // "") != "")) as $e ({};
      (if $e.action == "added" and ($e.by // "") != "" then [$e.by]
       elif $e.action == "filed" then [($e.text // "") | scan("(?:^|\\s)#from/([^\\s]+)") | .[0]] else [] end) as $by
      | reduce $by[] as $s (.; .[$s] += [$e.id]))' > "$tmp/filed"
  st=("${PIPESTATUS[@]}"); [ "${st[0]}" = 0 ] && [ "${st[1]}" = 0 ] || return 1
  jq -c --slurpfile rows "$tmp/rows" --slurpfile filed "$tmp/filed" --slurpfile ix "$tmp/items" --slurpfile st "$tmp/standing" '
    ($ix[0].by_base[.base] // []) as $slugs
    | ([$slugs[] | ($ix[0].row[.] // "") | select(. != "")]) as $own
    | ([$slugs[] | ($filed[0][.] // [])[]] | unique) as $filedids
    | . as $pl | $rows[0][]
    | select(((.parent == $pl.epic and $pl.epic != "" and $pl.open and ($pl.epic | IN($st[0][]) | not)) or (.id | IN($filedids[]))) and (.id | IN($own[]) | not))
    | {plan: $pl.plan, row: .id, project, title}' "$tmp/plans" > "$tmp/cand" || return 1
  [ -s "$tmp/cand" ] || return 0
  # a row any of these plans takes is owned, whichever plan found it loose
  : > "$tmp/taken"
  while IFS= read -r p; do
    plan_taken_rows "$p" | jq -Rsc 'split("\n") | map(select(. != ""))' >> "$tmp/taken"
  done < <(jq -r .plan "$tmp/cand" | awk '!seen[$0]++')
  jq -c --slurpfile t "$tmp/taken" '($t | add // []) as $taken | select(.row | IN($taken[]) | not)' "$tmp/cand" |
    jq -c -s 'reduce .[] as $c ({seen: {}, out: []}; if .seen[$c.row] then . else .seen[$c.row] = 1 | .out += [$c] end) | .out[]'
}

# plan_open_loose_rows <plan file> -> each row id plans_loose finds loose for that plan, one a line. Fails when
# the board, the chain event log or the queue cannot be read.
plan_open_loose_rows() {
  local out
  out="$(plans_loose "$1")" || return 1
  [ -z "$out" ] || jq -r .row <<<"$out"
}

# plan_loose_phase_text <row json> <label> -> the checklist text of the phase that takes a loose row
# (plan_phase_append): `P<label> close out <row>: <its title> (takes <row>) (independent)`. agent-queue add
# --plan ranks and closes the row by the takes marker; (independent) waits on --after alone, since a row whose
# own #after names a later close-out phase closed a cycle with a serial chain (ar-10183).
plan_loose_phase_text() {
  jq -r --arg n "$2" '"P\($n) close out \(.row): \(.title) (takes \(.row)) (independent)"' <<<"$1"
}

# plan_rows_add <plan file> <row id> -- put <row id> on the plan's `rows:` line, a new line under its
# `epic:` line (else its title, else the top) when it has none, so agent-land closes that row with
# the plan's last phase. A row already on it is left as is. Written in place, so a link stays a link.
plan_rows_add() {
  [ -f "$1" ] || return 1
  ! grep -qxF -- "$2" <<<"$(plan_rows "$1")" || return 0
  local out
  out="$(awk -v id="$2" -v has="$(grep -c '^rows:' "$1")" '
    has > 0 { if (!done && /^rows:/) { sub(/[[:space:]]*$/, ""); $0 = $0 " " id; done = 1 } print; next }
    { line[NR] = $0 }
    END {
      if (has > 0) exit
      for (i = 1; i <= NR && !at; i++) if (line[i] ~ /^epic:/) at = i
      for (i = 1; i <= NR && !at; i++) if (line[i] ~ /^# /) at = i
      if (!at) print "rows: " id
      for (i = 1; i <= NR; i++) { print line[i]; if (i == at) print "rows: " id }
    }' "$1")" || return 1
  printf '%s\n' "$out" > "$1"
}

# plan_row_task <plan file> -> the brief of the one board row `agent-queue add --plan` filed, before
# ar-5605, when it might not queue: the plan's absolute path in one fixed sentence, which
# fleet-dispatch's promote still reads back (plan_row_plan) to file the chain of a row left open.
plan_row_task() {
  printf "Run the open phases of the approved plan %s in order, one PR each, marking each done in the plan's ## Phases." "$1"
}

# plan_heading <plan file> -> the plan's first `# ` heading (outside a leading `---` frontmatter block
# and code fences) as one title-safe line, or nothing. `#`, `<` and `>` are dropped, or the heading
# would add tags or a marker. The one reading of a plan's name for a board row's title.
# The one heading parse, for one plan (plan_heading) or thousands in one awk (plan_headings): the first
# `# ` line outside front matter and code fences. bulk=1 prefixes the file and cleans as title_clean does.
_PLAN_HEADING_AWK='
  FNR == 1 { fm = 0; fence = 0; if (/^---[[:space:]]*$/) { fm = 1; next } }
  fm { if (/^---[[:space:]]*$/) fm = 0; next }
  /^[[:space:]]*(```|~~~)/ { fence = !fence; next }
  !fence && /^# +[^[:space:]]/ {
    sub(/^# +/, "")
    if (!bulk) { print; nextfile }
    gsub(/[#<>]/, ""); gsub(/[^ -~]/, ""); gsub(/  +/, " "); sub(/^ /, ""); sub(/ $/, "")
    print FILENAME "\t" $0; nextfile
  }'
plan_heading() {
  awk "$_PLAN_HEADING_AWK" "$1" 2>/dev/null | title_clean
}

# plan_headings < NUL-separated plan paths -> "path \t heading" per plan that has a heading.
plan_headings() { LC_ALL=C xargs -0 -r awk -v bulk=1 "$_PLAN_HEADING_AWK" 2>/dev/null; }

# title_clean < text -> one title-safe line: `#`, `<`, `>` and non-ASCII dropped, spaces squeezed.
title_clean() {
  LC_ALL=C tr -d '#<>' | LC_ALL=C tr -cd '\40-\176' | sed 's/  */ /g; s/^ //; s/ $//'
}

# title_cut <text> <room> -> the text cut to <room> characters at a word, trailing separators dropped.
title_cut() {
  local h="$1" room="$2"
  [ "${#h}" -gt "$room" ] || { printf '%s\n' "$h"; return 0; }
  if [ "${h:room:1}" = ' ' ]; then h="${h:0:room}"; else h="${h:0:room}"; h="${h% *}"; fi
  sed 's/[ :,;-]*$//' <<<"$h"
}

# plan_phase_title <plan file> <phases> <phase name> -> the title of a phase's story row: the phase
# name, then `(P<n>, <plan heading>)`. The name leads and the heading is cut to what is left of the 80
# characters (dropped under 12), so the row says the work, never the session slug the plan file is
# named for. <phases> is the item's `phases:` value ("2" or "2 3"). Why: rows read "<slug> P2: Intake
# gate" and the human could not tell the plan from the slug (2026-11-24, ar-5462).
plan_phase_title() {
  local tag h room name
  name=$(title_clean <<<"$3")
  tag="P${2// /+}"
  h=$(plan_heading "$1")
  room=$((80 - ${#name} - ${#tag} - 5))
  if [ -n "$h" ] && [ "$room" -ge 12 ]; then printf '%s (%s, %s)\n' "$name" "$tag" "$(title_cut "$h" "$room")"; return 0; fi
  printf '%s (%s)\n' "$(title_cut "$name" $((80 - ${#tag} - 3)))" "$tag"
}

# plan_row_plan <text> -> the plan a plan row's brief names (plan_row_task), whether or not that file
# still exists (a caller that queues it checks); nothing for any other text.
plan_row_plan() {
  local re='(^|[[:space:]])Run the open phases of the approved plan (/.+\.md) in order, one PR each'
  [[ "$1" =~ $re ]] && printf '%s\n' "${BASH_REMATCH[2]}"
}

# brief_epic <brief file> -> the `<code>-<N>` of the brief's `Epic:` head line, or nothing.
brief_epic() { _epic_line Epic "$1"; }

# _epic_line <key> [<file>]: the one parse of an epic id after `<key>:`, outside code fences, so an
# example in a fence is no epic. Reads stdin with no file: plan-standard.sh holds the plan as text.
# With multi=1 it reads every file given and prints "file \t id" for each that has one (epic_plans).
_EPIC_LINE_AWK='FNR == 1 { f = 0; got = 0 } got { next } /^```/ { f = !f; next } f { next }
  $0 ~ "^" k ":[ \t]*[a-z0-9]+-[0-9]+([^0-9]|$)" {
    sub("^" k ":[ \t]*", ""); match($0, /^[a-z0-9]+-[0-9]+/); id = substr($0, 1, RLENGTH)
    if (multi) { print FILENAME "\t" id; got = 1 } else { print id; exit } }'
_epic_line() {
  [ $# -lt 2 ] || [ -f "$2" ] || return 1
  awk -v k="$1" "$_EPIC_LINE_AWK" "${@:2}"
}

# plan_phase_list <plan file> -> one compact JSON array [{state, name, n}] in file order, [] when
# the file or its checklist is missing. `n` is the phase's number, the one numbering every reader
# of a phase shares (agent-queue's `phases:` and item slugs, fleet-sessions): the line's own
# `P<N>` label when it opens with one (`- [ ] P8 freellmapi ...`), else its place in the
# checklist. A plan that files P9 above P8 is numbered by its labels, never by position.
# A sub-phase line (`1b. ...`: a digit, a lowercase letter, a punctuation mark; or `P3b ...`) is numbered by that
# label, a string ("1b"), and takes no place. A `P3b` read by position collided with the `P4` after it (ar-4970).
# Lowercase only: `P2P sync` is a phase with a place.
# The phases below it keep their numbers, so adding a 1b to a plan whose phases are
# queued shifts no item (lesson 2026-11-09, `phases: 6` read as the ticked "5").
# Twin: .local/src/fleet/src/plans.rs reads the same phase list for fleet-sessions; change both together.
# shellcheck disable=SC2016  # literal jq; epic_plans applies it to many plans in one jq
PHASE_LIST_JQ='def phase_list: map(split("\t") | {state: .[0], name: (.[1:] | join(" "))})
      | reduce .[] as $p ({pos: 0, out: []};
          (($p.name | capture("^(?<l>[0-9]+[a-z])[.:)]") | .l) // ($p.name | capture("^[Pp](?<l>[0-9]+[a-z])([^0-9A-Za-z]|$)") | .l) // null) as $sub
          | (($p.name | capture("^[Pp](?<l>[0-9]+)([^0-9A-Za-z]|$)") | .l | tonumber) // null) as $lab
          | if $sub != null then .out += [$p + {n: $sub}]
            else .pos += 1 | .out += [$p + {n: ($lab // .pos)}] end)
      | .out;'
plan_phase_list() {
  { [ -f "$1" ] && awk -v mode=list -v sup="$(_plan_sup "$1")" "$_PLAN_PHASES_AWK" "$1"; } \
    | jq -cRn "$PHASE_LIST_JQ"'[inputs] | phase_list'
}

# The approved-plan ledger: one JSON line per approval, written only by the ExitPlanMode hook
# (plan-approved.sh). A session that lasts past PLAN_LEDGER_DAYS is not looked at again.
PLAN_LEDGER_DAYS=30
PLAN_QUIET_MIN=60   # a session restored after a reboot is back well inside this
: "${PLAN_QUEUE_CMD:=agent-queue list --json}"   # mechanism: the queue read of plans_loose and plans_orphaned, given --state; fleet-bench reads it through queue_view, so a chain count lists the queue once (ar-9440)

# Plans approved before this moment (2026-12-08 18:00 PST) are never filed by reconcile_plans: plan-approved.sh files a
# chain at approval from then on, and the 62 orphans approved earlier that nothing carried were listed in one inbox
# report for the human to file by hand or drop (merry-wondering-gizmo P9). fleet-bench's plans_unqueued still counts them; plans_loose leaves them out, so no loose row of theirs is counted or taken. Once every such approval is
# past PLAN_LEDGER_DAYS (2027-01-07) no orphan predates it and the constant can go.
: "${PLAN_CUTOVER_EPOCH:=1796781600}"   # mechanism: the moment approvals began filing their chains, a fact, not a tuning

# plans_unheld -> one ledger line for each approved plan (by file name: every ~/.claude*/plans/ copy links one file,
# and a live session of any of its approvals holds it), its newest approval within PLAN_LEDGER_DAYS, whose session
# is neither running nor recently written to (a transcript written inside PLAN_QUIET_MIN). The one session test of
# the plans reconcile_plans may write to: the orphans (plans_orphaned) and the plans whose loose rows it takes
# (reconcile_loose). A plan its session holds is that session's, and an add --plan on it would queue its phases a
# second time. Fails when the sessions cannot be read: a blind pass acts on nothing.
plans_unheld() {
  plan_store_ready || return 2
  local ledger="${PLAN_LEDGER:-$PLAN_STORE/approved.jsonl}" live
  [ -s "$ledger" ] || return 0
  live=$(agent-ask live-sessions 2>/dev/null) || return 1
  # The transcripts written to inside PLAN_QUIET_MIN, read in one walk: a find per plan walked every
  # project dir again, 106 times and 18 s of a reap (ar-6530).
  # bounded: arithmetic, one number
  jq -sc --arg live "$live" --rawfile recent <(find "$HOME"/.claude*/projects -maxdepth 2 -name '*.jsonl' -mmin "-$PLAN_QUIET_MIN" -printf '%f\n' 2>/dev/null) \
    --argjson since "$(( $(date +%s) - PLAN_LEDGER_DAYS * 86400 ))" '
    ($live | split("\n")) as $live | ($recent | split("\n") | map(select(. != ""))) as $recent
    | map(select(.epoch >= $since)) | group_by(.plan | split("/") | last)
    | map(select(any(.[]; .session as $s | $live | index($s)) | not) | max_by(.epoch))[]
    | select((.plan // "") != "" and (((.session // "") + ".jsonl") | IN($recent[]) | not))' "$ledger"
}

# plans_orphaned [<plans_unheld lines file>] -> each plans_unheld line (read from the file when given, so a pass reads
# the sessions once) whose plan still has an open phase (a superseded plan has none, plan_phases) while no active queue
# item names it: an approved plan its session left with work nothing carries. Its loose rows are not its business:
# reconcile_loose takes those for an open plan and a finished one alike. Fails when the sessions or the queue cannot
# be read: a blind pass acts on nothing.
plans_orphaned() {
  plan_store_ready || return 2
  local unheld items plan line
  if [ $# -gt 0 ]; then unheld=$(<"$1") || return 1; else unheld=$(plans_unheld) || return $?; fi
  [ -n "$unheld" ] || return 0
  # The queue goes in by file: as an argument it passes ARG_MAX and jq dies before it looks.
  items=$(mktemp) || return 1
  if ! $PLAN_QUEUE_CMD --state active >"$items" 2>/dev/null || ! jq empty "$items" 2>/dev/null; then
    rm -f "$items"; return 1
  fi
  # two lines a plan, its path raw and its ledger line compact: @tsv would escape the line's backslashes
  while IFS= read -r plan && IFS= read -r line; do
    plan_has_open_phase "$plan" && printf '%s\n' "$line"
  done < <(jq -rc --slurpfile items "$items" "$PLAN_ITEMS_JQ"'
    . as $l | select($items | any(.[]; names_plan($l.plan)) | not) | (.plan, .)' <<<"$unheld")
  rm -f "$items"
}

# plan_board_rows <board json> -> one line per open row that is not an epic, its raw line and detail lines
# joined, for plan_carried; fails when the feed is empty or has no rows array, since a board that cannot be
# read would show every plan as carried by nothing.
plan_board_rows() {
  [ -n "$1" ] || return 1
  jq -r 'if (.rows | type) != "array" then error("no rows") else .rows[] | select(.type != "epic" and .state != "done")
    | [.raw, ((.details // [])[] | tostring)] | join(" ") end' <<<"$1"
}

# plan_carried <plan> <plan_board_rows output> -> 0 when the board carries an orphaned plan's open phases:
# an open row names its file (`/<slug>.md`, as agent-queue's phase briefs do, or the older `<slug> P<n>`
# title), or a reconcile_plans filing record (PLANS_FILED) covers every phase open now. A record with no
# phase set (written before ar-4900) covers whatever is open. reconcile_plans files a plan this passes over;
# fleet-bench's plans_unqueued counts the orphans it fails on, the ones reconcile could not carry (ar-6523).
plan_carried() {
  local plan="$1" rows="$2" slug open filed
  plan_store_ready || return 2
  filed="${PLANS_FILED:-${FLEET_DISPATCH_DIR:-$_PP_DISPATCH}/plans-filed}"
  slug=${plan##*/}; slug=$(sed 's/[^A-Za-z0-9_-]/\\&/g' <<<"${slug%.md}")
  grep -qE -- "/${slug}\\.md([^A-Za-z0-9_-]|$)|(^|[^A-Za-z0-9_./-])${slug} P[0-9]" <<<"$rows" && return 0
  [ -s "$filed" ] || return 1
  open=$(plan_phase_list "$plan" | jq -r '[.[] | select(.state == "open") | .n | tostring] | join(",")')
  awk -F'\t' -v b="${plan##*/}" -v o="$open" \
    '{ n = $1; sub(/.*\//, "", n) } n != b { next } NF == 1 { f = 1; next }
      { split("", r); k = split($2, t, ","); for (i = 1; i <= k; i++) r[t[i]] = 1
        ok = 1; m = split(o, c, ","); for (i = 1; i <= m; i++) if (!(c[i] in r)) ok = 0; if (ok) f = 1 }
      END { exit !f }' "$filed"
}
