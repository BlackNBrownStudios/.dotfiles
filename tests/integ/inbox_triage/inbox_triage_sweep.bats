#!/usr/bin/env bats
# notes inbox-triage, the sweep: typed lines, the daily cap, #of/ epics and the --report review.
# One of the tests/integ/inbox_triage/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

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
  [ ! -e "$NOTES_FIXTURE/systemctl.log" ] || fail "the planner started with no line left for it"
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
  grep -q 'the gun sound is off' <<<"$(inbox)"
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
  grep -q 'the gun sound is off' <<<"$(inbox)"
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
  grep -q 'the gun sound is off' <<<"$(inbox)"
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
  agent_conf_set inbox-triage INBOX_TRIAGE_MAX 8
  INBOX_TRIAGE_PASSES=2 run "$TRIAGE"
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
  agent_conf_set inbox-triage INBOX_TRIAGE_MAX 8
  run "$TRIAGE"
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

@test "a typed #agent line the board's door refuses (no brief) is left in the Inbox for the planner, with the reason; a typed human line still files" {
  sheet '- [ ] fix(ui): the lobby list is slow #agent\n- [ ] chore(build): drop the old cache #low\n' ''
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 1, left 1, refused 0'
  run inbox
  assert_output --partial 'fix(ui): the lobby list is slow'
  refute_output --partial 'old cache'
  [ -z "$(grep 'lobby list' "$(agent_rows)")" ] || fail "an unbriefed row reached the agent board"
  run jq -r 'select(.action == "left") | [.from, .why] | join(" | ")' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line --regexp '^scratch \| plan: lane agent; the door: .*no brief.*; typed$'
}

@test "a line naming a returned row (row <id>) is left in the Inbox with its reopen, never filed again; a plain typed line still files" {
  sheet '- [ ] fix(ci): the lane stalls #high (row sc-9)\n- [ ] feat(ui): a team board #normal (row sc-8, PR #12)\n- [ ] chore(build): drop the old cache #low\n' ''
  run "$TRIAGE"
  assert_success
  [ ! -f "$NOTES_FIXTURE/model.log" ] || fail "the model ran for a returned row"
  run tasks
  refute_output --partial 'lane stalls'
  refute_output --partial 'team board'
  assert_output --partial 'chore(build): drop the old cache'
  run inbox
  assert_output --partial 'fix(ci): the lane stalls #high (row sc-9)'
  assert_output --partial 'feat(ui): a team board #normal (row sc-8, PR #12)'
  run jq -r 'select(.action == "left") | .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'names its row sc-9, returned for you to look at: notes ptask scratch reopen --why <why> sc-9 takes it back'
  assert_line --partial 'names its row sc-8,'
  run "$TRIAGE"
  assert_success
  run grep -c 'names its row sc-9' "$HOME/.local/state/notes/ingest.jsonl"
  assert_output 1
}

# fleet-bench sent 996 reds a day the gate refuses; each sweep read "refused 0, left 0" and the review gave no reason (2026-12-29).
@test "a typed red the gate refuses is left with the gate's words and counted, never kept as an improvement; a line that only mentions a row files" {
  sheet '- [ ] check(watch): settings-stale tripped since 2026-12-20 #size/s #normal #why/fault #from/fleet-bench #owner/agent <!-- cause:check.watch:settings-stale origin:fleet-bench -->\n- [ ] chore(build): drop the cache its row names (row sc-9), then go on #low\n' ''
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage notes inbox-triage --prompts "$REPO_ROOT/.config/inbox-triage"
  assert_success
  assert_output --partial 'filed 1, left 1, refused 0'
  run inbox
  assert_output --partial 'settings-stale tripped'
  refute_output --partial 'drop the cache its row names'
  [ ! -e "$PROJ/scratch/improvements.md" ] || ! grep -q settings-stale "$PROJ/scratch/improvements.md" || fail "a red was kept as an improvement"
  run jq -r 'select(.action == "left") | [.from, .why] | join(" | ")' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line --partial 'scratch | the intake gate refused it: '
}

@test "intake paused: a typed red its paused board refuses waits on the pause, and files once the board reopens" {
  sheet '- [ ] check(watch): disk-full tripped since 2026-12-20 #size/s #high #why/firing-alert #from/fleet-bench #owner/agent <!-- cause:check.watch:disk-full origin:fleet-bench -->\n  goal: the disk has room\n  check: the alert reads clear\n' ''
  notes projects --intake scratch --set paused >/dev/null
  sweep() { env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage notes inbox-triage --prompts "$REPO_ROOT/.config/inbox-triage"; }
  run sweep
  assert_success
  assert_output --partial 'scratch: left in its inbox, paused: scratch: '
  notes projects --intake scratch --set open >/dev/null
  run sweep
  assert_success
  assert_output --partial 'filed 1, left 0'
}

@test "an unfiled row's typed (was <id>) line goes to the model, not the typed path, which files on the human lane" {
  sheet '- [ ] feat(ui): a team board #normal (was sc-7)\n- [ ] feat(ui): a score board #normal (was sc-6, shape it)\n- [ ] chore(build): drop the old cache #low\n' ''
  answer '{"n": 1, "action": "file", "rows": ["feat(ui): a team board #high #size/s"], "lane": "agent", "plan": true}'
  run "$TRIAGE"
  assert_success
  grep -q 'a team board #normal (was sc-7)' "$NOTES_FIXTURE/prompt.txt" || fail "the (was) line never reached the model"
  grep -q 'a score board #normal (was sc-6, shape it)' "$NOTES_FIXTURE/prompt.txt" || fail "a (was <id>, ...) line never reached the model"
  run tasks
  refute_output --partial 'score board'
  ! grep -q 'old cache' "$NOTES_FIXTURE/prompt.txt" || fail "a plain typed line reached the model"
  run tasks
  refute_output --partial 'team board'
  assert_output --partial 'chore(build): drop the old cache'
}

@test "a typed line the person tagged #plan goes to the model, not the typed path, and stays in the Inbox for the planner" {
  sheet '- [ ] feat(brand): a brand kit #plan\n- [ ] chore(build): drop the old cache #low\n' ''
  answer '{"n": 1, "action": "file", "rows": ["feat(brand): a brand kit #size/l"], "lane": "agent"}'
  run "$TRIAGE"
  assert_success
  grep -q 'a brand kit #plan' "$NOTES_FIXTURE/prompt.txt" || fail "the #plan line never reached the model"
  ! grep -q 'old cache' "$NOTES_FIXTURE/prompt.txt" || fail "a plain typed line reached the model"
  run inbox
  assert_output --partial 'feat(brand): a brand kit #plan'
  run tasks
  refute_output --partial 'brand kit'
  assert_output --partial 'chore(build): drop the old cache'
  run jq -r 'select(.action == "left") | [.from, .why] | join(" | ")' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line --regexp '^scratch \| plan: lane agent; '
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

# A board's own refusal holds a critical line and never demotes it (ar-6777): 11-28/29 sent 137 such
# lines to improvements.md and left 114 more in the inbox, never asked again. No triage code reads the
# daily cap (ar-8271): a paused board is the refusal it waits out.
@test "intake paused: a critical line its paused board refuses is left in its inbox, a repeat of it with it, asked again once the board reopens (ar-6777)" {
  sheet '- [ ] fix(ui): the empty state crashes the lobby #agent #from/ab12cd34\n- [ ] fix(ui): the lobby empty state crashes #agent #from/ef56ab78\n' ''
  notes projects --intake scratch --set paused >/dev/null   # after sheet, which writes the page head
  answer '{"n": 1, "action": "file", "rows": ["fix(ui): the empty state crashes the lobby #size/s #high #why/runtime-fault"], "lane": "agent"}' \
    '{"n": 2, "action": "dup", "line": 1}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage notes inbox-triage --prompts "$REPO_ROOT/.config/inbox-triage"
  assert_success
  assert_output --partial 'scratch: left in its inbox, paused: scratch: '
  assert_output --partial 'is paused for intake'
  assert_output --partial 'left 2, refused 0'
  assert_output --partial 'improvements 0,'
  [ ! -e "$PROJ/scratch/improvements.md" ] || ! grep -q 'empty state' "$PROJ/scratch/improvements.md" || fail "the pause demoted the line"
  [ "$(inbox | grep -c 'empty state')" = 2 ] || fail "a paused line left the inbox: $(cat "$SHEET")"
  run jq -r 'select(.action == "left") | .why' "$HOME/.local/state/notes/ingest.jsonl"
  [ "$(grep -c '^paused: scratch: ' <<<"$output")" = 2 ] || fail "both lines should wait on the pause: $output"
  # Still paused: neither line goes to the model again, though this script did not change.
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage notes inbox-triage --prompts "$REPO_ROOT/.config/inbox-triage"
  assert_success
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 1 ] || fail "a paused line was asked while its board stayed paused"
  # The board reopens: both are asked again, the line is filed and its repeat joins it.
  notes projects --intake scratch --set open >/dev/null
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage notes inbox-triage --prompts "$REPO_ROOT/.config/inbox-triage"
  assert_success
  [ "$(wc -l <"$NOTES_FIXTURE/model.log")" = 2 ] || fail "the paused lines were not asked again once the board reopened"
  run inbox
  refute_output --partial 'empty state'
  grep -q 'fix(ui): the empty state crashes the lobby' "$(agent_rows)" || fail "the line was not filed once the board reopened"
}

# The human, 2026-12-08: a non-critical follow-up goes to improvements, never waits in the inbox, so
# a line on a paused board meets the gate first and is kept as an improvement.
@test "intake paused: a non-critical line on a paused board meets the gate and is kept as an improvement, not left" {
  sheet '- [ ] chore(ui): a nicer empty state #agent #from/ab12cd34\n' ''
  notes projects --intake scratch --set paused >/dev/null   # after sheet, which writes the page head
  answer '{"n": 1, "action": "file", "rows": ["chore(ui): a nicer empty state #size/s #normal"], "lane": "agent"}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage notes inbox-triage --prompts "$REPO_ROOT/.config/inbox-triage"
  assert_success
  assert_output --partial 'left 0,'
  grep -q 'a nicer empty state' "$PROJ/scratch/improvements.md" || fail "the line was not kept as an improvement"
  run inbox
  refute_output --partial 'empty state'
}

# notes asks the gate of every row before the board's refusal of any (filing.rs followup_refusal), so a
# split's unevidenced row is the gate's refusal, not hidden behind the pause its critical row meets.
@test "intake paused: a split with one non-critical row on a paused board meets the gate and is kept as an improvement" {
  sheet '- [ ] feat(ui): a lobby filter and a nicer empty state #agent #from/ab12cd34\n' ''
  notes projects --intake scratch --set paused >/dev/null   # after sheet, which writes the page head
  answer '{"n": 1, "action": "file", "rows": ["feat(ui): a lobby filter #size/s #high #why/blocks-work", "chore(ui): a nicer empty state #size/s #normal"], "lane": "agent"}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage notes inbox-triage --prompts "$REPO_ROOT/.config/inbox-triage"
  assert_success
  assert_output --partial 'left 0,'
  grep -q 'a lobby filter and a nicer empty state' "$PROJ/scratch/improvements.md" || fail "the line was not kept as an improvement"
}

# The gate judged the model's row and notes improve the line, so a health line whose row lost its
# number was refused by both and waited in the inbox: 56 did on 2026-12-08.
@test "a health-work line whose filed row drops its number passes the gate as improve judges it (negative control: a polish line is kept)" {
  sheet '- [ ] fix(ci): the smoke job fails 3 of 23 runs on a transient 502 #agent #from/ab12cd34\n- [ ] chore(ui): a nicer empty state #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(ci): the smoke job survives a transient 5xx #size/s #normal"], "lane": "agent"}' \
    '{"n": 2, "action": "file", "rows": ["chore(ui): a nicer empty state #size/s #normal"], "lane": "agent"}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage notes inbox-triage --prompts "$REPO_ROOT/.config/inbox-triage"
  assert_success
  assert_output --partial 'improvements 1'
  run cat "$(agent_rows)"
  assert_output --partial 'survives a transient 5xx'
  refute_output --partial 'empty state'
  grep -q 'a nicer empty state' "$PROJ/scratch/improvements.md" || fail "the polish line was not kept as an improvement"
  ! grep -q 'transient 502' "$PROJ/scratch/improvements.md" || fail "the health line was also kept as an improvement"
  run inbox
  refute_output --partial 'transient 502'
  refute_output --partial 'empty state'
}

@test "a health-work line the model splits files every row, judged on the line as improve judges it (negative control: a polish line split the same way is kept as an improvement)" {
  sheet '- [ ] fix(ci): the smoke job fails 3 of 23 runs on a transient 502, and a nicer empty state #agent #from/ab12cd34\n- [ ] chore(ui): a nicer empty state and a lobby filter #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(ci): the smoke job survives a transient 5xx #size/s #normal", "chore(ui): a nicer empty state #size/s #normal"], "lane": "agent"}' \
    '{"n": 2, "action": "file", "rows": ["chore(ui): a nicer empty state #size/s #normal", "feat(ui): a lobby filter #size/s #normal"], "lane": "agent"}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENTCTL_NAME=inbox-triage notes inbox-triage --prompts "$REPO_ROOT/.config/inbox-triage"
  assert_success
  assert_output --partial 'filed 1'
  assert_output --partial 'improvements 1'
  assert_output --partial 'left 0'
  run cat "$(agent_rows)"
  assert_output --partial 'survives a transient 5xx'
  refute_output --partial 'lobby filter'
  grep -q 'a nicer empty state and a lobby filter' "$PROJ/scratch/improvements.md" || fail "the polish line was not kept as an improvement"
  ! grep -q 'transient 502' "$PROJ/scratch/improvements.md" || fail "the health line was also kept as an improvement"
  run inbox
  refute_output --partial 'transient 502'
  refute_output --partial 'lobby filter'
}

@test "a filed want is stamped #requested by the writer on the agent board, and its channel is recorded" {
  sheet '- the gun sound is off\n- the menu is slow\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound plays late #high #size/s"], "lane": "agent", "why": "names the gun"}' \
    '{"n": 2, "action": "file", "rows": ["fix(ui): the menu is slow #high #size/s"]}'
  run env -u AGENT_QUEUE_ITEM -u CLAUDE_CODE_SESSION_ID AGENT_CALLER_FAKE='{"kind":"machine"}' AGENTCTL_NAME=inbox-triage notes inbox-triage --prompts "$REPO_ROOT/.config/inbox-triage"
  assert_success
  # Each filing names its writer and how it was decided; a sweep that handled lines says so.
  run jq -r 'select(.action == "filed" or .action == "sweep") | [.action, .by, .why] | join(" | ")' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'filed | inbox-triage | model: names the gun'
  assert_line 'filed | inbox-triage | model: no why'
  assert_line --regexp '^sweep \| inbox-triage \| moved 0 from the outbox, filed 2, left 0, refused 0'
  grep -q 'why: a few words on a file or a dup too' "$NOTES_FIXTURE/prompt.txt" || fail "the prompt asks for no why on a filing"
  grep -qE 'fix\(audio\): the gun sound plays late .*#requested' "$(agent_rows)" || fail "$(cat "$(agent_rows)")"
  run grep 'the menu is slow' "$SHEET"
  assert_success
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
  agent_board '- [ ] decide(lanes): which lane a game takes <!-- id:sc-7 -->\n'
  answer '{"n": 1, "action": "dup", "id": "sc-7"}'
  run "$TRIAGE"
  assert_success
  grep -qx '  was: which lane should a game take' "$(agent_rows)" || fail "$(cat "$(agent_rows)")"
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
  sheet '- [ ] feat(ui): the stage cells on /book #of/sc-3 #size/m #normal #agent #from/ar-5404\n- [ ] feat(ui): the Kelly cell on /book #of/sc-3 #size/s #normal #agent #from/ar-5404\n' \
    '- [ ] epic(ui): the book page #size/xl <!-- id:sc-9 -->\n- [ ] feat(ui): odds per stage on /book #size/l #of/sc-9 #normal <!-- id:sc-3 -->\n'
  answer '{"n": 1, "action": "file", "rows": ["feat(ui): show the stage cells on /book #size/m #high #why/runtime-fault"], "lane": "agent"}' \
    '{"n": 2, "action": "file", "rows": ["feat(ui): show the Kelly cell on /book #size/s #high #why/runtime-fault #of/sc-9"], "lane": "agent"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 2, left 0, refused 0'
  run cat "$SHEET"
  assert_output --regexp 'feat\(ui\): show the stage cells on /book .*#of/sc-3'
  assert_output --regexp 'feat\(ui\): show the Kelly cell on /book .*#of/sc-3'
  refute_line --regexp 'show the Kelly cell on /book .*#of/sc-9'
}

@test "a split line the model calls a dup of its own #of/ parent is not joined to it, and with no brief is left for the planner" {
  # ar-5549: ar-5404's split children were joined to their own parent rows as dups, so they vanished.
  # A dup answer carries no brief, so the board's door leaves the line in the Inbox for the planner.
  sheet '- [ ] feat(ui): the stage cells on /book #of/sc-3 #size/m #normal #agent #from/ar-5404\n' \
    '- [ ] feat(ui): odds per stage on /book #size/l #normal <!-- id:sc-3 -->\n'
  answer '{"n": 1, "action": "dup", "id": "sc-3", "why": "same as the odds row"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'names sc-3 as its own parent'
  assert_output --partial 'left in the inbox for the planner: feat(ui): the stage cells on /book'
  assert_output --partial 'filed 0, left 1, refused 0'
  run cat "$SHEET"
  assert_line --regexp '^- \[ \] feat\(ui\): the stage cells on /book .*#of/sc-3'
  assert_output --regexp 'odds per stage on /book .*id:sc-3'
}

@test "negative control: a dup of a closed #of/ parent stays the model's dup" {
  sheet '- [ ] feat(ui): the stage cells on /book #of/sc-3 #size/m #normal #agent #from/ar-5404\n' \
    '- [x] feat(ui): odds per stage on /book #size/l #normal <!-- id:sc-3 done:2026-11-20 -->\n'
  answer '{"n": 1, "action": "dup", "id": "sc-3"}'
  run "$TRIAGE"
  refute_output --partial 'names sc-3 as its own parent'
  # The line stays in the inbox (a closed row takes no dup); it is never filed as a row of its own.
  run cat "$SHEET"
  refute_line --regexp '^- \[ \] feat\(ui\): the stage cells on /book .*id:'
}

@test "a line the model calls a dup of the row its own #after/ waits on is not joined to it (negative control: a gate on another row joins)" {
  # ar-11238: ucp-4757's follow-up, gated on ucp-4757, was joined to it and went when it closed.
  sheet '- [ ] chore(ci): lift the story load quarantine #after/sc-3 #size/s #normal #agent #from/sc-3\n- [ ] chore(ci): lift the boot quarantine #after/sc-4 #size/s #normal #agent #from/sc-3\n' \
    '- [ ] fix(ci): pin the budgets job to one host #size/s #high <!-- id:sc-3 -->\n- [ ] fix(ci): a boot fix #size/s #high <!-- id:sc-4 -->\n'
  answer '{"n": 1, "action": "dup", "id": "sc-3", "why": "sc-3 already covers lifting it"}' \
    '{"n": 2, "action": "dup", "id": "sc-3", "why": "same"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'line 1 waits on sc-3: filed as its own row, not as its dup'
  refute_output --partial 'line 2 waits on'
  run cat "$SHEET"
  assert_line --regexp '^- \[ \] chore\(ci\): lift the story load quarantine .*#after/sc-3'
  refute_line --regexp '^ +was: .*story load quarantine'
  assert_line --regexp '^ +was: .*lift the boot quarantine'
}

@test "a person's line waiting on an agent row stays theirs (negative control: #agent sends it to the agent lane)" {
  sheet '- check the menu by hand #after/sc-7\n- sweep the menu shots #after/sc-7 #agent\n' ''
  agent_board '- [ ] fix(ui): redraw the menu #size/s #high <!-- id:sc-7 -->\n'
  answer '{"n": 1, "action": "dup", "id": "sc-7"}' '{"n": 2, "action": "dup", "id": "sc-7"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'line 1 waits on sc-7: filed as its own row, not as its dup'
  assert_output --partial 'line 2 waits on sc-7: filed as its own row, not as its dup'
  run cat "$HOME/.local/state/notes/ingest.jsonl"
  assert_line --regexp 'check the menu by hand.*plan: lane human|plan: lane human.*check the menu by hand'
  assert_line --regexp 'sweep the menu shots.*plan: lane agent|plan: lane agent.*sweep the menu shots'
}

@test "a line whose own words cannot be a row is left for the planner, not filed untyped or cut" {
  # Line 1 has no type, which the writer refuses. Line 2's gate would be cut at 150 characters to `#at/2026-1`;
  # it is a session's, since a person's typed line is filed as written and never reaches the model.
  local long='fix(ui): check the menu by hand on the phone, the tablet and the wall panel, then on the desktop with a second screen beside it #after/sc-3 #at/2026-12-26/0900 #size/s #normal #agent #from/ar-5404'
  sheet "- look at the menu again once it lands #after/sc-3\\n- [ ] $long\\n" \
    '- [ ] fix(ui): redraw the menu #size/s #high <!-- id:sc-3 -->\n'
  answer '{"n": 1, "action": "dup", "id": "sc-3"}' '{"n": 2, "action": "dup", "id": "sc-3"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'left in the inbox for the planner: look at the menu again once it lands'
  assert_output --partial 'left in the inbox for the planner: fix(ui): check the menu by hand on the phone'
  assert_output --partial 'filed 0, left 2, refused 0'
  run inbox
  assert_output --partial '#at/2026-12-26/0900'
}

@test "a split line's own #of/ files no new epic and never turns an empty row into a bare tag" {
  sheet '- [ ] feat(ui): the stage cells on /book #of/sc-3 #size/m #normal #agent #from/ar-5404\n- [ ] feat(ui): the odds legend on /book #of/sc-3 #size/s #normal #agent #from/ar-5404\n' \
    '- [ ] feat(ui): odds per stage on /book #size/l #normal <!-- id:sc-3 -->\n'
  answer '{"n": 1, "action": "file", "rows": ["feat(ui): show the stage cells on /book #size/m #high #why/runtime-fault"], "lane": "agent", "epic": "epic(ui): a book page people can read"}' \
    '{"n": 2, "action": "file", "rows": [""], "lane": "agent"}'
  run "$TRIAGE"
  assert_success
  run cat "$SHEET"
  assert_output --regexp 'feat\(ui\): show the stage cells on /book .*#of/sc-3'
  refute_output --partial 'a book page people can read'
  refute_line --regexp '^- \[ \] +#of/sc-3'
  run inbox
  assert_output --partial 'the odds legend on /book'
}

@test "negative control: a line's #of/ naming a closed or unknown row leaves the model's epic pick" {
  sheet '- [ ] fix(audio): the gun sound is off #of/sc-4 #agent #from/ab12cd34\n- [ ] fix(ui): the menu flickers #of/sc-404 #agent #from/ab12cd34\n' \
    '- [ ] epic(audio): the sound pass #size/l <!-- id:sc-9 -->\n- [x] fix(audio): an old sound bug <!-- id:sc-4 done:2026-11-01 -->\n'
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound is off #high #why/runtime-fault #size/s #of/sc-9"]}' \
    '{"n": 2, "action": "file", "rows": ["fix(ui): the menu flickers #low #size/s"]}'
  run "$TRIAGE"
  assert_success
  run cat "$SHEET"
  assert_output --regexp 'fix\(audio\): the gun sound is off .*#of/sc-9'
  refute_line --regexp '^- \[ \] fix\(audio\): the gun sound is off .*#of/sc-4'
  refute_line --regexp '^- \[ \] fix\(ui\): the menu flickers .*#of/sc-404'
}

# Two open rows filed from two lines of one item are its passes, never each other's dup (ar-5824).
# notes improve refuses what the gate admits, so a line left on that refusal would wait forever: 48
# did on 2026-12-08, skipped by every later sweep.
@test "session line: a health-work line with an improvement verdict goes to filing, here the planner for its brief (negative control: polish is kept)" {
  sheet '- [ ] chore(ui): meet the prod stage standard #agent #from/ab12cd34\n- [ ] chore(ui): a nicer empty state #agent #from/ab12cd34\n' ''
  answer '{"n": 1, "action": "improvement", "project": "scratch", "why": "a nice-to-have"}' \
    '{"n": 2, "action": "improvement", "project": "scratch", "why": "polish nobody asked for"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'left in the inbox for the planner: chore(ui): meet the prod stage standard'
  assert_output --partial 'improvements 1'
  run cat "$PROJ/scratch/improvements.md"
  assert_output --partial 'a nicer empty state'
  refute_output --partial 'stage standard'
  run grep -c '"why":"plan: lane agent; the door: .*board work, not an improvement' "$HOME/.local/state/notes/ingest.jsonl"
  assert_output 1
  run inbox
  refute_output --partial 'empty state'
}

@test "a bare --report is the intake report, --report with --priority is refused, and neither asks a model" {
  run "$TRIAGE" --report
  assert_success
  assert_output --partial '# Intake answers'
  run "$TRIAGE" --report --priority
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
  page="$(find "$HOME/.notes" -path '*status/inbox.md' | awk 'NR<=1')"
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

@test "inboxes past 128 KB together still reach the model: the sweep never passes them as one argument" {
  # other sorts before scratch, so its 200 lines of 800 bytes are already gathered when scratch's line joins them.
  local pad; pad=$(printf 'x%.0s' {1..800})
  { printf '# other\n\nVersion: v0.1.0\n\n## Inbox\n'; for i in $(seq 200); do printf -- '- the other line %s %s\n' "$i" "$pad"; done; printf '\n## Tasks\n\n'; } >"$PROJ/other/README.md"
  sheet '- the gun sound is off since the top-down patch\n' ''
  answer '{"n": 1, "action": "skip"}'
  run "$TRIAGE"
  refute_output --partial 'Argument list too long'
  grep -q 'the other line 1 ' "$NOTES_FIXTURE/prompt.1.txt" || fail "other's inbox never reached the model: $output"
  grep -q 'gun sound' "$NOTES_FIXTURE/prompt.1.txt" || fail "scratch's line never reached the model: $output"
}
