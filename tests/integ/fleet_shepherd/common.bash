# shellcheck shell=bash
# The setup and stubs tests/integ/fleet_shepherd/fleet_shepherd_*.bats all load, so CI shards can spread the files.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  agent_conf_seed
  sandbox_worlds
  SH="$REPO_ROOT/.local/bin/fleet-shepherd"
  export AGENTCTL_NAME=shepherd-test AGENTCTL_STATE_DIR="$HOME/.local/state/agentctl"
  export FLEET_STATE_FILE="$HOME/state.json" FLEET_SHEPHERD_DIR="$HOME/.agent/shepherd"
  # every run may start a pass; the debounce has its own test
  agent_conf_set shepherd FLEET_SHEPHERD_DEBOUNCE_MIN 0
  mkdir -p "$FLEET_SHEPHERD_DIR" "$HOME/.config/agentctl"
  # The shepherd runs agent-queue, claude-acct and agent-ask in its own process (src/kept.rs): this puts a stub of one in its place there too.
  export FLEET_TOOL_STUBS="$SANDBOX/bin"
  # the pass pane waits on the text claude's `ready` states in the harness map (launch_ready)
  echo '{"harnesses": {"claude": {"ready": {"signal": "pane-text", "text": {"bypassPermissions": "bypass permissions on"}}}}}' > "$HOME/.config/agentctl/harnesses.json"
  # The bench store the shepherd reads the findings from and writes a sweep's cancel to.
  export FLEET_BENCH_DIR="$HOME/.agent/bench"
  mkdir -p "$FLEET_BENCH_DIR"
  # The start of fleet-state.service (agent-core state refresh): it logs the start, runs $HOME/refresh.hook as the tick's
  # collect would see the fleet, and stamps the document generated the next second, as a tick started after the
  # caller's act (state refresh's since is the second after it); STUB_REFRESH_FAIL is a tick that wrote nothing.
  stub state-refresh 'echo start >> "$HOME/refresh.calls"; [ -z "${STUB_REFRESH_FAIL:-}" ] || exit 1
[ ! -x "$HOME/refresh.hook" ] || "$HOME/refresh.hook"
jq ".generated_epoch = (now | floor) + 1" "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.r" 2>/dev/null && mv "$FLEET_STATE_FILE.r" "$FLEET_STATE_FILE" || rm -f "$FLEET_STATE_FILE.r"'
  export FLEET_STATE_REFRESH="$SANDBOX/bin/state-refresh"
  stub fleet-assess 'if [ "${1:-}" = --blocked ]; then printf "%b" "${STUB_BLOCKED:-}"; elif [ "${1:-}" = --fleet ]; then printf "%b" "${STUB_FLEET:-}"; ! printf "%b" "${STUB_FLEET:-}" | grep -qE "^fleet: OVER|NOT (live|deployed)"; else echo "verdict: ${STUB_VERDICT:-CLEAR} load 0.5x"; fi'
  stub agent-hold 'case "$*" in *--expired*) printf "%s" "${STUB_EXPIRED:-}" ;; *) printf "%s" "${STUB_HOLDS:-}" ;; esac'
  # a pass's measured cost (pass_cost); unset is a session with none
  stub agent-usage '[ "$1 $3" = "session --json" ] || exit 2
if [ -n "${STUB_USAGE:-}" ]; then printf "%s" "$STUB_USAGE"; else printf "{\"session_id\":\"%s\",\"usage_source\":\"none\"}" "$2"; fi'
  stub agent-notify '[ -z "${STUB_NOTIFY_FAIL:-}" ] || exit 1; echo "$*" >> "$HOME/pages"'
  # hub-core's figures: Only you (STUB_ONLY_YOU) and the Sessions card's Working part (STUB_WORKING, else the state document's WORKING rows, as the fixture's card), each "unread" for one hub could not give
  stub hub-figure 'case "$*" in "--fresh needs_only_you") v="${STUB_ONLY_YOU:-0}" ;; "--fresh sessions_working") v="${STUB_WORKING:-$(jq "[.sessions[] | select(.bucket == \"WORKING\")] | length" "$FLEET_STATE_FILE")}" ;; *) exit 2 ;; esac; [ "$v" = unread ] && exit 1; echo "$v"'
  stub watch-companion-loop 'case "$1" in tripped) printf "%b" "${STUB_TRIPPED:-}" ;; quarantined) printf "%b" "${STUB_QUARANTINED:-}" ;; esac'
  stub fleet-triage '[ -n "${STUB_IMPROVE:-}" ] || exit 1; printf "%s\n" "$STUB_IMPROVE"'
  tmux_script 'echo "$*" >> "$HOME/tmux.calls"; [ -n "${STUB_TMUX_FAIL:-}" ] && [[ "$*" =~ $STUB_TMUX_FAIL ]] && exit 1
case "$*" in
  *new-window*) echo %9 ;;
  *" list-panes "*) printf "%b" "${STUB_PANES:-}" ;;
  *list-clients*) printf "%b" "${STUB_CLIENTS:-}" ;;
  *copy-mode*) touch "$HOME/.mode-left" ;;
  *session_attached*) echo "$([ -e "$HOME/.mode-left" ] && [ -z "${STUB_MODE_STICKY:-}" ] && echo 0 || echo "${STUB_IN_MODE:-0}") ${STUB_SHOWN:-0 0} ${STUB_FG:-claude}" ;;
  *pane_in_mode*) [ -e "$HOME/.mode-left" ] && [ -z "${STUB_MODE_STICKY:-}" ] && echo 0 || echo "${STUB_IN_MODE:-0}" ;;
  *) printf "%b" "${STUB_PANE:-}" ;;
esac'
  # The one typer: close_sample's keystrokes go through it (agent-core send, under the pane lock).
  # `list` is close_sample's fresh quiet read (still_quiet): no row by default, which keeps the verdict.
  stub agent-panel '[ "$1" = list ] && { printf "%s" "${STUB_PANEL_LIST:-}"; exit "${STUB_PANEL_LIST_RC:-0}"; }
echo "$*" >> "$HOME/panel.calls"; exit "${STUB_PANEL_RC:-0}"'
  stub systemd-run 'echo "$*" >> "$HOME/systemd-run.calls"'
  # The window close close_sample runs last: wind-down.sh close is tested in tests/unit/wind_down.bats.
  stub wind-down 'echo "$*" >> "$HOME/wind-down.calls"; [ -z "${STUB_WD_FAIL:-}" ]'
  export FLEET_WIND_DOWN="$SANDBOX/bin/wind-down"
  stub tmx 'echo "$*" >> "$HOME/tmx.calls"'
  stub tmux-world '[ -z "${STUB_NO_WORLD:-}" ] && [ "$*" = "session hub" ] && echo hub'
  stub claude-acct 'case "$1" in
  room) [ "${2:-}" != --json ] || { printf "%b" "${STUB_ACCTS:-null}"; exit 0; }
        [ -z "${STUB_NO_ROOM:-}" ] || { [ -n "${STUB_ROOM_QUIET:-}" ] || echo "claude-acct: no account has room; alt is the closest, 1 point over its weekly pace (15% used, 9% of its week gone, 5 points of slack), runs out Mon 10:40 at this rate" >&2; exit 1; }
        echo "claude-acct: room on alt (2% of its week, 9% gone)" >&2
        printf "%s\n" "${STUB_ROOM-$HOME/.claude-acct2}" ;;
  pick) echo "$HOME/.claude-best" ;;
  trust) echo "$*" >> "$HOME/trust.calls" ;;
esac'
  # `skill <name>` reads the conf's SKILL=; STUB_SKILL stands for it (unset: the conf names none)
  stub agentctl 'if [ "$1" = skill ]; then echo "${STUB_SKILL-fleet-lead}"; else echo "$*" >> "$HOME/agentctl.calls"; fi'
  # The shepherd reads Prometheus in process (agent_core::prom) over curl at CC_PROM_URL.
  export CC_PROM_URL=http://prom.test
  prom_stub <<'STUB'
prom_q() {
  [ -z "${STUB_PROM_FAIL:-}" ] || return 1
  printf '{"status":"success","data":{"result":%s}}' "${STUB_K3S:-[{\"metric\":{\"component\":\"nodes\"\},\"value\":[0,\"0\"]\}]}"
}
STUB
  # What a pass's launcher execs: it records its arguments and environment, not a model run.
  stub agentctl-run 'printf "%s\n" "$@" > "$HOME/run.args"; printf "%s" "${@: -1}" > "$HOME/last-prompt"
echo "holder=$FLEET_SHEPHERD_HOLDER account=${AGENTCTL_ACCOUNT:-}" >> "$HOME/run.env"'
}

stub() { printf '#!/usr/bin/env bash\n%s\n' "$2" > "$SANDBOX/bin/$1"; chmod +x "$SANDBOX/bin/$1"; }

# prom_stub: a curl that answers a Prometheus read with the prom_q function on stdin, called with the
# query curl was handed; prom_q's exit code is curl's.
prom_stub() {
  stub curl "$(cat)
q=''; for a; do case \$a in query=*) q=\${a#query=} ;; esac; done
prom_q \"\$q\""
}

# doc <sessions-json> [main-json]: with the vocab fleet-sessions writes, whose `finished` the shepherd reads
doc() {
  # bounded: a test fixture value
  jq -n --argjson s "$1" --argjson m "${2:-[]}" \
    '{schema:1, vocab:{buckets:["NEEDS","STALLED","DONE","LANDED","CHAT","WORKING","PARKED"], finished:["DONE","LANDED"],
      in_progress:["WORKING","NEEDS","STALLED"]}, sessions:$s, main:$m}' > "$FLEET_STATE_FILE"
}

row() { # target bucket nudged escalated [labels-json] [close verdict: default now for DONE, else keep]
  # bounded: a test fixture value
  jq -n --arg t "$1" --arg b "$2" --argjson n "$3" --argjson e "$4" --argjson l "${5:-[]}" --arg v "${6:-}" \
    '{target:$t, bucket:$b, nudged:$n, escalated:$e, labels:$l, session_id:$t, fact:"f-\($t)", reason:"r-\($t)",
      close:{verdict:(if $v != "" then $v elif $b == "DONE" then "now" else "keep" end), why:"w"}}'
}

# checked: `check` with the routing lines under each due line dropped, for tests of the due lines
checked() { "$SH" check | grep -v '^  -> '; return "${PIPESTATUS[0]}"; }

# The pass the last run started, and what its launcher hands claude.
pass_id() { cut -f1 "$FLEET_SHEPHERD_DIR/.pass"; }

prompt() { bash "$FLEET_SHEPHERD_DIR/.pass.sh" && cat "$HOME/last-prompt"; }

starts() { grep -cE 'new-window|respawn-pane' "$HOME/tmux.calls"; }

# live <id> <status> [tmux field]: claude's session file for the pass, on a live pid (this test's).
live() {
  mkdir -p "$HOME/.claude/sessions"
  # bounded: a test fixture value
  jq -n --argjson p "$$" --arg s "$1" --arg st "$2" --arg t "${3:-}" '{pid:$p, sessionId:$s, status:$st} + (if $t == "" then {} else {tmux:$t} end)' > "$HOME/.claude/sessions/$(cksum <<<"$1" | cut -d" " -f1).json"   # Claude names the file for its pid: one number per id
}

gone() { rm -f "$HOME/.claude/sessions"/*.json; }

# said <id> <human|assistant> <epoch> <text>: a transcript entry for the pass.
said() {
  mkdir -p "$HOME/.claude/projects/-home"
  jq -nc --arg o "$2" --arg at "$(date -u -d "@$3" +%FT%T.000Z)" --arg text "$4" '
    if $o == "assistant" then {type:"assistant", timestamp:$at, message:{content:[{type:"text", text:$text}]}}
    else {type:"user", turnOrigin:$o, timestamp:$at, message:{content:$text}} end' >> "$HOME/.claude/projects/-home/$1.jsonl"
}

# used <id> <tool>: the pass called a tool.
used() {
  mkdir -p "$HOME/.claude/projects/-home"
  printf '{"type":"assistant","message":{"content":[{"type":"tool_use","name":"%s"}]}}\n' "$2" >> "$HOME/.claude/projects/-home/$1.jsonl"
}

ago() { echo $(( $(date +%s) - $1 * 60 )); }

# chat <target> <nudged> <escalated> <idle_min> [age_min] [verdict]: a CHAT row, quiet for the lesser of the two, its close verdict keep unless named
# bounded: a test fixture value
chat() { row "$1" CHAT "$2" "$3" '[]' "${6:-keep}" | jq -c --argjson i "$4" --argjson a "${5:-5000}" '. + {idle_min:$i, age_min:$a}'; }

# crow <sid> <bucket> <verdict> [extra json]: a session row close_sample reads, in pane %<sid> of server lab
# bounded: a test fixture value
crow() { jq -c -n --arg s "$1" --arg b "$2" --arg v "$3" --argjson x "${4:-{\}}" \
  '{session_id:$s, target:"lab/\($s):1", pane:"%\($s)", bucket:$b, nudged:false, escalated:false, labels:[],
    own_asks:0, fact:"\($b) f-\($s)", reason:"r-\($s)", close:{verdict:$v, why:"w"}} + $x'; }

# An idle Claude prompt: the top rule carries the session name, the box holds the glyph and an NBSP.
IDLE=$'text above\n───────────── name ─\n\xe2\x9d\xaf\xc2\xa0\n─────────────\n  bypass permissions on (shift+tab to cycle)'

# typed: what close_sample typed, as agent-panel send's arguments (the one typer, with its pane lock)
typed() { cat "$HOME/panel.calls" 2>/dev/null; }

# prow <target> [dispatch]: a PARKED row, started for that queue row when one is given
prow() { jq -n --arg t "$1" --arg d "${2:-}" '{target:$t, bucket:"PARKED", nudged:false, escalated:false, labels:[], dispatch:(if $d == "" then null else $d end)}'; }

# phase <sid> <reason> <phase_min> <age_min> [done/total] [bucket] [activity] [runner] [work_min]: a state row
# (WORKING, work_min worked, default all of its age,
# activity the reason's first word, unless given) and its `fleet-bench eta --json` row
phase() {
  local d="${5:-1/4}"
  # bounded: a test fixture value
  jq -cn --arg s "$1" --arg r "$2" --arg b "${6:-WORKING}" --arg a "${7:-${2%% *}}" \
    --arg pr "${8:-}" --argjson w "${9:-$4}" \
    '{target:"t-\($s)", session_id:$s, bucket:$b, reason:$r, activity:$a, nudged:false,
    escalated:false, labels:[], next_phase:"P2 the thing", fact:"f", idle_min:0, active_min:$w,
    phases:[{state:"open", name:"P2 the held item"}], phase_runner:(if $pr == "" then null else $pr end)}' >> "$HOME/rows"
  # bounded: a test fixture value
  jq -cn --arg s "$1" --argjson m "$3" --argjson a "$4" --argjson d "${d%/*}" --argjson n "${d#*/}" \
    '{target:"t-\($s)", session_id:$s, phases_done:$d, phases_total:$n, finished:false, phase_min:$m,
      phase_since_epoch:(now - $a * 60 - 30 | floor), phase_active_base:0, basis:"b"}' >> "$HOME/eta"
}

# verdicts: put fleet-sessions' own overdue verdict on each session of the state doc, from its rows
# as they stand and $HOME/eta, as a --write does; the shepherd reads only the verdict.
verdicts() {
  jq -c '.sessions[]' "$FLEET_STATE_FILE" > "$HOME/vrows"
  "$REPO_ROOT/.local/bin/fleet-sessions" store overdue --now "$(date +%s)" --floor 60 -- "$HOME/vrows" "$HOME/eta" > "$HOME/od"
  jq --slurpfile od "$HOME/od" '.sessions |= map(.overdue = ($od[0][.session_id] // null))' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
}

phases_doc() { doc "$(jq -s . "$HOME/rows")"; verdicts; }

# idle <target> <pane> <idle_min> [escalated]: a row limit_due reads
idle_row() {
  # bounded: a test fixture value
  jq -n --arg t "$1" --arg p "$2" --argjson i "$3" --argjson e "${4:-false}" \
    '{target:$t, pane:$p, idle_min:$i, bucket:"WORKING", nudged:false, escalated:$e, labels:[]}'
}

# acct_row <target> <pane> <activity> <account> [labels-json]: a live session limit_due reads
acct_row() {
  # bounded: a test fixture value
  jq -n --arg t "$1" --arg p "$2" --arg a "$3" --arg c "$4" --argjson l "${5:-[]}" \
    '{target:$t, pane:$p, activity:$a, account:$c, idle_min:0, bucket:"WORKING", nudged:false, escalated:false, labels:$l}'
}

# claims: what the ledger logged, `<kind> <sid>[ <fact>]` a line (nudge, close, close-released)
claims() { jq -r '[.kind, .sid, .fact // empty] | join(" ")' "$FLEET_SHEPHERD_DIR/nudges.jsonl" 2>/dev/null || true; }

# unmark <sid>: forget the session's nudge and what was logged, as if no pass had nudged it
unmark() { rm -f "$FLEET_SHEPHERD_DIR/$1" "$FLEET_SHEPHERD_DIR/nudges.jsonl"; }

# accts <main capped> <main week> <main 5h> [noroom]: claude-acct room --json, main's verdict capped
# or not with those numbers beside it, alt with room and the pick (noroom: none either, no pick). limit_due reads the verdict,
# so a number that disagrees with it moves nothing.
accts() {
  # bounded: a test fixture value
  jq -cn --argjson c "$1" --argjson w "$2" --argjson f "$3" --argjson ok "$([ "${4:-}" = noroom ] && echo false || echo true)" \
    --arg alt "$HOME/.claude-acct2" '
    {pick: (if $ok then "alt" else null end), why: (if $ok then null else "no account has room" end),
     accounts: [{name: "main", dir: "", state: "ok", rank: 1, week_used: $w, five_hour: $f,
                 room: {ok: false, reason: (if $c then "capped" else "pace" end), capped: $c}},
                {name: "alt", dir: $alt, state: "ok", rank: 2, week_used: 20, five_hour: 5,
                 room: {ok: $ok, reason: (if $ok then "ok" else "pace" end), capped: false}}]}'
}

# sweep_setup <runner>...: the runner exporter's busy runners; each is "<event> <branch> <run id>
# [kind]", kind (the job's, ci_runner_job's) unity unless named. Every slot takes unity, light and
# heavy, so only ci_runner_job says what a slot runs. The stub Prometheus keeps a runner when the
# query's ci_runner_job kind matcher (if any) holds. gh answers a run's finished jobs with $STUB_JOBS
# (one conclusion a line) and records every call.
runner() { jq -cn --arg n "$1" --arg e "$2" --arg b "$3" --arg r "$4" --arg k "$5" '{kind: $k, metric: {name: $n, state: "running", event: $e, branch: $b, url: "https://github.com/o/r/actions/runs/\($r)/job/1"}}'; }

# paned <target> <bucket> <pane>: a session row whose fact does not name its target, so only the
# target differs between two renumberings of the same window
paned() { row "$1" "$2" false false | jq -c --arg p "$3" '.pane = $p | .fact = "stalled"'; }
