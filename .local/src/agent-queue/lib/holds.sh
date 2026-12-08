# shellcheck shell=bash
# agent-queue lib/holds.sh: Whether a queued item may start and what a board row waits on: hold_for and the gate verb and writers (the Rust evaluator and writers, src/queue/hold.rs, gate.rs, writers.rs and gateops.rs) behind the one-line wrappers here, the tag translation, the ask and PR reads, and the gate tags a row takes.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# after_status <slug> -> sets AST to what an `after:` waits on: empty while the slug has a live item
# (queued, running or waiting), else its latest done status. A re-queued slug is work again, whatever
# done/ holds. hold_for reads the same in Rust (src/queue/hold.rs after_status).
after_status() {
  AST=""
  [ -n "$(find_item "$1")" ] || AST="$(done_status "$1")"
}

# add_stacks <text> <tags> <type> -- prints 1 when the add under way may stack on its after: item's open PR
# (hold_for's stack check for an add, AQ_ADD_STACKS): a validate item, or a --plan phase (AQ_ITEM_PLAN) or
# phase brief whose row type is no check.
add_stacks() {
  if [[ " $2 " == *" validate "* ]] || { [ "$3" != check ] && { [ -n "${AQ_ITEM_PLAN:-}" ] || plan_phase_task "$1"; }; }; then echo 1; fi
}

# hold_call <op> [<flag> <value>]... [-- <word>...] -- a hold or gate op of the store core (src/queue/hold.rs,
# gate.rs, writers.rs; an op's words go after `--`) with the world it reads: the programs and settings the entry
# names (AQ_HOLD, AQ_PRESENCE, AQ_SCHEDULES, the PR cache, the desk's start window, the priority words,
# AGENT_QUEUE_NOW), the add under way (AQ_ADD_STACKS, AQ_ADD_PROJECT) and what a writer reads of the caller
# (AQ_KEEP_AFTER, OWN_PR_SET, AQ_ROWS_FILED). Its glue is this entry (cmd_glue). Fd 8 is closed: a probe
# it runs must not keep the queue lock held. Returns the op's own exit.
hold_call() {
  local op="$1"; shift
  aq_store "$op" --asks "$AQ_ASKS" --ask-bin "$AQ_ASK" --hold-bin "$AQ_HOLD" --presence "$AQ_PRESENCE" \
    --schedules "$AQ_SCHEDULES" --pr-cache "$AQ_PR_CACHE" --pr-ttl "$AQ_PR_TTL" --desk-start-min "$AQ_DESK_START_MIN" \
    --prio-words "${PRIO_WORDS[*]}" --glue "$SPLIT_DIR/agent-queue" --add-project "${AQ_ADD_PROJECT-}" \
    --keep-after "${AQ_KEEP_AFTER-}" --own-pr-set "${OWN_PR_SET-}" --rows-filed "${AQ_ROWS_FILED-}" --notes-bin notes \
    ${AGENT_QUEUE_NOW:+--now "$AGENT_QUEUE_NOW"} ${AQ_ADD_STACKS:+--add-stacks} "$@" 8>&-
}

# gate_fail <exit> -- a hold op that said no (exit 1: its reason is on stderr) ends the command, as a die did; any
# other exit is the store's (store_rc).
gate_fail() {
  [ "$1" -ne 1 ] || exit 1
  store_rc "$1"
}

# gate_no <exit> -- for an op whose exit 1 is its own no: that exit, any other the store's (store_rc).
gate_no() {
  [ "$1" -le 1 ] && return "$1"
  store_rc "$1"
}

# hold_store <op> <arg>... -- hold_call for an op that never says no: exit 1 is fatal too, since a failed
# evaluation must never read as no hold.
hold_store() {
  hold_call "$@" || { local rc=$?; store_rc "$((rc == 1 ? 2 : rc))"; }
}

# hold_for <after> <tags> [<file>] [<item file>] -> sets HOLD to why the item with these header values
# cannot start yet (empty: it can), HOLD_DEAD to 1 when that hold can never release (cmd_gate reads it),
# and HOLD_STACK to "<slug>=<PR>" for an after: slug that is live with an open PR, when the item waiting is
# a plan phase that is no check or a validate item (stacked: no hold). <file> is that item, which also
# names the human's work in a dead hold; <item file> names it for the stack check alone. The rules, each
# with its why, are src/queue/hold.rs (Eval::hold); a listing asks every queued item's in one call (holds_load).
# gate: aq-hold-for
hold_for() {
  local out
  out="$(printf '%s\x1f%s\x1f%s\x1f%s\n' "$1" "$2" "${3-}" "${4-}" | hold_store hold-for)"
  IFS=$'\x1f' read -r -d $'\x1e' HOLD HOLD_DEAD HOLD_STACK <<<"$out"
}

# holds_load <key>... -- one hold-for record a key on stdin (<after>\x1f<tags>\x1f<file>\x1f<item file>), and
# sets HB_WHY[<key>], HB_DEAD[<key>] and HB_STACK[<key>] (hold_for's HOLD, HOLD_DEAD and HOLD_STACK) from
# one hold-for call, which the caller declares. A listing or a gate --all asks every hold in one evaluation, so
# a probe (presence, the rbw listing, a PR's state, an agent-hold check) runs once, never a fork per item (ar-7868).
holds_load() {
  local out why dead stk i=1
  out="$(hold_store hold-for)" || return
  while IFS=$'\x1f' read -r -d $'\x1e' why dead stk; do
    HB_WHY[${!i}]="$why" HB_DEAD[${!i}]="$dead" HB_STACK[${!i}]="$stk"
    i=$((i + 1))
  done <<<"$out"
}

# gate_queue_tag <board tag> -> sets GQ to the queue tags that gate means (space-separated); returns 1
# when it is no gate. after/ and outbox/ have none: cmd_gate reads the board for them. An ask/<id> naming no option,
# on an ask that offers some, names them all (check_tags wants them named): any answer releases it.
# The mapping is the fleet crate's (src/queue/tags.rs queue_tag). A new kind also goes in notes-cli's
# GATE_KINDS (project_tasks/filing.rs), or `ptask edit --text` drops it.
gate_queue_tag() {
  local rc=0
  GQ="$(aq_store gate-queue-tag "$1" --asks "$AQ_ASKS")" || rc=$?
  [ "$rc" -eq 0 ] && return 0
  GQ=""
  store_rc "$rc"
}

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

# start_gate <slug> <after> <tags> <verb> <fix> [<item file>] -- a start by hand (add --running, move
# running of a queued item) waits on what holds the item, as the queue does: a live or dead after: or a
# tag gate that is not clear stops it, naming <fix> (ar-3260). <item file>: the queued item, for
# the stack check; none for an add (src/queue/writers.rs start_gate).
# gate: aq-hold-for
start_gate() { hold_call start-gate -- "$1" "$2" "$3" "$4" "$5" "${6-}" || gate_fail $?; }

# hold_reason <file> -> why a queued item cannot start yet, or nothing when it can.
hold_reason() { hold_call hold-reason -- "$1" || gate_fail $?; }

# gate [--json] (--all | <tag>...) -- each board gate tag clear, pending (why, in hold_for's words) or
# dead (it can never clear: take it off the row, or settle what it names), and any other tag none. after/ and
# outbox/<slug> (pending while a follow-up from that item waits in the outbox or an inbox) are read by the verb
# itself, from `notes board --json` (src/queue/gate.rs, board.rs). after/<row-id> is clear once that row closed
# done, dead once it was dropped or when no row has that id, pending while it is open or the board cannot be
# read; a dup-closed row reads as the row it was folded into. --all answers every gate tag on the board's open
# rows, and only those: fleet-dispatch's one call a pass (a board it cannot read fails it). --json: one {tag,
# state, why, queue} line per tag, queue the hold tags it means (gate_queue_tag), which fleet-dispatch
# promote puts on the row's item. With --all, a held hold/ tag also gets a clear line with `row` for each
# open row carrying it that the hold grants. Exit 0 when every gate is clear, else 3.
cmd_gate() {
  local rc=0
  hold_call gate -- "$@" || rc=$?
  case "$rc" in 0 | 3) return "$rc" ;; esac
  gate_fail "$rc"
}

# cmd_outbox_filed <slug> <board>:<id> [profile=<p>] -- triage filed the follow-up line `#from/<slug>` as row <id>: every
# open row gated #outbox/<slug> (a row its session returned on that line, `return --gate outbox/<slug>`) takes
# #after/<id> in its place (beside it while another line from <slug> still waits), so it starts once the prerequisite's
# row closes. A row never waits on its own id. Prints `<board>:<row> after/<id>` for each row it moved; exits 1 when one
# could not be moved (the gate reads dead until it is). src/queue/writers.rs outbox_filed.
cmd_outbox_filed() { aq_store outbox-filed --notes-bin notes -- "$@" 8>&- || gate_no $?; }

# gate_row <row> <profile> <lane> <tag>... -- add those gate tags to the board row through notes
# (`ptask tag --add`), as unstart_row writes it. Fails when notes does, with the command in GATE_HINT.
gate_row() {
  local rc=0
  GATE_HINT="$(aq_store gate-row --notes-bin notes -- "$@" 8>&-)" || rc=$?
  gate_no "$rc"
}

# return_gates <file> <chain> -> the board gate tags (no #, space-separated) for what a returned item still
# waits on, so its row waits on the board for the same: each live after: slug as after/<its row's id>,
# and each hold tag holding it now (gate_board_tag). An ask: tag goes back answered or not, so the
# human's answer still reaches the work when the row is promoted again (fleet-dispatch ask_decisions).
# An after: slug that closed ok is met, and one that closed otherwise is the dead cause the return
# settles, so neither goes, but the failed item a settle-after return keeps (AQ_KEEP_AFTER) goes as
# after/<its row's id>, since that row runs again. Nor does an after: item with no row that is in <chain> (the slugs this
# return closes, space-padded): it closes here undelivered, so nothing is left to wait on. Stops naming
# a hold with no board form: any other after: item with no row, or a tag value a hashtag cannot carry.
return_gates() { pending_gates "$(fm_get "$1" slug)" "$(fm_get "$1" after)" "$(fm_get "$1" tags)" "$2" return; }

# pending_gates <slug> <after> <tags> <chain> <verb> -> return_gates for these header values; <verb> is
# the act a refusal names (`return`, or `hold` for an add, cmd_add). An add passes no chain. A pr: gate on the
# item's own PR is dropped (it would wait on the merge of the work it restarts, ar-4042). src/queue/writers.rs pending_gates.
pending_gates() { hold_call pending-gates -- "$1" "$2" "$3" "$4" "$5" || gate_fail $?; }

# add_gates <slug> <after> <tags> -> sets AFTER_ITEMS to the item slugs of <after>, AFTER_ROWS to each
# <after> word that is an open row's id and no item's slug and whose gate is still pending, and ADD_HOLD to
# what the item's own after: and tags hold it on now (hold_for), empty when it can start. An add the queue
# takes waits on ADD_HOLD in queued/ (add_hold); a wait on a board row has no form on an item, so that add
# is filed as its row gated #after/<id> (add_board_hold, board_gates). Stops on a hold that never releases.
add_gates() {
  local out rc=0
  out="$(hold_call add-gates -- "$1" "$2" "$3")" || rc=$?
  [ "$rc" -eq 0 ] || gate_fail "$rc"
  IFS=$'\x1f' read -r -d $'\x1e' AFTER_ITEMS AFTER_ROWS ADD_HOLD <<<"$out"
}

# board_gates <slug> <tags> -> sets GATES to the board gate tags (no #, space-separated) of an add filed as
# its board row (add_board_hold): pending_gates for ADD_HOLD, plus after/<id> for each AFTER_ROWS.
board_gates() {
  GATES="$(hold_call board-gates --add-hold "$ADD_HOLD" --after-items "$AFTER_ITEMS" --after-rows "$AFTER_ROWS" -- "$1" "$2")" || gate_fail $?
}

# check_after <slugs> [<own slug>] -- stop on an `after:` slug no item has, or one naming the item
# itself, since neither ever releases: add, add --plan and `set after=` check (src/queue/writers.rs check_after).
# gate: aq-check-after
check_after() { aq_store check-after --slug "${2-}" -- "$1" 8>&- || gate_fail $?; }

# check_tags <tags> [<slug>] -- stop on a hold tag the queue could not read, so a gate is never silently
# open or shut: add and `set tags=` both check. Given the item's <slug> (set), a pr: tag on the item's
# own PR is refused too: the item would wait on its own merge. The rules are src/queue/tags.rs check; a
# board gate (AQ_BOARD_GATE) may name a decision sheet's line or project.
# gate: aq-check-tags
check_tags() {
  [[ "$1" == *[![:space:]]* ]] || return 0
  hold_call check-tags ${AQ_BOARD_GATE:+--board-gate} ${2:+--slug "$2"} -- "$1" || gate_fail $?
}

# waits_on <file> <slug> -- the item's `after:` names that slug.
waits_on() { aq_store waits-on -- "$1" "$2" 8>&- || gate_no $?; }

# waits_turn <slug> <priority> -- exit 0, and say so, when agent-queue must not start the item itself:
# a normal or low one waits for a dispatch pass, which starts the queue in priority order, so such work
# never jumps it (the human, 2026-11-12; normal "waits its turn", priority.md). Urgent and high start at
# once. The one place this rule lives (src/queue/writers.rs waits_turn).
waits_turn() { aq_store waits-turn -- "$1" "$2" 8>&- || gate_no $?; }

# dispatch_held <slugs> -- exit 0, and say so, when the dispatch hold (hold_pending, asked as no session)
# keeps agent-queue from starting those items itself, at add or when the item they wait on closes; a
# failing agent-hold holds. The one place both starts check it. 2026-11-12: an urgent plan item
# started at add under the human's dispatch hold.
dispatch_held() { hold_call dispatch-held -- "$1" || gate_no $?; }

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
# and free text to a want the ask does not offer all hold. The rule and its history: src/queue/asks.rs pending.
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
