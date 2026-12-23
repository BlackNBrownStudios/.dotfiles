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

# mem0 as a program: curl answers each call from $REPLIES/<METHOD>, first line the status, the rest the
# body, and logs `<METHOD> <url> <json>`.
ID=11111111-2222-3333-4444-555555555555
mem0_home() {
  stub_sops m0sk_abc
  printf 'MEM0_BASE_URL=https://mem0.test\nMEM0_USER_ID=me\nMEM0_SECRET=/x\n' > "$ENVF"
  export MEM0_ENV="$ENVF" CURL_LOG="$BATS_TEST_TMPDIR/curl.log" REPLIES="$BATS_TEST_TMPDIR/replies"
  mkdir -p "$REPLIES"
  cat > "$BATS_TEST_TMPDIR/bin/curl" <<'EOF'
#!/bin/bash
cat > /dev/null
json=""
while [ $# -gt 0 ]; do
  case "$1" in -X) m=$2; shift ;; --data-binary) json=$2; shift ;; --max-time) t=$2; shift ;; esac
  url=$1; shift
done
echo "$m $url $t $json" >> "$CURL_LOG"
tail -n +2 "$REPLIES/$m"
printf '%s ' "$(head -n 1 "$REPLIES/$m")"
EOF
  chmod +x "$BATS_TEST_TMPDIR/bin/curl"
}
reply() { printf '%s\n%s\n' "$2" "$3" > "$REPLIES/$1"; }

@test "mem0 search prints id, score and text on one line each, and --json the rows" {
  mem0_home
  reply POST 200 '{"results":[{"id":"a","memory":"likes\ntea","score":0.8712},{"id":"b","memory":"no milk"}]}'
  MEM0_TIMEOUT=5 run "$LIB" search -n 3 what drink
  assert_success
  assert_output $'a\t0.87\tlikes tea\nb\tno milk'
  assert_equal "$(cat "$CURL_LOG")" 'POST https://mem0.test/search 5 {"query":"what drink","filters":{"user_id":"me"},"top_k":3}'
  run "$LIB" search --json -- -q
  assert_equal "$(jq -r '.[1].memory' <<<"$output")" "no milk"
}

@test "mem0 fails with no config, no words, no known verb or an option it lacks" {
  mem0_home
  MEM0_ENV="$BATS_TEST_TMPDIR/none" run "$LIB" search q
  assert_failure 1
  assert_output --partial 'no mem0 config'
  for a in "" "search" "list x" "search -n x q" "search --all q" "set $ID" "show a b"; do
    # shellcheck disable=SC2086 # split on purpose
    run "$LIB" $a
    assert_failure 2
  done
  [ ! -e "$CURL_LOG" ]
}

@test "mem0 add stores the fact as written and prints its id, once even when the server errs" {
  mem0_home
  reply POST 200 '{"results":[{"id":"m1","event":"ADD"}]}'
  run "$LIB" add Prefers plain tables
  assert_success
  assert_output m1
  grep -qF '{"messages":[{"role":"user","content":"Prefers plain tables"}],"user_id":"me","infer":false}' "$CURL_LOG"
  reply POST 200 '{"results":[]}'
  run "$LIB" add x
  assert_failure 1
  assert_output --partial "mem0 stored nothing"
  : > "$CURL_LOG"
  reply POST 503 ''
  run "$LIB" add x
  assert_failure 1
  assert_output --partial "HTTP 503"
  assert_equal "$(wc -l < "$CURL_LOG")" 1
}

@test "mem0 search tries a busy server again, up to MEM0_TRIES in all" {
  mem0_home
  printf '#!/bin/sh\necho "$1" >> "$SLEEPS"\n' > "$BATS_TEST_TMPDIR/bin/sleep"
  chmod +x "$BATS_TEST_TMPDIR/bin/sleep"
  export SLEEPS="$BATS_TEST_TMPDIR/sleeps"
  reply POST "429 9" ''
  run "$LIB" search q
  assert_failure 1
  assert_output --partial "HTTP 429"
  assert_equal "$(wc -l < "$CURL_LOG")" 3
  assert_equal "$(tr '\n' ' ' < "$SLEEPS")" "5 5 "
  reply POST 500 ''
  MEM0_TRIES=1 run "$LIB" search q
  assert_equal "$(wc -l < "$CURL_LOG")" 4
}

@test "mem0 show fails on an id the server answers with null" {
  mem0_home
  reply GET 200 "{\"id\":\"$ID\",\"memory\":\"likes tea\"}"
  run "$LIB" show "$ID"
  assert_output "$ID"$'\tlikes tea'
  reply GET 200 null
  run "$LIB" show "$ID"
  assert_failure 1
  assert_output "no memory $ID"
}

@test "mem0 drop deletes one memory and prints it, and never sends a call for a word that is no id" {
  mem0_home
  reply GET 200 "{\"id\":\"$ID\",\"memory\":\"likes tea\"}"
  reply DELETE 200 '{}'
  run "$LIB" drop "$ID"
  assert_success
  assert_output "$ID"$'\tlikes tea'
  grep -q "^DELETE https://mem0.test/memories/$ID " "$CURL_LOG"
  : > "$CURL_LOG"
  for bad in "?user_id=me" "../search" "$ID/x"; do
    run "$LIB" drop "$bad"
    assert_failure 1
    assert_output --partial "is no memory id"
  done
  [ ! -s "$CURL_LOG" ]
}

@test "mem0 add and set keep an option inside the fact, and refuse a blank one" {
  mem0_home
  reply POST 200 "{\"results\":[{\"event\":\"ADD\",\"id\":\"$ID\"}]}"
  reply GET 200 "{\"id\":\"$ID\",\"memory\":\"likes tea\"}"
  reply PUT 200 '{}'
  run "$LIB" add Always pass --json to gh
  assert_success
  grep -qF 'Always pass --json to gh' "$CURL_LOG"
  run "$LIB" set "$ID" head -n 5 is the default
  assert_success
  grep -qF 'head -n 5 is the default' "$CURL_LOG"
  : > "$CURL_LOG"
  for blank in "" "  "; do
    run "$LIB" set "$ID" "$blank"
    assert_failure 2
    run "$LIB" add "$blank"
    assert_failure 2
  done
  run "$LIB" drop --json "$ID"
  assert_failure 2
  [ ! -s "$CURL_LOG" ]
}
