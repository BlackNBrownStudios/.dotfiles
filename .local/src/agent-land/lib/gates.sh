# shellcheck shell=bash
# agent-land lib/gates.sh: The pre-merge gates: admin origin, workflow, hold, review and the --verdict review record, loose, stack, validate, pin, shape, watch, unlisted-repo and split.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# --admin skips a required approving review, so only a session the human opened may ask for it: never a
# headless run, never an item dispatch or an ask started (origin run, ask). A dispatched session that
# was refused for want of a review found --admin in --help and merged a client's PR with it
# (ar-6083). A review the repo requires waits for the human.
# The session's own launch item (AGENT_QUEUE_ITEM, which dispatch sets) is judged as well as --item's, so a
# dispatched session cannot pass by landing through an item it filed itself with no origin.
admin_origin_ok() { case "$1" in '' | hand | resume) return 0 ;; *) return 1 ;; esac; }

# workflow_gate: a GitHub PR that changes .github/workflows merges only past a second agent's review
# (workflow_review, which review_why reads and the validate brief carries), who checks it for a leaked
# secret or a widened grant.
# Files that cannot be read refuse. Forgejo runs no .github/workflows. Why: the human, 2026-12-07: CI
# plumbing is not core work, so no workflow PR waits on them (the human merge of ar-6896 and ar-7206
# is gone); a hold on every workflow PR had parked three green PRs in a day (ar-7206).
workflow_review=''
workflow_gate() {
  pr_runs_workflows || return 0
  local files
  files=$(pr_files 2>&1) || fail workflow "could not read #$pr's changed files ($(lastline "$files")); re-run"
  grep -q '^\.github/workflows/' <<<"$files" || return 0
  # gate: al-workflow-gate
  workflow_review='it changes .github/workflows; check it for a leaked secret, a widened permissions grant or a pull_request_target checkout of the PR head'
  echo "workflow: it changes .github/workflows, so a second agent reviews it"
}

# hold_gate: the land stage's hold (agent-hold set land, read through stage_held) refuses every merge it does not grant.
# A hold whose --scope covers a file this PR changes (agent-hold covers: its repo, or a path in it) refuses the merge, whatever project the item is from, unless the hold grants the item (its row,
# epic or plan: agent-queue grant-names) or this session. Checked before the checks and again on the
# head that would merge, so a hold set during the wait still stops it. A repo no scope names costs no
# file read; a file list or a hold that cannot be read, or a PR whose repo it cannot name, refuses. Why: home-config #1333, a
# unity-core-playground row's work, changed apps/ci-runner-governor 40 minutes after the human locked
# home-config by #hold/ tags on its own rows (2026-11-20, ar-4187). The item's own session parks the item behind the
# refusing hold (hold_park) rather than failing.
hold_gate() {
  local name='' scopes files names='' out
  [ -z "${item:-}" ] || names=$(aq_retry grant-names "$item" 2>/dev/null) || names=$item
  # shellcheck disable=SC2086 # a word list: one --for name each
  if out=$(STAGE_HOLD_BIN=$HOLD_BIN stage_held land ${names:+--for $names}); then
    hold_park "$out" "$names"
    case $out in *'by human.in_loop:'*) out+=". Nothing merged: human.in_loop is on, so nothing lands until the human sets it off" ;; *) out+=". Nothing merged: $(hold_way_out land)" ;; esac
    fail hold "land is held: ${out#held: }"
  fi
  scopes=$("$HOLD_BIN" scopes 2>&1) || fail hold "agent-hold scopes: $(lastline "$scopes"), so whether a hold locks #$pr's files is unknown; re-run"
  [ -n "$scopes" ] || return 0
  if [[ "$pr_ref" == */*#* ]]; then name=${pr_ref%#*}; elif [ -n "${repo:-}" ]; then name=$repo; else name=$(origin_repo .) || name=''; fi
  name=${name##*/}
  [ -n "$name" ] || fail hold "could not tell #$pr's repo, and a hold has a --scope, so whether it locks #$pr's files is unknown; re-run with --repo <owner>/<repo>"
  awk -F'\t' -v r="${name,,}" 'tolower($2) == r { f = 1 } END { exit !f }' <<<"$scopes" || return 0
  files=$(pr_files 2>&1) || fail hold "could not read #$pr's changed files ($(lastline "$files")), and a hold scopes $name; re-run"
  # gate: al-hold-gate
  # shellcheck disable=SC2086 # a word list: one --for name each
  out=$("$HOLD_BIN" covers "$name" ${names:+--for $names} <<<"$files" 2>&1) && return 0
  hold_park "$out" "$names"
  fail hold "$(paste -sd';' <<<"$out" | sed 's/;/; /g'). Nothing merged: $(hold_way_out "$(awk '/^held: / { print $2; exit }' <<<"$out")")"
}

# hold_way_out RES: the way out hold_gate names when it refuses and no requeue ran (hold_park: a hand session, a dry
# run). The item waits behind the hold and its release starts it again, so the refusal names no grant ask: sessions
# asked the human for a grant per PR under ar-8003-landings (hSxXoj, 12-09) and finished work waited on those asks
# for a week (plan pasted-content-id-d0ae-no-rustling-anchor P4).
hold_way_out() { echo "put ${item:-<item>} behind it (agent-queue requeue ${item:-<item>} --hold ${1:-<resource>}) and end the session: the hold's release starts it again, so post no grant ask"; }

# hold_park OUT NAMES: hold_gate refused on OUT, its `held: <resource> since ...` lines, for the item's grant NAMES. No re-run in this session passes
# while a hold stands, and an idle lander holds a dispatch slot and its area (plan plsea-look-at-all-composed-chipmunk
# P2), so the item's own session parks the item behind the first hold OUT names that stands for it (hold_requeue: exit
# 6). A scoped hold parks it until release, even if a later push drops the covered files. Otherwise it returns 0 and
# hold_gate fails as before: a session not started on the item (AGENT_QUEUE_ITEM) or a dry run, a PR not named
# owner/repo#N (open_pr: could not name it), human.in_loop (no hold file, so no release would restart it), or a hold
# that is free for the item or cannot be read.
hold_park() {
  local line res
  own_run || return 0
  [[ "$pr_ref" == */*'#'* ]] || return 0 # open_pr: needs owner/repo#N
  while IFS= read -r line; do
    [[ "$line" == 'held: '* && "$line" != *'by human.in_loop:'* ]] || continue
    res=${line#held: }
    res=${res%% *}
    held_for_item "$res" "$2" || continue
    hold_requeue "$res" "the hold gate refused #$pr"
    return 0
  done <<<"$1"
  return 0
}

# gate: al-review-gate
review_gate() {
  tier=$("$LAND_BIN/fleet-dispatch" item-tier "$item" 2>/dev/null) || tier=3
  [ "$tier" = 3 ] || return 0
  local line
  line=$(grep -m1 '^Review: ' <<<"$body" || true)
  [[ "$line" =~ ^Review:\ /code-review\ (low|medium|high|xhigh|max),\ *([^[:space:]].*)$ ]] &&
    ! [[ "${BASH_REMATCH[2],,}" =~ ^(n/?a|none|-|tbd|todo)[[:space:].]*$ ]] ||
    fail review "tier-3 item $item: no \"Review: /code-review <level>, <what it found and what you did>\" line in the PR body${line:+ (found: $line)}. Run /code-review high, fix or answer each finding, then add that line (~/.claude/skills/fix-red/SKILL.md step 5)"
  echo "review: present (tier 3)"
}

# loose_gate: a phase of a plan (an item with plan:, agent-queue add --plan) lands only once each open agent row
# its item filed has a home in that plan: a found blocker is a `takes <row id>` phase line (planning.md,
# Found work:), so the chain does the work and closes the row, never a row left loose while the plan reads done.
# The rows are plan_loose_rows's: the chain event log says who filed a row, as the board keeps no #from/ tag.
# A --partial landing is not checked (the final one is), nor is an item of no plan, nor a PR already merged
# (only recorded, as review_gate; P3's reconcile_plans finds a row left loose that way). A record or board it
# cannot read refuses, so a broken read never passes a loose row.
# gate: al-loose-gate
loose_gate() {
  [ "$partial" -eq 0 ] || return 0
  local p own loose
  p=$(jq -r '.plan // ""' <<<"$it")
  [ -n "$p" ] && [ -f "$p" ] || return 0
  own=$(jq -r '.row // ""' <<<"$it")
  loose=$(plan_loose_rows "$p" "$item" "${own#*:}") ||
    fail loose "could not read the rows $item filed (notes log, notes board); re-run once notes reads"
  [ -n "$loose" ] || return 0
  fail loose "$item filed open row(s) $(paste -sd' ' <<<"$loose") that no phase of $p takes. Two ways out: take each into the plan, a phase line \"- [ ] P<N> <what> takes <row id> (after N; needs ...)\" then agent-queue add --plan $p (or \"takes <row id>\" on this phase's own line when this PR does that work); or ask the human to drop it (agent-ask post). Then re-run agent-land; nothing was merged"
}

# stack_gate: an item whose after: names an item that has not closed ok was started on that item's open
# PR (fleet-dispatch cmd_start, a stacked phase) and does not merge before it: this PR carries the
# dependency's commits, so merging first would land them unreviewed. Exit 4 with the blocker named.
# While the blocker is live, the session winds down: reap parks the item on its PR, and own_parked_pr
# (stack_held) starts its lander once the blocker closed ok (a session that waited in place stalled,
# ar-5878). That lander catches up on <base> (catch_up) and lands. The dependency was squash-merged, so
# where the phase touched lines its commits touched, that catch-up conflicts (exit 3): resolve it as any
# exit 3. A dependency that closed any other way never releases, and the refusal says so. Its own
# `open_pr:` is set first, so a phase stacked on this item can start while these checks run; the one it
# replaces stays in prior_open, for a --partial landing to hand open_pr: back to (agent-land, ar-9167).
# gate: al-stack-gate
stack_gate() {
  local s dep st
  if [ -z "$done_as" ]; then
    # Read now, not from $it: another landing may have moved open_pr: since the run began.
    prior_open=$(aq_retry show "$item" --json 2>/dev/null | jq -r '.open_pr // ""') || prior_open=''
    aq_retry set "$item" "open_pr=$pr_ref" >/dev/null 2>&1 || echo "item: could not record open_pr:$pr_ref on $item" >&2
  fi
  for s in $(jq -r '.after // ""' <<<"$it"); do
    dep=$(aq_retry show "$s" --json 2>/dev/null) || dep=''
    [ -n "$dep" ] || { echo "agent-land: could not read $s, which $item is after, so that dependency is not checked" >&2; continue; }
    st=$(jq -r '"\(.state // "") \(.status // "")"' <<<"${dep:-null}")
    [ "$st" != "done ok" ] || continue
    if [ "${st%% *}" = done ]; then
      printf 'agent-land: #%s is stacked on %s, which closed %s, so it never releases: no lander will merge #%s. Rebuild the work on <base> in a new PR, or close #%s\n' "$pr" "$s" "${st#done }" "$pr" "$pr" >&2
    else
      printf 'agent-land: #%s is stacked on %s (%s), so it does not merge before it. Do not wait for it: end this session (/wind-down, not auto); reap parks this item on #%s and starts its lander once %s closes ok\n' "$pr" "$s" "${st# }" "$pr" "$s" >&2
    fi
    exit 4
  done
}

# own_validate <the item's validate: slug>: the validate item that reviews THIS PR. The item's one
# validate: field names the latest filed, and a split item (public plus private, two PRs) files one per
# PR, so the field can name the other PR's. That one is no duplicate of ours: leave it live. When the
# named item reviews another PR, look for ours by review_pr among the item's validate items, any state
# (a pass or fail of ours is done by then), the newest filed; none prints nothing.
# A named item with no review_pr (filed before it was recorded) or one that cannot be read stays as named.
own_validate() {
  local named=$1 vit rp all
  [ -n "$named" ] || return 0
  vit=$(aq_retry show "$named" --json 2>/dev/null) || { printf '%s\n' "$named"; return 0; }
  rp=$(jq -r '(.review_pr // "") | ascii_downcase' <<<"$vit")
  if [ -z "$rp" ] || [ "$rp" = "${pr_ref,,}" ]; then printf '%s\n' "$named"; return 0; fi
  # A list that cannot be read is no "none filed": the caller would file a second item beside a live one.
  all=$(aq_retry list --json --state all 2>/dev/null) || return 1
  # A bare PR number (pr_ref has no repo) matches by number.
  jq -rs --arg p "$(validate_item_slug "$item")" --arg r "${pr_ref,,}" \
    'map(select((.slug | startswith($p)) and (((.review_pr // "") | ascii_downcase) as $v | $v == $r or ($r | test("^[0-9]+$") and ($v | endswith("#" + $r)))))) | sort_by(.queued // "") | (last // {}).slug // empty' <<<"$all"
}

validate_gate() {
  local files lv ev why vslug vhead vit vsha st desc vses s out cov=0 pa=''
  # While this run is partial another open PR names the item (split_gate refuses a full landing then),
  # so its validate session lands its PR partial too.
  [ "$partial" -eq 0 ] || pa=1
  files=$(pr_files 2>&1) || fail validate "could not read #$pr's changed files ($(lastline "$files")), so whether its work is critical is unknown; re-run"
  PR_FILES=$files
  out=$(judge_work_level "$(judge_conf PROMPT "$LAND_BIN/../../.config/agent-ask/policy.md")" \
    "$(ask_root)" "$it" <<<"$files") ||
    fail validate "could not read the ask policy (ask-judge.conf PROMPT), so whether #$pr is critical is unknown"
  IFS=$'\t' read -r lv ev <<<"$out"
  if [ "$lv" = critical ]; then
    why="critical: $ev"
  else
    why=$(review_why) || fail validate "$why, so whether #$pr waits on a second agent is unknown; re-run"
    [ -n "$why" ] || { echo "validate: $lv work, no second agent needed"; return 0; }
  fi
  # This session is the author's unless it is the validate item's: on the item now, so a later
  # verdict from it reads as the author's (a hand start may not have claimed it yet). A lander that is not the item's worker is not the author (ar-8585).
  if [ -n "${CLAUDE_CODE_SESSION_ID:-}" ] && [[ "${AGENT_QUEUE_ITEM:-}" != "$(validate_item_slug "$item")"* ]] && ! other_session; then
    aq_retry claim "$item" >/dev/null 2>&1 || echo "validate: could not record this session on $item" >&2
    it=$(aq_retry show "$item" --json 2>/dev/null) || fail validate "could not re-read $item"
  fi
  vslug=$(own_validate "$(jq -r '.validate // ""' <<<"$it")") || fail validate "could not read $item's validate items, so whether #$pr has one live is unknown; re-run"
  vhead=${vslug##*-}
  vit=''; [ -z "$vslug" ] || vit=$(aq_retry show "$vslug" --json 2>/dev/null) || vit=''
  st=''
  if [ -n "$vit" ] && covers "$vhead"; then
    cov=1
    vsha=$(git rev-parse --verify -q "$vhead^{commit}") || fail validate "$vslug names $vhead, a commit this checkout cannot read"
    out=$(review_status "$vsha" 2>&1) || fail validate "could not read the $REVIEW_CONTEXT status on ${vsha:0:8} ($(lastline "$out")); re-run"
    IFS=$'\t' read -r st desc <<<"$out"
    [ "$st" != failure ] || fail_holds "$vslug" "$vhead" || { st='' cov=0; }
  fi
  if [[ "$st" =~ ^(success|failure)$ ]]; then
    [[ "$desc" == "$vslug: "* ]] || fail validate "the $REVIEW_CONTEXT status on ${vsha:0:8} names no $vslug (\"$desc\"): a verdict comes from $vslug's session, by agent-land --verdict"
    vses=$(jq -r '.sessions // ""' <<<"$vit")
    [ -n "$vses" ] || fail validate "$vslug posted a $st status, but no session worked it: a verdict comes from a second agent's session"
    # shellcheck disable=SC2086 # the session ids, one word each
    ! s=$(worked_item $vses) || fail validate "$vslug was worked by session $s, which also worked $item: the verdict must come from another agent"
    [ "$st" = success ] || fail validate "$vslug failed #$pr on ${vsha:0:8} (${desc#"$vslug: "}): a fix is a new head, which a new validate item reviews"
    echo "validate: pass from $vslug on ${vsha:0:8} ($why)"
    return 0
  fi
  if [ -n "$vit" ] && [[ "$(jq -r .state <<<"$vit")" =~ ^(queued|running|review)$ ]]; then
    if [ "$cov" = 1 ]; then
      validate_wait "$(printf '#%s needs a second agent'"'"'s review (%s), so it waits on %s; that session lands it on a pass' "$pr" "$why" "$vslug")"
    fi
    aq_retry cancel "$vslug" --as duplicate --why "#$pr moved on to ${head:0:8}, which a new validate item reviews" >/dev/null 2>&1 ||
      echo "validate: could not cancel $vslug, which reviews an older head of #$pr" >&2
  fi
  vslug=$(validate_item_slug "$item" "$head")
  out=$("$LAND_BIN/fleet-dispatch" validate "$item" --pr "$pr_ref" --head "$head" --why "$why" ${fj:+--forgejo "$fj"} ${pa:+--partial} 2>&1) &&
    out=$(aq_retry set "$item" "validate=$vslug" 2>&1) || fail validate "#$pr needs a second agent's review ($why), and its validate item could not be filed: $(lastline "$out")"
  validate_wait "$(printf '#%s needs a second agent'"'"'s review (%s), so it merges only on a pass: queued %s, whose session reviews it and lands it on a pass' "$pr" "$why" "$vslug")"
}

# validate_wait <why>: exit VALIDATE_WAIT with the author's running item parked in review/, where it waits on the
# validate item's verdict, as wait_handoff parks exit 6's. Left running, it read as worked while its session wound
# down or sat stopped (ar-9051); in review, reap reads its open_pr: and own_parked_pr leaves the green PR to the
# validate item's session (live_validate), whose landing takes it from review. A landing that is not the author's
# (the validate item's session, or a lander or coordinator: other_session) leaves the item as it is.
validate_wait() {
  local out
  # --if running: an item another writer moved during the checks (or a done item taking another PR) stays where it is.
  if [[ "${AGENT_QUEUE_ITEM:-}" != "$(validate_item_slug "$item")"* ]] && ! other_session; then
    out=$(aq_retry move "$item" review --if running 2>&1) || echo "validate: $item not parked in review: $(lastline "$out")" >&2
  fi
  printf 'agent-land: %s\n' "$1" >&2
  exit "$VALIDATE_WAIT"
}

# review_why -> why a PR that is not critical still waits on a second agent, or nothing: a routine
# workflow change (workflow_gate set workflow_review), gate-guard's human-only label on it (LABEL in
# gate-guard, its one home), or a tier-3 item (review_gate set tier) whose slug's salted cksum is a
# multiple of REVIEW_SHARE. Unreadable labels: rc 1 and why.
review_why() {
  local labels label n
  [ -z "$workflow_review" ] || { echo "$workflow_review"; return 0; }
  labels=$(pr_view labels '[.labels[].name] | join(" ")' 2>&1) || { echo "could not read #$pr's labels ($(lastline "$labels"))"; return 1; }
  if [ -n "$labels" ]; then
    label=$("$LAND_BIN/gate-guard" label 2>&1) && [ -n "$label" ] || { echo "gate-guard label: $(lastline "$label")"; return 1; }
    if [[ " ${labels,,} " == *" ${label,,} "* ]]; then echo "the human applied $label, so it loosens a gate"; return 0; fi
  fi
  [ "$tier" = 3 ] || return 0
  # Salted, apart from dispatch's own samples of the slug (tier3_pick, route's model pick).
  n=$(cksum <<<"review:$item" | cut -d' ' -f1)
  [ $((n % REVIEW_SHARE)) != 0 ] || echo "tier 3, one item in $REVIEW_SHARE sampled for a fresh review"
}

# review_status <sha> -> "<state>\t<description>" of the newest REVIEW_CONTEXT commit status on <sha>
# (Forgejo's own list, not so_forgejo_checks, which reads a warning as a pass), nothing when none.
review_status() {
  local raw
  raw=$(pr_statuses "$1") || return 1
  # newest by id; a stable sort keeps the forge's newest-first order among entries without one
  jq -r --arg c "$REVIEW_CONTEXT" '[.[] | select(.context == $c)] | sort_by(-(.id // 0)) | first // empty
    | [.state // .status, .description // ""] | @tsv' <<<"$raw"
}

# worked_item <session id>... -> the first id among them that also worked the author item ($it), exit 1 when none did.
worked_item() {
  local ases s
  ases=" $(jq -r '.sessions // ""' <<<"$it") "
  for s in "$@"; do [[ "$ases" != *" $s "* ]] || { echo "$s"; return 0; }; done
  return 1
}

# repoint_validate: the item's validate: names another head's validate item, and this session is the live validate
# item filed for this item (its slug is validate_item_slug's, it is tagged validate and `after:` this item): a
# requeued item whose new head's validate item was filed while validate: kept the old name (ar-8356, ar-8632).
# validate: is pointed at it, so the verdict posts, when it reviews the head now in the PR and its session did not work
# the item; any other session leaves validate: as it is.
repoint_validate() {
  local vit vs head
  vs=${AGENT_QUEUE_ITEM:-} head=$(git rev-parse HEAD)
  [ -n "$vs" ] && [ "$vs" = "$(validate_item_slug "$item" "${vs##*-}")" ] || return 0
  # Only the item for the head now in the PR: an older head's live item must not take the pointer from the newer one.
  covers "${vs##*-}" || return 0
  # A session that worked the item is refused by review_verdict, which must not have moved the pointer first.
  [ -n "${CLAUDE_CODE_SESSION_ID:-}" ] && ! worked_item "$CLAUDE_CODE_SESSION_ID" >/dev/null || return 0
  vit=$(aq_retry show "$vs" --json 2>/dev/null) || { echo "validate: could not read $vs, so $item's validate: is not checked against it" >&2; return 0; }
  jq -e --arg i "$item" '((.tags // "") | split(" ") | index("validate")) != null and ((.after // "") | split(" ") | index($i)) != null
    and (.state | test("^(queued|running|review)$"))' <<<"$vit" >/dev/null || return 0
  echo "validate: $item's validate: named $(jq -r '.validate // "no item"' <<<"$it"), now $vs, the validate item filed for this head"
  aq_retry set "$item" "validate=$vs" >/dev/null 2>&1 || die "could not point $item's validate: at $vs, the item this verdict comes from"
  it=$(aq_retry show "$item" --json 2>/dev/null) || die "could not re-read $item"
}

# review_verdict: --verdict pass|fail --note <text>, the second agent's verdict, run by the validate
# item's session from its worktree at the head it reviewed. Refused from any other item or from a
# session that worked the author item. It posts the REVIEW_CONTEXT status on HEAD ("<vslug>: <note>",
# GitHub's 140 characters) and keeps the whole note on the validate item. When HEAD only merged <base>
# into the reviewed head (covers), the status goes on the reviewed head, where validate_gate reads it. A fail also sends the author
# item back to the queue with the findings and stops, the PR left open; a pass goes on to land, where
# validate_gate reads the status back. skip-guard denies posting that status any other way.
review_verdict() {
  [ -n "$verdict" ] || return 0
  local vslug vhead sha head state desc out
  vslug=$(own_validate "$(jq -r '.validate // ""' <<<"$it")") || die "could not read $item's validate items, so whether ${AGENT_QUEUE_ITEM:-this session} is #$pr's is unknown; re-run"
  # Not this PR's own item by review_pr: the field may still name an older head's item of this PR.
  if [ "${AGENT_QUEUE_ITEM:-}" != "$vslug" ]; then
    repoint_validate
    vslug=$(own_validate "$(jq -r '.validate // ""' <<<"$it")") || die "could not read $item's validate items, so whether ${AGENT_QUEUE_ITEM:-this session} is #$pr's is unknown; re-run"
  fi
  [ -n "$vslug" ] && [ "${AGENT_QUEUE_ITEM:-}" = "$vslug" ] ||
    die "--verdict comes from the session of $item's validate item (${vslug:-none filed}), not ${AGENT_QUEUE_ITEM:-a session with no queue item}"
  # A verdict names its session, so validate_gate can tell it from the author's; with none it could be anyone's.
  [ -n "${CLAUDE_CODE_SESSION_ID:-}" ] || die "--verdict needs CLAUDE_CODE_SESSION_ID: the verdict must come from a session other than $item's"
  ! worked_item "$CLAUDE_CODE_SESSION_ID" >/dev/null ||
    die "session $CLAUDE_CODE_SESSION_ID also worked $item: the verdict must come from another agent"
  # A HEAD that only merged <base> into the reviewed head (this session's own catch-up push, before a
  # timed-out re-run) keeps the verdict on the reviewed head, which validate_gate's covers carries to it (ucp-4257).
  vhead=${vslug##*-} head=$(git rev-parse HEAD) sha=$head
  if [[ "$head" != "$vhead"* ]]; then
    sha=$(git rev-parse --verify -q "$vhead^{commit}") || die "$vslug names $vhead, a commit this checkout cannot read: fetch the PR, or review the head it names"
    # covers counts commits outside $remote/$base, so a stale ref would read main's own as the PR's
    out=$(git fetch -q "$remote" "$base" 2>&1) || die "could not fetch $remote/$base ($(lastline "$out")), so whether HEAD only merged it into $vhead is unknown; re-run"
    covers "$vhead" || die "$vslug reviews $vhead, but HEAD is ${head:0:8}, which is more than a merge of $base into it: review the head it names"
    echo "validate: HEAD ${head:0:8} only merged $base into $vhead, so the verdict goes on $vhead"
  fi
  state=success; [ "$verdict" = pass ] || state=failure
  # GitHub keeps 140 characters of a description, and validate_gate matches its "<vslug>: " prefix.
  [ $((${#vslug} + 3)) -le 140 ] || die "$vslug is too long for the $REVIEW_CONTEXT status's 140-character description"
  desc="$vslug: $vnote"; desc=${desc:0:140}
  out=$(pr_post_status "$sha" "$state" "$REVIEW_CONTEXT" "$desc" 2>&1) || fail validate "could not post the $REVIEW_CONTEXT status on ${sha:0:8}: $(lastline "$out")"
  # The item keeps the verdict too, the record fleet-sessions' pr_wait reads (src/sessions/proof.rs validate_hold); the gate reads only the status.
  aq_retry set "$vslug" "verdict=$verdict" "verdict_head=$sha" "note=$vnote" >/dev/null 2>&1 || echo "validate: could not record the verdict on $vslug" >&2
  echo "validate: posted $REVIEW_CONTEXT $verdict on ${sha:0:8} for $vslug"
  [ "$verdict" = fail ] || return 0
  out=$(aq_retry set "$item" "note=validation failed on #$pr at ${sha:0:8} ($vslug): $vnote" 2>&1) &&
    out=$(aq_retry move "$item" queued 2>&1) || fail validate "$vslug failed #$pr, and $item could not go back to the queue: $(lastline "$out")"
  printf 'agent-land: validate failed: %s failed #%s on %s; #%s stays open and %s is back in the queue with its findings\n' "$vslug" "$pr" "${sha:0:8}" "$pr" "$item" >&2
  land_failed validate "$vslug failed it"
  exit 1
}

# merge_failed <err>: the merge step failed (pr_merge, or the PR does not read MERGED after it). On a validate
# pass (--verdict pass) whose author item waits on an unrelated ask (queued/ with an `ask:` hold), dispatch starts nothing on it until the answer, so nobody would re-land it (#5930 / ar-9054 idled 24h, ar-10109):
# first queue a high-priority land-step item (land-<item>-<head8>, admitted by caller_land and land-step,
# recognized by land-step.jq and fleet-bench prs) to re-land it, without touching the author's wait. A closed
# PR or an author not waiting on an ask (review/ gets own_parked_pr once the validate item closes) queues nothing.
merge_failed() {
  validate_merge_handoff "$1"
  fail merge "$1"
}

# merge_conflicted MSG: the merge queue read the PR conflicting with <base> (pr_queue_wait status 3: mergeable
# CONFLICTING with auto-merge set, which GitHub never enqueues, or a merge_conflict removal). It exits 3 as
# queue_conflict does, so the session merges <base> in and re-runs, never a re-run of an exit 1 (#6095, ar-10224).
merge_conflicted() {
  validate_merge_handoff "$1"
  printf 'agent-land: %s\n' "$1" >&2
  land_failed conflict "$1"
  exit 3
}

validate_merge_handoff() {
  [ "$verdict" = pass ] || return 0
  [[ "$1" != *"was closed while in"* ]] || return 0
  local cur st proj lslug title body out rc=0 repo_opt='' plan_opt='' part_opt='' co sq="'" q="'\\''"
  cur=$(aq_retry show "$item" --json 2>/dev/null) || {
    echo "validate: could not read $item's state after merge failed, so no re-land item was queued" >&2
    return 0
  }
  IFS=$'\t' read -r st proj < <(jq -r '[if .state == "queued" and (.hold // "" | tostring | startswith("ask:")) then "on_ask" else .state // "" end, .project // ""] | @tsv' <<<"$cur")
  [ "$st" = on_ask ] || return 0
  [ -n "$proj" ] || { echo "validate: $item is held on an ask with no project, so no re-land item was queued" >&2; return 0; }
  lslug="land-$item-${head:0:8}"
  title="Land $pr_ref: re-land after merge failure ($item)"
  # --repo only redirects gh (fail): a Forgejo PR is re-landed from a checkout of its repo.
  [ -n "$fj" ] || [[ "$pr_ref" != */*#* ]] || repo_opt=" --repo ${pr_ref%#*}"
  [ -z "$plan" ] || plan_opt=" --plan $plan${phase:+ --phase '${phase//$sq/$q}'}"
  [ "$partial" -eq 0 ] || part_opt=' --partial'
  if [ -n "$fj" ]; then co="from a checkout of ${repo:-${fj#*/}}: git fetch $remote pull/$pr/head && git checkout --detach FETCH_HEAD"
  else co="gh pr checkout $pr${repo_opt:+ -R ${pr_ref%#*}}"; fi
  body=$(cat <<EOF
PR $pr_ref passed validation (${AGENT_QUEUE_ITEM:-validate} at ${head:0:8}), but its merge failed: $1
Its author item $item waits on an unrelated ask, so this item owns re-landing $pr_ref.

1. Work on PR $pr_ref's own branch ($co; when another worktree has the branch, work in that one).
2. If the merge_group failure was a flake or pod kill (no code fault on the PR), re-run \`agent-land $pr$repo_opt --item $item$plan_opt$part_opt\` (no --verdict: the validate pass status is already on ${head:0:8}). If it is a real red or conflict, fix it on the PR's branch, push, and run \`agent-land $pr$repo_opt --item $item$plan_opt$part_opt\`.
3. Once $pr_ref is merged (or a new validate item is queued for a new head), run \`agent-queue move $lslug done --status ok --why "re-landed $pr_ref for $item"\` and wind down.
EOF
)
  out=$(AGENT_QUEUE_START=0 aq_retry add --project "$proj" --priority high --from "auto:validate" --slug "$lslug" \
    --title "$title" -- "$body" 2>&1) || rc=$?
  case "$rc" in
    0) echo "validate: $item is held on an ask, so queued $lslug to re-land $pr_ref" ;;
    5) echo "validate: $item is held on an ask; $lslug filed on the $proj board to re-land $pr_ref" ;;
    *) if [[ "$out" == *"already in the queue"* ]]; then echo "validate: $lslug already exists, so no second re-land item was queued for $pr_ref"
       else echo "validate: $item is held on an ask, and could not queue $lslug to re-land $pr_ref ($(lastline "$out"))" >&2; fi ;;
  esac
}

# covers <sha>: the head that would merge is <sha>, or adds to it nothing but merges of <base>
# (catch_up's clean merges), so a verdict on <sha> still reads its diff.
covers() {
  [ -n "$1" ] || return 1
  [[ "$head" == "$1"* ]] && return 0
  git merge-base --is-ancestor "$1" HEAD 2>/dev/null &&
    [ "$(git rev-list --count --no-merges HEAD "^$1" "^$remote/$base" 2>/dev/null)" = 0 ]
}

# fail_holds <vslug> <sha>: a fail <vslug> posted on <sha> holds on HEAD only across git's own merges of <base>: a
# merge that resolved a conflict (often the very fix the verdict asked for) is the author's own code, which a new
# validate item reviews.
fail_holds() {
  clean_merges "$2" && return 0
  echo "validate: $1 failed ${2:0:8}; HEAD ${head:0:8} merged $base with changes of its own, so a new validate item reviews it"
  return 1
}

# clean_merges <sha>: every merge HEAD adds to <sha> outside <base> is git's own merge of its two parents (the
# tree `git merge-tree --write-tree` makes), so it carries no line of its own: no conflict resolution, no edit.
# A history it cannot read, or an octopus merge, is not clean.
clean_merges() {
  local out m p1 p2 more t
  out=$(git rev-list --merges --parents HEAD "^$1" "^$remote/$base" 2>/dev/null) || return 1
  while read -r m p1 p2 more; do
    [ -n "$m" ] || continue
    [ -z "$more" ] && t=$(git merge-tree --write-tree "$p1" "$p2" 2>/dev/null) || return 1
    [ "${t%%$'\n'*}" = "$(git rev-parse "$m^{tree}")" ] || return 1
  done <<<"$out"
}

# pin_gate: a PR whose submodule pin does not contain its base's pin stops before the checks, since merged
# it would take back the submodule commits the base landed (submodule_pins_back, which says why: #4432).
# gate-guard skips gitlinks and submodule_follow reads pins only after a merge, so nothing else reads
# this. In agent-land's own clone (clone_dir) the submodule a moved pin names is initialised first; a checkout of someone's own is never changed. A pin the checkout cannot compare, or a diff it cannot read, stops too, so an unread pin never passes.
# It runs before the checks and again on the head that merges, since a catch-up can move it. To undo submodule
# work on purpose, revert it inside the submodule and pin that commit, a forward move.
# gate: al-pin-gate
pin_gate() {
  local out verdict h b path why=''
  out=$(submodule_pins_back "$remote/$base" HEAD "${clone_dir:+init}" 2>&1) || fail pin "$(lastline "$out"). Nothing merged: git fetch $remote, then re-run"
  [ -n "$out" ] || return 0
  while read -r verdict h b path; do
    case $verdict in
      back) why+="$path pins ${h:0:8}, an ancestor of $remote/$base's ${b:0:8}; " ;;
      apart) why+="$path pins ${h:0:8}, which does not contain $remote/$base's ${b:0:8}; " ;;
      *) why+="$path pins ${h:0:8} where $remote/$base pins ${b:0:8}, and its checkout cannot compare them (git submodule update --init -- $path); " ;;
    esac
  done <<<"$out"
  fail pin "${why}merged, the PR would undo submodule work $base landed. Nothing merged: pin each one at or past $base's commit (git -C <path> checkout <commit>; git add <path>), push and re-run; to undo submodule work on purpose, revert it inside the submodule and pin that commit"
}

# The repo's quarantine reader and list (unity-core-playground), as schedules-sync's QUARANTINE_FILES names them.
QUARANTINE_READER=scripts/test/quarantine.py QUARANTINE_LIST=config/ci/quarantine.txt

# quarantine_files: rc 0 when HEAD holds both the reader and the list, from the repo root wherever agent-land runs.
quarantine_files() {
  local have
  have=$(git ls-tree --full-tree --name-only HEAD -- "$QUARANTINE_READER" "$QUARANTINE_LIST") ||
    fail quarantine "git ls-tree HEAD could not list $QUARANTINE_LIST. Nothing merged: re-run"
  [ "$(grep -c . <<<"$have")" -eq 2 ]
}

# quarantine_rows: the ids of the rows this landing closes, lowercased, one a line: the item's own row and the rows it
# takes, less a row another open item still works, which the board step and close_rows leave open (row_worker). A
# queue that cannot be read leaves every row in, so the check is never skipped for it.
quarantine_rows() {
  local r
  read_open || :
  jq -r '[.row // ""] + ((.takes // "") | split(" ")) | .[] | select(test(":"))' <<<"$it" | sort -u |
    while IFS= read -r r; do [ -n "$(row_worker "$r")" ] || echo "${r#*:}"; done | tr '[:upper:]' '[:lower:]' | sort -u
}

# quarantine_gate: a full landing whose head's quarantine list still names a row it closes stops, since a closed
# owner row trips quarantine-expiry (5 trips; ucp-4132 closed on #3782 with 7 entries left for ucp-4542, ar-8975).
# The PR re-points each line's owner to the open row that carries the work, or deletes the line (a lift), and re-runs.
# The repo's own reader runs on HEAD's copy of its folder and the list's (git archive: the reader imports its
# siblings and reads config/ci), report --json as schedules-sync reads it, so the line format has one parser and it
# is the head's. A --partial landing or another PR of a done item closes no row, so is not checked, nor a repo
# without both files. A list it cannot read stops too. Before the checks and on the head that merges.
# gate: al-quarantine-gate
quarantine_gate() {
  [ "$partial" -eq 0 ] && [ "$done_as" != more ] && [ "$done_as" != again ] || return 0
  quarantine_files || return 0
  local rows tmp out err hits
  rows=$(quarantine_rows)
  [ -n "$rows" ] || return 0
  tmp=$(scratch_mktemp -d)
  mkdir "$tmp/head"
  { git -C "$(git rev-parse --show-toplevel)" archive HEAD "${QUARANTINE_READER%/*}" "${QUARANTINE_LIST%/*}" | tar -x -C "$tmp/head"; } 2>"$tmp/err" &&
    out=$(cd "$tmp/head" && python3 -E -s "$QUARANTINE_READER" report --json --file "$QUARANTINE_LIST" 2>"$tmp/err") &&
    jq -e '.tests | type == "array"' >/dev/null 2>&1 <<<"$out" || {
    err=$(cat "$tmp/err")
    fail quarantine "could not read $QUARANTINE_LIST at HEAD ($(lastline "${err:-the reader printed no report}")). Nothing merged: fix the list, push and re-run"
  }
  # shellcheck disable=SC2086  # one row a word
  out=$(jq -r '.tests[] | select(.row | ascii_downcase as $r | any($ARGS.positional[]; . == $r)) | "\(.row)\t\(.test)"' --args $rows <<<"$out")
  [ -n "$out" ] || return 0
  hits=$(awk -F'\t' '{ n[$1]++; if (n[$1] <= 3) t[$1] = t[$1] (n[$1] > 1 ? ", " : "") $2 }
    END { for (r in n) printf "%s owns %d (%s%s); ", r, n[r], t[r], (n[r] > 3 ? ", ..." : "") }' <<<"$out")
  fail quarantine "$QUARANTINE_LIST still names row(s) this landing closes: ${hits}closed, they trip quarantine-expiry. Nothing merged: in this PR re-point each line's owner to the open row that carries the work, or delete the line to lift it, then push and re-run"
}

# shape_gate: shape-grow (its header holds the rules: no function or file over its cap grows, no copy is added). A
# repo whose CI runs it (a GitHub or Forgejo workflow at HEAD names it; dotfiles: lint, under gate; home-config:
# copies) gets its verdict from the checks pr_wait_checks reads, so it does not run here; elsewhere, and under --outage, it runs here, from
# the merge-base, so what <base> changed since never reads as this PR's. Both accept a body line
# "Dup: <row id> <name>..." as covering the copies it lists and "Bash: <row id> <tool>..." as covering the fleet
# tools whose bash it grows (a grown function, file or call has no escape since ar-6688 P11), and only this script reads the boards: each such row must be open (`[ ]`) or started (`[/]`) on a lab sheet (a reader of its own:
# item.sh and fleet-dispatch take only `[ ]` as open) and name every name on its
# line, so a made-up or closed id, or a row about something else, is no escape.
# gate: al-shape-gate
shape_gate() {
  local out rc=0 mb list kind id names row miss
  while read -r kind id names; do
    row=$(lab_row "$id" | grep -m1 '^[[:space:]]*- \[[ /]\]' || true)
    [ -n "$row" ] || fail shape "$kind: $id is not an open or started row on any sheet under ~/.notes/lab"
    [ -n "$names" ] || fail shape "$kind: $id lists nothing it covers: the line is \"$kind: <row id> <name>...\""
    miss=$(tr ' ,' '\n\n' <<<"$names" | grep . | while read -r f; do grep -qwF -- "$f" <<<"$row" || echo "$f"; done)
    [ -z "$miss" ] || fail shape "$kind: $id does not name $(paste -sd' ' <<<"$miss"): the row that owes the fix names each one its line lists"
  done < <(tr -d '\r' <<<"$body" | sed -nE 's/^[[:space:]]*(Dup|Bash):[[:space:]]*([a-z]+-[0-9]+)([^a-z0-9-].*)?$/\1 \2 \3/p')
  if [ "$outage" -eq 0 ] && git grep -qF shape-grow HEAD -- .github/workflows .forgejo/workflows 2>/dev/null; then
    echo "shape: CI runs shape-grow, so the checks carry its verdict"
    return 0
  fi
  mb=$(git merge-base HEAD "$remote/$base" 2>&1) || fail shape "git merge-base HEAD $remote/$base: $(lastline "$mb")"
  out=$("${SHAPE_GROW:-$LAND_BIN/shape-grow}" --body - "$mb" HEAD 2>&1 <<<"$body") || rc=$?
  list=$({ grep -v '^shape-grow: ' <<<"$out" || true; } | paste -sd';' | sed 's/;/; /g')
  case $rc in
    0) echo "shape: clean${list:+, covered: $list}" ;;
    1) fail shape "$list. $(grep -m1 '^shape-grow: fix' <<<"$out" | sed 's/^shape-grow: //')" ;;
    *) fail shape "shape-grow $mb HEAD: $(lastline "$out")" ;;
  esac
}

# dups_gate: a dotfiles PR (a repo named in DUPS_REPOS) adds no line that restates another home's instruction,
# the pairs fleet-bench's dup_pairs KPI counts against dup_pairs_max=0. Why: every chain-dup_pairs red since
# ar-6519 was a restated line an agent PR merged (#5594 wrote one line into five skills, private #429 one into
# release-coordinator), and the edit-time warning (context-budget-guard) is advisory and saw one file at a time
# (ar-9115). skill-drift --dups reads each changed doc of this checkout in place of its stowed twin; a pair
# stops the landing only when its line on this PR's side is one the PR added, so a pair main already has never
# blocks an unrelated PR. A checkout skill-drift cannot swap in (a plain clone, not the stowed checkout or a
# worktree of it) and a scorer that cannot run (no corpus, no homes file) refuse, never pass unchecked: from a
# plain clone every changed doc reads as outside the corpus, so #5594 would have scored 0 pairs.
DUPS_REPOS="${AGENT_LAND_DUPS_REPOS:-.dotfiles .dotfiles-private}"
dups_gate() {
  local me=${pr_ref%#*} mb top common added out f rc=0 hits files=() errf
  [[ " $DUPS_REPOS " == *" ${me##*/} "* ]] || return 0
  mb=$(git merge-base HEAD "$remote/$base" 2>&1) || fail dups "git merge-base HEAD $remote/$base: $(lastline "$mb")"
  top=$(git rev-parse --show-toplevel 2>&1) || fail dups "git rev-parse --show-toplevel: $(lastline "$top")"
  common=$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null)
  [ -n "$common" ] && for f in "$PUB_STOWED" "$PRIV_STOWED"; do [ "$(git -C "$f" rev-parse --path-format=absolute --git-common-dir 2>/dev/null)" = "$common" ] && f=ok && break; done
  [ "$f" = ok ] || fail dups "$top is neither $PUB_STOWED, $PRIV_STOWED nor a worktree of one, so skill-drift cannot read its docs in place of the stowed ones. Nothing merged: land it from such a checkout"
  # <abs path>:<line> for each line the PR adds to a doc, role or prompt (the kinds the dups corpus reads). A
  # rename is followed, so a moved doc adds only the lines it changed; quotePath off and the tab git puts after
  # a name with a space stripped, so the path is the file's own.
  added=$(git -c core.quotePath=false diff -U0 -M --diff-filter=AMR "$mb" HEAD -- '*.md' '*.role' | awk -v top="$top" '
    /^\+\+\+ b\// { f = substr($0, 7); sub(/\t$/, "", f); f = top "/" f; next }
    /^@@/ { split($3, a, ","); n = (a[2] == "" ? 1 : a[2]); for (i = 0; i < n; i++) print f ":" (substr(a[1], 2) + i) }')
  [ -n "$added" ] || { echo "dups: no doc line added"; return 0; }
  while IFS= read -r f; do files+=(--file "$f"); done < <(sed 's/:[0-9]*$//' <<<"$added" | sort -u)
  errf=$(scratch_mktemp)
  out=$("${SKILL_DRIFT:-$LAND_BIN/skill-drift}" --dups --json "${files[@]}" 2>"$errf") || rc=$?
  f=$(lastline "$(cat "$errf")")
  [ "$rc" -le 1 ] && jq -e .items >/dev/null 2>&1 <<<"$out" || fail dups "skill-drift --dups could not score the change (exit $rc): ${f:-$(lastline "$out")}. Nothing merged: land it from a machine with both dotfiles checkouts stowed"
  hits=$(jq -r --arg home "$HOME" --arg added "$added" '($added | split("\n")) as $new | .items[]
    | [.a, .b] | map(.at = "\(.file | sub("^~"; $home)):\(.line)") as $s
    | (if ($new | any(. == $s[0].at)) then $s elif ($new | any(. == $s[1].at)) then [$s[1], $s[0]] else empty end)
    | "\(.[0].file):\(.[0].line) restates \(.[1].file):\(.[1].line)"' <<<"$out" | sort -u | paste -sd';' | sed 's/;/; /g')
  # gate: al-dups-gate
  [ -z "$hits" ] || fail dups "$hits. Nothing merged: keep the fact in its one home and make the added line a link to it (skill-drift --dups names the winner), push and re-run"
  echo "dups: no added line restates another home"
}

# watch_gate <item json>: a red item for a Sentinel watch cannot close ok while its watch's probe
# still trips. The PR merged (and autopull ran for dotfiles), so it resolves the watch with this PR,
# which records the merge as the fix watermark (a windowed probe counts only events after it, fix-red
# step 5) and rechecks; a bare #N with no repo rechecks only. Still red means the fix did not clear
# it, or waits on a deploy: re-running agent-land once it clears closes the item and its board row.
# The move to done that follows rechecks it once more (agent-queue cmd_move): no flag skips that. A
# watch routed to alert or owned: is the ask's or owner's job, so neither check refuses on it; its PR
# still resolves the watch. So is one quarantined under an owner (watch_quarantine): it still trips, the
# line says under whom and until when, and the close goes through (ar-5973).
# gate: al-watch-gate
watch_gate() {
  local w out verb route
  w=$(json_watch "$1")
  watch_gate_taken "$1" "$w"
  watch_gate_adopt "$1" "$w"
  [ -n "$w" ] || return 0
  if route=$(watch_route_owned "$w"); then
    # Only the refusal is the owner's: the merge is still the fix watermark, so a windowed probe counts from it.
    [[ "$pr_ref" != */* ]] || out="$(watch_probe resolve "$w" --pr "$pr_ref")" || echo "agent-land: the fix watermark for $w: $out" >&2
    echo "watch $w routes to $route, so its close is not probed"
    return 0
  fi
  verb=(recheck "$w")
  [[ "$pr_ref" != */* ]] || verb=(resolve "$w" --pr "$pr_ref")
  out=$(watch_probe "${verb[@]}") || fail item "$out"
  echo "$out"
}

# watch_gate_taken <item json> <its own watch>: a red item that took over another red's cause (fix-red section 6
# tags the owner with its cause:) resolves that red's watch with this PR too, as watch_gate does its own, so a watch
# probed daily reads the fix now and not at its next pass. Why: free-routes kept its pre-fix TRIP after ar-9887's PR
# removed the route, and once TRIAGE_WATCH_AFTER passed triage read the merged fix as one that did not hold (ar-9891).
# Never refuses: the item's own red decides its close, and a taken watch that still trips is triage's to retry.
# The owner can be any item (fix-red names another project's work), red or not, so every cause: counts; the red causes
# (fleet-triage triage --causes) are read only for an item with a cause: that is not just its own watch's one.
watch_gate_taken() {
  local tags hashes causes h key w out verb
  tags=$(jq -r '.tags // ""' <<<"$1")
  hashes=$(tr ' ' '\n' <<<"$tags" | sed -n 's/^cause://p')
  [ -n "$hashes" ] || return 0
  [ -z "$2" ] || [ "$(grep -c . <<<"$hashes")" -gt 1 ] || return 0
  causes=$(red_causes) || { echo "agent-land: the causes this item took over were not resolved (fleet-triage triage --causes could not be read)" >&2; return 0; }
  while IFS= read -r h; do
    key=$(awk -F'\t' -v c="cause:$h" '{ n = split($1, t, " "); for (i = 1; i <= n; i++) if (t[i] == c) { print $2; exit } }' <<<"$causes")
    w=$(key_watch "$key") && [ "$w" != "$2" ] || continue
    verb=(recheck "$w")
    [[ "$pr_ref" != */* ]] || verb=(resolve "$w" --pr "$pr_ref")
    if out=$(watch_probe "${verb[@]}"); then echo "$out (a red this item took over)"; else echo "agent-land: $out (a red this item took over, left to triage)" >&2; fi
  done <<<"$hashes"
}

# watch_gate_adopt <item json> <its own watch>: an item adopt-prs filed for a stranded or blocked PR (tag adopt) rechecks each of ADOPT_WATCHES once its PR
# merges, so the watch drops that PR now. Why: #5885 merged at 20:45Z on its adopt item, pr-stranded kept the TRIP of
# its 20:13Z probe, and triage at 20:48Z reopened ar-9842 for a PR already landed. A recheck, not a resolve: this merge
# is no fix of the watch, so it sets no watermark. Skips the item's own watch, which watch_gate
# probes. Never refuses: a watch still tripping on another PR, or a lock busy past the recheck's own wait, is triage's.
watch_gate_adopt() {
  local out w
  [[ " $(jq -r '.tags // ""' <<<"$1") " == *" adopt "* ]] || return 0
  for w in $ADOPT_WATCHES; do [ "$w" = "$2" ] || if out=$(watch_probe recheck "$w"); then echo "$out (this adopted PR's watch)"; else echo "agent-land: $out (this adopted PR's watch, left to triage)" >&2; fi; done
}

# ledger_cause <store key> -> the fix(ledger) row's cause, ledger:<key>:unlisted, each byte notes' cause
# alphabet lacks as `_` and a `--` as `-_`; the `:unlisted` end keeps one repo's cause from prefixing another's.
ledger_cause() {
  local c=${1//[^A-Za-z0-9._\/@-]/_}
  printf 'ledger:%s:unlisted\n' "${c//--/-_}"
}

# listed_repo <store key>: sync-prs read the merged PR's repo, so a fix(ledger) row agent-land filed for it
# is done: retire it (notes keeps a row in hand). Never fails the landing.
listed_repo() {
  local board=${AGENT_LAND_LEDGER_BOARD:-agent-runtime} out
  out=$(notes ptask "$board" --owner agent retire --origin agent-land --within "$(ledger_cause "$1")" --keep 2>&1 </dev/null) ||
    echo "prs: the $board fix(ledger) row for $1 was not retired ($(lastline "$out"))" >&2
}

# unlisted_repo <store key>: the merged PR's repo is in no `schedules-sync repos` list (sync-prs exit
# 3). Says so with the fix, and files it on the outbox with its cause (notes exits 3 while that cause's
# row is open, so a second landing there files nothing new; listed_repo closes it once the store reads
# the repo). Never fails the landing: the merge stands.
unlisted_repo() {
  local board=${AGENT_LAND_LEDGER_BOARD:-agent-runtime} out rc=0
  # The agent store (`.agent`) is not on the Forgejo host the exporter reads (its repo API and git
  # answer 404 there; the store remote is forge-primary) and has no workflows, so FORGEJO_REPOS cannot list it:
  # the exporter would only add a source that never answers (ar-7236). No row is filed for it; if the store
  # moves onto that host, drop this case and list it.
  if [ "${1##*/}" = .agent ]; then
    echo "prs: $1 is the agent store: no CI and off the exporter's forge, so no ledger row is filed" >&2
    return 0
  fi
  echo "prs: $1 is in no schedules-sync repos list, so the run ledger never reads it and fleet-bench's cleanup hold reads it as unread: add it to the exporter's FEED_REPOS or FORGEJO_REPOS (home-config apps/github-runner-exporter/deployment.yaml) if it runs CI, else to a prsOnly tracker in project-map.json" >&2
  local row="fix(ledger): $1 is in no schedules-sync repos list, so nothing guards its main after a cleanup merge: add it to the exporter's repo list (home-config apps/github-runner-exporter/deployment.yaml) if it runs CI, else a prsOnly tracker in project-map.json #high #size/s"
  out=$(notes ptask "$board" --owner agent add --why runtime-fault "$row" --origin agent-land --cause "$(ledger_cause "$1")" 2>&1 </dev/null) || rc=$?
  case "$rc" in
    0 | 4) echo "prs: filed on the $board outbox" >&2 ;;
    3) echo "prs: its row is already open on $board, or the item that owns it holds it" >&2 ;;
    *) echo "prs: could not file it on $board ($(lastline "$out"))" >&2 ;;
  esac
}

# FIRST_ITEM_JQ: a jq def, first_item, the slug on a PR body's first "Item:" line ("" with none), as own_item reads it.
FIRST_ITEM_JQ='def first_item: ([(.body // "") | gsub("\r"; "") | split("\n")[] | select(startswith("Item:"))][0] // "" | capture("^Item: *(?<s>[^[:space:]]*)").s) // "";'

# split_gate: settle_prior sees only the PRs an item records, and a full landing closes the item, which frees
# every item held after: it. So before it, an open PR in any repo of this PR's owner whose body names the item
# (its first "Item:" line, as own_item reads it) refuses the landing as a recorded one does: the item is split,
# so this PR lands --partial and that one closes it. A re-run that records a merged PR is refused too, since
# recording it in full closes the item the same way. Why: ar-2653 closed on public #2278 while private #949,
# naming it, was open and unrecorded, freeing an after: hold early (2026-11-17, ar-2665). pr_open_naming
# reads GitHub's search (a PR opened under a minute ago may not be indexed yet; on a spent GraphQL budget the
# gh wrapper waits for its reset, ar-6683) and lists the owner's open Forgejo PRs, which GitHub cannot see.
# Then plan_pr_gate, for an open PR the item's plan names with no "Item:" line.
split_gate() {
  [ "$partial" -eq 0 ] && [[ "$pr_ref" == */*#* ]] || return 0
  local hits open
  # gate: al-split-gate
  hits=$(pr_open_naming "$item") ||
    { pair_held_requeue "the search for open PRs naming $item" "$(lastline "$hits")"; die "split: the search for open PRs naming $item failed, nothing touched: $(lastline "$hits"); re-run"; }
  open=$(jq -r --arg s "$item" --arg me "${pr_ref,,}" --arg f "$(pr_forge)" "$FIRST_ITEM_JQ"' .[]
    | select(first_item == $s)
    | select(.forge != $f or (.repository.nameWithOwner + "#" + (.number | tostring) | ascii_downcase) != $me)
    | .repository.nameWithOwner + "#" + (.number | tostring)' <<<"$hits" 2>&1) ||
    die "split: reading the open-PR search for $item: $(lastline "$open")"
  # gate: al-split-gate
  [ -z "$open" ] || split_refuse "$open" "names $item"
  plan_pr_gate "$hits"
  pair_branch_gate
}

# pair_branch_gate: a dotfiles item is split across the two repos, and the other half may be pushed with no PR yet,
# which no open-PR search sees. So before a full landing, a branch named for the item (<item> or <item>-*) on
# the pair checkout's origin with no PR in any state (so_branch_prs reads the forge live) refuses it: the
# landing would close the item and its private queue doc turns red until that half lands. Why: ar-8413 closed on
# public #5420 while its private half sat on ar-8413-compact-bound with no PR, so queue doc stayed red on every
# private PR until #385 merged it (2026-12-10, ar-8778). A pair checkout that is absent is said and skipped; one whose
# origin or PRs cannot be read refuses, as every split gate does, and --partial is the way out.
# A Forgejo pair whose origin cannot be listed while the forgejo hold stands for the item (PAIR_HOLD: the private forge
# is down) is read from its last snapshot instead: the checkout's cached origin heads (pair_cached_heads) and the PR
# store's PRs of each branch (store_branch_prs), never the forge, so a public landing goes through while it is down
# (ar-9975). Either one missing, or no hold, refuses as before.
pair_branch_gate() {
  local pair out ref b prs store='' bare=()
  case "${pr_ref%#*}" in
  */.dotfiles) pair=${OVERLAY_PRIVATE:-$PRIV} ;;
  */.dotfiles-private) pair=$PUB ;;
  *) return 0 ;;
  esac
  is_repo_root "$pair" || { echo "split: no checkout of the pair repo at $pair, so its pushed branches for $item are unread" >&2; return 0; }
  if ! out=$(git -C "$pair" ls-remote --heads origin "$item" "$item-*" 2>&1); then
    held_for_item "$PAIR_HOLD" && store=$(pair_cached_heads "$pair" "$(lastline "$out")") ||
      { pair_held_requeue "listing the branches of $pair" "$store"; die "split: listing the branches of $pair named for $item failed, nothing touched: $(lastline "$out")${store:+; $store}; re-run"; }
    out=$(sed 1d <<<"$store") store=${store%%$'\n'*}
  fi
  while read -r _ ref; do
    # ls-remote matches a pattern against the tail of a ref, so wip/<item> and the like come back too: only a head named for the item counts.
    [ "$ref" = "refs/heads/$item" ] || [[ "$ref" == "refs/heads/$item-"* ]] || continue
    b=${ref#refs/heads/}
    if [ -n "$store" ]; then prs=$(store_branch_prs "$store" "$b"); else prs=$(so_branch_prs "$pair" "$b"); fi ||
      { pair_held_requeue "reading the PRs of $pair's branch $b" "${store:+the PR store: $(lastline "$prs")}"; die "split: reading the PRs of $pair's branch $b failed, nothing touched${store:+ (the PR store: $(lastline "$prs"))}; re-run"; }
    [ "$(jq length <<<"$prs")" -gt 0 ] || bare+=("$b")
  done <<<"$out"
  [ "${#bare[@]}" -eq 0 ] && return 0
  # gate: al-split-gate
  die "$(basename "$pair") has ${bare[*]} pushed with no PR, so $item's other half is not open, and a full landing would close it: open that PR with \"Item: $item\" on its first line (or delete the branch if it is no work of $item's), then re-run; or land #$pr --partial (agent-land $pr${repo:+ --repo $repo} --item $item --partial) and finish the item with that PR"
}

# pair_cached_heads PAIR WHY: the forge-down read of PAIR's heads named for the item, from the refs its last fetch cached
# (refs/remotes/origin/*: dotfiles-autopull fetches every head of both checkouts), WHY the failed ls-remote. Its first
# line is PAIR's PR store name (HOST/OWNER/REPO), the rest the heads as ls-remote prints them; stderr says what was
# read. rc 1 with the reason on stdout when PAIR is not on Forgejo (GitHub's PRs have no stand-in here) or has no
# cached head at all (never fetched). While its forge is down nothing can push to it, so the cache lags only by what
# was pushed after the last good fetch (dotfiles-autopull's timer, every 15 minutes); a deleted branch it still holds
# refuses, as the gate says. No fetch time is named: a failed fetch rewrites FETCH_HEAD empty, so its mtime is the
# outage's, and git records no time of the last good one.
pair_cached_heads() {
  local repo refs
  repo=$(so_forgejo_repo "$1" 2>/dev/null) && [ -n "$repo" ] || { echo "$1 is not on Forgejo, so it has no PR store stand-in"; return 1; }
  # As ls-remote prints a head: refs/remotes/origin/<b> reads refs/heads/<b>.
  refs=$(git -C "$1" for-each-ref --format='%(objectname)%09refs/heads/%(refname:lstrip=3)' refs/remotes/origin/ 2>/dev/null) || refs=''
  [ -n "$refs" ] || { echo "$1 has no cached origin heads"; return 1; }
  echo "split: listing the branches of $1 failed ($2) under the $PAIR_HOLD hold, so the gate reads its cached origin heads and their PRs from the PR store" >&2
  printf '%s\n%s\n' "$repo" "$refs"
}

# store_branch_prs STORE BRANCH: the PRs of BRANCH in any state, as so_branch_prs lists them, from the PR store's last
# snapshot of STORE (HOST/OWNER/REPO; schedules-sync prs --stale-ok); stderr names a snapshot past 30 minutes. A store
# with no answer fails, the reason on stdout.
store_branch_prs() {
  local out err rc=0
  err=$(scratch_mktemp) || { echo "no scratch file"; return 1; }
  out=$("${SCHEDULES_SYNC:-schedules-sync}" prs "$1" --state all --branch "$2" --stale-ok 2>"$err") || rc=$?
  if [ "$rc" -ne 0 ] || [ -z "$out" ]; then
    out=$(lastline "$(<"$err")"); rm -f "$err"
    echo "${out:-schedules-sync prs $1 exited $rc with no answer}"; return 1
  fi
  [ ! -s "$err" ] || echo "split: $(lastline "$(<"$err")")" >&2
  rm -f "$err"
  jq -ce 'if type == "array" then [.[] | {number, state, headRefOid: .head_sha, repo: (.repo | split("/")[1:] | join("/"))}] else error("not a PR list") end' <<<"$out" 2>&1 ||
    { echo "schedules-sync prs $1: not a PR list"; return 1; }
}

# PAIR_HOLD: the agent-hold resource set while the private forge cannot be read (agent-hold set forgejo).
PAIR_HOLD="${AGENT_LAND_PAIR_HOLD:-forgejo}"

# pair_held_requeue WHAT [WHY]: a read of a dotfiles landing's forges (WHAT names it) failed, and WHY says why no
# snapshot stood in for it (pair_branch_gate). While PAIR_HOLD is in
# force for the item, that is the outage the hold names and a re-run cannot pass, so the item's own session parks
# it behind the hold (hold_requeue, exit 6). A hand session or a dry run is refused with the requeue command. No
# hold in force (or a requeue that fails) returns, and the caller refuses as before. Why: on 2026-12-13 sessions
# died here on the private forge's 403 under the forgejo hold with "re-run", held green PRs for hours and tripped
# fleet-bottleneck each day (ar-9614).
pair_held_requeue() {
  case "${pr_ref%#*}" in */.dotfiles | */.dotfiles-private) ;; *) return 0 ;; esac
  held_for_item "$PAIR_HOLD" || return 0
  if own_run; then hold_requeue "$PAIR_HOLD" "$1 failed${2:+ ($2)}"; return 0; fi
  die "$1 failed while ${held_line#held: }${2:+ ($2)}, nothing touched: re-run once it is released, or put $item behind it (agent-queue requeue $item --hold $PAIR_HOLD) and end the session"
}

# held_for_item RES [NAMES]: rc 0 while hold RES stands for the item as dispatch reads it (agent-hold check --no-caller, with
# its grant NAMES, looked up when not given), its hold line in $held_line; rc 1 when it is free, the read fails, or there is no item.
held_for_item() {
  local names rc=0
  [ -n "${item:-}" ] || return 1
  names=${2:-}
  [ -n "$names" ] || names=$(aq_retry grant-names "$item" 2>/dev/null) || names=$item
  # shellcheck disable=SC2086 # a word list: one --for name each
  held_line=$("$HOLD_BIN" check "$1" --no-caller --for $names 2>&1) || rc=$?
  held_line=$(lastline "$held_line")
  [ "$rc" -eq 1 ]
}

# own_run: this is the item's own session (AGENT_QUEUE_ITEM) and no dry run, so it may move the item.
own_run() { [ -n "${item:-}" ] && [ "${dry:-0}" -eq 0 ] && [ "${AGENT_QUEUE_ITEM:-}" = "$item" ]; }

# hold_requeue RES WHY: hold RES ($held_line, from held_for_item) stops this landing and no re-run in this session can
# pass, so the item goes back to the queue behind it (agent-queue requeue --hold: tags hold:RES; agent-hold release
# wakes dispatch, which restarts it) with this PR in open_pr:, which the next run's brief continues, and agent-land
# exits 6: end with /wind-down, not auto. A requeue that fails is said and returns, and the caller refuses as before.
hold_requeue() {
  local out
  # Requeue first, so a failed requeue leaves the item as it was; open_pr: then names the PR for the next run's brief.
  if out=$(aq_retry requeue "$item" --hold "$1" 2>&1); then
    out=$(aq_retry set "$item" "open_pr=$pr_ref" 2>&1) || echo "agent-land: could not record open_pr:$pr_ref on $item: $(lastline "$out")" >&2
    echo "agent-land: $2 while ${held_line#held: }, so no re-run can pass: $item is requeued behind hold $1 with $pr_ref in open_pr:, and dispatch restarts it on release; end this session now (/wind-down, not auto)" >&2
    exit 6
  fi
  echo "agent-land: requeueing $item behind hold $1 failed: $(lastline "$out")" >&2
}

# split_refuse OPEN WHY: refuse a full landing while the PRs OPEN lists (one a line) are open, naming the way
# out: this PR --partial, then the others, the last with the full flags.
split_refuse() {
  local ref=${1%%$'\n'*}
  # gate: al-split-gate
  die "$(tr '\n' ' ' <<<"$1")is open and $2, which a full landing would close: land #$pr --partial (agent-land $pr${repo:+ --repo $repo} --item $item --partial), then $ref with the full flags (agent-land ${ref##*#} --repo ${ref%#*} --item $item), any other listed first with --partial; if $ref is not $item's work, drop its \"Item: $item\" line or its mention in the plan"
}

# pr_forge: the forge this landing is on, as pr_open_naming tags its PRs (gh or fj).
pr_forge() { if [ -n "$fj" ]; then echo fj; else echo gh; fi; }

# plan_pr_gate HITS: the item's own plan (the session plan one-shot writes, $PLAN_STORE/_live/<item>.md, and a
# --plan pointer stub) names the PRs its work spans, and one still open on either forge (pr_open_listed, read
# only when the plan names one) refuses a full landing as an "Item:" line does, unless its body's first
# "Item:" line names another item (that one is another item's work the plan only mentions). Only a ref
# naming its repo counts (plan_pr_refs): a bare #N is ambiguous across the repos one item spans, and the
# phase tick writes one from any repo. The multi-phase plan an item's plan: names is not read, since its
# other phases' PRs are other items'. Why: hc-730 closed on public #3979, landed without --partial, while
# Forgejo .dotfiles-private#1, which its plan named and whose body had no "Item:" line, was still open
# (2026-11-30, ar-7466).
plan_pr_gate() {
  local own="$PLAN_STORE/_live/$item.md" files=() refs all open
  [ ! -f "$own" ] || files+=("$own")
  [ -z "${stub:-}" ] || [ "$(readlink -f "$stub")" = "$(readlink -f "$own")" ] || files+=("$stub")
  [ "${#files[@]}" -gt 0 ] || return 0
  refs=$(plan_pr_refs "${files[@]}")
  [ -n "$refs" ] || return 0
  all=$(pr_open_listed "$1") ||
    { pair_held_requeue "listing open PRs for the refs ${files[*]} names"; die "split: listing open PRs for the refs ${files[*]} names failed, nothing touched: $(lastline "$all"); re-run"; }
  open=$(jq -r --arg refs "$refs" --arg s "$item" --arg me "${pr_ref,,}" --arg f "$(pr_forge)" "$FIRST_ITEM_JQ"' ($refs | split("\n")) as $r | .[]
    | (.repository.nameWithOwner | ascii_downcase) as $n | ($n + "#" + (.number | tostring)) as $full
    | ($full | sub("^[^/]*/"; "")) as $short
    | select(.forge != $f or $full != $me)
    | select(first_item | . == "" or . == $s)
    | select(any($r[]; . == $full or . == $short or "." + . == $short))
    | .repository.nameWithOwner + "#" + (.number | tostring)' <<<"$all" 2>&1) ||
    die "split: reading the open PRs ${files[*]} names: $(lastline "$open")"
  # gate: al-split-gate
  [ -z "$open" ] || split_refuse "$open" "named by the plan ${files[*]}, so $item's work is not all landed"
}

# plan_pr_refs FILE...: the PR refs the files name, lower case, one a line: owner/repo#N, repo#N
# (also written "repo #N", which "home-config #1665" is) and a PR URL as owner/repo#N. A word before
# " #N" that is no repo of the owner matches no open PR, so prose ("landed as #12") costs nothing.
plan_pr_refs() {
  sed -E 's|https?://[^/[:space:]]+/([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)/pulls?/([0-9]+)|\1#\2|g' "$@" |
    grep -oE '(^|[^A-Za-z0-9_./-])([A-Za-z0-9_.-]+/)?[A-Za-z0-9_.-]+ ?#[0-9]+' |
    sed -E 's/^[^A-Za-z0-9_.-]//; s/ #/#/' | tr '[:upper:]' '[:lower:]' | sort -u || true
}

# foreign_merge: a squash lands only the head's tree, so it drops every parent the head merged in. A
# merge on the head's first-parent line whose first parent is on <base> and whose second is not is
# another history merged onto the base (a Forgejo catch-up of the GitHub mirror's main), so it lands as
# a merge commit, which keeps that parent: .dotfiles-private#3 was squashed and the mirror's push stayed
# non-fast-forward (ar-7535). A merge-up of <base> (second parent on it) or a `git pull` of the PR's own
# branch (first parent off it) still squashes. Only the first-parent line: a merge inside a side branch
# is that branch's own history, which a squash is meant to fold. A second parent off <base> is checked
# again after a fetch, so a base that moved on since catch_up's fetch never reads a merge-up as foreign.
foreign_merge() {
  local m merges fetched='' out
  [ "$method" = --squash ] || return 0
  merges=$(git rev-list --first-parent --merges "$remote/$base..HEAD" 2>&1) ||
    fail merge "listing the head's merges on $remote/$base: $(lastline "$merges")"
  for m in $merges; do
    on_base "$m^1" || continue
    on_base "$m^2" && continue
    if [ -z "$fetched" ]; then
      out=$(git fetch -q "$remote" 2>&1) || fail merge "fetching $remote before reading ${m:0:8}'s parents: $(lastline "$out")"
      fetched=1
      on_base "$m^2" && continue
    fi
    method=--merge
    echo "merge: ${m:0:8} merges a history from outside $remote/$base onto it, so #$pr lands as a merge commit, which keeps that parent, not a squash"
    return 0
  done
}

# on_base REV: 0 when REV is on <remote>/<base>, 1 when not. A git error (a missing ref or object) fails
# the merge step: read as either answer, it would pick the merge method from a fault.
on_base() {
  local rc=0 err
  err=$(git merge-base --is-ancestor "$1" "$remote/$base" 2>&1) || rc=$?
  [ "$rc" -le 1 ] || fail merge "reading whether $1 is on $remote/$base: $(lastline "$err")"
  return "$rc"
}
