#!/usr/bin/env bats
# agent-queue set: the fields it records and refuses, edit, a project rename, the end reason and the plan phases, review_fix and attribute.
# Everything lives in the sandbox HOME; tmux is the recording stub. The setup and fixtures are in common.bash beside it.
# shard-seconds: 9 (split from the old agent_queue.bats and agent_queue_part2.bats, pro rata to their measured seconds)

load 'common'

@test "an item that went to review with an end reason and then landed, or was cancelled, keeps none" {
  "$AQ" add --project game --running --slug w "w" >/dev/null
  "$AQ" move w review --end cut >/dev/null
  [ "$(field "$(item review w)" end_reason)" = cut ]
  "$AQ" move w done --status ok >/dev/null
  [ -z "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-w.md)" end_reason)" ]
  "$AQ" add --project game --running --slug x "x" >/dev/null
  "$AQ" move x review --end limit >/dev/null
  "$AQ" drop x >/dev/null
  [ -z "$(field "$(ls "$AGENT_QUEUE_DIR"/done/*/*-x.md)" end_reason)" ]
}

@test "an end reason is one of the known ones, in move and in set" {
  "$AQ" add --project game --running --slug e "e" >/dev/null
  run "$AQ" move e done --status failed --end tired
  assert_failure
  assert_output --partial 'end_reason is one of'
  run "$AQ" set e end_reason=tired
  assert_failure
  run "$AQ" set e end_reason=limit
  assert_success
  [ "$(field "$(item running e)" end_reason)" = limit ]
}

# ar-11809: fix-red hand-overs ran set tags="<read> cause:<hash>" at once, and each write dropped another's cause.
# tag reads the tags under the queue lock, so every concurrent add lands.
@test "concurrent tag adds of different causes on one item all land, and tag takes one off" {
  "$AQ" add --project game --running --slug own --tags "keep" "own" >/dev/null
  local pids=() h
  for h in c8cb0173 1c01785d 0a0a0a01 0b0b0b02; do
    "$AQ" tag own "+cause:$h" >/dev/null &
    pids+=("$!")
  done
  for h in "${pids[@]}"; do wait "$h"; done
  local tags
  tags=" $(field "$(item running own)" tags) "
  for h in keep cause:c8cb0173 cause:1c01785d cause:0a0a0a01 cause:0b0b0b02; do
    [[ "$tags" == *" $h "* ]] || fail "no $h in tags:$tags"
  done
  # -keep takes it off; +cause:c8cb0173 is there already, so it is not added twice.
  run "$AQ" tag own -keep +cause:c8cb0173
  assert_success
  assert_output --partial 'own: tags=cause:'
  tags="$(field "$(item running own)" tags)"
  [ "$(wc -w <<<"$tags")" -eq 4 ] && [[ " $tags " != *" keep "* ]] || fail "tags: $tags"
  # NEGATIVE CONTROL: a bare word is no edit, and a cause another live item owns is refused as set refuses it.
  run "$AQ" tag own cause:x
  assert_failure
  "$AQ" add --project game --running --slug other "other" >/dev/null
  run "$AQ" tag other +cause:1c01785d
  assert_failure
  [ -z "$(field "$(item running other)" tags)" ]
}

# ar-8502: a slug reaches only its active or newest finished item, so an older failed run of a reused slug
# never took its end_reason (a backfill of end_reason skipped 15 on 2026-12-08). --file names that run.
@test "set --file writes an older failed run of a reused slug and leaves the later runs alone" {
  "$AQ" add --project game --running --slug re "re" >/dev/null
  "$AQ" move re done --status failed >/dev/null
  "$AQ" add --project game --running --slug re "re again" >/dev/null
  "$AQ" move re done --status ok >/dev/null
  "$AQ" add --project game --running --repeat --slug re "re a third time" >/dev/null
  old="$("$AQ" list --json --state done | jq -r 'select(.slug == "re" and .status == "failed") | .file')"
  ok="$("$AQ" list --json --state done | jq -r 'select(.slug == "re" and .status == "ok") | .file')"
  [ -f "$old" ] && [ -f "$ok" ] && [ "$old" != "$ok" ]
  run "$AQ" set re --file "$old" end_reason=limit
  assert_success
  [ "$(field "$old" end_reason)" = limit ]
  [ "$("$AQ" list --json --state done | jq -r --arg f "$old" 'select(.file == $f) | .end_reason')" = limit ]
  [ -z "$(field "$ok" end_reason)" ]
  [ -z "$(field "$(item running re)" end_reason)" ]
  # NEGATIVE CONTROL: without --file the slug reaches the active run, not the older one.
  "$AQ" set re end_reason=cut >/dev/null
  [ "$(field "$(item running re)" end_reason)" = cut ]
  [ "$(field "$old" end_reason)" = limit ]
  # --file names a finished item of that slug, nothing else.
  "$AQ" add --project game --running --slug other "other" >/dev/null
  "$AQ" move other done --status failed >/dev/null
  run "$AQ" set re --file "$(done_item other)" end_reason=limit
  assert_failure
  assert_output --partial 'is not an item of re'
  run "$AQ" set re --file "$(item running re)" end_reason=limit
  assert_failure
  assert_output --partial 'is no finished item'
  run "$AQ" set re --file "$AGENT_QUEUE_DIR/done/nope/x-re.md" end_reason=limit
  assert_failure
  assert_output --partial 'no such item file'
  run "$AQ" set re --file "$old" pr=o/r#1   # its claim check reads the slug's own item, not this run
  assert_failure
  assert_output --partial 'reads the slug'"'"'s own item'
  [ -z "$(field "$old" pr)" ]
  [ "$(field "$(done_item other)" end_reason)" = stopped ]   # its close's default (ar-9764), not the refused limit
}

# ar-4215: fleet-triage triage reads proves_at with fromdateiso8601, so a time it cannot parse would hold nothing.
@test "set proves_at takes a UTC time and refuses any other shape" {
  "$AQ" add --project game --running --slug p "p" >/dev/null
  run "$AQ" set p proves_at=tomorrow
  assert_failure
  assert_output --partial 'proves_at is a UTC time'
  run "$AQ" set p proves_at=2026-11-31T12:00:00Z   # the right shape, no such day
  assert_failure
  run "$AQ" set p proves_at=2026-11-22T12:05:00Z
  assert_success
  [ "$(field "$(item running p)" proves_at)" = 2026-11-22T12:05:00Z ]
  [ "$("$AQ" list --json --state all | jq -r 'select(.slug == "p") | .proves_at')" = 2026-11-22T12:05:00Z ]
}

# ar-2779: the outcomes pass reads landed_by as <session>=<owner>/<repo>#<N> pairs; any other shape credits nothing.
@test "set landed_by takes <session>=<owner>/<repo>#<N> pairs and refuses any other shape" {
  "$AQ" add --project game --running --slug lb "lb" >/dev/null
  run "$AQ" set lb landed_by=sid-a
  assert_failure
  assert_output --partial 'landed_by is <session id>=<owner>/<repo>#<N> per PR'
  run "$AQ" set lb "landed_by=sid-a=o/r#4 sid-b=o/p#55"
  assert_success
  [ "$("$AQ" list --json --state all | jq -r 'select(.slug == "lb") | .landed_by')" = 'sid-a=o/r#4 sid-b=o/p#55' ]
}

@test "stats counts finished items by end reason, and leaves out the ones that name none" {
  "$AQ" add --project game --running --slug a "a" >/dev/null
  "$AQ" add --project game --running --slug b "b" >/dev/null
  "$AQ" add --project game --running --slug c "c" >/dev/null
  "$AQ" move a done --status failed --end limit >/dev/null
  "$AQ" move b done --status failed --end limit >/dev/null
  "$AQ" move c done --status cancelled >/dev/null   # names no end; a failed close would record stopped (ar-9764)
  run "$AQ" stats --json
  assert_success
  assert_equal "$(jq -c .by_end <<<"$output")" '{"limit":2}'
  run "$AQ" stats
  assert_output --partial 'ends:    limit 2'
}

@test "set refuses identity fields and records the rest, on a done item too" {
  "$AQ" add --project game --slug s "s"
  run "$AQ" set s slug=other
  assert_failure; assert_output --partial "not a settable field: slug"
  run "$AQ" set s queued=now
  assert_failure
  "$AQ" move s done --status ok
  run "$AQ" set s pr=https://example/pr/9 "note=a b c" report=https://example/report cost_usd=4.5 work_min=30
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/done/*/*-s.md)"
  [ "$(field "$f" pr)" = https://example/pr/9 ]
  [ "$(field "$f" cost_usd)" = 4.5 ]
  [ "$(field "$f" work_min)" = 30 ]
  [ "$(field "$f" report)" = https://example/report ]
  [ "$(field "$f" note)" = "a b c" ]
  # ar-2707: a title is settable, on a done item too, written on one line as add --title writes it.
  # NEGATIVE CONTROL: before ar-2707 this set failed "not a settable field: title".
  run "$AQ" set s $'title=  P2: every machine\tis a peer\nclone  '
  assert_success
  [ "$(field "$f" title)" = "P2: every machine is a peer clone" ]
  [ "$(sed -n '/^---$/,$p' "$f" | sed 1d)" = s ]
}

@test "edit replaces a queued item's task from args or stdin and keeps its header; refuses an empty task or a started or done item" {
  legacy r "tags: at:2030-01-01T09:00" --project game "expect 16.7"
  f="$(item queued r)"
  head="$(sed '/^---$/q' "$f")"
  run "$AQ" edit r "expect 85.0" "(17 of 20)"
  assert_success
  [ "$(sed -n '/^---$/,$p' "$f" | sed 1d)" = "expect 85.0 (17 of 20)" ]
  [ "$(sed '/^---$/q' "$f")" = "$head" ]
  printf 'line one\n---\nline three\n' | "$AQ" edit r
  [ "$(sed -n '/^---$/,$p' "$f" | sed 1d)" = $'line one\n---\nline three' ]
  [ "$(sed '/^---$/q' "$f")" = "$head" ]
  run "$AQ" show r
  assert_output --partial "line three"
  run "$AQ" edit r " "
  assert_failure; assert_output --partial "no task"
  AGENT_QUEUE_NOW=2030-01-01T09:00 "$AQ" move r running
  run "$AQ" edit r "too late"
  assert_failure; assert_output --partial "r is running: its session already has the brief"
  "$AQ" move r done --status ok
  run "$AQ" edit r "too late"
  assert_failure; assert_output --partial "nothing active with slug r"
  run "$AQ" edit nowhere "x"
  assert_failure
  # The row is the task's record: an item whose row is not on the board is refused, item untouched.
  "$AQ" add --project game --from "board:game:ar-9" --slug gone "old words"
  run "$AQ" edit gone "new words"
  assert_failure; assert_output --partial "its board row ar-9 is not open on game, so nothing was rewritten"
  [ "$(sed -n '/^---$/,$p' "$(item queued gone)" | sed 1d)" = "old words" ]
}

@test "a project rename moves the item's board origin with it, so agent-land closes the right row" {
  "$AQ" add --project game --from "board:game:fix the lobby: soon" --slug r "fix the lobby"
  run "$AQ" set r project=level "from=board:level:fix the lobby: soon"
  assert_success
  f="$(ls "$AGENT_QUEUE_DIR"/queued/*-r.md)"
  [ "$(field "$f" project)" = level ]
  [ "$(field "$f" from)" = "board:level:fix the lobby: soon" ]
}

@test "set refuses a project the registry does not know, or another spelling of one, and writes nothing" {
  "$AQ" add --project game --slug s "fix the lobby"
  run "$AQ" set s project=nowhere
  assert_failure
  assert_output --partial 'unknown project: nowhere'
  run "$AQ" set s project=g2 note=x
  assert_failure
  f="$(ls "$AGENT_QUEUE_DIR"/queued/*-s.md)"
  [ "$(field "$f" project)" = game ]
  [ -z "$(field "$f" note)" ]
}

@test "set phases= takes plan checklist numbers, as add --plan writes them, and refuses anything else" {
  "$AQ" add --project game --slug ph "Phase 3 of the plan" >/dev/null
  "$AQ" set ph phases=3,4 >/dev/null
  [ "$(field "$(item queued ph)" phases)" = "3 4" ]
  run "$AQ" set ph phases=P3
  assert_failure; assert_output --partial "phases is plan checklist numbers"
  [ "$(field "$(item queued ph)" phases)" = "3 4" ]
}

@test "an add --plan item keeps phases: on the line that carries its row when the plan gains phases above it; a mark lost is kept and said (ar-3190, ar-11368)" {
  story_notes
  printf '%s\n' '# gp' '## Phases' '- [ ] one' '- [ ] two (independent)' > "$SANDBOX/gp.md"
  AGENT_QUEUE_START=0 "$AQ" add --plan "$SANDBOX/gp.md" --project level --from shepherd --priority low >/dev/null
  f="$(item queued gp-p2)"
  [ "$(field "$f" phases)" = 2 ]
  one="$(grep -F -- '- [ ] one' "$SANDBOX/gp.md")" two="$(grep -F -- '- [ ] two' "$SANDBOX/gp.md")"
  [[ "$two" == *"<!-- row:"* ]] || fail "add --plan left no row id on its line: $two"
  # Two lines go in above it, and phase 1 is ticked with its PR: its line is phase 4 now.
  printf '%s\n' '# gp' '## Phases' "${one/\[ \]/[x]} (#12)" '- [ ] found a' '- [ ] found b' "$two" > "$SANDBOX/gp.md"
  run "$AQ" show gp-p2
  assert_success
  assert_line 'phases: 4'
  assert_output --partial "gp-p2: phases: 2 -> 4"
  # The start path reads it the same way: back to 2 by hand, then the move to running finds 4 again.
  sed -i 's/^phases: 4$/phases: 2/' "$f"
  "$AQ" move gp-p2 running >/dev/null 2>&1
  [ "$(field "$(item running gp-p2)" phases)" = 4 ]
  # Reworded, it is still the line that carries its row.
  sed -i 's/^- \[ \] two (independent)/- [ ] two, reworded (independent)/' "$SANDBOX/gp.md"
  run "$AQ" show gp-p2
  assert_line 'phases: 4'
  # NEGATIVE CONTROL: its mark lost, the item keeps its number and says why.
  sed -i 's/ <!-- row:[^ ]* -->//' "$SANDBOX/gp.md"
  run "$AQ" show gp-p2
  assert_success
  assert_line 'phases: 4'
  assert_output --partial "no line of $SANDBOX/gp.md carries its row"
  # A number set by hand holds while no line carries the row.
  "$AQ" set gp-p2 phases=5 >/dev/null
  run "$AQ" show gp-p2
  assert_line 'phases: 5'
}

@test "set review_fix= takes none or small, what a trainee's review changed before it landed the diff, and refuses anything else" {
  "$AQ" add --project game --slug rf "A trainee row" >/dev/null
  "$AQ" set rf review_fix=small >/dev/null
  [ "$(field "$(item queued rf)" review_fix)" = "small" ]
  run "$AQ" set rf review_fix=big
  assert_failure; assert_output --partial "review_fix is none or small"
  [ "$(field "$(item queued rf)" review_fix)" = "small" ]
}

@test "set owner= takes agent or human, the board row's owner that replaced lane (ar-7683), and refuses lane= and prose" {
  "$AQ" add --project game --slug ow "An owned row" >/dev/null
  "$AQ" set ow owner=human >/dev/null
  [ "$(field "$(item queued ow)" owner)" = "human" ]
  run "$AQ" set ow owner="ucp-4318 (Melee quarantine)"
  assert_failure; assert_output --partial "owner is agent or human"
  run "$AQ" set ow lane=agent
  assert_failure; assert_output --partial "not a settable field: lane"
  [ "$(field "$(item queued ow)" owner)" = "human" ]
}

@test "add files a repo with an owner under its owner, and set refuses the repo name" {
  run "$AQ" add --project tools --slug tool "x"
  assert_success
  [ "$(field "$(item queued tool)" project)" = cockpit ]
  run "$AQ" set tool project=tools
  assert_failure; assert_output --partial "unknown project: tools"
}

@test "add credits the sheet the item's row is on when it shares the checkout" {
  "$AQ" add --project game --from board:level:lv-3 --slug from-row "x"
  [ "$(field "$(item queued from-row)" project)" = level ]
  "$AQ" add --project tools --from board:cockpit:c-1 --slug from-owner-row "x"
  [ "$(field "$(item queued from-owner-row)" project)" = cockpit ]
  # Negative control: a row on a project in another checkout leaves the item where it was filed.
  "$AQ" add --project game --from board:app:a-1 --slug other-checkout "x"
  [ "$(field "$(item queued other-checkout)" project)" = game ]
}

@test "add --plan credits the sheet whose row code the plan's epic: line carries" {
  P="$SANDBOX/epic.md"
  printf '%s\n' '# Arena' '' 'epic: ar-12' '' '## Phases' '' '- [ ] P1 one' > "$P"
  run "$AQ" add --plan "$P" --project game --slug ep
  assert_success
  [ "$(field "$(item queued ep-p1)" project)" = arena ]
  printf '%s\n' 'epic: el-4' '## Phases' '- [ ] P1 one' > "$SANDBOX/far.md"
  "$AQ" add --plan "$SANDBOX/far.md" --project game --slug far
  [ "$(field "$(item queued far-p1)" project)" = game ]
  printf '%s\n' '## Phases' '- [ ] P1 one' > "$SANDBOX/none.md"
  "$AQ" add --plan "$SANDBOX/none.md" --project game --slug none
  [ "$(field "$(item queued none-p1)" project)" = game ]
}

@test "attribute credits the game that owns the most changed files and records every one touched" {
  "$AQ" add --project game --slug pr-a "x"
  run "$AQ" attribute pr-a <<<$'Assets/Arena/A.cs\nAssets/Arena/B.cs\nAssets/Level/L.cs\nAssets/Shared/S.cs'
  assert_success; assert_output "credited to arena (touches arena level)"
  f="$(item queued pr-a)"
  [ "$(field "$f" project)" = arena ]
  [ "$(field "$f" touches)" = "arena level" ]
  # A game's item stays in its repo's candidates: its own game's files can move it again.
  run "$AQ" attribute pr-a <<<'Assets/Level/L.cs'
  assert_output "credited to level (touches level)"
}

@test "attribute leaves the project on shared files, a tie, a prefix lookalike or a repo with no games" {
  "$AQ" add --project game --slug shared "x"
  run "$AQ" attribute shared <<<$'Assets/Shared/S.cs\nAssets/LevelEditor/E.cs\nProjectSettings/x.asset'
  assert_success; assert_output ''
  f="$(item queued shared)"
  [ "$(field "$f" project)" = game ]
  [ -z "$(field "$f" touches)" ]
  run "$AQ" attribute shared <<<$'Assets/Arena/A.cs\nAssets/Level/L.cs'
  assert_output "touches arena level"
  [ "$(field "$f" project)" = game ]
  "$AQ" add --project app --slug app-pr "y"
  run "$AQ" attribute app-pr <<<'Assets/Level/L.cs'
  assert_success; assert_output ''
  [ "$(field "$(item queued app-pr)" project)" = app ]
  run "$AQ" attribute nope </dev/null
  assert_failure; assert_output --partial "no item: nope"
}

@test "credit-of prints what attribute would record and writes nothing" {
  run "$AQ" credit-of game <<<$'Assets/Arena/A.cs\nAssets/Arena/B.cs\nAssets/Level/L.cs'
  assert_success; assert_output $'arena\tarena level'
  run "$AQ" credit-of game <<<$'Assets/Arena/A.cs\nAssets/Level/L.cs'
  assert_output $'\tarena level'
  run "$AQ" credit-of game <<<'Assets/Shared/S.cs'
  assert_success; assert_output ''
  # outside every tracker path, a directory named after the app is the app's
  run "$AQ" credit-of game <<<$'store/arena/listing.json\nstore/arena/art.png\nAssets/Level/L.cs\ndocs/x/arena.md'
  assert_output $'arena\tarena level'
  [ ! -e "$AGENT_QUEUE_DIR" ]
}

# bk-306: ten sessions whose PRs waited on ucp-3913's red appended them to its pr: by hand, and it was made their owner.
# ar-5747: ar-8864's own session recorded ar-8855's PR under a repo that does not exist, and its row sat started for days.
@test "pr= from a queue item's session takes only a PR whose body names the item on an Item: or Task: line" {
  export AGENT_QUEUE_PR_CACHE="$SANDBOX/pr-cache"
  # gh stub: the body of PR N is the file $SANDBOX/body-N.
  gh_script "cat \"$SANDBOX/body-\$3\""
  "$AQ" add --project game --running --slug fixer "fix the red base" >/dev/null
  sed -i '0,/^---$/s//row: game:gm-9\n---/' "$(item running fixer)"
  printf 'Fix the arena.\n\nBlocked on fixer: its red holds this PR.\n\nItem: other\nItem: fixer-2\n' > "$SANDBOX/body-7"
  printf 'Fix the base too.\r\nTask: gm-9\r\n' > "$SANDBOX/body-9"
  export AGENT_QUEUE_ITEM=other
  run "$AQ" set fixer pr=o/game#7
  assert_failure
  assert_output --partial 'no "Item: fixer" or "Task: gm-9" line'
  [ -z "$(field "$(item running fixer)" pr)" ]
  run "$AQ" set fixer open_pr=o/game#7
  assert_failure
  [ -z "$(field "$(item running fixer)" open_pr)" ]
  run "$AQ" set fixer 'pr=#7'
  assert_failure
  assert_output --partial 'without its <owner>/<repo>'
  printf 'Fix the base.\n\nItem: fixer  \n' > "$SANDBOX/body-8"
  run "$AQ" set fixer pr=o/game#8
  assert_success
  [ "$(field "$(item running fixer)" pr)" = "o/game#8" ]
  run "$AQ" set fixer "pr=o/game#8 o/game#9"
  assert_success
  [ "$(field "$(item running fixer)" pr)" = "o/game#8 o/game#9" ]
  # A ref the item lists has its body read no more; the one taken off is closed (pr_refusal reads its state).
  rm "$SANDBOX/body-8"
  echo CLOSED > "$SANDBOX/body-9"
  run "$AQ" set fixer pr=o/game#8
  assert_success
  # agent-land and fleet-dispatch (AQ_PR_PROVEN) record what they proved themselves.
  AQ_PR_PROVEN=1 run "$AQ" set fixer "pr=o/game#8 o/game#7"
  assert_success
  # The item's own session is held to the body too: another item's PR, or one the forge cannot read, is refused.
  export AGENT_QUEUE_ITEM=fixer
  run "$AQ" set fixer "pr=o/game#5"
  assert_failure
  assert_output --partial 'could not be read'
  assert_output --partial 'agent-queue drop fixer --done-by <its ref>'
  printf 'Fix the arena.\n\nCloses gm-3.\n' > "$SANDBOX/body-6"
  run "$AQ" set fixer "pr=o/game#6"
  assert_failure
  assert_output --partial "agent-queue drop fixer --done-by o/game#6"
  [ "$(field "$(item running fixer)" pr)" = "o/game#8 o/game#7" ]
  printf 'Fix the base too.\nTask: gm-9\n' > "$SANDBOX/body-9"
  run "$AQ" set fixer "pr=o/game#8 o/game#7 o/game#9"
  assert_success
  [ "$(field "$(item running fixer)" pr)" = "o/game#8 o/game#7 o/game#9" ]
}

# ar-6521: ar-8864's pr: named kblack0610/dotfiles#5473, a repo that does not exist, and its row stayed open 2h22m.
@test "a hand-set pr= its forge says does not exist is refused; a failed read and a proven one pass" {
  # gh stub: o/gone is no repo, o/down does not answer, any other PR exists. Each read is logged.
  gh_script 'echo "gh $*" >> "$GH_FIXTURE/reads.log"
    case "$*" in *"-R o/gone"*) echo "GraphQL: Could not resolve to a Repository with the name '"'"'o/gone'"'"'." >&2; exit 1 ;;
    *"-R o/down"*) echo "connection refused" >&2; exit 1 ;; esac; echo "$3"'
  "$AQ" add --project game --running --slug rec "record the PR" >/dev/null
  run "$AQ" set rec pr=o/gone#5 merged=abc1234
  assert_failure
  assert_output --partial 'gh says there is no such PR or repo'
  [ -z "$(field "$(item running rec)" pr)" ]
  run "$AQ" set rec open_pr=https://github.com/o/gone/pull/5
  assert_failure
  run "$AQ" add --project game --slug rec2 --pr o/gone#6 "another"
  assert_failure
  assert_output --partial 'gh says there is no such PR or repo'
  run "$AQ" set rec pr=o/down#5
  assert_success
  run "$AQ" set rec pr=o/game#5
  assert_success
  [ "$(field "$(item running rec)" pr)" = "o/game#5" ]
  # agent-land and fleet-dispatch proved theirs, and a ref the item lists is not read again.
  AQ_PR_PROVEN=1 run "$AQ" set rec pr=o/gone#5
  assert_success
  : > "$GH_FIXTURE/reads.log"
  run "$AQ" set rec "pr=o/gone#5 o/game#5"
  assert_success
  grep -q 'o/game' "$GH_FIXTURE/reads.log"
  ! grep -q 'o/gone' "$GH_FIXTURE/reads.log"
  # A repo with a checkout here is proven by that checkout, with no read.
  git -C "$REPO" remote add origin https://github.com/o/game.git
  : > "$GH_FIXTURE/reads.log"
  run "$AQ" set rec pr=o/game#9
  assert_success
  [ ! -s "$GH_FIXTURE/reads.log" ]
}

# ar-10646: ar-10626's session set pr= its open Forgejo PR after landing BlackNBrownStudios/.dotfiles#6428 --partial,
# so pr: lost #6428 and reap's brief called the open PR merged.
@test "a set pr= that drops a PR landed_by records on an open item is refused; one that keeps it passes" {
  "$AQ" add --project game --running --slug part "split landing" >/dev/null
  AQ_PR_PROVEN=1 "$AQ" set part pr=o/core#5 partial=yes landed_by=s1=o/core#5 >/dev/null
  # NEGATIVE CONTROL: before the check this wrote pr: o/game#12 and erased the partial landing of o/core#5.
  AQ_PR_PROVEN=1 run "$AQ" set part pr=o/game#12
  assert_failure
  assert_output --partial 'pr=o/game#12: o/core#5 landed on part (landed_by), and this pr: drops it; list every PR, the landed ones too: agent-queue set part pr="o/core#5 o/game#12"'
  [ "$(field "$(item running part)" pr)" = o/core#5 ]
  # A set that writes merged= too records landings (reap's landed-by-other close and its rollback): it passes.
  AQ_PR_PROVEN=1 run "$AQ" set part pr=o/game#12 merged=abc1234
  assert_success
  AQ_PR_PROVEN=1 run "$AQ" set part "pr=o/core#5 o/game#12"
  assert_success
  [ "$(field "$(item running part)" pr)" = "o/core#5 o/game#12" ]
  # A set that rewrites landed_by too says what landed.
  AQ_PR_PROVEN=1 run "$AQ" set part pr=o/game#12 landed_by=
  assert_success
}
