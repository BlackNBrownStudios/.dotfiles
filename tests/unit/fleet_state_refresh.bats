#!/usr/bin/env bats
# agent-core state refresh (.local/src/agent-core/src/fleet_state.rs:refresh): a reader has the one writer refresh the state document
# (a start of fleet-state.service, which joins a running tick) and then checks it: fresh, and with a
# since epoch, generated at or after it, starting the unit at most twice (ar-7540).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  CORE="$REPO_ROOT/.local/bin/agent-core"
  F="$BATS_TEST_TMPDIR/state.json"
  # The start: it logs itself, then stamps the document with the next epoch in $BATS_TEST_TMPDIR/epochs
  # (one a line, consumed in order); none left is a tick that wrote nothing.
  START="$BATS_TEST_TMPDIR/a start"   # a path with a space, as the ui sandbox has: the override is taken whole
  printf '%s\n' '#!/usr/bin/env bash' 'd=${BATS_TEST_TMPDIR}; echo start >> "$d/starts"' \
    'e=$(head -n 1 "$d/epochs" 2>/dev/null); sed -i 1d "$d/epochs" 2>/dev/null' \
    '[ -n "$e" ] || exit 0' 'jq -n --argjson e "$e" "{generated_epoch: \$e, sessions: []}" > "$F"' > "$START"
  chmod +x "$START"
  export BATS_TEST_TMPDIR F FLEET_STATE_REFRESH="$START"
}

starts() { wc -l < "$BATS_TEST_TMPDIR/starts"; }
state_refresh() { "$CORE" state refresh "$@"; }

@test "state_refresh: one start that leaves a fresh document succeeds" {
  date +%s > "$BATS_TEST_TMPDIR/epochs"
  run state_refresh "$F"
  assert_success
  assert_equal "$(starts)" 1
}

@test "state_refresh: a joined tick that began before since gets one more start, and a second one still before it fails" {
  now=$(date +%s)
  printf '%s\n' $((now - 30)) "$now" > "$BATS_TEST_TMPDIR/epochs"
  run state_refresh "$F" "$now"
  assert_success
  assert_equal "$(starts)" 2
  # Negative control: both ticks predate since, so it fails after two starts, never a third.
  rm -f "$BATS_TEST_TMPDIR/starts"
  printf '%s\n' $((now - 30)) $((now - 20)) "$now" > "$BATS_TEST_TMPDIR/epochs"
  run state_refresh "$F" "$now"
  assert_failure
  assert_output --partial 'still predates'
  assert_equal "$(starts)" 2
}

@test "state_refresh: a start that leaves no document, or a stale one, fails and names fleet-state.service" {
  run state_refresh "$F"
  assert_failure
  assert_output --partial 'no state document'
  assert_output --partial 'fleet-state.service'
  echo $(( $(date +%s) - $("$CORE" state stale-secs) - 60 )) > "$BATS_TEST_TMPDIR/epochs"
  run state_refresh "$F"
  assert_failure
  assert_output --partial 'm old: check fleet-state.service'
}

# inline_riders <unit file> -> each ExecStartPre or ExecStartPost that runs inside the unit's start timeout
# and is not one of its bounded steps, one a line; a `systemctl --user start --no-block <unit>` hands its
# work to that unit and is checked there instead (it must exist and be lease-gated).
inline_riders() {
  local u="$1" dir line cmd other
  dir="$(dirname "$u")"
  while IFS= read -r line; do
    cmd="${line#*=}"; cmd="${cmd#-}"
    case "$cmd" in
      '%h/.local/bin/fleet-dispatch record' | '%h/.local/bin/pool-test-failures sync') ;;
      '/usr/bin/systemctl --user start --no-block '*.service)
        other="$dir/${cmd##* }"
        grep -q "^ExecCondition=%h/.local/bin/fleet-lease " "$other" 2>/dev/null || echo "$cmd: no lease-gated unit" ;;
      *) echo "$cmd" ;;
    esac
  done < <(grep -E '^ExecStart(Pre|Post)=' "$u")
}

@test "fleet-state.service: its start timeout holds the tick and bounded steps only; ask checks and the pager run in their own units (ar-646)" {
  run inline_riders "$REPO_ROOT/.config/systemd/user/fleet-state.service"
  assert_success
  assert_output ''
  local u="$REPO_ROOT/.config/systemd/user/fleet-state.service"
  grep -qx 'ExecStartPre=-/usr/bin/systemctl --user start --no-block agent-ask-due.service' "$u"
  grep -qx 'ExecStartPost=-/usr/bin/systemctl --user start --no-block hub-needs-page.service' "$u"
  # ar-12664: the close of a finished session whose item went back to the queue follows each tick, in its own unit.
  grep -qx 'ExecStartPost=-/usr/bin/systemctl --user start --no-block fleet-shepherd-close.service' "$u"
  grep -qx 'ExecStart=%h/.local/bin/fleet-shepherd close' "$REPO_ROOT/.config/systemd/user/fleet-shepherd-close.service"
  grep -qx 'ExecStart=%h/.local/bin/agent-ask assume-due' "$REPO_ROOT/.config/systemd/user/agent-ask-due.service"
  grep -qx 'ExecStart=%h/.local/bin/hub needs --page' "$REPO_ROOT/.config/systemd/user/hub-needs-page.service"
  # Negative control: the 2026-12-07 unit ran both inside the timeout, and a hand-off to a unit with no
  # lease gate is named too.
  local d="$BATS_TEST_TMPDIR/units"
  mkdir -p "$d"
  printf '%s\n' '[Service]' 'ExecStartPre=-%h/.local/bin/fleet-dispatch record' \
    'ExecStartPre=-%h/.local/bin/agent-ask assume-due' \
    'ExecStartPre=-/usr/bin/systemctl --user start --no-block ungated.service' \
    'ExecStart=%h/.local/bin/fleet-sessions tick' 'ExecStartPost=-%h/.local/bin/hub needs --page' > "$d/fleet-state.service"
  printf '%s\n' '[Service]' 'ExecStart=/bin/true' > "$d/ungated.service"
  run inline_riders "$d/fleet-state.service"
  assert_output "$(printf '%s\n' '%h/.local/bin/agent-ask assume-due' \
    '/usr/bin/systemctl --user start --no-block ungated.service: no lease-gated unit' '%h/.local/bin/hub needs --page')"
}
