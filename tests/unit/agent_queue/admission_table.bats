#!/usr/bin/env bats
# admission.json (ar-6692, plan fleet-code P3): the one table of every intake exemption. agent-queue reads it
# through the fleet crate (src/queue/admission.rs, `agent-queue store admission-exempt`) and notes-cli through src/admission.rs; both ask by row id and treat a
# row that is absent or inactive as no exemption. This file pins the table against the code that reads it:
#   (a) every row has the fields a reader of the table needs, and an id once;
#   (b) every id the code names is a row, and every row is named by the code: no dead row, no silent skip;
#   (c) a row turned off removes its skip (a negative control through the crate's reader);
#   (d) the real file, the private overlay's copy, has every id of the fixture the tests read, and so every id
#       the code names (skipped where the overlay is absent, as in public CI; the private repo's workflow runs it
#       where it is). It may hold a row the code does not name yet: a new id's row lands in the private repo
#       first, and agent-land's overlay_gate holds the public PR that names it until then (hc-1859), so
#       private main is never red between the two; a retired id leaves the code and the fixture first.
# Each check takes the file as an argument, so a negative control runs it on a planted copy.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/private'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../../.." && pwd)"
  FIXTURE="$REPO_ROOT/tests/fixtures/admission/admission.json"
  PRIVATE="${DOTFILES_PRIVATE:-$HOME/.dotfiles-private}"
  REAL="$PRIVATE/.config/agentctl/admission.json"
  AQ_BIN="$REPO_ROOT/.local/bin/agent-queue"
}

# check_schema <file> -> each problem, one a line; none when the table is well formed
check_schema() {
  jq -r '
    (if .version == 1 then empty else "version is not 1" end),
    (.exemptions | if type == "array" and length > 0 then empty else "exemptions is not a non-empty array" end),
    (.exemptions[]? | . as $r
      | ["id", "layer", "who", "trigger", "skips", "reason", "owner"][]
      | select(($r[.] | type) != "string" or ($r[.] | length) == 0) | "row \($r.id // "?"): no \(.)"),
    (.exemptions[]? | select((.active | type) != "boolean") | "row \(.id // "?"): active is not a boolean"),
    (.exemptions | group_by(.id)[] | select(length > 1) | "id \(.[0].id) is listed twice")' "$1"
}

# ids_in_code -> every row id the readers name: `admission_exempt <id>` in a shell tool, the PULL_ ids of the fleet crate's
# admission.rs (each is read by pull_ok through its signal table), and the quoted ids in notes-cli's admission.rs
ids_in_code() {
  {
    grep -rhoE 'admission_exempt (aq|notes)-[a-z0-9-]+' "$REPO_ROOT/.local/bin" "$REPO_ROOT/.local/lib" "$REPO_ROOT/.local/src" --include='*.sh' --include='agent-queue' --include='agentctl-*' 2>/dev/null | cut -d' ' -f2
    sed -nE 's/^pub const PULL_[A-Z_]+: &str = "(aq-[a-z0-9-]+)";.*/\1/p' "$REPO_ROOT/.local/src/fleet/src/queue/admission.rs"
    # a Rust id counts once its constant is read outside admission.rs, not for being defined there
    local name id src="$REPO_ROOT/.local/src/notes-cli/src"
    while read -r name id; do
      grep -rqE "admission::$name\\b" "$src" --include='*.rs' --exclude=admission.rs && echo "$id"
    done < <(sed -nE 's/^pub const ([A-Z_]+): &str = "((aq|notes)-[a-z0-9-]+)";.*/\1 \2/p' "$src/admission.rs")
  } | sort -u
}

# row_ids <file>
row_ids() { jq -r '.exemptions[].id' "$1" | sort -u; }

# check_ids <file> -> each id the code names that is no row, and each row nothing names
check_ids() {
  local code rows
  code="$(ids_in_code)"; rows="$(row_ids "$1")"
  comm -23 <(echo "$code") <(echo "$rows") | sed 's/^/the code names no row: /'
  comm -13 <(echo "$code") <(echo "$rows") | sed 's/^/no code names row: /'
}

@test "the fixture table is well formed: every field, an id once, active a boolean" {
  run check_schema "$FIXTURE"
  assert_output ''
}

@test "negative control: a row with no trigger, a repeated id and a non-boolean active fail the schema check" {
  jq '.exemptions += [(.exemptions[0] | del(.trigger)), (.exemptions[1] | .active = "yes")]' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_schema "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'no trigger'
  assert_output --partial 'active is not a boolean'
  assert_output --partial 'is listed twice'
}

@test "every id the code names is a row of the table, and every row is named by the code" {
  run check_ids "$FIXTURE"
  assert_output ''
}

@test "negative control: a row nothing names, and an id with no row, are both reported" {
  jq '.exemptions += [(.exemptions[0] | .id = "aq-pull-planted")] | .exemptions |= map(select(.id != "aq-pull-plan"))' "$FIXTURE" >"$BATS_TEST_TMPDIR/t.json"
  run check_ids "$BATS_TEST_TMPDIR/t.json"
  assert_output --partial 'no code names row: aq-pull-planted'
  assert_output --partial 'the code names no row: aq-pull-plan'
}

@test "the crate's reader: a row is an exemption only while it is listed and active, and a missing table exempts nothing" {
  AGENT_ADMISSION_FILE="$FIXTURE" run "$AQ_BIN" store admission-exempt aq-pull-running
  assert_success
  AGENT_ADMISSION_FILE="$FIXTURE" run "$AQ_BIN" store admission-exempt aq-pull-nothing
  assert_failure
  jq '(.exemptions[] | select(.id == "aq-pull-running") | .active) = false' "$FIXTURE" >"$BATS_TEST_TMPDIR/off.json"
  AGENT_ADMISSION_FILE="$BATS_TEST_TMPDIR/off.json" run "$AQ_BIN" store admission-exempt aq-pull-running
  assert_failure
  AGENT_ADMISSION_FILE="$BATS_TEST_TMPDIR/none.json" run "$AQ_BIN" store admission-exempt aq-pull-running
  assert_failure
  assert_output --partial 'is unreadable, so no intake exemption applies'
}

@test "agent-queue admission --exemptions prints a line for each row, on or off" {
  jq '(.exemptions[] | select(.id == "aq-pull-plan") | .active) = false' "$FIXTURE" >"$BATS_TEST_TMPDIR/off.json"
  AGENT_ADMISSION_FILE="$BATS_TEST_TMPDIR/off.json" run "$REPO_ROOT/.local/src/agent-queue/agent-queue" admission --exemptions
  assert_success
  [ "${#lines[@]}" = "$(jq '.exemptions | length' "$FIXTURE")" ] || fail "a line per row: $output"
  assert_line --regexp '^aq-pull-plan	off	'
  assert_line --regexp '^aq-pull-running	on	'
}

# check_real <file> -> each fixture id the real table lacks; a row the fixture lacks is one landed ahead of its code
check_real() { comm -23 <(row_ids "$FIXTURE") <(row_ids "$1") | sed 's/^/the real table has no row: /'; }

@test "the real table (the private overlay's copy) holds every fixture id and is well formed; a row ahead of the code is no failure" {
  has_private || skip "private: $PRIVATE is not a checkout, admission.json unchecked"
  [ -f "$REAL" ] || fail "no $REAL: the overlay must carry the table the tools read"
  run check_schema "$REAL"
  assert_output ''
  run check_real "$REAL"
  assert_output ''
}

@test "negative control: a real table missing a fixture id is reported, and one with a row ahead of the code is not" {
  jq '.exemptions |= map(select(.id != "aq-pull-plan"))' "$FIXTURE" >"$BATS_TEST_TMPDIR/behind.json"
  run check_real "$BATS_TEST_TMPDIR/behind.json"
  assert_output 'the real table has no row: aq-pull-plan'
  jq '.exemptions += [(.exemptions[0] | .id = "aq-pull-ahead")]' "$FIXTURE" >"$BATS_TEST_TMPDIR/ahead.json"
  run check_real "$BATS_TEST_TMPDIR/ahead.json"
  assert_output ''
}
