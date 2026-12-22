#!/usr/bin/env bash
# pick.sh - the fast-tier files one CI run tests, one a line relative to tests/; why, on stderr.
#
#   pick.sh <unit|integ> [<base rev>]
#   pick.sh rust [<base rev>]          the crates instead, one repo-relative dir a line
#   pick.sh notes [<base rev>]         the files of tests.yml's notes job it picks; none: skip the job
#   pick.sh ui [<base rev>]            the ui tier's files it picks; none: tests.yml skips the ui job,
#                                      any: the job runs those files (UI_FILES)
#
# With no base (the schedule, a manual run) it is every file of the tier: the three-hourly schedule is
# main's full suite. With a base (a pull request's first parent, or a merge queue run's group base, in tests.yml's weights and picks jobs) it is the files .local/lib/test-pick.sh says
# the change from base to HEAD can affect, plus the tier's lines of tests/broad.txt; a change that
# rebuilds a binary the tests run (a fleet front) counts as a change to its .local/bin link (fronts). It falls back
# to the whole tier when the diff fails or is empty, or when the change touches what runs the
# tests, since the picker cannot see what such a change affects: what every test loads (test-pick.sh's
# TEST_PICK_HARNESS_RE) and the picker. Any other file under tests/helpers picks the tests it reaches
# (_test_pick_helpers: a helper the files that load it, a stub the files that run, stub or name it and
# the tests of the code that runs it; ar-10251). Two harness changes are narrower
# on the fast tiers (unit, integ): shard.sh picks the tests that name it, and tests.yml runs the
# whole tier only when the change reaches its weights, image or fast job or what sits outside every
# job (plan ar-7175 P4; a diff that cannot be read runs the whole tier). For rust it is the crates the
# change touches (its directory and its tests/rust-inputs.txt lines), plus every crate that names
# one of them as a path dependency, at any depth; only the rust gate's own files count as harness.
# For notes it is the bats files the notes job names in its FILES (tests.yml): every one when the
# rust pick takes notes-cli (its sources, a crate it builds from, the rust gate) or the change
# touches the bats or image harness, else the ones _test_pick_files takes; an empty pick skips the job,
# which took 4 to 7 minutes on a docs-only PR (ar-5836). ui picks like unit and integ, and takes the
# whole tier when the change touches the image, the tier's suite setup (tests/ui/*.bash, which no
# file names) or anything the rust pick says reaches the agent-panel binary the job builds for it
# (agent-core, .local/src/tmux/ too); the job ran on every pull request,
# p90 356 s of a pool pod (plan ar-7120 P5).
# With PICK_FN_MAP=<map> (tests/fn-trace.sh's function trace map of a full run, which tests.yml's weights
# job reads from main's newest `fn-trace` artifact), a unit or integ change to fleet-dispatch or
# agent-queue bash made only inside functions picks the tests whose traced run called a changed function,
# or a function whose body names one that changed since the map, the tests whose code or helpers name
# a changed file (they read it as text, which no trace shows), and the static pick of the rest of the
# change; a test changed since the map or not traced is read as before, and a change the map
# cannot speak for (a top-level statement changed since the map that names a function the change reaches,
# a function the map lacks, a map more than 3 days older than the base
# or whose commit is not in the checkout) falls back to the read with a line saying why; a test that runs
# a file changed since the map which names what the change reaches is read as before too (test_pick_trace
# in tests/pick-trace.sh). Why: a one-line change to start.sh's
# land_brief picked 81 fleet_dispatch files, since `fleet-dispatch run` reaches it statically (plan
# ci-queue-run-pick P5).
# Why: on 2026-11-10 every PR ran all 4,623 tests, a 9-minute gate, for changes that could
# affect a few files (~/.local/src/docs/ci.md, "the gate runs what the change can affect").
set -euo pipefail

DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
[ $# -ge 1 ] && { [ "${1-}" = rust ] || [ "${1-}" = notes ] || [ -d "$DIR/${1-}" ]; } || {
  echo "usage: pick.sh <unit|integ|ui|rust|notes> [<base rev>]" >&2
  exit 2
}
tier=$1 base=${2-}
ROOT=$(cd "$DIR/.." && pwd -P)
if [ "$tier" = rust ]; then
  all=$("$DIR/rust-crates.sh")
  what=crates
elif [ "$tier" = notes ]; then
  all=$(sed -n '/^  notes:$/,/^  [a-z][a-z-]*:$/ s/.* FILES="\([^"]*\)".*/\1/p' "$ROOT/.github/workflows/tests.yml" | tr ' ' '\n' | grep . | sort -u)
  [ -n "$all" ] || { echo "pick.sh: no FILES read from tests.yml's notes job" >&2; exit 2; }
  tests=$(cd "$DIR" && cat $all | grep -c '^@test' || true)
  what="files of the notes job, $tests tests"
else
  # A tool's files sit one folder down, tests/<tier>/<tool>/*.bats (the fleet tool folders, epic ar-6688).
  all=$(cd "$DIR" && shopt -s nullglob && printf '%s\n' "$tier"/*.bats "$tier"/*/*.bats)
  tests=$(cd "$DIR" && cat $all | grep -c '^@test' || true)
  what="files, $tests tests"
fi

full() {
  echo "$tier: all $(wc -l <<<"$all") $what (full: $*)" >&2
  printf '%s\n' "$all"
  exit 0
}

# PICK_DEADLINE_S=<seconds>: the pick runs under timeout, and one that runs past it (or a budget of
# 0 or less) is the whole tier. timeout signals its whole process group, so the pick's forks die with
# it and nothing holds the output open. Why: on a loaded pod a 31-file pick ran 227 s against 78 s
# on another run, and the weights job's 5-minute guard cut it, turning the gate red (run 50462853859, ar-10627).
if [ -n "${PICK_DEADLINE_S:-}" ]; then
  [[ $PICK_DEADLINE_S =~ ^-?[0-9]+$ ]] || { echo "pick.sh: PICK_DEADLINE_S '$PICK_DEADLINE_S' is not a whole number of seconds" >&2; exit 2; }
  [ "$PICK_DEADLINE_S" -gt 0 ] || full "no time was left for the pick (${PICK_DEADLINE_S} s)"
  out=$(PICK_DEADLINE_S='' timeout -k 5 "$PICK_DEADLINE_S" "$DIR/pick.sh" "$@") && { [ -z "$out" ] || printf '%s\n' "$out"; exit 0; }
  st=$?
  [ "$st" -eq 124 ] || [ "$st" -eq 137 ] || exit "$st"
  full "the pick ran past its ${PICK_DEADLINE_S} s deadline"
fi

# workflow_reaches_tier: status 0 when the change from base to HEAD touches tests.yml outside the
# jobs that cannot reach a unit or integ file's result: its lines before `jobs:`, a job added or
# removed, or any line of weights (the pick and the shard table), image (the environment the
# files run in) and fast (the run). picks (the rust, notes, ui and fail-before picks) is outside on
# purpose: it reaches no unit or integ result, and ci_gate.bats and fail_before.bats, which pin it, name
# tests.yml, so they are picked. Seam: PICK_WORKFLOW_DIFF, the `git diff -U0` text, replaces the read.
PICK_GATE_JOBS='weights|image|fast'
workflow_reaches_tier() {
  local wf=.github/workflows/tests.yml diff
  if [ -n "${PICK_WORKFLOW_DIFF+x}" ]; then
    diff=$PICK_WORKFLOW_DIFF
  else
    diff=$(git -C "$ROOT" diff -U0 --no-renames "$base" HEAD -- "$wf") || return 0
  fi
  [ -n "$diff" ] || return 0
  # A job or top-level key added, removed or edited is a change to the structure.
  grep -qE '^[-+]([A-Za-z0-9_-]+|  [A-Za-z0-9_-]+):' <<<"$diff" && return 0
  local st
  set +e
  git -C "$ROOT" show "HEAD:$wf" 2>/dev/null | PICK_WF_DIFF=$diff awk -v gate="$PICK_GATE_JOBS" '
    BEGIN {
      n = split(ENVIRON["PICK_WF_DIFF"], dl, "\n")
      for (i = 1; i <= n; i++) {
        if (dl[i] !~ /^@@ /) continue
        h = dl[i]; sub(/^@@ -[0-9,]+ \+/, "", h); sub(/ @@.*/, "", h)
        split(h, p, ","); c = (p[2] == "" ? 1 : p[2])
        # A pure deletion (count 0) sits after line p[1]: both neighbours count.
        for (k = p[1]; k < p[1] + (c == 0 ? 2 : c); k++) want[k] = 1
      }
      job = ""; seen = 0
    }
    /^jobs:/ { job = ""; seen = 1 }
    seen && /^  [A-Za-z0-9_-]+:([[:space:]]|$)/ { job = $0; sub(/^  /, "", job); sub(/:.*/, "", job) }
    want[NR] && (job == "" || job ~ ("^(" gate ")$")) { hit = 1 }
    END { exit(!hit) }
  '
  st=("${PIPESTATUS[@]}")
  set -e
  # awk exits 1 for no hit; a file git could not show is unreadable, which counts as reaching.
  [ "${st[0]}" -eq 0 ] && [ "${st[1]}" -eq 1 ] && return 1
  return 0
}

# dependents <crates> <picked>: the picked crates plus each of <crates> with a path dependency
# inside a picked one, at any depth, one a line. Each pass adds those of the last, until none is added.
dependents() {
  local all=$1 picked=$2 more c m dep d p
  while :; do
    more=$(
      for c in $all; do
        grep -qxF "$c" <<<"$picked" && continue
        for m in $(git -C "$ROOT" ls-files "$c" | grep '/Cargo.toml$'); do
          for dep in $(sed 's/#.*//' "$ROOT/$m" | grep -oE 'path *= *"[^"]*"' | cut -d'"' -f2); do
            d=$(cd "$ROOT/${m%/Cargo.toml}/$dep" 2>/dev/null && pwd -P) || continue
            while read -r p; do
              [ -n "$p" ] && case "$d/" in "$ROOT/$p"/*) echo "$c" ;; esac
            done <<<"$picked"
          done
        done
      done | sort -u
    )
    [ -n "$more" ] || break
    picked=$(printf '%s\n%s\n' "$picked" "$more" | grep . | sort -u)
  done
  printf '%s\n' "$picked" | grep . || true
}

# fronts <changed>: the .local/bin link of each built binary a test runs (crate_links, crate-links.sh:
# .local/src/target/, its crate the member that declares the bin, bin_crate; today the fleet fronts tests.yml's queue-bin job builds for every
# bats job) whose binary the change rebuilds: a path in its crate's directory or in one the crate
# names as a path dependency, at any depth, or a file line of rust-inputs.txt of any of those crates
# (board-keys.sh, whose EREs fleet's build.rs embeds; priorities.json, which agent-core embeds). A
# directory line of fleet is a bash tool tree its build only hashes (its one include_str! of one sits
# in a #[test], the rust tier's), whose own tests the picker finds by verb (ar-8506). Why: a test names
# agent-queue, never src/queue/hold.rs, so #5705's hold.rs change picked no agent_queue file and
# went green while two agent_queue_holds.bats tests failed (ar-9382). A change only to a crate's own
# files rebuilds only the binaries whose code reaches it (crate_bins): a binary is affected only when
# it runs changed code, and a bin that names no path into a module runs none of it (ci-queue-run-pick P4).
fronts() {
  local name t c b l links all crates seed own files rest
  local -A reach=()
  # shellcheck source=../.local/lib/crate-links.sh
  . "$ROOT/.local/lib/crate-links.sh"
  links=$(
    crate_links "$ROOT" | while IFS=$'\t' read -r name t; do
      c=$(bin_crate "$ROOT" "${t##*/}") || continue
      printf '%s %s .local/bin/%s\n' "$c" "${t##*/}" "$name"
    done
  )
  [ -n "$links" ] || return 0
  all=$("$DIR/rust-crates.sh")
  own=$(
    for c in $all; do
      awk -v p="$c/" 'index($0, p) == 1 { f = 1 } END { exit !f }' <<<"$1" && echo "$c"
    done
  )
  # A file line of any crate: agent-core embeds priorities.json, and the fronts build from agent-core.
  files=$(awk 'NR == FNR { if ($1 !~ /^#/ && $2 != "" && $2 !~ /\/$/) in_[$2] = in_[$2] " " $1; next }
    ($0 in in_) { print substr(in_[$0], 2) }' "$DIR/rust-inputs.txt" - <<<"$1" | tr ' ' '\n' | grep . | sort -u || true)
  seed=$(printf '%s\n%s\n' "$own" "$files" | grep . | sort -u || true)
  [ -n "$seed" ] || return 0
  crates=$(dependents "$all" "$seed")
  while read -r c b l; do
    grep -qxF "$c" <<<"$crates" || continue
    # Every binary of a crate a dependency or an embedded file rebuilt; of a crate whose own files
    # are all that changed in its build, only those that reach the change.
    if [ -z "${reach[$c]+x}" ]; then
      rest=$(grep -vxF "$c" <<<"$seed" || true)
      if grep -qxF "$c" <<<"$files" || { [ -n "$rest" ] && grep -qxF "$c" <<<"$(dependents "$all" "$rest")"; }; then
        reach[$c]='*'
      else
        reach[$c]=$(crate_bins "$c" "$(awk -v p="$c/" 'index($0, p) == 1' <<<"$1")")
      fi
    fi
    { [ "${reach[$c]}" = '*' ] || grep -qxF "$b" <<<"${reach[$c]}"; } && echo "$l"
  done <<<"$links"
  return 0
}

# crate_bins <crate> <changed paths in it>: the [[bin]] names whose code can run a change to those
# paths, one a line, or * for every bin of the crate. A bin reaches the lib root (src/lib.rs) and,
# from it and from each module it reaches, every top
# module the code names as a path (`json::`, `crate::queue::store`) or in a use statement, to any
# depth, and from a module to each one that writes an impl for its types (impl_edges). A change to
# src/bin/<file> reaches its own bin; one to src/<mod>.rs or src/<mod>/ the bins
# that reach <mod>; one to a lib.rs that only declares modules (mods_only) no bin; anything else (any
# other lib.rs, Cargo.toml, build.rs) every bin, as does a crate with a
# macro or a #[path] module, which can carry code where no path names it. Over-reading is safe: a
# word that only looks like a path (std::hash::) adds a bin, never drops one. Measured on the window
# of ci-queue-run-pick P1: 8 of 17 commits that rebuilt all five fleet fronts changed only
# src/bench/ (and src/ask/), which only fleet-bench (and agent-ask) run, and picked all 48 unit shards.
crate_bins() {
  local c=$1 src=$ROOT/$1/src p rel m mods bins b f list edges own
  local modre='^[[:space:]]*(pub(\([a-z]+\))?[[:space:]]+)?mod[[:space:]]+([A-Za-z_][A-Za-z0-9_]*)[[:space:]]*;'
  local -A changed=() bfile=() bpath=()
  [ -f "$src/lib.rs" ] && ! grep -rqE 'macro_rules!|#\[path' "$src" || { echo '*'; return 0; }
  mods=$(sed -nE "s/$modre.*/\3/p" "$src/lib.rs" | sort -u)
  # name<TAB>path of each [[bin]], from Cargo.toml.
  bins=$(awk '/^\[\[bin\]\]/ { s = 1; n = p = ""; next } /^\[/ { s = 0 }
    s && /^name[[:space:]]*=/ { n = $0; sub(/^[^"]*"/, "", n); sub(/".*/, "", n) }
    s && /^path[[:space:]]*=/ { p = $0; sub(/^[^"]*"/, "", p); sub(/".*/, "", p) }
    s && n != "" && p != "" { print n "\t" p; s = 0 }' "$ROOT/$c/Cargo.toml")
  [ -n "$bins" ] || { echo '*'; return 0; }
  # The crate's own name as its bins spell it in a path (`fleet::`): [lib] name, else the package's, dashes as underscores.
  own=$(awk '/^\[/ { s = $0 } /^name[[:space:]]*=/ && (s == "[package]" || s == "[lib]") { n = $0; sub(/^[^"]*"/, "", n); sub(/".*/, "", n); v[s] = n }
    END { print (v["[lib]"] != "" ? v["[lib]"] : v["[package]"]) }' "$ROOT/$c/Cargo.toml")
  own=${own//-/_}
  [ -n "$own" ] || { echo '*'; return 0; }
  while IFS=$'\t' read -r b f; do bfile[$b]=$f bpath[$f]=1; done <<<"$bins"
  while read -r p; do
    [ -n "$p" ] || continue
    rel=${p#"$c"/}
    m=$(sed -nE 's#^src/([A-Za-z_][A-Za-z0-9_]*)(\.rs|/.*)$#\1#p' <<<"$rel")
    if [ -n "${bpath[$rel]+x}" ]; then changed[$rel]=1
    elif [ "$rel" = src/lib.rs ] && mods_only "$c/$rel"; then continue
    elif [ -n "$m" ] && [ "$m" != lib ] && [ "$m" != bin ] && grep -qxF "$m" <<<"$mods"; then changed[$m]=1
    else echo '*'; return 0
    fi
  done <<<"$2"
  # "<module> <file>" for every file of a module lib.rs declares.
  list=$(find "$src" -name '*.rs' | sort | while read -r f; do
    m=${f#"$src"/} m=${m%%[/.]*}
    grep -qxF "$m" <<<"$mods" && echo "$m $f"
  done || true)
  # The reach graph, one "<from> <to>" edge a line: the root and each module to the modules it
  # names, each bin to the root and to the modules its own file names.
  # A method or trait impl a module writes for a type of another runs wherever that type is used,
  # with no path to the module that holds it (acct and queue add methods to call::Call): an edge
  # from each module that declares the type or the trait to it, from the root when none does.
  # A parse that fails reads as every bin, never as no edge.
  edges=$(impl_edges "$list") || { echo '*'; return 0; }
  { {
    grep -vE "$modre" "$src/lib.rs" | crate_refs "$mods" "$own" /dev/stdin | sed 's/^/@root /'
    for m in $mods; do
      crate_refs "$mods" "$own" $(awk -v m="$m" '$1 == m { print $2 }' <<<"$list") | sed "s/^/$m /"
    done
    awk 'NF == 2 { print $2, $1 }' <<<"$edges"
    for b in "${!bfile[@]}"; do
      echo "@bin:$b @root"
      crate_refs "$mods" "$own" "$ROOT/$c/${bfile[$b]}" | sed "s/^/@bin:$b /"
    done
    } | awk -v ch="${!changed[*]}" 'BEGIN { n = split(ch, a, " "); for (i = 1; i <= n; i++) hit[a[i]] = 1 }
    { adj[$1] = adj[$1] " " $2; if ($1 ~ /^@bin:/) bin[$1] = 1 }
    END { for (s in bin) {
      split("", seen); seen[s] = 1; q[1] = s; h = 1; t = 1
      while (h <= t) {
        u = q[h++]; if (u in hit) { print substr(s, 6); break }
        n = split(adj[u], v, " "); for (i = 1; i <= n; i++) if (!(v[i] in seen)) { seen[v[i]] = 1; q[++t] = v[i] }
      } } }'
    for b in "${!bfile[@]}"; do [ -z "${changed[${bfile[$b]}]+x}" ] || echo "$b"; done
  } | sort -u
}

# mods_only <lib.rs>: status 0 when the file, now and at the base, holds nothing but `mod x;` lines,
# comments, lint levels and #[cfg(test)]. Such a lib.rs runs no code of its own: a module it adds or
# drops is a changed file, and so is each caller. The base counts too: code a change takes out of
# lib.rs (a re-export, an impl) can change what a caller that did not change runs. A file git
# cannot show is not one. Why: 22 of lib.rs's 46 commits in the week to 2026-12-22 changed only `mod`
# lines, and each picked 310 of 530 unit files (plan fleet-crate-fn-pick P2).
mods_only() {
  local old line='^[[:space:]]*((pub(\([a-z]+\))?[[:space:]]+)?mod[[:space:]]+[A-Za-z_][A-Za-z0-9_]*[[:space:]]*;[[:space:]]*(//.*)?|//.*|#!\[(warn|allow|deny|forbid)\([^]]*\)\]|#\[cfg\(test\)\])?$'
  old=$(git -C "$ROOT" show "$base:$1" 2>/dev/null) || return 1
  ! grep -qvE "$line" "$ROOT/$1" && ! grep -qvE "$line" <<<"$old"
}

# crate_refs <modules> <crate name> <files...>: those of the modules the files name as a path (`json::`) or in a use
# statement. A token is a whole identifier, so `foo_json::` does not name json. Only a path's first segment names a
# module, or the one after `crate::`, `self::`, `super::` or the crate's own name (a bin's `fleet::sessions::`): in
# `agent_core::forge::remote` forge is agent-core's module, not this crate's. A use statement counts when its path
# starts at one of those or at a module, so a sentence in a string ("sessions use the rest;") names nothing. A line
# that is only a comment is skipped (a trailing one is kept: cutting at `//` would clip a URL in a string). P18's
# `use agent_core::forge::...` and such a string made every fleet module change rebuild all six fronts.
crate_refs() {
  local mods=$1 own=$2 text u f
  shift 2
  [ "$#" -gt 0 ] || return 0
  text=$(cat "$@" 2>/dev/null | grep -vE '^[[:space:]]*//' || true)
  { grep -oE "(^|[^:A-Za-z0-9_])((crate|self|super|$own)::)*[A-Za-z0-9_]+::" <<<"$text" \
      | sed -E "s/^[^A-Za-z0-9_]//; s/^((crate|self|super|$own)::)*//; s/::\$//"
    while IFS= read -r u; do
      [[ "$u" =~ ^[^A-Za-z0-9_]*use[[:space:]]+(::)?([A-Za-z0-9_]+) ]] || continue
      f=${BASH_REMATCH[2]}
      case "$f" in crate | self | super | "$own") ;; *) grep -qxF "$f" <<<"$mods" || continue ;; esac
      grep -oE '[A-Za-z0-9_]+' <<<"$u"
    done < <(tr '\n' ' ' <<<"$text" | grep -oE '(^|[^A-Za-z0-9_])use[[:space:]][^;]*;')
  } | sort -u | grep -xFf <(printf '%s\n' "$mods") || true
}

# impl_edges <list>: for each impl in a top module whose self type and trait are both declared
# outside it, "<module> <declaring module>", or "<module> @root" when no top module declares
# either. The list has "<module> <file>" lines. A header that spans lines parses to no
# names, so it lands on the root: over-reading again, never under.
impl_edges() {
  awk 'BEGIN { n = split(ARGV[1], l, "\n"); ARGV[1] = ""; for (i = 1; i <= n; i++) if (split(l[i], lf, " ") == 2) { mod[lf[2]] = lf[1]; ARGV[ARGC++] = lf[2] } }
    { m = mod[FILENAME] }
    match($0, /^[ \t]*(pub(\([^)]*\))?[ \t]+)?(unsafe[ \t]+)?(struct|enum|union|type|trait)[ \t]+[A-Z][A-Za-z0-9_]*/) {
      w = substr($0, RSTART, RLENGTH); sub(/.*[ \t]/, "", w); decl[w] = decl[w] " " m; in_[m, w] = 1
    }
    /^[ \t]*(unsafe[ \t]+)?impl([ \t<]|$)/ { hdr[++n] = $0; hm[n] = m }
    function last(s) { sub(/<.*/, "", s); r = ""; while (match(s, /[A-Z][A-Za-z0-9_]*/)) { r = substr(s, RSTART, RLENGTH); s = substr(s, RSTART + RLENGTH) }; return r }
    END { for (i = 1; i <= n; i++) {
      h = hdr[i]; m = hm[i]; sub(/\{.*/, "", h); sub(/[ \t]where[ \t].*/, "", h); sub(/^[ \t]*(unsafe[ \t]+)?impl/, "", h)
      if (substr(h, 1, 1) == "<") { d = 0; for (j = 1; j <= length(h); j++) { c = substr(h, j, 1); if (c == "<") d++; else if (c == ">" && --d == 0) break }; h = substr(h, j + 1) }
      tr = ""; self = h; if (index(h, " for ")) { tr = substr(h, 1, index(h, " for ") - 1); self = substr(h, index(h, " for ") + 5) }
      sn = last(self); tn = last(tr)
      if ((sn != "" && in_[m, sn]) || (tn != "" && in_[m, tn])) continue
      split(decl[sn] decl[tn], ks, " "); f = 0
      for (k in ks) if (ks[k] != m) { print m, ks[k]; f = 1 }
      if (!f) print m, "@root"
    } }' "$@" | sort -u
}

[ -n "$base" ] || full "not a pull request"
# Seam: PICK_CHANGED (newline list of repo-relative paths) replaces the git read.
if [ -n "${PICK_CHANGED+x}" ]; then
  changed=$PICK_CHANGED
else
  # --no-renames: a moved file lists both paths, so the tests of the old one are picked too, and a
  # partial clone fetches no blobs to pair them (ar-5655).
  changed=$(git -C "$DIR" diff --no-renames --name-only "$base" HEAD) || full "git diff $base failed"
fi
[ -n "$changed" ] || full "no change against $base"

if [ "$tier" = rust ]; then
  # The rust gate's own files, not the bats harness: a helper change cannot reach a crate. The
  # cargo cache's action is one: only a full run restores and saves through all of it.
  harness='^(tests/(Makefile|pick\.sh|rust\.sh|rust-crates\.sh|rust-inputs\.txt|rust-toolchain|cargo-ci\.env)$|\.github/workflows/tests\.yml$|\.github/actions/(cargo-cache|notes-bin)/)'
  grep -qE "$harness" <<<"$changed" && full "the change touches the rust gate"
  # A crate's inputs: its own directory, plus its lines of rust-inputs.txt (files outside it that
  # its build or tests read; integ/tree_scans.bats checks the list against the sources).
  picked=$(
    while read -r c; do
      prefixes=$(printf '%s/\n' "$c"; sed -n "s#^${c}[[:space:]]\{1,\}\([^[:space:]#]*\).*#\1#p" "$DIR/rust-inputs.txt")
      while read -r f; do
        while read -r p; do
          case "$f" in "$p"*) echo "$c" && break 2 ;; esac
        done <<<"$prefixes"
      done <<<"$changed"
    done <<<"$all"
  )
  picked=$(dependents "$all" "$picked")
  echo "rust: picked $(grep -c . <<<"$picked" || true) of $(wc -l <<<"$all") crates for $(wc -l <<<"$changed") changed" >&2
  printf '%s\n' "$picked" | grep . || true
  exit 0
fi

# shellcheck source=../.local/lib/test-pick.sh
. "$DIR/../.local/lib/test-pick.sh"

# _test_pick_helpers <changed paths>: what a change to a file under tests/helpers outside the shared
# harness reaches, built once per list (agent_core::pick::state::helpers).
#   _TEST_PICK_HELPER_RE: a test's code that names a changed helper as `helpers/<path>` (`load '../helpers/panel'`,
#     `cp "$TESTS_DIR/helpers/stubs/gh"`), or names a helper whose code names one by its basename (hypr.bash runs
#     hypr-lua-dump.lua).
#   _TEST_PICK_STUB_RE: a changed stub's name (tests/helpers/stubs/<name>, which sandbox_stubs puts first on every
#     sandbox's PATH) or a helper function whose body names it, to any depth (ss_answer, ss_stub, schedules-sync):
#     a test whose code runs, stubs or names one.
#   _TEST_PICK_STUBS: the changed stubs' names, one a line.
#   _TEST_PICK_STUB_CALLERS: the tracked code outside tests/ that names a changed stub: a test that runs one runs
#     the stub, so the judge counts each as changed, a lib or entry as a change to the functions that
#     name it, and pick.sh hands the crate sources among them to fronts.
#   _TEST_PICK_HELPER_FULL: 1 when the shared harness names a changed helper other than a stub in its code, or
#     when agent-core does not run (not built, or older): every helper would read as empty and pick nothing.
# They are `agent-core pick helpers`' shell assignments, evaluated here; nothing is set when it fails.
_test_pick_helpers() {
  local s
  if s=$(pick_core helpers "$_TEST_PICK_REPO" "$TEST_PICK_HARNESS_RE" "$1"); then
    eval "$s"
  else
    _TEST_PICK_HELPER_RE='' _TEST_PICK_STUB_RE='' _TEST_PICK_STUBS='' _TEST_PICK_STUB_CALLERS='' _TEST_PICK_HELPER_FULL=1
  fi
}

# test_pick_files <changed>: the test files on stdin (repo paths, one a line) the change picks, one
# a line, judged in one call. One that does not run (agent-core not built, or older) prints them all:
# an over-read, never a pick of nothing.
test_pick_files() {
  local list out
  list=$(cat)
  [ -n "$list" ] || return 0
  if out=$(_test_pick_files "$1" <<<"$list"); then
    [ -z "$out" ] || printf '%s\n' "$out"
  else
    printf '%s\n' "$list"
  fi
}

# What every test loads (TEST_PICK_HARNESS_RE) and the picker. Any other file under tests/helpers picks the
# tests it reaches (_test_pick_helpers), and broad.txt is not here: its tier lines join every pick below.
# The picker's Rust half (agent-core pick, which uncomment.sh runs) is here too: CI picks with the
# pick base's build (the weights and picks jobs), so a change to it is not what picked its own run.
harness='^(tests/(bootstrap\.sh|cpus\.sh|pick\.sh|pick-trace\.sh)$|\.local/lib/(test-pick|crate-links|uncomment)\.sh$|\.local/src/agent-core/src/pick(\.rs$|/)|\.local/src/fleet/src/(core_cli/pick|ere)\.rs$|\.local/src/fleet/src/test_pick/)'
grep -qE "$harness|$TEST_PICK_HARNESS_RE" <<<"$changed" && full "the change touches the test harness"
# An agent-core that is not built or predates `pick files` (P214) judges no test, so test_pick_files
# would hand back every file unread: name that here, once. pick_core's own stderr says which, and how
# to build it.
pick_core files "$_TEST_PICK_REPO" "" 0 0 x x x </dev/null || full "the picker's agent-core ($_UNCOMMENT_CORE) cannot judge a test (pick files)"
_test_pick_helpers "$changed"
[ -z "$_TEST_PICK_HELPER_FULL" ] || full "the change touches a helper the test harness runs"

# shard.sh and tests.yml, the two harness files the fast tiers (unit, integ) take without running the
# whole tier (plan ar-7175 P4: 39 of 398 main commits in 48 h touched the harness and ran all 31
# shards; tests.yml 21, shard.sh 7). shard.sh picks the tests that name it (unit/shard*.bats). tests.yml
# runs the whole tier only when the change reaches what runs or sizes the tier. pick.sh and
# test-pick.sh stay in the harness: a picker that drops tests picks nothing to show it did, and a
# replay of past commits through the new picker could not tell (code review of #4352). The ui and
# notes tiers keep the whole tier for all of them.
workflow=.github/workflows/tests.yml
if [ "$tier" = unit ] || [ "$tier" = integ ]; then
  # A tests.yml change reaches the tier only through the weights, image and fast jobs or what sits
  # outside every job (its triggers, env, defaults); the jobs that run the other tiers and the
  # lint cannot change what a unit or integ file does. A diff that cannot be read counts as reaching,
  # and so does a change list given by PICK_CHANGED without its diff (the Makefile's local gate,
  # which lists uncommitted files that no committed diff shows).
  if grep -qxF "$workflow" <<<"$changed"; then
    if [ -n "${PICK_CHANGED+x}" ] && [ -z "${PICK_WORKFLOW_DIFF+x}" ] || workflow_reaches_tier; then
      full "the change touches the jobs that run the fast tier"
    fi
  fi
else
  grep -qE '^(tests/shard\.sh|\.github/workflows/tests\.yml)$' <<<"$changed" && full "the change touches the test harness"
fi

if [ "$tier" = notes ] || [ "$tier" = ui ]; then
  # The image the job builds and runs in, and the actions that load it.
  grep -qE '^(tests/(docker\.sh|Dockerfile)|\.github/actions/(test-image|bats-vendor)/)' <<<"$changed" && full "the change touches the test image"
fi
if [ "$tier" = ui ]; then
  grep -qE '^tests/ui/[^/]*\.bash' <<<"$changed" && full "the change touches the ui suite setup"
fi
if [ "$tier" = notes ] || [ "$tier" = ui ]; then
  # The binary the job builds: notes-cli for notes, agent-panel for ui, each with every crate and
  # input it builds from (the rust pick's own closure over rust-inputs.txt and path dependencies).
  crate=.local/src/notes-cli bin=notes
  [ "$tier" = notes ] || crate=.local/src/agent-panel bin=agent-panel
  crates=$(PICK_CHANGED=$changed "$DIR/pick.sh" rust "$base" 2>/dev/null) || full "the rust pick failed"
  grep -qxF "$crate" <<<"$crates" && full "the change can reach the $bin binary"
fi

given=$(wc -l <<<"$changed")
# A changed stub's callers (_test_pick_helpers) include crate sources whose binaries run it.
rebuilt=$(fronts "$(printf '%s\n%s\n' "$changed" "$_TEST_PICK_STUB_CALLERS" | grep . | sort -u)")
if [ -n "$rebuilt" ]; then
  echo "$tier: the change rebuilds $(paste -sd' ' <<<"$rebuilt"), so the tests that run them count" >&2
  changed=$(printf '%s\n%s\n' "$changed" "$rebuilt" | sort -u)
fi

# shellcheck source=pick-trace.sh
[ -z "${PICK_FN_MAP:-}" ] || . "$DIR/pick-trace.sh"
# The base lets the picker read a changed lib's diff, so a sourcer joins only when it calls a
# function the change touched (`agent-core pick touched`).
TEST_PICK_BASE=$base
# With the function trace map of a full run (PICK_FN_MAP, tests.yml's weights job), a change to a fast
# fleet tool's bash picks the tests whose run called a function it reaches, and the read above judges
# the rest of the change; a test the map cannot speak for is judged against the whole change. A
# map that cannot speak for the change leaves all of it to the read (test_pick_trace says why).
trace= since=
if [ -n "${PICK_FN_MAP:-}" ] && [ -n "$base" ] && { [ "$tier" = unit ] || [ "$tier" = integ ]; }; then
  test_pick_trace "$changed" "$PICK_FN_MAP"
  if [ -z "$_TEST_PICK_TRACE_WHY" ]; then
    trace=1
    # A file outside the scope that changed since the map and names what the change reaches may now call
    # it where the trace saw no call, so a test that runs one is judged by the read, as a stale one is;
    # its change is read from the map's commit.
    if [ -n "$_TEST_PICK_TRACE_SINCE" ]; then
      echo "$tier: changed since the function trace map and naming what the change reaches: $(paste -sd' ' <<<"$_TEST_PICK_TRACE_SINCE"); the tests that run them are judged by the read" >&2
      since=$(printf 'tests/%s\n' $all | TEST_PICK_BASE=$_TEST_PICK_TRACE_SHA test_pick_files "$_TEST_PICK_TRACE_SINCE" | sed 's#^tests/##')
    fi
  elif [ "$_TEST_PICK_TRACE_WHY" != "no traced file changed" ]; then
    echo "$tier: the function trace map cannot speak for this change ($_TEST_PICK_TRACE_WHY), so the read judges it" >&2
  fi
fi
picked=$(
  cd "$DIR"
  if [ -n "$trace" ]; then
    # A test that names a changed file reads it as text or sources it, which no trace shows: its own
    # code or a helper beside it (a .bash file it may load), comments left out.
    named_dirs=
    for d in $(printf '%s\n' $all | sed 's#/[^/]*$##' | sort -u); do
      # The text is read whole before grep: grep -q stops at its first match, and under pipefail the
      # writer's SIGPIPE would fail the pipe and drop the test (code-review).
      ! compgen -G "$d/*.bash" >/dev/null || ! grep -qE "$_TEST_PICK_TRACE_NAMED" <<<"$(cat "$d"/*.bash | uncomment)" || named_dirs+=$d$'\n'
    done
    rest= reread=
    for t in $all; do
      # A test that runs a file changed since the map keeps what the map says of it, and the read may add it.
      if grep -qxF "$t" <<<"$_TEST_PICK_TRACE_STALE"; then reread+=$t$'\n' && continue; fi
      grep -qxF "$t" <<<"$since" && reread+=$t$'\n'
      if grep -qxF "$t" <<<"$_TEST_PICK_TRACE_HIT" || grep -qxF "${t%/*}" <<<"$named_dirs" || grep -qE "$_TEST_PICK_TRACE_NAMED" <<<"$(uncomment <"$t")"; then
        echo "$t"
      else
        rest+=$t$'\n'
      fi
    done
    # The rest of the change judges the tests the trace did not pick, and the whole change the ones it cannot speak for.
    if [ -n "$_TEST_PICK_TRACE_REST" ] && [ -n "$rest" ]; then printf 'tests/%s\n' $rest | test_pick_files "$_TEST_PICK_TRACE_REST" | sed 's#^tests/##'; fi
    if [ -n "$reread" ]; then printf 'tests/%s\n' $reread | test_pick_files "$changed" | sed 's#^tests/##'; fi
  else
    printf 'tests/%s\n' $all | test_pick_files "$changed" | sed 's#^tests/##'
  fi
  sed -n "s#^\($tier/[^[:space:]#]*\.bats\).*#\1#p" broad.txt
)
if [ -n "$trace" ]; then
  echo "$tier: the function trace map ($(sed -n '1s/^# fn-trace //p' "$PICK_FN_MAP" | cut -c1-12)) speaks for the change to $(grep -c . <<<"$_TEST_PICK_TRACE_COVERED") traced files: $(grep -cxFf <(printf '%s\n' $all) <<<"$_TEST_PICK_TRACE_HIT" || true) of the tier's files ran a function it reaches; $(grep -cxFf <(printf '%s\n' $all) <<<"$_TEST_PICK_TRACE_STALE" || true) of the tier's files changed since the trace or were not traced, judged by the read; $(grep -cxFf <(printf '%s\n' $all) <<<"$since" || true) run a file changed since it, judged by the read too" >&2
fi
picked=$(sort -u <<<"$picked" | grep . || true)
if [ "$tier" = notes ]; then scope="any pick runs the whole job, $tests tests"; else scope="the tier has $tests tests"; fi
echo "$tier: picked $(grep -c . <<<"$picked" || true) of $(wc -l <<<"$all") files for $given changed; $scope" >&2
printf '%s\n' "$picked" | grep . || true
