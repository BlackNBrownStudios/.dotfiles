#!/usr/bin/env bats
# agent-ask post: filing an ask, the one-open-question rule per session, the project registry, and the asks refused or routed at post (credentials, rbw, physical actions).
# One file per ask at ~/.agent/asks/{project}/{id}.md, flat `key: value`; HOME is sandboxed, so ASKS_ROOT lands inside the test tmpdir.
# The setup and helpers are in common.bash beside it.
# shard-seconds: 13 (split from the old agent_ask.bats, pro rata to its lines; an estimate, never measured)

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
  "$AGENT_ASK" cancel "$id" >/dev/null
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 "$AGENT_ASK" post --project demo --session agent-1 'merge it?')"
  run "$AGENT_ASK" show "$id"
  assert_line 'claude_session: sid-1'
  assert_line 'session: agent-1'
}

@test "a session with a pending ask cannot post a second one, and is told how to fold it" {
  local first; first="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?')"
  CLAUDE_CODE_SESSION_ID=sid-1 run --separate-stderr post other 'ship it too?'
  assert_failure 2
  [[ "$stderr" == *"pending ask $first"* ]]
  [[ "$stderr" == *'merge it?'* ]]
  [[ "$stderr" == *"agent-ask cancel $first superseded"* ]]
  assert_equal "$(find "$HOME/.agent/asks" -name '*.md' | wc -l)" '1'
}

@test "once its ask is answered or cancelled, the session can ask again" {
  local id; id="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'merge it?')"
  "$AGENT_ASK" answer "$id" yes 2>/dev/null
  id="$(CLAUDE_CODE_SESSION_ID=sid-1 post demo 'ship it?')"
  [ -n "$id" ]
  "$AGENT_ASK" cancel "$id" >/dev/null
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
  # An unheld credential is routed to a sheet row (the routed test below); a hold that cannot be set
  # keeps it an ask, so these negative controls read the held-credential check alone.
  printf '#!/usr/bin/env bash\nexit 1\n' > "$BATS_TEST_TMPDIR/hold-fail"; chmod +x "$BATS_TEST_TMPDIR/hold-fail"
  export AGENT_ASK_HOLD_CMD="$BATS_TEST_TMPDIR/hold-fail"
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
  # An unheld credential is routed to a sheet row (the routed test below); a hold that cannot be set
  # keeps it an ask, so these negative controls read the held-credential check alone.
  printf '#!/usr/bin/env bash\nexit 1\n' > "$BATS_TEST_TMPDIR/hold-fail"; chmod +x "$BATS_TEST_TMPDIR/hold-fail"
  export AGENT_ASK_HOLD_CMD="$BATS_TEST_TMPDIR/hold-fail"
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

@test "post: a physical action becomes a hold and a sheet row, with no ask; a resume routes too, its hold carrying the ask; a gate stays an ask" {
  sandbox_runner_on ask-judge
  printf '%s\n' '- [ ] chore(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  hold_stub
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the backup drive is in the drawer\ncapability: physical'
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  local f; f="$(the_ask)"
  local id; id="$(basename "$f" .md)"
  assert_output ""
  [[ "$stderr" == *"Filed sheet row sh-9 and hold human-$id"* ]]
  # fleet-dispatch repose_ask reads the hold from this phrase (ar-5747)
  [[ "$stderr" == *"'agent-hold check human-$id'"* ]]
  assert_called 'notes ptask demo add'
  assert_called "run(demo): plug in the drive? (agent-ask $id; when done: agent-hold release human-$id) #high"
  assert_not_called 'chore(demo)'
  assert_called "agent-hold release human-$id"
  run cat "$BATS_TEST_TMPDIR/hold.calls"
  assert_output "set human-$id --kind resource --by agent-ask the human must: plug in the drive? (agent-ask $id, a row on the demo sheet); release when done"
  run cat "$f"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: routed at post: .*sheet row sh-9, hold human-'
  assert_line "routed_hold: human-$id"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.calls"
  : > "$NOTES_FIXTURE/calls.log"
  # a resume runs on the answer, so the hold carries the ask and its release answers it
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" --resume 'echo go' 'plug in the drive?'
  assert_failure 2
  id="$(basename "$(the_ask)" .md)"
  [[ "$stderr" == *"Its release answers ask $id done"* ]]
  run cat "$BATS_TEST_TMPDIR/hold.calls"
  assert_output --partial "set human-$id --kind resource --by agent-ask --ask $id "
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line "routed_hold: human-$id"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.calls"
  # a resume with no human-only key is never refused, as a plain one is: it stays an ask
  run "$AGENT_ASK" post --project demo --resume 'echo go' 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  assert [ ! -e "$BATS_TEST_TMPDIR/hold.calls" ]
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a gate is the asker's to read, so it stays an ask
  run "$AGENT_ASK" post --project demo --context "$ctx" --kind gate 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  assert_line 'kind: gate'
  assert [ ! -e "$BATS_TEST_TMPDIR/hold.calls" ]
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a row that cannot be added takes the hold back and leaves the ask
  echo 1 > "$NOTES_FIXTURE/ptask.add.rc"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  run tail -n1 "$BATS_TEST_TMPDIR/hold.calls"
  assert_output --regexp '^release human-'
  rm -rf "$HOME/.agent/asks/demo" "$NOTES_FIXTURE/ptask.add.rc"
  # negative control: a hold that cannot be set adds no row and leaves the ask
  printf '#!/usr/bin/env bash\nexit 1\n' > "$BATS_TEST_TMPDIR/hold"
  : > "$NOTES_FIXTURE/calls.log"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  refute grep -q 'ptask demo add' "$NOTES_FIXTURE/calls.log"
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: another type is not routed
  export AGENT_ASK_HOLD_CMD="$BATS_TEST_TMPDIR/hold-unused"
  : > "$NOTES_FIXTURE/calls.log"
  fake_judge "$(SCORE_TYPE=ci_capacity_ops score knowledge)"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  refute grep -q 'ptask demo add' "$NOTES_FIXTURE/calls.log"
}

@test "post: an action on a repo with no sheet of its own routes to its project_board sheet" {
  sandbox_runner_on ask-judge
  registry
  printf '%s\n' '{"trackers":{"dotfiles":{"owner":"agent-runtime"},"agent-runtime":{"repo":"dotfiles","lab":"x"}}}' > "$PROJECT_MAP_FILE"
  printf '%s\n' '- [ ] run(dotfiles): plug in the drive <!-- id:ar-9 -->' > "$NOTES_FIXTURE/ptask.added"
  hold_stub
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  run --separate-stderr "$AGENT_ASK" post --project dotfiles --context $'capability: physical' 'plug in the drive?'
  assert_failure 2
  local id; id="$(basename "$(the_ask dotfiles)" .md)"
  assert_called 'notes ptask agent-runtime add'
  assert_called "run(dotfiles): plug in the drive? (agent-ask $id; when done: agent-hold release human-$id) #high"
  refute grep -q 'ptask dotfiles add' "$NOTES_FIXTURE/calls.log"
  run cat "$BATS_TEST_TMPDIR/hold.calls"
  assert_output --partial "a row on the agent-runtime sheet"
}

@test "post: a repost of an action already routed joins its standing hold, filing no second row or hold; a resume, another sheet or another question files anew" {
  # 2026-12-08: one keyboard test reposted by its waiting work left 40 holds and 20 sheet rows.
  sandbox_runner_on ask-judge
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  hold_stub
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the backup drive is in the drawer\ncapability: physical'
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  local first; first="$(basename "$(the_ask)" .md)"
  # agent-hold list as it reads the first post's hold, the oldest of two for this question, plus
  # an older one for the same question on another sheet and one for another question
  local held=$'\t2026-12-08T09:00:00-0800\tagent-ask\tthe human must: '
  printf '%s\n' \
    "human-other${held}plug in the drive? (agent-ask other, a row on the elsewhere sheet); release when done" \
    "human-diff${held}plug in the drive now? (agent-ask diff, a row on the demo sheet); release when done" \
    "human-$first${held/09:00/10:00}plug in the drive? (agent-ask $first, a row on the demo sheet); release when done" \
    "human-later${held/09:00/11:00}plug in the drive? (agent-ask later, a row on the demo sheet); release when done" \
    > "$BATS_TEST_TMPDIR/hold.list"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.calls"
  : > "$NOTES_FIXTURE/calls.log"
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  assert_output ''
  # fleet-dispatch repose_ask gates its row on the hold this phrase names (ar-5747)
  [[ "$stderr" == *"already on the demo sheet"*"'agent-hold check human-$first'"* ]]
  refute grep -q 'ptask demo add' "$NOTES_FIXTURE/calls.log"
  assert [ ! -e "$BATS_TEST_TMPDIR/hold.calls" ]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line "routed_hold: human-$first"
  assert_line "closed_reason: routed at post: an action, not a decision, already on the demo sheet: joined hold human-$first"
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a resume needs a hold that answers its own ask, so it files its own
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" --resume 'echo go' 'plug in the drive?'
  assert_failure 2
  local id; id="$(basename "$(the_ask)" .md)"
  grep -q "^set human-$id .*--ask $id " "$BATS_TEST_TMPDIR/hold.calls"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.calls"
  # negative control: with only the other sheet's and the other question's holds standing, it files anew
  sed -i '3,4d' "$BATS_TEST_TMPDIR/hold.list"
  : > "$NOTES_FIXTURE/calls.log"
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  id="$(basename "$(the_ask)" .md)"
  assert_called "run(demo): plug in the drive? (agent-ask $id; when done: agent-hold release human-$id) #high"
  grep -q "^set human-$id " "$BATS_TEST_TMPDIR/hold.calls"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.calls"
  # a backslash and a double space join the reason agent-hold stored squeezed, granted or not
  printf '%s\n' "human-bs${held}copy C:\\new  to the drive? (agent-ask bs, a row on the demo sheet); release when done (granted: hc-1)" \
    | sed 's/  to/ to/' > "$BATS_TEST_TMPDIR/hold.list"
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" 'copy C:\new  to the drive?'
  assert_failure 2
  [[ "$stderr" == *"'agent-hold check human-bs'"* ]]
  assert [ ! -e "$BATS_TEST_TMPDIR/hold.calls" ]
}

@test "post: an action whose row stands on the sheet with no hold joins that row, so one keyboard test is one Needs you row (ar-8393)" {
  sandbox_runner_on ask-judge
  hold_stub
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the P4 test needs both keyboards\ncapability: physical'
  local q='Can you be at one wall panel with a Bluetooth and a USB-C keyboard for the P4 keyboard test once it is paired?'
  # notes refuses the row (exit 3, an open twin) and names it, whose hold is free
  echo 3 > "$NOTES_FIXTURE/ptask.add.rc"
  printf '%s\n' "already open on /x/README.md: - [ ] run(demo): $q (agent-ask old1; when done: agent-hold release human-old1) #high <!-- id:hc-1 -->" > "$NOTES_FIXTURE/ptask.add.err"
  run --separate-stderr "$AGENT_ASK" post --project demo --context "$ctx" "$q"
  assert_failure 2
  assert_output ''
  [[ "$stderr" == *"already on the demo sheet"*"'agent-hold check human-old1'"* ]]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line 'routed_hold: human-old1'
  assert_line --partial 'joined hold human-old1'
  # the old row's hold is left as it is, and the new one taken back
  refute grep -q '^set human-old1' "$BATS_TEST_TMPDIR/hold.calls"
  grep -q '^release human-' "$BATS_TEST_TMPDIR/hold.calls"
  # negative control: a resume needs the hold that answers its own ask, so it never joins
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.calls"
  run "$AGENT_ASK" post --project demo --context "$ctx" --resume 'echo go' "$q"
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
  # negative control: a twin that names no hold of ours leaves the ask with the human
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.calls"
  printf '%s\n' "already open on /x/README.md: - [ ] run(demo): be at a wall panel #high <!-- id:hc-2 -->" > "$NOTES_FIXTURE/ptask.add.err"
  run "$AGENT_ASK" post --project demo --context "$ctx" "$q"
  assert_success
  run cat "$(the_ask)"
  assert_line 'status: pending'
}

@test "sweep: a pending action ask post left with the human becomes a run row at #high, one with a resume too; a queue hold, no key, a held or unreadable credential or a live asker stays" {
  sandbox_runner_on ask-judge
  queue_stub
  hold_stub
  export AGENT_ASK_CREDENTIALS_DOC="$BATS_TEST_TMPDIR/absent.md"
  touch "$NOTES_FIXTURE/locked"
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  local ctx=$'the backup drive is in the drawer\ncapability: physical' id
  # post ran with the judge off, so the ask is pending and untyped; the sweep judges it
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?')"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  run "$AGENT_ASK" sweep demo
  assert_line --regexp "^demo	$id	routed	"
  assert_called "run(demo): plug in the drive? (agent-ask $id; when done: agent-hold release human-$id) #high"
  run cat "$(ask_file "$id")"
  assert_line 'status: cancelled'
  assert_line --regexp '^closed_reason: routed at sweep: an action, not a decision: sheet row sh-9, hold human-'
  run cat "$BATS_TEST_TMPDIR/hold.calls"
  assert_output --partial "set human-$id --kind resource --by agent-ask"
  # a second sweep finds nothing to route
  : > "$NOTES_FIXTURE/calls.log"
  run "$AGENT_ASK" sweep demo
  refute_output --partial "$id"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.calls"
  # negative controls: each is judged the same way and stays the human's
  stays() {
    : > "$NOTES_FIXTURE/calls.log"
    run "$AGENT_ASK" sweep demo
    assert_line --regexp "^demo	$1	yours	"
    assert_not_called 'run(demo)'
    grep -qx 'status: pending' "$(ask_file "$1")"
    rm -rf "$HOME/.agent/asks/demo"
  }
  # a resume routes too: the hold carries the ask, so its release runs the resume
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo --context "$ctx" --resume 'run: echo go' 'plug in the drive?')"
  run "$AGENT_ASK" sweep demo
  assert_line --regexp "^demo	$id	routed	"
  grep -qx "routed_hold: human-$id" "$(ask_file "$id")"
  grep -q "^set human-$id .*--ask $id " "$BATS_TEST_TMPDIR/hold.calls"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.calls"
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
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.calls"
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
  hold_stub
  touch "$NOTES_FIXTURE/locked"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  run --separate-stderr "$AGENT_ASK" post --project demo 're-run forgejo run 65?'
  assert_failure 2
  assert_output ''
  [[ "$stderr" == *'no ask filed: an action ask with no capability: line'*'capabilities.md is yours'*'one of: sudo-workstation gate-label '*'security-click.'* ]]
  run cat "$(the_ask)"
  assert_line 'status: cancelled'
  assert_line 'closed_reason: refused at post: an action ask with no capability: line'
  refute grep -q 'ptask demo add' "$NOTES_FIXTURE/calls.log"
  assert [ ! -e "$BATS_TEST_TMPDIR/hold.calls" ]
  rm -rf "$HOME/.agent/asks/demo"
  # a word that is no key of the human-only table is refused
  for key in forgejo none; do
    run --separate-stderr "$AGENT_ASK" post --project demo --context $'the run is red on a flake\ncapability: '"$key" 're-run forgejo run 65?'
    assert_failure 2
    [[ "$stderr" == *"capability $key is no key of the human-only table"* ]]
    rm -rf "$HOME/.agent/asks/demo"
  done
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

@test "released: a routed ask's hold release answers it done by hold, once, so its resume runs; refused while the hold stands or for another hold (ar-8190)" {
  sandbox_runner_on ask-judge
  hold_stub
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  run "$AGENT_ASK" post --project demo --context $'the backup drive is in the drawer\ncapability: physical' --resume 'run: echo go' 'plug in the drive?'
  assert_failure 2
  local f id; f="$(the_ask)"; id="$(basename "$f" .md)"
  # the hold still stands: nothing is answered
  echo 1 > "$BATS_TEST_TMPDIR/hold.rc"
  run --separate-stderr "$AGENT_ASK" released "$id" "human-$id"
  assert_failure 1
  [[ "$stderr" == *"hold human-$id still stands"* ]]
  grep -qx 'status: cancelled' "$f"
  # a hold agent-hold cannot read is not a released one
  echo 2 > "$BATS_TEST_TMPDIR/hold.rc"
  run "$AGENT_ASK" released "$id" "human-$id"
  assert_failure 1
  grep -qx 'status: cancelled' "$f"
  # another hold is not this ask's
  echo 0 > "$BATS_TEST_TMPDIR/hold.rc"
  run --separate-stderr "$AGENT_ASK" released "$id" human-other
  assert_failure 1
  [[ "$stderr" == *"was not routed to hold human-other"* ]]
  # released: answered done by hold, its delivery queued, and its resume is resumable once
  run "$AGENT_ASK" released "$id" "human-$id"
  assert_success
  run cat "$f"
  assert_line 'status: answered'
  assert_line 'answer: done'
  assert_line 'answered_by: hold'
  assert_line "answer_note: hold human-$id released: the action is done"
  assert_line 'delivery: queued'
  run "$AGENT_ASK" resumable demo
  assert_output "$id	demo	run: echo go	done"
  # a second release answers nothing more
  run "$AGENT_ASK" released "$id" "human-$id"
  assert_failure 1
  run grep -c '^answered_at: ' "$f"
  assert_output 1
  # negative control: an ask that was never routed is not answered by a hold
  rm -rf "$HOME/.agent/asks/demo"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo 'plug in the drive?')"
  run "$AGENT_ASK" released "$id" "human-$id"
  assert_failure 1
  grep -qx 'status: pending' "$(ask_file "$id")"
}

@test "cancel: a routed ask's cancel releases its own hold without answering it done, its waiting rows moved to the cancelled ask; a hold a blocker or a joiner waits on, an unread hold or an unread board stays (ar-8410)" {
  # 2026-12-08: the human cancelled reposts of hc-1712/hc-1713, and 18 human- holds stood until hold-age paged.
  sandbox_runner_on ask-judge
  hold_stub
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the backup drive is in the drawer\ncapability: physical'
  run "$AGENT_ASK" post --project demo --context "$ctx" --resume 'run: echo go' 'plug in the drive?'
  assert_failure 2
  local f id; f="$(the_ask)"; id="$(basename "$f" .md)"
  # the board as notes prints it: one open agent row waits on the hold, a closed one and another hold's row do not
  jq -n --arg h "hold/human-$id" '{rows: [
    {profile: "bnb", project: "demo", lane: "agent", id: "dm-1", state: "open", tags_cased: [$h, "plan"]},
    {profile: "bnb", project: "demo", lane: "agent", id: "dm-2", state: "done", tags_cased: [$h]},
    {profile: "", project: "demo", lane: "human", id: "dm-3", state: "open", tags_cased: ["hold/human-other"]}]}' \
    > "$NOTES_FIXTURE/board.json"
  echo 1 > "$BATS_TEST_TMPDIR/hold.rc"
  : > "$NOTES_FIXTURE/calls.log"; : > "$BATS_TEST_TMPDIR/hold.calls"
  run --separate-stderr "$AGENT_ASK" cancel "$id" "human 2026-12-08: a duplicate"
  assert_success
  [[ "$stderr" == *"released human-$id"* ]]
  grep -qx "release human-$id" "$BATS_TEST_TMPDIR/hold.calls" || fail "$(cat "$BATS_TEST_TMPDIR/hold.calls")"
  assert_called "notes --profile bnb ptask demo --agent tag --add ask/$id --remove hold/human-$id dm-1"
  assert_not_called 'dm-2'
  assert_not_called 'dm-3'
  run cat "$f"
  assert_line 'status: cancelled'
  assert_line 'closed_reason: human 2026-12-08: a duplicate'
  assert_line --regexp '^routed_cancelled: '
  # the hold now reads free, yet its release (agent-hold release calls agent-ask released) answers nothing done
  echo 0 > "$BATS_TEST_TMPDIR/hold.rc"
  run --separate-stderr "$AGENT_ASK" released "$id" "human-$id"
  assert_failure 1
  [[ "$stderr" == *"cancelled after it was routed"* ]]
  run "$AGENT_ASK" resumable demo
  refute_output --partial "$id"
  grep -qx 'status: cancelled' "$f"
  # a second cancel finds no hold standing and releases nothing
  : > "$BATS_TEST_TMPDIR/hold.calls"
  run "$AGENT_ASK" cancel "$id" again
  assert_success
  refute grep -q '^release ' "$BATS_TEST_TMPDIR/hold.calls"
  rm -rf "$HOME/.agent/asks/demo"
  # NEGATIVE CONTROL: an ask that joined another's hold leaves that hold to its own ask
  local held=$'\t2026-12-08T09:00:00-0800\tagent-ask\tthe human must: '
  printf '%s\n' "human-first${held}plug in the drive? (agent-ask first, a row on the demo sheet); release when done" > "$BATS_TEST_TMPDIR/hold.list"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  id="$(basename "$(the_ask)" .md)"
  grep -qx 'routed_hold: human-first' "$(the_ask)"
  echo 1 > "$BATS_TEST_TMPDIR/hold.rc"; : > "$BATS_TEST_TMPDIR/hold.calls"
  run "$AGENT_ASK" cancel "$id" dup
  assert_success
  refute grep -q '^release ' "$BATS_TEST_TMPDIR/hold.calls"
  rm -rf "$HOME/.agent/asks/demo" "$BATS_TEST_TMPDIR/hold.list"
  # NEGATIVE CONTROL: a board that cannot be read keeps the hold, so no waiting row starts as if the act were done
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  id="$(basename "$(the_ask)" .md)"
  rm -f "$NOTES_FIXTURE/board.json"; : > "$BATS_TEST_TMPDIR/hold.calls"
  run --separate-stderr "$AGENT_ASK" cancel "$id" dup
  assert_success
  [[ "$stderr" == *"the board could not be read"*"agent-hold release human-$id"* ]]
  refute grep -q '^release ' "$BATS_TEST_TMPDIR/hold.calls"
  # NEGATIVE CONTROL: an unreadable hold stays and says so, the ask still marked so no later release answers it done
  rm -rf "$HOME/.agent/asks/demo"; printf '{"rows": []}\n' > "$NOTES_FIXTURE/board.json"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  id="$(basename "$(the_ask)" .md)"
  echo 3 > "$BATS_TEST_TMPDIR/hold.rc"; : > "$BATS_TEST_TMPDIR/hold.calls"
  run --separate-stderr "$AGENT_ASK" cancel "$id" dup
  assert_success
  [[ "$stderr" == *"hold human-$id stays: it could not be read; agent-hold release human-$id"* ]]
  refute grep -q '^release ' "$BATS_TEST_TMPDIR/hold.calls"
  grep -q '^routed_cancelled: ' "$(the_ask)"
  # NEGATIVE CONTROL: sessions stopped on a blocker wait on agent-hold check, so its hold stays
  rm -rf "$HOME/.agent/asks/demo"
  run env CLAUDE_CODE_SESSION_ID=sid-a "$AGENT_ASK" post --project demo --blocker kblack0610/demo:drive --context "$ctx" 'plug in the drive?'
  assert_failure 2
  id="$(basename "$(the_ask)" .md)"
  echo 1 > "$BATS_TEST_TMPDIR/hold.rc"; : > "$BATS_TEST_TMPDIR/hold.calls"
  run --separate-stderr "$AGENT_ASK" cancel "$id" dup
  assert_success
  [[ "$stderr" == *"hold human-$id stays: the sessions stopped on blocker kblack0610/demo:drive wait on it"* ]]
  refute grep -q '^release ' "$BATS_TEST_TMPDIR/hold.calls"
  # NEGATIVE CONTROL: a later ask that joined the hold keeps it past the first ask's cancel; the joiner's cancel releases it
  rm -rf "$HOME/.agent/asks/demo"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  local first joiner; first="$(basename "$(the_ask)" .md)"
  printf '%s\n' "human-${first}${held}plug in the drive? (agent-ask ${first}, a row on the demo sheet); release when done" > "$BATS_TEST_TMPDIR/hold.list"
  run "$AGENT_ASK" post --project demo --context "$ctx" 'plug in the drive?'
  assert_failure 2
  joiner="$(basename "$(the_ask | grep -v "/$first.md")" .md)"
  grep -qx "routed_hold: human-$first" "$HOME/.agent/asks/demo/$joiner.md"
  echo 1 > "$BATS_TEST_TMPDIR/hold.rc"; : > "$BATS_TEST_TMPDIR/hold.calls"
  run --separate-stderr "$AGENT_ASK" cancel "$first" dup
  assert_success
  [[ "$stderr" == *"hold human-$first stays: ask(s) $joiner joined it"* ]]
  refute grep -q '^release ' "$BATS_TEST_TMPDIR/hold.calls"
  run "$AGENT_ASK" cancel "$joiner" dup
  assert_success
  grep -qx "release human-$first" "$BATS_TEST_TMPDIR/hold.calls" || fail "$(cat "$BATS_TEST_TMPDIR/hold.calls")"
  rm -f "$BATS_TEST_TMPDIR/hold.list"
  # NEGATIVE CONTROL: a pending ask's cancel touches no hold
  rm -rf "$HOME/.agent/asks/demo"
  id="$(SETTINGS_OVERRIDES="$(judge_off)" "$AGENT_ASK" post --project demo 'plug in the drive?')"
  : > "$BATS_TEST_TMPDIR/hold.calls"
  run "$AGENT_ASK" cancel "$id" moot
  assert_success
  assert [ ! -s "$BATS_TEST_TMPDIR/hold.calls" ]
}

@test "post: a blocker action routes once; a later post on that blocker joins the routed ask while its hold stands, and files anew once it is released (ar-8190)" {
  sandbox_runner_on ask-judge
  hold_stub
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the backup drive is in the drawer\ncapability: physical'
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-a "$AGENT_ASK" post --project demo --blocker kblack0610/demo:drive --context "$ctx" 'plug in the drive?'
  assert_failure 2
  local f id; f="$(the_ask)"; id="$(basename "$f" .md)"
  grep -q "^set human-$id .*--ask $id " "$BATS_TEST_TMPDIR/hold.calls"
  grep -qx "routed_hold: human-$id" "$f"
  # the hold stands: a second session on the same blocker joins the routed ask, no second row
  echo 1 > "$BATS_TEST_TMPDIR/hold.rc"
  : > "$NOTES_FIXTURE/calls.log"
  run --separate-stderr env CLAUDE_CODE_SESSION_ID=sid-b "$AGENT_ASK" post --project demo --blocker kblack0610/demo:drive --context 'the nightly backup needs it' 'plug in the drive?'
  assert_failure 2
  assert_output ''
  [[ "$stderr" == *"blocker kblack0610/demo:drive is already an action on the human's sheet (ask $id)"*"agent-hold check human-$id"* ]]
  assert_not_called 'ptask demo add'
  assert_equal "$(the_ask | wc -l)" 1
  grep -qx 'claude_session: sid-b' "$f"
  grep -qx 'status: cancelled' "$f"
  # negative control: once the hold is gone, the blocker is new work, routed afresh
  echo 0 > "$BATS_TEST_TMPDIR/hold.rc"
  run env CLAUDE_CODE_SESSION_ID=sid-c "$AGENT_ASK" post --project demo --blocker kblack0610/demo:drive --context "$ctx" 'plug in the drive?'
  assert_failure 2
  assert_equal "$(the_ask | wc -l)" 2
  assert_called 'ptask demo add'
}

@test "assume-due: a routed ask whose hold is gone is answered done, as its release would; one whose hold stands, or a plain routed ask, is left (ar-8190)" {
  sandbox_runner_on ask-judge
  hold_stub
  printf '%s\n' '- [ ] run(demo): plug in the drive <!-- id:sh-9 -->' > "$NOTES_FIXTURE/ptask.added"
  fake_judge "$(SCORE_TYPE=human_physical_action score knowledge)"
  local ctx=$'the backup drive is in the drawer\ncapability: physical'
  run "$AGENT_ASK" post --project demo --context "$ctx" --resume 'run: echo go' 'plug in the drive?'
  assert_failure 2
  local f; f="$(the_ask)"
  run "$AGENT_ASK" post --project other --context "$ctx" 'plug in the drive?'
  assert_failure 2
  local plain; plain="$(the_ask other)"
  # the hold stands: nothing is answered
  echo 1 > "$BATS_TEST_TMPDIR/hold.rc"
  "$AGENT_ASK" assume-due 2>/dev/null
  grep -qx 'status: cancelled' "$f"
  # the hold is gone (the release's own call failed, or the file went by hand): the pass answers it, once
  echo 0 > "$BATS_TEST_TMPDIR/hold.rc"
  run --separate-stderr "$AGENT_ASK" assume-due
  [[ "$stderr" == *"$(basename "$f" .md) answered done"* ]]
  run cat "$f"
  assert_line 'status: answered'
  assert_line 'answered_by: hold'
  "$AGENT_ASK" assume-due 2>/dev/null
  run grep -c '^answered_at: ' "$f"
  assert_output 1
  # negative control: a plain routed ask carried no resume or blocker, so it stays cancelled
  grep -qx 'status: cancelled' "$plain"
}

@test "post --set: a check that reads a who: human key needs a --set naming it; the set is checked and shown on its option" {
  local chk='[ "$(settings get kinds.release.enabled)" = nope ]'
  run --separate-stderr "$AGENT_ASK" post --project demo --options 'on=dispatch release rows|off=leave them' --check "$chk" 'turn release rows on?'
  assert_failure 2
  [[ "$stderr" == *"reads kinds.release.enabled, a who: human setting"*"--set 'kinds.release.enabled=<value>|'"* ]] || fail "$stderr"
  [ -z "$(the_ask)" ] || fail "a refused post filed an ask"
  # a quoted key, or a who: human key read after another key, is caught too
  for c in '[ "$(settings get "kinds.release.enabled")" = nope ]' '[ "$(settings get runner.ask-sweep.ENABLED)$(settings get kinds.release.enabled)" = x ]'; do
    run --separate-stderr "$AGENT_ASK" post --project demo --options 'on=x|off=y' --check "$c" 'turn release rows on?'
    assert_failure 2
    [[ "$stderr" == *"reads kinds.release.enabled, a who: human setting"* ]] || fail "$c: $stderr"
  done
  # a --set for another key does not cover the key the check reads
  run "$AGENT_ASK" post --project demo --options 'on=x|off=y' --set 'pace.BURN_OVER_PCT=100|' --check "$chk" 'turn release rows on?'
  assert_failure 2
  # each --set entry is a known, unlocked key with a value of its type, one entry per option at most
  for s in 'kinds.release.enabled=maybe|' 'kinds.release.enabled|' 'no.such.key=1|' 'kinds.release.enabled=true|x=1|y=2'; do
    run "$AGENT_ASK" post --project demo --options 'on=x|off=y' --set "$s" 'turn release rows on?'
    assert_failure 2
  done
  run "$AGENT_ASK" post --project demo --set 'kinds.release.enabled=true' 'turn release rows on?'
  assert_failure 2
  [ -z "$(the_ask)" ] || fail "a refused post filed an ask"
  run "$AGENT_ASK" post --project demo --options 'on=dispatch release rows|off=leave them' --set 'kinds.release.enabled=true|' --check "$chk" 'turn release rows on?'
  assert_success
  run cat "$(the_ask)"
  assert_line 'set: kinds.release.enabled=true|'
  assert_line 'option_notes: dispatch release rows, sets kinds.release.enabled to true|leave them'
  rm -rf "$HOME/.agent/asks/demo"
  # negative control: a check on a who: any key needs no --set
  run "$AGENT_ASK" post --project demo --options 'on=x|off=y' --check '[ "$(settings get runner.ask-sweep.ENABLED)" = nope ]' 'sweep on?'
  assert_success
  run cat "$(the_ask)"
  refute_line --regexp '^set: '
}
