#!/usr/bin/env bats
# termux-fleet-onboard: the fleet lease step (ar-9935). The lease shortcuts were merged and never
# reached the phone, because installing them was a command of its own.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  STUB="$BATS_TEST_TMPDIR/bin"
  export HOME="$BATS_TEST_TMPDIR/home" CALLS="$BATS_TEST_TMPDIR/calls"
  mkdir -p "$STUB" "$HOME/.dotfiles/.local/bin"
  printf '#!/bin/sh\nexit 0\n' > "$STUB/pkg"
  # curl -o <file>: every fetched script is one that does nothing.
  cat > "$STUB/curl" <<'SH'
#!/bin/sh
while [ $# -gt 0 ]; do [ "$1" != -o ] || { printf '#!/bin/sh\nexit 0\n' > "$2"; }; shift; done
SH
  printf '#!/bin/sh\necho "termux-lease $*" >> "$CALLS"\n' > "$HOME/.dotfiles/.local/bin/termux-lease"
  chmod +x "$STUB/pkg" "$STUB/curl" "$HOME/.dotfiles/.local/bin/termux-lease"
  export PATH="$STUB:$PATH" FLEET_GATUS=https://fleet.example.lan TMPDIR="$BATS_TEST_TMPDIR"
}

# onboard <lease answer>: setsid drops the terminal, so the prompts read these lines from stdin
# (name, token, then no to sshd, notes and the profile).
onboard() {
  printf 'ken-phone\ntok\nn\nn\nn\n%s\n' "$1" > "$BATS_TEST_TMPDIR/answers"
  run setsid -w bash "$ROOT/.local/bin/termux-fleet-onboard" < "$BATS_TEST_TMPDIR/answers"
}

@test "onboarding installs the lease shortcuts on a yes" {
  onboard y
  assert_success
  run cat "$CALLS"
  assert_output "termux-lease install"
}

@test "onboarding leaves the lease shortcuts alone by default" {
  onboard ""
  assert_success
  assert_output --partial "skipping lease shortcuts"
  [ ! -e "$CALLS" ]
}
