#!/usr/bin/env bats
# agentctl-inbox-triage, the outbox and the area passes: routing, --watch, #ask lines, --retag, --size and --link.
# One of the tests/integ/inbox_triage/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 60 (estimated by test share of the old inbox_triage.bats; tests/shard.sh reads it until main's table lists this file)

load 'common'

# ask-stub: the read-only answer call. It records the prompt and what it was run with, and replies
# with $NOTES_FIXTURE/ask.out.
ask_stub() {
  printf '#!/usr/bin/env bash\necho "$*" >> "$NOTES_FIXTURE/ask.log"\ncat > "$NOTES_FIXTURE/ask-prompt.txt"\ncat "$NOTES_FIXTURE/ask.out" 2>/dev/null\n' >"$SANDBOX/bin/ask-stub"
  chmod +x "$SANDBOX/bin/ask-stub"
  export INBOX_ASK_CMD=ask-stub
}

@test "outbox: a #p: word that names no project goes to the model with the word as a hint, and is routed, not refused" {
  sheet '' ''
  outbox '- [ ] chore(build): drop the old cache #p:scrach\n- [ ] fix(ui): a gap in the hud #p:scratch\n- [ ] still unknown #p:nowhere\n'
  answer '{"n": 1, "action": "file", "rows": ["chore(build): drop the old cache #low #size/s"], "project": "scratch"}' \
    '{"n": 2, "action": "skip", "why": "no such project"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'moved 2 from the outbox, filed 2, left 1, refused 0'
  assert_output --partial '#p:scrach names no project, left for the model'
  # the exact tag moved with no model; the two misses were the model's batch, with the word as a hint
  grep -qx '1. \[outbox\] chore(build): drop the old cache #p:scrach (tagged #p:scrach, which is no project; it may name one of the projects above)' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  grep -q '^2. \[outbox\] still unknown #p:nowhere (tagged #p:nowhere' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  ! grep -q "a gap in the hud" "$NOTES_FIXTURE/prompt.txt" || fail "an exact #p: line reached the model"
  run tasks
  assert_output --regexp 'chore\(build\): drop the old cache .*id:sc-[12]'
  assert_output --regexp 'fix\(ui\): a gap in the hud'
  refute_output --partial '#p:'
  run cat "$HOME/.notes/outbox.md"
  assert_output --partial 'still unknown #p:nowhere'
  refute_output --partial 'old cache'
  # the one the model passed over is recorded as left, so the next sweep does not ask again
  rm -f "$NOTES_FIXTURE/model.log"
  run "$TRIAGE"
  assert_success
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "a recorded line was asked again"
}

@test "outbox: an <id>: line answers its open row with no model, closing a decide row; an id with no open row is left" {
  sheet '' '- [ ] decide(squad): followers that fight with you #low <!-- id:sc-1 -->\n- [ ] feat(ui): a colour for the squad <!-- id:sc-2 -->\n'
  mkdir -p "$PROJ/scratch/agent"
  printf '# scratch agent\n\n## Tasks\n- [ ] decide(lanes): which lane a game takes <!-- id:sc-3 -->\n' >"$PROJ/scratch/agent/README.md"
  outbox '- [ ] sc-1: yes, build it after the bully fix\n- [ ] sc-2: the blue one #p:scrach\n- [ ] sc-3: the agent lane\n- [ ] zz-9: yes\n- [ ] stays for the model\n'
  answer '{"n": 1, "action": "skip", "why": "no project named"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'moved 3 from the outbox, filed 3, left 2, refused 0'
  # Only the line that is no answer reaches the model.
  grep -qx '1. \[outbox\] stays for the model' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  run grep -c '^[0-9]*\. \[' "$NOTES_FIXTURE/prompt.txt"
  assert_output 1
  run tasks
  assert_output --regexp '\[x\] decide\(squad\): followers that fight with you .*ingest:[0-9-]{10}'
  assert_output --partial 'sc-1: yes, build it after the bully fix'
  assert_output --regexp '\[ \] feat\(ui\): a colour for the squad'
  assert_output --partial 'sc-2: the blue one'
  run cat "$PROJ/scratch/agent/README.md"
  assert_output --regexp '\[x\] decide\(lanes\): which lane a game takes .*ingest:'
  assert_output --partial 'sc-3: the agent lane'
  run cat "$HOME/.notes/outbox.md"
  refute_output --partial 'sc-1:'
  refute_output --partial 'sc-2:'
  assert_output --partial '- [ ] zz-9: yes'
  assert_output --partial '- [ ] stays for the model'
  run "$NOTES_BIN" ingest page
  page="$(find "$HOME/.notes" -path '*status/inbox.md' | head -1)"
  [ -n "$page" ] || { mkdir -p "$HOME/.notes/lab/captures"; "$NOTES_BIN" ingest page; page="$(find "$HOME/.notes" -path '*status/inbox.md' | head -1)"; }
  run cat "$page"
  assert_output --partial '- in the outbox, not filed: zz-9: yes'
  assert_output --partial 'why: no open row zz-9'
}

@test "outbox: a line naming asks of one project moves there with no model; asks on two projects, a session's line or no ask go to the model (ar-7529)" {
  sheet '' ''
  mkdir -p "$HOME/.agent/asks/other" "$HOME/.agent/asks/scratch" "$HOME/.agent/asks/nowhere"
  for a in other/gbLMPs other/AF8i7p scratch/suqc44 nowhere/Zq81xw; do printf 'id: %s\nproject: %s\n' "${a#*/}" "${a%/*}" >"$HOME/.agent/asks/$a.md"; done
  outbox '- [ ] Wear the EPOC X headset: gbLMPs and AF8i7p. One wear covers both.\n- [ ] both gbLMPs and suqc44 wait on it\n- [ ] fix(asks): the card for gbLMPs reads wrong #from/agent-7\n- [ ] only Zq81xw, whose project is no board\n- [ ] a plain line, no ask here\n'
  answer '{"n": 1, "action": "skip", "why": "not now"}'
  run "$TRIAGE"
  assert_success
  # The line on one project's asks is that project's inbox line now; the rest reach the model from the outbox.
  # (prompt.1.txt: the first call; a second asks again the lines the reply did not answer.)
  p1="$NOTES_FIXTURE/prompt.1.txt"
  grep -q '^[0-9]*\. \[other\] Wear the EPOC X headset: gbLMPs and AF8i7p' "$p1" || fail "$(cat "$p1")"
  ! grep -qF '[outbox] Wear the EPOC' "$p1" || fail "the moved line reached the model from the outbox"
  for t in 'both gbLMPs and suqc44' 'fix(asks): the card for gbLMPs' 'only Zq81xw' 'a plain line'; do
    grep -qF "[outbox] $t" "$p1" || fail "not routed by the model: $t: $(cat "$p1")"
  done
  run cat "$HOME/.notes/outbox.md"
  refute_output --partial 'EPOC X'
  assert_output --partial 'both gbLMPs and suqc44'
  run jq -r 'select(.action == "moved") | .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_output --partial 'names an ask on other'
}

@test "outbox: the model routes a line to its project, leaves one that needs a plan in that project's Inbox, and a dup joins the open row's project" {
  sheet '' '- [ ] fix(ui): the menu flickers <!-- id:sc-4 -->\n'
  outbox '- [ ] other needs a whole brand kit\n  logo, colours, a font\n- [ ] the menu flickers again\n- [ ] a line for nowhere\n'
  answer '{"n": 1, "action": "file", "rows": ["feat(brand): a brand kit #size/l"], "project": "other", "lane": "agent", "plan": true}' \
    '{"n": 2, "action": "dup", "id": "sc-4", "project": "other"}' \
    '{"n": 3, "action": "file", "rows": ["chore(x): nowhere #size/s"], "project": "nowhere"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'moved 2 from the outbox, filed 1, left 1, refused 1'
  assert_output --partial 'other: left in the inbox for the planner: other needs a whole brand kit'
  # no row on any board: the planner files it once it is planned
  ! sed -n '/^## Tasks/,$p' "$PROJ/other/README.md" | grep -q 'brand kit' || fail "a plan line reached the board: $(cat "$PROJ/other/README.md")"
  run notes ptask other inbox --json
  assert_success
  [ "$(jq -r '.[] | select(.text == "other needs a whole brand kit") | .details | join("|")' <<<"$output")" = 'logo, colours, a font' ] || fail "the line or its details did not reach the Inbox: $output"
  grep -qx '  was: the menu flickers again' "$SHEET" || fail "$(cat "$SHEET")"
  run cat "$HOME/.notes/outbox.md"
  assert_output --partial '- [ ] a line for nowhere'
  refute_output --partial 'brand kit'
  refute_output --partial 'flickers'
  run jq -r '[.action, .from, .to, .text] | join(" ")' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'moved outbox other other needs a whole brand kit'
  refute_line --regexp '^filed .*brand kit'
  assert_line 'moved outbox scratch the menu flickers again'
  assert_line 'dup scratch scratch the menu flickers again'
  assert_line --regexp '^refused outbox  a line for nowhere'
  run jq -r 'select(.action == "left") | [.from, .text, .why] | join(" | ")' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line --regexp '^other \| other needs a whole brand kit \| plan: lane agent; '
  grep -qx -- '--user start --no-block agentctl@inbox-plan.service' "$NOTES_FIXTURE/systemctl.log" || fail "the planner was not started"
  # the planner owns the line now: the next sweep does not ask it again
  rm -f "$NOTES_FIXTURE/model.log"
  run "$TRIAGE"
  assert_success
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "a line left for the planner was asked again: $(cat "$NOTES_FIXTURE/prompt.txt")"
}

@test "outbox: the person's own #plan leaves the line in the Inbox even when the model drops it; a plain line is filed with no #plan" {
  sheet '' ''
  outbox '- [ ] other needs a logo #plan #go\n- [ ] other needs a font\n'
  answer '{"n": 1, "action": "file", "rows": ["feat(brand): a logo #size/m"], "project": "other", "plan": false}' \
    '{"n": 2, "action": "file", "rows": ["feat(brand): a font #size/s"], "project": "other", "plan": false}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 1, left 1'
  run notes ptask other inbox --json
  assert_success
  jq -e 'any(.[]; .text | test("other needs a logo #plan"))' <<<"$output" >/dev/null || fail "the #plan line left the Inbox: $output"
  ! sed -n '/^## Tasks/,$p' "$PROJ/other/README.md" | grep -q 'a logo' || fail "a #plan line reached the board: $(cat "$PROJ/other/README.md")"
  # negative control: the plain line is a row, and triage tags no row #plan or #go
  run grep 'a font' "$PROJ/other/README.md"
  assert_success
  refute_output --partial '#plan'
  refute_output --partial '#go'
}

@test "outbox: a plan the model asked for, by its flag or by #plan in its row, leaves the line in the Inbox too; no row gets #plan" {
  sheet '' ''
  outbox '- [ ] other needs a logo\n- [ ] other needs a font\n- [ ] other needs a color\n'
  answer '{"n": 1, "action": "file", "rows": ["feat(brand): a logo #size/m"], "project": "other", "plan": true}' \
    '{"n": 2, "action": "file", "rows": ["feat(brand): a font #size/s"], "project": "other", "plan": false}' \
    '{"n": 3, "action": "file", "rows": ["feat(brand): a color #size/s #plan"], "project": "other", "plan": false}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 1, left 2'
  run notes ptask other inbox --json
  assert_success
  jq -e '[.[].text] | index("other needs a logo") and index("other needs a color")' <<<"$output" >/dev/null || fail "$output"
  run cat "$PROJ/other/README.md"
  refute_output --partial '#plan'
  refute_output --partial '#go'
  assert_output --regexp 'feat\(brand\): a font #size/s'
}

@test "outbox: the routing prompt names the homes and the shared-code rule, as --backlog does" {
  echo '{"trackers": {"scratch": {"code": "sc"}, "other": {"code": "ot", "repo": "scratch"}}}' >"$PROJECT_MAP_FILE"
  sheet '' ''
  outbox '- [ ] other needs a logo\n'
  answer '{"n": 1, "action": "file", "rows": ["feat(brand): a logo #size/s"], "project": "other"}'
  run "$TRIAGE"
  assert_success
  run cat "$NOTES_FIXTURE/prompt.txt"
  assert_output --partial 'other (in scratch)'
  assert_output --partial "the shared code under them, belongs on the repo's project"
  assert_output --partial 'a host or the cluster belongs on home-config'
  assert_output --partial 'read each with its neighbours'
  assert_output --partial 'own is a second, separate answer'
  assert_output --partial 'A line marked asked before has had its neighbours filed already'
  assert_output --partial '"action": "dup", "line": 4'
}

@test "outbox: a repeat of a line above joins the row that line filed, even when its answer comes first" {
  sheet '' ''
  outbox '- [ ] the bench can be picked up\n- [ ] make the bench not throwable\n'
  answer '{"n": 2, "action": "dup", "line": 1}' \
    '{"n": 1, "action": "file", "rows": ["fix(room): the bench cannot be picked up or thrown #size/s"], "project": "scratch"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'moved 2 from the outbox, filed 2, left 0, refused 0'
  [ "$(grep -c 'id:sc-' "$SHEET")" = 1 ] || fail "one row expected: $(cat "$SHEET")"
  grep -qx '  was: the bench can be picked up' "$SHEET" || fail "$(cat "$SHEET")"
  grep -qx '  was: make the bench not throwable' "$SHEET" || fail "the repeat did not join the row: $(cat "$SHEET")"
  run jq -r '[.action, .from, .to, .id // "", .text] | join(" ")' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'dup scratch scratch sc-1 make the bench not throwable'
}

@test "outbox: a repeat joins its row on the lane the CLI filed it on, and the person's own id: words never name the row" {
  sheet '' '- [ ] fix(ui): an old row <!-- id:sc-9 -->\n'
  outbox '- [ ] the scratch build breaks, see id:sc-9 #agent\n- [ ] scratch build still broken\n'
  answer '{"n": 1, "action": "file", "rows": ["fix(build): the build breaks #size/s"], "project": "scratch", "lane": "human"}' \
    '{"n": 2, "action": "dup", "line": 1}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'moved 2 from the outbox, filed 2, left 0, refused 0'
  grep -qx '  was: scratch build still broken' "$PROJ/scratch/agent/README.md" || fail "$(cat "$PROJ/scratch/agent/README.md")"
  run grep -c 'was:' "$SHEET"
  assert_output 0
}

@test "outbox: a repeat of a line that filed no row is left, saying so (negative control)" {
  sheet '' ''
  outbox '- [ ] a thought\n- [ ] the same thought\n'
  answer '{"n": 1, "action": "skip", "why": "a thought"}' '{"n": 2, "action": "dup", "line": 1}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'moved 0 from the outbox, filed 0, left 2'
  run jq -r 'select(.action == "left") | .why' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'dup of line 1, which filed no row'
}

@test "outbox: a line left before the triager last changed is asked again; one left since is not" {
  sheet '' ''
  outbox '- [ ] the scratch menu flickers\n'
  mkdir -p "$HOME/.local/state/notes"
  rec() { jq -cn --arg ts "$1" '{ts: $ts, action: "left", from: "outbox", to: "", text: "the scratch menu flickers", why: "unclear which project", stage: "intake"}' >"$HOME/.local/state/notes/ingest.jsonl"; }
  answer '{"n": 1, "action": "file", "rows": ["fix(ui): the menu flickers #size/s"], "project": "scratch"}'
  rec "$(date -d '+1 day' --iso-8601=seconds)"
  run "$TRIAGE"
  assert_success
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "a line left after the triager changed was asked again"
  grep -q 'the scratch menu flickers' "$HOME/.notes/outbox.md" || fail "the line moved"
  rec '2000-01-01T00:00:00.5-08:00'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'moved 1 from the outbox, filed 1'
  grep -q 'fix(ui): the menu flickers' "$SHEET" || fail "$(cat "$SHEET")"
}

@test "outbox: a left line records the projects of the nearest lines filed above and below it, once each" {
  sheet '' ''
  outbox '- [ ] the scratch lobby is slow\n- [ ] a thought\n- [ ] the other menu is slow\n- [ ] another thought\n- [ ] the other font is small\n'
  answer '{"n": 1, "action": "file", "rows": ["fix(net): the lobby is slow #size/s"], "project": "scratch"}' \
    '{"n": 2, "action": "skip", "why": "unclear which project"}' \
    '{"n": 3, "action": "file", "rows": ["fix(ui): the menu is slow #size/s"], "project": "other"}' \
    '{"n": 4, "action": "skip", "why": "unclear which project"}' \
    '{"n": 5, "action": "file", "rows": ["fix(ui): the font is small #size/s"], "project": "other"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'moved 3 from the outbox, filed 3, left 2'
  run jq -r 'select(.action == "left") | "\(.text): \(.near // "")"' "$HOME/.local/state/notes/ingest.jsonl"
  assert_line 'a thought: scratch,other'
  assert_line 'another thought: other'
}

@test "outbox: a line asked again names where its neighbours went, and keeps that when it is left again" {
  sheet '' ''
  outbox '- [ ] the menu flickers\n'
  mkdir -p "$HOME/.local/state/notes"
  jq -cn '{ts: "2000-01-01T01:00:01.1-08:00", action: "left", from: "outbox", to: "", text: "the menu flickers", why: "unclear which project", near: "scratch,other", stage: "intake"}' >"$HOME/.local/state/notes/ingest.jsonl"
  answer '{"n": 1, "action": "skip", "why": "still unclear"}'
  run "$TRIAGE"
  assert_success
  run grep -F '1. [outbox] the menu flickers' "$NOTES_FIXTURE/prompt.txt"
  assert_output '1. [outbox] the menu flickers (asked before: the lines written beside it went to other and scratch)'
  run jq -r 'select(.action == "left") | .near' "$HOME/.local/state/notes/ingest.jsonl"
  assert_output $'scratch,other\nother,scratch'
}

@test "outbox: a line goes where its own words point, over its neighbours' project; empty or unknown own leaves project (negative controls)" {
  sheet '' ''
  outbox '- [ ] the scratch lobby is slow\n- [ ] a central bank of money\n- [ ] the scratch font is small\n- [ ] the scratch menu is slow\n'
  answer '{"n": 1, "action": "file", "rows": ["fix(net): the lobby is slow #size/s"], "project": "scratch", "own": "scratch"}' \
    '{"n": 2, "action": "file", "rows": ["feat(bank): a central bank of money #size/m"], "project": "scratch", "own": "other"}' \
    '{"n": 3, "action": "file", "rows": ["fix(ui): the font is small #size/s"], "project": "scratch", "own": ""}' \
    '{"n": 4, "action": "file", "rows": ["fix(ui): the menu is slow #size/s"], "project": "scratch", "own": "nosuchproject"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial "line 2's own words point to other, its neighbours to scratch: filed on other"
  grep -q 'feat(bank): a central bank of money' "$PROJ/other/README.md" || fail "$(cat "$PROJ/other/README.md")"
  run grep -c 'bank' "$SHEET"
  assert_output 0
  grep -q 'fix(ui): the font is small' "$SHEET" || fail "$(cat "$SHEET")"
  grep -q 'fix(ui): the menu is slow' "$SHEET" || fail "$(cat "$SHEET")"
}

@test "outbox: a line never left carries no asked-before mark (negative control)" {
  sheet '' ''
  outbox '- [ ] the scratch menu flickers\n'
  answer '{"n": 1, "action": "file", "rows": ["fix(ui): the menu flickers #size/s"], "project": "scratch"}'
  run "$TRIAGE"
  assert_success
  run cat "$NOTES_FIXTURE/prompt.txt"
  refute_output --partial '(asked before:'
}

@test "outbox: a left record with a bad ts is only asked again itself; a refusal beside it still holds" {
  sheet '' ''
  outbox '- [ ] the scratch menu flickers\n- [ ] a refused line\n'
  mkdir -p "$HOME/.local/state/notes"
  { jq -cn '{ts: "2026-13-45 not a time at all", action: "left", from: "outbox", to: "", text: "the scratch menu flickers", why: "x", stage: "intake"}'
    jq -cn --arg ts "$(date --iso-8601=seconds)" '{ts: $ts, action: "refused", from: "outbox", to: "", text: "a refused line", why: "x", stage: "intake"}'
  } >"$HOME/.local/state/notes/ingest.jsonl"
  answer '{"n": 1, "action": "file", "rows": ["fix(ui): the menu flickers #size/s"], "project": "scratch"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'moved 1 from the outbox, filed 1, left 0'
  run cat "$NOTES_FIXTURE/prompt.txt"
  refute_output --partial 'a refused line'
}

@test "outbox: a record line whose near is not a string keeps every other refusal; an empty record says nothing about parsing" {
  sheet '' ''
  outbox '- [ ] the scratch menu flickers\n- [ ] a refused line\n'
  answer '{"n": 1, "action": "file", "rows": ["fix(ui): the menu flickers #size/s"], "project": "scratch"}'
  mkdir -p "$HOME/.local/state/notes"
  : >"$HOME/.local/state/notes/ingest.jsonl"
  run "$TRIAGE" --dry-run
  assert_success
  refute_output --partial 'did not parse'
  # The dry run's kept answers dropped, so the sweep asks the model and its prompt is this sweep's.
  rm -f -- "${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}"/inbox-triage/intake-*.jsonl
  { jq -cn '{ts: "2026-11-09T20:00:00-05:00", action: "left", from: "outbox", to: "", text: "an old line", why: "x", near: 7, stage: "intake"}'
    jq -cn --arg ts "$(date --iso-8601=seconds)" '{ts: $ts, action: "refused", from: "outbox", to: "", text: "a refused line", why: "x", stage: "intake"}'
  } >"$HOME/.local/state/notes/ingest.jsonl"
  run "$TRIAGE"
  assert_success
  refute_output --partial 'did not parse'
  run cat "$NOTES_FIXTURE/prompt.txt"
  refute_output --partial 'a refused line'
}

@test "--watch: a sweep at start and one after a burst of saves, and inotifywait ending ends the runner" {
  sheet '' ''
  outbox ''
  # Two saves in one burst, then the watch ends: the debounce reads both before one sweep.
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$@" > "$NOTES_FIXTURE/watch.args"\necho "$HOME/.notes/outbox.md"\necho "$HOME/.notes/outbox.md"\n' >"$SANDBOX/bin/inotifywait"
  chmod +x "$SANDBOX/bin/inotifywait"
  agent_conf_set inbox-triage INBOX_SWEEP_QUIET 1
  run "$TRIAGE" --watch
  assert_failure 1
  [ "$(grep -c 'moved 0 from the outbox' <<<"$output")" = 2 ] || fail "$output"
  assert_output --partial 'inotifywait ended'
  grep -qx "$HOME/.notes" "$NOTES_FIXTURE/watch.args" || fail "$(cat "$NOTES_FIXTURE/watch.args")"
  grep -qx "$PROJ/scratch" "$NOTES_FIXTURE/watch.args" || fail "$(cat "$NOTES_FIXTURE/watch.args")"
  [ ! -f "$NOTES_FIXTURE/model.log" ] || fail "an empty sweep called the model"
}

@test "--watch: a budget stop is not a failed sweep; it runs again on the backoff, which notices a raise" {
  sheet '- the gun sound is off since the top-down patch\n' ''
  outbox ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound plays off #high #size/s"]}'
  mkfifo "$NOTES_FIXTURE/events"
  printf '#!/usr/bin/env bash\ncat "$NOTES_FIXTURE/events"\n' >"$SANDBOX/bin/inotifywait"
  chmod +x "$SANDBOX/bin/inotifywait"
  printf '%s\n' '#!/usr/bin/env bash' 'echo called >> "$NOTES_FIXTURE/model.log"' 'cat > "$NOTES_FIXTURE/prompt.txt"' \
    'if [ "$(wc -l < "$NOTES_FIXTURE/model.log")" = 1 ]; then exit 75; fi' \
    'cat "$NOTES_FIXTURE/model.out"' ': > "$NOTES_FIXTURE/events"' >"$SANDBOX/bin/model-stub"
  agent_conf_set inbox-triage INBOX_SWEEP_QUIET 1
  INBOX_RETRY_S=1 run "$TRIAGE" --watch
  assert_failure 1
  assert_output --partial 'the sweep stopped at its budget; it runs again in 1s'
  refute_output --partial 'the sweep failed'
  assert_output --partial 'filed 1, left 0, refused 0'
}

@test "--watch: a failed sweep runs again on the backoff with no save, and a clean one waits for a save" {
  sheet '- the gun sound is off since the top-down patch\n' ''
  outbox ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound plays off #high #size/s"]}'
  mkfifo "$NOTES_FIXTURE/events"
  # The watch has no saves to report: it holds until the second model call closes the fifo.
  printf '#!/usr/bin/env bash\ncat "$NOTES_FIXTURE/events"\n' >"$SANDBOX/bin/inotifywait"
  chmod +x "$SANDBOX/bin/inotifywait"
  # The first call hits a usage limit; the second answers and then ends the watch.
  printf '%s\n' '#!/usr/bin/env bash' 'echo called >> "$NOTES_FIXTURE/model.log"' 'cat > "$NOTES_FIXTURE/prompt.txt"' \
    'if [ "$(wc -l < "$NOTES_FIXTURE/model.log")" = 1 ]; then echo "You have hit your weekly limit" >&2; exit 1; fi' \
    'cat "$NOTES_FIXTURE/model.out"' ': > "$NOTES_FIXTURE/events"' >"$SANDBOX/bin/model-stub"
  agent_conf_set inbox-triage INBOX_SWEEP_QUIET 1
  INBOX_RETRY_S=1 run "$TRIAGE" --watch
  assert_failure 1
  assert_output --partial 'model call failed: You have hit your weekly limit'
  assert_output --partial 'the sweep failed; it runs again in 1s'
  assert_output --partial 'filed 1, left 0, refused 0'
  # The retry's time is the runner's own next= (the Workers next column has no timer to read),
  # and the clean sweep clears it.
  grep -qE '^agentctl report --name inbox-triage .*; retry [0-9]{2}:[0-9]{2} next=[0-9]+$' "$NOTES_FIXTURE/calls.log" \
    || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  [ "$(grep '^agentctl report --name inbox-triage' "$NOTES_FIXTURE/calls.log" | tail -1 | grep -o 'next=.*')" = 'next=' ] \
    || fail "$(cat "$NOTES_FIXTURE/calls.log")"
  # The negative control: after the clean sweep the watch waited for a save, so no third call.
  [ "$(wc -l < "$NOTES_FIXTURE/model.log")" = 2 ] || fail "model calls: $(wc -l < "$NOTES_FIXTURE/model.log")"
  run tasks
  assert_output --partial 'fix(audio): the gun sound plays off'
}

@test "inbox page: a report filed shows at the top under Reports, linked, and the page has no tick marks" {
  sheet '' ''
  outbox '- [ ] chore(build): drop the old cache #p:scratch\n'
  run "$TRIAGE"
  assert_success
  mkdir -p "$HOME/.notes/lab/captures"
  printf 'The table.\n' >"$BATS_TEST_TMPDIR/body.md"
  run "$NOTES_BIN" report add --title 'Board cut P9' --summary 'Cut 3 rows.' --body "$BATS_TEST_TMPDIR/body.md"
  assert_success
  page="$(find "$HOME/.notes" -path '*status/inbox.md' | head -1)"
  [ -n "$page" ] || fail "no inbox page"
  run cat "$page"
  assert_output --regexp '## Reports.*\[\[[^]]*/board-cut-p9\|Board cut P9\]\]: Cut 3 rows\..*## Needs you'
  refute_output --partial 'ack:'
  refute_output --partial 'reviewed'
  # The negative control: the CLI that ticked rows is gone.
  run "$NOTES_BIN" inbox ack -- 2026-01-01T00:00:00+00:00
  assert_failure
}

@test "outbox: a #ask line is answered into today's notes inbox, leaves the outbox, files no row and starts no routing call" {
  sheet '' ''
  ask_stub
  printf '%s\n' 'INBOX-ANSWER-START' 'Yes, the mac is fine.' 'up 3 days, load 0.2' 'INBOX-ANSWER-END' >"$NOTES_FIXTURE/ask.out"
  outbox '- [ ] #ask is my mac ok? #p:scratch\n'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'moved 0 from the outbox, filed 0, left 0, refused 0, answered 1'
  run cat "$HOME/.notes/outbox.md"
  refute_output --partial 'mac'
  run cat "$HOME/.notes/lab/captures/$(date +%F).md"
  assert_output --regexp '- [0-9]{2}:[0-9]{2} ask: is my mac ok\? - Yes, the mac is fine\.'
  assert_output --partial '  up 3 days, load 0.2'
  refute_output --partial '#ask'
  run tasks
  refute_output --partial 'mac'
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "the routing model was called for a lone question"
  grep -q 'Question: is my mac ok?' "$NOTES_FIXTURE/ask-prompt.txt" || fail "$(cat "$NOTES_FIXTURE/ask-prompt.txt")"
  grep -q 'Change nothing' "$NOTES_FIXTURE/ask-prompt.txt" || fail "the prompt never said read-only"
  grep -qx -- '--rendered-prompt .*/inbox-triage/ask\.md -p' "$NOTES_FIXTURE/ask.log" || fail "$(cat "$NOTES_FIXTURE/ask.log")"
  grep -q WORKED "$HOME/.local/state/agentctl/inbox-triage/last-outcome"
}

@test "outbox: a tags-first #investigate line runs the longer look, its findings in today's notes inbox under its own word" {
  sheet '' ''
  ask_stub
  export INBOX_INVESTIGATE_CMD='ask-stub investigate'
  { echo INBOX-ANSWER-START; echo 'Disk 3 is resyncing.'; seq -f 'evidence %g' 1 14; echo INBOX-ANSWER-END; } >"$NOTES_FIXTURE/ask.out"
  outbox '- [ ] #p:scratch #high #investigate why is the nas slow\n'
  run "$TRIAGE" --dry-run
  assert_success
  assert_line 'would investigate [outbox] - [ ] #p:scratch #high #investigate why is the nas slow'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'answered 1'
  run cat "$HOME/.notes/lab/captures/$(date +%F).md"
  assert_output --regexp '- [0-9]{2}:[0-9]{2} investigate: why is the nas slow - Disk 3 is resyncing\.'
  # negative control: a #ask reply stops at 12 lines, so line 14 is the longer look's alone
  assert_output --partial '  evidence 14'
  grep -qx -- 'investigate --rendered-prompt .*/inbox-triage/ask\.md -p' "$NOTES_FIXTURE/ask.log" || fail "not the investigate call: $(cat "$NOTES_FIXTURE/ask.log")"
  grep -q 'Question: why is the nas slow' "$NOTES_FIXTURE/ask-prompt.txt" || fail "$(cat "$NOTES_FIXTURE/ask-prompt.txt")"
  grep -q 'the next step you would take' "$NOTES_FIXTURE/ask-prompt.txt" || fail "not the investigate prompt"
  grep -q 'Change nothing' "$NOTES_FIXTURE/ask-prompt.txt" || fail "the prompt never said read-only"
  run tasks
  refute_output --partial 'nas'
}

@test "outbox: a #ask line beside other lines never reaches the routing call, and --dry-run answers nothing" {
  sheet '' ''
  ask_stub
  printf '%s\n' 'INBOX-ANSWER-START' 'Fine.' 'INBOX-ANSWER-END' >"$NOTES_FIXTURE/ask.out"
  outbox '- [ ] is the nas up? #ask\n- [ ] stays for the model\n'
  answer '{"n": 1, "action": "skip", "why": "no project named"}'
  run "$TRIAGE" --dry-run
  assert_success
  assert_line 'would answer [outbox] - [ ] is the nas up? #ask'
  [ ! -e "$NOTES_FIXTURE/ask.log" ] || fail "a dry run called the model"
  run "$TRIAGE"
  assert_success
  assert_output --partial 'answered 1'
  grep -qx '1. \[outbox\] stays for the model' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  ! grep -q 'nas up' "$NOTES_FIXTURE/prompt.txt" || fail "the question was routed"
  run cat "$HOME/.notes/outbox.md"
  refute_output --partial 'nas up'
  assert_output --partial 'stays for the model'
}

@test "outbox: a #ask answer with no block leaves the line, recorded refused so the next sweep does not ask again" {
  sheet '' ''
  ask_stub
  printf 'no markers here\n' >"$NOTES_FIXTURE/ask.out"
  outbox '- [ ] #ask is my mac ok?\n'
  run "$TRIAGE"
  assert_failure
  run cat "$HOME/.notes/outbox.md"
  assert_output --partial '#ask is my mac ok?'
  [ ! -e "$HOME/.notes/lab/captures/$(date +%F).md" ] || fail "an answer was written with no block"
  [ "$(wc -l <"$NOTES_FIXTURE/ask.log")" = 1 ] || fail "asked more than once in a sweep"
  run "$TRIAGE"
  [ "$(wc -l <"$NOTES_FIXTURE/ask.log")" = 1 ] || fail "the refused question was asked again"
}

@test "the area comes from the project's systems and an unlinked row goes under its standing epic" {
  systems ui:menu docs
  sheet '- the pause menu feels slow\n- the gun sound is off\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(ui): the pause menu opens slowly #size/s"]}' \
    '{"n": 2, "action": "file", "rows": ["fix(audio): the gun sound is off #size/s"]}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 2, left 0, refused 0'
  grep -qx 'scratch: ui, docs (also: menu=ui)' "$NOTES_FIXTURE/prompt.txt" || fail "the systems never reached the model: $(cat "$NOTES_FIXTURE/prompt.txt")"
  run tasks
  assert_output --regexp 'epic\(ui\): ui to standard .*id:sc-1'
  assert_output --regexp 'fix\(ui\): the pause menu opens slowly .*#of/sc-1'
  # NEGATIVE CONTROL: an area that is no system stays unlinked.
  assert_output --regexp 'fix\(audio\): the gun sound is off [^<]*<!-- id:'
  refute_line --regexp 'gun sound is off .*#of/'
  [ "$(grep -c 'to standard' "$SHEET")" = 1 ] || fail "$(cat "$SHEET")"
}

@test "a new capability files its epic #new first and the rows under it; a bad epic is dropped, never the rows" {
  systems ui docs
  sheet '- a pause menu i can open mid match\n- make the credits roll\n' ''
  answer '{"n": 1, "action": "file", "rows": ["feat(ui): a pause menu with resume and quit #size/m"], "epic": "epic(ui): a pause menu the player can open mid-match"}' \
    '{"n": 2, "action": "file", "rows": ["feat(credits): roll the credits #size/s"], "epic": "epic(credits): credits that roll"}'
  AGENT_CALLER_FAKE='{"kind":"machine","unit":"agentctl@inbox-triage.service"}' run "$TRIAGE"
  assert_success
  assert_output --partial 'filed 2, left 0, refused 0'
  grep -q '"epic": "epic(<system>)' "$NOTES_FIXTURE/prompt.txt" || fail "the new-epic rule never reached the model"
  run tasks
  assert_output --regexp 'epic\(ui\): a pause menu the player can open mid-match .*#new.*id:sc-1'
  assert_output --regexp 'feat\(ui\): a pause menu with resume and quit .*#of/sc-1'
  refute_output --partial 'ui to standard'
  # credits is no system of scratch: no epic, the row filed as it came.
  refute_output --partial 'epic(credits)'
  assert_output --regexp 'feat\(credits\): roll the credits [^<]*<!-- id:'
  refute_line --regexp 'roll the credits .*#of/'
}

@test "--backlog: a rewrite may carry a new epic, filed #new before the row goes under it" {
  systems ui
  sheet '' '- [ ] pause menu #low <!-- id:sc-1 -->\n'
  answer '{"n": 1, "action": "rewrite", "row": "feat(ui): a pause menu with resume and quit #size/m", "epic": "epic(ui): a pause menu mid-match"}'
  run "$TRIAGE" --backlog --project scratch
  assert_success
  grep -qx 'scratch: ui' "$NOTES_FIXTURE/prompt.txt" || fail "the systems never reached the model"
  run tasks
  assert_output --regexp 'epic\(ui\): a pause menu mid-match .*#new.*id:sc-2'
  assert_output --regexp 'feat\(ui\): a pause menu with resume and quit .*#of/sc-2.*id:sc-1'
}

@test "--backlog --priority: each untagged row gets the model's priority through ptask tag, a tagged row is not asked, a bad answer writes nothing" {
  export INBOX_PRIORITY_CMD=model-stub
  sheet '' '- [ ] the save is slow <!-- id:sc-4 -->\n- [ ] the jump is floaty <!-- id:sc-6 -->\n- [ ] the logo #low <!-- id:sc-7 -->\n- [ ] the menu flickers #requested #v0.2.0 <!-- id:sc-5 -->\n'
  # a profile with automation = false: its rows never reach the model
  printf '[profile.gig]\nroot = "~/.notes/gig"\nautomation = false\n' >>"$HOME/.config/notes/config.toml"
  mkdir -p "$HOME/.notes/gig/projects/current/gp"
  : >"$HOME/.notes/gig/projects/current/gp/summary.md"
  printf '# gp\n\nVersion: v0.1.0\n\n## Tasks\n- [ ] the gig row <!-- id:gp-1 -->\n' >"$HOME/.notes/gig/projects/current/gp/README.md"
  gig_before="$(cat "$HOME/.notes/gig/projects/current/gp/README.md")"
  # the open version's rows in sheet order, then sc-5, aimed at a later release (ar-6525): sc-4, sc-6, sc-5
  answer '{"n": 1, "priority": "normal", "why": "fault"}' '{"n": 3, "priority": "high", "why": "requested"}' '{"n": 2, "priority": "medium", "why": "fault"}'
  # run from a session: the record still names inbox-priority, the lane judge-eval scores these by
  CLAUDE_CODE_SESSION_ID=feedface0123 AGENT_CALLER_FAKE='{"kind":"machine"}' run "$TRIAGE" --backlog --priority
  assert_success
  assert_output --partial 'priority: tagged 2, left 0, refused 0'
  run notes log --json --action tagged
  assert_equal "$(jq -sc 'map([.id, .by, .why])' <<<"$output")" '[["sc-4","inbox-priority","+#why/fault +#normal"],["sc-5","inbox-priority","+#why/requested +#high"]]'
  grep -qx '3. \[sc-5\] the menu flickers #requested' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  refute grep -q 'logo\|gig row' "$NOTES_FIXTURE/prompt.txt"
  grep -q "red on main" "$NOTES_FIXTURE/prompt.txt" || fail "the rubric lost its red-on-main clause"
  grep -q $'^feature\tnormal\t' "$NOTES_FIXTURE/prompt.txt" || fail "the priority pass lost the normal reasons"
  grep -q $'^upkeep\tlow\t' "$NOTES_FIXTURE/prompt.txt" || fail "the priority pass lost the upkeep low"
  grep -qF 'private data readable by someone who should not see it' "$NOTES_FIXTURE/prompt.txt" || fail "the priority pass lost the security reason"
  grep -qF '"why": "upkeep"' "$NOTES_FIXTURE/prompt.txt" || fail "the priority pass does not ask for a reason"
  grep -qF 'still tag it low here' "$NOTES_FIXTURE/prompt.txt" || fail "the priority pass does not say what to answer for a nice-to-have"
  # epic membership is no reason for high: every row has an epic, so it made most rows high (ar-2943)
  grep -q "Being filed under an open epic (#of/<epic id>) is not a reason" "$NOTES_FIXTURE/prompt.txt" || fail "the rubric lost its epic clause"
  refute grep -q "belongs to one of the open epics" "$NOTES_FIXTURE/prompt.txt"
  run tasks
  assert_output --regexp 'the save is slow .*#normal.*id:sc-4'
  assert_output --regexp 'the menu flickers #requested #v0.2.0 #why/requested #high <!-- id:sc-5'
  assert_output --regexp '\[ \] the jump is floaty <!-- id:sc-6 -->'
  assert_equal "$(cat "$HOME/.notes/gig/projects/current/gp/README.md")" "$gig_before"
}

@test "--retag high also asks the #high rows, and a new priority replaces the old one" {
  export INBOX_PRIORITY_CMD=model-stub
  sheet '' '- [ ] the save is slow #high <!-- id:sc-4 -->\n- [ ] the menu flickers #high <!-- id:sc-5 -->\n- [ ] the logo #low <!-- id:sc-7 -->\n'
  answer '{"n": 1, "priority": "high", "why": "runtime-fault"}' '{"n": 2, "priority": "urgent", "why": "outage"}'
  run "$TRIAGE" --backlog --priority --retag high --project scratch
  assert_success
  assert_output --partial 'priority: tagged 2, left 0'
  refute grep -q 'logo' "$NOTES_FIXTURE/prompt.txt"
  run tasks
  # the same priority still gains its reason; the new one replaces the old
  assert_output --regexp 'the save is slow (#high #why/runtime-fault|#why/runtime-fault #high) <!-- id:sc-4 -->'
  assert_output --regexp 'the menu flickers (#urgent #why/outage|#why/outage #urgent) <!-- id:sc-5 -->'
  refute_output --partial 'flickers #high'
}

@test "--retag high leaves a started row alone, tagged or not (ar-4436)" {
  export INBOX_PRIORITY_CMD=model-stub
  sheet '' '- [ ] the save is slow #high <!-- id:sc-4 -->\n- [/] the plan phase in flight #high <!-- id:sc-5 -->\n- [/] the jump is floaty <!-- id:sc-6 -->\n'
  answer '{"n": 1, "priority": "low", "why": "upkeep"}'
  run "$TRIAGE" --backlog --priority --retag high --project scratch
  assert_success
  assert_output --partial 'priority: tagged 1, left 0'
  grep -qF '1. [sc-4] the save is slow' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  # NEGATIVE CONTROL: neither started row is asked, so the live items working them keep their rank.
  refute grep -q 'plan phase in flight\|jump is floaty' "$NOTES_FIXTURE/prompt.txt"
  run tasks
  assert_output --regexp 'the save is slow (#low #why/upkeep|#why/upkeep #low) <!-- id:sc-4 -->'
  assert_output --regexp '\[/\] the plan phase in flight #high <!-- id:sc-5 -->'
  assert_output --regexp '\[/\] the jump is floaty <!-- id:sc-6 -->'
}

@test "--retag low asks only the #low rows and lifts one the rubric puts higher; the old --retag-high and an unknown word are refused" {
  export INBOX_PRIORITY_CMD=model-stub
  sheet '' '- [ ] fix(auth): the report route trusts a client-sent admin flag #low <!-- id:sc-4 -->\n- [ ] chore(git): set core.hookspath on the other machines #low <!-- id:sc-5 -->\n- [ ] the menu flickers #high <!-- id:sc-6 -->\n- [ ] feat(ui): a pause menu #normal <!-- id:sc-7 -->\n'
  answer '{"n": 1, "priority": "high", "why": "access-hole"}' '{"n": 2, "priority": "low", "why": "upkeep"}'
  run "$TRIAGE" --backlog --priority --retag low --project scratch
  assert_success
  assert_output --partial 'priority: tagged 2, left 0'
  grep -qF '[sc-4] fix(auth): the report route trusts a client-sent admin flag' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  grep -q 'core.hookspath' "$NOTES_FIXTURE/prompt.txt" || fail "the second #low row was not asked"
  # NEGATIVE CONTROL: the #high and #normal rows are not asked under --retag low.
  refute grep -q 'flickers\|pause menu' "$NOTES_FIXTURE/prompt.txt"
  run tasks
  assert_output --regexp 'admin flag (#high #why/access-hole|#why/access-hole #high) <!-- id:sc-4 -->'
  assert_output --regexp 'core.hookspath on the other machines (#low #why/upkeep|#why/upkeep #low) <!-- id:sc-5 -->'
  # The flag it replaced is gone, so no caller keeps a second spelling; a word the scale lacks is refused.
  run "$TRIAGE" --backlog --priority --retag-high --project scratch
  assert_failure 2
  assert_output --partial 'unknown argument: --retag-high'
  run "$TRIAGE" --backlog --priority --retag medium --project scratch
  assert_failure 2
  assert_output --partial '--retag takes urgent, high, normal or low'
  run "$TRIAGE" --backlog --retag low --project scratch
  assert_failure 2
  assert_output --partial '--retag goes with --priority'
}

# NEGATIVE CONTROL: --priority alone would run the inbox sweep's model call; it is refused.
@test "--priority without --backlog is refused and asks no model" {
  run "$TRIAGE" --priority
  assert_failure 2
  assert_output --partial '--priority goes with --backlog'
  [ ! -e "$NOTES_FIXTURE/model.log" ]
}

@test "--backlog --size: each row with no points gets the model's points and their size band, a pointed row or an epic is not asked, an off-scale answer writes nothing" {
  export INBOX_SIZE_CMD=model-stub
  sheet '' '- [ ] epic(ui): menus #epic <!-- id:sc-3 -->\n- [ ] the save is slow #size/s <!-- id:sc-4 -->\n- [ ] the menu flickers <!-- id:sc-5 -->\n- [ ] the jump is floaty <!-- id:sc-6 -->\n- [ ] the logo #pts/2 #size/s <!-- id:sc-7 -->\n  - [ ] a child step <!-- id:sc-8 -->\n'
  # rows reach the model in sheet order: sc-4, sc-5, sc-6; a second answer for n 1 is ignored
  answer '{"n": 1, "pts": 5}' '{"n": 1, "pts": 1}' '{"n": 2, "pts": 13}' '{"n": 3, "pts": 4}'
  CLAUDE_CODE_SESSION_ID=feedface0123 AGENT_CALLER_FAKE='{"kind":"machine"}' run "$TRIAGE" --backlog --size --project scratch
  assert_success
  assert_output --partial 'size: scored 2, left 1, refused 0'
  run notes log --json --action tagged
  assert_equal "$(jq -sc 'map([.id, .by])' <<<"$output")" '[["sc-4","inbox-size"],["sc-5","inbox-size"]]'
  refute grep -q 'logo\|epic(ui)\|child step' "$NOTES_FIXTURE/prompt.txt"
  grep -q 'should be split' "$NOTES_FIXTURE/prompt.txt" || fail "the rubric never reached the model"
  run tasks
  assert_output --regexp 'the save is slow #pts/5 #size/m <!-- id:sc-4 -->'
  refute_output --partial 'slow #size/s'
  assert_output --regexp 'the menu flickers #pts/13 #size/l <!-- id:sc-5 -->'
  assert_output --regexp '\[ \] the jump is floaty <!-- id:sc-6 -->'
}

# NEGATIVE CONTROL: --size with --priority would run two passes' writes under one name; refused.
@test "--size without --backlog, or with --priority, is refused and asks no model" {
  run "$TRIAGE" --size
  assert_failure 2
  assert_output --partial '--size goes with --backlog'
  run "$TRIAGE" --backlog --size --priority
  assert_failure 2
  [ ! -e "$NOTES_FIXTURE/model.log" ]
}

@test "--backlog --link: each unparented row gets the model's system and epic, else its standing epic; a linked row or an epic is not asked" {
  export INBOX_PRIORITY_CMD=model-stub
  systems ui:menu docs
  sheet '' '- [ ] epic(ui): a pause menu mid-match <!-- id:sc-1 -->\n- [ ] fix(sound): resume flickers #size/s <!-- id:sc-2 -->\n- [ ] feat(menu): a quit button #size/s <!-- id:sc-3 -->\n- [ ] fix(ui): the logo blurs #size/s <!-- id:sc-4 -->\n- [ ] fix(ui): the menu lags #size/s #of/sc-1 <!-- id:sc-5 -->\n- [ ] fix(net): the lobby drops #size/s <!-- id:sc-6 -->\n'
  # rows reach the model in sheet order: sc-2, sc-3, sc-4, sc-6
  answer '{"n": 1, "system": "ui"}' '{"n": 2, "system": "docs", "of": "sc-1"}' '{"n": 3, "system": "ui", "of": "sc-99"}' '{"n": 4, "system": "netcode"}'
  run "$TRIAGE" --backlog --link --project scratch
  assert_success
  assert_output --partial 'link: feature 1, standing 2, new epics 0, left 1, refused 0'
  grep -qx 'scratch: ui, docs (also: menu=ui)' "$NOTES_FIXTURE/prompt.txt" || fail "$(cat "$NOTES_FIXTURE/prompt.txt")"
  refute grep -q 'menu lags\|^[0-9]*\. \[sc-1\]' "$NOTES_FIXTURE/prompt.txt"
  run tasks
  # a free area becomes the system id and goes under the filed standing epic
  assert_output --regexp 'fix\(ui\): resume flickers #size/s #of/sc-7 <!-- id:sc-2 -->'
  assert_output --regexp 'epic\(ui\): ui to standard .*id:sc-7'
  # an alias area stays, and the open epic named is its parent
  assert_output --regexp 'feat\(menu\): a quit button #size/s #of/sc-1 <!-- id:sc-3 -->'
  # an epic id the board does not have falls back to the standing epic
  assert_output --regexp 'fix\(ui\): the logo blurs #size/s #of/sc-7 <!-- id:sc-4 -->'
  # NEGATIVE CONTROL: a system the project lacks leaves the row as it was
  assert_output --regexp '\[ \] fix\(net\): the lobby drops #size/s <!-- id:sc-6 -->'
}

@test "--backlog --link --dry-run writes nothing and keeps its answers; a second dry run and the apply reuse them with no model call" {
  export INBOX_PRIORITY_CMD=model-stub; link="${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}/inbox-triage"
  systems ui
  sheet '' '- [ ] fix(sound): resume flickers #size/s <!-- id:sc-2 -->\n- [ ] fix(ui): pause menu #size/m <!-- id:sc-3 -->\n'
  answer '{"n": 1, "system": "ui"}' '{"n": 2, "system": "ui", "epic": "epic(ui): a pause menu mid-match"}'
  before="$(cat "$SHEET")"
  run "$TRIAGE" --backlog --link --dry-run --project scratch
  assert_success
  assert_output --partial 'would run: notes ptask scratch --exact edit --link --text fix\(ui\):\ resume\ flickers\ #size/s'
  assert_output --partial 'link: feature 1, standing 1, new epics 1'
  assert_equal "$(cat "$SHEET")" "$before"
  [ "$(wc -l <"$link/link-scratch.jsonl")" = 2 ]
  # A second dry run (one stopped at its budget, say) resumes: its answers come from the cache.
  : >"$NOTES_FIXTURE/model.log"
  run "$TRIAGE" --backlog --link --dry-run --project scratch
  assert_success
  assert_output --partial 'link: feature 1, standing 1, new epics 1'
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the second dry run asked the model again"
  [ "$(wc -l <"$link/link-scratch.jsonl")" = 2 ]
  # A row filed after the dry run has no reviewed answer, so the apply leaves it unlinked.
  sed -i '/id:sc-3 -->/a - [ ] fix(ui): quit lags #size/s <!-- id:sc-1 -->' "$SHEET"
  answer '{"n": 1, "system": "docs"}'
  run "$TRIAGE" --backlog --link --project scratch
  assert_success
  assert_output --partial 'scratch (human): 1 rows new or changed since the dry run left as they are'
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the apply asked the model again"
  [ ! -e "$link/link-scratch.jsonl" ] || fail "the apply left its cache"
  run tasks
  assert_output --regexp 'fix\(ui\): resume flickers #size/s #of/sc-4 <!-- id:sc-2 -->'
  assert_output --regexp 'epic\(ui\): a pause menu mid-match .*#new.*id:sc-5'
  assert_output --regexp 'fix\(ui\): pause menu #size/m #of/sc-5 <!-- id:sc-3 -->'
  assert_output --partial '- [ ] fix(ui): quit lags #size/s <!-- id:sc-1 -->'
}

@test "--backlog --link counts a new epic once, a bad epic not at all, and leaves child rows and a tag-first row as they are" {
  export INBOX_PRIORITY_CMD=model-stub
  systems ui
  sheet '' '- [ ] feat(ui): pause menu #size/s <!-- id:sc-3 -->\n  - [ ] fix(ui): sub task <!-- id:sc-4 -->\n- [ ] fix(ui): resume button #size/s <!-- id:sc-5 -->\n- [ ] fix(ui): quit lags #size/s <!-- id:sc-6 -->\n- [ ] #high fix(sound): resume flickers <!-- id:sc-2 -->\n'
  answer '{"n": 1, "system": "ui", "epic": "epic(ui): a pause menu mid-match"}' '{"n": 2, "system": "ui", "epic": "epic(ui): a pause menu mid-match"}' \
    '{"n": 3, "system": "ui", "epic": "a pause menu"}' '{"n": 4, "system": "ui"}'
  run "$TRIAGE" --backlog --link --dry-run --project scratch
  assert_success
  assert_output --partial 'link: feature 2, standing 1, new epics 1'
  refute grep -q 'sub task' "$NOTES_FIXTURE/prompt.txt"
  run "$TRIAGE" --backlog --link --project scratch
  assert_success
  assert_output --partial 'link: feature 2, standing 1, new epics 1'
  run tasks
  [ "$(grep -c 'epic(ui): a pause menu mid-match' <<<"$output")" = 1 ] || fail "$output"
  assert_output --partial '  - [ ] fix(ui): sub task <!-- id:sc-4 -->'
  assert_output --partial '- [ ] #high fix(sound): resume flickers <!-- id:sc-2 -->'
  assert_output --regexp 'fix\(ui\): quit lags #size/s #of/sc-[0-9]+ <!-- id:sc-6 -->'
}

# A backlog past the 128 KB one argument holds: the rows and the cache must not go to jq as arguments.
@test "--backlog --link replays its cache for a backlog past 128 KB" {
  export INBOX_PRIORITY_CMD=model-stub; link="${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}/inbox-triage"
  systems ui
  long="$(printf 'x%.0s' {1..70000})"
  sheet '' "- [ ] fix(ui): pause menu $long #size/s <!-- id:sc-2 -->\n"
  answer '{"n": 1, "system": "ui"}'
  run "$TRIAGE" --backlog --link --dry-run --project scratch
  assert_success
  : >"$NOTES_FIXTURE/model.log"
  run "$TRIAGE" --backlog --link --project scratch
  assert_success
  refute_output --partial 'Argument list too long'
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the apply asked the model again"
  run tasks
  assert_output --regexp 'fix\(ui\): pause menu x+ #size/s #of/sc-3 <!-- id:sc-2 -->'
}

# NEGATIVE CONTROL: --link alone would run the inbox sweep's model call; it is refused.
@test "--link without --backlog, or with --priority, is refused and asks no model" {
  run "$TRIAGE" --link
  assert_failure 2
  assert_output --partial '--link goes with --backlog'
  run "$TRIAGE" --backlog --priority --link
  assert_failure 2
  [ ! -e "$NOTES_FIXTURE/model.log" ]
}

@test "outbox: a line the router cannot place asks the human which project, as an approval, once" {
  ask_setup
  sheet '' ''
  outbox '- [ ] the menu flickers after a match\n- [ ] the logo is too dark\n'
  answer '{"n": 1, "action": "ask", "projects": ["other", "nowhere", "scratch"], "why": "a menu is in both"}' \
    '{"n": 2, "action": "file", "rows": ["fix(brand): the logo is too dark #size/s"], "project": "other"}'
  run "$TRIAGE"
  assert_success
  assert_output --partial 'asked you 1'
  grep -q 'ask: an \[outbox\] line that is a task, but neither it nor its neighbours say which project' "$NOTES_FIXTURE/prompt.txt" || fail "the ask action never reached the model"
  [ "$(the_ask | wc -l)" = 1 ] || fail "asks: $(the_ask)"
  f="$(the_ask)"
  grep -qx 'kind: approval' "$f" || fail "$(cat "$f")"
  grep -qx 'question: Which project is this outbox line for: "the menu flickers after a match"?' "$f" || fail "$(cat "$f")"
  # Only board projects, in the model's order, then drop.
  grep -qx 'options: other|scratch|drop' "$f" || fail "$(cat "$f")"
  grep -qx 'recommend: other' "$f" || fail "$(cat "$f")"
  grep -qx 'resume: run:agentctl-inbox-triage --answer' "$f" || fail "$(cat "$f")"
  grep -qx 'context: Your outbox line: the menu flickers after a match. Written after it: the logo is too dark. The projects it could go to: other scratch' "$f" || fail "$(cat "$f")"
  grep -q 'the menu flickers after a match' "$HOME/.notes/outbox.md" || fail "the asked line left the outbox"
  run jq -r 'select(.action == "asked") | [.from, .why, .text] | join(" ")' "$HOME/.local/state/notes/ingest.jsonl"
  assert_output "outbox $(basename "$f" .md) the menu flickers after a match"
  # The next sweep neither routes it again nor asks again.
  rm -f "$NOTES_FIXTURE/model.log"
  run "$TRIAGE"
  assert_success
  [ ! -e "$NOTES_FIXTURE/model.log" ] || fail "an asked line was routed again: $(cat "$NOTES_FIXTURE/prompt.txt")"
  [ "$(the_ask | wc -l)" = 1 ] || fail "asked twice"
}
