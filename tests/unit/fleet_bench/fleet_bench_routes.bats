#!/usr/bin/env bats
# fleet-bench, fleet-triage routes (the routes ops, src/fleet/src/bench/routes.rs, through lib/core.sh routes_store): the lane a route names, unrouted watches, and the --coverage and --route readers.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 20 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'

# 2026-11-10 (ar-1531): 12 watches were tripped and 7 had no owner: alert, owned and script routes
# took no item, so every red item that day was filed by hand.
@test "triage: an alert, owned or script watch files a row and a red watch item; a human route files and pages once" {
  log_triage_setup
  watch spend TRIP -25200 high; watch drift TRIP -25200 high; watch nightly TRIP -25200 high; watch puck TRIP -25200 high
  route 'watch.: spend' alert - 'the spend watch pages on its own'
  route 'watch.: nightly' owned:ar-9 - 'its plan owns it'
  route 'watch.: drift' script - 'dotfiles-deploy --apply'
  route 'watch.: puck' human:home-config - 'check the puck'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 for the human'
  assert_output --partial '3 queued as red fixes'
  [ "$(grep -c -- '--tags red watch cause:' "$PLOG")" = 3 ]
  run grep -c 'watch): puck' "$PLOG" "$BOARD"
  assert_output --partial "$BOARD:0"
  run grep -c -- '--owner agent add check(watch): spend tripped since .* --detail .*; agent work, one ask for the human'"'"'s part: the spend watch pages on its own; own it: file that part as one agent-ask' "$NLOG"
  assert_output 1
  run grep -c -- '--owner agent add check(watch): nightly tripped since .* --detail .*; owned by ar-9: its plan owns it; get that work running' "$NLOG"
  assert_output 1
  run grep -c -- 'tripped since .* --detail .*; script: dotfiles-deploy' "$NLOG"
  assert_output 1
  run grep -c 'check(watch): puck.*for the human: check the puck' "$BOARD.home"
  assert_output 1
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ "$(grep -c 'home-config sheet: check(watch): puck' "$NOTIFY")" = 1 ]
  [ "$(grep -c . "$BOARD.home")" = 1 ]
}

@test "triage: a held filing lock defers every row, human sheet included, but still queues the red fix of a row already filed (ar-6078)" {
  log_triage_setup
  export BENCH_UPSERT_LOCK="$SANDBOX/upsert.lock" BENCH_UPSERT_LOCK_WAIT=0
  watch spend TRIP -25200 high; watch puck TRIP -25200 high
  route 'watch.: spend' alert - 'the spend watch pages on its own'
  route 'watch.: puck' human:home-config - 'check the puck'
  # the spend row is already on the board (an earlier pass filed it), so its red fix queues though the lock is held
  printf 'board.md\t9\t%s\t- [ ] %s <!-- id:ar-9 -->\n' 'check(watch): spend tripped since 2026-11-01, expected: x' 'check(watch): spend tripped since 2026-11-01, expected: x' >> "$BOARD"
  exec 8>"$BENCH_UPSERT_LOCK"; flock 8
  run "$SUBJECT_TRIAGE" triage
  exec 8>&-
  assert_failure
  assert_output --partial 'board upsert lock'
  assert_output --partial '1 queued as red fixes'
  run grep -c -- '--owner agent add' "$NLOG"
  assert_output 0
  [ ! -s "$BOARD.home" ]
  # Negative control: with the lock free the same pass files the agent row and the human sheet's row.
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'check(watch): spend tripped since' "$BOARD"
  assert_output 1
  run grep -c 'check(watch): puck.*for the human: check the puck' "$BOARD.home"
  assert_output 1
}

# 2026-11-11/12 (ar-2111): ar-1092 and ar-1650 sat on the human's sheet while their routes were human;
# the route changed, the agent board's upsert saw none of them, and ar-1674 and ar-2068 were filed as
# second rows for the same watch.
@test "triage: a watch whose route left the human's sheet keeps one row, on the agent board; a second run adds none" {
  log_triage_setup
  watch spend TRIP -25200 high
  route 'watch.: spend' alert - 'the spend watch pages on its own'
  printf 'board.md\t9\t%s\t- [ ] %s <!-- %s -->\n' 'check(watch): spend tripped since 2026-11-01, expected: x' 'check(watch): spend tripped since 2026-11-01, expected: x' "$(caused 'check(watch): spend tripped since 2026-11-01, expected: x' hm-5)" > "$BOARD.agent-runtime"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'check(watch): spend tripped since' "$BOARD"
  assert_output 1
  run grep -c . "$BOARD.agent-runtime"
  assert_output 0
  run grep -c 'ptask agent-runtime drop hm-5 --why moved to the agent board' "$NLOG"
  assert_output 1
  : > "$NLOG"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'tripped since' "$BOARD"
  assert_output 1
  run grep -c ' drop \| add ' "$NLOG"
  assert_output 0
}

# 2026-11-25 (ar-6265): dispatch moved the board-chain check row to the sheet for a person, and triage filed it
# again, an add and a drop on every pass. Dispatch now leaves a keyed row's lane to triage, so a copy it left on
# the sheet is a stray: triage files the agent row its route names and drops that copy as its twin.
@test "triage: a keyed row dispatch left on the sheet goes back to the lane its route names: one agent row, the sheet copy dropped (ar-6265)" {
  log_triage_setup
  watch spend TRIP -25200 high
  route 'watch.: spend' alert - 'the spend watch pages on its own'
  printf 'board.md\t9\t%s\t- [ ] %s (agent row ar-77) <!-- %s -->\n' 'check(watch): spend tripped since 2026-11-01, expected: x' 'check(watch): spend tripped since 2026-11-01, expected: x' "$(caused 'check(watch): spend tripped since 2026-11-01, expected: x' hm-5)" > "$BOARD.agent-runtime"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  # the pass files other causes (the alpha log errors), so only this key's writes are counted
  run grep -c -- '--owner agent add check(watch): spend' "$NLOG"
  assert_output 1
  run grep -c 'ptask agent-runtime drop hm-5 --why moved to the agent board' "$NLOG"
  assert_output 1
  run grep -c 'spend tripped since' "$BOARD"
  assert_output 1
  run grep -c 'spend tripped since' "$BOARD.agent-runtime"
  assert_output 0
}

# ar-11433: the sheet was read without --all, so a copy a gate holds in ## Waiting was missed by every sheet lookup.
@test "triage: a keyed row's copy held in the sheet's Waiting is found and dropped as the agent row's twin" {
  log_triage_setup
  watch spend TRIP -25200 high
  route 'watch.: spend' alert - 'the spend watch pages on its own'
  printf 'board.md\t9\t%s\t- [ ] %s #after/hm-4 <!-- %s -->\tv0.1.0\n' 'check(watch): spend tripped since 2026-11-01, expected: x' 'check(watch): spend tripped since 2026-11-01, expected: x' "$(caused 'check(watch): spend tripped since 2026-11-01, expected: x' hm-5)" > "$BOARD.agent-runtime.later"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'ptask agent-runtime drop hm-5 --why moved to the agent board' "$NLOG"
  assert_output 1
}

@test "triage: a keyed row a person started on the sheet stays theirs: no agent row filed, no sheet drop (ar-6265)" {
  log_triage_setup
  watch spend TRIP -25200 high
  route 'watch.: spend' alert - 'the spend watch pages on its own'
  printf 'board.md\t9\t%s\t- [/] %s (agent row ar-77) <!-- %s -->\n' 'check(watch): spend tripped since 2026-11-01, expected: x' 'check(watch): spend tripped since 2026-11-01, expected: x' "$(caused 'check(watch): spend tripped since 2026-11-01, expected: x' hm-5)" > "$BOARD.agent-runtime"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'started on the human sheet, left there'
  run grep -c -- '--owner agent add check(watch): spend' "$NLOG"
  assert_output 0
  run grep -c ' drop hm-5' "$NLOG"
  assert_output 0
  run grep -c 'spend tripped since' "$BOARD.agent-runtime"
  assert_output 1
}

@test "triage: two passes on one red key leave one open agent row, and the second pass writes no add or drop for it (ar-6265)" {
  log_triage_setup
  : > "$BOARD.agent-runtime"   # the human sheet, empty
  watch spend TRIP -25200 high
  route 'watch.: spend' alert - 'the spend watch pages on its own'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- '--owner agent add check(watch): spend' "$NLOG"
  assert_output 1
  : > "$NLOG"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -cE -- '(add|drop|reopen) check\(watch\): spend' "$NLOG"
  assert_output 0
  run grep -c 'spend tripped since' "$BOARD"
  assert_output 1
  run grep -c 'spend tripped since' "$BOARD.agent-runtime"
  assert_output 0
}

@test "triage: a watch whose route moved to the human's sheet drops its agent-board row and files one on the sheet" {
  log_triage_setup
  watch puck TRIP -25200 high
  route 'watch.: puck' human:home-config - 'check the puck'
  board_row ' ' 'check(watch): puck tripped since 2026-11-01, expected: x <!-- id:ar-77 -->'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'check(watch): puck' "$BOARD"
  assert_output 0
  run grep -c 'check(watch): puck.*for the human: check the puck' "$BOARD.home"
  assert_output 1
  run grep -c -- '--owner agent drop ar-77 --why moved to the home-config sheet' "$NLOG"
  assert_output 1
}

@test "triage: an agent row retitled by hand is still its cause's twin: a human route drops it by id; a hand row of that title stays (ar-9808)" {
  log_triage_setup
  watch puck TRIP -25200 high
  route 'watch.: puck' human:home-config - 'check the puck'
  printf 'board.md\t5\t%s\t- [ ] %s <!-- %s -->\n' 'puck is flaky again' 'puck is flaky again' "$(caused 'check(watch): puck tripped since' ar-91)" >> "$BOARD"
  hand_row ' ' 'check(watch): puck tripped since 2026-11-01, by hand'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- '--owner agent drop ar-91 --why moved to the home-config sheet' "$NLOG"
  assert_output 1
  run grep -c -- '--owner agent drop check(watch): puck' "$NLOG"
  assert_output 0
}

@test "triage: a twin left on the human's sheet by an earlier route is dropped on a pass that adds nothing" {
  log_triage_setup
  watch spend TRIP -25200 high
  route 'watch.: spend' alert - 'the spend watch pages on its own'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  printf 'board.md\t9\t%s\t- [ ] %s <!-- %s -->\n' 'check(watch): spend tripped since 2026-11-01, expected: x' 'check(watch): spend tripped since 2026-11-01, expected: x' "$(caused 'check(watch): spend tripped since 2026-11-01, expected: x' hm-5)" > "$BOARD.agent-runtime"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c . "$BOARD.agent-runtime"
  assert_output 0
  run grep -c 'check(watch): spend tripped since' "$BOARD"
  assert_output 1
}

@test "triage: a tripped watch's item is outside the daily cap and does not count against it" {
  log_triage_setup
  today=$(date -u -d "@$T0" +%F)
  watch spend TRIP -25200 high
  route 'watch.: (spend) tripped' agent - 'fix the spend'
  jq -cn --arg d "${today}T01:00:00Z" '{tags: "red cause:other", state: "done", queued: $d}' > "$ITEMS"
  TRIAGE_FIX_CAP=1 run "$SUBJECT_TRIAGE" triage
  assert_success
  [ "$(grep -c -- '--tags red watch cause:' "$PLOG")" = 1 ]
  [ "$(grep -c -- '--tags red cause:' "$PLOG")" = 0 ]
  : > "$PLOG"
  rm "$TRIAGE_WATCH_STATE/spend.state"
  lock_route
  jq -cn --arg d "${today}T01:00:00Z" '{tags: "red watch cause:other", state: "done", queued: $d}' > "$ITEMS"
  TRIAGE_FIX_CAP=1 run "$SUBJECT_TRIAGE" triage
  assert_success
  [ "$(grep -c -- "--tags red cause:$(cause_of)" "$PLOG")" = 1 ]
}

@test "triage: each unrouted watch is a cause of its own, so each gets an item" {
  log_triage_setup
  : > "$TRIAGE_ROUTES"
  watch one TRIP -25200 high; watch two TRIP -25200 high
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ "$(grep -c -- '--tags red watch cause:' "$PLOG")" = 2 ]
  # the item's own cause tag, not the row's marker cause its --raw carries
  [ "$(grep -o -- '--tags red watch cause:[^ ]*' "$PLOG" | sort -u | grep -c .)" = 2 ]
  refute_output --partial 'cause:-'
  ! grep -q 'fix(logs)' "$PLOG"
}

@test "triage: an unrouted watch's cause is the one a capture-group line would give it, so a line added later keeps its tries" {
  log_triage_setup
  : > "$TRIAGE_ROUTES"
  watch one TRIP -25200 high
  want=$(printf 'check(watch):one' | sha256sum | cut -c1-8)
  run "$SUBJECT_TRIAGE" triage
  assert_success
  grep -q -- "--tags red watch cause:$want" "$PLOG"
  : > "$PLOG"
  route '^check\(watch\): (one|two) tripped' agent - 'fix it'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  grep -q -- "--tags red watch cause:$want" "$PLOG"
}

# ar-7122: fleet-liveness tripped 34 times in 10 days on a dozen runners' faults, all one cause, so
# each new runner's red started on the ladder an earlier runner's fixes had spent.
@test "triage: a watch's fault: joins its cause, so two runners are two causes and one runner twice is one" {
  log_triage_setup
  : > "$TRIAGE_ROUTES"
  watch runners TRIP -25200 high; printf "fault: '^([^:]+):'\n" >> "$TRIAGE_WATCHES/runners.yaml"
  watch plain TRIP -25200 high
  causes() { "$SUBJECT_TRIAGE" triage --causes | awk -F'\t' -v k="check(watch): $1 tripped since" '$2 == k { sub(/.*cause:/, "", $1); sub(/ .*/, "", $1); print $1 }'; }
  red() { printf 'TRIP exit 1 (want 0)\n%s\n' "$1" > "$TRIAGE_WATCH_STATE/runners.out"; }
  red 'alpha: FAILED'; a=$(causes runners)
  red 'alpha: FAILED again'; a2=$(causes runners)
  red 'beta: STALLED'; b=$(causes runners)
  [ -n "$a" ]
  [ "$a" = "$a2" ]
  [ "$a" != "$b" ]
  # A watch with no fault:, or evidence its ERE does not match, keeps the watch's own cause.
  [ "$(causes plain)" = "$(printf 'check(watch):plain' | sha256sum | cut -c1-8)" ]
  red 'nothing to match'
  [ "$(causes runners)" = "$(printf 'check(watch):runners' | sha256sum | cut -c1-8)" ]
  # A routed watch splits the same way.
  route '^check\(watch\): (runners) tripped' agent - 'fix it'
  red 'alpha: FAILED'; a=$(causes runners)
  red 'beta: FAILED'; b=$(causes runners)
  [ -n "$a" ]
  [ -n "$b" ]
  [ "$a" != "$b" ]
  [ "$a" != "$(printf 'check(watch):runners' | sha256sum | cut -c1-8)" ]
}

@test "triage: an alert or owned route's owner note goes on a watch row only" {
  log_triage_setup
  route 'lock .* held by pid' alert - 'the human picks'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output --partial 'held by pid'
  refute_output --partial 'own it'
  refute_output --partial "agent work, one ask for the human's part"
}

@test "triage: a route the table does not know is unrouted, never a silent sink" {
  log_triage_setup
  route 'lock .* held by pid' agnet - 'typo'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'no such route: agnet'
  [ ! -s "$PLOG" ]
  run grep -c 'fix(logs): alpha error' "$BOARD"
  assert_output 1
}

@test "triage --coverage: every standing watch and runner resolves; a one-off watch needs no line" {
  coverage_setup
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_success
  assert_output ''
}

@test "triage --coverage: a watch or runner losing its route line fails and names it" {
  coverage_setup
  sed -i '/standing/d' "$TRIAGE_ROUTES"
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output 'watch standing'
  coverage_setup
  sed -i '/runner/d' "$TRIAGE_ROUTES"
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output 'runner alpha'
  coverage_setup
  sed -i '/hold/d' "$TRIAGE_ROUTES"
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output 'hold'
}

@test "triage --coverage: a generic watch line routes the row but covers no watch it does not name (ar-4155)" {
  coverage_setup
  sed -i '/standing/d' "$TRIAGE_ROUTES"
  printf '^check.watch.: ([a-z0-9-]+) tripped\tagent\t-\tdo the action\t-\n' >> "$TRIAGE_ROUTES"
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output 'watch standing'
  run "$SUBJECT_TRIAGE" triage --route 'watch standing'
  assert_output --partial "$(printf 'watch standing\tagent')"
  # naming it covers it, in an alternation too; a name that only contains it does not
  printf '^check.watch.: (outstanding|standing-by) tripped\tagent\t-\tdo it\t-\n' > "$SANDBOX/named"
  cat "$TRIAGE_ROUTES" >> "$SANDBOX/named"; mv "$SANDBOX/named" "$TRIAGE_ROUTES"
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_output 'watch standing'
  sed -i '1s/(outstanding|standing-by)/(outstanding|standing)/' "$TRIAGE_ROUTES"
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_success
  assert_output ''
}

@test "triage --coverage: a runner whose SKILL resolves to nothing fails and names it (negative control)" {
  coverage_setup
  printf '#!/usr/bin/env bash\nexec "%s" skill --dangling\n' "$REPO_ROOT/.local/bin/agentctl" > "$SANDBOX/bin/skill-stub"
  chmod +x "$SANDBOX/bin/skill-stub"
  export BENCH_SKILL_CMD=skill-stub AGENTCTL_SKILLS_DIR="$SANDBOX/skills" AGENTCTL_COMMANDS_DIR="$SANDBOX/commands"
  mkdir -p "$AGENTCTL_SKILLS_DIR/dream" "$AGENTCTL_COMMANDS_DIR"
  : > "$AGENTCTL_SKILLS_DIR/dream/SKILL.md"
  printf 'NAME=alpha\nKIND=oneshot\nLANE=observe\nCOMMAND=true\nDESCRIPTION=a\nEFFECT=none\nSKILL=dream\n' > "$LEDGER_CONF_DIR/alpha.conf"
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_success
  assert_output ''
  sed -i 's/^SKILL=.*/SKILL=no-such-skill/' "$LEDGER_CONF_DIR/alpha.conf"
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output 'skill alpha SKILL=no-such-skill'
  # a check that cannot run is not a clean one
  BENCH_SKILL_CMD=no-such-command run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output --partial 'skill the SKILL check failed'
}

@test "triage --coverage: an owned:<row> route whose row is not open fails and names it (ar-2572)" {
  coverage_setup
  FEED="$SANDBOX/feed.json" NLOG="$SANDBOX/feed.log"
  printf '#!/usr/bin/env bash\necho "$*" >> %q\ncat %q\n' "$NLOG" "$FEED" > "$SANDBOX/bin/feed-stub"
  chmod +x "$SANDBOX/bin/feed-stub"
  export BENCH_NOTES_CMD=feed-stub
  # negative control: no owned route reads no feed
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_success
  assert_output ''
  [ ! -e "$NLOG" ]
  sed -i 's/\talert\t/\towned:ar-1\t/' "$TRIAGE_ROUTES"
  feed() { jq -cn --argjson r "$1" '{today: "2026-11-24", rows: $r}' > "$FEED"; }
  feed '[{"id": "ar-1", "state": "open", "dup": null}]'
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_success
  assert_output ''
  assert_equal "$(cat "$NLOG")" 'board --json --id ar-1'
  feed '[{"id": "ar-1", "state": "done", "dup": null}]'
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output 'watch standing owned:ar-1 is closed'
  feed '[{"id": "ar-1", "state": "done", "dup": "ar-2"}]'
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output 'watch standing owned:ar-1 is closed, folded into ar-2'
  # a reopened row keeps its old close in a version note: the open copy wins
  feed '[{"id": "ar-1", "state": "done", "dup": null}, {"id": "ar-1", "state": "doing", "dup": null}]'
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_success
  feed '[{"id": "ar-9", "state": "open", "dup": null}]'
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output 'watch standing owned:ar-1 is on no board here'
  # the routes_unresolved KPI counts it
  run bash -c 'source "$1"; triage_coverage --count' _ "$SUBJECT_SRC"
  assert_output 'routes_unresolved=1'
  # a feed that cannot be read is not a clean one
  BENCH_NOTES_CMD=false run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output 'watch standing owned:ar-1 unchecked: notes board --json --id cannot be read'
}

@test "triage --route: each key gets the first line its row matches, and no line is a dash" {
  coverage_setup
  run "$SUBJECT_TRIAGE" triage --route 'watch standing' 'runner alpha' 'watch gone' 'nonsense x'
  assert_success
  assert_line --index 0 "$(printf 'watch standing\talert\t-\t-')"
  assert_line --index 1 "$(printf 'runner alpha\tagent\t-\t-')"
  assert_line --index 2 "$(printf 'watch gone\t-\t-\t')"
  assert_line --index 3 "$(printf 'nonsense x\t-\t-\t')"
  # an unreadable table fails the read instead of answering every key with a dash
  TRIAGE_ROUTES="$SANDBOX/no-such-routes" run "$SUBJECT_TRIAGE" triage --route 'watch standing'
  assert_failure 2
  assert_output --partial 'cannot read'
}

@test "triage_queued_rows: prints each board row text a red fix is queued for, by its route; an unrouted, script, human or owned non-watch row is not (ar-7445)" {
  coverage_setup
  printf '%s\n' \
    $'^fix\\(unit\\): ([^ ]+) failed\tagent\tfleet-runners\tread the unit journal\t#size/s' \
    $'^fix\\(runner\\): deploy-x is\tscript\t-\trun it\t-' \
    $'^check\\(red\\): watch voice_[a-z]+_puck\thuman:home-config\t-\tpower it\t-' \
    $'^fix\\(hold\\): liveness-y went\towned:ar-1\t-\tchase it\t-' \
    $'^check\\(watch\\): spend tripped\talert\t-\tpage\t-' > "$TRIAGE_ROUTES"
  run bash -c '. "$1"; triage_queued_rows' _ "$REPO_ROOT/.local/lib/triage-routes.sh" <<'ROWS'
fix(unit): agentctl@release-window.service failed: exit-code; fix with fleet-runners: read the unit journal #size/s <!-- id:ar-7445 -->
fix(runner): deploy-x is FAILED: boom
check(red): watch voice_kitchen_puck is red #low
fix(hold): liveness-y went red after cleanup merge 1: x
check(red): runner foo is red
check(lesson): guard 0123abcd: lesson recurred

check(watch): spend tripped since 2026-12-01, expected: under cap
check(watch): unrouted-one tripped since 2026-12-01, expected: -
ROWS
  assert_success
  assert_equal "$output" "$(printf '%s\n' \
    'fix(unit): agentctl@release-window.service failed: exit-code; fix with fleet-runners: read the unit journal #size/s <!-- id:ar-7445 -->' \
    'check(watch): spend tripped since 2026-12-01, expected: under cap' \
    'check(watch): unrouted-one tripped since 2026-12-01, expected: -')"
  # an unreadable table routes nothing: only a watch red is still queued
  TRIAGE_ROUTES="$SANDBOX/no-such-routes" run bash -c '. "$1"; triage_queued_rows' _ "$REPO_ROOT/.local/lib/triage-routes.sh" <<<$'fix(unit): a.service failed: x\ncheck(watch): spend tripped since 2026-12-01, expected: x'
  assert_success
  assert_output 'check(watch): spend tripped since 2026-12-01, expected: x'
}

@test "triage: a cc:red_now item another host watches gets a row; one with local state does not" {
  log_triage_setup
  export TRIAGE_RED_CMD=red-stub
  printf '#!/usr/bin/env bash\necho "watch voice_kitchen_puck"\necho "watch local_one"\necho "runner alpha"\n' > "$SANDBOX/bin/red-stub"
  chmod +x "$SANDBOX/bin/red-stub"
  watch local-one TRIP -3600 low
  printf 'NAME=alpha\n' > "$LEDGER_CONF_DIR/alpha.conf"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line --regexp '^check\(red\): watch voice_kitchen_puck is red since [0-9]{4}-[0-9]{2}-[0-9]{2} #low$'
  refute_line --partial 'local_one'
  refute_line --partial 'runner alpha'
  # a dry run reads the since file and writes nothing; a pass that files keeps the day each red began (ar-9641)
  [ ! -e "$TRIAGE_RED_SINCE_FILE" ]
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cut -f1 "$TRIAGE_RED_SINCE_FILE"
  assert_line 'watch voice_kitchen_puck'
  # a pass whose read failed leaves the file as it was, so no red is marked gone
  local kept; kept=$(cat "$TRIAGE_RED_SINCE_FILE")
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/red-stub"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_equal "$(cat "$TRIAGE_RED_SINCE_FILE")" "$kept"
}
