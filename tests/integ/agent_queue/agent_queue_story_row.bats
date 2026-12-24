#!/usr/bin/env bats
# agent-queue story rows: the board row an item files or links, --row, rehome, the row's close, the event log, and a brief that comes back.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 36 (split from the old agent_queue.bats and agent_queue_part2.bats, pro rata to their measured seconds)

load 'common'
load 'urgent_phase'

@test "a canary item files no story row, and --from takes only the known origins, research:<facet> among them" {
  story_notes
  run "$AQ" add --project level --from canary --tags canary --slug c1 "check(canary): greet 2026w45"
  assert_success
  refute_output --partial 'story'
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ "$(field "$(item queued c1)" from)" = canary ]
  run "$AQ" add --project game --from research:dotfiles-hooks --slug r1 "research(dotfiles-hooks): look"
  assert_success
  [ "$(field "$(item queued r1)" from)" = research:dotfiles-hooks ]
  run "$AQ" add --project game --from robot --slug c2 "x"
  assert_failure
  assert_output --partial 'human, session, shepherd, canary, trainee, research:<facet>, auto:<filer>, item:<slug>, ask:<id> or board'
  run "$AQ" add --project game --from research: --slug c3 "x"
  assert_failure
}

@test "an epic of another board's code is tagged #of/ when this board's sheet holds it (a verify of ar-4938 on home-config, hc-1842)" {
  story_notes
  printf 'x.md\t1\tepic(ci): an outcome\t- [ ] epic(ci): an outcome #c1 <!-- id:el-3 -->\n' > "$NOTES_FIXTURE/epics.out"
  "$AQ" add --project level --epic el-3 --slug far-tag -- "fix(menu): word word"
  run grep -- '--owner agent add' "$NOTES_FIXTURE/calls.log"
  assert_output --partial "#of/el-3"
}

@test "add files a started story row under the item's epic and links it as row:" {
  story_notes
  run "$AQ" add --project game --epic lv-3 --priority low --slug menus "feat(menu): live main menus #night"
  assert_success
  assert_line "story lv-9 on the level agent board, under lv-3"
  run grep '^notes --profile' "$NOTES_FIXTURE/calls.log"
  assert_line --index 0 'notes --profile bnb ptask level --owner agent propose -- feat(menu): live main menus'
  # The row's last detail line names its item, so a line the outbox holds is linked back to it (inbox-triage).
  assert_line --index 1 'notes --profile bnb ptask level --owner agent add --detail=item: menus -- feat(menu): live main menus #low #of/lv-3'
  assert_line --index 2 'notes --profile bnb ptask level --owner agent start lv-9'
  f="$(item queued menus)"
  [ "$(field "$f" project)" = level ]
  [ "$(field "$f" row)" = level:lv-9 ]
  [ "$(field "$f" owner)" = agent ]
  [ "$(field "$f" profile)" = bnb ]
  [ "$(jq -r .row <<<"$("$AQ" show menus --json)")" = level:lv-9 ]
}

@test "list joins the item's board row: its points and size band, in --json and as an m/5 column" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug menus "feat(menu): live main menus" >/dev/null
  "$AQ" add --project game --slug bare --from human "chore(x): no row of its own" >/dev/null
  # The row the item works scores 5 points, band m; the other item's row is unscored.
  echo '{"rows":[{"project":"level","id":"lv-9","points":5,"size":"m"}],"done":[]}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" list --json --points
  assert_success
  [ "$(jq -r 'select(.slug == "menus") | "\(.size)/\(.points)"' <<<"$output")" = m/5 ]
  run "$AQ" list
  assert_line --regexp '^queued	.*	menus	.*	m/5$'
  # NEGATIVE CONTROLS: --json without --points never reads the board; with no board feed the list is still the queue.
  run "$AQ" list --json
  assert_success
  [ "$(jq -r 'select(.slug == "menus") | .points // "none"' <<<"$output")" = none ]
  rm "$NOTES_FIXTURE/board.json"
  run "$AQ" list --json --points
  assert_success
  [ "$(jq -r 'select(.slug == "menus") | .points // "none"' <<<"$output")" = none ]
  run "$AQ" list
  assert_line --regexp '^queued	.*	menus	.*	-$'
}

@test "add files the story row with no #size/: it carries no size tag at filing" {
  story_notes
  run "$AQ" add --project game --epic lv-3 --slug light --weight light "feat(menu): a light one"
  assert_success
  run "$AQ" add --project game --epic lv-3 --slug heavy --weight heavy "feat(menu): a heavy one"
  assert_success
  run grep -c '#size/' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# The row's section follows the item (Now while it runs, Next up once requeued), so every move to
# running marks the row and a move back to queued unmarks it; review keeps the mark, and an item
# with no row writes nothing (the negative control).
@test "a move to running marks the item's row run, back to queued starts it again, review leaves it" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug menus "feat(menu): live main menus" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" move menus running >/dev/null
  "$AQ" move menus review >/dev/null
  "$AQ" move menus queued >/dev/null
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --owner agent run lv-9
notes --profile bnb ptask level --owner agent start lv-9'
  # Added already running, its story row is marked as soon as it is filed.
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" add --project game --epic lv-3 --running --slug live "feat(menu): live now" >/dev/null
  run grep -c ' ptask level --owner agent run lv-10$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # A row the write cannot reach warns, and the move stands.
  touch "$NOTES_FIXTURE/run.rc"
  "$AQ" move live queued >/dev/null
  run "$AQ" move live running
  assert_success
  assert_output --partial 'not marked run'
  [ -n "$(item running live)" ]
  # No row, no write.
  "$AQ" add --project game --from canary --slug norow "check(canary): x" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" move norow running >/dev/null
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# tr-71 and tr-129: added by hand with --from board:, their rows were never marked, so the merge left
# them open (merged_open_rows).
@test "an item promoted from a board row (from: board:, no row:) marks that row run like a row: item" {
  story_notes
  "$AQ" add --project game --from board:level:lv-4 --slug promoted "fix(menu): promoted" >/dev/null
  [ -z "$(field "$(item queued promoted)" row)" ] || fail "the fixture needs an item with no row: line"
  "$AQ" set promoted profile=bnb owner=agent >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" move promoted running >/dev/null
  "$AQ" move promoted queued >/dev/null
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --owner agent run lv-4
notes --profile bnb ptask level --owner agent start lv-4'
}

# ar-5938: `notes ptask move --project` calls rehome; the row keeps its id, so the item's row: followed
# it to the new board, and nothing is un-started or re-marked (the row carried its started mark).
@test "rehome re-points every active item working the row id to the new board, and touches no other" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug mover "feat(menu): mover" >/dev/null
  "$AQ" add --project game --epic lv-3 --slug bystander "feat(menu): bystander" >/dev/null
  "$AQ" set bystander row=level:lv-5 >/dev/null
  [ "$(field "$(item queued mover)" row)" = level:lv-9 ]
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" rehome lv-9 --from level --board arena --profile work --owner human
  assert_success; assert_output --partial "mover: row arena:lv-9"
  f="$(item queued mover)"
  [ "$(field "$f" row)" = arena:lv-9 ]
  [ "$(field "$f" profile)" = work ]
  [ "$(field "$f" owner)" = human ]
  [ "$(field "$(item queued bystander)" row)" = level:lv-5 ]
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # Run again, or with no item on the row: nothing to do, and no error.
  run "$AQ" rehome lv-9 --from level --board arena
  assert_success; assert_output ""
  run "$AQ" rehome lv-77 --from level --board arena
  assert_success; assert_output ""
  # An item on another board that carries the same id is not the moved row's: left alone.
  run "$AQ" rehome lv-5 --from arena --board trader
  assert_success; assert_output ""
  [ "$(field "$(item queued bystander)" row)" = level:lv-5 ]
  # A started item re-points the same way.
  "$AQ" move mover running >/dev/null
  run "$AQ" rehome lv-9 --from arena --board level
  assert_success; assert_output --partial "mover: row level:lv-9"
  [ "$(field "$(item running mover)" row)" = level:lv-9 ]
  # A board-promoted item (no row:, only from: board:) follows its row, from: included.
  "$AQ" add --project game --from board:level:lv-4 --slug promoted "fix(menu): promoted" >/dev/null
  run "$AQ" rehome lv-4 --from level --board arena
  assert_success; assert_output --partial "promoted: row arena:lv-4"
  [ "$(field "$(item queued promoted)" row)" = arena:lv-4 ]
  [ "$(field "$(item queued promoted)" from)" = board:arena:lv-4 ]
  # Refusals.
  run "$AQ" rehome lv-9 --board arena
  assert_failure; assert_output --partial "needs --from"
  run "$AQ" rehome nope --from level --board arena
  assert_failure; assert_output --partial "usage: agent-queue rehome"
  run "$AQ" rehome lv-9 --from level --board arena --owner both
  assert_failure; assert_output --partial "agent or human"
}

# ar-6517: store-sync's board driver renumbered this host's row on a clash; its one item follows to the
# new id, the other host's item keeps the old id, and nothing on the board is un-started.
@test "rehome --to --slug moves one item to the row's new id and leaves the other on the old id" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug ours "feat(menu): ours" >/dev/null
  "$AQ" add --project game --epic lv-3 --slug theirs "feat(menu): theirs" >/dev/null
  "$AQ" move ours running >/dev/null  # before theirs is on its row, which would hold it (ar-11242)
  "$AQ" set theirs row=level:lv-9 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" rehome lv-9 --from level --board level --to lv-12 --slug ours
  assert_success; assert_output "ours: row level:lv-12"
  [ "$(field "$(item running ours)" row)" = level:lv-12 ]
  [ "$(field "$(item queued theirs)" row)" = level:lv-9 ]
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run "$AQ" rehome lv-9 --from level --board level --to lv-12
  assert_failure; assert_output --partial "needs a row id and --slug"
  run "$AQ" rehome lv-9 --from level --board level --to nope --slug ours
  assert_failure; assert_output --partial "needs a row id and --slug"
  run "$AQ" rehome lv-12 --from level --board level --to lv-12 --slug ours
  assert_failure; assert_output --partial "needs a row id and --slug"
  run "$AQ" rehome lv-12 --from level --board arena --slug ours
  assert_failure; assert_output --partial "--slug goes with --to"
}

# ar-1597: an item re-pointed with set row= left its first row started with no item, which read as
# board_orphan_started until the orphan pass.
@test "set row= or from=board: un-starts the row the item leaves and marks the one it works now" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug repoint "feat(menu): repoint" >/dev/null
  [ "$(field "$(item queued repoint)" row)" = level:lv-9 ]
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" set repoint row=level:lv-2
  assert_success; assert_output --partial "board row lv-9 on level un-started"
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --owner agent unstart lv-9
notes --profile bnb ptask level --owner agent start lv-2'
  # The same row again writes nothing.
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" set repoint row=level:lv-2 >/dev/null
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # The left row is un-started on the profile and lane it was on, even when the set moves both.
  "$AQ" move repoint running >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" set repoint row=level:lv-8 profile=work owner=human >/dev/null
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --owner agent unstart lv-2
notes --profile work ptask level run lv-8'
  # A failed un-start warns with the command; the set stands and succeeds.
  printf '#!/usr/bin/env bash\n[[ " $* " != *" unstart "* ]]\n' > "$SANDBOX/bin/notes"
  run "$AQ" set repoint row=level:lv-1
  assert_success; assert_output --partial "left board row lv-8 on level, not un-started"
  [ "$(field "$(item running repoint)" row)" = level:lv-1 ]
  story_notes
  # A board-promoted item re-pointed by from= leaves its row the same way.
  "$AQ" add --project game --from board:level:lv-4 --slug promoted "fix(menu): promoted" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" set promoted from=board:level:lv-6 >/dev/null
  run grep -c 'ptask level --owner agent unstart lv-4$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # A row another active item works stays started.
  "$AQ" add --project game --from board:level:lv-5 --slug holder "fix(menu): holder" >/dev/null
  "$AQ" set promoted from=board:level:lv-5 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" set promoted from=board:level:lv-7 >/dev/null
  run grep -c ' unstart ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A done item's rows are its close's business.
  "$AQ" move promoted done --status failed >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" set promoted from=board:level:lv-3 >/dev/null
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "link gives an item with no row its story row and marks it by the item's state; a done ok item's closes, a PR's too (ar-7103)" {
  # inbox-triage links a story row it filed from the outbox this way: the item ran with none.
  story_notes
  "$AQ" add --project level --from canary --tags canary --slug norow "check(canary): no row" >/dev/null
  [ -z "$(field "$(item queued norow)" row)" ]
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" link norow level:lv-2 profile=bnb
  assert_success
  [ "$(field "$(item queued norow)" row)" = level:lv-2 ]
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --owner agent start lv-2'
  "$AQ" add --project level --from canary --tags canary --running --slug live "check(canary): live" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" link live level:lv-3 profile=bnb >/dev/null
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --owner agent run lv-3'
  # Landed before its row was filed: the landing found no row to close, so the link closes it.
  "$AQ" add --project level --from canary --tags canary --running --slug shipped "check(canary): shipped" >/dev/null
  "$AQ" set shipped pr=o/r#4 merged=abc123 >/dev/null
  "$AQ" move shipped done --status ok >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" link shipped level:lv-5 profile=bnb
  assert_success; assert_line 'shipped: board row lv-5 closed'
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --owner agent done lv-5 --proof item:shipped'
  # NEGATIVE CONTROL: a failed item's new row stays open, for the work it did not do.
  "$AQ" add --project level --from canary --tags canary --running --slug lost "check(canary): lost" >/dev/null
  "$AQ" move lost done --status failed >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" link lost level:lv-6 profile=bnb >/dev/null
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "link refuses an item that already works a row, and set row= stays a record that marks nothing (negative control, ar-7103)" {
  story_notes
  "$AQ" add --project level --from canary --tags canary --running --slug owned "check(canary): owned" >/dev/null
  "$AQ" link owned level:lv-2 profile=bnb >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" link owned level:lv-7 profile=bnb
  assert_failure
  assert_output --partial 'owned already works row level:lv-2'
  [ "$(field "$(item running owned)" row)" = level:lv-2 ]
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # agent-land writes the row's state itself before it records it.
  "$AQ" add --project level --from canary --tags canary --running --slug plain "check(canary): plain" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" set plain row=level:lv-8 owner=agent profile=bnb >/dev/null
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "link --free (route) refuses a row another active item works; plain link (agent-land's Task: line) still takes it; no profile argument links (ar-6518)" {
  story_notes
  "$AQ" add --project level --from canary --tags canary --running --slug holder "check(canary): holder" >/dev/null
  "$AQ" link holder level:lv-2 profile=bnb >/dev/null
  "$AQ" add --project level --from canary --tags canary --running --slug late "check(canary): late" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" link late level:lv-2 profile=bnb --free
  assert_failure
  assert_output --partial 'row level:lv-2 is worked by active item holder, not linked to late'
  [ -z "$(field "$(item running late)" row)" ]
  run grep -c ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A PR's Task: line names its row on purpose, so agent-land's plain link takes it as before.
  "$AQ" add --project level --from canary --tags canary --running --slug lander "check(canary): lander" >/dev/null
  run "$AQ" link lander level:lv-2 profile=bnb
  assert_success
  [ "$(field "$(item running lander)" row)" = level:lv-2 ]
  # A row of the default profile: route passes no profile= at all, never an empty one.
  run "$AQ" link late level:lv-7 --free
  assert_success
  [ "$(field "$(item running late)" row)" = level:lv-7 ]
}

@test "an item closed ok leaves its row open once the row moved to the human lane, and closes it while it is on the agent lane (ar-8755)" {
  story_notes
  "$AQ" add --project game --from board:game:gm-7 --running --slug handed "fix(x): y" >/dev/null
  printf '{"rows":[{"project":"game","owner":"human","id":"gm-7","state":"open"}]}' > "$NOTES_FIXTURE/board.json"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move handed done --status ok
  assert_success
  assert_line 'handed: board row gm-7 left open, the human owns it now'
  run grep -c ' ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # NEGATIVE CONTROL: the same row still on the agent lane closes on the item
  "$AQ" add --project game --from board:game:gm-8 --running --slug kept "fix(x): z" >/dev/null
  printf '{"rows":[{"project":"game","owner":"agent","id":"gm-8","state":"open"}]}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" move kept done --status ok
  assert_success
  assert_line 'kept: board row gm-8 closed'
  grep -q -- '--owner agent done gm-8 --proof item:kept' "$NOTES_FIXTURE/calls.log"
  # the row's own profile is the one read: a human-lane row on profile bnb stays open too
  "$AQ" add --project level --epic lv-3 --running --slug bnbrow "feat(menu): d" >/dev/null
  printf '{"rows":[{"project":"level","profile":"bnb","owner":"human","id":"lv-9","state":"open"}]}' > "$NOTES_FIXTURE/board.json"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move bnbrow done --status ok
  assert_success
  assert_line 'bnbrow: board row lv-9 left open, the human owns it now'
  grep -q -- '--profile bnb board --json' "$NOTES_FIXTURE/calls.log" || fail "the feed was not read on the row's profile"
  run grep -c ' ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "an item closed ok with no PR closes its row on the item; one with a PR leaves it to agent-land" {
  story_notes
  "$AQ" add --project game --epic lv-3 --slug menus "feat(menu): live main menus" >/dev/null
  "$AQ" move menus running >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move menus done --status ok
  assert_success
  assert_line 'menus: board row lv-9 closed'
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb ptask level --owner agent done lv-9 --proof item:menus'
  # a board-promoted item, no profile: notes finds the project's own
  "$AQ" add --project game --from board:game:gm-7 --running --slug promoted "fix(x): y" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move promoted done --status ok
  assert_line 'promoted: board row gm-7 closed'
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes ptask game --owner agent done gm-7 --proof item:promoted'
  # NEGATIVE CONTROL: a merged PR's row is agent-land's, closed on the merge
  "$AQ" add --project game --epic lv-3 --running --slug landed "feat(menu): b" >/dev/null
  "$AQ" set landed pr=o/r#4 merged=abc123 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move landed done --status ok
  assert_success
  refute_output --partial 'board row'
  run grep -c ' ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # and failed or cancelled leaves it to fleet-dispatch settle_row
  "$AQ" add --project game --epic lv-3 --running --slug lost "feat(menu): c" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move lost done --status failed
  run grep -c ' ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# ar-6517: ar-5639's item closed ok while its child ar-5867 ran; notes refused the close and the row stayed
# [/] with run: on it, an orphan that close_spent_parents never closes.
@test "an item closed ok on a parent with open children un-starts its row, to close with them; reclose does the same (ar-6517)" {
  story_notes
  echo 'error: gm-5 has 1 open child row(s) (gm-6); pass --children drop to close them with it, or --children <id> to move them under another row' > "$NOTES_FIXTURE/done.out"
  "$AQ" add --project game --from board:game:gm-5 --running --slug parent "fix(x): parent" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move parent done --status ok
  assert_success
  assert_line 'parent: board row gm-5 un-started, it closes with its open children (gm-6)'
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes ptask game --owner agent done gm-5 --proof item:parent
notes ptask game --owner agent unstart gm-5'
  # reclose, the orphan pass's path, takes the un-start as its answer
  rm -f "$NOTES_FIXTURE/reopened.jsonl"
  run "$AQ" reclose game:gm-5
  assert_success
  assert_output 'parent: board row gm-5 un-started, it closes with its open children (gm-6)'
  # NEGATIVE CONTROL: any other refusal un-starts nothing and warns
  echo 'error: no open task matches' > "$NOTES_FIXTURE/done.out"
  "$AQ" add --project game --from board:game:gm-7 --running --slug other "fix(x): other" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move other done --status ok
  assert_success
  assert_output --partial 'its board row gm-7 on game may still be open'
  run grep -c ' unstart ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run "$AQ" reclose game:gm-7
  assert_failure 1
}

# ar-6517: db-613, the whole-plan row of a finished plan, stayed [/] after the session of its last phase found that
# phase landed by other work and closed its item ok with no PR: only agent-land closed a plan's rows: line.
@test "an ok close on a plan with nothing left closes its rows: line; reclose settles one lost (ar-6517)" {
  story_notes
  plan="$SANDBOX/plan-x.md"
  printf '%s\n' '# plan' 'rows: gm-20 gm-19' '' '## Phases' '' '- [x] 1. first (#1)' '- [ ] 2. last' > "$plan"
  jq -n '{rows: [{project: "game", owner: "agent", id: "gm-20", state: "doing"}, {project: "game", owner: "agent", id: "gm-19", state: "open"}]}' > "$NOTES_FIXTURE/board.json"
  "$AQ" add --project game --from board:game:gm-21 --running --slug p2 "feat(x): last phase" >/dev/null
  "$AQ" set p2 plan="$plan" >/dev/null
  # NEGATIVE CONTROL: with a phase still open the plan's row stays
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move p2 done --status ok
  assert_success
  assert_line 'p2: board row gm-21 closed'
  refute_output --partial 'gm-20'
  refute_output --partial 'gm-19'
  # Other work ticks the last phase after p2 closed: reclose, the orphan pass's path, finds the plan's newest item.
  sed -i 's/^- \[ \] 2. last/- [x] 2. last (#2)/' "$plan"
  rm -f "$NOTES_FIXTURE/reopened.jsonl"
  : > "$NOTES_FIXTURE/calls.log"
  # Every row on the line closes, and reclose answers for the one it was asked about, sorted first or not.
  run "$AQ" reclose game:gm-20
  assert_success
  assert_output 'p2: board row gm-19 closed
p2: board row gm-20 closed'
  run grep ' ptask ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes ptask game --owner agent done gm-19 --proof item:p2
notes ptask game --owner agent done gm-20 --proof item:p2'
  # An item closing ok on the finished plan closes its rows itself, its PR and merged: commit as proof (settle_landed records them).
  "$AQ" add --project game --running --slug p3 "feat(x): landed by other work" >/dev/null
  "$AQ" set p3 plan="$plan" pr=o/r#7 merged=abc123 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move p3 done --status ok
  assert_success
  assert_line 'p3: board row gm-20 closed'
  run grep ' done gm-20 ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes ptask game --owner agent done gm-20 --proof pr:o/r#7 commit:abc123'
  # A plan row another active item works closes with that item.
  "$AQ" add --project game --from board:game:gm-20 --running --slug worker "feat(x): works the plan row" >/dev/null
  "$AQ" add --project game --running --slug p4 "feat(x): one more" >/dev/null
  "$AQ" set p4 plan="$plan" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move p4 done --status ok
  assert_success
  refute_output --partial 'gm-20'
  assert_line 'p4: board row gm-19 closed'
  run grep -c ' done gm-20 ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A row reopened since the plan's last tick is new work: it stays open.
  touch -d '-1 hour' "$plan"
  printf '{"ts":"%s","action":"reopened"}\n' "$(date -Iseconds)" > "$NOTES_FIXTURE/reopened.jsonl"
  "$AQ" add --project game --running --slug p5 "feat(x): after a reopen" >/dev/null
  "$AQ" set p5 plan="$plan" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move p5 done --status ok
  assert_success
  refute_output --partial 'gm-19'
  run grep -c ' done gm-19 ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "a row two active items name closes with the last of them, not under the other (ar-6417)" {
  story_notes
  "$AQ" add --project game --from board:game:gm-8 --running --slug first-apply "chore(x): apply one" >/dev/null
  # A second add from that row is refused (ar-6521), so the other two take it the way items written before
  # that refusal (ar-6417's after-merge applies) carry it: as their from: and row: fields.
  local s f
  for s in second third; do
    "$AQ" add --project game --running --slug "$s-apply" "chore(x): apply $s" >/dev/null
    f=$(item running "$s-apply")
    sed -i "0,/^from: .*/s//from: board:game:gm-8/" "$f"
    grep -q '^row: ' "$f" && sed -i 's/^row: .*/row: game:gm-8/' "$f" || sed -i '0,/^from: /s/^\(from: .*\)$/\1\nrow: game:gm-8/' "$f"
  done
  "$AQ" move third-apply review >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move first-apply done --status ok
  assert_success
  assert_line 'first-apply: board row gm-8 left open, second-apply still works it'
  run grep -c ' ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # an item in review still works the row
  run "$AQ" move second-apply done --status ok
  assert_success
  assert_line 'second-apply: board row gm-8 left open, third-apply still works it'
  # NEGATIVE CONTROL: the last one closes it
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move third-apply done --status ok
  assert_success
  assert_line 'third-apply: board row gm-8 closed'
  run grep ' ptask .* done ' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes ptask game --owner agent done gm-8 --proof item:third-apply'
}

@test "a row already closed stays quiet on an ok close; one the close missed, or a board that cannot be read, is named on stderr" {
  story_notes
  touch "$NOTES_FIXTURE/done.rc"
  # lv-90 is another row: the open rows are read by id, not by substring
  printf -- '- [/] docs(menu): z <!-- id:lv-90 -->\n' > "$NOTES_FIXTURE/list.out"
  "$AQ" add --project game --epic lv-3 --running --slug doc "docs(menu): a" >/dev/null
  run "$AQ" move doc done --status ok
  assert_success
  refute_output --partial 'board row'
  "$AQ" add --project game --epic lv-3 --running --slug stuck "docs(menu): b" >/dev/null
  printf -- '- [/] docs(menu): b <!-- id:lv-10 -->\n' > "$NOTES_FIXTURE/list.out"
  run "$AQ" move stuck done --status ok
  assert_success
  assert_output --partial 'agent-queue: stuck is done, but its board row lv-10 on level may still be open (no open task matches): notes --profile bnb ptask level --owner agent done lv-10 --proof item:stuck'
  touch "$NOTES_FIXTURE/list.rc"
  "$AQ" add --project game --epic lv-3 --running --slug blind "docs(menu): c" >/dev/null
  run "$AQ" move blind done --status ok
  assert_success
  assert_output --partial 'agent-queue: blind is done, but its board row lv-11 on level may still be open'
}

@test "a want's channel reaches the story row's writer only when --want names it" {
  story_notes
  run "$AQ" add --project game --epic lv-3 --slug voiced --want voice "feat(menu): a"
  assert_success
  run "$AQ" add --project game --epic lv-3 --slug own --from human "feat(menu): c"
  assert_success
  run grep 'ptask level --owner agent add' "$NOTES_FIXTURE/calls.log"
  assert_line --index 0 --partial 'add --detail=item: voiced --want voice -- feat(menu): a #high #of/lv-3'
  assert_line --index 1 'notes --profile bnb ptask level --owner agent add --detail=item: own -- feat(menu): c #high #of/lv-3'
}

@test "--want is refused with --plan: plan items are agent-made and carry no channel" {
  printf '%s\n' '## Phases' '- [ ] P1 one' > "$SANDBOX/w.md"
  run "$AQ" add --plan "$SANDBOX/w.md" --project game --slug wp --want voice
  assert_failure
  assert_output --partial '--want names a human'
}

@test "a plan item's story takes the plan's epic and a heavy item is sized m" {
  story_notes
  printf '%s\n' 'epic: lv-3' '## Phases' '- [ ] P1 one' > "$SANDBOX/lv.md"
  echo 'feat(level): one (P1)' > "$NOTES_FIXTURE/propose.out"
  run "$AQ" add --plan "$SANDBOX/lv.md" --project game --weight heavy --slug lvp
  assert_success
  run grep -c -- '--owner agent propose -- one (P1)$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # The brief is three lines (its phase line, goal: and check:, ar-10634), so the row's words follow the check: line.
  run grep -c -- "--owner agent add --detail=Phase 1 of the plan $SANDBOX/lv.md: one\. " "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run grep -c -- "^check: .* -- feat(level): one (P1) #high #of/lv-3$" "$NOTES_FIXTURE/calls.log"
  assert_output 1
  [ "$(field "$(item queued lvp-p1)" row)" = level:lv-9 ]
}

@test "an epic of another project is not linked, and a long title becomes the row's detail" {
  story_notes
  long="fix(menu): $(printf 'word%.0s ' {1..20})end"
  echo 'fix(menu): word word' > "$NOTES_FIXTURE/propose.out"
  "$AQ" add --project level --epic el-3 --slug far-epic -- "$long"
  run grep -- '--owner agent add' "$NOTES_FIXTURE/calls.log"
  assert_output --partial "--owner agent add --detail=$long --detail=item: far-epic -- fix(menu): word"
  refute_output --partial '#of/'
  [ "${#long}" -gt 80 ]
}

@test "the story row holds the item's whole body as its brief, less a first line that is the row's own words" {
  story_notes
  "$AQ" add --project level --slug multi -- $'feat(menu): the title screen\ngoal: one record\n  - nested'
  run cat "$NOTES_FIXTURE/calls.log"
  assert_output --partial $'--owner agent add --detail=goal: one record\n  - nested --detail=item: multi -- feat(menu): the title screen #high'
  # a --title that is not the body's first line keeps the body whole
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" add --project level --slug titled --title "feat(menu): a short title" -- $'Phase 2 of the plan: do it\nthen land it'
  run cat "$NOTES_FIXTURE/calls.log"
  assert_output --partial $'--owner agent add --detail=Phase 2 of the plan: do it\nthen land it --detail=item: titled -- feat(menu): a short title #high'
  # NEGATIVE CONTROL: a one-line task that is the row's words writes no brief, only its item line
  : > "$NOTES_FIXTURE/calls.log"
  "$AQ" add --project level --slug one "feat(menu): one line"
  run grep -o -- '--detail=[^-]*' "$NOTES_FIXTURE/calls.log"
  assert_output '--detail=item: one '
}

@test "an open twin row is linked, and started only when no item has started it" {
  story_notes
  echo 3 > "$NOTES_FIXTURE/story.rc"
  echo 'already open on /x/README.md: - [ ] feat(menu): twin #size/s <!-- id:lv-4 -->' > "$NOTES_FIXTURE/story.out"
  run "$AQ" add --project level --slug twin "feat(menu): twin"
  assert_success
  [ "$(field "$(item queued twin)" row)" = level:lv-4 ]
  run grep -c -- '--owner agent start lv-4' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  echo 'already open on /x/README.md: - [/] feat(menu): taken <!-- id:lv-5 -->' > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --slug taken "feat(menu): taken"
  [ "$(field "$(item queued taken)" row)" = level:lv-5 ]
  run grep -c -- '--owner agent start lv-5' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "one row, one live item: a second add or promote that lands on a row a live item works is refused, exit 8, writing nothing (ar-8037)" {
  # 2026-12-06: two verify adds for one epic both got the open twin bar-258 back from notes and both linked it.
  story_notes
  echo 3 > "$NOTES_FIXTURE/story.rc"
  echo 'already open on /x/README.md: - [ ] check(epics): verify gm-5 <!-- id:lv-4 -->' > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --slug verify-gm-5-4 --from auto:epics "check(epics): verify gm-5" >/dev/null
  [ "$(field "$(item queued verify-gm-5-4)" row)" = level:lv-4 ]
  run "$AQ" add --project level --slug verify-gm-5-1 --from auto:epics "check(epics): verify gm-5"
  assert_failure 8
  assert_output --partial "verify-gm-5-1 is not queued: row lv-4: verify-gm-5-4 already works that row"
  [ -z "$(find "$AGENT_QUEUE_DIR" -name '*-verify-gm-5-1.md')" ]
  # The promote door: the same row promoted twice is one item.
  rm "$NOTES_FIXTURE/story.rc"
  "$AQ" add --project level --from board:level:lv-2 --slug lv-2 "fix(x): the row's own work" >/dev/null
  run "$AQ" add --project level --from board:level:lv-2 --slug lv-2-again "fix(x): the row's own work"
  assert_failure 8
  [ "$(grep -lx 'from: board:level:lv-2' -r "$AGENT_QUEUE_DIR" | wc -l)" = 1 ]
  # NEGATIVE CONTROL: once the first verify is no live item's, the twin links again.
  "$AQ" move verify-gm-5-4 done --status failed >/dev/null
  echo 3 > "$NOTES_FIXTURE/story.rc"
  run "$AQ" add --project level --slug verify-gm-5-1 --from auto:epics "check(epics): verify gm-5"
  assert_success
  [ "$(field "$(item queued verify-gm-5-1)" row)" = level:lv-4 ]
}

@test "--tags interrupt puts #interrupt on the row it files and on an open twin it links; other tags do not" {
  story_notes
  "$AQ" add --project level --slug hot --tags "research interrupt" "feat(menu): hot" >/dev/null
  run grep -c -- '-- feat(menu): hot #high #interrupt$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  echo 3 > "$NOTES_FIXTURE/story.rc"
  echo 'already open on /x/README.md: - [ ] feat(menu): twin <!-- id:lv-4 -->' > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --slug twin --tags "#interrupt" "feat(menu): twin" >/dev/null
  run grep -c -- '--owner agent tag --add interrupt lv-4' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # NEGATIVE CONTROL: a row without the tag gets no interrupt
  : > "$NOTES_FIXTURE/calls.log"
  rm "$NOTES_FIXTURE/story.rc"
  "$AQ" add --project level --slug cold --tags research "feat(menu): cold" >/dev/null
  run grep -c -- 'interrupt' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "a --repeat add that links an open twin brings its brief, priority and tags up to date; without --repeat it is left as it was (ar-5138)" {
  story_notes
  echo 3 > "$NOTES_FIXTURE/story.rc"
  echo 'already open on /x/README.md: - [ ] feat(menu): nightly pass <!-- id:lv-4 -->' > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --slug pass --repeat --priority high --tags "cleanup cause:menu" -- $'feat(menu): nightly pass\ntonight: area docs' >/dev/null
  [ "$(field "$(item queued pass)" row)" = level:lv-4 ]
  run cat "$NOTES_FIXTURE/calls.log"
  assert_output --partial '--owner agent edit lv-4 --brief=tonight: area docs'
  assert_output --partial '--owner agent tag --add high --add cleanup lv-4'
  # a tag a hashtag cannot carry stays on the item alone
  refute_output --partial 'cause:menu'
  # NEGATIVE CONTROL: the same add without --repeat links its twin and leaves its brief and tags
  : > "$NOTES_FIXTURE/calls.log"
  echo 'already open on /x/README.md: - [ ] feat(menu): nightly pass <!-- id:lv-5 -->' > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --slug pass2 --priority high --tags cleanup -- $'feat(menu): nightly pass\ntonight: area skills' >/dev/null
  [ "$(field "$(item queued pass2)" row)" = level:lv-5 ]
  run grep -c -e '--owner agent edit' -e '--owner agent tag' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # NEGATIVE CONTROL: a twin an item already started keeps its brief, since its session has it
  : > "$NOTES_FIXTURE/calls.log"
  echo 'already open on /x/README.md: - [/] feat(menu): nightly pass <!-- id:lv-6 -->' > "$NOTES_FIXTURE/story.out"
  "$AQ" add --project level --slug pass3 --repeat --priority high --tags cleanup -- $'feat(menu): nightly pass\ntonight: area dups' >/dev/null
  [ "$(field "$(item queued pass3)" row)" = level:lv-6 ]
  run grep -c -e '--owner agent edit' -e '--owner agent tag' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # NEGATIVE CONTROL: a session's --repeat add leaves an untouched twin as it is, so its "low" never
  # demotes the human's row and its words never replace the human's brief (ar-2943)
  : > "$NOTES_FIXTURE/calls.log"
  echo 'already open on /x/README.md: - [ ] feat(menu): nightly pass <!-- id:lv-7 -->' > "$NOTES_FIXTURE/story.out"
  CLAUDE_CODE_SESSION_ID=hand-sess "$AQ" add --project level --slug pass4 --repeat --priority low --tags cleanup -- $'feat(menu): nightly pass\ntonight: area chains' >/dev/null
  [ "$(field "$(item queued pass4)" row)" = level:lv-7 ]
  run grep -c -e '--owner agent edit' -e '--owner agent tag' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "add writes its story row with the queue lock free, and a slug or a cause owner queued meanwhile stops it (ar-5606)" {
  story_notes
  notes_lock_probe
  # A race file makes the stub's row write queue the slug first.
  sed -i '3i case " $* " in *" add "*) [ ! -e "$NOTES_FIXTURE/race" ] || { mkdir -p "$AGENT_QUEUE_DIR/queued"; printf "slug: raced\\nproject: level\\ntags: red cause:abc12345\\n---\\nx\\n" > "$AGENT_QUEUE_DIR/queued/20260101-000000-raced.md"; } ;; esac' "$SANDBOX/bin/notes"
  run "$AQ" add --project level --slug free "feat(menu): free"
  assert_success
  assert_line "story lv-9 on the level agent board"
  run "$AQ" add --running --project level --slug linked "feat(menu): linked"
  assert_success
  grep -q -- '--owner agent add' "$NOTES_FIXTURE/calls.log"
  grep -q -- '--owner agent run lv-10' "$NOTES_FIXTURE/calls.log"
  [ ! -s "$NOTES_FIXTURE/underlock.log" ] || fail "notes ran with the queue lock held: $(cat "$NOTES_FIXTURE/underlock.log")"
  # Back under the lock, the add finds the slug the other add queued and writes no second item.
  touch "$NOTES_FIXTURE/race"
  run "$AQ" add --project level --slug raced "feat(menu): raced"
  assert_failure
  assert_output --partial "already in the queue: raced (added while its row was written; row lv-"
  [ "$(find "$AGENT_QUEUE_DIR" -name '*-raced.md' | wc -l)" = 1 ]
  # The same goes for a cause: the item queued meanwhile owns cause:abc12345, so this add writes nothing.
  rm "$AGENT_QUEUE_DIR/queued/20260101-000000-raced.md"
  run "$AQ" add --project level --slug owner2 --tags "red cause:abc12345" "feat(menu): owner2"
  assert_failure
  assert_output --partial "cause:abc12345 is already owned by raced"
  [ -z "$(find "$AGENT_QUEUE_DIR" -name '*-owner2.md')" ]
  # NEGATIVE CONTROL: the stub does see a held lock.
  flock -x "$AGENT_QUEUE_DIR/.lock" "$SANDBOX/bin/notes" ptask level --owner agent board >/dev/null
  [ "$(grep -c '^locked ' "$NOTES_FIXTURE/underlock.log")" = 1 ]
}

@test "move, set and claim write the board row with the queue lock free, so a notes waiting on its ptask.lock holds no queue writer (ar-3025)" {
  story_notes
  notes_lock_probe
  "$AQ" add --project level --slug moved "feat(menu): moved" >/dev/null
  [ "$(field "$(item queued moved)" row)" = level:lv-9 ]
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" set moved priority=normal
  assert_success
  grep -q -- '--owner agent tag --add normal lv-9' "$NOTES_FIXTURE/calls.log"
  # A session's claim of a queued item moves it under its own hold of the lock, and marks the row after.
  CLAUDE_CODE_SESSION_ID=claim-sess run "$AQ" claim moved
  assert_success
  grep -q -- '--owner agent run lv-9' "$NOTES_FIXTURE/calls.log"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move moved queued
  assert_success
  grep -q -- '--owner agent start lv-9' "$NOTES_FIXTURE/calls.log"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" move moved running
  assert_success
  grep -q -- '--owner agent run lv-9' "$NOTES_FIXTURE/calls.log"
  run "$AQ" move moved done --status ok
  assert_success
  assert_line "moved: board row lv-9 closed"
  grep -q -- '--owner agent done lv-9' "$NOTES_FIXTURE/calls.log"
  [ ! -s "$NOTES_FIXTURE/underlock.log" ] || fail "notes ran with the queue lock held: $(cat "$NOTES_FIXTURE/underlock.log")"
  # NEGATIVE CONTROL: the stub does see a held lock.
  flock -x "$AGENT_QUEUE_DIR/.lock" "$SANDBOX/bin/notes" ptask level --owner agent run lv-9 >/dev/null
  [ "$(grep -c '^locked ' "$NOTES_FIXTURE/underlock.log")" = 1 ]
}

@test "a re-queue links its last item's open row by id, whatever its words; a closed one gets a new row" {
  story_notes
  "$AQ" add --project level --slug again "feat(menu): first words" >/dev/null
  "$AQ" move again done --status failed >/dev/null
  # The row was written before rows were typed: no text the new add proposes would match it.
  echo 'feat(menu): other words entirely' > "$NOTES_FIXTURE/propose.out"
  run "$AQ" add --project level --slug again "feat(menu): first words"
  assert_success
  assert_line "story lv-9 on the level agent board"
  [ "$(field "$(item queued again)" row)" = level:lv-9 ]
  [ "$(field "$(item queued again)" profile)" = bnb ]
  run grep -c -- '--owner agent add' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run grep -c -- '--owner agent start lv-9$' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  # negative control: a repeat after an ok close finds its row done, so it files a new one
  "$AQ" move again done --status ok >/dev/null
  touch "$NOTES_FIXTURE/closed.lv-9"
  run "$AQ" add --project level --slug again --repeat "feat(menu): first words"
  assert_success
  run grep -c -- '--owner agent add' "$NOTES_FIXTURE/calls.log"
  assert_output 2
}

@test "a notes that cannot type the words files no row and never stops the add" {
  story_notes
  touch "$NOTES_FIXTURE/propose.rc"
  run "$AQ" add --project level --slug no-verb "x"
  assert_success
  assert_output --partial "no story row filed on level: error: unrecognized subcommand 'propose'"
  [ -z "$(field "$(item queued no-verb)" row)" ]
  run grep -c -- '--owner agent add' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# ar-6158: a row the board's intake refuses (notes exit 6: the gate or a pause) is no row, and an item with no row would run past the board.
@test "a story row the board's intake refuses queues no item; any other failed write still does (the next test)" {
  story_notes
  echo 6 > "$NOTES_FIXTURE/story.rc"
  echo 'level is paused for intake (#intake/paused on its project page), so nothing was added' > "$NOTES_FIXTURE/story.out"
  run "$AQ" add --project level --slug capped "x"
  assert_failure 6
  assert_output --partial "no story row filed on level: level is paused for intake"
  assert_output --partial "capped is not queued: its board row was refused by the board's intake"
  [ -z "$(item queued capped)" ]
}

@test "a failed story write never stops the add: the item is written with no row" {
  story_notes
  echo 1 > "$NOTES_FIXTURE/story.rc"
  echo 'error: no such project' > "$NOTES_FIXTURE/story.out"
  run "$AQ" add --project level --slug no-sheet "x"
  assert_success
  assert_output --partial "no story row filed on level: error: no such project"
  [ -z "$(field "$(item queued no-sheet)" row)" ]
  # an item whose row: line is empty has no row to a reader, not the row "" (ar-1551)
  sed -i 's/^agent: /row: \nagent: /' "$(item queued no-sheet)"
  [ "$(grep -c '^row: $' "$(item queued no-sheet)")" = 1 ]
  run jq -sc '[.[] | select(.slug == "no-sheet") | has("row")]' <<<"$("$AQ" list --json --state all)"
  assert_output '[false]'
}

@test "--row links an open board row and starts it: no second row, and from: stays the origin" {
  story_notes
  run "$AQ" add --running --project game --row lv-2 --slug by-hand "feat(menu): the row's work"
  assert_success
  assert_line "story lv-2 on the level agent board"
  f="$(item running by-hand)"
  [ "$(field "$f" project)" = level ]
  [ "$(field "$f" row)" = level:lv-2 ]
  [ "$(field "$f" owner)" = agent ]
  [ "$(field "$f" profile)" = bnb ]
  [ "$(field "$f" from)" = human ]
  run grep '^notes --profile' "$NOTES_FIXTURE/calls.log"
  assert_output "$(printf '%s\n' 'notes --profile bnb ptask level --owner agent start lv-2' 'notes --profile bnb ptask level --owner agent run lv-2')"
}

@test "a --running add with no --priority records its row's priority, and a session's new story files at normal (ar-4374)" {
  story_notes
  jq -n '{rows: [{project: "level", id: "lv-2", state: "doing", text: "feat(menu): w", priority: "normal"},
                 {project: "level", id: "lv-2", state: "done", text: "feat(menu): old", priority: "urgent"}]}' > "$NOTES_FIXTURE/board.json"
  "$AQ" add --running --project game --row lv-2 --slug linked "feat(menu): w" >/dev/null
  [ "$(field "$(item running linked)" priority)" = normal ]
  rm -f "$(item running linked)"
  # A priority the add names wins over the row's.
  "$AQ" add --running --project game --row lv-2 --priority low --slug named "feat(menu): w" >/dev/null
  [ "$(field "$(item running named)" priority)" = low ]
  rm -f "$(item running named)"
  # A session's add that files its own story: normal, on the item and the new row.
  : > "$NOTES_FIXTURE/calls.log"
  CLAUDE_CODE_SESSION_ID=s1 "$AQ" add --running --project level --slug own "chore(x): its own work" >/dev/null
  [ "$(field "$(item running own)" priority)" = normal ]
  grep -q ' --owner agent add .*#normal' "$NOTES_FIXTURE/calls.log"
  # NEGATIVE CONTROL: the human's --running add by hand, no session, keeps high.
  "$AQ" add --running --project level --slug mine "chore(x): the human's" >/dev/null
  [ "$(field "$(item running mine)" priority)" = high ]
}

@test "--row carries the item's longer task onto the row as detail lines the row lacks, so a plain return keeps it (ar-3159)" {
  story_notes
  jq -n '{rows: [{project: "level", id: "lv-2", state: "doing", text: "feat(menu): the row'\''s work", details: ["already on the row"]},
                 {project: "level", id: "lv-2", state: "done", text: "feat(menu): an old copy", details: []}]}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" add --running --project game --row lv-2 --slug longer "$(printf '%s\n' "feat(menu): the row's work" 'the step the row lacks' 'already on the row')"
  assert_success
  run grep ' edit ' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask level --owner agent edit lv-2 --detail=the step the row lacks"
  # NEGATIVE CONTROL: a task that is only the row's own words writes nothing to it.
  rm -f "$(item running longer)"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --running --project game --row lv-2 --slug same "feat(menu): the row's work"
  assert_success
  run grep -c ' edit ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A row the board read does not find warns, and the add still links it.
  rm -f "$(item running same)"; echo '{"rows": []}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" add --running --project game --row lv-2 --slug unread "$(printf '%s\n' x 'more')"
  assert_success
  assert_output --partial "row lv-2 on level was not read, so the item's task is not on it"
  [ "$(field "$(item running unread)" row)" = level:lv-2 ]
}

@test "--row refuses an id that is not an open row, a row a live item names and a project with no board, writing nothing" {
  story_notes
  touch "$NOTES_FIXTURE/closed.lv-7"
  run "$AQ" add --running --project game --row lv-7 --slug shut "x"
  assert_failure; assert_output --partial "--row lv-7: not an open row on the level agent board: no open task matches"
  [ -z "$(item running shut)" ]
  "$AQ" add --running --project game --row lv-2 --slug first "x"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --running --project game --row lv-2 --slug second "y"
  assert_failure; assert_output --partial "--row lv-2: first already works that row; to take it over: agent-queue claim first"
  [ -z "$(item running second)" ]
  run grep -c ' start ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run "$AQ" add --running --project elsewhere --row el-1 --slug no-board "z"
  assert_failure; assert_output --partial "--row el-1: elsewhere has no agent board"
  [ -z "$(item running no-board)" ]
}

# One door from board to queue (ar-7240): --row links the row a --running session works; any other add
# naming a row would start it, which is promote's, so it queues nothing, starts nothing and names promote.
@test "--row without --running queues nothing, leaves the row as it is and names fleet-dispatch promote; --running --row still links" {
  story_notes
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --row lv-2 --slug bare "feat(menu): the row's work"
  assert_failure 5
  assert_output --partial "nothing queued: --row without --running would start board row lv-2"
  assert_output --partial "fleet-dispatch promote --project level --profile bnb --agent --row lv-2"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/*/*-bare.md 2>/dev/null)" ] || fail "a bare --row add wrote an item"
  run grep -cE ' ptask level --owner agent (add|start|run) ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ ! -e "$AGENT_QUEUE_DIR/admission.jsonl" ] || fail "a bare --row add reached admission"
  # NEGATIVE CONTROL: the same add with --running is a session's record of its row, and links it.
  run "$AQ" add --running --project level --row lv-2 --slug linked "feat(menu): the row's work"
  assert_success
  assert_line "story lv-2 on the level agent board"
  [ "$(field "$(item running linked)" row)" = level:lv-2 ]
}

# ar-7277: the promote ledger counts every door, so a session's own --running --row record writes the promote
# stage's step with door=self; the refused bare --row and a --running add of no row write none.
@test "a --running --row record writes promote promoted door=self; a bare --row and a rowless --running write none" {
  story_notes
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --row lv-2 --slug bare "feat(menu): the row's work"
  assert_failure 5
  run "$AQ" add --running --project level --slug rowless "feat(menu): own story"
  assert_success
  run grep -c -- '--stage promote' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run "$AQ" add --running --project level --row lv-2 --slug linked "feat(menu): the row's work"
  assert_success
  assert_called "ingest record --stage promote --action promoted --from level --id lv-2 --item linked --to running --why door=self -- feat(menu): the row's work"
  run grep -c -- '--stage promote' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # A title that names an open row links it, but is no --row: no promote step.
  run "$AQ" add --running --project game --slug named "fix(menu): close it for good (lv-3)"
  assert_success
  run grep -c -- '--stage promote' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "--row links a row moved to the caller's game, which its code no longer names; open on neither is refused" {
  story_notes
  # ar-9 was moved from arena to level: it keeps its id, so the code sheet (arena) no longer has it.
  touch "$NOTES_FIXTURE/closed.arena.ar-9"
  run "$AQ" add --running --project level --row ar-9 --slug moved "x"
  assert_success
  assert_line "story ar-9 on the level agent board"
  f="$(item running moved)"
  [ "$(field "$f" project)" = level ]
  [ "$(field "$f" row)" = level:ar-9 ]
  # Negative control: a row still on its code's sheet links there, whichever game the caller named.
  run "$AQ" add --running --project level --row ar-8 --slug by-code "y"
  assert_success
  [ "$(field "$(item running by-code)" row)" = arena:ar-8 ]
  touch "$NOTES_FIXTURE/closed.arena.ar-7" "$NOTES_FIXTURE/closed.level.ar-7"
  run "$AQ" add --running --project level --row ar-7 --slug nowhere "z"
  assert_failure; assert_output --partial "--row ar-7: not an open row on the arena agent board"
  [ -z "$(item running nowhere)" ]
}

@test "a title whose subject is one open row works that row; a mention, a closed row, two ids or an --epic file a story as before" {
  story_notes
  run "$AQ" add --running --project game --slug named "fix(menu): close it for good (lv-2)"
  assert_success
  assert_output --partial "named works row lv-2, which its title names"
  [ "$(field "$(item running named)" row)" = level:lv-2 ]
  run grep -c ' add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # NEGATIVE CONTROLS: each of these files its own story (the stub mints lv-9, lv-10 and on).
  touch "$NOTES_FIXTURE/closed.lv-7"
  "$AQ" add --project level --slug said "fix(menu): redo the layout after lv-3 lands"
  [ "$(field "$(item queued said)" row)" = level:lv-9 ]
  "$AQ" add --project level --slug shut "lv-7: fix the menu again"
  [ "$(field "$(item queued shut)" row)" = level:lv-10 ]
  "$AQ" add --project level --slug two "lv-3: fix(menu) beside (lv-4)"
  [ "$(field "$(item queued two)" row)" = level:lv-11 ]
  "$AQ" add --project level --epic lv-5 --slug epic "feat(menu): under its epic (lv-3)"
  [ "$(field "$(item queued epic)" row)" = level:lv-12 ]
  run grep -c ' start lv-3' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A bracketed id mid-title only mentions its row; one that ends the title is its subject (ar-5461).
  "$AQ" add --project level --slug mid "fix(menu): move (lv-6) aside and redo the layout"
  [ "$(field "$(item queued mid)" row)" = level:lv-13 ]
  run grep -c ' start lv-6' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  "$AQ" add --project level --slug end "fix(menu): redo the layout [lv-6]."
  [ "$(field "$(item queued end)" row)" = level:lv-6 ]
}

# ar-10697: a title that names an epic linked the epic as the item's row, so return --drop dropped the epic.
@test "an add whose title names an epic files a row of its own, and return --drop never drops the epic (ar-10697)" {
  story_notes
  echo '{"rows":[{"project":"level","id":"lv-5","type":"epic","state":"open"},{"project":"level","id":"lv-2","type":"fix","state":"open"}]}' > "$NOTES_FIXTURE/board.json"
  run "$AQ" add --project level --from shepherd --slug epicnamed "fix(menu): close it for good (lv-5)"
  assert_success
  assert_output --partial "names epic lv-5, which is no item's row"
  refute_output --partial "works row lv-5"
  [ "$(field "$(item queued epicnamed)" row)" = level:lv-9 ]
  run grep -cE ' (start|run) lv-5' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" return epicnamed --why "not wanted" --drop
  assert_success
  assert_called "ptask level --owner agent drop lv-9"
  run grep -cE ' (drop|done|unstart) lv-5' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  # A by-hand add that names the epic is not told to --takes it either: landing would close the epic.
  run "$AQ" add --project level --from session --slug epicwarn "fix(menu): redo the layout again (lv-5)"
  assert_success
  refute_output --partial "pass --takes lv-5"
  [ "$(field "$(item queued epicwarn)" row)" != level:lv-5 ]
  # NEGATIVE CONTROL: a fix row in the same feed is still the row a title names.
  run "$AQ" add --running --project game --slug rownamed "fix(menu): close it for good (lv-2)"
  assert_success
  assert_output --partial "rownamed works row lv-2, which its title names"
  [ "$(field "$(item running rownamed)" row)" = level:lv-2 ]
}

@test "--row takes one row id, on one item, with no story options" {
  story_notes
  : > "$NOTES_FIXTURE/calls.log"
  printf '%s\n' '## Phases' '- [ ] P1 one' > "$SANDBOX/p.md"
  run "$AQ" add --plan "$SANDBOX/p.md" --project game --row lv-2
  assert_failure; assert_output --partial "--row links one item"
  run "$AQ" add --project game --row menus --slug a "x"
  assert_failure; assert_output --partial "--row is a row id"
  run "$AQ" add --project game --row lv-2 --epic lv-3 --slug b "x"
  assert_failure; assert_output --partial "--row links a row already filed"
  run "$AQ" add --project game --row lv-2 --from board:level:lv-2 --slug c "x"
  assert_failure; assert_output --partial "not --from board:level:lv-2"
  run grep -c ' start ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "a board item and a project with no lab sheet file no story; a board item's row is its origin" {
  story_notes
  "$AQ" add --project game --from board:level:lv-2 --slug promoted "x"
  "$AQ" add --project game --slug no-lab "y"
  # The item's own chain event is the one notes call.
  run grep -c '^notes ptask' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  [ "$(jq -r .row <<<"$("$AQ" show promoted --json)")" = level:lv-2 ]
  [ "$(jq -r '.row // "none"' <<<"$("$AQ" show no-lab --json)")" = none ]
  run "$AQ" add --project game --epic menus --slug bad "z"
  assert_failure; assert_output --partial "--epic is a row id"
}

# A repo with no sheet of its own names the board it files on (dotfiles-private -> agent-runtime): the
# item stays on its own project and checkout, and its row lives on that board. NEGATIVE CONTROL: before
# the board key, app filed nothing and --row on it was refused.
@test "a project with no sheet files its story and links --row on the board its board key names" {
  story_notes
  jq '.trackers.app.board = "level"' "$AGENT_QUEUE_PROJECT_MAP" > "$SANDBOX/m.json" && mv "$SANDBOX/m.json" "$AGENT_QUEUE_PROJECT_MAP"
  run "$AQ" add --project app --slug overlay "fix(hooks): the overlay's work"
  assert_success
  assert_line "story lv-9 on the level agent board"
  f="$(item queued overlay)"
  [ "$(field "$f" project)" = app ]
  [ "$(field "$f" row)" = level:lv-9 ]
  [ "$(field "$f" profile)" = bnb ]
  run grep '^notes --profile' "$NOTES_FIXTURE/calls.log"
  assert_line --index 1 "notes --profile bnb ptask level --owner agent add --detail=item: overlay -- fix(hooks): the overlay's work #high"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --running --project app --row lv-2 --slug linked "x"
  assert_success
  assert_line "story lv-2 on the level agent board"
  [ "$(field "$(item running linked)" row)" = level:lv-2 ]
  [ "$(field "$(item running linked)" project)" = app ]
  run "$AQ" add --running --project app --row lv-2 --slug twice "y"
  assert_failure; assert_output --partial "--row lv-2: linked already works that row"
  "$AQ" move linked done --status ok >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project app --slug linked --repeat "again"
  assert_success
  assert_line "story lv-2 on the level agent board"
  run grep -c ' add ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

@test "every item write appends one queue event naming the item, its row and its PR" {
  story_notes
  "$AQ" add --project game --from board:level:lv-2 --slug chain "x" >/dev/null
  "$AQ" set chain pr=o/r#7 merged=0123abcd >/dev/null
  "$AQ" move chain running >/dev/null
  "$AQ" move chain done --status ok >/dev/null
  "$AQ" add --project game --from board:level:lv-3 --slug gone "y" >/dev/null
  "$AQ" drop gone >/dev/null
  run grep -o 'ingest record --stage queue --action [a-z-]* --from level --item [a-z]* --id [a-z0-9-]*' "$NOTES_FIXTURE/calls.log"
  assert_output - <<'OUT'
ingest record --stage queue --action item-added --from level --item chain --id lv-2
ingest record --stage queue --action item-set --from level --item chain --id lv-2
ingest record --stage queue --action item-moved --from level --item chain --id lv-2
ingest record --stage queue --action item-moved --from level --item chain --id lv-2
ingest record --stage queue --action item-added --from level --item gone --id lv-3
ingest record --stage queue --action item-cancelled --from level --item gone --id lv-3
OUT
  run grep -c -- '--action item-moved .*--pr o/r#7 .*--to done --why running -> done (ok)' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "an item write never fails on its event: a notes that cannot record leaves the write standing" {
  printf '#!/usr/bin/env bash\n# the board still reads, or the start would hold (ar-11125)\ncase " $* " in *" board --json "*) echo "{\\"rows\\": []}" ;; *) exit 1 ;; esac\n' > "$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$AQ" add --project game --from board:level:lv-2 --slug sturdy "fix(x): y"
  assert_success
  assert_output --partial "notes row parse failed, so sturdy is untyped"
  [ -z "$(field "$(item queued sturdy)" type)" ]
  # Its row (from: board:) is marked too; that write failing warns and the move stands (mark_row).
  run "$AQ" move sturdy running
  assert_success
  assert_line "sturdy: queued -> running"
  # The event it could not record is said, never dropped silently (chain_event, ar-7246).
  assert_line "chain_event: queue item-moved not recorded: notes ingest record failed"
  assert_output --partial "board row lv-2 on level not marked run"
  [ -n "$(item running sturdy)" ]
}

# real_notes_game -- the real notes (NOTES_BIN, built by CI's notes-bin job for the notes bats job) on a sandbox vault with an empty
# game board (code gm, profile personal); skips when there is no built notes.
real_notes_game() {
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"; export AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch"}' # a hand start: dispatch's pull, and the person's own rows
  # fleet-dispatch reads gates through `agent-queue` (promote) and the stage holds through `agent-hold` (pull-after) on PATH; CI has no stowed copy.
  ln -sf "$AQ" "$SANDBOX/bin/agent-queue"; ln -sf "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"
  dir="$HOME/.notes/lab/projects/current/game"
  mkdir -p "$dir" "$HOME/.config/notes"
  : >"$dir/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' >"$dir/README.md"
  export PROJECT_MAP_FILE="$AGENT_QUEUE_PROJECT_MAP" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  jq -n --arg r "$REPO" '{paths: {($r): "game"}, trackers: {game: {code: "gm", lab: "personal"}}}' >"$AGENT_QUEUE_PROJECT_MAP"
}

# gm_row <words> -> the raw line of the one open row on the game board whose title holds <words>.
gm_row() { notes --profile personal ptask game --owner agent list | awk -F'\t' -v w="$1" 'index($4, w) { print $4 }'; }

# The row is the task's record (ar-2927), against the real notes and a sandbox vault: an item's body
# is its row's brief, so a return loses nothing, the next promote briefs the new item from the row,
# and an edit rewrites the row first. NEGATIVE CONTROL: before ar-2927 the re-promoted body was the
# row line alone. CI's notes bats job runs the notes the notes-bin job built, as NOTES_BIN (ci_gate.bats checks it is listed).
@test "end to end: a returned item's brief comes back from its row on the next promote, and edit rewrites the row" {
  real_notes_game
  tail=$'goal: one record per task\n\n- a list\n  - nested\n\n```sh\n    echo hi\n```\n## Phases\n- [ ] P1 one'
  run "$AQ" add --project game --slug title -- $'feat(menu): the title screen\n'"$tail"
  assert_success
  assert_line 'story gm-1 on the game agent board'
  # the checklist in the brief is no row of its own
  run notes --profile personal ptask game --owner agent list
  refute_output --partial 'P1 one'

  run "$AQ" return title --why "over the cap"
  assert_success
  raw="$(notes --profile personal ptask game --owner agent list | awk -F'\t' '$4 ~ /id:gm-1 / { print $4 }')"
  [[ "$raw" == '- [ ] feat(menu): the title screen'* ]] || fail "row not back open: $raw"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile personal --agent --raw "$raw"
  assert_success
  assert_output --partial 'queued game: gm-1'
  f="$(item queued gm-1)"
  body="$(awk 'f { print } $0 == "---" { f = 1 }' "$f")"
  [ "$(head -1 <<<"$body")" = "${raw#- \[ \] }" ] || fail "first line: $body"
  [ "$(tail -n +2 <<<"$body")" = "$tail" ] || fail "the brief did not come back whole: $body"

  run "$AQ" edit gm-1 $'feat(menu): the title screen\nnew brief'
  assert_success
  [ "$(notes board --json | jq -r '.rows[] | select(.id == "gm-1") | .details | join("\n")')" = "new brief" ] ||
    fail "row not rewritten: $(cat "$dir/README.md")"
  [ "$(awk 'f { print } $0 == "---" { f = 1 }' "$f")" = $'feat(menu): the title screen\nnew brief' ]
}

# ar-10828: ucp-4704, an urgent human bug's fix row, was filed #normal by the approved plan's add and
# waited six days for the scheduled cut. The real notes routes the row into the locked window and the
# real release-cut picks it up; only GitHub and the project hooks are stubs.
@test "end to end: an urgent human bug's approved plan files its fix row #urgent and the next patch cut takes it" {
  real_notes_game
  locked_sprint
  printf '%s\n' '# Crash on load' '' '## Phases' '- [ ] P1 fix the crash on load (urgent)' \
    '- [ ] P2 release the fix (after 1; needs the fix)' >"$SANDBOX/crash.md"
  plan_add crash
  assert_success
  fix="$(notes board --json | jq -c '[.rows[] | select(.project == "game" and (.text | contains("fix the crash")))] | .[0]')"
  [ "$(jq -r .priority <<<"$fix")" = urgent ] || fail "the fix row is not #urgent: $(cat "$dir/README.md")"
  grep -qF ' #normal ' <<<"$(grep -F 'release the fix' "$dir/README.md")" || fail "the unmarked phase moved off #normal: $(cat "$dir/README.md")"
  close_and_cut "$(jq -r .id <<<"$fix")"
}

# A taken row keeps the priority it was filed at, so the mark on its phase has to raise the row itself.
@test "end to end: an (urgent) mark raises the row a phase takes, and one added to an already filed plan" {
  real_notes_game
  local f
  for f in load save; do
    notes --profile personal ptask game --owner agent add --detail "goal: the game loads" --detail "check: the load test passes" \
      -- "fix($f): the $f crash #size/s #normal" >/dev/null
  done
  # the two marks a patch cut reads off a fix row
  marks() { notes board --json | jq -r --arg id "$1" '.rows[] | select(.id == $id) | "\(.priority) \(.tags | index("interrupt") != null)"'; }

  printf '%s\n' '# Load crash' '' '## Phases' '- [ ] P1 fix the load crash takes gm-1 (urgent)' >"$SANDBOX/load.md"
  plan_add load
  assert_success
  [ "$(marks gm-1)" = 'urgent true' ] || fail "the taken row: $(cat "$dir/README.md")"

  printf '%s\n' '# Save crash' '' '## Phases' '- [ ] P1 fix the save crash takes gm-2' >"$SANDBOX/save.md"
  plan_add save
  assert_success
  [ "$(marks gm-2)" = 'normal false' ] || fail "an unmarked take moved its row: $(cat "$dir/README.md")"
  sed -i 's/takes gm-2/& (urgent)/' "$SANDBOX/save.md"   # the add ended the line in its row mark
  plan_add save
  assert_output --partial 'raised row game:gm-2'
  [ "$(marks gm-2)" = 'urgent true' ] || fail "the filed row, $output: $(cat "$dir/README.md")"
}

@test "end to end: an (urgent) mark on a locked sprint's row is reported to the human, not written" {
  real_notes_game
  locked_sprint "fix(load): the load crash #size/s #normal"
  printf '%s\n' '# Load crash' '' '## Phases' '- [ ] P1 fix the load crash takes gm-3 (urgent)' >"$SANDBOX/load.md"
  plan_add load
  assert_success
  assert_output --partial 'row game:gm-3 (load-p1) is not raised to #urgent'
  grep -qF ' #normal ' <<<"$(grep -F 'id:gm-3' "$dir/README.md")" || fail "a session reprioritized a sprint row: $(cat "$dir/README.md")"
}

@test "ar-2943: a session's add names its priority; an add by hand keeps the high default" {
  CLAUDE_CODE_SESSION_ID=sid-a run "$AQ" add --project game --slug s1 "bare from a session"
  assert_failure
  assert_output --partial "a session's add passes --priority"
  AGENT_CALLER_FAKE= AGENT_QUEUE_ITEM=u1 run "$AQ" add --project game --slug s2 "bare from a dispatched session"
  assert_failure
  plan_fixture
  AGENT_CALLER_FAKE= AGENT_QUEUE_ITEM=u1 run "$AQ" add --plan "$SANDBOX/my-plan.md" --project game
  assert_failure
  assert_output --partial "a session's add passes --priority"
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued")" ]
  CLAUDE_CODE_SESSION_ID=sid-a run "$AQ" add --project game --priority low --slug s3 "named by the session"
  assert_success
  [ "$(field "$(item queued s3)" priority)" = low ]
  CLAUDE_CODE_SESSION_ID=sid-a run "$AQ" add --project game --running --slug s4 "the session's own task"
  assert_success
  # a human channel names its want, not a priority, and an emptied session env counts as none
  CLAUDE_CODE_SESSION_ID=sid-a run "$AQ" add --project game --want voice --slug s6 "a want said aloud"
  assert_success
  CLAUDE_CODE_SESSION_ID= AGENT_QUEUE_ITEM= run "$AQ" add --project game --slug s7 "a script that cleared the session"
  assert_success
  [ "$(field "$(item queued s7)" priority)" = high ]
  # negative control: the same bare add by hand, with no session around it, files high
  run "$AQ" add --project game --slug s5 "bare by hand"
  assert_success
  [ "$(field "$(item queued s5)" priority)" = high ]
}

# twinkling-soaring-hinton P5: notes sends a session's agent add to the outbox and exits 4. A board-only
# add from a session (a held follow-up) then has no row, and says so; the plan's own row and the
# item's own story row name their origin, so notes writes them directly.
@test "a session's held follow-up that notes inboxes (exit 4) is reported as inboxed, with no row" {
  story_notes
  unset AGENT_CALLER_FAKE
  echo 4 > "$NOTES_FIXTURE/story.rc"
  echo "inboxed: follow-up" > "$NOTES_FIXTURE/story.out"
  : > "$NOTES_FIXTURE/calls.log"
  rc=0; out=$("$AQ" add --project level --from shepherd --slug nudge "fix(menu): a filer's follow-up" 2>"$SANDBOX/err") || rc=$?
  assert_equal "$rc" 5
  assert_equal "$out" "inboxed nudge -> inbox"
  grep -qF "notes sent it to the outbox" "$SANDBOX/err"
  run grep -c ' ptask level --owner agent start ' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# ar-7422: a hand session's own story row takes notes' one intake path, so while inbox-triage reads the
# outbox it waits there (exit 4) and the item is recorded with no row and `intake:`, since intake decides
# its row (backfill-briefs files none); no flag files it past intake.
@test "a hand session's --running add whose story row notes sends to the outbox is recorded with no row and intake:; --checked is gone" {
  story_notes
  unset AGENT_CALLER_FAKE
  echo 4 > "$NOTES_FIXTURE/story.rc"
  echo 'inboxed: - [ ] #p:level fix(menu): the session'"'"'s own work' > "$NOTES_FIXTURE/story.out"
  run "$AQ" add --project level --running --slug mine "fix(menu): the session's own work"
  assert_success
  assert_output --partial "goes to the outbox for triage"
  [ -z "$(field "$(item running mine)" row)" ] || fail "the item has a row"
  [ -n "$(field "$(item running mine)" intake)" ] || fail "the item records no intake:"
  # NEGATIVE CONTROL: a row notes files at once is the item's row, and the item records no intake:.
  rm -f "$NOTES_FIXTURE/story.rc" "$NOTES_FIXTURE/story.out"
  run "$AQ" add --project level --running --slug filed "fix(menu): filed at once"
  assert_success
  [ -z "$(field "$(item running filed)" intake)" ] || fail "a filed row's item records intake:"
  run "$AQ" add --project level --running --checked dm-4 --slug other "fix(menu): more"
  assert_failure
  assert_output --partial "unknown option: --checked"
}

@test "a story row for work already on the ledger and a plan's rows name their origin, new work and a want name none" {
  story_notes
  unset AGENT_CALLER_FAKE
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --slug own --running "feat(menu): own row"
  assert_success
  assert_called "ptask level --owner agent add --detail=item: own --origin agent-queue -- feat(menu): own row"
  # NEGATIVE CONTROL: a queued add is new work, so its row names no origin and the pause judges it by its writer
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --slug later --from human "feat(menu): later row"
  assert_success
  assert_called "ptask level --owner agent add --detail=item: later -- feat(menu): later row #high"
  # A queued add that continues work already on the ledger names it (story_owed): agent-land's
  # merge-owed step, dispatch's validate or adopt of an open PR.
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_CALLER_FAKE='{"kind":"land"}' run "$AQ" add --project level --slug deploy-1 --from item:own "chore(deploy): restart it"
  assert_success
  assert_called "ptask level --owner agent add --detail=item: deploy-1 --origin agent-queue -- chore(deploy): restart it #high"
  for f in auto:validate auto:adopt; do
    : > "$NOTES_FIXTURE/calls.log"
    AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project level --slug "owed-${f#auto:}" --from "$f" "chore(menu): owed by $f"
    assert_success
    assert_called "ptask level --owner agent add --detail=item: owed-${f#auto:} --origin agent-queue -- chore(menu): owed by $f #high"
  done
  # --why is the story row's #why/ reason, which the intake gate reads (ar-7919); with none, the add carries no --why.
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project level --slug why-1 --from auto:validate --why sot "chore(menu): with a reason"
  assert_success
  # sot is a normal reason (priority-reasons.tsv): an add that names no priority files at its reason's, never the #high default notes refuses.
  assert_called "ptask level --owner agent add --detail=item: why-1 --origin agent-queue --why sot -- chore(menu): with a reason #normal"
  [ "$(field "$(item queued why-1)" priority)" = normal ]
  # NEGATIVE CONTROL: a named priority of another level than the reason's is refused before anything is written, never
  # queued row-less (ar-9974: --priority normal --why blocks-work queued an item notes gave no row).
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --project level --slug why-2 --from human --priority normal --why blocks-work "chore(menu): mixed reason"
  assert_failure
  assert_output --partial "--why blocks-work is a #high reason, but --priority is normal"
  [ -z "$(item queued why-2)" ]
  run grep -c -- '--owner agent add' "$NOTES_FIXTURE/calls.log"
  assert_output 0
  run "$AQ" add --project level --slug why-3 --from human --priority normal --why no-such "chore(menu): unknown reason"
  assert_failure
  assert_output --partial "--why no-such is no reason"
  [ -z "$(item queued why-3)" ]
  # NEGATIVE CONTROL: an epic's verify add is new work, so the cap holds its row (the 2026-11-29 side door).
  : > "$NOTES_FIXTURE/calls.log"
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' run "$AQ" add --project level --slug verify-1 --from auto:epics --tags verify "check(epics): verify it"
  assert_success
  assert_called "ptask level --owner agent add --detail=item: verify-1 -- check(epics): verify it #high"
  printf '# P\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/orig.md"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AQ" add --plan "$SANDBOX/orig.md" --project level --from auto:plans --priority low
  assert_success
  # The phase brief is three lines (ar-10634), so the add's flags and words follow its check: line.
  run grep -- '^check: ' "$NOTES_FIXTURE/calls.log"
  assert_output --partial " --detail=item: orig-p1 --origin plan -- "
  # A filer that does name one keeps it.
  assert_output --partial "one (P1, P) #low"
}

# ar-9798: an analysis stream queues its next pass while the current pass's row is still open (analysis-streams.md),
# held on a time. notes read "pass 10" and "pass 9" as one title (a number is no title word), so the held add
# was linked to pass 9's running row and gated it with #at; no pass 10 line was filed.
@test "end to end: the next pass held on a time is filed for triage on its own, and pass 9's running row takes no gate" {
  real_notes_game
  words='run the usage-cleanup skill; the baseline is'
  run "$AQ" add --project game --running --slug usage-cleanup-p9 "chore(usage): usage-cleanup pass 9: $words"
  assert_success
  p9="$(gm_row 'pass 9:')"
  [[ "$p9" == '- [/] '* ]] || fail "pass 9's row is not started: $p9"
  unset AGENT_CALLER_FAKE # the running pass's session queues the next: its follow-up goes to the outbox for triage
  run "$AQ" add --project game --from shepherd --priority high --slug usage-cleanup-p10 --tags at:2026-12-22T09:00 "chore(usage): usage-cleanup pass 10: $words"
  assert_failure 5
  assert_output --partial 'inboxed usage-cleanup-p10 -> inbox'
  refute_output --partial "$(grep -o 'id:gm-[0-9]*' <<<"$p9" | sed 's/id:/game:/')"
  run awk '/^## / { s = $0 } index($0, "usage-cleanup pass 10") { print s }' "$dir/README.md"
  assert_output '## Inbox' # its own line, for intake to file as a row
  [[ "$(gm_row 'pass 9:')" != *'#at/'* ]] || fail "pass 9's row took the gate: $(gm_row 'pass 9:')"
  # NEGATIVE CONTROL: words notes still matches to the running row (the same pass again) are refused with
  # exit 8 (AQ_EX_OWNED), and that row stays ungated; before ar-9798 this printed held -> pass 9's row.
  run "$AQ" add --project game --from shepherd --priority high --slug usage-cleanup-p9b --tags at:2026-12-22T09:00 "chore(usage): usage-cleanup pass 9: $words"
  assert_failure 8
  assert_output --partial 'is not held: its words name a row already started'
  [[ "$(gm_row 'pass 9:')" != *'#at/'* ]] || fail "pass 9's row took the gate: $(gm_row 'pass 9:')"
}

# The held-Tasks invariant end to end (plan ar-10439 P4): a held writer's row waits in ## Waiting, off the board's
# rows, and a held row written onto Tasks by hand fails `agent-queue held-tasks`. Only this sandbox's rows are read.

# gm_add <title> -- an agent row with its brief, filed by the real notes (ids run gm-1, gm-2, ...).
gm_add() {
  notes --profile personal ptask game --owner agent add --detail "goal: $1 works" --detail 'check: its test passes' -- "$1 #size/s" >/dev/null
}

# gm_ids <section> -- the ids `notes board --json --waiting` lists in rows or waiting, one line.
gm_ids() { notes board --json --waiting | jq -r --arg s "$1" '[.[$s][]?.id] | join(" ")'; }

@test "end to end: a return re-gates the row after it into Waiting, off the board's rows, and it comes back once only when its gate clears" {
  real_notes_game
  gm_add 'fix(menu): the back button'
  gm_add 'feat(menu): the settings page'
  # Queued as dispatch's pull, which files no story row of its own: each item works the row set on it.
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' "$AQ" add --project game --from shepherd --slug ra "a" >/dev/null 2>&1
  AGENT_CALLER_FAKE='{"kind":"dispatch"}' legacy rb "after: ra" --project game --from shepherd "b" 2>/dev/null
  "$AQ" set ra row=game:gm-1 >/dev/null
  "$AQ" set rb row=game:gm-2 >/dev/null
  CLAUDE_CODE_SESSION_ID=sess-9 run "$AQ" return ra --why "out of focus"
  assert_success
  # The held writer's row is in Waiting with its gate and brief, and no board view lists it.
  assert_equal "$(gm_ids rows)" gm-1
  assert_equal "$(gm_ids waiting)" gm-2
  grep -q 'settings page .*#after/gm-1' <<<"$(awk '/^## Waiting/ { w = 1 } /^## Tasks/ { w = 0 } w' "$dir/README.md")" || fail "gm-2 is not waiting on gm-1: $(cat "$dir/README.md")"
  grep -qxF '  goal: feat(menu): the settings page works' "$dir/README.md" || fail "the brief was lost: $(cat "$dir/README.md")"
  run notes --profile personal ptask game --owner agent list
  refute_output --partial 'settings page'
  run "$AQ" held-tasks
  assert_success
  assert_output --partial 'held-tasks: no Tasks row waits on an after, at or ask gate'

  # Its gate still holds (gm-1 is open), so a release pass moves nothing.
  run "$AQ" release-waiting
  assert_success
  assert_equal "$(gm_ids waiting)" gm-2

  # gm-1 closes: the next pass releases gm-2 whole onto Tasks, and a second pass moves it no further.
  notes --profile personal ptask game --owner agent "done" gm-1 --proof pr:o/r#42 >/dev/null
  run "$AQ" release-waiting
  assert_success
  assert_output 'released game gm-2: its gates cleared'
  assert_equal "$(gm_ids waiting)" ''
  [[ " $(gm_ids rows) " == *" gm-2 "* ]] || fail "gm-2 is not on Tasks: $(cat "$dir/README.md")"
  run "$AQ" release-waiting
  assert_success
  assert_output ''
  [ "$(grep -c 'id:gm-2 ' "$dir/README.md")" = 1 ] || fail "gm-2 was written twice: $(cat "$dir/README.md")"
  grep -qxF '  goal: feat(menu): the settings page works' "$dir/README.md" || fail "the brief was lost: $(cat "$dir/README.md")"
  run "$AQ" held-tasks
  assert_success
}

# 2026-12-20 (ar-10764): ar-10666's gate closed at 07:11Z and the pass that moves such a row to Tasks ran at 07:17Z;
# between them promote --row read Tasks alone and said "not on the agent-runtime agent board".
@test "end to end: promote --row finds a plan phase's row in Waiting: its open gate refuses it by name, and once that row closes it is queued with its brief" {
  real_notes_game
  local fd=("$REPO_ROOT/.local/bin/fleet-dispatch" promote --project game --profile personal --agent --row)
  printf '# M\n\n## Phases\n\n- [ ] P1 fix(menu): the back button\n- [ ] P2 feat(menu): the settings page (after 1; needs the button)\n' >"$SANDBOX/menu.md"
  run "$AQ" add --plan "$SANDBOX/menu.md" --project game --phase P1,P2 --repeat --from shepherd
  assert_success
  assert_line 'held menu-p2 -> game:gm-2 (#after/gm-1)'
  assert_equal "$(gm_ids waiting)" gm-2

  # NEGATIVE CONTROL: gm-1 is open, so the row is refused for its gate, queues nothing and stays where it is.
  run "${fd[@]}" gm-2
  assert_failure
  assert_output --partial 'gm-2 waits on after gm-1 (open)'
  assert_equal "$(gm_ids waiting)" gm-2
  [ -z "$(item queued gm-2 2>/dev/null)" ] || fail "a gated row was queued"

  # gm-1 closes and no pass has run release-waiting: the row is still in Waiting, and its id finds it there.
  notes --profile personal ptask game --owner agent "done" gm-1 --proof pr:o/r#42 >/dev/null
  assert_equal "$(gm_ids waiting)" gm-2
  run "${fd[@]}" gm-2
  assert_success
  assert_output --partial 'queued game: gm-2'
  grep -q "^Phase 2 of the plan $SANDBOX/menu.md" "$(item queued gm-2)" || fail "the item has no brief: $(cat "$(item queued gm-2)")"
  assert_equal "$(gm_ids waiting)" ''
  [[ "$(gm_row 'settings page')" == '- [/] '* ]] || fail "gm-2 is not started on Tasks: $(cat "$dir/README.md")"
  [[ "$(gm_row 'settings page')" != *'#after/'* ]] || fail "the cleared gate is still on the row: $(gm_row 'settings page')"

  # NEGATIVE CONTROL: an id in neither section is still not on the board.
  run "${fd[@]}" gm-99
  assert_failure
  assert_output --partial 'gm-99 is not on the game agent board'
}

# 2026-12-21 (ar-11149): pull-after read the board's rows alone, so a plan's next phase, held in Waiting, sat until a
# pass ran release-waiting.
@test "end to end: pull-after queues the phase gated on the closed row out of Waiting, and leaves there a later phase and a later release's row" {
  real_notes_game
  printf '# M\n\n## Phases\n\n- [ ] P1 fix(menu): the back button\n- [ ] P2 feat(menu): the settings page (after 1; needs the button)\n- [ ] P3 feat(menu): the sound page (after 2; needs the settings page)\n' >"$SANDBOX/menu.md"
  run "$AQ" add --plan "$SANDBOX/menu.md" --project game --phase P1,P2,P3 --repeat --from shepherd --priority low
  assert_success
  assert_line --partial '-> game:gm-2 (#after/gm-1)'
  assert_line --partial '-> game:gm-3 (#after/gm-2)'
  awk '{ print } $0 == "## Waiting" { print "- [ ] feat(menu): the credits #low #owner/agent #v2.0.0 #after/gm-1 <!-- id:gm-7 -->" }' \
    "$dir/README.md" >"$dir/README.new" && mv "$dir/README.new" "$dir/README.md"
  notes --profile personal ptask game --owner agent "done" gm-1 --proof pr:o/r#42 >/dev/null
  for id in gm-2 gm-3 gm-7; do [[ " $(gm_ids waiting) " == *" $id "* ]] || fail "$id is not in Waiting: $(cat "$dir/README.md")"; done

  # A refused add puts the row back in Waiting, un-started, its gate still on it. promote runs the add in
  # its own process, so the refusal is a queue it cannot write.
  chmod a-w "$AGENT_QUEUE_DIR/queued"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" pull-after gm-1
  chmod u+w "$AGENT_QUEUE_DIR/queued"
  assert_output --partial 'could not queue game row, un-started: gm-2 ('
  [[ " $(gm_ids waiting) " == *" gm-2 "* ]] || fail "the refused gm-2 is not back in Waiting: $(cat "$dir/README.md")"

  run "$REPO_ROOT/.local/bin/fleet-dispatch" pull-after gm-1
  assert_success
  assert_output --partial 'queued game: gm-2'
  assert_output --partial 'pull-after gm-1: gm-2 is low priority, so a pass starts it in its turn'
  [ -n "$(item queued gm-2)" ] || fail "gm-2 was not queued: $output"
  [[ "$(gm_row 'settings page')" == '- [/] '* ]] || fail "gm-2 is not started on Tasks: $(cat "$dir/README.md")"
  # NEGATIVE CONTROLS: gm-3 waits on gm-2, and gm-7 is aimed past the open v1.0.0; neither was tried.
  for id in gm-3 gm-7; do
    [[ " $(gm_ids waiting) " == *" $id "* ]] || fail "$id left Waiting: $(cat "$dir/README.md")"
    refute_output --partial "$id"
  done
}

@test "end to end: a held row written onto Tasks by hand fails held-tasks, naming its row and gate; cleared gates pass, an unread board is no pass" {
  real_notes_game
  gm_add 'fix(menu): the back button'
  mkdir -p "$HOME/.agent/asks/game"
  printf 'status: pending\n' >"$HOME/.agent/asks/game/Zz9.md"
  # Past every writer: the rows go straight under ## Tasks, as a writer that skipped `ptask wait` would leave them.
  awk '{ print } $0 == "## Tasks" {
    print "- [ ] fix(menu): waits on a row #after/gm-1 <!-- id:gm-7 -->"
    print "- [ ] fix(menu): waits on a time #at/2359 <!-- id:gm-8 -->"
    print "- [ ] fix(menu): waits on an ask #ask/Zz9 <!-- id:gm-9 -->"
  }' "$dir/README.md" >"$dir/README.new" && mv "$dir/README.new" "$dir/README.md"
  # The board's own rows list them: the check reads the physical Tasks, not a view that hides them.
  for id in gm-7 gm-8 gm-9; do [[ " $(gm_ids rows) " == *" $id "* ]] || fail "$id is not a board row: $(gm_ids rows)"; done
  run "$AQ" held-tasks
  assert_failure 1
  assert_line --partial 'game gm-7: a Tasks row held by #after/gm-1'
  assert_line --partial 'game gm-8: a Tasks row held by #at/2359 (pending)'
  assert_line --partial 'game gm-9: a Tasks row held by #ask/Zz9 (pending)'
  refute_line --partial 'game gm-1:'

  # NEGATIVE CONTROL: the same rows with every gate clear pass.
  notes --profile personal ptask game --owner agent "done" gm-1 --proof pr:o/r#42 >/dev/null
  sed -i 's|#at/2359|#at/1100|' "$dir/README.md"
  printf 'status: answered\n' >"$HOME/.agent/asks/game/Zz9.md"
  run "$AQ" held-tasks
  assert_success
  assert_output --partial 'held-tasks: no Tasks row waits on an after, at or ask gate'

  # A board that cannot be read is exit 2, never a clean board.
  printf '#!/usr/bin/env bash\nexit 1\n' >"$SANDBOX/bin/notes.fail"
  chmod +x "$SANDBOX/bin/notes.fail"
  mv "$SANDBOX/bin/notes.fail" "$SANDBOX/bin/notes"
  run "$AQ" held-tasks
  assert_failure 2
  assert_output --partial 'held-tasks: unreadable'
}
