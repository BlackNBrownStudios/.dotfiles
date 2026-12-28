#!/usr/bin/env bats
# Checks that read the whole tree, or a whole directory of it, rather than one script: a change
# to any file can turn one red, so tests/pick.sh cannot judge them and tests/broad.txt runs this
# file on every pull request. The last test here fails a scan like these written anywhere else.
# Why: on 2026-11-12 the env-name scan below lived in agent_run_route.bats, no PR picked it,
# and main was red for 3.4 hours across 15 pushes.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  LINT_FILES="$REPO_ROOT/tests/lint-files.sh"
}

# The classification is DATA, and this is the test that keeps it honest: every
# transport-shaped name anywhere in the tree must be filed under [scrub] or
# [not-transport], with a reason. A new one fails the suite until a human says
# which kind it is.
@test "every transport-shaped env name in the tree is classified" {
  local list="$REPO_ROOT/.local/src/agent-run/lib/scrub.list"
  assert [ -r "$list" ]

  # Scope: code WE own and deploy, so tracked and untracked files but never
  # ignored ones. ~/.claude is stowed from this tree, and Claude Code writes
  # runtime state into it (.claude/cache/changelog.md names ~200 of its own
  # vars), which a plain grep -r picked up. Also excluded, each for a reason:
  #   node_modules vendored third-party JS (the opencode SDK names its own vars)
  #   vendor       vendored bats
  #   .serena      a third-party tool's own config, which names model ids
  # The question this test asks is "what can OUR code be handed", so a vendored
  # library's private variable names are noise, and history is not code at all.
  #
  # Note this file is itself in scope, which is correct and is a small trap: an
  # identifier written into a comment here is indistinguishable from one in real
  # code. So do not spell unclassified examples out.
  local -a names=()
  while IFS= read -r n; do [ -n "$n" ] && names+=("$n"); done < <(
    git -C "$REPO_ROOT" grep --untracked -hoIwE \
      '(ANTHROPIC|CLAUDE_CODE|LLM|OPENCODE)_[A-Z0-9_]+' -- . \
      ':(exclude,glob)**/node_modules/**' ':(exclude,glob)**/vendor/**' \
      ':(exclude,glob)**/.serena/**' ':(exclude,glob)**/.opencode/**' 2>/dev/null | sort -u
  )
  # Empty input is FAILURE, not success. A scanner that matched nothing would
  # otherwise report a perfectly classified codebase.
  assert [ "${#names[@]}" -gt 20 ]

  local -a unclassified=()
  local n
  for n in "${names[@]}"; do
    grep -qE "^[[:space:]]*${n}([[:space:]]|#|$)" "$list" || unclassified+=("$n")
  done
  # Named in the failure, so the fix is obvious rather than a hunt.
  [ "${#unclassified[@]}" -eq 0 ] || \
    echo "unclassified: ${unclassified[*]}" >&2
  assert [ "${#unclassified[@]}" -eq 0 ]
}

@test "no tracked bash script under .local/bin is left unlinted" {
  # The self-maintaining half of lint_files.bats, whose named-bins test pins a vocabulary; this
  # one covers whatever gets added tomorrow, so a new extensionless bin cannot slip through the same hole. It
  # also cannot pass vacuously: the input list is asserted non-trivial first.
  run "$LINT_FILES"
  assert_success

  local selected="$output" bins=0 missing=()
  local f first t
  while IFS= read -r f; do
    [ -f "$REPO_ROOT/$f" ] || continue
    IFS= read -r first < "$REPO_ROOT/$f" || true
    case "$first" in *bash|*bash\ *|*/sh|*/sh\ *) ;; *) continue ;; esac
    # A symlink out of the index (muxpoon -> untracked ../src/muxpoon) is not this
    # tree's script: lint-files.sh skips it, since CI, where it dangles, cannot read it.
    if [ -L "$REPO_ROOT/$f" ]; then
      t=$(readlink -f "$REPO_ROOT/$f")
      git -C "$REPO_ROOT" ls-files --error-unmatch -- "${t#"$(cd "$REPO_ROOT" && pwd -P)"/}" >/dev/null 2>&1 || continue
    fi
    bins=$((bins + 1))
    grep -qxF -- "$f" <<< "$selected" || missing+=("$f")
  done < <(git -C "$REPO_ROOT" ls-files .local/bin)

  [ "$bins" -ge 40 ] || { echo "only $bins shell bins found - the enumeration broke" >&2; return 1; }
  [ "${#missing[@]}" -eq 0 ] || { printf 'unlinted: %s\n' "${missing[@]}" >&2; return 1; }
}

# A split tool's libs block sets SPLIT_BIN unconditionally, so a `${SPLIT_BIN:-<own dir>}` fallback
# (left from the monolith layout) never runs and only hides a missing block. The count of entries that
# set it is the empty-input guard: a scan that found no libs block at all would read as clean.
@test "no split tool falls back from SPLIT_BIN" {
  run bash -c "grep -rlI '^SPLIT_BIN=' '$REPO_ROOT'/.local/src | wc -l"
  # Each port to Rust takes one away, so this asks only that the scan still finds a split tool.
  [ "$output" -ge 1 ]
  run grep -rnIF 'SPLIT_BIN:-' "$REPO_ROOT/.local"
  assert_output ''
}

# The store registry: every ~/.agent store name the code spells has a line in
# .config/agent-stores/stores.json naming its writer, every write-mode store_dir call is in that
# writer, the writers past each store's first and the stores with none number exactly
# extra_writers_pinned and no_writer_pinned, and the files that still spell a store path by hand
# number exactly its paths_pinned; each pin only falls (agent-store-check; its negative controls
# are unit/agent_store.bats). The live store is not here, so --dirs and --merges are not run.
@test "agent-store-check passes on the real tree: the registry, the store names, the writers and the pins" {
  run "$REPO_ROOT/.local/bin/agent-store-check" check --registry --names --writes --writers --paths
  assert_success
}

# docs/architecture.md "Rust or bash" gives every agent-system bash file a verdict and an owner
# (ar-8548, widened by ar-10973): each .local/src/<tool>/lib/*.sh, and each bash file (a .sh name
# or a sh or bash shebang) in .local/src, .local/src/<dir>, .local/bin, .local/lib, .claude/hooks
# and .config/shared-hooks; a file outside the agent system has a row saying so. A row's first
# cell is a tool (it names files in that tool's lib/) or a repo dir starting with a dot (files
# under it). A file added with no row, or a row left naming a file a port deleted, fails here,
# so the PR that changes the files edits the map. A file in two rows is a second verdict, and fails too.
# A row names one file, in sorted order, so two PRs that touch different files edit different lines: packed
# rows put dozens of names on one line, and the merge queue rejected PRs for conflicts on it.

# map_rows <doc>: the rows of its "Rust or bash" table
map_rows() { awk '/^### Rust or bash$/ { on = 1; next } on && /^#/ { exit } on && /^\| `/' "$1"; }

# map_shape <doc>: one line per row that does not name exactly one file, and one for the first row out of order
map_shape() {
  map_rows "$1" | awk -F'|' 'split($3, a, "`") != 3 { print "not one file:" $2 "|" $3 }'
  map_rows "$1" | awk -F'|' '{ gsub(/[` ]/, "", $2); gsub(/[` ]/, "", $3); print $2 "\t" $3 }' |
    LC_ALL=C sort -c 2>&1 | sed 's/^.*disorder: /out of order: /'
}

@test "Rust or bash: one file a row, in sorted order; a packed row and a row out of order are seen" {
  local doc="$REPO_ROOT/docs/architecture.md" bad="$BATS_TEST_TMPDIR/bad.md"
  run map_shape "$doc"
  assert_output ''
  # Negative controls, each on a small table the check passes first.
  printf '### Rust or bash\n\n| Tool or dir | Files |\n| --- | --- |\n| `a` | `x.sh` | v |\n| `a` | `y.sh` | v |\n| `b` | `c.sh` | v |\n' >"$bad"
  run map_shape "$bad"
  assert_output ''
  sed 's/`x.sh`/`w.sh`, `x.sh`/' "$bad" >"$bad.two"
  run map_shape "$bad.two"
  assert_output --partial 'not one file: `a` | `w.sh`, `x.sh`'
  sed 's/`x.sh`/`z.sh`/' "$bad" >"$bad.order"
  run map_shape "$bad.order"
  assert_output "$(printf 'out of order: a\ty.sh')"
}

@test "Rust or bash: every agent-system bash file has one row in docs/architecture.md, and every row names a file" {
  local map tree missing stale twice f
  map=$(map_rows "$REPO_ROOT/docs/architecture.md" |
    awk -F'|' '{ where = $2; gsub(/[` ]/, "", where); n = split($3, a, "`")
      for (i = 2; i <= n; i += 2) print (where ~ /^\./ ? where "/" a[i] : ".local/src/" where "/lib/" a[i]) }' | sort)
  # Symlinks (mode 120000) point at a file listed under its own path; a submodule (160000, gungan)
  # has its own repo.
  tree=$(git -C "$REPO_ROOT" ls-files -s -- ':(glob).local/src/*/lib/*.sh' ':(glob).local/src/*' ':(glob).local/src/*/*' \
    .local/bin .local/lib .claude/hooks .config/shared-hooks | awk '$1 != 120000 && $1 != 160000 { print $4 }' |
    while read -r f; do
      [[ "$f" == *.sh ]] || grep -qE '^#!.*[/ ](ba)?sh( |$)' <<<"$(head -n 1 "$REPO_ROOT/$f" | tr -d '\0')" && echo "$f"
    done | sort -u)
  # An empty read on either side is a broken parse, not a clean map.
  [ "$(grep -c . <<<"$map")" -gt 300 ] || fail "read $(grep -c . <<<"$map") files from the Rust or bash table; its heading or row shape changed"
  [ "$(grep -c . <<<"$tree")" -gt 300 ] || fail "git ls-files found $(grep -c . <<<"$tree") bash files in the scanned dirs"
  missing=$(comm -13 <(sort -u <<<"$map") - <<<"$tree")
  stale=$(comm -23 <(sort -u <<<"$map") - <<<"$tree")
  twice=$(uniq -d <<<"$map")
  [ -z "$missing$stale$twice" ] || fail "docs/architecture.md \"Rust or bash\" is out of date: give each file one row (verdict, carried by, system)
no row: ${missing:-none}
no file: ${stale:-none}
in two rows: ${twice:-none}"
}

# rust_inputs_missing <root>: prints each outside path a crate source under <root> names that
# <root>/tests/rust-inputs.txt does not list, and each listed entry that does not exist. A path a
# crate source names outside its own directory: include_str!/include_bytes! resolve from the source
# file, a CARGO_MANIFEST_DIR path from the crate. A literal that lands on the repo root (a test that
# then names files under it) is listed by hand and skipped here.
rust_inputs_missing() {
  local root list crates c f line lit base path cov p
  root=$(cd "$1" && pwd -P)
  list=$root/tests/rust-inputs.txt
  # No crates is a broken read, not a clean tree.
  crates=$(cd "$root" && tests/rust-crates.sh) && [ -n "$crates" ] || { echo "tests/rust-crates.sh listed no crate under $root"; return 1; }
  while read -r c p; do
    [ -e "$root/$p" ] || echo "stale:$c:$p"
  done < <(grep -v '^#' "$list" | grep .)
  for c in $crates; do
    while IFS=: read -r f _ line; do
      while read -r lit; do
        lit=${lit//\"/}
        if [[ "$line" == *include_str!* || "$line" == *include_bytes!* ]]; then
          base=$(dirname "$root/$f")
        elif [[ "$lit" == /* || "$line" == *CARGO_MANIFEST_DIR* ]]; then
          base=$root/$c
        else
          continue
        fi
        path=$(realpath -m "$base/${lit#/}")
        [[ "$path/" == "$root/$c/"* || "$path" == "$root" ]] && continue
        cov=0
        while read -r p; do
          [[ "${path#"$root"/}/" == "$p"* ]] && cov=1
        done < <(sed -n "s#^${c}[[:space:]]\{1,\}\([^[:space:]]*\).*#\1#p" "$list")
        [ "$cov" = 1 ] || echo "$f:${path#"$root"/}"
      done < <(grep -oE '"/?(\.\./)+[^"{}]*"' <<<"$line")
    done < <(git -C "$root" grep -n -E '"/?(\.\./)+' -- "$c/*.rs")
  done
}

# Here, not in a picker test file: no source a crate change touches names this check, so in
# unit/pick_part3.bats no pick ran it, and #6029 merged an unlisted include_str! path that kept
# main red until #6035 (ar-10271).
@test "rust-inputs.txt lists every outside path a crate source names, and each entry exists" {
  run rust_inputs_missing "$REPO_ROOT"
  assert_success
  [ -z "$output" ] || fail "not in tests/rust-inputs.txt (add a <crate dir> <path> line):"$'\n'"$output"
}

# The negative control: a fixture crate whose source include_str!s a path rust-inputs.txt does not
# list fails the check, and so does a listed path that is gone; the listed, present path passes.
@test "the rust-inputs check fails on an unlisted include_str! path and on a stale entry" {
  local fix="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$fix/tests/fixtures" "$fix/.local/src/c/src"
  cp "$REPO_ROOT/tests/rust-crates.sh" "$fix/tests/"
  printf '[package]\nname = "c"\n' >"$fix/.local/src/c/Cargo.toml"
  printf 'const N: &str = include_str!("../../../../tests/fixtures/new.txt");\n' >"$fix/.local/src/c/src/lib.rs"
  : >"$fix/tests/fixtures/new.txt"
  : >"$fix/tests/rust-inputs.txt"
  git -C "$fix" init -q -b main
  git -C "$fix" add -A
  run rust_inputs_missing "$fix"
  assert_success
  assert_output .local/src/c/src/lib.rs:tests/fixtures/new.txt
  printf '.local/src/c  tests/fixtures/new.txt\n' >"$fix/tests/rust-inputs.txt"
  run rust_inputs_missing "$fix"
  assert_success
  assert_output ''
  rm "$fix/tests/fixtures/new.txt"
  run rust_inputs_missing "$fix"
  assert_output --partial 'stale:.local/src/c:tests/fixtures/new.txt'
}

# A link of a shape crate_target lacks is one dotfiles-autopull never builds: a merge that brings it dangles.
@test "every tracked .local/bin link serves a tracked file, a submodule or a build some crate declares (ar-11431)" {
  source "$REPO_ROOT/.local/lib/crate-links.sh"
  local t link rel subs n=0
  subs=$(git -C "$REPO_ROOT" config -f .gitmodules --get-regexp '\.path$' | cut -d' ' -f2)
  while IFS= read -r link; do
    n=$((n + 1))
    t=$(readlink "$REPO_ROOT/$link")
    case $t in ../../*) continue ;; esac # another repo's file (ticket, the private overlay's)
    if crate_target "$t"; then
      crate_link_builds "$REPO_ROOT" "$link" || fail "$link links $t, which no crate builds"
      continue
    fi
    rel=.local/${t#../}
    grep -qxF -- "$(cut -d/ -f1-3 <<<"$rel")" <<<"$subs" && continue
    [ -n "$(git -C "$REPO_ROOT" ls-files -- "$rel")" ] || fail "$link links $t, which is no tracked file and no crate build"
  done < <(git -C "$REPO_ROOT" ls-files -s -- .local/bin | awk '$1 == 120000 { print $4 }')
  [ "$n" -gt 0 ]
}

# The picker reads a test's dependencies from the names in it, and a directory only as
# `<dir>/`. A recursive grep, find, rg, git grep or git ls-files over $REPO_ROOT that names no
# such directory depends on files the picker cannot see, so it belongs in this file. A variable
# set to the repo root (X=$(cd "$BATS_TEST_DIRNAME/../.." && pwd), X=$REPO_ROOT) counts as
# $REPO_ROOT: the rust-inputs check scanned through root=$(cd ... && pwd -P), this guard missed it,
# and it sat in unit/pick_part3.bats until #6029 merged red (ar-10271).
@test "a test that scans the tree names its directory as the picker reads it, or lives here" {
  local alias='s/^[[:space:]]*(local[[:space:]]+)?([A-Za-z_][A-Za-z0-9_]*)=("?\$\(cd "?\$\{?BATS_TEST_DIRNAME\}?\/\.\.\/\.\."? && pwd|"?\$\{?REPO_ROOT\}?"?([[:space:];]|$)).*/\2/p'
  local broad f roots scan seen hits bad=
  broad=$(sed -n 's#^\([a-z]*/[^[:space:]#]*\.bats\).*#\1#p' "$REPO_ROOT/tests/broad.txt")
  cd "$REPO_ROOT/tests"
  for f in unit/*.bats integ/*.bats ui/*.bats; do
    grep -qxF "$f" <<<"$broad" && continue
    roots=$(sed -nE "$alias" "$f" | grep -vx REPO_ROOT | sort -u | paste -sd'|')
    roots=REPO_ROOT${roots:+|$roots}
    scan='git -C "?\$\{?('"$roots"')\}?"? (grep|ls-files)|(grep -[A-Za-z]*[rR][A-Za-z]*|(^|[^A-Za-z_-])find|(^|[^A-Za-z_-])rg) [^|]*\$\{?('"$roots"')'
    seen='\$\{?('"$roots"')\}?"?/[^"'"'"' ]+/["'"'"' *);]'
    hits=$(grep -nE -- "$scan" "$f" | grep -vE '^[0-9]+:[[:space:]]*#' | grep -vF -- '--error-unmatch' |
      grep -vE -- "$seen" | cut -d: -f1 | paste -sd,)
    [ -n "$hits" ] && bad+="$f:$hits"$'\n'
  done
  [ -z "$bad" ] || fail "tree scans the picker cannot see: name the directory as \"\$REPO_ROOT/<dir>/\", or move the test to integ/tree_scans.bats (a file in tests/broad.txt):"$'\n'"$bad"
}
