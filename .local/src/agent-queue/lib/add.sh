# shellcheck shell=bash
# agent-queue lib/add.sh: The add (new) and start verbs: building the item text, landing-after, weight and start-at-add, the caller's identity and the start after it. The guards the entry runs before an add and the priority are Rust (`agent-queue store add-guard`, `add-priority`); the add's steps, from resolve through its story row to the item's write, are one store op (`add-run`: fleet src/queue/addrun.rs).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# finished_ok <slug> [<text>] [<from>] -> why an add is refused as work that already finished ok, or nothing:
# the slug's newest item closed ok (with <text>, one whose task opens with the same line), or a promote's
# board row's newest item did, and the row was not reopened since (src/queue/addcheck.rs finished).
# gate: aq-finished-ok
finished_ok() { aq_store finished-ok --slug "$1" --text "${2-}" --from "${3-}" || store_rc $?; }

# row_last_done <board>:<key> -> the newest done item naming the row (`row:`, or `from: board:`, as
# item_row reads it), as latest_done orders a slug's.
row_last_done() { aq_store row-last-done --row "$1" || store_rc $? || return 0; }

# row_reopened <board>:<key> <finished> [<profile>] -> 0 when the notes log shows the row reopened at or
# after <finished> (an item's ISO time): new work since that item. 1 when it shows none, 2 when the log
# cannot be read, the op fails, or <finished> is empty. A `done` event is no proof of a close (ar-6517); a row flipped
# open by hand in nvim writes no event, so it reads 1 (src/queue/addcheck.rs reopened).
row_reopened() { aq_store row-reopened --row "$1" --since "$2" --profile "${3-}" || { local rc=$?; [ "$rc" -le 2 ] || rc=2; return "$rc"; }; }

# The story row is Rust: `agent-queue store file-story` and its siblings (fleet src/queue/story.rs), called by aq_story.

# row_prios <states...> -> {"<board>:<id>": priority} of each open board row an item in those states
# (done aside) works (its row: or from: board: header, ITEM_JQ's .row), one board_ids read of those rows,
# or nothing when no item works a row or notes cannot answer (each item then keeps its own line). The
# row is where an item's priority lives (ar-3011): ORDER's row_prio reads it, so a retag re-ranks the
# item. Only the rows items work: the map is bound into the jq program text, and the whole board's
# (4,700 rows) was past the kernel's argument limit, so every ordered list failed. An untagged row reads
# normal in the feed, as fleet-dispatch row_priority maps it. With AQ_ROW_FEED set (cmd_list) the board
# read itself goes to that file too, for the listing's sizes (sizing_join).
row_prios() {
  aq_story row-prios --states "$*" ${AQ_ROW_FEED:+--feed "$AQ_ROW_FEED"} || store_rc $?
}

# row_prio_write <file> <priority> -- put the item's new priority on its board row through notes (`ptask
# tag --add`, which replaces the row's one priority tag), as gate_row writes a tag, so the row the
# queue order reads (row_prios) says it too. An item with no row has only its own line. Says the
# command to run by hand when notes fails.
row_prio_write() {
  aq_story row-prio-write --file "$1" --priority "$2" || store_rc $?
}

# row_brief <row words> <body> -> the brief a row holds for the task <body>: the body whole, markers
# off (an unclosed one cut at its opener), less its first line when that line is the row's own
# words, so a one-line task adds no brief and a long title the row was cut from stays whole. The
# row is the task's one record (QUEUE.md); notes stores a brief line shaped like a task escaped, so
# a checklist in it is never a child row.
row_brief() { aq_store row-brief --words "$1" --body "$2" || store_rc $?; }

# live_owner <kind> <value> [<self slug>] -> the active items that own <value>, one `<slug><TAB><state><TAB><session>`
# a line (none when it is free), <self slug> not counted. The one reader of the queue for "who has this
# already", read once under whatever lock the caller holds; each caller decides what an owner means (warn,
# refuse, keep). Kinds, by value:
#   area  <project>:<area>      another item of the project on the same `area:`
#   cause cause:<id>            a `cause:` tag; a later phase of AQ_ITEM_PLAN (add --plan) is the same work
#   row   <board>:<row id>      the row it works (`row:`) or takes (`takes:`)
#   pr    <owner>/<repo>#<N>    a PR in its `pr:` or `open_pr:`; a `validate` item reviews its author's PR and owns none
#   plan  <file>[#<phase>]      an item of the plan (its `plan:` field, or a task naming the file, never a canary's replay:
#                               PLAN_ITEMS_JQ); with a phase, the item
#         holding that phase: `phases:` of its `plan:`, else its task's first line ("P4 of <plan>", "Plan: <plan> phase 4")
#         or a task line opening with add_plan's brief ("Phase 4 of the plan <plan>", a phase promoted from its row)
# The store op `owners` reads it (fleet src/queue/owners.rs), under the shared lock unless this process holds one.
# The op never answers no with exit 1, so any failure (a locked queue, a build older than the op, a lock it cannot
# open) stops the whole command through store_rc, with the op's why on stderr: a check that could not run never
# reads as no owner, or an add would file a second item on owned work.
live_owner() {
  aq_store owners --kind "$1" --value "$2" --self "${3:-}" --own-plan "${AQ_ITEM_PLAN:-}" ${AQ_HELD:+--held} || store_rc $?
}

# cmd_overlaps [--self <slug>]... <row id>... -> `<id><TAB><slug><TAB><state><TAB><sessions>` for each row id an
# active item works (`row:`, any board) or takes (`takes:`): what `notes ptask add` asks of the rows a new row is
# like, to report the overlap (notes project_tasks/overlap.rs, ar-7421). Never an overlap: a --self item or
# AQ_OVERLAP_SELF (the item filing, file_story), and any item of their plan or of AQ_OVERLAP_PLAN (the plan of an
# add --plan phase filing, which file_story passes on, as this process unsets AQ_ITEM_PLAN): one plan's phases
# share words by design. Reads only; a queue it cannot read exits non-zero, which notes warns on.
cmd_overlaps() {
  local self=()
  while [ $# -gt 0 ]; do
    case "$1" in
      --self) [ -n "${2-}" ] || die "usage: agent-queue overlaps [--self <slug>]... <row id>..."; self+=("$2"); shift 2 ;;
      *) break ;;
    esac
  done
  [ $# -gt 0 ] || die "usage: agent-queue overlaps [--self <slug>]... <row id>..."
  [ -z "${AQ_OVERLAP_SELF:-}" ] || self+=("$AQ_OVERLAP_SELF")
  aq_store overlaps ${AQ_HELD:+--held} --self "${self[*]-}" --own-plan "${AQ_OVERLAP_PLAN:-}" "$@" || store_rc $?
}

# cmd_owner_check [--self <slug>] [--cause <id>] [--pr <owner>/<repo>#<N>] [--row <board>:<id>]... -> the first live
# item other than --self that owns the cause (its cause: tag), the PR or one of the rows, as
# `<what><TAB><slug><TAB><state><TAB><session>`, exit 3; no owner, exit 0. The board door asks it for an automated
# filing that carries a cause or a PR and refuses the filing on 3, so one red or one PR has one live item and no
# second row (notes project_tasks/intake.rs, ar-9810). Reads only; a queue it cannot read exits 1, which notes warns on.
cmd_owner_check() {
  local usage="usage: agent-queue owner-check [--self <slug>] [--cause <id>] [--pr <owner>/<repo>#<N>] [--row <board>:<id>]..."
  local self='' asks=() i own
  while [ $# -gt 0 ]; do
    [ -n "${2-}" ] || die "$usage"
    case "$1" in
      --self) self="$2" ;;
      --cause) asks+=(cause "cause:${2#cause:}") ;;
      --pr) [[ "$2" =~ ^[^/[:space:]]+/[^/#[:space:]]+#[0-9]+$ ]] || die "--pr takes <owner>/<repo>#<N>, not $2"; asks+=(pr "$2") ;;
      --row) [[ "$2" == ?*:?* ]] || die "--row takes <board>:<id>, not $2"; asks+=(row "$2") ;;
      *) die "$usage" ;;
    esac
    shift 2
  done
  [ ${#asks[@]} -gt 0 ] || die "$usage"
  for ((i = 0; i < ${#asks[@]}; i += 2)); do
    own="$(live_owner "${asks[i]}" "${asks[i + 1]}" "$self")" || exit 1
    [ -n "$own" ] || continue
    printf '%s\t%s\n' "${asks[i + 1]}" "${own%%$'\n'*}"
    exit 3
  done
}

# owner_check <flag> <value>... -- the owner checks of src/queue/addcheck.rs over the live items, under the lock
# this process holds (AQ_HELD) or a shared one taken for the read: one red, one PR, one plan phase and one board
# row each have one live item. A refusal exits as die did (1), or AQ_EX_OWNED for a row; a warning goes on.
owner_check() {
  local rc=0
  aq_store owner-check ${AQ_HELD:+--held} --me "${AGENT_QUEUE_ITEM:-}" --own-plan "${AQ_ITEM_PLAN:-}" "$@" || rc=$?
  case "$rc" in
    0) return 0 ;;
    1 | "$AQ_EX_OWNED") exit "$rc" ;;
  esac
  store_rc "$rc"
}

# area_held <project> <area> [<slug>] -- warn when another active item of the project already holds the area.
# Dispatch never picks a row on a held area (fleet-dispatch queue_areas); a start by hand (add --running, a
# session's own claim) is the human's call, so it is told who holds it and goes ahead.
area_held() { [ -n "$2" ] || return 0; owner_check --project "$1" --area "$2" --self "${3:-}"; }

# cause_owner <tags> [slug]: refuses when a live item other than <slug> already carries one of <tags>'
# `cause:`, so one red has one owner: triage's red fixes, fix-red's hand-queued ones and a session's
# own claim all come through add, and set and reopen check it too. A later phase of the same plan
# (AQ_ITEM_PLAN, add --plan) is the same work. Under the lock, so two filers cannot both pass.
# gate: aq-cause-owner
cause_owner() { [[ " $1 " == *" cause:"?* ]] || return 0; owner_check --tags "$1" --self "${2:-}"; }

# plan_phase_owner <slug> <plan file> <phase>...: refuses when a live item other than <slug> or the calling
# session's own item already holds one of the phases, whatever its slug: ar-3247 was queued as a plan's P4
# while ar-3228 built it under a row's slug, and both ran (2026-11-18).
plan_phase_owner() {
  local s="$1" file="$2"
  shift 2
  [ -n "$file" ] || return 0
  owner_check --self "$s" --plan "$file" --phases "$*"
}

# plan_flags_ok <task words> <want> <row> <pr> <mode> <running>: the flags `add --plan` refuses, each one naming a
# single item's work or a human's channel, which a plan's agent-made phases carry on their own.
plan_flags_ok() {
  [ "$1" -eq 0 ] || die "--plan writes its own tasks; pass no task with it"
  [ -z "$2" ] || die "--want names a human's channel; --plan items are agent-made and carry none"
  [ -z "$3" ] || die "--row links one item; a plan's phases each file a story under its epic: line"
  [ -z "$4" ] || die "--pr names the PR one item works; a plan's phases each record their own"
  [ "$5" = oneshot ] && [ -z "$6" ] || die "--plan items are queued oneshot items: no --mode plan or --running"
}

# add_parse_args <args>: cmd_add's options and task words, into its locals.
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

# add_plan_cmd: cmd_add --plan, reading its locals: the plan's open phases as queue items, from any caller.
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
  # Once triage gives the rows ids, fleet-dispatch reap returns each held phase to its row gated #after/ (reap_after_rows).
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

# add_check_args: cmd_add's task text and every option checked, before anything is looked up or written.
add_check_args() {
  [ -z "$dry" ] || die "--dry-run and --check go with --plan"
  [ -z "$picked" ] || die "--phase goes with --plan"
  if [ "${#task[@]}" -gt 0 ]; then text="${task[*]}"; elif [ -z "$job_run" ] && [ ! -t 0 ]; then text="$(cat)"; fi
  # A row's `item: <slug>` detail (file_story) is for triage, naming the item that filed it: only a promote's brief (--from board:) drops it.
  case "$from" in board:*) text="$(sed -E '/^item: [a-z0-9][a-z0-9.-]*$/d' <<<"${text:-}")" ;; esac
  job_admit "$mode" "$job_run" "$running"
  [ -n "$(printf '%s' "${text:-}" | tr -d '[:space:]')" ] || die "no task: pass it as arguments or on stdin"
  prio_rank "$priority" >/dev/null || die "--priority is $PRIO_LIST, not $priority"
  case "$weight" in '' | heavy | light) ;; *) die "--weight is heavy or light, not $weight" ;; esac
  [ -z "$running" ] || [ -n "$from_given$want" ] || from="$(running_from)"
  case "$from" in human | session | shepherd | canary | trainee | research:?* | auto:?* | item:?* | ask:?* | board:?*:?*) ;; *) die "--from is human, session, shepherd, canary, trainee, research:<facet>, auto:<filer>, item:<slug>, ask:<id> or board:<project>:<key>, not $from" ;; esac
  case "$agent" in *[!a-z0-9-]* | '') die "--agent is one word, not $agent" ;; esac
  local row_id='^[a-z0-9]+-[0-9]+$'
  [ -z "$epic" ] || [[ "$epic" =~ $row_id ]] || die "--epic is a row id, <code>-<N>, not $epic"
  row_guard "$row" "$epic$want" "$from"
  row_door "$row" "$running" "$project"
  check_tags "$tags"
}

# add_session: a hand-started session records itself and its window, in a worktree session on any world, and host:
# on a worker with or without one; and the epic a plan names. Both are bash (a tmux and host probe, a plan read).
add_session() {
  window='' host=''
  [ -z "$running" ] || [ -n "$session" ] || { IFS=$'\t' read -r session window < <(hand_start); host="$(hand_host)"; }
  session="$(qualified "$session")" || exit 1
  [ -n "$epic" ] || epic="$(plan_epic "${AQ_ITEM_PLAN:-}")"
}

# add_run: the add's steps in one store op (fleet src/queue/addrun.rs): resolve, the row type, admit, the hold under the
# lock (a twin, the owners, finished work, a board hold), takes, the story row with the lock let go, shape_sig, the write
# under the lock with its item_event, and mark_row. The caller is bash (lib/caller.sh) and goes in as flags: pull_ok's
# signals but land-step (the op adds that one for an add under way), the pull, the caller's item, landing and session.
# The op prints what the add says and hands its record back on fd 3: the item file, its slug and priority, and the
# from and overlap the steps settled, which overlap_settle and the start read. An exit the queue's callers read (held,
# gated, owned, finished, a busy lock) ends the add with it; any other ends it as die did. The lock is the op's: this
# process lets its own go first, as add_hold's lock replaced it.
add_run() {
  local rec rc=0 pok=''
  ! pull_ok "$running" "$from" "$from_given" || pok=1
  unlock
  {
    rec="$(printf '%s' "$text" | hold_run add-run --project "$project" --mode "$mode" --priority "$priority" \
      --priority-given "$priority_given" --tags "$tags" --after "$after" --from "$from" --from-given "$from_given" \
      --agent "$agent" --slug "$slug" --running "$running" --session "$session" --window "$window" --host "$host" \
      --title "$title" --epic "$epic" --want "$want" --row "$row" --takes "$takes" --pr "$pr" --run "$job_run" \
      --weight "$weight" --repeat "$repeat" --in-session "$(caller_in_session && echo 1)" --land "$(caller_land && echo 1)" \
      --pull "$(caller_pull && echo 1)" --pull-ok "$pok" --caller-item "$(caller_item)" --me "${AGENT_QUEUE_ITEM:-}" \
      --plan "${AQ_ITEM_PLAN:-}" --phases "${AQ_ITEM_PHASES-}" --phase-keys "${AQ_ITEM_PHASE_KEYS-}" \
      --item-takes "${AQ_ITEM_TAKES:-}" --why "$story_why" --rows-filed "${AQ_ROWS_FILED-}" --keep-after "${AQ_KEEP_AFTER-}" \
      --own-pr-set "${OWN_PR_SET-}" --held-days "$(held_days_setting)" --admission-log "$AQ_ADMISSION_LOG" \
      --sid "$(claude_sid)" --aq-by "${AQ_BY:-}" --wake-lib "$AQ_BIN/../lib/dispatch-wake.sh" \
      --record-fd 3 3>&1 >&4 4>&-)" || rc=$?
  } 4>&1
  case "$rc" in
    0) ;;
    "$AQ_EX_FINISHED" | "$AQ_EX_HELD" | "$AQ_EX_GATED" | "$AQ_EX_OWNED" | "$LOCK_BUSY") exit "$rc" ;;
    *) exit 1 ;;
  esac
  IFS=$'\x1f' read -r -d $'\x1e' f slug priority from overlap <<<"$rec"
}

# overlap_settle -- a --running add that overlaps a live item (add_overlap): a queued one records `overlaps:` this item,
# so dispatch skips it while this one runs, and a running one's session is told. Best effort: a failure is a stderr line, never a failed add.
overlap_settle() {
  local f st sid pane
  [ -n "$overlap" ] && [ -n "$running" ] || return 0
  f="$(find_item "$overlap")" && [ -n "$f" ] || return 0
  st="$(state_of "$f")"
  if [ "$st" = queued ]; then
    # One it already records keeps it: a second slug would let it start when the first is still live.
    [ -z "$(fm_get "$f" overlaps)" ] || return 0
    "$0" set "$overlap" overlaps="$slug" >/dev/null ||
      echo "agent-queue: $overlap did not take overlaps: $slug; mark it with agent-queue set $overlap overlaps=$slug" >&2
    return 0
  fi
  sid="$(fm_get "$f" sessions)"; sid="${sid##* }"
  [ -n "$sid" ] && command -v agent-panel >/dev/null || return 0
  # A session in a dialog would take the text as its answer (agent-ask deliver, fleet ask/deliver.rs, in_dialog).
  pane="$(agent-panel list --json 2>/dev/null | jq -rn --arg s "$sid" '[inputs | select(.session_id == $s and .status != "waiting" and (.host // "") == "") | .pane] | first // empty')"
  [ -n "$pane" ] || return 0
  agent-panel send --wait 0 --pane "$pane" "agent-queue: $slug (a session started by hand) works a row like this item's ($overlap): agent-queue show $slug. Check its work before you build the same thing." >/dev/null 2>&1 ||
    echo "agent-queue: could not tell $overlap's session about the overlap" >&2
}

# cmd_add: one add: its call parsed and checked here, its steps in add_run, then the start. An add the board holds
# that already has its row (a board pull from promote) leaves that row where it is; only one with no row gets an
# overflow row (addrun.rs board_hold).
cmd_add() {
  local project="" mode=oneshot priority=high tags="" after="" from=human agent=claude slug=""
  local running="" session="" task=() tag planf="" picked="" keep="" dry="" check="" weight="" title="" epic="" repeat="" from_given="" want="" row="" takes="" priority_given="" pr="" job_run="" story_why=""
  # What the steps below share, declared here so each reads and sets cmd_add's own (bash scope is dynamic).
  local text window host f overlap=''
  caller_load   # once here: a $(caller_item) below runs in a subshell, which would derive it again
  add_parse_args "$@"
  after="$(word_list "$after")"
  priority="$(aq_store add-priority --priority "$priority" --named "$priority_given$running$want$dry" --plan "$planf" \
    --tags "$tags" --from "$from" --in-session "$(caller_in_session && echo 1)")" || exit 1
  # A session's --running add with no priority files its new story at normal, real work in its turn; a
  # row it links gives its own below. The human's add by hand (no session) keeps high (ar-4374).
  [ -z "$running" ] || [ -n "$priority_given" ] || ! caller_in_session || priority=normal
  # --why names one priority (priority-reasons.tsv): checked before anything is written, since notes refuses a row of
  # another priority and the item was written anyway, row-less (ar-9974); an add that named no priority takes the reason's.
  [ -z "$story_why" ] || priority="$(aq_store add-why --why "$story_why" --priority "$priority" --named "$priority_given")" || exit 1
  if [ -n "$planf" ]; then add_plan_cmd; return; fi
  [ -z "$keep" ] || die "--keep goes with --plan"
  add_check_args
  add_session
  add_run
  overlap_settle
  [ -z "$running" ] && [ "${AGENT_QUEUE_START:-1}" = 1 ] || return 0
  # A --plan phase starts from add_plan, once its whole chain is written.
  [ -z "${AQ_ITEM_PLAN:-}" ] || return 0
  [ "$mode" = plan ] || { caller_at_hand "$from" && { [ "$priority" = urgent ] || [ -n "$want" ] || caller_human_session; }; } || return 0
  start_at_add "$f" "$slug" "$priority"
}

# start_at_add <file> <slug> <priority> -- start a just-queued item now: a plan session, the human's
# urgent ask (it waited up to a dispatch pass, ar-2944), what the human adds from their own interactive
# session or with --want (a normal or low one still waits its turn), and each queued phase of the human's urgent or
# high --plan (a held one waits for a pass: hold_reason). Not a normal or low one (waits_turn), not under the dispatch hold.
# Every outcome but a start is said here; fleet-dispatch start records the start itself (a dispatch `started` event).
start_at_add() {
  local h w
  w="$(waits_turn "$2" "$3")" && { echo "$w"; return 0; }
  # A free desk resource still goes to its best-ranked waiter first (src/queue/hold.rs desk_wait).
  h="$(hold_reason "$1")"
  [ -z "$h" ] || { echo "agent-queue: $2 waits its turn ($h), so a dispatch pass starts it"; return 0; }
  w="$(dispatch_held "$2" 2>&1)" && { echo "$w" >&2; return 0; }
  # The starter writes this item back through this script: free the lock, and keep the fd out of tmux.
  unlock
  fleet-dispatch start --item "$2" ||
    echo "agent-queue: $2 could not start now, so it stays queued for the next dispatch pass" >&2
}

# start <slug> -- start a queued item now through start_at_add, with its guards (a low one, a desk
# wait and the dispatch hold keep it queued). fleet-dispatch reap calls it for a requeued item of the human's.
cmd_start() {
  local slug="${1:?usage: agent-queue start <slug>}" f
  f="$(find_item "$slug")" && [ "$(state_of "$f")" = queued ] || die "$slug is not queued"
  [ "$(fm_get "$f" from)" = human ] || die "$slug is not the human's: only a pass starts it"
  start_at_add "$f" "$slug" "$(fm_get "$f" priority)"
}

# weight_of <project> <mode> <phases> -> sets WEIGHT, heavy or light, for a listed item with no weight line
# (src/queue/addsteps.rs weight_of, which add_resolve's op asks too). The memo key holds only what the op
# reads (two phases or more, not which), so a listing asks once per project and mode.
weight_of() {
  local MEMO_V words
  read -ra words <<<"$3"
  memo "weight:$1:$2:$((${#words[@]} >= 2))" aq_store add-weight --map "$AQ_MAP" --project "$1" --mode "$2" --phases "$3"
  WEIGHT="$MEMO_V"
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
# cmd_add --plan lets such a session add a line to its own plan (add_plan keeps the filed phases) and file
# the new phase itself: through overflow_row it is a board row all the same, as a dispatched caller's add is.
own_plan_item() {
  local f
  [ -n "${AGENT_QUEUE_ITEM:-}" ] && f="$(find_item "$AGENT_QUEUE_ITEM")" && [[ "$f" == */running/* ]] && [ -n "$(fm_get "$f" plan)" ] &&
    [ "$(realpath -m "$(fm_get "$f" plan)")" = "$(realpath -m "$1")" ]
}
