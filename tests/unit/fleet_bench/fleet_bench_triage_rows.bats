#!/usr/bin/env bats
# fleet-bench, fleet-triage rows (the native reds ops, src/fleet/src/bench/native/reds): watch, unit, runner and log rows, board keys, and how a row closes or reopens.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 39 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "triage: a watch row carries its evidence, and a new pid in it does not change the row" {
  triage_setup
  watch nightly TRIP -25200 urgent
  printf 'TRIP exit 1 (want 0)\nnoise\n\n[2026-10-30T03:00:00] pod web-1234 failed #7 at /var/run/x\n' > "$TRIAGE_WATCH_STATE/nightly.out"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output --partial 'why: pod S failed N at P, evidence: watch-companion-loop list --long nightly #high'
  first=$output
  sed -i 's/1234/5678/; s/#7/#9/' "$TRIAGE_WATCH_STATE/nightly.out"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_equal "$output" "$first"
}

@test "triage: a probe of one OK or RED line a stage names its first RED line, not its last OK one" {
  triage_setup
  watch release-runs TRIP -25200 high
  printf 'TRIP exit 1 (want 0)\nOK  release.yml: success on main\nRED steam.yml: failure on main\nRED ios-release.yml: failure on main\nOK  Multi (all) of a tag: no run in 72 h\n' > "$TRIAGE_WATCH_STATE/release-runs.out"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output --partial 'expected: release-runs is healthy., why: RED steam.yml: failure on main, evidence:'
}

@test "triage: a watch under a quarantine files no row until the quarantine ends" {
  triage_setup
  watch spend TRIP -25200 urgent
  printf '%s ar-1 %s waits on the provider\n' $(( $(date +%s) + 3600 )) "$T0" > "$SENTINEL_QUARANTINE/spend.quarantine"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'check(watch): spend'
  printf '%s ar-1 %s waits on the provider\n' $((T0 - 60)) "$T0" > "$SENTINEL_QUARANTINE/spend.quarantine"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(watch\): spend tripped since '
}

# 2026-12-05 (ar-7628): chain-landed_unverified's quarantine sat in the workstation's state dir while
# razer-laptop held the lease, so triage there re-queued ar-6520. The quarantine is one record in the
# store every machine clones; a copy in this machine's state dir holds nothing.
@test "triage: a quarantine is read from the store, not this machine's watch state, and an emptied one has ended" {
  triage_setup
  watch spend TRIP -25200 urgent
  printf '%s ar-1 %s waits on the provider\n' $(( $(date +%s) + 3600 )) "$T0" > "$SENTINEL_QUARANTINE/spend.quarantine"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'check(watch): spend'
  # NEGATIVE CONTROL: the same line left only in the state dir, as a lease handover found it
  mv "$SENTINEL_QUARANTINE/spend.quarantine" "$TRIAGE_WATCH_STATE/spend.quarantine"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(watch\): spend tripped since '
  # an ended quarantine is an empty file (the loop truncates it): the red files a row
  : > "$SENTINEL_QUARANTINE/spend.quarantine"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(watch\): spend tripped since '
}

@test "triage: a quarantine covers only the reds it was taken on; a new one files a row naming it and the owner (ar-3916)" {
  triage_setup
  watch spend TRIP -25200 urgent
  q=$TRIAGE_WATCH_STATE/spend qq=$SENTINEL_QUARANTINE/spend
  printf '%s ar-1 %s waits on the provider\n' $(( $(date +%s) + 3600 )) "$T0" > "$qq.quarantine"
  printf 'TRIP exit 1\nRED lazer over budget at 2026-11-20T10:00 (91%%)\n' > "$qq.quarantine.covers"
  # the same red at a new time and share: covered, no row
  printf 'TRIP exit 1\nRED lazer over budget at 2026-11-21T08:13 (97%%)\n' > "$q.out"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'check(watch): spend'
  # a red the quarantine was not taken on: one row, its why the new red and the owner
  printf 'TRIP exit 1\nRED main over budget at 2026-11-21T08:13 (99%%)\nRED lazer over budget at 2026-11-21T08:13 (97%%)\n' > "$q.out"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(watch\): spend tripped since .*why: RED main over budget at N-N-NTN:N \(N%\) \(not covered by the quarantine ar-1 holds\)'
  [ "$(grep -c '^check(watch): spend' <<<"$output")" -eq 1 ]
  # taken on both, the pair reordered with new times and shares: covered, no row
  printf 'RED main over budget at 2026-11-20T10:00 (90%%)\nRED lazer over budget at 2026-11-20T10:00 (91%%)\n' > "$qq.quarantine.covers"
  printf 'RED lazer over budget at 2026-11-22T01:02 (98%%)\nRED main over budget at 2026-11-22T01:02 (99%%)\n' > "$q.out"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'check(watch): spend'
  # the same shape on another unit is another red: covered only by its own name
  printf 'RED unit a.service failed\n' > "$qq.quarantine.covers"
  printf 'RED unit b.service failed\n' > "$q.out"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(watch\): spend tripped since .*why: RED unit b.service failed \(not covered by the quarantine ar-1 holds\)'
  # covers that name no red (taken on no evidence) cover whatever is red, as a quarantine from
  # before covers files does
  : > "$qq.quarantine.covers"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'check(watch): spend'
  printf 'RED disk full on /dev/sda1\n' > "$q.out"
  rm "$qq.quarantine.covers"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'check(watch): spend'
}

@test "triage: a paused watch files no row, whatever state it paused in" {
  triage_setup
  watch preview TRIP -25200 high
  mv "$TRIAGE_WATCHES/preview.yaml" "$TRIAGE_WATCHES/preview.yaml.paused"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'check(watch): preview'
  # the row a watch filed before its pause retires, as a recovered one does
  board_row ' ' 'check(watch): preview tripped since 2026-11-01, expected: preview is healthy.'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'retire: check(watch): preview tripped since'
  sed -i '/preview tripped since/d' "$BOARD"
  mv "$TRIAGE_WATCHES/preview.yaml.paused" "$TRIAGE_WATCHES/preview.yaml"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(watch\): preview tripped since '
}

@test "triage: a watch whose project the human turned off files no row and retires its own; on again, it files (ar-7109)" {
  triage_setup
  watch nightly TRIP -25200 high
  echo 'project: game' >> "$TRIAGE_WATCHES/nightly.yaml"
  DISPATCH_OFF_PROJECTS='game other' run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'check(watch): nightly'
  # the row it filed before the project went off retires, as a paused watch's does
  board_row ' ' 'check(watch): nightly tripped since 2026-11-01, expected: nightly is healthy.'
  DISPATCH_OFF_PROJECTS=game run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'retire: check(watch): nightly tripped since'
  sed -i '/nightly tripped since/d' "$BOARD"
  # NEGATIVE CONTROL: another project off, or none, files it
  DISPATCH_OFF_PROJECTS=gamer run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(watch\): nightly tripped since '
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line --regexp '^check\(watch\): nightly tripped since '
}

@test "triage: a TRIP this host no longer polls files no row and, unknown like ERROR, retires none; a fresh one files (hc-1376)" {
  triage_setup
  watch kcert TRIP -25200 high
  printf 'interval: 6h\n' >> "$TRIAGE_WATCHES/kcert.yaml"
  printf '%s' $((T0 - 3 * 21600 - 60)) > "$TRIAGE_WATCH_STATE/kcert.lastrun"   # past 3 polls: frozen
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'check(watch): kcert'
  board_row ' ' 'check(watch): kcert tripped since 2026-11-19, expected: kcert is healthy.'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'retire: check(watch): kcert'
  # negative control: the same trip polled an hour ago is a live red
  sed -i '/kcert tripped since/d' "$BOARD"
  printf '%s' $((T0 - 3600)) > "$TRIAGE_WATCH_STATE/kcert.lastrun"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(watch\): kcert tripped since '
}

@test "triage: one row per broken runner, failed unit and long trip; a second run only lists" {
  triage_setup
  printf "NAME=alpha\nSCHEDULE='*-*-* 03:00'\n" > "$LEDGER_CONF_DIR/alpha.conf"
  printf "NAME=beta\nSCHEDULE='*-*-* 04:00'\n" > "$LEDGER_CONF_DIR/beta.conf"
  printf 'NAME=gamma\nAUTOSTART=yes\n' > "$LEDGER_CONF_DIR/gamma.conf"
  printf "NAME=delta\nSCHEDULE=''\n" > "$LEDGER_CONF_DIR/delta.conf"
  for n in alpha beta gamma delta; do mkdir -p "$AGENTCTL_STATE_DIR/$n"; done
  printf STALLED > "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  printf '[2026-10-30T03:00:00-07:00] outcome=STALLED lock held 40m\n' > "$AGENTCTL_STATE_DIR/alpha/activity.log"
  printf FAILED > "$AGENTCTL_STATE_DIR/beta/last-outcome"         # the reason wins over a long summary
  printf '[2026-10-30T04:00:00-07:00] outcome=FAILED routed 0 of 40 lines, %s why: no answer block\n' xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx > "$AGENTCTL_STATE_DIR/beta/activity.log"
  printf WORKED > "$AGENTCTL_STATE_DIR/gamma/last-outcome"
  printf FAILED > "$AGENTCTL_STATE_DIR/delta/last-outcome"        # hand-fired: never a row
  printf 'app-picom@autostart.service exit-code not-found\nfoo.service exit-code loaded\n' > "$SANDBOX/failed"
  watch spend TRIP -25200 urgent    # 7h: a row
  watch nightly TRIP -600 high      # 10m: inside the flap window, no row
  watch drift OK -90000 normal      # OK: no row
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'fix(runner): alpha is STALLED: 2026-10-30 lock held 40m #low'
  assert_line 'fix(runner): beta is FAILED: 2026-10-30 why: no answer block #high'
  # a unit whose file is gone is reset, not filed: nothing is left to fix
  assert_line 'fleet-bench: reset: app-picom@autostart.service failed: exit-code, the unit file is gone; dry run, not reset'
  refute_line --partial 'fix(unit): app-picom'
  assert_line 'fix(unit): foo.service failed: exit-code #high'
  assert_line --regexp '^check\(watch\): spend tripped since [0-9-]{10}, expected: spend is healthy\. #high$'
  assert_equal "$(grep -c . <<<"$output")" 5
  run grep -c app-picom "$SANDBOX/failed"
  assert_output 1
  run grep -Ec -- ' (add|edit|done|drop) ' "$NLOG"
  assert_output 0
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'fix(runner): alpha is\|fix(runner): beta is\|fix(unit): foo\|check(watch): spend' "$BOARD"
  assert_output 4
  run grep -c 'app-picom' "$BOARD" "$SANDBOX/failed"
  assert_output "$(printf '%s\n' "$BOARD:0" "$SANDBOX/failed:0")"
  run outcome
  assert_output WORKED
  : > "$NLOG"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -Ec -- ' (add|edit|done|drop) ' "$NLOG"
  assert_output 0
  run outcome
  assert_output NOOP
}

# ar-9809: a gc unit failure and the gc runner failure it was the unit of were two rows and two fixes
# for one fault. The unit names its runner's row as its fault, so the pass files one row.
@test "triage: a runner's failed unit is a symptom of its runner's row: one row, the unit a detail line on it (ar-9809)" {
  triage_setup
  # the live table's runner and unit lines: each capture is the cause, so the unit's fault names one
  export TRIAGE_ROUTES="$SANDBOX/triage-routes"
  route '^fix\(runner\): ([a-z0-9-]+) is' agent fleet-runners 'fix the runner'
  route '^fix\(unit\): ([^ ]+) failed' agent fleet-runners 'fix the unit'
  printf "NAME=gc\nSCHEDULE='*-*-* 03:00'\n" > "$LEDGER_CONF_DIR/gc.conf"
  mkdir -p "$AGENTCTL_STATE_DIR/gc"
  printf FAILED > "$AGENTCTL_STATE_DIR/gc/last-outcome"
  printf '[2026-10-30T03:00:00-07:00] outcome=FAILED why: disk full\n' > "$AGENTCTL_STATE_DIR/gc/activity.log"
  printf 'agentctl@gc.service exit-code loaded\nfoo.service exit-code loaded\n' > "$SANDBOX/failed"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'fix(runner): gc is FAILED: 2026-10-30 why: disk full; fix with fleet-runners: fix the runner #high (agent)'
  assert_line '  symptom: fix(unit): agentctl@gc.service failed: exit-code; fix with fleet-runners: fix the unit'
  # NEGATIVE CONTROL: a unit no runner owns is its own fault and its own row
  assert_line 'fix(unit): foo.service failed: exit-code; fix with fleet-runners: fix the unit #high (agent)'
  assert_equal "${#lines[@]}" 3
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'fix(runner): gc is' "$BOARD"
  assert_output 1
  run grep -c 'fix(unit): agentctl@gc' "$BOARD"
  assert_output 0
  run grep -c -- '--owner agent add fix(runner): gc is .*--detail fix(unit): agentctl@gc.service failed: exit-code' "$NLOG"
  assert_output 1
  # a second pass finds the group on the runner's row and adds no row
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'fix(runner): gc is\|fix(unit): agentctl@gc' "$BOARD"
  assert_output 1
}

# ar-9866: a group's row is marked by the member that led it when filed (a unit that failed before its
# runner); its other members are its detail lines. The lead recovering closed the row while the runner
# was still red, and the next pass filed the runner a new row.
@test "triage: a cause group's row stays while a member it records is live, takes that member, and closes once all clear (ar-9866)" {
  triage_setup
  printf "NAME=gc\nSCHEDULE='*-*-* 03:00'\n" > "$LEDGER_CONF_DIR/gc.conf"
  mkdir -p "$AGENTCTL_STATE_DIR/gc"
  printf FAILED > "$AGENTCTL_STATE_DIR/gc/last-outcome"
  printf '[2026-10-30T03:00:00-07:00] outcome=FAILED why: disk full\n' > "$AGENTCTL_STATE_DIR/gc/activity.log"
  # the unit led the group and has recovered (no failed unit); the runner is a detail line on its row
  board_row ' ' 'fix(unit): agentctl@gc.service failed: exit-code <!-- id:ar-7001 -->'
  # a detail that is not text is skipped, not a failed read of every row's members
  printf '{"rows":[{"id":"ar-7001","details":[{"x":1},"fix(runner): gc is FAILED: 2026-10-30 why: disk full"]}]}\n' > "$BOARD.feed"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_line --partial 'retire: fix(unit): agentctl@gc'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'id:ar-7001' "$BOARD"
  assert_output 1
  # the runner files onto the group's row: no row of its own
  run grep -c 'fix(runner): gc is' "$BOARD"
  assert_output 0
  run grep -Ec -- '--owner agent (add|done|drop) ' "$NLOG"
  assert_output 0
  # NEGATIVE CONTROL: members that cannot be read keep the row too; unknown is not cleared
  echo 'not json' > "$BOARD.feed"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_line --partial 'retire: fix(unit): agentctl@gc'
  # every member clear: the row closes
  printf '{"rows":[{"id":"ar-7001","details":["fix(runner): gc is FAILED: 2026-10-30 why: disk full"]}]}\n' > "$BOARD.feed"
  printf WORKED > "$AGENTCTL_STATE_DIR/gc/last-outcome"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'id:ar-7001' "$BOARD"
  assert_output 0
  # a member filed on its own row since is that row's: the old group row it is a detail of retires
  printf FAILED > "$AGENTCTL_STATE_DIR/gc/last-outcome"
  board_row ' ' 'fix(unit): agentctl@gc.service failed: exit-code <!-- id:ar-7002 -->'
  board_row ' ' 'fix(runner): gc is FAILED: 2026-10-30 why: disk full <!-- id:ar-7003 -->'
  printf '{"rows":[{"id":"ar-7002","details":["fix(runner): gc is FAILED: 2026-10-30 why: disk full"]}]}\n' > "$BOARD.feed"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --partial 'retire: fix(unit): agentctl@gc'
  refute_line --partial 'retire: fix(runner): gc'
}

# lease_stub: a fleet-lease whose `tenure --lane <lane>` answers from the lane's conf, as the real one
# does: an every-node lane is held, a singleton exits $LEASE_RC_<its LEASE=, fleet when unset> (0) and,
# held, prints $LEASE_TENURE, the epoch this machine's tenure began.
lease_stub() {
  cat > "$SANDBOX/bin/fleet-lease" <<'EOF'
#!/usr/bin/env bash
[ "$1 $2" = "tenure --lane" ] || exit 3
c="$AGENTCTL_CONF_DIR/$3.conf"
grep -q '^SCOPE=every-node' "$c" && exit 0
l=$(sed -n 's/^LEASE=//p' "$c"); v="LEASE_RC_${l:-fleet}"
[ "${!v:-0}" != 0 ] || [ -z "${LEASE_TENURE:-}" ] || echo "$LEASE_TENURE"
exit "${!v:-0}"
EOF
  chmod +x "$SANDBOX/bin/fleet-lease"
}

@test "triage: off the lease holder a singleton runner's stale verdict files no row, an every-node one does (ar-6922)" {
  triage_setup
  lease_stub
  printf "NAME=alpha\nSCHEDULE='*-*-* 03:00'\n" > "$LEDGER_CONF_DIR/alpha.conf"
  printf "NAME=beta\nSCHEDULE='*-*-* 04:00'\nSCOPE=every-node\n" > "$LEDGER_CONF_DIR/beta.conf"
  for n in alpha beta; do mkdir -p "$AGENTCTL_STATE_DIR/$n"; printf STALLED > "$AGENTCTL_STATE_DIR/$n/last-outcome"; done
  LEASE_RC_fleet=1 run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_line --partial 'fix(runner): alpha'
  assert_line 'fix(runner): beta is STALLED: no detail #low'
  # negative control: on the holder the same singleton verdict is a row
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'fix(runner): alpha is STALLED: no detail #low'
  # an unknown holder counts every runner: an unreadable lease never hides a fault
  LEASE_RC_fleet=2 run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'fix(runner): alpha is STALLED: no detail #low'
}

@test "triage: a singleton is scoped to its own lease: off the tools holder a tools runner files no row while this machine holds fleet (ar-6922)" {
  triage_setup
  lease_stub
  printf "NAME=alpha\nSCHEDULE='*-*-* 03:00'\n" > "$LEDGER_CONF_DIR/alpha.conf"
  printf "NAME=comms\nSCHEDULE='*-*-* *:00,30:00'\nSCOPE=singleton\nLEASE=tools\n" > "$LEDGER_CONF_DIR/comms.conf"
  for n in alpha comms; do mkdir -p "$AGENTCTL_STATE_DIR/$n"; printf STALLED > "$AGENTCTL_STATE_DIR/$n/last-outcome"; done
  LEASE_RC_tools=1 run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_line --partial 'fix(runner): comms'
  assert_line 'fix(runner): alpha is STALLED: no detail #low'
  # negative control: holding tools and not fleet flips both
  LEASE_RC_fleet=1 run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'fix(runner): comms is STALLED: no detail #low'
  refute_line --partial 'fix(runner): alpha'
}

@test "triage: on the holder a singleton verdict from before this machine's lease tenure files no row (ar-4272)" {
  triage_setup
  lease_stub
  printf "NAME=alpha\nSCHEDULE='*-*-* 03:00'\n" > "$LEDGER_CONF_DIR/alpha.conf"
  mkdir -p "$AGENTCTL_STATE_DIR/alpha"
  printf FAILED > "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  touch -d '3 days ago' "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  # the 2026-12-05 shape: this machine took the lease back an hour ago, its verdict is 3 days old
  LEASE_TENURE=$(date -d '1 hour ago' +%s) run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'fix(runner): alpha'
  # negative control: a verdict written in this tenure is a row
  touch "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  LEASE_TENURE=$(date -d '1 hour ago' +%s) run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'fix(runner): alpha is FAILED: no detail #high'
  # no tenure on record counts the old verdict: an unread record never hides a fault
  touch -d '3 days ago' "$AGENTCTL_STATE_DIR/alpha/last-outcome"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'fix(runner): alpha is FAILED: no detail #high'
}

@test "triage: a gone unit whose reset-failed fails is still filed" {
  triage_setup
  echo 'stuck.service exit-code not-found' > "$SANDBOX/failed"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'reset: could not reset-failed stuck.service'
  run grep -c 'fix(unit): stuck.service failed' "$BOARD"
  assert_output 1
}

@test "triage: a hand systemd-run service left failed, auto-named or --unit named (ar-6975), is reset; a scope or unit file is filed" {
  triage_setup
  printf '%s\n' 'run-p2794638-i409215738.service exit-code loaded yes' 'run-u77.service exit-code loaded yes' 'hd-proof-ucp-3449.service exit-code loaded yes' \
    'run-p1-i2.scope resources loaded yes' 'run-me.service exit-code loaded no' > "$SANDBOX/failed"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  for u in run-p2794638-i409215738 run-u77 hd-proof-ucp-3449; do
    assert_line "fleet-bench: reset: $u.service failed: exit-code, a hand systemd-run with no --collect; dry run, not reset"
    refute_line --partial "fix(unit): $u"
  done
  # a scope is a fleet caller's own (ask-resume, fleet-shepherd), and a unit with a file is not transient
  assert_line 'fix(unit): run-p1-i2.scope failed: resources #high'
  assert_line 'fix(unit): run-me.service failed: exit-code #high'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cut -d' ' -f1 "$SANDBOX/failed"
  assert_output "$(printf '%s\n' run-p1-i2.scope run-me.service)"
  run grep -c 'fix(unit): run-p2794638\|fix(unit): run-u77\|fix(unit): hd-proof' "$BOARD"
  assert_output 0
}

@test "triage: a gone unit reset with nothing else at fault is WORKED, and its old row closes" {
  triage_setup
  echo 'gone.service exit-code not-found' > "$SANDBOX/failed"
  board_row ' ' 'fix(unit): gone.service failed: exit-code, the unit file is gone'
  board_row ' ' 'fix(unit): fixed.service failed: exit-code'
  hand_row '/' 'fix(unit): started.service failed: exit-code'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'fix(unit): gone\|fix(unit): fixed' "$BOARD"
  assert_output 0
  run grep -c 'fix(unit): started' "$BOARD"
  assert_output 1
  run outcome
  assert_output WORKED
  run grep -c "outcome=WORKED 2 recovered rows closed 1 failed units reset" "$AGENTCTL_STATE_DIR/fleet-bench/activity.log"
  assert_output 1
}

@test "triage: unit rows stay open when systemctl cannot list the failed units" {
  triage_setup
  board_row ' ' 'fix(unit): fixed.service failed: exit-code'
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/systemctl-stub"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'fix(unit): fixed' "$BOARD"
  assert_output 1
}

@test "triage: nothing at fault is a NOOP that writes nothing to the board" {
  triage_setup
  watch drift OK -90000 normal
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'no runner, unit, watch or log error at fault'
  run grep -Ec -- ' (add|edit|done|drop) ' "$NLOG"
  assert_output 0
  run "$SUBJECT_TRIAGE" triage --bogus
  assert_failure 2
}

@test "triage: a recovered watch or hold row closes with a run proof; dry run names it and writes nothing" {
  triage_setup
  watch drift OK -90000 normal
  board_row ' ' 'check(watch): drift tripped since 2026-11-01, expected: drift is healthy.'
  board_row ' ' 'fix(hold): liveness-179 went red after cleanup merges nc-76 (pr 1 at abc)'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'retire: check(watch): drift tripped since'
  assert_line 'retire: fix(hold): liveness-179 went red'
  run grep -Ec -- ' (add|edit|done|drop) ' "$NLOG"
  assert_output 0
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'tripped since\|went red' "$BOARD"
  assert_output 0
  run grep -c -- '--owner agent done .* --proof run:fleet-bench-triage-' "$NLOG"
  assert_output 2
  run outcome
  assert_output WORKED
}

# 2026-12-28: 69 of 169 machine-row reopens came under an hour after a clear pass closed the row (ar-11671).
@test "triage: a watch row stays on a clear pass and closes once the watch reads OK past TRIAGE_CLEAR_HOLD" {
  triage_setup
  export TRIAGE_CLEAR_HOLD=3600
  watch drift OK -1800 normal
  board_row ' ' 'check(watch): drift tripped since 2026-11-01, expected: drift is healthy.'
  BENCH_NOW=$T0 run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'check(watch): drift tripped since' "$BOARD"
  assert_output 1
  BENCH_NOW=$((T0 + 1799)) run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'retire: check(watch): drift tripped since'
  # OK for the whole hold: it closes
  BENCH_NOW=$((T0 + 1800)) run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'check(watch): drift tripped since' "$BOARD"
  assert_output 0
  run grep -c -- '--owner agent done .* --proof run:fleet-bench-triage-' "$NLOG"
  assert_output 1
}

# 2026-12-04: the rows and the retire each read the queue, the holds and the runner logs, about 12s a pass twice over (ar-7459).
@test "triage: one pass reads the queue once for its hold rows and its retire, and still retires a recovered row" {
  triage_setup
  export TRIAGE_ITEMS_CMD=items-stub; ITEMS="$SANDBOX/items.jsonl"; : > "$ITEMS"
  printf '#!/usr/bin/env bash\necho "$*" >> %q.calls\ncat %q\n' "$ITEMS" "$ITEMS" > "$SANDBOX/bin/items-stub"; chmod +x "$SANDBOX/bin/items-stub"
  watch drift OK -90000 normal
  board_row ' ' 'check(watch): drift tripped since 2026-11-01, expected: drift is healthy.'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'retire: check(watch): drift tripped since'
  run grep -c . "$ITEMS.calls"
  assert_output 1
  # NEGATIVE CONTROL: an unreadable queue retires nothing, as before.
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/items-stub"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'retire:'
}

@test "triage: a started watch row no live item holds closes on recovery; one a live item holds stays" {
  triage_setup
  export TRIAGE_ITEMS_CMD=items-stub; ITEMS="$SANDBOX/items.jsonl"
  printf '#!/usr/bin/env bash\ncat %q\n' "$ITEMS" > "$SANDBOX/bin/items-stub"; chmod +x "$SANDBOX/bin/items-stub"
  watch drift OK -90000 normal
  watch load OK -90000 normal
  board_row '/' 'check(watch): drift tripped since 2026-11-01, expected: drift is healthy. <!-- id:ar-9001 -->'
  board_row '/' 'check(watch): load tripped since 2026-11-01, expected: load is healthy. <!-- id:ar-9002 -->'
  # ar-9001's item closed with no PR; ar-9002's is still running
  printf '%s\n' '{"slug":"red-drift","state":"done","status":"ok","row":"agent-runtime:ar-9001"}' \
    '{"slug":"red-load","state":"running","row":"agent-runtime:ar-9002"}' > "$ITEMS"
  # a started row by hand (no id, no cause), and a started row on the human sheet, are worked by hand: both stay
  watch idle OK -90000 normal
  watch sheet OK -90000 normal
  hand_row '/' 'check(watch): idle tripped since 2026-11-01, expected: idle is healthy.'
  BOARD="$BOARD.agent-runtime" board_row '/' 'check(watch): sheet tripped since 2026-11-01, expected: sheet is healthy. <!-- id:ar-9003 -->'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'retire: check(watch): drift tripped since'
  refute_line 'retire: check(watch): load tripped since'
  refute_line 'retire: check(watch): idle tripped since'
  refute_line 'retire: check(watch): sheet tripped since'
  # negative control: the queue cannot be read, so retire closes nothing at all
  printf '#!/usr/bin/env bash\nexit 1\n' > "$SANDBOX/bin/items-stub"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'retire: check(watch)'
}

@test "triage: a recovered watch's row on the human sheet closes too; a still-red watch's is not retired" {
  triage_setup
  watch drift OK -90000 normal
  watch spend TRIP -25200 high
  # drift's row carries its cause, spend's predates causes and is stamped by backfill (ar-9808)
  printf 'board.md\t9\tcheck(watch): drift tripped since 2026-11-01, expected: drift is healthy.\t- [ ] check(watch): drift tripped since 2026-11-01 <!-- %s -->\n' "$(caused 'check(watch): drift tripped since' ar-91)" > "$BOARD.agent-runtime"
  printf 'board.md\t10\tcheck(watch): spend tripped since 2026-11-01, expected: spend is healthy.\t- [ ] check(watch): spend tripped since 2026-11-01 <!-- id:ar-92 -->\n' >> "$BOARD.agent-runtime"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'retire: check(watch): drift tripped since'
  refute_line 'retire: check(watch): spend tripped since'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'drift tripped since' "$BOARD.agent-runtime"
  assert_output 0
  # the sheet row is its key's by its cause, whatever its title says now: a retitled row still closes
  printf 'board.md\t9\tdrift row, retitled\t- [ ] drift row, retitled <!-- %s -->\n' "$(caused 'check(watch): drift tripped since' ar-93)" > "$BOARD.agent-runtime"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'retitled' "$BOARD.agent-runtime"
  assert_output 0
}

@test "triage: a tripped watch keeps its row whatever its age, a started row is left, other rows are not touched" {
  triage_setup
  watch spend TRIP -600 normal      # inside the flap window: no new row, but still red
  watch drift OK -90000 normal
  board_row ' ' 'check(watch): spend tripped since 2026-11-01, expected: spend is healthy.'
  hand_row '/' 'check(watch): drift tripped since 2026-11-01, expected: drift is healthy.'
  board_row ' ' 'check(watch): re-run the runner-score probe now the judge is typed'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- '--owner agent done' "$NLOG"
  assert_output 0
  run grep -c 'check(watch)' "$BOARD"
  assert_output 3
}

@test "triage: a cause red again reopens its newest closed row instead of filing a new one" {
  triage_setup
  watch spend TRIP -25200 urgent
  watch drift TRIP -25200 normal
  watch load TRIP -25200 normal
  # spend closed twice on this board; drift only on another board; load only in another profile
  closed_feed 'personal agent-runtime ar-70 2026-11-10 check(watch): spend tripped since 2026-11-09, expected: old' \
    'personal agent-runtime ar-77 2026-11-14 check(watch): spend tripped since 2026-11-13, expected: old' \
    'personal game g-5 2026-11-15 check(watch): drift tripped since 2026-11-13, expected: old' \
    'bnb agent-runtime ar-80 2026-11-15 check(watch): load tripped since 2026-11-13, expected: old'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 reopened'
  run grep -c -- '^ptask agent-runtime reopen ar-77 --why fleet-bench: check(watch): spend tripped since red again --drop-hold$' "$NLOG"
  assert_output 1
  run grep -c -- '--owner agent edit ar-77 --text check(watch): spend tripped since ' "$NLOG"
  assert_output 1
  # the reopen's own stamp is the trip's history: no detail line of its own (ar-9808)
  run grep -c -- 'red again after it closed' "$NLOG"
  assert_output 0
  run grep -c -- '--owner agent add check(watch): spend' "$NLOG"
  assert_output 0
  # negative control: a row closed on another board or in another profile is not this cause's row
  run grep -c -- 'reopen' "$NLOG"
  assert_output 1
  run grep -Ec -- '--owner agent add check\(watch\): (drift|load) tripped since' "$NLOG"
  assert_output 2
}

@test "triage: a watch below high leaves its closed row closed and goes to the gated add (ar-10988)" {
  triage_setup
  watch spend TRIP -25200 normal
  closed_feed 'personal agent-runtime ar-77 2026-11-14 check(watch): spend tripped since 2026-11-13, expected: old'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- 'reopen' "$NLOG"
  assert_output 0
  run grep -c -- '--owner agent add check(watch): spend tripped since' "$NLOG"
  assert_output 1
}

@test "triage: a closed row filed as written with its leading #from/fleet-bench is still its key's row, so a red again reopens it (ar-8618)" {
  triage_setup
  watch spend TRIP -25200 urgent
  closed_feed 'personal agent-runtime ar-77 2026-11-14 #from/fleet-bench check(watch): spend tripped since 2026-11-13, expected: old'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 reopened'
  run grep -c -- '^ptask agent-runtime reopen ar-77 ' "$NLOG"
  assert_output 1
  run grep -c -- '--owner agent add check(watch): spend' "$NLOG"
  assert_output 0
}

@test "triage: a reopen that fails is said and the cause is filed as a new row" {
  triage_setup
  watch spend TRIP -25200 urgent
  closed_feed 'personal agent-runtime ar-77 2026-11-14 check(watch): spend tripped since 2026-11-13, expected: old'
  touch "$BOARD.reopen-fails"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'could not reopen ar-77 for check(watch): spend tripped since: filing a new row'
  run grep -c -- '--owner agent add check(watch): spend tripped since' "$NLOG"
  assert_output 1
}

# ar-9808: a row is its cause, not its title. A row someone retitled is still its cause's row.
@test "triage: a row retitled by hand is still its cause's row: a red again files and retitles nothing, a recovery retires it by id" {
  triage_setup
  watch spend TRIP -25200 urgent
  printf 'board.md\t5\t%s\t- [ ] %s <!-- id:ar-61 cause:check.watch:spend+tripped+since origin:fleet-bench -->\n' \
    'check(telemetry): spend budget burned early' 'check(telemetry): spend budget burned early' > "$BOARD"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -Ec -- '--owner agent (add|edit)' "$NLOG"
  assert_output 0
  watch spend OK -90000 urgent
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- '--owner agent done ar-61 --proof run:fleet-bench-triage-' "$NLOG"
  assert_output 1
  # NEGATIVE CONTROL: the same title with no cause (a hand row) is no key's row: the red files its own
  : > "$NLOG"; watch spend TRIP -25200 urgent
  hand_row ' ' 'check(watch): spend tripped since 2026-11-01, expected: spend is healthy.'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- '--owner agent add check(watch): spend tripped since .* --origin fleet-bench --cause check.watch:spend+tripped+since ' "$NLOG"
  assert_output 1
}

@test "triage: a keyed agent row filed before causes is stamped with its key's cause, then retired by it; a dry run only prints the mapping" {
  triage_setup
  watch drift OK -90000 normal
  printf 'board.md\t5\t%s\t- [ ] %s <!-- id:ar-62 -->\n' \
    'check(watch): drift tripped since 2026-11-01, expected: -' 'check(watch): drift tripped since 2026-11-01, expected: -' > "$BOARD"
  hand_row ' ' 'check(watch): load tripped since 2026-11-01, expected: -'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'backfill: ar-62 cause:check.watch:drift+tripped+since (check(watch): drift tripped since)'
  assert_line 'retire: check(watch): drift tripped since'
  run grep -Ec -- ' (add|edit|done) ' "$NLOG"
  assert_output 0
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- '--owner agent edit ar-62 --cause check.watch:drift+tripped+since --origin fleet-bench$' "$NLOG"
  assert_output 1
  run grep -c -- '--owner agent done ar-62 --proof run:fleet-bench-triage-' "$NLOG"
  assert_output 1
  # NEGATIVE CONTROL: a row with no id cannot be stamped, so it is neither stamped nor retired
  run grep -Ec -- '--owner agent (edit|done) .*load' "$NLOG"
  assert_output 0
}

@test "triage: a backfilled runner row takes its key's cause with no trailing space, so it matches board_upsert's pass key (fix.runner:gc+is)" {
  triage_setup
  # a keyed runner row filed before causes: its title carries the space after `is`, no cause marker yet
  printf 'board.md\t5\tfix(runner): gc is \t- [ ] fix(runner): gc is <!-- id:ar-62 -->\n' > "$BOARD"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'backfill: ar-62 cause:fix.runner:gc+is (fix(runner): gc is)'
  refute_line --partial 'cause:fix.runner:gc+is+'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c -- '--owner agent edit ar-62 --cause fix.runner:gc+is --origin fleet-bench$' "$NLOG"
  assert_output 1
}

# key_of <row text>: group 1 of BOARD_KEY_ERE, the key board_upsert and triage_retire find the row by
key_of() {
  # shellcheck source=../../../.local/lib/board-keys.sh
  . "$REPO_ROOT/.local/lib/board-keys.sh"
  [[ $1 =~ $BOARD_KEY_ERE ]] && printf '%s\n' "${BASH_REMATCH[1]}"
}

@test "board keys: a watch row's key is its name and 'tripped since'" {
  assert_equal "$(key_of 'check(watch): spend tripped since 2026-11-01, expected: spend is healthy. #high')" 'check(watch): spend tripped since'
}

@test "board keys: an alert row's key is its alert, host and 'firing'" {
  assert_equal "$(key_of 'check(alert): NodeDown hp-victus firing, alertmanager-fleet tripped since 2026-11-01, expected: -')" 'check(alert): NodeDown hp-victus firing'
  assert_equal "$(key_of 'check(alert): NodeDown hp-victus firing since 2026-10-31, alertmanager-fleet tripped since 2026-11-01, expected: -')" 'check(alert): NodeDown hp-victus firing'
}

@test "board keys: a red row's key is its item, one word or two, and 'is red'" {
  assert_equal "$(key_of 'check(red): watch voice-puck is red')" 'check(red): watch voice-puck is red'
  assert_equal "$(key_of 'check(red): voice-puck is red')" 'check(red): voice-puck is red'
  assert_equal "$(key_of 'check(red): watch voice-puck is red since 2026-12-14 #low')" 'check(red): watch voice-puck is red'
}

@test "board keys: a flipped-red watch row's key carries its row prefix, name and trip day" {
  assert_equal "$(key_of 'fix(tests): flake-json-stale flipped red 2026-11-30, expected: flake.json is fresh. #high')" 'fix(tests): flake-json-stale flipped red 2026-11-30'
}

@test "board keys: key_watch names the watch in either watch row shape, and nothing in another row" {
  . "$REPO_ROOT/.local/lib/board-keys.sh"
  assert_equal "$(key_watch 'check(watch): spend tripped since 2026-11-01, expected: -')" spend
  assert_equal "$(key_watch 'fix(tests): playground-false-red flipped red 2026-11-30, expected: -')" playground-false-red
  run key_watch 'fix(hold): liveness-179 went red after cleanup merges nc-76'
  assert_failure
}

@test "board keys: key_cause writes a key as a readable cause that cause_key reads back, and refuses one past CAUSE_MAX" {
  . "$REPO_ROOT/.local/lib/board-keys.sh"
  assert_equal "$(key_cause 'check(watch): spend tripped since')" 'check.watch:spend+tripped+since'
  assert_equal "$(key_cause 'fix(unit): agentctl@gc.service failed')" 'fix.unit:agentctl@gc.service+failed'
  local k
  for k in 'check(watch): spend tripped since' 'fix(logs): fleet-dispatch error 5311afbe:' 'check(alert): a+b=c x--y h\xc3\xa9llo firing'; do
    k=$(printf '%b' "$k")
    assert_equal "$(cause_key "$(key_cause "$k")")" "$k"
  done
  # no cause carries "--", the notes marker's end
  run key_cause 'check(alert): x--y firing'
  refute_output --partial -- '--'
  run key_cause "check(watch): $(printf 'x%.0s' {1..130}) tripped since"
  assert_failure
  # one key is one cause in every locale: a UTF-8 process lowercases no byte the C locale keeps
  k=$(printf '%b' 'check(alert): \xc3\x89t\xc3\xa9 x firing')
  assert_equal "$(LC_ALL=en_US.UTF-8 key_cause "$k")" "$(LC_ALL=C key_cause "$k")"
}

@test "board keys: a lesson guard row's key ends at its hash's colon" {
  assert_equal "$(key_of 'check(lesson): guard 0a1b2c3d: lesson "x" (a.md, last 2026-11-01) was found again in 4 dream sweeps')" 'check(lesson): guard 0a1b2c3d:'
}

@test "board keys: a hold row's key is its name and 'went red'" {
  assert_equal "$(key_of 'fix(hold): liveness-179 went red after cleanup merges nc-76 (pr 1 at abc)')" 'fix(hold): liveness-179 went red'
}

@test "board keys: a log row's key ends at its signature's colon" {
  assert_equal "$(key_of 'fix(logs): alpha error 8b645240: alpha: queue item x may not spill')" 'fix(logs): alpha error 8b645240:'
}

@test "board keys: a unit row's key is its unit and 'failed'" {
  assert_equal "$(key_of 'fix(unit): foo.service failed: exit-code #high')" 'fix(unit): foo.service failed'
}

@test "board keys: a runner row's key is its name and 'is'" {
  assert_equal "$(key_of 'fix(runner): beta is FAILED: 2026-10-30 why: no answer block #high')" 'fix(runner): beta is '
}

@test "board keys: a typed row someone wrote is no key, so the triager may rewrite it" {
  run key_of 'fix(logs): rotate the dream logs weekly #size/s'
  assert_failure
  run key_of 'fix(unit): the pane timer misses a beat'
  assert_failure
  run key_of 'fix(unit): tests failed on CI and nobody noticed'
  assert_failure
}

@test "triage: a runner row keeps a reason whose cause sits past 100 characters (ar-9301)" {
  triage_setup
  mkdir -p "$AGENTCTL_STATE_DIR/beta"
  printf "NAME=beta\nSCHEDULE='*-*-* 04:00'\n" > "$LEDGER_CONF_DIR/beta.conf"
  printf FAILED > "$AGENTCTL_STATE_DIR/beta/last-outcome"
  printf '[2026-12-12T04:47:00-08:00] outcome=FAILED why: 1 landed in 2 run(s); conduct exit 1: closed train #3933: its shape gate stopped on #3835; the members keep their queue places\n' \
    > "$AGENTCTL_STATE_DIR/beta/activity.log"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --partial 'fix(runner): beta is FAILED: 2026-12-12 why: 1 landed in 2 run(s); conduct exit 1: closed train #3933: its shape gate stopped on #3835; the members keep their queue places'
}

@test "board keys: every row triage files from a runner, unit, watch or remote red is a key, its prefix the key" {
  triage_setup
  printf '#!/usr/bin/env bash\necho "watch voice-puck"\n' > "$SANDBOX/bin/red-stub"; chmod +x "$SANDBOX/bin/red-stub"
  export TRIAGE_RED_CMD=red-stub
  mkdir -p "$AGENTCTL_STATE_DIR/beta"
  printf "NAME=beta\nSCHEDULE='*-*-* 04:00'\n" > "$LEDGER_CONF_DIR/beta.conf"
  printf FAILED > "$AGENTCTL_STATE_DIR/beta/last-outcome"
  printf '[2026-10-30T04:00:00-07:00] outcome=FAILED why: no answer block\n' > "$AGENTCTL_STATE_DIR/beta/activity.log"
  echo 'foo.service exit-code loaded' > "$SANDBOX/failed"
  watch spend TRIP -25200 urgent
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --partial 'fix(runner): beta is'
  assert_line --partial 'check(red): watch voice-puck is red'
  local line n=0
  while IFS= read -r line; do
    [[ $line == fleet-bench:* ]] && continue
    [ -n "$(key_of "$line")" ] || fail "fleet-bench filed a row the triager would rewrite: $line"
    n=$((n + 1))
  done <<<"$output"
  assert_equal "$n" 4
}

@test "triage: a red row retires on a read red list, a runner row on a verdict that is no fault; a lesson row is retro's (P6)" {
  triage_setup
  watch drift OK -90000 normal
  printf "NAME=beta\nSCHEDULE='*-*-* 04:00'\n" > "$LEDGER_CONF_DIR/beta.conf"
  printf "NAME=delta\nSCHEDULE='*-*-* 05:00'\n" > "$LEDGER_CONF_DIR/delta.conf"
  mkdir -p "$AGENTCTL_STATE_DIR/beta" "$AGENTCTL_STATE_DIR/delta"
  printf WORKED > "$AGENTCTL_STATE_DIR/beta/last-outcome"
  printf STALLED > "$AGENTCTL_STATE_DIR/delta/last-outcome"
  printf '[2026-10-30T05:00:00-07:00] outcome=STALLED lock held 40m\n' > "$AGENTCTL_STATE_DIR/delta/activity.log"
  board_row ' ' 'check(red): watch voice-puck is red'
  board_row ' ' 'fix(runner): beta is FAILED: 2026-10-30 why: gone'
  board_row ' ' 'fix(runner): delta is STALLED: 2026-10-30 lock held 40m'
  board_row ' ' 'fix(runner): gamma is FAILED: 2026-10-30 why: gone'
  board_row ' ' 'check(lesson): guard 0a1b2c3d: lesson "x" (a.md, last 2026-11-01) was found again in 4 dream sweeps'
  board_row ' ' 'check(watch): drift tripped since 2026-11-01, expected: drift is healthy.'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'retire: check(watch): drift tripped since'
  assert_line 'retire: check(red): watch voice-puck is red'
  # beta now reads WORKED: cleared; delta still STALLED; gamma has no conf here, so no verdict says it cleared
  assert_line --partial 'retire: fix(runner): beta is'
  refute_line --partial 'retire: fix(runner): delta'
  refute_line --partial 'retire: fix(runner): gamma'
  refute_line --partial 'retire: check(lesson)'
  # NEGATIVE CONTROL: a red list that could not be read closes no red row
  export TRIAGE_RED_CMD=false
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_line --partial 'retire: check(red)'
  assert_line --partial 'retire: fix(runner): beta is'
}

@test "triage: a queue that cannot be read closes no row: unknown is not recovered" {
  triage_setup
  watch drift OK -90000 normal
  board_row ' ' 'check(watch): drift tripped since 2026-11-01, expected: drift is healthy.'
  export TRIAGE_ITEMS_CMD=false
  : > "$NLOG"
  run "$SUBJECT_TRIAGE" triage
  run grep -c -- '--owner agent done' "$NLOG"
  assert_output 0
  run grep -c 'check(watch): drift' "$BOARD"
  assert_output 1
}

@test "triage: a watch read that fails retires no watch row: unread is not recovered" {
  triage_setup
  watch spend TRIP -25200 high
  board_row ' ' 'check(watch): spend tripped since 2026-11-01, expected: spend is healthy.'
  # a flag the binary refuses fails every watch-reds call, as a stale or missing build does
  export TRIAGE_WATCH_HIGH_AFTER=x
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'retire: cannot read the watch keys'
  refute_output --partial 'retire: check(watch): spend'
}

@test "triage: a watch at ERROR keeps its row: a probe that could not run is not a recovery" {
  triage_setup
  watch drift ERROR -90000 normal
  board_row ' ' 'check(watch): drift tripped since 2026-11-01, expected: drift is healthy.'
  run "$SUBJECT_TRIAGE" triage
  run grep -c -- '--owner agent done' "$NLOG"
  assert_output 0
}

@test "triage: a row in no shape triage writes stays open, however close its words" {
  triage_setup
  watch drift OK -90000 normal
  board_row ' ' 'check(watch): drift went red again after the deploy, look at the logs'
  board_row ' ' 'fix(hold): drift tripped since yesterday'
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'retire:'
}

@test "triage: a row that will not close is said, and new reds are still filed" {
  triage_setup
  watch drift OK -90000 normal
  watch spend TRIP -90000 normal
  board_row ' ' 'check(watch): drift tripped since 2026-11-01, expected: drift is healthy.'
  touch "$BOARD.done-fails"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'retire: could not close check(watch): drift tripped since'
  run grep -c 'check(watch): spend' "$BOARD"
  assert_output 1
}

@test "triage: a dry run with an unreadable board records no outcome" {
  triage_setup
  BENCH_NOTES_CMD=false run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output --partial 'agent board unreadable'
  run outcome
  refute_output FAILED
}

# quietrun <runner> <finished offset>: a run that wrote no stderr, its empty range at the log's end
quietrun() {
  local b; b=$(stat -c %s "$AGENTCTL_STATE_DIR/$1.stderr.log")
  jq -cn --arg n "$1" --argjson f $((T0 + $2)) --argjson b "$b" \
    '{name: $n, finished: $f, outcome: "NOOP", err: [$b, $b]}' >> "$AGENTCTL_STATE_DIR/runs.jsonl"
}

@test "triage: a fault arriving while board_days is past board_days_max is still filed and queued as a red" {
  log_triage_setup
  agent_feed open open
  echo board_days_max=1 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" room
  assert_failure
  lock_route '#size/m'
  run "$SUBJECT_TRIAGE" triage
  assert_success
  refute_output --partial held
  assert_output --partial '1 queued as red fixes'
  run grep -c 'fix(logs): alpha error' "$BOARD"
  assert_output 1
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red cause:$(cause_of) "
}

@test "triage: a stderr error seen in two runs is one row; one seen once and a rotated range are none" {
  log_triage_setup
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^fix\(logs\): alpha error [0-9a-f]{8}: error: lock /run/a/1\.lock held by pid 4411 #low$'
  assert_equal "$(grep -c . <<<"$output")" 1
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'fix(logs): alpha error' "$BOARD"
  assert_output 1
  [ ! -s "$PLOG" ]
}

# ar-9796: an error-looking info line seen in two runs filed a fix(logs) row of its own
@test "triage: info lines that look like errors are no row; inbox-triage refusing another row still is one" {
  log_triage_setup
  local n
  for n in 1 2; do
    errlog kick $((n * -600)) \
      "fleet-dispatch-kick: kick: started $n queue item(s), then one launch failed" \
      "inbox-triage: agent-runtime: left in place, the board's intake refused it: #from/fleet-bench fix(logs): x error 1a2b3c4d: failed" \
      "HEAD is now at 1a2b3c$n fix(x): a failed run retries" \
      "inbox-triage: agent-runtime: left in place, the board's intake refused it: #from/ar-9180 fix(x): build failed"
  done
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_line --partial 'then one launch failed'
  refute_line --partial 'HEAD is now at'
  # the echo and the refusal differ past the sample's cut, so one kick row is the refusal alone
  assert_line --regexp '^fix\(logs\): kick error [0-9a-f]{8}: inbox-triage: agent-runtime: left in place, '
  assert_equal "$(grep -c '^fix(logs): kick ' <<<"$output")" 1
}

# ar-9897: bash's exec failures carry none of error|fatal|traceback|failed, so 105 of them filed no row
@test "triage: bash exec failures (argument list too long, command not found, no such file, an unbound variable) are rows; a bash warning is none" {
  log_triage_setup
  local n
  for n in 1 2; do
    errlog bashrun $((n * -600)) \
      'verdicts.sh: line 80: /usr/sbin/jq: Argument list too long' \
      'fleet-dispatch: line 12: agent-qeue: command not found' \
      'env: /opt/x/bin/run: No such file or directory' \
      "proof.sh: line 3$n: VERDICT: unbound variable" \
      'verdicts.sh: line 41: warning: command substitution: ignored null byte in input'
  done
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^fix\(logs\): bashrun error [0-9a-f]{8}: .*/usr/sbin/jq: Argument list too long'
  assert_line --regexp '^fix\(logs\): bashrun error [0-9a-f]{8}: .*agent-qeue: command not found'
  assert_line --regexp '^fix\(logs\): bashrun error [0-9a-f]{8}: .*No such file or directory'
  assert_line --regexp '^fix\(logs\): bashrun error [0-9a-f]{8}: .*VERDICT: unbound variable'
  # a bash warning matches the line prefix but the script ran past it: TRIAGE_INFO_RE keeps it off the board
  refute_line --partial 'ignored null byte'
}

@test "triage: a stderr error none of the runner's newest two readable runs logs is no row" {
  log_triage_setup
  # one clean run is an intermittent gap, two are the fix gone live; quiet runs count, and a
  # rotated range or an err with no numbers is no run
  errlog alpha -60 'all good'
  jq -cn --argjson f "$T0" '{name: "alpha", finished: $f, err: []}' >> "$AGENTCTL_STATE_DIR/runs.jsonl"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'integer expression'
  assert_line --regexp '^fix\(logs\): alpha error [0-9a-f]{8}: error: lock /run/a/1\.lock held by pid 4411 #low$'
  quietrun alpha -40
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output ''
  errlog alpha -30 'error: lock /run/e/5.lock held by pid 6'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line --regexp '^fix\(logs\): alpha error [0-9a-f]{8}: error: lock /run/a/1\.lock held by pid 4411 #low$'
}

@test "triage: a log row whose error the runner's newest runs no longer log closes; a live one or a thinly read runner keeps it" {
  log_triage_setup
  local live
  live=$("$SUBJECT_TRIAGE" triage --dry-run | grep -oE '^fix\(logs\): alpha error [0-9a-f]{8}:')
  [ -n "$live" ]
  local once; once=$(printf 'alpha\t%s' 'error: seen once' | sha1sum | cut -c1-8)
  errlog alpha -30 'error: seen once'   # in the newest run: too few runs to file, but not gone
  errlog beta -60 'all good'   # one readable run is not enough to call its error gone
  # board keys are lowercase; the newest run of all logs no error line, so the read ends on a clean run
  errlog Delta -60 'all good'; errlog Delta 5 'all good'
  board_row ' ' "$live error: lock P held by pid N"
  board_row ' ' 'fix(logs): alpha error 8b645240: alpha: queue item x may not spill to lazer: tier'
  board_row ' ' "fix(logs): alpha error $once: error: seen once"
  board_row ' ' 'fix(logs): beta error 1234abcd: error: beta broke'
  board_row ' ' 'fix(logs): gamma error 5678cdef: error: gamma never ran'
  board_row ' ' 'fix(logs): delta error 9abc0123: error: delta broke'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line 'retire: fix(logs): alpha error 8b645240:'
  assert_line 'retire: fix(logs): delta error 9abc0123:'
  refute_line "retire: $live"
  refute_line "retire: fix(logs): alpha error $once:"
  refute_line --partial 'retire: fix(logs): beta'
  refute_line --partial 'retire: fix(logs): gamma'
  # with no run ledger nothing was read, so no log row is a recovery
  rm "$AGENTCTL_STATE_DIR/runs.jsonl"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'retire: fix(logs)'
}

@test "triage: reading a run's stderr range writes no Broken pipe when SIGPIPE is ignored, as some launchers leave it" {
  log_triage_setup
  # a later run big enough that a reader stopping at the range end would cut a pipe mid-write
  errlog alpha -100 $(seq 1 60000)
  run bash -c 'trap "" PIPE; exec "$1" triage --dry-run' _ "$SUBJECT_TRIAGE"
  assert_success
  refute_output --partial 'Broken pipe'
  assert_line --regexp '^fix\(logs\): alpha error [0-9a-f]{8}: error: lock /run/a/1\.lock held by pid 4411 #low$'
}
