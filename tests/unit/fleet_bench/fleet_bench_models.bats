#!/usr/bin/env bats
# fleet-bench, models, sources, skills and landed (lib/kpi.sh): outcomes per model and lane, points and dollars per source.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 23 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
load '../../helpers/pin_zone'
bats_require_minimum_version 1.5.0

@test "skills: each skill's items are scored on landed, held, CI, fix-ci and reds held, with the counts behind each ratio" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  export BENCH_DONE_ITEMS_CMD=items-stub BENCH_SKILLS_DIR="$SANDBOX/skills"
  mkdir -p "$BENCH_SKILLS_DIR/fix-red" "$BENCH_SKILLS_DIR/one-shot" "$FLEET_BENCH_DIR"
  touch "$BENCH_SKILLS_DIR/fix-red/SKILL.md" "$BENCH_SKILLS_DIR/one-shot/SKILL.md"
  watch fine OK -100 normal; watch back TRIP -600 normal
  red_item a done 'check(watch): fine tripped since 2026-11-01, expected: fine' -7200 -3600 o/r#1 sha1
  red_item b done 'check(watch): back tripped since 2026-11-01, expected: back' -7200 -3600 o/r#2 sha2
  red_item c done 'fix: a feature' -7200 -3600 o/r#3 sha3 ok night
  red_item d done 'fix: another' -7200 -3600 - - failed night
  red_item e done 'fix: dropped' -7200 -3600 - - cancelled night
  red_item f done 'fix: no outcome row yet' -7200 -3600 o/r#9 sha9 ok night
  for w in fine back; do parses "check(watch): $w tripped since 2026-11-01, expected: $w" check watch "$w tripped since 2026-11-01, expected: $w"; done
  # a and e ran in s1, b in s2, c and d in s3 (c after a fix-ci try); f's session has no outcome row
  jq -c '. + ({a: {sessions: "s1"}, e: {sessions: "s1"}, b: {sessions: "s2"}, c: {sessions: "s3", fix_tries: "1 abc"}, d: {sessions: "s3"}, f: {sessions: "s9"}}[.slug])' "$ITEMS" > "$ITEMS.new"
  mv "$ITEMS.new" "$ITEMS"
  # a Skill call counts; a slash command counts when it names a skill dir, its plugin prefix dropped; /exit is no skill
  out_row game '{session_id: "s1", updated_epoch: ($t - 3600), uses: {skills: {"fix-red": 1}, slash: {"one-shot": 1}}}'
  out_row game '{session_id: "s2", updated_epoch: ($t - 3600), uses: {slash: {"my:fix-red": 1}}}'
  out_row game '{session_id: "s3", updated_epoch: ($t - 3600), uses: {slash: {"one-shot": 1, "exit": 1}}, prs: [{repo: "o/r", number: 3, reverted: true}]}'
  ci_row '{repo: "o/r", number: 1, ci_red: 0, gate_runs: 1, gate_red: 0}'
  ci_row '{repo: "o/r", number: 3, ci_red: 2, gate_runs: 1, gate_red: 1}'
  run "$SUBJECT" skills --json
  assert_success
  run jq -c '.skills[] | [.skill, .items, .cancelled, .landed, .landed_rate, .failed, .held_rate, .ci_prs, .ci_red_per_pr, .first_pass_share, .fixed_rate, .reds, .reds_held_rate]' <<<"$output"
  assert_output "$(printf '%s\n' '["all items",5,1,4,0.8,1,0.75,2,1,0.5,1,2,0.5]' '["one-shot",3,1,2,0.667,1,0.5,2,1,0.5,1,1,1]' \
    '["fix-red",2,1,2,1,0,1,1,0,1,null,2,0.5]' '["none recorded",1,0,1,1,0,1,0,null,null,null,0,null]')"
  # the reds read covers the same window as the items: a 3-day run asks both from 3 days back
  printf '#!/usr/bin/env bash\necho "$*" >> %q\ncat %q\n' "$SANDBOX/since.log" "$ITEMS" > "$SANDBOX/bin/items-stub"
  run "$SUBJECT" skills --days 3
  assert_success
  assert_line '| one-shot | 3 | 1 | 0.667 (2/3) | 1 | 0.5 (1/2) | 1 (2 PRs) | 0.5 (1/2) | 1 (1/1) | 1 (1/1) |'
  assert_line '| fix-red | 2 | 1 | 1 (2/2) | 0 | 1 (2/2) | 0 (1 PRs) | 1 (1/1) | - | 0.5 (1/2) |'
  refute_line --partial '| exit |'
  run sort -u "$SANDBOX/since.log"
  assert_output --partial "--since $(date -d "@$((T0 - 3 * 86400))" +%F)"
  refute_output --partial "--since $(date -d "@$((T0 - 7 * 86400))" +%F)"
  # an unreadable reds read leaves its column ?, never 0, and the rest still prints
  printf '#!/usr/bin/env bash\nexit 3\n' > "$SANDBOX/bin/notes"
  run "$SUBJECT" skills
  assert_success
  assert_line '| fix-red | 2 | 1 | 1 (2/2) | 0 | 1 (2/2) | 0 (1 PRs) | 1 (1/1) | - | ? |'
  run "$SUBJECT" skills --days 0
  assert_failure 2
}

@test "landed: each landed item is scored by kind, its row's source and its target, with dollars, held, KPI verdicts and reds behind each" {
  log_triage_setup
  : > "$AGENTCTL_STATE_DIR/runs.jsonl"
  export BENCH_DONE_ITEMS_CMD=items-stub
  watch fine OK -100 normal
  red_item a done 'check(watch): fine tripped since 2026-11-01, expected: fine' -7200 -3600 o/r#1 sha1
  parses 'check(watch): fine tripped since 2026-11-01, expected: fine' check watch 'fine tripped since 2026-11-01, expected: fine'
  red_item b done 'feat: a KPI claim' -7200 -3600 o/r#2 sha2 ok night
  red_item c done 'fix: a reverted fix' -7200 -3600 o/r#3 sha3 ok night
  red_item d done 'a phase' -7200 -3600 o/r#4 sha4 ok night
  red_item e done 'no row' -7200 -3600 o/r#5 sha5 ok night
  red_item f done 'an old row' -7200 -3600 o/r#6 sha6 ok night
  red_item g done 'failed' -7200 -3600 - - failed night
  red_item h done 'ok, no PR' -7200 -3600 - - ok night
  red_item i done 'another project' -7200 -3600 o/r#9 sha9 ok night
  red_item j done 'a bare word' -7200 -3600 o/r#10 sha10 ok night
  red_item k done 'before the window' -1300000 -1296000 o/r#11 sha11 ok night
  red_item l done 'a phase of that plan' -7200 -3600 o/r#12 sha12 ok night
  red_item m done 'asked by the human' -7200 -3600 o/r#13 sha13 ok night
  red_item n done 'a session own filing' -7200 -3600 o/r#14 sha14 ok night
  red_item o done 'filed from a board row' -7200 -3600 o/r#15 sha15 ok night
  red_item p done 'filed by an intake runner' -7200 -3600 o/r#16 sha16 ok night
  red_item q done 'plan Q, no tag' -7200 -3600 o/r#17 sha17 ok night
  red_item r done 'plan Q, no tag either' -7200 -3600 o/r#18 sha18 ok night
  red_item s done 'plan Q, the phase with the tag' -7200 -3600 o/r#19 sha19 ok night
  red_item t done 'filed by item m' -7200 -3600 o/r#20 sha20 ok night
  red_item u done 'from a row item q works' -7200 -3600 o/r#21 sha21 ok night
  red_item v done 'filed by triage, tagged on the board line' -7200 -3600 o/r#22 sha22 ok night
  jq -c '. + {project: "agent-runtime"} + ({
      a: {type: "fix", row: "agent-runtime:ar-10", cost_usd: "3"},
      b: {type: "feat", row: "agent-runtime:ar-11", cost_usd: "2"},
      c: {type: "fix", from: "board:agent-runtime:ar-12", cost_usd: "1.5", gateway_cost_usd: "0.5", sessions: "s3"},
      d: {task: "Phase 2 of the plan /p.md: P2 a phase", plan: "/p.md", row: "agent-runtime:ar-13", cost_usd: "1"},
      e: {type: "chore", task: "chore(x): no row"},
      f: {type: "run", task: "run(notes): an old row", row: "agent-runtime:ar-2", cost_usd: "1"},
      i: {project: "home-config", row: "home-config:hc-x"},
      k: {type: "fix", row: "agent-runtime:ar-10", cost_usd: "9"},
      l: {plan: "/p.md", row: "agent-runtime:ar-14", from: "session"},
      m: {type: "test", row: "agent-runtime:ar-15", from: "human"},
      n: {type: "refactor", row: "agent-runtime:ar-16", from: "session"},
      o: {type: "perf", from: "board:agent-runtime:ar-12"},
      p: {type: "ci", from: "auto:adopt"},
      q: {type: "style", plan: "/q.md", row: "agent-runtime:ar-17", from: "session"},
      r: {type: "build", plan: "/q.md", row: "agent-runtime:ar-18", from: "session"},
      s: {type: "revert", plan: "/q.md", row: "agent-runtime:ar-19", from: "session"},
      t: {type: "docs", row: "agent-runtime:ar-20", from: "item:m"},
      u: {type: "bench", row: "agent-runtime:ar-21", from: "board:agent-runtime:ar-17"},
      v: {type: "deploy", row: "agent-runtime:ar-22", from: "session"},
      j: {task: "waybar: a word before a colon is no type"}}[.slug] // {})' "$ITEMS" > "$ITEMS.new"
  mv "$ITEMS.new" "$ITEMS"
  # a from the dream by triage, b from a plan, c by a hand session whose reason is retagged, d by the human
  # with #requested; nothing logged ar-2, below the first id the record minted. A row with no tag of its own takes
  # an ask (ar-8068): l the target of its plan's other phase, m the human's ask, n its session's own, o the target of
  # the board row it came from; p, from an intake runner, names none. q and r are phases of a plan whose later phase s
  # holds the tag (an untagged phase is skipped, not the end of the search); t names item m, u a row item q works
  local n=10
  ev() { n=$((n + 1)); jq -cn --arg ts "2026-11-20T10:$n:00-08:00" --arg a "$1" --arg id "$2" --arg by "$3" --arg w "$4" --arg x "$5" --arg o "${6:-}" \
    '{ts: $ts, action: $a, from: "agent-runtime", lane: "agent", id: $id, by: $by, why: $w, text: $x} + (if $o == "" then {} else {origin: $o} end)' >> "$BENCH_INGEST"; }
  ev filed ar-10 inbox-triage 'model: a red' '#agent #from/dream fix(x): a red'
  ev added ar-11 c7e6e068 '' 'feat(x): a KPI claim' plan
  ev added ar-12 ab12cd34 self-check 'fix(x): a reverted fix'
  # the newest reason wins, not the one that sorts last
  ev tagged ar-12 inbox-triage '+#why/upkeep +#high' 'fix(x): a reverted fix'
  ev tagged ar-12 inbox-triage '+#why/fault' 'fix(x): a reverted fix'
  ev added ar-13 human '' 'a phase #requested'
  ev added ar-19 human '' 'a phase #requested'
  # triage filed ar-22 with the line as the outbox wrote it, no #why/; the board line it then carried does (ar-8777), and
  # a later event's text with no tag does not take it back
  ev filed ar-22 inbox-triage 'model: a fault' '#agent #from/ar-5 fix(x): a triage-filed fix #size/s'
  ev started ar-22 fleet-dispatch '' 'fix(x): a triage-filed fix #size/s #why/runtime-fault'
  ev running ar-22 fleet-dispatch '' 'fix(x): a triage-filed fix #size/s'
  # a triage file under this board can carry the id of another: it sets no first id for ar-
  ev filed tr-1 inbox-triage '' 'a row of another board'
  claim ar-11 board_open 600 max 60 1
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  out_row game '{session_id: "s3", updated_epoch: ($t - 3600), prs: [{repo: "o/r", number: 3, reverted: true}]}'
  run "$SUBJECT" landed --json
  assert_success
  assert_equal "$(jq -c '[.landed, .cost_usd, .priced, .reds_read]' <<<"$output")" '[18,7.5,5,true]'
  run jq -c '.rows[] | [.slug, .kind, .source, .target, .cost_usd, .reverted, .red]' <<<"$output"
  assert_output "$(printf '%s\n' '["a","fix","from: dream","red",3,false,"fixed"]' '["b","feat","plan","kpi",2,false,null]' \
    '["c","fix","self-check","why/fault",0.5,true,null]' '["d","plan phase","human","requested",1,false,null]' \
    '["e","chore","no row","none",null,false,null]' '["f","run","pre-log","none",1,false,null]' \
    '["j","untyped","no row","none",null,false,null]' \
    '["l","plan phase","unrecorded","requested",null,false,null]' '["m","test","unrecorded","requested",null,false,null]' \
    '["n","refactor","unrecorded","session",null,false,null]' '["o","perf","self-check","why/fault",null,false,null]' \
    '["p","ci","no row","none",null,false,null]' '["q","style","unrecorded","requested",null,false,null]' \
    '["r","build","unrecorded","requested",null,false,null]' '["s","revert","human","requested",null,false,null]' \
    '["t","docs","unrecorded","requested",null,false,null]' '["u","bench","unrecorded","requested",null,false,null]' '["v","deploy","from: item or session","why/runtime-fault",null,false,null]')"
  run "$SUBJECT" landed --json
  assert_equal "$(jq -c '.by_kind[] | [.kind, .landed, .share, .cost_usd, .cost_share, .held]' <<<"$output" | awk 'NR<=1')" '["fix",2,0.111,3.5,0.467,1]'
  assert_equal "$(jq -c '.by_target[] | select(.target == "kpi") | [.kpi_claims, .kpi_pending]' <<<"$output")" '[1,1]'
  assert_equal "$(jq -c '.by_target[] | select(.target == "red") | [.reds, .reds_fixed, .reds_back]' <<<"$output")" '[1,1,0]'
  run "$SUBJECT" landed
  assert_success
  assert_line '| fix | 2 | 0.111 | $3.5 | 0.467 | 1/2 | - | 1 (1 fixed, 0 red again) |'
  assert_line '| plan | 1 | 0.056 | $2 | 0.267 | 1/1 | 1 (0 improved, 0 regressed, 1 pending) | - |'
  # another project is its own: home-config holds only i, whose row id has no number and still counts
  run "$SUBJECT" landed --project home-config --json
  assert_equal "$(jq -c '[.landed, .rows[0].slug, .rows[0].source]' <<<"$output")" '[1,"i","unrecorded"]'
  # an unreadable reds read leaves the reds null, never 0, and the rest still scores
  # (the native reds read says why on stderr, kept apart so the JSON still parses)
  printf '#!/usr/bin/env bash\nexit 3\n' > "$SANDBOX/bin/notes"
  bats_require_minimum_version 1.5.0
  run --separate-stderr "$SUBJECT" landed --json
  assert_success
  [ -n "$stderr" ]
  assert_equal "$(jq -c '[.reds_read, (.by_target[] | select(.target == "red") | .reds_fixed)]' <<<"$output")" '[false,null]'
  run "$SUBJECT" landed --days 0
  assert_failure 2
  # an unreadable queue is no landed work, never 0 items
  BENCH_DONE_ITEMS_CMD=false run "$SUBJECT" landed
  assert_failure 1
  rm "$BENCH_INGEST"
  run "$SUBJECT" landed
  assert_failure 1
}

@test "sources: points, dollars and landed PRs per source; an item lands by account, account:, session or harness source, and the rest are counted unattributed by why" {
  sources_fixture
  {
    echo '{"slug":"a","account":"main","status":"ok","pr":"o/r#1","outcome":"landed"}'
    echo '{"slug":"b","account":".claude-bnb","status":"ok","pr":"o/r#2","outcome":"landed"}'
    echo '{"slug":"c","status":"ok","pr":"o/r#3","sessions":"s1","outcome":"landed"}'
    echo '{"slug":"d","agent":"lazer-reserve","status":"ok","pr":"o/r#4","outcome":"landed"}'
    echo '{"slug":"e","agent":"codex","status":"failed","outcome":"failed"}'
    echo '{"slug":"f","status":"ok","pr":"o/r#5","outcome":"landed"}'
    echo '{"slug":"g","agent":"claude-cloud","status":"ok","pr":"o/r#6","outcome":"landed"}'
    echo '{"slug":"h","agent":"claude-cloud","account":"main","status":"ok","pr":"o/r#7","outcome":"landed"}'
    echo '{"slug":"i","status":"ok","pr":"o/r#8","sessions":"live-1","outcome":"landed"}'
    echo '{"slug":"j","status":"ok","pr":"o/r#9","sessions":"s6","outcome":"landed"}'
    echo '{"slug":"k","account":"claude-old","status":"ok","pr":"o/r#10","outcome":"landed"}'
  } > "$ITEMS"
  run "$SUBJECT" sources --json
  assert_success
  assert_equal "$(jq -c '[.read.points, .read.usd, .unattributed, .unattributed_why, has("sessions")]' <<<"$output")" \
    '[true,true,5,{"no_account":1,"no_outcome":1,"no_session":2,"unknown_account":1},false]'
  # alt has no login email, so its dollars are unknown, not $0; the lazer pool counts its key reserve's PR;
  # codex's are its priced sessions' cost_usd (the unpriced one adds nothing, never $0); claude-cloud has no
  # source, so h lands on its account
  assert_equal "$(jq -c '[.sources[] | [.name, .points, .usd, .usd_src, .landed, .usd_per_point, .prs_per_point, .points_per_pr]]' <<<"$output")" \
    '[["main",10,50,"list",2,5,0.2,5],["bnb",4,30,"list",2,7.5,0.5,2],["codex",null,3.5,"list",0,null,null,null],["alt",null,null,"list",0,null,null,null],["lazer",2,20,"gateway",1,10,0.5,2],["reserve",5,10,"gateway",1,2,0.2,5]]'
  run "$SUBJECT" sources
  assert_success
  assert_line '| bnb | claude | 20% | - | 4 | $30 list | 2 | $7.5 | 0.5 | 2 | - |'
  assert_line '| codex | codex | 5% | - | - | $3.5 list | 0 | - | - | - | - |'
  assert_line '| reserve | litellm-key | 50% | - | 5 | $10 gateway | 1 | $2 | 0.2 | 5 | lazer |'
  assert_line "- landed on no source: 5 (1 whose sessions' outcome rows name no account, 1 whose sessions have no outcome row yet (a hand session's lands when it ends), 2 name no session, 1 whose account is no source's)"
  run "$SUBJECT" sources --bogus
  assert_failure 2
}

@test "sources: an account: name_of left as a full config dir (a host with no accounts file) or \`default\` lands on that dir's source" {
  sources_fixture
  {
    echo '{"slug":"a","account":"default","status":"ok","pr":"o/r#1","outcome":"landed"}'
    echo '{"slug":"b","account":"/h/.claude-bnb/","status":"ok","pr":"o/r#2","outcome":"landed"}'
  } > "$ITEMS"
  run "$SUBJECT" sources --json
  assert_success
  assert_equal "$(jq -c '[.unattributed, [.sources[] | select(.name == "main" or .name == "bnb") | .landed]]' <<<"$output")" '[0,[1,1]]'
}

@test "sources: a points series younger than the window reads points_days and points_short, and the table marks its points and ratios; a full series is unmarked" {
  sources_fixture
  echo '{"slug":"a","account":"main","status":"ok","pr":"o/r#1","outcome":"landed"}' > "$ITEMS"
  run "$SUBJECT" sources --json
  assert_success
  assert_equal "$(jq -c '[.read.points_start, (.sources[] | select(.name == "main" or .name == "alt") | [.name, .points_days, .points_short])]' <<<"$output")" \
    '[true,["main",7,false],["alt",null,false]]'
  run "$SUBJECT" sources
  assert_line '| main | claude | 40% | - | 10 | $50 list | 1 | $5 | 0.1 | 10 | - |'
  SRC_FIRST_MAIN=$((T0 - 224640)) run "$SUBJECT" sources --json
  assert_equal "$(jq -c '.sources[] | select(.name == "main" or .name == "bnb") | [.name, .points, .points_days, .points_short]' <<<"$output")" \
    '["main",10,2.6,true]
["bnb",4,7,false]'
  SRC_FIRST_MAIN=$((T0 - 224640)) run "$SUBJECT" sources
  assert_line '| main | claude | 40% | - | 10 (2.6d of 7) | $50 list | 1 | $5 (2.6d of 7) | 0.1 (2.6d of 7) | 10 (2.6d of 7) | - |'
  assert_line '| bnb | claude | 20% | - | 4 | $30 list | 0 | $7.5 | 0 | - | - |'
  # the same series covers a 2-day window whole
  BENCH_QUEUE_DAYS=2 SRC_FIRST_MAIN=$((T0 - 224640)) run "$SUBJECT" sources --json
  assert_equal "$(jq -c '.sources[] | select(.name == "main") | [.points_days, .points_short]' <<<"$output")" '[2,false]'
  # a gateway key's dollars are its points of its budget, so a short series marks them too
  SRC_FIRST_RESERVE=$((T0 - 224640)) run "$SUBJECT" sources
  assert_line '| reserve | litellm-key | 50% | - | 5 (2.6d of 7) | $10 gateway (2.6d of 7) | 0 | $2 (2.6d of 7) | 0 (2.6d of 7) | - | lazer |'
}

@test "sources: a first-sample read that fails leaves points_days null and nothing marked, and the rest of the table reads" {
  sources_fixture
  stub_vm 'case "$*" in
  *tfirst_over_time*) exit 7 ;;
  *week_used_percent*) echo "{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{\"account\":\"main\"},\"value\":[1,\"10\"]}]}}" ;;
  *) exit 7 ;;
esac'
  run "$SUBJECT" sources --json
  assert_success
  assert_equal "$(jq -c '[.read.points, .read.points_start, (.sources[] | select(.name == "main") | [.points, .points_days, .points_short])]' <<<"$output")" \
    '[true,false,[10,null,false]]'
  run "$SUBJECT" sources
  assert_line '- points window: ? (first-sample read failed, so a short series is not marked)'
}

@test "scorecard: the KPI table marks points_per_pr when a Claude source's points cover fewer days than the window, and leaves it bare when they cover it" {
  kpi_setup; sources_fixture
  {
    echo '{"slug":"a","account":"main","status":"ok","pr":"o/r#1","outcome":"landed"}'
    echo '{"slug":"b","account":".claude-bnb","status":"ok","pr":"o/r#2","outcome":"landed"}'
  } > "$ITEMS"
  run "$SUBJECT" kpi --json
  assert_equal "$(jq -c '.points_per_pr | [.["7d"], .short_days]' <<<"$output")" '[7,null]'
  SRC_FIRST_MAIN=$((T0 - 224640)) run "$SUBJECT" kpi --json
  assert_equal "$(jq -c '.points_per_pr | [.["7d"], .short_days]' <<<"$output")" '[7,2.6]'
  SRC_FIRST_MAIN=$((T0 - 224640)) run "$SUBJECT" kpi
  assert_line '| points_per_pr (now) | 7 (2.6d of 7) | - | - | - |'
  run "$SUBJECT" kpi
  assert_line '| points_per_pr (now) | 7 | - | - | - |'
  BENCH_QUEUE_DAYS=2 SRC_FIRST_MAIN=$((T0 - 224640)) run "$SUBJECT" kpi
  assert_line --regexp '^\| points_per_pr \(now\) \| [0-9.]+ \| - \| - \| - \|$'
}

@test "sources: a source a provider refusal holds shows its hold beside its used percent, json and table; an unreadable hold read leaves every source unheld" {
  sources_fixture
  : > "$ITEMS"
  printf '#!/usr/bin/env bash\necho '"'"'{"codex":"a run on codex ended on a provider refusal, so it takes no start until 2026-11-27 09:00"}'"'"'\n' > "$SANDBOX/bin/holds-stub"
  chmod +x "$SANDBOX/bin/holds-stub"
  BENCH_HOLDS_CMD=holds-stub run "$SUBJECT" sources --json
  assert_success
  assert_equal "$(jq -c '[.read.holds]' <<<"$output")" '[true]'
  assert_equal "$(jq -c '[.sources[] | select(.hold != null) | .name]' <<<"$output")" '["codex"]'
  BENCH_HOLDS_CMD=holds-stub run "$SUBJECT" sources
  assert_line '| codex | codex | 5% | a run on codex ended on a provider refusal, so it takes no start until 2026-11-27 09:00 | - | $3.5 list | 0 | - | - | - | - |'
  BENCH_HOLDS_CMD=false run "$SUBJECT" sources --json
  assert_success
  assert_equal "$(jq -c '[.sources[].hold] | unique' <<<"$output")" '[null]'
  assert_equal "$(jq -c '[.read.holds]' <<<"$output")" '[false]'
  BENCH_HOLDS_CMD=false run "$SUBJECT" sources
  assert_line '- holds: ? (fleet-dispatch provider-holds unreadable, so a held source reads as free)'
}

@test "sources: an agy source lands its harness's PRs and prices only its priced sessions, unknown until one is (never \$0)" {
  sources_fixture
  sed -i 's/^ {"name":"reserve"/ {"name":"agy","kind":"agy","dir":"gemini","email":"","week_used":7,"usd_max":null,"parent":null},\n&/' "$SANDBOX/bin/status-stub"
  echo '{"harnesses":{"agy":{"source":"agy"}}}' > "$BENCH_HARNESSES"
  # an agy row leaves cost_usd null today: agy reports no cost and harnesses.json has no agy prices
  out_row game '{session_id: "a1", harness: "agy", updated_epoch: ($t - 3600), tokens_total: 40, cost_usd: null}'
  echo '{"slug":"m","agent":"agy","status":"ok","pr":"o/r#11","outcome":"landed"}' > "$ITEMS"
  run "$SUBJECT" sources --json
  assert_success
  assert_equal "$(jq -c '.sources[] | select(.name == "agy") | [.kind, .used, .usd, .usd_src, .landed]' <<<"$output")" '["agy",7,null,"list",1]'
  run "$SUBJECT" sources
  assert_line '| agy | agy | 7% | - | - | - | 1 | - | - | - | - |'
  # a priced agy session is summed like a Codex one
  out_row game '{session_id: "a2", harness: "agy", updated_epoch: ($t - 3600), tokens_total: 40, cost_usd: 1.25}'
  run "$SUBJECT" sources --json
  assert_equal "$(jq -c '.sources[] | select(.name == "agy") | .usd' <<<"$output")" '1.25'
}

@test "sources: a dead VictoriaMetrics says its points are unread and keeps the rows; an unreadable claude-acct status is exit 1" {
  sources_fixture
  : > "$ITEMS"
  stub_vm 'exit 7'
  run "$SUBJECT" sources
  assert_success
  assert_line '- points: ? (VictoriaMetrics unreadable)'
  assert_line --partial '| main | claude | 40% | - |'
  # a host with no CC_VM_URL set reads the same and asks no endpoint
  stub_vm 'exit 0'
  : > "$SANDBOX/vm.log"
  CC_VM_URL= run "$SUBJECT" sources
  assert_line '- points: ? (VictoriaMetrics unreadable)'
  assert_equal "$(wc -l < "$SANDBOX/vm.log")" 0
  BENCH_SOURCES_CMD=false run "$SUBJECT" sources
  assert_failure 1
}

@test "models: pr-ci joins on the item's PR ref for CI reds and first pass, and points per PR are its sessions' token share of their source's points" {
  sources_fixture
  {
    echo '{"slug":"a","model":"opus","status":"ok","pr":"o/r#1","prs":"o/r#1","sessions":"s2","outcome":"landed"}'
    echo '{"slug":"b","model":"opus","status":"ok","pr":"https://github.com/O/R/pull/2","sessions":"s1","outcome":"landed"}'
    echo '{"slug":"c","model":"opus","status":"ok","pr":"9","sessions":"s3","outcome":"landed"}'
  } > "$ITEMS"
  mkdir -p "$FLEET_BENCH_DIR"
  # a names o/r#1 twice and it counts once; o/r#1 ran no gate and had 2 red CI runs, so it is not in first pass; o/r#2's gate was green
  # despite a red CI run; c's bare ref "9" joins nothing (o/r#9's 5 reds stay out); a Forgejo row carries its host, and an item never does
  ci_row '{repo: "git.example.test/o/r", number: 1, ci_red: 2}'
  ci_row '{repo: "o/r", number: 2, ci_red: 1, gate_runs: 2, gate_red: 0}'
  ci_row '{repo: "o/r", number: 9, ci_red: 5}'
  run "$SUBJECT" models --json
  assert_success
  # points: s2 is 300 of main's 400 tokens (7.5 of 10), s3 100 (2.5), s1 all of bnb's 4; 14 over 3 PRs
  assert_equal "$(jq -c '.models[] | [.model, .landed, .ci_prs, .ci_red_per_pr, .first_pass_share, .points, .points_per_pr]' <<<"$output")" \
    '["opus",3,2,1.5,1,14,4.67]'
  run "$SUBJECT" models
  # these sessions have no cost_usd: an unpriced PR reads -, never $0 at a list price
  assert_line '| opus | claude | 3 | 0 | 0 | 3 | 0 | 0 | 1 (0.44-1, n 3) | 0 | 0 | - | - | $0 | - | - | 1.5 (n 2) | 1 (0.21-1, n 1) | 14 | 4.67 |'
}

@test "models: a PR recorded under both slugs of a moved repo counts once in ci_red_per_pr, under the slug it moved to" {
  sources_fixture
  # BlackNBrownStudios/.dotfiles#4974 was claimed by s2 under its new slug and by s3 under the old one, and
  # the review wrote a row under each (ar-9451); repo_moved's kept answer says the old slug moved
  {
    echo '{"slug":"a","model":"opus","status":"ok","pr":"BlackNBrownStudios/.dotfiles#4974","sessions":"s2","outcome":"landed"}'
    echo '{"slug":"b","model":"opus","status":"ok","pr":"https://github.com/Kblack0610/.dotfiles/pull/4974","sessions":"s3","outcome":"landed"}'
  } > "$ITEMS"
  mkdir -p "$FLEET_BENCH_DIR" "$XDG_CACHE_HOME/repo-moved"
  ss_answer repos.out '[{"forge":"github","repo":"BlackNBrownStudios/.dotfiles","base":"main","host":null,"clone":null}]'
  ci_row '{repo: "BlackNBrownStudios/.dotfiles", number: 4974, session_id: "a88806e8", ci_red: 4, gate_runs: 8, gate_red: 4}'
  ci_row '{repo: "Kblack0610/.dotfiles", number: 4974, session_id: "1856efd4", ci_red: 4, gate_runs: 8, gate_red: 4}'
  # negative control: with no move known the two slugs are two PRs
  run "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '.models[] | [.model, .landed, .ci_prs, .ci_red_per_pr]' <<<"$output")" '["opus",2,2,4]'
  echo BlackNBrownStudios/.dotfiles > "$XDG_CACHE_HOME/repo-moved/kblack0610_.dotfiles"
  run "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '.models[] | [.model, .landed, .ci_prs, .ci_red_per_pr]' <<<"$output")" '["opus",2,1,4]'
  # the rows keep the slug each was written with; only the join reads them as one PR
  assert_equal "$(jq -r .repo "$FLEET_BENCH_DIR/pr-ci.jsonl" | sort | paste -sd' ')" 'BlackNBrownStudios/.dotfiles Kblack0610/.dotfiles'
}

@test "models: an item citing a moved repo's old slug joins the one row left under the new slug, by its outcome's slug" {
  sources_fixture
  # the review kept one row for BlackNBrownStudios/.dotfiles#4974, under its new slug; the item and its session's
  # outcome cite the old one, and pr-ci no longer does (ar-9451)
  echo '{"slug":"b","model":"opus","status":"ok","pr":"https://github.com/Kblack0610/.dotfiles/pull/4974","sessions":"s3","outcome":"landed"}' > "$ITEMS"
  mkdir -p "$FLEET_BENCH_DIR" "$XDG_CACHE_HOME/repo-moved"
  echo BlackNBrownStudios/.dotfiles > "$XDG_CACHE_HOME/repo-moved/kblack0610_.dotfiles"
  ss_answer repos.out '[{"forge":"github","repo":"BlackNBrownStudios/.dotfiles","base":"main","host":null,"clone":null}]'
  ci_row '{repo: "BlackNBrownStudios/.dotfiles", number: 4974, session_id: "a88806e8", ci_red: 4, gate_runs: 8, gate_red: 4}'
  # negative control: no record names the old slug but the item, so no move is looked up and the item joins nothing
  run "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '.models[] | [.model, .landed, .ci_prs]' <<<"$output")" '["opus",1,0]'
  out_row game '{session_id: "s3", account: "claude", updated_epoch: ($t - 60), tokens_total: 100, prs: [{repo: "Kblack0610/.dotfiles", number: 4974, state: "MERGED"}]}'
  run "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '.models[] | [.model, .landed, .ci_prs, .ci_red_per_pr]' <<<"$output")" '["opus",1,1,4]'
}

@test "models: each item counts by its stamped outcome: no-pr and failed are in Rate, unrated and returned are not" {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  : > "$BENCH_LANE_LOG"
  {
    echo '{"slug":"a","model":"sol","agent":"codex","type":"fix","status":"ok","pr":"o/r#1","outcome":"landed"}'
    echo '{"slug":"b","model":"sol","agent":"codex","type":"feat","status":"failed","outcome":"failed"}'
    echo '{"slug":"c1","model":"sol","agent":"codex","type":"check","status":"ok","outcome":"unrated"}'
    echo '{"slug":"c2","model":"sol","agent":"codex","type":"check","status":"failed","outcome":"failed"}'
    echo '{"slug":"c3","model":"sol","agent":"codex","type":"research","status":"ok","outcome":"unrated"}'
    echo '{"slug":"c4","model":"sol","agent":"codex","type":"check","status":"ok","pr":"o/r#2","outcome":"landed"}'
    echo '{"slug":"l1","model":"sol","agent":"codex","type":"legal","status":"ok","outcome":"unrated"}'
    echo '{"slug":"n1","model":"sol","agent":"codex","type":"fix","status":"ok","outcome":"no-pr"}'
    echo '{"slug":"r1","model":"sol","agent":"codex","type":"fix","status":"cancelled","end_reason":"returned","outcome":"cancelled"}'
    echo '{"slug":"r2","model":"sol","agent":"codex","type":"fix","status":"cancelled","outcome":"cancelled"}'
    echo '{"slug":"r3","model":"kimi","agent":"opencode-go","type":"fix","status":"cancelled","end_reason":"returned","outcome":"cancelled"}'
  } > "$ITEMS"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  # done 8 (a, b, c1-c4, l1, n1); Rate is landed over landed + no-pr + failed (a, c4 / a, c4, n1, b, c2); c1, c3 and l1 are unrated;
  # r1 is returned, r2 a plain cancel; r3 is returned on a pairing with no done item, which still gets a row
  assert_equal "$(jq -c '.models[] | [.model, .done, .returned, .landed, .no_pr, .unrated, .landed_n, .landed_rate, .failed]' <<<"$output")" \
    '["kimi",0,1,0,0,0,0,null,0]
["sol",8,1,2,1,3,5,0.4,2]'
  run env BENCH_NOW=$T0 "$SUBJECT" models
  assert_line '| sol | codex | 8 | 0 | 1 | 2 | 1 | 3 | 0.4 (0.12-0.77, n 5) | 2 | 0 | - | - | - | - | - | - | - | - | - |'
  assert_line '| kimi | opencode | 0 | 0 | 1 | 0 | 0 | 0 | - | 0 | 0 | - | - | - | - | - | - | - | - | - |'
  # the type, the kind and the PR are not read: the stamp alone decides
  echo '{"slug":"x","model":"sol","agent":"codex","type":"fix","status":"ok","pr":"o/r#3","outcome":"unrated"}' >> "$ITEMS"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_equal "$(jq -c '.models[] | select(.model == "sol") | [.done, .landed, .unrated]' <<<"$output")" '[9,2,4]'
}

@test "models: one model on two run types is two rows, gateway cost beats the sessions' sum per item, a row with both reads mixed, an unpriced PR does not cheapen Per PR, a chained session counts once" {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  {
    echo '{"session_id":"s1","cost_usd":9}'
    echo '{"session_id":"s2","cost_usd":40}'
    echo '{"session_id":"s3","cost_usd":2}'
    echo '{"session_id":"s4","cost_usd":7}'
  } > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  {
    echo '{"slug":"a","model":"sonnet","status":"ok","pr":"o/r#1","sessions":"s1","outcome":"landed"}'
    echo '{"slug":"unpriced","model":"sonnet","status":"ok","pr":"o/r#9","outcome":"landed"}'
    echo '{"slug":"chained","model":"sonnet","status":"ok","pr":"o/r#8","sessions":"s1","outcome":"landed"}'
    echo '{"slug":"b","model":"sonnet","agent":"codex","status":"ok","pr":"o/r#2","sessions":"s2","gateway_cost_usd":"4.5","outcome":"landed"}'
    echo '{"slug":"c","model":"sonnet","agent":"opencode","status":"ok","pr":"o/r#3","sessions":"s3","gateway_cost_usd":"1.25","outcome":"landed"}'
    echo '{"slug":"d","model":"sonnet","agent":"opencode","status":"failed","sessions":"s4","outcome":"failed"}'
  } > "$ITEMS"
  now_iso=$(date -u -d "@$T0" +%FT%T+00:00)
  {
    echo "{\"id\":\"r1\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"outcome\":\"redo\"}"
    echo "{\"id\":\"r2\",\"ts\":\"$now_iso\",\"lane\":\"eval\",\"harness\":\"opencode\",\"ran\":\"sonnet\",\"outcome\":\"redo\"}"
    echo "{\"id\":\"r3\",\"ts\":\"$now_iso\",\"lane\":\"eval\",\"harness\":\"opencode\",\"ran\":\"sonnet\",\"outcome\":\"ok\"}"
  } > "$BENCH_LANE_LOG"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.run_type, .done, .cost_usd, .cost_per_pr, .redo, .rated, .source]]' <<<"$output")" \
    '[["claude",3,9,4.5,1,1,"list"],["codex",1,4.5,4.5,0,0,"gateway"],["opencode",2,8.25,8.25,1,2,"mixed"]]'
  run env BENCH_NOW=$T0 "$SUBJECT" models
  assert_success
  assert_line '| sonnet | opencode | 2 | 0 | 0 | 1 | 0 | 0 | 0.5 (0.09-0.91, n 2) | 1 | 1 | - | - | $8.25 | $8.25 | mixed | - | - | - | - |'
  assert_line '| sonnet | codex | 1 | 0 | 0 | 1 | 0 | 0 | 1 (0.21-1, n 1) | 0 | 0 | - | - | $4.5 | $4.5 | gateway | - | - | - | - |'
}

@test "models: an item that ended for a cause outside the model (limit, provider, cut, refused) is left out of Rate and Failed; stopped and timeout stay in" {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  : > "$BENCH_LANE_LOG"
  {
    echo '{"slug":"a","model":"sol","agent":"codex","status":"ok","pr":"o/r#1","outcome":"landed"}'
    echo '{"slug":"q","model":"sol","agent":"codex","status":"failed","end_reason":"limit","outcome":"unrated"}'
    echo '{"slug":"p","model":"sol","agent":"codex","status":"failed","end_reason":"provider","outcome":"unrated"}'
    echo '{"slug":"s","model":"sol","agent":"codex","status":"failed","end_reason":"stopped","outcome":"failed"}'
    echo '{"slug":"t","model":"sol","agent":"codex","status":"failed","end_reason":"timeout","outcome":"failed"}'
  } > "$ITEMS"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '.models[] | [.done, .landed, .landed_rate, .failed, .unrated]' <<<"$output")" '[5,1,0.33,2,2]'
  run env BENCH_NOW=$T0 "$SUBJECT" models
  assert_line --partial 'is Unrated: in Done, not in Rate or Failed'
}

@test "models --by class: each pairing splits by the class on its sessions' outcome rows, an unstamped item is unclassed, and the default view is unchanged" {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  {
    echo '{"session_id":"s1","cost_usd":4,"class":{"size":"s","kind":"fix"}}'
    echo '{"session_id":"s2","cost_usd":6,"class":{"size":"s","kind":"fix"}}'
    echo '{"session_id":"s3","cost_usd":8,"class":{"size":null,"kind":"check"}}'
    echo '{"session_id":"s4","cost_usd":2}'
  } > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  {
    echo '{"slug":"a","model":"sonnet","status":"ok","pr":"o/r#1","sessions":"s1","outcome":"landed"}'
    echo '{"slug":"b","model":"sonnet","status":"failed","sessions":"s2","outcome":"failed"}'
    echo '{"slug":"c","model":"sonnet","agent":"codex","status":"ok","pr":"o/r#3","sessions":"s3","outcome":"landed"}'
    echo '{"slug":"d","model":"sonnet","status":"ok","pr":"o/r#4","sessions":"s4","outcome":"landed"}'
    echo '{"slug":"e","model":"sonnet","status":"ok","pr":"o/r#5","outcome":"landed"}'
  } > "$ITEMS"
  now_iso=$(date -u -d "@$T0" +%FT%T+00:00)
  echo "{\"id\":\"r1\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"outcome\":\"redo\"}" > "$BENCH_LANE_LOG"
  run env BENCH_NOW=$T0 "$SUBJECT" models --by class --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.class, .run_type, .done, .landed, .cost_usd, .redo]]' <<<"$output")" \
    '[["fix/s","claude",2,1,10,null],["unclassed","claude",2,2,2,null],["check/-","codex",1,1,8,null]]'
  assert_equal "$(jq -c '[.models[] | [.runs, .rated, .redo_rate]] | unique' <<<"$output")" '[[null,null,null]]'
  run env BENCH_NOW=$T0 "$SUBJECT" models --by class
  assert_success
  assert_line '| fix/s | sonnet | claude | 2 | 0 | 0 | 1 | 0 | 0 | 0.5 (0.09-0.91, n 2) | 1 | - | - | $10 | $10 | list | - | - | - | - |'
  # the default view has no class split and keeps model-lane's redo
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.run_type, .done, .redo, has("class")]]' <<<"$output")" '[["claude",4,1,false],["codex",1,0,false]]'
  run "$SUBJECT" models --by size
  assert_failure 2
}

@test "models: a run the union merge of ~/.agent doubled counts once, as its rated copy, whichever line comes last" {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  echo '{"slug":"a","model":"sonnet","status":"ok","pr":"o/r#1"}' > "$ITEMS"
  now_iso=$(date -u -d "@$T0" +%FT%T+00:00)
  {
    echo "{\"id\":\"r1\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"outcome\":\"redo\",\"rated\":\"$now_iso\"}"
    echo "{\"id\":\"r2\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\"}"
    echo "{\"id\":\"r1\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\"}"
    echo "{\"id\":\"r2\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"outcome\":\"ok\"}"
  } > "$BENCH_LANE_LOG"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '[.models[] | select(.run_type == "claude") | [.runs, .rated, .approved, .redo]]' <<<"$output")" '[[2,2,1,1]]'
}

@test "models --by class: a trial item of a non-claude pair takes the class its lane run logged when its sessions carry none (ar-5362)" {
  export BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl" BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  {
    echo '{"slug":"a","model":"sol","agent":"codex","status":"ok","pr":"o/r#1","outcome":"landed","lane_run":"r1"}'
    echo '{"slug":"b","model":"sol","agent":"codex","status":"ok","pr":"o/r#2","outcome":"landed"}'
  } > "$ITEMS"
  now_iso=$(date -u -d "@$T0" +%FT%T+00:00)
  echo "{\"id\":\"r1\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sol\",\"harness\":\"codex\",\"class\":\"fix/s\"}" > "$BENCH_LANE_LOG"
  run env BENCH_NOW=$T0 "$SUBJECT" models --by class --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.class, .run_type, .done]] | sort' <<<"$output")" '[["fix/s","codex",1],["unclassed","codex",1]]'
}

@test "kpi: unrecorded_model_share is the unrecorded row's share of the models window, an item no model ran is in no row, and --check trips over the bound (ar-10437)" {
  kpi_setup
  export BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl" BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  : > "$BENCH_LANE_LOG"
  printf '%s\n' unrecorded_model_share_max=0.02 >> "$KPI_THRESHOLDS"
  {
    echo '{"slug":"a","model":"sonnet","status":"ok","pr":"o/r#1","sessions":"s1","outcome":"landed"}'
    # a session with no outcome row and no model=: the model is lost
    echo '{"slug":"b","status":"ok","pr":"o/r#2","sessions":"s2","outcome":"landed"}'
    # no model= and no session: no model ran it, so it counts on neither side
    echo '{"slug":"c","status":"cancelled","end_reason":"returned","outcome":"cancelled"}'
  } > "$ITEMS"
  run "$SUBJECT" kpi --json
  assert_success
  assert_equal "$(jq -c '.unrecorded_model_share | [.["7d"], .n, .threshold]' <<<"$output")" '[0.5,2,0.02]'
  run "$SUBJECT" kpi --check '^unrecorded_model_share'
  assert_failure 1
  assert_line 'unrecorded_model_share 0.5 (max 0.02)'
  # negative control: b's add stamped its model, and the same check is quiet
  sed -i 's/"slug":"b",/"slug":"b","model":"opus",/' "$ITEMS"
  run "$SUBJECT" kpi --check '^unrecorded_model_share'
  assert_success
}

@test "models --by class,lane: an item takes the lane its lane_run logged under, even a run older than the window; none is unrouted; lane alone matches redo by lane, a run with no lane joining unrouted" {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  for s in s1 s2 s3 s4; do echo "{\"session_id\":\"$s\",\"cost_usd\":4,\"class\":{\"size\":\"s\",\"kind\":\"fix\"}}"; done > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  {
    echo '{"slug":"a","model":"glm","agent":"opencode-go","status":"ok","pr":"o/r#1","sessions":"s1","lane_run":"r1","outcome":"landed"}'
    echo '{"slug":"b","model":"glm","agent":"opencode-go","status":"failed","sessions":"s2","lane_run":"r2","outcome":"failed"}'
    echo '{"slug":"c","model":"sonnet","status":"ok","pr":"o/r#3","sessions":"s3","lane":"agent","outcome":"landed"}'
    echo '{"slug":"d","model":"glm","agent":"opencode-go","status":"ok","pr":"o/r#4","sessions":"s4","lane_run":"r0","outcome":"landed"}'
  } > "$ITEMS"
  now_iso=$(date -u -d "@$T0" +%FT%T+00:00) old_iso=$(date -u -d "@$((T0 - 30 * 86400))" +%FT%T+00:00)
  {
    echo "{\"id\":\"r0\",\"ts\":\"$old_iso\",\"lane\":\"opus\",\"ran\":\"glm\",\"harness\":\"opencode-go\",\"outcome\":\"ok\"}"
    echo "{\"id\":\"r1\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"glm\",\"harness\":\"opencode-go\",\"outcome\":\"redo\"}"
    echo "{\"id\":\"r2\",\"ts\":\"$now_iso\",\"lane\":\"opus\",\"ran\":\"glm\",\"harness\":\"opencode-go\",\"outcome\":\"failed\"}"
    # a run with no lane and a full model id is the unrouted claude sonnet pairing, not a row of its own
    echo "{\"id\":\"r3\",\"ts\":\"$now_iso\",\"ran\":\"claude-sonnet-5-5\",\"outcome\":\"redo\"}"
  } > "$BENCH_LANE_LOG"
  run env BENCH_NOW=$T0 "$SUBJECT" models --by class,lane --json
  assert_success
  # c's own lane=agent is the board lane, not model-lane's: with no lane_run it is unrouted
  assert_equal "$(jq -c '[.models[] | [.class, .lane, .run_type, .done, .landed]]' <<<"$output")" \
    '[["fix/s","opus","opencode",2,1],["fix/s","sonnet","opencode",1,1],["fix/s","unrouted","claude",1,1]]'
  by_cl=$output
  run env BENCH_NOW=$T0 "$SUBJECT" models --by lane,class --json
  assert_equal "$output" "$by_cl"
  run env BENCH_NOW=$T0 "$SUBJECT" models --by class,lane
  assert_success
  assert_line '| Class | Lane | Model | Run type | Done | Canary | Returned | Landed | No PR | Unrated | Rate | Failed | First attempt | Escaped per landed | Cost | Per PR | Source | CI red | First pass | Points | Points per PR |'
  assert_line '| fix/s | sonnet | glm | opencode | 1 | 0 | 0 | 1 | 0 | 0 | 1 (0.21-1, n 1) | 0 | - | - | $4 | $4 | list | - | - | - | - |'
  # lane alone keeps redo, counted on the runs of that lane in the window
  run env BENCH_NOW=$T0 "$SUBJECT" models --by lane --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.lane, .run_type, .done, .rated, .redo, has("class")]]' <<<"$output")" \
    '[["opus","opencode",2,1,0,false],["sonnet","opencode",1,1,1,false],["unrouted","claude",1,1,1,false]]'
  run env BENCH_NOW=$T0 "$SUBJECT" models --by lane
  assert_line '| Lane | Model | Run type | Done | Canary | Returned | Landed | No PR | Unrated | Rate | Failed | Redo | First attempt | Escaped per landed | Cost | Per PR | Source | CI red | First pass | Points | Points per PR |'
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_equal "$(jq -c '[.models[] | has("lane")] | unique' <<<"$output")" '[false]'
  run "$SUBJECT" models --by class,size
  assert_failure 2
}

@test "models --by role: an item takes the system on its sessions' outcome rows, else the role its lane run logged, else _unscoped; redo counts the runs that carry the role; any dims in any order (ar-7642)" {
  # NEGATIVE CONTROL: an item whose sessions and run name no role reads _unscoped, never a role guessed from its type.
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  {
    echo '{"session_id":"s1","cost_usd":4,"system":"ci","class":{"size":"s","kind":"fix"}}'
    echo '{"session_id":"s2","cost_usd":6,"system":"ci"}'
    echo '{"session_id":"s3","cost_usd":8,"system":null}'
    echo '{"session_id":"s4","cost_usd":2}'
  } > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  {
    echo '{"slug":"a","model":"sonnet","status":"ok","pr":"o/r#1","sessions":"s1","outcome":"landed"}'
    echo '{"slug":"b","model":"sonnet","status":"failed","sessions":"s2","outcome":"failed"}'
    echo '{"slug":"c","model":"sonnet","status":"ok","pr":"o/r#3","sessions":"s3","lane_run":"r1","outcome":"landed"}'
    echo '{"slug":"d","model":"sonnet","status":"ok","pr":"o/r#4","sessions":"s4","outcome":"landed"}'
    echo '{"slug":"e","model":"sonnet","status":"ok","pr":"o/r#5","outcome":"landed"}'
  } > "$ITEMS"
  now_iso=$(date -u -d "@$T0" +%FT%T+00:00)
  {
    echo "{\"id\":\"r1\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"role\":\"deploy\",\"outcome\":\"ok\"}"
    echo "{\"id\":\"r2\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"role\":\"ci\",\"outcome\":\"redo\"}"
    echo "{\"id\":\"r3\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"outcome\":\"redo\"}"
    echo "{\"id\":\"r4\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"item\":\"a\",\"role\":\"deploy\",\"outcome\":\"redo\"}"
  } > "$BENCH_LANE_LOG"
  # r4 logs role deploy for item a, whose board row says ci: the item's role wins, so the redo is not split off
  run env BENCH_NOW=$T0 "$SUBJECT" models --by role --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.role, .done, .landed, .cost_usd, .rated, .redo]] | sort' <<<"$output")" \
    '[["_unscoped",2,2,2,1,1],["ci",2,1,10,2,2],["deploy",1,1,8,1,0]]'
  run env BENCH_NOW=$T0 "$SUBJECT" models --by role
  assert_success
  assert_line --partial '| Role | Model | Run type | Runs | Done |'
  assert_line --partial '| ci | sonnet | claude | 2 | 2 |'
  # role with class: redo is left out as for class alone; with lane the pairings split by lane too
  run env BENCH_NOW=$T0 "$SUBJECT" models --by lane,role,class --json
  assert_success
  assert_equal "$(jq -c '[.models[] | has("role") and has("class") and has("lane")] | unique' <<<"$output")" '[true]'
  # the default view has no role split
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_equal "$(jq -c '[.models[] | has("role")] | unique' <<<"$output")" '[false]'
  run "$SUBJECT" models --by role,role
  assert_failure 2
  run "$SUBJECT" models --by role,size
  assert_failure 2
  run "$SUBJECT" models --by class,,role
  assert_failure 2
}

@test "models --by role: an item finished before the window still names its role to a run in it, though models cuts such an item when no role is asked (ar-9434)" {
  # NEGATIVE CONTROL: cut like the default view, the old item would be gone and its run would read the role it logged, ci.
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  echo '{"session_id":"s1","cost_usd":4,"system":"deploy"}' > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  echo "{\"slug\":\"old\",\"model\":\"sonnet\",\"status\":\"failed\",\"sessions\":\"s1\",\"outcome\":\"failed\",\"finished\":\"$(date -u -d "@$((T0 - 20 * 86400))" +%FT%TZ)\"}" > "$ITEMS"
  echo "{\"id\":\"r1\",\"ts\":\"$(date -u -d "@$T0" +%FT%T+00:00)\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"item\":\"old\",\"role\":\"ci\",\"outcome\":\"redo\"}" > "$BENCH_LANE_LOG"
  run env BENCH_NOW=$T0 "$SUBJECT" models --by role --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.role, .done, .rated, .redo]]' <<<"$output")" '[["deploy",0,1,1]]'
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.model, .done, .failed, .redo]]' <<<"$output")" '[["sonnet",0,0,1]]'
}

@test "models --by role: a session's subagent runs are rows under their agent type, with no item and nothing logged by hand (ar-11085)" {
  # NEGATIVE CONTROL: a run from before the window, and the default view, count none.
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" BENCH_DONE_ITEMS_CMD=true
  : > "$BENCH_LANE_LOG"
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  sub() { printf '{"type":"%s","model":"%s","at":"%s"}' "$1" "$2" "$(date -u -d "@$3" +%FT%T.123Z)"; }
  {
    echo "{\"session_id\":\"s1\",\"cost_usd\":4,\"subagent_runs\":[$(sub Explore claude-sonnet-5-5 "$T0"),$(sub general-purpose claude-opus-4-1 "$T0")]}"
    echo "{\"session_id\":\"s2\",\"subagent_runs\":[$(sub Explore claude-sonnet-5-5 "$T0")]}"
    echo "{\"session_id\":\"s3\",\"subagent_runs\":[$(sub Plan claude-opus-4-1 "$((T0 - 20 * 86400))")]}"
  } > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  run env BENCH_NOW=$T0 "$SUBJECT" models --by role --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.role, .model, .runs, .cost_usd]] | sort' <<<"$output")" \
    '[["Explore","sonnet",2,null],["general-purpose","opus",1,null]]'
  run env BENCH_NOW=$T0 "$SUBJECT" models --by role
  assert_success
  assert_line --partial '| Explore | sonnet | claude | 2 | 0 |'
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c .models <<<"$output")" '[]'
}

@test "models --by role: each runner's calls are a row under its conf name, from the ledger, its rotations and other machines' outcome rows (ar-11084)" {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" BENCH_CALLS="$SANDBOX/calls.jsonl"
  export BENCH_DONE_ITEMS_CMD=true
  : > "$BENCH_LANE_LOG"
  at=$(date -u -d "@$T0" +%FT%T+00:00) up=$(date -u -d "@$T0" +%FT%TZ)
  call() { echo "{\"agent\":\"$1\",\"harness\":\"claude\",\"at\":\"$at\",\"session_id\":\"$2\",\"cost_usd\":$3,\"gen_ai.response.model\":\"claude-sonnet-5-5\"}"; }
  { call dispatch-judge c1 0.25; echo 'torn {'; } > "$BENCH_CALLS"
  call dispatch-judge c2 0.5 | gzip > "$BENCH_CALLS.1.gz"
  mkdir -p "$BENCH_OUTCOMES_DIR/_runner"
  # c1 is in the ledger, so its row is not counted again; far is a call made on another machine
  {
    echo "{\"session_id\":\"c1\",\"agent\":\"dispatch-judge\",\"updated\":\"$up\",\"cost_usd\":0.25}"
    echo "{\"session_id\":\"far\",\"agent\":\"inbox-plan\",\"harness\":\"claude\",\"updated\":\"$up\",\"cost_usd\":2,\"models\":[\"claude-opus-4-1\"]}"
  } > "$BENCH_OUTCOMES_DIR/_runner/2026-10.jsonl"
  run env BENCH_NOW=$T0 "$SUBJECT" models --by role --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.role, .model, .runs, .cost_usd, .work_usd]] | sort' <<<"$output")" \
    '[["dispatch-judge","sonnet",2,0.75,null],["inbox-plan","opus",1,2,null]]'
  run env BENCH_NOW=$T0 "$SUBJECT" models --by role
  assert_success
  assert_line --partial '| Role | Model | Run type | Runs | Done |'
  assert_line --partial '| dispatch-judge | sonnet | claude | 2 | 0 |'
  # the default view counts no runner call
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_equal "$(jq -c '.models' <<<"$output")" '[]'
}

@test "models: an item with no model= takes the model its sessions spent most on, then the one their rows name; no row is unrecorded" {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  : > "$BENCH_LANE_LOG"
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  {
    echo '{"session_id":"s1","cost_usd":3,"cost_by_model":{"claude-haiku-5-5":0.1,"claude-sonnet-5-5":2.9}}'
    echo '{"session_id":"s2","cost_usd":1,"cost_by_model":{"claude-opus-5-5":1}}'
    echo '{"session_id":"s3","cost_usd":null,"models":["claude-opus-5-5"]}'
    echo '{"session_id":"s4","cost_usd":0,"cost_by_model":{"<synthetic>":0,"claude-haiku-5-5":0},"models":["<synthetic>","claude-sonnet-5-5"]}'
  } > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  {
    echo '{"slug":"a","status":"ok","pr":"o/r#1","sessions":"s1 s2","outcome":"landed"}'
    echo '{"slug":"b","status":"ok","pr":"o/r#2","sessions":"s3","outcome":"landed"}'
    echo '{"slug":"c","status":"ok","pr":"o/r#3","sessions":"gone","outcome":"landed"}'
    echo '{"slug":"d","status":"ok","pr":"o/r#4","outcome":"landed"}'
    echo '{"slug":"e","model":"haiku","status":"ok","pr":"o/r#5","sessions":"s2","outcome":"landed"}'
    echo '{"slug":"f","model":"claude-opus-5-5","status":"ok","pr":"o/r#6","outcome":"landed"}'
    echo '{"slug":"g","status":"ok","pr":"o/r#7","sessions":"s4","outcome":"landed"}'
  } > "$ITEMS"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  # a: sonnet $2.9 beats opus $1 over its two sessions; b: no cost, its row names opus;
  # c: no outcomes row, so unrecorded; d: no model= and no session, so no model ran it and it is in no row
  # (ar-10437, negative control); e: a stamped model= wins;
  # f: a stamped full id is the same opus row; g: zero costs and <synthetic> are skipped, so sonnet
  assert_equal "$(jq -c '[.models[] | select(.done > 0) | [.model, .done]]' <<<"$output")" '[["haiku",1],["opus",2],["sonnet",2],["unrecorded",1]]'
}

@test "models: a run model-lane voided is not rated, a line that does not parse voids nothing, and its item keeps the lane it logged under" {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  mkdir -p "$BENCH_OUTCOMES_DIR"
  echo '{"slug":"a","model":"sol","agent":"codex","status":"failed","end_reason":"limit","lane_run":"r2","outcome":"unrated"}' > "$ITEMS"
  now_iso=$(date -u -d "@$T0" +%FT%T+00:00)
  {
    echo "{\"id\":\"r1\",\"ts\":\"$now_iso\",\"lane\":\"opus\",\"harness\":\"codex\",\"ran\":\"sol\",\"outcome\":\"redo\"}"
    echo "{\"id\":\"r2\",\"ts\":\"$now_iso\",\"lane\":\"opus\",\"harness\":\"codex\",\"ran\":\"sol\",\"outcome\":\"failed\"}"
  } > "$BENCH_LANE_LOG"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.run_type, .runs, .rated, .redo]]' <<<"$output")" '[["codex",2,2,1]]'
  printf '%s\n' '{"id":"r1", "half-writ' '{"id":"r2","end_reason":"limit","ts":"2026-11-09T00:00:00+00:00"}' > "$SANDBOX/voids.jsonl"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.run_type, .runs, .rated, .redo, .failed, .unrated]]' <<<"$output")" '[["codex",1,1,1,0,1]]'
  run env BENCH_NOW=$T0 "$SUBJECT" models --by lane --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.lane, .done, .runs]]' <<<"$output")" '[["opus",1,1]]'
}

@test "models: landed rate, redo rate and cost per PR by the model an item started on" {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\n[ "$1" = --keys ] && shift 2; [ "$1" = --since ] && echo "$2" >> "%s.since" && cat "%s"\n' "$ITEMS" "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  {
    echo '{"session_id":"s1","cost_usd":3}'
    echo '{"session_id":"s2","cost_usd":1}'
    echo '{"session_id":"s3","cost_usd":2}'
    echo '{"session_id":"s4","cost_usd":5}'
  } > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  {
    echo '{"slug":"a","model":"opus","status":"ok","pr":"o/r#1","sessions":"s1","outcome":"landed"}'
    echo '{"slug":"b","model":"sonnet","status":"ok","pr":"o/r#2","sessions":"s2 s3","outcome":"landed"}'
    echo '{"slug":"c","model":"sonnet","status":"failed","sessions":"s4","outcome":"failed"}'
    echo '{"slug":"d","model":"sonnet","status":"cancelled","outcome":"cancelled"}'
    echo '{"slug":"e","status":"ok","pr":"o/r#3","sessions":"s9","outcome":"landed"}'
    # no model= and no session: no model ran it, so it is in no row, unrecorded included (ar-10437)
    echo '{"slug":"f","status":"ok","pr":"o/r#4","outcome":"landed"}'
  } > "$ITEMS"
  now_iso=$(date -u -d "@$T0" +%FT%T+00:00); old_iso=$(date -u -d "@$((T0 - 8 * 86400))" +%FT%T+00:00)
  {
    echo "{\"id\":\"r1\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"outcome\":\"ok\"}"
    echo "{\"id\":\"r2\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"outcome\":\"redo\"}"
    echo "{\"id\":\"r3\",\"ts\":\"$now_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"outcome\":null}"
    echo "{\"id\":\"r4\",\"ts\":\"$old_iso\",\"lane\":\"sonnet\",\"ran\":\"sonnet\",\"outcome\":\"redo\"}"
  } > "$BENCH_LANE_LOG"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  # one models read covers both windows, the 30 days escaped looks back over and the 7 the rest counts (other readers, run beside it, log their own)
  grep -qx "$(date -d "@$((T0 - 30 * 86400))" +%F)" "$ITEMS.since"
  row() { jq -c ".models[] | select(.model == \"$1\" and .run_type == \"${2:-claude}\") | $3" <<<"$output"; }
  assert_equal "$(row sonnet claude .)" '{"model":"sonnet","run_type":"claude","harnesses":["claude","claude-lazer","lazer-reserve"],"done":2,"canary":0,"returned":0,"landed":1,"no_pr":0,"landed_rate":0.5,"landed_n":2,"landed_ci":{"lo":0.09,"hi":0.91},"failed":1,"unrated":0,"fix_none":0,"fix_small":0,"runs":3,"approved":1,"rated":2,"redo":1,"redo_rate":0.5,"first_attempt_ok":1,"first_attempt_n":2,"first_attempt_rate":0.5,"first_attempt_ci":{"lo":0.09,"hi":0.91},"cost_usd":8,"work_usd":8,"priced":1,"cost_per_pr":8,"source":"list","ci_prs":0,"ci_red_per_pr":null,"first_pass_share":null,"first_pass_n":0,"first_pass_ci":null,"points":null,"points_per_pr":null,"escaped":0,"escaped_n":0,"escaped_rate":null,"escaped_ci":null,"reverts":0,"fixed":0}'
  assert_equal "$(row opus claude '[.landed_rate, .cost_per_pr, .redo_rate]')" '[1,3,null]'
  assert_equal "$(row unrecorded claude '[.done, .landed, .priced, .cost_per_pr, .source]')" '[1,1,0,null,"-"]'
  run env BENCH_NOW=$T0 "$SUBJECT" models
  assert_success
  assert_line '| sonnet | claude | 2 | 0 | 0 | 1 | 0 | 0 | 0.5 (0.09-0.91, n 2) | 1 | 1 | 0.5 (0.09-0.91, n 2) | - | $8 | $8 | list | - | - | - | - |'
  assert_line '| opus | claude | 1 | 0 | 0 | 1 | 0 | 0 | 1 (0.21-1, n 1) | 0 | 0 | - | - | $3 | $3 | list | - | - | - | - |'
  run "$SUBJECT" models --bogus
  assert_failure 2
}

@test "one landing verdict: agent-queue stamps each close's outcome, and every reader counts the same landed items from it (ar-5433)" {
  sources_fixture
  export AGENT_QUEUE_DIR="$SANDBOX/queue" AGENT_QUEUE_START=0 DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  export BENCH_ROADMAP_CMD=roadmap-stub
  printf '#!/usr/bin/env bash\necho "[]"\n' > "$SANDBOX/bin/roadmap-stub"; chmod +x "$SANDBOX/bin/roadmap-stub"
  local aq="$REPO_ROOT/.local/bin/agent-queue"
  mkdir -p "$AGENT_QUEUE_DIR/running"
  # close <slug> <type> <status> <pr or -> [<from>] [<end>]: a running item on account main, closed by agent-queue itself
  close() {
    {
      printf 'slug: %s\nproject: dotfiles\nmode: oneshot\npriority: high\nfrom: %s\nagent: claude\nmodel: sonnet\naccount: main\n' "$1" "${5:-human}"
      printf 'queued: 2026-11-03T10:00:00Z\nstarted: 2026-11-03T10:00:00Z\ntype: %s\n' "$2"
      [ "$4" = - ] || printf 'pr: %s\nmerged: 0123456789abcdef0123456789abcdef01234567\n' "$4"
      printf -- '---\n%s\n' "$1"
    } > "$AGENT_QUEUE_DIR/running/20261103-100000-$1.md"
    if [ "$3" = cancelled ]; then "$aq" drop "$1" >/dev/null; else "$aq" move "$1" done --status "$3" ${6:+--end "$6"} >/dev/null; fi
  }
  # shipped_today counts what finished since local midnight: a midnight between the closes and the
  # stats read split the fixture (2026-12-19T00:00Z: dotfiles#6393 read short of 2)
  pin_west_zone
  close fixed fix ok o/r#1               # landed
  close checked check ok o/r#2           # landed: a check that opened a PR
  close clean check ok -                 # unrated: a check's exit is a report
  close dry fix ok -                     # no-pr: a fix's exit is a PR
  close broke fix failed -               # failed
  close capped fix failed - human limit  # unrated: the limit says nothing of the model
  close canary fix ok o/r#3 canary       # unrated: a canary opens its PR by design, and models counts it apart
  close dropped fix cancelled -          # cancelled
  "$aq" list --json --state done > "$ITEMS"
  assert_equal "$(jq -sc 'map([.slug, .outcome]) | sort' "$ITEMS")" \
    '[["broke","failed"],["canary","unrated"],["capped","unrated"],["checked","landed"],["clean","unrated"],["dropped","cancelled"],["dry","no-pr"],["fixed","landed"]]'
  # every reader of the fixture: 2 landed, never the canary's PR nor the unmerged check
  run "$aq" stats --json --since 2000-01-01
  assert_success
  assert_equal "$(jq -c '.recent.shipped_today' <<<"$output")" 2
  run "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '[.models[] | select(.done > 0) | [.done, .canary, .landed, .no_pr, .failed, .unrated]]' <<<"$output")" '[[6,1,2,1,1,2]]'
  run "$SUBJECT" sources --json
  assert_success
  assert_equal "$(jq -c '.sources[] | select(.name == "main") | .landed' <<<"$output")" 2
  run "$SUBJECT" sizes --json
  assert_success
  assert_equal "$(jq -c '[.kinds[].landed] | add' <<<"$output")" 2
  # reopen drops the stamp, and the next close writes the new one
  "$aq" reopen broke >/dev/null
  assert_equal "$(grep -c '^outcome:' "$AGENT_QUEUE_DIR"/running/*-broke.md)" 0
  "$aq" set broke pr=o/r#4 merged=0123456789abcdef0123456789abcdef01234567 >/dev/null
  "$aq" move broke done --status ok >/dev/null
  run "$aq" stats --json --since 2000-01-01
  assert_equal "$(jq -c '.recent.shipped_today' <<<"$output")" 3
}

# models_fixture <items> <outcomes rows> <runs rows> -- the done-item, session-outcomes and model-lane files `models` reads
models_fixture() {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl" BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  printf '%s\n' "$2" > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  printf '%s\n' "$1" > "$ITEMS"
  printf '%s\n' "$3" > "$BENCH_LANE_LOG"
}

@test "models: a canary item is in its own column and in no Done, Landed, Rate or Failed count; a real item beside it is unchanged" {
  models_fixture '{"slug":"real","model":"sonnet","status":"ok","pr":"o/r#1","sessions":"s1","outcome":"landed"}
{"slug":"canary-a","model":"sonnet","from":"canary","status":"failed","sessions":"s2","outcome":"unrated"}
{"slug":"canary-b","model":"sonnet","from":"canary","tags":"eval","status":"ok","pr":"o/r#2","gateway_cost_usd":"2","outcome":"unrated"}' \
    '{"session_id":"s1","cost_usd":3}
{"session_id":"s2","cost_usd":1}' ''
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '.models[] | select(.model == "sonnet") | [.done, .canary, .landed, .landed_rate, .failed, .cost_usd, .cost_per_pr]' <<<"$output")" '[1,2,1,1,0,6,3]'
  run env BENCH_NOW=$T0 "$SUBJECT" models
  assert_success
  assert_line '| sonnet | claude | 1 | 2 | 0 | 1 | 0 | 0 | 1 (0.21-1, n 1) | 0 | 0 | - | - | $6 | $3 | mixed | - | - | - | - |'
}

@test "models: each run keys to exactly one run-type profile by its harness, the default with none, unprofiled for a harness no profile takes; a bad profile file fails loudly (ar-3982)" {
  export DISPATCH_RUN_TYPES="$SANDBOX/run-types.json"
  jq '.run_types = {
      alpha: (.run_types.claude + {harnesses: ["claude"]}),
      beta: (.run_types.codex + {harnesses: ["codex", "codex-mini"]})}' "$REPO_ROOT/.config/fleet-dispatch/run-types.json" > "$DISPATCH_RUN_TYPES"
  models_fixture '' '' "$(
    for r in 1:null 2:'"claude"' 3:'"codex"' 4:'"codex-mini"' 5:'"glm"'; do
      jq -nc --arg id "r${r%%:*}" --arg t "$(date -u -d "@$T0" +%FT%T+00:00)" --argjson h "${r#*:}" '{id:$id,ts:$t,lane:"sonnet",ran:"sonnet",harness:$h,outcome:"ok"}'
    done)"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.run_type, .runs]] | sort' <<<"$output")" '[["alpha",2],["beta",2],["unprofiled",1]]'
  run env BENCH_NOW=$T0 "$SUBJECT" models
  assert_success
  assert_line --partial '| sonnet | unprofiled | 0 |'
  # negative control: a profile file that fails its check is an error, never a table keyed by guesses
  echo '{"run_types": {}}' > "$DISPATCH_RUN_TYPES"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_failure
  assert_output --partial 'run-types:'
}

@test "models: first attempt is the share of items whose first rated run was approved, so a rejected run counts against its harness; eval runs and unrated runs are left out" {
  models_fixture '' '' "$(
    t() { date -u -d "@$((T0 - $1))" +%FT%T+00:00; }
    # x: rejected, then approved (a miss on the first attempt); y: approved at once; z: unrated; e: an eval run
    jq -nc --arg t "$(t 300)" '{id:"r1",ts:$t,lane:"trainee",harness:"agy",ran:"flash",item:"x",outcome:"redo"}'
    jq -nc --arg t "$(t 200)" '{id:"r2",ts:$t,lane:"trainee",harness:"agy",ran:"flash",item:"x",outcome:"ok"}'
    jq -nc --arg t "$(t 100)" '{id:"r3",ts:$t,lane:"trainee",harness:"agy",ran:"flash",item:"y",outcome:"ok"}'
    jq -nc --arg t "$(t 90)" '{id:"r4",ts:$t,lane:"trainee",harness:"agy",ran:"flash",item:"z",outcome:null,cause:"already-fixed"}'
    jq -nc --arg t "$(t 80)" '{id:"r5",ts:$t,lane:"eval",harness:"agy",ran:"flash",item:"c",outcome:"redo"}'
    # x went back to claude after the trainee miss, and w is claude's own first run
    jq -nc --arg t "$(t 70)" '{id:"r6",ts:$t,lane:"sonnet",ran:"sonnet",item:"x",outcome:"ok"}'
    jq -nc --arg t "$(t 60)" '{id:"r7",ts:$t,lane:"sonnet",ran:"sonnet",item:"w",outcome:"ok"}'
  )"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '.models[] | select(.model == "flash" and .run_type == "agy") | [.first_attempt_ok, .first_attempt_n, .first_attempt_rate]' <<<"$output")" '[1,2,0.5]'
  # claude:sonnet landed x only after the trainee's miss, so x is no first success of its own
  assert_equal "$(jq -c '.models[] | select(.model == "sonnet" and .run_type == "claude") | [.first_attempt_ok, .first_attempt_n]' <<<"$output")" '[1,1]'
}

@test "models: a non-claude pair's cost and points are its own sessions, never the Claude reviewer's; with none priced the cost is null and prints -" {
  models_fixture '{"slug":"a","model":"flash","agent":"agy","status":"ok","pr":"o/r#1","sessions":"s1 s2","outcome":"landed"}
{"slug":"b","model":"glm","agent":"opencode","status":"ok","pr":"o/r#2","sessions":"s3 s4","outcome":"landed"}' \
    '{"session_id":"s1","harness":"claude","cost_usd":6}
{"session_id":"s2","harness":"agy","cost_usd":null}
{"session_id":"s3","harness":"claude","cost_usd":6}
{"session_id":"s4","harness":"opencode","cost_usd":2}' ''
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.model, .cost_usd, .cost_per_pr]]' <<<"$output")" '[["flash",null,null],["glm",2,2]]'
  run env BENCH_NOW=$T0 "$SUBJECT" models
  assert_success
  assert_line --partial '| flash | agy | 1 | 0 | 0 | 1 | 0 | 0 | 1 (0.21-1, n 1) | 0 | 0 | - | - | - | - |'
}

@test "models: escaped per landed charges a reverted or named-fix PR to the pairing that wrote it, over 30 days, judged only on a final row" {
  ago() { date -u -d "@$((T0 - $1 * 86400))" +%FT%TZ; }
  # opus: a reverted, b fixed (rework verified), c held (its second PR reads reverted on a row not final yet,
  # a verdict still open); d is too new for a final row, e is past the
  # 30 days, h names a PR no row read. sol on codex wrote f, which its Claude reviewer's row reads reverted,
  # and f2, which gives sol its row: rows are the pairings of the 7-day window.
  # g carries an empty model stamp, so it goes by the model its session spent on (sonnet), never a blank row.
  models_fixture "{\"slug\":\"a\",\"model\":\"opus\",\"pr\":\"o/r#1\",\"sessions\":\"s1\",\"outcome\":\"landed\",\"finished\":\"$(ago 10)\"}
{\"slug\":\"b\",\"model\":\"opus\",\"pr\":\"https://github.com/o/r/pull/2\",\"sessions\":\"s2\",\"outcome\":\"landed\",\"finished\":\"$(ago 12)\"}
{\"slug\":\"c\",\"model\":\"opus\",\"pr\":\"o/r#3 o/r#10\",\"sessions\":\"s3 s11\",\"outcome\":\"landed\",\"finished\":\"$(ago 9)\"}
{\"slug\":\"d\",\"model\":\"opus\",\"pr\":\"o/r#4\",\"sessions\":\"s4\",\"outcome\":\"landed\",\"finished\":\"$(ago 1)\"}
{\"slug\":\"e\",\"model\":\"opus\",\"pr\":\"o/r#5\",\"sessions\":\"s5\",\"outcome\":\"landed\",\"finished\":\"$(ago 40)\"}
{\"slug\":\"h\",\"model\":\"opus\",\"pr\":\"o/r#7\",\"sessions\":\"s9\",\"outcome\":\"landed\",\"finished\":\"$(ago 2)\"}
{\"slug\":\"g\",\"model\":\"\",\"pr\":\"o/r#8\",\"sessions\":\"s8\",\"outcome\":\"landed\",\"finished\":\"$(ago 3)\"}
{\"slug\":\"f\",\"model\":\"sol\",\"agent\":\"codex\",\"pr\":\"o/r#6\",\"sessions\":\"s6 s7\",\"outcome\":\"landed\",\"finished\":\"$(ago 15)\"}
{\"slug\":\"f2\",\"model\":\"sol\",\"agent\":\"codex\",\"pr\":\"o/r#9\",\"sessions\":\"s10\",\"outcome\":\"landed\",\"finished\":\"$(ago 2)\"}" \
    '{"session_id":"s1","final":true,"prs":[{"repo":"o/r","number":1,"state":"MERGED","reverted":true}]}
{"session_id":"s2","final":true,"prs":[{"repo":"o/r","number":2,"state":"MERGED","reverted":false,"rework":{"candidate":true,"verified":true}}]}
{"session_id":"s3","final":true,"prs":[{"repo":"o/r","number":3,"state":"MERGED","reverted":false,"rework":{"candidate":true,"verified":false}}]}
{"session_id":"s4","final":false,"prs":[{"repo":"o/r","number":4,"state":"MERGED","reverted":true}]}
{"session_id":"s5","final":true,"prs":[{"repo":"o/r","number":5,"state":"MERGED","reverted":true}]}
{"session_id":"s6","harness":"codex","final":true,"prs":[{"repo":"o/r","number":6,"state":"MERGED","reverted":false}]}
{"session_id":"s7","harness":"claude","final":true,"prs":[{"repo":"o/r","number":6,"state":"MERGED","reverted":true}]}
{"session_id":"s8","final":true,"models":["sonnet"],"prs":[{"repo":"o/r","number":8,"state":"MERGED","reverted":false}]}
{"session_id":"s11","final":false,"prs":[{"repo":"o/r","number":10,"state":"MERGED","reverted":true}]}' ''
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '.escape_days' <<<"$output")" 30
  # Done stays the 7-day window (d and h); escaped reads a, b, c: a candidate rework alone (c) is no escape
  assert_equal "$(jq -c '.models[] | select(.model == "opus") | [.done, .landed, .escaped, .escaped_n, .escaped_rate, .reverts, .fixed]' <<<"$output")" '[2,2,2,3,0.67,1,1]'
  assert_equal "$(jq -c '.models[] | select(.model == "sol") | [.run_type, .done, .escaped, .escaped_n, .reverts]' <<<"$output")" '["codex",1,1,1,1]'
  assert_equal "$(jq -c '[.models[] | select(.model == "sonnet" or .model == "") | [.model, .escaped, .escaped_n]]' <<<"$output")" '[["sonnet",0,1]]'
  run env BENCH_NOW=$T0 "$SUBJECT" models
  assert_success
  assert_line --partial '| opus | claude | 2 | 0 | 0 | 2 | 0 | 0 | 1 (0.34-1, n 2) | 0 | 0 | - | 0.67 (0.21-0.94, n 3) |'
  # negative control: with no final row, no item is judged, so the cell is -, never 0
  sed -i 's/"final":true/"final":false/' "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  run env BENCH_NOW=$T0 "$SUBJECT" models --json
  assert_success
  assert_equal "$(jq -c '[.models[] | [.escaped, .escaped_n, .escaped_rate]] | unique' <<<"$output")" '[[0,0,null]]'
}
