#!/usr/bin/env bats
# agent-land: a red item through the comeback gate on the real agent-queue's store, and --partial's skip of the watch probe.
# The gate's own cases are in land/gate/comeback.rs; gh, git and notes are stubbed (common.bash).

load 'common'

@test "a red watch item with --partial skips the probe check once no earlier fix of its red stands unnamed, and a non-red item with check(watch) in its task skips it too (ar-1605)" {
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

  # an earlier merged fix of the same watch: the comeback gate refuses a body that does not name it
  mkdir -p "$AGENT_QUEUE_DIR/done/2026-11-02"
  sed -e 's/^slug: .*/slug: first/' -e 's/2026-11-03T/2026-11-01T/' -e 's|^---$|status: ok\npr: o/r#7\nmerged: abc1234\nfinished: 2026-11-02T10:00:00Z\n---|' \
    "$AGENT_QUEUE_DIR/running/20261103-100000-red-spend.md" >"$AGENT_QUEUE_DIR/done/2026-11-02/20261101-100000-first.md"
  REDS_DAYS=36500 run "$LAND" 42 --item red-spend --partial
  assert_failure 1
  assert_output --partial 'comeback failed: this red came back: o/r#7 (first) fixed it, finished 2026-11-02T10:00:00Z'
  [ "$(grep -c 'pr merge' "$LOG")" -eq 0 ]
  rm "$AGENT_QUEUE_DIR/done/2026-11-02/20261101-100000-first.md"

  run "$LAND" 42 --item red-spend --partial
  assert_success
  assert_line 'comeback: no earlier merged fix of this red'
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
