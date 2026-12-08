# shellcheck shell=bash
# agent-queue lib/admission.sh: Intake admission and its guards: who may add (pull_ok), the board holds and their log (the admission verb), overflow rows, the work-machine and client guards, and job admission.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# aq_held_days -> the days the admission log and its counts keep: AGENT_QUEUE_HELD_DAYS (a test's), else the
# setting queue.AQ_HELD_DAYS. Exit 1 when neither is a whole number above 0.
aq_held_days() {
  local d="${AGENT_QUEUE_HELD_DAYS:-$(settings_get queue.AQ_HELD_DAYS)}"
  [[ "$d" =~ ^[1-9][0-9]*$ ]] && { printf '%s\n' "$d"; return 0; }
  [ -z "$d" ] || echo "agent-queue: the held-days window '$d' is not a whole number above 0 (AGENT_QUEUE_HELD_DAYS, else settings get queue.AQ_HELD_DAYS)" >&2
  return 1
}

# admission_since <days> -> the UTC start of the window the log and its counts keep.
admission_since() { now_utc "$1 days ago"; }

# admission_log <from> <project> <slug> <title> <why> -> one line in AQ_ADMISSION_LOG,
# which keeps the window only. Called under the lock: the log is rewritten through a tmp file.
admission_log() {
  local days
  days="$(aq_held_days)" || return 1   # aq_held_days named the fault; the log is left as it is
  mkdir -p "$AQ_DIR"
  { [ -s "$AQ_ADMISSION_LOG" ] && jq -c --arg s "$(admission_since "$days")" 'select(.at >= $s)' "$AQ_ADMISSION_LOG" 2>/dev/null
    jq -nc --arg at "$(now_utc)" --arg from "$1" --arg project "$2" --arg slug "$3" --arg title "$4" \
      --arg why "$5" '{at: $at, from: $from, project: $project, slug: $slug, title: $title, why: $why}'
  } > "$AQ_ADMISSION_LOG.tmp" && mv -f "$AQ_ADMISSION_LOG.tmp" "$AQ_ADMISSION_LOG"
}

# Only the board fills the queue (the human, 2026-11-18, after three filers' 225 `night` items took the
# runnable count from 205 to 362 when the night window opened): dispatch's pull (kind dispatch: fleet-dispatch's
# promote, trainee and epic-verify adds), agent-land's merge-owed steps (kind land, ar-5865), a session's own
# --running record, the human, at a terminal or in a session they started (caller_hand), and a plan's phases
# (AQ_ITEM_PLAN, set by add --plan alone: the entry point unsets it): the plan is work already given, and its
# phases chain by item after:, which a board row cannot carry once the row goes through intake. The kind is what
# `agent-panel caller` derives from the cgroup and the claude ancestor (lib/caller.sh), never a variable the
# caller sets: before ar-6691 any shell passed with AGENT_QUEUE_PULL=dispatch. Any other add, a dispatch-run
# agent's or a filer's, is filed on the board instead and exits AQ_EX_HELD.
# Provisional (rules.jsonl, anchor "Only the board fills the queue"): hand sessions add straight in;
# the human, 2026-11-19, made their want start at add there (start_at_add).
# running_from -> the `from` of a --running record that names no --from or --want: a session's record of its own
# work is the session's, item:<slug> in a queue item's session, and `from: human` stays for what the human typed
# (a terminal add, --want, the hub's Add) (ar-4154).
running_from() {
  if [ -n "$(caller_item)" ]; then echo "item:$(caller_item)"
  elif [ -n "$(caller_session)" ]; then echo session
  else echo human; fi
}

# pull_ok <running> <from> <from_given> -> true when this add may go into the queue at all.
# gate: aq-pull-ok
pull_ok() {
  { [ -n "$1" ] && admission_exempt aq-pull-running; } || { [ -n "${AQ_ITEM_PLAN:-}" ] && admission_exempt aq-pull-plan; } ||
    { caller_is dispatch && admission_exempt aq-pull-dispatch; } ||
    { caller_land && admission_exempt aq-pull-land; } || { caller_start && admission_exempt aq-pull-start; } ||
    { caller_hand "$2" "$3" && admission_exempt aq-pull-human; } ||
    { [ -n "${under_way:-}" ] && admission_exempt aq-pull-land-step; }
}

# land_step <title> <first line> <pr> -> true when this add is a step of work under way: a queue item's session
# files the landing of PRs that are still open. Its title (the line past any `type(area): `, as add_admit has it
# from `notes row parse`) starts with the word land, and every PR it names, <pr> (--pr) and each owner/repo#N
# or forge URL on the line, reads OPEN. A bare `#7` names
# no repo to read, so a line with one is no step, nor is one that names no PR. cmd_add reads it once into under_way, which pull_ok
# and story_owed pass: with intake closed, 20 such steps went to the board and notes refused each
# (2026-12-05, ar-7743). A session's new idea names no open PR to land, so it still goes to the board. An
# unread PR state (gh down) is not OPEN, so the add fails closed to the board.
land_step() {
  local ref refs=()
  [ -n "$(caller_item)" ] && [[ "$1" =~ ^[Ll]and([^A-Za-z]|$) ]] || return 1
  ! [[ "$(pr_list "$2" | sed -E 's|[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+||g')" =~ \#[0-9] ]] || return 1
  read -ra refs <<<"$(pr_list "$3") $(pr_list "$2" | { grep -oE '[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+' || true; } | paste -sd' ')"
  [ "${#refs[@]}" -gt 0 ] || return 1
  for ref in "${refs[@]}"; do [ "$(pr_state "$ref")" = OPEN ] || return 1; done
}

# board_only_say -> the one line every add the board takes instead prints first.
board_only_say() {
  echo "agent-queue: only the board fills the queue: an agent or a script files a board row and dispatch pulls it (QUEUE.md \"Admission\")" >&2
}

# admission_exemptions -> the rows of admission.json, one per line: id, whether it is on, layer, what it skips, who and
# the trigger. The table is the only list of what skips a check (QUEUE.md "Admission"); this prints it.
admission_exemptions() {
  local f; f="$(admission_file)"
  [ -r "$f" ] || die "no admission table at $f (AGENT_ADMISSION_FILE, else the overlay's .config/agentctl/admission.json)"
  jq -r '.exemptions[] | [.id, (if .active then "on" else "off" end), .layer, .skips, .who, .trigger] | join("\t")' "$f"
}

# admission [--json|--exemptions] -> the queued items that can start now (no hold: one held on its after: or tags
# counts once that clears), the adds sent to the board (the board-only rule, and those that wait on a board gate)
# in the last queue.AQ_HELD_DAYS days, each counted once however often its filer retried, and the land steps let in
# as work under way (underway_7d, land_step). --exemptions prints the exemption table instead.
cmd_admission() {
  local json='' r since boarded=0 underway=0 days
  case "${1:-}" in --json) json=1 ;; --exemptions) admission_exemptions; return ;; '') ;; *) die "unknown option: $1" ;; esac
  r="$(snap_json '[.[] | select(.hold == null)] | length' queued)" || die "the queue could not be read"
  days="$(aq_held_days)" || die "the held-days window could not be read"
  since="$(admission_since "$days")"
  if [ -s "$AQ_ADMISSION_LOG" ]; then
    read -r boarded underway < <(jq -rs --arg s "$since" '
      [.[] | select(.at >= $s)] as $w
      | ([$w[] | select(.why | IN("board-only", "gated")) | [.project, .slug, .title]] | unique | length)
      , ([$w[] | select(.why == "under-way") | [.project, .slug]] | unique | length)' \
      "$AQ_ADMISSION_LOG" 2>/dev/null | paste -sd' ')
  fi
  if [ -n "$json" ]; then
    # bounded: a number or flag with a null or zero default
    jq -nc --slurpfile r <(printf '%s\n' "$r") --argjson b "${boarded:-0}" --argjson u "${underway:-0}" '{runnable: $r[0], boarded_7d: $b, underway_7d: $u}'
  else
    printf 'admission: %s can start now; %s adds sent to the board and %s land steps let in as work under way in %s days\n' \
      "$r" "${boarded:-0}" "${underway:-0}" "$days"
  fi
}

# overflow_row <project> <title> <priority> <epic> <want> <task> <gates> <name> [<tags>] -- an add the queue does
# not take leaves its board row un-started, ranked as filed (`#requested` first) with the whole task under
# it as its brief, carrying <gates> (board gate tags, no #) when it waits on any, and says so on stderr, and
# prints `held <name> -> <board>:<id>` on stdout, the line every caller reads the row from (never stderr). A project
# with no board to file on gets the command to run by hand and a non-zero return: the caller still holds
# the task, and nothing was written.
overflow_row() {
  local kept board prof id gates="${7:-}"
  kept="$(file_story "$1" "$2" "$3" "$4" "$5" "$6" keep "$gates" "${9:-}")"
  if [ "$kept" = inbox ]; then
    echo "agent-queue: $8 is no board row: notes sent it to the outbox (a session's follow-up, for inbox-triage) or to $1's Inbox (not ready for the board, the reason is above)" >&2
    echo "inboxed $8 -> inbox"
  elif [ "$kept" = gated ]; then
    echo "agent-queue: $1's board refused $8 (the reason is above): nothing was filed or kept, so file it again tomorrow, or keep it with notes improve $1" >&2
    return "$AQ_EX_GATED"
  elif [ -n "$kept" ]; then
    IFS=$'\t' read -r board prof id <<<"$kept"
    if [ -n "$gates" ]; then
      echo "agent-queue: its board row $id on $board waits on #${gates// / #}: dispatch promotes it once that clears" >&2
    else
      echo "agent-queue: its board row $id on $board is left un-started with its rank and brief: dispatch promotes it as the queue drains" >&2
    fi
    echo "held $8 -> $board:$id${gates:+ (#${gates// / #})}"
  else
    echo "agent-queue: $1 has no board row to file this on: notes ptask $1 --agent add \"<type(area): title> #size/s${gates:+ #${gates// / #}}\"" >&2
    return 1
  fi
}

# add_writes_work <add args...> -> exit 0 when the add would file work: anything but a --running
# record or a plan --dry-run/--check, read from the args before any `--`.
add_writes_work() {
  local a
  for a in "$@"; do
    case "$a" in --) break ;; --running | --dry-run | --check) return 1 ;; esac
  done
  return 0
}

# work_machine_guard <add args...> -- a work machine queues nothing: no dispatcher runs there and
# home runners never take work, so an item filed there never starts (project_work_machine).
work_machine_guard() {
  add_writes_work "$@" && project_work_machine || return 0
  die "this is a work machine ($PROJECT_MACHINE_PROFILE): no dispatcher runs here and home runners never take work. Put the follow-up in the project's tracker (ticket), or work it in this session"
}

# add_board_hold -- cmd_add's add that is not the queue's to pull (pull_ok), or that waits on a board row
# (AFTER_ROWS), under the lock: logged, the lock let go, and its board row filed, gated (GATES, set by add_admit) or left
# where it is; then exits held. Like the two below, it runs inside cmd_add and reads its locals.
add_board_hold() {
  local bwhy=board-only
  [ -z "$GATES" ] || bwhy=gated
  admission_log "$from" "$project" "$slug" "$hold_title" "$bwhy"
  unlock
  [ -n "$GATES" ] || board_only_say
  case "$row:$from" in
    :board:*) [ -z "$GATES" ] || die "$slug waits on #${GATES// / #}, so row ${from#board:} stays on the board until that clears"
      echo "agent-queue: its row ${from#board:} is left where it is: dispatch promotes it" >&2 ;;
    :canary | :trainee) [ -z "$GATES" ] || die "a $from item waits on no gate: add it once #${GATES// / #} clears"
      overflow_row "$project" "$hold_title" "$priority" "$epic" "${want:-$(requested_tag "$tags" && echo human)}" "$text" "" "$slug" "$tags" || exit $? ;;
    :*) overflow_row "$project" "$hold_title" "$priority" "$epic" "${want:-$(requested_tag "$tags" && echo human)}" "$text" "$GATES" "$slug" "$tags" || exit $? ;;
    *) if [ -n "$GATES" ]; then
         local rboard rlab
         IFS=$'\t' read -r rboard rlab _ < <(aq_project_board "$project")
         # shellcheck disable=SC2086 # GATES is a space-separated list of tags
         gate_row "$rboard:$row" "$rlab" agent $GATES || die "row $row did not take its gates, so nothing was held: $GATE_HINT"
         echo "agent-queue: row $row waits on #${GATES// / #}: dispatch promotes it once that clears" >&2
         echo "held $slug -> $rboard:$row (#${GATES// / #})"
       else
         echo "agent-queue: row $row is left where it is: dispatch promotes it" >&2
       fi ;;
  esac
  exit "$AQ_EX_HELD"
}

# client_guard <add args...> -- a client's work project (its tracker names a `client`) is hidden on every
# machine but that client's (project_visible), and no add here files work for one: a sweep of stale plans
# re-queued a client repo's plan on the personal box, and its run pushed and admin-merged a PR in the
# client's repo overnight (ar-6083). A --running record is a hand session's own record and passes.
client_guard() {
  add_writes_work "$@" || return 0
  local project="" key
  while [ $# -gt 0 ]; do
    case "$1" in --) break ;; --project) project="${2-}"; shift 2 || break ;; *) shift ;; esac
  done
  [ -n "$project" ] || project="$(project_of_cwd)"
  [ -n "$project" ] || return 0
  key="$(project_lookup "$project")" || key="$project"
  client_refuse "$key"
}

client_refuse() {
  project_visible "$1" && return 0
  die "$1 is a client's work project, hidden on this machine ($PROJECT_MACHINE_PROFILE): no agent here queues or runs work in it. Work it on that client's machine, or by hand"
}

# client_set_guard <set args...> -- `set <slug> project=<p>` moves an item into a project: refused for a
# client's project as an add is (client_guard).
client_set_guard() {
  local a key
  for a in "$@"; do
    case "$a" in project=?*) key="$(project_lookup "${a#project=}")" || key="${a#project=}"; client_refuse "$key" ;; esac
  done
}

# story_refused <story> <slug> <project>: an add whose own story row was refused queues nothing and exits:
# AQ_EX_GATED for the daily cap or a gate (file_story's `gated`).
story_refused() {
  case "$1" in
    gated) echo "agent-queue: $2 is not queued: its board row was refused by the daily cap or the gate (the reason is above)" >&2; exit "$AQ_EX_GATED" ;;
  esac
}

# job_check <run> <running> -- a --mode job add's command is one agentctl runner and its arguments, which
# `agentctl start <runner> -- <args>` takes word for word (no shell reads it). Dies on no command, a runner with
# no conf, a KIND=call runner (its caller starts it), a KIND=persistent one (no run ends), a RESTART runner (a retry has no args) or one that may run a model (EFFECT is not none: a job
# item runs no model session), and on --running, since dispatch starts a job item and nothing works it.
job_check() {
  local name="${1%% *}" conf="${AGENTCTL_CONF_DIR:-$HOME/.config/agentctl/agents}/${1%% *}.conf" eff kind rst
  [ -n "$1" ] || die "--mode job needs --run \"<runner> [args]\": the agentctl runner a dispatch pass starts with no model"
  [ -z "$2" ] || die "--mode job items are started by dispatch: no --running"
  [[ "$name" =~ ^[a-z0-9][a-z0-9-]*$ ]] || die "--run starts with a runner name (agentctl list), not $name"
  [ -f "$conf" ] || die "--run names no agentctl runner: $name has no $conf"
  eff="$(sed -n 's/^EFFECT=//p' "$conf" | tail -1 | tr -d "\"'")" kind="$(sed -n 's/^KIND=//p' "$conf" | tail -1 | tr -d "\"'")"
  [ "$kind" != call ] || die "--run: $name is KIND=call, started by its caller, not by a job item"
  [ "$kind" != persistent ] || die "--run: $name is KIND=persistent, which has no run end for the item to close on"
  [ "$eff" = none ] || die "--run: $name has EFFECT=${eff:-unset}, and a job item runs no model: only an EFFECT=none runner"
  rst="$(sed -n 's/^RESTART=//p' "$conf" | tail -1 | tr -d "\"'")"
  [ -z "$rst" ] || [ "$rst" = no ] || die "--run: $name has RESTART=$rst, and a restart runs with no arguments (the stop report removes them): only a RESTART=no runner"
}

# job_admit <mode> <run> <running> -- the --mode and --run of an add must agree (die). A job item's own words are its
# command, so it needs no task beside it: sets the caller's `text` when it has none.
job_admit() {
  case "$1" in oneshot | plan) [ -z "$2" ] || die "--run is the command of a --mode job item" ;; job) job_check "$2" "$3" ;; *) die "--mode is oneshot, plan or job, not $1" ;; esac
  [ "$1" != job ] || [ -n "$(printf '%s' "${text:-}" | tr -d '[:space:]')" ] || text="job: $2"
}

# job_keep_gates <mode> <running> <from> <from_given> -- a job item is never filed as a board row: a row cannot carry
# --run, so it would turn into a session, and a caller the queue turns away to the board (board_only_say) would lose
# its command. It waits on its holds in the queue like any add; a wait on a board row (--after a row) dies.
job_keep_gates() {
  [ "$1" = job ] || return 0
  pull_ok "$2" "$3" "$4" || die "--mode job goes straight into the queue only from the human (a terminal, a session they opened, the hub): a board row cannot carry --run"
  [ -z "$AFTER_ROWS" ] || die "--mode job waits on queue items (--after <slug>), not on a board row (${AFTER_ROWS})"
}

# row_door <row> <running> <project> -- --row is a session recording the row it works (--running), a link and
# not a promotion. Any other add naming a row would start it, which is promote's alone (fleet-dispatch promote,
# the Board's Start) with its plan chain, brief, priority and finished-ok checks, so it queues nothing and exits
# AQ_EX_HELD, the row left where it is, naming that command on the board the row's code names (ar-7240, one door
# from board to queue).
row_door() {
  [ -n "$1" ] && [ -z "$2" ] || return 0
  echo "agent-queue: nothing queued: --row without --running would start board row $1, and promote is that door: $(promote_cmd "$3" "$1")" >&2
  exit "$AQ_EX_HELD"
}

# promote_cmd <project> <row> -> the promote that starts <row> (an id, or `<id>` when the caller lists several):
# on the agent board the row's code names, else <project>'s, with that board's notes profile, since promote reads
# the board through both and the wrong one answers "not on the board".
promote_cmd() {
  local p board prof
  p="$(project_of_code "${2%-*}")"
  IFS=$'\t' read -r board prof _ < <(aq_project_board "${p:-$1}")
  printf 'fleet-dispatch promote --project %s%s --agent --row %s' "${board:-$1}" "${prof:+ --profile $prof}" "$2"
}

# row_guard <row> <epic and want> <from> -- --row links a row already filed, so it shapes no new story and is no board pull.
row_guard() {
  local row_id='^[a-z0-9]+-[0-9]+$'
  [ -n "$1" ] || return 0
  [[ "$1" =~ $row_id ]] || die "--row is a row id, <code>-<N>, not $1"
  [ -z "$2" ] || die "--epic and --want shape a new story; --row links a row already filed"
  case "$3" in board:* | canary | trainee) die "--row is for an item not promoted from the board and not a canary or trainee review, not --from $3" ;; esac
}
