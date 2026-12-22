# shellcheck shell=bash
# fleet-sessions lib/state.sh: The pass (pass_run, `store pass`), the mark, escalate, nudged and label subcommands, and the list, explain, close and worker views over the state document, each a `sess_store` call into the fleet crate's src/sessions/.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# ledger_flags -> LEDGER_FLAGS: the paths the entry holds and the tools and settings the ledger reads, as every
# ledger call and the pass send them.
ledger_flags() {
  LEDGER_FLAGS=(--ledger "$LEDGER" --closed "$CLOSED" --nudges "$NUDGES" --labels "$LABELS" --state "$STATE_FILE"
    --bench "${FLEET_BENCH:-fleet-bench}" --panel "${AGENT_PANEL:-agent-panel}" --grace-h "${FLEET_LABEL_GRACE_H:-24}")
}

# ledger_store <op> [word]... -> `sess_store <op>` over the shepherd ledger and the labels (the fleet crate's
# src/sessions/ledger.rs, where each rule and its why live). mark, escalate, nudged, label, the per-row reads and the
# tick's sweeps go through it.
ledger_store() {
  local op="$1" LEDGER_FLAGS; shift
  ledger_flags
  sess_store "$op" "${LEDGER_FLAGS[@]}" -- "$@"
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

# pass_run <mode> -> `store pass <mode>` (rows, json, write, tick, close; the fleet crate's src/sessions/driver/, where
# each step and its why live): one collect of every row and what the mode does with them. The settings are this
# shell's variables, so the call carries them. The program takes this shell's place (SESS_EXEC), so a signal sent
# here reaches it and it ends the pass's processes itself; call it last, or in a $(...).
pass_run() {
  # The one `project` every row carries is the name the hooks give its directory; a pass that cannot
  # load it fails here, not as a row with no project.
  # shellcheck source=/dev/null
  . "$SESSIONS_BIN/../../.config/shared-hooks/project-name.sh" || return 1
  store_tops
  fleet_hosts >/dev/null
  local SESS_EXEC=1 LEDGER_FLAGS
  ledger_flags
  AGENT_QUEUE_PROJECT_MAP="$(project_map_file)" WT_ROOT="$(wt_root)" FLEET_HOSTS_JSON="${FLEET_HOSTS_JSON-}" \
    FLEET_HOST="$FLEET_HOST" FLEET_HOSTS_GROUP="$FLEET_HOSTS_GROUP" FLEET_FETCH_SECS="$FLEET_FETCH_SECS" \
    FLEET_SSH_TIMEOUT="$FLEET_SSH_TIMEOUT" FLEET_GATE_LOGS="${FLEET_GATE_LOGS-}" health_store pass \
    --bucket-idle-min "$FLEET_IDLE_MIN" --stale-min "$FLEET_SHELL_STALE_MIN" --hung "$HUNG_REASON" --ended "$ENDED_REASON" \
    --canary "${CANARY_SLUG_RE:-}" "${LEDGER_FLAGS[@]}" \
    --conf "$FLEET_TIME_USE_CONF" --api-idle-min "$FLEET_API_ERROR_IDLE_MIN" \
    --finished "$BUCKET_FINISHED" --dirty-names "$FLEET_DIRTY_NAMES" --tops "$STORE_TOPS" --item-days "$FLEET_ITEM_DAYS" \
    --kinds "$KINDS" --gates "$FLEET_QUEUE_GATES" --asks "$ASK_ROOT" --plans "$PLANS_STORE" --edit-re "$EDIT_TOOLS_RE" \
    --drivers "$FLEET_TRAIN_DRIVERS" --logs "${FLEET_GATE_LOGS-}" \
    --assess "$(command -v fleet-assess || echo "$SESSIONS_BIN/fleet-assess")" --agent-panel "${AGENT_PANEL:-agent-panel}" \
    --parked "$PARKED_DIR" --shards "$FLEET_ROW_SHARDS" --pub "$PUB" --priv "$PRIV" --panel-ttl "$FLEET_PANEL_TTL" \
    --panel-secs "$_FH_PANEL_SECS" --grace-min "$FLEET_LEDGER_GRACE_MIN" --shared-min "$FLEET_SHARED_RED_MIN" \
    --shared-branches "$FLEET_SHARED_RED_BRANCHES" --shared-own "$FLEET_SHARED_RED_OWN" \
    --test-failures "$TEST_FAILURES" --pool-failures "$POOL_FAILURES" \
    --takeovers "$TAKEOVERS" --order "$BUCKET_ORDER" --progress "$BUCKET_IN_PROGRESS" \
    --overdue-floor "${FLEET_OVERDUE_MIN:-60}" --idle-close "$FLEET_IDLE_CLOSE_MIN" \
    --chat-close-h "$FLEET_CHAT_CLOSE_H" --keep-hand-open "$FLEET_KEEP_HAND_OPEN" --browser-proc "$AGENT_BROWSER_PROC" \
    --browser-root "$AGENT_BROWSER_ROOT" --browser-idle-min "$AGENT_BROWSER_IDLE_MIN" --browser-cap "$AGENT_BROWSER_CAP" \
    --browser-grace-min "$AGENT_BROWSER_CAP_GRACE_MIN" "$1"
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

# close_self: this session's own verdict, from a fresh pass (CLOSE_SELF names it) and not the document, so a PR
# that merged a minute ago counts: `<verdict>: <why>`, then its blockers, one a line. Exit 0 only on now. The
# /wind-down auto check reads it; the holder runs it once close_self_ticked reads no now.
close_self() {
  local row rc=0
  row="$(pass_run close)" || rc=$?
  # No such session (2), or a source its row reads failed this pass (1, which the `after:` line says).
  [ "$rc" = 0 ] || { [ -z "$row" ] || printf '%s\n' "$row"; return "$rc"; }
  close_report "$row"
}

# sess_store <op> [flag value | word]... -> `fleet-sessions store <op>`, the Rust core (the fleet crate's src/sessions/):
# the git and forge helpers (repo_slug, forge_of, canonical_remote), the PR-queue reads (train_of, queued_in,
# queue_place, merge_queued, refused_wait), the PR store and its fills, the PRs a session or its items hold and the handed-on reads (lib/core.sh pass_store: prs_fill, pr_states and the rest), PR proof (pr_made_here), the landing read of an open PR (lib/core.sh pr_owner), the run ledger reads (lib/core.sh pass_store: runs_all, branch_runs, gate_ci, open_pr_ci), the shepherd ledger and labels (lib/state.sh ledger_store), the fact reads that call nothing back (lib/core.sh:
# activity_line, phases_word, store_tops), the pass's rows, each built in process from its sources to its bucket, fact and record (`store pass`, which runs `store collect` as its child), what `store pass` does with them, the tick included, and the state document's publish (src/sessions/driver/), the bucket classifier (lib/core.sh session_bucket), the gate, wait, wake and handoff reads (lib/core.sh live_wait and the wrappers below it), the views over the state document (lib/state.sh explain, close_view, list_view, close_self_held) and the close verdict over a row (lib/state.sh close_verdicts). The front serves it natively and never checks
# skew; its failure is the caller's (the unbuilt front: cargo build --release --locked --manifest-path
# .local/src/fleet/Cargo.toml). With SESS_EXEC set (pass_run) the call execs the program, so a signal sent to that shell reaches the pass. The pass cache dirs and the settings are shell variables, so each call carries them as flags.
# It is here, not in the entry, because fleet-close-diff evals this file alone to run close_verdicts.
sess_store() { ${SESS_EXEC:+exec} "$SESSIONS_BIN/fleet-sessions" store "$@"; }

# close_verdicts: rows (JSON) on stdin, each out with its `pct` and `close` (src/sessions/close.rs, the
# close flow in fleet-states.md), under the entry's thresholds and, with CLOSE_SELF, that session asking. The pass
# applies the same verdict in process (driver/mod.rs); close_self_held and fleet-close-diff call this.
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
# (the state document the holder's publish writes here each minute, the fleet crate's src/sessions/driver/publish.rs) through the one close chain, with this session as self. A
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
  # The subshell's EXIT trap takes it however the read ends. Not a RETURN trap: a traced test run (tests/run-bats.sh
  # FN_TRACE) owns that one (tests/lint.sh rule 8).
  local CACHE
  CACHE="$(mktemp -d)"
  (trap 'rm -rf "$CACHE"' EXIT; held_pr_now_read)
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

# list_view: the bare table (a row per session, grouped by bucket) from the state document, the one
# every view reads, so it costs no pass. On a worker the document is the lease holder's push (the fleet
# crate's src/sessions/driver/publish.rs). Its age is the first line; one older than FLEET_STATE_STALE_SECS,
# or none, exits 1 naming --fresh (a full pass) and the timer, and never runs a pass of its own.
list_view() {
  local worker=()
  # A worker runs no timer, and its own pass is blind (on_worker): only the lease holder's push helps.
  ! on_worker || worker=(--worker)
  sess_store list-view --state "$STATE_FILE" --stale "$("$SESSIONS_BIN/agent-core" state stale-secs)" --order "$BUCKET_ORDER" "${worker[@]}"
}
