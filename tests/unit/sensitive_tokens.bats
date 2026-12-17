#!/usr/bin/env bats
# .githooks/sensitive-tokens.txt, joined and matched as .githooks/pre-commit does (paste -sd'|', grep -Ei):
# the org name is refused except as the slug of this public repo, and nothing named after that slug passes.

bats_require_minimum_version 1.5.0

setup() {
  # the org name is built in two halves so this file does not trip the scan it tests
  ORG="BlackNBrown""Studios"
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  TOKENS="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)/.githooks/sensitive-tokens.txt"
  PATTERN="$(grep -vE '^\s*(#|$)' "$TOKENS" | paste -sd'|' -)"
}

# flagged <text>: the scan finds a token in the line.
flagged() { grep -Eiq "$PATTERN" <<<"$1"; }

@test "this repo's own slug passes in a clone URL, a raw URL, a gh path and any case" {
  run -1 grep -Eiq "$PATTERN" <<<"git clone https://github.com/$ORG/.dotfiles.git ~/.dotfiles"
  run -1 grep -Eiq "$PATTERN" <<<"https://raw.githubusercontent.com/${ORG,,}/.DOTFILES/main/x"
  run -1 grep -Eiq "$PATTERN" <<<"gh api repos/$ORG/.dotfiles/contents/x"
  run -1 grep -Eiq "$PATTERN" <<<"slug $ORG/.dotfiles"
}

@test "the org name anywhere else, and any name after this repo's slug, is refused" {
  flagged "$ORG"
  flagged "$ORG/platform"
  flagged "$ORG/.dot"
  flagged "$ORG/.dotfile"
  flagged "$ORG/.dotfiles-private"
  flagged "$ORG/.dotfilesX"
  flagged "${ORG,,}.com"
}

@test "a line naming the slug and the org name elsewhere is refused" {
  flagged "$ORG/.dotfiles and $ORG/platform"
}
