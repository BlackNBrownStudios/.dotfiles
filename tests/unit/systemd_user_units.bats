#!/usr/bin/env bats
# .config/systemd/user: the user manager does not load network.target or network-online.target
# (LoadState=not-found), so After= or Wants= on either in a user unit is a no-op that reads like a
# network wait. A unit whose boot run would leave a wrong result standing waits with
# ExecStartPre=-/usr/bin/nm-online, as session-snapshot-up.service does; one its timer or Restart=
# retries within minutes needs no wait. A unit that discards stdout keeps stderr in the journal, and
# environment.d gives every unit ~/.local/bin on PATH, so no unit sets its own.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  DEAD='^[[:space:]]*(After|Wants|Requires|BindsTo)=.*network(-online)?\.target'
}

@test "no user unit orders on a system network target" {
  run grep -rnE "$DEAD" "$ROOT/.config/systemd/user/"
  assert_output ""
}

@test "the check catches a user unit that orders on a system network target" {
  d="$BATS_TEST_TMPDIR/user"; mkdir -p "$d"
  printf '[Unit]\n  After=pipewire-pulse.service network-online.target\nWants=network.target\n' > "$d/x.service"
  run grep -rnE "$DEAD" "$d"
  assert_line --partial "x.service:2:"
  assert_line --partial "x.service:3:"
}

@test "the fleet-pulse enroller writes no system network target into its unit" {
  run grep -nE "$DEAD" "$ROOT/.local/src/fleet-pulse/enroll.sh"
  assert_output ""
}

@test "a user unit that sends stdout to null sends stderr to the journal" {
  run bash -c 'for f in "$1"/.config/systemd/user/*.service; do
    [ -f "$f" ] && grep -q "^StandardOutput=null" "$f" && ! grep -q "^StandardError=" "$f" && echo "${f##*/}"; done; true' _ "$ROOT"
  assert_output ""
}

@test "environment.d gives the user manager a whole PATH with ~/.local/bin first" {
  run grep -cE '^PATH=\$\{HOME\}/\.local/bin:\$\{HOME\}/\.cargo/bin:' "$ROOT/.config/environment.d/10-path.conf"
  assert_output 1
  run grep -E '^PATH=.*[$][{]PATH[}]' "$ROOT/.config/environment.d/10-path.conf"
  assert_failure
  gen=/usr/lib/systemd/user-environment-generators/30-systemd-environment-d-generator
  [ -x "$gen" ] || skip "no systemd environment generator on this host"
  d="$BATS_TEST_TMPDIR/cfg"; mkdir -p "$d/environment.d"
  cp "$ROOT/.config/environment.d/10-path.conf" "$d/environment.d/"
  run env -i HOME=/home/u PATH=/usr/local/bin:/usr/bin XDG_CONFIG_HOME="$d" "$gen"
  assert_line --regexp '^PATH=/home/u/\.local/bin:/home/u/\.cargo/bin:.*:/usr/bin(:|$)'
}

@test "no user unit sets its own PATH: environment.d is the one home (ar-12763)" {
  # Five units each carried a copy of the PATH, three of them shorter than 10-path.conf's.
  lint='grep -lE "^[[:space:]]*Environment=(.*[[:space:]])?\"?PATH=" "$1"/*.service "$1"/*.service.d/*.conf 2>/dev/null | sed "s|.*/||"; true'
  run bash -c "$lint" _ "$ROOT/.config/systemd/user"
  assert_output ""
  d="$BATS_TEST_TMPDIR/u"; mkdir -p "$d/y.service.d"
  printf '[Service]\nEnvironment=PATH=%%h/.local/bin:/usr/bin\n' > "$d/x.service"
  printf '[Service]\nEnvironment=FOO=1 PATH=/usr/bin\n' > "$d/y.service.d/path.conf"
  printf '[Service]\nEnvironment=FLEET_RESTORE_PAGE=1\n' > "$d/ok.service"
  run bash -c "$lint" _ "$d"
  assert_line "x.service"
  assert_line "path.conf"
  refute_line "ok.service"
}

@test "an agent-store unit starts only on a store peer, and fleet-pulse only with its push token (ar-10533)" {
  # The stow arms every timer on every machine; on a CI-only host, which never joined the store, these failed
  # each run or wrote a stray ~/.agent. dotfiles-autopull's attach_wanted starts one once its condition holds.
  for t in day-log.timer fleet-state.timer fleet-state.path runners-catch-up.path fleet-node-publish.timer fleet-local-gates.timer fleet-presence-publish.timer claude-acct-usage.timer store-gc.timer; do
    run grep -cxF 'ConditionPathExists=%h/.agent/.sync/peer' "$ROOT/.config/systemd/user/$t"
    assert_output 1
  done
  run grep -cxF 'ConditionPathExists=%h/.config/fleet-pulse/token' "$ROOT/.config/systemd/user/fleet-pulse.timer"
  assert_output 1
}

@test "no user timer sets Persistent= without OnCalendar= (ar-10911)" {
  # Persistent= applies to OnCalendar= only. On a monotonic timer (OnBootSec + OnUnitActiveSec) it left
  # git-sync-notes and storage-scan on hp-victus "elapsed" with no next run from 2026-12-16; the ten
  # monotonic timers without it kept firing.
  lint='for f in "$1"/*.timer; do grep -q "^Persistent=true" "$f" && ! grep -q "^OnCalendar=" "$f" && echo "${f##*/}"; done; true'
  run bash -c "$lint" _ "$ROOT/.config/systemd/user"
  assert_output ""
  d="$BATS_TEST_TMPDIR/t"; mkdir -p "$d"
  printf '[Timer]\nOnBootSec=2m\nOnUnitActiveSec=5min\nPersistent=true\n' > "$d/bad.timer"
  printf '[Timer]\nOnCalendar=daily\nPersistent=true\n' > "$d/ok.timer"
  run bash -c "$lint" _ "$d"
  assert_output "bad.timer"
}
