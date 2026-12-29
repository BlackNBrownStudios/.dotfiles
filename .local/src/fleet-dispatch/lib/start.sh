# shellcheck shell=bash
# fleet-dispatch lib/start.sh: The one start path (start) with its pre-checks, record and item brief, plus job items that run with no model session.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

worker_store_pull() { store_push; worker_pull "$@"; }

# store_push -- this store's full sync to origin, bounded by WORKER_PULL_SECS; rc 0 when it confirmed. A full sync,
# never `--now` (fleet-dispatch, WORKER_PULL_SECS). It holds store-sync's one lock, so a round pushes once for all its
# worker starts (start_round_run), never once a start.
store_push() { timeout "$WORKER_PULL_SECS" store-sync </dev/null >/dev/null 2>&1; }

# worker_pull <host> <item>... -- worker_store_pull past the push: <host>'s store pulls, then reads each <item> running.
worker_pull() {
  local st host=$1 item; shift
  fleet_host_run "$host" timeout "$WORKER_PULL_SECS" systemd-run --user --wait --quiet --collect store-sync >/dev/null 2>&1 ||
    { say "start: $host could not run its store sync, so its store may not hold $* as running; a close there before its next sync conflicts"; return 0; }
  for item; do
    st=$(fleet_host_run "$host" agent-queue show "$item" 2>/dev/null | sed -n '1s/^state: //p')
    [ "$st" = running ] || say "start: the store on $host reads $item as ${st:-unreadable}, not running (did this machine's store-sync reach origin?); a close there before its next sync conflicts"
  done
}

# worker_plan_ready <host> <item json> -- an item's `plan:` file is on <host> before its pane opens there, else rc 1 and
# why. The worker's session reads the plan from its own store clone, which holds only what a sync carried: a plan
# written on the lease holder rode the bulk sync, so items started on razer-laptop with no plan to read, and one
# session read it over ssh (other-bugs-literaly-worst-fuzzy-p1..p3, 2026-12-06, ar-8338). The start's push sync
# has put the plan on origin by now, so a plan missing there is pulled by the worker's store sync, the same call
# worker_store_pull makes, and one still missing after it refuses the start: the item stays queued and the next pass
# tries again. Only a plan under this machine's plans store (store_dir plans) that exists here is checked, by its $HOME-relative path
# (the worker's user and home differ): the store carries nothing else, so a plan elsewhere could never arrive. A worker ssh cannot reach (255) is no verdict: wt new says so next.
worker_plan_ready() {
  local host=$1 plan rel rc prc=0 how='after its store sync'
  plan=$(jq -r '.plan // empty' <<<"$2")
  [ -n "$plan" ] && [ -f "$plan" ] && [[ "$plan" == "$(store_dir plans)"/* && "$plan" == "$HOME"/* ]] || return 0
  rel=${plan#"$HOME"/}
  fleet_host_run "$host" bash -c 'test -f "$HOME/$1"' bash "$rel"; rc=$?
  [ "$rc" -ne 1 ] || {
    fleet_host_run "$host" timeout "$WORKER_PULL_SECS" systemd-run --user --wait --quiet --collect store-sync >/dev/null 2>&1 || prc=$?
    [ "$prc" -eq 0 ] || how="after its store sync failed (exit $prc)"
    fleet_host_run "$host" bash -c 'test -f "$HOME/$1"' bash "$rel"; rc=$?
  }
  [ "$rc" -ne 1 ] || { say "start: $host does not hold the plan $rel $how, so $(jq -r .slug <<<"$2") would start with no plan to read; it stays queued"; return 1; }
  return 0
}

# dispatch_tag <host> <server> <session> <window> <pane> <label> -- tag what an agent started with @dispatch.
# set-option takes a pane target, where a bare "=name" is "no such session"; the colon makes it session:window.
# A --window start is one window of a shared session (a world restore opens each conversation as one), so its
# label goes on that window: a window with no option of its own falls back to the session's, so a session
# label marked every window of a restored hub:dotfiles [dispatch] (2026-11-21). Any other start owns its session.
dispatch_tag() {
  local scope=() tgt="=$3:"
  [ -z "$4" ] || { scope=(-w); tgt=${5:-=$3:}; }
  on_host "$1" tmux -L "$2" set-option "${scope[@]}" -t "$tgt" @dispatch "$6" || say "could not tag $3${4:+:$4} with @dispatch"
}

# new_session <server> <session> <window> <cwd> <cmd> -> a new tmux session running cmd, its pane id on stdout. The
# tmux server this may create runs under no_inherit: its own scope, none of this process's lock descriptors.
new_session() {
  no_inherit tmux -L "$1" new-session -d -P -F '#{pane_id}' -s "$2" ${3:+-n "$3"} -c "$4" "$5"
}

# run_host <placed host> -> the fleet name of the machine the run is on, for its item's `host:`: the worker it was
# placed on, else this machine when the roster lists it (agent-queue hand_host's rule), else nothing. A start here
# that recorded none read as the next lease holder's own run once the lease moved: the workstation, holder from
# 2026-12-08 15:45, failed razer-laptop's live plesa-wlak-me-through-expressive-p16 at 15:51, and 32 reaps in 7 days
# looked for a transcript on the wrong machine and named no end. The machine `host:` names
# reads it as its own (item_sessions, item_end).
run_host() {
  [ -z "$1" ] || { printf '%s\n' "$1"; return; }
  fleet_host "${FLEET_HOST:-}" >/dev/null 2>&1 || return 0
  printf '%s\n' "$FLEET_HOST"
}

# start_record <item> <server> <session> <host> <field=value>... -- mark the item a start just launched as
# running on its session, or close that session and return 1. The move to running is what keeps the next pass
# off the item, so a launch it cannot record does not stay up: on 11-17 a queue lock miss left ar-2743 queued
# under a live session, and a red floor pass started it a second time 15 min later (ar-2753). The two writes share
# one wait on the queue lock of DISPATCH_START_WAIT, so a start of the same item never waits on its item's start
# lock longer than this one holds it. A queue write waits up to twice its AGENT_QUEUE_LOCK_WAIT (the gate, then
# .lock, agent-queue take_lock), so each gets half of what is left.
start_record() {
  local item=$1 server=$2 session=$3 host=$4 end=$((SECONDS + DISPATCH_START_WAIT))
  shift 4
  AGENT_QUEUE_LOCK_WAIT=$((DISPATCH_START_WAIT > 3 ? DISPATCH_START_WAIT / 2 : 1)) agent-queue set "$item" "$@" >/dev/null &&
    AGENT_QUEUE_LOCK_WAIT=$((end - SECONDS > 3 ? (end - SECONDS) / 2 : 1)) agent-queue move "$item" running >/dev/null && return 0
  if on_host "$host" tmux-close -L "$server" session "$session" >/dev/null 2>&1; then
    say "started $session, but could not mark queue item $item running; closed $session, so $item stays queued with no session on it (wt gc reaps its empty worktree)"
  else
    say "started $session, but could not mark queue item $item running, nor close $session: it works $item while the item reads queued"
  fi
  return 1
}

# start_parse_args <args>: cmd_start's flag loop; sets lane start_now qmode project prof key server model brief_file resume cwd session window area item harness host prompt (cmd_start's locals, by dynamic scope). Returns 2 on a bad flag.
start_parse_args() {
  while [ $# -gt 0 ]; do
    case "$1" in
      --agent) lane=agent; shift; continue ;;
      --now) start_now=1; shift; continue ;;
      --queue-only) queue_only=1; shift; continue ;;
      --project | --profile | --row | --server | --model | --brief | --resume | --cwd | --session | --window | --area | --item | --harness | --host | --mode | --prompt) ;;
      *) say "start: unknown argument: $1"; return 2 ;;
    esac
    [ $# -ge 2 ] && [ -n "$2" ] || { say "start: $1 needs a value"; return 2; }
    case "$1" in
      --mode) qmode=$2 ;;
      --project) project=$2 ;;
      --profile) prof=$2 ;;
      --row) key=$2; if [[ "$key" =~ ^[A-Za-z]{2,4}-[0-9]+$ ]]; then key=${key,,}; fi ;; # ids are written lower-case, typed both ways
      --server) server=$2 ;;
      --model) model=$2 ;;
      --brief) brief_file=$2 ;;
      --resume) resume=$2 ;;
      --cwd) cwd=$2 ;;
      --session) session=$2 ;;
      --window) window=$2 ;;
      --area) area=$2 ;;
      --item) item=$2 ;;
      --harness) harness=$2 ;;
      --host) host=$2 ;;
      --prompt) prompt=$2 ;;
    esac
    shift 2
  done
}

# start_check_args: refuses flag combinations that mean nothing (reads cmd_start's locals); returns 2 on the first
start_check_args() {
  [ -z "$harness" ] || [ -z "$resume" ] || { say "start: --harness starts an item; a resume stays on what it ran"; return 2; }
  [ -z "$harness" ] || [ -n "$item" ] || { say "start: --harness needs --item"; return 2; }
  [ -z "$prompt" ] || [ -n "$resume" ] || { say "start: --prompt is the first message of a --resume"; return 2; }
  [[ "$prompt" != -* ]] || { say "start: --prompt cannot start with -: claude would read it as a flag"; return 2; }
  case "$qmode" in '' | oneshot | plan) ;; *) say "start: --mode is oneshot or plan, not $qmode"; return 2 ;; esac
  [ -z "$qmode" ] || [ -n "$brief_file" ] || { say "start: --mode sets the item --brief makes; a queued item keeps its own"; return 2; }
  [ -z "$queue_only" ] || [ -n "$brief_file" ] || { say "start: --queue-only leaves the item --brief makes to a pass, so it needs --brief"; return 2; }
  [ -z "$START_NOW" ] || [ -n "$brief_file" ] || { say "start: --now starts a --row past its #after gates and open #of/ children, so it needs --brief"; return 2; }
}

# start_pick_server: sets cmd_start's hjson (a --host's roster entry) and server (the @agents world); returns 2 or 1 with the reason
start_pick_server() {
  if [ -n "$host" ]; then
    [ -n "$item" ] && [ -z "$resume$brief_file" ] || { say "start: --host starts a queued --item"; return 2; }
    fleet_hosts >/dev/null
    hjson=$(fleet_host "$host") || { say "start: $host is not in the fleet roster ($FLEET_HOSTS_GROUP)"; return 2; }
  fi
  # A new session goes where the manifests say; --server only puts a resume back where it was.
  [ -z "$server" ] || [ -n "$resume" ] || { say "start: --server is for --resume; the agent world comes from the manifests"; return 2; }
  [ -n "$server" ] || server=$(tmux-world agents)
  [ -n "$server" ] || { say "start: no world declares @agents on this machine"; return 1; }
}

# start_brief_row: --brief makes the row a queue item; sets cmd_start's brief and lane, and PROMOTED through promote. Returns 2, 1 on a refused one
start_brief_row() {
  [ -z "$resume$item" ] || { say "start: give exactly one of --brief, --item or --resume"; return 2; }
  [ -n "$project" ] || { say "start: --project is required"; return 2; }
  [ -n "$key" ] || { say "start: --brief needs the --row it works"; return 2; }
  [ -z "$session" ] || { say "start: --brief cuts its own worktree session; --session is for --resume"; return 2; }
  brief=$(cat -- "$brief_file") && [ -n "$brief" ] || { say "start: empty or unreadable brief: $brief_file"; return 2; }
  lane=$(row_lane "$prof" "$project" "$lane" "$key") || { say "start: $key is not on either board of $project"; return 1; }
  # The row becomes a queue item and the item is what starts: one record and one launch for
  # every session. The item's brief adds /one-shot and how to close the row, so a brief that opens with
  # /one-shot is not run through it twice. A row an item closed not ok left started gets a fresh item (startrows.rs row_restart).
  promote "$(jq -cn --arg profile "$prof" --arg project "$project" --arg lane "$lane" --arg key "$key" --arg area "$area" \
    '{profile: $profile, project: $project, owner: $lane, key: $key, area: $area}')" "" "${brief#/one-shot }" "" "$qmode" >/dev/null || return 1
}

# start_lock_item: before the start lock, sets cmd_start's harness (cloud routed) and verdict (the lane pick); then holds the lock on fd 7. Returns 1 when another start holds it
start_lock_item() {
  [ -n "$harness" ] || [ -n "$model" ] || ! cloud_routed "$item" || harness=claude-cloud
  # Before the lock: model-lane may ask an LLM (20s timeout), and another start must not wait on it.
  verdict=${START_VERDICT:-}; [ -n "$verdict" ] || [ -n "$model" ] || verdict=$(lane_pick "$item" "$harness")
  # One start of each queue item at a time, from the queued check until the item is running: on
  # 11-04 a pass and a hand start both saw one item queued, and the pass's launch failed. The lock is
  # the item's own: one lock for every start (#812) held each start's wt new, so the fleet started
  # one session a minute (2026-12-05). fd 7 closes when this item is running, or when the caller
  # (start_item_launch's subshell, or the process) ends. A child that can outlive the start (wt new, which may start
  # the tmux server) runs under no_inherit, or it holds fd 7 on.
  # A slug is one path segment; a hand --item with a slash must not reach outside .start/. A lock no
  # start opened for a day is pruned: opening one rewrites its mtime, so no waiter holds a pruned file.
  mkdir -p "$DIR/.start"; find "$DIR/.start" -name '*.lock' -mmin +1440 -delete 2>/dev/null
  exec 7>"$DIR/.start/${item//\//_}.lock"
  flock -w "$DISPATCH_START_WAIT" 7 || { say "start: another start of $item held its lock for ${DISPATCH_START_WAIT}s; $item stays queued"; return 1; }
  return 0
}

# start_load_item: reads the queue item into cmd_start's it, and its rh, project and area (store start-load, fleet src/dispatch/startload.rs); returns 1, 2, 4 (the item's PR had merged), 6 (a run of its own is still live) or 7 (a hold of its own is pending) with the reason said
start_load_item() {
  local out rc=0
  out=$(settled start-load --watch-wait "${REAP_WATCH_BUSY:-$REAP_WATCH_WAIT_S}" --harnesses "$HARNESSES" --run-types "$DISPATCH_RUN_TYPES" \
    --codex-sessions "$CODEX_SESSIONS" --proc "$DISPATCH_PROC" --host-secs "$_FH_PANEL_SECS" ${resume:+--resume "$resume"} ${session:+--session "$session"} ${key:+--row "$key"} -- "$item") || rc=$?
  [ "$rc" = 0 ] || { [ -z "$out" ] || printf '%s\n' "$out"; exec 7>&-; return "$rc"; }
  it=$out
  [ -z "$resume" ] || { rh=$(jq -r '.agent // "claude"' <<<"$it"); [ "$rh" != claude ] || rh=''; }
  project=$(jq -r .project <<<"$it")
  [ -n "$area" ] || area=$(jq -r '.area // empty' <<<"$it")
}

# resume_thread <item json> <harness> -> "<thread> <rollout>" the item's next run on the harness takes up, or nothing
# (`store resume-thread`, fleet src/dispatch/routing.rs).
resume_thread() { route_store resume-thread "$2" <<<"$1"; }

# cloud_routed <item> -- the item is one a Claude cloud session takes (`store cloud-routed`, routing.rs).
cloud_routed() { dispatch_store cloud-routed "$1"; }

# start_launch <claude-start | gateway-launch> [flags] -- the launch of cmd_start's it (fleet src/dispatch/claude_start.rs,
# gateway.rs): sets its cmd, sid, acct, ready and srt_out, or returns the refusal's rc, said.
start_launch() {
  local out store=route_store
  # Only a sandboxed harness's launch reads the trainee block (gateway.rs sandbox_why).
  [ "$2" != --harness ] || [ -z "$(harness_sandbox "$3")" ] || store=trainee_store
  out=$("$store" "$@" --cwd "$cwd" --host "$host" ${RUN_ACCOUNT+--account "$RUN_ACCOUNT"} <<<"$it") || return
  { read -r cmd; read -r sid; read -r acct; read -r ready; read -r srt_out; } <<<"$out"
  return 0
}

# start_resumed: --resume re-opens the conversation of a started item in a session or a window; sets cmd_start's joined, origin, agent_work, cmd, model and target, and START_PANE. Returns 1 or 2 with the reason
start_resumed() {
  [ -z "$key" ] || { say "start: --resume takes the --item it was working, not --row"; return 2; }
  [ -n "$session" ] && [ -n "$cwd" ] || { say "start: --resume needs --session and --cwd"; return 2; }
  [ -d "$cwd" ] || { say "start: not a directory: $cwd"; return 2; }
  # One agent per session: the item and the label belong to the whole session, so a
  # restore never lands in a session someone already has (a main checkout's, say), unless
  # --window says it is one window among others.
  if session_live "$session" "$server"; then
    [ -n "$window" ] || { say "start: session $session already exists on $server; pass another --session"; return 1; }
    joined=1
  fi
  origin=${START_ORIGIN:-resume}
  # A resume is an agent's work only when its item came from a start (it has an origin). With no
  # such item it is the human's own conversation: a scratch send (Prefix+F), a reboot restore of a
  # session they opened, so it gets no @dispatch label. Its item keeps the origin it had (none, or a
  # scratch send's) unless the caller names one (START_ORIGIN), so origin=resume always means a fleet
  # item resumed, which keeps its model pin on the next resume or account move (fleet_started,
  # ar-11643); `by` resume holds no run slot (live_runs).
  kept=$(jq -r '.origin // empty' <<<"${it:-null}"); [ -n "$kept" ] || agent_work=''; case "${START_ORIGIN:-}:$kept" in : | :scratch) ;; *) kept=$origin ;; esac
  if [ -n "$rh" ]; then
    [ -z "$prompt" ] || { say "start: --prompt resumes a claude conversation, not a $rh thread"; return 2; }
    [ -z "$DISPATCH_SANDBOX_PROFILE" ] || { say "start: $item runs on $rh, which cannot enforce lane sandbox '$DISPATCH_SANDBOX_PROFILE'; nothing started"; return 2; }
    start_brief "$rh" || return
    start_launch gateway-launch --harness "$rh" --model "$(jq -r '.model // empty' <<<"$it")" --brief "$brief" || return
  else
    [ -n "$model" ] || model=$(jq -r '.model // empty' <<<"${it:-null}")   # a resume keeps the model its start ran
    start_launch claude-start --model "$model" --resume "$resume" --mode "$(jq -r '.mode // empty' <<<"${it:-null}")" --brief "$prompt" || return
  fi
  if [ -n "$joined" ]; then
    target=$(tmux -L "$server" new-window -d -P -F '#{pane_id}' -t "=$session:" -n "$window" -c "$cwd" "$cmd") && START_PANE=$target ||
      { start_srt_drop; say "could not open window $window in $session on $server"; return 1; }
  else
    START_PANE=$(new_session "$server" "$session" "$window" "$cwd" "$cmd") ||
      { start_srt_drop; say "could not create session $session on $server"; return 1; }
  fi
  # A window joined into a live session is one Claude among others there, so the item does not
  # take that session: reap goes by its `sessions:` ids instead (claude_gone).
  rec=("origin=$kept"); [ -n "$joined" ] || rec+=("session=$server:$session")
  # --resume keeps the conversation's session id, so that is the one the item claims.
  [ -z "$item" ] || { agent-queue set "$item" "${rec[@]}" >/dev/null && agent-queue claim "$item" --sid "$resume" >/dev/null; } ||
    say "restored $session, but could not record it on queue item $item"
  # A resume loads the machine like a fresh start, so it is a `started` event too, its why opening origin=resume
  # (pending_load counts it; last_run_start reads only origin=run).
  local text="resume $resume"; [ -z "$item" ] || text=$(item_headline "$it")
  dispatch_event started "$project" "$text" ${item:+--item "$item"} --to "$server:$session" --why "origin=$origin${model:+ $model}"
  return 0
}

# start_brief <harness> -- sets cmd_start's brief to the item's whole brief on the harness; returns 1 when it could not be
# built, since a session opened without one has no task.
start_brief() { brief=$(item_brief "$it" "$1") && [ -n "$brief" ] || { say "start: could not build the brief of $item; it stays queued"; return 1; }; }

# start_claude_cmd: the claude launch of a fresh start; sets cmd_start's model, acct, sid, cmd, ready and on (and clears verdict and sets pin on a pin). Returns 1 or 2 with the reason
start_claude_cmd() {
  # A pin is not the lane's pick, so like --model it logs no lane run. Either one makes start_record write pin=1, so the
  # model the start records stays a pin when the item is requeued (store claude-pin; P240 lost sonnet to opus, ar-10913);
  # a pass's claude start passes no --model (start_item_launch).
  if [ -n "$model" ]; then pin=1; else model=$(dispatch_store claude-pin <<<"$it"); [ -z "$model" ] || { verdict=''; pin=1; }; fi
  [ -n "$model" ] || model=$(jq -r '.dispatch_model // empty' <<<"$verdict" 2>/dev/null)
  model=${model:-opus}
  start_brief claude || return
  start_launch claude-start --model "$model" --mode "$(jq -r .mode <<<"$it")" --brief "$brief" || return
  on=$acct${DISPATCH_SANDBOX_PROFILE:+, sandbox $DISPATCH_SANDBOX_PROFILE}${host:+, host $host}
}

# start_other_cmd: the launch of a fresh start on another harness; sets cmd_start's model, drc, cmd, acct and on. Returns 2 when the lane sandbox forbids it
start_other_cmd() {
  # Only a claude start is held to the profile: the other launchers have no flag for it, and running
  # one open while the knob says every session is sandboxed is the failure the knob prevents.
  [ -z "$DISPATCH_SANDBOX_PROFILE" ] || { say "start: $item would run on $harness, which cannot enforce lane sandbox '$DISPATCH_SANDBOX_PROFILE'; nothing started"; return 2; }
  [ -n "$model" ] || model=$(jq -r '.model // empty' <<<"$it")
  # A cloud session's model is its environment's, so the map's one entry stands for it.
  [ "$(harness_launcher "$harness")" != claude-cloud ] || model=${model:-cloud}
  # A sandboxed pair model-lane promoted for the item's class runs it directly (direct_why); its tail lands it.
  [ -z "$(harness_sandbox "$harness")" ] || is_canary "$it" || ! direct_why "$it" "$harness" "$model" "$verdict" >/dev/null || drc="$harness:$model"
  start_brief "$harness" || return
  start_launch gateway-launch --harness "$harness" --model "$model" --direct "$drc" --brief "$brief" || return
  # What the run bills: the source the map names for the harness; a cloud session bills the claude
  # account the launch chose (acct).
  [ "$(harness_launcher "$harness")" = claude-cloud ] || acct=$(harness_source "$harness")
  on=$harness
}

# start_hand_host_check -- a hand start has no placement (a pass's start was placed by host_why), so it asks the same
# question of its --host worker (hand_host_why) and refuses, said, with that reason. The check and the start_record that
# makes the session count share one lock on fd 8, the worker's own: parallel hand starts of different items each
# passed a count the others had not yet raised (ar-8162). fd 8 closes where fd 7 does, or when the process ends.
start_hand_host_check() {
  mkdir -p "$DIR/.start"
  exec 8>"$DIR/.start/host-${host//\//_}.lock"
  flock -w "$DISPATCH_START_WAIT" 8 || { say "start: another hand start on $host held its lock for ${DISPATCH_START_WAIT}s; $item stays queued"; return 1; }
  hwhy=$(hand_host_why "$host" "$it")
  [ -z "$hwhy" ] || { exec 8>&-; say "start: $hwhy; $item stays queued"; return 1; }
}

# start_wt_failed <item> <cwd> <host> <wt exit> -- say why wt new opened no session for <item>. wt's EX_TEMPFAIL, here or
# carried back over ssh, is every slot of the repo there taken: a hold for a slot to free, not a failed launch, so rc 8
# (start_item_done). 331 such starts counted as failures 2026-12-11..13 (ar-9531). Any other exit is rc 1.
start_wt_failed() {
  local repo=${2##*/} why=''
  if [ -n "$3" ]; then why=" (a wt new past DISPATCH_START_SSH_S, ${DISPATCH_START_SSH_S}s, is a wedged worker)"
  elif [ "$4" -eq 124 ] || [ "$4" -eq 137 ]; then why=" (did not finish in ${DISPATCH_START_WT_S}s, DISPATCH_START_WT_S)"; fi
  [ "$4" -eq "$EX_TEMPFAIL" ] || { say "wt new failed for queue item $1${3:+ on $3}; it stays queued$why"; return 1; }
  say "start: $1 stays queued: no free ${repo#.} slot on ${3:-${FLEET_HOST:-this machine}}"; return 8
}

# start_wt_new -- start_fresh's wt new, run in a subshell (its cd and pipefail stay there); prints the session wt
# printed, which start_fresh takes past a failed or killed run only when that session is live. It runs under its
# measured deadline: on a worker, DISPATCH_START_SSH_S set by env past no_inherit's unset
# (a prefix assignment unset inside a function shows the caller's value again, the pass's SSH_DEADLINE); here,
# DISPATCH_START_WT_S under timeout (its own process group, so git children die with it while a tmux server's setsid
# outlives it; ar-9900). Reads start_fresh's host, cwd, cmd, base and server.
start_wt_new() {
  local -a lim=(timeout --kill-after=5 "$DISPATCH_START_WT_S")
  [ -z "$host" ] || lim=(env "FLEET_SSH_DEADLINE=$DISPATCH_START_SSH_S")
  set -o pipefail
  { [ -n "$host" ] || cd "$cwd"; } && WT_NEW_CMD="$cmd" no_inherit "${lim[@]}" wt new ${host:+--host "$host"} ${base:+--base "$base"} --server "$server" --detach -c "$cwd" | tail -1
}

# start_srt_drop [wt exit] -- remove the srt settings gateway-launch wrote (srt_out) for a start that opens no pane, here or on
# its host: only the pane's trap removes them otherwise, so each failed sandboxed start left one (ar-10061). A wt new cut off
# (124 or 137 here, 255 a worker past its ssh deadline) may still open the pane, so its settings stay for that pane's trap.
start_srt_drop() { case "${1:-0}:$srt_out" in 124:* | 137:* | 255:* | *:) ;; *) ${host:+fleet_host_run "$host"} rm -f -- "$srt_out" >/dev/null 2>&1 || say "start: could not remove $srt_out${host:+ on $host}" ;; esac; }

# start_worker_checks -- whether start_fresh's worker ($host) can run the item; returns 2 with the reason said. It runs the
# harness its kit has, and past claude only one its fleet_harnesses lists (harness_prep refuses an opencode one it cannot run there).
start_worker_checks() {
  local lacks=''
  hwhy=$(host_start_why "$host" "$item" "$harness") || { say "start: $hwhy"; return 2; }
  ! host_lacks_clone "$host" "$cwd" || lacks=1
  dispatch_store start-host-checks --host "$host" --harness "$harness" --cwd "$cwd" --hjson "$hjson" --harnesses "$HARNESSES" \
    --codex-sessions "$CODEX_SESSIONS" ${lacks:+--lacks 1} -- "$item" <<<"$it" || return 2
  # A round judged this host as it placed the item (START_VERDICT, set even when empty); any other start is checked here.
  [ -n "${START_VERDICT+x}" ] || start_hand_host_check || return 2
}

# start_fresh: a new worktree session for a queued item; sets cmd_start's cwd, origin, harness, session, size and trn, and records, claims and logs the start. Returns 1 or 2 with the reason, 8 when wt new found no free slot of the repo where it starts
start_fresh() {
  local stk
  [ -n "$cwd" ] || cwd=$(project_repo_path "$project")
  # A placed start's checkout is the worker's (store start-host-checks), so the lease holder needs none: razer-laptop
  # held the lease with no unity-core clone, and its items failed here for 10h (ar-4554, 2026-12-03).
  [ -n "$cwd" ] && { [ -n "$host" ] || [ -d "$cwd" ]; } || { say "start: no repo to cut a worktree from for $project (--cwd)"; return 2; }
  # Who opened it: the caller's word (a round, an answered ask, the hub's click), else hand only for the human, as
  # agent-panel derives the caller. Origin hand lends the session their trust (agent-core caller.rs), so an agent's
  # own start, or one whose caller cannot be read, is a run.
  origin=${START_ORIGIN:-}
  [ -n "$origin" ] || { origin=run; ! caller_is human || origin=hand; }
  [ -n "$harness" ] || harness=$(dispatch_store start-harness <<<"$it")
  [ -z "$host" ] || start_worker_checks || return 2
  # Here or on a worker, a needs:cluster or needs:fleet-ssh item, or one in a repo the forge bot only reads, starts only where the tools lease is, a needs:lease one only on the fleet lease holder (lease_why).
  hwhy=$(lease_why "$it" "$host"); [ -z "$hwhy" ] || { say "start: $item stays queued: $hwhy"; return 2; }
  hwhy=$(workflow_scope_why "$it" "$host"); [ -z "$hwhy" ] || { say "start: $item stays queued: $hwhy"; return 2; }
  # A validate item stacked on an open PR is cut from that PR's head, in that PR's repo (fleet src/dispatch/stack.rs).
  stk=$(dispatch_store stack-base --cwd "$cwd" ${host:+--host "$host"} -- "$item" "$project" <<<"$it") || return
  [ -z "$stk" ] || { base=${stk%%$'\x1f'*} cwd=${stk#*$'\x1f'}; }
  start_mark checks
  if [ "$harness" = claude ]; then start_claude_cmd || return; else start_other_cmd || return; fi
  start_mark brief
  # A worker prepares its own account dirs (shared setup, first-run done) before the pane opens: the
  # dispatcher's pick linked this machine's, and a worker's were left on the theme picker (razer-laptop,
  # 2026-11-18).
  # claude-acct link exits 0 even on a first-run screen, so a failure here is ssh's: 255 is a worker that did
  # not answer, which fleet-hosts or ssh already said, so only another exit is said here.
  [ -z "$host" ] || [ "$harness" != claude ] || { fleet_host_run "$host" claude-acct link >/dev/null || { local lrc=$?; [ "$lrc" -eq 255 ] || say "start: claude-acct link failed on $host (exit $lrc)"; }; start_mark link; }
  # A pane on another host reads that host's store clone, and an item missing there is read from origin
  # (agent-queue show): push it to origin before the pane opens, or the session's first show finds it nowhere
  # it can read and adds a second copy. pmp-427 sat unpushed on razer-laptop for 20 minutes and reached
  # origin only with worker_store_pull, a minute after its pane opened (2026-12-06, ar-8035). A round's start
  # (START_PULL) leaves it to the round's one push before its launches (start_round_run).
  [ -z "$host" ] || [ -n "${START_PULL:-}" ] || { store_push || say "start: this store's sync before the pane on $host did not confirm (exit or timeout), so origin may not hold $item yet; its session reads it once a sync carries it"; start_mark sync; }
  [ -z "$host" ] || worker_plan_ready "$host" "$it" || { exec 8>&-; start_srt_drop; return 1; }
  local wrc=0
  session=$(start_wt_new) || wrc=$?
  [ -n "$session" ] && { [ "$wrc" -eq 0 ] || session_live "$session" "$server" "$host"; } || { exec 7>&- 8>&-; start_srt_drop "$wrc"; start_wt_failed "$item" "$cwd" "$host" "$wrc"; return; }
  start_mark wt
  size=$(item_size "$it")
  # A sandboxed run of anything but a canary or a direct one is a trainee's (routing.rs sandbox_why): `trainee:`
  # marks the row as trained once, counts toward its harness's cap, and its review hand-off reads it;
  # `direct:` marks a direct run the same way, for its landing.
  trn=''; [ -n "$drc" ] || [ "$harness" = claude ] || [ -z "$(harness_sandbox "$harness")" ] || is_canary "$it" || trn="$harness:$model"
  local run_on; fleet_hosts >/dev/null; run_on=$(run_host "$host")   # the roster read here, so the subshell inherits it
  start_record "$item" "$server" "$session" "$host" "session=$server:$session" "account=$acct" "origin=$origin" "model=$model" "pin=$pin" "agent=$harness" "routed=$(dispatch_store start-routed "$harness" <<<"$it")" ${size:+"size=$size"} ${run_on:+"host=$run_on"} ${trn:+"trainee=$trn"} ${drc:+"direct=$drc"} ||
    { exec 7>&- 8>&-; return 1; }
  start_mark record
  # The id was chosen above, so the claim is made here and not in the session's own start, where
  # it waited on the queue lock (up to 2.9 s, 2026-11-06). Both outcome joins go through `sessions:`.
  [ -z "$sid" ] || agent-queue claim "$item" --sid "$sid" >/dev/null || say "could not claim $sid on queue item $item"
  route_store replay-record --host "$host" -- "$harness" "$item" "$server" "$session"
  dispatch_store log-lane --harness "$harness" --model "$model" --pair "$trn$drc" --verdict "$verdict" -- "$item" <<<"$it" || :   # the item runs unrated, said
  dispatch_event started "$project" "$(item_headline "$it")" --item "$item" --id "$(chain_row_key "$it")" --to "$server:$session" --why "origin=$origin $model on $on"
  item_skip_clear "$item"
  start_mark events
  exec 7>&- 8>&-
  # A pass's round pulls once a worker after its launches (START_PULL, start_round_run); a hand start pulls here.
  [ -z "$host" ] || [ -n "${START_PULL:-}" ] || { worker_store_pull "$host" "$item"; start_mark pull; }
  return 0
}

# start_mark <step> -- add <step>'s seconds since the last mark to cmd_start's st_times, said once it started.
start_mark() { st_times+="${st_times:+, }$1 $(( SECONDS - ${st_mark:-$SECONDS} ))s"; st_mark=$SECONDS; }

# cmd_start -- THE way an agent starts a session, whoever it is: this runner's `run` pass, an
# agent launching one for a board row, a reboot restore. Each comes out tagged @dispatch on its
# server, on the session, or on the window for a --window start (the human reads [dispatch] as "an agent started this"), except a resume of the human's
# own conversation (no item from a start, see the --resume branch), and a session doing work
# has a queue item whose `session:` names it, which reap, fleet-sessions and agent-web read.
# Before this, only `run` did either, and agents tagged their hand launches with set-option,
# which the human had to ask about twice.
#   --item SLUG             start that queued item: a worktree off --cwd (default: the project's
#                           repo) with `wt new`, claude on the item's brief there.
#   --host NAME             with --item: open it on that fleet worker (fleet-hosts.sh) over ssh, not here.
#                           On a harness whose launcher the worker's kit has (claude, codex, opencode, agy; past claude also listed in
#                           fleet_harnesses and read ready), in a repo it lists (fleet_repos, fleet_repos_extra); under DISPATCH_SANDBOX_PROFILE only where its kit has srt; its
#                           queue and ask writes go to the worker's own store clone, which store-sync pushes.
#   --harness NAME          with --item: run it on claude or a gateway harness in harnesses.json, not
#                           the item's `agent:`: claude-lazer and opencode on the eval key, codex on the ChatGPT plan, agy on the AI Pro login, lazer-reserve
#                           on the claude-reserve key (where a run pass routes a Sonnet-lane item, start_item).
#   --brief FILE --row KEY  claim the open row (an id in any case), or take one its own item left started when it closed
#                           cancelled or failed, promote it into a queue item with the brief as its task, and start that item as --item does. --mode plan makes it a plan item:
#                           the session opens in plan mode and waits on the human's approval. --queue-only leaves the item queued, for a pass to start through its gates.
#   --resume ID             a new session --session NAME in --cwd DIR running claude --resume, or, for an
#                           item on a harness that resumes (codex), agent-codex resume on its last thread.
#                           The sheet is not touched: the row was claimed before the reboot.
#                           --item SLUG re-attaches the started item that session was working;
#                           without it, the running or review item that lists ID, the newest when several do (`agent-queue mine --sid --newest`).
#                           --window NAME opens it as a window of --session instead, which may
#                           already hold others: a world session like hub:dotfiles.
#                           It reopens in the mode its transcript last shows; with none, plan for
#                           a plan item, else bypass. --prompt TEXT is its first message (claude
#                           only): how agent-ask reopen hands an ended session the answer to its ask.
#                           It leaves the pane it opened in START_PANE, which its caller clears (restore_world tags it).
cmd_start() {
  local base='' start_now='' queue_only='' START_NOW='' PROMOTE_RESTART='' PROMOTE_HAND=1 project='' prof='' lane=human agent_work=1 kept='' key='' server='' model='' pin='' brief_file='' trn='' drc='' \
    resume='' cwd='' session='' window='' joined='' target='' area='' item='' it='' ready='' harness='' prompt='' sid='' srt_out='' on='' verdict='' host='' hjson='' hwhy='' rh='' qmode='' brief cmd label origin acct rec size
  local st_times='' st_mark=$SECONDS st_t0=$SECONDS
  start_parse_args "$@" || return
  START_NOW=$start_now   # the parse sets the lowercase local: START_NOW is a global others read
  start_check_args || return
  start_pick_server || return
  if [ -n "$brief_file" ]; then
    PROMOTE_RESTART=1
    start_brief_row || return
    # A plan row's chain may queue no phase to start now: its first open phase waits on its own row.
    [ -n "$PROMOTED" ] || { say "start: row $key queued no item to start now: ${EPIC_TOOK:-the chain of its plan waits on its rows}"; return 0; }
    [ -z "$queue_only" ] || { say "start: queued $PROMOTED, a pass starts it"; return 0; }
    item=$PROMOTED key=''
  elif [ -z "$item$resume" ]; then
    say "start: give exactly one of --brief, --item or --resume"
    return 2
  fi
  [ -z "$resume" ] || resume_item || return
  [ -z "$item" ] || [ -n "$resume" ] || [ "$(agent-queue show "$item" --json 2>/dev/null | jq -r '.mode // empty')" != job ] || { start_job_item "$item" "$harness$model$host$key$session"; return; }
  if [ -n "$item" ] && [ -z "$resume" ]; then
    start_lock_item || return
    start_mark lock
  fi
  [ -z "$item" ] || { start_load_item || return; start_mark load; }
  [ -n "$project" ] || { say "start: --project is required"; return 2; }
  if [ -n "$resume" ]; then
    start_resumed || return
  else
    start_fresh || return
  fi
  [ -z "$ready" ] || { dispatch_store start-ready --host "$host" -- "$server" "$session" "${target:-=$session:}" "$ready"; start_mark ready; }
  # Each step's seconds, as a kick says its own: a slow start names its slow step (ar-8066).
  [ -z "$st_times" ] || say "start steps for ${item:-$resume}${host:+ on $host}: $st_times; $(( SECONDS - st_t0 ))s in all"

  label="$project: $(cut -c1-60 <<<"${item:-resumed}")"
  [ -z "$agent_work" ] || dispatch_tag "$host" "$server" "$session" "$window" "$target" "$label"
  logline "started $session on $server${host:+ at $host} ($origin) for $project: ${item:+queue item $item}${resume:+${item:+, }resume $resume}"
  echo "started $session: $label"
}

# item_brief <item json> [harness] -> a start's whole brief for the item (fleet src/dispatch/brief.rs).
item_brief() { route_store item-brief --harness "${2:-claude}" --tries "$DISPATCH_FIX_TRIES" --codex-sessions "$CODEX_SESSIONS" <<<"$1"; }

# The pass's and a hand start's job items, which run an agentctl runner and no session (fleet src/dispatch/jobs.rs).
start_jobs() { dispatch_store start-jobs ${DRY:+--dry "$DRY"}; }
# start_job_item <slug> <session flags> -- `start --item` on a job item, under the same holds; a flag that picks a session is refused.
start_job_item() { dispatch_store start-job-item ${DRY:+--dry "$DRY"} -- "$1" "${2:-}"; }
# reap_jobs -- close each running job item whose runner has finished or left no run record past DISPATCH_REAP_GRACE.
reap_jobs() { active_items | dispatch_store reap-jobs --grace "$DISPATCH_REAP_GRACE"; }

# resume_item -- cmd_start's --resume: sets its `item`. One writer per transcript, a second claude on a live conversation
# would also take its item; a resume works the item that lists its conversation, so a hand resume keeps AGENT_QUEUE_ITEM
# too, and a conversation that worked several items resumes the one updated last (ar-2676).
resume_item() {
  ! claude_pid_live "$resume" || { say "start: conversation $resume is still running; end it before resuming it"; return 1; }
  [ -n "$item" ] || item=$(agent-queue mine --sid "$resume" --newest 2>/dev/null) || item=''
}

# lane_pick <slug> <harness> -> model-lane's verdict for a queued Claude item started with no --model, or nothing (fleet src/dispatch/lanepick.rs).
lane_pick() { dispatch_store lane-pick --floor "$DISPATCH_LANE_FLOOR" ${2:+--harness "$2"} -- "$1"; }
# Rust or bash: Rust, `src/dispatch/`; the launch line (harness, account, sandbox) already is (`routing.rs`, `gateway.rs`, `claude_start.rs`), and the tmux and ssh calls stay outside programs the Rust runs by name | carried by: ar-8102 (P28) | system: dispatch
