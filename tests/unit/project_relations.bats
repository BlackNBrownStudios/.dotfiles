#!/usr/bin/env bats
# The registry's relations, shell side: every row of tests/fixtures/project-relations.tsv answers
# through project_board, project_of_code, project_codes and project_slug in project-name.sh as the
# project-map crate's cargo test reads from the same rows (Registry::board, of_code, codes, slug),
# so the fleet crate's in-process reads and the bash ones cannot diverge.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  export PROJECT_MAP_FILE="$REPO_ROOT/tests/fixtures/project-relations.json"
  TSV="$REPO_ROOT/tests/fixtures/project-relations.tsv"
  # shellcheck source=../../.config/shared-hooks/project-name.sh
  . "$REPO_ROOT/.config/shared-hooks/project-name.sh"
}

# check_rows <tsv> -- each row through its shell function (`-` is the empty argument or answer);
# prints the misses and fails when there is one, or when the file holds fewer than 20 rows.
check_rows() {
  local n=0 bad="" rel arg want got
  while IFS=$'\t' read -r rel arg want; do
    [ "$arg" = - ] && arg=""
    [ "$want" = - ] && want=""
    case $rel in
      board) got="$(project_board "$arg")" ;;
      of_code) got="$(project_of_code "$arg")" ;;
      codes) got="$(project_codes)" ;;
      slug) got="$(project_slug "$arg")" ;;
      *) echo "unknown relation $rel"; return 1 ;;
    esac
    [ "$got" = "$want" ] || bad="$bad$rel $arg -> $got (want $want)"$'\n'
    n=$((n + 1))
  done < <(grep -v '^#' "$1" | grep -v '^$')
  [ "$n" -ge 20 ] || { echo "the fixture lost its rows: $n"; return 1; }
  [ -z "$bad" ] || { printf '%s' "$bad"; return 1; }
}

@test "every relation row answers through project-name.sh as the Rust registry does" {
  run check_rows "$TSV"
  assert_success
}

@test "negative control: a board in key order instead of file order fails the check and is named" {
  { cat "$TSV"; printf 'board\tsites\talpha-site\n'; } > "$SANDBOX/bad.tsv"
  run check_rows "$SANDBOX/bad.tsv"
  assert_failure
  assert_output 'board sites -> zeta-site (want alpha-site)'
}
