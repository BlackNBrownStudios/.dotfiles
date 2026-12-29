# shellcheck shell=bash
# make_repo [dir] [branch]: a repo at <dir> ($SANDBOX/repo) with one commit on <branch> (main), pushed to a bare origin, so
# origin/<branch>, upstreams, fetch and push behave as on a real one. Exports ORIGIN and MAIN. The caller exports the git identity.
make_repo() {
  local branch="${2:-main}"
  ORIGIN="$SANDBOX/origin.git"
  MAIN="${1:-$SANDBOX/repo}"
  git init --quiet --bare -b "$branch" "$ORIGIN"
  git init --quiet -b "$branch" "$MAIN"
  printf 'seed\n' > "$MAIN/file.txt"
  git -C "$MAIN" add file.txt
  git -C "$MAIN" commit --quiet -m seed
  git -C "$MAIN" remote add origin "$ORIGIN"
  git -C "$MAIN" push --quiet -u origin "$branch"
  export ORIGIN MAIN
}
