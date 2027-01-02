# A tool whose logic moved into the fleet crate keeps the text it prints there. A test that greps what
# the tool emits reads that Rust too, without its #[cfg(test)] module (expected strings are not output):
#   rust_text <file under .local/src/fleet/src>...   writes them to $BATS_TEST_TMPDIR/rust.txt and prints that path
rust_text() {
  local f src out="${BATS_TEST_TMPDIR:?}/rust.txt"
  src="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/.local/src/fleet/src"
  : > "$out"
  for f in "$@"; do awk '/^#\[cfg\(test\)\]/ {exit} 1' "$src/$f" >> "$out"; done
  printf '%s\n' "$out"
}
