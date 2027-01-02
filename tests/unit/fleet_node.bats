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
  unset GH_CONFIG_DIR KUBECONFIG CODEX_HOME RBW_PROFILE SOPS_AGE_KEY_FILE
  export CLAUDE_ACCT_CONFIG="$REPO_ROOT/.config/claude-acct/accounts"
  export CLAUDE_ACCT_TOKEN_DIR="$SANDBOX/tokens"
  # rbw is locked here, so claude-acct reads the copy `token push` leaves in the token dir.
  printf '#!/bin/sh\nexit 1\n' >"$SANDBOX/bin/rbw" && chmod +x "$SANDBOX/bin/rbw"
  export DOTFILES="$HOME/.dotfiles" DOTFILES_PRIVATE="$HOME/.dotfiles-private" DOTFILES_AUTOPULL_LOCK_SECS=0 DOTFILES_AUTOPULL_BUILD_SECS=0
  export STORE_SYNC_CONF="$SANDBOX/store.env" FLEET_KUBECONFIG_SCOPED="$SANDBOX/scoped-kubeconfig"
  # No roster unless a test writes one, so this node reads as the workstation, never a fleet worker.
  export FLEET_INVENTORY="$SANDBOX/inventory.yml" FLEET_HOST=node1
  # fleet-lease homes prints $SANDBOX/homes, singletons --lease L $SANDBOX/singletons-L (none: rc 1); held exits
  # $SANDBOX/held-rc (2, no holder known, unless a test writes one).
  export FLEET_NODE_LEASE="$SANDBOX/lease-stub"
  printf '#!/bin/sh\n[ "$1" != homes ] || exec cat "%s/homes"\n[ "$1" != singletons ] || exec cat "%s/singletons-$3" 2>/dev/null\nexit "$(cat "%s/held-rc" 2>/dev/null || echo 2)"\n' "$SANDBOX" "$SANDBOX" "$SANDBOX" >"$FLEET_NODE_LEASE"
  chmod +x "$FLEET_NODE_LEASE"
}

# notes_board_unreadable -> a notes that lists no board, as on a machine with no notes config.toml.
notes_board_unreadable() {
  printf '#!/bin/sh\necho "Error: no current project named '"'"'agent-runtime'"'"' in any org" >&2\nexit 1\n' >"$SANDBOX/bin/notes"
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
  N_NEEDS=$(sed -n '/^pub const KUBE_NEEDS/,/^];/p' "$REPO_ROOT/.local/src/fleet/src/node/needs.rs" | grep -c '^    "')
  printf '#!/bin/sh\nexit 0\n' >"$HOME/.local/bin/agent-web"
  chmod +x "$SANDBOX/bin/kubectl" "$HOME/.local/bin/agent-web"
  echo '{}' >"$HOME/.config/agent-web/oauth.json"
  : >"$HOME/.config/agent-web/env"
  : >"$HOME/.config/systemd/user/agent-web.service"
  owners_all
  lease_keys_all
}

# owners_all -> every need the owners name is met: each installer tool linked, a dead-man URL, no watch
# naming a missing tool, and the memory floor at 1 MiB.
owners_all() {
  local name link linked=
  for name in $(bash -c '. "$1" >/dev/null 2>&1; local_rust_tools' _ "$REPO_ROOT/.local/src/installation_scripts/base_functions.sh" | cut -d: -f1); do
    printf '#!/bin/sh\nexit 0\n' >"$HOME/.local/bin/$name"
    chmod +x "$HOME/.local/bin/$name"
  done
  # Every tracked link into the Rust build, by the link's own name: one binary can answer to several (fleet-checks).
  for link in "$REPO_ROOT"/.local/bin/*; do
    case $(readlink "$link") in */src/target/release/*) ;; *) continue ;; esac
    name=${link##*/}
    linked=1
    printf '#!/bin/sh\nexit 0\n' >"$HOME/.local/bin/$name"
    chmod +x "$HOME/.local/bin/$name"
  done
  [ -n "$linked" ] || return 1
  export SENTINEL_DEADMAN_URL_FILE="$SANDBOX/deadman-url" FLEET_READY_MEM_FLOOR_MB=1 FLEET_READY_NOPLACE_MEM_FLOOR_MB=1
  echo 'https://hc.example.invalid/ping/abc' >"$SENTINEL_DEADMAN_URL_FILE"
  # A user slice with no cap and an empty kernel log: the runner's own slice and journal never decide a test.
  export FLEET_NODE_CGROUP="$SANDBOX/cgroup" FLEET_NODE_KLOG="$SANDBOX/klog"
  mkdir -p "$FLEET_NODE_CGROUP/user.slice/user-$(id -u).slice"
  echo max >"$FLEET_NODE_CGROUP/user.slice/user-$(id -u).slice/memory.max"
  : >"$FLEET_NODE_KLOG"
  mkdir -p "$HOME/.agent/watches"
  export AGENT_STORE_DIR="$HOME/.agent"
  # No project for release-window to cut, so no release checkout is needed (checkout_needs has its own tests).
  export RELEASE_CUT_CONF="$SANDBOX/release-cut.json"
  echo '{"_doc": "fixture"}' >"$RELEASE_CUT_CONF"
  # An empty project map: no repo to clone, and ready names a map it cannot read.
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  echo '{"paths": {}}' >"$PROJECT_MAP_FILE"
}

# lease_keys_all -> each key file a fleet-lease lane reads, its path asked of a model-lane stub, a harness map,
# the real agent-usage (SO_LF_KEY_FILE), and a Forgejo token in the env, the first place
# forgejo-token looks.
lease_keys_all() {
  printf '#!/bin/sh
[ "$1" = key-file ] && echo "$HOME/.local/state/model-lane/litellm.key"
' >"$SANDBOX/bin/model-lane"
  chmod +x "$SANDBOX/bin/model-lane"
  mkdir -p "$HOME/.local/bin" "$HOME/.local/state/model-lane" "$HOME/.local/state/agentctl" "$HOME/.config/agentctl"
  ln -sf "$REPO_ROOT/.local/bin/agent-usage" "$HOME/.local/bin/agent-usage"
  export SO_LF_KEY_FILE="$HOME/.local/state/agentctl/langfuse-api.key"
  echo pk-lf:sk-lf >"$SO_LF_KEY_FILE"
  echo '{"gateway": {"reader_key_file": "~/.local/state/agentctl/eval-reader.key"}}' >"$HOME/.config/agentctl/harnesses.json"
  echo sk-ml >"$HOME/.local/state/model-lane/litellm.key"
  echo sk-rd >"$HOME/.local/state/agentctl/eval-reader.key"
  export FORGEJO_TOKEN=fj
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

@test "ready names each project release-window cuts with no git checkout here, and passes one that has it (ar-10536)" {
  lease_ready_all
  mkdir -p "$SANDBOX/game/.git"
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  jq -n --arg g "$SANDBOX/game" --arg x "$SANDBOX/not-cloned-here" \
    '{paths: {($g): "game", ($x): "ghost-repo"}, trackers: {ghost: {repo: "ghost-repo"}}}' >"$PROJECT_MAP_FILE"
  echo '{"_doc": "x", "game": {}, "ghost": {}, "nomap": {}}' >"$RELEASE_CUT_CONF"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "ghost: no git checkout at $SANDBOX/not-cloned-here, so release-window cannot cut it or read its tags here: clone ghost-repo there"
  assert_output --partial 'nomap: project-map names no checkout for it'
  refute_output --partial 'game:'
  refute_output --partial '_doc'
  # Cloned, ghost needs nothing more.
  mkdir -p "$SANDBOX/not-cloned-here/.git"
  echo '{"game": {}, "ghost": {}}' >"$RELEASE_CUT_CONF"
  run "$FLEET_NODE" ready
  assert_success
  assert_output ''
}

@test "ready names every project-map repo with no checkout, release-cut or not, and is silent on a present one and a client's (ar-11156)" {
  lease_ready_all
  mkdir -p "$SANDBOX/present/.git"
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  jq -n --arg p "$SANDBOX/present" --arg m "$SANDBOX/missing" --arg c "$SANDBOX/client-repo" \
    '{paths: {($p): "present", ($m): "missing", ($c): "acme"}, trackers: {acme: {client: "acme-co"}}}' >"$PROJECT_MAP_FILE"
  # release-window cuts none of them: the check is the map's, not the cut config's.
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "missing: no git checkout at $SANDBOX/missing: clone missing there"
  refute_output --partial 'release-window cannot cut'
  refute_output --partial 'present'
  refute_output --partial 'acme'
  # A client's project release-window cuts is named: this host needs its tags, whoever owns the repo.
  echo '{"acme": {}}' >"$RELEASE_CUT_CONF"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "acme: no git checkout at $SANDBOX/client-repo, so release-window cannot cut it"
  echo '{"_doc": "fixture"}' >"$RELEASE_CUT_CONF"
  # A directory with no .git (a failed clone) is still missing.
  mkdir -p "$SANDBOX/missing"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "missing: no git checkout at $SANDBOX/missing"
  # Cloned, the repo needs nothing more.
  mkdir -p "$SANDBOX/missing/.git"
  run "$FLEET_NODE" ready
  assert_success
  assert_output ''
  # A map that is absent or no JSON is named: nothing was checked, which is not "nothing is missing".
  echo '{' >"$PROJECT_MAP_FILE"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "no readable project map at $PROJECT_MAP_FILE"
  rm "$PROJECT_MAP_FILE"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "no readable project map at $PROJECT_MAP_FILE"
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

@test "a dotfiles checkout whose git config names a gone credential helper is not ready, and names it" {
  lease_ready_all
  git init -q --bare "$SANDBOX/dot.git"
  git clone -q "$SANDBOX/dot.git" "$DOTFILES" 2>/dev/null
  git -C "$DOTFILES" -c user.email=t@t -c user.name=t commit -q --allow-empty -m one
  git -C "$DOTFILES" push -q origin HEAD:main
  git -C "$DOTFILES" config credential.https://git.example.helper "!'$SANDBOX/gone-helper' get"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "credential.https://git.example.helper names $SANDBOX/gone-helper, which is not there"
  git -C "$DOTFILES" config --unset credential.https://git.example.helper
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

# homes_with_peer <ssh stderr> -> a roster of this node, the lease home node2 that takes no sessions (as ctl-hel1),
# the placed worker node3 and the worker node4 placed nowhere, and an ssh that fails with that line.
homes_with_peer() {
  printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n        node1:\n          ansible_host: 192.0.2.5\n        node2:\n          ansible_host: 192.0.2.6\n          fleet_place: false\n        node3:\n          ansible_host: 192.0.2.7\n        node4:\n          ansible_host: 192.0.2.8\n          fleet_place: false\n' >"$FLEET_INVENTORY"
  printf 'node1\nnode2\n' >"$SANDBOX/homes"
  printf '#!/bin/sh\necho "$*" >>"%s/ssh.log"\necho "%s" >&2\nexit 255\n' "$SANDBOX" "$1" >"$SANDBOX/bin/ssh"
  chmod +x "$SANDBOX/bin/ssh"
}

@test "a lease home or a placed worker that refuses this node's ssh login is named, and a worker placed nowhere is not dialed" {
  lease_ready_all
  homes_with_peer 'kblack0610@host: Permission denied (publickey,password).'
  printf '#!/bin/sh\nexit 0\n' >"$SANDBOX/bin/ssh-add" && chmod +x "$SANDBOX/bin/ssh-add"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output "node2 refuses this machine's ssh login (authorize this machine's key there: home-config authorized_keys_extra), so its sessions go uncounted here
node3 refuses this machine's ssh login (authorize this machine's key there: home-config authorized_keys_extra), so holding the lease this machine places nothing there and counts none of its sessions"
  run grep -c '192.0.2.8' "$SANDBOX/ssh.log"
  assert_output 0
}

@test "a placed worker whose roster address does not resolve on this home is named (ctl-hel1 and pc-home-cachy-main.lan, 2026-12-17)" {
  lease_ready_all
  homes_with_peer 'ssh: Could not resolve hostname pc-home-cachy-main.lan: Name or service not known'
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_line "node3's roster address does not resolve on this machine (give it one every lease home resolves, its tailnet name: home-config fleet_ssh_host), so holding the lease this machine places nothing there and counts none of its sessions"
  assert_line --partial "node2's roster address does not resolve on this machine"
  refute_output --partial node4
}

@test "a lease home whose host key this node does not know is named" {
  lease_ready_all
  homes_with_peer 'Host key verification failed.'
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "node2's ssh host key is not the one this machine knows"
}

@test "a lease home or placed worker that is down, or a local ssh fault, is no need of this node's (the negative control)" {
  lease_ready_all
  homes_with_peer 'open ~/.ssh/config: Permission denied; connect to host 192.0.2.6 port 22: Connection timed out'
  run "$FLEET_NODE" ready
  assert_success
  assert_output ''
  run grep -c '192.0.2.6' "$SANDBOX/ssh.log"
  assert_output 1
  # The placed worker was dialed too, and its timeout is no need either: every home sees a down worker alike.
  run grep -c '192.0.2.7' "$SANDBOX/ssh.log"
  assert_output 1
}

@test "files lists each key a fleet-lease lane reads, by the path its reader names" {
  lease_keys_all
  run "$FLEET_NODE" files
  assert_success
  assert_output "$HOME/.local/state/model-lane/litellm.key
$HOME/.local/state/agentctl/eval-reader.key
$HOME/.local/state/agentctl/langfuse-api.key"
}

@test "a missing or blank key file is not ready, and names who reads it (razer-laptop, 2026-12-02)" {
  lease_ready_all
  rm "$HOME/.local/state/model-lane/litellm.key"
  printf ' \n' >"$HOME/.local/state/agentctl/eval-reader.key"
  rm "$SO_LF_KEY_FILE"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_line "$HOME/.local/state/model-lane/litellm.key is missing, unreadable or blank: model-lane classify reads it, and without it classify exits 3 and every dispatch starts on Opus, unrated. Copy it from the workstation at the same path, mode 600 (fleet-node files lists each)"
  assert_line --partial "$HOME/.local/state/agentctl/eval-reader.key is missing, unreadable or blank: session-outcomes"
  assert_line --partial "$HOME/.local/state/agentctl/langfuse-api.key is missing, unreadable or blank: agent-usage langfuse"
  assert_equal "${#lines[@]}" 3
}

@test "a reader that cannot say where its key is, is a need, not a pass" {
  lease_ready_all
  printf '#!/bin/sh
exit 2
' >"$SANDBOX/bin/model-lane"
  echo '{}' >"$HOME/.config/agentctl/harnesses.json"
  unset SO_LF_KEY_FILE
  export AGENTCTL_CONF_DIR="$SANDBOX/no-confs"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_line --partial "model-lane cannot say where its gateway key is"
  assert_line "$HOME/.config/agentctl/harnesses.json names no gateway.reader_key_file: stow the private overlay"
  assert_line --partial "agent-usage cannot say where its Langfuse key is"
}

@test "a Forgejo token is asked of forgejo-token, so the token file counts, and with none an rbw entry is still a need" {
  lease_ready_all
  unset FORGEJO_TOKEN
  printf '#!/bin/sh
[ "$1" = get ] && echo fj-from-rbw
' >"$SANDBOX/bin/rbw"
  export FORGEJO_TOKEN_FILE="$SANDBOX/forgejo-token"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "forgejo-token finds no Forgejo token"
  echo fj-from-file >"$FORGEJO_TOKEN_FILE"
  run "$FLEET_NODE" ready
  assert_success
  assert_output ''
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
  run grep -c 'local.join("bin/fleet-node")' "$REPO_ROOT/.local/src/fleet/src/dispatch/worker.rs"
  assert_output 1
  run grep -c '"ready", "claude"' "$REPO_ROOT/.local/src/fleet/src/dispatch/worker.rs"
  assert_output 1
}

# peer_record <host> <candidate> <ready> <age secs> [need...] -> that peer's lease-ready record, as publish writes it.
peer_record() {
  local host=$1 cand=$2 ready=$3 age=$4; shift 4
  mkdir -p "$HOME/.agent/lease-ready"
  jq -cn --arg h "$host" --argjson c "$cand" --argjson r "$ready" --argjson at "$(($(date +%s) - age))" '$ARGS.positional as $n |
    {host: $h, at: $at, candidate: $c, ready: $r, needs: $n}' --args "$@" >"$HOME/.agent/lease-ready/$host"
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
  run jq -c '[.host, .candidate, .ready, .needs, has("headroom")]' "$HOME/.agent/lease-ready/node1"
  assert_output '["node1",true,true,[],false]'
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

@test "a peer whose notes cannot read the board is not ready, and stays off the lease until it can" {
  lease_ready_all
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync" && touch "$HOME/.agent/.sync/peer"
  notes_board_unreadable
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output "notes cannot read the agent-runtime board here (Error: no current project named 'agent-runtime' in any org): a missing ~/.config/notes/config.toml is the usual cause, copy it from the lease holder"
  run "$FLEET_NODE" publish
  assert_success
  run jq -c '[.candidate, .ready]' "$HOME/.agent/lease-ready/node1"
  assert_output '[false,false]'
  run head -n 1 "$HOME/.agent/.sync/no-lease"
  assert_output 'fleet-node: no board read'
  # The board reads again: publish removes its own marker and the record is a ready candidate.
  cp "$TESTS_DIR/helpers/stubs/notes" "$SANDBOX/bin/notes"
  run "$FLEET_NODE" publish
  assert_success
  assert [ ! -e "$HOME/.agent/.sync/no-lease" ]
  run jq -c '[.candidate, .ready]' "$HOME/.agent/lease-ready/node1"
  assert_output '[true,true]'
}

@test "the holder that cannot read the board writes no marker, and a marker publish did not write stays" {
  lease_ready_all
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync" && touch "$HOME/.agent/.sync/peer"
  notes_board_unreadable
  echo 0 >"$SANDBOX/held-rc"
  run "$FLEET_NODE" publish
  assert_success
  assert [ ! -e "$HOME/.agent/.sync/no-lease" ]
  # Not ready, which fleet-node peers --homes shows the human; the lease stays where it is pinned.
  run jq -c '[.candidate, .ready]' "$HOME/.agent/lease-ready/node1"
  assert_output '[true,false]'
  # The play's marker (or the drill's) is not fleet-node's to remove.
  cp "$TESTS_DIR/helpers/stubs/notes" "$SANDBOX/bin/notes"
  echo 2 >"$SANDBOX/held-rc"
  echo 'fleet_lease: false' >"$HOME/.agent/.sync/no-lease"
  run "$FLEET_NODE" publish
  assert_success
  run cat "$HOME/.agent/.sync/no-lease"
  assert_output 'fleet_lease: false'
}

@test "a board read that times out is a need, but steps no machine out of the lease" {
  lease_ready_all
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync" && touch "$HOME/.agent/.sync/peer"
  printf '#!/bin/sh\nexit 124\n' >"$SANDBOX/bin/notes"
  run "$FLEET_NODE" publish
  assert_success
  assert [ ! -e "$HOME/.agent/.sync/no-lease" ]
  run jq -c '[.candidate, .ready, .needs]' "$HOME/.agent/lease-ready/node1"
  assert_output '[true,false,["notes took over 30s to list the agent-runtime board: dispatch reads it each pass"]]'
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

@test "kubeconfig prints the scoped kubeconfig when it is readable, else kubectl's own" {
  echo 'apiVersion: v1' >"$FLEET_KUBECONFIG_SCOPED"
  run "$FLEET_NODE" kubeconfig
  assert_success
  assert_output "$FLEET_KUBECONFIG_SCOPED"
  rm "$FLEET_KUBECONFIG_SCOPED"
  KUBECONFIG="$SANDBOX/admin" run "$FLEET_NODE" kubeconfig
  assert_success
  assert_output "$SANDBOX/admin"
}

@test "peers --homes passes when every lease home is lease-ready, whatever a worker lacks" {
  printf 'node1\nrazer\n' >"$SANDBOX/homes"
  peer_record node1 true true 100
  peer_record razer true true 100
  peer_record hp false false 100 'notes is not installed'
  run "$FLEET_NODE" peers --homes
  assert_success
  assert_output $'OK  node1: lease-ready\nOK  razer: lease-ready'
}

@test "peers --homes trips on a home that lacks a need, naming every one, or that never published (the negative control)" {
  printf 'node1\nrazer\n' >"$SANDBOX/homes"
  peer_record razer true false 100 '/k/litellm.key is missing or empty: model-lane' 'forgejo-token finds no Forgejo token'
  run "$FLEET_NODE" peers --homes
  assert_failure 1
  assert_line 'RED node1: has published no lease readiness (fleet-node publish there)'
  assert_line 'RED razer: not ready: /k/litellm.key is missing or empty: model-lane (+1 more)'
  assert_line '  forgejo-token finds no Forgejo token'
  run "$FLEET_NODE" peers --homes --names
  assert_failure 2
}

@test "peers --homes names the first need too of a home whose line shows none (silent, or no-lease)" {
  printf 'node1\nrazer\n' >"$SANDBOX/homes"
  peer_record node1 true false 7000 '/k/litellm.key is missing'
  peer_record razer false false 100 'forgejo-token finds no Forgejo token'
  run "$FLEET_NODE" peers --homes
  assert_failure 1
  assert_line '  /k/litellm.key is missing'
  assert_line '  forgejo-token finds no Forgejo token'
}

# oom_record <host> <oom_at> [need...] -> a not-ready record whose newest counted OOM kill is oom_at, as publish writes it.
oom_record() {
  local host=$1 at=$2; shift 2
  peer_record "$host" true false 100 "$@"
  jq -c --argjson o "$at" '.oom_at = $o' "$HOME/.agent/lease-ready/$host" >"$SANDBOX/rec" && mv "$SANDBOX/rec" "$HOME/.agent/lease-ready/$host"
}

@test "peers --homes drops an OOM need the fix watermark answered, and keeps a kill after it or any other need (ar-10035)" {
  printf 'node1\nrazer\n' >"$SANDBOX/homes"
  peer_record node1 true true 100
  local kill=$(($(date +%s) - 3600)) oom='the kernel OOM-killed in this user slice 1 time(s) in the last 24 h, the newest at 12-16 20:10: what runs here dies at its MemoryMax'
  oom_record razer "$kill" "$oom"
  # razer on 2026-12-17: one kill, then the leak's fix merged; resolve set the watermark after the kill.
  SENTINEL_SINCE=$((kill + 60)) run "$FLEET_NODE" peers --homes
  assert_success
  assert_output $'OK  node1: lease-ready\nOK  razer: lease-ready'
  # The negative control: no watermark, one that is no epoch, or a kill after the fix still trips.
  for since in '' 0 yesterday $((kill - 60)); do
    SENTINEL_SINCE=$since run "$FLEET_NODE" peers --homes
    assert_failure 1
    assert_line "RED razer: not ready: $oom"
  done
  # Only the OOM need goes: another need of the same home still trips, and is the one shown.
  oom_record razer "$kill" "$oom" 'forgejo-token finds no Forgejo token'
  SENTINEL_SINCE=$((kill + 60)) run "$FLEET_NODE" peers --homes
  assert_failure 1
  assert_line 'RED razer: not ready: forgejo-token finds no Forgejo token'
  refute_output --partial 'OOM-killed'
  # A record from before oom_at existed keeps every need.
  peer_record razer true false 100 "$oom"
  SENTINEL_SINCE=$((kill + 60)) run "$FLEET_NODE" peers --homes
  assert_failure 1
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

# tools_all -> every need of the tools lease present: rbw unlocked, codex, the age key, ansible-playbook, both admin contexts.
tools_all() {
  # Unlocked, and holding a setup token for every claude-acct account.
  printf '#!/bin/sh\ncase "$1" in unlocked) exit 0 ;; get) echo sk-ant-oat01-fake ;; *) exit 1 ;; esac\n' >"$SANDBOX/bin/rbw"
  mkdir -p "$HOME/.codex" "$HOME/.config/sops/age"
  echo '{}' >"$HOME/.codex/auth.json"
  echo 'AGE-SECRET-KEY-1X' >"$HOME/.config/sops/age/keys.txt"
  printf '#!/bin/sh\nexit 0\n' >"$SANDBOX/bin/ansible-playbook" && chmod +x "$SANDBOX/bin/ansible-playbook"
  export SOPS_AGE_KEY_FILE="$HOME/.config/sops/age/keys.txt"
  export FLEET_TOOLS_CONTEXTS_FILE="$SANDBOX/tools-contexts"
  printf '# the admin contexts\nhome-k3s\nprod-ctx\n' >"$FLEET_TOOLS_CONTEXTS_FILE"
  # Both contexts for `config get-contexts`, yes for every can-i the ready check asks.
  printf '#!/bin/sh\nif [ "$1" = config ]; then printf "home-k3s\\nprod-ctx\\n"; else echo yes; fi\n' >"$SANDBOX/bin/kubectl"
  chmod +x "$SANDBOX/bin/kubectl"
  # The private NAS share mounted: findmnt finds it in the mount table.
  export FLEET_TOOLS_MOUNTS_FILE="$SANDBOX/tools-mounts"
  printf '# the mounts\n/mnt/nas/private\n' >"$FLEET_TOOLS_MOUNTS_FILE"
  printf '#!/bin/sh\nexit 0\n' >"$SANDBOX/bin/findmnt"
  chmod +x "$SANDBOX/bin/findmnt"
}

@test "tools names each need of the tools lease a worker lacks, and nothing when every one is there" {
  export FLEET_TOOLS_CONTEXTS_FILE="$SANDBOX/tools-contexts"
  printf 'home-k3s\nprod-ctx\n' >"$FLEET_TOOLS_CONTEXTS_FILE"
  FLEET_TOOLS_ANSIBLE=fleet-node-test-no-ansible run "$FLEET_NODE" tools
  assert_failure 1
  assert_output --partial 'ansible-playbook is not installed: lfs-store'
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

@test "a tools mount missing from the mount table is the only line tools prints (ar-7448)" {
  tools_all
  # findmnt finds no mount at the path, as on a worker with no private NAS share.
  printf '#!/bin/sh\nexit 1\n' >"$SANDBOX/bin/findmnt"
  run "$FLEET_NODE" tools
  assert_failure 1
  assert_output --partial '/mnt/nas/private is not mounted (a lease: tools watch reads it)'
  assert_equal "${#lines[@]}" 1
}

@test "with no tools-mounts file no mount is a need, so a worker with no NAS share is ready (ar-10625)" {
  tools_all
  rm -f "$FLEET_TOOLS_MOUNTS_FILE"
  # A findmnt that finds nothing: were any mount still checked, it would print a line.
  printf '#!/bin/sh\nexit 1\n' >"$SANDBOX/bin/findmnt"
  run "$FLEET_NODE" tools
  assert_success
  assert_output ''
}

@test "a missing ansible-playbook is the only line tools prints when every other need is there" {
  tools_all
  FLEET_TOOLS_ANSIBLE=fleet-node-test-no-ansible run "$FLEET_NODE" tools
  assert_failure 1
  assert_output "ansible-playbook is not installed: lfs-store runs home-config's play with it, from the workstation's LFS store"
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

# -- ready reads its owners (ar-7433) -------------------------------------------------

@test "a tool the installer links and this machine lacks is a need, read from the installer's list" {
  lease_ready_all
  rm "$HOME/.local/bin/kblab"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial 'kblab is not linked in ~/.local/bin'
  refute_output --partial 'timebox'
}

@test "the agent-queue front that is unbuilt, or built against other bash than the checkout's, is a need" {
  lease_ready_all
  printf '#!/bin/sh\necho "agent-queue 0.1.0 src 1 bash 2"; echo "agent-queue: built against bash 2, the checkout'"'"'s is 3" >&2; exit 3\n' >"$HOME/.local/bin/agent-queue"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "agent-queue --version refused: agent-queue 0.1.0 src 1 bash 2; agent-queue: built against bash 2, the checkout's is 3"
  rm "$HOME/.local/bin/agent-queue"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial 'agent-queue is not built here, so ~/.local/bin/agent-queue dangles'
}

@test "a missing or blank dead-man URL file is a need" {
  lease_ready_all
  rm "$SENTINEL_DEADMAN_URL_FILE"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "no Sentinel dead-man URL in $SENTINEL_DEADMAN_URL_FILE"
  printf ' \n' >"$SENTINEL_DEADMAN_URL_FILE"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial 'no Sentinel dead-man URL'
}

@test "a watch that runs a tool this machine lacks is a need, unless it is lease: tools" {
  lease_ready_all
  # A tool no crate builds: lease_ready_all stubs every crate link, and a missing one is a need of its own.
  printf 'name: w\nprobe: command\nexpect_cmd: sentinel-manifest list\nexpect_exit: 0\ninterval: 5m\nexpiry: null\nseverity: high\n' >"$HOME/.agent/watches/w.yaml"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial 'sentinel-manifest is not in ~/.local/bin, and the Sentinel watches w run it'
  printf 'lease: tools\n' >>"$HOME/.agent/watches/w.yaml"
  run "$FLEET_NODE" ready
  assert_success
  assert_output ''
}

@test "total memory under the floor is a need, and a floor that is no number is named, not a crash" {
  lease_ready_all
  FLEET_READY_MEM_FLOOR_MB=999999999 run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial 'MiB of memory, under the 999999999 MiB'
  FLEET_READY_MEM_FLOOR_MB=5G run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "FLEET_READY_MEM_FLOOR_MB is '5G', not a number of MiB"
}

# slice_fixture <max> <shmem bytes> -> this user's slice in the sandbox cgroup tree, as razer-laptop's read on 2026-12-14.
slice_fixture() {
  local slice="$FLEET_NODE_CGROUP/user.slice/user-$(id -u).slice"
  echo "$1" >"$slice/memory.max"
  printf 'anon 9663676416\nfile 1073741824\nshmem %s\nfile_mapped 52428800\n' "$2" >"$slice/memory.stat"
}

@test "tmpfs over 10% of the user slice's MemoryMax is a need; under it, or a slice with no cap, is not" {
  lease_ready_all
  # razer-laptop on 2026-12-14: 8.1 GiB of shmem in a 20 GiB slice, when the OOM kills began.
  slice_fixture 21474836480 8697308774
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "shared memory (tmpfs /tmp, /dev/shm) holds 8.1 GiB, 40% of this user slice's 20.0 GiB MemoryMax, over FLEET_READY_SHMEM_MAX_PCT (10)"
  FLEET_READY_SHMEM_MAX_PCT=50 run "$FLEET_NODE" ready
  assert_success
  # The same slice with /tmp cleaned on 2026-12-17: 1.1 GiB.
  slice_fixture 21474836480 1181116006
  run "$FLEET_NODE" ready
  assert_success
  slice_fixture max 8697308774
  run "$FLEET_NODE" ready
  assert_success
  rm "$FLEET_NODE_CGROUP/user.slice/user-$(id -u).slice/memory.max"
  run "$FLEET_NODE" ready
  assert_success
}

@test "a kernel OOM kill at this user slice's cap in the last day is a need; an old one, another slice's, or an unreadable log is not" {
  lease_ready_all
  local now uid
  now=$(date +%s) uid=$(id -u)
  kill_line() { echo "$1.123456 razer-laptop kernel: oom-kill:constraint=CONSTRAINT_MEMCG,nodemask=(null),cpuset=user.slice,mems_allowed=0,oom_memcg=$2,task_memcg=$2/session-3.scope,task=tmux,pid=4242,uid=$uid"; }
  { kill_line $((now - 7200)) "/user.slice/user-$uid.slice"
    kill_line $((now - 600)) "/user.slice/user-$uid.slice"
    echo "$((now - 500)).000001 razer-laptop kernel: Memory cgroup out of memory: Killed process 4242 (tmux)"; } >"$FLEET_NODE_KLOG"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "the kernel OOM-killed in this user slice 2 time(s) in the last 24 h, the newest at $(date -d "@$((now - 600))" '+%m-%d %H:%M')"
  # Two days old: the slice has run a day since without one.
  kill_line $((now - 172800)) "/user.slice/user-$uid.slice" >"$FLEET_NODE_KLOG"
  run "$FLEET_NODE" ready
  assert_success
  # A unit with its own cap (agent-web) is that unit's kill, not the slice's.
  kill_line $((now - 600)) "/user.slice/user-$uid.slice/user@$uid.service/app.slice/agent-web.service" >"$FLEET_NODE_KLOG"
  run "$FLEET_NODE" ready
  assert_success
  # A log this user cannot read is unknown, never a need.
  FLEET_NODE_KLOG="$SANDBOX/no-such-klog" run "$FLEET_NODE" ready
  assert_success
  FLEET_READY_OOM_WINDOW_S=1d run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "FLEET_READY_OOM_WINDOW_S is '1d', not a number of seconds"
}

@test "publish records the newest OOM kill it counts as oom_at, 0 with none" {
  lease_ready_all
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync" && touch "$HOME/.agent/.sync/peer"
  local now uid
  now=$(date +%s) uid=$(id -u)
  for t in $((now - 7200)) $((now - 600)); do
    echo "$t.123456 razer-laptop kernel: oom-kill:constraint=CONSTRAINT_MEMCG,nodemask=(null),cpuset=user.slice,mems_allowed=0,oom_memcg=/user.slice/user-$uid.slice,task_memcg=/user.slice/user-$uid.slice/session-3.scope,task=tmux,pid=4242,uid=$uid"
  done >"$FLEET_NODE_KLOG"
  run "$FLEET_NODE" publish
  assert_success
  run jq -c '[.ready, .oom_at]' "$HOME/.agent/lease-ready/node1"
  assert_output "[false,$((now - 600))]"
  : >"$FLEET_NODE_KLOG"
  run "$FLEET_NODE" publish
  run jq -c '[.ready, .oom_at]' "$HOME/.agent/lease-ready/node1"
  assert_output '[true,0]'
}

@test "a home whose roster row says fleet_place: false needs only the no-place floor" {
  lease_ready_all
  printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n        node1:\n          ansible_host: 192.0.2.5\n          fleet_place: false\n' >"$FLEET_INVENTORY"
  # A roster row makes node1 a fleet worker, which reads its account tokens differently: only the memory line matters here.
  FLEET_READY_MEM_FLOOR_MB=999999999 FLEET_READY_NOPLACE_MEM_FLOOR_MB=1 run "$FLEET_NODE" ready
  refute_output --partial 'MiB of memory'
  FLEET_READY_MEM_FLOOR_MB=1 FLEET_READY_NOPLACE_MEM_FLOOR_MB=999999999 run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial 'under the 999999999 MiB agent-web and the singleton lanes (fleet_place: false, no sessions) need (FLEET_READY_NOPLACE_MEM_FLOOR_MB)'
  FLEET_READY_NOPLACE_MEM_FLOOR_MB=5G run "$FLEET_NODE" ready
  assert_output --partial "FLEET_READY_NOPLACE_MEM_FLOOR_MB is '5G', not a number of MiB"
  # A placing row, and no row at all, stay on the session floor.
  sed -i '/fleet_place: false/d' "$FLEET_INVENTORY"
  FLEET_READY_MEM_FLOOR_MB=999999999 FLEET_READY_NOPLACE_MEM_FLOOR_MB=1 run "$FLEET_NODE" ready
  assert_output --partial 'under the 999999999 MiB agent-web, the singleton lanes and the sessions need (FLEET_READY_MEM_FLOOR_MB)'
  rm "$FLEET_INVENTORY"
  FLEET_READY_MEM_FLOOR_MB=999999999 FLEET_READY_NOPLACE_MEM_FLOOR_MB=1 run "$FLEET_NODE" ready
  assert_output --partial '(FLEET_READY_MEM_FLOOR_MB)'
}

@test "a home with no Sentinel watches store is a need, not a pass" {
  lease_ready_all
  rmdir "$HOME/.agent/watches"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial 'the Sentinel watches are not here'
}

# cpu_fixture <sentinel CPU-s> <fleet-state CPU-s> -> the fleet lease's singletons, sentinel and fleet-state, a 4-core
# nproc with no AllowedCPUs cap, and a user journal (FLEET_NODE_ULOG) in which fleet-state's run used the given CPU-s in the 15 minutes from
# $B and sentinel, still running, the given CPU-s over the hour to $B + 900; an unlisted unit and a run older than
# the window add nothing.
cpu_fixture() {
  local now
  now=$(date +%s)
  B=$(((now / 900 - 4) * 900))
  printf 'agentctl@sentinel.service\nfleet-state.service\n' >"$SANDBOX/singletons-fleet"
  printf '#!/bin/sh\necho "$(cat "%s/nproc" 2>/dev/null || echo 4)"\n' "$SANDBOX" >"$SANDBOX/bin/nproc"
  chmod +x "$SANDBOX/bin/nproc"
  # app-agentctl.slice's cpuset (home_cores): $SANDBOX/effective and $SANDBOX/allowed, none when absent; a user manager
  # with the cpuset controller; $SANDBOX/nobus makes systemctl fail, as with no user bus over ssh.
  printf '#!/bin/sh\ncase "$*" in *EffectiveCPUs*app-agentctl.slice*) [ ! -e "%s/nobus" ] || exit 1; echo "EffectiveCPUs=$(cat "%s/effective" 2>/dev/null)"; echo "AllowedCPUs=$(cat "%s/allowed" 2>/dev/null)" ;; esac\n' "$SANDBOX" "$SANDBOX" "$SANDBOX" >"$SANDBOX/bin/systemctl"
  chmod +x "$SANDBOX/bin/systemctl"
  export FLEET_NODE_USER_CGROUP="$SANDBOX/cg"
  mkdir -p "$FLEET_NODE_USER_CGROUP" && echo 'cpuset cpu io memory pids' >"$FLEET_NODE_USER_CGROUP/cgroup.controllers"
  export FLEET_NODE_ULOG="$SANDBOX/ulog"
  {
    echo "$((B + 900)).000001 node1 systemd[1500]: fleet-state.service: Consumed $(($2 / 60 - 1))min 60s CPU time over 15min wall clock time, 1.2G memory peak."
    echo "$((B + 900)) live systemd[0]: agentctl@sentinel.service: Consumed $1.000s CPU time over 3600s wall clock time"
    echo "$((B + 900)).000002 node1 systemd[1500]: other.service: Consumed 5h CPU time over 15min wall clock time."
    echo "$((now - 2 * 86400)).000003 node1 systemd[1500]: fleet-state.service: Consumed 5h CPU time over 15min wall clock time."
  } >"$FLEET_NODE_ULOG"
}

@test "size prints each singleton's CPU-s, the busiest 15 minutes and the holder's cores, with each home's beside it" {
  cpu_fixture 900 1800
  printf 'node1\nnode2\nnode3\n' >"$SANDBOX/homes"
  peer_record node2 true true 60
  jq -c '.cores = 8' "$HOME/.agent/lease-ready/node2" >"$SANDBOX/rec" && mv "$SANDBOX/rec" "$HOME/.agent/lease-ready/node2"
  run "$FLEET_NODE" size
  assert_success
  # sentinel's hour spreads 225 CPU-s into each quarter, so the busiest one holds 1800 + 225: 2.25 cores, 5 at margin 2.
  assert_line --partial "fleet lease, measured on node1 over 24 h: 2700 CPU-s, 0.0 cores on average; the busiest 15 min from $(date -d "@$B" '+%m-%d %H:%M') used 2025 CPU-s"
  assert_line '        1800         1800  fleet-state.service'
  assert_line '         900          225  agentctl@sentinel.service'
  refute_output --partial other.service
  assert_line --partial "fleet lease holder: 5 cores (2025 CPU-s in the busiest 15 min, on node1 from $(date -d "@$B" '+%m-%d %H:%M')"
  assert_line '  node1: 4 cores, under it: not ready to hold the lease'
  assert_line '  node2: 8 cores'
  assert_line '  node3: has published no core count (fleet-node publish there)'
  assert_line 'tools lease holder: no machine has measured its singletons yet (fleet-node publish on the holder)'
}

@test "size counts a running singleton from its live CPUUsageNSec and skips one whose accounting is off" {
  cpu_fixture 0 1800
  unset FLEET_NODE_ULOG
  t=$(($(date +%s) - 900))
  printf '#!/bin/sh\n' >"$SANDBOX/bin/journalctl"
  printf '#!/bin/sh\nprintf "Id=agentctl@sentinel.service\\nActiveState=active\\nSubState=running\\nCPUUsageNSec=450000000000\\nInactiveExitTimestamp=@%s\\n\\nId=fleet-state.service\\nActiveState=active\\nSubState=running\\nCPUUsageNSec=18446744073709551615\\nInactiveExitTimestamp=@%s\\n"\n' "$t" "$t" >"$SANDBOX/bin/systemctl"
  chmod +x "$SANDBOX/bin/journalctl" "$SANDBOX/bin/systemctl"
  run "$FLEET_NODE" size
  assert_success
  assert_line --partial 'measured on node1 over 24 h: 450 CPU-s'
  refute_output --partial fleet-state.service
}

@test "ready refuses a machine with fewer cores than the largest published peak needs, and only then" {
  lease_ready_all
  cpu_fixture 900 1800
  peer_record node2 true true 60
  jq -c --argjson b "$B" '.lease_cpu = {fleet: {peak_cpu_s: 3600, peak_at: $b, window_cpu_s: 90000}}' "$HOME/.agent/lease-ready/node2" >"$SANDBOX/rec" &&
    mv "$SANDBOX/rec" "$HOME/.agent/lease-ready/node2"
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "this machine has 4 cores and the fleet lease holder needs 8: its singletons used 3600 CPU-s in the 15 min from $(date -d "@$B" '+%m-%d %H:%M') on node2, 4.0 cores busy, times FLEET_READY_CPU_MARGIN (2)"
  echo 8 >"$SANDBOX/nproc"
  run "$FLEET_NODE" ready
  assert_success
  # A peak published before the window is no measure, and an unknown size is never a need.
  echo 4 >"$SANDBOX/nproc"
  FLEET_SIZE_WINDOW_S=30 run "$FLEET_NODE" ready
  assert_success
  FLEET_READY_CPU_MARGIN=two run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial "FLEET_READY_CPU_MARGIN is 'two', not a number"
}

@test "publish, ready and size count the CPUs the agent units get, not the caller's nproc (ar-10645)" {
  lease_ready_all
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync" && touch "$HOME/.agent/.sync/peer"
  cpu_fixture 900 1800
  printf 'node1\n' >"$SANDBOX/homes"
  echo 8 >"$SANDBOX/nproc"
  # The live cpuset on ctl-hel1 (2026-12-19).
  echo 2-3 >"$SANDBOX/effective"
  run "$FLEET_NODE" publish
  run jq -c '.cores' "$HOME/.agent/lease-ready/node1"
  assert_output 2
  run "$FLEET_NODE" ready
  assert_failure 1
  assert_output --partial 'this machine has 2 cores and the fleet lease holder needs 5'
  run "$FLEET_NODE" size
  assert_line '  node1: 2 cores, under it: not ready to hold the lease'
  # A set in systemd's other form, and one past the online CPUs, which counts every CPU.
  echo '0-1 4 6-7' >"$SANDBOX/effective"
  run "$FLEET_NODE" size
  assert_line '  node1: 5 cores'
  echo 0-31 >"$SANDBOX/effective"
  run "$FLEET_NODE" size
  assert_line '  node1: 8 cores'
  # The slice not running: its AllowedCPUs counts where the cpuset controller holds it, and not where nothing is pinned.
  rm "$SANDBOX/effective"
  echo 2-3 >"$SANDBOX/allowed"
  run "$FLEET_NODE" size
  assert_line '  node1: 2 cores, under it: not ready to hold the lease'
  echo 'cpu io memory pids' >"$FLEET_NODE_USER_CGROUP/cgroup.controllers"
  run "$FLEET_NODE" size
  assert_line '  node1: 8 cores'
  # No user manager: the count is unknown and said so, never every CPU in its place.
  touch "$SANDBOX/nobus"
  run "$FLEET_NODE" size
  assert_line '  node1: no user manager answers systemctl --user, so the cores the agent units get are unknown here'
  run "$FLEET_NODE" ready
  assert_success
  assert_output --partial 'so the core need is unchecked'
}

@test "publish records this machine's cores and each lease's busiest 15 minutes, and a peak in the same whole core rewrites nothing" {
  lease_ready_all
  stub_store_sync
  mkdir -p "$HOME/.agent/.sync" && touch "$HOME/.agent/.sync/peer"
  cpu_fixture 900 1800
  # 8 cores, over the 5 this peak needs, so the second publish's ready (which reads the first's peak) stays the same.
  echo 8 >"$SANDBOX/nproc"
  run "$FLEET_NODE" publish
  assert_success
  run jq -c '[.cores, .lease_cpu]' "$HOME/.agent/lease-ready/node1"
  assert_output "[8,{\"fleet\":{\"peak_cpu_s\":2025,\"peak_at\":$B,\"window_cpu_s\":2700}}]"
  # 2026 CPU-s is still 3 whole cores busy: unchanged inside the refresh window.
  cpu_fixture 904 1800
  "$FLEET_NODE" publish
  run jq -c '.lease_cpu.fleet.peak_cpu_s' "$HOME/.agent/lease-ready/node1"
  assert_output 2025
  assert_equal "$(wc -l <"$SANDBOX/store-sync.log")" 1
  # 3825 CPU-s is 5: rewritten at once.
  cpu_fixture 900 3600
  "$FLEET_NODE" publish
  run jq -c '.lease_cpu.fleet.peak_cpu_s' "$HOME/.agent/lease-ready/node1"
  assert_output 3825
  assert_equal "$(wc -l <"$SANDBOX/store-sync.log")" 2
}
