# shellcheck shell=bash
# The setup and helpers fleet_dispatch_reap.bats and its parts share, so CI shards can spread the parts (ar-9351).

# plan_reconcile_fixture [rows json] -> an orphaned plan (phase 1 done, 2 and 3 open), a board feed of those rows,
# and an agent-queue whose add records its call and exits 5 with a held line, as a filed plan does.
plan_reconcile_fixture() {
  unset AGENT_CALLER_FAKE
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session
  jq -c '.[]' <<<"${1:-[]}" > "$NOTES_FIXTURE/board.rows"
  stub agent-queue 'case "$1" in add) echo "add $*" >> "$NOTES_FIXTURE/aq-adds"; echo "held orphan-p2 -> game:gm-1"; exit 5 ;; esac; exit 0'
}

adds() { [ -e "$NOTES_FIXTURE/aq-adds" ] && wc -l < "$NOTES_FIXTURE/aq-adds" || echo 0; }

# loose_plan [phases] [epic line] -- the fixture plan, every phase ticked (or the given checklist), with an `epic:` line;
# loose_row <id> <parent> <text> [state] [details json] -- an agent-lane board row, as `notes board --json` gives it
# (a readable, empty chain event log comes with the first row)
loose_plan() {
  plan_reconcile_fixture
  printf '# Plan\n\nepic: %s\n\n## Phases\n\n%b\n' "${2:-ar-9}" "${1:-- [x] P1 one\n- [x] P2 two}" > "$SANDBOX/orphan.md"
  : > "$NOTES_FIXTURE/log.jsonl"
}

loose_row() {
  # bounded: a test fixture value
  jq -cn --arg i "$1" --arg p "$2" --arg t "$3" --arg s "${4:-open}" --argjson d "${5:-[]}" \
    '{project: "game", lane: "agent", id: $i, state: $s, type: "fix", parent: $p, text: $t, tags: [], details: $d}' >> "$NOTES_FIXTURE/board.rows"
}

# epics_fixture <json> -- what `notes projects --stats --json` prints (the notes stub reads it).
epics_fixture() { printf '%s\n' "$1" > "$NOTES_FIXTURE/stats.json"; }

# real_epic_board -- the built notes, and a game project whose epic gm-1 has one landed leaf (gm-2):
# sets $board. Skips with no NOTES_BIN, as agent_land_plan_rows.bats's end-to-end cases do.
real_epic_board() {
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  # A hand start: dispatch's pull is admitted, and the real notes files the rows as the person's (a runner's go to the outbox).
  export AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch"}'
  local dir="$HOME/.notes/lab/projects/current/game"
  board="$dir/agent/README.md"
  mkdir -p "$dir/agent" "$HOME/.config/notes"
  : >"$dir/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' '- [ ] epic(menu): live menus #size/xl <!-- id:gm-1 -->' >"$dir/README.md"
  printf '%s\n' '# game' '' '## Tasks' '' '- [x] feat(menu): the title screen #size/s #of/gm-1 <!-- id:gm-2 done:2026-11-12 pr:7 -->' >"$board"
  export PROJECT_MAP_FILE="$DISPATCH_PROJECT_MAP" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  project game beta "$SANDBOX/repos/game"
  jq '.trackers.game += {code: "gm", lab: "personal"}' "$DISPATCH_PROJECT_MAP" >"$SANDBOX/map.new" && mv "$SANDBOX/map.new" "$DISPATCH_PROJECT_MAP"
}

# died <slug> [<note>]: the item closed failed with settle_item's died note (or <note>).
died() {
  agent-queue move "$1" done --status failed >/dev/null
  agent-queue set "$1" "note=${2:-session game-agent-3 ended before it closed the item}" >/dev/null
}
