#!/usr/bin/env bats
# An ask's lifecycle has one home, the `- Lifecycle:` line of agent-ask's README; ARCHITECTURE.md's
# Asks section (private overlay) points at it. This checks that the line names exactly the
# statuses agent-ask writes (the Rust ops in fleet src/ask, test modules cut off), and that the
# section's lifecycle sentence names each of them, from the files as text.
# The section check skips where the private overlay is absent (public CI).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  PUB="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  PRIV="${ASKS_DOC_PRIVATE_REPO:-${ACCOUNT_HOME:-/nonexistent}/.dotfiles-private}"
  README="$PUB/.config/agent-ask/README.md"
}

# The statuses on the README's `- Lifecycle: a -> b | c.` line.
lifecycle_states() {
  sed -nE 's/^- Lifecycle: ([a-z |>-]+)\..*/\1/p' "$README" | tr -s ' |>-' '\n' | grep -v '^$' | sort -u
}

@test "the LIFECYCLE line names exactly the statuses agent-ask writes" {
  local written
  written=$(for rs in "$PUB"/.local/src/fleet/src/ask/*.rs; do sed '/#\[cfg(test)\]/q' "$rs"; done |
    grep -oE 'pair\("status", "[a-z]+"\)|closed\("[a-z]+"|close\(env, "[a-z]+"' | sed -E 's/.*"([a-z]+)"\)?$/\1/' | sort -u)
  [ -n "$written" ]
  run diff <(lifecycle_states) <(echo "$written")
  assert_success
}

@test "ARCHITECTURE.md's Asks lifecycle sentence names every lifecycle status and points at the README" {
  local doc="$PRIV/.config/agentctl/ARCHITECTURE.md" body line s
  [ -f "$doc" ] || skip "no private overlay at $PRIV"
  body=$(awk '$0 == "## Asks" {f=1; next} f && /^## / {exit} f' "$doc")
  # The section's lifecycle sentence, `An ask is pending until ...`, up to its full stop.
  line=$(grep -oE 'An ask is pending until [^.]*\.' <<<"$body")
  [ -n "$line" ] || { echo "Asks section lost its 'An ask is pending until ...' sentence"; return 1; }
  for s in $(lifecycle_states); do
    grep -qw "$s" <<<"$line" || { echo "Asks lifecycle sentence does not name: $s"; return 1; }
  done
  grep -qF 'Lifecycle: the `- Lifecycle:` line of `~/.config/agent-ask/README.md`' <<<"$body"
}
