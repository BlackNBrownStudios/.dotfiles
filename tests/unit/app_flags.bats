#!/usr/bin/env bats
# app-flags: the apps' feature flags read from home-config master on Forgejo, and the one writer that
# flips a flag with a one-line commit. Forgejo and the cluster are fakes (SO_CURL, APP_FLAGS_KUBECTL);
# each refusal is checked to have made no PUT, the negative control for "refused" meaning "not written".

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  S="$BATS_TEST_TMPDIR/s"; mkdir -p "$S"
  export HOME="$S/home"; mkdir -p "$HOME"
  export FORGEJO_TOKEN=tok SO_FORGEJO_GATE_WAIT=0 SO_CURL="$S/curl" APP_FLAGS_KUBECTL="$S/kubectl" AFS="$S"
  APP="$ROOT/.local/bin/app-flags"
  eval "$(agent-core settings shell)"; unset $SETTINGS_AGENT_ENV   # a run from an agent session is not agent-web's
  cat > "$S/app-flags.json" <<'C'
{"host":"git.test","repo":"o/home-config","ref":"master","kube_context":"ctx","confirm":[],
 "links":[{"app":"pmp","label":"PMP in-app flags","url":"https://pmp.test/admin/flags","note":"In its own admin screen."}]}
C
  export APP_FLAGS_CONF="$S/app-flags.json"
  cat > "$S/flags.properties" <<'P'
# a flags file header, nobody's comment.

# Tool calls in chat.
# On since launch.
X_ENABLED=true

# App-layer auth. false = auth ON.
AUTH_DISABLED=false

MODE=fast
P
  base64 -w0 "$S/flags.properties" > "$S/flags.b64"
  cat > "$S/curl" <<'FAKE'
#!/usr/bin/env bash
cat > /dev/null
url=${*: -1}; method=GET; data=""
while [ $# -gt 0 ]; do
  case "$1" in -X) method=$2; shift ;; --data-binary) data=$2; shift ;; esac
  shift
done
case "$method $url" in
  GET*/git/trees/*) echo '{"total_count":3,"tree":[{"path":"apps/a/flags.properties"},{"path":"apps/b/README.md"},{"path":"apps/a/kustomization.yaml"}]}' ;;
  GET*/contents/apps/a/flags.properties*) printf '{"sha":"filesha1","content":"%s"}' "$(cat "$AFS/flags.b64")" ;;
  GET*/commits*) echo '[{"sha":"abcdef0123456789","created":"2026-11-30T16:16:57Z","commit":{"author":{"name":"me"},"message":"flags: first line\n\nbody"}}]' ;;
  PUT*/contents/apps/a/flags.properties) printf '%s' "$data" > "$AFS/put.json"; echo '{"commit":{"sha":"c0ffee1234567"}}' ;;
  *) echo "unexpected $method $url" >&2; exit 22 ;;
esac
FAKE
  chmod +x "$S/curl"
  printf '#!/usr/bin/env bash\ncat "%s/cm.json"\n' "$S" > "$S/kubectl"; chmod +x "$S/kubectl"
  cm '{"X_ENABLED":"true","AUTH_DISABLED":"false","MODE":"fast"}'
}

# cm DATA -> the cluster holds an old and a newest a-flags ConfigMap, the newest with DATA
cm() {
  jq -nc --argjson d "$1" '{items: [
    {metadata: {name: "a-flags-old1", creationTimestamp: "2026-11-01T00:00:00Z"}, data: {X_ENABLED: "false"}},
    {metadata: {name: "a-flags-new2", creationTimestamp: "2026-11-30T00:00:00Z"}, data: $d}]}' > "$S/cm.json"
}

@test "list: a flag's comment is the lines directly above it, the header is nobody's, the commit is the file's last" {
  run "$APP" --json
  assert_success
  run jq -c '.apps[0] | {app, commit, flags}' <<< "$output"
  assert_output --partial '"name":"X_ENABLED","value":"true","gates":"Tool calls in chat.  On since launch."'
  assert_output --partial '"sha":"abcdef012","at":"2026-11-30T16:16:57Z","by":"me","what":"flags: first line"'
  refute_output --partial 'header'
  # only apps with a flags.properties are listed
  run bash -c "'$APP' --json | jq -c '[.apps[].app]'"
  assert_output '["a"]'
}

@test "list: guarded flags carry confirm, links come from the config" {
  run bash -c "'$APP' --json | jq -c '[.apps[0].flags[] | select(.confirm) | .name], [.links[].app]'"
  assert_output $'[]\n["pmp"]'
  jq '.confirm = ["a/AUTH_DISABLED"]' "$S/app-flags.json" > "$S/conf.json"
  APP_FLAGS_CONF="$S/conf.json" run bash -c "'$APP' --json | jq -c '[.apps[0].flags[] | select(.confirm) | .name]'"
  assert_output '["AUTH_DISABLED"]'
}

@test "list: rollout is applied when the newest ConfigMap holds master's values, pending when not, unread when the cluster is silent" {
  run bash -c "'$APP' --json | jq -r '.apps[0].rollout'"; assert_output applied
  cm '{"X_ENABLED":"false","AUTH_DISABLED":"false","MODE":"fast"}'
  run bash -c "'$APP' --json | jq -r '.apps[0].rollout'"; assert_output pending
  printf '#!/usr/bin/env bash\nexit 1\n' > "$S/kubectl"
  run bash -c "'$APP' --json | jq -r '.apps[0].rollout'"; assert_output unread
}

@test "set: one line changes, on master, against the file's sha, with a commit that names it" {
  run "$APP" set a X_ENABLED false
  assert_success
  assert_output --partial 'a X_ENABLED true -> false: commit c0ffee123'
  run jq -r '.branch, .sha, .message' "$S/put.json"
  assert_output $'master\nfilesha1\nflags(a): X_ENABLED true -> false (by hand)'
  jq -r .content "$S/put.json" | base64 -d > "$S/after"
  run diff "$S/flags.properties" "$S/after"
  assert_output $'5c5\n< X_ENABLED=true\n---\n> X_ENABLED=false'
}

@test "set: a run by agent-web's audited routes says so in the commit" {
  # a test container does not show who runs it, so the verb's answer for agent-web's own run is stubbed
  local rc; for rc in 1 3; do
    mkdir "$S/rc$rc"; printf '#!/bin/sh\nexit %s\n' "$rc" > "$S/rc$rc/agent-core"; chmod +x "$S/rc$rc/agent-core"
  done
  run bash -c "PATH='$S/rc1':\$PATH AGENT_AUDITED=\$\$ '$APP' set a X_ENABLED false; :"
  assert_success
  run jq -r .message "$S/put.json"
  assert_output 'flags(a): X_ENABLED true -> false (by agent-web)'
  # kblab uses the same runner: one an agent session ran is not agent-web's
  run bash -c "CLAUDECODE=1 AGENT_AUDITED=\$\$ '$APP' set a X_ENABLED false; :"
  assert_success
  run jq -r .message "$S/put.json"
  assert_output 'flags(a): X_ENABLED true -> false (by hand)'
  # neither is one whose caller is not shown (exit 3)
  rm "$S/put.json"
  run bash -c "PATH='$S/rc3':\$PATH AGENT_AUDITED=\$\$ '$APP' set a X_ENABLED false; :"
  assert_success
  run jq -r .message "$S/put.json"
  assert_output 'flags(a): X_ENABLED true -> false (by hand)'
  # a session check that cannot run is no proof of agent-web
  mkdir "$S/broken"; printf '#!/bin/sh\nexit 127\n' > "$S/broken/agent-core"; chmod +x "$S/broken/agent-core"
  rm "$S/put.json"
  run bash -c "PATH='$S/broken':\$PATH AGENT_AUDITED=\$\$ '$APP' set a X_ENABLED false; :"
  assert_success
  run jq -r .message "$S/put.json"
  assert_output 'flags(a): X_ENABLED true -> false (by hand)'
}

@test "set: the value it already has, a non-bool, an unknown flag or app, a bad name: no commit" {
  run "$APP" set a X_ENABLED true; assert_success; assert_output --partial 'already true'
  run "$APP" set a X_ENABLED yes; assert_failure; assert_output --partial 'true or false'
  run "$APP" set a MODE true; assert_failure; assert_output --partial 'by a PR'
  run "$APP" set a NOPE_ENABLED true; assert_failure; assert_output --partial 'no flag NOPE_ENABLED'
  run "$APP" set 'a;b' X_ENABLED true; assert_failure; assert_output --partial 'not an app name'
  run "$APP" set a 'X=1' true; assert_failure; assert_output --partial 'not a flag name'
  [ ! -e "$S/put.json" ] || fail "a refused set was committed"
}

@test "set: a guarded flag needs --confirm, and with it the commit is made (negative control: without it none)" {
  jq '.confirm = ["a/AUTH_DISABLED"]' "$S/app-flags.json" > "$S/conf.json"
  export APP_FLAGS_CONF="$S/conf.json"
  run "$APP" set a AUTH_DISABLED true
  assert_failure; assert_output --partial '--confirm'
  [ ! -e "$S/put.json" ] || fail "an unconfirmed guarded flag was committed"
  run "$APP" set a AUTH_DISABLED true --confirm
  assert_success
  [ -e "$S/put.json" ]
}

@test "no token: it says where it looked and writes nothing" {
  unset FORGEJO_TOKEN
  export FORGEJO_TOKEN_FILE="$S/none" FORGEJO_TOKEN_RBW=false
  run "$APP" set a X_ENABLED false
  assert_failure; assert_output --partial 'no token'
  [ ! -e "$S/put.json" ]
}

@test "no config: it names the private overlay path and does nothing" {
  APP_FLAGS_CONF="$S/none.json" run "$APP" --json
  assert_failure; assert_output --partial 'no config at'
}
