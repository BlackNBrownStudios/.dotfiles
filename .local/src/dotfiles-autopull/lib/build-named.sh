# shellcheck shell=bash
# Sourced, never executed (SC2148).
#
# build-named.sh - dotfiles-autopull --build: the installer's named builds at the public checkout's HEAD,
# in the trees and under the locks a pass builds in (hc-2333). It uses dotfiles-autopull's globals and
# functions (REPOS, BUILD_NAMES, attach_rust, after_build), so only that script sources it, after setting
# AUTOPULL_SELF to its own path for the --staged-round child.

# installer_tools -> "<name><TAB><its built binary path in the public checkout>" per tool the installer builds
# (its local_rust_tools, the list fleet-node ready reads).
installer_tools() {
  local f="${REPOS[0]}/.local/src/installation_scripts/base_functions.sh" entry name
  [ -r "$f" ] || return 0
  bash -c '. "$1" >/dev/null 2>&1; local_rust_tools' _ "$f" | while IFS= read -r entry; do
    name=${entry%%:*}
    printf '%s\t%s\n' "$name" "$(bin_path "${REPOS[0]}" "${entry#*:}" "$name")"
  done
}

# staged_round -> attach_rust for BUILD_NAMES on one pass's budget, as build_named runs it under the pass
# lock; returns 76 when the budget cut a build, which the next round resumes. Each round gets its own
# BUILD_SECS: with no flock it runs in build_named's shell, where attach_rust's deadline would carry over.
staged_round() {
  # shellcheck disable=SC2034 # attach_rust reads BUILD_DEADLINE (build_at)
  local CUT='' BUILD_DEADLINE=''
  rm -f "$BUILD_TREE/failed"
  attach_rust
  keep_failed
  [ -z "$CUT" ] || return 76
}

# keep_failed -> this round's failed builds ($BUILD_TREE/failed) appended to DOTFILES_AUTOPULL_FAILED_OUT, the
# file of the --build that started it, while the round still holds its lock: a pass's pass_start and the next
# after round delete the shared record, so build_named read it gone and linked an older binary (hc-2333 review).
keep_failed() {
  [ -z "${DOTFILES_AUTOPULL_FAILED_OUT:-}" ] || cat "$BUILD_TREE/failed" >>"$DOTFILES_AUTOPULL_FAILED_OUT" 2>/dev/null || :
}

# build_named <name>... -> what the builds of these tools at the public checkout's HEAD say: the staged
# crates under the pass lock, the others under the after lock, in the trees a pass builds in. It waits for
# each lock with no limit, since every holder's builds are bounded and an install that gave up would be
# stamped done with nothing built. A staged build the budget cuts lets the lock go before it resumes, so a
# landing waits no longer than behind a pass (--flight-secs); past HOLD_PASSES more rounds it returns 1.
# The installer compiled every tool in the checkout, a second build tree, so a fleet-node install repeated
# for 85 min what a pass had built an hour before (ctl-hel1 2026-12-22, hc-2333).
build_named() {
  local n rc failed
  BUILD_NAMES="$*"
  mkdir -p "$CACHE_DIR" 2>/dev/null
  export DOTFILES_AUTOPULL_FAILED_OUT="$CACHE_DIR/build-failed.$$"
  : >"$DOTFILES_AUTOPULL_FAILED_OUT"
  for ((n = 0; n <= HOLD_PASSES; n++)); do
    rc=0
    if command -v flock >/dev/null 2>&1; then
      DOTFILES_AUTOPULL_BUILD_NAMES="$BUILD_NAMES" flock -o "$CACHE_DIR/pass.lock" bash "${AUTOPULL_SELF:?set by dotfiles-autopull}" --staged-round || rc=$?
    else
      staged_round || rc=$?
    fi
    [ "$rc" -eq 76 ] || break
  done
  after_build
  failed=$(named_failed "$@")
  rm -f "$DOTFILES_AUTOPULL_FAILED_OUT"
  if [ "$rc" -ne 0 ]; then
    announce "~: the staged builds of $* did not end (exit $rc); rerun: dotfiles-autopull --build $*"
    return 1
  fi
  # A build that failed at HEAD leaves an older binary in place, which the installer must not take as built.
  [ -n "$failed" ] || return 0
  announce "~: ${failed% at *} failed to build at ${failed##* at }; the binary on disk is older"
  return 1
}

# named_failed <name>... -> "<name> ... at <short rev>" of the named tools whose build failed at HEAD in this
# --build's rounds (keep_failed), or nothing.
named_failed() {
  local rev out
  rev=$(git -C "${REPOS[0]}" rev-parse -q --verify 'HEAD^{commit}' 2>/dev/null) || return 0
  out=$(awk -v rev="$rev" -v names=" $* " '
    $1 == rev { for (i = 3; i <= NF; i++) if (index(names, " " $i " ") && !seen[$i]++) printf "%s ", $i }' "$DOTFILES_AUTOPULL_FAILED_OUT" 2>/dev/null)
  [ -z "$out" ] || printf "%s at %s" "${out% }" "${rev:0:8}"
}
# Rust or bash: Bash: glue, the installer's `--build` over autopull's own build rounds and locks, with no store | carried by: stays | system: dispatch
