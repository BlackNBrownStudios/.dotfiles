#!/usr/bin/env bats
# agent-ask due: expire, and the delay rules: assume-due arms and fires an ask, and the overrides.
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.
# shard-seconds: 21 (split from the old agent_ask.bats, pro rata to its lines; an estimate, never measured)

load 'common'

@test "stale is gone, and an old ask stays pending through a session end" {
  local id; id="$(post demo 'ship it?')"
  sed -i "s/^created: .*/created: 2026-01-01T00:00:00+0000/" "$(ask_file "$id")"
  run "$AGENT_ASK" stale "$id"
  assert_failure
  grep -q '^status: pending$' "$(ask_file "$id")"
  assert_equal "$("$AGENT_ASK" count demo)" 1
}

@test "expire cancels an audit unreviewed past AUDIT_HOURS and keeps a younger one; --dry-run writes nothing" {
  local old young
  old="$("$AGENT_ASK" post --project demo --kind approval --audit-of q1 --options 'yes=keep|no=override' 'The judge answered "a?" with "yes"; your pick?')"
  young="$("$AGENT_ASK" post --project demo --kind approval --audit-of q2 --options 'yes=keep|no=override' 'The judge answered "b?" with "yes"; your pick?')"
  aged "$old" '-25 hours'; aged "$young" '-23 hours'
  run "$AGENT_ASK" expire --dry-run
  assert_success
  assert_output --regexp "^demo	$old	cancel	expired: an audit unreviewed after 24h"
  refute_output --partial "$young"
  grep -qx 'status: pending' "$(ask_file "$old")"
  run "$AGENT_ASK" expire
  assert_success
  run "$AGENT_ASK" show "$old"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: expired: an audit unreviewed after 24h scores as silence'
  grep -qx 'status: pending' "$(ask_file "$young")"
  # AUDIT_HOURS is read from park.conf.
  printf 'AUDIT_HOURS=12\n' > "$BATS_TEST_TMPDIR/park.conf"
  AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf" "$AGENT_ASK" expire >/dev/null
  grep -qx 'status: cancelled' "$(ask_file "$young")"
}

@test "expire parks an idle ask once and cancels it back from that park; a live session, a queue hold or a young ask keep theirs" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%d,"sessionId":"sid-live"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  local idle live held young hand
  idle="$(CLAUDE_CODE_SESSION_ID=sid-gone post demo 'put the headset on?')"
  live="$(CLAUDE_CODE_SESSION_ID=sid-live post demo 'plug the drone in?')"
  held="$(post other 'start the next phase?')"
  young="$(CLAUDE_CODE_SESSION_ID=sid-new post third 'flash the board?')"
  hand="$(CLAUDE_CODE_SESSION_ID=sid-hand post fourth 'swap the cable?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$held=approve" --project other "the next phase" >/dev/null
  aged "$idle" '-4 days'; aged "$live" '-4 days'; aged "$held" '-4 days'; aged "$young" '-2 days'; aged "$hand" '-4 days'
  run "$AGENT_ASK" expire
  assert_success
  assert_line --regexp "^demo	$idle	park	idle 4d with no session waiting$"
  assert_line --regexp "^fourth	$hand	park	"
  refute_output --partial "$live"; refute_output --partial "$held"; refute_output --partial "$young"
  run "$AGENT_ASK" show "$idle"
  assert_line 'status: pending'; assert_line 'parked_by: idle'
  assert_equal "$(days_ahead "$("$AGENT_ASK" show "$idle" | sed -n 's/^parked_until: //p')")" 7
  # Parked, it is left alone until it is back.
  run "$AGENT_ASK" expire
  refute_output --partial "$idle"
  # A hand unpark is the human's: the mark goes, so the next pass parks it again, not closes it.
  "$AGENT_ASK" unpark "$hand" 2>/dev/null
  refute grep -q '^parked_by:' "$(ask_file "$hand")"
  # Back from its park and still idle, it is cancelled, the file kept.
  sed -i "s/^parked_until: .*/parked_until: 2020-01-01T00:00:00Z/" "$(ask_file "$idle")"
  run "$AGENT_ASK" expire
  assert_line --regexp "^demo	$idle	cancel	closed: unanswered 4d with no session waiting"
  assert_line --regexp "^fourth	$hand	park	"
  run "$AGENT_ASK" show "$idle"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: closed: unanswered 4d'
  for id in "$live" "$held" "$young" "$hand"; do grep -qx 'status: pending' "$(ask_file "$id")"; done
  # A resume command of its own keeps an ask, and so does a queue whose holds cannot be read.
  local resumes free
  resumes="$(CLAUDE_CODE_SESSION_ID=sid-gone2 "$AGENT_ASK" post --project fifth --resume 'run: true' 'run it?')"
  free="$(CLAUDE_CODE_SESSION_ID=sid-gone3 post sixth 'still there?')"
  aged "$resumes" '-4 days'; aged "$free" '-4 days'
  run env AGENT_ASK_QUEUE_CMD=false "$AGENT_ASK" expire
  refute_output --partial "$free"
  run "$AGENT_ASK" expire
  refute_output --partial "$resumes"
  assert_line --regexp "^sixth	$free	park	"
}

@test "expire leaves a parked audit until it is back" {
  local a
  a="$("$AGENT_ASK" post --project demo --kind approval --audit-of q1 --options 'yes=keep|no=override' 'The judge answered "a?" with "yes"; your pick?')"
  aged "$a" '-25 hours'
  "$AGENT_ASK" park "$a" --until '+2 days' 2>/dev/null
  run "$AGENT_ASK" expire
  refute_output --partial "$a"
  grep -qx 'status: pending' "$(ask_file "$a")"
}

@test "expire unparks any parked ask once work waits on it, a hand park too, and never parks or closes one that blocks work (ar-10221, swift-panda P3)" {
  # 2026-12-17: vsxdd9 sat batch-parked to 12-20 under a row gated on it, so the row's blocker was hidden.
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  local idle batch hand rehand fresh id
  idle="$(CLAUDE_CODE_SESSION_ID=sid-gone post demo 'flash it?')"
  batch="$(post demo 'ship it?')"
  hand="$(post demo 'swap it?')"
  rehand="$(post demo 'mount it?')"
  fresh="$(CLAUDE_CODE_SESSION_ID=sid-gone2 post demo 'wire it?')"
  aged "$idle" '-4 days'
  "$AGENT_ASK" expire >/dev/null
  grep -qx 'parked_by: idle' "$(ask_file "$idle")"
  aged "$fresh" '-4 days'
  for id in "$batch" "$hand" "$rehand"; do "$AGENT_ASK" park "$id" 2>/dev/null; done
  # The batch marks its park; a hand park on a batch-parked ask drops the mark.
  printf 'parked_by: batch\n' | tee -a "$(ask_file "$batch")" >> "$(ask_file "$rehand")"
  "$AGENT_ASK" park "$rehand" 2>/dev/null
  refute grep -q '^parked_by:' "$(ask_file "$rehand")"
  jq -cn --arg a "${idle,,}" --arg b "${batch,,}" --arg c "${hand,,}" --arg d "${rehand,,}" --arg e "${fresh,,}" \
    '{rows: [{id: "demo-1", state: "open", tags: ["ask/\($a)/go", "ask/\($b)"]}, {id: "demo-2", state: "doing", tags: ["ask/\($c)", "ask/\($d)"]}], later: [{id: "demo-3", tags: ["ask/\($e)"]}]}' > "$NOTES_FIXTURE/board.json"
  run "$AGENT_ASK" expire --dry-run
  assert_success
  assert_line "demo	$idle	unpark	blocks 1 (demo-1), so the park would hide it"
  for id in "$batch" "$hand" "$rehand"; do assert_line --regexp "^demo	$id	unpark	blocks 1 "; done
  refute_output --partial "$fresh"
  grep -q '^parked_until:' "$(ask_file "$idle")"
  run "$AGENT_ASK" expire
  assert_success
  for id in "$idle" "$batch" "$hand" "$rehand" "$fresh"; do refute grep -q '^parked_until:' "$(ask_file "$id")"; done
  refute grep -q '^parked_by:' "$(ask_file "$idle")"
  # Blocking work, the idle ask is neither parked again nor cancelled on the next pass.
  run "$AGENT_ASK" expire
  assert_output ''
  for id in "$idle" "$batch" "$hand" "$rehand" "$fresh"; do grep -qx 'status: pending' "$(ask_file "$id")"; done
  # A board that cannot be read parks nothing: no gated ask goes out of sight on a failed read.
  rm "$NOTES_FIXTURE/board.json"
  run "$AGENT_ASK" expire
  assert_success
  assert_output ''
  refute grep -q '^parked_until:' "$(ask_file "$fresh")"
}

@test "park refuses an ask work waits on, naming what it blocks, rows after it and held items too (swift-panda P3)" {
  # 2026-12-11: pNWnAJ, which P83's row was gated on and 29 rows sat behind, was batch-parked out of sight.
  local gated held free
  gated="$(post demo 'grant it?')"
  held="$(post demo 'merge it?')"
  free="$(post demo 'rename it?')"
  export AGENT_QUEUE_DIR="$BATS_TEST_TMPDIR/queue"
  mkdir -p "$AGENT_QUEUE_DIR/queued"
  printf 'slug: p9\ntags: ask:%s=yes\n---\nwait\n' "$held" > "$AGENT_QUEUE_DIR/queued/20261218-p9.md"
  printf 'slug: p10\nafter: p9\n---\nnext\n' > "$AGENT_QUEUE_DIR/queued/20261218-p10.md"
  jq -cn --arg a "${gated,,}" '{rows: [{id: "demo-1", state: "open", tags: ["ask/\($a)/yes"]}, {id: "demo-2", state: "open", tags: ["after/demo-1"]}, {id: "demo-0", state: "done", tags: ["after/demo-1"]}]}' > "$NOTES_FIXTURE/board.json"
  run "$AGENT_ASK" park "$gated"
  assert_failure
  assert_output --partial "$gated blocks 2 (demo-1, demo-2)"
  run "$AGENT_ASK" park "$held"
  assert_failure
  assert_output --partial "$held blocks 2 (p10, p9)"
  for id in "$gated" "$held"; do refute grep -q '^parked_until:' "$(ask_file "$id")"; done
  run "$AGENT_ASK" park "$free"
  assert_success
  grep -q '^parked_until:' "$(ask_file "$free")"
  # An unread board parks nothing: it cannot show the ask blocks no work.
  rm "$NOTES_FIXTURE/board.json"
  run "$AGENT_ASK" park "$gated"
  assert_failure
  assert_output --partial 'could not be read'
}

@test "a decision sheet takes no line once other work waits behind a row on it (swift-panda P3)" {
  local id
  id="$("$AGENT_ASK" post --project demo --kind approval --options 'recs=each line|leave-all=leave' --context 'Lines: - demo-1 (start): a' 'Decision sheet: start or leave?')"
  jq -cn --arg a "${id,,}" '{rows: [{id: "demo-1", state: "open", tags: ["ask/\($a)/demo-1"]}]}' > "$NOTES_FIXTURE/board.json"
  run "$AGENT_ASK" line "$id" 'demo-2 (start): b'
  assert_success
  # demo-3 waits after demo-1: the sheet's answer now gates more than its own lines, so it is shut.
  jq -cn --arg a "${id,,}" '{rows: [{id: "demo-1", state: "open", tags: ["ask/\($a)/demo-1"]}, {id: "demo-3", state: "open", tags: ["after/demo-1"]}]}' > "$NOTES_FIXTURE/board.json"
  run "$AGENT_ASK" line "$id" 'demo-4 (start): c'
  assert_failure 1
  assert_output --partial 'demo-3'
  refute grep -q 'demo-4' "$(ask_file "$id")"
  rm "$NOTES_FIXTURE/board.json"
  run "$AGENT_ASK" line "$id" 'demo-4 (start): c'
  assert_failure 3
}

@test "a re-ask after a cancel keeps the first ask's time, and created stays its own (swift-panda P3)" {
  local first second third first_at
  first="$(post demo 'grant P83 on the hold?')"
  aged "$first" '-8 days'
  first_at="$(sed -n 's/^created: //p' "$(ask_file "$first")")"
  "$AGENT_ASK" cancel "$first" 2>/dev/null
  second="$(post demo 'grant P83 on the hold?')"
  grep -qx "first_asked: $first_at" "$(ask_file "$second")"
  refute grep -qx "created: $first_at" "$(ask_file "$second")"
  run "$AGENT_ASK" list --all --pending
  assert_line --regexp "^$second	.*	$first_at\$"
  # A third ask after the second is cancelled still goes back to the first.
  "$AGENT_ASK" cancel "$second" 2>/dev/null
  third="$(post demo 'grant P83 on the hold?')"
  grep -qx "first_asked: $first_at" "$(ask_file "$third")"
  # Another project's ask of the same words is another wait.
  third="$(post other 'grant P83 on the hold?')"
  refute grep -q '^first_asked:' "$(ask_file "$third")"
  # Every decision sheet of a project asks the same words, each a new decision: none carries a time over.
  first="$(post demo 'Decision sheet: start or leave?')"
  "$AGENT_ASK" cancel "$first" 2>/dev/null
  second="$(post demo 'Decision sheet: start or leave?')"
  refute grep -q '^first_asked:' "$(ask_file "$second")"
}

# row_map: a registry whose trackers give the row-id codes ar and hc.
row_map() {
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  printf '%s\n' '{"trackers":{"agent-runtime":{"code":"ar"},"home-config":{"code":"hc"},"demo":{}}}' > "$PROJECT_MAP_FILE"
}

# rpost <project> [flags...] <question>: post with the question as its context, which names its row ids.
rpost() { "$AGENT_ASK" post --project "$1" --context "About: ${*: -1}" "${@:2}"; }

@test "expire cancels an ask on a row the human answered after it was posted, however worded; not before, not another row, not a live or held one" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  row_map
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%d,"sessionId":"sid-live"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  local first dup audit live held other two inword later id
  first="$(rpost home-config --kind approval 'CI row hc-820 is moot since lending was deleted; drop it?')"
  dup="$(CLAUDE_CODE_SESSION_ID=sid-gone rpost home-config --kind approval 'Cancel hc-820 as moot, since PR 1355 deleted seat lending?')"
  audit="$(rpost home-config --kind approval --audit-of q1 --options 'a=keep|b=override' 'The judge answered "CI row hc-820 is moot; drop it?" with "a"; your pick?')"
  live="$(CLAUDE_CODE_SESSION_ID=sid-live rpost home-config 'Is hc-820 still needed?')"
  held="$(rpost home-config 'Close hc-820 now?')"
  # agent-queue wants a checkout for a project the registry names, so the item is filed with none.
  PROJECT_MAP_FILE= AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$held=approve" --project other "the hc-820 work" >/dev/null
  other="$(rpost agent-runtime 'Start board row ar-4328 again after its last 2 runs failed?')"
  two="$(rpost home-config 'Fold hc-820 into hc-821?')"
  # A row id inside another word is not the row.
  inword="$(rpost home-config 'Merge the xhc-820 and hc-820b notes?')"
  for id in "$dup" "$audit" "$live" "$held" "$other" "$two" "$inword"; do aged "$id" '-1 hour'; done
  "$AGENT_ASK" answer --by human "$first" approve 2>/dev/null
  # Posted after the answer: a new question on the row, not a duplicate.
  later="$(rpost home-config 'hc-820 cancel failed again; retry it?')"
  aged "$later" '+1 hour'
  run "$AGENT_ASK" expire --dry-run
  assert_success
  assert_line "home-config	$dup	cancel	duplicate of $first: the human answered \"approve\" on row hc-820 after this was asked"
  assert_line --regexp "^home-config	$audit	cancel	duplicate of $first: "
  for id in "$live" "$held" "$other" "$two" "$inword" "$later"; do refute_output --partial "$id"; done
  grep -qx 'status: pending' "$(ask_file "$dup")"
  run "$AGENT_ASK" expire
  run "$AGENT_ASK" show "$dup"
  assert_line 'status: cancelled'
  assert_line --regexp "^closed_reason: duplicate of $first: "
  for id in "$live" "$held" "$other" "$two" "$inword" "$later"; do grep -qx 'status: pending' "$(ask_file "$id")"; done
  # Only the human's answer settles a row: the judge's or an agent's does not.
  local q77 r77 q78 r78
  q77="$(rpost agent-runtime 'Cancel ar-77 as built?')"; r77="$(rpost agent-runtime 'Retry ar-77?')"
  q78="$(rpost agent-runtime 'Cancel ar-78 as built?')"; r78="$(rpost agent-runtime 'Retry ar-78?')"
  aged "$r77" '-1 hour'; aged "$r78" '-1 hour'
  "$AGENT_ASK" answer --by judge "$q77" yes 2>/dev/null
  "$AGENT_ASK" answer --by agent "$q78" yes 2>/dev/null
  run "$AGENT_ASK" expire --dry-run
  refute_output --partial "$r77"; refute_output --partial "$r78"
  # A registry with no tracker codes names no rows.
  local bare; bare="$(rpost agent-runtime 'Drop ar-4328 for good?')"
  aged "$bare" '-1 hour'
  "$AGENT_ASK" answer --by human "$other" retry 2>/dev/null
  printf '{"trackers":{}}\n' > "$PROJECT_MAP_FILE"
  run "$AGENT_ASK" expire --dry-run
  refute_output --partial "$bare"
  # Negative control: the same tree with the codes back closes it.
  row_map
  run "$AGENT_ASK" expire --dry-run
  assert_line --regexp "^agent-runtime	$bare	cancel	duplicate of $other: "
}

@test "expire cancels an audit on a row whose item landed after it was posted; not a question or approval, a failed item, a later audit, a live or held one" {
  # 2026-11-23: audit 9sW8iy of the judge's retry of tr-186 stayed pending after tr-186 landed.
  row_map
  mkdir -p "$HOME/.claude/sessions" "$SANDBOX/items"
  printf '{"pid":%d,"sessionId":"sid-live"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  # A queue stand-in: ask-holds prints the holds file, show the item's JSON as agent-queue show --json does.
  : > "$SANDBOX/holds"
  # The command is a word list (agent-ask splits it), so it lives outside the sandbox path, which has a space.
  cat > "$BATS_TEST_TMPDIR/aq" <<FAKE
#!/usr/bin/env bash
case "\$1" in
  ask-holds) cat "$SANDBOX/holds" ;;
  show) cat "$SANDBOX/items/\$2.json" 2>/dev/null || { echo "agent-queue: no item: \$2" >&2; exit 1; } ;;
esac
FAKE
  chmod +x "$BATS_TEST_TMPDIR/aq"
  export AGENT_ASK_QUEUE_CMD="$BATS_TEST_TMPDIR/aq"
  # item <slug> <outcome> <finished offset> <pr number>
  item() { printf '{"slug":"%s","outcome":"%s","finished":"%s","pr":"o/r#%s"}\n' "$1" "$2" "$(date -u -d "$3" +%FT%TZ)" "$4" > "$SANDBOX/items/$1.json"; }
  # aud <n> <question>: an audit of the judge's answer to it, the session id from the caller's env.
  aud() { rpost agent-runtime --kind approval --audit-of "q$1" --options 'retry=keep|drop=override' "The judge answered \"$2\" with \"retry\"; your pick?"; }
  local audit gone deploy live held failed later id
  audit="$(aud 1 'Start board row ar-186 again after its last 2 runs failed?')"
  gone="$(CLAUDE_CODE_SESSION_ID=sid-gone aud 2 'Retry ar-186?')"
  # A question or approval on the row is about what comes after it, so the landing settles neither.
  deploy="$(CLAUDE_CODE_SESSION_ID=sid-gone2 rpost agent-runtime --kind approval 'ar-186 is about to merge; deploy it?')"
  live="$(CLAUDE_CODE_SESSION_ID=sid-live aud 3 'Is ar-186 still needed?')"
  held="$(aud 4 'Close ar-186 now?')"
  printf 'x\t%s\t\n' "$held" > "$SANDBOX/holds"
  failed="$(aud 5 'Start board row ar-187 again after its last 2 runs failed?')"
  later="$(aud 6 'Deploy ar-186?')"
  for id in "$audit" "$gone" "$deploy" "$live" "$held" "$failed"; do aged "$id" '-2 hours'; done
  aged "$later" '-30 minutes'
  # Negative control: no item has landed yet, so nothing closes.
  run "$AGENT_ASK" expire --dry-run
  assert_success
  for id in "$audit" "$gone" "$deploy" "$live" "$held" "$failed" "$later"; do refute_output --partial "$id"; done
  item ar-186 landed '-1 hour' 1411
  item ar-187 failed '-1 hour' 1412
  run "$AGENT_ASK" expire --dry-run
  assert_success
  assert_line "agent-runtime	$audit	cancel	moot: row ar-186 landed (o/r#1411) after this was asked"
  assert_line "agent-runtime	$gone	cancel	moot: row ar-186 landed (o/r#1411) after this was asked"
  for id in "$deploy" "$live" "$held" "$failed" "$later"; do refute_output --partial "$id"; done
  grep -qx 'status: pending' "$(ask_file "$audit")"
  # A queue that cannot be read closes nothing.
  run env AGENT_ASK_QUEUE_CMD=false "$AGENT_ASK" expire
  refute_output --partial "$audit"
  run "$AGENT_ASK" expire
  assert_success
  run "$AGENT_ASK" show "$audit"
  assert_line 'status: cancelled'
  assert_line 'closed_reason: moot: row ar-186 landed (o/r#1411) after this was asked'
  for id in "$deploy" "$live" "$held" "$failed" "$later"; do grep -qx 'status: pending' "$(ask_file "$id")"; done
}

@test "expire cancels an ask whose task row was dropped, the drop's words its evidence; not an open, done, dup-closed or handed-off row, nor a gated, held or live ask (ar-10072)" {
  # 2026-12-16: aL02rA waited on the human after they dropped its row hc-1609, and hPCc86 after hc-1893 was dropped.
  row_map
  mkdir -p "$HOME/.claude/sessions" "$SANDBOX/items" "$SANDBOX/rows"
  printf '{"pid":%d,"sessionId":"sid-live"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  : > "$SANDBOX/holds"
  printf '{"rows":[]}\n' > "$SANDBOX/open.json"
  # Stand-ins outside the sandbox path, which has a space: agent-ask splits each command into words.
  cat > "$BATS_TEST_TMPDIR/aq" <<FAKE
#!/usr/bin/env bash
case "\$1" in
  ask-holds) cat "$SANDBOX/holds" ;;
  show) cat "$SANDBOX/items/\$2.json" 2>/dev/null || { echo "agent-queue: no item: \$2" >&2; exit 1; } ;;
esac
FAKE
  # notes board --json --id <row>: the row as the feed has it, open, closed or dropped; notes board --json: the open rows.
  cat > "$BATS_TEST_TMPDIR/notes" <<FAKE
#!/usr/bin/env bash
[ "\$1 \$2" = "board --json" ] || exit 2
if [ "\$3" = --id ]; then cat "$SANDBOX/rows/\$4.json" 2>/dev/null || echo '{"rows":[]}'
else [ ! -e "$SANDBOX/open-fails" ] || exit 1; cat "$SANDBOX/open.json"; fi
FAKE
  chmod +x "$BATS_TEST_TMPDIR/aq" "$BATS_TEST_TMPDIR/notes"
  export AGENT_ASK_QUEUE_CMD="$BATS_TEST_TMPDIR/aq" AGENT_ASK_NOTES_CMD="$BATS_TEST_TMPDIR/notes"
  # brow <id> <state> <dup json> <marker>
  brow() { printf '{"rows":[{"id":"%s","state":"%s","dup":%s,"marker":"%s"}]}\n' "$@" > "$SANDBOX/rows/$1.json"; }
  tpost() { local t=$1; shift; "$AGENT_ASK" post --project home-config --task "$t" "$@"; }
  brow hc-1 done null 'id:hc-1 filed:2026-12-01 dropped: human 2026-12-07: drop the #wall tablet one'
  brow hc-2 done null 'id:hc-2 dropped: superseded: plan P6 closed, nothing to build'
  brow hc-3 done null 'id:hc-3 done:2026-12-10'
  brow hc-4 done '"hc-9"' 'id:hc-4 dropped: dup'
  brow hc-5 done null 'id:hc-5 dropped: split -> hc-10, hc-11'
  brow hc-6 done null 'id:hc-6 dropped: moved: improvements.md'
  brow hc-7 done null 'id:hc-7 dropped: folded into hc-12'
  brow hc-8 open null 'id:hc-8 filed:2026-12-01'
  # A reopened row beside its old drop is open: every copy must be a drop.
  printf '{"rows":[{"id":"hc-13","state":"done","dup":null,"marker":"id:hc-13 dropped: not now"},{"id":"hc-13","state":"open","dup":null,"marker":"id:hc-13"}]}\n' > "$SANDBOX/rows/hc-13.json"
  printf '{"row":"home-config:hc-2"}\n' > "$SANDBOX/items/wall-p2.json"
  local gone item done dup split moved named open reopened gated held live parked checked id
  gone="$(tpost hc-1 'Mount the tablet on the wall?')"
  item="$(tpost wall-p2 'Pin the slot?')"
  done="$(tpost hc-3 'Deploy it now?')"
  dup="$(tpost hc-4 'Keep the old path?')"
  split="$(tpost hc-5 'Which half first?')"
  moved="$(tpost hc-6 'Write it up?')"
  named="$(tpost hc-7 'Fold it?')"
  open="$(tpost hc-8 'Start it?')"
  reopened="$(tpost hc-13 'Pick it back up?')"
  gated="$(tpost hc-1 'Gate it?')"
  held="$(tpost hc-1 'Hold it?')"
  printf 'x\t%s\t\n' "$held" > "$SANDBOX/holds"
  live="$(CLAUDE_CODE_SESSION_ID=sid-live tpost hc-1 'Still wanted?')"
  parked="$(tpost hc-1 'Retry the mount?')"
  "$AGENT_ASK" park "$parked" --until '+2 days' 2>/dev/null
  checked="$(tpost hc-1 --options 'a=go|b=wait' --recommend a --check false 'Run once the tablet is up?')"
  # A closed row's leftover tag gates nothing: only an open row holds the ask.
  printf '{"rows":[{"id":"hc-20","state":"open","tags":["ask/%s/a"]},{"id":"hc-1","state":"done","tags":["ask/%s"]}]}\n' "${gated,,}" "${gone,,}" > "$SANDBOX/open.json"
  run "$AGENT_ASK" expire --dry-run
  assert_success
  assert_line "home-config	$gone	cancel	moot: row hc-1 was dropped (human 2026-12-07: drop the wall tablet one), so nothing waits on this answer"
  assert_line "home-config	$item	cancel	moot: row hc-2 was dropped (superseded: plan P6 closed, nothing to build), so nothing waits on this answer"
  # Back from no park and passing no check, either would wait forever on work no one will do.
  assert_line --regexp "^home-config	$parked	cancel	moot: row hc-1 was dropped "
  assert_line --regexp "^home-config	$checked	cancel	moot: row hc-1 was dropped "
  for id in "$done" "$dup" "$split" "$moved" "$named" "$open" "$reopened" "$gated" "$held" "$live"; do refute_output --partial "$id"; done
  # A board that cannot be read closes nothing: not the row, and not the open rows that may gate the ask.
  run env AGENT_ASK_NOTES_CMD=false "$AGENT_ASK" expire --dry-run
  assert_success
  refute_output --partial "$gone"
  touch "$SANDBOX/open-fails"
  run "$AGENT_ASK" expire --dry-run
  refute_output --partial "$gone"
  rm "$SANDBOX/open-fails"
  run "$AGENT_ASK" expire
  assert_success
  run "$AGENT_ASK" show "$gone"
  assert_line 'status: cancelled'
  assert_line 'closed_reason: moot: row hc-1 was dropped (human 2026-12-07: drop the wall tablet one), so nothing waits on this answer'
  for id in "$done" "$dup" "$split" "$moved" "$named" "$open" "$reopened" "$gated" "$held" "$live"; do grep -qx 'status: pending' "$(ask_file "$id")"; done
}

@test "expire cancels a today or tonight ask once its day is over and DATED_HOURS have passed; an undated or held one stays" {
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%d,"sessionId":"sid-live"}\n' "$$" > "$HOME/.claude/sessions/$$.json"
  local past fresh late plain held live resumes id
  past="$(CLAUDE_CODE_SESSION_ID=sid-gone "$AGENT_ASK" post --project demo --resume 'run: agent-ask reopen' 'Who gets a Steam key for todays playtest?')"
  live="$(CLAUDE_CODE_SESSION_ID=sid-live "$AGENT_ASK" post --project demo 'Hand out the keys today?')"
  resumes="$("$AGENT_ASK" post --project demo --resume 'run: true' 'Cut the build today?')"
  fresh="$("$AGENT_ASK" post --project demo 'Ship the build tonight?')"
  late="$("$AGENT_ASK" post --project demo 'Run the backup this evening?')"
  plain="$("$AGENT_ASK" post --project demo 'Which playtest build ships?')"
  held="$("$AGENT_ASK" post --project other 'Start the today phase?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$held=approve" --project other "the today phase" >/dev/null
  for id in "$past" "$plain" "$held" "$live" "$resumes"; do aged "$id" '-2 days'; done
  # Posted at the end of yesterday: its day is over, so DATED_HOURS since the post decide it.
  sed -i "s/^created: .*/created: $(date -d 'yesterday 23:59' +%Y-%m-%dT%H:%M:%S%z)/" "$(ask_file "$late")"
  printf 'DATED_HOURS=48\n' > "$BATS_TEST_TMPDIR/park.conf"
  export AGENT_ASK_PARK_CONF="$BATS_TEST_TMPDIR/park.conf"
  run "$AGENT_ASK" expire
  assert_success
  assert_output "demo	$past	cancel	expired: it asked about today on $(date -d '-2 days' +%F), which has passed"
  grep -qx 'status: cancelled' "$(ask_file "$past")"
  printf 'DATED_HOURS=0\n' > "$AGENT_ASK_PARK_CONF"
  run "$AGENT_ASK" expire
  assert_output --regexp "^demo	$late	cancel	expired: it asked about this evening on [0-9-]+, which has passed$"
  for id in "$fresh" "$plain" "$held" "$live" "$resumes"; do grep -qx 'status: pending' "$(ask_file "$id")"; done
}

# ── assume on delay: a DELAY_RULES wait arms an ask, assume-due fires it ────────

# armed <sid> <question>: a ship_deploy ask armed at post with a 30 minute wait. Prints its id.
armed() { live_post "$@" 2>/dev/null; }

delay_setup() {
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=30
  fake_judge "$(score ship_deploy "" "rules say fix failing CI yourself.")"
}

@test "delay: a wait arms the ask at post: it stays pending, and the card names the answer and deadline" {
  delay_setup
  run --separate-stderr armed sid-1 'fix the flake?'
  assert_success
  local id="$output"
  refute [ -n "$stderr" ]
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'
  assert_line 'assume_answer: fix'
  assert_line --regexp '^assume_at: 20[0-9-]+T[0-9:]+[-+][0-9]{4}$'
  run "$AGENT_ASK" card "$id"
  assert_output --regexp 'assumes "fix" at [0-9]{2}:[0-9]{2} unless you reply'
  run bash -c '"$AGENT_ASK" list demo | awk -F"\t" "{print \$25}"'
  assert_output --regexp '^20'
  # negative control: at 0 the same verdict answers at post
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  id="$(armed sid-2 'fix that flake?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'answered_by: judge'
  refute_line --partial 'assume_at:'
}

@test "delay: assume-due fires a due ask once as the judge, and leaves one not yet due" {
  delay_setup
  local a b; a="$(armed sid-1 'fix the flake?')"; b="$(armed sid-2 'fix the other?')"
  due "$a"
  run "$AGENT_ASK" assume-due
  assert_success
  "$AGENT_ASK" deliver --all 2>/dev/null
  run "$AGENT_ASK" show "$a"
  assert_line 'status: answered'; assert_line 'answer: fix'; assert_line 'answered_by: judge'
  assert_line 'assume_at: 2026-01-01T00:00:00+0000'
  run "$AGENT_ASK" show "$b"; assert_line 'status: pending'; assert_line 'assume_answer: fix'
  assert_equal "$(grep -c 'answered: fix (the judge; to override: agent-ask answer' "$NOTES_FIXTURE/calls.log")" 1
  # The judge's answer is no human want, so the daily intake cap still holds its row.
  assert_not_called "(ask $a) #size/s --origin agent-ask --want"
  # a second pass changes nothing and files nothing
  local at; at="$(grep '^answered_at: ' "$HOME/.agent/asks/demo/$a.md")"
  "$AGENT_ASK" assume-due; "$AGENT_ASK" deliver --all 2>/dev/null
  assert_equal "$(grep '^answered_at: ' "$HOME/.agent/asks/demo/$a.md")" "$at"
  assert_equal "$(grep -c 'answered: fix (the judge; to override: agent-ask answer' "$NOTES_FIXTURE/calls.log")" 1
}

@test "delay: assume-due answers nothing whose verdict or rule moved inside the window" {
  delay_setup
  local d="$HOME/.agent/asks/demo" id
  # check <how>: an armed, due ask broken by <how> stays with the human and loses its arm.
  check() {
    id="$(armed "sid-$1" "case $1?")"; due "$id"
    "$2" "$d/$id.md"
    run --separate-stderr "$AGENT_ASK" assume-due
    assert_success
    run "$AGENT_ASK" show "$id"
    assert_line 'status: pending'
    refute_line --partial 'assume_at:'
    assert [ -n "$stderr" ]
  }
  errored() { sed -i 's/^judge: .*/judge: error/' "$1"; }
  empty() { sed -i 's/^judge: .*/judge: /' "$1"; }
  approval() { sed -i 's/^kind: .*/kind: approval/' "$1"; }
  rerecommended() { sed -i 's/^recommend: .*/recommend: wait/' "$1"; }
  unleveled() { sed -i '/^judge_level: /d' "$1"; }
  # a human-only flag planted on a live verdict: live_answer refuses it, whatever its cell
  humanonly() { printf 'judge_human_only: true\n' >> "$1"; }
  check errored errored
  check empty empty
  check approval approval
  check rerecommended rerecommended
  check unleveled unleveled
  check humanonly humanonly
  # a demoted type, a removed row, a hard stop in the table and malformed rows
  mkdir -p "$HOME/.local/state/agent-ask"
  demote() { printf 'ship_deploy@self\t2026-11-05T00:00:00+0000\tx\n' > "$HOME/.local/state/agent-ask/demoted"; }
  check demoted demote
  rm "$HOME/.local/state/agent-ask/demoted"
  id="$(armed sid-rr 'removed row?')"; due "$id"
  AGENT_ASK_DELAY_RULES=engineering_design@repo=30 "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; refute_line --partial 'assume_at:'
  local rows; for rows in 'ship_deploy@self=soon' 'ship_deploy' 'ship_deploy@self=-5' 'ship_deploy=0' 'ship_deploy@critical=0' 'ship_deploy@nope=0'; do
    id="$(armed "sid-$rows" "malformed $rows?")"; due "$id"
    run --separate-stderr env AGENT_ASK_DELAY_RULES="$rows" "$AGENT_ASK" assume-due
    assert_regex "$stderr" "refuses '$rows'"
    run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  done
  id="$(armed sid-hs 'hard stop?')"; due "$id"
  sed -i 's/^judge_rule: .*/judge_rule: product_taste/' "$d/$id.md"
  run --separate-stderr env AGENT_ASK_DELAY_RULES='product_taste@self=0' "$AGENT_ASK" assume-due
  assert_regex "$stderr" 'refuses product_taste'
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'
  # positive control: an untouched due ask under the same table fires
  id="$(armed sid-u 'untouched?')"; due "$id"
  "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'
}

@test "delay: a hard stop or a malformed row in DELAY_RULES never makes a type live at post" {
  sandbox_runner_on ask-judge
  local rows; for rows in 'gate@self=0' 'reversible@self=0' 'credential_or_account@repo=0' 'ship_deploy' 'ship_deploy=soon' 'ship_deploy=0' 'ship_deploy@critical=0'; do
    case "$rows" in ship_deploy*) fake_judge "$(score ship_deploy)" ;; *) fake_judge "$(score "${rows%%[@=]*}")" ;; esac
    run --separate-stderr env AGENT_ASK_DELAY_RULES="$rows" CLAUDE_CODE_SESSION_ID="sid-$rows" "$AGENT_ASK" post \
      --project demo --options 'yes=do it|no=leave it' --recommend yes --context "$rows is the row under test"$'\ncapability: outside-credential' "row $rows?"
    assert_success
    assert_regex "$stderr" 'refuses'
    run "$AGENT_ASK" show "${output##*$'\n'}"
    assert_line 'status: pending'
    refute_line --partial 'assume_at:'
  done
}

# A board answers outside the asking session, so the stub below strips its variables.
@test "delay: a human answer during the judge's call stands; the judge writes nothing over it" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  # The judge's call is where the human answers: it finds the ask by its question and answers it.
  cat > "$BATS_TEST_TMPDIR/judge" <<SH
#!/usr/bin/env bash
grep -l '^question: race' "$HOME"/.agent/asks/demo/*.md | while IFS= read -r f; do
  grep -qx 'status: pending' "\$f" && env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM "$AGENT_ASK" answer "\$(sed -n 's/^id: //p' "\$f")" wait >/dev/null 2>&1
done
printf '%s\n' '$(score ship_deploy)'
SH
  chmod +x "$BATS_TEST_TMPDIR/judge"
  export AGENT_ASK_JUDGE_CMD="$BATS_TEST_TMPDIR/judge"
  run --separate-stderr armed sid-r 'race at post?'
  local id="$output"
  refute_regex "$stderr" 'Answered by the judge'
  run "$AGENT_ASK" show "$id"
  assert_line 'answer: wait'; assert_line 'answered_by: human'
  assert_equal "$(grep -c '^status: ' "$HOME/.agent/asks/demo/$id.md")" 1
  # the same race in a sweep
  sandbox_runner_off ask-judge
  id="$(armed sid-r 'race in a sweep?')"
  sandbox_runner_on ask-judge
  run "$AGENT_ASK" sweep demo
  assert_line --regexp "^demo	$id	yours	"
  run "$AGENT_ASK" show "$id"
  assert_line 'answer: wait'; assert_line 'answered_by: human'
}

@test "delay: a session in a dialog keeps its armed ask until the dialog closes" {
  delay_setup
  sandbox_runner_on ask-resume
  printf '{"session_id":"sid-w","pane":"%%9","status":"waiting"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  local id; id="$(armed sid-w 'fix it in the dialog?')"; due "$id"
  "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'assume_at: 2026-01-01T00:00:00+0000'
  assert_not_called "agent-panel send --pane %9"
  # negative control: once idle, the next pass fires it into the session
  printf '{"session_id":"sid-w","pane":"%%9","status":"idle"}\n' > "$NOTES_FIXTURE/agent-panel.list"
  "$AGENT_ASK" assume-due; "$AGENT_ASK" deliver --all 2>/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'
  assert_called "agent-panel send --pane %9 Answer to ask $id: fix (the judge, ship_deploy"
}

@test "delay: assume-due judges again a live wait-0 verdict left pending, one ask a pass, and answers it while it stays live (ar-8709)" {
  delay_setup
  # Posted while their cell was not live, each keeps a take-recommend verdict with no answer and no arm.
  local a b; a="$(AGENT_ASK_DELAY_RULES=other@repo=0 armed sid-1 'fix the flake?')"
  b="$(AGENT_ASK_DELAY_RULES=other@repo=0 armed sid-2 'fix that flake?')"
  run "$AGENT_ASK" show "$a"
  assert_line 'status: pending'; assert_line 'judge: take-recommend'; refute_line --partial 'assume_at:'
  # calls: a fingerprint of every judge call so far, so a pass that calls no judge leaves it.
  calls() { cksum < "$BATS_TEST_TMPDIR/judge.calls"; }
  local before; before="$(calls)"
  # Judged just now, a post may still be settling them, so the pass leaves both.
  AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 "$AGENT_ASK" assume-due 2>/dev/null
  touch -d '-2 hours' "$(ask_file "$a")"; touch -d '-1 hour' "$(ask_file "$b")"
  # A waiting cell is the arm's: neither is judged again.
  AGENT_ASK_DELAY_RULES=ship_deploy@repo=30 "$AGENT_ASK" assume-due 2>/dev/null
  assert_equal "$(calls)" "$before"
  grep -qx 'status: pending' "$(ask_file "$a")"; grep -qx 'status: pending' "$(ask_file "$b")"
  # At 0 the oldest is judged again and answered; the other waits for the next pass.
  run --separate-stderr env AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 "$AGENT_ASK" assume-due
  assert_success
  assert_equal "$(grep -c "agent-ask: $a answered fix: its live verdict was left pending, judged again and answered by the judge" <<<"$stderr")" 1
  run "$AGENT_ASK" show "$a"
  assert_line 'status: answered'; assert_line 'answer: fix'; assert_line 'answered_by: judge'
  refute_line --partial 'assume_at:'
  grep -qx 'status: pending' "$(ask_file "$b")"
  # The judge now sends the other to the human: it stays pending, and its one try spent, later passes leave it.
  fake_judge "$(score knowledge)"
  touch -d '-1 hour' "$(ask_file "$b")"
  run --separate-stderr env AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 "$AGENT_ASK" assume-due
  assert_success
  assert_equal "$(grep -c "agent-ask: $b .*judged again and acted on its new verdict" <<<"$stderr")" 1
  run "$AGENT_ASK" show "$b"
  assert_line 'status: pending'; refute_line 'judge: take-recommend'
  # The stamp spends the try: the first judge call writes it, whatever the new verdict says.
  assert_line --partial 'judge_live_retried:'
  touch -d '-1 hour' "$(ask_file "$b")"; before="$(calls)"
  AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 "$AGENT_ASK" assume-due 2>/dev/null
  assert_equal "$(calls)" "$before"
}

@test "delay: recommend drops the arm, and sweep arms again keeping the clock on the same answer" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=30
  fake_judge "$(score ship_deploy fix)"
  local id f; id="$(armed sid-1 'fix or wait?')"; f="$HOME/.agent/asks/demo/$id.md"
  run "$AGENT_ASK" show "$id"; assert_line 'judge: answer:fix'; assert_line 'assume_answer: fix'
  "$AGENT_ASK" recommend "$id" wait 2>/dev/null
  run "$AGENT_ASK" show "$id"; refute_line --partial 'assume_'
  # a hand-run sweep arms it again; the same answer on the next sweep keeps the clock
  run "$AGENT_ASK" sweep demo
  assert_line --regexp "^demo	$id	armed fix	ship_deploy	"
  sed -i 's/^assume_at: .*/assume_at: 2030-01-01T00:00:00+0000/' "$f"
  "$AGENT_ASK" sweep demo >/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'assume_at: 2030-01-01T00:00:00+0000'
  # a different answer starts a full window
  fake_judge "$(score ship_deploy wait)"
  "$AGENT_ASK" sweep demo >/dev/null
  run "$AGENT_ASK" show "$id"
  assert_line 'assume_answer: wait'
  refute_line 'assume_at: 2030-01-01T00:00:00+0000'
}

@test "delay override: in the window, another option is an override and the human's answer records" {
  delay_setup
  local a b; a="$(armed sid-1 'fix the flake?')"; b="$(armed sid-2 'fix this flake?')"
  "$AGENT_ASK" settle-session sid-1 answered "no, wait for the row"
  run "$AGENT_ASK" show "$a"
  assert_line 'judge_override: wait'
  assert_line 'judge_override_note: in session: no, wait for the row'
  assert_line --regexp '^judge_override_at: .+'
  assert_line 'answer: wait'; assert_line 'answered_by: human'
  # the same option agrees
  "$AGENT_ASK" settle-session sid-2 answered "yes fix it"
  run "$AGENT_ASK" show "$b"
  assert_line 'judge_override: kept'; assert_line 'answer: fix'; assert_line 'answered_by: human'
  # neither fires later
  due "$a"; due "$b"
  "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$a"; assert_line 'answered_by: human'
}

@test "delay override: a message naming no option cancels the session's own armed ask, so nothing assumes it" {
  delay_setup
  local id; id="$(armed sid-1 'fix the flake?')"
  "$AGENT_ASK" settle-session sid-1 answered "what is going on here?"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: cancelled'
  refute_line --partial 'assume_disarmed'
  # neither assume-due nor a sweep answers it
  "$AGENT_ASK" assume-due
  AGENT_ASK_DELAY_RULES=ship_deploy@repo=0 "$AGENT_ASK" sweep demo >/dev/null
  run "$AGENT_ASK" show "$id"; assert_line 'status: cancelled'; assert_line 'answer: '
}

@test "delay override: a message naming no option leaves a queue-held armed ask armed, and assume-due answers it (ar-4765)" {
  delay_setup
  export AGENT_ASK_QUEUE_CMD="$REPO_ROOT/.local/bin/agent-queue"
  local id; id="$(armed sid-1 'fix the flake?')"
  AQ="$AGENT_ASK_QUEUE_CMD" legacy held "tags: ask:$id=fix" --project demo "the next phase" >/dev/null
  "$AGENT_ASK" settle-session sid-1 answered "what is going on here?"
  run "$AGENT_ASK" show "$id"
  assert_line 'status: pending'; assert_line 'assume_answer: fix'
  assert_line --regexp '^assume_at: .+'; refute_line --partial 'assume_disarmed'
  due "$id"
  "$AGENT_ASK" assume-due
  run "$AGENT_ASK" show "$id"; assert_line 'answered_by: judge'; assert_line 'answer: fix'
}

@test "delay override: after it fires, a later session pick still overrides, past an unrelated first message" {
  delay_setup
  local id; id="$(armed sid-1 'fix the flake?')"; due "$id"
  "$AGENT_ASK" assume-due
  "$AGENT_ASK" settle-session sid-1 answered "ok how many phases left?"
  run "$AGENT_ASK" show "$id"; assert_line 'judge_override: none'
  "$AGENT_ASK" settle-session sid-1 answered "wait, park it"
  run "$AGENT_ASK" show "$id"
  assert_line 'judge_override: wait'
  assert_line 'answer: fix'; assert_line 'answered_by: judge'
  # one override closes it
  "$AGENT_ASK" settle-session sid-1 answered "fix"
  run "$AGENT_ASK" show "$id"; assert_line 'judge_override: wait'
}

@test "delay override: a board answer on a fired ask stamps the override and keeps the judge's answer" {
  delay_setup
  local a b; a="$(armed sid-1 'fix the flake?')"; b="$(armed sid-2 'fix this flake?')"
  due "$a"; due "$b"
  "$AGENT_ASK" assume-due
  "$AGENT_ASK" answer "$a" wait 2>/dev/null; "$AGENT_ASK" deliver --all 2>/dev/null
  run "$AGENT_ASK" show "$a"
  assert_line 'judge_override: wait'; assert_line 'judge_override_note: from a board: wait'
  assert_line 'answer: fix'; assert_line 'answered_by: judge'
  assert_called "answered: wait (ask $a)"
  # the same option keeps it: the review judge-eval scores as agreement, and the answer stays
  "$AGENT_ASK" answer "$b" fix 2>/dev/null
  run "$AGENT_ASK" show "$b"
  assert_line 'judge_override: kept'; assert_line 'judge_override_note: from a board: fix'
  assert_line 'answer: fix'; assert_line 'answered_by: judge'
  # a board answer on a pending armed ask records the human's and the override
  local c; c="$(armed sid-3 'fix one more?')"
  "$AGENT_ASK" answer "$c" wait 2>/dev/null
  run "$AGENT_ASK" show "$c"
  assert_line 'judge_override: wait'; assert_line 'answered_by: human'; assert_line 'answer: wait'
}

@test "override: a nested option names one option, not two" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_DELAY_RULES=ship_deploy@repo=0
  fake_judge "$(score ship_deploy)"
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-n "$AGENT_ASK" post --project demo \
    --options 'approve=ship it|approve-with-edits=ship with edits|redo=start over' --recommend approve 'ship?' 2>/dev/null)"
  "$AGENT_ASK" settle-session sid-n answered "approve-with-edits please"
  run "$AGENT_ASK" show "$id"; assert_line 'judge_override: approve-with-edits'
  # negative control: two separate options named is no pick
  id="$(CLAUDE_CODE_SESSION_ID=sid-m "$AGENT_ASK" post --project demo \
    --options 'approve=ship it|approve-with-edits=ship with edits|redo=start over' --recommend approve 'ship again?' 2>/dev/null)"
  "$AGENT_ASK" settle-session sid-m answered "redo or approve-with-edits"
  run "$AGENT_ASK" show "$id"; assert_line 'judge_override: none'
}

@test "delay: demote counts in-window answers, agreeing or not, and precedents read an in-window override" {
  delay_setup
  agent_conf_set ask-judge PRECEDENTS 30
  export AGENT_ASK_LIVE_BAR=5 AGENT_ASK_DEMOTE_MIN=2 AGENT_ASK_DEMOTE_PRECISION=85
  local a b; a="$(armed sid-1 'fix the flake?')"; b="$(armed sid-2 'fix this flake?')"
  "$AGENT_ASK" settle-session sid-1 answered "fix"
  assert [ ! -e "$HOME/.local/state/agent-ask/demoted" ]
  "$AGENT_ASK" settle-session sid-2 answered "wait"
  # 1 of 2 overridden, under 85%: without the agreeing one the window would be under the minimum
  run cat "$HOME/.local/state/agent-ask/demoted"
  assert_output --regexp "^ship_deploy@self	.+	override on ask $b: 1 of its last 2 live answers overridden"
  run "$AGENT_ASK" precedents 2030-01-01T00:00:00+0000
  assert_output --partial "$b (demo): fix this flake? | recommended: fix"
  assert_output --partial 'the human chose: wait'
  refute_output --partial "$a (demo)"
  assert_equal "$(grep -c "$b (demo)" <<<"$output")" 1
  # an in-window override that picks the recommendation over the judge's own answer is kept
  rm "$HOME/.local/state/agent-ask/demoted"
  fake_judge "$(score ship_deploy wait)"
  local c; c="$(armed sid-3 'park the flake?')"
  run "$AGENT_ASK" show "$c"; assert_line 'assume_answer: wait'
  AGENT_ASK_DEMOTE_MIN=99 "$AGENT_ASK" settle-session sid-3 answered "fix"
  run "$AGENT_ASK" precedents 2030-01-01T00:00:00+0000
  assert_output --partial "$c (demo): park the flake? | recommended: wait (park until the row is fixed) | the human chose: fix"
}

@test "line appends one line to a pending ask's context; an answered or missing ask takes none, rc 1 (plan naur P4)" {
  local id; id="$("$AGENT_ASK" post --project demo --kind approval --options 'recs=each line|leave-all=leave' --context 'Lines: - gm-1 (start): a' 'Decision sheet: start or leave?')"
  run "$AGENT_ASK" line "$id" 'gm-2 (sheet): b'
  assert_success
  assert_equal "$(sed -n 's/^context: //p' "$(ask_file "$id")")" 'Lines: - gm-1 (start): a - gm-2 (sheet): b'
  run "$AGENT_ASK" line "$id"
  assert_failure 2
  # NEGATIVE CONTROL: once answered, the ask takes no line, so the caller posts a new sheet
  "$AGENT_ASK" answer "$id" recs >/dev/null 2>&1
  grep -qx 'status: answered' "$(ask_file "$id")" || fail "the answer did not land: $(cat "$(ask_file "$id")")"
  run "$AGENT_ASK" line "$id" 'gm-3 (leave): c'
  assert_failure 1
  ! grep -q 'gm-3' "$(ask_file "$id")" || fail "an answered ask took a line"
  run "$AGENT_ASK" line nope99 'gm-4 (leave): d'
  assert_failure 1
}

@test "line --options adds the answers a line offers, each with its meaning, once; an option with no meaning is refused, rc 2 (ar-10079)" {
  local id; id="$("$AGENT_ASK" post --project demo --kind approval --options 'recs=each line|leave-all=leave' --context 'Lines: - gm-1 (start): a' 'Decision sheet: start or leave?')"
  run "$AGENT_ASK" line --options 'demo start=start it|demo inbox=to the Inbox' "$id" 'demo (project): rows dm-1'
  assert_success
  assert_equal "$(sed -n 's/^options: //p' "$(ask_file "$id")")" 'recs|leave-all|demo start|demo inbox'
  assert_equal "$(sed -n 's/^option_notes: //p' "$(ask_file "$id")")" 'each line|leave|start it|to the Inbox'
  # a second project line names the same answers: nothing is added twice, and its line still joins
  run "$AGENT_ASK" line --options 'DEMO START=start it|demo inbox=to the Inbox' "$id" 'demo (project): rows dm-2'
  assert_success
  assert_equal "$(sed -n 's/^options: //p' "$(ask_file "$id")")" 'recs|leave-all|demo start|demo inbox'
  grep -q 'rows dm-1 - demo (project): rows dm-2$' "$(ask_file "$id")"
  # NEGATIVE CONTROL: an option with no meaning adds nothing, not even the line
  run "$AGENT_ASK" line --options 'demo drop' "$id" 'demo (project): rows dm-3'
  assert_failure 2
  ! grep -q 'dm-3' "$(ask_file "$id")" || fail "a refused line joined"
  run "$AGENT_ASK" line --options
  assert_failure 2
}

@test "a decision sheet's project line offers only answers agent-ask answer takes, and each one settles its row (ar-10079)" {
  local v="$REPO_ROOT/.local/src/fleet-dispatch/lib" choice id pick ctx
  # the sheet and its project line as fleet-dispatch's sheet_put writes them
  # shellcheck source=/dev/null
  source "$v/verdicts.sh"
  # shellcheck source=/dev/null
  source "$v/reconcile.sh"
  local line='demo (project, start or inbox, no recommendation): rows dm-1: dispatch does not list project demo'
  ctx="$SHEET_CTX - $line"
  for choice in 'demo start' 'demo inbox'; do
    id="$("$AGENT_ASK" post --kind approval --project demo --options "$SHEET_OPTS" --recommend recs --why 'the decision sheet' \
      --context "$SHEET_CTX - - dm-9 (leave): held" -- "$SHEET_Q start, move to your sheet, or leave each demo agent row below?")"
    [ -n "$id" ] || fail "no sheet posted"
    # NEGATIVE CONTROL: before the line offers its answers, the human's word for it names no option and is refused
    relay_fixture answer "$choice" "Ask $id: $SHEET_Q ... $line"
    run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote "$choice" "$id" "$choice"
    assert_failure 1; assert_output --partial 'names none (or more than one)'
    run "$AGENT_ASK" line --options "$(sheet_line_opts project demo)" "$id" "$line"
    assert_success
    # the relay of the human's word now takes it, and so does sheet_pick, which settles the row's #ask/<id>/project gate
    run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote "$choice" "$id" "$choice"
    assert_success
    run "$AGENT_ASK" show "$id"
    assert_line 'status: answered'; assert_line "answer: $choice"
    pick=$(sheet_pick dm-1 "$choice" "$(sed -n 's/^context: //p' "$(ask_file "$id")")" demo)
    assert_equal "$pick" "${choice#demo }"
  done
}

@test "a relayed decision-sheet answer takes one option per line, each one the human said (ar-10104)" {
  local v="$REPO_ROOT/.local/src/fleet-dispatch/lib" id plain ctx said='demo inbox, rest leave-all'
  # shellcheck source=/dev/null
  source "$v/verdicts.sh"
  # shellcheck source=/dev/null
  source "$v/reconcile.sh"
  local line='demo (project, inbox): rows dm-1: dispatch does not list project demo'
  id="$("$AGENT_ASK" post --kind approval --project demo --options "$SHEET_OPTS|$(sheet_line_opts project demo)" --recommend recs \
    --why 'the decision sheet' --context "$SHEET_CTX - dm-9 (start): ready - $line" -- "$SHEET_Q start, move to your sheet, or leave each demo agent row below?")"
  [ -n "$id" ] || fail "no sheet posted"
  # NEGATIVE CONTROL: the human said only the project word, so the rest's leave-all is not theirs
  relay_fixture answer 'demo inbox' "Ask $id: $SHEET_Q ..."
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'demo inbox' "$id" "$said"
  assert_failure 1; assert_output --partial "does not pick 'leave-all, demo inbox'"
  # NEGATIVE CONTROL: two options for one line, and two for the rest, are no answer of the sheet
  relay_fixture answer 'demo start, demo inbox' "Ask $id: $SHEET_Q ..."
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'demo start, demo inbox' "$id" 'demo start, demo inbox'
  assert_failure 1; assert_output --partial 'names none (or more than one)'
  relay_fixture answer 'recs, rest leave-all' "Ask $id: $SHEET_Q ..."
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote 'recs, rest leave-all' "$id" 'recs, rest leave-all'
  assert_failure 1; assert_output --partial 'names none (or more than one)'
  # NEGATIVE CONTROL: the human's whole message names a third option, so the quote of two does not stand
  relay_fixture answer "$said, or start-all" "Ask $id: $SHEET_Q ..."
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote "$said" "$id" "$said"
  assert_failure 1; assert_output --partial 'whole message does not pick'
  run "$AGENT_ASK" show "$id"; assert_line 'status: pending'; refute_output --partial 'relayed'
  # NEGATIVE CONTROL: an ask that is no decision sheet still takes one option
  plain="$("$AGENT_ASK" post --project demo --options "$SHEET_OPTS|$(sheet_line_opts project demo)" 'start each demo row?')"
  relay_fixture answer "$said" "Ask $plain: start each demo row?"
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote "$said" "$plain" "$said"
  assert_failure 1; assert_output --partial 'names none (or more than one)'
  # the human said both: the relay records it, and sheet_pick settles each line by its own option
  relay_fixture answer "$said" "Ask $id: $SHEET_Q ..."
  run env CLAUDE_CODE_SESSION_ID=sid-r "$AGENT_ASK" answer --by human --quote "$said" "$id" "$said"
  assert_success
  run "$AGENT_ASK" show "$id"
  assert_line 'status: answered'; assert_line "answer: $said"; assert_line 'answered_by: human'
  ctx=$(sed -n 's/^context: //p' "$(ask_file "$id")")
  assert_equal "$(sheet_pick dm-1 "$said" "$ctx" demo)" inbox
  assert_equal "$(sheet_pick dm-9 "$said" "$ctx")" leave
}
