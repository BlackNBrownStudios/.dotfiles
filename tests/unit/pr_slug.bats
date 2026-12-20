#!/usr/bin/env bats
# pr-slug.sh: the queue slugs built from a longer name stay inside agent-queue's 40-character cut,
# so the name a filer records is the item agent-queue files (ar-6952).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  # shellcheck source=../../.local/lib/pr-slug.sh
  . "$BATS_TEST_DIRNAME/../../.local/lib/pr-slug.sh"
}

head=0123456789abcdef

@test "validate_item_slug: an item of 22 characters fills 40 whole; one of 23 is cut, hashed and still 40" {
  run validate_item_slug abcdefghijklmnopqrstuv "$head"
  assert_output validate-abcdefghijklmnopqrstuv-01234567
  assert_equal "${#output}" 40
  run validate_item_slug abcdefghijklmnopqrstuvw "$head"
  assert_equal "${#output}" 40
  # The exact name, which fleet src/dispatch/validate.rs's tests pin too: the native verb's port cannot drift from this.
  assert_output validate-abcdefghijklmno-630e3a-01234567
}

@test "validate_item_slug: two long items sharing their first 15 characters get different names" {
  a=$(validate_item_slug abcdefghijklmno-one-long-item "$head")
  b=$(validate_item_slug abcdefghijklmno-two-long-item "$head")
  [ "$a" != "$b" ]
}

@test "validate_item_slug: given no head, it prints the prefix every head's name starts with" {
  for item in crit red-arc-org-light-no-data-the-home-healt; do
    pre=$(validate_item_slug "$item")
    full=$(validate_item_slug "$item" "$head")
    assert_equal "$full" "${pre}01234567"
  done
}

@test "validate_item_slug: a cut that ends on a dash leaves no double dash" {
  run validate_item_slug abcdefghijklmn-pqrstuvwxyz "$head"
  refute_output --partial -- --
  assert_equal "${#output}" 39
  assert_output validate-abcdefghijklmn-14ca22-01234567
}
