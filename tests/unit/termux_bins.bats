#!/usr/bin/env bats
# termux-bins: the phone gets the Rust binaries a fleet machine builds for it, over ssh on the tailnet, and installs
# one only after it ran (plan leet-tools P2, ar-11686).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  STUB="$BATS_TEST_TMPDIR/stub"
  mkdir -p "$STUB"
  # ssh <opts...> <host> <command>: a host in UNREACHABLE exits 255 as ssh does; any other logs "host|command" and
  # streams back a "binary" that prints VERSION_OUT for --version and exits VERSION_RC, or exits BUILD_RC.
  cat > "$STUB/ssh" <<'SH'
#!/usr/bin/env bash
while [ "$1" = -o ]; do shift 2; done
host=$1 cmd=$2
for u in $UNREACHABLE; do [ "$u" != "$host" ] || { echo "ssh: connect to host $host: timed out" >&2; exit 255; }; done
printf '%s|%s\n' "$host" "$cmd" >> "$SSH_LOG"
[ "${BUILD_RC:-0}" = 0 ] || { echo "error: could not compile" >&2; exit "$BUILD_RC"; }
printf '#!/usr/bin/env bash\necho "%s"\nexit %s\n' "${VERSION_OUT:-notes 0.1.0}" "${VERSION_RC:-0}"
SH
  chmod +x "$STUB/ssh"
  export PATH="$STUB:$PATH" SSH_LOG="$BATS_TEST_TMPDIR/ssh.log" UNREACHABLE="" \
    TERMUX_LEASE_HOSTS_FILE="$BATS_TEST_TMPDIR/hosts" TERMUX_BINS_DIR="$BATS_TEST_TMPDIR/bin"
  printf '# first that answers\nworkstation\nrazer\n' > "$TERMUX_LEASE_HOSTS_FILE"
}

bins() { run bash "$ROOT/.local/bin/termux-bins" "$@"; }

@test "the repo's list puts the notes CLI on the phone, built on the first host that answers, after it ran" {
  UNREACHABLE=workstation bins
  assert_success
  assert_output --partial "installed $TERMUX_BINS_DIR/notes from razer: notes 0.1.0"
  run "$TERMUX_BINS_DIR/notes" --version
  assert_output "notes 0.1.0"
  run head -n1 "$SSH_LOG"
  assert_output 'razer|cd "$HOME/.dotfiles/.local/src/notes-cli" && export PATH="$HOME/.cargo/bin:$PATH" && rustup target add aarch64-unknown-linux-musl >&2 && CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld cargo build --release --locked --target aarch64-unknown-linux-musl --bin notes >&2 && cat ../target/aarch64-unknown-linux-musl/release/notes'
}

@test "a binary that does not run here is not installed and the old one stays" {
  mkdir -p "$TERMUX_BINS_DIR"
  printf 'old\n' > "$TERMUX_BINS_DIR/notes"
  VERSION_RC=1 bins notes
  assert_failure
  assert_output --partial "did not run here; the old one stays"
  run cat "$TERMUX_BINS_DIR/notes"
  assert_output old
  run ls -A "$TERMUX_BINS_DIR"
  assert_output notes
}

@test "a host that answers with a failed build is reported, not skipped" {
  BUILD_RC=101 bins notes
  assert_failure
  assert_output --partial "building notes on workstation exited 101"
  run grep -c '^razer|' "$SSH_LOG"
  assert_output 0
}

@test "no host answering fails and names each" {
  UNREACHABLE="workstation razer" bins
  assert_failure
  assert_output --partial "no host answered (workstation razer)"
}

@test "a bin not in the list is refused before any ssh" {
  bins notes 'x;rm'
  assert_failure
  assert_output --partial "not in "
  [ ! -e "$SSH_LOG" ]
}

@test "with no host list and no terminal it says how to name the hosts" {
  rm "$TERMUX_LEASE_HOSTS_FILE"
  bins </dev/null
  assert_failure
  assert_output --partial "re-run termux-bins --hosts"
  [ ! -e "$SSH_LOG" ]
}

@test "with no host list it writes the one given, then builds on it" {
  rm "$TERMUX_LEASE_HOSTS_FILE"
  TERMUX_LEASE_HOSTS="ws  razer" bins notes
  assert_success
  assert_output --partial "wrote $TERMUX_LEASE_HOSTS_FILE: ws razer"
  run cat "$TERMUX_LEASE_HOSTS_FILE"
  assert_output $'ws\nrazer'
  run grep -c '^ws|' "$SSH_LOG"
  assert_output 1
}

@test "--hosts rewrites the list, and keeps the saved one when given none" {
  TERMUX_LEASE_HOSTS="laptop" bins --hosts notes
  assert_success
  run cat "$TERMUX_LEASE_HOSTS_FILE"
  assert_output laptop
  bins --hosts notes </dev/null
  assert_success
  run cat "$TERMUX_LEASE_HOSTS_FILE"
  assert_output laptop
}

@test "every ssh drops a dead connection" {
  run grep -c 'ServerAliveInterval=6 -o ServerAliveCountMax=2' "$ROOT/.local/bin/termux-bins"
  assert_output 1
}

@test "the list puts termux-lease on the phone from the fleet crate" {
  bins termux-lease
  assert_success
  run grep -c '^workstation|cd "$HOME/.dotfiles/.local/src/fleet" .* --bin termux-lease ' "$SSH_LOG"
  assert_output 1
}
