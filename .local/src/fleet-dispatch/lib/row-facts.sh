# shellcheck shell=bash
# fleet-dispatch lib/row-facts.sh: Reads the facts of each board row (stage, kind, tier, worker, size, sprint, priority, gates, signatures, scope and holds) and emits the eligible rows (candidates); the stalled, row-state, unowned and starved reads.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# A row's rank is priority.sh's prio_text_rank_set (PRIO): a bare row is the row grammar's default, as the queue gets it.

# row_fact <field> <text> [cleanup] -- one pure fact of one row (walk.rs has the fields); it fails, naming the row, when the store does,
# so no caller reads a failed call as an empty tier or signature. A walk reads its rows' facts in the store (candidates.rs).
row_fact() { local r; r=$(printf '%s' "-$ROW_US$2$ROW_US$ROW_US${3:-1}$ROW_US$ROW_RS" | dispatch_store walk-facts --lane agent) || { say "the store could not read the facts of this row: ${2:0:120}"; return 1; }; cut -d "$ROW_US" -f "$1" <<<"$r"; }

# row_sig <row text> -> a verdict's cache key: the sig of the text the judge rules on (walk.rs sig_text).
row_sig() { row_fact 8 "$1"; }

# policy_sig -> changes whenever the policy does: it dates a verdict, it does not void one (the policy-sig store op, reads.rs).
# Unreadable (a stale binary prints nothing) it fails, and the judge refuses (judge, verdicts.sh), so no verdict is written with an empty sig.
policy_sig() {
  local s; s=$(dispatch_store policy-sig --policy "$DISPATCH_POLICY" --doc "$DISPATCH_CAPABILITIES_DOC") && [ -n "$s" ] ||
    { warn "policy_sig: fleet-dispatch store policy-sig printed nothing (a stale fleet binary?)"; return 1; }
  echo "$s"
}

# policy_rules -> the policy's rule ids as a JSON array, for the judge's candidate list (judge)
policy_rules() { judge_rules "$DISPATCH_POLICY" | jq -Rsc 'split("\n") | map(select(length > 0))'; }

# load_gates -- GATE_ST and GATE_WHY by board gate tag: its state (clear, pending or dead) and
# hold_for's words, for every gate an open row carries, from one `store gates`
# (walkload.rs: it reads the holds and `agent-queue gate --json --all`, the one evaluator, which reads rbw and the board
# once). GATES_OUT keeps the answer as it came, the scope holds with it, for a walk (walk_store). A line naming a row (a
# held #hold/ the hold grants that row by its row, epic or plan id) is keyed <tag>@<row id>. Once a pass: each entry point calls it before its subshells, as fleet_hosts, and
# walk_store when none did. A read that failed leaves GATES_FAILED, and then no board row starts: any row could carry
# a gate that is not clear.
load_gates() {
  [ -z "${GATES_LOADED:-}" ] || return 0
  declare -gA GATE_ST=() GATE_WHY=()
  local out t s w fail=''
  out=$(dispatch_store gates --hold "${DISPATCH_AGENT_HOLD:-$HERE/agent-hold}") || { fail=${out:-store gates failed}; out=''; }
  GATES_LOADED=1 GATES_FAILED=$fail GATES_OUT=$out
  [ -z "$fail" ] || { say "$fail, so no board row starts this pass"; return 0; }
  while IFS=$'\x1f' read -r t s w _; do
    [ -z "$t" ] || GATE_ST[$t]=$s GATE_WHY[$t]=$w
  done <<<"${out#*"$ROW_RS"}"
}

# promote_feed -> `notes board --json --waiting`, a copy kept DISPATCH_FEED_TTL seconds and shared with promote (feed.rs).
# rc 1 when notes failed.
promote_feed() { dispatch_store promote-feed; }

# load_pool_idle -- POOL_IDLE, `repo TAB pool` per repo whose CI runs on an idle pool (`store idle-repos`, from
# prometheus), once a process: an entry point calls it in its own shell, so each walk of a pass reads the same pools.
load_pool_idle() {
  [ -z "$POOL_IDLE_LOADED" ] || return 0
  POOL_IDLE_LOADED=1
  POOL_IDLE=$(PROM_TIMEOUT=5 dispatch_store idle-repos "$DISPATCH_CLASSES") || POOL_IDLE=''
}

# row_lane <profile> <project> <lane> <key> -> the lane the row is on: the one given, else the other
# board's, said on stderr; exit 1 when it is on neither. A hand start typed without --agent found
# nothing and was told its open agent row was "no longer open" (2026-11-19).
row_lane() {
  local other=agent
  [ "$3" = human ] || other=human
  if [ -n "$(row_line "$1" "$2" "$3" "$4")" ]; then echo "$3"
  elif [ -n "$(row_line "$1" "$2" "$other" "$4")" ]; then say "start: $4 is on the $other board, so it starts from there"; echo "$other"
  else return 1
  fi
}

# walk_env -- in the caller's subshell, export what a walk and judged_keys read besides their stdin.
walk_env() {
  export SUGGEST OFF_SAY GATES_FAILED VERDICTS DISPATCH_T3_OBSERVER UNATTENDED_TIER_CEILING DISPATCH_WORKERS \
    DISPATCH_DETAIL_CHARS DISPATCH_KINDS LAB_STAGES DISPATCH_PROFILES DISPATCH_OFF_PROJECTS DISPATCH_CLEANUP_PROJECTS \
    DISPATCH_T3_SKIP DISPATCH_CLEANUP_NOT DISPATCH_POLICY \
    DISPATCH_CAPABILITIES_DOC DISPATCH_PROJECT_MAP DISPATCH_CONF DISPATCH_FIX_TRIES DISPATCH_SKIP_TTL_HOURS SAY_QUIET
  export DISPATCH_TODAY="${DISPATCH_TODAY:-$(date +%F)}"
}

# judged_keys -> "<project>\t<lane>\t<key>\t<line sig>\t<details sig>" for the verdict in force on each row, which a
# walk passes by (candidates.rs, `store judged-keys`).
judged_keys() { (walk_env; dispatch_store judged-keys); }

# walk_store <mode> <judged> [judging] -> one `store walk` (candidates.rs) over every lab project: a JSON line a row,
# the tier-3 rows under mode t3, the rows a worker takes under open. The pass's gates, <judged> and idle pools go in on
# stdin. load_gates runs in this shell, so a caller reads GATE_ST after a redirected walk.
walk_store() {
  load_gates
  (walk_env; walk_frame "$2" | dispatch_store walk --mode "$1" ${3:+--judging "$3"})
}

# walk_frame <judged> -> a walk's stdin: the pass's gates, <judged> and the idle pools, \x1d between them.
walk_frame() { printf '%s\x1d%s\x1d%s' "${GATES_OUT:-}" "$1" "${POOL_IDLE:-}"; }

# cmd_candidates -> one JSON line per open row a worker takes (with SUGGEST=1, every agent row too)
# that no verdict holds, with its details. A #plan row waits for inbox-plan and is left out; suggest
# shows it as blocked, and so a row with a gate not yet clear (gate_wait), shown as its `gate_wait`;
# an agent-owned row (`owner`: its #owner/ tag, else its sheet) whose gates all cleared is `gated`: committed
# work, which picks takes with no verdict save `failed` or a compliance skip no sign-off lifts (`signed`,
# compliance_held, ar-10537) (a human-owned row is still judged, since only the verdict says the human's row
# is agent work). `owner` also picks the worker and is the verdict key (ar-7683); `lane` is the owner the
# list was read by, where every write goes. When the gates could not be read (GATES_FAILED) it lists no row
# but under suggest. A project off_project names is no candidate: it says why under OFF_SAY (the `candidates`
# command, and a pass's one judge read, so not once per read), and suggest lists its agent rows with that reason.
# Status 1 with no row when the verdicts, the board or the kind registry could not be read, which is never "no open row".
cmd_candidates() { local judged; judged=$(judged_keys) && walk_store open "$judged"; }

# unowned_last, the stalled and row-state reads and starved_run (the row-state and starved records are Rust: rowstate.rs, starved.rs).

# unowned_last -> one line: the newest usable record of UNOWNED_LOG (of its last 20 lines, so a torn last append still
# leaves one), its count, time and age ("stale" past DISPATCH_STARVED_MIN, "age unknown" on an unparsed ts), or that there is
# none. row-state off the lease holder prints it when the hop cannot reach the holder (holder_hop): the passes that write the
# log run on the holder and it syncs to every machine, so a worker with no ssh to the holder still has a count
# (verify-ar-4364 on hp-victus, ar-9268).
unowned_last() { dispatch_store unowned-last --file "$UNOWNED_LOG" --stale "$DISPATCH_STARVED_MIN"; }

# sprint-stalled and requested-stalled -- rc 1 naming each open sprint row, or each old #requested row, that nothing
# holds and no queue item has started (stalled.rs, `store sprint-stalled`, `store requested-stalled`; the Sentinel watches
# of the same names sample them). stalled_read <op> [args] sends the walk's env and stdin, the pass's gates and idle pools.
stalled_read() { load_gates; (walk_env; walk_frame '' | dispatch_store "$@"); }
cmd_sprint_stalled() { stalled_read sprint-stalled; }
cmd_requested_stalled() { stalled_read requested-stalled --ingest "$NOTES_INGEST"; }

# row_state_read <op> [words] -- stalled_read with what the row-state ops read besides (rowstate.rs, their one home: the
# Board contract, its records and the exits). The gates load in this shell first, so a pass reads them once.
row_state_read() {
  load_gates
  (export DISPATCH_PLAN_RULES DISPATCH_HUMAN_RULES DISPATCH_GATES \
    BOARD_GATED_RE TRIAGE_ROUTES ROW_STATE ROW_STATE_PREV ROW_STATE_FAIL UNOWNED_LOG
  stalled_read "$@")
}

# row-state --dry-run [--json] -- each open agent row with its Board contract state and the owner that moves it. rc 1
# above 0, 2 with an `unreadable:` line when a read fails.
cmd_row_state() { row_state_read row-state -- "$@"; }

# row_state_write [--no-record] -- the pass's row-state record in $ROW_STATE, the skipped events of its changes and,
# without --no-record, its KPI line. rc 1 when it is unreadable or not written, said and counted in $ROW_STATE_FAIL.
row_state_write() { row_state_read row-state-write -- "$@"; }

# routed_record -- the KPI line of a pass that routed (exits_pass), read after route_rows.
routed_record() { row_state_read routed-record; }

# starved -- `fleet-dispatch starved`: rc 1 and the lines naming what is starved, led on a trip by a `reason:` line the Sentinel
# watch queue-starved puts in its page; every run rewrites STARVED_REC (the hub's starve line). The whole probe is Rust (starved.rs,
# `store starved`): it reads the row-state records, the unowned log, the fill and trainee records, the item holds (ITEM_SKIPS), the pass record and the
# board itself. This function gathers only what is still bash: the runnable queue and its rc, the hold, the gate text, the
# account room, the live counts, the run units free at the last pass's end, the last run start, and the pass's gates on stdin.
starved_run() {
  load_gates
  local queue qrc=0 room=0 why ACCT_ROWS='' ACCT_DIR ACCT_WHY ACCT_PAST_PACE
  queue=$(runnable) || qrc=$?
  ACCT_ROWS=$(claude-acct room --json 2>/dev/null)
  acct_room || room=$?
  why=$(gate)
  local held=0 promote=0
  ! stage_held dispatch >/dev/null || held=1
  ! stage_held promote >/dev/null || promote=1
  (walk_env; export ROW_STATE ROW_STATE_PREV ROW_STATE_FAIL UNOWNED_LOG FILL_HELD_REC TRAINEE_DRY STARVED_REC ITEM_SKIPS
    walk_frame '' | dispatch_store starved --min "$DISPATCH_STARVED_MIN" --fresh-h "$DISPATCH_ASK_FRESH_H" \
      --queue-file <(printf '%s' "$queue") --queue-rc "$qrc" --gate "$why" --room "$room" \
      --live-counts "$(live_counts)" --free "$(kept_read "$HEADROOM" "$DISPATCH_KEPT_MIN" '([.slots_free, 0] | max) + .workers_free')" --started "$(record_read | dispatch_store last-run-start)" --promote-held "$promote" --held "$held" \
      --store-root "$(store_root)" --queue-dir "${AGENT_QUEUE_DIR:-$(store_dir queue 2>/dev/null)}")
}

# Rust or bash: Rust, `src/dispatch/` | carried by: ar-8099 (P25) | system: dispatch
