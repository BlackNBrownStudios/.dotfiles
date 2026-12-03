# shellcheck shell=bash
# agent-land lib/outage.sh: --outage, the break-glass merge during a GitHub Actions incident: its gate (outage_gate), the pick's run on a fleet worker (outage_run), and the record a merge past the gate leaves (outage_record).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# outage_incident: GitHub's open incidents on an OUTAGE_COMPONENTS component, "<name> (<impact>)" joined
# by "; ", on stdout, empty when none is open; status 1 when provider-status read no ok or incident row
# for GitHub (unreachable, or no output). outage_wait and outage_gate read the page through it.
outage_incident() {
  local js
  js=$("${PROVIDER_STATUS_BIN:-provider-status}" --json GitHub 2>/dev/null) || true
  jq -er --argjson c "$OUTAGE_COMPONENTS" '.[0] | select(.state == "ok" or .state == "incident")
    | [.incidents[]? | select(any(.components[]?; IN($c[]))) | "\(.name) (\(.impact))"] | join("; ")' <<<"$js" 2>/dev/null
}

# gate: al-outage-land
# outage_gate: --outage merges past the required gate, so it runs only while GitHub cannot run the gate
# at all: an open incident on Actions or Webhooks, a ruleset this caller may bypass, a head with no
# check and no run that reached the remote OUTAGE_QUIET s ago or more, and a pick the worker can run in
# minutes. Each refusal names the normal landing, which outage_wait carries to recovery. Before the
# catch-up, so a refused run pushes nothing. That the caller is the human is checked with --admin's.
outage_gate() {
  [ -z "$fj" ] || fail outage "#$pr is on Forgejo; --outage stands in for GitHub Actions only"
  outage_inc=$(outage_incident) || fail outage "provider-status could not read GitHub's status page, so no outage is on record and the gate stands: agent-land $pr waits for the checks"
  [ -n "$outage_inc" ] || fail outage "provider-status names no open GitHub incident on Actions or Webhooks, so the gate stands: agent-land $pr waits for the checks"
  echo "outage: GitHub: $outage_inc"
  outage_bypass
  outage_quiet
  outage_pick
}

# outage_bypass: every ruleset that requires checks on <base> lets this caller bypass it (gh's
# current_user_can_bypass: always or pull_requests_only); else the merge would be refused after the
# worker run. Adding the bypass actor is the human's `github-lock` action (capabilities.md).
outage_bypass() {
  local repo=${pr_ref%#*} rules id can
  rules=$(gh api "repos/$repo/rules/branches/$base" 2>&1) || fail outage "reading $repo/$base's rules: $(lastline "$rules")"
  for id in $(jq -r '[.[] | select(.type == "required_status_checks") | .ruleset_id] | unique[]' <<<"$rules" 2>/dev/null); do
    can=$(gh api "repos/$repo/rulesets/$id" --jq .current_user_can_bypass 2>&1) || fail outage "reading ruleset $id of $repo: $(lastline "$can")"
    case "$can" in
      always | pull_requests_only) ;;
      *) fail outage "ruleset $id of $repo requires checks on $base and reads current_user_can_bypass: ${can:-none} for this caller, so gh pr merge --admin would be refused: adding the repository admin role as a pull-request bypass actor is the human's github-lock action (capabilities.md); until then agent-land $pr waits for the checks" ;;
    esac
  done
}

# outage_quiet: the head lists no check and no open run, and this checkout first saw it on
# <remote>/<head branch> OUTAGE_QUIET s ago or more (the remote-tracking ref's reflog: a push, or a
# fetch after another clone's push, which only makes the count shorter). A head with a check is the
# gate's to judge; one pushed minutes ago may still get its run.
outage_quiet() {
  local rollup n since short
  short=$(git rev-parse --short HEAD)
  pr_rollup_read rollup || fail outage "reading #$pr's checks: $(lastline "$gh_err")"
  n=$(jq '.statusCheckRollup | length' <<<"$rollup" 2>/dev/null) || fail outage "reading #$pr's checks: not JSON: $(lastline "$rollup")"
  [ "$n" -eq 0 ] || fail outage "the head $short lists $n checks, so the gate judges it: agent-land $pr without --outage"
  head_open_runs n || fail outage "reading the head's runs: $(lastline "$gh_err")"
  [ "$n" -eq 0 ] || fail outage "$n runs are open on the head $short, so the gate judges it: agent-land $pr without --outage"
  since=$(git reflog --date=unix --format='%H %gd' "refs/remotes/$remote/$head_ref" 2>/dev/null |
    awk -v h="$(git rev-parse HEAD)" '$1 == h { t = $2 } END { if (t != "") { sub(/.*@[{]/, "", t); sub(/[}]$/, "", t); print t } }')
  [[ "$since" =~ ^[0-9]+$ ]] || fail outage "this checkout has no record of when $short reached $remote/$head_ref (git reflog), so its quiet time cannot be counted: git fetch $remote, then agent-land $pr --outage again in $((OUTAGE_QUIET / 60))m"
  since=$(($(date +%s) - since))
  [ "$since" -ge "$OUTAGE_QUIET" ] ||
    fail outage "$short reached $remote/$head_ref $((since / 60))m ago, and --outage needs $((OUTAGE_QUIET / 60))m with no checks: agent-land $pr waits out the outage and lands on recovery, or try --outage again later"
}

# outage_pick: the files tests/pick.sh picks for the PR's unit and integ tiers, into outage_files.
# A whole-tier pick refuses: a full local run took 1.5h and failed on host-only tests (lesson
# 2026-11-30). So does a change that reaches the rust, notes or ui tier, which need the bigger images
# and toolchains; those wait for Actions.
outage_pick() {
  local top pick mb t out err
  top=$(git rev-parse --show-toplevel 2>&1) || fail outage "git rev-parse --show-toplevel: $(lastline "$top")"
  pick=${AGENT_LAND_OUTAGE_PICK:-$top/tests/pick.sh}
  [ -x "$pick" ] || fail outage "$pick: this repo has no test pick, so no outage run can stand in for its CI"
  mb=$(git merge-base HEAD "$remote/$base" 2>&1) || fail outage "git merge-base HEAD $remote/$base: $(lastline "$mb")"
  err=$(mktemp)
  outage_files=''
  for t in unit integ rust notes ui; do
    out=$("$pick" "$t" "$mb" 2>"$err") || { t="$t: $(lastline "$(cat "$err")")"; rm -f "$err"; fail outage "tests/pick.sh $t"; }
    case "$t" in
      unit | integ)
        ! grep -q '(full:' "$err" || { t="$(grep -m1 '(full:' "$err")"; rm -f "$err"; fail outage "tests/pick.sh picks a whole tier ($t), too long for an outage run: agent-land $pr waits for Actions"; }
        outage_files+=${out:+$out$'\n'} ;;
      *) [ -z "$out" ] || { rm -f "$err"; fail outage "the change reaches the $t tier ($(paste -sd' ' <<<"$out" | cut -c1-120)), which an outage run does not take: agent-land $pr waits for Actions"; } ;;
    esac
  done
  rm -f "$err"
  outage_files=$(grep . <<<"$outage_files" | paste -sd' ' || true)
}

# outage_run: the lint and the picked files on the first fleet worker (AGENT_LAND_OUTAGE_WORKERS, else
# the roster's peers) whose docker answers, in the test image there, never on this machine (AGENTS.md,
# "Tests: CI is the gate"). The worker tests the PR head as GitHub serves it (outage_script). Sets
# outage_worker and outage_tests; a red, or a run past OUTAGE_RUN_TIMEOUT, stops at outage.
outage_run() {
  local w out rc=0 repos=() bsha
  bsha=$(git rev-parse "$remote/$base" 2>&1) || fail outage "git rev-parse $remote/$base: $(lastline "$bsha")"
  # shellcheck source=../../../lib/fleet-hosts.sh
  . "$LAND_BIN/../lib/fleet-hosts.sh"
  # .local: the roster's workstation (its inventory connection is local), where no test suite runs
  local workers=${AGENT_LAND_OUTAGE_WORKERS:-$(fleet_peer_rows | jq -r 'select(.local | not) | .name')}
  outage_worker=''
  for w in $workers; do
    fleet_host_run "$w" docker info --format '{{.ServerVersion}}' >/dev/null 2>&1 && { outage_worker=$w; break; }
  done
  [ -n "$outage_worker" ] || fail outage "no fleet worker answered with docker (${workers:-the roster lists none}), and the outage run never runs on this machine"
  mapfile -t repos < <(fleet_host "$outage_worker" | jq -r '.repos[]?')
  echo "outage: on $outage_worker: the merge into ${bsha:0:12}, tests/docker.sh lint and secret-scan, then test-files for ${outage_files:-no picked file}"
  out=$(fleet_host_run "$outage_worker" timeout "$OUTAGE_RUN_TIMEOUT" bash -c "$(outage_script)" outage-run "${pr_ref%#*}" "$pr" "$(git rev-parse HEAD)" "$bsha" "$outage_files" "${repos[@]}" 2>&1) || rc=$?
  [ "$rc" -eq 0 ] || {
    printf '%s\n' "$out" | tail -n 30 | sed 's/^/outage: /'
    fail outage "the run on $outage_worker exited $rc$([ "$rc" -ne 124 ] || echo ", past ${OUTAGE_RUN_TIMEOUT}s"), so nothing merged: fix the red, or agent-land $pr waits for Actions"
  }
  outage_tests=$(sed -n 's/^outage-run: \([0-9][0-9]*\) tests$/\1/p' <<<"$out" | tail -1)
  echo "outage: green on $outage_worker: lint and ${outage_tests:-?} tests"
}

# outage_script: the run on the worker, as bash -c text. Args: <owner>/<repo> <pr> <head sha> <base sha>
# <files> <checkouts...>. It takes the checkout whose origin is that repo, fetches the PR head and the
# base, and builds in a detached worktree under ~/.cache/agent-land the merge commit CI tests (the
# base its first parent, so the secret scan reads what the PR adds); it then runs tests.yml's lint job
# (lint, secret scan) and its fast job's test-files on the picked files, and removes the worktree and
# refs on any exit. Exit 3: the run could not start (no checkout, a fetch, a conflict).
outage_script() {
  cat <<'SCRIPT'
set -uo pipefail
slug=$1 pr=$2 sha=$3 bsha=$4 files=$5
shift 5
clone=''
for d in "$@"; do
  case "$(git -C "$d" remote get-url origin 2>/dev/null)" in *"$slug" | *"$slug.git" | *"$slug/") clone=$d && break ;; esac
done
[ -n "$clone" ] || { echo "no checkout of $slug among: $*"; exit 3; }
ref=refs/agent-land/outage-$pr dir=${XDG_CACHE_HOME:-$HOME/.cache}/agent-land/outage-$pr-${sha:0:12}
trap 'git -C "$clone" worktree remove --force "$dir" >/dev/null 2>&1; git -C "$clone" update-ref -d "$ref"; git -C "$clone" update-ref -d "$ref-base"' EXIT
git -C "$clone" fetch -q origin "+refs/pull/$pr/head:$ref" "+$bsha:$ref-base" || { echo "git fetch of #$pr's head and base into $clone failed"; exit 3; }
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
echo "outage-run: $(cd tests && cat $files /dev/null | grep -c '^@test') tests"
SCRIPT
}

# outage_record: after a merge past the gate, the PR body gets "Outage-land: <incident>, <worker>, <n>
# tests" (fleet-bench and day-log count them), and one item, held OUTAGE_RECHECK s, runs tests.yml on
# <base> once Actions is back, so CI still judges the change and a red becomes a red item. The merge
# stands: either step that fails is said, with what to run by hand.
outage_record() {
  local line body out rc=0 slug at repo=${pr_ref%#*} project
  line="Outage-land: GitHub: $outage_inc, $outage_worker, ${outage_tests:-?} tests"
  if body=$(pr_view body .body 2>&1) && out=$(printf '%s\n\n%s\n' "$body" "$line" | pr_edit_body 2>&1); then
    echo "outage: $line"
  else
    echo "outage: the PR body has no Outage-land line ($(lastline "${out:-$body}")): add \"$line\" to it by hand" >&2
  fi
  project=$(jq -r '.project // empty' <<<"$it")
  slug="outage-ci-$pr-${repo##*/}"
  at=$(date -d "+$OUTAGE_RECHECK seconds" +%Y-%m-%dT%H:%M)
  out=$(aq_retry add --project "$project" --priority high --from "item:$item" --slug "$slug" --tags "at:$at" \
    "ci($base): run tests.yml on $base for $pr_ref, merged past the gate in a GitHub outage"$'\n\n'"$pr_ref merged at ${merged:0:12} by agent-land --outage during GitHub: $outage_inc, on a run of lint and ${outage_tests:-?} picked tests on $outage_worker. No CI has judged it. Once provider-status --json GitHub names no open incident on Actions or Webhooks, run gh workflow run tests.yml -R $repo --ref $base and wait on that run; a red there is a red item (fix-red). Still open: agent-queue set $slug tags=at:<an hour on> and stop." 2>&1) || rc=$?
  case "$rc" in
    0) echo "outage: queued $slug, tests.yml on $base once Actions is back (held to $at)" ;;
    5) echo "outage: $slug filed on the $project board, the queue takes it from there" ;;
    4) echo "outage: $slug already ran" ;;
    *) if [[ "$out" == *"already in the queue"* ]]; then echo "outage: $slug already queued"
       else echo "outage: $slug not queued ($(lastline "$out")): gh workflow run tests.yml -R $repo --ref $base once Actions is back" >&2; fi ;;
  esac
}
