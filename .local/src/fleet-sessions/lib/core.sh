# shellcheck shell=bash
# fleet-sessions lib/core.sh: Shared forge and git helpers (repo_slug, canonical_remote, forge_of, unreadable), the lease checks holds and lease_held, main (the subcommand dispatch), and the wrappers over the Rust per-session fact reads (panes, git, CI health, items, buckets, waits and the PR facts through pass_store).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# repo_slug <dir> -> the origin URL as a file-name-safe key (cache files, NIGHTLY ledger ids); `store repo-slug` is the Rust
# core (src/sessions/git.rs), and 1 for a directory with no origin. One answer per directory per pass: 736 calls of git
# and tr were a tenth of a pass's forks (2026-11-16), so a hit in the pass cache is read here, without the front.
repo_slug() {
  local url f="${CACHE:+$CACHE/slug_${1//\//%}}"
  if [ -n "$f" ] && [ -s "$f" ]; then IFS= read -r url < "$f"; printf '%s' "$url"; return; fi
  sess_store repo-slug --cache "${CACHE:-}" "$1"
}

# unreadable <name>: this pass could not read <name>, so the state document names it.
unreadable() { echo "$1" >> "$CACHE/unreadable"; }

# canonical_remote <dir> -> the git remote a checkout's default branch lives on: the Forgejo remote of a
# Forgejo-canonical repo (home-config: `forgejo`; its `origin` is the GitHub mirror, which trails a merge until
# the mirror runs), else origin. The Rust core (src/sessions/git.rs) applies agent-core's forge rule, the one
# agent-land shares.
canonical_remote() {
  local f="${CACHE:+$CACHE/canon_${1//\//%}}" r
  if [ -n "$f" ] && [ -s "$f" ]; then read -r r < "$f"; printf '%s\n' "${r%% *}"; return; fi
  sess_store canonical-remote --cache "${CACHE:-}" "$1"
}

# forge_of <dir> -> "<remote> HOST/OWNER/REPO" for a checkout that lands on Forgejo, else "origin". One answer per
# directory per pass, for canonical_remote and ledger_repo. A front that cannot run fails it, uncached, never reads as origin.
forge_of() {
  local f="${CACHE:+$CACHE/canon_${1//\//%}}"
  if [ -n "$f" ] && [ -s "$f" ]; then cat "$f"; return; fi
  sess_store forge-of --cache "${CACHE:-}" "$1"
}

# prof <step> <command...>: run the command; with FLEET_SESSIONS_PROFILE=<file>, append "<step>\t<wall ms>\t<cpu ms>"
# to that file, cpu being this shell's and its reaped children's user plus sys (prof_cpu, so no fork
# measures it). Off, it costs one test. fleet-state.service turns it on, and tick prints the sums (prof_summary).
# Why: the pass cost 66.7 s of CPU a minute (ar-6797) and nothing said which step spent it (ar-7540).
prof() {
  local __pstep=$1 __pw0 __pc0 __pc1 __prc=0
  shift
  [ -n "${FLEET_SESSIONS_PROFILE:-}" ] || { "$@"; return; }
  __pw0=${EPOCHREALTIME//[!0-9]/}
  prof_cpu __pc0
  "$@" || __prc=$?
  prof_cpu __pc1
  printf '%s\t%s\t%s\n' "$__pstep" $(( (${EPOCHREALTIME//[!0-9]/} - __pw0) / 1000 )) $(( __pc1 - __pc0 )) >> "$FLEET_SESSIONS_PROFILE"
  return "$__prc"
}

# prof_cpu <var>: set <var> to this shell's user and sys plus its reaped children's, in ms: utime, stime, cutime
# and cstime of /proc/$BASHPID/stat, read by a builtin, in clock ticks of 10 ms (USER_HZ, 100 on Linux). Never a
# $(...): a forked shell reads that fork's own, near zero. No file and no fork, since every tick profiles each step
# of each row (ar-8456).
prof_cpu() {
  local -n __pms=$1
  local __st
  local -a __f
  __pms=0
  read -r __st < "/proc/$BASHPID/stat" || return 0
  read -ra __f <<<"${__st##*) }"   # fields 3 on; the comm before ") " may hold a space
  __pms=$(( (__f[11] + __f[12] + __f[13] + __f[14]) * 10 ))
}

# prof_summary <profile file> <byte offset> <wall ms> <cpu ms> <verb> -> one line: the tick's wall and CPU time, then each
# step the profile recorded past <offset>, in the order it first ended, as <step> <wall>/<cpu> seconds summed over its
# runs, with xN for a step that ran N times (a per-row step, once per row). tick prints it to the journal.
prof_summary() {
  tail -c +"$(( $2 + 1 ))" "$1" 2>/dev/null | awk -F'\t' -v w="$3" -v c="$4" -v verb="$5" '
    NF == 3 { if (!($1 in n)) o[++k] = $1; n[$1]++; sw[$1] += $2; sc[$1] += $3 }
    END {
      printf "fleet-sessions: tick %s %.1fs wall %.1fs cpu; per step, wall/cpu s:", verb, w / 1000, c / 1000
      for (i = 1; i <= k; i++) { s = o[i]; printf " %s%s %.1f/%.1f", s, (n[s] > 1 ? "x" n[s] : ""), sw[s] / 1000, sc[s] / 1000 }
      print ""
    }'
}

# holds: the sibling fleet-shepherd's lease check, by path, so a test runs this checkout's.
holds() { "$SESSIONS_BIN/fleet-shepherd" holds; }

# lease_held: this machine holds the fleet lease, as it last read it (no network).
lease_held() { "${FLEET_LEASE:-fleet-lease}" held >/dev/null 2>&1; }

# usage: the header comment of the entry script, down to the Buckets paragraph.
usage() { sed -n '2,/^# Buckets:/{/^# Buckets:/!p}' "$0"; }

main() {
  # A verb's --help is the usage, before the verb reads its arguments: `escalate --help` died on
  # an unbound $2 in escalate (ar-9604). stages passes it on to fleet-stages.py, which has its own.
  if [ "${1:-}" != stages ]; then
    case "${2:-}" in -h|--help) usage; return ;; esac
  fi
  case "${1:-}" in
    # A ledger write is the shepherd acting: only the pass holding its lease may (fleet-shepherd holds).
    mark) holds || return; shift; mark "$@"; return ;;
    escalate) holds || return; shift; escalate "$@"; return ;;
    nudged) shift; nudged "${1:?sid}" "${2:?fact}"; return ;;
    label) shift; label "$@"; return ;;
    # The unit's ExecCondition gates the scheduled tick; this gates a hand run. The ledger is the
    # fleet's one copy (shepherd/ in the ~/.agent store) and fleet_sessions.prom a singleton: a hand
    # tick on razer-laptop wrote its rows over the holder's watch.state, logged every fleet-home
    # session gone, and the store merge stuck on it (2026-11-21, ar-3439).
    tick)
      lease_held ||
        { echo "fleet-sessions: tick skipped: this machine does not hold the fleet lease (fleet-lease status)" >&2; return 0; }
      tick; return ;;
    explain) shift; explain "$@"; return ;;
    stages) shift; python3 "$SESSIONS_BIN/../lib/fleet-stages.py" --log "$LEDGER/watch.log" --state "$STATE_FILE" "$@"; return ;;
    close)
      if [ "${2:-}" = --self ]; then
        CLOSE_SELF="$(resolve_sid "${3:-self}")" || return 2
        if on_worker; then close_self_held; return; fi
        close_self_ticked && return 0
      else shift; close_view "$@"; return; fi ;;
    "") list_view; return ;;
    -h|--help) usage; return ;;
  esac
  local rows t0
  [ "${1:-}" != --fresh ] || shift
  t0="$(date +%s)"
  pass; rows="$PASS_ROWS"
  case "${1:-}" in
    --json) [ -n "$rows" ] && json_rows <<<"$rows"; return 0 ;;
    --write) write_state "$t0" "$rows"; return ;;
    close) close_self "$rows"; return ;;
  esac
  local b
  for b in NIGHTLY CHECKOUT SHARED $BUCKET_ORDER; do
    awk -F'\t' -v b="$b" '$1 == b' <<<"$rows" | sort -t$'\t' -k2 | {
      first=1
      while IFS=$'\t' read -r _ target _ _ branch pr idle _ _ n reason _ _ _ dsp _ _ _ _ _ _ _ _ _ _ lbl _; do
        [ "$first" = 1 ] && { echo "$b"; first=0; }
        printf '  %-44s %-28s %-6s %4sm  %s%s%s%s\n' "${target#*/}" "$branch" "$pr" "$idle" "$reason" \
          "$([ "$n" = 1 ] && echo '  (nudged)')" "$([ "${dsp:--}" != - ] && echo "  [dispatch: $dsp]")" \
          "$([ "${lbl:--}" != - ] && echo "  [labels: $lbl]")"
      done
    }
  done
}

# The per-session fact reads are store ops (the fleet crate's src/sessions/: facts.rs, gitfacts.rs, health.rs and the
# PR reads, where each rule and its why live), one-line wrappers here under the names the other tools and the tests
# call. The pass reads them in process (src/sessions/collect/).

# main_state: main_runs JSON (any order) on stdin -> "workflow \t first_red_sha \t last_green_sha|- \t open_epoch|-"
# per workflow whose latest decided run failed (health.rs main_state: what decides a run, and its whys).
main_state() { sess_store main-state --partial "$FLEET_PARTIAL_RUNS" --stale-hours "$MAIN_STALE_HOURS"; }

# pr_stuck: every branch's main_runs JSON on stdin -> "workflow \t newest run id \t branches" per PR-only workflow no PR
# can start, read on its FLEET_PR_STUCK_RUNS most recent branches (health.rs pr_stuck, ar-9630).
pr_stuck() { sess_store pr-stuck --runs "$FLEET_PR_STUCK_RUNS" --stale-hours "$MAIN_STALE_HOURS"; }

# health_store <op> <args...>: a pass read with main health's rules as its own flags.
health_store() {
  local op="$1"; shift
  pass_store "$op" --partial "$FLEET_PARTIAL_RUNS" --stale-hours "$MAIN_STALE_HOURS" --deploy-probes "$FLEET_DEPLOY_PROBES" \
    --settle-min "$FLEET_NIGHTLY_SETTLE_MIN" --suspects-max "$FLEET_SUSPECTS_MAX" --pr-stuck-runs "$FLEET_PR_STUCK_RUNS" "$@"
}

# dirty_names <paths, one per line>: the first FLEET_DIRTY_NAMES for a reason, "+N more" past that, - for none (gitfacts.rs dirty_names).
dirty_names() { sess_store dirty-names -- "$FLEET_DIRTY_NAMES" "$1"; }

# pr_of_head <dir> <branch> [<head> <upstream branch> <own PR numbers>] -> prs_for's row for the PR that holds this clone's HEAD, or nothing (gitfacts.rs pr_of_head: the order and its why; <own>: `store own-prs`, space-separated).
pr_of_head() { pass_store pr-of-head "$1" "$2" "${3:-}" "${4:-}" "${5:-}"; }

# pr_for_head <dir> <branch> <ahead> [<head> <upstream branch> <own PR numbers>] -> the PR row git_facts reads (gitfacts.rs pr_for_head).
pr_for_head() { pass_store pr-for-head "$1" "$2" "$3" "${4:-}" "${5:-}" "${6:-}"; }

# pr_holding_head <dir> [<head>] -> prs_for's row for the oldest OPEN PR whose head holds HEAD, or nothing (gitfacts.rs pr_holding_head).
pr_holding_head() { pass_store pr-holding-head "$1" "${2:-}"; }

# merged_inpr <state> <ahead> <based> -> 1 when a HEAD past its PR head is still nothing new, else 0 (gitfacts.rs merged_inpr).
merged_inpr() { sess_store merged-inpr -- "$1" "$2" "$3"; }

# store_tops: read the stores' roots (":<root>:<root>:") into STORE_TOPS once, for the pass (collect).
store_tops() { [ -z "$STORE_TOPS" ] || return 0; STORE_TOPS="$(sess_store store-tops -- "$AGENT_STORE" "$NOTES_STORE")"; }

# activity_line <status> <open job> <doing> <dir|-> <branch> <head sha|-> <now epoch> -> what the session is doing now,
# for the ACTIVITY column on Sessions (nc-41): parked, testing, building, editing, waiting on <workflow> <N>m, red on
# <workflows>, gating, else the status word (health.rs activity: the order and what each reads).
activity_line() { pass_store activity --edit-re "$EDIT_TOOLS_RE" "$1" "$2" "$3" "$4" "$5" "$6" "$7"; }

# The row's item reads are store ops (src/sessions/items.rs, where each rule and its why live).
# row_plan <islugs: comma list or -> <started epoch> <fallback plan|-> -> the plan the row's phases are read from:
# the item's own ~/.claude/plans/<slug>.md, then that plan's one home in PLANS_STORE (ar-379, ar-3465).
row_plan() { sess_store row-plan --store "$PLANS_STORE" -- "$1" "$2" "${3:--}"; }

# phases_word <plan file|-> <in plan mode 0|1> <done> <total|-> -> session_bucket's <phases> word: -, missing, none or
# done/total (health.rs phases_word, ar-2368, ar-3918).
phases_word() { sess_store phases-word -- "$1" "$2" "$3" "$4"; }

# session_bucket <status> <plan: 1 when status is waiting on an ExitPlanMode approval, else 0> <asks> <heavy 0|1> <idle_min> <git 0|1> \
#                <dirty> <ahead> <pr#|-> <pr_state|-> <ci PASS|FAIL|NOSTART|PENDING|NONE|-> <head_in_pr 0|1> \
#                <main_red: workflows this session's merged PR is a suspect for, or -> \
#                <phases: - (no plan file) | missing (a recorded plan file that is nowhere) | none (no checklist) | done/total> <next phase|-> \
#                <conflicts: yes|no|- (merging the default branch in would conflict)> \
#                <open job: gate|queue|test|build|checkout|agent|human|jobs|none|hung|wait|ended|- (agent-panel's open_job, or a live gate/test/build process in the worktree or under its claude: live_wait; hung: self_wait, a shell waiting on itself; wait: self_wait, a tail --pid on another process or a gh event listen; ended: watched_gate, a pgrep loop on a gate that no longer runs; - unknown)> \
#                <dirty names: the first dirty paths, shown beside the count, or -> \
#                <landed: this session's own PRs ("#N,#M") when its transcript names a merged one,
#                 none open and every state known (a closed one was replaced or dropped), else
#                 the merged PR its done queue item recorded (a landing train's), or -;
#                 a session in the main checkout lands from worktrees, so its branch never has
#                 a PR of its own>
#                <item: the queue item this session worked, by its sessions: or session:, as
#                 own:<slug>[,<slug>...] while one runs here, moved:<slug> (<where>) once it is done,
#                 requeued or running in another session,
#                 review:<slug> pr <n|-> parked here in review (<n>, the item's PR, is handed off),
#                 handed:<slug> pr <n> when another open item names the open PR in its pr: or open_pr: or is its land step (handed.rs handed_item), handed:row:<id> pr <n>
#                 when the item was returned to its gated board row and the row names the PR (handed back), or ->
#                [<landing wait: "train #T", the open landing train the OPEN PR rides (train_of), "the landing queue" (queued_in),
#                 "slot holder #H", the PR whose slot refused it (slot_refuser), "lapsed train #T" when nothing lands
#                 that train (landing.rs train_lapse), the item's validate wait or "failed <validate slug>" (landing.rs pr_wait), or ->]
#                [<cron: yes when a recurring cron the session scheduled is still live (wakes.rs wake_facts), or ->]
#                [<merged PRs: work_blockers' 23rd, - here>]
#                [<carried: the live items its own running items filed (carried_by) and the open PRs they record (item_open_prs, "<repo>#<n>"), comma-separated, or ->]
#                [<detached: an idle session's gate, test or queue process (probes.rs detached_gate) runs detached: the session's next
#                 wake-up (wakes.rs wake_facts' wake, not tied to the gate's end), none when it has none, or - when no such process runs>]
#                [<landers: its own running items own_parked_pr stamped pr_owner: land (handoffs.rs item_landers), comma-separated, or ->]
#   -> "BUCKET reason"
# <git> is 1 in a repo, 0 outside one, gone when the cwd itself no longer exists (a reaped worktree).
# Who must act decides before whether the session is active: an ask waits on the human, and
# a PR that is otherwise ready but cannot merge wastes the wait, however busy the session is.
# Ready is green checks, or no checks and the session idle. A conflict on a red or running PR
# only rides along in the reason of its other bucket: resolving it before the PR is ready
# invites the next conflict and a fresh gate. On 2026-11-02 main's submodule pin moved
# several times and ~30 open PRs drew 55 conflict nudges in 6h, most of them not ready.
session_bucket() { bucket_store bucket "$@"; }

# The classifier is fleet-sessions' `store` bucket ops (src/sessions/bucket.rs), over session_bucket's arguments:
# session_finished <session_bucket's arguments> -> exit 0 when the work half of DONE holds; work_blockers <open ask ids,
# comma-separated> <session_bucket's arguments> -> every reason it does not, "; "-separated; handed_off <item> <pr>
# <dirty> <in_pr> [<job>] -> exit 0 when the open PR is another item's and nothing here is outside it.
bucket_store() {
  local op="$1"; shift
  sess_store "$op" --idle-min "$FLEET_IDLE_MIN" --stale-min "$FLEET_SHELL_STALE_MIN" --hung "$HUNG_REASON" \
    --ended "$ENDED_REASON" --canary "${CANARY_SLUG_RE:-}" -- "$@"
}
session_finished() { bucket_store finished "$@"; }
work_blockers() { bucket_store blockers "$@"; }
handed_off() { bucket_store handed-off "$@"; }

# The gate, wait, wake and handoff reads are fleet-sessions' `store` ops (src/sessions/waits.rs, tasks.rs, wakes.rs and
# handoffs.rs document each); these wrappers pass this pass's settings.
# live_wait <cwd> [<claude pid>] [<worker wait>] -> queue, gate, test, build or checkout when such a process runs, else nothing;
# the op reads the processes from this pass's /proc snapshot (PROC_SNAP; the pass's rows read theirs in process) or the worker's wait (probes.rs).
live_wait() { sess_store live-wait --gates "$FLEET_QUEUE_GATES" --conf "$FLEET_TIME_USE_CONF" --snap "${PROC_SNAP:-}" --wait "${3:-}" -- "$1" "${2:-0}"; }
# watched_gate <transcript> [<cwd>] -> queue or ended for an open pgrep loop on a FLEET_QUEUE_GATES gate, else nothing.
watched_gate() { sess_store watched-gate --gates "$FLEET_QUEUE_GATES" --cwd "${2:-}" -- "${1:--}"; }
# self_wait <claude pid> -> hung or wait for a tail --pid or gh event listen under that claude, else nothing.
self_wait() { sess_store self-wait -- "${1:-0}"; }
# resume_killed_gate <transcript> -> "<kind> <text>\t<minute>" when a resume killed a background gate or test.
resume_killed_gate() { sess_store resume-killed-gate --conf "$FLEET_TIME_USE_CONF" -- "${1:--}"; }
# pending_wakes <transcript> <claude start epoch|-> <now epoch> -> "<kind>\t<id>\t<at epoch|->" of each live wake, soonest first.
pending_wakes() { sess_store pending-wakes -- "${1:--}" "${2:--}" "${3:-}"; }
# wake_phrase: pending_wakes lines on stdin -> the soonest in words, or nothing.
wake_phrase() { sess_store wake-phrase; }
# carried_by <queue lines: q_row> <session id> <item_of's answer> <server:tmux session> -> the live items its own running items filed, or -.
carried_by() { sess_store carried-by -- "$2" "$3" "$4" <<<"$1"; }

# The PR facts per session. The reads are the Rust core's (src/sessions/: fills.rs the PR store and its fills,
# own_prs.rs the PRs a session or its items hold, handed.rs the handed-on reads, plan_items.rs the plan phases items hold, runs.rs the run ledger, landing.rs
# and prs.rs the landing reads), each with its whys there; these wrappers keep the names the tests call.

# pass_store <op> [--<flag> <value>...] <args...>: a pass read with the pass's caches and settings
# (src/sessions/pass.rs); leading flags are the op's own (health_store's rules, activity_line's --edit-re).
pass_store() {
  local op="$1" own=(); shift
  while [[ "${1:-}" == --?* ]]; do own+=("$1" "$2"); shift 2; done
  sess_store "$op" "${own[@]}" --cache "${CACHE:-}" --main-cache "${MAIN_CACHE:-}" --shard "${ROW_SHARD:-}" --sync "$SCHEDULES_SYNC" \
    --close-self "${CLOSE_SELF:-}" --gate-workflows "$FLEET_GATE_WORKFLOWS" --gate-steps "$FLEET_GATE_LINE_STEPS" \
    --train-branch "$FLEET_TRAIN_BRANCH" --slot-label "$FLEET_SLOT_LABEL" --queue-label "$FLEET_QUEUE_LABEL" \
    --urgent-label "$FLEET_URGENT_LABEL" --ci-lib "$SESSIONS_BIN/../lib/pr-ci.sh" \
    --map "${SO_PROJECT_MAP:-$HOME/.config/shared-hooks/project-map.json}" --panel-lib "$SESSIONS_BIN/../lib/fleet-worker-panel.sh" \
    --ttl "$FLEET_MAIN_TTL" --base-ttl "$FLEET_BASE_TTL" --idle-min "$FLEET_GREEN_IDLE_MIN" \
    --gated-re "${BOARD_GATED_RE:?plan-phases.sh is not sourced}" -- "$@"
}

# FLEET_GREEN_IDLE_MIN: minutes a green PR out of the merge queue may sit untouched and still carry its item (item_open_prs).
: "${FLEET_GREEN_IDLE_MIN:=240}"   # mechanism: a landing touches its PR inside the hour (agent-land edits the body, a train merges it); 4h is past any live one
[[ "$FLEET_GREEN_IDLE_MIN" =~ ^[0-9]+$ ]] || FLEET_GREEN_IDLE_MIN=240

# prs_key <dir> -> the pass cache file of <dir>'s PRs (prs_for, train_of, queued_in, queue_place). It names the
# forge remote as well as origin: clones of one origin URL may not land on one forge.
prs_key() {
  local slug
  slug="$(repo_slug "$1")" || return 1
  printf '%s\n' "$CACHE/${slug}_$(canonical_remote "$1")"
}

# prs_fill <dir> <key>: fill <key> (prs_key) and the store files beside it once a pass, printing nothing; a failed
# read blinds the row (fills.rs prs_fill). A filled key skips the call.
prs_fill() {
  if [ -e "$2" ] && [ ! -e "$2.failed" ]; then return 0; fi
  pass_store prs-fill "$1" "$2"
}

# prs_for <dir> -> the PR store rows of <dir>'s repo (the rows prs_fill writes to its key), or nothing.
prs_for() {
  local key
  key="$(prs_key "$1")" || return 0
  prs_fill "$1" "$key"
  cat "$key"
}

# train_of <dir> <pr> <head oid> -> the number of the open landing train (FLEET_TRAIN_BRANCH) that names PR
# #<pr> and whose head holds <head oid>, or nothing. The read: prs.rs train_of.
train_of() {
  local key
  key="$(prs_key "$1")" || return 0
  prs_fill "$1" "$key"
  sess_store train-of --key "$key" --dir "$1" "$2" "$3"
}

# queued_in <dir> <pr> -> true when PR #<pr> of <dir>'s repo carries FLEET_QUEUE_LABEL in the PR store.
queued_in() {
  local key
  key="$(prs_key "$1")" || return 1
  prs_fill "$1" "$key"
  sess_store queued-in --key "$key" "$2"
}

# merge_queued <dir> <pr> -> true when PR #<pr> of <dir>'s repo sat in GitHub's merge queue at the PR store's last sync.
merge_queued() {
  local key
  key="$(prs_key "$1")" || return 1
  prs_fill "$1" "$key"
  sess_store merge-queued --key "$key" "$2"
}

# queue_place <dir> <pr> -> where PR #<pr> stands for the landing slot. The read: prs.rs queue_place.
queue_place() {
  local key
  key="$(prs_key "$1")" && prs_fill "$1" "$key"
  sess_store queue-place --key "$key" "$2"
}

# board_feed -> `notes board --json`, read once a pass ($CACHE/board.json); empty when the board cannot be read.
board_feed() { pass_store board-feed; }

# gated_row_owner <project:id> <owner/repo, lowercased> <pr> -> row:<id> when that board row is open, waits on a gate
# (BOARD_GATED_RE) and names the PR, else nothing (ar-8167). The read: handed.rs gated_row_owner.
gated_row_owner() { pass_store gated-row-owner "${1:-}" "${2:-}" "${3:-}"; }

# runs_all <dir> -> the file holding every branch's runs of the repo <dir> lands on, filled once a pass; rc 1 for no origin.
runs_all() { pass_store runs-all "$@"; }

# branch_runs <dir> <branch> -> <branch>'s main_runs in the repo <dir> lands on: rc 1 (row blind) for a ledger that
# cannot answer for the repo, rc 4 for one down for every repo. The read: runs.rs branch_runs.
branch_runs() { pass_store branch-runs "$@"; }

# gate_ci <dir> <PR head branch> <head_oid> <ci> [<red job ids>] [<shell job>] -> <ci> with the branch's dispatched
# gate runs folded in. The read: runs.rs gate_ci.
gate_ci() { pass_store gate-ci "$@"; }

# open_pr_ci <dir> <PR head branch> <pr> <head oid> <store ci> <red job ids> <shell job> [<chain>] -> an open PR's ci,
# with the slot holder that refused it in <prs_key>.refused for landing.rs pr_wait. The read: runs.rs open_pr_ci.
open_pr_ci() { pass_store open-pr-ci "$@"; }

# pr_made_here <dir> <N> <branch> <the session's PRs JSON (own_prs.rs transcript_prs)> <transcript> <plan|-> [<other plans>] -> true when this session
# made PR #N of <dir>'s repo (ar-492). The read: proof.rs.
pr_made_here() { sess_store pr-made-here -- "$@"; }

# pr_states <owner/repo or host/owner/repo> -> the repo's PRs as a JSON array of {number, state, mergedAt}; rc 1 for a
# repo the store cannot answer for. The read: own_prs.rs pr_states.
pr_states() { pass_store pr-states "$1"; }

# inflight_done: the done items of this pass whose recorded PRs include one still OPEN, one JSON line each, read once
# a run (ar-1429). The read: own_prs.rs inflight_done.
inflight_done() { pass_store inflight-done; }

# refused_wait <dir> <pr> -> the slot holder open_pr_ci found PR #<pr> waiting on this pass, or nothing.
refused_wait() {
  local key
  key="$(prs_key "$1")" || return 0
  [ -f "$key.refused" ] || return 0
  sess_store refused-wait --key "$key" "$2"
}

# pr_owner <queue lines: q_row> <clone|-> <sibling repo|-> <pr> [<session id> <server:tmux session> [<fields: pr, '' for
# none> [<own slugs, comma list|->]]] -> the slug of the first open item whose pr: or open_pr: lists the PR (fields not empty) or that is a land step
# of it, else nothing. The read: handed.rs pr_owner, by owners.rs owns_pr.
pr_owner() { sess_store pr-owner --fields "${7-pr}" -- "${2:--}" "${3:--}" "${4:-}" "${8:--}" "${5:-}" "${6:-}" <<<"$1"; }

# superseded_here <queue lines: q_row> <slug> <clone> <ahead paths> <head epoch> -> exit 0 when the item that moved on
# from this session landed the work this branch only drafts (ar-5157). The read: handed.rs superseded_here.
superseded_here() { pass_store superseded-here "$2" "$3" "$4" "${5:-}" <<<"$1"; }

# item_open_prs <queue lines: q_row> <own item slugs, comma list> -> the comma list of "<repo>#<n>" of the open PRs,
# CI not red, recorded on those running items, or - (ar-3580, ar-9777). The read: own_prs.rs item_open_prs.
item_open_prs() { pass_store item-open-prs "$2" <<<"$1"; }

