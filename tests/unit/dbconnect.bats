#!/usr/bin/env bats
# dbconnect (.local/src/fzf/dbconnect.sh): finds DB urls in .env and compose files, offers them through
# fzf and hands the pick to rainfrog. fzf is a stub that picks the first row, rainfrog one that logs
# its argv, so the password never reaches a real client (ar-8996).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  DBC="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)/.local/src/fzf/dbconnect.sh"
  P="$BATS_TEST_TMPDIR/proj"
  BIN="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$P" "$BIN"
  printf '#!/bin/sh\nhead -1\n' >"$BIN/fzf"
  printf '#!/bin/sh\nprintf "%%s\\n" "$*" > "%s/rainfrog.args"\n' "$BATS_TEST_TMPDIR" >"$BIN/rainfrog"
  chmod +x "$BIN/fzf" "$BIN/rainfrog"
  export PATH="$BIN:$PATH"
}

@test "--preview breaks a url into its parts and leaves the password and query out" {
  run "$DBC" --preview 'postgres://app:s3cret@db.local:5433/shop?sslmode=require'
  assert_success
  assert_line '  Driver:   postgres'
  assert_line '  Host:     db.local'
  assert_line '  Port:     5433'
  assert_line '  Database: shop'
  assert_line '  User:     app'
  refute_output --partial s3cret
}

@test "--preview of something that is not a url echoes it" {
  run "$DBC" --preview 'not-a-url'
  assert_success
  assert_output '  URL: not-a-url'
}

@test "a directory with no connection strings exits 1 saying where it looked" {
  run "$DBC" "$P"
  assert_failure 1
  assert_output "No database connections found in: $P"
}

@test "a DATABASE_URL in .env is offered, connected with the real url and shown with the password masked" {
  printf 'DATABASE_URL=postgres://app:s3cret@db.local:5432/shop\n' >"$P/.env"
  run "$DBC" "$P"
  assert_success
  assert_output "Connecting to: postgres://app:****@db.local:5432/shop"
  run cat "$BATS_TEST_TMPDIR/rainfrog.args"
  assert_output '--url postgres://app:s3cret@db.local:5432/shop'
}

@test "DB_* parts build a postgres url, ${VAR:-default} resolves and a .env.example is skipped" {
  printf 'DB_HOST=${DB_HOST_X:-db.internal}\nDB_PORT=6543\nDB_NAME=shop\nDB_USER=app\nDB_PASSWORD=pw\n' >"$P/.env.local"
  printf 'DATABASE_URL=postgres://x:y@example.invalid:1/never\n' >"$P/.env.example"
  run "$DBC" "$P"
  assert_success
  assert_output 'Connecting to: postgres://app:****@db.internal:6543/shop'
}

@test "a docker-compose postgres service becomes a localhost url on its published port" {
  mkdir -p "$P/infra"
  cat >"$P/infra/docker-compose.yml" <<'YML'
services:
  db:
    image: postgres:16
    environment:
      POSTGRES_USER: dev
      POSTGRES_PASSWORD: devpw
      POSTGRES_DB: app
    ports:
      - "5433:5432"
YML
  run "$DBC" "$P"
  assert_success
  assert_output 'Connecting to: postgres://dev:****@localhost:5433/app'
}

@test "a single-quoted compose port mapping is read too" {
  printf "services:\n  db:\n    environment:\n      POSTGRES_USER: dev\n      POSTGRES_DB: app\n    ports:\n      - '5434:5432'\n" >"$P/compose.yaml"
  run "$DBC" "$P"
  assert_success
  assert_output 'Connecting to: postgres://dev:****@localhost:5434/app'
}

@test "node_modules and .git are not scanned" {
  mkdir -p "$P/node_modules/x" "$P/.git"
  printf 'DATABASE_URL=postgres://a:b@c:1/d\n' >"$P/node_modules/x/.env"
  printf 'DATABASE_URL=postgres://a:b@c:1/d\n' >"$P/.git/.env"
  run "$DBC" "$P"
  assert_failure 1
  assert_output --partial 'No database connections found'
}
