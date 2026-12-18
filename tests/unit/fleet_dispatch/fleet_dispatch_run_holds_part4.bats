#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.
# shard-seconds: 374 (the sum of its tests' times in main run 48312435948, split off a file the table weighed higher; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'

# ar-2550: in an open pass the human floor never runs, so the cap held the human's approved plan phases
# 7h while the let-go started low board rows, and queued age p90 went past its bound.
@test "project share: a ready phase of a plan the human approved passes the cap in an open pass" {
  export ACCT_FLEET_CAP=1
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  share_history 1 1
  printf '# pa\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/pa.md"
  agent-queue add --plan "$SANDBOX/pa.md" --project game --priority low >/dev/null
  agent-queue add --project game --slug fix-game --priority high "fix the game" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: '
  [ -z "$(qitem queued pa-p1)" ] || fail "the approved plan phase waited at the project share cap"
  # The negative control: the high capped item with no plan, ahead of it in queue order, waits.
  [ -n "$(qitem queued fix-game)" ] || fail "a capped item with no plan passed the cap"
  # A plan a session queued (not `from: human`) waits at the cap like any capped item.
  agent-queue move fix-game done --status cancelled >/dev/null
  printf '# pb\n\n## Phases\n\n- [ ] one\n' > "$SANDBOX/pb.md"
  agent-queue add --plan "$SANDBOX/pb.md" --project game --priority high --from session >/dev/null
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  [ -n "$(qitem queued pb-p1)" ] || fail "a session's plan phase passed the project share cap"
}

# ar-4436: validate-ar-5194 waited 113m at the share cap (2026-11-24), the review of a PR whose chain
# the cap had already let start, and tripped chain-lag.
@test "project share: a high plan phase or validate item behind a closed after: passes the cap; a plain --after follow-up and a low phase wait" {
  export ACCT_FLEET_CAP=1
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  share_history 1 1
  # The chain's phase before closed ok; the queue files no phase behind an open one (it waits on its board row).
  agent-queue add --project game --slug pc-one --priority high --from session "pc phase one" >/dev/null
  agent-queue move pc-one running >/dev/null; agent-queue move pc-one done --status ok >/dev/null
  printf '# pc\n\n## Phases\n\n- [ ] two\n' > "$SANDBOX/pc.md"
  agent-queue add --plan "$SANDBOX/pc.md" --project game --priority high --from session --after pc-one >/dev/null
  # The negative control: a plain follow-up behind the same closed item, high by default and ahead in queue order, waits.
  agent-queue add --project game --slug follow-game --from session --after pc-one "a follow-up" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: pc-p1'
  [ -n "$(qitem queued follow-game)" ] || fail "a plain --after follow-up passed the project share cap"
  # A validate item passes the same way.
  agent-queue add --project game --slug validate-game --priority high --tags validate --from auto:validate --after pc-one "check(validate): pc-one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: validate-game'
  [ -n "$(qitem queued follow-game)" ] || fail "a plain --after follow-up passed the project share cap"
  # A low phase waits like any capped item: chain-lag bounds urgent and high only.
  agent-queue move follow-game done --status cancelled >/dev/null
  agent-queue add --project game --slug pd-one --priority low --from session "pd phase one" >/dev/null
  agent-queue move pd-one running >/dev/null; agent-queue move pd-one done --status ok >/dev/null
  printf '# pd\n\n## Phases\n\n- [ ] two\n' > "$SANDBOX/pd.md"
  agent-queue add --plan "$SANDBOX/pd.md" --project game --priority low --from session --after pd-one >/dev/null
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  [ -n "$(qitem queued pd-p1)" ] || fail "a low plan phase passed the project share cap"
}

# ar-6060: a human ask deduped into a chain left its phases without #requested; the cap then held every ready
# phase 8h (2026-11-25) and held_return sent them back to their rows.
@test "project share: a phase behind the previous phase of its own plan has no share_why at any priority; the first phase of a session's plan and a plan-less item are held" {
  local phase first plain
  share_state() { :; }
  SHARE_STATE='{"full":true,"total":2,"projects":{"game":{"cap":30,"n":2,"full":true}},"sourced":[]}'
  phase='{"slug":"pe-p2","project":"game","priority":"low","from":"board:ar-1","plan":"/p/pe.md","after":"pe-p1"}'
  first='{"slug":"pf-p1","project":"game","priority":"low","from":"session","plan":"/p/pf.md","after":"pe-one"}'
  plain='{"slug":"pe-x","project":"game","priority":"low","from":"board:ar-1","after":"pe-p1"}'
  [ -z "$(share_why "$phase")" ] || fail "the chain phase was held: $(share_why "$phase")"
  [[ "$(share_why "$first")" == "project share: "* ]] || fail "a session plan's first phase passed the cap"
  [[ "$(share_why "$plain")" == "project share: "* ]] || fail "a plan-less item passed the cap"
}

@test "project share: a canary or an agent's urgent on a capped project waits at the cap, as the human's urgent does not" {
  export ACCT_FLEET_CAP=1
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  share_history 1 1
  agent-queue add --project app --slug fix-app --priority low "fix the app" >/dev/null
  for t in "--from canary --tags canary" "--priority urgent --from session"; do
    agent-queue list --json --state active 2>/dev/null | jq -r 'select(.project == "game") | .slug' | while read -r s; do agent-queue move "$s" done --status cancelled >/dev/null; done
    # shellcheck disable=SC2086 # $t is several words on purpose
    agent-queue add --project game --slug "fleet-$RANDOM" $t "the fleet's own work" >/dev/null
    agent-queue list --json --state active 2>/dev/null | jq -r 'select(.project == "app" and .state != "queued") | .slug' | while read -r s; do agent-queue move "$s" done --status cancelled >/dev/null; done
    agent-queue add --project app --slug "app-$RANDOM" --priority low "fix the app" >/dev/null
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
    assert_success
    assert_output --partial 'started game-agent-1: app: '
    assert_output --partial 'held by project share'
    [ -n "$(agent-queue list --json --state active 2>/dev/null | jq -r 'select(.project == "game" and .state == "queued") | .slug')" ] || fail "the $t capped item started past the cap"
  done
}

@test "project share: DISPATCH_PROJECT_SHARE alone names the capped projects; a project tag moves none in, empty is off" {
  two_items
  share_history 1 1
  # A project tag (a stale ladder word on app) puts nothing under the cap: only the conf's list does.
  printf 'app\tlow\n' > "$NOTES_FIXTURE/prios"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'project share: game 1 of 2 items started in 24h, 50% against a 30% cap: full'
  # The negative control: an empty table is off, whatever the tags say.
  DISPATCH_PROJECT_SHARE='' run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  refute_output --partial 'project share'
}

# ar-5372: one table, each project held at its own cap. The one shared cap it replaces counted every
# listed project together, so a project under its own share waited while another was over.
@test "project share: each project is held at its own cap; one under its cap starts while one over its own waits" {
  export ACCT_FLEET_CAP=1
  two_items
  share_history 1 1
  export DISPATCH_PROJECT_SHARE='game:30 app:60'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'project share: game 1 of 2 items started in 24h, 50% against a 30% cap: full'
  assert_output --partial 'project share: app 1 of 2 items started in 24h, 50% against a 60% cap'
  refute_output --partial 'against a 60% cap: full'
  # The negative control: at or under its own share, app is full too.
  DISPATCH_PROJECT_SHARE='game:30 app:50' run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'project share: app 1 of 2 items started in 24h, 50% against a 50% cap: full'
  # A word that is not <project>:<percent> stops loud, never a cap read as off.
  DISPATCH_PROJECT_SHARE='game app:60' run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_failure 78
  assert_output --partial 'DISPATCH_PROJECT_SHARE has "game", not a <project>:<percent> word'
  DISPATCH_PROJECT_SHARE='game:30 app:60 game:50' run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_failure 78
  assert_output --partial 'DISPATCH_PROJECT_SHARE names game twice'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  assert_output --partial 'passed 1 item held by project share: game started 1 of the 2 items in 24h, at or over its 30%'
  [ -n "$(qitem queued fix-game)" ] || fail "the item over its own project's cap started"
}

@test "project share: with only capped work to start the cap lets go, and the fill promotes the capped project's rows too" {
  export ACCT_FLEET_CAP=1
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-game --priority high "fix the game" >/dev/null
  share_history 1 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-game'
  assert_output --partial 'the project share cap let it go, as nothing else could start (project share: '
  # 2026-12-01: the fill passed a full-share project's rows over (the human: block none): the cap holds starts, never the queue.
  agent-queue move fix-game done --status cancelled >/dev/null
  project app beta "$SANDBOX/repos/app"
  row game human 'fix crash on load' "- [ ] fix crash on load #high $T"
  verdict game human 'fix crash on load' dispatch
  row app human 'fix app crash' "- [ ] fix app crash #low $T"
  verdict app human 'fix app crash' dispatch
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'so the board fills from other projects'
  assert_output --partial 'queued game: '
  assert_output --partial 'started game-agent-1: app: '
  [ -n "$(agent-queue list --json --state queued 2>/dev/null | jq -r 'select(.project == "game") | .slug')" ] || fail "the capped row was not promoted, or started past the cap"
}

@test "project share: a pass not under the low water that reads the board for committed rows alone never lets the cap go" {
  # The committed-rows read (ar-2911) reaches the board on every pass; the cap lets go only for a fill.
  export DISPATCH_LOW_WATER=0
  two_items
  agent-queue add --project game --slug fix-game-2 --priority high "fix the game again" >/dev/null
  share_history 1 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: app: fix-app'
  refute_output --partial 'the project share cap let it go'
  [ -n "$(qitem queued fix-game)" ] && [ -n "$(qitem queued fix-game-2)" ] || fail "a share-held item started on a committed-rows pass"
}

# 2026-11-21 (ar-4450): a pass read "fleet share full: ar-4356 (fleet share ...), ucp-1567 (load 28.28 ...
# over the 0.99 pace ...), 22 more" and settled NOOP, a hold by design, while load held the rest.
@test "project share: the share names a held pass only when load held none of its items" {
  local fleet='{"slug":"fix-game","project":"game"}' other='{"slug":"fix-app","project":"app"}'
  # A fleet worker takes the game item and not the app one; this machine's load holds a start here.
  HOST_PROBE=([razer-laptop]=1)
  share_state() { :; }
  line_why() { :; }
  machine_why() { echo "load 28.28 on 28 cores is over the 0.99 pace"; }
  place_host() { [ "$(jq -r .project <<<"$1")" = game ] && [ "${2:-}" != first ] && echo razer-laptop; }
  share_why() { if [ "$(jq -r .project <<<"$1")" = game ]; then echo "project share: game started 3 of 4 starts"; fi; }
  TARGET=4 DRY=0
  unset UNITS_FREE SHARE_LET_GO
  # Load holds the app item and the share the game item: the load names the pass.
  pick_item "$fleet"$'\n'"$other" && fail "an item was picked"
  [[ "$PICK_WHY" == "machine pace: 1 on project share in game, 1 on machine pace; fix-game (project share: "* ]] || fail "a pass load held read: $PICK_WHY"
  # The share holds one project; the tail says what else waits, never "every queue item".
  [[ "$PICK_WHY" == *", 1 other item waits on run units or machine pace" ]] || fail "the tail read: $PICK_WHY"
  assert_equal "$(grep -c 'over the 0.99 pace, and no fleet worker takes it' <<<"$PICK_WHY")" 1
  # The negative control: with the share's item alone held, the share names the pass.
  pick_item "$fleet" && fail "the capped item was picked"
  [[ "$PICK_WHY" == "project share full for game: fix-game (project share: "* ]] || fail "a pass the share alone held read: $PICK_WHY"
}

# 2026-12-01 (ar-7272): two NotReady k3s nodes held every home-config item from 15:00 to 16:46 while starved
# pools held the Unity ones, and the pass named only the Unity items.
@test "a held pass leads with the cause that held the most items and tallies each cause" {
  local hc1='{"slug":"hc-1","project":"home-config"}' hc2='{"slug":"hc-2","project":"home-config"}' db='{"slug":"db-1","project":"game"}'
  HOST_PROBE=()
  share_state() { :; }
  share_why() { :; }
  place_host() { return 1; }
  fleet-shepherd() { echo "infra: k3s nodes red"; }
  here_clone_why() { [ "$(jq -r .project <<<"$1")" != game ] || echo "this machine has no checkout of x"; }
  TARGET=4 DRY=0 UNITS_FREE=4
  unset SHARE_LET_GO
  # No checkout holds the first item, the cluster the next two: the cluster leads, counts first.
  pick_item "$db"$'\n'"$hc1"$'\n'"$hc2" && fail "an item was picked"
  assert_equal "$PICK_WHY" "cluster for home-config: 2 on infra: k3s nodes red in home-config, 1 on no checkout here in game; db-1 (this machine has no checkout of x, and no fleet worker with one takes it now), hc-1 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), hc-2 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), no item waits on run units or machine pace"
  assert_equal "$(held_clears "$(held_short "$PICK_WHY")")" "Clears when fleet-shepherd infra reads the k3s cluster green"
  # Negative control: one cause alone gets no tally, as before.
  pick_item "$hc1"$'\n'"$hc2" && fail "an item was picked"
  assert_equal "$PICK_WHY" "cluster for home-config: hc-1 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), hc-2 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), no item waits on run units or machine pace"
}

# 2026-11-23 (ar-4499): 86 of 124 fleet Claude starts in 24h went out on the let-go, a light fleet item
# taking the one free unit each pass while other projects' heavy items waited for two.
@test "project share: the cap does not let go onto the run units another project's item waits on" {
  local fleet='{"slug":"fix-game","project":"game"}' heavy='{"slug":"build-app","project":"app","weight":"heavy"}'
  HOST_PROBE=()
  share_state() { :; }
  place_host() { return 1; }
  share_why() { if [ "$(jq -r .project <<<"$1")" = game ]; then echo "project share: game started 3 of 4 starts"; fi; }
  TARGET=4 DRY=0 UNITS_FREE=1 SHARE_LET_GO=1
  # The heavy app item needs 2 units and 1 is free: the light game item, held by the share, waits too.
  pick_item "$heavy"$'\n'"$fleet" && fail "the let-go took the units build-app waits on: $(jq -r .slug <<<"$PICKED")"
  [[ "$PICK_WHY" == "run units: build-app needs 2, 1 free, so the project share cap does not let fix-game go to them; "* ]] || fail "the wait read: $PICK_WHY"
  assert_equal "$PICK_FULL" 1
  # A red cluster holding cluster work: the pass is BLOCKED on it, not a full fleet (ar-7272).
  fleet-shepherd() { echo "infra: k3s nodes red"; }
  pick_item "$heavy"$'\n'"$fleet"$'\n''{"slug":"hc-1","project":"home-config"}' && fail "an item was picked past the cluster"
  [[ "$PICK_WHY" == "cluster for home-config: "* ]] || fail "a pass the cluster held read: $PICK_WHY"
  assert_equal "$PICK_FULL" 0
  unset -f fleet-shepherd
  # Off the let-go pass the share's hold names it, as before.
  SHARE_LET_GO=0 pick_item "$heavy"$'\n'"$fleet" && fail "an item was picked off the let-go pass"
  [[ "$PICK_WHY" == "project share full for game: "* ]] || fail "a pass off the let-go read: $PICK_WHY"
  # A fleet worker's place the let-go still takes: it spends none of this machine's units.
  place_host() { [ "$(jq -r .project <<<"$1")" = game ] && [ "${2:-}" = first ] && echo razer-laptop; }
  pick_item "$heavy"$'\n'"$fleet" || fail "the let-go held a fleet worker's start: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED") $PLACE_HOST" "fix-game razer-laptop"
  # The negative control: with nothing else waiting on the units, the cap lets the capped item go.
  place_host() { return 1; }
  pick_item "$fleet" || fail "the let-go held with nothing else waiting: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED")" fix-game
  [[ "$PICK_NOTE" == "; the project share cap let it go, as nothing else could start (project share: "* ]] || fail "the let-go note read: $PICK_NOTE"
  # A heavy item the share holds, or one too heavy for the target, keeps no units.
  pick_item '{"slug":"big-game","project":"game","weight":"heavy"}'$'\n'"$fleet" || fail "a share-held heavy item kept the units: $PICK_WHY"
  TARGET=1 pick_item "$heavy"$'\n'"$fleet" || fail "an item over the target kept the units: $PICK_WHY"
}

# ar-9741: can-we-right-merry-moler-p2 was OOM-killed twice on hp-victus (oom_killed, ar-9026) and needed a hand start
# elsewhere. An item settle_item marked `oom:` goes to another worker with room, or to none.
@test "placement skips the worker an item's run was OOM-killed on, not one it was lost on to a reboot" {
  export FLEET_HOSTS_JSON=$'{"name":"hp-victus","place":true,"local":false}\n{"name":"razer-laptop","place":true,"local":false}'
  HOST_PROBE=([hp-victus]="0.5 16 1 50" [razer-laptop]="0.5 16 1 50")
  host_takers() { echo hp-victus; echo razer-laptop; }
  host_why() { :; }
  host_share() { [ "$1" = hp-victus ] && echo 50 || echo 30; }
  run place_host '{"slug":"fix-crash","project":"game","lost":"hp-victus sid-a","oom":"hp-victus"}'
  assert_success
  assert_output razer-laptop
  # negative control: a run lost to a reboot leaves no oom:, and the roomier hp-victus takes it again
  run place_host '{"slug":"fix-crash","project":"game","lost":"hp-victus sid-a"}'
  assert_success
  assert_output hp-victus
  # oom: is a list (one host each OOM kill): a run killed on both workers is placed on neither
  run place_host '{"slug":"fix-crash","project":"game","oom":"razer-laptop hp-victus"}'
  assert_failure
  host_takers() { echo hp-victus; }
  run place_host '{"slug":"fix-crash","project":"game","oom":"hp-victus"}'
  assert_failure
}

# ar-9741 review of #5894: the lease holder's own start (pick_item, holder_takes) took an item OOM-killed on this machine,
# for the worker it was killed on can hold the lease later.
@test "the lease holder does not start here an item OOM-killed on this machine, and a worker with room takes it" {
  export FLEET_HOST=hp-victus
  HOST_PROBE=()
  share_state() { :; }
  share_why() { :; }
  holder_takes() { :; }
  place_host() { return 1; }
  TARGET=4 DRY=0 UNITS_FREE=4
  unset SHARE_LET_GO
  pick_item '{"slug":"fix-crash","project":"game","lost":"hp-victus sid-a","oom":"hp-victus"}' && fail "it started here, where its run was OOM-killed"
  assert_equal "$PICK_WHY" "oom-killed here: fix-crash (its run was OOM-killed on hp-victus, and no other fleet worker takes it (agent-queue set fix-crash oom= clears it)), no item waits on run units or machine pace"
  assert_equal "$PICK_FULL" 0
  # A worker with room takes it.
  place_host() { [ -z "${2:-}" ] && echo razer-laptop; }
  pick_item '{"slug":"fix-crash","project":"game","oom":"hp-victus"}' || fail "no worker took it: $PICK_WHY"
  assert_equal "$PLACE_HOST" razer-laptop
  # Negative control: a run OOM-killed on another worker starts here as any other.
  place_host() { return 1; }
  pick_item '{"slug":"fix-crash","project":"game","oom":"razer-laptop"}' || fail "an item OOM-killed elsewhere waited: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED")|$PLACE_HOST" 'fix-crash|'
  # oom: is a list: this machine anywhere in it holds the start here.
  pick_item '{"slug":"fix-crash","project":"game","oom":"razer-laptop hp-victus"}' && fail "it started here, second in its oom: list"
  pick_item '{"slug":"fix-crash","project":"game","oom":"hp-victus-2"}' || fail "a host whose name starts with this one's held it: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED")|$PLACE_HOST" 'fix-crash|'
}

# 2026-12-01: the fill left a full-share project's rows on the board but #red and the human's #requested (the human: block none).
@test "project share: a full share's fill promotes every capped row, a plain #urgent one as a #requested one" {
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row game human 'fix crash on load' "- [ ] fix crash on load #high #requested $T"
  verdict game human 'fix crash on load' dispatch
  row game human 'fix crash on save' "- [ ] fix crash on save #urgent $T"
  verdict game human 'fix crash on save' dispatch
  row app human 'fix app crash' "- [ ] fix app crash #low $T"
  verdict app human 'fix app crash' dispatch
  share_history 1 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" fill   # up to the low water, every row
  assert_success
  refute_output --partial "so the board fills from other projects"
  [ -n "$(grep -rl 'fix crash on load' "$AGENT_QUEUE_DIR" 2>/dev/null)" ] || fail "the #requested capped row was left out of the fill"
  [ -n "$(grep -rl 'fix crash on save' "$AGENT_QUEUE_DIR" 2>/dev/null)" ] || fail "the #urgent capped row was left out of the fill"
  [ -n "$(grep -rl 'fix app crash' "$AGENT_QUEUE_DIR" 2>/dev/null)" ] || fail "the app row was left out of the fill"
}
