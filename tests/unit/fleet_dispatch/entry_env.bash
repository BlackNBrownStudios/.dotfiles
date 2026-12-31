# shellcheck shell=bash
# Sourced by common.bash: the deleted bash entry's env and its wrappers over the fleet-dispatch binary (P239d).
# The verbs and reads that are native (fleet src/dispatch: stats.rs, covered.rs, locks.rs, routerows.rs, judging.rs, entry.rs), by the name a case calls:
# each runs the binary, so a stub it should meet is one on PATH and a setting it should read is exported (the map as DISPATCH_HARNESSES).
dispatch_stats() { "$REPO_ROOT/.local/bin/fleet-dispatch" stats "$@"; }
cmd_promote() { "$REPO_ROOT/.local/bin/fleet-dispatch" promote "$@"; }
cmd_covered() { "$REPO_ROOT/.local/bin/fleet-dispatch" covered; }
cmd_route() { "$REPO_ROOT/.local/bin/fleet-dispatch" route "$@"; }
cmd_reap() { "$REPO_ROOT/.local/bin/fleet-dispatch" reap "$@"; }
cmd_pull_after() { "$REPO_ROOT/.local/bin/fleet-dispatch" pull-after "$@"; }
# latest_verdicts -> the verdict in force on each row, a JSON line each (records.rs, the `verdicts` read).
latest_verdicts() { "$REPO_ROOT/.local/bin/fleet-dispatch" verdicts; }
# fd_entry_env -- what the bash entry gave a case before P239c deleted it, whose one home is now the binary's head
# (fleet src/dispatch/entry.rs head, sys.rs): the conf's tuning and the compiled constants as shell values, the
# files the Rust reads by the paths it resolves them to, and the row separators. The store wrappers export the
# tuning for their op, as walk_env did; a verb the binary runs reads it through its own head.
fd_entry_env() {
  local k v st=${FLEET_DISPATCH_STATE:-$HOME/.local/state/agentctl/dispatch}
  while IFS=$'\t' read -r k v; do [ -z "$k" ] || [ -n "${!k+x}" ] || printf -v "$k" '%s' "$v"; done \
    < <("$REPO_ROOT/.local/bin/fleet-dispatch" store constants)
  while IFS='=' read -r k v; do
    [[ $k =~ ^[A-Z_][A-Z0-9_]*$ ]] && [ -z "${!k+x}" ] || continue
    v=${v#\"}; printf -v "$k" '%s' "${v%\"}"
  done < "$DISPATCH_CONF"
  : "${DISPATCH_HUMAN_RULES:=needs-person money prod-write compliance personal design}"
  UNATTENDED_TIER_CEILING=2 ROW_US=$'\x1f' ROW_RS=$'\x1e'
  DIR=$FLEET_DISPATCH_DIR
  VERDICTS=$DIR/verdicts.jsonl UNOWNED_LOG=$DIR/unowned.jsonl HEADROOM=$DIR/headroom.json
  PASS_STEPS_LOG=$DIR/pass-steps.jsonl AFTER_PENDING=$DIR/after-pending
  CANDIDATES=$st/candidates.jsonl ROW_STATE=$st/row-state.json ROW_STATE_PREV=$st/row-state.prev.json
  ROW_STATE_FAIL=$st/row-state.fail.json STARVED_REC=$st/starved.json FILL_HELD_REC=$st/fill-held
  ITEM_SKIPS=$st/item-skips.tsv PASS_HELD=$st/pass-held.tsv HOSTS_SNAP=$st/hosts.json TRAINEE_DRY=$st/trainee-dry
  PROVIDER_ENDS=$st/provider-ends.tsv
  NOTES_INGEST=${DISPATCH_NOTES_INGEST:-$HOME/.local/state/notes/ingest.jsonl}
  LANE_RUNS=${DISPATCH_LANE_RUNS:-$(store_dir model-lane)/runs.jsonl}
  HARNESSES=${DISPATCH_HARNESSES:-$HOME/.config/agentctl/harnesses.json}
  CODEX_SESSIONS=${DISPATCH_CODEX_SESSIONS:-$HOME/.codex/sessions}
  MATRIX=${BENCH_MATRIX:-$HOME/.config/fleet-bench/matrix.json}
  PLAN_LEDGER=${PLAN_LEDGER:-$(store_dir plans)/approved.jsonl}
}

# The store door (fleet src/dispatch/cli.rs): one op per call. The conf's tuning goes in its environment (walk_env), as
# the head exports it for a verb.
dispatch_store() { (walk_env; exec "$REPO_ROOT/.local/bin/fleet-dispatch" store "$@"); }
walk_env() {
  export SUGGEST OFF_SAY GATES_FAILED VERDICTS DISPATCH_T3_OBSERVER UNATTENDED_TIER_CEILING DISPATCH_WORKERS \
    DISPATCH_KINDS LAB_STAGES DISPATCH_PROFILES DISPATCH_OFF_PROJECTS DISPATCH_CLEANUP_PROJECTS DISPATCH_T3_SKIP \
    DISPATCH_CLEANUP_NOT DISPATCH_POLICY DISPATCH_PROJECT_MAP DISPATCH_CONF DISPATCH_FIX_TRIES DISPATCH_PLAN_RULES \
    DISPATCH_HUMAN_RULES
  export DISPATCH_TODAY="${DISPATCH_TODAY:-$(date +%F)}"
}
# route_store <op> [args] -- an op that reads the harness map, the run types and the trainee block besides (routing.rs, place.rs).
route_store() {
  (export PROJECT_MAP_FILE="$DISPATCH_PROJECT_MAP" TRAINEE_CONF DISPATCH_HARNESSES="$HARNESSES" DISPATCH_LANE_RUNS="$LANE_RUNS" \
     DISPATCH_CODEX_SESSIONS="$CODEX_SESSIONS" BENCH_MATRIX="$MATRIX" SCRATCH FLEET_HOST
   dispatch_store "$@")
}
# trainee_load -- the trainee block of lanes.yaml (`model-lane trainee`) in TRAINEE_CONF, {} when none reads.
trainee_load() {
  [ -z "${TRAINEE_CONF:-}" ] || return 0
  TRAINEE_CONF=$(model-lane trainee 2>/dev/null) && jq -e 'type == "object"' <<<"$TRAINEE_CONF" >/dev/null 2>&1 || TRAINEE_CONF='{}'
}
# end_store <op> [args] -- an op that reads runs' ends, given the record paths item_end reads (sys.rs EndPaths).
end_store() {
  dispatch_store "$@" --harnesses "$HARNESSES" --run-types "${DISPATCH_RUN_TYPES:-$REPO_ROOT/.config/fleet-dispatch/run-types.json}" \
    --claude-projects "${DISPATCH_CLAUDE_PROJECTS:-$HOME/.claude*/projects}" --codex-sessions "$CODEX_SESSIONS" \
    --codex-jq "${DISPATCH_CODEX_ROLLOUT_JQ:-$HOME/.local/lib/codex-rollout.jq}" \
    --oc-db "${DISPATCH_OPENCODE_DB:-$HOME/.local/share/opencode/opencode.db}" \
    --oc-jq "${DISPATCH_OPENCODE_SESSION_JQ:-$HOME/.local/lib/opencode-session.jq}" \
    --agy-runs "${DISPATCH_AGY_RUNS:-$(store_dir agy)/runs}" --agy-jq "${DISPATCH_AGY_RESULT_JQ:-$HOME/.local/lib/agy-result.jq}" \
    --me "${FLEET_HOST:-}"
}
item_end() { end_store item-end <<<"$1"; }
# row_sig <row text> -> a verdict's cache key: the sig of the text the judge rules on (walk.rs sig_text, field 8 of walk-facts).
row_sig() {
  local r
  r=$(printf '%s' "-$ROW_US$1$ROW_US${ROW_US}1$ROW_US$ROW_RS" | dispatch_store walk-facts --lane agent) || return 1
  cut -d "$ROW_US" -f 8 <<<"$r"
}
# The read verbs the bash main ran, native since P239c (boardreads.rs), by the names a case calls.
cmd_candidates() { "$REPO_ROOT/.local/bin/fleet-dispatch" candidates "$@"; }
cmd_suggest() { "$REPO_ROOT/.local/bin/fleet-dispatch" suggest "$@"; }
cmd_sprint_stalled() { "$REPO_ROOT/.local/bin/fleet-dispatch" sprint-stalled; }
cmd_requested_stalled() { "$REPO_ROOT/.local/bin/fleet-dispatch" requested-stalled; }
cmd_row_state() { "$REPO_ROOT/.local/bin/fleet-dispatch" row-state "$@"; }
cmd_fill() { "$REPO_ROOT/.local/bin/fleet-dispatch" fill "$@"; }
# A dry pass hands its start --dry, as the deleted core.sh start_session did (startargs.rs reads it).
start_session() { [ "${DRY:-0}" != 1 ] || set -- --dry "$@"; "$REPO_ROOT/.local/bin/fleet-dispatch" start "$@"; }
starved_run() { "$REPO_ROOT/.local/bin/fleet-dispatch" starved; }
judged_keys() { dispatch_store judged-keys; }
# load_gates -- GATES_OUT and GATE_ST/GATE_WHY once a test, as the deleted entry's load_gates set them (store gates, walkload.rs).
load_gates() {
  [ -z "${GATES_LOADED:-}" ] || return 0
  declare -gA GATE_ST=() GATE_WHY=()
  local out t s w
  out=$(dispatch_store gates --hold "${DISPATCH_AGENT_HOLD:-$REPO_ROOT/.local/bin/agent-hold}") || { GATES_FAILED=${out:-store gates failed}; out=''; echo "fleet-dispatch: $GATES_FAILED, so no board row starts this pass" >&2; }
  GATES_LOADED=1 GATES_OUT=$out
  while IFS=$'\x1f' read -r t s w _; do [ -z "$t" ] || GATE_ST[$t]=$s GATE_WHY[$t]=$w; done <<<"${out#*"$ROW_RS"}"
}
# The deleted entry's one-op reads a case still calls, each its store op over this shell's settings.
units_on() { dispatch_store units-on --host "$1"; }
workers() { dispatch_store workers --file "$DISPATCH_WORKERS" --ceiling "$UNATTENDED_TIER_CEILING" "$@"; }
item_tier() { dispatch_store item-tier --cleanup "$DISPATCH_CLEANUP_PROJECTS" <<<"$1"; }
record_read() { dispatch_store chain-record --scratch "${SCRATCH:-}" --ingest "$NOTES_INGEST"; }
pass_order() { [ -z "$1" ] || dispatch_store pass-order --now "$(date +%s)" --fresh-h "$DISPATCH_ASK_FRESH_H" <<<"$1"; }
item_state() { if [ $# -ge 2 ]; then jq -r '.state // empty' <<<"$2"; else agent-queue show "$1" --json | jq -r '.state // empty'; fi; }
note_head() { local n; n=$(jq -r '.note // ""' <<<"$1"); printf '%s\n' "${n%%; was: *}"; }
dispatch_event() { (SPLIT_BIN=$REPO_ROOT/.local/bin; . "$REPO_ROOT/.local/lib/chain-event.sh"; chain_event dispatch "$@" --by fleet-dispatch); }
# The pass's store ops a case drives one at a time, each over the frame the deleted entry built for it: the gates, a
# middle field, the idle pools (walk.rs, rowstate.rs, approved.rs, fill.rs, promote.rs read it).
load_pool_idle() { [ -n "${POOL_IDLE_LOADED:-}" ] || { POOL_IDLE_LOADED=1; POOL_IDLE=$(PROM_TIMEOUT=5 dispatch_store idle-repos "$DISPATCH_CLASSES") || POOL_IDLE=''; }; }
runnable() { dispatch_store pass-queue --want kept ${1:+--sizes 1} --scratch "${SCRATCH:-}" --snap "${ACTIVE_SNAP+1}" <<<"${ACTIVE_SNAP-}"; }
next_items() { runnable "$@"; }
queued_items() { next_items --sizes; }
walk_store() { load_gates; (walk_env; printf '%s\x1d%s\x1d%s' "${GATES_OUT:-}" "$2" "${POOL_IDLE:-}" | dispatch_store walk --mode "$1" ${3:+--judging "$3"}); }
row_state_read() {
  load_gates
  (export DISPATCH_PLAN_RULES DISPATCH_HUMAN_RULES DISPATCH_GATES TRIAGE_ROUTES ROW_STATE ROW_STATE_PREV ROW_STATE_FAIL UNOWNED_LOG; walk_env
   printf '%s\x1d\x1d' "${GATES_OUT:-}" | dispatch_store "$@")
}
row_state_write() { row_state_read row-state-write -- "$@"; }
routed_record() { row_state_read routed-record; }
picks_store() { load_gates; (walk_env; export TRIAGE_ROUTES; printf '%s\x1d\x1d%s\x1d%s' "${GATES_OUT:-}" "${POOL_IDLE:-}" "${2:-}" | dispatch_store "$1"); }
take_approved_rows() { picks_store take-approved; }
# fill_op <op> [flags] -- fill.rs's op, its state file read back into FILLED, FILL_HELD, FLOOR_SHORT, FILL_DRAINED,
# FRESH_BOARD, JUDGE_RC and JUDGE_WHY as the next op of the pass reads them.
fill_op() {
  local op=$1 st rc ran filled held short drained jrc why fresh moved; shift
  load_gates; load_pool_idle
  st=$(mktemp "$SANDBOX/fill.XXXXXX")
  (walk_env; export TRIAGE_ROUTES; [ -z "${ACTIVE_SNAP+x}" ] || export ACTIVE_SNAP
   printf '%s\x1d\x1d%s\x1d' "${GATES_OUT:-}" "${POOL_IDLE:-}" | dispatch_store "$op" --state "$st" --dry "${DRY:-0}" \
     --fresh "${FRESH_BOARD:-}" --judge-rc "${JUDGE_RC:-}" ${JUDGE_NOWAIT:+--nowait 1} --pull-secs "$WORKER_PULL_SECS" --wake-file "${DISPATCH_PROMOTE_WAKE:-${XDG_STATE_HOME:-$HOME/.local/state}/notes/board.changed}" \
     --rounds "${DISPATCH_PROMOTE_ROUNDS:-3}" --scratch "${SCRATCH:-}" "$@"); rc=$?
  IFS=$'\x1f' read -r ran filled held short drained jrc why fresh moved <"$st" || :
  rm -f "$st"
  if [ "$ran" = 1 ]; then FILLED=$filled FILL_HELD=$held FLOOR_SHORT=$short FILL_DRAINED=$drained; fi
  [ -z "$fresh" ] || FRESH_BOARD=$fresh
  [ -z "$jrc" ] || JUDGE_RC=$jrc
  [ -z "$why" ] || JUDGE_WHY=$why
  return "$rc"
}
fill_day() { fill_op fill-day; }
promote_ready() { fill_op promote-ready --drained "${FILL_DRAINED:-}" --started "${STARTED:-}"; }
# promote <row json> <tags> [task] [repeat] [mode] -- promote.rs's promote-row; PROMOTED and EPIC_TOOK from its first line.
promote() {
  local out
  out=$(walk_env; dispatch_store promote-row --tags "$2" ${3:+--task "$3"} ${4:+--repeat 1} ${5:+--mode "$5"} \
    ${START_NOW:+--now 1} ${PROMOTE_RESTART:+--restart 1} ${PROMOTE_HAND:+--hand 1} ${PROMOTE_TYPE:+--type "$PROMOTE_TYPE"} \
    ${GATE_CLEAR:+--clear "$GATE_CLEAR"} <<<"${GATES_LOADED:+${GATES_OUT:+$GATES_OUT$'\x1d'}}$1") || return
  IFS=$ROW_US read -r PROMOTED EPIC_TOOK <<<"${out%%$'\n'*}"
  [[ $out != *$'\n'* ]] || printf '%s\n' "${out#*$'\n'}"
}
# live_held <dispatch|other> -> live.rs's held runs over the active items' sessions, as a pass reads them (kickpace.rs live_held).
live_held() {
  dispatch_store active-items --scratch "${SCRATCH:-}" </dev/null | dispatch_store item-sessions --me "${FLEET_HOST:-}" 2>/dev/null |
    dispatch_store live-held --runner "$1" --parked "${PARKED_DIR:-${CLAUDE_ACCT_PARKED_DIR:-$(store_dir parked)}}" --profiles ok \
      --run-types "${DISPATCH_RUN_TYPES:-$REPO_ROOT/.config/fleet-dispatch/run-types.json}" --harnesses "$HARNESSES" --file "$FLEET_STATE_FILE" --since 0 --snap ''
  return 0
}
live_runs() { live_held dispatch; }
candidates_write() { cmd_suggest --write "$CANDIDATES"; }
# gate -- the pass's gate as headroom reads it (headroom.rs gate): its why, or nothing when a pass may start.
gate() {
  local doc; doc=$("$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json) || return
  jq -r 'if .could_start == 0 and .held_kind != null then .held // empty else empty end' <<<"$doc"
}
# runnable_held -- the runnable rule's other half: the items it holds, each with why (pass-queue --want held).
runnable_held() { dispatch_store pass-queue --want held --scratch "${SCRATCH:-}" --snap "${ACTIVE_SNAP+1}" <<<"${ACTIVE_SNAP-}"; }
# lease_why <item json> [host] -- why only the lease holder may run the item, or nothing (lease.rs lease-why).
lease_why() { route_store lease-why --host "${2:-}" <<<"$1"; }
# k3s_prom -- the cluster read (shepherd/infra.rs infra_now, through CC_PROM_URL) answers as Prometheus would:
# k3s nodes at $NOTES_FIXTURE/k3s_nodes (0 green, set by k3s_nodes), and the gateway's /health/readiness
# answers $NOTES_FIXTURE/gateway (gateway_up), or no answer (curl exit 7) without one, each readiness call
# logged to calls.log. A test that restubs curl keeps the k3s answer by calling k3s_answer from its case.
k3s_prom() {
  export CC_PROM_URL=http://prom.test
  k3s_nodes 0
  stub curl 'case "$*" in
  *component_status*) '"$(k3s_answer)"' ;;
  *readiness*) echo "curl $*" >> "$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/gateway" 2>/dev/null || exit 7 ;;
  *) exit 7 ;;
esac'
}
# k3s_answer -> the sh line a curl stub answers the k3s component query with.
k3s_answer() { printf '%s' 'echo "{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{\"component\":\"nodes\"},\"value\":[0,\"$(cat "$NOTES_FIXTURE/k3s_nodes")\"]}]}}"'; }
# k3s_nodes <n> -- the k3s nodes component reads n (1 and up is red: infra: k3s nodes red).
k3s_nodes() { printf '%s\n' "$1" > "$NOTES_FIXTURE/k3s_nodes"; }
