# shellcheck shell=bash
# agent-queue lib/plan.sh: add --plan: turning a plan's phases into items with their ranks and takes, the epic and kept gates, phase holds, and phases_resolve (also used by show, set, move and phases-resolve --all, which fleet-dispatch reap runs).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# landed_phase_rows <done item>... -> "<plan>\t<phase>\t<slug>\t<pr>" for each phase each item closed ok landed,
# whatever its slug: an item with a plan: field names its phases:, and one queued by hand (no plan:) names the
# phase in its task (task_plan_phases in lib/plan-phases.sh: a phase promoted from its row, owners.rs holds_phase,
# too). <plan> is the realpath, so a plan is the same file by path, never by name alone; <pr> is the item's pr:,
# "-" with none. An ok close lands its phases only with the proof phase_close_check (lib/move.sh) asks of one: a
# pr: or a report:, or end_reason landed_by_other (landed_pr read its PR merged); partial: yes lands none. A no-PR ok
# close with its box open did no phase work (ar-10505: 11 of 11 such closes on 2026-12-18, all from before that
# gate), so counting it made plan-drift flag it and plan_landed skip a phase nothing built. One awk reads every item
# (its first task line and each "Phases N of the plan" line are all task_plan_phases reads), so plan_landed and
# plan-drift read an item the same way.
LANDED_ITEMS_AWK='function flush() { if (f && V["status"] == "ok" && V["partial"] != "yes" && ((V["pr"] V["report"]) != "" || V["end_reason"] == "landed_by_other")) printf "%s\037%s\037%s\037%s\037%s\036", V["slug"], V["plan"], V["phases"], V["pr"], tk }
  FNR == 1 { flush(); delete V; f = 1; body = 0; tk = ""; n = 0 }
  !body && $0 == "---" { body = 1; next }
  !body { k = $0; sub(/:.*/, "", k); if (!(k in V) && index($0, k ":") == 1) { v = substr($0, length(k) + 2); sub(/^ +/, "", v); V[k] = v }; next }
  !n++ { tk = $0; next }
  /^Phases? [0-9]/ { tk = tk "\n" $0 }
  END { flush() }'
landed_phase_rows() {
  [ $# -gt 0 ] || return 0
  local slug plan phases pr task path p src srcs=()
  local -A canon=()
  while IFS=$'\037' read -r -d $'\036' slug plan phases pr task; do
    if [ -n "$plan" ]; then srcs=("$plan"$'\t'"$phases")
    else mapfile -t srcs < <(task_plan_phases "$task")
    fi
    for src in "${srcs[@]}"; do
      path=${src%%$'\t'*}; path=${path/#\~/$HOME}
      [ -n "${canon[$path]+x}" ] || canon[$path]=$(realpath -m -- "$path")
      phases=${src#*$'\t'}
      for p in ${phases//,/ }; do
        [[ "$p" =~ ^[0-9]+$ ]] && printf '%s\t%s\t%s\t%s\n' "${canon[$path]}" "$((10#$p))" "$slug" "${pr:--}"
      done
    done
  done < <(awk "$LANDED_ITEMS_AWK" "$@" 2>/dev/null)
}

# plan_landed <plan> -> "<phase>\t<slug>" for each phase of <plan> a done item landed (landed_phase_rows).
# finished_ok reads only the chain slug, so a phase landed under another slug with its box left unticked ran
# again (ar-1613: snuggly-hamster P6, landed by dup-flaky-p6-vocabulary in #1267, queued again by auto:plans on 2026-11-10).
plan_landed() {
  local canon pl ph sl fs=()
  canon="$(realpath -m -- "$1")"
  mapfile -t fs < <(grep -rlF --include='*.md' -- "/$(basename "$1")" "$AQ_DIR/done" 2>/dev/null)
  while IFS=$'\t' read -r pl ph sl _; do
    [ "$pl" != "$canon" ] || printf '%s\t%s\n' "$ph" "$sl"
  done < <(landed_phase_rows "${fs[@]}")
}

# cmd_plan_drift -> "<plan>\tP<n>\t<slug>\t<pr>" for each phase a done item landed ok (landed_phase_rows, the
# read plan_landed makes) whose box in its plan is still open, and exit 1 with any. It ticks nothing: a silent
# fixer would hide the next landing that skipped agent-land's tick (yes-it-s-moving-zippy-wilkes P3). fleet-dispatch
# reap logs it beside phases-resolve, and the Sentinel watch queue-plan-drift goes red on it. A superseded plan's
# open phase is another plan's (plan_superseded), so it is no drift; a plan file gone is not read.
cmd_plan_drift() {
  [ $# = 0 ] || die "usage: agent-queue plan-drift"
  [ -d "$AQ_DIR/done" ] || return 0
  local fs=() plans=() rows out p
  # the items that name a plan at all: plan:, or a task line task_plan_phases reads
  mapfile -t fs < <(grep -rlZ --include='*.md' '^status: ok' "$AQ_DIR/done" 2>/dev/null \
    | xargs -0 -r grep -lE '^plan: .|^(Phase |P)[0-9]+ of |^Phases? [0-9]+.* of the plan |Plan: .*\.md phase' 2>/dev/null)
  rows=$(landed_phase_rows "${fs[@]}" | sort -u)
  [ -n "$rows" ] || return 0
  # only a plan with a box still open can drift: one grep keeps those
  mapfile -t plans < <(cut -f1 <<<"$rows" | sort -u | while IFS= read -r p; do [ -f "$p" ] && printf '%s\n' "$p"; done \
    | xargs -r -d '\n' grep -l -- '^[-*] \[ \] ' 2>/dev/null)
  [ "${#plans[@]}" -gt 0 ] || return 0
  out=$(jq -rRn --rawfile ph <(awk -v mode=list -v multi=1 -v supf=<(awk "$_PLAN_SUP_AWK" "${plans[@]}") "$_PLAN_PHASES_AWK" "${plans[@]}") \
    "$PHASE_LIST_JQ"'
    def tsv2: index("\t") as $i | [.[:$i], .[$i + 1:]];
    (reduce ($ph | split("\n")[] | select(. != "") | tsv2) as $l ({}; .[$l[0]] += [$l[1]])
      | map_values(phase_list | map(select(.state == "open") | .n | tostring))) as $O
    | inputs | split("\t") as $r
    | select(any(($O[$r[0]] // [])[]; . == $r[1]))
    | "\($r[0])\tP\($r[1])\t\($r[2])\t\($r[3])"' <<<"$rows") || die "plan-drift: the plans' phase lists could not be read"
  [ -n "$out" ] || return 0
  printf '%s\n' "$out"
  return 1
}

# phases_landed_by <phases>: the item that landed every one of <phases> (space-separated), from add_plan's
# landed map (plan_landed); 1 when one of them is not landed.
phases_landed_by() {
  local p by=''
  for p in $1; do [ -n "${landed[$p]:-}" ] || return 1; by="${landed[$p]}"; done
  [ -n "$by" ] && echo "$by"
}

plan_phase_task() { [[ "$1" =~ $PHASE_BRIEF_RE ]] && [ -f "${BASH_REMATCH[3]}" ]; }

# plan_items_live <plan> -> the slugs of the plan's items already active, the calling session's own not counted
# (live_owner plan, which stops the command when the queue cannot be read).
plan_items_live() {
  local out
  out="$(live_owner plan "$1" "${AGENT_QUEUE_ITEM:-}")"
  cut -f1 <<<"$out" | paste -sd' '
}

# plan_takes_rank <rows> <plan priority> <plan> -> "<slug><TAB><taken row ids><TAB><priority><TAB><needs tags>" for
# each phase item of add_plan's rows (its 6th column holds the phase names) that `takes <row-id>`: the higher of the
# plan's priority and each taken row's, the board being the one place a row's priority lives, and the item tag
# needs:<x> of each #needs/<x> on a taken row (the inverse of storyfile.rs needs_tags): a phase that takes a
# #needs/cluster row starts only where the cluster login is, as the row promoted alone would (row_item_tags;
# hc-2240's phase ran on hp-victus, ar-10314). The store op phase-takes reads the marker (crate::plans), and agent-land reads it again to close
# the rows. The board is read once, before anything is written; a read that fails dies, and a taken row that is not
# open is warned about and gives no priority and no tag. A tag two rows share is kept once by add_plan_queue's merge.
plan_takes_rank() {
  local s0 tk board="" rid ro rp rn p0 needs i slugs=() ids=()
  # one read for every phase: "slug \t names" in, "slug \t taken ids" out for each that takes a row
  tk="$(cut -f1,6 <<<"$1" | aq_store phase-takes)" || die "--plan $3: agent-queue store phase-takes failed (nothing was added)"
  while IFS=$'\t' read -r s0 rid; do [ -z "$s0" ] || { slugs+=("$s0"); ids+=("$rid"); }; done <<<"$tk"
  [ "${#slugs[@]}" -gt 0 ] || return 0
  board="$(notes board --json 2>/dev/null)" && [ -n "$board" ] || die "--plan $3: a phase takes a board row and notes board --json failed, so its priority is unknown (nothing was added)"
  for i in "${!slugs[@]}"; do
    p0="$2" needs=''
    for rid in ${ids[$i]}; do
      IFS='|' read -r ro rp rn < <(jq -r --arg id "$rid" "$ROW_TAGS_JQ"'[.rows[]? | select(.id == $id and (.state == "open" or .state == "doing"))] | first | if . == null then "|" else ["open", .priority // "", (row_tags | map(select(startswith("needs/")) | "needs:" + .[6:]) | join(" "))] | join("|") end' <<<"$board") || die "--plan $3: notes board --json was not JSON (nothing was added)"
      if [ -z "$ro" ]; then echo "agent-queue: ${slugs[$i]} takes $rid, which is not an open row on any board: no priority or tag to inherit from it" >&2; continue; fi
      needs+="${rn:+ $rn}"; [ -z "$rp" ] || [ "$(prio_rank "$rp" || echo 9)" -ge "$(prio_rank "$p0" || echo 9)" ] || p0="$rp"
    done
    printf '%s\t%s\t%s\t%s\n' "${slugs[$i]}" "${ids[$i]}" "$p0" "${needs# }"
  done
}

# takes_field <ranked> <slug> <column> [<default>] -> that column of the slug's plan_takes_rank line, else the default.
takes_field() { local v; v="$(awk -F'\t' -v s="$2" -v c="$3" '$1 == s { print $c; exit }' <<<"$1")"; printf '%s\n' "${v:-${4-}}"; }

# takes_suffix <ranked> <slug> -> the --dry-run tail of a phase that takes rows: TAB takes <ids> TAB priority <p>.
takes_suffix() { local t; t="$(takes_field "$1" "$2" 2)"; [ -z "$t" ] || printf '\ttakes %s\tpriority %s' "$t" "$(takes_field "$1" "$2" 3)"; }

# takes_raised <ranked> <plan priority> -> succeeds when a taken row raised some phase above the plan's priority:
# that phase starts at its own priority, even in a low plan.
takes_raised() { awk -F'\t' -v p="$2" '$1 != "" && $3 != p { r = 1 } END { exit !r }' <<<"$1"; }

# add_plan: add --plan (cmd_add_plan), reading its locals. One item per unchecked phase, in checklist
# order, each `after:` --after alone unless its line names a phase it needs, carrying `plan:` and
# `phases:` (its checklist numbers). A phase line with `(with N)` joins phase N's item when
# phase N is open too, for phases that share a branch; the item runs where its first phase is.
# A phase line declares its own wait: no marker or `(independent)` waits on --after alone, `(after N; needs <result>)`
# on the item carrying earlier phase N (`(after N, M; needs ...)` on several; on --after alone when all
# landed; refused when one is deferred). The marker must name the result the phase consumes: one with no
# `needs`, one whose reason is a shared file, and one that does not parse are refused. A `(with N)` line
# takes its item's wait, so a marker on it is refused. Every slug is checked before any item is written.
#
# plan_groups <plan> -> the plan's open phases grouped into items, one JSON array, or the marker error
# (`store plan-groups`, the fleet crate's src/queue/plan.rs: the markers' one definition). It
# depends on the file alone, so every caller reads the markers the same way: add_plan, a session's add
# (which files only a board row, so it checks here before filing it) and `add --plan --check`, which
# plan-standard.sh runs on a plan at ExitPlanMode.
plan_groups() {
  local planf="$1" groups rc=0
  groups="$(plan_phase_list "$planf" | aq_store plan-groups 2>&1)" || rc=$?
  # Exit 1 alone is a marker error; plan_fix_row and plan-standard.sh read this prefix as a broken plan,
  # so a failed call (64: a binary without the op, a bad list) says so instead.
  case $rc in
    0) ;;
    1) die "--plan $planf: could not read its Phases checklist: $groups" ;;
    *) die "--plan $planf: store plan-groups failed (exit $rc): $groups" ;;
  esac
  printf '%s\n' "$groups"
}

# plan_check_markers <plan> <check>: add --plan reads the plan's markers before anything else. A session's
# add files only a board row, and a marker the parser refuses would otherwise surface at dispatch's promote,
# long after the plan was written. With <check> that is all: exit 0 when they parse.
plan_check_markers() {
  [ -f "$1" ] || die "--plan $1: no such file"
  plan_groups "$(realpath "$1")" >/dev/null || exit $?
  [ -z "$2" ] || exit 0
}

# plan_epic_ask <plan> <project> <dry>: a plan whose `epic: new` line was never proposed (its session ended
# before the human approved it) becomes one approval ask, so the plan is not left in a file nothing reads
# (2026-11-30: a session parked such a plan in improvements.md and it never ran). `approve` runs
# plan-epic-answer, which files the epic and queues the phases; `drop` leaves the plan unqueued. The ask
# belongs to no session (as settle_post's), and a plan with an ask in any state but cancelled posts no second
# one, so a drop is not asked again. A dry run posts none. Prints that ask's id, or nothing when there is none.
plan_epic_ask() {
  local planf="$1" project="$2" dry="$3" slug title id
  slug="$(basename "$planf" .md)"
  [ -z "$dry" ] || return 0
  id="$(env AGENT_ASK_ROOT="$AQ_ASKS" PROJECT_MAP_FILE="$AQ_MAP" "$AQ_ASK" list --all 2>/dev/null | awk -F'\t' -v r="plan-epic-answer $planf " '$4 != "cancelled" && index($0, r) { print $1; exit }')"
  if [ -z "$id" ]; then
    title="$(plan_epic_new "$planf")"
    id="$(env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM -u TMUX -u TMUX_PANE -u AGENTCTL_NAME \
      AGENT_ASK_ROOT="$AQ_ASKS" PROJECT_MAP_FILE="$AQ_MAP" \
      "$AQ_ASK" post ${project:+--project "$project"} --kind approval \
      --options 'approve=file the epic and queue the plan'"'"'s phases|drop=leave the plan unqueued' --recommend approve \
      --why 'a plan that was never approved is work nobody queued' \
      --context "Plan $planf proposes $title and its session ended before it was approved, so agent-queue add --plan refused it. Approve files that epic and queues every open phase; drop leaves it in the plan store." \
      --resume "run: plan-epic-answer $planf ${project:-$(project_of_cwd)}" \
      "Approve the plan $slug and its new epic: ${title:0:50}?" </dev/null | tail -n 1)" || id=""
    [[ "$id" =~ ^[A-Za-z0-9_-]+$ ]] || id=""
  fi
  [ -z "$id" ] || printf '%s\n' "$id"
}

# plan_epic_gate <plan> <dry> <project>: an `epic: new` proposal (plan-approved.sh) is the epic the plan's phases
# go under. While inbox-triage has it, or its record cannot be read, nothing is filed and a promote
# retries next pass (exit AQ_EX_HELD); once dropped, the plan needs an epic before it runs; one never
# proposed becomes an ask to the human (plan_epic_ask). A settled one is written into the plan
# (plan_epic_settle), except on a dry run.
plan_epic_gate() {
  local planf="$1" dry="$2" project="$3" verdict ask
  verdict="$(plan_epic_verdict "$planf")"
  case "$verdict" in
    "epic "*) [ -n "$dry" ] || plan_epic_settle "$planf" "${verdict#epic }" || true ;;
    pending|unknown)
      if [ "$verdict" = pending ]; then echo "agent-queue: $planf waits on its epic: new proposal in inbox-triage (notes log --trace '$(plan_epic_tag "$planf")'); nothing filed" >&2
      else echo "agent-queue: $planf: the verdict on its epic: new proposal could not be read (notes log --trace failed); nothing filed" >&2; fi
      exit "$AQ_EX_HELD" ;;
    dropped*) die "$planf: its epic: new proposal was dropped (${verdict#dropped }): name an open epic on its epic: line, or propose another" ;;
    none) ask="$(plan_epic_ask "$planf" "$project" "$dry")"
      die "$planf: its epic: new line was never proposed (plan-approved.sh proposes it when the plan is approved)${ask:+; ask $ask asks the human to approve it}: otherwise name an open epic on its epic: line, or file the epic and write its id there" ;;
  esac
}

# add_plan's first step: the plan read, its project, its live items and the rows and ranks of its phases, into add_plan's locals.
add_plan_load() {
  [ -f "$planf" ] || die "--plan $planf: no such file"
  planf="$(realpath "$planf")"
  groups="$(plan_groups "$planf")" || exit $?
  [ -n "$project" ] || project="$(project_of_cwd)"
  [ -n "$project" ] || die "no --project, and this directory is not a repo project-map knows"
  project="$(project_resolve "$project")" || die "unknown project: $project (no checkout for it in $AQ_MAP)"
  plan_epic_gate "$planf" "$dry" "$project"
  # Its items already active (the calling session's own not counted): a chain slug among them must hold the
  # phases the plan gives it now (add_plan_scan).
  taken="$(plan_items_live "$planf")" || exit $?
  # A sub-phase line is no queue item: its number is not an integer, so no item's `phases:` can carry it.
  subs="$(plan_phase_list "$planf" | jq -r '[.[] | select(.state == "open" and (.n | type) == "string") | .n] | join(" ")')"
  [ -z "$subs" ] || echo "agent-queue: skipped open sub-phase(s) $subs of $planf: queue each as an item of its own" >&2
  [ "$(jq length <<<"$groups")" -gt 0 ] || die "--plan $planf: no unchecked phase in its ## Phases checklist$(plan_superseded "$planf" && echo ' (the plan is superseded: its phases are another plan'"'"'s)')"
  prefix="$(slugify "${slug:-$(basename "$planf" .md)}" | cut -c1-32 | sed 's/-$//')"
  [ -n "$prefix" ] || die "could not derive a slug prefix; pass --slug"
  rows="$(plan_item_rows "$prefix" "$planf" <<<"$groups")"
  ranked="$(plan_takes_rank "$rows" "$priority" "$planf")" || exit 1
  # --keep names the first phase item to write (a joined group `P1 + P2` is kept by either number): a later one would run
  # ahead of the phases it waits on, and one held to a time cannot run now.
  [ -z "${keep:-}" ] || IFS=$'\t' read -r _ _ kph _ _ _ kat < <(head -n1 <<<"$rows")
  [ -z "${keep:-}" ] || [[ " $kph " == *" $keep "* ]] || die "--keep $keep: it is not the first open phase of $planf, so it waits on an earlier one (nothing was added)"
  [ -z "${keep:-}" ] || [ -z "$kat" ] || die "--keep $keep: that phase is held to a time (nothing was added)"
}

# add_plan's second step: the phases an earlier add left on a board row or in the queue, checked against the chain, and --after
# read as add reads it (add_gates: an item slug, a finished item or an open board row id).
add_plan_scan() {
  # A phase an earlier add filed on its board row (plan_phase_rows), open behind a gate or with its gate taken off,
  # waits there: a second add keeps it on that row (rowof: its slug -> row id) and files only the phases on no row
  # and in no item, so a line added to a filed chain mid-flight is filed once. A started row's phase is its item's
  # (rowup: its slug -> <project>:<row id>, promoted_holder). A gated row naming the plan with no phase number on it
  # (the plan's own row) refuses the add, as the chain is not filed yet.
  rowof=() rowph=() rowup=()
  board="$(notes board --json 2>/dev/null)" || board=''
  # The epic the plan names, which a phase row is a child of: put on each phase too (add_plan_queue).
  pepic="$(plan_epic "$planf")"
  local mid_id mid_state mid_gated mid_ph mid_proj plain=''
  while IFS=$'\x1f' read -r mid_id mid_state mid_gated mid_ph mid_proj; do
    [ -n "$mid_id" ] || continue
    if [ -z "$mid_ph" ]; then [ -z "$mid_gated" ] || [ "$mid_state" != open ] || plain+="${plain:+ }$mid_id"
    elif [ "$mid_state" = open ]; then rowof["$prefix-p${mid_ph%% *}"]="$mid_id" rowph["$mid_id"]="$mid_ph"
    else rowup["$prefix-p${mid_ph%% *}"]="$mid_proj:$mid_id" rowph["$mid_id"]="$mid_ph"; fi
  done < <(plan_phase_rows "$board" "$planf" "$pepic")
  # gate: none
  [ -z "$plain" ] || die "phases of $planf already wait on the board: rows $plain (nothing was added; queue a phase that is not on one with a plain add)"
  # Each open phase a live item already holds, under any slug (phases_holder), is kept on that item and the
  # rest are queued after it: an add that stopped part way (a lock it timed out on, ar-2922), the calling
  # session's own item, a phase promoted from its board row (ar-8087) and a phase queued again by hand
  # (p7r). A chain slug in the queue whose phases: name other phases than the plan gives it now refuses the add; one that claims no phase is the phase its slug stands for.
  # --phase (picked) queues only the named phases; one that waits on an open phase no item holds and
  # --phase does not name refuses it, as that wait would be on a slug with no item.
  local p deps
  # The phases another item landed (plan_landed; phases_landed_by names that item): read here, as a picked
  # phase may wait on one.
  landed=()
  [ -n "$repeat" ] || while IFS=$'\t' read -r ln lsl; do landed[$ln]="${landed[$ln]:-$lsl}"; done < <(plan_landed "$planf")
  local openph
  openph=" $(cut -f3 <<<"$rows" | paste -sd' ') "
  for p in $picked; do
    [[ "$openph" == *" $p "* ]] || die "--phase $p: $planf has no open phase $p (nothing was added)"
  done
  fresh=()
  while IFS=$'\t' read -r s dep ph text _; do
    by="$(phases_holder "$ph")" || exit $?
    [ -n "$by" ] || by="$(phase_row_holder "$s" "$ph")" || exit $?
    if [ -n "$by" ]; then holder[$s]="$by"
    elif [ -n "${rowof[$s]:-}" ]; then
      [ "${rowph[${rowof[$s]}]}" = "$ph" ] || plan_row_split "$s" "${rowof[$s]}" "$ph" "$text"
    elif [[ " $taken " == *" $s "* ]]; then
      plan_claimless_holder "$s" "$ph" || die "$s is queued with other phases than $planf gives it now (nothing was added)"
      holder[$s]="$s"
    elif phase_picked "$ph"; then
      fresh+=("$s")
      deps=''; [ "$dep" = base ] || for d in ${dep//,/ }; do deps+=" $prefix-p$d"; done
      for d in $deps; do
        [ -z "${unpicked[$d]:-}" ] || [ -n "$(finished_ok "$d")" ] || phases_landed_by "${unpicked[$d]}" >/dev/null ||
          die "phase $ph of $planf waits on $d, the item of an open phase no item holds and --phase does not name: name that phase too, or mark the line (independent) or (after N; needs <result>) (nothing was added)"
      done
    else unpicked[$s]="$ph"; fi
  done <<<"$rows"
  [ -z "$after" ] || (add_gates "${fresh[0]:-$prefix}" "$after" "") || exit 1
  # gate: none
  [ ${#fresh[@]} -gt 0 ] || die "the phases of $planf${picked:+ named by --phase} are already queued or filed:$( [ ${#holder[@]} = 0 ] || printf ' %s' "$(printf '%s\n' "${holder[@]}" | sort -u | paste -sd' ')")${rowof[*]:+$([ ${#holder[@]} = 0 ] || echo ,) rows $(printf '%s\n' "${rowof[@]}" | sort -V | paste -sd' ')} (nothing was added)"
  for s in "${fresh[@]}"; do [ -z "$(find_item "$s")" ] || die "already in the queue: $s (nothing was added)"; done
}

# plan_phase_rows <board json> <plan> <epic> -> "<id> US <state> US <1 when gated> US <phases> US <project>" (US the unit
# separator: read collapses an empty tab field) for each open or started board row that stands for phases of <plan>:
# its details carry add_plan's brief naming the plan's file ("Phases 4 and 5 of the plan <path>/<file>": "4 5"), or,
# with a brief naming no plan, it is a child of the plan's epic (#of/<epic>) whose title carries plan_phase_title's
# label with the plan's whole heading ("(P4, <heading>)", "(P4+5, <heading>)"), as a row triage retitled keeps it.
# The heading is what tells this plan's P1 from another's under one epic (48 plans share ar-1282), and a cut one
# ("Fix CI" of "Fix CI flake") could be another plan's whole one, so a plan with no heading, a cut one or a bare
# "(P4)" label matches by brief alone. A row whose brief names the plan with no phase number prints
# none. Nothing when the board was not read.
plan_phase_rows() {
  jq -r --arg p "$2" --arg e "${3,,}" --arg h "$(printf '%s\0' "$2" | plan_headings | cut -f2)" "$PLAN_ITEMS_JQ $BOARD_GATED_JQ"'.rows[]? | select(.id != null and (.state == "open" or .state == "doing"))
    | ((.details // []) | if type == "array" then join(" ") else tostring end | gsub("[\t\n]"; " ")) as $d
    | (if ({task: $d} | names_plan($p)) then (first($d | capture("(^|\\s)Phases? (?<n>[0-9]+( and [0-9]+)*) of the plan ").n | gsub(" and "; " ")) // "")
      elif $e != "" and $h != "" and ($d | contains(" of the plan ") | not) and any(.tags[]?; ascii_downcase == "of/" + $e)
      then first(.text // "" | capture("\\(P(?<n>[0-9]+([+][0-9]+)*), (?<h>[^)]+)\\)") | select(.h == $h) | .n | gsub("[+]"; " "))
      else empty end) as $ph
    | [.id, .state, (if gated then "1" else "" end), $ph, (.project // "")] | join("\u001f")' <<<"$1" 2>/dev/null || true
}

# phase_row_holder <slug> <phases> -> the item of the started row add_plan_scan read as <phases> (promoted_holder), or
# nothing for a phase on an open row (plan_row_split owns its phase mismatch) or on none. Refuses the add when the
# started row add_plan_scan read for <slug> holds other phases than <phases>.
phase_row_holder() {
  local r="${rowup[$1]:-}"
  [ -n "$r" ] || return 0
  r="${r##*:}"
  # gate: none
  [ "${rowph[$r]}" = "$2" ] || die "row $r holds phases ${rowph[$r]} of $planf, which gives $1 phases $2 now (nothing was added; keep each filed phase's P<N> label)"
  promoted_holder "${rowup[$1]}" "$2"
}

# promoted_holder <project>:<row id> <phases> -> the item that works the started board row add_plan_scan read as <phases>
# of the plan (rowup): the live item on that row (live_owner row: one promoted from it is named after it, from:
# board:<row>; a hand session's carries row:), else the row's item that closed ok; nothing, with a warning, when the
# row's item is here and closed not ok (a stale started row, so the phase is queued afresh). Refuses the add when no
# item here works it: a row promoted on another host reaches this queue when store-sync pulls its item. Why: ar-10172,
# promoted on razer-laptop, was pulled here 20 s after an add --plan that queued its phase 1 again and gated phase 3 on
# the copy (ar-10444).
promoted_holder() {
  local id="${1##*:}" own
  own="$(live_owner row "$1" "")" || exit $?
  own="${own%%$'\t'*}"
  [ -n "$own" ] || [ -z "$(finished_ok "$id" "" "board:$1")" ] || own="$id"
  if [ -n "$own" ]; then printf '%s\n' "$own"
  elif [ -n "$(find_item "$id" any)" ]; then
    echo "agent-queue: row $id stands for phases $2 of $planf and is started, but its item $id closed not ok: queued the phase afresh (notes ptask ${1%%:*} unstart $id returns the row)" >&2
  else
    die "row $id stands for phases $2 of $planf and is started, but no item in this queue works it: an item promoted on another host is here once store-sync pulls it, so run the same add again then; if no host works it, notes ptask ${1%%:*} unstart $id and run it again (nothing was added)"
  fi
}

# plan_row_split <slug> <row id> <phases> <brief>: add_plan_scan found row <row id>, filed for phases joined by
# (with N), holding more phases than the plan gives <slug> now. When the plan gives each phase the row drops
# elsewhere (another gated row, a live item, landed or ticked), the split is done and the row is narrowed to
# <phases> (add_plan_narrow, before anything is written); a dropped phase nothing holds, or a phase the row
# lacks, may be a renumbered line, so that refuses, naming the row and its fix. Why: ar-10460 kept P124-127
# after P125-127 got their own rows, and every add --plan of that plan was refused (ar-10497).
plan_row_split() {
  local s=$1 id=$2 ph=$3 was=${rowph[$2]} d r own extra='' loose='' ticked why proj prof lane
  for d in $ph; do [[ " $was " == *" $d "* ]] || extra+=" $d"; done
  if [ -z "$extra" ]; then
    ticked=" $(plan_phase_list "$planf" | jq -r '[.[] | select(.state == "done") | .n | tostring] | join(" ")') "
    for d in $was; do
      [[ " $ph " != *" $d "* ]] && [ -z "${landed[$d]:-}" ] && [[ "$ticked" != *" $d "* ]] || continue
      for r in "${!rowph[@]}"; do [ "$r" = "$id" ] || [[ " ${rowph[$r]} " != *" $d "* ]] || continue 2; done
      own="$(live_owner plan "$planf#$d" "")" || exit $?
      [ -n "${own%%$'\t'*}" ] || loose+=" $d"
    done
    # The row's details with its joined brief line (the one the scan read) swapped for <brief>; none when no line reads so.
    if [ -z "$loose" ] && nbrief[$s]="$(jq -er --arg id "$id" --arg p "$(basename "$planf")" --arg b "$4" --arg re '(^|\s)Phases? [0-9]+( and [0-9]+)* of the plan ' '
      first(.rows[]? | select(.id == $id)) | (.details // []) | (if type == "array" then . else [tostring] end)
      | reduce .[] as $l ({o: [], hit: false}; if (.hit | not) and ($l | test($re)) and ($l | contains($p))
          then .o += [$b] | .hit = true else .o += [$l] end) | select(.hit) | .o | join("\n")' <<<"$board")"; then
      narrow[$s]="$ph"; return 0
    fi
  fi
  if [ -n "$extra" ]; then why="and phase(s)$extra are not on that row"
  elif [ -n "$loose" ]; then why="and phase(s)$loose it would drop are on no other row or item"
  else why="and no one detail line of the row names those phases and the plan's file, so it cannot be narrowed here"; fi
  IFS=$'\x1f' read -r proj prof lane < <(plan_row_where "$id") || true
  # gate: none
  die "row $id holds phases $was of $planf, which gives $s phases $ph now, $why (nothing was added; keep each filed phase's P<N> label, or, if the plan split the row, narrow it: notes ${prof:+--profile $prof }ptask ${proj:-<project>} $([ "${lane:-agent}" = agent ] && echo '--owner agent ')edit $id --allow-unbriefed --brief '<the brief for phases $ph>')"
}

# plan_row_where <row id> -> "<project>\x1f<profile>\x1f<lane>" of that row on add_plan's board read. A unit
# separator, not a tab: read collapses an empty whitespace field, so no profile would shift the lane.
plan_row_where() {
  jq -r --arg id "$1" 'first(.rows[]? | select(.id == $id) | [.project, (.profile // ""), (.owner // "agent")]) | join("\u001f")' <<<"$board" 2>/dev/null || true
}

# add_plan_narrow: each row plan_row_split found split by the plan gets the brief it built (the plan's brief for
# its phases now in place of the joined one, its other detail lines kept), and its P label (`(P124+125` -> `(P124`) in its
# text, so the next add --plan reads it as the plan does. Runs after every check and before any phase is written.
# A dry run prints the narrowing. A brief that cannot be written refuses the add; a label only warns, as the
# scan reads the brief.
add_plan_narrow() {
  local s id was ph proj prof lane flag text out
  for s in "${!narrow[@]}"; do
    id="${rowof[$s]}" was="${rowph[${rowof[$s]}]}" ph="${narrow[$s]}"
    if [ -n "$dry" ]; then echo "would narrow row $id ($s) from phases ${was// / and } to ${ph// / and } of $planf"; continue; fi
    IFS=$'\x1f' read -r proj prof lane < <(plan_row_where "$id") || true
    flag=(); [ "${lane:-agent}" != agent ] || flag=(--owner agent)
    # gate: none
    out="$(notes ${prof:+--profile "$prof"} ptask "${proj:-?}" "${flag[@]}" edit "$id" --allow-unbriefed "--brief=${nbrief[$s]}" 2>&1)" ||
      die "row $id holds phases $was of $planf, which gives $s phases $ph now, and its brief was not narrowed: ${out##*$'\n'} (nothing was added)"
    rowph[$id]="$ph"
    text="$(jq -r --arg id "$id" 'first(.rows[]? | select(.id == $id) | .text) // ""' <<<"$board")"
    for out in "," ")"; do
      [[ "$text" == *"(P${was// /+}$out"* ]] || continue
      notes ${prof:+--profile "$prof"} ptask "$proj" "${flag[@]}" edit "$id" "--text=${text/"(P${was// /+}$out"/"(P${ph// /+}$out"}" >/dev/null 2>&1 ||
        echo "agent-queue: row $id still reads (P${was// /+}: notes ${prof:+--profile $prof }ptask $proj ${flag[*]} edit $id --text '<its text with (P${ph// /+}>'" >&2
      break
    done
    echo "agent-queue: narrowed row $id ($s) from phases ${was// / and } to ${ph// / and } of $planf, as the plan split them" >&2
  done
}

# plan_claimless_holder <slug> <phases>: the live item <slug> of add_plan's plan holds the one phase <phases> its slug
# stands for, though it claims none (ar-8409): no phases: field, and its task names no other phase of the plan. A
# phases: that names others, a joined group or a task that names another phase refuses (1).
plan_claimless_holder() {
  local f b body
  [[ "$2" != *" "* ]] || return 1
  f="$(find_item "$1")" && [ -n "$f" ] && [ -z "$(fm_get "$f" phases)" ] || return 1
  b="$(basename "$planf" | sed 's/[][\\.*^$/]/\\&/g')"
  body="$(fm_body "$f")"
  # each phase number the task names of this plan: "Phase 4 of the plan <file>", "P4 of <file>", "<file> phase p4"
  [ -z "$({ grep -oiE "(phases? [0-9]+( and [0-9]+)*|(^|[^[:alnum:]])p[0-9]+) of (the plan )?[^:]*$b" <<<"$body" | sed -E 's/ of .*//'
    grep -oiE "[^[:space:]]*$b phase p?[0-9]+" <<<"$body" | sed -E 's/.*phase //I'; } | grep -oE '[0-9]+' | grep -vxFm1 "$2")" ]
}

# phases_holder <phases> -> the live item that holds every one of <phases> (space-separated) of add_plan's
# plan, by its plan: and phases: or its brief (live_owner plan), whatever its slug and the calling session's
# own included; nothing when no item holds them. Two items holding a group the plan gives as one item now,
# one holding only part of it, or a holder whose phases: names more (a group the plan has split since)
# refuses the add.
phases_holder() {
  local p own by='' first=1 f
  for p in $1; do
    own="$(live_owner plan "$planf#$p" "")" || return $?
    own="${own%%$'\t'*}"
    if [ -n "$first" ]; then by="$own" first=''
    elif [ "$own" != "$by" ]; then die "phases $1 of $planf are one item now, but phase ${1%% *} is held by ${by:-no item} and phase $p by ${own:-no item} (nothing was added)"; fi
  done
  if [ -n "$by" ] && f="$(find_item "$by")" && [ -n "$(fm_get "$f" plan)" ] && [ "$(fm_get "$f" phases)" != "$1" ]; then
    die "$by is queued with other phases than $planf gives it now: $(fm_get "$f" phases), not $1 (nothing was added)"
  fi
  printf '%s\n' "$by"
}

# phase_picked <phases>: add_plan queues the group: no --phase was given, or it names one of <phases>.
phase_picked() {
  local p
  [ -n "$picked" ] || return 0
  for p in $1; do [[ " $picked " == *" $p "* ]] && return 0; done
  return 1
}

# plan_kept_holder <slug> <holder> <phases>: add_plan_queue keeps a phase on the live item that holds it
# (add_plan_scan's holder) and says which; a kept item queued by an earlier add counts as added while it is
# queued (kept_queued), and its row is what a phase that names it waits on (plan_row_key). Reads and sets add_plan's added and pend.
plan_kept_holder() {
  local s="$1" by="$2" ph="$3"; plan_row_key "$s" "$by"
  if [ "$by" = "${AGENT_QUEUE_ITEM:-}" ]; then echo "agent-queue: kept $by, this session's own item" >&2
  elif [ "$by" = "$s" ]; then echo "agent-queue: kept $s, queued by an earlier add of $planf" >&2; ! kept_queued "$s" || added+=("$s")
  elif [[ "$ph" == *" "* ]]; then echo "agent-queue: kept $by, which holds phases ${ph// / and } of $planf under its own slug" >&2
  else echo "agent-queue: kept $by, which holds phase $ph of $planf under its own slug" >&2; fi
  [ ${#pend[@]} = 0 ] || echo "agent-queue: $by is an item, not a row, so it is not gated on ${pend[*]}: set its after: by hand if it must wait" >&2
}

# add_plan's third step: the plan row put on the plan's rows: line (add_plan_scan read the phases another item landed).
add_plan_landed() {
  # Promoted from its plan row: the row goes on the plan's `rows:` line before any phase is written, so
  # a chain this add leaves short still closes it with its last phase.
  # A plan whose every phase already landed queues nothing, so its row goes on no rows: line (promote
  # hands such a row back with a failed verdict).
  # A phase another item landed (plan_landed, read by add_plan_scan) counts as landed too: phases_landed_by names that item.
  if [ -n "${plan_row:-}" ]; then
    open=''
    while IFS=$'\t' read -r s0 _ ph0 _; do
      if [ -n "$repeat" ] || { [ -z "$(finished_ok "$s0")" ] && ! phases_landed_by "$ph0" >/dev/null; }; then open=1; break; fi
    done <<<"$rows"
    [ -n "$open" ] || { echo "agent-queue: every phase of $planf already landed; tick its boxes (nothing was added)" >&2; exit "$AQ_EX_FINISHED"; }
    if [ -n "$dry" ]; then echo "would put row $plan_row on the rows: line of $planf"
    else plan_rows_add "$planf" "$plan_row" || die "could not put row $plan_row on the rows: line of $planf (nothing was added)"; fi
  fi
}

# plan_dep_wait <dep> [<rows the phase takes>]: sets wait, what a phase of dep (plan_groups: base, or the phases its line names) waits on,
# and pend, the named phases this add filed, which a phase kept on a row or an item waits on too.
plan_dep_wait() {
  pend=() wait=''; [ "$1" != base ] || { wait="$after"; return 0; }
  # A phase that takes a row waits on an item that has one (ar-6672): the taken row keeps its own brief,
  # so gating it would leave no item to carry the plan phase.
  for d in ${1//,/ }; do local k="${key[$prefix-p$d]:-}"; [ -z "${2:-}" ] || [ -z "${item_key[$prefix-p$d]:-}" ] || k=''
    wait+="${wait:+,}${k:-${holder[$prefix-p$d]:-${landed_as[$prefix-p$d]:-$prefix-p$d}}}"
    [[ " ${filed[*]} " != *" $prefix-p$d "* ]] || pend+=("$prefix-p$d"); done
}

# plan_row_key <phase slug> <item>: key[phase] = the item's board row id, what a phase that names it waits on
# (plan_dep_wait), so that phase is filed as its own row gated #after/<row> and only startable work is queued
# (ar-10518). An item whose row the outbox took has no id yet, so key stays unset and the wait is on the item.
plan_row_key() { local f r; f="$(find_item "$2")" && [ -n "$f" ] && r="$(item_row "$f")" && [ -n "${r#*:}" ] && key[$1]="${r#*:}" item_key[$1]=1; return 0; }

# add_plan's fourth step: each phase kept, skipped, shown or added through cmd_add_one, in checklist order.
# A phase whose item, or another item that names it (plan_landed), already finished ok landed with its box left unticked: it is skipped, never run
# twice, and a phase that names it still goes after it (an ok after: releases at once).
# A phase that names another (after N; needs ...) waits on that phase's row id (key): a queued phase's story row, a
# held one's filed row, or a phase kept on its row. A wait on a row id files the phase as its own board row, gated
# #after/<row> (writers.rs board_gates), so only the chain's startable phases are queued and pull-after queues the
# next when its phase closes ok (ar-10518). A phase whose row the outbox took has no id yet: one that names it waits
# on its item by after: in queued/ (hold_for) until fleet-dispatch reap returns it to its row gated #after/ once
# triage files the rows (reap_held_rows). A row the outbox takes for a held phase (`inboxed`) stops the add.
add_plan_queue() {
  n=0 skipped=0 added=() held=0 pend=() filed=()
  # landed_as: a phase another item landed stands for that item in a later phase's after: (an ok after:
  # releases at once), since its chain slug has no item to wait on.
  key=() item_key=() landed_as=()
  total="$(wc -l <<<"$rows")"
  # The epic the plan names goes on each phase (plan_epic): the add reads no plan file.
  pepic="$(plan_epic "$planf")"
  # Each phase row's title (phase_title in crate::plans), read for every phase in one call, by slug.
  local -A ptitle=(); local s0 t0
  t0="$(cut -f1,3,5 <<<"$rows" | aq_store plan-phase-title --plan "$planf")" || die "--plan $planf: agent-queue store plan-phase-title failed (nothing was added)"
  while IFS=$'\t' read -r s0 ttl; do [ -z "$s0" ] || ptitle[$s0]=$ttl; done <<<"$t0"
  while IFS=$'\t' read -r s dep ph text ttl _ at; do
    ptags="$tags"; for nt in $(takes_field "$ranked" "$s" 4); do [[ " $ptags " == *" $nt "* ]] || ptags="${ptags:+$ptags }$nt"; done
    IFS=$'\t' read -r pprio ptags < <(phase_hold "$(takes_field "$ranked" "$s" 3 "$priority")" "$ptags" "$at")
    plan_dep_wait "$dep" "$(takes_field "$ranked" "$s" 2)"
    # A phase a live item holds is kept on it, ahead of a landed check: a phase queued again after a partial
    # landing is still that item's work, and a phase that names it waits on it.
    if [ -n "${holder[$s]:-}" ]; then plan_kept_holder "$s" "${holder[$s]}" "$ph"; n=$((n + 1)); continue; fi
    why='' by=''
    [ -n "$repeat" ] || why="$(finished_ok "$s")"
    [ -n "$why$repeat" ] || ! by="$(phases_landed_by "$ph")" || { why="phase $ph of $(basename "$planf") already landed on item $by"; landed_as[$s]="$by"; }
    if [ -n "$why" ]; then
      echo "agent-queue: skipped $why; tick its box in $planf" >&2
      skipped=$((skipped + 1)); continue
    fi
    if [ -n "${rowof[$s]:-}" ]; then
      echo "agent-queue: kept $s on its board row ${rowof[$s]}, filed by an earlier add of $planf" >&2
      key[$s]="${rowof[$s]}"
      plan_gate_kept "$s" "${rowof[$s]}" "${pend[@]}"; n=$((n + 1)); continue
    fi
    # An open phase --phase does not name, which no item holds: not queued, and nothing picked waits on it (add_plan_scan).
    if [ -n "${unpicked[$s]:-}" ]; then n=$((n + 1)); continue; fi
    if [ -n "$dry" ]; then
      printf 'would queue %s\tphases %s\tafter %s%s%s\n  %s\n' "$s" "$ph" "${wait:--}" "$(takes_suffix "$ranked" "$s")" "${at:+$'\t'$at $pprio}" "$text"
      filed+=("$s")
    else
      rc=0
      pwhy="$(phase_why "$pprio" "$priority" "$story_why")"
      out="$(AQ_ITEM_PLAN="$planf" AQ_ITEM_PHASES="$ph" AQ_ITEM_PHASE_KEYS="$(phase_keys_of "$planf" "$ph")" AQ_ROWS_FILED="${key[*]}" AQ_ITEM_TAKES="$(takes_field "$ranked" "$s" 2)" \
        cmd_add_one ${project:+--project "$project"} ${keep:+$([[ " $ph " == *" $keep "* ]] && echo --running)} --priority "$pprio" ${pwhy:+--why "$pwhy"} ${ptags:+--tags "$ptags"} ${weight:+--weight "$weight"} \
          --from "$from" --agent "$agent" --slug "$s" --title "${ptitle[$s]:-}" ${pepic:+--epic "$pepic"} ${wait:+--after "$wait"} ${repeat:+--repeat} -- "$text")" || rc=$?
      [ -z "$out" ] || printf '%s\n' "$out"
      if [ "$rc" = 0 ]; then [[ " $ph " == *" ${keep:-x} "* ]] || added+=("$s"); filed+=("$s"); plan_row_key "$s" "$s"   # the kept phase runs already: start_at_add never starts it
      elif [ "$rc" = "$AQ_EX_HELD" ] && [[ "$out" =~ (^|$'\n')"held $s -> "[^:]+:([a-z0-9]+-[0-9]+) ]]; then
        key[$s]="${BASH_REMATCH[2]}" held=$((held + 1)) filed+=("$s")
      # A phase that waits on a board row went to the outbox, which gives it no row id yet to chain on.
      elif [ "$rc" = "$AQ_EX_HELD" ] && [[ "$out" =~ (^|$'\n')"inboxed $s -> " ]]; then
        die "queued $n of $total items from $planf; $s waits on a board row and went to the outbox, so the phases after it have no row id to wait on: once inbox-triage files it, add each with a plain add --after that row id"
      elif [ "$rc" = "$LOCK_BUSY" ] && [ "$held" = 0 ]; then plan_lock_short "$n" "$total" "$planf"
      else plan_add_short "$rc" "$n" "$total" "$planf" "$s" "$held"
      fi
    fi
    n=$((n + 1))
  done <<<"$rows"
  [ "$skipped" -lt "$total" ] || exit "$AQ_EX_FINISHED"
}

# add_plan's last step: the whole chain is written, so each phase whose wait is met starts.
add_plan_start() {
  # The whole chain is written: each phase whose wait is met starts now (start_at_add).
  # A dry run writes nothing, so it starts nothing, even a phase an earlier add queued (ar-7328).
  [ -z "$dry" ] || return 0
  [ "${AGENT_QUEUE_START:-1}" = 1 ] && [ "${#added[@]}" -gt 0 ] && caller_at_hand "$from" || return 0
  # Once per plan, not per phase: the priority and the dispatch hold are the same for every phase.
  takes_raised "$ranked" "$priority" || ! waits_turn "$(basename "$planf")" "$priority" || return 0
  ! dispatch_held "${added[*]}" || return 0
  for s in "${added[@]}"; do f="$(find_item "$s")" && [ -n "$f" ] && start_at_add "$f" "$s" "$(takes_field "$ranked" "$s" 3 "$priority")"; done
}

# add_plan: add --plan (cmd_add_plan), reading its locals (the markers: plan_groups, above).
add_plan() {
  local groups taken subs prefix rows ranked board plain s d dep ph text wait fresh ln lsl s0 ph0 open
  local n total why by skipped added out rc held pend filed at ptags pprio pwhy f pepic
  # each starts empty, not unset: `local -A x` leaves x unset, and bash 5.3 under set -u calls ${#x[@]} of it unbound (add_plan_scan's refusal reads ${#holder[@]})
  local -A rowof=() rowph=() rowup=() landed=() key=() item_key=() landed_as=() holder=() unpicked=() narrow=() nbrief=()
  local kph kat
  add_plan_load
  add_plan_scan
  add_plan_narrow
  add_plan_landed
  add_plan_queue
  add_plan_start
}

# plan_gate_kept <slug> <row id> <slug>...: add_plan kept phase <slug> on its board row, and its line names
# phases this add filed (the rest): the row waits on each of them too, gated after/<its row> (a held
# phase's row id in key, a queued one's own row, item_row),
# beside the gates it has. Reads add_plan's locals key, dry and board. A dry run prints the gate.
plan_gate_kept() {
  local s=$1 id=$2 k r f tags=()
  shift 2
  for k in "$@"; do
    r="${key[$k]:-}"
    if [ -z "$r" ] && f="$(find_item "$k")" && [ -n "$f" ]; then r="$(item_row "$f")" r="${r#*:}"; fi
    [ -z "$dry" ] || r="${r:-<row of $k>}"
    if [ -n "$r" ]; then tags+=("after/$r")
    else echo "agent-queue: $s on row $id is not gated on $k, which has no board row: gate it by hand" >&2; fi
  done
  [ ${#tags[@]} -gt 0 ] || return 0
  if [ -n "$dry" ]; then echo "would gate row $id ($s) on ${tags[*]}"; return 0; fi
  local proj prof lane
  IFS=$'\x1f' read -r proj prof lane < <(plan_row_where "$id") || true
  # gate: none
  gate_row "${proj:-?}:$id" "${prof:-}" "${lane:-agent}" "${tags[@]}" ||
    die "the phases above $s are filed, but its row $id is not gated on them: $GATE_HINT"
  echo "gated row $id ($s) on ${tags[*]}"
}

# phase_keys_of <plan> <phases> -> the JSON array of those phases' keys, in that order; nothing when a
# number names no line, or two.
phase_keys_of() {
  plan_phase_list "$1" | aq_store plan-keys --phases "$2"
}

# phases_resolve <file> [keep-after] -- an item add --plan filed follows its plan's lines as they read now:
# phases:, phase_keys: and a queued item's after: (unless keep-after, a start), the store op phases-resolve
# (fleet src/queue/phaseresolve.rs, which says what it does and why). Called with the lock held; the op reads
# the plan through `glue plan-phases`. AQ_RESOLVE_QUIET: a line it cannot follow is not said. A write arms
# the store hook, as a show, a read verb, arms none of its own.
phases_resolve() {
  local rc=0
  item_write_ok "$1"
  aq_store phases-resolve "$1" ${2:+keep-after} --held ${AQ_RESOLVE_QUIET:+--quiet} --glue "$SPLIT_DIR/agent-queue" 8>&- || rc=$?
  case $rc in
    0) store_hook ;;
    1) ;;
    *) store_rc "$rc" ;;
  esac
}

# phases-resolve --all -- phases_resolve on every queued plan item, each under the lock the op takes:
# fleet-dispatch reap runs it once a pass, so an edited plan line reaches its item with no reader (ar-7789).
cmd_phases_resolve() {
  [ "${1:-}" = --all ] && [ $# = 1 ] || die "usage: agent-queue phases-resolve --all"
  aq_store phases-resolve --all --glue "$SPLIT_DIR/agent-queue" 8>&- || store_rc $?
}

# plan_item_rows <prefix> <plan> < groups -> one TSV row per queue item of add_plan's phase groups:
# slug, dep, phases, brief, phase name (the title is the store op plan-phase-title's), names, at: tag (empty when the phase has no `(at ...)` marker).
plan_item_rows() {
  aq_store plan-item-rows --prefix "$1" --plan "$2"
}

# phase_why <phase priority> <plan priority> <plan --why> -> the #why/ reason a phase's row is filed with, so rank
# can place it (ar-9450): the plan add's own --why while the phase keeps the plan's priority, else epic-turn (work
# in its turn) for a phase at normal, else none: a high reason names evidence a plan does not carry, and no low one
# fits every phase. Each reason belongs to one priority (priority-reasons.tsv), so a phase a taken row or an at:
# hold moved to another priority never carries the plan's reason, which notes would refuse.
phase_why() {
  if [ -n "$3" ] && [ "$1" = "$2" ]; then echo "$3"
  elif [ "$1" = normal ]; then echo epic-turn
  fi
}

# phase_hold <priority> <tags> <at-tag> -> "<priority>\t<tags>" for one plan phase. A phase marked
# `(at <date> <HH:MM>)` waits on that time (its at: hold, filed as its board row's #at/ gate), so it
# is never urgent: an urgent row holds a sprint's cut, and a time wait would hold it for days
# (ar-3833). Only that phase carries the hold.
phase_hold() {
  local prio="$1" tags="$2" at="$3"
  [ -z "$at" ] || { tags="${tags:+$tags }$at"; [ "$prio" != urgent ] || prio=high; }
  printf '%s\t%s\n' "$prio" "$tags"
}

# kept_queued <slug>: the item an earlier add queued is still queued. A try that stopped on the lock
# never reached the start step, so the rerun starts it with the phases it adds itself.
kept_queued() { case "$(find_item "$1")" in */queued/*) ;; *) return 1 ;; esac; }

# plan_lock_short <n> <total> <plan>: a phase add missed the lock, so nothing of that phase was written
# (the add takes the lock first); plan_add_waiting reruns, and the rerun keeps the n before it.
plan_lock_short() {
  echo "agent-queue: the queue stayed locked; queued $1 of $2 items from $3" >&2
  exit "$LOCK_BUSY"
}

# plan_add_short <rc> <n> <total> <plan> <slug> <held>: a phase add failed for any other reason; the chain stops
# there, with what to do next. A rerun keeps a phase held on a gated row but files one on an ungated row again, so
# that case names the plain adds; a phase whose story row is an open twin another live item works (story_owner,
# exit AQ_EX_OWNED) or a started row it would be held on (`taken`, ar-9798) meets the same row on a rerun, so that
# case names the row instead.
plan_add_short() {
  local head="queued $2 of $3 items from $4"
  [ "$1" != "$AQ_EX_OWNED" ] || die "$head; $5 and the rest are not queued: its story row is one already started (above); reword the phase line or finish that work first"
  [ "$6" = 0 ] || die "$head ($6 of them wait on their board rows); $5 and the rest are not queued: add each with a plain add --after the phase before it (its slug or row id)"
  die "$head; $5 and the rest are not queued: run the same add again to queue them"
}

plan_add_waiting() {
  local try rc
  for ((try = 1; try <= PLAN_LOCK_TRIES; try++)); do
    rc=0; (add_plan) || rc=$?
    [ "$rc" = "$LOCK_BUSY" ] || { [ "$rc" = 0 ] || exit "$rc"; return 0; }
    [ "$try" = "$PLAN_LOCK_TRIES" ] || echo "agent-queue: the queue is busy; adding the plan again ($try of $PLAN_LOCK_TRIES tries)" >&2
  done
  echo "agent-queue: the queue stayed locked for $PLAN_LOCK_TRIES tries; run the same add again, it keeps what is queued and adds the rest" >&2
  exit "$LOCK_BUSY"
}

# One item through the native add (fleet src/queue/add.rs), its own process, so its refusal stops only that item.
# The plan context goes in as AQ_ITEM_* env, which the add honours only from this entry (add.rs phase_context).
cmd_add_one() { "$AQ_BIN/agent-queue" add "$@" 8>&-; }

# finished_ok <slug> [<text>] [<from>] -> why an add is refused as work that already finished ok, or nothing:
# the slug's newest item closed ok (with <text>, one whose task opens with the same line), or a promote's
# board row's newest item did, and the row was not reopened since (src/queue/addcheck.rs finished).
# gate: aq-finished-ok
finished_ok() { aq_store finished-ok --slug "$1" --text "${2-}" --from "${3-}" || store_rc $?; }

# plan_flags_ok <task words> <want> <row> <pr> <mode> <running>: the flags `add --plan` refuses, each one naming a
# single item's work or a human's channel, which a plan's agent-made phases carry on their own.
plan_flags_ok() {
  [ "$1" -eq 0 ] || die "--plan writes its own tasks; pass no task with it"
  [ -z "$2" ] || die "--want names a human's channel; --plan items are agent-made and carry none"
  [ -z "$3" ] || die "--row links one item; a plan's phases each file a story under its epic: line"
  [ -z "$4" ] || die "--pr names the PR one item works; a plan's phases each record their own"
  [ "$5" = oneshot ] && [ -z "$6" ] || die "--plan items are queued oneshot items: no --mode plan or --running"
}

# add_parse_args <args>: cmd_add_plan's options and task words, into its locals.
add_parse_args() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --project) project="${2:?}"; shift 2 ;;
      --mode) mode="${2:?}"; shift 2 ;;
      --run) job_run="$(oneline "${2:?}")"; shift 2 ;;
      --priority) priority="${2:?}"; priority_given=1; shift 2 ;;
      --weight) weight="${2:?}"; shift 2 ;;
      --tags) tags="$(word_list "${2:?}")"; shift 2 ;;
      --after) after="$after ${2:?}"; shift 2 ;;
      --from) from="${2:?}"; from_given=1; shift 2 ;;
      --agent) agent="${2:?}"; shift 2 ;;
      --slug) slug="${2:?}"; shift 2 ;;
      --title) title="$(oneline "${2:?}")"; shift 2 ;;
      --epic) epic="${2:?}"; shift 2 ;;
      --want) want="${2:?}"; ! caller_headless || die "--want names a human's channel; a headless Claude run has no human at hand, so its add carries none"; shift 2 ;;
      --row) row="${2:?}"; shift 2 ;;
      --why) story_why="${2:?}"; shift 2 ;;   # add-run files it with every row it files (addrun.rs story, board_hold)
      --takes) takes="$takes ${2:?}"; shift 2 ;;
      --pr) pr="$(pr_list "${2:?}")"; [[ "$pr" =~ ^[^/[:space:]]+/[^/#[:space:]]+#[0-9]+$ ]] || die "--pr is <owner>/<repo>#<N> or its PR URL, not $2"; check_pr_known "$pr"; shift 2 ;;
      --running) running=1; shift ;;
      --session) session="${2:?}"; shift 2 ;;
      --plan) planf="${2:?}"; shift 2 ;;
      --phase) picked+=" ${2:?}"; shift 2 ;;
      --keep) keep="${2:?}"; [[ "$keep" =~ ^[0-9]+$ ]] || die "--keep is a phase number, not $keep"; shift 2 ;;
      --dry-run|--check) dry=1; [ "$1" = --dry-run ] || check=1; shift ;;
      --repeat) repeat=1; shift ;;
      --) shift; task+=("$@"); break ;;
      -*) die "unknown option: $1" ;;
      *) task+=("$1"); shift ;;
    esac
  done
}

# add_plan_cmd: add --plan, reading cmd_add_plan's locals: the plan's open phases as queue items, from any caller.
add_plan_cmd() {
  plan_flags_ok "${#task[@]}" "$want" "$row" "$pr" "$mode" "$running"
  [ -z "$job_run" ] || die "--plan items are queued oneshot items: no --run"
  plan_check_markers "$planf" "$check"
  # --phase P<n>[,P<m>]: the phases a session split off its own, queued alone (add_plan_scan picks them).
  local p
  picked="$(tr ',' ' ' <<<"$picked" | sed -E 's/(^| )[Pp]([0-9])/\1\2/g')"
  for p in $picked; do [[ "$p" =~ ^[0-9]+$ ]] || die "--phase is a phase number, P<N> or <N>, not $p"; done
  picked="$(printf '%s\n' $picked | paste -sd' ')"
  # --from board:<project>:<id> is dispatch's promote of a plan row filed before ar-5605 (its brief is
  # plan_row_task's): that row goes on the plan's `rows:` line (add_plan), which agent-land closes with
  # the last phase, so no phase item names it.
  local plan_row=''
  case "$from" in board:?*:?*) plan_row="${from##*:}" from=auto:plan-row ;; esac
  # The plan row is dispatch's to promote. Any caller's startable phases are queued (pull_ok); a phase that waits on
  # one filed with a row id is filed as its row gated #after/ that row (add_plan_queue), and one that waits on a phase
  # whose row went through intake is queued held on its item until fleet-dispatch reap returns it (reap_held_rows).
  # No row stands for the whole plan. Why: 97 "run the open phases of plan X" rows sat beside their phase
  # rows or for plans nobody ran, and the ledger dropped 93 of them (ar-5605, plan delightful-leaf P4).
  if [ -z "$dry" ] && [ -n "$plan_row" ] && ! pull_ok "" "$from" "$from_given" && ! own_plan_item "$planf"; then
    echo "agent-queue: its row $plan_row is left where it is: dispatch promotes it" >&2; exit "$AQ_EX_HELD"
  fi
  plan_add_waiting || return
  # A --phase add from a session that works a phase of this plan is that session splitting its own phase,
  # which it still works: its plan stays its own.
  [ -n "$dry" ] || { [ -n "$picked" ] && own_phase_session "$planf"; } || own_plan_pointer "$(realpath "$planf")"
}

# cmd_add_plan: `agent-queue add --plan`, which the native add (fleet src/queue/add.rs) hands to the bash entry: its
# call parsed, the priority and its reason decided (`store add-priority`, `add-why`), then add_plan_cmd. Each phase
# is queued through the native add again (cmd_add_one); every add without --plan is the native verb's.
cmd_add_plan() {
  local project="" mode=oneshot priority=high tags="" after="" from=human agent=claude slug=""
  local running="" session="" task=() planf="" picked="" keep="" dry="" check="" weight="" title="" epic="" repeat="" from_given="" want="" row="" takes="" priority_given="" pr="" job_run="" story_why=""
  caller_load   # once here: a $(caller_item) below runs in a subshell, which would derive it again
  add_parse_args "$@"
  [ -n "$planf" ] || die "add without --plan is the native verb: $AQ_BIN/agent-queue add"
  after="$(word_list "$after")"
  priority="$(aq_store add-priority --priority "$priority" --named "$priority_given$running$want$dry" --plan "$planf" \
    --tags "$tags" --from "$from" --in-session "$(caller_in_session && echo 1)")" || exit 1
  # --why names one priority (priority-reasons.tsv): checked before anything is written, since notes refuses a row of
  # another priority and the item was written anyway, row-less (ar-9974); an add that named no priority takes the reason's.
  [ -z "$story_why" ] || priority="$(aq_store add-why --why "$story_why" --priority "$priority" --named "$priority_given")" || exit 1
  add_plan_cmd
}

# own_plan_pointer <plan>: a session that queued a plan at another path than its own (one-shot step 1's
# ~/.claude/plans/$AGENT_QUEUE_ITEM.md, the file fleet-sessions reads for it, item_plan) left its own
# open phases behind, so it read WORKING and shepherd never closed it (ar-5445, 2026-11-24). Its file
# becomes a pointer stub, Phase N of <plan> (plan_pointer), N the plan's first open phase, which the
# queued items or the plan's board row hold; the text it had is kept beside it as <file>.queued. Only
# when the queued plan is the session's task (one-shot step 1a): its task names the plan's file, or the
# session wrote the plan after its item started. A session that queues some older plan on the way keeps
# its own phases. Nothing when the session has no plan of its own, it is this plan, it is a stub
# already, or it has no open phase.
own_plan_pointer() {
  local own="$HOME/.claude/plans/${AGENT_QUEUE_ITEM:-}.md" n name f body started
  [ -n "${AGENT_QUEUE_ITEM:-}" ] && [ -f "$own" ] || return 0
  [ "$(realpath -q -- "$own")" != "$1" ] || return 0
  f="$(find_item "$AGENT_QUEUE_ITEM")" && [ -n "$f" ] || return 0
  body="$(fm_body "$f")" started="$(fm_get "$f" started)"
  [[ "$body" == *"$(basename "$1")"* ]] || { [ -n "$started" ] && [ -n "$(find "$1" -newermt "$started" 2>/dev/null)" ]; } || return 0
  [ -z "$(plan_pointer "$own")" ] || return 0
  plan_phase_list "$own" | jq -e 'any(.[]; .state == "open")' >/dev/null 2>&1 || return 0
  IFS=$'\t' read -r n name < <(plan_phase_list "$1" | jq -r 'first(.[] | select(.state == "open" and (.n | type) == "number")) | [.n, .name] | @tsv' 2>/dev/null) || true
  [ -n "${n:-}" ] || return 0
  cp -p -- "$own" "$own.queued" || { echo "agent-queue: $own still lists its own open phases: it could not be kept as $own.queued" >&2; return 0; }
  printf '# %s: queued as %s\n\nPhase %s of %s\n\nagent-queue add --plan queued this work there (ar-5445): its phases are queue items or its board row. The plan this session wrote is kept as %s.queued.\n\n## Phases\n- [ ] queued: %s\n' \
    "$AGENT_QUEUE_ITEM" "$(basename "$1")" "$n" "$1" "$(basename "$own")" "$name" > "$own"
  echo "agent-queue: $own now points at phase $n of $1 (its text is in $own.queued)" >&2
}

# own_phase_session <plan>: the calling session's item works a phase of <plan>: its plan: field (own_plan_item),
# else a task line with add_plan's brief naming that file (a phase promoted from its row, plan_phase_task); running, as own_plan_item.
own_phase_session() {
  local f
  own_plan_item "$1" && return 0
  [ -n "${AGENT_QUEUE_ITEM:-}" ] && f="$(find_item "$AGENT_QUEUE_ITEM")" && [[ "$f" == */running/* ]] && plan_phase_task "$(fm_body "$f")" &&
    [ "$(realpath -m -- "${BASH_REMATCH[3]}")" = "$(realpath -m -- "$1")" ]
}

# own_plan_item <plan>: the calling session's item ($AGENT_QUEUE_ITEM) is running and a phase of that plan (its plan:).
# add --plan lets such a session add a line to its own plan (add_plan keeps the filed phases) and file
# the new phase itself: through overflow_row it is a board row all the same, as a dispatched caller's add is.
own_plan_item() {
  local f
  [ -n "${AGENT_QUEUE_ITEM:-}" ] && f="$(find_item "$AGENT_QUEUE_ITEM")" && [[ "$f" == */running/* ]] && [ -n "$(fm_get "$f" plan)" ] &&
    [ "$(realpath -m "$(fm_get "$f" plan)")" = "$(realpath -m "$1")" ]
}
