#!/usr/bin/env bats
# QUEUE.md (private overlay, ~/.config/agentctl/) defines seven rows of ARCHITECTURE.md's Flows
# table: Queue states, Admission, the Fleet lease, Doors, Outbox to
# board, Red triage and Alert ownership. Its Proposals section is no Flows row: no watch could
# probe it (QUEUE.md "Proposals"). Each test here reads
# one section's enumerable facts (a state, a source, a verb, a default, a lane) and the code that
# implements it, from the files as text, so the section cannot drift from agent-queue (its Rust, fleet src/queue),
# fleet-dispatch or fleet-lease unseen. Change the code and its section together.
# Skipped where the private overlay is absent (this repo's CI); the private repo runs it through
# .github/workflows/queue-doc.yml, on its PRs and pushes and daily, where no case may skip (ar-4243).

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  PUB="$(cd "${BATS_TEST_DIRNAME}/../../.." && pwd)"
  PRIV="${QUEUE_DOC_PRIVATE_REPO:-${ACCOUNT_HOME:-/nonexistent}/.dotfiles-private}"
  DOC="$PRIV/.config/agentctl/QUEUE.md"
  [ -f "$DOC" ] || skip "no private overlay at $PRIV"
  AQ_STORE="$PUB/.local/src/fleet-store/src/queue/store.rs"
  AQ_ADMIT="$PUB/.local/src/fleet-store/src/queue/admit.rs"
  FDS=("$PUB/.local/src/fleet-dispatch/fleet-dispatch" "$PUB"/.local/src/fleet-dispatch/lib/*.sh)
  LAND="$PUB/.local/bin/agent-land"
  FL="$PUB/.local/bin/fleet-lease"
}

# section <heading>: the body of `## <heading>` up to the next level-2 heading.
section() {
  awk -v h="## $1" '$0 == h {f=1; next} f && /^## / {exit} f' "$DOC"
}

# default_of <file> <var>: N from `VAR=N`, `VAR="${ENV:-N}"` or `: "${VAR:=N}"`.
default_of() {
  sed -nE "s/^$2=([0-9]+)([[:space:]].*)?$/\1/p; s/^$2=\"\\\$\{[A-Z_]+:-([0-9]+)\}\".*/\1/p; s/^: \"\\\$\{$2:=([0-9]+)\}\".*/\1/p" "$1" | awk 'NR<=1'
}

# The States table's first column, as bare names (`done/<date>/` is done).
doc_states() {
  section States | grep -oE '^\| `[a-z]+/' | sed 's/^| `//; s#/$##' | sort
}

@test "Queue states: the States table is agent-queue's live states plus done" {
  local active
  active=$(sed -nE 's/^pub const ACTIVE: \[&str; [0-9]+\] = \[(.*)\];$/\1/p' "$AQ_STORE" | tr -d '",')
  [ -n "$active" ]
  run diff <(doc_states) <(printf '%s\n' $active done | sort)
  assert_success
}

@test "Admission: the section names admission.json, the table of every exemption" {
  grep -qF '`admission.json`' <<<"$(section Admission)" || { echo "QUEUE.md Admission does not name admission.json"; return 1; }
}

@test "Admission: the board-only exit the section names is agent-queue's" {
  local body
  body=$(section Admission)
  [ "$(grep -oE 'exit [0-9]+, `why: board-only`' <<<"$body" | grep -oE '[0-9]+')" = "$(sed -nE 's/^pub const EX_HELD: i32 = ([0-9]+);.*/\1/p' "$AQ_ADMIT")" ]
}

# native_lease_verbs -- each native fleet-dispatch verb whose module runs `fleet-lease held`, itself or by the shared
# guard (dispatch/adopt.rs `ready`, called with the verb's name).
native_lease_verbs() {
  local v m
  sed -nE 's/^ *\("([a-z-]+)", crate::dispatch::([a-z_]+)::verb\),?$/\1 \2/p' "$PUB/.local/src/fleet/src/dispatch/verbs.rs" |
    while read -r v m; do if grep -qF -e '&["fleet-lease", "held"]' -e "ready(\"$v\")" "$PUB/.local/src/fleet/src/dispatch/$m.rs"; then echo "$v"; fi; done
}

@test "Fleet lease: the fleet-dispatch verbs it names are the ones lease_guard or a native verb covers" {
  local code doc
  # One line may carry several case arms (core.sh main's reap and start arms), so each arm is read on its own.
  code=$(awk '/^main\(\) \{/ {f=1} f && /lease_guard "\$1"/ {print} f && /^  esac/ {exit}' "${FDS[@]}" |
    sed 's/;;/\n/g' | grep -F 'lease_guard "$1"' | sed -E 's/^ *//; s/\).*//' | tr -d ' ' | tr '|' '\n')
  # A native verb (fleet src/dispatch/verbs.rs) checks the lease in its own module.
  code=$(printf '%s\n' "$code" $(native_lease_verbs) | sort)
  [ -n "$code" ]
  doc=$(section 'The fleet lease' | grep -m1 -oE '`fleet-dispatch run`[^(]*check the same lease' |
    grep -oE '`[a-z -]+`' | tr -d '`' | sed 's/^fleet-dispatch //' | sort)
  [ -n "$doc" ] || { echo "QUEUE.md 'The fleet lease' lost its '\`fleet-dispatch run\`, ... check the same lease' sentence"; return 1; }
  run diff <(echo "$doc") <(echo "$code")
  assert_success
}

@test "Fleet lease: the TTL and the no-network margin are fleet-lease's" {
  local body
  body=$(section 'The fleet lease')
  [ "$(grep -oE 'TTL [0-9]+ s' <<<"$body" | grep -oE '[0-9]+')" = "$(default_of "$FL" TTL_S)" ]
  [ "$(grep -oE 'more than [0-9]+ s from expiry' <<<"$body" | grep -oE '[0-9]+')" = "$(sed -nE 's/^MARGIN_S=([0-9]+)$/\1/p' "$FL")" ]
}

@test "Fleet lease: the lanes with no conf are the units gated on fleet-lease by name" {
  local units doc verbs
  # A word fleet-lease dispatches as its own verb (`fleet-lease held` gates agent-mqtt-bar.service) is
  # no lane: only its last arm, cmd_gate, takes a lane name. The verbs are read from its dispatch case.
  verbs=$(sed -nE '/^case "\$\{1:-\}" in$/,/^esac$/s/^  ([a-z][a-z0-9-]*)\) .*/\1/p' "$FL")
  [ -n "$verbs" ] || { echo "found no verbs in fleet-lease's dispatch case"; return 1; }
  units=$(for r in "$PUB" "$PRIV"; do
    git -C "$r" ls-files -z '.config/systemd/user/*.service' | (cd "$r" && xargs -0 cat)
  done | sed -nE 's#^ExecCondition=%h/\.local/bin/fleet-lease ([a-z0-9-]+)$#\1#p; s#^ExecStart=.*if %h/\.local/bin/fleet-lease ([a-z0-9-]+); then .*#\1#p' |
    grep -vxF -f <(echo "$verbs") | sort -u)
  [ -n "$units" ]
  doc=$(section 'The fleet lease' | grep -m1 -oE 'A lane with no conf \([^)]*\)' |
    sed -E 's/.*\(//; s/\)$//' | tr ',' '\n' | tr -d ' ' | sort)
  [ -n "$doc" ] || { echo "QUEUE.md 'The fleet lease' lost its 'A lane with no conf (...)' list"; return 1; }
  run diff <(echo "$doc") <(echo "$units")
  assert_success
}

@test "Fleet lease: the persistent singletons it names are fleet-lease's UNITS plus the persistent singleton confs" {
  local code doc
  code=$({
    sed -nE 's/^UNITS="\$\{FLEET_LEASE_UNITS:-([^}]*)\}"$/\1/p' "$FL" | tr ' ' '\n' | sed 's/\.service$//'
    for f in "$PRIV"/.config/agentctl/agents/*.conf; do
      grep -qE '^KIND=["'\'']?persistent' "$f" && ! grep -qE '^SCOPE=["'\'']?every-node' "$f" && basename "$f" .conf
    done
  } | grep -v '^$' | sort -u)
  [ -n "$code" ]
  doc=$(section 'The fleet lease' | grep -m1 -oE 'the persistent singletons \([^)]*\)' |
    sed -E 's/.*\(//; s/\)$//' | tr ',' '\n' | tr -d ' ' | sort)
  [ -n "$doc" ] || { echo "QUEUE.md 'The fleet lease' lost its 'the persistent singletons (...)' list"; return 1; }
  run diff <(echo "$doc") <(echo "$code")
  assert_success
}

# Doors: the table is the one list of doors into the fleet (ar-4152). The scanner is
# tests/helpers/intake_callers.pl; both repos' checkouts are read, the private one being $PRIV.

# intake_files: the files the table's first column names, one path a line. A path starts with a dot
# and has a slash, so a command in a backtick (`agent-queue add`) and a route (`/api/send`) are not one.
intake_files() {
  section 'Doors' | grep -E '^\| ' | awk -F' [|] ' '{print $1}' | grep -oE '`\.[A-Za-z0-9_./-]+/[A-Za-z0-9_./-]+`' | tr -d '`' | sort -u
}

@test "Doors: every file that runs agent-queue add or notes ptask add is a row of the table" {
  local found f
  found=$({ perl "$PUB/tests/helpers/intake_callers.pl" "$PUB"; perl "$PUB/tests/helpers/intake_callers.pl" "$PRIV"; } | sort -u)
  [ -n "$found" ]
  for f in $found; do
    grep -qxF "$f" <<<"$(intake_files)" || { echo "not in QUEUE.md Doors: $f (add its row: entry, writer, from or origin, owner, checked by)"; return 1; }
  done
}

@test "Doors: every file the table names exists in one of the repos" {
  local f
  [ -n "$(intake_files)" ]
  # -L too: a tracked link into a crate build (.local/bin/agent-queue) is in the repo while it dangles.
  for f in $(intake_files); do
    [ -e "$PUB/$f" ] || [ -L "$PUB/$f" ] || [ -e "$PRIV/$f" ] || { echo "QUEUE.md Doors names a file that is gone: $f"; return 1; }
  done
}

# A caller reads the writer's exit 4 ("sent to the outbox") as filed (ar-4368; the plan's P4).
@test "Doors: no ptask add dies on a nonzero exit, which would fail the run on exit 4" {
  run bash -c 'perl "$1/tests/helpers/intake_callers.pl" --exit4 "$1"; perl "$1/tests/helpers/intake_callers.pl" --exit4 "$2"' _ "$PUB" "$PRIV"
  assert_success
  assert_output ""
}

@test "Doors: the writer classes name the caller notes-cli derives and the runner name it reads, and the section is the one that says it" {
  local body
  body=$(section 'Doors')
  grep -qF 'agent-core `caller`' <<<"$body" || { echo "Doors does not name agent-core's caller"; return 1; }
  grep -rqF 'agent_core::caller::current' "$PUB/.local/src/notes-cli/src" || { echo "notes-cli no longer derives the caller"; return 1; }
  grep -qF '`AGENTCTL_NAME`' <<<"$body" || { echo "Doors does not name AGENTCTL_NAME"; return 1; }
  grep -rqF '"AGENTCTL_NAME"' "$PUB/.local/src/notes-cli/src" || { echo "notes-cli no longer reads AGENTCTL_NAME"; return 1; }
}

@test "Flows: every ARCHITECTURE.md row defined in QUEUE.md names a heading that exists" {
  local arch="$PRIV/.config/agentctl/ARCHITECTURE.md" a slugs
  slugs=$(grep -E '^#{2,4} ' "$DOC" | sed -E 's/^#+ //' | tr 'A-Z' 'a-z' | sed -E 's/[^a-z0-9 _-]//g; s/ /-/g')
  for a in $(grep -oE 'QUEUE\.md#[a-z0-9_-]+' "$arch" | sed 's/.*#//' | sort -u); do
    grep -qxF "$a" <<<"$slugs" || { echo "ARCHITECTURE.md Flows names QUEUE.md#$a, which is no heading"; return 1; }
  done
}

@test "Proposals: the expiry ask QUEUE.md promises is the one agent-propose sends" {
  grep -qF '(`ask_expiring`)' "$DOC" || { echo "QUEUE.md Proposals no longer names ask_expiring: update this test with it"; return 1; }
  grep -qE '^    fn ask_expiring\(' "$PUB/.local/src/fleet/src/propose.rs" || { echo "agent-propose has no ask_expiring, which QUEUE.md Proposals names"; return 1; }
  grep -qF 'match self.ask_expiring(&r)' "$PUB/.local/src/fleet/src/propose.rs" || { echo "agent-propose sweep no longer asks on expiry"; return 1; }
}

@test "Flows: the intake rows are in ARCHITECTURE.md, each at the heading that defines it" {
  local arch="$PRIV/.config/agentctl/ARCHITECTURE.md" a
  for a in doors outbox-to-board red-triage alert-ownership; do
    grep -qF "QUEUE.md#$a" "$arch" || { echo "ARCHITECTURE.md has no Flows row for QUEUE.md#$a"; return 1; }
  done
}

# subsection <heading>: the body of `### <heading>` up to the next level-2 or level-3 heading.
subsection() {
  awk -v h="### $1" '$0 == h {f=1; next} f && /^##+ / {exit} f' "${2:-$DOC}"
}

# outbox_named <doc> <priv>: every `agents/<name>.conf` Outbox to board names is a runner conf.
outbox_named() {
  local body c
  body=$(subsection 'Outbox to board' "$1")
  grep -qE '`agents/[a-z0-9-]+\.conf`' <<<"$body" || { echo "Outbox to board names no runner conf"; return 1; }
  for c in $(grep -oE '`agents/[a-z0-9-]+\.conf`' <<<"$body" | tr -d '`'); do
    [ -f "$2/.config/agentctl/$c" ] || { echo "Outbox to board names $c, which is no conf"; return 1; }
  done
}

# triage_named <doc> <priv>: every `~/.config/agentctl/<file>` Red triage names is in the overlay,
# which holds all of `.config/agentctl` (the public repo has none).
triage_named() {
  local body f
  body=$(subsection 'Red triage' "$1")
  grep -qE '`~/\.config/agentctl/[a-z0-9.-]+`' <<<"$body" || { echo "Red triage names no routes file"; return 1; }
  for f in $(grep -oE '`~/\.config/agentctl/[a-z0-9.-]+`' <<<"$body" | tr -d '`' | sed 's#^~/##'); do
    [ -f "$2/$f" ] || { echo "Red triage names ~/$f, which the overlay does not have"; return 1; }
  done
}

# alert_named <doc> <priv>: the `<DOC>.md` "<heading>" Alert ownership points at is a heading
# there with a `Reaches an agent` column, and the watch it names has a triage-routes line.
alert_named() {
  local body ref file head w
  body=$(subsection 'Alert ownership' "$1")
  ref=$(grep -oE '`[A-Z]+\.md` "[^"]+"' <<<"$body" | awk 'NR<=1')
  [ -n "$ref" ] || { echo "Alert ownership names no runbook heading"; return 1; }
  file=$(sed -E 's/^`([^`]+)`.*/\1/' <<<"$ref"); head=$(sed -E 's/^[^"]*"([^"]+)"$/\1/' <<<"$ref")
  grep -q '| Reaches an agent |' <<<"$(awk -v h="## $head" '$0 == h {f=1; next} f && /^## / {exit} f' "$2/.config/agentctl/$file")" ||
    { echo "$file has no \"$head\" section with a Reaches an agent column"; return 1; }
  w=$(grep -oE 'the `[a-z0-9-]+` watch' <<<"$body" | awk 'NR<=1' | sed -E 's/^the `([^`]+)`.*/\1/')
  [ -n "$w" ] || { echo "Alert ownership names no watch"; return 1; }
  grep -qF "): $w " "$2/.config/agentctl/triage-routes" || { echo "triage-routes has no line for the $w watch"; return 1; }
}

@test "Outbox to board: the triage runner it names is a conf, and agent-queue prints the inboxed line it quotes" {
  run outbox_named "$DOC" "$PRIV"
  assert_success
  grep -qF 'inboxed <slug> -> inbox' <<<"$(subsection 'Outbox to board')" || { echo "Outbox to board no longer quotes the inboxed line"; return 1; }
  grep -qF 'format!("inboxed {name} -> inbox")' "$PUB/.local/src/fleet-store/src/queue/admit.rs" || { echo "agent-queue (fleet src/queue/admit.rs overflow_said) no longer prints 'inboxed <slug> -> inbox'"; return 1; }
}

@test "Red triage: the routes file is tracked and the fleet crate's TRIAGE_ROUTES default, --coverage is a triage flag, routes_unresolved a KPI" {
  run triage_named "$DOC" "$PRIV"
  assert_success
  grep -qF '("TRIAGE_ROUTES", "$HOME/.config/agentctl/triage-routes")' "$PUB/.local/src/fleet/src/triage_files.rs" || { echo "triage_files::SETTINGS (fleet-bench, fleet-dispatch and hub-core read it) no longer defaults TRIAGE_ROUTES to the file Red triage names"; return 1; }
  grep -qE '^ +--coverage\)' "$PUB/.local/src/fleet-triage/lib/triage.sh" || { echo "fleet-triage triage has no --coverage"; return 1; }
  grep -qF 'format!("routes_unresolved={n}' "$PUB/.local/src/fleet/src/bench/native/chain_run.rs" || { echo "fleet-bench no longer reports routes_unresolved"; return 1; }
}

@test "Alert ownership: the SENTINEL.md list it defers to exists with its column, and its watch has a triage route" {
  run alert_named "$DOC" "$PRIV"
  assert_success
}

@test "Outbox, Red triage, Alert ownership negative control: a renamed conf, routes file or heading fails each" {
  local fx="$BATS_TEST_TMPDIR/priv"
  mkdir -p "$fx/.config/agentctl/agents"
  cp "$DOC" "$PRIV/.config/agentctl/SENTINEL.md" "$PRIV/.config/agentctl/triage-routes" "$fx/.config/agentctl/"
  cp "$PRIV/.config/agentctl/agents/"*.conf "$fx/.config/agentctl/agents/"
  run outbox_named "$DOC" "$fx"; assert_success
  run triage_named "$DOC" "$fx"; assert_success
  run alert_named "$DOC" "$fx"; assert_success
  mv "$fx/.config/agentctl/agents/inbox-triage.conf" "$fx/.config/agentctl/agents/intake-triage.conf"
  run outbox_named "$DOC" "$fx"; assert_failure; assert_output --partial 'agents/inbox-triage.conf, which is no conf'
  mv "$fx/.config/agentctl/triage-routes" "$fx/.config/agentctl/red-routes"
  run triage_named "$DOC" "$fx"; assert_failure; assert_output --partial 'triage-routes, which the overlay does not have'
  cp "$fx/.config/agentctl/red-routes" "$fx/.config/agentctl/triage-routes"
  sed -i 's/^## What can stall the fleet, and what catches it$/## Stall catchers/' "$fx/.config/agentctl/SENTINEL.md"
  run alert_named "$DOC" "$fx"; assert_failure; assert_output --partial 'Reaches an agent column'
}

# conf_value <conf> <KEY>: the last KEY= value, its quotes dropped, as admit.rs conf_value reads it.
conf_value() { sed -n "s/^$2=//p" "$1" | tail -n 1 | tr -d "\"'"; }

# jobs_named <doc> <priv> <pub>: every runner agent-land files a job item for (`"<runner> {slug}"`) is named in
# Job items, and every runner Job items names (`<runner>` (`agentctl-...`) is an overlay conf that admit.rs
# job_check takes (a KIND neither call nor persistent, EFFECT=none, RESTART unset or no) whose COMMAND is a .local/bin script of either repo or a fleet front.
# Why: agent-land filed `--run "deploy-step <slug>"` from #6288 while deploy-step.conf sat on an unlanded private
# branch, so every one-command After deploy: step was refused and dropped (ar-10612).
jobs_named() {
  local body coded named r conf cmd
  body=$(awk -v h='## Job items' '$0 == h {f=1; next} f && /^## / {exit} f' "$1")
  coded=$(grep -ohE '"[a-z0-9-]+ \{slug\}"' "$3/.local/src/fleet/src/land/run/after.rs" | sed -E 's/^"([a-z0-9-]+) .*/\1/' | sort -u)
  [ -n "$coded" ] || { echo "agent-land files no job item (\"<runner> {slug}\"): the pattern this check reads moved"; return 1; }
  named=$(grep -oE '`[a-z0-9-]+` \(`agentctl-[a-z0-9-]+' <<<"$body" | sed -E 's/^`([^`]+)`.*/\1/' | sort -u)
  for r in $coded; do
    grep -qxF "$r" <<<"$named" || { echo "agent-land files job items for $r, which Job items does not name as \`$r\` (\`agentctl-$r ...\`)"; return 1; }
  done
  for r in $named; do
    conf="$2/.config/agentctl/agents/$r.conf"
    [ -f "$conf" ] || { echo "Job items names the runner $r, which has no agents/$r.conf: agent-queue refuses --run \"$r ...\""; return 1; }
    case "$(conf_value "$conf" KIND)" in call | persistent) echo "$r is KIND=$(conf_value "$conf" KIND), which job_check refuses"; return 1 ;; esac
    [ "$(conf_value "$conf" EFFECT)" = none ] || { echo "$r has EFFECT=$(conf_value "$conf" EFFECT), and job_check takes only EFFECT=none"; return 1; }
    case "$(conf_value "$conf" RESTART)" in '' | no) ;; *) echo "$r has RESTART=$(conf_value "$conf" RESTART), which job_check refuses"; return 1 ;; esac
    cmd=$(conf_value "$conf" COMMAND)
    # A fleet front's entry is a link to its release binary, which a run that builds nothing lacks: its [[bin]] stands for it.
    [ -x "$3/.local/bin/${cmd##*/}" ] || [ -x "$2/.local/bin/${cmd##*/}" ] \
      || { [ -L "$3/.local/bin/${cmd##*/}" ] && grep -qxF "name = \"${cmd##*/}\"" "$3/.local/src/fleet/Cargo.toml"; } \
      || { echo "$r's COMMAND $cmd is a .local/bin script or fleet front of neither repo"; return 1; }
  done
}

@test "Job items: every runner agent-land files a job for is named there, and each runner named is a conf job_check takes" {
  run jobs_named "$DOC" "$PRIV" "$PUB"
  assert_success
}

@test "Job items negative control: a missing conf, an EFFECT a job cannot run, and a runner the section drops each fail" {
  local fx="$BATS_TEST_TMPDIR/priv"
  mkdir -p "$fx/.config/agentctl/agents"
  cp "$DOC" "$fx/.config/agentctl/"
  cp "$PRIV/.config/agentctl/agents/"*.conf "$fx/.config/agentctl/agents/"
  ln -s "$PRIV/.local" "$fx/.local"
  run jobs_named "$fx/.config/agentctl/QUEUE.md" "$fx" "$PUB"; assert_success
  sed -i 's/^EFFECT=none$/EFFECT=draft/' "$fx/.config/agentctl/agents/deploy-step.conf"
  run jobs_named "$fx/.config/agentctl/QUEUE.md" "$fx" "$PUB"; assert_failure; assert_output --partial 'deploy-step has EFFECT=draft'
  rm "$fx/.config/agentctl/agents/deploy-step.conf"
  run jobs_named "$fx/.config/agentctl/QUEUE.md" "$fx" "$PUB"; assert_failure; assert_output --partial 'deploy-step, which has no agents/deploy-step.conf'
  sed -i '/^- `deploy-step` (`agentctl-deploy-step/d' "$fx/.config/agentctl/QUEUE.md"
  run jobs_named "$fx/.config/agentctl/QUEUE.md" "$fx" "$PUB"; assert_failure; assert_output --partial 'agent-land files job items for deploy-step, which Job items does not name'
}
