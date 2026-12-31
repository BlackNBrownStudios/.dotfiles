#!/usr/bin/env bats
# ci-lost-runner: of a PR's red jobs, the ones GitHub cut because it lost their runner, with the machine
# and its boot. gh and curl are stubs read from $FIX, so the annotations, the job and every Prometheus
# answer are fixed: a reboot while the job ran (also behind a later one), a machine that stayed up, a boot
# after the job ended (its machine down before the end, after it, or not read), a code red (the negative control: no line), a runner no series names, a missing
# boot, an unnamed runner, an unread job, and Prometheus down. boots.last answers the last-boot query,
# boots.first the first-boot-since-the-start one and boots.down the last minute the old boot was seen.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  CLR="$ROOT/.local/bin/ci-lost-runner"
  FIX="$BATS_TEST_TMPDIR/fix" BIN="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$FIX" "$BIN" "$BATS_TEST_TMPDIR/home"
  # gh api: annotations from ann.<id>, the job from job.<id> through the caller's --jq.
  printf '%s\n' '#!/bin/bash
[ "$1" = api ] || exit 1
case $2 in
  */check-runs/*/annotations*) id=${2%/annotations*}; id=${id##*/}; cat "$FIX/ann.$id" 2>/dev/null || echo "[]" ;;
  */actions/jobs/*) id=${2##*/}; jq -r "$4" "$FIX/job.$id" ;;
  *) exit 1 ;;
esac' >"$BIN/gh"
  # curl: the query names which answer; prom.down fails it as a dead endpoint does.
  printf '%s\n' '#!/bin/bash
[ ! -e "$FIX/prom.down" ] || exit 7
q=""; for a in "$@"; do case $a in query=*) q=${a#query=} ;; esac; done
row() { printf "{\"status\":\"success\",\"data\":{\"result\":[%s]}}" "$1"; }
case $q in
  *"kube_pod_info{pod=\"arc-a\"}"*) row "{\"metric\":{\"node\":\"deskslim-1\"},\"value\":[0,\"1\"]}" ;;
  *"github_runner_state{name=\"ws-unity-2\"}"*) row "{\"metric\":{\"host\":\"workstation\"},\"value\":[0,\"1\"]}" ;;
  *min_over_time*node_boot_time_seconds*) cat "$FIX/boots.first" ;;
  *timestamp*node_boot_time_seconds*) cat "$FIX/boots.down" ;;
  *node_boot_time_seconds*) cat "$FIX/boots.last" ;;
  *) row "" ;;
esac' >"$BIN/curl"
  chmod +x "$BIN"/*
  export FIX PATH="$BIN:$PATH" HOME="$BATS_TEST_TMPDIR/home" TZ=UTC
  # The endpoint has no default: with none set the tool asks nothing and every line reads "did not answer".
  export CC_PROM_URL=http://prom.invalid
  # deskslim-1 booted at Dec 2 09:04, the workstation (node name ws) at Dec 1 00:00.
  boots last deskslim-1:deskslim-1:1796202240 workstation:ws:1796083200
  boots first deskslim-1:deskslim-1:1796202240
  lost 11 rust arc-a 2026-12-02T08:50:00Z 2026-12-02T09:15:00Z 'The self-hosted runner: arc-a lost communication with the server. Verify the machine is running.'
  lost 12 unity ws-unity-2 2026-12-02T08:50:00Z 2026-12-02T09:15:00Z 'The runner has received a shutdown signal. This can happen when the runner service is stopped.'
  lost 13 lint arc-b 2026-12-02T08:50:00Z 2026-12-02T08:52:00Z 'Process completed with exit code 1.'
  lost 14 docs ghost-9 2026-12-02T08:50:00Z 2026-12-02T09:15:00Z 'The self-hosted runner: ghost-9 lost communication with the server.'
}

# boots <last|first> <host:nodename:epoch>... -> the Prometheus answer for that boot query
boots() {
  local f=$1; shift
  printf '%s\n' "$@" | jq -Rn '{status: "success", data: {result: [inputs | split(":") | {metric: {host: .[0], nodename: .[1]}, value: [0, .[2]]}]}}' >"$FIX/boots.$f"
}

# lost <id> <job name> <runner> <started> <completed> <failure annotation>
lost() {
  jq -n --arg n "$2" --arg r "$3" --arg s "$4" --arg c "$5" '{name: $n, runner_name: $r, started_at: $s, completed_at: $c}' >"$FIX/job.$1"
  jq -n --arg m "$6" '[{annotation_level: "failure", message: $m}]' >"$FIX/ann.$1"
}

@test "an ARC runner lost while its node rebooted names the node and the reboot" {
  run "$CLR" o/r 11
  assert_success
  assert_output --regexp '^rust: lost its runner arc-a on deskslim-1, which rebooted at Dec 2 09:04 \([0-9dhm]+ ago\) while the job ran$'
}

@test "a runner lost on a machine that stayed up says so, by its github_runner_state host" {
  run "$CLR" o/r 12
  assert_success
  assert_output --regexp '^unity: lost its runner ws-unity-2 on workstation, up since Dec 1 00:00 \(.* ago\): the machine stayed up and the runner went$'
}

@test "a code red, and a check that is no job, print nothing" {
  run "$CLR" o/r 13,-
  assert_success
  assert_output ''
}

@test "a runner no series names says its machine is not known; one line a lost job, in order" {
  run "$CLR" o/r 14,13,11
  assert_success
  assert_line --index 0 'docs: lost its runner ghost-9; its machine is not known (no kube_pod_info or github_runner_state names it)'
  assert_line --index 1 --partial 'rust: lost its runner arc-a on deskslim-1, which rebooted'
  assert_equal "${#lines[@]}" 2
}

@test "Prometheus down says the machine was not read, never that none names it" {
  touch "$FIX/prom.down"
  run "$CLR" o/r 11
  assert_success
  assert_output 'rust: lost its runner arc-a; Prometheus did not answer, so its machine was not read'
}

@test "a later reboot does not hide the one that cut the job: the verdict is the first boot since the start" {
  boots last deskslim-1:deskslim-1:1796207400
  run "$CLR" o/r 11
  assert_success
  assert_output --regexp '^rust: lost its runner arc-a on deskslim-1, which rebooted at Dec 2 09:04 \([0-9dhm]+ ago\) while the job ran$'
}

@test "a first boot after the job ended, the machine down after the end too, says no boot cut it" {
  lost 15 rust arc-a 2026-12-02T08:50:00Z 2026-12-02T09:00:00Z 'The self-hosted runner: arc-a lost communication with the server.'
  boots down deskslim-1:deskslim-1:1796202120
  run "$CLR" o/r 15
  assert_success
  assert_output --regexp '^rust: lost its runner arc-a on deskslim-1, which went down after the job ended and booted at Dec 2 09:04 \([0-9dhm]+ ago\): no boot cut it$'
}

@test "a first boot after the job ended cut it when the machine went down before the end (GitHub ends a lost job late)" {
  lost 15 rust arc-a 2026-12-02T08:50:00Z 2026-12-02T09:00:00Z 'The self-hosted runner: arc-a lost communication with the server.'
  boots down deskslim-1:deskslim-1:1796201700
  run "$CLR" o/r 15
  assert_success
  assert_output --regexp '^rust: lost its runner arc-a on deskslim-1, which went down at Dec 2 08:55 \([0-9dhm]+ ago\) while the job ran and booted again at Dec 2 09:04 \([0-9dhm]+ ago\): that outage cut it$'
}

@test "a first boot after the job ended with its down minute not read never says no boot cut it" {
  lost 15 rust arc-a 2026-12-02T08:50:00Z 2026-12-02T09:00:00Z 'The self-hosted runner: arc-a lost communication with the server.'
  run "$CLR" o/r 15
  assert_success
  assert_output --regexp '^rust: lost its runner arc-a on deskslim-1, which first booted after the job ended, at Dec 2 09:04 \([0-9dhm]+ ago\); when it went down was not read$'
}

@test "a machine with no boot row, a runner GitHub did not name and a job not read each say so" {
  boots last deskslim-1:deskslim-1:1796202240
  lost 16 build '' 2026-12-02T08:50:00Z 2026-12-02T09:15:00Z 'The runner has received a shutdown signal.'
  jq -n '[{annotation_level: "failure", message: "lost communication with the server"}]' >"$FIX/ann.17"
  run "$CLR" o/r 12,16,17
  assert_success
  assert_line --index 0 'unity: lost its runner ws-unity-2 on workstation, whose boot time was not read'
  assert_line --index 1 'build: lost its runner, which GitHub did not name'
  assert_line --index 2 'job 17: lost its runner; the job could not be read, so its runner is not known'
}
