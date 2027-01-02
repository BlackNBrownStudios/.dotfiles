#!/usr/bin/env bats
# Checks that read the whole tree, or a whole directory of it, rather than one script: a change
# to any file can turn one red, so tests/broad.txt runs this file on every pull request. The last test here fails a scan like these written anywhere else.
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

  local selected="$output" bins=0 seen="" missing=()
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
    seen+="$f"$'\n'
    grep -qxF -- "$f" <<< "$selected" || missing+=("$f")
  done < <(git -C "$REPO_ROOT" ls-files .local/bin)

  grep -qxF .local/bin/fleet-bootstrap <<<"$seen" || { echo "fleet-bootstrap is not among the $bins shell bins found - the enumeration broke" >&2; return 1; }
  [ "${#missing[@]}" -eq 0 ] || { printf 'unlinted: %s\n' "${missing[@]}" >&2; return 1; }
}

# The store registry: every ~/.agent store name the code spells has a line in
# .config/agent-stores/stores.json naming its writer, every write-mode store_dir call is in that
# writer, the writers past each store's first and the stores with none number exactly
# extra_writers_pinned and no_writer_pinned, each shell file that writes a store is in bash_writers
# with a why, and the files that still spell a store path by hand
# number exactly its paths_pinned; each pin only falls (agent-store-check; its negative controls
# are unit/agent_store.bats). The live store is not here, so --dirs and --merges are not run.
@test "agent-store-check passes on the real tree: the registry, the store names, the writers, the bash writers, the readers and the pins" {
  run "$REPO_ROOT/.local/bin/agent-store-check" check --registry --names --writes --writers --bash --readers --paths
  assert_success
}

# No retired name comes back. A name .config/skill-drift/retired lists (a removed command, variable or
# function) is used in no tracked file, code, tests and confs included; `skill-drift --words` holds the
# match and its exemptions. The planted copy of the list, at a path the list does not exempt, is the
# negative control: a scan that stops matching fails here instead of passing.
@test "no retired name is back in the tree, and the scan finds a planted copy of the list" {
  local plant="$BATS_TEST_TMPDIR/plant"
  mkdir -p "$plant"
  cp "$REPO_ROOT/.config/skill-drift/retired" "$plant/planted"
  git -C "$plant" init -q && git -C "$plant" add planted
  run "$REPO_ROOT/.local/bin/skill-drift" --words "$plant"
  [ "$status" -eq 1 ] || fail "skill-drift --words missed the planted retired names (status $status, its scan is broken): $output"
  assert_output --regexp 'planted .* retired: '
  run "$REPO_ROOT/.local/bin/skill-drift" --words "$REPO_ROOT"
  [ "$status" -eq 0 ] || fail "a retired name is back: use what replaced it, or mark a history line \`skill-drift: ignore\`:"$'\n'"$output"
}

# rust_or_bash_gaps <root>: prints each agent-system bash file under <root> whose verdict line is
# missing, doubled or malformed. Every bash file the scan covers (each .local/src/<tool>/lib/*.sh, and
# each .sh name or sh/bash shebang in .local/src, .local/src/<dir>, .local/bin, .local/lib,
# .claude/hooks and .config/shared-hooks) carries one line
#   # Rust or bash: <Rust or Bash verdict> | carried by: <row, phase or stays> | system: <system>
# (docs/architecture.md "Rust or bash" holds the rule; ar-8548, ar-10973, ar-10692). The verdict
# lives in the file, so a port that deletes a file deletes its verdict and edits no shared doc.
# It also prints each file of any size whose verdict is not `Bash: not agent system`, unless
# <root>/tests/bash-allowed.list, the shrink-only list of today's agent-system bash, names it; and BASH_BOOT,
# the first-stage script (plan harmonic-moth P2), over BASH_BOOT_MAX code lines (ar-12984). The list holds
# paths, no counts: that a listed file does not grow, and that no new file takes a deleted file's listed path,
# is tests/lint-port-ratchet.py rule 6, against the base, so a merge on main moves no queued PR's bar (ar-12511)
# and a port that deletes a file may leave its line.
BASH_BOOT=.local/bin/fleet-bootstrap BASH_BOOT_MAX=40
# The scan's pathspec, shared with the test's own check that the scan reached every carrier in it.
RUST_OR_BASH_PATHS=(':(glob).local/src/*/lib/*.sh' ':(glob).local/src/*' ':(glob).local/src/*/*'
  .local/bin .local/lib .claude/hooks .config/shared-hooks)
rust_or_bash_gaps() {
  local root=$1 f n listed tracked
  listed=$(grep -v '^#' "$root/tests/bash-allowed.list" 2>/dev/null | awk 'NF { print $1 }' || true)
  # Symlinks (mode 120000) point at a file listed under its own path; a submodule (160000, gungan)
  # has its own repo.
  tracked=$(git -C "$root" ls-files -s -- "${RUST_OR_BASH_PATHS[@]}" | awk '$1 != 120000 && $1 != 160000 { print $4 }')
  while read -r f; do
    [ -n "$f" ] || continue
    # A tracked file the checkout left out (CI's sparse fonts) has no text to scan.
    [ -f "$root/$f" ] || continue
    [[ "$f" == *.sh ]] || grep -qE '^#!.*[/ ](ba)?sh( |$)' <<<"$(head -n 1 "$root/$f" | tr -d '\0')" || continue
    echo "file:$f"
    n=$(grep -c '^# Rust or bash: ' "$root/$f")
    if [ "$n" = 0 ]; then echo "no verdict line: $f"
    elif [ "$n" -gt 1 ]; then echo "$n verdict lines: $f"
    elif ! grep -qE '^# Rust or bash: (Rust|Bash)[,:] .+ \| carried by: .+ \| system: [a-z-]+$' "$root/$f"; then
      echo "malformed verdict line (Rust|Bash ... | carried by: ... | system: ...): $f"
    elif grep -qE '^# Rust or bash: Bash: not agent system' "$root/$f"; then :
    elif [ "$f" = "$BASH_BOOT" ]; then
      n=$(grep -cvE '^[[:space:]]*(#|$)' "$root/$f" || true)
      [ "$n" -le "$BASH_BOOT_MAX" ] || echo "bash of $n code lines, over $BASH_BOOT_MAX for the first stage: $f"
    elif ! grep -qxF -- "$f" <<<"$listed"; then
      echo "agent-system bash not on tests/bash-allowed.list: $f"
    fi
  done <<<"$tracked"
}

@test "Rust or bash: every agent-system bash file carries one well-formed verdict line" {
  run rust_or_bash_gaps "$REPO_ROOT"
  assert_success
  # A scan that drops a file is a broken read, not a clean tree: it reaches every tracked file under its
  # pathspec that carries the line. Files outside it carry one too, checked by the bash_left test below. No
  # count, which the Rust port shrinks with every PR; fleet-bootstrap stays bash
  # (it runs when no Rust binary works), so a listing without it read nothing.
  local carriers missed
  carriers=$(git -C "$REPO_ROOT" grep -lE '^# Rust or bash: (Rust|Bash)[,:]' -- "${RUST_OR_BASH_PATHS[@]}" | sed 's/^/file:/')
  grep -qxF file:.local/bin/fleet-bootstrap <<<"$carriers" || fail "git grep found no verdict line in .local/bin/fleet-bootstrap"
  missed=$(grep -vxF -f <(printf '%s\n' "$output") <<<"$carriers" || true)
  [ -z "$missed" ] || fail "the scan did not reach: $missed"
  local gaps
  gaps=$(grep -v '^file:' <<<"$output" || true)
  [ -z "$gaps" ] || fail "give each file one last line '# Rust or bash: <verdict> | carried by: <owner> | system: <system>', and write new agent-system code in Rust: only the bash on tests/bash-allowed.list may exist (docs/architecture.md \"Rust or bash\"):"$'\n'"$gaps"
}

# The negative control: a lib with no line, one with two and one malformed fail; a well-formed lib
# passes, and a deleted lib leaves nothing to fix.
@test "the Rust or bash check fails a lib with no, two or a malformed verdict line, and passes once it is deleted" {
  local fix="$BATS_TEST_TMPDIR/repo" ok='# Rust or bash: Bash: not agent system (a test) | carried by: stays | system: none'
  mkdir -p "$fix/.local/src/t/lib"
  printf '%s\n' 'x=1' "$ok" >"$fix/.local/src/t/lib/good.sh"
  printf '%s\n' 'x=1' >"$fix/.local/src/t/lib/none.sh"
  printf '%s\n' "$ok" "$ok" >"$fix/.local/src/t/lib/two.sh"
  printf '%s\n' '# Rust or bash: maybe' >"$fix/.local/src/t/lib/bad.sh"
  git -C "$fix" init -q -b main
  git -C "$fix" add -A
  run rust_or_bash_gaps "$fix"
  assert_success
  assert_output --partial 'no verdict line: .local/src/t/lib/none.sh'
  assert_output --partial '2 verdict lines: .local/src/t/lib/two.sh'
  assert_output --partial 'malformed verdict line (Rust|Bash ... | carried by: ... | system: ...): .local/src/t/lib/bad.sh'
  [ "$(grep -vc '^file:' <<<"$output")" = 3 ] || fail "$output"
  git -C "$fix" rm -qf .local/src/t/lib/none.sh .local/src/t/lib/two.sh .local/src/t/lib/bad.sh
  run rust_or_bash_gaps "$fix"
  assert_success
  assert_output 'file:.local/src/t/lib/good.sh'
}

# Outside the dirs rust_or_bash_gaps scans, every tracked bash file carries the line too: bash_left skips a file with none, so an
# unmarked file would be bash the count hides (plan harmonic-moth P15 marked the last 122). The listing of
# unmarked files is tests/lint-port-ratchet.py's, whose self-test plants one; a read that failed prints no
# bash_left line, which fails here instead of passing.
@test "every tracked bash file carries a verdict line, so bash_left counts or excludes each one" {
  run "$REPO_ROOT/tests/lint-port-ratchet.py" --root "$REPO_ROOT" --bash-left HEAD
  assert_success
  assert_output --regexp '^bash_left=[0-9]+'
  local unmarked
  unmarked=$(grep '^unmarked ' <<<"$output" || true)
  [ -z "$unmarked" ] || fail "give each bash file a last line '# Rust or bash: <verdict> | carried by: <owner> | system: <system>' (docs/architecture.md \"Rust or bash\"):"$'\n'"$unmarked"
}

# CI's integ tier runs the test above in a blob:none sparse checkout, which leaves the images out; `ls-tree -l`
# exited 128 there on #8011. A left-out image is skipped, and a left-out script fails the read (exit 2), so
# no count comes out short.
@test "--bash-left reads a blob:none sparse clone, and fails one that left out a script" {
  local src="$BATS_TEST_TMPDIR/src" clone="$BATS_TEST_TMPDIR/clone"
  mkdir -p "$src/.local/bin"
  git -C "$src" init -q
  git -C "$src" config uploadpack.allowFilter true
  printf '#!/bin/bash\necho hi\n' >"$src/.local/bin/t"
  head -c 4096 /dev/urandom >"$src/logo.png"
  git -C "$src" add -A
  git -C "$src" -c user.name=t -c user.email=t@t commit -qm c
  git clone -q --filter=blob:none --no-checkout "file://$src" "$clone"
  git -C "$clone" sparse-checkout set --no-cone '/*' '!*.png'
  git -C "$clone" checkout -q
  git -C "$clone" config remote.origin.url /nonexistent
  run "$REPO_ROOT/tests/lint-port-ratchet.py" --root "$clone" --bash-left HEAD
  assert_success
  assert_output --partial 'unmarked 1 .local/bin/t'

  # The negative control: the script's blob is left out too, so its lines cannot be counted.
  rm -rf -- "$clone"
  git clone -q --filter=blob:none --no-checkout "file://$src" "$clone"
  git -C "$clone" config remote.origin.url /nonexistent
  run "$REPO_ROOT/tests/lint-port-ratchet.py" --root "$clone" --bash-left HEAD
  assert_failure 2
  assert_output --partial 'not in this partial clone'
}

# The negative control: agent-system bash of one code line that the list does not name fails, whatever its
# verdict says, and so does bootstrap; a tool outside the agent system and a listed file pass, however long,
# and a listed path with no file leaves nothing to fix; the first stage passes at its cap and fails one line
# over (ar-12984).
@test "the Rust or bash check fails agent-system bash of any size that is not on the list (ar-12984)" {
  local fix="$BATS_TEST_TMPDIR/repo" d=.local/src/t/lib end='| carried by: stays | system: dispatch' f40 f41
  mkdir -p "$fix/$d" "$fix/tests" "$fix/.local/bin"
  f40=$(printf 'x=%s\n' {1..40}) f41=$(printf 'x=%s\n' {1..41})
  printf '%s\n' 'x=1' "# Rust or bash: Bash: glue $end" >"$fix/$d/one.sh"
  printf '%s\n' 'x=1' "# Rust or bash: Rust, a later phase $end" >"$fix/$d/owed.sh"
  printf '%s\n' 'x=1' "# Rust or bash: Bash: bootstrap, runs before any binary $end" >"$fix/$d/boot.sh"
  printf '%s\n' "$f41" "# Rust or bash: Bash: not agent system (desktop) $end" >"$fix/$d/mine.sh"
  printf '%s\n' "$f41" "# Rust or bash: Bash: glue $end" >"$fix/$d/listed.sh"
  printf '%s\n' '#!/usr/bin/env bash' "$f40" '# a comment' '' "# Rust or bash: Bash: bootstrap, first stage $end" >"$fix/.local/bin/fleet-bootstrap"
  printf '%s\n' '# a comment' "$d/listed.sh" "$d/gone.sh" >"$fix/tests/bash-allowed.list"
  git -C "$fix" init -q -b main
  git -C "$fix" add -A
  run rust_or_bash_gaps "$fix"
  assert_success
  assert_output --partial "file:.local/bin/fleet-bootstrap"
  assert_equal "$(grep -v '^file:' <<<"$output")" "agent-system bash not on tests/bash-allowed.list: $d/boot.sh
agent-system bash not on tests/bash-allowed.list: $d/one.sh
agent-system bash not on tests/bash-allowed.list: $d/owed.sh"
  printf '%s\n' '#!/usr/bin/env bash' "$f41" "# Rust or bash: Bash: bootstrap, first stage $end" >"$fix/.local/bin/fleet-bootstrap"
  printf '%s\n' "$d/listed.sh" >"$fix/tests/bash-allowed.list"
  git -C "$fix" rm -qf "$d/one.sh" "$d/owed.sh" "$d/boot.sh"
  run rust_or_bash_gaps "$fix"
  assert_success
  assert_equal "$(grep -v '^file:' <<<"$output")" "bash of 41 code lines, over 40 for the first stage: .local/bin/fleet-bootstrap"
}

# The list holds one path a line and no count (ar-12511): a count pinned there is a bar a merge on main can lower
# under every queued PR, and the scan above reads only the path, so a count put back would pass unseen.
@test "the allowed list names paths only, no count a merge on main could lower (ar-12511)" {
  local bad
  bad=$(grep -v '^#' "$REPO_ROOT/tests/bash-allowed.list" | awk 'NF != 1' || true)
  [ -z "$bad" ] || fail "tests/bash-allowed.list lines carry more than a path (rule 6 of tests/lint-port-ratchet.py reads the counts from git):"$'\n'"$bad"
}

# The queue's case (ar-12511): a branch adds two lines to a listed file of 58 code lines, main then cuts the same
# file by five under it, and the merged tree, at 55, stays green. With a count per line (60, then main's 53) the
# merge failed every queued PR stacked on it, as #7361's did. A listed file growing against its own base is rule 6
# of tests/lint-port-ratchet.py, on the PR's run, where the base is the one the branch grew from.
@test "the allowed list stays green on a branch after main cuts a listed file under it (ar-12511)" {
  local fix="$BATS_TEST_TMPDIR/repo" d=.local/src/t/lib end='| carried by: stays | system: dispatch' g=(-c user.name=t -c user.email=t@t)
  mkdir -p "$fix/$d" "$fix/tests"
  printf '%s\n' "$(printf 'x=%s\n' {1..58})" "# Rust or bash: Bash: glue $end" >"$fix/$d/long.sh"
  printf '%s\n' "$d/long.sh" >"$fix/tests/bash-allowed.list"
  git -C "$fix" init -q -b main
  git -C "$fix" add -A
  git -C "$fix" "${g[@]}" commit -qm base
  git -C "$fix" checkout -qb branch
  sed -i 's/^x=58$/x=58\ny=1\ny=2/' "$fix/$d/long.sh"
  git -C "$fix" "${g[@]}" commit -qam 'branch adds two lines'
  git -C "$fix" checkout -q main
  sed -i '/^x=[1-5]$/d' "$fix/$d/long.sh"
  git -C "$fix" "${g[@]}" commit -qam 'main cuts five'
  git -C "$fix" checkout -q branch
  git -C "$fix" "${g[@]}" merge -q --no-edit main
  [ "$(grep -cvE '^[[:space:]]*(#|$)' "$fix/$d/long.sh")" = 55 ] || fail "the merge is not main's cut plus the branch's lines"
  run rust_or_bash_gaps "$fix"
  assert_success
  assert_output "file:$d/long.sh"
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

# The files a deploy build is keyed on (tests/deploy-key-paths.txt, which `agent-core bins deploy-key` and main-bins.yml
# read): every workspace member's dir and every outside path a crate names (rust-inputs.txt, less test fixtures), so a
# change to one makes a new build; and its `build` rows are the paths main-bins.yml runs on in a pull request, since a
# workflow's `paths:` cannot read a file.
@test "deploy-key-paths.txt names every workspace member, every outside crate input and the paths main-bins.yml runs on" {
  local f="$REPO_ROOT/tests/deploy-key-paths.txt" want got
  want=$(sed -n 's/^[[:space:]]*"\([^"]*\)",\{0,1\}$/crate .local\/src\/\1/p' <(sed -n '/^members = \[/,/^\]/p' "$REPO_ROOT/.local/src/Cargo.toml"))
  [ -n "$want" ] || fail "no workspace members read from .local/src/Cargo.toml"
  want+=$'\n'$(grep -v '^#' "$REPO_ROOT/tests/rust-inputs.txt" | awk 'NF > 1 && $2 !~ /^tests\// { sub(/\/$/, "", $2); print "input " $2 }')
  while IFS= read -r row; do
    grep -qxF -- "$row" "$f" || fail "not in tests/deploy-key-paths.txt: $row"
  done <<<"$want"
  while read -r class p _; do
    case $class in
      crate | input | build) [ -n "$(git -C "$REPO_ROOT" ls-files -- "$p")" ] || fail "$class $p is not tracked" ;;
      '' | '#'*) ;;
      *) fail "unknown class in tests/deploy-key-paths.txt: $class" ;;
    esac
  done <"$f"
  want=$(sed -n '/^  pull_request:/,/^[a-z]/ { s|/\*\*$||; s|^      - ||p; }' "$REPO_ROOT/.github/workflows/main-bins.yml" | grep -vxF tests/deploy-key-paths.txt | sort)
  got=$(awk '$1 == "build" { print $2 }' "$f" | grep -vxF tests/deploy-key-paths.txt | sort)
  [ -n "$want" ]
  assert_equal "$got" "$want"
  grep -qxF -- '      - tests/deploy-key-paths.txt' "$REPO_ROOT/.github/workflows/main-bins.yml" || fail "main-bins.yml does not run on a change to tests/deploy-key-paths.txt"
}

# A link of a shape `agent-core bins crate-links` lacks is one dotfiles-autopull never builds: a merge that brings it dangles.
@test "every tracked .local/bin link serves a tracked file, a submodule or a build some crate declares (ar-11431)" {
  local t link rel subs root n=0
  subs=$(git -C "$REPO_ROOT" config -f .gitmodules --get-regexp '\.path$' | cut -d' ' -f2)
  while IFS= read -r link; do
    n=$((n + 1))
    t=$(readlink "$REPO_ROOT/$link")
    case $t in ../../*) continue ;; esac # another repo's file (ticket, the private overlay's)
    case $t in
      ../*/target/release/*)
        root=${t%/target/release/*}
        if [ "$root" = ../src ]; then
          "$REPO_ROOT/.local/bin/agent-core" bins bin-crate "$REPO_ROOT" "${t##*/}" >/dev/null || fail "$link links $t, which no crate builds"
        else
          [ -f "$REPO_ROOT/.local/${root#../}/Cargo.toml" ] || fail "$link links $t, which no crate builds"
        fi
        continue ;;
    esac
    rel=.local/${t#../}
    grep -qxF -- "$(cut -d/ -f1-3 <<<"$rel")" <<<"$subs" && continue
    [ -n "$(git -C "$REPO_ROOT" ls-files -- "$rel")" ] || fail "$link links $t, which is no tracked file and no crate build"
  done < <(git -C "$REPO_ROOT" ls-files -s -- .local/bin | awk '$1 == 120000 { print $4 }')
  [ "$n" -gt 0 ]
}

# A fleet bin with no link is no command on any host: phone-bins was called over ssh by a path nothing made (#8271).
@test "every fleet [[bin]] has its .local/bin link, bar the phone's own two and CI's fleet-checks" {
  local bin t n=0
  while IFS= read -r bin; do
    n=$((n + 1))
    case $bin in termux-lease | phone-setup | fleet-checks) continue ;; esac
    t=$(git -C "$REPO_ROOT" ls-files -- ".local/bin/$bin")
    [ -n "$t" ] || fail "the fleet crate builds $bin, but .local/bin/$bin is not tracked: ln -s ../src/target/release/$bin"
  done < <(awk '/^\[/ { b = ($0 == "[[bin]]") } b && /^name = / { gsub(/"/, "", $3); print $3 }' "$REPO_ROOT/.local/src/fleet/Cargo.toml")
  [ "$n" -gt 0 ]
}

# The picker reads a test's dependencies from the names in it, and a directory only as
# `<dir>/`. A recursive grep, find, rg, git grep or git ls-files over $REPO_ROOT that names no
# such directory depends on files the picker cannot see, so it belongs in this file. A variable
# set to the repo root (X=$(cd "$BATS_TEST_DIRNAME/../.." && pwd), X=$REPO_ROOT) counts as
# $REPO_ROOT: the rust-inputs check scanned through root=$(cd ... && pwd -P), this guard missed it,
# and it sat in unit/pick_part3.bats until #6029 merged red (ar-10271).
# A root in single quotes (git -C '$ROOT', inside a bash -c string) counts too: unit/row_grammar_pin.bats scanned through
# one, no PR ran it, and #8234 failed the merge queue on it three times (ar-13002).
@test "a test that scans the tree names its directory as the picker reads it, or lives here" {
  local alias='s/^[[:space:]]*(local[[:space:]]+)?([A-Za-z_][A-Za-z0-9_]*)=("?\$\(cd "?\$\{?BATS_TEST_DIRNAME\}?\/\.\.\/\.\."? && pwd|"?\$\{?REPO_ROOT\}?"?([[:space:];]|$)).*/\2/p'
  local broad f roots scan seen hits bad=
  broad=$(sed -n 's#^\([a-z]*/[^[:space:]#]*\.bats\).*#\1#p' "$REPO_ROOT/tests/broad.txt")
  cd "$REPO_ROOT/tests"
  for f in {unit,integ,ui}/*.bats {unit,integ}/*/*.bats; do
    grep -qxF "$f" <<<"$broad" && continue
    roots=$(sed -nE "$alias" "$f" | grep -vx REPO_ROOT | sort -u | paste -sd'|')
    roots=REPO_ROOT${roots:+|$roots}
    scan='git -C ["'\'']?\$\{?('"$roots"')\}?["'\'']? (grep|ls-files)|(grep -[A-Za-z]*[rR][A-Za-z]*|(^|[^A-Za-z_-])find|(^|[^A-Za-z_-])rg) [^|]*\$\{?('"$roots"')'
    seen='\$\{?('"$roots"')\}?"?/[^"'"'"' ]+/["'"'"' *);]'
    hits=$(grep -nE -- "$scan" "$f" | grep -vE '^[0-9]+:[[:space:]]*#' | grep -vF -- '--error-unmatch' |
      grep -vE -- "$seen" | cut -d: -f1 | paste -sd,)
    [ -n "$hits" ] && bad+="$f:$hits"$'\n'
  done
  [ -z "$bad" ] || fail "tree scans the picker cannot see: name the directory as \"\$REPO_ROOT/<dir>/\", or move the test to integ/tree_scans.bats (a file in tests/broad.txt):"$'\n'"$bad"
}
