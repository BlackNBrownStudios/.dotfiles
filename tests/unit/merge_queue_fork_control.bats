#!/usr/bin/env bats
# Negative control for the merge queue (plan toasty-spindle P4, after-deploy-5195-629e500-dotfiles):
# a PR from a fork, which agent-land must never enqueue. Never merged; closed after the proof.

@test "merge queue fork control: passes" {
  true
}
