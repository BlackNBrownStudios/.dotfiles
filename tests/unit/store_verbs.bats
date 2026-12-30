#!/usr/bin/env bats
# The list store registry (.config/notes/stores.json) and its check (.local/bin/store-verbs-check):
# the registry part on the real tree, then negative controls, each on a small registry and a stub
# CLI built here. The probe on the real CLIs is integ/store_verbs_live.bats, in the notes job.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  CHECK="$REPO_ROOT/.local/bin/store-verbs-check"
  BIN="$BATS_TEST_TMPDIR/bin"
  REG="$BATS_TEST_TMPDIR/stores.json"
  mkdir -p "$BIN"
  # A stub CLI whose help lists add, list and remove; it exits 2 on --help, as some CLIs do.
  printf '#!/bin/sh\nprintf "Commands:\\n  add     append\\n  list    the lines\\n  remove  take one out\\n"\nexit 2\n' >"$BIN/stubcli"
  chmod +x "$BIN/stubcli"
  export PATH="$BIN:$PATH"
  TODAY=2027-01-01
}

# reg <verbs json> <quarantine json> [pin] [extra store fields]: a registry with one store, `lines`.
reg() {
  local pin=${3:-$(jq '[.[].gaps[][]] | length' <<<"$2")}
  cat >"$REG" <<JSON
{"verbs": ["add", "list", "drop"], "quarantine_max_days": 14, "quarantine_pinned": $pin,
 "stores": {"lines": {"holds": "test lines", "help": ["stubcli", "--help"], "line": "^  {verb}(\\\\s|$)", "verbs": $1 ${4:-}}},
 "quarantine": $2}
JSON
}

# One quarantine group: the row that closes the gaps, its owner, expiry and why, and the gaps by store.
q() { printf '[{"row": "ar-1", "owner": "agent", "expires": "2027-01-10", "why": "P2 adds it", "gaps": {"lines": [%s]}}]' "$1"; }
Q_DROP=$(q '"drop"')

@test "store-verbs-check passes the real registry: every verb mapped or quarantined, the pin, no expiry past" {
  run "$CHECK" check --registry
  assert_success
  assert_output --partial "ok:"
}

@test "store-verbs-check passes a complete fixture, the probe ignoring the help's exit" {
  reg '{"add": "add", "list": "list"}' "$Q_DROP"
  run "$CHECK" check --file "$REG" --today "$TODAY"
  assert_success
  assert_output --partial "ok: 1 stores, 1 verbs quarantined"
}

@test "store-verbs-check fails a verb neither mapped nor quarantined" {
  reg '{"add": "add", "list": "list"}' '[]'
  run "$CHECK" check --registry --file "$REG" --today "$TODAY"
  assert_failure
  assert_output --partial "lines.drop: missing"
}

@test "store-verbs-check fails a mapped verb the CLI's help does not list" {
  reg '{"add": "add", "list": "list", "drop": "drop"}' '[]'
  run "$CHECK" check --probe --file "$REG" --today "$TODAY"
  assert_failure
  assert_output --partial "lines.drop: \`stubcli --help\` lists no \`drop\`"
  # The same verb under the store's own word passes.
  reg '{"add": "add", "list": "list", "drop": "remove"}' '[]'
  run "$CHECK" check --probe --file "$REG" --today "$TODAY"
  assert_success
}

@test "store-verbs-check fails a verb both mapped and quarantined" {
  reg '{"add": "add", "list": "list", "drop": "remove"}' "$Q_DROP"
  run "$CHECK" check --registry --file "$REG" --today "$TODAY"
  assert_failure
  assert_output --partial "lines.drop: mapped to \`remove\` and quarantined"
}

@test "store-verbs-check fails a quarantine past its expiry, set too far out, or with no owner or row" {
  reg '{"add": "add", "list": "list"}' "$Q_DROP"
  run "$CHECK" check --registry --file "$REG" --today 2027-01-11
  assert_failure
  assert_output --partial "expired 2027-01-10"
  run "$CHECK" check --registry --file "$REG" --today 2026-12-20
  assert_failure
  assert_output --partial "more than 14 days out"
  reg '{"add": "add", "list": "list"}' '[{"expires": "2027-01-10", "why": "w", "gaps": {"lines": ["drop"]}}]'
  run "$CHECK" check --registry --file "$REG" --today "$TODAY"
  assert_failure
  assert_output --partial "no owner"
  assert_output --partial "no board row"
}

@test "store-verbs-check fails a pin that does not count the quarantine" {
  reg '{"add": "add", "list": "list"}' "$Q_DROP" 2
  run "$CHECK" check --registry --file "$REG" --today "$TODAY"
  assert_failure
  assert_output --partial "quarantine_pinned is 2 but 1 gaps"
}

@test "store-verbs-check exits 2, not a traceback, on a registry or date it cannot read" {
  printf 'not json' >"$REG"
  run "$CHECK" check --file "$REG"
  assert_failure 2
  assert_output --partial "cannot read the registry"
  refute_output --partial "Traceback"
  reg '{"add": "add", "list": "list"}' '["drop"]' 0
  run "$CHECK" check --registry --file "$REG" --today "$TODAY"
  assert_failure 1
  assert_output --partial "quarantine[0]: not a group"
  run "$CHECK" list --file "$REG"
  assert_success
  run "$CHECK" check --file "$REG" --today 2027-13-01
  assert_failure 2
  refute_output --partial "Traceback"
}

@test "the verbs table in stores.md names exactly the registry's contract verbs, in order" {
  local doc reg
  doc=$(sed -nE 's/^\| `([a-z]+)[ `].*/\1/p' "$REPO_ROOT/.local/src/docs/stores.md" | paste -sd' ')
  reg=$(jq -r '.verbs | join(" ")' "$REPO_ROOT/.config/notes/stores.json")
  assert_equal "$doc" "$reg"
}

@test "store-verbs-check fails a CLI missing from PATH, and probes one from another repo only with --all-repos" {
  reg '{"add": "add", "list": "list", "drop": "remove"}' '[]'
  sed -i 's/"stubcli"/"nosuchcli"/' "$REG"
  run "$CHECK" check --probe --file "$REG" --today "$TODAY"
  assert_failure
  assert_output --partial "lines: \`nosuchcli\` is not on PATH"
  reg '{"add": "add", "list": "list", "drop": "remove"}' '[]' 0 ', "repo": "dotfiles-private"'
  sed -i 's/"stubcli"/"nosuchcli"/' "$REG"
  run "$CHECK" check --probe --file "$REG" --today "$TODAY"
  assert_success
  assert_output --partial "lines: not probed"
  run "$CHECK" check --probe --all-repos --file "$REG" --today "$TODAY"
  assert_failure
  assert_output --partial "lines: \`nosuchcli\` is not on PATH"
}
