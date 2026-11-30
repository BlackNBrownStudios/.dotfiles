#!/usr/bin/env bats
# fleet-shepherd - the scheduled shepherd's gate. Every collaborator is a stub: the state
# document is written by the test, tmux records the pass it would start, the pass's launcher
# runs a stub agentctl-run that records its prompt instead of calling a model, and
# agent-notify records its page instead of reaching a phone.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/tool_text'
  load '../../helpers/sandbox'
  sandbox_init basic
  sandbox_worlds
  SH="$REPO_ROOT/.local/bin/fleet-shepherd"
  export AGENTCTL_NAME=shepherd-test AGENTCTL_STATE_DIR="$HOME/.local/state/agentctl"
  export FLEET_STATE_FILE="$HOME/state.json" FLEET_SHEPHERD_DIR="$HOME/.agent/shepherd"
  # every run may start a pass; the debounce has its own test
  export FLEET_SHEPHERD_DEBOUNCE_MIN=0
  mkdir -p "$FLEET_SHEPHERD_DIR" "$HOME/.config/agentctl"
  # the pass pane waits on the text claude's `ready` states in the harness map (launch_ready)
  echo '{"harnesses": {"claude": {"ready": {"signal": "pane-text", "text": {"bypassPermissions": "bypass permissions on"}}}}}' > "$HOME/.config/agentctl/harnesses.json"
  # `nudged` (fleet-shepherd say's ledger check) answers STUB_NUDGED: unset is a fact not yet nudged
  stub fleet-sessions 'echo "$*" >> "$HOME/sessions.calls"; [ "$1" != nudged ] || [ -n "${STUB_NUDGED:-}" ]'
  stub fleet-assess 'if [ "${1:-}" = --blocked ]; then printf "%b" "${STUB_BLOCKED:-}"; elif [ "${1:-}" = --fleet ]; then printf "%b" "${STUB_FLEET:-}"; ! printf "%b" "${STUB_FLEET:-}" | grep -qE "^fleet: OVER|NOT live"; else echo "verdict: ${STUB_VERDICT:-CLEAR} load 0.5x"; fi'
  stub agent-hold 'case "$*" in *--expired*) printf "%s" "${STUB_EXPIRED:-}" ;; *) printf "%s" "${STUB_HOLDS:-}" ;; esac'
  # a pass's measured cost (pass_cost); unset is a session with none
  stub agent-usage '[ "$1 $3" = "session --json" ] || exit 2
if [ -n "${STUB_USAGE:-}" ]; then printf "%s" "$STUB_USAGE"; else printf "{\"session_id\":\"%s\",\"usage_source\":\"none\"}" "$2"; fi'
  stub agent-notify '[ -z "${STUB_NOTIFY_FAIL:-}" ] || exit 1; echo "$*" >> "$HOME/pages"'
  # hub-core's figures: Only you (STUB_ONLY_YOU) and the Sessions card's Working part (STUB_WORKING, else the state document's WORKING rows, as the fixture's card), each "unread" for one hub could not give
  stub hub-figure 'case "$*" in "--fresh needs_only_you") v="${STUB_ONLY_YOU:-0}" ;; "--fresh sessions_working") v="${STUB_WORKING:-$(jq "[.sessions[] | select(.bucket == \"WORKING\")] | length" "$FLEET_STATE_FILE")}" ;; *) exit 2 ;; esac; [ "$v" = unread ] && exit 1; echo "$v"'
  stub watch-companion-loop 'case "$1" in tripped) printf "%b" "${STUB_TRIPPED:-}" ;; quarantined) printf "%b" "${STUB_QUARANTINED:-}" ;; esac'
  stub fleet-bench '[ -z "${STUB_BENCH_FAIL:-}" ] || exit 1; if [ "$1" = requests ]; then printf "## Your requests\n\n- ci-cleanup, 1 of 3\n"; else printf "%b" "${STUB_FINDINGS:-}"; fi'
  stub fleet-triage '[ -z "${STUB_BENCH_FAIL:-}" ] || exit 1; [ -n "${STUB_IMPROVE:-}" ] || exit 1; printf "%s\n" "$STUB_IMPROVE"'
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
  export PROM_LIB="$HOME/prom-stub.sh"
  cat > "$PROM_LIB" <<'STUB'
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
# The real fleet-sessions, by path: the one on PATH is a stub here.
fleet-sessions-real() { "$REPO_ROOT/.local/bin/fleet-sessions" "$@"; }

# doc <sessions-json> [main-json]: with the vocab fleet-sessions writes, whose `finished` the shepherd reads
doc() {
  jq -n --argjson s "$1" --argjson m "${2:-[]}" \
    '{schema:1, vocab:{buckets:["NEEDS","STALLED","DONE","LANDED","CHAT","WORKING","PARKED"], finished:["DONE","LANDED"],
      in_progress:["WORKING","NEEDS","STALLED"]}, sessions:$s, main:$m}' > "$FLEET_STATE_FILE"
}

row() { # target bucket nudged escalated [labels-json] [close verdict: default now for DONE, else keep]
  jq -n --arg t "$1" --arg b "$2" --argjson n "$3" --argjson e "$4" --argjson l "${5:-[]}" --arg v "${6:-}" \
    '{target:$t, bucket:$b, nudged:$n, escalated:$e, labels:$l, session_id:$t, fact:"f-\($t)", reason:"r-\($t)",
      close:{verdict:(if $v != "" then $v elif $b == "DONE" then "now" else "keep" end), why:"w"}}'
}

# checked: `check` with the routing lines under each due line dropped, for tests of the due lines
checked() { "$SH" check | grep -v '^  -> '; return "${PIPESTATUS[0]}"; }

outcome() { cat "$AGENTCTL_STATE_DIR/shepherd-test/last-outcome"; }

# The pass the last run started, and what its launcher hands claude.
pass_id() { cut -f1 "$FLEET_SHEPHERD_DIR/.pass"; }
prompt() { bash "$FLEET_SHEPHERD_DIR/.pass.sh" && cat "$HOME/last-prompt"; }
starts() { grep -cE 'new-window|respawn-pane' "$HOME/tmux.calls"; }
windows() { grep -c new-window "$HOME/tmux.calls"; }
# live <id> <status> [tmux field]: claude's session file for the pass, on a live pid (this test's).
live() {
  mkdir -p "$HOME/.claude/sessions"
  jq -n --argjson p "$$" --arg s "$1" --arg st "$2" --arg t "${3:-}" '{pid:$p, sessionId:$s, status:$st} + (if $t == "" then {} else {tmux:$t} end)' > "$HOME/.claude/sessions/$(cksum <<<"$1" | cut -d" " -f1).json"   # Claude names the file for its pid: one number per id
}
# idle_pass: the running pass was handed nothing (its due count 0), so replacing it scores NOOP.
idle_pass() {
  awk -F'\t' -v OFS='\t' '{ $3 = 0; print }' "$FLEET_SHEPHERD_DIR/.pass" > "$FLEET_SHEPHERD_DIR/.pass.n0" &&
    mv "$FLEET_SHEPHERD_DIR/.pass.n0" "$FLEET_SHEPHERD_DIR/.pass"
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
# aged <minutes> [file] [column]: that ledger's time (.pass start by default) is that long ago.
aged() {
  local f="$FLEET_SHEPHERD_DIR/${2:-.pass}"
  awk -F'\t' -v t="$(date +%s)" -v m="$1" -v c="${3:-2}" 'BEGIN { OFS = FS } { $c = int(t - m * 60); print }' "$f" > "$HOME/p" && mv "$HOME/p" "$f"
}
ago() { echo $(( $(date +%s) - $1 * 60 )); }

@test "due: the run ledger row of a rate limit waits for its wait_until, one line past it; a real red is due all along (ar-230)" {
  local main='{"repo":"run ledger","id":"main-run-ledger","reason":"CI run ledger unreadable: GitHub API rate limit hit, resets 13:47 (main CI of a, b, c waits on it)","escalated":false,"owners":[],"wait_until":'
  doc "[]" "[${main}$(( $(date +%s) + 600 ))},{\"repo\":\"r1\",\"reason\":\"r1 red: Tests\",\"escalated\":false}]"
  run "$SH" due
  assert_success
  assert_line 'nightly red: r1 (r1 red: Tests)'
  refute_output --partial 'run ledger'
  # past its reset and grace, the one row is due as an ownerless nightly red: one line, not one a repo
  doc "[]" "[${main}$(( $(date +%s) - 60 ))}]"
  run "$SH" due
  assert_success
  [ "$(grep -c '^nightly red: ' <<<"$output")" -eq 1 ]
  assert_line 'nightly red: run ledger (CI run ledger unreadable: GitHub API rate limit hit, resets 13:47 (main CI of a, b, c waits on it))'
}

@test "due lists unnudged DONE/LANDED/STALLED, unescalated NEEDS rows for the human, and nightly red; no other bucket escalates" {
  doc "[$(row a DONE false false), $(row b LANDED true false), $(row c NEEDS false false), $(row d WORKING false false), $(row e STALLED true true)]" \
      '[{"repo":"r1","reason":"ci red","escalated":false},{"repo":"r2","escalated":true},{"repo":"r3","reason":"ci red","escalated":false,"owners":["sid-8"]}]'
  run "$SH" due
  assert_success
  assert_line 'nightly red: r1 (ci red)'
  # a red with owners is theirs (their STALLED nudge, or the nightly item they run), not the human's (ar-2467)
  refute_output --partial 'nightly red: r3'
  # A close-now row is close_sample's: a pass gets no line for it.
  refute_output --partial ' a '
  refute_output --partial 'escalate LANDED'
  assert_line 'escalate NEEDS: c r-c; then: fleet-sessions escalate c "f-c"'
  refute_output --partial ' d '
  refute_output --partial ' e '
  refute_output --partial r2
}

@test "due gives a LANDED row no nudge: it closes on the quiet timer and fleet-dispatch files its phases; a STALLED one is nudged" {
  doc "[$(row a LANDED false false), $(row b STALLED false false)]"
  run "$SH" due
  assert_success
  assert_output "nudge STALLED: b f-b"
}

@test "due gives a pass no close line: a session holding its own open ask is left alone, a close-now one is close_sample's" {
  own="$(row a DONE false false '[]' after | jq -c '. + {own_asks: 1}')"
  doc "[$own, $(row b LANDED false false | jq -c '. + {own_asks: 2}'), $(row c STALLED false false | jq -c '. + {own_asks: 1}'), $(row d DONE false false),
        $(row e NEEDS false false '[]' now | jq -c '. + {own_asks: 1}'), $(row f STALLED false false '[]' now | jq -c '. + {own_asks: 1}')]"
  run "$SH" due
  assert_output ''
  refute_output --partial 'nudge'
  # One typed its close (close_sent, read as nudged) whose verdict held is close_sample's window close
  # (close_refused); its ask is the human's on the asks board, so the pass gets no line either (ar-2763).
  doc "[$(row e NEEDS true false '[]' now | jq -c '. + {own_asks: 1, close_sent: true, reason: "1 pending ask(s)"}')]"
  run "$SH" due
  assert_failure 1
  assert_output ''
}

@test "due escalates no NEEDS row on its own pending ask: the asks board holds it, the shepherd cannot clear it (ar-2763)" {
  doc "[$(row a NEEDS false false | jq -c '. + {own_asks: 1, activity: "idle", idle_min: 5, reason: "1 pending ask(s)"}'),
        $(row b NEEDS false false | jq -c '. + {own_asks: 2, activity: "busy", reason: "2 pending ask(s), carrying on"}'),
        $(row c NEEDS false false),
        $(row d NEEDS false false | jq -c '. + {own_asks: 1, activity: "waiting", reason: "waiting on a prompt or permission"}')]"
  run "$SH" due
  assert_success
  # c waits on a dialog or plan approval, which has no other home, so it still goes to the human; so does d,
  # in a dialog while it also holds an ask: the reason decides, not the ask count.
  assert_line 'escalate NEEDS: c r-c; then: fleet-sessions escalate c "f-c"'
  assert_line 'escalate NEEDS: d waiting on a prompt or permission; then: fleet-sessions escalate d "f-d"'
  assert_equal "$(grep -c . <<<"$output")" 2
  # Only ask rows due: nothing for a pass, so the check counts nothing and starts none.
  doc "[$(row a NEEDS false false | jq -c '. + {own_asks: 1, activity: "idle", idle_min: 5, reason: "1 pending ask(s)"}')]"
  run "$SH" due
  assert_failure 1
  assert_output ''
}

@test "due sends a DONE row no message, close-now or keep, and none escalates once its fact survived" {
  doc "[$(row a DONE false false '[]' keep), $(row b DONE false false '[]' now), $(row c DONE true false '[]' keep)]"
  run "$SH" due
  refute_output --partial 'nudge'
  # One nudged before (the same fact survived) is the close flow's and the takeover's, not a page.
  refute_output --partial 'escalate'
}

@test "due nudges a DONE or LANDED row the close flow keeps for work left here, and escalates it no further" {
  held='{"close":{"verdict":"keep","why":"work left here: its item s is running here","left":"its item s is running here"}}'
  only='{"close":{"verdict":"after","why":"close its item s","left":"its item s is still open with every phase done or queued"}}'
  doc "[$(crow 1 LANDED keep "$held"), $(crow 2 DONE after "$only"), $(crow 3 LANDED keep),
        $(crow 4 LANDED keep "$(jq -c '. + {own_asks: 1}' <<<"$held")"),
        $(crow 5 DONE keep "$(jq -c '. + {labels: ["manual"]}' <<<"$held")")]"
  run "$SH" due
  assert_success
  assert_line 'nudge LANDED: lab/1:1 [%1] LANDED f-1'
  assert_line 'nudge DONE: lab/2:1 [%2] DONE f-2'
  # Negative controls: no work left (the quiet timer's), its own ask waiting in its window, manual.
  refute_output --partial 'lab/3:1'
  refute_output --partial 'lab/4:1'
  refute_output --partial 'lab/5:1'
  # The same fact after its nudge pages no one: a LANDED or DONE row is closed by the quiet timer, and only NEEDS escalates.
  doc "[$(crow 1 LANDED keep "$(jq -c '. + {nudged: true}' <<<"$held")")]"
  run "$SH" due
  assert_output ''
}

@test "due holds a nudge line while the human typed into the session in the lease window or it was sent a nudge in the gap (ar-1576)" {
  export FLEET_SHEPHERD_LEASE_MIN=30 FLEET_SHEPHERD_NUDGE_GAP_MIN=60
  doc "[$(row a STALLED false false), $(row b STALLED false false), $(row c STALLED false false), $(row d STALLED false false)]"
  said a human "$(ago 10)" "still here"
  said a assistant "$(ago 5)" "ok"
  said b human "$(ago 90)" "long ago"
  jq -nc --arg at "$(date -d '20 minutes ago' -Iseconds)" '{at:$at, sid:"c", kind:"nudge", fact:"x"}' > "$FLEET_SHEPHERD_DIR/nudges.jsonl"
  jq -nc --arg at "$(date -d '3 hours ago' -Iseconds)" '{at:$at, sid:"d", kind:"nudge", fact:"x"}' >> "$FLEET_SHEPHERD_DIR/nudges.jsonl"
  run "$SH" due
  assert_success
  # the human's turn 10m ago (a) and a nudge 20m ago (c) hold their lines; an old turn (b) and an old nudge (d) do not
  refute_output --partial 'nudge STALLED: a '
  refute_output --partial 'nudge STALLED: c '
  assert_line 'nudge STALLED: b f-b'
  assert_line 'nudge STALLED: d f-d'
}

@test "due nudges a NEEDS row once its session sat idle FLEET_SHEPHERD_NEEDS_NUDGE_MIN on its own ask, and no dialog, busy or nudged one (bd-35)" {
  export FLEET_SHEPHERD_NEEDS_NUDGE_MIN=120 FLEET_SHEPHERD_LEASE_MIN=30 FLEET_SHEPHERD_NUDGE_GAP_MIN=60
  needs() { row "$1" NEEDS "$2" true | jq -c --argjson x "$3" '. + {own_asks: 1, activity: "idle", idle_min: 300} + $x'; }
  doc "[$(needs a false '{}'), $(needs b false '{"idle_min": 60}'), $(needs c false '{"activity": "busy"}'),
        $(needs d false '{"own_asks": 0}'), $(needs e true '{}'), $(needs f false '{"labels": ["manual"]}'),
        $(row g NEEDS false false | jq -c '. + {own_asks: 1, activity: "idle", idle_min: 300, reason: "1 pending ask(s)"}'), $(needs h false '{}'),
        $(needs i false '{}'), $(needs j false '{"reason": "1 pending ask(s), carrying on"}')]"
  said h human "$(ago 10)" "still here"
  jq -nc --arg at "$(date -d '20 minutes ago' -Iseconds)" '{at:$at, sid:"i", kind:"nudge", fact:"x"}' > "$FLEET_SHEPHERD_DIR/nudges.jsonl"
  run "$SH" due
  assert_success
  # a: idle 5h on its own ask. b: under the threshold; c: carrying on; d: a dialog, no ask of its own;
  # e: already nudged for this fact; f: the human's; g: never escalated, which an ask row
  # never is (ar-2763), so it is nudged the same; h: the human just typed; i: nudged 20m ago, inside the gap;
  # j: carrying on, which overdue_due owns.
  assert_line 'nudge NEEDS: a f-a'
  assert_line 'nudge NEEDS: g f-g'
  assert_equal "$(grep -c '^nudge NEEDS' <<<"$output")" 2
  refute_output --partial 'escalate NEEDS: g'
}

@test "due holds a held DONE or LANDED row's nudge for a hand-started session whose only human turn is its first, and frees it once the lease passes (ar-1576)" {
  export FLEET_SHEPHERD_LEASE_MIN=30
  held='{"close":{"verdict":"keep","why":"work left here: its item s is running here","left":"its item s is running here"}}'
  doc "[$(crow 1 LANDED keep "$held"), $(crow 2 DONE keep "$held")]"
  said 1 human "$(ago 5)" "my first prompt"
  said 2 human "$(ago 45)" "my first prompt"
  run "$SH" due
  assert_success
  refute_output --partial 'lab/1:1'
  assert_line 'nudge DONE: lab/2:1 [%2] DONE f-2'
}

@test "due lists an unescalated shared red with no owner item with the escalate call that answers it" {
  # no item could be filed (the add fails), so the red is the human's, as before ar-623
  stub agent-queue '[ "$1" = add ] && { echo "agent-queue: unknown project: x" >&2; exit 2; }; exit 0'
  jq -n '{schema: 1, sessions: [], main: [], shared: [
      {test: "T.A", id: "shared-T_A", reason: "T.A red on 3 branches in 2h: a, b, c", fact: "SHARED T.A @100", escalated: false},
      {test: "T.B", id: "shared-T_B", reason: "T.B red on 3 branches in 2h: a, b, c", fact: "SHARED T.B @100", escalated: true}]}' > "$FLEET_STATE_FILE"
  run "$SH" due
  assert_success
  assert_line 'shared red: T.A red on 3 branches in 2h: a, b, c; then: fleet-sessions escalate shared-T_A "SHARED T.A @100"'
  refute_output --partial T.B
  # the shepherd role answers it, keyed without the call, as every `; then:` line is
  "$SH" check >/dev/null
  run awk -F'\t' '$4 ~ /^shared red/ { print $2 "|" $1 }' "$FLEET_SHEPHERD_DIR/.due"
  assert_output 'shepherd|shared red: T.A red on 3 branches in 2h: a, b, c'
}

# shared_doc <owners-json> [nudged]: one shared red on three branches, test P.Tests.FooTests.Bar("x")
shared_doc() {
  jq -n --argjson o "$1" --argjson n "${2:-false}" '{schema: 1, sessions: [], main: [], shared: [
    {test: "P.Tests.FooTests.Bar(\"x\")", id: "shared-P_Tests", reason: "P.Tests.FooTests.Bar(\"x\") red on 3 branches in 2h: a, b, c",
     fact: "SHARED P.Tests.FooTests.Bar(\"x\") @100", nudged: $n, escalated: false, owners: $o}]}' > "$FLEET_STATE_FILE"
}

@test "check files one owner item per shared red episode, and the pass tells its sessions once instead of paging" {
  # ar-623: before, every branch's session gated again into a shared red alone and the human was paged
  stub agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) cat "$HOME/aq.items" 2>/dev/null || true ;;
  add) jq -nc --arg t "${*: -1}" "{slug: \"shared-red-footests\", priority: \"high\", task: \$t}" > "$HOME/aq.items"   # the item it files is live after
       echo "queued shared-red-footests -> /q/x.md" ;;
esac'
  shared_doc '["sid-1","sid-2"]'
  run checked
  assert_success
  assert_line 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by queue item shared-red-footests; tell sid-1,sid-2: do not gate again on it, merge main once shared-red-footests lands; then: fleet-sessions mark shared-P_Tests "SHARED P.Tests.FooTests.Bar("x") @100"'
  refute_output --partial 'shared red:'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  run grep '^add ' "$HOME/aq.calls"
  assert_output --partial '--project unity-core-playground'
  assert_output --partial '--slug shared-red-FooTests.Bar'
  assert_output --partial 'scripts/test/quarantine.txt'
  grep -q 'owned by queue item shared-red-footests' "$FLEET_SHEPHERD_DIR/log.md"
  # the same episode on the next check files nothing more
  "$SH" check >/dev/null
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  # once the pass marks it (nudged), nothing is due; nothing was paged at any point
  shared_doc '["sid-1","sid-2"]' true
  run "$SH" due
  refute_output --partial FooTests
  [ ! -s "$HOME/pages" ] || ! grep -q FooTests "$HOME/pages"
}

@test "a shared red a live item already names is owned by that item, and one with no sessions in it is not due" {
  stub agent-queue 'echo "$*" >> "$HOME/aq.calls"
[ "$1" = list ] && printf "%s\n" "{\"slug\":\"other\",\"task\":\"fix the BarTests class\"}" "{\"slug\":\"nightly-fix-foo-ucp-9\",\"task\":\"fix FooTests.Bar on the nightly\"}"
exit 0'
  shared_doc '["sid-1"]'
  run checked
  assert_line --partial 'is owned by queue item nightly-fix-foo-ucp-9; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # negative control: no live session in the failing worktrees, so there is no one to tell
  shared_doc '[]'
  run "$SH" due
  refute_output --partial FooTests
}

@test "an item that is no fix item and names only the test's class, or is low priority, is no owner, so check files one that is (ar-2448)" {
  # 2026-11-14: NetProtocolTests went to gate-spread-lumping, a low gate-spread item citing it as evidence
  stub agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) printf "%s\n" "{\"slug\":\"cls-only\",\"task\":\"fix FooTests on the nightly\"}" \
          "{\"slug\":\"gate-spread\",\"priority\":\"low\",\"task\":\"the watch lumps FooTests.Bar per-branch reds\"}" \
          "{\"slug\":\"longer\",\"task\":\"fix FooTests.BarBaz\"}" "{\"slug\":\"full-longer\",\"task\":\"P.Tests.FooTests.BarBaz red\"}" ;;
  add) echo "queued shared-red-footests -> /q/x.md" ;;
esac'
  shared_doc '["sid-1"]'
  run checked
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
}

# shared_round <active-json>: a fresh shared red episode checked against that queue, with no owner on record
shared_round() {
  : > "$FLEET_SHEPHERD_DIR/.shared"; : > "$HOME/aq.calls"
  STUB_ACTIVE="$1" run checked
}

@test "a nightly-fix item naming the class and method apart owns a shared red, so check files nothing new (ar-2523)" {
  # 2026-11-15: nightly-fix-skylinemoves-ucp-1467 named SkylineMovesPlayTests and TheDashFiresOnARoofAndInTheAir apart, and a duplicate was filed
  stub agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) printf "%s\n" "$STUB_ACTIVE" ;;
  add) echo "queued shared-red-footests -> /q/x.md" ;;
esac'
  shared_doc '["sid-1"]'
  shared_round '{"slug":"nightly-fix-foo-ucp-8","priority":"urgent","task":"fix(test): FooTests, 3 cases red; Bar red solo too"}'
  assert_line --partial 'is owned by queue item nightly-fix-foo-ucp-8; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # negative controls: a nightly-fix item naming the method under another class, and an item not nightly-fix naming both, own nothing
  shared_round '{"slug":"nightly-fix-baz-ucp-7","priority":"urgent","task":"fix(test): BazTests, Bar red solo"}'
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  shared_round '{"slug":"other","priority":"high","task":"FooTests, Bar red solo"}'
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
}

@test "a test quarantined on main is owned by the fix item filed for its row, else by the row, so check files nothing new (ar-2523)" {
  stub agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) printf "%s\n" "$STUB_ACTIVE" ;;
  add) echo "queued shared-red-footests -> /q/x.md" ;;
esac'
  export FLEET_SHEPHERD_QUARANTINE="$HOME/quarantine.json"
  # quarantine <test> <ends> [<lane error>]: main's quarantine as schedules-sync writes it, one entry under row ucp-9
  quarantine() { jq -n --arg t "$1" --arg e "$2" --arg err "${3:-}" '{repos: [{error: (if $err == "" then null else $err end),
    report: {tests: [{test: $t, ends: $e, row: "ucp-9"}]}}]}' > "$FLEET_SHEPHERD_QUARANTINE"; }
  shared_doc '["sid-1"]'
  quarantine 'P.Tests.FooTests.Bar("x")' 2999-01-01
  shared_round '{"slug":"fix-foo","type":"fix","priority":"high","task":"fix the foo yard","row":"unity-core-playground:ucp-9"}'
  assert_line --partial 'is owned by queue item fix-foo; tell sid-1'
  # an item for the row that is no fix item is no owner, so the row is, and sessions merge main at once
  shared_round '{"slug":"foo-epic","type":"feat","priority":"high","task":"the foo yard","row":"unity-core-playground:ucp-9"}'
  assert_line 'nudge SHARED: P.Tests.FooTests.Bar("x") is quarantined on main under board row ucp-9; tell sid-1: do not gate again on it, merge main to take the quarantine; then: fleet-sessions mark shared-P_Tests "SHARED P.Tests.FooTests.Bar("x") @100"'
  grep -q 'owned by board row ucp-9 (quarantined on main)' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # an entry with no parameters covers every case
  quarantine 'P.Tests.FooTests.Bar' 2999-01-01
  shared_round '{"slug":"other","task":"x"}'
  assert_line --partial 'is quarantined on main under board row ucp-9'
  # once its quarantine ends, the row is dropped and an owner is filed
  quarantine 'P.Tests.FooTests.Bar' 2000-01-01
  STUB_ACTIVE='{"slug":"other","task":"x"}' run checked
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  grep -q 'no longer owned by board row ucp-9' "$FLEET_SHEPHERD_DIR/log.md"
  # negative controls: another case quarantined, a lane whose read failed, and no quarantine file own nothing
  quarantine 'P.Tests.FooTests.Bar("y")' 2999-01-01
  shared_round '{"slug":"other","task":"x"}'
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  quarantine 'P.Tests.FooTests.Bar("x")' 2999-01-01 'quarantine.py report: ModuleNotFoundError'
  shared_round '{"slug":"other","task":"x"}'
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  rm "$FLEET_SHEPHERD_QUARANTINE"
  shared_round '{"slug":"other","task":"x"}'
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
}

@test "a board-only add leaves a board row that owns the shared red until dispatch starts it, then the item does (P1, #2419)" {
  # since #2419 only the board fills the queue: the shepherd's add exits 5 and prints its board row on stdout, and check logged "could not file an owner"
  stub agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) if [ -n "${STUB_ACTIVE:-}" ]; then printf "%s\n" "$STUB_ACTIVE"; else echo "{\"slug\":\"other\",\"task\":\"x\"}"; fi ;;
  add) echo "agent-queue: only the board fills the queue: an agent or a script files a board row and dispatch pulls it (QUEUE.md \"Admission\")" >&2
       echo "held shared-red-FooTests.Bar -> unity-core-playground:ucp-77"
       exit 5 ;;
esac'
  stub notes '[ "$*" = "board --json" ] || exit 2; cat "$HOME/board.json"'
  echo '{"rows":[{"project":"unity-core-playground","id":"ucp-77"}]}' > "$HOME/board.json"
  shared_doc '["sid-1"]'
  run checked
  assert_success
  assert_line 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by board row ucp-77 on unity-core-playground, which dispatch starts; tell sid-1: do not gate again on it, merge main once it lands; then: fleet-sessions mark shared-P_Tests "SHARED P.Tests.FooTests.Bar("x") @100"'
  refute_output --partial 'shared red:'
  refute grep -q 'could not file an owner' "$FLEET_SHEPHERD_DIR/log.md"
  # the open row keeps the episode: the next check files nothing more
  run checked
  assert_line --partial 'is owned by board row ucp-77 on unity-core-playground'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  # dispatch starts the row: the item made of it owns the episode
  STUB_ACTIVE='{"slug":"ucp-77","priority":"high","task":"fix(test): FooTests.Bar red on several branches at once","row":"unity-core-playground:ucp-77"}' run checked
  assert_line --partial 'is owned by queue item ucp-77; tell sid-1'
  grep -q 'owned by queue item ucp-77, started from board row ucp-77 on unity-core-playground' "$FLEET_SHEPHERD_DIR/log.md"
  # negative control: a row that closed with no item is no owner, so one is filed again
  printf '%s\t%s\n' 'SHARED P.Tests.FooTests.Bar("x") @100' board:unity-core-playground:ucp-77 > "$FLEET_SHEPHERD_DIR/.shared"
  echo '{"rows":[]}' > "$HOME/board.json"
  run checked
  grep -q 'no longer owned by board row ucp-77 on unity-core-playground' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 2
}

# class_doc <test>...: one shared red on three branches per test, each with sid-1 in it
class_doc() {
  printf '%s\n' "$@" | jq -Rn '{schema: 1, sessions: [], main: [], shared: [inputs | {test: ., id: ("shared-" + .),
    reason: (. + " red on 3 branches in 2h: a, b, c"), fact: ("SHARED " + . + " @100"), nudged: false, escalated: false, owners: ["sid-1"]}]}' > "$FLEET_STATE_FILE"
}
# class_stubs: a queue whose add is board-only (each add files the next board row, ucp-71, ucp-72, ...) and a
# notes that serves that board and records its row edits
class_stubs() {
  stub agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) if [ -n "${STUB_ACTIVE:-}" ]; then printf "%s\n" "$STUB_ACTIVE"; else echo "{\"slug\":\"other\",\"task\":\"x\"}"; fi ;;
  add) t=""; while [ $# -gt 0 ]; do [ "$1" = --title ] && t="$2"; shift; done
       n=$(( $(grep -c "^add " "$HOME/aq.calls") + 70 ))
       jq --arg id "ucp-$n" --arg t "$t" ".rows += [{project: \"unity-core-playground\", id: \$id, profile: \"bnb\", lane: \"agent\", type: \"fix\", priority: \"high\", text: \$t}]" \
         "$HOME/board.json" > "$HOME/board.tmp" && mv "$HOME/board.tmp" "$HOME/board.json"
       echo "held shared-red -> unity-core-playground:ucp-$n"; exit 5 ;;
esac'
  stub notes 'case "$*" in "board --json") cat "$HOME/board.json" ;; *" edit "*) printf "%s\n" "$*" >> "$HOME/notes.calls" ;; *) exit 2 ;; esac'
  echo '{"rows":[]}' > "$HOME/board.json"
}

@test "two methods of one class red on several branches file one owner, and the second's evidence is appended to it (ar-5285)" {
  # 2026-11-24: DodgeballCourtPlayTests got one item per red method in the same minute (ucp-3390, ucp-3391)
  class_stubs
  class_doc 'P.Tests.FooTests.Bar("x")' 'P.Tests.FooTests.Qux'
  run checked
  assert_success
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by board row ucp-71 on unity-core-playground'
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Qux is owned by board row ucp-71 on unity-core-playground'
  refute_output --partial 'shared red:'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  run cat "$HOME/notes.calls"
  assert_output --partial '--profile bnb ptask unity-core-playground --agent edit ucp-71 --detail Also red on several branches at once'
  assert_output --partial 'P.Tests.FooTests.Qux red on 3 branches in 2h: a, b, c'
  grep -q 'appended to board row ucp-71 on unity-core-playground, which owns a red in FooTests' "$FLEET_SHEPHERD_DIR/log.md"
  # the next check keeps both episodes on that row: nothing filed, nothing appended twice
  run checked
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Qux is owned by board row ucp-71'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  run grep -c ' edit ' "$HOME/notes.calls"
  assert_output 1
  # dispatch starts the row: the item made of it, naming only Bar, keeps Qux's episode too
  STUB_ACTIVE='{"slug":"ucp-71","type":"fix","state":"running","priority":"high","title":"fix(test): FooTests.Bar red on several branches at once","row":"unity-core-playground:ucp-71"}' run checked
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Qux is owned by queue item ucp-71'
  refute grep -q 'Qux is no longer owned' "$FLEET_SHEPHERD_DIR/log.md"
  # negative control: a method of another class gets its own owner
  class_doc 'P.Tests.FooTests.Bar("x")' 'P.Tests.FooTests.Qux' 'P.Tests.BazTests.Bar'
  STUB_ACTIVE='{"slug":"ucp-71","type":"fix","state":"running","priority":"high","title":"fix(test): FooTests.Bar red on several branches at once","row":"unity-core-playground:ucp-71"}' run checked
  assert_line --partial 'nudge SHARED: P.Tests.BazTests.Bar is owned by board row ucp-72 on unity-core-playground'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 2
}

@test "a live fix item or open fix row whose title names the test's class owns a shared red, and gets its evidence (ar-5285)" {
  # 2026-11-23: ShapeCityTiersPlayTests got a shared-red item (ucp-3180) beside its class's running fix item (ucp-3170)
  class_stubs
  echo '{"rows":[{"project":"unity-core-playground","id":"ucp-5","profile":"bnb","lane":"agent","type":"fix","priority":"high","text":"fix(tests): FooTests tier gate fails on main"}]}' > "$HOME/board.json"
  class_doc 'P.Tests.FooTests.Bar("x")'
  # class_round <active-json>: the red checked fresh against that queue
  class_round() { : > "$FLEET_SHEPHERD_DIR/.shared"; : > "$HOME/aq.calls"; : > "$HOME/notes.calls"; STUB_ACTIVE="$1" run checked; }
  # a queued item is retasked: its brief and its row get the evidence
  class_round '{"slug":"fix-foo","type":"fix","state":"queued","priority":"high","title":"fix(tests): FooTests tier gate fails on main","task":"the gate brief","row":"unity-core-playground:ucp-5"}'
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by queue item fix-foo'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  run grep -A2 '^retask fix-foo the gate brief' "$HOME/aq.calls"
  assert_output --partial 'Also red on several branches at once'
  assert_output --partial 'P.Tests.FooTests.Bar("x") red on 3 branches in 2h: a, b, c'
  # a started item already has its brief: the evidence goes on its row
  class_round '{"slug":"fix-foo","type":"fix","state":"running","priority":"high","title":"fix(tests): FooTests tier gate fails on main","task":"the gate brief","row":"unity-core-playground:ucp-5"}'
  assert_line --partial 'is owned by queue item fix-foo'
  refute grep -q '^retask' "$HOME/aq.calls"
  run cat "$HOME/notes.calls"
  assert_output --partial '--agent edit ucp-5 --detail Also red on several branches at once'
  # an open fix row no live item works owns it as a row
  class_round '{"slug":"other","task":"x"}'
  assert_line --partial 'is owned by board row ucp-5 on unity-core-playground'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # negative controls: a human-lane fix row (shared_fold edits the agent lane), a low fix item, a fix item
  # citing the class only in its brief, an item that is no fix, and one naming a longer class own nothing,
  # so one owner is filed
  echo '{"rows":[{"project":"unity-core-playground","id":"ucp-6","profile":"bnb","lane":"human","type":"fix","priority":"high","text":"fix(tests): FooTests tier gate"}]}' > "$HOME/board.json"
  class_round "$(printf '%s\n' '{"slug":"low","type":"fix","state":"queued","priority":"low","title":"fix(tests): FooTests flake"}' \
    '{"slug":"brief","type":"fix","state":"queued","priority":"high","title":"fix(ci): PR 9 is red","task":"see FooTests"}' \
    '{"slug":"check","type":"check","state":"queued","priority":"high","title":"check(tests): FooTests runs slow"}' \
    '{"slug":"longer","type":"fix","state":"queued","priority":"high","title":"fix(tests): FooTestsMore red"}')"
  assert_line --partial 'is owned by board row ucp-71 on unity-core-playground'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  refute grep -q '^retask' "$HOME/aq.calls"
}

@test "a red folded into the item that owns its sibling method outright stays there, appended once (ar-5285)" {
  # the item names FooTests.Bar in its brief, not the class in its title: the keep loop must take the
  # sibling route the fold took, or it drops Qux each sample and appends it again
  class_stubs
  echo '{"rows":[{"project":"unity-core-playground","id":"ucp-8","profile":"bnb","lane":"agent","type":"fix","priority":"high","text":"fix(gameplay): court flake"}]}' > "$HOME/board.json"
  export STUB_ACTIVE='{"slug":"court","type":"fix","state":"running","priority":"high","title":"fix(gameplay): court flake","task":"red on FooTests.Bar","row":"unity-core-playground:ucp-8"}'
  class_doc 'P.Tests.FooTests.Bar("x")' 'P.Tests.FooTests.Qux'
  run checked
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by queue item court'
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Qux is owned by queue item court'
  run checked
  run checked
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Qux is owned by queue item court'
  refute grep -q 'Qux is no longer owned' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -c ' edit ucp-8 ' "$HOME/notes.calls"
  assert_output 1
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # negative control: once the item stops naming Bar, it owns neither, and one owner is filed for the class
  STUB_ACTIVE='{"slug":"court","type":"fix","state":"running","priority":"high","title":"fix(gameplay): court flake","task":"x","row":"unity-core-playground:ucp-8"}' run checked
  grep -q 'Qux is no longer owned by queue item court' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
}

@test "an owner item that landed, or no longer names the test, is dropped and the episode gets a live owner (ar-2448)" {
  # 2026-11-14: NoFlakePatternCountIsAboveItsBaseline stayed owned by fix-red-trains-2627 after it landed
  stub agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) [ -z "${STUB_ACTIVE:-}" ] || printf "%s\n" "$STUB_ACTIVE" ;;
  add) echo "queued shared-red-footests -> /q/x.md" ;;
esac'
  printf '%s\t%s\n' 'SHARED P.Tests.FooTests.Bar("x") @100' fix-red-trains 'SHARED Gone.Test @50' old-item > "$FLEET_SHEPHERD_DIR/.shared"
  shared_doc '["sid-1"]'
  # while it is live and names the test, it keeps the episode and nothing is filed
  STUB_ACTIVE='{"slug":"fix-red-trains","priority":"urgent","task":"red on FooTests.Bar"}' run checked
  assert_line --partial 'is owned by queue item fix-red-trains; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # an episode no longer on the document is pruned with it
  run grep -c 'Gone.Test' "$FLEET_SHEPHERD_DIR/.shared"
  assert_output 0
  # it landed: no longer active, so the line names the item check files instead
  STUB_ACTIVE='{"slug":"unrelated","task":"x"}' run checked
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  refute_output --partial fix-red-trains
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  grep -q 'no longer owned by queue item fix-red-trains' "$FLEET_SHEPHERD_DIR/log.md"
  run cat "$FLEET_SHEPHERD_DIR/.shared"
  assert_output "$(printf '%s\t%s' 'SHARED P.Tests.FooTests.Bar("x") @100' shared-red-footests)"
  # negative controls: a queue that cannot be read, or reads empty, keeps every owner as it is and files nothing
  stub agent-queue 'echo "$*" >> "$HOME/aq.calls"'
  "$SH" check >/dev/null || true
  stub agent-queue 'echo "$*" >> "$HOME/aq.calls"; exit 1'
  "$SH" check >/dev/null || true
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  run cat "$FLEET_SHEPHERD_DIR/.shared"
  assert_output "$(printf '%s\t%s' 'SHARED P.Tests.FooTests.Bar("x") @100' shared-red-footests)"
}

@test "an add whose slug is taken by an item that does not own the test files no owner, so the red escalates (ar-2448)" {
  # slugs are cut to 40 characters, so two long test names can share one; a low item is no owner either
  stub agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) echo "{\"slug\":\"shared-red-footests-bar\",\"priority\":\"low\",\"task\":\"P.Tests.FooTests.Bar red\"}" ;;
  add) echo "agent-queue: already in the queue: shared-red-footests-bar" >&2; exit 1 ;;
esac'
  shared_doc '["sid-1"]'
  run checked
  assert_line --partial 'shared red: P.Tests.FooTests.Bar("x") red on 3 branches'
  refute_output --partial 'is owned by'
  [ ! -s "$FLEET_SHEPHERD_DIR/.shared" ]
}

@test "a manual or stay row is never due, and an all-quiet document exits 1" {
  doc "[$(row a STALLED false false '["manual"]'), $(row c STALLED false false '["stay"]'), $(row b WORKING false false)]"
  run "$SH" due
  assert_failure
  assert_output ''
  # A row in manual permission mode is the human's as the label is (kept.jq).
  doc "[$(row d STALLED false false | jq -c '. + {in_manual_mode: true}')]"
  run "$SH" due
  assert_failure
  assert_output ''
  # Negative control: out of the mode, the same row is due.
  doc "[$(row d STALLED false false | jq -c '. + {in_manual_mode: false}')]"
  run "$SH" due
  assert_success
}

@test "a hold on a CLEAR machine and a HOLD machine with no hold are pace decisions" {
  doc "[]"
  STUB_HOLDS=$'unity\t2026\tme\twhy' run "$SH" due
  assert_line 'pace: hold unity while the machine reads CLEAR'
  STUB_VERDICT=HOLD run "$SH" due
  assert_line 'pace: machine reads HOLD with no hold set'
  STUB_VERDICT=HOLD STUB_HOLDS=$'unity\tx' run "$SH" due
  assert_failure
}

@test "a hold past its until is a pace line whatever the verdict, and only then (ar-6059)" {
  doc "[]"
  STUB_VERDICT=HOLD STUB_HOLDS=$'unity\tx' STUB_EXPIRED=$'critical\t2026\thuman\tlockdown' run "$SH" due
  assert_line 'pace: ended hold critical (past its until); then: agent-hold release each'
  STUB_VERDICT=HOLD STUB_HOLDS=$'unity\tx' run "$SH" due
  refute_output --partial 'ended hold'
}

@test "a host over its busy mark, or an agent host with a unit outside its CPU cap, is a pace line; a fine fleet is none" {
  doc "[]"
  STUB_FLEET='fleet: no host over 90% busy (2 hosts; busiest ws 54%)\ncap: ws 2-15 live on 3 of 3 units\n' run "$SH" due
  assert_failure
  assert_output ''
  STUB_FLEET='fleet: OVER 90% busy: ws, lap (ws 96%, lap 91%; of 2 hosts)\ncap: lap NOT live: 1 of 4 units outside 1-7 (tmux-spawn-b.scope on 0-15)\ncap: ws 2-15 live on 3 of 3 units\n' run "$SH" due
  assert_line 'pace: fleet: OVER 90% busy: ws, lap'
  assert_line 'pace: cap: lap NOT live'
  refute_line --partial 'cap: ws'
}

@test "a resource hold or a desktop claim on a CLEAR machine is no pace decision; a load hold beside them is (ar-2605)" {
  doc "[]"
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  stub agent-hold "exec \"$REPO_ROOT/.local/bin/agent-hold\" \"\$@\""
  agent-hold set deskslim-1-ram --by d --kind resource "bad RAM; release after memtest" >/dev/null
  agent-hold claim mac-desktop --by e "store form" >/dev/null
  run "$SH" due
  assert_failure
  refute_output --partial 'pace: hold'
  # a HOLD machine still needs a load hold, whatever resource holds stand
  STUB_VERDICT=HOLD run "$SH" due
  assert_line 'pace: machine reads HOLD with no hold set'
  agent-hold set unity --by c "96 C" >/dev/null
  run "$SH" due
  assert_line 'pace: hold unity while the machine reads CLEAR'
}

# chat <target> <nudged> <escalated> <idle_min> [age_min] [verdict]: a CHAT row, quiet for the lesser of the two, its close verdict keep unless named
chat() { row "$1" CHAT "$2" "$3" '[]' "${6:-keep}" | jq -c --argjson i "$4" --argjson a "${5:-5000}" '. + {idle_min:$i, age_min:$a}'; }

@test "a CHAT row gets no pass line, close-now (close_sample types it) or not, and one that stayed after its close is not escalated either" {
  doc "[$(chat a false false 60), $(chat b false false 1440 5000 now), $(chat c false false 2000 30 after)]"
  run "$SH" due
  assert_failure
  assert_output ''
  doc "[$(chat b true false 1500)]"
  run "$SH" due
  assert_failure
  assert_output ''
  doc "[$(chat b true true 3000)]"
  run "$SH" due
  assert_failure
  assert_output ''
}

# crow <sid> <bucket> <verdict> [extra json]: a session row close_sample reads, in pane %<sid> of server lab
crow() { jq -c -n --arg s "$1" --arg b "$2" --arg v "$3" --argjson x "${4:-{\}}" \
  '{session_id:$s, target:"lab/\($s):1", pane:"%\($s)", bucket:$b, nudged:false, escalated:false, labels:[],
    own_asks:0, fact:"\($b) f-\($s)", reason:"r-\($s)", close:{verdict:$v, why:"w"}} + $x'; }
# An idle Claude prompt: the top rule carries the session name, the box holds the glyph and an NBSP.
IDLE=$'text above\n───────────── name ─\n\xe2\x9d\xaf\xc2\xa0\n─────────────\n  bypass permissions on (shift+tab to cycle)'
# typed: what close_sample typed, as agent-panel send's arguments (the one typer, with its pane lock)
typed() { cat "$HOME/panel.calls" 2>/dev/null; }
# worker_ssh: a fleet_host_run stand-in that logs the host and runs the command here; a call matching
# STUB_SSH_FAIL exits 255 as ssh does.
worker_ssh() {
  printf '%s\n' 'fleet_hosts() { :; }' 'fleet_host_run() { local h="$1"; shift; echo "$h $*" >> "$HOME/ssh.calls"' \
    '  [ -n "${STUB_SSH_FAIL:-}" ] && [[ "$*" =~ $STUB_SSH_FAIL ]] && return 255; "$@"; }' > "$SANDBOX/fleet-hosts.sh"
  export FLEET_HOSTS_LIB="$SANDBOX/fleet-hosts.sh"
}
# wrow <sid> <bucket> [extra-json]: a row on worker razer-laptop's lab server
wrow() { crow "$1" "$2" keep "$(jq -c -n --arg s "$1" --argjson x "${3:-{\}}" \
  '{target:"razer-laptop@lab/dotfiles-agent-\($s):1", host:"razer-laptop"} + $x')"; }

@test "check types /wind-down auto into a DONE or CLOSE session on a close-now verdict, /wind-down quiet into a CHAT one, then refreshes the document" {
  doc "[$(crow 1 DONE now), $(crow 2 CHAT now), $(crow 3 NEEDS now '{"own_asks":1}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  # Typed, it writes the document again, so cmd_due reads those rows as close_sent.
  [ "$(grep -c -- '--write' "$HOME/sessions.calls")" = 2 ]
  run typed
  assert_line 'send --wait 0 --pane lab/%1 /wind-down auto'
  assert_line 'send --wait 0 --pane lab/%2 /wind-down quiet'
  assert_line 'send --wait 0 --pane lab/%3 /wind-down auto'
  [ "$(typed | wc -l)" = 3 ]
  # No keys of its own: agent-panel send presses the Enter once the paste is drawn.
  run grep -c 'send-keys' "$HOME/tmux.calls"
  assert_output 0
  # Each is claimed through the one-per-session close claim first, never the fact ledger.
  grep -qx 'mark --close 1' "$HOME/sessions.calls"
  grep -qx 'mark --close 3' "$HOME/sessions.calls"
  ! grep -q '^mark [^-]' "$HOME/sessions.calls"
  grep -q 'close: lab/1:1 DONE: typed /wind-down auto (DONE f-1)' "$FLEET_SHEPHERD_DIR/log.md"
  grep -q 'close: lab/3:1 CLOSE: typed /wind-down auto' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "a close whose pane another send holds (agent-panel send exit 75) types no keys of its own and gives its claim back" {
  doc "[$(crow 1 DONE now)]"
  STUB_PANEL_RC=75 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed
  assert_output 'send --wait 0 --pane lab/%1 /wind-down auto'
  grep -q 'close: lab/1:1 DONE: another send held its pane; the next check types it' "$FLEET_SHEPHERD_DIR/log.md"
  # The claim goes back through fleet-sessions (a stub here), which logs the release (ar-461).
  grep -qx 'mark --release 1' "$HOME/sessions.calls"
  ! grep -q 'typed /wind-down' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -c 'send-keys' "$HOME/tmux.calls"
  assert_output 0
  # An Enter the pane did not take (exit 3) leaves the text in its box: logged as such.
  doc "[$(crow 2 DONE now)]"
  STUB_PANEL_RC=3 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  grep -q 'close: lab/2:1 DONE: typed /wind-down auto, but its Enter was not taken; the window close, 60m on if it is still due, carries it' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "close_sample reads the quiet again before it acts: a prompt since the pass read it keeps the session (2026-11-30)" {
  # hub/dotfiles:1 was closed within two minutes of the human typing: the pass read its idle first.
  fresh() { printf '{"pane":"lab/%%%s","idle_since":%s}' "$1" "$(( $(date +%s) - $2 ))"; }
  : > "$HOME/wind-down.calls"; doc "[$(crow 1 DONE now)]"
  STUB_PANEL_LIST="$(fresh 1 120)" STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(typed)" ]
  ! grep -q '^mark ' "$HOME/sessions.calls"
  grep -q 'close: lab/1:1: active since this pass read it' "$FLEET_SHEPHERD_DIR/log.md"
  # Its window close (a prompt that takes no keys) is held the same way.
  doc "[$(crow 2 DONE now)]"
  STUB_PANEL_LIST="$(fresh 2 120)" STUB_PANE='a dialog: 1. Yes  2. No' "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  # A failed list with no row for the pane is no news of activity: the verdict stands, typed as before.
  doc "[$(crow 3 DONE now)]"
  STUB_PANEL_LIST_RC=3 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed; assert_output 'send --wait 0 --pane lab/%3 /wind-down auto'
  : > "$HOME/panel.calls"
  # Negative control: quiet past the timer on the fresh read, it is typed its close as before.
  doc "[$(crow 4 DONE now)]"
  STUB_PANEL_LIST="$(fresh 4 7200)" STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed; assert_output 'send --wait 0 --pane lab/%4 /wind-down auto'
}

@test "a close-now row whose prompt takes no keys (a draft, copy mode, a dialog) has its window closed, typed nothing, handing a pass no line" {
  draft="${IDLE/$'\xc2\xa0'/$'\xc2\xa0'half a thought}"
  for screen in "$draft" 'a dialog: 1. Yes  2. No'; do
    : > "$HOME/wind-down.calls"; doc "[$(crow 1 DONE now)]"
    STUB_PANE="$screen" run checked
    refute_output --partial 'lab/1:1'
    run closes; assert_output 'close --server lab --pane %1 --sid 1'
  done
  : > "$HOME/wind-down.calls"
  STUB_IN_MODE=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes; assert_output 'close --server lab --pane %1 --sid 1'
  grep -q 'close: lab/1:1: closed its window, its prompt not idle (a draft, a dialog, tmux mode or an unreadable screen), kept in its saved scrollback (DONE f-1)' "$FLEET_SHEPHERD_DIR/log.md"
  [ -z "$(typed)" ]
  ! grep -q '^mark ' "$HOME/sessions.calls"
  # Held: a window a client shows, another program in front (an editor's unsaved buffer), a running
  # turn in the footer. Typed nothing either.
  : > "$HOME/wind-down.calls"
  STUB_SHOWN="1 1" STUB_PANE="$draft" "$SH" check >/dev/null || true
  STUB_FG=nvim STUB_PANE="$draft" "$SH" check >/dev/null || true
  STUB_PANE="${IDLE/cycle)/cycle) · esc to interrupt}" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  [ -z "$(typed)" ]
  # The words quoted above the box, not its footer, are no running turn: typed as any idle prompt.
  STUB_PANE="${IDLE/text above/the closer skips esc to interrupt}" "$SH" check >/dev/null || true
  run typed; assert_output 'send --wait 0 --pane lab/%1 /wind-down auto'
}

@test "a fleet worker's close-now row is read and typed over ssh, and a worker that does not answer gives its claim back (ar-3924)" {
  worker_ssh
  doc "[$(crow 7 DONE now '{"target":"razer@lab/7:1","host":"razer"}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed
  assert_output 'send --wait 0 --pane lab/%7 /wind-down auto'
  grep -qx 'razer agent-panel send --wait 0 --pane lab/%7 /wind-down auto' "$HOME/ssh.calls"
  grep -q '^razer tmux -L lab capture-pane' "$HOME/ssh.calls"
  grep -q 'close: razer@lab/7:1 DONE: typed /wind-down auto' "$FLEET_SHEPHERD_DIR/log.md"
  # ssh failing (255): nothing typed, the claim is given back for the next check.
  : > "$HOME/panel.calls"
  doc "[$(crow 8 DONE now '{"target":"razer@lab/8:1","host":"razer"}')]"
  STUB_SSH_FAIL='agent-panel send' STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(typed)" ]
  grep -qx 'mark --release 8' "$HOME/sessions.calls"
  grep -q 'close: razer@lab/8:1 DONE: its machine did not answer over ssh; the next check types it' "$FLEET_SHEPHERD_DIR/log.md"
  # A local row never goes through ssh.
  : > "$HOME/ssh.calls"; doc "[$(crow 9 DONE now)]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ ! -s "$HOME/ssh.calls" ]
}

@test "a fleet worker's window is closed by its own wind-down.sh over ssh, and an ssh failure retries instead of failing the close (ar-3924)" {
  worker_ssh
  # The worker's stowed wind-down.sh, at its path under the worker's HOME (this HOME here).
  mkdir -p "$HOME/.local/src/tmux"
  printf '#!/usr/bin/env bash\necho "worker $*" >> "$HOME/wind-down.calls"\n' > "$HOME/.local/src/tmux/wind-down.sh"
  chmod +x "$HOME/.local/src/tmux/wind-down.sh"
  nudged_ago 3 7
  doc "[$(crow 7 DONE now '{"target":"razer@lab/7:1","host":"razer","nudged":true,"close_sent":true,"idle_min":2000}')]"
  STUB_SSH_FAIL=wind-down STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'close: razer@lab/7:1: its machine did not answer over ssh; the next check closes its window' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -qx 7 "$FLEET_SHEPHERD_DIR/.close-failed"; assert_failure
  # ssh back: the next check closes it with the worker's script, not this machine's.
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes
  assert_output 'worker close --server lab --pane %7 --sid 7'
}

@test "a fleet worker's nudge line ends in the say call that delivers it; this machine's keeps no tail (ar-3987)" {
  doc "[$(wrow 12 STALLED), $(crow 13 STALLED keep),
        $(wrow 14 NEEDS '{"own_asks":1,"activity":"idle","idle_min":300,"escalated":true}')]"
  run "$SH" due
  assert_success
  assert_line 'nudge STALLED: razer-laptop@lab/dotfiles-agent-12:1 [%12] STALLED f-12; then: fleet-shepherd say razer-laptop@lab/%12 "<the nudge>"'
  assert_line 'nudge STALLED: lab/13:1 [%13] STALLED f-13'
  assert_line 'nudge NEEDS: razer-laptop@lab/dotfiles-agent-14:1 [%14] NEEDS f-14; then: fleet-shepherd say razer-laptop@lab/%14 "<the nudge>"'
  # The tail is no part of the line's key, so a skip copied with it holds the line.
  "$SH" check >/dev/null || true
  run "$SH" skip 'nudge STALLED: razer-laptop@lab/dotfiles-agent-12:1 [%12] STALLED f-12; then: fleet-shepherd say razer-laptop@lab/%12 "<the nudge>"' 'w'
  assert_success
}

@test "say types the nudge into a worker's pane over ssh and marks it only once sent; an unreachable worker is left unmarked (ar-3987)" {
  worker_ssh
  doc "[$(wrow 12 STALLED)]"
  STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR, then carry on with your plan."
  assert_success
  assert_output 'said: razer-laptop@lab/dotfiles-agent-12:1'
  grep -qx 'razer-laptop agent-panel send --wait 0 --pane lab/%12 Shepherd nudge: Open the PR, then carry on with your plan.' "$HOME/ssh.calls"
  grep -qx 'mark 12 STALLED f-12' "$HOME/sessions.calls"
  # The target names the same row.
  : > "$HOME/sessions.calls"
  STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/dotfiles-agent-12:1 "again"
  assert_success
  # ssh's 255, on the probe or on the send: nothing marked, so the next pass sends it.
  for fail in tmux agent-panel; do
    : > "$HOME/sessions.calls"; : > "$HOME/panel.calls"
    STUB_SSH_FAIL=$fail STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
    assert_equal "$status" 75
    assert_output 'unreachable: razer-laptop'
    run grep -q '^mark' "$HOME/sessions.calls"; assert_failure
  done
  [ ! -s "$HOME/panel.calls" ]
  # Sent, but the mark not recorded: an exit of its own, so a pass never reads it as unsent and types it again.
  stub fleet-sessions '[ "$1" != mark ] && [ "$1" != nudged ]'
  STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_equal "$status" 4
}

@test "say sends nothing and marks nothing to a prompt that takes no keys, a held pane, a nudged row or the placeholder (ar-3987)" {
  worker_ssh
  doc "[$(wrow 12 STALLED)]"
  # a draft in the box
  STUB_PANE="${IDLE/$'\xe2\x9d\xaf\xc2\xa0'/$'\xe2\x9d\xaf half typed'}" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_equal "$status" 75
  assert_output --partial 'busy: razer-laptop@lab/dotfiles-agent-12:1'
  [ ! -s "$HOME/panel.calls" ]
  # another send holds the pane
  STUB_PANEL_RC=75 STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_equal "$status" 75
  # the Enter not taken: unmarked, exit 3
  STUB_PANEL_RC=3 STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_equal "$status" 3
  run grep -q '^mark' "$HOME/sessions.calls"; assert_failure
  : > "$HOME/panel.calls"
  STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "<the nudge>"
  assert_equal "$status" 2
  # already in the ledger for this fact (a retry before the document refreshed)
  STUB_NUDGED=1 STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%12 "Open the PR."
  assert_failure 1
  STUB_PANE="$IDLE" run "$SH" say razer-laptop@lab/%99 "Open the PR."
  assert_failure 2
  [ ! -s "$HOME/panel.calls" ]
  run grep -q '^mark' "$HOME/sessions.calls"; assert_failure
}

@test "check types /wind-down auto into a close-now row whose bucket nudge was held unseen (2026-11-18: hub/dotfiles:4 and :8)" {
  # The pass marked LANDED and its SendMessage waited for approval in a manual-mode session; that
  # fact mark is not the close claim, so the close is still typed.
  # The fact only names the close in the log, so a row without one is typed too.
  doc "[$(crow 4 LANDED now '{"nudged":true}'), $(crow 8 STALLED now '{"nudged":true, "escalated":true}'), $(crow 9 DONE now '{"fact":null}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed
  assert_line 'send --wait 0 --pane lab/%4 /wind-down auto'
  assert_line 'send --wait 0 --pane lab/%8 /wind-down auto'
  assert_line 'send --wait 0 --pane lab/%9 /wind-down auto'
  grep -qx 'mark --close 4' "$HOME/sessions.calls"
}

@test "check types nothing for a manual, close-sent, keep or after row, a row another writer claimed, or a session off the lease" {
  doc "[$(crow 1 DONE keep '{"labels":["manual"]}'), $(crow 2 DONE now '{"close_sent":true, "nudged":true}'), $(crow 3 DONE keep),
        $(crow 4 CHAT after), $(crow 5 LANDED after), $(crow 6 NEEDS after '{"own_asks":1}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(typed)" ]
  # A stay row the close flow reads now (quiet FLEET_CHAT_CLOSE_H, ar-4041) is typed its close like any row;
  # a manual row never reads now (ar-4124, fleet_sessions.bats close verdict).
  doc "[$(crow 8 DONE now '{"labels":["stay"]}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run typed
  assert_line 'send --wait 0 --pane lab/%8 /wind-down auto'
  : > "$HOME/panel.calls"
  # mark --close exits 1 when the session already holds its close claim: another check got there first.
  stub fleet-sessions 'echo "$*" >> "$HOME/sessions.calls"; [ "$1" != mark ]'
  doc "[$(crow 7 DONE now)]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(typed)" ]
  # A session that is not the lease holder never acts for the shepherd.
  stub fleet-sessions 'echo "$*" >> "$HOME/sessions.calls"'
  printf 'x %s other-pass x\n' "$(date +%s)" > "$FLEET_SHEPHERD_DIR/.lease"
  printf 'other-pass %s 1 %%9\n' "$(date +%s)" > "$FLEET_SHEPHERD_DIR/.pass"
  CLAUDE_CODE_SESSION_ID=me STUB_PANE="$IDLE" "$SH" check >/dev/null 2>&1 || true
  [ -z "$(typed)" ]
}

closes() { cat "$HOME/wind-down.calls" 2>/dev/null; }
# nudged_ago <hours> <sid>...: each session was typed its close (the .closed claim) and escalated
# <hours> ago
nudged_ago() {
  local h="$1" s; shift; mkdir -p "$FLEET_SHEPHERD_DIR/.closed"
  for s in "$@"; do
    printf 'fact: x\nescalated: x\nat: %s\n' "$(date -Iseconds -d "$h hours ago")" > "$FLEET_SHEPHERD_DIR/$s"
    touch -d "$h hours ago" "$FLEET_SHEPHERD_DIR/.closed/$s"
  done
}

@test "check closes the window of a nudged session whose verdict is still now, then refreshes the document, and pages only a close that fails" {
  nudged_ago 30 1 2 3
  # The refresh drops a closed session's row, as the real collect does once its window is gone.
  stub fleet-sessions 'echo "$*" >> "$HOME/sessions.calls"
[ "$1" = --write ] && [ -s "$HOME/wind-down.calls" ] || exit 0
jq --rawfile c "$HOME/wind-down.calls" ".sessions |= map(select(.pane as \$p | \$c | contains(\"--pane \(\$p) \") | not))" \
  "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.n" && mv "$FLEET_STATE_FILE.n" "$FLEET_STATE_FILE"'
  row1="$(crow 1 DONE now '{"nudged":true,"close_sent":true,"escalated":true,"idle_min":2000}')"
  doc "[$row1, $(crow 2 CHAT now '{"nudged":true,"close_sent":true,"idle_min":2000}'),
       $(crow 3 LANDED now '{"nudged":true,"close_sent":true,"next_phase":"P2","idle_min":2000}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes
  assert_line 'close --server lab --pane %1 --sid 1'
  assert_line 'close --server lab --pane %2 --sid 2'
  # Open plan phases hold no window: reap files them once it is gone.
  assert_line 'close --server lab --pane %3 --sid 3'
  grep -q 'close: lab/1:1: closed its window, still due 60m after its close was typed (DONE f-1)' "$FLEET_SHEPHERD_DIR/log.md"
  [ "$(grep -c -- '--write' "$HOME/sessions.calls")" = 2 ]
  [ -z "$(typed)" ]
  # Negative control: a close that fails (a protected window) is logged and paged once per fact.
  run grep -q 'its window will not close' "$HOME/pages"; assert_failure
  : > "$HOME/wind-down.calls"; doc "[$row1]"
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ "$(grep -c 'close: lab/1:1: closing its window failed' "$FLEET_SHEPHERD_DIR/log.md")" = 1 ]
  [ "$(grep -c . "$HOME/wind-down.calls")" = 1 ]
  [ "$(grep -c 'its window will not close' "$HOME/pages")" = 1 ]
  grep -q 'Closing the window of lab/1:1 failed' "$HOME/pages"
  grep -q 'close-failed: lab/1:1: paged' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "a refused close page is tried again at the next check, and a paged close is not paged twice" {
  nudged_ago 30 1
  doc "[$(crow 1 DONE now '{"nudged":true,"close_sent":true,"idle_min":2000}')]"
  STUB_NOTIFY_FAIL=1 STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run grep -q 'its window will not close' "$HOME/pages"; assert_failure
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ "$(grep -c 'its window will not close' "$HOME/pages")" = 1 ]
}

@test "check closes the window of a NEEDS row that turned down its close, setting its own asks to reopen it first" {
  stub agent-ask 'echo "$CLAUDE_CODE_SESSION_ID $*" >> "$HOME/ask.calls"; [ -z "${STUB_ASK_FAIL:-}" ]'
  nudged_ago 30 3
  doc "[$(crow 3 NEEDS now '{"nudged":true,"close_sent":true,"own_asks":2,"asks":2,"idle_min":2000,"blockers":["open ask Ab12","open ask Cd34"]}')]"
  # Negative control: an ask that cannot be set to reopen it keeps the window, logged once.
  STUB_ASK_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_ASK_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  [ "$(grep -c 'close: lab/3:1: its asks (Ab12,Cd34) could not be set to reopen it' "$FLEET_SHEPHERD_DIR/log.md")" = 1 ]
  # The failure does not latch: once the asks can be set, the next check closes the window.
  : > "$HOME/ask.calls"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run cat "$HOME/ask.calls"
  assert_line '3 reopen-on-answer Ab12'
  assert_line '3 reopen-on-answer Cd34'
  run closes
  assert_line 'close --server lab --pane %3 --sid 3'
}

@test "check keeps the window of a row whose blockers name fewer asks than it holds" {
  stub agent-ask 'echo "$CLAUDE_CODE_SESSION_ID $*" >> "$HOME/ask.calls"'
  nudged_ago 30 3
  doc "[$(crow 3 NEEDS now '{"nudged":true,"close_sent":true,"own_asks":2,"asks":2,"idle_min":2000,"blockers":["open ask Ab12"]}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  [ ! -s "$HOME/ask.calls" ]
  grep -q 'close: lab/3:1: its asks (Ab12) could not be set to reopen it' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "check closes the window of a row whose only ask a queue item holds, setting no reopen (ar-4271)" {
  # lab/dotfiles-agent-4 (2026-11-26): item ar-3447 held ask poGHJB, so the row read own_asks 1, asks 0,
  # no ask blocker, and every check refused its close with "its asks (-) could not be set to reopen it".
  stub agent-ask 'echo "$CLAUDE_CODE_SESSION_ID $*" >> "$HOME/ask.calls"'
  nudged_ago 30 3
  doc "[$(crow 3 DONE now '{"nudged":true,"close_sent":true,"own_asks":1,"asks":0,"idle_min":2000,"blockers":[]}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ ! -s "$HOME/ask.calls" ]
  run grep -q 'could not be set to reopen it' "$FLEET_SHEPHERD_DIR/log.md"; assert_failure 1
  run closes
  assert_line 'close --server lab --pane %3 --sid 3'
}

@test "check closes no window for a row not yet nudged, nudged under an hour ago, manual, not now, shown or mid-turn" {
  nudged_ago 30 2 6 7 8 9
  nudged_ago 0 10
  doc "[$(crow 1 DONE now), $(crow 2 DONE keep '{"nudged":true,"close_sent":true,"labels":["manual"]}'),
        $(crow 6 DONE after '{"nudged":true,"close_sent":true}'), $(crow 7 DONE keep '{"nudged":true,"close_sent":true}'), $(crow 8 WORKING now '{"nudged":true,"close_sent":true}'),
        $(crow 10 DONE now '{"nudged":true,"close_sent":true,"idle_min":120}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  # The un-nudged row is typed into instead: close_sample owns the first nudge.
  run typed
  assert_line 'send --wait 0 --pane lab/%1 /wind-down auto'
  # A window a client shows, or a turn running in its footer, holds the close.
  doc "[$(crow 9 DONE now '{"nudged":true,"close_sent":true,"idle_min":2000}')]"
  STUB_SHOWN="1 1" STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_PANE="${IDLE/cycle)/cycle) · esc to interrupt}" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  # Unshown and between turns, it is closed whatever its prompt holds.
  STUB_PANE="${IDLE/$'\xc2\xa0'/$'\xc2\xa0'half a thought}" "$SH" check >/dev/null || true
  [ -n "$(closes)" ]
  # A stay row quiet past FLEET_CHAT_CLOSE_H reads now and is closed like any other (ar-4041).
  : > "$HOME/wind-down.calls"
  nudged_ago 30 11
  doc "[$(crow 11 DONE now '{"nudged":true,"close_sent":true,"idle_min":2000,"labels":["stay"]}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -n "$(closes)" ]
}

@test "a PARKED row with nothing left to land has its window closed, nothing typed, whatever runs in its pane (2026-11-18: agent-2 sat 6 days merged)" {
  doc "[$(crow 1 PARKED now)]"
  STUB_FG=bash STUB_PANE='$ ' run checked
  run closes; assert_output 'close --server lab --pane %1 --sid 1'
  [ -z "$(typed)" ]
  ! grep -q '^mark ' "$HOME/sessions.calls"
  grep -q 'close: lab/1:1: closed its window, parked: its claude is gone and nothing is left to land' "$FLEET_SHEPHERD_DIR/log.md"
  # Held: its window shown, or a parked row whose verdict is keep (work left here).
  : > "$HOME/wind-down.calls"; doc "[$(crow 1 PARKED now)]"
  STUB_SHOWN="1 1" STUB_FG=bash "$SH" check >/dev/null || true
  doc "[$(crow 2 PARKED keep)]"
  STUB_FG=bash "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
}

@test "a row whose only blocker is its own item, every phase done, quiet the close timer, has the item moved done; a busy, waking, worker or refused one is left (2026-11-18: agent-22 sat 7h on its item)" {
  stub agent-queue 'echo "$AGENT_QUEUE_START $*" >> "$HOME/aq.calls"; [ "$2" != refused ] || { echo "agent-queue: refused has a partial landing" >&2; exit 1; }; exit 0'
  items='{"idle_min":90,"age_min":300,"close":{"verdict":"after","why":"w","items":["fin-1"]}}'
  doc "[$(crow 1 STALLED after "$items"),
        $(crow 2 STALLED after "$(jq -c '.idle_min = 5' <<<"$items")"),
        $(crow 3 STALLED after "$(jq -c '.host = "ms-a2"' <<<"$items")"),
        $(crow 4 STALLED after "$(jq -c '.close.items = ["refused"]' <<<"$items")"),
        $(crow 5 STALLED keep "$(jq -c '.close = {verdict: "keep", why: "work left here"}' <<<"$items")"),
        $(crow 6 STALLED after "$(jq -c '.wake = "a recurring cron"' <<<"$items")"),
        $(crow 7 PARKED after "$(jq -c '.age_min = null | .close.items = ["parked-1"]' <<<"$items")")]"
  "$SH" check >/dev/null || true
  run bash -c 'grep -h " move " "$HOME/aq.calls" | sort'
  assert_output "0 move fin-1 done --status ok --if running
0 move parked-1 done --status ok --if running
0 move refused done --status ok --if running"
  grep -q 'close: lab/1:1: closed its item fin-1' "$FLEET_SHEPHERD_DIR/log.md"
  grep -q 'close: lab/4:1: could not close its item refused (agent-queue: refused has a partial landing)' "$FLEET_SHEPHERD_DIR/log.md"
  # The refusal is logged once.
  : > "$HOME/aq.calls"; "$SH" check >/dev/null || true
  run bash -c 'grep -h " move " "$HOME/aq.calls"'; assert_output "0 move fin-1 done --status ok --if running
0 move parked-1 done --status ok --if running"
}

@test "a session typed its close an hour ago and still due has its window closed, whatever it did since: refused it in manual mode, or worked" {
  # Manual mode refuses /wind-down auto; its prompt is empty, so it is typed like any other.
  manual="${IDLE/bypass permissions on (shift+tab to cycle)/⏸ manual mode on · ? for shortcuts}"
  doc "[$(crow 1 DONE now)]"
  STUB_PANE="$manual" "$SH" check >/dev/null || true
  run typed; assert_output 'send --wait 0 --pane lab/%1 /wind-down auto'
  # Its refusal was a reply (quiet 90m of the claim's 3h): still due, so its window closes, no second close typed.
  : > "$HOME/panel.calls"; nudged_ago 3 1
  doc "[$(crow 1 DONE now '{"nudged":true,"close_sent":true,"idle_min":90}')]"
  STUB_PANE="$manual" "$SH" check >/dev/null || true
  [ -z "$(typed)" ]
  run closes; assert_output 'close --server lab --pane %1 --sid 1'
  # Negative control: typed under the hour ago, it waits.
  : > "$HOME/wind-down.calls"; nudged_ago 0 2
  doc "[$(crow 2 DONE now '{"nudged":true,"close_sent":true,"idle_min":90}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
}

# takeover: the window of a STALLED row whose nudge survived is closed so a fresh agent takes it over
# (ar-3741 phase 4). A real checkout with a pushed branch stands in for the session's worktree.
takeover_checkout() { # <dir> [unpushed]
  git init -q --bare "$HOME/remote.git" 2>/dev/null
  git init -q -b agent-9-x "$1" && git -C "$1" -c user.email=t@t -c user.name=t commit -q --allow-empty -m one
  git -C "$1" remote add origin "$HOME/remote.git" && git -C "$1" push -q origin agent-9-x
  [ -z "${2:-}" ] || git -C "$1" -c user.email=t@t -c user.name=t commit -q --allow-empty -m two
}
# trow <sid> [extra json]: a STALLED row, nudged, quiet 400m, on a branch with an item of its own
trow() { crow "$1" STALLED keep "$(jq -c -n --argjson x "${2:-{\}}" --arg d "$HOME/wt" \
  '{nudged:true, idle_min:400, cwd:$d, branch:"agent-9-x", dirty:0, host:null, in_plan_mode:false, item:{slug:"it-1", is:"own"}} + $x')"; }
# nudge_ago <minutes> <sid>: its nudge is that old
nudge_ago() { printf 'fact: STALLED f-%s\nat: %s\n' "$2" "$(date -Iseconds -d "$1 minutes ago")" > "$FLEET_SHEPHERD_DIR/$2"; }

@test "takeover closes the window of a STALLED row whose nudge survived, notes the try, and pages nobody" {
  takeover_checkout "$HOME/wt"; nudge_ago 120 1
  doc "[$(trow 1)]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes
  assert_output 'close --server lab --pane %1 --sid 1'
  grep -q 'takeover: lab/1:1: closed its window, quiet 400m past its nudge; item it-1 takes branch agent-9-x over (try 1 of 2)' "$FLEET_SHEPHERD_DIR/log.md"
  run cat "$FLEET_SHEPHERD_DIR/.takeover"
  assert_output --regexp '^close	agent-9-x	[0-9]+	1$'
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
  assert_equal "$("$SH" stats | jq -c '[.takeovers_24h, .takeovers_failed_24h]')" '[1,0]'
}

@test "takeover leaves the tmux mode of an unwatched pane (copy mode, tree mode) before it closes, and keeps a shown or stuck one" {
  takeover_checkout "$HOME/wt"; nudge_ago 120 1
  doc "[$(trow 1)]"
  STUB_IN_MODE=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  grep -q 'copy-mode -q -t %1' "$HOME/tmux.calls"
  run closes
  assert_output 'close --server lab --pane %1 --sid 1'
  grep -q 'mode-left: lab/%1: left its tmux mode on an unwatched pane' "$FLEET_SHEPHERD_DIR/log.md"
  # takeovers_24h counts the one closed window, not the leave-mode line (ar-4619).
  assert_equal "$("$SH" stats | jq -c '[.takeovers_24h, .takeovers_failed_24h]')" '[1,0]'
  # Negative controls: a pane shown to a client keeps its mode, and a mode that will not leave closes nothing.
  rm -f "$HOME/.mode-left" "$HOME/tmux.calls" "$HOME/wind-down.calls" "$FLEET_SHEPHERD_DIR/.takeover"
  STUB_SHOWN="1 1" STUB_IN_MODE=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  run grep -c 'copy-mode' "$HOME/tmux.calls"; assert_output 0
  rm -f "$HOME/.mode-left" "$HOME/tmux.calls"
  STUB_MODE_STICKY=1 STUB_IN_MODE=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'copy-mode -q -t %1' "$HOME/tmux.calls"
  # #{pane_in_mode} counts stacked modes: tree mode over copy mode that will not leave reads 2, still in one (ar-3942).
  rm -f "$HOME/.mode-left" "$HOME/tmux.calls"
  STUB_MODE_STICKY=1 STUB_IN_MODE=2 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'copy-mode -q -t %1' "$HOME/tmux.calls"
  # A mode left on a pane that is then not at an idle prompt closes nothing and is no takeover (ar-4619).
  rm -f "$HOME/.mode-left" "$HOME/tmux.calls" "$FLEET_SHEPHERD_DIR/log.md" "$FLEET_SHEPHERD_DIR/.takeover"
  STUB_IN_MODE=1 STUB_PANE="working on it" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'mode-left: lab/%1' "$FLEET_SHEPHERD_DIR/log.md"
  assert_equal "$("$SH" stats | jq -c '[.takeovers_24h, .takeovers_failed_24h]')" '[0,0]'
}

@test "takeover leaves a row alone that is not its to move: manual, stay, plan mode, an ask, not yet old enough, a draft in the prompt" {
  takeover_checkout "$HOME/wt"; nudge_ago 120 1; nudge_ago 120 2; nudge_ago 120 3; nudge_ago 120 4; nudge_ago 30 5; nudge_ago 120 6
  doc "[$(trow 1 '{"labels":["manual"]}'), $(trow 2 '{"in_plan_mode":true}'), $(trow 3 '{"labels":["stay"]}'), $(trow 4 '{"own_asks":1}'),
        $(trow 5), $(trow 6 '{"idle_min":20}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  ! grep -q 'not taken over' "$HOME/pages"
  # Old enough, but its prompt holds a draft: not closed, not paged, the next check looks again.
  nudge_ago 120 7
  doc "[$(trow 7)]"
  STUB_PANE=$'───────────── name ─\n\xe2\x9d\xaf\xc2\xa0half a sentence\n─────────────' "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
}

@test "takeover reaches a fleet worker's STALLED row over ssh, closing it with the worker's wind-down.sh, and an ssh failure neither closes nor pages (ar-4973)" {
  worker_ssh
  mkdir -p "$HOME/.local/src/tmux"
  printf '#!/usr/bin/env bash\necho "worker $*" >> "$HOME/wind-down.calls"\n' > "$HOME/.local/src/tmux/wind-down.sh"
  chmod +x "$HOME/.local/src/tmux/wind-down.sh"
  takeover_checkout "$HOME/wt"; nudge_ago 120 7
  doc "[$(trow 7 '{"target":"razer@lab/7:1","host":"razer"}')]"
  # The worker does not answer, at the checkout read and then at the close: nothing closed, nothing paged, no try counted.
  STUB_SSH_FAIL=rev-parse STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_SSH_FAIL=wind-down STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
  run grep -c '^close' "$FLEET_SHEPHERD_DIR/.takeover"; assert_output 0
  # It answers: its checkout is read there and its own wind-down.sh closes the window.
  : > "$HOME/ssh.calls"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  run closes
  assert_output 'worker close --server lab --pane %7 --sid 7'
  grep -q "^razer git -C $HOME/wt branch -r --contains HEAD" "$HOME/ssh.calls"
  grep -q '^razer tmux -L lab capture-pane' "$HOME/ssh.calls"
  grep -q 'takeover: razer@lab/7:1: closed its window, quiet 400m past its nudge; item it-1 takes branch agent-9-x over (try 1 of 2)' "$FLEET_SHEPHERD_DIR/log.md"
  # A worker's checkout with unpushed commits is paged, not closed, like a local one.
  rm -rf "$HOME/wt" "$HOME/remote.git" "$HOME/wind-down.calls"; takeover_checkout "$HOME/wt" unpushed; nudge_ago 120 8
  doc "[$(trow 8 '{"target":"razer@lab/8:1","host":"razer"}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'razer@lab/8:1 has sat STALLED 400m past its nudge and no fresh agent can take it over: its commits are not pushed' "$HOME/pages"
}

@test "takeover pages once, and closes nothing, for a row no agent can take over, naming why" {
  takeover_checkout "$HOME/wt"
  nudge_ago 120 1; nudge_ago 120 2; nudge_ago 120 3
  doc "[$(trow 1 '{"dirty":2}'), $(trow 2 '{"item":null}'), $(trow 3 '{"branch":"main"}')]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  [ "$(grep -c 'stalled and not taken over' "$HOME/pages")" = 3 ]
  grep -q 'lab/1:1 has sat STALLED 400m past its nudge and no fresh agent can take it over: its tree has uncommitted changes' "$HOME/pages"
  grep -q 'no queue item owns it' "$HOME/pages"
  grep -q 'it holds no branch of its own' "$HOME/pages"
  [ "$(grep -c 'takeover-failed:' "$FLEET_SHEPHERD_DIR/log.md")" = 3 ]
  # Commits that are not on any remote are work a closed window would strand.
  nudge_ago 120 4
  rm -rf "$HOME/wt" "$HOME/remote.git" "$HOME/pages"; takeover_checkout "$HOME/wt" unpushed
  doc "[$(trow 4)]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  grep -q 'its commits are not pushed' "$HOME/pages"
}

@test "takeover pages instead of closing a third time, and instead of closing when the close fails, once each" {
  takeover_checkout "$HOME/wt"; nudge_ago 120 1
  printf 'close\tagent-9-x\t1\told1\nclose\tagent-9-x\t2\told2\n' > "$FLEET_SHEPHERD_DIR/.takeover"
  doc "[$(trow 1)]"
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ -z "$(closes)" ]
  [ "$(grep -c 'branch agent-9-x was taken over 2 times and stalled again' "$HOME/pages")" = 1 ]
  # A close that fails (a protected window) pages with the exit code, once, and counts no try.
  : > "$FLEET_SHEPHERD_DIR/.takeover"; : > "$HOME/pages"
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  STUB_WD_FAIL=1 STUB_PANE="$IDLE" "$SH" check >/dev/null || true
  [ "$(grep -c 'closing its window failed (exit 1)' "$HOME/pages")" = 1 ]
  [ "$(grep -c '^close' "$FLEET_SHEPHERD_DIR/.takeover")" = 0 ]
}

@test "due escalates only NEEDS: a STALLED, DONE, LANDED or CHAT row nudged and unmoved gets no line, only the takeover's page" {
  doc "[$(row a STALLED true false), $(row b DONE true false), $(row c LANDED true false), $(row d CHAT true false), $(row e NEEDS false false)]"
  run "$SH" due
  assert_output 'escalate NEEDS: e r-e; then: fleet-sessions escalate e "f-e"'
}

# prow <target> [dispatch]: a PARKED row, started for that queue row when one is given
prow() { jq -n --arg t "$1" --arg d "${2:-}" '{target:$t, bucket:"PARKED", nudged:false, escalated:false, labels:[], dispatch:(if $d == "" then null else $d end)}'; }

@test "a parked session on a CLEAR machine with no hold is a pace line; a park its ledger gives an owner and a held machine are not" {
  doc "[$(prow lab/p:1), $(prow lab/q:1 'dotfiles: q2'), $(prow lab/r:1 'dotfiles: q3'), $(row m PARKED false false '["manual"]')]"
  run "$SH" due
  assert_success
  assert_output 'pace: parked lab/p:1, lab/q:1, lab/r:1 while the machine reads CLEAR with no hold; then: claude-acct unpark each'
  STUB_HOLDS=$'unity\tx' run "$SH" due
  refute_output --partial 'pace: parked'
  STUB_VERDICT=HOLD run "$SH" due
  assert_output 'pace: machine reads HOLD with no hold set'
  # The ledger's why is its owner: fleet-dispatch resumes a preempt, and a budget park waits for the
  # human it paged, so neither is a pace line; a why=park one still is, and so is r with no ledger.
  export CLAUDE_ACCT_PARKED_DIR="$HOME/parked"; mkdir -p "$CLAUDE_ACCT_PARKED_DIR"
  printf 'session=p\ntarget=lab/p:1\nwhy=preempt\n' > "$CLAUDE_ACCT_PARKED_DIR/p"
  printf 'session=q\ntarget=lab/q:1\nwhy=budget\n' > "$CLAUDE_ACCT_PARKED_DIR/q"
  run "$SH" due
  assert_output 'pace: parked lab/r:1 while the machine reads CLEAR with no hold; then: claude-acct unpark each'
  # Negative control: the shepherd's own checkpoint record is not the owner, the ledger is.
  printf 'session=q\ntarget=lab/q:1\nwhy=park\n' > "$CLAUDE_ACCT_PARKED_DIR/q"
  printf 'q2\t1\tparked\n' > "$FLEET_SHEPHERD_DIR/.budget"
  run "$SH" due
  assert_output 'pace: parked lab/q:1, lab/r:1 while the machine reads CLEAR with no hold; then: claude-acct unpark each'
}

@test "run with nothing due starts no pass, calls no model, and still refreshes the document" {
  doc "[$(row a WORKING false false)]"
  run "$SH" run
  assert_success
  assert_output 'shepherd-test: nothing due: no new pass'
  [ ! -e "$FLEET_SHEPHERD_DIR/.pass" ]
  [ ! -e "$HOME/tmux.calls" ] || assert_equal "$(starts)" 0
  [ ! -e "$HOME/run.args" ]
  assert_equal "$(outcome)" WORKED
  assert_equal "$(cat "$HOME/sessions.calls")" --write
  [ ! -e "$HOME/pages" ]
  # Negative control: one line due starts the pass, and a pass given nothing to move is NOOP
  doc "[$(row a STALLED false false)]"
  run "$SH" run
  assert_output --partial 'started pass'
  local id; id="$(pass_id)"; live "$id" idle
  idle_pass
  run "$SH" run
  assert_success
  grep -qP "\t$id\tNOOP\t" "$FLEET_SHEPHERD_DIR/passes.tsv" || fail "$(cat "$FLEET_SHEPHERD_DIR/passes.tsv")"
}

@test "debounce: a line due within DEBOUNCE_MIN of the last pass waits for it, an urgent one does not, and a held line is not the last pass's miss" {
  export FLEET_SHEPHERD_DEBOUNCE_MIN=30
  doc "[$(row a NEEDS false false)]"
  "$SH" run >/dev/null
  local id; id="$(pass_id)"; live "$id" idle
  # the pass nudged a; b is new, not urgent, and the last pass started under 30 minutes ago
  doc "[$(row a NEEDS true true), $(row b NEEDS false false)]"
  run "$SH" run
  assert_success
  assert_output --partial '1 due, none urgent, last pass 0m ago: no new pass'
  assert_equal "$(pass_id)" "$id"
  assert_equal "$(starts)" 1
  # The pass start lands a minute after its tick, so the run one debounce later reads 29m: that
  # starts the pass (TICK_SLACK_MIN, 1), while 28m is still inside the debounce
  aged 28
  run "$SH" run
  assert_output --partial 'none urgent, last pass 28m ago'
  assert_equal "$(starts)" 1
  # b was held back, not handed: past the debounce it goes to the next pass plain, not as unhandled
  aged 29
  run "$SH" run
  assert_output --partial 'started pass'
  run prompt
  assert_line 'escalate NEEDS: b r-b; then: fleet-sessions escalate b "f-b"'
  refute_output --partial 'unhandled:'
  # the pass leaves b as it was: owed, but not urgent, so it waits for the debounce, and that wait is no streak
  live "$(pass_id)" idle
  local second; second="$(pass_id)"
  run "$SH" run
  assert_output --partial 'unhandled: escalate NEEDS: b r-b; then: fleet-sessions escalate b "f-b"'
  assert_output --partial 'none urgent'
  assert_equal "$(pass_id)" "$second"
  [ ! -e "$FLEET_SHEPHERD_DIR/.unhandled" ]
  # past the debounce the owed line starts a pass, and that check counts
  aged 31
  run "$SH" run
  assert_output --partial 'started pass'
  [ "$(pass_id)" != "$second" ]
  assert_equal "$(cut -f2 "$FLEET_SHEPHERD_DIR/.unhandled")" 1
  # a STALLED row is urgent too, however young the last pass, and so is each red the producers write
  live "$(pass_id)" idle
  doc "[$(row c STALLED false false)]"
  run "$SH" run
  assert_output --partial 'started pass'
  assert_equal "$(starts)" 4
  live "$(pass_id)" idle; idle_pass
  doc "[$(row c STALLED true true)]" '[{"repo":"r1","reason":"ci red","escalated":false}]'
  run "$SH" run
  assert_output --partial 'nightly red: r1'
  assert_output --partial 'started pass'
  assert_equal "$(starts)" 5
  live "$(pass_id)" idle; idle_pass
  doc "[]"
  STUB_VERDICT=HOLD run "$SH" run
  assert_output --partial 'pace: machine reads HOLD with no hold set'
  assert_output --partial 'started pass'
  assert_equal "$(starts)" 6
  # Negative control: another pace: line (a hold left set on a CLEAR machine) still waits for the debounce
  live "$(pass_id)" idle; idle_pass
  STUB_HOLDS=$'unity\tx' run "$SH" run
  assert_output --partial 'pace: hold unity while the machine reads CLEAR'
  assert_output --partial 'none urgent'
  assert_equal "$(starts)" 6
}

@test "a settled fleet pages once, and work coming back re-arms the page" {
  doc "[$(row a NEEDS false true)]"
  # Home's Only you figure, which hub-core counts: the shepherd prints it and filters nothing
  export STUB_ONLY_YOU=1
  "$SH" run
  "$SH" run
  run cat "$HOME/pages"
  assert_output '-p normal -t shepherd -r file:'"$FLEET_SHEPHERD_DIR"'/log.md fleet settled: 1 need you; rundown in '"$FLEET_SHEPHERD_DIR"'/log.md'
  [ "$(wc -l < "$HOME/pages")" -eq 1 ] || { cat "$HOME/pages"; false; }
  # work coming back is the Sessions card's Working part rising, which hub-core counts
  doc "[$(row a WORKING false false)]"
  export STUB_WORKING=1
  "$SH" run
  [ ! -e "$FLEET_SHEPHERD_DIR/.settled" ]
}

# Negative control: a Working figure hub cannot give is not a quiet fleet, whatever the state document says.
@test "no settled page while the Working figure cannot be read" {
  doc "[$(row a NEEDS false true)]"
  export STUB_WORKING=unread
  "$SH" run
  [ ! -s "$HOME/pages" ] || { cat "$HOME/pages"; false; }
}

@test "a settled page says ? when Home's Only you figure cannot be read, never 0" {
  doc "[$(row a NEEDS false true)]"
  export STUB_ONLY_YOU=unread
  "$SH" run
  run cat "$HOME/pages"
  assert_output --partial 'fleet settled: ? need you'
}

@test "the pass runs the skill the conf names, and a conf naming none starts no pass" {
  doc "[$(row a STALLED false false)]"
  STUB_SKILL=fleet-chief run "$SH" run
  assert_success
  run prompt
  assert_line '/fleet-chief pass'
  refute_output --partial '/fleet-lead'
  # a conf naming none fails the run before the live pass is replaced
  local id; id="$(pass_id)"
  STUB_SKILL= run "$SH" run
  assert_output --partial 'no SKILL= in the'
  assert_equal "$(pass_id)" "$id"
  assert_equal "$(outcome)" FAILED
}

@test "run starts a pass in window shepherd of session hub on the hub server, as the runner, and does not wait for it" {
  doc "[$(row a STALLED false false)]"
  run "$SH" run
  assert_success
  assert_output --partial 'started pass'
  local id; id="$(pass_id)"
  [[ "$id" =~ ^[0-9a-f-]{36}$ ]] || fail "no pass id recorded: '$id'"
  grep -qxF -- "-L hub new-window -d -P -F #{pane_id} -t =hub: -n shepherd -c $HOME/.dotfiles bash $(printf %q "$FLEET_SHEPHERD_DIR/.pass.sh")" "$HOME/tmux.calls" ||
    fail "$(cat "$HOME/tmux.calls")"
  assert_equal "$(cut -f4 "$FLEET_SHEPHERD_DIR/.pass")" %9
  # labelled shepherd, so fleet-sessions and the sessions feed list the pass but count it nowhere
  assert_equal "$(cat "$FLEET_SHEPHERD_DIR/labels/$id" | paste -sd' ')" 'manual shepherd'
  grep -qxF -- 'trust hub %9 bypass permissions on' "$HOME/trust.calls"
  grep -qE -- '^-L hub set-option -p -t %9 @shepherd [0-9]+$' "$HOME/tmux.calls"
  grep -qxF -- "report --name shepherd-test item=pass ${id:0:8}: tmux -L hub attach -t hub:shepherd" "$HOME/agentctl.calls"
  # the session exists, so nothing creates it, and a run never closes a session
  [ ! -e "$HOME/tmx.calls" ]
  run grep -c kill-session "$HOME/tmux.calls"
  assert_output 0
  assert_equal "$(outcome)" WORKED
  # The launcher: the observe role, the pass's own session id, the due lines, the runner's lease.
  run prompt
  assert_line '/fleet-lead pass'
  assert_line 'Roles due: shepherd'
  assert_line 'nudge STALLED: a f-a'
  run cat "$HOME/run.args"
  assert_line --index 0 --role
  assert_line --index 1 observe
  assert_line --index 2 --session-id
  assert_line --index 3 "$id"
  refute_output --partial --max-turns
  assert_equal "$(cat "$HOME/run.env")" "holder=runner account=$HOME/.claude-acct2"
}

@test "run says so and does not wait on the pass pane when the harness map states no ready for claude" {
  doc "[$(row a STALLED false false)]"
  echo '{"harnesses": {"claude": {}}}' > "$HOME/.config/agentctl/harnesses.json"
  run "$SH" run
  assert_success
  assert_output --partial "the pass pane is not waited on, claude's ready is unknown: it states no ready"
  [ ! -e "$HOME/trust.calls" ] || fail "trust ran with no ready to wait for: $(cat "$HOME/trust.calls")"
}

@test "a run while another holds the run lock starts nothing and touches no tmux; with the lock free it starts a pass" {
  doc "[$(row a STALLED false false)]"
  # flock holds the lock while the run inside it runs, so that run is the second one.
  run flock -n "$FLEET_SHEPHERD_DIR/.run.lock" "$SH" run
  assert_success
  assert_output --partial 'a run or a check holds the run lock now: no second pass'
  [ ! -e "$HOME/tmux.calls" ]
  [ ! -e "$FLEET_SHEPHERD_DIR/.pass" ]
  # Negative control: the lock free, the same run starts one.
  run "$SH" run
  assert_success
  assert_output --partial 'started pass'
}

@test "a check while a run holds the run lock waits for it, and past FLEET_SHEPHERD_CHECK_WAIT exits 75 having sampled nothing" {
  doc "[$(row a STALLED false false)]"
  mkdir -p "$FLEET_SHEPHERD_DIR"
  # flock holds the lock while the check inside it runs, as a run would.
  FLEET_SHEPHERD_CHECK_WAIT=0 run flock -n "$FLEET_SHEPHERD_DIR/.run.lock" "$SH" check
  [ "$status" -eq 75 ]
  assert_output 'shepherd-test: a run held the run lock past 0s: no check; run it again once that run ends'
  [ ! -e "$FLEET_SHEPHERD_DIR/.due" ]
  # Negative control: the lock free, the same check samples and prints what is due.
  run checked
  assert_success
  assert_output 'nudge STALLED: a f-a'
  [ -e "$FLEET_SHEPHERD_DIR/.due" ]
}

@test "no world declares the session: run stops and says so, and touches no tmux" {
  STUB_NO_WORLD=1 run "$REPO_ROOT/.local/bin/fleet-shepherd" run
  assert_failure
  assert_output --partial 'no world declares session hub'
  [ ! -e "$HOME/tmux.calls" ] || fail "called tmux with no server: $(cat "$HOME/tmux.calls")"
}

@test "with no hub session the world's own tmx ensure makes it, and with no tmux server it gets a scope of its own" {
  doc "[$(row a STALLED false false)]"
  STUB_TMUX_FAIL='has-session' run "$SH" run
  assert_success
  assert_equal "$(cat "$HOME/tmx.calls")" 'ensure hub hub'
  grep -q -- "-L hub new-window -d -P -F #{pane_id} -t =hub: -n shepherd -c $HOME/.dotfiles bash" "$HOME/tmux.calls"
  [ ! -e "$HOME/systemd-run.calls" ]
  rm "$FLEET_SHEPHERD_DIR/.pass"
  # The server starts on the user manager's environment, not the runner's, so no session it makes
  # reads as the shepherd; a value systemd prints escaped is left out.
  stub systemctl "printf '%s\n' HOME=/h PATH=/p \"ESC=\\\$'a\\\\nb'\""
  STUB_TMUX_FAIL='has-session|list-sessions' AGENTCTL_NAME=shepherd run "$SH" run
  assert_success
  assert_equal "$(cat "$HOME/systemd-run.calls")" "--user --scope --quiet env -i HOME=/h PATH=/p $SANDBOX/bin/tmx ensure hub hub"
  # With no user manager to read, it says so and starts nothing, never a server on the runner's env
  rm "$HOME/systemd-run.calls" "$FLEET_SHEPHERD_DIR/.pass"
  stub systemctl 'exit 1'
  STUB_TMUX_FAIL='has-session|list-sessions' run "$SH" run
  assert_output --partial 'no user manager environment'
  [ ! -e "$HOME/systemd-run.calls" ]
}

@test "a pass recorded in a window of session dotfiles, with no pane on record, is found by the registry and closed there" {
  doc "[$(row a STALLED false false)]"
  local old=11111111-2222-3333-4444-555555555555
  printf '%s\t%s\t1\tdotfiles:shepherd\n' "$old" "$(date +%s)" > "$FLEET_SHEPHERD_DIR/.pass"
  live "$old" idle 'dotfiles:@298.%304'
  export STUB_PANES='%304\tdotfiles\t4\tshepherd\t0\n'
  run "$SH" run
  # outside the pass session its pane closes, and the new pass gets the one pass window
  grep -qxF -- '-L hub kill-pane -t %304' "$HOME/tmux.calls"
  assert_equal "$(windows)" 1
  run grep -cE 'kill-session|kill-window|respawn-pane' "$HOME/tmux.calls"
  assert_output 0
}

@test "a registry entry naming another server's pane is not the pass; a shell left in a gone pass's pane is not touched" {
  doc "[$(row a STALLED false false)]"
  local old=11111111-2222-3333-4444-555555555555
  printf '%s\t%s\t1\t%%7\n' "$old" "$(date +%s)" > "$FLEET_SHEPHERD_DIR/.pass"
  # pane ids are per server: %7 here is someone else's, in session work
  live "$old" idle 'other:@1.%7'
  STUB_PANES='%7\twork\t1\tvim\t0\n' run "$SH" run
  # the recorded pane is the fallback, and it matched outside the pass session, so it closes there
  grep -qxF -- '-L hub kill-pane -t %7' "$HOME/tmux.calls"
  : > "$HOME/tmux.calls"; gone
  STUB_PANES='%9\thub\t2\tshepherd\t0\n' run "$SH" run
  run grep -cE 'kill-pane|respawn-pane' "$HOME/tmux.calls"
  assert_output 0
  assert_equal "$(windows)" 1
  # Negative control: the same pane dead is the pass's leftover, and the next pass takes it.
  : > "$HOME/tmux.calls"
  STUB_PANES='%9\thub\t2\tshepherd\t1\n' run "$SH" run
  grep -qxF -- "-L hub respawn-pane -k -t %9 -c $HOME/.dotfiles bash $(printf %q "$FLEET_SHEPHERD_DIR/.pass.sh")" "$HOME/tmux.calls"
  assert_equal "$(windows)" 0
}

@test "check prints the skill and section under each due line; the prompt gives the path to read" {
  doc "[$(row a STALLED false false)]"
  STUB_HOLDS=$'unity\t2026\tme\twhy' run "$SH" check
  assert_line 'nudge STALLED: a f-a'
  assert_line '  -> shepherd (~/.claude/skills/shepherd/SKILL.md), "Verb: nudge"'
  assert_line '  -> fleet-pace (~/.claude/skills/fleet-pace/SKILL.md), "Pace check"'
  STUB_HOLDS=$'unity\t2026\tme\twhy' run "$SH" run
  run prompt
  assert_line '  shepherd: ~/.claude/skills/shepherd/SKILL.md, "Verb: nudge"'
  assert_line '  fleet-pace: ~/.claude/skills/fleet-pace/SKILL.md, "Pace check"'
}

@test "the pass prompt names only the role skills its due lines need" {
  doc "[$(row a STALLED false false)]"
  STUB_HOLDS=$'unity\t2026\tme\twhy' run "$SH" run
  run prompt
  assert_line 'Roles due: shepherd, fleet-pace'
  # Negative control: a pace line alone loads no shepherd, and infra alone loads no role.
  doc "[$(row a WORKING false false)]"
  STUB_HOLDS=$'unity\t2026\tme\twhy' run "$SH" run
  run prompt
  assert_line 'Roles due: fleet-pace'
  STUB_K3S='[{"metric":{"component":"nodes"},"value":[0,"1"]}]' run "$SH" run
  run prompt
  assert_line 'Roles due: none'
  # A starved queue loads fleet-dispatch for its self-heal; any other watch stays fleet-lead's own.
  STUB_TRIPPED='queue-starved\thigh\n' run "$SH" run
  run prompt
  assert_line 'Roles due: fleet-dispatch'
  STUB_TRIPPED='home-k3s-node-disk\turgent\n' run "$SH" run
  run prompt
  assert_line 'Roles due: none'
}

@test "a pass mid-sweep with nobody talking to it: the run starts nothing; past the limit it is STALLED and replaced" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id new; id="$(pass_id)"
  live "$id" busy
  run "$SH" run
  assert_success
  assert_output --partial "pass ${id:0:8} is mid-sweep (busy, 0m) and nobody is talking to it: no new pass"
  # one pass, still holding the lease, and nothing counted against it
  assert_equal "$(starts)" 1
  assert_equal "$(pass_id)" "$id"
  assert_equal "$(cut -d' ' -f3 "$FLEET_SHEPHERD_DIR/.lease")" "$id"
  [ ! -e "$FLEET_SHEPHERD_DIR/.unhandled" ]
  assert_equal "$(outcome)" WORKED
  live "$id" waiting
  run "$SH" run
  assert_success
  assert_equal "$(starts)" 1
  # Negative control: past the working limit it is closed STALLED and replaced.
  aged 31
  run "$SH" run
  assert_failure
  assert_equal "$(starts)" 2
  new="$(pass_id)"
  [ "$new" != "$id" ]
  assert_equal "$(outcome)" STALLED
  assert_output --partial "STALLED pass ${id:0:8}: 1 due, 31m, still waiting, replaced"
  grep -qP "\t$id\tSTALLED\tpass ${id:0:8}: 1 due, 31m, still waiting, replaced\t" "$FLEET_SHEPHERD_DIR/passes.tsv" ||
    fail "$(cat "$FLEET_SHEPHERD_DIR/passes.tsv")"
  grep -qxF -- "report --name shepherd-test item=pass ${new:0:8}: tmux -L hub attach -t hub:shepherd" "$HOME/agentctl.calls"
}

@test "a run that stands down for a busy pass or the human still types the close of a close-now row, and no other (ar-3808)" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id; id="$(pass_id)"
  doc "[$(crow 1 DONE now), $(crow 2 DONE keep), $(crow 3 DONE now '{"close_sent":true}')]"
  # Pass mid-sweep: no new pass, but row 1 is typed its close and the keep row is not.
  live "$id" busy
  : > "$HOME/panel.calls"
  STUB_PANE="$IDLE" run "$SH" run
  assert_success
  assert_output --partial 'is mid-sweep'
  assert_equal "$(starts)" 1
  run typed
  assert_line 'send --wait 0 --pane lab/%1 /wind-down auto'
  [ "$(typed | wc -l)" = 1 ]
  refute_line --partial 'lab/%2'
  refute_line --partial 'lab/%3'
  # The human talking to the pass is the other early return; a fresh claim is typed once for good.
  rm -f "$FLEET_SHEPHERD_DIR/.closed/1"
  said "$id" human "$(ago 20)" '/fleet-lead pass'
  said "$id" assistant "$(ago 19)" 'swept the fleet'
  said "$id" human "$(ago 10)" 'why is agent-47 stalled?'
  said "$id" assistant "$(ago 9)" 'looking at it'
  said "$id" human "$(ago 1)" 'and the NEEDS rows?'
  export STUB_PANES='%5\thub\t3\tshepherd\t0\n'
  live "$id" busy 'hub:@3.%5'
  aged 40
  : > "$HOME/panel.calls"
  STUB_PANE="$IDLE" run "$SH" run
  assert_output --partial 'the human is talking to pass'
  assert_equal "$(starts)" 1
  run typed
  assert_line 'send --wait 0 --pane lab/%1 /wind-down auto'
  # Negative control: a pane that is not an idle prompt is typed nothing on that run too.
  rm -f "$FLEET_SHEPHERD_DIR/.closed/1"
  : > "$HOME/panel.calls"
  STUB_PANE=$'working\nesc to interrupt' run "$SH" run
  [ ! -s "$HOME/panel.calls" ]
}

@test "a lease holder mid-sweep that the runner did not start stands the run down too; idle, it does not" {
  doc "[$(row a STALLED false false)]"
  printf 'interactive %s sid-h\n' "$(ago 5)" > "$FLEET_SHEPHERD_DIR/.lease"
  live sid-h busy
  run "$SH" run
  assert_success
  assert_output --partial 'pass sid-h is mid-sweep (busy, 5m)'
  [ ! -e "$HOME/tmux.calls" ] || assert_equal "$(starts)" 0
  live sid-h idle
  run "$SH" run
  assert_success
  assert_equal "$(starts)" 1
  assert_equal "$(cut -d' ' -f1,3 "$FLEET_SHEPHERD_DIR/.lease")" "runner $(pass_id)"
}

@test "only the pass holding the lease acts: the replaced pass's lease, skip, log, mark and escalate refuse" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local old new lease
  old="$(pass_id)"
  live "$old" idle
  run "$SH" run
  new="$(pass_id)"
  [ "$new" != "$old" ]
  # the lease names the new pass from the moment it is started, before its claude registers
  assert_equal "$(cut -d' ' -f1,3 "$FLEET_SHEPHERD_DIR/.lease")" "runner $new"
  lease="$(cat "$FLEET_SHEPHERD_DIR/.lease")"
  local v
  for v in holds lease 'skip|nudge STALLED: a f-a|left it' 'log|nudged a'; do
    IFS='|' read -r -a argv <<<"$v"
    CLAUDE_CODE_SESSION_ID="$old" run "$SH" "${argv[@]}"
    assert_failure 3
    assert_output --partial "refused: pass ${new:0:8} holds the shepherd lease"
  done
  for v in mark escalate; do
    CLAUDE_CODE_SESSION_ID="$old" run fleet-sessions-real "$v" sid-9 'DONE f'
    assert_failure 3
  done
  [ ! -e "$FLEET_SHEPHERD_DIR/sid-9" ]
  [ ! -e "$FLEET_SHEPHERD_DIR/log.md" ]
  [ ! -s "$FLEET_SHEPHERD_DIR/.skipped" ]
  assert_equal "$(cat "$FLEET_SHEPHERD_DIR/.lease")" "$lease"
  # the holder acts, and so does a shell outside claude
  live "$new" busy
  CLAUDE_CODE_SESSION_ID="$new" run "$SH" skip 'nudge STALLED: a f-a' 'left it'
  assert_success
  CLAUDE_CODE_SESSION_ID="$new" run fleet-sessions-real mark sid-9 'DONE f'
  assert_success
  assert_equal "$(sed -n 's/^fact: //p' "$FLEET_SHEPHERD_DIR/sid-9")" 'DONE f'
  run "$SH" log 'from a shell'
  assert_success
  # Negative control: once the holder is gone and its lease window has passed, nobody holds it.
  gone
  CLAUDE_CODE_SESSION_ID="$old" run "$SH" holds
  assert_failure 3
  printf 'runner %s %s\n' "$(ago 31)" "$new" > "$FLEET_SHEPHERD_DIR/.lease"
  CLAUDE_CODE_SESSION_ID="$old" run "$SH" holds
  assert_success
}

@test "a finished pass is scored by its log: WORKED when it logged a move, STALLED when not or when it planned (ar-646)" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id; id="$(pass_id)"
  live "$id" idle
  echo "- 10:00 UTC 11-04: nudged a" >> "$FLEET_SHEPHERD_DIR/log.md"
  run "$SH" run
  assert_success
  assert_output --partial "WORKED pass ${id:0:8}: 1 due"
  assert_equal "$(outcome)" WORKED
  [ ! -e "$FLEET_SHEPHERD_DIR/labels/$id" ]
  # Negative controls: the next pass ends without logging, and the one after logs but planned.
  id="$(pass_id)"; gone
  run "$SH" run
  assert_failure
  assert_equal "$(outcome)" STALLED
  id="$(pass_id)"
  echo "- 10:30 UTC 11-04: nudged a" >> "$FLEET_SHEPHERD_DIR/log.md"
  used "$id" ExitPlanMode
  run "$SH" run
  assert_failure
  assert_equal "$(cut -f3 "$FLEET_SHEPHERD_DIR/passes.tsv" | paste -sd' ')" 'WORKED STALLED STALLED'
  # A pass that logged its move and reported a session's plan waiting on the human did work: the
  # plan phrases describe the session, not the pass (ar-646, pass 5416cf0e).
  id="$(pass_id)"
  echo "- 11:00 UTC 11-04: escalated a" >> "$FLEET_SHEPHERD_DIR/log.md"
  said "$id" assistant "$(date +%s)" "Escalated: hub/dotfiles:1, plan awaiting your approval. The plan above is ready for your approval."
  run "$SH" run
  assert_success
  # A report line that is only the tool's name is prose, not the call.
  id="$(pass_id)"
  echo "- 11:30 UTC 11-04: escalated a" >> "$FLEET_SHEPHERD_DIR/log.md"
  said "$id" assistant "$(date +%s)" $'The session is stuck at:\nExitPlanMode'
  run "$SH" run
  assert_success
  # A report quoting another session's ask is not the pass asking: only its last text block is.
  id="$(pass_id)"
  echo "- 11:45 UTC 11-04: nudged a" >> "$FLEET_SHEPHERD_DIR/log.md"
  said "$id" assistant "$(date +%s)" 'hub/dotfiles:2 sits on "Would you like me to proceed?"'
  said "$id" assistant "$(date +%s)" "Nudged hub/dotfiles:2."
  run "$SH" run
  assert_success
  # Negative controls: the same report with no move logged, and a move then the pass asking leave.
  id="$(pass_id)"
  said "$id" assistant "$(date +%s)" "hub/dotfiles:1 has a plan awaiting your approval."
  run "$SH" run
  assert_failure
  id="$(pass_id)"
  echo "- 12:00 UTC 11-04: nudged a" >> "$FLEET_SHEPHERD_DIR/log.md"
  said "$id" assistant "$(date +%s)" "I drafted a change to the brief. Would you like me to proceed?"
  run "$SH" run
  assert_failure
  assert_equal "$(cut -f3 "$FLEET_SHEPHERD_DIR/passes.tsv" | paste -sd' ')" 'WORKED STALLED STALLED WORKED WORKED WORKED STALLED STALLED'
}

@test "the human talking to a pass: no new pass while it answers or is young; then the next takes its pane, with the conversation" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id new; id="$(pass_id)"
  said "$id" human "$(ago 20)" '/fleet-lead pass'
  said "$id" assistant "$(ago 19)" 'swept the fleet'
  said "$id" human "$(ago 10)" 'why is agent-47 stalled?'
  said "$id" assistant "$(ago 9)" 'looking at it'
  said "$id" assistant "$(ago 8)" 'it waits on CI'
  said "$id" human "$(ago 1)" 'and the NEEDS rows?'
  export STUB_PANES='%5\thub\t3\tshepherd\t0\n'
  # answering, past the working limit: the run starts nothing and types nothing
  live "$id" busy 'hub:@3.%5'
  aged 40
  : > "$HOME/tmux.calls"
  run "$SH" run
  assert_success
  assert_output --partial "the human is talking to pass ${id:0:8} (busy, 40m): no new pass"
  assert_equal "$(pass_id)" "$id"
  run grep -cE 'new-window|respawn-pane|send-keys|kill-' "$HOME/tmux.calls"
  assert_output 0
  # idle and young: still theirs
  live "$id" idle 'hub:@3.%5'
  aged 10
  run "$SH" run
  assert_output --partial "the human is talking to pass ${id:0:8} (idle, 10m): no new pass"
  assert_equal "$(pass_id)" "$id"
  # Negative control: idle past the limit, it is replaced in its own pane, never a new window.
  echo '- told the human why agent-47 waits' >> "$FLEET_SHEPHERD_DIR/log.md"
  aged 31
  run "$SH" run
  assert_success
  new="$(pass_id)"
  [ "$new" != "$id" ]
  grep -qxF -- "-L hub respawn-pane -k -t %5 -c $HOME/.dotfiles bash $(printf %q "$FLEET_SHEPHERD_DIR/.pass.sh")" "$HOME/tmux.calls"
  run grep -cE 'new-window|send-keys -t %5 -l|rename-window|kill-' "$HOME/tmux.calls"
  assert_output 0
  assert_equal "$(cut -f4 "$FLEET_SHEPHERD_DIR/.pass")" %5
  assert_equal "$(outcome)" WORKED
  local hand="$FLEET_SHEPHERD_DIR/.handover-$new"
  run prompt
  assert_line "Handover: $hand"
  run cat "$hand"
  assert_line "# Pass ${id:0:8}"
  assert_line 'why is agent-47 stalled?'
  assert_line 'it waits on CI'
  assert_line 'and the NEEDS rows?'
  refute_output --partial 'looking at it'
  refute_output --partial '/fleet-lead pass'
  refute_output --partial 'swept the fleet'
  # The next pass nobody talked to hands nothing on, and the handover file goes with its pass.
  live "$new" idle 'hub:@3.%5'
  echo '- answered the human' >> "$FLEET_SHEPHERD_DIR/log.md"
  run "$SH" run
  assert_success
  run prompt
  refute_output --partial Handover
  [ ! -e "$hand" ] || fail "the handover file outlived its pass"
}

@test "a pass nobody talked to hands nothing over; its own prompt is not the human, and a later turn is" {
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id; id="$(pass_id)"
  said "$id" human "$(ago 2)" '/fleet-lead pass'
  said "$id" assistant "$(ago 1)" 'swept the fleet'
  live "$id" idle
  run "$SH" run
  run prompt
  refute_output --partial Handover
  # Negative control: the human reached the next pass, which is idle past the limit, so it hands over.
  id="$(pass_id)"
  said "$id" human "$(ago 2)" '/fleet-lead pass'
  said "$id" human "$(( $(date +%s) - 5 ))" 'are you there?'
  live "$id" idle
  aged 31
  run "$SH" run
  run prompt
  assert_line --partial 'Handover: '
  run cat "$FLEET_SHEPHERD_DIR/.handover-$(pass_id)"
  assert_line 'are you there?'
}

@test "a pass with only its own prompt is not talked to, even just after local midnight" {
  # `date -d ""` is midnight today, so an empty last human turn once read as the human talking.
  local s=$(( $(date -u +%s) % 86400 - 60 ))
  (( s >= 0 )) || s=$(( s + 86400 ))
  export TZ="TST+$(( s / 3600 )):$(( s % 3600 / 60 )):$(( s % 60 ))"
  [ "$(date +%H:%M)" = 00:01 ] || fail "TZ pin missed: $(date)"
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local id; id="$(pass_id)"
  said "$id" human "$(ago 4)" '/fleet-lead pass'
  live "$id" busy
  run "$SH" run
  assert_output --partial 'nobody is talking to it: no new pass'
}

@test "the pass launcher carries the conf's budget caps, so agentctl-run in the pane holds it to them, not the default" {
  doc "[$(row a STALLED false false)]"
  BUDGET_CALL_USD=5 BUDGET_DAY_USD=100 MAX_CALLS_HOUR=8 run "$SH" run
  assert_success
  grep -qxF 'export BUDGET_DAY_USD=100' "$FLEET_SHEPHERD_DIR/.pass.sh"
  grep -qxF 'export BUDGET_CALL_USD=5' "$FLEET_SHEPHERD_DIR/.pass.sh"
  grep -qxF 'export MAX_CALLS_HOUR=8' "$FLEET_SHEPHERD_DIR/.pass.sh"
}

@test "the pass launcher carries the runner's live ssh agent, so a pass reaches a fleet worker whatever the hub session's environment holds" {
  doc "[$(row a STALLED false false)]"
  local sock="$BATS_TEST_TMPDIR/agent.sock"
  python3 -c 'import socket, sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$sock"
  SSH_AUTH_SOCK="$sock" run "$SH" run
  assert_success
  grep -qxF "export SSH_AUTH_SOCK=$(printf %q "$sock")" "$FLEET_SHEPHERD_DIR/.pass.sh"
  # negative controls: no agent, or a dead one, writes no export over the pane's own
  local dead
  for dead in "" "$BATS_TEST_TMPDIR/gone.sock"; do
    rm -f "$FLEET_SHEPHERD_DIR/.pass.sh" "$FLEET_SHEPHERD_DIR/.pass"
    SSH_AUTH_SOCK="$dead" "$SH" run
    [ -f "$FLEET_SHEPHERD_DIR/.pass.sh" ]
    ! grep -q 'SSH_AUTH_SOCK' "$FLEET_SHEPHERD_DIR/.pass.sh" || fail "a ${dead:-missing} agent was exported"
  done
}

@test "a pass starts on the account claude-acct room names; with none it starts on the best one and pages once, at normal, naming it" {
  doc "[$(row a STALLED false false)]"
  STUB_ROOM="$HOME/.claude-acct3" run "$SH" run
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  assert_equal "$(tail -n 1 "$HOME/run.env")" "holder=runner account=$HOME/.claude-acct3"
  # the main account: room says so with an empty line, and no config dir is set
  # a fresh due line each run, and the last pass given nothing: replacing it is NOOP, not STALLED
  idle_pass; doc "[$(row b STALLED false false)]"
  STUB_ROOM='' run "$SH" run
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  assert_equal "$(tail -n 1 "$HOME/run.env")" 'holder=runner account=default'
  [ ! -e "$HOME/pages" ]
  # no room anywhere is not a skip: the pass runs, and the human hears about it once
  idle_pass; doc "[$(row c STALLED false false)]"
  STUB_NO_ROOM=1 run "$SH" run
  assert_success
  assert_equal "$(starts)" 3
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  assert_equal "$(tail -n 1 "$HOME/run.env")" "holder=runner account=$HOME/.claude-best"
  idle_pass; doc "[$(row d STALLED false false)]"
  STUB_NO_ROOM=1 run "$SH" run
  assert_equal "$(starts)" 4
  assert_equal "$(grep -c 'alt is the closest' "$HOME/pages")" 1
  # the pass carries on as before, so it is normal, not high, and it says which account and how far
  local page='Passes keep running on the closest account and dispatch starts nothing new. No account has room; alt is the closest, 1 point over its weekly pace (15% used, 9% of its week gone, 5 points of slack), runs out Mon 10:40 at this rate.'
  assert_equal "$(cat "$HOME/pages")" "-p normal -t No account has room for new starts $page"
  # the page channel's budgets from this repo; the prose checker is the private de-ai-writing one
  echo 'raise SystemExit(0)' > "$HOME/prose-check"
  COMMS_CHANNELS="$REPO_ROOT/.config/comms-lint/channels.toml" COMMS_PROSE_CHECK="$HOME/prose-check" \
    run "$REPO_ROOT/.local/bin/comms-lint" --channel page --priority normal --title 'No account has room for new starts' - <<<"$page"
  assert_success
  # a room with nothing to say still pages a whole sentence
  rm -f "$HOME/pages" "$FLEET_SHEPHERD_DIR/.noroom"
  idle_pass; doc "[$(row e STALLED false false)]"
  STUB_NO_ROOM=1 STUB_ROOM_QUIET=1 run "$SH" run
  assert_equal "$(cat "$HOME/pages")" '-p normal -t No account has room for new starts Passes keep running on the closest account and dispatch starts nothing new.'
  # room came back: the next time none has any is news again
  run "$SH" run
  STUB_NO_ROOM=1 run "$SH" run
  assert_equal "$(grep -c 'alt is the closest' "$HOME/pages")" 1
}

@test "a pass that cannot start in tmux is FAILED and leaves no pass behind; the next run starts one" {
  doc "[$(row a STALLED false false)]"
  STUB_TMUX_FAIL='new-window' run "$SH" run
  assert_failure
  assert_equal "$(outcome)" FAILED
  [ ! -e "$FLEET_SHEPHERD_DIR/.pass" ]
  run compgen -G "$FLEET_SHEPHERD_DIR/.proof-*"
  assert_failure
  run "$SH" run
  assert_success
  [ -e "$FLEET_SHEPHERD_DIR/.pass" ]
}

@test "passes lists the pass running now, then the scored ones newest first; open goes to its pane, never starts one" {
  stub fleet-dispatch 'echo "$*" >> "$HOME/dispatch.calls"'
  run "$SH" passes
  assert_success
  assert_output --partial 'no passes yet'
  STUB_TMUX_FAIL='has-session' run "$SH" open
  assert_failure 2
  assert_output --partial 'no pass running'
  doc "[$(row a STALLED false false)]"
  "$SH" run
  local first; first="$(pass_id)"
  echo "- moved" >> "$FLEET_SHEPHERD_DIR/log.md"
  "$SH" run
  local id; id="$(pass_id)"
  run "$SH" passes
  assert_line --index 0 --regexp "^[0-9-]+ [0-9:]+	$id	now	1 due, gone$"
  assert_line --index 1 --regexp "	$first	WORKED	"
  # the pane there, in a window a resume named and another session: open goes to it, outside tmux
  STUB_PANES='%9\tdotfiles\t1\tcbf1b878\t0\n' TMUX='' run "$SH" open
  assert_success
  grep -qxF -- '-L hub attach -t =dotfiles:1' "$HOME/tmux.calls"
  # no pane left: open goes to the pass session, and starts or resumes nothing
  : > "$HOME/tmux.calls"
  TMUX='' run "$SH" open
  assert_success
  grep -qxF -- '-L hub attach -t =hub:' "$HOME/tmux.calls"
  # and to the pass window when hub has one
  STUB_PANE='hub\nshepherd\n' TMUX='' run "$SH" open
  assert_success
  grep -qxF -- '-L hub attach -t =hub:shepherd' "$HOME/tmux.calls"
  [ ! -e "$HOME/dispatch.calls" ] || fail "open started a session: $(cat "$HOME/dispatch.calls")"
  run grep -cE 'new-window|new-session|respawn-pane' "$HOME/tmux.calls"
  assert_output 0
}

@test "a lease taken outside claude does not stand the runner down, and the lease moves to the new pass" {
  doc "[$(row a STALLED false false)]"
  "$SH" lease
  assert_equal "$(cut -d' ' -f1,3 "$FLEET_SHEPHERD_DIR/.lease")" 'interactive -'
  run "$SH" run
  assert_success
  assert_equal "$(starts)" 1
  assert_equal "$(cut -d' ' -f1,3 "$FLEET_SHEPHERD_DIR/.lease")" "runner $(pass_id)"
}

@test "log - writes one stamped line per stdin line, in one call" {
  echo "earlier" > "$FLEET_SHEPHERD_DIR/log.md"
  run "$SH" log - <<<$'nudged a\n\nskipped b: waits on CI'
  assert_success
  run cat "$FLEET_SHEPHERD_DIR/log.md"
  assert_line --index 1 --regexp '^- [0-9]{2}:[0-9]{2} UTC [0-9-]+: nudged a$'
  assert_line --index 2 --regexp ': skipped b: waits on CI$'
  [ "$(wc -l < "$FLEET_SHEPHERD_DIR/log.md")" -eq 3 ]
}

@test "log stamps each entry with the clock's time and appends to the rundown" {
  # 2026-10-28: a model-typed ledger carried "00:55 UTC 10-29" at a real 23:44 UTC 10-28.
  stub date 'case "$*" in *%F*) echo "2026-10-28 23:44 UTC" ;; *) echo "23:44 UTC 10-28" ;; esac'
  echo "earlier pass" > "$FLEET_SHEPHERD_DIR/log.md"
  run "$SH" log --heading shepherd
  assert_success
  run "$SH" log "GO agent-25: one run of its class"
  assert_success
  run cat "$FLEET_SHEPHERD_DIR/log.md"
  assert_output "earlier pass

## 2026-10-28 23:44 UTC shepherd
- 23:44 UTC 10-28: GO agent-25: one run of its class"
}

@test "log refuses an empty entry" {
  run "$SH" log
  assert_failure
  run "$SH" log --heading
  assert_failure
  [ ! -e "$FLEET_SHEPHERD_DIR/log.md" ]
}

@test "log --rundown keeps each rundown as its own record and points at it from the log" {
  stub date 'case "$*" in *%F*) echo "2026-11-03 19:05 UTC" ;; *) echo "19:05 UTC 11-03" ;; esac'
  run "$SH" log --rundown "what is agent-48 doing" <<< "agent-48 is on enemies-throw-real, PR #1680 red on PlayMode."
  assert_success
  assert_output "$FLEET_SHEPHERD_DIR/rundowns/2026-11-03T1905Z.md"
  run "$SH" log --rundown "fleet at 19:05" <<< "3 working, 1 needs you."
  assert_success
  assert_output "$FLEET_SHEPHERD_DIR/rundowns/2026-11-03T1905Z-2.md"
  run cat "$FLEET_SHEPHERD_DIR/rundowns/2026-11-03T1905Z.md"
  assert_output "# what is agent-48 doing

2026-11-03 19:05 UTC

## Your requests

- ci-cleanup, 1 of 3

agent-48 is on enemies-throw-real, PR #1680 red on PlayMode."
  run cat "$FLEET_SHEPHERD_DIR/log.md"
  assert_output "- 19:05 UTC 11-03: rundown: what is agent-48 doing (rundowns/2026-11-03T1905Z.md)
- 19:05 UTC 11-03: rundown: fleet at 19:05 (rundowns/2026-11-03T1905Z-2.md)"
}

@test "log --rundown keeps the record and says so when the requests cannot be read" {
  export STUB_BENCH_FAIL=1
  run "$SH" log --rundown "fleet" <<< "3 working."
  assert_success
  run cat "$output"
  assert_output --partial "## Your requests"
  assert_output --partial "Unreadable, so this record does not say what the human is waiting on"
  assert_output --partial "3 working."
}

@test "log --rundown refuses a missing title or an empty body and writes nothing" {
  run "$SH" log --rundown <<< "a body"
  assert_failure
  run "$SH" log --rundown "a title" <<< "   "
  assert_failure
  [ ! -e "$FLEET_SHEPHERD_DIR/log.md" ]
  [ -z "$(ls -A "$FLEET_SHEPHERD_DIR/rundowns" 2>/dev/null)" ]
}

# The 2026-10-29 walk, as `fleet-assess --blocked` prints it (tab-separated).
WALK='3546209\t7\t38m\tbfs\tclaude\tunity-core-playground-agent-28\tunity-core-playground-agent-28\twait_for_response\t/mnt/nas/private/immich/upload/thumbs\tbfs -S dfs / -name CutscenePlayer.cs\n'

@test "a process blocked on I/O in two passes in a row is due, and the pass is told which" {
  doc "[$(row d WORKING false false)]"
  export STUB_BLOCKED="$WALK"
  run "$SH" run
  refute_output --partial 'blocked:'
  touch -d '12 minutes ago' "$FLEET_SHEPHERD_DIR/.blocked"
  run "$SH" run
  assert_output --partial 'blocked: pid 3546209 bfs, 7 threads on I/O at two samples 12m apart, claude session unity-core-playground-agent-28'
  refute_output --partial '38m'
  grep -q 'open /mnt/nas/private/immich/upload/thumbs' "$FLEET_SHEPHERD_DIR/.pass.sh"
}

@test "a daemon up for hours caught in D at two samples reads the sample gap, not its age" {
  doc "[$(row d WORKING false false)]"
  export STUB_BLOCKED='1038\t1\t1092m\tananicy-cpp\tother\t-\t-\tfuse_dir_open\t-\tananicy-cpp\n'
  run "$SH" run
  touch -d '10 minutes ago' "$FLEET_SHEPHERD_DIR/.blocked"
  run "$SH" run
  assert_output --partial 'blocked: pid 1038 ananicy-cpp, 1 threads on I/O at two samples 10m apart'
  refute_output --partial '1092m'
}

@test "a process blocked in one pass only is not due" {
  doc "[$(row d WORKING false false)]"
  STUB_BLOCKED='4100000\t1\t5m\tUnity\tclaude\ts\tw\t-\t/usr/share/fonts/x.ttf\tUnity\n' run "$SH" run
  STUB_BLOCKED="$WALK" run "$SH" run
  refute_output --partial 'blocked:'
  run "$SH" due
  assert_failure 1
}

@test "infra reads the k3s components live: a red node, unreadable and missing report; green and a watch-only red do not (ar-1608)" {
  run "$SH" infra
  assert_failure
  assert_output ''
  # 2026-11: a trivy-criticals or cluster-janitor watch alone held cluster work as "k3s domain red"
  STUB_K3S='[{"metric":{"component":"watches"},"value":[0,"2"]},{"metric":{"component":"nodes"},"value":[0,"0"]}]' run "$SH" infra
  assert_failure
  assert_output ''
  STUB_K3S='[{"metric":{"component":"watches"},"value":[0,"2"]},{"metric":{"component":"nodes"},"value":[0,"1"]}]' run "$SH" infra
  assert_success
  assert_output 'infra: k3s nodes red'
  # any other component holds only when down (2), not on a warn (1)
  STUB_K3S='[{"metric":{"component":"nodes"},"value":[0,"0"]},{"metric":{"component":"etcd"},"value":[0,"1"]}]' run "$SH" infra
  assert_failure
  assert_output ''
  STUB_K3S='[{"metric":{"component":"nodes"},"value":[0,"1"]},{"metric":{"component":"etcd"},"value":[0,"2"]}]' run "$SH" infra
  assert_success
  assert_output 'infra: k3s etcd, nodes red'
  STUB_PROM_FAIL=1 run "$SH" infra
  assert_success
  assert_output 'infra: Prometheus not answering'
  STUB_K3S='[]' run "$SH" infra
  assert_success
  assert_output 'infra: no k3s component series'
  # only the watches series answering is no node reading either
  STUB_K3S='[{"metric":{"component":"watches"},"value":[0,"0"]}]' run "$SH" infra
  assert_success
  assert_output 'infra: no k3s component series'
}

@test "a watch with a live red item raises no line; a tag that only contains red still does" {
  doc "[$(row a STALLED false false)]"
  stub agent-queue 'printf "%s\n" "{\"tags\":\"red cause:ab\",\"task\":\"check(watch): home-k3s-node-disk tripped since x\"}" "{\"tags\":\"reddish\",\"task\":\"check(watch): queue-starved tripped since x\"}"'
  export STUB_TRIPPED='home-k3s-node-disk\turgent\nqueue-starved\thigh\n' STUB_K3S='[]'
  run "$SH" run
  refute_output --partial 'watch: home-k3s-node-disk'
  assert_output --partial 'watch: queue-starved tripped (high)'
}

@test "an ERROR watch raises no tripped line; a TRIP one in the same three-column output still does (ar-3570)" {
  doc "[$(row a STALLED false false)]"
  stub agent-queue 'true'
  export STUB_TRIPPED='probe-broken\turgent\tERROR\nqueue-starved\thigh\tTRIP\n' STUB_K3S='[]'
  run "$SH" run
  refute_output --partial 'watch: probe-broken'
  assert_output --partial 'watch: queue-starved tripped (high)'
}

@test "a normal or low trip raises no line (its triage item or the human sheet owns it); a held red item owns nothing" {
  doc "[$(row a STALLED false false)]"
  stub agent-queue 'printf "%s\n" "{\"tags\":\"red watch cause:ab\",\"state\":\"queued\",\"hold\":\"after x\",\"task\":\"check(watch): home-k3s-node-disk tripped since x\"}"'
  export STUB_TRIPPED='home-k3s-node-disk\turgent\nfleet-thermal\tlow\nneptune-health\tnormal\n' STUB_K3S='[]'
  run "$SH" run
  assert_output --partial 'watch: home-k3s-node-disk tripped (urgent)'
  refute_output --partial 'watch: fleet-thermal'
  refute_output --partial 'watch: neptune-health'
}

@test "a watch with an unexpired quarantine raises no line; one the quarantine does not name still does (ar-4585)" {
  doc "[$(row a STALLED false false)]"
  export STUB_TRIPPED='fleet-budget-pace\thigh\nqueue-starved\thigh\nhome-k3s-node-disk\turgent\n' STUB_K3S='[]'
  export STUB_QUARANTINED='fleet-budget-pace\t2026-11-28T00:00:00-08:00\task:fQgFbo\tthe cap stands\nalert:dc9f31da\t2026-11-23T02:00:00.000Z\tar-4229\tsilence\n'
  run "$SH" run
  refute_output --partial 'watch: fleet-budget-pace'
  assert_output --partial 'watch: queue-starved tripped (high)'
  assert_output --partial 'watch: home-k3s-node-disk tripped (urgent)'
}

@test "a high or urgent trip and a red cluster lead the due lines, ahead of sessions" {
  doc "[$(row a STALLED false false)]"
  export STUB_TRIPPED='home-k3s-node-disk\turgent\nqueue-starved\thigh\n' STUB_K3S='[{"metric":{"component":"nodes"},"value":[0,"1"]}]'
  run "$SH" run
  assert_output --partial $': due\ninfra: k3s nodes red\nwatch: home-k3s-node-disk tripped (urgent)\nwatch: queue-starved tripped (high)\nnudge STALLED: a'
  refute_output --partial 'unbound variable'
  grep -q 'watch: queue-starved tripped (high)' "$FLEET_SHEPHERD_DIR/.pass.sh"
}

@test "debounce: a line left unhandled is as urgent as the line itself, so an owed red does not wait" {
  export FLEET_SHEPHERD_DEBOUNCE_MIN=30 STUB_TRIPPED='queue-starved\thigh\n'
  doc "[$(row d WORKING false false)]"
  "$SH" run >/dev/null
  live "$(pass_id)" idle
  local id; id="$(pass_id)"
  run "$SH" run
  assert_output --partial 'unhandled: watch: queue-starved tripped (high)'
  assert_output --partial 'started pass'
  [ "$(pass_id)" != "$id" ]
  assert_equal "$(cut -f2 "$FLEET_SHEPHERD_DIR/.unhandled")" 1
}

@test "a standing trip stays due until a pass answers it; a skip lasts while it trips, and a new trip is news" {
  doc "[$(row d WORKING false false)]"
  export STUB_TRIPPED='queue-starved\thigh\n'
  run checked
  assert_output 'watch: queue-starved tripped (high)'
  # Negative control: a pass that only reported it still owes it.
  run checked
  assert_output 'unhandled: watch: queue-starved tripped (high)'
  "$SH" skip 'unhandled: watch: queue-starved tripped (high)' 'started the head item by hand; gate fix in #795'
  run checked
  assert_failure 1
  STUB_TRIPPED='' run checked
  assert_failure 1
  run checked
  assert_output 'watch: queue-starved tripped (high)'
}

@test "a failed pass leaves the trip due, so the next pass reports it" {
  doc "[$(row d WORKING false false)]"
  export STUB_TRIPPED='home-k3s-node-disk\turgent\n'
  "$SH" run
  run "$SH" run
  assert_output --partial 'watch: home-k3s-node-disk tripped (urgent)'
}

@test "a line owed for an hour pages the human high once; a fresh owed line and a skipped one do not" {
  doc "[$(row d WORKING false false)]"
  export STUB_TRIPPED='queue-starved\thigh\n'
  "$SH" check >/dev/null
  "$SH" check >/dev/null                      # owed, but only just
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
  # due for an hour is not owed for an hour: the clock starts when a pass was handed the line
  sed -i 's/\t[0-9]*\t/\t1000\t/' "$FLEET_SHEPHERD_DIR/.due"
  "$SH" check >/dev/null
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
  sed -i 's/\t[0-9]*$/\t1000/' "$FLEET_SHEPHERD_DIR/.handed"
  "$SH" check >/dev/null
  run cat "$HOME/pages"
  assert_output --partial '-p high -t shepherd unhandled'
  assert_output --partial 'watch: queue-starved tripped (high)'
  sed -i 's/\t[0-9]*$/\t1000/' "$FLEET_SHEPHERD_DIR/.handed"
  "$SH" check >/dev/null
  assert_equal "$(grep -c unhandled "$HOME/pages")" 1
  # once it stops being due the page is spent, so the next hour-long miss pages again
  STUB_TRIPPED='' "$SH" check || true
  run cat "$FLEET_SHEPHERD_DIR/.paged"
  assert_output ''
}

@test "an unhandled session line's page points at the session; a line with no session points nowhere" {
  doc "[$(row hub/demo-agent-1:2 NEEDS false false)]"
  export STUB_TRIPPED='queue-starved\thigh\n'
  "$SH" check >/dev/null
  "$SH" check >/dev/null
  sed -i 's/\t[0-9]*$/\t1000/' "$FLEET_SHEPHERD_DIR/.handed"
  "$SH" check >/dev/null
  run grep 'escalate NEEDS' "$HOME/pages"
  assert_output --partial '-p high -t shepherd -r tmux:hub/demo-agent-1:2 unhandled'
  run grep 'queue-starved' "$HOME/pages"
  refute_output --partial ' -r '
}

# finding <rule> <scope> <class> <epoch> <episode>: one row of `fleet-bench findings --json`
finding() {
  jq -cn --arg r "$1" --arg s "$2" --arg c "$3" --argjson t "$4" --argjson e "$5" \
    '{rule:$r, scope:$s, decision_class:$c, epoch:$t, episode:$e, conclusion:"c-\($r)", cost:"", fact:"\($r) \($s) @\($e)"}'
}

@test "a finding seen on two samples is due and leads the sessions, with the exact ledger call" {
  doc "[$(row a STALLED false false)]"
  export STUB_FINDINGS="$(finding starved pool:unity human 200 100)\n"
  run "$SH" due
  assert_success
  assert_line --index 0 'finding human: starved pool:unity: c-starved; then: fleet-sessions escalate finding-starved-pool:unity "starved pool:unity @100 human"'
  assert_line --index 1 'nudge STALLED: a f-a'
}

@test "a finding on one sample, and a report-class finding, are not due" {
  doc "[]"
  export STUB_FINDINGS="$(finding throughput-drop repo human 100 100)\n$(finding host-overload mac report 200 100)\n"
  run "$SH" due
  assert_failure
  assert_output ''
}

@test "a recorded finding is not due again, until it is promoted or recurs" {
  doc "[]"
  printf 'escalated: starved pool @100 shepherd\n' > "$FLEET_SHEPHERD_DIR/finding-starved-pool"
  STUB_FINDINGS="$(finding starved pool shepherd 200 100)\n" run "$SH" due
  assert_failure
  STUB_FINDINGS="$(finding starved pool human 300 100)\n" run "$SH" due
  assert_output --partial 'finding human: starved pool'
  STUB_FINDINGS="$(finding starved pool shepherd 900 800)\n" run "$SH" due
  assert_output --partial 'finding shepherd: starved pool'
}

@test "findings that cannot be read say so, instead of reading as none" {
  doc "[]"
  STUB_BENCH_FAIL=1 STUB_IMPROVE='{"kpi":"revert_rate","value":0.25,"threshold":0.1,"bound":"max","last":null}' run "$SH" due
  assert_success
  assert_output --partial 'fleet-bench findings unreadable'
  refute_output --partial 'improve:'
}

@test "the KPI improve picks is one line after the sessions, with no value in it, so its key holds while the number moves" {
  doc "[$(row a STALLED false false)]"
  STUB_IMPROVE='{"kpi":"revert_rate","value":0.25,"threshold":0.1,"bound":"max","last":null}' run "$SH" due
  assert_success
  assert_line --index 0 'nudge STALLED: a f-a'
  assert_line --index 1 'improve: revert_rate past max 0.1, no live row; then: fleet-triage improve file revert_rate "<defined fix>", or claim revert_rate <id> when a row or plan already owns it'
  local first="$output"
  STUB_IMPROVE='{"kpi":"revert_rate","value":0.4,"threshold":0.1,"bound":"max","last":null}' run "$SH" due
  assert_equal "$output" "$first"
  # the row that did not move it is named
  STUB_IMPROVE='{"kpi":"revert_rate","value":0.25,"threshold":0.1,"bound":"max","last":{"subject":"ar-139","verdict":"flat"}}' run "$SH" due
  assert_line --index 1 --partial 'improve: revert_rate past max 0.1, no live row, last ar-139 flat; then:'
  # Negative control: nothing due from improve (exit 1) is no line.
  doc "[]"
  run "$SH" due
  assert_failure
  refute_output --partial 'improve:'
}

@test "an improve line is fleet-lead's own: it loads no role skill" {
  doc "[]"
  STUB_IMPROVE='{"kpi":"revert_rate","value":0.25,"threshold":0.1,"bound":"max","last":null}' run "$SH" run
  run prompt
  assert_line 'Roles due: none'
  assert_output --partial 'improve: revert_rate past max 0.1'
}

# phase <sid> <reason> <phase_min> <age_min> [done/total] [bucket] [activity] [runner] [work_min]: a state row
# (WORKING, work_min worked, default all of its age,
# activity the reason's first word, unless given) and its `fleet-bench eta --json` row
phase() {
  local d="${5:-1/4}"
  jq -cn --arg s "$1" --arg r "$2" --arg b "${6:-WORKING}" --arg a "${7:-${2%% *}}" \
    --arg pr "${8:-}" --argjson w "${9:-$4}" \
    '{target:"t-\($s)", session_id:$s, bucket:$b, reason:$r, activity:$a, nudged:false,
    escalated:false, labels:[], next_phase:"P2 the thing", fact:"f", idle_min:0, active_min:$w,
    phases:[{state:"open", name:"P2 the held item"}], phase_runner:(if $pr == "" then null else $pr end)}' >> "$HOME/rows"
  jq -cn --arg s "$1" --argjson m "$3" --argjson a "$4" --argjson d "${d%/*}" --argjson n "${d#*/}" \
    '{target:"t-\($s)", session_id:$s, phases_done:$d, phases_total:$n, finished:false, phase_min:$m,
      phase_since_epoch:(now - $a * 60 - 30 | floor), phase_active_base:0, basis:"b"}' >> "$HOME/eta"
}
# verdicts: put fleet-sessions' own overdue_of verdict on each session of the state doc, from its rows
# as they stand and $HOME/eta, as write_state does; the shepherd reads only the verdict.
verdicts() {
  jq -c '.sessions[]' "$FLEET_STATE_FILE" > "$HOME/vrows"
  (source "$REPO_ROOT/.local/bin/fleet-sessions" && overdue_of "$(date +%s)" "$HOME/vrows" "$HOME/eta") > "$HOME/od"
  jq --slurpfile od "$HOME/od" '.sessions |= map(.overdue = ($od[0][.session_id] // null))' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
}
phases_doc() { doc "$(jq -s . "$HOME/rows")"; verdicts; }

@test "a WORKING phase open twice its estimate and the floor is overdue, with the exact ledger call" {
  phase s1 shell 40 81
  phase s2 'idle 3m' 40 79                # under 2x its estimate
  phase s3 shell 20 59                    # 2x is 40m, but the floor is 60m
  phase s4 busy 40 500                    # mid-turn: a message would only queue
  phase s5 shell 40 500 4/4               # every box ticked: DONE's to say, not overdue's
  phases_doc
  run "$SH" due
  assert_success
  assert_line "overdue: t-s1 phase 2/4 'P2 the thing' open 81m, expected 40m (b); then: fleet-sessions mark s1 \"overdue phase 2/4\""
  refute_output --partial t-s2
  refute_output --partial t-s3
  refute_output --partial t-s4
  refute_output --partial t-s5
}

@test "an overdue phase on a fleet worker's session ends in the say call that marks its phase key (ar-3987)" {
  phase s1 shell 40 81
  phases_doc
  jq '.sessions[0] += {target:"razer-laptop@lab/t-s1:1", host:"razer-laptop", pane:"%5"}' "$FLEET_STATE_FILE" > "$HOME/d" && mv "$HOME/d" "$FLEET_STATE_FILE"
  run "$SH" due
  assert_success
  assert_line "overdue: razer-laptop@lab/t-s1:1 [%5] phase 2/4 'P2 the thing' open 81m, expected 40m (b); then: fleet-shepherd say razer-laptop@lab/%5 --fact \"overdue phase 2/4\" \"<the nudge>\""
}

@test "an overdue line names the session running the open phase's item, once, not every session on the plan (ar-1497)" {
  phase s1 shell 40 81 1/4 WORKING shell t-s2   # plan owner: P2 is an item running in s2
  phase s3 shell 40 81 1/4 WORKING shell t-s2   # a second session on the same plan file
  phase s2 shell 40 10 1/1 WORKING shell "" 90   # the runner: its own phase is young, its session 90m of work
  phase s4 shell 40 81 1/4 WORKING shell t-gone # a stale session: on the item, no row at all: the plan row keeps its line
  phase s5 shell 40 81 1/4 WORKING shell t-s5   # it runs its own phase: unchanged
  phase s6 shell 40 81 1/4 WORKING shell t-s7   # the runner is mid-turn: left to finish, nobody named
  phase s7 busy 40 10 1/1
  phases_doc
  run "$SH" due
  assert_success
  assert_line "overdue: t-s2 phase 2/4 'P2 the held item' open 81m, expected 40m (b); then: fleet-sessions mark s2 \"overdue phase 2/4\""
  assert_line "overdue: t-s5 phase 2/4 'P2 the thing' open 81m, expected 40m (b); then: fleet-sessions mark s5 \"overdue phase 2/4\""
  refute_output --partial t-s1
  refute_output --partial t-s3
  assert_line "overdue: t-s4 phase 2/4 'P2 the thing' open 81m, expected 40m (b); then: fleet-sessions mark s4 \"overdue phase 2/4\""
  refute_output --partial t-s6
  refute_output --partial t-s7
  [ "$(grep -c '^overdue: ' <<<"$output")" = 3 ]
}

@test "a NEEDS session carrying on past its ask keeps the overdue check; a plain or busy one does not" {
  phase s1 '1 pending ask(s), carrying on' 40 81 1/4 NEEDS shell
  phase s2 '1 pending ask(s)' 40 81 1/4 NEEDS idle                  # its turn ended on the question
  phase s3 '1 pending ask(s), carrying on' 40 81 1/4 NEEDS busy     # mid-turn: a message would only queue
  phases_doc
  run "$SH" due
  assert_success
  assert_line "overdue: t-s1 phase 2/4 'P2 the thing' open 81m, expected 40m (b); then: fleet-sessions mark s1 \"overdue phase 2/4\""
  refute_output --partial 'overdue: t-s2'
  refute_output --partial 'overdue: t-s3'
}

@test "a session waiting its landing turn is not overdue, and a long wait is one landing line per project (ar-2525)" {
  # 2026-11-15 unity-core-playground-agent-3: #2726 green, its gate-and-land.sh 3.5h in the landing-slot
  # queue behind #2733, read as a WORKING shell and nudged overdue.
  phase s1 shell 40 500                                   # queue gates (open_job queue) in one project
  phase s2 shell 40 500
  phase s3 shell 40 500                                   # control: a queue gate with no measured wait (a remote host) keeps the overdue check
  phase s4 shell 40 500                                   # control: a plain shell is still overdue
  phase s5 shell 40 30 1/4 WORKING shell                  # a short queue wait in another project
  phase s6 'PR #7 waiting on the landing queue' 40 500    # control: a labelled PR with no gate driving it
  phase s7 shell 40 500                                   # a manual session is the human's, however long its wait
  phases_doc
  jq '.sessions |= map(if .session_id == "s1" then . + {open_job:"queue", project:"ucp", pr:"2726", pane:"%12", wait_min:210, landing_queue:12}
      elif .session_id == "s2" then . + {open_job:"queue", project:"ucp", wait_min:40, landing_queue:11}
      elif .session_id == "s3" then . + {open_job:"queue", project:"ucp"}
      elif .session_id == "s5" then . + {open_job:"queue", project:"dot", wait_min:30}
      elif .session_id == "s6" then . + {project:"ucp", landing_queue:11}
      elif .session_id == "s7" then . + {open_job:"queue", project:"ucp", wait_min:500, labels:["manual"]} else . end)' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  verdicts
  run "$SH" due
  assert_success
  refute_output --partial 'overdue: t-s1'
  refute_output --partial 'overdue: t-s2'
  assert_line --partial 'overdue: t-s3 phase 2/4'
  assert_line --partial 'overdue: t-s4 phase 2/4'
  assert_line --partial 'overdue: t-s6 phase 2/4'
  assert_line 'landing: ucp longest wait t-s1 [%12] PR #2726 210m, 2 waiting their landing turn, 12 PRs in the landing queue; then: read what holds the landing slot and its session; when it is moving, fleet-shepherd skip this line naming it'
  refute_output --partial 'landing: dot'
  # the line routes to the shepherd, and keeps its identity while the wait and the queue move
  run "$SH" route "landing: ucp longest wait t-s1 [%12] PR #2726 210m, 3 waiting"
  assert_output --partial shepherd
  FLEET_SHEPHERD_LANDING_WAIT_MIN=20 run "$SH" due
  assert_line --partial 'landing: dot longest wait t-s5 30m, 1 waiting their landing turn; then:'
  "$SH" check >/dev/null
  jq '.sessions |= map(if .session_id == "s1" then .wait_min = 270 else . end | if .landing_queue then .landing_queue = 9 else . end | select(.session_id != "s2"))' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run checked
  assert_line 'unhandled: landing: ucp longest wait t-s1 [%12] PR #2726 270m, 1 waiting their landing turn, 9 PRs in the landing queue; then: read what holds the landing slot and its session; when it is moving, fleet-shepherd skip this line naming it'
  # skipped, the line stays quiet when a new session becomes the longest waiter: the queue is the fact
  "$SH" skip 'landing: ucp longest wait t-s1 [%12] PR #2726 270m, 1 waiting their landing turn' 'slot holder moving'
  jq '.sessions |= map(select(.session_id != "s1") | if .session_id == "s7" then .labels = [] | .pr = "2731" else . end)' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run "$SH" due
  assert_line --partial 'landing: ucp longest wait t-s7 PR #2731 500m'
  run checked
  refute_output --partial 'landing: ucp'
}

@test "a landing line names the repo and PR of the gate waited on, not the session's own PR (ar-4303)" {
  # 2026-11-21 lab/dotfiles-agent-24 read 'PR #2492 165m' for dotfiles #2492 (merged) while its wait was a lander on unity-core-playground #2492.
  phase s1 shell 40 500
  phase s2 shell 40 500
  phase s3 shell 40 500
  phases_doc
  jq '.sessions |= map(if .session_id == "s1" then . + {open_job:"queue", project:"dot", pr:"2492", wait_min:165, wait_repo:"o/ucp", wait_pr:"2492"}
      elif .session_id == "s2" then . + {open_job:"queue", project:"dot2", pr:"7", wait_min:165, wait_repo:"o/ucp"}
      elif .session_id == "s3" then . + {open_job:"queue", project:"dot3", pr:"9", wait_min:165, wait_pr:"12"} else . end)' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  verdicts
  run "$SH" due
  assert_success
  assert_line --partial 'landing: dot longest wait t-s1 PR o/ucp#2492 165m,'
  assert_line --partial 'landing: dot2 longest wait t-s2 gate in o/ucp 165m,'
  assert_line --partial 'landing: dot3 longest wait t-s3 PR #12 165m,'
  refute_output --partial 'PR #2492'
}

@test "a held PR that #high rows wait on is an urgent critical line past an hour, with the bump to run (ar-3761)" {
  # 2026-11-19: P1 #2935 sat in the landing queue 5h reading WORKING while ucp-2712 (#high, #after/ its row) waited.
  local q='{rows:["ucp-2712 #high"], place:"about 3 of 4 in the landing queue"}'
  doc "$(jq -n "[
    {target:\"lab/ucp-1:2\", pane:\"%12\", session_id:\"s1\", bucket:\"WORKING\", labels:[], pr:\"2935\", wait_min:300, item:{slug:\"ucp-2709-p1\"}, critical:$q},
    {target:\"lab/ucp-2:2\", session_id:\"s2\", bucket:\"WORKING\", labels:[], pr:\"2940\", idle_min:75, critical:{rows:[\"ucp-2720 #urgent\"], place:\"holds the landing slot\"}},
    {target:\"lab/ucp-3:2\", session_id:\"s3\", bucket:\"WORKING\", labels:[], pr:\"2941\", wait_min:59, idle_min:200, critical:$q},
    {target:\"lab/ucp-4:2\", session_id:\"s4\", bucket:\"WORKING\", labels:[\"manual\"], pr:\"2942\", wait_min:300, critical:$q},
    {target:\"lab/ucp-5:2\", session_id:\"s5\", bucket:\"PARKED\", labels:[], pr:\"2943\", wait_min:300, critical:$q},
    {target:\"lab/ucp-6:2\", session_id:\"s6\", bucket:\"WORKING\", labels:[], pr:\"2944\", wait_min:300, critical:null},
    {target:\"lab/ucp-7:2\", session_id:\"s7\", bucket:\"WORKING\", labels:[], pr:\"2913\", idle_min:90, critical:{rows:[\"ucp-2901 #high\"], place:\"behind the slot holder #2918\"}}]")"
  run "$SH" due
  assert_success
  assert_line 'critical: lab/ucp-1:2 [%12] PR #2935 about 3 of 4 in the landing queue, waited 300m; ucp-2712 #high wait on it; then: agent-queue bump ucp-2709-p1 urgent (gate-line.py seats an urgent item first from its next poll; read the place next pass), or take its landing over from its worktree'
  assert_line 'critical: lab/ucp-2:2 PR #2940 holds the landing slot, idle 75m; ucp-2720 #urgent wait on it; then: read what holds the slot; if it is not moving, take its landing over from its worktree'
  # a PR the slot refused points at the holder, not its own landing (ar-3596)
  assert_line 'critical: lab/ucp-7:2 PR #2913 behind the slot holder #2918, idle 90m; ucp-2901 #high wait on it; then: read #2918, the PR whose landing slot refused this one: if it is not moving, take its landing over from its worktree; the refused PR runs its Checks again once it lets go'
  # under the hour (wait_min wins over idle_min), the human's, or parked: no line
  refute_output --partial 'critical: lab/ucp-3:'
  refute_output --partial 'critical: lab/ucp-4:'
  refute_output --partial 'critical: lab/ucp-5:'
  refute_output --partial 'critical: lab/ucp-6:'
  [ "$(grep -c '^critical: ' <<<"$output")" = 3 ]
  # the line routes to the shepherd
  run "$SH" route 'critical: lab/ucp-1:2 [%12] PR #2935 about 3 of 4 in the landing queue, waited 300m'
  assert_output --partial shepherd
  # it is urgent: a pass starts for it inside the debounce of the last one
  local all; all="$(jq -c .sessions "$FLEET_STATE_FILE")"
  export FLEET_SHEPHERD_DEBOUNCE_MIN=30
  doc "[$(row a NEEDS false false)]"
  "$SH" run >/dev/null
  live "$(pass_id)" idle
  doc "$(jq -c --argjson a "[$(row a NEEDS true true)]" '$a + .' <<<"$all")"
  run "$SH" run
  assert_output --partial 'started pass'
  # skipped, it stays quiet while its place in the queue and its wait move
  "$SH" skip 'critical: lab/ucp-1:2 [%12] PR #2935 about 3 of 4 in the landing queue, waited 300m' 'slot moving'
  doc "$(jq -c 'map(if .session_id == "s1" then .wait_min = 420 | .critical.place = "about 1 of 2 in the landing queue" else . end)' <<<"$all")"
  run checked
  refute_output --partial 'critical: lab/ucp-1:'
  assert_line --partial 'critical: lab/ucp-2:2 PR #2940 holds the landing slot'
}

@test "an overdue phase is nudged once, escalated once a phase-length after, then left to the human" {
  phase s1 shell 40 200
  phases_doc
  printf 'fact: overdue phase 2/4\nat: %s\n' "$(date -Iseconds -d '-30 min')" > "$FLEET_SHEPHERD_DIR/s1"
  run "$SH" due
  refute_output --partial 't-s1'          # nudged 30m ago, floor 60m: give it time
  printf 'fact: overdue phase 2/4\nat: %s\n' "$(date -Iseconds -d '-61 min')" > "$FLEET_SHEPHERD_DIR/s1"
  run "$SH" due
  assert_line "escalate overdue: t-s1 phase 2/4 'P2 the thing' open 200m, expected 40m (b), nudged and not moved; then: fleet-sessions escalate s1 \"overdue phase 2/4\""
  printf 'fact: overdue phase 2/4\nescalated: overdue phase 2/4\nat: x\n' > "$FLEET_SHEPHERD_DIR/s1"
  run "$SH" due
  refute_output --partial 't-s1'
  # a different fact on the ledger (an older nudge) does not hide the overdue phase
  printf 'fact: PR #9 merged\nat: x\n' > "$FLEET_SHEPHERD_DIR/s1"
  run "$SH" due
  assert_output --partial 'overdue: t-s1 phase 2/4'
}

@test "phase ages or overdue verdicts that cannot be read say so, instead of reading as none" {
  doc "[]"
  jq '.unreadable = ["fleet-bench eta"]' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run "$SH" due
  assert_output --partial 'overdue: fleet-bench eta unreadable'
  jq '.unreadable = ["overdue verdicts"]' "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  run "$SH" due
  assert_output --partial 'overdue: overdue verdicts unreadable'
}

# idle <target> <pane> <idle_min> [escalated]: a row limit_due reads
idle_row() {
  jq -n --arg t "$1" --arg p "$2" --argjson i "$3" --argjson e "${4:-false}" \
    '{target:$t, pane:$p, idle_min:$i, bucket:"WORKING", nudged:false, escalated:$e, labels:[]}'
}

@test "an idle pane stopped on the usage limit is due, read on the session's own server" {
  doc "[$(idle_row lab/agent-1:1 %5 9)]"
  STUB_PANE='some output\n\nYou have hit your weekly limit\n\n' run "$SH" due
  assert_success
  assert_output 'limit: lab/agent-1:1 [%5] stopped on the usage limit'
  grep -q -- '-L lab capture-pane -p -t %5' "$HOME/tmux.calls"
}

@test "the usage-limit line needs an idle session, the text near the bottom, and no escalation" {
  doc "[$(idle_row lab/busy:1 %1 1), $(idle_row lab/told:1 %2 9 true)]"
  STUB_PANE='hit your weekly limit\n' run "$SH" due
  assert_failure
  doc "[$(idle_row lab/old:1 %3 9)]"
  STUB_PANE='hit your weekly limit\n1\n2\n3\n4\n5\n6\n7\n' run "$SH" due
  assert_failure
}

# acct_row <target> <pane> <activity> <account> [labels-json]: a live session limit_due reads
acct_row() {
  jq -n --arg t "$1" --arg p "$2" --arg a "$3" --arg c "$4" --argjson l "${5:-[]}" \
    '{target:$t, pane:$p, activity:$a, account:$c, idle_min:0, bucket:"WORKING", nudged:false, escalated:false, labels:$l}'
}
# accts <main capped> <main week> <main 5h> [noroom]: claude-acct room --json, main's verdict capped
# or not with those numbers beside it, alt with room and the pick (noroom: none either, no pick). limit_due reads the verdict,
# so a number that disagrees with it moves nothing.
accts() {
  jq -cn --argjson c "$1" --argjson w "$2" --argjson f "$3" --argjson ok "$([ "${4:-}" = noroom ] && echo false || echo true)" \
    --arg alt "$HOME/.claude-acct2" '
    {pick: (if $ok then "alt" else null end), why: (if $ok then null else "no account has room" end),
     accounts: [{name: "main", dir: "", state: "ok", rank: 1, week_used: $w, five_hour: $f,
                 room: {ok: false, reason: (if $c then "capped" else "pace" end), capped: $c}},
                {name: "alt", dir: $alt, state: "ok", rank: 2, week_used: 20, five_hour: 5,
                 room: {ok: $ok, reason: (if $ok then "ok" else "pace" end), capped: false}}]}'
}

@test "an account at its week cap: its idle sessions move to the room account, a dialog is listed, busy and shell wait" {
  doc "[$(acct_row hub/dotfiles:2 %27 idle main), $(acct_row hub/dotfiles:3 %19 waiting main),
        $(acct_row hub/dotfiles:4 %35 shell main), $(acct_row hub/dotfiles:5 %17 busy main),
        $(acct_row hub/dotfiles:7 %45 idle main '["manual"]'), $(acct_row lab/agent-1:1 %5 idle alt)]"
  STUB_ACCTS="$(accts true 100 40)" STUB_PANE='You have hit your weekly limit\n' run "$SH" due
  assert_success
  assert_output "limit: hub/dotfiles:2 [%27] idle on main, out of usage; then: claude-acct move hub/dotfiles:2 --to alt
limit: hub/dotfiles:3 [%19] on main, out of usage, is in a dialog; then: list it for the human, and fleet-shepherd skip it"
  # the account read covers them: no pane on main is read for the limit text
  run grep -sc capture-pane "$HOME/tmux.calls"
  refute_output --regexp '^[1-9]'
}

@test "a 5h cap moves sessions too; under both caps nothing moves; the pane line still reads sessions on other accounts" {
  doc "[$(acct_row hub/dotfiles:2 %27 idle main), $(idle_row lab/agent-1:1 %5 9)]"
  STUB_ACCTS="$(accts true 50 100)" run "$SH" due
  assert_success
  assert_output 'limit: hub/dotfiles:2 [%27] idle on main, out of usage; then: claude-acct move hub/dotfiles:2 --to alt'
  # Negative control: main under both caps is not out of usage
  STUB_ACCTS="$(accts false 99 99)" run "$SH" due
  assert_failure
  STUB_ACCTS="$(accts false 99 99)" STUB_PANE='hit your weekly limit\n' run "$SH" due
  assert_output 'limit: lab/agent-1:1 [%5] stopped on the usage limit'
}

# gw_accts <team capped>: accts with the sources rows, the team one capped or not
gw_accts() {
  accts false 50 50 | jq -c --argjson c "$1" '.sources = [
    {name: "lazer", kind: "litellm-team", room: {ok: false, capped: $c}},
    {name: "reserve", kind: "litellm-key", room: {ok: false, capped: false}}]'
}

@test "a gateway team out of budget: its sessions get the exact move, sessions on accounts get nothing" {
  doc "[$(acct_row lab/agent-55:1 %5 idle gateway), $(acct_row hub/dotfiles:2 %27 idle main)]"
  STUB_ACCTS="$(gw_accts true)" run "$SH" due
  assert_success
  assert_output 'limit: lab/agent-55:1 [%5] idle on gateway, out of usage; then: claude-acct move lab/agent-55:1 --to alt'
  # Negative control: the team has budget, and a key's own row is not the team's
  STUB_ACCTS="$(gw_accts false)" run "$SH" due
  assert_failure
}

@test "a gateway session stopped on a 429 names the move; an account session showing that text gets no line" {
  doc "[$(acct_row lab/agent-55:1 %5 idle gateway | jq -c '.idle_min = 9'), $(idle_row lab/agent-1:1 %6 9)]"
  STUB_ACCTS="$(gw_accts false)" STUB_PANE='API Error: 429 Budget has been exceeded! Team=t1 Current cost: 380, Max budget: 250\n' run "$SH" due
  assert_success
  assert_output 'limit: lab/agent-55:1 [%5] stopped on its gateway budget; then: claude-acct move lab/agent-55:1 --to alt'
}

@test "an account out of usage with no room anywhere is one line for the human" {
  doc "[$(acct_row hub/dotfiles:2 %27 idle main), $(acct_row hub/dotfiles:3 %19 idle main)]"
  STUB_ACCTS="$(accts true 100 40 noroom)" run "$SH" due
  assert_success
  assert_output 'limit: main is out of usage and no account has room; then: tell the human once (2 live on it), and fleet-shepherd skip it'
}

@test "out of usage is the published verdict's capped, never the shepherd's own reading of the numbers" {
  doc "[$(acct_row hub/dotfiles:2 %27 idle main)]"
  # the numbers say spent, the verdict says not capped: nothing moves
  STUB_ACCTS="$(accts false 100 100)" run "$SH" due
  assert_failure
  # the verdict says capped under numbers that do not: it moves, to the best account with room
  STUB_ACCTS="$(accts true 40 40)" run "$SH" due
  assert_success
  assert_output 'limit: hub/dotfiles:2 [%27] idle on main, out of usage; then: claude-acct move hub/dotfiles:2 --to alt'
  run grep -nE 'week_used // 0\) >= 100|five_hour // 0\) >= 100' "$(tool_file fleet-shepherd)"
  assert_failure
}

@test "an unreadable state document fails the run; it does not read as a quiet fleet, and the pass still starts, told why" {
  echo 'not json' > "$FLEET_STATE_FILE"
  run "$SH" run
  assert_failure 2
  assert_equal "$(outcome)" FAILED
  [ ! -e "$HOME/pages" ]
  assert_equal "$(starts)" 1
  run prompt
  assert_line --partial 'could not refresh or read the state document'
  refute_line nothing
}

@test "check refreshes like run and prints what is due, calling no model" {
  doc "[$(row a STALLED false false)]"
  run checked
  assert_success
  assert_line 'nudge STALLED: a f-a'
  assert_equal "$(cat "$HOME/sessions.calls")" --write
  [ ! -e "$FLEET_SHEPHERD_DIR/.pass" ]
}

@test "check on a quiet fleet exits 1 and pages settled once" {
  doc "[$(row a NEEDS false true)]"
  run checked
  assert_failure 1
  assert_output ''
  "$SH" check || true
  [ "$(wc -l < "$HOME/pages")" -eq 1 ] || { cat "$HOME/pages"; false; }
}

@test "check exits 2 when the document cannot be refreshed, and run records FAILED with a pass started" {
  stub fleet-sessions 'exit 1'
  run checked
  assert_failure 2
  run "$SH" run
  assert_failure
  assert_equal "$(outcome)" FAILED
  assert_equal "$(starts)" 1
}

@test "a due line the last pass left as it was leads the next check as unhandled" {
  doc "[$(row a STALLED false false), $(row b STALLED false false)]"
  run checked
  assert_output "$(printf 'nudge STALLED: a f-a\nnudge STALLED: b f-b')"
  # the pass nudged a (it is the takeover's now, no line) and did nothing about b
  doc "[$(row a STALLED true false), $(row b STALLED false false)]"
  run checked
  assert_success
  assert_line --index 0 'unhandled: nudge STALLED: b f-b'
  refute_output --partial 'escalate'
  printf '%s\tp1\tWORKED\tx\n' "$(date -u '+%F %H:%M')" > "$FLEET_SHEPHERD_DIR/passes.tsv"
  assert_equal "$("$SH" stats | jq -c '[.unhandled_checks, .stuck]')" '[1,false]'
  # a second check in a row with a line owed: the shepherd is stuck, and stuck says which
  "$SH" check >/dev/null
  run "$SH" stuck
  assert_failure 1
  assert_line 'stuck: an unhandled due line at 2 checks in a row'
  assert_line 'unhandled: nudge STALLED: b f-b'
  # Negative control: a check that owes nothing ends the run of checks
  doc "[$(row a STALLED true true), $(row b STALLED true true), $(row c STALLED false false)]"
  "$SH" check >/dev/null
  [ ! -e "$FLEET_SHEPHERD_DIR/.unhandled" ]
  run "$SH" stuck
  assert_success
  assert_output --partial 'passing: 1 due'
}

@test "two checks that each owe a different line are no streak: only the same line left twice is stuck" {
  doc "[$(row a STALLED false false), $(row b STALLED false false)]"
  "$SH" check >/dev/null
  # the pass handled b and left a, and c came due and is handed
  doc "[$(row a STALLED false false), $(row b STALLED true true), $(row c STALLED false false)]"
  run checked
  assert_line --index 0 'unhandled: nudge STALLED: a f-a'
  # the next pass handled a and left c: a different line owed at the second check in a row
  doc "[$(row a STALLED true true), $(row b STALLED true true), $(row c STALLED false false)]"
  run checked
  assert_line --index 0 'unhandled: nudge STALLED: c f-c'
  refute_output --partial 'nudge STALLED: a'
  printf '%s\tp1\tWORKED\tx\n' "$(date -u '+%F %H:%M')" > "$FLEET_SHEPHERD_DIR/passes.tsv"
  assert_equal "$("$SH" stats | jq -c '[.unhandled_checks, .stuck]')" '[1,false]'
  run "$SH" stuck
  assert_success
  # Negative control: the same line left at the next check too is the streak
  "$SH" check >/dev/null
  run "$SH" stuck
  assert_failure 1
  assert_line 'stuck: an unhandled due line at 2 checks in a row'
  assert_line 'unhandled: nudge STALLED: c f-c'
}

@test "stuck: lines due and no pass started in an hour, whatever the lease says; a recent pass or nothing due is passing" {
  printf 'k1\tshepherd\t1\tnudge STALLED: a\nk2\tshepherd\t1\tescalate NEEDS: b\n' > "$FLEET_SHEPHERD_DIR/.due"
  printf '%s\tp1-1111\tWORKED\tx\n' "$(date -u -d '70 minutes ago' '+%F %H:%M')" > "$FLEET_SHEPHERD_DIR/passes.tsv"
  run "$SH" stuck
  assert_failure 1
  assert_line --index 0 --regexp '^stuck: 2 due and no pass started in (69|70|71)m$'
  assert_line 'last pass: p1-1111 WORKED'
  assert_line 'escalate NEEDS: b'
  assert_equal "$("$SH" stats | jq -c '[.stuck, (.stuck_why | test("2 due"))]')" '[true,true]'
  printf 'interactive %s\n' "$(( $(date +%s) - 300 ))" > "$FLEET_SHEPHERD_DIR/.lease"
  run "$SH" stuck
  assert_failure 1
  rm "$FLEET_SHEPHERD_DIR/.lease"
  : > "$FLEET_SHEPHERD_DIR/.due"
  run "$SH" stuck
  assert_success
  printf 'k1\tshepherd\t1\tnudge STALLED: a\n' > "$FLEET_SHEPHERD_DIR/.due"
  printf '%s\tp1\tWORKED\tx\n' "$(date -u -d '20 minutes ago' '+%F %H:%M')" > "$FLEET_SHEPHERD_DIR/passes.tsv"
  run "$SH" stuck
  assert_success
  assert_output --regexp '^passing: 1 due, last pass (19|20|21)m ago$'
}

@test "stuck and the page: a line the debounce can hold gets DEBOUNCE_MIN longer, an urgent line does not" {
  export FLEET_SHEPHERD_DEBOUNCE_MIN=60
  printf 'k1\tshepherd\t1\tescalate NEEDS: a\n' > "$FLEET_SHEPHERD_DIR/.due"
  printf '%s\tp1\tWORKED\tx\n' "$(date -u -d '90 minutes ago' '+%F %H:%M')" > "$FLEET_SHEPHERD_DIR/passes.tsv"
  run "$SH" stuck
  assert_success
  printf 'k1\tshepherd\t1\tescalate NEEDS: a\nk2\tshepherd\t1\tunhandled: watch: x tripped (high)\n' > "$FLEET_SHEPHERD_DIR/.due"
  run "$SH" stuck
  assert_failure 1
  # the page: 90 minutes owed pages an urgent line and not a held one
  doc "[$(row a NEEDS false false)]"
  export STUB_TRIPPED='queue-starved\thigh\n'
  "$SH" check >/dev/null
  sed -i "s/\t[0-9]*$/\t$(ago 90)/" "$FLEET_SHEPHERD_DIR/.handed"
  "$SH" check >/dev/null
  run cat "$HOME/pages"
  assert_output --partial 'watch: queue-starved tripped (high)'
  refute_output --partial 'escalate NEEDS: a'
}

@test "the .due record keeps each line's role and first-seen time across checks, for the Shepherd tab" {
  doc "[$(row a STALLED false false)]"
  STUB_HOLDS=$'unity\t2026\tme\twhy' "$SH" check >/dev/null
  run cut -f1,2,4 "$FLEET_SHEPHERD_DIR/.due"
  assert_line $'nudge STALLED: a f-a\tshepherd\tnudge STALLED: a f-a'
  assert_line $'pace: hold unity while the machine reads CLEAR\tfleet-pace\tpace: hold unity while the machine reads CLEAR'
  # a first-seen time from the past survives the next check, and the line comes back unhandled
  sed -i 's/\t[0-9]*\tnudge/\t1000\tnudge/' "$FLEET_SHEPHERD_DIR/.due"
  "$SH" check >/dev/null
  run grep '^nudge' "$FLEET_SHEPHERD_DIR/.due"
  assert_output $'nudge STALLED: a f-a\tshepherd\t1000\tunhandled: nudge STALLED: a f-a'
  # Negative control: a line that left is gone from the record, so nothing stale shows as owed.
  doc "[]"; "$SH" check || true
  run cat "$FLEET_SHEPHERD_DIR/.due"
  assert_output ''
}

@test "a skipped line stays out while it is due, and is new again once it was not" {
  doc "[$(row a STALLED false false)]"
  "$SH" check >/dev/null
  run "$SH" skip 'unhandled: nudge STALLED: a f-a' 'the human is on it in chat'
  assert_success
  run checked
  assert_failure 1
  assert_output ''
  run cut -f2 "$FLEET_SHEPHERD_DIR/.skipped"
  assert_output 'the human is on it in chat'
  run tail -1 "$FLEET_SHEPHERD_DIR/log.md"
  assert_output --partial 'skipped: nudge STALLED: a f-a: the human is on it in chat'
  doc "[]"; "$SH" check || true        # no longer due: the skip is spent
  doc "[$(row a STALLED false false)]"
  run checked
  assert_output 'nudge STALLED: a f-a'
}

@test "a skip older than FLEET_SHEPHERD_SKIP_MAX_MIN comes back plain, with its old why, and pages nobody" {
  doc "[$(row a STALLED false false)]"
  "$SH" check >/dev/null
  "$SH" skip 'unhandled: nudge STALLED: a f-a' 'regate once the pool fix lands'
  # Negative control: a young skip still holds the line out.
  run checked
  assert_failure 1
  # Past the cap (the 2026-11-18 %247 case: the blocker finished, the fact never changed), and handed
  # long ago: it comes back as a fresh line, not as an owed one that pages high.
  sed -i "s/\t[0-9]*$/\t$(( $(date +%s) - 241 * 60 ))/" "$FLEET_SHEPHERD_DIR/.skipped"
  sed -i 's/\t[0-9]*$/\t1000/' "$FLEET_SHEPHERD_DIR/.handed"
  # paged once before it was skipped: the expiry spends that page too, so a later miss pages again
  printf '%s\n' 'nudge STALLED: a f-a' >> "$FLEET_SHEPHERD_DIR/.paged"
  run checked
  assert_output 'nudge STALLED: a f-a'
  [ ! -s "$FLEET_SHEPHERD_DIR/.skipped" ]
  [ ! -s "$FLEET_SHEPHERD_DIR/.paged" ]
  [ ! -e "$HOME/pages" ] || ! grep -q unhandled "$HOME/pages"
  run grep 'skip expired after 4h: nudge STALLED: a f-a (was: regate once the pool fix lands)' "$FLEET_SHEPHERD_DIR/log.md"
  assert_success
}

@test "an overdue line an hour older is still the same line, and skip needs a why" {
  phase s1 shell 40 100
  phases_doc
  "$SH" check >/dev/null
  : > "$HOME/rows"; : > "$HOME/eta"; phase s1 shell 40 160; phases_doc
  run checked
  assert_line --partial 'unhandled: overdue: t-s1 phase 2/4'
  assert_line --partial 'open 160m'
  run "$SH" skip 'overdue: t-s1 phase 2/4'
  assert_failure 2
}

@test "skip refuses a line that is not due, names the nearest due line, and stores nothing" {
  doc "[$(row a STALLED false false)]"
  "$SH" check >/dev/null
  run "$SH" skip 'nudge STALLED: a f-...' 'shortened'
  assert_failure 2
  assert_output --partial "nearest due: 'nudge STALLED: a f-a'"
  [ ! -s "$FLEET_SHEPHERD_DIR/.skipped" ]
  if grep -qs skipped "$FLEET_SHEPHERD_DIR/log.md"; then false; fi
  # Negative control: the line as check printed it is accepted and stays out of the next check.
  run "$SH" skip 'nudge STALLED: a f-a' 'the human has it'
  assert_success
  run checked
  assert_failure 1
}

@test "skip with nothing due, or an empty line, says so and stores nothing; a line due since the last check is refused, not recomputed" {
  doc "[]"
  run "$SH" skip 'nudge STALLED: a f-a' 'why'
  assert_failure 2
  assert_output --partial 'the last check found nothing due'
  run "$SH" skip 'unhandled: ' 'why'
  assert_failure 2
  assert_output --partial 'is empty'
  [ ! -s "$FLEET_SHEPHERD_DIR/.skipped" ]
  # no check has seen this line: skip reads what the last check wrote, so it is refused until one does
  doc "[$(row a STALLED false false)]"
  run "$SH" skip 'nudge STALLED: a f-a' 'why'
  assert_failure 2
  [ ! -s "$FLEET_SHEPHERD_DIR/.skipped" ]
  "$SH" check >/dev/null
  run "$SH" skip 'nudge STALLED: a f-a' 'why'
  assert_success
  # a skipped line is left out of .due while it is due, but it is still a due line: a second reason is accepted
  "$SH" check >/dev/null || true
  run "$SH" skip 'nudge STALLED: a f-a' 'a better why'
  assert_success
}

@test "skip does not rebuild the due lines: it validates against the last check's .due" {
  doc "[$(row a STALLED false false)]"
  "$SH" check >/dev/null
  # a copy whose cmd_due fails loudly: skip must not call it
  # (a copy of the tool folder whose ../../bin is the repo's: the script sources ../lib/tmux-servers.sh)
  local c="$BATS_TEST_TMPDIR/copy"
  mkdir -p "$c/src"
  cp -r "$REPO_ROOT/.local/src/fleet-shepherd" "$c/src/fleet-shepherd"
  ln -s "$REPO_ROOT/.local/bin" "$c/bin"
  sed -i 's/^cmd_due() {$/cmd_due() { echo "cmd_due called" >\&2; return 9;/' "$c/src/fleet-shepherd/lib/check.sh"
  grep -q 'cmd_due called' "$c/src/fleet-shepherd/lib/check.sh"   # the sed matched
  FLEET_LEAD_FUNCTIONS="$REPO_ROOT/.config/fleet-lead/functions.tsv" \
    run "$c/src/fleet-shepherd/fleet-shepherd" skip 'nudge STALLED: a f-a' 'why'
  assert_success
  refute_output --partial 'cmd_due called'
}

@test "skip names every due line tied for nearest, and matches an elided line by both its ends" {
  doc "[$(row a STALLED false false),$(row b STALLED false false)]"
  "$SH" check >/dev/null
  run "$SH" skip 'nudge STALLED: zzz' 'why'
  assert_failure 2
  assert_output --partial "nudge STALLED: a f-a'; 'nudge STALLED: b f-b"
  run "$SH" skip 'nudge STALLED: ...f-b' 'why'
  assert_failure 2
  assert_output --partial "nearest due: 'nudge STALLED: b f-b'"
  [ ! -s "$FLEET_SHEPHERD_DIR/.skipped" ]
}

@test "stats counts the ledgers: open, unhandled, skipped and paged lines, 24h receipts from log.md, the last pass" {
  run "$SH" stats
  assert_success
  assert_equal "$(jq -c '[.state, .due, .nudges_24h, .passes_24h, .last_pass_epoch]' <<< "$output")" '[0,0,0,0,null]'
  mkdir -p "$FLEET_SHEPHERD_DIR"
  printf 'k1\tshepherd\t1\tnudge STALLED: a\nk2\tshepherd\t1\tunhandled: escalate NEEDS: b\n' > "$FLEET_SHEPHERD_DIR/.due"
  printf 'k3\twhy\t1\n' > "$FLEET_SHEPHERD_DIR/.skipped"
  "$SH" log "nudged a: done, wind down"
  "$SH" log "escalated b: 2 asks"
  "$SH" log "skipped: c: still gating"
  printf -- '- %s: nudged old\n' "$(date -u -d '30 hours ago' '+%H:%M UTC %m-%d')" >> "$FLEET_SHEPHERD_DIR/log.md"
  printf '%s\tp1\tWORKED\tx\n' "$(date -u -d '10 minutes ago' '+%F %H:%M')" > "$FLEET_SHEPHERD_DIR/passes.tsv"
  run "$SH" stats
  assert_success
  assert_equal "$(jq -c '[.due, .unhandled, .skipped, .nudges_24h, .escalations_24h, .skips_24h, .passes_24h, .last_verdict, .pass_running]' <<< "$output")" '[2,1,1,1,1,1,1,"WORKED",false]'
  age="$(jq .last_pass_age_s <<< "$output")"
  [ "$age" -ge 540 ] && [ "$age" -le 720 ] || fail "last_pass_age_s $age"
  assert_equal "$(jq -c '[.pass_id, .pass_status, .pass_age_s, .attach, .last_pass_id, .stuck]' <<< "$output")" '[null,null,null,null,"p1",false]'
}

@test "stats names the pass running now: its id, status, age and attach line, wherever its pane is" {
  printf '%s\tp1\tWORKED\tx\n' "$(date -u -d '30 minutes ago' '+%F %H:%M')" > "$FLEET_SHEPHERD_DIR/passes.tsv"
  printf 'sid-2\t%s\t3\t%%9\n' "$(( $(date +%s) - 120 ))" > "$FLEET_SHEPHERD_DIR/.pass"
  live sid-2 busy
  export STUB_PANES='%9\thub\t2\tshepherd\t0\n'
  run "$SH" stats
  assert_success
  assert_equal "$(jq -c '[.pass_running, .pass_id, .pass_status, .attach, .last_pass_id, .last_verdict]' <<< "$output")" \
    '[true,"sid-2","busy","tmux -L hub attach -t hub:2","p1","WORKED"]'
  age="$(jq .pass_age_s <<< "$output")"
  [ "$age" -ge 115 ] && [ "$age" -le 180 ] || fail "pass_age_s $age"
  assert_equal "$(jq .last_pass_age_s <<< "$output")" "$age"
  # a resume put it in a window of another session, under another name, in another pane
  live sid-2 busy 'dotfiles:@12.%31'
  STUB_PANES='%9\thub\t2\tzsh\t0\n%31\tdotfiles\t1\tsid-2\t0\n' run "$SH" stats
  assert_equal "$(jq -c '[.pass_running, .pass_status, .attach]' <<< "$output")" '[true,"busy","tmux -L hub attach -t dotfiles:1"]'
  # Negative control: no pane anywhere, the recorded place is all there is.
  gone
  STUB_PANES='' run "$SH" stats
  assert_equal "$(jq -c '[.pass_status, .attach]' <<< "$output")" '["gone","tmux -L hub attach -t hub:shepherd"]'
}

# sweep_setup <runner>...: the runner exporter's busy runners; each is "<event> <branch> <run id>
# [kind]", kind (the job's, ci_runner_job's) unity unless named. Every slot takes unity, light and
# heavy, so only ci_runner_job says what a slot runs. The stub Prometheus keeps a runner when the
# query's ci_runner_job kind matcher (if any) holds. gh answers a run's finished jobs with $STUB_JOBS
# (one conclusion a line) and records every call; fleet-bench records what it is told.
runner() { jq -cn --arg n "$1" --arg e "$2" --arg b "$3" --arg r "$4" --arg k "$5" '{kind: $k, metric: {name: $n, state: "running", event: $e, branch: $b, url: "https://github.com/o/r/actions/runs/\($r)/job/1"}}'; }
sweep_setup() {
  local r i=0
  r="$(for x in "$@"; do read -r e b id k <<<"$x"; runner "slot-$((i += 1))" "$e" "$b" "$id" "${k:-unity}"; done | jq -sc .)"
  export STUB_RUNNERS="$r"
  cat > "$PROM_LIB" <<'STUB'
prom_q() {
  [ -z "${STUB_PROM_FAIL:-}" ] || return 1
  echo "$1" >> "$HOME/prom.calls"
  local kind=''
  [[ "$1" =~ ci_runner_job\{kind=\"([^\"]+)\"\} ]] && kind="${BASH_REMATCH[1]}"
  jq -c --arg k "$kind" '{status: "success", data: {result: map(select($k == "" or .kind == $k) | {metric})}}' <<<"$STUB_RUNNERS"
}
STUB
  gh_script 'echo "$*" >> "$HOME/gh.calls"; case "$1" in api) printf "%b" "${STUB_JOBS:-}" ;; esac'
  stub fleet-bench 'echo "$*" >> "$HOME/bench.calls"'
}

@test "sweep-cancel cancels a sweep that holds the pool and mostly fails, records it on the finding, and says who to tell" {
  sweep_setup 'workflow_dispatch sweep/frames 42' 'workflow_dispatch sweep/frames 42' 'workflow_dispatch sweep/frames 42' 'pull_request feat/x 7'
  export STUB_JOBS='failure\nfailure\nsuccess\n'
  run "$SH" sweep-cancel 'starved pool:unity @1700000000'
  assert_success
  assert_line 'cancelled https://github.com/o/r/actions/runs/42: held 3 of 4 unity runners, 2 of 3 finished jobs failed'
  assert_line --partial 'tell the session on sweep/frames:'
  run grep -c 'ci_runner_job{kind="unity"}' "$HOME/prom.calls"
  assert_output 1
  run grep -x 'run cancel 42 -R o/r' "$HOME/gh.calls"
  assert_success
  run cat "$HOME/bench.calls"
  assert_output 'respond starved pool:unity @1700000000 shepherd cancelled https://github.com/o/r/actions/runs/42'
  run grep -c 'cancelled sweep run 42 (sweep/frames)' "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
}

@test "sweep-cancel counts a pool's runners by the kind of job they run, never a runner-row pool" {
  # Every slot takes every kind; three run light jobs of sweep run 42, one a light PR job, two
  # unity jobs of sweep run 9.
  sweep_setup 'workflow_dispatch sweep/frames 42 light' 'workflow_dispatch sweep/frames 42 light' \
    'workflow_dispatch sweep/frames 42 light' 'pull_request feat/x 7 light' \
    'workflow_dispatch sweep/shards 9 unity' 'workflow_dispatch sweep/shards 9 unity'
  export STUB_JOBS='failure\nfailure\nsuccess\n'
  run "$SH" sweep-cancel 'starved pool:light @1700000000'
  assert_success
  assert_line 'cancelled https://github.com/o/r/actions/runs/42: held 3 of 4 light runners, 2 of 3 finished jobs failed'
  run grep -x 'run cancel 42 -R o/r' "$HOME/gh.calls"
  assert_success
  # The unity pool is the two unity jobs only, so run 9 holds all of it.
  rm -f "$HOME/gh.calls"
  run "$SH" sweep-cancel 'starved pool:unity @1700000001'
  assert_success
  assert_line 'cancelled https://github.com/o/r/actions/runs/9: held 2 of 2 unity runners, 2 of 3 finished jobs failed'
  run grep -c 'pool=' "$HOME/prom.calls"
  assert_output 0
}

@test "sweep-cancel leaves a sweep whose jobs mostly pass, and one that holds half the pool or less" {
  sweep_setup 'workflow_dispatch sweep/frames 42' 'workflow_dispatch sweep/frames 42' 'workflow_dispatch sweep/frames 42' 'pull_request feat/x 7'
  export STUB_JOBS='failure\nsuccess\n'
  run "$SH" sweep-cancel 'starved pool:unity @1700000000'
  assert_failure 1
  assert_output --partial '1 of 2 finished jobs failed: it stays'
  sweep_setup 'workflow_dispatch sweep/frames 42' 'workflow_dispatch sweep/frames 42' 'pull_request feat/x 7' 'workflow_dispatch feat/y 8'
  rm -f "$HOME/gh.calls"
  run "$SH" sweep-cancel 'starved pool:unity @1700000000'
  assert_failure 1
  assert_output 'sweep-cancel: no sweep run holds most of pool unity'
  [ ! -e "$HOME/gh.calls" ]
  [ ! -e "$HOME/bench.calls" ]
}

@test "sweep-cancel: an unreadable exporter leaves the pool alone, and a fact that is not a starved pool is a usage error" {
  sweep_setup 'workflow_dispatch sweep/frames 42'
  STUB_PROM_FAIL=1 run "$SH" sweep-cancel 'starved pool:unity @1700000000'
  assert_failure 1
  assert_output --partial 'unreadable'
  run "$SH" sweep-cancel 'host-overload host:a @1700000000'
  assert_failure 2
  [ ! -e "$HOME/gh.calls" ]
}

# ghost_setup: the exporter lists runs 1 (a ghost: queued 48h, no job), 2 (queued 1h by GitHub's clock)
# and 3 (queued 48h, one job) as stuck, run 1 under two job names. gh answers a run and its jobs from
# those facts and records every call. STUB_CANCEL_REFUSED refuses /cancel with HTTP 409 (not
# cancellable), STUB_CANCEL_DENIED with 403 and refuses force-cancel too, STUB_FORCE_REFUSED refuses
# force-cancel with HTTP 409 and STUB_FORCE_DENIED with 403, STUB_DELETE_FAILED refuses the run's DELETE
# with 403 "Could not delete the workflow run", STUB_DELETE_ERROR with a plain 403 Forbidden (a token
# fault), STUB_AFTER_FORCE=job gives run 1 a job and =down fails its read once force-cancel was
# called on it, and STUB_GH_DOWN fails every run read.
ghost_setup() {
  cat > "$PROM_LIB" <<'STUB'
prom_q() {
  [ -z "${STUB_PROM_FAIL:-}" ] || return 1
  echo "$1" >> "$HOME/prom.calls"
  local u='https://github.com/o/r/actions/runs/'
  printf '{"status":"success","data":{"result":[%s]}}' \
    "{\"metric\":{\"url\":\"${u}1\",\"job_name\":\"a\"}},{\"metric\":{\"url\":\"${u}1\",\"job_name\":\"b\"}},{\"metric\":{\"url\":\"${u}2\"}},{\"metric\":{\"url\":\"${u}3\"}}"
}
STUB
  gh_script 'echo "$*" >> "$HOME/gh.calls"
old="$(date -u -d "48 hours ago" +%FT%TZ)" new="$(date -u -d "1 hour ago" +%FT%TZ)"
[ -z "${STUB_GH_DOWN:-}" ] || { echo "gh: HTTP 502" >&2; exit 1; }
after=""
[ -z "${STUB_AFTER_FORCE:-}" ] || ! grep -q "runs/1/force-cancel" "$HOME/gh.calls" || after="$STUB_AFTER_FORCE"
case "$*" in
  "api repos/o/r/actions/runs/1 "*) [ "$after" != down ] || { echo "gh: HTTP 502" >&2; exit 1; }
                                    printf "queued\t%s\n" "$old" ;;
  "api repos/o/r/actions/runs/3 "*) printf "queued\t%s\n" "$old" ;;
  "api repos/o/r/actions/runs/2 "*) printf "queued\t%s\n" "$new" ;;
  "api repos/o/r/actions/runs/1/jobs "*) if [ "$after" = job ]; then echo 1; else echo 0; fi ;;
  "api repos/o/r/actions/runs/2/jobs "*) echo 0 ;;
  "api repos/o/r/actions/runs/3/jobs "*) echo 1 ;;
  *"/cancel") [ -z "${STUB_CANCEL_DENIED:-}" ] || { echo "gh: Forbidden (HTTP 403)" >&2; exit 1; }
              [ -z "${STUB_CANCEL_REFUSED:-}" ] || { echo "gh: Cannot cancel a workflow run that is completed. (HTTP 409)" >&2; exit 1; } ;;
  *"/force-cancel") [ -z "${STUB_FORCE_REFUSED:-}" ] || { echo "gh: Cannot force cancel this run (HTTP 409)" >&2; exit 1; }
                    [ -z "${STUB_FORCE_DENIED:-}" ] || { echo "gh: Forbidden (HTTP 403)" >&2; exit 1; }
                    [ -z "${STUB_CANCEL_DENIED:-}" ] ;;
  "api -X DELETE "*) [ -z "${STUB_DELETE_FAILED:-}" ] || { echo "gh: Could not delete the workflow run (HTTP 403)" >&2; exit 1; }
                     [ -z "${STUB_DELETE_ERROR:-}" ] || { echo "gh: Forbidden (HTTP 403)" >&2; exit 1; } ;;
esac'
}

@test "ghost-runs: a dry run logs the ghost it would cancel, keeps a young run and one with a job, and asks once" {
  ghost_setup
  STUB_CANCEL_REFUSED=1 STUB_FORCE_REFUSED=1 run "$SH" ghost-runs
  assert_success
  assert_line 'ghost-runs: would-cancel https://github.com/o/r/actions/runs/1 (48h)'
  # Negative controls: queued an hour, and queued two days with a job, are no ghosts.
  assert_line 'ghost-runs: kept https://github.com/o/r/actions/runs/2 (queued 1h)'
  assert_line 'ghost-runs: kept https://github.com/o/r/actions/runs/3 (1 jobs)'
  assert_equal "$(grep -c . <<<"$output")" 3
  run grep -c 'stuck="true",forge="github"} >= 86400' "$HOME/prom.calls"
  assert_output 1
  run grep -cE 'cancel|DELETE' "$HOME/gh.calls"
  assert_output 0
  # A verdict is no act: the rundown gets nothing from a dry run.
  [ ! -e "$FLEET_SHEPHERD_DIR/log.md" ] || ! grep -q 'ghost run' "$FLEET_SHEPHERD_DIR/log.md"
  assert_equal "$(cut -f2,3 "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" | sort | tr '\t\n' ' |')" \
    'kept https://github.com/o/r/actions/runs/2|kept https://github.com/o/r/actions/runs/3|would-cancel https://github.com/o/r/actions/runs/1|'
  # Judged runs are not asked about again inside the age.
  rm -f "$HOME/gh.calls"
  run "$SH" ghost-runs
  assert_success
  assert_output ''
  [ ! -e "$HOME/gh.calls" ]
}

@test "ghost-runs: with cancels on, the dry run's ghost is cancelled, force-cancelled when cancel is refused, and kept runs stay" {
  ghost_setup
  run "$SH" ghost-runs
  export FLEET_SHEPHERD_GHOST_CANCEL=1
  rm -f "$HOME/gh.calls"
  run "$SH" ghost-runs
  assert_success
  assert_output 'ghost-runs: cancelled https://github.com/o/r/actions/runs/1 (48h)'
  run grep -x 'api -X POST repos/o/r/actions/runs/1/cancel' "$HOME/gh.calls"
  assert_success
  run grep -c 'ghost run https://github.com/o/r/actions/runs/1: cancelled, queued 48h with no jobs' "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  run grep -c 'runs/[23]' "$HOME/gh.calls"
  assert_output 0
  # A run cancel refuses gets force-cancel.
  rm -f "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" "$HOME/gh.calls"
  STUB_CANCEL_REFUSED=1 run "$SH" ghost-runs
  assert_line 'ghost-runs: force-cancelled https://github.com/o/r/actions/runs/1 (48h)'
  run grep -x 'api -X POST repos/o/r/actions/runs/1/force-cancel' "$HOME/gh.calls"
  assert_success
  run grep -c 'runs/[23]/.*cancel' "$HOME/gh.calls"
  assert_output 0
  # Negative control: a cancel or force-cancel that works deletes nothing.
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 0
}

@test "ghost-runs: a ghost GitHub refuses both cancels on is read again and deleted; a refused delete is cancel-failed and tried again (ask 44Ljyz)" {
  ghost_setup
  export FLEET_SHEPHERD_GHOST_CANCEL=1 STUB_CANCEL_REFUSED=1 STUB_FORCE_REFUSED=1
  run "$SH" ghost-runs
  assert_success
  assert_line 'ghost-runs: deleted https://github.com/o/r/actions/runs/1 (48h)'
  # cancel, force-cancel, then GitHub's second read of the run and its jobs, then the DELETE.
  assert_equal "$(grep 'runs/1' "$HOME/gh.calls" | sed 's/ --jq.*//' | tr '\n' '|')" \
    'api repos/o/r/actions/runs/1|api repos/o/r/actions/runs/1/jobs|api -X POST repos/o/r/actions/runs/1/cancel|api -X POST repos/o/r/actions/runs/1/force-cancel|api repos/o/r/actions/runs/1|api repos/o/r/actions/runs/1/jobs|api -X DELETE repos/o/r/actions/runs/1|'
  # Only the ghost: a young run and one with a job are never deleted.
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 1
  run grep -cF 'ghost run https://github.com/o/r/actions/runs/1: deleted, queued 48h with no jobs; cancel and force-cancel answered HTTP 409' "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  assert_equal "$(grep runs/1 "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" | cut -f2)" deleted
  # A deleted run is judged: the next run inside the age asks GitHub nothing about it.
  rm -f "$HOME/gh.calls"
  run "$SH" ghost-runs
  assert_output ''
  [ ! -e "$HOME/gh.calls" ]
  # A DELETE GitHub refuses is cancel-failed with its answer, logged once, and tried again each run.
  rm -f "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" "$FLEET_SHEPHERD_DIR/log.md" "$HOME/gh.calls"
  local refused='delete: gh: Forbidden (HTTP 403)'
  STUB_DELETE_ERROR=1 run "$SH" ghost-runs
  assert_line "ghost-runs: cancel-failed https://github.com/o/r/actions/runs/1 (48h; $refused)"
  STUB_DELETE_ERROR=1 run "$SH" ghost-runs
  assert_line "ghost-runs: cancel-failed https://github.com/o/r/actions/runs/1 (48h; $refused)"
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 2
  run grep -cF "ghost run https://github.com/o/r/actions/runs/1: cancel-failed, queued 48h with no jobs ($refused); tried again each run" "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  run "$SH" ghost-runs
  assert_line 'ghost-runs: deleted https://github.com/o/r/actions/runs/1 (48h)'
}

@test "ghost-runs: a delete GitHub answers 403 is undeletable, logged once and not asked about again inside the age (ask VBMlNu: hold)" {
  ghost_setup
  export FLEET_SHEPHERD_GHOST_CANCEL=1 STUB_CANCEL_REFUSED=1 STUB_FORCE_REFUSED=1 STUB_DELETE_FAILED=1
  local refused='delete: gh: Could not delete the workflow run (HTTP 403)'
  run "$SH" ghost-runs
  assert_line "ghost-runs: undeletable https://github.com/o/r/actions/runs/1 (48h; $refused)"
  run grep -cF "ghost run https://github.com/o/r/actions/runs/1: undeletable, queued 48h with no jobs ($refused)" "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  # Judged: the next run inside the age makes no GitHub call about it.
  rm -f "$HOME/gh.calls"
  run "$SH" ghost-runs
  assert_output ''
  [ ! -e "$HOME/gh.calls" ]
  # A day on, it is asked again once, and the rundown line is not repeated.
  local day=$(( $(date +%s) - 25 * 3600 ))
  sed -i "s/^[0-9]*\t/$day\t/" "$FLEET_SHEPHERD_DIR/ghost-runs.tsv"
  run "$SH" ghost-runs
  assert_line "ghost-runs: undeletable https://github.com/o/r/actions/runs/1 (48h; $refused)"
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 1
  run grep -c 'ghost run .*undeletable' "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  # A GitHub that lets the delete through ends it.
  unset STUB_DELETE_FAILED
  sed -i "s/^[0-9]*\t/$(( day - 90000 ))\t/" "$FLEET_SHEPHERD_DIR/ghost-runs.tsv"
  run "$SH" ghost-runs
  assert_line 'ghost-runs: deleted https://github.com/o/r/actions/runs/1 (48h)'
}

@test "ghost-runs: a ghost that takes a job before the delete is kept, and one GitHub stops answering about is asked again; neither is deleted" {
  ghost_setup
  export FLEET_SHEPHERD_GHOST_CANCEL=1 STUB_CANCEL_REFUSED=1 STUB_FORCE_REFUSED=1
  STUB_AFTER_FORCE=job run "$SH" ghost-runs
  assert_success
  assert_line 'ghost-runs: kept https://github.com/o/r/actions/runs/1 (1 jobs)'
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 0
  assert_equal "$(grep runs/1 "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" | cut -f2)" kept
  [ ! -e "$FLEET_SHEPHERD_DIR/log.md" ] || ! grep -q 'ghost run' "$FLEET_SHEPHERD_DIR/log.md"
  # The second read failing judges nothing: no delete, no verdict, asked again next run.
  rm -f "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" "$HOME/gh.calls"
  STUB_AFTER_FORCE=down run "$SH" ghost-runs
  assert_success
  assert_line 'ghost-runs: GitHub did not answer, asked again next run: https://github.com/o/r/actions/runs/1 (run unreadable)'
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 0
  run grep -c 'runs/1' "$FLEET_SHEPHERD_DIR/ghost-runs.tsv"
  assert_output 0
}

@test "ghost-runs: a cancel refused for another reason is cancel-failed, logged once and tried again; GitHub down judges nothing" {
  ghost_setup
  export FLEET_SHEPHERD_GHOST_CANCEL=1 STUB_CANCEL_DENIED=1
  run "$SH" ghost-runs
  # GitHub's refusal is in the verdict line, the ledger and the one log line (ar-244).
  assert_line 'ghost-runs: cancel-failed https://github.com/o/r/actions/runs/1 (48h; gh: Forbidden (HTTP 403))'
  assert_equal "$(cut -f2- "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" | grep runs/1)" \
    "$(printf 'cancel-failed\thttps://github.com/o/r/actions/runs/1\t48h; gh: Forbidden (HTTP 403)')"
  # A 403 is no "not cancellable": force-cancel is for a run that ignores cancel.
  run grep -c 'force-cancel' "$HOME/gh.calls"
  assert_output 0
  run "$SH" ghost-runs
  assert_line 'ghost-runs: cancel-failed https://github.com/o/r/actions/runs/1 (48h; gh: Forbidden (HTTP 403))'
  run grep -c 'ghost run https://github.com/o/r/actions/runs/1: cancel-failed, queued 48h with no jobs (gh: Forbidden (HTTP 403))' "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  # A run cancel calls not cancellable and force-cancel refuses for another reason names the
  # force-cancel answer, and is never deleted: only a 409 on both cancels is.
  unset STUB_CANCEL_DENIED
  rm -f "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" "$FLEET_SHEPHERD_DIR/log.md" "$HOME/gh.calls"
  STUB_CANCEL_REFUSED=1 STUB_FORCE_DENIED=1 run "$SH" ghost-runs
  local refused='force-cancel: gh: Forbidden (HTTP 403)'
  assert_line "ghost-runs: cancel-failed https://github.com/o/r/actions/runs/1 (48h; $refused)"
  assert_equal "$(grep runs/1 "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" | cut -f4)" "48h; $refused"
  run grep -cF "ghost run https://github.com/o/r/actions/runs/1: cancel-failed, queued 48h with no jobs ($refused)" "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 0
  export STUB_CANCEL_DENIED=1
  # GitHub not answering writes no verdict, and one line names every run asked again.
  rm -f "$FLEET_SHEPHERD_DIR/ghost-runs.tsv"
  STUB_GH_DOWN=1 run "$SH" ghost-runs
  assert_success
  assert_output 'ghost-runs: GitHub did not answer, asked again next run: https://github.com/o/r/actions/runs/1 (run unreadable) https://github.com/o/r/actions/runs/2 (run unreadable) https://github.com/o/r/actions/runs/3 (run unreadable)'
  [ ! -s "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" ]
  # A value that is not 0 or 1 says so and runs dry.
  FLEET_SHEPHERD_GHOST_CANCEL=yes run "$SH" ghost-runs
  assert_line "ghost-runs: FLEET_SHEPHERD_GHOST_CANCEL is 'yes', not 0 or 1, so this is a dry run"
  assert_line 'ghost-runs: would-cancel https://github.com/o/r/actions/runs/1 (48h)'
}

@test "ghost-runs: an unreadable exporter judges nothing, and every shepherd run calls it" {
  ghost_setup
  STUB_PROM_FAIL=1 run "$SH" ghost-runs
  assert_failure 1
  assert_output 'ghost-runs: the runner exporter is unreadable, so no run was judged'
  [ ! -e "$HOME/gh.calls" ]
  doc '[]'
  run "$SH" run
  assert_line 'ghost-runs: would-cancel https://github.com/o/r/actions/runs/1 (48h)'
}

# --- session budgets: checkpoints, not walls ---------------------------------------------------
# budget_setup: claude-acct answers cost from STUB_COST and records parks (STUB_PARK_BUSY refuses
# one as mid-turn); agent-queue shows item q1 with STUB_TASK and two earlier sessions.
budget_setup() {
  stub claude-acct 'case "$1" in
  cost) printf "%s" "${STUB_COST-}" ;;
  park) shift; echo "$*" >> "$HOME/park.calls"
        [ -z "${STUB_PARK_BUSY:-}" ] || { echo "claude-acct: park: $1: busy mid-turn; park it once the turn ends" >&2; exit 1; } ;;
esac'
  stub agent-queue '[ "$1 $2" = "show q1" ] || exit 1
jq -n --arg t "${STUB_TASK:-a task}" "{slug: \"q1\", task: \$t, sessions: \"s-old1 s-old2\"}"'
}
# brow <bucket>: a queue session row for item q1
brow() { jq -n --arg b "$1" '{target:"lab/w-agent-1:1", bucket:$b, nudged:false, escalated:true, labels:[], session_id:"s-now", dispatch:"dotfiles: q1"}'; }
parks() { cat "$HOME/park.calls" 2>/dev/null | grep -c . || true; }

@test "budget <task text> prints the size and budget of its #size/ tag, and no text fails" {
  run "$SH" budget 'do it #size/l'
  assert_success
  assert_output "l 50"
  run "$SH" budget 'do it #size/large'
  assert_success
  assert_output "unsized 25"
  run "$SH" budget
  assert_failure
}

@test "budget: a WORKING session past its budget carries on, logged once per checkpoint, and is not parked" {
  budget_setup
  doc "[$(brow WORKING)]"
  export STUB_COST='{"s-old1":10,"s-old2":8,"s-now":9,"other":500}'   # $27: 1x of the unsized $25
  run checked
  run checked
  assert_equal "$(grep -c 'budget: lab/w-agent-1:1 (q1 spent \$27, 1x its \$25 unsized budget), still working: carries on to 2x' "$FLEET_SHEPHERD_DIR/log.md")" 1
  assert_equal "$(parks)" 0
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
  export STUB_COST='{"s-now":51}'   # the next checkpoint is news again
  run checked
  grep -q 'q1 spent \$51, 2x its \$25 unsized budget), still working: carries on to 3x' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "budget: a STALLED session at its size budget is parked and paged once; an unpark buys one more budget" {
  budget_setup
  doc "[$(brow STALLED)]"
  export STUB_TASK='feat(x): y #size/s' STUB_COST='{"s-old1":7,"s-now":6}'   # $13 past the s $12
  run checked
  run checked
  assert_equal "$(parks)" 1
  # The park names its owner, so unpark --all and the pace line leave it to the human it pages.
  assert_equal "$(cat "$HOME/park.calls")" 'lab/w-agent-1:1 --why budget'
  grep -q 'budget: parked lab/w-agent-1:1 (q1 spent \$13, 1x its \$12 s budget, STALLED)' "$FLEET_SHEPHERD_DIR/log.md"
  assert_equal "$(grep -c 'lab/w-agent-1:1 parked at its budget' "$HOME/pages")" 1
  grep -q 'claude-acct unpark lab/w-agent-1:1' "$HOME/pages"
  export STUB_COST='{"s-now":25}'   # resumed and spent a second budget: the next checkpoint parks again
  run checked
  assert_equal "$(parks)" 2
}

@test "budget: WORKING past the last extension parks once its turn ends: one page, retried until it takes" {
  budget_setup
  doc "[$(brow WORKING)]"
  export STUB_COST='{"s-now":80}' STUB_PARK_BUSY=1   # 3x of $25
  run checked
  run checked
  assert_equal "$(parks)" 2
  grep -q 'budget: lab/w-agent-1:1 (q1 spent \$80, 3x its \$25 unsized budget, WORKING) parks once its turn ends' "$FLEET_SHEPHERD_DIR/log.md"
  unset STUB_PARK_BUSY
  run checked
  assert_equal "$(parks)" 3
  grep -q 'budget: parked lab/w-agent-1:1' "$FLEET_SHEPHERD_DIR/log.md"
  assert_equal "$(grep -c . "$HOME/pages")" 1
  run checked
  assert_equal "$(parks)" 3
}

@test "budget: a session waiting on the human is only logged, and an unread cost takes no checkpoint" {
  budget_setup
  doc "[$(brow NEEDS)]"
  export STUB_COST=''
  run checked
  [ ! -e "$FLEET_SHEPHERD_DIR/.budget" ] || [ ! -s "$FLEET_SHEPHERD_DIR/.budget" ]
  export STUB_COST='{"s-now":30}'
  run checked
  assert_equal "$(parks)" 0
  grep -q 'budget: lab/w-agent-1:1 (q1 spent \$30, 1x its \$25 unsized budget), NEEDS: not parked, it is not spending' "$FLEET_SHEPHERD_DIR/log.md"
}

# --- a session waiting on CI or its landing turn parks, never idles (ar-5871) ---------------------
# pr_setup: claude-acct records parks (STUB_PARK_BUSY refuses one as mid-turn); agent-queue shows item q1
# with its PR recorded as open_pr, as agent-land leaves it before the checks.
pr_setup() {
  stub claude-acct 'case "$1" in
  park) shift; echo "$*" >> "$HOME/park.calls"
        [ -z "${STUB_PARK_BUSY:-}" ] || { echo "claude-acct: park: $1: busy mid-turn; park it once the turn ends" >&2; exit 1; } ;;
esac'
  stub agent-queue '[ "$1 $2" = "show q1" ] || exit 1
echo "{\"slug\":\"q1\",\"open_pr\":\"o/r#12\"}"'
}
# prrow [extra json]: a dispatched session quiet 70m (FLEET_IDLE_CLOSE_MIN is 60) with q1's PR 12 open and its checks pending
prrow() { crow 1 WORKING keep "$(jq -c -n --argjson x "${1:-{\}}" \
  '{dispatch:"dotfiles: q1", item:{slug:"q1", is:"own", row:null}, pr:"12", pr_state:"OPEN", ci:"PENDING", idle_min:70} + $x')"; }

@test "pr park: a session quiet past the idle close with its PR open and checks pending is parked why=pr, not typed a close" {
  pr_setup
  doc "[$(prrow)]"
  STUB_PANE="$IDLE" run "$SH" check
  assert_equal "$(cat "$HOME/park.calls")" 'lab/1:1 --why pr --for q1 --pr o/r#12'
  grep -q 'pr park: parked lab/1:1 on o/r#12' "$FLEET_SHEPHERD_DIR/log.md"
  refute_output --partial 'nudge'
  [ ! -s "$HOME/panel.calls" ]
  ! grep -q '^mark ' "$HOME/sessions.calls"
}

@test "pr park: a PR waiting in the landing lane (checks green, wait_min set) is parked on the PR the gate names, not nudged" {
  pr_setup
  doc "[$(prrow '{"ci":"PASS","wait_min":25,"wait_repo":"kblack0610/home-config","wait_pr":"1777"}')]"
  run "$SH" check
  assert_equal "$(cat "$HOME/park.calls")" 'lab/1:1 --why pr --for q1 --pr kblack0610/home-config#1777'
  refute_output --partial 'nudge'
}

@test "pr park: a gate in another repo with no PR named is not joined to the session's own PR number" {
  pr_setup
  doc "[$(prrow '{"ci":"PASS","wait_min":25,"wait_repo":"kblack0610/home-config"}')]"
  run "$SH" check
  assert_equal "$(cat "$HOME/park.calls")" 'lab/1:1 --why pr --for q1 --pr o/r#12'
}

@test "pr park: a quiet session with no open PR, a red PR, a short quiet, an ask or green checks outside the lane is not parked" {
  pr_setup
  doc "[$(prrow '{"pr_state":null,"ci":null}')]";                         run "$SH" check
  doc "[$(prrow '{"pr_state":"MERGED"}')]";                               run "$SH" check
  doc "[$(prrow '{"ci":"FAIL"}')]";                                       run "$SH" check
  doc "[$(prrow '{"ci":"PASS"}')]";                                       run "$SH" check
  doc "[$(prrow '{"idle_min":59}')]";                                     run "$SH" check
  doc "[$(prrow '{"own_asks":1}')]";                                      run "$SH" check
  doc "[$(prrow '{"in_plan_mode":true}')]";                               run "$SH" check
  doc "[$(prrow '{"dispatch":null}')]";                                   run "$SH" check
  doc "[$(prrow '{"labels":["manual"]}')]";                               run "$SH" check
  doc "[$(prrow '{"bucket":"NEEDS"}')]";                                  run "$SH" check
  [ ! -e "$HOME/park.calls" ]
}

@test "pr park: a quiet DONE session with no open PR still takes the existing close path" {
  pr_setup
  doc "[$(crow 1 DONE now '{"dispatch":"dotfiles: q1","item":{"slug":"q1","is":"own","row":null},"pr_state":"MERGED","idle_min":70}')]"
  STUB_PANE="$IDLE" run "$SH" check
  [ ! -e "$HOME/park.calls" ]
  run typed
  assert_output 'send --wait 0 --pane lab/%1 /wind-down auto'
}

@test "pr park: a park refused because its turn is running is retried every sample, logged once, never closed, and takes when the turn ends" {
  pr_setup
  doc "[$(prrow)]"
  export STUB_PARK_BUSY=1
  STUB_PANE="$IDLE" run "$SH" check
  STUB_PANE="$IDLE" run "$SH" check
  assert_equal "$(grep -c . "$HOME/park.calls")" 2
  assert_equal "$(grep -c 'pr park: lab/1:1 waits on o/r#12 (q1) and parks once its turn and background shells end' "$FLEET_SHEPHERD_DIR/log.md")" 1
  [ ! -s "$HOME/panel.calls" ]
  unset STUB_PARK_BUSY
  STUB_PANE="$IDLE" run "$SH" check
  assert_equal "$(grep -c . "$HOME/park.calls")" 3
  grep -q 'pr park: parked lab/1:1 on o/r#12' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "pr park: a refusal that is not a busy turn is logged once and tried again; an item whose PR is not recorded is skipped" {
  pr_setup
  stub claude-acct '[ "$1" = park ] || exit 0; shift; echo "$*" >> "$HOME/park.calls"; echo "claude-acct: park: o/r#12 is not open in the PR store" >&2; exit 1'
  doc "[$(prrow)]"
  run "$SH" check
  run "$SH" check
  assert_equal "$(grep -c . "$HOME/park.calls")" 2
  assert_equal "$(grep -c 'pr park: could not park lab/1:1 on o/r#12 (q1): o/r#12 is not open in the PR store' "$FLEET_SHEPHERD_DIR/log.md")" 1
  : > "$HOME/park.calls"
  doc "[$(prrow '{"pr":"99"}')]"
  run "$SH" check
  [ ! -s "$HOME/park.calls" ]
}

@test "a why=pr park is no pace line: the PR event resumes it, not unpark each on a CLEAR machine" {
  doc "[$(prow lab/p:1), $(prow lab/q:1 'dotfiles: q2')]"
  export CLAUDE_ACCT_PARKED_DIR="$HOME/parked"; mkdir -p "$CLAUDE_ACCT_PARKED_DIR"
  printf 'session=p\ntarget=lab/p:1\nwhy=pr\npr=o/r#12\n' > "$CLAUDE_ACCT_PARKED_DIR/p"
  run "$SH" due
  assert_output 'pace: parked lab/q:1 while the machine reads CLEAR with no hold; then: claude-acct unpark each'
}

@test "lean start: a pass gets the conf's PASS_TOOLS and lists by name only every skill and command the routing table names no row for" {
  mkdir -p "$HOME/.claude/skills/shepherd" "$HOME/.claude/skills/fleet-pace" "$HOME/.claude/skills/bug-bash" "$HOME/.claude/commands/my"
  touch "$HOME/.claude/skills/shepherd/SKILL.md" "$HOME/.claude/skills/fleet-pace/SKILL.md" "$HOME/.claude/skills/bug-bash/SKILL.md" "$HOME/.claude/commands/my/autopilot.md"
  doc "[$(row a STALLED false false)]"
  PASS_TOOLS=Bash,Read,Skill run "$SH" run
  assert_success
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  run cat "$HOME/run.args"
  assert_line --index 4 --tools
  assert_line --index 5 Bash,Read,Skill
  assert_line --index 6 --settings
  assert_equal "$(sed -n 8p "$HOME/run.args" | jq -c .)" '{"skillOverrides":{"bug-bash":"name-only","my:autopilot":"name-only"}}'
  # a list that is not tool names starts the pass with every tool and says why, never a broken flag
  idle_pass; doc "[$(row b STALLED false false)]"
  PASS_TOOLS='Bash Read' run "$SH" run
  assert_output --partial 'PASS_TOOLS is not a comma list of tool names'
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  run cat "$HOME/run.args"
  refute_line --tools
  assert_line --index 4 --settings
  # Negative control: with no PASS_TOOLS and every skill in the table, the pass starts as before
  rm -r "$HOME/.claude/skills/bug-bash" "$HOME/.claude/commands"
  idle_pass; doc "[$(row c STALLED false false)]"
  "$SH" run >/dev/null
  bash "$FLEET_SHEPHERD_DIR/.pass.sh"
  run cat "$HOME/run.args"
  refute_line --tools
  refute_line --settings
}

@test "canary lane: every CANARY_EVERY-th pass runs on CANARY_MODEL, and passes.tsv scores each pass's lane from the due lines" {
  export MODEL=claude-opus-5-5 CANARY_MODEL=claude-sonnet-5-5 CANARY_EVERY=3
  model_of() { grep -oP '^export MODEL=\K.*' "$FLEET_SHEPHERD_DIR/.pass.sh"; }
  doc "[$(row a STALLED false false), $(row b STALLED false false)]"
  run "$SH" run
  assert_equal "$(model_of)" claude-opus-5-5
  # the pass nudged a (gone now) and left b as it was (owed); a run the debounce holds in between
  # prunes a from .handed, and the score still counts it, from the pass's own lane file
  doc "[$(row b STALLED false false)]"
  FLEET_SHEPHERD_DEBOUNCE_MIN=30 FLEET_SHEPHERD_URGENT_RE='^$' run "$SH" run
  assert_output --partial 'none urgent'
  refute_output --partial 'started pass'
  run grep -c '^nudge STALLED: a' "$FLEET_SHEPHERD_DIR/.handed"
  assert_output 0
  run "$SH" run  # a pass with no transcript is STALLED (exit 1); this test reads its lane, not its verdict
  assert_equal "$(model_of)" claude-opus-5-5
  assert_equal "$(cut -f5- "$FLEET_SHEPHERD_DIR/passes.tsv")" "$(printf 'claude-opus-5-5\t1\t0\t1\t0\t0\tnudge STALLED')"
  # the third pass is the canary's; a nudge whose session is due an escalation now (only NEEDS escalates) did not move it
  doc "[$(row c STALLED false false)]"
  run "$SH" run
  assert_equal "$(model_of)" claude-sonnet-5-5
  doc "[$(row c NEEDS true false)]"
  run "$SH" run
  assert_output --partial 'escalate NEEDS: c r-c; then: fleet-sessions escalate c "f-c"'
  assert_equal "$(model_of)" claude-opus-5-5
  assert_equal "$(sed -n 3p "$FLEET_SHEPHERD_DIR/passes.tsv" | cut -f5-)" "$(printf 'claude-sonnet-5-5\t1\t1\t0\t0\t0\t-')"
  # Negative control: no CANARY_MODEL, no canary
  unset CANARY_MODEL
  doc "[$(row d STALLED false false)]"
  run "$SH" run; run "$SH" run
  assert_equal "$(model_of)" claude-opus-5-5
}

@test "canary lane: a park the pass made counts wrong only when the pace line names that session exactly" {
  export CLAUDE_ACCT_PARKED_DIR="$HOME/parked"; mkdir -p "$CLAUDE_ACCT_PARKED_DIR"
  doc "[$(row a STALLED false false)]"
  "$SH" run >/dev/null
  local id; id="$(pass_id)"; live "$id" idle
  aged 1
  # while it ran it parked lab/q (named on a clear machine, once by session and once as <session>:%<pane> with its target) and p and hub:2 (named nowhere)
  touch "$CLAUDE_ACCT_PARKED_DIR/q" "$CLAUDE_ACCT_PARKED_DIR/p" "$CLAUDE_ACCT_PARKED_DIR/hub:2"
  printf "target=lab/q:1\n" > "$CLAUDE_ACCT_PARKED_DIR/z:%9"
  doc "[$(jq -c '.bucket = "PARKED" | .target = "lab/q:1" | .pane = "%9"' <<<"$(row q DONE true true)"), $(row b STALLED false false)]"
  run "$SH" run
  assert_output --partial 'pace: parked lab/q:1 [%9] while the machine reads CLEAR'
  assert_equal "$(grep -P "\t$id\t" "$FLEET_SHEPHERD_DIR/passes.tsv" | cut -f9,10)" "$(printf '2\t4')"
}

# paned <target> <bucket> <pane>: a session row whose fact does not name its target, so only the
# target differs between two renumberings of the same window
paned() { row "$1" "$2" false false | jq -c --arg p "$3" '.pane = $p | .fact = "stalled"'; }

@test "a session line keeps its identity when the window renumbers: the pane id, not the index, keys it" {
  doc "[$(paned hub/demo:5 STALLED %7)]"
  run checked
  assert_output 'nudge STALLED: hub/demo:5 [%7] stalled'
  # renumber-windows closed an earlier window: same pane, now :4. It is the line the pass was
  # handed and left, so it comes back owed, not as a new line.
  doc "[$(paned hub/demo:4 STALLED %7)]"
  run checked
  assert_output 'unhandled: nudge STALLED: hub/demo:4 [%7] stalled'
  "$SH" skip 'nudge STALLED: hub/demo:4 [%7] stalled' 'waits on purpose'
  doc "[$(paned hub/demo:3 STALLED %7)]"
  run checked
  assert_failure 1
  # Negative control: another pane at the same index is another session, and a new line
  doc "[$(paned hub/demo:3 STALLED %8)]"
  run checked
  assert_output 'nudge STALLED: hub/demo:3 [%8] stalled'
}

@test "a skip written after the windows renumber still lands: the line check printed names an index that has moved" {
  doc "[$(paned hub/dotfiles:6 STALLED %37), $(paned hub/dotfiles:15 STALLED %41)]"
  run checked
  assert_output 'nudge STALLED: hub/dotfiles:6 [%37] stalled
nudge STALLED: hub/dotfiles:15 [%41] stalled'
  # 2026-11-13: earlier windows closed between check and skip (:6 -> :4, :15 -> :13), and :13 is
  # where another session was. The pass copies the lines check printed, and they still match.
  doc "[$(paned hub/dotfiles:4 STALLED %37), $(paned hub/dotfiles:13 STALLED %41)]"
  run "$SH" skip 'nudge STALLED: hub/dotfiles:6 [%37] stalled' 'waits on purpose'
  assert_success
  run "$SH" skip 'nudge STALLED: hub/dotfiles:15 [%41] stalled' 'waits on purpose'
  assert_success
  run checked
  assert_failure 1
  # Negative control: a pane that was never due is refused, whatever index it names
  run "$SH" skip 'nudge STALLED: hub/dotfiles:13 [%99] stalled' 'nope'
  assert_failure 2
}

@test "a limit line is keyed by its pane: a skip survives the renumbering, another pane at the index is a new line" {
  doc "[$(acct_row hub/dotfiles:3 %19 waiting main)]"
  STUB_ACCTS="$(accts true 100 40)" run checked
  assert_output 'limit: hub/dotfiles:3 [%19] on main, out of usage, is in a dialog; then: list it for the human, and fleet-shepherd skip it'
  "$SH" skip 'limit: hub/dotfiles:3 [%19] on main, out of usage, is in a dialog; then: list it for the human, and fleet-shepherd skip it' 'listed'
  doc "[$(acct_row hub/dotfiles:2 %19 waiting main)]"
  STUB_ACCTS="$(accts true 100 40)" run checked
  assert_failure 1
  # Negative control: another pane at the index is another session, and a new line
  doc "[$(acct_row hub/dotfiles:2 %20 waiting main)]"
  STUB_ACCTS="$(accts true 100 40)" run checked
  assert_output --partial 'limit: hub/dotfiles:2 [%20] on main'
}

@test "a pane stopped on the usage limit is keyed by its pane id too" {
  doc "[$(idle_row lab/agent-1:3 %5 9)]"
  STUB_PANE='You have hit your weekly limit\n' run checked
  assert_output 'limit: lab/agent-1:3 [%5] stopped on the usage limit'
  "$SH" skip 'limit: lab/agent-1:3 [%5] stopped on the usage limit' 'listed'
  doc "[$(idle_row lab/agent-1:2 %5 9)]"
  STUB_PANE='You have hit your weekly limit\n' run checked
  assert_failure 1
}

@test "a pace line keys each parked target by its pane id, so a renumbered window is the same line" {
  doc "[$(prow lab/p:3 | jq -c '.pane = "%8"'), $(prow lab/q:4 | jq -c '.pane = "%9"')]"
  run checked
  assert_output 'pace: parked lab/p:3 [%8], lab/q:4 [%9] while the machine reads CLEAR with no hold; then: claude-acct unpark each'
  "$SH" skip 'pace: parked lab/p:3 [%8], lab/q:4 [%9] while the machine reads CLEAR with no hold; then: claude-acct unpark each' 'held on purpose'
  doc "[$(prow lab/p:2 | jq -c '.pane = "%8"'), $(prow lab/q:3 | jq -c '.pane = "%9"')]"
  run checked
  assert_failure 1
}

@test "an overdue line keeps its identity while its basis count grows: a skip still matches" {
  phase s1 shell 40 200
  sed -i 's/"fact":"f"/"fact":"f","pane":"%3"/' "$HOME/rows"
  sed -i 's/"basis":"b"/"basis":"project-median(274) x1.06 (n=1019)"/' "$HOME/eta"
  sed -i "s/t-s1/hub\/demo:2/" "$HOME/rows" "$HOME/eta"
  phases_doc
  run checked
  assert_output --partial "overdue: hub/demo:2 [%3] phase 2/4 'P2 the thing' open 200m, expected 40m (project-median(274) x1.06 (n=1019))"
  "$SH" skip "overdue: hub/demo:2 [%3] phase 2/4 'P2 the thing' open 200m, expected 40m (project-median(274) x1.06 (n=1019))" 'moving'
  # a phase closed elsewhere: n grows, the age moves, the line is the same one
  sed -i 's/n=1019/n=1020/; s/x1.06/x1.07/' "$HOME/eta"
  sed -i 's/demo:2/demo:1/' "$HOME/rows" "$HOME/eta"   # renumber-windows closed an earlier window
  phases_doc
  run checked
  assert_failure 1
}

@test "canary lane: a nudge to a pane-tagged session that is due an escalation now still scores as survived" {
  export MODEL=claude-opus-5-5 CANARY_MODEL=claude-sonnet-5-5 CANARY_EVERY=1
  doc "[$(paned lab/c:3 STALLED %4)]"
  run "$SH" run
  doc "[$(paned lab/c:2 NEEDS %4 | jq -c '.nudged = true')]"
  run "$SH" run
  assert_output --partial 'escalate NEEDS: lab/c:2 [%4]'
  assert_equal "$(sed -n 1p "$FLEET_SHEPHERD_DIR/passes.tsv" | cut -f5-)" "$(printf 'claude-sonnet-5-5\t1\t1\t0\t0\t0\t-')"
}

@test "a scored pass's measured cost is one calls.jsonl line under the runner's name, and the day budget over those lines holds the next pass" {
  export AGENTCTL_CALLS="$AGENTCTL_STATE_DIR/calls.jsonl"
  doc "[$(row a STALLED false false)]"
  "$SH" run >/dev/null
  local a; a="$(pass_id)"
  STUB_USAGE="$(jq -nc --arg s "$a" '{session_id:$s, cost_usd:0.85, usage_source:"otel", duration_s:300,
    cost_by_model:{"claude-opus-5-5":0.84, "claude-haiku-5-5":0.01},
    tokens:{input:10, output:9000, cacheRead:1000000, cacheCreation:62000}}')" run "$SH" run
  assert_output --partial 'started pass'
  run jq -c '[.agent, .session_id == "'"$a"'", .cost_usd, ."gen_ai.request.model", .cache_read_tokens]' "$AGENTCTL_CALLS"
  assert_output '["shepherd-test",true,0.85,"claude-opus-5-5",1000000]'
  # Negative control: a pass with no measured cost writes no line, never a $0 one, and says so
  run "$SH" run
  assert_output --partial 'has no measured cost (agent-usage source: none)'
  assert_equal "$(grep -c . "$AGENTCTL_CALLS")" 1
  # over BUDGET_DAY_USD today: no new pass, the stop says why and pages the raise
  local n; n="$(starts)"
  BUDGET_DAY_USD=0.5 run "$SH" run
  assert_success
  assert_output --partial 'over its daily budget: $0.85 of $0.5 (BUDGET_DAY_USD)'
  assert_output --partial 'no new pass'
  assert_equal "$(starts)" "$n"
  grep -q 'stopped at its budget' "$HOME/pages" || fail "$(cat "$HOME/pages" 2>/dev/null)"
  # Negative control: a hand run (no AGENTCTL_NAME) is not an automated lane, so it is not held
  AGENTCTL_NAME='' BUDGET_DAY_USD=0.5 run "$SH" run
  assert_output --partial 'started pass'
}

@test "a pane tag inside a fact is part of the fact: only the target's tag is rewritten in the key" {
  doc "[$(paned hub/demo:2 STALLED %7 | jq -c '.fact = "see foo/bar [%9]"')]"
  run checked
  assert_output 'nudge STALLED: hub/demo:2 [%7] see foo/bar [%9]'
  "$SH" skip 'nudge STALLED: hub/demo:2 [%7] see foo/bar [%9]' 'waits'
  assert_equal "$(cut -f1 "$FLEET_SHEPHERD_DIR/.skipped")" 'nudge STALLED: hub/%7 see foo/bar [%9]'
}

@test "an unhandled page names the window the line is about, not only its pane id" {
  doc "[$(paned hub/demo:2 NEEDS %7)]"
  export STUB_TRIPPED=''
  "$SH" check >/dev/null
  "$SH" check >/dev/null
  sed -i 's/\t[0-9]*$/\t1000/' "$FLEET_SHEPHERD_DIR/.handed"
  "$SH" check >/dev/null
  run grep 'escalate NEEDS' "$HOME/pages"
  assert_output --partial '-r tmux:hub/demo:2 unhandled'
  assert_output --partial 'escalate NEEDS: hub/demo:2 [%7]'
}

@test "a LANDED or STALLED row whose close verdict is now gets no bucket nudge: close_sample types its close" {
  # The one quiet timer closes a stalled session with nothing to land; it is typed /wind-down auto,
  # not told to fix a state the close flow already reads as closable.
  doc "[$(row a STALLED false false '[]' now), $(row b STALLED false false '[]' now), $(row c STALLED false false)]"
  run "$SH" due
  assert_success
  assert_output 'nudge STALLED: c f-c'
}
