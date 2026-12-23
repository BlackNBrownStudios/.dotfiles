#!/usr/bin/env bats
# mem0.sh: the one mem0 config reader and the one key reader. sops is stubbed, no network.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  LIB="$BATS_TEST_DIRNAME/../../.local/lib/mem0.sh"
  ENVF="$BATS_TEST_TMPDIR/mem0.env"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  unset MEM0_BASE_URL MEM0_USER_ID MEM0_SECRET MEM0_ENV
}

stub_sops() { printf '#!/bin/sh\necho "MEM0_API_KEY: \\"%s\\""\n' "$1" > "$BATS_TEST_TMPDIR/bin/sops"; chmod +x "$BATS_TEST_TMPDIR/bin/sops"; }

@test "mem0_load exports the three names, expanding \$HOME in the secret path" {
  printf 'MEM0_BASE_URL=https://mem0.test\nMEM0_USER_ID=me\nMEM0_SECRET=$HOME/s.yaml\n' > "$ENVF"
  run bash -c ". '$LIB'; mem0_load '$ENVF' && bash -c 'echo \$MEM0_BASE_URL \$MEM0_USER_ID \$MEM0_SECRET'"
  assert_success
  assert_output "https://mem0.test me $HOME/s.yaml"
}

@test "mem0_load honours MEM0_ENV, and names a missing file or a missing variable" {
  printf 'MEM0_BASE_URL=https://mem0.test\nMEM0_USER_ID=me\n' > "$ENVF"
  MEM0_ENV="$ENVF" run bash -c ". '$LIB'; mem0_load"
  assert_failure
  assert_output --partial "needs MEM0_BASE_URL, MEM0_USER_ID and MEM0_SECRET"
  run bash -c ". '$LIB'; mem0_load '$BATS_TEST_TMPDIR/none'"
  assert_failure
  assert_output --partial "no mem0 config at $BATS_TEST_TMPDIR/none"
}

@test "mem0_key prints an m0sk_ key and refuses anything else" {
  stub_sops m0sk_abc
  MEM0_SECRET=/x run bash -c ". '$LIB'; mem0_key"
  assert_success
  assert_output m0sk_abc
  stub_sops "rbw login password"
  MEM0_SECRET=/x run bash -c ". '$LIB'; mem0_key"
  assert_failure
  assert_output --partial "no mem0 key could be read from /x"
}

@test "mem0_curl_auth sends the key, and the Access pair only when the secret holds both" {
  stub_sops m0sk_abc
  MEM0_SECRET=/x run bash -c ". '$LIB'; mem0_curl_auth"
  assert_success
  assert_output 'header = "X-API-Key: m0sk_abc"'
  printf '#!/bin/sh\necho "MEM0_API_KEY: \\"m0sk_abc\\""\necho "CF_ACCESS_CLIENT_ID: \\"id.access\\""\necho "CF_ACCESS_CLIENT_SECRET: \\"s3c\\""\n' > "$BATS_TEST_TMPDIR/bin/sops"
  MEM0_SECRET=/x run bash -c ". '$LIB'; mem0_curl_auth"
  assert_success
  assert_output 'header = "X-API-Key: m0sk_abc"
header = "CF-Access-Client-Id: id.access"
header = "CF-Access-Client-Secret: s3c"'
  stub_sops "not a key"
  MEM0_SECRET=/x run bash -c ". '$LIB'; mem0_curl_auth"
  assert_failure
}

# .ai-rc is sourced by every interactive shell: only the key may reach the environment.
ai_rc_home() {
  H="$BATS_TEST_TMPDIR/home"
  mkdir -p "$H/.local/lib" "$H/.config/agentctl"
  cp "$LIB" "$H/.local/lib/"
  printf 'MEM0_BASE_URL=https://mem0.test\nMEM0_USER_ID=me\nMEM0_SECRET=%s/s.yaml\n' "$H" > "$H/.config/agentctl/mem0.env"
}

@test ".ai-rc exports only MEM0_API_KEY, and no mem0 function or name" {
  ai_rc_home
  stub_sops m0sk_abc
  for sh in bash zsh; do
    command -v "$sh" >/dev/null || continue
    run env -u MEM0_API_KEY HOME="$H" "$sh" -c ". '$BATS_TEST_DIRNAME/../../.ai-rc' >/dev/null 2>&1; echo \"key=\${MEM0_API_KEY:-} url=\${MEM0_BASE_URL:-} user=\${MEM0_USER_ID:-}\"; type mem0_key >/dev/null 2>&1 && echo leaked-fn"
    assert_output "key=m0sk_abc url= user="
  done
}

@test ".ai-rc leaves MEM0_API_KEY unset when the key cannot be read" {
  ai_rc_home
  stub_sops "not a key"
  run env -u MEM0_API_KEY HOME="$H" bash -c ". '$BATS_TEST_DIRNAME/../../.ai-rc' >/dev/null 2>&1; echo \"key=\${MEM0_API_KEY:-}\""
  assert_output "key="
}

@test "run as a program, mem0.sh search loads the config and prints each memory; it fails with no config or no query" {
  stub_sops m0sk_abc
  printf 'MEM0_BASE_URL=https://mem0.test\nMEM0_USER_ID=me\nMEM0_SECRET=/x\n' > "$ENVF"
  cat > "$BATS_TEST_TMPDIR/bin/curl" <<'EOF'
#!/bin/sh
echo "$*" >> "$CURL_LOG"
while [ $# -gt 0 ]; do [ "$1" = -o ] && out=$2; shift; done
echo '{"results":[{"memory":"likes tea"},{"memory":"no milk"}]}' > "$out"
printf 200
EOF
  chmod +x "$BATS_TEST_TMPDIR/bin/curl"
  export CURL_LOG="$BATS_TEST_TMPDIR/curl.log"
  MEM0_ENV="$ENVF" MEM0_TIMEOUT=5 run bash "$LIB" search "what drink" 3
  assert_success
  assert_output $'likes tea\nno milk'
  run cat "$CURL_LOG"
  assert_output --partial '--max-time 5'
  assert_output --partial '"query":"what drink"'
  assert_output --partial '"top_k":3'
  MEM0_ENV="$BATS_TEST_TMPDIR/none" run bash "$LIB" search q
  assert_failure
  assert_output --partial 'no mem0 config'
  run bash "$LIB" search
  assert_failure 2
}
