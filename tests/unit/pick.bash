# shellcheck shell=bash
# The setup and helpers pick.bats and its parts share, so CI shards can spread the parts (ar-8486).


setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../pick.sh"
  ALL_UNIT=$(cd "$BATS_TEST_DIRNAME/.." && shopt -s nullglob && printf '%s\n' unit/*.bats unit/*/*.bats)
}

# picker_libs <fixture root> [<lib>...]: the picker's libs (test-pick.sh, uncomment.sh and each named
# one) copied into a fixture repo's .local/lib, with the agent-core they run linked at its .local/bin:
# uncomment.sh runs the agent-core beside it, and pick.sh runs the whole tier without one (P199).
picker_libs() {
  local root=$1 src="$BATS_TEST_DIRNAME/../../.local" l
  shift
  mkdir -p "$root/.local/lib" "$root/.local/bin"
  for l in test-pick uncomment "$@"; do cp "$src/lib/$l.sh" "$root/.local/lib/"; done
  ln -s "$(readlink -f "$src/bin/agent-core")" "$root/.local/bin/agent-core"
}

# The line of a tests.yml job's key at HEAD, for a hunk that sits in that job.
workflow_line() { git -C "$BATS_TEST_DIRNAME" show HEAD:.github/workflows/tests.yml | grep -n "^  $1:\$" | cut -d: -f1; }

workflow_hunk() { printf '@@ -%s,1 +%s,1 @@\n-old\n+new\n' "$1" "$1"; }

# Each stdin line is `<changed paths, space-separated>|<the fronts it rebuilds>`: a crate module ->
# the fronts that name it, directly or through another module (the shepherd reads a session
# transcript through ask::session, ar-10306; agent-land searches open PRs through forge::client_for in land::open_prs, ar-10605, and fleet-dispatch reaches it by landing through land::landing);
# front.rs, build.rs and a dependency rebuild every front, and so does a crate-only change mixed with a dependency's. One
# pick is about 19 s on a pool shard (main run 50370465881), so pick_part7.bats and pick_part8.bats
# each take half the table.
assert_fleet_fronts() {
  local c want
  while IFS='|' read -r c want; do
    PICK_CHANGED=$(tr ' ' '\n' <<<"$c") run --separate-stderr "$SUBJECT" integ HEAD
    assert_success
    [[ "$stderr" == *"rebuilds $want,"* ]] || fail "$c: stderr: $stderr"
  done
}
