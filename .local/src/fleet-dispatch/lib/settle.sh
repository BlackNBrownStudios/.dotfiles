# shellcheck shell=bash
# fleet-dispatch lib/settle.sh: Reaps items whose session is gone and settles each item and its board row by its end, PR and asks (reap).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# item_sessions -> one line per running or review queue item, its fields split by
# US (0x1f, so an empty field survives `read`): slug, server, tmux session, who started it (`by`), project, area,
# state, weight, agent, started, Claude session ids, host. The item's `session:` is the one record of
# where it runs, `<server>:<tmux session>` (tmux turns a ':' in a session name into '_', so one ':'
# splits), and `host:` the fleet worker that server is on, empty for this machine. An item whose host is
# this machine ($FLEET_HOST: placed here, or hand-started here, while another peer held the lease) reads
# empty too, so its run counts as this machine's own once the lease comes back.
# An item started in a hub window records no `session:`, only the Claude sessions that worked it
# (`sessions:`), and one started from a plain shell may record neither; both come out with an empty
# server and session, and only reap reads them (settle_sessionless for the second).
item_sessions() {
  active_items | dispatch_store item-sessions --me "${FLEET_HOST:-}" 2>/dev/null
  return 0
}

# reap_settle <slug> <server> <tmux session> <started> <session label> [why its host lost it] [host, none for this machine] -- reap_once's settle of an item
# whose listed session is gone: settle_item, then settle_row. The list was read at the start of the pass, which can
# run for minutes: an item requeued and started again since then belongs to its new session, so it is left with
# its miss mark cleared (ar-8374: nc-157 failed on its ended trainee session while its next run was live). This
# narrows the window to the moment between this read and settle_item's move, whose --if checks only the state.
# The item is read twice, before the settle (store op item-restarted, settle_item) and after (settle_row, the closed check), not 5 times (ar-9667).
reap_settle() {
  local it why=${6:-} at=${7:-${FLEET_HOST:-}}
  it=$(agent-queue show "$1" --json 2>/dev/null)
  # Its worker is asked about this read, not the pass's list: stores_fresh may have pulled the close since. The ssh takes
  # time, so the item is read again. A review item is asked in settle_item's CLOSED arm alone: its PR is read every pass, with no ssh.
  if [ "$(item_state "$1" "$it")" = running ] && peer_ahead "$1" "${7:-}" running "$it"; then return 0; fi
  [ -z "${7:-}" ] || it=$(agent-queue show "$1" --json 2>/dev/null)
  if dispatch_store item-restarted --session "$2:$3" --started "$4" <<<"$it" 2>/dev/null; then
    reap_seen "$1"; logline "reaped $5: queue item $1 left: it was started again during this pass"; return 0
  fi
  settle_item "$1" "$5" "${why:+$at}" "$why" "$it"
  it=$(agent-queue show "$1" --json 2>/dev/null)
  settle_row "$1" "$it"
  # Closed, its mark goes at once: an item put back (agent-queue reopen) starts with no miss on record.
  [ "$(item_state "$1" "$it")" != "done" ] || reap_seen "$1"
  # Only a host that does not answer (host_lost) keeps its tree: a reboot or OOM kill leaves the worker up, and the trees
  # left there held slots every wt new scanned, 18 s of an hp-victus launch (ar-10366).
  { [ -n "$why" ] && [ "${REAP_HOST[$at]:-}" = 1 ]; } || reap_archive "$1" "$2" "$3" "${7:-}" "$it"
}

# run_liveness <agent> <var> -- sets <var> to the witness a run of this agent is judged gone by: its run type's
# `liveness` (panel, process, none; fleet src/dispatch/closers.rs); none for an agent no profile takes or a profile
# file that fails its check (said once on stderr, and no run is then reaped on a witness: cmd_run holds the pass). An
# item with no agent is the default run type's. It writes the caller's variable, not prints, so the profile file is
# validated once in the caller's shell, not in each $(...), and the answer is kept per agent while the file is
# unchanged: live_runs and reap ask it for every item.
declare -gA _liveness_memo=()
run_liveness() {
  local key v=none
  if run_types_ok; then
    key="$_RUN_TYPES_OK|$1"
    if [ -n "${_liveness_memo[$key]+set}" ]; then v=${_liveness_memo[$key]}
    elif v=$(dispatch_store run-liveness --harnesses "$HARNESSES" --run-types "$DISPATCH_RUN_TYPES" -- "$1") && [ -n "$v" ]; then _liveness_memo[$key]=$v
    else v=none
    fi
  fi
  printf -v "$2" %s "$v"
}

# panel_lists <agent> -- this agent's sessions are on the panel by Claude session id: its run type's liveness is
# `panel` (Claude, and a harness claude-lazer launches). Another agent's `sessions:` ids (a codex thread) are on
# the panel too, but as that harness's rows: claude_rows drops them, so only a Claude's ids are matched.
panel_lists() { local lv; run_liveness "$1" lv; [ "$lv" = panel ]; }

# claude_rows -- stdin's `agent-panel list --json` lines that are Claude conversations (an old line has no harness).
# The readers below treat a row as a Claude's pane or session; the other harnesses' rows are not that.
claude_rows() { jq -c 'select((.harness // "claude") == "claude")' 2>/dev/null; }

# open_asks -- the open asks, one TSV line each (agent-ask list --all --open; --open keeps a parked ask, which still
# holds its item and its session: parking only takes it off the boards). Fails when agent-ask cannot be read.
open_asks() { ask_read list --all --open; }

# ask_show <id> -- the ask as agent-ask show prints it, any answerer's; fails when there is none.
ask_show() { ask_read show "$1"; }

# past_reap_grace <started> -- exit 0 once an item started at least DISPATCH_REAP_GRACE seconds ago, or records
# no start (a requeued item): date -d "" reads as today's midnight, so for DISPATCH_REAP_GRACE after midnight
# such an item read as just started and reap left it (fleet_dispatch_reap_partial.bats red at 00:02 UTC).
past_reap_grace() {
  local t
  [ -n "$1" ] || return 0
  t=$(date -d "$1" +%s 2>/dev/null) || return 1
  [ $(( $(date +%s) - t )) -ge "$DISPATCH_REAP_GRACE" ]
}

# claude_gone <server> <tmux session> <agent> <started> <session ids> -- exit 0 when agent-panel
# says the item's Claude has exited while its tmux session lives on (or, for a hub item, when none
# of the Claude sessions that worked it is live). A tmux session alone is not a session: a shell
# left after claude exits keeps it, and an item in a hub window has none of its own. Exit 1 (keep
# the item) when it cannot tell: an agent that is not Claude (its session ids are not a Claude's: a Codex
# thread; a harness launched by claude-lazer is a Claude), a
# parked pane (park_ledger: its claude exited on purpose; a budget park only until park_lapsed), an item started in the last DISPATCH_REAP_GRACE
# seconds (its claude may still be booting), or a panel it cannot read or that lists nobody.
# An item that records its session ids is alive only while one of them is on the panel; the tmux
# session counts only for one that records none: worktree lanes are recycled, and a new Claude in
# an old item's lane is not its session (2026-11-07 ar-255, ar-487). A recorded Claude whose process
# still runs (claude_pid_live) is alive whatever the panel lists. REAP_PANEL caches one read per pass,
# so its verdict is one witness: reap settles on it only when the reap before also missed (reap_confirm).
claude_gone() {
  local server="$1" sess="$2" agent="$3" started="$4" sids="$5"
  panel_lists "$agent" || return 1
  if [ -n "$sess" ]; then
    local ledger
    if ledger=$(park_ledger "$sess" "$sids"); then
      park_lapsed "$ledger" || return 1
      logline "budget park $ledger lapsed (${DISPATCH_ORPHAN_HOURS}h): its Claude reads as gone; an unpark of it would resume a second Claude on the item"
    fi
  else
    [ -n "$sids" ] || return 1
  fi
  past_reap_grace "$started" || return 1
  [ -n "${REAP_PANEL+set}" ] || { REAP_PANEL=$(agent-panel list --json 2>/dev/null) || REAP_PANEL=''; REAP_PANEL=$(claude_rows <<<"$REAP_PANEL"); }
  [ -n "$REAP_PANEL" ] || return 1
  jq -e -s --arg t "$server/$sess" --arg ids "$sids" '
    ($ids | split(" ") | map(select(. != ""))) as $ids
    | any(.[]; if $ids != [] then (.session_id // "") as $s | $s != "" and ($ids | index($s)) != null
               else $t != "/" and ((.target // "") | sub(":[^:/]*$"; "")) == $t end)
    | not' <<<"$REAP_PANEL" >/dev/null || return 1
  [ -z "$sids" ] || ! claude_pid_live "$sids"
}

# park_lapsed <ledger> -- exit 0 for a budget park (why=budget, fleet-shepherd's checkpoint) older than
# DISPATCH_ORPHAN_HOURS. Every other park has an owner that resumes it (pr by fleet-dispatch,
# human and park by a person's own unpark), but a budget park waits for an unpark by name after one page,
# so an unanswered one held its item running with no Claude for good: ar-5774 from 2026-11-25 05:35 until
# the human requeued it by hand on 11-30 (ar-7078). Lapsed, its Claude reads as gone and the item settles
# as any ended run does, which a fresh session then takes over on its own item budget.
park_lapsed() {
  local why at
  why=$(sed -n '/^why=/{s///p;q;}' "$1") at=$(sed -n '/^parked=/{s///p;q;}' "$1")
  [ "$why" = budget ] && [[ "$at" =~ ^[0-9]+$ ]] && [ $(( $(date +%s) - at )) -ge $(( DISPATCH_ORPHAN_HOURS * 3600 )) ]
}

# run_label <agent> -> the agent's run type, capitalised, for a line of the log ("Codex").
run_label() { local t; t=$(dispatch_store run-type-of --run-types "$DISPATCH_RUN_TYPES" --harnesses "$HARNESSES" -- "$1" 2>/dev/null) && printf '%s\n' "${t^}"; }

# process_gone <slug> <agent> <started> -- exit 0 when the item's run type is watched by its process (liveness
# `process`: codex), started past DISPATCH_REAP_GRACE ago, and its run is no longer live (process_run_live). The tmux
# session is no witness for such an item: wt recycles worktree lanes, so a Claude item can take the same session
# name, and the Claude rows of the panel never hold the run (ar-1087). Like claude_gone it is one witness, and reap
# settles on it only when the reap before also read it gone (reap_confirm).
process_gone() {
  local lv; run_liveness "$2" lv; [ "$lv" = process ] || return 1
  past_reap_grace "$3" || return 1
  ! process_run_live "$1" "$2"
}

# process_run_live <slug> <agent> -- exit 0 while a process matching the run type's `process_match` (codex: `agent-codex run`
# or `resume`) has AGENT_QUEUE_ITEM=<slug> in its environment (fleet src/dispatch/closers.rs). A profile file that
# fails its check, or a read that fails, cannot tell, and cannot-tell is live: only the op's own 1 is not.
process_run_live() {
  run_types_ok || return 0
  dispatch_store process-run-live --harnesses "$HARNESSES" --run-types "$DISPATCH_RUN_TYPES" --proc "$DISPATCH_PROC" -- "$1" "$2"
  [ $? != 1 ]
}

# reap_confirm <slug> [what was missed] -- exit 0 when an earlier reap, at least DISPATCH_REAP_CONFIRM seconds before,
# also read the item's Claude as gone (claude_gone); else record this miss and exit 1. One agent-panel
# read is not a witness: on 2026-11-07 (ar-900) a panel at 78% CPU under load 33 left a live session
# out, and reap failed an urgent item whose re-read a minute later listed it. A reap that does not
# read the item gone clears its mark (reap_seen), so only consecutive misses count. The mark stays
# once confirmed, so an item settle_item leaves active (waiting on its open PR) stays gone; it goes
# when the item closes, and cmd_reap prunes the marks of slugs no longer active.
reap_confirm() {
  local f="$DIR/reap-miss/$1" first
  first=$(cat "$f" 2>/dev/null)
  if [ -n "$first" ]; then
    [ $(( $(date +%s) - first )) -ge "$DISPATCH_REAP_CONFIRM" ]; return
  fi
  mkdir -p "${f%/*}" && date +%s > "$f"
  logline "reap: queue item $1's ${2:-Claude is not on agent-panel}; a reap ${DISPATCH_REAP_CONFIRM}s or more from now settles it if it still is not"
  return 1
}

reap_seen() { [ ! -e "$DIR/reap-miss/$1" ] || rm -f "$DIR/reap-miss/$1"; }

# reap_stuck <slug> <item json> <reason> <title> [stay] -- reap cannot settle the item this pass, and nothing
# will change that on its own: timed, asked about once and held on the ask (fleet src/dispatch/stuck.rs).
reap_stuck() { dispatch_store reap-stuck --reason "$3" --title "$4" -- "$1" ${5:+"$5"} <<<"$2"; }

reap_unstuck() { [ ! -e "$DIR/stuck/$1" ] || rm -f "$DIR/stuck/$1"; }

# reap_move <slug> <state> [move flags...] -- reap's `agent-queue move`, its item-moved event written by REAP_BY
# (AGENT_QUEUE_BY), the one writer stats counts (stats.rs) as a reap move: a move by any other step of a
# fleet-dispatch runner, or by a reap a session ran by hand, read as reap's or as none (#4915 review, ar-10092).
REAP_BY=fleet-dispatch-reap
reap_move() { local -x AGENT_QUEUE_BY=$REAP_BY; agent-queue move "$@"; }

# watch_wait <slug>: 0 while reap_stuck holds the item for its watch (reap_close_ok's title), the one
# wait a merged PR does not end (fleet src/dispatch/reapclose.rs).
watch_wait() { dispatch_store watch-wait "$1" </dev/null; }

# reap_close_ok <slug> <item json> <session> <state> <what> -> 0 once the item closed done ok, 1 when it stays
# (a red item until its watch reads OK, one whose open PR waits on its validate item), its rules in fleet
# src/dispatch/reapclose.rs. A close that found a lock busy (exit 3) leaves the item for the next pass, and the
# pass's later closes wait 0 s for that lock (REAP_WATCH_BUSY, which reap_reset clears).
reap_close_ok() {
  local rc=0
  dispatch_store reap-close-ok --watch-wait "${REAP_WATCH_BUSY:-$REAP_WATCH_WAIT_S}" -- "$1" "$3" "$4" "$5" <<<"$2" || rc=$?
  [ "$rc" != 3 ] || { REAP_WATCH_BUSY=0; return 1; }
  return "$rc"
}

# host_claude_live <host> <session ids> -- exit 0 when a Claude process for one of those ids runs on that fleet
# worker, 1 when the worker answers and none does, any other rc when it cannot tell: 255 ssh, 124 past the
# worker panel read's bound (_FH_PANEL_SECS), 2 a registry agent-core cannot list, 3 a worker with no /proc (macOS), where `agent-core live alive` would
# read every Claude as gone, 127 a worker whose fleet build lacks agent-core, 64 one whose agent-core predates the
# live verbs. Each of those is "cannot tell", which keeps the item (host_item_gone's reap_seen).
host_claude_live() {
  local -a ids
  read -ra ids <<<"$2"
  fleet_host_run "$1" timeout "$_FH_PANEL_SECS" bash -c '[ -r /proc/self/stat ] || exit 3; exec agent-core live alive "$@"' host-claude-live "${ids[@]}" 2>/dev/null
}

# host_item_gone <slug> <host> <tmux session> <session ids> <started> <agent> -- exit 0 when reap settles an item
# that runs on a fleet worker: the worker itself is lost (host_lost, memoised per pass, so the caller asks it again
# to re-queue the item to a node that answers), or only its Claude is gone. A worker that answers keeps a
# tmux item (its tmux session is the witness, read before this), but a Claude item that records session ids and
# no tmux session (a hand session in a hub window or a main checkout) is judged by the worker's own Claude
# processes, two misses in a row (reap_confirm; a read that cannot tell clears the first). This machine's
# agent-panel and processes cannot see it: read there, razer-laptop holding the lease settled four live
# workstation sessions and started a second session on one (2026-12-07, ar-4935 P3).
host_item_gone() {
  ! host_lost "$2" || return 0
  [ -z "$3" ] && [ -n "$4" ] && panel_lists "$6" || return 1
  host_claude_live "$2" "$4"
  case $? in
    0) host_live_mark "$1" "$2"; reap_seen "$1"; return 1 ;;
    1) past_reap_grace "$5" && reap_confirm "$1" "Claude is not running on $2" ;;
    *) reap_seen "$1"; return 1 ;;
  esac
}

host_lost() {
  [ "$1" != "${FLEET_HOST:-}" ] || return 1   # this machine is no worker to lose
  [ -n "${REAP_HOST[$1]+x}" ] || REAP_HOST[$1]=$(with_roster dispatch_store host-lost -- "$1")
  [ "${REAP_HOST[$1]}" = 1 ]
}

# host_down <host> <slug> <started> -- sets the caller's `lost` to how the item's run went with its machine: a fleet worker
# lost (host_lost), or it or this machine, which has no answer in REAP_HOST, rebooted since the run started or OOM-killed
# the run (fleet src/dispatch/hostlive.rs); empty for a run that did not, and for no host.
# Tab-separated, as settle_item says it: the reap event's cause, the console's words and the note's. It writes the variable, not prints, so the worker's answer stays in REAP_HOST for its next item.
host_down() {
  [ -n "$1" ] || return 0
  host_lost "$1" || :
  lost=$(with_roster dispatch_store host-down --answer "${REAP_HOST[$1]:-}" -- "$@") || :
}

# host_live_mark <slug> <host> [<started> <sids>] -- a reap read the item's run live on its worker, whose answer host_lost holds, or on this machine, by its Claudes (hostlive.rs).
host_live_mark() { dispatch_store host-live-mark --answer "${REAP_HOST[$2]:-}" -- "$1" "${@:3}"; }

# host_session_live <slug> <tmux session> <server> [host] -- session_live, and a live read on a worker marks the run
# (host_live_mark). The worker is asked first (host_lost): session_live reads one that does not answer as live, and a
# mark stamped as a rebooted worker comes up would postdate the boot and hide it.
host_session_live() {
  [ -n "${4:-}" ] || { session_live "$2" "$3"; return; }
  host_lost "$4" || :
  session_live "$2" "$3" "$4" || return
  host_live_mark "$1" "$4" || :
}

# restoring <server> <tmux session> <session id> -- exit 0 when a lost pane record (world_lost) still
# holds that Claude session, or, for an item that records none, a conversation in that tmux
# session: restore has not reopened it yet. A record that will not read holds every session of its
# server, since cannot-tell is live. REAP_LOST caches one read per pass.
# Why by the Claude first, the rule claude_gone keeps for a live item: wt recycles lane names, so a
# record nobody restored held every later item that ran and ended in one of its lanes; razer's lab
# record pinned 31 such items in running for a day (2026-12-06, ar-7853). Only the item's newest Claude
# counts (reap_once passes it alone): an item dispatch restarted after the death owns a later Claude, so
# its earlier one on the record is not its session; any-of pinned 4 such items on razer for 15h (2026-12-08).
restoring() {
  [ -n "${REAP_LOST+set}" ] || REAP_LOST=$(dispatch_store lost-held --dir "$PANES")
  [ -n "$REAP_LOST" ] || return 1
  if [ -n "$3" ]; then
    grep -qxF -f <(printf 'sid:%s\n' $3) -e "$1/*" <<<"$REAP_LOST"
  else
    [ -n "$2" ] && grep -qxF -e "$1/$2" -e "$1/*" <<<"$REAP_LOST"
  fi
}

# item_ask <slug> <item json> [open asks] -> the tag of the pending ask the item waits on (board::item_ask). Fails when the
# asks cannot be read, so the caller moves nothing on a guess; one that has read open_asks passes that read as [open asks].
item_ask() { local asks=${3-}; [ $# -ge 3 ] || asks=$(open_asks) || return 1; dispatch_store item-ask "$1" --item "$2" <<<"$asks"; }

# close_row <slug> [open] [item json] -- closes the started (or, with `open`, not started: land_row) row of an item
# done ok, only on the merge proof of its PR.
close_row() {
  local it=${3:-}
  [ -n "$it" ] || it=$(agent-queue show "$1" --json 2>/dev/null) || return 0
  dispatch_store close-row -- "$1" ${2:+"$2"} <<<"$it"
  return 0   # a refused call is said by the op, and the next pass reads the row again
}

# settle_row <slug> [item json] -- hands back the row of an item that ended failed or cancelled: un-started with a
# `failed` verdict, or dropped when the cancel ended the work.
settle_row() {
  local it=${2-}
  [ $# -ge 2 ] || it=$(agent-queue show "$1" --json 2>/dev/null) || return 0
  dispatch_store settle-row -- "$1" <<<"$it"
  return 0
}

# item_pr_state <slug> <item json> -> the PR_STATE line of the item's PR (fleet src/dispatch/closers.rs); fails when
# its forge cannot be read, 3 when a pr: of one PR names one its forge says does not exist.
item_pr_state() { dispatch_store item-pr-state --fields "$PR_STATE_JSON" -- "$1" <<<"$2"; }

# restart_human_item <slug> <item json> <end reason> -- the human's own requeued item keeps its start-now
# lane (agent-queue start: add's guards, no new bypass), except under a pause (REAP_PAUSED) or after a usage limit or a provider refusal: a hand
# start would launch into the same limit, so a pass starts it when there is room. stdin and fd 3 are closed, so the
# launch cannot read the reap loop's pipe.
restart_human_item() {
  [ -n "${REAP_PAUSED:-}" ] || [ "$3" = limit ] || [ "$3" = provider ] || [ "$(jq -r '.from // ""' <<<"$2")" != human ] || agent-queue start "$1" </dev/null 3<&- || true
}

# settle_partial <slug> <session> -- settle_item for an item merged as a partial. A partial merge proves only
# one repo landed, and with its session gone nobody makes the final landing (ucp-162 sat in review from
# 2026-11-08): the next start finishes it (brief.rs pr_line), once. A second run that also ends without it parks in
# review instead of looping: with its last PR open, own_parked_pr owns that PR from there (stamped partial_parked),
# as it does at once for a run that handed off awaiting that PR's checks (awaits_checks),
# else with its own note (PARTIAL_PARKED) and, after DISPATCH_ORPHAN_HOURS unreleased, one ask (reap_stuck); "second" is read from
# note_head, so a run an ask's answer started (ar-6900) is a first run. A parked one that waits on something
# outside it goes back for one more start once that changes after it parked: its last after: item closes
# (ucp-2350 sat in review from 2026-11-22 01:26 behind an after: item done at 09:12, ar-5322), or the rest of
# its PRs merged (partial_rest_merged: ar-4985's .dotfiles#3343 merged 11-24 03:02, 76 minutes after it parked,
# and it sat a week, ar-7078). A run that ends without the landing again parks for good. The first requeue moves
# with cause partial, so its run is filed unrated; the unpark's requeue rates the parked run. Like the two below,
# it runs inside settle_item and reads its st and it, and its set_end and requeue_blocked.
PARTIAL_REQUEUED='its final landing' PARTIAL_PARKED='ended again without its final landing' PARTIAL_LAND_TITLE='chore(land): '
settle_partial() {
  local cleared='' merged='' since head a said
  if [ "$st" = review ]; then
    since=$(jq -r '.review // ""' <<<"$it")
    cleared=$(dispatch_store after-cleared --since "$since" <<<"$it") || cleared=''
    [ -n "$cleared" ] || merged=$(partial_rest_merged "$it" "$since") || merged=''
  fi
  # A live validate item lands it, or is cancelled once its rest merged (partial_validate_held).
  ! partial_validate_held "$1" "$2" "$it" "$st" "$merged" || return 0
  # Its final landing waits on a pending ask it holds (item_ask): a plain requeue starts a session with nothing to
  # do, and that run's end parks it in review with a stuck row (ar-6520 ran twice on ask KchbZD). It goes back to
  # queued/ held on the ask (queue_on_ask), the partial kept, and the answer starts it with the decision; a return
  # to its row, settle_item's way (ask_home), would close it and drop the partial. A cancelled ask is a dead hold
  # (agent-queue settle-after).
  a=$(item_ask "$1" "$it") || {
    reap_stuck "$1" "$it" "reaped $2: queue item $1 left: agent-ask could not be read" \
      "chore(review): reap has not read agent-ask for ${DISPATCH_ORPHAN_HOURS}h, so it cannot settle the item"
    return 0
  }
  if [ -n "$a" ]; then
    queue_on_ask "$1" "$(jq -r '.tags // ""' <<<"$it")" "$a" "$st" || return 0
    note_add "$1" "$it" "session $2 ended; its final landing waits queued on ask ${a%%=*}, whose answer starts it"
    logline "reaped $2: queue item $1 queued on ask ${a%%=*}: its final landing waits on it"
    return 0
  fi
  # Handed off awaiting its open PR's checks: parked on that PR; one no longer open goes on below like any other run.
  [ "$st" != review ] || [ -n "$cleared$merged" ] || partial_owned "$it" || ! awaits_checks "$it" ||
    ! own_first_open "$1" "$2" "$it" || return 0
  head=$(note_head "$it")
  if [ -n "$cleared$merged" ] || { [[ "$head" != *"ended: $PARTIAL_REQUEUED"* && "$head" != *"$PARTIAL_PARKED"* ]] &&
    ! partial_owned "$it"; }; then
    set_end
    # Its first requeue files the run unrated (cause partial, lib/end-reasons.sh), unless it has an end of its own
    # (a rated one, timeout or stopped, stays rated); an unpark rates the parked run.
    if [ -n "$cleared$merged" ]; then pr_owner_drop "$1" "$it" partial_parked= own_pr= || :; elif [ -z "$why" ]; then end+=(--cause partial); fi
    # The PRs it merged, never the raw pr:, which holds the open ones too (partial_said); the rest unless it just merged.
    if [ -n "$merged" ]; then said=$(partial_said "$it"); else said=$(partial_said "$it" rest); fi
    requeue_blocked "$1" "$2" "$PARTIAL_REQUEUED, after $said${cleared:+, now that $cleared closed}${merged:+, now that $merged merged}"
    [ -z "$cleared$merged" ] || reap_unstuck "$1"
    return 0
  fi
  [ "$st" = review ] || reap_move "$1" review --if "$st" >/dev/null || return 0
  ! own_first_open "$1" "$2" "$it" || return 0
  [[ "$head" == *"$PARTIAL_PARKED"* ]] ||
    note_add "$1" "$it" "session $2 $PARTIAL_PARKED; parked in review until its after: item or the rest of its PRs land"
  reap_stuck "$1" "$it" "reaped $2: queue item $1 waits for its final landing (partial, its requeued run ended without it)" \
    "$PARTIAL_LAND_TITLE$(partial_said "$it") and two runs ended without the final landing; land $(partial_left "$it" | grep . || echo the rest) or close it"
}

# awaits_checks <item json> -- the run that ended handed the item off waiting on its open PR's checks (agent-land
# wait_handoff: end_reason handoff, awaiting: that PR). reap reads its session as ended whatever its pane does
# (reap_once), and a partial is parked on that PR as own_first_open parks one: a requeue would start a session
# only to wait on the same checks. agent-queue refused that handoff for a partial, and bar-231's session waited 14h on
# unity-core-playground#3683 (ar-7559). end_reason goes when a run starts, and once parked partial_owned holds it; a
# PR no longer open gets the run's usual requeue or park.
awaits_checks() { jq -e '.end_reason == "handoff" and (.awaiting // "") != ""' <<<"$1" >/dev/null; }

# merged_handoff <slug> <session> <item json> <pr> <merge commit> -- settle_item's merged item whose landing went to agent-land,
# not its session: handed off awaiting its PR (awaits_checks), or stamped `headless_land:` by a headless agent-land, by a
# landing that left the PR in its merge queue, or by queue_parked (parked.rs). agent-land's finish files its After deploy: and after-merge steps,
# then closes the item, so one read open here has none filed: a headless agent-land at the merge commit records it, and one
# that ended without that holds it on an ask (reap_stuck, titled MERGE_UNRECORDED, which a merged PR read each pass keeps:
# settle_item's unstuck case). 1 for any other item, and for a PR headless_land never takes (Forgejo, a bare number, a forge pr_fj cannot
# read): it closes as before.
merged_handoff() { local apr fj; apr=$(jq -r 'if (.awaiting // "") != "" then .awaiting else .pr end' <<<"$3")
  { awaits_checks "$3" || jq -e '(.headless_land // "") != ""' <<<"$3" >/dev/null; } && [[ "$apr" == */*#* ]] && fj=$(pr_fj "$3" "$apr") && [ -z "$fj" ] || return 1
  headless_land "$1" "$3" "$apr" "$5" || reap_stuck "$1" "$3" "reaped $2: queue item $1 held, not closed: PR $4 merged and $MERGE_UNRECORDED" "chore(land): PR $4 merged and $MERGE_UNRECORDED, so its After deploy: and .agent-land/after-merge steps are not filed; run agent-land ${4##*#} --repo ${4%#*} --item $1 to record them, or close the item" stay; }
MERGE_UNRECORDED='agent-land never recorded its merge'

# queue_landed <slug> <state> <host> <live> <session> -- settles an item in review here whose landing left its PR in a merge
# queue with its window still open, 1 for any other: its `headless_land:` names the head its PR reads now, or its merge
# commit (pr_snap_line). A head pushed since is its session's again, and a hand-off's window is handoff_ended's to close.
queue_landed() { local at; [ "$2$3$4" = review0 ] || return 1
  at=$(reap_item "$1" | jq -r 'select(.end_reason != "handoff") | [.pr // "", (.headless_land // "" | split(" ")[0] // "")] | select(all(. != "")) | join("\u001f")') && [ -n "$at" ] || return 1
  [[ " $(pr_snap_line "${at%$'\x1f'*}") " == *" ${at#*$'\x1f'} "* ]] || return 1; settle_item "$1" "$5" '' '' "$(reap_item "$1")" || :; }

# handoff_ended <slug> <state> <server> <session> <host> <live> <started> <claude sessions> -- exit 0 for an item in
# review on this host whose run handed it off awaiting its PR's checks (awaits_checks): that run has ended whatever its pane does. Told to wind down,
# it may idle at its prompt for good, and reap_once leaves a live session parked on a PR to itself, so own_parked_pr
# never owned the PR: P1 of can-we-do-a-frolicking-mitten handed off .dotfiles#4709 at 19:27 and its cancelled image
# job sat 14h with no rerun, then behind a lost pane record that restore never consumed (ar-7748). A session still
# open (<live> 0) is closed as its /wind-down would have, so the fix-ci or lander own_parked_pr starts is the PR's
# only agent; one that will not close leaves the item for the next pass. A session another item on this host records
# running, starting or started since (session_reused's read before a close) is that item's: it is left open and this item's own has ended. A peer host's item keeps host_lost's witness.
handoff_ended() {
  [ "$2" = review ] && [ -z "$5" ] && awaits_checks "$(reap_item "$1")" || return 1; [ "$6" = 0 ] && [ -n "$4" ] || return 0
  # Read again before closing, since the snapshot is minutes old: this item may have started again (ar-9667), or another
  # taken the session name (ar-11265: ar-11195's 67 s old run was killed as ar-11136's leftover). A failed read closes nothing.
  local REAP_SNAP rc=0; awaits_checks "$(agent-queue show "$1" --json 2>/dev/null)" && REAP_SNAP=$(agent-queue list --json --state active 2>/dev/null) && [ -n "$REAP_SNAP" ] || return 1
  session_reused "$2" "$3" "$4" "$5" "$7" "$8" "$1" || rc=$?
  case $rc in 0) return 0 ;; 1) ;; *) logline "left $4 open: whether another item holds it did not read (rc $rc, queue item $1)"; return 1 ;; esac
  tmux-close -L "$3" session "$4" >/dev/null 2>&1 || return 1
  logline "closed $4: queue item $1 was handed off to review awaiting its PR's checks, and its session never wound down"
}

# settle_provider <slug> <session> -- settle_item for a run that ended on a provider refusal (an opencode or
# agy source's quota, rate limit or outage): that is the source's, not the item's, so it goes back, and
# provider_hold_scan holds the source until its window resets, so the next start waits. DISPATCH_FIX_TRIES
# bounds it, counted on provider_tries:, so a provider that refuses every run fails the item instead of
# starting it once a hold window for good (ar-2991 and ar-2992 failed at the Go 5-hour limit, ar-3463).
# Fails (1) past the bound, for settle_item to fail the item; 0 when settled.
settle_provider() {
  local ptries; ptries=$(jq -r '.provider_tries // 0' <<<"$it"); [[ "$ptries" =~ ^[0-9]+$ ]] || ptries=0; [ "$ptries" -lt "$DISPATCH_FIX_TRIES" ] || return 1
  agent-queue set "$1" "provider_tries=$((ptries + 1))" >/dev/null || return 0
  requeue_blocked "$1" "$2" "a provider refusal, try $((ptries + 1)) of $DISPATCH_FIX_TRIES: its source waits out the provider hold"
}

# ask_home <slug> <item json> <ask tag> <state> <why> -> where an item that waits on a pending ask went (item_ask's tag):
# its board row, gated on the ask, or queued on it (fleet src/dispatch/askhome.rs). Fails when neither took it.
ask_home() { dispatch_store ask-home --tag "$3" --state "$4" --why "$5" -- "$1" <<<"$2"; }

# lost_ladder <item json> -> the fields that send a lost trainee or direct run's row back on claude, as its own tail does
# (trainee_verbs.rs requeue), else nothing: the ladder takes a row once, so one left on its harness never starts (ar-11292).
lost_ladder() { jq -r 'select((.trainee // "") + (.direct // "") != "") | "agent=claude model= pin= routed="' <<<"$1"; }

# settle_closed SLUG SESSION ITEM PR STATE [WHY]: settle-closed (reapclose.rs) once peer_ahead passes. A running
# item was asked in reap_settle; this asks before settle-closed ends any wait its stuck marker holds.
settle_closed() {
  [ "$5" = running ] || ! peer_ahead "$1" "$(jq -r '.host // ""' <<<"$3")" "$5" "$3" || return 0
  dispatch_store settle-closed --decision "$DISPATCH_CLOSE_DECISION" --answers "$DISPATCH_CLOSE_ANSWERS" \
    --comment-s "$DISPATCH_CLOSE_COMMENT_S" ${6:+--end "$6"} -- "$1" "$2" "$4" "$5" <<<"$3"
}

# settle_item <slug> <session> [lost host] [why host_down gave] [item json] -- its session is gone. The item json, when given,
# is the caller's read of it (reap_settle, settle_sessionless), so the state and fields come from that one read. Closed by the session: nothing to do.
# Still open, it goes by its PR's state (merged: when the item has one, else item_pr_state): MERGED records merged: and is done ok, unless agent-land holds its landing (merged_handoff) (and
# a board row still started closes on merge proof, close_row), OPEN waits in review/ for the merge
# (where a --pr-only run leaves it), CLOSED is failed; a state its forge cannot read (so_pr_view), or a bare pr: whose PR
# lacks the item's stamp, leaves it for the next pass. No PR but a `report` (a doc+ask kind's
# doc, a stack-review report) is done ok: that was the deliverable. A review item with neither stays
# parked. Any other item with neither is failed, the reason in note.
# Every move is a compare-and-set on the state read here (`--if`), and a note is written only after
# it: an item its session closed or a human requeued meanwhile is left as it is. So is one already queued
# when read here: item_sessions lists none, so its session (on an ask) or a human requeued it after that
# list, and it waits for its next start, PR or not (consoles-p3 failed so, 2026-11-13, ar-2267), unless that PR merges
# first: the reap's queued-merged (landed.rs) closes it then, or hands its one GitHub PR to a headless agent-land (ar-12298). merged: goes first,
# since agent-queue closes an item with a PR ok only once it has one; it is the PR's fact either way.
# A Codex or opencode run that ends without closing also records why (item_end, --end), named in the note; a failed close that read none records `stopped`, since the run still ended and a failed close with none is what fleet-bench counts as uncaused (ar-8501, ar-8380). A run that was blocked, not wrong, is not failed: one
# with a pending ask for its item is held on it where ask_home puts it (its board row behind the ask,
# else queued/ with the ask's hold tag; a review item too), and one that ended at the plan's usage limit, after a partial landing,
# or before its `after:` item finished, goes back to queued/ for its next start.
# A partial goes to settle_partial, unless its rest has nothing left to land: then it settles on its own PRs (partial_void, ar-10147).
# Each note is added in front of the one the session left (note_add), never over it.
# An item handed off while its PR sat in the merge queue is merged by the queue with no lander, so agent-land records it
# (After deploy: and after-merge steps, the plan's phase), headless and once per merge; a try that failed closes here (ar-11411).
settle_item() {
  local st it pr report info state='' oid head='' ci='' mergeable='' reruns='' redjobs='' end=() why='' ask after; st=$(item_state "$1" ${5+"$5"})
  # set_end -- why this run ended, asked only by the branches that record it.
  set_end() { why=$(item_end "$it"); [ -z "$why" ] || end=(--end "$why"); }
  # requeue_blocked <slug> <session> <reason> -- back to queued/, where the next start waits on what blocked
  # it. Reads settle_item's st, it, end and why: call set_end first so the end reason goes with it.
  requeue_blocked() {
    reap_move "$1" queued ${end[@]+"${end[@]}"} --if "$st" >/dev/null || return 0
    note_add "$1" "$it" "session $2 ended: $3; requeued${why:+ (end_reason: $why)}"
    logline "reaped $2: session gone, queue item $1 requeued: $3"
    echo "requeued queue item $1 ($2 ended: $3)"; restart_human_item "$1" "$it" "$why"
  }
  case "$st" in running | review) ;; *) logline "reaped $2: queue item $1 ${st:-gone}"; return 0 ;; esac
  it=$(item_with_branch_pr "$1" "$2" '' ${5+"$5"})
  [ "$(jq -r '.partial // ""' <<<"$it")" != yes ] || partial_void "$1" "$2" || { settle_partial "$1" "$2"; return 0; }
  IFS=$'\x1f' read -r pr report oid < <(jq -r '[.pr // "", .report // "", .merged // ""] | join("\u001f")' <<<"$it")
  if [ -n "$pr" ] && [ -n "$oid" ]; then state=MERGED
  elif [ -n "$pr" ]; then info=$(pr_snap_line "$pr" || item_pr_state "$1" "$it") || info=''; read -r state oid head ci mergeable reruns redjobs <<<"$info"; oid=${oid#-} oid=${oid//,/ } head=${head#-}
  fi
  # A run that filed a question for its item and stopped (4 of 24 Codex runs that asked, 2026-11-10, failed
  # here before) is held on the ask where ask_home puts it while its work is unfinished: no
  # report, no PR, or one open or unread (parked on reap_stuck's ask, ar-9811). A report or a merge is the work done.
  if [ -z "$report" ] && { [ -z "$pr" ] || [ "${state:-OPEN}" = OPEN ]; }; then
    ask=$(item_ask "$1" "$it") || {
      reap_stuck "$1" "$it" "reaped $2: queue item $1 left: agent-ask could not be read" \
        "chore(review): reap has not read agent-ask for ${DISPATCH_ORPHAN_HOURS}h, so it cannot settle the item"
      return 0
    }
    if [ -n "$ask" ]; then
      if ! info=$(ask_home "$1" "$it" "$ask" "$st" "session $2 ended on ask ${ask%%=*}"); then
        reap_stuck "$1" "$it" "reaped $2: queue item $1 left: neither its row nor the queue took its wait on ask ${ask%%=*}" \
          "chore(review): queue item $1 has waited on ask ${ask%%=*} for ${DISPATCH_ORPHAN_HOURS}h with neither its row nor the queue taking it; return it or close it"
        return 0
      fi
      logline "reaped $2: session gone, queue item $1 $info"
      echo "queue item $1 $info ($2 ended)"
      return 0
    fi
    # Its host is lost (host_down: the third argument, and the fourth says how): the run went with the machine, or its memory, so a running
    # item with its work unfinished goes back to queued/, and the next pass starts it on a node
    # that answers. `salvage:` takes the branch the run's Stop hook last pushed (`branch:`), unless a PR
    # holds the work (brief.rs pr_line), and `lost:` names the host and the run's Claude sessions: the new brief
    # says where the run was (start.rs lost_line), and a session it names that wakes with its host is told to stop
    # (stop_hook/git_check.rs). An OOM kill adds the host to `oom:`, the hosts a pick never sends the item back to (pick.rs, ar-9741). A review item is parked, not running: own_parked_pr owns its PR; one unread goes on below.
    if [ -n "${3:-}" ] && [ "$st" = running ] && [[ -n $state || -z $pr ]]; then
      local br sids cause said was oom=''; IFS=$'\t' read -r cause said was <<<"${4:-}"; [[ "$cause" != oom-killed* ]] || oom=$(jq -r --arg h "$3" '[(.oom // "") | splits(" +") | select(. != "")] + [$h] | unique | join(" ")' <<<"$it")
      reap_move "$1" queued --cause lost --if "$st" >/dev/null || return 0
      br=$(jq -r 'select((.pr // "") == "") | .branch // empty' <<<"$it")
      sids=$(jq -r '.sessions // ""' <<<"$it")
      agent-queue set "$1" "lost=$3${sids:+ $sids}" ${br:+"salvage=$br"} ${oom:+"oom=$oom"} $(lost_ladder "$it") >/dev/null ||
        logline "reaped $2: queue item $1 requeued, but lost: and salvage: did not record: its next brief starts from the trunk"
      note_add "$1" "$it" "session $2 $was; requeued from ${br:-${pr:-the trunk}}"
      dispatch_event reaped "$(jq -r '.project // empty' <<<"$it")" "$cause" --item "$1" --id "$(chain_row_key "$it")" --why "item was $st"
      logline "reaped $2: $cause, queue item $1 requeued from ${br:-${pr:-the trunk}}"
      echo "requeued queue item $1 ($said)"
      return 0
    fi
  fi
  # A PR read again ends any wait reap_stuck held, so a later stall logs anew; a merged one ends every
  # wait but the hold for a watch (watch_wait: reap_stuck wrote it under a fix(red) title), which the close below ends.
  # A closed one ends it in settle-closed (reapclose.rs), which holds its own wait while the close comment cannot be read:
  # cleared here each pass, that wait never reached DISPATCH_ORPHAN_HOURS and never filed its row (ar-7876 review).
  case "$state" in
  OPEN) reap_unstuck "$1" ;;
  MERGED) [ -z "$oid" ] || watch_wait "$1" || [[ "$(sed -n 2p "$DIR/stuck/$1" 2>/dev/null)" == *"$MERGE_UNRECORDED"* ]] || reap_unstuck "$1" ;;
  esac
  # Already parked on its open PR, this pass reaps nothing: no event for every pass of the wait, unless its checks
  # finished with nobody on it (own_parked_pr, on the first open of its PRs).
  [ "$state:$st" != OPEN:review ] || { own_first_open "$1" "$2" "$it" "$pr" "$info" || :; return 0; }
  case "$st:$pr$report" in review:)
    [ -z "$(jq -r '.note // ""' <<<"$it")" ] || return 0
    note_add "$1" "$it" "session $2 ended; $st without a PR"
    logline "reaped $2: queue item $1 stays $st without a PR"
    return 0 ;;
  esac
  # A PR its forge cannot read (a repo gh does not know: kblack0610/asset-library-hd#4 logged on every
  # pass, 2026-11-16 to 11-18) is no change: logged once, the human asked once it has stood a while.
  case "$pr:$state" in :* | *:MERGED | *:OPEN | *:CLOSED) ;; *)
    reap_stuck "$1" "$it" "reaped $2: queue item $1 left: could not read PR $pr" \
      "chore(review): reap has not read PR $pr for ${DISPATCH_ORPHAN_HOURS}h; correct the item's pr: or close the item"
    return 0 ;;
  esac
  # An item reap_stuck holds (a merged PR with no merge commit, or a red item whose watch or cause is still red) logs once, not every pass.
  [ -e "$DIR/stuck/$1" ] || dispatch_event reaped "$(jq -r '.project // empty' <<<"$it")" "session $2 gone" --item "$1" --id "$(chain_row_key "$it")" --why "item was $st"
  if [ -n "$pr" ]; then
    case "$state" in
    MERGED)
      [ -n "$oid" ] || {
        reap_stuck "$1" "$it" "reaped $2: queue item $1 left: PR $pr merged with no merge commit its forge could read" \
          "chore(review): PR $pr merged with no merge commit its forge reads; record it (agent-queue set merged=<sha>) or close the item"
        return 0
      }
      [ "$(jq -r '.merged // ""' <<<"$it")" = "$oid" ] || { agent-queue set "$1" "merged=$oid" >/dev/null && it=$(jq -c --arg m "$oid" '.merged = $m' <<<"$it"); } || return 0
      ! merged_handoff "$1" "$2" "$it" "$pr" "${oid##* }" && reap_close_ok "$1" "$it" "$2" "$st" "PR $pr merged" || return 0
      logline "reaped $2: session gone, queue item $1 done, PR $pr merged"
      close_row "$1" ;;
    OPEN)
      set_end
      # Stopped at the usage limit with its PR open: the next start continues on that PR (brief.rs pr_line).
      [ "$why" != limit ] || { requeue_blocked "$1" "$2" "the plan's usage limit, with PR $pr open"; return 0; }
      reap_move "$1" "review" ${end[@]+"${end[@]}"} --if "$st" >/dev/null || return 0
      note_add "$1" "$it" "session $2 ended with PR $pr open${why:+ (end_reason: $why)}"
      logline "reaped $2: session gone, queue item $1 in review on its open PR $pr"; echo "review queue item $1 (PR $pr open, $2 ended)" ;;
    CLOSED)
      set_end
      settle_closed "$1" "$2" "$it" "$pr" "$st" "$why" ;;
    esac
  elif [ -n "$report" ]; then
    reap_close_ok "$1" "$it" "$2" "$st" "report $report" || return 0
    logline "reaped $2: session gone, queue item $1 done with its report $report"
  else
    set_end
    # The plan turned the run away at its usage limit: nothing about the item failed, so it goes back
    # to queued/ and its next start waits on the source's room, which claude-acct holds reached from
    # the refusal until the window resets (ar-1120). agent-codex pushed any work it left to salvage/<slug>
    # when it exited, and the next start resumes its thread there (resume_thread). A run started before
    # its `after:` items finished (a hand start does not check holds) goes back to its board row gated
    # #after/ on them (agent-queue return), so it waits as a row, not a started run. One with no row
    # to go back to fails as below.
    [ "$why" != limit ] || { requeue_blocked "$1" "$2" "the plan's usage limit"; return 0; }
    if [ "$why" = provider ] && settle_provider "$1" "$2"; then return 0; fi
    if after=$(agent-queue after-open "$1" 2>/dev/null) &&
      agent-queue return "$1" --class wait --why "session $2 ended before $after, which it waits after, closed: its row waits on it" >/dev/null 2>&1; then
      logline "reaped $2: session gone, queue item $1 returned to its board row: it waits after $after"; echo "returned queue item $1 ($2 ended; it waits after $after)"; return 0
    fi
    ! paused_requeue "$1" "$2" "$why" || return 0; takeover_branch "$1" "$2" "$it" "$st" ${end[@]+"${end[@]}"} && return 0
    why=${why:-stopped}; reap_move "$1" "done" --status failed --end "$why" --if "$st" >/dev/null || return 0
    note_add "$1" "$it" "session $2$REAP_DIED_NOTE (end_reason: $why)"
    logline "reaped $2: session gone, queue item $1 failed: no PR, end_reason $why"; echo "failed queue item $1 ($2 ended without closing it, end_reason $why)"
  fi
}

# paused_requeue <slug> <session> <why> -> rc 0 when the item ended with no reason of its own (no why, so `stopped`)
# while the fleet is paused: the pause stopped it, so it went back to queued/ with its branch and tries as they were,
# and no hand start relaunches it (restart_human_item). A failed close counted the human's pause as a failed try (ar-11644).
paused_requeue() { local p REAP_PAUSED=1; [ "${3:-stopped}" = stopped ] && p=$(fleet_paused) || return 1; end+=(--cause paused); requeue_blocked "$1" "$2" "the fleet is paused (${p#held: })"; return 0; }

# fleet_paused -> rc 0 while the fleet is paused on purpose, the hold line on stdout: a runners hold (runners_held, the
# one agentctl@.service skips oneshot starts on) or the dispatch stage's (stage_held). A runners check that failed is no pause.
fleet_paused() { runners_held 2>/dev/null || stage_held dispatch; }

# item_with_branch_pr <slug> <session> [--no-branch] [item json] -> the item's JSON, its PR recorded as pr: first
# when it had none and no report (fleet src/dispatch/takeover.rs); no item json reads it from the queue.
item_with_branch_pr() {
  local nb=()
  [ "${3:-}" != --no-branch ] || nb=(--no-branch 1)
  dispatch_store item-with-branch-pr ${nb[@]+"${nb[@]}"} -- "$1" "$2" <<<"${4-}"
}

# takeover_branch <slug> <session> <item json> <state> [--end <why>] -> 0 once the item went back to queued/ to
# resume the work its session pushed to a branch its trunk lacks (fleet src/dispatch/takeover.rs), or was left as
# it was (moved meanwhile, or dispatch.conf did not read); 1 and the item fails as before when there is nothing to take over.
takeover_branch() { dispatch_store takeover-branch "${@:5}" -- "$1" "$2" "$4" <<<"$3"; }

# settle_sessionless <slug> <started> -- a started item recording no session, tmux or Claude: nothing
# witnesses it ending and nothing can nudge it, so PRs #909 and #910 sat open with nobody on them. Its
# PR or report still decides what it can (settle_item): merged or closed settles it, open parks it in
# review/, a report is done. Its PR is found as item_with_branch_pr finds one. Anything else stays put, never failed,
# since no-witness is not gone, and is flagged once on the item and in the log, ahead of any note it had. fleet-bench's ownerless_running
# counts it, so its chain-ownerless_running watch pages it.
settle_sessionless() {
  local it pr note flag now
  past_reap_grace "$2" || return 0
  it=$(item_with_branch_pr "$1" unrecorded --no-branch)
  [ -n "$it" ] || return 0
  pr=$(jq -r '.pr // ""' <<<"$it")
  if [ -n "$pr$(jq -r '.report // ""' <<<"$it")" ]; then
    settle_item "$1" unrecorded '' '' "$it"
    now=$(agent-queue show "$1" --json 2>/dev/null)
    settle_row "$1" "$now"
    [ "$(item_state "$1" "$now")" != "done" ] || return 0
  fi
  flag="no session recorded${pr:+ (PR $pr)}: nothing watches this item; agent-queue claim it from a session, or close it"
  note=$(jq -r '.note // ""' <<<"$it")
  case "$note" in *"$flag"*) return 0 ;; esac
  agent-queue set "$1" "note=$flag${note:+; was: $note}" >/dev/null || return 0
  logline "queue item $1: $flag"
  echo "flagged queue item $1 ($flag)"
}

# reap -- settle the queue items whose session is gone (settle_item, then settle_row for an
# item with a row), go by its PR for one that records no session (settle_sessionless), and leave each
# live one's item where its session put it: a session waiting on the human is a session status, never a
# queue state.
# replay_mark <server> <session> [host] -> the slug a headless run's replay tagged its session with
# (@headless, gateway.rs), empty while the run is still going or the session is gone.
replay_mark() { with_roster dispatch_store replay-mark -- "$1" "$2" "${3:-}"; }

# reap_replays -- close each headless run's replay once its item has left the run (fleet src/dispatch/hostlive.rs).
reap_replays() { with_roster dispatch_store reap-replays; }

# cmd_reap -- reap_once under $DIR/.reap, so one reap runs at a time: a pass reaps under its own lock,
# but the shepherd runs `fleet-dispatch reap` beside it, and two reapers each posed a cancelled ask
# again before either recorded it (2026-11-23 10:37: rrAFt6, zMcaQs and XqrCXG, two new asks each,
# ar-4798). A reap that finds one running waits for it, up to REAP_WAIT_S, and then reaps, so it reads
# what that one settled and what changed since it began; past the wait it stands down and says so.
cmd_reap() {
  # LAND_STARTED: the headless land units this reap started, for the load gate until systemd lists them (load.rs land_epochs).
  local fd rc=0; local -A LAND_STARTED=()
  mkdir -p "$DIR" && exec {fd}>"$DIR/.reap" || { say "reap: cannot open $DIR/.reap, so no reap ran"; pass_mark "reap wait"; return 1; }
  flock -w "$REAP_WAIT_S" "$fd" || {
    # Closed first: the holder scan's own processes would inherit it and name themselves.
    local held; exec {fd}>&-; held=$(file_holders "$DIR/.reap")
    say "reap: another reap held $DIR/.reap past REAP_WAIT_S (${REAP_WAIT_S}s), so this one stood down (held by: ${held:-no process found})"; pass_mark "reap wait"; return 0
  }
  pass_mark "reap wait"
  rm -f "$DIR/red-causes"   # one red causes list a pass, read by the first red close that needs it (reapclose.rs red_causes)
  reap_once || rc=$?
  exec {fd}>&-
  return "$rc"
}

# file_holders <path> -> "<pid> <comm> (parent <ppid> <comm>)" of each process with <path> open, "; "-joined; the
# caller closes its own fd on it first. Names, never command lines, which may carry a token into the log. A flock
# is held by its open file, so a child that inherited the fd holds it after its reap ended: .reap was held past
# REAP_WAIT_S 10 times by 2026-12-08 with no holder named (ar-8430).
file_holders() {
  local pid comm ppid out=''
  while read -r pid; do
    # The scan's own subshell and pipeline inherit any fd the caller's parents left open on <path>: skip them.
    [ "$pid" != "$BASHPID" ] || continue
    { read -r comm < "/proc/$pid/comm"; } 2>/dev/null || continue   # gone since the scan
    ppid=$(awk '/^PPid:/ { print $2 }' "/proc/$pid/status" 2>/dev/null)
    out+="${out:+; }$pid $comm (parent ${ppid:-?} $(cat "/proc/$ppid/comm" 2>/dev/null))"
  done < <(find -L /proc/[0-9]*/fd -mindepth 1 -maxdepth 1 -samefile "$1" 2>/dev/null | cut -d/ -f3 | sort -un)
  printf '%s' "$out"
}

# reap_done_rows -- settle_row for each of today's and yesterday's items that ended not ok with its row still started
# (the done-rows op reads each board once). settle_row reads the row again, so a row this read saw started and another
# item un-started is left alone.
reap_done_rows() {
  local s
  while IFS= read -r s; do settle_row "$s" </dev/null; done < <(dispatch_store done-rows)
}

# reap_reset -- clear what a reap caches once (REAP_PANEL, REAP_LOST, FRESH_QUEUE, REAP_WATCH_BUSY, REAP_HOST), so each
# reap, and route's settle after it (route_settle), reads the queue, panel and hosts as of now.
reap_reset() { unset REAP_PANEL REAP_LOST FRESH_QUEUE REAP_WATCH_BUSY; REAP_HOST=(); }

# reap_held_rows -- return each queued item held on what its board row can carry to that row (heldrows.rs).
reap_held_rows() { dispatch_store reap-held-rows; }

# reap_jobs -- close each running job item whose runner has finished or left no run record past DISPATCH_REAP_GRACE (jobs.rs).
reap_jobs() { active_items | dispatch_store reap-jobs --grace "$DISPATCH_REAP_GRACE"; }

# reap_steps -- the reap's steps before its sessions, each timed (pass_mark). The PR-proof closes are landed.rs's.
reap_steps() {
  reap_done_rows; pass_mark "reap rows"
  reap_jobs; pass_mark "reap jobs"
  dispatch_store settle-after; pass_mark "reap settle-after"
  reap_held_rows; pass_mark "reap held-rows"
  dispatch_store reap-ask-held --hours "$DISPATCH_ORPHAN_HOURS" </dev/null; pass_mark "reap ask-held"
  local act rc=0 held out
  if act=$(active_items); then dispatch_store settle-landed --fields "$PR_STATE_JSON" <<<"$act" || :; fi
  pass_mark "reap landed"
  # A queued item's merged GitHub PR goes to a headless agent-land, whose finish files its After deploy: steps (ar-12298).
  held=$(land_held) || :
  out=$(dispatch_store queued-merged --jobs "$REAP_PR_JOBS" --watch-wait "${REAP_WATCH_BUSY:-$REAP_WATCH_WAIT_S}" --fields "$PR_STATE_JSON" ${held:+--held "$held"}) || rc=$?
  [ -z "$out" ] || { printf '%s\n' "$out"; land_started "$out"; }
  [ "$rc" != 3 ] || REAP_WATCH_BUSY=0   # a close found a lock busy: the reap's next close waits for none
  pass_mark "reap queued-merged"
}

# reap_sweep -- drop the reap's markers past their life.
reap_sweep() {
  # A stuck marker no pass has rewritten in a day is an item that settled (reap_stuck).
  [ ! -d "$DIR/stuck" ] || find "$DIR/stuck" -type f -mmin +1440 -delete 2>/dev/null
  # A re-post's record outlives any pass that could still find a row on its cancelled ask, an archive try any review its item sits in (reap_archive).
  find "$DIR/reposed" "$DIR/archived" -type f -mtime +30 -delete 2>/dev/null
  return 0
}

# session_reused <state> <server> <tmux session> <host> <started> <claude sessions> [<closing slug>] -- exit 0 for a review item
# whose tmux session another run holds, per REAP_SNAP, 1 for none, else the check failed (the rule: fleet dispatch/active.rs).
# With <closing slug> it is the read before closing that item's session: any other item that may be live on it holds it.
session_reused() {
  [ "$1" = review ] && [ -n "$5${7:-}" ] && [ -n "${REAP_SNAP:-}" ] && dispatch_store session-reused --me "${FLEET_HOST:-}" \
    --session "$2:$3" --host "$4" --started "$5" --sessions "${6:-}" --closing "${7:-}" <<<"$REAP_SNAP"
}

# reap_once [--] -- under a runners hold (fleet_paused's first half) only the per-session settling runs: reap_steps and
# reap_reconcile queue new items and post asks, which a pause stops (ar-11644).
# reap_once reads the active queue once for its loop, as pass_room reads one for its counts (ar-7539): the items
# listed (item_sessions over REAP_SNAP, a local of the loop's own subshell, never a prefix: a prefix exports it, and
# 600 KB in jq's environment fails its exec, E2BIG), their worker sessions asked one ssh a host (SESSION_SNAP), and the
# candidates live_validate
# picks from (REAP_SNAP). Each item read the whole queue again and asked its session on its own
# ssh: 355 s of a 468 s reap on razer-laptop with 58 items in review (2026-12-12, ar-9334). A read that fails lists
# live. host_down is asked only for an item listed running, the only one settle_item reads it for: its
# journal read is an ssh, and every review item gone on a worker paid one each pass (ar-9334). The review items'
# PRs are read at once before the loop (reap_prs, PR_SNAP): one at a time, 53 reads took 41 s a pass (ar-9642).
reap_once() {
  local s slug server sess _by project area state _weight agent started sids host gone live lost active=()
  local REAP_SNAP q key rc paused=''; local -A SESSION_SNAP=() PR_SNAP=() REAP_ITEM=()
  reap_reset
  fleet_hosts >/dev/null   # once, so each subshell and with_roster has the roster
  runners_held >/dev/null 2>&1 && paused=1 || reap_steps
  ! q=$(active_items) || { REAP_SNAP=$q; while read -r key rc; do SESSION_SNAP[$key]=$rc; done < <(room_sessions "$q"); }
  [ -z "${REAP_SNAP+x}" ] || while IFS=$'\t' read -r key rc; do PR_SNAP[$key]=$rc; done < <(reap_prs "$REAP_SNAP")
  [ -z "${REAP_SNAP+x}" ] || while IFS=$'\t' read -r key rc; do REAP_ITEM[$key]=$rc; done < <(jq -r '"\(.slug)\t\(tojson)"' <<<"$REAP_SNAP" 2>/dev/null)
  while IFS=$'\x1f' read -r slug server sess _by project area state _weight agent started sids host; do
    [ -n "$slug" ] || continue
    active+=("$slug")
    if [ -z "$sess$sids" ]; then settle_sessionless "$slug" "$started"; continue; fi
    # A tmux session gone is its own witness; a Claude missing from agent-panel needs a second reap
    # (reap_confirm), and until then the item is left as it is: its Claude is not read as live either.
    # A fleet worker that does not answer says nothing on one reap, so its item stays as it is; one
    # that has not answered for DISPATCH_HOST_DEAD (host_lost) is lost, its session with it, and its
    # item is re-queued to a node that answers (settle_item), as is one a reboot or an OOM kill ended (host_down). A live session on a worker is beyond this agent-panel's
    # sight: its tmux session is the witness (its pane ends with its claude), else that worker's Claude (host_item_gone).
    # A conversation a lost pane record still holds (by the item's Claude first: restoring) is owed a
    # reopen by restore, so its absence is no witness, and clears any miss, until restore consumes the
    # record (ar-2140). One whose tmux session is back is read as usual.
    gone='' lost='' live=0; [ -z "$sess" ] || if session_reused "$state" "$server" "$sess" "$host" "$started" "$sids"; then live=1; else host_session_live "$slug" "$sess" "$server" "$host"; live=$?; fi
    if handoff_ended "$slug" "$state" "$server" "$sess" "$host" "$live" "$started" "$sids"; then gone=1
    elif queue_landed "$slug" "$state" "$host" "$live" "${sess:-${sids##* }}" || { [ -z "$host" ] && { [ -z "$sess" ] || [ "$live" != 0 ]; } && restoring "$server" "$sess" "${sids##* }"; }; then reap_seen "$slug"; continue
    # Gone: its tmux session is. Or a headless run whose replay opened: the run and its tail ended, and the replay
    # is a viewer, not an owner. Running, the tail did not move the item, as a closed window used to say (gateway.rs). In
    # review on a PR, the run parked it there, and only a gone session gets own_parked_pr's fixer or lander:
    # read as live, a red PR sat with nobody on it (2026-11-29: ar-4101 and ar-4026 on agy 4 days,
    # control-menu-reload-sync on nim since 11-25, #3557). One in review with no PR (a report waiting
    # on its review) keeps its replay: settle_item would close it.
    elif [ "$live" = 1 ] || { [ -n "$sess" ] && [ -e "$DIR/replay/$slug@$sess" ] && [ "$(replay_mark "$server" "$sess" "$host")" = "$slug" ] &&
      { [ "$state" = running ] || { [ "$state" = review ] && [ -n "$(reap_item "$slug" | jq -r '.pr // empty' 2>/dev/null)" ]; }; }; }; then gone=1
    elif [ -n "$host" ]; then host_item_gone "$slug" "$host" "$sess" "$sids" "$started" "$agent" || continue; gone=1
    elif claude_gone "$server" "$sess" "$agent" "$started" "$sids"; then reap_confirm "$slug" || continue; gone=1
    elif process_gone "$slug" "$agent" "$started"; then reap_confirm "$slug" "$(run_label "$agent") run is not live" || continue; gone=1
    # Left as it is; a run here that a restore reopened after a reboot is marked by its Claude (hostlive.rs).
    else reap_seen "$slug"; [ -z "$sids" ] || host_live_mark "$slug" "${FLEET_HOST:-here}" "$started" "$sids" || :
    fi
    if [ -n "$gone" ]; then
      # A peer host's item is closed by its session in that host's clone: read origin before reading it
      # as unclosed, or this failed close conflicts with the peer's ok (ar-4091).
      [ -z "$host" ] || stores_fresh queue || { logline "reaped $sess: queue item $slug left for the next pass: this store could not be brought up to origin"; continue; }
      # Asked here, for every way a run reads gone, of its worker or of this machine (no host: item_sessions), which
      # reboots and OOM-kills too: razer-laptop held the lease and reap closed its own killed runs failed (ar-11264).
      # A cloud session runs on Anthropic's VM: its pane's machine going down did not end it, and a requeue would start a second one.
      [ "$state" = review ] || [ "$(harness_launcher "$agent")" = claude-cloud ] || host_down "${host:-${FLEET_HOST:-}}" "$slug" "$started"
      reap_settle "$slug" "$server" "$sess" "$started" "${sess:-${sids##* }}" "$lost" "$host"
    fi
  done < <([ -z "${REAP_SNAP+x}" ] || local ACTIVE_SNAP=$REAP_SNAP; item_sessions)
  # A mark whose item is no longer active (closed by its session, cancelled) would count for a later
  # item under the slug. No active item at all may be a queue that could not be read: keep them then.
  [ ${#active[@]} -eq 0 ] || for s in "$DIR"/reap-miss/* "$DIR"/host-live/*; do
    [ -e "$s" ] || continue
    [[ " ${active[*]} " == *" ${s##*/} "* ]] || rm -f "$s"
  done
  reap_sweep
  pass_mark "reap sessions"
  [ -n "$paused" ] || reap_reconcile
}
# Rust or bash: Rust, `src/dispatch/` | carried by: ar-8105 (P31) | system: dispatch
