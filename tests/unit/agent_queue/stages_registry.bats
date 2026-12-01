#!/usr/bin/env bats
# stages.json (plan lib-caller-sh-69-caller-hand-breezy-prism P1, ar-7245): the one list of the work flow's
# states and stages, the private overlay's ~/.config/agentctl/stages.json. Code reads it from P2 on; CI reads this
# public fixture, tests/fixtures/stages/stages.json, as its copy. This file pins:
#   (a) the table is well formed: version, the seven states in order, and a stage's fields, hold and ledger names;
#   (b) a planted extra stage, a stage over an unknown state and a repeated hold are each reported (negative controls);
#   (c) the real file, the overlay's copy, equals the fixture (skipped where the overlay is absent, as in public CI;
#       the queue-doc workflow runs it where it is, and a skip fails that run).
# Not here yet: that the QUEUE.md diagram's arrows and the Words stage entries name exactly these stages. That
# check needs ar-7237 P1's names merged (plan P1, "needs ar-7237 P1 merged"), and is added once they are.
# DOTFILES_PRIVATE names the overlay checkout (default ~/.dotfiles-private, the main checkout, which lacks the file
# until the private PR lands); run it from a worktree with DOTFILES_PRIVATE pointing at the sibling private worktree.
# Each check takes the file as an argument, so a negative control runs it on a planted copy.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/private'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../../.." && pwd)"
  FIXTURE="$REPO_ROOT/tests/fixtures/stages/stages.json"
  PRIVATE="${DOTFILES_PRIVATE:-$HOME/.dotfiles-private}"
  REAL="$PRIVATE/.config/agentctl/stages.json"
}

# check_schema <file> -> each problem, one a line; none when the registry is well formed
check_schema() {
  jq -r '
    (if .version == 1 then empty else "version is not 1" end),
    (if [.states[]?.id] == ["inbox","backlog","queued","running","review","waiting","done"] then empty
      else "states are not inbox backlog queued running review waiting done, in that order" end),
    (.states[]? | select((.label | type) != "string" or (.label | length) == 0) | "state \(.id // "?"): no label"),
    (if ((.points // []) | all(type == "string")) then empty else "points is not a list of strings" end),
    (.stages | if type == "array" and length > 0 then empty else "stages is not a non-empty array" end),
    (.stages[]? | . as $s
      | ["id", "from", "to", "owner", "code", "hold"][]
      | select(($s[.] | type) != "string" or ($s[.] | length) == 0) | "stage \($s.id // "?"): no \(.)"),
    (.stages[]? | select((has("tag") | not) or ((.tag | type) != "string" and .tag != null)) | "stage \(.id // "?"): tag is missing or neither a string nor null"),
    (.stages[]? | select(.from == .to) | "stage \(.id // "?"): from and to are the same"),
    (.stages[]? | select((.ledger.actions // []) | any(type != "string")) | "stage \(.id // "?"): a ledger action is not a string"),
    ((.ledger_other // [])[] | select((.stage | type) != "string" or (.why | type) != "string" or ((.actions // []) | length == 0 or any(type != "string")))
      | "ledger_other \(.stage // "?"): needs a stage, a why and string actions"),
    ((.not_stages // [])[] | select((.id | type) != "string" or (.why | type) != "string") | "not_stages \(.id // "?"): needs an id and a why"),
    (.stages[]? | select((.folds | type) != "array") | "stage \(.id // "?"): folds is not a list"),
    (.stages[]? | select((.ledger.stage | type) != "string" or (.ledger.actions | type) != "array" or (.ledger.actions | length) == 0)
      | "stage \(.id // "?"): ledger needs a stage and a non-empty actions list"),
    ((.states // []) | map(.id)) as $ids | (.points // []) as $pts
    | (.stages[]? | select(([.from, .to] - $ids - $pts | length) > 0) | "stage \(.id // "?"): from or to is no state or point"),
    (.stages | group_by(.id)[] | select(length > 1) | "stage \(.[0].id) is listed twice"),
    (.stages | group_by(.hold)[] | select(length > 1) | "hold \(.[0].hold) is shared by \(map(.id) | join(" and ")): one hold a stage"),
    ([(.stages[]?.ledger, .ledger_other[]?) | .stage as $st | .actions[]? | "\($st) \(.)"] | group_by(.)[] | select(length > 1) | "ledger action \(.[0]) is listed twice")' "$1"
}

@test "the fixture is well formed: seven states in order, each stage with its fields, one hold a stage" {
  run check_schema "$FIXTURE"
  assert_output ''
}

@test "the fixture names the four arrows of the work flow, in order" {
  run jq -r '[.stages[].id] | join(" ")' "$FIXTURE"
  assert_output 'intake promote dispatch land'
}

@test "negative control: a planted extra stage with no owner, over an unknown state, sharing a hold is reported" {
  jq '.stages += [{"id": "planted", "from": "nowhere", "to": "done", "code": "x", "hold": "dispatch", "folds": [], "tag": null,
      "ledger": {"stage": "land", "actions": ["merged"]}}]' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'stage planted: no owner'
  assert_output --partial 'stage planted: from or to is no state or point'
  assert_output --partial 'hold dispatch is shared by dispatch and planted'
  assert_output --partial 'ledger action land merged is listed twice'
}

@test "negative control: a stage with no tag key, a non-string action and a not_stages row with no why are reported" {
  jq '.stages[1] |= del(.tag) | .stages[2].ledger.actions += [7] | .not_stages += [{"id": "x"}]' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'stage promote: tag is missing'
  assert_output --partial 'stage dispatch: a ledger action is not a string'
  assert_output --partial 'not_stages x: needs an id and a why'
}

@test "negative control: a stage listed twice and a state out of order are reported" {
  jq '.stages += [.stages[0]] | .states |= ([.[1], .[0]] + .[2:])' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'stage intake is listed twice'
  assert_output --partial 'states are not'
}

@test "the real registry (the private overlay's copy) is well formed and equals the fixture" {
  has_private || skip "private: $PRIVATE is not a checkout, stages.json unchecked"
  [ -f "$REAL" ] || fail "no $REAL: the overlay must carry the registry the tools read"
  run check_schema "$REAL"
  assert_output ''
  run diff <(jq -S . "$FIXTURE") <(jq -S . "$REAL")
  assert_success
}
