#!/usr/bin/env bats
# md-export (.local/src/markdown): pandoc plus the shared theme.css, HTML self-contained and PDF through
# weasyprint; here pandoc and weasyprint are stubs that log their argv, so the test pins what md-export
# asks of them and what it refuses first (ar-8996).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)"
  MD="$REPO/.local/src/markdown/md-export"
  THEME="$REPO/.local/src/markdown/theme.css"
  BIN="$BATS_TEST_TMPDIR/bin"
  W="$BATS_TEST_TMPDIR/work"
  mkdir -p "$BIN" "$W"
  # $BIN holds only what the script itself needs, so a host pandoc or weasyprint never answers.
  for t in env bash dirname readlink basename sed cat; do ln -s "$(command -v "$t")" "$BIN/$t"; done
  printf '# Title\n\nbody\n' >"$W/in.md"
  BASH_BIN="$(command -v bash)"
}

# md <args>: md-export on a PATH of only $BIN.
md() { PATH="$BIN" "$BASH_BIN" "$MD" "$@"; }

stub() { # stub <name>: log argv to $W/<name>.log, and write the file after -o
  printf '#!/bin/sh\nprintf "%%s\\n" "$*" >> "%s/%s.log"\nwhile [ $# -gt 0 ]; do [ "$1" = -o ] && : > "$2"; shift; done\n' "$W" "$1" >"$BIN/$1"
  chmod +x "$BIN/$1"
}

@test "--help prints the usage block and exits 0; no command prints it and exits 1" {
  run md --help
  assert_success
  assert_output --partial 'md-export html  IN.md'
  run "$BASH_BIN" "$MD"
  assert_failure 1
  assert_output --partial 'md-export pdf   IN.md'
}

@test "an unknown option, an unknown command and a missing css each exit 1 with the reason" {
  run md --bogus
  assert_failure 1
  assert_output --partial 'md-export: unknown option: --bogus'
  run md frobnicate
  assert_failure 1
  assert_output --partial 'unknown command: frobnicate'
  run md --css "$W/none.css" html "$W/in.md"
  assert_failure 1
  assert_output --partial 'stylesheet not found'
}

@test "html with no input or a missing file is refused before pandoc is looked for" {
  run md html
  assert_failure 1
  assert_output --partial 'html: need IN.md'
  run md html "$W/gone.md"
  assert_failure 1
  assert_output --partial "no such file: $W/gone.md"
}

@test "html without pandoc names the missing dependency" {
  run md html "$W/in.md"
  assert_failure 1
  assert_output --partial 'missing dependency: pandoc'
}

@test "html runs pandoc self-contained with the shared theme and the file name as title" {
  stub pandoc
  run md html "$W/in.md"
  assert_success
  assert_output "wrote $W/in.html"
  assert [ -f "$W/in.html" ]
  run cat "$W/pandoc.log"
  assert_output "$W/in.md -o $W/in.html --standalone --embed-resources --css $THEME --metadata title=in"
}

@test "html takes an explicit output path and --css swaps the stylesheet" {
  stub pandoc
  printf 'p{}\n' >"$W/mine.css"
  run md --css "$W/mine.css" html "$W/in.md" "$W/out.html"
  assert_success
  assert_output "wrote $W/out.html"
  run cat "$W/pandoc.log"
  assert_output --partial "-o $W/out.html"
  assert_output --partial "--css $W/mine.css"
}

@test "pdf needs weasyprint, and with it renders through the same css" {
  stub pandoc
  run md pdf "$W/in.md"
  assert_failure 1
  assert_output --partial 'missing dependency: weasyprint'
  stub weasyprint
  run md pdf "$W/in.md"
  assert_success
  assert_output "wrote $W/in.pdf"
  run cat "$W/pandoc.log"
  assert_output --partial "--pdf-engine=weasyprint --css $THEME"
}

@test "both writes the html and the pdf next to the input" {
  stub pandoc
  stub weasyprint
  run md both "$W/in.md"
  assert_success
  assert_line "wrote $W/in.html"
  assert_line "wrote $W/in.pdf"
}

@test "a symlink to md-export still finds theme.css beside the real script" {
  stub pandoc
  ln -s "$MD" "$W/md-export"
  run env PATH="$BIN" "$BASH_BIN" "$W/md-export" html "$W/in.md"
  assert_success
  run cat "$W/pandoc.log"
  assert_output --partial "--css $THEME"
}
