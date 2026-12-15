#!/usr/bin/env bats
# rbw-put: creates an rbw entry from stdin through rbw add's editor. rbw is a stub that keeps each
# entry as a file and runs $EDITOR on add the way rbw does; script(1) is the real one.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  PUT="$BATS_TEST_DIRNAME/../../.local/bin/rbw-put"
  export STORE="$BATS_TEST_TMPDIR/store"
  mkdir -p "$STORE" "$BATS_TEST_TMPDIR/bin"
  cat >"$BATS_TEST_TMPDIR/bin/rbw" <<'STUB'
#!/usr/bin/env bash
case $1 in
  get) [[ -f $STORE/$3_$4 ]] && head -n1 "$STORE/$3_$4" | sed "s/${MANGLE:-^$}/Z/" ;;
  list) [[ -z ${LIST_FAIL:-} ]] || exit 1
        for f in "$STORE"/*; do [[ -e $f ]] && b=${f##*/} && printf '%s\t%s\n' "${b%%_*}" "${b#*_}"; done; true ;;
  add) [[ -z ${ADD_FAIL:-} ]] || { echo "agent locked"; exit 1; }
       f=$(mktemp); "$EDITOR" "$f"; mv "$f" "$STORE/$3_$4" ;;
  sync) ;;
  *) exit 9 ;;
esac
STUB
  chmod +x "$BATS_TEST_TMPDIR/bin/rbw"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

@test "saves the secret and the notes, and reads the secret back" {
  run bash -c "printf 's3cret\n\nclient_id: abc\n' | '$PUT' infra demo"
  assert_success
  assert_output --partial "saved infra/demo"
  run cat "$STORE/infra_demo"
  assert_output "$(printf 's3cret\n\nclient_id: abc')"
}

@test "refuses an entry that already exists and leaves it alone" {
  printf 'old\n' >"$STORE/infra_demo"
  run bash -c "printf 'new\n' | '$PUT' infra demo"
  assert_failure
  assert_output --partial "already exists"
  run cat "$STORE/infra_demo"
  assert_output "old"
}

@test "an empty secret line adds nothing" {
  run bash -c "printf '\nnotes\n' | '$PUT' infra demo"
  assert_failure
  assert_output --partial "empty"
  [[ ! -e $STORE/infra_demo ]]
}

@test "a read-back that differs fails" {
  run bash -c "printf 's3cret\n' | MANGLE=s '$PUT' infra demo"
  assert_failure
  assert_output --partial "differs"
}

@test "wrong arguments print usage" {
  run bash -c "printf 'x\n' | '$PUT' infra"
  assert_failure 2
  assert_output --partial "usage"
}

@test "a secret with no trailing newline reads back equal" {
  run bash -c "printf 'a%%b\$c' | '$PUT' infra demo"
  assert_success
  run cat "$STORE/infra_demo"
  assert_output 'a%b$c'
}

@test "a failed rbw list stops before any add" {
  run bash -c "printf 's\n' | LIST_FAIL=1 '$PUT' infra demo"
  assert_failure
  assert_output --partial "rbw list failed"
  [[ ! -e $STORE/infra_demo ]]
}

@test "a failed rbw add says so with rbw's output" {
  run bash -c "printf 's\n' | ADD_FAIL=1 '$PUT' infra demo"
  assert_failure
  assert_output --partial "rbw add failed"
  assert_output --partial "agent locked"
}

@test "editor mode refuses a stray RBW_PUT_SRC" {
  run env RBW_PUT_SRC=/dev/null "$PUT" infra demo
  assert_failure 2
  [[ ! -e infra ]]
}
