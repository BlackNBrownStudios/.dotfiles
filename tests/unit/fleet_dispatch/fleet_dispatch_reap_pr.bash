# shellcheck shell=bash
# The setup and fixtures tests/unit/fleet_dispatch/fleet_dispatch_reap_pr.bats and its _part2 to _part6 all six load, so CI shards can spread the parts.

load 'common'

# takeover_item -- a running item on a gone session with no PR, whose Stop hook pushed branch work to
# origin at a commit main lacks (WORK); BASE is main's head. The branch is gone from the checkout.
takeover_item() {
  g() { git -C "$SANDBOX/repos/game" -c user.name=t -c user.email=t@t "$@"; }
  git init -q --bare "$SANDBOX/origin.git"
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/game"
  g commit -q --allow-empty -m base
  g remote add origin "$SANDBOX/origin.git"
  g push -q origin HEAD:main
  BASE=$(g rev-parse HEAD)
  g checkout -q -b work
  g commit -q --allow-empty -m work
  g push -q origin work
  WORK=$(g rev-parse HEAD)
  g checkout -q main
  g branch -q -D work
  project game beta "$SANDBOX/repos/game"
  started_item tk lab:game-agent-1
  agent-queue set tk "branch=work@$WORK" >/dev/null
}

# branch_item <state> [head] -- takeover_item's item `tk`, whose session pushed branch `work` and opened PR
# o/game#7 from it without recording it; the gh stub lists PRs 3 (closed) and 7 (<state>, at <head>, default the
# pushed sha) by that head and reads #7 as <state>.
branch_item() {
  takeover_item
  printf '%s %s\n' "$1" "$WORK" > "$NOTES_FIXTURE/pr.state"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$*" in
"pr list --head work --state all --json number,url,state,headRefOid") echo "[{\"number\":3,\"url\":\"https://github.com/o/game/pull/3\",\"state\":\"CLOSED\",\"headRefOid\":\"'"$WORK"'\"},{\"number\":7,\"url\":\"https://github.com/o/game/pull/7\",\"state\":\"'"$1"'\",\"headRefOid\":\"'"${2:-$WORK}"'\"}]" ;;
"pr list"*) echo "[]" ;;
*) [ -s "$NOTES_FIXTURE/pr.state" ] && cat "$NOTES_FIXTURE/pr.state" ;;
esac'
}

# fj_branch_item -- branch_item's `tk` on a Forgejo-canonical checkout; fj_list <PR json>... sets what its API lists (page 1).
fj_branch_item() {
  branch_item OPEN
  mkdir -p "$SANDBOX/repos/game/.forgejo/workflows"; : > "$SANDBOX/repos/game/.forgejo/workflows/mirror-to-github.yaml"
  git -C "$SANDBOX/repos/game" remote add forgejo https://git.example.test/o/game.git
  export SO_CURL=curl-fj SO_FORGEJO_HOSTS=git.example.test
  printf 'sekret-token' > "$RBW_FIXTURE/forgejo_repo_admin"
  stub curl-fj 'url=${*: -1}; printf "%s\n" "$url" >> "$NOTES_FIXTURE/fj.urls"; cat >/dev/null
case "$url" in */pulls\?state=all*) cat "$NOTES_FIXTURE/fj.list" ;; *) exit 22 ;; esac'
  : > "$NOTES_FIXTURE/calls.log"
}

fj_list() { printf '[%s]' "$(IFS=,; echo "$*")" > "$NOTES_FIXTURE/fj.list"; }

# fj_pr_json <number> <merged> <state> <head ref> <sha> -- one PR of Forgejo's list
fj_pr_json() {
  # bounded: a test fixture value
  jq -cn --argjson n "$1" --argjson m "$2" --arg st "$3" --arg r "$4" --arg s "$5" \
    '{number: $n, merged: $m, state: $st, head: {ref: $r, sha: $s}, base: {repo: {full_name: "o/game"}}}'
}
# fj_page <PR json>... -> a full Forgejo page of them (agent-core forge api PAGE, 50), so a read pages on past it:
# the rest are PRs on branch `filler`, each touched when the last given one was.
fj_page() {
  printf '%s\n' "$@" | jq -sc '.[-1] as $l | . + [range(50 - length) | {number: (1000 + .), merged: false, state: "open",
    head: {ref: "filler", sha: "f"}, base: {repo: {full_name: "o/game"}}} + ($l | {updated_at} | with_entries(select(.value)))]'
}
