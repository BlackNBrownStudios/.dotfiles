# shellcheck shell=bash
# fleet-sessions lib/state.sh: The state document and everything over it: tick, write_state, json_rows, sessions_prom, the mark, escalate, nudged and label subcommands, and the list, explain, close and worker views, each a `sess_store` call into the fleet crate's src/sessions/views.rs.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# ledger_store <op> [word]... -> `sess_store <op>` over the shepherd ledger and the labels (the fleet crate's
# src/sessions/ledger.rs, where each rule and its why live): the paths the entry holds and the tools and settings
# the ops read, every call alike. mark, escalate, nudged, label, the per-row reads and the tick's sweeps go through it.
ledger_store() {
  local op="$1"; shift
  sess_store "$op" --ledger "$LEDGER" --closed "$CLOSED" --nudges "$NUDGES" --labels "$LABELS" --state "$STATE_FILE" \
    --bench "${FLEET_BENCH:-fleet-bench}" --panel "${AGENT_PANEL:-agent-panel}" --grace-h "${FLEET_LABEL_GRACE_H:-24}" -- "$@"
}

# nudged <sid> <fact> -> exit 0 when this fact was already nudged for this session.
nudged() { ledger_store nudged "$1" "$2"; }

# escalated <sid> <fact> -> exit 0 when this fact is already on the human's list.
escalated() { ledger_store escalated "$1" "$2"; }

# mark <sid> <fact> | --close <sid> | --release <sid>: the claim on a nudge or on the close (the entry, over CLOSED).
mark() {
  case "${1:-}" in
    --close|--release) ledger_store "mark-${1#--}" "${2:-}" ;;
    *) ledger_store mark "$@" ;;
  esac
}

# release_left <rows>: a session that left NEEDS drops its NEEDS escalation, so its next ask pages once,
# and a repo whose main read green this pass ($CACHE's main_<slug>) drops its NIGHTLY entry (ar-10615).
release_left() { ledger_store release-left "${CACHE:-}" <<<"$1"; }

# escalate <sid> <fact>: put the fact on the human's list; a finding's page goes to fleet-bench too.
escalate() { ledger_store escalate "$@"; }

# resolve_sid <who> -> a session id: `self` is the live session in this tmux pane; anything else a live
# session's id, target, tmux target or tmux session, else the one live id it starts (8 characters or more).
resolve_sid() { ledger_store resolve-sid "$1"; }

# prune_ledger <cells file>: the tick's sweep of unseen labels, nudge entries and close claims (fleet src/sessions/ledger.rs).
prune_ledger() { ledger_store prune-ledger "$1"; }

# label <who> [+name|-name|^name ...]: add, remove or flip labels, put them on the session's tmux window,
# then print them. `label self` may not add the human's `manual`; a session held open takes `stay` (ar-4124).
# A gone session, named by its full id, takes only -name: the let-go that clears coordinator-gone (ar-10529).
label() { ledger_store label "$@"; }

# tmux_project <state document>: per server, set both options on every session's window and clear
# them from windows that no longer hold one (a claude that exited in a pane that stayed). One tmux
# call per server; a server it cannot reach is skipped and the next tick tries again.
tmux_project() {
  local want srv have t st lb
  local -a cmd
  want="$(jq -r '.sessions[] | select(.target | test("^[^/]+/[^:]+:"))
    | [.target, .bucket, ((.labels // []) | join(","))] | @tsv' "$1" 2>/dev/null)" || return 0
  for srv in $( { tmux_servers_all
                  [ -n "$want" ] && cut -d/ -f1 <<<"$want"; } | sort -u); do
    have="$(tmux -L "$srv" list-windows -a -f '#{@fleet_stage}' -F '#{session_name}:#{window_index}' 2>/dev/null)" || continue
    cmd=()
    while IFS=$'\t' read -r t st lb; do
      [ -n "$t" ] && [ "${t%%/*}" = "$srv" ] || continue
      t="${t#*/}"
      have="$(grep -vxF -- "$t" <<<"$have")"
      cmd+=(set-option -wq -t "=$t" @fleet_stage "$st" \;)
      if [ -n "$lb" ]; then cmd+=(set-option -wq -t "=$t" @fleet_labels "$lb" \;)
      else cmd+=(set-option -wqu -t "=$t" @fleet_labels \;); fi
    done <<<"$want"
    while IFS= read -r t; do
      [ -n "$t" ] && cmd+=(set-option -wqu -t "=$t" @fleet_stage \; set-option -wqu -t "=$t" @fleet_labels \;)
    done <<<"$have"
    [ ${#cmd[@]} -gt 0 ] || continue
    unset 'cmd[-1]'
    tmux -L "$srv" "${cmd[@]}" >/dev/null 2>&1 || echo "fleet-sessions: tmux projection on $srv failed" >&2
  done
}

# --- tick: the stage cells and their changes -------------------------------------------------------------
# eta_cells -> "sid <TAB> eta <TAB> epoch" for each session fleet-bench has an estimate for: the expected
# finish (HH:MM today, else "Thu HH:MM") and its basis, short: "<word>-median(N)" as its first
# letter and N ("21:30 s3" is the session's own median over 3 phases, "p16" the project's), its
# calibration suffix dropped, anything else as it is. fleet-bench reads only its own files, so one call per tick is cheap; how
# it estimates is its business (the fleet-bench skill), the board only shows the answer. [raw file] keeps
# the bench's own lines for overdue_of, and a failed read is named unreadable there. The cells: tick.rs eta_cells.
eta_cells() {
  local raw
  raw="$("${FLEET_BENCH:-fleet-bench}" eta --json 2>/dev/null)" || { [ -z "${1:-}" ] || unreadable "fleet-bench eta"; }
  [ -z "${1:-}" ] || printf '%s\n' "$raw" > "$1"
  printf '%s\n' "$raw" | sess_store eta-cells 2>/dev/null
  return 0 # no bench, or a failed read, is no estimate: the column reads -
}

# board_cells [eta file]: collect's rows on stdin -> one line per session, in bucket order:
#   sid target sync conflicts tree pr ci plan quality stage labels idle age reason eta prs work wait task now project
# Columns 3-11 are the stages a transition is read from; idle, age and eta move without a stage
# changing, and reason rides along to explain a stage change. Newer cells come last so a
# watch.state written before them still lines up. now is what WHY shows: on a WORKING row, the
# session's last action (its reason only says busy or shell), else the reason. NIGHTLY, CHECKOUT and SHARED
# rows are rendered separately. The cells and their rule: the fleet crate's src/sessions/board.rs.
board_cells() { sess_store board-cells --order "$BUCKET_ORDER" ${1:+--eta "$1"}; }

# transitions <previous cells file> <current cells file> -> one line per session that
# appeared, left, or changed a stage cell: "target  ci pending -> fail, stage ... (reason)". The
# new: and gone rows end in " sid=<session id>": a target like hub/dotfiles:3 is reused within a
# day, so only the id ties a close to the shepherd nudge that preceded it (ar-2013). The rule: tick.rs.
transitions() { sess_store transitions -- "$1" "$2"; }

# keep_blind <previous cells file> <current cells file> <blind file> -> the current cells with each
# row a failed source fed put back to its previous cells, so tick logs no blink for it and the next
# good read is compared with the last good one. <blind file> holds session ids (a row's per-row
# source failed: the PR store, the run ledger, gh api jobs, gh pr view), "+" (a remote agent-panel
# read with a gap: the previous rows it did not list are kept, not gone) or "*" (the local
# agent-panel failed: it feeds every row, so every row keeps its previous cells). A blind row with
# no previous cells waits for a good read before it is new. Any other row is logged as read: one
# blind source no longer holds the whole fleet (ar-1116, 2026-11-08 20:27 to 11-09 03:10). The rule: tick.rs.
keep_blind() { sess_store keep-blind -- "$1" "$2" "$3"; }

# collect: the pass's rows, one a line: a row per session agent-panel, the park ledgers and every worker's
# panel name, then the NIGHTLY, CHECKOUT and SHARED rows (`store collect`, the fleet crate's src/sessions/collect/,
# where each step and its why live). The settings are this shell's variables, so the call carries them; the project
# names are this shell's registry's, and the worker walk reads the roster fleet_hosts holds.
collect() {
  # The one `project` every row carries is the name the hooks give its directory; a pass that cannot
  # load it fails here, not as a row with no project.
  # shellcheck source=/dev/null
  . "$SESSIONS_BIN/../../.config/shared-hooks/project-name.sh" || return 1
  store_tops
  fleet_hosts >/dev/null
  AGENT_QUEUE_PROJECT_MAP="$(project_map_file)" WT_ROOT="$(wt_root)" FLEET_HOSTS_JSON="${FLEET_HOSTS_JSON-}" \
    FLEET_HOST="$FLEET_HOST" FLEET_HOSTS_GROUP="$FLEET_HOSTS_GROUP" FLEET_FETCH_SECS="$FLEET_FETCH_SECS" \
    FLEET_SSH_TIMEOUT="$FLEET_SSH_TIMEOUT" FLEET_GATE_LOGS="${FLEET_GATE_LOGS-}" health_store collect \
    --bucket-idle-min "$FLEET_IDLE_MIN" --stale-min "$FLEET_SHELL_STALE_MIN" --hung "$HUNG_REASON" --ended "$ENDED_REASON" \
    --canary "${CANARY_SLUG_RE:-}" --ledger "$LEDGER" --closed "$CLOSED" --nudges "$NUDGES" --labels "$LABELS" \
    --state "$STATE_FILE" --conf "$FLEET_TIME_USE_CONF" --api-idle-min "$FLEET_API_ERROR_IDLE_MIN" \
    --finished "$BUCKET_FINISHED" --dirty-names "$FLEET_DIRTY_NAMES" --tops "$STORE_TOPS" --item-days "$FLEET_ITEM_DAYS" \
    --kinds "$KINDS" --gates "$FLEET_QUEUE_GATES" --asks "$ASK_ROOT" --plans "$PLANS_STORE" --edit-re "$EDIT_TOOLS_RE" \
    --drivers "$FLEET_TRAIN_DRIVERS" --logs "${FLEET_GATE_LOGS-}" \
    --assess "$(command -v fleet-assess || echo "$SESSIONS_BIN/fleet-assess")" --agent-panel "${AGENT_PANEL:-agent-panel}" \
    --parked "$PARKED_DIR" --shards "$FLEET_ROW_SHARDS" --pub "$PUB" --priv "$PRIV" --panel-ttl "$FLEET_PANEL_TTL" \
    --panel-secs "$_FH_PANEL_SECS" --grace-min "$FLEET_LEDGER_GRACE_MIN" --shared-min "$FLEET_SHARED_RED_MIN" \
    --shared-branches "$FLEET_SHARED_RED_BRANCHES" --shared-own "$FLEET_SHARED_RED_OWN" \
    --test-failures "$TEST_FAILURES" --pool-failures "$POOL_FAILURES"
}

# pass: one collect, its rows in PASS_ROWS, with $CACHE the scratch dir every helper of the pass
# writes. collect runs as a job in its own process group (set -m; stdin is /dev/null, so no read in
# it can stop it on SIGTTIN), so end_pass can end every process of the pass, its pipeline,
# subshells and process substitutions, before $CACHE goes. Before, an interrupt removed $CACHE under
# them: a subshell whose child handles SIGINT itself (gh, python) reads a plain non-zero exit and
# runs on into the removed dir, and a SIGINT sent to this pid alone waited out the whole pass (nc-42).
# Under fleet-state.service TMPDIR is the unit's RuntimeDirectory, which systemd removes on stop:
# its timeout kills the whole cgroup, the trap's rm with it.
pass() {
  CACHE="$(mktemp -d)"
  trap end_pass EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  set -m
  prof collect collect < /dev/null > "$CACHE/rows" &
  PASS_PID=$!
  set +m
  # A collect that failed built no rows, which is no fact about any session: every row is blind, so
  # tick keeps the last state and close --self waits (keep_blind's `*`).
  wait "$PASS_PID" || { unreadable collect; echo '*' >> "$CACHE/blind"; }
  PASS_PID=
  PASS_ROWS="$(< "$CACHE/rows")"
}

# end_pass: the EXIT trap. TERM, not KILL, so a git in the pass removes its lock files; pidwait
# returns once every process of the group has exited (run-bats.sh reaps the same way), bounded in
# case one ignores TERM, so nothing still writes into $CACHE when rm runs.
end_pass() {
  if [ -n "${PASS_PID:-}" ]; then
    kill -TERM -- "-$PASS_PID" 2>/dev/null
    wait "$PASS_PID" 2>/dev/null
    timeout 10 pidwait -g "$PASS_PID"
  fi
  tick_summary "was stopped after"
  rm -rf "$CACHE"
}

# tick: one pass with a fetch first (FLEET_FETCH=1), for the hub Sessions tab. git, gh and the
# transcripts have no change event to await, so fleet-state.timer runs it every minute; a pass
# costs ~12s of gh and git. It logs what moved since the last tick to watch.log (the state file
# is shared and locked, so two ticks log each change once), keeps watch.state for the next
# compare, and writes the state document with each session's eta. It then closes the agent's idle
# and surplus Playwright browsers (store browsers-reap; ar-6856). With FLEET_SESSIONS_PROFILE set
# (fleet-state.service sets it), it ends on one stderr line, the journal's, with the tick's wall and CPU
# time and each step's (prof_summary): which stage grew is read there, not guessed (ar-8456).
tick() {
  export FLEET_FETCH=1
  local rows cur new now t0 rc=0 brc=0 tick_pw0= tick_poff=0
  t0="$(date +%s)"
  if [ -n "${FLEET_SESSIONS_PROFILE:-}" ]; then
    tick_pw0=${EPOCHREALTIME//[!0-9]/}
    tick_poff="$(stat -c %s "$FLEET_SESSIONS_PROFILE" 2>/dev/null || echo 0)"
  fi
  pass; rows="$PASS_ROWS"
  prof eta eta_cells "$CACHE/eta.json" > "$CACHE/eta"
  cur="$CACHE/cells"; prof cells board_cells "$CACHE/eta" <<<"$rows" > "$cur"
  now="$(date '+%Y-%m-%d %H:%M')"
  # Under watch.lock, and only while this machine holds the lease: a pass takes up to two minutes, and a holder
  # whose lease lapsed in it must not write over the next holder's ledger (ar-3439; exit 3). What a source could not
  # read keeps its last good cells, what moved is logged to watch.log, the ledger is pruned and the cells become
  # watch.state (src/sessions/cli/tick_cmd.rs tick-log).
  ledger_store tick-log "$cur" "$CACHE/blind" "$now" || rc=$?
  [ "$rc" != 3 ] || { tick_summary took; return 0; }
  prof release release_left "$rows"
  prof write_state write_state "$t0" "$rows" > /dev/null
  prof browsers sess_store browsers-reap --proc "$AGENT_BROWSER_PROC" --root "$AGENT_BROWSER_ROOT" \
    --idle-min "$AGENT_BROWSER_IDLE_MIN" --cap "$AGENT_BROWSER_CAP" --grace-min "$AGENT_BROWSER_CAP_GRACE_MIN" || brc=$?
  tick_summary took
  return "$brc"
}

# tick_summary <verb>: this tick's prof_summary line on stderr, once, when the tick profiles (tick_pw0, tick's local read
# by dynamic scope, is set). tick prints it as "took" when it ends; end_pass, the EXIT trap, prints it as "was stopped
# after" when the unit's timeout or a signal ends the tick first (the trap still sees tick's locals), naming the steps
# that finished: the run that times out is the one whose stages matter.
tick_summary() {
  local pc
  [ -n "${tick_pw0:-}" ] || return 0
  prof_cpu pc
  prof_summary "$FLEET_SESSIONS_PROFILE" "$tick_poff" $(( (${EPOCHREALTIME//[!0-9]/} - tick_pw0) / 1000 )) "$pc" "$1" >&2
  tick_pw0=
}

# explain <who>: one session as the last pass saw it, from the state document. It runs no pass,
# so it answers at once and can be up to one pass old, which the first line says.
explain() { sess_store explain --state "$STATE_FILE" -- "${1:-}"; }

# close_view [--json]: every session in the state document by its close verdict, now first, then
# after, then keep, each oldest-quiet first: where it is (bucket, phases, eta) and why. Reads the
# document `tick` wrote a minute ago, so it costs no collect; one read, so counts and rows agree.
# A document older than FLEET_STATE_STALE_SECS, or one without verdicts, is named on stderr.
close_view() {
  local as=()
  [ "${1:-}" != --json ] || as=(--json)
  sess_store close-view --state "$STATE_FILE" --stale "$("$SESSIONS_BIN/agent-core" state stale-secs)" "${as[@]}"
}

# close_self <rows>: this session's own verdict, from a fresh collect (CLOSE_SELF names it) and not
# the document, so a PR that merged a minute ago counts: `<verdict>: <why>`, then its blockers, one a
# line. Exit 0 only on now. The /wind-down auto check reads it; the holder runs it once
# close_self_ticked reads no now.
close_self() {
  local row
  row="$(awk -F'\t' -v s="$CLOSE_SELF" '$3 == s {print; exit}' <<<"$1")"
  [ -n "$row" ] || { echo "fleet-sessions: no live session $CLOSE_SELF" >&2; return 2; }
  # A row a failed source fed is not this session's state (a lock-busy agent-queue read hides its
  # running item, ar-2839), so it waits for a good read, as tick keeps its cells (keep_blind).
  if [ -n "${CACHE:-}" ] && grep -qxF -e "$CLOSE_SELF" -e '*' "$CACHE/blind" 2>/dev/null; then
    echo "after: this pass could not read $(sort -u "$CACHE/unreadable" 2>/dev/null | paste -sd, -); ask again once it reads"
    return 1
  fi
  close_report "$(json_rows <<<"$row")"
}

# sess_store <op> [flag value | word]... -> `fleet-sessions store <op>`, the Rust core (the fleet crate's src/sessions/):
# the git and forge helpers (repo_slug, forge_of, canonical_remote), the PR-queue reads (train_of, queued_in,
# queue_place, merge_queued, refused_wait), the PR store and its fills, the PRs a session or its items hold and the handed-on reads (lib/core.sh pass_store: prs_fill, pr_states and the rest), PR proof (pr_made_here), the landing read of an open PR (lib/core.sh pr_owner), the run ledger reads (lib/core.sh pass_store: runs_all, branch_runs, gate_ci, open_pr_ci), the agent browsers' reap, the shepherd ledger and labels (lib/state.sh ledger_store), the fact reads that call nothing back (lib/core.sh:
# activity_line, phases_word, store_tops), the pass's rows, each built in process from its sources to its bucket, fact and record (lib/state.sh pass, `store collect`), the bucket classifier (lib/core.sh session_bucket), the gate, wait, wake and handoff reads (lib/core.sh live_wait and the wrappers below it) and the views over the state document (lib/state.sh explain, close_view, list_view, worker_view, close_self_held), the close verdict over the rows (lib/state.sh close_verdicts). The front serves it natively and never checks
# skew; its failure is the caller's (the unbuilt front: cargo build --release --locked --manifest-path
# .local/src/fleet/Cargo.toml). The pass cache dirs and the settings are shell variables, so each call carries them as flags.
sess_store() { "$SESSIONS_BIN/fleet-sessions" store "$@"; }

# close_verdicts: rows (JSON) on stdin, each out with its `pct` and `close` (src/sessions/close.rs, the
# close flow in fleet-states.md), under this pass's thresholds and, with CLOSE_SELF, that session asking.
close_verdicts() {
  sess_store close-verdict --idle-close "$FLEET_IDLE_CLOSE_MIN" --chat-close-h "$FLEET_CHAT_CLOSE_H" \
    --keep-hand-open "$FLEET_KEEP_HAND_OPEN" ${CLOSE_SELF:+--self "$CLOSE_SELF"}
}

# close_report <row with its close verdict>: `<verdict>: <why>`, then its blockers, one a line; exit 0 only on now.
close_report() {
  jq -r '"\(.close.verdict): \(.close.why)", ((.blockers // [])[] | "blocker: \(.)")' <<<"$1"
  [ "$(jq -r .close.verdict <<<"$1")" = now ]
}

# on_worker: another machine holds the fleet lease (fleet-lease held exit 1) and this one is a fleet
# worker: the lease holder has pushed it the state document (`written_by` set), or the roster lists it. Its own pass reads no PR
# store and no run ledger, so a row it builds is blind and close --self would never approve. With no
# holder known (exit 2) it reads its own state: the roster lists every lease peer, and a lapsed lease
# must not leave the usual holder waiting on a push nobody sends.
on_worker() {
  ! fleet_lease_here || return 1
  jq -e '.written_by // empty' "$STATE_FILE" >/dev/null 2>&1 && return 0
  fleet_hosts 2>/dev/null | jq -e --arg me "$FLEET_HOST" 'select(.name == $me)' >/dev/null 2>&1
}

# close_self_held: close --self on a worker, answered from the lease holder's row for this session
# (the state document worker_state_push writes here each minute) through the one close chain, with this session as self. A
# file older than FLEET_STATE_STALE_SECS, or none, or no row for this session yet, is a wait: a stale
# row is not this session's state. The row can be that old, so what the checkout holds now (dirty
# files, files off the default branch) is read here, where it is, and added as the blockers the row
# lacks: work begun after the holder's last read must not read as nothing to land. The holder reads no
# worker's transcript, so what will wake this session (pending_wakes) is read here too, from agent-panel's
# transcript and start for it.
close_self_held() {
  local row cwd dirty=0 ahead=0 tx started wake
  # The holder's row for this session, or the line saying why there is none yet (views.rs holder_row).
  row="$(sess_store holder-row --state "$STATE_FILE" --stale "$("$SESSIONS_BIN/agent-core" state stale-secs)" -- "$CLOSE_SELF")" \
    || { printf '%s\n' "$row"; return 1; }
  cwd="$(jq -r '.cwd // empty' <<<"$row")"
  if [ -d "$cwd" ] && git -C "$cwd" rev-parse --git-dir >/dev/null 2>&1; then
    dirty="$(dirty_paths "$cwd" "" | grep -c .)" || dirty=0
    ahead="$(unlanded_files "$cwd" "$(wp_base "$cwd")")"
  fi
  row="$(held_pr_now "$row")" || { printf '%s\n' "$row"; return 1; }
  row="$(held_item_now "$row")"
  IFS=$'\t' read -r tx started < <("${AGENT_PANEL:-agent-panel}" list --json 2>/dev/null | jq -rn --arg s "$CLOSE_SELF" '
    [inputs | select(.session_id == $s)][0] // {} | [(.transcript // "-"), (.started_at // "-" | tostring)] | @tsv')
  wake="$(pending_wakes "${tx:--}" "${started:--}" "$(date +%s)" | wake_phrase)"
  # bounded: a number or flag with a null or zero default
  row="$(jq -c --argjson d "${dirty:-0}" --argjson a "${ahead:-0}" --arg w "$wake" '
    .wake = (if $w == "" then .wake else $w end)
    | .blockers = (.blockers // [])
    | .blockers += (if $d > 0 and (.blockers | any(test("dirty file")) | not) then ["\($d) dirty file(s) here since the lease holder last read"] else [] end)
    | .blockers += (if $a > 0 and (.blockers | any(test("not on the default branch")) | not) then ["\($a) file(s) not on the default branch here since the lease holder last read"] else [] end)' <<<"$row")"
  close_report "$(close_verdicts <<<"$row")"
}

# close_self_ticked: close --self on the lease holder, answered from this machine's own tick (state.json,
# under FLEET_STATE_STALE_SECS) through close_self_held's re-reads, but only when that says now: exit 0 with
# the report. Any other answer prints nothing and exits 1, and the caller runs the fresh collect, about 10 s
# and a whole queue listing (ar-7707). The row is up to a tick old and errs toward keeping (a phase ticked or
# a PR merged since reads open there), so only its now is taken: a now from it is the one a worker gets. A
# tick that could not read a source (`unreadable`) kept its rows' last cells, so it answers nothing.
close_self_ticked() {
  local out
  jq -e '(.unreadable // []) | length == 0' "$STATE_FILE" >/dev/null 2>&1 || return 1
  out="$(close_self_held 2>/dev/null)" || return 1
  printf '%s\n' "$out"
}

# held_pr_now <holder row> -> the row with its PR read again from this worker's own PR store. The holder's
# store is its own and polled, so a PR agent-land merged here a minute ago still reads "open, CI PENDING" in
# its row for up to a poll (ar-5947: eleven reports, ar-2786 fixed only the holder's own pass), or reads no PR
# at all: a Forgejo PR the holder's store had not listed left "N file(s) not on the default branch, no PR"
# after the landing (hc-1550: home-config#1996). prs_for asks the store to read the forge first
# (store_refresh, CLOSE_SELF is set). An OPEN PR is looked up by number in the row's checkout here; a row
# with a "no PR" blocker by the checkout's branch, newest first (never the default branch), its head in HEAD. MERGED or CLOSED replaces the
# row's open-PR and no-PR blockers with what work_blockers says for that state; files after the merge stay
# held by the "not on the default branch" blocker close_self_held adds. A store that cannot be read is a wait
# (exit 1, said on stdout), never the holder's stale OPEN; a PR the store here does not list (no origin, an
# unlisted repo), still reads open, or (for a no-PR row) cannot be read keeps the holder's row, which keeps the session. The lookup is in the
# cwd's repo only: a worker row's PR is always its checkout's (worker_git_facts).
held_pr_now() {
  local row="$1" pr state cwd branch base line line_pr s ci head why what
  IFS=$'\t' read -r pr state cwd < <(jq -r '[.pr // "-", .pr_state // "-", .cwd // "-"] | @tsv' <<<"$row")
  if ! { [ -d "$cwd" ] && git -C "$cwd" rev-parse --git-dir >/dev/null 2>&1; }; then printf '%s\n' "$row"; return 0; fi
  if [[ "$pr" =~ ^[0-9]+$ ]]; then
    [ "$state" = OPEN ] || { printf '%s\n' "$row"; return 0; }
  else
    # Only a row that says it has no PR, on a branch that is not the default one (an unresolved base reads nothing).
    pr="" base="$(wp_base "$cwd")" branch="$(git -C "$cwd" branch --show-current 2>/dev/null)"
    if [ -z "$base" ] || [ -z "$branch" ] || [ "$branch" = "${base#*/}" ] \
       || ! jq -e '(.blockers // []) | any(test(", no PR$"))' <<<"$row" >/dev/null 2>&1; then
      printf '%s\n' "$row"; return 0
    fi
  fi
  # Its own pass cache (prs_for and store_refresh write under CACHE), local so a caller's pass cache is untouched.
  local CACHE
  CACHE="$(mktemp -d)"
  # The scratch goes however held_pr_now_read ends. Not a RETURN trap: a traced test run (tests/run-bats.sh
  # FN_TRACE) owns that trap, and under its functrace one fires on every nested return (tests/lint.sh rule 8).
  # The `||` turns set -e off inside it; fleet-sessions runs without it (set -uo pipefail), so nothing changes.
  local rc=0
  held_pr_now_read || rc=$?
  rm -rf "$CACHE"
  return "$rc"
}

# held_pr_now_read -- held_pr_now's work past its scratch, in held_pr_now's locals.
held_pr_now_read() {
  if [ -n "$pr" ]; then what="PR #$pr" line="$(prs_for "$cwd" | awk -F'\t' -v n="$pr" '$2 == n {print; exit}')"
  else what="branch $branch" line="$(prs_for "$cwd" | awk -F'\t' -v b="$branch" '$1 == b {print; exit}')"; fi
  # Only a failed refresh or PR list read is a wait: a trains or labels parse does not touch the PR's state.
  if grep -q -e '^PR store refresh (' -e '^PR store (' "$CACHE/unreadable" 2>/dev/null; then
    # A no-PR row the store cannot answer for keeps the holder's row, which keeps the session; only a stale OPEN is a wait.
    [ -n "$pr" ] || { printf '%s\n' "$row"; return 0; }
    echo "after: this worker could not read $(sort -u "$CACHE/unreadable" | paste -sd, -) for $what; ask again once it reads"
    return 1
  fi
  IFS=$'\t' read -r _ line_pr s ci head _ <<<"$line"
  case "${s:-}" in MERGED|CLOSED) ;; *) printf '%s\n' "$row"; return 0 ;; esac
  # A branch name can be reused: the PR found by it is this work's only when its head is in HEAD.
  [ -n "$pr" ] || git -C "$cwd" merge-base --is-ancestor "${head:--}" HEAD 2>/dev/null || { printf '%s\n' "$row"; return 0; }
  local nopr=false; [ -n "$pr" ] || nopr=true
  pr="$line_pr"
  why="$(work_blockers '' idle 0 0 0 30 1 0 0 "$pr" "$s" "${ci:--}" 1 - 1/1 -)"
  # A merge settles the plan-less "nothing merged" reason too (work_blockers' merged); a close without one does not.
  # bounded: a number, flag or timestamp
  jq -c --arg n "$pr" --arg s "$s" --arg ci "${ci:--}" --arg why "$why" --argjson nopr "$nopr" '
    .pr = $n | .pr_state = $s | .ci = (if $ci == "-" then null else $ci end)
    | .blockers = ([(.blockers // [])[] | select(test("^PR #" + $n + " (open|failed validation)") or ($nopr and test(", no PR$"))
                     or ($s == "MERGED" and test("^(no plan file|plan has no ## Phases checklist) and nothing merged$")) | not)]
                   + ($why | split("; ") | map(select(. != ""))))' <<<"$row"
}

# held_item_now <holder row> -> the row without an item blocker ("its item <slug> is running here", "is still
# open with every phase done or queued", "waits until watch <w> reads OK, ...", "failed: its PR <refs> closed
# without merging") whose item this worker's queue no longer reads running here. agent-land moves the item done
# here, `agent-queue move <slug> queued` requeues it (an item parked on an ask is queued with an ask: tag), while the holder
# reads the queue store only once it has synced, so its row still held the session on the item it had just closed (hc-1550:
# hc-1547 after home-config#1996), requeued (ar-8986: ar-8865) or parked on an ask (ar-8936: verify-tr-605-3-t2 moved its
# item off running and close --self still read it running here). Every one of those blockers comes from an item
# running in this session (item_of's own:), so only an item this worker's queue reads running keeps it, and only
# while it is this run's: host: unset or FLEET_HOST, or this session the newest in its sessions: (a host: that
# names a peer while this session still claims it last is a name that differs, never a hand-off).
# Review, done, queued, or running on a peer host under a newer session drops it. The slug alone decides: slugs
# are unique queue ids. A read that fails keeps the blocker.
held_item_now() {
  local row="$1" slug st host last
  local -a moved_slugs=()
  while IFS= read -r slug; do
    [ -n "$slug" ] || continue
    IFS=$'\t' read -r st host last < <("${AGENT_QUEUE:-agent-queue}" show "$slug" --json 2>/dev/null \
      | jq -r '[.state, .host, (.sessions // "" | split(" ") | map(select(. != "")) | last)]
               | map(. // "" | if . == "" then "-" else . end) | @tsv' 2>/dev/null) || continue
    # Empty fields read "-": a tab IFS folds an empty field and shifts the later ones left.
    [ "$st" != - ] || continue
    [ "$st" = running ] && { [ "$host" = - ] || [ "$host" = "${FLEET_HOST:-}" ] || [ "$last" = "${CLOSE_SELF:-}" ]; } \
      || moved_slugs+=("$slug")
  done < <(jq -r '(.blockers // [])[] | capture("^its item (?<s>[^ ]+) (is running here|is still open with every phase done or queued|waits until watch [^ ]+ reads OK, every phase done or queued|failed: its PR [^ ]+ closed without merging)$").s' <<<"$row" 2>/dev/null)
  [ ${#moved_slugs[@]} -gt 0 ] || { printf '%s\n' "$row"; return 0; }
  jq -c --args '($ARGS.positional) as $d
    | .blockers = [(.blockers // [])[] | select((capture("^its item (?<s>[^ ]+) (is running here|is still open with every phase done or queued|waits until watch [^ ]+ reads OK, every phase done or queued|failed: its PR [^ ]+ closed without merging)$").s // "") as $s
                     | $s | IN($d[]) | not)]' "${moved_slugs[@]}" <<<"$row" 2>/dev/null || printf '%s\n' "$row"
}

# worker_state_push <state document>: on the lease holder, every fleet worker this pass reached (the roster less
# `silent`) gets the whole document as its own state.json, over the one ssh path (fleet_put): its rows lose their "<host>@"
# prefix and host, the holder's rows gain them, `host` names the worker and `written_by` the holder. A worker's
# own pass is blind (on_worker), so this is how its views (tmx pick, the hub Sessions tab, list_view) and
# close --self (close_self_held) read the fleet. A worker that does not answer keeps its last file, which ages out.
worker_state_push() {
  lease_held || return 0
  local h pids=()
  while IFS= read -r h; do
    [ -n "$h" ] && [ "$h" != "$FLEET_HOST" ] || continue
    worker_view "$h" "$1" | fleet_put "$h" fleet/state.json fleet/holder-state.json >/dev/null 2>&1 &
    pids+=("$!")
  done < <(fleet_hosts 2>/dev/null | jq -r --slurpfile d "$1" '.name | select(IN($d[0].silent[]?.host) | not)')
  # A worker that refused or missed the push keeps its last file; the pass goes on either way.
  [ ${#pids[@]} -eq 0 ] || wait "${pids[@]}" || :
  return 0
}

# worker_view <worker> <state document> -> the document as that worker reads it (worker_state_push).
worker_view() { sess_store worker-view --me "${FLEET_HOST:-}" -- "$1" "$2"; }

# json_rows: collect's rows on stdin -> one JSON object per row (the --json contract), each with
# its close verdict (close_verdicts). `by` is who started the session, the one field every live reader
# takes: its item's `by` (agent-queue's items engine, fleet src/queue/items.rs derive_by), hand for a session with no item or an item that
# names no origin (a --running record), null for the shepherd's own. `takeover_paged`: the shepherd paged the
# human about this session's current fact after a failed takeover (a `page` line in $TAKEOVERS, keyed on sid and
# fact as takeover_sample writes it), so it waits on the human (WAITS_JQ) until its fact moves on (ar-8000).
# `blind`: a source this row reads failed this pass ($CACHE/blind, keep_blind's set, "*" for every row), so its bucket rests on missing facts:
# fleet-bench never counts it as a stall (ar-5878).
json_rows() {
  # The rows' fields and what each joins to (the closes sent, the rows a source failed, the failed takeovers paged) are
  # src/sessions/board.rs; the close verdict over each is src/sessions/close.rs.
  sess_store json-rows --closed "$CLOSED" --takeovers "$TAKEOVERS" ${CACHE:+--blind "$CACHE/blind" --unreadable "$CACHE/unreadable"} |
    close_verdicts
}

# overdue_of <now epoch> <rows file> <eta file> -> {session_id: verdict}: the one overdue rule, which
# write_state puts on each session as `overdue` and every reader takes (the shepherd's nudge, Home,
# the phone, agent-web). A plan's open phase is overdue once it has worked twice its fleet-bench estimate
# (`fleet-bench eta --json` lines: phase_min, phase_since_epoch) and at least FLEET_OVERDUE_MIN (default 60 min, the least a phase runs before it can be overdue, whatever its eta). Its age
# is work time, the running session's active_min, never wall clock: on the plan's own row, active_min
# now less phase_active_base (fleet-bench: active_min when the phase opened), and on a runner, whose
# session is the phase's, its whole active_min; capped at the wall-clock age. A phase paused overnight
# on the human or parked does not age (2026-11-06 dotfiles:6 read 437m for 7h of human wait, ar-528);
# with no base sampled yet there is no verdict. Not
# overdue: a finished plan; a phase whose queue item has not started (phase_queued: queued, held by an
# after: or at: gate, or a gated board row; ar-528), since nothing works it yet; a session in a landing
# wait (wait_min, or landing_queue: set while the session's gate is queued or its open PR is in the landing
# queue, rides a train or was refused by the slot holder, whether or not a gate is live to give it minutes, and
# 0 is still set; on 2026-11-15 unity-core-playground-agent-3 sat 3.5h in the landing queue with #2726
# green and was nudged overdue, ar-2525; ar-8854). The verdict goes on the session running the phase
# (phase_runner), not on every session on the plan file (ar-1497); a runner with no row of its own
# leaves it on the plan row. One verdict a session, the longest open: {phase ("phase k/n"), name,
# age_min, expected_min, limit_min, escalate_min (how long a nudge waits before it goes to the human:
# a phase-length, at least the floor), basis, plan_target (the row whose plan it is)}. The rule: tick.rs overdue.
overdue_of() { sess_store overdue --now "$1" --floor "${FLEET_OVERDUE_MIN:-60}" -- "$2" "$3"; }

# write_state <started epoch> <rows>: print the rows as --json does, and replace the state
# document with them, each session carrying its eta cell (eta_cells, reused from tick's pass). The document is built beside the target and renamed into place, so a
# reader never sees half of one, and a pass that started before the one already written
# (a slow 10-minute pass finishing after an ask-event pass) leaves the newer document alone.
write_state() {
  local t="$1" rows="$2" json dir tmp asks prev stopped
  [ -f "$CACHE/eta" ] || eta_cells "$CACHE/eta.json" > "$CACHE/eta"
  json="$( [ -n "$rows" ] && json_rows <<<"$rows")"
  # Rows in and none out is a failed read, not an empty fleet (a front older than this bash has no close-verdict).
  [ -z "$rows" ] || [ -n "$json" ] || { echo "fleet-sessions: no row came through json_rows, $STATE_FILE kept" >&2; return 1; }
  [ -n "$json" ] && printf '%s\n' "$json"
  dir="$(dirname "$STATE_FILE")"
  mkdir -p "$dir" || return 1
  asks="$(agent-ask list --all --pending 2>/dev/null)" || unreadable agent-ask
  # A hold that has stopped every dispatch pass (hub Home's Stopped row): rc 1 is "stopped", any rc past it (a stale build's skew refusal, 3) unreadable.
  stopped="$(fleet-dispatch stopped --json 2>/dev/null)" || { [ $? -eq 1 ] || { unreadable "dispatch stopped"; stopped=''; }; }
  tmp="$(mktemp "$dir/.state.XXXXXX")" || return 1
  # The rows and asks go in by file: 77 sessions came to 136 KB, past the kernel's 128 KB cap on one argument.
  printf '%s' "$json" > "$CACHE/rows" && printf '%s' "$asks" > "$CACHE/asks" && printf '%s' "$stopped" > "$CACHE/stopped" || return 1
  overdue_of "$t" "$CACHE/rows" "$CACHE/eta.json" > "$CACHE/overdue" || { unreadable "overdue verdicts"; echo '{}' > "$CACHE/overdue"; }
  # The document (schema 2, its keys and their whys): tick.rs state_doc.
  if ! sess_store state-doc --now "$t" --host "${FLEET_HOST:-}" --order "$BUCKET_ORDER" --finished "$BUCKET_FINISHED" \
       --progress "$BUCKET_IN_PROGRESS" --idle-min "$FLEET_IDLE_MIN" -- "$CACHE/unreadable" "$CACHE/silent" "$CACHE/asks" \
       "$CACHE/rows" "$CACHE/stopped" "$CACHE/eta" "$CACHE/overdue" > "$tmp"; then
    rm -f "$tmp"; echo "fleet-sessions: could not build $STATE_FILE" >&2; return 1
  fi
  exec 8>"$dir/.lock"
  flock -w 30 8 || { rm -f "$tmp"; echo "fleet-sessions: $dir/.lock busy" >&2; return 1; }
  prev="$(jq -r '.generated_epoch // 0' "$STATE_FILE" 2>/dev/null)"
  if [ "${prev:-0}" -gt "$t" ] 2>/dev/null; then rm -f "$tmp"; return 0; fi
  # The document counts a session as live until a write drops it, so the wake an item's close writes (agent-queue)
  # can reach a kick that still sees it live and starts nothing. The write that lowers the count is the event: wake
  # a kick once the new document is in place, so it reads the lower count (ar-5046). Here, not in tick, so a hand
  # or shepherd --write that lowers the count wakes it too. A stale old document can add one harmless extra kick.
  local was now_live
  was="$(fleet_live_count "$STATE_FILE")"
  mv -f "$tmp" "$STATE_FILE" || return 1
  now_live="$(fleet_live_count "$STATE_FILE")"
  if [[ "$now_live" =~ ^[0-9]+$ ]]; then
    if [[ "$was" =~ ^[0-9]+$ ]] && [ "$now_live" -lt "$was" ]; then
      dispatch_wake "fleet-sessions: live sessions $was -> $now_live"
    fi
  else
    echo "fleet-sessions: could not read the live count from $STATE_FILE, so no kick is woken for a drop" >&2
  fi
  # Only the fleet-lease holder publishes: a hand --write on another host, or a pass that outlived
  # its lease, would write the copy fleet-lease renew just removed there (ar-4375).
  if lease_held; then
    prom_textfile fleet_sessions.prom sessions_prom "$STATE_FILE" ||
      echo "fleet-sessions: could not write fleet_sessions.prom" >&2
  else
    echo "fleet-sessions: fleet_sessions.prom not published: this machine does not hold the fleet lease" >&2
  fi
  tmux_project "$STATE_FILE"
  worker_state_push "$STATE_FILE"
}

# sessions_prom <state document> -> the fleet_sessions.prom lines: one series per session per
# fact it has, labelled {target, project, bucket}, an info series joining each target to its
# session_id (the label claude_code_* metrics carry), bucket counts, and the open asks unless
# agent-ask could not be read. project is the row's own, from resolve_project_name.
sessions_prom() {
  jq -r "$PROM_JQ"'
    def per($name; $help; f): gauge($name; $help;
      .sessions | sort_by(.target)[] | select((.labels // []) | index("shepherd") | not)
      | [{target, project: (.project // ""), bucket}, f]);
    per("agent_session_context_tokens"; "Context tokens the session holds."; .context_tokens),
    per("agent_session_idle_minutes"; "Minutes since the session went idle, by agent-panel."; .idle_min),
    per("agent_session_age_minutes"; "Minutes since the session started."; .age_min),
    per("agent_session_phases_done"; "Phases ticked in the plan checklist of the session."; .phases_done),
    per("agent_session_phases_total"; "Phases in the plan checklist of the session."; .phases_total),
    per("agent_session_behind"; "Commits the branch of the session is behind its base."; .behind),
    per("agent_session_dirty"; "Uncommitted files in the worktree of the session."; .dirty),
    gauge("agent_session_info"; "Joins a session target to its Claude Code session_id; always 1.";
      .sessions | sort_by(.target)[] | select((.session_id // "") != "")
      | [{target, project: (.project // ""), session_id}, 1]),
    gauge("agent_sessions"; "Live sessions per fleet-sessions bucket.";
      .counts | to_entries[] | [{bucket: .key}, .value]),
    gauge("agent_session_bucket"; "Place of a bucket in the order that needs the human first (0 is first), with its finished and in-progress flags.";
      .vocab as $v | $v.buckets | to_entries[] | .value as $b
      | [{bucket: $b, finished: (if ($v.finished | index($b)) then "1" else "0" end),
          in_progress: (if ($v.in_progress | index($b)) then "1" else "0" end)}, .key]),
    gauge("agent_sessions_unlinked"; "Live sessions with no agent-queue item, by the item_of join.";
      [{}, ([.sessions[] | select((.labels // []) | index("shepherd") | not)
             | select(.bucket != "NIGHTLY" and .bucket != "SHARED" and .item == null)] | length)]),
    gauge("agent_asks_open"; "Pending asks waiting on the human.";
      if (.unreadable | index("agent-ask")) then empty else [{}, (.asks | length)] end)' "$1"
}

# list_view: the bare table (a row per session, grouped by bucket) from the state document, the one
# every view reads, so it costs no pass. On a worker the document is the lease holder's push
# (worker_state_push). Its age is the first line; one older than FLEET_STATE_STALE_SECS, or none, exits 1
# naming --fresh (a full pass) and the timer, and never runs a pass of its own.
list_view() {
  local worker=()
  # A worker runs no timer, and its own pass is blind (on_worker): only the lease holder's push helps.
  ! on_worker || worker=(--worker)
  sess_store list-view --state "$STATE_FILE" --stale "$("$SESSIONS_BIN/agent-core" state stale-secs)" --order "$BUCKET_ORDER" "${worker[@]}"
}
