#!/usr/bin/env bats
# ci-node: a CI node is switched off for CI by its ci.<node>.ENABLED setting, and `apply` makes the
# node's <domain>/ci-off NoSchedule taint follow it, on the tools-lease holder only. kubectl is a stub
# over a nodes.json file that keeps the taints, so each case asserts the cluster state a real run would
# leave; fleet-lease is a stub that holds the tools lease unless a case says otherwise.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export SETTINGS_OVERRIDES="$SANDBOX/overrides" SETTINGS_NOW=1800000000 TZ=UTC
  CN="$REPO_ROOT/.local/bin/ci-node"
  NODES="$SANDBOX/nodes.json"
  jq -n '{items: [
    {metadata: {name: "ms-a2"}, spec: {taints: [{key: "example.test/ci", value: "true", effect: "NoSchedule"}]}},
    {metadata: {name: "tuf-b550"}, spec: {taints: [{key: "example.test/ci", value: "true", effect: "NoSchedule"}]}},
    {metadata: {name: "deskslim-1"}, spec: {taints: [{key: "example.test/ci", value: "true", effect: "NoSchedule"}]}},
    {metadata: {name: "deskslim-2"}, spec: {taints: [{key: "example.test/ci", value: "true", effect: "NoSchedule"}]}},
    {metadata: {name: "msi-b550"}, spec: {taints: [{key: "example.test/ci", value: "true", effect: "NoSchedule"}]}}
  ]}' > "$NODES"
  cat > "$SANDBOX/bin/kubectl" <<EOF
#!/usr/bin/env bash
args=" \$* "
echo "\$*" >> "$SANDBOX/kubectl.log"
case "\$args" in
  *" auth can-i "*) [ -e "$SANDBOX/badconfig" ] && { echo "error: error loading config file: yaml: line 3: mapping values are not allowed" >&2; exit 1; }
    [ -e "$SANDBOX/othercontext" ] && { echo 'error: context "home-k3s" does not exist' >&2; exit 1; }
    [ -e "$SANDBOX/nswarn" ] && echo "Warning: resource 'nodes' is not namespace scoped" >&2; [ -e "$SANDBOX/apidown" ] && { echo "Unable to connect to the server" >&2; exit 1; }; [ -e "$SANDBOX/noperm" ] && { echo no; exit 1; } || echo yes ;;
  *" get nodes "*) if [ -e "$SANDBOX/stale.json" ]; then cat "$SANDBOX/stale.json"; else cat "$NODES"; fi ;;
  *" taint node "*)
    set -- \${args##* taint node }
    node=\$1 spec=\$2
    if [[ "\$spec" == *- ]]; then
      jq -e --arg n "\$node" --arg k "\${spec%%:*}" '.items[] | select(.metadata.name == \$n) | .spec.taints[]? | select(.key == \$k)' "$NODES" >/dev/null || { echo "error: taint \"\${spec%%:*}\" not found" >&2; exit 1; }
      key=\${spec%%:*}
      jq --arg n "\$node" --arg k "\$key" '(.items[] | select(.metadata.name == \$n) | .spec.taints) |= map(select(.key != \$k))' "$NODES" > "$NODES.new"
    else
      key=\${spec%%=*}
      jq --arg n "\$node" --arg k "\$key" '(.items[] | select(.metadata.name == \$n) | .spec.taints) += [{key: \$k, value: "true", effect: "NoSchedule"}]' "$NODES" > "$NODES.new"
    fi
    mv "$NODES.new" "$NODES" ;;
esac
EOF
  chmod +x "$SANDBOX/bin/kubectl"
  # fleet-lease held --lease tools: its exit code is in $SANDBOX/lease-rc (none: 0, this machine holds it)
  export FLEET_LEASE_BIN="$SANDBOX/fleet-lease"
  cat > "$FLEET_LEASE_BIN" <<EOF
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/fleet-lease.log"
rc=\$(cat "$SANDBOX/lease-rc" 2>/dev/null || echo 0)
case "\$rc" in
  1) echo "fleet-lease: cachyos-x8664-main holds the tools lease until 10:14 (on origin)" ;;
  2) echo "fleet-lease: no machine is known to hold the tools lease: fleet-lease status --lease tools" ;;
esac
exit "\$rc"
EOF
  chmod +x "$FLEET_LEASE_BIN"
}

# off_nodes -> the nodes that carry the ci-off taint now, sorted
off_nodes() { jq -r '.items[] | select(any(.spec.taints[]?; .key == "example.test/ci-off")) | .metadata.name' "$NODES" | sort | paste -sd, -; }

@test "apply with every row at its default taints nothing" {
  run "$CN" apply
  assert_success
  assert_output "ci-node: every node matches its setting"
  assert_equal "$(off_nodes)" ""
  run grep -c ' taint ' "$SANDBOX/kubectl.log"
  assert_output 0
}

@test "off sets the row, taints that node alone and keeps its ci taint" {
  run "$CN" off ms-a2
  assert_success
  assert_output --partial "ms-a2 is off for CI"
  assert_equal "$(off_nodes)" "ms-a2"
  assert_equal "$("$REPO_ROOT/.local/bin/settings" get ci.ms-a2.ENABLED)" no
  run jq -r '.items[] | select(.metadata.name == "ms-a2") | [.spec.taints[].key] | join(",")' "$NODES"
  assert_output "example.test/ci,example.test/ci-off"
  run "$CN" list
  assert_success
  assert_line --regexp '^ms-a2 +no +override +ci-off$'
  assert_line --regexp '^tuf-b550 +yes +default +-$'
}

@test "a second apply changes nothing" {
  "$CN" off ms-a2
  : > "$SANDBOX/kubectl.log"
  run "$CN" apply
  assert_success
  assert_output "ci-node: every node matches its setting"
  run grep -c ' taint ' "$SANDBOX/kubectl.log"
  assert_output 0
}

@test "on ends the override and lifts the taint" {
  "$CN" off ms-a2
  run "$CN" on ms-a2
  assert_success
  assert_output --partial "ms-a2 takes CI again"
  assert_equal "$(off_nodes)" ""
  assert_equal "$("$REPO_ROOT/.local/bin/settings" get ci.ms-a2.ENABLED)" yes
  run grep -c 'ci.ms-a2.ENABLED' "$SETTINGS_OVERRIDES"
  assert_output 0
}

@test "a window holds the node off, and when it ends apply brings the node back with no write" {
  run "$CN" off tuf-b550 --for 4h
  assert_success
  assert_equal "$(off_nodes)" "tuf-b550"
  SETTINGS_NOW=$((SETTINGS_NOW + 5 * 3600)) run "$CN" apply
  assert_success
  assert_output --partial "tuf-b550 takes CI again"
  assert_equal "$(off_nodes)" ""
}

@test "on refuses while a window holds the node off, and says how to end it" {
  "$CN" off tuf-b550 --for 4h
  run "$CN" on tuf-b550
  assert_failure
  assert_output --partial "held at no by a window"
  assert_equal "$(off_nodes)" "tuf-b550"
}

@test "an override made elsewhere (the Settings page, settings set) is applied by apply" {
  "$REPO_ROOT/.local/bin/settings" set ci.deskslim-1.ENABLED no
  assert_equal "$(off_nodes)" ""
  run "$CN" apply
  assert_success
  assert_equal "$(off_nodes)" "deskslim-1"
}

@test "apply asks the tools lease, not the fleet lease" {
  run "$CN" apply
  assert_success
  run cat "$SANDBOX/fleet-lease.log"
  assert_output "held --lease tools"
}

@test "a machine that does not hold the tools lease skips and exits 0, asking no API, though its login may patch nodes" {
  echo 1 > "$SANDBOX/lease-rc"
  "$REPO_ROOT/.local/bin/settings" set ci.ms-a2.ENABLED no
  run "$CN" apply
  assert_success
  assert_output "ci-node: not applied here, this machine does not hold the tools lease (cachyos-x8664-main holds the tools lease until 10:14 (on origin)); the holder applies within 5 minutes of store-sync"
  assert_equal "$(off_nodes)" ""
  assert [ ! -e "$SANDBOX/kubectl.log" ]
}

@test "a machine that cannot tell who holds the tools lease skips too" {
  echo 2 > "$SANDBOX/lease-rc"
  "$REPO_ROOT/.local/bin/settings" set ci.ms-a2.ENABLED no
  run "$CN" apply
  assert_success
  assert_output "ci-node: not applied here, no tools-lease holder is known (no machine is known to hold the tools lease: fleet-lease status --lease tools); the setting applies once a machine holds it"
  assert_equal "$(off_nodes)" ""
}

@test "off on a machine without the tools lease writes the setting and leaves the taint to the holder" {
  echo 1 > "$SANDBOX/lease-rc"
  run "$CN" off ms-a2
  assert_success
  assert_output --partial "not applied here, this machine does not hold the tools lease"
  assert_equal "$("$REPO_ROOT/.local/bin/settings" get ci.ms-a2.ENABLED)" no
  assert_equal "$(off_nodes)" ""
  rm "$SANDBOX/lease-rc"
  run "$CN" apply
  assert_success
  assert_equal "$(off_nodes)" "ms-a2"
}

@test "a lease that cannot be read at all (no fleet-lease) fails the run instead of skipping" {
  FLEET_LEASE_BIN="$SANDBOX/no-such-fleet-lease" run --separate-stderr "$CN" apply
  assert_failure
  assert_output ""
  [[ "$stderr" == *"no-such-fleet-lease"*"ci-node: cannot read the tools lease: fleet-lease held exited 127" ]]
  assert [ ! -e "$SANDBOX/kubectl.log" ]
}

@test "on the tools holder, a login that cannot patch nodes fails loudly, touching nothing" {
  touch "$SANDBOX/noperm"
  "$REPO_ROOT/.local/bin/settings" set ci.ms-a2.ENABLED no
  run "$CN" apply
  assert_failure
  assert_output "ci-node: this login cannot patch nodes on home-k3s, though this machine holds the tools lease"
  assert_equal "$(off_nodes)" ""
}

@test "a kubeconfig whose contexts lack the cluster's fails loudly instead of skipping" {
  touch "$SANDBOX/othercontext"
  run "$CN" apply
  assert_failure
  assert_output --partial "cannot ask home-k3s whether this login may patch nodes"
}

@test "an unreadable kubeconfig fails loudly instead of skipping" {
  touch "$SANDBOX/badconfig"
  run "$CN" apply
  assert_failure
  assert_output --partial "ci-node: cannot ask home-k3s whether this login may patch nodes: error: error loading config file"
}

@test "a node with no ci taint is no CI node: its row is called stale and nothing is tainted" {
  jq '(.items[] | select(.metadata.name == "msi-b550") | .spec.taints) = []' "$NODES" > "$NODES.new" && mv "$NODES.new" "$NODES"
  "$REPO_ROOT/.local/bin/settings" set ci.msi-b550.ENABLED no
  run --separate-stderr "$CN" apply
  assert_success
  [[ "$stderr" == *"msi-b550 has no example.test/ci taint"* ]]
  assert_equal "$(off_nodes)" ""
}

@test "a node with no registry row is refused naming the row to add" {
  run "$CN" off nowhere
  assert_failure
  assert_output --partial "ci.nowhere.ENABLED is not a setting"
}

@test "a malformed override is said and fails the run, but the other nodes are still reconciled" {
  "$CN" off tuf-b550 --for 4h
  printf 'ci.ms-a2.ENABLED|maybe|1700000000||hand\n' >> "$SETTINGS_OVERRIDES"
  SETTINGS_NOW=$((SETTINGS_NOW + 5 * 3600)) run --separate-stderr "$CN" apply
  assert_failure
  [[ "$stderr" == *"ci.ms-a2.ENABLED"* ]]
  assert_equal "$(off_nodes)" ""
  run "$CN" list
  assert_line --regexp '^ms-a2 +unreadable'
}

@test "an API that cannot be asked fails loudly instead of skipping" {
  touch "$SANDBOX/apidown"
  run "$CN" apply
  assert_failure
  assert_output "ci-node: cannot ask home-k3s whether this login may patch nodes: Unable to connect to the server"
}

@test "an API failure after a warning is said on one line, with kubectl's words" {
  touch "$SANDBOX/nswarn" "$SANDBOX/apidown"
  run "$CN" apply
  assert_failure
  assert_output "ci-node: cannot ask home-k3s whether this login may patch nodes: Warning: resource 'nodes' is not namespace scoped Unable to connect to the server"
}

@test "a warning kubectl prints before its yes is not read as the answer" {
  touch "$SANDBOX/nswarn"
  "$REPO_ROOT/.local/bin/settings" set ci.ms-a2.ENABLED no
  run "$CN" apply
  assert_success
  assert_equal "$(off_nodes)" "ms-a2"
}

@test "a warning before a no is still a no: the holder fails, naming the login" {
  touch "$SANDBOX/nswarn" "$SANDBOX/noperm"
  "$REPO_ROOT/.local/bin/settings" set ci.ms-a2.ENABLED no
  run "$CN" apply
  assert_failure
  assert_output --partial "this login cannot patch nodes on home-k3s"
  assert_equal "$(off_nodes)" ""
}

@test "a taint a racing apply already lifted is not an error when this one lifts it" {
  "$REPO_ROOT/.local/bin/settings" set ci.ms-a2.ENABLED no
  run "$CN" apply
  assert_success
  # this run read the nodes while ms-a2 still carried ci-off; the other run lifts it before the patch
  cp "$NODES" "$SANDBOX/stale.json"
  "$REPO_ROOT/.local/bin/settings" end ci.ms-a2.ENABLED
  run "$CN" apply
  assert_success
  assert_equal "$(off_nodes)" ""
  run --separate-stderr "$CN" apply
  assert_success
  assert_output "ci-node: ms-a2 takes CI again"
}

@test "on refuses a yes window that sits over a standing no, which would return" {
  "$REPO_ROOT/.local/bin/settings" set ci.ms-a2.ENABLED no
  "$REPO_ROOT/.local/bin/settings" set ci.ms-a2.ENABLED yes --for 1h
  run "$CN" on ms-a2
  assert_failure
  assert_output --partial "a standing no sits under it"
}

@test "the registry carries a row per CI node, each yes by default" {
  run jq -r '.settings[] | select(.key | test("^ci\\.[a-z0-9-]+\\.ENABLED$")) | select(.type != "enum" or .default != "yes" or .values != ["yes","no"]) | .key' "$SETTINGS_REGISTRY"
  assert_output ""
  run jq -r '[.settings[] | select(.key | startswith("ci."))] | length' "$SETTINGS_REGISTRY"
  assert_output 5
}
