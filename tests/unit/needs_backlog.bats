#!/usr/bin/env bats
# needs-backlog: more than the bound waiting on the human trips and names the biggest kind; the
# bound itself stays quiet; a hub that cannot be read is never all clear.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  # hub answers from $SANDBOX/needs.json; a missing file is a hub that fails
  cat > "$SANDBOX/bin/hub" <<HUB
#!/usr/bin/env bash
cat "$SANDBOX/needs.json" 2>/dev/null
HUB
  chmod +x "$SANDBOX/bin/hub"
}

# needs <approvals> <questions> <sessions>: a fixture whose headline is their sum
needs() {
  jq -n --argjson a "$1" --argjson q "$2" --argjson s "$3" '
    def rep($n; f): [range(0; $n)] | map(f);
    {figures: {needs_headline: ($a + $q + $s)},
     needs: (rep($a; {kind: "ask", need: "ask", ask: {kind: "approval"}})
           + rep($q; {kind: "ask", need: "ask", ask: {kind: "question"}})
           + rep($s; {kind: "session", need: "turn"}))}' > "$SANDBOX/needs.json"
}

@test "31 waiting trips and names the biggest kind" {
  needs 16 10 5
  run "$REPO_ROOT/.local/bin/needs-backlog"
  assert_failure 1
  assert_line --index 0 '  16  approval'
  assert_line --index -1 '31 things wait on the human (bound 30); biggest kind: approval (16)'
}

@test "30 waiting stays quiet" {
  needs 16 10 4
  run "$REPO_ROOT/.local/bin/needs-backlog"
  assert_success
  assert_line --index -1 '30 things wait on the human (bound 30)'
}

@test "--max moves the bound" {
  needs 3 2 0
  run "$REPO_ROOT/.local/bin/needs-backlog" --max 4
  assert_failure 1
  assert_line --index -1 '5 things wait on the human (bound 4); biggest kind: approval (3)'
}

@test "an empty list is zero, not an error" {
  needs 0 0 0
  run "$REPO_ROOT/.local/bin/needs-backlog"
  assert_success
  assert_output '0 things wait on the human (bound 30)'
}

@test "a hub that fails or prints no figure exits 2, never all clear" {
  run "$REPO_ROOT/.local/bin/needs-backlog"
  assert_failure 2
  echo 'not json' > "$SANDBOX/needs.json"
  run "$REPO_ROOT/.local/bin/needs-backlog"
  assert_failure 2
  echo '{"needs":[]}' > "$SANDBOX/needs.json"
  run "$REPO_ROOT/.local/bin/needs-backlog"
  assert_failure 2
  echo '{"figures":{"needs_headline":"n/a"},"needs":[]}' > "$SANDBOX/needs.json"
  run "$REPO_ROOT/.local/bin/needs-backlog"
  assert_failure 2
  echo '{"figures":{"needs_headline":45},"needs":[]}' > "$SANDBOX/needs.json"
  run "$REPO_ROOT/.local/bin/needs-backlog"
  assert_failure 2
  echo '{"errors":["asks unreadable"],"figures":{"needs_headline":0},"needs":[]}' > "$SANDBOX/needs.json"
  run "$REPO_ROOT/.local/bin/needs-backlog"
  assert_failure 2
}

@test "a bound that is not a count, or a flag with no value, is a usage error" {
  run "$REPO_ROOT/.local/bin/needs-backlog" --max lots
  assert_failure 64
  run "$REPO_ROOT/.local/bin/needs-backlog" --max
  assert_failure 64
}
