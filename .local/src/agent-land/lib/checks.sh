# shellcheck shell=bash
# agent-land lib/checks.sh: The head and checks steps: own_head, waiting for required checks on GitHub or Forgejo (wait_checks, fj_wait_checks, reruns, newer runs, no-checks refusals, a GitHub outage's wait and re-trigger), the check policy, and catch_up of a branch behind its base.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# newer_runs <checks json>: how many runs on HEAD of a check's workflow have not completed, the newer
# run it gave way to; on a failed read, the read's output and status 1. A cancelled check's
# replacement can start before the cancel lands, so any open run of its workflow counts. A failed
# check counts only a run of its own event created or (re-)started after it completed, or with a higher
# run id than the run its link names, never the open run it failed in; a queued run's startedAt can be
# empty or zero, so createdAt counts too. The id: a body edit's re-run can open before the run it
# cancels fails its aggregate check, so it predates that red (train #3108, 2026-11-21 22:25 local, 06:25Z, ar-2940).
newer_runs() {
  local runs
  runs=$(land_store gh --pr-ref "${pr_ref-}" -- run list "${R[@]}" --commit "$(git rev-parse HEAD)" --json databaseId,status,conclusion,workflowName,event,createdAt,startedAt 2>&1) || { printf '%s' "$runs"; return 1; }
  jq -r --slurpfile c <(printf '%s\n' "$1") 'def run_id: ((.link // "") | capture("/actions/runs/(?<id>[0-9]+)") | .id | tonumber) // 0;
    [.[] | select(.status != "completed" and (.conclusion // "") == "") | . as $r
    | select($c[0] | any(.workflow == $r.workflowName and (.bucket != "fail" or
        (((.event // "") == "" or .event == $r.event) and (([$r.createdAt, $r.startedAt] | map(. // "") | max) > (.completedAt // "~")
          or (run_id > 0 and ($r.databaseId // 0) > run_id))))))] | length' <<<"$runs"
}

# rerun_pending <checks json>: whether a green watch waits, on an open run on HEAD whose jobs have
# no check yet: a re-run (attempt 2 or later) of a listed check's workflow, or a run of a workflow no
# check lists. `gh run rerun --failed` drops the failed jobs' checks until the re-run registers new
# ones, so a watch started seconds later lists only the passed jobs and exits green, and GitHub
# refuses the merge BLOCKED (dotfiles#3546, run 45643023619, 2026-11-25, ar-6084); a run held
# pending beside another workflow's green check is the same gap (#3709's shell tests behind its gate
# guard). A first attempt of a listed workflow (another event's run, one held by concurrency) and a
# run waiting on an environment's approval hold nothing, as before. Not read after a timed-out
# watch: a check left IN_PROGRESS keeps its run open (checks_by_conclusion). Status 0 after its
# wait (such a run, or a read that lost its connection), 1 when none is open; the
# CHECKS_WAIT_TIMEOUT cap bounds the waits.
rerun_pending() {
  local runs open
  head_runs_read runs || return 0
  ! rerun_stuck "$runs" || return 0
  open=$(jq -r --slurpfile c <(printf '%s\n' "$1") '[.[] | select(.status != "completed" and .status != "waiting" and (.conclusion // "") == "")
    | select((.attempt // 1) > 1 or (.workflowName as $w | $c[0] | any(.workflow == $w) | not))] | length' <<<"$runs" 2>/dev/null) &&
    [[ $open =~ ^[0-9]+$ ]] || fail checks "reading the runs on the head: not a run list: $(lastline "$runs")"
  [ "$open" -ne 0 ] || return 1
  echo "checks: green so far, but a run on the head has no check for its jobs yet (a re-run, or a workflow with none listed); waiting on it"
  sleep "$CHECKS_QUEUED_POLL"
}

# head_runs_read <var>: the runs on HEAD into <var>, with the fields rerun_pending, rerun_stuck and stale_workflow_run read.
# Status 1 after a read that lost its connection and its retry wait; any other failed read stops at checks.
head_runs_read() {
  gh_read "$1" run list "${R[@]}" --commit "$(git rev-parse HEAD)" --limit 100 --json databaseId,status,conclusion,workflowName,attempt,startedAt,createdAt && return 0
  net_error "$gh_err" || fail checks "reading the runs on the head: $(lastline "$gh_err")"
  net_retry "$gh_err"
  return 1
}

# rerun_stuck <runs json>: whether an open run on HEAD is a re-run GitHub took but never started: the run
# reads queued again with its startedAt moved to the request, yet no new attempt exists, so every job it
# lists is the old attempt's, done before the request. Meanwhile `gh pr checks` drops the failed jobs'
# checks and the run's job list reads all green: #4530's run 46930091495 sat that way at attempt 1 from
# 17:15 UTC for hours, and agent-land blamed a required check that "never registered" (2026-12-02,
# ar-7472). Status 0 after one poll's wait while the oldest such request is younger than
# RERUN_START_BUDGET; past it, it stops at checks naming the run, the wait and its failed jobs. Status 1
# when there is none; a job read that fails counts as none, so the caller's own wait goes on.
rerun_stuck() {
  local run jobs age id wf att failed what cap="$(start_cap)"
  IFS=$'\t' read -r age id wf att failed < <(while IFS= read -r run; do
    gh_read jobs run view "$(jq -r .databaseId <<<"$run")" "${R[@]}" --json jobs </dev/null || continue
    jq -r --slurpfile r <(printf '%s\n' "$run") '(.jobs // []) as $j
      | select(($j | length) > 0 and all($j[]; .status == "completed") and ($r[0].startedAt // "") > ([$j[].completedAt // ""] | max))
      | [((now - ($r[0].startedAt | fromdateiso8601)) | floor), $r[0].databaseId, $r[0].workflowName, ($r[0].attempt // 1),
         ([$j[] | select(.conclusion | IN("success", "skipped", "neutral") | not) | .name] | join(", "))] | @tsv' <<<"$jobs" 2>/dev/null || true
  done < <(jq -c '.[] | select((.status | IN("queued", "requested", "pending")) and (.databaseId // 0) > 0)' <<<"$1" 2>/dev/null) | sort -rn | awk 'NR == 1') || return 1
  what="the re-run of $wf run $id, asked for $(since "$age") ago"
  [ "$age" -lt "$RERUN_START_BUDGET" ] || fail checks "$what, never started: it is still attempt $att with no new job, past the $cap CI budget, so its failed jobs stand: ${failed:-none named}. gh run cancel $id${R[*]:+ ${R[*]}}, then gh run rerun $id${R[*]:+ ${R[*]}} --failed (or push), and re-run"
  echo "checks: not green: $what, has not started (still attempt $att, no new job); waiting up to $cap"
  sleep "$CHECKS_QUEUED_POLL"
}

# stale_workflow_run <runs json>: whether an open first-attempt run on HEAD has a job still queued past
# RERUN_START_BUDGET while <remote>/<base> changed that run's workflow, or a local workflow or action it
# calls (one level deep), after the run was created; then it merges the base up (catch_up), pushes, and
# cancels that run, so the new run reads the fixed file. A pull_request run reads its workflows from the
# merge ref of its push, so a job asking for a runner label no runner has never starts until the head is
# pushed again: #5113 fixed skill-lint.yml on main and every PR cut before it waited on skill lint through
# handoff after handoff (ar-8382). A queued job whose workflow the base has not touched holds nothing (a
# busy pool queues for tens of minutes), and a base edit to it that fixed nothing costs one push to the
# back of the pool, so this fires once per land (stale_done). A read that fails is named and
# counts as none: status 1, and the wait goes on as before.
stale_done=''
stale_workflow_run() {
  local run id wf made job age path called=() fix sha subj out repo="${pr_ref%#*}" cap="$(start_cap)"
  [[ $pr_ref == */*#* ]] && [ -z "$stale_done" ] || return 1
  while IFS= read -r run; do
    IFS=$'\t' read -r id wf made < <(jq -r '[.databaseId, (if (.workflowName // "") == "" then "-" else .workflowName end),
      (.createdAt | fromdateiso8601)] | @tsv' <<<"$run" 2>/dev/null) || continue
    gh_read out run view "$id" "${R[@]}" --json jobs </dev/null || { echo "checks: reading the jobs of $wf run $id for a stale workflow failed: $(lastline "$gh_err")"; continue; }
    # a queued job's startedAt can be empty or zero, so the run's createdAt stands in
    # bounded: a number, flag or timestamp
    IFS=$'\t' read -r age job < <(jq -r --argjson made "$made" '[(.jobs // [])[] | select(.status | IN("queued", "pending", "requested"))
      | [(now - (if (.startedAt // "") > "2000" then .startedAt | fromdateiso8601 else $made end) | floor), .name]]
      | sort_by(-.[0]) | .[0] // empty | @tsv' <<<"$out" 2>/dev/null) || continue
    [[ $age =~ ^[0-9]+$ ]] && [ "$age" -ge "$RERUN_START_BUDGET" ] || continue
    gh_read path api "repos/$repo/actions/runs/$id" --jq .path </dev/null || { echo "checks: reading the workflow file of $wf run $id failed: $(lastline "$gh_err")"; continue; }
    [[ $path == .github/* ]] || continue
    path=${path%%@*}
    # the wait may have outlived the land's own fetch, and the fix may be newer
    out=$(repo_fetch . 0 "$remote") || echo "checks: fetching $remote for a stale workflow failed: $(lastline "$out")"
    mapfile -t called < <(git show "$remote/$base:$path" 2>/dev/null | sed -nE "s#^[[:space:]-]*uses:[[:space:]]*['\"]?\./([^'\"[:space:]@]+).*#\1#p" | sort -u)
    fix=$(git log --format='%H %ct %s' "HEAD..$remote/$base" -- ${called[@]+"${called[@]}"} "$path" </dev/null 2>/dev/null | awk -v t="$made" '$2 > t {print; exit}')
    [ -n "$fix" ] || continue
    sha=${fix%% *} subj=${fix#* * } stale_done=$id
    echo "checks: $wf run $id on the head has had its job $job queued $(since "$age"), past the $cap CI budget, and $remote/$base changed $path${called[*]:+ or what it calls} after the run was created (${sha:0:10} $subj): merging $remote/$base up for a run on the fixed workflow"
    # The cancel waits for the push: a merge that conflicts or a push refused exits here, and the run stands.
    catch_up workflow || true
    out=$(land_store gh --pr-ref "${pr_ref-}" -- run cancel "$id" "${R[@]}" 2>&1) && out='cancelled it' || out="its cancel failed ($(lastline "$out"))"
    echo "checks: pushed the merge $(git rev-parse --short HEAD) of $remote/$base for $wf run $id, and $out"
    return 0
  done < <(jq -c --arg cut "$(($(date +%s) - RERUN_START_BUDGET))" '($cut | tonumber) as $cut | .[] | select(.status != "completed" and (.conclusion // "") == "" and (.attempt // 1) == 1
    and (.databaseId // 0) > 0 and ((.createdAt // "") | (try fromdateiso8601 catch now)) <= $cut)' <<<"$1" 2>/dev/null)
  return 1
}

# start_cap: RERUN_START_BUDGET as the stop lines read it, "9.5m" for 570.
start_cap() { echo "$((RERUN_START_BUDGET / 60)).$((RERUN_START_BUDGET % 60 / 6))m"; }

# since <seconds>: a wait as a person reads it, "45s" under two minutes, else whole minutes.
since() { if [ "$1" -lt 120 ]; then echo "${1}s"; else echo "$(($1 / 60))m"; fi; }

# green_held <checks json>: whether a green read waits instead (status 0, after its wait): on an open run
# on HEAD with no check for its jobs yet or a re-run that never started (rerun_pending, which resets the
# required-check count), or on a check the base requires that the head does not list (required_unlisted).
# The watch's "checks: green" passes it. The rollup's after a timed-out watch passes rerun_stuck and
# required_unlisted alone, since a check left IN_PROGRESS keeps its run open: it skipped both, so a
# re-run that dropped a failed required check read green there (ar-7472).
green_held() { { rerun_pending "$1" && unlisted=0; } || required_unlisted "$1"; }

# dead_required <names json>: whether none of the last CHECKS_DEAD_PRS PRs merged into <base> reported
# any of these checks, so its app is gone and the ruleset only names it: fleet-platform's main kept
# "GitGuardian Security Checks" after the app stopped reporting on every PR from 2026-10-09, and each
# release merge stopped here. Read once per run; a failed read is retried next poll, never cached. Only
# --admin merges past one, as GitHub's --admin does; a check that reports and fails is listed, so it
# never reaches this. Rulesets are GitHub only, so gh is the forge here, and this reads check names, not a PR state.
dead_required() {
  if [ -z "$dead_seen" ]; then
    dead_seen=$(land_store gh --pr-ref "${pr_ref-}" -- pr list "${R[@]}" --base "$base" --search is:merged --limit "$CHECKS_DEAD_PRS" --json statusCheckRollup 2>&1) || {
      echo "checks: reading $remote/$base's last merged PRs for a dead check failed: $(lastline "$dead_seen")"
      dead_seen=''
      return 1
    }
  fi
  # bounded: a number, flag or timestamp
  jq -e --argjson n "$1" 'length > 0 and ([.[].statusCheckRollup[]? | (.name // .context)] as $s | all($n[]; . as $m | any($s[]; . == $m) | not))' <<<"$dead_seen" >/dev/null 2>&1
}

required_unlisted() {
  local missing
  checks_policy
  [ -n "$required_names" ] && [ "$required_names" != '[]' ] || return 1
  # bounded: a number, flag or timestamp
  missing=$(jq -r --argjson n "$required_names" '[.[].name] as $l | $n - $l | join(", ")' <<<"$1" 2>/dev/null) || fail checks "reading the checks after the watch: not a check list: $(lastline "$1")"
  [ -n "$missing" ] || return 1
  # unlisted > 0: one poll has passed with every listed check done, so a late-registering workflow had its chance
  # bounded: a number, flag or timestamp
  if [ "${#admin[@]}" -gt 0 ] && [ "$unlisted" -gt 0 ] && dead_required "$(jq -c --argjson n "$required_names" '$n - [.[].name]' <<<"$1")"; then
    echo "checks: $remote/$base requires $missing, which none of its last $CHECKS_DEAD_PRS merged PRs reported (a removed app); --admin merges past it"
    return 1
  fi
  ((++unlisted <= CHECKS_FIRST_RUN_TRIES)) || fail checks "required check $missing never registered on the head $(git rev-parse --short HEAD) in $CHECKS_FIRST_RUN_TRIES x ${CHECKS_QUEUED_POLL}s, so $remote/$base would refuse the merge: gh run list --commit $(git rev-parse HEAD) shows whether its workflow ran"
  echo "checks: green so far, but $remote/$base requires $missing, which the head has not registered yet; waiting on it"
  sleep "$CHECKS_QUEUED_POLL"
}

# lost_runner_note [<rollup json>]: "; " and ci-lost-runner's line for each red job of the PR that lost its
# runner: its machine and that machine's boot. Nothing on Forgejo, for a red that lost none, or when a read
# fails, so a red reads as before. Why: a red a reboot cut read like a code red (ar-7471).
lost_runner_note() {
  local rollup=${1-} ids repo="${pr_ref%#*}"
  [ -z "$fj" ] || return 0
  [ -n "$rollup" ] || gh_read rollup pr view "$pr" "${R[@]}" --json statusCheckRollup || return 0
  ids=$(jq -r "$CI_JQ"' red' <<<"$rollup" 2>/dev/null) || return 0
  [ -n "$ids" ] && [ "$ids" != - ] || return 0
  [ "$repo" != "$pr_ref" ] || repo='{owner}/{repo}'
  "${LOST_RUNNER_BIN:-$LAND_BIN/ci-lost-runner}" "$repo" "$ids" 2>/dev/null | sed 's/^/; /' | tr -d '\n'
}

# checks_by_conclusion: after the pr-checks-watch op times out (rc 124), e.g. on a check run left
# IN_PROGRESS with a conclusion set (unity-core-playground#3115), judge the PR's statusCheckRollup by
# each check's conclusion through pr-ci.sh's ci. Returns 0 when green (sets had_checks=yes), 1 to
# watch again (still pending, a pass held by a re-run not started yet or an unlisted required check,
# after their wait, or a red that a newer run on HEAD supersedes, as newer_runs reads it),
# 2 when none is reported (sets out). Any other red, or a verdict it cannot read, stops at checks.
checks_by_conclusion() {
  local rollup red queued runs
  until gh_read rollup pr view "$pr" "${R[@]}" --json statusCheckRollup; do
    net_error "$gh_err" || fail checks "reading the checks after the watch timed out: $(lastline "$gh_err")"
    net_retry "$gh_err"
  done
  case "$(jq -r "$CI_JQ"' ci' <<<"$rollup")" in
  PASS)
    head_runs_read runs && ! rerun_stuck "$runs" && ! required_unlisted "$(jq -c '[.statusCheckRollup[]? | {name: (.name // .context)}]' <<<"$rollup")" || return 1
    echo "checks: green"
    had_checks=yes
    return 0
    ;;
  PENDING)
    head_runs_read runs && stale_workflow_run "$runs" ||
      echo "checks: the watch timed out with checks still pending; continuing"
    return 1
    ;;
  NONE)
    out='no checks reported'
    return 2
    ;;
  FAIL)
    red=$(jq -c "$CI_JQ"' [checks | .[] | select((.conclusion // .state // "") | test(red_re))
      | {name: (.name // .context // "check"), workflow: (.workflowName // ""), completedAt, link: .detailsUrl,
         bucket: (if (.conclusion // .state // "") | test("CANCEL") then "cancel" else "fail" end)}]' <<<"$rollup")
    queued=$(newer_runs "$red") || {
      net_error "$queued" || fail checks "$(jq -r 'map(.name) | join(", ")' <<<"$red") (reading the runs on the head: $(lastline "$queued"))"
      net_retry "$queued"
      return 1
    }
    if [[ $queued =~ ^[1-9][0-9]*$ ]]; then
      echo "checks: red: $(jq -r 'map(.name) | join(", ")' <<<"$red"); waiting on the newer run of its workflow on the head"
      sleep "$CHECKS_QUEUED_POLL"
      return 1
    fi
    fail checks "$(jq -r 'map(.name) | join(", ")' <<<"$red")$(lost_runner_note "$rollup")"
    ;;
  *) fail checks "reading the checks after the watch timed out: the rollup gave no verdict" ;;
  esac
}

# land_waited: the seconds this landing has run; fails, saying why, when AGENT_LAND_CLOCK names no file
# holding a number. That file stands in for the clock in a test: a stub cannot move agent-land's SECONDS,
# and a stub's sleep meant to outlast a window loses to a loaded runner's slow start.
land_waited() {
  local t
  [ -n "${AGENT_LAND_CLOCK:-}" ] || { echo $((SECONDS - LAND_T0)); return 0; }
  t="$(cat -- "$AGENT_LAND_CLOCK" 2>/dev/null)"
  [[ "$t" =~ ^[0-9]+$ ]] || { echo "agent-land: AGENT_LAND_CLOCK $AGENT_LAND_CLOCK holds no seconds" >&2; return 1; }
  echo "$t"
}

# handoff_able: wait_handoff could hand this landing off, its time aside.
handoff_able() { [ "$HANDOFF_AFTER" -gt 0 ] && [ "${handoff_off:-0}" -eq 0 ] && own_run && [ -z "$outage_open" ]; }

# wait_handoff: a dispatched session's wait on checks or the merge queue must not outlast the prompt cache
# TTL (1h), or its next call rewrites the whole context (telemetry lever 1, ar-6496). After HANDOFF_AFTER s of this
# landing, the item is handed off to review awaiting the PR (agent-queue handoff --await) with a note
# holding this command, and agent-land exits 6; dispatch's own_parked_pr starts a lander or a fix-ci
# session once the checks finish. A hand session, a dry run, an item that is not this session's launch
# item and one agent-queue refuses (not running, AGENT_HANDOFF_MAX spent, a dirty tree) keep waiting;
# a refusal sets handoff_off, so it is asked once. An outage wait keeps waiting too: own_parked_pr starts a
# lander only once checks finish, and a PR with no run coming would sit in review (outage_wait).
wait_handoff() {
  handoff_able || return 0
  local waited note out
  waited="$(land_waited)" || exit 2
  [ "$waited" -ge "$HANDOFF_AFTER" ] || return 0
  handoff_off=1
  note="$(store_dir handoffs --write)/$item-land-${pr_ref//[\/#]/-}.md" || { echo "wait: not handed off (no handoffs store, store_dir says why above), waiting on" >&2; return 0; }
  { mkdir -p "${note%/*}" && handoff_note >"$note"; } 2>/dev/null || return 0
  # --dir is only handoff's clean-and-pushed check, which refuses a detached head: a cut tree (land_head_wt) has one,
  # so the clone it was cut from answers, the PR head being pushed already (own_head).
  out=$(agent-queue handoff "$item" --note "$note" --await "$pr_ref" --dir "${cut_from:-$PWD}" 2>&1) || { echo "wait: not handed off ($(lastline "$out")), waiting on" >&2; return 0; }
  echo "$out"
  echo "agent-land: waited ${waited}s on #$pr's checks and merge, past the cache TTL: $item is handed off, end this session now (/wind-down, not auto)" >&2
  exit 6
}

# merge_op OP ARG...: a merge step's queue_op, its exit in rc and its verdict (stderr) in out; its progress (stdout)
# goes to the terminal.
merge_op() { rc=0; out=$(queue_op "$@" 3>&2 2>&1 1>&3 3>&-) || rc=$?; }

# queue_merge HEAD FLAG...: the merge step (merge_op): pr-merge, then, on a queue base, the wait for the queue to merge
# the PR it enqueued. A PR still queued once HANDOFF_AFTER is spent hands the item off as a checks wait does
# (wait_handoff, exit 6) and stays queued, so the queue merges it with no session (ar-11357: the wait of #6812 failed
# twice at 3600 s with its session holding the item). `merge_queued: <head>` tells reap it is queued (headless_land). A refused handoff waits out the rest of the cap. A --partial
# landing waits to the cap: its marker follows the merge (mark_partial), so reap would close the item in full. So does
# any landing of a `partial: yes` item: reap starts a session for its final landing (settle_partial), never a headless one.
queue_merge() {
  local head=$1 left since wait=(--poll "$QUEUE_POLL" --item "${item-}" --busy "$QUEUE_BUSY" --tries "$QUEUE_TRIES")
  # The enqueue time less 2 min of clock skew: a removal event older than it is an earlier entry's.
  since=$(TZ=UTC printf '%(%Y-%m-%dT%H:%M:%SZ)T' "$((EPOCHSECONDS - 120))")
  merge_op pr-merge "${@:2}" -- "$head"
  [ "$rc" -eq 0 ] && queue_base || return 0
  left=$(land_waited) || exit 2
  left=$((left < HANDOFF_AFTER ? HANDOFF_AFTER - left : 0))
  if [ "$left" -lt "$CHECKS_WAIT_TIMEOUT" ] && [ "$partial" -eq 0 ] && handoff_able && [ "$(jq -r '.partial // ""' <<<"$it")" != yes ]; then
    merge_op pr-queue-wait "${wait[@]}" --wait "$left" --handoff -- "$head" "$since"
    [ "$rc" -eq 6 ] && { agent-queue set "$item" "merge_queued=$head" >/dev/null || :; } && wait_handoff || return 0
  else left=0; fi
  merge_op pr-queue-wait "${wait[@]}" --wait "$((CHECKS_WAIT_TIMEOUT - left))" -- "$head" "$since"
}

# handoff_note: what the next session reads: the landing to re-run, as this one was started. A repo with its own
# landing wrapper (REPO_LAND_WRAPPER) is re-run through it: a bare agent-land never takes that repo's landing-queue
# seat, so the resumed run starved on the Landing lane (ar-8795). The wrapper lands this checkout's own PR and takes
# a title, --item, --plan, --phase and --partial only, so a landing it cannot express (a verdict, another repo, a
# superseded PR, a merge commit, an admin or outage merge) keeps the bare agent-land argv. The flags come from the
# values the main parser already read, so no flag's value is mistaken for one.
REPO_LAND_WRAPPER=scripts/test/gate-and-land.sh
handoff_note() {
  local top cmd
  cmd="agent-land$(printf ' %q' "${LAND_ARGV[@]}")"
  top=$(git rev-parse --show-toplevel 2>/dev/null) || top=$PWD
  if [ -f "$top/$REPO_LAND_WRAPPER" ] && [ -z "$verdict$sup$repo_from${admin[*]:-}" ] && [ "$method" = --squash ]; then
    cmd="$top/$REPO_LAND_WRAPPER --title <the PR title, used only if no PR is open>$(printf ' %q' --item "$item" ${plan:+--plan "$plan"} ${phase:+--phase "$phase"})$([ "$partial" -eq 0 ] || echo " --partial")"
    cmd+=$'\n\nThat is this repo\'s own landing wrapper (a bare agent-land never takes its landing-queue seat, so it would starve on the Landing lane); it reads the PR body from Logs/pr-body.md.'
  fi
  cat <<EOT
# $item: landing #$pr (${pr_ref}) handed off while it waited to merge

The session that opened ${pr_ref} waited ${HANDOFF_AFTER}s on its checks and the merge queue, close to the prompt cache's lifetime, and handed the item off (agent-land exit 6) instead of waking after the cache lapsed. The work is done and pushed. Re-run the landing, from the checkout of the PR's branch (${cut_from:+none was on this host, so add one from }${cut_from:-$PWD, when it still exists}):

    $cmd

It merges a green PR, or finds it merged by the queue, and records it on the item. When a check is red, fix the PR at its cause first (fix-ci), push, and run it again.
EOT
}

wait_checks() {
  local try out rc left failed listed cancelled names queued rollup read_err stale skipping deadline=$((SECONDS + CHECKS_WAIT_TIMEOUT))
  unlisted=0
  for ((try = 1; ; try++)); do
    wait_handoff; left=$((deadline - SECONDS))
    [ "$left" -gt 0 ] || fail checks "timed out waiting for checks after ${CHECKS_WAIT_TIMEOUT}s"
    rc=0
    out=$(pr_op pr-checks-watch "$((left < CHECKS_WATCH_TIMEOUT ? left : CHECKS_WATCH_TIMEOUT))" "$CHECKS_PENDING_POLL") || rc=$?
    if [ "$rc" -eq 0 ]; then
      # gh counts a cancelled check as neither failed nor pending, so a watch whose only Checks is
      # a cancelled run exits 0 while the newer run on the head has no check yet, and GitHub then
      # refuses the merge (unity-core-playground#2166). An open run of its workflow on HEAD is that
      # newer run: wait on it at the queued cadence. With none, GitHub may not have registered the
      # replacement yet, so it is read CHECKS_TRIES times before the cancelled check is the verdict.
      gh_read listed pr checks "$pr" "${R[@]}" --json name,bucket,workflow || jq -e 'type == "array"' <<<"$listed" >/dev/null 2>&1 || {
        net_error "$gh_err" || fail checks "reading the checks after the watch: $(lastline "$gh_err")"
        net_retry "$gh_err"
        continue
      }
      cancelled=$(jq -c 'map(select(.bucket == "cancel"))' <<<"$listed" 2>/dev/null) || fail checks "reading the checks after the watch: not a check list: $(lastline "$listed")"
      # a check that registered after the watch ended (gh exits non-zero then, with the list) is watched, never green
      if jq -e 'any(.[]; .bucket == "pending" or .bucket == "fail")' <<<"$listed" >/dev/null; then
        try=0
        continue
      fi
      if [ "$cancelled" = '[]' ]; then
        if green_held "$listed"; then
          try=0
          continue
        fi
        echo "checks: green"
        had_checks=yes
        return 0
      fi
      names=$(jq -r 'map(.name) | join(", ")' <<<"$cancelled")
      queued=$(newer_runs "$cancelled") || {
        net_error "$queued" || fail checks "reading the runs on the head: $(lastline "$queued")"
        net_retry "$queued"
        continue
      }
      if [ "$queued" -ne 0 ]; then
        echo "checks: cancelled: $names; waiting on the newer run of its workflow on the head"
        try=0
        sleep "$CHECKS_QUEUED_POLL"
        continue
      fi
      # A cancelled matrix job of an older run of its workflow on the head, which never expanded and kept
      # its template name, stays listed after the newer run went green; pr-ci.sh's reading of the rollup
      # drops it (dotfiles#2437, ar-3095). Green only when the rollup lists every cancelled name; a lost
      # connection reads again, and any other failed read leaves the cancelled check as the verdict.
      if gh_read rollup pr view "$pr" "${R[@]}" --json statusCheckRollup; then
        if [ "$(jq -r --slurpfile c <(printf '%s\n' "$cancelled") "$CI_JQ"' if ([.statusCheckRollup[]?.name] as $n | $c[0] | all(.name as $k | $n | index([$k])))
            then ci else "MISSING" end' <<<"$rollup" 2>/dev/null)" = PASS ]; then
          ! green_held "$listed" || { try=0; continue; }
          echo "checks: green (cancelled: $names, a matrix job of an older run of its workflow on the head)"
          had_checks=yes
          return 0
        fi
      elif net_error "$gh_err"; then
        net_retry "$gh_err"
        continue
      fi
      [ "$try" -lt "$CHECKS_TRIES" ] || fail checks "cancelled: $names, and no run of its workflow is left on the head to replace it: gh run rerun it, then re-run"
      sleep "$CHECKS_POLL"
      continue
    fi
    if [ "$rc" -eq 124 ]; then
      rc=0
      checks_by_conclusion && return 0 || rc=$?
      if [ "$rc" -eq 1 ]; then
        try=0
        continue
      fi
    fi
    case "$out" in
    *'no checks reported'*) ;;
    *)
      # A watch that died on a 403, or a names read that failed, names no red check: it stops as a
      # read error, not a red check, so nobody goes to fix CI that is green. A names read that
      # exits non-zero but printed names still has its answer.
      read_err=''
      gh_read failed pr checks "$pr" "${R[@]}" --json name,bucket -q '[.[] | select(.bucket == "fail" or .bucket == "cancel") | .name] | join(", ")' || [ -n "$failed" ] || read_err=$gh_err
      if [ -z "$failed" ]; then
        if ! net_error "$out" && ! net_error "$read_err"; then
          [ -z "$read_err" ] || fail checks "reading the failed checks: $(lastline "$read_err")"
          # Only skipping checks is no verdict: the run that reports the real check may not have a
          # check yet (playground #2682, 2026-11-15). Read as none reported, so the queued-runs count
          # below waits on it. A read that exits non-zero but printed its answer still has it.
          gh_read skipping pr checks "$pr" "${R[@]}" --json bucket -q 'length > 0 and all(.bucket == "skipping")' || [ -n "$skipping" ] || {
            net_error "$gh_err" || fail checks "reading the checks: $(lastline "$gh_err")"
            net_retry "$gh_err"
            try=0
            continue
          }
          [ "$skipping" = true ] || fail checks "the watch ended with no failed check to name: $(lastline "$out")"
          echo "checks: only skipping reported; waiting"
        else
          net_retry "${read_err:-$out}"
          try=0
          continue
        fi
      else
        # A failed check whose workflow has a run on HEAD started after it, or with a higher run id (newer_runs), is superseded: the edit
        # that adds the gate line re-runs Checks, and a watch read seconds later still sees the old
        # red (unity-core-playground#2492 lost the landing slot that way, 2026-11-21). Wait on the
        # newer run; a failed or unreadable look leaves the red as the verdict.
        # gh exits non-zero while a check fails, so a read that printed JSON still has its answer.
        gh_read stale pr checks "$pr" "${R[@]}" --json name,bucket,workflow,event,completedAt,link -q 'map(select(.bucket == "fail"))' || true
        if [ -n "$stale" ] && [ "$stale" != '[]' ]; then
          queued=$(newer_runs "$stale") || {
            net_error "$queued" || fail checks "$failed (reading the runs on the head: $(lastline "$queued"))"
            net_retry "$queued"
            continue
          }
          if [[ $queued =~ ^[1-9][0-9]*$ ]]; then
            echo "checks: failed: $(jq -r 'map(.name) | join(", ")' <<<"$stale"); waiting on the newer run of its workflow on the head"
            try=0
            sleep "$CHECKS_QUEUED_POLL"
            continue
          fi
        fi
        fail checks "$failed$(lost_runner_note)"
      fi
      ;;
    esac
    # A failed read is not "0 queued": it would reach no_checks and land on the local gate with a run
    # still queued. A count that is not a number is a failed read too.
    head_open_runs queued && [[ $queued =~ ^[0-9]+$ ]] || {
      [ -n "$gh_err" ] || gh_err="not a count: $queued"
      net_error "$gh_err" || fail checks "reading the runs on the head: $(lastline "$gh_err")"
      net_retry "$gh_err"
      try=0
      continue
    }
    if [ "${queued:-0}" -ne 0 ]; then
      try=0
      sleep "$CHECKS_QUEUED_POLL"
      continue
    fi
    [ "$try" -lt "$CHECKS_TRIES" ] || { checks_spent || return 0; continue; }
    sleep "$CHECKS_POLL"
  done
}

# checks_spent: wait_checks past CHECKS_TRIES with no check and no open run. Status 0 to read again, after
# a first-run wait or, on a land that would refuse none, an outage wait (which holds wait_checks' deadline
# off, by dynamic scope); 1 once no_checks has decided.
checks_spent() {
  ! first_run_wait "$try" || return 0
  no_checks_refusal && outage_wait && { deadline=$((SECONDS + CHECKS_WAIT_TIMEOUT)); return 0; }
  no_checks
  return 1
}

# outage_wait: whether GitHub's incident is why a GitHub head with workflow files has no checks (#4530:
# GitHub drops an outage's pull_request events and never replays them). Status 0 after one
# CHECKS_QUEUED_POLL sleep while provider-status names an open incident on Actions or Webhooks
# (an "outage:" line when the incident is new), and once it clears after such a wait, with CI re-triggered
# (outage_retrigger) and wait_checks' try reset, by dynamic scope, so its run is waited on as a first one.
# 1 when none is open, the page cannot be read before one is, or the land is on Forgejo, so no_checks
# decides as before; a page that cannot be read during one keeps the wait. The land stops at checks
# OUTAGE_WAIT s after the first read that named an outage, however many it waits out.
outage_wait() {
  [ -z "$fj" ] && head_has_workflows .github/workflows || return 1
  local inc
  # "?": no ok or incident row was read
  inc=$(land_store outage-incident) || inc='?'
  if [ "$inc" = '?' ]; then
    [ -n "$outage_open" ] || return 1
    inc=$outage_open
  elif [ -z "$inc" ]; then
    [ -n "$outage_open" ] || return 1
    echo "outage: over ($outage_open), after $(((SECONDS - outage_t0) / 60))m; the head still has no checks, so CI is re-triggered"
    outage_open='' try=0
    outage_retrigger
    return 0
  fi
  [ -n "$outage_t0" ] || outage_t0=$SECONDS
  if [ $((SECONDS - outage_t0)) -ge "$OUTAGE_WAIT" ]; then
    fail checks "outage: GitHub: $inc, still open after ${OUTAGE_WAIT}s with no checks on the head $(git rev-parse --short HEAD): re-run once githubstatus.com reads it resolved; or the human, from their own session, runs agent-land $pr --outage, which tests the pick on a fleet worker and merges past the gate"
  fi
  [ "$inc" = "$outage_open" ] || echo "outage: GitHub: $inc; no checks on the head, so the land waits for GitHub to recover (up to ${OUTAGE_WAIT}s, a read per ${CHECKS_QUEUED_POLL}s)"
  outage_open=$inc
  sleep "$CHECKS_QUEUED_POLL"
}

# outage_retrigger: GitHub never replays a pull_request event it dropped in an outage, so the head gets a
# new one: the merge-up push catch_up makes when the base moved on in a way its rules merge up for (a
# synchronize event), else a close and reopen of the PR (a reopened event; tests.yml runs on it).
outage_retrigger() {
  local out
  if ! catch_up before; then
    echo "outage: the merge-up push starts the head's run"
    return 0
  fi
  out=$(pr_op pr-reopen) || fail checks "$out"
  echo "outage: closed and reopened #$pr, which starts the head's run"
}

# --outage: the gate, the worker run and the record are the store's outage-* ops (fleet src/land/outage.rs,
# which keeps each one's why); the fetches, the head's own checks and the item stay here.
outage_gate() {
  local out runs
  [ -z "$fj" ] || fail outage "#$pr is on Forgejo; --outage stands in for GitHub Actions only"
  head_has_workflows || fail outage "the head has no workflow, so no GitHub check gates it and an outage holds nothing up: agent-land $pr without --outage"
  out=$(repo_fetch . 0 "$remote") || fail outage "git fetch $remote: $(lastline "$out")"
  head_open_runs runs || fail outage "reading the head's runs: $(lastline "$gh_err")"
  out=$(queue_op outage-gate --remote "$remote" --head-ref "$head_ref" --open-runs "$runs") || fail outage "$out"
  outage_files=${out%%$'\n'*} outage_inc=${out#*$'\n'}
  echo "outage: GitHub: $outage_inc"
}

# In place of the checks. The worker tests the head merged into the base fetched here, so a base that
# moved during the run refuses.
outage_run() {
  local out bsha
  bsha=$(git rev-parse "$remote/$base") || fail outage-run "git rev-parse $remote/$base failed"
  out=$(queue_op outage-run --head "$(git rev-parse HEAD)" --base-sha "$bsha" --files "$outage_files") || fail outage-run "$out"
  outage_tests=${out%%$'\n'*} outage_worker=${out#*$'\n'}
  echo "outage: green on $outage_worker: lint and ${outage_tests:-?} tests"
  out=$(repo_fetch . 0 "$remote") || fail outage-run "git fetch $remote after the run: $(lastline "$out")"
  [ "$(git rev-parse "$remote/$base")" = "$bsha" ] ||
    fail outage-run "$remote/$base moved past ${bsha:0:12} during the run, so the merge it tested is not the one GitHub would make: agent-land $pr --outage again"
}

outage_note() {
  outage_line=$(queue_op outage-note --incident "$outage_inc" --worker "$outage_worker" --tests "$outage_tests") || fail outage-run "$outage_line"
  echo "outage: $outage_line"
}

# merge_step_add reads project from here.
outage_record() {
  local project step
  project=$(jq -r '.project // empty' <<<"$it")
  mapfile -t step < <(queue_op outage-record --merged "$merged" --line "$outage_line")
  merge_step_add outage "${step[@]}"
}

# head_open_runs VAR: how many runs on HEAD have not completed, into VAR (gh_read's status): what
# wait_checks waits on while no check is listed, and what head_run_replaces keeps before the gate.
head_open_runs() {
  gh_read "$1" run list "${R[@]}" --commit "$(git rev-parse HEAD)" --json status,conclusion -q '[.[] | select(.status != "completed" and (.conclusion // "") == "")] | length'
}

# no_checks: none reported after CHECKS_TRIES polls and any first-run wait, on either forge. Lands
# on the local gate unless no_checks_refusal names why not.
no_checks() {
  ! no_checks_refusal || fail checks "$refusal"
  echo "checks: none reported"
}

# gate: al-no-checks
no_checks_refusal() {
  if [ "$tier" = 3 ]; then
    refusal="none reported, and a tier-3 item lands only on checks that ran green"
  elif [ -n "$ran_checks" ]; then
    refusal="none reported, and --ran-checks lands only on checks that ran green"
  elif [ -n "$had_checks" ]; then
    # A head pushed by catch_up gets the runs the gate's head had; none yet means they have not
    # started, and landing it would merge a tree no check has seen (dotfiles #1504).
    refusal="none reported on the pushed head $(git rev-parse --short HEAD), though the gate's head ran green: re-run once its checks start"
  elif required_checks; then
    # A Checks run that ends with no job reports no check and has nothing left to wait on (#2141,
    # 2026-11-09), and GitHub refuses the merge while a required check is missing on the head.
    local runs="gh run list --commit $(git rev-parse HEAD) shows whether a run exists (none yet: re-run once it does; one that ended with no job never started: gh run rerun it)"
    [ -z "$fj" ] || runs="the repo's Actions page shows whether a run exists for $(git rev-parse --short HEAD)"
    refusal="none reported on the head, and $remote/$base requires checks, so $forge would refuse the merge: $runs, then re-run"
  else
    return 1
  fi
}

# first_run_wait <try>: past CHECKS_TRIES with none reported, a land no_checks would refuse sleeps
# CHECKS_QUEUED_POLL for the head's first run, up to CHECKS_FIRST_RUN_TRIES times per stretch with
# no run (a run seen resets try). Only a head with Actions workflow files waits: in a repo with none,
# no run is coming. Status 1 when it would land anyway or the wait is spent; the caller then goes to
# no_checks.
first_run_wait() {
  local extra=$(($1 - CHECKS_TRIES))
  [ "$extra" -lt "$CHECKS_FIRST_RUN_TRIES" ] && no_checks_refusal && head_has_workflows || return 1
  [ "$extra" -ne 0 ] || echo "checks: none reported yet, which this land would refuse; waiting up to $CHECKS_FIRST_RUN_TRIES x ${CHECKS_QUEUED_POLL}s for the head's first run"
  sleep "$CHECKS_QUEUED_POLL"
}

# head_has_workflows [<dir>...]: whether HEAD has any of these workflow dirs (default: every forge's).
head_has_workflows() {
  [ $# -gt 0 ] || set -- .github/workflows .forgejo/workflows .gitea/workflows
  grep -q . <<<"$(git ls-tree -d --name-only HEAD "$@" 2>/dev/null)"
}

# fj_wait_checks: Forgejo has no watch, and no event a script can await, so the head's statuses are
# read once per CHECKS_PENDING_POLL while a status is pending, and CHECKS_POLL apart while none is
# reported yet, through the pr-head-checks op and pr-ci.sh's ci (warning passes, each context by its newest run).
fj_wait_checks() {
  local try st head deadline=$((SECONDS + CHECKS_WAIT_TIMEOUT))
  head=$(git rev-parse HEAD)
  for ((try = 1; ; try++)); do
    wait_handoff
    [ "$SECONDS" -lt "$deadline" ] || fail checks "timed out waiting for checks after ${CHECKS_WAIT_TIMEOUT}s"
    st=$(pr_op pr-head-checks "$head" 2>&1) || {
      net_error "$st" || fail checks "Forgejo status read: $(lastline "$st")"
      net_retry "$st"
      try=0
      continue
    }
    net=0 # a read that answered ends the run of lost ones: a long wait meets several separate bursts
    case "$(jq -r "$CI_JQ"' {statusCheckRollup: .} | ci' <<<"$st")" in
    PASS)
      echo "checks: green"
      had_checks=yes
      return 0
      ;;
    FAIL) fail checks "$(jq -r "$CI_JQ"' {statusCheckRollup: .} | [checks[] | select((.conclusion // .state // "") | test(red_re)) | .name] | join(", ")' <<<"$st")" ;;
    PENDING)
      try=0
      sleep "$CHECKS_PENDING_POLL"
      ;;
    *)
      [ "$try" -lt "$CHECKS_TRIES" ] || { first_run_wait "$try" || { no_checks; return 0; }; continue; }
      sleep "$CHECKS_POLL"
      ;;
    esac
  done
}

# own_head: the merge pins HEAD (--match-head-commit), so a cwd that is not on the PR's head would
# reach the merge and be refused as "Head branch was modified", which reads as a race. Say where the
# PR's branch is checked out instead. A fork's branch name proves nothing about a local checkout.
# gate: al-own-head
own_head() {
  local here wt top
  here=$(git rev-parse HEAD 2>&1) || fail head "git rev-parse: $(lastline "$here")"
  [ "$here" != "$head_oid" ] || return 0
  if [ "$cross" = true ]; then
    fail head "HEAD ${here:0:8} is not the PR's head ${head_oid:0:8}, and that head is on a fork: gh pr checkout $pr in a checkout of this repo, then re-run"
  fi
  # A fresh push: the PR reads its new head a moment after the push lands, so headRefOid can still
  # be the old one (#590, #1401 failed here and a plain re-run passed). When origin's branch tip is
  # HEAD, the push landed: poll until the PR reads it, since the checks and the merge read the PR's
  # head, not origin's. No event says when; the bound is the checks one.
  # A failed ls-remote leaves tip empty and the diagnostics below run, as before this wait existed.
  local tip seen out try
  tip=$(git ls-remote "$remote" "refs/heads/$head_ref" 2>/dev/null | awk -v r="refs/heads/$head_ref" '$2 == r { print $1 }') || tip=''
  if [ -n "$tip" ] && [ "$tip" = "$here" ]; then
    for ((try = 1; ; try++)); do
      if out=$(pr_op pr-view headRefOid .headRefOid 2>&1); then
        if [ "$out" = "$here" ]; then
          head_oid=$here
          echo "head: the PR read the pushed head ${here:0:8} after $try polls"
          return 0
        fi
        seen=${out:0:8}
      else
        seen="nothing ($api: $(lastline "$out"))"
      fi
      [ "$try" -lt "$CHECKS_TRIES" ] || break
      sleep "$CHECKS_POLL"
    done
    fail head "HEAD ${here:0:8} is $remote's $head_ref, but the PR still reads $seen after $try polls: re-run once $forge catches up"
  fi
  wt=$(land_store branch-worktree -- "$head_ref")
  top=$(git rev-parse --show-toplevel 2>/dev/null || true)
  if [ -n "$wt" ] && [ "$wt" = "$top" ]; then
    fail head "HEAD ${here:0:8} is not the PR's head ${head_oid:0:8} though this checkout has $head_ref: push your commits, or pull the branch, then re-run"
  elif [ -n "$wt" ]; then
    fail head "HEAD ${here:0:8} is not the PR's head ${head_oid:0:8}: run from the PR's checkout: $wt"
  fi
  fail head "HEAD ${here:0:8} is not the PR's head ${head_oid:0:8}, and no checkout of $head_ref is listed: git switch $head_ref (pushed and current) in a checkout of this repo, then re-run"
}

checks_policy() {
  [ -z "$strict" ] || return 0
  local repo="${pr_ref%#*}"
  strict=yes required=no queue=no
  [ "$repo" != "$pr_ref" ] || return 0
  local k v
  while read -r k v; do
    case $k in strict | required | required_names | queue) printf -v "$k" '%s' "$v" ;; esac
  done < <(pr_op branch-policy "$repo" "$base")
}

strict_checks() { checks_policy && [ "$strict" = yes ]; }

required_checks() { checks_policy && [ "$required" = yes ]; }

# queue_on: a GitHub base whose ruleset has a merge_queue rule, landed with --admin or not, so a PR an earlier
# run enqueued may sit in its queue (queue_op pr-dequeue).
queue_on() { [ -z "$fj" ] && checks_policy && [ "$queue" = yes ]; }

# queue_base: the merge goes through <base>'s merge queue (queue_op pr-merge): a queue_on base landed without --admin. The queue's merge_group run tests the head merged with the
# base and the PRs ahead of it, so no merge-up is pushed before or after the checks (catch_up), and
# landers take no turns (landing_turn): the queue orders them (~/.local/src/docs/ci.md, Gate correctness).
queue_base() { queue_on && [ "${#admin[@]}" -eq 0 ]; }

# queue_conflict: on a queue base, a head whose merge with <base> conflicts exits 3, nothing merged or
# pushed: GitHub builds no pull_request run for it and the queue cannot take it. Called before the checks
# and again after them, since the base can move into a conflict while they run. The session resolves
# that merge (one-shot step 5), the one merge of the base a queue base asks for, so a queued PR leaves the
# queue first (queue_op pr-dequeue, GH006). Only merge-tree's status 1 is a conflict; any other failure (an old git,
# a missing merge base) fails the fetch step.
queue_conflict() {
  local out behind rc=0
  out=$(repo_fetch . 0 "$remote") || fail fetch "$(lastline "$out")"
  behind=$(git rev-list --count "HEAD..$remote/$base" 2>&1) || fail fetch "$(lastline "$behind")"
  [ "$behind" -ne 0 ] || return 0
  out=$(git merge-tree --write-tree --quiet HEAD "$remote/$base" 2>&1) || rc=$?
  case $rc in
  0) echo "fetch: $remote/$base moved on by $behind; $base's merge queue tests the head merged with it, so no merge-up"
    return 0 ;;
  1) ;;
  *) fail fetch "git merge-tree HEAD $remote/$base: $(lastline "$out")" ;;
  esac
  ! queue_on || queue_op pr-dequeue || true
  printf 'agent-land: behind %s/%s by %s and merging it conflicts: resolve the merge and re-run\n' "$remote" "$base" "$behind" >&2
  land_failed conflict "behind $remote/$base by $behind and merging it conflicts"
  exit 3
}

# hunks_near <mb> <file>: a hunk of <file> in the base's move and one in the head's own changes lie
# within HUNK_NEAR lines of each other, both read in the merge base's line numbers (git diff -U0).
# Succeeds when either side has no readable hunk (a binary, a mode change, a failed diff).
hunks_near() {
  local mb=$1 f=$2 side
  for side in h b; do
    { git diff -U0 --no-renames "$mb" "$([ "$side" = h ] && echo HEAD || echo "$remote/$base")" -- "$f" 2>/dev/null || true; } |
      sed -n "s/^@@ -\([0-9][0-9]*\)\(,\([0-9][0-9]*\)\)\{0,1\} .*/$side \1 \3/p"
  done | awk -v p="$HUNK_NEAR" '
    { s = $2; e = ($3 == "" ? s : ($3 == 0 ? s : s + $3 - 1))
      if ($1 == "h") { hs[++nh] = s; he[nh] = e } else { bs[++nb] = s; be[nb] = e } }
    END {
      if (nh == 0 || nb == 0) exit 0
      for (i = 1; i <= nh; i++) for (j = 1; j <= nb; j++) if (hs[i] <= be[j] + p && bs[j] <= he[i] + p) exit 0
      exit 1
    }' || return $?
}

base_touches_head() {
  local mb moved own shared f near=''
  if ! mb=$(git merge-base HEAD "$remote/$base" 2>/dev/null) ||
    ! moved=$(git diff --name-only --no-renames "HEAD...$remote/$base" 2>/dev/null) ||
    ! own=$(git diff --name-only --no-renames "$mb" HEAD 2>/dev/null); then
    echo "git could not diff it against the head's own changes"
    return 0
  fi
  shared=$(grep -xFf <(printf '%s\n' "$own") <<<"$moved" | grep .) || return 1
  while IFS= read -r f; do
    ! hunks_near "$mb" "$f" || near+="$f"$'\n'
  done <<<"$shared"
  [ -n "$near" ] || return 1
  echo "it changes files the head changes ($(paste -sd, - <<<"${near%$'\n'}" | sed 's/,/, /g'))"
}

# own_files <rev>: the files <rev> changes since it last had <base>.
own_files() {
  local mb
  mb=$(git merge-base "$1" "$remote/$base" 2>/dev/null) || return 1
  git diff --name-only --no-renames "$mb" "$1" 2>/dev/null
}

# landing_marked <rev>: <rev> is a merge-up catch_up pushed for a base that changed lines near the head's own (LANDING_TRAILER).
landing_marked() { grep -qxF "$LANDING_TRAILER" <<<"$(git log -1 --format=%B "$1" 2>/dev/null)"; }

# landing_blocker <merge-up|land> <strict yes|no>: prints the landing in flight on <base> that this
# step would make stale ("#<n>, <why>"), or fails when there is none. Strict: an open PR up to date
# with <base> whose checks are pending lands first, and a merge-up beside it would be outrun. Not
# strict: a marked head (landing_marked) in its checks that shares a file with this head's own
# changes; a marked head of this PR lands without waiting, since it already lost one race and is green.
landing_blocker() {
  local n oid own='' shared list
  if [ "$2" = no ]; then
    [ "$1" = merge-up ] || ! landing_marked HEAD || return 1
    own=$(own_files HEAD) && [ -n "$own" ] || return 1
  fi
  list=$(pr_op pr-open-pending "$base" "$remote" "$QUEUE_STATUSES_FILE") && [ -n "$list" ] || return 1
  while read -r n oid; do
    git cat-file -e "$oid^{commit}" 2>/dev/null || repo_fetch . 0 "$remote" "$oid" >/dev/null 2>&1 || continue
    if [ "$2" = yes ]; then
      git merge-base --is-ancestor "$remote/$base" "$oid" 2>/dev/null || continue
      echo "#$n, up to date with $remote/$base with its checks pending,"
      return 0
    fi
    landing_marked "$oid" || continue
    shared=$(grep -xFf <(own_files "$oid") <<<"$own" | awk 'NR <= 3' | paste -sd, - | sed 's/,/, /g') || true
    [ -n "$shared" ] || continue
    echo "#$n, a merged-up head in its checks that changes files this head changes ($shared),"
    return 0
  done <<<"$list"
  return 1
}

# landing_turn <merge-up|land>: landers on one GitHub base take turns (ar-7346). While landing_blocker
# names a landing in flight, this one waits for it: a merge-up or a landing now would make that
# head's run stale, and on a busy base each lander then outran the other's run in turn (#3511 merged
# main up 13 times). GitHub sends no event when another PR's checks finish, so it polls every
# CHECKS_POLL, up to CHECKS_WAIT_TIMEOUT over all of this run's turn waits (turn_t0, from the first),
# then goes on as if nothing was in flight and waits no more (turn_spent); a dispatched session hands
# off at HANDOFF_AFTER (wait_handoff). Status 0 when it waited, since the base may have moved.
landing_turn() {
  [ -z "$fj" ] && [ -z "${turn_spent:-}" ] || return 1
  local s=no who seen=''
  ! strict_checks || s=yes
  [ "$s" = no ] || [ "$1" = merge-up ] || return 1
  while who=$(landing_blocker "$1" "$s"); do
    [ "$who" = "$seen" ] || echo "fetch: $who lands first; waiting for it before this $1"
    seen=$who
    : "${turn_t0:=$SECONDS}"
    if [ $((SECONDS - turn_t0)) -ge "$CHECKS_WAIT_TIMEOUT" ]; then
      echo "fetch: still in flight after ${CHECKS_WAIT_TIMEOUT}s of waits for a turn; going on without it"
      turn_spent=1
      break
    fi
    wait_handoff
    sleep "$CHECKS_POLL"
  done
  [ -n "$seen" ]
}

# pr_await_mergeable: GitHub works out whether a pushed head merges after the push and refuses the
# merge until then ("not mergeable"). No event says when, so the PR is polled at the checks cadence
# until it reads this head with a known answer; the merge step reports what it ends up refusing.
pr_await_mergeable() {
  local head try
  head=$(git rev-parse HEAD)
  for ((try = 1; try <= CHECKS_TRIES; try++)); do
    case "$(pr_op pr-view headRefOid,mergeable '.headRefOid + " " + .mergeable' 2>/dev/null)" in
    "$head UNKNOWN" | "") ;;
    "$head "*) break ;;
    esac
    sleep "$CHECKS_POLL"
  done
}

# head_checks_live: the head is behind <base>, merges with it cleanly, and already has checks, each
# pending, passed or skipped (a gh read that a network error lost counts as pending), or its run is
# still to come: none listed but a run open on the head, or each failed or cancelled check replaced
# by a newer open run of its workflow (head_run_replaces); before_waits is the catch_up after
# count its run starts at. A re-run after a checks timeout merged a moved base before the gate every
# time, so a run slower than the wait never finished (ar-5865: #3800 merged main up three times in
# three hours on a saturated runner pool; dotfiles#3778 three times on 2026-11-27, ar-7348).
head_checks_live() {
  [ -z "$fj" ] || return 1
  local live why=''
  repo_fetch . 0 "$remote" >/dev/null 2>&1 || return 1
  ! git merge-base --is-ancestor "$remote/$base" HEAD 2>/dev/null || return 1
  git merge-tree --write-tree --quiet HEAD "$remote/$base" >/dev/null 2>&1 || return 1
  gh_read live pr checks "$pr" "${R[@]}" --json bucket -q 'if length == 0 then "none" elif all(.[]; .bucket == "pass" or .bucket == "pending" or .bucket == "skipping") then "live" else "stale" end' || true  # gh exits 8 while a check is pending
  if [ "$live" != live ] && ! { [ -z "$live" ] && net_error "$gh_err"; }; then
    why=$(head_run_replaces "$live") || return 1
  fi
  # A head that is itself a merge-up of <base> (an earlier run's catch_up) is waiting on the merged-up
  # head's re-check, so catch_up after counts it as one: else every re-run merged the base up once more.
  if git rev-parse -q --verify 'HEAD^2' >/dev/null 2>&1 && git merge-base --is-ancestor 'HEAD^2' "$remote/$base" 2>/dev/null; then
    before_waits=$CATCHUP_WAITS
  fi
  if [ -n "$why" ]; then
    echo "fetch: the head's own run is still to come ($why); waiting on it before any merge of $remote/$base"
  else
    echo "fetch: the head's own checks are pending or green; waiting on them before any merge of $remote/$base"
  fi
}

# head_run_replaces <none|stale>: prints why a head whose checks read none, or failed or cancelled,
# still has its run coming: an open run on the head when none is listed, or for each failed or
# cancelled check a newer run of its workflow open on the head (newer_runs, as wait_checks waits on
# it). Under a full runner pool that state lasts as long as the queue: a re-run drops a failed
# job's check, and a merge-up here would cancel the queued run for one at the back of the pool. Status 1, the merge-up side as before, when nothing
# replaces them or a read fails.
head_run_replaces() {
  local n bad c
  case $1 in
  none)
    head_open_runs n || return 1
    [[ $n =~ ^[1-9][0-9]*$ ]] || return 1
    echo "no check listed yet, but a run is open on the head" ;;
  stale)
    gh_read bad pr checks "$pr" "${R[@]}" --json name,bucket,workflow,event,completedAt,link -q 'map(select(.bucket == "cancel")) + map(select(.bucket == "fail"))' || true  # gh exits 1 while a check fails
    jq -e 'type == "array" and length > 0' <<<"$bad" >/dev/null 2>&1 || return 1
    while IFS= read -r c; do
      n=$(newer_runs "[$c]") && [[ $n =~ ^[1-9][0-9]*$ ]] || return 1
    done < <(jq -c '.[]' <<<"$bad")
    echo "$(jq -r 'map(.name) | join(", ")' <<<"$bad") failed or cancelled, and a newer run of its workflow is open on the head" ;;
  *) return 1 ;;
  esac
}

# overlap_exit <behind> <waits> <shared>: catch_up's bounded exit 3 for a base that still changes the
# head's files after <waits> checks runs; the lander merges and pushes, so a queued PR leaves the queue first.
overlap_exit() {
  ! queue_on || queue_op pr-dequeue || true
  printf 'agent-land: %s/%s moved on by %s after %s checks runs, and %s: merge it, push and re-run once it settles\n' "$remote" "$base" "$1" "$2" "$3" >&2
  land_failed behind "behind $remote/$base by $1 after $2 checks runs, and $3"
  exit 3
}

# push_ready: the head can take catch_up's merge-up push, or the lander's after a conflict: it is
# not a fork head (that is the fork's branch), and it is out of any merge queue (queue_op pr-dequeue, GH006).
push_ready() {
  [ "$cross" != true ] || fail push "the PR head is on a fork: git push HEAD to that fork's $head_ref, then re-run"
  ! queue_on || queue_op pr-dequeue || fail push "#$pr is in $base's merge queue and the dequeue failed, so no merge-up can be pushed"
}

# catch_up before|after [<waits>]|workflow: merge <remote>/<base> into a head behind it and push, status 1 once pushed,
# 0 when nothing was merged. before and after may land or wait behind a move that cannot touch the head;
# workflow (stale_workflow_run) always merges, since the head's run cannot start without the base's fix.
catch_up() {
  local out behind
  out=$(repo_fetch . 0 "$remote") || fail fetch "$(lastline "$out")"
  behind=$(git rev-list --count "HEAD..$remote/$base" 2>&1) || fail fetch "$(lastline "$behind")"
  # A landing or merge-up that would outrun another PR's in-flight run waits its turn, then reads the base again.
  [ "${1:-}" != after ] || ! landing_turn land || { catch_up "$@"; return; }
  if [ "$behind" -eq 0 ]; then
    [ "${1:-}" = before ] || echo "fetch: current with $remote/$base"
    return 0
  fi
  local why='' mark=()
  if [ "${1:-}" = after ]; then
    if [ "${2:-0}" -ge "$CATCHUP_WAITS" ]; then
      why='during the checks on the merged-up head'
    else
      why='during the checks'
    fi
  fi
  if [ -n "$why" ] && ! strict_checks &&
    git merge-tree --write-tree --quiet HEAD "$remote/$base" >/dev/null 2>&1; then
    local shared
    if ! shared=$(base_touches_head); then
      echo "fetch: $remote/$base moved on by $behind $why; landing that green head behind it (no strict checks on $base)"
      return 0
    fi
    [ "${2:-0}" -lt "$CATCHUP_OVERLAP_WAITS" ] || overlap_exit "$behind" "$2" "$shared"
    echo "fetch: $remote/$base moved on by $behind $why, but $shared; merging it up and re-checking"
    mark=(-m "Merge $remote/$base into $head_ref" -m "$LANDING_TRAILER")
  fi
  ! landing_turn merge-up || { catch_up "$@"; return; }
  # Before the merge, so a refusal leaves the checkout as it was. A fork head is not origin's branch.
  push_ready
  local pre
  pre=$(git rev-parse HEAD)
  if ! out=$(git merge -q --no-edit ${mark[@]+"${mark[@]}"} "$remote/$base" 2>&1); then
    git merge --abort >/dev/null 2>&1 || true
    printf 'agent-land: behind %s/%s by %s and merging it conflicts: resolve the merge and re-run\n' "$remote" "$base" "$behind" >&2
    land_failed conflict "behind $remote/$base by $behind and merging it conflicts"
    exit 3
  fi
  # The merge moved the gitlinks, not the submodule checkouts: a clean one on its old pin follows,
  # so the next local build compiles the merged code (ucp-671 #2506). Before the push, so a failed
  # push still leaves the checkouts matching the merged HEAD; its lines print after the fetch line.
  local subs
  subs=$(submodule_follow "$pre")
  # Push HEAD to the PR's own head branch: a bare `git push` under push.default=simple refuses when
  # the local branch name differs from its upstream (agent-11 -> feat/x, PR #1252), and the upstream
  # itself can be the base (a worktree cut from origin/main tracks it).
  out=$(git push -q "$remote" "HEAD:refs/heads/$head_ref" 2>&1) || push_refused "$out"
  echo "fetch: merged $remote/$base ($behind behind) into the head and pushed it"
  [ -z "$subs" ] || printf '%s\n' "$subs"
  pr_await_mergeable
  [ "${1:-}" = before ] || echo "checks: waiting on them for the pushed head"
  return 1
}
