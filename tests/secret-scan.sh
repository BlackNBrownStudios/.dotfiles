#!/usr/bin/env bash
# secret-scan.sh - gitleaks over the lines a pull request adds: the lint job's secret scan.
#
# HEAD is the merge commit actions/checkout makes, so its diff against the first parent (the base tip)
# is what the PR adds; a secret already on the base, or one the PR removes, is not flagged again.
# --first-parent keeps git log off the PR head: a depth-2 checkout has it without its parent, and git
# prints such a shallow commit as the whole tree added. The net diff misses a secret one PR commit adds
# and a later one removes; it is public on the branch already, and rotating it is the fix.
# A known fake in a test fixture takes a trailing `gitleaks:allow` comment on its line.
# Findings print redacted: this repo's CI logs are public. Exit 0 with none, 1 on a finding or error.
exec gitleaks git --no-banner --redact --verbose \
  --log-opts="--first-parent --diff-merges=first-parent -1 HEAD" .
