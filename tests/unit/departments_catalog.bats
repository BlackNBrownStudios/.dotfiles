#!/usr/bin/env bats
# departments.tsv (private overlay, ~/.config/agentctl/) says which runner, workflow, skill,
# exporter or file feeds which department tab of a product page. A row that names a source that
# is gone makes a tab show a pipeline that never runs, so every row is checked: a repo's file on
# its default branch, never in a checkout's working tree (ar-8040).
# The last test is the negative control: a catalog with bogus sources must be flagged. It and the
# department-id control build their own trees, so they run everywhere; the tests that read the live
# catalog skip where the private overlay is absent (public CI) and run in the Stop fast tier.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  PUB="$(cd "${BATS_TEST_DIRNAME}/../.." && pwd)"
  CORE="$PUB/.local/bin/agent-core"   # a test that points PUB at a fixture still reads defaults with this one
  PRIV="${DEPARTMENTS_PRIVATE_REPO:-${ACCOUNT_HOME:-/nonexistent}/.dotfiles-private}"
  CAT="$PRIV/.config/agentctl/departments.tsv"
  MAP="$PRIV/.config/shared-hooks/project-map.json"
}

# The tests that read the live catalog and project map skip without them.
need_catalog() {
  [ -f "$CAT" ] || skip "no department catalog at $CAT"
  [ -f "$MAP" ] || skip "no project-map.json at $MAP"
}

# Data rows of a catalog file: tab-separated, comments and blank lines dropped.
rows() { awk '!/^#/ && NF' "$1"; }

# The one department list: the ids of stages.md's Departments table, as project-stage-check reads it
# (the catalog keeps no list of its own).
departments() { STAGES_DOC="$PUB/.local/src/docs/stages.md" "$PUB/.local/bin/project-stage-check" --requirements --json | jq -r ".departments[].id"; }

# The checkout of a repo-key (a value of paths in project-map.json): the first mapped path that
# is a directory here; empty when unmapped or not cloned.
repo_dir() {
  local p
  while IFS= read -r p; do [ -d "$p" ] && { printf '%s\n' "$p"; return; }; done \
    < <(jq -r --arg k "$1" '.paths | to_entries[] | select(.value == $k) | .key' "$MAP")
  return 0
}

# default_ref <checkout>: the repo's default branch as last fetched, the ref event-catalogue reads.
# A repo source is judged there, never in the working tree, which can sit on any branch or an old
# commit (ar-8040: trader and personal-sites checkouts 60 and 14 commits behind failed this test).
# Nothing fetches here (a unit test makes no network call): the ref is as last fetched.
default_ref() { MERGE_PROOF_REMOTE='' MERGE_PROOF_BRANCH='' "$CORE" merge-proof ref "$1"; }

# ref_paths <checkout> <ref> <path>: the files on ref that path names. A glob's * and ? do not
# cross a /, as in compgen -G: a match has as many slashes as the pattern. A source is a file, so a
# directory never matches.
ref_paths() {
  local dir=$1 ref=$2 pat=$3 lit f
  local -a under=()
  case "$pat" in
    *[*?[]*)
      lit=${pat%%[*?[]*}
      case "$lit" in */*) under=(-- "${lit%/*}/") ;; esac
      while IFS= read -r -d '' f; do
        # shellcheck disable=SC2053  # $pat is a glob on purpose
        [[ $f == $pat && ${f//[^\/]/} == "${pat//[^\/]/}" ]] && printf '%s\n' "$f"
      done < <(git -C "$dir" ls-tree -r -z --name-only "$ref" "${under[@]}")
      ;;
    *) [ "$(git -C "$dir" cat-file -t "$ref:$pat" 2>/dev/null)" = blob ] && printf '%s\n' "$pat" ;;
  esac
  return 0
}

# source_state <kind> <source>: ok, missing, or notcloned (a repo the map names but this machine
# has not cloned, or a ~/.notes path where the notes checkout is absent, is not judged, the same
# rule project-stage-check follows). A repo with no default-branch ref is missing.
source_state() {
  local kind=$1 src=$2 r d f tag path m ref=
  local -a hits
  case "$kind" in
    runner) [ -f "$PRIV/.config/agentctl/agents/$src.conf" ] && echo ok || echo missing ;;
    skill)
      for r in "$PUB" "$PRIV"; do
        compgen -G "$r/.claude/skills/$src/SKILL.md" >/dev/null && { echo ok; return; }
        compgen -G "$r/.claude/skills/*/$src/SKILL.md" >/dev/null && { echo ok; return; }
      done
      echo missing ;;
    exporter)
      for r in "$PUB" "$PRIV"; do [ -x "$r/.local/bin/$src" ] && { echo ok; return; }; done
      echo missing ;;
    workflow)
      d=$(repo_dir "${src%%:*}")
      [ -n "$d" ] || { echo notcloned; return; }
      ref=$(default_ref "$d") || { echo missing; return; }
      f=${src#*:}
      for r in .github/workflows .forgejo/workflows; do [ -n "$(ref_paths "$d" "$ref" "$r/$f")" ] && { echo ok; return; }; done
      echo missing ;;
    file)
      path=${src%%#*}
      tag=
      [ "$path" = "$src" ] || tag=${src#*#}
      case "$path" in
        '~/'*)
          case "$path" in '~/.notes/'*) [ -d "$HOME/.notes" ] || { echo notcloned; return; } ;; esac
          mapfile -t hits < <(compgen -G "$HOME/${path#\~/}") ;;
        *:*)
          d=$(repo_dir "${path%%:*}")
          [ -n "$d" ] || { echo notcloned; return; }
          ref=$(default_ref "$d") || { echo missing; return; }
          mapfile -t hits < <(ref_paths "$d" "$ref" "${path#*:}") ;;
        *) echo missing; return ;;
      esac
      [ "${#hits[@]}" -gt 0 ] || { echo missing; return; }
      if [ -n "$tag" ]; then
        for m in "${hits[@]}"; do
          if [ -n "$ref" ]; then git -C "$d" cat-file blob "$ref:$m"; else cat -- "$m"; fi \
            | grep -F -- "\`$tag\`" >/dev/null || { echo missing; return; }
        done
      fi
      echo ok ;;
    *) echo missing ;;
  esac
}

# Rows of a catalog split on a unit separator, so an empty field stays a field (read with a tab
# IFS collapses consecutive tabs).
rows_us() { rows "$1" | tr '\t' '\037'; }

# missing_rows <catalog>: each row whose source does not exist, as department/source (kind).
missing_rows() {
  local dept src kind proj rec st
  while IFS=$'\037' read -r dept src kind proj rec; do
    st=$(source_state "$kind" "$src")
    [ "$st" = missing ] && printf '%s/%s (%s)\n' "$dept" "$src" "$kind"
  done < <(rows_us "$1")
  return 0
}

@test "stages.md lists the nine departments and every catalog row has five fields, none empty" {
  need_catalog
  [ "$(departments | wc -l)" -eq 9 ]
  run awk -F'\t' '!/^#/ && NF && (NF != 5 || $1 == "" || $2 == "" || $3 == "" || $4 == "" || $5 == "") {print NR": "$0}' "$CAT"
  assert_success
  assert_output ''
}

# A department with no row is fine: its tab says no pipeline feeds it. A row for an id stages.md
# does not list would feed a tab that is never drawn.
@test "every row names a department stages.md lists" {
  need_catalog
  run comm -13 <(departments | sort -u) <(rows "$CAT" | cut -f1 | sort -u)
  assert_success
  assert_output ''
}

@test "negative control: a row naming a department stages.md lacks is flagged" {
  local t="$BATS_TEST_TMPDIR/dept.tsv"
  printf 'analytics\tx\trunner\t*\tx\nnot-a-department\tx\trunner\t*\tx\n' >"$t"
  run comm -13 <(departments | sort -u) <(rows "$t" | cut -f1 | sort -u)
  assert_output 'not-a-department'
}

@test "every row has a known kind" {
  need_catalog
  run awk -F'\t' '!/^#/ && NF && $3 !~ /^(runner|workflow|skill|exporter|file)$/ {print NR": "$0}' "$CAT"
  assert_success
  assert_output ''
}

@test "every row's project is * or a project in project-map.json" {
  need_catalog
  run comm -23 <(rows "$CAT" | cut -f4 | grep -vx '\*' | sort -u) <(jq -r '.trackers | keys[] | select(startswith("_") | not)' "$MAP" | sort -u)
  assert_success
  assert_output ''
}

@test "no department lists the same source for the same project twice" {
  need_catalog
  run bash -c "awk '!/^#/ && NF' '$CAT' | cut -f1,2,4 | sort | uniq -d"
  assert_success
  assert_output ''
}

@test "every named runner, workflow, skill, exporter and file exists" {
  need_catalog
  # The catalog's ~ and repo paths are the account's (ACCOUNT_HOME, helpers/suite_home.bash); read only.
  local HOME="${ACCOUNT_HOME:-$HOME}"
  run missing_rows "$CAT"
  assert_success
  assert_output ''
}

@test "the check judges rows: the catalog does not resolve mostly to skipped repos" {
  need_catalog
  local ok=0 skipped=0 total=0 dept src kind proj rec st HOME="${ACCOUNT_HOME:-$HOME}"
  while IFS=$'\037' read -r dept src kind proj rec; do
    total=$((total + 1))
    st=$(source_state "$kind" "$src")
    [ "$st" = ok ] && ok=$((ok + 1))
    [ "$st" = notcloned ] && skipped=$((skipped + 1))
  done < <(rows_us "$CAT")
  echo "ok $ok, not judged $skipped, of $total" >&2
  [ "$total" -gt 0 ]
  [ $((skipped * 2)) -le "$total" ] || skip "most rows name repos not cloned here ($skipped of $total)"
  [ "$ok" -gt 0 ]
}

# The fixture is a tiny tree and project map, so no branch of source_state depends on this
# machine's clones. Its repo's checkout sits a commit behind the default branch, with a file only in
# the working tree, as a stale clone does: the branch is what counts (ar-8040).
@test "negative control: each kind flags a missing source and passes a present one" {
  local fx="$BATS_TEST_TMPDIR/fx" t="$BATS_TEST_TMPDIR/bogus.tsv"
  fgit() { GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 git -c user.name=t -c user.email=t@t "$@"; }
  mkdir -p "$fx/repo/.github/workflows" "$fx/repo/docs" "$fx/repo/store/a" "$fx/noremote" "$fx/home/.notes" "$fx/priv/.config/agentctl/agents" "$fx/priv/.claude/skills/g/real-skill" "$fx/priv/.local/bin"
  fgit init -q -b main "$fx/repo"
  fgit -C "$fx/repo" commit -q --allow-empty -m old
  : >"$fx/repo/.github/workflows/real.yml"
  : >"$fx/repo/store/a/game.json"
  printf 'has `real-tag` here\n' >"$fx/repo/docs/tagged.md"
  fgit -C "$fx/repo" add -A && fgit -C "$fx/repo" commit -q -m new
  fgit -C "$fx/repo" update-ref refs/remotes/origin/main HEAD
  fgit -C "$fx/repo" symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/main
  fgit -C "$fx/repo" checkout -q --detach HEAD~1
  [ ! -e "$fx/repo/.github/workflows/real.yml" ]
  mkdir -p "$fx/repo/docs" && : >"$fx/repo/docs/local-only.md"
  fgit init -q -b main "$fx/noremote" && : >"$fx/noremote/x" && fgit -C "$fx/noremote" add x && fgit -C "$fx/noremote" commit -q -m x
  : >"$fx/priv/.config/agentctl/agents/real-runner.conf"
  : >"$fx/priv/.claude/skills/g/real-skill/SKILL.md"
  : >"$fx/priv/.local/bin/real-exporter"; chmod +x "$fx/priv/.local/bin/real-exporter"
  printf 'has `real-tag` here\n' >"$fx/home/.notes/doc.md"
  printf '{"paths":{"%s":"fixture-repo","%s":"fixture-noremote"}}\n' "$fx/repo" "$fx/noremote" >"$fx/map.json"
  MAP="$fx/map.json" PRIV="$fx/priv" PUB="$fx/none" HOME="$fx/home"
  local g b
  local -a good bad
  good=('runner:real-runner' 'skill:real-skill' 'exporter:real-exporter' 'workflow:fixture-repo:real.yml' 'file:~/.notes/doc.md#real-tag' 'file:fixture-repo:.github/workflows/real.yml' 'file:fixture-repo:docs/tagged.md#real-tag' 'file:fixture-repo:store/*/game.json')
  bad=('runner:no-such' 'skill:no-such' 'exporter:no-such' 'workflow:fixture-repo:no-such.yml' 'file:~/.notes/doc.md#no-such-tag' 'file:~/no/such/file' 'file:fixture-repo:no/such' 'file:fixture-repo:docs/local-only.md' 'file:fixture-repo:docs/tagged.md#no-such-tag' 'file:fixture-repo:store/*.json' 'file:fixture-repo:docs' 'file:fixture-noremote:x')
  for g in "${good[@]}"; do assert_equal "$(source_state "${g%%:*}" "${g#*:}")" ok; done
  for b in "${bad[@]}"; do assert_equal "$(source_state "${b%%:*}" "${b#*:}")" missing; done
  # A repo the map does not give a checkout for, or an absent notes tree, is not judged.
  assert_equal "$(source_state workflow other-repo:x.yml)" notcloned
  rm -rf "$HOME/.notes"
  assert_equal "$(source_state file '~/.notes/doc.md#real-tag')" notcloned
  # missing_rows names the bad rows of a catalog, and only those.
  printf 'analytics\treal-runner\trunner\t*\tx\nanalytics\tno-such-runner\trunner\t*\tx\n' >"$t"
  run missing_rows "$t"
  assert_success
  assert_output 'analytics/no-such-runner (runner)'
}
