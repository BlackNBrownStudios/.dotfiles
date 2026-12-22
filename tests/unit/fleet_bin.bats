#!/usr/bin/env bats
# .github/actions/fleet-bin/fleet-bin.sh: the key the fleet fronts are kept under in the LAN registry
# (ar-9054), and a fetch that fails loudly when the registry has no exact copy or cannot be reached. The dead
# registry is a closed loopback port, and the live one a small server on loopback (registry).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../../.github/actions/fleet-bin/fleet-bin.sh"
  REPO="$BATS_TEST_TMPDIR/repo"
  git init -q -b main "$REPO"
  git -C "$REPO" config user.email t@t
  git -C "$REPO" config user.name t
  mkdir -p "$REPO/tests" "$REPO/.local/src/fleet/src" "$REPO/docs"
  echo 1.90 >"$REPO/tests/rust-toolchain"
  echo 'fn main() {}' >"$REPO/.local/src/fleet/src/main.rs"
  echo readme >"$REPO/docs/README.md"
  commit base
}

commit() { git -C "$REPO" add -A && git -C "$REPO" commit -q -m "$1"; }
key() { (cd "$REPO" && "$SUBJECT" key "$@"); }
base_key() { (cd "$REPO" && "$SUBJECT" base-key "$@"); }

@test "inputs and fronts list paths under the repo, the thirteen fronts by name" {
  run "$SUBJECT" inputs
  assert_success
  assert_line tests/rust-toolchain
  # The opt level is in it: without it a changed setting restores the old profile's fronts (ar-10772).
  assert_line tests/cargo-ci.env
  assert_line .local/src/fleet
  run "$SUBJECT" fronts
  assert_success
  assert_equal "${#lines[@]}" 13
  assert_line .local/src/fleet/target/release/agent-core
  assert_line .local/src/fleet/target/release/agent-land
  assert_line .local/src/fleet/target/release/agent-usage
  assert_line .local/src/fleet/target/release/agentctl-session-outcomes
  assert_line .local/src/fleet/target/release/day-log
  assert_line .local/src/fleet/target/release/fleet-bench
  assert_line .local/src/fleet/target/release/fleet-dispatch
  assert_line .local/src/fleet/target/release/fleet-forge
}

@test "the key holds across a commit outside the inputs and moves on an input's change or arrival" {
  local k0 k1
  k0=$(key)
  [[ $k0 =~ ^fleet-bin-[0-9a-f]{32}$ ]]
  echo more >>"$REPO/docs/README.md"
  commit docs
  assert_equal "$(key)" "$k0"
  assert_equal "$(key HEAD~1)" "$k0"
  # Negative controls: a crate edit moves it, and so does an input that was missing before.
  echo '// x' >>"$REPO/.local/src/fleet/src/main.rs"
  commit crate
  k1=$(key)
  [ "$k1" != "$k0" ]
  mkdir -p "$REPO/.config/agent-panel"
  echo x >"$REPO/.config/agent-panel/a.conf"
  commit panel
  [ "$(key)" != "$k1" ]
  run key nosuchrev
  assert_failure 1
  assert_output --partial 'nosuchrev is not a commit'
}

@test "fetch from a registry that answers with no copy says the registry holds no fronts" {
  # A curl stub stands in for a registry with no repo yet: tags/list answers 404.
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/bin/sh\nprintf 404\n' >"$BATS_TEST_TMPDIR/bin/curl"
  chmod +x "$BATS_TEST_TMPDIR/bin/curl"
  export REGISTRY=registry.test:1 PASSWORD=x RUNNER_TEMP="$BATS_TEST_TMPDIR" PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  run "$SUBJECT" fetch "$REPO" fleet-bench
  assert_failure 1
  assert_output --partial '::error::fleet-bin: the registry holds no fronts for'
  assert_output --partial "$(key)"
  refute_output --partial 'could not read'
}

teardown() { [ -z "${REG_PID-}" ] || kill "$REG_PID" 2>/dev/null || true; }

# registry [<method> <path part>]...: an OCI registry in memory on a loopback port, its address in REGISTRY,
# that closes the connection unanswered on the first request matching each pair
registry() {
  local fd port
  exec {fd}< <(exec python3 -I - "$@" 3>&- <<'PY'
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer
drops = list(zip(sys.argv[1::2], sys.argv[2::2]))
blobs, manifests = {}, {}
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def say(self, code, body=b"", **head):
        self.send_response(code)
        for k, v in head.items(): self.send_header(k, v)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if self.command != "HEAD": self.wfile.write(body)
    def do(self):
        path, _, query = self.path.partition("?")
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        for d in drops:
            if d[0] == self.command and d[1] in path:
                drops.remove(d)
                self.close_connection = True
                return
        last = path.rsplit("/", 1)[-1]
        if self.command == "POST": self.say(202, Location="/v2/up/1")
        elif self.command == "PUT":
            if "/manifests/" in path: manifests[last] = body
            else: blobs[query.split("digest=")[1]] = body
            self.say(201)
        elif path.endswith("/tags/list"):
            import json
            self.say(200, json.dumps({"tags": list(manifests)}).encode())
        else:
            got = (manifests if "/manifests/" in path else blobs).get(last)
            self.say(404) if got is None else self.say(200, got)
    do_GET = do_HEAD = do_POST = do_PUT = do
s = HTTPServer(("127.0.0.1", 0), H)
print(s.server_port, flush=True)
s.serve_forever()
PY
  )
  REG_PID=$!
  read -r port <&"$fd" || fail "the registry did not start"
  export REGISTRY=127.0.0.1:$port PASSWORD=x RUNNER_TEMP="$BATS_TEST_TMPDIR" GITHUB_OUTPUT="$BATS_TEST_TMPDIR/out"
}

# save_front <key>: a fleet-bench that answers --version, saved in the registry under <key>, then removed
save_front() {
  local f=.local/src/fleet/target/release/fleet-bench
  mkdir -p "$REPO/${f%/*}"
  printf '#!/bin/sh\necho fleet-bench 1.0\n' >"$REPO/$f"
  chmod +x "$REPO/$f"
  CACHE_NAME=fleet-bin CACHE_DIR=$REPO CACHE_PATHS=$f KEY=$1 "$BATS_TEST_DIRNAME/../../.github/actions/cargo-cache/cargo-cache.sh" save || return 1
  rm "$REPO/$f"
}

@test "a dropped connection to the registry costs a save or a fetch one retry, and a second one fails the fetch (ar-11352)" {
  registry POST /blobs/uploads/ GET /tags/list GET /manifests/ GET /blobs/
  run save_front "$(key)"
  assert_success
  assert_output --partial 'failed, trying once more'
  run "$SUBJECT" fetch "$REPO" fleet-bench
  assert_success
  assert_line 'fleet-bench 1.0'
  kill "$REG_PID"
  registry GET /blobs/ GET /blobs/
  save_front "$(key)"
  run "$SUBJECT" fetch "$REPO" fleet-bench
  assert_failure 1
  assert_output --partial 'could not read the fronts for'
}

@test "fetch takes FRONTS_KEY's copy, and a run's own copy never answers the tree's key (ar-11352)" {
  registry
  save_front "$(key)-run-7"
  run "$SUBJECT" fetch "$REPO" fleet-bench
  assert_failure 1
  assert_output --partial 'holds no fronts for'
  FRONTS_KEY="$(key)-run-7" run "$SUBJECT" fetch "$REPO" fleet-bench
  assert_success
  assert_line 'fleet-bench 1.0'
}

@test "fetch from a registry it cannot reach names the runner and the cause, and a bad call is a usage error" {
  export REGISTRY=127.0.0.1:1 PASSWORD=x RUNNER_TEMP="$BATS_TEST_TMPDIR" RUNNER_NAME=seat-1
  run "$SUBJECT" fetch "$REPO" fleet-bench
  assert_failure 1
  assert_output --partial '::error::fleet-bin: runner seat-1 could not read the fronts for'
  assert_output --partial 'from the LAN registry 127.0.0.1:1: listing http://127.0.0.1:1/v2/kblab-ci/dotfiles/fleet-bin failed: curl: (7)'
  refute_output --partial 'holds no fronts'
  run find "$RUNNER_TEMP" -maxdepth 1 \( -name 'fleet-bin.*' -o -name 'cargo-cache.*' \)
  assert_output ''
  run "$SUBJECT" fetch "$REPO"
  assert_failure 2
  run "$SUBJECT" fetch
  assert_failure 2
  run "$SUBJECT" nope
  assert_failure 2
}

@test "base-key runs the rev's own fleet-bin.sh on the rev, and fails on a rev that has none (P199)" {
  run base_key HEAD
  assert_failure 1
  assert_output --partial 'has no fleet-bin.sh'
  mkdir -p "$REPO/.github/actions/fleet-bin"
  printf '#!/usr/bin/env bash\necho "own-$1-$(git rev-parse --short "$2")"\n' >"$REPO/.github/actions/fleet-bin/fleet-bin.sh"
  commit script
  run base_key HEAD
  assert_success
  assert_output "own-key-$(git -C "$REPO" rev-parse --short HEAD)"
  run base_key
  assert_failure 2
}
