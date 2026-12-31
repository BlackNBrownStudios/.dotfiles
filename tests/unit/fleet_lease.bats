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
  # fleet-node, as a stub: `tools` exits 0 on a machine with a tools-ok file in its store, else one lack.
  cat > "$SANDBOX/node-stub" <<EOS
#!/bin/sh
[ -e "\$AGENT_STORE_DIR/tools-ok" ] || { echo "rbw is locked: rbw unlock"; exit 1; }
EOS
  chmod +x "$SANDBOX/node-stub"
  export FLEET_LEASE_NODE="$SANDBOX/node-stub" FLEET_LEASE_HOMES_FILE="$SANDBOX/lease-homes"
  # agent-notify, as a stub: each call a line "<machine> <args>", so no test pages the human.
  printf '#!/bin/sh\necho "$FLEET_HOST $*" >> "%s/notify.log"\n' "$SANDBOX" > "$SANDBOX/notify-stub"
  chmod +x "$SANDBOX/notify-stub"
  export FLEET_LEASE_NOTIFY="$SANDBOX/notify-stub"
  peer a; peer b
}

# conf <origin url>: the machine-wide store.env.
conf() { printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$1" "$BACKUP" > "$STORE_SYNC_CONF"; }

# peer <name>: a joined store at $SANDBOX/<name>.
peer() { mkdir -p "$SANDBOX/$1/.sync"; echo joined > "$SANDBOX/$1/.sync/peer"; }

# on <name> <args...>: fleet-lease as that machine, with its own store and Sentinel state.
on() { local m="$1"; shift; AGENT_STORE_DIR="$SANDBOX/$m" FLEET_HOST="$m" SENTINEL_STATE="${SENTINEL_STATE:-$SANDBOX/$m/watch-companion}" "$BIN" "$@"; }

# human <name> <args...>: `on`, as a hand run with no agent session's variable (SETTINGS_AGENT_ENV); agent
# <VAR=value> <name> <args...>: as an agent session that sets VAR. The suite itself may run inside one.
human() { (unset CLAUDE_CODE_SESSION_ID CLAUDECODE CODEX_THREAD_ID GEMINI_CLI OPENCODE AGENT_QUEUE_ITEM; on "$@"); }
# ready <store> <host> [<candidate>] [<ready>]: the fleet-node record pin reads in <store>'s lease-ready/.
ready() { mkdir -p "$SANDBOX/$1/lease-ready"; jq -nc --arg h "$2" --argjson c "${3:-true}" --argjson r "${4:-true}" '{host: $h, candidate: $c, ready: $r, needs: (if $r then [] else ["sign in account main"] end)}' > "$SANDBOX/$1/lease-ready/$2"; }
agent() { (unset CLAUDE_CODE_SESSION_ID CLAUDECODE CODEX_THREAD_ID GEMINI_CLI OPENCODE AGENT_QUEUE_ITEM; export "${1?}"; shift; on "$@"); }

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
    # A store with no lease yet, the one a pinned lease is taken from.
    git -C "$ORIGIN" update-ref -d refs/heads/lease/fleet 2>/dev/null || :
    git -C "$BACKUP" update-ref -d refs/heads/lease/fleet 2>/dev/null || :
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

@test "a non-holder never takes a lapsed fleet lease: it stays pinned and the holder renews it on its return" {
  on a fleet-dispatch 2>/dev/null
  export FLEET_LEASE_NOW=$((T0 + 3600))
  run -1 on b fleet-dispatch
  assert_output --partial "the fleet lease is pinned to a, whose lease lapsed at"
  run on b renew
  assert_line --partial "fleet-lease: the fleet lease is pinned to a"
  assert_equal "$(holder "$ORIGIN")" a
  run -2 on b held
  run on b status
  assert_line --partial "origin: pinned to a, whose lease lapsed at"
  # a comes back: it renews its own lapsed lease.
  run on a fleet-dispatch
  assert_success
  assert_equal "$(holder "$ORIGIN")" a
  # The negative control: an unpinned lease that lapses goes to the next machine that asks.
  export FLEET_LEASE_NOW=$((T0 + 7200)) FLEET_LEASE_PINNED=''
  run on b fleet-dispatch
  assert_success
  assert_output --partial "b took the fleet lease"
  assert_equal "$(holder "$ORIGIN")" b
}

@test "renew removes a lease cache whose shallow list outgrew the limit, and the next fetch makes it again" {
  local list="$SANDBOX/b/.sync/lease.git/shallow"
  # a writes a new tip each round and b fetches it, so b's list gains a line a round.
  rounds() {
    local round
    for round in $(seq "$1" "$2"); do
      FLEET_LEASE_NOW=$((T0 + round * 200)) on a renew >/dev/null 2>&1
      FLEET_LEASE_NOW=$((T0 + round * 200)) on b renew >/dev/null 2>&1
    done
  }
  export FLEET_LEASE_SHALLOW_MAX=100
  rounds 1 6
  # The negative control: under the limit the list is kept, and it grew with the writes.
  [ "$(wc -l < "$list")" -ge 4 ] || fail "the shallow list did not grow: $(cat "$list")"
  export FLEET_LEASE_SHALLOW_MAX=2
  rounds 7 12
  [ ! -e "$list" ] || [ "$(wc -l < "$list")" -le 3 ] || fail "the shallow list was not reset: $(wc -l < "$list") lines"
  [ ! -e "$SANDBOX/b/.sync/lease.git.old" ] || fail "the removed cache was left behind"
  FLEET_LEASE_NOW=$((T0 + 2400)) run -0 on b holder
  assert_output a
}

# notified <machine> -> the agent-notify calls that machine made, one a line, without its name.
notified() { sed -n "s/^$1 //p" "$SANDBOX/notify.log" 2>/dev/null; }

@test "every machine but the holder pages urgent once the pinned lease is a minute past expiry, and clears it when it is renewed" {
  on a fleet-dispatch 2>/dev/null
  peer c; : > "$SANDBOX/c/.sync/no-lease"
  # Lapsed under a minute: the holder may still be mid-renew, so nothing pages.
  export FLEET_LEASE_NOW=$((T0 + 359))
  run on b renew
  assert_success
  refute_output --partial paged
  [ ! -e "$SANDBOX/notify.log" ] || fail "paged before the grace: $(cat "$SANDBOX/notify.log")"
  export FLEET_LEASE_NOW=$((T0 + 360))
  run on b renew
  assert_line --partial "fleet-lease: paged urgent: a stopped renewing the pinned fleet lease"
  run notified b
  assert_output --regexp '^-p urgent -k safety -d fleet-lease-lapsed:fleet -t Fleet lease holder down: a a holds the pinned fleet lease and stopped renewing it'
  # Each renew while it lasts calls again (agent-notify's key makes it one page); the log line is once.
  run on b renew
  refute_output --partial paged
  assert_equal "$(notified b | wc -l)" 2
  # A no-lease peer reads the lease too, and pages the same fact.
  run on c renew
  assert_line --partial "fleet-lease: paged urgent: a stopped"
  # The holder itself never pages its own lease: its renew takes it back up.
  run on a renew
  assert_success
  assert_equal "$(notified a)" ""
  assert_equal "$(holder "$ORIGIN")" a
  # The next renew elsewhere reads it live and clears the page, once.
  run on b renew
  assert_line "fleet-lease: cleared the holder-down page: a holds the fleet lease again"
  assert_equal "$(notified b | tail -n 1)" "clear -d fleet-lease-lapsed:fleet"
  run on b renew
  refute_output --partial cleared
  assert_equal "$(notified b | wc -l)" 3
  run on c renew
  assert_line --partial "fleet-lease: cleared the holder-down page"
}

@test "no holder-down page when no remote answers, when only backup answers, or for a lease that is not pinned" {
  on a fleet-dispatch 2>/dev/null
  export FLEET_LEASE_NOW=$((T0 + 3600))
  # This machine cut off from both remotes cannot tell the holder is down, so it says nothing.
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$R/gone.git" "$R/gone2.git" > "$STORE_SYNC_CONF"
  run on b renew
  assert_success
  [ ! -e "$SANDBOX/notify.log" ] || fail "paged with no remote: $(cat "$SANDBOX/notify.log")"
  # Backup alone is written best effort, so an old expiry there is no proof the holder is down.
  conf "$R/gone.git"
  run on b renew
  assert_success
  assert_line --partial "the fleet lease is pinned to a"
  [ ! -e "$SANDBOX/notify.log" ] || fail "paged off backup alone: $(cat "$SANDBOX/notify.log")"
  # An unpinned lease that lapses is taken, not paged.
  conf "$ORIGIN"
  FLEET_LEASE_PINNED='' run on b renew
  assert_success
  assert_equal "$(holder "$ORIGIN")" b
  [ ! -e "$SANDBOX/notify.log" ] || fail "paged an unpinned lease: $(cat "$SANDBOX/notify.log")"
  # The negative control: the same lapse, pinned, pages.
  export FLEET_LEASE_NOW=$((T0 + 7200))
  run on a renew
  assert_line --partial "fleet-lease: paged urgent: b stopped"
  # With no agent-notify the renew still says so in the journal, and does not fail.
  FLEET_LEASE_NOTIFY="$SANDBOX/no-notify" run on a renew
  assert_success
  assert_line --partial "b stopped renewing the pinned fleet lease, and no agent-notify at $SANDBOX/no-notify pages it"
}

@test "pin moves the holder on both remotes, and the old holder's next renew stops its singletons" {
  systemctl_stub
  touch "$SANDBOX/active.a.agentctl@sentinel.service"
  on a renew >/dev/null
  assert_equal "$(holder "$ORIGIN")" a
  # The negative control: with no pin, a's renew far from expiry keeps the lease and its units.
  export FLEET_LEASE_NOW=$((T0 + 20))
  run on a renew
  refute_output --partial "stops its singletons"
  # fleet_host_run's roster has neither sandbox machine, so the pin's own renews fail and say so.
  ready b b
  run human b pin b
  assert_success
  assert_line "fleet-lease: pinned the fleet lease to b (was a)"
  assert_line --partial "renew on a failed (exit 255: it is down, refused ssh"
  assert_equal "$(holder "$ORIGIN")" b
  assert_equal "$(holder "$BACKUP")" b
  grep -q "pinned by b" <<<"$(git -C "$ORIGIN" log -1 --format=%s lease/fleet)" || fail "the pin commit does not say who pinned"
  # a's own record still says a, its lease far from expiry: its renew reads origin and stops.
  export FLEET_LEASE_NOW=$((T0 + 30))
  run on a renew
  assert_line "fleet-lease: origin names b as the holder of the fleet lease, so a stops its singletons"
  assert_line "fleet-lease: stopped agentctl@sentinel.service: a does not hold the fleet lease"
  run -1 on a fleet-dispatch
  assert_output --partial "b holds the fleet lease"
  run on b renew
  run on b held
  assert_success
}

@test "log names each move of the lease and who pinned it, which this machine's shallow refs miss" {
  on a renew >/dev/null
  ready b b
  export FLEET_LEASE_NOW=$((T0 + 10))
  human b pin b >/dev/null 2>&1
  export FLEET_LEASE_NOW=$((T0 + 200))
  on b renew >/dev/null
  export FLEET_LEASE_NOW=$((T0 + 210))
  on a renew >/dev/null
  # a fetched only b's renew, shallow: its lease.git never saw the pin.
  run -0 git -C "$SANDBOX/a/.sync/lease.git" log --format=%s refs/lease/origin/fleet
  refute_output --partial "pinned by"
  run on a log
  assert_success
  assert_line --index 0 --regexp '^[0-9-]+ [0-9:]+ a holds fleet until [0-9:]+ \(written on a\)$'
  assert_line --index 1 --regexp '^[0-9-]+ [0-9:]+ b holds fleet until [0-9:]+, pinned by b \(written on b\)$'
  # b's own renew is no move.
  assert_equal "${#lines[@]}" 2
  # With origin gone, backup's branch says the same.
  conf "$R/gone.git"
  run on a log
  assert_success
  assert_line --index 1 --partial "pinned by b"
  run -2 on a log extra
  assert_output --partial "usage: fleet-lease log"
  run -2 on a log --lease tools
  assert_output --partial "could not fetch the tools lease branch"
}

@test "log on a lease with no write in the window prints its last write, not a fetch failure" {
  export GIT_COMMITTER_DATE="2020-01-01T00:00:00Z"
  on a renew >/dev/null
  unset GIT_COMMITTER_DATE
  run on a log
  assert_success
  assert_line --index 0 --regexp '^(2019-12-31|2020-01-01) [0-9:]+ a holds fleet until [0-9:]+ \(written on a\)$'
  assert_equal "${#lines[@]}" 1
}

@test "an agent session is refused pin, and the lease stays where it is" {
  on a fleet-dispatch 2>/dev/null
  run -1 agent CLAUDECODE=1 b pin b
  assert_output --partial "an agent session (CLAUDECODE=1) never moves the fleet lease"
  assert_equal "$(holder "$ORIGIN")" a
  # The key the refusal names is a human-only key, so agent-ask post files the pin ask (ar-10100).
  assert_output --partial "capability: fleet-lease-pin"
  . "$REPO_ROOT/.local/lib/capabilities.sh"
  grep -qx fleet-lease-pin <<<"$(capability_keys "$REPO_ROOT/.local/src/docs/capabilities.md")"
  run -1 agent AGENT_QUEUE_ITEM=x b pin b
  assert_equal "$(holder "$ORIGIN")" a
  run -2 human b pin
  assert_output --partial "usage: fleet-lease pin <host>"
  run -2 human b pin 'b;rm'
  # A verb that cannot answer (no agent-core on PATH) is no proof of a hand run: pin refuses and moves nothing.
  mkdir -p "$SANDBOX/noagent"; printf '#!/bin/sh\nexit 127\n' >"$SANDBOX/noagent/agent-core"; chmod +x "$SANDBOX/noagent/agent-core"
  PATH="$SANDBOX/noagent:$PATH" run -2 human b pin b
  assert_output --partial "cannot tell whether this is an agent session"
  assert_equal "$(holder "$ORIGIN")" a
}

@test "pin refuses a host with no lease-ready record or one that never holds the lease, and warns on one not ready" {
  on a fleet-dispatch 2>/dev/null
  run -2 human b pin bb
  assert_output --partial "bb has no lease-ready record"
  ready b b false
  run -2 human b pin b
  assert_output --partial "b never holds the lease"
  assert_equal "$(holder "$ORIGIN")" a
  # The negative control: a record that may hold it but is not ready pins, with the first need said.
  ready b b true false
  run human b pin b
  assert_success
  assert_output --partial "b is not lease-ready (sign in account main); pinning anyway"
  assert_equal "$(holder "$ORIGIN")" b
}

@test "pin saves this machine's record before it writes backup, so a hung write leaves none stale (ar-11143)" {
  systemctl_stub
  on a fleet-dispatch 2>/dev/null
  ready b b
  printf '#!/bin/sh\ncp "%s" "%s"\n' "$SANDBOX/b/.sync/lease-fleet" "$SANDBOX/at-backup" > "$BACKUP/hooks/pre-receive"
  chmod +x "$BACKUP/hooks/pre-receive"
  human b pin b >/dev/null 2>&1
  assert_equal "$(cat "$SANDBOX/at-backup")" "b $((T0 + 300)) origin"
}

@test "a pin to the machine it runs on starts its tenure, and a re-pin to the holder keeps it" {
  on a fleet-dispatch 2>/dev/null
  ready b b
  export FLEET_LEASE_NOW=$((T0 + 100))
  human b pin b >/dev/null 2>&1
  assert_equal "$(cat "$SANDBOX/b/.sync/since-fleet")" "$((T0 + 100))"
  export FLEET_LEASE_NOW=$((T0 + 200))
  human b pin b >/dev/null 2>&1
  assert_equal "$(cat "$SANDBOX/b/.sync/since-fleet")" "$((T0 + 100))"
}

@test "the holder passes the gate with no remote at all until its lease nears expiry" {
  on a fleet-dispatch 2>/dev/null
  conf "$SANDBOX/remotes/gone.git"
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$R/gone.git" "$R/gone2.git" > "$STORE_SYNC_CONF"
  run on a fleet-dispatch
  assert_success
  run -2 on b fleet-dispatch
  assert_output --partial "no remote of the store answered with a current lease, so b cannot tell"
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

# 2026-12-21: backup missed origin's 20:03 write, so a read of it named a lease lapsed at 20:00 while origin's ran to 20:08 (ar-11143).
@test "a backup read older than this machine's record never replaces it, so a live holder stays known" {
  systemctl_stub
  on a fleet-dispatch 2>/dev/null
  printf '#!/bin/sh\nexit 1\n' > "$BACKUP/hooks/pre-receive"; chmod +x "$BACKUP/hooks/pre-receive"
  export FLEET_LEASE_NOW=$((T0 + 200))
  # renew, not a gate: a gate passes on the record until MARGIN_S is left and would write nothing.
  on a renew >/dev/null 2>&1
  assert_equal "$(git -C "$BACKUP" show lease/fleet:lease | sed -n 's/^expires=//p')" "$((T0 + 300))"
  run -1 on b fleet-dispatch
  # A no-lease machine that reads only backup, still live, keeps the newer record too.
  : > "$SANDBOX/b/.sync/no-lease"
  conf "$R/gone.git"
  export FLEET_LEASE_NOW=$((T0 + 250))
  on b renew >/dev/null 2>&1
  assert_equal "$(cat "$SANDBOX/b/.sync/lease-fleet")" "a $((T0 + 500)) origin"
  rm "$SANDBOX/b/.sync/no-lease"
  # origin stops answering b past backup's expiry, inside origin's.
  export FLEET_LEASE_NOW=$((T0 + 301))
  run -1 on b fleet-dispatch
  assert_output --partial "a holds the fleet lease until"
  run -1 on b held
  assert_output --partial "a holds the fleet lease until"
  # Past origin's expiry too, the pinned holder is still the one b names.
  export FLEET_LEASE_NOW=$((T0 + 501))
  run -1 on b fleet-dispatch
  assert_output --partial "pinned to a"
  # The holder, near its expiry and cut off the same way, meets a backup that names b as of long ago.
  local blob tree
  blob=$(printf 'holder=b\nexpires=%s\n' $((T0 + 100)) | git -C "$BACKUP" hash-object -w --stdin)
  tree=$(printf '100644 blob %s\tlease\n' "$blob" | git -C "$BACKUP" mktree)
  git -C "$BACKUP" update-ref refs/heads/lease/fleet "$(git -C "$BACKUP" -c user.name=t -c user.email=t@t commit-tree "$tree" -m stale)"
  export FLEET_LEASE_NOW=$((T0 + 450))
  run -2 on a fleet-dispatch
  run on a held
  assert_success
}

# 2026-12-22 05:28, razer-laptop: the pinned lease lapsed on its holder and three renew runs ended with no message and no write (ar-11311).
@test "a renewal no remote takes, or a busy lock, fails the holder's renew with the reason; a non-holder cut off only says so" {
  systemctl_stub
  on a renew >/dev/null
  on b renew >/dev/null
  export FLEET_LEASE_NOW=$((T0 + 200))
  # Both remotes answer and refuse the write.
  printf '#!/bin/sh\nexit 1\n' > "$ORIGIN/hooks/pre-receive"; chmod +x "$ORIGIN/hooks/pre-receive"
  cp "$ORIGIN/hooks/pre-receive" "$BACKUP/hooks/pre-receive"
  run -1 on a renew
  assert_line "fleet-lease: a could not renew or take the fleet lease: origin answered but refused both writes of the lease branch"
  # Still inside its last write, the holder keeps its singletons.
  refute_output --partial "stopped agentctl@sentinel.service"
  rm "$ORIGIN/hooks/pre-receive" "$BACKUP/hooks/pre-receive"
  # No remote answers.
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$R/gone.git" "$R/gone2.git" > "$STORE_SYNC_CONF"
  run -1 on a renew
  assert_line "fleet-lease: a could not renew or take the fleet lease: origin did not answer, nor did backup"
  # A machine whose record names another holder cannot tell either: it says so, and its unit does not fail.
  run on b renew
  assert_success
  assert_line "fleet-lease: b could not renew or take the fleet lease: origin did not answer, nor did backup"
  # A lapsed unpinned lease its record names is no longer its own: it says so, and does not fail.
  export FLEET_LEASE_NOW=$((T0 + 900))
  FLEET_LEASE_PINNED='' run on a renew
  assert_success
  assert_line "fleet-lease: a could not renew or take the fleet lease: origin did not answer, nor did backup"
  # Pinned, the same lapsed record is still the holder's, so it fails.
  run -1 on a renew
  # The negative control: origin answers again and the holder's renew passes, silent.
  conf "$ORIGIN"
  run on a renew
  assert_success
  refute_output --partial "could not renew"
  # A lock another run holds: the renew says so and fails, where it used to exit 0 with nothing.
  exec 9>"$SANDBOX/a/.sync/lease.lock"
  flock 9
  FLEET_LEASE_LOCK_WAIT_S=0 run -1 on a renew
  exec 9>&-
  assert_output --partial "fleet-lease: the lease lock is busy past 0s"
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
  # a goes quiet and the human pins the lease to b: b renews it, and a's next renew stops its units.
  export FLEET_LEASE_NOW=$((T0 + 600))
  ready b b
  human b pin b >/dev/null 2>&1
  on b renew >/dev/null
  assert_equal "$(holder "$ORIGIN")" b
  # A start leaves no stop reason; each stop leaves its own for the unit's stop hook (agent-web-exit, ar-9578).
  reasons="$XDG_RUNTIME_DIR/unit-stop-reason"
  assert [ ! -e "$reasons/agent-web.service" ]
  run on a renew
  assert_line "fleet-lease: stopped agent-web.service: a does not hold the fleet lease"
  assert_line "fleet-lease: stopped agentctl@sentinel.service: a does not hold the fleet lease"
  assert_equal "$(cat "$reasons/agent-web.service")" "fleet-lease: a does not hold the fleet lease"
  assert_equal "$(cat "$reasons/agentctl@sentinel.service")" "fleet-lease: a does not hold the fleet lease"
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

@test "a lapsed lease last read on another machine is off the holder to tenure, and unknown to held (ar-11049)" {
  on a fleet-dispatch 2>/dev/null
  on b fleet-dispatch 2>/dev/null || :
  export FLEET_LEASE_NOW=$((T0 + 301))
  # b's own verdicts predate a's tenure, lapsed or not: fleet-bench must not count them.
  run -1 on b tenure --lane fleet-dispatch
  assert_output --partial "b last read the fleet lease on a, so it is off the holder"
  run -2 on b held
  # Negative controls: a's own lapsed record, and a machine that never read one, stay unknown.
  run -2 on a tenure --lane fleet-dispatch
  peer c
  run -2 on c tenure --lane fleet-dispatch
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
  for u in fleet-state agent-ask-deliver agent-ask-due hub-needs-page fleet-shepherd-close; do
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

# homes <host>...: the hosts the human pins the fleet lease to, the usual pin first.
homes() { printf '%s\n' '# first choice first' "$@" > "$FLEET_LEASE_HOMES_FILE"; }

@test "homes prints the lease homes in order, with no comment line" {
  homes b a
  run on a homes
  assert_success
  assert_output $'b\na'
}

@test "a holder that retakes its own lapsed lease keeps its tenure; a lease pinned to another starts one there" {
  systemctl_stub
  on a renew >/dev/null
  assert_equal "$(cat "$SANDBOX/a/.sync/since-fleet")" "$T0"
  # The renewer stalled past the TTL and no one took it: the same tenure goes on.
  export FLEET_LEASE_NOW=$((T0 + 400))
  on a renew >/dev/null
  assert_equal "$(holder "$ORIGIN")" a
  assert_equal "$(cat "$SANDBOX/a/.sync/since-fleet")" "$T0"
  # The negative control: the human pins it to b, so b's tenure starts at its first renew after the pin.
  export FLEET_LEASE_NOW=$((T0 + 800))
  ready a b
  human a pin b >/dev/null 2>&1
  on b renew >/dev/null
  assert_equal "$(holder "$ORIGIN")" b
  assert_equal "$(cat "$SANDBOX/b/.sync/since-fleet")" $((T0 + 800))
}

@test "singletons lists units, each oneshot singleton lane and each unit gated on a singleton lane of the lease, once each" {
  export FLEET_LEASE_UNIT_DIR="$SANDBOX/units"
  mkdir -p "$FLEET_LEASE_UNIT_DIR"
  printf 'KIND=oneshot\nSCOPE=singleton\nLEASE=tools\n' > "$AGENTCTL_CONF_DIR/fleet-shepherd.conf"
  printf 'ExecCondition=%%h/.local/bin/fleet-lease fleet-dispatch\n' > "$FLEET_LEASE_UNIT_DIR/fleet-dispatch-kick.service"
  printf 'ExecStart=/bin/sh -c "fleet-lease sentinel && exec x"\n' > "$FLEET_LEASE_UNIT_DIR/schedules-sync.service"
  printf 'ExecCondition=%%h/.local/bin/fleet-lease fleet-dispatch\n' > "$FLEET_LEASE_UNIT_DIR/agent-web.service"
  # Gated on an every-node lane, on the other lease's lane, on a verb, or not at all: none of them is a singleton.
  printf 'ExecCondition=%%h/.local/bin/fleet-lease tmp-gc\n' > "$FLEET_LEASE_UNIT_DIR/tmp-gc-kick.service"
  printf 'ExecCondition=%%h/.local/bin/fleet-lease fleet-shepherd\n' > "$FLEET_LEASE_UNIT_DIR/shepherd-kick.service"
  printf 'ExecStart=%%h/.local/bin/fleet-lease renew\n' > "$FLEET_LEASE_UNIT_DIR/fleet-lease-renew.service"
  printf 'ExecStart=/bin/true\n' > "$FLEET_LEASE_UNIT_DIR/plain.service"
  run on a singletons
  assert_success
  assert_output $'agent-web.service\nagentctl@sentinel.service\nagentctl@fleet-dispatch.service\nfleet-dispatch-kick.service\nschedules-sync.service'
  run on a singletons --lease tools
  assert_success
  assert_output $'agentctl@fleet-shepherd.service\nshepherd-kick.service'
}
