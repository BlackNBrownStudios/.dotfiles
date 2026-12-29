#!/usr/bin/env bats
# `sessions plans <topic>`: plans are found by their title, never their file name (slug-named
# plans were invisible to `ls | grep`, 2026-11-28), a _live copy wins over a project copy, the
# window drops old plans unless --days 0, and each row says phases done of total, Results, epic.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SUBJECT="$REPO_ROOT/.local/bin/sessions"
  P="$HOME/.agent/plans"
  mkdir -p "$P/_live" "$P/agent-runtime" "$HOME/.agent/sessions"
  cat > "$P/_live/pasted-content-id-d99b-delightful-leaf.md" <<'MD'
# Agent-runtime board: a verified ledger of every row, then cut it

epic: ar-5389

## Context

did we fix it

## Phases

- [x] ledger (#1)
- [ ] cut
MD
  # The project copy of the same file name is older and says something else: the _live copy is read.
  printf '# A stale copy about kubernetes\n' > "$P/agent-runtime/pasted-content-id-d99b-delightful-leaf.md"
  cat > "$P/agent-runtime/wahts-biggest-streamed-comet.md" <<'MD'
# dotfiles PRs land in minutes again: CI stops queueing on the runner pool

## Results

landed
MD
  printf '# Waybar chip width for the agent board\n' > "$P/_live/ar-1.md"
  printf '# An old board ledger from last year\n' > "$P/_live/old.md"
  touch -d '-60 days' "$P/_live/old.md"
}

@test "a slug-named plan is found by its title, with its phases and epic" {
  run "$SUBJECT" plans agent-runtime board ledger
  assert_success
  assert_line --index 0 --regexp '^AGE +PHASES +RESULTS +EPIC +TITLE$'
  assert_line --index 1 --regexp '1/2 +- +ar-5389 +Agent-runtime board: a verified ledger'
  assert_output --partial '~/.agent/plans/_live/pasted-content-id-d99b-delightful-leaf.md'
  refute_output --partial 'stale copy'
}

@test "an archived plan with a _live twin of the same name is listed once, as the _live one" {
  mkdir -p "$P/_archive/_live"
  printf '# An older twin about kubernetes\n' > "$P/_archive/_live/ar-1.md"
  run "$SUBJECT" plans kubernetes twin
  assert_success
  refute_output --partial 'older twin'
}

@test "a plan with Results says so, and an unrelated topic finds no plan" {
  run "$SUBJECT" plans dotfiles runner queueing
  assert_success
  assert_line --index 1 --regexp '^[0-9a-z]+ +- +yes +- +dotfiles PRs land in minutes'
  run "$SUBJECT" plans kubernetes ingress certificate
  assert_success
  refute_output --partial 'Agent-runtime'
  refute_output --partial 'stale copy'
}

@test "the window leaves old plans out unless --days 0" {
  run "$SUBJECT" plans board ledger
  refute_output --partial 'old board ledger'
  run "$SUBJECT" plans --days 0 board ledger
  assert_output --partial 'old board ledger'
}

@test "a plan written after the cache is found on the next run" {
  run "$SUBJECT" plans board ledger
  printf '# Board ledger recount after the intake cap\n' > "$P/_live/new.md"
  touch -d '+1 minute' "$P/_live/new.md"
  run "$SUBJECT" plans board ledger recount
  assert_output --partial 'Board ledger recount after the intake cap'
}

@test "--brief is one line per plan for the preflight" {
  run "$SUBJECT" plans --brief -n 1 agent-runtime board ledger
  assert_success
  assert_output --regexp '^- Agent-runtime board: a verified ledger of every row, then cut it \([0-9a-z]+ old, phases 1/2, results -, epic ar-5389\): ~/.agent/plans/_live/pasted-content-id-d99b-delightful-leaf.md$'
}

@test "same-named plans in two projects both show, and a moved plan is found at its new path" {
  mkdir -p "$P/notes-cockpit" "$P/_archive"
  printf '# Cockpit tabs for the yamaha cluster\n' > "$P/notes-cockpit/twin.md"
  printf '# Agent-runtime yamaha cluster sweep\n' > "$P/agent-runtime/twin.md"
  run "$SUBJECT" plans yamaha cluster
  assert_success
  assert_output --partial 'notes-cockpit/twin.md'
  assert_output --partial 'agent-runtime/twin.md'
  # mv keeps the file's mtime; the dir it left and the one it joined change, so the cache rebuilds.
  touch -d '-1 minute' "$XDG_CACHE_HOME/sessions/plans.tsv"
  mv "$P/agent-runtime/wahts-biggest-streamed-comet.md" "$P/_archive/"
  run "$SUBJECT" plans dotfiles runner queueing
  assert_success
  assert_output --partial '~/.agent/plans/_archive/wahts-biggest-streamed-comet.md'
}

@test "the cache and its temp files stay out of the synced ~/.agent store" {
  # Committed there, two hosts rebuilt it and the merge conflict stopped a store sync (ar-3439).
  run "$SUBJECT" plans board ledger
  assert_success
  assert [ -s "$XDG_CACHE_HOME/sessions/plans.tsv" ]
  run find "$HOME/.agent" -name 'plans.tsv' -o -name '.plans*'
  assert_output ''
}

@test "--days and -n each need a number" {
  run "$SUBJECT" plans board --days
  assert_failure 2
  assert_output --partial '--days takes a number'
  run "$SUBJECT" plans board -n 0
  assert_failure 2
}

@test "a topic of more than three terms needs three shared with a title, so a long prompt's chance pair matches nothing" {
  run "$SUBJECT" plans --brief agent-runtime runner another pool
  assert_success
  assert_output ""
  run "$SUBJECT" plans --brief runner queueing pool another
  assert_output --partial "dotfiles PRs land in minutes again"
}

@test "a finished plan the nightly archiver moved to _archive/_live is still found" {
  mkdir -p "$P/_archive/_live"
  printf '# Zebra migration ledger that finished\n\n## Phases\n\n- [x] done (#9)\n' > "$P/_archive/_live/zebra-ledger.md"
  run "$SUBJECT" plans zebra migration
  assert_success
  assert_output --partial '_archive/_live/zebra-ledger.md'
}
