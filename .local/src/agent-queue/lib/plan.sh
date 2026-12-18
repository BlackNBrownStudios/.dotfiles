# shellcheck shell=bash
# agent-queue lib/plan.sh: add --plan: turning a plan's phases into items with their ranks and takes, the epic and kept gates, phase holds, and phases_resolve (also used by show, set, move and phases-resolve --all, which fleet-dispatch reap runs).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# landed_phase_rows <done item>... -> "<plan>\t<phase>\t<slug>\t<pr>" for each phase each item closed ok landed,
# whatever its slug: an item with a plan: field names its phases:, and one queued by hand (no plan:) names the
# phase in its task (task_plan_phases in lib/plan-phases.sh: a phase promoted from its row, owners.rs holds_phase,
# too). <plan> is the realpath, so a plan is the same file by path, never by name alone; <pr> is the item's pr:,
# "-" with none. One awk reads every item (its first task line and each "Phases N of the plan" line are all
# task_plan_phases reads), so plan_landed and plan-drift read an item the same way.
LANDED_ITEMS_AWK='function flush() { if (f && V["status"] == "ok") printf "%s\037%s\037%s\037%s\037%s\036", V["slug"], V["plan"], V["phases"], V["pr"], tk }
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

# plan_landed <plan> -> "<phase>\t<slug>" for each phase of <plan> a done item closed ok (landed_phase_rows).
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
# hc-2240's phase ran on hp-victus, ar-10314). phase_takes reads the marker, and agent-land reads it again to close
# the rows. The board is read once, before anything is written; a read that fails dies, and a taken row that is not
# open is warned about and gives no priority and no tag. A tag two rows share is kept once by add_plan_queue's merge.
plan_takes_rank() {
  local s0 nm tk board="" rid ro rp rn p0 needs i slugs=() ids=()
  while IFS=$'\t' read -r s0 _ _ _ _ nm _; do
    tk="$(phase_takes "$nm" | paste -sd' ')"
    [ -z "$tk" ] || { slugs+=("$s0"); ids+=("$tk"); }
  done <<<"$1"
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
# order, each `after:` the one before (the first after --after), carrying `plan:` and
# `phases:` (its checklist numbers). A phase line with `(with N)` joins phase N's item when
# phase N is open too, for phases that share a branch; the item runs where its first phase is.
# A phase line declares its own wait: `(independent)` waits on --after alone, `(after N; needs <result>)`
# on the item carrying earlier phase N (`(after N, M; needs ...)` on several; on --after alone when all
# landed; refused when one is deferred). The marker must name the result the phase consumes: one with no
# `needs`, one whose reason is a shared file, and one that does not parse are refused. A `(with N)` line
# takes its item's wait, so a marker on it is refused. Every slug is checked before any item is written.
#
# plan_groups <plan> -> the plan's open phases grouped into items, one JSON array, or the marker error. It
# depends on the file alone, so every caller reads the markers the same way: add_plan, a session's add
# (which files only a board row, so it checks here before filing it) and `add --plan --check`, which
# plan-standard.sh runs on a plan at ExitPlanMode.
plan_groups() {
  local planf="$1" groups
  groups="$(plan_phase_list "$planf" | jq -c "$PHASE_KEY_JQ"'
    # after_marker: the phase numbers its `(after N[, M]; needs <result>)` marker names, [] with none. A marker
    # that gives no consumed result, names a shared file, or does not parse is an error: the wait must be a
    # result the phase uses, never a file two phases edit (a shared file is a merge to resolve).
    def after_marker:
      . as $ph
      | [.name | scan("\\(after [Pp]?[0-9][^)]*\\)")] as $m
      | if ($m | length) == 0 then []
        elif ($m | length) > 1 then error("phase \($ph.n): more than one (after ...) marker; list the phases in one: (after 1, 2; needs <result>)")
        else ($m[0] | .[7:-1]) as $b
          | if ($b | test("\\(")) then
              error("phase \($ph.n): (after \($b)) has a parenthesis inside the marker; write the result without one: (after N; needs <result>)")
            elif ($b | test("^[Pp]?[0-9]+(, *[Pp]?[0-9]+)*( *;( *needs)?)? *$")) then
              error("phase \($ph.n): (after \($b)) names no result it consumes; write (after \($b | sub(" *;.*$"; "")); needs <the output this phase uses>)")
            elif ($b | test("\\b(same file|shared file)\\b"; "i")) or ($b | sub("; *needs .*$"; "") | test("\\b(edits?|conflicts?)\\b"; "i")) then
              error("phase \($ph.n): (after \($b)) waits on a shared file, which is a merge to resolve, not a wait; mark the phase (independent), or name the result it consumes: (after N; needs <result>)")
            elif ($b | test("^[Pp]?[0-9]+(, *[Pp]?[0-9]+)*; *needs +[^ ]")) then
              [$b | split(";")[0] | scan("[0-9]+") | tonumber]
            else error("phase \($ph.n): (after \($b)) does not parse; write (after N; needs <result>) or (after N, M; needs <result>)") end
        end;
    to_entries | map(.value + {idx: .key,
      with: ((.value.name | capture("\\(with (?<w>[0-9]+)([;,][^)]*)?\\)") | .w | tonumber) // null),
      indep: (.value.name | test("\\(independent([;,][^)]*)?\\)")),
      after: (if .value.state == "open" and (.value.n | type) == "number" then (.value | after_marker) else [] end),
      at: ((.value.name | capture("\\(at (?<d>[0-9]{4}-[0-9]{2}-[0-9]{2}) (?<t>[0-9]{2}:[0-9]{2})([;,][^)]*)?\\)") | "at:\(.d)T\(.t)") // null)}) as $all
    | def byn($k): if $k == null then null else ($all | map(select(.n == $k)) | first) end;
      (if any($all[] | select(.state == "open"); . as $o | ($all | map(select(.n == $o.n)) | length) > 1)
       then error("two phases carry the same number; label each phase once") else . end)
    | reduce ($all[] | select(.state == "open" and (.n | type) == "number")) as $p ({of: {}, items: []};
        byn($p.with) as $w
        | ($p.after | join(", ")) as $al
        | ([$p.after[] | . as $k | byn($k) as $t | select($t == null or $t.idx >= $p.idx) | $k]) as $none
        | ([$p.after[] | . as $k | select(byn($k).state == "deferred")]) as $deferred
        | (if $p.indep and ($p.after | length) > 0 then error("phase \($p.n): (independent) and (after \($al)) contradict")
           elif ($none | length) > 0 then
             error("phase \($p.n): (after \($none[0])) names no earlier phase")
           elif ($deferred | length) > 0 then
             error("phase \($p.n): (after \($deferred[0])) waits on a deferred phase; undefer it or drop the marker")
           else . end)
        | if $w != null and $w.idx < $p.idx and $w.state == "open" then
            (if $p.indep or ($p.after | length) > 0 or $p.at != null then
               error("phase \($p.n): a (with \($p.with)) line takes the wait of phase \($p.with)'"'"'s item; mark that line") else . end)
            | .of[$p.n | tostring] = .of[$p.with | tostring]
            | .items[.of[$p.n | tostring]] += [$p]
          else
            # dep: "chain" waits on the item before, "base" on --after alone (every named phase landed
            # is no wait), else the comma list of the items it waits on, each by its first phase.
            . as $st
            | ([$p.after[] | . as $k | select(byn($k).state != "done") | $st.items[$st.of[$k | tostring]][0].n] | unique) as $deps
            | (if $p.indep then "base"
               elif ($p.after | length) == 0 then "chain"
               elif ($deps | length) == 0 then "base"
               else ($deps | map(tostring) | join(",")) end) as $dep
            | .of[$p.n | tostring] = (.items | length) | .items += [[$p + {dep: $dep}]] end)
    | .items | map({dep: .[0].dep, phases: map(.n), at: (.[0].at // ""),
        names: map(.name | phase_unmarked | sub("^([0-9]+[.)]|[Pp][0-9]+[.:)]?) +"; ""))}
      | .titles = (.names | map(sub("[.:] .*$"; "") | sub("[.:]$"; "") | .[0:80]))
      | .full = (.names | map(sub("[.]$"; "")) | join("; ") | .[0:100]))' 2>&1)" ||
    die "--plan $planf: could not read its Phases checklist: ${groups#jq: error (at *): }"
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
  # A phase an earlier add filed on its board row behind a gate (plan_gated_rows) waits there: a second add keeps
  # it on that row (rowof: its slug -> row id) and files only the phases on no row and in no item, so a line
  # added to a filed chain mid-flight is filed once. A gated row naming the plan with no phase number on it
  # (the plan's own row) refuses the add, as the chain is not filed yet.
  rowof=() rowph=()
  board="$(notes board --json 2>/dev/null)" || board=''
  mid="$(plan_gated_rows "$board" | jq -rs --arg p "$planf" "$PLAN_ITEMS_JQ"' .[] | select(names_plan($p)) | [.slug, (.task | gsub("[\t\n]"; " "))] | @tsv')"
  local mid_id mid_task mid_ph re='(^|[[:space:]])Phases? ([0-9]+( and [0-9]+)*) of the plan ' plain=''
  while IFS=$'\t' read -r mid_id mid_task; do
    [ -n "$mid_id" ] || continue
    if [[ "$mid_task" =~ $re ]]; then
      mid_ph="${BASH_REMATCH[2]// and / }"
      rowof["$prefix-p${mid_ph%% *}"]="$mid_id" rowph["$mid_id"]="$mid_ph"
    else plain+="${plain:+ }$mid_id"; fi
  done <<<"$mid"
  # gate: none
  [ -z "$plain" ] || die "phases of $planf already wait on the board: rows $plain (nothing was added; queue a phase that is not on one with a plain add)"
  # Each open phase a live item already holds, under any slug (phases_holder), is kept on that item and the
  # rest are queued after it: an add that stopped part way (a lock it timed out on, ar-2922), the calling
  # session's own item, a phase promoted from its board row (ar-8087) and a phase queued again by hand
  # (p7r). A chain slug in the queue whose phases: name other phases than the plan gives it now refuses the add; one that claims no phase is the phase its slug stands for.
  # --phase (picked) queues only the named phases; one that waits on an open phase no item holds and
  # --phase does not name refuses it, as that wait would be on a slug with no item.
  local p before='' deps
  # The phases another item landed (plan_landed; phases_landed_by names that item): read here, as a picked
  # phase may wait on one.
  landed=()
  [ -n "$repeat" ] || while IFS=$'\t' read -r ln lsl; do landed[$ln]="${landed[$ln]:-$lsl}"; done < <(plan_landed "$planf")
  local openph
  openph=" $(cut -f3 <<<"$rows" | paste -sd' ') "
  for p in $picked; do
    [[ "$openph" == *" $p "* ]] || die "--phase $p: $planf has no open phase $p (nothing was added)"
  done
  prev="$after" fresh=()
  while IFS=$'\t' read -r s dep ph text _; do
    by="$(phases_holder "$ph")" || exit $?
    if [ -n "$by" ]; then holder[$s]="$by"
    elif [ -n "${rowof[$s]:-}" ]; then
      # gate: none
      [ "${rowph[${rowof[$s]}]}" = "$ph" ] || die "row ${rowof[$s]} holds phases ${rowph[${rowof[$s]}]} of $planf, which gives $s phases $ph now (nothing was added; keep each filed phase's P<N> label)"
    elif [[ " $taken " == *" $s "* ]]; then
      plan_claimless_holder "$s" "$ph" || die "$s is queued with other phases than $planf gives it now (nothing was added)"
      holder[$s]="$s"
    elif phase_picked "$ph"; then
      fresh+=("$s")
      case "$dep" in chain) deps="$before" ;; base) deps='' ;; *) deps=''; for d in ${dep//,/ }; do deps+=" $prefix-p$d"; done ;; esac
      for d in $deps; do
        [ -z "${unpicked[$d]:-}" ] || [ -n "$(finished_ok "$d")" ] || phases_landed_by "${unpicked[$d]}" >/dev/null ||
          die "phase $ph of $planf waits on $d, the item of an open phase no item holds and --phase does not name: name that phase too, or mark the line (independent) or (after N; needs <result>) (nothing was added)"
      done
    else unpicked[$s]="$ph"; fi
    before="$s"
  done <<<"$rows"
  [ -z "$after" ] || (add_gates "${fresh[0]:-$prefix}" "$after" "") || exit 1
  # gate: none
  [ ${#fresh[@]} -gt 0 ] || die "the phases of $planf${picked:+ named by --phase} are already queued or filed:$( [ ${#holder[@]} = 0 ] || printf ' %s' "$(printf '%s\n' "${holder[@]}" | sort -u | paste -sd' ')")${rowof[*]:+$([ ${#holder[@]} = 0 ] || echo ,) rows $(printf '%s\n' "${rowof[@]}" | sort -V | paste -sd' ')} (nothing was added)"
  for s in "${fresh[@]}"; do [ -z "$(find_item "$s")" ] || die "already in the queue: $s (nothing was added)"; done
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
# queued (kept_queued). Reads and sets add_plan's added and pend.
plan_kept_holder() {
  local s="$1" by="$2" ph="$3"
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

# add_plan's fourth step: each phase kept, skipped, shown or added through cmd_add_one, in checklist order.
# A phase whose item, or another item that names it (plan_landed), already finished ok landed with its box left unticked: it is skipped, never run
# twice, and the next phase still goes after it (an ok after: releases at once).
# A phase waits on the one before it by item after: and sits held in queued/ until that lands (hold_for): a plan's
# phases are the queue's to pull (pull_ok), so a chain needs no board row. Only a wait on a row id (a phase kept on
# its row, or --after <row>) files the phase as its board row, gated #after/<row> (writers.rs board_gates), and each phase after
# it waits on that row id in turn (key). Such a row the outbox takes (`inboxed`) has no id yet to chain on; once
# triage gives the phases' rows ids, fleet-dispatch reap returns each held phase to its row gated #after/ (reap_held_rows).
add_plan_queue() {
  n=0 skipped=0 added=() held=0 pend=()
  # landed_as: a phase another item landed stands for that item in a later phase's after: (an ok after:
  # releases at once), since its chain slug has no item to wait on.
  key=() landed_as=()
  total="$(wc -l <<<"$rows")"
  # The epic the plan names goes on each phase (plan_epic): the add reads no plan file.
  pepic="$(plan_epic "$planf")"
  while IFS=$'\t' read -r s dep ph text ttl _ at; do
    ptags="$tags"; for nt in $(takes_field "$ranked" "$s" 4); do [[ " $ptags " == *" $nt "* ]] || ptags="${ptags:+$ptags }$nt"; done
    IFS=$'\t' read -r pprio ptags < <(phase_hold "$(takes_field "$ranked" "$s" 3 "$priority")" "$ptags" "$at")
    case "$dep" in
      chain) wait="$prev" ;;
      base) wait="$after" ;;
      *) wait=''; for d in ${dep//,/ }; do wait+="${wait:+,}${key[$prefix-p$d]:-${holder[$prefix-p$d]:-${landed_as[$prefix-p$d]:-$prefix-p$d}}}"; done ;;
    esac
    # A phase a live item holds is kept on it, ahead of a landed check: a phase queued again after a partial
    # landing is still that item's work, and the phases after it wait on it.
    if [ -n "${holder[$s]:-}" ]; then plan_kept_holder "$s" "${holder[$s]}" "$ph"; pend=(); n=$((n + 1)) prev="${holder[$s]}"; continue; fi
    why='' by=''
    [ -n "$repeat" ] || why="$(finished_ok "$s")"
    [ -n "$why$repeat" ] || ! by="$(phases_landed_by "$ph")" || { why="phase $ph of $(basename "$planf") already landed on item $by"; landed_as[$s]="$by"; }
    if [ -n "$why" ]; then
      echo "agent-queue: skipped $why; tick its box in $planf" >&2
      skipped=$((skipped + 1)); prev="${by:-$s}"; continue
    fi
    if [ -n "${rowof[$s]:-}" ]; then
      echo "agent-queue: kept $s on its board row ${rowof[$s]}, filed by an earlier add of $planf" >&2
      key[$s]="${rowof[$s]}"
      plan_gate_kept "$s" "${rowof[$s]}" "${pend[@]}"; pend=()
      n=$((n + 1)) prev="${rowof[$s]}"; continue
    fi
    # An open phase --phase does not name, which no item holds: not queued, and nothing picked waits on it (add_plan_scan).
    if [ -n "${unpicked[$s]:-}" ]; then n=$((n + 1)) prev="$s"; continue; fi
    if [ -n "$dry" ]; then
      printf 'would queue %s\tphases %s\tafter %s%s%s\n  %s\n' "$s" "$ph" "${wait:--}" "$(takes_suffix "$ranked" "$s")" "${at:+$'\t'$at $pprio}" "$text"
      pend+=("$s")
    else
      rc=0
      ttl="$(plan_phase_title "$planf" "$ph" "$ttl")"
      pwhy="$(phase_why "$pprio" "$priority" "$story_why")"
      out="$(AQ_ITEM_PLAN="$planf" AQ_ITEM_PHASES="$ph" AQ_ITEM_PHASE_KEYS="$(phase_keys_of "$planf" "$ph")" AQ_ROWS_FILED="${key[*]}" AQ_ITEM_TAKES="$(takes_field "$ranked" "$s" 2)" \
        cmd_add_one ${project:+--project "$project"} ${keep:+$([[ " $ph " == *" $keep "* ]] && echo --running)} --priority "$pprio" ${pwhy:+--why "$pwhy"} ${ptags:+--tags "$ptags"} ${weight:+--weight "$weight"} \
          --from "$from" --agent "$agent" --slug "$s" --title "$ttl" ${pepic:+--epic "$pepic"} ${wait:+--after "$wait"} ${repeat:+--repeat} -- "$text")" || rc=$?
      [ -z "$out" ] || printf '%s\n' "$out"
      if [ "$rc" = 0 ]; then [[ " $ph " == *" ${keep:-x} "* ]] || added+=("$s"); pend+=("$s")   # the kept phase runs already: start_at_add never starts it
      elif [ "$rc" = "$AQ_EX_HELD" ] && [[ "$out" =~ (^|$'\n')"held $s -> "[^:]+:([a-z0-9]+-[0-9]+) ]]; then
        key[$s]="${BASH_REMATCH[2]}" held=$((held + 1)) pend+=("$s")
      elif [ "$rc" = "$AQ_EX_HELD" ] && [[ "$out" =~ (^|$'\n')"inboxed $s -> " ]]; then plan_inboxed_short "$n" "$total" "$planf" "$s"
      elif [ "$rc" = "$LOCK_BUSY" ] && [ "$held" = 0 ]; then plan_lock_short "$n" "$total" "$planf"
      else plan_add_short "$rc" "$n" "$total" "$planf" "$s" "$held"
      fi
    fi
    n=$((n + 1)); prev="${key[$s]:-$s}"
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
  local groups taken subs prefix rows ranked board mid mid_id mid_task re plain s d dep ph text prev wait fresh ln lsl s0 ph0 open
  local n total why by skipped added out rc held pend at ptags pprio pwhy f pepic
  # each starts empty, not unset: `local -A x` leaves x unset, and bash 5.3 under set -u calls ${#x[@]} of it unbound (add_plan_scan's refusal reads ${#holder[@]})
  local -A rowof=() rowph=() landed=() key=() landed_as=() holder=() unpicked=()
  local kph kat
  add_plan_load
  add_plan_scan
  add_plan_landed
  add_plan_queue
  add_plan_start
}

# plan_gate_kept <slug> <row id> <slug>...: add_plan kept phase <slug> on its board row, below the phases
# this add filed (the rest): a line's place in the checklist is its declaration, so the row waits on each
# of them too, gated after/<its row> (a held phase's row id in key, a queued one's own row, item_row),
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
  # A unit separator, not a tab: read collapses an empty whitespace field, so no profile would shift the lane.
  IFS=$'\x1f' read -r proj prof lane < <(jq -r --arg id "$id" 'first(.rows[]? | select(.id == $id)
    | [.project, (.profile // ""), (.owner // "agent")]) | join("\u001f")' <<<"$board" 2>/dev/null) || true
  # gate: none
  gate_row "${proj:-?}:$id" "${prof:-}" "${lane:-agent}" "${tags[@]}" ||
    die "the phases above $s are filed, but its row $id is not gated on them: $GATE_HINT"
  echo "gated row $id ($s) on ${tags[*]}"
}

# phase_keys_of <plan> <phases> -> the JSON array of those phases' keys, in that order; nothing when a
# number names no line, or two.
phase_keys_of() {
  plan_phase_list "$1" | jq -c --arg ph "$2" "$PHASE_KEY_JQ"' . as $l | [$ph | split(" ")[] | select(. != "") as $n
    | $l | map(select((.n | tostring) == $n)) | if length == 1 then .[0].name | phase_key else error("ambiguous") end]' 2>/dev/null
}

# phases_resolve <file> [keep-after] -- an item add --plan filed follows its plan's lines as they read now:
# phase_keys: finds each line again by its words (phase_key: no wait markers, no PR ticks), else by its P<N>
# label when exactly one line carries it. phases: takes the numbers those lines sit at, phase_keys: their words
# now, and a queued item's after: the wait its first line's marker gives (phase_after), unless keep-after (a
# start, which judged the hold already). A line gone from the plan, or written twice, leaves the item as it is
# and says so. Called with the lock held. Why: phases: 5 went on naming phase 5 after the plan gained lines
# above it (ar-3190), and a marker edited from (after P3; ...) to (independent; ...) read as the line gone, so
# the item went on waiting on P3 and its session read the old marker (ar-7789).
phases_resolve() {
  local f="$1" plan keys cur now nkeys slug wrote=''
  keys="$(fm_get "$f" phase_keys)" plan="$(fm_get "$f" plan)"
  [ -n "$keys" ] && [ -f "$plan" ] || return 0
  cur="$(fm_get "$f" phases)" slug="$(fm_get "$f" slug)"
  # bounded: a number, flag or timestamp
  now="$(plan_phase_list "$plan" | jq -r --argjson k "$keys" "$PHASE_KEY_JQ"' . as $l
    | [$k[] | phase_key as $w | ($w | phase_label) as $lab
       | [$l[] | select((.name | phase_key) == $w)]
       | if length == 0 and $lab != null then [$l[] | select((.name | phase_label) == $lab)] else . end
       | if length == 1 then .[0] else null end]
    | if any(.[]; . == null) then "?" else "\(map(.n | tostring) | join(" "))\t\(map(.name | phase_key) | tojson)" end' 2>/dev/null)" || return 0
  if [ "$now" = "?" ]; then
    [ -z "${AQ_RESOLVE_QUIET-}" ] || return 0
    echo "agent-queue: $slug: a phase line it was filed for is gone from $plan, or written twice, so phases: $cur is kept (agent-queue set $slug phases=<N>)" >&2
    return 0
  fi
  [ -n "$now" ] || return 0
  nkeys="${now#*$'\t'}" now="${now%%$'\t'*}"
  if [ "$now" != "$cur" ]; then
    fm_set "$f" phases "$now"; wrote=1
    echo "agent-queue: $slug: phases: $cur -> $now, where its lines sit in $plan now" >&2
  fi
  if [ "$nkeys" != "$keys" ]; then
    fm_set "$f" phase_keys "$nkeys"; wrote=1
    echo "agent-queue: $slug: phase_keys: $nkeys, as its lines read in $plan now" >&2
  fi
  if [ -z "${2:-}" ] && [ "$(state_of "$f")" = queued ] && phase_after "$f" "$plan" "${now%% *}"; then wrote=1; fi
  [ -z "$wrote" ] || store_hook   # a show, a read verb, arms no hook of its own: this write still syncs at exit
}

# phase_after <file> <plan> <first phase> -- a queued plan item's after: entries that name its plan's other
# phases (<prefix>-p<N>, the slugs add_plan gave them) become the wait its line's marker gives now, read by
# plan_groups as add_plan reads it: (independent) none, (after N; ...) phase N's item, no marker the open phase
# before it. Entries outside the plan (--after, a board row) stay. A phase number names its slug only on a
# P<N>-labelled line, since an unlabelled line's number moves when lines go in above it; a named phase on an
# unlabelled line, or with no item (kept on its row, landed by another item), leaves after: as it is, and so
# does an after: set by hand (after_by_hand:, cmd_set), which the marker must not undo. A plan copy that is not
# the one the item was filed from leaves after: too: one older than the item's queued:, or one with no line for
# a phase after: names (plan_copy_behind). Succeeds when it wrote after:.
phase_after() {
  local f="$1" plan="$2" first="$3" slug prefix groups want labelled cur keep='' sib='' s n new why
  slug="$(fm_get "$f" slug)"
  [[ "$first" =~ ^[0-9]+$ && "$slug" =~ ^(.+)-p[0-9]+$ ]] || return 1
  prefix="${BASH_REMATCH[1]}"   # the last match is the slug's
  [ -z "$(fm_get "$f" after_by_hand)" ] || return 1
  # A plan whose markers do not parse gives no wait to follow: after: stays, and a reader is told why.
  if ! groups="$(plan_groups "$plan" 2>&1)"; then
    [ -n "${AQ_RESOLVE_QUIET-}" ] || echo "agent-queue: $slug: after: is kept, as the markers of $plan do not parse: ${groups##*agent-queue: }" >&2
    return 1
  fi
  # bounded: a number, flag or timestamp
  want="$(jq -r --argjson n "$first" '. as $g
    | [range(length) | select(any($g[.].phases[]; . == $n))] | first
    | if . == null then "?" else . as $i | $g[$i].dep
        | if . == "base" then "" elif . == "chain" then (if $i == 0 then "" else "\($g[$i - 1].phases[0])" end)
          else split(",") | join(" ") end end' <<<"$groups" 2>/dev/null)" || return 1
  # "?": its first phase is in no open group (ticked or deferred), so there is no wait to follow.
  [ "$want" != "?" ] || return 1
  cur="$(fm_get "$f" after)"
  for s in $cur; do
    n="${s#"$prefix"-p}"
    if [[ "$n" != "$s" && "$n" =~ ^[0-9]+$ ]]; then sib+="${sib:+ }$n"; else keep+="${keep:+ }$s"; fi
  done
  # Already the wait its line gives: nothing to map, and nothing said on every reap pass.
  [ "$(tr ' ' '\n' <<<"$want" | sort -u)" != "$(tr ' ' '\n' <<<"$sib" | sort -u)" ] || return 1
  if why="$(plan_copy_behind "$f" "$plan" "$sib")"; then
    [ -n "${AQ_RESOLVE_QUIET-}" ] || echo "agent-queue: $slug: after: $cur is kept, as $plan here $why" >&2
    return 1
  fi
  labelled=" $(plan_phase_list "$plan" | jq -r "$PHASE_KEY_JQ"'[.[] | select((.name | phase_label) == (.n | tostring)) | .n] | join(" ")') "
  sib=''
  for n in $want; do
    if [[ "$labelled" != *" $n "* ]] || [ -z "$(find_item "$prefix-p$n" any)" ]; then
      [ -n "${AQ_RESOLVE_QUIET-}" ] ||
        echo "agent-queue: $slug: its line in $plan waits on phase $n, which has no P$n label or no item $prefix-p$n, so after: ${cur:-none} is kept" >&2
      return 1
    fi
    sib+="${sib:+ }$prefix-p$n"
  done
  new="$keep${keep:+${sib:+ }}$sib"
  if [ -n "$new" ]; then fm_set "$f" after "$new"; else header_del "$f" after; fi
  echo "agent-queue: $slug: after: ${cur:-none} -> ${new:-none}, as its line in $plan reads now" >&2
}

# plan_copy_behind <file> <plan> <phase numbers> -> why this host's copy of <plan> is not the one the item
# <file> was filed from: older than its queued:, or with no line for a phase its after: names. Fails when
# neither holds. The item syncs on store-sync's --now write and the plan on its timer (ar-7949).
plan_copy_behind() {
  local q qs n have
  q="$(fm_get "$1" queued)"
  if [ -n "$q" ] && qs="$(date -d "$q" +%s 2>/dev/null)" && [ "$(date -r "$2" +%s)" -lt "$qs" ]; then
    echo "is older than the item, so it is not the copy the item was filed from"; return 0
  fi
  have=" $(plan_phase_list "$2" | jq -r '[.[].n | tostring] | join(" ")') "
  for n in $3; do
    [[ "$have" == *" $n "* ]] || { echo "has no line for phase $n, which after: waits on"; return 0; }
  done
  return 1
}

# phases-resolve --all -- phases_resolve on every queued plan item, each under the lock:
# fleet-dispatch reap runs it once a pass, so an edited plan line reaches its item with no reader (ar-7789).
# It says only what it changed: a line it cannot follow is said by show and the start, not on every pass.
cmd_phases_resolve() {
  [ "${1:-}" = --all ] && [ $# = 1 ] || die "usage: agent-queue phases-resolve --all"
  [ -d "$AQ_DIR" ] || return 0
  local slug f AQ_RESOLVE_QUIET=1
  while IFS= read -r slug; do
    [ -n "$slug" ] || continue
    lock
    f="$(find_item "$slug")" || f=''
    case "$f" in */queued/*) phases_resolve "$f" ;; esac
    unlock
  done < <(grep -l '^phase_keys: ' "$AQ_DIR"/queued/*.md 2>/dev/null | while IFS= read -r f; do fm_get "$f" slug; done)
}

# plan_item_rows <prefix> <plan> < groups -> one TSV row per queue item of add_plan's phase groups:
# slug, dep, phases, brief, phase name (the title is plan_phase_title's), names, at: tag (empty when the phase has no `(at ...)` marker).
plan_item_rows() {
  jq -r --arg pre "$1" --arg plan "$2" '.[]
    | (.phases | length > 1) as $many
    | [($pre + "-p\(.phases[0])"), (.dep | tostring), (.phases | join(" ")),
       ("\(if $many then "Phases \(.phases | join(" and "))" else "Phase \(.phases[0])" end) of the plan \($plan): \(.titles | join("; ")). "
        + "Read the plan whole, then do ONLY \(if $many then "these phases, on one branch" else "this phase" end), to merged. "
        + "When it lands, tick its box\(if $many then "es" else "" end) in the plan'"'"'s Phases checklist with the PR number and add a Results line. "
        + "If other work already landed the phase, tick its box with the PR that landed it, ending the line `(<owner>/<repo>#N)`, and stop: the queue closes the item. "
        + "A phase that by its design opens no PR (board rows, a data pass, a decision) ticks its box ending `(no PR: <what it did>)` before its item closes, so the close reads as a check and not a missed PR. "
        + "If something it waits on (a named PR, an earlier phase, a deploy) is not in place, stop and say what is missing instead of working around it."),
       .full, (.names | join(" | ")), .at]
    | @tsv'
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

# plan_inboxed_short <n> <total> <plan> <slug>: a phase that waits on a board row went to the outbox, which gives
# it no row id yet, so the phases after it have nothing to chain on.
plan_inboxed_short() {
  die "queued $1 of $2 items from $3; $4 waits on a board row and went to the outbox, so the phases after it have no row id to wait on: once inbox-triage files it, add each with a plain add --after that row id"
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
  # The plan row is dispatch's to promote. Any caller's phases are queued (pull_ok): they chain by item
  # after:, which a board row cannot carry once it goes through intake, and each story row names its item.
  # Once triage gives the rows ids, fleet-dispatch reap returns each held phase to its row gated #after/ (reap_held_rows).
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
