#!/usr/bin/env bats
# store-sync and the settings overrides (settings-page P4, ar-6945): a runner switched by an override on
# another machine gets its timer armed or removed by this machine's pull, so the sync that brings
# settings/overrides in runs `agentctl reload --if-stale`. Each "machine" is a clone of a local bare
# origin, synced in the foreground.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  BIN="$REPO_ROOT/.local/bin/store-sync"
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
  export STORE_SYNC_SSH_KEY=/nonexistent
  ORIGIN="$SANDBOX/remotes/origin.git" BACKUP="$SANDBOX/remotes/backup.git"
  mkdir -p "$SANDBOX/remotes"
  git init -q --bare -b master "$ORIGIN"
  git init -q --bare -b master "$BACKUP"
  local seed="$SANDBOX/seed"
  git init -q -b master "$seed"
  printf 'state: open\n' > "$seed/item.md"
  printf '.sync/\n' > "$seed/.gitignore"
  git -C "$seed" add -A && git -C "$seed" commit -q -m seed
  git -C "$seed" push -q "$ORIGIN" master
  git -C "$seed" push -q "$BACKUP" master
  export STORE_SYNC_CONF="$SANDBOX/store.env"
  printf 'STORE_PRIMARY_URL="%s"\nSTORE_BACKUP_URL="%s"\n' "$ORIGIN" "$BACKUP" > "$STORE_SYNC_CONF"
  printf '#!/bin/sh\necho "$*" >> "%s/reload.log"\n' "$SANDBOX" > "$SANDBOX/bin/agentctl"
  chmod +x "$SANDBOX/bin/agentctl"
}

peer() {
  git clone -q "$ORIGIN" "$SANDBOX/$1"
  AGENT_STORE_DIR="$SANDBOX/$1" "$BIN" join >/dev/null
}

# on <name> <args...>: run store-sync as that machine.
on() { local m="$1"; shift; AGENT_STORE_DIR="$SANDBOX/$m" "$BIN" "$@"; }

@test "a pull that changes settings/overrides runs agentctl reload --if-stale; our own write and a pull of another path run none" {
  peer a; peer b
  mkdir -p "$SANDBOX/b/settings"
  echo 'runner.dream.ENABLED|no|1800000000||hand' > "$SANDBOX/b/settings/overrides"
  run on b
  assert_success
  [ ! -e "$SANDBOX/reload.log" ] || fail "the clone that wrote the override reloaded for its own write"
  run on a
  assert_success
  grep -qx 'reload --if-stale' "$SANDBOX/reload.log" || fail "a pull of an override did not reload: $(cat "$SANDBOX/reload.log" 2>/dev/null)"
  # Negative control: a pull that changed nothing under settings/ reloads nothing.
  : > "$SANDBOX/reload.log"
  echo 'state: other' > "$SANDBOX/b/other.md"
  run on b
  run on a
  [ ! -s "$SANDBOX/reload.log" ] || fail "a pull of another path reloaded: $(cat "$SANDBOX/reload.log")"
}

@test "a failed reload is said and does not fail the sync" {
  printf '#!/bin/sh\nexit 1\n' > "$SANDBOX/bin/agentctl"
  peer a; peer b
  mkdir -p "$SANDBOX/b/settings"
  echo 'runner.dream.ENABLED|no|1800000000||hand' > "$SANDBOX/b/settings/overrides"
  run on b
  run on a
  assert_success
  assert_output --partial 'agentctl reload --if-stale failed'
}
