#!/usr/bin/env bats
# notes inbox-triage, the intake review-then-apply (triage/intake.rs): a plain --dry-run keeps its
# answers, --report prints them, --change sets one, and apply files them through ptask file.
# One of the tests/integ/inbox_triage/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 20 (estimated: four tests of a few sweeps each; tests/shard.sh reads it until main's table lists this file)

load 'common'

# The intake cache of the scratch project, and the hash it keeps for a line of the given words.
cache() { printf '%s/inbox-triage/intake-scratch.jsonl' "${AGENTCTL_STATE_DIR:-$HOME/.local/state/agentctl}"; }
hash_of() { jq -r --arg t "$1" 'select(.text == $t) | .hash' "$(cache)"; }

@test "a plain --dry-run keeps its answers and writes nothing; a second dry run asks no model; the apply files them with none" {
  sheet '- the gun sound is off\n- [ ] chore(build): drop the old cache #low\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound plays late #high #size/s"]}'
  before="$(cat "$SHEET")"
  run "$TRIAGE" --dry-run
  assert_success
  assert_output --partial 'would file [scratch]'
  assert_equal "$(cat "$SHEET")" "$before"
  [ "$(wc -l <"$(cache)")" = 2 ] || fail "$(cat "$(cache)")"
  [ "$(hash_of 'the gun sound is off')" != "" ] || fail "no answer kept for the raw line: $(cat "$(cache)")"
  jq -e 'select(.text | startswith("chore(build)")) | .answer.action == "typed"' "$(cache)" >/dev/null || fail "the typed line was not kept"
  : >"$NOTES_FIXTURE/model.log"
  run "$TRIAGE" --dry-run
  assert_success
  assert_output --partial 'would file [scratch]'
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the second dry run asked the model again"
  run "$TRIAGE" --report
  assert_success
  assert_output --partial "| $(hash_of 'the gun sound is off') | file on scratch: fix(audio): the gun sound plays late #high #size/s | the gun sound is off |"
  assert_output --partial '| file as written | chore(build): drop the old cache #low |'
  run "$TRIAGE" apply
  assert_success
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the apply asked the model"
  run tasks
  assert_output --partial 'fix(audio): the gun sound plays late'
  assert_output --partial 'chore(build): drop the old cache'
  run inbox
  refute_output --partial 'gun sound'
  [ ! -e "$(cache)" ] || fail "the apply kept answers for lines it filed: $(cat "$(cache)")"
}

@test "apply --only files just the line named, with the answer --change set, and leaves the other waiting" {
  sheet '- the gun sound is off\n- the jump is floaty\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound plays late #high #size/s"]}' \
    '{"n": 2, "action": "file", "rows": ["fix(movement): the jump is floaty #normal #size/s"]}'
  run "$TRIAGE" --dry-run
  assert_success
  gun="$(hash_of 'the gun sound is off')"
  run "$TRIAGE" --change "$gun" '{"rows": ["fix(audio): the gunshot lags its muzzle flash #high #size/s"]}'
  assert_success
  run "$TRIAGE" --report
  assert_output --partial "| $gun | file on scratch: fix(audio): the gunshot lags its muzzle flash #high #size/s (changed) |"
  run "$TRIAGE" --report --json
  assert_success
  jq -e --arg h "$gun" 'length == 2 and (map(select(.hash == $h))[0]
    | .from == "scratch" and .text == "the gun sound is off" and .answer.by == "human"
      and .says == "file on scratch: fix(audio): the gunshot lags its muzzle flash #high #size/s (changed)")' <<<"$output" >/dev/null \
    || fail "--report --json is not the report's answers: $output"
  : >"$NOTES_FIXTURE/model.log"
  run "$TRIAGE" apply --only "$gun"
  assert_success
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the apply asked the model"
  run tasks
  assert_output --partial 'fix(audio): the gunshot lags its muzzle flash'
  refute_output --partial 'plays late'
  refute_output --partial 'fix(movement)'
  run inbox
  assert_output --partial 'the jump is floaty'
  grep -q 'human: changed on review' "$HOME/.local/state/notes/ingest.jsonl" || fail "the filing does not say a person chose it"
}

@test "negative control: apply leaves a line whose words changed since the dry run, and files no stale answer" {
  sheet '- the gun sound is off\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound plays late #high #size/s"]}'
  run "$TRIAGE" --dry-run
  assert_success
  sed -i 's/the gun sound is off/the gun sound is off on reload/' "$SHEET"
  : >"$NOTES_FIXTURE/model.log"
  run "$TRIAGE" apply
  assert_success
  assert_output --partial '1 waiting lines have no kept answer'
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the apply asked the model"
  run tasks
  refute_output --partial 'fix(audio)'
  run inbox
  assert_output --partial 'the gun sound is off on reload'
}

@test "the review verbs take no other mode, and --only and --change refuse a hash nothing keeps" {
  run "$TRIAGE" apply --dry-run
  assert_failure 2
  run "$TRIAGE" --only abc
  assert_failure 2
  run "$TRIAGE" --only 0123456789
  assert_failure 2
  run "$TRIAGE" --report apply
  assert_failure 2
  run "$TRIAGE" --json
  assert_failure 2
  run "$TRIAGE" --report --json --priority
  assert_failure 2
  sheet '- the gun sound is off\n' ''
  answer '{"n": 1, "action": "file", "rows": ["fix(audio): the gun sound plays late #high #size/s"]}'
  run "$TRIAGE" --dry-run
  run "$TRIAGE" --change 0123456789 '{"action": "skip"}'
  assert_failure 1
  run "$TRIAGE" --change "$(hash_of 'the gun sound is off')" '{"action": "explode"}'
  assert_failure 2
  run "$TRIAGE" apply --only 0123456789
  assert_failure 1
  assert_output --partial 'no kept answer 0123456789'
}

@test "--change on a typed line files the human's words, and an ask answer is not kept" {
  sheet '- [ ] chore(build): drop the old cache #low\n- the jump is floaty\n' ''
  answer '{"n": 1, "action": "ask", "projects": ["scratch", "other"]}'
  run "$TRIAGE" --dry-run
  assert_success
  [ "$(wc -l <"$(cache)")" = 1 ] || fail "an ask answer was kept: $(cat "$(cache)")"
  typed="$(hash_of 'chore(build): drop the old cache #low')"
  run "$TRIAGE" --change "$typed" '{"rows": ["chore(build): drop the stale build cache #low #size/s"]}'
  assert_success
  : >"$NOTES_FIXTURE/model.log"
  run "$TRIAGE" apply
  assert_success
  [ ! -s "$NOTES_FIXTURE/model.log" ] || fail "the apply asked the model"
  run tasks
  assert_output --partial 'drop the stale build cache'
  refute_output --partial '[ ] chore(build): drop the old cache'
  run inbox
  assert_output --partial 'the jump is floaty'
}
