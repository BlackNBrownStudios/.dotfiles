#!/usr/bin/env bats
# mercury-auth-probe: a Mercury fetch error names egress or the provider from a second fetch in the
# same pod, and the exit code stays the watch's (0 ok, 1 Mercury fail, 2 unreadable) (ar-9358).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  command -v node >/dev/null 2>&1 || skip "node not installed"
  PROBE="$REPO_ROOT/.local/bin/mercury-auth-probe"
  # kubectl logs its arguments and runs the pod command here, with fetch replaced by fetch-mock.js;
  # MOCK_KUBECTL=down is a pod it cannot exec into
  cat > "$SANDBOX/bin/kubectl" <<KUBECTL
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/kubectl.log"
[ "\${MOCK_KUBECTL:-}" != down ] || { echo 'error: deployments.apps "app-api" not found' >&2; exit 1; }
while [ "\$1" != -- ]; do shift; done; shift
node=\$1; shift
"\$node" --require "$SANDBOX/fetch-mock.js" "\$@" || { rc=\$?; echo "command terminated with exit code \$rc" >&2; exit \$rc; }
KUBECTL
  chmod +x "$SANDBOX/bin/kubectl"
  # MOCK_MERCURY: ok, 401 or timeout; MOCK_CONTROL: ok or timeout. A timeout rejects the way
  # AbortSignal.timeout does, with the message the 2026-12-11 trips printed.
  cat > "$SANDBOX/fetch-mock.js" <<'JS'
const timeout = () => Promise.reject(new DOMException("The operation was aborted due to timeout", "TimeoutError"));
const res = (status, body) => ({ status, ok: status >= 200 && status < 300, json: async () => JSON.parse(body), text: async () => body });
globalThis.fetch = async url => {
  if (String(url).endsWith("/accounts")) {
    if (process.env.MOCK_MERCURY === "timeout") return timeout();
    if (process.env.MOCK_MERCURY === "401") return res(401, '{"errors":{"message":"unauthorized"}}');
    return res(200, JSON.stringify({ accounts: [{ id: "acct-1" }] }));
  }
  if (process.env.MOCK_CONTROL === "timeout") return timeout();
  return res(200, "167.71.190.192\n");
};
JS
  export MERCURY_ACCOUNT_ID=acct-1 MERCURY_API_TOKEN=t
}

probe() { run "$PROBE" --context prod --namespace app --deploy app-api "$@"; }

@test "an account read answers ok, exit 0, in the named context and namespace" {
  probe
  assert_success
  assert_output "mercury 200 account ok"
  run cat "$SANDBOX/kubectl.log"
  assert_output --partial "--context prod -n app exec deploy/app-api -- node -e"
}

@test "a Mercury timeout with egress up says provider and keeps exit 1" {
  MOCK_MERCURY=timeout probe
  assert_failure 1
  assert_output --partial "mercury fetch error The operation was aborted due to timeout; provider: egress reached ifconfig.me as 167.71.190.192, so Mercury did not answer"
  refute_output --partial "egress: "
}

@test "a Mercury timeout with egress down too says egress and keeps exit 1" {
  MOCK_MERCURY=timeout MOCK_CONTROL=timeout probe
  assert_failure 1
  assert_output --partial "mercury fetch error The operation was aborted due to timeout; egress: ifconfig.me failed too (The operation was aborted due to timeout), so the pod's way out is down"
  refute_output --partial "provider: "
}

@test "--control-url names the host the egress check fetched" {
  MOCK_MERCURY=timeout probe --control-url https://example.net/ip
  assert_failure 1
  assert_output --partial "provider: egress reached example.net as 167.71.190.192"
}

@test "a 401 names the pod's egress IP, exit 1" {
  MOCK_MERCURY=401 probe
  assert_failure 1
  assert_output --partial "mercury 401 account missing, egress ip 167.71.190.192"
}

@test "a pod kubectl cannot exec into is unreadable, exit 2, never a Mercury verdict" {
  MOCK_KUBECTL=down probe
  assert_failure 2
  assert_output --partial "unreadable: the app-api pod in prod/app (kubectl exec)"
}

@test "a missing --deploy is a usage error" {
  run "$PROBE" --context prod --namespace app
  assert_failure 2
  assert_output --partial "--context, --namespace and --deploy are required"
}
