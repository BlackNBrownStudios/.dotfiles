#!/usr/bin/env bats
# host-power-guard.py: a raw `ssh <host> ... poweroff|reboot|shutdown` is sent to host-power
# (plan harmonic-petting-zephyr P4). Pure command parsing: nothing reaches a host.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  GUARD="$BATS_TEST_DIRNAME/../../.claude/hooks/host-power-guard.py"
}

at() { jq -nc --arg c "$1" '{tool_name:"Bash", cwd:"/tmp", tool_input:{command:$c}}' | python3 "$GUARD"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'host-power-guard:'; }
allowed() { assert_success; assert_output ''; }

@test "the 2026-11-20 command is denied and names host-power with the host and action" {
  run at "ssh pi5-master 'sudo -n systemctl poweroff'"
  denied
  assert_output --partial 'host-power.py pi5-master off --why'
  assert_output --partial '--control-plane'
}

@test "every way to power a host off or reboot it over ssh is denied" {
  local c
  for c in "ssh h reboot" "ssh h sudo reboot" "ssh -p 2222 -o BatchMode=yes u@h 'sudo poweroff'" \
    "ssh -i key h sudo shutdown -h now" "ssh h 'sudo shutdown -r +1'" "ssh h halt" \
    "ssh h 'sudo systemctl reboot'" "ssh h 'sudo systemctl --force reboot'" "ssh h loginctl poweroff" \
    "ssh h 'sudo init 0'" "ssh h telinit 6" "ssh h 'uptime; sudo reboot'" "ssh h 'true && sudo poweroff'" \
    "ssh h \"bash -c 'sudo reboot'\"" "ssh -t h sudo systemctl kexec" "cd /tmp && ssh h sudo reboot" \
    "ssh a 'ssh b sudo reboot'" "ssh -l root h reboot" "ssh -4t h reboot" \
    "ssh h -- sudo reboot" "ssh h -p 22 sudo reboot" "if ssh h sudo reboot; then :; fi"; do
    run at "$c"
    denied
  done
}

@test "reboot is named reboot and the DHCP -lan suffix and user are dropped" {
  run at "ssh kb@pi5-worker2-lan sudo reboot"
  denied
  assert_output --partial 'host-power.py pi5-worker2 reboot --why'
}

@test "reads, a cancelled shutdown, a login shell and local power commands pass (negative control)" {
  local c
  for c in "ssh h systemctl status reboot.target" "ssh h uptime" "ssh h 'sudo shutdown -c'" "ssh h" "ssh -p 22 h" "ssh h -p 22" \
    "ssh h journalctl -b -1 | rg reboot" "ssh h 'cat /var/run/reboot-required'" "ssh h 'echo reboot'" \
    "sudo reboot" "rg 'ssh h reboot' docs" "git commit -m 'ssh h reboot'" "ssh h 'systemctl restart nginx'" \
    "scripts/hosts/host-power.py pi5-worker2 reboot --why test"; do
    run at "$c"
    allowed
  done
}

@test "walker-guards.py runs it with the others" {
  run bash -c "jq -nc '{tool_name:\"Bash\", cwd:\"/tmp\", tool_input:{command:\"ssh h sudo reboot\"}}' | python3 '$BATS_TEST_DIRNAME/../../.claude/hooks/walker-guards.py'"
  assert_success
  assert_output --partial 'host-power-guard:'
}
