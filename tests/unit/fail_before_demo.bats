#!/usr/bin/env bats
# Throwaway for #3999: a test that already passes on its base, so fail-before must go red. Never merged.

@test "demo: a test that passes before the fix" {
  run true
  [ "$status" -eq 0 ]
}
