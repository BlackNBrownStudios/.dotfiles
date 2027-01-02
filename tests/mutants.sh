#!/usr/bin/env bash
# The break-the-code check for the Rust in .local/src: cargo-mutants changes one piece of a function
# at a time (its body, an operator, a match arm), rebuilds, and runs that package's tests; a change
# no test fails on is a gap in the tests. Never on the merge path: .github/workflows/mutants.yml runs it
# nightly on the Rust merged that day, and by hand on a branch's diff or a file glob.
#
# Usage, from the repo root inside the test image (tests/docker.sh --run tests/mutants.sh ...):
#   tests/mutants.sh list [scope] [--shard K/N]          how many mutants the scope holds (one number)
#   tests/mutants.sh run  [scope] [--shard K/N] [--out DIR]
#   tests/mutants.sh report [--sampled] DIR...           the summary of runs' outcomes, as markdown
# scope, relative to .local/src:
#   --base REV    the functions changed since REV's merge base with HEAD (the default: origin/main)
#   --file GLOB   every function in the files GLOB matches, e.g. 'fleet/src/dispatch/**'
# --shard K/N takes every N-th mutant from the K-th (cargo-mutants round-robin), so a sample of
# 1/N is shard 0/N and N jobs cover the whole scope.
#
# report's first table is the catch rate per area, most missed breaks first. It never decides the exit.
# report exits 1 when some function had every viable break missed: no test looks at it at all. With
# --sampled (the run tried only some of the scope's breaks) it lists them and passes: an untried
# break of the same function may have been caught.
# A single missed break in a function that other breaks were caught in is listed, not red: some
# breaks change nothing a test could see. Name one of those in .local/src/.cargo/mutants.toml
# (exclude_re), with the reason on the line above it.
#
# --in-place, never a copy: fleet/build.rs reads .local/lib, outside the workspace, so a copied
# .local/src does not build. cargo-mutants puts each file back after its mutant; run refuses a
# .local/src with uncommitted changes and restores it on exit, so an interrupted run leaves no
# break behind.
set -euo pipefail

die() { echo "mutants.sh: $*" >&2; exit 2; }

# summarize DIR...: every outcomes.json under the DIRs, one table of functions with a missed break.
summarize() {
  local sampled=false d files
  [ "${1:-}" != --sampled ] || { sampled=true; shift; }
  [ $# -gt 0 ] || die "report needs a directory of run results"
  for d; do [ -d "$d" ] || die "report: no such directory '$d'"; done
  mapfile -t files < <(find "$@" -name outcomes.json -path '*mutants.out/*' | sort)
  [ "${#files[@]}" -gt 0 ] || { echo "No mutants ran: the scope changed no Rust function."; return 0; }
  jq -rs --arg runs "${#files[@]}" --argjson sampled "$sampled" '  # bounded: true or false
    # An area is a top module of the fleet crate, and the whole crate elsewhere.
    def area: if .file | startswith("fleet/src/") then "fleet/" + (.file | split("/")[2] | rtrimstr(".rs")) else .package end;
    [ .[].outcomes[] | select(.scenario | type == "object") | .scenario.Mutant + { summary } ] as $m
    | ($m | map(select(.summary != "Unviable"))) as $v
    | ($v | group_by([.package, .file, (.function.function_name // "-"), (.function.span.start.line // 0)])
        | map({ fn: "\(.[0].file):\(.[0].function.span.start.line // .[0].span.start.line) \(.[0].function.function_name // "-")",
                tried: length,
                missed: map(select(.summary == "MissedMutant") | .replacement) })
        | map(select(.missed | length > 0))) as $gaps
    | ($gaps | map(select((.missed | length) == .tried))) as $blind
    | ($v | group_by(area) | map({ area: (.[0] | area), tried: length,
                                   caught: map(select(.summary != "MissedMutant")) | length })) as $areas
    | "## Break-the-code check",
      "",
      "\($m | length) breaks over \($runs) run(s): \($v | map(select(.summary == "CaughtMutant")) | length) caught, \($v | map(select(.summary == "MissedMutant")) | length) missed, \($v | map(select(.summary == "Timeout")) | length) timed out (counted caught), \($m | length - ($v | length)) did not build.",
      "",
      (if ($areas | length) == 0 then empty else
        "| Area | Caught of tried | Rate |",
        "| --- | --- | --- |",
        ($areas | sort_by(.caught - .tried, .area)[]
          | "| \(.area) | \(.caught) of \(.tried) | \(.caught * 100 / .tried | floor)% |"),
        "" end),
      (if ($gaps | length) == 0 then "No break went unnoticed." else
        "\($blind | length) function(s) with no break noticed\(if $sampled then " of those tried (a sample, so not red)" else " (red)" end), \($gaps | length - ($blind | length)) with some:",
        "",
        "| Function | Missed of tried | Missed breaks |",
        "| --- | --- | --- |",
        ($gaps | sort_by((.missed | length) != .tried, .fn)[]
          | "| \(if (.missed | length) == .tried then "**\(.fn)**" else .fn end) | \(.missed | length) of \(.tried) | \(.missed | map(gsub("\\|"; "\\|") | "`\(.)`") | join(", ")) |")
      end),
      "BLIND=\(if $sampled then 0 else $blind | length end)"
  ' "${files[@]}" | awk '/^BLIND=/ { blind = substr($0, 7); next } { print } END { exit (blind > 0) }'
}

[ $# -gt 0 ] || die "usage: list|run|report, see the header"
verb=$1
shift
case "$verb" in
  report) summarize "$@"; exit ;;
  list | run) ;;
  *) die "unknown verb '$verb': list, run or report" ;;
esac
# report reads the caller's paths; list and run work from the repo root.
cd "$(dirname "${BASH_SOURCE[0]}")/.." || exit 1
SRC=.local/src

base=origin/main glob='' shard='' out=tests/artifacts/mutants
while [ $# -gt 0 ]; do
  case "$1" in
    --base) base=${2:?--base needs a rev}; shift 2 ;;
    --file) glob=${2:?--file needs a glob}; shift 2 ;;
    --shard) shard=${2:?--shard needs K/N}; shift 2 ;;
    --out) out=${2:?--out needs a directory}; shift 2 ;;
    *) die "unknown argument '$1'" ;;
  esac
done
[ -z "$shard" ] || [[ "$shard" =~ ^[0-9]+/[1-9][0-9]*$ ]] || die "--shard is K/N, not '$shard'"

mkdir -p "$out"
out=$(cd "$out" && pwd)
scope=()
if [ -n "$glob" ]; then
  scope=(--file "$glob")
else
  from=$(git merge-base "$base" HEAD) || die "no merge base of '$base' and HEAD"
  git diff --relative="$SRC" "$from" HEAD -- '*.rs' >"$out/diff.patch"
  if [ ! -s "$out/diff.patch" ]; then
    [ "$verb" = list ] && echo 0 || echo "No Rust changed since ${from:0:10}."
    exit 0
  fi
  scope=(--in-diff "$out/diff.patch")
fi
shard_args=()
[ -z "$shard" ] || shard_args=(--shard "$shard" --sharding round-robin)

# mutants <package or --workspace> [shard args]: this scope's mutants, as cargo-mutants' --list --json
# (nothing at all when the diff touches no function, so readers slurp).
mutants() {
  local pkg=(--workspace)
  [ "$1" = --workspace ] || pkg=(--package "$1")
  cargo mutants --list --json -d "$SRC" "${pkg[@]}" "${scope[@]}" "${@:2}"
}

if [ "$verb" = list ]; then
  mutants --workspace "${shard_args[@]}" | jq -s 'map(length) | add // 0'
  exit
fi

[ -z "$(git status --porcelain -- "$SRC")" ] || die "$SRC has uncommitted changes; a mutant run edits it in place, so commit or set them aside first"
trap 'git checkout -- "$SRC"' EXIT

# Each mutant rebuilds its crate in place, so incremental state turns a whole-crate rebuild into the
# changed function's units (tests/cargo-ci.env turns it off for CI's one-pass builds).
export CARGO_INCREMENTAL=1

# lib_only <package>: true when its tests are all in its lib, so a mutant skips linking its bins:
# fleet has 15 bins and no test in any of them. Any test target, or a bin entry file with a test, says no.
lib_only() {
  cargo metadata --no-deps --format-version 1 --manifest-path "$SRC/Cargo.toml" | jq -e --arg p "$1" '
    .packages[] | select(.name == $p) | .targets as $t
    | ($t | any(.kind | index("lib"))) and ($t | all(.kind[] | IN("lib", "bin", "custom-build")))
    | if . then [$t[] | select(.kind | index("bin")) | .src_path] else false end' >"$out/bins.json" || return 1
  ! jq -r '.[]' "$out/bins.json" | xargs -r grep -lE '#\[(cfg\()?test' >/dev/null
}

# The packages come from the whole scope, not this shard: each package's list is sharded on its own
# below, so a package with nothing in the workspace's shard K can still have mutants in its own.
packages=$(mutants --workspace | jq -rs 'add // [] | map(.package) | unique[]')
rc=0
for pkg in $packages; do
  n=$(mutants "$pkg" "${shard_args[@]}" | jq -s 'map(length) | add // 0')
  [ "$n" -gt 0 ] || continue
  args=()
  ! lib_only "$pkg" || args=(--cargo-arg=--lib)
  echo "== $pkg: $n mutants${shard:+ (shard $shard)}"
  set +e
  cargo mutants --in-place --no-shuffle -d "$SRC" --package "$pkg" --test-workspace=false \
    "${scope[@]}" "${shard_args[@]}" "${args[@]}" -o "$out/$pkg"
  r=$?
  set -e
  # 2 is a missed break and 3 a timeout: results, which report reads. Anything else is the run failing.
  case $r in 0 | 2 | 3) ;; *) echo "mutants.sh: cargo mutants exited $r on $pkg" >&2; rc=1 ;; esac
done
exit "$rc"
