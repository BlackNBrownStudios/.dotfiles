#!/usr/bin/env bats
# agent-queue stats and list --since: the finished items, waits, chains, flow windows and the backfill of outcomes.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 13 (split from the old agent_queue.bats and agent_queue_part2.bats, pro rata to their measured seconds)

load 'common'
load '../../helpers/pin_zone'

@test "the same slug finished twice in a day keeps both records" {
  "$AQ" add --project game --slug twice "1"
  "$AQ" drop twice
  "$AQ" add --project game --slug twice "2"
  "$AQ" drop twice
  [ "$(ls "$AGENT_QUEUE_DIR"/done/*/ | grep -c twice)" -eq 2 ]
  run bash -c "'$AQ' show twice | tail -1"
  assert_output 2
}

@test "list --since reads done items from that day on, across days" {
  local slug day
  for slug in old edge new; do "$AQ" add --project game --slug "$slug" "t"; "$AQ" drop "$slug"; done
  for slug in old:2026-11-01 edge:2026-11-02 new:2026-11-03; do
    day="$AGENT_QUEUE_DIR/done/${slug#*:}"; mkdir -p "$day"
    mv "$AGENT_QUEUE_DIR"/done/"$(date +%F)"/*-"${slug%:*}".md "$day/"
  done
  run bash -c "'$AQ' list --state done --since 2026-11-02 --json | jq -r .slug | sort | tr '\n' ' '"
  assert_output "edge new "
}

# 2026-11-14: `stats --since 7d` read done_24h 0 against 274, since 7d sorted after every day dir.
@test "stats and list --since take 7d and 7 as days back, the same as the day, and refuse any other form" {
  "$AQ" add --project game --slug d1 "d"; "$AQ" move d1 done --status ok
  day="$(date -d '3 days ago' +%F)"
  run "$AQ" stats --json --since "$day"
  assert_success
  want="$(jq -c '[.since, .recent.done_24h, .per_day]' <<<"$output")"
  assert_equal "$(jq -c '.[1]' <<<"$want")" 1
  for form in 3d 3; do
    run "$AQ" stats --json --since "$form"
    assert_success
    assert_equal "$(jq -c '[.since, .recent.done_24h, .per_day]' <<<"$output")" "$want"
    run bash -c "'$AQ' list --state done --since $form --json | jq -r .slug"
    assert_output d1
  done
  # 20261114 and 99999 are digits date reads as a time of day, which would come back as today.
  for bad in 1w 3dd 2026-13-01 20261114 99999; do
    run "$AQ" stats --json --since "$bad"
    assert_failure
    assert_output --partial "--since is a day (YYYY-MM-DD) or days back (7d or 7), not '$bad'"
    run "$AQ" list --since "$bad"
    assert_failure
  done
}

@test "list groups by state and says when nothing is there" {
  run "$AQ" list
  assert_output --partial "nothing"
  "$AQ" add --project game --slug q1 "q"
  "$AQ" add --project game --running --session s1 --slug r1 "r"
  "$AQ" add --project game --slug d1 "d"; "$AQ" drop d1
  run bash -c "'$AQ' list | cut -f1,3"
  assert_output $'running\tr1\nqueued\tq1'
  run bash -c "'$AQ' list --state all --json | jq -r .state | sort | uniq -c | awk '{print \$2\":\"\$1}' | tr '\n' ' '"
  assert_output "done:1 queued:1 running:1 "
}

@test "stats counts states, outcomes, waits, time to PR and sources from the timestamps" {
  "$AQ" add --project game --slug a "a"
  "$AQ" add --project app --slug b --from shepherd --tags ui "b"
  "$AQ" add --project game --slug c --from board:game:fix-x "c"
  "$AQ" move a running
  "$AQ" set a started=2026-11-03T10:30:00Z
  f="$(item running a)"; sed -i 's/^queued: .*/queued: 2026-11-03T10:00:00Z/' "$f"
  "$AQ" move a done --status ok
  "$AQ" set a finished=2026-11-03T11:30:00Z pr=812
  "$AQ" move b done --status cancelled
  "$AQ" set b finished=2026-11-02T09:00:00Z
  # d started the minute it was added (--running): it is counted apart, not as a 0 min wait.
  "$AQ" add --project game --slug d --running "d"
  # c can start and has sat two hours; e waits on c.
  f="$(item queued c)"; sed -i "s/^queued: .*/queued: $(date -u -d '2 hours ago' +%FT%TZ)/" "$f"
  legacy e "after: c" --project game "e"
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  [ "$(jq -r '.active.queued' <<<"$output")" = 2 ]
  [ "$(jq -r '.started_at_once' <<<"$output")" = 1 ]
  [ "$(jq -r '.wait_minutes_p90' <<<"$output")" = 30 ]
  [ "$(jq -c '.sitting | [.queued, .runnable, .held, .held_by.after, .runnable_age_minutes_median]' <<<"$output")" = '[2,1,1,1,120]' ]
  [ "$(jq -c '.sitting.oldest_runnable | map([.slug, .minutes])' <<<"$output")" = '[["c",120]]' ]
  [ "$(jq -r '.added_per_day | add' <<<"$output")" = 5 ]
  [ "$(jq -r '.done.ok' <<<"$output")" = 1 ]
  [ "$(jq -r '.done.cancelled' <<<"$output")" = 1 ]
  [ "$(jq -r '.wait_minutes_median' <<<"$output")" = 30 ]
  [ "$(jq -r '.run_minutes_median' <<<"$output")" = 60 ]
  [ "$(jq -r '.to_pr_minutes_median' <<<"$output")" = 90 ]
  [ "$(jq -c '.per_day' <<<"$output")" = '{"2026-11-02":1,"2026-11-03":1}' ]
  [ "$(jq -c '.by_source.shepherd | [.done, .cancelled, .prs]' <<<"$output")" = '[1,1,0]' ]
  [ "$(jq -c '.by_project.game | [.done, .ok, .prs, .wait_minutes_median, .to_pr_minutes_median]' <<<"$output")" = '[1,1,1,30,90]' ]
  [ "$(jq -r '.done_by_tag.ui' <<<"$output")" = 1 ]
  run "$AQ" stats
  assert_success
  assert_output --partial "done:"
  assert_output --partial "to PR:   median 90 min"
  assert_output --partial "wait:    median 30 min, p90 30 min from ready to started, 1 started at once and not counted"
  assert_output --partial "sitting: 1 can start, oldest 2h (c), median 2h; 1 held (after 1)"
  assert_output --partial "project: app 1 (0 PR), game 1 (1 PR)"
}

@test "a queued file gone between the listing and the read is no item, and one with no queued: stamp is named (ar-1405)" {
  "$AQ" add --project game --slug a "a"
  # The listing names a queued file that is gone when the read reaches it: an item moved or
  # finished in between. sort is items_in's last step, so a sort that adds the path stands in for the race.
  real="$(command -v sort)"
  gone="$AGENT_QUEUE_DIR/queued/20261110-074700-gone.md"
  printf '#!/usr/bin/env bash\nout="$(%q "$@")"; [ -z "$out" ] || printf "%%s\\n" "$out"\ncase "$out" in *%q*) printf "%%s\\n" %q ;; esac\n' "$real" "$AGENT_QUEUE_DIR/queued/" "$gone" > "$SANDBOX/bin/sort"
  chmod +x "$SANDBOX/bin/sort"
  run bash -c "'$AQ' list --json --state queued | jq -r .slug"
  assert_success
  assert_output a
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  [ "$(jq -c '.sitting | [.queued, .runnable]' <<<"$output")" = '[1,1]' ]
  # With the real sort the listing has no gone path, and the queue reads the same.
  rm "$SANDBOX/bin/sort"
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  [ "$(jq -c '.sitting | [.queued, .runnable]' <<<"$output")" = '[1,1]' ]
  # A real item with no queued: stamp fails stats by its name, not as "strptime/1 requires string inputs".
  sed -i '/^queued:/d' "$(item queued a)"
  run "$AQ" stats --json --since 2000-01-01
  assert_failure
  assert_output --partial "queued item a has no queued: stamp"
}

@test "stats wait for an after: item runs from its predecessor's finish, not from when it was queued" {
  "$AQ" add --project game --slug p "p"
  legacy f "after: p" --project game "f"
  "$AQ" move p running; "$AQ" move p done --status ok
  "$AQ" set p finished=2026-11-03T12:00:00Z
  f="$(item queued f)"; sed -i 's/^queued: .*/queued: 2026-11-03T08:00:00Z/' "$f"
  "$AQ" move f running; "$AQ" set f started=2026-11-03T12:10:00Z
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  assert_equal "$(jq -c '[.wait_minutes_median, .wait_minutes_p90]' <<<"$output")" '[10,10]'
  # negative control: with its predecessor gone from the store, the wait runs from queued
  rm "$AGENT_QUEUE_DIR"/done/*/*-p.md
  run "$AQ" stats --json --since 2000-01-01
  assert_equal "$(jq -c '.wait_minutes_median' <<<"$output")" '250'
}

@test "stats chain: handoff from the predecessor's finish to the start, by priority, over after: items only (ar-3263)" {
  "$AQ" add --project game --slug p --priority urgent "p"
  legacy f "after: p" --project game --priority urgent "f"
  "$AQ" add --project game --slug plain --priority urgent "plain"
  "$AQ" move p running; "$AQ" move p done --status ok
  "$AQ" set p finished=2026-11-03T12:00:00Z
  "$AQ" move plain running
  f="$(item queued f)"; sed -i 's/^queued: .*/queued: 2026-11-03T08:00:00Z/' "$f"
  "$AQ" move f running; "$AQ" set f started=2026-11-03T12:10:00Z
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  # one handoff of 10 min; plain has no after:, so it is not a handoff; the 2026-11 start is not in the last 24h
  assert_equal "$(jq -c '.chain.by_priority' <<<"$output")" '{"urgent":{"n":1,"p50":10,"p90":10}}'
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{}'
  run "$AQ" stats --since 2000-01-01
  assert_output --partial "chain:   handoff p50/p90 min from the predecessor's finish to the start (n): urgent 10/10 (1); last 24h: none"
  # negative control: a start inside the last 24h lands in h24
  now=$(date +%s)   # one read, so the 10 min between the two stamps cannot straddle a minute
  "$AQ" set f started="$(date -u -d "@$((now - 3600))" +%FT%TZ)"
  "$AQ" set p finished="$(date -u -d "@$((now - 3600 - 600))" +%FT%TZ)"
  run "$AQ" stats --json --since 2000-01-01
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{"urgent":{"n":1,"p50":10,"p90":10}}'
  # an item also gated by an event (ask, pr, nightly, rbw, hold) has no recorded ready time: left out
  "$AQ" set f tags="pr:o/r#5"
  run "$AQ" stats --json --since 2000-01-01
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{}'
}

# ar-9864: chain-lag read every handoff of the last 24h, so a merged fix stayed red until the late one aged out.
# With a Sentinel fix watermark it counts only the handoffs whose successor started after the fix.
@test "pipeline --check chain-lag: a late handoff that started before the fix watermark passes, one after it still trips (ar-9864)" {
  now=$(date +%s)
  at() { date -u -d "@$((now - $1 * 60))" +%FT%TZ; }
  # chain <pred> <next> <pred finished, min ago> <next started, min ago>: an urgent after: handoff
  chain() {
    "$AQ" add --project game --slug "$1" --priority urgent "$1"
    legacy "$2" "after: $1" --project game --priority urgent "$2"
    "$AQ" move "$1" running; "$AQ" move "$1" done --status ok; "$AQ" set "$1" finished="$(at "$3")"
    sed -i "s/^queued: .*/queued: $(at $(($3 + 60)))/" "$(item queued "$2")"
    "$AQ" move "$2" running; "$AQ" set "$2" started="$(at "$4")"
  }
  # 90 min late, its next phase started 3h ago
  chain p1 f1 270 180
  printf '#!/usr/bin/env bash\nexec "%s" stats --json "$@"\n' "$AQ" > "$SANDBOX/bin/aq-stats"
  chmod +x "$SANDBOX/bin/aq-stats"
  export BENCH_QUEUE_STATS_CMD=aq-stats
  FB="$REPO_ROOT/.local/bin/fleet-bench"
  # with no watermark the late handoff trips
  run "$FB" pipeline --check chain-lag
  assert_failure 1
  assert_output 'chain handoff over 24h is past its bound of 60m: urgent p90 90m over 1 handoffs'
  # the fix merged 2h ago, after that start: the handoff no longer counts
  export SENTINEL_SINCE=$((now - 7200))
  run "$FB" pipeline --check chain-lag
  assert_success
  assert_output ''
  run "$AQ" stats --json --since 2000-01-01 --fix-since "$SENTINEL_SINCE"
  assert_equal "$(jq -c '[.chain.h24, .chain.by_priority.urgent.n]' <<<"$output")" '[{},1]'
  # NEGATIVE CONTROL: a handoff 90 min late whose next phase started after the fix still trips
  chain p2 f2 120 30
  run "$FB" pipeline --check chain-lag
  assert_failure 1
  assert_output 'chain handoff over 24h is past its bound of 60m: urgent p90 90m over 1 handoffs'
  run "$AQ" stats --json --fix-since soon
  assert_failure
}

# ar-9852: chain-lag tripped on validate items that waited out the weekly pace, a cap the human keeps (plan
# floors-obey-load); the passes where Claude had no room are the pace's minutes, not the chain's (ask Wq57O8).
@test "pipeline --check chain-lag: the minutes dispatch passes had no Claude room are taken out of a handoff (ar-9852)" {
  now=$(date +%s)
  at() { date -u -d "@$((now - $1 * 60))" +%FT%TZ; }
  "$AQ" add --project game --slug p1 --priority urgent p1
  legacy f1 "after: p1" --project game --priority urgent f1
  "$AQ" move p1 running; "$AQ" move p1 done --status ok; "$AQ" set p1 finished="$(at 120)"
  sed -i "s/^queued: .*/queued: $(at 180)/" "$(item queued f1)"
  "$AQ" move f1 running; "$AQ" set f1 started="$(at 30)"
  printf '#!/usr/bin/env bash\nexec "%s" stats --json "$@"\n' "$AQ" > "$SANDBOX/bin/aq-stats"
  chmod +x "$SANDBOX/bin/aq-stats"
  export BENCH_QUEUE_STATS_CMD=aq-stats
  FB="$REPO_ROOT/.local/bin/fleet-bench"
  run "$FB" pipeline --check chain-lag
  assert_failure 1
  assert_output 'chain handoff over 24h is past its bound of 60m: urgent p90 90m over 1 handoffs'
  # passes (date -Is form), 15 min apart: held 110 min ago, two starts routed off Claude while none had room, a start with room
  local d="$HOME/.local/state/agentctl/fleet-dispatch" ts
  ts() { date -d "@$((now - $1 * 60))" -Is; }
  mkdir -p "$d"
  pass() { printf '{"ts":"%s","outcome":"%s","gate":"%s","started":%s,"floor":false,"paced":%s}\n' "$(ts "$1")" "$2" "$3" "$4" "$5"; }
  { pass 110 BLOCKED "no account has room" 0 false; pass 95 WORKED "" 1 true; pass 80 WORKED "" 1 true; pass 65 WORKED "" 1 false; } > "$d/passes.jsonl"
  run "$FB" pipeline --check chain-lag
  assert_success
  assert_output ''
  run "$AQ" stats --json --since 2000-01-01
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{"urgent":{"n":1,"p50":45,"p90":45,"paced":45}}'
  # NEGATIVE CONTROL: the same starts with room, so only the held pass's 15 min are the pace's and 75 trips
  { pass 110 BLOCKED "no account has room" 0 false; pass 95 WORKED "" 1 false; pass 80 WORKED "" 1 false; pass 65 WORKED "" 1 false; } > "$d/passes.jsonl"
  run "$FB" pipeline --check chain-lag
  assert_failure 1
  assert_output 'chain handoff over 24h is past its bound of 60m: urgent p90 75m over 1 handoffs'
}

# ar-4436: a return to the queue clears `started`, so the restart read as the wait since the predecessor
# finished (a week, for an item that blocked on a login). It is ready again from its return, and the
# restart is no handoff: its first start is. Read as one, a land retry's 78m wait tripped chain-lag
# (2026-11-25). high, as that item was; chain-lag bounds urgent and high alike.
@test "stats chain: a restarted item's handoff is its first start, and its wait since the return is not one (ar-4436)" {
  "$AQ" add --project game --slug p --priority high "p"
  legacy f "after: p" --project game --priority high "f"
  "$AQ" move p running; "$AQ" move p done --status ok
  now=$(date +%s)
  "$AQ" set p finished="$(date -u -d "@$((now - 7200))" +%FT%TZ)"
  f="$(item queued f)"; sed -i "s/^queued: .*/queued: $(date -u -d "@$((now - 10000))" +%FT%TZ)/" "$f"
  first="$(date -u -d "@$((now - 6600))" +%FT%TZ)"
  "$AQ" move f running; "$AQ" set f started="$first"
  "$AQ" move f queued
  # the real requeue keeps the first start, once
  [ -n "$(sed -n 's/^requeued: //p' "$(item queued f)")" ]
  assert_equal "$(sed -n 's/^first_started: //p' "$(item queued f)")" "$first"
  # timed like that land retry: back 90m ago, restarted 12m ago
  back="$(date -u -d "@$((now - 5400))" +%FT%TZ)"
  "$AQ" move f running; "$AQ" set f started="$(date -u -d "@$((now - 720))" +%FT%TZ)"
  "$AQ" move f queued; "$AQ" move f running
  # a second requeue leaves the first start as it was
  assert_equal "$(sed -n 's/^first_started: //p' "$(item running f)")" "$first"
  sed -i "s/^requeued: .*/requeued: $back/" "$(item running f)"
  "$AQ" set f started="$(date -u -d "@$((now - 720))" +%FT%TZ)"
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  # one handoff, the 10 min from p's finish to f's first start, not the 78 min since its return
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{"high":{"n":1,"p50":10,"p90":10}}'
  assert_equal "$(jq -c '.wait_minutes_median' <<<"$output")" '78'
  # negative control: a restart with no first start kept (requeued before it was) is left out
  sed -i "/^first_started:/d" "$(item running f)"
  run "$AQ" stats --json --since 2000-01-01
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{}'
}

# ar-617: the Queue table shows each item's wait, so list carries the same ready stats medians.
@test "list --json carries ready: queued, else its after: item's finish when later, none while that holds it" {
  "$AQ" add --project game --slug p "p"
  legacy f "after: p" --project game "f"
  "$AQ" add --project game --slug plain "plain"
  f="$(item queued f)"; sed -i 's/^queued: .*/queued: 2026-11-03T08:00:00Z/' "$f"
  f="$(item queued plain)"; sed -i 's/^queued: .*/queued: 2026-11-03T09:00:00Z/' "$f"
  run "$AQ" list --json --state all
  assert_success
  assert_equal "$(jq -r 'select(.slug == "plain") | .ready' <<<"$output")" 2026-11-03T09:00:00Z
  # f is held after p: it is not ready yet
  assert_equal "$(jq -r 'select(.slug == "f") | .ready // "none"' <<<"$output")" none
  "$AQ" move p running; "$AQ" move p done --status ok
  "$AQ" set p finished=2026-11-03T12:00:00Z
  run "$AQ" list --json --state all
  assert_equal "$(jq -r 'select(.slug == "f") | .ready' <<<"$output")" 2026-11-03T12:00:00Z
  run "$AQ" show f --json
  assert_equal "$(jq -r .ready <<<"$output")" 2026-11-03T12:00:00Z
  # a predecessor that finished before the item was queued leaves ready at queued
  "$AQ" set p finished=2026-11-03T07:00:00Z
  run "$AQ" list --json --state queued
  assert_equal "$(jq -r 'select(.slug == "f") | .ready' <<<"$output")" 2026-11-03T08:00:00Z
}

# ar-1089: fleet-bench ages the queued step from ready, so a time hold must not read as waiting.
@test "list --json ready: none while an at: hold is pending, the tag's time once it released, else queued" {
  export TZ=America/Los_Angeles AGENT_QUEUE_NOW=2026-11-20T12:00
  mkdir -p "$AGENT_QUEUE_DIR/queued"
  mk() { printf "slug: $1\nproject: game\npriority: high\nweight: light\nqueued: $2\ntags: $3\n---\n$1\n" > "$AGENT_QUEUE_DIR/queued/$4-$1.md"; }
  mk dated 2026-11-14T17:00:00Z at:2026-11-16T09:00 20261114
  mk daily_early 2026-11-10T08:00:00Z at:09:00 20261110
  mk daily_late 2026-11-10T20:00:00Z at:09:00 20261111
  mk after_queued 2026-11-19T20:00:00Z at:2026-11-19T09:00 20261119
  mk pending 2026-11-14T17:00:00Z at:2026-11-21T09:00 20261114b
  mk pending_daily 2026-11-14T17:00:00Z at:23:59 20261114c
  run "$AQ" list --json --state queued
  assert_success
  ready() { jq -r --arg s "$1" 'select(.slug == $s) | .ready // "none"' <<<"$output"; }
  # 09:00 PST is 17:00Z
  assert_equal "$(ready dated)" 2026-11-16T17:00:00Z
  assert_equal "$(ready daily_early)" 2026-11-10T17:00:00Z
  assert_equal "$(ready daily_late)" 2026-11-10T20:00:00Z
  assert_equal "$(ready after_queued)" 2026-11-19T20:00:00Z
  # NEGATIVE CONTROL: the same items while their hold is still pending have no ready
  assert_equal "$(ready pending)" none
  assert_equal "$(ready pending_daily)" none
  run "$AQ" show pending --json
  assert_equal "$(jq -r '.hold, (.ready // "none")' <<<"$output")" $'at:2026-11-21T09:00\nnone'
  # an item started by hand before its at: time was never made to wait for it: ready stops at started
  mkdir -p "$AGENT_QUEUE_DIR/running"
  printf 'slug: early\nproject: game\npriority: high\nweight: light\nqueued: 2026-11-14T17:00:00Z\nstarted: 2026-11-20T18:00:00Z\ntags: at:2026-11-21T09:00\n---\nearly\n' \
    > "$AGENT_QUEUE_DIR/running/20261114-early.md"
  run "$AQ" show early --json
  assert_equal "$(jq -r .ready <<<"$output")" 2026-11-20T18:00:00Z
}

# ar-5886: the flow is the chain record's (notes log --steps), one window per local day; the queue dirs are not replayed.
@test "stats flow: each local day is one notes log --steps window mapped to its keys; a day before the record is left out, an unreadable record fails" {
  export TZ=UTC
  cat > "$SANDBOX/bin/notes" <<'EOF'
#!/usr/bin/env bash
echo "notes $*" >> "$NOTES_FIXTURE/calls.log"
[ ! -e "$NOTES_FIXTURE/steps.fail" ] || { echo "notes: the record is locked" >&2; exit 2; }
case "$*" in
  "log --steps --from 2026-11-03 --to 2026-11-04 --json") jq -nc '{items_since: "2026-11-03T12:00:00Z", steps: [
    {step: "queued", in_24h: 2, dwell_n: 2, dwell_p50_min: 30, dwell_p90_min: 40},
    {step: "running", in_24h: 3, dwell_n: 1, dwell_p50_min: 60, dwell_p90_min: 60},
    {step: "review", in_24h: 4},
    {step: "done", in_24h: 5, done_ok: 2, done_failed: 1, done_cancelled: 2, lead_n: 5, lead_p50_min: 90, lead_p90_min: 120}]}' ;;
  "log --steps --from "*) jq -nc '{items_since: "2026-11-03T12:00:00Z", steps: [{step: "done", in_24h: 0, done_ok: 0, done_failed: 0, done_cancelled: 0}]}' ;;
esac
EOF
  chmod +x "$SANDBOX/bin/notes"
  run "$AQ" stats --json --flow --since 2026-11-02
  assert_success
  assert_equal "$(jq -c '.flow["2026-11-03"] | [.queued, .started, .review, .done, .ok, .failed, .cancelled]' <<<"$output")" '[2,3,4,5,2,1,2]'
  assert_equal "$(jq -c '.flow["2026-11-03"] | [.lead_minutes, .wait_minutes, .run_minutes]' <<<"$output")" \
    '[{"n":5,"p50":90,"p90":120},{"n":2,"p50":30,"p90":40},{"n":1,"p50":60,"p90":60}]'
  # 2026-11-02 ended before the record's first event, so it has no figures rather than zeros; today is the last day.
  assert_equal "$(jq -c '.flow | [has("2026-11-02"), (keys | first), (keys | last)]' <<<"$output")" "[false,\"2026-11-03\",\"$(date +%F)\"]"
  assert_called "notes log --steps --from 2026-11-03 --to 2026-11-04 --json"
  # NEGATIVE CONTROL: an unreadable record fails --flow and says so; stats without it never reads the record.
  touch "$NOTES_FIXTURE/steps.fail"
  run "$AQ" stats --json --flow --since 2026-11-02
  assert_failure
  assert_output --partial "notes log --steps could not be read for 2026-11-02"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" stats --json --since 2026-11-02
  assert_success
  [ "$(jq -c .flow <<<"$output")" = null ]
  assert_not_called "notes log --steps"
}

@test "stats counts the flow of the last 1, 6 and 24 hours: added by queued, started by started, done and failed by finished" {
  ago() { date -u -d "$1 ago" +%FT%TZ; }
  for spec in "a 3hours 30minutes ok" "b 10hours 5hours failed" "c 30hours 20hours ok"; do
    set -- $spec
    "$AQ" add --project game --slug "$1" "$1"
    "$AQ" move "$1" done --status "$4"
    "$AQ" set "$1" "finished=$(ago "$3")" "started=$(ago "$3")"
    f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-"$1".md)"; sed -i "s/^queued: .*/queued: $(ago "$2")/" "$f"
  done
  "$AQ" add --project game --slug d "d"
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  assert_equal "$(jq -c '.recent | [.done_1h, .done_6h, .done_24h, .added_1h, .added_6h, .added_24h]' <<<"$output")" '[1,2,3,1,2,3]'
  assert_equal "$(jq -c '.recent | [.failed_1h, .failed_6h, .failed_24h, .started_1h, .started_6h, .started_24h]' <<<"$output")" '[0,1,1,1,2,3]'
}

@test "stats shipped_today and checks_today count ok slugs since local midnight, once each, never the UTC day or a failed item" {
  pin_west_zone # west of UTC, far from midnight: last night's 23:59 local is already today in UTC
  today="$(date +%F)"
  at() { date -u -d "@$(date -d "$1" +%s)" +%FT%TZ; } # -u alone would read $1 as UTC
  # a: shipped twice (a repeat run) counts once; k: a check run twice counts once; b: yesterday
  # local; c: failed with a merge, the negative control, counts in neither.
  for spec in "a|$today 00:00:01|ok|abc123" "a|$today 00:00:03|ok|def456" "k|$today 00:00:04|ok|" \
    "k|$today 00:00:05|ok|" "b|$(date -d yesterday +%F) 23:59:59|ok|aaa111" "c|$today 00:00:02|failed|bbb222"; do
    IFS='|' read -r slug when status sha <<<"$spec"
    "$AQ" add --repeat --project game --slug "$slug" "$slug"
    "$AQ" move "$slug" done --status "$status"
    "$AQ" set "$slug" "finished=$(at "$when")" "started=$(at "$when")" "merged=$sha" ${sha:+"pr=o/r#1"}
  done
  run "$AQ" stats --json --since 2000-01-01
  assert_success
  assert_equal "$(jq -c '.recent | [.shipped_today, .checks_today]' <<<"$output")" '[1,1]'
}

@test "backfill-outcome stamps done items of the last N days by the close rule, --dry-run writes nothing, and a set on a done item stamps again (ar-5433)" {
  export DISPATCH_KINDS="$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  for s in a k v z; do "$AQ" add --project game --slug "$s" "$s"; done
  "$AQ" set k type=check
  "$AQ" set v type=fix tags=verify
  for s in a k v z; do "$AQ" move "$s" done --status ok; done
  # a fix with no PR missed; a clean check and a verify (a proof, whatever its kind) say nothing of the model
  assert_equal "$(for s in a k v; do field "$(done_item "$s")" outcome; done | paste -sd' ')" 'no-pr unrated unrated'
  # closed before the stamp existed; z closed outside the window
  for s in a k v z; do sed -i '/^outcome: /d' "$(done_item "$s")"; done
  mkdir -p "$AGENT_QUEUE_DIR/done/2000-01-01"; mv "$(done_item z)" "$AGENT_QUEUE_DIR/done/2000-01-01/"
  run "$AQ" backfill-outcome --dry-run
  assert_success
  assert_line 'a: no-pr'
  assert_line 'k: unrated'
  assert_line 'v: unrated'
  assert_line --partial 'would stamp 3 of 3 done items since'
  assert_equal "$(field "$(done_item a)" outcome)" ''
  run "$AQ" backfill-outcome
  assert_success
  assert_line --partial 'stamped 3 of 3 done items since'
  assert_equal "$(for s in a k v; do field "$(done_item "$s")" outcome; done | paste -sd' ')" 'no-pr unrated unrated'
  assert_equal "$(field "$(done_item z)" outcome)" ''
  run "$AQ" backfill-outcome
  assert_line --partial 'stamped 0 of 3'
  run "$AQ" backfill-outcome --days 100000
  assert_line --partial 'stamped 1 of 4'
  # a PR recorded after the close (agent-land's partial path) makes it landed
  "$AQ" set a pr=o/r#9 merged=0123456789abcdef0123456789abcdef01234567
  assert_equal "$(field "$(done_item a)" outcome)" landed
  # An outcome the rule no longer gives goes. NEGATIVE CONTROL: tab-split, the empty outcome collapsed
  # and the slug was written as k's outcome.
  sed -i '/^status: /d' "$(done_item k)"
  run "$AQ" backfill-outcome --dry-run
  assert_line 'k: no outcome'
  "$AQ" backfill-outcome
  assert_equal "$(grep -c '^outcome:' "$(done_item k)")" 0
  run "$AQ" backfill-outcome --days x
  assert_failure
}

# P7 (ar-10730): the queue's `dropped` of the list store contract.
@test "dropped lists the cancelled items newest first with why, and leaves out a done one and a returned one" {
  "$AQ" add --project game --slug gone1 "first gone"; "$AQ" drop gone1 --why "stale" --as moot
  "$AQ" add --project game --slug kept "kept"; "$AQ" move kept done --status ok
  "$AQ" add --project game --slug back "back"; "$AQ" drop back --why "back to its row"
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-back.md)"
  awk '/^---$/ && !d { print "end_reason: returned"; d = 1 } { print }' "$f" > "$f.new" && mv "$f.new" "$f"
  "$AQ" add --project game --slug gone2 "second gone"; "$AQ" drop gone2 --why "a dup"
  # both close within a second: gone1's finished set an hour back makes the order a fact, not a race
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-gone1.md)"
  sed -i "s/^finished: .*/finished: $(date -u -d '1 hour ago' +%FT%TZ)/" "$f"
  grep -q "^finished: " "$f"
  run bash -c "'$AQ' dropped | cut -f2,5 | tr '\t\n' ': '"
  assert_success
  assert_output "gone2:a dup gone1:stale "
  run bash -c "'$AQ' dropped --json | jq -r .slug | tr '\n' ' '"
  assert_output "gone2 gone1 "
  run "$AQ" dropped --bogus
  assert_failure
}

# ar-11821: chain-lag tripped on an urgent phase that became ready inside the human's fleet pause (the
# runners and dispatch holds, 12-23 to 12-28) and started 10 min after the release: the minutes a stop hold
# stood are the hold's, read from the audit log, not the chain's.
@test "pipeline --check chain-lag: the minutes a dispatch or runners hold stood are taken out of a handoff (ar-11821)" {
  now=$(date +%s)
  at() { date -u -d "@$((now - $1 * 60))" +%FT%TZ; }
  "$AQ" add --project game --slug p1 --priority urgent p1
  legacy f1 "after: p1" --project game --priority urgent f1
  "$AQ" move p1 running; "$AQ" move p1 done --status ok; "$AQ" set p1 finished="$(at 120)"
  sed -i "s/^queued: .*/queued: $(at 180)/" "$(item queued f1)"
  "$AQ" move f1 running; "$AQ" set f1 started="$(at 30)"
  printf '#!/usr/bin/env bash\nexec "%s" stats --json "$@"\n' "$AQ" > "$SANDBOX/bin/aq-stats"
  chmod +x "$SANDBOX/bin/aq-stats"
  export BENCH_QUEUE_STATS_CMD=aq-stats
  FB="$REPO_ROOT/.local/bin/fleet-bench"
  export AGENT_AUDIT_LOG="$SANDBOX/actions.jsonl"
  line() { printf '{"at":%s,"actor":"human","action":"%s","target":"%s","outcome":"ok","via":"cli"}\n' "$((now - $1 * 60))" "$2" "$3"; }
  # runners held from before the ready until 40 min ago: 80 of the 90 min are the hold's
  { line 300 hold.placed runners; line 40 hold.released runners; } > "$AGENT_AUDIT_LOG"
  run "$FB" pipeline --check chain-lag
  assert_success
  assert_output ''
  run "$AQ" stats --json --since 2000-01-01
  assert_equal "$(jq -c '.chain.h24' <<<"$output")" '{"urgent":{"n":1,"p50":10,"p90":10,"held":80}}'
  # NEGATIVE CONTROL: a cpu load hold over the same span is the chain's, so the 90 min trips
  { line 300 hold.placed cpu; line 40 hold.released cpu; } > "$AGENT_AUDIT_LOG"
  run "$FB" pipeline --check chain-lag
  assert_failure 1
  assert_output 'chain handoff over 24h is past its bound of 60m: urgent p90 90m over 1 handoffs'
}
