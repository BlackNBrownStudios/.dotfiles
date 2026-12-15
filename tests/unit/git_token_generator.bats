#!/usr/bin/env bats
# git-token-generator (.local/src/git): the token store and its list, view and delete commands, run on a
# throwaway $HOME. The tool needs requests, PyYAML, rich, python-dotenv and cryptography, which the CI
# image does not carry, so the runs skip where they are missing and the syntax check always runs (ar-8996).
# `generate` is never run: it would call the platforms' APIs.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  GTG="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)/.local/src/git/git-token-generator"
  export HOME="$BATS_TEST_TMPDIR/home"
  export COLUMNS=200
  mkdir -p "$HOME"
  CFG="$HOME/.config/git-token-generator"
}

need_deps() {
  python3 -c 'import requests, yaml, rich, dotenv, cryptography' 2>/dev/null || skip "python deps of git-token-generator are not installed"
}

# seed <platform> <name> <token>: one entry in the store, through token_store as the tool writes it.
seed() {
  python3 -I -c '
import sys; sys.path.insert(0, sys.argv[1])
import token_store as t
c = t.cipher(create=True)
s = t.load_stored() or {}
s.setdefault(sys.argv[2], []).append({"name": sys.argv[3], "token": t.encrypt(c, sys.argv[4]), "scopes": ["repo", "read:user"],
                                      "created_at": "2026-12-01T00:00:00", "expires_at": None})
t.save_stored(s)' "$GTG" "$1" "$2" "$3"
}

@test "every script of the tool parses" {
  for f in git_token_generator token_store view_tokens delete_tokens; do
    run python3 -I -c 'import ast, sys; ast.parse(open(sys.argv[1]).read())' "$GTG/$f.py"
    assert_success
  done
}

@test "--help lists generate, list and list-scopes and exits 0" {
  need_deps
  run python3 -I "$GTG/git_token_generator.py" --help
  assert_success
  assert_output --partial 'generate'
  assert_output --partial 'list-scopes'
}

@test "generate needs --name and a known platform, and fails before any network call" {
  need_deps
  run python3 -I "$GTG/git_token_generator.py" generate github
  assert_failure 2
  assert_output --partial '--name'
  run python3 -I "$GTG/git_token_generator.py" generate nosuch --name x
  assert_failure 2
  assert_output --partial 'invalid choice'
}

@test "the first run creates the key readable by its owner only, and no tokens file" {
  need_deps
  run python3 -I "$GTG/git_token_generator.py" list
  assert_success
  assert [ "$(stat -c %a "$CFG")" = 700 ]
  assert [ "$(stat -c %a "$CFG/key.key")" = 600 ]
  assert [ ! -e "$CFG/tokens.json" ]
}

@test "list-scopes github prints the scope names without credentials" {
  need_deps
  run python3 -I "$GTG/git_token_generator.py" list-scopes github
  assert_success
  assert_output --partial 'Available scopes for github:'
  assert_output --partial '- repo'
  assert_output --partial '- read:user'
}

@test "a stored token is listed by name and scopes, its value only on --show-values, and encrypted on disk" {
  need_deps
  seed github ci ghp_SECRETVALUE
  run python3 -I "$GTG/git_token_generator.py" list
  assert_success
  assert_output --partial 'github Tokens'
  assert_output --partial 'ci'
  assert_output --partial 'repo, read:user'
  refute_output --partial ghp_SECRETVALUE
  run grep -c ghp_SECRETVALUE "$CFG/tokens.json"
  assert_output 0
  run python3 -I "$GTG/view_tokens.py" --show-values
  assert_success
  assert_output --partial ghp_SECRETVALUE
  run python3 -I "$GTG/view_tokens.py" --platform gitlab
  assert_output --partial 'No tokens found for gitlab'
}

@test "delete --force removes the named token and keeps the others" {
  need_deps
  seed github ci ghp_ONE
  seed github keep ghp_TWO
  run python3 -I "$GTG/delete_tokens.py" --platform github --name ci --force
  assert_success
  run python3 -I "$GTG/view_tokens.py" --show-values
  assert_output --partial ghp_TWO
  refute_output --partial ghp_ONE
}

@test "delete of a name nothing matches says so and changes nothing" {
  need_deps
  seed github ci ghp_ONE
  run python3 -I "$GTG/delete_tokens.py" --name nosuch --force
  assert_output --partial 'No tokens match the specified criteria'
  run python3 -I "$GTG/view_tokens.py" --show-values
  assert_output --partial ghp_ONE
}
