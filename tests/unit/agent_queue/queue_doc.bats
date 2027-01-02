#!/usr/bin/env bats
# The queue's docs (.local/src/agent-queue/docs/) against the code they describe. Each test reads one section's
# enumerable facts (a state, a verb, a default, a door) and the code that implements it, from the files as text, so
# neither changes unseen: change the code and its section together. Facts that name a private runner conf, route or
# caller are queue_doc_overlay.bats's, which needs the private overlay.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/queue_doc'
  PUB="$(cd "${BATS_TEST_DIRNAME}/../../.." && pwd)"
  DOCS="$PUB/.local/src/agent-queue/docs"
  LEASE="$DOCS/lease.md"
  AQ_STORE="$PUB/.local/src/fleet/src/queue/store.rs"
  AQ_ADMIT="$PUB/.local/src/fleet/src/queue/admit.rs"
  FL="$PUB/.local/src/fleet/src/lease/mod.rs"
}

# The States table's first column, as bare names (`done/<date>/` is done).
doc_states() {
  doc_section "$DOCS/item.md" States | grep -oE '^\| `[a-z]+/' | sed 's/^| `//; s#/$##' | sort
}

@test "Queue states: the States table is agent-queue's live states plus done" {
  local active
  active=$(sed -nE 's/^pub const ACTIVE: \[&str; [0-9]+\] = \[(.*)\];$/\1/p' "$AQ_STORE" | tr -d '",')
  [ -n "$active" ]
  run diff <(doc_states) <(printf '%s\n' $active done | sort)
  assert_success
}

@test "References: every queue doc heading this repo names exists, and one that does not is reported" {
  local t="$BATS_TEST_TMPDIR/refs"
  run doc_refs_broken "$PUB"; assert_success
  mkdir -p "$t/.local/src/agent-queue/docs"
  cp "$DOCS/order.md" "$t/.local/src/agent-queue/docs/"
  printf 'agent-queue/docs/%s\n' 'order.md` "Gates" and "No such part"' > "$t/rules.md"
  printf 'agent-queue/docs/%s\n' 'order.md \"Order and tags\")' > "$t/code.rs"
  run doc_refs_broken "$t"; assert_failure
  assert_output 'code.rs names order.md "Order and tags", a heading it does not have
rules.md names order.md "No such part", a heading it does not have'
}

@test "Admission: the section names admission.json, and its board-only exit is agent-queue's" {
  local body
  grep -qF '`admission.json`' <<<"$(doc_section "$DOCS/admission.md" Admission)" || { echo "admission.md does not name admission.json"; return 1; }
  body=$(doc_section "$DOCS/admission.md" Admission)
  [ "$(grep -oE 'exit [0-9]+, `why: board-only`' <<<"$body" | grep -oE '[0-9]+')" = "$(sed -nE 's/^pub const EX_HELD: i32 = ([0-9]+);.*/\1/p' "$AQ_ADMIT")" ]
}

# native_lease_verbs -- each native fleet-dispatch verb whose module runs `fleet-lease held`, itself or by the shared
# guard (dispatch/adopt.rs `ready`, called with the verb's name).
native_lease_verbs() {
  local v m
  sed -nE 's/^ *\("([a-z-]+)", crate::dispatch::([a-z_]+)::[a-z_]*verb\),?$/\1 \2/p' "$PUB/.local/src/fleet/src/dispatch/verbs.rs" |
    while read -r v m; do if grep -qF -e '&["fleet-lease", "held"]' -e "ready(\"$v\")" -e "lease_held(\"$v\")" -e "lease_gate(\"$v\"," "$PUB/.local/src/fleet/src/dispatch/$m.rs"; then echo "$v"; fi; done
}

@test "Fleet lease: the fleet-dispatch verbs it names are the native verbs that check the lease" {
  local code doc
  # A verb (fleet src/dispatch/verbs.rs) checks the lease in its own module.
  code=$(native_lease_verbs | sort)
  [ -n "$code" ]
  doc=$(grep -m1 -oE '`fleet-dispatch run`[^(]*check the same lease' "$LEASE" |
    grep -oE '`[a-z -]+`' | tr -d '`' | sed 's/^fleet-dispatch //' | sort)
  [ -n "$doc" ] || { echo "lease.md lost its '\`fleet-dispatch run\`, ... check the same lease' sentence"; return 1; }
  run diff <(echo "$doc") <(echo "$code")
  assert_success
}

@test "Fleet lease: the TTL and the no-network margin are fleet-lease's" {
  local body
  body=$(cat "$LEASE")
  [ "$(grep -oE 'TTL [0-9]+ s' <<<"$body" | grep -oE '[0-9]+')" = "$(rust_const TTL_S)" ]
  [ "$(grep -oE 'more than [0-9]+ s from expiry' <<<"$body" | grep -oE '[0-9]+')" = "$(rust_const MARGIN_S)" ]
}

# Doors: the table is the one list of this repo's doors into the fleet. The scanner is tests/helpers/intake_callers.pl.

@test "Doors: every file that files work is a row of the table and every file it names exists; a caller with no row and a row with no file are each reported" {
  local d="$BATS_TEST_TMPDIR/doors.md" gone
  run doors_missing "$PUB" "$DOCS/doors.md"; assert_success
  run doors_gone "$PUB" "$DOCS/doors.md"; assert_success
  gone=$(perl "$PUB/tests/helpers/intake_callers.pl" "$PUB" | sort -u | awk 'NR == 1')
  grep -vF "$gone" "$DOCS/doors.md" > "$d"
  run doors_missing "$PUB" "$d"; assert_failure; assert_output --partial "no Doors row: $gone"
  sed "s#$gone#.local/bin/no-such-door#" "$DOCS/doors.md" > "$d"
  run doors_gone "$PUB" "$d"; assert_failure; assert_output --partial 'names a file that is gone: .local/bin/no-such-door'
}

# A caller reads the writer's exit 4 ("sent to the outbox") as filed (ar-4368).
@test "Doors: no ptask add dies on a nonzero exit, which would fail the run on exit 4" {
  run perl "$PUB/tests/helpers/intake_callers.pl" --exit4 "$PUB"
  assert_success
  assert_output ""
}

@test "Doors: the writer classes name the caller notes-cli derives and the runner name it reads, and the section is the one that says it" {
  local body
  body=$(doc_section "$DOCS/doors.md" Doors)
  grep -qF 'agent-core `caller`' <<<"$body" || { echo "Doors does not name agent-core's caller"; return 1; }
  grep -rqF 'agent_core::caller::current' "$PUB/.local/src/notes-cli/src" || { echo "notes-cli no longer derives the caller"; return 1; }
  grep -qF '`AGENTCTL_NAME`' <<<"$body" || { echo "Doors does not name AGENTCTL_NAME"; return 1; }
  grep -rqF '"AGENTCTL_NAME"' "$PUB/.local/src/notes-cli/src" || { echo "notes-cli no longer reads AGENTCTL_NAME"; return 1; }
}

@test "Proposals: the expiry ask doors.md promises is the one agent-propose sends" {
  grep -qF '(`ask_expiring`)' "$DOCS/doors.md" || { echo "doors.md Proposals no longer names ask_expiring: update this test with it"; return 1; }
  grep -qE '^    fn ask_expiring\(' "$PUB/.local/src/fleet/src/propose.rs" || { echo "agent-propose has no ask_expiring, which doors.md Proposals names"; return 1; }
  grep -qF 'match self.ask_expiring(&r)' "$PUB/.local/src/fleet/src/propose.rs" || { echo "agent-propose sweep no longer asks on expiry"; return 1; }
}

@test "Outbox to board: agent-queue prints the inboxed line it quotes" {
  grep -qF 'inboxed <slug> -> inbox' <<<"$(doc_section "$DOCS/board.md" 'Outbox to board')" || { echo "Outbox to board no longer quotes the inboxed line"; return 1; }
  grep -qF 'format!("inboxed {name} -> inbox")' "$AQ_ADMIT" || { echo "agent-queue (fleet src/queue/admit.rs overflow_said) no longer prints 'inboxed <slug> -> inbox'"; return 1; }
}

@test "Red triage: the routes file is the fleet crate's TRIAGE_ROUTES default, --coverage is a triage flag, routes_unresolved a KPI" {
  grep -qF '`~/.config/agentctl/triage-routes`' <<<"$(doc_section "$DOCS/doors.md" 'Red triage')" || { echo "Red triage no longer names the routes file"; return 1; }
  grep -qF '("TRIAGE_ROUTES", "$HOME/.config/agentctl/triage-routes")' "$PUB/.local/src/fleet/src/triage_files.rs" || { echo "triage_files::SETTINGS (fleet-bench, fleet-dispatch and hub-core read it) no longer defaults TRIAGE_ROUTES to the file Red triage names"; return 1; }
  grep -qF -- '--coverage' "$PUB/.local/src/fleet/src/triage/usage.txt" || { echo "fleet-triage triage has no --coverage"; return 1; }
  grep -qF 'format!("routes_unresolved={n}' "$PUB/.local/src/fleet/src/bench/native/chain_run.rs" || { echo "fleet-bench no longer reports routes_unresolved"; return 1; }
}

# jobs_unnamed <jobs.md>: every runner agent-land files a job item for (`"<runner> {slug}"`) is named in Job items.
jobs_unnamed() {
  local coded r
  coded=$(grep -ohE '"[a-z0-9-]+ \{slug\}"' "$PUB/.local/src/fleet/src/land/run/after.rs" | sed -E 's/^"([a-z0-9-]+) .*/\1/' | sort -u)
  [ -n "$coded" ] || { echo "agent-land files no job item (\"<runner> {slug}\"): the pattern this check reads moved"; return 1; }
  for r in $coded; do
    grep -qxF "$r" <<<"$(job_runners "$1")" || { echo "agent-land files job items for $r, which Job items does not name as \`$r\` (\`agentctl-$r ...\`)"; return 1; }
  done
}

@test "Job items: every runner agent-land files a job for is named there, and one the section drops is reported" {
  run jobs_unnamed "$DOCS/jobs.md"
  assert_success
  sed '/^- `deploy-step` (`agentctl-deploy-step/d' "$DOCS/jobs.md" > "$BATS_TEST_TMPDIR/jobs.md"
  run jobs_unnamed "$BATS_TEST_TMPDIR/jobs.md"
  assert_failure
  assert_output --partial 'agent-land files job items for deploy-step, which Job items does not name'
}
