#!/usr/bin/env bats
# agent-land runs each landing on its own project's factory definition (.local/src/docs/factory.md, "A project's own file").
# gh, git and notes are stubbed; the setup and fixtures are in common.bash beside it.

load 'common'

@test "validate: the same change waits on a review in one project and lands in another, by the sample in the first one's own file (ar-11662)" {
  printf 'The change.\n\nReview: /code-review high, 2 findings fixed\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  printf 'README.md\n' >"$NOTES_FIXTURE/files"
  factory_edit .
  mkdir "$AGENT_FACTORY_DIR/projects"
  # cksum("review:prune") % 10 == 8: not in the base's sample of 10, in this file's of 2
  jq '{stages: {land: {to: [.stages.land.to[] | if .when.sample then .when = {sample: 2} else . end]}}}' \
    "$AGENT_FACTORY_DIR/factory.json" >"$AGENT_FACTORY_DIR/projects/unity-core-playground.json"
  ITEM_PROJECT=unity-core-playground item prune 'human'
  run "$LAND" 42 --item prune
  assert_failure 5
  assert_output --partial "needs a second agent's review (a tier-3 item sampled for a fresh review, one in 2)"
  assert_equal "$(merges)" 0
  # The first run parked the item in review/ and queued its review: a second prune beside it is no one item.
  rm -r "${AGENT_QUEUE_DIR:?}"
  ITEM_PROJECT=agent-runtime item prune 'human'
  run "$LAND" 42 --item prune
  assert_success
  assert_line 'validate: repo work, no second agent needed'
  assert_equal "$(merges)" 1
}
