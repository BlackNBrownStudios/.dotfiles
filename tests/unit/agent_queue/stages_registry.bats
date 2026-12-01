#!/usr/bin/env bats
# stages.json (plan lib-caller-sh-69-caller-hand-breezy-prism P1, ar-7245): the one list of the work flow's
# states and stages, the private overlay's ~/.config/agentctl/stages.json. Code reads it from P2 on; CI reads this
# public fixture, tests/fixtures/stages/stages.json, as its copy. This file pins:
#   (a) the table is well formed: version, the seven states in order, and a stage's fields, hold and ledger names;
#   (b) a planted extra stage, a stage over an unknown state and a repeated hold are each reported (negative controls);
#   (c) the real file, the overlay's copy, equals the fixture (skipped where the overlay is absent, as in public CI;
#       the queue-doc workflow runs it where it is, and a skip fails that run).
#   (d) the docs name exactly these stages (plan P1b, ar-7255): the arrows of QUEUE.md's flow diagram, and in
#       ARCHITECTURE.md "Words" both the diagram's arrows and the entries that open "the arrow from" (ar-7237's names),
#       with a planted extra stage as the negative control. Read from the overlay, so skipped like (c).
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
  QUEUE_MD="$PRIVATE/.config/agentctl/QUEUE.md"
  ARCH_MD="$PRIVATE/.config/agentctl/ARCHITECTURE.md"
}

# fenced <heading> <file> -> the lines inside the code fences of `## <heading>`, up to the next level-2 heading
fenced() {
  awk -v h="## $1" '$0 == h {s=1; next} s && /^## / {exit} s && /^```/ {f=!f; next} s && f' "$2"
}

# arrows -> each `--<name>-->` on stdin, and each name-shaped word on a line under a line of only `^` marks (the
# diagram's arrows that point up into the line above; other text there is a caption), one a line, sorted
arrows() {
  awk '{ line = $0
         while (match(line, /--[a-z0-9_-]+-->/)) { print substr(line, RSTART + 2, RLENGTH - 5); line = substr(line, RSTART + RLENGTH) }
         if (prev ~ /^[ ^]*\^[ ^]*$/) for (i = 1; i <= NF; i++) if ($i ~ /^[a-z0-9_-]+$/) print $i
         prev = $0 }' | sort
}

# word_stages <file> -> each ARCHITECTURE.md "Words" entry that opens "the arrow from", by its word, sorted
word_stages() {
  awk '$0 == "## Words" {s=1; next} s && /^## / {exit} s' "$1" | sed -nE 's/^- `([a-z0-9_-]+)`: the arrow from .*/\1/p' | sort
}

# have_docs -> fails naming the first of the overlay's registry and two docs that is missing
have_docs() {
  local f
  for f in "$REAL" "$QUEUE_MD" "$ARCH_MD"; do [ -f "$f" ] || fail "no $f: the overlay must carry the registry and the docs that name its stages"; done
}

# check_docs <stages.json> <QUEUE.md> <ARCHITECTURE.md> -> each name one side has and the other lacks, one a line;
# none when the three doc lists each name exactly the registry's stages
check_docs() {
  local want name list
  want=$(jq -r '.stages[].id' "$1" | sort)
  for name in "QUEUE.md flow diagram" "ARCHITECTURE.md Words diagram" "ARCHITECTURE.md Words entries"; do
    case $name in
      QUEUE*) list=$(fenced 'The flow: inbox to ledger' "$2" | arrows) ;;
      *diagram) list=$(fenced Words "$3" | arrows) ;;
      *) list=$(word_stages "$3") ;;
    esac
    comm -23 <(echo "$want") <(grep . <<<"$list") | sed "s/^/$name: no stage /; s/\$/ (stages.json has it)/"
    comm -13 <(echo "$want") <(grep . <<<"$list") | sed "s/^/$name: names /; s/\$/, which stages.json lacks/"
  done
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

@test "the docs name exactly the registry's stages: QUEUE.md's flow arrows, the Words diagram and its arrow entries" {
  has_private || skip "private: $PRIVATE is not a checkout, the docs' stages unchecked"
  have_docs
  run check_docs "$REAL" "$QUEUE_MD" "$ARCH_MD"
  assert_output ''
}

@test "negative control: a planted extra stage, and a planted extra arrow in each doc, are reported" {
  has_private || skip "private: $PRIVATE is not a checkout, the docs' stages unchecked"
  have_docs
  jq '.stages += [{"id": "planted"}]' "$REAL" >"$BATS_TEST_TMPDIR/s.json"
  run check_docs "$BATS_TEST_TMPDIR/s.json" "$QUEUE_MD" "$ARCH_MD"
  assert_output --partial 'QUEUE.md flow diagram: no stage planted (stages.json has it)'
  assert_output --partial 'ARCHITECTURE.md Words diagram: no stage planted (stages.json has it)'
  assert_output --partial 'ARCHITECTURE.md Words entries: no stage planted (stages.json has it)'
  sed 's/--promote-->/--promote--> x --planted-->/' "$QUEUE_MD" >"$BATS_TEST_TMPDIR/q.md"
  sed 's/--land-->/--land--> x --planted-->/' "$ARCH_MD" |
    awk '{print} /^- `land`: the arrow from/ {print "- `planted`: the arrow from x to y."}' >"$BATS_TEST_TMPDIR/a.md"
  run check_docs "$REAL" "$BATS_TEST_TMPDIR/q.md" "$BATS_TEST_TMPDIR/a.md"
  assert_output --partial 'QUEUE.md flow diagram: names planted, which stages.json lacks'
  assert_output --partial 'ARCHITECTURE.md Words diagram: names planted, which stages.json lacks'
  assert_output --partial 'ARCHITECTURE.md Words entries: names planted, which stages.json lacks'
}
