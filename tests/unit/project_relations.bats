#!/usr/bin/env bats
# The registry's relations: every row of tests/fixtures/project-relations.tsv answers through the
# `agent-core project` verbs and through project-name.sh's wrappers over them (project_board,
# project_of_code, project_codes, project_slug), as the project-map crate's cargo test reads from the
# same rows (Registry::board, of_code, codes, slug). With no registry file the wrappers answer by
# _pn_core's registry-free rules, which must match the verbs' (project_map::bare_name and slug_of).

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export PROJECT_MAP_FILE="$REPO_ROOT/tests/fixtures/project-relations.json"
  TSV="$REPO_ROOT/tests/fixtures/project-relations.tsv"
  CORE="$REPO_ROOT/.local/bin/agent-core"
  # shellcheck source=../../.config/shared-hooks/project-name.sh
  . "$REPO_ROOT/.config/shared-hooks/project-name.sh"
}

# ask <via> <relation> [arg] -- one answer, through the bash wrapper or the agent-core verb.
ask() {
  if [ "$1" = verbs ]; then
    AGENT_QUEUE_PROJECT_MAP="$PROJECT_MAP_FILE" "$CORE" project "${2//_/-}" ${3+"$3"}
    return
  fi
  case $2 in
    board) project_board "$3" ;;
    of_code) project_of_code "$3" ;;
    codes) project_codes ;;
    slug) project_slug "$3" ;;
    canonical) project_canonical "$3" ;;
    for-path) resolve_project_name "$3" ;;
    *) echo "unknown relation $2"; return 1 ;;
  esac
}

# check_rows <tsv> <wrappers|verbs> -- each row through ask (`-` is the empty argument or answer);
# prints the misses and fails when there is one, or when the file holds fewer than 20 rows.
check_rows() {
  local n=0 bad="" rel arg want got
  while IFS=$'\t' read -r rel arg want; do
    [ "$arg" = - ] && arg=""
    [ "$want" = - ] && want=""
    if [ "$rel" = codes ]; then got="$(ask "$2" codes)"; else got="$(ask "$2" "$rel" "$arg")"; fi
    [ "$got" = "$want" ] || bad="$bad$rel $arg -> $got (want $want)"$'\n'
    n=$((n + 1))
  done < <(grep -v '^#' "$1" | grep -v '^$')
  [ "$n" -ge 20 ] || { echo "the fixture lost its rows: $n"; return 1; }
  [ -z "$bad" ] || { printf '%s' "$bad"; return 1; }
}

@test "every relation row answers through the agent-core project verbs" {
  run check_rows "$TSV" verbs
  assert_success
}

@test "every relation row answers through the project-name.sh wrappers" {
  run check_rows "$TSV" wrappers
  assert_success
}

@test "negative control: a board in key order instead of file order fails the check and is named" {
  { cat "$TSV"; printf 'board\tsites\talpha-site\n'; } > "$SANDBOX/bad.tsv"
  run check_rows "$SANDBOX/bad.tsv" wrappers
  assert_failure
  assert_output 'board sites -> zeta-site (want alpha-site)'
}

# no_map_misses -- each name through the wrappers with no registry file and through the verbs with
# none; prints the names whose answers differ.
no_map_misses() {
  local rel name w v
  export PROJECT_MAP_FILE="$SANDBOX/no-map.json"
  for rel in canonical for-path slug of_code board; do
    for name in BlackNBrownStudios/.dotfiles unity-core-playground /a/b/ notes-cockpit-x longnamenohyphen dot short ''; do
      w="$(ask wrappers "$rel" "$name")"
      v="$(ask verbs "$rel" "$name")"
      [ "$w" = "$v" ] || printf '%s %s -> %s (verb %s)\n' "$rel" "$name" "$w" "$v"
    done
  done
  [ "$(ask wrappers codes)" = "$(ask verbs codes)" ] || echo "codes differ"
}

@test "with no registry file the wrappers answer by the rules the verbs use" {
  run no_map_misses
  assert_success
  assert_output ''
  PROJECT_MAP_FILE="$SANDBOX/no-map.json" run project_slug unity-core-playground
  assert_output 'ucp'
  PROJECT_MAP_FILE="$SANDBOX/no-map.json" run resolve_project_name /home/u/.dotfiles/
  assert_output 'dotfiles'
}

@test "a registry with no agent-core build beside the lib exits 127 and names the build, never a quiet answer" {
  mkdir -p "$SANDBOX/bare/.config/shared-hooks"
  cp "$REPO_ROOT/.config/shared-hooks/project-name.sh" "$SANDBOX/bare/.config/shared-hooks/"
  run -127 bash -c '. "$1"; project_board dotfiles' _ "$SANDBOX/bare/.config/shared-hooks/project-name.sh"
  assert_output --partial "$SANDBOX/bare/.local/bin/agent-core is not built"
}
