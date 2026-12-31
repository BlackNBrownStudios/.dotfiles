# shellcheck shell=bash
# What the fleet_dispatch tests that pass a refused item more than once share: the item parks behind its ask, so each later pass needs it answered.

# A refused item goes back behind one ask (refused_ask, ar-12201) and no pass judges it again while the ask is pending: this fails when none was filed, then drops the pending asks (an approval is the human's to answer, so the test withdraws it), and the next pass judges the item again.
retry_open_asks() {
  local f id out
  compgen -G "$HOME/.agent/asks/*/*.md" >/dev/null || fail "no ask was filed for the refused item"
  for f in "$HOME"/.agent/asks/*/*.md; do
    id=$(basename "$f" .md)
    out=$( ( SETTINGS_OVERRIDES=/dev/null; agent-ask drop "$id" "the test judges the item again" 2>&1 ) ) || fail "ask $id was not dropped: $out"
  done
  agent-queue settle-after --all >/dev/null 2>&1 || true
  # A dead ask never releases its item, so take its #ask tag off the queued items it still holds.
  local slug tags
  while IFS=$'\t' read -r slug tags; do
    agent-queue set "$slug" tags="$(sed -E 's/(^| )#?ask\/[^ ]*//g; s/^ +//' <<<"$tags")" >/dev/null
  done < <(agent-queue list --json --state queued,held | jq -r 'select((.tags // "") | test("(^| )#?ask/")) | [.slug, .tags] | @tsv')
}
