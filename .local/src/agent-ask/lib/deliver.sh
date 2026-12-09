# shellcheck shell=bash
# agent-ask lib/deliver.sh: Getting an answer back to its session: deliver, delivery-seen, wait-delivered, target, reopen, reopen-on-answer, resumable and mark-resumed, plus requeueing waiting items and filing board rows.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# answer_said <ask file> <answer> <by>: the answer as the asking session is told it; a judge's
# names its rule and that the human can override it there.
answer_said() {
  case "$3" in
    judge) echo "$2 (the judge, $(field "$1" judge_rule): $(field "$1" judge_reason | sed 's/\.$//'); the human can override in this session)" ;;
    hold) echo "$2 ($(field "$1" answer_note | sed 's/\.$//'); the human can override in this session)" ;;
    agent) echo "$2 (answered by another agent session, not the human; the human can override in this session)" ;;
    *) echo "$2" ;;
  esac
}

# answer_row <ask file> <answer> <by> [note]: the board row for an answer no session or queue item
# takes, the note appended. Boards list pending asks only, so a row for a judge answer says how to
# disagree with it. Only the human's answer files on the ask channel (`--want ask`, as ask-sweep's rows do).
answer_row() {
  local how="" want=""
  case "$3" in
    judge) how=" (the judge; to override: agent-ask answer $(field "$1" id) <option>)" ;;
    hold) how=" ($(field "$1" answer_note | cut -c1-80); to override: agent-ask answer $(field "$1" id) <option>)" ;;
    agent) how=" (answered by an agent session, not the human; to override: agent-ask answer $(field "$1" id) <option>)" ;;
    ""|human) want=ask ;;
  esac
  file_board_row "$1" "$(field "$1" question) -> answered: $2$how${4:+; $4}" "$want"
}

# start_resume <id> [<who has it>]: answering IS starting (see header). Only the model resume obeys
# runner.ask-resume.ENABLED: typing the answer into a live session and waking dispatch for held
# items are deliveries, not calls, and run with the runner off. ask-resume marks before it runs
# and detaches the long work, so this returns promptly; its failure must not fail the answer. A prompt
# resume carries on the asker's work, so when a live session has the answer (<who has it>: typed into it,
# or read at post) that session carries on and the resume is only marked consumed. Why (ar-5961): ask
# MFLKKY's judge answer ran its resume headless beside the live asker tr-181, which committed that
# session's uncommitted diff and opened trader PR #232 as a second copy. A `run:` resume is the asking
# script's own step, and runs either way.
start_resume() {
  local f r
  if [ -n "${2:-}" ] && f="$(ask_file "$1")" && [ -n "$f" ] && r="$(field "$f" resume)" &&
    [ -n "$r" ] && [[ "$r" != run:* ]] && [ -z "$(field "$f" resumed_at)" ]; then
    fm_set "$f" resumed_at "$(now_iso)"
    echo "agent-ask: $1's resume did not start: $2 has the answer and carries on with it" >&2
    return 0
  fi
  # ask-resume itself refuses a model resume while the runner is off; a run: resume goes through.
  if command -v ask-resume >/dev/null 2>&1; then
    ask-resume "$1" >&2 || true
  fi
}

# released_by <id> <answer>: the queue items this answer releases, one slug a line: those held on
# the ask with no option named, or with the answer's first word among theirs (agent-queue ask_pending).
released_by() {
  local pick="${2%% *}"; pick="${pick%[.,;:!]}"
  queue_holders "$1" | awk -F'\t' -v a="${pick,,}" '$2 == "" || index("+" tolower($2) "+", "+" a "+") { print $1 }'
}

# requeue_waiting <file>: each waiting queue item the answer names goes back to the queue with an
# `ask:<id>` tag, so its next brief carries the decision (fleet-dispatch ask_decisions); prints its slug.
# The ask names an item by its `task:`, or, with none, by the item's latest session (the last of its
# `sessions:`, the one that left it waiting) being a session on the ask: earlier ones are history. The item
# may name the ask itself: its `ask:` field, or the `ask:<id>` tag an item `requeue --ask` held keeps when
# fleet-dispatch reap_ask_held parks it here (ar-7309). An
# ask with a task names its asker's item by it, and a session a shared blocker attached by that rule.
# Left as it is: an item with a live session (the answer was typed into it, and reap moves it on), and
# one another pending ask names, which still waits on that one. Any answer requeues, as any answer
# releases a held item (agent-queue ask_pending). Why (ar-6242): VZtnyM's answer went to its resume,
# `reopen` deferred to the board row held on it, and ar-5519 sat waiting 11h unstarted.
# An ask with options tags `ask:<id>=<every option>`: agent-queue refuses a bare `ask:<id>` on one,
# so every such answer left its item waiting (ar-6520, ask KchbZD).
# Status 2, moving none, when the panel could not show an item's session (live_row): the caller waits
# for a read that works, or the item would be stranded with its answer spent. None moves before every
# one is read, so a retry finds the same items and a deferral never loses one it requeued.
requeue_waiting() {
  local f="$1" id task sids items others o slug tags want isids s opts row rc unseen="" go=() c
  id="$(field "$f" id)" task="$(field "$f" task)" opts="$(field "$f" options)"
  sids=" $(ask_sessions "$f" | tr '\n' ' ')"
  items="$($AGENT_ASK_QUEUE_CMD list --json --state waiting 2>/dev/null)" || return 0
  [ -n "$items" ] || return 0
  others=" "
  while IFS= read -r o; do
    [ "$o" != "$f" ] || continue
    others+="$(field "$o" task) $(ask_sessions "$o" | tr '\n' ' ') "
  done < <(ask_files --all | xargs -r -d '\n' grep -lx 'status: pending' 2>/dev/null)
  while IFS=$'\x1f' read -r slug tags isids; do
    [ -n "$slug" ] || continue
    [[ "$others" != *" $slug "* ]] || continue
    for s in $isids; do
      [[ "$others" != *" $s "* ]] || continue 2
      # A session the panel could not show (status 2) is not known gone: its item stays waiting.
      rc=0; row="$(live_row "$s")" || rc=$?
      [ "$rc" -ne 2 ] || { echo "agent-ask: $id names waiting item $slug, whose session $s is unseen (agent-panel list failed); it stays waiting" >&2; unseen=1; continue 2; }
      [ -z "$row" ] || continue 2
    done
    go+=("$slug"$'\x1f'"$tags")
  done < <(jq -r --arg t "$task" --arg s "$sids" --arg a "$(field "$f" claude_session)" --arg id "$id" '
    ([(.sessions // "") | splits(" +") | select(. != "")] | last) as $x
    | select(($t != "" and .slug == $t) or ($x != null and ($s | contains(" " + $x + " ")) and ($t == "" or $x != $a))
      or (.ask // "") == $id or any((.tags // "") | splits(" +"); . == "ask:" + $id or startswith("ask:" + $id + "=")))
    | [.slug, (.tags // ""), (.sessions // "")] | join("\u001f")' <<<"$items")
  [ -z "$unseen" ] || return 2
  for c in "${go[@]}"; do
    IFS=$'\x1f' read -r slug tags <<<"$c"
    want="$tags"
    case " $tags " in *" ask:$id "* | *" ask:$id="*) ;; *) want="${tags:+$tags }ask:$id${opts:+=${opts//|/+}}" ;; esac
    if $AGENT_ASK_QUEUE_CMD set "$slug" "tags=$want" >/dev/null 2>&1 &&
      $AGENT_ASK_QUEUE_CMD move "$slug" queued --if waiting >/dev/null 2>&1; then
      printf '%s\n' "$slug"
      continue
    fi
    # Not moved (it left waiting meanwhile): the tag comes off, or its brief would carry a decision it
    # was never released by.
    [ "$want" = "$tags" ] || $AGENT_ASK_QUEUE_CMD set "$slug" "tags=$tags" >/dev/null 2>&1 ||
      echo "agent-ask: $slug keeps a stray ask:$id tag: agent-queue set $slug tags=$tags" >&2
    echo "agent-ask: $id names waiting item $slug, which did not go back to the queue: agent-queue move $slug queued" >&2
  done
}

# start_held: the answer released the queue items held on its ask, and a fleet-dispatch kick starts them
# now (dispatch_wake), behind every gate a pass holds a start to (room, load, run units), not at the
# timer's next fire. The wake file coalesces: a kick or pass already running takes the items itself.
start_held() {
  dispatch_wake "agent-ask answer released held items"
}

delivery_changed() { : > "$ASKS_ROOT/.deliver" 2>/dev/null || true; }

# delivery_due: the ask files with a delivery to run, queued or a claim gone stale.
delivery_due() {
  ask_files --all | xargs -r -d '\n' grep -lE '^delivery: (queued|delivering)$' 2>/dev/null || true
}

# cmd_deliver <id> | --all: run the answer's delivery. --all repeats until a pass finds nothing
# queued, so an answer recorded while it runs goes out in the same run.
cmd_deliver() {
  local f any
  case "${1:-}" in
    "") echo "usage: agent-ask deliver <id> | --all" >&2; return 2 ;;
    --all)
      # An ask that deferred (deliver_one status 2) waits for the next run, not this run's next pass.
      local rc deferred=" "
      any=1
      while [ -n "$any" ]; do
        any=""
        while IFS= read -r f; do
          [[ "$deferred" != *" $f "* ]] || continue
          rc=0; deliver_one "$f" || rc=$?
          [ "$rc" != 0 ] || any=1
          [ "$rc" != 2 ] || deferred+="$f "
        done < <(delivery_due)
      done
      return 0 ;;
  esac
  f="$(ask_file "$1")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$1'" >&2; return 1; }
  local rc=0; deliver_one "$f" || rc=$?
  [ "$rc" -ne 1 ] || echo "agent-ask: $1 has no delivery waiting" >&2
  [ "$rc" -ne 2 ] || echo "agent-ask: $1's delivery waits: $(field "$f" delivery_wait)" >&2
  return 0
}

# defer_delivery <file> <stamp> <who>: <who>, a session the delivery acts on, is unseen (live_row status 2),
# so the claim <stamp> made goes back to the queue for the next pass (fleet-state drains it), trace saying
# why (delivery_wait). One waiting AGENT_ASK_UNSEEN_MAX seconds (1800) ends failed instead, so a board
# shows it "not sent": a panel that never reads would otherwise hold the answer with nothing saying so.
# Returns 2.
defer_delivery() {
  local f="$1" stamp="$2" why="agent-panel list failed, so $3 is unseen"
  (
    command -v flock >/dev/null 2>&1 && flock 9
    [ "$(field "$f" delivery)" = delivering ] && [ "$(field "$f" delivery_at)" = "$stamp" ] || exit 0
    local first at touched=1; first="$(field "$f" delivery_wait_since)"; [ -n "$first" ] || first="$(now_iso)"
    at="$(date -d "$first" +%s 2>/dev/null)" || at="$(date +%s)"
    # mechanism: a guard on a panel that never reads, not a choice: past it the failed note shows the human.
    if [ $(( $(date +%s) - at )) -ge "${AGENT_ASK_UNSEEN_MAX:-1800}" ]; then
      echo "agent-ask: $(field "$f" id) not delivered: $why since $first" >&2
      FM_LOCKED=1 fm_set "$f" delivery failed delivery_at "$(now_iso)" delivery_wait "" delivery_wait_since "" \
        delivery_note "$why since $first, so the answer reached no session"
    else
      # The same wait as the last pass changes nothing a board shows, so it is no board change.
      [ "$(field "$f" delivery_wait)" != "$why" ] || touched=""
      FM_LOCKED=1 fm_set "$f" delivery queued delivery_at "$(now_iso)" delivery_wait "$why" delivery_wait_since "$first"
    fi
    [ -z "$touched" ] || queue_changed
  ) 9>"$(dirname "$f")/.lock"
  return 2
}

# waiting_session_rows <file> <skip>: the agent-panel row of each live session waiting on the ask, one per line,
# but <skip>. Status 2, naming the session on stderr, when the panel could not show one (live_row).
waiting_session_rows() {
  local sid r rc
  while IFS= read -r sid; do
    [ "$sid" != "$2" ] || continue
    rc=0; r="$(live_row "$sid")" || rc=$?
    [ "$rc" -ne 2 ] || { echo "agent-ask: $(field "$1" id): session $sid is unseen (agent-panel list failed); delivery waits for a read that works" >&2; return 2; }
    [ -z "$r" ] || printf '%s\n' "$r"
  done < <(ask_sessions "$1")
}

# deliver_one <file>: claim the ask's delivery and run it: typed into its live session, else a
# board row when no resume or queue item takes it, then its resume and the held items' start.
# Fails, doing nothing, when there is no delivery to claim; status 2 when a session it would act on
# is unseen and the claim went back to wait (defer_delivery).
deliver_one() {
  local f="$1" stamp lock id answer by beside="" row said held="" requeued="" note="" rc
  lock="$(dirname "$f")/.lock"; stamp="$(now_iso)"
  (
    command -v flock >/dev/null 2>&1 && flock 9
    case "$(field "$f" delivery)" in
      queued) ;;
      delivering)
        local at; at="$(date -d "$(field "$f" delivery_at)" +%s 2>/dev/null)" || at=0
        [ $(( $(date +%s) - at )) -ge "${AGENT_ASK_DELIVERY_STALE:-600}" ] || exit 1 ;;
      *) exit 1 ;;
    esac
    FM_LOCKED=1 fm_set "$f" delivery delivering delivery_at "$stamp"
  ) 9>"$lock" || return 1

  id="$(field "$f" id)"
  answer="$(field "$f" delivery_answer)"
  if [ -n "$answer" ]; then by=human beside=1
  else answer="$(field "$f" answer)"; by="$(field "$f" answered_by)"; fi
  said="$(answer_said "$f" "$answer" "$by")"
  # Every session waiting on the ask: the asker, and each one a shared blocker attached.
  # delivery_skip: the asker read the judge's live answer at post; a later human answer reaches it too.
  local rows=() out skip=""
  [ -n "$beside" ] || case "$by" in judge|hold) skip="$(field "$f" delivery_skip)" ;; esac
  # A session the panel could not show is not gone: a row or a resume now would double a live one's
  # work, so the claim goes back and the next pass tries again.
  out="$(waiting_session_rows "$f" "$skip")" ||
    { defer_delivery "$f" "$stamp" "a session waiting on it"; return; }
  [ -z "$out" ] || mapfile -t rows <<< "$out"
  row="${rows[0]:-}"
  # An answer that releases queue items held on the ask is their restart (start_held), so it files
  # no row: the row was a second copy of work the queue already holds. An answer they do not wait for
  # releases nothing and still files one. Any answer releases (agent-queue ask_pending).
  held="$(released_by "$id" "$answer")"
  # A waiting item it names whose session ended goes back to the queue the same way (requeue_waiting),
  # before the resume runs, so `reopen` reads it as a holder and does not start that session as well.
  rc=0; [ -n "$beside" ] || requeued="$(requeue_waiting "$f")" || rc=$?
  [ "$rc" != 2 ] || { defer_delivery "$f" "$stamp" "a waiting queue item's session"; return; }
  # A live asker carries its own work on, so a prompt resume does not run beside it (start_resume); a
  # `run:` one is a script's step and does. took: the asker has the answer (read at post, or typed in),
  # so the resume is spent. A live asker the answer did not reach leaves it unspent, and a row carries it.
  # A session a shared blocker attached is not the asker: the resume is not its work.
  # went: where the answer went, each place named only when it was used.
  local went=() resume="" why took="" asker live_asker="" runs
  [ -n "$beside" ] || resume="$(field "$f" resume)"
  asker="$(field "$f" claude_session)"
  [ -z "$skip" ] || took="the asking session"
  if [ -n "$row" ]; then
    local n unsent=0
    for r in "${rows[@]}"; do
      n="$(deliver_to_session "$f" "$said" "$r")"; [ -z "$n" ] || { note+="${note:+; }$n"; unsent=$((unsent + 1)); }
      if [ "$(jq -r .session_id <<< "$r")" = "$asker" ]; then
        live_asker=1
        [ -n "$n" ] || took="the asking session"
      fi
    done
  fi
  runs="$resume"
  [ -z "$took$live_asker" ] || [[ "$resume" == run:* ]] || runs=""
  if [ -n "$row" ]; then
    # Typed into none of them, and no resume or held item takes it: left there, the answer waits
    # only on a board's "not sent" while the session never reads it (2026-11-20: fVKDIo sat unsent
    # in a prompt until its window closed), so it is filed as work, as an answer with no session is.
    if [ "$unsent" = "${#rows[@]}" ] && { [ -n "$beside" ] || [ -z "$runs$held$requeued" ]; }; then
      if why="$(answer_row "$f" "$answer" "$by")"; then note+="; a board row carries it"; else note+="; $why"; fi
    fi
    if [ "${#rows[@]}" -gt 1 ]; then went+=("typed into the ${#rows[@]} live sessions waiting on its blocker")
    elif [ "$(jq -r .session_id <<< "$row")" = "$(field "$f" claude_session)" ]; then
      went+=("typed into $(field "$f" session)$(jq -r '.host // empty | " on " + .' <<< "$row")")
    else went+=("typed into $(jq -r '(.target // .session_id) + (.host // "" | if . == "" then "" else " on " + . end)' <<< "$row"), waiting on its blocker"); fi
  elif [ -n "$beside" ] || [ -z "$resume$held$requeued" ]; then
    if why="$(answer_row "$f" "$answer" "$by")"; then went+=("a board row: no live session, resume or held item takes it")
    else note+="no live session, resume or held item takes it, and $why"; fi
  fi
  if [ -z "$beside" ] && { [ -n "$runs$took" ] || [ -z "$resume" ]; }; then start_resume "$id" "$took"; fi
  if [ -n "$runs" ]; then went+=("its resume")
  elif [ -n "$resume" ] && [ -n "$took" ]; then went+=("not its resume: $took has the answer")
  elif [ -n "$resume" ]; then went+=("not its resume, left unspent: the live asking session did not take the answer"); fi
  [ -z "$held" ] || went+=("$(grep -c . <<<"$held") queue item(s) held on it")
  [ -z "$requeued" ] || went+=("waiting item(s) $(paste -sd' ' <<<"$requeued" | sed 's/ /, /g') back in the queue")
  [ -z "$held$requeued" ] || start_held

  end_delivery "$f" "$stamp" "$beside" "$note" "$(IFS=';'; printf '%s' "${went[*]}" | sed 's/;/; /g')"
  return 0
}

# end_delivery <file> <stamp> <beside> <note> <went>: ends the claim <stamp> made, and only it: an answer
# given meanwhile queued a new delivery, and that one stays. Failed with <note> when there is one, else
# done with <went>, where the answer went.
end_delivery() {
  local f="$1" stamp="$2" beside="$3" note="$4" went="$5"
  (
    command -v flock >/dev/null 2>&1 && flock 9
    [ "$(field "$f" delivery)" = delivering ] && [ "$(field "$f" delivery_at)" = "$stamp" ] || exit 0
    # A beside answer's text is spent once it went: a later delivery reads the answer of its own.
    local spent=()
    [ -z "$beside" ] || spent=(delivery_answer "")
    [ -z "$(field "$f" delivery_wait_since)" ] || spent+=(delivery_wait "" delivery_wait_since "")
    if [ -n "$note" ]; then
      echo "agent-ask: $(field "$f" id) not delivered: $note" >&2
      FM_LOCKED=1 fm_set "$f" delivery failed delivery_at "$(now_iso)" delivery_note "$(oneline "$note")" "${spent[@]}"
    else
      FM_LOCKED=1 fm_set "$f" delivery done delivery_at "$(now_iso)" delivery_note "$went" "${spent[@]}"
    fi
  ) 9>"$(dirname "$f")/.lock"
  queue_changed
}

# cmd_delivery_seen <id>: the human read a failed delivery's note on a board; it leaves the boards.
cmd_delivery_seen() {
  local f; f="$(ask_file "${1:-}")"
  [ -n "$f" ] || { echo "usage: agent-ask delivery-seen <id>" >&2; return 2; }
  [ "$(field "$f" delivery)" = failed ] || return 0
  fm_set "$f" delivery seen
  queue_changed
}

# cmd_wait_delivered <id>: wait until the ask's delivery is no longer queued or delivering, then
# print where it ended (done, failed, seen; none for an ask with no delivery). The panel runs it in
# the background after an answer, so its row changes once the answer went. It waits on the ask's
# directory (fm_set replaces the file), the watch set up before the first read so no write
# falls between them, and gives up after AGENT_ASK_WAIT_TIMEOUT seconds (120): a guard for a
# delivery that never runs, which then prints the state it is still in.
cmd_wait_delivered() {
  local f d end left ev
  f="$(ask_file "${1:-}")"
  [ -n "$f" ] || { echo "usage: agent-ask wait-delivered <id>" >&2; return 2; }
  end=$(( $(date +%s) + ${AGENT_ASK_WAIT_TIMEOUT:-120} ))
  if command -v inotifywait >/dev/null 2>&1; then
    # The watch dies with this wait, however it ends (the panel closing kills the wait), so the
    # trap is set before it starts; W and W_PID are global for it.
    trap '[ -z "${W_PID:-}" ] || { kill "$W_PID"; wait "$W_PID"; } 2>/dev/null' EXIT; trap 'exit 143' TERM HUP INT
    coproc W { exec inotifywait -m -e close_write,moved_to --format %f "$(dirname "$f")" 2>&1; }
    # inotifywait says "Watches established." once it is listening.
    while read -r -t "${AGENT_ASK_WAIT_TIMEOUT:-120}" -u "${W[0]}" ev && [ "$ev" != "Watches established." ]; do :; done
  fi
  while d="$(field "$f" delivery)"; [ "$d" = queued ] || [ "$d" = delivering ]; do
    left=$(( end - $(date +%s) ))
    [ "$left" -gt 0 ] && [ -n "${W_PID:-}" ] || break
    read -r -t "$left" -u "${W[0]}" ev || break
  done
  [ -z "${W_PID:-}" ] || kill "$W_PID" 2>/dev/null
  echo "${d:-none}"
}

# cmd_target [--reopen] <id>: the live asking session's `<server>/<session>:<window>`, for a
# board that jumps to it (the questions panel's g). When there is none it fails and says why;
# --reopen starts an ended session again (reopen_session) and prints where it now runs.
cmd_target() {
  local reopen=0
  [ "${1:-}" = --reopen ] && { reopen=1; shift; }
  local id="${1:-}"; [ -n "$id" ] || { echo "usage: agent-ask target [--reopen] <id>" >&2; return 2; }
  local f sid row rc=0; f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  sid="$(field "$f" claude_session)"
  [ -n "$sid" ] || { echo "no session is waiting on this ask; answer it here" >&2; return 1; }
  row="$(live_row "$sid")" || rc=$?
  [ "$rc" -ne 2 ] || { echo "agent-panel could not be read, so session $sid is unseen, not ended; try again" >&2; return 1; }
  if [ -z "$row" ]; then
    session_resumable "$sid" || { echo "no Claude conversation $sid to reopen; answer it here" >&2; return 1; }
    [ "$reopen" = 1 ] || { echo "session ended; target --reopen starts it again (claude --resume $sid)" >&2; return 1; }
    reopen_session "$f" "$sid"
    return
  fi
  # A worker's session is live there: no pane here to jump to, and a reopen here would fork it.
  local host; host="$(jq -r '.host // empty' <<< "$row")"
  [ -z "$host" ] || { echo "session runs on $host at $(jq -r .target <<< "$row"); go to it there" >&2; return 1; }
  jq -r .target <<< "$row"
}

# reopen_session <ask file> <claude session> [prompt] [item]: start an ended conversation again, with the
# prompt as its first message when one is given, working the queue item when one is given (answer_item),
# and print its jump target. fleet-dispatch start --resume is the one path that opens sessions (restore uses
# it too); this picks only where: the directory the conversation started in, which `claude --resume` needs,
# and the world and session it routes to, as window ask-<id>; an answer's reopen (a prompt) is agent work, so
# one routed off the agents world (a main checkout's, hub: ar-6754) gets its own session there, <session>-ask-<id>.
# A live world session gains the window, else one starts; a reaped worktree is put back first (`wt revive`).
reopen_session() {
  local f="$1" sid="$2" prompt="${3:-}" item="${4:-}" cwd world sess win out agents=''
  # A running process outside tmux has no pane to go to, and a second resume would fork it.
  session_alive "$sid" && { echo "session $sid still runs outside tmux; nothing to go to" >&2; return 1; }
  cwd="$(session_cwd "$sid")"
  [ -n "$cwd" ] || { echo "session $sid records no directory; resume with claude --resume $sid" >&2; return 1; }
  # A gone directory, or one that is a linked worktree (its git dir is not the common dir), goes
  # through wt revive: that puts the first back and refuses the second when wt new re-cut the slot
  # for another session (it is on another branch than the conversation last ran on).
  if [ ! -d "$cwd" ] || is_linked_checkout "$cwd"; then
    out="$(wt revive "$cwd" --branch "$(session_branch "$sid")" </dev/null 2>&1)" ||
      { echo "could not put back $cwd: ${out##*$'\n'}; resume with claude --resume $sid" >&2; return 1; }
  fi
  read -r world sess <<< "$(tmux-world route "$cwd")"
  # `here` is the caller's own world: the server this panel runs on.
  [ "$world" != here ] || { world="${TMUX%%,*}"; world="${world##*/}"; }
  [ -n "$world" ] && [ -n "$sess" ] || { echo "no world to reopen $cwd in; resume with claude --resume $sid" >&2; return 1; }
  win="ask-$(field "$f" id)"
  # A session a shared blocker attached gets its own window: several can reopen in one world session.
  [ "$sid" = "$(field "$f" claude_session)" ] || win+="-${sid:0:6}"
  # The item's origin is the ask, so the start records agent work, not the human's own resume; with no item it re-attaches the live one.
  [ -z "$prompt" ] || { agents="$(tmux-world agents)"; [ -z "$agents" ] || [ "$world" = "$agents" ] || { world="$agents" sess="$sess-$win"; }; }
  out="$(env ${item:+START_ORIGIN=ask} fleet-dispatch start --project "$(field "$f" project)" --server "$world" --session "$sess" \
    --window "$win" --cwd "$cwd" --resume "$sid" ${prompt:+--prompt "$prompt"} ${item:+--item "$item"} </dev/null 2>&1)" ||
    { echo "could not reopen: ${out##*$'\n'}" >&2; return 1; }
  echo "$world/$sess:$win"
}

# cmd_reopen_on_answer <id>: a session closing over its own pending ask has the answer reopen it, so
# the answer carries on without the window; the teardown (wind-down.sh fire) and fleet-shepherd's
# close run it for each of the closing session's pending asks. Refuses an
# ask that is not pending or has no session. An ask that already resumes some other way is left
# as it is and succeeds: ask-resume runs any resume headless on the answer, so it carries on
# without the window too.
cmd_reopen_on_answer() {
  local id="${1:-}"; [ -n "$id" ] || { echo "usage: agent-ask reopen-on-answer <id>" >&2; return 2; }
  local f r; f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  load_ask "$f"
  [ "${ASK[status]:-}" = pending ] || { echo "agent-ask: $id is ${ASK[status]:-}, not pending" >&2; return 1; }
  r="${ASK[resume]:-}"
  [ -z "$r" ] || [ "$r" = "$REOPEN_RESUME" ] || { echo "$id already resumes with: $r; the answer runs that, not this session" >&2; return 0; }
  [ -n "${ASK[claude_session]:-}" ] || { echo "agent-ask: $id names no session to reopen" >&2; return 1; }
  # The closing session is the caller; one not on the ask (a hand run) means the asker.
  local sid="${CLAUDE_CODE_SESSION_ID:-}"
  grep -qxF "claude_session: $sid" "$f" || sid="${ASK[claude_session]}"
  (
    command -v flock >/dev/null 2>&1 && flock 9
    add_reopen "$f" "$sid"
  ) 9>"$(dirname "$f")/.lock"
  [ "$r" = "$REOPEN_RESUME" ] && [ "$sid" = "${ASK[claude_session]}" ] && return 0
  echo "$id reopens its session on the answer" >&2
}

# reopen_sessions <file>: the sessions the answer restarts, one per line: each `reopen:` line still
# waiting on the ask, or the asker on an ask set before those lines were written.
reopen_sessions() {
  if grep -q '^reopen: ' "$1"; then
    sed -n 's/^reopen: \(..*\)$/\1/p' "$1"
  else
    ask_sessions "$1" | awk 'NR==1'
  fi
}

# answer_item <ask file> <claude session>: the queue item a reopened session carries the answer out
# under, printed: a running item from ask:<id> with origin ask and its own story row (agent-queue
# file_story), its task the decision, claimed by the session. One this ask already filed and still
# active is reused (printed, rc 0), or, when queued, left to the queue (printed, rc 3). Nothing printed,
# and rc 0, when another live item records the session: fleet-dispatch start --resume re-attaches that
# one. rc 1 when agent-queue filed none.
# The item is the record of the work the answer decides: the session lands it, or closes it ok when
# the answer needs no change, and one that ends with it still running is settled failed by reap, whose
# settle_row un-starts the row for a fresh session. Why (ar-4670): KERild (judge: split) reopened its
# shepherd session with no item, the session closed without building the split, and nothing recorded it.
answer_item() {
  local f="$1" sid="$2" id slug said
  id="$(field "$f" id)" slug="ask-$(field "$f" id)"
  [ "$sid" = "$(field "$f" claude_session)" ] || slug+="-${sid:0:6}"
  # A second reopen of this ask (a re-answer) finds the item the first filed.
  case "$($AGENT_ASK_QUEUE_CMD show "$slug" --json 2>/dev/null | jq -r '.state // empty' 2>/dev/null)" in
    queued) printf '%s\n' "$slug"; return 3 ;;
    running|waiting|review) printf '%s\n' "$slug"; return 0 ;;
  esac
  $AGENT_ASK_QUEUE_CMD mine --sid "$sid" --newest >/dev/null 2>&1 && return 0
  load_ask "$f"
  said="${ASK[answer]:-}"
  case "${ASK[answered_by]:-}" in ""|human) ;; *) said+=" (answered by ${ASK[answered_by]}, not the human)" ;; esac
  # The caller's session, item and pane are not the reopened session's (ask-resume's add does the same).
  slug="$(CLAUDE_CODE_SESSION_ID='' AGENT_QUEUE_ITEM='' TMUX='' $AGENT_ASK_QUEUE_CMD add --running --repeat \
    --project "$(field "$f" project)" --from "ask:$id" --slug "$slug" \
    --title "chore(asks): carry out the answer to ask $id" \
    "Carry out the answer to ask $id: $(ask_decision_line "$f" "$said"). Build, validate and land what it needs under this item (agent-land --item). When it needs no change, close it with agent-queue move \$AGENT_QUEUE_ITEM done --status ok and say why. The whole ask: agent-ask card $id." |
    sed -n 's/^running \([^ ]*\) -> .*/\1/p')"
  [ -n "$slug" ] || return 1
  $AGENT_ASK_QUEUE_CMD set "$slug" origin=ask >/dev/null || echo "$id: $slug has no origin: agent-queue set $slug origin=ask" >&2
  # Claimed now, so the item is never a running one with no session before the start records it.
  $AGENT_ASK_QUEUE_CMD claim "$slug" --sid "$sid" >/dev/null || echo "$id: $slug records no session: agent-queue claim $slug --sid $sid" >&2
  printf '%s\n' "$slug"
}

# cmd_reopen <id>: the reopen-on-answer resume. A live session already had the answer typed in
# (deliver_to_session), and a queue item tagged with the ask is restarted by the queue, so both
# are left alone; otherwise the ended conversation starts again with the answer as its first
# message, on the queue item answer_item gives it. One whose reopen fails puts that item in the
# queue, which starts a fresh session on it; one with no item gets the board row an answer nobody
# acts on gets.
cmd_reopen() {
  local id="${1:-}"; [ -n "$id" ] || { echo "usage: agent-ask reopen <id>" >&2; return 2; }
  local f sid answer by; f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  load_ask "$f"
  [ "${ASK[status]:-}" = answered ] || { echo "agent-ask: $id is not answered" >&2; return 1; }
  answer="${ASK[answer]:-}" by="${ASK[answered_by]:-}"
  # A queue item or board row that holds the ask is the queue's to restart. One that records the sessions
  # that worked it (a waiting item the answer requeued, requeue_waiting) covers only those; one with none
  # (a board row, a next phase) is the asker's continuation, so no session reopens.
  local h hs covered=" "
  while IFS= read -r h; do
    [ -n "$h" ] || continue
    hs="$($AGENT_ASK_QUEUE_CMD show "$h" --json 2>/dev/null | jq -r '.sessions // empty' 2>/dev/null)"
    [ -n "$hs" ] || { echo "$id: a queue item holds it; the queue restarts that" >&2; return 0; }
    covered+="$hs "
  done < <(queue_holders "$id" | cut -f1)
  # Each session that closed over it (one, unless a shared blocker attached others); a failed
  # reopen files one row naming every conversation left to resume.
  local failed=() unseen=() item rc row
  while IFS= read -r sid; do
    [ -n "$sid" ] || continue
    [[ "$covered" != *" $sid "* ]] || { echo "$id: session $sid's queue item holds it; the queue restarts that" >&2; continue; }
    rc=0; row="$(live_row "$sid")" || rc=$?
    [ "$rc" -ne 2 ] || { echo "$id: session $sid is unseen (agent-panel list failed), so not reopened as a second copy" >&2; unseen+=("$sid"); continue; }
    [ -z "$row" ] || { echo "$id: session $sid is live; the answer went to it" >&2; continue; }
    session_resumable "$sid" || { failed+=("$sid"); continue; }
    # A process still holding it outside tmux cannot be reopened, and an item queued for it would start a second worker.
    session_alive "$sid" && { echo "$id: session $sid still runs outside tmux; nothing to go to" >&2; failed+=("$sid"); continue; }
    rc=0; item="$(answer_item "$f" "$sid")" || rc=$?
    [ "$rc" -ne 3 ] || { echo "$id: its queue item $item is queued; the queue starts it" >&2; continue; }
    [ "$rc" -eq 0 ] || { echo "$id: agent-queue filed no item for session $sid's answer" >&2; failed+=("$sid"); continue; }
    reopen_session "$f" "$sid" "Answer to ask $id: $(answer_said "$f" "$answer" "$by")${item:+. Queue item $item holds the work this answer decides: land what it needs under it, or close it with agent-queue move $item done --status ok when it needs no change}" "$item" && continue
    [ -n "$item" ] || { failed+=("$sid"); continue; }
    if $AGENT_ASK_QUEUE_CMD move "$item" queued >/dev/null; then echo "$id: session $sid did not reopen; its queue item $item is queued for a fresh session" >&2
    else echo "$id: session $sid did not reopen, and its queue item $item could not be queued: agent-queue move $item queued" >&2; failed+=("$sid"); fi
  done < <(reopen_sessions "$f")
  # The resume that ran this is spent, so an unseen session's answer is carried by the row too.
  [ "${#failed[@]}" -gt 0 ] || [ "${#unseen[@]}" -gt 0 ] || return 0
  local word="its session ended" why=()
  [ "${#failed[@]}" -eq 1 ] || word="${#failed[@]} of its sessions ended"
  [ "${#failed[@]}" -eq 0 ] || why+=("$word and did not reopen: $(printf 'claude --resume %s, ' "${failed[@]}" | sed 's/, $//')")
  [ "${#unseen[@]}" -eq 0 ] || why+=("agent-panel list failed, so ${unseen[*]} went unseen and did not reopen: agent-ask reopen $id once it reads")
  answer_row "$f" "$answer" "$by" "$(printf '%s; ' "${why[@]}" | sed 's/; $//')" >&2
  return 1
}

# deliver_to_session <file> <answer> <live row>: an ask from a live attended session is answered
# in that session too, so a board answer and a typed answer reach the same place. Skipped when
# the session sits in a permission/question dialog that a paste would answer by accident. Prints
# why when the answer did not go in, which deliver_one records as the failed delivery's note.
deliver_to_session() {
  local f="$1" answer="$2" row="$3" pane host send=(agent-panel) rc=0
  in_dialog "$row" && { echo "its session is in a dialog, so the answer was not typed into it"; return 0; }
  # agent-panel send owns typing into a pane: it waits for the paste to be drawn before Enter
  # (Claude Code drops an Enter on the heels of a paste) and says when the Enter was not taken.
  # A fleet worker's row (live_row) is typed in by that worker's agent-panel, over ssh.
  IFS=$'\t' read -r pane host < <(jq -r '[.pane, .host // ""] | @tsv' <<< "$row")
  [ -z "$host" ] || send=(fleet_host_run "$host" agent-panel)
  "${send[@]}" send --pane "$pane" "Answer to ask $(field "$f" id): $answer" >&2 || rc=$?
  if [ "$rc" = 255 ] && [ -n "$host" ]; then
    echo "$host did not answer, so the answer was not typed into $(field "$f" session)"
  elif [ "$rc" = "$EX_TEMPFAIL" ]; then
    echo "another send held $(field "$f" session)'s pane, so the answer was not typed into it"
  elif [ "$rc" != 0 ]; then
    echo "it did not submit in $(field "$f" session); the answer is in that session's input box"
  fi
  return 0
}

# board_text <text>: text for a board row. Boards are plain ASCII, and a # would read as a tag.
board_text() { printf '%s' "$1" | tr -cd ' -~' | tr -d '#' | cut -c1-240; }

# file_board_row <ask file> <text> [want]: an answer nobody is left to act on, as one typed, sized agent
# board row in the ask's project. notes exit 3 (an open twin) and 4 (the outbox took it for
# inbox-triage) carry it too. Any other exit, or no project to file on, prints why and fails, so
# deliver_one records the delivery failed and a board shows it "not sent"; swallowed, the answer
# reached nobody and nothing said so (reflective-penguin P2, 2026-11-20). <want> is the want channel
# (`ask` for the human's answer): the daily intake cap never refuses a want, and without one it
# refused the human's answers once alert rows had used the day's 10 (2026-11-27, ask gbLMPs). `ask`
# is a machine channel (notes MACHINE_WANTS), so dispatch still counts the row as an ask's, not the human's typed want.
file_board_row() {
  local f="$1" text="$2" want="${3:-}" project profile board q rc=0
  project="$(field "$f" project)"; profile="$(field "$f" profile)"
  [ -n "$project" ] || { echo "it names no project, so no board row carries it"; return 1; }
  board="$(ask_board "$project")"
  q="$(board_text "$text")"
  notes ptask ${profile:+--profile "$profile"} "$board" --agent add \
    "chore(ask): $q (ask $(field "$f" id)) #size/s" --origin agent-ask ${want:+--want "$want"} >/dev/null 2>&1 || rc=$?
  case "$rc" in 0|3|4) return 0 ;; esac
  echo "the $board board refused its row (notes exit $rc)"
  return 1
}

# --- the producer half of the loop -----------------------------------------
#
# Answered asks whose `resume` command has not been run yet. This is the queue a
# headless producer drains on its next fire, and it is the ONLY thing that turns an
# answer into an action - `answer` itself just records and notifies.
#
# Three conditions, all required. `status: answered` (not cancelled, not still pending),
# a non-empty `resume` (an ask with nothing to re-run is a question, not a gate), and an
# empty `resumed_at` (nobody has consumed it). Anything else is not this queue's business.
#
# An ask file written before `resumed_at` existed simply has no such key, and `field`
# returns empty for a missing key - which reads as "not yet consumed". That is the right
# default: the whole reason this verb exists is that those asks were never acted on.
cmd_resumable() {
  local key="${1:-}"; [ -n "$key" ] || key="$(resolve_project)"
  local f
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    [ "$(field "$f" status)" = answered ] || continue
    local r; r="$(field "$f" resume)"
    [ -n "$r" ] || continue
    [ -z "$(field "$f" resumed_at)" ] || continue
    printf '%s\t%s\t%s\t%s\n' \
      "$(field "$f" id)" "$(field "$f" project)" "$r" "$(field "$f" answer)"
  done < <(ask_files "$key")
}

# Claim an answered ask: stamp `resumed_at` so it leaves the `resumable` queue.
#
# Callers MUST mark before they run, not after. A resume command that crashes half way
# would otherwise stay in the queue and be re-run on every single fire - and these
# commands create tickets and cut branches, so a re-run is not idempotent. Marking first
# trades "a failed resume needs a human" for "a failed resume floods the tracker", which
# is the correct trade; the board and the run log are where the failure is visible.
cmd_mark_resumed() {
  local id="${1:-}"; [ -n "$id" ] || { echo "usage: agent-ask mark-resumed <id>" >&2; return 2; }
  local f; f="$(ask_file "$id")"
  [ -n "$f" ] || { echo "agent-ask: no ask '$id'" >&2; return 1; }
  [ -z "$(field "$f" resumed_at)" ] || { echo "agent-ask: $id already resumed" >&2; return 0; }
  fm_set "$f" resumed_at "$(now_iso)"
  echo "resumed $id" >&2
}
