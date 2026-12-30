#!/usr/bin/env bats
# projects-finder -- Prefix+p, the projects finder (fleet crate).
#
# integ tier: the binary runs as a subprocess against the recording `notes` stub, so no test
# here reads or writes a vault. The picker is not driven (the fzf stub aborts). Rows and key
# transforms are unit tests in projects_finder/mod.rs; here: the exact `notes` write each
# write verb issues, the hub request Enter makes (--board) and the preview's hub call.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  PROJECTS_SH="$(cd "$REPO_ROOT/.local/src/target/release" && pwd -P)/projects-finder"
  export PROJECTS_SH PANEL_NO_COLOR=1

  # Five projects across three profiles: one per stage plus an unstaged one, so the sort has
  # an order to get wrong, and a draft so the filter has something to drop. Two alphas with
  # different open counts pin the tie-break.
  printf '%s\n' \
    $'bnb\tsmall-alpha\talpha\tv1.0.0\t2\t0\t2\t0\t0\t0\t/v/small/README.md' \
    $'bnb\tbig-alpha\talpha\tv1.0.0\t9\t1\t5\t3\t4\t7\t/v/big/README.md' \
    $'personal\tidea\tdraft\tv0.0.1\t1\t0\t1\t0\t0\t0\t/v/idea/README.md' \
    $'longprofilename\twork\t\tv0.0.1\t3\t0\t3\t0\t0\t0\t/v/work/README.md' \
    $'personal\tsite\tprod\tv2.0.0\t0\t0\t0\t0\t0\t0\t/v/site/README.md' \
    >"$NOTES_FIXTURE/stats"
}

# --- the repo ---------------------------------------------------------------

@test "--repo resolves a project through project-map.json, and a notes-only one fails" {
  mkdir -p "$BATS_TEST_TMPDIR/checkout"
  printf '{"paths":{"%s":"big-repo"},"trackers":{"big-alpha":{"repo":"big-repo"},"_comment":"x"}}\n' \
    "$BATS_TEST_TMPDIR/checkout" >"$BATS_TEST_TMPDIR/map.json"
  export PROJECT_MAP_FILE="$BATS_TEST_TMPDIR/map.json"
  run "$PROJECTS_SH" --repo big-alpha
  assert_success
  assert_output "$BATS_TEST_TMPDIR/checkout"
  run "$PROJECTS_SH" --repo idea
  assert_failure
  assert_output ''
}

# --- writes -------------------------------------------------------------------

@test "archive needs a y, and anything else writes nothing" {
  run bash -c "printf 'n\n' | '$PROJECTS_SH' --archive bnb big-alpha"
  run grep -c -F -- '--archive' "$NOTES_FIXTURE/calls.log"
  assert_output '0'
  run bash -c "printf 'y\n' | '$PROJECTS_SH' --archive bnb big-alpha"
  run grep -F -- '--archive' "$NOTES_FIXTURE/calls.log"
  assert_output 'notes --profile bnb projects --archive big-alpha'
}

@test "--board asks the hub for its Board searched to the project, then goes to its window" {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  for c in hub tmx; do
    printf '#!/bin/sh\necho "%s $*" >>"%s/calls"\n' "$c" "$BATS_TEST_TMPDIR" >"$BATS_TEST_TMPDIR/bin/$c"
    chmod +x "$BATS_TEST_TMPDIR/bin/$c"
  done
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" run "$PROJECTS_SH" --board bnb big-alpha
  assert_success
  run cat "$BATS_TEST_TMPDIR/calls"
  assert_output $'hub tab projects bnb/big-alpha\ntmx goto hub hub:board'
}

@test "--open sets the hub Projects tab to the project, then opens the sheet in the hub editor" {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  for c in hub tmx; do
    printf '#!/bin/sh\necho "%s $*" >>"%s/calls"\n' "$c" "$BATS_TEST_TMPDIR" >"$BATS_TEST_TMPDIR/bin/$c"
    chmod +x "$BATS_TEST_TMPDIR/bin/$c"
  done
  local sheet="$BATS_TEST_TMPDIR/big-alpha/README.md"
  mkdir -p "${sheet%/*}" && : >"$sheet"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" run "$PROJECTS_SH" --open bnb big-alpha "$sheet"
  assert_success
  run cat "$BATS_TEST_TMPDIR/calls"
  assert_output "$(printf 'hub tab projects bnb/big-alpha\ntmx open hub %s 1' "$sheet")"
}

@test "--open with no sheet file goes to the project's board instead of failing in tmx open" {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  for c in hub tmx; do
    printf '#!/bin/sh\necho "%s $*" >>"%s/calls"\n' "$c" "$BATS_TEST_TMPDIR" >"$BATS_TEST_TMPDIR/bin/$c"
    chmod +x "$BATS_TEST_TMPDIR/bin/$c"
  done
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" run "$PROJECTS_SH" --open notes scratch ''
  assert_success
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" run "$PROJECTS_SH" --open notes scratch "$BATS_TEST_TMPDIR/missing.md"
  assert_success
  run cat "$BATS_TEST_TMPDIR/calls"
  assert_output $'hub tab projects notes/scratch\ntmx goto hub hub:board\nhub tab projects notes/scratch\ntmx goto hub hub:board'
}

@test "--open still opens the sheet when the hub tab request fails" {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/bin/sh\nexit 1\n' >"$BATS_TEST_TMPDIR/bin/hub"
  printf '#!/bin/sh\necho "tmx $*" >>"%s/calls"\n' "$BATS_TEST_TMPDIR" >"$BATS_TEST_TMPDIR/bin/tmx"
  chmod +x "$BATS_TEST_TMPDIR/bin/hub" "$BATS_TEST_TMPDIR/bin/tmx"
  : >"$BATS_TEST_TMPDIR/s.md"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" run "$PROJECTS_SH" --open bnb big-alpha "$BATS_TEST_TMPDIR/s.md"
  assert_success
  run cat "$BATS_TEST_TMPDIR/calls"
  assert_output "tmx open hub $BATS_TEST_TMPDIR/s.md 1"
}

@test "--preview prints the hub's card for the project at the preview's width" {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/bin/sh\necho "COLUMNS=$COLUMNS hub $*"\n' >"$BATS_TEST_TMPDIR/bin/hub"
  chmod +x "$BATS_TEST_TMPDIR/bin/hub"
  FZF_PREVIEW_COLUMNS=61 PATH="$BATS_TEST_TMPDIR/bin:$PATH" run "$PROJECTS_SH" --preview bnb big-alpha
  assert_success
  assert_output 'COLUMNS=61 hub --once --tab projects bnb/big-alpha'
}

@test "--preview without hub says so and succeeds, so the pane is never an error" {
  local d nohub=''
  IFS=: read -ra dirs <<<"$PATH"
  for d in "${dirs[@]}"; do [ -x "$d/hub" ] || nohub="$nohub:$d"; done
  PATH="${nohub#:}" run "$PROJECTS_SH" --preview bnb big-alpha
  assert_success
  assert_output --partial 'hub not on PATH'
}

@test "the task verbs are gone: the hub Board is the one task view" {
  for v in --tasks --header --task-add --task-move --task-done; do
    run "$PROJECTS_SH" "$v" bnb big-alpha
    assert_failure
    assert_output --partial 'unknown verb'
  done
}

# --- the panel contract ---------------------------------------------------------

@test "--help prints the header, keys included" {
  run "$PROJECTS_SH" --help
  assert_success
  assert_output --partial 'Verbs:'
  assert_output --partial 'hub Projects'
  assert_output --partial '--preview'
  assert_output --partial 'hub notes editor'
  refute_output --partial '#!'
}

@test "an unknown verb is rejected, not treated as the picker" {
  run "$PROJECTS_SH" --nope
  assert_failure
  assert_output --partial 'unknown verb'
}
