# shellcheck shell=bash
# The brief of a validate item, which cmd_validate files for agent-land: a second agent's review of one PR
# head. Sourced by fleet-dispatch, whose plan_phase_list validate_task reads.

# fj_pr_read <host/owner/repo> <N> -> the command that prints a Forgejo PR's title, body, state, head and base
# branches, and that its token goes in on stdin. validate_read and land_brief both name it.
fj_pr_read() {
  printf '%s' "\`printf 'header = \"Authorization: token %s\"\\n' \"\$(forgejo-token)\" | curl -s -K - https://${1%%/*}/api/v1/repos/${1#*/}/pulls/$2 | jq '{title, body, state, head: .head.ref, sha: .head.sha, base: .base.ref}'\`; the token goes in on curl's stdin, never its argv"
}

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

# validate_task <validate slug> <author slug> <owner/repo#N> <head> <why> [<forgejo host/owner/repo>]: a validate
# item's whole brief (item_brief passes it as it stands).
validate_task() {
  local n=${3##*#} repo=${3%#*} a plan ph name land='' sq="'" q="'\\''"
  # An author holding one open phase of a plan: the pass lands that phase, so agent-land ticks its box.
  a=$(agent-queue show "$2" --json 2>/dev/null) || a=''
  IFS=$'\x1f' read -r plan ph < <(jq -r '[.plan // "", .phases // ""] | join("\u001f")' <<<"${a:-null}")
  if [ -n "$plan" ] && [[ "$ph" =~ ^[0-9]+$ ]]; then
    name=$(plan_phase_list "$plan" | jq -r --arg n "$ph" '[.[] | select(.state == "open" and (.n | tostring) == $n)] | if length == 1 then .[0].name else empty end')
    [ -z "$name" ] || land=" --plan $plan --phase '${name//$sq/$q}'"
  fi
  cat <<EOF
This is agent-queue item $1: a review by a second agent of PR $3, the work of queue item $2, before it lands. It needs one ($5), so agent-land merges it only on your pass, posted as the \`review\` commit status on its head. You did not write it: review it as a stranger, and do not fix it yourself; the author makes any fix.

$(validate_read "$2" "$3" "$4" "${6:-}")
3. Pass only when the diff does what its item asks, correctly, with no finding left unanswered; else fail.
4. From this worktree, run \`agent-land $n --repo $repo --item $2$land --verdict <pass|fail> --note "<what you checked, or the findings, on one line>"\`. It posts your verdict as the \`review\` status on the head (the only way to post it); on a pass it then merges the PR and closes $2, on a fail it leaves the PR open and sends $2 back to the queue with your note.
5. Run \`agent-queue move $1 done --status ok\`, then wind down.
EOF
}
