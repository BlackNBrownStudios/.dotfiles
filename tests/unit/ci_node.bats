#!/usr/bin/env bats
# ci-node: a CI node is switched off for CI by its ci.<node>.ENABLED setting, and `apply` makes the
# node's <domain>/ci-off NoSchedule taint follow it. kubectl is a stub over a nodes.json file that
# keeps the taints, so each case asserts the cluster state a real run would leave.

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
  *" config get-contexts "*) [ -e "$SANDBOX/badconfig" ] && { echo "error: error loading config file: yaml: line 3: mapping values are not allowed" >&2; exit 1; }; [ -e "$SANDBOX/nocontext" ] || { [ -e "$SANDBOX/othercontext" ] && echo other || echo home-k3s; } ;;
  *" auth can-i "*) [ -e "$SANDBOX/othercontext" ] && { echo 'error: context "home-k3s" does not exist' >&2; exit 1; }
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

@test "an account that cannot patch nodes skips and exits 0, touching nothing" {
  touch "$SANDBOX/noperm"
  "$REPO_ROOT/.local/bin/settings" set ci.ms-a2.ENABLED no
  run "$CN" apply
  assert_success
  assert_output --partial "skipped, this account cannot patch nodes"
  assert_equal "$(off_nodes)" ""
}

@test "a host whose kubeconfig has no context at all skips and exits 0, asking no API" {
  touch "$SANDBOX/nocontext"
  "$REPO_ROOT/.local/bin/settings" set ci.ms-a2.ENABLED no
  run "$CN" apply
  assert_success
  assert_output "ci-node: skipped, this host has no kubeconfig context (the workstation applies)"
  assert_equal "$(off_nodes)" ""
  run cat "$SANDBOX/kubectl.log"
  assert_output "config get-contexts -o name"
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
  assert_output --partial "ci-node: cannot read this host's kubeconfig: error: error loading config file"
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

@test "a warning before a no is still a no: apply skips without an error" {
  touch "$SANDBOX/nswarn" "$SANDBOX/noperm"
  "$REPO_ROOT/.local/bin/settings" set ci.ms-a2.ENABLED no
  run "$CN" apply
  assert_success
  assert_output --partial "skipped, this account cannot patch nodes"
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
