#!/usr/bin/env bats
# sentinel-manifest validate — the gate that stops a typo becoming a silent watch.
#
# The failure mode this guards is specific: watch-companion-loop's to_secs() returns
# 0 for anything it cannot parse, and the loop skips a re-notify whose window is 0.
# So a mistyped duration does not error — the watch simply never nags again, which
# looks exactly like a healthy watch. Fail at write time instead.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SM="$REPO_ROOT/.local/bin/sentinel-manifest"
  M="$BATS_TEST_TMPDIR/w.yaml"
}

# A minimal valid watch; tests append the field under test.
base() {
  cat > "$M" <<'EOF'
name: w
description: probe
probe: http
target: https://example.invalid/health
expect_status: 200
interval: 5m
expiry: null
severity: high
created: 2026-07-28T00:00:00-07:00
source: user
EOF
}

@test "the base manifest is valid, so a later failure means the added field" {
  # Control. Without this, every assert_failure below could be passing for the
  # wrong reason.
  base
  run "$SM" validate "$M"
  assert_success
}

@test "renotify_after accepts a duration" {
  base; echo 'renotify_after: 12h' >> "$M"
  run "$SM" validate "$M"
  assert_success
}

@test "renotify_after accepts null, the explicit opt-out" {
  base; echo 'renotify_after: null' >> "$M"
  run "$SM" validate "$M"
  assert_success
}

@test "a mistyped renotify_after is rejected, not silently ignored" {
  # `12 hours` parses as 0 seconds in to_secs, which disables the nag without
  # saying so. This is the whole reason the validator learned this field.
  base; echo 'renotify_after: "12 hours"' >> "$M"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial 'renotify_after'
}

@test "the rejection names the offending value so it is findable" {
  base; echo 'renotify_after: soon' >> "$M"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial 'soon'
}

@test "every unit the loop understands is accepted" {
  for d in 30s 15m 12h 2d; do
    base; echo "renotify_after: $d" >> "$M"
    run "$SM" validate "$M"
    assert_success
  done
}

@test "a manifest with no renotify_after at all is still valid" {
  # The field is optional; omitting it inherits SENTINEL_RENOTIFY_AFTER. Every
  # existing manifest on disk omits it, so this is the compatibility assertion.
  base
  run "$SM" validate "$M"
  assert_success
  refute_output --partial 'renotify_after'
}

# -- --strict: the four legibility fields (what/why/where/action) -------------
#
# These say who/what/why/where for a watch. They are a WRITE-time lint and must never
# become a runtime requirement: the loop runs plain `validate` on every pass and sends a
# failing manifest to ERROR *and notifies*, so promoting a documentation gap to a
# runtime fault would page once per watch for watches that are perfectly healthy. The
# first two tests below are what pin that separation.

legible() {
  base
  cat >> "$M" <<'EOF'
what: The prod API answers 200 on /health.
why: It is the whole product surface and nothing else pages when it stops answering.
where: prod api.example.invalid (some cluster)
action: Check the rollout, then the ingress.
system: telemetry
EOF
}

# Drop a field so a test can write its own; a repeated key is refused, not overridden.
without() { sed -i "/^$1:/d" "$M"; }

@test "plain validate ignores the legibility fields entirely" {
  # The compatibility assertion, and the one that keeps the daemon quiet: every
  # manifest written before this schema existed must still pass the runtime check.
  base
  run "$SM" validate "$M"
  assert_success
}

@test "--strict rejects the same manifest plain validate accepts" {
  # The negative control for the pair above. If this ever passes, --strict has stopped
  # checking anything and every later assertion here is vacuous.
  base
  run "$SM" validate --strict "$M"
  assert_failure
}

@test "--strict accepts a manifest carrying all four fields" {
  legible
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict names each missing field, not just the first" {
  # One round trip should tell you everything to write, or you fix them one page at a
  # time.
  base
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "missing 'what'"
  assert_output --partial "missing 'why'"
  assert_output --partial "missing 'where'"
  assert_output --partial "missing 'action'"
}

@test "--strict requires an expiry key; plain validate still reads a missing one as standing" {
  # The loop treats no key as null, so a bake watch whose writer forgot it never expires.
  # The writer states it, null for standing; the runtime check stays lenient.
  legible; sed -i '/^expiry:/d' "$M"
  run "$SM" validate "$M"
  assert_success
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "missing 'expiry'"
}

@test "--strict checks row: is a <type>(<area>) prefix; plain validate leaves it to fleet-triage's fallback" {
  # ar-6249: a row: names the board row a trip files; a value of another shape files the
  # check(watch) row instead, so only the write-time check names the typo.
  # what `notes row parse` answers (the stub's lookup table; the grammar lives in notes-cli)
  printf '%s\n' 'fix(tests): x	fix	tests	x	1' 'fix(logs): x	fix	logs	x	1' | sed 's/\\t/\t/g' >> "$NOTES_FIXTURE/row.parse"
  legible; echo 'row: fix(tests)' >> "$M"
  run "$SM" validate --strict "$M"
  assert_success
  sed -i 's/^row: .*/row: Fix tests/' "$M"
  run "$SM" validate "$M"
  assert_success
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "row 'Fix tests' is not a <type>(<area>) prefix \`notes row parse\` reads"
  # a prefix another row kind owns would be closed on that kind's signal (the triage retire pass (src/triage/retire.rs))
  sed -i 's/^row: .*/row: fix(logs)/' "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "row 'fix(logs)' is not a <type>(<area>) prefix"
  # a notes that cannot answer fails the check, saying so, never a pass
  sed -i 's/^row: .*/row: fix(tests)/' "$M"
  BENCH_NOTES_CMD=false run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "row 'fix(tests)' could not be checked"
}

@test "--strict checks fault: compiles, has a group and reads the same to fleet-triage; plain validate leaves it" {
  # ar-7122: a fault: that never matches keys the red by its watch alone, so only this lint names it.
  legible; echo "fault: '^([^:]+):'" >> "$M"
  run "$SM" validate --strict "$M"
  assert_success
  # ar-9786: a space inside the quotes is part of the ERE to YAML and fleet-triage alike.
  sed -i "s/^fault: .*/fault: '^RED ([^ ]+#[0-9]+) '/" "$M"
  run "$SM" validate --strict "$M"
  assert_success
  sed -i 's/^fault: .*/fault: "^([^:]+):"/' "$M"
  run "$SM" validate "$M"
  assert_success
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "but '\"^([^:]+):\"' to fleet-triage"
  sed -i "s/^fault: .*/fault: '^([^:]+):'  # one a runner/" "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial 'with no comment'
  sed -i "s/^fault: .*/fault: '^[(]x'/" "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial 'has no capture group'
  sed -i "s/^fault: .*/fault: '^[^:]+:'/" "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial 'has no capture group'
  sed -i "s/^fault: .*/fault: '^(['/" "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial 'is not an ERE bash compiles'
}

@test "--strict rejects an expiry that reads as null without saying null" {
  # A bare key, ~ and '' all mean standing at runtime, the same as no key; only the
  # literal null says the writer chose it, and it is what triage --coverage reads.
  for v in '' '~' "''"; do
    legible; sed -i "s/^expiry:.*/expiry: $v/" "$M"
    run "$SM" validate --strict "$M"
    assert_failure
    assert_output --partial "missing 'expiry'"
  done
  legible; sed -i 's/^expiry:.*/expiry: 60m/' "$M"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict rejects a field that is present but empty" {
  # `where:` with nothing after it parses as None. A key that exists but says nothing
  # is the documentation equivalent of a false green.
  legible; without where; echo 'where:' >> "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "missing 'where'"
}

@test "--strict rejects a multi-line field, which would break both renderers" {
  # A `|-` block keeps its newlines; that value lands in one table cell and one push
  # notification, and mangles both.
  legible; without action
  printf 'action: |-\n  first line\n  second line\n' >> "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial 'single line'
}

@test "--strict accepts a folded block scalar, the documented way to write a long one" {
  legible; without why
  printf 'why: >-\n  a reason long enough to want\n  wrapping in the source file\n' >> "$M"
  run "$SM" validate --strict "$M"
  assert_success
}

# -- --strict: gh api list reads paginate (ar-2393) ----------------------------

listprobe() {
  legible; without probe; without target; without expect_status
  printf 'probe: command\nexpect_cmd: >-\n  %s\n' "$1" >> "$M"
}

# -- --strict: a ledger read names no literal repo slug (ar-9839) -------------

@test "--strict rejects a literal repo slug passed to a schedules-sync ledger read" {
  # The dotfiles-pool-queue shape: the slug went stale when the repo moved, and the watch tripped as capacity.
  local c
  for c in "v=\$(schedules-sync work kblack0610-lab/.dotfiles | jq -r .) || exit 1" \
    "bash -c 'r=kblack0610-lab/.dotfiles; runs=\$(schedules-sync runs \"\$r\" --since x) || exit 1'" \
    "schedules-sync jobs \"\${r}\" --run 5; r=O/r" "schedules-sync sync-prs --wait forgejo:o/r" \
    "schedules-sync runs git.example.test/o/r" \
    "r=\$(jq -er .x f) || exit 1; r=o/r; schedules-sync work \"\$r\"" \
    "schedules-sync work \"\${r:-o/r}\"" "for r in o/a o/b; do schedules-sync work \"\$r\"; done"; do
    listprobe "$c"
    run "$SM" validate "$M"
    assert_success
    run "$SM" validate --strict "$M"
    assert_failure
    assert_output --partial 'to schedules-sync as a literal'
  done
}

@test "--strict accepts a ledger read whose repo comes from the project map" {
  listprobe "r=\$(jq -er .trackers.dotfiles.github \"\$HOME/.config/shared-hooks/project-map.json\") || exit 1; schedules-sync work \"\$r\" | jq -r ."
  run "$SM" validate --strict "$M"
  assert_success
  listprobe "schedules-sync prs all --state open | jq length"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict rejects a gh api list read without --paginate" {
  # The unity-runners-online shape: page 1 of 54 runners held only offline slots.
  listprobe "n=\$(gh api orgs/O/actions/runners -q '.runners | length'); [ \"\$n\" -ge 1 ]"
  run "$SM" validate "$M"
  assert_success
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "orgs/O/actions/runners"
}

@test "--strict accepts the same list read with --paginate, before or after the path" {
  listprobe "gh api --paginate orgs/O/actions/runners -q '.runners[].name' | grep -c ."
  run "$SM" validate --strict "$M"
  assert_success
  listprobe "gh api repos/O/r/actions/runners --paginate -q '.runners[].name' | grep -qx m1"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict leaves a gh api read of one object alone" {
  listprobe 'gh api -H "Accept: application/vnd.github.raw" repos/O/r/contents/scripts/x.sh > /dev/null'
  run "$SM" validate --strict "$M"
  assert_success
  listprobe "gh api repos/O/r/pulls/12 -q .state | grep -qx open"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict finds the list read however the call ends" {
  # $(...), a bare pipe, a ;, a query string, a path inside escaped quotes.
  local c
  for c in 'n=$(gh api orgs/O/actions/runners)' 'gh api orgs/O/actions/runners|jq .' \
    'gh api orgs/O/actions/runners; true' 'gh api "repos/O/r/pulls?state=open" -q .[].number' \
    "bash -c 'gh api \\\"repos/O/r/issues/5/comments\\\" -q .'"; do
    listprobe "$c"
    run "$SM" validate --strict "$M"
    assert_failure
    assert_output --partial 'no --paginate'
  done
}

@test "--strict judges each gh api call on its own arguments" {
  # A --paginate on a later call, or later in the line, does not cover an earlier one.
  listprobe "gh api orgs/O/actions/runners -q .runners | jq .; gh api --paginate repos/O/r/pulls -q .[]"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial 'orgs/O/actions/runners'
}

@test "--strict leaves writes and a .total_count read alone, but not a GET with fields" {
  local c
  for c in 'gh api --method POST repos/O/r/issues -f title=x' 'gh api repos/O/r/issues -f title=x' \
    'gh api orgs/O/actions/runners -q .total_count'; do
    listprobe "$c"
    run "$SM" validate --strict "$M"
    assert_success
  done
  listprobe 'gh api -X GET repos/O/r/pulls -f state=open -q .[].number'
  run "$SM" validate --strict "$M"
  assert_failure
}

# -- --strict: a Prometheus .result[0] read aggregates (ar-3437) --------------

@test "--strict rejects .result[0] of a raw series, the unity-queue-wait shape" {
  # One series per exporter pod: result[0] was a dead pod's 33 min, the live pool 25.
  listprobe "bash -c 'v=\$(curl -sf -G \$P --data-urlencode \"query=min_over_time(q{pool=\\\"unity\\\"}[6h])\" | jq -er \".data.result[0].value[1]\"); [ \"\$v\" -le 30 ]'"
  run "$SM" validate "$M"
  assert_success
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial 'no aggregation'
  assert_output --partial 'min_over_time(q{pool='
}

@test "--strict finds an unquoted query argument and a query URL parameter" {
  local c
  for c in "curl -sf -G \$P --data-urlencode query=min_over_time(q[6h]) | jq -er .data.result[0].value[1]" \
    "curl -sf \"\$P?query=min_over_time(q[6h])\" | jq -er .data.result[0].value[1]" \
    "curl -sf \"\$P?time=1&query=q\" | jq -er .data.result[0].value[1]"; do
    listprobe "$c"
    run "$SM" validate --strict "$M"
    assert_failure
    assert_output --partial 'no aggregation'
  done
  listprobe "curl -sf \"\$P?query=max(q)&time=1\" | jq -er .data.result[0].value[1]"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict accepts .result[0] of an aggregated query, in either quote" {
  listprobe "bash -c 'curl -sf -G \$P --data-urlencode \"query=min_over_time(max(q{pool=\\\"unity\\\"})[6h:5m])\" | jq -er \".data.result[0].value[1]\"'"
  run "$SM" validate --strict "$M"
  assert_success
  listprobe "curl -sf -G \$P --data-urlencode 'query=sum by (pool) (q{pool=\"unity\"})' | jq -er '.data.result[0].value[1]'"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict leaves a raw query alone when nothing reads .result[0], and a query in a variable" {
  listprobe "curl -sf -G \$P --data-urlencode 'query=up{job=\"x\"}' | jq -e '[.data.result[].value[1]] | all(. == \"1\")'"
  run "$SM" validate --strict "$M"
  assert_success
  listprobe "q() { curl -sf -G \$P --data-urlencode \"query=\$1\"; }; q 'up' | jq -er '.data.result[0].value[1]'"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict still enforces the ordinary schema" {
  # It is additive, not a different validator. A manifest that is legible but broken is
  # still broken.
  legible; echo 'interval: soon' >> "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial 'interval'
}

@test "--strict on env is refused rather than silently ignored" {
  # Accepting and dropping the flag would report a pass that was never checked.
  legible
  run "$SM" env --strict "$M"
  assert_failure
  assert_output --partial 'validate'
}

@test "every live manifest shape passes --strict" {
  # The backfill's regression guard: the four fields as actually written to
  # ~/.agent/watches (folded scalars, colons and backticks in the prose) must survive
  # the validator. Colons are the specific hazard -- unquoted, they end a YAML key.
  base
  cat >> "$M" <<'EOF'
what: >-
  dotfiles-drift reports nothing: no repo behind origin/main, no mirror adrift.
why: >-
  A merged file goes live only when the tree is on that commit AND stow has run.
where: ~/.dotfiles and the ~/.dotfiles-private overlay, on the machine that runs the check
action: >-
  Run `dotfiles-drift` for the itemised report; it prints the remedy per finding.
system: [deploy, tests]
EOF
  run "$SM" validate --strict "$M"
  assert_success
}

@test "confirm accepts a whole number of probes" {
  base; echo 'confirm: 3' >> "$M"
  run "$SM" validate "$M"
  assert_success
}

@test "a mistyped confirm is rejected, not read as 1" {
  # The loop treats anything non-numeric as 1, which silently turns the debounce off.
  base; echo 'confirm: three' >> "$M"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial 'confirm'
}

# -- confirm: 1 pages on one bad pass, so it says why (ar-10734) ----------------

@test "--strict refuses confirm: 1 with no confirm_why, and takes it with one" {
  legible; echo 'confirm: 1' >> "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "confirm_why"
  # The daemon runs plain validate every pass, where a failure pages: the reason is a write-time lint.
  run "$SM" validate "$M"
  assert_success
  echo 'confirm_why: "  "' >> "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  without confirm_why
  echo 'confirm_why: The probe compares a counter with the last pass, so a second pass reads clean.' >> "$M"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict refuses confirm: 1 on a probe of a synced store, whatever its confirm_why (ar-11187)" {
  # queue-plan-drift said "a line it prints stands until someone ticks the box"; the tick was in transit.
  local cmd
  for cmd in 'agent-queue list' '"$HOME/.local/bin/agent-hold" aged' 'kblab ask list' \
    'fleet-bench chain --check lag' 'fleet-dispatch class-starved' 'ls ~/.agent/plans/x.md' \
    'grep -c x ~/.notes/lab/projects/agent-board.md' 'ls "$AGENT_STORE_DIR/queue"'; do
    legible; without probe; without target; without expect_status
    printf '%s\n' 'probe: command' "expect_cmd: >-" "  $cmd" 'confirm: 1' \
      'confirm_why: It compares two local stores, so a line stands until someone ticks the box.' >> "$M"
    run "$SM" validate --strict "$M"
    assert_failure
    assert_output --partial "a store synced between machines"
    assert_output --partial "a window longer than two intervals"
    run "$SM" validate "$M"
    assert_success
    without confirm
    run "$SM" validate --strict "$M"
    assert_success
  done
}

@test "--strict takes confirm: 1 with a reason on a probe whose name only starts like a store verb" {
  legible; without probe; without target; without expect_status
  printf '%s\n' 'probe: command' 'expect_cmd: agent-queue-depth --grew' 'confirm: 1' \
    'confirm_why: The probe compares a counter with the last pass.' >> "$M"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict takes a watch with no confirm, and one above 1, with no confirm_why" {
  legible
  run "$SM" validate --strict "$M"
  assert_success
  echo 'confirm: 3' >> "$M"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "severity and notify_priority accept each of the four words" {
  for w in low normal high urgent; do
    base; sed -i "s/^severity: .*/severity: $w/" "$M"; echo "notify_priority: $w" >> "$M"
    run "$SM" validate "$M"
    assert_success
  done
}

@test "plain validate refuses a severity or notify_priority outside the four words" {
  # The loop paged `medium` at normal with only a log line; priority.md has four words.
  base; sed -i 's/^severity: .*/severity: medium/' "$M"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial "severity 'medium' is not one of low normal high urgent"
  base; echo 'notify_priority: critical' >> "$M"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial "notify_priority 'critical'"
}

@test "a manifest with no severity, or an empty or null one, is still valid: the loop pages it at normal" {
  for v in "" " ~" " null"; do
    base; sed -i "s/^severity: .*/severity:$v/" "$M"; echo "notify_priority:$v" >> "$M"
    run "$SM" validate "$M"
    assert_success
  done
  base; sed -i '/^severity:/d' "$M"
  run "$SM" validate "$M"
  assert_success
}

@test "env words a watch from its name when the manifest says nothing" {
  base
  sed -i 's/^name: w$/name: home-k3s-node-ready/' "$M"
  run bash -c "eval \"\$('$SM' env '$M')\"; printf '%s|%s' \"\$W_subject\" \"\$W_trip\""
  assert_success
  assert_output "Home k3s node ready|Home k3s node ready failing"
}

@test "env uses the manifest's subject and trip, without a trailing stop" {
  base
  printf 'subject: Home cluster nodes\ntrip: A node is not Ready.\n' >> "$M"
  run bash -c "eval \"\$('$SM' env '$M')\"; printf '%s|%s' \"\$W_subject\" \"\$W_trip\""
  assert_output "Home cluster nodes|A node is not Ready"
}

# `project:` files a watch under one project; none is fleet-wide. The registry is a copy, never
# the live map, so the test names what it expects.
projmap() {
  export AGENT_QUEUE_PROJECT_MAP="$BATS_TEST_TMPDIR/project-map.json"
  printf '%s' '{"paths":{"/x/dotfiles":"dotfiles"},"trackers":{"_comment_lab":"x","agent-runtime":{},"dotfiles":{"names":["waybar"]},"unity-core-playground":{"names":["engine"]}}}' > "$AGENT_QUEUE_PROJECT_MAP"
}

@test "project accepts a paths key, a lab project and a tracker key" {
  projmap
  for p in dotfiles agent-runtime unity-core-playground; do
    base; echo "project: $p" >> "$M"
    run "$SM" validate "$M"
    assert_success
  done
}

@test "a watch with no project is fleet-wide and valid" {
  projmap; base
  run "$SM" validate "$M"
  assert_success
}

@test "strict project validation refuses an unknown name, another spelling and a comment key" {
  projmap
  for p in dotfils waybar _comment_lab; do
    base; echo "project: $p" >> "$M"
    run "$SM" validate --strict "$M"
    assert_failure
    assert_output --partial "project '$p' is not a canonical project"
  done
}

@test "an empty project is a manifest fault at runtime" {
  base; echo 'project:' >> "$M"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial 'project is empty'
}

@test "a project missing from a replaced map is unreadable at runtime (ar-12884)" {
  projmap; base; echo 'project: dotfiles' >> "$M"
  run "$SM" validate "$M"
  assert_success
  printf '%s' '{"paths":{"/playground":"unity-core-playground"},"trackers":{}}' > "$AGENT_QUEUE_PROJECT_MAP"
  run "$SM" validate "$M"
  assert_failure 3
  assert_output --partial 'unreadable:'
  assert_output --partial "project 'dotfiles'"
  refute_output --partial 'invalid:'
}

@test "a manifest fault still wins over an unreadable project registry" {
  projmap; base
  printf 'project: missing\nseverity: medium\n' >> "$M"
  sed -i '/^severity: high$/d' "$M"
  run "$SM" validate "$M"
  assert_failure 1
  assert_output --partial 'invalid: severity'
}

@test "project is not checked on a host with no project map, and an unreadable map fails" {
  base; echo 'project: anything' >> "$M"
  export AGENT_QUEUE_PROJECT_MAP="$BATS_TEST_TMPDIR/absent.json"
  run "$SM" validate "$M"
  assert_success
  echo '{not json' > "$AGENT_QUEUE_PROJECT_MAP"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial 'unreadable'
}

@test "env carries the project for the bash caller" {
  base; echo 'project: dotfiles' >> "$M"
  run bash -c "eval \"\$('$SM' env '$M')\"; printf '%s' \"\$W_project\""
  assert_output "dotfiles"
}

@test "project says so when the registry is a directory, not a traceback" {
  projmap; rm -f "$AGENT_QUEUE_PROJECT_MAP"; mkdir "$AGENT_QUEUE_PROJECT_MAP"
  base; echo 'project: dotfiles' >> "$M"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial 'cannot check project'
  refute_output --partial Traceback
}

@test "a repeated key is refused by validate and env, naming the key and its line" {
  # PyYAML keeps the last of a repeated key, so three `signal:` lines ran one
  # signal of three with no error (ar-1825).
  base
  cat >> "$M" <<'EOF2'
signal: one
signal: two
EOF2
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial "repeated key 'signal'"
  assert_output --partial 'line 12'
  run "$SM" env "$M"
  assert_failure
  assert_output --partial "repeated key 'signal'"
}

@test "signal as a YAML list keeps every value" {
  # Control for the refusal above: the list form is the way to write several.
  base
  cat >> "$M" <<'EOF2'
signal:
  - one
  - two
  - three
EOF2
  run "$SM" validate "$M"
  assert_success
  run "$SM" env "$M"
  assert_success
  assert_line 'W_signal_count=3'
  assert_line 'W_signal_2=three'
}

# -- --strict: a watch names its system (ar-4081) ------------------------------
# The ids are the vocabulary a skill's metadata.system uses, so a red's fix item can load that
# system's skills. Like flows: names, they are a write-time lint, never a runtime requirement.

@test "--strict refuses a watch with no system, which plain validate accepts" {
  legible; without system
  run "$SM" validate "$M"
  assert_success
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "missing 'system'"
}

# a project map that holds one project's own system id
own_map() { printf '{"paths":{},"trackers":{"agent-runtime":{"systems":{"dispatch":{}}}}}' > "$BATS_TEST_TMPDIR/map.json"; export AGENT_QUEUE_PROJECT_MAP="$BATS_TEST_TMPDIR/map.json"; }

@test "--strict refuses a system id that is not in the registry, and names the known ones" {
  own_map
  legible; without system; echo 'system: not-a-system' >> "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "system 'not-a-system' is not a system id"
  assert_output --partial 'telemetry'
  assert_output --partial 'dispatch'
  run "$SM" validate "$M"
  assert_success
}

@test "system takes one id or a list, and a project's own id from the map" {
  legible; without system; echo 'system: [ci, tests]' >> "$M"
  run "$SM" validate --strict "$M"
  assert_success
  without system; echo 'system: dispatch' >> "$M"
  printf '{"paths":{},"trackers":{}}' > "$BATS_TEST_TMPDIR/empty.json"
  AGENT_QUEUE_PROJECT_MAP="$BATS_TEST_TMPDIR/empty.json" run "$SM" validate --strict "$M"
  assert_failure
  own_map
  run "$SM" validate --strict "$M"
  assert_success
}

@test "with no project map on the host, --strict checks the form of a system id only" {
  legible; without system; echo 'system: dispatch' >> "$M"
  AGENT_QUEUE_PROJECT_MAP="$BATS_TEST_TMPDIR/none.json" run "$SM" validate --strict "$M"
  assert_success
}

@test "a malformed system fails plain validate too" {
  legible; without system; printf 'system: []\n' >> "$M"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial 'system must be a system id or a list'
}

# -- --strict: a standing watch has its own triage route (ar-5748) --------------
# The answer is fleet-triage triage --coverage over the manifest's directory, the triage-coverage
# watch's own probe, so the lint and the watch agree. The rule was prose only, so each watch written
# without its line tripped triage-coverage an hour later.

routes() { printf '%s\n' "$@" > "$BATS_TEST_TMPDIR/routes"; export TRIAGE_ROUTES="$BATS_TEST_TMPDIR/routes"; }

@test "--strict refuses a standing watch no routes line names, and a catch-all does not count" {
  legible
  routes $'^check\\(watch\\): other tripped\tagent\t-\tfix it\t-'
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial 'watch w: a standing watch needs its own line'
  run "$SM" validate "$M"
  assert_success
  routes $'^check\\(watch\\): ([a-z-]+) tripped\tagent\t-\tfix it\t-'
  run "$SM" validate --strict "$M"
  assert_failure
  routes $'^check\\(watch\\): w tripped\tagent\tfix-red\tfix it\t-'
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict asks no route of a watch with an expiry, nor on a host with no routes file" {
  legible; without expiry; echo 'expiry: 2026-12-31T00:00:00Z' >> "$M"
  routes $'^check\\(watch\\): other tripped\tagent\t-\tfix it\t-'
  run "$SM" validate --strict "$M"
  assert_success
  legible
  TRIAGE_ROUTES="$BATS_TEST_TMPDIR/none" run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict skips the route of a paused manifest and refuses a file triage would not read" {
  legible
  routes $'^check\\(watch\\): other tripped\tagent\t-\tfix it\t-'
  cp "$M" "$BATS_TEST_TMPDIR/w.yaml.paused"
  run "$SM" validate --strict "$BATS_TEST_TMPDIR/w.yaml.paused"
  assert_success
  cp "$M" "$BATS_TEST_TMPDIR/w.yml"
  run "$SM" validate --strict "$BATS_TEST_TMPDIR/w.yml"
  assert_failure
  assert_output --partial 'the file must be <name>.yaml'
}

# -- --strict: an admin kube context needs lease: tools (ar-7447) ----------------
# Sentinel's units read only the scoped home-k3s kubeconfig, so a probe of a prod context ran blind on
# the fleet lease holder: pmp-user-type-invariant read TRIP for 13 days with prod clean.

kube_watch() {
  legible; without probe; without target; without expect_status
  printf 'probe: command\nexpect_cmd: test "$(kubectl --context %s get ns -o name)" != ""\n' "$1" >> "$M"
  printf '# admin contexts\nhome-k3s\nprod-ctx\n' > "$BATS_TEST_TMPDIR/tools-contexts"
  export FLEET_TOOLS_CONTEXTS_FILE="$BATS_TEST_TMPDIR/tools-contexts"
}

@test "--strict refuses a command watch of an admin-only context with no lease: tools, and plain validate does not" {
  kube_watch prod-ctx
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "names the kubectl context 'prod-ctx', which only the tools lease holder has"
  run "$SM" validate "$M"
  assert_success
  echo 'lease: tools' >> "$M"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict reads the =, quoted, helm and use-context forms, and a lease other than tools does not count" {
  local form
  for form in "--context=prod-ctx" "--context 'prod-ctx'" "--kube-context prod-ctx" "config use-context prod-ctx"; do
    kube_watch home-k3s
    sed -i "s|--context home-k3s|$form|" "$M"
    run "$SM" validate --strict "$M"
    assert_failure
    assert_output --partial "names the kubectl context 'prod-ctx'"
  done
  echo 'lease: fleet' >> "$M"
  run "$SM" validate --strict "$M"
  assert_failure
}

@test "--strict lets the fleet's own context run anywhere, and skips the check on a host with no tools-contexts" {
  kube_watch home-k3s
  run "$SM" validate --strict "$M"
  assert_success
  kube_watch prod-ctx
  FLEET_TOOLS_CONTEXTS_FILE="$BATS_TEST_TMPDIR/none" run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict refuses a kubectl probe of an admin-only context, which cannot take a lease" {
  kube_watch prod-ctx; without expect_cmd; without probe
  printf 'probe: kubectl\ntarget: prod-ctx/ns/app=api\nexpect_rollout: ready\n' >> "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "write it as a command probe with \`lease: tools\`"
}

# -- --strict: a tools-lease probe reaches no loopback service (agent-web-phone-lease) ----------
# agent-web-phone curled 127.0.0.1:8790 under lease: tools, on the workstation, while agent-web ran on the
# fleet holder razer-laptop: ERROR from 2026-12-02 to 12-07.

@test "--strict refuses a loopback address under lease: tools, and allows it without the lease or in plain validate" {
  local host
  for host in 127.0.0.1:8790 127.1:8790 0.0.0.0:8790 localhost.:8790 localhost:8790 '[::1]:8790'; do
    legible; without probe; without target; without expect_status
    printf 'probe: command\nexpect_cmd: curl -sf http://%s/healthz\nlease: tools\n' "$host" >> "$M"
    run "$SM" validate --strict "$M"
    assert_failure
    assert_output --partial "under \`lease: tools\`, so it reads the tools holder"
    run "$SM" validate "$M"
    assert_success
    without lease
    run "$SM" validate --strict "$M"
    assert_success
  done
}

@test "--strict names every loopback host a tools-lease probe reaches, in one line" {
  legible; without probe; without target; without expect_status
  printf 'probe: command\nexpect_cmd: curl -sf http://localhost:1/ && curl -sf http://127.0.0.1:2/\nlease: tools\n' >> "$M"
  run "$SM" validate --strict "$M"
  assert_failure
  assert_output --partial "expect_cmd reaches 127.0.0.1, localhost under"
}

@test "--strict lets a tools-lease probe name a host that only contains a loopback word" {
  legible; without probe; without target; without expect_status
  printf 'probe: command\nexpect_cmd: curl -sf http://notlocalhost.lan:8790/ http://svc-localhost/ http://10.127.0.0.10/ http://localhost.lan/\nlease: tools\n' >> "$M"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "--strict leaves a tools-lease probe alone when it hops to another host first" {
  local cmd
  for cmd in 'kubectl --context home-k3s -n x exec deploy/api -- curl -sf http://localhost:8080/healthz' \
              'ssh razer-laptop curl -sf http://127.0.0.1:8790/healthz' \
              'docker exec web curl -sf http://localhost/' \
              'kubectl -n x port-forward svc/api 18080:80 & curl -sf http://127.0.0.1:18080/'; do
    legible; without probe; without target; without expect_status
    printf 'probe: command\nexpect_cmd: %s\nlease: tools\n' "$cmd" >> "$M"
    run "$SM" validate --strict "$M"
    assert_success
  done
}

# -- labels: what the Command Center groups a watch by (ar-6154) ----------------

@test "labels prints each manifest's sorted system ids and its bookkeeping flag, paused ones too" {
  local d="$BATS_TEST_TMPDIR/watches"; mkdir -p "$d"
  printf 'name: a\nprobe: http\nsystem: [tests, ci]\nbookkeeping: true\n' > "$d/a.yaml"
  printf 'name: b\nprobe: http\nsystem: deploy\n' > "$d/b.yaml"
  printf 'name: c\nprobe: http\nbookkeeping: "true"\n' > "$d/c.yaml.paused"
  printf 'name: [unclosed\n' > "$d/broken.yaml"
  run "$SM" labels "$d"
  assert_success
  assert_output "$(printf 'a\ttrue\tci,tests\nb\tfalse\tdeploy\nc\tfalse\t')"
}

@test "a bookkeeping value that is not a boolean fails validate, so a quoted true is never read as false" {
  legible; without system; printf 'system: ci\nbookkeeping: "true"\n' >> "$M"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial 'bookkeeping must be true or false'
  without bookkeeping; echo 'bookkeeping: true' >> "$M"
  run "$SM" validate --strict "$M"
  assert_success
}

@test "evidence_lines must be an integer from 1 to 1000, so the loop never cuts the evidence to a word" {
  base; echo 'evidence_lines: 200' >> "$M"
  run "$SM" validate "$M"
  assert_success
  for bad in 0 -3 1001 '"200"' 1.5 true lots; do
    base; echo "evidence_lines: $bad" >> "$M"
    run "$SM" validate "$M"
    assert_failure
    assert_output --partial 'evidence_lines must be an integer from 1 to 1000'
  done
}

@test "labels skips a paused twin of a live manifest and an unreadable file, and keeps going" {
  local d="$BATS_TEST_TMPDIR/watches2"; mkdir -p "$d"
  printf 'name: a\nprobe: http\nbookkeeping: true\nsystem: ci\n' > "$d/a.yaml"
  printf 'name: a\nprobe: http\n' > "$d/a.yaml.paused"
  mkdir "$d/dir.yaml"
  printf 'name: z\nprobe: http\nsystem: tests\n' > "$d/z.yaml"
  run "$SM" labels "$d"
  assert_success
  assert_output "$(printf 'a\ttrue\tci\nz\tfalse\ttests')"
}

# -- standing: the beta row "A Sentinel health watch" of stages.md (ar-6543) ----

@test "standing names a project's live, non-bookkeeping, expiry-free watches and no other" {
  local d="$BATS_TEST_TMPDIR/watches3"; mkdir -p "$d"
  printf 'name: a\nprobe: http\nproject: demo\nexpiry: null\n' > "$d/a.yaml"
  printf 'name: b\nprobe: http\nproject: demo\n' > "$d/b.yaml"
  printf 'name: c\nprobe: http\nproject: demo\nexpiry: 60m\n' > "$d/c.yaml"
  printf 'name: d\nprobe: http\nproject: demo\nbookkeeping: true\n' > "$d/d.yaml"
  printf 'name: e\nprobe: http\nproject: demo\n' > "$d/e.yaml.paused"
  printf 'name: f\nprobe: http\nproject: other\n' > "$d/f.yaml"
  printf 'name: [unclosed\n' > "$d/broken.yaml"
  printf 'name: g\nproject: demo\nexpiry: null\n' > "$d/g.yaml"
  printf 'name: h\nprobe: http\nproject: demo\nexpiry: ~\n' > "$d/h.yaml"
  printf 'name: i\nprobe: http\nproject: demo\n' > "$d/i.yaml"
  printf 'name: i\nprobe: http\nproject: demo\n' > "$d/i.yaml.paused"
  run "$SM" standing demo "$d"
  assert_success
  assert_output "$(printf 'a\nb\nh')"
}

@test "standing prints nothing for a project with no health watch, and fails on an unreadable directory" {
  local d="$BATS_TEST_TMPDIR/watches4"; mkdir -p "$d"
  printf 'name: f\nprobe: http\nproject: other\n' > "$d/f.yaml"
  run "$SM" standing demo "$d"
  assert_success
  assert_output ""
  run "$SM" standing demo "$BATS_TEST_TMPDIR/none"
  assert_failure
  assert_output --partial 'unreadable:'
}

@test "standing refuses a missing project and --strict" {
  run "$SM" standing
  assert_failure 2
  run "$SM" standing --strict demo
  assert_failure 2
}

# A command watch whose probe runs rbw, codex or sops reads what only the tools lease holder has.
# Without lease: tools it ran on razer-laptop, the fleet holder, and codex-auth paged "login refused"
# for a login that machine never had (ar-7446).
command_watch() {
  cat > "$M" <<EOF2
name: w
description: probe
probe: command
expect_cmd: $1
interval: 6h
expiry: null
severity: high
created: 2026-12-03T00:00:00-08:00
source: agent
EOF2
}

@test "a probe that runs codex, rbw or sops needs lease: tools in plain validate" {
  local cmd tool
  for cmd in "timeout 60 /usr/bin/codex exec 'OK'" 'K=$(rbw get mem0-key) && test -n "$K"' 'sops -d x.secret.yaml | grep -q KEY' \
    "bash -c 'rbw unlocked'" 'ssh peer "sops -d s.yaml"' 'test -n "$(rbw)"' 'command -v codex'; do
    command_watch "$cmd"
    tool=$(grep -oE 'rbw|codex|sops' <<<"$cmd" | awk 'NR<=1')
    run "$SM" validate "$M"
    assert_failure
    assert_output --partial "expect_cmd runs $tool, which only the tools lease holder has"
    refute_output --partial 'not valid bash'
  done
}

@test "lease: fleet is no tools lease, and a probe that is not a command is left alone" {
  command_watch 'sops -d x.secret.yaml'
  echo 'lease: fleet' >> "$M"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial "add 'lease: tools'"
  base
  echo 'expect_cmd: rbw get k' >> "$M"
  run "$SM" validate "$M"
  assert_success
}

@test "the same probes validate with lease: tools" {
  command_watch "timeout 60 /usr/bin/codex exec 'OK'"
  echo 'lease: tools' >> "$M"
  run "$SM" validate "$M"
  assert_success
}

@test "a tool name inside another word is not a tools call" {
  command_watch 'test -x ./rbw-sync && codex-lint --help && my-sops-check run'
  run "$SM" validate "$M"
  assert_success
}

# The fleet lanes' scoped kubeconfig cannot exec, hand over a client cert, or list every workload kind:
# four home-k3s watches read TRIP on razer-laptop, the fleet holder, with the cluster fine (ar-7612).
@test "kubectl exec, kubectl config view --raw and a helper marked lease: tools need lease: tools" {
  command_watch "kubectl --context home-k3s -n binks-api exec deploy/binks-api -- node -e 'x'"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial "expect_cmd runs kubectl exec, which only the tools lease holder has"
  command_watch "end=\$(kubectl config view --raw --minify --context home-k3s -o jsonpath='{.users[0]}')"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial "expect_cmd runs kubectl config view --raw,"
  command_watch "kubectl config view --raw=true --minify"
  run "$SM" validate "$M"
  assert_failure
  assert_output --partial "expect_cmd runs kubectl config view --raw,"
  local cmd
  for cmd in 'trivy-criticals --max 305' 'timeout 600 "$HOME/.local/bin/trivy-criticals" --context lab'; do
    command_watch "$cmd"
    run "$SM" validate "$M"
    assert_failure
    assert_output --partial "expect_cmd runs trivy-criticals,"
    echo 'lease: tools' >> "$M"
    run "$SM" validate "$M"
    assert_success
  done
}

@test "a kubectl read the scoped account can make, an unmarked helper and exec past a pipe need no lease" {
  local cmd
  for cmd in "kubectl --context home-k3s get nodes --no-headers" "kubectl config view --minify --context home-k3s" \
    'kubectl --context home-k3s get pods -A | grep exec' 'kubectl get pods -n exec' 'black-dev-log-errors' 'trivy-criticals-report --help'; do
    command_watch "$cmd"
    run "$SM" validate "$M"
    assert_success
  done
}

# -- runs-here: the watches this machine cannot run (ar-7433) -------------------------

# watch_cmd <name> <expect_cmd> [<extra line>] -> a command watch in $BATS_TEST_TMPDIR/watches.
watch_cmd() {
  mkdir -p "$BATS_TEST_TMPDIR/watches"
  printf 'name: %s\nprobe: command\nexpect_cmd: %s\nexpect_exit: 0\ninterval: 5m\nexpiry: null\nseverity: high\n%s\n' \
    "$1" "$2" "${3:-}" >"$BATS_TEST_TMPDIR/watches/$1.yaml"
}

@test "runs-here names a tool of the dotfiles that ~/.local/bin lacks, with each watch that runs it" {
  mkdir -p "$HOME/.local/bin"
  watch_cmd a 'true; "$HOME/.local/bin/fleet-node" ready'
  watch_cmd b 'fleet-node peers'
  run "$SM" runs-here "$BATS_TEST_TMPDIR/watches"
  assert_success
  assert_output "$(printf 'fleet-node\ta,b')"
  # Control: linked, it names nothing.
  printf '#!/bin/sh\n' >"$HOME/.local/bin/fleet-node"; chmod +x "$HOME/.local/bin/fleet-node"
  run "$SM" runs-here "$BATS_TEST_TMPDIR/watches"
  assert_success
  assert_output ''
}

@test "runs-here skips a lease: tools watch, a paused one and a probe that is not a command" {
  mkdir -p "$HOME/.local/bin"
  watch_cmd t 'fleet-node ready' 'lease: tools'
  watch_cmd p 'fleet-node ready'
  : >"$BATS_TEST_TMPDIR/watches/p.yaml.paused"
  printf 'name: h\nprobe: http\ntarget: https://example.invalid/fleet-node\nexpect_status: 200\ninterval: 5m\nexpiry: null\nseverity: high\n' >"$BATS_TEST_TMPDIR/watches/h.yaml"
  run "$SM" runs-here "$BATS_TEST_TMPDIR/watches"
  assert_success
  assert_output ''
}

@test "runs-here exits 3 when the watches directory does not exist" {
  run "$SM" runs-here "$BATS_TEST_TMPDIR/none"
  assert_failure 3
  assert_output --partial 'unreadable'
}

# -- --strict: `where:` names no machine the check runs on (ar-7985) ----------------
# 23 live watches said "this workstation" or "razer-laptop" while the lease ran them elsewhere, so the text
# named a machine that did not hold the state it described.

@test "--strict refuses a where that names a machine the check can run on, and plain validate does not" {
  local text
  for text in 'this workstation' 'on the Workstation' 'razer-laptop now' 'razer' 'cachyos-x8664-main' 'localhost (the box)' 'the 7900X'; do
    legible; without where
    printf 'where: %s\n' "$text" >> "$M"
    run "$SM" validate --strict "$M"
    assert_failure
    assert_output --partial "a machine the check can run on"
    run "$SM" validate "$M"
    assert_success
  done
}

@test "--strict allows a where that names a machine as the thing watched or only contains a host word" {
  local text
  for text in 'mac-mini over ssh, launchctl' 'asus-laptop forgejo-restore-drill.timer' 'the machine that runs the check' 'the tools lease holder (lease: tools)' 'workstations-inc.example.invalid' 'razer-blade.example.invalid'; do
    legible; without where
    printf 'where: "%s"\n' "$text" >> "$M"
    run "$SM" validate --strict "$M"
    assert_success
  done
}
