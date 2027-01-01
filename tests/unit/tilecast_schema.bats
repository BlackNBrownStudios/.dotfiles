#!/usr/bin/env bats
# tests/agent-web/tilecast-schema.sh's pinned archive: read from tests/.tilecast, which tests.yml caches
# by the pin, so Forgejo is asked only when the pin moves (ar-13227). curl, cargo, npm and node are stubs.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$BATS_TEST_DIRNAME/../.."
  REPO="$BATS_TEST_TMPDIR/a repo" BIN="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$REPO/tests/agent-web" "$BIN" "$BATS_TEST_TMPDIR/src/tilecast/spec/test"
  cp "$ROOT/tests/agent-web/tilecast-schema.sh" "$REPO/tests/agent-web/"
  echo rev1 >"$REPO/tests/agent-web/tilecast.rev"
  echo checker >"$BATS_TEST_TMPDIR/src/tilecast/spec/test/check.mjs"
  export ARCHIVE="$BATS_TEST_TMPDIR/up.tar.gz" CURL_LOG="$BATS_TEST_TMPDIR/curl.log"
  tar -cz -C "$BATS_TEST_TMPDIR/src" -f "$ARCHIVE" tilecast
  : >"$CURL_LOG"
  # The forge: answers HTTP $FORGE with the archive, 200 by default.
  cat >"$BIN/curl" <<'EOF'
#!/usr/bin/env bash
echo "$*" >>"$CURL_LOG"
while [ $# -gt 0 ]; do [ "$1" != -o ] || out=$2; shift; done
cp "$ARCHIVE" "$out"
printf '%s' "${FORGE:-200}"
EOF
  printf '#!/bin/sh\nexit 0\n' | tee "$BIN/npm" "$BIN/cargo" >/dev/null
  printf '#!/bin/sh\ncat "$1"\n' >"$BIN/node"
  chmod +x "$BIN"/*
  PATH="$BIN:$PATH"
}

schema() { "$REPO/tests/agent-web/tilecast-schema.sh"; }

@test "the archive is fetched once, with no token, and a later run passes while Forgejo is down" {
  run schema
  assert_success
  assert_output checker
  [ "$(wc -l <"$CURL_LOG")" -eq 1 ]
  run cat "$CURL_LOG"
  assert_output --partial '/archive/rev1.tar.gz'
  refute_output --partial Authorization
  # 404 stands for the outage: a 5xx takes the same exit after its retries, which sleep.
  FORGE=404 run schema
  assert_success
  assert_output checker
  [ "$(wc -l <"$CURL_LOG")" -eq 1 ]
  # Negative control: a moved pin has no copy, so it asks the forge and fails.
  echo rev2 >"$REPO/tests/agent-web/tilecast.rev"
  FORGE=404 run schema
  assert_failure
  assert_output --partial 'archive fetch failed (HTTP 404'
  [ ! -e "$REPO/tests/.tilecast/rev2.tar.gz" ]
}

@test "a download that does not unpack is not kept" {
  echo cut >"$ARCHIVE"
  run schema
  assert_failure
  [ ! -e "$REPO/tests/.tilecast/rev1.tar.gz" ]
}

@test "tests.yml caches the kept archive by the pin, just before the step that reads it" {
  run python3 -I - "$ROOT/.github/workflows/tests.yml" <<'EOF'
import sys, yaml
steps = yaml.safe_load(open(sys.argv[1]))["jobs"]["rust"]["steps"]
i = [s.get("name") for s in steps].index("Tilecast schema")
c = steps[i - 1]
print(c["uses"].split("@")[0], c["with"]["path"], c["with"]["key"], c["if"] == steps[i]["if"])
EOF
  assert_success
  assert_output "actions/cache tests/.tilecast tilecast-\${{ hashFiles('tests/agent-web/tilecast.rev') }} True"
}

@test "the job pods' image has zstd, so a cache saved in one is a hit on a hosted runner" {
  # actions/cache hashes the packer into a cache's version: gzip without zstd on PATH, zstd with it.
  run command -v zstd
  assert_success
}
