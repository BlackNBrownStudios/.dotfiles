#!/usr/bin/env bats
# fleet-lease: exactly one machine runs the singleton lanes. The store's remotes are local bare
# repos, each "machine" is a peer clone under the sandbox with its own FLEET_HOST, and the clock is
# FLEET_LEASE_NOW, so expiry needs no wait.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  BIN="$REPO_ROOT/.local/bin/fleet-lease"
  export STORE_SYNC_SSH_KEY=/nonexistent
  R="$SANDBOX/remotes" ORIGIN="$SANDBOX/remotes/origin.git" BACKUP="$SANDBOX/remotes/backup.git"
  mkdir -p "$R"
  git init -q --bare -b master "$ORIGIN"
  git init -q --bare -b master "$BACKUP"
  export STORE_SYNC_CONF="$SANDBOX/store.env"
  conf "$ORIGIN"
  export AGENTCTL_CONF_DIR="$SANDBOX/agents"
  mkdir -p "$AGENTCTL_CONF_DIR"
  printf 'KIND=oneshot\nSCOPE=singleton\n' > "$AGENTCTL_CONF_DIR/fleet-dispatch.conf"
  printf 'KIND=oneshot\nSCOPE=every-node\n' > "$AGENTCTL_CONF_DIR/tmp-gc.conf"
  printf 'KIND=persistent\nSCOPE=singleton\n' > "$AGENTCTL_CONF_DIR/sentinel.conf"
  printf 'KIND=persistent\nSCOPE=every-node\n' > "$AGENTCTL_CONF_DIR/local-watch.conf"
  T0=1800000000
  export FLEET_LEASE_NOW=$T0
  # fleet-node, as a stub: `home` is the real one on the lease's clock, reading the records in the machine's
  # store; `tools` exits 0 on a machine with a tools-ok file in its store, else one lack.
  cat > "$SANDBOX/node-stub" <<EOS
#!/bin/sh
[ "\$1" != home ] || FLEET_NODE_NOW=\$FLEET_LEASE_NOW exec "$REPO_ROOT/.local/bin/fleet-node" "\$@"
[ -e "\$AGENT_STORE_DIR/tools-ok" ] || { echo "rbw is locked: rbw unlock"; exit 1; }
EOS
  chmod +x "$SANDBOX/node-stub"
  export FLEET_LEASE_NODE="$SANDBOX/node-stub" FLEET_LEASE_HOMES_FILE="$SANDBOX/lease-homes"
  peer a; peer b
}

# conf <origin url>: the machine-wide store.env.
conf() { printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$1" "$BACKUP" > "$STORE_SYNC_CONF"; }

# peer <name>: a joined store at $SANDBOX/<name>.
peer() { mkdir -p "$SANDBOX/$1/.sync"; echo joined > "$SANDBOX/$1/.sync/peer"; }

# on <name> <args...>: fleet-lease as that machine, with its own store and Sentinel state.
on() { local m="$1"; shift; AGENT_STORE_DIR="$SANDBOX/$m" FLEET_HOST="$m" SENTINEL_STATE="${SENTINEL_STATE:-$SANDBOX/$m/watch-companion}" "$BIN" "$@"; }

# holder <bare repo> -> the holder its lease branch names.
holder() { git -C "$1" show lease/fleet:lease | sed -n 's/^holder=//p'; }

@test "a free lease goes to the first machine that asks, and the other skips every singleton" {
  run on a fleet-dispatch
  assert_success
  assert_output --partial "a took the fleet lease on origin"
  assert_equal "$(holder "$ORIGIN")" a
  assert_equal "$(holder "$BACKUP")" a
  run -1 on b fleet-dispatch
  assert_output --partial "fleet-dispatch is a singleton and a holds the fleet lease"
  # A lane with no conf (fleet-state, agent-web) is a singleton too.
  run -1 on b fleet-state
  # The negative control: an every-node lane runs on both.
  run on b tmp-gc
  assert_success
  assert_output ""
}

@test "two machines that take a free lease at once: exactly one runs, every round" {
  local round rc_a rc_b
  for round in 1 2 3 4 5; do
    export FLEET_LEASE_NOW=$((T0 + round * 1000))   # every earlier lease has lapsed
    rm -f "$SANDBOX"/[ab]/.sync/lease-fleet
    on a fleet-dispatch 2>/dev/null & local pa=$!
    on b fleet-dispatch 2>/dev/null & local pb=$!
    rc_a=0; wait "$pa" || rc_a=$?
    rc_b=0; wait "$pb" || rc_b=$?
    [ $(( (rc_a == 0) + (rc_b == 0) )) = 1 ] || fail "round $round: a exited $rc_a and b $rc_b"
  done
}

@test "a take that read a stale tip is refused by the remote, and the loser reads the winner" {
  on a fleet-dispatch 2>/dev/null
  # b's first lease fetch does nothing, so it reads an older tip than origin's: no lease at all.
  mkdir -p "$SANDBOX/bin"
  cat > "$SANDBOX/bin/git" <<EOF
#!/usr/bin/env bash
if [[ " \$* " == *" --depth=1 "* ]] && [ -e "$SANDBOX/stale-once" ]; then rm -f "$SANDBOX/stale-once"; exit 0; fi
exec $(command -v git) "\$@"
EOF
  chmod +x "$SANDBOX/bin/git"
  touch "$SANDBOX/stale-once"
  PATH="$SANDBOX/bin:$PATH" run -1 on b fleet-dispatch
  assert_output --partial "a holds the fleet lease"
  [ ! -e "$SANDBOX/stale-once" ] || fail "the stale fetch never ran"
  assert_equal "$(holder "$ORIGIN")" a
}

@test "a holder that stops renewing loses the lease when it lapses, to the next machine that asks" {
  on a fleet-dispatch 2>/dev/null
  run -1 on b fleet-dispatch
  export FLEET_LEASE_NOW=$((T0 + 301))
  run on b fleet-dispatch
  assert_success
  assert_output --partial "b took the fleet lease"
  assert_equal "$(holder "$ORIGIN")" b
  run -1 on a fleet-dispatch
  assert_output --partial "b holds the fleet lease"
}

@test "the holder passes the gate with no remote at all until its lease nears expiry" {
  on a fleet-dispatch 2>/dev/null
  conf "$SANDBOX/remotes/gone.git"
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$R/gone.git" "$R/gone2.git" > "$STORE_SYNC_CONF"
  run on a fleet-dispatch
  assert_success
  run -2 on b fleet-dispatch
  assert_output --partial "no remote of the store answered, so b cannot tell"
  # Inside the margin the holder must reach a remote, so it stops too.
  export FLEET_LEASE_NOW=$((T0 + 250))
  run -2 on a fleet-dispatch
}

@test "while origin is unreachable backup decides, and origin's holder takes backup back" {
  conf "$R/gone.git"
  run on a fleet-dispatch
  assert_success
  assert_output --partial "a took the fleet lease on backup"
  run -1 on b fleet-dispatch
  # origin answers again, a's lease lapses there unwritten: b takes origin and writes over backup.
  conf "$ORIGIN"
  export FLEET_LEASE_NOW=$((T0 + 301))
  run on b fleet-dispatch
  assert_success
  assert_output --partial "on origin"
  assert_equal "$(holder "$BACKUP")" b
  run -1 on a fleet-dispatch
}

@test "a machine that is not a peer of the store never takes the lease" {
  rm "$SANDBOX/b/.sync/peer"
  run -2 on b fleet-dispatch
  assert_output --partial "not a peer clone"
  run git -C "$ORIGIN" rev-parse -q --verify lease/fleet
  assert_failure
}

@test "renew keeps the holder's lease live, starts its persistent singletons, and stops them on a machine that lost it" {
  mkdir -p "$SANDBOX/bin"
  cat > "$SANDBOX/bin/systemctl" <<EOF
#!/usr/bin/env bash
echo "\$FLEET_HOST \$*" >> "$SANDBOX/systemctl.log"
case "\$2" in
  is-enabled) exit 0 ;;
  is-active) [ -e "$SANDBOX/active.\$FLEET_HOST.\${@: -1}" ] ;;
esac
EOF
  chmod +x "$SANDBOX/bin/systemctl"
  export PATH="$SANDBOX/bin:$PATH"
  run on a renew
  assert_success
  assert_line "fleet-lease: started agent-web.service"
  assert_line "fleet-lease: started agentctl@sentinel.service"
  refute_output --partial local-watch
  # Half the TTL on, renew writes a new expiry, so b still cannot take it past the first one.
  export FLEET_LEASE_NOW=$((T0 + 200))
  touch "$SANDBOX/active.a.agent-web.service" "$SANDBOX/active.a.agentctl@sentinel.service"
  run on a renew
  assert_success
  assert_output ""
  export FLEET_LEASE_NOW=$((T0 + 320))
  run -1 on b fleet-dispatch
  # a goes quiet; once its renewed lease lapses b takes it, and a's next renew stops its units.
  export FLEET_LEASE_NOW=$((T0 + 600))
  on b renew >/dev/null
  assert_equal "$(holder "$ORIGIN")" b
  # A start leaves no stop reason; each stop leaves its own for the unit's stop hook (agent-web-exit, ar-9578).
  reasons="$HOME/.agent/state/units"
  assert [ ! -e "$reasons/agent-web.service.stop-reason" ]
  run on a renew
  assert_line "fleet-lease: stopped agent-web.service: a does not hold the fleet lease"
  assert_line "fleet-lease: stopped agentctl@sentinel.service: a does not hold the fleet lease"
  assert_equal "$(cat "$reasons/agent-web.service.stop-reason")" "fleet-lease: a does not hold the fleet lease"
  assert_equal "$(cat "$reasons/agentctl@sentinel.service.stop-reason")" "fleet-lease: a does not hold the fleet lease"
}

# systemctl_stub: logs each call, every unit enabled, active when $SANDBOX/active.<host>.<unit> exists, its cap
# (RuntimeMaxUSec) the line in $SANDBOX/cap.<unit>.
systemctl_stub() {
  mkdir -p "$SANDBOX/bin"
  cat > "$SANDBOX/bin/systemctl" <<EOS
#!/usr/bin/env bash
echo "\$FLEET_HOST \$*" >> "$SANDBOX/systemctl.log"
case "\$2" in
  is-enabled) exit 0 ;;
  # show prints the unit's RuntimeMaxUSec from \$SANDBOX/cap.<unit>, nothing without one.
  show) cat "$SANDBOX/cap.\${@: -1}" 2>/dev/null ;;
  # The file's line is the unit's state (empty: active); without -q it is printed, as systemctl does.
  is-active) f="$SANDBOX/active.\$FLEET_HOST.\${@: -1}" s=inactive
    [ ! -e "\$f" ] || s=\$(cat "\$f"); s=\${s:-active}
    [ "\$3" = -q ] || echo "\$s"
    [ "\$s" = active ] ;;
esac
EOS
  chmod +x "$SANDBOX/bin/systemctl"
  export PATH="$SANDBOX/bin:$PATH"
}

@test "held reads only the local record: 0 on the holder, 1 elsewhere, 2 with no live holder known" {
  run -2 on a held
  assert_output --partial "no machine is known to hold the fleet lease"
  on a fleet-dispatch 2>/dev/null
  on b fleet-dispatch 2>/dev/null || :
  # No remote at all: held never dials one.
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$R/gone.git" "$R/gone2.git" > "$STORE_SYNC_CONF"
  run on a held
  assert_success
  run -1 on b held
  assert_output --partial "a holds the fleet lease until"
  export FLEET_LEASE_NOW=$((T0 + 301))
  run -2 on b held
  assert_output --partial "the last one read lapsed"
  rm "$SANDBOX/b/.sync/peer"
  run -2 on b held
  assert_output --partial "not a peer clone"
}

@test "tenure answers as held and, on the holder, prints the epoch its tenure began (ar-4272)" {
  on a fleet-dispatch 2>/dev/null
  on b fleet-dispatch 2>/dev/null || :
  run on a tenure
  assert_success
  assert_output "$T0"
  run on a tenure --lane fleet-dispatch
  assert_output "$T0"
  run -1 on b tenure
  assert_output --partial "a holds the fleet lease until"
  # an every-node lane is held everywhere, with no tenure to print
  printf 'KIND=oneshot\nSCOPE=every-node\n' > "$AGENTCTL_CONF_DIR/each.conf"
  run on b tenure --lane each
  assert_success
  assert_output ''
  # an unread record is held's 0 with no epoch, never a guess
  rm "$SANDBOX/a/.sync/since-fleet"
  run on a tenure
  assert_success
  assert_output ''
}

@test "holder prints the live holder's name alone from the local record, on every machine, and 2 with none" {
  run -2 on a holder
  assert_output ''
  on a fleet-dispatch 2>/dev/null
  on b fleet-dispatch 2>/dev/null || :
  # No remote at all: holder never dials one.
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$R/gone.git" "$R/gone2.git" > "$STORE_SYNC_CONF"
  run on a holder
  assert_success
  assert_output a
  run on b holder
  assert_success
  assert_output a
  # Negative control: a lapsed record names no holder.
  export FLEET_LEASE_NOW=$((T0 + 301))
  run -2 on b holder
  assert_output ''
}

@test "a machine marked no-lease skips every singleton, never takes the lease, and its renew stops the holder's units" {
  : > "$SANDBOX/b/.sync/no-lease"
  run -1 on b fleet-dispatch
  assert_output --partial "never holds the fleet lease"
  run git -C "$ORIGIN" rev-parse -q --verify lease/fleet
  assert_failure
  # Its every-node lanes still run.
  run on b tmp-gc
  assert_success
  run -1 on b held
  systemctl_stub
  touch "$SANDBOX/active.b.agent-web.service"
  run on b renew
  assert_success
  assert_line "fleet-lease: stopped agent-web.service: b does not hold the fleet lease"
  run git -C "$ORIGIN" rev-parse -q --verify lease/fleet
  assert_failure
  run on b status --json
  assert_equal "$(jq -r .candidate <<<"$output")" false
}

@test "renew on a no-lease peer records the live holder, so holder there names it (ar-8503)" {
  on a fleet-dispatch 2>/dev/null
  : > "$SANDBOX/b/.sync/no-lease"
  run -2 on b holder
  systemctl_stub
  run on b renew
  assert_success
  run on b holder
  assert_success
  assert_output a
  # Still never a holder: its own record does not make it one.
  run -1 on b held
  assert_equal "$(holder "$ORIGIN")" a
  # Negative control: once that lease lapses, the record names no holder.
  export FLEET_LEASE_NOW=$((T0 + 301))
  run -2 on b holder
}

@test "renew on a machine that is not a peer stops the holder's units it still runs" {
  rm "$SANDBOX/b/.sync/peer"
  systemctl_stub
  touch "$SANDBOX/active.b.agentctl@sentinel.service"
  run on b renew
  assert_success
  assert_line "fleet-lease: stopped agentctl@sentinel.service: b does not hold the fleet lease"
  refute_output --partial started
}

@test "renew removes the singletons' textfiles on a machine another holds the lease from; the holder and one that cannot tell keep theirs" {
  # razer held the lease until 2026-11-19 and its fleet_bench.prom stayed a second, frozen
  # agent_bench_vital reading for two days after (ar-4358).
  systemctl_stub
  export FLEET_LEASE_TEXTFILES="fleet_bench.prom fleet_sessions.prom"
  local d="$PROM_TEXTFILE_DIR"
  mkdir -p "$d"
  echo 'agent_bench_vital 1' > "$d/fleet_bench.prom"
  echo 'fleet_local 1' > "$d/fleet_local.prom"
  run on a renew
  assert_success
  refute_output --partial removed
  [ -e "$d/fleet_bench.prom" ]
  run on b renew
  assert_success
  assert_line "fleet-lease: removed fleet_bench.prom: b does not hold the fleet lease"
  refute_output --partial fleet_sessions
  [ ! -e "$d/fleet_bench.prom" ]
  # An every-node file stays.
  [ -e "$d/fleet_local.prom" ]
  # No remote answers and a's lease has lapsed: b cannot tell, so it keeps the copy.
  echo 'agent_bench_vital 1' > "$d/fleet_bench.prom"
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$R/gone.git" "$R/gone2.git" > "$STORE_SYNC_CONF"
  export FLEET_LEASE_NOW=$((T0 + 600))
  run on b renew
  assert_success
  refute_output --partial removed
  [ -e "$d/fleet_bench.prom" ]
  # A machine that never holds it, marked no-lease or not a peer, removes its copy with no remote.
  : > "$SANDBOX/b/.sync/no-lease"
  run on b renew
  assert_success
  assert_line "fleet-lease: removed fleet_bench.prom: b does not hold the fleet lease"
  echo 'agent_bench_vital 1' > "$d/fleet_bench.prom"
  rm "$SANDBOX/b/.sync/no-lease" "$SANDBOX/b/.sync/peer"
  run on b renew
  assert_success
  assert_line "fleet-lease: removed fleet_bench.prom: b does not hold the fleet lease"
}

@test "renew removes Sentinel's own state on a machine another holds the fleet lease from; a pushed copy and the holder's stay" {
  # The workstation kept its own watch-companion state from a tenure it no longer held, and every
  # reader there showed its 2026-12-05 verdicts as current (ar-7981).
  systemctl_stub
  local s="$SANDBOX/state"
  mkdir -p "$s/a" "$s/b"
  echo ok > "$s/a/ci.state"
  echo ok > "$s/b/ci.state"
  SENTINEL_STATE="$s/a" run on a renew
  assert_success
  refute_output --partial Sentinel
  [ -e "$s/a/ci.state" ]
  SENTINEL_STATE="$s/b" run on b renew
  assert_success
  assert_line "fleet-lease: removed Sentinel's state: b does not hold the fleet lease"
  [ ! -e "$s/b" ]
  # The holder's pushed copy carries `.holder` and stays.
  mkdir -p "$s/b"
  echo ok > "$s/b/ci.state"
  echo "a $T0" > "$s/b/.holder"
  SENTINEL_STATE="$s/b" run on b renew
  assert_success
  refute_output --partial Sentinel
  [ -e "$s/b/ci.state" ]
}

@test "renew removes the pool failure ledger on a machine another holds the fleet lease from; the holder's and the local gate's stay" {
  # The workstation kept pool-failures.tsv 44 h stale from its last tenure (ar-7982).
  systemctl_stub
  local u="$SANDBOX/pool"
  mkdir -p "$u/a" "$u/b"
  for m in a b; do echo x > "$u/$m/pool-failures.tsv"; echo x > "$u/$m/pool-runs.seen"; echo x > "$u/$m/test-failures.tsv"; done
  UNITY_POOL_FAILURES="$u/a/pool-failures.tsv" run on a renew
  assert_success
  refute_output --partial pool-
  [ -e "$u/a/pool-failures.tsv" ] && [ -e "$u/a/pool-runs.seen" ]
  UNITY_POOL_FAILURES="$u/b/pool-failures.tsv" run on b renew
  assert_success
  assert_line "fleet-lease: removed pool-failures.tsv: b does not hold the fleet lease"
  assert_line "fleet-lease: removed pool-runs.seen: b does not hold the fleet lease"
  [ ! -e "$u/b/pool-failures.tsv" ] && [ ! -e "$u/b/pool-runs.seen" ]
  [ -e "$u/b/test-failures.tsv" ]
}

@test "every textfile a tool here publishes is a singleton's, which renew removes off the holder" {
  # A new writer left out of both would leave a frozen copy behind on each lease handover.
  local singletons f
  singletons=" $(sed -n 's/^\(TOOLS_\)\{0,1\}TEXTFILES="${FLEET_LEASE_\(TOOLS_\)\{0,1\}TEXTFILES:-\(.*\)}"$/\3/p' "$BIN" | tr '\n' ' ') "
  [ "$singletons" != "  " ] || fail "no TEXTFILES default in fleet-lease"
  for f in $(grep -ohE 'prom_textfile [a-z_]+\.prom' "$REPO_ROOT"/.local/bin/* | awk '{print $2}' | sort -u); do
    [[ "$singletons" == *" $f "* ]] || fail "$f is not in fleet-lease TEXTFILES or TOOLS_TEXTFILES"
  done
}

@test "status names the holder on each remote" {
  on a fleet-dispatch 2>/dev/null
  run on b status
  assert_success
  assert_line --index 0 "this machine (b) does not hold the fleet lease"
  assert_line --partial "origin: a holds it until"
  run on a status --json
  assert_success
  assert_equal "$(jq -r '[.held, .remotes[0].holder, .remotes[0].live] | @tsv' <<<"$output")" "$(printf 'true\ta\ttrue')"
}

@test "each singleton unit outside agentctl is gated on the lease under its own lane name" {
  local u f
  for u in fleet-state agent-ask-deliver agent-ask-due hub-needs-page; do
    grep -qx "ExecCondition=%h/.local/bin/fleet-lease $u" "$REPO_ROOT/.config/systemd/user/$u.service" ||
      fail "$u.service has no fleet-lease ExecCondition"
  done
  # schedules-sync gates its PR store half in ExecStart: off the holder it runs the ledger half, never skips (ar-7618)
  f="$REPO_ROOT/.config/systemd/user/schedules-sync.service"
  run grep -c '^ExecCondition=' "$f"
  assert_output 0
  grep -qF 'if %h/.local/bin/fleet-lease schedules-sync; then exec %h/.local/bin/schedules-sync; fi;' "$f" &&
    grep -q "^ExecStart=.*exec %h/.local/bin/schedules-sync sync --local'$" "$f" ||
    fail "schedules-sync.service runs no --local pass off the lease holder"
  # hub-cases after every machine's pass, each step its own ExecStartPost and so its own timeout; no
  # holder mark gates them, or a peer's flake.json freezes at its last tenure (ar-8391)
  run grep -cF "ExecStartPost=-%h/.local/bin/hub-cases " "$f"
  assert_output 2
  run bash -c "grep -v '^#' \"$f\" | grep -cE 'holder|RUNTIME_DIRECTORY|RuntimeDirectory'"
  assert_output 0
  run grep -rlE 'fleet-is-home|AGENT_STATE_LOCAL|AGENT_STATE_HOST' "$REPO_ROOT/.config/systemd/user"
  assert_output ''
}

@test "check passes on the holder and off it, and names each way the lease stops being live" {
  on a fleet-dispatch 2>/dev/null
  run on a check
  assert_success
  assert_output ""
  # Another machine holding a live lease is a state, not a fault: check passes from a non-holder.
  run on b check
  assert_success
  assert_output ""
  # The renewer stopped: the expiry is inside MARGIN_S, seen from the holder and from any other machine.
  FLEET_LEASE_NOW=$((T0 + 250)) run -1 on a check
  assert_output "origin lease expires in 50s, so the renewer on a has stopped (fleet-lease.timer)"
  FLEET_LEASE_NOW=$((T0 + 250)) run -1 on b check
  assert_output "origin lease expires in 50s, so the renewer on a has stopped (fleet-lease.timer)"
  # The holder's own record lapsed while the remote still names it.
  FLEET_LEASE_NOW=$((T0 + 301)) run -1 on a check
  assert_output --partial "origin names a as holder of the fleet lease, but its own record does not"
  assert_output --partial "origin lease lapsed at"
  FLEET_LEASE_NOW=$((T0 + 301)) run -1 on b check
  assert_output --partial "so the renewer on a has stopped"
  refute_output --partial "own record"
}

@test "check faults when no machine holds the lease" {
  run -1 on b check
  assert_output "origin names no holder of the fleet lease"
}

@test "check reads backup while origin is unreachable, as the renewer does" {
  conf "$R/gone.git"
  on a fleet-dispatch 2>/dev/null
  run on a check
  assert_success
  assert_output ""
  FLEET_LEASE_NOW=$((T0 + 250)) run -1 on a check
  assert_output --partial "backup lease expires in 50s"
}

@test "check says unreadable, never a fault, when no remote answers" {
  on a fleet-dispatch 2>/dev/null
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$R/gone.git" "$R/gone2.git" > "$STORE_SYNC_CONF"
  run -2 on a check
  assert_output "unreadable: no lease remote answered"
}

# A lane's LEASE= puts it on the tools lease, which only a machine that passes `fleet-node tools` takes.

@test "a tools lane runs only where the tools are, and the two leases have their own holders" {
  printf 'KIND=oneshot\nSCOPE=singleton\nLEASE=tools\n' > "$AGENTCTL_CONF_DIR/comms.conf"
  # a takes the fleet lease without the tools; its tools lane skips and names the lack, with no lease taken.
  on a fleet-dispatch 2>/dev/null
  run -1 on a comms
  assert_output --partial "comms needs the tools lease and a lacks what it holds (rbw is locked: rbw unlock)"
  run -128 git -C "$ORIGIN" show lease/tools:lease
  # b has the tools: it takes the tools lease while a keeps the fleet lease.
  touch "$SANDBOX/b/tools-ok"
  run on b comms
  assert_success
  assert_output --partial "b took the tools lease"
  assert_equal "$(holder "$ORIGIN")" a
  assert_equal "$(git -C "$ORIGIN" show lease/tools:lease | sed -n 's/^holder=//p')" b
  # a's tools lane now names b; b's fleet lanes name a.
  touch "$SANDBOX/a/tools-ok"
  run -1 on a comms
  assert_output --partial "comms is a singleton and b holds the tools lease"
  run -1 on b fleet-dispatch
  assert_output --partial "a holds the fleet lease"
}

@test "held, status and check take --lease, and read the lease they name" {
  printf 'KIND=oneshot\nSCOPE=singleton\nLEASE=tools\n' > "$AGENTCTL_CONF_DIR/comms.conf"
  touch "$SANDBOX/b/tools-ok"
  on a fleet-dispatch 2>/dev/null
  on b comms 2>/dev/null
  # a has the tools too, so its gate reads the tools lease: b holds it.
  touch "$SANDBOX/a/tools-ok"
  on a comms 2>/dev/null || :
  run on a held --lease fleet
  assert_success
  run -1 on a held --lease tools
  assert_output --partial "b holds the tools lease"
  run on b held --lease tools
  assert_success
  run on b status --lease tools
  assert_line "this machine (b) holds the tools lease"
  run on b status --json --lease tools
  assert_equal "$(jq -r '[.lease, .held, .remotes[0].holder] | @tsv' <<<"$output")" "$(printf 'tools\ttrue\tb')"
  run on b check --lease tools
  assert_success
  run on a check --lease tools
  assert_success
  FLEET_LEASE_NOW=$((T0 + 250)) run -1 on a check --lease tools
  assert_output "origin lease expires in 50s, so the renewer on b has stopped (fleet-lease.timer)"
  run -2 on a held --lease nonsense
  assert_output --partial "usage: --lease"
  # --lane reads the lease the lane's conf names: a holds fleet but not tools, so comms is not its
  run -1 on a held --lane comms
  assert_output --partial "b holds the tools lease"
  run on b held --lane comms
  assert_success
  run on a held --lane fleet-dispatch
  assert_success
  # a LEASE= that is no lease is fleet, as the gate reads it; an every-node lane is held everywhere
  printf 'KIND=oneshot\nSCOPE=singleton\nLEASE=tool\n' > "$AGENTCTL_CONF_DIR/typo.conf"
  run on a held --lane typo
  assert_success
  printf 'KIND=oneshot\nSCOPE=every-node\nLEASE=tools\n' > "$AGENTCTL_CONF_DIR/each.conf"
  run on a held --lane each
  assert_success
}

@test "renew takes the tools lease only where the tools are, keeps it when they lapse, and stops its lanes elsewhere" {
  systemctl_stub
  printf 'KIND=persistent\nSCOPE=singleton\nLEASE=tools\n' > "$AGENTCTL_CONF_DIR/toolsd.conf"
  touch "$SANDBOX/a/tools-ok"
  run on a renew
  assert_success
  assert_line "fleet-lease: started agentctl@toolsd.service"
  assert_line "fleet-lease: started agentctl@sentinel.service"
  # b has no tools: it takes neither the tools lease (it lacks them) nor the fleet lease (a holds it).
  run on b renew
  assert_output ""
  # b still learns who holds it, so liveness there reads "another holds it", not "nobody does".
  run -1 on b held --lease tools
  assert_output --partial "a holds the tools lease"
  # a's tools lapse (rbw locks) while its lease is live: it keeps renewing, so no lane is left without a holder.
  rm "$SANDBOX/a/tools-ok"
  touch "$SANDBOX/active.a.agentctl@toolsd.service"
  export FLEET_LEASE_NOW=$((T0 + 200))
  run on a renew
  refute_output --partial "stopped agentctl@toolsd.service"
  run on a held --lease tools
  assert_success
  # Past the lapse with the tools still gone, a does not take it again, and stops the lane.
  export FLEET_LEASE_NOW=$((T0 + 900))
  run on a renew
  assert_line "fleet-lease: stopped agentctl@toolsd.service: a does not hold the tools lease"
}

@test "a machine another holds the tools lease from removes the tools lanes' textfiles, and keeps the fleet's" {
  local d="$SANDBOX/prom"
  mkdir -p "$d"
  export PROM_TEXTFILE_DIR="$d"
  touch "$SANDBOX/a/tools-ok"
  on a renew >/dev/null
  echo 'x 1' > "$d/store_sales.prom"; echo 'x 1' > "$d/fleet_bench.prom"
  # b holds neither lease: it lacks the tools, and a holds the fleet lease, so both of its copies go.
  run on b renew
  assert_line "fleet-lease: removed store_sales.prom: b does not hold the tools lease"
  assert_line "fleet-lease: removed fleet_bench.prom: b does not hold the fleet lease"
}

# homes <host>...: the fleet lease's home order, first choice first.
homes() { printf '%s\n' '# first choice first' "$@" > "$FLEET_LEASE_HOMES_FILE"; }

@test "homes prints the lease homes in order, with no comment line" {
  homes b a
  run on a homes
  assert_success
  assert_output $'b\na'
}

# record <machine> <host> <ready> <at, seconds past T0>: <host>'s lease-ready record as <machine>'s store has it.
record() {
  mkdir -p "$SANDBOX/$1/lease-ready"
  jq -cn --arg h "$2" --argjson r "$3" --argjson at "$((T0 + $4))" '{host: $h, at: $at, candidate: true, ready: $r, needs: []}' \
    > "$SANDBOX/$1/lease-ready/$2"
}

# renew_until <machine> <from> <to>: that machine's renew every 4 minutes from <from> seconds past T0, and once
# at <to>, as its timer would run it, leaving FLEET_LEASE_NOW at <to> and the last run's output in $output.
renew_until() {
  local t
  for ((t = $2; t < $3; t += 240)); do
    export FLEET_LEASE_NOW=$((T0 + t))
    on "$1" renew >/dev/null
  done
  export FLEET_LEASE_NOW=$((T0 + $3))
  run on "$1" renew
}

@test "the fleet holder hands the lease to the first ready home ahead of it, and that home keeps it" {
  systemctl_stub
  touch "$SANDBOX/a/tools-ok" "$SANDBOX/b/tools-ok" "$SANDBOX/active.a.agentctl@sentinel.service"
  homes b a
  on a renew >/dev/null
  # No record from b yet: a keeps it.
  export FLEET_LEASE_NOW=$((T0 + 60))
  run on a renew
  refute_output --partial handed
  record a b true 90
  export FLEET_LEASE_NOW=$((T0 + 120))
  run on a renew
  assert_line "fleet-lease: handed the fleet lease to b: it is the first lease-ready machine in $FLEET_LEASE_HOMES_FILE"
  assert_line "fleet-lease: stopped agentctl@sentinel.service: a does not hold the fleet lease"
  assert_equal "$(holder "$ORIGIN")" b
  assert_equal "$(holder "$BACKUP")" b
  run -1 on a fleet-dispatch
  assert_output --partial "b holds the fleet lease"
  # The tools lease does not move with it.
  run on a held --lease tools
  assert_success
  # b takes it as its own and, first in the order, keeps it while a stays ready: no flapping.
  record b a true 100
  record b b true 100
  renew_until b 120 2000
  refute_output --partial handed
  run on b held
  assert_success
  run on a renew
  refute_output --partial handed
  assert_equal "$(holder "$ORIGIN")" b
}

@test "a home that is not ready, stale, or published before this tenure is passed over for the next ready one" {
  systemctl_stub
  homes b c a
  on a renew >/dev/null
  record a b false 10
  record a c true -10
  export FLEET_LEASE_NOW=$((T0 + 60))
  run on a renew
  refute_output --partial handed
  # c published inside this tenure, but its record goes stale (40 minutes) before a dispatch pass ends.
  record a c true 10
  touch "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  renew_until a 60 2500
  refute_output --partial handed
  rm "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  renew_until a 2500 2700
  refute_output --partial handed
  assert_equal "$(holder "$ORIGIN")" a
  # The negative control: a fresh, ready c inside this tenure takes it; b is still not ready.
  record a c true 2690
  export FLEET_LEASE_NOW=$((T0 + 2760))
  run on a renew
  assert_line --partial "handed the fleet lease to c"
  assert_equal "$(holder "$ORIGIN")" c
}

@test "the fallback takes a dead home's lapsed lease, keeps it past that home's last record, and hands it back on a new one" {
  systemctl_stub
  homes b a
  on b renew >/dev/null
  record a b true -100
  record a a true -100
  # b stops renewing; a takes the lapsed lease, and b's record, fresh but older than a's tenure, does not pull it back.
  renew_until a 301 1500
  refute_output --partial handed
  assert_equal "$(holder "$ORIGIN")" a
  assert_equal "$(cat "$SANDBOX/a/.sync/since-fleet")" $((T0 + 301))
  # b comes back and publishes: a hands it home, and b keeps it.
  record a b true 1500
  export FLEET_LEASE_NOW=$((T0 + 1560))
  run on a renew
  assert_line --partial "handed the fleet lease to b"
  run on b renew
  refute_output --partial handed
  run on b held
  assert_success
}

@test "with no home order, or a running pass, the fleet lease stays where it is" {
  systemctl_stub
  record a b true 10
  on a renew >/dev/null
  renew_until a 60 2000
  refute_output --partial handed
  # A dispatch pass running here, or one in its gate (activating), holds the handover until it ends.
  homes b a
  record a b true 2000
  touch "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  renew_until a 2000 2200
  refute_output --partial handed
  echo activating > "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  renew_until a 2240 2400
  refute_output --partial handed
  assert_equal "$(holder "$ORIGIN")" a
  run on a held
  assert_success
  rm "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  export FLEET_LEASE_NOW=$((T0 + 2460))
  run on a renew
  assert_line --partial "handed the fleet lease to b"
  assert_equal "$(holder "$ORIGIN")" b
}

@test "a holder whose passes run back to back drains: it starts no fleet lane until the running one ends, then hands over (ar-8726)" {
  systemctl_stub
  touch "$SANDBOX/a/tools-ok"
  printf 'KIND=oneshot\nSCOPE=singleton\nLEASE=tools\n' > "$AGENTCTL_CONF_DIR/comms.conf"
  homes b a
  on a renew >/dev/null
  record a b true 60
  # A dispatch pass is running at every renew: the next starts the second the last ends, so no tick sees a gap.
  touch "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  export FLEET_LEASE_NOW=$((T0 + 120))
  run on a renew
  assert_line "fleet-lease: b is the first lease-ready machine in $FLEET_LEASE_HOMES_FILE, so a starts no fleet lane until fleet-dispatch ends (at most 40 min) and then hands it over"
  refute_output --partial handed
  # The next pass's gate skips, so the running one is the last here. A tools lane, a persistent lane, a unit
  # outside agentctl and an every-node lane still start: busy() waits on none of them.
  run -1 on a fleet-dispatch
  assert_output --partial "a is handing the fleet lease to b once its running lane ends, so it skips fleet-dispatch"
  local l
  for l in comms sentinel fleet-state tmp-gc; do
    run on a "$l"
    assert_success
  done
  # Renews while it runs keep the lease and the drain, and say it once.
  renew_until a 180 1000
  refute_output --partial "first lease-ready"
  refute_output --partial handed
  assert_equal "$(holder "$ORIGIN")" a
  run on a status
  assert_line "handing it to b: no fleet lane starts here until the running one ends"
  run on a status --json
  assert_equal "$(jq -r '[.held, .draining] | @tsv' <<<"$output")" "$(printf 'true\tb')"
  # The pass ends: the next renew hands it over, and b keeps it.
  rm "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  export FLEET_LEASE_NOW=$((T0 + 1060))
  run on a renew
  assert_line --partial "handed the fleet lease to b"
  assert_equal "$(holder "$ORIGIN")" b
  assert [ ! -e "$SANDBOX/a/.sync/handover-fleet" ]
  run -1 on a fleet-dispatch
  assert_output --partial "b holds the fleet lease"
  on b renew >/dev/null
  run on b held
  assert_success
}

@test "a drain lapses after FLEET_LEASE_DRAIN_S, rests as long before the next, and ends when no other home is first (ar-8726)" {
  systemctl_stub
  export FLEET_LEASE_DRAIN_S=600
  homes b a
  on a renew >/dev/null
  record a b true 60
  touch "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  export FLEET_LEASE_NOW=$((T0 + 120))
  run on a renew
  assert_line --partial "so a starts no fleet lane until fleet-dispatch ends (at most 10 min)"
  run -1 on a fleet-dispatch
  # A lane that outlasts the drain: at 10 minutes lanes start again, and no new drain begins in the rest.
  renew_until a 180 720
  refute_output --partial "first lease-ready"
  run on a fleet-dispatch
  assert_success
  export FLEET_LEASE_NOW=$((T0 + 1260))
  run on a renew
  refute_output --partial "first lease-ready"
  run on a fleet-dispatch
  assert_success
  # The rest over, a new drain begins.
  export FLEET_LEASE_NOW=$((T0 + 1320))
  run on a renew
  assert_line --partial "so a starts no fleet lane until fleet-dispatch ends"
  run -1 on a fleet-dispatch
  # b stops being ready: the drain ends, lanes start again, and the lease stays.
  record a b false 1330
  export FLEET_LEASE_NOW=$((T0 + 1380))
  run on a renew
  refute_output --partial handed
  assert [ ! -e "$SANDBOX/a/.sync/handover-fleet" ]
  run on a fleet-dispatch
  assert_success
  assert_equal "$(holder "$ORIGIN")" a
}

@test "a drain waits out a fleet-dispatch-kick run past 40 minutes and hands over in the first pass (ar-9093)" {
  systemctl_stub
  printf 'KIND=oneshot\nSCOPE=singleton\n' > "$AGENTCTL_CONF_DIR/fleet-dispatch-kick.conf"
  echo 4h > "$SANDBOX/cap.agentctl@fleet-dispatch-kick.service"
  homes b a
  on a renew >/dev/null
  record a b true 60
  touch "$SANDBOX/active.a.agentctl@fleet-dispatch-kick.service"
  export FLEET_LEASE_NOW=$((T0 + 120))
  run on a renew
  assert_line "fleet-lease: b is the first lease-ready machine in $FLEET_LEASE_HOMES_FILE, so a starts no fleet lane until fleet-dispatch-kick ends (at most 250 min) and then hands it over"
  # The kick runs 56 minutes: at its end the drain still holds, so no dispatch pass started in between. b
  # republishes its record every 30 minutes (FLEET_READY_REFRESH_S), so it stays the ready home throughout.
  renew_until a 180 1800
  record a b true 1800
  renew_until a 1860 3480
  refute_output --partial "first lease-ready"
  refute_output --partial handed
  run -1 on a fleet-dispatch
  assert_output --partial "a is handing the fleet lease to b once its running lane ends, so it skips fleet-dispatch"
  run on a status --json
  assert_equal "$(jq -r '[.held, .draining] | @tsv' <<<"$output")" "$(printf 'true\tb')"
  # The kick ends: the next renew hands the lease over, no second drain needed.
  rm "$SANDBOX/active.a.agentctl@fleet-dispatch-kick.service"
  export FLEET_LEASE_NOW=$((T0 + 3540))
  run on a renew
  assert_line --partial "handed the fleet lease to b"
  assert_equal "$(holder "$ORIGIN")" b
}

@test "a drain lasts the longest cap among its running lanes, plus slack, when agentctl's default bounds it (ar-9093)" {
  systemctl_stub
  printf 'KIND=oneshot\nSCOPE=singleton\n' > "$AGENTCTL_CONF_DIR/fleet-dispatch-kick.conf"
  echo 30min > "$SANDBOX/cap.agentctl@fleet-dispatch.service"
  echo '1h 30min' > "$SANDBOX/cap.agentctl@fleet-dispatch-kick.service"
  homes b a
  on a renew >/dev/null
  record a b true 60
  touch "$SANDBOX/active.a.agentctl@fleet-dispatch.service" "$SANDBOX/active.a.agentctl@fleet-dispatch-kick.service"
  export FLEET_LEASE_NOW=$((T0 + 120))
  run on a renew
  # Both lanes are named, in the order the conf dir lists them, and kick's hour and a half sets the length.
  assert_line --regexp "until (fleet-dispatch, fleet-dispatch-kick|fleet-dispatch-kick, fleet-dispatch) ends \\(at most 100 min\\)"
}

@test "a lane capped past agentctl's default, or with no cap read, drains for FLEET_LEASE_DRAIN_S (ar-9093)" {
  systemctl_stub
  printf 'KIND=oneshot\nSCOPE=singleton\n' > "$AGENTCTL_CONF_DIR/game-build.conf"
  printf 'KIND=oneshot\nSCOPE=singleton\n' > "$AGENTCTL_CONF_DIR/fleet-dispatch-kick.conf"
  echo 8h > "$SANDBOX/cap.agentctl@game-build.service"
  echo infinity > "$SANDBOX/cap.agentctl@fleet-dispatch-kick.service"
  homes b a
  on a renew >/dev/null
  record a b true 60
  touch "$SANDBOX/active.a.agentctl@game-build.service" "$SANDBOX/active.a.agentctl@fleet-dispatch-kick.service"
  export FLEET_LEASE_NOW=$((T0 + 120))
  run on a renew
  assert_line --partial "(at most 40 min)"
  # It holds for 40 minutes and lapses then, so an 8-hour lane does not hold the rest.
  renew_until a 180 1800
  record a b true 1800
  renew_until a 1860 2460
  run -1 on a fleet-dispatch
  export FLEET_LEASE_NOW=$((T0 + 2580))
  run on a renew
  refute_output --partial "first lease-ready"
  run on a fleet-dispatch
  assert_success
}

@test "a drain ends with the running lane even when the handover then fails, so lanes start again (ar-8726)" {
  systemctl_stub
  homes b a
  on a renew >/dev/null
  record a b true 60
  touch "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  export FLEET_LEASE_NOW=$((T0 + 120))
  run on a renew
  assert_line --partial "so a starts no fleet lane until fleet-dispatch ends"
  run -1 on a fleet-dispatch
  # The pass ends while no remote answers: the handover fails, a keeps the lease, and its lanes start again.
  rm "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$R/gone.git" "$R/gone2.git" > "$STORE_SYNC_CONF"
  export FLEET_LEASE_NOW=$((T0 + 180))
  run on a renew
  refute_output --partial handed
  assert [ ! -e "$SANDBOX/a/.sync/handover-fleet" ]
  run on a fleet-dispatch
  assert_success
  run on a status --json
  assert_equal "$(jq -r '[.held, .draining // "none"] | @tsv' <<<"$output")" "$(printf 'true\tnone')"
}

@test "a drain belongs to its tenure: a holder that loses the lease skips nothing for it, and a new tenure starts with none (ar-8726)" {
  systemctl_stub
  homes b a
  on a renew >/dev/null
  record a b true 60
  touch "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  export FLEET_LEASE_NOW=$((T0 + 120))
  on a renew >/dev/null
  assert [ -e "$SANDBOX/a/.sync/handover-fleet" ]
  # a stops renewing and b takes the lapsed lease: a's drain file says nothing there.
  export FLEET_LEASE_NOW=$((T0 + 500))
  on b fleet-dispatch 2>/dev/null
  run -1 on a fleet-dispatch
  refute_output --partial "handing"
  run on a status
  refute_output --partial "handing it to"
  # b lapses in turn and a takes the lease back: a new tenure, with no drain left from the last.
  rm "$SANDBOX/active.a.agentctl@fleet-dispatch.service"
  export FLEET_LEASE_NOW=$((T0 + 900))
  run on a fleet-dispatch
  assert_success
  assert [ ! -e "$SANDBOX/a/.sync/handover-fleet" ]
}

@test "a drain dated ahead of the clock counts as none (ar-8726)" {
  systemctl_stub
  homes b a
  on a renew >/dev/null
  printf 'b %s\n' $((T0 + 7200)) > "$SANDBOX/a/.sync/handover-fleet"
  run on a fleet-dispatch
  assert_success
}

sigpipe_ignored() { trap '' PIPE; "$@"; }

@test "busy reads every oneshot lane before it answers, so a running first lane leaves no Broken pipe (ar-8536)" {
  systemctl_stub
  printf 'KIND=oneshot\nSCOPE=singleton\n' > "$AGENTCTL_CONF_DIR/aaa-first.conf"
  # Several lanes after the running one keep lanes() writing when busy would have returned.
  for n in 1 2 3 4 5; do printf 'KIND=oneshot\nSCOPE=singleton\n' > "$AGENTCTL_CONF_DIR/zzz-last$n.conf"; done
  record a b true 10
  on a renew >/dev/null
  homes b a
  record a b true 2000
  touch "$SANDBOX/active.a.agentctl@aaa-first.service"
  export FLEET_LEASE_NOW=$((T0 + 2460))
  # A systemd unit ignores SIGPIPE (IgnoreSIGPIPE=yes), so a write to a closed pipe is reported, not fatal.
  run --separate-stderr sigpipe_ignored on a renew
  refute_output --partial handed
  refute_regex "$stderr" 'Broken pipe'
  assert_equal "$(holder "$ORIGIN")" a
}

@test "a holder that retakes its own lapsed lease keeps its tenure; a lease taken from another, or handed over, starts one" {
  systemctl_stub
  homes a
  on a renew >/dev/null
  assert_equal "$(cat "$SANDBOX/a/.sync/since-fleet")" "$T0"
  # The renewer stalled past the TTL and no one took it: the same tenure goes on.
  export FLEET_LEASE_NOW=$((T0 + 400))
  on a renew >/dev/null
  assert_equal "$(holder "$ORIGIN")" a
  assert_equal "$(cat "$SANDBOX/a/.sync/since-fleet")" "$T0"
  # The negative control: b takes the lease a let lapse, so its tenure starts at the take.
  export FLEET_LEASE_NOW=$((T0 + 800))
  on b renew >/dev/null
  assert_equal "$(holder "$ORIGIN")" b
  assert_equal "$(cat "$SANDBOX/b/.sync/since-fleet")" $((T0 + 800))
}
