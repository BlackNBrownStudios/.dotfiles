#!/usr/bin/env bash
# pr-merge-base.sh - merge a pull request's base branch into its checkout, so a check reads the tree that lands.
#
#   pr-merge-base.sh <checkout> <base branch>
#                                   fetches the base from the checkout's origin with the history a merge base
#                                   needs (unshallowing a shallow checkout; a partial clone keeps its filter, so
#                                   only commits and trees come, ~3 MB for the private overlay's main), then merges
#                                   it into HEAD with no edit. A conflict aborts the merge, prints one ::error::
#                                   line and exits 1, as the landing would fail. $GIT_TOKEN, when set, goes to every
#                                   git call (the merge's lazy blob fetches included) as the basic auth header
#                                   actions/checkout writes, so a checkout with persist-credentials: false keeps none on disk.
#
# Why: GitHub checks a pull request out at refs/pull/N/merge, the head merged with its base; Forgejo has no such
# ref and checks out refs/pull/N/head. queue-doc.yml reads the private overlay's head against public main, so a
# private PR cut before a split's private half landed stayed red after private main matched public main: settings
# registry cases 4, 13 and 14 on every private PR from #565 on, DISPATCH_PROJECT_SHARE_H gone from public main
# (#6300) but still in the PR heads that predate private #573 (ar-10552).
set -euo pipefail

[ $# -eq 2 ] || { echo "usage: pr-merge-base.sh <checkout> <base branch>" >&2; exit 2; }
dir=$1 base=$2

auth=()
if [ -n "${GIT_TOKEN:-}" ]; then
  auth=(-c "http.extraheader=AUTHORIZATION: basic $(printf 'x-access-token:%s' "$GIT_TOKEN" | base64 | tr -d '\n')")
fi
git=(git -C "$dir" "${auth[@]}")

deepen=()
[ "$("${git[@]}" rev-parse --is-shallow-repository)" = true ] && deepen=(--unshallow)
"${git[@]}" fetch --no-tags --quiet "${deepen[@]}" origin "+refs/heads/$base:refs/remotes/origin/$base"

if ! "${git[@]}" -c user.name=pr-merge-base -c user.email=pr-merge-base@localhost merge --no-edit --quiet "refs/remotes/origin/$base"; then
  "${git[@]}" merge --abort 2>/dev/null || true
  echo "::error::the pull request conflicts with $base: merge $base into it and push"
  exit 1
fi
echo "checked out $("${git[@]}" rev-parse --short HEAD): the head merged with $base at $("${git[@]}" rev-parse --short "refs/remotes/origin/$base")"
