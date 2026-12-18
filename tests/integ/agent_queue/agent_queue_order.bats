#!/usr/bin/env bats
# agent-queue list and next: the order by priority and age, the class mix and its minimum, chain successors, focus, and the row priority.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 18 (split from the old agent_queue.bats and agent_queue_part2.bats, pro rata to their measured seconds)

load 'common'

@test "list puts a red item first, then priority, then queued time, with no cleanup key" {
  "$AQ" add --project game --slug a-high "a"
  "$AQ" add --project game --slug b-cleanup --tags "cleanup tier3" "b"
  "$AQ" add --project game --slug c-urgent --priority urgent "c"
  "$AQ" add --project game --slug d-red-low --priority low --tags "red cause:x" "d"
  "$AQ" add --project game --slug e-reddish --tags "reddish" "e"
  "$AQ" add --project game --slug f-cleanup-low --priority low --tags cleanup "f"
  run bash -c "'$AQ' list --json | jq -r .slug"
  # red beats urgent; a cleanup tag does not reorder (the mix's cleanup share does that); tags match whole words.
  assert_output $'d-red-low\nc-urgent\na-high\nb-cleanup\ne-reddish\nf-cleanup-low'
  run "$AQ" next --json
  assert_success
  [ "$(jq -r .slug <<<"$output")" = d-red-low ]
}

# queued_order: the queued slugs, in the order list gives
queued_order() { "$AQ" list --json | jq -r 'select(.state == "queued") | .slug' | tr '\n' ' '; }

@test "ar-8246: a place outranks urgent and not red; two placed items keep the dragged order; the rest keep the computed one" {
  "$AQ" add --project game --slug a-high "a"
  "$AQ" add --project game --slug b-high "b"
  "$AQ" add --project game --slug c-high "c"
  "$AQ" add --project game --slug d-high "d"
  "$AQ" add --project game --slug u-urgent --priority urgent "u"
  "$AQ" add --project game --slug r-red --priority low --tags "red cause:x" "r"
  assert_equal "$(queued_order)" 'r-red u-urgent a-high b-high c-high d-high '
  # NEGATIVE CONTROL above: nothing placed, the computed order. A first place beats the urgent item, not the red one.
  run "$AQ" place b-high --first
  assert_success
  assert_equal "$(queued_order)" 'r-red b-high u-urgent a-high c-high d-high '
  run "$AQ" place a-high --after b-high
  assert_success
  assert_equal "$(queued_order)" 'r-red b-high a-high u-urgent c-high d-high '
  assert_equal "$(field "$(item queued b-high)" pos)" 1
  assert_equal "$(field "$(item queued a-high)" pos)" 2
  # A drop after a row that was never placed pins the rows above it, so it lands between u-urgent and c-high.
  run "$AQ" place d-high --after u-urgent
  assert_success
  assert_equal "$(queued_order)" 'r-red b-high a-high u-urgent d-high c-high '
  assert_equal "$(field "$(item queued u-urgent)" pos)" 3
  assert_equal "$(field "$(item queued d-high)" pos)" 4
  # The red item is never pinned, and the item after the drop keeps its computed place.
  [ -z "$(field "$(item queued r-red)" pos)" ]
  [ -z "$(field "$(item queued c-high)" pos)" ]
  # A drop to the top of a placed list renumbers the ones it passes.
  run "$AQ" place d-high --first
  assert_success
  assert_equal "$(queued_order)" 'r-red d-high b-high a-high u-urgent c-high '
  assert_equal "$(field "$(item queued b-high)" pos)" 2
  [ "$("$AQ" next --json | jq -r .slug)" = r-red ]
  run "$AQ" place d-high --clear
  assert_success
  assert_equal "$(queued_order)" 'r-red b-high a-high u-urgent c-high d-high '
}

@test "ar-8246: place refuses an item that is not queued, itself as the anchor, and no mode" {
  "$AQ" add --project game --slug a-high "a"
  "$AQ" add --running --project game --slug run-now "r"
  run "$AQ" place nothing --first
  assert_failure
  assert_output --partial "nothing queued with slug nothing"
  run "$AQ" place a-high --after run-now
  assert_failure
  run "$AQ" place a-high --after a-high
  assert_failure
  run "$AQ" place a-high
  assert_failure
  assert_output --partial "usage: agent-queue place"
  "$AQ" add --project game --slug r-red --tags "red cause:x" "r"
  run "$AQ" place r-red --first
  assert_failure
  assert_output --partial "red item keeps its own place"
}

@test "ar-8544: place --up and --down move a queued row one step in the order list gives, and stop at the ends" {
  "$AQ" add --project game --slug a-high "a"
  "$AQ" add --project game --slug b-high "b"
  "$AQ" add --project game --slug c-high "c"
  "$AQ" add --project game --slug r-red --priority low --tags "red cause:x" "r"
  assert_equal "$(queued_order)" 'r-red a-high b-high c-high '
  run "$AQ" place c-high --up
  assert_success
  assert_equal "$(queued_order)" 'r-red a-high c-high b-high '
  run "$AQ" place c-high --up
  assert_success
  assert_equal "$(queued_order)" 'r-red c-high a-high b-high '
  # The head of the unred rows has nowhere to go; a red does not count as the row above.
  run "$AQ" place c-high --up
  assert_success
  assert_output --partial "already at the head"
  assert_equal "$(queued_order)" 'r-red c-high a-high b-high '
  run "$AQ" place c-high --down
  assert_success
  assert_equal "$(queued_order)" 'r-red a-high c-high b-high '
  run "$AQ" place b-high --down
  assert_success
  assert_output --partial "already at the tail"
  assert_equal "$(queued_order)" 'r-red a-high c-high b-high '
}

@test "ar-8544: place --up and --down refuse a red row, a slug that is not queued, and a second slug" {
  "$AQ" add --project game --slug a-high "a"
  "$AQ" add --project game --slug r-red --tags "red cause:x" "r"
  run "$AQ" place r-red --up
  assert_failure
  assert_output --partial "red item keeps its own place"
  run "$AQ" place nothing --down
  assert_failure
  assert_output --partial "nothing queued with slug nothing"
  run "$AQ" place a-high --up other
  assert_failure
}

@test "ar-8246: a start deletes the place, so a requeued item does not jump the queue again" {
  "$AQ" add --project game --slug a-high "a"
  "$AQ" add --project game --slug b-high "b"
  "$AQ" place b-high --first
  grep -q "^pos: 1$" "$(item queued b-high)"
  "$AQ" move b-high running
  ! grep -q "^pos:" "$(item running b-high)"
  "$AQ" move b-high queued
  assert_equal "$(queued_order)" 'a-high b-high '
  run "$AQ" place a-high --clear
  assert_success
  assert_output "a-high -> no place"
}

@test "the human's own asks start after urgent and before every unasked high, whatever their priority (snug-bentley P3)" {
  "$AQ" add --project game --slug a-high --priority high "a"
  "$AQ" add --project game --slug b-req-low --priority low --tags "requested" "b"
  "$AQ" add --project game --slug c-urgent --priority urgent "c"
  "$AQ" add --project game --slug d-req-normal --priority normal --tags "#requested" "d"
  "$AQ" add --project game --slug e-agent-req --priority high --tags "requested" "e"
  sed -i '/^priority:/a asker: agent' "$(item queued e-agent-req)"
  run bash -c "'$AQ' list --json | jq -r 'select(.state == \"queued\") | .slug'"
  # urgent first; then the two asks, normal before low as the tier orders them inside the asks; the agent's own #requested follow-up is no ask and
  # ranks as the high it is, behind a-high by queued time.
  assert_output $'c-urgent\nd-req-normal\nb-req-low\na-high\ne-agent-req'
  [ "$("$AQ" next --json | jq -r .slug)" = c-urgent ]
}

@test "list orders by priority, then queued time, and next is the head" {
  "$AQ" add --project game --slug b-bare "b"
  "$AQ" add --project game --slug c-low --priority low "c"
  "$AQ" add --project game --slug f-normal --priority normal "f"
  "$AQ" add --project game --slug d-urgent --priority urgent "d"
  "$AQ" add --project game --slug e-high --priority high "e"
  run bash -c "'$AQ' list --json | jq -r .slug"
  # A bare add by hand is high, so it queues with the explicit high one, in queued order; normal sits between high and low.
  assert_output $'d-urgent\nb-bare\ne-high\nf-normal\nc-low'
  run "$AQ" next --json
  assert_success
  [ "$(jq -r .slug <<<"$output")" = d-urgent ]
}

@test "a queued item ranks one tier higher per AGENT_QUEUE_AGE_STEP it waits, never above high (ar-4554)" {
  "$AQ" add --project game --slug l-old --priority low "l-old"
  "$AQ" add --project game --slug l-mid --priority low "l-mid"
  "$AQ" add --project game --slug n-new --priority normal "n-new"
  "$AQ" add --project game --slug h-new --priority high "h-new"
  "$AQ" add --project game --slug l-held --priority low "l-held"
  printf '\n## Blocked on the key\n' >> "$(item queued l-held)"
  for s in l-old=00:00 l-held=00:01 l-mid=01:30 n-new=03:00 h-new=03:59; do
    sed -i "s/^queued: .*/queued: 2026-11-10T${s#*=}:00Z/" "$(item queued "${s%%=*}")"
  done
  export AGENT_QUEUE_NOW="$(date -d 2026-11-10T04:00:00Z +%Y-%m-%dT%H:%M)"
  # The sandbox turns aging off (sandbox.bash); this test sets agent-queue's default step back.
  export AGENT_QUEUE_AGE_STEP=120
  # At 04:00 with a 120m step: l-old waited 240m (two steps, low -> high, and no further), l-mid
  # 150m (one step, low -> normal), n-new 60m (none). Ties in a tier go by queued time. l-held has no
  # ready while its body holds it, so it has not aged: it ages from when the hold lifts.
  run bash -c "'$AQ' list --json | jq -r 'select(.state == \"queued\") | .slug'"
  assert_output $'l-old\nh-new\nl-mid\nn-new\nl-held'
  [ "$("$AQ" next --json | jq -r .slug)" = l-old ]
  # The order ranks it; its priority line is not rewritten.
  [ "$(field "$(item queued l-old)" priority)" = low ]
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"l-old\") | .priority'"
  assert_output low
  # NEGATIVE CONTROL: 0 turns aging off, and the tiers are strict again.
  run bash -c "AGENT_QUEUE_AGE_STEP=0 '$AQ' list --json | jq -r 'select(.state == \"queued\") | .slug'"
  assert_output $'h-new\nn-new\nl-old\nl-held\nl-mid'
  # A step that is not whole minutes is refused, never read as some default.
  run env AGENT_QUEUE_AGE_STEP=2h "$AQ" next --json
  assert_failure; assert_output --partial "AGENT_QUEUE_AGE_STEP must be whole minutes"
}

@test "list orders an item with no priority line as high, and the rest of the queue still reads" {
  "$AQ" add --project game --slug a-low --priority low "a"
  "$AQ" add --project game --slug b-high "b"
  f="$(item queued b-high)"
  sed -i '/^priority:/d' "$f"
  run bash -c "'$AQ' list --json | jq -r '[.slug, .priority] | @tsv'"
  assert_success
  assert_output $'b-high\thigh\na-low\tlow'
  run "$AQ" next --json
  assert_success
  [ "$(jq -r .slug <<<"$output")" = b-high ]
}

@test "list skips an item file with no slug header, names it on stderr and logs it once (ar-5848)" {
  "$AQ" add --project game --slug a-item "a"
  printf 'just some text, no header\n' > "$AGENT_QUEUE_DIR/queued/stray.md"
  run bash -c "'$AQ' list --json 2>'$SANDBOX/err' | jq -r '.slug'"
  assert_success
  assert_output "a-item"
  grep -q "skipping .*stray.md: no slug header" "$SANDBOX/err"
  run bash -c "'$AQ' next --json 2>/dev/null | jq -r .slug"
  assert_success
  assert_output "a-item"
  "$AQ" list --json >/dev/null 2>&1
  [ "$(grep -c 'stray.md' "$AGENT_QUEUE_DIR/headerless.log")" = 1 ]
  # NEGATIVE CONTROL: a file whose header has its slug is listed, and is not logged.
  [ "$(grep -c 'a-item' "$AGENT_QUEUE_DIR/headerless.log")" = 0 ]
}

@test "a header-less file with an unwritable log still lists every valid item, and a done one keeps listing (ar-5848)" {
  "$AQ" add --project game --slug a-item "a"
  "$AQ" add --project game --slug b-item "b"
  printf 'no header\n' > "$AGENT_QUEUE_DIR/queued/00-stray.md"
  mkdir "$AGENT_QUEUE_DIR/headerless.log"
  run bash -c "'$AQ' list --json 2>/dev/null | jq -r '.slug' | sort | tr '\n' ' '"
  assert_success
  assert_output "a-item b-item "
  rmdir "$AGENT_QUEUE_DIR/headerless.log"
  mkdir -p "$AGENT_QUEUE_DIR/done/2026-01-01"
  printf 'status: ok\n' > "$AGENT_QUEUE_DIR/done/2026-01-01/old.md"
  run bash -c "'$AQ' list --json --state done --since 2026-01-01 2>/dev/null | jq -c '.state'"
  assert_output '"done"'
  [ ! -e "$AGENT_QUEUE_DIR/headerless.log" ] || ! grep -q old.md "$AGENT_QUEUE_DIR/headerless.log"
}

@test "list fails, never prints an empty queue, when the queue cannot be read" {
  "$AQ" add --project game --slug a-item "a"
  # The one read every listing goes through (items_json) fails; every other jq is the real one.
  real="$(command -v jq)"
  printf '#!/usr/bin/env bash\n[ "${1:-}" = -Rsc ] && exit 5\nexec %q "$@"\n' "$real" > "$SANDBOX/bin/jq"
  chmod +x "$SANDBOX/bin/jq"
  run "$AQ" list --json
  assert_failure
  assert_output --partial "could not read the queue"
  run "$AQ" list
  assert_failure
  run "$AQ" next
  assert_failure
  assert_output --partial "could not read the queue"
}

@test "a project's #prio, focus or a retired ladder word, reorders no item: urgent, then queued time" {
  "$AQ" add --project app --slug a-app "a"
  "$AQ" add --project app --slug b-app-cleanup --tags cleanup "b"
  "$AQ" add --project game --slug c-game "c"
  "$AQ" add --project app --slug d-app-urgent --priority urgent "d"
  "$AQ" add --project tools --slug e-tools "e"
  # With no #prio set the order is urgent, then queued time.
  run bash -c "'$AQ' list --json | jq -r .slug"
  assert_output $'d-app-urgent\na-app\nb-app-cleanup\nc-game\ne-tools'
  printf 'game\tfocus\napp\tlow\ntools\thigh\n' > "$NOTES_FIXTURE/prios"
  run bash -c "'$AQ' list --json | jq -r .slug"
  # The same order: the queue reads no project tag (a project's share of starts is DISPATCH_PROJECT_SHARE).
  assert_output $'d-app-urgent\na-app\nb-app-cleanup\nc-game\ne-tools'
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = d-app-urgent ]
}

@test "the class mix: inside a bucket the class furthest under its share goes first; urgent stays ahead; a held item adds no count; started items in the window count, running ones too" {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  today="$(date +%F)" old="$(date -d '10 days ago' +%F)"
  # In the window: 4 requested ran, and 1 feature is still running. Out of it, 3 bugs; never started, 10 research.
  for i in 1 2 3 4; do mix_done "$today" "dr$i" human "do thing $i" 1; done
  mkdir -p "$AGENT_QUEUE_DIR/running"
  printf 'slug: df1\nproject: game\npriority: high\nfrom: shepherd\ntype: feat\nqueued: %sT00:00:00Z\nstarted: %sT00:30:00Z\n---\nfeat: running\n' \
    "$today" "$today" > "$AGENT_QUEUE_DIR/running/20261118-000000-df1.md"
  for i in 1 2 3; do mix_done "$old" "db$i" shepherd "fix: old $i" 1; done
  for i in $(seq 1 10); do mix_done "$today" "dz$i" shepherd "research: returned $i"; done
  printf '%s\t%s\tgame\t%s\t1\n' "feat(ui): a feature" feat "a feature" "fix(game): a bug" fix "a bug" \
    "fix(game): a held bug" fix "a held bug" "fix(game): another bug" fix "another bug" \
    "research(game): a question" research "a question" "chore(game): c" chore c \
    "chore(game): urgent cleanup" chore "urgent cleanup" > "$NOTES_FIXTURE/row.parse"
  "$AQ" add --project game --slug r1 "asked by the human"
  "$AQ" add --project game --from shepherd --slug f1 "feat(ui): a feature"
  "$AQ" add --project game --from shepherd --slug b1 "fix(game): a bug"
  legacy h1 "after: r1" --project game --from shepherd "fix(game): a held bug"
  "$AQ" add --project game --from shepherd --slug b2 --tags cleanup "fix(game): another bug"
  "$AQ" add --project game --from shepherd --slug c1 --tags cleanup "chore(game): c"
  "$AQ" add --project game --from shepherd --slug z1 "research(game): a question"
  "$AQ" add --project game --from shepherd --slug u1 --priority urgent --tags cleanup "chore(game): urgent cleanup"
  # One add a second can share a queued time; each gets its own minute, in add order.
  n=0; for s in r1 f1 b1 h1 b2 c1 z1 u1; do n=$((n + 1)); sed -i "s/^queued: .*/queued: ${today}T00:0$n:00Z/" "$(item queued "$s")"; done
  mix_classes false
  run bash -c "'$AQ' list --json --state queued | jq -r .slug"
  assert_success
  # Off: urgent first, then queued time.
  assert_output $'u1\nr1\nf1\nb1\nh1\nb2\nc1\nz1'
  mix_classes true
  run bash -c "'$AQ' list --json --state queued | jq -r .slug"
  assert_success
  # Urgent u1 (a chore) heads its own bucket and carries cleanup to 1/10 into the next. There bug and
  # research start at 0 (the old bugs and the unstarted research do not count): b1, then z1. Bug's held
  # h1 ties requested (4/60 = 1/15) and wins on file order; it adds no count, so b2 goes next (a fix,
  # so bug though fleet-dispatch tags it cleanup). Then r1, and cleanup and feature tie at 0.1 (feature's
  # running item): file order, c1 then f1.
  assert_output $'u1\nb1\nz1\nh1\nb2\nr1\nc1\nf1'
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = u1 ]
  # A window that is not a whole number of days is no mix, never a failed listing.
  jq '.window_days = "7 days"' "$SANDBOX/classes.json" > "$SANDBOX/c2.json" && mv "$SANDBOX/c2.json" "$SANDBOX/classes.json"
  run bash -c "'$AQ' list --json --state queued | jq -r .slug"
  assert_success
  assert_output $'u1\nr1\nf1\nb1\nh1\nb2\nc1\nz1'
}

@test "classes min_live: a class matched by project and under its minimum of live items goes first in its bucket and is marked short; at the minimum, or with none set, the shares decide" {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  today="$(date +%F)"
  mkdir -p "$AGENT_QUEUE_DIR/running" "$AGENT_QUEUE_DIR/waiting"
  printf 'slug: gl1\nproject: game\npriority: high\nfrom: shepherd\nqueued: %sT00:00:00Z\nstarted: %sT00:30:00Z\n---\nrunning\n' "$today" "$today" \
    > "$AGENT_QUEUE_DIR/running/20261118-000000-gl1.md"
  for s in o1 o2; do "$AQ" add --project app --from shepherd --slug "$s" "other $s"; done
  for s in g1 g2; do "$AQ" add --project game --from shepherd --slug "$s" "game $s"; done
  n=0; for s in o1 o2 g1 g2; do n=$((n + 1)); sed -i "s/^queued: .*/queued: ${today}T00:0$n:00Z/" "$(item queued "$s")"; done
  classes() { jq -n --argjson m "$1" '{on: true, window_days: 7, classes: [
    {name: "other", share: 10, default: true},
    {name: "gamework", share: 10, projects: ["game"], min_live: $m}]}' > "$SANDBOX/classes.json"; }
  order() { run bash -c "'$AQ' list --json --state queued | jq -r '[.slug, (.short // false)] | join(\":\")' | paste -sd,"; assert_success; }
  # Negative control: no minimum, the tie goes to the first class in the file.
  classes 0; order
  assert_output 'o1:false,o2:false,g1:false,g2:false'
  # One game item is live and the minimum is 2: gamework is short once, then at its minimum.
  classes 2; order
  assert_output 'g1:true,o1:false,o2:false,g2:false'
  # At the minimum (1 live): no class is short.
  classes 1; order
  assert_output 'o1:false,o2:false,g1:false,g2:false'
  # A waiting item is live too; a review one holds no session.
  mv "$AGENT_QUEUE_DIR/running/20261118-000000-gl1.md" "$AGENT_QUEUE_DIR/waiting/"
  classes 2; order
  assert_output 'g1:true,o1:false,o2:false,g2:false'
  mkdir -p "$AGENT_QUEUE_DIR/review"; mv "$AGENT_QUEUE_DIR/waiting/20261118-000000-gl1.md" "$AGENT_QUEUE_DIR/review/"
  classes 2; order
  assert_output 'g1:true,g2:true,o1:false,o2:false'
  run "$AQ" mix --json
  [ "$(jq -c '.classes[] | select(.name == "gamework") | [.live, .min_live]' <<<"$output")" = '[0,2]' ]
  # A minimum that is not a whole number is no mix, never a failed listing.
  classes 1.5
  run bash -c "'$AQ' list --json --state queued | jq -r .slug | paste -sd,"
  assert_success
  assert_output 'o1,o2,g1,g2'
  run "$AQ" mix
  assert_failure
}

@test "a live classes.<class>.min_live and classes.<class>.share setting lays over classes.json for the mix, the file staying as it was" {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json" SETTINGS_OVERRIDES="$SANDBOX/overrides"
  jq -n '{on: true, window_days: 7, classes: [
    {name: "feature", share: 10, default: true},
    {name: "unity", share: 20, projects: ["unity-core-playground"], min_live: 0}]}' > "$AGENT_QUEUE_CLASSES"
  run "$AQ" mix --json
  assert_success
  assert_equal "$(jq -c '.classes[] | select(.name == "unity") | [.share, .min_live]' <<<"$output")" '[20,0]'
  printf 'classes.unity.min_live|3|0||t\nclasses.unity.share|35|0||t\n' > "$SETTINGS_OVERRIDES"
  run "$AQ" mix --json
  assert_success
  assert_equal "$(jq -c '.classes[] | select(.name == "unity") | [.share, .min_live]' <<<"$output")" '[35,3]'
  assert_equal "$(jq -c '.classes[] | select(.name == "unity") | [.share, .min_live]' "$AGENT_QUEUE_CLASSES")" '[20,0]'
}

# ar-4436: once a cpu hold lifted (2026-11-30), the P1 of a plan (class feature) waited 33m behind 11 starts of
# classes under their min_live, and tripped chain-lag: the mix ranked the next step of started work as fresh intake.
@test "order: a ready urgent or high chain successor goes first in its tier, ahead of a class under its min_live; a held phase, a plain --after follow-up and a low phase keep their place (ar-4436)" {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  today="$(date +%F)"
  jq -n '{on: true, window_days: 7, classes: [
    {name: "gamework", share: 10, projects: ["game"], min_live: 2},
    {name: "other", share: 10, default: true}]}' > "$SANDBOX/classes.json"
  "$AQ" add --project app --slug p0 --priority high "p0" >/dev/null
  "$AQ" move p0 running; "$AQ" move p0 done --status ok
  for s in g1 g2; do "$AQ" add --project game --from shepherd --priority high --slug "$s" "game $s" >/dev/null; done
  legacy f1 "after: p0" --project app --from shepherd --priority high "a plain follow-up of p0"
  legacy ph "after: p0" --project app --from shepherd --priority high "Phase 2 of the plan /plans/x.md: two."
  legacy v1 $'after: p0\ntags: validate' --project app --from shepherd --priority high "review p0"
  legacy lo "after: p0" --project app --from shepherd --priority low "Phase 3 of the plan /plans/y.md: three."
  legacy hp "after: g1" --project app --from shepherd --priority high "Phase 3 of the plan /plans/x.md: three."
  n=0; for s in hp g1 g2 f1 ph v1 lo; do n=$((n + 1)); sed -i "s/^queued: .*/queued: ${today}T00:0$n:00Z/" "$(item queued "$s")"; done
  # The phase and the validate item, both ready, go first in the high tier; gamework, under its min_live, next,
  # then the plain follow-up in its class place. A held phase (hp, behind queued g1) and the low phase keep theirs.
  run bash -c "'$AQ' list --json --state queued | jq -r .slug | paste -sd' '"
  assert_success
  assert_output 'ph v1 g1 g2 hp f1 lo'
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = ph ]
}

@test "the class mix is elastic: lag_places bounds how far the window's history holds a class back, and a class with nothing queued gives its turns to the rest" {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  today="$(date +%F)"
  # Requested ran 30 this week (30/60 = 0.5); bug and feature ran none.
  for i in $(seq 1 30); do mix_done "$today" "dr$i" human "do thing $i" 1; done
  printf '%s\t%s\tgame\t%s\t1\n' "fix(game): bug 1" fix "bug 1" "fix(game): bug 2" fix "bug 2" > "$NOTES_FIXTURE/row.parse"
  "$AQ" add --project game --slug r1 "asked by the human"
  for i in 1 2 3 4 5 6; do "$AQ" add --project game --from shepherd --slug "f$i" "feature $i"; done
  for i in 1 2; do "$AQ" add --project game --from shepherd --slug "b$i" "fix(game): bug $i"; done
  n=0; for s in r1 f1 f2 f3 f4 f5 f6 b1 b2; do n=$((n + 1)); sed -i "s/^queued: .*/queued: ${today}T00:0$n:00Z/" "$(item queued "$s")"; done
  lag() { jq --argjson l "$1" '.on = true | .lag_places = $l | del(.classes[].min_live)' "$REPO_ROOT/.config/fleet-dispatch/classes.json" > "$SANDBOX/classes.json"; }
  order() { "$AQ" list --json --state queued | jq -r .slug | paste -sd' '; }
  # lag 10 over shares summing to 100: requested is cut to 0.1 above the lowest (0), so it waits only
  # for the one feature and two bugs at or under that, and goes 4th.
  lag 10
  run order
  assert_success
  assert_output 'b1 f1 b2 r1 f2 f3 f4 f5 f6'
  # NEGATIVE CONTROL: with no bound, the week's history parks r1 behind five features.
  lag null
  run order
  assert_output 'b1 f1 b2 f2 f3 f4 f5 r1 f6'
  # A lag_places that is not a number is no mix: plain queued time.
  lag '"10"'
  run order
  assert_output 'r1 f1 f2 f3 f4 f5 f6 b1 b2'
  # With no requested item queued, its share goes to the rest by theirs: bug 15 to feature 10.
  rm "$(item queued r1)"
  lag 10
  run order
  assert_output 'b1 f1 b2 f2 f3 f4 f5 f6'
}

@test "mix: each class's starts in the window against its share, runnable counts, and a class with runnable work and no start in starve_days is starved, mix on or off (plan P4)" {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  today="$(date +%F)" five="$(date -d '5 days ago' +%F)"
  # Started in the window: 2 requested today, 1 bug 5 days ago, 1 feature running since today. Never started: 1 research.
  mix_done "$today" dr1 human "do thing 1" 1
  mix_done "$today" dr2 human "do thing 2" 1
  mix_done "$five" db1 shepherd "fix: old bug" 1
  mix_done "$today" dz1 shepherd "research: returned"
  mkdir -p "$AGENT_QUEUE_DIR/running"
  printf 'slug: df1\nproject: game\npriority: high\nfrom: shepherd\ntype: feat\nqueued: %sT00:00:00Z\nstarted: %sT00:30:00Z\n---\nfeat: running\n' \
    "$today" "$today" > "$AGENT_QUEUE_DIR/running/20261118-000000-df1.md"
  printf '%s\t%s\tgame\t%s\t1\n' "feat(ui): a feature" feat "a feature" "fix(game): a bug" fix "a bug" \
    "research(game): a question" research "a question" "chore(game): held" chore held > "$NOTES_FIXTURE/row.parse"
  "$AQ" add --project game --slug r1 "asked by the human"
  "$AQ" add --project game --from shepherd --slug f1 "feat(ui): a feature"
  "$AQ" add --project game --from shepherd --slug b1 "fix(game): a bug"
  "$AQ" add --project game --from shepherd --slug z1 "research(game): a question"
  legacy c1 "after: r1" --project game --from shepherd "chore(game): held"
  mix_classes false
  off="$("$AQ" list --json --state queued | jq -r .slug)"
  run "$AQ" mix --json
  assert_success
  run jq -c '[.on, .starve_days, (.classes[] | [.name, .runnable, .started, .recent, .pct]), .starved]' <<<"$output"
  # The held chore is no runnable cleanup, so cleanup is not starved; bug's only start is 5 days old.
  assert_output '[false,3,["bug",1,1,0,25],["requested",1,2,2,50],["cleanup",0,0,0,0],["unity",0,0,0,0],["trader",0,0,0,0],["research",1,0,0,0],["feature",1,1,1,25],["bug","research"]]'
  run "$AQ" mix
  assert_success
  assert_line 'mix (off): items started in 7d against each class share'
  assert_line 'bug            15%        1    25%         1          0         0'
  assert_line 'starved: bug, research (runnable, none started in 3d)'
  # NEGATIVE CONTROL: a 7-day starve window counts the 5-day-old bug start, and research stays starved.
  jq '.starve_days = 7 | .on = true' "$SANDBOX/classes.json" > "$SANDBOX/c2.json" && mv "$SANDBOX/c2.json" "$SANDBOX/classes.json"
  run bash -c "'$AQ' mix --json | jq -c '[.on, .starved]'"
  assert_output '[true,["research"]]'
  # A starve window longer than the window is refused by mix, but starve_days only steers the watch:
  # the listing keeps the mix's order, which differs from the order with the mix off.
  run bash -c "'$AQ' list --json --state queued | jq -r .slug"
  on="$output"
  [ "$on" != "$off" ] || fail "the mix did not change the order, so the check below proves nothing"
  jq '.starve_days = 10' "$SANDBOX/classes.json" > "$SANDBOX/c2.json" && mv "$SANDBOX/c2.json" "$SANDBOX/classes.json"
  run "$AQ" mix
  assert_failure
  assert_output --partial 'not whole days inside the window'
  run bash -c "'$AQ' list --json --state queued | jq -r .slug"
  assert_success
  assert_output "$on"
}

@test "classes.json: every kind it names is a kinds.json kind, every class has a share, and one is the default" {
  c="$REPO_ROOT/.config/fleet-dispatch/classes.json"
  run jq -r --slurpfile k "$REPO_ROOT/.config/fleet-dispatch/kinds.json" '.classes[].kinds[]? | select(. as $n | $k[0] | has($n) | not)' "$c"
  assert_success
  assert_output ''
  run jq -e '(.classes | all(.share | type == "number")) and (.classes | all(.min_live == null or (.min_live | type == "number" and . == floor))) and ([.classes[] | select(.default == true)] | length == 1) and (.on | type == "boolean")' "$c"
  assert_success
}

@test "a focus project's items take no place ahead of another project's, and nothing is held" {
  "$AQ" add --project app --slug a-app "a"
  "$AQ" add --project app --slug b-app-red --tags red "b"
  "$AQ" add --project app --slug c-app-urgent --priority urgent "c"
  "$AQ" add --project app --slug d-app-high --priority high "d"
  "$AQ" add --project app --slug e-app-req --tags requested "e"
  "$AQ" add --project game --slug f-game-low --priority low "f"
  # With no focus, the low game item goes last; the app's ask goes ahead of its unasked highs (ar-6809).
  run bash -c "'$AQ' list --json | jq -r .slug"
  assert_output $'b-app-red\nc-app-urgent\ne-app-req\na-app\nd-app-high\nf-game-low'
  printf 'game\tfocus\n' > "$NOTES_FIXTURE/prios"
  run bash -c "'$AQ' list --json | jq -r '\"\\(.slug) \\(.hold // \"-\")\"'"
  # On focus, it still goes last: focus turns sprints on and ranks nothing.
  assert_output $'b-app-red -\nc-app-urgent -\ne-app-req -\na-app -\nd-app-high -\nf-game-low -'
  run "$AQ" next --json
  [ "$(jq -r .slug <<<"$output")" = b-app-red ]
}

@test "lag_places: a class with only held items sets no floor for the bound, as it starts nothing" {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  today="$(date +%F)"
  # This week: requested 30 of 60 (0.5), feature 10 of 10 (1.0); research none (0), but its one item is held.
  for i in $(seq 1 30); do mix_done "$today" "dr$i" human "do thing $i" 1; done
  for i in $(seq 1 10); do mix_done "$today" "df$i" shepherd "feature done $i" 1; done
  printf '%s\t%s\tgame\t%s\t1\n' "research(game): held question" research "held question" > "$NOTES_FIXTURE/row.parse"
  "$AQ" add --project game --slug r2 "asked 2"
  "$AQ" add --project game --slug r3 "asked 3"
  "$AQ" add --project game --from shepherd --slug f1 "feature 1"
  legacy z1 "after: r2" --project game --from shepherd "research(game): held question"
  n=0; for s in r2 r3 f1 z1; do n=$((n + 1)); sed -i "s/^queued: .*/queued: ${today}T00:0$n:00Z/" "$(item queued "$s")"; done
  jq '.on = true | .lag_places = 10 | del(.classes[].min_live)' "$REPO_ROOT/.config/fleet-dispatch/classes.json" > "$SANDBOX/classes.json"
  # The floor is requested's 0.5, so feature is cut to 0.6 and both requested items go before it. Had
  # held research's 0 set the floor, both would be cut to 0.1 and f1 would go second.
  run bash -c "'$AQ' list --json --state queued | jq -r .slug | paste -sd' '"
  assert_success
  assert_output 'z1 r2 r3 f1'
}

@test "a listing that holds the mix window counts its own rows for the mix: its queued items come in the order --state queued gives, a done item older than the window adding no count (ar-7706)" {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json"
  today="$(date +%F)" five="$(date -d '5 days ago' +%F)" old="$(date -d '10 days ago' +%F)"
  # In the window: 2 requested and 1 bug started, 1 feature running. Ten days back, outside a 7-day window: 3 bugs.
  mix_done "$today" dr1 human "do thing 1" 1
  mix_done "$today" dr2 human "do thing 2" 1
  mix_done "$five" db1 shepherd "fix: bug" 1
  for i in 1 2 3; do mix_done "$old" "do$i" shepherd "fix: old $i" 1; done
  mkdir -p "$AGENT_QUEUE_DIR/running"
  printf 'slug: df1\nproject: game\npriority: high\nfrom: shepherd\ntype: feat\nqueued: %sT00:00:00Z\nstarted: %sT00:30:00Z\n---\nfeat: running\n' \
    "$today" "$today" > "$AGENT_QUEUE_DIR/running/20261118-000000-df1.md"
  printf '%s\t%s\tgame\t%s\t1\n' "feat(ui): a feature" feat "a feature" "fix(game): a bug" fix "a bug" \
    "fix(game): another bug" fix "another bug" > "$NOTES_FIXTURE/row.parse"
  # The queued items are urgent and the done ones high: a listing orders its done rows through the mix
  # too, and in a later bucket they leave the urgent bucket's order to the window's counts alone.
  "$AQ" add --project game --from shepherd --priority urgent --slug b1 "fix(game): a bug"
  "$AQ" add --project game --from shepherd --priority urgent --slug b2 "fix(game): another bug"
  "$AQ" add --project game --from shepherd --priority urgent --slug r1 "do thing 3"
  "$AQ" add --project game --from shepherd --priority urgent --slug f1 "feat(ui): a feature"
  n=0; for s in b1 b2 r1 f1; do n=$((n + 1)); sed -i "s/^queued: .*/queued: ${today}T00:0$n:00Z/" "$(item queued "$s")"; done
  queued() { "$AQ" list --json --state queued | jq -r .slug | paste -sd' '; }
  listed() { "$AQ" list --json --state all --since "$1" | jq -r 'select(.state == "queued") | .slug' | paste -sd' '; }
  mix_classes true
  in7="$(queued)"
  # NEGATIVE CONTROL: a 14-day window counts the old bugs, so bug falls back; a listing that counted them under a 7-day window would show it.
  jq '.window_days = 14' "$SANDBOX/classes.json" > "$SANDBOX/c2.json" && mv "$SANDBOX/c2.json" "$SANDBOX/classes.json"
  in14="$(queued)"
  [ "$in7" != "$in14" ] || fail "the old bugs did not change the order, so the checks below prove nothing"
  assert_equal "$(listed 14d)" "$in14"
  mix_classes true
  # Listings past the window (12d) and to its first day (7d) count the window alone; one short of it (3d) reads done/ as --state queued does.
  assert_equal "$(listed 12d)" "$in7"
  assert_equal "$(listed 7d)" "$in7"
  assert_equal "$(listed 3d)" "$in7"
}

@test "ar-9164: the mix keeps each done day's counts in a cache file: a cold, a warm and an uncached listing give one order, and an item moved into or out of a kept day is counted" {
  export AGENT_QUEUE_CLASSES="$SANDBOX/classes.json" AGENT_QUEUE_MIX_CACHE="$SANDBOX/mix-cache"
  two="$(date -d '2 days ago' +%F)" five="$(date -d '5 days ago' +%F)" old="$(date -d '10 days ago' +%F)"
  # In the window: 1 requested on day two, 3 bugs on day five, 1 feature running. Bug is at 3/15 of its share, feature at 1/10.
  mix_done "$two" dr1 human "do thing 1" 1
  for i in 1 2 3; do mix_done "$five" "db$i" shepherd "fix: bug $i" 1; done
  mkdir -p "$AGENT_QUEUE_DIR/running"
  printf 'slug: df1\nproject: game\npriority: high\nfrom: shepherd\ntype: feat\nqueued: %sT00:00:00Z\nstarted: %sT00:30:00Z\n---\nfeat: running\n' \
    "$two" "$two" > "$AGENT_QUEUE_DIR/running/20261118-000000-df1.md"
  printf '%s\t%s\tgame\t%s\t1\n' "feat(ui): a feature" feat "a feature" "fix(game): a bug" fix "a bug" > "$NOTES_FIXTURE/row.parse"
  "$AQ" add --project game --from shepherd --priority urgent --slug b1 "fix(game): a bug"
  "$AQ" add --project game --from shepherd --priority urgent --slug f1 "feat(ui): a feature"
  mix_classes true
  queued() { "$AQ" list --json --state queued | jq -r .slug | paste -sd' '; }
  live() { AGENT_QUEUE_MIX_CACHE='' queued; }
  # A day changed in the last second is never kept; these were written just now, so they are aged first.
  age() { touch -d '1 hour ago' "$AGENT_QUEUE_DIR/done/$two" "$AGENT_QUEUE_DIR/done/$five"; }
  kept() { sed -n 3p "$AGENT_QUEUE_MIX_CACHE/${AGENT_QUEUE_DIR//\//_}/$1"; }
  age
  assert_equal "$(live)" 'f1 b1'
  [ ! -e "$AGENT_QUEUE_MIX_CACHE" ] || fail "an uncached listing wrote the cache"
  assert_equal "$(queued)" 'f1 b1'
  assert_equal "$(kept "$five")" '{"bug":3}'
  assert_equal "$(kept "$two")" '{"requested":1}'
  assert_equal "$(queued)" 'f1 b1'
  # NEGATIVE CONTROL: a warm listing reads the kept counts, so a kept file that says no bug started puts the bug first.
  f="$AGENT_QUEUE_MIX_CACHE/${AGENT_QUEUE_DIR//\//_}/$five"
  sed -i '3s/.*/{"bug":0}/' "$f"
  assert_equal "$(queued)" 'b1 f1'
  rm "$f"
  assert_equal "$(queued)" 'f1 b1'
  # A kept file whose counts line is not a flat object of counts, or that holds another class config, is read live and rewritten.
  sed -i '3s/.*/{"bug":/' "$f"
  assert_equal "$(queued)" 'f1 b1'
  assert_equal "$(kept "$five")" '{"bug":3}'
  sed -i '2s/.*/{}/;3s/.*/{"bug":0}/' "$f"
  assert_equal "$(queued)" 'f1 b1'
  assert_equal "$(kept "$five")" '{"bug":3}'
  # Into a kept day: two more features finish on day two, feature is at 3/10 and goes after bug.
  for i in 2 3; do mix_done "$two" "dfd$i" shepherd "feat: done $i" 1; done
  assert_equal "$(live)" 'b1 f1'
  # A day changed in the last second (here a minute ahead, so a slow run cannot age it) is counted and not kept.
  touch -d '1 minute' "$AGENT_QUEUE_DIR/done/$two"
  assert_equal "$(queued)" 'b1 f1'
  assert_equal "$(kept "$two")" '{"requested":1}'
  age
  assert_equal "$(queued)" 'b1 f1'
  assert_equal "$(kept "$two")" '{"feature":2,"requested":1}'
  # Out of a kept day: both move to a day before the window, and feature leads again.
  mkdir -p "$AGENT_QUEUE_DIR/done/$old"
  mv "$AGENT_QUEUE_DIR/done/$two"/x-dfd*.md "$AGENT_QUEUE_DIR/done/$old/"
  assert_equal "$(live)" 'f1 b1'
  assert_equal "$(queued)" 'f1 b1'
  # A day that left the window, and a temp file of one, are removed.
  touch "${f%/*}/$old" "${f%/*}/.$old.abc123"
  assert_equal "$(queued)" 'f1 b1'
  [ ! -e "${f%/*}/$old" ] && [ ! -e "${f%/*}/.$old.abc123" ] || fail "an old day's cache files were kept"
}

@test "a done item whose after: closed before --since still gets that finish as its ready time: the done index reads the slugs a listed item waits on (ar-7521, ar-7706)" {
  yday="$(date -d '1 day ago' +%F)" old="$(date -d '20 days ago' +%F)"
  mkdir -p "$AGENT_QUEUE_DIR/done/$yday" "$AGENT_QUEUE_DIR/done/$old"
  printf 'slug: second\nproject: game\nafter: first\nqueued: %sT00:00:00Z\nstarted: %sT00:00:00Z\nstatus: ok\nfinished: %sT01:00:00Z\n---\nsecond\n' \
    "$old" "$yday" "$yday" > "$AGENT_QUEUE_DIR/done/$yday/${yday//-/}-010000-second.md"
  ready() { "$AQ" list --json --state all --since 3d | jq -r 'select(.slug == "second") | .ready'; }
  # NEGATIVE CONTROL: with no record of first, second is ready when it was queued.
  assert_equal "$(ready)" "${old}T00:00:00Z"
  printf 'slug: first\nproject: game\nstatus: ok\nfinished: %sT05:00:00Z\n---\nfirst\n' "$old" > "$AGENT_QUEUE_DIR/done/$old/${old//-/}-050000-first.md"
  assert_equal "$(ready)" "${old}T05:00:00Z"
}

@test "ar-4349: a session's urgent plan queues at high; the human's own add, a red plan and dispatch's promote keep urgent" {
  story_notes; echo 1 > "$NOTES_FIXTURE/story.seq"
  printf '## Phases\n\n- [ ] P1 One (independent)\n- [ ] P2 Two (independent)\n' > "$SANDBOX/u.md"
  CLAUDE_CODE_SESSION_ID=sid-a AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/u.md" --project level --priority urgent --slug sess
  assert_success
  assert_output --partial "a session's plan queues at high at most"
  [ "$(field "$(item queued sess-p1)" priority)" = high ]
  [ "$(field "$(item queued sess-p2)" priority)" = high ]
  cp "$SANDBOX/u.md" "$SANDBOX/r.md"; cp "$SANDBOX/u.md" "$SANDBOX/h.md"
  AGENT_QUEUE_ITEM=u1 AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/r.md" --project level --priority urgent --tags red --slug red
  assert_success
  [ "$(field "$(item queued red-p1)" priority)" = urgent ]
  cp "$SANDBOX/u.md" "$SANDBOX/b.md"
  AGENT_QUEUE_ITEM=u1 AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/b.md" --project level --priority urgent --from board:level:lv-9 --slug promo
  assert_success
  [ "$(field "$(item queued promo-p1)" priority)" = urgent ]
  # NEGATIVE CONTROL: the same urgent plan with no session around it (the human's own) keeps urgent on every phase.
  AGENT_QUEUE_START=0 run "$AQ" add --plan "$SANDBOX/h.md" --project level --priority urgent --slug hand
  assert_success
  refute_output --partial "queues at high at most"
  [ "$(field "$(item queued hand-p1)" priority)" = urgent ]
  [ "$(field "$(item queued hand-p2)" priority)" = urgent ]
}

@test "ar-3011: the queue ranks an item by its open board row's priority; a red keeps its own, a cleanup item on a #low row ranks high" {
  story_notes
  row_item retagged-down level:lv-1 high
  row_item retagged-up level:lv-2 low
  row_item red level:lv-3 low "red cause:x"
  row_item cleanup level:lv-4 high cleanup
  row_item gone level:lv-5 high
  jq -n '{rows: [{project: "level", id: "lv-1", state: "open", priority: "low"},
                 {project: "level", id: "lv-2", state: "doing", priority: "urgent"},
                 {project: "level", id: "lv-3", state: "open", priority: "low"},
                 {project: "level", id: "lv-4", state: "open", priority: "low"}]}' > "$NOTES_FIXTURE/board.json"
  run bash -c "'$AQ' list --json | jq -r '\"\(.slug) \(.priority)\"'"
  assert_success
  # The red goes first at its own low; lv-5 is on no open row, so it keeps its own high.
  assert_output $'red low\nretagged-up urgent\ncleanup high\ngone high\nretagged-down low'
  [ "$("$AQ" next --json | jq -r .slug)" = red ]
  # A real board (4,700 rows on 11-21) is past the argument limit as a whole map: only the rows items
  # work are bound, so the order still reads them.
  jq --argjson n 9000 '.rows += [range($n) | {project: "level", id: "lv-x\(.)", state: "open", priority: "high"}]' \
    "$NOTES_FIXTURE/board.json" > "$NOTES_FIXTURE/big.json" && mv "$NOTES_FIXTURE/big.json" "$NOTES_FIXTURE/board.json"
  run bash -c "'$AQ' list --json | jq -r '\"\(.slug) \(.priority)\"'"
  assert_success
  assert_output $'red low\nretagged-up urgent\ncleanup high\ngone high\nretagged-down low'
  # An item on a row by its from: board: alone, and a waiting one, rank by their rows among the 9,000.
  row_item boarded level:lv-x5 low
  sed -i -e '/^row: /d' -e 's/^from: session$/from: board:level:lv-x5/' "$(item queued boarded)"
  row_item parked level:lv-2 low
  mkdir -p "$AGENT_QUEUE_DIR/waiting" && mv "$(item queued parked)" "$AGENT_QUEUE_DIR/waiting/"
  run bash -c "'$AQ' list --json | jq -r 'select(.slug == \"boarded\" or .slug == \"parked\") | \"\(.slug) \(.priority)\"' | sort"
  assert_output $'boarded high\nparked urgent'
  rm "$(item queued boarded)" "$AGENT_QUEUE_DIR"/waiting/*parked.md
  # NEGATIVE CONTROL: a board notes cannot read ranks every item by its own line, as before.
  rm "$NOTES_FIXTURE/board.json"
  run bash -c "'$AQ' list --json | jq -r '\"\(.slug) \(.priority)\"'"
  assert_output $'red low\nretagged-down high\ncleanup high\ngone high\nretagged-up low'
}

@test "ar-4885: an item on a #normal row takes the row's normal, the queue's own word for it" {
  story_notes
  row_item on-normal level:lv-1 low
  jq -n '{rows: [{project: "level", id: "lv-1", state: "open", priority: "normal"}]}' > "$NOTES_FIXTURE/board.json"
  run bash -c "'$AQ' list --json | jq -r '\"\(.slug) \(.priority)\"'"
  assert_success
  # NEGATIVE CONTROL: the item's own low is not what it reads; the row's normal is, no longer mapped to high.
  assert_output 'on-normal normal'
}

@test "ar-3011: bump and set priority= write the item's row, which the order reads; an item with no row writes none" {
  story_notes
  row_item rowed level:lv-1 high
  "$AQ" add --project game --slug plain "plain" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" bump rowed urgent
  assert_success
  run grep -c -- '--profile bnb ptask level --owner agent tag --add urgent lv-1' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run "$AQ" set rowed priority=low
  assert_success
  grep -q -- 'ptask level --owner agent tag --add low lv-1' "$NOTES_FIXTURE/calls.log"
  [ "$(field "$(item queued rowed)" priority)" = low ]
  run "$AQ" set rowed priority=soon
  assert_failure
  assert_output --partial "urgent, high, normal or low"
  # NEGATIVE CONTROL: an item with no row has only its own line to change.
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" bump plain low >/dev/null
  run grep -c ' tag ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "ar-3011: the human's add that links a filed row gives it the --priority it names; one with no --priority, or a session's, leaves the row's" {
  story_notes
  run "$AQ" add --running --project level --row lv-7 --priority urgent --slug linked "work lv-7"
  assert_success
  grep -q -- 'ptask level --owner agent tag --add urgent lv-7' "$NOTES_FIXTURE/calls.log"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --row lv-8 --running --slug mine "work lv-8"
  assert_success
  # NEGATIVE CONTROL: a session's add names a priority every time, so its low never demotes the row.
  CLAUDE_CODE_SESSION_ID=sid-a AGENT_QUEUE_START=0 run "$AQ" add --running --project level --row lv-9 --priority low --slug sess "work lv-9"
  assert_success
  run grep -c ' tag ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}
