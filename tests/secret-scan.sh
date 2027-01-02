#!/usr/bin/env bash
# secret-scan.sh [--staged] - gitleaks over the lines a change adds. With no flag, a pull request's: the
# lint job's secret scan. With --staged, the index's: .githooks/pre-commit runs it, so a secret stops
# before the commit, and the two scans share one rule set.
#
# Without it, HEAD is the merge commit actions/checkout makes, so its diff against the first parent (the
# base tip) is what the PR adds; a secret already on the base, or one the PR removes, is not flagged again.
# --first-parent keeps git log off the PR head: a depth-2 checkout has it without its parent, and git
# prints such a shallow commit as the whole tree added. The net diff misses a secret one PR commit adds
# and a later one removes; it is public on the branch already, and rotating it is the fix.
# A known fake in a test fixture takes a trailing `gitleaks:allow` comment on its line, where the diff
# shows it. gitleaks reads a .gitleaks.toml or .gitleaksignore from the scanned tree, which is the PR's
# own, so a PR could allowlist its token there: the scan refuses a tree with either file.
# Findings print redacted: this repo's CI logs are public. Exit 0 with none, 1 on a finding or error.
for f in .gitleaks.toml .gitleaksignore; do
  [ ! -e "$f" ] || { echo "secret-scan: $f would set the scan's rules from the PR; use gitleaks:allow on the line" >&2; exit 1; }
done
if [ "${1:-}" = --staged ]; then
  command -v gitleaks >/dev/null || { echo "secret-scan: gitleaks is not on PATH, so the staged lines cannot be scanned; install it (Brewfile, packages.conf)" >&2; exit 1; }
  # gitleaks reads `git diff --staged` itself: it finds nothing in a colored diff, and reports no leaks
  # when git fails or prints an unknown warning. So color is off, renames have no limit to warn about,
  # and the same diff must first run clean.
  export GIT_CONFIG_COUNT=2 GIT_CONFIG_KEY_0=color.diff GIT_CONFIG_VALUE_0=never
  export GIT_CONFIG_KEY_1=diff.renameLimit GIT_CONFIG_VALUE_1=0
  err="$(git diff -U0 --no-ext-diff --staged . 2>&1 >/dev/null)" && [ -z "$err" ] ||
    { echo "secret-scan: git cannot read the staged diff cleanly: $err" >&2; exit 1; }
  exec gitleaks git --no-banner --redact --verbose --log-level warn --staged .
fi
exec gitleaks git --no-banner --redact --verbose \
  --log-opts="--first-parent --diff-merges=first-parent -1 HEAD" .
