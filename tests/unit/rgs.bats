#!/usr/bin/env bats
# rgs: few hits print with their lines around them (rg -n -C), many print as the numbered list with a
# count line, a call that asks for its own shape runs rg as given, and rg's exit code passes through.
# rg is a stub (the test image has none): --count prints $COUNTS, any other call prints its argv.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  RGS="$BATS_TEST_DIRNAME/../../.local/bin/rgs"
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat > "$BATS_TEST_TMPDIR/bin/rg" <<'EOF'
#!/usr/bin/env bash
case " $* " in
  *" --count "*) [[ -n $COUNTS ]] || exit 1; printf '%s\n' "$COUNTS" ;;
  *) [[ -n $COUNTS ]] || exit "${RC:-1}"; echo "rg $*" ;;
esac
EOF
  chmod +x "$BATS_TEST_TMPDIR/bin/rg"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

@test "few hits: one rg call prints each with 20 lines around it" {
  COUNTS=$'src/a.sh:2\nsrc/b.sh:3' run "$RGS" foo src </dev/null
  assert_success
  assert_output 'rg -n --with-filename -C 20 --max-columns 300 --max-columns-preview foo src'
}

@test "more hits than RGS_MAX_HITS: the numbered list and a count line, no context" {
  COUNTS=$'src/a.sh:4\nsrc/b.sh:3' run "$RGS" -g '*.sh' foo src </dev/null
  assert_success
  assert_line --index 0 'rg -n --with-filename --max-columns 300 --max-columns-preview -g *.sh foo src'
  assert_line --index 1 'rgs: 7 hits in 2 files, over 5, so listed without context; narrow the pattern or path for their lines'
  COUNTS='src/a.sh:7' RGS_MAX_HITS=8 RGS_CONTEXT=5 run "$RGS" foo src </dev/null
  assert_output --partial ' -C 5 '
}

@test "a path with a colon is counted by its last field" {
  COUNTS='src/a:b.sh:6' run "$RGS" foo src </dev/null
  assert_line --index 1 --partial 'rgs: 6 hits in 1 files'
}

@test "a call that asks for its own shape runs rg as given" {
  for shape in -l -c -A3 -C5 -B -il -nC5 --json --files-with-matches; do
    COUNTS='src/a.sh:1' run "$RGS" "$shape" foo src </dev/null
    assert_output "rg -n $shape foo src"
  done
}

@test "negative control: no match prints nothing and exits 1, as rg does" {
  COUNTS='' run "$RGS" foo src </dev/null
  assert_failure 1
  assert_output ''
}

@test "piped stdin is searched once, as rg -n" {
  COUNTS='x' run bash -c "echo foo | '$RGS' foo"
  assert_output 'rg -n foo'
}

@test "an error with no hits keeps rg's own exit code" {
  COUNTS='' RC=2 run "$RGS" foo missing </dev/null
  assert_failure 2
}

@test "--help prints the usage" {
  run "$RGS" --help </dev/null
  assert_success
  assert_line --index 0 --partial 'rgs: search and read in one call'
}
