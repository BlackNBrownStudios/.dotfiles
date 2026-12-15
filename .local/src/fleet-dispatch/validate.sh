# shellcheck shell=bash
# The brief of a validate item, which cmd_validate files for agent-land: a second agent's review of one PR
# head, and plan_land_args, the --plan/--phase of a landing that land_brief shares. Sourced by fleet-dispatch, whose plan_phase_list it reads.

# validate_read <author slug> <owner/repo#N> <head> [<forgejo host/owner/repo>] -> steps 1 and 2 of a validate
# brief: how to reach the PR's head and read it. A Forgejo PR is read with git and its API, since gh reads the
# GitHub mirror, whose same number is another PR (validate-ar-6542-8475223e failed .dotfiles-private#5 so).
validate_read() {
  local n=${2##*#} repo=${2%#*} h=${4%%/*}
  if [ -z "${4:-}" ]; then
    printf '%s\n' "1. Work at the PR's head $3. Your worktree is cut from it; if \`git rev-parse HEAD\` differs, run \`gh pr checkout $n -R $repo --detach\`." \
      "2. Read what it was asked to do (\`agent-queue show $1\`) and the change (\`gh pr view $n -R $repo\`, \`gh pr diff $n -R $repo\`). Run /code-review high on it, and the tests that cover what it changed."
    return
  fi
  printf '%s\n' "1. This PR is on Forgejo ($4), not GitHub: gh reads the GitHub mirror, whose #$n is another PR, so use no gh here. Work at the PR's head $3. Your worktree is cut from it; if \`git rev-parse HEAD\` differs, run \`git fetch <remote> pull/$n/head && git checkout --detach FETCH_HEAD\`, where <remote> is this checkout's remote on $h (\`git remote -v\`)." \
    "2. Read what it was asked to do (\`agent-queue show $1\`), its title, body and base branch ($(fj_pr_read "$4" "$n")) and the change (\`git fetch <remote> <base> && git diff <remote>/<base>...$3\`, with <base> that base branch). Run /code-review high on it, and the tests that cover what it changed."
}

# plan_land_args <item json> -> ` --plan <file> --phase '<line>'` for an item holding one open phase of a plan
# (agent-land ticks that box when it lands), else nothing. validate_task and land_brief both name the landing.
plan_land_args() {
  local plan ph name sq="'" q="'\\''"
  IFS=$'\x1f' read -r plan ph < <(jq -r '[.plan // "", .phases // ""] | join("\u001f")' <<<"${1:-null}")
  [ -n "$plan" ] && [[ "$ph" =~ ^[0-9]+$ ]] || return 0
  name=$(plan_phase_list "$plan" | jq -r --arg n "$ph" '[.[] | select(.state == "open" and (.n | tostring) == $n)] | if length == 1 then .[0].name else empty end')
  [ -z "$name" ] || printf " --plan %s --phase '%s'" "$plan" "${name//$sq/$q}"
}

# validate_task <validate slug> <author slug> <owner/repo#N> <head> <why> [<forgejo host/owner/repo> [partial]]: a validate
# item's whole brief (item_brief passes it as it stands). A 7th arg `partial` is a PR of a split item, another
# open PR naming the item: split_gate refuses its full landing, so the pass lands it with `agent-land --partial`.
validate_task() {
  local n=${3##*#} repo=${3%#*} land part=''
  # An author holding one open phase of a plan: the pass lands that phase, so agent-land ticks its box.
  land=$(plan_land_args "$(agent-queue show "$2" --json 2>/dev/null)")
  # agent-land refuses --partial with --plan/--phase (a partial landing finishes no phase), so a partial brief has neither.
  [ "${7:-}" != partial ] || { part=' --partial'; land=''; }
  cat <<EOF
This is agent-queue item $1: a review by a second agent of PR $3, the work of queue item $2, before it lands. It needs one ($5), so agent-land merges it only on your pass, posted as the \`review\` commit status on its head. You did not write it: review it as a stranger, and do not fix it yourself; the author makes any fix.

$(validate_read "$2" "$3" "$4" "${6:-}")
3. Pass only when the diff does what its item asks, correctly, with no finding left unanswered; else fail.
4. From this worktree, run \`agent-land $n --repo $repo --item $2$land$part --verdict <pass|fail> --note "<what you checked, or the findings, on one line>"\`. It posts your verdict as the \`review\` status on the head (the only way to post it); on a pass it then merges the PR and closes $2, on a fail it leaves the PR open and sends $2 back to the queue with your note.
5. Run \`agent-queue move $1 done --status ok --why "review verdict posted on PR $3, no PR of its own"\`, then wind down.
EOF
}
