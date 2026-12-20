#!/usr/bin/env bats
# fleet-dispatch/docs/contract.md leads each behaviour bullet with the verb it describes. Each
# verb it names must be one fleet-dispatch dispatches, a bash case or a native verb (fleet
# src/dispatch/verbs.rs), so a renamed verb fails here. Public: runs
# in CI without the private overlay (the low-water check against the agentctl conf is in
# queue_doc.bats, which needs it).

setup() {
  load "../vendor/bats-support/load"
  load "../vendor/bats-assert/load"
  PUB="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  DOC="$PUB/.local/src/fleet-dispatch/docs/contract.md"
  FDS=("$PUB/.local/src/fleet-dispatch/fleet-dispatch" "$PUB"/.local/src/fleet-dispatch/lib/*.sh)
  NATIVE="$PUB/.local/src/fleet/src/dispatch/verbs.rs"
}

@test "contract.md: each verb a bullet leads with is a fleet-dispatch verb" {
  local verbs v
  verbs=$(grep -oE '^- `[a-z-]+[ `]' "$DOC" | sed -E 's/^- `//; s/[ `]$//')
  [ -n "$verbs" ]
  for v in $verbs; do
    grep -qE "^    $v\) " "${FDS[@]}" || grep -qF "(\"$v\", " "$NATIVE" || { echo "fleet-dispatch has no verb: $v"; return 1; }
  done
}

@test "contract.md negative control: a verb that is not dispatched fails the same match" {
  run grep -qE "^    not-a-verb\) " "${FDS[@]}"
  assert_failure
  run grep -qF '("not-a-verb", ' "$NATIVE"
  assert_failure
  run grep -qF '("adopt-prs", ' "$NATIVE"
  assert_success
}
