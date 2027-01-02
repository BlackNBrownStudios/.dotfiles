#!/usr/bin/env bats
# agent-land: a red item closes only once its watch's probe clears, and a landed PR rechecks the watches it answers.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'

@test "a red watch item cannot close ok while its watch's probe still trips; re-running once it clears closes it (ar-1605)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
rc=$(cat "$NOTES_FIXTURE/watch.rc" 2>/dev/null || echo 0)
[ "$rc" -eq 0 ] || echo "TRIP: spend still over limit"
exit "$rc"
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop"

  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-red-spend.md" <<'EOF'
slug: red-spend
project: dotfiles
mode: oneshot
priority: urgent
from: fleet-bench
agent: claude
tags: red watch cause:ab12
row: dotfiles:ship red
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(watch): spend tripped since 2026-11-20, expected: spend under cap
EOF

  printf '1\n' >"$NOTES_FIXTURE/watch.rc"
  run "$LAND" 42 --item red-spend
  assert_failure 1
  assert_output --partial "item failed: watch spend did not read OK on resolve (exit 1): TRIP: spend still over limit; #42 is merged and only its record is left: re-run agent-land 42 --item red-spend to finish it"
  # The PR merged and was recorded on the item, but the item and its board row stayed open.
  run agent-queue show red-spend --json
  assert_equal "$(jq -r '[.state, .pr, .merged] | join("|")' <<<"$output")" 'running|o/r#42|fedcba9876543210fedcba9876543210fedcba98'
  [ "$(grep -c '^notes.*done' "$LOG")" -eq 0 ]
  # The probe ran after autopull.
  [ "$(grep -n 'dotfiles-autopull' "$LOG" | cut -d: -f1)" -lt "$(grep -n 'watch-companion-loop resolve spend --pr o/r#42' "$LOG" | cut -d: -f1)" ]

  # Once the probe clears, re-running agent-land finishes closing the item and its board row.
  printf '0\n' >"$NOTES_FIXTURE/watch.rc"
  run "$LAND" 42 --item red-spend
  assert_success
  assert_line 'watch: spend OK'
  assert_line --partial 'board: closed "ship red"'
  assert_line 'landed #42'
  run agent-queue show red-spend --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'
}

@test "a red watch item routed to its owner lands while the watch trips, and its PR still resolves the watch (ar-5414)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
# the quarantine read (no quarantine here) is no probe, so it is not logged
[ "$1" != quarantined ] || exit 0
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
echo "TRIP: spend still over limit"
exit 1
EOF
  cat >"$SANDBOX/bin/fleet-triage" <<'EOF'
#!/usr/bin/env bash
[ "$1 $2" = "triage --route" ] || exit 2
printf '%s\towned:ar-1\t-\t\n' "$3"
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop" "$SANDBOX/bin/fleet-triage"

  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-red-spend.md" <<'EOF'
slug: red-spend
project: dotfiles
mode: oneshot
priority: urgent
from: fleet-bench
agent: claude
tags: red watch cause:ab12
row: dotfiles:ship red
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(watch): spend tripped since 2026-11-20, expected: spend under cap
EOF

  run "$LAND" 42 --item red-spend
  assert_success
  assert_line 'watch spend routes to owned:ar-1, so its close is not probed'
  assert_line 'landed #42'
  # The merge is recorded as the fix watermark, and nothing else probes the watch.
  [ "$(grep -c '^watch-companion-loop ' "$LOG")" -eq 1 ]
  grep -q '^watch-companion-loop resolve spend --pr o/r#42$' "$LOG"
  run agent-queue show red-spend --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'
}

@test "a red alert item that took over a watch's cause resolves that watch with its PR; one still tripping lands with a line (ar-9891)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
[ "$1" != quarantined ] || exit 0
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
rc=$(cat "$NOTES_FIXTURE/watch.rc" 2>/dev/null || echo 0)
[ "$rc" -eq 0 ] || echo "TRIP: free-mistral-large FAIL"
exit "$rc"
EOF
  cat >"$SANDBOX/bin/fleet-triage" <<'EOF'
#!/usr/bin/env bash
[ "$1 $2" = "triage --causes" ] || exit 2
printf 'red alert cause:d7a6\tcheck(alert): LiteLLMUpstreamUnhealthy m firing\n'
printf 'red watch cause:957b\tcheck(watch): free-routes tripped since 2026-12-15\n'
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop" "$SANDBOX/bin/fleet-triage"

  for s in red-up red-up2; do
    cat >"$AGENT_QUEUE_DIR/running/20261103-100000-$s.md" <<EOF
slug: $s
project: dotfiles
mode: oneshot
priority: high
from: fleet-bench
agent: claude
tags: red alert cause:d7a6 cause:957b
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(alert): LiteLLMUpstreamUnhealthy m firing since 2026-12-15
EOF
  done

  run "$LAND" 42 --item red-up
  assert_success
  assert_line 'watch: free-routes OK (a red this item took over)'
  assert_line 'landed #42'
  [ "$(grep -c '^watch-companion-loop ' "$LOG")" -eq 1 ]
  grep -q '^watch-companion-loop resolve free-routes --pr o/r#42$' "$LOG"

  # Still tripping, the taken watch is triage's to retry: the item's own red decides its close.
  printf '1\n' >"$NOTES_FIXTURE/watch.rc"
  run "$LAND" 42 --item red-up2
  assert_success
  assert_line --partial 'watch free-routes did not read OK on resolve (exit 1): TRIP: free-mistral-large FAIL (a red this item took over, left to triage)'
  assert_line 'landed #42'
  run agent-queue show red-up2 --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'

  # An owner that is no red item, handed one cause (fix-red section 6: another project's work), resolves it too.
  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-fix-route.md" <<'EOF'
slug: fix-route
project: dotfiles
mode: oneshot
priority: normal
from: fleet-bench
agent: claude
tags: cause:957b
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
fix: drop the retired route
EOF
  printf '0\n' >"$NOTES_FIXTURE/watch.rc"
  : >"$LOG"
  run "$LAND" 42 --item fix-route
  assert_success
  assert_line 'watch: free-routes OK (a red this item took over)'
  grep -q '^watch-companion-loop resolve free-routes --pr o/r#42$' "$LOG"
}

@test "an item adopt-prs filed rechecks the stranded-PR and blocked-PR watches once its PR merges; one still tripping lands with a line (ar-9842, ar-9893)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
[ "$1" != quarantined ] || exit 0
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
rc=$(cat "$NOTES_FIXTURE/watch.rc" 2>/dev/null || echo 0)
[ "$rc" -eq 0 ] || echo "RED o/r#7 idle 30h, no item: other"
exit "$rc"
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop"

  for s in pr-o-r-42 pr-o-r-43; do
    cat >"$AGENT_QUEUE_DIR/running/20261103-100000-$s.md" <<EOF
slug: $s
project: dotfiles
mode: oneshot
priority: high
from: auto:adopt
agent: claude
tags: adopt
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
chore(review): land or close stranded PR o/r#42
EOF
  done

  run "$LAND" 42 --item pr-o-r-42
  assert_success
  assert_line "watch: pr-stranded OK (this adopted PR's watch)"
  assert_line "watch: pr-blocked OK (this adopted PR's watch)"
  assert_line 'landed #42'
  # A recheck, never a resolve: the merge is no fix of the watch.
  [ "$(grep -c '^watch-companion-loop ' "$LOG")" -eq 2 ]
  grep -q '^watch-companion-loop recheck pr-stranded$' "$LOG"
  grep -q '^watch-companion-loop recheck pr-blocked$' "$LOG"

  # Another stranded PR keeps the watch red: the adopted item still closes ok.
  printf '1\n' >"$NOTES_FIXTURE/watch.rc"
  run "$LAND" 42 --item pr-o-r-43
  assert_success
  assert_line --partial "watch pr-stranded did not read OK on recheck (exit 1): RED o/r#7 idle 30h, no item: other (this adopted PR's watch, left to triage)"
  assert_line 'landed #42'
  run agent-queue show pr-o-r-43 --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'
}

@test "a red watch item lands while its watch trips under a quarantine with an owner, and records it; with none it still refuses (ar-5973)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
[ "$1" != quarantined ] || { cat "$NOTES_FIXTURE/quarantined" 2>/dev/null; exit 0; }
echo "TRIP: spend still over limit"
exit 1
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop"

  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-red-spend.md" <<'EOF'
slug: red-spend
project: dotfiles
mode: oneshot
priority: urgent
from: fleet-bench
agent: claude
tags: red watch cause:ab12
row: dotfiles:ship red
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(watch): spend tripped since 2026-11-20, expected: spend under cap
EOF

  # No quarantine in force: the trip still refuses.
  run "$LAND" 42 --item red-spend
  assert_failure 1
  assert_output --partial 'item failed: watch spend did not read OK on resolve (exit 1)'
  run agent-queue show red-spend --json
  assert_equal "$(jq -r .state <<<"$output")" 'running'

  # A quarantine under an owner: the item closes, and the line names the owner and expiry.
  printf 'spend\t2026-12-02T00:00:00-08:00\task:aRMp2v\tthe cap waits on the human\n' >"$NOTES_FIXTURE/quarantined"
  run "$LAND" 42 --item red-spend
  assert_success
  assert_line 'watch: spend still trips on resolve, quarantined under ask:aRMp2v until 2026-12-02T00:00:00-08:00, so its close is not probed'
  assert_line 'landed #42'
  run agent-queue show red-spend --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'
}

@test "a red watch item with --partial skips the probe check, and a non-red item with check(watch) in its task skips it too (ar-1605)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
exit 1
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop"

  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-red-spend.md" <<'EOF'
slug: red-spend
project: dotfiles
mode: oneshot
priority: urgent
from: fleet-bench
agent: claude
tags: red watch cause:ab12
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(watch): spend tripped since 2026-11-20
EOF

  run "$LAND" 42 --item red-spend --partial
  assert_success
  [ "$(grep -c 'watch-companion-loop' "$LOG")" -eq 0 ]

  cat >"$AGENT_QUEUE_DIR/running/20261103-100001-non-red.md" <<'EOF'
slug: non-red
project: dotfiles
mode: oneshot
priority: low
from: human
agent: claude
tags: reddish
queued: 2026-11-03T10:00:01Z
started: 2026-11-03T10:00:01Z
---
check(watch): spend tripped since 2026-11-20
EOF

  run "$LAND" 42 --item non-red
  assert_success
  [ "$(grep -c 'watch-companion-loop' "$LOG")" -eq 0 ]
}

@test "a red watch item whose watch is unknown (exit 2) closes ok, while lock busy (exit 75) or a usage error (exit 2) refuses (ar-1605)" {
  cat >"$SANDBOX/bin/watch-companion-loop" <<'EOF'
#!/usr/bin/env bash
printf 'watch-companion-loop %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
cat "$NOTES_FIXTURE/watch.err" >&2 2>/dev/null
exit "$(cat "$NOTES_FIXTURE/watch.rc" 2>/dev/null || echo 0)"
EOF
  chmod +x "$SANDBOX/bin/watch-companion-loop"

  cat >"$AGENT_QUEUE_DIR/running/20261103-100000-red-lock.md" <<'EOF'
slug: red-lock
project: dotfiles
mode: oneshot
priority: urgent
from: fleet-bench
agent: claude
tags: red watch
queued: 2026-11-03T10:00:00Z
started: 2026-11-03T10:00:00Z
---
check(watch): spend tripped
EOF

  printf '75\n' >"$NOTES_FIXTURE/watch.rc"
  run "$LAND" 42 --item red-lock
  assert_failure 1
  assert_output --partial 'resolve spend could not take the lock (exit 75)'
  run agent-queue show red-lock --json
  assert_equal "$(jq -r .state <<<"$output")" 'running'

  printf '2\n' >"$NOTES_FIXTURE/watch.rc"
  printf 'usage: watch-companion-loop {run|recheck NAME...}\n' >"$NOTES_FIXTURE/watch.err"
  run "$LAND" 42 --item red-lock
  assert_failure 1
  assert_output --partial 'watch-companion-loop resolve spend: usage: watch-companion-loop {run|recheck NAME...}'
  run agent-queue show red-lock --json
  assert_equal "$(jq -r .state <<<"$output")" 'running'

  printf 'watch-companion-loop: no watch named spend\n' >"$NOTES_FIXTURE/watch.err"
  run "$LAND" 42 --item red-lock
  assert_success
  assert_line 'watch: spend not known here (exit 2), skipping probe check'
  run agent-queue show red-lock --json
  assert_equal "$(jq -r '[.state, .status] | join("|")' <<<"$output")" 'done|ok'
}
