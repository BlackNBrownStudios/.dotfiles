# shellcheck shell=bash
# lab_sheet <inbox lines> <task lines> [<agent rows>]: write scratch's sheet to $SHEET, the agent's rows after its tasks.
lab_sheet() {
  printf '# scratch\n\nVersion: v0.1.0\n\n## Inbox\n%b\n## Tasks\n%b\n' "$1" "$2" > "$SHEET"
  [ -z "${3:-}" ] || printf '%s\n' "$3" >> "$SHEET"
}
