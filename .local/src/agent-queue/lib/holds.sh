# shellcheck shell=bash
# agent-queue lib/holds.sh: the one-line wrappers of the Rust hold, gate, gate-writer and admission ops (src/queue/hold.rs, gate.rs, writers.rs, admit.rs: start_gate, pending_gates, add_gates, cmd_gate, check_tags, pull_ok, add_board_hold, row_door ...), and the ask and PR reads the verbs share.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# hold_run <op> <arg>... -- a hold or gate op of the store core with the world it reads: the programs and
# settings the entry names (AQ_HOLD, AQ_PRESENCE, AQ_SCHEDULES, the PR cache, the desk's start window,
# the priority words, AGENT_QUEUE_NOW) and the add under way (AQ_ADD_STACKS, AQ_ADD_PROJECT). Its glue is
# this entry (cmd_glue). Fd 8 is closed: a probe it runs must not keep the queue lock held. The exit is the
# op's: hold_store and gate_store read it.
hold_run() {
  local op="$1"; shift
  aq_store "$op" "$@" --asks "$AQ_ASKS" --ask-bin "$AQ_ASK" --hold-bin "$AQ_HOLD" --presence "$AQ_PRESENCE" \
    --schedules "$AQ_SCHEDULES" --pr-cache "$AQ_PR_CACHE" --pr-ttl "$AQ_PR_TTL" --desk-start-min "$AQ_DESK_START_MIN" \
    --prio-words "${PRIO_WORDS[*]}" --glue "$SPLIT_DIR/agent-queue" --add-project "${AQ_ADD_PROJECT-}" --map "$AQ_MAP" \
    ${AGENT_QUEUE_NOW:+--now "$AGENT_QUEUE_NOW"} ${AQ_ADD_STACKS:+--add-stacks} 8>&-
}

# hold_store <op> <arg>... -- a hold op of the store core (src/queue/hold.rs: hold-for, pr-state,
# hold-pending, stack-pr). No hold op answers no, so exit 1 is fatal too: a failed evaluation must never
# read as no hold.
hold_store() {
  hold_run "$@" || { local rc=$?; store_rc "$((rc == 1 ? 2 : rc))"; }
}

# gate_store <op> <arg>... -- a gate or gate-writer op (src/queue/gateops.rs). Exit 0 is done, 1 the op's own
# no (a wait that is not met, a start that did not take), 3 a gate not clear (gate): each is returned. Any other
# exit is a refusal the op printed (`agent-queue: <why>`), which stops the whole command as `die` did, from
# inside a $(...) too.
gate_store() {
  local rc=0
  hold_run "$@" || rc=$?
  case "$rc" in 0 | 1 | 3) return "$rc" ;; esac
  exit 1
}

# after_status <slug> -> sets AST to what an `after:` waits on: empty while the slug has a live item
# (queued, running or waiting), else its latest done status. A re-queued slug is work again, whatever
# done/ holds. The evaluator reads the same in Rust (src/queue/hold.rs after_status).
after_status() {
  AST=""
  [ -n "$(find_item "$1")" ] || AST="$(done_status "$1")"
}

# add_stacks <text> <tags> <type> -- prints 1 when the add under way may stack on its after: item's open PR
# (the evaluator's stack check for an add, AQ_ADD_STACKS): a --plan phase (AQ_ITEM_PLAN) or phase brief whose
# row type is no check. A validate item never does: it stacks only on the PR it reviews (hold.rs review_stack).
add_stacks() {
  if [ "$3" != check ] && { [ -n "${AQ_ITEM_PLAN:-}" ] || plan_phase_task "$1"; }; then echo 1; fi
}

# holds_load <key>... -- one hold-for record a key on stdin (<after>\x1f<tags>\x1f<file>\x1f<item file>), and
# sets HB_WHY[<key>], HB_DEAD[<key>] and HB_STACK[<key>] (the item's hold: why it cannot start, 1 when that
# can never release, and "<slug>=<PR>" for an after: slug that is live with an open PR, when the item waiting
# is a plan phase that is no check or a validate item: stacked, no hold) from
# one hold-for call, which the caller declares. A listing asks every hold in one evaluation, so
# a probe (presence, the rbw listing, a PR's state, an agent-hold check) runs once, never a fork per item (ar-7868).
holds_load() {
  local out
  out="$(hold_store hold-for)" || return
  holds_apply "$out" "$@"
}

# holds_apply <hold-for answer> <key>... -- sets HB_WHY, HB_DEAD and HB_STACK of each key from that answer, in
# order: holds_load's read, for a caller that ran the call itself (items_json runs it in the background).
holds_apply() {
  local out="$1" why dead stk i=1
  shift
  while IFS=$'\x1f' read -r -d $'\x1e' why dead stk; do
    HB_WHY[${!i}]="$why" HB_DEAD[${!i}]="$dead" HB_STACK[${!i}]="$stk"
    i=$((i + 1))
  done <<<"$out"
}

# start_gate <slug> <after> <tags> <verb> <fix> [<item file>] -- a start by hand (add --running, move
# running of a queued item) waits on what holds the item, as the queue does: a live or dead after: or a
# tag gate that is not clear refuses it, naming <fix> (ar-3260). <item file>: the queued item, for
# the stack check; none for an add. The rules, each with its why, are src/queue/hold.rs (Eval::hold).
# gate: aq-hold-for
start_gate() { gate_store start-gate "$1" "$2" "$3" "$4" "$5" "${6-}"; }

# hold_reason <file> -> why a queued item cannot start yet, or nothing when it can.
hold_reason() { gate_store hold-reason "$1"; }

# The mapping is the fleet crate's (src/queue/tags.rs queue_tag, board_tag). A new kind also goes in notes-cli's
# GATE_KINDS (project_tasks/filing.rs), or `ptask edit --text` drops it.
# gate_board_tag <queue tag> [<day>] -> sets GB to that hold's board gate tag (no #), a nightly: one
# dated <day> (the item's at: date) when given; returns 1 when it has none: no hold tag, or a value a
# hashtag cannot carry (src/queue/tags.rs board_tag).
gate_board_tag() {
  local rc=0
  GB="$(aq_store gate-board-tag "$1" ${2:+--day "$2"})" || rc=$?
  [ "$rc" -eq 0 ] && return 0
  GB=""
  store_rc "$rc"
}

# gate [--json] (--all | <tag>...) -- each board gate tag clear, pending (why, in the evaluator's words) or
# dead (it can never clear: take it off the row, or settle what it names), and any other tag none (src/queue/gate.rs).
# after/<row-id> is clear once that row closed done, dead once it was dropped or when no row has that
# id, pending while it is open or the board cannot be read; a dup-closed row reads as the row it was
# folded into. outbox/<slug> is pending while a follow-up from that item waits in the outbox or an inbox.
# One `notes board --json --id` read and one rbw list serve every tag; --all also reads the open board for
# its tags. --all answers every gate tag on the board's open rows, and only those: fleet-dispatch's one call
# a pass (a board it cannot read fails it). --json: one {tag, state, why, queue, stack} line per tag, queue
# the hold tags it means, which fleet-dispatch promote puts on the row's item. With --all, a held hold/ tag
# also gets a clear line with `row` for each open row carrying it that the hold grants. Exit 0 when every
# gate is clear, else 3.
cmd_gate() { gate_store gate "$@"; }

# cmd_outbox_filed <slug> <board>:<id> [profile=<p>] [blocker=yes] -- triage filed the follow-up line `#from/<slug>` as row <id>: every
# open row gated #outbox/<slug> (a row its session returned on that line, `return --gate outbox/<slug>`) takes
# #after/<id> in its place (beside it while another blocker line from <slug> still waits), so it starts once the prerequisite's row closes.
# The blocker is the line marked #why/blocks-work (blocker=yes); with none marked, every line is (board.rs outbox_regate). A row never waits on its own id. Prints
# `<board>:<row> after/<id>` for each row it moved; exits 1 when one could not be moved (the gate reads dead until it is).
cmd_outbox_filed() { gate_store outbox-filed "$@"; }

# hold_resource <name> -- an agent-hold resource name: one path segment of letters, digits, . _ -.
hold_resource() { [[ "$1" =~ ^[A-Za-z0-9._-]+$ ]] && [ "$1" != . ] && [ "$1" != .. ]; }

# hold_pending <resource> -> who holds that agent-hold resource and why, or nothing once it is free,
# asked as no session (src/queue/hold.rs hold_pending).
hold_pending() { hold_store hold-pending "$1"; }

# ask_pending <id>[=<option>[+<option>]] -> why that agent-ask still holds an item, or nothing once
# it is answered: with one of those options when named (the answer's first word, else the one
# option the answer names, agent-ask answer-names), or in free text, an answer that names no option,
# which reaches the work through the item's brief (fleet-dispatch ask_decisions). Pending, cancelled, no such ask,
# an empty answer, an answer naming another option or several, any other answer to an ask that lists no options,
# and free text to a want the ask does not offer all hold; a routed ask (cancelled with routed_row:) holds, not dead,
# until its row's close answers it done, which releases any want. The rule and its history: src/queue/asks.rs pending.
# gate: aq-ask-pending
ask_pending() { aq_store ask-pending "$1" --asks "$AQ_ASKS" --ask-bin "$AQ_ASK" || store_rc $?; }

# ask_dead <ask_pending's answer> -> 0 when that answer can never change (src/queue/asks.rs dead). hold_for reads
# it as dead, and settle-after --all settles it (settle_dead_ask).
ask_dead() { aq_store ask-dead "$1" || store_rc $?; }

# dead_ask_tag <file> -> the item's first ask: tag whose ask can never release it (ask_dead), else nothing.
dead_ask_tag() {
  local t
  for t in $(fm_get "$1" tags); do
    [[ "$t" == ask:?* ]] && ask_dead "$(ask_pending "${t#ask:}")" && { printf '%s' "$t"; return 0; }
  done
  return 0
}

# ask_options <id> -> the ask's answer vocabulary, one option per line; nothing when it has none.
ask_options() { aq_store ask-options "$1" --asks "$AQ_ASKS" || store_rc $?; }

# pr_state <owner/repo#N> -> the PR's state (MERGED, OPEN, CLOSED), or nothing when its forge cannot say,
# cached as src/queue/hold.rs pr_state says (MERGED for good, any other answer AQ_PR_TTL seconds).
pr_state() { hold_store pr-state "$1"; }

# gate_row <row> <profile> <lane> <tag>... -- add those gate tags to the board row through notes
# (`ptask tag --add`), as unstart_row writes it. Fails when notes does, with the command in GATE_HINT.
gate_row() {
  local rc=0
  GATE_HINT="$(gate_store gate-row "$@")" || rc=$?
  return "$rc"
}

# return_gates <file> <chain> -> the board gate tags (no #, space-separated) for what a returned item still
# waits on, so its row waits on the board for the same: each live after: slug as after/<its row's id>,
# and each hold tag holding it now (src/queue/writers.rs pending_gates). An ask: tag goes back answered or not, so the
# human's answer still reaches the work when the row is promoted again (fleet-dispatch ask_decisions).
# An after: slug that closed ok is met, and one that closed otherwise is the dead cause the return
# settles, so neither goes, but the failed item a settle-after return keeps (AQ_KEEP_AFTER) goes as
# after/<its row's id>, since that row runs again. Nor does an after: item with no row that is in <chain> (the slugs this
# return closes, space-padded): it closes here undelivered, so nothing is left to wait on. Dies naming
# a hold with no board form: any other after: item with no row, or a tag value a hashtag cannot carry.
return_gates() { pending_gates "$(fm_get "$1" slug)" "$(fm_get "$1" after)" "$(fm_get "$1" tags)" "$2" return; }

# pending_gates <slug> <after> <tags> <chain> <verb> -> return_gates for these header values; <verb> is
# the act a refusal names (`return`, or `hold` for an add, cmd_add). An add passes no chain. AQ_KEEP_AFTER
# and OWN_PR_SET ride along (writers.rs Pending).
pending_gates() {
  gate_store pending-gates "$1" "$2" "$3" "$4" "$5" --keep-after "${AQ_KEEP_AFTER-}" --own-pr-set "${OWN_PR_SET-}"
}

# add_gates <slug> <after> <tags> -> sets AFTER_ITEMS to the item slugs of <after>, AFTER_ROWS to each
# <after> word that is an open row's id and no item's slug and whose gate is still pending, or an
# outbox/<slug> whose line still waits for triage (ar-9763), and ADD_HOLD to
# what the item's own after: and tags hold it on now, empty when it can start. An add the queue
# takes waits on ADD_HOLD in queued/ (add_hold); a wait on a board row has no form on an item, so that add
# is filed as its row gated #after/<id> (add_board_hold, board_gates). Dies on a hold that never releases.
# AQ_ROWS_FILED: the rows add --plan just filed, open with no board read to say so.
add_gates() {
  local out
  out="$(gate_store add-gates "$1" "$2" "$3" --rows-filed "${AQ_ROWS_FILED-}")" || exit 1
  IFS=$'\x1f' read -r -d $'\x1e' AFTER_ITEMS AFTER_ROWS ADD_HOLD <<<"$out"
}

# board_gates <slug> <tags> -> sets GATES to the board gate tags (no #, space-separated) of an add filed as
# its board row (add_board_hold): pending_gates for ADD_HOLD, plus after/<id> for each AFTER_ROWS id and
# each outbox/<slug> as given.
board_gates() {
  GATES="$(gate_store board-gates "$1" "$AFTER_ITEMS" "$2" --hold-why "$ADD_HOLD" --rows "$AFTER_ROWS" \
    --keep-after "${AQ_KEEP_AFTER-}" --own-pr-set "${OWN_PR_SET-}")" || exit 1
}

# check_after <slugs> [<own slug>] -- die on an `after:` slug no item has, or one naming the item
# itself, since neither ever releases: add (add_gates, which add --plan calls too) and `set after=` check.
# gate: aq-check-after
check_after() { gate_store check-after "$1" "${2-}"; }

# check_tags <tags> [<slug>] -- die on a hold tag the queue could not read, so a gate is never silently
# open or shut: add and `set tags=` both check. Given the item's <slug> (set), a pr: tag on the item's
# own PR is refused too: the item would wait on its own merge (OWN_PR_SET: the PRs the same `set` writes). The rules
# are src/queue/tags.rs check; a board gate (AQ_BOARD_GATE, gate) may name a decision sheet's line or project.
# gate: aq-check-tags
check_tags() {
  local -a args=()
  [[ "$1" == *[![:space:]]* ]] || return 0
  [ -z "${AQ_BOARD_GATE:-}" ] || args+=(--board-gate)
  [ -z "${2-}" ] || args+=(--slug "$2" --own-pr-set "${OWN_PR_SET-}")
  gate_store check-tags "$1" "${args[@]}" || exit 1
}

# waits_on <file> <slug> -- the item's `after:` names that slug.
waits_on() { gate_store waits-on "$1" "$2"; }

# waits_turn <slug> <priority> -- exit 0, and say so, when agent-queue must not start the item itself:
# a normal or low one waits for a dispatch pass, which starts the queue in priority order, so such work
# never jumps it (the human, 2026-11-12; normal "waits its turn", priority.md). Urgent and high start at
# once. The one place this rule lives (writers.rs waits_turn).
waits_turn() { gate_store waits-turn "$1" "$2"; }

# dispatch_held <slugs> -- exit 0, and say so, when the dispatch hold (hold_pending, asked as no session)
# keeps agent-queue from starting those items itself, at add or when the item they wait on closes; a
# failing agent-hold holds. The one place both starts check it. 2026-11-12: an urgent plan item
# started at add under the human's dispatch hold.
dispatch_held() { gate_store dispatch-held "$1"; }

# --- Intake admission (src/queue/admit.rs, its ops admitops.rs) ---------------------------------------

# admit_run [hold_run] <op> <arg>... -- an admission op; one that reads the hold world (land-step) is named after hold_run.
# Exit 0 is done and 1 the op's own no, each returned; AQ_EX_HELD, AQ_EX_GATED and AQ_EX_OWNED (a held add whose words
# notes matched to a row already started, overflow_said `taken`) end the add with that exit; any
# other exit is a refusal the op printed (`agent-queue: <why>`), which stops the whole command as `die` did, from
# inside a $(...) too (store_rc). A held or gated exit ends only a subshell, so an op that can answer one is
# never called inside $(...). Each wrapper below returns in bash first when its op has nothing to decide, so a
# plain add starts no op.
admit_run() {
  local rc=0 run=aq_store
  [ "$1" != hold_run ] || { run=hold_run; shift; }
  "$run" "$@" || rc=$?
  case "$rc" in
    0 | 1) return "$rc" ;;
    "$AQ_EX_HELD" | "$AQ_EX_GATED" | "$AQ_EX_OWNED") exit "$rc" ;;
  esac
  store_rc "$rc"
}

# held_days_setting -> the days the admission log and its counts keep, as set: AGENT_QUEUE_HELD_DAYS (a test's),
# else queue.AQ_HELD_DAYS. The op checks it is a whole number above 0 (admit.rs held_days).
held_days_setting() { printf '%s' "${AGENT_QUEUE_HELD_DAYS:-$(settings_get queue.AQ_HELD_DAYS)}"; }

# admission_log <from> <project> <slug> <title> <why> -> one line in AQ_ADMISSION_LOG, which keeps the window
# only; exit 1, the log left as it is, when the window cannot be read. Called under the lock.
admission_log() {
  admit_run admission-log --days "$(held_days_setting)" --log "$AQ_ADMISSION_LOG" \
    --from "$1" --project "$2" --slug "$3" --title "$4" --why "$5"
}

# running_from -> the `from` of a --running record that names no --from or --want: a session's record of its own
# work is the session's, item:<slug> in a queue item's session, and `from: human` stays for what the human typed
# (a terminal add, --want, the hub's Add) (ar-4154).
running_from() {
  if [ -n "$(caller_item)" ]; then echo "item:$(caller_item)"
  elif [ -n "$(caller_session)" ]; then echo session
  else echo human; fi
}

# Only the board fills the queue (the human, 2026-11-18, after three filers' 225 `night` items took the
# runnable count from 205 to 362 when the night window opened): dispatch's pull (kind dispatch: fleet-dispatch's
# promote, trainee and epic-verify adds), agent-land's merge-owed steps (kind land, ar-5865), a session's own
# --running record, the human, at a terminal or in a session they started (caller_hand), and a plan's phases
# (AQ_ITEM_PLAN, set by add --plan alone: the entry point unsets it): the plan is work already given, and its
# phases chain by item after:, which a board row cannot carry once the row goes through intake. The kind is what
# `agent-panel caller` derives from the cgroup and the claude ancestor (lib/caller.sh), never a variable the
# caller sets: before ar-6691 any shell passed with AGENT_QUEUE_PULL=dispatch. Any other add, a dispatch-run
# agent's or a filer's, is filed on the board instead and exits AQ_EX_HELD (add_board_hold).
# Provisional (rules.jsonl, anchor "Only the board fills the queue"): hand sessions add straight in;
# the human, 2026-11-19, made their want start at add there (start_at_add).
# pull_ok <running> <from> <from_given> -> true when this add may go into the queue at all: one of the
# signals below holds, and its row of admission.json is active (src/queue/admission.rs pull_ok). The signals
# are caller identity, which is bash (lib/caller.sh).
# gate: aq-pull-ok
pull_ok() {
  local sig=''
  [ -n "$1" ] && sig+=,running
  [ -n "${AQ_ITEM_PLAN:-}" ] && sig+=,plan
  caller_is dispatch && sig+=,dispatch
  caller_land && sig+=,land
  caller_start && sig+=,start
  caller_hand "$2" "$3" && sig+=,human
  [ -n "${under_way:-}" ] && sig+=,land-step
  test -n "$sig" || return 1   # no signal holds: nothing to look up
  aq_store pull-ok --signals "${sig#,}" || store_rc $?
}

# land_step <title> <first line> <pr> -> true when this add is a step of work under way: a queue item's session
# files the landing of PRs that are still open (admit.rs land_step). cmd_add reads it once into under_way, which
# pull_ok and story_owed pass: with intake closed, 20 such steps went to the board and notes refused each
# (2026-12-05, ar-7743). An unread PR state (gh down) is not OPEN, so the add fails closed to the board.
land_step() {
  [ -n "$(caller_item)" ] && [[ "$1" =~ ^[Ll]and([^A-Za-z]|$) ]] || return 1
  admit_run hold_run land-step --item "$(caller_item)" --title "$1" --line "$2" --pr "$3"
}

# overflow_row <project> <title> <priority> <epic> <want> <task> <gates> <name> [<tags>] -- an add the queue does
# not take leaves its board row un-started, ranked as filed (`#requested` first) with the whole task under
# it as its brief, carrying <gates> (board gate tags, no #) when it waits on any, and says so on stderr, and
# prints `held <name> -> <board>:<id>` on stdout, the line every caller reads the row from (never stderr). A project
# with no board to file on gets the command to run by hand and a non-zero return: the caller still holds
# the task, and nothing was written. A board that refused the row exits AQ_EX_GATED (admit.rs overflow_said).
overflow_row() {
  local kept gates="${7:-}"
  kept="$(file_story "$1" "$2" "$3" "$4" "$5" "$6" keep "$gates" "${9:-}")"
  admit_run overflow-say --kept "$kept" --project "$1" --name "$8" --gates "$gates"
}

# add_board_hold -- cmd_add's add that is not the queue's to pull (pull_ok), or that waits on a board row
# (AFTER_ROWS), under the lock: logged, the lock let go, and its board row filed, gated (GATES, set by add_admit) or left
# where it is (admit.rs board_hold); then exits held. It runs inside cmd_add and reads its locals.
add_board_hold() {
  local bwhy=board-only rboard='' rlab=''
  [ -z "$GATES" ] || bwhy=gated
  admission_log "$from" "$project" "$slug" "$hold_title" "$bwhy"
  unlock
  [ -z "$row" ] || [ -z "$GATES" ] || IFS=$'\t' read -r rboard rlab _ < <(aq_project_board "$project")
  admit_run board-hold --row "$row" --from "$from" --slug "$slug" --gates "$GATES" --board "$rboard" --lab "$rlab"
  overflow_row "$project" "$hold_title" "$priority" "$epic" "${want:-$(requested_tag "$tags" && echo human)}" "$text" "$GATES" "$slug" "$tags" || exit $?
  exit "$AQ_EX_HELD"
}

# story_refused <story> <slug>: an add whose own story row was refused queues nothing and exits
# AQ_EX_GATED for a refusal by the board's intake (file_story's `gated`).
story_refused() { [ "$1" != gated ] || admit_run story-refused --story "$1" --slug "$2"; }

# job_check <run> <running> -- a --mode job add's command is one agentctl runner and its arguments; dies on one
# a job item cannot run (admit.rs job_check, the runner confs in AGENTCTL_CONF_DIR). add and `set run=` check.
job_check() { admit_run job-check --run "$1" --running "$2"; }

# job_admit <mode> <run> <running> -- the --mode and --run of an add must agree (die). A job item's own words are its
# command, so it needs no task beside it: sets the caller's `text` when it has none.
job_admit() {
  local t
  case "$1" in oneshot | plan) [ -n "$2" ] || return 0 ;; esac   # the usual add: nothing to agree
  t="$(admit_run job-admit --mode "$1" --run "$2" --running "$3" --text "${text:-}")" || exit 1
  [ -z "$t" ] || text="$t"
}

# job_keep_gates <mode> <running> <from> <from_given> -- a job item is never filed as a board row: a row cannot carry
# --run. It goes in only from a caller pull_ok takes, and waits on queue items, not a board row (admit.rs).
job_keep_gates() {
  local pulled=0
  [ "$1" = job ] || return 0
  ! pull_ok "$2" "$3" "$4" || pulled=1
  admit_run job-keep-gates --mode "$1" --pulled "$pulled" --after-rows "${AFTER_ROWS:-}"
}

# row_door <row> <running> <project> -- --row is a session recording the row it works (--running), a link and
# not a promotion. Any other add naming a row would start it, which is promote's alone (fleet-dispatch promote,
# the Board's Start), so it queues nothing and exits AQ_EX_HELD, naming that command on the agent board the
# row's code names, else <project>'s, with that board's notes profile (ar-7240, one door from board to queue).
row_door() {
  local p board='' prof=''
  [ -n "$1" ] && [ -z "$2" ] || return 0   # no row, or a --running link: no promote to name
  p="$(project_of_code "${1%-*}")"
  IFS=$'\t' read -r board prof _ < <(aq_project_board "${p:-$3}")
  admit_run row-door --row "$1" --running "$2" --board "${board:-$3}" --profile "$prof"
}

# row_guard <row> <epic and want> <from> -- --row links a row already filed, so it shapes no new story and is no
# board pull (admit.rs row_guard).
row_guard() { [ -z "$1" ] || admit_run row-guard --row "$1" --shaped "$2" --from "$3"; }
