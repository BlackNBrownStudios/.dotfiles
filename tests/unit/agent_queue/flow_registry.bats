#!/usr/bin/env bats
# flow.json (plans lib-caller-sh-69-caller-hand-breezy-prism P1, ar-7245, and expressive-conjuring-twilight P2,
# ar-7261): the one list of the work flow's states, arrows, loops and exits, the private overlay's
# ~/.config/agentctl/flow.json. Code reads it; CI reads this public fixture, tests/fixtures/flow/flow.json, as
# its copy. This file pins:
#   (a) the table is well formed: version, the seven states in order with a label, a chip, a store and a bound; an arrow's
#       fields, hold and ledger names; each loop and exit over states that exist, counted by a ledger stage and
#       action the registry takes; one id across arrows, loops and exits;
#   (b) planted errors are each reported (negative controls): an extra arrow with no owner over an unknown state
#       sharing a hold, a loop over an unknown state, an exit counted by an action no ledger stage takes;
#   (c) the real file, the overlay's copy, equals the fixture, and each state's bound is a key of the overlay's
#       kpi-thresholds (skipped where the overlay is absent, as in public CI; the queue-doc workflow runs it where
#       it is, and a skip fails that run).
#   (d) the docs name exactly the registry's arrows, loops and exits (plans P1b, ar-7255, and expressive-conjuring-twilight
#       P6, ar-7265): ARCHITECTURE.md "Words" is the one picture, so its diagram names each arrow, and its entries that open
#       "the arrow from", "the loop from" and "the exit from" name each arrow, loop and exit (ar-7237's names); QUEUE.md
#       holds no copy. A planted extra of each kind is the negative control. Read from the overlay, so skipped like (c).
#   (e) each state and arrow points at its one home (plan can-we-do-a-frolicking-mitten P2, ar-7719): a `doc` that is a
#       heading of a file in either repo, a `table` and `actions` in their shapes (hub-core flow/tests.rs holds each table to
#       a layout.rs section and each action to an action_table row), a state's `switch` that is no arrow's tag, no `switch`
#       on an arrow (its hold is its switch), an arrow's `passes` a sentence when set (P6, ar-7723), a state's or arrow's `question` a sentence when set, and each loop's and
#       exit's `governed_by` naming an arrow or null. Planted
#       errors of each kind are the negative controls; the doc headings are read from the overlay, so skipped like (c).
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

# word_entries <kind> <file> -> each ARCHITECTURE.md "Words" entry that opens "the <kind> from" (arrow, loop or exit),
# by its word, sorted
word_entries() {
  awk '$0 == "## Words" {s=1; next} s && /^## / {exit} s' "$2" | sed -nE "s/^- \`([a-z0-9_-]+)\`: the $1 from .*/\\1/p" | sort
}

# have_docs -> fails naming the first of the overlay's registry and ARCHITECTURE.md that is missing
have_docs() {
  local f
  for f in "$REAL" "$ARCH_MD"; do [ -f "$f" ] || fail "no $f: the overlay must carry the registry and the doc that names its arrows, loops and exits"; done
}

# missing_bounds <flow.json> -> each state's bound that the overlay's kpi-thresholds has no key for, one a line
missing_bounds() {
  comm -23 <(jq -r '.states[].bound // empty' "$1" | sort) <(sed -nE 's/^([a-z0-9_]+)=.*/\1/p' "$KPI" | sort)
}

# heading_anchors <file.md> -> each heading's anchor, GitHub's way (trailing space trimmed, lowercased, punctuation but -
# and _ dropped, each space a -), one a line; a line in a ``` or ~~~ fence is no heading. A repeated heading's -1 suffix is
# not made, so a doc must point at the first of two equal headings
heading_anchors() {
  awk '/^(```|~~~)/ {f = !f; next} !f && /^#+ / {sub(/^#+ +/, ""); sub(/[ \t]+$/, ""); print tolower($0)}' "$1" |
    sed -E 's/[^a-z0-9 _-]//g; s/ /-/g'
}

# check_doc_homes <flow.json> -> each state or arrow whose `doc` is no file of either repo or names no heading of it, one
# a line; none when every step's doc is a heading that exists
check_doc_homes() {
  local kind id doc path file root
  while IFS=$'\t' read -r kind id doc; do
    path=${doc#\~/}
    path=${path%%#*}
    file=""
    for root in "$REPO_ROOT" "$PRIVATE"; do
      [ -f "$root/$path" ] && { file="$root/$path"; break; }
    done
    [ -n "$file" ] || { echo "$kind $id: doc $doc is no file of either repo"; continue; }
    heading_anchors "$file" | grep -qxF -- "${doc##*#}" || echo "$kind $id: doc $doc names no heading of $path"
  done < <(jq -r '(.states[] | ["state", .id, .doc // ""]), (.arrows[] | ["arrow", .id, .doc // ""]) | @tsv' "$1")
}

# check_docs <flow.json> <ARCHITECTURE.md> -> each name one side has and the other lacks, one a line; none when
# Words names exactly the registry's arrows (diagram and entries), loops and exits
check_docs() {
  local want name list
  for name in "arrow diagram" "arrow entries" "loop entries" "exit entries"; do
    case $name in
      "arrow diagram") want=$(jq -r '.arrows[].id' "$1" | sort); list=$(fenced Words "$2" | arrows) ;;
      "arrow entries") want=$(jq -r '.arrows[].id' "$1" | sort); list=$(word_entries arrow "$2") ;;
      "loop entries") want=$(jq -r '.loops[].id' "$1" | sort); list=$(word_entries loop "$2") ;;
      *) want=$(jq -r '.exits[].id' "$1" | sort); list=$(word_entries exit "$2") ;;
    esac
    comm -23 <(echo "$want") <(grep . <<<"$list") | sed "s/^/ARCHITECTURE.md Words $name: no /; s/\$/ (flow.json has it)/"
    comm -13 <(echo "$want") <(grep . <<<"$list") | sed "s/^/ARCHITECTURE.md Words $name: names /; s/\$/, which flow.json lacks/"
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
    (.states[]? | select(.id != "waiting" and ((.chip | type) != "string" or (.chip | length) == 0)) | "state \(.id // "?"): no chip"),
    (.states[]? | select(.id == "waiting" and has("chip")) | "state waiting: has a chip, but waiting is Needs, not a stage of the chain"),
    (.states[]? | select((.store | type) != "string" or (.store | length) == 0) | "state \(.id // "?"): no store"),
    (.states[]? | select((has("bound") | not) or ((.bound | type) != "string" and .bound != null)) | "state \(.id // "?"): bound is missing or neither a string nor null"),
    (if ((.points // []) | all(type == "string")) then empty else "points is not a list of strings" end),
    (.arrows | if type == "array" and length > 0 then empty else "arrows is not a non-empty array" end),
    (.arrows[]? | . as $s
      | ["id", "from", "to", "owner", "code"][]
      | select(($s[.] | type) != "string" or ($s[.] | length) == 0) | "arrow \($s.id // "?"): no \(.)"),
    (.arrows[]? | select(has("hold") and ((.hold | type) != "string" or (.hold | length) == 0)) | "arrow \(.id // "?"): hold is not a resource name (leave the key out for an arrow with no switch)"),
    (.arrows[]? | select((has("tag") | not) or ((.tag | type) != "string" and .tag != null)) | "arrow \(.id // "?"): tag is missing or neither a string nor null"),
    (.arrows[]? | select(.from == .to) | "arrow \(.id // "?"): from and to are the same"),
    (.arrows[]? | select((.ledger.actions // []) | any(type != "string")) | "arrow \(.id // "?"): a ledger action is not a string"),
    ((.ledger_other // [])[] | select((.stage | type) != "string" or (.why | type) != "string" or ((.actions // []) | length == 0 or any(type != "string")))
      | "ledger_other \(.stage // "?"): needs a stage, a why and string actions"),
    ((.not_arrows // [])[] | select((.id | type) != "string" or (.why | type) != "string") | "not_arrows \(.id // "?"): needs an id and a why"),
    (.arrows[]? | select((.folds | type) != "array") | "arrow \(.id // "?"): folds is not a list"),
    ((((.states // []) | map(. + {kind: "state"})) + (if (.arrows | type) == "array" then .arrows | map(. + {kind: "arrow"}) else [] end))[] | . as $s
      | (if ($s.doc | type) == "string" and ($s.doc | test("^~/[^#]+#[a-z0-9_-]+$")) then empty else "\($s.kind) \($s.id // "?"): doc is not ~/<path>#<anchor>" end),
        (if ($s.table | type) == "string" and ($s.table | test("^[a-z0-9-]+/[a-z0-9-]+$")) then empty else "\($s.kind) \($s.id // "?"): table is not <tab>/<section>" end),
        (if ($s.actions | type) == "array" and all($s.actions[]; type == "string" and length > 0) then empty else "\($s.kind) \($s.id // "?"): actions is not a list of action ids" end)),
    ([.arrows[]?.tag | strings] as $tags
      | (.states[]? | select((has("switch") | not) or (.switch != null and ((.switch | type) != "string" or (.switch | test("^#[a-z0-9-]+/[a-z0-9/-]+$") | not))))
          | "state \(.id // "?"): switch is missing or neither a page tag (#<word>/<word>) nor null"),
        (.states[]? | select((.switch | type) == "string") | . as $st | select($tags | index($st.switch)) | "state \(.id): switch \(.switch) is the tag of an arrow, its one home")),
    (.arrows[]? | select(has("switch")) | "arrow \(.id // "?"): has a switch, but the switch of an arrow is its hold"),
    (.arrows[]? | select(has("passes") and ((.passes | type) != "string" or (.passes | length) == 0))
      | "arrow \(.id // "?"): passes is not a sentence"),
    ((.states[]? | {kind: "state", s: .}), (.arrows[]? | {kind: "arrow", s: .})
      | select(.s | has("question") and ((.question | type) != "string" or (.question | length) == 0))
      | "\(.kind) \(.s.id // "?"): question is not a sentence"),
    ([.arrows[]?.id] as $aids | (((.loops // []) | map(. + {kind: "loop"})) + ((.exits // []) | map(. + {kind: "exit"})))[] | . as $m
      | select(($m | has("governed_by") | not) or ($m.governed_by != null and (($m.governed_by | type) != "string" or ($aids | index($m.governed_by) | not))))
      | "\($m.kind) \($m.id // "?"): governed_by is missing or names no arrow"),
    (.arrows[]? | select((.ledger.stage | type) != "string" or (.ledger.actions | type) != "array" or (.ledger.actions | length) == 0)
      | "arrow \(.id // "?"): ledger needs a stage and a non-empty actions list"),
    (.arrows[]? | . as $a | (.ledger.forward // null) as $f
      | (if ($f | type) == "array" and ($f | length) > 0 and all($f[]; type == "object" and (.action | type) == "string"
            and fields("where") and fields("unless") and ((has("has") | not) or (.has | strs))) then empty
         else "arrow \($a.id // "?"): ledger forward needs a non-empty list of actions, each with where, unless and has as field lists" end),
        (($f | if type == "array" then .[] else empty end) | select(type == "object" and (.action | type) == "string") | . as $m | select(($a.ledger.actions // []) | index($m.action) | not)
          | "arrow \($a.id // "?"): forward \(.action) is no action of its ledger"),
        (if ($a.ledger.distinct == null) or ($a.ledger.distinct | type) == "string" then empty else "arrow \($a.id // "?"): ledger distinct is not a field name" end)),
    ((.states // []) | map(.id)) as $ids | (.points // []) as $pts
    | (.arrows[]? | select(([.from, .to] - $ids - $pts | length) > 0) | "arrow \(.id // "?"): from or to is no state or point"),
    (([(.arrows[]?.ledger, .ledger_other[]?) | .stage as $st | .actions[]? | "\($st) \(.)"]) as $takes
    | (((.loops // []) | map(. + {kind: "loop"})) + ((.exits // []) | map(. + {kind: "exit"})))[] | . as $m
      | (["id", "owner"][] | select(($m[.] | type) != "string" or ($m[.] | length) == 0) | "\($m.kind) \($m.id // "?"): no \(.)"),
        (if ($m.from | strs) and ($m.from | length) > 0 then empty else "\($m.kind) \($m.id // "?"): from is not a non-empty list" end),
        (($m.from // []) - $ids - $pts | select(length > 0) | "\($m.kind) \($m.id // "?"): from \(join(" ")) is no state or point"),
        (if $m.kind == "loop" then
           (if ($m.to | strs) and ($m.to | length) > 0 then empty else "loop \($m.id // "?"): to is not a non-empty list" end),
           (($m.to // []) - $ids | select(length > 0) | "loop \($m.id // "?"): to \(join(" ")) is no state")
         elif has("to") then "exit \($m.id // "?"): has a to, but an exit leaves the flow" else empty end),
        (if ($m.ledger.stage | type) == "string" and ($m.ledger.action | type) == "string" then
           (if $takes | index("\($m.ledger.stage) \($m.ledger.action)") then empty
            else "\($m.kind) \($m.id // "?"): ledger \($m.ledger.stage) \($m.ledger.action) is no action the registry takes" end)
         else "\($m.kind) \($m.id // "?"): ledger needs a stage and an action" end),
        (if ($m.ledger // {}) | fields("where") and fields("unless") and ((has("has") | not) or (.has | strs)) then empty
         else "\($m.kind) \($m.id // "?"): ledger where, unless and has must be field lists of strings" end)),
    ([.arrows[]?.id, .loops[]?.id, .exits[]?.id] | group_by(.)[] | select(length > 1) | "id \(.[0]) is listed twice"),
    ([.arrows[] | select(has("hold"))] | group_by(.hold)[] | select(length > 1) | "hold \(.[0].hold) is shared by \(map(.id) | join(" and ")): one hold an arrow"),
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

@test "negative control: an arrow with no forward list, a forward action its ledger does not take, a distinct that is no name are reported" {
  jq '.arrows[0].ledger |= del(.forward) | .arrows[1].ledger.forward += [{"action": "vanished"}] | .arrows[2].ledger.distinct = 7
      | .arrows[3].ledger.forward[0].where = {"lane": "agent"}' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'arrow intake: ledger forward needs a non-empty list of actions'
  assert_output --partial 'arrow promote: forward vanished is no action of its ledger'
  assert_output --partial 'arrow dispatch: ledger distinct is not a field name'
  assert_output --partial 'arrow land: ledger forward needs a non-empty list of actions'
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
  jq '.loops += [{"id": "planted", "from": ["running"], "to": ["limbo"], "owner": "x",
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

@test "an arrow with no hold has no switch and is well formed; an empty or non-string hold is reported" {
  run jq -r '.arrows[] | select(has("hold") | not) | .id' "$FIXTURE"
  assert_output 'intake'
  jq '.arrows[1].hold = ""' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'arrow promote: hold is not a resource name'
  jq '.arrows[1].hold = 7' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'arrow promote: hold is not a resource name'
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

@test "negative control: a state with no chip, and a chip on waiting, are reported" {
  jq '.states[0] |= del(.chip) | .states[5].chip = "W"' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'state inbox: no chip'
  assert_output --partial 'state waiting: has a chip'
}

@test "negative control: a step with no doc, a table and actions out of shape, a state switch on an arrow tag, an arrow switch, a bad governed_by, an empty passes or question are reported" {
  jq '.states[0] |= del(.doc) | .states[1].table = "candidates" | .arrows[0].actions = "hold-set" | .states[2].switch = "#dispatch/off"
      | .states[3].switch = "off" | .arrows[1].switch = "promote" | .loops[0].governed_by = "nowhere" | .exits[0] |= del(.governed_by)
      | .arrows[0].passes = "" | .arrows[2].passes = ["x"] | .states[0].question = "" | .arrows[2].question = 3' \
    "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'state inbox: doc is not ~/<path>#<anchor>'
  assert_output --partial 'state backlog: table is not <tab>/<section>'
  assert_output --partial 'arrow intake: actions is not a list of action ids'
  assert_output --partial 'state queued: switch #dispatch/off is the tag of an arrow, its one home'
  assert_output --partial 'state running: switch is missing or neither a page tag'
  assert_output --partial 'arrow promote: has a switch, but the switch of an arrow is its hold'
  assert_output --partial 'loop requeue: governed_by is missing or names no arrow'
  assert_output --partial 'exit dropped: governed_by is missing or names no arrow'
  assert_output --partial 'arrow intake: passes is not a sentence'
  assert_output --partial 'arrow dispatch: passes is not a sentence'
  refute_output --partial 'arrow promote: passes'
  assert_output --partial 'state inbox: question is not a sentence'
  assert_output --partial 'arrow dispatch: question is not a sentence'
  refute_output --partial 'state backlog: question'
}

@test "each step's doc is a heading of a file in either repo: the public one resolves here, every one with the overlay" {
  run check_doc_homes "$FIXTURE"
  refute_output --partial 'arrow dispatch:'
  has_private || skip "private: $PRIVATE is not a checkout, the overlay's doc headings unchecked"
  run check_doc_homes "$REAL"
  assert_output ''
}

@test "negative control: a doc in no file of either repo, and a doc anchor that is no heading, are reported" {
  jq '.arrows[0].doc = "~/no/such/file.md#x" | .arrows[2].doc = "~/.local/src/fleet-dispatch/docs/contract.md#no-such-heading"' \
    "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_doc_homes "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'arrow intake: doc ~/no/such/file.md#x is no file of either repo'
  assert_output --partial 'arrow dispatch: doc ~/.local/src/fleet-dispatch/docs/contract.md#no-such-heading names no heading of .local/src/fleet-dispatch/docs/contract.md'
}

@test "negative control: a planted bound that kpi-thresholds lacks is reported" {
  has_private || skip "private: $PRIVATE is not a checkout, flow.json unchecked"
  jq '.states[0].bound = "step_age_p90_planted_max"' "$REAL" >"$BATS_TEST_TMPDIR/b.json"
  run missing_bounds "$BATS_TEST_TMPDIR/b.json"
  assert_output 'step_age_p90_planted_max'
}

@test "the docs name exactly the registry's arrows, loops and exits: ARCHITECTURE.md Words, diagram and entries" {
  has_private || skip "private: $PRIVATE is not a checkout, the docs' names unchecked"
  have_docs
  run check_docs "$REAL" "$ARCH_MD"
  assert_output ''
}

@test "negative control: a planted extra arrow, loop and exit in the registry, and in Words, are each reported" {
  has_private || skip "private: $PRIVATE is not a checkout, the docs' names unchecked"
  have_docs
  jq '.arrows += [{"id": "planted-arrow"}] | .loops += [{"id": "planted-loop"}] | .exits += [{"id": "planted-exit"}]' "$REAL" >"$BATS_TEST_TMPDIR/s.json"
  run check_docs "$BATS_TEST_TMPDIR/s.json" "$ARCH_MD"
  assert_output --partial 'ARCHITECTURE.md Words arrow diagram: no planted-arrow (flow.json has it)'
  assert_output --partial 'ARCHITECTURE.md Words arrow entries: no planted-arrow (flow.json has it)'
  assert_output --partial 'ARCHITECTURE.md Words loop entries: no planted-loop (flow.json has it)'
  assert_output --partial 'ARCHITECTURE.md Words exit entries: no planted-exit (flow.json has it)'
  sed 's/--land-->/--land--> x --planted-arrow-->/' "$ARCH_MD" |
    awk '{print} /^- `land`: the arrow from/ {print "- `planted-arrow`: the arrow from x to y."}
         /^- `requeue`: the loop from/ {print "- `planted-loop`: the loop from x to y."}
         /^- `cancelled`: the exit from/ {print "- `planted-exit`: the exit from x."}' >"$BATS_TEST_TMPDIR/a.md"
  run check_docs "$REAL" "$BATS_TEST_TMPDIR/a.md"
  assert_output --partial 'ARCHITECTURE.md Words arrow diagram: names planted-arrow, which flow.json lacks'
  assert_output --partial 'ARCHITECTURE.md Words arrow entries: names planted-arrow, which flow.json lacks'
  assert_output --partial 'ARCHITECTURE.md Words loop entries: names planted-loop, which flow.json lacks'
  assert_output --partial 'ARCHITECTURE.md Words exit entries: names planted-exit, which flow.json lacks'
}
