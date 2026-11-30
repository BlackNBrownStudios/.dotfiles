# A tool split into a folder (.local/src/<tool>/<tool> plus lib/*.sh, by fleet-split) keeps its text in
# several files. A test that reads the tool's source, to grep it or to edit a copy of it, reads it whole:
#   tool_file <tool>   writes the entry and then each lib to $BATS_TEST_TMPDIR/<tool>.all and prints that path
tool_file() {
  local d out="${BATS_TEST_TMPDIR:?}/$1.all"
  d="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)/.local/src/$1"
  cat "$d/$1" "$d"/lib/*.sh > "$out"
  printf '%s\n' "$out"
}
