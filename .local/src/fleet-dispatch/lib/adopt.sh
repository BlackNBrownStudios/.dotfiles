# shellcheck shell=bash
# fleet-dispatch lib/adopt.sh: Owns parked and stranded PRs: CI reruns, regate waits, PR waits, owner items for stranded PRs and second-agent reviews (adopt-prs, validate).
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# cmd_validate <slug> --pr <owner>/<repo>#<N> --head <sha> --why <text> [--forgejo <host/owner/repo>] [--partial]: agent-land's hand-off of a
# landing that needs a second agent (validate_gate: critical, gate-change or a tier-3 sample). It files
# validate_item_slug's name (pr-slug.sh), a second agent's review of that head, whose session posts its verdict as
# the `review` commit status by agent-land --verdict, which lands the PR on a pass. It is `after:` the author
# item and records that PR (--pr, its review_pr:), so while the PR is open its worktree is cut from the PR's head
# in the PR's repo (hold_for, stack_base), even once the author closed on another PR. From
# auto:validate, so admission never holds it. One already filed for the head is left as it is. --partial is a PR of a
# split item (another open PR names the item): the brief's agent-land lands it with --partial (validate_task).
cmd_validate() {
  local slug="${1:?validate: needs a slug}" ref='' head='' why='' fj='' part='' vslug it out rc=0
  shift
  while [ $# -gt 0 ]; do
    case "$1" in
      --pr) ref=${2:-} ;;
      --head) head=${2:-} ;;
      --why) why=${2:-} ;;
      --forgejo) fj=${2:-} ;;
      --partial) part=partial; shift; continue ;;
      *) say "validate: unknown argument: $1"; return 2 ;;
    esac
    shift 2 || { say "validate: $1 needs a value"; return 2; }
  done
  [[ "$ref" =~ ^[^/]+/[^/#]+#[0-9]+$ && "$head" =~ ^[0-9a-f]{8,40}$ ]] && [ -n "$why" ] ||
    { say "validate: needs --pr <owner>/<repo>#<N>, --head <sha> and --why <text>"; return 2; }
  it=$(agent-queue show "$slug" --json 2>/dev/null) && [ -n "$it" ] || { say "validate: no queue item $slug"; return 1; }
  vslug=$(validate_item_slug "$slug" "$head")
  # A live one is filed already; one closed with no verdict (its session died) is filed again.
  [[ ! "$(item_state "$vslug")" =~ ^(queued|running|review)$ ]] || { say "validate: $vslug is filed already"; return 0; }
  out=$(validate_task "$vslug" "$slug" "$ref" "$head" "$why" "$fj" "$part" | AGENT_QUEUE_START=0 agent-queue add \
    --project "$(jq -r .project <<<"$it")" --slug "$vslug" --after "$slug" --pr "$ref" --priority high --tags validate --from auto:validate \
    --title "check(validate): $slug, ${ref##*/}" 2>&1) || rc=$?
  [ "$rc" -eq 0 ] || { say "validate: could not queue $vslug: ${out##*$'\n'}"; return 1; }
  logline "queued $vslug: $ref needs a second agent ($why)"
  say "validate: queued $vslug"
}

# infra_rerun <slug> <item json> <head> <red runs> -- own_parked_pr's one rerun of a head whose red the
# runners caused (INFRA): `gh run rerun --failed` on each red run, stamped `rerun_tries: 1 <head>` first, so
# a failed write never reruns twice. It takes no session. Returns 1, rerunning
# nothing, when this head was rerun already or no run is named; a rerun gh refuses is logged and returns 1
# too. Either way the red goes the FAIL way.
infra_rerun() {
  local pr project dir r ran=''
  [ "${4:--}" != - ] && [ "$(jq -r '.rerun_tries // "" | split(" ")[1] // ""' <<<"$2")" != "$3" ] || return 1
  IFS=$'\x1f' read -r pr project < <(jq -r '[(.pr // "" | split(" ")[0]), .project // ""] | join("\u001f")' <<<"$2")
  agent-queue set "$1" "rerun_tries=1 $3" >/dev/null || return 1
  [[ "$pr" == */*#* ]] || dir=$(project_repo_path "$project") || return 1
  for r in ${4//,/ }; do
    if [[ "$pr" == */*#* ]]; then gh run rerun "$r" --failed -R "${pr%#*}" >/dev/null 2>&1
    else (cd "$dir" && gh run rerun "$r" --failed >/dev/null 2>&1); fi && { ran+=" $r"; continue; }
    logline "queue item $1: gh run rerun $r --failed refused for PR $pr"
  done
  [ -n "$ran" ] || return 1
  agent-queue set "$1" "note=PR $pr red at ${3:0:12} only on jobs the runners cut (cancelled, timed out, no step run or no test image served); reran run${ran} once" >/dev/null
  logline "queue item $1: PR $pr red at ${3:0:12} only on jobs the runners cut, reran run${ran} (once per head)"
  dispatch_event rerun "$project" "PR red on runner timeouts only: reran its failed jobs once" --item "$1" --pr "$pr" --sha "$3"
  echo "rerun queue item $1 (PR $pr red at ${3:0:12} on runner timeouts, run${ran})"
}

# unstarted_cut <slug> <item json> <head> <red jobs> -- own_parked_pr's second read of a FAIL: true when CI_JQ
# infra reads the PR's checks as the runners' once each failed job carries its step count and pull
# verdict (pr-ci.sh pr_ci_steps). A job GitHub failed having run no step lost its runner before it
# began, and the rollup has no steps, so it read as a code red and spent a fix-ci try (ar-8164); so did
# a job whose only failure was the test image the registry did not serve (PR 5268 run 48233639630,
# ar-8724). Read only while some red is a job and this head's one
# rerun (infra_rerun) is left, and once per head and set of red jobs: a read that finds a code red is stamped
# `steps_read: <head> <jobs>`, so an escalated or re-gate red parked here costs no read each pass. A pr: of
# several PRs, a read that fails, or one whose head is no longer <head> (a push since reap read it) is no
# verdict (1, nothing stamped) and the red counts as before.
unstarted_cut() {
  local pr project dir repo rc json
  [ "${4:--}" != - ] && [ "$(jq -r '.rerun_tries // "" | split(" ")[1] // ""' <<<"$2")" != "$3" ] &&
    [ "$(jq -r '.steps_read // ""' <<<"$2")" != "$3 $4" ] || return 1
  IFS=$'\x1f' read -r pr project < <(jq -r '[.pr // "", .project // ""] | join("\u001f")' <<<"$2")
  [ -n "$pr" ] && [[ "$pr" != *" "* ]] || return 1
  if [[ "$pr" == */*#* ]]; then repo=${pr%#*} dir=$(so_pr_dir "$pr" "$project")
  else repo='{owner}/{repo}' dir=$(project_repo_path "$project") || return 1; fi
  json=$(so_pr_view "$pr" "$dir" headRefOid,statusCheckRollup . 2>/dev/null) &&
    jq -e --arg h "$3" '.headRefOid == $h' <<<"$json" >/dev/null 2>&1 || return 1
  # jq -e: 0 infra, 1 a code red, 4 or 5 when pr_ci_steps printed nothing (gh could not read a job).
  printf '%s\n' "$json" | (cd "${dir:-.}" && pr_ci_steps "$repo") | jq -e "$CI_JQ"' infra' >/dev/null 2>&1
  rc=$?
  [ "$rc" != 0 ] || return 0
  [ "$rc" != 1 ] || agent-queue set "$1" "steps_read=$3 $4" >/dev/null
  return 1
}

# regate_wait <slug> <item json> <head> <red jobs> -- whether own_parked_pr leaves a red PR to its merge
# gate: true while every red job is the gate's own re-gate (pr-ci.sh pr_ci_regate) and the wait, stamped
# `regate_wait: <head> <epoch> <jobs>` at its first sight, is younger than DISPATCH_REGATE_HOURS. A
# re-gate red says main moved under a green gate, which only the gate's next run clears (train.py conduct
# re-gates a stale green); a fix-ci try finds nothing to fix and pushes a merge of main (21 of the last
# 40 playground heads given a try were that red, #3227 spent 7; 2026-11-29, ar-6427). The stamp holds the
# verdict, `-` for a code red, so the annotations are read once per head and set of red jobs; a re-gate
# red again at the same head (the gate ran and main had moved again) keeps its first epoch. Past the wait
# (a member the train dropped, which it never re-gates) the red reads FAIL and the fix-ci try counts.
regate_wait() {
  local h t j pr project dir rc now
  # A pr: of several PRs: its red jobs are the picked PR's (item_pr_state), whose repo the line does not say.
  [ -n "$PR_CI_REGATE" ] && [ "${4:--}" != - ] && [[ "$(jq -r '.pr // ""' <<<"$2")" != *" "* ]] || return 1
  read -r h t j < <(jq -r '.regate_wait // ""' <<<"$2")
  now=$(date +%s)
  if [ "$h" != "$3" ] || [ "$j" != "$4" ]; then
    IFS=$'\x1f' read -r pr project < <(jq -r '[(.pr // "" | split(" ")[0]), .project // ""] | join("\u001f")' <<<"$2")
    if [[ "$pr" == */*#* ]]; then pr_ci_regate "${pr%#*}" "$4"
    elif dir=$(project_repo_path "$project"); then (cd "$dir" && pr_ci_regate '{owner}/{repo}' "$4")
    else (exit 2); fi
    rc=$?
    # A read that failed (gh, or no checkout to read from) is no verdict: nothing is stamped, and this
    # pass counts the red as before, so an API that stays down costs the tries it did before ar-6427.
    [ "$rc" != 2 ] || return 1
    if [ "$rc" = 0 ]; then
      [ "$h" = "$3" ] && [[ "$t" =~ ^[0-9]+$ ]] || t=$now
    else t=-; fi
    agent-queue set "$1" "regate_wait=$3 $t $4" >/dev/null || return 1
    [ "$t" != - ] || return 1
    [ "$h" = "$3" ] || {
      agent-queue set "$1" "note=PR $pr waits on the merge gate's re-gate at ${3:0:12}: red only on main moving under its green gate; fix-ci takes it after ${DISPATCH_REGATE_HOURS}h" >/dev/null
      logline "queue item $1: PR $pr red at ${3:0:12} only on the merge gate's re-gate, left to the gate for ${DISPATCH_REGATE_HOURS}h"
    }
  fi
  [[ "$t" =~ ^[0-9]+$ ]] && [ $((now - t)) -lt $((DISPATCH_REGATE_HOURS * 3600)) ]
}

# queue_stall_held <slug> <item var> <head> -- whether own_parked_pr leaves a green PR parked for its merge queue:
# true while the item's last land try timed out in a stalled queue (agent-land store queue-stall-stamp:
# `queue_stall: <head> <base> <tip> <epoch>`), the base tip has not moved and the stamp is younger than
# DISPATCH_REGATE_HOURS (a PR that left the queue with nothing else merging is not held for good). Once the tip
# moves, the stamp clears and the try it spent is given back, once per head (`queue_stall_given: <head>`), so a
# slow queue that times a PR out again still counts toward its escalation. False with no stamp for this head, an
# expired one, or a tip read that fails: the try counts as before. A stall is the queue's red (ar-9179), never
# one land try and one board row per PR: on 2026-12-12 it filed 12 "land it or close it" rows for one cause.
queue_stall_held() {
  local -n qit=$2
  local h b t e pr project dir now n=1 rest="" give=()
  read -r h b t e < <(jq -r '.queue_stall // ""' <<<"$qit")
  [ -n "$t" ] && [ "$h" = "$3" ] || return 1
  IFS=$'\x1f' read -r pr project < <(jq -r '[(.pr // "" | split(" ")[0]), .project // ""] | join("\u001f")' <<<"$qit")
  if [[ "$pr" == */*#* ]]; then dir=$(so_pr_dir "$pr" "$project"); else dir=$(project_repo_path "$project"); fi || return 1
  # measured: 20 ls-remote reads of the GitHub origin from the workstation, 2026-12-15, p99 1.3s
  now=$(timeout 10 git -C "$dir" ls-remote origin "refs/heads/$b" 2>/dev/null | awk -v r="refs/heads/$b" '$2 == r { print $1 }')
  [ -n "$now" ] || return 1
  if [ "$now" = "$t" ]; then
    [[ "$e" =~ ^[0-9]+$ ]] && [ $(($(date +%s) - e)) -lt $((DISPATCH_REGATE_HOURS * 3600)) ] && return 0
  elif [ "$(jq -r '.queue_stall_given // ""' <<<"$qit")" != "$3" ]; then
    read -r n rest < <(jq -r '.land_tries // ""' <<<"$qit")
    [[ "$n" =~ ^[0-9]+$ ]] && [ "$n" -gt 0 ] || n=1
    give=("land_tries=$((n - 1))${rest:+ $rest}" "queue_stall_given=$3")
  fi
  agent-queue set "$1" queue_stall= "${give[@]}" >/dev/null || return 1
  qit=$(jq -c --arg v "$((n - 1))${rest:+ $rest}" --arg h "$3" --arg g "${#give[@]}" \
    'del(.queue_stall) | if $g != "0" then .land_tries = $v | .queue_stall_given = $h else . end' <<<"$qit")
  logline "queue item $1: PR $pr's queue stall at ${t:0:12} ended (${#give[@]} fields given back)"
  return 1
}

# pr_twin_owner <slug> <item json> -> the other live queue item that owns this one's PR: one queued or running
# that names any PR of this item's pr: (in its pr: or open_pr:), else the item in review queued
# first (slug order on a tie). Prints nothing when this item is the owner. `add --pr` refuses a twin
# (agent-queue add_owners, src/queue/addcheck.rs), but `set pr=` never does, so two items can park on one PR: ucp-486 and
# ucp-486-finish-landing both named #2127 and each got an owner (2026-11-29, ar-6427). A land step of the PR (its title,
# .local/lib/land-step.jq lands_pr) names it too: it cannot carry it in pr:, and a blocked session files one to land its
# item's PR behind the blocker, so a lander here would land around that hold (land-ar-9360-once-git-kblab-me-answers,
# ar-9523). A validate item reviews a PR it does not own (live_owner pr), and a bare pr: names no repo to match.
# Within a reap it picks from the reap's one read of the queue (REAP_SNAP), as live_validate does, and an owner
# found there that has since closed sends it to a live read (LIVE_STATES: core.sh).
pr_twin_owner() {
  local refs twin
  refs=$(jq -c '[.pr // "" | ascii_downcase | split(" ")[] | select(test("^[^/ ]+/[^/ ]+#[0-9]+$"))]' <<<"$2")
  [ "$refs" != '[]' ] || return 0
  if [ -n "${REAP_SNAP+x}" ]; then
    twin=$(pr_twin_pick "$1" "$refs" "$2" <<<"$REAP_SNAP")
    [ -n "$twin" ] || return 0
    if [[ "$(item_state "$twin")" =~ $LIVE_STATES ]]; then printf '%s\n' "$twin"; return 0; fi
  fi
  agent-queue list --json 2>/dev/null | pr_twin_pick "$1" "$refs" "$2"
}

# pr_twin_pick <slug> <refs json> <item json> -- pr_twin_owner's pick from stdin's queue items. A land step in review whose
# session is gone (session_live) and that holds no PR of its own owns nothing, so its parked item's second lander starts
# (ar-9850: ar-8863's step sat in review with no pr: and held its land try 2).
pr_twin_pick() {
  local snap s sess host gone=''
  snap=$(cat)
  while IFS=$'\t' read -r s sess host; do session_live "${sess#*:}" "${sess%%:*}" "$host" || gone+=" $s"; done < <(jq -rs --slurpfile refs <(printf '%s\n' "$2") "${LAND_STEP_JQ:?land-step.jq not loaded}"'
    .[] | select(.state == "review" and (.pr // "") == "" and (.open_pr // "") == "" and (. as $i | any($refs[0][]; . as $r | $i | lands_pr($r))))
    | [.slug, .session // "", .host // ""] | @tsv' <<<"$snap")
  jq -rs --arg s "$1" --arg gone "$gone " --slurpfile refs <(printf '%s\n' "$2") --arg q "$(jq -r '.queued // ""' <<<"$3")" "$LAND_STEP_JQ"'
    def words: [(.pr // ""), (.open_pr // "") | ascii_downcase | split(" ")[] | select(. != "")];
    [.[] | select(.slug != $s and ((" " + (.tags // "") + " ") | contains(" validate ") | not) and (.slug as $x | $gone | contains(" " + $x + " ") | not))
      | select(. as $i | any(words[]; . as $w | $refs[0] | any(. == $w)) or any($refs[0][]; . as $r | $i | lands_pr($r)))] as $on
    | (($on | map(select(.state | test("^(queued|running)$"))) | first)
       // ($on | map(select(.state == "review" and [(.queued // ""), .slug] < [$q, $s])) | sort_by([(.queued // ""), .slug]) | first))
    | .slug // empty' <<<"$snap"
}

# fix_human_escalated <stamp> <owner> <head> -- whether the `fix_human: <head> <owner>...` stamp (own_parked_pr
# writes it when an owner's tries are spent) quiets <owner> (fix or land) at PR head <head>. Prints the
# owners it names at that head, none when it is for another head (a push starts the count again). A stamp
# from before it named its owners (the head alone) was a fix-ci row: every live one was, 2026-11-17. The
# case table is tests/fixtures/fix-human-stamp.tsv, which hub-core's queue::fix_human_escalated reads too.
fix_human_escalated() {
  local h o
  read -r h o <<<"$1"
  [ -n "$h" ] && [ "$h" = "$3" ] || return 1
  echo "${o:-fix}"
  case " ${o:-fix} " in *" $2 "*) return 0 ;; esac
  return 1
}

# human_approves_pr <item json> -- rc 0 for a `legal-pr` or `auth-pr` item: a privacy or terms draft, which the human
# approves before it merges (ask VrW5JU), or an auth row of the human-merge list (hc-2205). fleet bench's prs.rs reads the same tags.
human_approves_pr() { jq -e '(" " + (.tags // "") + " ") | contains(" legal-pr ") or contains(" auth-pr ")' <<<"$1" >/dev/null; }

# human_merges_pr <item json> <owner> <color> [head] -- rc 0 when own_parked_pr gives the PR no lander: a green one stamped
# pr_owner human (agent-land workflow_gate, or a human_approves_pr item's start), or any one of a human_approves_pr item:
# its pr_owner reads fix after a fix-ci run, so the stamp alone would let a lander merge it, green or in conflict. Such
# an item's green PR gets its lander once the human answered approve on its merge ask at [head] (merge_approved), which
# own_parked_pr files (merge_ask) instead of leaving it parked with nobody asked (ar-10621: platform#1896 sat 28h green).
# A red one still gets fix-ci, which merges nothing, and so does one of such an item in conflict (own_parked_pr).
human_merges_pr() {
  if human_approves_pr "$1"; then
    [ "$2" = land ] || return 1
    [ "$3" = green ] && merge_approved "$1" "${4:-}" && return 1
    return 0
  fi
  [ "$3" = green ] && [ "$(jq -r '.pr_owner // ""' <<<"$1")" = human ]
}

# merge_approved <item json> <head> -- rc 0 when the merge ask the item records for <head> (`merge_ask: <id> <head>`,
# merge_ask) was answered approve by the human: agent-ask decision prints nothing for an ask the judge or an agent answered.
# The answer must be approve (or approved) and nothing else but case and closing punctuation ("Approve."): answer-names
# finds the word anywhere in free text, so "do not approve, fix the contact address" would read as approve and merge a
# PR the human declined (validate-ar-10621-08f723bf).
merge_approved() {
  local id at answer
  read -r id at <<<"$(jq -r '.merge_ask // ""' <<<"$1")"
  [ -n "$id" ] && [ -n "$2" ] && [ "$at" = "$2" ] && [ -n "$(ask_read decision "$id")" ] || return 1
  answer=$(sed -n 's/^answer: //p' <<<"$(ask_show "$id")")
  answer=${answer#in session: }
  [[ ${answer,,} =~ ^[[:space:]]*approved?[[:space:][:punct:]]*$ ]]
}

# stack_held <slug> <item json> -- own_parked_pr's fix-ci try waits: the item is after: a live item (queued,
# running, review), which its own session set to wait on the item fixing its base (fix-ci step 3), and the PR is
# red on nothing but checks red on its base too (base_red_only): that red is the base's, which the after: item is
# fixing, and a try each pass found nothing of the branch's to fix, spent its DISPATCH_FIX_TRIES and asked the
# human (ar-10115). A red of its own still gets fix-ci, so it is green when that item lands. Says it once on the
# item's note and once as a `parked` event naming the item, its row and its PR: a note is item-set, which
# coord-watch drops, so a held PR woke no coordinator (ar-10587). Fails when no after: item is live.
stack_held() {
  local a on='' pr note base project old
  for a in $(jq -r '.after // ""' <<<"$2"); do
    [[ ! "$(item_state "$a")" =~ ^(queued|running|review)$ ]] || { on=$a; break; }
  done
  [ -n "$on" ] || return 1
  base=$(base_red_only "$2") || return 1
  IFS=$'\x1f' read -r pr project old < <(jq -r '[.pr // "", .project // "", .note // ""] | join("\u001f")' <<<"$2")
  note="PR $pr red only on checks red on $base too, stacked: its fix-ci starts once $on closes ok"
  [ "$old" = "$note" ] || { agent-queue set "$1" "note=$note" >/dev/null; logline "queue item $1: $note"; dispatch_event parked "$project" "$note" --item "$1" --pr "$pr"; }
  return 0
}

# base_red_only <item json> -> the PR's base branch, when every check red on the item's GitHub PR (one pr:) is
# red by name at that branch's tip too: its latest check runs that failed or timed out, and its failed
# commit statuses. One read of the PR (baseRefName and its rollup, CI_JQ checks) and one of the base tip; a PR
# with a red of its own, a Forgejo PR, a pr: of several PRs, or a read that fails is no verdict (1), so the red
# gets its fix-ci try as before. Checks match by name, so a new failure inside a job the base fails too waits with them;
# that wait ends with the after: item and spends no try, and until then no try could show that check green anyway.
base_red_only() {
  local pr project dir repo rc=0 out base names red
  IFS=$'\x1f' read -r pr project < <(jq -r '[.pr // "", .project // ""] | join("\u001f")' <<<"$1")
  [ -n "$pr" ] && [[ "$pr" != *" "* ]] || return 1
  if [[ "$pr" == */*#* ]]; then repo=${pr%#*} dir=$(so_pr_dir "$pr" "$project" 2>/dev/null) || dir=''
  else repo='{owner}/{repo}' dir=$(project_repo_path "$project") || return 1; fi
  # rc 1: gh reads it; 0 is a Forgejo PR and anything else a forge that could not be read.
  so_ref_forgejo "$pr" "$dir" >/dev/null 2>&1 || rc=$?
  [ "$rc" = 1 ] || return 1
  out=$(so_pr_view "$pr" "$dir" baseRefName,statusCheckRollup "$CI_JQ"' .baseRefName, ([checks[]
    | select((.conclusion // .state // "") | test(red_re)) | .name // .context // "" | select(. != "")] | unique | .[])' 2>/dev/null) || return 1
  base=${out%%$'\n'*} names=${out#*$'\n'}
  [ -n "$base" ] && [ "$names" != "$out" ] && [ -n "$names" ] || return 1
  red=$(cd "${dir:-.}" && set -o pipefail &&
    gh api "repos/$repo/commits/$base/check-runs?filter=latest&per_page=100" --paginate \
      --jq '.check_runs[] | select(.conclusion == "failure" or .conclusion == "timed_out") | .name' &&
    gh api "repos/$repo/commits/$base/status" --jq '.statuses[] | select(.state == "failure" or .state == "error") | .context') 2>/dev/null || return 1
  [ -n "$red" ] && ! grep -vxFq -f <(printf '%s\n' "$red") <<<"$names" || return 1
  echo "$base"
}

# stamp_workflow_scope <item json> <pr> <array name> -- appends tags=<the item's tags and needs:workflow-scope> to that array, when its GitHub PR changes
# .github/workflows and the tag is not there yet (a needs:workflow-scope tag places it on a host whose gh token holds
# the scope); nothing otherwise. <pr> is "<owner>/<repo>#<n>" or a number of the item's own project repo. The list is
# so_gh_pr_files (the files API, a too-big diff read from the project's checkout), one gh call a requeue, never a
# pass; a list it cannot read, or an item it could not read, stamps nothing and says why in the log (so_gh_pr_files names its reason).
stamp_workflow_scope() {
  local pr=$2 n=${2##*#} repo dir files
  local -n into=$3
  dispatch_store item-tag needs:workflow-scope <<<"$1" && return 0
  [ -z "$(pr_fj "$1" "$pr")" ] || return 0
  jq -e '.slug // empty' >/dev/null 2>&1 <<<"$1" || { logline "stamp_workflow_scope: no item read for PR $pr, so needs:workflow-scope is not stamped"; return 0; }
  dir=$(so_pr_dir "$pr" "$(jq -r '.project // ""' <<<"$1")" 2>/dev/null) || dir=''
  if [[ "$pr" == */*#* ]]; then repo=${pr%#*}
  else repo=$(url_repo "$(git -C "${dir:-/nonexistent}" remote get-url origin 2>/dev/null)"); fi
  [[ "$repo" == */* ]] || { logline "stamp_workflow_scope: PR $pr names no repo here, so needs:workflow-scope is not stamped"; return 0; }
  files=$(so_gh_pr_files "$repo" "$n" "$dir" "$(so_repo_remote "$dir" "$repo")") ||
    { logline "stamp_workflow_scope: the files of PR $pr could not be read (${files##*$'\n'}), so needs:workflow-scope is not stamped"; return 0; }
  grep -q '^\.github/workflows/' <<<"$files" || return 0
  into+=("tags=$(jq -r '[(.tags // "" | select(. != "")), "needs:workflow-scope"] | join(" ")' <<<"$1")")
}

# pr_open_at_filing <slug> <item json> <head> -- rc 0 when gh, asked live now, still reads the item's PR open at <head>. A PR can
# merge between the pass's read of it and the escalation's filing: #5147 merged at 09:26:17Z and its row was filed at 09:30:37Z
# (ar-8797). A PR no longer open at this head, or one gh cannot read, asks nothing: the next pass settles the merge or
# the push, and an ask posted on a guess is the fault.
pr_open_at_filing() {
  local live lstate lhead
  live=$(item_pr_state "$1" "$2" 2>/dev/null) || live=''
  read -r lstate _ lhead _ <<<"$live"
  [ "$lstate" = OPEN ] && [ -n "${lhead#-}" ] && [ "${lhead#-}" = "${3#-}" ] && return 0
  logline "queue item $1: PR read ${lstate:-unreadable} at ${lhead:0:12} just before its escalation, not filed (the pass read it OPEN at ${3:0:12})"
  return 1
}

# parked_twin <slug> <item json> <pr> <note> <color> <head> -- own_parked_pr's one owner per PR: rc 0 when another live
# item outranks this one on its PR (pr_twin_owner), which then stays in review, said once in its note.
parked_twin() {
  local twin
  twin=$(pr_twin_owner "$1" "$2")
  [ -n "$twin" ] || return 1
  [ "$4" = "PR $3 is worked by queue item $twin" ] || {
    agent-queue set "$1" "note=PR $3 is worked by queue item $twin" >/dev/null
    logline "queue item $1: PR $3 $5 at ${6:0:12}, left to queue item $twin, which owns it"
  }
  return 0
}

# REAP_PR_JOBS: the PR reads reap_prs runs at once. One at a time, about 0.7 s each, the reads of 53 parked
# PRs took 41 s of a 159 s reap sessions step on razer-laptop (2026-12-14, ar-9642).
: "${REAP_PR_JOBS:=8}"   # mechanism: enough reads at once to take a reap's PRs in seconds, few enough for one gh token

# reap_prs <queue list> -> "<ref>\t<PR_STATE line>" for the PR of each review item that names one (owner/repo#N, no
# merged:), each ref read once, REAP_PR_JOBS at a time. reap_once keeps them in PR_SNAP for settle_item's read
# alone (pr_snap_line); every other reader of a PR reads it live (item_pr_state). A read that fails prints nothing, so its item reads live.
reap_prs() {
  local refs=()
  mapfile -t refs < <(jq -r 'select(.state == "review" and (.merged // "") == "" and ((.pr // "") | test("^[^/ ]+/[^/# ]+#[0-9]+$")))
    | [.pr, .project // ""] | @tsv' <<<"$1" 2>/dev/null | awk -F'\t' '!seen[$1]++')
  [ ${#refs[@]} -gt 0 ] || return 0
  fan_out "$REAP_PR_JOBS" pr_snap_ref -- "${refs[@]}" 2>/dev/null || :
}
# pr_snap_ref "<ref>\t<project>" -> pr_snap_read of that pair, one reap_prs job.
pr_snap_ref() { pr_snap_read "${1%%$'\t'*}" "${1#*$'\t'}"; }

# pr_live_line <ref> <project> -> the PR_STATE line of one owner/repo#N, read live as item_pr_state reads a single ref.
pr_live_line() { so_pr_view "$1" "$(so_pr_dir "$1" "$2")" "$PR_STATE_JSON" "$PR_STATE_JQ"; }

# pr_snap_read <ref> <project> -> "<ref>\t<PR_STATE line>"; prints nothing when the read fails, or reads an open PR's
# mergeable UNKNOWN: GitHub reads that while it recomputes after each push to the base, so the item reads live and
# own_parked_pr routes a conflict on that read (ar-9893: on a base that moves every few minutes, 37 of 94 skips in 36h).
pr_snap_read() {
  local line
  line=$(pr_live_line "$1" "$2") && [ -n "$line" ] || return 0
  [[ ! "$line" =~ ^OPEN( [^ ]+){3}\ UNKNOWN( |$) ]] || return 0
  printf '%s\t%s\n' "$1" "$line"
}

# pr_snap_line <ref> -> the reap's prefetched line for <ref> (reap_prs) when it reads OPEN or MERGED, rc 1 otherwise.
# A merge is final; a CLOSED PR is read live, since one reopened since would fail its item.
pr_snap_line() {
  [ -n "$1" ] && [[ "${PR_SNAP[$1]:-}" == OPEN\ * || "${PR_SNAP[$1]:-}" == MERGED\ * ]] || return 1
  printf '%s\n' "${PR_SNAP[$1]}"
}

# pr_snap_live <slug> <item json> -- rc 0 when the item's PR reading did not come from the reap's prefetch, or a live
# read prints the same line; else 1, logged, and the next pass acts on its own read. own_parked_pr asks it before it
# requeues an item or reruns its jobs, since the prefetch is up to one reap old. A confirmed reading leaves PR_SNAP, so a
# second ask for the same PR in this reap reads live once, not twice. A live mergeable of UNKNOWN (GitHub recomputing
# after a base push) agrees with the prefetch's, as no live read did before ar-9642 (ar-9893: 9 of 94 skips in 36h).
pr_snap_live() {
  local pr project snap live s l
  IFS=$'\t' read -r pr project < <(jq -r '[.pr // "", .project // ""] | @tsv' <<<"$2" 2>/dev/null)
  snap=$(pr_snap_line "$pr") || return 0
  live=$(pr_live_line "$pr" "$project" 2>/dev/null) || live=''
  read -ra s <<<"$snap"; read -ra l <<<"$live"
  [ "${l[4]:-}" != UNKNOWN ] || l[4]=${s[4]:-}
  [ "${l[*]}" != "${s[*]}" ] || { unset 'PR_SNAP[$pr]'; return 0; }
  logline "queue item $1: PR $pr read ${live:-unreadable} live, ${snap} at the reap's start; left for the next pass"
  return 1
}

# own_parked_pr <slug> <session> <item json> <head oid> <ci> [mergeable] [red runs] [red jobs] -- a review item whose session is gone
# gets an owner once its PR checks finish, since nothing else restarts a parked PR. Red (ci FAIL): a
# fix-ci session (16 of 20 parked PRs were red on 2026-11-09). Green (ci PASS): a GitHub PR first gets a headless
# agent-land with no session (headless_land), then, once that ends without landing it, a lander that lands
# or closes it (land_brief), since a headless tier-3 run is --pr-only and fix-ci moves its
# item back here without merging: 26 sat in review on 2026-11-12, 11 of them green. In conflict with
# its base (CONFLICTING), whatever its checks read: the lander too, told to merge the base in first,
# since GitHub runs no pull_request checks on a PR it cannot merge, so it would wait with no owner
# (ar-3741: a stalled session's window closes onto its PR). It goes back to
# queued/ (--if review) as a oneshot stamped `<fix|land>_tries: <n> <head>[ conflict]` and `pr_owner`, which
# item_brief reads, and the next pass starts it behind every gate a queued item waits on (agent-hold,
# the weekly pace, load, the run gate). DISPATCH_FIX_TRIES tries of each, then one ask (ask_stuck, keyed by the
# item's cause, else the PR, so a second item on that cause joins it) holds the item queued/ on that ask until the human
# answers, and the answer starts it with the decision (an answer the judge gave at post at once: park_on_ask); dispatch files no row about its own item (ar-9811).
# A second ask at one head is an approval: the judge answers a gate with its recommend (retry) inside the post, so a
# head that retry did not fix would loop with nobody deciding (ar-9893). The item is stamped `fix_human: <head> <owner>...` (the name kept: hub-core reads it); a head that
# moves after that ask (a push) starts the count again. The stamp quiets only the owners it
# names, so a head whose fix-ci tries were spent and that later reads green still gets a lander,
# and the reverse (#2182 sat in review green with nobody on it). A lander that asks the human is held
# on its ask by settle_item before this runs. A session reap cannot witness (`unrecorded`, a cloud run)
# is never read as gone here. A red that is only the merge gate's re-gate waits on the gate (regate_wait),
# and an item that another live item outranks on the same PR (pr_twin_owner) gets no owner. A red PR whose item is
# after: a live item gets no fix-ci try while its every red check is red on its base too (stack_held, ar-10115).
# The ask is posted only when pr_open_at_filing's live gh read still finds the PR open at that head.
own_parked_pr() {
  local slug=$1 it=$3 head=$4 kind=gate owner verb color cause tries human howners esc open pr project note where why='' clear=()
  # INFRA (PR_STATE_JQ, or a FAIL of jobs that ran no step or stopped at the image pull, unstarted_cut):
  # the runners' red, where fix-ci finds nothing to fix (2026-11-25: #3516, #3538 and #3576 spent two
  # tries each, every job cancelled at ~617s). Its failed jobs are rerun once per head (infra_rerun); a
  # head already rerun reads FAIL, so a job the code hangs still reaches fix-ci.
  if [ "$5" = INFRA ] || { [ "$5" = FAIL ] && [ "$2" != unrecorded ] && unstarted_cut "$slug" "$it" "$head" "${8:--}"; }; then
    [ "$2" = unrecorded ] || { pr_snap_live "$slug" "$it" && ! infra_rerun "$slug" "$it" "$head" "${7:--}"; } || return 0
    set -- "$1" "$2" "$3" "$4" FAIL "${6:-}" "${7:-}" "${8:-}"
  fi
  # cause: the requeue's cause on the run's outcome (MOVE_CAUSES): a green PR's lander merges the run's
  # diff unchanged, so that run is filed unrated (land); a red or conflicting PR rates as redo.
  case "${6:-}:$5" in
  CONFLICTING:*) owner=land verb=land color='in conflict with its base' why=' conflict' cause=conflict; ! human_merges_pr "$it" land "" || owner=fix verb=fix-ci ;;
  *:FAIL) owner=fix verb=fix-ci color=red cause=fix-ci ;;
  *:PASS) owner=land verb=land color=green cause=land ;;
  *) return 0 ;;
  esac
  # A green PR whose workflow change is a secret, permission or gate-guard edit is the human's to merge (agent-land workflow_gate stamps
  # pr_owner: human); a red one still gets fix-ci and a conflicting one a lander, whose landing merges the base in and parks it here again, except a
  # legal-pr or auth-pr one, whose conflict fix-ci owns above: it lands nothing, and the human cannot merge a conflict either (ar-9893: platform#1896 sat with no owner); green, it gets a merge ask (merge_ask, ar-10621).
  ! human_merges_pr "$it" "$owner" "$color" "$head" || { merge_ask "$slug" "$it" "$head" "$color" "$2"; return 0; }
  # A green critical PR waiting on its validate item has a lander: that item's session (agent-land validate_gate).
  [ "$color" != green ] || [ -z "$(live_validate "$slug" "$it")" ] || return 0
  [ -n "$head" ] && [ "$2" != unrecorded ] && { [ "$cause" != fix-ci ] || ! stack_held "$slug" "$it"; } || return 0
  case $cause in fix-ci) ! regate_wait "$slug" "$it" "$head" "${8:--}" || return 0 ;; land) ! queue_stall_held "$slug" it "$head" || return 0 ;; esac
  IFS=$'\x1f' read -r tries human pr project note < <(jq -r --arg f "${owner}_tries" '[.[$f] // "", .fix_human // "", .pr, .project // "", .note // ""] | join("\u001f")' <<<"$it")
  tries=${tries%% *}
  [[ "$tries" =~ ^[0-9]+$ ]] || tries=0
  # Owners printed: the stamp is for this head, whether or not it names $owner; none: no stamp, or another head's. Stamped and out of tries, it waits while an ask for it is open (or unread); with none it asks again, as an approval, when it recorded one, else a first ask: ask_stuck records each ask it posts, so a stamp with none is a row's from before ar-9811, which nothing ever released (ar-9901).
  howners=$(fix_human_escalated "$human" "$owner" "$head") && esc=1 || esc=''
  if [ -n "$howners" ]; then
    [ -z "$esc" ] || [ "$tries" -lt "$DISPATCH_FIX_TRIES" ] || { open=$(item_ask "$slug" "$it") && [ -z "$open" ] && howners=$(xargs <<<"${howners/"$owner"/}") && { [ -z "$(jq -r '.ask // ""' <<<"$it")" ] || kind=approval; }; } || return 0
    # A head-only stamp goes back written out in full, so the item names its owners.
    clear=("fix_human=$head $howners")
  elif [ -n "$human" ]; then tries=0 howners='' clear=(fix_human= fix_tries= land_tries= queue_stall= queue_stall_given=)
  fi
  # One owner per PR (parked_twin); a reading from the reap's prefetch is confirmed live before it acts (pr_snap_live).
  parked_twin "$slug" "$it" "$pr" "$note" "$color" "$head" && return 0
  pr_snap_live "$slug" "$it" || return 0
  if [ "$tries" -lt "$DISPATCH_FIX_TRIES" ]; then
    [ "$color" != green ] || ! headless_land "$slug" "$it" "$pr" "$head" || return 0
    # A tier-3 lander runs on claude: agent-land's Review line comes from /code-review high, which a headless harness cannot run.
    [ "$owner" != land ] || [ "$(item_tier "$it")" != 3 ] || clear+=(agent=claude); stamp_workflow_scope "$it" "$pr" clear
    agent-queue set "$slug" "${owner}_tries=$((tries + 1)) $head$why" "pr_owner=$owner" mode=oneshot "${clear[@]}" \
      "note=PR $pr $color at ${head:0:12}; $verb try $((tries + 1)) of $DISPATCH_FIX_TRIES" >/dev/null || return 0
    agent-queue move "$slug" queued --cause "$cause" --if review >/dev/null || return 0
    logline "reaped $2: queue item $slug requeued for $verb, PR $pr $color at ${head:0:12} (try $((tries + 1)) of $DISPATCH_FIX_TRIES)"
    dispatch_event requeued "$project" "PR $color with nobody on it: $verb try $((tries + 1))" --item "$slug" --id "$(chain_row_key "$it")" --pr "$pr" --sha "$head"
    echo "$verb queue item $slug (PR $pr $color at ${head:0:12}, try $((tries + 1)) of $DISPATCH_FIX_TRIES)"
    return 0
  fi
  # The ask (ask_stuck): pr_open_at_filing's live read comes first, then the stamp, so a failed write never asks
  # twice; a post no ask took puts the stamp back to what it was, so the next pass asks again.
  pr_open_at_filing "$slug" "$it" "$head" && agent-queue set "$slug" "fix_human=$head${howners:+ $howners} $owner" >/dev/null || return 0
  local repo=${pr%%#*} park said="PR $pr is $color at ${head:0:12} after $tries $verb tries"
  if ! where=$(ask_stuck "$slug" "$it" "$(dispatch_store item-cause --fallback "pr-${repo##*/}-${pr##*#}" <<<"$it")" "PR $pr is $color after $tries $verb tries; retry it with your direction, or close it?" "$said" "$kind"); then
    agent-queue set "$slug" "fix_human=$human" >/dev/null; logline "queue item $slug: $said, and no ask took it ($where); the next pass asks again"; return 0
  fi
  # Held on it at once (park_on_ask: queued/ with the ask's hold tag, its PR kept); one the move refused stays in review for settle_item.
  park=$(park_on_ask "$slug" "$said; $where" review) || { agent-queue set "$slug" "note=$said; $where" >/dev/null; park="left in review"; }
  logline "queue item $slug: $said, $where, $park"
  echo "asked about queue item $slug ($said, $where, $park)"
}

# headless_land <slug> <item json> <pr> <head> -- a green parked PR is landed by agent-land with no lander session: 21
# lander sessions on 15 items (47 USD in 7 days to 2026-12-11) only ran agent-land on a PR already green (ar-9032,
# ar-9102). agent-land starts as the transient user service fleet-land-<slug> (dispatch_land), the item is stamped
# `headless_land: <head> <host>`, and this returns 0 at once: a merge-queue landing waits p50 973 s, p99 5263 s, past
# any reap's lock (#5698 ran it inline and closed). agent-land moves the item to done itself, or parks it on its
# validate item. While that unit is active on this host, a later reap returns 0 here, so no lander starts on the PR
# it lands, even once its head moves (agent-land merging its base up). The unit gone with the stamp on this head (it
# ended without landing), or stamped on another host, which this host cannot read: 1, said in the log, and the
# lander requeue runs as before, so one headless try per head and no time limit. Also 1, with no start, for a
# Forgejo PR, a bare number or a split item (agent-land clones only GitHub; a split item's final landing is
# settle_partial's), a forge pr_fj cannot read, and when the stamp or the unit's start fails (no user manager). The
# stamp goes first, so a started unit always has one and the bound holds. A start is gated as a session's is: none
# under the dispatch hold or this machine's own load (machine_why: agent-land's overlay_gate runs bats here), and
# one a pass, so a backlog of green PRs (11 on 2026-11-12) adds one unit a pass while the load reads under the pace,
# never all at once. Held, it returns 0 and says why: the PR stays parked with no lander, and the next pass asks
# again. Under this machine's load with a fleet worker open (remote_open), it returns 1 with no stamp instead, so
# a lander placed on that worker lands it now, as machine_here_why lets any session start there.
headless_land() {
  local slug=$1 it=$2 pr=$3 head=$4 unit="fleet-land-$1" stamp host why fj plan=()
  [[ "$pr" == */*#* ]] && [ -z "$(jq -r '.partial // ""' <<<"$it")" ] || return 1
  # A forge pr_fj cannot read (its rc past 2) is never read as GitHub (pr_fj_unread): the lander's brief says so.
  fj=$(pr_fj "$it" "$pr") && [ -z "$fj" ] || return 1
  host=$(hostname -s 2>/dev/null) || host=$(hostname)
  stamp=$(jq -r '.headless_land // ""' <<<"$it")
  # The unit, not the stamp, says it runs: a stamp write that failed after the start leaves no stamp on a live unit.
  ! systemctl --user is-active --quiet "$unit" 2>/dev/null || return 0
  if [ "${stamp%% *}" = "$head" ]; then
    logline "queue item $slug: headless agent-land of PR $pr at ${head:0:12} (unit $unit on ${stamp#* }) ended without landing it, or runs on that host where this reap cannot see it ($(journalctl --user -u "$unit" -n 1 -o cat --no-pager 2>/dev/null | tail -n 1)); a lander session takes it"
    return 1
  fi
  # This machine's load with a worker open: a lander placed there lands it now, as before (machine_here_why). The
  # reap runs before pass_room's probe_hosts, so the workers are probed here, once a reap, only when the load holds.
  if ! why=$(stage_held dispatch) && why=$(machine_why) && [ -n "$why" ] &&
    { [ "${#HOST_PROBE[@]}" -gt 0 ] || probe_hosts; } && remote_open; then
    logline "queue item $slug: PR $pr green at ${head:0:12} goes to a lander on an open worker, not headless here: $why"
    return 1
  fi
  [ -n "$why" ] || [ -z "${headless_started:-}" ] || why="this pass started its one headless land"
  if [ -n "$why" ]; then
    logline "queue item $slug: PR $pr green at ${head:0:12} waits for its headless agent-land, no lander: ${why#held: }"
    return 0
  fi
  agent-queue set "$slug" "headless_land=$head $host" "note=PR $pr green at ${head:0:12}; landing headless (unit $unit on $host)" >/dev/null || {
    logline "queue item $slug: headless agent-land of PR $pr at ${head:0:12} not started: its headless_land stamp did not write, so a lander session takes it"
    return 1
  }
  eval "plan=($(plan_land_args "$it"))"
  dispatch_land "$unit" "${pr##*#}" --repo "${pr%#*}" --item "$slug" "${plan[@]}" || {
    logline "queue item $slug: headless agent-land of PR $pr at ${head:0:12} did not start (systemd-run --user --unit $unit), so a lander session takes it"
    return 1
  }
  headless_started=1
  logline "queue item $slug: PR $pr green at ${head:0:12}, landing headless by agent-land in unit $unit, no lander session"
  echo "landing queue item $slug headless (PR $pr green at ${head:0:12}, unit $unit)"
}

# dispatch_land <unit|-> <agent-land args...> -- dispatch's one call into agent-land, a ratcheted edge between two
# actors (.config/shape-grow/coupling.conf). `-` runs it here and returns its exit (cmd_direct_land). A unit name
# starts it as that transient user service and returns once it started (headless_land): its own unit, so it outlives
# the pass's oneshot unit, which kills its cgroup at exit. It runs from /, so agent-land works in its own clone, with
# this PATH and none of the caller's session variables, so a pass run by hand from a session claims nothing for it.
dispatch_land() {
  local unit=$1 run=()
  shift
  [ "$unit" = - ] || run=(systemd-run --user --unit "$unit" --collect --quiet -p WorkingDirectory=/ "--setenv=PATH=$PATH" --)
  "${run[@]}" agent-land "$@"
}

# adopt_due -- a watch of ADOPT_WATCHES (agent-queue store adopt-watches, fleet src/queue/redclose.rs) reads TRIP and has probed since the last adoption ($DIR/adopt-prs).
# A session that ends without landing its PR emits nothing, so the watch's probe is the one signal, and
# one adoption a probe keeps this to the watch's cadence with no timer of its own. agent-land's recheck after it lands an
# adopted PR (its watch-gate store op) counts as a probe: a pass then adopts only PRs no item names yet.
adopt_due() {
  local w
  for w in $(agent-queue store adopt-watches); do [ "$(cat "$ADOPT_WATCH_DIR/$w.state" 2>/dev/null)" = TRIP ] && [ "$ADOPT_WATCH_DIR/$w.lastrun" -nt "$DIR/adopt-prs" ] && return 0; done; return 1
}

# adopt_task <ref> <title> -> the task of an item cmd_adopt_prs files: what land_brief and fix_ci_brief
# say, in one line, for the row it files and for a start that reads it before its stamps are set.
adopt_task() {
  printf 'chore(review): land or close stranded PR %s\n\n' "$1"
  printf 'PR %s (%s) sat idle with no queue item, and its session has ended. Land it (fix-ci on a red or a conflict, then agent-land), or close it with a one-line comment naming what superseded it. Never close one whose branch holds work not on its base.\n' "$1" "$2"
}

# adopt_ref <fleet-bench ref> <url> -> the ref an adopt item records: a GitHub PR's as it is, a Forgejo PR's bare
# owner/repo#N, as every Forgejo item records it (fleet-bench keeps the host, host/owner/repo#N, so the GitHub mirror's
# same number is a different PR); rc 1 for a PR on neither forge or no ref.
adopt_ref() {
  if [[ "$1" == */*/*#* ]]; then printf '%s\n' "${1#*/}"
  elif [[ "$2" == https://github.com/* ]]; then printf '%s\n' "$1"
  else return 1; fi
}

# adopt_head <fleet-bench ref> <bare ref> <project> -> the PR's head sha, read by so_pr_view where so_ref_forgejo says,
# as the briefs and agent-land read the bare ref; rc 1 with why on stdout when it is not read. A Forgejo PR whose bare
# ref no remote of the checkout or the project map resolves to its repo is not read: its owner would work the GitHub
# mirror's same-numbered PR, so it waits for the remote or the map to name it.
adopt_head() {
  local dir head
  dir=$(so_pr_dir "$2" "$3")
  [ "$1" = "$2" ] || [ "$(so_ref_forgejo "$2" "$dir" 2>/dev/null)" = "${1%#*}" ] ||
    { echo "neither a remote of ${dir:-no checkout} nor the project map names ${1%#*}, so its bare ref would read another forge"; return 1; }
  head=$(so_pr_view "$2" "$dir" headRefOid .headRefOid 2>/dev/null) && [ -n "$head" ] || { echo "its forge did not give its head"; return 1; }
  printf '%s\n' "$head"
}

# cmd_adopt_prs [--dry-run] -- give each stranded or blocked PR that no queue item names the owner own_parked_pr
# gives a parked one: a queued oneshot item stamped pr:, pr_owner and `<owner>_tries: 1 <head>[ conflict]`,
# so item_brief hands its session land_brief (green, or in conflict with its base) or fix_ci_brief (red),
# and once that session parks it in review/, own_parked_pr's tries and escalation carry it. On 2026-11-28
# 34 of the 43 stranded PRs had no item, and only a red session working the whole pile by hand ever
# owned one, so the pile grew back after each (ar-4011). A blocked PR (idle past pr_blocked_h_max on a conflict or a
# red) is the same PR sooner, and pr-blocked tripped on it with nobody to own it (ar-9893). A GitHub PR, or a Forgejo
# one, which fleet-bench names host/owner/repo#N: its item records the bare owner/repo#N, as every Forgejo item does
# (ar-9902). A PR on neither forge is left alone. A PR whose item (pr-<owner>-<repo>-<N>) exists in any state has had
# its owner: it stays on the watch for a red session, never adopted twice. Once it queues any owner it rechecks
# each of ADOPT_WATCHES (adopt_recheck), as agent-land does on an adopted PR's merge (its watch-gate store op).
cmd_adopt_prs() {
  local dry='' prs full ref url checks mergeable title class repo project slug owner why head it out rc as=() adopted=''
  case "$*" in
  '') ;;
  --dry-run) dry=1 ;;
  *) say "usage: fleet-dispatch adopt-prs [--dry-run]"; return 2 ;;
  esac
  # Before the read, so a read that fails waits for the next probe too, never every pass.
  [ -n "$dry" ] || { mkdir -p "$DIR" && touch "$DIR/adopt-prs"; }
  prs=$(fleet-bench prs --json 2>/dev/null | jq -r '.prs[] | select((.class == "stranded" or .class == "blocked") and .owner == null)
      | [.ref, .url // "", .checks // "", .mergeable // "", (.title // "" | gsub("[\r\n\u001f]+"; " ")), .class] | join("\u001f")') ||
    { say "adopt-prs: fleet-bench prs could not be read, so no PR was adopted"; return 1; }
  while IFS=$'\x1f' read -r full url checks mergeable title class; do
    ref=$(adopt_ref "$full" "$url") || continue
    # The same choice as own_parked_pr: a conflict needs its base merged in first, whatever its checks read.
    why=''
    case "$mergeable:$checks" in
    CONFLICTING:*) owner=land why=' conflict' ;;
    *:FAILURE | *:ERROR) owner=fix ;;
    *:SUCCESS) owner=land ;;
    *) continue ;;   # checks still running or none: nothing to own yet
    esac
    repo=${ref%#*}
    project=$(project_of_repos_json "${repo#*/}" 2>/dev/null | jq -r '.[]' 2>/dev/null)
    # The resolver hands back the bare name when no project claims it: a project with no checkout here has no session to own it.
    [ -n "$project" ] && [ -n "$(project_repo_path "$project")" ] || { logline "adopt-prs: PR $ref is $class, but no project here maps its repo"; continue; }
    # An off project gets no session from a probe either: its PR waits for the human or the project's return. A
    # backfill project's PR is adopted (BACKFILL_OPEN): its work already started, and only new rows wait.
    [ -z "$(BACKFILL_OPEN=1 off_project "$project")" ] || { logline "adopt-prs: PR $ref is $class, but $(off_project "$project")"; continue; }
    slug=$(pr_item_slug "$repo" "${ref##*#}"); [ -z "$(item_state "$slug")" ] || continue
    if [ -n "$dry" ]; then
      echo "would adopt $ref as $slug (${owner/fix/fix-ci}$why)"; continue
    fi
    head=$(adopt_head "$full" "$ref" "$project") ||
      { logline "adopt-prs: PR $full is $class, but $head; the next probe tries again"; continue; }
    rc=0
    out=$(adopt_task "$ref" "$title" | AGENT_QUEUE_START=0 agent-queue add \
      --project "$project" --slug "$slug" --tags adopt --from auto:adopt 2>&1) || rc=$?
    # A refusal (5 a board-only add, 6 a board refusal) is this PR's alone: the next PR is still tried.
    [ "$rc" -eq 0 ] || { say "adopt-prs: could not queue $slug for $ref: ${out##*$'\n'}"; continue; }
    it=$(agent-queue show "$slug" --json 2>/dev/null) || it='{}'
    # A tier-3 lander runs on claude, as own_parked_pr's does: agent-land asks it for /code-review high.
    as=()
    [ "$owner" != land ] || [ "$(item_tier "$it")" != 3 ] || as=(agent=claude)
    stamp_workflow_scope "$it" "$ref" as
    AQ_PR_PROVEN=1 agent-queue set "$slug" "pr=$ref" "pr_owner=$owner" "${owner}_tries=1 $head$why" mode=oneshot "${as[@]}" \
      "note=PR $ref $class with no item; ${owner/fix/fix-ci} try 1 of $DISPATCH_FIX_TRIES" >/dev/null ||
      { say "adopt-prs: queued $slug but could not stamp its PR $ref, so it is cancelled"
        agent-queue move "$slug" done --status cancelled --why "adopt-prs could not stamp its PR $ref" >/dev/null; continue; }
    logline "adopt-prs: queued $slug to ${owner/fix/fix-ci} $class PR $ref"
    dispatch_event requeued "$project" "$class PR with no item: ${owner/fix/fix-ci} try 1" --item "$slug" --id "$(chain_row_key "$it")" --pr "$ref" --sha "$head"
    echo "adopted $ref as $slug (${owner/fix/fix-ci})"; adopted=1
  done <<<"$prs"
  [ -z "$adopted" ] || adopt_recheck
}

# adopt_recheck -- recheck each of ADOPT_WATCHES now that adopt-prs queued owners, so the TRIP of the probe that made it
# due drops the PRs they own within the recheck, not at the next probe. Why: adopt-prs owned platform#1809 and
# .dotfiles#6074 at 19:52Z, pr-stranded kept the TRIP of its 19:43Z probe, and triage at 20:18Z reopened ar-10386 for
# PRs already owned. It runs as its own transient unit, so the pass never holds its lock through the rechecks (one took
# 13 s with the Sentinel lock free, 2026-12-18, and a held Sentinel lock waits longer), and the unit outlives the
# pass's oneshot cgroup, as dispatch_land's does. The unit touches the adopt stamp after the rechecks, so they are no
# new probe for adopt_due. A unit still running from an earlier pass makes the start fail: that recheck covers this one.
adopt_recheck() {
  systemd-run --user --unit=fleet-dispatch-adopt-recheck --collect --quiet --property=WorkingDirectory=/ "--setenv=PATH=$PATH" -- bash -c \
    'for w in $1; do watch-companion-loop recheck "$w" >/dev/null 2>&1; done; touch "$2"' _ "$(agent-queue store adopt-watches)" "$DIR/adopt-prs" >/dev/null 2>&1 ||
    logline "adopt-prs: the recheck of the adopt watches did not start (its unit still running, or no user systemd), so the next probe reads them"
}

# pr_event <ledger> -> what the PR of a why=pr ledger (its pr=<owner>/<repo>#<N>) did, read from the PR store
# (schedules-sync prs): merged, closed (without a merge), red (open, every run on its head finished and one
# failed: --checks FAIL) or wait (open with checks pending, passing or none, or a store that cannot say, which
# the next pass reads again). The open list alone is asked for checks: --checks joins every listed PR's head.
pr_event() {
  local pr repo n st
  pr=$(sed -n '/^pr=/{s///p;q;}' "$1")
  [[ "$pr" =~ ^(.+)#([0-9]+)$ ]] || { echo wait; return 0; }
  repo=${BASH_REMATCH[1]} n=${BASH_REMATCH[2]}
  # bounded: a number, flag or timestamp
  st=$(schedules-sync prs "$repo" 2>/dev/null | jq -r --argjson n "$n" 'map(select(.number == $n)) | first | .state // empty' 2>/dev/null)
  case $st in
    MERGED) echo merged ;;
    CLOSED) echo closed ;;
    OPEN) st=$(schedules-sync prs "$repo" --state open --checks 2>/dev/null |
                 # bounded: a number, flag or timestamp
                 jq -r --argjson n "$n" 'map(select(.number == $n)) | first | .ci // empty' 2>/dev/null)
          if [ "$st" = FAIL ]; then echo red; else echo wait; fi ;;
    *) echo wait ;;
  esac
}

# unpark_pr_waits -- resume each session parked on its PR (ledger why=pr, claude-acct park --why pr), oldest
# park first, once pr_event reads its PR merged, closed or red, and at no other time; the resume prompt names
# the event (claude-acct unpark --event). Every other why is left alone: preempt is unpark_preempted's, park,
# budget and human never this pass's. A dispatch hold holds it, and each resume takes one from the shared wake
# budget (agent-core wake), the rest waiting for a later pass; a failed resume is noted in PR_WAIT_FAILED and not
# retried for the same park and event. It runs in each pass beside unpark_preempted and in
# each kick round (kick_start), which schedules-sync wakes on a PR's merge, close or red head (dispatch_wake).
unpark_pr_waits() {
  local ledgers f key ev pr out tried
  ledgers=$(parked_by pr)
  [ -n "$ledgers" ] || return 0
  ! stage_held dispatch >/dev/null || return 0
  while IFS=$'\t' read -r _ f; do
    key=${f##*/}
    ev=$(pr_event "$f")
    [ "$ev" != wait ] || continue
    pr=$(sed -n '/^pr=/{s///p;q;}' "$f")
    # A resume that failed on this park and event (its pane gone, a claude live in it) is tried again
    # only on a new event or a new park, so one stuck ledger spends no wake on every kick.
    tried="$key $(sed -n '/^parked=/{s///p;q;}' "$f") $ev"
    grep -qxF "$tried" "$PR_WAIT_FAILED" 2>/dev/null && continue
    if [ "$DRY" = 1 ]; then say "would unpark $key: PR $pr $ev"; continue; fi
    wake_take pr "$key" || { say "unpark $key (PR $pr $ev) $WAKE_REFUSED"; break; }
    if out=$(claude-acct unpark "$key" --event "$ev" 2>&1); then
      say "unparked $key: PR $pr $ev"
    else
      out=$(tail -n 1 <<<"$out"); say "unpark $key (PR $pr $ev) failed: $out"
      mkdir -p "$DIR" && echo "$tried" >> "$PR_WAIT_FAILED"
    fi
  done <<<"$ledgers"
  return 0
}

# partial_own_open_pr <slug> <session> <item json> -- settle_partial's parked item with a PR still open is a
# parked PR like any other: own_parked_pr gives it fix-ci on a red and a lander on a green or a conflict, then
# its one ask (ask_stuck). The open PR is the first of partial_waits_on's list that reads OPEN (agent-land
# --partial keeps the unmerged ones in pr:, and a landing that ended unmerged leaves its PR in open_pr:).
# own_parked_pr rewrites the note, so partial_parked (that list, partial_owned) is what holds the item parked.
# own_parked_pr reads pr: from the item it is given, so it gets a view with pr: set to the open ref; the
# stored item records that ref as own_pr, which fix_ci_brief and land_brief read. A pending PR waits for its
# checks, as any parked PR does. An unreadable ref is skipped. Fails (1) when no PR of the list reads OPEN,
# for settle_partial's park note and row.
partial_own_open_pr() {
  local refs ref view info state='' oid head ci mergeable reruns redjobs
  refs=$(partial_waits_on "$3") || return 1
  for ref in $refs; do
    view=$(jq -c --arg r "$ref" '.pr = $r' <<<"$3")
    info=$(item_pr_state "$1" "$view") || continue
    read -r state oid head ci mergeable reruns redjobs <<<"$info"
    [ "$state" != OPEN ] || break
  done
  [ "$state" = OPEN ] || return 1
  reap_unstuck "$1"
  partial_owned "$3" || agent-queue set "$1" "partial_parked=$refs" >/dev/null || return 0
  [ "$(jq -r '.own_pr // ""' <<<"$3")" = "$ref" ] || agent-queue set "$1" "own_pr=$ref" >/dev/null || return 0
  own_parked_pr "$1" "$2" "$view" "${head#-}" "$ci" "$mergeable" "$reruns" "$redjobs" || :
}

# partial_validate_held <slug> <session> <item json> <state> <merged> -- settle_partial's wait on a live validate
# item (agent-land validate_gate), whose session makes the final landing: a requeue starts a session with nothing
# to do, and a second end files a stuck row (ar-5237, ar-5334). Succeeds when the item waits on it (moved to review
# once). With the rest of its PRs merged (<merged>, partial_rest_merged's), a verdict has nothing left to merge and the
# validate item, held on the author by its after:, never starts: it is cancelled as moot and this fails, so the
# unpark runs; a refused cancel goes to reap_stuck's ask. Why: ar-8975 sat in review from 2026-12-15 on
# validate-ar-8975-94ecfb67 after .dotfiles#5618 merged (ar-10202). Reads settle_item's st through <state>.
partial_validate_held() {
  local v; v=$(live_validate "$1" "$3")
  [ -n "$v" ] || return 1
  if [ -n "$5" ]; then
    if agent-queue cancel "$v" --as moot --why "its author $1's PR $5 merged without its verdict" >/dev/null 2>&1; then
      logline "reaped $2: cancelled validate item $v: $5 merged without its verdict"; return 1
    fi
    reap_stuck "$1" "$3" "$DISPATCH_ORPHAN_HOURS" "reaped $2: queue item $1 left: its validate item $v, moot since $5 merged, did not cancel" \
      "chore(land): validate item $v of a partial whose rest merged ($5) will not cancel, so the partial stays parked; cancel it or close the partial"
    return 0
  fi
  [ "$4" != review ] || return 0
  reap_move "$1" review --if "$4" >/dev/null || return 0
  note_add "$1" "$3" "session $2 ended; $v lands its final landing"
  logline "reaped $2: queue item $1 in review: $v lands its final landing"
}

# partial_owned <item json> -- own_parked_pr owns this partial's open PR: partial_parked names the PRs it
# parked on (partial_waits_on; an older stamp of the raw pr: also counts). A later --partial landing changes
# that list (agent-land), and that stage gets its own one requeue.
partial_owned() {
  local refs; refs=$(partial_waits_on "$1") || return 1
  jq -e --arg r "$refs" '(.partial_parked // "") != "" and (.partial_parked == $r or .partial_parked == (.pr // ""))' <<<"$1" >/dev/null
}

# pr_owner_drop <slug> <item json> [<field>= ...] -- drop what own_parked_pr stamped on an item whose PR merged, and any
# field given: item_brief reads pr_owner with its tries first, so its next run would be briefed to fix or land a
# merged PR (land_brief: "in conflict at <head>") instead of its rest. pr_owner: human (a `legal-pr` or `auth-pr`
# item's) stays. Returns agent-queue set's status, for the caller to log or ignore. settle_partial, before it requeues
# a parked partial for its final landing, also drops its park (partial_parked= own_pr=).
pr_owner_drop() {
  local clear=("${@:3}" fix_tries= land_tries= fix_human= queue_stall= queue_stall_given=)
  [[ "$(jq -r '.pr_owner // ""' <<<"$2")" =~ ^(fix|land)$ ]] && clear+=(pr_owner=)
  agent-queue set "$1" "${clear[@]}" >/dev/null
}

# partial_waits_on <item json> -> the PRs a parked partial's final landing waits on, space-joined: those its
# pr: and open_pr: name that landed_by does not (agent-land records each landing there). partial_rest_merged
# reads when they have merged, partial_own_open_pr and partial_owned read which one is open, so the three
# agree on one list, and lock_holders reads its partial_rest def (PARTIAL_REST_JQ) to free a parked partial
# with none left. Fails when there are none.
PARTIAL_REST_JQ='def partial_rest: ((.landed_by // "") | split(" ") | map(sub("^[^=]*="; "") | ascii_downcase)) as $landed
    | [((.pr // "") + " " + (.open_pr // "")) | split(" ")[] | select(. != "")] | reduce .[] as $x ([]; if index($x) then . else . + [$x] end)
    | map(select((ascii_downcase | IN($landed[])) | not));'
partial_waits_on() {
  local refs
  refs=$(jq -r "$PARTIAL_REST_JQ"' partial_rest | join(" ")' <<<"$1" 2>/dev/null) && [ -n "$refs" ] || return 1
  echo "$refs"
}

# partial_landed <item json> -> the PRs a partial has merged, space-joined, for what reap and the next brief say of
# it: each pr: with its merged: commit while the two lists are in step, then those landed_by records (agent-land
# writes each landing there), a ref matched by repo name and number as agent-queue set's drops_landed does, since
# agent-land writes a renamed repo's refs under the new owner. partial_left -> partial_waits_on's refs that list leaves
# out: the part still to land. Never
# the raw pr:, which also holds the PRs still open: ar-10626's brief and requeue note said
# kblack0610/.dotfiles-private#583 "merged as a partial" while that Forgejo PR was still open (ar-10646).
PARTIAL_LANDED_JQ='def rid: ascii_downcase | sub("^[^#]*/"; ""); def partial_landed: [(.pr // "") | split(" ")[] | select(. != "")] as $p | [(.merged // "") | split(" ")[] | select(. != "")] as $m
    | (if ($p | length) == ($m | length) then $p else [] end) + [(.landed_by // "") | split(" ")[] | sub("^[^=]*="; "") | select(. != "")]
    | reduce .[] as $x ([]; if (map(rid) | index($x | rid)) then . else . + [$x] end);'
partial_landed() { jq -r "$PARTIAL_LANDED_JQ"' partial_landed | join(" ")' <<<"$1" 2>/dev/null; }
partial_left() {
  jq -r "$PARTIAL_REST_JQ$PARTIAL_LANDED_JQ"' (partial_landed | map(rid)) as $done
    | partial_rest | map(select((rid | IN($done[])) | not)) | join(" ")' <<<"$1" 2>/dev/null
}

# partial_said <item json> [rest] -> "<landed> merged as a partial" for reap's notes, rows and asks; with rest, the
# PRs still to land after it.
partial_said() {
  local landed left=''
  landed=$(partial_landed "$1")
  [ -z "${2:-}" ] || left=$(partial_left "$1")
  printf '%s merged as a partial%s' "${landed:-a PR}" "${left:+, $left still to land}"
}

# partial_rest_merged <item json> <since> -> the PRs the item's final landing waits on, space-joined, once every
# one has merged and the last of them merged after <since> (the review: stamp of its park, so a merge it
# already acted on never sends it back twice). Those are partial_waits_on's; fails when there are none, one
# is not merged or its forge cannot be read (so_pr_view), or a ref names no repo.
partial_rest_merged() {
  local refs ref line st at last=0 n project
  [ -n "$2" ] || return 1   # date -d "" reads as today's midnight
  project=$(jq -r '.project // ""' <<<"$1")
  refs=$(partial_waits_on "$1") || return 1
  for ref in $refs; do
    [[ "$ref" == */*#* ]] || return 1
    line=$(so_pr_view "$ref" "$(so_pr_dir "$ref" "$project")" state,mergedAt '[.state, (.mergedAt // "-")] | join(" ")') || return 1
    read -r st at <<<"$line"
    [ "$st" = MERGED ] && [[ "$at" == [0-9][0-9][0-9][0-9]-* ]] && n=$(date -d "$at" +%s 2>/dev/null) || return 1
    [ "$n" -le "$last" ] || last=$n
  done
  n=$(date -d "$2" +%s 2>/dev/null) && [ "$last" -gt "$n" ] || return 1
  echo "$refs"
}

# partial_rest_void <item json> -> partial_waits_on's refs, space-joined, when none is left to land: each was closed
# unmerged with no change against its base (no changed file, additions and deletions 0), so its content landed
# through another PR. An open one never counts: gh can read 0/0 before it has computed a new PR's diff. Fails when
# one is open, merged or has a change, its forge cannot be read (so_pr_view) or gives no changedFiles (a fleet-forge
# older than ar-10147), or a ref names no repo. Why: p18r's rest kblack0610/.dotfiles-private#338 held only rows
# #495 had landed, so both its lander tries had nothing to merge, and it sat parked in review after its own
# .dotfiles#5230 merged (12-16 to 12-17, ar-10147).
partial_rest_void() {
  local refs ref line st files add del project
  project=$(jq -r '.project // ""' <<<"$1")
  refs=$(partial_waits_on "$1") || return 1
  for ref in $refs; do
    [[ "$ref" == */*#* ]] || return 1
    line=$(so_pr_view "$ref" "$(so_pr_dir "$ref" "$project")" state,changedFiles,additions,deletions \
      '[.state, (.changedFiles // "-"), (.additions // "-"), (.deletions // "-")] | map(tostring) | join(" ")') || return 1
    read -r st files add del _ <<<"$line"
    [ "$st" = CLOSED ] && [ "$files" = 0 ] && [ "$add" = 0 ] && [ "$del" = 0 ] || return 1
  done
  echo "$refs"
}

# partial_void <slug> <session> -- settle_item's partial whose rest is void (partial_rest_void) is no partial: those refs
# leave pr: and open_pr:, partial: clears, and settle_item goes on with the PRs left, which landed, so it closes on
# them; merged: goes, as agent-queue set drops it on a new pr:, and settle_item reads the merge again. Rewrites
# settle_item's it to match the item. Fails, the item untouched, when the
# rest is not void, no PR is left, or the item cannot be rewritten.
partial_void() {
  local void pr open
  void=$(partial_rest_void "$it") || return 1
  IFS=$'\x1f' read -r pr open < <(jq -r --arg v " ${void,,} " 'def keep: [split(" ")[] | select(. != "") | . as $r
    | select($v | contains(" " + ($r | ascii_downcase) + " ") | not)] | join(" ");
    [(.pr // "" | keep), (.open_pr // "" | keep)] | join("\u001f")' <<<"$it")
  [ -n "$pr" ] && AQ_PR_PROVEN=1 agent-queue set "$1" "pr=$pr" "open_pr=$open" partial= >/dev/null || return 1
  it=$(jq -c --arg p "$pr" --arg o "$open" '.pr = $p | .open_pr = $o | .partial = "" | del(.merged)' <<<"$it")
  note_add "$1" "$it" "session $2 ended; $void closed with no change left to land, so it settles on $pr"
  logline "reaped $2: queue item $1: its partial rest $void closed with no change left to land; it settles on $pr"
}
