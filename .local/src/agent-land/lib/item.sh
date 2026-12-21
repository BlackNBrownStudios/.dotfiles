# shellcheck shell=bash
# agent-land lib/item.sh: The item side of a landing: proving the PR is this item's (own_item, own_merged, supersedes_mine, canon_item_refs, settle_prior), stamping and linking it, then the after-merge steps: deploy, roles, credit, closing board and plan rows, and the --partial marker.
# Function definitions only; the entry point sources it (docs/architecture.md "Fleet code").

# once_done -> how a done item takes this PR: "rerun" when it owns row closure (the first PR
# on older items without closing_pr, a re-run after a failed board step), "again" when it is a later one, "more" when the item carries none in this
# repo yet. A second PR in one repo is refused: that is a second task, so it gets its own item.
once_done() {
  local refs ref i closing_pr
  read -ra refs <<<"$(jq -r '.pr // ""' <<<"$it")"
  # A bare ref (a PR whose URL did not parse, or an old item) matches on its number alone.
  for i in "${!refs[@]}"; do
    [ "${refs[i]}" = "$pr_ref" ] || { [[ "${refs[i]}" != */*#* || "$pr_ref" != */*#* ]] && [ "${refs[i]##*#}" = "$pr" ]; } ||
      continue
    closing_pr=$(jq -r '.closing_pr // ""' <<<"$it")
    if [ "$closing_pr" = "$pr_ref" ] || { [ -z "$closing_pr" ] && [ "$i" -eq 0 ]; }; then
      echo rerun
    else
      echo again
    fi
    return 0
  done
  [[ "$pr_ref" == */*#* ]] || die "queue item $item is done, and #$pr names no repo to add it under"
  # An open item can still say it carries more PRs; a done one cannot.
  local out="" state=done
  if [ "$(jq -r .state <<<"$it")" != done ]; then
    state=open out="; if both are this item's work, agent-queue set $item partial=yes and re-run"
  fi
  for ref in "${refs[@]}"; do
    [[ "$ref" == */*#* ]] || die "queue item $item is $state and already carries a bare pr:$ref, which names no repo to tell #$pr apart from"
    [[ "$ref" != "${pr_ref%#*}#"* ]] ||
      die "queue item $item is $state and already carries $ref, and an item carries one PR per repo: give #$pr its own item (agent-queue add --running), then --item <that slug>$out"
  done
  echo more
}

# item_pr_gate: enforce the one-PR-per-repo rule on done items and on open items without --partial.
# gate: al-item-pr-gate
item_pr_gate() {
  if [ "$(jq -r .state <<<"$it")" = done ]; then
    once_done || return $?
  elif [ -n "$it_pr" ] && [ "$partial" -eq 0 ] && [ "$(jq -r '.partial // ""' <<<"$it")" != yes ]; then
    # An open item takes the same one-PR-per-repo rule, unless a --partial landing (this one, or an
    # earlier one that left partial: yes) says it carries more PRs: a brief that asks for two PRs in one
    # repo lands both on its one item. Why: release-windows-only had to file ucp-1987 for #2397 (2026-11-12).
    once_done >/dev/null || return $?
  fi
}

# The notes argv that closes the item's row (`row`, "<project>:<key>", agent-queue's one
# definition), one word a line, as fleet-dispatch reads it; empty for an item with no row.
set_row() {
  row=$(jq -r 'select((.row // "") != "") | (.row | split(":")) as $r
    | (if (.profile // "") != "" then ["--profile", .profile] else [] end) + ["ptask", $r[0]]
      + (if (.owner // "agent") == "agent" then ["--owner", "agent"] else [] end)
      + ["done", ($r[1:] | join(":")), "--proof"] | .[]' <<<"$it")
}

# body_norm: stdin's text without CRs, "Item:" lines (item-line adds or rewrites one) or trailing blanks.
body_norm() { tr -d '\r' | sed -e '/^Item: /d' -e 's/[[:space:]]*$//'; }

drop_body_scratch() {
  local want f
  want=$(printf '%s\n' "$1" | body_norm)
  [ "${#want}" -ge "$SCRATCH_BODY_MIN" ] || return 0
  while IFS= read -r -d '' f; do
    if [ "$(body_norm <"$f")" = "$want" ] && rm -f -- "$f"; then echo "scratch: deleted $f, a copy of the merged body"; fi
  done < <(find "$HOME/.cache" -maxdepth 1 -type f \( -name '*.md' -o -name '*.txt' \) -size -64k -print0 2>/dev/null)
}

# score_body: the merged body's score against comms-standard (channel pr-body), after drop_body_scratch.
# A score, never a gate: the PR is already merged, and the line tells its author what to fix in the next one.
score_body() {
  local body out rc=0
  body=$(pr_view body .body 2>&1) || { echo "body: not scored ($api pr view: $(lastline "$body"))"; return 0; }
  drop_body_scratch "$body"
  command -v comms-lint >/dev/null 2>&1 || { echo "body: not scored (no comms-lint on PATH)"; return 0; }
  out=$(printf '%s\n' "$body" | comms-lint --channel pr-body - 2>&1) || rc=$?
  case "$rc" in
  0) echo "body: passes comms-lint --channel pr-body" ;;
  1) echo "body: $(lastline "$out") First: $(printf '%s\n' "$out" | sed -n '1s/^ *//p')" ;;
  *) echo "body: not scored ($(lastline "$out"))" ;;
  esac
}

# own_repo: git, the merge proof and autopull all read this checkout, so a PR in another repo is
# refused here, before anything is touched: from the wrong checkout its merge proof would test the
# wrong graph, or pass on an unrelated PR that shares the number.
own_repo() {
  local here want=${pr_ref%#*}
  if [ -n "$fj" ]; then here=$fj_repo; else here=$(origin_repo .) || here=""; fi
  [ -n "$here" ] || { echo "repo: not checked, this checkout has no origin"; return 0; }
  [[ "$pr_ref" == */*#* && "${here,,}" != "${want,,}" ]] || return 0
  fail repo "#$pr is $pr_ref (${repo_from:-the repo gh picks here}), but this checkout's $remote is $here: run from a checkout of ${pr_ref%#*}${repo_from:+, or pass --repo $here for $here#$pr}"
}

# own_item: an item this run did not name is only the session's guess ($AGENT_QUEUE_ITEM, or agent-queue
# mine), so before anything is touched it takes only a PR that is its work. First the repo: a session
# lands side PRs in other repos, and one outside the item project's repo (its tracker `repo`, else the
# project) would close the item and its row with a PR that is not their work (2026-11-07:
# dotfiles-private#652, a store-console skill fix, closed shape-city-steam-console and row ucp-1207).
# Then the PR itself: a session lands side fixes in its item's repo too, and parallel subagents of one
# coordinator share its Claude session id, so `agent-queue mine` can return a sibling's item. Such an
# item takes only a PR it records (pr:, open_pr:) or whose body names it on an "Item: <slug>" line; any
# other PR is refused, a body naming another queue item with that item in the message, so stamp_item
# only adds the line for an item --item named or one that records the PR. Not the branch: `branch:` is
# the last push the Stop hook saw, and a run that re-cuts its branch lands from the new one in the same
# turn. Why: home-config #1195 got a sibling subagent's "Item:" line on 2026-11-18 (ar-3047), and
# unity-core-playground#2985, an iOS side fix with no "Item:" line, closed its session's overnight
# release watch on 2026-11-20 (ar-3970). --item claims either.
# gate: al-own-item
own_item() {
  [ -n "$implied" ] || return 0
  local ref refs named rc=1 project want got name=${pr_ref%#*}
  if [[ "$pr_ref" == */*#* ]] && [ -f "$PROJECT_MAP_FILE" ]; then
    name=${name#*/}
    project=$(jq -r '.project // ""' <<<"$it")
    if [ -n "$project" ]; then
      want=$(project_repo_name "$project")
      got=$(project_of_repos_json "$name" | jq -r --arg n "$name" '.[$n] // ""')
      # gate: al-own-item
      [ "${got,,}" = "${want,,}" ] ||
        die "#$pr is in ${pr_ref%#*} ($got), and $item, taken from $implied, is a $project item in $want: a PR outside the item's repo names its item. Pass --item $item if this PR is that item's work (with --partial while its own PR is still to land), or give it its own item (agent-queue add --running --project $got \"<type(area): title>\") and pass --item <that slug>"
    fi
  fi
  [ -z "$sup_ref" ] || return 0
  read -ra refs <<<"$it_pr"
  for ref in "${refs[@]}" $(jq -r '.open_pr // ""' <<<"$it"); do
    [ "$ref" = "$pr_ref" ] || { [[ "$ref" != */*#* || "$pr_ref" != */*#* ]] && [ "${ref##*#}" = "$pr" ]; } || continue
    return 0
  done
  body=$(pr_view body .body 2>&1) || fail item-line "$api pr view: $(lastline "$body")"
  named=$(tr -d '\r' <<<"$body" | sed -n '/^Item: */{s/^Item: *\([^[:space:]]*\).*/\1/p;q;}')
  [ "$named" != "$item" ] || return 0
  # A placeholder ("Item: <slug>", "Item: n/a") names no item, as no line does.
  if [ -n "$named" ]; then
    rc=0
    aq_retry show "$named" >/dev/null 2>&1 || rc=$?
    [ "$rc" -ne "$QUEUE_BUSY" ] || die "the queue is locked by another writer: nothing touched, re-run"
  fi
  [ "$rc" -eq 0 ] &&
    die "#$pr ($pr_ref) is not $item's work, taken from $implied: its body names its item, $named. Pass --item $named for the item #$pr is the work of, or --item $item if it is this item's"
  die "#$pr ($pr_ref) may be a side fix, not $item's work, taken from $implied: its body has no \"Item: $item\" line and $item does not record it. If it is $item's work, add that line to the body or pass --item $item; else give it its own item (agent-queue add --running --project <p> \"<type(area): title>\") and pass --item <that slug>"
}

# own_merged: a MERGED PR skips own_head, which is what ties an open PR to this checkout. So it must
# be the item's some other way: the item records it (a re-run, or a --pr-only item; a bare ref by its
# number, as once_done reads it), its body has "Item: <slug>" (one-shot writes it, and this script
# stamps it before any merge), or its head commit is in this checkout's HEAD. Not the branch name:
# recycled worktrees reuse agent-N names across tasks.
own_merged() {
  local ref refs
  read -ra refs <<<"$it_pr"
  for ref in "${refs[@]}"; do
    [ "$ref" != "$pr_ref" ] && { [[ "$ref" == */*#* ]] || [ "$ref" != "$pr" ]; } || return 0
  done
  body=$(pr_view body .body 2>&1) || fail item-line "$api pr view: $(lastline "$body")"
  ! grep -qxF "Item: $item" <<<"${body//$'\r'/}" || return 0
  ! git merge-base --is-ancestor "$head_oid" HEAD 2>/dev/null || return 0
  [ -z "$sup_ref" ] || return 0
  fail match "#$pr ($pr_ref, from $head_ref) is merged, and nothing ties it to $item: its body has no \"Item: $item\" line, its head ${head_oid:0:8} is not in this checkout's HEAD, and the item records ${it_pr:-no PR}. A PR in another repo: run from a checkout of it, with --repo <owner>/<repo>. If #$pr replaced $item's own PR and you closed that one: --supersedes <its number>"
}

# supersedes_mine: --supersedes <n> says merged #pr replaced the item's own PR #n, closed unmerged, so #pr
# lands the item though its body names its own session's item and its head is not in this checkout. #n
# must be in #pr's repo (a bare number, read there), CLOSED, opened before #pr merged (an older merged PR
# replaced nothing), and the item's by own_merged's ties (its body's "Item: <slug>", its head in this
# checkout's HEAD, or the item's pr: or open_pr:). Sets sup_ref, and takes a recorded #n off the item read
# here (drop_sup), since settle_prior refuses a closed one and once_done a second in the same repo; the
# queue keeps it until the record step writes the lists, so a refusal before then leaves the item as it was.
# Why: 2026-11-11 unity-core-playground agent-17 closed #2271 for agent-5's merged #2276, and nothing tied
# #2276 to its item, so the item stayed open and the session read closed without merging (bk-3).
supersedes_mine() {
  local out st sh opened merged_at ref refs
  [ "$state" = MERGED ] || die "--supersedes takes a merged PR, and #$pr is $state: let the session that made it land it, then re-run"
  ref="${pr_ref%#*}#$sup"; [[ "$pr_ref" == */*#* ]] || ref=$sup
  out=$(pr=$sup; pr_view state,headRefOid,body,createdAt '{state, headRefOid, body, createdAt} | tojson' 2>&1) ||
    die "--supersedes $sup: $api pr view $sup in ${pr_ref%#*}: $(lastline "$out")"
  read -r st sh opened < <(jq -r '"\(.state) \(.headRefOid) \(.createdAt)"' <<<"$out")
  case "$st" in
  CLOSED) ;;
  MERGED) die "--supersedes $sup: #$sup merged, so nothing replaced it: land it with agent-land $sup" ;;
  *) die "--supersedes $sup: #$sup in ${pr_ref%#*} is ${st:-unreadable}, not closed: close it first (gh pr close $sup --comment \"superseded by #$pr\"), then re-run" ;;
  esac
  merged_at=$(pr_view mergedAt .mergedAt 2>&1) || die "--supersedes $sup: $api pr view $pr: $(lastline "$merged_at")"
  opened=$(iso_epoch "$opened") && merged_at=$(iso_epoch "$merged_at") ||
    die "--supersedes $sup: cannot read when #$sup opened or #$pr merged"
  [ "$merged_at" -ge "$opened" ] || die "--supersedes $sup: #$pr merged before #$sup was opened, so it did not replace it"
  read -ra refs <<<"$it_pr"
  # Here-strings, not pipes into grep -q: under pipefail a writer cut off by grep's early exit reads as no match.
  if ! grep -qxF "Item: $item" <<<"$(jq -r '.body // ""' <<<"$out" | tr -d '\r')" &&
    ! git merge-base --is-ancestor "$sh" HEAD 2>/dev/null &&
    ! grep -qxF -e "$ref" -e "$sup" <<<"$(printf '%s\n' "${refs[@]}" $(jq -r '.open_pr // ""' <<<"$it"))"; then
    die "--supersedes $sup: nothing ties #$sup to $item: its body has no \"Item: $item\" line, its head ${sh:0:8} is not in this checkout's HEAD, and the item does not record it"
  fi
  sup_ref=$ref
  echo "supersedes: #$sup closed, replaced by #$pr"
  it=$(drop_sup <<<"$it")
  it_pr=$(jq -r '.pr // ""' <<<"$it")
}

# drop_sup: stdin's item JSON without the superseded PR in pr:, and its merge commit out of merged: at the same
# place. Lists out of step (a merged: neither empty nor as long as pr:) are left as they are, for settle_prior
# to refuse.
drop_sup() {
  jq -c --arg a "$sup_ref" --arg b "$sup" '
    (.pr // "" | split(" ") | map(select(. != ""))) as $p | (.merged // "" | split(" ") | map(select(. != ""))) as $m
    | if ($p | any(. == $a or . == $b) | not) or (($m | length) != 0 and ($m | length) != ($p | length)) then .
      else [range($p | length) | select($p[.] != $a and $p[.] != $b)] as $k
        | .pr = ([$k[] | $p[.]] | join(" ")) | .merged = ([$k[] | $m[.] // empty] | join(" ")) end'
}

# landed_by: sets lb to the set argument that adds "<this session>=<pr_ref>" to the item's landed_by:
# pairs, read from $it, or to nothing with no session id or no repo in pr_ref. The nightly outcomes pass credits each session
# with the PRs it landed from these pairs (queue_index); sessions: alone cannot say which one did (ar-2779).
landed_by() {
  local sid="${CLAUDE_CODE_SESSION_ID:-}" cur
  lb=()
  # A pr_ref that fell back to the bare argument names no repo, which agent-queue set refuses after the merge.
  [ -n "$sid" ] && [[ "$pr_ref" =~ ^[^/]+/[^/#]+#[0-9]+$ ]] || return 0
  cur=$(jq -r '.landed_by // ""' <<<"$it")
  [[ " $cur " == *" $sid=$pr_ref "* ]] || cur="${cur:+$cur }$sid=$pr_ref"
  lb=("landed_by=$cur")
}

# other_session: exit 0 when another session owns this queue item (its session: names another
# tmux session, or it has none and sessions: lists only other Claude sessions), so a landing does not
# claim it and tie this session to it: a --partial one while the item still runs (tilecast 2026-11-18, ar-3368), a final one by a coordinator that is not its worker (ar-8585).
other_session() {
  local sid="${CLAUDE_CODE_SESSION_ID:-}" cur tsess n
  [ -n "$sid" ] || return 1
  [ -z "${AGENT_QUEUE_ITEM:-}" ] || [ "$item" != "$AGENT_QUEUE_ITEM" ] || return 1
  [ -z "$implied" ] || return 1
  cur=$(jq -r '.sessions // ""' <<<"$it")
  [[ " $cur " != *" $sid "* ]] || return 1
  # session: is <server>:<session>, the form agent-queue's own_session records. Its own tmux
  # session is this one (a resumed session has a new id), and one this landing cannot name
  # (no tmux) is not known to be another's, so it claims as before.
  tsess=$(jq -r '.session // ""' <<<"$it")
  [ -n "$tsess" ] || { [ -n "$cur" ]; return; }
  [ -n "${TMUX:-}" ] && n=$(tmux display-message -p '#{session_name}' 2>/dev/null) && [ -n "$n" ] || return 1
  [ "$tsess" != "$(basename "${TMUX%%,*}"):$n" ]
}

# stamp_item: the PR body names its work item on one "Item: <slug>" line. A body that already has it
# is left alone; any other "Item:" line is replaced, else the line is appended. Before the checks,
# so a CI job that reads the body runs on the stamped one. On a MERGED PR an "Item:" line naming another
# queue item is that item's link (landing a duplicate item on the PR that did its work must not cut it),
# so it stays; a placeholder or an unknown slug is rewritten as on an open PR (ar-4252).
stamp_item() {
  local new out named
  [ -n "$body" ] || body=$(pr_view body .body 2>&1) || fail item-line "$api pr view: $(lastline "$body")"
  if grep -qxF "Item: $item" <<<"${body//$'\r'/}"; then
    echo "item-line: present"
    return 0
  fi
  if [ "$state" = MERGED ]; then
    named=$(tr -d '\r' <<<"$body" | sed -n '/^Item: */{s/^Item: *\([^[:space:]]*\).*/\1/p;q;}')
    if [ -n "$named" ] && aq_retry show "$named" >/dev/null 2>&1; then
      echo "item-line: merged body names another item ($named), left as is"
      return 0
    fi
  fi
  if grep -q '^Item: ' <<<"$body"; then
    new=$(I="Item: $item" awk '/^Item: / { $0 = ENVIRON["I"] } { print }' <<<"$body")
  else
    new=$(printf '%s\n\nItem: %s' "$body" "$item")
  fi
  out=$(printf '%s\n' "$new" | pr_edit_body 2>&1) || fail item-line "$api pr edit: $(lastline "$out")"
  body=$new
  echo "item-line: added \"Item: $item\" to the body"
}

# link_task_row: an item with no row links the row its PR body's "Task: <id>" line names, when that id
# is one open row on the boards (as close_rows reads them), so the row closes on landing (ar-4231).
# An id that is one closed row (done or dropped before its PR landed) is recorded as the item's row and
# left closed, so the release that ships the PR names the row it did: adopt-prs landed five PRs of
# dropped rows with no row, and `hub releases check` named each (ar-5591). An id that is no row
# (mistyped, a text key) links nothing and says so. An item already done (done_as more or again)
# links nothing: its board step leaves the row to its closing PR.
# The stranded-PR sweep's item (adopt-prs, from: auto:adopt, with an outbox row of its own or none) never
# links an open row whose last item was returned unfinished: the PR it lands is only part of that goal, so the
# row goes back to open with the PR noted once it merges (part_row, reopen_part_row), not closed nor left
# started (ar-10399). Any other item lands its Task: row as above: its session chose to finish that goal.
link_task_row() {
  local task_id feed hit prof proj lane noted back='' out sweep=''
  [ -z "$done_as" ] || return 0
  [ "$(jq -r '.from // ""' <<<"$it")" != auto:adopt ] || sweep=1
  [ -z "$row" ] || [ -n "$sweep" ] || return 0
  task_id=$(tr -d '\r' <<<"$body" | sed -n '/^[[:space:]]*Task:/{s/^[[:space:]]*Task:[[:space:]]*\([^[:space:]]*\).*/\1/p;q;}')
  [ -n "$task_id" ] || return 0
  [ "$task_id" != "$(jq -r '.row // "" | sub("^[^:]*:"; "")' <<<"$it")" ] || return 0
  feed=$(notes board --json 2>/dev/null) || { [ -n "$row" ] || echo "item-row: notes board --json failed, so Task: $task_id is not linked"; return 0; }
  hit=$(jq -r --arg id "$task_id" --arg n "$(part_note)" '[.rows[]? | select(.id == $id)] | if length == 1 then .[0] | [.profile // "", .project // "", .owner // "", (if any(.details[]?; . == $n) then "1" else "" end)] | join("\u001f") else empty end' <<<"$feed" 2>/dev/null) || hit=''
  if [ -z "$hit" ]; then [ -n "$row" ] || record_closed_row "$task_id"; return 0; fi
  IFS=$'\x1f' read -r prof proj lane noted <<<"$hit"
  [ -z "$sweep" ] || back=$(returned_last "$proj:$task_id")
  if [ -n "$back" ]; then
    part_row=$(printf '%s\x1f' "$prof" "$proj" "$lane" "$task_id" "$back" "$noted")
    echo "item-row: Task: $task_id is the row of $back, returned unfinished, so it is not linked: once #$pr merges it goes back to open with \"$(part_note)\""
    return 0
  fi
  [ -z "$row" ] || return 0
  # link, not set row=: it marks the row taken now, so a landing that stops short (a conflict) leaves no open row
  # for a promote to queue a second item on (ar-6521).
  out=$(aq_retry link "$item" "$proj:$task_id" ${lane:+"owner=$lane"} ${prof:+"profile=$prof"} 2>&1) || fail item "linking row $proj:$task_id: $(lastline "$out")"
  it=$(land_item_json) || exit 1
  set_row
  echo "item-row: linked $proj:$task_id from the body's Task: line"
}

# part_note: the detail a returned row gets when this PR lands part of its goal (reopen_part_row).
part_note() { echo "PR $pr_ref landed part of this; check the goal"; }

# returned_last <board>:<id> -> the slug of the newest done item of the last RETURNED_DAYS naming that row
# when it was returned unfinished (agent-queue return: cancelled, end_reason returned) and is not this item,
# else nothing. A read that fails is nothing: the row is linked as before.
returned_last() {
  aq_retry list --json --keys slug,row,status,end_reason,finished --state done --since "${RETURNED_DAYS}d" 2>/dev/null |
    jq -rs --arg r "${1,,}" --arg s "$item" '[.[] | select((.row // "" | ascii_downcase) == $r)] | sort_by(.finished // "") | last
      | select(. != null and .slug != $s and .status == "cancelled" and .end_reason == "returned") | .slug' 2>/dev/null || true
}

# reopen_part_row: the post-merge half of link_task_row's returned case. The row is un-started ([/] -> [ ];
# notes leaves an open row as it is) unless another open item works it now (row_worker), and gets the
# part_note detail once, so dispatch takes it again for the rest of its goal and keeps its id (ar-10399).
# The PR is merged, so a step that fails is a line with the command, never a failed landing.
reopen_part_row() {
  [ -n "$part_row" ] || return 0
  local prof proj lane id back noted w out other
  IFS=$'\x1f' read -r prof proj lane id back noted <<<"$part_row"
  w=(); [ -z "$prof" ] || w=(--profile "$prof")
  w+=(ptask "$proj"); [ "$lane" != agent ] || w+=(--owner agent)
  if ! other=$(row_worker "$proj:$id"); then
    echo "board: agent-queue owner-check failed, so \"$id\" is not known free of another open item; reopen by hand: notes ${w[*]} unstart $id"
  elif [ -n "$other" ]; then
    echo "board: \"$id\" left as is, $other works it now"
  elif out=$(notes "${w[@]}" unstart "$id" 2>&1); then
    echo "board: \"$id\" back to open, its item $back was returned unfinished"
  else
    echo "board: \"$id\" not un-started ($(lastline "$out")); by hand: notes ${w[*]} unstart $id"
  fi
  if [ -n "$noted" ]; then
    echo "board: \"$id\" already notes #$pr"
  elif out=$(notes "${w[@]}" edit "$id" --detail "$(part_note)" 2>&1); then
    echo "board: \"$id\" noted \"$(part_note)\""
  else
    echo "board: \"$id\" not noted ($(lastline "$out")); by hand: notes ${w[*]} edit $id --detail \"$(part_note)\""
  fi
}

# record_closed_row <id>: link_task_row's closed case, a done or dropped row; a dup-closed one is a row nobody
# worked, so it is left unlinked. The row stays closed: set, not link, which would mark it run; the board
# step then finds it "already closed, left as is".
record_closed_row() {
  local feed hit prof proj lane out
  feed=$(notes board --json --id "$1" 2>&1) || { echo "item-row: notes board --json --id $1 failed ($(lastline "$feed")), so Task: $1 is not linked"; return 0; }
  hit=$(jq -r '[.rows[]? | select(.state != "open" and (.dup // "") == "")] | if length == 1 then .[0] | [.profile // "", .project // "", .owner // ""] | join("\u001f") else empty end' <<<"$feed" 2>/dev/null) || hit=''
  [ -n "$hit" ] || { echo "item-row: Task: $1 is not one open row, nor one done or dropped row, on any board, left unlinked"; return 0; }
  IFS=$'\x1f' read -r prof proj lane <<<"$hit"
  out=$(aq_retry set "$item" "row=$proj:$1" ${lane:+"owner=$lane"} ${prof:+"profile=$prof"} 2>&1) ||
    { echo "item-row: Task: $1 is a closed row, not recorded ($(lastline "$out")): agent-queue set $item row=$proj:$1"; return 0; }
  it=$(land_item_json) || exit 1
  set_row
  echo "item-row: recorded $proj:$1 from the body's Task: line, a row already closed"
}

# landed_row: an item with no row (none recorded, none linked from a Task: line, none taken) gets one for the PR
# it landed, so the version roll and `hub releases check` name the PR: unity-core-playground #3792, #3795 and #3804
# were named by no row (ar-10649). The row is added on its project's agent board from the item's title (else its
# task's first line), typed by `ptask propose`, under the vouched --origin agent-land that admission row
# notes-admit-landed lets past the outbox, evidence gate, pause and cause door; it is recorded as the item's row, and
# the board step closes it with the PR as proof. Left out: an item whose row waits in the outbox (intake:, which
# inbox-triage files and links), and the work with a record of its own that agent-queue's add_story files no row for
# (fleet src/queue/addrun.rs story): a job, a board: or ask: item, a canary or a trainee. A twin (add exits 3) is not
# adopted: it is a word match, and closing it with this PR would close an open row for other work. The PR is merged,
# so a step that fails is a line with the command, never a failed landing.
landed_row() {
  local proj board prof w text tags out rc=0 id
  [ -z "$row" ] || return 0
  [ "$(jq -r '[(.mode // "") == "job", ((.from // "") | test("^(board|ask):") or . == "canary" or . == "trainee"),
    (.takes // "") != "", (.intake // "") != ""] | any' <<<"$it")" = false ] || return 0
  proj=$(jq -r '.project // ""' <<<"$it")
  board=$(project_board "$proj")
  [ -n "$board" ] || return 0 # a project with no board has no row for a release to read
  prof=$(project_field "$board" lab)
  w=(); [ -z "$prof" ] || w=(--profile "$prof")
  w+=(ptask "$board" --owner agent)
  text=$(jq -r 'if (.title // "") != "" then .title else [(.task // "") | splits("\n") | select(test("\\S"))][0] // "" end' <<<"$it")
  [ -n "$text" ] || { echo "item-row: $item has no title or task to name a row by, so #$pr gets no row"; return 0; }
  text=$(notes "${w[@]}" propose -- "$text" 2>&1) || { echo "item-row: no row proposed for $item ($(lastline "$text")), so #$pr gets no row"; return 0; }
  [ -n "$text" ] || { echo "item-row: notes proposed an empty title for $item, so #$pr gets no row"; return 0; }
  tags=$(jq -r '"#" + (.priority // "" | select(test("^(urgent|high|normal|low)$")) // "normal")
    + " " + ([(.tags // "") | scan("#size/[a-z]+")][0] // "#size/s")' <<<"$it")
  out=$(notes "${w[@]}" add --origin agent-land --detail "item: $item" -- "$text $tags" 2>&1) || rc=$?
  # The id token of the row's trailing marker, as credit-backfill reads it; a twin (3) prints the row it matched.
  id=$(sed -nE '/.*<!--(.*[[:space:]])?id:([^[:space:]]+).*/{s//\2/p;q;}' <<<"$out")
  if [ "$rc" = 4 ]; then
    echo "item-row: the row for #$pr went to the outbox (--origin agent-land not vouched), so inbox-triage files it open: close it then with --proof pr:$pr_ref"
    return 0
  fi
  if [ "$rc" = 3 ]; then
    echo "item-row: the row for #$pr twins open row $board:${id:-?}, so nothing was added: if that row is this work, agent-queue set $item row=$board:${id:-<id>}, then re-run agent-land $pr --item $item"
    return 0
  fi
  [ "$rc" = 0 ] && [ -n "$id" ] ||
    { echo "item-row: no row added for #$pr ($(lastline "$out")); by hand: notes ${w[*]} add -- \"$text $tags\", then agent-queue set $item row=$board:<id>"; return 0; }
  out=$(aq_retry set "$item" "row=$board:$id" owner=agent ${prof:+"profile=$prof"} 2>&1) ||
    { echo "item-row: $board:$id added for #$pr, not recorded ($(lastline "$out")): agent-queue set $item row=$board:$id; notes ${w[*]} done $id --proof pr:$pr_ref"; return 0; }
  it=$(land_item_json) || exit 1
  set_row
  echo "item-row: added $board:$id for #$pr, an item with no row"
}

# DEPLOY_SSH_QUOTE: a step `ssh [opts] <host> <cmd> ... '<arg>'`, a quote in its remote command after the first word,
# before any | & ; < or > (from there it is local). ssh joins its args into one string that the remote shell parses
# again, so the quotes are lost and a ? * [ or {} globs: zsh exits 1 "no matches found" on a healthy host
# (home-config#2368, #2514; ar-10258). An option letter of ssh(1) that takes a value takes the next word when
# not attached. The remote command as one quoted word is safe; a heredoc is not, since a step is one line.
DEPLOY_SSH_QUOTE="^([A-Za-z_][A-Za-z0-9_]*=[^[:space:]]*[[:space:]]+)*ssh([[:space:]]+-([BbcDEeFIiJLlmOoPpQRSWw]([[:space:]]+[^[:space:]]+|[^[:space:]]+)|[^BbcDEeFIiJLlmOoPpQRSWw[:space:]][^[:space:]]*))*[[:space:]]+[^-[:space:]][^[:space:]]*[[:space:]]+[^[:space:]'\"|&;<>][^[:space:]|&;<>]*[[:space:]][^|&;<>]*['\"]"

# deploy_steps: each "After deploy: <step>" line of the merged PR's body is a step the PR leaves for
# once its change is live (a migration of the live store, a restart, a re-seed). Each is added as its
# own item on the landed item's project, so the step has an owner: #3249 left `notes projects --migrate
# unity-core-playground` in a sentence, nobody ran it, and from 09:06 to 13:30 on 2026-11-23 no board
# view or dispatch pass read a unity sprint (ar-4887). A line in a code fence or a quote, and a
# placeholder (`<command>`, none, n/a), is no step. The slug names the PR, a hash of the step and the
# repo, so a re-run of this landing adds none twice, even after the body was edited. The add is
# from the landed item, and agent-land is kind land (agent-panel caller), so that item's own after: never
# gates it. It goes into the queue as agent-land's own pull (never held by the cap): a board-only add from a dispatched session goes to the outbox, where triage kept it in
# improvements.md and no step ran (ar-5865). High, since main's change is only half applied until it runs. Never fails the landing:
# the merge stands, and a step not added is said with the add to run by hand.
# A step that leads with an at: tag (`After deploy: at:2026-12-10T09:00 <step>`) is held until then: the
# tag goes on the item, not in its step. Why: #4923's `agent-usage burn --since 2026-12-09` step was
# added ungated on 12-07, so a session started at once and found no data to read (ar-8144).
# A step that is a command (deploy_step_is_cmd) goes in as a job item, `--run "deploy-step <slug>"`: the
# deploy-step runner runs it on the tools host with no Claude session, and reap_jobs files one session with
# its output only when it fails (QUEUE.md "Job items"). A step in prose stays one session: run as shell it
# would do something nobody wrote. Any repo's: the runner waits for the repo's checkout to hold the merge, and a
# step that also needs a service's rollout waits on it in its own command (kubectl rollout status, helm --wait),
# or it fails and opens the session it would have been anyway.
# Why: each step was a full session, about half of them one command (ar-10195); home-config's and platform's
# command steps stayed sessions after that, 4 of 11 cluster checks holding a slot at once (ar-10657).
deploy_steps() {
  local text step slug project tags at run warn steps=() repo=${pr_ref%#*}
  text=$(pr_view body .body 2>&1) || { echo "deploy: no After deploy: step read ($api pr view: $(lastline "$text")); re-run agent-land $pr to add them" >&2; return 0; }
  mapfile -t steps < <(tr -d '\r' <<<"$text" | awk '
    /^[[:space:]]*(```|~~~)/ { fence = !fence; next }
    fence || !sub(/^After deploy:[[:space:]]*/, "") { next }
    { sub(/[[:space:]]+$/, "") }
    $0 != "" && $0 !~ /^</ && tolower($0) !~ /^(none|n\/a|nothing|-)\.?$/')
  project=$(jq -r '.project // empty' <<<"$it")
  for step in "${steps[@]}"; do
    # needs:cluster, as after_merge_add: a live step reaches this machine's services or applies with rbw, SOPS
    # and the fleet ssh, which no worker has; hc-1300 ran an ansible apply on razer-laptop and failed (ar-7354).
    tags=needs:cluster run='' warn=''
    # the at: shape agent-queue's check_tags takes (src/queue/gate.rs check_tags): one it would refuse stays in the step, ungated, so the step is never lost
    if [[ "$step" =~ ^(at:([0-9]{4}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])T)?([01][0-9]|2[0-3]):[0-5][0-9])[[:space:]]+(.+)$ ]]; then
      at=${BASH_REMATCH[1]} step=${BASH_REMATCH[6]} tags+=" $at"
    fi
    slug=$(deploy_item_slug "$pr" "$step" "$repo")
    ! deploy_step_is_cmd "$step" || run="deploy-step $slug"
    [[ ! "$step" =~ $DEPLOY_SSH_QUOTE ]] || { warn="It passes a quoted arg after ssh <host>: ssh joins its args into one string the remote shell parses again, so the quotes are lost and a ? * [ or {} in it globs (no matches found on a healthy host, home-config#2514). Safe form: the whole remote command as one quoted word, ssh <host> \"<cmd with inner 'quotes'>\"."; echo "deploy: warning: $step: $warn" >&2; }
    merge_step_add deploy "$slug" "$tags" "$step" '' \
      "$pr_ref (merge ${merged:0:12}) left this step for once its change is live: $step"$'\n'"${run:+"deploy-step runs it as soon as the checkout of the repo on the tools host holds the merge, before any rollout: a step that needs one waits on it in its own command. "}Check the change is live first (a dotfiles merge: the main checkout is at or past the merge; a service: its rollout finished), then run it and prove what it changed.${warn:+$'\n'$warn}" "$run"
  done
}

# deploy_step_is_cmd <step> -- the step is one shell command line, not prose: it parses as bash, its first word
# after any NAME=VALUE is a builtin or a program on PATH, and no bare word outside quotes and comments is an
# English one or ends a clause (a trailing , : or . on a word with no /). A miss stays a session, which runs
# anything; a false hit would run a sentence as shell. Of 398 past steps 211 read as commands, every one a command.
deploy_step_is_cmd() {
  local s=$1 bare w i=0
  local -a words
  case "$s" in *'`'* | *$'\n'*) return 1 ;; esac
  bash -n <<<"$s" 2>/dev/null || return 1
  bare=$(sed -E "s/'[^']*'//g; s/\"([^\"\\\\]|\\\\.)*\"//g; s/(^|[[:space:]])#.*$//" <<<"$s")
  read -ra words <<<"$bare"
  while [[ "${words[i]:-}" =~ ^[A-Za-z_][A-Za-z0-9_]*= ]]; do i=$((i + 1)); done
  case "$(type -t "${words[i]:-}")" in file | builtin) ;; *) return 1 ;; esac
  for w in "${words[@]}"; do
    case "$w" in
      the | a | an | and | then | shows | show | confirm | confirms | lists | returns | during | against | once | should | is | are | its | every | when | after | before | until | reads | prints | check | verify | it | no) return 1 ;;
      *, | *: | *.) case "$w" in */* | .. | .) ;; *) return 1 ;; esac ;;
    esac
  done
}

# after_merge_steps: the steps a repo leaves for every merge that changes some of its paths, read from
# AFTER_MERGE_FILE on the base: one "<path>[,<path>...] <step>" a line, a path ending in / a directory,
# a # line a comment. Each step whose paths the merged PR changed is added as an item on the repo's
# project, one item each merge (its slug carries the PR), even with one from an earlier merge still queued:
# the <project>/after-merge lock (fleet-dispatch merge_keys) runs them one at a time, so a later one that
# finds its merge already live reads no change. Why: home-config#2535's helm upgrade was skipped because
# #2527's was queued and never started; that session upgraded to #2527's merge alone, the tip being held on
# an ask, closed ok, and #2535's values never went live until a hand upgrade (ar-10388).
# Why: home-config merged 23 ansible role changes on 2026-11-25 and 11-26 that reached no
# host until ConvergenceDrift fired on five, after #1447's README rule that the merging session applies
# them was never followed (ar-5861, ask GxMF2a). Added as agent-land's pull (kind land), as
# deploy_steps is: 17 adds without it went board-only to the outbox from 2026-11-26, no apply ran, and
# ConvergenceDrift fired on 8 hosts (ar-5865). Never fails the landing.
# A step with {role} names what to apply (after_merge_roles): the item's task carries a "Roles:" line,
# and a queued item that never started carries this merge only when its Roles cover every role it changed
# (one queued again after a start may have read an older base, hc-1875); otherwise a
# new item names the roles not yet covered. Why: an item naming no role left its session to work out
# which hosts a merge reaches, and a queued one for role A swallowed a later merge of role B (ar-5918).
# Each role not covered gets its own item, carrying the command role_targets gives it, so each apply
# names its hosts and tags and closes on its own (hc-1185); "all" stays one item.
after_merge_steps() {
  local text files line paths step p f hit project queued repo=${pr_ref%#*} sha ps=() roles left q have r task by words=() ph='{role}' targets='' kind cmd
  text=$(git show "$remote/$base:$AFTER_MERGE_FILE" 2>/dev/null) || return 0
  [ -n "$text" ] || return 0
  files=${PR_FILES-$(pr_files 2>&1)} || { echo "after-merge: no step added, $api could not list #$pr's files ($(lastline "$files")); re-run agent-land $pr" >&2; return 0; }
  project=$(project_canonical "${repo##*/}")
  # a {role} step's cover: this project's never-started queued items only (another repo's, or a requeued one, carries no merge).
  # One "<slug><TAB><its Roles: line>" a line; an item with no Roles line covers no role: it was filed by hand.
  queued=$(aq_retry list --json --state queued 2>/dev/null | jq -r --arg p "$project" \
    'select(.project == $p and (.slug // "") != "" and (.requeued // .first_started // "") == "") | "\(.slug)\t\((.task // "") | [splits("\n") | select(startswith("Roles: "))][0] // "" | ltrimstr("Roles: "))"' 2>/dev/null) \
    || echo "after-merge: could not read the queue, so a {role} step still queued may be added again" >&2
  while IFS= read -r line; do
    line=${line%$'\r'}
    [[ "$line" =~ ^[[:space:]]*(#|$) ]] && continue
    read -r paths step <<<"$line"
    [ -n "$step" ] || { echo "after-merge: $AFTER_MERGE_FILE line '$line' names no step, skipped" >&2; continue; }
    hit=''
    IFS=, read -ra ps <<<"$paths"
    for p in "${ps[@]}"; do
      while IFS= read -r f; do
        ! role_doc "$p" "$f" && { [[ "$p" == */ && "$f" == "$p"* ]] || [ "$f" = "$p" ]; } && { hit=$f; break 2; }
      done <<<"$files"
    done
    [ -n "$hit" ] || continue
    sha=$(printf '%s' "$step" | sha1sum | cut -c1-7)
    roles=''; left=''
    if [[ "$step" == *"$ph"* ]]; then
      roles=$(after_merge_roles "$files" "${ps[@]}" || true); [ -n "$roles" ] || roles=all
      # the roles no queued item of this step covers; an item covering "all" covers every one
      left=" $roles " by=''
      while IFS=$'\t' read -r q have; do
        [[ "$q" =~ ^after-merge-$sha-[0-9]+- ]] || continue
        [ "$have" = all ] && { left=' ' by=$q; break; }
        [ "$roles" = all ] && continue
        for r in $have; do [[ "$left" == *" $r "* ]] && { left=${left/" $r "/ }; [[ " $by " == *" $q "* ]] || by+=" $q"; }; done
      done <<<"$queued"
      read -ra words <<<"$left"; left=${words[*]}
      [ -n "$left" ] || { echo "after-merge: ${by# } still queued, applying $roles, so it carries #$pr too: ${step//"$ph"/"$roles"}"; continue; }
      roles=$left
    fi
    task="$pr_ref (merge ${merged:0:12}) changed $hit, and ${repo##*/}'s $AFTER_MERGE_FILE leaves this step for every merge that changes $paths:"
    if [ -z "$roles" ] || [ "$roles" = all ]; then
      # the repo last: agent-queue cuts a slug at 40 characters
      after_merge_add "after-merge-$sha-$pr-${repo##*/}" "${step//"$ph"/"$roles"}" "$task" "$roles" ''
      continue
    fi
    [ -n "$targets" ] || targets=$(role_targets "$files")$'\n'
    read -ra words <<<"$roles"
    for r in "${words[@]}"; do
      kind='' cmd=''
      IFS=$'\t' read -r kind cmd < <(awk -F'\t' -v r="$r" '$1 == r { print $2 "\t" $3; exit }' <<<"$targets") || true
      [ "$kind" != none ] || { echo "after-merge: $r reaches no host ($cmd), so #$pr adds no item for it"; continue; }
      # one item a role, its name hashed: the slug is cut at 40 characters, which a role name and the repo pass
      after_merge_add "after-merge-$sha-$pr-$(printf '%s' "$r" | sha1sum | cut -c1-5)-${repo##*/}" "${step//"$ph"/"$r"}" "$task" "$r" "$cmd"
    done
  done <<<"$text"
}

# after_merge_add <slug> <step> <task> <roles> <command>: adds one after-merge item, its task the step,
# a "Roles:" line when it names roles, and a "Command:" line when role_targets gave the role one.
# An item with a command is a deploy-step job item, as a command After deploy: step is (deploy_steps): the runner
# fast-forwards the checkout on the tools host to the base's tip, runs the command with --check --diff and, only
# when that exits 0, without, and a failed run files one session with its output. With no command and no roles, a step
# that is itself one command line (deploy_step_is_cmd) is a job too, which runs the step once as written, so it carries
# its own check (home-config's mon-hel1 apply: its --check --diff run && the apply). Any other (a role
# role-targets gave none, roles "all", a step in prose) stays a session, which works out what to apply. Why: the
# check-first judgment ar-10195 left to a session is the check run's exit code (ar-10524); home-config's helm and
# mon-hel1 steps had no Command: and each merge to apps/monitoring/ held a session slot (ar-10657).
after_merge_add() {
  local slug=$1 step=$2 task="$3 $2" run=''
  [ -z "$4" ] || task+=$'\n'"Roles: $4"
  [ -z "$5" ] || task+=$'\n'"Command: $5"$'\n'"($ROLE_TARGETS_FILE at ${merged:0:12} printed it; run it with --check --diff first, and again at the base's tip if site.yml or the inventory moved since)"
  # the job evals it on the tools host, so only one command line for one role word runs unread, as for After deploy:
  # a step with roles is the repo's {role} template, which role-targets scopes: with no command it stays a session
  if [ -n "$5" ]; then [[ "$4" =~ ^[A-Za-z0-9_.-]+$ ]] && deploy_step_is_cmd "$5"; else [ -z "$4" ] && deploy_step_is_cmd "$step"; fi && run="deploy-step $slug"
  merge_step_add after-merge "$slug" needs:cluster "$step" '' \
    "$task"$'\n'"Run it at the base's tip when you start, so it carries every merge since, and prove what it changed."$'\n'"If it carries a cause: tag (a red handed to it), close it ok only after \`agent-queue set $1 proves_at=<UTC the red's probe next reads the hosts>\`, or triage queues a retry first (ar-8336)." "$run"
}

# merge_step_add <label> <slug> <tags> <step> <title> <body> [<run>]: one item a merge leaves behind (an After deploy:
# step, an after-merge step, --outage's tests.yml run), added at high priority from the landed item to its
# project ($project), and one "<label>:" line saying what became of it; one that is not added names the add to run.
# An empty <title> is a deploy step's: `check(deploy): <step> (left by <pr>)`. Its kind is check, whose kinds.json
# exit is report, so a clean run reads unrated, not no-pr (fleet src/queue/outcome.rs; a chore title counted 159 clean runs as
# misses in a week, ar-8836). Its area is deploy, not after-merge: `notes ptask` links a row to its area system's
# standing epic, and after-merge is no system (hc-1842). A <run> makes it a job item (`--mode job --run <run>`) that
# dispatch runs with no Claude session, as a command After deploy: step or after-merge step, or an after-merge step
# with a Command:, is (ar-10195, ar-10524, ar-10657). A job add the queue refuses for its runner (`--run names no agentctl runner`: this host's
# stowed confs lag a runner conf that just merged) goes in again as a session, which runs any step, and says why:
# #6480 landed on hp-victus 13 minutes after deploy-step.conf merged, before its stow link, and its step was lost (ar-10744).
merge_step_add() {
  local out rc title=${5:-"check(deploy): $4 (left by $pr_ref)"} run=${7:-} why=''
  while rc=0; out=$(aq_retry add --project "$project" --priority high --from "item:$item" --slug "$2" --tags "$3" ${run:+--mode job --run "$run"} "$title"$'\n\n'"$6" 2>&1) || rc=$?; [ -n "$run" ] && [[ "$(lastline "$out")" == "agent-queue: --run "* ]]; do
    why=$(lastline "$out") run=''; echo "$1: warning: $2 goes in as a session, not a job: $why" >&2; done
  case "$rc" in
    0) echo "$1: added $2${run:+ as a job ($run)}${why:+ as a session}: $4" ;;
    5) echo "$1: $2 filed on the $project board, the queue takes it from there: $4" ;;
    4) echo "$1: $2 already ran: $4" ;;
    *) if [[ "$out" == *"already in the queue"* ]]; then echo "$1: $2 already queued: $4"
       else echo "$1: not added ($(lastline "$out")): agent-queue add --project $project --priority high --from item:$item --slug $2 --tags '$3'${run:+ --mode job --run '$run'} '$title'" >&2; fi ;;
  esac
}

# role_targets <files> -> "<role><TAB>cmd<TAB><command>" or "<role><TAB>none<TAB><why>" a line, from the
# repo's ROLE_TARGETS_FILE at the merged commit: one command line, run in an archive of that commit with
# the merge's files on stdin, printing "<command>  # <role>" for each role it can apply, or
# "# <role>: <why>" for one no host runs. home-config names scripts/hosts/role-apply-targets.py, so
# its items say the hosts and tags, read from that merge's site.yml (hc-1185). Nothing when the repo
# has no such file; a failed run, or one past ROLE_TARGETS_TIMEOUT, is said, and its roles' items go out with no command.
role_targets() {
  local cmd dir out rc=0
  cmd=$(git show "$merged:$ROLE_TARGETS_FILE" 2>/dev/null | grep -v -m1 -E '^[[:space:]]*(#|$)') || return 0
  dir=$(scratch_mktemp -d) || return 0
  if git archive "$merged" | tar -x -C "$dir" 2>/dev/null; then
    out=$(cd "$dir" && printf '%s\n' "$1" | timeout "$ROLE_TARGETS_TIMEOUT" bash -c "$cmd" 2>"$dir/.role-targets.err") || rc=$?
    [ "$rc" -eq 0 ] || echo "after-merge: $ROLE_TARGETS_FILE exited $rc ($(lastline "$(cat "$dir/.role-targets.err")")), so its roles' items carry no command" >&2
  else
    rc=1; echo "after-merge: could not unpack ${merged:0:12} for $ROLE_TARGETS_FILE, so its roles' items carry no command" >&2
  fi
  rm -rf "$dir"
  [ "$rc" -eq 0 ] || return 0
  awk '/^# [^:]+: / { r = substr($0, 3); sub(/: .*/, "", r); w = $0; sub(/^# [^:]+: /, "", w); print r "\tnone\t" w; next }
       match($0, /  # [^ ]+$/) { print substr($0, RSTART + 4) "\tcmd\t" substr($0, 1, RSTART - 1) }' <<<"$out"
}

# role_doc <path> <file>: a directory line's file is a role's own markdown (roles/<role>/README.md, or
# one directly under roles/), which no play reads; files/ and templates/ markdown a task may copy still
# counts. A merge changing only those adds no step and names no role. Why: a README-only role change
# queued a no-op apply of every role (ar-6414, hc-1948).
role_doc() { local f=${2,,}; [[ "$1" == */ && "$f" =~ (^|/)roles/([^/]+/)?[^/]+\.md$ ]]; }

# after_merge_roles <files> <path>... -> the {role} of an after-merge step: the sorted role directories
# (the name after a path that ends in roles/) the merge changed, or "all" when it changed a file of
# the line's other paths (an inventory, group_vars: they can reach any role's hosts) or one directly
# under roles/. A path naming one role's directory (roles/<role>/) gives that role.
after_merge_roles() {
  local files=$1 p f rest out=''; shift
  while IFS= read -r f; do
    [ -n "$f" ] || continue
    for p in "$@"; do
      [[ "$f" == "$p"* ]] || [ "$f" = "$p" ] || continue
      role_doc "$p" "$f" && continue 2
      if [[ "$p" == roles/ || "$p" == */roles/ ]]; then
        rest=${f#"$p"}
        [[ "$rest" == */* ]] || { echo all; return; }
        out+="${rest%%/*}"$'\n'
        continue 2
      fi
      # a line naming one role's directory: that role
      [[ "$p" =~ (^|/)roles/([^/]+)/$ ]] && { out+="${BASH_REMATCH[2]}"$'\n'; continue 2; }
      { [[ "$p" == */ && "$f" == "$p"* ]] || [ "$f" = "$p" ]; } && { echo all; return; }
    done
  done <<<"$files"
  sort -u <<<"$out" | grep . | paste -sd' ' -
}

# credit -> ", <what agent-queue attribute recorded>" for the item line: the PR's changed files
# credit the item to the registry project whose `path` owns most of them (a game inside the
# playground). It never fails the landing: the PR is merged, and the item keeps the project it
# was added under, so the line says why it was not credited.
credit() {
  local files out
  [[ "$pr_ref" == */*#* ]] || { echo ", not credited (no repo on #$pr)"; return 0; }
  # validate_gate read them already on a merge this run made (PR_FILES), the same files squashed.
  files=${PR_FILES-$(pr_files 2>&1)} || { echo ", not credited ($api api: $(lastline "$files"))"; return 0; }
  out=$(agent-queue attribute "$item" <<<"$files" 2>&1) || { echo ", not credited ($(lastline "$out"))"; return 0; }
  [ -z "$out" ] || echo ", $out"
}

# board_cmd -> the notes argv that closes the item's row, one word a line; none for an item with no row.
# Its proof is the PR, by repo when the URL names one (pr:<owner>/<repo>#N, so the graph joins it
# with no project lookup), and, once proven, the merge commit: something checkable, not a claim.
board_cmd() { [ -z "$row" ] || printf '%s\n' "$row" "pr:${pr_ref:-$pr}${merged:+ commit:${merged:0:12}}"; }

# row_at <id> <feed> -> "<profile>US<project>US<lane>" (US the \x1f unit separator, so an empty field keeps
# its place) of the one open or started row with this id on any board of a `notes board --json` feed;
# nothing when no row or two carry it, or the feed is not JSON.
row_at() {
  jq -r --arg id "$1" '[.rows[]? | select(.id == $id and (.state == "open" or .state == "doing"))]
    | if length == 1 then .[0] | [.profile // "", .project // "", .owner // ""] | join("\u001f") else empty end' <<<"$2" 2>/dev/null
}

locate_row() {
  local rec hit p b l w
  rec=$(jq -r '[.row // "", .profile // "", .owner // "agent"] | join("\u001f")' <<<"$it")
  IFS=$'\x1f' read -r row_key row_prof row_lane <<<"$rec"
  [ -n "$row_key" ] || return 0
  row_board=${row_key%%:*} row_key=${row_key#*:}
  [[ "$row_key" =~ ^[A-Za-z][A-Za-z0-9_-]*-[0-9]+$ ]] || return 0
  hit=$(row_at "$row_key" "$(notes board --json 2>/dev/null)") && [ -n "$hit" ] || return 0
  IFS=$'\x1f' read -r p b l <<<"$hit"
  [ -n "$b" ] && { [ "$l" = agent ] || [ "$l" = human ]; } || return 0
  [ "$b" = "$row_board" ] && [ "$l" = "$row_lane" ] && { [ -z "$row_prof" ] || [ "$p" = "$row_prof" ]; } && return 0
  row_moved="$row_board, $row_lane lane${row_prof:+, profile $row_prof}"
  row_prof=$p row_board=$b row_lane=$l
  w=(); [ -z "$p" ] || w=(--profile "$p")
  w+=(ptask "$b"); [ "$l" != agent ] || w+=(--owner agent)
  row=$(printf '%s\n' "${w[@]}" done "$row_key" --proof)
}

# row_worker <board>:<id> -> the slug of another open item that works or takes that row, else nothing; rc 1
# when the queue cannot be read. A row two items name closes with the last of them to land, never under the
# other. The rule is agent-queue's one owner rule (owner-check, fleet src/queue/owners.rs `works_row`) (ar-1793).
row_worker() {
  local out rc=0
  out=$(aq_retry owner-check ${item:+--self "$item"} --row "$1" 2>/dev/null) || rc=$?
  case $rc in 0) ;; 3) cut -f2 <<<"$out" ;; *) return 1 ;; esac
}

# item_taken_rows -> the id of each row the item takes (its `takes:`, one `<board>:<id>` each), one a line, its
# own row left out: the rows its landing closes beside it (close_rows). The one source of them for a oneshot's
# --takes and a plan phase's `takes <row-id>`, which add --plan copies there.
item_taken_rows() {
  jq -r '(.row // "" | sub("^[^:]*:"; "")) as $own | (.takes // "") | split(" ")[] | select(. != "") | sub("^[^:]*:"; "") | select(. != $own)' <<<"$it"
}

# row_closed <project> <id>: rc 0 when the boards' done feed lists that row on that project as done,
# not dropped, so a done that matched no open row met one already ticked (by hand, or by another
# landing), not a missing or dropped row (ar-4189). notes-cli's ptask done prints the "no open task
# matches" line both read. 3650 days reaches every close the feed keeps, the version notes included.
row_closed() {
  notes board --json --done-days 3650 2>/dev/null | jq -e --arg p "$1" --arg id "$2" \
    'any(.done[]?; .project == $p and .id == $id and ((.marker // "") | test("(^| )(dropped|dup):") | not))' >/dev/null 2>&1
}

# close_rows <id>...: each row still open on a board closes with this PR as proof, as the item's own row
# does, unless another open item works it. A row notes refuses for open children is un-started, as the
# item's own row is (`agent-queue store row-parent-unstart`). The PR is merged by now, so a row it cannot close is a line
# with the command, never a failed landing.
close_rows() {
  local ids feed id hit prof proj lane out flag other
  ids=$(printf '%s\n' "$@")
  feed=$(notes board --json 2>/dev/null) || { echo "rows: notes board --json failed; close by hand: $(paste -sd' ' <<<"$ids")"; return 0; }
  while IFS= read -r id; do
    hit=$(jq -r --arg id "$id" '[.rows[]? | select(.id == $id)] | if length == 1 then .[0] | [.profile // "", .project // "", .owner // ""] | join("\u001f") else empty end' <<<"$feed" 2>/dev/null) ||
      { echo "rows: notes board --json was not JSON; close by hand: $(paste -sd' ' <<<"$ids")"; return 0; }
    if [ -z "$hit" ]; then echo "rows: $id is not one open row on any board, left as is"; continue; fi
    IFS=$'\x1f' read -r prof proj lane <<<"$hit"
    flag=(); [ "$lane" = agent ] && flag=(--owner agent)
    other=$(row_worker "$proj:$id") || { echo "rows: agent-queue owner-check failed, so $id is not known free of another open item; close by hand: notes --profile $prof ptask $proj ${flag[*]:+${flag[*]} }done $id --proof pr:${pr_ref:-$pr}"; continue; }
    if [ -n "$other" ]; then
      echo "rows: $id left open, $other still works it (if it is dropped: notes --profile $prof ptask $proj ${flag[*]:+${flag[*]} }done $id --proof pr:${pr_ref:-$pr})"
      continue
    fi
    if out=$(notes --profile "$prof" ptask "$proj" "${flag[@]}" done "$id" --proof "pr:${pr_ref:-$pr}${merged:+ commit:${merged:0:12}}" 2>&1); then
      echo "rows: closed $id on $proj"
    elif agent-queue store row-parent-unstart --slug "${item:-rows}" --key "$id" --error "$out" -- --profile "$prof" ptask "$proj" "${flag[@]}"; then
      :   # refused for open children: un-started, it closes with the last of them (ar-8343, as the board step since ar-7955)
    else
      echo "rows: $id not closed ($(lastline "$out")): notes --profile $prof ptask $proj ${flag[*]:+${flag[*]} }done $id --proof pr:${pr_ref:-$pr}"
    fi
  done <<<"$ids"
}

# close_plan_rows: once --plan has no open phase left, each row on its `rows:` line closes (plan_rows_due).
close_plan_rows() {
  local ids rc=0
  [ "$partial" -eq 0 ] || return 0
  ids=$(plan_rows_due "$plan") || rc=$?
  # shellcheck disable=SC2086  # one id a word
  case $rc in
    0) close_rows $ids ;;
    2) echo "rows: left open, the plan is superseded: $(plan_rows "$plan" | paste -sd' ')" ;;
    3) echo "rows: left open, the plan deferred a phase: $(plan_rows "$plan" | paste -sd' ')" ;;
  esac
}

# hand_plan: an item that names no plan, landed with no --plan, ticks the one approved plan its board row has (plan_for_row)
# when that plan has exactly one open phase: a hand session's plan, whose item no chain carries, read overdue and then
# orphaned (ar-7074, plans_unqueued). Sets plan and phase for the one tick below; files no row.
hand_plan() {
  local key f open
  [ -z "$plan$phase" ] && [ "$partial" -eq 0 ] && [ "$failing" -eq 0 ] || return 0
  [ -z "$(jq -r '.plan // ""' <<<"$it")" ] || return 0
  key=$(jq -r '(.row // "") | split(":")[1:] | join(":")' <<<"$it")
  f=$(plan_for_row "$key" "$item") && [ -n "$f" ] || return 0
  open=$(awk -v mode=list -v sup=0 "$_PLAN_PHASES_AWK" "$f" | awk -F'\t' '$1 == "open" { print $2 }')
  [ -n "$open" ] && [ "$(grep -c . <<<"$open")" = 1 ] || return 0
  plan=$f phase=$open
  echo "plan: no plan named, $f is the approved plan for ${key:-$item}; its one open phase is ticked"
}

# landed_phases: land_phases <- "<plan> TAB <N>" for each plan phase this landing finishes, one a line, whether or not the
# call names it: the item's plan: and phases:, else the phases its task names (task_plan_phases), and each phase its row
# or a row it takes names in that row's brief (a "close out ar-N" item of one plan runs another plan's phase through
# the row). Read before the merge, while the rows are open. Why: a phase item filed with no plan: (48 of the Rust port's,
# refiled 2026-12-08) or run from its row merged with its box open, as the tick waited on a --plan the session had
# to pass by hand, while plan_landed read it landed (2026-12-17, ar-10389).
land_phases=''
landed_phases() {
  local p ph ids feed d n canon_p stub_n
  [ -n "$it" ] && [ "$partial" -eq 0 ] && [ "$failing" -eq 0 ] || return 0
  p=$(jq -r '.plan // ""' <<<"$it") ph=$(jq -r '.phases // ""' <<<"$it")
  ids=$( { jq -r '.row // "" | split(":")[1:] | join(":")' <<<"$it"; jq -r '(.takes // "") | split(" ")[] | sub("^[^:]*:"; "")' <<<"$it"; } |
    { grep -xE '[A-Za-z][A-Za-z0-9_-]*-[0-9]+' || true; } | sort -u)
  feed=''
  # shellcheck disable=SC2046,SC2086  # one --id per row id
  [ -z "$ids" ] || feed=$(notes board --json $(printf -- '--id %s ' $ids) 2>/dev/null) || feed=''
  land_phases=$(
    { if [ -n "$p" ] && [ -n "$ph" ]; then printf '%s\t%s\n' "$p" "$ph"
      else task_plan_phases "$(jq -r '.task // ""' <<<"$it")"; fi
      [ -z "$feed" ] || while IFS= read -r -d '' d; do task_plan_phases "$d"; done < <(jq -j '.rows[]?
        | ((.details // []) | if type == "array" then join("\n") else tostring end) + "\u0000"' <<<"$feed" 2>/dev/null)
    } | while IFS=$'\t' read -r p ph; do
      # A pointer stub is one phase of its canonical plan: that plan and the stub's N, whatever number named the stub.
      p=$(realpath -m -- "${p/#\~/$HOME}") stub_n=''
      IFS=$'\t' read -r canon_p stub_n < <(plan_pointer "$p") && p=$canon_p ph=$stub_n
      for n in ${ph//,/ }; do printf '%s\t%s\n' "$p" "$n"; done
    done | awk '!seen[$0]++') || land_phases=''
}

# plan_tick <plan> <phase text>: "- [ ] <phase>..." becomes "- [x] <phase>... (#<pr>)", under a lock on the plan
# file, the one plan_phase_append takes: a phase fleet-dispatch appends between the read and the write would be lost (ar-9122).
# A phase that opens with a `P<N>` label matches the open line with that label, whatever its words now say; any other
# matches by prefix. rc 2 when no open line matches, nothing changed: a tick that matched nothing answered 0, so the
# landing said "ticked" over an open box (plesa P99 #6269, ar-10608).
plan_tick() {
  local t rc
  t=$(scratch_mktemp) || return 1
  ( flock -w 10 9 || exit 1
    P="- [ ] $2" PR="$pr" awk '
      function lab(s) { if (s !~ /^- \[ \] [Pp][0-9]+([^0-9A-Za-z]|$)/) return ""; s = substr(s, 7); sub(/[^0-9A-Za-z].*$/, "", s); return tolower(s) }
      (lab(ENVIRON["P"]) == "" ? index($0, ENVIRON["P"]) == 1 : lab($0) == lab(ENVIRON["P"])) { sub(/^- \[ \]/, "- [x]"); $0 = $0 " (#" ENVIRON["PR"] ")"; n++ }
      { print }
      END { exit n ? 0 : 2 }' "$1" >"$t" && cat "$t" >"$1" ) 9<"$1"
  rc=$?; rm -f "$t"; return "$rc"
}

# tick_landed_phases: each phase landed_phases found still open is ticked with this PR, and its plan's rows close when
# that was its last phase (close_plan_rows). The PR is merged by now, so a phase it cannot find or tick is a line,
# never a failed landing; one ticked already (by --plan, or by hand) is left.
tick_landed_phases() {
  local plan f n hit st name
  [ -n "$land_phases" ] || return 0
  while IFS=$'\t' read -r f n; do
    [ -f "$f" ] || { echo "plan: $f, which the item names for phase $n, is gone"; continue; }
    hit=$(plan_phase_list "$f" | jq -r --arg n "$n" '[.[] | select((.n | tostring) == $n)] | if length == 1 then .[0] | .state + "\t" + .name else "?" end' 2>/dev/null) || hit='?'
    if [ "$hit" = '?' ]; then echo "plan: phase $n of $f is not one line there, left as is"; continue; fi
    IFS=$'\t' read -r st name <<<"$hit"
    [ "$st" = open ] || continue
    if plan_tick "$f" "$name"; then
      echo "plan: ticked phase $n of $f"
      plan=$f close_plan_rows
    else
      echo "plan: could not tick phase $n of $f: agent-land $pr --plan $f --phase \"${name%% *}\""
    fi
  done <<<"$land_phases"
}

# phase_line <plan> <phase>: the whole unchecked line a --phase names (the tick matches it by prefix).
phase_line() { P="- [ ] $2" awk 'index($0, ENVIRON["P"]) == 1 { print; exit }' "$1"; }

# canon_item_refs: the item's pr:, open_pr: and closing_pr: name a repo by the name it had when they were recorded, and a
# moved repo (old-owner/repo -> new-owner/repo) answers to both, so every comparison below (once_done, own_item,
# settle_prior) read the item's own PR as another one. A repo other than this PR's is asked once per run (gh repo view
# follows the redirect; canon_seen keeps the answer, so the record step's re-read of the item is rewritten the same way
# even if gh then fails); one that resolves to this PR's repo, or differs from it only by case, is rewritten in $it to the
# forge's name. GitHub only: a Forgejo landing, or a ref the forge cannot resolve, keeps its ref.
declare -A canon_seen=()
canon_item_refs() {
  local want=${pr_ref%#*} r c
  [ -z "$fj" ] && [[ "$pr_ref" == */*#* ]] || return 0
  while IFS= read -r r; do
    [ -n "$r" ] && [ "$r" != "$want" ] || continue
    if [ -z "${canon_seen[$r]+x}" ]; then
      if [ "${r,,}" = "${want,,}" ]; then c=$want
      else c=$(timeout 30 gh repo view "$r" --json nameWithOwner -q .nameWithOwner 2>/dev/null) || c=''
      fi
      canon_seen[$r]=$c
      [ "${c,,}" != "${want,,}" ] || echo "item: $r in the item's refs is $want, which the forge now names it"
    fi
    [ "${canon_seen[$r],,}" = "${want,,}" ] || continue
    it=$(jq -c --arg f "$r" --arg t "$want" '
      def fix: (. // "") | split(" ") | map(if (split("#")[0]) == $f then $t + "#" + split("#")[1] else . end) | join(" ");
      reduce ("pr", "open_pr", "closing_pr") as $k (.; if has($k) then .[$k] |= fix else . end)' <<<"$it")
  done < <(jq -r '[.pr, .open_pr, .closing_pr] | map(. // "" | split(" ")[] | select(test("^[^/]+/[^/#]+#[0-9]+$")) | sub("#[0-9]+$"; "")) | unique[]' <<<"$it")
}

settle_prior() {
  local refs oids i out rc
  read -ra refs <<<"$it_pr"
  read -ra oids <<<"$(jq -r '.merged // ""' <<<"$it")"
  # Space-split lists lose an empty slot, so a shorter merged: cannot say which PR lacks its merge.
  [ "${#oids[@]}" -eq 0 ] || [ "${#oids[@]}" -ge "${#refs[@]}" ] ||
    die "queue item $item records pr:${refs[*]} with merged:${oids[*]}, out of step: set both lists (agent-queue set $item pr=... merged=...), then re-run"
  for i in "${!refs[@]}"; do
    [ "${refs[i]}" != "$pr_ref" ] && [ "${refs[i]}" != "$pr" ] || continue
    # A merge recorded now is kept too: a writer that sets a new pr: during the checks drops merged: (agent-queue
    # set), and the record step's re-read would find none (ar-9003: private #418's first landing failed on #5558).
    if [ -n "${oids[i]:-}" ]; then prior_oid[${refs[i]}]=${oids[i]}; continue; fi
    [[ "${refs[i]}" == */*#* ]] || die "queue item $item records pr:${refs[i]} with no merge, and a bare number names no repo to look it up in"
    out=$(so_pr_view "${refs[i]}" "$(so_pr_dir "${refs[i]}")" state,mergeCommit '.mergeCommit.oid // .state') ||
      { rc=$?; [ "$rc" -eq 3 ] && out=CLOSED || die "reading ${refs[i]} from its forge failed (so_pr_view rc $rc): re-run"; }
    case "$out" in
    MERGED) die "queue item $item records ${refs[i]}, which its forge reads MERGED with no merge commit: record it (agent-queue set $item merged=<sha>), then re-run" ;;
    CLOSED) die "queue item $item records ${refs[i]}, closed unmerged or not found: drop it from the item's pr: (agent-queue set $item pr=...), then re-run" ;;
    esac
    [ "$partial" -eq 0 ] || [ "$out" != OPEN ] || continue
    [[ "$out" =~ ^[0-9a-f]{40}$ ]] ||
      die "queue item $item records ${refs[i]}, which is $out: land it first (agent-land ${refs[i]##*#} --repo ${refs[i]%#*} --item $item --partial), then #$pr"
    prior_oid[${refs[i]}]=$out
  done
}

# mark_partial: the --partial marker follows the merge, never the attempt. Set before it, a merge that
# failed left partial: yes on an item with nothing merged, and reap requeued it as "merged as a partial"
# (ar-2904). Called once the PR is known merged (already MERGED, or gh/the API accepted the merge), ahead
# of the state read, the proof and the record steps, so one that fails after the merge still leaves it.
mark_partial() {
  [ "$partial" -eq 1 ] || return 0
  local out
  out=$(aq_retry set "$item" partial=yes 2>&1) || fail item "$(lastline "$out")"
}
