#!/usr/bin/env bats
# flow.json (plans lib-caller-sh-69-caller-hand-breezy-prism P1, ar-7245, and expressive-conjuring-twilight P2,
# ar-7261): the one list of the work flow's states, arrows, loops and exits, the private overlay's
# ~/.config/agentctl/flow.json. Code reads it; CI reads this public fixture, tests/fixtures/flow/flow.json, as
# its copy. This file pins:
#   (a) the table is well formed: version, the seven states in order with a label, a store and a bound; an arrow's
#       fields, hold and ledger names; each loop and exit over states that exist, counted by a ledger stage and
#       action the registry takes; one id across arrows, loops and exits;
#   (b) planted errors are each reported (negative controls): an extra arrow with no owner over an unknown state
#       sharing a hold, a loop over an unknown state, an exit counted by an action no ledger stage takes;
#   (c) the real file, the overlay's copy, equals the fixture, and each state's bound is a key of the overlay's
#       kpi-thresholds (skipped where the overlay is absent, as in public CI; the queue-doc workflow runs it where
#       it is, and a skip fails that run).
#   (d) the docs name exactly these arrows (plan P1b, ar-7255): the arrows of QUEUE.md's flow diagram, and in
#       ARCHITECTURE.md "Words" both the diagram's arrows and the entries that open "the arrow from" (ar-7237's names),
#       with a planted extra arrow as the negative control. Read from the overlay, so skipped like (c).
# DOTFILES_PRIVATE names the overlay checkout (default ~/.dotfiles-private, the main checkout, which lacks the file
# until the private PR lands); run it from a worktree with DOTFILES_PRIVATE pointing at the sibling private worktree.
# Each check takes the file as an argument, so a negative control runs it on a planted copy.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/private'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../../.." && pwd)"
  FIXTURE="$REPO_ROOT/tests/fixtures/flow/flow.json"
  PRIVATE="${DOTFILES_PRIVATE:-$HOME/.dotfiles-private}"
  REAL="$PRIVATE/.config/agentctl/flow.json"
  KPI="$PRIVATE/.config/agentctl/kpi-thresholds"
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

# word_arrows <file> -> each ARCHITECTURE.md "Words" entry that opens "the arrow from", by its word, sorted
word_arrows() {
  awk '$0 == "## Words" {s=1; next} s && /^## / {exit} s' "$1" | sed -nE 's/^- `([a-z0-9_-]+)`: the arrow from .*/\1/p' | sort
}

# have_docs -> fails naming the first of the overlay's registry and two docs that is missing
have_docs() {
  local f
  for f in "$REAL" "$QUEUE_MD" "$ARCH_MD"; do [ -f "$f" ] || fail "no $f: the overlay must carry the registry and the docs that name its arrows"; done
}

# missing_bounds <flow.json> -> each state's bound that the overlay's kpi-thresholds has no key for, one a line
missing_bounds() {
  comm -23 <(jq -r '.states[].bound // empty' "$1" | sort) <(sed -nE 's/^([a-z0-9_]+)=.*/\1/p' "$KPI" | sort)
}

# check_docs <flow.json> <QUEUE.md> <ARCHITECTURE.md> -> each name one side has and the other lacks, one a line;
# none when the three doc lists each name exactly the registry's arrows
check_docs() {
  local want name list
  want=$(jq -r '.arrows[].id' "$1" | sort)
  for name in "QUEUE.md flow diagram" "ARCHITECTURE.md Words diagram" "ARCHITECTURE.md Words entries"; do
    case $name in
      QUEUE*) list=$(fenced 'The flow: inbox to ledger' "$2" | arrows) ;;
      *diagram) list=$(fenced Words "$3" | arrows) ;;
      *) list=$(word_arrows "$3") ;;
    esac
    comm -23 <(echo "$want") <(grep . <<<"$list") | sed "s/^/$name: no arrow /; s/\$/ (flow.json has it)/"
    comm -13 <(echo "$want") <(grep . <<<"$list") | sed "s/^/$name: names /; s/\$/, which flow.json lacks/"
  done
}

# check_schema <file> -> each problem, one a line; none when the registry is well formed
check_schema() {
  jq -r '
    def strs: type == "array" and all(.[]; type == "string" and length > 0);
    def fields($k): (has($k) | not) or ((.[$k] | type) == "object" and all(.[$k][]; strs and length > 0));
    (if .version == 1 then empty else "version is not 1" end),
    (if [.states[]?.id] == ["inbox","backlog","queued","running","review","waiting","done"] then empty
      else "states are not inbox backlog queued running review waiting done, in that order" end),
    (.states[]? | select((.label | type) != "string" or (.label | length) == 0) | "state \(.id // "?"): no label"),
    (.states[]? | select((.store | type) != "string" or (.store | length) == 0) | "state \(.id // "?"): no store"),
    (.states[]? | select((has("bound") | not) or ((.bound | type) != "string" and .bound != null)) | "state \(.id // "?"): bound is missing or neither a string nor null"),
    (if ((.points // []) | all(type == "string")) then empty else "points is not a list of strings" end),
    (.arrows | if type == "array" and length > 0 then empty else "arrows is not a non-empty array" end),
    (.arrows[]? | . as $s
      | ["id", "from", "to", "owner", "code", "hold"][]
      | select(($s[.] | type) != "string" or ($s[.] | length) == 0) | "arrow \($s.id // "?"): no \(.)"),
    (.arrows[]? | select((has("tag") | not) or ((.tag | type) != "string" and .tag != null)) | "arrow \(.id // "?"): tag is missing or neither a string nor null"),
    (.arrows[]? | select(.from == .to) | "arrow \(.id // "?"): from and to are the same"),
    (.arrows[]? | select((.ledger.actions // []) | any(type != "string")) | "arrow \(.id // "?"): a ledger action is not a string"),
    ((.ledger_other // [])[] | select((.stage | type) != "string" or (.why | type) != "string" or ((.actions // []) | length == 0 or any(type != "string")))
      | "ledger_other \(.stage // "?"): needs a stage, a why and string actions"),
    ((.not_arrows // [])[] | select((.id | type) != "string" or (.why | type) != "string") | "not_arrows \(.id // "?"): needs an id and a why"),
    (.arrows[]? | select((.folds | type) != "array") | "arrow \(.id // "?"): folds is not a list"),
    (.arrows[]? | select((.ledger.stage | type) != "string" or (.ledger.actions | type) != "array" or (.ledger.actions | length) == 0)
      | "arrow \(.id // "?"): ledger needs a stage and a non-empty actions list"),
    ((.states // []) | map(.id)) as $ids | (.points // []) as $pts
    | (.arrows[]? | select(([.from, .to] - $ids - $pts | length) > 0) | "arrow \(.id // "?"): from or to is no state or point"),
    (([(.arrows[]?.ledger, .ledger_other[]?) | .stage as $st | .actions[]? | "\($st) \(.)"]) as $takes
    | (((.loops // []) | map(. + {kind: "loop"})) + ((.exits // []) | map(. + {kind: "exit"})))[] | . as $m
      | (["id", "owner"][] | select(($m[.] | type) != "string" or ($m[.] | length) == 0) | "\($m.kind) \($m.id // "?"): no \(.)"),
        (if ($m.from | strs) and ($m.from | length) > 0 then empty else "\($m.kind) \($m.id // "?"): from is not a non-empty list" end),
        (($m.from // []) - $ids - $pts | select(length > 0) | "\($m.kind) \($m.id // "?"): from \(join(" ")) is no state or point"),
        (if $m.kind == "loop" then
           (if ($m.to | strs) and ($m.to | length) > 0 then empty else "loop \($m.id // "?"): to is not a non-empty list" end),
           (($m.to // []) - $ids | select(length > 0) | "loop \($m.id // "?"): to \(join(" ")) is no state"),
           (if $m.causes | strs then empty else "loop \($m.id // "?"): causes is not a list of strings" end)
         elif has("to") then "exit \($m.id // "?"): has a to, but an exit leaves the flow" else empty end),
        (if ($m.ledger.stage | type) == "string" and ($m.ledger.action | type) == "string" then
           (if $takes | index("\($m.ledger.stage) \($m.ledger.action)") then empty
            else "\($m.kind) \($m.id // "?"): ledger \($m.ledger.stage) \($m.ledger.action) is no action the registry takes" end)
         else "\($m.kind) \($m.id // "?"): ledger needs a stage and an action" end),
        (if ($m.ledger // {}) | fields("where") and fields("unless") and ((has("has") | not) or (.has | strs)) then empty
         else "\($m.kind) \($m.id // "?"): ledger where, unless and has must be field lists of strings" end)),
    ([.arrows[]?.id, .loops[]?.id, .exits[]?.id] | group_by(.)[] | select(length > 1) | "id \(.[0]) is listed twice"),
    (.arrows | group_by(.hold)[] | select(length > 1) | "hold \(.[0].hold) is shared by \(map(.id) | join(" and ")): one hold an arrow"),
    ([(.arrows[]?.ledger, .ledger_other[]?) | .stage as $st | .actions[]? | "\($st) \(.)"] | group_by(.)[] | select(length > 1) | "ledger action \(.[0]) is listed twice")' "$1"
}

@test "the fixture is well formed: seven states in order, each arrow with its fields, one hold an arrow, loops and exits counted" {
  run check_schema "$FIXTURE"
  assert_output ''
}

@test "the fixture names the four arrows, seven loops and six exits of the work flow, in order" {
  run jq -r '[.arrows[].id] | join(" ")' "$FIXTURE"
  assert_output 'intake promote dispatch land'
  run jq -r '[.loops[].id] | join(" ")' "$FIXTURE"
  assert_output 'requeue back-to-queue ask resume reopen follow-up return'
  run jq -r '[.exits[].id] | join(" ")' "$FIXTURE"
  assert_output 'dropped dup refused capped to-sheet cancelled'
}

@test "negative control: a planted extra arrow with no owner, over an unknown state, sharing a hold is reported" {
  jq '.arrows += [{"id": "planted", "from": "nowhere", "to": "done", "code": "x", "hold": "dispatch", "folds": [], "tag": null,
      "ledger": {"stage": "land", "actions": ["merged"]}}]' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'arrow planted: no owner'
  assert_output --partial 'arrow planted: from or to is no state or point'
  assert_output --partial 'hold dispatch is shared by dispatch and planted'
  assert_output --partial 'ledger action land merged is listed twice'
}

@test "negative control: an arrow with no tag key, a non-string action, a not_arrows row with no why, a state with no store are reported" {
  jq '.arrows[1] |= del(.tag) | .arrows[2].ledger.actions += [7] | .not_arrows += [{"id": "x"}] | .states[2] |= del(.store)' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'arrow promote: tag is missing'
  assert_output --partial 'arrow dispatch: a ledger action is not a string'
  assert_output --partial 'not_arrows x: needs an id and a why'
  assert_output --partial 'state queued: no store'
}

@test "negative control: an arrow listed twice and a state out of order are reported" {
  jq '.arrows += [.arrows[0]] | .states |= ([.[1], .[0]] + .[2:])' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'id intake is listed twice'
  assert_output --partial 'states are not'
}

@test "negative control: a loop over an unknown state and an exit counted by an action no ledger stage takes are reported" {
  jq '.loops += [{"id": "planted", "from": ["running"], "to": ["limbo"], "owner": "x", "causes": [],
        "ledger": {"stage": "queue", "action": "item-moved", "where": {"why": ["running -> limbo"]}}}]
      | .exits += [{"id": "vanished", "from": ["inbox"], "owner": "x", "ledger": {"stage": "intake", "action": "vanished"}}]' \
    "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'loop planted: to limbo is no state'
  assert_output --partial 'exit vanished: ledger intake vanished is no action the registry takes'
}

@test "negative control: an exit with a to, a loop sharing an exit's id and a where that is no field list are reported" {
  jq '.exits[0].to = ["backlog"] | .loops[0].id = "dup" | .loops[1].ledger.where = {"why": "review -> queued"}' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'exit dropped: has a to, but an exit leaves the flow'
  assert_output --partial 'id dup is listed twice'
  assert_output --partial 'loop back-to-queue: ledger where, unless and has must be field lists of strings'
}

@test "the real registry (the private overlay's copy) is well formed, equals the fixture, and its bounds are kpi keys" {
  has_private || skip "private: $PRIVATE is not a checkout, flow.json unchecked"
  [ -f "$REAL" ] || fail "no $REAL: the overlay must carry the registry the tools read"
  run check_schema "$REAL"
  assert_output ''
  run diff <(jq -S . "$FIXTURE") <(jq -S . "$REAL")
  assert_success
  run missing_bounds "$REAL"
  assert_output ''
}

@test "negative control: a planted bound that kpi-thresholds lacks is reported" {
  has_private || skip "private: $PRIVATE is not a checkout, flow.json unchecked"
  jq '.states[0].bound = "step_age_p90_planted_max"' "$REAL" >"$BATS_TEST_TMPDIR/b.json"
  run missing_bounds "$BATS_TEST_TMPDIR/b.json"
  assert_output 'step_age_p90_planted_max'
}

@test "the docs name exactly the registry's arrows: QUEUE.md's flow arrows, the Words diagram and its arrow entries" {
  has_private || skip "private: $PRIVATE is not a checkout, the docs' arrows unchecked"
  have_docs
  run check_docs "$REAL" "$QUEUE_MD" "$ARCH_MD"
  assert_output ''
}

@test "negative control: a planted extra arrow, and a planted extra arrow in each doc, are reported" {
  has_private || skip "private: $PRIVATE is not a checkout, the docs' arrows unchecked"
  have_docs
  jq '.arrows += [{"id": "planted"}]' "$REAL" >"$BATS_TEST_TMPDIR/s.json"
  run check_docs "$BATS_TEST_TMPDIR/s.json" "$QUEUE_MD" "$ARCH_MD"
  assert_output --partial 'QUEUE.md flow diagram: no arrow planted (flow.json has it)'
  assert_output --partial 'ARCHITECTURE.md Words diagram: no arrow planted (flow.json has it)'
  assert_output --partial 'ARCHITECTURE.md Words entries: no arrow planted (flow.json has it)'
  sed 's/--promote-->/--promote--> x --planted-->/' "$QUEUE_MD" >"$BATS_TEST_TMPDIR/q.md"
  sed 's/--land-->/--land--> x --planted-->/' "$ARCH_MD" |
    awk '{print} /^- `land`: the arrow from/ {print "- `planted`: the arrow from x to y."}' >"$BATS_TEST_TMPDIR/a.md"
  run check_docs "$REAL" "$BATS_TEST_TMPDIR/q.md" "$BATS_TEST_TMPDIR/a.md"
  assert_output --partial 'QUEUE.md flow diagram: names planted, which flow.json lacks'
  assert_output --partial 'ARCHITECTURE.md Words diagram: names planted, which flow.json lacks'
  assert_output --partial 'ARCHITECTURE.md Words entries: names planted, which flow.json lacks'
}
