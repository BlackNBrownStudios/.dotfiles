#!/usr/bin/env bats
# agentctl-inbox-triage, the sweep: typed lines, door and daily allowances, #of/ epics and the --backlog rewrites.
# One of the tests/integ/inbox_triage/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 96 (estimated by test share of the old inbox_triage.bats; tests/shard.sh reads it until main's table lists this file)

load 'common'

# door_filed <door> <n> [merged]: n agent rows the door filed today, as the record keeps them (on a
# project nothing else reads), each closed by a merge when `merged` is given.
door_filed() {
  local i ts; ts="$(date +%FT%T%:z)"; mkdir -p "$HOME/.local/state/notes"
  for ((i = 1; i <= $2; i++)); do
    printf '{"ts":"%s","action":"filed","from":"zz","to":"zz","lane":"agent","text":"fix(zz): row %s","id":"zz-%s","by":"%s"}\n' "$ts" "$i" "$i" "$1"
    [ "${3:-}" != merged ] || printf '{"ts":"%s","action":"merged","from":"zz","to":"","lane":"","text":"fix(zz): row %s","id":"zz-%s","by":"s1"}\n' "$ts" "$i" "$i"
  done >>"$HOME/.local/state/notes/ingest.jsonl"
}

# keyed_row_left <row text>: a row fleet-bench keys by its prefix (lib/board-keys.sh) is never
# listed to the model, so it keeps its words. It sorts first, so the answer for row 1, were it
# listed, would rewrite it: the menu row taking that answer shows it was not (ar-2482).
keyed_row_left() {
  sheet '' "- [ ] $1 <!-- id:sc-1 -->\n- [ ] the menu flickers <!-- id:sc-2 -->\n"
  answer '{"n": 1, "action": "rewrite", "row": "fix(ui): the menu flickers #size/s"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  assert_output --partial 'rewrote 1, moved 0, dropped 0, kept 0'
  grep -qF -- "$1" "$NOTES_FIXTURE/prompt.txt" && fail "the keyed row reached the model"
  run tasks
  assert_output --partial "- [ ] $1 <!-- id:sc-1 -->"
  assert_output --partial 'fix(ui): the menu flickers'
}

@test "a notes with no row types asks no model, keeps the line and says why" {
  sheet '- the gun sound is off since the top-down patch\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound plays late #high #size/s"]}'
  # Replace the link, never write through it: it points at the built binary.
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\n[ "$1" = row ] && exit 2\nexec "%s" "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$TRIAGE"
  assert_output --partial 'notes row types failed'
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "the model was asked with no type list"
  run inbox
  assert_output --partial 'gun sound'
}

@test "end to end: a raw line is filed as one typed row with an id, its words as the detail" {
  sheet '- the gun sound is off since the top-down patch\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound plays off since the top-down patch #high #size/s"]}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 1, left 0, refused 0'
  run inbox
  refute_output --partial 'gun sound'
  run tasks
  assert_output --regexp '- \[ \] fix\(audio\): the gun sound plays off since the top-down patch .*#high.*id:sc-1.*filed:[0-9]{4}-[0-9]{2}-[0-9]{2}'
  assert_output --partial '  was: the gun sound is off since the top-down patch'
  [ "$(grep -c 'fix(audio)' "$SHEET")" = 1 ] || fail "filed more than once: $(cat "$SHEET")"
  grep -qx '1. \[scratch\] the gun sound is off since the top-down patch' "$NOTES_FIXTURE/prompt.txt" || fail "the line never reached the model"
  grep -qF "type is one of $("$NOTES_BIN" row types); a bug is fix." "$NOTES_FIXTURE/prompt.txt" || fail "the row types never reached the model"
  # The --priority pass's rubric, so the row is filed with the priority that pass would give it (ar-1615).
  grep -q "red on main" "$NOTES_FIXTURE/prompt.txt" || fail "the route call lost the priority rubric"
  # An agent-lane row is #requested, so the rubric makes it high; filed without one, the --priority pass re-tags it (ar-1633).
  grep -q 'lane agent is filed #requested, so the person asked for it: it is #high' "$NOTES_FIXTURE/prompt.txt" || fail "the route call lost the agent-lane priority"
  # A row names the file it changes, so the trainee floor can take it (fleet-dispatch trainee-pool).
  grep -q 'Never add or guess one the words do not name' "$NOTES_FIXTURE/prompt.txt" || fail "the route call lost the file rule"
  [ -f "$HOME/.local/state/agentctl/inbox-triage/last-outcome" ] || fail "no proof published"
  grep -q WORKED "$HOME/.local/state/agentctl/inbox-triage/last-outcome"
  [ ! -e "$NOTES_FIXTURE/systemctl.log" ] || fail "the planner started with no #plan row"
}

@test "a failed model call keeps its stderr in the log and its own reason in the outcome" {
  sheet '- the gun sound is off since the top-down patch\n' ''
  printf '#!/usr/bin/env bash\necho "You have hit your weekly limit - resets 7pm"\necho "harness: claude exited 1" >&2\nexit 1\n' >"$SANDBOX/bin/model-stub"
  run "$TRIAGE"
  assert_failure
  assert_output --partial 'harness: claude exited 1'
  assert_output --partial 'model call failed: You have hit your weekly limit - resets 7pm'
  st="$HOME/.local/state/agentctl/inbox-triage"
  grep -qx FAILED "$st/last-outcome"
  grep -q 'outcome=FAILED .*model call failed: You have hit your weekly limit - resets 7pm' "$st/activity.log"
  grep -q '"action":"sweep-stopped".*"why":"model call failed: You have hit your weekly limit - resets 7pm"' "$HOME/.local/state/notes/ingest.jsonl" || fail "$(cat "$HOME/.local/state/notes/ingest.jsonl")"
  inbox | grep -q 'the gun sound is off'
}

@test "a failed board read names notes' own error in the log and the outcome" {
  # 2026-11-10: the board read failed for 15 hours and the log said only "notes board --json
  # failed", because notes' stderr went to /dev/null.
  sheet '- the gun sound is off since the top-down patch\n' ''
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\n[ "$*" = "board --json" ] && { echo "error: sheet other: bad heading" >&2; exit 2; }\nexec "%s" "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  run "$TRIAGE"
  assert_failure
  assert_output --partial 'notes board --json failed (exit 2): error: sheet other: bad heading'
  grep -q 'outcome=FAILED .*notes board --json failed (exit 2): error: sheet other: bad heading' "$HOME/.local/state/agentctl/inbox-triage/activity.log"
  inbox | grep -q 'the gun sound is off'
}

@test "a budget stop ends the sweep BLOCKED with exit 75: one call, no refusal, the lines wait" {
  sheet '- the gun sound is off since the top-down patch\n' ''
  printf '#!/usr/bin/env bash\necho called >> "$NOTES_FIXTURE/model.log"\nexit 75\n' >"$SANDBOX/bin/model-stub"
  INBOX_TRIAGE_PASSES=3 run "$TRIAGE"
  assert_failure 75
  assert_output --partial 'route: stopped at its budget'
  assert_output --partial 'left 1, refused 0'
  refute_output --partial 'model call failed'
  [ "$(wc -l < "$NOTES_FIXTURE/model.log")" = 1 ] || fail "model calls: $(wc -l < "$NOTES_FIXTURE/model.log")"
  st="$HOME/.local/state/agentctl/inbox-triage"
  grep -qx BLOCKED "$st/last-outcome"
  grep -q 'outcome=BLOCKED budget: .*why: stopped at its budget' "$st/activity.log" || fail "$(cat "$st/activity.log")"
  grep -q '"action":"sweep-stopped"' "$HOME/.local/state/notes/ingest.jsonl" || fail "the stopped sweep was not recorded"
  inbox | grep -q 'the gun sound is off'
}

@test "--backlog: a budget stop ends the pass BLOCKED with exit 75 after one call, and any other exit stays FAILED" {
  sheet '' '- [ ] fix(ui): the menu <!-- id:sc-1 -->\n'
  printf '%s\n' '- [ ] fix(ui): the other menu <!-- id:ot-1 -->' >>"$PROJ/other/README.md"
  printf '#!/usr/bin/env bash\necho called >> "$NOTES_FIXTURE/model.log"\nexit 75\n' >"$SANDBOX/bin/model-stub"
  run "$TRIAGE" --backlog
  assert_failure 75
  [ "$(wc -l < "$NOTES_FIXTURE/model.log")" = 1 ] || fail "model calls: $(wc -l < "$NOTES_FIXTURE/model.log")"
  st="$HOME/.local/state/agentctl/inbox-backlog"
  grep -qx BLOCKED "$st/last-outcome"
  grep -q 'outcome=BLOCKED budget: backlog: ' "$st/activity.log" || fail "$(cat "$st/activity.log")"
  # negative control: an exit that is not the budget's is still a failed pass
  printf '#!/usr/bin/env bash\nexit 1\n' >"$SANDBOX/bin/model-stub"
  run "$TRIAGE" --backlog
  assert_failure 1
  grep -qx FAILED "$st/last-outcome"
}

@test "--backlog: its calls go to the inbox-backlog agent, never the intake sweep's, so a cleanup cannot spend intake's budget" {
  sheet '' '- [ ] fix(ui): the menu <!-- id:sc-1 -->\n'
  printf '#!/usr/bin/env bash\necho intake >> "$NOTES_FIXTURE/model.log"\nexit 1\n' >"$SANDBOX/bin/intake-stub"
  chmod +x "$SANDBOX/bin/intake-stub"
  printf '%s\n' INBOX-TRIAGE-START '{"n": 1, "action": "keep"}' INBOX-TRIAGE-END >"$NOTES_FIXTURE/model.out"
  INBOX_TRIAGE_CMD=intake-stub run "$TRIAGE" --backlog
  assert_success
  assert_equal "$(cat "$NOTES_FIXTURE/model.log")" called
  grep -qx NOOP "$HOME/.local/state/agentctl/inbox-backlog/last-outcome"
  [ ! -e "$HOME/.local/state/agentctl/inbox-triage/last-outcome" ] || fail "the backlog pass reported as the intake sweep"
  # negative control: a runner that names itself keeps its own name
  AGENTCTL_NAME=inbox-triage run "$TRIAGE" --backlog
  assert_success
  grep -qx NOOP "$HOME/.local/state/agentctl/inbox-triage/last-outcome"
}

@test "a reply with no answer block names that reason in the outcome" {
  sheet '- the gun sound is off since the top-down patch\n' ''
  echo 'I could not decide.' >"$NOTES_FIXTURE/model.out"
  run "$TRIAGE"
  assert_failure
  st="$HOME/.local/state/agentctl/inbox-triage"
  grep -qx FAILED "$st/last-outcome"
  grep -q 'outcome=FAILED .*why: route: the model returned no answer block$' "$st/activity.log" \
    || fail "$(cat "$st/activity.log")"
}

@test "a call stopped at its per-call cap halves the batch and the next pass asks again at that size" {
  sheet '- one\n- two\n- three\n- four\n- five\n' ''
  answer '{"n": 1, "action": "skip", "why": "a note"}' '{"n": 2, "action": "skip", "why": "a note"}'
  # Capped (calls.sh's CALLS_RC_CAPPED) on any call of more than two lines.
  printf '%s\n' '#!/usr/bin/env bash' 'echo called >> "$NOTES_FIXTURE/model.log"' 'cat > "$NOTES_FIXTURE/prompt.txt"' \
    'if [ "$(grep -cE "^[0-9]+\. \[" "$NOTES_FIXTURE/prompt.txt")" -gt 2 ]; then exit 76; fi' \
    'cat "$NOTES_FIXTURE/model.out"' >"$SANDBOX/bin/model-stub"
  INBOX_TRIAGE_MAX=8 INBOX_TRIAGE_PASSES=2 run "$TRIAGE"
  assert_success
  assert_output --partial 'route: the call stopped at its per-call cap with 5 items; the next carries 2'
  [ "$(wc -l < "$NOTES_FIXTURE/model.log")" = 2 ] || fail "model calls: $(wc -l < "$NOTES_FIXTURE/model.log")"
  [ "$(grep -cE '^[0-9]+\. \[' "$NOTES_FIXTURE/prompt.txt")" = 2 ] || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  # The clean full call of two grew it a quarter, rounded up.
  assert_output --partial 'batch 3'
}

@test "a failed call that is not a cap leaves the batch at its max (negative control)" {
  sheet '- one\n- two\n- three\n' ''
  printf '#!/usr/bin/env bash\necho called >> "$NOTES_FIXTURE/model.log"\nexit 1\n' >"$SANDBOX/bin/model-stub"
  INBOX_TRIAGE_MAX=8 run "$TRIAGE"
  assert_failure
  assert_output --partial 'batch 8'
  [ ! -e "$HOME/.local/state/agentctl/inbox-triage/batch" ] || fail "a plain failure resized the batch"
}

@test "end to end: a typed line is filed word for word, a typed row is left alone, and no model runs" {
  sheet '- [ ] chore(build): drop the old cache #low\n' '- [ ] fix(ui): the menu flickers #high <!-- id:sc-4 -->\n'
  run "$TRIAGE"
  assert_success
  [ ! -f "$NOTES_FIXTURE/model.log" ] || fail "the model ran for a typed line"
  run tasks
  assert_output --partial '- [ ] fix(ui): the menu flickers #high <!-- id:sc-4 -->'
  assert_output --regexp 'chore\(build\): drop the old cache .*#low.*id:sc-5'
  refute_output --partial 'was:'
  run inbox
  refute_output --partial 'old cache'
}

@test "a pasted list splits into one line per ask, each routes alone, and the heading rides on each with no model" {
  outbox '- [ ] the game asks #p:scratch\n    - [ ] chore(build): one #low\n    - [ ] chore(build): two #low #p:other\n'
  run "$TRIAGE"
  assert_success
  [ ! -f "$NOTES_FIXTURE/model.log" ] || fail "the model ran for typed lines"
  run tasks
  assert_output --partial 'chore(build): one'
  assert_output --partial 'under: the game asks'
  refute_output --partial 'two'
  run grep -c 'chore(build): two' "$PROJ/other/README.md"
  assert_output 1
  run grep -c '"action":"split"' "$HOME/.local/state/notes/ingest.jsonl"
  assert_output 1
}

@test "a block indented as a whole in an inbox the board counts as empty is read, and a dry run writes nothing" {
  sheet '    - [ ] chore(build): one #low\n    - [ ] chore(build): two #low\n' ''
  before="$(cat "$SHEET")"
  run "$TRIAGE" --dry-run
  assert_success
  assert_equal "$(cat "$SHEET")" "$before"
  run "$TRIAGE"
  assert_success
  run tasks
  assert_output --partial 'chore(build): one'
  assert_output --partial 'chore(build): two'
}

@test "a list on a profile with automation = false is left exactly as written" {
  printf '[profile.gig]\nroot = "~/.notes/gig"\nautomation = false\n' >>"$HOME/.config/notes/config.toml"
  G="$HOME/.notes/gig/projects/current/hands-off"
  mkdir -p "$G"
  : >"$G/summary.md"
  printf '# hands-off\n\nVersion: v0.1.0\n\n## Inbox\n- [ ] heading\n  - [ ] one\n  - [ ] two\n\n## Tasks\n' >"$G/README.md"
  before="$(cat "$G/README.md")"
  run notes board --json
  assert_output --partial 'hands-off'
  run "$TRIAGE"
  assert_success
  assert_equal "$(cat "$G/README.md")" "$before"
}

@test "a list under a typed line stays one item" {
  sheet '- [ ] chore(build): one job #low\n  - [ ] step one\n  - [ ] step two\n' ''
  run "$TRIAGE"
  assert_success
  [ ! -f "$NOTES_FIXTURE/model.log" ] || fail "the model ran for a typed line"
  [ "$(tasks | grep -c '^- \[ \] chore')" = 1 ] || fail "$(tasks)"
  # the steps are the row's brief: stored escaped, so none is a row of its own
  run tasks
  assert_output --partial '  - \[ ] step two'
  run notes board --json
  [ "$(jq '[.rows[] | select(.text | test("step (one|two)"))] | length' <<<"$output")" = 0 ] || fail "a step is a board row: $output"
}

@test "the lane rule names the projects dispatch covers (fleet-dispatch covered), and only when it covers some" {
  sheet '- the gun sound is off\n' ''
  answer '{"n": 1, "action": "skip", "why": "test"}'
  # A stub, so neither half reads the host's own fleet-dispatch: first it covers nothing.
  printf '#!/usr/bin/env bash\n' >"$SANDBOX/bin/fleet-dispatch"
  chmod +x "$SANDBOX/bin/fleet-dispatch"
  run "$TRIAGE"
  refute_output --partial 'failed'
  run grep -c 'agents do the work unattended' "$NOTES_FIXTURE/prompt.txt"
  assert_output 0
  printf '#!/usr/bin/env bash\n[ "$1" = covered ] && printf "scratch\\nother\\n"\n' >"$SANDBOX/bin/fleet-dispatch"
  rm -f "$HOME/.local/state/notes/ingest.jsonl"
  run "$TRIAGE"
  run grep -o 'lane is agent unless a step needs a person.*: scratch, other\.' "$NOTES_FIXTURE/prompt.txt"
  assert_success
}

# ar-4018: Needs you holds only what the human can do, and minting a credential for a service we run is an agent's job (Auth-State Safety, fleet-asks).
@test "the credential rule sends a mint for a service we run to the agent lane, and keeps an outside account with the person" {
  sheet '- mint the grafana api key into sops\n' ''
  answer '{"n": 1, "action": "skip", "why": "test"}'
  run "$TRIAGE"
  refute_output --partial 'failed'
  run grep -c 'A line that asks for a credential, token or key for a service we run' "$NOTES_FIXTURE/prompt.txt"
  assert_output 1
  run grep -o 'only an outside account (GitHub, a store, a broker, a SaaS) or the persons own login stays lane human' "$NOTES_FIXTURE/prompt.txt"
  assert_success
}

@test "a skipped line, an untyped row and a row the grammar flags all stay in the inbox" {
  sheet '- maybe the boss is too easy?\n- the save button\n- the jump is floaty\n' ''
  answer '{"n": 1, "action": "skip"}' '{"n": 2, "action": "file", "rows": ["make the save button work"]}' \
    '{"n": 3, "action": "file", "rows": ["fix(move): the jump is floaty #medium"]}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 0, left 1, refused 2'
  run inbox
  assert_output --partial '- maybe the boss is too easy?'
  assert_output --partial '- the save button'
  assert_output --partial '- the jump is floaty'
  run tasks
  refute_output --partial 'save button'
  refute_output --partial 'floaty'
  # recorded as left and refused, so the next sweep sends nothing until the words change
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 0, left 0, refused 0'
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "the model was asked again"
  run jq -r '.action + " " + .text' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'left maybe the boss is too easy?'
  assert_line 'refused the save button'
  assert_line 'refused the jump is floaty'
}

# A daily quota holds a line and never demotes it (ar-6777): 11-28/29 sent 137 such lines to
# improvements.md and left 114 more in the inbox, never asked again.
@test "door allowance: a session's row past the door's allowance is held in its inbox, no board row and no improvement, and the reason is logged (ar-6540, ar-6777)" {
  door_filed inbox-triage 6
  sheet '- [ ] chore(ui): a nicer empty state #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "file", "rows": ["chore(ui): a nicer empty state #size/s #normal"], "lane": "agent"}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage "$TRIAGE"
  assert_success
  assert_output --partial 'held, inbox-triage allowance 6 a day (0 shipped in 7 days x 150%, floor 6), 6 taken today'
  assert_output --partial 'improvements 0, held 1'
  [ ! -e "$PROJ/scratch/improvements.md" ] || ! grep -q 'empty state' "$PROJ/scratch/improvements.md" || fail "a quota demoted the line"
  inbox | grep -q 'a nicer empty state' || fail "the held line left the inbox: $(cat "$SHEET")"
  run jq -r 'select(.action == "left") | .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line --regexp '^held: door inbox-triage: inbox-triage allowance 6 a day'
  [ "$(jq -r 'select(.action == "filed" and (.text | test("empty state"))) | .id' "$HOME/.local/state/notes/ingest.jsonl" | wc -l)" = 0 ] || fail "a row was filed past the allowance"
  [ ! -e "$PROJ/scratch/agent/README.md" ] || ! grep -q 'empty state' "$PROJ/scratch/agent/README.md" || fail "the row reached the board"
}

@test "door allowance: the person's words, an urgent red and a door under its allowance are filed (negative control)" {
  door_filed inbox-triage 6
  sheet '- the gun sound is off\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound plays late #high #size/s"], "lane": "agent"}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage "$TRIAGE"
  assert_success
  assert_output --partial 'filed 1'
  refute_output --partial 'held, inbox-triage'
  sheet '- [ ] fix(ci): main is red since the merge #agent #from/ab12cd34 #why/outage\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(ci): main is red since the merge #size/s #urgent #why/outage"], "lane": "agent"}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage "$TRIAGE"
  refute_output --partial 'held, inbox-triage'
}

@test "door allowance: a session's dup of an open row joins it with the day spent: a dup files no row, so none is held (negative control)" {
  door_filed inbox-triage 6
  mkdir -p "$PROJ/scratch/agent"
  printf '# scratch agent board\n\n## Inbox\n\n## Tasks\n- [ ] fix(ui): the menu flickers #agent <!-- id:sc-1 -->\n' >"$PROJ/scratch/agent/README.md"
  sheet '- [ ] fix(ui): the menu flickers on open #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "dup", "id": "sc-1"}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage "$TRIAGE"
  refute_output --partial 'held, inbox-triage'
  run cat "$PROJ/scratch/agent/README.md"
  assert_output --partial 'the menu flickers on open'
}

@test "door allowance: the allowance follows the door's ship rate: the same day's rows, shipped, leave room (ar-6540)" {
  door_filed inbox-triage 8 merged
  sheet '- [ ] chore(ui): a nicer empty state #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "file", "rows": ["chore(ui): a nicer empty state #size/s #normal"], "lane": "agent"}'
  DOOR_HEADROOM_PCT=1400 run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage "$TRIAGE"
  assert_success
  refute_output --partial 'held, inbox-triage'
  assert_output --partial 'filed 1'
  # Unshipped, those 8 rows spent the floor of 6: the same line is held.
  : >"$HOME/.local/state/notes/ingest.jsonl"
  door_filed inbox-triage 8
  sheet '- [ ] chore(ui): a nicer empty state #agent #from/ab12cd34\n' ''
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage "$TRIAGE"
  assert_output --partial 'held, inbox-triage allowance 6 a day'
}

@test "daily cap: a line past its board's cap is held in its inbox, a repeat of it with it, asked again only once the board has room (ar-6777)" {
  sed -i '1i intake_daily_cap = 0' "$HOME/.config/notes/config.toml"
  sheet '- [ ] chore(ui): a nicer empty state #agent #from/ab12cd34\n- [ ] chore(ui): an empty state that reads nicer #agent #from/ef56ab78\n' ''
  answer '{"n": 1, "action": "file", "rows": ["chore(ui): a nicer empty state #size/s #normal"], "lane": "agent"}' \
    '{"n": 2, "action": "dup", "line": 1}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage "$TRIAGE"
  assert_success
  assert_output --partial 'scratch: held, its board has room for 0 new agent rows today (intake_daily_cap)'
  assert_output --partial 'left 2, refused 0'
  assert_output --partial 'improvements 0, held 2'
  [ ! -e "$PROJ/scratch/improvements.md" ] || ! grep -q 'empty state' "$PROJ/scratch/improvements.md" || fail "the cap demoted the line"
  [ "$(inbox | grep -c 'empty state')" = 2 ] || fail "a held line left the inbox: $(cat "$SHEET")"
  run jq -r 'select(.action == "left") | .why' "$HOME/.local/state/notes/ingest.jsonl"
  [ "$(grep -c '^held: cap scratch: ' <<<"$output")" = 2 ] || fail "both lines should be held on the cap: $output"
  # No room yet: neither line goes to the model again, though this script did not change.
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage "$TRIAGE"
  assert_success
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "a held line was asked with no room"
  # Room opens: both are asked again, the line is filed and its repeat joins it.
  sed -i 's/^intake_daily_cap = 0$/intake_daily_cap = 10/' "$HOME/.config/notes/config.toml"
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage "$TRIAGE"
  assert_success
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 2 ] || fail "the held lines were not asked again once the board had room"
  assert_output --partial 'held 0'
  run inbox
  refute_output --partial 'empty state'
  grep -q 'chore(ui): a nicer empty state' "$PROJ/scratch/agent/README.md" || fail "the line was not filed once room opened"
}

@test "daily cap: a line split into more rows than the board's room is held, and not asked again while the room is short of them (ar-6777)" {
  sed -i '1i intake_daily_cap = 1' "$HOME/.config/notes/config.toml"
  sheet '- [ ] chore(ui): a nicer empty state and lobby list #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "file", "rows": ["chore(ui): a nicer empty state #size/s #normal", "chore(ui): a nicer lobby list #size/s #normal"], "lane": "agent"}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage "$TRIAGE"
  assert_success
  assert_output --partial 'scratch: held, its board has room for 1 new agent rows today (intake_daily_cap)'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage "$TRIAGE"
  assert_success
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "a line held for 2 rows was asked again with room for 1"
}

@test "a filed want is stamped #requested by the writer on the agent board, and its channel is recorded" {
  sheet '- the gun sound is off\n- the menu is slow\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound plays late #high #size/s"], "lane": "agent", "why": "names the gun"}' \
    '{"n": 2, "action": "file", "rows": ["fix(ui): the menu is slow #high #size/s"]}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENT_CALLER_FAKE='{"kind":"machine"}' AGENTCTL_NAME=inbox-triage "$TRIAGE"
  assert_success
  # Each filing names its writer and how it was decided; a sweep that handled lines says so.
  run jq -r 'select(.action == "filed" or .action == "sweep") | [.action, .by, .why] | join(" | ")' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'filed | inbox-triage | model: names the gun'
  assert_line 'filed | inbox-triage | model: no why'
  assert_line --regexp '^sweep \| inbox-triage \| moved 0 from the outbox, filed 2, left 0, refused 0'
  grep -q 'why: a few words on a file or a dup too' "$NOTES_FIXTURE/prompt.txt" || fail "the prompt asks for no why on a filing"
  grep -qE 'fix\(audio\): the gun sound plays late .*#requested' "$PROJ/scratch/agent/README.md" || fail "$(cat "$PROJ/scratch/agent/README.md")"
  run tasks
  refute_output --partial '#requested'
  [ "$(grep -c '"want":"human"' "$HOME/.local/state/notes/ingest.jsonl")" = 2 ] || fail "$(cat "$HOME/.local/state/notes/ingest.jsonl")"
}

@test "a duplicate joins its open row, and a line about another project moves there" {
  sheet '- menu still flickers on resize\n- other needs a logo\n' '- [ ] fix(ui): the menu flickers <!-- id:sc-4 -->\n'
  answer '{"n": 1, "action": "dup", "id": "sc-4"}' \
    '{"n": 2, "action": "file", "rows": ["feat(brand): a logo #size/s"], "project": "other"}'
  run "$TRIAGE"
  assert_success
  grep -qF -- '- [ ] fix(ui): the menu flickers <!-- id:sc-4 -->' "$SHEET"
  grep -qx '  was: menu still flickers on resize' "$SHEET" || fail "$(cat "$SHEET")"
  grep -qE 'feat\(brand\): a logo .*id:ot-1' "$PROJ/other/README.md" || fail "$(cat "$PROJ/other/README.md")"
  run inbox
  refute_output --partial 'flickers'
  refute_output --partial 'logo'
}

@test "a duplicate of another project's row joins it on that project's board" {
  sheet '- the logo is blurry on retina\n' ''
  printf '%s\n' '# other' '' 'Version: v0.1.0' '' '## Inbox' '' '## Tasks' '- [ ] fix(brand): the logo blurs on hi-dpi screens <!-- id:ot-3 -->' >"$PROJ/other/README.md"
  answer '{"n": 1, "action": "dup", "id": "ot-3"}'
  run "$TRIAGE"
  assert_success
  grep -qx '  was: the logo is blurry on retina' "$PROJ/other/README.md" || fail "$(cat "$PROJ/other/README.md")"
  run inbox
  refute_output --partial 'blurry'
}

@test "a duplicate of an agent-board row joins it there" {
  sheet '- which lane should a game take\n' ''
  mkdir -p "$PROJ/scratch/agent"
  printf '# scratch agent\n\n## Tasks\n- [ ] decide(lanes): which lane a game takes <!-- id:sc-7 -->\n' >"$PROJ/scratch/agent/README.md"
  answer '{"n": 1, "action": "dup", "id": "sc-7"}'
  run "$TRIAGE"
  assert_success
  grep -qx '  was: which lane should a game take' "$PROJ/scratch/agent/README.md" || fail "$(cat "$PROJ/scratch/agent/README.md")"
  run inbox
  refute_output --partial 'which lane'
}

@test "--dry-run writes nothing" {
  sheet '- the gun sound is off\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): gun sound"]}'
  before="$(cat "$SHEET")"
  run "$TRIAGE" --dry-run
  assert_success
  assert_output --partial 'would file [scratch]'
  assert_equal "$(cat "$SHEET")" "$before"
}

@test "--backlog: open rows are rewritten, moved, dropped or joined as the model says, each through ptask" {
  sheet '' '- [ ] the menu flickers on resize #requested #high <!-- id:sc-4 -->\n- [ ] menu flicker again <!-- id:sc-5 -->\n- [ ] other needs a logo <!-- id:sc-6 -->\n- [ ] scratch <!-- id:sc-7 -->\n- [/] the save is slow <!-- id:sc-8 -->\n'
  # rows reach the model sorted by text: sc-5, sc-6, sc-7, sc-4, sc-8; a row in progress is never dropped
  answer '{"n": 1, "action": "dup", "id": "sc-4"}' '{"n": 2, "action": "rewrite", "row": "feat(brand): a logo #size/s", "project": "other"}' \
    '{"n": 3, "action": "drop", "why": "a header, not a task"}' \
    '{"n": 4, "action": "rewrite", "row": "fix(ui): the menu flickers on resize #size/s"}' \
    '{"n": 5, "action": "drop", "why": "in progress anyway"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  assert_output --partial 'backlog: rewrote 2, moved 1, dropped 2, kept 1, refused 0'
  grep -qx '2. \[sc-6\] other needs a logo' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  run tasks
  assert_output --regexp '- \[ \] fix\(ui\): the menu flickers on resize #size/s #requested .*#high.*id:sc-4'
  assert_output --partial '  was: the menu flickers on resize #requested'
  # a dropped row is no finished work, so it leaves Done at once for the version note
  refute_output --partial 'menu flicker again'
  run cat "$PROJ/scratch/agent/versions/v0.1.0.md"
  assert_output --regexp '- \[x\] menu flicker again .*dup:sc-4'
  assert_output --regexp '- \[x\] scratch .*dropped: triage: a header, not a task'
  run tasks
  assert_output --partial '- [/] the save is slow <!-- id:sc-8 -->'
  refute_output --partial 'logo'
  # rewritten, then moved by its id, its old words with it
  grep -q 'feat(brand): a logo #size/s.*id:sc-6' "$PROJ/other/README.md" || fail "$(cat "$PROJ/other/README.md")"
  grep -qx '  was: other needs a logo' "$PROJ/other/README.md" || fail "$(cat "$PROJ/other/README.md")"
}

@test "a filed row keeps an #of/ naming an open epic of its project and only loses a bad one" {
  sheet '- the gun sound is off\n- the menu flickers\n' '- [ ] epic(audio): the sound pass #size/l <!-- id:sc-9 -->\n'
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound is off #high #size/s #of/sc-9"]}' \
    '{"n": 2, "action": "file", "rows": ["fix(ui): the menu flickers #low #size/s #of/sc-404"]}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 2, left 0, refused 0'
  run tasks
  assert_output --regexp 'fix\(audio\): the gun sound is off .*#of/sc-9'
  assert_output --partial 'fix(ui): the menu flickers'
  refute_output --partial 'sc-404'
  grep -q 'sc-9	scratch	epic(audio): the sound pass' "$NOTES_FIXTURE/prompt.txt" || fail "the epics never reached the model"
}

@test "a session's split keeps the line's own #of/ naming an open row, over the model's epic or none" {
  # ar-5404: a session splitting an L row filed its children #of/<L row>; the model, told to pick
  # only epics, dropped it, so every child landed under its standing epic and the L row stayed unsplit.
  sheet '- [ ] feat(ui): the stage cells on /book #of/sc-3 #pts/3 #size/m #normal #agent #from/ar-5404\n- [ ] feat(ui): the Kelly cell on /book #of/sc-3 #size/s #normal #agent #from/ar-5404\n' \
    '- [ ] epic(ui): the book page #size/xl <!-- id:sc-9 -->\n- [ ] feat(ui): odds per stage on /book #pts/8 #size/l #of/sc-9 #normal <!-- id:sc-3 -->\n'
  answer '{"n": 1, "action": "file", "rows": ["feat(ui): show the stage cells on /book #size/m #normal"], "lane": "agent"}' \
    '{"n": 2, "action": "file", "rows": ["feat(ui): show the Kelly cell on /book #size/s #normal #of/sc-9"], "lane": "agent"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 2, left 0, refused 0'
  run cat "$SHEET" "$PROJ/scratch/agent/README.md"
  assert_output --regexp 'feat\(ui\): show the stage cells on /book .*#of/sc-3'
  assert_output --regexp 'feat\(ui\): show the Kelly cell on /book .*#of/sc-3'
  refute_line --regexp 'show the Kelly cell on /book .*#of/sc-9'
}

@test "a split line the model calls a dup of its own #of/ parent files under that parent" {
  # ar-5549: ar-5404's split children were joined to their own parent rows as dups, so they vanished.
  sheet '- [ ] feat(ui): the stage cells on /book #of/sc-3 #size/m #normal #agent #from/ar-5404\n' \
    '- [ ] feat(ui): odds per stage on /book #pts/8 #size/l #normal <!-- id:sc-3 -->\n'
  answer '{"n": 1, "action": "dup", "id": "sc-3", "why": "same as the odds row"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'names sc-3 as its own parent'
  assert_output --partial 'filed 1, left 0, refused 0'
  run cat "$SHEET" "$PROJ/scratch/agent/README.md"
  assert_line --regexp '^- \[ \] feat\(ui\): the stage cells on /book .*#of/sc-3'
  assert_output --regexp 'odds per stage on /book .*id:sc-3'
}

@test "negative control: a dup of a closed #of/ parent stays the model's dup" {
  sheet '- [ ] feat(ui): the stage cells on /book #of/sc-3 #size/m #normal #agent #from/ar-5404\n' \
    '- [x] feat(ui): odds per stage on /book #pts/8 #size/l #normal <!-- id:sc-3 done:2026-11-20 -->\n'
  answer '{"n": 1, "action": "dup", "id": "sc-3"}'
  run "$TRIAGE"
  refute_output --partial 'names sc-3 as its own parent'
  # The line stays in the inbox (a closed row takes no dup); it is never filed as a row of its own.
  run cat "$SHEET" "$PROJ/scratch/agent/README.md"
  refute_line --regexp '^- \[ \] feat\(ui\): the stage cells on /book .*id:'
}

@test "a split line's own #of/ files no new epic and never turns an empty row into a bare tag" {
  sheet '- [ ] feat(ui): the stage cells on /book #of/sc-3 #size/m #normal #agent #from/ar-5404\n- [ ] feat(ui): the odds legend on /book #of/sc-3 #size/s #normal #agent #from/ar-5404\n' \
    '- [ ] feat(ui): odds per stage on /book #pts/8 #size/l #normal <!-- id:sc-3 -->\n'
  answer '{"n": 1, "action": "file", "rows": ["feat(ui): show the stage cells on /book #size/m #normal"], "lane": "agent", "epic": "epic(ui): a book page people can read"}' \
    '{"n": 2, "action": "file", "rows": [""], "lane": "agent"}'
  run "$TRIAGE"
  assert_success
  run cat "$SHEET" "$PROJ/scratch/agent/README.md"
  assert_output --regexp 'feat\(ui\): show the stage cells on /book .*#of/sc-3'
  refute_output --partial 'a book page people can read'
  refute_line --regexp '^- \[ \] +#of/sc-3'
  run inbox
  assert_output --partial 'the odds legend on /book'
}

@test "negative control: a line's #of/ naming a closed or unknown row leaves the model's epic pick" {
  sheet '- [ ] fix(audio): the gun sound is off #of/sc-4 #agent #from/ab12cd34\n- [ ] fix(ui): the menu flickers #of/sc-404 #agent #from/ab12cd34\n' \
    '- [ ] epic(audio): the sound pass #size/l <!-- id:sc-9 -->\n- [x] fix(audio): an old sound bug <!-- id:sc-4 done:2026-11-01 -->\n'
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound is off #high #size/s #of/sc-9"]}' \
    '{"n": 2, "action": "file", "rows": ["fix(ui): the menu flickers #low #size/s"]}'
  run "$TRIAGE"
  assert_success
  run cat "$SHEET" "$PROJ/scratch/agent/README.md"
  assert_output --regexp 'fix\(audio\): the gun sound is off .*#of/sc-9'
  refute_line --regexp '^- \[ \] fix\(audio\): the gun sound is off .*#of/sc-4'
  refute_line --regexp '^- \[ \] fix\(ui\): the menu flickers .*#of/sc-404'
}

@test "--backlog: a rewrite keeps an #of/ naming an open epic and only loses a bad one" {
  sheet '' '- [ ] epic(audio): the sound pass #size/l <!-- id:sc-9 -->\n- [ ] gun sound is off #low <!-- id:sc-1 -->\n- [ ] menu flickers #low <!-- id:sc-2 -->\n'
  answer '{"n": 1, "action": "keep"}' \
    '{"n": 2, "action": "rewrite", "row": "fix(audio): the gun sound is off #size/s #of/sc-9"}' \
    '{"n": 3, "action": "rewrite", "row": "fix(ui): the menu flickers #size/s #of/sc-404"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  run tasks
  assert_output --regexp 'fix\(audio\): the gun sound is off .*#of/sc-9'
  assert_output --partial 'fix(ui): the menu flickers'
  refute_output --partial 'sc-404'
  grep -q 'sc-9	scratch	epic(audio): the sound pass' "$NOTES_FIXTURE/prompt.txt" || fail "the epics never reached the model"
}

@test "--backlog: a rewrite moves a row off its standing epic onto the feature epic it names, through tag" {
  # edit keeps a row's parent and refuses an #of/ naming another (#3267), so the parent goes on with tag
  sheet '' '- [ ] epic(audio): audio to standard <!-- id:sc-5 -->\n- [ ] epic(audio): the sound pass #size/l <!-- id:sc-9 -->\n- [ ] gun sound is off #low #of/sc-5 <!-- id:sc-1 -->\n'
  answer '{"n": 1, "action": "keep"}' '{"n": 2, "action": "keep"}' \
    '{"n": 3, "action": "rewrite", "row": "fix(audio): the gun sound is off #size/s #of/sc-9"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  refute_output --partial 'refused:'
  run tasks
  assert_output --regexp 'fix\(audio\): the gun sound is off .*#of/sc-9 .*id:sc-1'
  refute_line --regexp 'gun sound is off .*#of/sc-5'
}

@test "--backlog: negative control: a rewrite of a row under a feature epic keeps its parent" {
  sheet '' '- [ ] epic(audio): the sound pass #size/l <!-- id:sc-9 -->\n- [ ] epic(audio): the gun pass #size/l <!-- id:sc-8 -->\n- [ ] gun sound is off #low #of/sc-8 <!-- id:sc-1 -->\n'
  answer '{"n": 1, "action": "keep"}' '{"n": 2, "action": "keep"}' \
    '{"n": 3, "action": "rewrite", "row": "fix(audio): the gun sound is off #size/s #of/sc-9"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  refute_output --partial 'refused:'
  run tasks
  assert_output --regexp 'fix\(audio\): the gun sound is off .*#of/sc-8 .*id:sc-1'
  refute_output --partial '#of/sc-9'
}

@test "--backlog: a check(watch) row fleet-bench keys is left as it is" {
  keyed_row_left 'check(watch): disk-free tripped since 2026-11-01, expected: disk-free is healthy.'
}

@test "--backlog: a check(alert) row fleet-bench keys is left as it is" {
  keyed_row_left 'check(alert): NodeDown hp-victus firing, alertmanager-fleet tripped since 2026-11-01, expected: -'
}

@test "--backlog: a check(red) row fleet-bench keys is left as it is" {
  keyed_row_left 'check(red): watch voice-puck is red'
}

@test "--backlog: a check(lesson) guard row fleet-bench keys is left as it is" {
  keyed_row_left 'check(lesson): guard 0a1b2c3d: lesson "x" (a.md, last 2026-11-01) was found again in 4 dream sweeps'
}

@test "--backlog: a fix(hold) row fleet-bench keys is left as it is" {
  keyed_row_left 'fix(hold): ci-lint went red after cleanup merge ar-1 (pr 12): -'
}

@test "--backlog: a fix(logs) row fleet-bench keys is left as it is" {
  keyed_row_left 'fix(logs): dream error 0a1b2c3d: Traceback in the sweep'
}

@test "--backlog: a fix(unit) row fleet-bench keys is left as it is" {
  keyed_row_left 'fix(unit): foo.service failed: exit-code'
}

@test "--backlog: a fix(runner) row fleet-bench keys is left as it is" {
  keyed_row_left 'fix(runner): dream is FAILED: no detail'
}

@test "--backlog: an answer cached for a keyed row before it was left alone is neither reported nor applied" {
  local raw='- [ ] fix(unit): foo.service failed: exit-code <!-- id:sc-1 -->' cache
  sheet '' "$raw\n"
  cache="${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}/inbox-triage/backlog-scratch.jsonl"
  mkdir -p "$(dirname "$cache")"
  jq -cn --arg r "$raw" '{lane: "human", raw: $r, action: "rewrite", id: "", project: "", row: "fix(systemd): foo fails #size/s", why: "", epic: "", priority: ""}' >"$cache"
  run "$TRIAGE" --backlog --report
  assert_success
  assert_output --partial 'Open rows read: 0 (agent 0, human 0) on 0 projects. Judged: 0.'
  assert_line '| rewrite | 0 |'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  run tasks
  assert_output --partial "$raw"
  refute_output --partial 'fix(systemd)'
}

@test "--backlog: an untyped rewrite, a dup of itself, a dup of no listed row and a drop of a heading change nothing" {
  sheet '' '- [ ] the menu flickers <!-- id:sc-4 -->\n- [ ] the save is slow <!-- id:sc-5 -->\n- [ ] the jump is floaty <!-- id:sc-6 -->\n'
  # sorted by text: jump (sc-6), menu (sc-4), save (sc-5)
  answer '{"n": 1, "action": "rewrite", "row": "make the jump less floaty"}' '{"n": 2, "action": "dup", "id": "sc-4"}' \
    '{"n": 3, "action": "dup", "id": "sc-99"}' '{"n": 4, "action": "drop", "why": "just the project name"}'
  printf '%s\n' '- [ ] world <!-- id:sc-7 -->' '    - [ ] dust in the air' >>"$SHEET"
  before="$(cat "$SHEET")"
  run "$TRIAGE" --backlog --project scratch
  assert_success
  assert_output --partial 'rewrote 0, moved 0, dropped 0, kept 4, refused 1'
  assert_equal "$(cat "$SHEET")" "$before"
  grep -qx '   - dust in the air' "$NOTES_FIXTURE/prompt.txt" || fail "the child row never reached the model"
}

@test "--backlog --dry-run on the agent board: one line per command, the homes named, nothing written" {
  echo '{"trackers": {"scratch": {"code": "sc"}, "other": {"code": "ot", "repo": "scratch"}}}' >"$PROJECT_MAP_FILE"
  sheet '' ''
  mkdir -p "$PROJ/scratch/agent"
  printf '%s\n' '# scratch agent board' '' '## Inbox' '' '## Tasks' '- [ ] other needs a logo <!-- id:sc-6 -->' >"$PROJ/scratch/agent/README.md"
  answer '{"n": 1, "action": "rewrite", "row": "feat(brand): a logo #size/s", "project": "other"}'
  before="$(cat "$PROJ/scratch/agent/README.md")"
  run "$TRIAGE" --dry-run --backlog --project scratch
  assert_success
  assert_line --regexp '^would run: notes ptask scratch --agent --exact edit --was --text .*id:sc-6'
  assert_line 'would run: notes ptask scratch --agent move --project other sc-6'
  grep -q 'other (in scratch)' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  assert_equal "$(cat "$PROJ/scratch/agent/README.md")" "$before"
}

@test "--backlog --dry-run keeps its answers; a second dry run and the apply reuse them, and the apply leaves a row new since alone" {
  cache="${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}/inbox-triage/backlog-scratch.jsonl"
  sheet '' '- [ ] the menu flickers on resize <!-- id:sc-4 -->\n- [ ] menu flicker again <!-- id:sc-5 -->\n- [ ] scratch <!-- id:sc-7 -->\n- [ ] audio pass <!-- id:sc-2 -->\n    - [ ] the gun is late\n- [ ] jump is floaty <!-- id:sc-3 -->\n'
  # sorted by text: sc-2, sc-3, sc-5, sc-7, sc-4; a heading (sc-2) is never dropped, and the cache keeps it a keep
  answer '{"n": 1, "action": "drop", "why": "a heading"}' '{"n": 2, "action": "keep"}' '{"n": 3, "action": "dup", "id": "sc-4"}' \
    '{"n": 4, "action": "drop", "why": "a header, not a task"}' '{"n": 5, "action": "rewrite", "row": "fix(ui): the menu flickers on resize #size/s"}'
  before="$(cat "$SHEET")"
  run "$TRIAGE" --dry-run --backlog --project scratch
  assert_success
  assert_output --partial 'backlog: rewrote 1, moved 0, dropped 2, kept 2'
  assert_output --partial "answers kept in $cache"
  assert_equal "$(cat "$SHEET")" "$before"
  [ "$(wc -l <"$cache")" = 5 ] || fail "$(cat "$cache")"
  # A second dry run (one stopped at its budget, say) resumes: its answers come from the cache.
  : >"$NOTES_FIXTURE/model.log"
  run "$TRIAGE" --dry-run --backlog --project scratch
  assert_success
  assert_output --partial 'backlog: rewrote 1, moved 0, dropped 2, kept 2'
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the second dry run asked the model again"
  [ "$(wc -l <"$cache")" = 5 ]
  # The apply writes what the dry run printed, though the model would now say drop. A row new or
  # changed since has no reviewed answer, so it is left as it is with no model call, and the heading
  # whose child went stays.
  sed -i -e '/the gun is late/d' -e 's/jump is floaty/jump is too floaty/' "$SHEET"
  printf '%s\n' '- [ ] zebra row <!-- id:sc-9 -->' >>"$SHEET"
  answer '{"n": 1, "action": "drop", "why": "never asked"}' '{"n": 2, "action": "drop", "why": "never asked"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  assert_output --partial 'backlog: rewrote 1, moved 0, dropped 2, kept 3'
  assert_output --partial 'scratch (human): 2 rows new or changed since the dry run left as they are'
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the apply asked the model $(wc -l <"$NOTES_FIXTURE/model.log") times"
  [ ! -e "$cache" ] || fail "the apply left its cache"
  run tasks
  assert_output --regexp 'fix\(ui\): the menu flickers on resize #size/s .*id:sc-4'
  assert_output --partial '- [ ] audio pass <!-- id:sc-2 -->'
  assert_output --partial 'jump is too floaty'
  refute_output --partial 'menu flicker again'
  assert_output --partial 'zebra row'
  run cat "$PROJ/scratch/agent/versions/v0.1.0.md"
  assert_output --regexp '- \[x\] menu flicker again .*dup:sc-4'
  assert_output --regexp '- \[x\] scratch .*dropped: triage: a header, not a task'
}

@test "--backlog: an apply whose write is refused keeps the cache, so the retry writes the reviewed verdict, not a new one" {
  cache="${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}/inbox-triage/backlog-scratch.jsonl"
  sheet '' '- [ ] the menu flickers on resize <!-- id:sc-4 -->\n'
  answer '{"n": 1, "action": "rewrite", "row": "fix(ui): the menu flickers on resize #size/s"}'
  run "$TRIAGE" --dry-run --backlog --project scratch
  assert_success
  # Replace the link, never write through it: it points at the built binary.
  rm -f "$SANDBOX/bin/notes"
  printf '#!/usr/bin/env bash\n[ "$1" = ptask ] && [[ " $* " == *" edit "* ]] && exit 1\nexec "%s" "$@"\n' "$NOTES_BIN" >"$SANDBOX/bin/notes"
  chmod +x "$SANDBOX/bin/notes"
  : >"$NOTES_FIXTURE/model.log"
  run "$TRIAGE" --backlog --project scratch
  assert_output --partial 'refused 1'
  [ -s "$cache" ] || fail "the refused apply removed its cache"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  answer '{"n": 1, "action": "keep"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the retry asked the model again"
  [ ! -e "$cache" ] || fail "the apply left its cache"
  run tasks
  assert_output --regexp 'fix\(ui\): the menu flickers on resize #size/s .*id:sc-4'
}

@test "--backlog: by the rubric a raise tags a row up, an improvement leaves the agent board for improvements.md, a done closes; ideas.md is untouched" {
  printf '# scratch - ideas\n\nmine, by hand\n' >"$PROJ/scratch/ideas.md"
  cp "$PROJ/scratch/ideas.md" "$BATS_TEST_TMPDIR/ideas.before"
  sheet '' ''
  agent_board '- [ ] a: the save crashes on quit #low <!-- id:sc-1 -->\n- [ ] b: a glow on the menu like #12 #low <!-- id:sc-2 -->\n- [ ] c: ship the logo, done in #12 #low <!-- id:sc-3 -->\n- [ ] d: a bloom pass #requested #low <!-- id:sc-4 -->\n- [ ] e: prod is down #urgent <!-- id:sc-5 -->\n- [ ] f: polish the hud #low <!-- id:sc-6 -->\n    - [ ] the ammo count\n'
  answer '{"n": 1, "action": "raise", "priority": "high", "why": "a fault every player hits"}' \
    '{"n": 2, "action": "improvement", "why": "polish nobody asked for"}' \
    '{"n": 3, "action": "done", "why": "says done in #12"}' \
    '{"n": 4, "action": "improvement", "why": "a nice-to-have"}' \
    '{"n": 5, "action": "raise", "priority": "high", "why": "lower it"}' \
    '{"n": 6, "action": "improvement", "why": "a heading"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  assert_output --partial 'backlog: rewrote 0, moved 0, dropped 0, kept 3, refused 0, raised 1, improvements 1, done 1'
  # The rubric and each row's own priority reach the model; an untagged row shows none.
  grep -q 'Not a row at all: a nice-to-have' "$NOTES_FIXTURE/prompt.txt" || fail "the rubric never reached the model"
  grep -q 'Never add or guess one the words do not name' "$NOTES_FIXTURE/prompt.txt" || fail "the backlog call lost the file rule"
  grep -qx '1. \[sc-1\] (#low) a: the save crashes on quit' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  board="$PROJ/scratch/agent/README.md"
  grep -q 'a: the save crashes on quit .*#high' "$board" || fail "$(cat "$board")"
  grep -q 'a: the save crashes on quit .*#low' "$board" && fail "the raise kept #low"
  grep -q '\[ \] d: a bloom pass' "$board" || fail "a #requested row became an improvement"
  grep -q '\[ \] e: prod is down #urgent' "$board" || fail "a raise lowered a row"
  grep -q '\[ \] f: polish the hud' "$board" || fail "a heading over child rows left the board"
  grep -q '\[ \] b: a glow' "$board" && fail "the improvement stayed on the board"
  run cat "$PROJ/scratch/agent/versions/v0.1.0.md"   # an agent board has no Version: line; its rows file under the human sheet's open version
  assert_output --regexp 'b: a glow on the menu .*dropped: triage: improvement: kept in improvements.md'
  assert_output --regexp 'c: ship the logo.*dropped: triage: done: says done in #12'
  run cat "$PROJ/scratch/improvements.md"
  assert_output --partial '- b: a glow on the menu like #12 ('
  refute_output --partial '#low'
  refute_output --partial 'bloom'
  cmp "$PROJ/scratch/ideas.md" "$BATS_TEST_TMPDIR/ideas.before" || fail "ideas.md changed"
}

@test "--backlog: a row an open row waits on (#after/) is never dropped, closed done or made an improvement (negative control: one nobody waits on goes)" {
  sheet '' ''
  agent_board '- [ ] a: probe the api #low <!-- id:sc-1 -->\n- [ ] b: the adapter #after/sc-1 #low <!-- id:sc-2 -->\n- [ ] c: a stale idea #low <!-- id:sc-3 -->\n- [ ] d: polish the hud #low <!-- id:sc-4 -->\n- [ ] e: after the hud #after/sc-4 #low <!-- id:sc-5 -->\n- [ ] f: ship the logo #low <!-- id:sc-6 -->\n- [ ] g: after the logo #after/sc-6 #low <!-- id:sc-7 -->\n'
  answer '{"n": 1, "action": "drop", "why": "stale"}' '{"n": 2, "action": "keep"}' '{"n": 3, "action": "drop", "why": "stale"}' \
    '{"n": 4, "action": "improvement", "why": "polish"}' '{"n": 5, "action": "keep"}' '{"n": 6, "action": "done", "why": "shipped in #12"}' '{"n": 7, "action": "keep"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  assert_output --partial 'dropped 1, kept 6'
  assert_output --partial 'improvements 0, done 0'
  assert_output --partial 'sc-1 kept: sc-2 wait on it (#after/sc-1)'
  board="$PROJ/scratch/agent/README.md"
  grep -q '\[ \] a: probe the api' "$board" || fail "a row sc-2 waits on was dropped"
  grep -q '\[ \] d: polish the hud' "$board" || fail "a row sc-5 waits on became an improvement"
  grep -q '\[ \] f: ship the logo' "$board" || fail "a row sc-7 waits on was closed done, which reads dropped"
  grep -q '\[ \] c: a stale idea' "$board" && fail "the control row nobody waits on stayed"
  [ ! -e "$PROJ/scratch/improvements.md" ] || fail "an improvement was written for a waited-on row"
}

# Two open rows filed from two lines of one item are its passes, never each other's dup (ar-5824).
@test "--backlog: a dup between two rows filed from differently worded lines of one item is kept; one from the same line or another item still drops" {
  sheet '' ''
  agent_board '- [ ] fix(ci): a CI focus pass #high <!-- id:sc-4 -->\n  was: fix(ci): focus pass, CI: 65 rows, reds first #agent #from/sc-8\n- [ ] fix(ci): focus pass over the 65 CI rows, reds first #high <!-- id:sc-2 -->\n  was: fix(ci): focus pass, CI: 65 rows, reds first #agent #from/sc-9\n- [ ] fix(notes): focus pass over the 32 notes rows, reds first #high <!-- id:sc-1 -->\n  was: fix(notes): focus pass, notes: 32 rows, reds first #agent #from/sc-9\n- [ ] fix(notes): the notes focus pass again #high <!-- id:sc-3 -->\n  was: fix(notes): focus pass, notes: 32 rows, reds first #agent #from/sc-9\n'
  # sorted by text: a CI focus pass (sc-4), the 65 CI rows (sc-2), the 32 notes rows (sc-1), the notes again (sc-3)
  answer '{"n": 1, "action": "dup", "id": "sc-2"}' '{"n": 2, "action": "dup", "id": "sc-1"}' '{"n": 3, "action": "keep"}' '{"n": 4, "action": "dup", "id": "sc-1"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  assert_output --partial 'sc-2 kept: sc-1 is a sibling from sc-9, not its twin'
  assert_output --partial 'dropped 2, kept 2'
  board="$PROJ/scratch/agent/README.md"
  grep -q '\[ \] fix(ci): focus pass over the 65 CI rows' "$board" || fail "the CI pass was dropped as the notes pass's dup"
  grep -q '\[ \] fix(notes): focus pass over the 32 notes rows' "$board" || fail "the kept row went"
  # NEGATIVE CONTROLS: sc-3 came from sc-1's own line, sc-4 from another item.
  run grep -c '\[ \] fix(notes): the notes focus pass again\|\[ \] fix(ci): a CI focus pass' "$board"
  assert_output 0
}

@test "--backlog: an improvement whose drop ptask refuses (open #of/ children) writes nothing to improvements.md (ar-5182; negative control: a childless row goes)" {
  sheet '' ''
  agent_board '- [ ] a: barrel roll and a chase camera #low <!-- id:sc-1 -->\n- [ ] b: the roll camera #of/sc-1 #low <!-- id:sc-2 -->\n- [ ] c: a glow on the menu #low <!-- id:sc-3 -->\n'
  answer '{"n": 1, "action": "improvement", "why": "polish"}' '{"n": 2, "action": "keep"}' '{"n": 3, "action": "improvement", "why": "polish"}'
  run "$TRIAGE" --backlog --project scratch
  assert_output --partial 'refused: --exact drop'
  assert_output --partial 'improvements 1'
  board="$PROJ/scratch/agent/README.md"
  grep -q '\[ \] a: barrel roll' "$board" || fail "the parent left the board"
  grep -q '\[ \] c: a glow' "$board" && fail "the control row stayed on the board"
  run cat "$PROJ/scratch/improvements.md"
  assert_output --partial '- c: a glow on the menu ('
  refute_output --partial 'barrel roll'
}

@test "--backlog: an improvement whose improvements.md write fails after the drop is reopened, not lost (ar-5182 review)" {
  sheet '' ''
  agent_board '- [ ] c: a glow on the menu #low <!-- id:sc-3 -->\n'
  # a directory where the file goes: --check passes, the write after the drop cannot
  mkdir -p "$PROJ/scratch/improvements.md"
  answer '{"n": 1, "action": "improvement", "why": "polish"}'
  run "$TRIAGE" --backlog --project scratch
  assert_output --partial 'not written to improvements.md'
  refute_output --partial 'improvements 1'
  grep -q '\[ \] c: a glow on the menu' "$PROJ/scratch/agent/README.md" || fail "the row is in neither place"
}

@test "--backlog: health work is never an improvement: a stage criterion, a missing test and a CI fault with a number stay on the board, polish still leaves (ar-5401)" {
  sheet '' ''
  agent_board '- [ ] a: meet the prod stage standard #low <!-- id:sc-1 -->\n- [ ] b: add a bats case for the parser #low <!-- id:sc-2 -->\n- [ ] c: the nightly CI takes 14 min #low <!-- id:sc-3 -->\n- [ ] d: a glow on the menu #low <!-- id:sc-4 -->\n'
  answer '{"n": 1, "action": "improvement", "why": "a nice-to-have"}' \
    '{"n": 2, "action": "improvement", "why": "a nice-to-have"}' \
    '{"n": 3, "action": "improvement", "why": "a nice-to-have"}' \
    '{"n": 4, "action": "improvement", "why": "polish nobody asked for"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  assert_output --partial 'kept 3, refused 0, raised 0, improvements 1'
  board="$PROJ/scratch/agent/README.md"
  grep -q '\[ \] a: meet the prod stage standard' "$board" || fail "the stage criterion left the board"
  grep -q '\[ \] b: add a bats case' "$board" || fail "the missing test left the board"
  grep -q '\[ \] c: the nightly CI' "$board" || fail "the CI fault left the board"
  grep -q '\[ \] d: a glow' "$board" && fail "the polish stayed on the board"
  run cat "$PROJ/scratch/improvements.md"
  assert_output --partial '- d: a glow on the menu ('
  refute_output --partial 'stage standard'
  refute_output --partial 'bats case'
  refute_output --partial 'nightly CI'
}

@test "--backlog: a verify pass's gap is never an improvement, its #from/ read off the was: line (ar-6520; negative control: another item's polish leaves)" {
  sheet '' ''
  mkdir -p "$HOME/.local/state/notes"
  echo '{"ts":"2026-11-25T16:28:00-08:00","action":"item-added","from":"scratch","to":"queued","lane":"","text":"check(epics): verify sc-40 the menu epic","item":"verify-sc-40-2"}' >>"$HOME/.local/state/notes/ingest.jsonl"
  agent_board '- [ ] fix(ui): the menu drops its focus ring #low #of/sc-40 <!-- id:sc-1 -->\n  was: fix(ui): the menu drops its focus ring #agent #from/verify-sc-40-2\n- [ ] fix(ui): a glow on the menu #low <!-- id:sc-2 -->\n  was: fix(ui): a glow on the menu #agent #from/sc-9\n'
  answer '{"n": 1, "action": "improvement", "why": "a nice-to-have"}' \
    '{"n": 2, "action": "improvement", "why": "polish nobody asked for"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  assert_output --partial 'board work, not an improvement, kept'
  assert_output --partial 'kept 1, refused 0, raised 0, improvements 1'
  board="$PROJ/scratch/agent/README.md"
  grep -q '\[ \] fix(ui): the menu drops its focus ring' "$board" || fail "the verify gap left the board"
  grep -q '\[ \] fix(ui): a glow' "$board" && fail "the polish stayed on the board"
  run cat "$PROJ/scratch/improvements.md"
  refute_output --partial 'focus ring'
}

@test "session line: a health-work line with an improvement verdict stays where it is and files nothing (negative control: polish is kept)" {
  sheet '- [ ] chore(ui): meet the prod stage standard #agent #from/ab12cd34\n- [ ] chore(ui): a nicer empty state #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "improvement", "project": "scratch", "why": "a nice-to-have"}' \
    '{"n": 2, "action": "improvement", "project": "scratch", "why": "polish nobody asked for"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'improvements 1'
  run cat "$PROJ/scratch/improvements.md"
  assert_output --partial 'a nicer empty state'
  refute_output --partial 'stage standard'
  run inbox
  assert_output --partial 'meet the prod stage standard'
  refute_output --partial 'empty state'
}

@test "--backlog: the human's own board never loses a row to an improvement (negative control: the same answer on the agent board moves it)" {
  sheet '' '- [ ] a glow on the menu #low <!-- id:sc-2 -->\n'
  answer '{"n": 1, "action": "improvement", "why": "polish nobody asked for"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  assert_output --partial 'kept 1, refused 0, raised 0, improvements 0'
  run tasks
  assert_output --partial '- [ ] a glow on the menu'
  [ ! -e "$PROJ/scratch/improvements.md" ] || fail "a human row became an improvement"
  sheet '' ''
  agent_board '- [ ] a glow on the menu #low <!-- id:sc-2 -->\n'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  assert_output --partial 'improvements 1'
}

@test "--backlog --report: the dry run's kept answers by verdict, the old rows, and counts that add up to the rows read; nothing written" {
  sheet '' '- [ ] the human list row <!-- id:sc-9 -->\n'
  agent_board '- [ ] a: the save crashes on quit #low <!-- id:sc-1 -->\n- [ ] b: a glow on the menu | bright #low <!-- id:sc-2 -->\n- [ ] c: the save crash again #low <!-- id:sc-3 -->\n- [ ] d: old and fine #low <!-- id:sc-4 filed:2026-01-02 -->\n'
  answer '{"n": 1, "action": "raise", "priority": "high", "why": "a fault every player hits"}' \
    '{"n": 2, "action": "improvement", "why": "polish nobody asked for"}' \
    '{"n": 3, "action": "dup", "id": "sc-1"}'
  run "$TRIAGE" --backlog --report
  assert_success
  assert_output --partial 'Open rows read: 5 (agent 4, human 1) on 1 projects. Judged: 0. Not judged yet: 5.'
  # The human board's call gets the same canned answers: its one row is raised too.
  run "$TRIAGE" --dry-run --backlog --project scratch
  assert_success
  before="$(cat "$PROJ/scratch/agent/README.md")"
  : >"$NOTES_FIXTURE/model.log"
  run "$TRIAGE" --backlog --report
  assert_success
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the report asked the model"
  assert_equal "$(cat "$PROJ/scratch/agent/README.md")" "$before"
  [ ! -e "$PROJ/scratch/improvements.md" ] || fail "the report wrote an improvement"
  # d had no answer: not judged, and the 4 judged plus it make the 5 read.
  assert_output --partial 'Judged: 4. Not judged yet: 1.'
  assert_line '| raise | 2 |'
  assert_line '| improvement | 1 |'
  assert_line '| dup | 1 |'
  assert_line '| not judged yet | 1 |'
  assert_line '| scratch | sc-1 | agent | a: the save crashes on quit | #high: a fault every player hits |'
  assert_line '| scratch | sc-2 | agent | b: a glow on the menu / bright | polish nobody asked for |'
  assert_line '| scratch | sc-3 | agent | c: the save crash again | dup of sc-1 |'
  assert_line --regexp '^## Agent rows open since before .* \(1\)$'
  assert_line '| scratch | sc-4 | 2026-01-02 | d: old and fine | not judged yet |'
  # A row changed since its answer counts as not judged: the apply would leave it too.
  sed -i 's/a: the save crashes on quit/a: the save crashes on exit/' "$PROJ/scratch/agent/README.md"
  run "$TRIAGE" --backlog --report
  assert_output --partial 'Judged: 3. Not judged yet: 2.'
  # --project limits it to one board: another project's rows and answers stay out.
  run "$TRIAGE" --backlog --report --project nosuch
  assert_success
  assert_output --partial 'Open rows read: 0 (agent 0, human 0) on 0 projects. Judged: 0. Not judged yet: 0.'
}

@test "--report without --backlog, or with --priority, is refused and asks no model" {
  run "$TRIAGE" --report
  assert_failure 2
  assert_output --partial '--report goes with --backlog'
  run "$TRIAGE" --backlog --report --priority
  assert_failure 2
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "a model was asked"
}

@test "outbox: a #p: line moves and files with no model, and the inbox page says where it went" {
  sheet '' ''
  mkdir -p "$HOME/.notes/lab/captures"   # the capture inbox: a machine without one publishes no page
  outbox '- [ ] chore(build): drop the old cache #low #p:scratch\n- [ ] stays for the model\n'
  answer '{"n": 1, "action": "skip", "why": "no project named"}'
  # The page's triage score is judge-eval's inbox-triage cell, read as given: never counted again.
  echo '{"agents":[{"agent":"inbox-triage","score_7d":{"text":"n<30","title":"7d, 1 of 1 right, 0 pending, triage-untouched"}}]}' >"$NOTES_FIXTURE/judge.json"
  run "$TRIAGE"
  assert_success
  assert_output --partial 'moved 1 from the outbox, filed 1, left 1, refused 0'
  run tasks
  assert_output --regexp 'chore\(build\): drop the old cache .*#low.*id:sc-1'
  refute_output --partial '#p:'
  run cat "$HOME/.notes/outbox.md"
  refute_output --partial 'old cache'
  assert_output --partial '- [ ] stays for the model'
  grep -qx '1. \[outbox\] stays for the model' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  page="$(find "$HOME/.notes" -path '*status/inbox.md' | head -1)"
  [ -n "$page" ] || fail "no inbox page"
  run cat "$page"
  # Handled today is one count line; each line and where it went is `notes log`'s.
  assert_output --partial '- 1 filed, 0 joined, '
  refute_output --partial 'drop the old cache'
  refute_output --partial 'ack:'
  assert_output --partial '- in the outbox, not filed: stays for the model'
  assert_output --partial '  - why: no project named'
  assert_output --partial '; triage score n<30 (7d, 1 of 1 right, 0 pending, triage-untouched)'
  # judge-eval giving no cell leaves the score off the page, not a second count in its place.
  rm "$NOTES_FIXTURE/judge.json"
  run notes ingest page
  assert_success
  assert_output --partial 'no triage score on the inbox page'
  run cat "$page"
  refute_output --partial 'triage score'
  refute_output --partial 'triage kept'
  grep -q '"row":"chore(build): drop the old cache"' "$HOME/.local/state/notes/ingest.jsonl" || fail "the filed row's words were not recorded"
  ! grep -q '"action":"sweep-stopped"' "$HOME/.local/state/notes/ingest.jsonl" || fail "a clean sweep recorded a stop"
  run jq -r 'select(.action == "moved" or .action == "filed") | .action + " " + .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'moved #p: tag'
  assert_line 'filed typed'
  # The trace follows the line from the outbox to the row it became.
  run notes log --trace 'old cache'
  assert_success
  assert_line --regexp ' moved outbox -> scratch.*: chore\(build\): drop the old cache.*\[#p: tag\]$'
  assert_line --regexp ' filed sc-1 scratch.*\[typed\]$'
}
