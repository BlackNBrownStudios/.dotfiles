# The real-notes sandbox the end-to-end cases of agent_queue_story_row.bats and agent_queue_pull_after.bats run on.

# real_notes_game -- the real notes (NOTES_BIN, built by CI's notes-bin job for the notes bats job) on a sandbox vault with an empty
# game board (code gm, profile personal); skips when there is no built notes.
real_notes_game() {
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"; export AGENT_CALLER_FAKE='{"kind":"human","tool":"fleet-dispatch"}' # a hand start: dispatch's pull, and the person's own rows
  # fleet-dispatch reads gates through `agent-queue` (promote) and the stage holds through `agent-hold` (pull-after) on PATH; CI has no stowed copy.
  ln -sf "$AQ" "$SANDBOX/bin/agent-queue"; ln -sf "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"
  dir="$HOME/.notes/lab/projects/current/game"
  mkdir -p "$dir" "$HOME/.config/notes"
  : >"$dir/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' >"$dir/README.md"
  export PROJECT_MAP_FILE="$AGENT_QUEUE_PROJECT_MAP" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  jq -n --arg r "$REPO" '{paths: {($r): "game"}, trackers: {game: {code: "gm", lab: "personal"}}}' >"$AGENT_QUEUE_PROJECT_MAP"
}

# gm_row <words> -> the raw line of the one open row on the game board whose title holds <words>.
gm_row() { notes --profile personal ptask game --owner agent list | awk -F'\t' -v w="$1" 'index($4, w) { print $4 }'; }

# gm_add <title> -- an agent row with its brief, filed by the real notes (ids run gm-1, gm-2, ...).
gm_add() {
  notes --profile personal ptask game --owner agent add --detail "goal: $1 works" --detail 'check: its test passes' -- "$1 #size/s" >/dev/null
}

# gm_ids <section> -- the ids `notes board --json --waiting` lists in rows or waiting, one line.
gm_ids() { notes board --json --waiting | jq -r --arg s "$1" '[.[$s][]?.id] | join(" ")'; }
