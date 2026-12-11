#!/usr/bin/env bats
# Negative control for the merge queue (plan toasty-spindle P4, after-deploy-5195-629e500-dotfiles):
# green on its pull request run, red on its merge_group run, so the queue must remove it and
# agent-land must report the removal. Never merged; the PR is closed after the proof.

@test "merge queue negative control: red only on a merge_group run" {
  case "${GITHUB_EVENT_NAME:-}:${GITHUB_REF:-}" in
    merge_group:* | *:refs/heads/gh-readonly-queue/*) false ;;
    *) true ;;
  esac
}
