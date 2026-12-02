#!/usr/bin/env bats
# fleet-node signin / ready / ready claude: the list of what only the human can do on a node, the
# lease check that says what a peer lacks to run every singleton lane, and the sign-in check
# fleet-dispatch's kit runs over ssh. A node that reads ready while it lacks one gets sessions that
# sit at the login prompt, or a lease it cannot serve, so both directions are pinned.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  FLEET_NODE="$REPO_ROOT/.local/bin/fleet-node"
  unset GH_CONFIG_DIR KUBECONFIG CODEX_HOME RBW_PROFILE
  export CLAUDE_ACCT_CONFIG="$REPO_ROOT/.config/claude-acct/accounts"
  export CLAUDE_ACCT_TOKEN_DIR="$SANDBOX/tokens"
  # rbw is locked here, so claude-acct reads the copy `token push` leaves in the token dir.
  printf '#!/bin/sh\nexit 1\n' >"$SANDBOX/bin/rbw" && chmod +x "$SANDBOX/bin/rbw"
  export DOTFILES="$HOME/.dotfiles" DOTFILES_PRIVATE="$HOME/.dotfiles-private" DOTFILES_AUTOPULL_LOCK_SECS=0
  export STORE_SYNC_CONF="$SANDBOX/store.env" FLEET_KUBECONFIG_SCOPED="$SANDBOX/scoped-kubeconfig"
  # No roster unless a test writes one, so this node reads as the workstation, never a fleet worker.
  export FLEET_INVENTORY="$SANDBOX/inventory.yml" FLEET_HOST=node1
  # A fixed load (4.00 over 15 minutes) on 16 cores, so a record's headroom is 12.0 on every run.
  echo '1.00 2.00 4.00 1/100 100' >"$SANDBOX/loadavg"
  export FLEET_LOADAVG="$SANDBOX/loadavg" FLEET_NODE_CORES=16
}

# sign_in_all -> a token for every account, gh, the overlay and codex present.
sign_in_all() {
  local name dir
  mkdir -p "$CLAUDE_ACCT_TOKEN_DIR"
  while read -r name dir; do
    case "$name" in '' | '#'*) continue ;; esac
    printf 'sk-ant-oat01-%s' "$name" >"$CLAUDE_ACCT_TOKEN_DIR/$name"
  done <"$CLAUDE_ACCT_CONFIG"
  mkdir -p "$HOME/.config/gh" "$HOME/.codex"
  git init -q "$HOME/.dotfiles-private" # a real repo: is_repo_root reads an empty .git directory as none
  echo 'github.com: {}' >"$HOME/.config/gh/hosts.yml"
  echo '{}' >"$HOME/.codex/auth.json"
}

# lease_ready_all -> signed in, both store remotes reachable (local bare repos), a scoped kubeconfig
# whose every can-i is yes (unless its args match a word in $SANDBOX/can-i-no), and agent-web with its
# files. kubectl logs each call.
lease_ready_all() {
  sign_in_all
  git init -q --bare "$SANDBOX/origin.git"
  git init -q --bare "$SANDBOX/backup.git"
  printf 'STORE_PRIMARY_URL=%q\nSTORE_BACKUP_URL=%q\n' "$SANDBOX/origin.git" "$SANDBOX/backup.git" >"$STORE_SYNC_CONF"
  echo 'apiVersion: v1' >"$FLEET_KUBECONFIG_SCOPED"
  cat >"$SANDBOX/bin/kubectl" <<EOF
#!/usr/bin/env bash
echo "KUBECONFIG=\$KUBECONFIG \$*" >>"$SANDBOX/kubectl.log"
[ -e "$SANDBOX/kube-down" ] && { echo 'error: the server is unreachable' >&2; exit 1; }
[ -e "$SANDBOX/kube-silent" ] && exit 7
case "\$*" in *"list nodes"*) echo "Warning: resource 'nodes' is not namespace scoped" >&2 ;; esac
for no in \$(cat "$SANDBOX/can-i-no" 2>/dev/null); do case "\$*" in *"\$no"*) echo no; exit 1 ;; esac; done
echo yes
EOF
  mkdir -p "$HOME/.local/bin" "$HOME/.config/agent-web" "$HOME/.config/systemd/user"
  # One can-i per KUBE_NEEDS entry, counted from fleet-node itself.
  N_NEEDS=$(sed -n '/^KUBE_NEEDS=(/,/^)/p' "$FLEET_NODE" | grep -c '^  "')
  printf '#!/bin/sh\nexit 0\n' >"$HOME/.local/bin/agent-web"
  chmod +x "$SANDBOX/bin/kubectl" "$HOME/.local/bin/agent-web"
  echo '{}' >"$HOME/.config/agent-web/oauth.json"
  : >"$HOME/.config/agent-web/env"
  : >"$HOME/.config/systemd/user/agent-web.service"
}

@test "a fresh node lists every sign-in, and both ready checks fail" {
  # An FQDN nodename, so the hint is seen to name the node by its short name.
  printf '#!/bin/sh\n[ "$1" = -n ] && echo node1.example.lan || exec /usr/bin/uname "$@"\n' >"$SANDBOX/bin/uname" && chmod +x "$SANDBOX/bin/uname"
  run "$FLEET_NODE" signin
  assert_failure 1
  assert_output --partial "sign in account main: from a machine with rbw unlocked, claude-acct token push node1"
  refute_output --partial 'node1.example'
  assert_output --partial 'sign in account alt:'
  assert_output --partial 'sign in to GitHub: gh auth login'
  assert_output --partial 'clone the private overlay'
  assert_output --partial 'sign in to codex: codex login'
  # rbw stays on the workstation, so neither check asks a node for it.
  refute_output --partial 'rbw login'
  run "$FLEET_NODE" ready claude
  assert_failure
  assert_output ''
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial 'sign in account main:'
  refute_output --partial 'rbw login'
  assert_output --partial 'no store remotes in'
  assert_output --partial 'agent-web is not installed'
}

@test "a node with every need prints nothing and is ready" {
  lease_ready_all
  run "$FLEET_NODE" signin
  assert_success
  assert_output ''
  run "$FLEET_NODE" ready claude
  assert_success
  run "$FLEET_NODE" ready
  assert_success
  assert_output ''
  # Every can-i went to home-k3s through the scoped kubeconfig, never kubectl's own.
  run grep -c "^KUBECONFIG=$FLEET_KUBECONFIG_SCOPED --context home-k3s .*auth can-i" "$SANDBOX/kubectl.log"
  assert_output "$N_NEEDS"
}

@test "one account with no token is enough to fail ready claude" {
  sign_in_all
  rm "$CLAUDE_ACCT_TOKEN_DIR/alt"
  run "$FLEET_NODE" signin
  assert_failure 1
  assert_output --partial 'sign in account alt:'
  refute_output --partial 'account main'
  run "$FLEET_NODE" ready claude
  assert_failure
}

@test "a token file that is not a token does not count as signed in" {
  sign_in_all
  echo junk >"$CLAUDE_ACCT_TOKEN_DIR/bnb"
  run "$FLEET_NODE" ready claude
  assert_failure
}

@test "ready claude asks only for the accounts; ready asks for every sign-in" {
  lease_ready_all
  rm -rf "$HOME/.config/gh" "$HOME/.codex"
  run "$FLEET_NODE" ready claude
  assert_success
  run "$FLEET_NODE" signin
  assert_failure 1
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial 'sign in to GitHub: gh auth login'
  assert_output --partial 'sign in to codex: codex login'
}

@test "codex is read from CODEX_HOME when it is set" {
  lease_ready_all
  mv "$HOME/.codex" "$HOME/codexhome"
  CODEX_HOME="$HOME/codexhome" run "$FLEET_NODE" signin
  assert_success
}

@test "a fleet worker is asked for codex only when its fleet_harnesses names it" {
  sign_in_all
  rm -r "$HOME/.codex"
  printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n        node1:\n          ansible_host: 192.0.2.5\n          fleet_harnesses: [nim]\n' >"$FLEET_INVENTORY"
  run "$FLEET_NODE" signin
  assert_success
  sed -i 's/\[nim\]/[nim, codex]/' "$FLEET_INVENTORY"
  run "$FLEET_NODE" signin
  assert_failure 1
  assert_output 'sign in to codex: codex login'
}

@test "gh is read from GH_CONFIG_DIR when it is set" {
  sign_in_all
  rm "$HOME/.config/gh/hosts.yml"
  mkdir -p "$HOME/ghc" && echo 'github.com: {}' >"$HOME/ghc/hosts.yml"
  GH_CONFIG_DIR="$HOME/ghc" run "$FLEET_NODE" signin
  assert_success
}

@test "a missing accounts file is not ready" {
  sign_in_all
  CLAUDE_ACCT_CONFIG="$SANDBOX/none" run "$FLEET_NODE" ready claude
  assert_failure
}

@test "a dotfiles checkout behind origin/main is not ready, and names its pull" {
  lease_ready_all
  git init -q --bare "$SANDBOX/dot.git"
  git clone -q "$SANDBOX/dot.git" "$SANDBOX/work" 2>/dev/null
  git -C "$SANDBOX/work" -c user.email=t@t -c user.name=t commit -q --allow-empty -m one
  git -C "$SANDBOX/work" push -q origin HEAD:main
  git clone -q -b main "$SANDBOX/dot.git" "$DOTFILES"
  GIT_COMMITTER_DATE='2026-01-01T00:00:00' git -C "$SANDBOX/work" -c user.email=t@t -c user.name=t commit -q --allow-empty -m two
  git -C "$SANDBOX/work" push -q origin HEAD:main
  run "$FLEET_NODE" ready
  assert_failure 1
  # ready fetched first, so the commit pushed after the clone counts.
  assert_output --partial "$DOTFILES is behind origin/main (1 commit(s)"
  assert_output --partial "dotfiles-autopull --now $DOTFILES"
  git -C "$DOTFILES" merge -q --ff-only origin/main
  run "$FLEET_NODE" ready
  assert_success
}

@test "a fleet-agent image older than its pin's cadence is not ready, and names the pin bump" {
  # An image peer's dotfiles has no .git (the image's snapshot), so its age is how far behind it is.
  lease_ready_all
  mkdir -p "$DOTFILES"
  echo "abc1234 $(date -u -d '12 days ago' +%Y%m%dT%H%M%SZ)" >"$HOME/.fleet-agent-rev"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "$DOTFILES is the fleet-agent image's snapshot of abc1234, built 12d ago"
  assert_output --partial "bump home-config's fleet_agent_image pin"
  # date reads an empty string as today, so a stamp with no build time must not read fresh.
  echo "abc1234" >"$HOME/.fleet-agent-rev"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "cannot read the fleet-agent image's build time"
  echo "abc1234 $(date -u -d '2 days ago' +%Y%m%dT%H%M%SZ)" >"$HOME/.fleet-agent-rev"
  run "$FLEET_NODE" ready
  assert_success
}

# A bare origin with main and a pushed agent branch one commit past it.
dot_origin() {
  git init -q --bare "$SANDBOX/dot.git"
  git clone -q "$SANDBOX/dot.git" "$SANDBOX/work" 2>/dev/null
  git -C "$SANDBOX/work" -c user.email=t@t -c user.name=t commit -q --allow-empty -m one
  git -C "$SANDBOX/work" push -q origin HEAD:main
  git -C "$SANDBOX/work" -c user.email=t@t -c user.name=t commit -q --allow-empty -m two
  git -C "$SANDBOX/work" push -q origin HEAD:agent-1
}

@test "a shallow one-branch dotfiles clone is not ready, and the commands it names make it ready" {
  # ar-5157: razer-laptop's --depth 1 clone fetched only main, so every pushed agent branch had no
  # remote-tracking ref and the shepherd's takeover read it as unpushed.
  lease_ready_all
  dot_origin
  git clone -q --depth 1 -b main "file://$SANDBOX/dot.git" "$DOTFILES"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_line --partial "$DOTFILES fetches only some branches, so a pushed agent branch reads as unpushed: "
  assert_line --partial "$DOTFILES is a shallow clone, so history stops at its graft: "
  assert_equal "${#lines[@]}" 2
  local line
  for line in "${lines[@]}"; do bash -c "${line#*: }"; done
  run git -C "$DOTFILES" branch -r --contains origin/agent-1
  assert_output --partial 'origin/agent-1'
  run "$FLEET_NODE" ready
  assert_success
  assert_output ''
}

@test "a full clone that fetches only main names the fetch, not a shallow history" {
  lease_ready_all
  dot_origin
  git clone -q --single-branch -b main "$SANDBOX/dot.git" "$DOTFILES"
  local q
  q=$(printf %q "$DOTFILES") # the sandbox path has a space, so the printed commands quote it
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output "$DOTFILES fetches only some branches, so a pushed agent branch reads as unpushed: git -C $q remote set-branches --add origin '*' && git -C $q fetch origin"
}

@test "a store remote it cannot reach is not ready, the other still counts" {
  lease_ready_all
  printf 'STORE_PRIMARY_URL=%q\nSTORE_BACKUP_URL=%q\n' "$SANDBOX/origin.git" "$SANDBOX/gone.git" >"$STORE_SYNC_CONF"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "cannot reach the backup store remote ($SANDBOX/gone.git)"
  refute_output --partial 'origin store remote'
}

@test "a home-k3s call the kubeconfig may not make is named with its lane" {
  lease_ready_all
  echo 'deployments' >"$SANDBOX/can-i-no"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "may not get deployments -n binks-api: release-state reads what is deployed"
  refute_output --partial 'list nodes'
  refute_output --partial 'Warning'
}

@test "a cluster it cannot ask is one line, not one per call" {
  lease_ready_all
  touch "$SANDBOX/kube-down"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output "cannot ask home-k3s with the kubeconfig at $FLEET_KUBECONFIG_SCOPED: error: the server is unreachable"
}

@test "a kubectl that answers nothing says so with its exit code" {
  lease_ready_all
  touch "$SANDBOX/kube-silent"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output "cannot ask home-k3s with the kubeconfig at $FLEET_KUBECONFIG_SCOPED: no answer (kubectl exit 7)"
}

@test "with no scoped kubeconfig it asks with kubectl's own" {
  lease_ready_all
  rm "$FLEET_KUBECONFIG_SCOPED"
  mkdir -p "$HOME/.kube" && echo 'apiVersion: v1' >"$HOME/.kube/config"
  run "$FLEET_NODE" ready
  assert_success
  run grep -c "^KUBECONFIG=$HOME/.kube/config --context home-k3s" "$SANDBOX/kubectl.log"
  assert_output "$N_NEEDS"
}

@test "agent-web's missing pieces are each named" {
  lease_ready_all
  rm "$HOME/.local/bin/agent-web" "$HOME/.config/agent-web/oauth.json" "$HOME/.config/agent-web/env"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial 'agent-web is not installed'
  assert_output --partial 'oauth.json'
  assert_output --partial "agent-web's unit and env file are not stowed"
}

@test "ready with an unknown argument is a usage error, not a full check" {
  run "$FLEET_NODE" ready bogus
  assert_failure 2
  assert_output --partial 'usage: fleet-node ready [claude|tools]'
}

@test "an unknown verb is a usage error" {
  run "$FLEET_NODE" bogus
  assert_failure 2
  assert_output --partial 'usage: fleet-node'
}

@test "fleet-dispatch's kit runs fleet-node ready claude from its own checkout, so no restow is needed" {
  run grep -c '"\$HERE/fleet-node" ready claude' "$REPO_ROOT/.local/src/fleet-dispatch/lib/hosts.sh"
  assert_output 1
}

# peer_record <host> <candidate> <ready> <age secs> [need...] -> that peer's lease-ready record, as publish writes it.
peer_record() {
  local host=$1 cand=$2 ready=$3 age=$4; shift 4
  mkdir -p "$HOME/.agent/lease-ready"
  jq -cn --arg h "$host" --argjson c "$cand" --argjson r "$ready" --argjson at "$(($(date +%s) - age))" '$ARGS.positional as $n |
    {host: $h, at: $at, candidate: $c, ready: $r, needs: $n}' --args "$@" >"$HOME/.agent/lease-ready/$host"
}

# with_headroom <host> <cores>: that peer_record publishes <cores> of headroom.
with_headroom() {
  local f="$HOME/.agent/lease-ready/$1"
  jq -c --argjson hr "$2" '.headroom = $hr' "$f" >"$f.tmp" && mv "$f.tmp" "$f"
}

# a store-sync that logs its calls
stub_store_sync() {
  printf '#!/bin/sh\necho "$*" >>"%s/store-sync.log"\n' "$SANDBOX" >"$SANDBOX/bin/store-sync"
  chmod +x "$SANDBOX/bin/store-sync"
}

@test "publish writes a ready record for a node with every need, and pushes it" {
  lease_ready_all
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync" && touch "$HOME/.agent/.sync/peer"
  run "$FLEET_NODE" publish
  assert_success
  run jq -c '[.host, .candidate, .ready, .needs]' "$HOME/.agent/lease-ready/node1"
  assert_output '["node1",true,true,[]]'
  run cat "$SANDBOX/store-sync.log"
  assert_output '--now --bg'
}

@test "publish records each need, and a no-lease marker as not a candidate" {
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync"
  touch "$HOME/.agent/.sync/no-lease"
  run "$FLEET_NODE" publish
  assert_success
  run jq -c '[.candidate, .ready, (.needs | length > 1), (.needs | any(test("sign in to GitHub")))]' "$HOME/.agent/lease-ready/node1"
  assert_output '[false,false,true,true]'
}

@test "publish leaves an unchanged record alone, rewrites a changed one or an old one" {
  lease_ready_all
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync" && touch "$HOME/.agent/.sync/peer"
  "$FLEET_NODE" publish
  first=$(jq -r .at "$HOME/.agent/lease-ready/node1")
  # Age the record by a minute: unchanged content inside the refresh window is not rewritten.
  jq -c '.at -= 60' "$HOME/.agent/lease-ready/node1" >"$SANDBOX/aged" && mv "$SANDBOX/aged" "$HOME/.agent/lease-ready/node1"
  "$FLEET_NODE" publish
  assert_equal "$(jq -r .at "$HOME/.agent/lease-ready/node1")" "$((first - 60))"
  assert_equal "$(wc -l <"$SANDBOX/store-sync.log")" 1
  # Past the refresh window it is rewritten with a new time.
  FLEET_READY_REFRESH_S=30 "$FLEET_NODE" publish
  [ "$(jq -r .at "$HOME/.agent/lease-ready/node1")" -ge "$first" ]
  assert_equal "$(wc -l <"$SANDBOX/store-sync.log")" 2
  # A need that appears is rewritten at once.
  rm "$HOME/.config/gh/hosts.yml"
  "$FLEET_NODE" publish
  run jq -r .ready "$HOME/.agent/lease-ready/node1"
  assert_output false
  assert_equal "$(wc -l <"$SANDBOX/store-sync.log")" 3
}

@test "publish records a clone that never joined the store as not a candidate" {
  lease_ready_all
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync"
  run "$FLEET_NODE" publish
  assert_success
  run jq -r .candidate "$HOME/.agent/lease-ready/node1"
  assert_output false
}

@test "publish on a machine with no store says so and writes nothing" {
  run "$FLEET_NODE" publish
  assert_failure 2
  assert_output --partial 'no store peer'
}

@test "peers counts two lease-ready machines as enough" {
  peer_record node1 true true 100
  peer_record razer true true 600
  run "$FLEET_NODE" peers
  assert_success
  assert_line 'node1: lease-ready'
  assert_line 'razer: lease-ready'
  assert_line --partial '2 lease-ready of 2 peers'
  run "$FLEET_NODE" peers --names
  assert_success
  assert_output $'node1\nrazer'
}

@test "peers trips when a peer's ready check fails, and says why (the negative control)" {
  peer_record node1 true true 100
  peer_record razer true false 100 'sign in to codex: codex login' 'agent-web is not installed'
  run "$FLEET_NODE" peers
  assert_failure 1
  assert_line 'razer: not ready: sign in to codex: codex login (+1 more)'
  assert_line --partial '1 lease-ready of 2 peers'
  run "$FLEET_NODE" peers --names
  assert_failure 1
  assert_output node1
}

@test "peers does not count a silent peer or one that never holds the lease" {
  peer_record node1 true true 100
  peer_record razer true true 7000
  peer_record asus false true 100
  run "$FLEET_NODE" peers
  assert_failure 1
  assert_line 'razer: no report for 116 minutes, so it is not counted'
  assert_line 'asus: never holds the lease (its no-lease marker)'
  assert_line --partial '1 lease-ready of 3 peers'
}

@test "peers with nothing published trips, and FLEET_LEASE_MIN_READY moves the line" {
  run "$FLEET_NODE" peers
  assert_failure 1
  assert_line 'no machine has published lease readiness (fleet-node publish)'
  assert_line --partial '0 lease-ready of 0 peers'
  peer_record node1 true true 10
  FLEET_LEASE_MIN_READY=1 run "$FLEET_NODE" peers
  assert_success
}

@test "peers reads a record that does not parse as not ready, not as a crash" {
  peer_record node1 true true 10
  mkdir -p "$HOME/.agent/lease-ready"; echo 'not json' >"$HOME/.agent/lease-ready/bad"
  run "$FLEET_NODE" peers
  assert_failure 1
  assert_line 'bad: its record does not parse'
}

# tools_all -> every need of the tools lease present: rbw unlocked, codex, the age key, both admin contexts.
tools_all() {
  # Unlocked, and holding a setup token for every claude-acct account.
  printf '#!/bin/sh\ncase "$1" in unlocked) exit 0 ;; get) echo sk-ant-oat01-fake ;; *) exit 1 ;; esac\n' >"$SANDBOX/bin/rbw"
  mkdir -p "$HOME/.codex" "$HOME/.config/sops/age"
  echo '{}' >"$HOME/.codex/auth.json"
  echo 'AGE-SECRET-KEY-1X' >"$HOME/.config/sops/age/keys.txt"
  export SOPS_AGE_KEY_FILE="$HOME/.config/sops/age/keys.txt"
  export FLEET_TOOLS_CONTEXTS_FILE="$SANDBOX/tools-contexts"
  printf '# the admin contexts\nhome-k3s\nprod-ctx\n' >"$FLEET_TOOLS_CONTEXTS_FILE"
  # Both contexts for `config get-contexts`, yes for every can-i the ready check asks.
  printf '#!/bin/sh\nif [ "$1" = config ]; then printf "home-k3s\\nprod-ctx\\n"; else echo yes; fi\n' >"$SANDBOX/bin/kubectl"
  chmod +x "$SANDBOX/bin/kubectl"
}

@test "tools names each need of the tools lease a worker lacks, and nothing when every one is there" {
  export FLEET_TOOLS_CONTEXTS_FILE="$SANDBOX/tools-contexts"
  printf 'home-k3s\nprod-ctx\n' >"$FLEET_TOOLS_CONTEXTS_FILE"
  run "$FLEET_NODE" tools
  assert_failure 1
  assert_output --partial 'rbw is locked'
  assert_output --partial 'sign in to codex'
  assert_output --partial 'the sops age key is missing'
  assert_output --partial 'no admin kubeconfig context home-k3s'
  assert_output --partial 'no admin kubeconfig context prod-ctx'
  tools_all
  run "$FLEET_NODE" tools
  assert_success
  assert_output ''
}

@test "one missing admin context is the only line tools prints" {
  tools_all
  printf '#!/bin/sh\nprintf "home-k3s\\n"\n' >"$SANDBOX/bin/kubectl"
  run "$FLEET_NODE" tools
  assert_failure 1
  assert_output --partial 'no admin kubeconfig context prod-ctx'
  refute_output --partial 'rbw'
  assert_equal "${#lines[@]}" 1
}

@test "ready tools is ready plus the tools lease's needs" {
  lease_ready_all
  run "$FLEET_NODE" ready
  assert_success
  run "$FLEET_NODE" ready tools
  assert_failure 1
  assert_output --partial 'the sops age key is missing'
  tools_all
  run "$FLEET_NODE" ready tools
  assert_success
}

@test "publish records tools_ready, and peers --tools counts only a machine that has the tools" {
  lease_ready_all
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync" && touch "$HOME/.agent/.sync/peer"
  run "$FLEET_NODE" publish
  assert_success
  run jq -c '[.ready, .tools_ready, (.tools_needs | length > 0)]' "$HOME/.agent/lease-ready/node1"
  assert_output '[true,false,true]'
  run "$FLEET_NODE" peers --tools
  assert_failure 1
  assert_line 'node1: lease-ready, not tools-ready: rbw is locked: rbw unlock'
  assert_line --partial '0 tools-ready of 1 peers'
  tools_all
  rm "$HOME/.agent/lease-ready/node1"
  run "$FLEET_NODE" publish
  assert_success
  run "$FLEET_NODE" peers --tools
  assert_success
  assert_line 'node1: lease-ready and tools-ready'
  run "$FLEET_NODE" peers --tools --names
  assert_output node1
}

@test "headroom is the cores less the 15-minute load, and an unreadable load is an error, not a number" {
  run "$FLEET_NODE" headroom
  assert_success
  assert_output 12.0
  echo '30.5 29.0 27.30 1/100 100' >"$SANDBOX/loadavg"
  run "$FLEET_NODE" headroom
  assert_output -- -11.3
  FLEET_LOADAVG="$SANDBOX/none" run "$FLEET_NODE" headroom
  assert_failure 1
  assert_output --partial 'cannot read the load'
}

@test "publish records the headroom, and rewrites a record for a move of 2 cores, not a smaller one" {
  lease_ready_all
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync" && touch "$HOME/.agent/.sync/peer"
  "$FLEET_NODE" publish
  # Compared as numbers: jq 1.7 keeps the literal 12.0, older ones print 12.
  jq -e '.headroom == 12' "$HOME/.agent/lease-ready/node1"
  # 1.5 cores less: inside the step, so the record and its reading stay as they were.
  echo '1.00 2.00 5.50 1/100 100' >"$SANDBOX/loadavg"
  "$FLEET_NODE" publish
  jq -e '.headroom == 12' "$HOME/.agent/lease-ready/node1"
  assert_equal "$(wc -l <"$SANDBOX/store-sync.log")" 1
  # 2 cores from the published 12: rewritten at once.
  echo '1.00 2.00 6.00 1/100 100' >"$SANDBOX/loadavg"
  "$FLEET_NODE" publish
  jq -e '.headroom == 10' "$HOME/.agent/lease-ready/node1"
  assert_equal "$(wc -l <"$SANDBOX/store-sync.log")" 2
  # A load it cannot read is recorded as null, and is a change too.
  FLEET_LOADAVG="$SANDBOX/none" "$FLEET_NODE" publish
  assert_equal "$(jq -r .headroom "$HOME/.agent/lease-ready/node1")" null
  assert_equal "$(wc -l <"$SANDBOX/store-sync.log")" 3
}

@test "lead names the fresh, ready candidate with the most headroom over this machine's by the margin" {
  peer_record razer true true 100 && with_headroom razer 20.5
  peer_record asus true true 100 && with_headroom asus 25
  run "$FLEET_NODE" lead 8
  assert_success
  assert_output 'asus 25 12.0'
  # Not ready, so razer leads; 20.5 is under 12 + 9.
  peer_record asus true false 100 && with_headroom asus 25
  run "$FLEET_NODE" lead 8
  assert_output 'razer 20.5 12.0'
  run "$FLEET_NODE" lead 9
  assert_success
  assert_output ''
  # Never a lease holder, published over 40 minutes ago, no headroom, this machine, a record that does not parse.
  peer_record razer false true 100 && with_headroom razer 30
  run "$FLEET_NODE" lead 8
  assert_output ''
  peer_record razer true true 2500 && with_headroom razer 30
  run "$FLEET_NODE" lead 8
  assert_output ''
  peer_record razer true true 100
  peer_record node1 true true 100 && with_headroom node1 40
  echo 'not json' >"$HOME/.agent/lease-ready/bad"
  run "$FLEET_NODE" lead 8
  assert_success
  assert_output ''
  # The negative control: razer fresh and ready again leads, the rest as they are.
  with_headroom razer 30
  run "$FLEET_NODE" lead 8
  assert_output 'razer 30 12.0'
  FLEET_LOADAVG="$SANDBOX/none" run "$FLEET_NODE" lead 8
  assert_failure 1
  run "$FLEET_NODE" lead x
  assert_failure 1
  run "$FLEET_NODE" lead
  assert_failure 2
}
