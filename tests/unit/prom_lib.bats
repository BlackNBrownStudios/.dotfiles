#!/usr/bin/env bats
# .local/lib/prom.sh is sourced from zsh as well as bash. zsh ties some lower-case names to its own
# state (path to PATH, status to $?), so a function local by one of those names breaks a zsh caller:
# `local path` in _prom_get emptied PATH and every query failed (ar-2000-prom-zsh). CI has no zsh,
# so this reads the source.

setup() {
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
}

@test "prom.sh declares no local zsh ties to its own state" {
  run grep -nE '^\s*local\b[^#]*\b(path|status|argv|options|commands|functions|aliases|parameters|pipestatus|fpath|cdpath|manpath|module_path)\b' "$ROOT/.local/lib/prom.sh"
  [ "$status" -eq 1 ]
}

@test "the guard above trips on a zsh tie (negative control)" {
  printf 'f() {\n  local path=$1 out\n}\n' > "$BATS_TEST_TMPDIR/bad.sh"
  run grep -nE '^\s*local\b.*\b(path|status|argv)\b' "$BATS_TEST_TMPDIR/bad.sh"
  [ "$status" -eq 0 ]
}

# vm_q reads VictoriaMetrics over curl at CC_VM_URL, so a fleet host with no kube context reads it (ar-10574).
vm_setup() {
  export HOME="$BATS_TEST_TMPDIR" PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "%s/curl.log"\necho "{\\"status\\":\\"success\\",\\"data\\":{\\"result\\":[]}}"\n' "$BATS_TEST_TMPDIR" > "$BATS_TEST_TMPDIR/bin/curl"
  chmod +x "$BATS_TEST_TMPDIR/bin/curl"
}

@test "vm_q queries CC_VM_URL's /api/v1/query over curl, with the time when given" {
  vm_setup
  run bash -c "CC_VM_URL=http://vm.test; . '$ROOT/.local/lib/prom.sh'; vm_q 'up{a=\"b\"}' 1700000000 | jq -r .status"
  [ "$status" -eq 0 ]
  [ "$output" = success ]
  run cat "$BATS_TEST_TMPDIR/curl.log"
  [[ "$output" == *"-G http://vm.test/api/v1/query --data-urlencode query=up{a=\"b\"} --data-urlencode time=1700000000"* ]]
}

@test "vm_q with no CC_VM_URL is rc 1 and asks nothing" {
  vm_setup
  run bash -c "unset CC_VM_URL; . '$ROOT/.local/lib/prom.sh'; vm_q up"
  [ "$status" -eq 1 ]
  [ ! -e "$BATS_TEST_TMPDIR/curl.log" ]
}

@test "prom.sh reads no store through kubectl" {
  run grep -n 'kubectl' "$ROOT/.local/lib/prom.sh"
  [ "$status" -eq 1 ]
}
