#!/usr/bin/env bats
# agent-queue add: the defaults, the refusals, one live item per cause, PR and plan phase, a repeat add and a board row.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 16 (split from the old agent_queue.bats and agent_queue_part2.bats, pro rata to their measured seconds)

load 'common'

@test "add writes one queued item with the defaults and the task as typed" {
  run "$AQ" add --project game "Menu: pick sides" "and add people"
  assert_success
  assert_output --partial "queued menu-pick-sides-and-add-people"
  f="$(item queued menu-pick-sides-and-add-people)"
  [ "$(field "$f" mode)" = oneshot ]
  [ "$(field "$f" priority)" = high ]
  [ "$(field "$f" from)" = human ]
  [ "$(field "$f" agent)" = claude ]
  [[ "$(field "$f" queued)" =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z$ ]]
  run awk 'f { print } $0 == "---" { f = 1 }' "$f"
  assert_output "Menu: pick sides and add people"
}

@test "add drops a row's own item: detail line from a promote's brief only, never from another add's task" {
  run "$AQ" add --project game --slug promoted --from board:game:g-9 $'Paint it.\nitem: old-item'
  assert_success
  run awk 'f { print } $0 == "---" { f = 1 }' "$(item queued promoted)"
  assert_output "Paint it."
  # Negative control: a human's add keeps the line, since it is the task's own text.
  run "$AQ" add --project game --slug typed $'Paint it.\nitem: old-item'
  assert_success
  run awk 'f { print } $0 == "---" { f = 1 }' "$(item queued typed)"
  assert_output $'Paint it.\nitem: old-item'
}

@test "a work machine queues nothing: plain and --plan adds are refused, --running and a plan --check pass" {
  jq '. + {clients: {acme: {profile: "acmework"}}}' "$AGENT_QUEUE_PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$AGENT_QUEUE_PROJECT_MAP"
  printf '# P\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/plan.md"
  export PROJECT_MACHINE_PROFILE=acmework
  run "$AQ" add --project game --slug work-plain "plain"
  assert_failure
  assert_output --partial "this is a work machine (acmework)"
  run "$AQ" add --project game --plan "$SANDBOX/plan.md"
  assert_failure
  assert_output --partial "this is a work machine"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ]
  run "$AQ" add --project game --plan "$SANDBOX/plan.md" --check
  assert_success
  refute_output --partial "this is a work machine"
  run "$AQ" add --running --project game --session hub:game-agent-1 --slug work-own "own work"
  assert_success
  # Negative control: the personal profile, same map, queues as before.
  PROJECT_MACHINE_PROFILE=personal run "$AQ" add --project game --slug home-plain "plain"
  assert_success
  assert_output --partial "queued home-plain"
}

@test "a client's work project is refused on any other machine: plain and --plan adds, by name or from its checkout (ar-6083)" {
  jq '. + {clients: {acme: {profile: "acmework"}}} | .trackers.game = ((.trackers.game // {}) + {client: "acme"})' "$AGENT_QUEUE_PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$AGENT_QUEUE_PROJECT_MAP"
  printf '# P\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/plan.md"
  export PROJECT_MACHINE_PROFILE=personal
  run "$AQ" add --project game --slug client-plain "plain"
  assert_failure
  assert_output --partial "game is a client's work project, hidden on this machine (personal)"
  run "$AQ" add --project game --plan "$SANDBOX/plan.md"
  assert_failure
  assert_output --partial "client's work project"
  run bash -c 'cd "$1" && "$2" add --slug client-cwd "from its checkout"' _ "$REPO" "$AQ"
  assert_failure
  assert_output --partial "client's work project"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ]
  run "$AQ" add --running --project game --session hub:game-agent-1 --slug client-own "own work"
  assert_success
  # set cannot move an item into the client's project either.
  PROJECT_MACHINE_PROFILE=personal "$AQ" add --project app --slug own-app "app work"
  run "$AQ" set own-app project=game
  assert_failure
  assert_output --partial "client's work project"
  # Negative control: the same project with no client queues as before.
  jq 'del(.trackers.game.client)' "$AGENT_QUEUE_PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$AGENT_QUEUE_PROJECT_MAP"
  run "$AQ" add --project game --slug home-plain "plain"
  assert_success
  assert_output --partial "queued home-plain"
}

@test "add sets weight: light by default, heavy for a Unity checkout or a plan item, and --weight wins" {
  "$AQ" add --project game --slug plain "plain"
  [ "$(field "$(item queued plain)" weight)" = light ]
  "$AQ" add --project game --mode plan --slug planned "planned"
  [ "$(field "$(item queued planned)" weight)" = heavy ]
  "$AQ" add --project game --weight heavy --slug forced "forced"
  [ "$(field "$(item queued forced)" weight)" = heavy ]
  mkdir -p "$REPO/ProjectSettings" && : > "$REPO/ProjectSettings/ProjectVersion.txt"
  "$AQ" add --project game --slug unity "unity"
  [ "$(field "$(item queued unity)" weight)" = heavy ]
  "$AQ" add --project game --weight light --slug unity-light "unity light"
  [ "$(field "$(item queued unity-light)" weight)" = light ]
  run "$AQ" add --project game --weight huge "huge"
  assert_failure
  assert_output --partial "--weight is heavy or light, not huge"
}

@test "list --json gives an item with no weight line the derived weight" {
  "$AQ" add --project game --slug old "old"
  sed -i '/^weight:/d' "$(item queued old)"
  [ "$(jq -r .weight <<<"$("$AQ" show old --json)")" = light ]
  mkdir -p "$REPO/ProjectSettings" && : > "$REPO/ProjectSettings/ProjectVersion.txt"
  [ "$(jq -r .weight <<<"$("$AQ" show old --json)")" = heavy ]
}

@test "list and show read a hand-edited header the way fm_get does" {
  # The listing reads headers in awk (queue_index, item_recs), the verbs in fm_get: a hold and a
  # weight take a key's first line, with or without a space after the colon.
  mkdir -p "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/done/2026-11-07"
  printf 'slug: a\nproject: game\npriority: high\nqueued: 2026-11-07T01:00:00Z\nafter:gone\nafter: b\n:odd\n::x\n---\ntask a\n\nmore\n\n' \
    > "$AGENT_QUEUE_DIR/queued/20261107-010000-a.md"
  printf 'slug: b\nproject: game\npriority: high\nfinished: 2026-11-07T02:00:00Z\nstatus: ok\nweight: heavy\nweight: light\n---\ntask b\n' \
    > "$AGENT_QUEUE_DIR/done/2026-11-07/20261107-000000-b.md"
  a="$("$AQ" show a --json)"
  [ "$(jq -r .hold <<<"$a")" = "after gone" ]
  [ "$(jq -r .task <<<"$a")" = $'task a\n\nmore' ]
  [ "$(jq -r .weight <<<"$a")" = light ]
  [ "$(jq -r '.[":odd"] // .[""] // "none"' <<<"$a")" = none ]
  [ "$(jq -r .weight <<<"$("$AQ" show b --json)")" = heavy ]
  run "$AQ" list --json --state all --date 2026-11-07
  assert_success
  [ "$(jq -c 'select(.slug == "a")' <<<"$output")" = "$a" ]
}

@test "show and list give an item the same hold, ready and derived weight" {
  # show reads one item (item_json), a listing the whole queue's index (items_json).
  mkdir -p "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/done/2026-11-07"
  hdr='project: game\npriority: high\nqueued: 2026-11-07T01:00:00Z\n'
  printf "slug: b\n${hdr}finished: 2026-11-07T02:00:00Z\nstatus: ok\nweight: light\n---\nb\n" \
    > "$AGENT_QUEUE_DIR/done/2026-11-07/20261107-000000-b.md"
  printf "slug: c\n${hdr}after: b\nweight: light\n---\nc\n" > "$AGENT_QUEUE_DIR/queued/20261107-010000-c.md"
  printf "slug: n\n${hdr}tags: at:23:59\nweight: light\n---\nn\n" > "$AGENT_QUEUE_DIR/queued/20261107-010001-n.md"
  printf "slug: p\n${hdr}mode: plan\n---\np\n" > "$AGENT_QUEUE_DIR/queued/20261107-010002-p.md"
  printf "slug: q\n${hdr}phases: one two\n---\nq\n" > "$AGENT_QUEUE_DIR/queued/20261107-010003-q.md"
  export AGENT_QUEUE_NOW=12:00
  # Fixtures add as dispatch's pull; the board-only tests unset it to be an agent or a filer.
  export AGENT_CALLER_FAKE='{"kind":"dispatch"}'
  list="$("$AQ" list --json --state all --date 2026-11-07)"
  for s in b c n p q; do
    [ "$(jq -c --arg s "$s" 'select(.slug == $s)' <<<"$list")" = "$("$AQ" show "$s" --json)" ]
  done
  c="$("$AQ" show c --json)"
  [ "$(jq -r '.hold // "none"' <<<"$c")" = none ]
  [ "$(jq -r .ready <<<"$c")" = 2026-11-07T02:00:00Z ]
  [ "$(jq -r .hold <<<"$("$AQ" show n --json)")" = at:23:59 ]
  [ "$(jq -r .weight <<<"$("$AQ" show p --json)")" = heavy ]
  [ "$(jq -r .weight <<<"$("$AQ" show q --json)")" = heavy ]
}

@test "add reads a multi-line task from stdin" {
  printf 'Line one\nline two\n' | "$AQ" add --project game --slug two-lines
  run awk 'f { print } $0 == "---" { f = 1 }' "$(item queued two-lines)"
  assert_output $'Line one\nline two'
}

@test "add takes the project from the repo it runs in" {
  cd "$REPO"
  run "$AQ" add --slug here "do it"
  assert_success
  [ "$(field "$(item queued here)" project)" = game ]
}

@test "add refuses what it cannot run" {
  run "$AQ" add --project nope "x"
  assert_failure; assert_output --partial "unknown project: nope"
  run "$AQ" add --project game --priority asap "x"
  assert_failure; assert_output --partial "--priority"
  run "$AQ" add --project game --mode yolo "x"
  assert_failure; assert_output --partial "--mode"
  run "$AQ" add --project game --from robot "x"
  assert_failure; assert_output --partial "--from"
  run "$AQ" add --project game --tags "at:25:00" "x"
  assert_failure; assert_output --partial "at:HH:MM"
  run "$AQ" add --project game --after ghost "x"
  assert_failure; assert_output --partial "no item has that slug"
  run "$AQ" add --project game < /dev/null
  assert_failure; assert_output --partial "no task"
  [ ! -d "$AGENT_QUEUE_DIR/queued" ] || [ -z "$(ls "$AGENT_QUEUE_DIR/queued")" ]
}

@test "another spelling is filed as its project, and a slug cannot be active twice" {
  run "$AQ" add --project g2 --slug dup "x"
  assert_success
  [ "$(field "$(item queued dup)" project)" = game ]
  run "$AQ" add --project game --slug dup "y"
  assert_failure; assert_output --partial "already in the queue: dup"
}

@test "one live item per cause: a second add with its cause: is refused and names the owner, until the owner closes" {
  run "$AQ" add --project game --slug red-a --tags "red cause:abc12345" "x"
  assert_success
  run "$AQ" add --project game --running --slug red-b --tags "#size/s cause:abc12345" "y"
  assert_failure
  assert_output --partial "cause:abc12345 is already owned by red-a"
  ! compgen -G "$AGENT_QUEUE_DIR/*/*red-b*"
  # a cause that only starts like this one is another cause
  run "$AQ" add --project game --slug red-c --tags "red cause:abc1" "z"
  assert_success
  run "$AQ" move red-a done --status cancelled
  assert_success
  run "$AQ" add --project game --slug red-b --tags "red cause:abc12345" "y"
  assert_success
  # set and reopen check it too; an item's own tags are not a second owner
  run "$AQ" set red-c tags="red cause:abc12345"
  assert_failure
  assert_output --partial "cause:abc12345 is already owned by red-b"
  run "$AQ" set red-b tags="red #size/s cause:abc12345"
  assert_success
  run "$AQ" reopen red-a
  assert_failure
  assert_output --partial "cause:abc12345 is already owned by red-b"
  [ -z "$(item running red-a)" ]
}

@test "at the cap a red add whose cause: is owned returns nothing before it is refused" {
  "$AQ" add --project game --from shepherd --slug a "a" >/dev/null
  "$AQ" set a row=game:gm-a >/dev/null
  pulled a
  "$AQ" add --project game --from shepherd --tags "red cause:c0ffee12" --slug r1 "r1" >/dev/null
  export AGENT_QUEUE_CAP=2
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority high --tags "red cause:c0ffee12" --slug r2 "r2"
  assert_failure
  assert_output --partial "cause:c0ffee12 is already owned by r1"
  refute_output --partial "returned a"
  [ -n "$(item queued a)" ] || fail "a refused add returned a"
  # negative control: another cause makes room as before
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" add --project game --priority high --tags "red cause:0ther123" --slug r3 "r3"
  assert_success
  assert_output --partial "returned a to its board row"
}

@test "the phases of one plan share its cause:, and an item outside the plan is refused" {
  story_notes
  printf '%s\n' '## Phases' '- [ ] P1 one' '- [ ] P2 two' > "$SANDBOX/rc.md"
  run env AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/rc.md" --project level --slug rc --tags "red cause:feed1234"
  assert_success
  assert_line --partial "queued rc-p2 -> "
  [[ " $(field "$(item queued rc-p2)" tags) " == *" cause:feed1234 "* ]] || fail "rc-p2 lost the plan's cause:"
  run "$AQ" add --project level --slug other --tags "red cause:feed1234" "other"
  assert_failure
  assert_output --partial "cause:feed1234 is already owned by rc-p1"
}

# ar-3645: live_owner is the one owner check; cause (above), row, area, plan and pr all read the queue through it.
@test "one live item per PR: a second add naming it is refused and names the owner; another PR, a validate item and a set pr= pass" {
  run "$AQ" add --project game --slug land-a --pr o/game#7 "land PR 7"
  assert_success
  assert_equal "$(field "$(item queued land-a)" pr)" o/game#7
  run "$AQ" add --project game --slug land-b --pr o/game#7 "check PR 7"
  assert_failure
  assert_output --partial "o/game#7 is already recorded by land-a"
  ! compgen -G "$AGENT_QUEUE_DIR/*/*land-b*"
  # negative control: a different PR, and the same PR in another repo, are other work
  run "$AQ" add --project game --slug land-c --pr o/game#8 "land PR 8"
  assert_success
  run "$AQ" add --project game --slug land-d --pr o/app#7 "land app PR 7"
  assert_success
  # a validate item reviews its author's PR, so it neither owns nor is refused
  run "$AQ" add --project game --slug val-a --tags validate --pr o/game#7 "review PR 7"
  assert_success
  # recording a PR by set is bookkeeping (agent-land, reap), never refused, even where another item lists it
  "$AQ" add --project game --slug other "other work" >/dev/null
  run "$AQ" set other pr=o/game#7
  assert_success
  # a closed owner frees the PR for a new add
  run "$AQ" move land-c done --status cancelled
  assert_success
  run "$AQ" add --project game --slug land-e --pr o/game#8 "land PR 8 again"
  assert_success
}

@test "one live item per plan phase: a twin under another slug is refused by add and by set, another phase and plan pass" {
  story_notes
  # a plan path with no space: the task text names it unquoted, and the sandbox path has one
  PD="$BATS_TEST_TMPDIR"
  printf '%s\n' '## Phases' '- [ ] P1 one' '- [ ] P2 two' > "$PD/own.md"
  printf '%s\n' '## Phases' '- [ ] P1 one' > "$PD/else.md"
  run env AGENT_QUEUE_START=0 "$AQ" add --plan "$PD/own.md" --project level --slug own
  assert_success
  assert_equal "$(field "$(item queued own-p1)" phases)" 1
  run "$AQ" add --project level --slug twin "P1 of $PD/own.md: again"
  assert_failure
  assert_output --partial "phase 1 of $PD/own.md is already held by own-p1"
  ! compgen -G "$AGENT_QUEUE_DIR/*/*-twin.md"
  run "$AQ" add --project level --slug twin2 "Plan: $PD/own.md phase 1 under a new name"
  assert_failure
  assert_output --partial "already held by own-p1"
  "$AQ" add --project level --slug claimer "a session taking on plan work" >/dev/null
  run "$AQ" set claimer plan="$PD/own.md" phases=1
  assert_failure
  assert_output --partial "phase 1 of $PD/own.md is already held by own-p1"
  # negative control: another phase of the plan, and the same phase of another plan, are other work
  run "$AQ" set claimer plan="$PD/else.md" phases=1
  assert_success
  run "$AQ" add --project level --slug p3 "P3 of $PD/own.md: three"
  assert_success
  # the holder's own claim, and a closed holder, free nothing wrongly and nothing falsely
  run "$AQ" set own-p1 phases=1
  assert_success
  run "$AQ" move own-p1 done --status cancelled
  assert_success
  run "$AQ" add --project level --slug twin "P1 of $PD/own.md: again"
  assert_success
}

@test "add refuses a slug that finished ok unless --repeat; a failed or cancelled one is a retry" {
  "$AQ" add --project game --slug landed "x" >/dev/null
  "$AQ" move landed done --status ok >/dev/null
  run "$AQ" add --project game --slug landed "x again"
  assert_failure 4
  assert_output --partial "landed already finished ok ("
  assert_output --partial "pass --repeat to queue it again as new work"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "a finished slug was queued again"
  # negative control: a repeat is new work under the same slug, and a failed one re-queues as is
  run "$AQ" add --project game --slug landed --repeat "tonight's pass"
  assert_success
  "$AQ" add --project game --slug broke "y" >/dev/null
  "$AQ" move broke done --status failed >/dev/null
  run "$AQ" add --project game --slug broke "y, retried"
  assert_success
}

@test "add from a board row: the row's newest item decides, and a reopen after an ok one is new work (ar-6517)" {
  story_notes
  "$AQ" add --project game --from board:game:g-1 --slug g-1 "x" >/dev/null
  "$AQ" move g-1 done --status ok >/dev/null
  run "$AQ" add --project game --from board:game:g-1 --slug g-1 "x"
  assert_failure 4
  assert_output --partial "g-1 already finished ok ("
  # a reopen before that item finished is its own work, and a log it cannot read refuses, as before
  printf '{"ts":"%s","action":"reopened"}\n' "$(date -d '-1 day' -Iseconds)" > "$NOTES_FIXTURE/reopened.jsonl"
  run "$AQ" add --project game --from board:game:g-1 --slug g-1 "x"
  assert_failure 4
  printf '{"ts":"%s","action":"reopened"}\n' "$(date -d '+1 min' -Iseconds)" >> "$NOTES_FIXTURE/reopened.jsonl"
  touch "$NOTES_FIXTURE/log.rc"
  run "$AQ" add --project game --from board:game:g-1 --slug g-1 "x"
  assert_failure 4
  # triage reopened the row after the ok close: new work, on the slug and on the row
  rm "$NOTES_FIXTURE/log.rc"
  run "$AQ" add --project game --from board:game:g-1 --slug g-1 "x"
  assert_success
  # a row whose newest item was returned (cancelled) passes, whatever an older item on it did
  rm "$NOTES_FIXTURE/reopened.jsonl"   # the stub answers every row with it
  "$AQ" add --project game --from board:game:g-2 --slug g-2 "y" >/dev/null
  "$AQ" move g-2 done --status ok >/dev/null
  run "$AQ" add --project game --from board:game:g-2 --slug third-g-2 "y"
  assert_failure 4
  assert_output --partial "game:g-2 already finished ok on its own item g-2 ("
  "$AQ" add --project game --from board:game:g-2 --slug other-g-2 --repeat "y" >/dev/null
  "$AQ" move other-g-2 done --status cancelled >/dev/null
  run "$AQ" add --project game --from board:game:g-2 --slug third-g-2 "y"
  assert_success
}

@test "reclose closes a row whose newest item closed ok with no PR, the item as proof; a PR, a reopen or a later failed item does not (ar-6517)" {
  story_notes
  "$AQ" add --project game --from board:game:g-1 --slug g-1 "x" >/dev/null
  touch "$NOTES_FIXTURE/done.rc"   # the move's own close is lost, as on a worker whose notes did not sync
  "$AQ" move g-1 done --status ok >/dev/null 2>&1
  rm "$NOTES_FIXTURE/done.rc"
  : > "$NOTES_FIXTURE/calls.log"
  printf '{"ts":"%s","action":"reopened"}\n' "$(date -d '+1 min' -Iseconds)" > "$NOTES_FIXTURE/reopened.jsonl"
  run "$AQ" reclose game:g-1
  assert_failure 1
  touch "$NOTES_FIXTURE/log.rc"
  run "$AQ" reclose game:g-1
  assert_failure 2
  rm "$NOTES_FIXTURE/log.rc" "$NOTES_FIXTURE/reopened.jsonl"
  ! grep -q ' done ' "$NOTES_FIXTURE/calls.log" || fail "a reopened or unread row was closed"
  run "$AQ" reclose game:g-1
  assert_success
  assert_output "g-1: board row g-1 closed"
  grep -qF -- '--agent done g-1 --proof item:g-1' "$NOTES_FIXTURE/calls.log" || fail "not closed on the item"
  # negative controls: an item with a PR waits for its merge, and a later failed item is a retry
  "$AQ" add --project game --from board:game:g-2 --slug g-2 "y" >/dev/null
  "$AQ" move g-2 done --status ok >/dev/null
  "$AQ" set g-2 pr=o/game#5 >/dev/null
  run "$AQ" reclose game:g-2
  assert_failure 1
  "$AQ" add --project game --from board:game:g-3 --slug g-3 "z" >/dev/null
  "$AQ" move g-3 done --status ok >/dev/null
  "$AQ" add --project game --from board:game:g-3 --slug g-3 --repeat "z" >/dev/null
  "$AQ" move g-3 done --status failed >/dev/null
  run "$AQ" reclose game:g-3
  assert_failure 1
}

@test "a slug cut from the task's words is refused only for the same words: a 40-character twin is other work" {
  t="fix(queue): one long subject line that runs past forty characters"
  "$AQ" add --project game "$t" >/dev/null
  s="$(field "$(ls "$AGENT_QUEUE_DIR"/queued/*)" slug)"
  "$AQ" move "$s" done --status ok >/dev/null
  run "$AQ" add --project game "$t"
  assert_failure 4
  # negative control: same first 40 characters, so the same slug, but different work
  run "$AQ" add --project game "${t% characters} chars, and then some"
  assert_success
  [ -n "$(item queued "$s")" ] || fail "the different task was not queued under $s"
}

@test "add --plan skips a phase whose slug finished ok and queues the rest after it; all landed is refused" {
  story_notes
  printf '%s\n' '## Phases' '- [ ] P1 one' '- [ ] P2 two' > "$SANDBOX/rq.md"
  # P2 waits in the queue on P1 by item after:, never as a gate on P1's board row.
  run env AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/rq.md" --project level --slug rq
  assert_success
  [ "$(field "$(item queued rq-p2)" after)" = rq-p1 ] || fail "p2 does not wait on p1"
  refute_output --partial "#after/"
  AGENT_QUEUE_START=0 "$AQ" move rq-p1 done --status ok >/dev/null
  "$AQ" cancel rq-p2 >/dev/null
  run "$AQ" add --plan "$SANDBOX/rq.md" --project level --slug rq
  assert_success
  assert_output --partial "skipped rq-p1 already finished ok"
  assert_output --partial "tick its box in $SANDBOX/rq.md"
  [ -z "$(item queued rq-p1)" ] || fail "a landed phase was queued again"
  [ "$(field "$(item queued rq-p2)" after)" = rq-p1 ] || fail "p2 does not go after the landed p1"
  AGENT_QUEUE_START=0 "$AQ" move rq-p2 done --status ok >/dev/null
  run "$AQ" add --plan "$SANDBOX/rq.md" --project level --slug rq
  assert_failure 4
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" 2>/dev/null)" ] || fail "a landed phase was queued again"
  # negative control: --repeat queues every phase as new work, P2 again after P1
  run "$AQ" add --plan "$SANDBOX/rq.md" --project level --slug rq --repeat
  assert_success
  [ -n "$(item queued rq-p1)" ]
  [ "$(field "$(item queued rq-p2)" after)" = rq-p1 ] || fail "the repeated p2 does not wait on p1"
}

@test "add --plan skips a phase another item landed under its own slug, named in its task or its plan: field (ar-1613)" {
  story_notes
  printf '%s\n' '## Phases' '- [ ] P1 one' '- [ ] P2 two' '- [ ] P3 three' > "$SANDBOX/lp.md"
  local d="$AGENT_QUEUE_DIR/done/2026-11-06"
  mkdir -p "$d"
  # P1 was queued by hand (no --plan) and P2 by another plan add: each closed ok with its box unticked.
  printf 'slug: by-hand\nproject: level\nstatus: ok\n---\nP1 of %s. Read it first.\n' "$SANDBOX/lp.md" > "$d/20261106-000001-by-hand.md"
  printf 'slug: other-p2\nproject: level\nplan: %s\nphases: 2\nstatus: ok\n---\nx\n' "$SANDBOX/lp.md" > "$d/20261106-000002-other-p2.md"
  # NEGATIVE CONTROL: a phase whose item failed, and one that names another plan, did not land.
  printf 'slug: tried\nproject: level\nstatus: failed\n---\nPhase 3 of the plan %s\n' "$SANDBOX/lp.md" > "$d/20261106-000003-tried.md"
  printf 'slug: elsewhere\nproject: level\nstatus: ok\n---\nP3 of %s\n' "$SANDBOX/xlp.md" > "$d/20261106-000004-elsewhere.md"
  # ... and so did neither a follow-up that cites P3 nor a plan of the same name in another directory.
  printf 'slug: follow\nproject: level\nstatus: ok\n---\nfix review findings for Phase 3 of the plan %s\n' "$SANDBOX/lp.md" > "$d/20261106-000005-follow.md"
  printf 'slug: twin\nproject: level\nplan: %s\nphases: 3\nstatus: ok\n---\nx\n' "$SANDBOX/other/lp.md" > "$d/20261106-000006-twin.md"
  run env AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/lp.md" --project level --slug lp
  assert_success
  assert_output --partial "skipped phase 1 of lp.md already landed on item by-hand"
  assert_output --partial "skipped phase 2 of lp.md already landed on item other-p2"
  [ -z "$(item queued lp-p1)" ] && [ -z "$(item queued lp-p2)" ] || fail "a phase landed under another slug was queued again"
  # P3 waits on the item that landed P2, which releases it at once.
  [ "$(field "$(item queued lp-p3)" after)" = other-p2 ] || fail "p3 does not go after the item that landed p2"
  # --repeat queues every phase as new work.
  "$AQ" move lp-p3 done --status failed >/dev/null
  run env AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/lp.md" --project level --slug lp --repeat
  assert_success
  [ -n "$(item queued lp-p1)" ]
}

@test "a project inside a repo is runnable; a notes-only one is refused, as dispatch would" {
  run "$AQ" add --project level --slug in-repo "x"
  assert_success
  [ "$(field "$(item queued in-repo)" project)" = level ]
  run "$AQ" add --project app --slug own-name "y"
  assert_success
  run "$AQ" add --project notes --slug notes-only "z"
  assert_failure; assert_output --partial "unknown project: notes"
}
