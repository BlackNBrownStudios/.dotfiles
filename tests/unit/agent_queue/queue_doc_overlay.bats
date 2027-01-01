#!/usr/bin/env bats
# The facts of the queue's docs (.local/src/agent-queue/docs/) that only the private overlay can settle: the runner
# confs, triage routes and runbook headings they name, the overlay's own doors (its QUEUE.md "Doors"), and the rows of
# its ARCHITECTURE.md that link here. queue_doc.bats holds the rest. Skipped where the overlay is absent (this repo's
# CI); the private repo runs it through .github/workflows/queue-doc.yml, where no case may skip (ar-4243).

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/queue_doc'
  PUB="$(cd "${BATS_TEST_DIRNAME}/../../.." && pwd)"
  PRIV="${QUEUE_DOC_PRIVATE_REPO:-${ACCOUNT_HOME:-/nonexistent}/.dotfiles-private}"
  INDEX="$PRIV/.config/agentctl/QUEUE.md"
  [ -f "$INDEX" ] || skip "no private overlay at $PRIV"
  ARCH="$PRIV/.config/agentctl/ARCHITECTURE.md"
  DOCS="$PUB/.local/src/agent-queue/docs"
  LEASE="$DOCS/lease.md"
  FL="$PUB/.local/src/fleet/src/lease/mod.rs"
}

@test "Fleet lease: the lanes with no conf are the units gated on fleet-lease by name" {
  local units doc verbs
  # A word fleet-lease dispatches as its own verb (`fleet-lease held` gates agent-mqtt-bar.service) is
  # no lane: only its last arm, cmd_gate, takes a lane name. The verbs are its VERBS const.
  verbs=$(sed -n '/^const VERBS: /,/;$/p' "$FL" | grep -oE '"[a-z][a-z0-9-]*"' | tr -d '"')
  [ -n "$verbs" ] || { echo "found no VERBS in fleet-lease"; return 1; }
  units=$(for r in "$PUB" "$PRIV"; do
    git -C "$r" ls-files -z '.config/systemd/user/*.service' | (cd "$r" && xargs -0 cat)
  done | sed -nE 's#^ExecCondition=%h/\.local/bin/fleet-lease ([a-z0-9-]+)$#\1#p; s#^ExecStart=.*if %h/\.local/bin/fleet-lease ([a-z0-9-]+); then .*#\1#p' |
    grep -vxF -f <(echo "$verbs") | sort -u)
  [ -n "$units" ]
  doc=$(grep -m1 -oE 'A lane with no conf \([^)]*\)' "$LEASE" |
    sed -E 's/.*\(//; s/\)$//' | tr ',' '\n' | tr -d ' ' | sort)
  [ -n "$doc" ] || { echo "lease.md lost its 'A lane with no conf (...)' list"; return 1; }
  run diff <(echo "$doc") <(echo "$units")
  assert_success
}

@test "Fleet lease: the persistent singletons it names are fleet-lease's UNITS plus the persistent singleton confs" {
  local code doc
  code=$({
    rust_const UNITS | tr -d '"' | tr ' ' '\n' | sed 's/\.service$//'
    for f in "$PRIV"/.config/agentctl/agents/*.conf; do
      grep -qE '^KIND=["'\'']?persistent' "$f" && ! grep -qE '^SCOPE=["'\'']?every-node' "$f" && basename "$f" .conf
    done
  } | grep -v '^$' | sort -u)
  [ -n "$code" ]
  doc=$(grep -m1 -oE 'the persistent singletons \([^)]*\)' "$LEASE" |
    sed -E 's/.*\(//; s/\)$//' | tr ',' '\n' | tr -d ' ' | sort)
  [ -n "$doc" ] || { echo "lease.md lost its 'the persistent singletons (...)' list"; return 1; }
  run diff <(echo "$doc") <(echo "$code")
  assert_success
}

@test "Doors: every overlay file that files work is a row of its QUEUE.md, and every file a row names exists" {
  run doors_missing "$PRIV" "$INDEX"
  assert_success
  run doors_gone "$PRIV" "$INDEX"
  assert_success
}

@test "Doors: no overlay ptask add dies on a nonzero exit, which would fail the run on exit 4" {
  run perl "$PUB/tests/helpers/intake_callers.pl" --exit4 "$PRIV"
  assert_success
  assert_output ""
}

@test "Flows: every queue doc anchor ARCHITECTURE.md names is a heading that exists" {
  local refs ref slugs
  refs=$(grep -oE 'agent-queue/docs/[a-z-]+\.md#[a-z0-9_-]+' "$ARCH" | sed 's#.*/##' | sort -u)
  [ -n "$refs" ] || { echo "ARCHITECTURE.md links no queue doc heading"; return 1; }
  for ref in $refs; do
    slugs=$(grep -E '^#{1,4} ' "$DOCS/${ref%%#*}" | sed -E 's/^#+ //' | tr 'A-Z' 'a-z' | sed -E 's/[^a-z0-9 _-]//g; s/ /-/g')
    grep -qxF "${ref#*#}" <<<"$slugs" || { echo "ARCHITECTURE.md names $ref, which is no heading"; return 1; }
  done
}

@test "Flows: the intake rows are in ARCHITECTURE.md, each at the heading that defines it" {
  local a
  for a in doors.md#doors board.md#outbox-to-board doors.md#red-triage doors.md#alert-ownership; do
    grep -qF "agent-queue/docs/$a" "$ARCH" || { echo "ARCHITECTURE.md has no Flows row for $a"; return 1; }
  done
}

# outbox_named <doc> <priv>: every `agents/<name>.conf` Outbox to board names is a runner conf.
outbox_named() {
  local body c
  body=$(doc_section "$1" 'Outbox to board')
  grep -qE '`agents/[a-z0-9-]+\.conf`' <<<"$body" || { echo "Outbox to board names no runner conf"; return 1; }
  for c in $(grep -oE '`agents/[a-z0-9-]+\.conf`' <<<"$body" | tr -d '`'); do
    [ -f "$2/.config/agentctl/$c" ] || { echo "Outbox to board names $c, which is no conf"; return 1; }
  done
}

# triage_named <doc> <priv>: every `~/.config/agentctl/<file>` Red triage names is in the overlay,
# which holds all of `.config/agentctl` (the public repo has none).
triage_named() {
  local body f
  body=$(doc_section "$1" 'Red triage')
  grep -qE '`~/\.config/agentctl/[a-z0-9.-]+`' <<<"$body" || { echo "Red triage names no routes file"; return 1; }
  for f in $(grep -oE '`~/\.config/agentctl/[a-z0-9.-]+`' <<<"$body" | tr -d '`' | sed 's#^~/##'); do
    [ -f "$2/$f" ] || { echo "Red triage names ~/$f, which the overlay does not have"; return 1; }
  done
}

# alert_named <doc> <priv>: the `<DOC>.md` "<heading>" Alert ownership points at is a heading
# there with a `Reaches an agent` column, and the watch it names has a triage-routes line.
alert_named() {
  local body ref file head w
  body=$(doc_section "$1" 'Alert ownership')
  ref=$(grep -oE '`[A-Z]+\.md` "[^"]+"' <<<"$body" | awk 'NR<=1')
  [ -n "$ref" ] || { echo "Alert ownership names no runbook heading"; return 1; }
  file=$(sed -E 's/^`([^`]+)`.*/\1/' <<<"$ref"); head=$(sed -E 's/^[^"]*"([^"]+)"$/\1/' <<<"$ref")
  grep -q '| Reaches an agent |' <<<"$(doc_section "$2/.config/agentctl/$file" "$head")" ||
    { echo "$file has no \"$head\" section with a Reaches an agent column"; return 1; }
  w=$(grep -oE 'the `[a-z0-9-]+` watch' <<<"$body" | awk 'NR<=1' | sed -E 's/^the `([^`]+)`.*/\1/')
  [ -n "$w" ] || { echo "Alert ownership names no watch"; return 1; }
  grep -qF "): $w " "$2/.config/agentctl/triage-routes" || { echo "triage-routes has no line for the $w watch"; return 1; }
}

@test "Outbox to board, Red triage, Alert ownership: the conf, routes file, runbook heading and watch each names are the overlay's" {
  run outbox_named "$DOCS/board.md" "$PRIV"
  assert_success
  run triage_named "$DOCS/doors.md" "$PRIV"
  assert_success
  run alert_named "$DOCS/doors.md" "$PRIV"
  assert_success
}

@test "Outbox, Red triage, Alert ownership negative control: a renamed conf, routes file or heading fails each" {
  local fx="$BATS_TEST_TMPDIR/priv"
  mkdir -p "$fx/.config/agentctl/agents"
  cp "$PRIV/.config/agentctl/SENTINEL.md" "$PRIV/.config/agentctl/triage-routes" "$fx/.config/agentctl/"
  cp "$PRIV/.config/agentctl/agents/"*.conf "$fx/.config/agentctl/agents/"
  run outbox_named "$DOCS/board.md" "$fx"; assert_success
  run triage_named "$DOCS/doors.md" "$fx"; assert_success
  run alert_named "$DOCS/doors.md" "$fx"; assert_success
  mv "$fx/.config/agentctl/agents/inbox-triage.conf" "$fx/.config/agentctl/agents/intake-triage.conf"
  run outbox_named "$DOCS/board.md" "$fx"; assert_failure; assert_output --partial 'agents/inbox-triage.conf, which is no conf'
  mv "$fx/.config/agentctl/triage-routes" "$fx/.config/agentctl/red-routes"
  run triage_named "$DOCS/doors.md" "$fx"; assert_failure; assert_output --partial 'triage-routes, which the overlay does not have'
  cp "$fx/.config/agentctl/red-routes" "$fx/.config/agentctl/triage-routes"
  sed -i 's/^## What can stall the fleet, and what catches it$/## Stall catchers/' "$fx/.config/agentctl/SENTINEL.md"
  run alert_named "$DOCS/doors.md" "$fx"; assert_failure; assert_output --partial 'Reaches an agent column'
}

# conf_value <conf> <KEY>: the last KEY= value, its quotes dropped, as admit.rs conf_value reads it.
conf_value() { sed -n "s/^$2=//p" "$1" | tail -n 1 | tr -d "\"'"; }

# jobs_named <priv>: every runner Job items names is a conf of the overlay at <priv> that admit.rs job_check takes (a
# KIND neither call nor persistent, EFFECT=none, RESTART unset or no), whose COMMAND is a .local/bin script of either
# repo or a fleet front. Why: agent-land filed deploy-step jobs while its conf sat on an unlanded private branch, so
# every one-command `After deploy:` step was refused and dropped (ar-10612).
jobs_named() {
  local named r conf cmd
  named=$(job_runners "$DOCS/jobs.md")
  [ -n "$named" ] || { echo "Job items names no runner"; return 1; }
  for r in $named; do
    conf="$1/.config/agentctl/agents/$r.conf"
    [ -f "$conf" ] || { echo "Job items names the runner $r, which has no agents/$r.conf: agent-queue refuses --run \"$r ...\""; return 1; }
    case "$(conf_value "$conf" KIND)" in call | persistent) echo "$r is KIND=$(conf_value "$conf" KIND), which job_check refuses"; return 1 ;; esac
    [ "$(conf_value "$conf" EFFECT)" = none ] || { echo "$r has EFFECT=$(conf_value "$conf" EFFECT), and job_check takes only EFFECT=none"; return 1; }
    case "$(conf_value "$conf" RESTART)" in '' | no) ;; *) echo "$r has RESTART=$(conf_value "$conf" RESTART), which job_check refuses"; return 1 ;; esac
    cmd=$(conf_value "$conf" COMMAND)
    # A fleet front's entry is a link to its release binary, which a run that builds nothing lacks: its [[bin]] stands for it.
    [ -x "$PUB/.local/bin/${cmd##*/}" ] || [ -x "$1/.local/bin/${cmd##*/}" ] \
      || { [ -L "$PUB/.local/bin/${cmd##*/}" ] && grep -qxF "name = \"${cmd##*/}\"" "$PUB/.local/src/fleet/Cargo.toml"; } \
      || { echo "$r's COMMAND $cmd is a .local/bin script or fleet front of neither repo"; return 1; }
  done
}

@test "Job items: each runner named is a conf job_check takes" {
  run jobs_named "$PRIV"
  assert_success
}

@test "Job items negative control: an EFFECT a job cannot run and a missing conf each fail" {
  local fx="$BATS_TEST_TMPDIR/priv"
  mkdir -p "$fx/.config/agentctl/agents"
  cp "$PRIV/.config/agentctl/agents/"*.conf "$fx/.config/agentctl/agents/"
  ln -s "$PRIV/.local" "$fx/.local"
  run jobs_named "$fx"; assert_success
  sed -i 's/^EFFECT=none$/EFFECT=draft/' "$fx/.config/agentctl/agents/deploy-step.conf"
  run jobs_named "$fx"; assert_failure; assert_output --partial 'deploy-step has EFFECT=draft'
  rm "$fx/.config/agentctl/agents/deploy-step.conf"
  run jobs_named "$fx"; assert_failure; assert_output --partial 'deploy-step, which has no agents/deploy-step.conf'
}
