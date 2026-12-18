#!/usr/bin/env bats
# fleet-shepherd check (lib/check.sh): what is due and the check pass: due lines, skip, stuck, stats, findings, overdue phases, usage limits and trips.
# fleet-shepherd is the scheduled shepherd's gate; every collaborator is a stub. The setup and stubs every fleet_shepherd_*.bats loads are in fleet_shepherd/common.bash.
# shard-seconds: 59 (share of fleet_shepherd.bats, 227.5 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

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

@test "due gives a blind STALLED row no nudge (its facts are missing, not stalled), a sighted one is nudged (ar-8381)" {
  doc "[$(row a STALLED false false | jq -c '. + {blind: true}'), $(row b STALLED false false | jq -c '. + {blind: false}'), $(row c STALLED false false)]"
  run "$SH" due
  assert_success
  refute_output --partial 'f-a'
  assert_line 'nudge STALLED: b f-b'
  assert_line 'nudge STALLED: c f-c'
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
  export FLEET_SHEPHERD_LEASE_MIN=30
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
  export FLEET_SHEPHERD_NEEDS_NUDGE_MIN=120 FLEET_SHEPHERD_LEASE_MIN=30
  needs() { row "$1" NEEDS "$2" true | jq -c --argjson x "$3" '. + {own_asks: 1, activity: "idle", idle_min: 300} + $x'; }
  doc "[$(needs a false '{}'), $(needs b false '{"idle_min": 60}'), $(needs c false '{"activity": "busy"}'),
        $(needs d false '{"own_asks": 0}'), $(needs e true '{}'), $(needs f false '{"labels": ["manual"]}'),
        $(row g NEEDS false false | jq -c '. + {own_asks: 1, activity: "idle", idle_min: 300, reason: "1 pending ask(s)"}'), $(needs h false '{}'),
        $(needs i false '{}'), $(needs j false '{"reason": "1 pending ask(s), carrying on"}'),
        $(needs k false '{"asks": 1, "parked_asks": 1}'), $(needs l false '{"asks": 2, "parked_asks": 1}')]"
  said h human "$(ago 10)" "still here"
  jq -nc --arg at "$(date -d '20 minutes ago' -Iseconds)" '{at:$at, sid:"i", kind:"nudge", fact:"x"}' > "$FLEET_SHEPHERD_DIR/nudges.jsonl"
  run "$SH" due
  assert_success
  # a: idle 5h on its own ask. b: under the threshold; c: carrying on; d: a dialog, no ask of its own;
  # e: already nudged for this fact; f: the human's; g: never escalated, which an ask row
  # never is (ar-2763), so it is nudged the same; h: the human just typed; i: nudged 20m ago, inside the gap;
  # j: carrying on, which overdue_due owns; k: its one ask the human parked, its answer already coming (ar-7872);
  # l: one of its two asks parked, so the other is owed now and it is nudged.
  assert_line 'nudge NEEDS: a f-a'
  assert_line 'nudge NEEDS: g f-g'
  assert_line 'nudge NEEDS: l f-l'
  assert_equal "$(grep -c '^nudge NEEDS' <<<"$output")" 3
  refute_output --partial 'escalate NEEDS: g'
  refute_output --partial 'NEEDS: k'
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

@test "due escalates only NEEDS: a STALLED, DONE, LANDED or CHAT row nudged and unmoved gets no line, only the takeover's page" {
  doc "[$(row a STALLED true false), $(row b DONE true false), $(row c LANDED true false), $(row d CHAT true false), $(row e NEEDS false false)]"
  run "$SH" due
  assert_output 'escalate NEEDS: e r-e; then: fleet-sessions escalate e "f-e"'
}

@test "due gives a STALLED headless opencode run no nudge line, since no channel reaches it: takeover_sample takes it over (ar-9347)" {
  # `opencode run --auto` reads stdin from /dev/null and has no inbox, so its nudge line reached nothing and the pass skipped it.
  doc "[$(row ses_eval1 STALLED false false | jq -c '. + {harness:"opencode"}'), $(row b STALLED false false | jq -c '. + {harness:"opencode"}')]"
  run "$SH" due
  assert_success
  refute_output --partial 'ses_eval1'
  # Negative control: an interactive opencode session (an id gateway_launch never mints) is nudged as before.
  assert_output 'nudge STALLED: b f-b'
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
  phase s6 'PR #7 waiting on the landing queue' 40 500    # a labelled PR with no gate driving it is a landing wait too (ar-8854)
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
  refute_output --partial 'overdue: t-s6'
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

@test "a landing line names the project of the gate's worktree, not the session window's (ar-9013)" {
  # 2026-12-11 hp-victus dotfiles-agent-6 gated a unity-core-playground PR and its landing: line read as a dotfiles wait.
  phase s1 shell 40 500
  phase s2 shell 40 500
  phases_doc
  jq '.sessions |= map(if .session_id == "s1" then . + {open_job:"queue", project:"dotfiles", pr:"88", wait_min:200, landing_queue:4, wait_repo:"o/ucp", wait_pr:"2900", wait_project:"unity-core-playground"}
      elif .session_id == "s2" then . + {open_job:"queue", project:"dotfiles", pr:"89", wait_min:150} else . end)' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  verdicts
  run "$SH" due
  assert_success
  assert_line --partial 'landing: unity-core-playground longest wait t-s1 PR o/ucp#2900 200m, 1 waiting their landing turn'
  assert_line --partial 'landing: dotfiles longest wait t-s2 PR #89 150m, 1 waiting their landing turn'
  refute_output --partial 'landing: dotfiles longest wait t-s1'
}

@test "a landing line names the repo a unity-core session's gate lands in, with that repo's slot holder and queue (ar-10111)" {
  # 2026-12-16 22:50 PST: unity-core sessions landing unity-core-playground PRs from their own worktrees read
  # 'unity-core, 0 PRs in the landing queue' while playground had #3978 in the slot and 2 queued.
  phase s1 shell 40 500
  phase s2 shell 40 500
  phase s3 shell 40 500
  phases_doc
  jq '.sessions |= map(if .session_id == "s1" then . + {open_job:"queue", project:"unity-core", pr:"1301", wait_min:131, landing_queue:2, landing_slot:["3978"], wait_repo:"O/unity-core-playground", wait_pr:"3979", wait_project:"unity-core-playground"}
      elif .session_id == "s2" then . + {open_job:"queue", project:"unity-core", pr:"1302", wait_min:90, landing_queue:2, landing_slot:["3978"], wait_repo:"O/unity-core-playground", wait_pr:"3981", wait_project:"unity-core-playground"}
      elif .session_id == "s3" then . + {open_job:"queue", project:"unity-core", pr:"1303", wait_min:150, landing_queue:0} else . end)' \
    "$FLEET_STATE_FILE" > "$FLEET_STATE_FILE.tmp" && mv "$FLEET_STATE_FILE.tmp" "$FLEET_STATE_FILE"
  verdicts
  run "$SH" due
  assert_success
  assert_line 'landing: unity-core-playground longest wait t-s1 PR O/unity-core-playground#3979 131m, 2 waiting their landing turn, #3978 in the landing slot, 2 PRs in the landing queue; then: read what holds the landing slot and its session; when it is moving, fleet-shepherd skip this line naming it'
  # negative controls: a unity-core session gating its own repo stays a unity-core wait with unity-core's counts
  assert_line --partial 'landing: unity-core longest wait t-s3 PR #1303 150m, 1 waiting their landing turn, 0 PRs in the landing queue;'
  refute_output --partial 'landing: unity-core longest wait t-s1'
  refute_output --partial 'unity-core longest wait t-s3 PR #1303 150m, 1 waiting their landing turn, #3978'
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
    {target:\"lab/ucp-7:2\", session_id:\"s7\", bucket:\"WORKING\", labels:[], pr:\"2913\", idle_min:90, critical:{rows:[\"ucp-2901 #high\"], place:\"behind the slot holder #2918\"}},
    {target:\"lab/ucp-8:2\", session_id:\"s8\", bucket:\"WORKING\", labels:[], pr:\"3799\", wait_min:300, item:{slug:\"ucp-3998\"}, critical:($q + {item:\"ucp-4607\"})},
    {target:\"lab/ucp-9:2\", session_id:\"s9\", bucket:\"WORKING\", labels:[], pr:\"3800\", wait_min:300, item:{slug:\"ucp-4700\"}, critical:($q + {item_priority:\"urgent\"})}]")"
  run "$SH" due
  assert_success
  assert_line 'critical: lab/ucp-1:2 [%12] PR #2935 about 3 of 4 in the landing queue, waited 300m; ucp-2712 #high wait on it; then: agent-queue bump ucp-2709-p1 urgent (gate-line.py seats an urgent item first from its next poll; read the place next pass), or take its landing over from its worktree'
  # the bump names the PR body's Item: slug (critical.item), not the session's own item, and the line says they differ (ar-8844, ar-8845)
  assert_line "critical: lab/ucp-8:2 PR #3799 about 3 of 4 in the landing queue, waited 300m; ucp-2712 #high wait on it; then: agent-queue bump ucp-4607 urgent (gate-line.py seats an urgent item first from its next poll; read the place next pass), or take its landing over from its worktree (the PR body's Item: line names ucp-4607, not this session's item ucp-3998, so the bump targets the PR's)"
  refute_output --partial 'bump ucp-3998'
  # an item already urgent gets the takeover or a skip, not the no-op bump (ar-10113: two passes ran the bump and left the line)
  assert_line 'critical: lab/ucp-9:2 PR #3800 about 3 of 4 in the landing queue, waited 300m; ucp-2712 #high wait on it; then: ucp-4700 is already urgent, so a bump moves nothing: read what holds the landing slot; if it is not moving, take its landing over from its worktree, and when it is moving, fleet-shepherd skip this line naming it'
  refute_output --partial 'bump ucp-4700'
  assert_line 'critical: lab/ucp-2:2 PR #2940 holds the landing slot, idle 75m; ucp-2720 #urgent wait on it; then: read what holds the slot; if it is not moving, take its landing over from its worktree'
  # a PR the slot refused points at the holder, not its own landing (ar-3596)
  assert_line 'critical: lab/ucp-7:2 PR #2913 behind the slot holder #2918, idle 90m; ucp-2901 #high wait on it; then: read #2918, the PR whose landing slot refused this one: if it is not moving, take its landing over from its worktree; the refused PR runs its Checks again once it lets go'
  # under the hour (wait_min wins over idle_min), the human's, or parked: no line
  refute_output --partial 'critical: lab/ucp-3:'
  refute_output --partial 'critical: lab/ucp-4:'
  refute_output --partial 'critical: lab/ucp-5:'
  refute_output --partial 'critical: lab/ucp-6:'
  [ "$(grep -c '^critical: ' <<<"$output")" = 5 ]
  # the line routes to the shepherd
  run "$SH" route 'critical: lab/ucp-1:2 [%12] PR #2935 about 3 of 4 in the landing queue, waited 300m'
  assert_output --partial shepherd
  # it is urgent: a pass starts for it inside the debounce of the last one
  local all; all="$(jq -c .sessions "$FLEET_STATE_FILE")"
  agent_conf_set shepherd FLEET_SHEPHERD_DEBOUNCE_MIN 30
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

@test "a fleet worker's session out of usage moves on its worker over fleet-host-run, aimed at its own server (ar-8762)" {
  doc "[$(acct_row hp-victus@lab/agent-55:1 %5 idle main | jq -c '.host = "hp-victus"'), $(acct_row hub/dotfiles:2 %27 idle main)]"
  STUB_ACCTS="$(accts true 100 40)" run "$SH" due
  assert_success
  # The worker's move names server lab, which the worker's tmux has; hp-victus@lab is no server anywhere.
  assert_output 'limit: hp-victus@lab/agent-55:1 [%5] idle on main, out of usage; then: fleet-host-run hp-victus claude-acct move lab/agent-55:1 --to alt
limit: hub/dotfiles:2 [%27] idle on main, out of usage; then: claude-acct move hub/dotfiles:2 --to alt'
  refute_output --partial 'claude-acct move hp-victus@'
}

@test "a fleet worker's session stopped on its gateway budget is read on its worker and moves there (ar-8762)" {
  printf '%s\n' 'fleet_hosts() { :; }' 'fleet_host_run() { local h="$1"; shift; echo "$h $*" >> "$HOME/ssh.calls"; "$@"; }' > "$SANDBOX/fleet-hosts.sh"
  export FLEET_HOSTS_LIB="$SANDBOX/fleet-hosts.sh"
  doc "[$(acct_row hp-victus@lab/agent-55:1 %5 idle gateway | jq -c '.host = "hp-victus" | .idle_min = 9')]"
  STUB_ACCTS="$(gw_accts false)" STUB_PANE='API Error: 429 Budget has been exceeded! Team=t1 Current cost: 380, Max budget: 250\n' run "$SH" due
  assert_success
  assert_output 'limit: hp-victus@lab/agent-55:1 [%5] stopped on its gateway budget; then: fleet-host-run hp-victus claude-acct move lab/agent-55:1 --to alt'
  # read over the worker's ssh path, on its own server lab
  grep -qx 'hp-victus tmux -L lab capture-pane -p -t %5' "$HOME/ssh.calls"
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
  agent_conf_set shepherd FLEET_SHEPHERD_DEBOUNCE_MIN 60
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
  sed -i 's/^cmd_due() { shep_store due; }$/cmd_due() { echo "cmd_due called" >\&2; return 9; }/' "$c/src/fleet-shepherd/fleet-shepherd"
  grep -q 'cmd_due called' "$c/src/fleet-shepherd/fleet-shepherd"   # the sed matched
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

@test "a pane tag inside a fact is part of the fact: only the target's tag is rewritten in the key" {
  doc "[$(paned hub/demo:2 STALLED %7 | jq -c '.fact = "see foo/bar [%9]"')]"
  run checked
  assert_output 'nudge STALLED: hub/demo:2 [%7] see foo/bar [%9]'
  "$SH" skip 'nudge STALLED: hub/demo:2 [%7] see foo/bar [%9]' 'waits'
  assert_equal "$(cut -f1 "$FLEET_SHEPHERD_DIR/.skipped")" 'nudge STALLED: hub/%7 see foo/bar [%9]'
}
