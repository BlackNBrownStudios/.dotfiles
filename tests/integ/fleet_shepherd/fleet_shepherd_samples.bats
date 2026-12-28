#!/usr/bin/env bats
# fleet-shepherd samples (src/shepherd/): the acting samples besides close: the shared-red owner item, budget, PR park, pace lines, sweep-cancel and ghost-runs.
# fleet-shepherd is the scheduled shepherd's gate; every collaborator is a stub. The setup and stubs every fleet_shepherd_*.bats loads are in fleet_shepherd/common.bash.
# shard-seconds: 59 (share of fleet_shepherd.bats, 227.5 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "due lists an unescalated shared red with no owner item with the escalate call that answers it" {
  # no item could be filed (the add fails), so the red is the human's, as before ar-623
  stub_bin agent-queue '[ "$1" = add ] && { echo "agent-queue: unknown project: x" >&2; exit 2; }; exit 0'
  jq -n '{schema: 1, sessions: [], main: [], shared: [
      {test: "T.A", id: "shared-T_A", reason: "T.A red on 3 branches in 2h: a, b, c", fact: "SHARED T.A @100", escalated: false},
      {test: "T.B", id: "shared-T_B", reason: "T.B red on 3 branches in 2h: a, b, c", fact: "SHARED T.B @100", escalated: true}]}' > "$FLEET_STATE_FILE"
  run "$SH" due
  assert_success
  assert_line 'shared red: T.A red on 3 branches in 2h: a, b, c; then: fleet-sessions escalate shared-T_A "SHARED T.A @100"'
  refute_output --partial T.B
  # the shepherd role answers it, keyed without the call, as every `; then:` line is
  "$SH" check >/dev/null
  run awk -F'\t' '$4 ~ /^shared red/ { print $2 "|" $1 }' "$FLEET_SHEPHERD_DIR/.due"
  assert_output 'shepherd|shared red: T.A red on 3 branches in 2h: a, b, c'
}

# shared_doc <owners-json> [nudged]: one shared red on three branches, test P.Tests.FooTests.Bar("x")
shared_doc() {
  jq -n --argjson o "$1" --argjson n "${2:-false}" '{schema: 1, sessions: [], main: [], shared: [
    {test: "P.Tests.FooTests.Bar(\"x\")", id: "shared-P_Tests", reason: "P.Tests.FooTests.Bar(\"x\") red on 3 branches in 2h: a, b, c",
     fact: "SHARED P.Tests.FooTests.Bar(\"x\") @100", nudged: $n, escalated: false, owners: $o}]}' > "$FLEET_STATE_FILE"
}

@test "check files one owner item per shared red episode, and the pass tells its sessions once instead of paging" {
  # ar-623: before, every branch's session gated again into a shared red alone and the human was paged
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) cat "$HOME/aq.items" 2>/dev/null || true ;;
  add) jq -nc --arg t "${*: -1}" "{project: \"unity-core-playground\", slug: \"shared-red-footests\", priority: \"high\", task: \$t}" > "$HOME/aq.items"   # the item it files is live after
       echo "queued shared-red-footests -> /q/x.md" ;;
esac'
  shared_doc '["sid-1","sid-2"]'
  run checked
  assert_success
  assert_line 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by queue item shared-red-footests; tell sid-1,sid-2: do not gate again on it, merge main once shared-red-footests lands; then: fleet-sessions mark shared-P_Tests "SHARED P.Tests.FooTests.Bar("x") @100"'
  refute_output --partial 'shared red:'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  run grep '^add ' "$HOME/aq.calls"
  assert_output --partial '--project unity-core-playground'
  assert_output --partial '--slug shared-red-FooTests.Bar'
  assert_output --partial 'config/ci/quarantine.txt'
  grep -q 'owned by queue item shared-red-footests' "$FLEET_SHEPHERD_DIR/log.md"
  # the same episode on the next check files nothing more
  "$SH" check >/dev/null
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  # once the pass marks it (nudged), nothing is due; nothing was paged at any point
  shared_doc '["sid-1","sid-2"]' true
  run "$SH" due
  refute_output --partial FooTests
  [ ! -s "$HOME/pages" ] || ! grep -q FooTests "$HOME/pages"
}

@test "a shared red a live item already names is owned by that item, and one with no sessions in it is not due" {
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"
[ "$1" = list ] && printf "%s\n" "{\"project\":\"unity-core-playground\",\"slug\":\"other\",\"task\":\"fix the BarTests class\"}" "{\"project\":\"unity-core-playground\",\"slug\":\"nightly-fix-foo-ucp-9\",\"task\":\"fix FooTests.Bar on the nightly\"}"
exit 0'
  shared_doc '["sid-1"]'
  run checked
  assert_line --partial 'is owned by queue item nightly-fix-foo-ucp-9; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # negative control: no live session in the failing worktrees, so there is no one to tell
  shared_doc '[]'
  run "$SH" due
  refute_output --partial FooTests
}

@test "an item that is no fix item and names only the test's class, or is low priority, is no owner, so check files one that is (ar-2448)" {
  # 2026-11-14: NetProtocolTests went to gate-spread-lumping, a low gate-spread item citing it as evidence
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) printf "%s\n" "{\"project\":\"unity-core-playground\",\"slug\":\"cls-only\",\"task\":\"fix FooTests on the nightly\"}" \
          "{\"project\":\"unity-core-playground\",\"slug\":\"gate-spread\",\"priority\":\"low\",\"task\":\"the watch lumps FooTests.Bar per-branch reds\"}" \
          "{\"project\":\"unity-core-playground\",\"slug\":\"longer\",\"task\":\"fix FooTests.BarBaz\"}" "{\"project\":\"unity-core-playground\",\"slug\":\"full-longer\",\"task\":\"P.Tests.FooTests.BarBaz red\"}" ;;
  add) echo "queued shared-red-footests -> /q/x.md" ;;
esac'
  shared_doc '["sid-1"]'
  run checked
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
}

# shared_round <active-json>: a fresh shared red episode checked against that queue, with no owner on record
shared_round() {
  : > "$FLEET_SHEPHERD_DIR/.shared"; : > "$HOME/aq.calls"
  STUB_ACTIVE="$1" run checked
}

@test "a nightly-fix item naming the class and method apart owns a shared red, so check files nothing new (ar-2523)" {
  # 2026-11-15: nightly-fix-skylinemoves-ucp-1467 named SkylineMovesPlayTests and TheDashFiresOnARoofAndInTheAir apart, and a duplicate was filed
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) printf "%s\n" "$STUB_ACTIVE" ;;
  add) echo "queued shared-red-footests -> /q/x.md" ;;
esac'
  shared_doc '["sid-1"]'
  shared_round '{"project":"unity-core-playground","slug":"nightly-fix-foo-ucp-8","priority":"urgent","task":"fix(test): FooTests, 3 cases red; Bar red solo too"}'
  assert_line --partial 'is owned by queue item nightly-fix-foo-ucp-8; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # negative controls: a nightly-fix item naming the method under another class, and an item not nightly-fix naming both, own nothing
  shared_round '{"project":"unity-core-playground","slug":"nightly-fix-baz-ucp-7","priority":"urgent","task":"fix(test): BazTests, Bar red solo"}'
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  shared_round '{"project":"unity-core-playground","slug":"other","priority":"high","task":"FooTests, Bar red solo"}'
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
}

@test "a test quarantined on main is owned by the fix item filed for its row, else by the row, so check files nothing new (ar-2523)" {
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) printf "%s\n" "$STUB_ACTIVE" ;;
  add) echo "queued shared-red-footests -> /q/x.md" ;;
esac'
  export FLEET_SHEPHERD_QUARANTINE="$HOME/quarantine.json"
  # quarantine <test> <ends> [<lane error>]: main's quarantine as schedules-sync writes it, one entry under row ucp-9
  quarantine() { jq -n --arg t "$1" --arg e "$2" --arg err "${3:-}" '{repos: [{error: (if $err == "" then null else $err end),
    report: {tests: [{test: $t, ends: $e, row: "ucp-9"}]}}]}' > "$FLEET_SHEPHERD_QUARANTINE"; }
  shared_doc '["sid-1"]'
  quarantine 'P.Tests.FooTests.Bar("x")' 2999-01-01
  shared_round '{"project":"unity-core-playground","slug":"fix-foo","type":"fix","priority":"high","task":"fix the foo yard","row":"unity-core-playground:ucp-9"}'
  assert_line --partial 'is owned by queue item fix-foo; tell sid-1'
  # an item for the row that is no fix item is no owner, so the row is, and sessions merge main at once
  shared_round '{"project":"unity-core-playground","slug":"foo-epic","type":"feat","priority":"high","task":"the foo yard","row":"unity-core-playground:ucp-9"}'
  assert_line 'nudge SHARED: P.Tests.FooTests.Bar("x") is quarantined on main under board row ucp-9; tell sid-1: do not gate again on it, merge main to take the quarantine; then: fleet-sessions mark shared-P_Tests "SHARED P.Tests.FooTests.Bar("x") @100"'
  grep -q 'owned by board row ucp-9 (quarantined on main)' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # an entry with no parameters covers every case
  quarantine 'P.Tests.FooTests.Bar' 2999-01-01
  shared_round '{"project":"unity-core-playground","slug":"other","task":"x"}'
  assert_line --partial 'is quarantined on main under board row ucp-9'
  # once its quarantine ends, the row is dropped and an owner is filed
  quarantine 'P.Tests.FooTests.Bar' 2000-01-01
  STUB_ACTIVE='{"project":"unity-core-playground","slug":"other","task":"x"}' run checked
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  grep -q 'no longer owned by board row ucp-9' "$FLEET_SHEPHERD_DIR/log.md"
  # negative controls: another case quarantined, a lane whose read failed, and no quarantine file own nothing
  quarantine 'P.Tests.FooTests.Bar("y")' 2999-01-01
  shared_round '{"project":"unity-core-playground","slug":"other","task":"x"}'
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  quarantine 'P.Tests.FooTests.Bar("x")' 2999-01-01 'quarantine.py report: ModuleNotFoundError'
  shared_round '{"project":"unity-core-playground","slug":"other","task":"x"}'
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  rm "$FLEET_SHEPHERD_QUARANTINE"
  shared_round '{"project":"unity-core-playground","slug":"other","task":"x"}'
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
}

@test "a board-only add leaves a board row that owns the shared red until dispatch starts it, then the item does (P1, #2419)" {
  # since #2419 only the board fills the queue: the shepherd's add exits 5 and prints its board row on stdout, and check logged "could not file an owner"
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) if [ -n "${STUB_ACTIVE:-}" ]; then printf "%s\n" "$STUB_ACTIVE"; else echo "{\"project\":\"unity-core-playground\",\"slug\":\"other\",\"task\":\"x\"}"; fi ;;
  add) echo "agent-queue: only the board fills the queue: an agent or a script files a board row and dispatch pulls it (QUEUE.md \"Admission\")" >&2
       echo "held shared-red-FooTests.Bar -> unity-core-playground:ucp-77"
       exit 5 ;;
esac'
  stub_bin notes '[ "$*" = "board --json" ] || exit 2; cat "$HOME/board.json"'
  echo '{"rows":[{"project":"unity-core-playground","id":"ucp-77"}]}' > "$HOME/board.json"
  shared_doc '["sid-1"]'
  run checked
  assert_success
  assert_line 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by board row ucp-77 on unity-core-playground, which dispatch starts; tell sid-1: do not gate again on it, merge main once it lands; then: fleet-sessions mark shared-P_Tests "SHARED P.Tests.FooTests.Bar("x") @100"'
  refute_output --partial 'shared red:'
  refute grep -q 'could not file an owner' "$FLEET_SHEPHERD_DIR/log.md"
  # the open row keeps the episode: the next check files nothing more
  run checked
  assert_line --partial 'is owned by board row ucp-77 on unity-core-playground'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  # dispatch starts the row: the item made of it owns the episode
  STUB_ACTIVE='{"project":"unity-core-playground","slug":"ucp-77","priority":"high","task":"fix(test): FooTests.Bar red on several branches at once","row":"unity-core-playground:ucp-77"}' run checked
  assert_line --partial 'is owned by queue item ucp-77; tell sid-1'
  grep -q 'owned by queue item ucp-77, started from board row ucp-77 on unity-core-playground' "$FLEET_SHEPHERD_DIR/log.md"
  # negative control: a row that closed with no item is no owner, so one is filed again
  printf '%s\t%s\n' 'SHARED P.Tests.FooTests.Bar("x") @100' board:unity-core-playground:ucp-77 > "$FLEET_SHEPHERD_DIR/.shared"
  echo '{"rows":[]}' > "$HOME/board.json"
  run checked
  grep -q 'no longer owned by board row ucp-77 on unity-core-playground' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 2
}

@test "an add that only reached the outbox owns no shared red, so it is escalated, never told to sessions as a queue item (ar-5878)" {
  # since #4298 a runner's board-only add prints `inboxed <slug> -> inbox`; check read that slug as a live item, and
  # every branch waited on an item that never existed (unity-core-playground-agent-7 STALLED 5h, 2026-12-01)
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) echo "{\"project\":\"unity-core-playground\",\"slug\":\"other\",\"task\":\"x\"}" ;;
  add) echo "agent-queue: only the board fills the queue: an agent or a script files a board row and dispatch pulls it (QUEUE.md \"Admission\")" >&2
       echo "agent-queue: a session'"'"'s follow-up is no board row: it is in the outbox, and inbox-triage files it or joins its twin" >&2
       echo "inboxed shared-red-FooTests.Bar -> inbox"
       exit 5 ;;
esac'
  shared_doc '["sid-1"]'
  run checked
  assert_success
  assert_line 'shared red: P.Tests.FooTests.Bar("x") red on 3 branches in 2h: a, b, c; then: fleet-sessions escalate shared-P_Tests "SHARED P.Tests.FooTests.Bar("x") @100"'
  refute_output --partial 'nudge SHARED'
  refute_output --partial 'owned by queue item'
  [ ! -s "$FLEET_SHEPHERD_DIR/.shared" ]
  grep -q 'could not file an owner for P.Tests.FooTests.Bar("x"): its row went to the outbox, not the queue' "$FLEET_SHEPHERD_DIR/log.md"
  # the next sample still finds no owner: it files to the outbox again and records nothing, until the pass escalates it
  run checked
  assert_line --partial 'shared red: P.Tests.FooTests.Bar("x") red on 3 branches'
  [ ! -s "$FLEET_SHEPHERD_DIR/.shared" ]
}

# class_doc <test>...: one shared red on three branches per test, each with sid-1 in it
class_doc() {
  printf '%s\n' "$@" | jq -Rn '{schema: 1, sessions: [], main: [], shared: [inputs | {test: ., id: ("shared-" + .),
    reason: (. + " red on 3 branches in 2h: a, b, c"), fact: ("SHARED " + . + " @100"), nudged: false, escalated: false, owners: ["sid-1"]}]}' > "$FLEET_STATE_FILE"
}

# class_stubs: a queue whose add is board-only (each add files the next board row, ucp-71, ucp-72, ...) and a
# notes that serves that board and records its row edits
class_stubs() {
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) if [ -n "${STUB_ACTIVE:-}" ]; then printf "%s\n" "$STUB_ACTIVE"; else echo "{\"project\":\"unity-core-playground\",\"slug\":\"other\",\"task\":\"x\"}"; fi ;;
  add) t=""; while [ $# -gt 0 ]; do [ "$1" = --title ] && t="$2"; shift; done
       n=$(( $(grep -c "^add " "$HOME/aq.calls") + 70 ))
       jq --arg id "ucp-$n" --arg t "$t" ".rows += [{project: \"unity-core-playground\", id: \$id, profile: \"bnb\", owner: \"agent\", type: \"fix\", priority: \"high\", text: \$t}]" \
         "$HOME/board.json" > "$HOME/board.tmp" && mv "$HOME/board.tmp" "$HOME/board.json"
       echo "held shared-red -> unity-core-playground:ucp-$n"; exit 5 ;;
esac'
  stub_bin notes 'case "$*" in "board --json") cat "$HOME/board.json" ;; *" edit "*) printf "%s\n" "$*" >> "$HOME/notes.calls" ;; *) exit 2 ;; esac'
  echo '{"rows":[]}' > "$HOME/board.json"
}

@test "two methods of one class red on several branches file one owner, and the second's evidence is appended to it (ar-5285)" {
  # 2026-11-24: DodgeballCourtPlayTests got one item per red method in the same minute (ucp-3390, ucp-3391)
  class_stubs
  class_doc 'P.Tests.FooTests.Bar("x")' 'P.Tests.FooTests.Qux'
  run checked
  assert_success
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by board row ucp-71 on unity-core-playground'
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Qux is owned by board row ucp-71 on unity-core-playground'
  refute_output --partial 'shared red:'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  run cat "$HOME/notes.calls"
  assert_output --partial '--profile bnb ptask unity-core-playground --owner agent edit ucp-71 --detail Also red on several branches at once'
  assert_output --partial 'P.Tests.FooTests.Qux red on 3 branches in 2h: a, b, c'
  grep -q 'appended to board row ucp-71 on unity-core-playground, which owns a red in FooTests' "$FLEET_SHEPHERD_DIR/log.md"
  # the next check keeps both episodes on that row: nothing filed, nothing appended twice
  run checked
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Qux is owned by board row ucp-71'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  run grep -c ' edit ' "$HOME/notes.calls"
  assert_output 1
  # dispatch starts the row: the item made of it, naming only Bar, keeps Qux's episode too
  STUB_ACTIVE='{"project":"unity-core-playground","slug":"ucp-71","type":"fix","state":"running","priority":"high","title":"fix(test): FooTests.Bar red on several branches at once","row":"unity-core-playground:ucp-71"}' run checked
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Qux is owned by queue item ucp-71'
  refute grep -q 'Qux is no longer owned' "$FLEET_SHEPHERD_DIR/log.md"
  # negative control: a method of another class gets its own owner
  class_doc 'P.Tests.FooTests.Bar("x")' 'P.Tests.FooTests.Qux' 'P.Tests.BazTests.Bar'
  STUB_ACTIVE='{"project":"unity-core-playground","slug":"ucp-71","type":"fix","state":"running","priority":"high","title":"fix(test): FooTests.Bar red on several branches at once","row":"unity-core-playground:ucp-71"}' run checked
  assert_line --partial 'nudge SHARED: P.Tests.BazTests.Bar is owned by board row ucp-72 on unity-core-playground'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 2
}

@test "a live fix item or open fix row whose title names the test's class owns a shared red, and gets its evidence (ar-5285)" {
  # 2026-11-23: ShapeCityTiersPlayTests got a shared-red item (ucp-3180) beside its class's running fix item (ucp-3170)
  class_stubs
  echo '{"rows":[{"project":"unity-core-playground","id":"ucp-5","profile":"bnb","owner":"agent","type":"fix","priority":"high","text":"fix(tests): FooTests tier gate fails on main"}]}' > "$HOME/board.json"
  class_doc 'P.Tests.FooTests.Bar("x")'
  # class_round <active-json>: the red checked fresh against that queue
  class_round() { : > "$FLEET_SHEPHERD_DIR/.shared"; : > "$HOME/aq.calls"; : > "$HOME/notes.calls"; STUB_ACTIVE="$1" run checked; }
  # a queued item is edited: its brief and its row get the evidence
  class_round '{"project":"unity-core-playground","slug":"fix-foo","type":"fix","state":"queued","priority":"high","title":"fix(tests): FooTests tier gate fails on main","task":"the gate brief","row":"unity-core-playground:ucp-5"}'
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by queue item fix-foo'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  run grep -A2 '^edit fix-foo the gate brief' "$HOME/aq.calls"
  assert_output --partial 'Also red on several branches at once'
  assert_output --partial 'P.Tests.FooTests.Bar("x") red on 3 branches in 2h: a, b, c'
  # a started item already has its brief: the evidence goes on its row
  class_round '{"project":"unity-core-playground","slug":"fix-foo","type":"fix","state":"running","priority":"high","title":"fix(tests): FooTests tier gate fails on main","task":"the gate brief","row":"unity-core-playground:ucp-5"}'
  assert_line --partial 'is owned by queue item fix-foo'
  refute grep -q '^edit' "$HOME/aq.calls"
  run cat "$HOME/notes.calls"
  assert_output --partial '--owner agent edit ucp-5 --detail Also red on several branches at once'
  # an open fix row no live item works owns it as a row
  class_round '{"project":"unity-core-playground","slug":"other","task":"x"}'
  assert_line --partial 'is owned by board row ucp-5 on unity-core-playground'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # negative controls: a human-lane fix row (shared_fold edits the agent lane), a low fix item, a fix item
  # citing the class only in its brief, an item that is no fix, and one naming a longer class own nothing,
  # so one owner is filed
  echo '{"rows":[{"project":"unity-core-playground","id":"ucp-6","profile":"bnb","owner":"human","type":"fix","priority":"high","text":"fix(tests): FooTests tier gate"}]}' > "$HOME/board.json"
  class_round "$(printf '%s\n' '{"project":"unity-core-playground","slug":"low","type":"fix","state":"queued","priority":"low","title":"fix(tests): FooTests flake"}' \
    '{"project":"unity-core-playground","slug":"brief","type":"fix","state":"queued","priority":"high","title":"fix(ci): PR 9 is red","task":"see FooTests"}' \
    '{"project":"unity-core-playground","slug":"check","type":"check","state":"queued","priority":"high","title":"check(tests): FooTests runs slow"}' \
    '{"project":"unity-core-playground","slug":"longer","type":"fix","state":"queued","priority":"high","title":"fix(tests): FooTestsMore red"}')"
  assert_line --partial 'is owned by board row ucp-71 on unity-core-playground'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  refute grep -q '^edit' "$HOME/aq.calls"
}

@test "an item whose title names a tool, or of another project, owns no shared red by name or class, so one owner is filed (ar-7454)" {
  # 2026-12-03: a NetProtocolTests red went to ucp-4209, "fix(ci): merge-main.sh exit-4 NetProtocolTests run tests
  # nothing", whose title named the class; this queue's own item, naming the test in its brief, matched it too
  class_stubs
  echo '{"rows":[{"project":"unity-core-playground","id":"ucp-5","profile":"bnb","owner":"agent","type":"fix","priority":"high","text":"fix(ci): gate-line.py drops FooTests results"}]}' > "$HOME/board.json"
  class_doc 'P.Tests.FooTests.Bar("x")'
  export STUB_ACTIVE="$(printf '%s\n' \
    '{"project":"unity-core-playground","slug":"tool","type":"fix","state":"queued","priority":"high","title":"fix(ci): merge-main.sh exit-4 FooTests run tests nothing","task":"P.Tests.FooTests.Bar red on 3 branches"}' \
    '{"project":"agent-runtime","slug":"ar-1","type":"fix","state":"queued","priority":"high","title":"fix(fleet-shepherd): FooTests owner","task":"P.Tests.FooTests.Bar went to the wrong owner"}')"
  run checked
  assert_success
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by board row ucp-71 on unity-core-playground'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  refute grep -q '^edit' "$HOME/aq.calls"
  refute grep -q ' edit ucp-5 ' "$HOME/notes.calls"
  # negative control: an item titled by the test's cause, in its project, owns it
  : > "$FLEET_SHEPHERD_DIR/.shared"
  STUB_ACTIVE='{"project":"unity-core-playground","slug":"cause","type":"fix","state":"running","priority":"high","title":"fix(tests): FooTests exit-4 runs nothing","task":"x"}' run checked
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by queue item cause'
}

@test "a red folded into the item that owns its sibling method outright stays there, appended once (ar-5285)" {
  # the item names FooTests.Bar in its brief, not the class in its title: the keep loop must take the
  # sibling route the fold took, or it drops Qux each sample and appends it again
  class_stubs
  echo '{"rows":[{"project":"unity-core-playground","id":"ucp-8","profile":"bnb","owner":"agent","type":"fix","priority":"high","text":"fix(gameplay): court flake"}]}' > "$HOME/board.json"
  export STUB_ACTIVE='{"project":"unity-core-playground","slug":"court","type":"fix","state":"running","priority":"high","title":"fix(gameplay): court flake","task":"red on FooTests.Bar","row":"unity-core-playground:ucp-8"}'
  class_doc 'P.Tests.FooTests.Bar("x")' 'P.Tests.FooTests.Qux'
  run checked
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Bar("x") is owned by queue item court'
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Qux is owned by queue item court'
  run checked
  run checked
  assert_line --partial 'nudge SHARED: P.Tests.FooTests.Qux is owned by queue item court'
  refute grep -q 'Qux is no longer owned' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -c ' edit ucp-8 ' "$HOME/notes.calls"
  assert_output 1
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # negative control: once the item stops naming Bar, it owns neither, and one owner is filed for the class
  STUB_ACTIVE='{"project":"unity-core-playground","slug":"court","type":"fix","state":"running","priority":"high","title":"fix(gameplay): court flake","task":"x","row":"unity-core-playground:ucp-8"}' run checked
  grep -q 'Qux is no longer owned by queue item court' "$FLEET_SHEPHERD_DIR/log.md"
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
}

@test "an owner item that landed, or no longer names the test, is dropped and the episode gets a live owner (ar-2448)" {
  # 2026-11-14: NoFlakePatternCountIsAboveItsBaseline stayed owned by fix-red-trains-2627 after it landed
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) [ -z "${STUB_ACTIVE:-}" ] || printf "%s\n" "$STUB_ACTIVE" ;;
  add) echo "queued shared-red-footests -> /q/x.md" ;;
esac'
  printf '%s\t%s\n' 'SHARED P.Tests.FooTests.Bar("x") @100' fix-red-trains 'SHARED Gone.Test @50' old-item > "$FLEET_SHEPHERD_DIR/.shared"
  shared_doc '["sid-1"]'
  # while it is live and names the test, it keeps the episode and nothing is filed
  STUB_ACTIVE='{"project":"unity-core-playground","slug":"fix-red-trains","priority":"urgent","task":"red on FooTests.Bar"}' run checked
  assert_line --partial 'is owned by queue item fix-red-trains; tell sid-1'
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 0
  # an episode no longer on the document is pruned with it
  run grep -c 'Gone.Test' "$FLEET_SHEPHERD_DIR/.shared"
  assert_output 0
  # it landed: no longer active, so the line names the item check files instead
  STUB_ACTIVE='{"project":"unity-core-playground","slug":"unrelated","task":"x"}' run checked
  assert_line --partial 'is owned by queue item shared-red-footests; tell sid-1'
  refute_output --partial fix-red-trains
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  grep -q 'no longer owned by queue item fix-red-trains' "$FLEET_SHEPHERD_DIR/log.md"
  run cat "$FLEET_SHEPHERD_DIR/.shared"
  assert_output "$(printf '%s\t%s' 'SHARED P.Tests.FooTests.Bar("x") @100' shared-red-footests)"
  # negative controls: a queue that cannot be read, or reads empty, keeps every owner as it is and files nothing
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"'
  "$SH" check >/dev/null || true
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"; exit 1'
  "$SH" check >/dev/null || true
  run grep -c '^add ' "$HOME/aq.calls"
  assert_output 1
  run cat "$FLEET_SHEPHERD_DIR/.shared"
  assert_output "$(printf '%s\t%s' 'SHARED P.Tests.FooTests.Bar("x") @100' shared-red-footests)"
}

@test "an add whose slug is taken by an item that does not own the test files no owner, so the red escalates (ar-2448)" {
  # slugs are cut to 40 characters, so two long test names can share one; a low item is no owner either
  stub_bin agent-queue 'echo "$*" >> "$HOME/aq.calls"
case "$1" in
  list) echo "{\"project\":\"unity-core-playground\",\"slug\":\"shared-red-footests-bar\",\"priority\":\"low\",\"task\":\"P.Tests.FooTests.Bar red\"}" ;;
  add) echo "agent-queue: already in the queue: shared-red-footests-bar" >&2; exit 1 ;;
esac'
  shared_doc '["sid-1"]'
  run checked
  assert_line --partial 'shared red: P.Tests.FooTests.Bar("x") red on 3 branches'
  refute_output --partial 'is owned by'
  [ ! -s "$FLEET_SHEPHERD_DIR/.shared" ]
}

@test "a hold on a CLEAR machine and a HOLD machine with no hold are pace decisions" {
  doc "[]"
  STUB_HOLDS=$'unity\t2026\tme\twhy' run "$SH" due
  assert_line 'pace: hold unity while the machine reads CLEAR'
  STUB_VERDICT=HOLD run "$SH" due
  assert_line 'pace: machine reads HOLD with no hold set'
  STUB_VERDICT=HOLD STUB_HOLDS=$'unity\tx' run "$SH" due
  assert_failure
}

@test "a hold past its until is a pace line whatever the verdict, and only then (ar-6059)" {
  doc "[]"
  STUB_VERDICT=HOLD STUB_HOLDS=$'unity\tx' STUB_EXPIRED=$'critical\t2026\thuman\tlockdown' run "$SH" due
  assert_line 'pace: ended hold critical (past its until); then: agent-hold release each'
  STUB_VERDICT=HOLD STUB_HOLDS=$'unity\tx' run "$SH" due
  refute_output --partial 'ended hold'
}

@test "a host over its busy mark, or an agent host with a unit outside its CPU cap, is a pace line; a fine fleet is none" {
  doc "[]"
  STUB_FLEET='fleet: no host over 90% busy (2 hosts; busiest ws 54%)\ncap: ws 2-15 live on 3 of 3 units\n' run "$SH" due
  assert_failure
  assert_output ''
  STUB_FLEET='fleet: OVER 90% busy: ws, lap (ws 96%, lap 91%; of 2 hosts)\ncap: lap NOT live: 1 of 4 units outside 1-7 (tmux-spawn-b.scope on 0-15)\ncap: ws 2-15 live on 3 of 3 units\n' run "$SH" due
  assert_line 'pace: fleet: OVER 90% busy: ws, lap'
  assert_line 'pace: cap: lap NOT live'
  refute_line --partial 'cap: ws'
  STUB_FLEET='fleet: no host over 90% busy (2 hosts; busiest ws 54%)\ncap: ws NOT deployed: drop-ins hold 2-15, agent_cpus is 2-11 (3 of 3 units outside)\n' run "$SH" due
  assert_line 'pace: cap: ws NOT deployed'
}

@test "a resource hold or a desktop claim on a CLEAR machine is no pace decision; a load hold beside them is (ar-2605)" {
  doc "[]"
  export AGENT_HOLD_DIR="$HOME/.agent/holds"
  stub_bin agent-hold "exec \"$REPO_ROOT/.local/bin/agent-hold\" \"\$@\""
  agent-hold set deskslim-1-ram --by d --kind resource "bad RAM; release after memtest" >/dev/null
  agent-hold claim mac-desktop --by e "store form" >/dev/null
  run "$SH" due
  assert_failure
  refute_output --partial 'pace: hold'
  # a HOLD machine still needs a load hold, whatever resource holds stand
  STUB_VERDICT=HOLD run "$SH" due
  assert_line 'pace: machine reads HOLD with no hold set'
  agent-hold set unity --by c "96 C" >/dev/null
  run "$SH" due
  assert_line 'pace: hold unity while the machine reads CLEAR'
}

@test "a parked session on a CLEAR machine with no hold is a pace line; a park its ledger gives an owner and a held machine are not" {
  doc "[$(prow lab/p:1), $(prow lab/q:1 'dotfiles: q2'), $(prow lab/r:1 'dotfiles: q3'), $(row m PARKED false false '["manual"]')]"
  run "$SH" due
  assert_success
  assert_output 'pace: parked lab/p:1, lab/q:1, lab/r:1 while the machine reads CLEAR with no hold; then: claude-acct unpark each'
  STUB_HOLDS=$'unity\tx' run "$SH" due
  refute_output --partial 'pace: parked'
  STUB_VERDICT=HOLD run "$SH" due
  assert_output 'pace: machine reads HOLD with no hold set'
  # The ledger's why is its owner: fleet-dispatch resumes a preempt, and a budget park waits for the
  # human it paged, so neither is a pace line; a why=park one still is, and so is r with no ledger.
  export CLAUDE_ACCT_PARKED_DIR="$HOME/parked"; mkdir -p "$CLAUDE_ACCT_PARKED_DIR"
  printf 'session=p\ntarget=lab/p:1\nwhy=preempt\n' > "$CLAUDE_ACCT_PARKED_DIR/p"
  printf 'session=q\ntarget=lab/q:1\nwhy=budget\n' > "$CLAUDE_ACCT_PARKED_DIR/q"
  run "$SH" due
  assert_output 'pace: parked lab/r:1 while the machine reads CLEAR with no hold; then: claude-acct unpark each'
  # Negative control: the shepherd's own checkpoint record is not the owner, the ledger is.
  printf 'session=q\ntarget=lab/q:1\nwhy=park\n' > "$CLAUDE_ACCT_PARKED_DIR/q"
  printf 'q2\t1\tparked\n' > "$FLEET_SHEPHERD_DIR/.budget"
  run "$SH" due
  assert_output 'pace: parked lab/q:1, lab/r:1 while the machine reads CLEAR with no hold; then: claude-acct unpark each'
}

sweep_setup() {
  local r i=0
  r="$(for x in "$@"; do read -r e b id k <<<"$x"; runner "slot-$((i += 1))" "$e" "$b" "$id" "${k:-unity}"; done | jq -sc .)"
  export STUB_RUNNERS="$r"
  prom_stub <<'STUB'
prom_q() {
  [ -z "${STUB_PROM_FAIL:-}" ] || return 1
  echo "$1" >> "$HOME/prom.calls"
  local kind=''
  [[ "$1" =~ ci_runner_job\{kind=\"([^\"]+)\"\} ]] && kind="${BASH_REMATCH[1]}"
  jq -c --arg k "$kind" '{status: "success", data: {result: map(select($k == "" or .kind == $k) | {metric})}}' <<<"$STUB_RUNNERS"
}
STUB
  gh_script 'echo "$*" >> "$HOME/gh.calls"; case "$1" in api) printf "%b" "${STUB_JOBS:-}" ;; esac'
  stub_bin fleet-bench 'echo "$*" >> "$HOME/bench.calls"'
}

@test "sweep-cancel cancels a sweep that holds the pool and mostly fails, records it on the finding, and says who to tell" {
  sweep_setup 'workflow_dispatch sweep/frames 42' 'workflow_dispatch sweep/frames 42' 'workflow_dispatch sweep/frames 42' 'pull_request feat/x 7'
  export STUB_JOBS='failure\nfailure\nsuccess\n'
  run "$SH" sweep-cancel 'starved pool:unity @1700000000'
  assert_success
  assert_line 'cancelled https://github.com/o/r/actions/runs/42: held 3 of 4 unity runners, 2 of 3 finished jobs failed'
  assert_line --partial 'tell the session on sweep/frames:'
  run grep -c 'ci_runner_job{kind="unity"}' "$HOME/prom.calls"
  assert_output 1
  run grep -x 'run cancel 42 -R o/r' "$HOME/gh.calls"
  assert_success
  run cat "$HOME/bench.calls"
  assert_output 'respond starved pool:unity @1700000000 shepherd cancelled https://github.com/o/r/actions/runs/42'
  run grep -c 'cancelled sweep run 42 (sweep/frames)' "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
}

@test "sweep-cancel counts a pool's runners by the kind of job they run, never a runner-row pool" {
  # Every slot takes every kind; three run light jobs of sweep run 42, one a light PR job, two
  # unity jobs of sweep run 9.
  sweep_setup 'workflow_dispatch sweep/frames 42 light' 'workflow_dispatch sweep/frames 42 light' \
    'workflow_dispatch sweep/frames 42 light' 'pull_request feat/x 7 light' \
    'workflow_dispatch sweep/shards 9 unity' 'workflow_dispatch sweep/shards 9 unity'
  export STUB_JOBS='failure\nfailure\nsuccess\n'
  run "$SH" sweep-cancel 'starved pool:light @1700000000'
  assert_success
  assert_line 'cancelled https://github.com/o/r/actions/runs/42: held 3 of 4 light runners, 2 of 3 finished jobs failed'
  run grep -x 'run cancel 42 -R o/r' "$HOME/gh.calls"
  assert_success
  # The unity pool is the two unity jobs only, so run 9 holds all of it.
  rm -f "$HOME/gh.calls"
  run "$SH" sweep-cancel 'starved pool:unity @1700000001'
  assert_success
  assert_line 'cancelled https://github.com/o/r/actions/runs/9: held 2 of 2 unity runners, 2 of 3 finished jobs failed'
  run grep -c 'pool=' "$HOME/prom.calls"
  assert_output 0
}

@test "sweep-cancel leaves a sweep whose jobs mostly pass, and one that holds half the pool or less" {
  sweep_setup 'workflow_dispatch sweep/frames 42' 'workflow_dispatch sweep/frames 42' 'workflow_dispatch sweep/frames 42' 'pull_request feat/x 7'
  export STUB_JOBS='failure\nsuccess\n'
  run "$SH" sweep-cancel 'starved pool:unity @1700000000'
  assert_failure 1
  assert_output --partial '1 of 2 finished jobs failed: it stays'
  sweep_setup 'workflow_dispatch sweep/frames 42' 'workflow_dispatch sweep/frames 42' 'pull_request feat/x 7' 'workflow_dispatch feat/y 8'
  rm -f "$HOME/gh.calls"
  run "$SH" sweep-cancel 'starved pool:unity @1700000000'
  assert_failure 1
  assert_output 'sweep-cancel: no sweep run holds most of pool unity'
  [ ! -e "$HOME/gh.calls" ]
  [ ! -e "$HOME/bench.calls" ]
}

@test "sweep-cancel: an unreadable exporter leaves the pool alone, and a fact that is not a starved pool is a usage error" {
  sweep_setup 'workflow_dispatch sweep/frames 42'
  STUB_PROM_FAIL=1 run "$SH" sweep-cancel 'starved pool:unity @1700000000'
  assert_failure 1
  assert_output --partial 'unreadable'
  run "$SH" sweep-cancel 'host-overload host:a @1700000000'
  assert_failure 2
  [ ! -e "$HOME/gh.calls" ]
}

# ghost_setup: the exporter lists runs 1 (a ghost: queued 48h, no job), 2 (queued 1h by GitHub's clock)
# and 3 (queued 48h, one job) as stuck, run 1 under two job names. gh answers a run and its jobs from
# those facts and records every call. STUB_CANCEL_REFUSED refuses /cancel with HTTP 409 (not
# cancellable), STUB_CANCEL_DENIED with 403 and refuses force-cancel too, STUB_FORCE_REFUSED refuses
# force-cancel with HTTP 409 and STUB_FORCE_DENIED with 403, STUB_DELETE_FAILED refuses the run's DELETE
# with 403 "Could not delete the workflow run", STUB_DELETE_ERROR with a plain 403 Forbidden (a token
# fault), STUB_AFTER_FORCE=job gives run 1 a job and =down fails its read once force-cancel was
# called on it, and STUB_GH_DOWN fails every run read.
ghost_setup() {
  prom_stub <<'STUB'
prom_q() {
  [ -z "${STUB_PROM_FAIL:-}" ] || return 1
  echo "$1" >> "$HOME/prom.calls"
  local u='https://github.com/o/r/actions/runs/'
  printf '{"status":"success","data":{"result":[%s]}}' \
    "{\"metric\":{\"url\":\"${u}1\",\"job_name\":\"a\"}},{\"metric\":{\"url\":\"${u}1\",\"job_name\":\"b\"}},{\"metric\":{\"url\":\"${u}2\"}},{\"metric\":{\"url\":\"${u}3\"}}"
}
STUB
  gh_script 'echo "$*" >> "$HOME/gh.calls"
old="$(date -u -d "48 hours ago" +%FT%TZ)" new="$(date -u -d "1 hour ago" +%FT%TZ)"
[ -z "${STUB_GH_DOWN:-}" ] || { echo "gh: HTTP 502" >&2; exit 1; }
after=""
[ -z "${STUB_AFTER_FORCE:-}" ] || ! grep -q "runs/1/force-cancel" "$HOME/gh.calls" || after="$STUB_AFTER_FORCE"
case "$*" in
  "api repos/o/r/actions/runs/1 "*) [ "$after" != down ] || { echo "gh: HTTP 502" >&2; exit 1; }
                                    printf "queued\t%s\n" "$old" ;;
  "api repos/o/r/actions/runs/3 "*) printf "queued\t%s\n" "$old" ;;
  "api repos/o/r/actions/runs/2 "*) printf "queued\t%s\n" "$new" ;;
  "api repos/o/r/actions/runs/1/jobs "*) if [ "$after" = job ]; then echo 1; else echo 0; fi ;;
  "api repos/o/r/actions/runs/2/jobs "*) echo 0 ;;
  "api repos/o/r/actions/runs/3/jobs "*) echo 1 ;;
  *"/cancel") [ -z "${STUB_CANCEL_DENIED:-}" ] || { echo "gh: Forbidden (HTTP 403)" >&2; exit 1; }
              [ -z "${STUB_CANCEL_REFUSED:-}" ] || { echo "gh: Cannot cancel a workflow run that is completed. (HTTP 409)" >&2; exit 1; } ;;
  *"/force-cancel") [ -z "${STUB_FORCE_REFUSED:-}" ] || { echo "gh: Cannot force cancel this run (HTTP 409)" >&2; exit 1; }
                    [ -z "${STUB_FORCE_DENIED:-}" ] || { echo "gh: Forbidden (HTTP 403)" >&2; exit 1; }
                    [ -z "${STUB_CANCEL_DENIED:-}" ] ;;
  "api -X DELETE "*) [ -z "${STUB_DELETE_FAILED:-}" ] || { echo "gh: Could not delete the workflow run (HTTP 403)" >&2; exit 1; }
                     [ -z "${STUB_DELETE_ERROR:-}" ] || { echo "gh: Forbidden (HTTP 403)" >&2; exit 1; } ;;
esac'
}

@test "ghost-runs: a dry run logs the ghost it would cancel, keeps a young run and one with a job, and asks once" {
  ghost_setup
  STUB_CANCEL_REFUSED=1 STUB_FORCE_REFUSED=1 run "$SH" ghost-runs
  assert_success
  assert_line 'ghost-runs: would-cancel https://github.com/o/r/actions/runs/1 (48h)'
  # Negative controls: queued an hour, and queued two days with a job, are no ghosts.
  assert_line 'ghost-runs: kept https://github.com/o/r/actions/runs/2 (queued 1h)'
  assert_line 'ghost-runs: kept https://github.com/o/r/actions/runs/3 (1 jobs)'
  assert_equal "$(grep -c . <<<"$output")" 3
  run grep -c 'stuck="true",forge="github"} >= 86400' "$HOME/prom.calls"
  assert_output 1
  run grep -cE 'cancel|DELETE' "$HOME/gh.calls"
  assert_output 0
  # A verdict is no act: the rundown gets nothing from a dry run.
  [ ! -e "$FLEET_SHEPHERD_DIR/log.md" ] || ! grep -q 'ghost run' "$FLEET_SHEPHERD_DIR/log.md"
  assert_equal "$(cut -f2,3 "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" | sort | tr '\t\n' ' |')" \
    'kept https://github.com/o/r/actions/runs/2|kept https://github.com/o/r/actions/runs/3|would-cancel https://github.com/o/r/actions/runs/1|'
  # Judged runs are not asked about again inside the age.
  rm -f "$HOME/gh.calls"
  run "$SH" ghost-runs
  assert_success
  assert_output ''
  [ ! -e "$HOME/gh.calls" ]
}

@test "ghost-runs: with cancels on, the dry run's ghost is cancelled, force-cancelled when cancel is refused, and kept runs stay" {
  ghost_setup
  run "$SH" ghost-runs
  agent_conf_set shepherd FLEET_SHEPHERD_GHOST_CANCEL 1
  rm -f "$HOME/gh.calls"
  run "$SH" ghost-runs
  assert_success
  assert_output 'ghost-runs: cancelled https://github.com/o/r/actions/runs/1 (48h)'
  run grep -x 'api -X POST repos/o/r/actions/runs/1/cancel' "$HOME/gh.calls"
  assert_success
  run grep -c 'ghost run https://github.com/o/r/actions/runs/1: cancelled, queued 48h with no jobs' "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  run grep -c 'runs/[23]' "$HOME/gh.calls"
  assert_output 0
  # A run cancel refuses gets force-cancel.
  rm -f "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" "$HOME/gh.calls"
  STUB_CANCEL_REFUSED=1 run "$SH" ghost-runs
  assert_line 'ghost-runs: force-cancelled https://github.com/o/r/actions/runs/1 (48h)'
  run grep -x 'api -X POST repos/o/r/actions/runs/1/force-cancel' "$HOME/gh.calls"
  assert_success
  run grep -c 'runs/[23]/.*cancel' "$HOME/gh.calls"
  assert_output 0
  # Negative control: a cancel or force-cancel that works deletes nothing.
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 0
}

@test "ghost-runs: a ghost GitHub refuses both cancels on is read again and deleted; a refused delete is cancel-failed and tried again (ask 44Ljyz)" {
  ghost_setup
  agent_conf_set shepherd FLEET_SHEPHERD_GHOST_CANCEL 1
  export STUB_CANCEL_REFUSED=1 STUB_FORCE_REFUSED=1
  run "$SH" ghost-runs
  assert_success
  assert_line 'ghost-runs: deleted https://github.com/o/r/actions/runs/1 (48h)'
  # cancel, force-cancel, then GitHub's second read of the run and its jobs, then the DELETE.
  assert_equal "$(grep 'runs/1' "$HOME/gh.calls" | sed 's/ --jq.*//' | tr '\n' '|')" \
    'api repos/o/r/actions/runs/1|api repos/o/r/actions/runs/1/jobs|api -X POST repos/o/r/actions/runs/1/cancel|api -X POST repos/o/r/actions/runs/1/force-cancel|api repos/o/r/actions/runs/1|api repos/o/r/actions/runs/1/jobs|api -X DELETE repos/o/r/actions/runs/1|'
  # Only the ghost: a young run and one with a job are never deleted.
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 1
  run grep -cF 'ghost run https://github.com/o/r/actions/runs/1: deleted, queued 48h with no jobs; cancel and force-cancel answered HTTP 409' "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  assert_equal "$(grep runs/1 "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" | cut -f2)" deleted
  # A deleted run is judged: the next run inside the age asks GitHub nothing about it.
  rm -f "$HOME/gh.calls"
  run "$SH" ghost-runs
  assert_output ''
  [ ! -e "$HOME/gh.calls" ]
  # A DELETE GitHub refuses is cancel-failed with its answer, logged once, and tried again each run.
  rm -f "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" "$FLEET_SHEPHERD_DIR/log.md" "$HOME/gh.calls"
  local refused='delete: gh: Forbidden (HTTP 403)'
  STUB_DELETE_ERROR=1 run "$SH" ghost-runs
  assert_line "ghost-runs: cancel-failed https://github.com/o/r/actions/runs/1 (48h; $refused)"
  STUB_DELETE_ERROR=1 run "$SH" ghost-runs
  assert_line "ghost-runs: cancel-failed https://github.com/o/r/actions/runs/1 (48h; $refused)"
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 2
  run grep -cF "ghost run https://github.com/o/r/actions/runs/1: cancel-failed, queued 48h with no jobs ($refused); tried again each run" "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  run "$SH" ghost-runs
  assert_line 'ghost-runs: deleted https://github.com/o/r/actions/runs/1 (48h)'
}

@test "ghost-runs: a delete GitHub answers 403 is undeletable, logged once and not asked about again inside the age (ask VBMlNu: hold)" {
  ghost_setup
  agent_conf_set shepherd FLEET_SHEPHERD_GHOST_CANCEL 1
  export STUB_CANCEL_REFUSED=1 STUB_FORCE_REFUSED=1 STUB_DELETE_FAILED=1
  local refused='delete: gh: Could not delete the workflow run (HTTP 403)'
  run "$SH" ghost-runs
  assert_line "ghost-runs: undeletable https://github.com/o/r/actions/runs/1 (48h; $refused)"
  run grep -cF "ghost run https://github.com/o/r/actions/runs/1: undeletable, queued 48h with no jobs ($refused)" "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  # Judged: the next run inside the age makes no GitHub call about it.
  rm -f "$HOME/gh.calls"
  run "$SH" ghost-runs
  assert_output ''
  [ ! -e "$HOME/gh.calls" ]
  # A day on, it is asked again once, and the rundown line is not repeated.
  local day=$(( $(date +%s) - 25 * 3600 ))
  sed -i "s/^[0-9]*\t/$day\t/" "$FLEET_SHEPHERD_DIR/ghost-runs.tsv"
  run "$SH" ghost-runs
  assert_line "ghost-runs: undeletable https://github.com/o/r/actions/runs/1 (48h; $refused)"
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 1
  run grep -c 'ghost run .*undeletable' "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  # A GitHub that lets the delete through ends it.
  unset STUB_DELETE_FAILED
  sed -i "s/^[0-9]*\t/$(( day - 90000 ))\t/" "$FLEET_SHEPHERD_DIR/ghost-runs.tsv"
  run "$SH" ghost-runs
  assert_line 'ghost-runs: deleted https://github.com/o/r/actions/runs/1 (48h)'
}

@test "ghost-runs: a ghost that takes a job before the delete is kept, and one GitHub stops answering about is asked again; neither is deleted" {
  ghost_setup
  agent_conf_set shepherd FLEET_SHEPHERD_GHOST_CANCEL 1
  export STUB_CANCEL_REFUSED=1 STUB_FORCE_REFUSED=1
  STUB_AFTER_FORCE=job run "$SH" ghost-runs
  assert_success
  assert_line 'ghost-runs: kept https://github.com/o/r/actions/runs/1 (1 jobs)'
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 0
  assert_equal "$(grep runs/1 "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" | cut -f2)" kept
  [ ! -e "$FLEET_SHEPHERD_DIR/log.md" ] || ! grep -q 'ghost run' "$FLEET_SHEPHERD_DIR/log.md"
  # The second read failing judges nothing: no delete, no verdict, asked again next run.
  rm -f "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" "$HOME/gh.calls"
  STUB_AFTER_FORCE=down run "$SH" ghost-runs
  assert_success
  assert_line 'ghost-runs: GitHub did not answer, asked again next run: https://github.com/o/r/actions/runs/1 (run unreadable)'
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 0
  run grep -c 'runs/1' "$FLEET_SHEPHERD_DIR/ghost-runs.tsv"
  assert_output 0
}

@test "ghost-runs: a cancel refused for another reason is cancel-failed, logged once and tried again; GitHub down judges nothing" {
  ghost_setup
  agent_conf_set shepherd FLEET_SHEPHERD_GHOST_CANCEL 1
  export STUB_CANCEL_DENIED=1
  run "$SH" ghost-runs
  # GitHub's refusal is in the verdict line, the ledger and the one log line (ar-244).
  assert_line 'ghost-runs: cancel-failed https://github.com/o/r/actions/runs/1 (48h; gh: Forbidden (HTTP 403))'
  assert_equal "$(cut -f2- "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" | grep runs/1)" \
    "$(printf 'cancel-failed\thttps://github.com/o/r/actions/runs/1\t48h; gh: Forbidden (HTTP 403)')"
  # A 403 is no "not cancellable": force-cancel is for a run that ignores cancel.
  run grep -c 'force-cancel' "$HOME/gh.calls"
  assert_output 0
  run "$SH" ghost-runs
  assert_line 'ghost-runs: cancel-failed https://github.com/o/r/actions/runs/1 (48h; gh: Forbidden (HTTP 403))'
  run grep -c 'ghost run https://github.com/o/r/actions/runs/1: cancel-failed, queued 48h with no jobs (gh: Forbidden (HTTP 403))' "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  # A run cancel calls not cancellable and force-cancel refuses for another reason names the
  # force-cancel answer, and is never deleted: only a 409 on both cancels is.
  unset STUB_CANCEL_DENIED
  rm -f "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" "$FLEET_SHEPHERD_DIR/log.md" "$HOME/gh.calls"
  STUB_CANCEL_REFUSED=1 STUB_FORCE_DENIED=1 run "$SH" ghost-runs
  local refused='force-cancel: gh: Forbidden (HTTP 403)'
  assert_line "ghost-runs: cancel-failed https://github.com/o/r/actions/runs/1 (48h; $refused)"
  assert_equal "$(grep runs/1 "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" | cut -f4)" "48h; $refused"
  run grep -cF "ghost run https://github.com/o/r/actions/runs/1: cancel-failed, queued 48h with no jobs ($refused)" "$FLEET_SHEPHERD_DIR/log.md"
  assert_output 1
  run grep -c 'DELETE' "$HOME/gh.calls"
  assert_output 0
  export STUB_CANCEL_DENIED=1
  # GitHub not answering writes no verdict, and one line names every run asked again.
  rm -f "$FLEET_SHEPHERD_DIR/ghost-runs.tsv"
  STUB_GH_DOWN=1 run "$SH" ghost-runs
  assert_success
  assert_output 'ghost-runs: GitHub did not answer, asked again next run: https://github.com/o/r/actions/runs/1 (run unreadable) https://github.com/o/r/actions/runs/2 (run unreadable) https://github.com/o/r/actions/runs/3 (run unreadable)'
  [ ! -s "$FLEET_SHEPHERD_DIR/ghost-runs.tsv" ]
  # A value that is not 0 or 1 says so and runs dry.
  agent_conf_set shepherd FLEET_SHEPHERD_GHOST_CANCEL yes
  run "$SH" ghost-runs
  assert_line "ghost-runs: runner.shepherd.FLEET_SHEPHERD_GHOST_CANCEL is unreadable (not 0 or 1), so this is a dry run"
  assert_line 'ghost-runs: would-cancel https://github.com/o/r/actions/runs/1 (48h)'
}

@test "ghost-runs: an unreadable exporter judges nothing, and every shepherd run calls it" {
  ghost_setup
  STUB_PROM_FAIL=1 run "$SH" ghost-runs
  assert_failure 1
  assert_output 'ghost-runs: the runner exporter is unreadable, so no run was judged'
  [ ! -e "$HOME/gh.calls" ]
  doc '[]'
  run "$SH" run
  assert_line 'ghost-runs: would-cancel https://github.com/o/r/actions/runs/1 (48h)'
}

# --- session budgets: checkpoints, not walls ---------------------------------------------------
# budget_setup: claude-acct answers cost from STUB_COST and records parks (STUB_PARK_BUSY refuses
# one as mid-turn); agent-queue shows item q1 with STUB_TASK and two earlier sessions.
budget_setup() {
  stub_bin claude-acct 'case "$1" in
  cost) if [ -n "${STUB_COST_FILE-}" ]; then cat "$STUB_COST_FILE"; else printf "%s" "${STUB_COST-}"; fi ;;
  park) shift; echo "$*" >> "$HOME/park.calls"
        [ -z "${STUB_PARK_BUSY:-}" ] || { echo "claude-acct: park: $1: busy mid-turn; park it once the turn ends" >&2; exit 1; } ;;
esac'
  stub_bin agent-queue '[ "$1 $2" = "show q1" ] || exit 1
jq -n --arg t "${STUB_TASK:-a task}" "{slug: \"q1\", task: \$t, sessions: \"s-old1 s-old2\"}"'
}

# brow <bucket>: a queue session row for item q1
brow() { jq -n --arg b "$1" '{target:"lab/w-agent-1:1", bucket:$b, nudged:false, escalated:true, labels:[], session_id:"s-now", dispatch:"dotfiles: q1"}'; }

parks() { cat "$HOME/park.calls" 2>/dev/null | grep -c . || true; }

@test "budget <task text> prints the size and budget of its #size/ tag, and no text fails" {
  run "$SH" budget 'do it #size/l'
  assert_success
  assert_output "l 50"
  run "$SH" budget 'do it #size/large'
  assert_success
  assert_output "unsized 25"
  run "$SH" budget
  assert_failure
}

@test "budget: a WORKING session past its budget carries on, logged once per checkpoint, and is not parked" {
  budget_setup
  doc "[$(brow WORKING)]"
  export STUB_COST='{"s-old1":10,"s-old2":8,"s-now":9,"other":500}'   # $27: 1x of the unsized $25
  run checked
  run checked
  assert_equal "$(grep -c 'budget: lab/w-agent-1:1 (q1 spent \$27, 1x its \$25 unsized budget), still working: carries on to 2x' "$FLEET_SHEPHERD_DIR/log.md")" 1
  assert_equal "$(parks)" 0
  run grep -q 'not taken over' "$HOME/pages"; assert_failure
  export STUB_COST='{"s-now":51}'   # the next checkpoint is news again
  run checked
  grep -q 'q1 spent \$51, 2x its \$25 unsized budget), still working: carries on to 3x' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "budget: a 200 KB cost JSON is read without 'Argument list too long', and its checkpoint fires (ar-9052)" {
  budget_setup
  doc "[$(brow WORKING)]"
  # over the 128 KB single-argument limit, so it reaches jq only as a file (an env var of that size would not exec either)
  jq -n '[range(0; 4500) | {key: "sess-\(.)-\("x" * 30)", value: 1}] + [{key: "s-now", value: 30}] | from_entries' > "$HOME/cost.json"
  [ "$(wc -c < "$HOME/cost.json")" -gt 200000 ]
  export STUB_COST_FILE="$HOME/cost.json"
  run checked
  refute_output --partial 'Argument list too long'
  grep -q 'budget: lab/w-agent-1:1 (q1 spent \$30, 1x its \$25 unsized budget), still working: carries on to 2x' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "budget: a STALLED session at its size budget is parked and paged once; an unpark buys one more budget" {
  budget_setup
  doc "[$(brow STALLED)]"
  export STUB_TASK='feat(x): y #size/s' STUB_COST='{"s-old1":7,"s-now":6}'   # $13 past the s $12
  run checked
  run checked
  assert_equal "$(parks)" 1
  # The park names its owner, so unpark --all and the pace line leave it to the human it pages.
  assert_equal "$(cat "$HOME/park.calls")" 'lab/w-agent-1:1 --why budget'
  grep -q 'budget: parked lab/w-agent-1:1 (q1 spent \$13, 1x its \$12 s budget, STALLED)' "$FLEET_SHEPHERD_DIR/log.md"
  # The title leads with what happened, the tmux target after it (comms-lint item-id, ar-3865).
  assert_equal "$(grep -c 'Session parked at its budget: lab/w-agent-1:1' "$HOME/pages")" 1
  grep -q 'claude-acct unpark lab/w-agent-1:1' "$HOME/pages"
  export STUB_COST='{"s-now":25}'   # resumed and spent a second budget: the next checkpoint parks again
  run checked
  assert_equal "$(parks)" 2
}

@test "budget: WORKING past the last extension parks once its turn ends: one page, retried until it takes" {
  budget_setup
  doc "[$(brow WORKING)]"
  export STUB_COST='{"s-now":80}' STUB_PARK_BUSY=1   # 3x of $25
  run checked
  run checked
  assert_equal "$(parks)" 2
  grep -q 'budget: lab/w-agent-1:1 (q1 spent \$80, 3x its \$25 unsized budget, WORKING) parks once its turn ends' "$FLEET_SHEPHERD_DIR/log.md"
  grep -q 'Session past its budget: lab/w-agent-1:1' "$HOME/pages"
  unset STUB_PARK_BUSY
  run checked
  assert_equal "$(parks)" 3
  grep -q 'budget: parked lab/w-agent-1:1' "$FLEET_SHEPHERD_DIR/log.md"
  assert_equal "$(grep -c . "$HOME/pages")" 1
  run checked
  assert_equal "$(parks)" 3
}

@test "budget: a session waiting on the human is only logged, and an unread cost takes no checkpoint" {
  budget_setup
  doc "[$(brow NEEDS)]"
  export STUB_COST=''
  run checked
  [ ! -e "$FLEET_SHEPHERD_DIR/.budget" ] || [ ! -s "$FLEET_SHEPHERD_DIR/.budget" ]
  export STUB_COST='{"s-now":30}'
  run checked
  assert_equal "$(parks)" 0
  grep -q 'budget: lab/w-agent-1:1 (q1 spent \$30, 1x its \$25 unsized budget), NEEDS: not parked, it is not spending' "$FLEET_SHEPHERD_DIR/log.md"
}

# --- a session waiting on CI or its landing turn parks, never idles (ar-5871) ---------------------
# pr_setup: claude-acct records parks (STUB_PARK_BUSY refuses one as mid-turn); agent-queue shows item q1
# with its PR recorded as open_pr, as agent-land leaves it before the checks.
pr_setup() {
  stub_bin claude-acct 'case "$1" in
  park) shift; echo "$*" >> "$HOME/park.calls"
        [ -z "${STUB_PARK_BUSY:-}" ] || { echo "claude-acct: park: $1: busy mid-turn; park it once the turn ends" >&2; exit 1; } ;;
esac'
  stub_bin agent-queue '[ "$1 $2" = "show q1" ] || exit 1
echo "{\"slug\":\"q1\",\"open_pr\":\"o/r#12\"}"'
}

# prrow [extra json]: a dispatched session quiet 70m (FLEET_IDLE_CLOSE_MIN is 60) with q1's PR 12 open and its checks pending
prrow() { crow 1 WORKING keep "$(jq -c -n --argjson x "${1:-{\}}" \
  '{dispatch:"dotfiles: q1", item:{slug:"q1", is:"own", row:null}, pr:"12", pr_state:"OPEN", ci:"PENDING", idle_min:70} + $x')"; }

@test "pr park: a session quiet past the idle close with its PR open and checks pending is parked why=pr, not typed a close" {
  pr_setup
  doc "[$(prrow)]"
  STUB_PANE="$IDLE" run "$SH" check
  assert_equal "$(cat "$HOME/park.calls")" 'lab/1:1 --why pr --for q1 --pr o/r#12'
  grep -q 'pr park: parked lab/1:1 on o/r#12' "$FLEET_SHEPHERD_DIR/log.md"
  refute_output --partial 'nudge'
  [ ! -s "$HOME/panel.calls" ]
  ! grep -q '^mark ' "$HOME/sessions.calls"
}

@test "pr park: a PR waiting in the landing lane (checks green, wait_min set) is parked on the PR the gate names, not nudged" {
  pr_setup
  doc "[$(prrow '{"ci":"PASS","wait_min":25,"wait_repo":"kblack0610/home-config","wait_pr":"1777"}')]"
  run "$SH" check
  assert_equal "$(cat "$HOME/park.calls")" 'lab/1:1 --why pr --for q1 --pr kblack0610/home-config#1777'
  refute_output --partial 'nudge'
}

@test "pr park: a gate in another repo with no PR named is not joined to the session's own PR number" {
  pr_setup
  doc "[$(prrow '{"ci":"PASS","wait_min":25,"wait_repo":"kblack0610/home-config"}')]"
  run "$SH" check
  assert_equal "$(cat "$HOME/park.calls")" 'lab/1:1 --why pr --for q1 --pr o/r#12'
}

@test "pr park: a quiet session with no open PR, a red PR, a short quiet, an ask or green checks outside the lane is not parked" {
  pr_setup
  doc "[$(prrow '{"pr_state":null,"ci":null}')]";                         run "$SH" check
  doc "[$(prrow '{"pr_state":"MERGED"}')]";                               run "$SH" check
  doc "[$(prrow '{"ci":"FAIL"}')]";                                       run "$SH" check
  doc "[$(prrow '{"ci":"PASS"}')]";                                       run "$SH" check
  doc "[$(prrow '{"idle_min":59}')]";                                     run "$SH" check
  doc "[$(prrow '{"own_asks":1}')]";                                      run "$SH" check
  doc "[$(prrow '{"in_plan_mode":true}')]";                               run "$SH" check
  doc "[$(prrow '{"dispatch":null}')]";                                   run "$SH" check
  doc "[$(prrow '{"labels":["manual"]}')]";                               run "$SH" check
  doc "[$(prrow '{"bucket":"NEEDS"}')]";                                  run "$SH" check
  [ ! -e "$HOME/park.calls" ]
}

@test "pr park: a quiet DONE session with no open PR still takes the existing close path" {
  pr_setup
  doc "[$(crow 1 DONE now '{"dispatch":"dotfiles: q1","item":{"slug":"q1","is":"own","row":null},"pr_state":"MERGED","idle_min":70}')]"
  STUB_PANE="$IDLE" run "$SH" check
  [ ! -e "$HOME/park.calls" ]
  run typed
  assert_output 'send --wait 0 --pane lab/%1 /wind-down auto'
}

@test "pr park: a park refused because its turn is running is retried every sample, logged once, never closed, and takes when the turn ends" {
  pr_setup
  doc "[$(prrow)]"
  export STUB_PARK_BUSY=1
  STUB_PANE="$IDLE" run "$SH" check
  STUB_PANE="$IDLE" run "$SH" check
  assert_equal "$(grep -c . "$HOME/park.calls")" 2
  assert_equal "$(grep -c 'pr park: lab/1:1 waits on o/r#12 (q1) and parks once its turn and background shells end' "$FLEET_SHEPHERD_DIR/log.md")" 1
  [ ! -s "$HOME/panel.calls" ]
  unset STUB_PARK_BUSY
  STUB_PANE="$IDLE" run "$SH" check
  assert_equal "$(grep -c . "$HOME/park.calls")" 3
  grep -q 'pr park: parked lab/1:1 on o/r#12' "$FLEET_SHEPHERD_DIR/log.md"
}

@test "pr park: a refusal that is not a busy turn is logged once and tried again; an item whose PR is not recorded is skipped" {
  pr_setup
  stub_bin claude-acct '[ "$1" = park ] || exit 0; shift; echo "$*" >> "$HOME/park.calls"; echo "claude-acct: park: o/r#12 is not open in the PR store" >&2; exit 1'
  doc "[$(prrow)]"
  run "$SH" check
  run "$SH" check
  assert_equal "$(grep -c . "$HOME/park.calls")" 2
  assert_equal "$(grep -c 'pr park: could not park lab/1:1 on o/r#12 (q1): o/r#12 is not open in the PR store' "$FLEET_SHEPHERD_DIR/log.md")" 1
  : > "$HOME/park.calls"
  doc "[$(prrow '{"pr":"99"}')]"
  run "$SH" check
  [ ! -s "$HOME/park.calls" ]
}

@test "with no stub in their place the queue, account and ask verbs run in the shepherd's own process on the real stores, and it spawns none of the three (ar-11087)" {
  unset FLEET_TOOL_STUBS
  # What a spawn of one would reach: it is logged and fails.
  for t in agent-queue claude-acct agent-ask; do stub_bin "$t" "echo \"$t \$*\" >> \"\$HOME/spawned\"; exit 9"; done
  mkdir -p "$HOME/.agent/queue/running" "$HOME/.agent/asks/demo" "$FLEET_SHEPHERD_DIR/.closed"
  for s in fin-1 q1; do
    printf 'slug: %s\nproject: game\npriority: high\nfrom: shepherd\nqueued: 2026-11-03T10:00:00Z\nstarted: 2026-11-03T10:00:00Z\npr: o/r#12\n---\na task\n' "$s" > "$HOME/.agent/queue/running/20261103-100000-$s.md"
  done
  sed -i '/^pr: /d' "$HOME/.agent/queue/running/20261103-100000-fin-1.md"
  printf 'id: Ab12\nproject: demo\nclaude_session: 3\nstatus: pending\nquestion: ship it?\noptions: a|b\n' > "$HOME/.agent/asks/demo/Ab12.md"
  # Session 3 was typed its close 30 hours ago and is still here.
  printf 'fact: x\nescalated: x\nat: %s\n' "$(date -Iseconds -d '30 hours ago')" > "$FLEET_SHEPHERD_DIR/3"
  touch -d '30 hours ago' "$FLEET_SHEPHERD_DIR/.closed/3"
  doc "[$(prrow), $(crow 2 STALLED after '{"idle_min":90,"age_min":300,"close":{"verdict":"after","why":"w","items":["fin-1"]}}'),
        $(crow 3 NEEDS now '{"nudged":true,"close_sent":true,"own_asks":1,"asks":1,"idle_min":2000,"blockers":["open ask Ab12"]}')]"
  STUB_PANE="$IDLE" run "$SH" check
  # agent-queue move: the item is done in the store, and what the verb printed is not in the check's own output.
  grep -qx 'status: ok' "$HOME"/.agent/queue/done/*/*-fin-1.md
  refute_output --partial 'fin-1 ->'
  grep -q 'close: lab/2:1: closed its item fin-1' "$FLEET_SHEPHERD_DIR/log.md"
  # agent-queue show (a spawned one fails, and the row is skipped), then claude-acct park, refused as no such session runs here.
  grep -q 'pr park: could not park lab/1:1 on o/r#12 (q1): .' "$FLEET_SHEPHERD_DIR/log.md"
  # agent-ask reopen-on-answer
  grep -qx 'resume: run: agent-ask reopen' "$HOME/.agent/asks/demo/Ab12.md"
  run grep -E '^(agent-queue move|claude-acct (park|cost|room)|agent-ask reopen)' "$HOME/spawned"
  assert_failure
}

@test "a why=pr park is no pace line: the PR event resumes it, not unpark each on a CLEAR machine" {
  doc "[$(prow lab/p:1), $(prow lab/q:1 'dotfiles: q2')]"
  export CLAUDE_ACCT_PARKED_DIR="$HOME/parked"; mkdir -p "$CLAUDE_ACCT_PARKED_DIR"
  printf 'session=p\ntarget=lab/p:1\nwhy=pr\npr=o/r#12\n' > "$CLAUDE_ACCT_PARKED_DIR/p"
  run "$SH" due
  assert_output 'pace: parked lab/q:1 while the machine reads CLEAR with no hold; then: claude-acct unpark each'
}
