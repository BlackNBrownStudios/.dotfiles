#!/usr/bin/env bats
# fleet-dispatch, a machine's measured room: cmd_mem's reading, mem_room's booking math, cpu_slots, and a worker's
# room as `hosts` reads it. One of the tests/unit/fleet_dispatch/*.bats files; the fixtures they share are in main.bash.
# shard-seconds: 16 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

load 'main'

export DISPATCH_SLICE_BURST_MIB=1024   # under every slice's 20% here but the 4 GiB container's; the burst case below sets its own

# hp-victus 2026-12-08, in kB: MemTotal 33.3 GB, MemAvailable 52%, its k3s pods booking 15.34 GB and holding 12.57 GB.
HPV_TOTAL=32536540 HPV_AVAIL=17162760 HPV_PODS=12275390 HPV_BOOKED=14980468

@test "mem_room: hp-victus's pods take only what they book and do not hold off its MemAvailable, so it opens (2026-12-08)" {
  export DISPATCH_HOST_MEM_MIN_PCT=20
  # 16.4 available less the 6.2 floor and the 2.6 booked but unused: 7.6 GiB, 7 sessions of the 1 GiB guess.
  run mem_room "mem $HPV_TOTAL $HPV_AVAIL $HPV_PODS - - 0" "$HPV_BOOKED"
  assert_output '7 0 30 16.4 GiB available less the 20% floor (6.2), the 2.6 its k3s pods book but do not use: 7.6 GiB, 7 sessions of 1024 MiB'
  # Its agent_mem slice (9 GiB MemoryMax, 2 GiB held) is the tighter bound: 7.2 above the floor less 2 is 5.2.
  run mem_room "mem $HPV_TOTAL $HPV_AVAIL $HPV_PODS 9437184 2097152 0" "$HPV_BOOKED"
  assert_output '5 0 72 its slice MemoryMax 9.0 GiB less the 1.8 floor and the 2.0 it holds: 5.2 GiB, 5 sessions of 1024 MiB'
}

@test "mem_room: a slice keeps what its sessions grow by together, not a percent of a small slice (ar-11356)" {
  export DISPATCH_HOST_MEM_MIN_PCT=20 DISPATCH_SLICE_BURST_MIB=4096 WAKE_SETTLE_MIN=5
  # hp-victus 2026-12-22 08:57: a 6 GiB slice holding 4.1 GiB, its settled sessions idle at 97 MiB each.
  run mem_room $'mem 32536540 23341452 2793647 6291456 4327327 0 109996\ns 99328 3600'
  assert_output --regexp '^0 0 0 its slice MemoryMax 6\.0 GiB less the 4\.0 floor and the 4\.1 it holds: 0\.0 GiB, 0 sessions'
  # The same slice with 1 GiB held has room for the 1 GiB left above the floor.
  run mem_room $'mem 32536540 23341452 2793647 6291456 1048576 0 0\ns 99328 3600'
  assert_output --regexp '^10 0 50 its slice MemoryMax 6\.0 GiB less the 4\.0 floor '
  # NEGATIVE CONTROL: with no burst kept, the 29 sessions' slice read room for 7 more.
  DISPATCH_SLICE_BURST_MIB=0 run mem_room $'mem 32536540 23341452 2793647 6291456 4327327 0 109996\ns 99328 3600'
  assert_output --regexp '^7 0 [0-9]+ its slice MemoryMax 6\.0 GiB less the 1\.2 floor '
  # razer-laptop's 20 GiB slice: its 20% is the burst already, so its room does not move.
  run mem_room $'mem 32113908 25381116 180595 20971520 8374529 1360399 889320\ns 91136 3600'
  local at_burst=$output
  DISPATCH_SLICE_BURST_MIB=0 run mem_room $'mem 32113908 25381116 180595 20971520 8374529 1360399 889320\ns 91136 3600'
  assert_equal "$at_burst" "$output"
  assert_output --partial 'its slice MemoryMax 20.0 GiB less the 4.0 floor'
}

@test "mem_room: a booking its pods do not hold, or one whose use is unread, comes off whole; at 25% free that is under the floor" {
  export DISPATCH_HOST_MEM_MIN_PCT=20
  # NEGATIVE CONTROL: the same booking with the pods holding none of it, on 25% free, leaves no room.
  run mem_room "mem $HPV_TOTAL 8134135 0 - - 0" "$HPV_BOOKED"
  assert_output --regexp '^0 0 0 7\.8 GiB available less the 20% floor \(6\.2\), the 14\.3 its k3s pods book but do not use: 0\.0 GiB, 0 sessions'
  run mem_room "mem $HPV_TOTAL 8134135 - - - 0" "$HPV_BOOKED"
  assert_output --regexp '^0 0 0 '
  # A machine that is no k3s node books nothing.
  run mem_room "mem $HPV_TOTAL 8134135 - - - 0"
  assert_output --regexp '^1 0 '
}

@test "mem_room: each young session is charged the settled sessions' mean less what it holds yet; a settled one is charged nothing more (ar-3217)" {
  export DISPATCH_HOST_MEM_MIN_PCT=20 WAKE_SETTLE_MIN=5
  # 8 GiB available on 10: 6 above the floor, 12 sessions of the one settled session's 512 MiB.
  run mem_room $'mem 10485760 8388608 - - - 0\ns 524288 3600'
  assert_output --regexp '^12 0 '
  # Two started 30 s ago hold 100 MB each: 2 x 412 MB more is charged, so 10 fit.
  run mem_room $'mem 10485760 8388608 - - - 0\ns 524288 3600\ns 102400 30\ns 102400 30'
  assert_output --regexp '^10 2 '
  assert_output --partial ', 0.8 charged to 2 young sessions: 5.2 GiB, 10 sessions of 512 MiB'
  # A young one already past the mean is charged nothing.
  run mem_room $'mem 10485760 8388608 - - - 0\ns 524288 3600\ns 900000 30'
  assert_output --regexp '^12 1 '
}

@test "mem_room: the lease singletons' reserve comes off, and a machine with no mem verb has no room and says why" {
  export DISPATCH_HOST_MEM_MIN_PCT=20
  run mem_room 'mem 10485760 8388608 - - - 2097152'
  assert_output '4 0 50 8.0 GiB available less the 20% floor (2.0), 2.0 kept for the lease singletons: 4.0 GiB, 4 sessions of 1024 MiB'
  # Settled sessions that read 0 kB (no memory accounting) are no figure: the 1 GiB guess, never a division by 0.
  run mem_room $'mem 10485760 8388608 - - - 2097152\ns 0 3600'
  assert_output '4 0 50 8.0 GiB available less the 20% floor (2.0), 2.0 kept for the lease singletons: 4.0 GiB, 4 sessions of 1024 MiB'
  run mem_room ''
  assert_output '0 0 0 reported no memory (fleet-dispatch mem; an older fleet-dispatch there: pull its ~/.dotfiles)'
}

@test "cpu_slots: the starts the pace holds, each young session counted as a start not yet in the load; none when DISPATCH_START_LOAD is 0" {
  export MAX_LOAD=0.9 DISPATCH_START_LOAD=1
  # razer-laptop 2026-12-08: load 3.5 on 16 threads, 2 young: 14.4 - 3.5 - 2 leaves 8.
  run cpu_slots 3.5 16 0 2
  assert_output 8
  run cpu_slots 3.5 16 0.21 2
  assert_output 8
  run cpu_slots 15 16 0 0
  assert_output 0
  DISPATCH_START_LOAD=0 run cpu_slots 3.5 16 0 2
  assert_output ''
}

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
  touch -d '10 minutes ago' "$app/agent-game-fix-1.scope"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  assert_success
  assert_line --index 0 'mem 67108864 62914560 2097152 9437184 4194304 0 0'
  assert_line --index 1 --regexp '^s 102400 (600|601|602)$'
  assert_equal "${#lines[@]}" 2
  # NEGATIVE CONTROL: no cgroup tree (a machine with no k3s, no slice cap, no session) reads - for each.
  DISPATCH_CGROUP="$SANDBOX/none" run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  assert_output 'mem 67108864 62914560 - - - 0 -'
}

@test "fleet-dispatch mem in a container with no user slice reads its own cgroup's memory.max and use, not the host's MemAvailable (ar-8538)" {
  local cg=$DISPATCH_CGROUP
  mkdir -p "$cg"
  echo $(( 2 * 1073741824 )) > "$cg/memory.current"; printf 'active_file 1073741824\n' > "$cg/memory.stat"; echo $(( 4 * 1073741824 )) > "$cg/memory.max"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  assert_success
  # 4 GiB limit, 1 GiB held (2 GiB current less 1 GiB file cache: no session is live, so the active file nets off), against the fixture host's 60 GiB available.
  assert_line --index 0 'mem 67108864 62914560 - 4194304 1048576 0 0'
  # The room follows that limit: 4.0 less the 1.0 floor and the 1.0 held is 2.0 GiB, not the host's 60.
  DISPATCH_HOST_MEM_MIN_PCT=20 run mem_room "$output"
  assert_output --regexp '^2 0 .* its slice MemoryMax 4\.0 GiB '
  # A user slice that reads wins over the root's memory.max.
  local slice=$cg/user.slice/user-$(id -u).slice
  mkdir -p "$slice"; echo $(( 3 * 1073741824 )) > "$slice/memory.current"; : > "$slice/memory.stat"; echo 9663676416 > "$slice/memory.max"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  assert_line --index 0 'mem 67108864 62914560 - 9437184 3145728 0 0'
  rm -r "$cg/user.slice"
  # An unlimited container (memory.max is "max") reads its use and no limit.
  echo max > "$cg/memory.max"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  assert_line --index 0 'mem 67108864 62914560 - - 1048576 0 0'
  # NEGATIVE CONTROL: a cgroup root with no memory.max (the host) leaves the slice unread.
  rm "$cg/memory.max" "$cg/memory.current" "$cg/memory.stat"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  assert_line --index 0 'mem 67108864 62914560 - - - 0 -'
}

@test "a full slice whose pages are mostly active file reads no room: the working set stays charged (ar-8758)" {
  local slice=$DISPATCH_CGROUP/user.slice/user-$(id -u).slice
  mkdir -p "$slice" "$slice/user@$(id -u).service/app.slice/agent-game-fix-1.scope"
  echo 104857600 > "$slice/user@$(id -u).service/app.slice/agent-game-fix-1.scope/memory.current"; : > "$slice/user@$(id -u).service/app.slice/agent-game-fix-1.scope/memory.stat"
  # hp-victus 2026-12-09: a 9 GiB slice at its limit, 6 GiB of it active file (node, claude, pnpm), 0.5 GiB inactive.
  echo 9663676416 > "$slice/memory.max"; echo 9600000000 > "$slice/memory.current"
  printf 'active_file 6442450944\ninactive_file 536870912\n' > "$slice/memory.stat"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  assert_line --index 0 'mem 67108864 62914560 - 9437184 8850712 0 0'
  assert_line --index 1 --regexp '^s 102400 '
  DISPATCH_HOST_MEM_MIN_PCT=20 run mem_room "$output"
  assert_output --regexp '^0 1 0 its slice MemoryMax 9\.0 GiB '
  # NEGATIVE CONTROL: the same slice holding that as inactive file cache is room, read as before.
  printf 'active_file 0\ninactive_file 6979321856\n' > "$slice/memory.stat"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  DISPATCH_HOST_MEM_MIN_PCT=20 run mem_room "$output"
  assert_output --regexp '^[1-9]'
  # NEGATIVE CONTROL: the full-active-file slice with no session live (a finished build) nets it off and reads room.
  rm -r "$slice/user@$(id -u).service/app.slice/agent-game-fix-1.scope"
  printf 'active_file 6442450944\ninactive_file 536870912\n' > "$slice/memory.stat"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  assert_line --index 0 'mem 67108864 62914560 - 9437184 2559256 0 0'
  DISPATCH_HOST_MEM_MIN_PCT=20 run mem_room "$output"
  assert_output --regexp '^[1-9]'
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

@test "a slice held mostly by tmpfs says so in its room line, so a starved pass names /tmp (ar-10135)" {
  local slice=$DISPATCH_CGROUP/user.slice/user-$(id -u).slice
  mkdir -p "$slice"
  # razer-laptop 2026-12-17: a 20 GiB slice holding 16 GiB, 11 GiB of it leaked /tmp files (no swap), so 0 run units.
  echo 21474836480 > "$slice/memory.max"; echo 17179869184 > "$slice/memory.current"
  printf 'anon 5368709120\nshmem 11811160064\n' > "$slice/memory.stat"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  assert_line --index 0 'mem 67108864 62914560 - 20971520 16777216 0 11534336'
  DISPATCH_HOST_MEM_MIN_PCT=20 run mem_room "$output"
  assert_output --regexp '^0 0 0 its slice MemoryMax 20\.0 GiB less the 4\.0 floor and the 16\.0 it holds, 11\.0 of it tmpfs \(/tmp, /dev/shm\): '
  # NEGATIVE CONTROL: 1 GiB of tmpfs in the same slice is no quarter of it, and the line names none.
  printf 'anon 5368709120\nshmem 1073741824\n' > "$slice/memory.stat"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" mem
  DISPATCH_HOST_MEM_MIN_PCT=20 run mem_room "$output"
  refute_output --partial 'tmpfs'
  # NEGATIVE CONTROL: a worker on an older fleet-dispatch sends no shmem field and reads as before.
  DISPATCH_HOST_MEM_MIN_PCT=20 run mem_room 'mem 67108864 62914560 - 20971520 16777216 0'
  assert_output --regexp '^0 0 0 its slice MemoryMax 20\.0 GiB less the 4\.0 floor and the 16\.0 it holds: '
}
