# shellcheck shell=bash
# What the fleet_dispatch tests that pass a refused item more than once share: the item parks behind its ask, so each later pass needs it answered.

# A refused item goes back behind one ask (refused_ask, ar-12201) and no pass judges it again until the ask is answered: this fails when none was filed, then answers it on proof (an approval ask is the human's to answer, so check with a command that passes) and delivers, so the next pass judges it again (the idiom of fleet_dispatch_reap_pr_part3.bats).
retry_open_asks() {
  local f id out
  compgen -G "$HOME/.agent/asks/*/*.md" >/dev/null || fail "no ask was filed for the refused item"
  for f in "$HOME"/.agent/asks/*/*.md; do
    id=$(basename "$f" .md)
    out=$( ( SETTINGS_OVERRIDES=/dev/null; agent-ask check "$id" true 2>&1 ) ) || fail "ask $id was not answered: $out"
  done
  out=$( ( SETTINGS_OVERRIDES=/dev/null; agent-ask deliver --all 2>&1 ) ) || fail "ask delivery failed: $out"
}
