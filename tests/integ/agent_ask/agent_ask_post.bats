#!/usr/bin/env bats
# agent-ask post: filing an ask, the one-open-question rule per session, the project registry, and the asks refused or routed at post (credentials, rbw, physical actions).
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.

load 'common'

# ── post ─────────────────────────────────────────────────────────────────────

@test "post prints an id and creates exactly one ask file" {
  run post demo "ship it?"
  assert_success
  [ -n "$output" ]
  local n; n="$(find "$HOME/.agent/asks" -name '*.md' | wc -l)"
  assert_equal "$n" '1'
}

@test "post files the ask under its project directory" {
  local id; id="$(post demo 'ship it?')"
  assert [ -f "$HOME/.agent/asks/demo/$id.md" ]
}

@test "post warns of session terms its --context does not define, and still files the ask" {
  # 2026-11-09 YVyqvq: the question led with a flag name, the why cited a doc, and the context
  # opened with an item id, so the human could only ask what was going on.
  local q='Which game should turn scale.net.botsPredicted off next?'
  local opts='a=keep botsPredicted on until you play one|b=turn it off now'
  run --separate-stderr "$AGENT_ASK" post --project demo --options "$opts" --recommend a \
    --why 'scaling-net.md says play first' --context 'ucp-526 phase 3 is in' "$q"
  assert_success
  [[ "$stderr" == *"warning: "*"scale.net.botsPredicted, botsPredicted, scaling-net.md"* ]]
  [[ "$stderr" == *"open --context with one plain-words line"* ]]
  [ -n "$(ls "$HOME/.agent/asks/demo" 2>/dev/null)" ]
  # Defined terms warn of nothing (negative control).
  run --separate-stderr "$AGENT_ASK" post --project demo --options "$opts" --recommend a \
    --why 'scaling-net.md says play first' \
    --context 'scale.net.botsPredicted is the switch that runs bots on your machine; scaling-net.md is the netcode doc' "$q"
  assert_success
  [[ "$stderr" != *warning* ]]
  # Plain words and quoted text need no definitions (negative control).
  run "$AGENT_ASK" post --project demo 'PR #1036 is green, merge it after "fix ar-12 in foo.md", e.g. today in utf-8?'
  assert_success
  # A term counts as named only whole: ucp-5260 in the context does not name ucp-526.
  run --separate-stderr "$AGENT_ASK" post --project demo --context 'ucp-5260 is a row' 'land ucp-526?'
  assert_success
  [[ "$stderr" == *"warning: "*"(ucp-526)"* ]]
}

@test "a new ask starts pending" {
  local id; id="$(post demo 'ship it?')"
  run "$AGENT_ASK" show "$id"
  assert_success
  assert_output --partial 'status: pending'
}

@test "post inside tmux records the tmux session unless --session names one" {
  echo agent-10 > "$NOTES_FIXTURE/tmux.session"
  local id
  id="$(TMUX=/tmp/s,1,0 TMUX_PANE=%306 post demo 'merge it?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'session: agent-10'
  id="$(TMUX=/tmp/s,1,0 "$AGENT_ASK" post --project demo --session other 'merge it?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'session: other'
  # outside tmux nothing is guessed
  id="$(post demo 'merge it?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'session: '
}

@test "post records the asking Claude session, even when --session names a tmux session" {
  local id
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'claude_session: sid-1'
  # agents pass their own tmux name as --session; the owner is still the poster
  "$AGENT_ASK" drop "$id" >/dev/null
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --session agent-1 'merge it?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'claude_session: sid-1'
  assert_line 'session: agent-1'
  # ar-13235: a question on one PR records that PR, and leaves task: (the item that asked) empty: dispatch
  # would park the PR's own item on the ask, in review too, and a resume would be filed on its row
  unset AGENT_QUEUE_ITEM
  id="$(CLAUDE_CODE_SESSION_ID=sid-5 post demo 'rework o/r#8053 or keep it as built?')"
  grep -qx 'about_pr: o/r#8053' "$HOME/.agent/asks/demo/$id.md"
  grep -qx 'task: ' "$HOME/.agent/asks/demo/$id.md"
  # negative controls: two PRs, a post with no session
  id="$(CLAUDE_CODE_SESSION_ID=sid-6 post demo 'rework o/r#8053 or o/r#7 in two parts?')"
  run ! grep '^about_pr:' "$HOME/.agent/asks/demo/$id.md"
  id="$(CLAUDE_CODE_SESSION_ID='' post demo 'rework o/r#8053 from scratch?')"
  run ! grep '^about_pr:' "$HOME/.agent/asks/demo/$id.md"
  id="$(AGENT_QUEUE_ITEM=mine CLAUDE_CODE_SESSION_ID=sid-8 post demo 'rework o/r#8053 as a module?')"
  # an asker that runs an item of its own records both: task: the item that asked, about_pr: the PR
  grep -qx 'about_pr: o/r#8053' "$HOME/.agent/asks/demo/$id.md"
  grep -qx 'task: mine' "$HOME/.agent/asks/demo/$id.md"
  # ar-13614: a yes to "Merge <pr>?" is the merge yes for that PR, so the ask records its head and base; another
  # question records none, and a head that does not read is said
  local head=0123456789abcdef0123456789abcdef01234567
  mkdir -p "$SANDBOX/ghbin"
  printf '#!/bin/sh\necho %s:main\n' "$head" >"$SANDBOX/ghbin/gh"; chmod +x "$SANDBOX/ghbin/gh"
  merges() { sed -n 's/^merges: //p' "$HOME/.agent/asks/demo/$1.md"; }
  PATH="$SANDBOX/ghbin:$PATH"
  id="$(CLAUDE_CODE_SESSION_ID=sid-11 post demo 'Merge o/r#8053?')"
  assert_equal "$(merges "$id")" "o/r#8053@$head:main"
  id="$(CLAUDE_CODE_SESSION_ID=sid-12 post demo 'Land the fix once o/r#8053 merges?')"
  assert_equal "$(merges "$id")" ''
  printf '#!/bin/sh\nexit 1\n' >"$SANDBOX/ghbin/gh"
  CLAUDE_CODE_SESSION_ID=sid-13 run --separate-stderr post demo 'Merge o/r#8054?'
  assert_success
  [[ "$stderr" == *'the head of o/r#8054 did not read'* ]]
  assert_equal "$(merges "${lines[-1]}")" 'o/r#8054'
}

@test "a session with a pending ask cannot post a second one, and is told how to fold it" {
  local first; first="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?')"
  CLAUDE_CODE_SESSION_ID=sid-1 run --separate-stderr post other 'ship it too?'
  assert_failure 2
  [[ "$stderr" == *"pending ask $first"* ]]
  [[ "$stderr" == *'merge it?'* ]]
  [[ "$stderr" == *"agent-ask drop $first superseded"* ]]
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" '1'
}

@test "once its ask is answered or cancelled, the session can ask again" {
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?')"
  "$AGENT_ASK" answer "$id" yes 2>/dev/null
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'ship it?')"
  [ -n "$id" ]
  "$AGENT_ASK" drop "$id" >/dev/null
  run env CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo 'tag it?'
  assert_success
}

@test "another session, or a post with no session id, is not held by someone else's ask" {
  CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?' >/dev/null
  run env CLAUDE_CODE_SESSION_ID=sid-2 "$AGENT_ASK" post --project demo 'ship it?'
  assert_success
  run post demo 'tag it?'
  assert_success
  run post demo 'and this?'
  assert_success
}

@test "post refuses an explicit project the registry does not know, or another spelling of one" {
  registry
  run "$AGENT_ASK" post --project shpo 'typo?'
  assert_failure 2
  run "$AGENT_ASK" post --project monorepo 'alias?'
  assert_failure 2
  # negative control: canonical names from every part of the registry are accepted
  for p in big-platform shop notes-cockpit; do
    run "$AGENT_ASK" post --project "$p" 'ok?'
    assert_success
  done
}

@test "post: a credential for a service we run is refused with its admin path; an outside account is asked" {
  sandbox_runner_on ask-judge
  # The capability gate after this check has its own test below.
  export AGENT_ASK_CAPABILITIES_DOC="$BATS_TEST_TMPDIR/absent.md"
  printf '%s\n' '# Credentials' '' '| Service | Admin path | Steps |' '|---|---|---|' \
    '| mem0 API keys | `POST /api-keys` with the admin JWT | x |' '' '## Other accounts' '| Steam | the human | x |' \
    > "$BATS_TEST_TMPDIR/credentials.md"
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/credentials.md"
  touch "$NOTES_FIXTURE/locked"
  fake_judge "$(SCORE_TYPE=credential_or_account score knowledge)"
  run --separate-stderr "$AGENT_ASK" post --project demo 'mint me a MEM0 key for the panel?'
  assert_failure 2
  assert_output ''
  [[ "$stderr" == *'a credential for mem0, a service we run'*'(POST /api-keys with the admin JWT)'* ]]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: refused at post: a credential for mem0'
  rm -rf "$HOME/.agent/asks/demo"
  # negative controls: a gate and a resume ask each need the ask, so a held service does not cancel them
  run "$AGENT_ASK" post --project demo --kind gate 'mint me a MEM0 key for the panel?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  run "$AGENT_ASK" post --project demo --resume 'echo go' 'mint me a MEM0 key for the panel?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative controls: a service named only past the first table, a word that only contains a
  # service's name, a service named only in the context, and a missing doc are no match
  for q in 'log in to Steam on the mini?' 'add mem0x to the panel?'; do
    run "$AGENT_ASK" post --project demo "$q"
    assert_success
    run cat "$(the_ask)"
    assert_line 'status: pending'
    rm -rf "$HOME/.agent/asks/demo"
  done
  run "$AGENT_ASK" post --project demo --context 'for the mem0 mirror' 'a Steam partner login?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/absent.md"
  run "$AGENT_ASK" post --project demo 'mint me a mem0 key?'
  assert_success
  # and the same text under another type is not a credential ask
  rm -rf "$HOME/.agent/asks/demo"
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/credentials.md"
  fake_judge "$(SCORE_TYPE=ship_deploy score knowledge)"
  run "$AGENT_ASK" post --project demo 'mint me a mem0 key?'
  assert_success
}

@test "post: a credential held in rbw is refused with its rbw get; a locked vault or a bare word is asked" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_CAPABILITIES_DOC="$BATS_TEST_TMPDIR/absent.md"
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/absent.md"
  printf '%s\n' github github-runner-exporter-pat > "$NOTES_FIXTURE/rbw.list"
  fake_judge "$(SCORE_TYPE=credential_or_account score knowledge)"
  run --separate-stderr "$AGENT_ASK" post --project demo 'can I have the GitHub-Runner-Exporter-PAT?'
  assert_failure 2
  [[ "$stderr" == *'a credential we hold in rbw: rbw get github-runner-exporter-pat'* ]]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a bare item name is too broad to match
  run "$AGENT_ASK" post --project demo 'a github token for the runner?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a locked vault matches nothing
  touch "$NOTES_FIXTURE/locked"
  run "$AGENT_ASK" post --project demo 'can I have the github-runner-exporter-pat?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
}

@test "post: a physical action files a sheet row and no hold, with no ask; a resume routes too; a gate stays an ask" {
  sandbox_runner_on ask-judge
  printf '%s\n' '- [ ] chore(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the backup drive is in the drawer\ncapability: physical'
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  local f; f="$(the_ask)"
  local id; id="$(basename "$f" .md)"
  assert_output ""
  [[ "$stderr" == *"Filed sheet row sh-9."* ]]
  # fleet-dispatch repose_ask gates its row on the ask this phrase names (ar-5747, ar-8573)
  [[ "$stderr" == *"Ask $id stands for it while the row is open"* ]]
  [[ "$stderr" == *"Nothing waits on it and the work goes on."* ]]
  assert_called 'notes ptask demo add'
  assert_called "run(demo): plug in the drive? (agent-ask $id; close this row when done) #high"
  assert_not_called 'chore(demo)'
  run cat "$f"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: routed at post: an action, not a decision: sheet row sh-9$'
  assert_line "routed_row: $id"
  rm -rf "$HOME/.agent/asks/demo"
  # a resume runs on the row's close, which answers the ask: it routes the same way, with no hold
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" --resume 'echo go' 'plug in the drive?'
  assert_failure 2
  id="$(basename "$(the_ask)" .md)"
  [[ "$stderr" == *"runs its resume"* ]]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line "routed_row: $id"
  rm -rf "$HOME/.agent/asks/demo"
  # a resume with no human-only key is never refused, as a plain one is: it stays an ask
  run "$AGENT_ASK" post --project demo --resume 'echo go' 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a gate is the asker's to read, so it stays an ask
  run "$AGENT_ASK" post --project demo --context "$ctx" --kind gate 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  assert_line 'kind: gate'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a row that cannot be added leaves the ask with the human
  echo 1 > "$NOTES_FIXTURE/ptask.add.rc"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  refute_line --partial 'routed_row'
  rm -rf "$HOME/.agent/asks/demo" "$NOTES_FIXTURE/ptask.add.rc"
  # negative control: another type is not routed
  : > "$NOTES_FIXTURE/calls.log"
  fake_judge "$(SCORE_TYPE=ci_capacity_ops score knowledge)"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  refute grep -q 'ptask demo add' "$NOTES_FIXTURE/calls.log"
}

@test "post: an action on a repo with no sheet of its own routes to its project's board sheet" {
  sandbox_runner_on ask-judge
  registry
  printf '%s\n' '{"trackers":{"dotfiles":{"owner":"agent-runtime"},"agent-runtime":{"repo":"dotfiles","lab":"x"}}}' > "$PROJECT_MAP_FILE"
  printf '%s\n' '- [ ] run(dotfiles): plug in the drive <!-- id:ar-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  run --separate-stderr "$AGENT_ASK" post --project dotfiles --context $'capability: physical' 'plug in the drive?'
  assert_failure 2
  local id; id="$(basename "$(the_ask dotfiles)" .md)"
  assert_called 'notes ptask agent-runtime add'
  assert_called "run(dotfiles): plug in the drive? (agent-ask $id; close this row when done) #high"
  refute grep -q 'ptask dotfiles add' "$NOTES_FIXTURE/calls.log"
  [[ "$stderr" == *"Filed sheet row ar-9."* ]]
}

@test "post: a repost of an action whose row stands joins that row's ask, filing no second row; a closed row, another sheet or another question files anew" {
  # 2026-12-08: one keyboard test reposted by its waiting work left 40 holds and 20 sheet rows.
  sandbox_runner_on ask-judge
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the backup drive is in the drawer\ncapability: physical'
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  local first; first="$(basename "$(the_ask)" .md)"
  # the row the first post filed stands on the sheet, beside a row for another question and one for another sheet
  sheet_row "$first" demo 'plug in the drive?'
  sheet_row other demo 'plug in the drive now?'
  sheet_row elsewhere other 'plug in the drive?'
  rm -rf "$HOME/.agent/asks/demo"
  : > "$NOTES_FIXTURE/calls.log"
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  assert_output ''
  # fleet-dispatch repose_ask gates its row on the ask this phrase names (ar-5747, ar-8573)
  [[ "$stderr" == *"already on the demo sheet"*"Ask $first stands for it"* ]]
  refute grep -q 'ptask demo add' "$NOTES_FIXTURE/calls.log"
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line "routed_row: $first"
  assert_line "closed_reason: routed at post: an action, not a decision, already on the demo sheet: joined the row of ask $first"
  rm -rf "$HOME/.agent/asks/demo"
  # a resume joins too: closing the one row answers every ask routed to it
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" --resume 'echo go' 'plug in the drive?'
  assert_failure 2
  run cat "$(the_ask)"
  assert_line "routed_row: $first"
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: with only the other question's and the other sheet's rows open, it files anew
  rm -rf "$HOME/.notes/lab"
  sheet_row other demo 'plug in the drive now?'
  sheet_row elsewhere other 'plug in the drive?'
  : > "$NOTES_FIXTURE/calls.log"
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  local id; id="$(basename "$(the_ask)" .md)"
  assert_called "run(demo): plug in the drive? (agent-ask $id; close this row when done) #high"
  run cat "$(the_ask)"
  assert_line "routed_row: $id"
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a row the human closed is done work, so the same act files a new row
  sheet_row "$first" demo 'plug in the drive?' x
  : > "$NOTES_FIXTURE/calls.log"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  id="$(basename "$(the_ask)" .md)"
  assert_called "run(demo): plug in the drive? (agent-ask $id; close this row when done) #high"
}

@test "post: an action whose row notes refuses as an open twin joins that row's ask, so one keyboard test is one Needs you row (ar-8393)" {
  sandbox_runner_on ask-judge
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the P4 test needs both keyboards\ncapability: physical'
  local q='Can you be at one wall panel with a Bluetooth and a USB-C keyboard for the P4 keyboard test once it is paired?'
  # notes refuses the row (exit 3, an open twin outside the sheets agent-ask reads) and names it
  echo 3 > "$NOTES_FIXTURE/ptask.add.rc"
  printf '%s\n' "already open on /x/README.md: - [ ] run(demo): $q (agent-ask old1; close this row when done) #high <!-- id:hc-1 -->" > "$NOTES_FIXTURE/ptask.add.err"
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" "$q"
  assert_failure 2
  assert_output ''
  [[ "$stderr" == *"already on the demo sheet"*"Ask old1 stands for it"* ]]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line 'routed_row: old1'
  assert_line --partial 'joined the row of ask old1'
  # negative control: a twin that names no ask of ours leaves the ask with the human
  rm -rf "$HOME/.agent/asks/demo"
  printf '%s\n' "already open on /x/README.md: - [ ] run(demo): be at a wall panel #high <!-- id:hc-2 -->" > "$NOTES_FIXTURE/ptask.add.err"
  run "$AGENT_ASK" post --project demo --context "$ctx" "$q"
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
}

@test "sweep: a pending action ask post left with the human becomes a run row at #high, one with a resume too; a queue hold, no key, a held or unreadable credential or a live asker stays" {
  sandbox_runner_on ask-judge
  queue_stub
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/absent.md"
  touch "$NOTES_FIXTURE/locked"
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  local ctx=$'the backup drive is in the drawer\ncapability: physical' id
  # post ran with the judge off, so the ask is pending and untyped; the sweep judges it
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?')"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  run "$AGENT_ASK" sweep demo
  assert_line --regexp "^demo	$id	routed	"
  assert_called "run(demo): plug in the drive? (agent-ask $id; close this row when done) #high"
  run cat "$(ask_file "$id")"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: routed at sweep: an action, not a decision: sheet row sh-9$'
  assert_line "routed_row: $id"
  # a second sweep finds nothing to route
  : > "$NOTES_FIXTURE/calls.log"
  run "$AGENT_ASK" sweep demo
  refute_output --partial "$id"
  rm -rf "$HOME/.agent/asks/demo"
  # negative controls: each is judged the same way and stays the human's
  stays() {
    : > "$NOTES_FIXTURE/calls.log"
    run "$AGENT_ASK" sweep demo
    assert_line --regexp "^demo	$1	yours	"
    assert_not_called 'run(demo)'
    grep -qx 'status: pending' "$(ask_file "$1")"
    rm -rf "$HOME/.agent/asks/demo"
  }
  # a resume routes too: the row carries the ask, so its close runs the resume
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --context "$ctx" --resume 'run: echo go' 'plug in the drive?')"
  run "$AGENT_ASK" sweep demo
  assert_line --regexp "^demo	$id	routed	"
  grep -qx "routed_row: $id" "$(ask_file "$id")"
  rm -rf "$HOME/.agent/asks/demo"
  # an action with no human-only key is the agent's, not routed to the human
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo 'plug in the drive?')"
  stays "$id"
  # a credential held in rbw is refused at post, never routed
  printf '%s\n' github-runner-exporter-pat > "$NOTES_FIXTURE/rbw.list"; rm -f "$NOTES_FIXTURE/locked"
  fake_judge "$(SCORE_TYPE=credential_or_account score knowledge)"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --context "$ctx" 'can I have the github-runner-exporter-pat?')"
  stays "$id"
  # a locked vault reads a held credential as none, so it is not routed either
  touch "$NOTES_FIXTURE/locked"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --context "$ctx" 'can I have the github-runner-exporter-pat?')"
  stays "$id"
  # an unlocked vault with no service table to read, or whose list fails, saw only half the checks
  rm -f "$NOTES_FIXTURE/locked"; : > "$NOTES_FIXTURE/rbw.list"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --context "$ctx" 'can I have the github-runner-exporter-pat?')"
  stays "$id"
  printf '%s\n' '| Service | Admin path | Steps |' '|---|---|---|' '| mem0 API keys | `POST /api-keys` | x |' > "$BATS_TEST_TMPDIR/credentials.md"
  printf '#!/usr/bin/env bash\n[ "$1" = unlocked ]\n' > "$BATS_TEST_TMPDIR/rbw-nolist"; chmod +x "$BATS_TEST_TMPDIR/rbw-nolist"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --context "$ctx" 'can I have the github-runner-exporter-pat?')"
  AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/credentials.md" AGENT_ASK_RBW_CMD="$BATS_TEST_TMPDIR/rbw-nolist" stays "$id"
  # positive control: with both checks able to look and neither holding it, the credential is routed
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --context "$ctx" 'can I have the github-runner-exporter-pat?')"
  AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/credentials.md" run "$AGENT_ASK" sweep demo
  assert_line --regexp "^demo	$id	routed	"
  rm -rf "$HOME/.agent/asks/demo"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  # a live asking session may be waiting on the ask, so the sweep leaves it
  printf '#!/usr/bin/env bash\necho "{\\"session_id\\":\\"sid-live\\"}"\n' > "$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" CLAUDE_CODE_SESSION_ID=sid-live "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?')"
  stays "$id"
  rm -f "$SANDBOX/bin/agent-panel"
  # ar-8356: a panel that cannot be read does not show the asker gone, so the sweep leaves it too
  printf '#!/usr/bin/env bash\nexit 3\n' > "$SANDBOX/bin/agent-panel"
  chmod +x "$SANDBOX/bin/agent-panel"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" CLAUDE_CODE_SESSION_ID=sid-gone "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?')"
  stays "$id"
  # positive control: a panel that reads and lacks the asker routes it
  printf '#!/usr/bin/env bash\necho "{\\"session_id\\":\\"sid-other\\"}"\n' > "$SANDBOX/bin/agent-panel"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" CLAUDE_CODE_SESSION_ID=sid-gone "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?')"
  run "$AGENT_ASK" sweep demo
  assert_line --regexp "^demo	$id	routed	"
  rm -rf "$HOME/.agent/asks/demo"
  rm -f "$SANDBOX/bin/agent-panel"
  # a queue item waiting on the ask: answering it releases work, so it is not cancelled
  printf '#!/usr/bin/env bash\n[ "$1" = ask-holds ] && printf "item-1\\t%%s\\topt\\n" "$HELD_ASK"\nexit 0\n' > "$BATS_TEST_TMPDIR/aq-held"
  chmod +x "$BATS_TEST_TMPDIR/aq-held"
  export AGENT_ASK_QUEUE_CMD="$BATS_TEST_TMPDIR/aq-held"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?')"
  HELD_ASK="$id" stays "$id"
  # a queue that cannot be read routes nothing
  printf '#!/usr/bin/env bash\nexit 1\n' > "$BATS_TEST_TMPDIR/aq-held"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?')"
  stays "$id"
}

@test "post: an action ask names a human-only capability key, or it is refused; a missing doc refuses nothing" {
  sandbox_runner_on ask-judge
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/absent.md"
  touch "$NOTES_FIXTURE/locked"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  run --separate-stderr "$AGENT_ASK" post --project demo 're-run forgejo run 65?'
  assert_failure 2
  assert_output ''
  [[ "$stderr" == *'no ask filed: an action ask with no capability: line'*'capabilities.md is yours'*'one of: sudo-workstation gate-label '*'security-click fleet-lease-pin.'* ]]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line 'closed_reason: refused at post: an action ask with no capability: line'
  refute grep -q 'ptask demo add' "$NOTES_FIXTURE/calls.log"
  rm -rf "$HOME/.agent/asks/demo"
  # a word that is no key of the human-only table is refused
  for key in forgejo none; do
    run --separate-stderr "$AGENT_ASK" post --project demo --context $'the run is red on a flake\ncapability: '"$key" 're-run forgejo run 65?'
    assert_failure 2
    [[ "$stderr" == *"capability $key is no key of the human-only table"* ]]
    rm -rf "$HOME/.agent/asks/demo"
  done
  # the fleet-lease pin, which fleet-lease refuses to an agent session, is a key: its ask routes to a row (ar-10100)
  run --separate-stderr "$AGENT_ASK" post --project demo --context $'razer is down\ncapability: fleet-lease-pin' 'pin the fleet lease to the workstation?'
  assert_failure 2
  [[ "$stderr" == *'Filed sheet row'* ]]
  assert_called 'run(demo): pin the fleet lease to the workstation?'
  rm -rf "$HOME/.agent/asks/demo"
  # a credential ask is held to the same key
  fake_judge "$(SCORE_TYPE=credential_or_account score knowledge)"
  run "$AGENT_ASK" post --project demo 'a Steam partner login?'
  assert_failure 2
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a human-only key passes the check, and with an unlocked vault holding nothing
  # for it the credential is routed to a row
  rm -f "$NOTES_FIXTURE/locked"; : > "$NOTES_FIXTURE/rbw.list"
  printf '%s\n' '| Service | Admin path | Steps |' '|---|---|---|' '| mem0 API keys | `POST /api-keys` | x |' > "$BATS_TEST_TMPDIR/credentials.md"
  # negative control: with no service table to read, a service we run is unchecked, so the ask stays
  run "$AGENT_ASK" post --project demo --context $'Steam is a service we do not run\ncapability: outside-credential' 'a Steam partner login?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: an unlocked vault whose `rbw list` fails reads a held credential as none
  printf '#!/usr/bin/env bash\n[ "$1" = unlocked ]\n' > "$BATS_TEST_TMPDIR/rbw-nolist"; chmod +x "$BATS_TEST_TMPDIR/rbw-nolist"
  AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/credentials.md" AGENT_ASK_RBW_CMD="$BATS_TEST_TMPDIR/rbw-nolist" \
    run "$AGENT_ASK" post --project demo --context $'Steam is a service we do not run\ncapability: outside-credential' 'a Steam partner login?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/credentials.md"
  run --separate-stderr "$AGENT_ASK" post --project demo --context $'Steam is a service we do not run; rbw and SOPS hold none\ncapability: outside-credential' 'a Steam partner login?'
  assert_failure 2
  [[ "$stderr" == *"Filed sheet row"* ]]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: routed at post: an action, not a decision'
  assert_called 'run(demo): a Steam partner login?'
  rm -rf "$HOME/.agent/asks/demo"
  # a prose mention of capability: before the key line does not hide the key
  run "$AGENT_ASK" post --project demo --context $'no capability: sso here, a plain partner login\ncapability: outside-credential' 'a Steam partner login?'
  assert_failure 2
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a locked vault reads every held credential as none, so nothing is routed
  touch "$NOTES_FIXTURE/locked"
  run "$AGENT_ASK" post --project demo --context $'Steam is a service we do not run\ncapability: outside-credential' 'a Steam partner login?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  rm -rf "$HOME/.agent/asks/demo"
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/absent.md"
  # negative control: another type needs no key
  fake_judge "$(SCORE_TYPE=ship_deploy score knowledge)"
  run "$AGENT_ASK" post --project demo 're-run forgejo run 65?'
  assert_success
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a doc that cannot be read refuses nothing and says so; the ask routes as before
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  export AGENT_ASK_CAPABILITIES_DOC="$BATS_TEST_TMPDIR/absent.md"
  printf '%s\n' '- [ ] chore(demo): re-run forgejo run 65 <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  run --separate-stderr "$AGENT_ASK" post --project demo 're-run forgejo run 65?'
  assert_failure 2
  [[ "$stderr" == *"no human-only keys read from $BATS_TEST_TMPDIR/absent.md"* ]]
  [[ "$stderr" == *"Filed sheet row sh-9"* ]]
}

@test "released: the close of a routed ask's sheet row answers it done by hold, once, so its resume runs; refused while the row stands or when the ask was never routed (ar-8573)" {
  sandbox_runner_on ask-judge
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  run "$AGENT_ASK" post --project demo --context $'the backup drive is in the drawer\ncapability: physical' --resume 'run: echo go' 'plug in the drive?'
  assert_failure 2
  local f id; f="$(the_ask)"; id="$(basename "$f" .md)"
  sheet_row "$id" demo 'plug in the drive?'
  # the row stands: nothing is answered
  run --separate-stderr "$AGENT_ASK" released "$id"
  assert_failure 1
  [[ "$stderr" == *"the sheet row of ask $id is still open"* ]]
  grep -qx 'status: cancelled' "$f"
  # sheets that cannot be read are not a closed row
  close_row demo
  mv "$HOME/.notes/lab" "$HOME/.notes/lab.away"
  run "$AGENT_ASK" released "$id"
  assert_failure 1
  grep -qx 'status: cancelled' "$f"
  mv "$HOME/.notes/lab.away" "$HOME/.notes/lab"
  # the human closed the row: answered done by hold, its delivery queued, and its resume is resumable once
  run "$AGENT_ASK" released "$id"
  assert_success
  assert_output "answered $id: done (sheet row of ask $id closed)"
  run cat "$f"
  assert_line 'status: answered'
  assert_line 'answer: done'
  assert_line 'answered_by: hold'
  assert_line 'answer_note: its sheet row is closed: the action is done'
  assert_line 'delivery: queued'
  run "$AGENT_ASK" resumable demo
  assert_output "$id	demo	run: echo go	done"
  # a second close answers nothing more
  run "$AGENT_ASK" released "$id"
  assert_failure 1
  run grep -c '^answered_at: ' "$f"
  assert_output 1
  # negative control: an ask that was never routed is not answered by a row
  rm -rf "$HOME/.agent/asks/demo"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo 'plug in the drive?')"
  run "$AGENT_ASK" released "$id"
  assert_failure 1
  grep -qx 'status: pending' "$(ask_file "$id")"
}

@test "released: the retired <hold> word is refused with the usage line (ar-8575, ar-8800)" {
  sandbox_runner_on ask-judge
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  run "$AGENT_ASK" post --project demo --context $'the backup drive is in the drawer\ncapability: physical' 'plug in the drive?'
  assert_failure 2
  local f id; f="$(the_ask)"; id="$(basename "$f" .md)"
  run --separate-stderr "$AGENT_ASK" released "$id" "human-$id"
  assert_failure
  [[ "$stderr" == *"usage: agent-ask released <id>"* ]]
  run cat "$f"
  assert_line 'status: cancelled'
  refute_line --regexp '^answered_by: .+'
}

@test "cancel: a routed ask's cancel while its row stands marks it, so the row's close answers nothing; a closed row or a pending ask is left unmarked (ar-8573)" {
  # 2026-12-08: the human cancelled reposts of hc-1712/hc-1713, and 18 human- holds stood until hold-age paged.
  sandbox_runner_on ask-judge
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the backup drive is in the drawer\ncapability: physical'
  run "$AGENT_ASK" post --project demo --context "$ctx" --resume 'run: echo go' 'plug in the drive?'
  assert_failure 2
  local f id; f="$(the_ask)"; id="$(basename "$f" .md)"
  sheet_row "$id" demo 'plug in the drive?'
  run --separate-stderr "$AGENT_ASK" drop "$id" "human 2026-12-08: a duplicate"
  assert_success
  [[ "$stderr" == *"the sheet row of ask $id stays for the human to close"* ]]
  run cat "$f"
  assert_line 'status: cancelled'
  assert_line 'closed_reason: human 2026-12-08: a duplicate'
  assert_line --regexp '^routed_cancelled: '
  # the row now reads closed, yet its close (assume-due, released) answers nothing done
  close_row demo
  run --separate-stderr "$AGENT_ASK" released "$id"
  assert_failure 1
  [[ "$stderr" == *"cancelled after it was routed"* ]]
  "$AGENT_ASK" assume-due 2>/dev/null
  run "$AGENT_ASK" resumable demo
  refute_output --partial "$id"
  grep -qx 'status: cancelled' "$f"
  # a second cancel is no new fact
  run "$AGENT_ASK" drop "$id" again
  assert_success
  rm -rf "$HOME/.agent/asks/demo" "$HOME/.notes/lab"
  # negative control: the human did the act first (the row is closed), so the cancel marks nothing
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  id="$(basename "$(the_ask)" .md)"
  sheet_row "$id" demo 'plug in the drive?' x
  run "$AGENT_ASK" drop "$id" dup
  assert_success
  refute grep -q '^routed_cancelled: ' "$(the_ask)"
  # negative control: sheets that cannot be read keep the mark, so a failed read never answers an ask done
  rm -rf "$HOME/.agent/asks/demo" "$HOME/.notes/lab"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  id="$(basename "$(the_ask)" .md)"
  run "$AGENT_ASK" drop "$id" dup
  assert_success
  grep -q '^routed_cancelled: ' "$(the_ask)"
  # negative control: a pending ask's cancel touches no row and no hold
  rm -rf "$HOME/.agent/asks/demo"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo 'plug in the drive?')"
  run "$AGENT_ASK" drop "$id" moot
  assert_success
  refute grep -q '^routed_cancelled: ' "$(ask_file "$id")"
}

@test "post: a blocker action routes once; a later post on that blocker joins the routed ask while its row stands, and files anew once the row is closed (ar-8190)" {
  sandbox_runner_on ask-judge
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the backup drive is in the drawer\ncapability: physical'
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-a "$AGENT_ASK" post --project demo --blocker kblack0610/demo:drive --context "$ctx" 'plug in the drive?'
  assert_failure 2
  local f id; f="$(the_ask)"; id="$(basename "$f" .md)"
  grep -qx "routed_row: $id" "$f"
  # the row stands: a second session on the same blocker joins the routed ask, no second row
  sheet_row "$id" demo 'plug in the drive?'
  : > "$NOTES_FIXTURE/calls.log"
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-b "$AGENT_ASK" post --project demo --blocker kblack0610/demo:drive --context 'the nightly backup needs it' 'plug in the drive?'
  assert_failure 2
  assert_output ''
  [[ "$stderr" == *"blocker kblack0610/demo:drive is already an action on the human's sheet; ask $id stands for it"* ]]
  assert_not_called 'ptask demo add'
  assert_equal "$(the_ask | wc -l)" 1
  grep -qx 'claude_session: sid-b' "$f"
  grep -qx 'status: cancelled' "$f"
  # negative control: once the row is closed, the blocker is new work, routed afresh
  close_row demo
  run env CLAUDE_CODE_SESSION_ID=sid-c "$AGENT_ASK" post --project demo --blocker kblack0610/demo:drive --context "$ctx" 'plug in the drive?'
  assert_failure 2
  assert_equal "$(the_ask | wc -l)" 2
  assert_called 'ptask demo add'
}

@test "assume-due: a routed ask whose row is closed is answered done, as the row's close would; one whose row stands, or that was cancelled, is left (ar-8573)" {
  sandbox_runner_on ask-judge
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the backup drive is in the drawer\ncapability: physical'
  run "$AGENT_ASK" post --project demo --context "$ctx" --resume 'run: echo go' 'plug in the drive?'
  assert_failure 2
  local f id; f="$(the_ask)"; id="$(basename "$f" .md)"
  sheet_row "$id" demo 'plug in the drive?'
  # the row stands: nothing is answered
  "$AGENT_ASK" assume-due 2>/dev/null
  grep -qx 'status: cancelled' "$f"
  # the row is closed (the human ticked it): the pass answers it, once
  close_row demo
  run --separate-stderr "$AGENT_ASK" assume-due
  [[ "$stderr" == *"$id answered done: its sheet row of ask $id is closed"* ]]
  run cat "$f"
  assert_line 'status: answered'
  assert_line 'answered_by: hold'
  "$AGENT_ASK" assume-due 2>/dev/null
  run grep -c '^answered_at: ' "$f"
  assert_output 1
  # negative control: sheets that cannot be read answer nothing
  rm -rf "$HOME/.agent/asks/demo" "$HOME/.notes/lab"
  run "$AGENT_ASK" post --project demo --context "$ctx" --resume 'run: echo go' 'plug in the drive?'
  assert_failure 2
  f="$(the_ask)"
  "$AGENT_ASK" assume-due 2>/dev/null
  grep -qx 'status: cancelled' "$f"
  # A board wait uses the same due pass, answering its option after a done marker (ar-12069).
  rm -rf "$HOME/.agent/asks/demo"
  local sheet
  id="$(SETTINGS_OVERRIDES="$(judge_off)" post demo 'Land after the deploy key is added?')"
  f="$(ask_file "$id")"
  printf '%s\n' 'waits_row: ar-8847' 'waits_option: land' >> "$f"
  sheet="$HOME/.notes/lab/projects/current/demo/README.md"
  mkdir -p "$(dirname "$sheet")"
  printf '%s\n' '- [ ] run(deploy): add key <!-- id:ar-8847 -->' > "$sheet"
  "$AGENT_ASK" assume-due 2>/dev/null
  grep -qx 'status: pending' "$f"
  printf '%s\n' '- [x] run(deploy): add key <!-- id:ar-8847 done:2026-12-22 -->' > "$sheet"
  run --separate-stderr "$AGENT_ASK" assume-due
  assert_success
  [[ "$stderr" == *"$id answered land: board row ar-8847 is done"* ]]
  run cat "$f"
  assert_line 'status: answered'
  assert_line 'answer: land'
  assert_line 'answered_by: hold'
  assert_line 'delivery: queued'
}

@test "post --set: a check that reads a who: human key needs a --set naming it; the set is checked and shown on its option" {
  local chk='[ "$(settings get pace.PACE_SLACK_PCT)" = nope ]'
  run --separate-stderr "$AGENT_ASK" post --project demo --options 'on=dispatch release rows|off=leave them' --check "$chk" 'turn release rows on?'
  assert_failure 2
  [[ "$stderr" == *"reads pace.PACE_SLACK_PCT, a who: human setting"*"--set 'pace.PACE_SLACK_PCT=<value>|'"* ]] || fail "$stderr"
  [ -z "$(the_ask)" ] || fail "a refused post filed an ask"
  # a quoted key, or a who: human key read after another key, is caught too
  for c in '[ "$(settings get "pace.PACE_SLACK_PCT")" = nope ]' '[ "$(settings get runner.ask-judge.ENABLED)$(settings get pace.PACE_SLACK_PCT)" = x ]'; do
    run --separate-stderr "$AGENT_ASK" post --project demo --options 'on=x|off=y' --check "$c" 'turn release rows on?'
    assert_failure 2
    [[ "$stderr" == *"reads pace.PACE_SLACK_PCT, a who: human setting"* ]] || fail "$c: $stderr"
  done
  # a --set for another key does not cover the key the check reads
  run "$AGENT_ASK" post --project demo --options 'on=x|off=y' --set 'pace.RESERVE_PCT=9|' --check "$chk" 'turn release rows on?'
  assert_failure 2
  # each --set entry is a known, unlocked key with a value of its type, one entry per option at most
  for s in 'pace.PACE_SLACK_PCT=maybe|' 'pace.PACE_SLACK_PCT|' 'no.such.key=1|' 'pace.PACE_SLACK_PCT=12|x=1|y=2'; do
    run "$AGENT_ASK" post --project demo --options 'on=x|off=y' --set "$s" 'turn release rows on?'
    assert_failure 2
  done
  run "$AGENT_ASK" post --project demo --set 'pace.PACE_SLACK_PCT=12' 'turn release rows on?'
  assert_failure 2
  [ -z "$(the_ask)" ] || fail "a refused post filed an ask"
  run "$AGENT_ASK" post --project demo --options 'on=dispatch release rows|off=leave them' --set 'pace.PACE_SLACK_PCT=12|' --check "$chk" 'turn release rows on?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'set: pace.PACE_SLACK_PCT=12|'
  assert_line 'option_notes: dispatch release rows, sets pace.PACE_SLACK_PCT to 12|leave them'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a check on a who: any key needs no --set
  run "$AGENT_ASK" post --project demo --options 'on=x|off=y' --check '[ "$(settings get runner.ask-judge.ENABLED)" = nope ]' 'judge on?'
  assert_success
  run cat "$(the_ask)"
  refute_line --regexp '^set: '
}
