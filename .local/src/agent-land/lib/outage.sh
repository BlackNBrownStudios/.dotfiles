# shellcheck shell=bash
# agent-land lib/outage.sh: --outage, the break-glass merge during a GitHub Actions incident: its gate (outage_gate), the pick's run on a fleet worker (outage_run), and the record a merge past the gate leaves (outage_record).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# outage_incident: GitHub's open incidents on an OUTAGE_COMPONENTS component, "<name> (<impact>)" joined
# by "; ", on stdout, empty when none is open; status 1 when provider-status read no ok or incident row
# for GitHub (unreachable, or no output). outage_wait and outage_gate read the page through it.
outage_incident() {
  local js
  js=$("${PROVIDER_STATUS_BIN:-provider-status}" --json GitHub 2>/dev/null) || true
  # bounded: the provider component names, a handful
  jq -er --argjson c "$OUTAGE_COMPONENTS" '.[0] | select(.state == "ok" or .state == "incident")
    | [.incidents[]? | select(any(.components[]?; IN($c[]))) | "\(.name) (\(.impact))"] | join("; ")' <<<"$js" 2>/dev/null
}

# gate: al-outage-land
# outage_gate: --outage merges past the required gate, so it runs only while GitHub cannot run the gate
# at all: an open incident on Actions or Webhooks, a ruleset this caller may bypass, a head with no
# check and no run that reached the remote OUTAGE_QUIET s ago or more, and a pick the worker can run in
# minutes. Each refusal names the normal landing, which outage_wait carries to recovery. In place of the
# catch-up, so a refused run pushes nothing; its fetch makes the base the pick and the run read GitHub's.
# That the caller is the human is checked with --admin's.
outage_gate() {
  local out
  [ -z "$fj" ] || fail outage "#$pr is on Forgejo; --outage stands in for GitHub Actions only"
  head_has_workflows || fail outage "the head has no workflow, so no GitHub check gates it and an outage holds nothing up: agent-land $pr without --outage"
  outage_inc=$(outage_incident) || fail outage "provider-status could not read GitHub's status page, so no outage is on record and the gate stands: agent-land $pr waits for the checks"
  [ -n "$outage_inc" ] || fail outage "provider-status names no open GitHub incident on Actions or Webhooks, so the gate stands: agent-land $pr waits for the checks"
  echo "outage: GitHub: $outage_inc"
  out=$(repo_fetch . 0 "$remote") || fail outage "git fetch $remote: $(lastline "$out")"
  outage_bypass
  outage_quiet
  outage_pick
}

# outage_bypass: every ruleset that requires checks on <base> lets this caller bypass it (gh's
# current_user_can_bypass: always or pull_requests_only); else the merge would be refused after the
# worker run. Adding the bypass actor is the human's `github-lock` action (capabilities.md).
outage_bypass() {
  local repo=${pr_ref%#*} rules ids id can
  rules=$(land_store gh --pr-ref "${pr_ref-}" -- api "repos/$repo/rules/branches/$base" 2>&1) || fail outage "reading $repo/$base's rules: $(lastline "$rules")"
  ids=$(jq -r 'if type == "array" then [.[] | select(.type == "required_status_checks") | .ruleset_id] | unique[] else error("") end' <<<"$rules" 2>/dev/null) ||
    fail outage "reading $repo/$base's rules: not a rule list: $(lastline "$rules")"
  for id in $ids; do
    can=$(land_store gh --pr-ref "${pr_ref-}" -- api "repos/$repo/rulesets/$id" --jq .current_user_can_bypass 2>&1) || fail outage "reading ruleset $id of $repo: $(lastline "$can")"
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
  gh_read rollup pr view "$pr" "${R[@]}" --json statusCheckRollup || fail outage "reading #$pr's checks: $(lastline "$gh_err")"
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
  local top pick mb t out err msg=''
  top=$(git rev-parse --show-toplevel 2>&1) || fail outage "git rev-parse --show-toplevel: $(lastline "$top")"
  pick=${AGENT_LAND_OUTAGE_PICK:-$top/tests/pick.sh}
  [ -x "$pick" ] || fail outage "$pick: this repo has no test pick, so no outage run can stand in for its CI"
  mb=$(git merge-base HEAD "$remote/$base" 2>&1) || fail outage "git merge-base HEAD $remote/$base: $(lastline "$mb")"
  err=$(scratch_mktemp) || fail outage "mktemp: no scratch for the test pick"
  outage_files=''
  for t in unit integ rust notes ui; do
    if ! out=$("$pick" "$t" "$mb" 2>"$err"); then
      msg="tests/pick.sh $t: $(lastline "$(cat "$err")")"
    elif [ "$t" != unit ] && [ "$t" != integ ]; then
      [ -z "$out" ] || msg="the change reaches the $t tier ($(paste -sd' ' <<<"$out" | cut -c1-120)), which an outage run does not take: agent-land $pr waits for Actions"
    elif grep -q '(full:' "$err"; then
      msg="tests/pick.sh picks a whole tier ($(grep -m1 '(full:' "$err")), too long for an outage run: agent-land $pr waits for Actions"
    else
      outage_files+=${out:+ ${out//$'\n'/ }}
    fi
    [ -z "$msg" ] || break
  done
  [ -z "$msg" ] || fail outage "$msg"
  outage_files=${outage_files# }
}

# outage_run: the lint and the picked files on the first fleet worker (AGENT_LAND_OUTAGE_WORKERS, else
# the roster's peers) whose docker answers and that has a checkout of the repo (outage-run.sh --probe), in
# the test image there, never on this machine (AGENTS.md, "Tests: CI is the gate"). The worker tests the
# PR head as GitHub serves it, merged into the base outage_gate fetched (outage_script); a base that moved
# during the run refuses, since GitHub would merge into another. Sets outage_worker and outage_tests; a
# red, a run past OUTAGE_RUN_TIMEOUT or a moved base stops at outage-run.
outage_run() {
  local w out rc=0 repos=() bsha script
  bsha=$(git rev-parse "$remote/$base" 2>&1) || fail outage "git rev-parse $remote/$base: $(lastline "$bsha")"
  # shellcheck source=../../../lib/fleet-hosts.sh
  . "$LAND_BIN/../lib/fleet-hosts.sh"
  # .local: the roster's workstation (its inventory connection is local), where no test suite runs
  fleet_hosts >/dev/null # once, into FLEET_HOSTS_JSON, which a $(...) below would not keep
  local workers=${AGENT_LAND_OUTAGE_WORKERS:-$(fleet_peer_rows | jq -r 'select(.local | not) | .name')}
  script=$(outage_script)
  for w in $workers; do
    mapfile -t repos < <(fleet_host "$w" | jq -r '.repos[]?')
    fleet_host_run "$w" bash -c "$script" outage-run --probe "${pr_ref%#*}" "${repos[@]}" >/dev/null 2>&1 && { outage_worker=$w; break; }
  done
  [ -n "$outage_worker" ] || fail outage-run "no fleet worker answered with docker and a checkout of ${pr_ref%#*} (${workers:-the roster lists none}), and the outage run never runs on this machine"
  echo "outage: on $outage_worker: the merge into ${bsha:0:12}, tests/docker.sh lint and secret-scan, then test-files for ${outage_files:-no picked file}"
  out=$(fleet_host_run "$outage_worker" timeout "$OUTAGE_RUN_TIMEOUT" bash -c "$script" outage-run "${pr_ref%#*}" "$pr" "$(git rev-parse HEAD)" "$bsha" "$outage_files" "${repos[@]}" 2>&1) || rc=$?
  [ "$rc" -eq 0 ] || {
    printf '%s\n' "$out" | tail -n 30 | sed 's/^/outage: /'
    fail outage-run "the run on $outage_worker exited $rc$([ "$rc" -ne 124 ] || echo ", past ${OUTAGE_RUN_TIMEOUT}s"), so nothing merged: fix the red, or agent-land $pr waits for Actions"
  }
  outage_tests=$(sed -n 's/^outage-run: \([0-9][0-9]*\) tests$/\1/p' <<<"$out" | tail -1)
  echo "outage: green on $outage_worker: lint and ${outage_tests:-?} tests"
  out=$(repo_fetch . 0 "$remote") || fail outage-run "git fetch $remote after the run: $(lastline "$out")"
  [ "$(git rev-parse "$remote/$base")" = "$bsha" ] ||
    fail outage-run "$remote/$base moved past ${bsha:0:12} during the run, so the merge it tested is not the one GitHub would make: agent-land $pr --outage again"
}

# outage_script: the run on the worker as bash -c text: origin-repo.sh (origin_repo picks the checkout)
# and outage-run.sh, whose header holds its args and steps.
outage_script() {
  local d
  d=$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")
  cat "$d/../../../lib/origin-repo.sh" "$d/../outage-run.sh"
}

# outage_note: just before the merge, the PR body gets "Outage-land: GitHub: <incident>, <worker>, <n>
# tests" in place of any an earlier try left (fleet-bench and day-log count them). The line is the record
# outage_record reads after the merge, a re-run on the merged PR included, so a body it cannot write
# merges nothing.
outage_note() {
  local body out
  outage_line="Outage-land: GitHub: $outage_inc, $outage_worker, ${outage_tests:-?} tests"
  body=$(pr_op pr-view body .body 2>&1) || fail outage-run "$api pr view: $(lastline "$body")"
  out=$(printf '%s\n\n%s\n' "$(grep -v '^Outage-land: ' <<<"$body")" "$outage_line" | pr_edit_body 2>&1) ||
    fail outage-run "the Outage-land line goes in the body before the merge, and the edit failed: $(lastline "$out")"
  echo "outage: $outage_line"
}

# outage_recall: a re-run on a merged PR reads the Outage-land line outage_note left into outage_line,
# so outage_record still queues the tests.yml run a failed record step left out.
outage_recall() {
  local body
  body=$(pr_op pr-view body .body 2>&1) ||
    { echo "outage: no Outage-land line read ($api pr view: $(lastline "$body")): if #$pr merged with --outage, re-run agent-land $pr to queue its tests.yml run" >&2; return 0; }
  outage_line=$(grep -m1 '^Outage-land: ' <<<"$body") || true
}

# outage_record: a merge with an Outage-land line (outage_line) had no CI judge it, so one item, held
# OUTAGE_RECHECK s, runs tests.yml on <base> once Actions is back, and a red there becomes a red item.
# merge_step_add says a failed add with the command to run by hand; the merge stands. Its kind is check, whose
# kinds.json exit is report, so a green run closed with no PR reads unrated, not no-pr (fleet src/queue/outcome.rs; ar-8942,
# as ar-8836 did for after-deploy items).
outage_record() {
  local slug at repo=${pr_ref%#*} project
  project=$(jq -r '.project // empty' <<<"$it")
  slug="outage-ci-$pr-${repo##*/}"
  # jq, not date -d, which BSD date (the mac-mini) lacks; local time, as agent-queue reads an at: tag (ar-9207)
  at=$(jq -nr --arg s "$OUTAGE_RECHECK" 'now + ($s | tonumber) | floor | strflocaltime("%Y-%m-%dT%H:%M")')
  merge_step_add outage "$slug" "at:$at" "tests.yml on $base once Actions is back (held to $at)" \
    "check(ci): run tests.yml on $base for $pr_ref, merged past the gate in a GitHub outage" \
    "$pr_ref merged at ${merged:0:12} by agent-land --outage ($outage_line). No CI has judged it. Once provider-status --json GitHub names no open incident on Actions or Webhooks, run gh workflow run tests.yml -R $repo --ref $base and wait on that run; a red there is a red item (fix-red). Still open: agent-queue set $slug tags=at:<an hour on> and stop."
}
