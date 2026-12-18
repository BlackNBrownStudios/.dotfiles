# A tool split into a folder (.local/src/<tool>/<tool> plus lib/*.sh) keeps its text in
# several files. A test that reads the tool's source, to grep it or to edit a copy of it, reads it whole:
#   tool_file <tool>   writes the entry and then each lib to $BATS_TEST_TMPDIR/<tool>.all and prints that path
tool_file() {
  local d out="${BATS_TEST_TMPDIR:?}/$1.all"
  d="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/.local/src/$1"
  cat "$d/$1" "$d"/lib/*.sh > "$out"
  printf '%s\n' "$out"
}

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
