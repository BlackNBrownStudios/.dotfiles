# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# ci-bins.sh - the deploy build CI made of a commit, put where a local build would leave it, so a deploy compiles
# nothing. main-bins.yml builds every tool a deploy installs, at the release profile, while the merge queue tests the
# commit, and uploads them as deploy-bin-<deploy_key>. Why: on 2026-12-30 each merge had the workstation compile what CI
# compiles, 8 CPUs at a time, over dispatch's load line, so no session started. Never tests.yml's fleet-bin: that one is
# built at opt-level 0 for the tests (tests/cargo-ci.env).
# It uses dotfiles-autopull's globals (REPOS, BUILD_DIR, BUILD_TREE), crate-links.sh and origin-repo.sh, so only that script sources it.

CI_BINS_WHY=''  # why the last ci_build failed
CI_BINS_DIR=''  # where the last ci_build left it
CI_BINS_MISS='' # the key this pass found no build of, so its other staged crates do not ask again

# ci_build <rev> -> 0 with CI_BINS_DIR the kept copy of CI's deploy build of <rev>, fetched when there is none; else 1, and
# CI_BINS_WHY. Kept in $BUILD_DIR/ci/<key>, for the after round and each later <rev> with the same Rust; the touch marks it
# used, so a fetch beside this one prunes another.
ci_build() {
  local key
  # By <rev>'s own rules, as CI named it: by this checkout's, a merge that changes them would never be found here, so a
  # machine that waits for CI's build would never move onto the new ones. They are main's, which the pass is about to run.
  # shellcheck disable=SC1090
  key=$(. <(git -C "${REPOS[0]}" show "$1:.local/lib/crate-links.sh" 2>/dev/null) && deploy_key "${REPOS[0]}" "$1") || { CI_BINS_WHY="${1:0:8} lists no Rust inputs"; return 1; }
  CI_BINS_DIR="$BUILD_DIR/ci/$key"
  [ "$key" != "$CI_BINS_MISS" ] || return 1
  [ -d "$CI_BINS_DIR" ] || ci_fetch "$key" "$1" || { CI_BINS_MISS=$key; return 1; }
  touch "$CI_BINS_DIR"
}

# ci_has <bin>... -> 0 when the build ci_build left holds each <bin> and each finds its libraries here; else 1, and
# CI_BINS_WHY names the first miss: a library to install (`libssl.so.3 => not found`), or a C library older than the
# build's (`GLIBC_2.99' not found`). Only these: a server lacks what a desktop's agent-panel loads. Asked anew by each
# pass, so installing what is missing is enough.
ci_has() {
  local b miss
  for b in "$@"; do
    [ -f "$CI_BINS_DIR/$b" ] || { CI_BINS_WHY="CI's build has no $b"; return 1; }
  done
  [ $# -gt 0 ] && miss=$(grep -om1 -E "[^ \`]+ (=> )?not found" <<<"$(ldd "${@/#/$CI_BINS_DIR/}" 2>&1)") || return 0
  CI_BINS_WHY="CI's build does not load on this machine: $miss"
  return 1
}

# ci_gh_held -> the epoch second the rate limit gh named ends and the reason, while that time is ahead; else fails.
ci_gh_held() {
  local until='' why=''
  read -r until why 2>/dev/null <"$BUILD_DIR/ci-gh-held"
  [[ "$until" =~ ^[0-9]+$ ]] && [ "$(date +%s)" -lt "$until" ] && echo "$until $why"
}

# ci_gh <command>... -> the command's status, with its output in CI_GH_OUT, and on a failure CI_GH_WHY: its exit and the
# line gh gave as the reason. Every GitHub read here goes through it. When gh names the time its rate limit ends, no pass
# asks again before then: $BUILD_DIR/ci-gh-held keeps that time and the reason, and ci_gh fails with them, exit 75. Why: a
# limit read only as "exit 75", and each pass asked again inside the back-off (1009 log lines in a day, ar-13249).
CI_GH_OUT=''
CI_GH_WHY=''
ci_gh() {
  local held="$BUILD_DIR/ci-gh-held" until='' why='' err now rc=0 clock='(spent|backing off) until ([0-9]{2}:[0-9]{2}(:[0-9]{2})?)'
  CI_GH_OUT='' CI_GH_WHY=''
  if why=$(ci_gh_held); then
    CI_GH_WHY=${why#* }
    return 75
  fi
  now=$(date +%s)
  mkdir -p "$BUILD_DIR" && err=$(mktemp "$BUILD_DIR/ci-gh-err.XXXXXX") || { CI_GH_WHY="$BUILD_DIR cannot be written"; return 1; }
  CI_GH_OUT=$("$@" 2>"$err") || rc=$?
  if [ "$rc" != 0 ]; then
    # the line that names the time, else one that names a limit, else the first
    why=$(grep -m1 -E "$clock" "$err" || grep -m1 -iE 'rate limit|HTTP 429' "$err" || grep -m1 . "$err")
    why=${why#gh: } why=${why%%;*}
    CI_GH_WHY="exit $rc${why:+: $why}"
    if [[ "$why" =~ $clock ]] && until=$(ci_clock "${BASH_REMATCH[2]}" "$now") && [ "$until" -gt "$now" ]; then
      printf '%s %s\n' "$until" "$CI_GH_WHY" >"$err" && mv -f "$err" "$held"
    fi
  fi
  rm -f "$err"
  return "$rc"
}

# ci_clock <HH:MM[:SS]> <now> -> the epoch second of that local time nearest <now>, since gh names no day. A time with no
# seconds is the end of its minute: gh cut them off. Fails where date has no -d (macOS), so nothing is held there.
ci_clock() {
  local t
  t=$(date -d "$(date -d "@$2" +%F 2>/dev/null) $1" +%s 2>/dev/null) || return 1
  [[ "$1" == *:*:* ]] || t=$((t + 60))
  if [ $((t - $2)) -gt 43200 ]; then t=$((t - 86400)); elif [ $(($2 - t)) -gt 43200 ]; then t=$((t + 86400)); fi
  echo "$t"
}

# ci_fetch <key> <rev> -> 0 with CI's build of <key> in CI_BINS_DIR. The run's commit must be <rev> or behind it: a queue
# run of a pull request that was thrown out ran that request's own workflow.
ci_fetch() {
  local slug id sha run=''
  slug=$(origin_repo "${REPOS[0]}") && [ -n "$slug" ] || { CI_BINS_WHY='the checkout has no GitHub origin'; return 1; }
  ci_gh deploy_runs "$slug" "$1" || { CI_BINS_WHY="gh could not list CI's builds, $CI_GH_WHY"; return 1; }
  while read -r id sha; do
    [ -z "$run" ] && git -C "${REPOS[0]}" merge-base --is-ancestor "$sha" "$2" 2>/dev/null && run=$id
  done <<<"$CI_GH_OUT"
  [ -n "$run" ] || { CI_BINS_WHY='CI has no build of it yet'; return 1; }
  mkdir -p "$BUILD_DIR/ci"
  # The pass and the after round hold locks of their own, so both can be here. No flock (macOS): CI builds nothing for it.
  # The wait outlasts the holder's download, which its own timeout ends.
  {
    if command -v flock >/dev/null 2>&1 && ! flock -w 330 8; then
      CI_BINS_WHY="another download of CI's build did not end"
      return 1
    fi
    [ -d "$CI_BINS_DIR" ] || ci_download "$slug" "$run" "deploy-bin-$1"
  } 8>"$BUILD_DIR/ci.lock"
}

# ci_download <owner/repo> <run id> <artifact> -> ci_fetch's download, under its lock: the artifact in CI_BINS_DIR, and
# only the build used last kept beside it. A `.new` found here is what a killed download left,
# gh's zip included: gh writes it to TMPDIR and a kill leaves it there. In /tmp, 29 timed-out downloads filled ctl-hel1's
# 1.5G tmpfs, and then none could finish (2027-01-01, ar-13492).
ci_download() {
  local new="$CI_BINS_DIR.new" old
  rm -rf "$BUILD_DIR/ci"/*.new && mkdir -p "$new"
  # A stalled download holds the pass lock. measured: 80 s for 157 MB on the workstation, 2026-12-30.
  if ! TMPDIR="$new" ci_gh timeout 300 gh run download "$2" -R "$1" -n "$3" -D "$new"; then
    rm -rf "$new"
    CI_BINS_WHY="run $2's build did not download, $CI_GH_WHY"
    return 1
  fi
  chmod +x "$new"/* && mv -T "$new" "$CI_BINS_DIR" || { rm -rf "$new"; CI_BINS_WHY="run $2's build could not be kept"; return 1; }
  touch "$CI_BINS_DIR"
  # shellcheck disable=SC2012 # the names are hashes
  ls -1dt "$BUILD_DIR/ci"/* | tail -n +3 | while IFS= read -r old; do rm -rf "$old"; done
}

# built_key <dir> <target dir> -> the file build_crate (dotfiles-autopull) stamps the last build of <dir> in: one per member or crate, since
# members share a target dir, so dropping one (ci_bins) leaves the others' builds current.
built_key() { printf '%s/built-key.%s\n' "$2" "${1##*/}"; }

# ci_bins <rev> <dir> <stamp> <bin>... -> 0 with each <bin> of CI's deploy build of <rev> in <dir>, and <stamp> (built_key
# of the crate they are) gone; else 1, and CI_BINS_WHY.
ci_bins() {
  local into=$2 stamp=$3 b
  ci_build "$1" || return 1
  shift 3
  ci_has "$@" || return 1
  # cargo's stamp says these files are its own build of another key (build_crate): with CI's in their place it is not.
  # Only this crate's: another member's in the shared target dir still names what cargo built there.
  mkdir -p "$into" && rm -f "$stamp" || { CI_BINS_WHY="$into cannot be written"; return 1; }
  for b in "$@"; do
    install -m 755 "$CI_BINS_DIR/$b" "$into/$b" || { CI_BINS_WHY="$b could not be copied"; return 1; }
  done
}

# ci_or_kept staged|after -> true when build_at is done with its crate (its locals rev, rel, crate, member and bins): CI's build of
# it is in place, or the binary on disk stays, since this machine compiles nothing or CI is still building <rev>
# (ci_running) and the crate is a workspace member (CI never builds a hand-made one). False: cargo builds it.
# shellcheck disable=SC2154 # build_at's locals
ci_or_kept() {
  local b new=''
  # An after crate builds minutes after the one before it, so a miss that one found is stale: razer-laptop's round of
  # 4c746910 missed at 15:29, CI's build landed at 15:34, and the round still compiled hub at 15:35 (2026-12-30, ar-12463).
  [ "$1" != after ] || CI_BINS_MISS=''
  # shellcheck disable=SC2086 # bins is a list of names
  if ci_bins "$rev" "$BUILD_TREE/target/$rel/release" "$(built_key "$BUILD_TREE/src/${member:-$rel}" "$BUILD_TREE/target/$rel")" $bins; then
    # The stamp a cargo success leaves (build_crate): these files are the build at this key, so a served crate CI put in
    # place reads current (served_preempt) and cargo does not build it again.
    printf '%s\n' "$key $bins" >"$(built_key "$BUILD_TREE/src/${member:-$rel}" "$BUILD_TREE/target/$rel")"
    for b in $bins; do new+="$crate/target/release/$b"$'\n' CI_TOOK+=" $b "; done
    [ "$1" != after ] || after_installed "$new"
    BUILT+=$new
  elif ! compiles_here; then
    announce "~: $bins not updated to ${rev:0:8}, the binary on disk stays: $CI_BINS_WHY, and this machine compiles nothing"
  elif [ -n "$member" ] && ci_running "$rev"; then
    ci_wake "$rev" || :
    announce "~: $bins not updated to ${rev:0:8} yet, the binary on disk stays: $CI_BINS_WHY, so the pass ci_wake requests when it ends installs it"
  else
    log "~: cargo builds $bins at ${rev:0:8}: $CI_BINS_WHY"
    return 1
  fi
}

# ci_running <rev> -> 0, CI_BINS_WHY naming the run, when ci_build found no build of <rev> and CI is making it: an open
# main-bins.yml run of main or its merge queue of <rev> itself (every push to main starts one). Only where CI builds for
# this machine (ci_serves). Why: a host that compiles ran cargo, 8 CPUs for minutes, on a merge whose build CI was about
# to publish (ar-12559). Asked of gh once a <rev> a pass, so the build and the hold (ci_waits) agree.
CI_RUN_REV='' # the <rev> ci_running last asked about
CI_RUN=''     # its open run, or empty
ci_running() {
  local slug id sha
  [ ! -d "$CI_BINS_DIR" ] || return 1
  if [ "$1" != "$CI_RUN_REV" ]; then
    CI_RUN_REV=$1 CI_RUN=''
    ci_serves && slug=$(origin_repo "${REPOS[0]}") && [ -n "$slug" ] &&
      ci_gh timeout 60 gh api "repos/$slug/actions/workflows/main-bins.yml/runs?per_page=30" --jq '.workflow_runs[]
        | select(.status != "completed") | select(.head_repository.id == .repository.id)
        | select(.head_branch == "main" or (.head_branch | startswith("gh-readonly-queue/main/"))) | "\(.id) \(.head_sha)"' || return 1
    while read -r id sha; do
      [[ "$id" =~ ^[0-9]+$ ]] && [ "$sha" = "$1" ] && CI_RUN=$id
    done <<<"$CI_GH_OUT"
  fi
  [ -n "$CI_RUN" ] || return 1
  CI_BINS_WHY="CI's run $CI_RUN is still building it"
}

# ci_broke <name> <branch> <head> <up> ... -> stays' arguments: succeeds, saying so, when this pass's staged build of <up>
# failed ($BUILD_TREE/failed, which build_at writes) and a main-bins.yml run of <up> itself, on main or its merge queue,
# ended in failure with none of <up> open or a success (an open one is ci_running's): <up> builds nowhere, so the failure is the head's, not this host's, and
# the checkout stays on its old head until a head that builds. Only a workspace member's failure, and only where CI builds for this machine (ci_serves). Why:
# razer's staged build of 3e154e60 failed on the compile error #8013 fixed, the checkout moved anyway, and store-sync's
# new bash ran 19 minutes against the old agent-core, which lacked the merge drivers it called: git read each as a
# conflict and git-sync-notes failed (ar-13044).
ci_broke() {
  local broke slug run
  # only a workspace member's: CI never builds a hand-made crate, so its failure here says nothing of the head
  broke=$(awk -F'\t' -v r="$4" 'NR == FNR { if ($3 != "") m[$2] = 1; next } { s = $0; sub(/^[^ ]+ [^ ]+ /, "", s) } $0 ~ "^" r " " && s in m { print s }' \
    <(rust_crates "$4" staged) "$BUILD_TREE/failed" 2>/dev/null | paste -sd ' ' -)
  [ -n "$broke" ] && ci_serves && slug=$(origin_repo "${REPOS[0]}") && [ -n "$slug" ] || return 1
  ci_gh timeout 60 gh api "repos/$slug/actions/workflows/main-bins.yml/runs?head_sha=$4&per_page=30" --jq "[.workflow_runs[]
    | select(.head_sha == \"$4\") | select(.head_repository.id == .repository.id)
    | select(.head_branch == \"main\" or (.head_branch | startswith(\"gh-readonly-queue/main/\")))]
    | if any(.status != \"completed\" or .conclusion == \"success\") then empty else (map(select(.conclusion == \"failure\"))[0].id // empty) end" || return 1
  run=$CI_GH_OUT
  [[ "$run" =~ ^[0-9]+$ ]] || return 1
  announce "$1: ${4:0:8} does not build ($broke), here or on CI (CI's run $run failed to build it), so $2 stays at ${3:0:8} until a head that builds"
}

# ci_waits <name> <branch> <head> <up> ... -> stays' arguments: succeeds, saying so, when this machine compiles nothing, or
# CI is still building <up> (ci_running, so the pre-merge build ran no cargo), and CI's build of <up> is not here or lacks
# a staged tool, so the checkout stays on its old head: moved without it, that front refuses the new bash (exit 3). Only a
# workspace member's tools: CI never builds a hand-made one. Asked of the build itself, since stage_build builds nothing
# when local files are in the way. No count of passes gets past it; the pass ci_wake requests when CI's run ends asks
# again, as does the next landing's or shell's. First it asks ci_broke, whose hold the fix's landing ends. A machine that compiles records the hold in $CI_WAITED (this pass's pid),
# so attach_rust runs no cargo on the old head while CI builds the new one.
CI_WAITED="$CACHE_DIR/ci-waited"
ci_waits() {
  local bins wake=''
  ! ci_broke "$@" || return 0
  ! compiles_here || ci_serves || return 1
  bins=$(rust_crates "$4" staged | awk -F'\t' '$3 != "" { print $2 }')
  # shellcheck disable=SC2086 # bins is a list of names
  ! { ci_build "$4" && ci_has $bins; } || return 1
  if compiles_here; then
    ci_running "$4" || return 1
    echo "$$" >"$CI_WAITED" 2>/dev/null
  fi
  ! ci_wake "$4" || wake="; a pass runs when CI's run $CI_WAKE_RUN ends"
  announce "$1: $2 stays at ${3:0:8} until CI's build of ${4:0:8} can be installed ($CI_BINS_WHY)$wake"
}

# ci_wake <rev> -> 0 with CI_WAKE_RUN the run, when CI is still building <rev>: the open main-bins.yml run of main or
# its merge queue of <rev> itself, else the oldest of a commit behind it, has a detached waiter (dotfiles-autopull --ci-wake) that requests a
# pass once the run ends. Why: a held checkout moved only on the next landing's or shell's pass, so the day's last merge
# stayed undeployed (ar-12566). One waiter a run (it holds ci-wake-<run>.lock); a pass it requests that still holds
# starts the next open run's. The waiter holds bg.lock shared, as a --bg request does, so a caller can await it.
CI_WAKE_RUN=''
ci_wake() {
  local slug id sha run='' own=''
  can_detach && command -v flock >/dev/null 2>&1 || return 1
  slug=$(origin_repo "${REPOS[0]}") && [ -n "$slug" ] || return 1
  # newest first, so the last match is the oldest; <rev>'s own run wins, so an older stuck run does not hold it
  ci_gh timeout 60 gh api "repos/$slug/actions/workflows/main-bins.yml/runs?per_page=30" --jq '.workflow_runs[]
    | select(.status != "completed") | select(.head_repository.id == .repository.id)
    | select(.head_branch == "main" or (.head_branch | startswith("gh-readonly-queue/main/"))) | "\(.id) \(.head_sha)"' || return 1
  while read -r id sha; do
    [[ "$id" =~ ^[0-9]+$ ]] && git -C "${REPOS[0]}" merge-base --is-ancestor "$sha" "$1" 2>/dev/null && run=$id
    [ "$sha" != "$1" ] || [ -n "$own" ] || own=$id
  done <<<"$CI_GH_OUT"
  run=${own:-$run}
  [ -n "$run" ] && mkdir -p "$CACHE_DIR" || return 1
  # The waiter keeps only these two locks: fd 4, its run's, and fd 9, bg.lock. An open stdout would be the pass's
  # $(pull) pipe, which would then wait for the run.
  ( exec 4>>"$CACHE_DIR/ci-wake-$run.lock" 9>>"$CACHE_DIR/bg.lock" || exit 1
    flock -n 4 || exit 0 # a waiter is on this run already
    flock -s 9 || :
    for fd in /dev/fd/*; do fd=${fd##*/}; [ "$fd" -gt 2 ] && [ "$fd" != 4 ] && [ "$fd" != 9 ] && eval "exec $fd>&-"; done
    exec setsid -f bash "$AUTOPULL_SELF" --ci-wake "$run" "$slug" </dev/null >/dev/null 2>&1 ) 2>/dev/null || return 1
  CI_WAKE_RUN=$run
}

# ci_waited -> succeeds when this pass held the checkout for CI's open run (ci_waits on a machine that compiles).
ci_waited() { [ "$(cat "$CI_WAITED" 2>/dev/null)" = "$$" ]; }

# compiles_here -> false on a machine whose machine.env says DOTFILES_COMPILE=no: a pass there installs CI's binaries
# or keeps the ones on disk, and never runs cargo. A machine CI does not serve compiles whatever its machine.env says.
compiles_here() {
  ! ci_serves || [ ! -r "$MACHINE_ENV" ] || [ "$(. "$MACHINE_ENV" >/dev/null 2>&1; printf '%s' "${DOTFILES_COMPILE:-}")" != no ]
}

# ci_serves -> true when a pass here waits for CI's build: CI builds for an x86_64 Linux machine only, so any other would
# wait for good, and --build is the installer's own request to compile.
ci_serves() { [ -z "$BUILD_NAMES" ] && [ "$(uname -sm)" = 'Linux x86_64' ]; }
# Rust or bash: Bash: bootstrap, it installs the Rust tools themselves, on a host with none yet or with a broken one, so it cannot need one | carried by: stays | system: dispatch
