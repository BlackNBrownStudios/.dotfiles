# shellcheck shell=bash
# fleet-sessions lib/bucket.sh: Decides each session's bucket from its facts: gate and wait detection, wakes, handoffs, work blockers and plan progress (session_bucket, bucket_facts, work_blockers).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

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
#                 requeued or running in another session, here:<slug> waiting here,
#                 review:<slug> pr <n|-> parked here in review (<n>, the item's PR, is handed off),
#                 handed:<slug> pr <n> when another open item names the open PR in its pr: or is its land step (handed_item), handed:row:<id> pr <n>
#                 when the item was returned to its gated board row and the row names the PR (handed back), or ->
#                [<landing wait: "train #T", the open landing train the OPEN PR rides (train_of), "the landing queue" (queued_in),
#                 "slot holder #H", the PR whose slot refused it (slot_refuser), "lapsed train #T" when nothing lands
#                 that train (train_landing), the item's validate wait or "failed <validate slug>" (validate_hold), or ->]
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
session_bucket() {
  local st="$1" note="" cn=""
  # Parked on purpose: its claude is gone, so a message would wake nothing, and nothing in it
  # moves until it is unparked.
  [ "$st" = parked ] && { echo "PARKED claude exited to save usage; claude-acct unpark resumes it"; return; }
  # A headless run's replay (agent-core status done): the run ended and its pane shows the transcript.
  # Its item, not this tree, carries the work, and the close flow keeps it for fleet-dispatch reap.
  [ "$st" = done ] && { echo "DONE headless run ended; its window shows the transcript until fleet-dispatch reap closes it"; return; }
  if [ "$st" = waiting ]; then
    [ "$2" = 1 ] && echo "NEEDS plan awaiting approval" || echo "NEEDS waiting on a prompt or permission"
    return
  fi
  # A session with an open question carries on with what does not depend on the answer. The
  # bucket stays NEEDS (the human still owes the answer), but one whose activity alone would read
  # WORKING busy or shell says so, and keeps WORKING's overdue check. Asking the rules below with no
  # ask keeps one definition of working.
  if [ "$3" -gt 0 ]; then
    case "$(session_bucket "$1" "$2" 0 "${@:4}")" in
      "WORKING busy"* | "WORKING shell"* | "WORKING subagent"* | "WORKING "*" running detached"*) echo "NEEDS $3 pending ask(s), carrying on" ;;
      *) echo "NEEDS $3 pending ask(s)" ;;
    esac
    return
  fi
  if [ "${10}" = OPEN ] && [ "${16:--}" = yes ]; then
    case "${11}" in
      PASS) echo "STALLED PR #$9 conflicts with the default branch"; return ;;
      FAIL|NOSTART|PENDING) ;;
      *) [ "$st" = idle ] && [ "$5" -ge "$FLEET_IDLE_MIN" ] \
           && { echo "STALLED PR #$9 conflicts with the default branch"; return; } ;;
    esac
    cn=", conflicts with the default branch"
  fi
  # A background subagent's work lands in its own worktree, so this tree's facts (clean, merged,
  # all phases ticked) say nothing about it until it ends: 2026-11-03 agent-10 read DONE and
  # agent-56 LANDED mid-phase. A gate or test left running past a finished plan is not its work.
  local job="${17:--}"
  case "$st" in
    busy) echo "WORKING busy$cn"; return ;;
    idle)
      # Claude writes shell only for a background Bash; a background subagent leaves it idle.
      if [ "$job" = agent ] && [ "$5" -ge "$FLEET_IDLE_MIN" ]; then
        [ "$5" -lt "$FLEET_SHELL_STALE_MIN" ] && { echo "WORKING subagent running$cn"; return; }
        note=", subagent running over ${FLEET_SHELL_STALE_MIN}m"
      fi
      # A gate started with & runs on after its Bash call returned, so Claude reads idle (ar-1085). It waits as a gate
      # shell does, and the reason says what wakes the session when the gate ends: nothing, unless it scheduled a wake-up.
      if [ "${25:--}" != - ] && [ "$job" != agent ]; then
        local what=gate wakes="nothing wakes the session when it ends"
        [ "$job" != test ] || what=test
        [ "${25}" = none ] || wakes="its next wake-up is ${25}"
        if [ "$5" -ge "$FLEET_IDLE_MIN" ] && session_finished "$@"; then note=", detached $what still running"
        elif [ "$5" -lt "$FLEET_SHELL_STALE_MIN" ] || [ "$job" = queue ]; then
          # A wait the facts name (CI running, a train, the landing queue) says more than the process does.
          case "$(bucket_facts "$@")" in
            "WORKING idle "*) ;;
            WORKING*) echo "$(bucket_facts "$@")$cn"; return ;;
          esac
          echo "WORKING $what running detached, $wakes$cn"; return
        else note=", detached $what idle over ${FLEET_SHELL_STALE_MIN}m"; fi
      fi ;;
    shell)
      # A finished plan is not waiting on its shell: DONE tells it to stop the shell first.
      if [ "$5" -ge "$FLEET_IDLE_MIN" ] && [ "$job" != agent ] && session_finished "$@"; then
        note=", background shell still running"
      elif [ "$5" -ge "$FLEET_IDLE_MIN" ] && [ "$job" = hung ]; then
        # 2026-11-09 agent-51 read WORKING for 100m on a shell waiting for its own parent to exit.
        note=", $HUNG_REASON"
      elif [ "$5" -ge "$FLEET_IDLE_MIN" ] && [ "$job" = ended ]; then
        # 2026-11-24 unity-core-playground-agent-22 sat 2h in `while pgrep -f gate-and-land` after its gate exited red; the
        # generic note below did not tell it why, and it dismissed the nudge (ar-5157).
        note=", $ENDED_REASON"
      elif [ "$5" -ge "$FLEET_IDLE_MIN" ] && { [ "$job" = jobs ] || [ "$job" = none ]; }; then
        # Only a gate, a test, a build, a checkout, a subagent or an event wait is work worth waiting 120m on. Anything else is a sleep
        # loop, a watch on a file or a job the transcript no longer shows; on 2026-11-03 13 of 24
        # "WORKING shell" sessions were one of those, idle up to 107m, and nothing looked at them.
        note=", background shell is not a gate or test"
      elif [ "$5" -lt "$FLEET_SHELL_STALE_MIN" ] || [ "$job" = queue ]; then
        # queue: a live landing-queue gate outlasts the threshold by design and ends itself (ar-2346).
        echo "WORKING shell$cn"; return
      else
        # The threshold, not the minutes: a reason that changed every pass would re-nudge every pass.
        note=", background shell idle over ${FLEET_SHELL_STALE_MIN}m"
      fi ;;
  esac
  echo "$(bucket_facts "$@")$cn$note"
}

# queue_match <cmdline> <gate>: true when every word of <gate> is a whole argument of <cmdline> (a path
# ending in it counts, `--recheck=1` for `--recheck`), so `gate-line.py --repo x --recheck` matches
# and `tail -f ci-gate.sh.log` or an editor on the script do not.
queue_match() {
  local c=" $1" w
  case "$c" in " vim "* | " vi "* | " nvim "* | " nano "* | " less "* | " cat "* | " bat "* | " head "* | " tail "* | " grep "* | " rg "* | " shellcheck "* | " ugrep "* | " ag "* | " watch "* | " pgrep "* | " pkill "* | " man "* | " git "*) return 1 ;; esac
  for w in $2; do
    case "$c" in *" $w "* | *"/$w "* | *" $w="* | *"/$w="*) ;; *) return 1 ;; esac
  done
}

# queue_gate <cmdline>: true when <cmdline> is one of FLEET_QUEUE_GATES (queue_match).
queue_gate() {
  local text
  local -a qg=(); IFS='|' read -ra qg <<<"$FLEET_QUEUE_GATES"
  for text in "${qg[@]}"; do queue_match "$1" "$text" && return 0; done
  return 1
}

# gate_log_idle <host|-> <status, or detached for an idle session whose gate runs detached> <open job> <cwd> <idle min>
# [<transcript>] [<worker wait>] -> the idle minutes the bucket reads. For a session whose shell (or detached process) is a gate or test, the
# minutes since the newest write to a FLEET_GATE_LOGS file under the worktree or to an open background task's output file
# (open_outputs), gate_log_min, when under <idle min>; otherwise <idle min>. A worker's row reads its <worker wait>'s
# log_min, read there (wp_wait), and no output file: its transcript is on the worker. A local
# suite.sh gate prints into Logs/gate.txt while the transcript sees nothing (2026-11-04 agent-23 read "background
# shell idle over 120m" with ~80 classes done), and a gate in the landing-slot wait prints a line a minute
# (2026-11-10 agent-92's gate-and-land.sh, 2h behind #2103, read STALLED CI red, ar-1334). The mtime is the event; a
# gate that ended leaves a log whose age only grows. A local shell that is no gate or test (job jobs or none) counts the
# write to any open task's output file the same way (open_tasks, ar-9004); a worker's row has no output file to read.
# idle_min and the wake and close reads keep the transcript's own idle.
gate_log_idle() {
  local idle="$5" age root logs="$FLEET_GATE_LOGS"
  local -a outs=()
  if [ "$1" = - ] && [ "$2" = shell ] && { [ "$3" = jobs ] || [ "$3" = none ]; }; then
    # No gate or test: only an open task's own output file counts (not the worktree's gate logs), and only a row already idle
    # past FLEET_IDLE_MIN is worth the transcript scan. The file's mtime is trusted, as a gate's is (ar-9004, 2026-12-11
    # hp-victus dotfiles-agent-30: a paced purge printing as it went read STALLED).
    [ -n "${6:-}" ] && [ "$idle" -ge "$FLEET_IDLE_MIN" ] || { echo "$idle"; return; }
    mapfile -t outs < <(open_tasks "$6" | cut -f2)
    logs=""
  else
    { [ "$1" = - ] || [ -n "${7:-}" ]; } && { [ "$2" = shell ] || [ "$2" = detached ]; } && { [ "$3" = gate ] || [ "$3" = test ]; } || { echo "$idle"; return; }
    [ "$1" != - ] || [ -z "${6:-}" ] || mapfile -t outs < <(open_outputs "$6")
  fi
  if [ "$1" = - ]; then
    # The worktree root, so a session started in a subdirectory finds the same log; no glob expands.
    root="$(git -C "$4" rev-parse --show-toplevel 2>/dev/null)" || root="$4"
    age="$(FLEET_GATE_LOGS="$logs" gate_log_min "$root" "${outs[@]}")"
  else
    age="$(jq -r '.log_min // empty' <<<"$7" 2>/dev/null)"
  fi
  [[ "$age" =~ ^[0-9]+$ ]] && [ "$age" -lt "$idle" ] && idle="$age"
  echo "$idle"
}

# bash_command <transcript> <tool_use id> -> the command of the Bash call with that id, or nothing. Only the lines
# naming the id reach jq: a transcript runs to 100 MB.
bash_command() {
  grep -F "\"id\":\"$2\"" "$1" 2>/dev/null | jq -r --arg id "$2" 'select(.type == "assistant")
    | .message.content[]? | select(.type? == "tool_use" and .id == $id and .name == "Bash") | .input.command // empty' 2>/dev/null
}

# gate_text <command> -> "<kind> <text>" of the first `gate` or `test` line of agent-panel's time-use.conf whose text is
# in <command>, or nothing (no command, no conf, no match).
gate_text() {
  local conf="$FLEET_TIME_USE_CONF" kind text
  [ -n "$1" ] && [ -r "$conf" ] || return 0
  while read -r kind text; do
    { [ "$kind" = gate ] || [ "$kind" = test ]; } && [ -n "$text" ] || continue
    case "$1" in *"$text"*) printf '%s %s\n' "$kind" "$text"; return 0 ;; esac
  done < "$conf"
}

# open_tasks <transcript> -> "<tool_use id><TAB><output file>" of each background Bash task the transcript started that no
# <task-notification> closed, one a line. Claude writes a background Bash's output to that file, so its mtime is the task's
# last line. It reads Claude Code's own wording: a tool result's "Output is being written to: <path>.output"
# (run_in_background, or a call moved to the background at its timeout) and a notification's <output-file>, so a reworded
# transcript reads no task and the bucket falls back to transcript idle (pinned by "a gate shell whose open output file is
# still being written ..." in tests/unit/fleet_sessions/fleet_sessions_waits.bats). Only the lines holding those strings reach jq: a transcript
# runs to 100 MB.
open_tasks() {
  [ -r "$1" ] || return 0
  grep -F -e 'Output is being written to: ' -e '<output-file>' "$1" | jq -R -r '
      fromjson? | select(type == "object")
      | (select(.type == "user") | .message.content | arrays | .[] | select(.type? == "tool_result") | . as $t
         | $t.content | tostring | capture("Output is being written to: (?<p>[^\"\\\\]+?\\.output)")
         | "O\t\($t.tool_use_id)\t\(.p)"),
        (tostring | scan("<output-file>([^<]+)</output-file>") | "D\t-\t\(.[0])")' 2>/dev/null \
    | awk -F'\t' '$1 == "O" && !($3 in seen) { seen[$3] = 1; id[++n] = $2; p[n] = $3 } $1 == "D" { closed[$3] = 1 }
        END { for (i = 1; i <= n; i++) if (!(p[i] in closed)) print id[i] "\t" p[i] }'
}

# open_outputs <transcript> -> the output file of each open background Bash task (open_tasks) whose command matches a `gate`
# or `test` line of agent-panel's time-use.conf; a dev server or poll loop beside a hung gate is not the gate (ar-1334 review).
open_outputs() {
  local id path
  [ -r "$1" ] && [ -r "$FLEET_TIME_USE_CONF" ] || return 0
  while IFS=$'\t' read -r id path; do
    [ -z "$(gate_text "$(bash_command "$1" "$id")")" ] || printf '%s\n' "$path"
  done < <(open_tasks "$1")
}

# pgrep_pattern <command> -> the first non-option word after `pgrep` in <command>, quotes dropped (an option that takes
# a value, -u -U -g -G -P -s -t -n -o, is skipped with it): the regex pgrep -f matches against command lines, so
# `pgrep -f 'gate-and-land.sh 2200'` names one session's gate and not every gate's. Nothing (exit 1) when the word is
# not literal text (a $var, $(...) or backtick the shell expanded) or no pattern parses: such a loop names no gate.
pgrep_pattern() {
  local sq="'" re p
  re="pgrep(([[:space:]]+-[uUgGPstno][[:space:]]+[^[:space:]]+)|([[:space:]]+-[^[:space:]]+))*[[:space:]]+(${sq}([^${sq}]*)${sq}|\"([^\"]*)\"|([^[:space:];|&)]+))"
  [[ "$1" =~ $re ]] || return 1
  p="${BASH_REMATCH[5]}${BASH_REMATCH[6]}${BASH_REMATCH[7]}"
  case "$p" in "" | *'$'* | *'`'*) return 1 ;; esac
  printf '%s\n' "$p"
}

# watched_gate <transcript> [<cwd>] -> queue when an open background Bash task (open_tasks) is a `pgrep` loop on one of
# FLEET_QUEUE_GATES' texts and a process of that text is alive (queue_match, so a pgrep and a `-c` line holding the
# loop's own text do not count), ended when such a loop is open and no process of its text is alive, else nothing.
# The gate is the session's own, started apart from the loop (a gate-and-land.sh before its PR exists, which the session
# watches for its end); time-use.conf reads the loop as `jobs` because pgrep, not the text, starts the command, and
# live_wait finds the gate only inside this claude's tree. 2026-11-12 agent-24 read "background shell is not a gate or
# test" while its gate-and-land.sh ran (ar-2121). A loop on a gate that has ended is still open only because pgrep -f
# matches the shell running it (the Bash tool's `zsh -c` line holds the loop's text), so it never exits: ended
# (2026-11-24 unity-core-playground-agent-22 sat 2h in one, ar-5157). Not counted: a `-c` line and a claude (its argv
# carries a dispatch prompt that names agent-land), as wait_procs skips them. The loop is read from any open task, not
# only the one the panel calls the open job. Its pattern (pgrep_pattern) names a gate when it holds the gate's text or
# matches it. A pattern that matches the bare text (`gate-and-land`, `gate-and-land.sh`) matches every session's gate,
# so with <cwd> it counts only a process whose cwd is in <cwd>'s checkout; a pattern with more in it
# (`'gate-and-land.sh 2200'`) counts a process of any session.
watched_gate() {
  local id path cmd text line pat pid args="" ended="" own top=""
  local -a qg=(); IFS='|' read -ra qg <<<"$FLEET_QUEUE_GATES"
  grep -qF pgrep "$1" 2>/dev/null || return 0   # most transcripts have no such loop: skip the task reads
  while IFS=$'\t' read -r id path; do
    cmd="$(bash_command "$1" "$id")"
    [[ "$cmd" == *pgrep* ]] || continue
    pat="$(pgrep_pattern "$cmd")" || continue
    [ -n "$args" ] || args="$(ps -e -o pid=,args= 2>/dev/null)"
    for text in "${qg[@]}"; do
      [[ "$pat" == *"$text"* ]] || [[ "$text" =~ $pat ]] || continue
      own=""
      if [ -n "${2:-}" ] && [[ "$text" =~ $pat ]]; then
        own=1
        [ -n "$top" ] || top="$(git -C "$2" rev-parse --show-toplevel 2>/dev/null)" || top="$2"
      fi
      while read -r pid line; do
        case "$line" in *" -c "* | claude" "* | */claude" "*) continue ;; esac
        queue_match "$line" "$text" && [[ "$line" =~ $pat ]] || continue
        if [ -n "$own" ]; then
          line="$(readlink "/proc/$pid/cwd" 2>/dev/null)" || continue
          [[ "$line/" == "${top%/}/"* ]] || continue
        fi
        echo queue; return 0
      done <<<"$args"
      ended=ended
    done
  done < <(open_tasks "$1")
  [ -z "$ended" ] || echo "$ended"
}

# time_use_argv_lines -> the conf's gate, test and build lines as JSON, each with the regex that wants its text at the start
# of an argv (time_use_lines_json). Built once a pass into PROC_SNAP's cache dir: live_wait runs once a session. A conf with no
# line is said on stderr once, and reads as `[]`.
time_use_argv_lines() {
  [ -n "${PROC_SNAP:-}" ] || { time_use_argv_read; return 0; }
  pass_fill "$PROC_SNAP.tu" time_use_argv_read
  cat "$PROC_SNAP.tu"
}

# time_use_argv_read: time_use_argv_lines' read, `[]` when the conf has no line.
time_use_argv_read() {
  local out
  out="$(time_use_lines_json "$FLEET_TIME_USE_CONF" "$SO_TU_ARGV_START" 2>/dev/null)" && [ "$out" != '[]' ] \
    || { echo "fleet-sessions: no gate, test or build line readable in $FLEET_TIME_USE_CONF; live_wait reads none" >&2; out='[]'; }
  printf '%s\n' "$out"
}

# live_wait <cwd> [<claude pid>] [<worker wait>]: queue when such a process is a FLEET_QUEUE_GATES one (a gate waiting for its
# landing turn: WORKING past FLEET_SHELL_STALE_MIN, it ends itself), else gate, test or build when a process running in <cwd> (or below it), or
# descended from the session's claude whatever its cwd, runs a `gate`, `test` or `build` line of
# agent-panel's time-use.conf (anchored at its argv, past wrappers), else checkout for a live Git checkout or LFS transfer (git_checkout), else nothing. A background subagent's commands run in its own
# worktree and a gate script may cd elsewhere (2026-11-03 agent-49 read STALLED mid-gate on #1669),
# but both stay children of the claude that started them. The transcript shows a gate detached
# with & only as the until-loop watching its output file (2026-11-07 unity-core-playground-agent-30:
# Tests run in progress, row STALLED), so agent-panel reads it as `jobs`; the process itself is the
# fact. No event API names a gate's process, so this reads /proc: `ls -l` of every cwd link and one `ps`, once per pass (PROC_SNAP,
# proc_snapshot), so a gate that starts after a pass's first call is seen by the next tick, a minute on. A worker's row
# reads the processes its worker listed in <worker wait> (wp_wait) instead, the same pick read there. Not counted: a `-c` command line that is not a git_checkout (a shell holding its
# script's text, not the gate), the session's own `claude` (its argv carries the dispatch prompt,
# which names agent-land), and this pass's own ancestors. With no claude pid (an agent-panel row
# without .pid) only the worktree is read.
live_wait() {
  local conf="$FLEET_TIME_USE_CONF" want pid cmd
  local -a cmds=()
  while IFS=$'\t' read -r pid cmd; do [ -z "$pid" ] || cmds+=("$cmd"); done < <(wait_procs "$@")
  [ "${#cmds[@]}" -gt 0 ] || return 0
  local checkout=""
  for cmd in "${cmds[@]}"; do
    queue_gate "$cmd" && { echo queue; return 0; }
    [ -n "$checkout" ] || ! git_checkout "$cmd" || checkout=checkout
  done
  if [ -r "$conf" ]; then
    # Each line's text must start the process's argv, past the wrappers (time_use_argv_lines, the rule the other readers
    # share), so `vim x.bats` and `grep make test` are not a test run. gate beats test beats build whatever the line order.
    want="$(printf '%s\n' "${cmds[@]}" | jq -nRr --slurpfile lines <(printf '%s\n' "$(time_use_argv_lines)") '
      [inputs] as $cmds
      | first(("gate", "test", "build") as $k | $lines[0][] | select(.kind == $k and (.re as $re | any($cmds[]; test($re)))) | $k) // empty')" \
      || { echo "fleet-sessions: live_wait could not match $conf; it reads no wait" >&2; want=""; }
    [ -z "$want" ] || { echo "$want"; return 0; }
  fi
  [ -z "$checkout" ] || echo "$checkout"
}

# detached_gate <host|-> <status> <idle min> <open job> <cwd> <claude pid> <target> <panel rows> [<worker wait>] -> gate,
# test or queue (live_wait) when an idle session past FLEET_IDLE_MIN runs one detached, else nothing. A gate started with &
# outlives the Bash call that started it: the call returns, Claude reads idle, and ci-gate.sh still runs in the worktree,
# so the shell probes never ran and the row read STALLED (unity-core-playground-agent-3, run 42525454189, ar-1085). The
# detached process is reparented away from the claude, so only its cwd ties it to the session: a checkout that another
# live row (<panel rows>, by cwd) shares, or $HOME, names nobody's gate (checkout_alone). A worker's row reads both from
# its <worker wait> (wp_wait), which its worker read against its own rows; with none it reads nothing.
detached_gate() {
  local kind
  [ "$2" = idle ] && [ "$3" -ge "$FLEET_IDLE_MIN" ] && [ "$4" != agent ] && [ "$4" != human ] || return 0
  if [ "$1" = - ]; then checkout_alone "$5" "$7" "$8" || return 0
  else [ "$(jq -r '.alone // false' <<<"${9:-}" 2>/dev/null)" = true ] || return 0; fi
  kind="$(live_wait "$5" "$6" "${9:-}")"
  case "$kind" in gate | test | queue) echo "$kind" ;; esac
}

git_checkout() {
  [[ "$1" =~ ${GIT_CMD_RE}((submodule|submodule--helper)[[:space:]]+update|checkout|clone|lfs[[:space:]]+(smudge|filter-process|pull|fetch|checkout))([[:space:]]|$) ]] \
    || [[ "$1" =~ ^([^\ ]*/)?git-lfs[[:space:]]+(smudge|filter-process|pull|fetch|checkout)([[:space:]]|$) ]]
}

# queue_gate_of <cwd> [<claude pid>] [<worker wait>] -> "<minutes>\t<repo>\t<pr>\t<dir>" of the oldest FLEET_QUEUE_GATES process live_wait
# would find, or nothing. <minutes> is how long the session has waited its landing turn (ar-2525: 2026-11-15
# unity-core-playground-agent-3's gate-and-land.sh sat 3.5h behind #2733 with #2726 green); one `ps` of the matched
# pids, and a pid gone since the snapshot reads nothing. collect asks for a session whose open job is queue and for
# one whose PR is held by the landing queue or a train, since a gate-and-land behind another PR's re-check can read
# as another open job (ar-3486: agent-27 #2900 behind #2539 read overdue). <repo> is the owner/repo that gate lands in
# (agent-land's own order: --repo, the item's recorded pr:, its cwd's origin) and <pr> the number `agent-land <N>`
# names, each "-" when the command line or checkout does not say. <dir> is the oldest gate's own working directory (the
# worktree it runs in, which names the project the wait is in); "-" for a worker's process, which gives its age from
# <worker wait> and no checkout here.
# Why: a lander the session runs from another repo's worktree (2026-11-21 lab/dotfiles-agent-24: a gate-line.py --land
# on unity-core-playground #2492) waits on that repo's PR, and the landing line read the session's own, `dotfiles PR
# #2492` (ar-4303).
queue_gate_of() {
  local pid cmd pids="" age top="" old="" repo="" pr=- dir=
  local -A cmds=()
  while IFS=$'\t' read -r pid cmd; do
    if [ -n "$pid" ] && queue_gate "$cmd"; then pids+="${pids:+,}$pid"; cmds[$pid]="$cmd"; fi
  done < <(wait_procs "$@")
  [ -n "$pids" ] || return 0
  while read -r age pid; do
    [[ "$age" =~ ^[0-9]+$ ]] || continue
    if [ -z "$top" ] || [ "$age" -gt "$top" ]; then top="$age" old="$pid"; fi
  done < <(if [ -n "${3:-}" ]; then
              jq -r --arg p ",$pids," '.procs[]? | (.[0] | tostring) as $id | select($p | contains("," + $id + ",")) | "\(.[1]) \(.[0])"' <<<"$3" 2>/dev/null
            else ps -o etimes=,pid= -p "$pids" 2>/dev/null; fi)
  [ -n "$top" ] || return 0
  cmd="${cmds[$old]:-}"
  # A worker's pid names another machine's process: its cwd is not this one's.
  [ -n "${3:-}" ] || dir="$(readlink "/proc/$old/cwd" 2>/dev/null)" || dir=
  # agent-land <pr>'s number: its first bare integer before --plan and --phase (their text holds numbers), past any --flag value.
  if [[ "$cmd" =~ agent-land[[:space:]](.*) ]]; then
    local -a w; read -ra w <<<"${BASH_REMATCH[1]}"
    local i=0
    while [ "$i" -lt "${#w[@]}" ]; do
      case "${w[$i]}" in
        --plan | --phase) break ;;
        --repo | --item) i=$((i + 2)) ;;
        --*) i=$((i + 1)) ;;
        *) [[ "${w[$i]}" =~ ^[0-9]+$ ]] && pr="${w[$i]}"; break ;;
      esac
    done
  fi
  # The repo agent-land lands in: --repo, else the repo of the item's own pr:<owner>/<repo>#<pr>, else its checkout's origin.
  if [[ "$cmd" =~ (^|[[:space:]])--repo[[:space:]]([^[:space:]]+) ]]; then repo="${BASH_REMATCH[2]}"
  else
    if [ "$pr" != - ] && [[ "$cmd" =~ (^|[[:space:]])--item[[:space:]]([^[:space:]]+) ]]; then
      repo="$(jq -r --arg s "${BASH_REMATCH[2]}" --arg n "$pr" 'first(select(.slug == $s) | (.pr // "" | tostring | split(" ")[]) | select(endswith("#" + $n)) | sub("#.*"; ""))' \
        < <(q_items "${BASH_REMATCH[2]}") 2>/dev/null)"
    fi
    if [ -z "$repo" ]; then
      repo=-
      if [ -n "$dir" ]; then repo="$(origin_repo "$dir" 2>/dev/null)" || repo=-; fi
    fi
  fi
  [ -n "$repo" ] || repo=-
  printf '%s\t%s\t%s\t%s\n' $(( top / 60 )) "$repo" "$pr" "${dir:--}"
}

# queue_wait_of <cwd> <claude pid> <git dir or -> [<worker wait>] -> "<minutes>\t<repo>\t<pr>\t<dir>" of queue_gate_of, each "-" when unknown, the repo
# "-" too when it is the row's own (<git dir>'s origin, compared case-insensitively): only a lander run from another
# repo's worktree names its repo (ar-4303). <dir> is the gate's working directory, always given: collect names its project.
queue_wait_of() {
  local w r p d own=-
  IFS=$'\t' read -r w r p d < <(queue_gate_of "$1" "$2" "${4:-}")
  [ "$3" = - ] || own="$(origin_repo "$3" 2>/dev/null)" || own=-
  [ "${r,,}" != "${own,,}" ] || r=-
  printf '%s\t%s\t%s\t%s\n' "${w:--}" "${r:--}" "${p:--}" "${d:--}"
}

# wait_procs <cwd> [<claude pid>] [<worker wait>] -> "pid<TAB>command line" of each process live_wait reads: wp_procs'
# pick (running in <cwd> or below it, or below the claude, less this pass's ancestors) from this pass's snapshot, or the
# procs a worker read for its row (<worker wait>, wp_wait), less `-c` command lines other than a git_checkout and the
# session's own claude.
wait_procs() {
  local pid cmd
  # A pass reads /proc once (collect sets PROC_SNAP) instead of once per session: 57 calls of
  # `ls -l` over every process and a bash loop on each line were 8s of a 50s pass (2026-11-16).
  while IFS=$'\t' read -r pid cmd; do
    case "$cmd" in "" | claude" "* | */claude" "*) continue ;; esac
    # A shell's -c holds unevaluated command text; git's -c sets configuration on a real git process.
    if [[ "$cmd" == *" -c "* ]] && ! git_checkout "$cmd"; then continue; fi
    printf '%s\t%s\n' "$pid" "$cmd"
  done < <(if [ -n "${3:-}" ]; then jq -r '.procs[]? | "\(.[0])\t\(.[2])"' <<<"$3" 2>/dev/null
           else wp_procs "${PROC_SNAP:-}" "$1" "${2:-0}"; fi)
}

# self_wait <claude pid>: `hung` when a process under that claude is a `tail --pid=N` whose N is one of its
# own ancestors below the claude (or itself, when bash exec-ed tail in its place), `wait` when one waits on any other
# pid but the claude's or is a `gh event listen`, else nothing. In the hung case the parent waits for tail to end and tail
# waits for the parent to end, so nothing ever moves. Not checked: that the
# parent is blocked on the tail, so a `tail --pid=$$ -f log &` beside real work also reads hung once
# its row is idle past FLEET_IDLE_MIN with no live gate or test; the session is the one to say so. 2026-11-09 agent-51's `pgrep -f 'agent-land 2089'` matched its own shell and
# sat in that wait for 100m while the row read WORKING. A tail that watches any other pid is an event
# wait, the one the rules ask for over a sleep loop, and ends with that process: 2026-11-14 it read
# "background shell is not a gate or test". A `gh event listen` (gh 2.105's wait on a PR's state change) is an
# event wait too, and ends with that event: 2026-11-24 dotfiles-agent-20 read STALLED on one over #3501 (ar-5664).
# No event names a deadlock, so this reads one `ps`.
self_wait() {
  local root="${1:-0}"
  [[ "$root" =~ ^[0-9]+$ ]] && [ "$root" -gt 1 ] || return 0
  ps -e -o pid=,ppid=,args= | awk -v r="$root" '
    { p = $1; up[p] = $2; $1 = $2 = ""; args[p] = $0 }
    END {
      for (p in up) {
        x = up[p]; n = 0
        while (x > 1 && x != r && (x in up) && n++ < 64) x = up[x]
        if (x != r) continue
        k = split(args[p], a, " ")
        if (a[1] ~ /(^|\/)gh$/) { for (i = 2; i < k; i++) if (a[i] == "event" && a[i + 1] == "listen") ev = 1; continue }   # past a global flag: gh -R o/r event listen
        if (a[1] !~ /(^|\/)tail$/) continue
        for (i = 2; i <= k; i++) {
          w = ""
          if (a[i] ~ /^--pid=[0-9]+$/) w = substr(a[i], 7)
          else if (a[i] == "--pid" && i < k) w = a[i + 1]
          if (w == "" || w == r) continue
          if (w == p) { print "hung"; exit }
          for (x = up[p]; x > 1 && x != r && (x in up); x = up[x]) if (w == x) { print "hung"; exit }
          ev = 1
        }
      }
      if (ev) print "wait"
    }'
}

# api_error_stop <transcript> [<end line>]: "<code>\t<timestamp to the minute>" when the transcript's last message
# is Claude Code's own `API Error: <code>` line (claude_end: a provider end; a limit notice
# with no code is the limit watch's), else nothing. The
# CLI retries first, so that line means the turn is over and only a message restarts it. 2026-11-13
# 01:46-01:51 PST a transient Cloudflare 403 stopped 10 sessions at an idle prompt; each read WORKING
# until it tripped overdue, and three never moved without a nudge. Only the tail is read (a first
# line cut by tail is skipped): a later message, a nudge or the human's, makes the error not last. A worker's row
# gives claude_end's line as <end line>, read where its transcript is; that line is then the only source.
api_error_stop() {
  local why code at
  if [ -n "${2:-}" ]; then IFS=$'\t' read -r why code at <<<"$2" || true
  else IFS=$'\t' read -r why code at < <(claude_end "${1:-}") || true; fi
  [ "${why:-}" != provider ] || printf '%s\t%s\n' "$code" "$at"
}

# resume_killed_gate <transcript> -> "<kind> <text>\t<timestamp to the minute>" when the newest notice that a resume
# ended a background shell (Claude Code's <task-notification>, status stopped, "Background shell command didn't finish
# before the previous session ended", written as the resumed claude starts) whose ids include a Bash call that was a gate
# or test (gate_text) has no gate or test Bash call after it; else nothing. Any later gate or test counts, not only the
# killed one's text: a session that went on to gate or land another way is past it (ar-1902 review). The notice wakes no turn:
# 2026-11-12 07:41 a planned reboot took the lab tmux server down, fleet-dispatch restore reopened its 22 conversations
# at 07:43 with no prompt, and agent-3, -5, -7 and -10 had each lost a gate-and-land, a local run or a train wait; they
# sat idle until they read STALLED at 08:07 (ar-1902). Only the notices' lines, then the lines after one, reach jq.
resume_killed_gate() {
  [ -s "${1:-}" ] || return 0
  local n at ids id g
  while IFS=$'\t' read -r n at ids; do
    for id in $ids; do
      g="$(gate_text "$(bash_command "$1" "$id")")"
      [ -n "$g" ] || continue
      [ -z "$(gate_text "$(tail -n "+$((n + 1))" "$1" | grep -a -F '"name":"Bash"' | jq -r 'select(.type == "assistant")
          | .message.content[]? | select(.type? == "tool_use" and .name == "Bash") | .input.command // empty' 2>/dev/null)")" ] \
        && printf '%s\t%s\n' "$g" "$at"
      return 0
    done
  done < <(grep -a -n -F 'finish before the previous session ended' "$1" 2>/dev/null | jq -R -r '
      capture("^(?<n>[0-9]+):(?<j>.*)$") | .n as $n | .j | fromjson? | select(type == "object" and .type == "user")
      | (.message.content | if type == "string" then . else (map(.text? // "") | join(" ")) end) as $c
      | select(($c | test("<status>stopped</status>")) and ($c | test("[Bb]ackground shell commands? didn.t finish before the previous session ended")))
      | [$n, (.timestamp // "-")[:16], ([$c | scan("<tool-use-id>([^<]+)</tool-use-id>") | .[0]] | join(" "))] | @tsv' 2>/dev/null | tac)
}

# stopped_bucket <transcript|-> <bucket> <main red|-> [<worker end line>] -> "<bucket>\t<stop minute>" when an idle session's transcript ends on
# its own stop line, else nothing: nothing in such a session wakes without a message. An API Error (api_error_stop) replaces
# a WORKING row (idle under FLEET_IDLE_MIN, a pending CI run) and a STALLED, LANDED or UNCLEAR one that reads "clean, nothing
# on the branch": a stop with no work to show is the stop's own fact (ar-8599). A resume that killed a background gate or test
# (resume_killed_gate) replaces a WORKING or STALLED one, since rerunning it is the next step whatever the tree reads, but
# not a nightly-red suspect, a PR conflict or a red CI run, whose own nudge comes first (ar-1902 review).
stopped_bucket() {
  local s k at
  case "$2" in
    WORKING* | STALLED*"clean, nothing on the branch"* | LANDED*"clean, nothing on the branch"* | UNCLEAR*"clean, nothing on the branch"*)
      s="$(api_error_stop "$1" "${4:-}")"
      [ -z "$s" ] || { printf 'STALLED turn ended on API Error %s\n' "$s"; return 0; } ;;
  esac
  case "$2" in
    WORKING*) ;;
    "STALLED PR #"*" conflicts with the default branch" | "STALLED PR #"*" CI red") return 0 ;;
    STALLED*) [ "$3" = - ] || return 0 ;;
    *) return 0 ;;
  esac
  [ "$1" != - ] || return 0 # a worker's row carries only the API Error stop; its transcript is not here
  IFS=$'\t' read -r k at < <(resume_killed_gate "$1")
  [ -z "${k:-}" ] || printf 'STALLED resume killed its background %s (%s) before it finished\t%s\n' "${k%% *}" "${k#* }" "$at"
}

# pending_wakes <transcript> <claude start epoch|-> <now epoch> -> one "<kind>\t<id>\t<at epoch|->" line, soonest
# first, per thing that will wake the session by itself, so closing it would lose a turn it waits for:
#   cron     a recurring CronCreate job ("Scheduled recurring job <id>"), under 7 days old (Claude Code expires it then)
#   once     a one-shot CronCreate job ("Scheduled one-shot task <id>", toolUseResult.nextFireAt) not yet fired
#   wakeup   the last ScheduleWakeup call (its tool_use input; a stop:true one ends it), until ts + delaySeconds
#   monitor  an armed Monitor ("Monitor started (task <id>", toolUseResult.timeoutMs; a persistent one holds 7 days, as a
#            recurring cron) until it expires or a
#            <task-notification> for its task id reports a status other than running (its stream ended), or a TaskStop
#            result ("Successfully stopped task: <id>", a tool_result with no notification, ar-4158) names it;
#            the notice can be written before the "Monitor started" line, so an ended id counts in any order
# A CronDelete ("Cancelled job <id>") ends a cron; a "Running scheduled task" row (scheduled_task_fire, taskId = the
# job id) ends a one-shot and carries a recurring job over a --resume (hub/dotfiles:1, ar-2604). A session-only one
# dies with its process, so it counts only when made (a recurring job: or fired) after this claude started; with no
# known start none does; a durable cron outlives the process. The transcript is the only record: a session-only job
# is never written to disk and no event names it. Only the lines naming one are read (7 ms on a 43 MB transcript, so
# no cache); api-request lines repeat the conversation and are skipped. 2026-11-19: d4b20268 waited on its 04:33
# sprint-cut cron and was closed at 01:03 as quiet (ar-3598).
pending_wakes() {
  [ -s "${1:-}" ] || return 0
  local since="${2:--}"; [[ "$since" =~ ^[0-9]+$ ]] || since=9999999999
  # bounded: a number, flag or timestamp
  { grep -a -E 'Scheduled recurring job|Scheduled one-shot task|Cancelled job|scheduled_task_fire|Monitor started \(task|Successfully stopped task|<task-id>|"name":"ScheduleWakeup","input"' "$1" 2>/dev/null || :; } \
    | { grep -a -v '^{"type":"api-request' || :; } | jq -Rrn --argjson since "$since" --argjson now "$3" '
    def text: if type == "array" then map(.text? // "") | join(" ") else tostring end;
    def epoch: (. // "") | sub("\\.[0-9]+Z$"; "Z") | fromdateiso8601? // 0;
    def secs: tonumber? // 0;
    def results: select(.type == "user") | .timestamp as $ts | .toolUseResult as $r
        | (.message.content | if type == "array" then .[] else empty end) | select(.type == "tool_result")
        | {ts: ($ts | epoch), c: (.content | text), r: (if ($r | type) == "object" then $r else {} end)};
    def fires: select(.type == "system" and .subtype == "scheduled_task_fire" and (.taskId | type) == "string") | {ts: (.timestamp | epoch), fire: .taskId};
    def wakeups: select(.type == "assistant") | .timestamp as $ts | (.message.content | if type == "array" then .[] else empty end)
        | select(.type == "tool_use" and .name == "ScheduleWakeup") | {ts: ($ts | epoch), wake: (.input // {})};
    def ends: select(.type | IN("user", "queue-operation", "attachment", "system"))
        | [tostring | scan("<task-id>([^<]+)</task-id>.*?<status>([^<]+)</status>") | select(.[1] != "running") | .[0]]
        | select(length > 0) | {end: .};
    reduce (inputs | fromjson? | (results, fires, wakeups, ends)) as $e ({};
      if $e.fire then (if .[$e.fire].kind == "once" then del(.[$e.fire]) elif has($e.fire) then .[$e.fire].fired = $e.ts else . end)
      elif $e.end then reduce $e.end[] as $i (.; .ended[$i] = true)
      elif $e.wake then
        (if $e.wake.stop == true then del(.wakeup)
         else .wakeup = {kind: "wakeup", ts: $e.ts, at: ($e.ts + ([[($e.wake.delaySeconds | secs), 60] | max, 3600] | min))} end)
      elif ($e.c | test("^(\\{\"message\":\")?Successfully stopped task: [0-9a-z]+")) then
        .ended[$e.c | capture("Successfully stopped task: (?<i>[0-9a-z]+)").i] = true
      elif ($e.c | test("^Scheduled recurring job [0-9a-f]+")) then
        .[$e.c | capture("^Scheduled recurring job (?<i>[0-9a-f]+)").i] = {kind: "cron", ts: $e.ts, fired: 0, durable: ($e.c | test("Session-only") | not)}
      elif ($e.c | test("^Scheduled one-shot task [0-9a-f]+")) then
        .[$e.c | capture("^Scheduled one-shot task (?<i>[0-9a-f]+)").i] = {kind: "once", ts: $e.ts, durable: ($e.c | test("Session-only") | not),
          at: (if ($e.r.nextFireAt | type) == "number" then ($e.r.nextFireAt / 1000 | floor) else null end)}
      elif ($e.c | test("^Monitor started \\(task [0-9a-z]+")) then
        .[$e.c | capture("^Monitor started \\(task (?<i>[0-9a-z]+)").i] = {kind: "monitor", ts: $e.ts,
          at: (if $e.r.persistent == true then null else $e.ts + (($e.r.timeoutMs // 300000 | secs) / 1000 | floor) end)}
      elif ($e.c | test("^Cancelled job [0-9a-f]+")) then del(.[$e.c | capture("^Cancelled job (?<i>[0-9a-f]+)").i])
      else . end)
    | (.ended // {}) as $ended | del(.ended) | with_entries(select(.value.kind != "monitor" or ($ended[.key] | not)))
    | to_entries | map(.value + {id: .key} | select(
        if .kind == "cron" then (.durable or .ts >= $since or .fired >= $since) and .ts > $now - 604800
        elif .kind == "once" then (.durable or .ts >= $since) and (if .at then .at > $now else .ts > $now - 604800 end)
        else .ts >= $since and (if .at then .at > $now else .ts > $now - 604800 end) end))
    | sort_by(.at // 9999999999)[] | "\(.kind)\t\(if .kind == "wakeup" then "-" else .id end)\t\(.at // "-")"' 2>/dev/null
}

# wake_facts <transcript> <claude start epoch|-> <now epoch> <idle min> <phases> <done> <total> <phase queue>
#   -> "<wake>\t<cron>": what will wake the session by itself in words (wake_phrase), which keeps it open (the close
# flow's scheduled step), and yes when an idle session whose plan has a phase no item holds may be running it in
# place, by a live recurring cron (session_bucket's cron); - for either when none. Any such cron counts, not only one naming
# the plan: closing the session ends its crons, so it is not finished. A one-shot is not in-place work.
wake_facts() {
  local wakes wake cron=-
  wakes="$(pending_wakes "$1" "$2" "$3")"
  wake="$(wake_phrase <<<"$wakes")"
  if [ "$4" -ge "$FLEET_IDLE_MIN" ] && [[ "$5" == */* ]] && [ "$6" -lt "$7" ] && [[ "$8" != queued:* ]] \
     && grep -q $'^cron\t' <<<"$wakes"; then cron=yes; fi
  printf '%s\t%s\n' "${wake:--}" "$cron"
}

# wake_phrase: pending_wakes lines on stdin -> the soonest in words ("a one-shot cron a318 at Fri 23:13"),
# with "+N more" when there are others, or nothing.
wake_phrase() {
  local kind id at when first="" n=0
  while IFS=$'\t' read -r kind id at; do
    [ -n "$kind" ] || continue
    n=$((n + 1)); [ -z "$first" ] || continue
    when=""; [ "$at" = - ] || when="$(date -d "@$at" '+%a %H:%M' 2>/dev/null)"
    case "$kind" in
      cron) first="a recurring cron $id" ;;
      once) first="a one-shot cron $id${when:+ at $when}" ;;
      wakeup) first="a ScheduleWakeup${when:+ at $when}" ;;
      monitor) first="a Monitor $id${when:+ until $when}" ;;
    esac
  done
  [ -n "$first" ] || return 0
  if [ "$n" -gt 1 ]; then echo "$first, +$((n - 1)) more"; else echo "$first"; fi
}

# bucket_facts: session_bucket past the session status, from the same arguments.
bucket_facts() {
  local plan="$2" asks="$3" heavy="$4" idle="$5" git="$6" dirty="$7" ahead="$8" \
        pr="$9" state="${10}" ci="${11}" inpr="${12}" red="${13:--}" phases="${14:--}" next="${15:--}" nm="" \
        landed="${19:--}" item="${20:--}" wait_on="${21:--}" cron="${22:--}" carried="${24:--}"
  [ "${18:--}" = - ] || nm=" (${18})"
  [ "$heavy" = 1 ] && { echo "WORKING heavy child process"; return; }
  [ "$asks" -gt 0 ] && { echo "NEEDS $asks pending ask(s)"; return; }
  [ "$idle" -lt "$FLEET_IDLE_MIN" ] && { echo "WORKING idle ${idle}m"; return; }
  # wt done reaps a worktree once its work landed; nothing is left here to land or lose.
  [ "$git" = gone ] && { echo "DONE its worktree was removed"; return; }
  [ "$git" = 1 ] || { echo "CHAT not in a git repo"; return; }
  case "$state" in
    MERGED)
      # A merge that may have turned a nightly red is not landed, whatever the tree says.
      if [ "$red" != - ]; then echo "STALLED nightly red after PR #$pr: $red"
      elif [ "$dirty" -gt 0 ]; then echo "STALLED PR #$pr merged, $dirty dirty file(s) left$nm"
      elif [ "$inpr" != 1 ]; then echo "STALLED commits after merged PR #$pr"
      else plan_bucket "PR #$pr merged, tree clean" "$phases" "$next" 1 "$item" "$cron" "$carried"; fi ;;
    OPEN)
      if handed_off "$item" "$pr" "$dirty" "$inpr" "${17:--}"; then
        local slug="${item#*:}"; slug="${slug%% *}"; local why="PR #$pr parked for review, its item $slug owns it"
        case "$item" in handed:row:*) why="PR #$pr handed back to board row ${slug#row:}, which owns it" ;; handed:*) why="PR #$pr handed to item $slug, which owns it" ;; esac
        case "$phases" in
          -|none) echo "DONE $why" ;;
          missing) echo "STALLED $why, its plan file is missing" ;;
          *) if [ "${phases%/*}" -ge "${phases#*/}" ] || [[ "$next" == queued:* ]]; then echo "DONE $why"
             else echo "LANDED $why, next phase: $next"; fi ;;
        esac
        return
      fi
      case "$wait_on" in
        -) ;;
        "lapsed "*) echo "STALLED PR #$pr rides ${wait_on#lapsed } with nobody landing it: run its gate again"; return ;;
        "failed "*) validate_failed_bucket "$pr" "${wait_on#failed }" "$item" "$dirty" "$inpr"; return ;;
        *) echo "WORKING PR #$pr waiting on $wait_on"; return ;;
      esac
      if pr_left "$item" "$pr" "$ci" "$dirty" "$inpr" "${17:--}"; then
        local s="${item#moved:}"; echo "DONE PR #$pr stays with its item ${s%% *}, which ${s#* }"; return
      fi
      case "$ci" in
        FAIL)    echo "STALLED PR #$pr CI red" ;;
        NOSTART) echo "WORKING PR #$pr CI never started (its jobs ran no steps), waiting on billing" ;;
        PENDING) echo "WORKING PR #$pr CI running" ;;
        -)       echo "STALLED PR #$pr open, CI unknown, not merged" ;;
        *)       echo "STALLED PR #$pr green, not merged" ;;
      esac ;;
    CLOSED)
      # Closed beside a merged PR of its own was replaced; alone it is the session's to explain.
      if [ "$landed" != - ]; then plan_bucket "PR #$pr closed, its PRs $landed merged" "$phases" "$next" 1 "$item" "$cron" "$carried"
      else echo "STALLED PR #$pr closed without merging"; fi ;;
    *)
      local cs; cs="$(canary_open "$item")"
      if [ -n "$cs" ] && [ "$dirty" -gt 0 ]; then echo "STALLED $dirty dirty file(s)$nm, $(canary_step "$cs")"
      elif [ -n "$cs" ] && [ "$ahead" -gt 0 ]; then echo "STALLED $ahead file(s) not on the default branch, $(canary_step "$cs")"
      elif [ "$dirty" -gt 0 ]; then echo "STALLED $dirty dirty file(s)$nm, no PR"
      elif [ "$ahead" -gt 0 ]; then echo "STALLED $ahead file(s) not on the default branch, no PR"
      else clean_bucket "$landed" "$phases" "$next" "$item" "$cron" "$carried" "${26:--}" "${17:--}"; fi ;;
  esac
}

# canary_open <item> -> the slug of a canary item still running for this session (own:, or moved: while it runs
# under another name, as a worker's does), else nothing. Every lane outside a sandbox runs the same four-step
# brief here (canary-queue.sh canary_brief), the claude lane with a model too: hp-victus agent-1 on
# canary-telemetry-r-1975-2026w50-haiku-ma read "2 dirty files, no PR" for 7h (ar-5878). A canary's dirty tree is its run's
# diff: the score lays its oracle on it and puts it aside, and nothing ever lands it. "no PR" sent the shepherd's
# open-the-PR nudge, which the canary brief forbids, so lab agent-9 and razer agent-8 refused it and sat STALLED
# 9h (ar-5878).
canary_open() {
  local s
  case "$1" in
    own:*) s="${1#own:}" ;;
    moved:*"(running in "*) s="${1#moved:}" ;;
    *) return 0 ;;
  esac
  [ -n "${CANARY_SLUG_RE:-}" ] || return 0   # an empty pattern matches every slug
  local -a slugs; IFS=, read -ra slugs <<<"${s%% *}"
  for s in "${slugs[@]}"; do [[ "$s" =~ $CANARY_SLUG_RE ]] && { echo "$s"; break; }; done
  return 0
}

# canary_step <slug> -> what an open canary does next, as its brief words it (canary-queue.sh canary_brief). A score
# that recorded no row is not the brief's one score: lab agent-9 read its rowless pre-#4184 run as final and
# refused this step's re-score 5h (ar-5878 trip 9).
canary_step() { echo "canary $1 still open: fleet-bench canary score unless one is recorded (a run that recorded none is not the one score), then fleet-dispatch canary-close $1; a canary opens no PR"; }

# validate_failed_bucket <pr> <validate slug> <item> <dirty> <in_pr> -> the bucket of an open PR whose head a second
# agent failed (validate_hold): agent-land sent its item back to the queue with the findings, so nothing here is
# landable. Once the item moved on and nothing here is outside the PR, the item's next run owns the fix (one-shot
# step 6, "validate failed") and the session is DONE; while the item still runs here, the fix is this session's.
validate_failed_bucket() {
  if validate_failed_done "$3" "$4" "$5"; then echo "DONE PR #$1 failed validation ($2), its item went back to the queue with the findings"
  elif [[ "$3" == moved:* ]]; then echo "STALLED PR #$1 failed validation ($2), its item went back to the queue, and work here is outside the PR"
  else local s="${3#*:}"; s="${s%% *}"; echo "STALLED PR #$1 failed validation ($2): fix its findings (agent-queue show ${s%%,*}) and push"; fi
}

# validate_failed_done <item> <dirty> <in_pr>: validate_failed_bucket reads DONE.
validate_failed_done() { [[ "$1" == moved:* ]] && [ "$2" = 0 ] && [ "$3" = 1 ]; }

# pr_left <item> <pr> <ci> <dirty> <in_pr> [<job>]: the session's open PR stays with an item that closed without landing
# it (cancelled or failed, item_of's where), nothing here is outside the PR, and no gate or queue waiter still runs.
# The item's close note and its board row own the PR and any phase the close dropped, as with handed_off and
# validate_failed_done, so the session is DONE. Not one: a PR other than the one the item recorded (when it recorded
# one), a red PR (nobody else will see it), an item that landed (an open PR beside it is unlanded), or one requeued or
# running elsewhere (it may still take this session's commits, validate_failed_bucket). Why: db-527 closed cancelled
# with unity-core #1271 open and green for a later run (judge split, ask qFFOuS), and agent-20 read STALLED green, not
# merged, 9.6h (ar-5878, 2026-12-03).
pr_left() {
  local w="${1##* moved on (}"; w="${w%)}"
  [[ "$1" == moved:*" moved on ("*")" ]] && [[ "${w%% *}" == cancelled || "${w%% *}" == failed ]] || return 1
  [[ "$w" != *" pr "* ]] || [ "${w##* pr }" = "${2##*#}" ] || return 1
  [ "$3" != FAIL ] && [ "$4" = 0 ] && [ "$5" = 1 ] && [ "${6:--}" != gate ] && [ "${6:--}" != queue ]
}

# handed_off <item> <pr> <dirty> <in_pr> [<job>] -> exit 0 when this session's open PR is another item's and
# nothing here is outside it: no dirty file, HEAD inside the PR, and no live waiter (gate or queue) still
# running in the background. The PR is its parked item's (item_of's "review:<slug> pr <n>", the item's own pr:),
# which fleet-dispatch's reap owns once the session ends (own_parked_pr gives a red one a fix-ci session and a
# green one a lander), or an open item's that names it in its pr: (pr_owner, collect's "handed:<slug> pr <n>"),
# such as a re-gate item it was handed to, or the gated board row its item was returned to (handed_item's row:<id>). Either way it is no longer the session's to finish: agent-60 handed
# red #3320 to ucp-3413 and read STALLED CI red, close --self keep, so it could never wind down (ar-5184).
handed_off() {
  [[ "$1" == review:*" pr "* || "$1" == handed:*" pr "* ]] && [ "${1##* pr }" = "${2##*#}" ] && [ "$3" = 0 ] && [ "$4" = 1 ] \
    && [ "${5:--}" != gate ] && [ "${5:--}" != queue ]
}

# handed_item <item_of's answer> <its relation> <pr state> <queue lines: q_row> <clone|-> <sibling repo|-> <pr> <dirty>
# <in_pr> <job> <session id> <server:tmux session> [<the item's board row, project:id|->] -> the item the bucket reads:
# handed:<slug> pr <n> when the PR is open, pr_owner names an open item that owns it, and handed_off passes on it, so the
# row reads the PR as that item's: with the answer - or moved:, an item whose pr: lists it (a re-gate item it was handed
# to, ar-5184) or a land step of it; with own: or here:, a land step of it only, the follow-up the session filed to land
# its item's PR behind a blocker (agent-land <N> --item <slug>, held after: it; landing.md "Blocked on another queue
# item"), while a re-gate item beside a running item is still that item's work, and the session's own items are never their
# own owner (a land step requeued while its session holds it). agent-33 sat keep on #5733 with
# ar-9360 waiting here and land-ar-9360-once-git-kblab-me-answers queued behind hold:forgejo (ar-9523);
# handed:row:<id> pr <n> when no item does, the answer is moved: and the item's own board row is gated and names the PR
# (gated_row_owner: the item was returned to its row with the PR, ar-8167); else the answer, so a moved: one keeps its
# relation everywhere the PR is still this session's (validate_failed_bucket, work_blockers).
handed_item() {
  local h="" repo o
  if [ "$3" = OPEN ]; then
    case "$2" in
      - | moved) h="$(pr_owner "$4" "$5" "$6" "$7" "${11}" "${12}")" ;;
      own | here) o="${1#*:}"; h="$(pr_owner "$4" "$5" "$6" "$7" "${11}" "${12}" '' "${o%% *}")" ;;
    esac
  fi
  if [ -z "$h" ] && [ "$3" = OPEN ] && [ "$2" = moved ] && [ "${13:--}" != - ] && repo="$(pr_repo "$5" "$6")"; then h="$(gated_row_owner "${13}" "$repo" "$7")"; fi
  if [ -n "$h" ] && handed_off "handed:$h pr $7" "$7" "$8" "$9" "${10}"; then echo "handed:$h pr $7"; else echo "$1"; fi
}

# pr_owner <queue lines: q_row> <clone|-> <sibling repo|-> <pr> [<session id> <server:tmux session> [<fields: pr, '' for
# none> [<own slugs, comma list|->]]] -> the slug of the first open item (queued, running, waiting or review) whose pr: lists <repo>#<pr> (<repo>:
# pr_repo), or that is a land step of it (its title, lands_pr), else nothing. A bare pr:
# number names no repo and so no PR here. An item running, waiting or parked in this session (item_of's here rule: its
# session:, or its sessions: with no session:) is this session's own even when item_of could not join it, so it owns nothing here.
# A fleet worker's item records the bare <server>:<session> of its <host>@ row: with its sessions: id it is the row's own (ar-5878).
pr_owner() {
  local repo
  [[ "${4:-}" =~ ^[0-9]+$ ]] && repo="$(pr_repo "$2" "$3")" || return 0
  open_pr_owner "$repo#$4" '^(queued|running|waiting|review)$' "${7-pr}" "${8:--}" "${5:-}" "${6:-}" "$1" 1
}

# pr_repo <clone|-> <sibling repo|-> -> the PR's <owner>/<repo>, lowercased: the sibling repo of a PR sibling_pr found, else
# the clone's origin; exit 1 with neither.
pr_repo() {
  local r="${2:--}"
  if [ "$r" = - ]; then [ "${1:--}" != - ] && r="$(origin_repo "$1")" || return 1; fi
  printf '%s\n' "${r,,}"
}

# salvaged_here <queue lines: q_row> <slug> <dir> -> exit 0 when the item that moved on from this session carries this
# checkout's HEAD in its `salvage:` (`<branch>@<sha>`): that sha, or one built on it by a later run's handoff.
# agent-queue handoff writes it only once that head is on origin, and the item's next start begins from it,
# so the branch is not this session's to land (ar-2777). A sha this clone lacks holds nothing.
salvaged_here() {
  local sv
  sv="$(jq -nr --arg s "$2" 'first(inputs | select(.slug == $s) | .salvage // empty)' <<<"$1" 2>/dev/null)"
  [ -n "$sv" ] && git -C "$3" merge-base --is-ancestor HEAD "${sv##*@}" 2>/dev/null
}

# superseded_here <queue lines: q_row> <slug> <clone> <ahead paths> <head epoch> -> exit 0 when the item that moved on from
# this session landed (outcome landed, agent-queue's one rule) with merged commits (another run of it landed the work), every file this branch
# holds ahead of the base is one those commits changed, and HEAD (committer time) is no newer than the newest
# of them: the commits here were a draft the landing came after, so nothing is left to land. An edit made
# after the merge, a merged commit <clone> lacks, or a path no merge changed holds the branch. Each merge
# counts by its first-parent diff, so a rebase-merged PR shows only its last commit's files: that fails
# closed, never open. ar-5157: razer-laptop dotfiles-agent-20 kept two unpushed commits of ar-2751 after
# #3349 landed it from another session, read STALLED four days, and takeover refused it ("its commits are
# not pushed").
superseded_here() {
  local d="$3" paths="$4" head_at="${5:-}" m c t newest=0 changed=""
  [ -n "$paths" ] && [ "$d" != - ] && [[ "$head_at" =~ ^[0-9]+$ ]] || return 1
  m="$(jq -nr --arg s "$2" 'first(inputs | select(.slug == $s and .outcome == "landed")
    | .merged // empty)' <<<"$1" 2>/dev/null)"
  [ -n "$m" ] || return 1
  for c in $m; do
    t="$(git -C "$d" log -1 --format=%ct "$c^{commit}" 2>/dev/null)" && [ -n "$t" ] || return 1
    [ "$t" -gt "$newest" ] && newest="$t"
    changed+="$(git -C "$d" diff --name-only "$c^1" "$c" 2>/dev/null)"$'\n'
  done
  [ "$head_at" -le "$newest" ] || return 1
  [ -z "$(grep -vxFf <(grep . <<<"$changed") <<<"$paths")" ]
}

# handed_on <host|-> <queue lines: q_row> <slug> <cwd> <clone|-> <worker row> -> exit 0 when a clean, PR-less branch whose item
# moved on holds nothing to land: on this machine its HEAD is the item's salvage (salvaged_here), or here or
# on a worker it only drafts what the item's merged commits landed (superseded_here; a worker's row carries
# ahead_paths and head_at, read against this machine's clone of its repo).
handed_on() {
  local host="$1" q="$2" slug="$3" cwd="$4" gd="$5" row="$6"
  if [ "$host" = - ]; then
    salvaged_here "$q" "$slug" "$cwd" \
      || superseded_here "$q" "$slug" "$cwd" "$(ahead_paths "$cwd" "$(default_base "$cwd")")" \
           "$(git -C "$cwd" log -1 --format=%ct HEAD 2>/dev/null)"
  else
    [ "$gd" != - ] || return 1
    fetch_once "$gd" || :
    superseded_here "$q" "$slug" "$gd" "$(jq -r '.git.ahead_paths // [] | .[]' <<<"$row" 2>/dev/null)" \
      "$(jq -r '.git.head_at // empty' <<<"$row" 2>/dev/null)"
  fi
}

# session_finished: session_bucket's arguments -> exit 0 when the work half of DONE holds
# (phases all ticked, no ask, nothing unlanded, not a red-main suspect). It skips status,
# plan mode, a heavy child and the idle threshold, so a session can check its own row mid-turn, when that row always reads WORKING busy.
session_finished() {
  case "$(bucket_facts - 0 "$3" 0 "$FLEET_IDLE_MIN" "${@:6}")" in DONE*) return 0 ;; esac
  return 1
}

# work_blockers <open ask ids, comma-separated> <session_bucket's arguments...> -> every reason
# session_finished is false, "; "-separated, empty when it is true. The ids lead so a new
# session_bucket argument never moves them.
# bucket_facts names only the first reason; a session told it is unfinished needs all of them.
work_blockers() {
  local ids="$1"; shift
  local asks="$3" git="$6" dirty="$7" ahead="$8" pr="$9" state="${10}" ci="${11}" inpr="${12}" \
        red="${13:--}" phases="${14:--}" next="${15:--}" item="${20:--}" b=() id merged=0 left=0 out="" nm="" mwhy="nothing merged" cs=""
  [ "${18:--}" = - ] || nm=" (${18})"
  # A PR of the session's own merged while another is open or unread: landed stays - (nothing is landed
  # until every PR settles), but "nothing merged" would deny the PR the transcript and `prs` name (ar-165).
  [ "${23:--}" = - ] || mwhy="only ${23} merged"
  { [ "$state" = - ] || [ "$state" = CLOSED ]; } && [ "${19:--}" != - ] && merged=1
  if [ -n "$ids" ]; then
    for id in ${ids//,/ }; do b+=("open ask $id"); done
  elif [ "$asks" -gt 0 ]; then b+=("$asks open ask(s)"); fi
  if [ "$git" = gone ]; then :
  elif [ "$git" != 1 ]; then b+=("not in a git repo")
  else
  case "$state" in
    MERGED)
      merged=1
      [ "$red" != - ] && b+=("nightly red after PR #$pr: $red")
      [ "$dirty" -gt 0 ] && b+=("$dirty dirty file(s)$nm")
      [ "$inpr" != 1 ] && b+=("commits after merged PR #$pr") ;;
    OPEN) if handed_off "${20:--}" "$pr" "$dirty" "$inpr" "${17:--}"; then merged=1
          elif [[ "${21:--}" == "failed "* ]]; then
            if validate_failed_done "${20:--}" "$dirty" "$inpr"; then merged=1 left=1
            else b+=("PR #$pr failed validation (${21#failed })"); fi
          elif [[ "${21:--}" == "lapsed "* ]]; then b+=("PR #$pr open, ${21#lapsed } has nobody landing it")
          elif [ "${21:--}" != - ]; then b+=("PR #$pr open, waiting on ${21}")
          elif pr_left "${20:--}" "$pr" "$ci" "$dirty" "$inpr" "${17:--}"; then merged=1 left=1; else b+=("PR #$pr open, CI ${ci:--}"); fi ;;
    CLOSED) [ "$merged" = 1 ] || b+=("PR #$pr closed without merging") ;;
    *)
      cs="$(canary_open "${20:--}")"; [ $((dirty + ahead)) -gt 0 ] || item="$(lander_rest "$item" "${26:--}" "${17:--}")"
      if [ -n "$cs" ] && [ "$dirty" -gt 0 ]; then b+=("$dirty dirty file(s)$nm, $(canary_step "$cs")")
      elif [ -n "$cs" ] && [ "$ahead" -gt 0 ]; then b+=("$ahead file(s) not on the default branch, $(canary_step "$cs")")
      else
        [ "$dirty" -gt 0 ] && b+=("$dirty dirty file(s)$nm, no PR")
        [ "$ahead" -gt 0 ] && b+=("$ahead file(s) not on the default branch, no PR")
      fi ;;
  esac
  # A failed validation (validate_failed_bucket), an item that moved on with the PR (pr_left) or a lander that ended its turn (lander_rest) took its phases along.
  [ "$left" = 1 ] || [[ "${20:--}" == own:* && "$item" = - ]] ||
  case "$phases" in
    # An item that moved on took the work with it: nothing here is left to finish.
    -) [ "$merged" = 1 ] || [[ "${20:--}" == moved:* ]] || b+=("no plan file and $mwhy") ;;
    none) [ "$merged" = 1 ] || b+=("plan has no ## Phases checklist and $mwhy") ;;
    missing) [[ "${20:--}" == moved:* ]] || b+=("its plan file is missing") ;;
    *) if [ "${phases%/*}" -ge "${phases#*/}" ] || [[ "$next" == queued:* ]]; then :
       else b+=("next phase: $next"); fi ;;
  esac
  if [[ "$item" == own:* ]]; then
    # Every phase ticked or held by another item leaves only the item to close (the requeued
    # case, ucp-agent-82 2026-11-11: apo-120 stayed open after its partial landing while its
    # phases ran as items elsewhere). Its close verdict is then after, not keep.
    local own="${item#own:}" held=0
    case "$phases" in -|none|missing) ;; *) { [ "${phases%/*}" -ge "${phases#*/}" ] || [[ "$next" == queued:* ]]; } && held=1 ;; esac
    for id in ${own//,/ }; do
      if [ "$held" = 1 ]; then b+=("its item $id is still open with every phase done or queued")
      else b+=("its item $id is running here"); fi
    done
  fi
  fi
  for id in "${b[@]}"; do out="${out:+$out; }$id"; done
  # A finished session is told to stop its shell; any other one is held up by it.
  [ -n "$out" ] && [ "$1" = shell ] && [ "${17:--}" = hung ] && [ "$5" -ge "$FLEET_IDLE_MIN" ] \
    && out="$out; $HUNG_REASON"
  printf '%s' "$out"
}

# carried_by <queue lines: q_row> <session id> <item_of's answer> <server:tmux session> -> for an own:<slugs> answer, the
# comma list of running items (or a held `-close` item) in another session (not this session id, not this tmux session) filed from one of those
# slugs. A waiting or review item is blocked on someone, not working, so it carries nothing (`from: item:<slug>`, which
# agent-queue records for an add made inside an item's session), else -. A coordinator's own item is open while the
# fix items it filed do the work, so its idle pane is not a stall (ar-4015: nightly-green-ucp-2823 on
# hub/unity-core-playground:2, 2026-11-20). A queued `<slug>-close` item still held by its at: tag (`ready`
# in the future) carries the item too: the session kept it open on purpose and the close item ends it, so it is not
# STALLED. Once `ready` passes with the item still queued it is starved, and the row reads STALLED again (ar-4582:
# agent-21 kept ar-4554 open after agent-land refused at watch_gate, 2026-11-22). Only a running item closes the
# row's item through close_items_sample: a carried row is WORKING, so its close verdict is keep and close.items empty.
carried_by() {
  local out
  [[ "$3" == own:* ]] || { printf -- -; return; }
  out="$(jq -rn --arg sid "$2" --arg own ",${3#own:}," --arg me "$4" '
    [inputs | select((.state == "running" and (.session // "") != $me
        and ((.from // "") | startswith("item:"))
        and ((.from | sub("^item:"; "")) as $f | $own | contains("," + $f + ","))
        and (((.sessions // "") | split(" ") | any(. == $sid)) | not))
        or (.state == "queued" and ((.slug // "") | endswith("-close"))
        and ((.ready // "") | fromdateiso8601? // 0) > now
        and ((.slug | sub("-close$"; "")) as $f | $own | contains("," + $f + ","))))
      | .slug] | unique | join(",")' <<<"$1" 2>/dev/null)"
  printf '%s' "${out:--}"
}

# item_open_prs <queue lines: q_row> <comma list of a session's own item slugs> -> the comma list of "<repo>#<n>" for each
# PR recorded on one of those running items (`open_pr:`, which agent-land sets before its checks, or `pr:`) that is OPEN
# in the PR store with CI not red. The PR rides another session's branch or a landing train's gate, so its owner lands it
# and the item's idle session has nothing to do: carried like a filed item, never STALLED (ar-3580: ucp-671 PR #2506 on
# agent-37's branch, in train #2919, read STALLED on agent-15). A red PR is nobody's landing, so the row stays STALLED.
# The store is read with its checks, once per repo per pass (repo_prs): a PR merged since the last poll reads open for
# at most one poll. A repo the store cannot answer for carries nothing. A green PR untouched for FLEET_GREEN_IDLE_MIN
# and not in the merge queue carries nothing either: a lander or train that holds it pushes, edits or merges it well inside that, so no one is
# landing it and its session reads STALLED, which the shepherd nudges (2026-12-15: 17 green PRs sat 2 days after
# agent-land died on the private forge's 403, their sessions read WORKING and nothing re-ran a landing).
# A lander's item (item_landers) records the PR its own session lands, so it carries nothing: a live agent-land
# reads WORKING already (ar-9777).
: "${FLEET_GREEN_IDLE_MIN:=240}"   # mechanism: a landing touches its PR inside the hour (agent-land edits the body, a train merges it); 4h is past any live one
[[ "$FLEET_GREEN_IDLE_MIN" =~ ^[0-9]+$ ]] || FLEET_GREEN_IDLE_MIN=240
# shellcheck source=../../../lib/fmt.sh
[ -n "${JQ_EPOCH:-}" ] || . "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../../../lib/fmt.sh"   # JQ_EPOCH: the iso-time owner
item_open_prs() {
  local refs repo out=""
  refs="$(jq -r --arg own ",$2," 'select(.state == "running" and (.pr_owner // "") != "land" and (.slug // "") != "" and (.slug as $s | $own | contains("," + $s + ",")))
      | ((.open_pr // "") + " " + (.pr // "" | tostring)) | split(" ")[] | select(test("^[^#]+#[0-9]+$"))' <<<"$1" 2>/dev/null | sort -u)"
  [ -n "$refs" ] || { printf -- -; return; }
  while IFS= read -r repo; do
    out+="$(repo_prs "$repo" | jq -r --arg r "$repo" --argjson idle "$((FLEET_GREEN_IDLE_MIN * 60))" "$JQ_EPOCH"'.[]   # bounded: one integer
      | select(.state == "OPEN" and (.ci // "") != "FAIL")
      | select(.ci != "PASS" or .merge_queue == true
          or ((.updated_at // "") | epoch // now) > now - $idle)
      | "\($r)#\(.number)"')"$'\n'
  done < <(sed 's/#[0-9]*$//' <<<"$refs" | sort -u)
  out="$(grep -xFf <(printf '%s\n' "$out") <<<"$refs" | paste -sd, -)"
  printf '%s' "${out:--}"
}

# item_landers <queue lines: q_row> <comma list of a session's own item slugs> -> the comma list of those running items
# own_parked_pr (fleet-dispatch adopt.sh) stamped `pr_owner: land`, else -. A lander's session is its item's one landing
# attempt: once its turn ended with a clean tree and nothing on its branch, nothing here is left to lose, and
# fleet-dispatch reap moves the running item of a closed session to review, where own_parked_pr starts the next try
# (lander_rest). 2026-12-12..14 landers that agent-land refused on hold forgejo sat idle for days, each read carried
# by its own PR and held a dispatch slot (ar-9777).
item_landers() {
  local out
  out="$(jq -r --arg own ",$2," 'select(.state == "running" and .pr_owner == "land" and (.slug // "") != ""
      and (.slug as $s | $own | contains("," + $s + ","))) | .slug' <<<"$1" 2>/dev/null | sort -u | paste -sd, -)"
  printf '%s' "${out:--}"
}

# clean_bucket <landed> <phases> <next> <item> <cron> <carried> <landers> <job> -> bucket_facts' answer for a clean tree with
# nothing on the branch and no PR: DONE once every own item is a lander that ended its turn (lander_rest), else the plan's.
clean_bucket() {
  local rest; rest="$(lander_rest "$4" "$7" "$8")"
  if [[ "$4" == own:* && "$rest" = - ]]; then
    echo "DONE clean, nothing on the branch, its lander item ${4#own:} ended its turn: reap hands it back to own_parked_pr"
  elif [ "$1" != - ]; then plan_bucket "clean, nothing on the branch, its PRs $1 merged" "$2" "$3" 1 "$rest" "$5" "$6"
  else plan_bucket "clean, nothing on the branch" "$2" "$3" 0 "$rest" "$5" "$6"; fi
}

# lander_rest <item_of's answer> <landers: item_landers' answer> <job> -> an own:<slugs> answer without its lander slugs, -
# when none is left, any other answer as given. A live gate or queue waiter (agent-land) is the lander still landing: as
# pr_left and handed_off, the answer is then left whole, and the session_bucket gate and shell branches read it WORKING. bucket_facts and work_blockers read it only for a clean tree with nothing
# on the branch and no PR: a lander there neither names the row nor holds it.
lander_rest() {
  [[ "$1" == own:* && "${2:--}" != - && "${3:--}" != gate && "${3:--}" != queue ]] || { printf '%s' "$1"; return; }
  local s out=""
  local IFS=,
  for s in ${1#own:}; do [[ ",$2," == *",$s,"* ]] || out="${out:+$out,}$s"; done
  printf '%s' "${out:+own:$out}"; [ -n "$out" ] || printf -- -
}

# session_carried <queue lines: q_row> <session id> <item_of's answer> <server:tmux session> <own item slugs> -> what carries
# the session's own running items: the live items filed from them (carried_by) and the open PRs they record
# (item_open_prs), one comma list, or -.
session_carried() {
  local out
  out="$(carried_by "$1" "$2" "$3" "$4")"; out="${out#-}"
  if [[ "$3" == own:* ]]; then
    local prs; prs="$(item_open_prs "$1" "$5")"
    [ "$prs" = - ] || out="${out:+$out,}$prs"
  fi
  printf '%s' "${out:--}"
}

# plan_bucket <reason so far> <phases> <next> <merged 0|1> [<item>] [<cron>] [<carried>]: nothing is unlanded, so the
# plan decides. All phases ticked is DONE, and so is one whose unchecked phases are queue items
# (next is queued:<slugs>); one left is LANDED naming it. A plan with no checklist,
# or no plan file, is one phase of work: DONE once its PR merged. Without a merged PR, no
# checklist is LANDED asking for one. No plan file goes by the queue item: one that moved on
# (done, requeued, or running in another session) is DONE, one still running here with nothing
# on the branch is STALLED, and with no item it is CHAT, the human's own conversation, which
# closes on the same quiet timer as any session (FLEET_IDLE_CLOSE_MIN). 2026-11-05: agent-26
# sat 22.5h and agent-21 a day after their items were requeued, escalated once and never wound down.
# A queue item still running here is unfinished work whatever merged: a merged PR may be a side
# item's, so it is STALLED naming the item, never DONE. 2026-11-06: unity-core-playground-agent-6
# merged #1922 for steam-untested-reason, read DONE and was told to wind down while its own
# steam-beta-cut-1106 was running with three release.yml runs in flight.
# A next phase a live cron of the session runs is the session's own, in place: WORKING, never LANDED
# (2026-11-16 the coordinator hub/dotfiles:1 read LANDED "P3 land today" and drew a wind-down nudge
# while its hourly cron was landing P3).
plan_bucket() {
  local why="$1" phases="$2" next="$3" merged="${4:-0}" item="${5:--}" cron="${6:--}" carried="${7:--}" own=-
  # The first running item names the row, so a side item starting or ending is not a new fact.
  [[ "$item" == own:* ]] && { own="${item#own:}"; own="${own%%,*}"; }
  case "$phases" in
    -)    if [ "$merged" = 1 ]; then plan_done "$why" "$own" ", no plan file, its PR landed" "" "$carried"
          else case "$item" in
            moved:*) echo "DONE $why, no plan file, its item ${item#moved:}" ;;
            own:*)   if [ "$carried" = - ]; then echo "STALLED $why, no plan file, its item $own is running here"
                     else echo "WORKING $why, no plan file, its item $own is carried by live items: $carried"; fi ;;
            *)       echo "CHAT $why, no plan file, no queue item: the human's conversation" ;;
          esac; fi ;;
    none) if [ "$merged" = 1 ]; then plan_done "$why" "$own" ", single-phase plan, its PR landed" "" "$carried"
          else echo "LANDED $why, plan has no ## Phases checklist"; fi ;;
    # A recorded plan that is nowhere has phases no one can read: never finished, whatever merged,
    # unless its item moved on and took the work (ar-2368).
    missing) case "$item" in
            moved:*) echo "DONE $why, its plan file is missing, its item ${item#moved:}" ;;
            *)       echo "STALLED $why, its plan file is missing" ;;
          esac ;;
    *)
      if [ "${phases%/*}" -ge "${phases#*/}" ]; then plan_done "$why" "$own" ", all ${phases#*/} phases done" held "$carried"
      elif [[ "$next" == queued:* ]]; then plan_done "$why" "$own" ", its next phases are queue items: ${next#queued:}" held "$carried"
      elif [ "$cron" = yes ]; then echo "WORKING $why, a live cron runs its next phase: $next"
      else echo "LANDED $why, next phase: $next"; fi ;;
  esac
}

# plan_keys_read -> "<phase key> TAB <plan file>" for each plan a queue item of this pass names, for plan_copy_of.
plan_keys_read() {
  local f
  jq -r '.plan // empty' "$CACHE/qall" 2>/dev/null | sort -u | while IFS= read -r f; do
    printf '%s\t%s\n' "$(plan_phase_key "$f" | tr '\n' '\037')" "$f"   # a keyless plan still names its file for the check below
  done
}

# plan_copy_of <plan file> -> the one plan a queue item of this pass names ($CACHE/qall) that this plan is a
# copy of under another file name, its phase names the same (plan_phase_key), or nothing. Plan mode
# names a plan at random, and a planner chat that queues its phases often writes them to a named plan
# first, so the items name that one: 2026-11-14 hub/dotfiles:9, :10 and :13 read LANDED with a next
# phase while every phase was a queue item of the named plan, and were told to queue them again. A plan
# an item names itself (by file name), or one whose phases match two named plans, is its own.
plan_copy_of() {
  local keys="$CACHE/plan_keys" own b="${1##*/}"
  pass_fill "$keys" plan_keys_read
  awk -F'\t' -v b="$b" '{ n = split($2, p, "/"); if (p[n] == b) { found = 1; exit } } END { exit !found }' "$keys" && return 0
  own="$(plan_phase_key "$1" | tr '\n' '\037')"
  [ -n "$own" ] || return 0
  K="$own" awk -F'\t' '$1 == ENVIRON["K"] { n++; f = $2 } END { if (n == 1) print f }' "$keys"   # ENVIRON: -v would read a backslash in a name
}

# plan_done <why> <first running item here|-> <DONE's reason after why> [held] [<carried>] -> DONE, or STALLED
# naming the item when one still runs here (WORKING when live items it filed carry it, carried_by); held
# (every checklist phase done or queued) says the item is all that is left open (work_blockers' wording,
# which the close verdict reads).
plan_done() {
  if [ "$2" = - ]; then echo "DONE $1$3"
  elif [ "${5:--}" != - ]; then echo "WORKING $1, its item $2 is carried by live items: $5"
  elif [ "${4:-}" = held ]; then echo "STALLED $1, its item $2 is still open with every phase done or queued"
  else echo "STALLED $1, its item $2 is running here"; fi
}
