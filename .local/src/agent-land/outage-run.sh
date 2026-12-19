# shellcheck shell=bash
# Sent as text, never executed here (SC2148).
#
# outage-run.sh - agent-land --outage's run on a fleet worker (lib/outage.sh, outage_script, sends
# origin-repo.sh and this file as `bash -c`). Args: <owner>/<repo> <pr> <head sha> <base sha> <files>
# <checkouts...>; or --probe <owner>/<repo> <checkouts...>, which only says (exit 0) that this worker has
# such a checkout and its docker answers. It takes the checkout whose origin is that repo, fetches the PR head and the base,
# and builds in a detached worktree under ~/.cache/agent-land the merge commit CI tests (the base its
# first parent, so the secret scan reads what the PR adds); it then runs tests.yml's lint job (lint,
# secret scan) and its fast job's test-files on the picked files, and removes the worktree and refs on
# any exit. Exit 1: a red; 3: the run could not start (no checkout, a fetch, a conflict).
if [ "$1" = --probe ]; then
  probe=1 slug=$2
  shift 2
else
  probe=0 slug=$1 pr=$2 sha=$3 bsha=$4 files=$5
  shift 5
fi
clone=''
for d in "$@"; do
  [ "$(origin_repo "$d")" != "$slug" ] || { clone=$d && break; }
done
[ -n "$clone" ] || { echo "no checkout of $slug among: $*"; exit 3; }
[ "$probe" = 0 ] || exec docker info --format '{{.ServerVersion}}'
ref=refs/agent-land/outage-$pr dir=${XDG_CACHE_HOME:-$HOME/.cache}/agent-land/outage-$pr-${sha:0:12}
trap 'git -C "$clone" worktree remove --force "$dir" >/dev/null 2>&1; git -C "$clone" update-ref -d "$ref"; git -C "$clone" update-ref -d "$ref-base"' EXIT
out=$(repo_fetch "$clone" 0 origin "+refs/pull/$pr/head:$ref" "+$bsha:$ref-base") || { echo "git fetch of #$pr's head and base into $clone failed: $out"; exit 3; }
[ "$(git -C "$clone" rev-parse "$ref")" = "$sha" ] || { echo "#$pr's head on origin is not $sha"; exit 3; }
git -C "$clone" worktree add -q --detach "$dir" "$bsha" || exit 3
cd "$dir" || exit 3
git -c user.name=agent-land -c user.email=agent-land@localhost merge -q --no-ff --no-edit "$sha" || { echo "#$pr does not merge cleanly into its base ${bsha:0:12}"; exit 3; }
[ ! -d "$clone/tests/vendor" ] || cp -a "$clone/tests/vendor/." tests/vendor/
tests/bootstrap.sh >/dev/null || { echo "tests/bootstrap.sh failed"; exit 3; }
export TEST_IMAGE_KIND=lean
tests/docker.sh lint || exit 1
tests/docker.sh --run tests/secret-scan.sh || exit 1
if [ -n "$files" ]; then
  TEST_IMAGE_KIND=editors tests/docker.sh test-files FILES="$files" || exit 1
fi
# shellcheck disable=SC2086 # files: the picked paths, space-separated, none with a space
echo "outage-run: $(cd tests && cat $files /dev/null | grep -c '^@test') tests"
