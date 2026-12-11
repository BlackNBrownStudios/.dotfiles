#!/usr/bin/env bats
# deck (.local/src/deck): the Marp wrapper. The theme-set and templates are the repo's own marp-slide
# skill assets; marp, mmdc and d2 are stubs that log their argv, so no browser or network is needed
# (ar-8996).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)"
  DECK="$REPO/.local/src/deck/deck"
  export DECK_THEMES_DIR="$REPO/.claude/skills/authoring/marp-slide/assets/themes"
  export HOME="$BATS_TEST_TMPDIR/home"
  export DECK_HOME="$BATS_TEST_TMPDIR/decks"
  BIN="$BATS_TEST_TMPDIR/bin"
  LOG="$BATS_TEST_TMPDIR/calls"
  mkdir -p "$HOME" "$BIN"
  : >"$LOG"
  printf '#!/bin/sh\nprintf "marp %%s\\n" "$*" >> "%s"\n' "$LOG" >"$BIN/marp"
  chmod +x "$BIN/marp"
  export PATH="$BIN:$PATH"
}

deck_md() { printf -- '---\nmarp: true\ntheme: %s\n---\n# hi\n' "${2:-kb-basic}" >"$1"; }

@test "help and no command print the usage, exit 0; an unknown command exits 1" {
  run "$DECK" help
  assert_success
  assert_output --partial 'deck new      <name>'
  run "$DECK"
  assert_success
  assert_output --partial 'deck doctor'
  run "$DECK" frobnicate
  assert_failure 1
  assert_output --partial 'deck: unknown command: frobnicate'
}

@test "themes lists every kb theme of the set with its file" {
  run "$DECK" themes
  assert_success
  assert_output --partial 'kb-basic'
  assert_output --partial "$DECK_THEMES_DIR/theme-basic.css"
}

@test "a missing theme-set is the one error that names the fix" {
  # In a checkout the in-repo path still resolves, so only a copy of the script can lack all three.
  cp "$DECK" "$BATS_TEST_TMPDIR/deck-copy"
  DECK_THEMES_DIR="$BATS_TEST_TMPDIR/none" HOME="$BATS_TEST_TMPDIR/empty" run "$BATS_TEST_TMPDIR/deck-copy" themes
  assert_failure 1
  assert_output --partial 'theme-set not found'
}

@test "new scaffolds the template into DECK_HOME, accepts the theme with or without kb-, and refuses to overwrite" {
  run "$DECK" new talk --theme tech
  assert_success
  assert_output --partial "Created $DECK_HOME/talk.md (theme kb-tech)"
  assert [ -s "$DECK_HOME/talk.md" ]
  run "$DECK" new talk
  assert_failure 1
  assert_output --partial 'exists (use --force to overwrite)'
  run "$DECK" new talk.md --theme kb-dark --force
  assert_success
  assert_output --partial 'theme kb-dark'
}

@test "new with no name, an unknown theme or a stray option dies with the reason" {
  run "$DECK" new
  assert_failure 1
  assert_output --partial 'need a deck name'
  run "$DECK" new x --theme nosuch
  assert_failure 1
  assert_output --partial "no template for theme 'nosuch'"
  run "$DECK" new x --wat
  assert_failure 1
  assert_output --partial 'new: unknown option: --wat'
}

@test "new --dir puts the deck elsewhere" {
  run "$DECK" new talk --dir "$BATS_TEST_TMPDIR/elsewhere"
  assert_success
  assert [ -f "$BATS_TEST_TMPDIR/elsewhere/talk.md" ]
}

@test "list shows only marp decks, with their theme" {
  mkdir -p "$DECK_HOME"
  deck_md "$DECK_HOME/a.md" kb-tech
  printf '# plain notes\n' >"$DECK_HOME/notes.md"
  run "$DECK" list
  assert_success
  assert_output --partial 'a.md'
  assert_output --partial '[kb-tech]'
  refute_output --partial 'notes.md'
  run "$DECK" list "$BATS_TEST_TMPDIR/nodir"
  assert_failure 1
  assert_output --partial 'list: no such directory'
}

@test "build renders one deck to pdf with the theme-set, and honours --format and -o" {
  deck_md "$BATS_TEST_TMPDIR/s.md"
  run "$DECK" build "$BATS_TEST_TMPDIR/s.md"
  assert_success
  run cat "$LOG"
  assert_output "marp $BATS_TEST_TMPDIR/s.md -o $BATS_TEST_TMPDIR/s.pdf --theme-set $DECK_THEMES_DIR --allow-local-files"
  : >"$LOG"
  run "$DECK" build "$BATS_TEST_TMPDIR/s.md" --format html -o "$BATS_TEST_TMPDIR/out.html"
  assert_success
  run cat "$LOG"
  assert_output --partial "-o $BATS_TEST_TMPDIR/out.html"
}

@test "build of a bare name finds it in DECK_HOME, of a directory builds every marp deck and counts them" {
  mkdir -p "$DECK_HOME"
  deck_md "$DECK_HOME/one.md"
  deck_md "$DECK_HOME/two.md"
  printf '# no\n' >"$DECK_HOME/skip.md"
  run "$DECK" build one --format pptx
  assert_success
  assert_output --partial "one.md => $DECK_HOME/one.pptx"
  run "$DECK" build
  assert_success
  assert_output --partial 'Built 2 deck(s).'
  run "$DECK" build "$DECK_HOME" -o x.pdf
  assert_failure 1
  assert_output --partial '-o only applies to a single deck file'
}

@test "build refuses a bad format, a missing target and a stray option" {
  run "$DECK" build --format docx
  assert_failure 1
  assert_output --partial '--format must be pdf|html|pptx'
  run "$DECK" build nosuch
  assert_failure 1
  assert_output --partial 'no such deck or path: nosuch'
  run "$DECK" build --wat
  assert_failure 1
  assert_output --partial 'build: unknown option: --wat'
}

@test "watch serves the deck's folder on the port asked for through marp -s" {
  deck_md "$BATS_TEST_TMPDIR/s.md"
  run "$DECK" watch "$BATS_TEST_TMPDIR/s.md" --port 9123
  assert_success
  assert_output --partial 'http://localhost:9123/s.md'
  run cat "$LOG"
  assert_output "marp -s $BATS_TEST_TMPDIR --theme-set $DECK_THEMES_DIR --allow-local-files"
}

@test "diagrams renders sibling .d2 and .mmd through their tools" {
  mkdir -p "$BATS_TEST_TMPDIR/d"
  : >"$BATS_TEST_TMPDIR/d/a.d2"
  : >"$BATS_TEST_TMPDIR/d/b.mmd"
  for t in d2 mmdc; do
    printf '#!/bin/sh\nprintf "%s %%s\\n" "$*" >> "%s"\n' "$t" "$LOG" >"$BIN/$t"
    chmod +x "$BIN/$t"
  done
  run "$DECK" diagrams "$BATS_TEST_TMPDIR/d"
  assert_success
  assert_output --partial "a.d2 => $BATS_TEST_TMPDIR/d/a.svg"
  assert_output --partial "b.mmd => $BATS_TEST_TMPDIR/d/b.svg"
  run cat "$LOG"
  assert_line "d2 $BATS_TEST_TMPDIR/d/a.d2 $BATS_TEST_TMPDIR/d/a.svg"
  assert_line "mmdc -i $BATS_TEST_TMPDIR/d/b.mmd -o $BATS_TEST_TMPDIR/d/b.svg"
}

@test "a diagram tool that is not installed is a hint on stderr, never a failure" {
  mkdir -p "$BATS_TEST_TMPDIR/d" "$BATS_TEST_TMPDIR/bare"
  : >"$BATS_TEST_TMPDIR/d/b.mmd"
  # A PATH of only what deck itself runs, so a host mmdc never answers.
  for t in env bash dirname readlink sed grep ls wc tr basename mkdir cp cat; do ln -s "$(command -v "$t")" "$BATS_TEST_TMPDIR/bare/$t"; done
  run env PATH="$BATS_TEST_TMPDIR/bare" "$BASH" "$DECK" diagrams "$BATS_TEST_TMPDIR/d"
  assert_success
  assert_output --partial 'missing: mermaid (mmdc)'
}

@test "doctor reports the toolchain rows and the theme count" {
  run "$DECK" doctor
  assert_success
  assert_output --partial 'deck doctor ('
  assert_output --partial "$BIN/marp"
  assert_output --partial 'theme-set'
  assert_output --partial "$DECK_THEMES_DIR"
  assert_output --partial 'todo'
}
