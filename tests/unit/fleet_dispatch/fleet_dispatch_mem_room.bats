#!/usr/bin/env bats
# fleet-dispatch, a machine's measured memory: the `mem` verb's reading and a worker's room as `hosts` reads it; the
# booking math is the crate's own tests (dispatch/mem.rs). One of the tests/unit/fleet_dispatch/*.bats files; the fixtures they share are in main.bash.

load 'main'

export DISPATCH_SLICE_BURST_MIB=1024   # under every slice's 20% here but the 4 GiB container's; the burst case below sets its own

# hp-victus 2026-12-08, in kB: MemTotal 33.3 GB, MemAvailable 52%, its k3s pods booking 15.34 GB and holding 12.57 GB.
HPV_TOTAL=32536540 HPV_AVAIL=17162760 HPV_PODS=12275390 HPV_BOOKED=14980468

@test "fleet-dispatch mem reads the pods', the slice's and each session's non-reclaimable memory from the cgroup tree" {
  local u cg slice app
  u=$(id -u) cg=$DISPATCH_CGROUP slice=$DISPATCH_CGROUP/user.slice/user-$(id -u).slice
  app=$slice/user@$u.service/app.slice
  mkdir -p "$cg/kubepods.slice" "$app/agent-game-fix-1.scope" "$app/other.scope"
  # pods: 3 GiB current, 1 GiB of it file cache: 2 GiB held.
  echo $(( 3 * 1073741824 )) > "$cg/kubepods.slice/memory.current"
  printf 'anon 1\nactive_file 536870912\ninactive_file 268435456\nslab_reclaimable 268435456\n' > "$cg/kubepods.slice/memory.stat"
  echo $(( 4 * 1073741824 )) > "$slice/memory.current"; : > "$slice/memory.stat"; echo 9663676416 > "$slice/memory.max"
  echo 104857600 > "$app/agent-game-fix-1.scope/memory.current"; : > "$app/agent-game-fix-1.scope/memory.stat"
  echo 999 > "$app/other.scope/memory.current"; : > "$app/other.scope/memory.stat"
  # The start is systemd's (ar-12171): the fresh directory mtime is not read.
  stub systemctl "[ \"\$*\" = '--user show agent-*.scope -p Id,ActiveEnterTimestamp --timestamp=unix' ] && printf 'Id=agent-game-fix-1.scope\\nActiveEnterTimestamp=@%s\\n' $(( $(date +%s) - 600 ))"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  assert_success
  assert_line --index 0 'mem 67108864 62914560 2097152 9437184 4194304 0 0'
  assert_line --index 1 --regexp '^s 102400 (600|601|602)$'
  assert_equal "${#lines[@]}" 2
  # NEGATIVE CONTROL: no cgroup tree (a machine with no k3s, no slice cap, no session) reads - for each.
  DISPATCH_CGROUP="$SANDBOX/none" run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  assert_output 'mem 67108864 62914560 - - - 0 -'
}

@test "hosts reads hp-victus's 2026-12-08 memory and booking as open, with its room; the old percent arithmetic read it as under the floor" {
  export HOSTNAME=razer-laptop   # the fixture's worker is named as the machine this suite runs on in the fleet: the pin in common.bash keeps it a worker (ar-10174)
  project game beta "$SANDBOX/repos/game"
  echo '{"razer-laptop": {"cpu": 0.21, "cpu_alloc": 16, "mem": 15340000000, "mem_alloc": 22580000000}}' > "$NOTES_FIXTURE/hub.booked"
  WORKER_MEM="mem $HPV_TOTAL $HPV_AVAIL $HPV_PODS 9437184 2097152 0" worker '2.0 16 1 52'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_success
  assert_equal "$(jq -r '"\(.why)|\(.free)|\(.max_live)|\(.booked.mem_kb)"' <<<"$output")" "|5|5|$HPV_BOOKED"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial '5/5 free	open; its slice MemoryMax 9.0 GiB less the 1.8 floor and the 2.0 it holds: 5.2 GiB, 5 sessions of 1024 MiB'
  refute_output --partial 'under the 20% floor'
}
