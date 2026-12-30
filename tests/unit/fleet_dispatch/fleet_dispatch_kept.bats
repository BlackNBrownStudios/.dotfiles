#!/usr/bin/env bats
# fleet-dispatch headroom and hosts answer from the last pass's snapshot (kept_read) while it is under
# DISPATCH_KEPT_MIN old: a read now asks every session and every worker, over a minute on the lease holder at load 30
# (ar-7988). common.bash turns kept reads off (DISPATCH_KEPT_MIN=0), so each case here turns them on. The hop off
# the holder: fleet_dispatch_starved_stats.bats. Then the lease holder's own row in that table (ar-11071).
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 25 (an estimate: about 2 s a test measured here, doubled for CI, plus one more real pass)

load 'main'

fd() { "$REPO_ROOT/.local/bin/fleet-dispatch" "$@"; }

@test "headroom answers from the last pass's headroom.json while it is under DISPATCH_KEPT_MIN old; --live and an older one read now" {
  two_items
  run_room 1
  run fd headroom --json
  assert_equal "$(jq -r .could_start <<<"$output")" 1
  jq -c '.could_start = 7' <<<"$output" > "$FLEET_DISPATCH_DIR/headroom.json"
  export DISPATCH_KEPT_MIN=45
  run fd headroom --json
  assert_equal "$(jq -r .could_start <<<"$output")" 7
  run fd headroom
  assert_line --index 0 --partial 'could start now: 7 of 2 runnable'
  assert_output --partial 'kept:      from the pass at '
  assert_output --partial '; --live reads now'
  # The negative controls: --live, and a snapshot older than the bound, read now.
  run fd headroom --json --live
  assert_equal "$(jq -r .could_start <<<"$output")" 1
  run fd headroom --live
  refute_output --partial 'kept:'
  touch -d '-46 minutes' "$FLEET_DISPATCH_DIR/headroom.json"
  run fd headroom --json
  assert_equal "$(jq -r .could_start <<<"$output")" 1
}

@test "hosts answers from the last pass's hosts.json with the holder's row and no lease status read; --live reads now" {
  export FLEET_HOST=disp   # the dispatcher, so razer-laptop is a worker and not this machine
  route_ready
  acct main:ok
  worker '2.0 16 1 50'
  local snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  mkdir -p "${snap%/*}"
  run fd hosts --json
  assert_equal "$(jq -r .name <<<"$output")" razer-laptop
  jq -sc 'map(.why = "kept why") + [{name: "disp", holder: true, why: "", free: 3, max_live: 9}]' <<<"$output" > "$snap"
  export DISPATCH_KEPT_MIN=45 FLEET_LEASE_STUB_OUT='this machine (disp) holds the fleet lease'
  run fd hosts --json
  assert_success
  assert_equal "$(jq -sc 'map([.name, .why])' <<<"$output")" '[["razer-laptop","kept why"],["disp",""]]'
  run fd hosts
  assert_success
  assert_output --partial 'kept why'
  assert_output --partial 'kept:      from the pass at '
  assert_line $'disp\t-\tholds the lease\t3/9 free\topen'
  refute_output --partial 'holds the fleet lease'
  # The negative control: --live reads the lease and the worker now.
  run fd hosts --live
  assert_success
  assert_output --partial 'this machine (disp) holds the fleet lease'
  refute_output --partial 'kept why'
  refute_output --partial 'kept:'
}

# holder_listed -- after worker: the roster lists this machine (state) too, fleet_place false, with one repo it has no
# checkout of (no space in its path, which the probe passes over and the sandbox's own has). Its probe runs here, so this machine's fleet-dispatch answers fixed figures: room for 5 sessions of the
# 1 GiB guess, a kit with codex, and ocfree ready but nim not.
holder_listed() {
  cat >> "$FLEET_INVENTORY" <<EOF
        state:
          fleet_place: false
          fleet_harnesses: [ocfree, nim]
          fleet_repos:
            - dest: /nonexistent/uncloned
              repo: uncloned
EOF
  stub fleet-dispatch "case \$1 in mem) echo '$(mem_slots 5)' ;; kit) echo claude codex ghwf ;; harness-ready) echo ocfree; echo 'nim: no key' ;; *) exec '$REPO_ROOT/.local/bin/fleet-dispatch' \"\$@\" ;; esac"
  unset FLEET_HOSTS_JSON
}

# probe_here -- probe_hosts in the test's own shell, where its HOST_* maps stay. The tool runs with no errexit and bats
# with one, so a read that finds no file (trainee_load with no run log yet) would end the case; each asserts the maps.
probe_here() { probe_hosts || :; }

# ar-11071: the holder was in the roster but never probed, so the table showed no harness, kit or missing checkout for it.
@test "hosts lists the lease holder after the workers with its kit, harnesses and missing checkouts, probed with no ssh to itself" {
  route_ready
  acct main:ok
  worker '2.0 16 1 50'
  holder_listed
  run --separate-stderr fd hosts --json --live
  assert_success
  assert_equal "$(jq -sc 'map([.name, .holder])' <<<"$output")" '[["razer-laptop",null],["state",true]]'
  assert_equal "$(jq -sc '.[1] | [.kit, .harness_ready, .harness_why, .missing, .stuck]' <<<"$output")" \
    "[[\"claude\",\"codex\",\"ghwf\"],[\"ocfree\"],\"nim: no key\",[\"/nonexistent/uncloned\"],null]"
  jq -se '.[1].probed | type == "number"' <<<"$output" >/dev/null || fail "the holder's row was not probed: $output"
  # No pass has written headroom, so what one starts here is unknown: null, never the worker formula's room.
  assert_equal "$(jq -sc '.[1] | [.max_live, .free, .room_why]' <<<"$output")" '[null,null,null]'
  assert_equal "$(grep -c '^ssh .*FLEET_PROBE_REPOS' "$NOTES_FIXTURE/calls.log")" 1
  run fd hosts --live
  assert_line --regexp $'^state\t.*\tholds the lease\t.*; has claude, codex, ghwf; runs ocfree; cannot run nim: no key; no checkout of '
  # Negative control: off the fleet lease this machine is another holder's worker, so its own table has no row for it.
  export FLEET_LEASE_STUB_RC=1
  probe_here
  assert_equal "${!HOST_PROBE[*]}" razer-laptop
  assert_equal "$(host_rows | jq -r .name)" razer-laptop
}

@test "a pass stores the holder's probed row under its headroom figures, which the bar reads" {
  route_ready
  acct main:ok
  worker '2.0 16 1 50'
  holder_listed
  run fd run
  local snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  [ -e "$snap" ] || fail "a real pass wrote no hosts snapshot: $output"
  assert_equal "$(jq -c 'map(.name)' "$snap")" '["razer-laptop","state"]'
  assert_equal "$(jq -c '.[1] | [.holder, .kit, .harness_ready]' "$snap")" '[true,["claude","codex","ghwf"],["ocfree"]]'
  assert_equal "$(jq -c '.[1] | [.max_live, .free]' "$snap")" "$(jq -c '[.units_max, ([.slots_free, 0] | max)]' "$FLEET_DISPATCH_DIR/headroom.json")"
  # ar-11071 review: --live showed the probe's room for the holder while the pass held starts there.
  run --separate-stderr fd hosts --json --live
  assert_equal "$(jq -sc '.[1] | [.name, .max_live, .free, .room_why]' <<<"$output")" "$(jq -c '.[1] | [.name, .max_live, .free, .room_why]' "$snap")"
  # With no figures of the pass (holder_row did not build) the probe's row stands, and the pass says so.
  holder_row() { return 1; }
  probe_here
  HOST_ROOM[state]="5 0 50 2 x"
  run hosts_write
  assert_output --partial "this machine's headroom row did not build"
  assert_equal "$(jq -c '.[1] | [.name, .max_live, .free]' "$snap")" '["state",7,5]'
}

# The holder's row is one more row to placement (ar-11072), and still no worker's room in the counts over the workers.
@test "the holder's probed row adds nothing to the workers' room, and is where an item no worker takes is placed" {
  route_ready
  acct main:ok
  worker '2.0 16 1 50'
  holder_listed
  probe_here
  HOST_PROBE=([state]="0.5 16 1 50 0 1 - 1 1" [razer-laptop]=unreachable)
  HOST_ROOM=([state]="9 0 50 0 x" [razer-laptop]="0 0 0 -")
  assert_equal "$(probed_workers)" razer-laptop
  assert_equal "$(workers_free)" 0
  run remote_open
  assert_failure
  assert_equal "$(host_sizes | jq -c .)" '{}'
  DRY=0; pick_item '{"slug":"fix-menu","project":"game"}' || fail "no row took it: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED")|$PLACE_HOST" 'fix-menu|'
  # Its own pace closes its row (machine_why, read by the pick as SELF_PACE).
  ( machine_why() { echo 'load high'; }; UNITS_FREE=4; pick_item '{"slug":"fix-menu","project":"game"}' && fail "it started past its pace"
    assert_equal "${PICK_WHY%%:*}" 'machine pace' )
  # Negative control: the same figures on the worker are room, a size and an open fleet.
  HOST_PROBE[razer-laptop]=${HOST_PROBE[state]} HOST_ROOM[razer-laptop]=${HOST_ROOM[state]}
  assert_equal "$(workers_free)" 9
  assert_equal "$(host_sizes | jq -c .)" '{"razer-laptop":9}'
  remote_open || fail "a free worker did not open the fleet"
}

@test "a store op that asks a worker is handed the roster this shell read, for that call alone, and none when it read none" {
  roster_seen() { with_roster printenv FLEET_HOSTS_JSON; }
  unset FLEET_HOSTS_JSON
  run roster_seen
  assert_failure   # unset, never empty: an empty roster lists no worker, and their sessions would read gone
  FLEET_HOSTS_JSON='{"name":"hp"}'
  run roster_seen
  assert_success
  assert_output '{"name":"hp"}'
  with_roster true
  run printenv FLEET_HOSTS_JSON
  assert_failure
}
