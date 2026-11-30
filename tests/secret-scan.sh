#!/usr/bin/env bash
# secret-scan.sh - gitleaks over the lines a pull request adds: the lint job's secret scan.
#
#   secret-scan.sh [<rev>]   scan <rev>'s diff against its first parent (default HEAD)
#
# On a pull request HEAD is the merge commit actions/checkout makes, so its diff against the first
# parent (the base tip) is what the PR adds. Only added lines are read: a secret already on the base,
# or one a PR removes, is not flagged again. --first-parent keeps git log off the PR head: a depth-2
# checkout has that commit without its parent, and git prints such a shallow commit as the whole tree
# added. The scan reads the net diff, so a secret pushed in one PR commit and removed in a later one is
# not caught; it is public on the branch already, and rotating it is the fix.
# A known fake in a test fixture takes a trailing `gitleaks:allow` comment on its line.
# gitleaks is the test image's pinned copy (tests/Dockerfile). Findings print redacted, since this
# repo's CI logs are public. Exit 0 with no finding, 1 on a finding or a git error.
# tests.yml's lint job runs it on a pull request; tests/unit/secret_scan.bats holds the cases.
# Why: people do not spot a token in a diff reliably (~/.local/src/docs/systems.md, security; ar-6879).
set -euo pipefail

[ $# -le 1 ] || { echo "usage: secret-scan.sh [<rev>]" >&2; exit 2; }
rev=${1:-HEAD}
exec gitleaks git --no-banner --redact --verbose \
  --log-opts="--first-parent --diff-merges=first-parent -1 $rev" .
