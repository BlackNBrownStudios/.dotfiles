# shellcheck shell=bash
# fleet-sessions lib/core.sh: Shared forge and git helpers (repo_slug, canonical_remote, forge_of, default_base, fetch_once, unreadable, blind_row), the lease checks holds and lease_held, main (the subcommand dispatch), and the wrappers over the Rust per-session fact reads (asks, panes, git, main health, items, buckets, waits and the PR facts through pass_store).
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

# blind_row: the row collect is building read a source that failed, on this call or earlier in the
# pass, so tick keeps that row's last cells (keep_blind). Every read of a failed source calls it.
# Its mark is the row's shard's (collect_shard sets ROW_SHARD), as each shard builds its own row.
blind_row() { : > "$CACHE/blind_row${ROW_SHARD:-}"; }

# pass_fill <file> <command...>: fill a pass cache with <command>'s stdout, or nothing when it fails, unless <file> exists,
# under a lock (.<file>.lock: no glob of the cache reads it) and checked again under it, so of the row shards that miss
# it at once (collect_shards) one fills it and the rest wait and read it. The output lands by mv, so a reader that sees
# <file> sees the whole fill and any side file <command> wrote. fd 9 is closed for <command>, so a process it leaves
# running (an ssh ControlPersist master) does not hold the lock. Nested fills of other files stack.
pass_fill() {
  local f=$1 t; shift
  [ -e "$f" ] && return 0
  t="$f.$BASHPID"   # expanded here: an external command's redirection expands in its own process
  { flock 9; [ -e "$f" ] || { "$@" > "$t" 9>&- || : > "$t"; mv -f "$t" "$f"; }; } 9>"${f%/*}/.${f##*/}.lock"
}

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

# default_base <dir> -> <canonical remote>/<default branch>, kept in MAIN_CACHE for FLEET_BASE_TTL across passes
# (`store default-base`, src/sessions/git.rs: GitHub's answer wins, merge_proof_branch is the offline fallback).
default_base() {
  sess_store default-base --cache "${CACHE:-}" --main-cache "$MAIN_CACHE" --ttl "$FLEET_BASE_TTL" \
    --lib "$SESSIONS_BIN/../lib/agent-merge-proof.sh" "$1"
}

# fetch_once <dir>: with FLEET_FETCH=1 (tick sets it), fetch the canonical remote once per repo per pass,
# so behind and conflicts are measured against the remote tip, not the last manual fetch.
# Worktrees of one repo share its refs, so one fetch covers them all.
fetch_once() {
  sess_store fetch-once --cache "${CACHE:-}" "$1"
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
# PR reads, where each rule and its why live), one-line wrappers here under the names collect, the other tools and the
# tests call. The reads that run outside programs or hold per-pass state stay in collect.sh until it is ported.

# asks_store <op> [flag value]... [-- word...] -> sess_store <op> over the pending asks, as collect read them once
# for its whole pass (PENDING_ASKS; the store keeps every ask ever filed), else read now.
asks_store() { local op="$1"; shift; sess_store "$op" --pending <(printf '%s\n' "${PENDING_ASKS-$(pending_asks)}") "$@"; }

# pending_asks -> "<claude session>\t<ask id>\t<parked_until while parked>" per pending ask and owner line; 1 when
# the store cannot be read, and collect marks its pass blind.
pending_asks() { sess_store pending-asks --root "$ASK_ROOT"; }

# asks_for <claude session id> -> the ids of the pending asks it owns, one per line.
asks_for() { asks_store asks-for -- "$1"; }

# item_asks <live items, jsonl> <item_of's answer> <this session id> <panel rows, jsonl> -> the pending asks
# the item's earlier sessions filed, skipping one a panel row shows live (ar-4650).
item_asks() { asks_store item-asks --panel <(printf '%s\n' "${4:-}") -- "${2:-}" "${3:-}" <<<"$1"; }

# held_asks <live items, jsonl> <item_of's answer> -> the pending asks an item running here holds by an ask: tag (ar-5878).
held_asks() { asks_store held-asks -- "$2" <<<"$1"; }

# handed_asks <qheld: "<ask id>\t<the holding item's sessions>" lines> <this session id> -> the asks a live item
# took over from this session (ar-764), but one it joined after its poster without running the holder.
handed_asks() { asks_store handed-asks -- "$2" <<<"$1"; }

# parked_of <ask ids, comma-separated> -> how many of them pending_asks reads as parked.
parked_of() { asks_store parked-of -- "$1"; }

# heavy_panes -> the panes (<server>/<pane id>) fleet-assess names as holding a heavy process, one per line (ar-290).
heavy_panes() { sess_store heavy-panes --assess "$(command -v fleet-assess || echo "$SESSIONS_BIN/fleet-assess")"; }

# restored_panes <agent-panel rows> -> "<server>/<pane id> <epoch>" of each pane fleet-dispatch restore reopened.
restored_panes() { sess_store restored-panes <<<"$1"; }

# quiet_before <restored_panes lines> <host> <server>/<pane id> <since epoch> -> quiet_before_min, or - (ar-4141).
quiet_before() { sess_store quiet-before -- "$2" "$3" "$4" <<<"$1"; }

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

# main_health <dir> -> "RED \t <detail> \t <red sha>", "OK" or "UNKNOWN \t - \t -", cached per repo per pass in main_<slug>
# with its suspects in blame_<slug> and the repo's pr_stuck rows in prstuck_<slug>; an UNKNOWN marks the row blind
# (health.rs main_health: the cache line's fields, the settle epoch, ar-7198).
main_health() { health_store main-health "$1"; }

# main_blame <dir> <PR> -> the red workflows of <dir>'s main whose suspects name <PR>, comma-joined; rc 1 for none (ar-3985).
main_blame() { health_store main-blame "$1" "$2"; }

# dirty_names <paths, one per line>: the first FLEET_DIRTY_NAMES for a reason, "+N more" past that, - for none (gitfacts.rs dirty_names).
dirty_names() { sess_store dirty-names -- "$FLEET_DIRTY_NAMES" "$1"; }

# off_default_checkouts -> each checkout stow deploys that is not on its default branch, one per line (gitfacts.rs off_default_checkouts).
off_default_checkouts() { pass_store off-default-checkouts "$PUB" "$PRIV"; }

# pr_of_head <dir> <branch> [<head> <upstream branch> <own PR numbers>] -> prs_for's row for the PR that holds this clone's HEAD, or nothing (gitfacts.rs pr_of_head: the order and its why; <own>: `store own-prs`, space-separated).
pr_of_head() { pass_store pr-of-head "$1" "$2" "${3:-}" "${4:-}" "${5:-}"; }

# pr_for_head <dir> <branch> <ahead> [<head> <upstream branch> <own PR numbers>] -> the PR row git_facts reads (gitfacts.rs pr_for_head).
pr_for_head() { pass_store pr-for-head "$1" "$2" "$3" "${4:-}" "${5:-}" "${6:-}"; }

# pr_holding_head <dir> [<head>] -> prs_for's row for the oldest OPEN PR whose head holds HEAD, or nothing (gitfacts.rs pr_holding_head).
pr_holding_head() { pass_store pr-holding-head "$1" "${2:-}"; }

# merged_inpr <state> <ahead> <based> -> 1 when a HEAD past its PR head is still nothing new, else 0 (gitfacts.rs merged_inpr).
merged_inpr() { sess_store merged-inpr -- "$1" "$2" "$3"; }

# git_facts <dir> [<edited> <shell job> <chain> <foreign> <own PR numbers>] -> one session's facts as the session_bucket arguments after
# status/plan/asks/heavy/idle: "git dirty ahead pr state ci in_pr branch behind conflicts fork oid names" (gitfacts.rs git_facts).
git_facts() { store_tops; pass_store git-facts "$1" "${2:-}" "${3:--}" "${4:-}" "${5:-}" "${6:-}" "$STORE_TOPS" "$FLEET_DIRTY_NAMES"; }

# worker_clone <main checkout> <origin url> -> this machine's clone of the repo a worker's checkout is in, or nothing (gitfacts.rs worker_clone).
worker_clone() { sess_store worker-clone -- "$1" "$2"; }

# worker_git_facts <worker row> <clone here|-> <shell job> [<chain> <own PR numbers>] -> git_facts' line for a session on a fleet worker (gitfacts.rs worker_git_facts).
worker_git_facts() { pass_store worker-git-facts "$2" "${3:--}" "${4:-}" "${5:-}" "$FLEET_DIRTY_NAMES" <<<"$1"; }

# activity_line <status> <open job> <doing> <dir|-> <branch> <head sha|-> <now epoch> -> what the session is doing now,
# for the ACTIVITY column on Sessions (nc-41): parked, testing, building, editing, waiting on <workflow> <N>m, red on
# <workflows>, gating, else the status word (health.rs activity: the order and what each reads).
activity_line() { pass_store activity --edit-re "$EDIT_TOOLS_RE" "$1" "$2" "$3" "$4" "$5" "$6" "$7"; }

# parked_lines <agent-panel lines> -> one agent-panel-shaped line, status parked, per park ledger in PARKED_DIR
# whose place no live claude holds again, unless its tmux pane is gone (park_pane_gone in facts.rs).
parked_lines() { sess_store parked-lines --dir "$PARKED_DIR" <<<"$1"; }

# The row's item reads are store ops (src/sessions/items.rs, where each rule and its why live).
# item_of <qitems> <session id> <[host@]server:tmux session> <claudes in that tmux session> <claude start epoch|-> ->
# own:<slug>[,<slug>...], review:<slug> pr <n|->, moved:<slug> moved on (<where>), or - (ar-5878, ar-8936).
item_of() { sess_store item-of --host "${FLEET_HOST:-}" -- "$2" "$3" "$4" "$5" <<<"$1"; }

# row_plan <islugs: comma list or -> <started epoch> <fallback plan|-> -> the plan the row's phases are read from:
# the item's own ~/.claude/plans/<slug>.md, then that plan's one home in PLANS_STORE (ar-379, ar-3465).
row_plan() { sess_store row-plan --store "$PLANS_STORE" -- "$1" "$2" "${3:--}"; }

# own_slugs <item_of's answer> -> the comma list of slugs it joined to this session (own:a,b running here), else nothing;
# they hold no plan phase (health.rs own_slugs, ar-475).
own_slugs() { sess_store own-slugs -- "$1"; }

# chain_hold <queue lines: q_row> <comma list of item slugs> <item_of's relation> -> the open `after:` item of
# another session that holds the row's PR, else nothing (ar-4314, ar-4420).
chain_hold() { sess_store chain-hold -- "${2:-}" "${3:-}" <<<"$1"; }

# dispatch_tag <collect's items> <item_of's relation> <its comma list of slugs> -> [dispatch:] tag, else - (ar-860).
dispatch_tag() { sess_store dispatch-tag -- "$2" "$3" <<<"$1"; }

# handoff_of <collect's qhand> <item_of's answer> -> "<ask id>\t<doc>" when a doc+ask item handed its work over, else nothing.
handoff_of() { sess_store handoff-of --asks "$ASK_ROOT" -- "$2" <<<"$1"; }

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
#                 handed:<slug> pr <n> when another open item names the open PR in its pr: or open_pr: or is its land step (handed_item), handed:row:<id> pr <n>
#                 when the item was returned to its gated board row and the row names the PR (handed back), or ->
#                [<landing wait: "train #T", the open landing train the OPEN PR rides (train_of), "the landing queue" (queued_in),
#                 "slot holder #H", the PR whose slot refused it (slot_refuser), "lapsed train #T" when nothing lands
#                 that train (train_lapse), the item's validate wait or "failed <validate slug>" (pr_wait), or ->]
#                [<cron: yes when a recurring cron the session scheduled is still live (wake_facts), or ->]
#                [<merged PRs: work_blockers' 23rd, - here>]
#                [<carried: the live items its own running items filed (carried_by) and the open PRs they record (item_open_prs, "<repo>#<n>"), comma-separated, or ->]
#                [<detached: an idle session's gate, test or queue process (detached_gate) runs detached: the session's next
#                 wake-up (wake_facts' wake, not tied to the gate's end), none when it has none, or - when no such process runs>]
#                [<landers: its own running items own_parked_pr stamped pr_owner: land (item_landers), comma-separated, or ->]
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
# <dirty> <in_pr> [<job>] -> exit 0 when the open PR is another item's and nothing here is outside it; canary_open
# <item> -> the slug of a canary item still running for this session, else nothing.
bucket_store() {
  local op="$1"; shift
  sess_store "$op" --idle-min "$FLEET_IDLE_MIN" --stale-min "$FLEET_SHELL_STALE_MIN" --hung "$HUNG_REASON" \
    --ended "$ENDED_REASON" --canary "${CANARY_SLUG_RE:-}" -- "$@"
}
session_finished() { bucket_store finished "$@"; }
work_blockers() { bucket_store blockers "$@"; }
handed_off() { bucket_store handed-off "$@"; }
canary_open() { bucket_store canary-open "$1"; }

# The gate, wait, wake and handoff reads are fleet-sessions' `store` ops (src/sessions/waits.rs, tasks.rs, wakes.rs and
# handoffs.rs document each); these wrappers pass this pass's settings.
# proc_lines <cwd> [<claude pid>] [<worker wait>] -> wp_procs' pick from this pass's snapshot (collect sets PROC_SNAP, so a
# pass reads /proc once), the processes the store's live-wait and queue-procs read; nothing for a worker's row, whose
# procs come in <worker wait>. Callers capture it before the store starts: a live read in a pipe could list the store.
proc_lines() { [ -n "${3:-}" ] || wp_procs "${PROC_SNAP:-}" "$1" "${2:-0}"; }
# live_wait <cwd> [<claude pid>] [<worker wait>] -> queue, gate, test, build or checkout when such a process runs, else nothing.
live_wait() { local p; p="$(proc_lines "$@")"; sess_store live-wait --gates "$FLEET_QUEUE_GATES" --conf "$FLEET_TIME_USE_CONF" --wait "${3:-}" <<<"$p"; }
# watched_gate <transcript> [<cwd>] -> queue or ended for an open pgrep loop on a FLEET_QUEUE_GATES gate, else nothing.
watched_gate() { sess_store watched-gate --gates "$FLEET_QUEUE_GATES" --cwd "${2:-}" -- "${1:--}"; }
# self_wait <claude pid> -> hung or wait for a tail --pid or gh event listen under that claude, else nothing.
self_wait() { sess_store self-wait -- "${1:-0}"; }
# open_tasks <transcript> -> "<tool_use id><TAB><output file>" of each open background Bash task.
open_tasks() { sess_store open-tasks -- "${1:--}"; }
# open_outputs <transcript> -> the output file of each open background task that runs a time-use.conf gate or test.
open_outputs() { sess_store open-outputs --conf "$FLEET_TIME_USE_CONF" -- "${1:--}"; }
# resume_killed_gate <transcript> -> "<kind> <text>\t<minute>" when a resume killed a background gate or test.
resume_killed_gate() { sess_store resume-killed-gate --conf "$FLEET_TIME_USE_CONF" -- "${1:--}"; }
# pending_wakes <transcript> <claude start epoch|-> <now epoch> -> "<kind>\t<id>\t<at epoch|->" of each live wake, soonest first.
pending_wakes() { sess_store pending-wakes -- "${1:--}" "${2:--}" "${3:-}"; }
# wake_phrase: pending_wakes lines on stdin -> the soonest in words, or nothing.
wake_phrase() { sess_store wake-phrase; }
# wake_facts <transcript> <claude start epoch|-> <now epoch> <idle min> <phases> <done> <total> <phase queue> -> "<wake|->\t<cron yes|->".
wake_facts() { sess_store wake-facts --idle-min "$FLEET_IDLE_MIN" -- "${1:--}" "${2:--}" "${3:-}" "${4:-0}" "${5:--}" "${6:-0}" "${7:-0}" "${8:--}"; }
# carried_by <queue lines: q_row> <session id> <item_of's answer> <server:tmux session> -> the live items its own running items filed, or -.
carried_by() { sess_store carried-by -- "$2" "$3" "$4" <<<"$1"; }
# item_landers <queue lines: q_row> <own item slugs, comma list> -> those running items stamped pr_owner: land, or -.
item_landers() { sess_store item-landers -- "$2" <<<"$1"; }

# The PR facts per session. The reads are the Rust core's (src/sessions/: fills.rs the PR store and its fills,
# own_prs.rs the PRs a session or its items hold, handed.rs the handed-on reads, plan_items.rs the plan phases items hold, runs.rs the run ledger, landing.rs
# and prs.rs the landing reads), each with its whys there; these wrappers keep the names collect and the tests call.

# pass_store <op> [--<flag> <value>...] <args...>: a pass read with the pass's caches and settings
# (src/sessions/pass.rs); leading flags are the op's own (health_store's rules, activity_line's --edit-re).
pass_store() {
  local op="$1" own=(); shift
  while [[ "${1:-}" == --?* ]]; do own+=("$1" "$2"); shift 2; done
  sess_store "$op" "${own[@]}" --cache "${CACHE:-}" --main-cache "${MAIN_CACHE:-}" --shard "${ROW_SHARD:-}" --sync "$SCHEDULES_SYNC" \
    --close-self "${CLOSE_SELF:-}" --gate-workflows "$FLEET_GATE_WORKFLOWS" --gate-steps "$FLEET_GATE_LINE_STEPS" \
    --train-branch "$FLEET_TRAIN_BRANCH" --slot-label "$FLEET_SLOT_LABEL" --queue-label "$FLEET_QUEUE_LABEL" \
    --urgent-label "$FLEET_URGENT_LABEL" --ci-lib "$SESSIONS_BIN/../lib/pr-ci.sh" \
    --so-lib "$SESSIONS_BIN/../lib/session-outcomes.sh" --map "${SO_PROJECT_MAP:-$HOME/.config/shared-hooks/project-map.json}" \
    --merge-lib "$SESSIONS_BIN/../lib/agent-merge-proof.sh" --panel-lib "$SESSIONS_BIN/../lib/fleet-worker-panel.sh" \
    --ttl "$FLEET_MAIN_TTL" --base-ttl "$FLEET_BASE_TTL" --idle-min "$FLEET_GREEN_IDLE_MIN" \
    --gated-re "${BOARD_GATED_RE:?plan-phases.sh is not sourced}" -- "$@"
}

# FLEET_GREEN_IDLE_MIN: minutes a green PR out of the merge queue may sit untouched and still carry its item (item_open_prs).
: "${FLEET_GREEN_IDLE_MIN:=240}"   # mechanism: a landing touches its PR inside the hour (agent-land edits the body, a train merges it); 4h is past any live one
[[ "$FLEET_GREEN_IDLE_MIN" =~ ^[0-9]+$ ]] || FLEET_GREEN_IDLE_MIN=240

# prs_key <dir> -> the pass cache file of <dir>'s PRs (prs_for, train_of, queued_in, landing_of). It names the
# forge remote as well as origin: clones of one origin URL may not land on one forge.
prs_key() {
  local slug
  slug="$(repo_slug "$1")" || return 1
  printf '%s\n' "$CACHE/${slug}_$(canonical_remote "$1")"
}

# repo_prs <store key> -> the store's PR list of that repo with checks, read once a pass; its exit code is the store's
# (3 for a repo it does not list). The read: fills.rs repo_prs.
repo_prs() { pass_store repo-prs "$1"; }

# prs_prefetch: every repo's PR list in one store read, so a pass makes one call, not one per repo (fills.rs).
prs_prefetch() { pass_store prs-prefetch; }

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

# train_lapse <wait_on> <land_wait> <host> <queue gate minutes> <open job> <dir> -> <wait_on>, or "lapsed <wait_on>" for
# a train wait with no gate of the session's own and nobody landing the train (ar-5089). The read: landing.rs train_lapse.
train_lapse() {
  [[ "$1" == "train #"* ]] || { printf '%s\n' "$1"; return 0; }
  local key=""
  key="$(prs_key "$6" 2>/dev/null)" || key=""
  sess_store train-lapse --key "$key" --drivers "$FLEET_TRAIN_DRIVERS" -- "$@"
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

# landing_of <dir> <repo|-> -> "<depth>\t<slot>" of the landing line a gate waits in, each "-" when the store cannot say;
# <repo> when the gate lands in a repo other than the checkout's (ar-10111). The read: fills.rs landing_of.
landing_of() { pass_store landing-of "$1" "${2:--}"; }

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

# pr_item <dir> <pr> -> the slug on the first `Item:` line of PR #<pr>'s body, as the PR store reads it, or "-" (ar-8844).
pr_item() {
  local key
  if [ "$2" != - ] && key="$(prs_key "$1")"; then
    prs_fill "$1" "$key"
    sess_store pr-item --key "$key" "$2"
  else echo -; fi
}

# critical_of <wait_on> <item row> <dir> <pr> -> "<rows> TAB <place>", or "- TAB -": the board rows a PR held by the
# landing slot keeps waiting (ar-3761). The read: landing.rs critical_of, over the pass's one board read.
critical_of() {
  { [ -z "$1" ] || [ "$2" = - ]; } && { printf -- '-\t-\n'; return 0; }
  local key=""
  key="$(prs_key "$3")" || key=""   # a set land_wait means pr_wait filled this store this pass
  sess_store critical-of --cache "$CACHE" --key "$key" -- "$1" "$2" "$4"
}

# runs_all <dir> -> the file holding every branch's runs of the repo <dir> lands on, filled once a pass; rc 1 for no origin.
runs_all() { pass_store runs-all "$@"; }

# branch_runs <dir> <branch> -> <branch>'s main_runs in the repo <dir> lands on: rc 1 (row blind) for a ledger that
# cannot answer for the repo, rc 4 for one down for every repo. The read: runs.rs branch_runs.
branch_runs() { pass_store branch-runs "$@"; }

# gate_ci <dir> <PR head branch> <head_oid> <ci> [<red job ids>] [<shell job>] -> <ci> with the branch's dispatched
# gate runs folded in. The read: runs.rs gate_ci.
gate_ci() { pass_store gate-ci "$@"; }

# open_pr_ci <dir> <PR head branch> <pr> <head oid> <store ci> <red job ids> <shell job> [<chain>] -> an open PR's ci,
# with the slot holder that refused it in <prs_key>.refused for pr_wait. The read: runs.rs open_pr_ci.
open_pr_ci() { pass_store open-pr-ci "$@"; }

# pr_made_here <dir> <N> <branch> <session_prs JSON> <transcript> <plan|-> [<other plans>] -> true when this session
# made PR #N of <dir>'s repo (ar-492). The read: proof.rs.
pr_made_here() { sess_store pr-made-here -- "$@"; }

# landed_named <"#N,#M" | -> <plan files...> -> the PRs of that list that a plan's ## Phases section names, else -.
landed_named() { sess_store landed-named -- "$@"; }

# sibling_pr <dir> <session_prs JSON> -> "repo \t number \t ci \t head_oid" for the last OPEN PR this session opened in
# a repo other than <dir>'s, or nothing (ar-349). The read: own_prs.rs sibling_pr.
sibling_pr() { pass_store sibling-pr "$1" "$2"; }

# pr_states <owner/repo or host/owner/repo> -> the repo's PRs as a JSON array of {number, state, mergedAt}; rc 1 for a
# repo the store cannot answer for. The read: own_prs.rs pr_states.
pr_states() { pass_store pr-states "$1"; }

# inflight_done: the done items of this pass whose recorded PRs include one still OPEN, one JSON line each, read once
# a run (ar-1429). The read: own_prs.rs inflight_done.
inflight_done() { pass_store inflight-done; }

# merged_prs <session_prs json> -> "#7,#9" for the PRs that merged, "-" for none (work_blockers' 23rd argument).
merged_prs() { sess_store merged-prs <<<"$1"; }

# prs_cell: session_prs output on stdin -> "<merged>/<total>", with a ? while any state is unknown, or - with no PRs.
prs_cell() { sess_store prs-cell; }

# refused_wait <dir> <pr> -> the slot holder open_pr_ci found PR #<pr> waiting on this pass, or nothing.
refused_wait() {
  local key
  key="$(prs_key "$1")" || return 0
  [ -f "$key.refused" ] || return 0
  sess_store refused-wait --key "$key" "$2"
}

# pr_not_here <host> <state> <queue lines: q_row> <item slugs, comma list|-> <pr_made_here's arguments...> -> true when
# the row's branch PR is not this session's work (ar-5260). The read: landing.rs pr_not_here.
pr_not_here() { sess_store pr-not-here -- "$1" "$2" "$4" "${@:5}" <<<"$3"; }

# pr_wait <git> <pr state> <sibling repo> <clone> <ci> <pr> <head oid> <chain> [<queue lines: q_row> <item slugs> <base
# health>] -> two lines: the landing-slot wait, then the wait the bucket reads (empty when none). The read: landing.rs
# pr_wait. An open PR here was read by pr_of_head or pr_holding_head, so its fill is a pass-cache hit.
pr_wait() {
  [ "$1" = 1 ] && [ "$2" = OPEN ] && [ "$3" = - ] || { printf '\n\n'; return 0; }
  local key=""
  if [ "$4" != - ] && key="$(prs_key "$4")"; then prs_fill "$4" "$key"; fi
  sess_store pr-wait --key "$key" --queue-label "$FLEET_QUEUE_LABEL" --cache "${CACHE:-}" --main-cache "$MAIN_CACHE" \
    --ttl "$FLEET_BASE_TTL" --lib "$SESSIONS_BIN/../lib/agent-merge-proof.sh" -- "${@:1:8}" "${10:--}" "${11:--}" <<<"${9:-}"
}

# handed_item <item_of's answer> <its relation> <pr state> <queue lines: q_row> <clone|-> <sibling repo|-> <pr> <dirty>
# <in_pr> <job> <session id> <server:tmux session> [<the item's board row, project:id|->] -> handed:<slug> pr <n> or
# handed:row:<id> pr <n> when an open item or the item's gated board row owns the open PR, else the answer
# (ar-5184, ar-9523, ar-8167). The read: handed.rs handed_item.
handed_item() {
  pass_store handed-item "$1" "$2" "$3" "${5:-}" "${6:-}" "${7:-}" "${8:-}" "${9:-}" "${10:-}" "${11:-}" "${12:-}" \
    "${13:--}" <<<"$4"
}

# pr_owner <queue lines: q_row> <clone|-> <sibling repo|-> <pr> [<session id> <server:tmux session> [<fields: pr, '' for
# none> [<own slugs, comma list|->]]] -> the slug of the first open item whose pr: (the given fields, e.g. "pr open_pr") lists the PR or that is a land step
# of it, else nothing. The read: handed.rs pr_owner.
pr_owner() { sess_store pr-owner --fields "${7-pr}" -- "${2:--}" "${3:--}" "${4:-}" "${8:--}" "${5:-}" "${6:-}" <<<"$1"; }

# superseded_here <queue lines: q_row> <slug> <clone> <ahead paths> <head epoch> -> exit 0 when the item that moved on
# from this session landed the work this branch only drafts (ar-5157). The read: handed.rs superseded_here.
superseded_here() { pass_store superseded-here "$2" "$3" "$4" "${5:-}" <<<"$1"; }

# handed_on <host|-> <queue lines: q_row> <slug> <cwd> <clone|-> <worker row> -> exit 0 when a clean, PR-less branch
# whose item moved on holds nothing to land (ar-2777, ar-5157). The read: handed.rs handed_on.
handed_on() { pass_store handed-on "$1" "$3" "$4" "$5" "$6" <<<"$2"; }

# item_open_prs <queue lines: q_row> <own item slugs, comma list> -> the comma list of "<repo>#<n>" of the open PRs,
# CI not red, recorded on those running items, or - (ar-3580, ar-9777). The read: own_prs.rs item_open_prs.
item_open_prs() { pass_store item-open-prs "$2" <<<"$1"; }

# session_carried <queue lines: q_row> <session id> <item_of's answer> <server:tmux session> <own item slugs> -> what
# carries the session's own running items (carried_by, item_open_prs), one comma list, or -. The read: own_prs.rs.
session_carried() { pass_store session-carried "$2" "$3" "$4" "$5" <<<"$1"; }
