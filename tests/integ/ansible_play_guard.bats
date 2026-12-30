#!/usr/bin/env bats
# ansible-play-guard.py: a bare ansible-playbook is sent to home-config's ansible/play, which installs
# the collections a fresh worktree lacks (lesson 097bbd50, ar-11889). Pure command parsing: nothing runs.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  HOOKS="$BATS_TEST_DIRNAME/../../.claude/hooks"
  HC="$BATS_TEST_TMPDIR/hc"
  mkdir -p "$HC/ansible/playbooks" "$BATS_TEST_TMPDIR/other"
  printf '#!/bin/sh\n' >"$HC/ansible/play"
}

at() { jq -nc --arg c "$1" --arg d "${3:-$HC}" '{tool_name:"Bash", cwd:$d, tool_input:{command:$c}}' | python3 "$HOOKS/${2:-ansible-play-guard}.py"; }

denied() { assert_success; assert_output --partial '"deny"'; assert_output --partial 'ansible-play-guard:'; assert_output --partial 'ansible/play'; }
allowed() { assert_success; assert_output ''; }

@test "a bare ansible-playbook is denied and the deny names ansible/play" {
  local c
  for c in "ansible-playbook site.yml" "cd ansible && ansible-playbook -i inv x.yml" \
    "sudo /usr/bin/ansible-playbook a.yml" "ANSIBLE_COLLECTIONS_PATH=/x ansible-playbook a.yml" \
    "env -i ansible-playbook a.yml" "timeout 600 ansible-playbook a.yml" "nice -n 10 ansible-playbook a.yml" \
    "bash -c 'cd ansible; ansible-playbook a.yml'" "eval ansible-playbook a.yml" "(cd ansible && ansible-playbook a.yml)" \
    "true && ~/.local/bin/ansible-playbook a.yml --check"; do
    run at "$c"
    denied
  done
}

@test "ansible/play, version and help reads, and quoted text pass (negative control)" {
  local c
  for c in "ansible/play playbooks/site.yml --limit hp-victus --check --diff" "cd ansible && ./play x.yml" \
    "bash ansible/play x.yml" "ansible-playbook --version" "ansible-playbook -h" \
    "rg 'ansible-playbook site.yml' docs" "git commit -m 'ansible-playbook a.yml'" "ansible-galaxy collection list"; do
    run at "$c"
    allowed
  done
}

@test "outside a tree with ansible/play it passes, unless a path argument reaches into one" {
  run at "ansible-playbook site.yml" ansible-play-guard "$BATS_TEST_TMPDIR/other"
  allowed
  run at "cd $HC/ansible && ansible-playbook x.yml" ansible-play-guard "$BATS_TEST_TMPDIR/other"
  denied
  run at "ansible-playbook -i $HC/ansible/inventory.yml x.yml" ansible-play-guard "$BATS_TEST_TMPDIR/other"
  denied
  run at "ansible-playbook --inventory=$HC/ansible/inventory.yml x.yml" ansible-play-guard "$BATS_TEST_TMPDIR/other"
  denied
}

@test "walker-guards.py runs it with the others" {
  run at "ansible-playbook site.yml" walker-guards
  denied
}
