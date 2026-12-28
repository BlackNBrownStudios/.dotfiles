#!/usr/bin/env bats
# fleet-bench, fleet-triage fixes: a red's fix item, what stands for its cause, escalation and asks, failed board writes and the board's daily cap.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 26 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "triage: an agent route is queued once as a red fix; no match queues nothing" {
  log_triage_setup
  printf '# comment\n' > "$TRIAGE_ROUTES"; route 'not in any row' agent - never
  lock_route '#size/m hold:x'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line --regexp '^fix\(logs\): alpha error [0-9a-f]{8}: .*pid 4411; fix with fix-red: clear the stale lock no\.2 in alpha #size/m #low \(agent\)$'
  # --causes prints the tags the fix item below is filed with, for a fix queued by hand
  run "$SUBJECT_TRIAGE" triage --causes
  assert_success
  assert_line --regexp "^red cause:$(cause_of) hold:x"$'\t''fix\(logs\): alpha error [0-9a-f]{8}:$'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red cause:$(cause_of) hold:x --raw - \[ \] fix\(logs\): alpha error [0-9a-f]{8}: .*fix with fix-red"
  run grep -c '#size/s' "$BOARD"
  assert_output 0
  # started on the board: never queued twice
  sed -i 's/- \[ \] fix(logs)/- [\/] fix(logs)/' "$BOARD"; : > "$PLOG"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  printf 'nothing matches\tagent\t-\tx\n' > "$TRIAGE_ROUTES"
  rm "$BOARD"; printf 'board.md\t1\tother task\t- [ ] other task #low\n' > "$BOARD"
  run "$SUBJECT_TRIAGE" triage
  [ ! -s "$PLOG" ]
}

# 2026-11-22 (ar-4654): ar-2363's item closed ok with no PR and left its row started, and triage
# promoted only todo rows, so home-k3s-trivy-criticals had no owner until the orphan pass's 72h.
@test "triage: a red's row left started by a closed fix no live item holds is queued again with --restart; a refusal is logged" {
  log_triage_setup
  lock_route
  run "$SUBJECT_TRIAGE" triage
  assert_success
  local id; id=$(grep -o 'fix(logs).*<!-- id:ar-[0-9]*' "$BOARD" | grep -o 'ar-[0-9]*$')
  [ -n "$id" ] || fail "the filed row has no id"
  sed -i 's/- \[ \] fix(logs)/- [\/] fix(logs)/' "$BOARD"; : > "$PLOG"
  # its own item closed ok with no PR: a try that did not hold, so the row is queued again as a retry
  jq -cn --arg t "red cause:$(cause_of)" --arg id "$id" '{slug: $id, tags: $t, state: "done", status: "ok", queued: "2020-01-01T00:00:00Z", row: ("agent-runtime:" + $id)}' > "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  run cat "$PLOG"
  assert_output --regexp "^--agent --restart --project agent-runtime --tags red cause:$(cause_of) retry:$id --raw - \[/\] fix\(logs\): alpha error .*id:$id cause:[^ ]+ origin:fleet-bench -->$"
  # negative control: a live item of the row holds it, so nothing is queued
  : > "$PLOG"
  jq -cn --arg id "$id" '{slug: "ar-78", tags: "", state: "running", queued: "2020-01-01T00:00:00Z", row: ("agent-runtime:" + $id)}' >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  # the promote's refusal is said, never dropped
  sed -i 2d "$ITEMS"
  printf '#!/usr/bin/env bash\necho "fleet-dispatch: skip agent-runtime: row gone" >&2; exit 1\n' > "$SANDBOX/bin/promote-stub"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_line --regexp '^fleet-bench: triage: could not queue fix\(logs\): alpha error .* \(- \[/\]\): fleet-dispatch: skip agent-runtime: row gone$'
}

@test "triage: a high or urgent watch is a row after one pass; a low one after 30 minutes, the hour it trips" {
  triage_setup
  watch hot TRIP -1000 high; watch hotter TRIP -1000 urgent; watch young TRIP -600 high; watch slow TRIP -1000 low; watch none TRIP -1000 ''
  watch late TRIP -2000 low
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output --partial 'check(watch): hot tripped'
  assert_output --partial 'check(watch): hotter tripped'
  assert_output --partial 'check(watch): late tripped'
  refute_output --partial 'young'
  refute_output --partial 'slow'
  refute_output --partial 'none'
}

@test "triage: a quoted or commented severity files with the patience and tag its manifest severity gives" {
  triage_setup
  watch quoted TRIP -1000 '"high"'
  watch commented TRIP -1000 "'urgent' # page on-call"
  watch med_early TRIP -1000 'medium # normal'
  watch med_late TRIP -2000 'medium # normal'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp 'check\(watch\): quoted tripped .* #high$'
  assert_line --regexp 'check\(watch\): commented tripped .* #high$'
  refute_output --partial 'med_early'
  assert_line --regexp 'check\(watch\): med_late tripped .* #normal$'
}

# fix_item <slug> <state> <status> [pr] [merged]: one window item for the lock cause, as agent-queue lists it
fix_item() {
  jq -cn --arg t "red cause:$(cause_of)" --arg slug "$1" --arg s "$2" --arg st "$3" --arg pr "${4:-}" --arg m "${5:-}" \
    '{slug: $slug, tags: $t, state: $s, status: (if $st == "" then null else $st end), queued: "2020-01-01T00:00:00Z",
      pr: (if $pr == "" then null else $pr end), merged: (if $m == "" then null else $m end)}' >> "$ITEMS"
}

# final_item <slug> [why]: the lock cause's final try, closed cancelled with <why> as its reason
final_item() {
  fix_item "$1" done cancelled
  jq -c --arg s "$1" --arg w "${2:-}" 'if .slug == $s then .tags += " final" | .cancel_why = (if $w == "" then null else $w end) else . end' \
    "$ITEMS" > "$ITEMS.new" && mv "$ITEMS.new" "$ITEMS"
}

# 2026-11-07: every edit to the watch line's list gave each watch a new cause, so tries counted 0
# again and a red two fixes did not hold was retried past the cap.
@test "triage: a capture group's cause is the row kind and its value, so an edit to the line's ERE keeps it" {
  log_triage_setup
  local want; want=$(printf '%s' 'fix(logs):lock' | sha256sum | cut -c1-8)
  route 'error: (lock) .* held by pid' agent fix-red 'clear it'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red cause:$want "
  : > "$BOARD"; : > "$PLOG"; : > "$TRIAGE_ROUTES"
  route 'error: (lock|mutex) [^ ]+ held by pid [0-9]+' agent fix-red 'clear it'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red cause:$want "
  # Negative control: a line with no capture group is still its ERE's one cause.
  : > "$BOARD"; : > "$PLOG"; : > "$TRIAGE_ROUTES"; lock_route
  run "$SUBJECT_TRIAGE" triage
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red cause:$(cause_of) "
}

@test "triage: a cause in hand is not queued again: running, or in review with its PR waiting on a merge" {
  log_triage_setup
  lock_route
  fix_item ar-1 running ''
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  : > "$ITEMS"; fix_item ar-1 review '' o/r#5 ''
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  run grep -c 'fix(logs): alpha error' "$BOARD"   # the row still files
  assert_output 1
}

# 2026-11-24 (ar-5294): ar-3447 closed recording #3091, whose merge ar-2940's landing recorded, so it
# had no merged:, and triage read it as an owner waiting on a merge: playground-train-stuck tripped
# again and went 17h with no item while 44 PRs waited in landing-queue.
@test "triage: a closed fix that records a PR with no merge is a try that did not hold, not an owner" {
  log_triage_setup
  lock_route
  for row in "done ok o/r#5" "done failed o/r#5"; do
    : > "$ITEMS"; : > "$PLOG"
    # shellcheck disable=SC2086
    fix_item ar-1 $row
    run "$SUBJECT_TRIAGE" triage
    assert_success
    assert_output --partial '1 queued as red fixes'
    run cat "$PLOG"
    assert_output --regexp "^--agent --project agent-runtime --tags red cause:$(cause_of) retry:ar-1 --raw "
  done
}

@test "triage: a fix that closed cancelled, failed or merged with the red still here is queued once more, naming it" {
  log_triage_setup
  lock_route
  for row in "done cancelled" "done failed" "done ok o/r#5 2020-01-02T00:00:00Z"; do
    : > "$ITEMS"; : > "$PLOG"
    # shellcheck disable=SC2086
    fix_item ar-1 $row
    run "$SUBJECT_TRIAGE" triage
    assert_success
    assert_output --partial '1 queued as red fixes'
    run cat "$PLOG"
    assert_output --regexp "^--agent --project agent-runtime --tags red cause:$(cause_of) retry:ar-1 --raw "
  done
}

# 2026-11-17 (ar-2616): home-config #1105 merged, HA dropped the paused host a minute later and its
# red aged out of a 20 minute window, but triage queued a retry 6 minutes after the merge.
@test "triage: a fix merged under TRIAGE_WATCH_AFTER ago stands for its cause; one merged longer ago did not hold" {
  log_triage_setup
  lock_route
  fix_item ar-1 done ok o/r#5 abc
  local f; f=$(tail -1 "$ITEMS"); : > "$ITEMS"
  jq -c --arg f "$(date -u -d "@$((T0 - 600))" +%FT%TZ)" '.finished = $f' <<<"$f" >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  # NEGATIVE CONTROL: the same merge past the patience, with the runner logging the red again since, is queued once more
  errlog alpha -300 'error: lock /run/d.lock held by pid 5'
  : > "$ITEMS"
  jq -c --arg f "$(date -u -d "@$((T0 - 1900))" +%FT%TZ)" '.finished = $f' <<<"$f" >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red cause:$(cause_of) retry:ar-1 --raw "
}

# 2026-11-22 (ar-4215): a CronJob alert clears only on its next run, 3 h away; the fix merged at 09:07Z
# and triage escalated it at 09:48Z as one that did not hold. 2026-12-21 (ar-10925): the row of a fix with a proves_at was
# reopened 8 minutes after its close, and dispatch started it again.
@test "triage: a merged fix stands for its cause until its proves_at (at most TRIAGE_PROVES_MAX past the merge) is TRIAGE_WATCH_AFTER past, and takes no row meanwhile" {
  log_triage_setup
  lock_route
  fix_item ar-1 done ok o/r#5 abc
  local f; f=$(tail -1 "$ITEMS"); : > "$ITEMS"
  at() { date -u -d "@$((T0 + $1))" +%FT%TZ; }
  # an hour before its proves_at, and a minute into the run that starts then
  for p in 3600 -60; do
    : > "$ITEMS"
    jq -c --arg f "$(at -7200)" --arg p "$(at $p)" '.finished = $f | .proves_at = $p' <<<"$f" >> "$ITEMS"
    run "$SUBJECT_TRIAGE" triage
    assert_success
    assert_output --partial 'has a fix its probe cannot read yet: no row'
    [ ! -s "$PLOG" ]
    run grep -c 'fix(logs): alpha error' "$BOARD"
    assert_output 0
  done
  # NEGATIVE CONTROL: its proves_at is past the patience with the red still here, so it did not hold
  : > "$ITEMS"
  jq -c --arg f "$(at -7200)" --arg p "$(at -1860)" '.finished = $f | .proves_at = $p' <<<"$f" >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red cause:$(cause_of) retry:ar-1 --raw "
  run grep -c 'fix(logs): alpha error' "$BOARD"
  assert_output 1
  # a proves_at past TRIAGE_PROVES_MAX holds only that long after the merge
  : > "$ITEMS"; : > "$PLOG"; : > "$BOARD"
  jq -c --arg f "$(at -7200)" --arg p "$(at 86400)" '.finished = $f | .proves_at = $p' <<<"$f" >> "$ITEMS"
  TRIAGE_PROVES_MAX=3600 run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp " retry:ar-1 --raw "
}

# 2026-12-22 (ar-10954): actual-budget-rollover next ran 10 days out, past the 7 days of closed items triage reads.
@test "triage: a fix closed before the TRIAGE_FIX_DAYS window stands for its cause until its CronJob's run, and takes no row meanwhile" {
  log_triage_setup
  lock_route
  fix_item ar-1 done ok o/r#5 abc
  local f; f=$(tail -1 "$ITEMS")
  at() { date -u -d "@$((T0 + $1))" +%FT%TZ; }
  # the queue's own --since cut, which items-stub leaves out
  cat > "$SANDBOX/bin/items-stub" <<EOS
#!/usr/bin/env bash
[ "\$1" = --since ] || exit 2
jq -c --arg d "\$2" 'select(.state != "done" or .finished[0:10] >= \$d)' "$ITEMS"
EOS
  # the job's run, then a later one its fixer named since the stamped run started before the deploy
  for r in 86400 -777000; do
    jq -c --arg f "$(at -777600)" --arg p "$(at 86400)" --arg r "$(at "$r")" '.finished = $f | .proves_at = $p | .proves_run = $r' <<<"$f" > "$ITEMS"
    run "$SUBJECT_TRIAGE" triage
    assert_success
    assert_output --partial 'has a fix its probe cannot read yet: no row'
    [ ! -s "$PLOG" ]
    run grep -c 'fix(logs): alpha error' "$BOARD"
    assert_output 0
  done
  # NEGATIVE CONTROL: once the run is past the patience the fix is out of the window, so the red gets a fresh item
  jq -c --arg f "$(at -777600)" --arg p "$(at -1860)" '.finished = $f | .proves_at = $p | .proves_run = $p' <<<"$f" > "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red cause:$(cause_of) --raw "
}

# 2026-12-02 (ar-8336): after-merge-928dc4d-1973 applied ansible and closed ok with no PR at 13:43Z,
# ConvergenceDrift cleared at 13:59Z, and triage queued a retry at 14:01Z for nothing.
@test "triage: a fix closed ok with no PR stands for its cause until its proves_at; one with none, failed or with an unmerged PR did not hold" {
  log_triage_setup
  lock_route
  at() { date -u -d "@$((T0 + $1))" +%FT%TZ; }
  fix_item ar-1 done ok
  local f; f=$(tail -1 "$ITEMS"); : > "$ITEMS"
  # closed 40 minutes ago, past TRIAGE_WATCH_AFTER, with the probe's next read 20 minutes away
  jq -c --arg f "$(at -2400)" --arg p "$(at 1200)" '.finished = $f | .proves_at = $p' <<<"$f" >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  # NEGATIVE CONTROLS: the same close with no proves_at, one closed failed, one recording a PR it has no merge
  # for (outcome landed, ar-5294) and one past its proves_at with the red still here are each a try that did not hold
  # (the runner logged the red after the close, so no fix holds on a reading older than it, ar-10743)
  errlog alpha -300 'error: lock /run/d.lock held by pid 5'
  for edit in 'del(.proves_at)' '.status = "failed"' '.pr = "o/r#5" | .outcome = "landed"' ".proves_at = \"$(at -1860)\""; do
    : > "$ITEMS"; : > "$PLOG"; : > "$BOARD"
    jq -c --arg f "$(at -2400)" --arg p "$(at 1200)" ".finished = \$f | .proves_at = \$p | $edit" <<<"$f" >> "$ITEMS"
    run "$SUBJECT_TRIAGE" triage
    assert_success
    run cat "$PLOG"
    assert_output --regexp "^--agent --project agent-runtime --tags red cause:$(cause_of) retry:ar-1 --raw "
  done
}

# 2026-11-28 (ar-1945): #1443 merged at 10:41Z; triage re-filed lab-sync's STALLED from 10:20Z at 11:18Z,
# past the 30 minute patience, and the runner's After-deploy run read WORKED at 11:20Z.
@test "triage: a merged fix that closed after a runner's verdict stands for it until the runner runs again" {
  log_triage_setup
  mkdir -p "$AGENTCTL_STATE_DIR/beta"
  printf "NAME=beta\nSCHEDULE='*-*-* 04:00'\n" > "$LEDGER_CONF_DIR/beta.conf"
  printf STALLED > "$AGENTCTL_STATE_DIR/beta/last-outcome"
  printf '[2026-10-30T04:00:00-07:00] outcome=STALLED why: regen exited 1\n' > "$AGENTCTL_STATE_DIR/beta/activity.log"
  route '^fix.runner.: ([a-z-]+) is' agent fix-red 'fix it'
  local c; c=$(printf '%s' 'fix(runner):beta' | sha256sum | cut -c1-8)
  at() { date -u -d "@$((T0 + $1))" +%FT%TZ; }
  item() { jq -cn --arg c "red cause:$c" --arg f "$(at "$1")" \
    '{slug: "ar-1", tags: $c, state: "done", status: "ok", queued: "2020-01-01T00:00:00Z", pr: "o/r#5", merged: "abc", finished: $f}' > "$ITEMS"; }
  # the verdict is from before the fix, which closed 40 minutes ago, past TRIAGE_WATCH_AFTER
  touch -d "@$((T0 - 3600))" "$AGENTCTL_STATE_DIR/beta/last-outcome"
  item -2400
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  # NEGATIVE CONTROL: the runner ran after the fix and still reads STALLED, so it did not hold
  touch -d "@$((T0 - 600))" "$AGENTCTL_STATE_DIR/beta/last-outcome"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red cause:$c retry:ar-1 --raw "
  # a runner that never runs again holds its fix only TRIAGE_PROVES_MAX past the merge
  : > "$PLOG"; : > "$BOARD"
  touch -d "@$((T0 - 9000))" "$AGENTCTL_STATE_DIR/beta/last-outcome"
  item -7200
  TRIAGE_PROVES_MAX=3600 run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp " cause:$c retry:ar-1 --raw "
}

# 2026-12-20 (ar-10743): #6444 fixed tmp-gc at 05:53Z; a fix(logs) row clears only once the runner's newest
# two runs are free of the error, the hourly runner's second clean run was at 07:24Z, and triage escalated
# the fixed red at 06:33Z, past the 30 minute patience.
@test "triage: a merged fix that closed after a log row's newest error run stands for it until the runner logs it again" {
  log_triage_setup
  lock_route
  fix_item ar-1 done ok o/r#5 abc
  local f; f=$(tail -1 "$ITEMS"); : > "$ITEMS"
  at() { date -u -d "@$((T0 + $1))" +%FT%TZ; }
  # the error runs finished at -7200 and -3600; the fix closed 40 minutes ago, past TRIAGE_WATCH_AFTER,
  # and one clean run since leaves the -3600 error among the runner's newest two
  errlog alpha -600 'all good'
  jq -c --arg f "$(at -2400)" '.finished = $f' <<<"$f" >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  run grep -c 'fix(logs): alpha error' "$BOARD"   # the row stays: its red is not read clear yet
  assert_output 1
  # NEGATIVE CONTROL: the runner logged the error after the fix, so it did not hold
  errlog alpha -300 'error: lock /run/d.lock held by pid 5'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red cause:$(cause_of) retry:ar-1 --raw "
  # a runner that never logs again holds its fix only TRIAGE_PROVES_MAX past the close
  : > "$PLOG"; : > "$BOARD"; : > "$ITEMS"
  jq -c --arg f "$(at -2400)" '.finished = $f' <<<"$f" >> "$ITEMS"
  sed -i '$d' "$AGENTCTL_STATE_DIR/runs.jsonl"
  TRIAGE_PROVES_MAX=1800 run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp " cause:$(cause_of) retry:ar-1 --raw "
}

# ar-4018: Needs you holds only what the human can do. A red whose fixes did not hold is the agent
# system's still: it files no human row and pages no one. reflective-penguin P2 (ask UfRZaR): it gets one
# escalation, a root-cause pass pinned to Opus. ar-6929 (ask j3Ukdl): when that did not hold either, one
# final item, and an ask only when that item names a human-only action.
@test "triage: two fixes that did not hold get one escalation on Opus, then one final item; an ask only for a human-only step, never a human row" {
  log_triage_setup
  lock_route
  fix_item ar-1 done cancelled
  fix_item ar-2 done ok o/r#5 2020-01-02T00:00:00Z
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  refute_output --partial 'for the human'
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --model opus --tags red cause:$(cause_of) escalate retry:ar-1,ar-2 --raw "
  [ ! -s "$BOARD.agent-runtime" ]
  [ ! -s "$NOTIFY" ]
  [ ! -s "$ASKLOG" ]
  # the escalation did not hold either: one final item on Opus naming every try, and no ask
  : > "$PLOG"; fix_item ar-3 done failed
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --model opus --tags red cause:$(cause_of) final retry:ar-1,ar-2,ar-3 --raw "
  [ ! -s "$ASKLOG" ]
  # the final item did not hold and named no human-only step (an unknown key is none): spent, no item, no ask
  : > "$PLOG"; final_item ar-4 'capability: retry-later the runner flakes'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  refute_output --partial 'queued as red fixes'
  [ ! -s "$PLOG" ]
  [ ! -s "$ASKLOG" ]
  [ ! -s "$BOARD.agent-runtime" ]
  [ ! -s "$NOTIFY" ]
  run cut -f1,3 "$XDG_STATE_HOME/agentctl/triage-spent"
  assert_output "$(cause_of)"$'\t'
  # a cause of one key lists that key as its only member
  assert_equal "$(cut -f4 "$XDG_STATE_HOME/agentctl/triage-spent")" "$(cut -f2 "$XDG_STATE_HOME/agentctl/triage-spent")"
  # it named a step only the human can take: one ask, for its family, with options and that key
  sed -i '$d' "$ITEMS"; final_item ar-4 'capability: sudo-workstation run the lock-cleanup play as root'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  [ ! -s "$BOARD.agent-runtime" ]
  [ ! -s "$NOTIFY" ]
  run grep -c '^post ' "$ASKLOG"
  assert_output 1
  run cat "$ASKLOG"
  assert_output --regexp "^post --file-answer --project agent-runtime --blocker fleet-bench/triage:$(cause_of) --context Red .*outlasted ar-1,ar-2,ar-3,ar-4, the last, ar-4, a root-cause pass on opus"
  assert_line 'capability: sudo-workstation'
  assert_line 'What ar-4 found: capability: sudo-workstation run the lock-cleanup play as root'
  assert_line --regexp '^What the watch says now: \(no watch output\) --options do=.*\|wait=.*7-day window.*\|drop=.* --recommend do --why .* Red "alpha error [^"]*" needs a step only you can take \(sudo-workstation\): do it, wait or drop\?$'
  run grep -c 'fix(logs): alpha error' "$BOARD"   # the agent row stands
  assert_output 1
  run cut -f1,3 "$XDG_STATE_HOME/agentctl/triage-spent"
  assert_output "$(cause_of)"$'\t'Ask123
  # the next pass keeps the ask it has and posts no second one
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c '^post ' "$ASKLOG"
  assert_output 1
  run cut -f3 "$XDG_STATE_HOME/agentctl/triage-spent"
  assert_output Ask123
  # a post that failed records no ask, and the next pass posts it
  : > "$ASKLOG"; rm "$XDG_STATE_HOME/agentctl/triage-spent"
  printf '#!/usr/bin/env bash\n[ "$1" != capability-keys ] || exec ask-stub "$@"\nexit 1\n' > "$SANDBOX/bin/ask-fail"; chmod +x "$SANDBOX/bin/ask-fail"
  TRIAGE_ASK_CMD=ask-fail run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'could not ask about the spent red'
  run cut -f3 "$XDG_STATE_HOME/agentctl/triage-spent"
  assert_output ''
  run "$SUBJECT_TRIAGE" triage
  run grep -c '^post ' "$ASKLOG"
  assert_output 1
  # a row an earlier triage wrote to the human sheet is closed as the twin it is
  grep 'fix(logs): alpha error' "$BOARD" > "$BOARD.agent-runtime"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$BOARD.agent-runtime" ]
  # an ask the human already closed is left as it is when its cause leaves the spent set
  cp "$XDG_STATE_HOME/agentctl/triage-spent" "$SANDBOX/spent.keep"; : > "$ASKLOG"
  ASKSTATUS=answered TRIAGE_FIX_TRIES=4 run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$ASKLOG"
  assert_output 'show Ask123'
  # NEGATIVE CONTROL: one more allowed try is one more item, the escalation, and nothing is spent;
  # the cause left the spent set, so its still-pending ask is cancelled: it needs the human no longer
  cp "$SANDBOX/spent.keep" "$XDG_STATE_HOME/agentctl/triage-spent"; : > "$PLOG"; : > "$ASKLOG"
  TRIAGE_FIX_TRIES=4 run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  run cat "$PLOG"
  assert_output --regexp ' escalate retry:ar-1,ar-2,ar-3,ar-4 --raw '
  run cat "$ASKLOG"
  assert_line --index 1 --regexp '^drop Ask123 the red cleared or agents are trying it again'
  # the next pass has no ask left to drop
  : > "$ASKLOG"
  TRIAGE_FIX_TRIES=4 run "$SUBJECT_TRIAGE" triage
  [ ! -s "$ASKLOG" ]
}

# 2026-11-25 (ar-6233): RrN599 was cancelled as not a human call (owned by hc-1133, mHHGUX, aRMp2v),
# its cause left the spent set for a pass, and triage posted the same red again as dom9vg.
@test "triage: a red whose ask was cancelled is not asked again the same day, nor while the work it names is open" {
  log_triage_setup
  lock_route
  fix_item ar-1 done cancelled
  fix_item ar-2 done ok o/r#5 2020-01-02T00:00:00Z
  fix_item ar-3 done failed
  final_item ar-4 'capability: physical plug the lock disk back in'
  jq -cn '{slug: "hc-9", tags: "", state: "running", queued: "2020-01-01T00:00:00Z"}' >> "$ITEMS"
  local t=${BENCH_NOW:-$(date +%s)} held="$XDG_STATE_HOME/agentctl/triage-held"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c '^post ' "$ASKLOG"
  assert_output 1
  # the cause leaves the spent set: its pending ask is cancelled by triage and kept as held
  TRIAGE_FIX_TRIES=4 run "$SUBJECT_TRIAGE" triage
  assert_success
  run cut -f1,2 "$held"
  assert_output "$(cause_of)"$'\t'Ask123
  # an hour after another hand cancelled it, the cause is spent again and takes that ask, posting none
  export ASKSTATUS=cancelled ASKWHY='not a human call: owned by hc-9' ASKCLOSED; ASKCLOSED=$(date -d "@$((t - 3600))" +%FT%T%z)
  : > "$ASKLOG"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c '^post ' "$ASKLOG"
  assert_output 0
  run cut -f3 "$XDG_STATE_HOME/agentctl/triage-spent"
  assert_output Ask123
  [ ! -s "$held" ]
  # two days on, the item its reason names is still running, so it still holds
  TRIAGE_FIX_TRIES=4 run "$SUBJECT_TRIAGE" triage
  assert_success
  ASKCLOSED=$(date -d "@$((t - 2 * 86400))" +%FT%T%z); : > "$ASKLOG"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c '^post ' "$ASKLOG"
  assert_output 0
  # NEGATIVE CONTROL: that item closed, so the red is asked again
  TRIAGE_FIX_TRIES=4 run "$SUBJECT_TRIAGE" triage
  assert_success
  sed -i 's/"state":"running"/"state":"done"/' "$ITEMS"; : > "$ASKLOG"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c '^post ' "$ASKLOG"
  assert_output 1
  # an ask triage cancelled itself (its red cleared) holds nothing: the next spell is asked
  TRIAGE_FIX_TRIES=4 run "$SUBJECT_TRIAGE" triage
  assert_success
  ASKWHY='the red cleared or agents are trying it again (fleet-bench triage)'; ASKCLOSED=$(date -d "@$((t - 60))" +%FT%T%z); : > "$ASKLOG"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c '^post ' "$ASKLOG"
  assert_output 1
  # a held line older than TRIAGE_FIX_DAYS goes, so the file keeps only causes that left lately
  TRIAGE_FIX_TRIES=4 run "$SUBJECT_TRIAGE" triage
  assert_success
  [ -s "$held" ]
  awk -F'\t' -v OFS='\t' '{ $3 = 0; print }' "$held" > "$held.old" && mv "$held.old" "$held"
  TRIAGE_FIX_TRIES=4 run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$held" ]
}

# ar-6929: 5 ConvergenceDrift asks, one per host, inside 15 minutes, each "what should the next fix do?".
@test "triage: the spent reds of one family post on one blocker, and one red leaving keeps the ask its siblings share" {
  log_triage_setup
  source "$SUBJECT_TRIAGE"
  run red_family 'check(alert): ConvergenceDrift host1 firing' c1
  assert_output ConvergenceDrift
  run red_family 'check(watch): links tripped since 2026-11-01, expected: x' c1
  assert_output links
  # A watch with fault: is one family a fault (ar-7122): one runner's spent ask is not another's.
  watch runners TRIP -25200 high; printf "fault: '^([^:]+):'\n" >> "$TRIAGE_WATCHES/runners.yaml"
  printf 'TRIP exit 1 (want 0)\nalpha: FAILED\n' > "$TRIAGE_WATCH_STATE/runners.out"
  run red_family 'check(watch): runners tripped since 2026-11-01, expected: x' c1
  assert_output runners:alpha
  run red_family 'fix(logs): alpha error 0123abcd: error: x' c1
  assert_output c1
  local h spent=''
  for h in 1 2 3 4 5; do
    spent+="c$h"$'\t'"check(alert): ConvergenceDrift host$h firing"$'\t'"$(triage_spent_ask "c$h" "check(alert): ConvergenceDrift host$h firing" ar-$h '[]' sudo-workstation ar-9 'the play needs root')"$'\n'
  done
  run grep -c '^post .* --blocker fleet-bench/triage:ConvergenceDrift --context Red "ConvergenceDrift host[1-5] firing"' "$ASKLOG"
  assert_output 5
  run triage_spent_write "$spent"   # run: its first read of a missing spent file returns 2 under bats' set -e
  # a recorded ask is kept on a pass that reads no human-only key (capabilities.md unreadable), and posts nothing
  : > "$ASKLOG"
  run triage_spent_ask c1 'check(alert): ConvergenceDrift host1 firing' ar-1 '[]' '' ar-9 'the play needs root'
  assert_output Ask123
  # NEGATIVE CONTROL: no recorded ask and no human-only key asks no one
  run triage_spent_ask c9 'check(alert): Other host9 firing' ar-1 '[]' '' ar-9 'cannot reproduce'
  assert_output ''
  run grep -c '^post ' "$ASKLOG"
  assert_output 0
  # host 5 cleared: the ask hosts 1-4 still share is not cancelled
  : > "$ASKLOG"
  run triage_spent_write "$(head -n 4 <<<"$spent")"$'\n'
  run grep -c '^drop ' "$ASKLOG"
  assert_output 0
  # NEGATIVE CONTROL: the last of them cleared, so the ask needs the human no longer
  run triage_spent_write ''
  run grep -c '^drop Ask123 ' "$ASKLOG"
  assert_output 1
  # a post agent-ask routes to a sheet row (a physical step) keeps the routed ask's id (ar-8573)
  printf '#!/usr/bin/env bash\n[ "$1" != capability-keys ] || exec ask-stub "$@"\necho "agent-ask post: no ask filed: an action is the human'"'"'s to do. Filed sheet row hc-1. Ask Phy123 stands for it while the row is open; work that needs it waits on that ask." >&2\nexit 2\n' > "$SANDBOX/bin/ask-route"
  chmod +x "$SANDBOX/bin/ask-route"
  TRIAGE_ASK_CMD=ask-route run triage_spent_ask c6 'check(alert): DiskGone host6 firing' ar-6 '[]' physical ar-9 'the disk is unplugged'
  assert_output Phy123
  # a final item that names no human-only key asks no one
  run triage_human_key 'retry-later bogus'
  assert_failure
  run triage_human_key 'bogus physical'
  assert_output physical
}

# 2026-11-11 (ar-1587): playground-release-ready's alert item closed ok with the watch still red,
# and triage queued a second 4 minutes later; the next pass would page the human about fixes that
# "did not hold" when no session was asked to clear the red.
@test "triage: an alert or owned watch item that closed ok this trip stands for its cause; an earlier trip's does not" {
  log_triage_setup
  watch spend TRIP -25200 high
  route 'watch.: (spend) tripped' alert - 'the spend watch pages on its own'
  local want this before
  want=$(printf '%s' 'check(watch):spend' | sha256sum | cut -c1-8)
  this=$(date -u -d "@$((T0 - 3600))" +%FT%TZ); before=$(date -u -d "@$((T0 - 90000))" +%FT%TZ)
  watch_item() { jq -cn --arg t "red watch cause:$want" --arg slug "$1" --arg st "$2" --arg q "$3" --arg pr "${4:-}" \
    '{slug: $slug, tags: $t, state: "done", status: $st, queued: $q, pr: (if $pr == "" then null else $pr end),
      merged: (if $pr == "" then null else "abc" end)}' >> "$ITEMS"; }
  watch_item ar-1 ok "$this"; watch_item ar-2 ok "${this%Z}.123Z"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  refute_output --partial 'for the human'
  [ ! -s "$BOARD.agent-runtime" ]
  # an owned route's item stands the same way
  : > "$TRIAGE_ROUTES"; route 'watch.: (spend) tripped' owned:ar-9 - 'its plan owns it'
  : > "$ITEMS"; watch_item ar-1 ok "${this%Z}.5Z"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  : > "$TRIAGE_ROUTES"; route 'watch.: (spend) tripped' alert - 'the spend watch pages on its own'
  # one that merged a PR beside the red stands too (ar-1663): no merge clears an alert red
  : > "$ITEMS"; watch_item ar-1 ok "$this" o/r#5
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  # NEGATIVE CONTROL: the same items from before this trip did not see it, so it is queued again,
  # as this trip's first try (ar-4064)
  : > "$ITEMS"; watch_item ar-1 ok "$before"
  run "$SUBJECT_TRIAGE" triage --causes
  assert_line --regexp "^red watch cause:$want"$'\t''check\(watch\): '
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red watch cause:$want --raw "
  # ... and so is one that merged a PR before this trip
  : > "$ITEMS"; : > "$PLOG"; watch_item ar-1 ok "$before" o/r#5
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  # an item that failed this trip did not do its job either
  : > "$ITEMS"; : > "$PLOG"; watch_item ar-1 failed "$this"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  # an agent route's red is the session's to clear: closed ok with it still red did not hold
  : > "$TRIAGE_ROUTES"; : > "$ITEMS"; : > "$PLOG"
  route 'watch.: (spend) tripped' agent - 'fix the spend'
  watch_item ar-1 ok "$this"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red watch cause:$want retry:ar-1 --raw "
}

# 2026-11-21 (ar-4538): source-pace, on the alert route, tripped on after the human answered "keep"
# (asks agERZ5, KntBiO), and each new trip queued an item that closed in minutes finding that answer.
@test "triage: an alert watch's recorded ask stands for later trips while pending or answered in TRIAGE_FIX_DAYS" {
  log_triage_setup
  watch spend TRIP -25200 high
  route 'watch.: (spend) tripped' alert - 'pace is their call'
  local want before
  want=$(printf '%s' 'check(watch):spend' | sha256sum | cut -c1-8)
  before=$(date -u -d "@$((T0 - 90000))" +%FT%TZ)
  # an earlier trip's item recorded the ask; a later item that recorded none does not hide it
  jq -cn --arg t "red watch cause:$want" --arg q "$before" '{slug: "ar-1", tags: $t, state: "done", status: "ok", queued: $q, ask: "Ask123"}' >> "$ITEMS"
  jq -cn --arg t "red watch cause:$want" --arg q "${before%Z}.5Z" '{slug: "ar-2", tags: $t, state: "done", status: "ok", queued: $q}' >> "$ITEMS"
  export ASKSTATUS=answered ASKANSWERED; ASKANSWERED=$(date -d "@$((T0 - 2 * 86400))" +%FT%T%z)
  # its row closed earlier: the standing ask keeps it closed, so no one starts it by hand (ar-6100)
  jq -nc '{rows: [], done: [{profile: "personal", project: "agent-runtime", id: "ar-77", closed: "2026-11-14", owner: "agent",
    text: "check(watch): spend tripped since 2026-11-13, expected: old", marker: "id:ar-77 cause:check.watch:spend+tripped+since origin:fleet-bench"}]}' > "$SANDBOX/board.json"
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/board.json" > "$SANDBOX/bin/board-stub"; chmod +x "$SANDBOX/bin/board-stub"
  export BENCH_BOARD_CMD=board-stub
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  assert_output --partial "triage: $want (check(watch): spend"
  assert_output --partial 'stands on ask Ask123: no row'
  assert_output --partial 'stands on ask Ask123: no item'
  run grep -Ec -- 'reopen ar-77|--owner agent add check\(watch\): spend' "$NLOG"
  assert_output 0
  run cat "$ASKLOG"
  assert_output $'show Ask123\nshow Ask123'
  # a pending ask stands too: the decision is with the human
  ASKSTATUS=pending ASKANSWERED='' run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  # NEGATIVE CONTROL: once the answer ages out of TRIAGE_FIX_DAYS, the closed row is reopened
  ASKANSWERED=$(date -d "@$((T0 - 8 * 86400))" +%FT%T%z) run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- 'reopen ar-77' "$NLOG"
  assert_output 1
  # ... and so is it when the queue cannot be read: no ask is found
  : > "$NLOG"; TRIAGE_ITEMS_CMD=false run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- 'reopen ar-77' "$NLOG"
  assert_output 1
  # an agent route reads no recorded ask: its red is a fault to fix (with no closed row, so it is filed and queued)
  export BENCH_BOARD_CMD=false
  : > "$TRIAGE_ROUTES"; route 'watch.: (spend) tripped' agent - 'fix the spend'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  : > "$TRIAGE_ROUTES"; route 'watch.: (spend) tripped' alert - 'pace is their call'
  # NEGATIVE CONTROL: an answer older than TRIAGE_FIX_DAYS has aged out, so this trip gets its item
  : > "$PLOG"; ASKANSWERED=$(date -d "@$((T0 - 8 * 86400))" +%FT%T%z)
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red watch cause:$want --raw "
  # ... and so does one whose ask was cancelled, or that agent-ask cannot show
  : > "$PLOG"; ASKSTATUS=cancelled run "$SUBJECT_TRIAGE" triage
  assert_output --partial '1 queued as red fixes'
  : > "$PLOG"; ASKANSWERED=$(date -d "@$((T0 - 86400))" +%FT%T%z) TRIAGE_ASK_CMD=false run "$SUBJECT_TRIAGE" triage
  assert_output --partial '1 queued as red fixes'
}

# Its tries aged out a window after the last closed, so the pass dropped the pending ask and queued a first item (#6775 review, ar-10954).
@test "triage: an alert route's spent watch keeps its tries and its ask however long its trip lasts" {
  log_triage_setup
  watch spend TRIP -$((30 * 86400)) low
  route 'watch.: (spend) tripped' alert - 'pace is their call'
  local want n
  want=$(printf '%s' 'check(watch):spend' | sha256sum | cut -c1-8)
  # tries <last closed, days ago>: four that closed cancelled, two days apart, the last one final and naming a human-only step
  tries() {
    : > "$ITEMS"
    for n in 1 2 3 4; do
      jq -cn --arg s "ar-$n" --arg t "red watch cause:$want$([ "$n" != 4 ] || echo ' final')" --arg q "$(date -u -d "@$((T0 - ($1 + 8 - 2 * n) * 86400 - 600))" +%FT%TZ)" \
        --arg f "$(date -u -d "@$((T0 - ($1 + 8 - 2 * n) * 86400))" +%FT%TZ)" --arg w "$([ "$n" != 4 ] || echo 'capability: sudo-workstation raise the cap')" \
        '{slug: $s, tags: $t, state: "done", status: "cancelled", queued: $q, finished: $f, cancel_why: $w}' >> "$ITEMS"
    done
  }
  for n in 1 8 20; do
    tries "$n"; : > "$PLOG"
    run "$SUBJECT_TRIAGE" triage
    assert_success
    [ ! -s "$PLOG" ]
    run cut -f1,3 "$XDG_STATE_HOME/agentctl/triage-spent"
    assert_output "$want"$'\t'Ask123
  done
  run grep -c '^post ' "$ASKLOG"
  assert_output 1
  run grep -c '|wait=leave it red: triage asks no more, and its fix items start again only once it clears and trips again|drop=' "$ASKLOG"
  assert_output 1
  run grep -c '^drop ' "$ASKLOG"
  assert_output 0
}

# 2026-11-29 (ar-6326): ar-2692 closed ok on mkt-costs-stale's owned:mkt-27 trip of 2026-11-17, aged out of the
# 7-day items window, and triage filed the same owned red again; it would have every week until mkt-27's due date.
@test "triage: an owned watch item closed ok this trip stands for it after the window, read back past the trip" {
  log_triage_setup
  # the stub keeps --since as agent-queue does: items queued on or after that date
  printf '#!/usr/bin/env bash\necho "$*" >> %q\njq -c --arg s "$2" '"'"'select(.queued[:10] >= $s)'"'"' %q\n' \
    "$SANDBOX/since.log" "$ITEMS" > "$SANDBOX/bin/items-stub"
  watch costs TRIP -$((12 * 86400)) low
  route 'watch.: (costs) tripped' owned:ar-9 - 'its row owns it'
  local want after before
  want=$(printf '%s' 'check(watch):costs' | sha256sum | cut -c1-8)
  after=$(date -u -d "@$((T0 - 8 * 86400))" +%FT%TZ); before=$(date -u -d "@$((T0 - 13 * 86400))" +%FT%TZ)
  jq -cn --arg t "red watch cause:$want" --arg q "$after" \
    '{slug: "ar-1", tags: $t, state: "done", status: "ok", queued: $q, pr: null, merged: null}' >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  # its 35 days of items (TRIAGE_PROVES_DAYS) are read twice: triage_filed (its row) and triage_promote (its item)
  run grep -cxF -- "--since $(date -d "@$((T0 - 35 * 86400))" +%F)" "$SANDBOX/since.log"
  assert_output 2
  # NEGATIVE CONTROL: one closed ok before this trip did not see it, so the red is queued
  : > "$ITEMS"; jq -cn --arg t "red watch cause:$want" --arg q "$before" \
    '{slug: "ar-1", tags: $t, state: "done", status: "ok", queued: $q, pr: null, merged: null}' >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red watch cause:$want --raw "
  # a queue that cannot be read back past the trip skips the row, never the narrow window's answer
  printf '#!/usr/bin/env bash\n[ "$2${3:-}" = %q ] && exit 1\njq -c --arg s "$2" '"'"'select(.queued[:10] >= $s)'"'"' %q\n' \
    "$(date -d "@$((T0 - 35 * 86400))" +%F)" "$ITEMS" > "$SANDBOX/bin/items-stub"
  : > "$PLOG"; run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'cannot read the queue since its trip: no item'
  [ ! -s "$PLOG" ]
}

# 2026-12-05 (ar-6326): mkt-costs-stale's item closed ok on its owned:mkt-27 trip and closed its row; triage
# reopened the row 16 minutes later, and dispatch started the open row again, every few days until mkt-27.
@test "triage: an owned watch item closed ok this trip keeps its closed row closed; an earlier trip's does not" {
  log_triage_setup
  watch costs TRIP -$((12 * 86400)) high   # below high, a closed row is not reopened (ar-10988)
  route 'watch.: (costs) tripped' owned:ar-9 - 'its row owns it'
  local want after before
  want=$(printf '%s' 'check(watch):costs' | sha256sum | cut -c1-8)
  after=$(date -u -d "@$((T0 - 8 * 86400))" +%FT%TZ); before=$(date -u -d "@$((T0 - 13 * 86400))" +%FT%TZ)
  jq -cn --arg t "red watch cause:$want" --arg q "$after" \
    '{slug: "ar-1", tags: $t, state: "done", status: "ok", queued: $q, pr: null, merged: null}' >> "$ITEMS"
  jq -nc '{rows: [], done: [{profile: "personal", project: "agent-runtime", id: "ar-77", closed: "2026-11-14", owner: "agent",
    text: "check(watch): costs tripped since 2026-11-13, expected: old", marker: "id:ar-77 cause:check.watch:costs+tripped+since origin:fleet-bench"}]}' > "$SANDBOX/board.json"
  printf '#!/usr/bin/env bash\ncat %q\n' "$SANDBOX/board.json" > "$SANDBOX/bin/board-stub"; chmod +x "$SANDBOX/bin/board-stub"
  export BENCH_BOARD_CMD=board-stub
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  assert_output --partial "triage: $want (check(watch): costs"
  assert_output --partial 'closed ok this trip, ar-9 owns it: no row'
  run grep -Ec -- 'reopen ar-77|--owner agent add check\(watch\): costs' "$NLOG"
  assert_output 0
  # NEGATIVE CONTROL: one closed ok before this trip did not see it, so the closed row is reopened
  : > "$ITEMS"; jq -cn --arg t "red watch cause:$want" --arg q "$before" \
    '{slug: "ar-1", tags: $t, state: "done", status: "ok", queued: $q, pr: null, merged: null}' >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- 'reopen ar-77' "$NLOG"
  assert_output 1
  # ... and so is one that failed this trip
  : > "$NLOG"; : > "$ITEMS"; jq -cn --arg t "red watch cause:$want" --arg q "$after" \
    '{slug: "ar-1", tags: $t, state: "done", status: "failed", queued: $q, pr: null, merged: null}' >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- 'reopen ar-77' "$NLOG"
  assert_output 1
}

# 2026-11-20 (ar-4064): tries were counted over the whole TRIAGE_FIX_DAYS window, so a watch that
# cleared and tripped again found both tries spent by the last trip: 12 of 22 tripped watches,
# release-links and alertmanager-fleet among them, had no owner.
@test "triage: a watch's tries count per trip, so a re-trip gets an owner and two misses in one trip are spent" {
  log_triage_setup
  watch links TRIP -25200 high
  route 'watch.: (links) tripped' agent fix-red 'fix the source each line names'
  local want this before
  want=$(printf '%s' 'check(watch):links' | sha256sum | cut -c1-8)
  this=$(date -u -d "@$((T0 - 3600))" +%FT%TZ); before=$(date -u -d "@$((T0 - 90000))" +%FT%TZ)
  watch_item() { jq -cn --arg t "red watch cause:$want" --arg slug "$1" --arg st "$2" --arg q "$3" \
    '{slug: $slug, tags: $t, state: "done", status: $st, queued: $q, pr: null, merged: null}' >> "$ITEMS"; }
  # two tries that did not hold an earlier trip: this trip still gets its first, with no retry:
  watch_item ar-1 failed "$before"; watch_item ar-2 cancelled "$before"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  refute_output --partial 'for the human'
  [ ! -s "$BOARD.agent-runtime" ]
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red watch cause:$want --raw "
  # one try this trip: the retry names it, not the earlier trip's
  : > "$PLOG"; watch_item ar-3 failed "$this"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red watch cause:$want retry:ar-3 --raw "
  # two tries this trip that did not hold get the escalation, this trip's own slugs named
  : > "$PLOG"; watch_item ar-4 cancelled "${this%Z}.5Z"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --model opus --tags red watch cause:$want escalate retry:ar-3,ar-4 --raw "
  # the escalation failed too: one final item, this trip's slugs named
  : > "$PLOG"; watch_item ar-5 cancelled "${this%Z}.7Z"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --model opus --tags red watch cause:$want final retry:ar-3,ar-4,ar-5 --raw "
  # an earlier trip's final item is no final of this trip
  : > "$PLOG"
  jq -cn --arg t "red watch cause:$want final" --arg q "$before" '{slug: "ar-0", tags: $t, state: "done", status: "cancelled", queued: $q}' >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp " final retry:ar-3,ar-4,ar-5 --raw "
  # NEGATIVE CONTROL: the final item failed too, so the trip is spent: no fifth item, no ask (it named no
  # human-only step), and the red stays its agent row (ar-4018), never a human row
  : > "$PLOG"
  jq -cn --arg t "red watch cause:$want final" --arg q "${this%Z}.9Z" '{slug: "ar-6", tags: $t, state: "done", status: "cancelled", queued: $q, note: "a flaky source"}' >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  refute_output --partial 'queued as red fixes'
  [ ! -s "$ASKLOG" ]
  refute_output --partial 'for the human'
  [ ! -s "$PLOG" ]
  [ ! -s "$BOARD.agent-runtime" ]
  run grep -c 'check(watch): links tripped' "$BOARD"
  assert_output 1
}

# ar-6249: a manifest's `row:` names the row a trip files, and the trip day in its key makes each trip its own row
@test "triage: a watch with row: fix(tests) files one fix(tests) row a trip, refreshes it, and files a new one on a re-trip" {
  triage_setup
  watch tests-x TRIP -25200 high
  parses 'fix(tests): x' fix tests x
  echo 'row: fix(tests)  # the fix row a flip files' >> "$TRIAGE_WATCHES/tests-x.yaml"
  local day old oid
  day=$(date -d "@$((T0 - 25200))" +%F)
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c "fix(tests): tests-x flipped red $day" "$BOARD"
  assert_output 1
  run grep -c -- "--owner agent add fix(tests): tests-x flipped red $day .*--detail expected: tests-x is healthy" "$NLOG"
  assert_output 1
  run grep -c 'check(watch)' "$BOARD"
  assert_output 0
  # a second pass on the same trip adds no row
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- '--owner agent add' "$NLOG"
  assert_output 1
  # a re-trip on another day files a new row; the earlier trip's row, no longer red, closes with a run proof
  old=$day; oid=$(grep -o "flipped red $old.*<!-- id:ar-[0-9]*" "$BOARD" | grep -o 'ar-[0-9]*$')
  printf '%s' $((T0 - 200000)) > "$TRIAGE_WATCH_STATE/tests-x.since"
  day=$(date -d "@$((T0 - 200000))" +%F)
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- '--owner agent add' "$NLOG"
  assert_output 2
  run grep -c "fix(tests): tests-x flipped red $day" "$BOARD"
  assert_output 1
  run grep -c "flipped red $old" "$BOARD"
  assert_output 0
  run grep -c -- "--owner agent done $oid --proof run:fleet-bench-triage-" "$NLOG"
  assert_output 1
}

@test "triage: a watch whose row: is not a <type>(<area>) prefix files the check(watch) row" {
  triage_setup
  watch tests-y TRIP -25200 high
  echo 'row: Fix tests' >> "$TRIAGE_WATCHES/tests-y.yaml"
  # a prefix another row kind owns would be closed on that kind's signal: the plain row too
  watch tests-z TRIP -25200 high
  parses 'fix(logs): x' fix logs x
  echo 'row: fix(logs)' >> "$TRIAGE_WATCHES/tests-z.yaml"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'check(watch): tests-[yz] tripped since' "$BOARD"
  assert_output 2
}

@test "triage: a row: watch still red with no readable since keeps its row; once it recovers the row closes" {
  triage_setup
  watch tests-x TRIP -25200 high
  parses 'fix(tests): x' fix tests x
  echo 'row: fix(tests)' >> "$TRIAGE_WATCHES/tests-x.yaml"
  board_row ' ' "fix(tests): tests-x flipped red $(date -d "@$((T0 - 25200))" +%F), expected: tests-x is healthy."
  rm "$TRIAGE_WATCH_STATE/tests-x.since"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'retire: fix(tests)'
  printf ERROR > "$TRIAGE_WATCH_STATE/tests-x.state"
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'retire: fix(tests)'
  # NEGATIVE CONTROL: at OK the same row is a recovered red
  printf OK > "$TRIAGE_WATCH_STATE/tests-x.state"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --partial 'retire: fix(tests): tests-x flipped red'
}

# 2026-11-27 (ar-6018): tries count per trip, so a watch whose fixes kept merging and not holding got a fresh fix
# item every trip: fleet-liveness had 12 came-back fixes in 7 days and dotfiles-gate-budget 11.
# 2026-12-07: a cause item a day while the last held 24h gave one watch 9 merged fixes in 7 days, still red.
# free-routes keyed every route on its name, so four different NIM routes failing in a week read as
# one fix that kept coming back (ar-9891); its FAIL lines now key one cause a failing route (ar-10551).
@test "triage: a watch keyed on its FAIL subjects: another route failing after two closes is a new cause, not a loop" {
  log_triage_setup
  watch free-routes TRIP -25200 high
  route 'watch.: (free-routes) tripped' agent fix-red 'fix the route the FAIL line names'
  local glm step old older
  glm=$(printf '%s' 'check(watch):free-routes red:FAIL free-glm' | sha256sum | cut -c1-8)
  step=$(printf '%s' 'check(watch):free-routes red:FAIL free-step' | sha256sum | cut -c1-8)
  old=$(date -u -d "@$((T0 - 90000))" +%FT%TZ); older=$(date -u -d "@$((T0 - 180000))" +%FT%TZ)
  fix_item() { jq -cn --arg t "red watch cause:$glm" --arg slug "$1" --arg q "$2" --arg pr "$3" \
    '{slug: $slug, tags: $t, state: "done", status: "ok", queued: $q, finished: $q, pr: $pr, merged: "abc"}' >> "$ITEMS"; }
  # two merged fixes of free-glm before this trip
  fix_item ar-1 "$older" o/r#5; fix_item ar-2 "$old" o/r#6
  # this trip free-step fails: its own cause, a fresh first try with no loop owner
  printf 'TRIP exit 1 (want 0)\nPASS free-glm (glm-5)\n  chat    FAIL: 000 in 120s\nFAIL free-step (step-5-preview): chat\n' \
    > "$TRIAGE_WATCH_STATE/free-routes.out"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red watch cause:$step --raw "
  # NEGATIVE CONTROL: free-glm failing again is the fix that came back: one cause item naming both closes
  : > "$PLOG"
  printf 'TRIP exit 1 (want 0)\nFAIL free-glm (glm-5): chat\n' > "$TRIAGE_WATCH_STATE/free-routes.out"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --model opus --tags red watch cause:$glm cause retry:ar-1,ar-2 --raw "
}

@test "triage: a red that came back after two closes in the window is a loop: one cause item, then nothing more but one ask" {
  log_triage_setup
  watch links TRIP -25200 high
  route 'watch.: (links) tripped' agent fix-red 'fix the source each line names'
  local want old older ancient
  want=$(printf '%s' 'check(watch):links' | sha256sum | cut -c1-8)
  old=$(date -u -d "@$((T0 - 90000))" +%FT%TZ); older=$(date -u -d "@$((T0 - 180000))" +%FT%TZ)
  ancient=$(date -u -d "@$((T0 - 8 * 86400))" +%FT%TZ)
  # fix_item <slug> <queued and finished> <pr> [extra tags] [state]: a fix of this cause, merged unless it names no PR
  fix_item() { jq -cn --arg t "red watch cause:$want${4:+ $4}" --arg slug "$1" --arg q "$2" --arg pr "$3" --arg st "${5:-done}" \
    '{slug: $slug, tags: $t, state: $st, status: "ok", queued: $q, finished: (if $st == "done" then $q else null end),
      pr: (if $pr == "" then null else $pr end), merged: (if $pr == "" then null else "abc" end)}' >> "$ITEMS"; }
  # one merged fix before this trip is a per-trip first try, as before
  fix_item ar-1 "$older" o/r#5
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red watch cause:$want --raw "
  # a second item recording the same PR (one landing closed both) and one merged 8 days ago are no second fix
  : > "$PLOG"; fix_item ar-2 "${older%Z}.5Z" o/r#5; fix_item ar-0 "$ancient" o/r#4
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  refute_output --partial ' cause retry:'
  # two merged fixes it came back after: one cause item on the escalation model, naming both
  : > "$PLOG"; fix_item ar-3 "$old" o/r#6
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --model opus --tags red watch cause:$want cause retry:ar-1,ar-3 --raw "
  [ "$(grep -c . "$PLOG")" = 1 ]
  # its brief reads both PRs from the queue, once each, oldest first
  run "$SUBJECT_TRIAGE" triage --backs "$want" $((T0 - 25200))
  assert_success
  assert_output "$(printf 'ar-1\to/r#5\t%s\nar-3\to/r#6\t%s' "$older" "$old")"
  # given its watch, the probe output file follows, when the watch has one
  echo 'red: x' > "$TRIAGE_WATCH_STATE/links.out"
  run "$SUBJECT_TRIAGE" triage --backs "$want" $((T0 - 25200)) links
  assert_line --index 2 "$(printf 'probe\t%s' "$TRIAGE_WATCH_STATE/links.out")"
  # NEGATIVE CONTROL: with the cause branch off (a bar no watch reaches), the same queue gets a fresh per-trip item
  : > "$PLOG"
  TRIAGE_CAUSE_BACKS=99 run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red watch cause:$want --raw "
  # a further trip while the cause item is open queues nothing
  : > "$PLOG"; fix_item ar-9 "$(date -u -d "@$((T0 - 3600))" +%FT%TZ)" '' cause queued
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  refute_output --partial 'queued as red fixes'
  # its cause item closed and the red is back: a loop no fix reaches, so no item at all; spent at once, one ask
  : > "$ITEMS"; fix_item ar-1 "$older" o/r#5; fix_item ar-3 "$old" o/r#6
  fix_item ar-4 "$(date -u -d "@$((T0 - 86400))" +%FT%TZ)" o/r#7 cause
  jq -c 'if .slug == "ar-4" then .note = "the bound counts idle hours" else . end' "$ITEMS" > "$ITEMS.new" && mv "$ITEMS.new" "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  run grep -c '^post ' "$ASKLOG"
  assert_output 1
  grep -qE "came back after 3 closes in [0-9]+ days \(ar-1 o/r#5, ar-3 o/r#6, ar-4 o/r#7\), then after ar-4, its one root-cause item" "$ASKLOG"
  grep -q "What ar-4 found: the bound counts idle hours" "$ASKLOG"
  grep -q -- "--blocker fleet-bench/triage:links " "$ASKLOG"
  run cut -f1 "$XDG_STATE_HOME/agentctl/triage-spent"
  assert_output "$want"
  # the next pass keeps that ask: no post, no item
  : > "$ASKLOG"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  [ ! -s "$ASKLOG" ]
  # an owner that closed cancelled did no root-cause pass: one more owner, no ask
  : > "$ITEMS"; rm -f "$XDG_STATE_HOME/agentctl/triage-spent"
  fix_item ar-1 "$older" o/r#5; fix_item ar-3 "$old" o/r#6
  fix_item ar-4 "$(date -u -d "@$((T0 - 86400))" +%FT%TZ)" '' cause
  jq -c 'if .slug == "ar-4" then .status = "cancelled" else . end' "$ITEMS" > "$ITEMS.new" && mv "$ITEMS.new" "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --model opus --tags red watch cause:$want cause retry:ar-1,ar-3 --raw "
  [ ! -s "$ASKLOG" ]
  : > "$PLOG"
  # a close with no merge (the red cleared on its own) is a close it came back after too, listed with no PR
  : > "$ITEMS"; rm -f "$XDG_STATE_HOME/agentctl/triage-spent"
  fix_item ar-1 "$older" ''; fix_item ar-3 "$old" o/r#6
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --model opus --tags red watch cause:$want cause retry:ar-1,ar-3 --raw "
  run "$SUBJECT_TRIAGE" triage --backs "$want" $((T0 - 25200))
  assert_output "$(printf 'ar-1\t-\t%s\nar-3\to/r#6\t%s' "$older" "$old")"
}

# ar-9099: playground-nightly's stale run (11-29), a quarantine (12-09) and two budget failures (12-11) were one
# cause keyed on the watch name, so the stale spell's loop owner answered the 12-11 failure and no fix was filed.
@test "triage: a watch red is keyed on its RED lines less their numbers, so a new failure files a fix item" {
  log_triage_setup
  watch nightly TRIP -25200 high
  route 'watch.: (nightly) tripped' agent fix-red 'fix the failed run'
  local u='https://github.com/o/r/actions/runs' stale failed old older
  # cause_of <RED line>: the cause triage keys that evidence on, a hex id H and each number N (Sed::red_key)
  cause_of() { printf '%s' "check(watch):nightly red:$(sed -E 's/\b[0-9a-f]{7,}\b/H/g; s/[0-9]+/N/g' <<<"$1")" | sha256sum | cut -c1-8; }
  stale=$(cause_of "RED Tests (all) on main: green 31 h ago $u/46231564823")
  failed=$(cause_of "RED Tests (all) on main: failure (last green 2026-12-10, 1 red since) $u/48724962381")
  [ "$stale" != "$failed" ]
  old=$(date -u -d "@$((T0 - 90000))" +%FT%TZ); older=$(date -u -d "@$((T0 - 180000))" +%FT%TZ)
  fix_item() { jq -cn --arg t "red watch cause:$stale${4:+ $4}" --arg slug "$1" --arg q "$2" --arg pr "$3" \
    '{slug: $slug, tags: $t, state: "done", status: "ok", queued: $q, finished: $q, pr: $pr, merged: "abc"}' >> "$ITEMS"; }
  # the stale red came back after two merged fixes and its cause item: spent, one ask, no item
  fix_item ar-1 "$older" o/r#5; fix_item ar-3 "$old" o/r#6
  fix_item ar-4 "$(date -u -d "@$((T0 - 86400))" +%FT%TZ)" o/r#7 cause
  printf 'TRIP exit 1 (want 0)\nRED Tests (all) on main: green 31 h ago %s/46231564823\n' "$u" > "$TRIAGE_WATCH_STATE/nightly.out"
  run "$SUBJECT_TRIAGE" triage --causes
  assert_output --partial "cause:$stale"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  run grep -c '^post ' "$ASKLOG"
  assert_output 1
  run cut -f1 "$XDG_STATE_HOME/agentctl/triage-spent"
  assert_output "$stale"
  # the same RED line with a new run id and age is the same red: one key, still spent, no post, no item
  : > "$ASKLOG"
  printf 'TRIP exit 1 (want 0)\nRED Tests (all) on main: green 55 h ago %s/46239999999\n' "$u" > "$TRIAGE_WATCH_STATE/nightly.out"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  [ ! -s "$ASKLOG" ]
  run cut -f1 "$XDG_STATE_HOME/agentctl/triage-spent"
  assert_output "$stale"
  # a failed run is another RED line: a new cause with no tries and no closes, so it files a fix item
  printf 'TRIP exit 1 (want 0)\nRED Tests (all) on main: failure (last green 2026-12-10, 1 red since) %s/48724962381\nOK  Soak (all) on main: green 9 h ago %s/48738337172\n' "$u" "$u" > "$TRIAGE_WATCH_STATE/nightly.out"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red watch cause:$failed --raw "
  refute_output --partial 'retry:'
  run grep -c '^post ' "$ASKLOG"
  assert_failure
}

# 2026-12-17 (ar-10035, ar-10222): fleet-homes-ready tripped on three homes with three unrelated faults, each fix
# held, and its probe printed plain `<home>: not ready:` lines, so all three were one cause "coming back" and its
# loop asked the human. Its probe (fleet-node peers --homes) prints OK/RED stage lines, keyed one cause a RED line.
@test "triage: an aggregate watch's homes are separate causes: three homes each fixed once ask no one; a repeat on one home is one cause" {
  log_triage_setup
  watch homes TRIP -25200 high
  route 'watch.: (homes) tripped' agent fix-red 'fix the home each RED line names'
  local older old
  older=$(date -u -d "@$((T0 - 180000))" +%FT%TZ); old=$(date -u -d "@$((T0 - 90000))" +%FT%TZ)
  # trips <line>...: the probe's evidence, one OK or RED stage line a home
  trips() { { echo 'TRIP exit 1 (want 0)'; printf '%s\n' "$@"; } > "$TRIAGE_WATCH_STATE/homes.out"; }
  # cause_now: the cause tag a pass with no items queues the red under (fleet-bench's own key, not a copy of it)
  cause_now() { : > "$PLOG"; : > "$ITEMS"; "$SUBJECT_TRIAGE" triage >/dev/null 2>&1; sed -nE 's/.* cause:([0-9a-f]{8}) .*/\1/p' "$PLOG"; }
  local ctl main razer
  # the row says which home is red, not the last line, a lease-ready one
  trips 'OK  ctl: lease-ready' 'RED razer: not ready: the kernel OOM-killed in this user slice 1 time(s) in the last 24 h' 'OK  main: lease-ready'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output --partial 'why: RED razer: not ready'
  trips 'RED ctl: has published no lease readiness (fleet-node publish there)' 'OK  main: lease-ready' 'OK  razer: lease-ready'
  ctl=$(cause_now)
  trips 'OK  ctl: lease-ready' 'RED main: not ready: forge fetch and store ls-remote failed' 'OK  razer: lease-ready'
  main=$(cause_now)
  trips 'OK  ctl: lease-ready' 'OK  main: lease-ready' 'RED razer: not ready: the kernel OOM-killed in this user slice 1 time(s) in the last 24 h, the newest at 12-16 20:10'
  razer=$(cause_now)
  [ -n "$ctl" ] && [ -n "$main" ] && [ -n "$razer" ]
  [ "$ctl" != "$main" ] && [ "$main" != "$razer" ] && [ "$ctl" != "$razer" ]
  # done_item <slug> <queued and finished> <pr> <cause>: a fix that held, closed ok and merged
  done_item() { jq -cn --arg t "red watch cause:$4" --arg slug "$1" --arg q "$2" --arg pr "$3" \
    '{slug: $slug, tags: $t, state: "done", status: "ok", queued: $q, finished: $q, pr: $pr, merged: "abc"}' >> "$ITEMS"; }
  # ctl and main each tripped once and were fixed; razer trips now: a first try of its own, no loop, no ask
  : > "$PLOG"; : > "$ITEMS"; : > "$ASKLOG"
  done_item ar-1 "$older" o/r#5 "$ctl"; done_item ar-2 "$old" o/r#6 "$main"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red watch cause:$razer --raw "
  refute_output --partial ' cause retry:'
  [ ! -s "$ASKLOG" ]
  # NEGATIVE CONTROL: razer itself came back after two fixes, with another count and time: one cause, a loop
  : > "$PLOG"; : > "$ITEMS"
  done_item ar-1 "$older" o/r#5 "$razer"; done_item ar-2 "$old" o/r#6 "$razer"
  trips 'OK  ctl: lease-ready' 'OK  main: lease-ready' 'RED razer: not ready: the kernel OOM-killed in this user slice 3 time(s) in the last 24 h, the newest at 12-17 04:10'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --model opus --tags red watch cause:$razer cause retry:ar-1,ar-2 --raw "
}

# ar-4064: one row whose board add failed returned from board_upsert, so the pass queued no red fix.
@test "triage: a row whose board write fails is skipped alone, and the pass still queues its red fixes" {
  log_triage_setup
  lock_route
  watch links TRIP -25200 high
  route 'watch.: (links) tripped' agent fix-red 'fix the links'
  printf '#!/usr/bin/env bash\n[ "$5" = add ] && [[ "$6" == *"check(watch): links"* ]] && exit 1\nexec notes "$@"\n' > "$SANDBOX/bin/notes-flaky"
  chmod +x "$SANDBOX/bin/notes-flaky"
  BENCH_NOTES_CMD=notes-flaky run "$SUBJECT_TRIAGE" triage
  assert_failure
  assert_output --partial 'add failed for check(watch): links'
  assert_output --partial '1 queued as red fixes'
  # the failed write is the last line, which fleet-dispatch names a failed triage by (ar-5583)
  assert_equal "${lines[-1]}" 'fleet-bench: board write failed for check(watch): links tripped since'
  run grep -c 'fix(logs): alpha error' "$BOARD"
  assert_output 1
  run cat "$PLOG"
  assert_output --regexp "--tags red cause:$(cause_of) --raw "
  run outcome
  assert_output --partial FAILED
}

# ar-6158: the board's daily cap turns a check row away with exit 6, which is a held row, not a failed one.
@test "triage: a check row the board's daily cap refuses is said and left for the next pass, no failure" {
  log_triage_setup
  lock_route
  watch links TRIP -25200 high
  route 'watch.: (links) tripped' agent fix-red 'fix the links'
  printf '#!/usr/bin/env bash\n[ "$5" = add ] && [[ "$6" == *"check(watch): links"* ]] && exit 6\nexec notes "$@"\n' > "$SANDBOX/bin/notes-capped"
  chmod +x "$SANDBOX/bin/notes-capped"
  BENCH_NOTES_CMD=notes-capped run "$SUBJECT_TRIAGE" triage
  assert_output --partial "check(watch): links tripped since: the board refused this row (a pause or the intake gate); the next pass tries it again"
  assert_output --partial '1 queued as red fixes'
  # the exit 1 test above is the control: any other exit is still a failed add
  refute_output --partial 'add failed for check(watch): links'
  assert_output --partial "1 held by the board's daily cap"
  run outcome
  refute_output --partial FAILED
}

# Exit 4: notes sent the row to the outbox, where inbox-triage files it (QUEUE.md "Doors"); that is no row
# yet, and no failed write. The stub fakes the exit (notes' own routing is cargo's ptask_writer tests), so this holds
# only fleet-bench's handling of it.
@test "triage: a row notes sends to the outbox for triage to judge is said, not a failed write" {
  log_triage_setup
  lock_route
  watch links TRIP -25200 high
  route 'watch.: (links) tripped' agent fix-red 'fix the links'
  printf '#!/usr/bin/env bash\n[ "$5" = add ] && [[ "$6" == *"check(watch): links"* ]] && exit 4\nexec notes "$@"\n' > "$SANDBOX/bin/notes-judged"
  chmod +x "$SANDBOX/bin/notes-judged"
  BENCH_NOTES_CMD=notes-judged run "$SUBJECT_TRIAGE" triage
  assert_output --partial "check(watch): links tripped since: sent to the outbox, where inbox-triage files it"
  assert_output --partial '1 queued as red fixes'
  # the exit 1 test above is the control: any other exit is still a failed add
  refute_output --partial 'add failed for check(watch): links'
  run outcome
  refute_output --partial FAILED
}

# ar-8684: exit 4 with "inboxed earlier" is a key an open outbox line or a triage drop of the same incident within a week already
# stands for: nothing was written, so the tripped watch has no row, and the pass says so by its key. The
# row-less watch gets no red item, and says that too (a silent skip hid playground-nightly).
@test "triage: a tripped watch held as inboxed earlier is named with its hold and its missing row" {
  log_triage_setup
  lock_route
  watch links TRIP -25200 high
  route 'watch.: (links) tripped' agent fix-red 'fix the links'
  printf '#!/usr/bin/env bash\nif [ "$5" = add ] && [[ "$6" == *"check(watch): links"* ]]; then echo "inboxed earlier: check(watch): links tripped since"; exit 4; fi\nexec notes "$@"\n' > "$SANDBOX/bin/notes-held"
  chmod +x "$SANDBOX/bin/notes-held"
  BENCH_NOTES_CMD=notes-held run "$SUBJECT_TRIAGE" triage
  assert_output --partial "check(watch): links tripped since: held, notes says 'inboxed earlier: check(watch): links tripped since': it has no new row: a line for it waits in the outbox or was turned away"
  assert_output --partial "triage: check(watch): links tripped since has no open board row, so no red item yet"
  refute_output --partial 'add failed for check(watch): links'
  run outcome
  refute_output --partial FAILED
}

# ar-11377: a red's own row parked in `## Waiting` is not on the board's list, so triage adds it and notes refuses the
# twin, naming the row on stderr. Two such rows failed every dispatch pass of 2026-12-22.
@test "triage: a red the board refuses as a twin of an open row it names is covered: the row's id is said and the pass is not FAILED" {
  log_triage_setup
  lock_route
  watch links TRIP -25200 high
  route 'watch.: (links) tripped' agent fix-red 'fix the links'
  cat > "$SANDBOX/bin/notes-twin" <<'NT'
#!/usr/bin/env bash
[ "$5" = add ] && [[ "$6" == *"check(watch): links"* ]] && {
  echo 'already open on /x/README.md by cause check.watch:links+tripped+since: - [ ] #from/fleet-bench check(watch): links tripped since 2026-10-01 #after/hc-2328 <!-- id:ar-777 filed:2026-10-01 cause:check.watch:links+tripped+since origin:fleet-bench -->' >&2; exit 3; }
exec notes "$@"
NT
  chmod +x "$SANDBOX/bin/notes-twin"
  BENCH_NOTES_CMD=notes-twin run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'triage: open row ar-777 covers check(watch): links tripped since, so no new row'
  assert_output --partial '1 owned already'
  refute_output --partial 'board write failed'
  # it has a row, so it is not said to have none, and its gate keeps it: no red item
  refute_output --partial 'check(watch): links tripped since has no open board row'
  run grep -c 'links' "$PLOG"
  assert_output 0
  run outcome
  refute_output --partial FAILED
}

# ar-11377: notes finds a twin in either lane, but an unstarted copy on the human sheet is nobody's work and triage_twins
# drops it only once an agent row exists (ar-6265), so it covers nothing: the pass stays FAILED and names it.
@test "triage: a red refused as a twin of an unstarted human-sheet copy is a failed write that names the copy, not covered" {
  log_triage_setup
  lock_route
  watch links TRIP -25200 high
  route 'watch.: (links) tripped' agent fix-red 'fix the links'
  row='check(watch): links tripped since 2026-10-01'
  printf 'board.md\t9\t%s\t- [ ] %s <!-- %s -->\n' "$row" "$row" "$(caused "$row" ar-778)" > "$BOARD.agent-runtime"
  cat > "$SANDBOX/bin/notes-twin" <<'NT'
#!/usr/bin/env bash
[ "$5" = add ] && [[ "$6" == *"check(watch): links"* ]] && {
  echo 'already open on /x/README.md by cause check.watch:links+tripped+since: - [ ] check(watch): links tripped since 2026-10-01 <!-- id:ar-778 filed:2026-10-01 cause:check.watch:links+tripped+since origin:fleet-bench -->' >&2; exit 3; }
exec notes "$@"
NT
  chmod +x "$SANDBOX/bin/notes-twin"
  BENCH_NOTES_CMD=notes-twin run "$SUBJECT_TRIAGE" triage
  assert_output --partial 'check(watch): links tripped since: refused as a twin of ar-778, an unstarted copy on the human sheet, so it has no agent row'
  assert_output --partial 'board write failed for check(watch): links tripped since'
  refute_output --partial 'open row ar-778 covers'
  run outcome
  assert_output --partial FAILED
}

# ar-4296: an add runs only for a key with no open row and passes that key, so a twin refusal (exit 3) that names
# no row leaves this red with no row and no item: a failed write, never counted filed.
@test "triage: a check row the board takes for a twin of a row it does not name is a failed write, not filed" {
  log_triage_setup
  lock_route
  watch links TRIP -25200 high
  route 'watch.: (links) tripped' agent fix-red 'fix the links'
  printf '#!/usr/bin/env bash\n[ "$5" = add ] && [[ "$6" == *"check(watch): links"* ]] && { echo "near-duplicate of an open row" >&2; exit 3; }\nexec notes "$@"\n' > "$SANDBOX/bin/notes-twin"
  chmod +x "$SANDBOX/bin/notes-twin"
  BENCH_NOTES_CMD=notes-twin run "$SUBJECT_TRIAGE" triage
  assert_output --partial "check(watch): links tripped since: the board took it for a twin of another open row and named none, so it has no row"
  assert_output --partial 'board write failed for check(watch): links tripped since'
  refute_output --partial "held by the board's daily cap"
  run outcome
  assert_output --partial FAILED
  # negative control: the same red with no twin files its row and fails nothing
  BENCH_NOTES_CMD=notes run "$SUBJECT_TRIAGE" triage
  refute_output --partial 'board write failed'
  run grep -c -- '--key check(watch): links tripped since$' "$NLOG"
  assert_output 1
  run outcome
  refute_output --partial FAILED
}

# 2026-12-01: the agent board refuses a session's add whose title is over 80 chars, and triage added each
# red's whole finding as its title, so every row of a pass failed. The title is now the key and its state,
# and the rest of the finding is the row's detail line.
@test "triage: a long finding is filed with a short title and the rest on its detail line" {
  log_triage_setup
  lock_route
  watch links TRIP -25200 high
  route 'watch.: (links) tripped' agent fix-red 'fix the links'
  run "$SUBJECT_TRIAGE" triage
  refute_output --partial 'board write failed'
  run grep -E -- '--owner agent add check\(watch\): links tripped since [0-9-]+ #size/[a-z]+ #[a-z]+ --detail expected: ' "$NLOG"
  assert_success
  # the whole finding is no row's title
  run grep -E -- '--owner agent add check\(watch\): links tripped since [0-9-]+, expected' "$NLOG"
  assert_failure
  run outcome
  refute_output --partial FAILED
  # a re-trip moves the title, and the edit adds no second detail line: the row's title holds no rest
  printf '%s' $((T0 - 200000)) > "$TRIAGE_WATCH_STATE/links.since"
  : > "$NLOG"
  run "$SUBJECT_TRIAGE" triage
  run grep -E -- "--owner agent edit .* --text check\(watch\): links tripped since $(date -d "@$((T0 - 200000))" +%F) #size/s$" "$NLOG"
  assert_success
  # negative control: a title notes cuts short of the key cannot be found by its key, so it is a failed write
  printf '#!/usr/bin/env bash\n[ "$5" = propose ] && { echo "check(watch): li"; exit 0; }\nexec notes "$@"\n' > "$SANDBOX/bin/notes-cut"
  chmod +x "$SANDBOX/bin/notes-cut"
  : > "$BOARD"; : > "$NLOG"
  BENCH_NOTES_CMD=notes-cut run "$SUBJECT_TRIAGE" triage
  assert_output --partial "notes gave no title of the board's length that keeps its key"
  assert_output --partial 'board write failed for check(watch): links tripped since'
  run grep -c -- '--owner agent add check(watch): links' "$NLOG"
  assert_output 0
}

# ar-5747: a key's open row aimed at a later release is its row: read from the open release alone it was
# missing, the add was refused as its twin, and every pass read FAILED (three check rows placed at v0.3.1).
@test "triage: a key's open row aimed at a later release is edited in place, with no add and no failure" {
  log_triage_setup
  lock_route
  watch links TRIP -25200 high
  route 'watch.: (links) tripped' agent fix-red 'fix the links'
  printf '#!/usr/bin/env bash\n[ "$5" = add ] && [[ "$6" == *"check(watch): links"* ]] && { echo "near-duplicate of an open row" >&2; exit 3; }\nexec notes "$@"\n' > "$SANDBOX/bin/notes-twin"
  chmod +x "$SANDBOX/bin/notes-twin"
  printf 'board.md\t9\tcheck(watch): links tripped since 2026-10-01, expected: old.\t- [ ] check(watch): links tripped since 2026-10-01, expected: old. <!-- id:ar-777 cause:check.watch:links+tripped+since origin:fleet-bench -->\tv9.9.9\n' > "$BOARD.later"
  BENCH_NOTES_CMD=notes-twin run "$SUBJECT_TRIAGE" triage
  refute_output --partial 'board write failed'
  run grep -c -- '--owner agent edit ar-777 --text check(watch): links tripped since' "$NLOG"
  assert_output 1
  # the old row held the whole finding in its title: the edit cuts it and moves the rest to a detail line
  run grep -Ec -- '--owner agent edit ar-777 --text check\(watch\): links tripped since [0-9-]+ #size/s --detail expected: ' "$NLOG"
  assert_output 1
  run grep -c -- '--owner agent add check(watch): links' "$NLOG"
  assert_output 0
  run outcome
  refute_output --partial FAILED
  # negative control: with no such row the add is refused as a twin and the pass fails
  rm "$BOARD.later"
  BENCH_NOTES_CMD=notes-twin run "$SUBJECT_TRIAGE" triage
  assert_output --partial 'board write failed for check(watch): links tripped since'
}

@test "triage: a dispatch hold or an unreadable queue queues nothing, and the row still files" {
  log_triage_setup
  lock_route
  TRIAGE_HOLD_CMD=false run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
  run grep -c 'fix(logs): alpha error' "$BOARD"
  assert_output 1
  TRIAGE_ITEMS_CMD=false run "$SUBJECT_TRIAGE" triage
  assert_success
  [ ! -s "$PLOG" ]
}

@test "triage: no count of a day's fixes stops a route, a ninth is queued; two rows of one cause are one item" {
  log_triage_setup
  lock_route
  today=$(date -u -d "@$T0" +%F)
  jq -cn --arg d "${today}T01:00:00Z" 'range(8) | {tags: "red cause:other\(.)", state: "done", queued: $d}' > "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ "$(grep -c . "$PLOG")" = 1 ]
  : > "$PLOG"; : > "$ITEMS"
  triage_setup_two() { watch one TRIP -25200 high; watch two TRIP -25200 high; }
  triage_setup_two
  printf 'check.watch.: [ot][nw][eo] tripped\tagent\t-\tshared\t-\n' > "$TRIAGE_ROUTES"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ "$(grep -c . "$PLOG")" = 1 ]
  : > "$PLOG"
  printf 'check.watch.: (one|two) tripped\tagent\t-\tshared\t-\n' > "$TRIAGE_ROUTES"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  [ "$(grep -c . "$PLOG")" = 2 ]
}

# ar-9015: the ask for a spent red carries what the watch says now, apart from the owner's past-cause note
@test "triage: a spent red's ask context carries the watch's output now, and says (no watch output) when it has none" {
  log_triage_setup
  source "$SUBJECT_TRIAGE"
  mkdir -p "$TRIAGE_WATCH_STATE"
  printf 'Tests (all) failed\nrun 48724962381\t3 red\n' > "$TRIAGE_WATCH_STATE/alpha.out"
  : > "$ASKLOG"
  run triage_spent_ask c1 'check(watch): alpha tripped since 2026-12-10' ar-1 '[]' sudo-workstation ar-9 'the schedule was paused'
  assert_success
  run grep -c 'What the watch says now: Tests (all) failed run 48724962381 3 red' "$ASKLOG"
  assert_output 1
  # negative control: a watch with no output file says so
  rm "$TRIAGE_WATCH_STATE/alpha.out"; : > "$ASKLOG"
  run triage_spent_ask c1 'check(watch): alpha tripped since 2026-12-10' ar-1 '[]' sudo-workstation ar-9 'the schedule was paused'
  assert_success
  run grep -c 'What the watch says now: (no watch output)' "$ASKLOG"
  assert_output 1
}

# 2026-12-20 (ar-10761): the spent line named one key of its cause, so fleet-dispatch suggest told the cause's other rows "triage queues it".
@test "triage: the spent file lists every key of a spent cause in a 4th column; a key of no cause is its own" {
  log_triage_setup
  source "$SUBJECT_TRIAGE"
  local routed spent
  routed=$'k1\t_\t_\tagent\tc1\t-\nk2\t_\t_\tagent\tc1\t-\nk1\t_\t_\tagent\tc1\t-\nk3\t_\t_\tagent\t-\t-'
  spent=$'c1\tk1\tA1\nk3\tk3\t'
  run triage_spent_write "$spent" "$routed"   # run: its first read of a missing spent file returns 2 under bats' set -e
  run cat "$TRIAGE_SPENT_FILE"
  assert_output $'c1\tk1\tA1\tk1\037k2\nk3\tk3\t\tk3'
}
