#!/usr/bin/env bats
# tests/rust.sh's crate pool (RUST_JOBS): build units gate at once up to the pool size, print in crate
# order, and one crate's failure reds the gate while the others still run; the members of one
# workspace are one unit and share its cargo test. Over a stub cargo; the real toolchain path is prepush_hook.bats.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)"
  W="$BATS_TEST_TMPDIR/w"
  mkdir -p "$W/tests" "$W/c/a" "$W/c/b"
  cp "$REPO/tests/rust.sh" "$REPO/tests/rust-toolchain" "$W/tests/"
  bin="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$bin"
  # rustup lists the pinned toolchain, so rust.sh installs nothing.
  printf '#!/usr/bin/env bash\n[ "$1 $2" = "toolchain list" ] && echo "%s-x86_64-unknown-linux-gnu"\nexit 0\n' "$(<"$REPO/tests/rust-toolchain")" >"$bin/rustup"
  printf '#!/usr/bin/env bash\nexit 0\n' >"$bin/rustc"
  # cargo test for crate a reads the fifo that cargo test for crate b writes: both pass only when
  # they run at the same time. The timeouts bound a serial run, where neither side meets the other.
  cat >"$bin/cargo" <<'EOF'
#!/usr/bin/env bash
case $1 in test|clippy|check|fmt) ;; *) exit 0 ;; esac
for a; do case $prev in --manifest-path) crate=$(basename "$(dirname "$a")") ;; -p) pkgs+=" -p $a" ;; esac; prev=$a; done
case " $* " in *" --all "*) all=' --all' ;; esac
echo "stub $1 $crate${pkgs:-}${all:-}"
[ "$1 $crate" = "${STUB_FAIL_STEP:-}" ] && exit 1
[ "$1" = test ] || exit 0
[ "$crate" = "${STUB_FAIL:-}" ] && exit 1
[ -n "${STUB_FAIL:-}" ] && exit 0
case $crate in
  a) timeout 3 cat "$FIFO" >/dev/null ;;
  b) timeout 3 sh -c 'echo met >"$FIFO"' ;;
esac
EOF
  chmod +x "$bin"/*
  export FIFO="$BATS_TEST_TMPDIR/fifo" RUSTUP_HOME="$BATS_TEST_TMPDIR/rustup" PATH="$bin:$PATH"
  mkfifo "$FIFO"
}

gate() { (cd "$W" && tests/rust.sh c/a c/b); }

@test "a pool of two gates both crates at once, each line under its crate's name, the ran list in crate order" {
  RUST_JOBS=2 run gate
  assert_success
  assert_output --partial "[a] cargo test: a PASSED"
  assert_output --partial "[b] cargo test: b PASSED"
  assert_output --partial "[b] cargo fmt: b clean"
  assert_output --partial "ran test:a,clippy:a,fmt:a,test:b,clippy:b,fmt:b"
}

@test "negative control: the default pool of one runs the crates in the foreground one after another, so the fifo pair never meets" {
  run --separate-stderr gate
  assert_failure 1
  [[ "$stderr" == *"cargo test: a FAILED"* ]]
  assert_output --partial "cargo fmt: a clean"
  refute_output --partial "[a]"
}

@test "one crate's failure reds the gate and the other crate still runs every step" {
  STUB_FAIL=b RUST_JOBS=2 run gate
  assert_failure 1
  assert_output --partial "[b] cargo test: b FAILED"
  assert_output --partial "[b] cargo fmt: b clean"
  assert_output --partial "[a] cargo test: a PASSED"
  assert_output --partial "[a] cargo fmt: a clean"
}

@test "a RUST_JOBS that is not a positive integer is refused before any crate runs" {
  RUST_JOBS=0 run gate
  assert_failure 1
  assert_output --partial "RUST_JOBS must be a positive integer"
  refute_output --partial "stub test"
}

# The .local/src workspace (ar-10965): its members share one target/, so they gate in one job, and fmt
# checks each member alone (--all on a member formats the whole workspace).
members() {
  printf '[workspace]\nmembers = ["a", "b"]\n' >"$W/c/Cargo.toml"
  printf '[package]\nname = "a"\n' >"$W/c/a/Cargo.toml"
  printf '[package]\nname = "b-pkg" # not its directory\n' >"$W/c/b/Cargo.toml"
}

# One cargo run per member rebuilt the crates they share for each one's features, up to 17 min of the
# rust job's 20 (ar-11425), and 11 serial clippy runs took 285-316 s p50 on PR and merge queue runs.
@test "two members of one workspace share one cargo test and one cargo clippy, fmt takes each alone without --all" {
  members
  STUB_FAIL=none RUST_JOBS=2 run gate
  assert_success
  assert_equal "$(grep -c 'stub test' <<<"$output")" 1
  assert_equal "$(grep -c 'stub clippy' <<<"$output")" 1
  assert_line "[a+b] stub test c -p a -p b-pkg"
  assert_line "[a+b] stub clippy c -p a -p b-pkg"
  assert_output --partial "[a+b] stub fmt a"
  assert_output --partial "[a+b] stub fmt b"
  refute_output --partial -- "--all"
  assert_output --partial "ran test:a+b,clippy:a+b,fmt:a,fmt:b"
}

@test "a member with default features on gates in its own cargo run, and an empty default does not count" {
  members
  printf '[features]\ndefault = ["front"]\nfront = []\n' >>"$W/c/b/Cargo.toml"
  STUB_FAIL=none run gate
  assert_success
  assert_output --partial "ran test:a,clippy:a,fmt:a,test:b,clippy:b,fmt:b"
  sed -i 's/^default = .*/default = []/' "$W/c/b/Cargo.toml"
  STUB_FAIL=none run gate
  assert_output --partial "test:a+b,clippy:a+b"
}

# Every run but a pull request's sets it (ci_gate.bats), so a member that leans on another's feature never merges.
@test "CLIPPY_PER_CRATE=1 runs clippy per member and reds the gate when one member fails alone while others still lint" {
  members
  CLIPPY_PER_CRATE=1 STUB_FAIL_STEP="clippy a" STUB_FAIL=none run gate
  assert_failure 1
  assert_output --partial "cargo test: a+b PASSED"
  assert_output --partial "cargo clippy: a FAILED"
  assert_output --partial "cargo clippy: b clean"
  assert_output --partial "ran test:a+b,clippy:a,clippy:b,fmt:a,fmt:b"
}

# The mac-mini's checkout stayed put for 13 passes on a crate that compiled only on Linux (ar-13239).
@test "MAC_CHECK=1 type-checks the crates for macOS and reds the gate when that fails, and by default nothing does" {
  members
  STUB_FAIL=none MAC_CHECK=1 run gate
  assert_success
  assert_line "stub check c -p a -p b-pkg"
  assert_line "cargo check: a+b (aarch64-apple-darwin) clean"
  STUB_FAIL=none STUB_FAIL_STEP="check c" MAC_CHECK=1 run gate
  assert_failure 1
  assert_line "cargo check: a+b (aarch64-apple-darwin) FAILED"
  assert_output --partial "stub fmt b"
  STUB_FAIL=none run gate
  assert_success
  refute_output --partial "stub check"
}

@test "a grouped clippy failure reds the gate while fmt still runs" {
  members
  STUB_FAIL_STEP="clippy c" STUB_FAIL=none run gate
  assert_failure 1
  assert_output --partial "cargo test: a+b PASSED"
  assert_output --partial "cargo clippy: a+b FAILED"
  assert_output --partial "cargo fmt: a clean"
  assert_output --partial "cargo fmt: b clean"
}

@test "--packages names the packages of the run that tested a crate, and refuses a crate that was not picked" {
  members
  run bash -c 'cd "$1" && tests/rust.sh --packages c/b c/a c/b' _ "$W"
  assert_success
  assert_output "-p a -p b-pkg "
  run bash -c 'cd "$1" && tests/rust.sh --packages c/b c/a' _ "$W"
  assert_failure 1
  assert_output --partial "c/b is not among the picked crates"
}

@test "negative control: a crate that is no workspace member is its own root, and fmt takes --all" {
  STUB_FAIL=none run gate
  assert_success
  assert_output --partial "stub fmt a --all"
}
