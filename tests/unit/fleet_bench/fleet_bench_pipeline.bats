#!/usr/bin/env bats
# fleet-bench, the pipeline (lib/chain.sh): WIP, age, flows and drift per step, its --check names, the dispatch why and the snapshot.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 21 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

@test "pipeline: WIP and age per step from the state files, flows from the record, no bottleneck inside the bounds" {
  pipeline_fixture
  run "$SUBJECT" pipeline --json
  assert_success
  run jq -c '[.steps[] | [.step, .wip, .age_p90_min, .in_1h, .out_24h, .ratio]], .drift, .bottleneck' <<<"$output"
  assert_output "$(printf '%s\n' '[["inbox",3,null,2,4,null],["backlog",2,4560,0,1,null],["queued",1,120,1,1,0.67],["running",1,60,1,1,0.5],["review",1,30,1,0,null],["done",1,null,1,0,null]]' 0 null)"
  run "$SUBJECT" pipeline
  assert_success
  assert_line 'queued       1        2h    2h      2h         1/0         2/1        16m   20m      3h'
  assert_line 'bottleneck: none, every step with a bound is inside it'
  assert_line 'growing over 24h: inbox +1, backlog +2, queued +1, running +1, review +1'
  assert_line "drift: 0 queue items the record and the queue folders place apart (it sees queue items from $(at 86400))"
  run "$SUBJECT" chain --check
  assert_success
}

@test "pipeline: queued ages from ready, so a held item counts in WIP but not in the age (ar-1089)" {
  pipeline_fixture
  H=$(item h1 queued high human "{\"queued\":\"$(at 400000)\",\"hold\":\"at:2026-12-01T09:00\"}")
  items_stub "$Q" "$H" "$R" "$V" "$W"
  run "$SUBJECT" pipeline --json
  assert_success
  run jq -c '.steps[] | select(.step == "queued") | [.wip, .age_p90_min, .oldest_min]' <<<"$output"
  assert_output '[2,120,120]'
  # NEGATIVE CONTROL: the same item with a ready (hold released) at its queued time reads days old
  H=$(item h1 queued high human "{\"queued\":\"$(at 400000)\",\"ready\":\"$(at 400000)\"}")
  items_stub "$Q" "$H" "$R" "$V" "$W"
  run "$SUBJECT" pipeline --json
  run jq -c '.steps[] | select(.step == "queued") | [.wip, .age_p90_min]' <<<"$output"
  assert_output '[2,6666]'
}

@test "pipeline: the step furthest past its bound is the bottleneck, and chain --check names it" {
  pipeline_fixture
  echo step_age_p90_queued_max=60 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" pipeline
  assert_line 'bottleneck: queued, age p90 2h against a bound of 1h (2x)'
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'step_age_p90_queued 120 (max 60)'
  # the headline's reason is the first hold: a runnable item is not held, so it is no reason (ar-7622)
  run "$SUBJECT" pipeline --json
  run jq -r '.headline.text' <<<"$output"
  assert_output 'queued, age p90 2h00m (200% of 1h00m).'
  # NEGATIVE CONTROL: with more runnable items than held ones, the hold is still the reason
  at() { date -u -d "@$((T0 - $1))" +%Y-%m-%dT%H:%M:%SZ; }
  items_stub "$Q" "$(item q2 queued high human "{\"queued\":\"$(at 7200)\",\"ready\":\"$(at 7200)\"}")" \
    "$(item q3 queued high human "{\"queued\":\"$(at 7200)\",\"ready\":\"$(at 7200)\",\"hold\":\"after up\"}")" "$R" "$V" "$W"
  run "$SUBJECT" pipeline --json
  run jq -r '.headline.text' <<<"$output"
  assert_output 'queued, age p90 2h00m (200% of 1h00m): after (1).'
}

@test "pipeline: an empty step's age reads 0 to chain --check, not unreadable (ar-7136)" {
  # the queued step holds nothing, in the queue and in the record: no age p90, but WIP read 0
  pipeline_fixture
  items_stub "$R" "$V" "$W"
  jq -c '(.steps[] | select(.step == "queued") | .items) = []' "$RJSON" > "$RJSON.new" && mv "$RJSON.new" "$RJSON"
  run "$SUBJECT" pipeline --json
  assert_success
  run jq -c '.steps[] | select(.step == "queued") | [.wip, .age_p90_min]' <<<"$output"
  assert_output '[0,null]'
  run "$SUBJECT" chain --check --kpi step_age_p90_queued
  assert_success
  assert_output ''
  # NEGATIVE CONTROL: a queue that cannot be read leaves WIP null, and its age stays unreadable, not 0
  # (the whole count: --kpi reads the snapshot the run above wrote)
  export BENCH_ITEMS_CMD=false
  run "$SUBJECT" chain --check
  assert_failure 2
  assert_output --regexp 'unreadable: .*step_age_p90_queued'
}

@test "pipeline: a move the record missed is drift, and chain --check trips on it" {
  # NEGATIVE CONTROL: r1 finished, but its move to done never reached the record
  pipeline_fixture
  items_stub "$Q" "$V" "$W"
  run "$SUBJECT" pipeline --json
  assert_success
  [ "$(jq '.drift' <<<"$output")" = 1 ]
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'chain_drift 1 (max 0)'
  # an item queued after the record began to see queue items, with no event of it, is drift too;
  # one queued before that is older than the record, not missed
  items_stub "$Q" "$V" "$W" "$(item new queued high human "{\"queued\":\"$(at 60)\"}")" "$(item old queued high human "{\"queued\":\"$(at 100000)\"}")"
  run "$SUBJECT" pipeline --json
  [ "$(jq '.drift' <<<"$output")" = 2 ]
}

@test "pipeline: off the lease holder the drift reads the holder's record, never this machine's own (ar-7910)" {
  pipeline_fixture
  export FLEET_HOST=peer FLEET_INVENTORY="$SANDBOX/inventory.yml" FLEET_LEASE=lease-stub
  printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n        holder:\n          ansible_host: 192.0.2.1\n        peer:\n          ansible_host: 192.0.2.2\n' > "$FLEET_INVENTORY"
  printf '#!/usr/bin/env bash\n[ "$1" = holder ] && cat "%s/holder-name"\n' "$SANDBOX" > "$SANDBOX/bin/lease-stub"
  # This machine's own record still holds r1 in review, its move back to running made elsewhere, and x9, an
  # item closed on another machine: two gaps the holder's record does not have.
  jq -c '.steps |= map(if .step == "running" then .items = ["x9"] elif .step == "review" then .items = ["v1", "r1"] else . end)' "$RJSON" > "$SANDBOX/own.json"
  printf '#!/usr/bin/env bash\ncat "${RECORD:-%s}"\n' "$SANDBOX/own.json" > "$SANDBOX/bin/steps-stub"
  # ssh runs the command here, on the holder's record, which took every worker's events in.
  cat > "$SANDBOX/bin/ssh" <<SH
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/ssh.log"
while [ \$# -gt 0 ]; do case "\$1" in -o|-p) shift 2 ;; -*) shift ;; *) break ;; esac; done
shift
RECORD="$RJSON" exec bash -c "\$*"
SH
  chmod +x "$SANDBOX/bin/lease-stub" "$SANDBOX/bin/steps-stub" "$SANDBOX/bin/ssh"
  # NEGATIVE CONTROL: this machine holds the lease, so it reads its own record, both gaps in it.
  echo peer > "$SANDBOX/holder-name"
  run "$SUBJECT" pipeline --json
  assert_success
  [ "$(jq '.drift' <<<"$output")" = 2 ]
  [ ! -e "$SANDBOX/ssh.log" ]
  # Another machine holds it: the holder's record, read over ssh, places every item where the queue does.
  echo holder > "$SANDBOX/holder-name"
  run "$SUBJECT" pipeline --json
  assert_success
  [ "$(jq '.drift' <<<"$output")" = 0 ]
  # two reads cross, each once: the steps record and the chain event log (ingest_path, ar-9017)
  run grep -c 192.0.2.1 "$SANDBOX/ssh.log"
  assert_output 2
  run grep -c steps-stub "$SANDBOX/ssh.log"
  assert_output 1
  run grep -c ingest-record "$SANDBOX/ssh.log"
  assert_output 1
  # A holder that does not answer leaves the drift unread, never this machine's 2.
  printf '#!/usr/bin/env bash\nexit 255\n' > "$SANDBOX/bin/ssh"
  run "$SUBJECT" pipeline --json
  assert_success
  [ "$(jq '.drift' <<<"$output")" = null ]
}

@test "pipeline: an inbox line the record holds open but no inbox holds is inbox drift, and chain --check trips on it" {
  # NEGATIVE CONTROL: the record holds four lines open in the inbox step, the outbox and ## Inbox three
  pipeline_fixture
  run "$SUBJECT" pipeline --json
  assert_success
  [ "$(jq '.inbox_drift' <<<"$output")" = 0 ]
  jq -c '(.steps[] | select(.step == "inbox") | .open) = 4' "$RJSON" > "$RJSON.new" && mv "$RJSON.new" "$RJSON"
  run "$SUBJECT" pipeline --json
  [ "$(jq '.inbox_drift' <<<"$output")" = 1 ]
  run "$SUBJECT" chain --check
  assert_failure 1
  assert_output 'chain_inbox_drift 1 (max 0)'
  # a live line the record never saw added is drift the other way, counted the same
  jq -c '(.steps[] | select(.step == "inbox") | .open) = 1' "$RJSON" > "$RJSON.new" && mv "$RJSON.new" "$RJSON"
  run "$SUBJECT" pipeline --json
  [ "$(jq '.inbox_drift' <<<"$output")" = 2 ]
}

@test "pipeline: an unreadable inbox or a record with no inbox count leaves inbox drift null" {
  pipeline_fixture
  jq -c 'del(.inbox)' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  run "$SUBJECT" pipeline --json
  assert_success
  run jq -c '[.drift, .inbox_drift]' <<<"$output"
  assert_output '[0,null]'
  run "$SUBJECT" chain --check
  assert_failure 2
  assert_output 'unreadable: chain_inbox_drift could not be counted'
  # a record from before notes printed open is no count either
  pipeline_fixture
  jq -c '(.steps[] | select(.step == "inbox")) |= del(.open)' "$RJSON" > "$RJSON.new" && mv "$RJSON.new" "$RJSON"
  run "$SUBJECT" pipeline --json
  [ "$(jq '.inbox_drift' <<<"$output")" = null ]
}

@test "pipeline: an unreadable record leaves flows and drift null and trips nothing, and WIP still reads" {
  pipeline_fixture
  export BENCH_STEPS_CMD=false
  run "$SUBJECT" pipeline --json
  assert_success
  run jq -c '[.drift, .since, (.steps[] | [.wip, .in_1h])]' <<<"$output"
  assert_output '[null,null,[3,null],[2,null],[1,null],[1,null],[1,null],[1,null]]'
  # an unread drift is UNKNOWN to chain --check, not a trip (ar-5413)
  run "$SUBJECT" chain --check
  assert_failure 2
  assert_output 'unreadable: chain_drift chain_inbox_drift could not be counted'
  # the line-per-step shape notes printed before items_since is not a record either
  printf '{"step":"inbox"}\n{"step":"queued"}\n' > "$RJSON"
  export BENCH_STEPS_CMD=steps-stub
  run "$SUBJECT" pipeline --json
  [ "$(jq '.drift' <<<"$output")" = null ]
}

@test "pipeline: the inbox is the board feed's one count, an outbox past one argument's 128 KB cap included (ar-7260, ar-7720)" {
  pipeline_fixture
  # 2000 outbox lines of about 130 bytes (260 KB) and one ## Inbox line on game, all in the feed's .inbox
  OUTBOX="$SANDBOX/outbox.txt"
  seq 1 2000 | awk '{ printf "%0120d %d\n", 0, $1 }' > "$OUTBOX"
  [ "$(wc -c < "$OUTBOX")" -gt 131072 ]
  jq -c --rawfile out "$OUTBOX" '.inbox = {total: 2001, outbox: 2000, sheets: 1, projects: [{project: "game", owner: "human", count: 1}],
    lines: (($out | split("\n") | map(select(. != "") | {source: "outbox", text: .})) + [{source: "sheet", project: "game", text: "a project inbox line"}])}' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  # the intake record saw the first outbox line 2h ago and the ## Inbox line 1h ago, so oldest is 120 minutes
  ev() { jq -cn --arg ts "$(date -d "@$((T0 - $1))" +%FT%T.123456789%:z)" "{ts: \$ts} + $2"; }
  { ev 7200 "{action: \"added\", stage: \"intake\", text: \"$(head -1 "$OUTBOX")\"}"
    ev 3600 '{action: "added", stage: "intake", text: "a project inbox line"}'; } > "$BENCH_INGEST"
  run "$SUBJECT" pipeline --json
  assert_success
  assert_equal "$(jq -c '.steps[] | select(.step == "inbox") | [.wip, .oldest_min]' <<<"$output")" '[2001,120]'
  # NEGATIVE CONTROL: a feed with no .inbox is no count, never the rows alone
  jq -c 'del(.inbox)' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  run "$SUBJECT" pipeline --json
  assert_success
  assert_equal "$(jq -c '.steps[] | select(.step == "inbox") | .wip' <<<"$output")" null
}

@test "pipeline: backlog is the board feed's one count of agent rows no item has picked up, never counted again here (ar-4991, ar-7720)" {
  pipeline_fixture
  run "$SUBJECT" pipeline --json
  assert_success
  # the fixture feed's totals.backlog, whatever rows it lists
  assert_equal "$(jq -c '.steps[] | select(.step == "backlog") | .wip' <<<"$output")" 2
  # NEGATIVE CONTROL: with no profile the ages cannot be read, so the step reads null, never a bare count
  run env BENCH_PROFILE= "$SUBJECT" pipeline --json
  assert_success
  assert_equal "$(jq -c '.steps[] | select(.step == "backlog") | .wip' <<<"$output")" null
  # NEGATIVE CONTROL: a feed that carries no totals.backlog is no count either, never the rows counted here
  jq -c 'del(.totals)' "$BJSON" > "$BJSON.new" && mv "$BJSON.new" "$BJSON"
  run "$SUBJECT" pipeline --json
  assert_equal "$(jq -c '.steps[] | select(.step == "backlog") | .wip' <<<"$output")" null
}

@test "pipeline: doors_24h counts rows and inbox lines per writer, out_24h splits moves from drops (ar-4991)" {
  pipeline_fixture
  : > "$LEDGER_CONF_DIR/inbox-triage.conf"
  ev() { jq -cn --arg ts "$(date -d "@$((T0 - $1))" +%FT%T.123456789%:z)" "{ts: \$ts} + $2"; }
  {
    ev 3600 '{action: "added", stage: "backlog", by: "human", from: "game", text: "fix(a): one"}'
    ev 3500 '{action: "filed", from: "game", text: "fix(a): two, no writer"}'
    ev 3400 '{action: "filed", by: "inbox-triage", from: "game", text: "fix(a): three"}'
    ev 3300 '{action: "filed", by: "inbox-triage", from: "game", text: "fix(a): four"}'
    ev 3200 '{action: "added", stage: "intake", by: "3ab9facc", from: "outbox", text: "a line a session put in the outbox"}'
    ev 3100 '{action: "added", stage: "backlog", by: "ar-4071", from: "game", text: "fix(a): a follow-up"}'
    ev 3000 '{action: "filed", by: "ladder-scout", from: "game", text: "fix(a): a session slug"}'
    ev 2900 '{action: "merged", stage: "land", id: "g-1"}'
    ev 2800 '{action: "done", id: "g-2"}'
    ev 2700 '{action: "dropped", id: "g-3", why: "dup:ar-1"}'
    ev 2600 '{action: "improvement", id: "g-4"}'
    ev 2600 '{action: "dropped", id: "g-4", why: "dropped: kept in game improvements.md: dispatch skipped it"}'
    ev 2500 '{action: "dropped", id: "g-5", why: "dropped: moved: ideas.md"}'
    ev 2400 '{action: "dropped", id: "g-6", why: "dropped: stale"}'
    ev 2300 '{action: "dup", id: "g-7"}'
    ev 2200 '{action: "filed", by: 7, from: "game", text: "a writer that is not a string is a session"}'
    ev 172000 '{action: "added", stage: "backlog", by: "human", from: "game", text: "fix(a): two days old"}'
    echo 'not json'
    echo '{"ts": 5, "action": "added", "by": "human"}'
  } > "$BENCH_INGEST"
  run "$SUBJECT" pipeline --json
  assert_success
  assert_equal "$(jq -c '.doors_24h' <<<"$output")" '[{"door":"session","rows":3,"lines":1},{"door":"human","rows":2,"lines":0},{"door":"inbox-triage","rows":2,"lines":0}]'
  assert_equal "$(jq -c '.out_24h' <<<"$output")" '{"merged":1,"done":1,"dup":2,"moved":2,"dropped":1}'
  run "$SUBJECT" pipeline
  assert_line 'doors 24h (rows filed, + inbox lines): session 3 +1, human 2, inbox-triage 2'
  assert_line 'out 24h: merged 1, done 1, dup 2, moved 2, dropped 1'
  # a conf names its runner by NAME, else by its file name
  rm "$LEDGER_CONF_DIR/inbox-triage.conf"; echo NAME=inbox-triage > "$LEDGER_CONF_DIR/triage.conf"
  run "$SUBJECT" pipeline --json
  assert_equal "$(jq -c '.doors_24h[2]' <<<"$output")" '{"door":"inbox-triage","rows":2,"lines":0}'
  # NEGATIVE CONTROL: with no conf named for it, inbox-triage is a session writer
  rm "$LEDGER_CONF_DIR/triage.conf"
  run "$SUBJECT" pipeline --json
  assert_equal "$(jq -c '.doors_24h' <<<"$output")" '[{"door":"session","rows":5,"lines":1},{"door":"human","rows":2,"lines":0}]'
  # an unreadable record leaves both null and says so
  rm "$BENCH_INGEST"
  run "$SUBJECT" pipeline --json
  assert_equal "$(jq -c '[.doors_24h, .out_24h]' <<<"$output")" '[null,null]'
  run "$SUBJECT" pipeline
  assert_line 'doors 24h: the chain event log is unreadable'
  refute_line --regexp '^out 24h'
}

@test "pipeline: dispatch gates count the work held at each gate now and its waits over 24h, read from the chain event log (P4)" {
  pipeline_fixture
  ev() { jq -cn --arg ts "$(date -d "@$((T0 - $1))" +%FT%T.123456789%:z)" "{ts: \$ts, stage: \"dispatch\"} + $2"; }
  {
    ev 7200 '{action: "skipped", id: "g-1", from: "game", why: "gate=judge judge_call=0123456789ab"}'
    ev 3600 '{action: "skipped", id: "g-1", from: "game", why: "gate=judge judge_call=ba9876543210"}'
    ev 5400 '{action: "skipped", id: "g-2", from: "game", why: "gate=load"}'
    ev 3600 '{action: "started", id: "g-2", from: "game"}'
    ev 9000 '{action: "item-added", id: "g-3", item: "it-1", from: "game"}'
    ev 3000 '{action: "skipped", item: "it-1", from: "game", why: "gate=load"}'
    ev 1800 '{action: "skipped", id: "g-3", from: "game", why: "gate=room"}'
    ev 100000 '{action: "skipped", id: "g-4", from: "game", why: "gate=load"}'
    ev 90000 '{action: "started", id: "g-4", from: "game"}'
    ev 4000 '{action: "skipped", id: "g-5", from: "game", why: "gate=hold"}'
    ev 2000 '{action: "dropped", id: "g-5", from: "game"}'
    ev 1000 '{action: "started", id: "g-6", from: "game"}'
    ev 3000 '{action: "skipped", id: "g-8", from: "game", why: "gate=hold"}'
    ev 2500 '{action: "item-set", id: "g-8", from: "game"}'
    ev 1000 '{action: "item-moved", id: "g-8", from: "game"}'
    ev 500 '{action: "skipped", stage: "intake", id: "g-9", from: "game", why: "gate=cap"}'
    echo 'not json'
  } > "$BENCH_INGEST"
  run "$SUBJECT" pipeline --json
  assert_success
  # g-1's second judge skip continues its wait; it-1 joins g-3 through item-added; g-4 ended before the window; g-6 was never held;
  # g-8's item-set is no move, so its wait ends at item-moved; g-9's skip is another stage's, no gate
  assert_equal "$(jq -c '.stages[] | select(.stage == "dispatch") | .gates' <<<"$output")" \
    '[{"gate":"judge","held":1,"oldest_min":120,"ended_24h":0,"wait_p50_min":null,"wait_p90_min":null},{"gate":"room","held":1,"oldest_min":30,"ended_24h":0,"wait_p50_min":null,"wait_p90_min":null},{"gate":"hold","held":0,"oldest_min":null,"ended_24h":2,"wait_p50_min":33,"wait_p90_min":33},{"gate":"load","held":0,"oldest_min":null,"ended_24h":2,"wait_p50_min":20,"wait_p90_min":20}]'
  run "$SUBJECT" pipeline
  assert_line 'dispatch gates: judge 1 held oldest 2h; room 1 held oldest 30m; hold 0 held, 2 waits ended 24h p50 33m p90 33m; load 0 held, 2 waits ended 24h p50 20m p90 20m'
  # NEGATIVE CONTROL: with no skipped event the list is empty and the line is gone, not an error
  jq -c 'select(.action != "skipped")' "$BENCH_INGEST" 2>/dev/null > "$SANDBOX/kept" || :
  mv "$SANDBOX/kept" "$BENCH_INGEST"
  run "$SUBJECT" pipeline --json
  assert_success
  assert_equal "$(jq -c '.stages[] | select(.stage == "dispatch") | .gates' <<<"$output")" '[]'
  run "$SUBJECT" pipeline
  refute_line --partial 'dispatch gates'
  # an unreadable log is null and says so
  rm "$BENCH_INGEST"
  run "$SUBJECT" pipeline
  assert_line 'dispatch gates: the chain event log is unreadable'
}

@test "pipeline: the promote stage counts its own events over 24h, with the low water and the machine that promotes" {
  pipeline_fixture
  ev() { jq -cn --arg ts "$(date -d "@$((T0 - $1))" +%FT%T.123456789%:z)" "{ts: \$ts, stage: \"promote\", by: \"fleet-dispatch\"} + $2"; }
  {
    ev 600 '{action: "promoted", id: "g-1", from: "game", to: "queued"}'
    ev 1800 '{action: "promoted", id: "g-2", from: "game", to: "queued"}'
    ev 3600 '{action: "promoted", id: "a-1", from: "app", to: "queued"}'
    ev 2000 '{action: "held", id: "g-3", from: "game", why: "promote since 09:00 by human"}'
    ev 2500 '{action: "held", id: "g-4", from: "game", why: "promote since 09:00 by human"}'
    ev 2200 '{action: "held", id: "g-3", from: "game", why: "promote since 09:00 by human"}'
    ev 3000 '{action: "refused", id: "g-5", from: "game", why: "row g-5: another item works that row"}'
    ev 90000 '{action: "promoted", id: "g-6", from: "game", to: "queued"}'
    ev 500 '{action: "started", stage: "dispatch", id: "g-1", from: "game"}'
    echo 'not json'
  } > "$BENCH_INGEST"
  printf '#!/usr/bin/env bash\n[ "$*" = "get dispatch.LOW_WATER" ] && echo 500\n' > "$SANDBOX/bin/settings-stub"
  printf '#!/usr/bin/env bash\n[ "$1" = holder ] && echo razer\n' > "$SANDBOX/bin/lease-stub"
  chmod +x "$SANDBOX/bin/settings-stub" "$SANDBOX/bin/lease-stub"
  # this machine is the holder razer, so the event log read is the one written above (ingest_path, ar-9017)
  export BENCH_SETTINGS_CMD=settings-stub FLEET_LEASE=lease-stub FLEET_HOST=razer
  run "$SUBJECT" pipeline --json
  assert_success
  # g-6 is older than 24h, the dispatch start is another stage's, and g-3 held twice is one held row
  assert_equal "$(jq -c '.stages[] | select(.stage == "promote") | .promote_24h' <<<"$output")" \
    '{"promoted":3,"held":2,"refused":1,"last_min":10,"by_board":[{"project":"game","n":2},{"project":"app","n":1}],"why_top":[{"action":"held","why":"promote since 09:00 by human","n":2},{"action":"refused","why":"row g-5: another item works that row","n":1}],"low_water":500,"holder":"razer","queued":1}'
  run "$SUBJECT" pipeline
  assert_line 'promote 24h: 3 promoted, 2 held, 1 refused, last 10m ago, lease holder razer; queued 1 against a low water of 500; most: held 2: promote since 09:00 by human; refused 1: row g-5: another item works that row'
  # NEGATIVE CONTROL: no promote event and no setting or lease read gives zero counts and nulls, not an error
  jq -c 'select(.stage != "promote")' "$BENCH_INGEST" 2>/dev/null > "$SANDBOX/kept" || :
  mv "$SANDBOX/kept" "$BENCH_INGEST"
  export BENCH_SETTINGS_CMD=false FLEET_LEASE=false
  run "$SUBJECT" pipeline --json
  assert_success
  assert_equal "$(jq -c '.stages[] | select(.stage == "promote") | .promote_24h | [.promoted, .last_min, .low_water, .holder, .by_board]' <<<"$output")" '[0,null,null,null,[]]'
  # an unreadable log is null and says so
  rm "$BENCH_INGEST"
  run "$SUBJECT" pipeline
  assert_line 'promote 24h: the chain event log is unreadable'
}

@test "pipeline: loops, exits and each arrow's forward moves are counted per registry id over the last 24h of the record (P3)" {
  pipeline_fixture
  ev() { jq -cn --arg ts "$(date -d "@$((T0 - $1))" +%FT%T.123456789%:z)" "{ts: \$ts} + $2"; }
  mv() { ev "$1" "{stage: \"queue\", action: \"item-moved\", item: \"i1\", why: \"$2\"}"; }
  {
    mv 600 'running -> queued'; mv 700 'running -> queued: reaped'; mv 800 'queued -> running'
    mv 900 'review -> queued'
    mv 1000 'running -> queued: on ask'; mv 1100 'review -> queued: on ask'
    mv 1300 'done (a failed close reopened) -> running'
    ev 1400 '{stage: "intake", action: "added", from: "outbox", item: "i1", text: "a follow-up"}'
    ev 1450 '{stage: "intake", action: "added", from: "outbox", text: "a line with no item is no follow-up"}'
    ev 1500 '{stage: "queue", action: "item-cancelled", item: "i2", why: "returned: made room"}'
    ev 1600 '{stage: "queue", action: "item-cancelled", item: "i3", why: "cancelled by the human"}'
    ev 1700 '{stage: "queue", action: "item-cancelled", item: "i4", why: "cancelled by the human"}'
    for a in dropped dup refused capped; do ev 1800 "{stage: \"intake\", action: \"$a\"}"; done
    ev 1900 '{stage: "intake", action: "filed", lane: "human"}'
    ev 1950 '{stage: "intake", action: "filed", lane: "agent"}'
    ev 1960 '{stage: "intake", action: "planned", id: "p1"}'
    ev 2000 '{stage: "dispatch", action: "started", item: "i1"}'; ev 2100 '{stage: "dispatch", action: "started", item: "i2"}'
    ev 2150 '{stage: "dispatch", action: "started", item: "i1"}'; ev 2160 '{stage: "dispatch", action: "started"}'
    ev 2170 '{stage: "promote", action: "held"}'; ev 2180 '{stage: "land", action: "settled", item: "i1"}'
    ev 2200 '{stage: "dispatch", action: "reaped"}'; ev 2300 '{stage: "land", action: "land-failed", why: "conflict"}'
    ev 2400 '{stage: "land", action: "merged"}'; ev 2500 '{stage: "promote", action: "promoted"}'
    # outside the window, and no stage: none of them counts
    mv 90000 'running -> queued'; ev 90000 '{stage: "dispatch", action: "started"}'
    ev 3000 '{action: "item-moved", why: "running -> queued"}'
    echo 'not json'
  } > "$BENCH_INGEST"
  run "$SUBJECT" pipeline --json
  assert_success
  json=$output
  # every registry id, in its order, and nothing else
  assert_equal "$(jq -c '[.loops, .exits | keys_unsorted]' <<<"$json")" "$(jq -c '[[.loops[].id], [.exits[].id]]' "$AGENT_FLOW_FILE")"
  assert_equal "$(jq -c '.loops' <<<"$json")" '{"requeue":2,"back-to-queue":1,"ask":2,"reopen":1,"follow-up":1,"return":1}'
  assert_equal "$(jq -c '.exits' <<<"$json")" '{"dropped":1,"dup":1,"refused":1,"capped":1,"to-sheet":1,"cancelled":2}'
  # an arrow counts its own forward moves only (its ledger forward): a capture that only reached the inbox (an added
  # with no item, a held promote, a settle) is none, and dispatch counts an item once however often it started
  assert_equal "$(jq -c '[.stages[] | [.stage, .moves_24h]]' <<<"$json")" '[["intake",2],["promote",1],["dispatch",3],["land",1]]'
  # NEGATIVE CONTROL: with no distinct field the four starts count, so the item count above is the field's doing
  jq 'del(.arrows[2].ledger.distinct)' "$AGENT_FLOW_FILE" > "$SANDBOX/flow.json"
  AGENT_FLOW_FILE="$SANDBOX/flow.json" run "$SUBJECT" pipeline --json
  assert_equal "$(jq -c '.stages[2].moves_24h' <<<"$output")" 4
  run "$SUBJECT" pipeline
  assert_line 'loops 24h: requeue 2, back-to-queue 1, ask 2, reopen 1, follow-up 1, return 1'
  assert_line 'exits 24h: dropped 1, dup 1, refused 1, capped 1, to-sheet 1, cancelled 2'
  # NEGATIVE CONTROL: a loop planted in the registry is counted by its own ledger, so the list is the registry's
  jq '.loops += [{"id": "planted", "from": ["queued"], "to": ["queued"], "ledger": {"stage": "queue", "action": "item-moved", "where": {"why": ["queued -> running"]}}}]' "$AGENT_FLOW_FILE" > "$SANDBOX/flow.json"
  AGENT_FLOW_FILE="$SANDBOX/flow.json" run "$SUBJECT" pipeline --json
  assert_equal "$(jq -c '.loops.planted' <<<"$output")" 1
  # an unreadable record leaves them null, never 0
  rm "$BENCH_INGEST"
  run "$SUBJECT" pipeline --json
  assert_equal "$(jq -c '[.loops, .exits, .stages[0].moves_24h]' <<<"$output")" '[null,null,null]'
  # a loop with no ledger action, a where that is not lists of strings and a repeated id each fail the rollup, as an unreadable registry does
  for bad in '.loops[0].ledger |= del(.action)' '.loops[0].ledger.where.why = "running -> queued"' '.exits[0].ledger.has = "item"' '.exits[1].id = .exits[0].id'; do
    jq "$bad" "$AGENT_FLOW_FILE" > "$SANDBOX/flow.json"
    AGENT_FLOW_FILE="$SANDBOX/flow.json" run "$SUBJECT" pipeline --json
    assert_failure 1
  done
  # an empty loops list prints no dangling line
  : > "$BENCH_INGEST"
  jq 'del(.loops, .exits)' "$AGENT_FLOW_FILE" > "$SANDBOX/flow.json"
  AGENT_FLOW_FILE="$SANDBOX/flow.json" run "$SUBJECT" pipeline
  assert_success
  refute_output --partial 'loops 24h'
}

# pipeline_flow_fixture: pipeline_fixture plus the class mix, canned in $MIX (agent-queue mix --json),
# inside its bounds.
pipeline_flow_fixture() {
  pipeline_fixture
  MIX="$SANDBOX/mix.json"
  jq -cn '{on: false, window_days: 7, starve_days: 3, starved: [], classes: [
    {name: "bug", share: 20, runnable: 2, started: 3, recent: 1, pct: 30},
    {name: "requested", share: 40, runnable: 5, started: 7, recent: 2, pct: 70},
    {name: "research", share: 10, runnable: 0, started: 0, recent: 0, pct: 0}]}' > "$MIX"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$MIX" > "$SANDBOX/bin/mix-stub"
  chmod +x "$SANDBOX/bin/mix-stub"
  export BENCH_MIX_CMD=mix-stub
}

@test "pipeline: shows each class's starts against its share, and --check age and mix pass inside their bounds (plan P4)" {
  pipeline_flow_fixture
  run "$SUBJECT" pipeline
  assert_success
  refute_line --partial 'cap:'
  assert_line 'mix (off), started in 7d against share: bug 3 (30% of 20%), requested 7 (70% of 40%), research 0 (0% of 10%)'
  assert_line 'starved: none'
  run "$SUBJECT" pipeline --json
  [ "$(jq -c '[has("admission"), (.mix.classes | length)]' <<<"$output")" = '[false,3]' ]
  for c in age mix; do
    run "$SUBJECT" pipeline --check "$c"
    assert_success
    assert_output ''
  done
}

@test "pipeline --check: queued age past its bound and a starved class each trip their own check; an unreadable source exits 2, and cap is no check" {
  # NEGATIVE CONTROL: the same fixture, each source pushed past its bound in turn
  pipeline_flow_fixture
  # the queue cap is gone, so cap is an unknown check (usage, exit 2), never a pass
  run "$SUBJECT" pipeline --check cap
  assert_failure 2
  run "$SUBJECT" pipeline --check age
  assert_success
  echo step_age_p90_queued_max=60 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" pipeline --check age
  assert_failure 1
  assert_output 'queued age p90 120m is past its bound of 60m'
  # an empty queued step has no p90: nothing waits too long, so it passes, never "unreadable"
  items_stub "$R" "$V" "$W"
  run "$SUBJECT" pipeline --check age
  assert_success
  assert_output ''
  # starved while the mix is off shows in the view, but nothing balances the classes, so no trip
  jq -c '.starved = ["bug", "research"]' "$MIX" > "$MIX.new" && mv "$MIX.new" "$MIX"
  run "$SUBJECT" pipeline --check mix
  assert_success
  run "$SUBJECT" pipeline
  assert_line 'starved: bug, research, runnable and none started in 3d'
  jq -c '.on = true' "$MIX" > "$MIX.new" && mv "$MIX.new" "$MIX"
  run "$SUBJECT" pipeline --check mix
  assert_failure 1
  assert_output 'starved: bug, research (runnable, none started in 3d)'
  export BENCH_MIX_CMD=false
  run "$SUBJECT" pipeline --check mix
  assert_failure 2
  run "$SUBJECT" pipeline
  assert_success
  assert_line 'mix: unreadable'
  run "$SUBJECT" pipeline --check
  assert_failure 2
}

@test "pipeline --check chain-lag: an urgent or high handoff p90 over 24h past its bound trips; inside it, low, an empty window and no chain field do not (ar-3263)" {
  # NEGATIVE CONTROL: the same canned stats, each pushed past the bound in turn
  echo '{"done":{},"by_project":{},"chain":{"h24":{"urgent":{"n":5,"p50":0,"p90":60},"high":{"n":3,"p50":0,"p90":12},"low":{"n":4,"p50":900,"p90":4000}}}}' > "$QSTATS"
  run "$SUBJECT" pipeline --check chain-lag
  assert_success
  assert_output ''
  # no watermark reads --fix-since 0; a watch's fix watermark goes to agent-queue stats, which counts h24 from it (ar-9864)
  assert_equal "$(cut -d' ' -f3- "$QSTATS.args")" '--fix-since 0'
  export SENTINEL_SINCE=$((T0 - 600))
  run "$SUBJECT" pipeline --check chain-lag
  assert_equal "$(cut -d' ' -f3- "$QSTATS.args")" "--fix-since $((T0 - 600))"
  unset SENTINEL_SINCE
  jq -c '.chain.h24.urgent.p90 = 61' "$QSTATS" > "$QSTATS.new" && mv "$QSTATS.new" "$QSTATS"
  run "$SUBJECT" pipeline --check chain-lag
  assert_failure 1
  assert_output 'chain handoff over 24h is past its bound of 60m: urgent p90 61m over 5 handoffs'
  # the bound is the threshold when one is set
  echo chain_handoff_p90_max=90 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" pipeline --check chain-lag
  assert_success
  echo chain_handoff_p90_max=10 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" pipeline --check chain-lag
  assert_failure 1
  assert_output 'chain handoff over 24h is past its bound of 10m: urgent p90 61m over 5 handoffs, high p90 12m over 3 handoffs'
  # no chain started in 24h passes; stats with no chain field is unreadable, not green
  echo '{"done":{},"by_project":{},"chain":{"by_priority":{},"h24":{}}}' > "$QSTATS"
  run "$SUBJECT" pipeline --check chain-lag
  assert_success
  echo '{"done":{},"by_project":{}}' > "$QSTATS"
  run "$SUBJECT" pipeline --check chain-lag
  assert_failure 2
}

# ar-10535: the check counted every queued hold, so it paged on items no reap step moves (their own PR, stacked
# after a PR, a plan chain with no rows). It now runs held-rows.sh held_items, the reap's own selection.
@test "pipeline --check held: counts what a reap step returns, and passes an item with its own PR, one stacked after a PR, a chain with no rows (ar-10535)" {
  # r <slug> <hold> [extra json]: a queued item with a board row
  r() { item "$1" queued high "board:game:$1" "$(jq -cn --arg s "$1" --arg h "$2" --argjson x "${3:-{\}}" '{row: "game:\($s)", hold: $h} + $x')"; }
  # NEGATIVE CONTROLS: an ask hold on an item with its own PR (ar-10131), a far at: with a PR, one stacked after
  # an item with a PR, a plan chain with no rows, a desk turn, a near at:, a running hold
  items_stub "$(r owned 'ask:k1=a+b (pending)' '{"pr":"o/game#1"}')" "$(r pr-at 'at:2099-01-01T09:00' '{"open_pr":"o/game#2"}')" \
    "$(r base '' '{"open_pr":"o/game#3"}')" "$(r stacked 'after base')" \
    "$(item p1 queued high plan:x)" "$(item p2 queued high plan:x '{"hold":"after p1"}')" "$(item p3 queued high plan:x '{"hold":"after p2"}')" \
    "$(r desk 'hold:unity (behind c, unity-build)')" "$(r soon "at:$(date -d '+2 hours' +%Y-%m-%dT%H:00)")" \
    "$(item run running high board:game:run '{"row":"game:run","hold":"after up"}')"
  export BENCH_ITEMS_CMD=items-stub
  run "$SUBJECT" pipeline --check held
  assert_success
  assert_output ''
  # what a reap step returns: a far at:, a wait after a live item with a row and no PR, a pending ask its row can carry
  cat >> "$SANDBOX/items.jsonl" <<<"$(r far 'at:2099-01-01T09:00')
$(r up '')
$(r after-up 'after up')
$(r asked 'ask:k2=a+b (pending)')"
  run "$SUBJECT" pipeline --check held
  assert_failure 1
  assert_output '3 queued on a gate its board row can carry: far (at:2099-01-01T09:00), after-up (after up), asked (ask:k2=a+b (pending))'
  # the check and the starved branch's held_queued count and name the same items, read from the same queue
  local line=$output slugs
  # shellcheck source=/dev/null
  . "$BATS_TEST_DIRNAME/../../../.local/src/fleet-dispatch/lib/held-rows.sh"
  agent-queue() { cat "$SANDBOX/items.jsonl"; }
  slugs=$(held_queued 4102444800 | sed 's/ .*//')
  assert_equal "$(wc -l <<<"$slugs")" 3
  for s in $slugs; do [[ $line == *" $s ("* ]] || fail "held_queued names $s, the check does not: $line"; done
  export BENCH_ITEMS_CMD=false
  run "$SUBJECT" pipeline --check held
  assert_failure 2
}

@test "pipeline --check held: an at: hold within 24h passes and one further out trips it, the bound being the reap's (ar-10544)" {
  export BENCH_NOW=1797681600 # 2026-12-19T12:00:00Z
  # the bound is the hours the reap returns by (held-rows.sh), read on fleet-bench's clock (BENCH_NOW)
  h=$(sed -n 's/^HELD_AT_NEAR_H=\([0-9]*\).*/\1/p' "$BATS_TEST_DIRNAME/../../../.local/src/fleet-dispatch/lib/held-rows.sh")
  near=$(date -d "@$((BENCH_NOW + h * 3600))" +%Y-%m-%dT%H:%M)
  past=$(date -d "@$((BENCH_NOW + h * 3600 + 60))" +%Y-%m-%dT%H:%M)
  items_stub "$(item a queued high human "{\"row\":\"game:a\",\"hold\":\"at:$near\"}")"
  export BENCH_ITEMS_CMD=items-stub
  run "$SUBJECT" pipeline --check held
  assert_success
  assert_output ''
  # NEGATIVE CONTROL: the same hold a minute past the bound
  items_stub "$(item a queued high human "{\"row\":\"game:a\",\"hold\":\"at:$past\"}")"
  run "$SUBJECT" pipeline --check held
  assert_failure 1
  assert_output "1 queued on a gate its board row can carry: a (at:$past)"
}

@test "pipeline --check owner: an active item no session owns trips it; owned and queued items pass; an unreadable list exits 2" {
  items_stub "$(item a queued high human)" "$(item b running high human '{"session":"lab/x:1"}')" \
    "$(item c review high human '{"sessions":"lab/y:1"}')"
  export BENCH_ITEMS_CMD=items-stub
  run "$SUBJECT" pipeline --check owner
  assert_success
  assert_output ''
  # NEGATIVE CONTROL: a running and a review item that lost their sessions
  items_stub "$(item a queued high human)" "$(item d running high human)" "$(item e review high human '{"session":""}')"
  run "$SUBJECT" pipeline --check owner
  assert_failure 1
  assert_output '2 running or review with no session: d (running), e (review)'
  export BENCH_ITEMS_CMD=false
  run "$SUBJECT" pipeline --check owner
  assert_failure 2
}

@test "pipeline --check owner and chain: a queued item held on an ask is no one's to own; an ask tag on a running item is no owner (ar-9060)" {
  export BENCH_ITEMS_CMD=items-stub
  items_stub "$(item a queued low human '{"tags":"cleanup ask:ask1=keep"}')"
  run "$SUBJECT" pipeline --check owner
  assert_success
  assert_output ''
  # NEGATIVE CONTROL: a running item with an ask tag and no session is ownerless, the tag owns nothing
  items_stub "$(item a queued low human '{"tags":"ask:ask1=keep"}')" "$(item e running low human '{"tags":"ask:ask1=keep"}')"
  run "$SUBJECT" pipeline --check owner
  assert_failure 1
  assert_output '1 running or review with no session: e (running)'
  # the chain KPI reads the same marks
  run "$SUBJECT" chain
  assert_line 'ownerless_running: e'
}

@test "pipeline --check owner and chain: a review item whose validate item is active is owned by it; a closed or missing one still trips (ar-9895)" {
  export BENCH_ITEMS_CMD=items-stub
  : > "$ASKSALL"
  items_stub "$(item t review high human '{"from":"auto:train","validate":"v"}')" "$(item v queued high human '{"after":"t"}')"
  run "$SUBJECT" pipeline --check owner
  assert_success
  assert_output ''
  items_stub "$(item t review high human '{"validate":"v"}')" "$(item v running high human '{"sessions":"s1"}')"
  run "$SUBJECT" pipeline --check owner
  assert_success
  # a split item: its validate: names the closed first PR's item, and the second PR's validate item is after: it (ar-8740)
  items_stub "$(item t review high human '{"validate":"v1"}')" "$(item v2 queued high human '{"tags":"validate","after":"t"}')"
  run "$SUBJECT" pipeline --check owner
  assert_success
  # NEGATIVE CONTROL: a validate item no longer active, a review item with no validate, a running item naming one,
  # and a validate-tagged item after another item
  items_stub "$(item t review high human '{"validate":"gone"}')" "$(item u review high human)" \
    "$(item w running high human '{"validate":"v"}')" "$(item v queued high human)" \
    "$(item x queued high human '{"tags":"validate","after":"other"}')"
  run "$SUBJECT" pipeline --check owner
  assert_failure 1
  assert_output '3 running or review with no session: t (review), u (review), w (running)'
  run "$SUBJECT" chain
  assert_line 'ownerless_running: t, u, w'
}

@test "pipeline: a step or stage carries the record's problems, and queued says why dispatch stopped" {
  pipeline_fixture
  jq -c '(.steps[] | select(.step == "running")) += {problems_n: 1, problems: [{ts: "t", subject: "r1", kind: "failed", why: "died", n: 1}]}
    | .steps += [{step: "dispatch", problems_n: 2}]' "$RJSON" > "$RJSON.new"
  mv "$RJSON.new" "$RJSON"
  export BENCH_STOPPED_CMD="echo {\"line\":\"Dispatch\\u0020stopped\"}"
  run "$SUBJECT" pipeline --json
  assert_success
  run jq -c '[.steps[] | [.step, .problems_n, (.problems | length), .blocked]]' <<<"$output"
  assert_output '[["inbox",null,0,null],["backlog",null,0,null],["queued",null,0,"Dispatch stopped"],["running",1,1,null],["review",null,0,null],["done",null,0,null]]'
  run "$SUBJECT" pipeline
  assert_line 'blocked at queued: Dispatch stopped'
  # the text view shows a stage's row and problems as it does a step's (P5 review)
  assert_line 'problems over 24h: running 1, dispatch 2'
  assert_line --regexp '^dispatch +-'
}

# ar-4387: any start ends the hold (agent-proof.sh), so a hold that stands is stopped. It once read "held,
# floors started N" while floor starts kept it standing (ar-4985).
@test "pipeline: a standing hold reads dispatch stopped, from the live hold even with no dispatch record (ar-4985, ar-4387)" {
  pipeline_fixture
  lt() { date -u -d "@$((T0 - $1))" +%Y-%m-%dT%H:%M:%S%:z; }
  stop_stub "$((T0 - 3840))" 'pace target: 41 live sessions, the pace target is 40' 'Clears when a live session ends'
  jq -cn '{runnable: 50, held: "pace target: 41 live sessions, the pace target is 40", held_kind: "pace", starved_min: 60}' > "$BENCH_HEADROOM"
  {
    echo "{\"ts\":\"$(lt 5000)\",\"outcome\":\"WORKED\",\"gate\":\"\",\"started\":1,\"floor\":true}"
    for a in 3000 2400 1800; do echo "{\"ts\":\"$(lt $a)\",\"outcome\":\"BLOCKED\",\"gate\":\"pace target\",\"started\":0,\"floor\":false}"; done
  } > "$BENCH_PASSES"
  run "$SUBJECT" pipeline --json
  assert_success
  run jq -c '.stages[] | select(.stage == "dispatch") | [.wip, .measure, .measure_bound, .score, .verdict, .held_kind, .clears, .why, has("floor_starts")]' <<<"$output"
  assert_output '[50,64,60,1.07,"stopped","pace","Clears when a live session ends",[{"reason":"pace target","n":3}],false]'
  run "$SUBJECT" pipeline --json
  run jq -r '.headline.text' <<<"$output"
  assert_output 'dispatch, stopped 1h04m (107% of 1h00m): pace target: 41 live sessions, the pace target is 40. Clears when a live session ends.'
  # The hold is read live from fleet-dispatch, so an unreadable dispatch record still reads stopped
  rm "$BENCH_PASSES"
  run "$SUBJECT" pipeline --json
  run jq -r '.stages[] | select(.stage == "dispatch") | .verdict' <<<"$output"
  assert_output 'stopped'
  # NEGATIVE CONTROL: a hold a start ended: `stopped` prints nothing, and the headroom the pass wrote first is no hold
  export BENCH_STOPPED_CMD=true
  run "$SUBJECT" pipeline --json
  run jq -c '.stages[] | select(.stage == "dispatch") | [.measure, .verdict]' <<<"$output"
  assert_output '[0,"ok"]'
  # A stale build's skew refusal (exit 3) is no answer: what it printed is not read as the hold, and it says so
  printf '#!/usr/bin/env bash\ncat "%s"\nexit 3\n' "$SANDBOX/stopped.json" > "$SANDBOX/bin/skew-stub"
  chmod +x "$SANDBOX/bin/skew-stub"
  export BENCH_STOPPED_CMD=skew-stub
  run --separate-stderr "$SUBJECT" pipeline --json
  assert_success
  [[ "$stderr" == *"skew-stub exited 3, no stopped read"* ]]
  run jq -c '.stages[] | select(.stage == "dispatch") | [.measure, .verdict]' <<<"$output"
  assert_output '[0,"ok"]'
}

# ar-5022: the why tally reads fleet-dispatch's pass record (passes.jsonl), not the words of activity.log.
@test "pipeline: the dispatch why reads the pass record: a start, a start on a floor and a failed start, the last hour only, a torn line skipped (ar-5022)" {
  pipeline_fixture
  lt() { date -u -d "@$((T0 - $1))" +%Y-%m-%dT%H:%M:%S%:z; }
  jq -cn '{runnable: 5, held: null, held_kind: null, starved_min: 60}' > "$BENCH_HEADROOM"
  rec() { printf '{"ts":"%s","outcome":"%s","gate":"%s","started":%s,"floor":%s}\n' "$(lt "$1")" "$2" "$3" "$4" "$5"; }
  {
    rec 100 WORKED '' 1 false
    rec 150 WORKED '' 1 false
    rec 200 WORKED '' 1 true
    rec 300 WORKED '' 1 true
    rec 400 FAILED 'a start failed' 0 false
    rec 500 BLOCKED 'no account has room' 0 false
    rec 7200 BLOCKED 'older than the hour' 0 false
    echo 'not json'
  } > "$BENCH_PASSES"
  run "$SUBJECT" pipeline --json
  assert_success
  run jq -c '.stages[] | select(.stage == "dispatch") | .why' <<<"$output"
  assert_output '[{"reason":"started","n":2},{"reason":"started on a floor","n":2},{"reason":"a start failed","n":1}]'
  # NEGATIVE CONTROL: activity.log's words alone give no pass: the record is the only source
  rm "$BENCH_PASSES"; echo "[$(lt 100)] outcome=WORKED started queue item f0" > "$SANDBOX/activity.log"
  run "$SUBJECT" pipeline --json
  run jq -c '.stages[] | select(.stage == "dispatch") | .why' <<<"$output"
  assert_output '[]'
}

# ar-7621: the rail read intake `on` with no reason while inbox-triage's passes ended BLOCKED at its budget for hours.
@test "pipeline: the intake stage is stopped while its runner's hold stands, measured from held_since, why its passes over 24h (ar-7621)" {
  pipeline_fixture
  lt() { date -u -d "@$((T0 - $1))" +%Y-%m-%dT%H:%M:%S%:z; }
  export BENCH_INTAKE_DIR="$SANDBOX/inbox-triage"   # common.bash sets it too; set here so the test runs against a base that lacks it
  mkdir -p "$BENCH_INTAKE_DIR"
  echo intake_stopped_max=360 >> "$KPI_THRESHOLDS"
  {
    echo "[$(lt 90000)] outcome=BLOCKED older than the day why: over the cap"
    echo "[$(lt 20000)] outcome=WORKED moved 4 from the outbox, filed 0, batch 40"
    echo "[$(lt 15000)] outcome=NOOP moved 0 from the outbox, filed 0, batch 40"
    echo "[$(lt 9360)] outcome=BLOCKED off: priority: tagged 0, batch 40 why: stopped at its budget"
    echo 'a torn line'
    echo "[$(lt 9000)] outcome=BLOCKED off: size: scored 0, batch 40 why: stopped at its budget"
  } > "$BENCH_INTAKE_DIR/activity.log"
  echo "$((T0 - 9360))" > "$BENCH_INTAKE_DIR/held_since"
  printf 'stopped at its budget' > "$BENCH_INTAKE_DIR/held_why"
  run "$SUBJECT" pipeline --json
  assert_success
  json=$output
  run jq -c '.stages[] | select(.stage == "intake") | [.measure, .measure_bound, .score, .verdict, .held, .why]' <<<"$json"
  assert_output '[156,360,0.43,"stopped","inbox-triage is held (stopped at its budget)",[{"reason":"blocked (stopped at its budget)","n":2},{"reason":"nothing to do","n":1},{"reason":"worked","n":1}]]'
  run jq -r '.headline.text' <<<"$json"
  assert_output 'intake, stopped 2h36m (43% of 6h00m): inbox-triage is held (stopped at its budget).'
  # Of two stopped stages the headline names the one furthest past its bound: dispatch at 107% over intake at 43%
  stop_stub "$((T0 - 3840))" 'pace target' 'Clears when a live session ends'
  jq -cn '{runnable: 5, held: "pace target", held_kind: "pace", starved_min: 60}' > "$BENCH_HEADROOM"
  run "$SUBJECT" pipeline --json
  run jq -r '.headline.step' <<<"$output"
  assert_output 'dispatch'
  # NEGATIVE CONTROL: a pass that works ends the hold (agent-proof removes held_since), so intake is no longer stopped
  rm "$BENCH_INTAKE_DIR/held_since" "$BENCH_INTAKE_DIR/held_why"
  run "$SUBJECT" pipeline --json
  run jq -c '.stages[] | select(.stage == "intake") | [.measure, .score, .verdict, .held]' <<<"$output"
  assert_output '[0,0,"ok",null]'
}

# hub-core's Step reads why as a list (pipeline.rs), and serde's default covers a missing key, not a null:
# one null why made the whole snapshot unreadable on the Queue tab's Pipeline view.
@test "pipeline: every step's and stage's why is a list, empty when nothing is tallied, never null" {
  pipeline_fixture
  run "$SUBJECT" pipeline --json
  assert_success
  json=$output
  run jq -c '[(.steps + .stages)[] | select(.why | type != "array") | (.step // .stage)]' <<<"$json"
  assert_output '[]'
  # NEGATIVE CONTROL: the check sees a null why when one is there
  run jq -c '(.stages[] | select(.stage == "dispatch") | .why) = null | [(.steps + .stages)[] | select(.why | type != "array") | (.step // .stage)]' <<<"$json"
  assert_output '["dispatch"]'
}

@test "pipeline: the dispatch stop reason reaches the snapshot whole, past the 160 the stop line keeps (ar-4985)" {
  pipeline_fixture
  why="no account has room; bnb is the closest, 98% of its week used, inside the last 15% kept for the human, and $(printf 'a great many more words %.0s' 1 2 3 4 5)"
  why=${why% }
  stop_stub "$((T0 - 600))" "$why" 'Clears when an account is back under its pace' 'Dispatch stopped 10m: no account has room'
  : > "$BENCH_PASSES"   # a record that was read and holds no pass
  run "$SUBJECT" pipeline --json
  assert_success
  json=$output
  run jq -r '.stages[] | select(.stage == "dispatch") | .held' <<<"$json"
  assert_output "$why"
  run jq -r '.headline.text' <<<"$json"
  assert_output "dispatch, stopped 10m: $why. Clears when an account is back under its pace."
  run jq -r '.steps[] | select(.step == "queued") | .blocked' <<<"$json"
  assert_output 'Dispatch stopped 10m: no account has room'
  # NEGATIVE CONTROL: the reason is past the cut, so a 160 cut would have lost its tail
  [ "${#why}" -gt 160 ]
}

@test "pipeline: a step or stage with no bound or no measure reads -, never ok, and promote measures nothing since the queue cap went (ar-4985, ar-7863, P5)" {
  pipeline_fixture
  run "$SUBJECT" pipeline --json
  assert_success
  json=$output
  run jq -c '(.steps[] | select(.step == "done" or .step == "inbox") | [.step, .measure, .measure_bound, .score, .verdict]),
    (.stages[] | [.stage, .from, .to, .measure, .measure_bound, .score, .verdict])' <<<"$json"
  assert_output "$(printf '%s\n' '["inbox",null,null,null,"-"]' '["done",null,null,null,"-"]' '["intake","want","backlog",null,null,null,"-"]' \
    '["promote","backlog","queued",null,null,null,"-"]' '["dispatch","queued","running",null,null,null,"-"]' '["land","review","done",null,null,null,"-"]')"
  run jq -c '.stages[] | select(.stage == "promote") | .why' <<<"$json"
  assert_output '[]'
  # NEGATIVE CONTROL: the retired bound scores nothing, so it cannot put promote in the headline
  echo promote_held_24h_max=1 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" pipeline --json
  json=$output
  run jq -c '.stages[] | select(.stage == "promote") | [.score, .verdict]' <<<"$json"
  assert_output '[null,"-"]'
  run jq -r '.headline.step // "none"' <<<"$json"
  refute_output promote
}

@test "pipeline: the steps are the stage registry's states and the stages its stages, in its order (P5)" {
  pipeline_fixture
  run "$SUBJECT" pipeline --json
  assert_success
  json=$output
  assert_equal "$(jq -c '[.steps[].step]' <<<"$json")" "$(jq -c '[.states[].id]' "$AGENT_FLOW_FILE")"
  assert_equal "$(jq -c '[.stages[].stage]' <<<"$json")" "$(jq -c '[.arrows[].id]' "$AGENT_FLOW_FILE")"
  # NEGATIVE CONTROL: a state and a stage planted in the registry show up, so the list is the registry's, not ours
  jq '.states += [{"id": "planted", "label": "planted"}] | .arrows += [{"id": "sideways", "from": "done", "to": "planted"}]' "$AGENT_FLOW_FILE" > "$SANDBOX/flow.json"
  export AGENT_FLOW_FILE="$SANDBOX/flow.json"
  run "$SUBJECT" pipeline --json
  assert_success
  run jq -c '[(.steps | last | [.step, .wip, .verdict]), (.stages | last | [.stage, .from, .to])]' <<<"$output"
  assert_output '[["planted",null,"-"],["sideways","done","planted"]]'
  # a registry that cannot be read fails the rollup and says so; it is never a list of our own
  echo '{"states": []}' > "$SANDBOX/flow.json"
  run "$SUBJECT" pipeline --json
  assert_failure 1
  assert_output --partial "the stage registry $SANDBOX/flow.json cannot be read"
  # so is a stage with no id, and the chain KPIs then read ? for every key instead of going missing
  echo '{"states": [{"id": "queued"}], "arrows": [{"from": "queued", "to": "done"}]}' > "$SANDBOX/flow.json"
  run "$SUBJECT" pipeline --json
  assert_failure 1
  source "$SUBJECT_SRC"
  run chain_pipeline "$T0"
  assert_output --partial 'cannot be read'
  run --separate-stderr chain_pipeline "$T0"
  assert_output "$(printf '%s\n' chain_drift=? chain_inbox_drift=? step_age_p90_{backlog,queued,running,review}=? queue_net_24h=?)"
}

@test "pipeline: a tick writes the snapshot before the gauges, even with no session progress" {
  pipeline_fixture
  source "$SUBJECT_SRC"
  [ ! -s "$PROGRESS" ]
  publish_window "$T0"
  run jq -c '[.as_of, (.steps | length)]' "$PIPELINE_SNAPSHOT"
  assert_output "[$T0,6]"
}

@test "pipeline: no problems and no stop leave a clean snapshot, and a failed write keeps the last one" {
  pipeline_fixture
  source "$SUBJECT_SRC"
  publish_window "$T0"
  run jq -c '[.steps[] | select((.problems | length) > 0 or .blocked)] | length' "$PIPELINE_SNAPSHOT"
  assert_output 0
  before=$(cat "$PIPELINE_SNAPSHOT")
  chmod a-w "${PIPELINE_SNAPSHOT%/*}"
  run pipeline_snapshot '{"new":true}'
  chmod u+w "${PIPELINE_SNAPSHOT%/*}"
  assert_failure
  [ "$(cat "$PIPELINE_SNAPSHOT")" = "$before" ]
}

@test "pipeline: the lease holder pushes its snapshot to every peer, so a peer reads the holder's (ar-7718)" {
  pipeline_fixture
  source "$SUBJECT_SRC"
  export FLEET_HOST=holder FLEET_INVENTORY="$SANDBOX/inventory.yml" XDG_STATE_HOME="$SANDBOX/holder-state" FLEET_LEASE=lease-stub
  printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n        holder:\n          ansible_host: 192.0.2.1\n        peer:\n          ansible_host: 192.0.2.2\n' > "$FLEET_INVENTORY"
  printf '#!/usr/bin/env bash\n[ -e "%s/lease-held" ]\n' "$SANDBOX" > "$SANDBOX/bin/lease-stub"
  # ssh runs the command here, with the peer's own state dir
  cat > "$SANDBOX/bin/ssh" <<SH
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/ssh.log"
while [ \$# -gt 0 ]; do case "\$1" in -o|-p) shift 2 ;; -*) shift ;; *) break ;; esac; done
shift
XDG_STATE_HOME="$SANDBOX/peer-state" exec bash -c "\$*"
SH
  chmod +x "$SANDBOX/bin/lease-stub" "$SANDBOX/bin/ssh"
  # The peer holds the copy from its own last tenure, 6h old: what its Flow read before (ar-7718).
  local got="$SANDBOX/peer-state/agentctl/pipeline/pipeline.json"
  mkdir -p "${got%/*}"
  jq -nc --argjson t "$((T0 - 21600))" '{as_of: $t, steps: []}' > "$got"
  # A snapshot off the default path (a hand run with a scratch PIPELINE_SNAPSHOT) never reaches a peer.
  : > "$SANDBOX/lease-held"
  publish_window "$T0"
  [ -s "$PIPELINE_SNAPSHOT" ]
  [ ! -e "$SANDBOX/ssh.log" ]
  export PIPELINE_SNAPSHOT="$XDG_STATE_HOME/agentctl/pipeline/pipeline.json"
  # Not the holder (a hand run on a peer): the snapshot is written here and nothing leaves.
  rm "$SANDBOX/lease-held"
  publish_window "$T0"
  [ -s "$PIPELINE_SNAPSHOT" ]
  [ ! -e "$SANDBOX/ssh.log" ]
  assert_equal "$(jq .as_of "$got")" "$((T0 - 21600))"
  # The holder: the peer's snapshot is the holder's, byte for byte, and the holder never calls itself.
  : > "$SANDBOX/lease-held"
  publish_window "$T0"
  assert_equal "$(jq .as_of "$got")" "$T0"
  cmp "$PIPELINE_SNAPSHOT" "$got"
  [ ! -e "$got.tmp" ]
  run grep -c 192.0.2 "$SANDBOX/ssh.log"
  assert_output 1
  run grep -c 192.0.2.2 "$SANDBOX/ssh.log"
  assert_output 1
  # A peer that does not answer keeps its last copy, whose as_of shows its age; the tick names it and goes on.
  printf '#!/usr/bin/env bash\nexit 255\n' > "$SANDBOX/bin/ssh"
  run publish_window "$((T0 + 600))"
  assert_success
  assert_output --partial "pipeline: peer did not take the snapshot"
  [ "$(jq .as_of "$PIPELINE_SNAPSHOT")" = "$((T0 + 600))" ]
  [ "$(jq .as_of "$got")" = "$T0" ]
}

@test "pipeline: a rollup that fails leaves the last snapshot, as_of and all" {
  pipeline_fixture
  source "$SUBJECT_SRC"
  publish_window "$T0"
  before=$(cat "$PIPELINE_SNAPSHOT")
  pipeline_json() { return 1; }
  run publish_window "$((T0 + 600))"
  assert_success
  assert_output --partial "the rollup failed"
  [ "$(cat "$PIPELINE_SNAPSHOT")" = "$before" ]
}

@test "pipeline: the gauges carry WIP, the age ratio, moves and drift per step, and WIP and score per stage that counts one" {
  pipeline_fixture
  jq -cn '{runnable: 5, held: null, held_kind: null, starved_min: 60}' > "$BENCH_HEADROOM"
  source "$SUBJECT_SRC"
  run bench_prom "$T0" "$(pipeline_json "$T0")"
  assert_success
  assert_line 'agent_chain_wip{step="backlog"} 2'
  assert_line 'agent_chain_age_ratio{step="running"} 0.5'
  assert_line 'agent_chain_score{step="queued"} 0.67'
  assert_line 'agent_chain_moves{step="inbox",dir="in"} 2'
  assert_line 'agent_chain_drift 0'
  assert_line 'agent_chain_inbox_drift 0'
  assert_line 'agent_chain_wip{stage="dispatch"} 5'
  assert_line 'agent_chain_score{stage="dispatch"} 0'
  refute_output --partial 'stage="promote"'
  refute_output --regexp 'step="(admission|dispatch|promote)"'
  refute_output --regexp '^agent_chain_(age_minutes|dwell_minutes)'
  assert_line 'agent_bench_kpi{kpi="step_age_p90_queued",window="7d"} 120'
  assert_line 'agent_bench_kpi_limit{kpi="chain_drift"} 0'
}

# ask_line <id> <status> <task>: one agent-ask list --all line, its first eight columns
ask_line() { printf '%s\tagent-runtime\tdefault\t%s\tchoice\tq?\ta|b\t%s\n' "$1" "$2" "$3" >> "$ASKSALL"; }

@test "pipeline --check ask-hold: a queued item a pending ask names trips it unless an ask:<id> tag holds it; running items, answered asks and other tasks pass; an unreadable source exits 2 (ar-10134)" {
  export BENCH_ITEMS_CMD=items-stub
  : > "$ASKSALL"
  ask_line k1 pending a; ask_line k2 pending b; ask_line k3 pending c; ask_line k4 answered d; ask_line k5 pending row-77
  # the live list is thousands of asks: past 128 KB it cannot go to jq as one argument
  for n in $(seq 3000); do printf 'old%s\tagent-runtime\tdefault\tanswered\tchoice\tq?\ta|b\tgone\n' "$n"; done >> "$ASKSALL"
  items_stub "$(item a queued high human '{"tags":"ask:k1"}')" "$(item b queued high human '{"tags":"cleanup ask:k2=land+close"}')" \
    "$(item c running high human '{"sessions":"s1"}')" "$(item d queued high human)"
  run "$SUBJECT" pipeline --check ask-hold
  assert_success
  assert_output ''
  # NEGATIVE CONTROL: a queued item with no ask tag, and one tagged for another ask (ask:k10 is not ask:k1)
  items_stub "$(item a queued high human '{"tags":"ask:k10"}')" "$(item b queued high human)" "$(item c queued high human '{"tags":"ask:k3"}')"
  run "$SUBJECT" pipeline --check ask-hold
  assert_failure 1
  assert_output '2 queued that a pending ask names but no ask:<id> tag holds: a (ask k1), b (ask k2)'
  export BENCH_ASKS_ALL_CMD=false
  run "$SUBJECT" pipeline --check ask-hold
  assert_failure 2
  assert_output 'unreadable: agent-ask list --all'
  export BENCH_ASKS_ALL_CMD=asks-all-stub BENCH_ITEMS_CMD=false
  run "$SUBJECT" pipeline --check ask-hold
  assert_failure 2
  assert_output 'unreadable: the active queue items'
}
