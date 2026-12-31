#!/usr/bin/env bats
# fleet-hosts.sh: the fleet worker roster read from the home-config inventory, and the one ssh path
# to a worker. ssh is a stub that logs its arguments; nothing leaves the sandbox.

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
  # shellcheck source=/dev/null
  source "$FLEET_HOSTS_LIB"
}


@test "the roster is the inventory group, with group, host and all.vars merged and ansible_host from another group" {
  run fleet_hosts
  assert_success
  assert_line --index 0 "{\"name\":\"razer-laptop\",\"dest\":\"kb@192.0.2.26\",\"port\":22,\"place\":false,\"repos\":[\"$HOME/.dotfiles\",\"/abs/game\",\"$HOME/big\"],\"first\":[],\"harnesses\":[],\"agent_cpus\":\"\",\"local\":false}"
  assert_equal "$(fleet_host hp-victus | jq -r '"\(.dest) \(.port) \(.place)"')" 'kb@192.0.2.30 2222 true'
  run fleet_host laptop
  assert_failure
}

@test "a cloud worker is reached by fleet_ssh_host, not its ansible_host instance id" {
  sed -i 's/^          fleet_place: true$/&\n          ansible_host: i-0123456789abcdef0\n          fleet_ssh_host: hp-victus.tail.example/' "$FLEET_INVENTORY"
  assert_equal "$(fleet_host hp-victus | jq -r .dest)" 'kb@hp-victus.tail.example'
  assert_equal "$(fleet_host razer-laptop | jq -r .dest)" 'kb@192.0.2.26'
}

@test "a worker's fleet_first is the item classes it takes ahead of the dispatcher; a single class is a one-item list" {
  sed -i 's/^          fleet_place: true$/&\n          fleet_first: [trainee]/' "$FLEET_INVENTORY"
  sed -i 's/^          fleet_max_live: 2 .*$/&\n          fleet_first: trainee/' "$FLEET_INVENTORY"
  assert_equal "$(fleet_host hp-victus | jq -c .first)" '["trainee"]'
  assert_equal "$(fleet_host razer-laptop | jq -c .first)" '["trainee"]'
}

@test "a worker's fleet_harnesses is the headless harnesses it runs besides claude; a single one is a one-item list" {
  sed -i 's/^          fleet_place: true$/&\n          fleet_harnesses: [nim, ocfree]/' "$FLEET_INVENTORY"
  sed -i 's/^          fleet_max_live: 2 .*$/&\n          fleet_harnesses: nim/' "$FLEET_INVENTORY"
  assert_equal "$(fleet_host hp-victus | jq -c .harnesses)" '["nim","ocfree"]'
  assert_equal "$(fleet_host razer-laptop | jq -c .harnesses)" '["nim"]'
}

@test "no inventory or no group is an empty roster, not an error" {
  FLEET_INVENTORY=/nonexistent run fleet_hosts
  assert_success
  assert_output ''
  unset FLEET_HOSTS_JSON
  FLEET_HOSTS_GROUP=none run fleet_hosts
  assert_success
  assert_output ''
}

@test "a project map that names no home-config checkout is a machine with no fleet: nothing on stderr (ar-7882)" {
  unset FLEET_INVENTORY FLEET_HOSTS_JSON
  echo '{"paths": {}}' > "$SANDBOX/project-map.json"
  AGENT_QUEUE_PROJECT_MAP="$SANDBOX/project-map.json" run --separate-stderr fleet_hosts
  assert_success
  assert_output ''
  assert_equal "$stderr" ''
}

@test "with no agent-core on PATH a roster read says how to build it and returns 127" {
  PATH="$SANDBOX/nowhere:/usr/bin:/bin" run -127 --separate-stderr fleet_cap_hosts
  assert_failure 127
  [[ "$stderr" == "fleet-hosts: agent-core is not on PATH; build it: cargo build"* ]]
}

@test "with no agent-core a roster list is not cached as empty, and an ssh failure still reads as a line" {
  unset FLEET_HOSTS_JSON
  PATH="$SANDBOX/nowhere:/usr/bin:/bin" fleet_hosts 2>/dev/null
  [ -z "${FLEET_HOSTS_JSON+x}" ]
  PATH="$SANDBOX/nowhere:/usr/bin:/bin" run -127 --separate-stderr fleet_ssh_why h 'Connection refused'
  assert_failure 127
  assert_output 'h failed over ssh, and with no agent-core here nothing read why'
}

@test "sourced from a shell that is not bash, the library refuses to load and names fleet-host-run (ar-7882)" {
  # dash on the CI runner, zsh (Claude's Bash tool here) where there is no dash.
  local sh; for sh in dash zsh ''; do command -v "$sh" >/dev/null && break; done
  [ -n "$sh" ] || skip "neither dash nor zsh on this runner"
  run --separate-stderr "$sh" -c '. "$1" && echo loaded; type fleet_hosts >/dev/null 2>&1 && echo defined || echo absent' "$sh" "$FLEET_HOSTS_LIB"
  assert_output 'absent'
  [[ "$stderr" == *"fleet-hosts.sh: a bash library, sourced from another shell; run fleet-host-run"* ]]
}

@test "fleet_host_run quotes each argument once, keeps no stdin, and passes the command's exit back" {
  echo 3 > "$NOTES_FIXTURE/ssh.rc"
  run fleet_host_run hp-victus printf '%s\n' 'a b' "it's"
  assert_failure 3
  assert_called "ssh -n -T -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=5 -o ServerAliveCountMax=2 -p 2222 kb@192.0.2.30 PATH=\"\$HOME/.local/bin:\$PATH\" LANG=\"\${LANG:-C.UTF-8}\" exec env 'printf' '%s\\n' 'a b' 'it'\\''s'  <<none"
  run fleet_host_run nowhere true
  assert_failure 255
  assert_output --partial 'nowhere is not in fleet_workers'
}

@test "the roster's peers are every host but this machine; fleet_peers names them" {
  export FLEET_HOST=razer-laptop
  run fleet_peer_rows
  assert_success
  assert_output "$(fleet_host hp-victus)"
  run fleet_peers
  assert_output hp-victus
}

@test "fleet_host_run on this machine runs here, not over ssh: stdin closed, ~/.local/bin first, no queue item for a command that names no queue tool" {
  export FLEET_HOST=razer-laptop CLAUDE_CODE_SESSION_ID=caller-session AGENT_QUEUE_ITEM=caller-item
  mkdir -p "$HOME/.local/bin"
  printf '#!/bin/sh\necho "aq $CLAUDE_CODE_SESSION_ID $AGENT_QUEUE_ITEM"\n' > "$HOME/.local/bin/agent-queue"
  chmod +x "$HOME/.local/bin/agent-queue"
  run fleet_host_run razer-laptop sh -c 'cat; printf "[%s][%s] %s" "${CLAUDE_CODE_SESSION_ID:-}" "${AGENT_QUEUE_ITEM:-}" "${PATH%%:*}"; exit 4' <<<'kept?'
  assert_failure 4
  assert_output "[caller-session][] $HOME/.local/bin"
  run fleet_host_run razer-laptop agent-queue
  assert_success
  assert_output 'aq caller-session caller-item'
  FLEET_SSH_STDIN=1 run fleet_host_run razer-laptop cat <<<'kept'
  assert_output kept
  assert_not_called ssh
}

@test "a call past FLEET_SSH_DEADLINE reads as a host that did not answer, and the run skips that host after it (ar-646)" {
  # hp-victus out of memory: its sshd kept the link up and the command never returned. The stub's
  # sleep is that hang; the deadline is what ends it.
  stub_bin ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"; exec sleep 5'
  export FLEET_SSH_DEADLINE=1 FLEET_SSH_WEDGED_DIR="$BATS_TEST_TMPDIR/wedged"
  SECONDS=0
  run -255 fleet_host_run hp-victus fleet-dispatch record --here
  [ "$SECONDS" -lt 5 ]
  assert_output --partial 'kb@192.0.2.30 did not finish in 1s'
  assert_equal "$(grep -c '^ssh ' "$NOTES_FIXTURE/calls.log")" 1
  run -255 fleet_host_run hp-victus true
  assert_output --partial 'skipped: a call to it ran past 1s earlier in this run'
  assert_equal "$(grep -c '^ssh ' "$NOTES_FIXTURE/calls.log")" 1
}

@test "under a deadline a worker's own exit, its own timeout's 124 included, comes back as it was and marks nothing" {
  export FLEET_SSH_DEADLINE=30 FLEET_SSH_WEDGED_DIR="$BATS_TEST_TMPDIR/wedged"
  echo 124 > "$NOTES_FIXTURE/ssh.rc"
  run -124 fleet_host_run hp-victus timeout 20 true
  echo 0 > "$NOTES_FIXTURE/ssh.rc"
  run fleet_host_run hp-victus true
  assert_success
  [ ! -e "$FLEET_SSH_WEDGED_DIR/kb@192.0.2.30" ]
}

@test "an interactive call never gets the deadline, and a call with none set runs ssh bare" {
  stub_bin timeout 'echo "local-timeout $*" >> "$NOTES_FIXTURE/calls.log"; exit 99'
  FLEET_SSH_DEADLINE=1 FLEET_SSH_TTY=1 run fleet_host_run hp-victus tmux attach </dev/null   # the stub reads stdin to its end
  assert_success
  run fleet_host_run hp-victus true
  assert_success
  assert_not_called local-timeout
  assert_equal "$(grep -c '^ssh ' "$NOTES_FIXTURE/calls.log")" 2
  FLEET_SSH_DEADLINE=1 run fleet_host_run hp-victus true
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
    LOGIN_SH=$sh run fleet_host_run hp-victus printf '[%s]' '=dotfiles-agent-19' "it's" '~/x' '*' 'a b' '$HOME'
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
    LOGIN_SH=$sh run fleet_host_run hp-victus "$SANDBOX/remote/agent-queue" show x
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
    run fleet_host_run "$host" kblab item drop x
    assert_output '[caller-session][caller-item] item drop x'
    run fleet_host_run "$host" X=1 agent-queue drop x
    assert_output '[caller-session][caller-item] drop x'
    run fleet_host_run "$host" env X=1 "$HOME/.local/bin/kblab" item drop x
    assert_output '[caller-session][caller-item] item drop x'
    run fleet_host_run "$host" timeout 20 agent-queue drop x
    assert_output '[caller-session][caller-item] drop x'
    run fleet_host_run "$host" bash -c 'cd / && agent-queue drop "$1"' _ x
    assert_output '[caller-session][caller-item] drop x'
    run fleet_host_run "$host" 'X=1; agent-queue drop x'
    assert_output '[caller-session][caller-item] drop x'
    # NEGATIVE CONTROL: a longer name that holds one is another program, and gets no item.
    run fleet_host_run "$host" sh -c 'echo "[${CLAUDE_CODE_SESSION_ID:-}][${AGENT_QUEUE_ITEM:-}]"' dotfiles-agent-queue-x kblab-menu
    assert_output '[caller-session][]'
  done
}

@test "a worker command that names no queue tool gets the caller's session but never its item" {
  stub_bin ssh 'exec env -u CLAUDE_CODE_SESSION_ID -u AGENT_QUEUE_ITEM sh -c "${*: -2}"'
  export CLAUDE_CODE_SESSION_ID=caller-session AGENT_QUEUE_ITEM=caller-item
  run fleet_host_run hp-victus sh -c 'printf "[%s][%s]" "${CLAUDE_CODE_SESSION_ID:-}" "${AGENT_QUEUE_ITEM:-}"'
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
    run fleet_host_run "$host" sh "$SANDBOX/probe.sh" "file-$host"
    assert_success
    printf '"%s" add --running --project game --slug "stdin-%s" "Probe stdin"\n' "$aq" "$host" > "$SANDBOX/stdin.sh"
    FLEET_SSH_STDIN=1 run fleet_host_run "$host" bash -s < "$SANDBOX/stdin.sh"
    assert_success
    run fleet_host_run "$host" agent-land 7 "land-$host"
    assert_success
    for slug in "file-$host" "stdin-$host" "land-$host"; do
      run "$aq" show "$slug"
      assert_success
      assert_line 'from: session'
    done
  done
  # NEGATIVE CONTROL: the same call from a caller with no session records the human.
  unset CLAUDE_CODE_SESSION_ID AGENT_QUEUE_ITEM
  run fleet_host_run hp-victus sh "$SANDBOX/probe.sh" file-none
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
    run fleet_host_run hp-victus "$REPO_ROOT/.local/bin/agent-queue" add --running --project game --slug "$slug" 'Fix the remote probe'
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

@test "a worker command gets a UTF-8 LANG when the worker's ssh shell set none, and keeps one it set" {
  # A tmux client with no UTF-8 locale prints a -F format's tabs as `_`: agent-panel on razer-laptop
  # then parsed no pane, and worker-panel.json listed none of its 8 sessions (2026-11-18).
  printf '#!/usr/bin/env bash\nexec env -u LANG -u LC_ALL -u LC_CTYPE ${WORKER_LANG:+LANG="$WORKER_LANG"} sh -c "${*: -2}"\n' > "$SANDBOX/bin/ssh"
  chmod +x "$SANDBOX/bin/ssh"
  run fleet_host_run hp-victus sh -c 'printf "%s\n" "$LANG"'
  assert_success
  assert_output 'C.UTF-8'
  WORKER_LANG=en_US.UTF-8 run fleet_host_run hp-victus sh -c 'printf "%s\n" "$LANG"'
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
  fleet_host_run fleet-worker-1 true </dev/null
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
  # negative control: the same item with no host closes here.
  "$q" add --project game --slug fix-hud "Fix the hud" >/dev/null
  "$q" set fix-hud session=lab:agent-2 origin=run >/dev/null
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
  touch "$(_fh_core stamp "$HC")"
  roster_lists new-worker   # on the forge, not yet fetched
  local before; before=$(git -C "$HC" rev-parse forgejo/master)
  assert_equal "$(fleet_hosts | jq -r .name)" old-worker
  assert_equal "$(git -C "$HC" rev-parse forgejo/master)" "$before"
}

@test "a machine back from being off reads the roster the forge has now, not the one it last fetched" {
  home_config_fixture
  roster_lists old-worker
  run fleet_roster_fetch
  assert_success
  roster_lists new-worker   # merged on the forge while this machine was off
  touch -d "@$(($(date +%s) - 900 - 1))" "$(_fh_core stamp "$HC")"   # past hosts.rs ROSTER_FRESH_SECS
  unset FLEET_HOSTS_JSON
  assert_equal "$(fleet_hosts | jq -r .name)" new-worker
}

@test "a stale roster whose fetch fails is read as it is, and fetched again only after the retry window" {
  home_config_fixture
  git -C "$HC" remote set-url forgejo "$SANDBOX/gone.git"
  run --separate-stderr fleet_hosts
  assert_success
  assert_output ''
  assert_equal "$stderr" "fleet-hosts: fetching forgejo/master in $HC failed, so the roster is as last fetched"
  run --separate-stderr fleet_hosts
  assert_success
  assert_equal "$stderr" ''
  git -C "$HC" remote set-url forgejo "$SANDBOX/up.git"
  touch -d "@$(($(date +%s) - 60))" "$(_fh_core stamp "$HC").failed"   # the retry window (hosts.rs ROSTER_RETRY_SECS) has passed
  assert_equal "$(fleet_host razer-laptop | jq -r .dest)" 192.0.2.26
}

@test "wt new --host opens the session on the worker, detached, with the launch command, and prints its name" {
  printf 'fetching\ngame-agent-3\n' > "$NOTES_FIXTURE/ssh.out"
  WT_NEW_CMD='claude --model opus' run "$REPO_ROOT/.local/src/tmux/worktree.sh" new --host hp-victus --server lab --detach -c /abs/game
  assert_success
  assert_output 'game-agent-3'
  assert_called "exec env 'WT_NEW_CMD=claude --model opus' 'wt' 'new' '--detach' '-c' '/abs/game' '--server' 'lab'  <<none"
  # A review stacked on an open PR is cut from its head on the worker, whose own `new` refuses a commit it lacks (ar-12597).
  run "$REPO_ROOT/.local/src/tmux/worktree.sh" new --host hp-victus --base 0123abc -c /abs/game
  assert_success
  assert_called "'wt' 'new' '--detach' '-c' '/abs/game' '--base' '0123abc'"
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  run "$REPO_ROOT/.local/src/tmux/worktree.sh" new --host hp-victus -c /abs/game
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
  unset FLEET_INVENTORY FLEET_HOSTS_JSON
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
  touch "$(_fh_core stamp "$HC")"   # fetched just now, so the read does not fetch
  run fleet_hosts
  assert_success
  assert_output ''
  run fleet_roster_fetch
  assert_success
  assert_equal "$(fleet_host razer-laptop | jq -r '"\(.dest) \(.place)"')" '192.0.2.26 true'
  assert_equal "$(fleet_inventory)" "$HC forgejo/master:ansible/inventory.yml"
  grep -q 'hosts: {}' "$HC/ansible/inventory.yml"
}

@test "a checkout with no default branch on a remote, or a fetch that fails, is said on stderr; no roster comes from the tree" {
  home_config_fixture
  git -C "$HC" remote set-url forgejo "$SANDBOX/gone.git"
  run --separate-stderr fleet_roster_fetch
  assert_failure 1
  assert_equal "$stderr" "fleet-hosts: fetching forgejo/master in $HC failed, so the roster is as last fetched"
  git -C "$HC" symbolic-ref --delete refs/remotes/origin/HEAD
  run --separate-stderr fleet_hosts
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
  touch "$(_fh_core stamp "$HC")"   # fetched just now, so the read does not fetch
  assert_equal "$(fleet_inventory)" "$HC forgejo/master:ansible/inventory.yml"
  assert_equal "$(fleet_host razer-laptop | jq -r .dest)" '192.0.2.26'
}

@test "a worker's panel rows carry the worker and a host@ target; a gap (3) still prints, a down worker (255) prints none" {
  printf '%s\n' '{"target":"lab/dotfiles:1","pane":"lab/%3","session_id":"s1"}' 'not json' > "$NOTES_FIXTURE/ssh.out"
  run fleet_host_panel hp-victus
  assert_success
  assert_output '{"target":"hp-victus@lab/dotfiles:1","pane":"lab/%3","session_id":"s1","host":"hp-victus"}'
  # The worker runs the workstation's fleet-worker-panel.sh, sent as text, never a copy of its own.
  assert_called 'kb@192.0.2.30 PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env '\''timeout'\'' '\''45'\'' '\''bash'\'' '\''-c'\'' '\''# shellcheck shell=bash'
  assert_called "wp_main' 'fleet-worker-panel'  <<none"
  # This machine's FLEET_GATE_LOGS goes with it, so a worker's gate log reads the same files as a local one (ar-7461).
  FLEET_GATE_LOGS='a b' run fleet_host_panel hp-victus
  assert_called "FLEET_GATE_LOGS=a\\ b
wp_main'"
  echo 3 > "$NOTES_FIXTURE/ssh.rc"
  run fleet_host_panel hp-victus
  assert_failure 3
  assert_output --partial '"host":"hp-victus"'
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  run fleet_host_panel hp-victus
  assert_failure 255
  assert_output ''
}

@test "wp_main adds each row's checkout facts where the checkout is: gone, outside git, or branch, dirty, ahead, unpushed (ar-3358)" {
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/origin-repo.sh"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/agent-merge-proof.sh"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/fleet-worker-panel.sh"
  local o="$SANDBOX/origin.git" w="$HOME/.worktrees/r-agent-1" gitc=(git -c user.email=t@t -c user.name=t)
  git init -q --bare "$o"
  git clone -q "$o" "$SANDBOX/r" 2>/dev/null
  "${gitc[@]}" -C "$SANDBOX/r" commit -q --allow-empty -m init
  git -C "$SANDBOX/r" push -q origin HEAD:main 2>/dev/null
  git -C "$SANDBOX/r" fetch -q origin
  git -C "$SANDBOX/r" remote set-head origin main
  git -C "$SANDBOX/r" worktree add -q -b feat/x "$w" origin/main 2>/dev/null
  echo a > "$w/a.txt"; git -C "$w" add a.txt; "${gitc[@]}" -C "$w" commit -q -m a
  echo b > "$w/b.txt"
  row() { printf '{"target":"lab/%s:1","cwd":"%s"}\n' "$1" "$2"; }
  stub_bin agent-panel "cat <<'EOF'
$(row wt "$w")
$(row gone "$SANDBOX/nowhere")
$(row plain "$SANDBOX")
not json
EOF
exit \"\$(cat \"\$NOTES_FIXTURE/panel.rc\" 2>/dev/null || echo 0)\""
  run wp_main
  assert_success
  # Each row's wait (wp_wait, its own test): nothing runs in these checkouts, and the plain row in $SANDBOX holds the worktree.
  local wait0='{"procs":[],"alone":false,"log_min":null}'
  assert_line --index 0 "{\"target\":\"lab/wt:1\",\"cwd\":\"$w\",\"git\":{\"in\":1,\"main\":\"$SANDBOX/r\",\"origin\":\"$o\",\"branch\":\"feat/x\",\"head\":\"$(git -C "$w" rev-parse HEAD)\",\"upstream\":\"main\",\"unpushed\":1,\"ahead\":1,\"based\":true,\"head_at\":$(git -C "$w" log -1 --format=%ct HEAD),\"ahead_paths\":[\"a.txt\"],\"dirty\":[\"b.txt\"]},\"wait\":$wait0}"
  assert_line --index 1 "$(row gone "$SANDBOX/nowhere" | jq -c --argjson w "$wait0" '. + {git: {in: "gone"}, wait: $w}')"
  assert_equal "$(sed -n 3p <<<"$output" | jq -c 'del(.wait)')" "$(row plain "$SANDBOX" | jq -c '. + {git: {in: 0}}')"
  assert_line --index 3 'not json'
  # A credential in an https remote never leaves the worker.
  git -C "$SANDBOX/r" remote set-url origin https://u:tok@example.com/o/r.git
  run wp_git "$w" ''
  assert_output --partial '"origin":"https://example.com/o/r.git"'
  git -C "$SANDBOX/r" remote set-url origin "$o"
  # A read with a gap (3) keeps its rows and its exit; any other failure prints none.
  echo 3 > "$NOTES_FIXTURE/panel.rc"
  run wp_main
  assert_failure 3
  assert_line --index 2 --partial '"git":{"in":0}'
  echo 1 > "$NOTES_FIXTURE/panel.rc"
  run wp_main
  assert_failure 1
  assert_output ''
}

# ar-8353 (why: WP_ROW_SHARDS). Rows s1 and s2 meet on a fifo as their git is read: each open blocks until the
# other side's, so they meet only when two rows are built at once (no sleep; timeout bounds the serial case).
@test "wp_main builds its rows in WP_ROW_SHARDS shards at once, in the panel's order (ar-8353)" {
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/origin-repo.sh"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/agent-merge-proof.sh"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/fleet-worker-panel.sh"
  local i
  for i in 1 2 3 4 5 6; do printf '{"target":"lab/s%s:1","cwd":"%s/s%s"}\n' "$i" "$SANDBOX" "$i"; done > "$SANDBOX/panel.jsonl"
  stub_bin agent-panel "cat '$SANDBOX/panel.jsonl'"
  mkfifo "$SANDBOX/meet"; : > "$SANDBOX/met"
  wp_git() {
    case "$1" in
      */s1) timeout "$MEET_SECS" bash -c 'read -r _ < "$1"' _ "$SANDBOX/meet" && echo met >> "$SANDBOX/met" ;;
      */s2) timeout "$MEET_SECS" bash -c 'echo go > "$1"' _ "$SANDBOX/meet" && echo met >> "$SANDBOX/met" ;;
    esac
    echo '{"in":"gone"}'
  }
  MEET_SECS=20 WP_ROW_SHARDS=3 run wp_main
  assert_success
  assert_equal "$(jq -r .target <<<"$output" | paste -sd' ')" "lab/s1:1 lab/s2:1 lab/s3:1 lab/s4:1 lab/s5:1 lab/s6:1"
  assert_equal "$(jq -c .git <<<"$output" | sort -u)" '{"in":"gone"}'
  assert_equal "$(wc -l < "$SANDBOX/met")" 2
  # The negative control: one shard builds s1 alone, so it never meets s2.
  : > "$SANDBOX/met"
  MEET_SECS=2 WP_ROW_SHARDS=1 run wp_main
  assert_success
  assert_equal "$(jq -r .target <<<"$output" | paste -sd' ')" "lab/s1:1 lab/s2:1 lab/s3:1 lab/s4:1 lab/s5:1 lab/s6:1"
  assert_equal "$(wc -l < "$SANDBOX/met")" 0
}

@test "wp_wait reads a row's live processes where the session runs: its checkout's and its claude's, alone or shared, and the newest gate log (ar-7461)" {
  # 2026-11-29 razer unity-core-playground-agent-10 read STALLED 1.7h while its local gate ran: no process check read a worker.
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/fleet-worker-panel.sh"
  local w="$HOME/.worktrees/r-agent-1" gate snap="$SANDBOX/snap"
  mkdir -p "$w/Logs" "$SANDBOX/away"
  git -C "$w" init -q
  # The gate says it runs through a fifo, so the test reads it after its exec, with no delay or poll.
  printf 'echo up > "$READY"\nsleep 30\n' > "$w/suite.sh"
  mkfifo "$SANDBOX/ready"
  touch -d '-3 min' "$w/Logs/gate.txt"
  (cd "$w" && READY="$SANDBOX/ready" exec -a x bash suite.sh 12) >/dev/null 2>&1 3>&- &
  gate=$!
  assert_equal "$(timeout 10 cat "$SANDBOX/ready")" up
  proc_snapshot "$snap"
  local me='{"target":"lab/a:1","cwd":"'"$w"'"}'
  run wp_wait "$w" 0 lab/a:1 "$me" "$snap"
  assert_success
  assert_equal "$(jq -c '[.alone, .log_min, (.procs[] | select(.[0] == '"$gate"') | .[2])]' <<<"$output")" '[true,3,"x suite.sh 12 "]'
  assert_equal "$(jq -r '.procs[] | select(.[0] == '"$gate"') | .[1] | type' <<<"$output")" number
  # its claude's child counts from any directory; a checkout another row shares, or none, is not alone
  run wp_wait "$SANDBOX/away" "$BASHPID" lab/a:1 "$me" "$snap"
  assert_equal "$(jq -c '[.alone, .log_min, ([.procs[][0]] | index('"$gate"') != null)]' <<<"$output")" '[false,null,true]'
  run wp_wait "$w" 0 lab/a:1 "$me"$'\n''{"target":"lab/b:1","cwd":"'"$w"'/Logs"}' "$snap"
  assert_equal "$(jq -c .alone <<<"$output")" false
  run wp_wait "" 0 lab/a:1 "$me" "$snap"
  assert_output '{"procs":[],"alone":false,"log_min":null}'
  kill "$gate"; wait "$gate" 2>/dev/null || true
}

@test "wp_git reads a clone whose only remote is forgejo as it reads origin (ar-11283)" {
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/origin-repo.sh"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/agent-merge-proof.sh"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/fleet-worker-panel.sh"
  local w="$SANDBOX/r" g=(git -C "$SANDBOX/r" -c user.email=t@t -c user.name=t)
  git init -q --bare "$SANDBOX/fj.git"
  git clone -q -o forgejo "$SANDBOX/fj.git" "$w" 2>/dev/null
  "${g[@]}" commit -q --allow-empty -m init
  "${g[@]}" push -q forgejo HEAD:main 2>/dev/null
  "${g[@]}" checkout -q -b feat/x
  echo a > "$w/a.txt"; "${g[@]}" add a.txt; "${g[@]}" commit -q -m a
  run wp_git "$w" ''
  assert_output --partial "\"origin\":\"$SANDBOX/fj.git\""
  assert_output --partial '"ahead":1,"based":true'
  # NEGATIVE CONTROL: a second remote and no origin name neither
  "${g[@]}" remote add other "$SANDBOX/fj.git"
  run wp_git "$w" ''
  assert_output --partial '"origin":""'
}

@test "wp_git in a submodule: a pin behind origin/master that the superproject pins counts ahead 0 (ar-2445)" {
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/origin-repo.sh"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/agent-merge-proof.sh"
  # shellcheck source=/dev/null
  source "$REPO_ROOT/.local/lib/fleet-worker-panel.sh"
  load '../helpers/submodule'
  local sub="$HOME/.worktrees/sup/module"
  pinned_submodule "$HOME/.worktrees/sup"

  run wp_git "$sub" ''
  assert_success
  assert_equal "$(jq -r .ahead <<<"$output")" 0

  # Negative control: an extra unpinned commit counts ahead
  unpinned_commit "$sub"
  run wp_git "$sub" ''
  assert_success
  assert_equal "$(jq -r .ahead <<<"$output")" 1
}

@test "a session's worker row is the first worker listing it; this machine is never asked, and a down worker is skipped" {
  export FLEET_HOST=razer-laptop
  # hp-victus lists s1; razer-laptop (this machine) would too, but is never asked.
  stub_bin ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"
case "$*" in *192.0.2.30*) [ -f "$NOTES_FIXTURE/hp.down" ] && exit 255; echo "{\"target\":\"lab/d:1\",\"pane\":\"lab/%9\",\"session_id\":\"s1\"}" ;; *) echo "{\"target\":\"lab/r:1\",\"session_id\":\"s1\"}" ;; esac'
  run fleet_panel_row s1
  assert_success
  assert_output '{"target":"hp-victus@lab/d:1","pane":"lab/%9","session_id":"s1","host":"hp-victus"}'
  assert_not_called '192.0.2.26'
  run fleet_panel_row s2
  assert_success
  assert_output ''
  touch "$NOTES_FIXTURE/hp.down"
  run fleet_panel_row s1
  assert_success
  assert_output ''
  run fleet_panel_row ''
  assert_output ''
}

# publish <ttl> [<silent worker>...] -- stdin: rows. The panel document the minute record writes
# (fleet-sessions' pass, collect/remote.rs, hosts.rs panel_doc), where fleet_panel_row reads it.
publish() {
  local f="$XDG_STATE_HOME/fleet/worker-panel.json"
  mkdir -p "${f%/*}"
  jq -cs --arg at "$(date +%s)" --arg ttl "$1" '{at: ($at | tonumber), ttl: ($ttl | tonumber), rows: ., silent: $ARGS.positional}' --args "${@:2}" > "$f"
}

@test "a published snapshot answers fleet_panel_row with no ssh; this machine's rows are skipped" {
  export FLEET_HOST=razer-laptop
  printf '%s\n' '{"target":"razer-laptop@lab/r:1","pane":"lab/%1","session_id":"s1","host":"razer-laptop"}' \
    '{"target":"hp-victus@lab/d:1","pane":"lab/%9","session_id":"s1","host":"hp-victus"}' \
    '{"target":"hp-victus@lab/d:2","pane":"lab/%8","session_id":"s2","host":"hp-victus"}' | publish 180
  run fleet_panel_row s1
  assert_success
  assert_output '{"target":"hp-victus@lab/d:1","pane":"lab/%9","session_id":"s1","host":"hp-victus"}'
  run fleet_panel_row nobody
  assert_success
  assert_output ''
  assert_not_called 'ssh'
}

@test "a worker the snapshot names silent is asked live, so its session is not read as gone" {
  export FLEET_HOST=razer-laptop
  printf '%s\n' '{"target":"razer-laptop@lab/r:1","pane":"lab/%1","session_id":"s1","host":"razer-laptop"}' |
    publish 180 hp-victus
  stub_bin ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"
echo "{\"target\":\"lab/d:1\",\"pane\":\"lab/%9\",\"session_id\":\"s2\"}"'
  run fleet_panel_row s2
  assert_success
  assert_output --partial '"host":"hp-victus"'
  assert_called '192.0.2.30'
  # A session the snapshot lists is answered from it; the silent worker is not asked.
  : > "$NOTES_FIXTURE/calls.log"
  export FLEET_HOST=state
  run fleet_panel_row s1
  assert_output --partial '"host":"razer-laptop"'
  assert_not_called '192.0.2.30'
}

@test "an empty snapshot is a fresh answer: no worker has the session, and none is asked" {
  : | publish 180
  run fleet_panel_row s1
  assert_success
  assert_output ''
  assert_not_called 'ssh'
}

@test "with no snapshot, or one past its ttl, fleet_panel_row asks every peer, not only up to the first that has it" {
  export FLEET_HOST=razer-laptop
  stub_bin ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"
echo "{\"target\":\"lab/d:1\",\"pane\":\"lab/%9\",\"session_id\":\"s1\"}"'
  run fleet_panel_row s1
  assert_success
  assert_output '{"target":"hp-victus@lab/d:1","pane":"lab/%9","session_id":"s1","host":"hp-victus"}'
  assert_called '192.0.2.30'
  # The snapshot is old by its own ttl: the same walk, not its rows.
  : | publish 60
  jq -c '.at -= 61' "$XDG_STATE_HOME/fleet/worker-panel.json" > "$BATS_TEST_TMPDIR/old" && mv "$BATS_TEST_TMPDIR/old" "$XDG_STATE_HOME/fleet/worker-panel.json"
  : > "$NOTES_FIXTURE/calls.log"
  run fleet_panel_row s1
  assert_output --partial '"host":"hp-victus"'
  assert_called '192.0.2.30'
  # Both peers answer at once, and the first in roster order wins.
  export FLEET_HOST=state
  : > "$NOTES_FIXTURE/calls.log"
  run fleet_panel_row s1
  assert_output --partial '"host":"razer-laptop"'
  assert_called '192.0.2.26'
  assert_called '192.0.2.30'
}

@test "fleet-host-panel --row prints the session's worker row, nothing for none, and refuses a flag it does not know" {
  export FLEET_HOST=razer-laptop
  printf '%s\n' '{"target":"hp-victus@lab/d:1","pane":"lab/%9","session_id":"s1","host":"hp-victus"}' | publish 180
  run "$REPO_ROOT/.local/bin/fleet-host-panel" --row s1
  assert_success
  assert_output --partial '"host":"hp-victus"'
  run "$REPO_ROOT/.local/bin/fleet-host-panel" --row nobody
  assert_success
  assert_output ''
  for bad in '--row' '--rows s1' ''; do
    # shellcheck disable=SC2086 # each word is an argument
    run "$REPO_ROOT/.local/bin/fleet-host-panel" $bad
    assert_failure 2
  done
}

@test "fleet-host-run runs one command on a worker through the one ssh path and exits with its code" {
  run "$REPO_ROOT/.local/bin/fleet-host-run" hp-victus
  assert_failure 2
  assert_output --partial 'usage: fleet-host-run'
  echo hi > "$NOTES_FIXTURE/ssh.out"
  run "$REPO_ROOT/.local/bin/fleet-host-run" hp-victus agent-panel send --pane 'lab/%3' -- 'a; b'
  assert_success
  assert_output hi
  assert_called "'agent-panel' 'send' '--pane' 'lab/%3' '--' 'a; b'"
  run "$REPO_ROOT/.local/bin/fleet-host-run" nobody true
  assert_failure 255
}

@test "fleet-host-run with one shell-string arg containing = runs it as a command and never prints the worker env (ar-9969)" {
  stub_bin ssh 'exec env WORKER_SECRET=top-secret-token sh -c "${*: -2}"'
  run "$REPO_ROOT/.local/bin/fleet-host-run" hp-victus 'x=ok; echo "res=$x"'
  assert_success
  assert_output 'res=ok'

  run "$REPO_ROOT/.local/bin/fleet-host-run" hp-victus 'echo a=b'
  assert_success
  assert_output 'a=b'

  # Same on this machine (_fh_here).
  FLEET_HOST=hp-victus WORKER_SECRET=top-secret-token run "$REPO_ROOT/.local/bin/fleet-host-run" hp-victus 'x=here; echo "res=$x"'
  assert_success
  assert_output 'res=here'

  # Calls with only NAME=VALUE args or an env flag are refused instead of printing env.
  run "$REPO_ROOT/.local/bin/fleet-host-run" hp-victus A=1 B=2
  assert_failure 2
  refute_output --partial 'WORKER_SECRET'
  run "$REPO_ROOT/.local/bin/fleet-host-run" hp-victus --
  assert_failure 2
  refute_output --partial 'WORKER_SECRET'
  run "$REPO_ROOT/.local/bin/fleet-host-run" hp-victus A=1
  assert_failure 2
  refute_output --partial 'WORKER_SECRET'

  # NAME=VALUE words before a real command still pass through as env assignments.
  run "$REPO_ROOT/.local/bin/fleet-host-run" hp-victus GREETING=hi sh -c 'echo "$GREETING"'
  assert_success
  assert_output 'hi'
}

@test "fleet_cap_hosts: every host that sets agent_cpus, in any group, worker or not" {
  cat >> "$FLEET_INVENTORY" <<'YAML'
          agent_cpus: 1-7,9-15
    desktops2:
      hosts:
        state:
          agent_cpus: 2-15,18-31
YAML
  run fleet_cap_hosts
  assert_success
  assert_equal "$(jq -r '"\(.name) \(.agent_cpus)"' <<<"$output" | sort | paste -sd, -)" 'hp-victus 1-7,9-15,state 2-15,18-31'
  run fleet_hosts
  assert_equal "$(jq -r 'select(.name == "hp-victus") | .agent_cpus' <<<"$output")" 1-7,9-15
}

@test "fleet_cap_hosts: an inventory with no agent_cpus lists nothing" {
  run fleet_cap_hosts
  assert_success
  assert_output ''
}

@test "fleet_ci_only_hosts: each ci_hosts member that sets no agent_cpus and is no fleet worker, and nothing when the inventory does not read" {
  cat >> "$FLEET_INVENTORY" <<'YAML'
    ci_hosts:
      hosts:
        ms-a2:
          book_cpus: 2-15,18-31
        state:
          agent_cpus: 2-11,18-27
        razer-laptop: {}
YAML
  run fleet_ci_only_hosts
  assert_success
  assert_output ms-a2
  FLEET_INVENTORY=/nonexistent run fleet_ci_only_hosts
  assert_success
  assert_output ''
}

@test "fleet_lease_here is false only when another machine holds the lease (fleet-lease held exit 1), and passes --lease on" {
  local rc
  for rc in 0 1 2; do
    stub_bin fleet-lease "echo \"\$*\" >> \"\$NOTES_FIXTURE/lease.calls\"; echo noise; exit $rc"
    run fleet_lease_here --lease tools
    if [ "$rc" = 1 ]; then assert_failure 1; else assert_success; fi
    assert_output ''
  done
  assert_equal "$(sort -u "$NOTES_FIXTURE/lease.calls")" 'held --lease tools'
  # FLEET_LEASE names the command, as a test's stub does.
  FLEET_LEASE=false run fleet_lease_here
  assert_failure 1
}

@test "fleet_ssh_why names a refused login, an unknown host key or an unresolved address with rc 0, and a host down, slow or off the roster with rc 1" {
  # A refused login with no ssh-agent (ssh-add -l rc 2) or an empty one (rc 1) names the agent first, which a
  # passphrase-protected key needs (ar-10105); with a key in the agent (rc 0) it says to authorize the key.
  stub_bin ssh-add 'exit 2'
  run fleet_ssh_why hp-victus 'kb@192.0.2.30: Permission denied (publickey,password).'
  assert_success
  assert_output "hp-victus refuses this machine's ssh login, and this shell reaches no ssh-agent (SSH_AUTH_SOCK), so a passphrase-protected key cannot sign; an unprotected key needs authorizing there: home-config authorized_keys_extra"
  stub_bin ssh-add 'exit 1'
  run fleet_ssh_why hp-victus 'kb@192.0.2.30: Permission denied (publickey,password).'
  assert_success
  assert_output "hp-victus refuses this machine's ssh login, and this shell's ssh-agent holds no key (ssh-add), so a passphrase-protected key cannot sign; an unprotected key needs authorizing there: home-config authorized_keys_extra"
  stub_bin ssh-add 'exit 0'
  run fleet_ssh_why hp-victus 'kb@192.0.2.30: Permission denied (publickey,password).'
  assert_success
  assert_output "hp-victus refuses this machine's ssh login (authorize this machine's key there: home-config authorized_keys_extra)"
  run fleet_ssh_why hp-victus 'Host key verification failed.'
  assert_success
  assert_output "hp-victus's ssh host key is not the one this machine knows (home-config docs/host-access.md)"
  # A house-only name a lease home off the house cannot resolve is that home's fault, not the worker's (ctl-hel1, 2026-12-17).
  run fleet_ssh_why cachyos-x8664-main 'ssh: Could not resolve hostname pc-home-cachy-main.lan: Name or service not known'
  assert_success
  assert_output "cachyos-x8664-main's roster address does not resolve on this machine (give it one every lease home resolves, its tailnet name: home-config fleet_ssh_host)"
  # A resolver blip is no roster fault: the same name may resolve on the next pass.
  run fleet_ssh_why cachyos-x8664-main 'ssh: Could not resolve hostname pc-home-cachy-main.lan: Temporary failure in name resolution'
  assert_failure 1
  assert_output 'cachyos-x8664-main did not answer ssh'
  run fleet_ssh_why hp-victus 'fleet-hosts: kb@192.0.2.30 did not finish in 1s'
  assert_failure 1
  assert_output 'hp-victus did not finish within the ssh deadline (FLEET_SSH_DEADLINE)'
  run fleet_ssh_why hp-victus 'fleet-hosts: hp-victus skipped: a call to it ran past 1s earlier in this run'
  assert_failure 1
  assert_output --partial 'did not finish within the ssh deadline'
  # The remote command's own "ran past" or "did not finish in" text is no ssh deadline: only fleet-hosts' line is.
  run fleet_ssh_why hp-victus 'step 3 ran past its budget; build did not finish in 60s'
  assert_failure 1
  assert_output 'hp-victus failed over ssh, and no ssh line says why'
  run fleet_ssh_why nobox "fleet-hosts: nobox is not in $FLEET_HOSTS_GROUP"
  assert_failure 1
  assert_output "nobox is not on the fleet roster ($FLEET_HOSTS_GROUP)"
  # A local file's "Permission denied;" is no login refusal (the negative control).
  run fleet_ssh_why hp-victus 'open ~/.ssh/config: Permission denied; connect to host 192.0.2.30 port 22: Connection timed out'
  assert_failure 1
  assert_output 'hp-victus did not answer ssh'
  # No ssh line: the command it ran may have exited 255 itself, so ssh is not blamed.
  run fleet_ssh_why hp-victus ''
  assert_failure 1
  assert_output 'hp-victus failed over ssh, and no ssh line says why'
}

@test "the roster's settings default in Rust: the lib's two copies equal them, and a name Rust has no default for exits 1" {
  for name in FLEET_HOSTS_GROUP FLEET_FETCH_SECS; do
    assert_equal "${!name}" "$(_fh_core default "$name")"
  done
  unset FLEET_CI_HOSTS_GROUP   # what only Rust reads: _fh_core passes none, so the Rust default is what runs
  run _fh_core default FLEET_CI_HOSTS_GROUP
  assert_success
  assert_output --regexp '^[a-z0-9_]+$'
  run _fh_core default FLEET_ROSTER_FRESH_SECS   # a constant in hosts.rs, no setting
  assert_failure 1
  run _fh_core default FLEET_NOT_A_SETTING
  assert_failure 1
  run _fh_core ci-only   # reads the ci group with no FLEET_CI_HOSTS_GROUP set
  assert_success
}
