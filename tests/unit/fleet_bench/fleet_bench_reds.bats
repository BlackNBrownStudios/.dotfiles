#!/usr/bin/env bats
# fleet-bench, reds (the native reds verb, src/fleet/src/bench/native/reds): each red fix's outcome against what is red now, its project, board row, area and name.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 8 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "reds: each red fix's outcome is read against what is red now, and the unfixed merges are a KPI" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  watch fine OK -100 normal; watch back TRIP -600 normal; watch stuck TRIP -90000 normal
  red_item a done 'check(watch): fine tripped since 2026-11-01, expected: fine' -7200 -3600 r#1 sha1
  red_item b done 'check(watch): back tripped since 2026-11-01, expected: back' -7200 -3600 r#2 sha2
  red_item c done 'check(watch): stuck tripped since 2026-11-01, expected: stuck' -7200 -3600 r#3 sha3
  red_item d done 'check(watch): other tripped since 2026-11-01' -7200 -3600 r#4 -
  red_item e running 'fix(runner): beta is FAILED: x' -600 - - -
  red_item f done 'check(watch): gone tripped since 2026-11-01' -7200 -3600 - - ok
  red_item g done 'check(watch): gone tripped since 2026-11-01' -7200 -3600 - - failed
  red_item h done 'fix: not a red' -7200 -3600 r#9 sha9 ok 'night'
  red_item i done 'check(watch): stuck tripped since 2026-11-01, expected: stuck' -7200 -3600 - - cancelled   # handed to its owner while the watch is still red
  red_item j done 'check(watch): stuck tripped since 2026-11-01, expected: stuck' -7200 -3600 r#10 sha10 cancelled   # a merge outranks the cancel: its red still reads
  for w in fine back stuck; do parses "check(watch): $w tripped since 2026-11-01, expected: $w" check watch "$w tripped since 2026-11-01, expected: $w"; done
  for w in other gone; do parses "check(watch): $w tripped since 2026-11-01" check watch "$w tripped since 2026-11-01"; done
  parses 'fix(runner): beta is FAILED: x' fix runner 'beta is FAILED: x'
  run "$SUBJECT" reds --json
  assert_success
  run jq -rs 'map("\(.slug) \(.red) \(.outcome) \(.fix_min)") | .[]' <<<"$output"
  assert_output "$(printf '%s\n' 'a watch fine fixed 60' 'b watch back came back 60' 'c watch stuck still red 60' \
    'd watch other needs merge null' 'e runner beta fixing null' 'f watch gone cleared null' 'g watch gone no fix null' 'i watch stuck cancelled null' 'j watch stuck still red 60')"
  run "$SUBJECT" reds
  assert_line '9 red fixes in 7d: 1 came back, 1 cancelled, 1 cleared, 1 fixed, 1 fixing, 1 needs merge, 1 no fix, 2 still red'
  assert_line '| a | watch fine | fixed | '"$(date -u -d "@$((T0 - 7200))" +%FT%H:%M)"' | 60 | r#1 |'
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 3
  # SENTINEL_SINCE (a watch's fix) after these fixes finished: none of them counts; one before them: all do
  SENTINEL_SINCE=$((T0 - 1800)) run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 0
  SENTINEL_SINCE=$((T0 - 7200)) run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 3
}

# 2026-12-07: one watch read 9 "fixed" merges in 7 days, each green at the read and red again a day later.
@test "reds: a merged fix its red was queued again after came back, red now or not; the loops head the text" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  watch loop OK -100 normal; watch once OK -100 normal
  red_item a done 'check(watch): loop tripped since 2026-11-01, expected: loop' -90000 -86400 r#1 sha1
  red_item b done 'check(watch): loop tripped since 2026-11-01, expected: loop' -50000 -40000 r#2 sha2
  red_item c done 'check(watch): loop tripped since 2026-11-01, expected: loop' -7200 -3600 r#3 sha3
  red_item d done 'check(watch): once tripped since 2026-11-01, expected: once' -7200 -3600 r#4 sha4
  for w in loop once; do parses "check(watch): $w tripped since 2026-11-01, expected: $w" check watch "$w tripped since 2026-11-01, expected: $w"; done
  run "$SUBJECT" reds --json
  assert_success
  run jq -rs 'map("\(.slug) \(.outcome)") | .[]' <<<"$output"
  assert_output "$(printf '%s\n' 'a came back' 'b came back' 'c fixed' 'd fixed')"
  run "$SUBJECT" reds
  assert_line 'looping (queued again after 2 or more closes): watch loop 3'
  # a and b are misses the later items own (b and c), so reds_unfixed leaves them out (ar-9159)
  assert_equal "$(jq -rs 'map("\(.slug) \(.owner)") | join(",")' <<<"$("$SUBJECT" reds --json)")" 'a b,b c,c null,d null'
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 0
  # NEGATIVE CONTROL: closes whose PR never merged are no close cause_backs counts, so no loop either
  watch pend OK -100 normal
  red_item e done 'check(watch): pend tripped since 2026-11-01, expected: pend' -90000 -86400 r#5 - failed
  red_item f done 'check(watch): pend tripped since 2026-11-01, expected: pend' -50000 -40000 r#6 - failed
  red_item g queued 'check(watch): pend tripped since 2026-11-01, expected: pend' -3600 - - -
  parses 'check(watch): pend tripped since 2026-11-01, expected: pend' check watch 'pend tripped since 2026-11-01, expected: pend'
  run "$SUBJECT" reds
  assert_line 'looping (queued again after 2 or more closes): watch loop 3'
}

# ar-9159: ar-9156 found 46 misses, each with a later item or an open board row as its owner, yet the
# chain-reds_unfixed watch tripped on them and queued a fix-red item no PR of its own could clear.
@test "reds: a live miss an open board row keys is owned, so chain-reds_unfixed reads clear and queues no fix" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  watch stuck TRIP -90000 normal
  red_item c done 'check(watch): stuck tripped since 2026-11-01, expected: stuck' -7200 -3600 r#3 sha3
  parses 'check(watch): stuck tripped since 2026-11-01, expected: stuck' check watch 'stuck tripped since 2026-11-01, expected: stuck'
  # the row as triage files it, a writer's leading tag on it (board_key_rows cuts it)
  printf 'board.md\t6\t%s\t- [ ] %s <!-- %s -->\n' '#from/fleet-bench check(watch): stuck tripped since 2026-11-01' \
    '#from/fleet-bench check(watch): stuck tripped since 2026-11-01' "$(caused 'check(watch): stuck tripped since' ar-77)" >> "$BOARD"
  run "$SUBJECT" reds --json
  assert_success
  assert_output --partial '"slug":"c"'
  assert_equal "$(jq -r '"\(.outcome) \(.owner)"' <<<"$output")" 'still red row:ar-77'
  printf '%s\n' reds_unfixed_max=0 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" chain --check --kpi reds_unfixed
  assert_success
  # a row a fix session started still owns it
  sed -i 's/- \[ \] #from/- [\/] #from/' "$BOARD"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --check --kpi reds_unfixed
  assert_success
  # NEGATIVE CONTROL: the row closed, nothing owns the miss, and the watch trips
  sed -i 's/- \[\/\] #from/- [x] #from/' "$BOARD"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  run "$SUBJECT" chain --check --kpi reds_unfixed
  assert_failure 1
  assert_output 'reds_unfixed 1 (max 0)'
  # NEGATIVE CONTROL: a board that cannot be read is no owner read as absent: reds_unfixed reads ?
  printf '#!/usr/bin/env bash\n[ "$5" = list ] && exit 1\nexec notes "$@"\n' > "$SANDBOX/bin/notes-unread"
  chmod +x "$SANDBOX/bin/notes-unread"
  rm -f "$FLEET_BENCH_DIR"/chain.*.counts
  BENCH_NOTES_CMD=notes-unread run "$SUBJECT" chain --check --kpi reds_unfixed
  assert_failure 2
  assert_line 'unreadable: reds_unfixed could not be counted'
}

# ar-11103 (2026-12-23): three reds, each 11 to 25 minutes old and so not yet triage's to file, read
# unowned in three hourly probes, so chain-reds_unfixed tripped and queued a fix with nothing to fix.
@test "reds: a fix that came back is triage's until a pass reads its red, then counts unless triage keeps it in improvements.md" {
  log_triage_setup
  local reds="$HOME/.local/state/agentctl/triage-reds"
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  printf '%s\n' reds_unfixed_max=0 >> "$KPI_THRESHOLDS"
  red_item c done 'check(watch): stuck tripped since 2026-11-01, expected: stuck' -7200 -3600 r#3 sha3
  parses 'check(watch): stuck tripped since 2026-11-01, expected: stuck' check watch 'stuck tripped since 2026-11-01, expected: stuck'
  owner() { "$SUBJECT" reds --json | jq -r '"\(.outcome) \(.owner)"'; }
  probe() { rm -f "$FLEET_BENCH_DIR"/chain.*.counts; run "$SUBJECT" chain --check --kpi reds_unfixed; }
  # the pass runs at the fixture's T0, so its record is stamped then, not at the wall clock
  pass() { run "$SUBJECT_TRIAGE" triage; touch -d "@$T0" "$reds"; }
  # tripped ten minutes ago: the pass leaves it out, and the miss waits for one that reads it
  watch stuck TRIP -600 high
  pass
  assert_success
  assert_equal "$(cat "$reds")" ''
  assert_equal "$(owner)" 'came back triage'
  probe; assert_success
  # NEGATIVE CONTROL: a pass past its patience still left it out, so none will file it and it counts
  watch stuck TRIP -3000 high
  assert_equal "$(owner)" 'came back null'
  probe; assert_failure 1
  # the next pass reads it and files the row that owns it
  pass
  assert_equal "$(cat "$reds")" $'check(watch): stuck tripped since\t#high'
  [[ "$(owner)" == 'came back row:'* ]]
  # NEGATIVE CONTROL: that row gone, a pass has read the red and nothing owns it, so it counts
  : > "$BOARD"; : > "$BOARD.agent-runtime"
  assert_equal "$(owner)" 'came back null'
  probe; assert_failure 1; assert_output 'reds_unfixed 1 (max 0)'
  # below high triage files no row and keeps it in improvements.md (ar-10988)
  watch stuck TRIP -3000 normal
  pass
  : > "$BOARD"; : > "$BOARD.agent-runtime"   # the stub's add has no intake gate, so it filed a row notes refuses
  assert_equal "$(owner)" 'came back improvements'
  probe; assert_success
  # NEGATIVE CONTROL: triage stopped, so its last pass is no evidence
  touch -d "@$((T0 - 7200))" "$reds"
  probe; assert_failure 1
}

@test "reds: a fix in hand names its session and is due at the p90 of the window's merged fix times" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  watch fine OK -100 normal
  red_item a done 'check(watch): fine tripped since 2026-11-01, expected: fine' -7200 -3600 r#1 sha1   # 60 min
  red_item b done 'check(watch): fine tripped since 2026-11-01, expected: fine' -7200 -6000 r#2 sha2   # 20 min
  red_item c done 'check(watch): fine tripped since 2026-11-01, expected: fine' -9000 -3600 r#3 sha3   # 90 min
  red_item d done 'check(watch): fine tripped since 2026-11-01, expected: fine' -7200 -6600 r#4 sha4   # 10 min
  red_item f done 'check(watch): fine tripped since 2026-11-01, expected: fine' -7200 -5400 r#5 sha5   # 30 min
  red_item e running 'fix(runner): beta is FAILED: x' -600 - - -
  red_item q queued 'fix(runner): gamma is FAILED: x' -60 - - -
  jq -c 'if .slug == "e" then . + {session: "lab:dotfiles-agent-7"} else . end' "$ITEMS" > "$ITEMS.new" && mv "$ITEMS.new" "$ITEMS"
  parses "check(watch): fine tripped since 2026-11-01, expected: fine" check watch "fine tripped since 2026-11-01, expected: fine"
  parses 'fix(runner): beta is FAILED: x' fix runner 'beta is FAILED: x'
  parses 'fix(runner): gamma is FAILED: x' fix runner 'gamma is FAILED: x'
  # Five merged fixes, 10 to 90 minutes: the nearest-rank p90 is 90
  run "$SUBJECT" reds --json
  assert_success
  run jq -rs 'map("\(.slug) \(.session) \(.due)") | .[]' <<<"$output"
  assert_output "$(printf '%s\n' 'a null null' 'b null null' 'c null null' 'd null null' 'f null null' "e lab:dotfiles-agent-7 $((T0 - 600 + 5400))" "q null $((T0 - 60 + 5400))")"
  # Too few merged fixes for a basis: no due time, never a guessed one
  jq -c 'select(.slug != "f")' "$ITEMS" > "$ITEMS.new" && mv "$ITEMS.new" "$ITEMS"
  run "$SUBJECT" reds --json
  assert_equal "$(jq -rs 'map(.due) | unique | @json' <<<"$output")" '[null]'
}

@test "reds: each row carries the project of its queue item, so the Alerts tab can file a fix under it" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  watch fine OK -100 normal
  red_item a done 'check(watch): fine tripped since 2026-11-01, expected: fine' -7200 -3600 r#1 sha1
  parses 'check(watch): fine tripped since 2026-11-01, expected: fine' check watch 'fine tripped since 2026-11-01, expected: fine'
  jq -c '. + {project: "home-config"}' "$ITEMS" > "$ITEMS.p" && mv "$ITEMS.p" "$ITEMS"
  run "$SUBJECT" reds --json
  assert_success
  assert_equal "$(jq -r '.project' <<<"$output")" home-config
  # an item naming no project reads as "", never null: hub-core's Red.project is a String
  jq -c 'del(.project)' "$ITEMS" > "$ITEMS.p" && mv "$ITEMS.p" "$ITEMS"
  run "$SUBJECT" reds --json
  assert_success
  assert_equal "$(jq -c '.project' <<<"$output")" '""'
}

@test "reds: each row names its board row id, the ticket the Alerts tab links, from row: or a board: from; none reads null" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  watch fine OK -100 normal
  red_item a done 'check(watch): fine tripped since 2026-11-01, expected: fine' -7200 -3600 r#1 sha1
  parses 'check(watch): fine tripped since 2026-11-01, expected: fine' check watch 'fine tripped since 2026-11-01, expected: fine'
  jq -c '. + {row: "agent-runtime:ar-5133"}' "$ITEMS" > "$ITEMS.p" && mv "$ITEMS.p" "$ITEMS"
  run "$SUBJECT" reds --json
  assert_success
  assert_equal "$(jq -r '.row' <<<"$output")" ar-5133
  jq -c 'del(.row) + {from: "board:home-config:hc-9"}' "$ITEMS" > "$ITEMS.p" && mv "$ITEMS.p" "$ITEMS"
  run "$SUBJECT" reds --json
  assert_success
  assert_equal "$(jq -r '.row' <<<"$output")" hc-9
  # negative control: an item with no row and no board: from keeps its line, with row null
  jq -c 'del(.row) + {from: "human"}' "$ITEMS" > "$ITEMS.p" && mv "$ITEMS.p" "$ITEMS"
  run "$SUBJECT" reds --json
  assert_success
  assert_equal "$(jq -c '.row' <<<"$output")" null
  assert_equal "$(jq -r '.slug' <<<"$output")" a
}

@test "reds: a merged fix whose red is routed to alert reads alert route and is not unfixed; with no alert line it counts" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  printf '^check.watch.: (paged|repaged) tripped\talert\t-\tthe watch pages\t-\n' > "$TRIAGE_ROUTES"
  watch paged TRIP -90000 normal; watch repaged TRIP -600 normal; watch stuck TRIP -90000 normal
  red_item a done 'check(watch): paged tripped since 2026-11-01, expected: paged' -7200 -3600 r#1 sha1
  red_item b done 'check(watch): stuck tripped since 2026-11-01, expected: stuck' -7200 -3600 r#2 sha2
  red_item c done 'check(watch): repaged tripped since 2026-11-01, expected: repaged' -7200 -3600 r#3 sha3   # tripped again after the merge
  for w in paged repaged stuck; do parses "check(watch): $w tripped since 2026-11-01, expected: $w" check watch "$w tripped since 2026-11-01, expected: $w"; done
  run "$SUBJECT" reds --json
  assert_success
  run jq -rs 'map("\(.slug) \(.outcome)") | .[]' <<<"$output"
  assert_output "$(printf '%s\n' 'a alert route' 'b still red' 'c alert route')"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 1
  # NEGATIVE CONTROL: with no alert line for it, the same red counts as unfixed
  : > "$TRIAGE_ROUTES"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 3
}

@test "reds: a red's area and name come from one notes row parse; a title it does not parse reads as itself, and a failed parse fails" {
  log_triage_setup
  red_item a running 'fix(watch): kitchen-puck, voice is down' -600 - - -
  red_item b running 'the kitchen puck is down' -600 - - -
  printf '{"slug":"c","state":"running","title":"fix(watch): two\\nlines","queued":null,"tags":"red"}\n' >> "$ITEMS"
  red_item d done 'fix(watch): , x' -7200 -3600 r#4 sha4
  parses 'fix(watch): , x' fix watch ', x'
  parses 'fix(watch): kitchen-puck, voice is down' fix watch 'kitchen-puck, voice is down'
  parses 'fix(watch): two lines' fix watch 'two lines'
  run "$SUBJECT" reds --json
  assert_success
  run jq -rs 'map("\(.slug) \(.red)") | .[]' <<<"$output"
  assert_output "$(printf '%s\n' 'a watch kitchen-puck' 'b the kitchen puck is down' 'c watch two' 'd fix(watch): , x')"
  assert_equal "$(grep -c '^row parse' "$NLOG")" 1
  # NEGATIVE CONTROL: a notes that cannot parse is said, and the KPIs read ? rather than counting the reds untyped
  printf '#!/usr/bin/env bash\n[ "$1" != row ] || exit 1\n' > "$SANDBOX/bin/notes"
  run "$SUBJECT" reds
  assert_failure
  assert_output --partial 'reds: notes row parse failed'
  refute_output --partial 'cannot read the queue'
  run "$SUBJECT" ledger
  assert_line 'reds_unfixed=?'
}

@test "reds: red titles past the 128 KB one argument can carry still parse, read as a file" {
  log_triage_setup
  local pad i
  pad=$(printf 'x%.0s' {1..1000})
  for i in $(seq 1 140); do
    printf '{"slug":"s%s","state":"running","title":"fix(watch): w%s %s","queued":null,"tags":"red"}\n' "$i" "$i" "$pad"
  done >> "$ITEMS"
  parses "fix(watch): w7 $pad" fix watch "w7 $pad"
  run "$SUBJECT" reds --json
  assert_success
  assert_equal "$(jq -rs 'map(select(.slug == "s7")) | .[0].red' <<<"$output")" 'watch w7'
}

# 2026-12-19 (ar-10644): ar-4554 merged at 07:23Z, its watch was quarantined at 07:28Z and the item was closed
# at 08:33Z; the close time stood in for the merge time, so the owner's red counted as unfixed.
@test "reds: a quarantine taken after the PR merged owns the red though the item closed after it" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  watch waits TRIP -90000 normal
  printf 'TRIP exit 1\nRED soak has no runner\n' > "$TRIAGE_WATCH_STATE/waits.out"
  printf '%s ask:a1 %s Unity is off\n' $(( $(date +%s) + 3600 )) $((T0 - 5000)) > "$SENTINEL_QUARANTINE/waits.quarantine"
  printf 'TRIP exit 1\nRED soak has no runner\n' > "$SENTINEL_QUARANTINE/waits.quarantine.covers"
  jq -cn --arg q "$(date -u -d "@$((T0 - 7200))" +%FT%TZ)" --arg f "$(date -u -d "@$((T0 - 3600))" +%FT%TZ)" \
    '{slug: "a", state: "done", title: "check(watch): waits tripped since 2026-11-01, expected: waits",
      queued: $q, finished: $f, pr: "o/r#9", merged: "sha-a", status: "ok", tags: "red cause:waits", outcome: "landed"}' >> "$ITEMS"
  parses "check(watch): waits tripped since 2026-11-01, expected: waits" check watch "waits tripped since 2026-11-01, expected: waits"
  # no merge time in the ledger: the close (T0 - 3600) stands in, after the quarantine, so the red counts
  run "$SUBJECT" reds --json
  assert_equal "$(jq -r '.outcome' <<<"$output")" "still red"
  # the ledger dates the merge before the quarantine was taken: owned
  mkdir -p "$FLEET_BENCH_DIR"
  jq -cn --argjson m $((T0 - 5400)) '{repo: "o/r", number: 9, merged_epoch: $m}' > "$FLEET_BENCH_DIR/pr-ci.jsonl"
  run "$SUBJECT" reds --json
  assert_equal "$(jq -r '.outcome' <<<"$output")" owned
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 0
  # NEGATIVE CONTROL: a merge after the quarantine was taken still counts (ar-9156)
  jq -cn --argjson m $((T0 - 4000)) '{repo: "o/r", number: 9, merged_epoch: $m}' > "$FLEET_BENCH_DIR/pr-ci.jsonl"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 1
}

@test "reds: an unreadable queue fails and says so, and its KPIs read ? instead of 0" {
  log_triage_setup
  TRIAGE_ITEMS_CMD=false run "$SUBJECT" reds
  assert_failure
  assert_output --partial 'reds: cannot read the queue'
  TRIAGE_ITEMS_CMD=false run "$SUBJECT" ledger
  assert_line 'reds_unfixed=?'
  assert_line 'red_fix_min_p50=?'
}

# 2026-11-30 (ar-6977): mkt-costs-stale, routed owned:mkt-27, and playground-nightly, under a quarantine,
# counted in reds_unfixed though triage reads both as owned elsewhere and no merge clears them.
@test "reds: a merged fix whose red an owned: route or a live quarantine holds reads owned and is not unfixed" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  printf '^check.watch.: kept tripped\towned:mk-1\t-\tthe row owns it\t-\n' > "$TRIAGE_ROUTES"
  watch kept TRIP -90000 normal; watch waits TRIP -90000 normal; watch stuck TRIP -90000 normal
  printf 'TRIP exit 1\nRED soak has no runner\n' > "$TRIAGE_WATCH_STATE/waits.out"
  # taken after the fix merged (T0 - 3600), as the human's Unity pause was
  printf '%s ask:a1 %s Unity is off\n' $(( $(date +%s) + 3600 )) $((T0 - 60)) > "$SENTINEL_QUARANTINE/waits.quarantine"
  printf 'TRIP exit 1\nRED soak has no runner\n' > "$SENTINEL_QUARANTINE/waits.quarantine.covers"
  # three merged red fixes, each closed ok an hour after it was queued (fleet_bench.bats red_item's shape)
  for w in kept waits stuck; do
    jq -cn --arg w "$w" --arg q "$(date -u -d "@$((T0 - 7200))" +%FT%TZ)" --arg f "$(date -u -d "@$((T0 - 3600))" +%FT%TZ)" \
      '{slug: ({kept: "a", waits: "b", stuck: "c"}[$w]), state: "done", title: "check(watch): \($w) tripped since 2026-11-01, expected: \($w)",
        queued: $q, finished: $f, pr: "r#\($w)", merged: "sha-\($w)", status: "ok", tags: "red cause:\($w)", outcome: "landed"}' >> "$ITEMS"
  done
  for w in kept waits stuck; do parses "check(watch): $w tripped since 2026-11-01, expected: $w" check watch "$w tripped since 2026-11-01, expected: $w"; done
  run "$SUBJECT" reds --json
  assert_success
  run jq -rs 'map("\(.slug) \(.outcome)") | .[]' <<<"$output"
  assert_output "$(printf '%s\n' 'a owned' 'b owned' 'c still red')"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 1
  # a fix that merged after the quarantine was taken and did not hold is no owner's: it counts
  printf '%s ask:a1 %s Unity is off\n' $(( $(date +%s) + 3600 )) $((T0 - 7000)) > "$SENTINEL_QUARANTINE/waits.quarantine"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 2
  # 2026-12-15 (ar-9156): pr-blocked's quarantine started before #5870 merged and its owner retook the covers
  # after it; the retake (<watch>.quarantine.taken) dates it, not the start a renewal keeps for the cap
  printf '%s\n' $((T0 - 60)) > "$SENTINEL_QUARANTINE/waits.quarantine.taken"
  run "$SUBJECT" reds --json
  assert_equal "$(jq -r 'select(.slug == "b") | .outcome' <<<"$output")" owned
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 1
  # covers taken before the merge, an emptied (ended) taken file or none at all read as the start again
  for taken in before empty none; do
    case $taken in
      before) printf '%s\n' $((T0 - 6000)) > "$SENTINEL_QUARANTINE/waits.quarantine.taken" ;;
      empty) : > "$SENTINEL_QUARANTINE/waits.quarantine.taken" ;;
      none) rm -f "$SENTINEL_QUARANTINE/waits.quarantine.taken" ;;
    esac
    run "$SUBJECT" chain --json
    assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 2
  done
  printf '%s ask:a1 %s Unity is off\n' $(( $(date +%s) + 3600 )) $((T0 - 60)) > "$SENTINEL_QUARANTINE/waits.quarantine"
  # NEGATIVE CONTROL: a red line the quarantine was not taken on, and no owned: line, count again
  printf 'TRIP exit 1\nRED soak has no runner\nRED tests failed\n' > "$TRIAGE_WATCH_STATE/waits.out"
  : > "$TRIAGE_ROUTES"
  run "$SUBJECT" chain --json
  assert_equal "$(jq -r '.reds_unfixed["7d"]' <<<"$output")" 3
}
