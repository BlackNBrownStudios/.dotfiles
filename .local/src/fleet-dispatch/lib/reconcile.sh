# shellcheck shell=bash
# fleet-dispatch lib/reconcile.sh: After a reap, reconciles the board with the queue: plans and epics here; the gates, held rows and shaped rows are fleet src/dispatch/reconcile.rs, orphaned starts orphans.rs.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# unstart_orphans -- settles each started row no queue item owns (fleet src/dispatch/orphans.rs), what it did a line each.
unstart_orphans() {
  dispatch_store unstart-orphans --grace "$DISPATCH_REAP_GRACE" --orphan-hours "$DISPATCH_ORPHAN_HOURS" \
    --row-hours "$DISPATCH_ORPHAN_ROW_HOURS" --gated-re "$BOARD_GATED_RE" </dev/null
}

# reap_reconcile -- the reap's closing steps over what the session loop left: replays, orphaned starts,
# held rows, answered and moved gates, plans and epics, each timed by its own pass_mark.
reap_reconcile() {
  reap_replays; pass_mark "reap replays"
  unstart_orphans; pass_mark "reap orphans"
  dispatch_store shaped-away </dev/null; pass_mark "reap shaped rows"
  (walk_env; dispatch_store failed-rows </dev/null); pass_mark "reap held rows"
  dispatch_store answered-gates </dev/null; pass_mark "reap answered gates"
  dispatch_store moved-gates </dev/null; pass_mark "reap moved gates"
  reconcile_plans; pass_mark "reap plans"
  reconcile_epics; pass_mark "reap epics"
  return 0
}

# reconcile_plans ticks the phases each orphan's taken rows already closed (plan_tick_taken, every orphan, old or new),
# then files, every pass and with no daily cap, the loose rows (reconcile_loose) and then each orphan of
# every plan approved since PLAN_CUTOVER_EPOCH that no session holds (plans_unheld), the newest first. plan-approved.sh
# files a chain at approval, so the orphans that reach this are a plan whose epic: new proposal held that add, and a
# plan approved in a session the hook could not file from. A plan approved before the cutover files only by hand
# (agent-queue add --plan), and fleet-bench's plans_unqueued counts it until then. Why: the switch and the day cap
# (DISPATCH_PLAN_RECONCILE, DISPATCH_PLAN_RECONCILE_DAY) only rationed the backlog of old plans whose first pass on
# 2026-11-30 filed 53 phases from 24 plans (ar-7060); filing at approval leaves no backlog to ration (merry-wondering-gizmo P9).
reconcile_plans() {
  local unheld orphans c plan project out rc board rows open loose_filed=""
  unheld=$(plans_unheld) || return 0
  # Every orphan, old or new, first has the phases its rows already closed ticked (plan_tick_taken); then only the
  # plans approved since the cutover go on.
  plans_orphaned <(printf '%s\n' "$unheld") | plan_tick_taken | while IFS= read -r c; do logline "$c"; echo "$c"; done
  unheld=$(jq -c --argjson t "$PLAN_CUTOVER_EPOCH" 'select((.epoch // 0) >= $t)' <<<"$unheld") && [ -n "$unheld" ] || return 0   # bounded: one epoch integer
  # The orphans are read before the loose rows are filed, and a plan reconcile_loose handed on (loose_filed) is
  # skipped below: its add ran this pass, and one that failed is filed by the next pass, not twice in this one.
  if orphans=$(plans_orphaned <(printf '%s\n' "$unheld")); then plan_fix_retire "$unheld" "$orphans"; else orphans=""; fi
  reconcile_loose "$unheld"
  [ -n "$orphans" ] || return 0
  # Blind when the board cannot be read: every orphan would look uncarried and be filed twice.
  board=$(notes board --json 2>/dev/null) && [ -n "$board" ] || return 0
  rows=$(plan_board_rows "$board") || return 0
  while IFS= read -r c; do
    plan=$(jq -r .plan <<<"$c"); project=$(jq -r .project <<<"$c")
    grep -qxF -- "$plan" <<<"$loose_filed" && continue
    plan_carried "$plan" "$rows" || [ $? -ne 1 ] && continue   # carried, or no answer: never filed on a guess
    open=$(plan_phase_list "$plan" | jq -r '[.[] | select(.state == "open") | .n | tostring] | join(",")')
    out=$(AGENT_QUEUE_START=0 agent-queue add --plan "$plan" --project "$project" --from auto:plans 2>&1); rc=$?
    if [ "$rc" -eq 0 ] || { [ "$rc" -eq "$AQ_EX_HELD" ] && grep -q '^held ' <<<"$out"; }; then
      plan_filed_mark "$plan" "$open"
      logline "filed $(basename "$plan") to run its open phases ($open): nothing carries them"
    elif [ "$rc" -eq "$AQ_EX_FINISHED" ]; then
      # every open phase already landed on an item that left its box unticked: nothing to carry, so it is
      # recorded like a filing and not retried each pass; a phase opened later is filed (ar-6523)
      plan_filed_mark "$plan" "$open"
      logline "left $(basename "$plan"): its open phases ($open) already landed on items; tick its boxes"
    elif [ "$rc" -eq "$AQ_EX_HELD" ]; then
      logline "left $(basename "$plan") for next pass: ${out##*$'\n'}"
    elif plan_fix_row "$plan" "$project" "$out"; then
      plan_filed_mark "$plan" "$open"
    else
      say "could not file the phases of $plan: $out"
    fi
  done < <(jq -sc 'sort_by(-(.epoch // 0))[]' <<<"$orphans")
}

# reconcile_loose <plans_unheld lines> -- hand each of those plans its loose rows (plans_loose, read once) to
# plan_file_loose, an open plan or a finished one, its chain in flight or not, the newest plan first: a row a plan's
# epic or items found is that plan's work until a phase takes it (2026-12-11: 12 loose rows, all under plans with an
# open phase, which only a finished plan's rows ever reached, ar-9122). plans_loose names only plans
# with a `## Phases` section to add to, so this can file every row the KPI (plan_rows_loose) counts. Loose rows that
# cannot be read file nothing. Each plan handed on is added to the caller's loose_filed, one path a line.
reconcile_loose() {
  local loose plan project rows
  loose=$(plans_loose 2>/dev/null) && [ -n "$loose" ] || return 0
  # three lines for each plan with loose rows: its path, its project, its rows as one JSON array (@tsv would escape
  # the backslashes in a title), so a plan with none costs no fork
  while IFS= read -r plan && IFS= read -r project && IFS= read -r rows; do
    plan_file_loose "$plan" "$project" "$(jq -c '.[]' <<<"$rows")"
    loose_filed+="$plan"$'\n'
  done < <(jq -rn --slurpfile u <(printf '%s\n' "$1") --slurpfile l <(printf '%s\n' "$loose") '
    ($l | group_by(.plan | split("/") | last)
      | map({key: (.[0].plan | split("/") | last), value: map({row, project, title})}) | from_entries) as $by
    | $u | sort_by(-(.epoch // 0))[] | ($by[.plan | split("/") | last] // empty) as $rows
    | (.plan, (.project // ""), ($rows | tojson))')
}

# plan_filed_mark <plan> <open phases> -- add reconcile_plans' filing record (PLANS_FILED): "<plan><TAB><n,n>", the
# phases open then (plan_carried). A record from before P9 carries two more fields, the count filed and its day, which
# nothing reads now.
plan_filed_mark() {
  mkdir -p "$DIR" && printf '%s\t%s\n' "$1" "$2" >> "$PLANS_FILED"
}

# plan_file_loose <plan> <project> <loose rows, one {row, project, title} JSON a line> -- append one unchecked
# `P<n> close out <row>: <title> (takes <row>) (independent)` phase (plan_loose_phase_text) to the plan's checklist for each loose row, then file them:
# agent-queue add --plan files a new phase on a chain in flight, and the whole chain of a plan whose phases all
# landed, each at the higher priority of the plan and the row it takes (plan_takes_rank). The lines are written
# before the add, so a failed add leaves an open phase the next pass files (reconcile_plans, plan_carried).
plan_file_loose() {
  local plan="$1" project="$2" row n text rows=() out rc open
  while IFS= read -r row; do
    n=$(plan_next_label "$plan") && [ -n "$n" ] || { say "could not number a phase of $plan for loose row $(jq -r .row <<<"$row")"; return 0; }
    text=$(plan_loose_phase_text "$row" "$n")
    plan_phase_append "$plan" "$text" || { say "could not add the phase for loose row $(jq -r .row <<<"$row") to $plan"; return 0; }
    rows+=("$(jq -r .row <<<"$row")")
  done <<<"$3"
  open=$(plan_phase_list "$plan" | jq -r '[.[] | select(.state == "open") | .n | tostring] | join(",")')
  out=$(AGENT_QUEUE_START=0 agent-queue add --plan "$plan" --project "$project" --from auto:plans 2>&1); rc=$?
  if [ "$rc" -eq 0 ] || { [ "$rc" -eq "$AQ_EX_HELD" ] && grep -q '^held ' <<<"$out"; }; then
    plan_filed_mark "$plan" "$open"
    logline "filed $(basename "$plan") a phase for each loose row (${rows[*]}): no phase took them"
  else
    logline "added a phase for each loose row (${rows[*]}) to $(basename "$plan"); filing them left for next pass: ${out##*$'\n'}"
  fi
}

# plan_cause <plan> -> its fix(plan) row's cause: plan:<file name, .md off, each byte notes takes no cause
# of as ->, a run of - as one>
plan_cause() {
  local b=${1##*/}
  printf 'plan:%s\n' "$(printf '%s' "${b%.md}" | tr -c 'A-Za-z0-9._' '-' | tr -s '-' | cut -c1-120)"
}

# plan_fix_retire <plans_unheld lines> <plans_orphaned lines> -- on each board of a project with an unheld plan,
# closes the fix(plan) rows whose plan this pass judged and found no orphan: fixed and filed (an item names it) or
# finished. A row whose plan the pass did not judge (a live session holds it, or it left the ledger window) stays:
# a dry run lists the open causes, and only an unheld plan's leaves the keep list. Called only on a complete
# orphan read: a blind one would close every row.
plan_fix_retire() {
  local project board keep open cleared c
  while IFS= read -r project; do
    board=$(project_board "$project")
    [ -n "$board" ] || continue
    mapfile -t keep < <(jq -r --arg p "$project" 'select(.project == $p) | .plan' <<<"$2" | while IFS= read -r plan; do plan_cause "$plan"; done)
    open=$(notes ptask "$board" --owner agent retire --origin fleet-dispatch --within plan: --keep "${keep[@]}" --dry-run 2>/dev/null </dev/null) ||
      { say "could not read the fix(plan) rows on $board"; continue; }
    open=$(sed -n 's/^would retire .* (cause \(.*\))$/\1/p' <<<"$open")
    cleared=$(jq -r --arg p "$project" 'select(.project == $p) | .plan' <<<"$1" | while IFS= read -r plan; do plan_cause "$plan"; done)
    c=$(grep -vxF -f <(printf '%s\n' "$cleared") <<<"$open") || true
    [ "$c" != "$open" ] || continue
    [ -z "$c" ] || mapfile -t -O "${#keep[@]}" keep <<<"$c"
    notes ptask "$board" --owner agent retire --origin fleet-dispatch --within plan: --keep "${keep[@]}" >/dev/null 2>&1 </dev/null ||
      say "could not retire the cleared fix(plan) rows on $board"
  done < <(jq -r '.project // empty' <<<"$1" | sort -u)
}

# plan_fix_row <plan> <project> <agent-queue output> -- when agent-queue refused the plan's Phases
# checklist, file one fix(plan) row on the project's board with the plan's cause (plan_fix_retire closes it once
# the plan is no orphan), so the plan is fixed once rather than retried every pass; fails when the refusal is
# anything else or the row could not be filed.
plan_fix_row() {
  local why board rc=0
  why="${3##*$'\n'}"; why="${why#agent-queue: }"; why="${why#--plan *: }"
  [[ "$why" == "could not read its Phases checklist: "* ]] || return 1
  why=$(tr -cd ' -~' <<<"${why#could not read its Phases checklist: }" | tr -d '#' | cut -c1-160)
  board=$(project_board "$2")
  [ -n "$board" ] || return 1
  notes ptask "$board" --owner agent add --why fault "fix(plan): $(basename "$1" .md): agent-queue refuses its Phases checklist ($why); fix it, then agent-queue add --plan $1 #size/s" \
    --origin fleet-dispatch --cause "$(plan_cause "$1")" >/dev/null 2>&1 || rc=$?
  # 3: an open twin, or the item that owns its cause holds it; 4: the outbox took it, where inbox-triage joins a later twin.
  case "$rc" in 0|3|4) logline "filed a fix row for $(basename "$1"): agent-queue refuses its Phases checklist" ;; *) return 1 ;; esac
}

# epic_verify_task <profile> <project> <epic id> <title> <evidence dir> -> the task of a verify item
# (reconcile_epics): what the epic promised, proof of it seen live, and the epic closed on that proof.
# item_brief gives a `verify` item the proof brief's close (its own story row and the item), never a PR.
# <evidence dir> is the evidence store reconcile_epics made, where the session keeps a file it cites as proof (ar-9787).
epic_verify_task() {
  local pf=''
  [ -z "$1" ] || pf=" --profile $1"
  echo "Verify epic $3 on $2: \"$4\". Every leaf has landed, so it waits on proof of its outcome, and a PR only proves a leaf landed."
  echo "Read what it promised: its row on the human sheet and its leaves, plans and PRs (notes$pf projects --roadmap $2 --json). Then see that outcome work live and keep the evidence: a run id, a URL, a command and its output, and a file kept as proof (a screenshot, a saved feed) saved as $5/$3-<what>-<date>-<time>.<ext>, its path named in the proof."
  echo "Count started or unowned board rows with \`fleet-dispatch row-state --dry-run --json\`, never an ad hoc scan of item: lines: select \`rows[]\` on \`.project\` (and \`.key\`, \`.state\`), a row is unowned when \`.live\` is false. \`counts[]\` and \`board_unowned_rows\` cover the whole board. rc 1 above 0 still prints the JSON; rc 2 prints \`unreadable:\`, which is no count."
  echo "When it works, close the epic on that evidence: notes$pf ptask $2 done $3 --proof \"<evidence>\". An open check(...): verify $3 row on the human sheet is this same check: close it with the same proof."
  echo "When part of it does not work, send one follow-up per gap under the epic (notes$pf ptask $2 --owner agent add --detail \"goal: <the outcome that gap must reach>\" --detail \"check: <a command or observable state that proves it>\" -- \"fix(<area>): <gap> #size/<s|m|l> #of/$3\", which goes to the outbox for inbox-triage to file, or onto the board while inbox-triage is off). Every gap row carries both the goal: and the check: line: without them the board's ready check keeps the row in the Inbox and the epic stalls. Leave the epic open, and close this item with those gaps named as its proof: the rows filed, once they land, queue the epic's next verify."
  echo "Only when no artifact can prove it (a look, a feel, a play only the human can judge) post one agent-ask naming what to try and what counts as yes, and once they answer yes close the epic with --proof \"human: <their words>\"."
}

# reap_archive <slug> <server> <tmux session> <host> <item json> -- <host> is the item's (empty: this machine); once settle_item has moved the item out of running
# (into review, requeued, closed, or back on its row), the gone run's worktree is archived on its host with `wt archive`,
# which keeps a landed, occupied or submodule-holding tree and removes one only after its bundle verifies; the journal
# names the bundle. The note is left as settle_item wrote it: epics and the requeue guards match its head.
# A dispatched session is named after its wt slot (`<repo>-agent-<n>`); any other name has no tree, and a slot
# another open item now names (recycled) is that item's. A running item keeps the tree: restore and ask-resume
# reopen the run in it. A review item's PR head is pushed and its lander works in `gh pr checkout`, so its tree goes
# too, tried once per run: reap settles a review item every pass, and each try is an ssh and a fetch
# ($DIR/archived/<slug>@<session>@<started>, pruned by reap_sweep). The mark is written once wt has answered (archived,
# kept on purpose: landed, occupied, or no tree left) or another item holds the slot; an ssh or state-read failure tries again next pass.
# Why: a run that died mid-work was requeued, a later run in another slot closed it ok, and the dead run's tree sat
# held with no owner (razer 2026-12-12: about 20 of 36 held dotfiles slots, ar-9532); review items held 13 of
# hp-victus's 66 dotfiles trees with no session (2026-12-15, dispatch-stall-after-thursday P2).
reap_archive() {
  local slug=$1 sess=$3 host=$4 out rc mark=''
  [[ "$sess" =~ -agent-[0-9]+$ ]] || return 0
  case $(item_state "$slug" "$5") in
  running) return 0 ;;
  review)
    mark="$DIR/archived/${slug//\//_}@${host:+$host:}$sess@$(jq -r '.started // "" | gsub("[^0-9A-Za-z]"; "")' <<<"$5" 2>/dev/null)"
    [ ! -e "$mark" ] || return 0 ;;
  esac
  out=$(active_items | dispatch_store slot-holder --me "${FLEET_HOST:-}" --slug "$slug" --session "$2:$sess" --host "$host") ||
    { logline "reaped $sess: queue item $slug's tree not archived: the queue did not read"; return 0; }
  [ -z "$out" ] || { archive_mark "$mark"; logline "reaped $sess: queue item $slug's tree not archived: queue item $out holds that slot now"; return 0; }
  out=$(on_host "$host" wt archive "$sess" 2>&1); rc=$?
  case $rc in 0 | 1) archive_mark "$mark" ;; esac
  if [ "$rc" = 0 ] && [[ "$out" =~ archived\ [^[:space:]]+\ to\ ([^[:space:]]+) ]]; then
    logline "reaped $sess: queue item $slug's tree archived${host:+ on $host} to ${BASH_REMATCH[1]}; wt revive puts it back"
  else
    out=$(tail -n1 <<<"$out")
    logline "reaped $sess: queue item $slug's tree not archived${host:+ on $host} (wt archive rc $rc): ${out:-no output}"
  fi
}

# archive_mark <mark> -- record reap_archive's try for a review run (empty: not one). A failed write is logged:
# without its mark, every pass tries that archive again.
archive_mark() {
  [ -z "$1" ] || { mkdir -p "${1%/*}" && : >"$1"; } ||
    logline "reap: could not write the archive mark $1; the next pass tries that tree again"
}
# Rust or bash: Rust, `src/dispatch/` | carried by: ar-8104 (P30) | system: dispatch
