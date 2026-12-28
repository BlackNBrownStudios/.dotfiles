# shellcheck shell=bash
# fleet-dispatch lib/row-facts.sh: Reads the facts of each board row (stage, kind, tier, worker, size, sprint, priority, gates, signatures, scope and holds) and emits the eligible rows (candidates).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# A row's rank is priority.sh's prio_text_rank_set (PRIO): a bare row is the row grammar's default, as the queue gets it.

# row_fact <field> <text> [cleanup] -- one pure fact of one row (walk.rs has the fields); it fails, naming the row, when the store does,
# so no caller reads a failed call as an empty tier or signature. A walk reads its rows' facts in the store (candidates.rs).
row_fact() { local r; r=$(printf '%s' "-$ROW_US$2$ROW_US$ROW_US$ROW_US${3:-1}$ROW_US$ROW_RS" | dispatch_store walk-facts --lane agent) || { say "the store could not read the facts of this row: ${2:0:120}"; return 1; }; cut -d "$ROW_US" -f "$1" <<<"$r"; }

# cleanup_row <project> <row text> -> 0 when the row cleans up an AI system: its project is in
# DISPATCH_CLEANUP_PROJECTS and its kind is cleanup in kinds.json (its `cleanup`: true, or a pattern
# the body matches too) and the body names no shared infrastructure (DISPATCH_CLEANUP_NOT), else 1
# (`store row-holds`, whose last field it is). A read that fails says so and is no cleanup row.
cleanup_row() {
  local out
  [[ " $DISPATCH_CLEANUP_PROJECTS " == *" $1 "* ]] || { echo 1; return; }
  out=$(printf '%s' "?$ROW_US$2$ROW_RS" | dispatch_store row-holds --cleanup-not "${DISPATCH_CLEANUP_NOT:-}" --kinds "$DISPATCH_KINDS") &&
    [ -n "$out" ] || { say "store row-holds failed, so a row of $1 is read as no cleanup"; echo 1; return; }
  out=${out%"$ROW_RS"}; echo "${out##*"$ROW_US"}"
}

# row_sig <row text> -> a verdict's cache key: the sig of the text the judge rules on (walk.rs sig_text).
row_sig() { row_fact 9 "$1"; }

# policy_sig -> changes whenever the policy does: it dates a verdict, it does not void one (the policy-sig store op, reads.rs).
# Unreadable (a stale binary prints nothing) it fails, and the judge refuses (judge, verdicts.sh), so no verdict is written with an empty sig.
policy_sig() {
  local s; s=$(dispatch_store policy-sig --policy "$DISPATCH_POLICY" --doc "$DISPATCH_CAPABILITIES_DOC") && [ -n "$s" ] ||
    { warn "policy_sig: fleet-dispatch store policy-sig printed nothing (a stale fleet binary?)"; return 1; }
  echo "$s"
}
# skip_cut -> the epoch seconds a cached `skip` verdict's `at` must be at or after to stay in force
# (IN_FORCE_JQ reads `at` with its offset), or nothing when DISPATCH_SKIP_TTL_HOURS is 0 and a skip
# holds until its row, the policy or a failure changes.
skip_cut() { [ "$DISPATCH_SKIP_TTL_HOURS" = 0 ] || echo $(( $(date +%s) - DISPATCH_SKIP_TTL_HOURS * 3600 )); }

# policy_rules -> the policy's rule ids as a JSON array, for ROW_JQ's usable
policy_rules() { judge_rules "$DISPATCH_POLICY" | jq -Rsc 'split("\n") | map(select(length > 0))'; }

# load_gates -- GATE_ST, GATE_WHY and GATE_SAY by board gate tag: its state (clear, pending or dead),
# hold_for's words and gate_wait's clause, for every gate an open row carries, from one `store gates`
# (walkload.rs: it reads the holds and `agent-queue gate --json --all`, the one evaluator, which reads rbw and the board
# once). GATES_OUT keeps the answer as it came, the scope holds with it, for a walk (walk_store). A line naming a row (a
# held #hold/ the hold grants that row by its row, epic or plan id) is keyed <tag>@<row id>, which gate_wait reads for
# that row before the tag's own state. Once a pass: each entry point calls it before its subshells, as fleet_hosts, and
# walk_store when none did. A read that failed leaves GATES_FAILED, and then no board row starts: any row could carry
# a gate that is not clear.
load_gates() {
  [ -z "${GATES_LOADED:-}" ] || return 0
  declare -gA GATE_ST=() GATE_WHY=() GATE_SAY=()
  local out t s w say fail=''
  out=$(dispatch_store gates --hold "${DISPATCH_AGENT_HOLD:-$HERE/agent-hold}") || { fail=${out:-store gates failed}; out=''; }
  GATES_LOADED=1 GATES_FAILED=$fail GATES_OUT=$out
  [ -z "$fail" ] || { say "$fail, so no board row starts this pass"; return 0; }
  while IFS=$'\x1f' read -r t s w _ say; do
    [ -z "$t" ] || GATE_ST[$t]=$s GATE_WHY[$t]=$w GATE_SAY[$t]=$say
  done <<<"${out#*"$ROW_RS"}"
}

# gate_wait <gate tags> [<row id>] -> why the row may not start yet, one clause a gate that is not clear
# (GATE_SAY, worded by fleet queue/gate.rs wait_clause; a tag no line read waits on itself); nothing when
# all are. A gate with a line for <row id> (load_gates: a grant) is read by that line.
gate_wait() {
  local g k out=''
  for g in $1; do
    k=$g
    [ -z "${2-}" ] || [ -z "${GATE_ST[$g@$2]+x}" ] || k="$g@$2"
    [ "${GATE_ST[$k]:-}" = clear ] || out+="${out:+; }${GATE_SAY[$k]:-waits on $g}"
  done
  printf '%s' "$out"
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

# load_focus -- FOCUS_PROJECTS: the projects the human put on `#prio/focus` (`notes projects --prio <p> --set focus`),
# space-separated, read once per process. Only what stats and headroom report: a focus turns a project's
# release windows into sprints (window::runs_sprints), it ranks nothing, and nothing is held or skipped for it.
load_focus() {
  [ -n "${FOCUS_PROJECTS+x}" ] && return 0
  FOCUS_PROJECTS=$(notes projects --prios 2>/dev/null | dispatch_store focus-projects)
}

# asker_map -- ASKER_MAP, read once a process: {<row id>: "human" | "agent"}, whose words a row's #requested is, from
# notes' ingest record $NOTES_INGEST (`store asker-map`, rowfacts.rs). Unreadable, the map is empty. Call it in the
# pass's own shell, not a $( ): a subshell's read is lost.
asker_map() {
  [ -z "${ASKER_MAP:-}" ] || return 0
  ASKER_MAP=$(dispatch_store asker-map --ingest "$NOTES_INGEST") && [ -n "$ASKER_MAP" ] || ASKER_MAP='{}'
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
    DISPATCH_T3_SKIP DISPATCH_T3_SKIP_WORDS DISPATCH_CLEANUP_NOT DISPATCH_T3_AUTHPR DISPATCH_POLICY \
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

# all_open -- candidates without the judged filter: every open, eligible row
all_open() { VERDICTS=/dev/null cmd_candidates; }
# Rust or bash: Rust, `src/dispatch/` | carried by: ar-8099 (P25) | system: dispatch
