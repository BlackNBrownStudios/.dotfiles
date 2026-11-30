#!/usr/bin/env bats
# token-expiry: the one reader of `expires:` notes in rbw. A stubbed rbw holds a vault of entries
# (id = name) so the walk, the warn window, `expires: never`, --require and a locked vault each
# have a case. No network, no real vault.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  TE="$REPO_ROOT/.local/bin/token-expiry"
  export SANDBOX VAULT="$SANDBOX/vault"
  mkdir -p "$VAULT"
  cat > "$SANDBOX/bin/rbw" <<'STUB'
#!/usr/bin/env bash
V="$SANDBOX/vault"
case "$1" in
  unlocked) [[ ! -e "$V/locked" ]] ;;
  list) [[ -e "$V/listfail" ]] && { echo 'agent timed out' >&2; exit 1; }
        [[ ! -e "$V/locked" ]] && for f in "$V"/*; do [[ "${f##*/}" == @(locked|listfail|getfail) ]] || printf '%s\t%s\n' "${f##*/}" "${f##*/}"; done ;;
  get) [[ -e "$V/getfail" && "$3" == "$(cat "$V/getfail")" ]] && exit 1
       [[ "$2" == --raw && -f "$V/$3" && ! -e "$V/locked" ]] || exit 1; jq -n --rawfile n "$V/$3" '{notes: $n}' ;;
  *) exit 1 ;;
esac
STUB
  chmod +x "$SANDBOX/bin/rbw"
  printf 'TOKEN_WARN_DAYS=30\n' > "$SANDBOX/pace.conf"
  export CLAUDE_ACCT_PACE_CONF="$SANDBOX/pace.conf" SETTINGS_OVERRIDES="$SANDBOX/none"
  printf 'tok- renew-tok\n' > "$SANDBOX/renew"
  export TOKEN_EXPIRY_RENEW="$SANDBOX/renew"
  export TOKEN_EXPIRY_NOW=$(date -d 2026-11-30 +%s)
}

entry() { printf '%s\n' "$2" > "$VAULT/$1"; }

@test "a token 60 days out is good, one 5 days out names itself, its date and the renew command" {
  entry tok-far 'expires: 2027-01-29'
  run "$TE"
  assert_success
  assert_output '1 tokens good'
  entry tok-near 'minted: 2026-01-01
expires: 2026-12-05'
  run "$TE"
  assert_failure 1
  assert_output 'token: tok-near expires 2026-12-05, in 5d: renew-tok near'
}

@test "an expired token trips and the window edge counts" {
  entry tok-old 'expires: 2026-11-01'
  entry tok-edge 'expires: 2026-12-30'
  run "$TE"
  assert_failure 1
  assert_line 'token: tok-edge expires 2026-12-30, in 30d: renew-tok edge'
  assert_line 'token: tok-old expired 2026-11-01: renew-tok old'
}

@test "expires: never and entries with no note are not tracked; an unreadable date trips" {
  entry cf-token 'expires: never'
  entry plain 'just a note'
  run "$TE"
  assert_success
  assert_output '0 tokens good'
  entry odd 'expires: soon'
  run "$TE"
  assert_failure 1
  assert_output 'token: odd has an unreadable expiry (expires: soon): write it as YYYY-MM-DD'
}

@test "a name no renew row matches says to renew at the vendor" {
  entry other-pat 'expires: 2026-12-02'
  run "$TE"
  assert_failure 1
  assert_output 'token: other-pat expires 2026-12-02, in 2d: renew it at its vendor and update the rbw entry other-pat'
}

@test "--require: a missing entry is no token, and an entry with no date still trips (negative control)" {
  entry tok-a 'expires: 2027-06-01'
  run "$TE" --require tok-a
  assert_success
  run "$TE" --require tok-a --require tok-b
  assert_failure 1
  assert_output 'no token: tok-b (renew-tok b)'
  entry tok-b 'minted: 2026-11-01'
  run "$TE" --require tok-a --require tok-b
  assert_failure 1
  assert_output 'token: tok-b carries no expires date: add expires: YYYY-MM-DD to its notes'
}

@test "a locked rbw is unreadable, exit 2, never a token fault" {
  entry tok-a 'expires: 2026-12-01'
  touch "$VAULT/locked"
  run "$TE"
  assert_failure 2
  assert_output --regexp '^unreadable: rbw is missing or locked'
}

@test "an unset TOKEN_WARN_DAYS is unreadable, not a default" {
  : > "$SANDBOX/pace.conf"
  run "$TE"
  assert_failure 2
  assert_output --partial 'TOKEN_WARN_DAYS is not set'
}

@test "rbw unlocked but its list or one read failing is unreadable, never a green or a no-token page" {
  entry tok-a 'expires: 2027-06-01'
  echo x > "$VAULT/listfail"
  run "$TE" --require tok-a
  assert_failure 2
  assert_output --regexp '^unreadable: rbw list failed: agent timed out'
  rm "$VAULT/listfail"
  echo tok-a > "$VAULT/getfail"
  run "$TE" --require tok-a
  assert_failure 2
  assert_output 'unreadable: rbw could not read the entry tok-a'
}

@test "a required token whose note says expires: never still trips; an untracked one stays skipped" {
  entry tok-a 'expires: never'
  run "$TE"
  assert_success
  run "$TE" --require tok-a
  assert_failure 1
  assert_output --partial 'tok-a carries no expires date'
}
