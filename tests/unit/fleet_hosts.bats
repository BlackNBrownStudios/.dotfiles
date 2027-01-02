#!/usr/bin/env bats
# The fleet worker roster read from the home-config inventory (`agent-core hosts`), and the one ssh path
# to a worker (`fleet-host-run`). ssh is a stub that logs its arguments; nothing leaves the sandbox.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export FLEET_HOST=workstation   # no roster host: on the real hp-victus its tests ran here, not over ssh
  export FLEET_INVENTORY="$SANDBOX/inventory.yml"
  cat > "$FLEET_INVENTORY" <<'EOF'
all:
  vars:
    ansible_user: kb
  children:
    desktops:
      hosts:
        state: {}
    laptops:
      hosts:
        razer-laptop:
          ansible_host: 192.0.2.26
        hp-victus:
          ansible_host: 192.0.2.30
          ansible_port: 2222
    fleet_workers:
      vars:
        fleet_place: false
      hosts:
        razer-laptop:
          fleet_max_live: 2   # retired: an inventory that still sets it reads as one that does not
          fleet_repos:
            - dest: ~/.dotfiles
              repo: https://github.com/x/dotfiles.git
            - /abs/game
          fleet_repos_extra:
            - dest: ~/big
              repo: https://github.com/x/big.git
        hp-victus:
          fleet_place: true
EOF
  # ssh: log the call (with whether stdin was kept), answer from ssh.out, exit ssh.rc (default 0).
  stub_bin ssh 'stdin=none; [ "$1" = -n ] || stdin=$(cat)
echo "ssh $* <<$stdin" >> "$NOTES_FIXTURE/calls.log"
cat "$NOTES_FIXTURE/ssh.out" 2>/dev/null
exit "$(cat "$NOTES_FIXTURE/ssh.rc" 2>/dev/null || echo 0)"'
}

# fleet_host <name>: that worker's roster row, exit 1 when the roster has none.
fleet_host() { agent-core hosts list | jq -ce --arg n "$1" 'select(.name == $n)' | grep .; }


@test "the roster is the inventory group, with group, host and all.vars merged and ansible_host from another group" {
  run agent-core hosts list
  assert_success
  assert_line --index 0 "{\"name\":\"razer-laptop\",\"dest\":\"kb@192.0.2.26\",\"port\":22,\"place\":false,\"repos\":[\"$HOME/.dotfiles\",\"/abs/game\",\"$HOME/big\"],\"harnesses\":[],\"agent_cpus\":\"\",\"local\":false}"
  assert_equal "$(fleet_host hp-victus | jq -r '"\(.dest) \(.port) \(.place)"')" 'kb@192.0.2.30 2222 true'
  run fleet_host laptop
  assert_failure
}

@test "a cloud worker is reached by fleet_ssh_host, not its ansible_host instance id" {
  sed -i 's/^          fleet_place: true$/&\n          ansible_host: i-0123456789abcdef0\n          fleet_ssh_host: hp-victus.tail.example/' "$FLEET_INVENTORY"
  assert_equal "$(fleet_host hp-victus | jq -r .dest)" 'kb@hp-victus.tail.example'
  assert_equal "$(fleet_host razer-laptop | jq -r .dest)" 'kb@192.0.2.26'
}

@test "a worker's fleet_harnesses is the headless harnesses it runs besides claude; a single one is a one-item list" {
  sed -i 's/^          fleet_place: true$/&\n          fleet_harnesses: [nim, ocfree]/' "$FLEET_INVENTORY"
  sed -i 's/^          fleet_max_live: 2 .*$/&\n          fleet_harnesses: nim/' "$FLEET_INVENTORY"
  assert_equal "$(fleet_host hp-victus | jq -c .harnesses)" '["nim","ocfree"]'
  assert_equal "$(fleet_host razer-laptop | jq -c .harnesses)" '["nim"]'
}

@test "no inventory or no group is an empty roster, not an error" {
  FLEET_INVENTORY=/nonexistent run agent-core hosts list
  assert_success
  assert_output ''
  FLEET_HOSTS_GROUP=none run agent-core hosts list
  assert_success
  assert_output ''
}

@test "a project map that names no home-config checkout is a machine with no fleet: nothing on stderr (ar-7882)" {
  unset FLEET_INVENTORY
  echo '{"paths": {}}' > "$SANDBOX/project-map.json"
  AGENT_QUEUE_PROJECT_MAP="$SANDBOX/project-map.json" run --separate-stderr agent-core hosts list
  assert_success
  assert_output ''
  assert_equal "$stderr" ''
}

@test "fleet-host-run quotes each argument once, keeps no stdin, and passes the command's exit back" {
  echo 3 > "$NOTES_FIXTURE/ssh.rc"
  run fleet-host-run hp-victus printf '%s\n' 'a b' "it's"
  assert_failure 3
  assert_called "ssh -n -T -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=5 -o ServerAliveCountMax=2 -p 2222 kb@192.0.2.30 PATH=\"\$HOME/.local/bin:\$PATH\" LANG=\"\${LANG:-C.UTF-8}\" exec env 'printf' '%s\\n' 'a b' 'it'\\''s'  <<none"
  run fleet-host-run nowhere true
  assert_failure 255
  assert_output --partial 'nowhere is not in fleet_workers'
}

@test "fleet-host-run on this machine runs here, not over ssh: stdin closed, ~/.local/bin first, no queue item for a command that names no queue tool" {
  export FLEET_HOST=razer-laptop CLAUDE_CODE_SESSION_ID=caller-session AGENT_QUEUE_ITEM=caller-item
  mkdir -p "$HOME/.local/bin"
  printf '#!/bin/sh\necho "aq $CLAUDE_CODE_SESSION_ID $AGENT_QUEUE_ITEM"\n' > "$HOME/.local/bin/agent-queue"
  chmod +x "$HOME/.local/bin/agent-queue"
  run fleet-host-run razer-laptop sh -c 'cat; printf "[%s][%s] %s" "${CLAUDE_CODE_SESSION_ID:-}" "${AGENT_QUEUE_ITEM:-}" "${PATH%%:*}"; exit 4' <<<'kept?'
  assert_failure 4
  assert_output "[caller-session][] $HOME/.local/bin"
  run fleet-host-run razer-laptop agent-queue
  assert_success
  assert_output 'aq caller-session caller-item'
  FLEET_SSH_STDIN=1 run fleet-host-run razer-laptop cat <<<'kept'
  assert_output kept
  assert_not_called ssh
}

@test "a call past FLEET_SSH_DEADLINE reads as a host that did not answer, and the run skips that host after it (ar-646)" {
  # hp-victus out of memory: its sshd kept the link up and the command never returned. The stub's
  # sleep is that hang; the deadline is what ends it.
  stub_bin ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"; exec sleep 5'
  export FLEET_SSH_DEADLINE=1 FLEET_SSH_WEDGED_DIR="$BATS_TEST_TMPDIR/wedged"
  SECONDS=0
  run -255 fleet-host-run hp-victus fleet-dispatch record --here
  [ "$SECONDS" -lt 5 ]
  assert_output --partial 'kb@192.0.2.30 did not finish in 1s'
  assert_equal "$(grep -c '^ssh ' "$NOTES_FIXTURE/calls.log")" 1
  run -255 fleet-host-run hp-victus true
  assert_output --partial 'skipped: a call to it ran past 1s earlier in this run'
  assert_equal "$(grep -c '^ssh ' "$NOTES_FIXTURE/calls.log")" 1
}

@test "under a deadline a worker's own exit, its own timeout's 124 included, comes back as it was and marks nothing" {
  export FLEET_SSH_DEADLINE=30 FLEET_SSH_WEDGED_DIR="$BATS_TEST_TMPDIR/wedged"
  echo 124 > "$NOTES_FIXTURE/ssh.rc"
  run -124 fleet-host-run hp-victus timeout 20 true
  echo 0 > "$NOTES_FIXTURE/ssh.rc"
  run fleet-host-run hp-victus true
  assert_success
  [ ! -e "$FLEET_SSH_WEDGED_DIR/kb@192.0.2.30" ]
}

@test "an interactive call never gets the deadline, and a call with none set runs ssh bare" {
  stub_bin timeout 'echo "local-timeout $*" >> "$NOTES_FIXTURE/calls.log"; exit 99'
  FLEET_SSH_DEADLINE=1 FLEET_SSH_TTY=1 run fleet-host-run hp-victus tmux attach </dev/null   # the stub reads stdin to its end
  assert_success
  run fleet-host-run hp-victus true
  assert_success
  assert_not_called local-timeout
  assert_equal "$(grep -c '^ssh ' "$NOTES_FIXTURE/calls.log")" 2
  FLEET_SSH_DEADLINE=1 run fleet-host-run hp-victus true
  assert_failure 99
}

@test "a worker whose login shell is zsh, sh or bash reads every argument back literally, a leading = included" {
  # razer-laptop's login shell is zsh, where a bare =word is the path of a command: printf %q left
  # `has-session -t =<name>` bare, it exited 1 there, and reap read every session on it as gone.
  # This ssh runs the command line it was handed in $LOGIN_SH, as sshd does in the login shell.
  printf '#!/usr/bin/env bash\nexec "$LOGIN_SH" -c "${*: -1}"\n' > "$SANDBOX/bin/ssh"
  chmod +x "$SANDBOX/bin/ssh"
  local sh
  for sh in zsh bash sh; do
    command -v "$sh" >/dev/null || continue
    LOGIN_SH=$sh run fleet-host-run hp-victus printf '[%s]' '=dotfiles-agent-19' "it's" '~/x' '*' 'a b' '$HOME'
    assert_success
    assert_output "[=dotfiles-agent-19][it's][~/x][*][a b][\$HOME]"
  done
}

@test "a worker agent-queue call inherits session and item identity literally in each login shell" {
  stub_bin ssh 'exec env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM "$LOGIN_SH" -c "${*: -2}"'
  mkdir -p "$SANDBOX/remote"
  printf '#!/bin/sh\nprintf "[%%s][%%s]" "$CLAUDE_CODE_SESSION_ID" "$AGENT_QUEUE_ITEM"\n' > "$SANDBOX/remote/agent-queue"
  chmod +x "$SANDBOX/remote/agent-queue"
  export CLAUDE_CODE_SESSION_ID="session's identity"
  export AGENT_QUEUE_ITEM='item; $(exit 91) *'
  local sh
  for sh in zsh bash sh; do
    command -v "$sh" >/dev/null || continue
    LOGIN_SH=$sh run fleet-host-run hp-victus "$SANDBOX/remote/agent-queue" show x
    assert_success
    assert_output "[$CLAUDE_CODE_SESSION_ID][$AGENT_QUEUE_ITEM]"
  done
}

@test "agent-queue or kblab behind another first word keeps the caller's session, on a worker and here (ar-11225)" {
  stub_bin ssh 'exec env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM sh -c "${*: -2}"'
  export FLEET_HOST=razer-laptop CLAUDE_CODE_SESSION_ID=caller-session AGENT_QUEUE_ITEM=caller-item
  mkdir -p "$HOME/.local/bin"
  local tool host
  for tool in agent-queue kblab; do
    printf '#!/bin/sh\necho "[$CLAUDE_CODE_SESSION_ID][$AGENT_QUEUE_ITEM] $*"\n' > "$HOME/.local/bin/$tool"
    chmod +x "$HOME/.local/bin/$tool"
  done
  for host in hp-victus razer-laptop; do   # over ssh (host_ssh.rs ssh_argv), then this machine (here_argv)
    run fleet-host-run "$host" kblab item drop x
    assert_output '[caller-session][caller-item] item drop x'
    run fleet-host-run "$host" X=1 agent-queue drop x
    assert_output '[caller-session][caller-item] drop x'
    run fleet-host-run "$host" env X=1 "$HOME/.local/bin/kblab" item drop x
    assert_output '[caller-session][caller-item] item drop x'
    run fleet-host-run "$host" timeout 20 agent-queue drop x
    assert_output '[caller-session][caller-item] drop x'
    run fleet-host-run "$host" bash -c 'cd / && agent-queue drop "$1"' _ x
    assert_output '[caller-session][caller-item] drop x'
    run fleet-host-run "$host" 'X=1; agent-queue drop x'
    assert_output '[caller-session][caller-item] drop x'
    # NEGATIVE CONTROL: a longer name that holds one is another program, and gets no item.
    run fleet-host-run "$host" sh -c 'echo "[${CLAUDE_CODE_SESSION_ID:-}][${AGENT_QUEUE_ITEM:-}]"' dotfiles-agent-queue-x kblab-menu
    assert_output '[caller-session][]'
  done
}

@test "a worker command that names no queue tool gets the caller's session but never its item" {
  stub_bin ssh 'exec env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM sh -c "${*: -2}"'
  export CLAUDE_CODE_SESSION_ID=caller-session AGENT_QUEUE_ITEM=caller-item
  run fleet-host-run hp-victus sh -c 'printf "[%s][%s]" "${CLAUDE_CODE_SESSION_ID:-}" "${AGENT_QUEUE_ITEM:-}"'
  assert_success
  assert_output "[caller-session][]"
}

@test "an agent's script file, bash -s on stdin and agent-land reach agent-queue unnamed and record the agent, on a worker and here (ar-11256)" {
  stub_bin ssh 'exec env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM sh -c "${*: -2}"'
  export FLEET_HOST=razer-laptop CLAUDE_CODE_SESSION_ID=caller-session AGENT_QUEUE_ITEM=caller-item
  local aq="$REPO_ROOT/.local/bin/agent-queue" host slug
  # No word of any call below names agent-queue or kblab: each reaches it from inside.
  printf '#!/bin/sh\nexec "%s" add --running --project game --slug "$1" "Probe $1"\n' "$aq" > "$SANDBOX/probe.sh"
  printf '#!/bin/sh\nexec "%s" add --running --project game --slug "$2" "Probe $2"\n' "$aq" > "$SANDBOX/bin/agent-land"
  chmod +x "$SANDBOX/bin/agent-land"
  for host in hp-victus razer-laptop; do   # over ssh (host_ssh.rs ssh_argv), then this machine (here_argv)
    run fleet-host-run "$host" sh "$SANDBOX/probe.sh" "file-$host"
    assert_success
    printf '"%s" add --running --project game --slug "stdin-%s" "Probe stdin"\n' "$aq" "$host" > "$SANDBOX/stdin.sh"
    FLEET_SSH_STDIN=1 run fleet-host-run "$host" bash -s < "$SANDBOX/stdin.sh"
    assert_success
    run fleet-host-run "$host" agent-land 7 "land-$host"
    assert_success
    for slug in "file-$host" "stdin-$host" "land-$host"; do
      run "$aq" show "$slug"
      assert_success
      assert_line 'from: session'
    done
  done
  # NEGATIVE CONTROL: the same call from a caller with no session records the human.
  unset CLAUDE_CODE_SESSION_ID AGENT_QUEUE_ITEM
  run fleet-host-run hp-victus sh "$SANDBOX/probe.sh" file-none
  assert_success
  run "$aq" show file-none
  refute_line 'from: session'
}

@test "remote running queue records belong to the caller with either identity variable" {
  stub_bin ssh 'exec env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM sh -c "${*: -2}"'
  local identity slug
  for identity in CLAUDE_CODE_SESSION_ID AGENT_QUEUE_ITEM; do
    slug=remote-session
    [ "$identity" != AGENT_QUEUE_ITEM ] || slug=remote-item
    export "$identity=remote-owner"
    run fleet-host-run hp-victus "$REPO_ROOT/.local/bin/agent-queue" add --running --project game --slug "$slug" 'Fix the remote probe'
    assert_success
    run "$REPO_ROOT/.local/bin/agent-queue" show "$slug"
    assert_success
    if [ "$identity" = CLAUDE_CODE_SESSION_ID ]; then
      assert_line 'from: session'
    else
      assert_line 'from: item:remote-owner'
    fi
    run "$REPO_ROOT/.local/bin/agent-queue" drop "$slug" --why "Probe complete"
    assert_success
    unset "$identity"
  done
}

@test "settings on a worker refuses a who: human key to an agent session and names the caller's item, from a script too (ar-13591)" {
  # The far side: only what the wrapper's words carry, none of the caller's own variables.
  eval "$(agent-core settings shell)"
  local v far=exec\ env k=pace.RESERVE_PCT
  for v in $SETTINGS_AGENT_ENV; do far+=" -u $v"; done
  stub_bin ssh "$far"' sh -c "${*: -2}"'
  export SETTINGS_OVERRIDES="$SANDBOX/overrides"
  local st="$REPO_ROOT/.local/bin/settings"
  printf '%s set %s 30\n' "$st" "$k" > "$SANDBOX/set.sh"

  AGENT_QUEUE_ITEM=caller-item CLAUDE_CODE_SESSION_ID=s1 run fleet-host-run hp-victus "$st" set $k 30
  assert_failure 1
  assert_output --partial "$k is who: human, and this is an agent session (AGENT_SSH_CALLER=caller-item)"
  # a script file names no tool
  AGENT_QUEUE_ITEM=caller-item run fleet-host-run hp-victus bash "$SANDBOX/set.sh"
  assert_failure 1
  assert_output --partial "(AGENT_SSH_CALLER=caller-item)"
  # this machine as the worker: the wrapper drops the item there, never the name
  FLEET_HOST=hp-victus AGENT_QUEUE_ITEM=caller-item run fleet-host-run hp-victus "$st" set $k 30
  assert_failure 1
  assert_output --partial "(AGENT_SSH_CALLER=caller-item)"
  # an agent CLI with no session id or item
  CODEX_THREAD_ID=thread-1 run fleet-host-run hp-victus "$st" set $k 30
  assert_failure 1
  assert_output --partial "(AGENT_SSH_CALLER=thread-1)"
  [ ! -s "$SETTINGS_OVERRIDES" ]
  # NEGATIVE CONTROL: a bare ssh carries no name, the limit settings.md states
  AGENT_QUEUE_ITEM=caller-item run ssh hp-victus env "$st set $k 30"
  refute_output --partial AGENT_SSH_CALLER
}

@test "a worker command gets a UTF-8 LANG when the worker's ssh shell set none, and keeps one it set" {
  # A tmux client with no UTF-8 locale prints a -F format's tabs as `_`: agent-panel on razer-laptop
  # then parsed no pane, and worker-panel.json listed none of its 8 sessions (2026-11-18).
  printf '#!/usr/bin/env bash\nexec env -u LANG -u LC_ALL -u LC_CTYPE ${WORKER_LANG:+LANG="$WORKER_LANG"} sh -c "${*: -2}"\n' > "$SANDBOX/bin/ssh"
  chmod +x "$SANDBOX/bin/ssh"
  run fleet-host-run hp-victus sh -c 'printf "%s\n" "$LANG"'
  assert_success
  assert_output 'C.UTF-8'
  WORKER_LANG=en_US.UTF-8 run fleet-host-run hp-victus sh -c 'printf "%s\n" "$LANG"'
  assert_output 'en_US.UTF-8'
}

@test "a host's own vars win over a group's, even one listed after it; that group's other vars still apply" {
  cat >> "$FLEET_INVENTORY" <<'EOF'
    later:
      vars:
        fleet_place: false
        agent_cpus: 0-3
      hosts:
        hp-victus:
EOF
  assert_equal "$(fleet_host hp-victus | jq -r '"\(.place) \(.agent_cpus)"')" 'true 0-3'
}

@test "a container worker is dialed at fleet_ssh_user and fleet_ssh_port, not the box Ansible manages" {
  cat >> "$FLEET_INVENTORY" <<'EOF'
        fleet-worker-1:
          ansible_host: i-0abc
          ansible_user: ubuntu
          fleet_ssh_host: fleet-worker-1
          fleet_ssh_user: kblack0610
          fleet_ssh_port: 2223
EOF
  assert_equal "$(fleet_host fleet-worker-1 | jq -r '"\(.dest) \(.port)"')" 'kblack0610@fleet-worker-1 2223'
  fleet-host-run fleet-worker-1 true </dev/null
  assert_called '-p 2223 kblack0610@fleet-worker-1 '
  # negative control: without the two, it is Ansible's user and port.
  assert_equal "$(fleet_host hp-victus | jq -r '"\(.dest) \(.port)"')" 'kb@192.0.2.30 2222'
}

@test "cancel closes a worker's session on that worker, never one here; a requeue forgets the host" {
  local q="$REPO_ROOT/.local/bin/agent-queue"
  stub_bin tmux-close-here 'echo "here $*" >> "$NOTES_FIXTURE/calls.log"'
  export TMUX_CLOSE="$SANDBOX/bin/tmux-close-here"
  "$q" add --project game --slug fix-menu "Fix the menu" >/dev/null
  "$q" set fix-menu session=lab:agent-1 origin=run host=hp-victus >/dev/null
  "$q" move fix-menu running >/dev/null
  run "$q" drop fix-menu
  assert_success
  assert_called '-p 2222 kb@192.0.2.30 PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env '\''tmux-close'\'' '\''-L'\'' '\''lab'\'' '\''session'\'' '\''agent-1'\'''
  assert_not_called 'here -L'
  # an item with no host: ran on an unknown machine, so nothing closes (ar-13004).
  "$q" add --project game --slug fix-nohost "No host" >/dev/null
  "$q" set fix-nohost session=lab:agent-4 origin=run >/dev/null
  "$q" move fix-nohost running >/dev/null
  run "$q" drop fix-nohost
  assert_success
  assert_output --partial "the item records no host:"
  assert_not_called 'here -L'
  # negative control: the same item recorded on this machine (setup's FLEET_HOST) closes here.
  "$q" add --project game --slug fix-hud "Fix the hud" >/dev/null
  "$q" set fix-hud session=lab:agent-2 origin=run host=workstation >/dev/null
  "$q" move fix-hud running >/dev/null
  run "$q" drop fix-hud
  assert_called 'here -L lab session agent-2'
  "$q" add --project game --slug fix-map "Fix the map" >/dev/null
  "$q" set fix-map session=lab:agent-3 origin=run host=hp-victus >/dev/null
  "$q" move fix-map running >/dev/null
  "$q" move fix-map queued >/dev/null
  run grep -h '^host:' "$AGENT_QUEUE_DIR"/queued/*-fix-map.md
  assert_failure
}

@test "a roster fetched within ROSTER_FRESH_SECS (hosts.rs) is read as it is, with no fetch" {
  home_config_fixture
  roster_lists old-worker
  git -C "$HC" fetch -q forgejo
  touch "$(agent-core hosts stamp "$HC")"
  roster_lists new-worker   # on the forge, not yet fetched
  local before; before=$(git -C "$HC" rev-parse forgejo/master)
  assert_equal "$(agent-core hosts list | jq -r .name)" old-worker
  assert_equal "$(git -C "$HC" rev-parse forgejo/master)" "$before"
}

@test "a machine back from being off reads the roster the forge has now, not the one it last fetched" {
  home_config_fixture
  roster_lists old-worker
  run agent-core hosts fetch
  assert_success
  roster_lists new-worker   # merged on the forge while this machine was off
  touch -d "@$(($(date +%s) - 900 - 1))" "$(agent-core hosts stamp "$HC")"   # past hosts.rs ROSTER_FRESH_SECS
  assert_equal "$(agent-core hosts list | jq -r .name)" new-worker
}

@test "a stale roster whose fetch fails is read as it is, and fetched again only after the retry window" {
  home_config_fixture
  git -C "$HC" remote set-url forgejo "$SANDBOX/gone.git"
  run --separate-stderr agent-core hosts list
  assert_success
  assert_output ''
  assert_equal "$stderr" "fleet-hosts: fetching forgejo/master in $HC failed, so the roster is as last fetched"
  run --separate-stderr agent-core hosts list
  assert_success
  assert_equal "$stderr" ''
  git -C "$HC" remote set-url forgejo "$SANDBOX/up.git"
  touch -d "@$(($(date +%s) - 60))" "$(agent-core hosts stamp "$HC").failed"   # the retry window (hosts.rs ROSTER_RETRY_SECS) has passed
  assert_equal "$(fleet_host razer-laptop | jq -r .dest)" 192.0.2.26
}

@test "wt new --host opens the session on the worker, detached, with the launch command, and prints its name" {
  printf 'fetching\ngame-agent-3\n' > "$NOTES_FIXTURE/ssh.out"
  WT_NEW_CMD='claude --model opus' run "$REPO_ROOT/.local/bin/wt" new --host hp-victus --server lab --detach -c /abs/game
  assert_success
  assert_output 'game-agent-3'
  assert_called "exec env 'WT_NEW_CMD=claude --model opus' 'wt' 'new' '--detach' '-c' '/abs/game' '--server' 'lab'  <<none"
  # A worker cuts a stacked validate item from the PR head too, so the pin rides the ssh call (ar-11821).
  WT_NEW_CMD= run "$REPO_ROOT/.local/bin/wt" new --host hp-victus --base abc -c /abs/game
  assert_success
  assert_called "exec env 'WT_NEW_CMD=' 'wt' 'new' '--detach' '-c' '/abs/game' '--base' 'abc'  <<none"
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  run "$REPO_ROOT/.local/bin/wt" new --host hp-victus -c /abs/game
  assert_failure
  assert_output --partial 'could not open a session on hp-victus'
}

# home_config_fixture: a forge (bare repo) whose master holds a roster with razer-laptop placed, and
# a checkout ($HC) cloned before that commit, so its tree and remote-tracking ref both lag.
home_config_fixture() {
  HC="$SANDBOX/home-config"
  local up="$SANDBOX/up.git" pusher="$SANDBOX/pusher" g=(-c user.name=t -c user.email=t@t)
  git init -q --bare -b master "$up"
  git init -q -b master "$pusher"
  git -C "$pusher" remote add forgejo "$up"
  mkdir -p "$pusher/ansible"
  printf 'all:\n  children:\n    fleet_workers:\n      hosts: {}\n' > "$pusher/ansible/inventory.yml"
  git -C "$pusher" add ansible
  git -C "$pusher" "${g[@]}" commit -qm one
  git -C "$pusher" push -q forgejo master
  git clone -q -o forgejo "$up" "$HC"
  # As home-config's: origin is a mirror, and origin/HEAD points at the forge's master.
  git -C "$HC" symbolic-ref refs/remotes/origin/HEAD refs/remotes/forgejo/master
  printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n        razer-laptop:\n          ansible_host: 192.0.2.26\n          fleet_place: true\n' > "$pusher/ansible/inventory.yml"
  git -C "$pusher" "${g[@]}" commit -qam two
  git -C "$pusher" push -q forgejo master
  unset FLEET_INVENTORY
  printf '{"paths": {"%s": "home-config"}}\n' "$HC" > "$SANDBOX/project-map.json"
  export HC AGENT_QUEUE_PROJECT_MAP="$SANDBOX/project-map.json"
}

# roster_lists <worker>: push a roster to the fixture's forge that lists that one worker.
roster_lists() {
  printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n        %s: {}\n' "$1" > "$SANDBOX/pusher/ansible/inventory.yml"
  git -C "$SANDBOX/pusher" -c user.name=t -c user.email=t@t commit -qam "roster $1"
  git -C "$SANDBOX/pusher" push -q forgejo master
}

@test "the roster is home-config's mainline as last fetched, never its working tree, whatever branch it is on" {
  home_config_fixture
  git -C "$HC" checkout -q -b feature
  touch "$(agent-core hosts stamp "$HC")"   # fetched just now, so the read does not fetch
  run agent-core hosts list
  assert_success
  assert_output ''
  run agent-core hosts fetch
  assert_success
  assert_equal "$(fleet_host razer-laptop | jq -r '"\(.dest) \(.place)"')" '192.0.2.26 true'
  assert_equal "$(agent-core hosts inventory)" "$HC forgejo/master:ansible/inventory.yml"
  grep -q 'hosts: {}' "$HC/ansible/inventory.yml"
}

@test "a checkout with no default branch on a remote, or a fetch that fails, is said on stderr; no roster comes from the tree" {
  home_config_fixture
  git -C "$HC" remote set-url forgejo "$SANDBOX/gone.git"
  run --separate-stderr agent-core hosts fetch
  assert_failure 1
  assert_equal "$stderr" "fleet-hosts: fetching forgejo/master in $HC failed, so the roster is as last fetched"
  git -C "$HC" symbolic-ref --delete refs/remotes/origin/HEAD
  run --separate-stderr agent-core hosts list
  assert_success
  assert_output ''
  assert_equal "$stderr" "fleet-hosts: $HC has no default branch on a remote, so the fleet roster reads as empty"
}

@test "a Forgejo-canonical checkout with no origin reads the roster from the remote it lands on" {
  home_config_fixture
  git -C "$HC" fetch -q forgejo
  git -C "$HC" symbolic-ref --delete refs/remotes/origin/HEAD
  mkdir -p "$HC/.forgejo/workflows" && touch "$HC/.forgejo/workflows/mirror-to-github.yaml"
  git -C "$HC" remote set-url forgejo https://forge.test/o/home-config.git
  export SO_FORGEJO_HOSTS=forge.test FORGE_STATE_DIR="$SANDBOX/forge-state"
  touch "$(agent-core hosts stamp "$HC")"   # fetched just now, so the read does not fetch
  assert_equal "$(agent-core hosts inventory)" "$HC forgejo/master:ansible/inventory.yml"
  assert_equal "$(fleet_host razer-laptop | jq -r .dest)" '192.0.2.26'
}

@test "fleet-host-run runs one command on a worker through the one ssh path and exits with its code" {
  run fleet-host-run hp-victus
  assert_failure 2
  assert_output --partial 'usage: fleet-host-run'
  echo hi > "$NOTES_FIXTURE/ssh.out"
  run fleet-host-run hp-victus agent-panel send --pane 'lab/%3' -- 'a; b'
  assert_success
  assert_output hi
  assert_called "'agent-panel' 'send' '--pane' 'lab/%3' '--' 'a; b'"
  run fleet-host-run nobody true
  assert_failure 255
}

@test "fleet-host-run with one shell-string arg containing = runs it as a command and never prints the worker env (ar-9969)" {
  stub_bin ssh 'exec env WORKER_SECRET=top-secret-token sh -c "${*: -2}"'
  run fleet-host-run hp-victus 'x=ok; echo "res=$x"'
  assert_success
  assert_output 'res=ok'

  run fleet-host-run hp-victus 'echo a=b'
  assert_success
  assert_output 'a=b'

  # Same on this machine (here_argv).
  FLEET_HOST=hp-victus WORKER_SECRET=top-secret-token run fleet-host-run hp-victus 'x=here; echo "res=$x"'
  assert_success
  assert_output 'res=here'

  # Calls with only NAME=VALUE args or an env flag are refused instead of printing env.
  run fleet-host-run hp-victus A=1 B=2
  assert_failure 2
  refute_output --partial 'WORKER_SECRET'
  run fleet-host-run hp-victus --
  assert_failure 2
  refute_output --partial 'WORKER_SECRET'
  run fleet-host-run hp-victus A=1
  assert_failure 2
  refute_output --partial 'WORKER_SECRET'

  # NAME=VALUE words before a real command still pass through as env assignments.
  run fleet-host-run hp-victus GREETING=hi sh -c 'echo "$GREETING"'
  assert_success
  assert_output 'hi'
}

@test "agent-core hosts ssh-why names a refused login, an unknown host key or an unresolved address with rc 0, and a host down, slow or off the roster with rc 1" {
  # A refused login with no ssh-agent (ssh-add -l rc 2) or an empty one (rc 1) names the agent first, which a
  # passphrase-protected key needs (ar-10105); with a key in the agent (rc 0) it says to authorize the key.
  stub_bin ssh-add 'exit 2'
  run agent-core hosts ssh-why hp-victus 'kb@192.0.2.30: Permission denied (publickey,password).'
  assert_success
  assert_output "hp-victus refuses this machine's ssh login, and this shell reaches no ssh-agent (SSH_AUTH_SOCK), so a passphrase-protected key cannot sign; an unprotected key needs authorizing there: home-config authorized_keys_extra"
  stub_bin ssh-add 'exit 1'
  run agent-core hosts ssh-why hp-victus 'kb@192.0.2.30: Permission denied (publickey,password).'
  assert_success
  assert_output "hp-victus refuses this machine's ssh login, and this shell's ssh-agent holds no key (ssh-add), so a passphrase-protected key cannot sign; an unprotected key needs authorizing there: home-config authorized_keys_extra"
  stub_bin ssh-add 'exit 0'
  run agent-core hosts ssh-why hp-victus 'kb@192.0.2.30: Permission denied (publickey,password).'
  assert_success
  assert_output "hp-victus refuses this machine's ssh login (authorize this machine's key there: home-config authorized_keys_extra)"
  run agent-core hosts ssh-why hp-victus 'Host key verification failed.'
  assert_success
  assert_output "hp-victus's ssh host key is not the one this machine knows (home-config docs/host-access.md)"
  # A house-only name a lease home off the house cannot resolve is that home's fault, not the worker's (ctl-hel1, 2026-12-17).
  run agent-core hosts ssh-why cachyos-x8664-main 'ssh: Could not resolve hostname pc-home-cachy-main.lan: Name or service not known'
  assert_success
  assert_output "cachyos-x8664-main's roster address does not resolve on this machine (give it one every lease home resolves, its tailnet name: home-config fleet_ssh_host)"
  # A resolver blip is no roster fault: the same name may resolve on the next pass.
  run agent-core hosts ssh-why cachyos-x8664-main 'ssh: Could not resolve hostname pc-home-cachy-main.lan: Temporary failure in name resolution'
  assert_failure 1
  assert_output 'cachyos-x8664-main did not answer ssh'
  run agent-core hosts ssh-why hp-victus 'fleet-hosts: kb@192.0.2.30 did not finish in 1s'
  assert_failure 1
  assert_output 'hp-victus did not finish within the ssh deadline (FLEET_SSH_DEADLINE)'
  run agent-core hosts ssh-why hp-victus 'fleet-hosts: hp-victus skipped: a call to it ran past 1s earlier in this run'
  assert_failure 1
  assert_output --partial 'did not finish within the ssh deadline'
  # The remote command's own "ran past" or "did not finish in" text is no ssh deadline: only fleet-hosts' line is.
  run agent-core hosts ssh-why hp-victus 'step 3 ran past its budget; build did not finish in 60s'
  assert_failure 1
  assert_output 'hp-victus failed over ssh, and no ssh line says why'
  run agent-core hosts ssh-why nobox "fleet-hosts: nobox is not in fleet_workers"
  assert_failure 1
  assert_output "nobox is not on the fleet roster (fleet_workers)"
  # A local file's "Permission denied;" is no login refusal (the negative control).
  run agent-core hosts ssh-why hp-victus 'open ~/.ssh/config: Permission denied; connect to host 192.0.2.30 port 22: Connection timed out'
  assert_failure 1
  assert_output 'hp-victus did not answer ssh'
  # No ssh line: the command it ran may have exited 255 itself, so ssh is not blamed.
  run agent-core hosts ssh-why hp-victus ''
  assert_failure 1
  assert_output 'hp-victus failed over ssh, and no ssh line says why'
}

