#!/usr/bin/env bats
# row-tags.sh, the shell reader of a board row's tags (fleet-states.md Owners, `row-owner`): row_owner_set reads
# the row's owner as notes-cli does, its `#owner/` tag, else the sheet's lane.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO_ROOT="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  # shellcheck source=../../.local/lib/row-tags.sh
  . "$REPO_ROOT/.local/lib/row-tags.sh"
}

@test "owner: a row's #owner/ tag is its owner, else the lane of its sheet" {
  row_owner_set '- [ ] fix(a): b #owner/Agent #high <!-- id:ar-1 -->' human
  assert_equal "$OWNER" agent
  row_owner_set '- [ ] fix(a): b #owner/human #owner/agent' agent
  assert_equal "$OWNER" human
  row_owner_set '- [ ] fix(a): b #Owner/HUMAN' agent
  assert_equal "$OWNER" human
  row_owner_set '- [ ] fix(a): b #high' agent
  assert_equal "$OWNER" agent
  # NEGATIVE CONTROLS: a word that is no owner, a tag inside the proof stamp, and a glued word are no tag.
  row_owner_set '- [ ] fix(a): b #owner/bob' human
  assert_equal "$OWNER" human
  row_owner_set '- [x] fix(a): b <!-- pr:1 #owner/agent -->' human
  assert_equal "$OWNER" human
  row_owner_set '- [ ] fix(a): b x#owner/agent'
  assert_equal "$OWNER" ''
}
