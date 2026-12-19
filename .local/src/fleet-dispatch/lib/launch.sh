# shellcheck shell=bash
# fleet-dispatch lib/launch.sh: Builds one session's launch: model, effort and sandbox flags, harness routing, the gateway and headless launch, and the account and telemetry env (lane-sandbox).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# The env prefix that starts claude on the account claude-acct names: the one `room` picks (the best
# with room, under its weekly pace), else `pick`, since a hand start is never refused. A run pass has
# already chosen from `claude-acct room --json` (acct_room) and passes that account in RUN_ACCOUNT.
# Empty for the main account or when claude-acct is missing. A resumed session works from any
# account; its transcript is found on any of them (`agent-core transcript`).
account_dir() {
  if [ "${RUN_ACCOUNT+set}" = set ]; then printf '%s' "$RUN_ACCOUNT"; return; fi
  local rows
  rows=$(claude-acct room --json 2>/dev/null)
  if jq -e '.pick != null' <<<"$rows" >/dev/null 2>&1; then
    jq -r '.pick as $p | .accounts[] | select(.name == $p) | .dir' <<<"$rows"; return
  fi
  say "start: no account has room ($(jq -r '.why // "no answer"' <<<"$rows" 2>/dev/null || echo "no answer")); a hand start goes ahead on pick's"
  claude-acct pick || true
}

# account_env [dir]: the prefix for that account (the chosen one when no argument). Main unsets
# the dir: a pane gets the tmux server's environment, which may carry an alt account.
account_env() {
  local dir; if [ "$#" -gt 0 ]; then dir=$1; else dir=$(account_dir); fi
  if [ -n "$dir" ]; then printf 'CLAUDE_CONFIG_DIR=%q ' "$dir"; else printf 'env -u CLAUDE_CONFIG_DIR '; fi
}

# token_env [dir]: the launch-line prefix handing that account's long-lived token to a claude
# session (`claude-acct setup-token`), or nothing when it has none. The line carries a command
# substitution its pane's shell runs at launch, never the token itself. Only the answer that starts
# with the assignment counts. A claude-cloud-run pane takes none: a cloud session needs the login.
token_env() {
  local dir p; if [ "$#" -gt 0 ]; then dir=$1; else dir=$(account_dir); fi
  p=$(claude-acct token-prefix "$dir" 2>/dev/null) || return 0
  case "$p" in CLAUDE_CODE_OAUTH_TOKEN=*) printf '%s' "$p" ;; esac
  return 0
}

# telemetry_env <cwd> [item]: the launch-line prefix claude-telemetry.sh's claude_launch_env gives:
# a parent Claude session's identity dropped, the shared launch env and (on the LAN) the OTel export,
# with spans labelled by project (of <cwd>, which on a placed start exists only on the worker) and queue
# item. A pane gets the tmux server's environment and runs no rc file, so only its launch line can carry these.
telemetry_env() {
  local f="$HOME/.config/shared-hooks/claude-telemetry.sh" env
  # shellcheck disable=SC2016
  [ -f "$f" ] && env=$(AGENT_QUEUE_ITEM=${2:-} bash -c '. "$1" >/dev/null && claude_launch_env "$2"' _ "$f" "$1") ||
    { say "no launch env from $f, so this start exports no telemetry and keeps the tmux server's Claude session vars"; return 0; }
  printf '%s' "$env"
}

# excluded_kind <item json> -> the first `excluded` kind of MATRIX whose `match` (a case-insensitive ERE)
# hits the item's headline (item_headline) or one of its tags written `#tag`, counting only an entry
# whose `stack`, when it names one, holds the item's project (fleet-bench's scoping of an excluded cell).
# rc 1 when none does; rc 2, failing closed, when MATRIX or the item is unreadable or a `match` is not a
# valid ERE. It reads only the entries with a kind and a match, for every headless harness (a `harness`
# there scopes nothing); fleet-bench's matrix prints these beside the mode entries a `harness` scopes and
# the refusals it reads from the harness's map entry, so every excluded kind it shows is one route() refuses.
excluded_kind() {
  local text tags rows kind re rc
  tags=$(jq -r '.tags // "" | if type == "array" then join(" ") else . end | split(" ") | map(select(. != "") | "#" + .) | join(" ")' <<<"$1") || return 2
  text="$(item_headline "$1") $tags"
  rows=$(jq -r --arg p "$(jq -r '.project // ""' <<<"$1")" '.stacks as $s | .excluded[]? | select(.kind and .match)
      | select(.stack == null or (($s[.stack].projects // []) | index($p)))
      | "\(.kind)\t\(.match)"' "$MATRIX" 2>/dev/null) || return 2
  while IFS=$'\t' read -r kind re; do
    [ -n "$kind" ] || continue
    grep -qiE -- "$re" <<<"$text"; rc=$?
    [ "$rc" = 0 ] && { echo "$kind"; return 0; }
    [ "$rc" = 1 ] || return 2
  done <<<"$rows"
  return 1
}

# new_sid -> a fresh session id for `claude --session-id`, so the item claims it before the pane
# starts and the session's preflight never takes the queue lock.
new_sid() {
  local u
  u=$(cat /proc/sys/kernel/random/uuid 2>/dev/null || uuidgen 2>/dev/null) && [ -n "$u" ] || return 1
  printf '%s\n' "$u" | tr '[:upper:]' '[:lower:]'
}

# set_ready <harness> <mode> -- set the caller's ready: the text the harness's pane shows once <mode> is on,
# from the `ready` its harnesses.json entry states (`agent-ask launch-ready`), empty when there is none to wait for. A
# map that cannot say is said, and the pane is not waited on (it is launched by then).
set_ready() {
  local why
  ready=$(ask_read launch-ready "$HARNESSES" "$1" "$2") || { why=${ready:-no answer from agent-ask launch-ready, a binary older than the verb? rebuild it}; ready=''; say "start: $1's ready is unknown, so its pane is not waited on: $why"; }
}

# launch_mode <harness> <mode> -- set the caller's flags and ready: claude's flags for that mode, and the
# footer that shows it came up. A session in any mode but bypass may still need bypass later (a
# plan once approved), and claude offers it then only when it was allowed at launch.
launch_mode() {
  flags="--permission-mode $(printf '%q' "$2")"
  [ "$2" = bypassPermissions ] || flags="$flags --allow-dangerously-skip-permissions"
  set_ready "$1" "$2"
}

# dropped_tools <item json> -- " --disallowedTools <list>" for a queue item's claude start or resume,
# or nothing. The list is CLAUDE_AUTO_DROP_TOOLS, read the way telemetry_env reads the launch env, so
# an env value wins and the default lives once, in claude-telemetry.sh (which says why). A task that
# names one of them exactly (case and whole word), ultracode or /loop keeps every tool. Why: matched in
# any case and inside words, "workflow" and "artifacts" (a CI task's words) kept them for 196 of 3690
# items in a week; named exactly, 3 (ar-857). That file also refuses a value that is not a
# list of tool names, on stderr, which is why only its stdout is discarded here.
# It goes before --permission-mode: the flag takes a list, so the brief after it would join it.
dropped_tools() {
  local drop task f="$HOME/.config/shared-hooks/claude-telemetry.sh"
  [ -r "$f" ] || { say "$f is missing, so this start drops no tools"; return 0; }
  # shellcheck disable=SC2016
  drop=$(bash -c '. "$1" >/dev/null; printf %s "${CLAUDE_AUTO_DROP_TOOLS-}"' _ "$f")
  [ -n "$drop" ] || return 0
  task=$(jq -r .task <<<"$1")
  grep -qiE 'ultracode|/loop' <<<"$task" || grep -qwE "${drop//,/|}" <<<"$task" && return 0
  printf ' --disallowedTools %s' "$drop"
}

# claude_effort <item json> -- " --effort <level>" for a claude start or resume of an item that carries
# an effort (a canary lane's), or nothing. A level claude does not take refuses the start (rc 2), so a
# typo never runs, and scores, at the default effort under the lane's name.
claude_effort() {
  local e; e=$(jq -r '.effort // empty' <<<"${1:-null}")
  case "$e" in
    '') ;;
    low | medium | high | xhigh | max) printf ' --effort %s' "$e" ;;
    *) say "start: effort '$e' is not one claude takes (low, medium, high, xhigh, max)"; return 2 ;;
  esac
}

# claude_context <item json> -- the launch flags of an item's `context:` (fleet-triage canary queue --context): nothing for
# full; domain keeps the repo's CLAUDE.md and AGENTS.md alone, minimal no CLAUDE.md. --setting-sources drops the files on the
# subscription, so no --bare (API key only). Every hook goes, the project's too: here the project settings hold the fleet's
# hooks. A lane sandbox is refused, as its --settings and this one would replace each other, and so is an unknown
# condition (rc 2), so a typo never scores as full.
claude_context() {
  local c src
  [[ ${1:-} == *'"context"'* ]] || return 0   # most items: no jq on the start path
  c=$(jq -r '.context // empty' <<<"$1")
  case "$c" in
    '' | full) return 0 ;;
    domain) src=project,local ;;
    minimal) src=local ;;
    *) say "start: context '$c' is not one a claude start takes (full, domain, minimal)"; return 2 ;;
  esac
  [ -z "$DISPATCH_SANDBOX_PROFILE" ] || { say "start: context '$c' turns every hook off, which lane sandbox '$DISPATCH_SANDBOX_PROFILE' would not survive; nothing started"; return 2; }
  printf ' --setting-sources %s' "$src"
  printf ' --disable-slash-commands --settings %q' '{"disableAllHooks":true}'
}

# compact_arm <slug> -- set cmd_start's carm, the item's arm of the compaction A/B (plan
# pasted-content-id-515a-efficiency-tidy-seal P3, ar-8580): DISPATCH_COMPACT_WINDOW for the items whose slug
# cksum is odd, `control` for the rest, empty when the knob is 0 (the A/B is off). A window under 100000,
# which claude ignores, is said and runs no arm. Only a fleet-dispatch start passes here, so the human's own
# and `cl` sessions keep the autoCompactWindow setting. Why: compacting earlier lowers the context every
# request re-reads; the arm goes on the item (compact_window) so cost and redo can be split by it.
compact_arm() {
  carm=''
  if [[ "$DISPATCH_COMPACT_WINDOW" =~ ^[0-9]+$ ]]; then
    (( 10#$DISPATCH_COMPACT_WINDOW != 0 )) || return 0
    (( 10#$DISPATCH_COMPACT_WINDOW >= 100000 )) && { carm=$DISPATCH_COMPACT_WINDOW; carm=$((10#$carm)); }
  fi
  [ -n "$carm" ] || { say "start: DISPATCH_COMPACT_WINDOW=$DISPATCH_COMPACT_WINDOW is neither 0 nor a window of at least 100000 tokens, so $1 runs in no compaction arm"; return 0; }
  (( $(printf '%s' "$1" | cksum | cut -d' ' -f1) % 2 )) || carm=control
}

# compact_env <arm> -> the launch-line assignment of a treated arm, nothing for control or none. claude reads
# CLAUDE_CODE_AUTO_COMPACT_WINDOW ahead of the autoCompactWindow setting, and its subagents run in its process.
compact_env() { [[ "${1:-}" =~ ^[0-9]+$ ]] && printf 'CLAUDE_CODE_AUTO_COMPACT_WINDOW=%s ' "$1"; return 0; }

# claude_pin <item json> -> the model a claude item names before any start ran it (a canary lane's,
# fleet-triage canary queue --model): a pin like --model, so the lane is the model it says. A model a
# start recorded (the item has sessions) is not one, so a requeued item is picked afresh.
claude_pin() { jq -r 'select((.agent // "claude") == "claude" and (.sessions // "") == "") | .model // empty' <<<"${1:-null}"; }

# lane_sandbox <cwd> -- set the caller's sbx_env and sbx_flags for a claude start under
# DISPATCH_SANDBOX_PROFILE, both empty when the knob is empty (the lane runs as before). The profile
# and the lane's GitHub token go through lib/sandbox.sh, the code agentctl-run runs a lane under, so a
# session and a runner cannot drift: the hard gates are forced on, the git common dir of <cwd> is
# writable. The token reaches the pane as a file read by its shell, never on the launch line. rc 1 and
# no start when the profile is missing, malformed or unreadable (the item stays queued). With a
# worker <host>, that worker builds both (`fleet-dispatch lane-sandbox` there), from its own HOME,
# repo and token file, since the session runs there.
lane_sandbox() {
  local json out b
  sbx_env='' sbx_flags=''
  [ -n "$DISPATCH_SANDBOX_PROFILE" ] || return 0
  if [ -n "${2:-}" ]; then
    out=$(fleet_host_run "$2" env DISPATCH_SANDBOX_PROFILE="$DISPATCH_SANDBOX_PROFILE" DISPATCH_SANDBOX_GH_TOKEN_FILE="$DISPATCH_SANDBOX_GH_TOKEN_FILE" fleet-dispatch lane-sandbox "$1") && [ -n "$out" ] ||
      { say "start: $2 cannot apply lane sandbox '$DISPATCH_SANDBOX_PROFILE' (fleet-dispatch lane-sandbox there); nothing started"; return 1; }
    { IFS= read -r sbx_env; IFS= read -r sbx_flags; } <<<"$out"
    return 0
  fi
  # lib/sandbox.sh refuses through role_die (agentctl-run's, which exits). It is defined inside this
  # subshell so the exit ends the load and never the dispatcher, and no global copy of it can drift.
  json=$(role_die() { say "$*"; exit "$EX_CONFIG"; }
    cd "$1" && SANDBOX_PROFILE=$DISPATCH_SANDBOX_PROFILE GH_TOKEN_FILE=$DISPATCH_SANDBOX_GH_TOKEN_FILE && sandbox_load && sandbox_claude_settings) && [ -n "$json" ] ||
    { say "start: lane sandbox '$DISPATCH_SANDBOX_PROFILE' cannot be applied; nothing started"; return 1; }
  for b in $SANDBOX_HOLD_NEEDS; do
    command -v "$b" >/dev/null || { say "start: lane sandbox '$DISPATCH_SANDBOX_PROFILE' needs $b on PATH (sandbox-hold); nothing started"; return 1; }
  done
  sbx_flags=" --settings $(printf '%q' "$json")"
  if [ -n "$DISPATCH_SANDBOX_GH_TOKEN_FILE" ]; then
    sbx_env="GH_TOKEN=\"\$(tr -d '[:space:]' < $(printf '%q' "$DISPATCH_SANDBOX_GH_TOKEN_FILE"))\" env -u GITHUB_TOKEN "
  else
    sbx_env='env -u GH_TOKEN -u GITHUB_TOKEN '
  fi
  # claude runs under sandbox-hold, which keeps a plain clone's .git/commondir (denied in the
  # settings) in place only while the session runs (agent-run lib/sandbox.sh).
  sbx_env+="$(printf '%q' "$SANDBOX_HOLD") "
}

# cmd_lane_sandbox <cwd> -- lane_sandbox here for a dispatcher's start --host: its sbx_env, then its
# sbx_flags, one line each.
cmd_lane_sandbox() { local sbx_env sbx_flags; lane_sandbox "$1" || return 1; printf '%s\n%s\n' "$sbx_env" "$sbx_flags"; }

# last_mode <id> -> the permission mode it last ran in, from the transcript on any account, which
# outlives its server: a permission-mode line, or the mode on a user turn, whichever is last.
last_mode() {
  local t
  t=$("$HERE/agent-core" transcript "$1")
  [ -n "$t" ] || return 0
  tac "$t" | grep -m1 -o '"permissionMode":"[A-Za-z]*"' | cut -d'"' -f4
}

# resume_mode <id> <item mode> -> the mode a resume reopens in: the transcript's last one, else plan
# for a plan item (a resume must not skip its approval), else bypassPermissions.
resume_mode() {
  local m; m=$(last_mode "$1")
  if [ -n "$m" ]; then echo "$m"; elif [ "$2" = plan ]; then echo plan; else echo bypassPermissions; fi
}

# start_ready <server> <session> <pane> <ready text> [host] -- an account that never opened this folder asks "Do you
# trust this folder?" first, defaulting to "No, exit". claude-acct trust answers it once and waits
# for claude's mode footer, on the machine whose tmux holds the pane: a worker's own, over ssh. Run
# here for a worker pane, it waited on a session this machine does not have, and every razer-laptop
# start sat on the prompt (2026-11-18).
start_ready() {
  if [ -n "${5:-}" ]; then
    fleet_host_run "$5" claude-acct trust "$1" "$3" "$4" >/dev/null || say "$2: claude on $5 did not show \"$4\"; look at its pane there"
    return 0
  fi
  command -v claude-acct >/dev/null 2>&1 || return 0
  claude-acct trust "$1" "$3" "$4" >/dev/null || say "$2: claude did not show \"$4\"; look at its pane"
}

# harness_spends_gateway <harness> -- rc 0 when its runs go through the LiteLLM gateway.
harness_spends_gateway() {
  # bounded: the gateway launcher names, a handful
  jq -ne --arg h "$1" --slurpfile map "$HARNESSES" --argjson gl "$GATEWAY_LAUNCHERS" "{agent: \$h} | $SPENDS_GATEWAY_JQ" >/dev/null 2>&1
}

# harness_key_file <harness> -> the key file it spends: its own `key_file`, else the gateway's (the eval key).
harness_key_file() { jq -r --arg h "$1" '(.harnesses[$h].key_file // .gateway.key_file) | sub("^~"; env.HOME)' "$HARNESSES"; }

# harness_route <harness> <model> -> the gateway's name of the model's route, whose deployment budget
# the source's key budget does not show: an opencode id is <provider>/<gateway model>, every other
# launcher passes the gateway's name. Nothing for a model the harness does not map.
harness_route() {
  local id
  id=$(jq -r --arg h "$1" --arg m "$2" '.harnesses[$h].models[$m] // empty' "$HARNESSES" 2>/dev/null)
  [ "$(harness_launcher "$1")" != opencode ] || id=${id#*/}
  printf '%s' "$id"
}

# gateway_runenv <jail> <slug> <cfg> <config dir> <run dir> <harness:model> -> a sandboxed opencode run's
# env, which its replay (gateway_replay) takes too. AGENT_RUN_PAIR names the run for agent-core.
gateway_runenv() {
  printf '%s AGENT_QUEUE_ITEM=%q OPENCODE_CONFIG=%q OPENCODE_CONFIG_DIR=%q' "$1" "$2" "$3" "$4"
  printf ' OPENCODE_DISABLE_CLAUDE_CODE=1 OPENCODE_DISABLE_PROJECT_CONFIG=1 XDG_DATA_HOME=%q XDG_CACHE_HOME=%q' "$5/data" "$5/cache"
  printf ' XDG_STATE_HOME=%q AGENT_RUN_PAIR=%q' "$5/state" "$6"
}

# gateway_replay <cmd> <tail> <runenv> <srtc> <slug> <viewer> <srt settings> -> the sandboxed launch line:
# after its tail the pane stays a session: @headless marks it, and the viewer opens the run's transcript
# in the same jail and srt settings, unattended no more (opencode's TUI on its session id, without
# --auto; agy's on its conversation). AGENT_RUN_RESULT is what the run left (run-result), for
# agent-core's row. reap closes the session once its item leaves review (reap_replays), so the srt
# settings go on the shell's exit, a close or kill too. A close (tmux kill-session) hangs up only the
# pane's shell, and a shell defers a trapped signal until its foreground child exits, which `timeout`
# (its own process group) and the viewer never do, so the settings stayed (ar-9572). So the steps run
# as one job the shell waits on: a hangup or TERM ends the wait at once, the trap hangs up the pane's
# session (tmux made the shell its leader) and exits. The job keeps the pane's tty (fd 3), its Ctrl-C
# (a non-interactive shell's job ignores INT and QUIT) and zsh's niceness (bg_nice). The shell ignores
# Ctrl-C only once the job is forked (bash's job could not undo an ignore it was started with), so a
# Ctrl-C ends the job and the shell outlives it to run its EXIT trap.
gateway_replay() {
  local replay hup='trap "" HUP TERM; pkill -HUP -s $$; exit 129'
  replay="tmux set-option -t \"\$TMUX_PANE\" @headless $(printf '%q' "$5") 2>/dev/null; $3"
  replay="$replay AGENT_RUN_RESULT=\"\$(fleet-dispatch run-result $(printf '%q' "$5") 2>/dev/null)\" $4 $6"
  printf '%s' "trap $(printf '%q' "rm -f $(printf '%q' "$7")") EXIT; trap '$hup' HUP TERM;" \
    ' [ -z "${ZSH_VERSION:-}" ] || setopt no_bg_nice; exec 3<&0;' " { trap - INT QUIT; $1; $2; $replay; }; } <&3 3<&- & trap '' INT QUIT; wait \$!"
}

# replay_record <harness> <item> <server> <session> [host] -- for a sandboxed harness, record the session
# its run's pane stays open in on its replay (gateway_replay), as DIR/replay/<item>@<session>, which
# reap_replays reads to close it.
replay_record() {
  [ "$1" != claude ] && [ -n "$(harness_sandbox "$1")" ] || return 0
  { mkdir -p "$DIR/replay" && printf '%s\t%s\t%s\n' "$3" "$4" "${5:-}" > "$DIR/replay/$2@$4"; } ||
    say "could not record $4 for reap; its replay stays open until closed by hand"
}

# sandbox_wrap <harness> <item json> <session id> <jail and srt prefix> <direct pair or empty> <model> -- put cmd (a sandboxed
# run's env and srt, gateway_launch's) inside the harness's timeout, and set tail to what follows the run.
# A canary's steps the brief leaves out read and write fleet state, so they run here, outside the
# sandbox, before and after it; the run can neither reach its oracle nor write its score. The oracle
# runs the code the model wrote, so the score runs that command back inside the jail. A start that
# fails skips the run and the score: the tree was never put at base, so a score there would grade the
# merged code. It closes the item cancelled with what the start printed (canary-close --no-start), so the
# run is filed unrated with its reason; before, the pane closed, reap read "session gone, no PR", and 40
# runs of 2026-11-30 left no reason at all (ar-7427). A trainee's run is followed by its review hand-off (cmd_trainee_review), which reads the
# diff the run left whatever way the run ended; a direct run's by its landing (cmd_direct_land), given
# the run's exit status, so a run that did not end clean lands nothing. The score is given why the
# session ended: the tail writes it to the item (cmd_record_end, read here where the run ran), which the score
# reads, so a provider refusal or a timeout scores not run, never a model fail. The score is told the harness and model
# the start launched, since a run that ends in seconds scores before the start records them on the item.
sandbox_wrap() {
  local slug tmo
  slug=$(jq -r .slug <<<"$2")
  tmo="timeout $(jq -r --arg h "$1" '.harnesses[$h].timeout_min' "$HARNESSES")m"
  if is_canary "$2"; then
    cmd="{ canary_err=\$(fleet-bench canary start $(printf '%q' "$(jq -r .canary <<<"$2")") 2>&1) && printf '%s\\n' \"\$canary_err\" || { fleet-dispatch canary-close $(printf '%q' "$slug") --no-start \"\$canary_err\"; false; }; } && { $tmo $cmd"
    tail="fleet-dispatch record-end $(printf '%q' "$slug") $(printf '%q' "$1") $3; BENCH_CANARY_WRAP=$(printf '%q' "$4") BENCH_CANARY_HARNESS=$(printf '%q' "$1") BENCH_CANARY_MODEL=$(printf '%q' "$6") AGENT_QUEUE_ITEM=$(printf '%q' "$slug") BENCH_CANARY_RUN_LOG=$(printf '%q' "fleet-dispatch run-log $(printf '%q' "$1") $3") fleet-bench canary score $(printf '%q' "$(jq -r .canary <<<"$2")") && fleet-dispatch canary-close $(printf '%q' "$slug")"
  else
    cmd="{ $tmo $cmd"
    tail="fleet-dispatch trainee-review $(printf '%q' "$slug")"
    [ -z "${5:-}" ] || tail="fleet-dispatch direct-land $(printf '%q' "$slug") --rc \$?"
  fi
}

# gateway_jail <run dir> <sid> -> two lines for a sandboxed run: the jail, the cleared env plus the run's
# tmp for srt's sockets (TMPDIR) and for the child, which srt hands CLAUDE_CODE_TMPDIR as its TMPDIR
# (else /tmp/claude, masked here); and srt on this run's settings. Both the run and the oracle its score
# runs (BENCH_CANARY_WRAP) go inside them.
gateway_jail() {
  printf '%s TMPDIR=%q CLAUDE_CODE_TMPDIR=%q\n' "$(sandbox_env_clear)" "$1/tmp" "$1/tmp"
  printf 'srt --settings %q --\n' "$1/srt-$2.json"
}

# agy_parts <run dir> <sid> <slug> <harness:model> <model id> <brief> -> five lines for gateway_launch's
# agy case: the jail (env -i, the run's tmp), the srt prefix, the run env, agy's print-mode args and the
# replay's viewer (agy's TUI on the run's conversation). agy has no switch for its global rules or its
# subagent tools, so the jail is what holds it: the shell it gives the model sees the worktree, agy's
# binary and state (~/.gemini/antigravity-cli) and the run's tmp (sandbox_agy_settings). agent-agy,
# outside the jail, keeps the run's log in the masked run dir for item_end and agentctl-session-outcomes.
# Print mode takes the brief as -p's value, so every flag goes ahead of it.
agy_parts() {
  local jail srtc
  { read -r jail; read -r srtc; } < <(gateway_jail "$1" "$2")
  printf '%s\n%s\n%s AGENT_QUEUE_ITEM=%q AGENT_RUN_PAIR=%q\n' "$jail" "$srtc" "$jail" "$3" "$4"
  printf 'agy --output-format stream-json --dangerously-skip-permissions --model %q -p %q\n' "$5" "$6"
  printf '%s\n' "agy \$(jq -rR 'fromjson? | select(.event == \"init\") | \"--conversation \" + .conversation_id' $(printf '%q' "$1/$2.jsonl") 2>/dev/null | head -n 1)"
}

# gateway_launch <harness> <model> <item json> <brief> [direct pair] -- past every refusal, set cmd to the launch
# line, sid to the session id an opencode or agy run takes, and srt_out to the srt settings a sandboxed one wrote
# (on --host's worker), which the pane's trap removes and a start that opens no pane removes itself (start_srt_drop).
# Refuses (rc 2, or 1 for the budget or room) before anything starts. No default model: on this lane the pairing is the experiment, and the map is what
# stops `--model opus` on claude-lazer, which pins every slot to Sonnet, from mislabelling the run.
# A pane inherits its tmux server's environment, so each line drops the master key.
# A direct pair (cmd_start, direct_why) is a run model-lane promoted the pair for: its tail lands the diff.
gateway_launch() {
  local harness="$1" model="$2" it="$3" brief="$4" drc="${5:-}" slug id left file src repo dir thread salvage effort cdir pwhy proj sbx run cfg jail srtc tail prep runenv argv viewer
  [ -r "$HARNESSES" ] || { say "start: no harness map at $HARNESSES"; return 2; }
  jq -e --arg h "$harness" '.harnesses | has($h)' "$HARNESSES" >/dev/null || { say "start: unknown harness: $harness"; return 2; }
  [ -n "$model" ] || { say "start: harness $harness needs --model, or a model: on the item"; return 2; }
  id=$(jq -r --arg h "$harness" --arg m "$model" '.harnesses[$h].models[$m] // empty' "$HARNESSES")
  [ -n "$id" ] || { say "start: harness $harness has no model $model"; return 2; }; [ "$(harness_launcher "$harness")" = claude-lazer ] || set_ready "$harness" ''   # claude-lazer's launch_mode states its own
  # The backstop to route(): a hand --harness start reaches here without it.
  proj=$(jq -r '.project // ""' <<<"$it")
  pwhy=$(harness_project_why "$HARNESSES" "$harness" "$proj") ||
    { say "start: $harness refuses $(jq -r .slug <<<"$it"): $pwhy"; return 2; }
  # A harness with a project allowlist is public-only: an opencode run under its own config_dir (the
  # launch below), or an agy run in a lane sandbox that masks all of ~/ (agy has no switch for its
  # global rules), each in its own lane sandbox, in the item's own repo or a worktree of it (in_repo_dir), so a hand --cwd
  # cannot take it elsewhere. Without the sandbox its shell could read every private path and the pane env.
  if harness_has_allowlist "$HARNESSES" "$harness"; then
    { [ "$(harness_launcher "$harness")" = opencode ] && [ -n "$(jq -r --arg h "$harness" '.harnesses[$h].config_dir // empty' "$HARNESSES")" ]; } ||
      { [ "$(harness_launcher "$harness")" = agy ] && sandbox_masks_home "$(harness_sandbox "$harness")"; } ||
      { say "start: $harness has a projects allowlist, so it must be an opencode harness with a config_dir, or an agy one whose lane sandbox masks ~/, or its run would load the private rules"; return 2; }
    in_repo_dir "$cwd" "$(project_repo_path "$proj")" ||
      { say "start: $harness runs only in $proj's own repo, not $cwd"; return 2; }
    [ -n "$(harness_sandbox "$harness")" ] ||
      { say "start: $harness has a projects allowlist, so it must name a lane sandbox (sandbox:), or its shell could read the private paths and the pane env"; return 2; }
  fi
  # Room is claude-acct's verdict on the source the harness spends; a cloud session spends a Claude
  # account, picked at launch, so it asks for any account with room.
  if [ "$(harness_launcher "$harness")" = claude-cloud ]; then
    left=$(claude-acct room --json 2>/dev/null)
    jq -e '.pick != null' <<<"$left" >/dev/null 2>&1 || { say "start: $harness has no room: $(jq -r '.why // empty' <<<"$left" 2>/dev/null)"; return 1; }
  else
    src=$(harness_source "$harness")
    [ -n "$src" ] || { say "start: harness $harness has no source in $HARNESSES"; return 2; }
    # --model: the model's own route (harness_route), which route() asks the same verdict of.
    left=$(claude-acct room --source "$src" --model "$(harness_route "$harness" "$model")" 2>&1) || { say "start: $harness has no room: $left"; return 1; }
  fi
  slug=$(jq -r .slug <<<"$it")
  file=$(harness_key_file "$harness")
  takes_plan "$harness" || [ "$(jq -r .mode <<<"$it")" != plan ] || { say "start: $harness runs to its end and cannot wait on a plan; $slug is a plan item"; return 2; }
  sbx=$(harness_sandbox "$harness")
  if [ -n "$sbx" ]; then
    case "$(harness_launcher "$harness")" in opencode | agy) ;;
      *) say "start: $harness names lane sandbox '$sbx', which only an opencode or agy harness holds; nothing started"; return 2 ;;
    esac
    [ -n "$drc" ] || pwhy=$(sandbox_item_why "$it" "$harness") || { say "start: $harness $pwhy ($slug)"; return 2; }
  fi
  case "$(harness_launcher "$harness")" in
    claude-lazer)
      launch_mode "$harness" "$(jq -r 'if .mode == "plan" then "plan" else "bypassPermissions" end' <<<"$it")"
      cmd="AGENT_QUEUE_ITEM=$(printf '%q' "$slug") $(telemetry_env "$cwd" "$slug")env -u CLAUDE_CONFIG_DIR -u LITELLM_MASTER_KEY CLAUDE_LAZER_KEY=$(printf '%q' "$file") AGENT_HARNESS=$(printf '%q' "$harness")"
      sid=$(new_sid) || { say "start: no session id for queue item $slug; it stays queued"; return 1; }
      cmd="$cmd ANTHROPIC_CUSTOM_HEADERS=$(printf '%q' "x-litellm-tags: queue:$slug") claude-lazer --model $(printf '%q' "$id") --session-id $sid $flags $(printf '%q' "$brief")"
      ;;
    opencode)
      # Standalone: the background service would not see this run's env or config. Nothing else can name the run for the
      # outcome join, so the id is chosen here; fleet-shepherd's GATEWAY_RUN_JQ reads its ses_eval prefix (ar-9347).
      sid="ses_eval$(date +%s%N)"
      cfg=$(jq -r --arg h "$harness" '.harnesses[$h].config | sub("^~"; env.HOME)' "$HARNESSES")
      cmd="AGENT_QUEUE_ITEM=$(printf '%q' "$slug") OPENCODE_CONFIG=$(printf '%q' "$cfg") env -u LITELLM_MASTER_KEY"
      # config_dir stands in for ~/.config/opencode, whose global rules, agents, commands and plugins
      # are private: a public-only harness (ocfree) loads none of them, nor Claude Code's (~/.claude),
      # nor an AGENTS.md found above the worktree (~/AGENTS.md is the private overlay's).
      cdir=$(jq -r --arg h "$harness" '.harnesses[$h].config_dir // empty | sub("^~"; env.HOME)' "$HARNESSES")
      if [ -n "$cdir" ]; then
        # A sandboxed run's harness_prep makes it, on the machine the run runs on.
        [ -n "$sbx" ] || mkdir -p "$cdir" || { say "start: no config_dir $cdir for $harness"; return 1; }
        cmd="$cmd OPENCODE_CONFIG_DIR=$(printf '%q' "$cdir") OPENCODE_DISABLE_CLAUDE_CODE=1 OPENCODE_DISABLE_PROJECT_CONFIG=1"
      fi
      if [ -n "$sbx" ]; then
        # The lane sandbox (lib/sandbox.sh, srt): the shell opencode gives the model sees the worktree,
        # the harness's config and key, and its config_dir (the run dir inside it); its network is the
        # profile's hosts alone (no host loopback, where the unsandboxed opencode service listens) and its
        # env SANDBOX_ENV_KEEP. Data, cache, state and srt's sockets live in the run dir, so the shared
        # opencode.db (other harnesses' sessions) and auth.json stay masked. No srt refuses the start.
        # harness_prep builds all of it where the run runs: a fleet worker's (cmd_start --host) over ssh.
        [ -n "$cdir" ] || { say "start: $harness names lane sandbox '$sbx' but no config_dir to keep its runs in; nothing started"; return 2; }
        if [ -n "${host:-}" ]; then prep=$(fleet_host_run "$host" fleet-dispatch harness-prep "$harness" "$sid" "$cwd")
        else prep=$(harness_prep "$harness" "$sid" "$cwd"); fi &&
          IFS=$'\t' read -r cfg run cdir <<<"$prep" && [ -n "$cdir" ] && srt_out="$run/srt-$sid.json" ||
          { say "start: lane sandbox '$sbx' cannot be applied to $harness${host:+ on $host}; nothing started"; return 1; }
        { read -r jail; read -r srtc; } < <(gateway_jail "$run" "$sid")
        runenv=$(gateway_runenv "$jail" "$slug" "$cfg" "$cdir" "$run" "$harness:$model")
        cmd="$runenv $srtc"
        sandbox_wrap "$harness" "$it" "$sid" "$jail $srtc" "$drc" "$model"
      else
        cmd="$cmd timeout $(jq -r --arg h "$harness" '.harnesses[$h].timeout_min' "$HARNESSES")m"
      fi
      cmd="$cmd opencode run --standalone --auto --session $sid"
      cmd="$cmd --title $(printf '%q' "$slug") --model $(printf '%q' "$id") --agent build $(printf '%q' "$brief") </dev/null"
      [ -z "$sbx" ] || cmd=$(gateway_replay "$cmd" "$tail" "$runenv" "$srtc" "$slug" "opencode --standalone --session $sid" "$run/srt-$sid.json")
      ;;
    agy)
      # The Antigravity CLI, on the human's Google login (AI Pro), only inside its lane sandbox (agy_parts says why).
      [ -n "$sbx" ] || { say "start: $harness runs agy, which runs only in a lane sandbox (sandbox: in $HARNESSES); nothing started"; return 2; }
      sid="agy_$(date +%s%N)"
      if [ -n "${host:-}" ]; then prep=$(fleet_host_run "$host" fleet-dispatch harness-prep "$harness" "$sid" "$cwd")
      else prep=$(harness_prep "$harness" "$sid" "$cwd"); fi && run=$prep && [ -n "$run" ] && srt_out="$run/srt-$sid.json" ||
        { say "start: lane sandbox '$sbx' cannot be applied to $harness${host:+ on $host}; nothing started"; return 1; }
      { read -r jail; read -r srtc; read -r runenv; read -r argv; read -r viewer; } < <(agy_parts "$run" "$sid" "$slug" "$harness:$model" "$id" "$brief")
      cmd="agent-agy run --log $(printf '%q' "$run/$sid.jsonl") -- $runenv $srtc"
      sandbox_wrap "$harness" "$it" "$sid" "$jail $srtc" "$drc" "$model"
      cmd=$(gateway_replay "$cmd $argv" "$tail" "$runenv" "$srtc" "$slug" "$viewer" "$run/srt-$sid.json")
      ;;
    codex)
      # The ChatGPT login bills the plan; an API key in the pane's env would bill per token instead.
      # agent-codex claims the thread id on the item when codex names it. Codex runs only the hooks
      # it has trusted, and a hooks.json the sync rewrote is trusted no more: the bypass makes a fleet
      # run fire ~/.codex/hooks.json as written (the guards, and the Stop check that it closed its item).
      # An item whose last run's thread can be taken up resumes it (resume_thread), here, on the
      # salvage branch that run pushed when it left work (agent-codex checks it out, or refuses).
      cmd="AGENT_QUEUE_ITEM=$(printf '%q' "$slug") env -u LITELLM_MASTER_KEY -u OPENAI_API_KEY -u CODEX_API_KEY"
      cmd="$cmd timeout $(jq -r --arg h "$harness" '.harnesses[$h].timeout_min' "$HARNESSES")m agent-codex"
      read -r thread _ < <(resume_thread "$it" "$harness") || thread=''
      if [ -n "$thread" ]; then
        salvage=$(jq -r '.salvage // empty' <<<"$it")
        cmd="$cmd resume ${salvage:+--salvage $(printf '%q' "$salvage") }$thread -m $(printf '%q' "$id")"
      else
        cmd="$cmd run -m $(printf '%q' "$id")"
      fi
      cmd="$cmd --dangerously-bypass-approvals-and-sandbox --dangerously-bypass-hook-trust --skip-git-repo-check"
      # An item's effort: (a canary lane's, fleet-triage canary queue --effort) overrides config.toml's.
      effort=$(jq -r '.effort // empty' <<<"$it")
      [ -z "$effort" ] || cmd="$cmd -c model_reasoning_effort=$(printf '%q' "$effort")"
      [ -n "$thread" ] || cmd="$cmd --color never"   # a resume takes no --color
      cmd="$cmd $(printf '%q' "$brief")"
      ;;
    claude-cloud)
      # A Claude cloud session: a fresh GitHub clone on Anthropic's VM, billed to the plan, with none of
      # this machine's skills, hooks or queue. So only an oneshot item below tier 3 may go, and only
      # from a GitHub repo; claude-cloud-run keeps the pane until the session's PR is found.
      [ "$(jq -r .mode <<<"$it")" != plan ] || { say "start: a cloud session cannot wait on a plan; $slug is a plan item"; return 2; }
      [ "$(item_tier "$it")" != 3 ] || { say "start: $slug is tier 3, which merges behind a local gate a cloud session lacks"; return 2; }
      repo=$(cloud_repo "$cwd") || { say "start: $slug has no GitHub repo for a cloud session to clone: $cwd"; return 2; }
      # acct is cmd_start's (dynamic scope): the claude account this session bills, recorded as account=.
      dir=$(account_dir); acct=$(name_of "$dir")
      cmd="AGENT_QUEUE_ITEM=$(printf '%q' "$slug") $(account_env "$dir")CLOUD_TIMEOUT_MIN=$(jq -r --arg h "$harness" '.harnesses[$h].timeout_min' "$HARNESSES")"
      cmd="$cmd claude-cloud-run $(printf '%q' "$slug") $(printf '%q' "$repo") $(printf '%q' "$brief")"
      ;;
    *) say "start: no launcher for harness $harness"; return 2 ;;
  esac
}

# cloud_repo <dir> -> owner/repo of the GitHub remote a cloud session would clone; rc 1 for any other host.
cloud_repo() { origin_repo "$1" github.com; }

# cloud_routed <slug> -> rc 0 when the queued item is a claude one tagged cloud-ok, which runs in a cloud
# session: the tag is the human's word that it is self-contained, on GitHub, and needs no local skill.
# An item that names another model (agent: codex, model: opus) is not routed: the cloud has one model.
# agent=claude-cloud is what a start recorded, so a re-queued item routes again.
cloud_routed() {
  agent-queue show "$1" --json 2>/dev/null |
    jq -e '((.agent // "claude") | . == "claude" or . == "claude-cloud") and ((.model // "") | . == "" or . == "cloud") and ((" " + (.tags // "") + " ") | contains(" cloud-ok "))' >/dev/null 2>&1
}

# harness_tier_why <harness> <item json> -> why the harness may not take the item, rc 1: the item's tier
# (item_tier) is over the harness's `max_tier` in the map, its trust ceiling until its runs score beside
# claude's (raising it is the human's promotion step). Nothing and rc 0 when the harness names no
# max_tier, the item is a canary (it replays a merged PR and opens no PR: an eval, not work), or the
# harness takes it as a trainee row (trainee_why), whose diff an Opus review lands or rejects. rc 2,
# failing closed, when max_tier is not 1, 2 or 3. Why: the human held unscored harnesses off anything
# critical (2026-11-12).
harness_tier_why() {
  local max tier
  max=$(jq -r --arg h "$1" '.harnesses[$h] // {} | if has("max_tier") then .max_tier | tojson else "none" end' "$HARNESSES" 2>/dev/null) ||
    { echo "$HARNESSES is unreadable, so its max_tier is unknown"; return 2; }
  [ "$max" != none ] || return 0
  [[ "$max" =~ ^[123]$ ]] || { echo "its max_tier in $HARNESSES is not 1, 2 or 3"; return 2; }
  ! is_canary "$2" || return 0
  tier=$(item_tier "$2")
  [ "$tier" -gt "$max" ] || return 0
  # A trainee row is held to the trainee block's tiers instead: an Opus review lands its diff or not.
  # Only in a lane sandbox, where every run but a canary or a direct one is stamped a trainee's.
  [ -z "$(harness_sandbox "$1")" ] || ! trainee_why "$2" "$1" >/dev/null || return 0
  echo "it takes tier $max work at most (max_tier in $HARNESSES, until its runs score beside claude), and this is tier $tier"
  return 1
}

# kind_opens_pr <item json> [unregistered: pr|no] -> rc 0 when the item's kind opens a PR (its kind's `exit` in kinds.json
# is pr or empty), or it has no kind. A kind kinds.json does not register opens one only when `unregistered` is pr, the
# default (the ladder's: a title it cannot class is an ordinary row); the capability gate says no, so a verify row,
# which only reports, needs no CI gate. The caller has run load_kinds.
kind_opens_pr() {
  local kind
  kind=$(item_kind "$1")
  [ -n "$kind" ] || return 0
  if [ -v 'KIND_EXIT[$kind]' ]; then [ -z "${KIND_EXIT[$kind]}" ] || [ "${KIND_EXIT[$kind]}" = pr ]
  else [ "${2:-pr}" = pr ]; fi
}

# harness_needs_why <harness> <item json> <tier> <pinned 0|1> -> why the harness lacks a capability the item needs,
# rc 1; rc 2, failing closed, when the map or the stack list cannot say; nothing and rc 0 when it has them all.
# The one place a harness is refused for what it cannot do, from its `capabilities` list in the map (the
# vocabulary and each one's why are the map's top-level `capabilities`): adding a harness is a map entry, never
# new code here. A row needs lane_sandbox under DISPATCH_SANDBOX_PROFILE, code_review when routed (not pinned) as
# a red past the unattended ceiling (the red-fix gate), and each stack-bound capability (`stack` in the
# vocabulary: unity_gate) when the item's project is in that stack of MATRIX and its kind opens a PR (a canary
# replays a merged PR and opens none; kind_opens_pr). Claude, which route() takes before this, has them all.
harness_needs_why() {
  local h="$1" it="$2" tier="$3" pinned="$4" project cap stack why rc needs=() rows
  [ -z "$DISPATCH_SANDBOX_PROFILE" ] || needs+=(lane_sandbox)
  [ "$pinned" = 1 ] || [ "$tier" -le "$UNATTENDED_TIER_CEILING" ] || ! is_red "$it" || needs+=(code_review)
  if ! is_canary "$it"; then
    load_kinds
    if kind_opens_pr "$it" no; then
      rows=$(jq -r --arg h "$h" '(.harnesses[$h].capabilities // []) as $has | (.capabilities // {}) | to_entries[]
        | select(.value.stack != null) | . as $c | select($has | index($c.key) | not) | "\($c.key)\t\($c.value.stack)"' "$HARNESSES" 2>/dev/null) ||
        { echo "$HARNESSES is unreadable, so its capabilities are unknown"; return 2; }
      project=$(jq -r '.project // ""' <<<"$it")
      while IFS=$'\t' read -r cap stack; do
        [ -n "$cap" ] || continue
        rc=0; jq -e --arg s "$stack" --arg p "$project" '.stacks[$s].projects // [] | index([$p])' "$MATRIX" >/dev/null 2>&1 || rc=$?   # 1: not in the stack, which set -e must not take for a failure
        [ "$rc" = 0 ] && needs+=("$cap")
        [ "$rc" = 0 ] || [ "$rc" = 1 ] || { echo "the stack list $MATRIX is unreadable, so what $project needs is unknown"; return 2; }
      done <<<"$rows"
    fi
  fi
  for cap in "${needs[@]}"; do
    jq -e --arg h "$h" --arg c "$cap" '.harnesses[$h].capabilities // [] | any(. == $c)' "$HARNESSES" >/dev/null 2>&1 && continue
    why=$(jq -r --arg c "$cap" '.capabilities[$c].why // empty' "$HARNESSES" 2>/dev/null)
    echo "it lacks the $cap capability (capabilities in $HARNESSES)${why:+: $why}"
    return 1
  done
}

# sandbox_item_why <item json> <harness> [model] [verdict] -> why a sandboxed harness cannot run the
# item, or nothing. Its run sees its worktree alone (no skills, queue, gh or push), so it takes a canary
# item that names its task (`canary`, fleet-triage canary queue sets it), a row of a class model-lane
# promoted the pair for (direct_why), or a trainee row (trainee_why): fleet-dispatch runs the canary
# steps, the direct landing, or the trainee's review hand-off, around the run (gateway_launch).
sandbox_item_why() {
  local why
  is_canary "$1" && [ -n "$(jq -r '.canary // empty' <<<"$1")" ] && return 0
  [ -n "${3:-}" ] && direct_why "$1" "$2" "$3" "${4:-}" >/dev/null && return 0
  why=$(trainee_why "$1" "$2") && return 0
  echo "runs in a sandbox that sees its worktree alone, so it takes only a canary item with its task id (canary:), a class promoted for it or a trainee row, and $why"
  return 1
}

# takes_plan <harness> -- it can run a plan item: a pane that waits on the human at its plan, or a
# headless run that resumes, which posts the plan as an ask and is resumed on the answer (item_brief).
takes_plan() { ! headless "$1" || resumes "$1"; }

# resume_thread <item json> <harness> -> "<thread id> <rollout file>" when a start of the item on that
# harness takes up its last run's thread instead of starting cold: the harness resumes, the last run was
# on it, its rollout is on disk, and the item has no PR (fix_ci_brief owns a PR's red) and is no canary,
# which is scored fresh. The cases it covers: a requeue at the usage limit, an answered ask, a plan's approval.
resume_thread() {
  resumes "$2" && [ "$(jq -r '.agent // "claude"' <<<"$1")" = "$2" ] || return 0
  [ -z "$(jq -r '.pr // ""' <<<"$1")" ] && ! is_canary "$1" || return 0
  item_rollout "$1"
}

# claude_only_cands <candidates json> -- rc 0 when claude is the one harness among them, so no source but a Claude
# account can take the item (claude_only_skip). Never on the trainee floor, whose candidates are the floor's harness alone.
claude_only_cands() {
  [ "${TRAINEE_PASS:-0}" = 0 ] && jq -e 'all(.harness == "claude")' <<<"$1" >/dev/null 2>&1   # mechanism: the trainee floor's own mark
}

# route <item json> <verdict json, or empty> -- the candidate a run start takes: ROUTE_HARNESS and
# ROUTE_MODEL (empty for claude, which runs the verdict's model), or rc 1 with every refusal in
# ROUTE_WHY. A pinned item's harness is its one candidate; an item with no verdict candidates runs on
# claude. Candidates go in fit order and, within a fit, by their source's rank, lowest first (use it or
# lose it): claude's is the rank of the account acct_room picked (its rc in the caller's ACCT_RC), every
# other's the rank of its source in ACCT_ROWS. Claude needs an account with room. Another harness needs
# its source's room, this machine (a fleet worker and a sandbox profile run claude only), an item it can
# hold (takes_plan: a headless one that cannot resume takes no plan item), on a headless one never an
# excluded kind of work (excluded_kind: deploy, prod, secrets and the rest, pinned or not, and none at
# all while that list is unreadable), an item of a project its `projects` allowlist names when it has
# one (harness_project_why, pinned or not: ocfree carries public input only), an item no higher than
# its `max_tier` unless a canary or a trainee row (harness_tier_why, pinned or not), only a canary or trainee item when
# it runs in its own lane sandbox (sandbox_item_why; a trainee row offers the trainees first), and, when routed rather
# than pinned, a tier within the unattended ceiling: only a red goes past it, or a trainee row (trainee_why: its
# review lands it, behind review_gate when it is tier 3). It also needs every capability the item calls for in
# the harness's `capabilities` (harness_needs_why: the lane sandbox, the red-fix gate's code_review, a stack's
# unity_gate), pinned or not except the red-fix gate. A `metered`
# harness (pay-per-use, GLM) is overflow: routed, it takes only a class it was promoted for or its trial
# pick, only while no account has room, and only tier-1 work, so an unscored lane never spends on spare work.
# Where the start lands must run the harness (place_harness_why): a placed worker's kit, or here the source's login.
# Refused, it returns 2 rather than 1 when claude was its one candidate (claude_only_cands).
route() {
  local it="$1" verdict="$2" cands h m src tier pinned=0 overflow excl='' erc='' hl pwhy project trn why=()
  ROUTE_HARNESS='' ROUTE_MODEL='' ROUTE_WHY=''
  project=$(jq -r '.project // ""' <<<"$it")
  item_pinned "$it" && pinned=1
  if [ "$pinned" = 1 ]; then cands=$(jq -c '[{harness: .agent, model: (.model // ""), fit: 0}]' <<<"$it")
  else cands=$(jq -c '.candidates // empty | select(length > 0)' <<<"${verdict:-null}" 2>/dev/null); fi
  [ -n "$cands" ] || cands='[{"harness": "claude", "model": "", "fit": 0}]'
  # A trainee row (trainee_why) offers the trainees ahead of every other fit, one model per harness picked
  # by the slug, so a trainee takes it whenever its source has room, the Claude hold or not; a trainee
  # past its cap or with no room falls to the verdict's own candidates. Only a harness in a lane sandbox
  # trains: that is where its cap and review hand-off are applied (sandbox_item_why, gateway_launch). A
  # pair the verdict promoted for the class is no trainee there (it runs direct), nor is one it holds (`held`).
  if [ "$pinned" = 0 ] && trainee_why "$it" >/dev/null &&
    # bounded: the trainee lane config, a few KB; an epoch second or a count; a number or flag with a null or zero default
    trn=$(jq -c --argjson t "$TRAINEE_CONF" --slurpfile H "$HARNESSES" --argjson n "$(cksum <<<"$(jq -r .slug <<<"$it")" | cut -d' ' -f1)" \
      --argjson v "${verdict:-null}" '. as $c | ((($v // {}).direct // []) + (($v // {}).held // [])) as $p
        | [$t.candidates[] | select(($H[0].harnesses[.harness].sandbox // "") != "" and ("\(.harness):\(.model)" as $k | $p | index($k) | not))]
        | [group_by(.harness)[] | .[$n % length] | . + {fit: -1}] + $c' <<<"$cands"); then
    cands=$trn
  fi
  # A trainee-floor start (trainee_floor_start) takes the floor's harness as a trainee, nothing else.
  if [ "${TRAINEE_PASS:-0}" = 1 ]; then
    cands=$(jq -c --arg h "${TRAINEE_HARNESS:-}" '[.[] | select(.fit == -1 and .harness == $h)]' <<<"$cands")
    [ "$cands" != '[]' ] || { ROUTE_WHY="the trainee floor starts ${TRAINEE_HARNESS:-a trainee} as a trainee only, and it is none for this item"; return 1; }
  fi
  tier=$(item_tier "$it")
  load_kinds   # once here: harness_needs_why runs in a subshell per candidate, which inherits it (its own load_kinds is then a no-op)
  while read -r h m; do
    if [ "$h" = claude ]; then
      [ "${CLAUDE_FULL:-0}" = 0 ] || { why+=("claude: the Claude pace target is full"); continue; }
      [ -z "${PLACE_HOST:-}" ] || host_runs "$PLACE_HOST" claude || { why+=("claude: placed on $PLACE_HOST, which does not run it (fleet-dispatch hosts)"); continue; }
      [ "${ACCT_RC:-1}" = 0 ] && { ROUTE_HARNESS=claude; return 0; }
      why+=("claude: no account has room"); continue
    fi
    src=$(harness_source "$h") hl=0
    headless "$h" && hl=1
    [ "$hl" = 0 ] || [ -n "$erc" ] || { excl=$(excluded_kind "$it"); erc=$?; }   # once, and only for a headless one
    overflow=0; [ "$pinned" = 0 ] && harness_flag "$h" metered && overflow=1
    if [ -z "$src" ]; then why+=("$h: no source in $HARNESSES")
    elif harness_spends_gateway "$h" && { load_gateway_down; [ -n "$GATEWAY_DOWN" ]; }; then why+=("$h: $GATEWAY_DOWN")
    elif ! pwhy=$(harness_project_why "$HARNESSES" "$h" "$project"); then why+=("$h: $pwhy")
    elif ! pwhy=$(harness_tier_why "$h" "$it"); then why+=("$h: $pwhy")
    elif [ -n "$(harness_sandbox "$h")" ] && ! pwhy=$(sandbox_item_why "$it" "$h" "$m" "$verdict"); then why+=("$h: $pwhy")
    elif [ -z "$m" ]; then why+=("$h: the item names no model: for it")
    elif place_harness_why "$h" "$src"; then why+=("$h: $pwhy")
    elif ! takes_plan "$h" && [ "$(jq -r .mode <<<"$it")" = plan ]; then why+=("$h: runs headless and cannot resume, and this is a plan item")
    elif [ "$hl" = 1 ] && [ "$erc" = 0 ]; then why+=("$h: runs headless, and this is $excl work (excluded in $MATRIX)")
    elif [ "$hl" = 1 ] && [ "$erc" = 2 ]; then why+=("$h: runs headless, and the exclusion list $MATRIX is unreadable or has a bad match")
    elif ! pwhy=$(harness_needs_why "$h" "$it" "$tier" "$pinned"); then why+=("$h: $pwhy")
    elif [ "$overflow" = 1 ] && ! jq -e --arg c "$h:$m" '.trial == $c or any(.promoted[]?, .direct[]?; . == $c)' <<<"${verdict:-null}" >/dev/null 2>&1; then
      why+=("$h: pay-per-use, so it takes only a class it was promoted for or its trial pick")
    elif [ "$overflow" = 1 ] && [ "${ACCT_RC:-1}" = 0 ]; then why+=("$h: pay-per-use, and an account has room")
    elif [ "$overflow" = 1 ] && [ "$tier" -gt 1 ]; then why+=("$h: pay-per-use takes tier-1 work only, and this is tier $tier")
    elif [ "$pinned" = 0 ] && [ "$tier" -gt "$UNATTENDED_TIER_CEILING" ] && ! is_red "$it" &&
      ! { [ -n "$(harness_sandbox "$h")" ] && trainee_why "$it" "$h" >/dev/null; }; then
      why+=("$h: tier $tier is past the unattended ceiling")
    elif pwhy=$(source_held_why "$h" "$m" "$src"); then why+=("$h: $pwhy")
    else ROUTE_HARNESS=$h ROUTE_MODEL=$m; return 0
    fi
  done < <(jq -r --slurpfile c <(printf '%s\n' "$cands") --arg d "${ACCT_DIR:-}" --slurpfile map "$HARNESSES" '. as $r | ($map[0].harnesses // {}) as $hs
      | $c[0] | map(.rank = (if .harness == "claude" then ([$r.accounts[]? | select(.dir == $d) | .rank] | first)
          else ($hs[.harness].source // "") as $s | ([$r.sources[]? | select(.name == $s) | .rank] | first) end // 1e9))
      | sort_by(.fit, .rank)[] | "\(.harness) \(.model)"' <<<"$ACCT_ROWS" 2>/dev/null ||
    # No readable map: claude is the one harness a start could launch.
    jq -r '.[] | select(.harness == "claude") | "claude "' <<<"$cands")
  ROUTE_WHY=$(printf '%s; ' "${why[@]}"); ROUTE_WHY=${ROUTE_WHY%; }
  claude_only_cands "$cands" && return 2; return 1
}
