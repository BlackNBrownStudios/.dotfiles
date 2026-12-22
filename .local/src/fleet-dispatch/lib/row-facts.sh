# shellcheck shell=bash
# fleet-dispatch lib/row-facts.sh: Reads the facts of each board row (stage, kind, tier, worker, size, sprint, priority, gates, signatures, scope and holds) and emits the eligible rows (candidates).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# A row's rank is priority.sh's prio_text_rank_set (PRIO): a bare row is the row grammar's default, as the queue gets it.

# row_fact <field> <text> [cleanup] -- one pure fact of one row (walk.rs has the fields); it fails, naming the row, when the store does,
# so no caller reads a failed call as an empty tier, signature or priority. A walk reads its rows' facts in the store (candidates.rs).
row_fact() { local r; r=$(printf '%s' "-$ROW_US$2$ROW_US$ROW_US$ROW_US${3:-1}$ROW_US$ROW_RS" | dispatch_store walk-facts --lane agent) || { say "the store could not read the facts of this row: ${2:0:120}"; return 1; }; cut -d "$ROW_US" -f "$1" <<<"$r"; }

# row_holds_load <project> [<text>] -- what holds each row text on stdin (one a line), or the one given, from one
# `store row-holds` call (P215): T3_OF by the text's body past `- [ ] ` ("tags US full", t3_skip_into) and
# CLEANUP_OF by "project TAB text" on a DISPATCH_CLEANUP_PROJECTS project (cleanup_row_set). The store parses a
# row's kind (`notes row parse`, one call) when a skip or the cleanup verdict reads it, into ROW_KIND; a kind
# ROW_KIND holds goes in, not parsed again. A call that fails or answers short says so and holds each row a pass:
# T3_OF names the failure. A walk reads its own holds in the store (candidates.rs).
row_holds_load() {
  local text kind tags full cl p=$1 ck='' i recs=''
  local -a texts=() out=() fa=()
  if [ $# -gt 1 ]; then texts=("$2"); else
    while IFS= read -r text; do [ -z "$text" ] || texts+=("$text"); done
  fi
  [ ${#texts[@]} -gt 0 ] || return 0
  [ -z "$p" ] || [[ " $DISPATCH_CLEANUP_PROJECTS " != *" $p "* ]] || { ck=1; fa+=(--kinds "$DISPATCH_KINDS"); }
  for i in "${!texts[@]}"; do recs+="${ROW_KIND[${texts[$i]}]-?}$ROW_US${texts[$i]}$ROW_RS"; done
  # $(...) drops the store's closing newline, which mapfile would read as one more record
  recs=$(printf '%s' "$recs" | dispatch_store row-holds --skip "$DISPATCH_T3_SKIP" \
    --skip-words "${DISPATCH_T3_SKIP_WORDS:-}" --cleanup-not "${DISPATCH_CLEANUP_NOT:-}" "${fa[@]}")
  mapfile -d "$ROW_RS" -t out < <(printf '%s' "$recs")
  [ ${#out[@]} -eq ${#texts[@]} ] || { cl='store row-holds failed'; say "$cl or answered short, so its board's rows wait a pass"
    out=(); for i in "${!texts[@]}"; do out+=("?$ROW_US$cl$ROW_US$cl${ROW_US}1"); done; }
  for i in "${!texts[@]}"; do
    IFS=$ROW_US read -r kind tags full cl <<<"${out[$i]}"
    text=${texts[$i]}
    [ "$kind" = '?' ] || ROW_KIND[$text]=$kind
    T3_OF[${text#- \[ \] }]=$tags$ROW_US$full
    [ -z "$ck" ] || CLEANUP_OF[$p$'\t'$text]=$cl
  done
}

# kind_off <kind> -> why the registry keeps a row of that kind from dispatching, nothing when it may: the kind is
# off. The project's stage is dispatchable's to read, once.
kind_off() {
  [ -n "$1" ] && [ -n "${KIND_ON[$1]+x}" ] || return 0
  [ "${KIND_ON[$1]}" = true ] || echo "kind $1 is off"
}

# cleanup_row <project> <row text> -> 0 when the row cleans up an AI system: its project is in
# DISPATCH_CLEANUP_PROJECTS and its kind is cleanup in kinds.json (its `cleanup`: true, or a pattern
# the body matches too) and the body names no shared infrastructure (DISPATCH_CLEANUP_NOT), else 1.
# RANK_JQ's `cleanup`; the one source is `store row-holds` (CLEANUP_OF, row_holds_load). cleanup_row_set sets CLEANUP.
cleanup_row_set() {
  local k=$1$'\t'$2
  [[ " $DISPATCH_CLEANUP_PROJECTS " != *" $1 "* ]] || [ -n "${CLEANUP_OF[$k]+x}" ] || row_holds_load "$1" "$2"
  CLEANUP=${CLEANUP_OF[$k]:-1}
}

cleanup_row() { cleanup_row_set "$@"; echo "$CLEANUP"; }

# t3_skip_into <var> <row text> [tags] -> <var> (the caller's local): what puts the row on the human-merge
# list, empty when nothing does.
# DISPATCH_T3_SKIP is matched against its kind (`kind/<kind>`) and each of its tags (`#needs/human-merge`) one by
# one, never its words: title words held about 60 rows that named auth, prod, secret or sudo in passing (plan
# show-me-all-347-keen-karp P5). Without `tags`, DISPATCH_T3_SKIP_WORDS (empty is off) still matches the title,
# until ask RZ6TvB is answered. The kind is parsed only when the list names one (row_kind_set may fork).
t3_skip_into() {
  local -n t3_o=$1; local t3_v t3_k=${2#- \[ \] }
  [ -n "${T3_OF[$t3_k]+x}" ] || row_holds_load '' "$2"
  t3_v=${T3_OF[$t3_k]:-}
  if [ "${3:-}" = tags ]; then t3_o=${t3_v%%"$ROW_US"*}; else t3_o=${t3_v#*"$ROW_US"}; fi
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

# load_gates -- GATE_ST, GATE_WHY, GATE_Q and GATE_SAY by board gate tag: its state (clear, pending or dead),
# hold_for's words, its queue form and gate_wait's clause, for every gate an open row carries, from one `store gates`
# (walkload.rs: it reads the holds and `agent-queue gate --json --all`, the one evaluator, which reads rbw and the board
# once). GATES_OUT keeps the answer as it came, the scope holds with it, for a walk (walk_store). A line naming a row (a
# held #hold/ the hold grants that row by its row, epic or plan id) is keyed <tag>@<row id>, which gate_wait reads for
# that row before the tag's own state. Once a pass: each entry point calls it before its subshells, as fleet_hosts, and
# walk_store when none did. A read that failed leaves GATES_FAILED, and then no board row starts: any row could carry
# a gate that is not clear.
load_gates() {
  [ -z "${GATES_LOADED:-}" ] || return 0
  declare -gA GATE_ST=() GATE_WHY=() GATE_Q=() GATE_SAY=()
  local out t s w q say fail=''
  out=$(dispatch_store gates --hold "${DISPATCH_AGENT_HOLD:-$HERE/agent-hold}") || { fail=${out:-store gates failed}; out=''; }
  GATES_LOADED=1 GATES_FAILED=$fail GATES_OUT=$out
  [ -z "$fail" ] || { say "$fail, so no board row starts this pass"; return 0; }
  while IFS=$'\x1f' read -r t s w q say; do
    [ -z "$t" ] || GATE_ST[$t]=$s GATE_WHY[$t]=$w GATE_Q[$t]=$q GATE_SAY[$t]=$say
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

# gates_reread <row hashtag>... -- the pass's gates (load_gates), and read again when the row's fresh line carries a gate
# that read did not see, a return's #at/ (ar-5954: promote dropped it and the item started past the gate). agent-queue
# says which unseen tags are gates (state none for the rest); one is enough to re-read every gate, as the pass made it.
# Returns 1 with GATE_ERR when a gate cannot be read, so the row does not start.
gates_reread() {
  local g gout grc=0
  local -a unseen=()
  load_gates
  GATE_ERR=$GATES_FAILED
  [ -z "$GATE_ERR" ] || return 1
  for g in "$@"; do [[ "$g" == desk/?* || -n "${GATE_ST[$g]+x}" ]] || unseen+=("$g"); done
  [ "${#unseen[@]}" -gt 0 ] || return 0
  gout=$(agent-queue gate --json "${unseen[@]}" 2>/dev/null) || grc=$?
  { [ "$grc" = 0 ] || [ "$grc" = 3 ]; } || { GATE_ERR="agent-queue gate exit $grc on ${unseen[*]}"; return 1; }
  jq -e 'select(.state != "none")' <<<"$gout" >/dev/null || return 0
  GATES_LOADED=''; load_gates
  GATE_ERR=$GATES_FAILED
  [ -z "$GATE_ERR" ]
}

# load_sprints <board json> -- SPRINT_ROW (1, or 2 for a row only its window's uncommitted list names) and
# SPRINT_PROJECT (a project with an open or uncommitted sprint row) from one `store sprint-rows`.
load_sprints() {
  local k p i v
  [ -n "$1" ] || return 0   # an empty read (exit 0, no output) is a failed one: sync_sprint_tags must not strip on it
  SPRINT_ROW=() SPRINT_PROJECT=() SPRINT_LOADED=1
  while IFS=$'\t' read -r k p i v; do
    if [ "$k" = row ]; then SPRINT_ROW["$p"$'\t'"$i"]=$v; else SPRINT_PROJECT["$p"]=1; fi
  done < <(dispatch_store sprint-rows <<<"$1")
}

# promote_feed -> `notes board --json --waiting`, the copy a promote reads kept DISPATCH_FEED_TTL seconds. One promote
# read the whole board three times (parent_gate, sprint_rows_ready, the brief), and a loop of hand promotes
# (one per row) each read it again: 237 items added in an hour while `notes board --json` held a core at 100%
# (2026-12-01, ar-7228). The facts a promote takes from the feed, a row's brief and `since`, its parent count
# and the sprints, do not move in seconds; a row started meanwhile is refused by the claim, not by this read.
# A failed read returns 1 and caches nothing. `waiting` is the rows in `## Waiting`, which a promote by id can take (start_line).
promote_feed() {
  local f=$DISPATCH_FEED_CACHE ttl=$DISPATCH_FEED_TTL out age
  # A file dated in the future (a clock stepped back) is no fresh copy.
  [ "$ttl" -le 0 ] || [ ! -s "$f" ] || { age=$(( $(date +%s) - $(stat -c %Y "$f" 2>/dev/null || echo 0) )); [ "$age" -lt 0 ] || [ "$age" -ge "$ttl" ]; } || { cat "$f"; return 0; }
  out=$(notes board --json --waiting 2>/dev/null) || return 1
  if [ "$ttl" -gt 0 ]; then
    mkdir -p "${f%/*}" 2>/dev/null
    # The feed holds every project's rows: the owner alone reads it.
    { (umask 077; printf '%s' "$out" > "$f.$$") && mv -f "$f.$$" "$f"; } 2>/dev/null || rm -f "$f.$$"
  fi
  printf '%s' "$out"
}

# feed_row <project> <id> <jq filter> -- the filter's raw output on that row of the promote_feed on stdin, on Tasks or in Waiting.
feed_row() { jq -r --arg p "$1" --arg k "$2" "first((.rows + .waiting)[]? | select(.project == \$p and .id == \$k)) | $3"; }

# sprint_rows_ready -- load_sprints on first use; a board read that fails loads nothing, so the next use reads again.
sprint_rows_ready() {
  local b
  [ -z "$SPRINT_LOADED" ] || return 0
  b=$(promote_feed) && load_sprints "$b"
  return 0
}

# row_sprint <project> <id> -> 0 when an open sprint holds the row (SPRINT_ROW), else 1: a candidate's
# `sprint`, which RANK_JQ ranks right after a `#requested` row, as `cleanup` ranks a cleanup row, and promote tags the item with.
row_sprint() { if [ -n "${SPRINT_ROW["$1"$'\t'"$2"]:-}" ]; then echo 0; else echo 1; fi; }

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

# asker_map -- ASKER_MAP, read once a process: {<row id>: "human" | "agent"} for each row notes' ingest
# record ($NOTES_INGEST) holds. human: an event in the human's words, a `want` of focus, voice, request or
# meeting (their own surfaces, whoever relays them), `--want human` added outside any agent session by
# no named tool (a terminal, the human's Start; fleet-dispatch writes sessionless rows too), or
# #requested written by the human's own hand. agent: the row was added or
# filed and none of those: a session's or queue item's `--want human` (its follow-up: wind-down files
# leftovers that way), one filed from the outbox, or the machine channels notes names (outbox, ask). A row
# the record does not reach is in neither, so its #requested keeps its word. Unreadable, the map is empty.
# Call it in the pass's own shell, not a $( ): a subshell's read is lost.
asker_map() {
  [ -z "${ASKER_MAP:-}" ] || return 0
  ASKER_MAP='{}'
  [ -r "$NOTES_INGEST" ] || return 0
  # shellcheck disable=SC2016
  ASKER_MAP=$({ grep -E '"action":"(added|filed)"|"want":"|"by":"human"' "$NOTES_INGEST" || true; } | jq -sc '
    def human_words: (.want // "") as $w | ((.session_id // "") == "" and ((.by // "") | IN("", "human"))) as $hand
      | ($w | IN("focus", "voice", "request", "meeting")) or ($w == "human" and (.action | IN("added", "dup")) and $hand)
        or ((.by // "") == "human" and $hand and ((.text // .row // .why // "") | test("#requested")));
    [.[] | select((.id // "") != "")] | group_by(.id)
    | map({key: .[0].id, value: (if any(.[]; human_words) then "human"
        elif any(.[]; .action | IN("added", "filed")) then "agent" else empty end)}) | from_entries' 2>/dev/null) ||
    ASKER_MAP='{}'
  [ -n "$ASKER_MAP" ] || ASKER_MAP='{}'
}

# row_asker <row id> -> human or agent, whose words the row's #requested is (asker_map), or nothing
# when the record does not reach the row.
row_asker() { asker_map; jq -r --arg k "$1" '.[$k] // empty' <<<"$ASKER_MAP"; }

# row_lane <profile> <project> <lane> <key> -> the lane the row is on: the one given, else the other
# board's, said on stderr; exit 1 when it is on neither. A hand start typed without --agent found
# nothing and was told its open agent row was "no longer open" (2026-11-19).
row_lane() {
  local other=agent
  [ "$3" = human ] || other=human
  if [ -n "$(start_line "$1" "$2" "$3" "$4")" ]; then echo "$3"
  elif [ -n "$(start_line "$1" "$2" "$other" "$4")" ]; then say "start: $4 is on the $other board, so it starts from there"; echo "$other"
  else return 1
  fi
}

# row_priority <raw line> [project] -> the queue priority the row asks for: a bare row is normal, the
# row grammar's default, and a cleanup row is high whatever its #low (walk.rs priority).
row_priority() { local c=1; [ -z "${2:-}" ] || { cleanup_row_set "$2" "$1"; c=$CLEANUP; }; row_fact 12 "$1" "$c"; }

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
  (walk_env; printf '%s\x1d%s\x1d%s' "${GATES_OUT:-}" "$2" "${POOL_IDLE:-}" |
    dispatch_store walk --mode "$1" ${3:+--judging "$3"})
}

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

# unlisted_projects <project>... -> `<project>\t<why>` for each named project whose agent rows cmd_candidates leaves
# out by the project's own gates, in its order: no lab project of DISPATCH_PROFILES, no lab stage, no repo mapped, no
# checkout here, or a draft, which lists only its stage rollup rows and the rows under them. A project
# listed in full prints nothing, so a row it still leaves out (a hold, a plan) is no project's question. row_state
# reads it: each such row goes on its project's one decision-sheet line (route_rows, plan mighty-dawn P14).
unlisted_projects() {
  local prof name sheet _v stage draft repo w list
  local -A why=()
  # A project read failed is no unlisted project: rc 1, so row-state reads unreadable, never a sheet line for each.
  [ -n "$LAB_STAGES" ] || { say "unlisted_projects: no lab stages (notes projects --stages)" >&2; return 1; }
  for name in "$@"; do why[$name]="it is no lab project of profile $DISPATCH_PROFILES (notes projects)"; done
  for prof in $DISPATCH_PROFILES; do
    list=$(notes --profile "$prof" projects 2>/dev/null) || { say "unlisted_projects: notes --profile $prof projects failed" >&2; return 1; }
    while IFS=$'\t' read -r name sheet _v _; do
      [ -n "$name" ] && [ -n "${why[$name]:-}" ] || continue
      # A stage read that failed is no "no lab stage": rc 1 as above, or a healthy project's rows would join the sheet.
      stage=$(stage_of "$sheet") || { say "unlisted_projects: the lab stage of $name could not be read" >&2; return 1; }
      repo=$(project_repo_path "$name")
      if ! draft=$(stage_scope "$stage"); then w="it has no lab stage (${LAB_STAGES// /, })"
      elif [ -z "$repo" ]; then w="its project map names no repo"
      elif [ ! -d "$repo" ]; then w="no checkout of $repo on ${HOSTNAME%%.*}"
      elif [ -n "$draft" ]; then w="it is a draft (stage $stage): only its stage rollup rows and the rows under them dispatch"
      else w=''; fi
      why[$name]=$w
    done <<<"$list"
  done
  for name in "$@"; do [ -z "${why[$name]}" ] || printf '%s\t%s\n' "$name" "${why[$name]}"; done
}
