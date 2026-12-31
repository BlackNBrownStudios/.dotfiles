# The sprint, patch-cut and plan-add helpers of agent_queue_story_row.bats's (urgent) phase cases, which
# run on real_notes_game's sandbox.

# locked_sprint [row]: a 24h sprint on the game board, its capacity from a row shipped this week; `row` is
# one more open row on the board when it locks.
locked_sprint() {
  local brief=(--detail "goal: the menu is tidy" --detail "check: the menu test passes")
  notes --profile personal ptask game --owner agent add "${brief[@]}" -- "chore(menu): shipped this week #size/m" >/dev/null
  notes --profile personal ptask game --owner agent done gm-1 --proof pr:6 >/dev/null
  notes --profile personal ptask game --owner agent add "${brief[@]}" -- "chore(menu): tidy #size/s #normal" >/dev/null
  [ -z "${1:-}" ] || notes --profile personal ptask game --owner agent add "${brief[@]}" -- "$1" >/dev/null
  run notes --profile personal projects --commit game --hours 24
  assert_success
}

# close_and_cut <id>: the fix row lands, and the real release-cut names it for a patch release.
close_and_cut() {
  run notes --profile personal ptask game --owner agent done "$1" --proof 'pr:7 commit:abc1234'
  assert_success
  git init -q "$SANDBOX/cut-repo"
  git -C "$SANDBOX/cut-repo" remote add origin git@github.com:acme/game.git
  mkdir -p "$SANDBOX/cut-repo/.github/actions/artifact"
  printf 'import sys\n' >"$SANDBOX/cut-repo/.github/actions/artifact/artifact.py"
  # The cut reads its own copy of the registry: game checked out at cut-repo, with its artifactStore.
  jq --arg r "$SANDBOX/cut-repo" '.paths[$r] = "game" | .trackers.game = ((.trackers.game // {}) + {repo: "game", artifactStore: ".github/actions/artifact/artifact.py"})' \
    "$AGENT_QUEUE_PROJECT_MAP" >"$SANDBOX/cut-map.json"
  echo '{"game": {"cut_workflow": "cut.yml", "cut_hour": "22:00", "tests": {"workflow": "test.yml", "title": "Tests (all)"}}}' >"$SANDBOX/cut.json"
  gh_script <<'GH'
q=.; a=("$@")
for i in "${!a[@]}"; do [ "${a[$i]}" = --jq ] && q="${a[$((i + 1))]}"; done
case "$*" in
  *matching-refs/tags/* | "run list"*cut.yml*) j='[]' ;;
  *compare/abc1234...*) j='{"status":"ahead"}' ;;
  "run list"*test.yml*) j='[{"databaseId":5,"displayTitle":"Tests (all)","headSha":"aaa"}]' ;;
  *) exit 1 ;;
esac
jq -r "$q" <<<"$j"
GH
  RELEASE_CUT_CONF="$SANDBOX/cut.json" AGENT_QUEUE_PROJECT_MAP="$SANDBOX/cut-map.json" AGENTCTL_INBOX="$SANDBOX/cut-state" \
    AGENT_PROOF_LIB=/nonexistent run "$REPO_ROOT/.local/bin/agentctl-release-cut" --dry-run game
  assert_success
  assert_output --partial "patch: #urgent fix(es) $1 on a green full run"
}

# plan_add <name>: $SANDBOX/<name>.md filed as agent-queue plan-approved files it, from inside the human's session.
# The caller is named: notes would else read it off the process tree, which holds a claude only on a
# machine an agent runs the suite on, and a locked sprint's guard lets a caller with no session through.
plan_add() {
  AGENT_CALLER_FAKE='{"kind":"human","claude":true,"session":"sid-a"}' CLAUDE_CODE_SESSION_ID=sid-a AGENT_QUEUE_START=0 \
    run "$AQ" add --plan "$SANDBOX/$1.md" --project game --from auto:plans
}
