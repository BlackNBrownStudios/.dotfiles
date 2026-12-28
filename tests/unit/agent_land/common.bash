# shellcheck shell=bash
# The setup and fixtures every tests/unit/agent_land/agent_land_*.bats loads (the file was two halves, agent_land.bats and agent_land_part2.bats, before ar-6688 split them by concern).

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  LAND="$REPO_ROOT/.local/bin/agent-land"
  LOG="$NOTES_FIXTURE/calls.log"
  # No first-run wait before a "none reported" refusal; the cases for that wait set it themselves.
  export AGENT_LAND_CHECKS_FIRST_RUN_TRIES=0
  # What agent-land's own queue adds see: the process tree puts agent-land above them, so the caller kind is land.
  export AGENT_CALLER_FAKE='{"kind":"land"}'

  # gh: `pr view` answers from fixture files, `pr merge` flips the state to merged.state.
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  printf 'MERGED\n' >"$NOTES_FIXTURE/merged.state"
  gh_script <<'EOF'
printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
# hint: every call also writes gh 2.105's success hint to stderr
[ ! -f "$NOTES_FIXTURE/hint" ] || printf 'hint: if you need to wait for this pull request, use this instead of polling:\n    gh event listen --resource x\n' >&2
case "$1 $2" in
'pr view')
  case "$*" in
  # labels.json: the PR's labels, as gh pr view --json labels prints them (none when absent)
  *'--json labels '*) { cat "$NOTES_FIXTURE/labels.json" 2>/dev/null || echo '{"labels":[]}'; } | jq -r "${@: -1}" || exit 1 ;;
  # pr41.state: the state of #41, an earlier PR an item records as open (OPEN by default)
  'pr view 41 --json state '*) cat "$NOTES_FIXTURE/pr41.state" 2>/dev/null || echo OPEN ;;
  # head.oid / head.ref / head.cross: the PR's head commit, branch and fork-ness (this checkout's HEAD, branch pr-42, same repo, by default)
  # The caller's real -q runs through jq on the JSON gh would return, so a query gh rejects fails here too.
  # prior.json: an earlier PR the item records, asked for its state and merge commit (open by default)
  *state,mergeCommit*) { cat "$NOTES_FIXTURE/prior.json" 2>/dev/null || echo '{"state":"OPEN","mergeCommit":null}'; } | jq -r "${@: -1}" || exit 1 ;;
  # url: the PR's URL (o/r #42 by default)
  *baseRefName*) printf '{"state":"%s","baseRefName":"main","url":"%s","headRefOid":"%s","isCrossRepository":%s,"headRefName":"%s"}' "$(cat "$NOTES_FIXTURE/state")" \
    "$(cat "$NOTES_FIXTURE/url" 2>/dev/null || echo https://github.com/o/r/pull/42)" \
    "$(cat "$NOTES_FIXTURE/head.oid" 2>/dev/null || echo 0123456789abcdef)" "$(cat "$NOTES_FIXTURE/head.cross" 2>/dev/null || echo false)" "$(cat "$NOTES_FIXTURE/head.ref" 2>/dev/null || echo pr-42)" |
    jq -r "${@: -1}" || exit 1 ;;
  *mergeable*)
    # mergeable.seq: one answer per call, popped as read; then this head, mergeable
    q="$NOTES_FIXTURE/mergeable.seq"
    if [ -s "$q" ]; then head -1 "$q"; sed -i 1d "$q"; else echo '0123456789abcdef MERGEABLE'; fi ;;
  # the base...head pair so_gh_pr_files diffs when GitHub cannot render the diff
  *baseRefOid,headRefOid*) printf '{"baseRefOid":"5eedbase5eedbase","headRefOid":"0123456789abcdef"}' | jq -r "${@: -1}" || exit 1 ;;
  # sup.json: the PR --supersedes names, its state, head, body and open time (closed, its body naming ship, by default)
  *state,headRefOid,body,createdAt*) { cat "$NOTES_FIXTURE/sup.json" 2>/dev/null || echo '{"state":"CLOSED","headRefOid":"5eed","body":"Item: ship","createdAt":"2026-11-11T03:00:00Z"}'; } | jq -r "${@: -1}" || exit 1 ;;
  # merged.at: when the PR merged
  *'--json mergedAt '*) cat "$NOTES_FIXTURE/merged.at" 2>/dev/null || echo 2026-11-11T08:39:08Z ;;
  *headRefOid*)
    # head.seq: the PR's head on each poll after a fresh push, popped as read; then head.oid. head.fail: the call fails
    [ ! -f "$NOTES_FIXTURE/head.fail" ] || { echo 'gh: API rate limit exceeded (HTTP 403)' >&2; exit 1; }
    q="$NOTES_FIXTURE/head.seq"
    if [ -s "$q" ]; then h=$(head -1 "$q"); sed -i 1d "$q"; else h=$(cat "$NOTES_FIXTURE/head.oid" 2>/dev/null || echo 0123456789abcdef); fi
    printf '{"headRefOid":"%s"}' "$h" | jq -r "${@: -1}" || exit 1 ;;
  *body*) cat "$NOTES_FIXTURE/body" ;;
  # merge.oid: the PR's merge commit
  *mergeCommit*) cat "$NOTES_FIXTURE/merge.oid" 2>/dev/null || echo fedcba9876543210fedcba9876543210fedcba98 ;;
  # checks.rollup: statusCheckRollup JSON for conclusion-based check evaluation after watch timeout
  *statusCheckRollup*) cat "$NOTES_FIXTURE/checks.rollup" 2>/dev/null || echo '{"statusCheckRollup":[]}' ;;
  *) cat "$NOTES_FIXTURE/state" ;;
  esac ;;
# rules.json: the base's rulesets ([] when absent); rules.fail: the call fails
'api repos/o/r/rules/branches/'*) [ ! -f "$NOTES_FIXTURE/rules.fail" ] || { echo 'gh: Server Error (HTTP 502)' >&2; exit 1; }
  cat "$NOTES_FIXTURE/rules.json" 2>/dev/null || echo '[]' ;;
# protection.json: the base's branch protection; protection.err: the call fails with it; neither: a 404
'api repos/o/r/branches/'*'/protection')
  [ ! -f "$NOTES_FIXTURE/protection.err" ] || { cat "$NOTES_FIXTURE/protection.err" >&2; exit 1; }
  [ -f "$NOTES_FIXTURE/protection.json" ] || { echo '{"message":"Branch not protected","status":"404"}'; echo 'gh: Branch not protected (HTTP 404)' >&2; exit 1; }
  cat "$NOTES_FIXTURE/protection.json" ;;
# review.json: the head's commit statuses, newest first ([] when absent); status.fail: a read or a post fails
'api repos/o/r/commits/'*'/statuses'*) [ ! -f "$NOTES_FIXTURE/status.fail" ] || { echo 'gh: Server Error (HTTP 502)' >&2; exit 1; }
  cat "$NOTES_FIXTURE/review.json" 2>/dev/null || echo '[]' ;;
# a status post (-f state= -f context= -f description=) goes on top of review.json
'api repos/o/r/statuses/'*) [ ! -f "$NOTES_FIXTURE/status.fail" ] || { echo 'gh: Server Error (HTTP 502)' >&2; exit 1; }
  st='' cx='' ds=''
  for a in "$@"; do case $a in state=*) st=${a#state=} ;; context=*) cx=${a#context=} ;; description=*) ds=${a#description=} ;; esac; done
  jq -c --arg s "$st" --arg c "$cx" --arg d "$ds" '[{state: $s, context: $c, description: $d}] + .' <<<"$(cat "$NOTES_FIXTURE/review.json" 2>/dev/null || echo '[]')" >"$NOTES_FIXTURE/review.json.new"
  mv "$NOTES_FIXTURE/review.json.new" "$NOTES_FIXTURE/review.json"
  echo '{}' ;;
# files: the PR's changed paths, one a line (none when absent); files.fail: the call fails;
# files.toobig: GitHub cannot render the diff (422 not_available, its body on stdout)
'api '*) [ ! -f "$NOTES_FIXTURE/files.fail" ] || { echo 'HTTP 502'; exit 1; }
  [ ! -f "$NOTES_FIXTURE/files.toobig" ] || { echo '{"message":"Server Error: Sorry, this diff is taking too long to generate.","errors":[{"resource":"PullRequest","field":"diff","code":"not_available"}],"status":"422"}'; echo 'gh: Server Error (HTTP 422)' >&2; exit 1; }
  case "$*" in *users/*) [ ! -f "$NOTES_FIXTURE/users.absent" ] || exit 1; echo '{}'; exit 0 ;; esac
  cat "$NOTES_FIXTURE/files" 2>/dev/null || true ;;
# recent.json: the base's last merged PRs ([] when absent); open.seq: the open PRs landing_turn reads, one answer popped a read, then [] (a line ERR fails that read)
'pr list') q="$NOTES_FIXTURE/open.seq" r='[]'; case "$*" in *isDraft*) [ ! -s "$q" ] || { r=$(head -1 "$q"); sed -i 1d "$q"; }; [ "$r" != ERR ] || exit 1; echo "$r" ;; *) cat "$NOTES_FIXTURE/recent.json" 2>/dev/null || echo '[]' ;; esac ;;
# merge.fail: gh pr merge errors and merges nothing
'pr merge') [ ! -f "$NOTES_FIXTURE/merge.fail" ] || { echo 'GraphQL: Pull request is not mergeable' >&2; exit 1; }
  # merge.hook: a command run as the merge lands (a plan line edited while the PR waited)
  [ ! -f "$NOTES_FIXTURE/merge.hook" ] || sh "$NOTES_FIXTURE/merge.hook"
  cp "$NOTES_FIXTURE/merged.state" "$NOTES_FIXTURE/state" ;;
# search.owner.<owner>.json: the same for that --owner alone; search.json: the open PRs a body search finds, as gh search prs --json prints them ([] when absent); search.fail: the call fails; search.noowner: the search says the owner cannot be searched (users.absent: and gh api users/<owner> finds none)
'search prs') [ ! -f "$NOTES_FIXTURE/search.noowner" ] || { printf 'Invalid search query "( Item:\\" ship\\" ) in:body state:open type:pr user:o".\nThe listed users and repositories cannot be searched either because the resources do not exist or you do not have permission to view them.\n' >&2; exit 1; }; [ ! -f "$NOTES_FIXTURE/search.fail" ] || { echo 'gh: API rate limit exceeded (HTTP 403)' >&2; exit 1; }
  o="$*"; o=${o#*--owner }; o=${o%% *}
  cat "$NOTES_FIXTURE/search.owner.$o.json" 2>/dev/null || cat "$NOTES_FIXTURE/search.json" 2>/dev/null || echo '[]' ;;
# pr edit --body-file -: the new body becomes the body
'pr edit') cat >"$NOTES_FIXTURE/body" ;;
'run list')
  case "$*" in
  # runs.open: the head's runs as JSON, one answer per read, popped as read; [] once empty.
  # A line "ERR <text>": that read fails with <text>
  *workflowName*) q="$NOTES_FIXTURE/runs.open" r='[]'
    if [ -s "$q" ]; then r=$(head -1 "$q"); sed -i 1d "$q"; fi
    case "$r" in 'ERR '*) echo "${r#ERR }" >&2; exit 1 ;; esac
    echo "$r" ;;
  # runs.queued: one count per poll, popped as read; 0 once empty. A line "ERR <text>": that read fails with <text>
  *) q="$NOTES_FIXTURE/runs.queued" r=0
    if [ -s "$q" ]; then r=$(head -1 "$q"); sed -i 1d "$q"; fi
    case "$r" in 'ERR '*) echo "${r#ERR }" >&2; exit 1 ;; esac
    echo "$r" ;;
  esac ;;
'pr checks')
  case "$*" in
  # checks.live: head_checks_live's answer before the gate, live, stale or none (none when absent)
  *'"live"'*) cat "$NOTES_FIXTURE/checks.live" 2>/dev/null || echo none ;;
  # checks.failed: the failed or cancelled names after a failed watch
  *'"fail" or'*) cat "$NOTES_FIXTURE/checks.failed" ;;
  # checks.stale: the failed checks as JSON after a failed watch, and head_run_replaces' cancelled and failed ones ([] when absent)
  *'"fail"))'*) cat "$NOTES_FIXTURE/checks.stale" 2>/dev/null || echo '[]' ;;
  # checks.skipping: whether all checks on the PR are in the skipping bucket (false when absent)
  *'"skipping"'*) cat "$NOTES_FIXTURE/checks.skipping" 2>/dev/null || echo false ;;
  # checks.cancelled: the checks as JSON after a green watch (agent-land picks the cancelled ones), one
  # answer per read, popped as read; [] once empty. A line "ERR <text>": that read fails with <text>
  *--json*) q="$NOTES_FIXTURE/checks.cancelled" r='[]'
    if [ -s "$q" ]; then r=$(head -1 "$q"); sed -i 1d "$q"; fi
    case "$r" in 'ERR '*) echo "${r#ERR }" >&2; exit 1 ;; esac
    echo "$r" ;;
  # checks.seq: one plain read's result per call (green, pending: gh's exit 8, or the output of a failed read), popped as read; then checks.out
  *) q="$NOTES_FIXTURE/checks.seq"
    if [ -s "$q" ]; then r=$(head -1 "$q"); sed -i 1d "$q"; case "$r" in green) exit 0 ;; pending) printf 'Checks\tpending\t0\n'; exit 8 ;; *) echo "$r"; exit 1 ;; esac; fi
    [ ! -f "$NOTES_FIXTURE/checks.out" ] || { cat "$NOTES_FIXTURE/checks.out"; exit 1; } ;;
  esac ;;
esac
EOF
  land_stub_tools

  # The real agent-queue, on a sandbox store: the item steps are its verbs.
  sandbox_split_tool agent-queue
  # review gate's item-tier read: a silent stub is no tier, where a missing one reads as tier 3.
  printf '#!/usr/bin/env bash\nexit 0\n' > "$SANDBOX/bin/fleet-dispatch"; chmod +x "$SANDBOX/bin/fleet-dispatch"
  export AGENT_QUEUE_DIR="$SANDBOX/queue" AGENT_QUEUE_START=0
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  # validate gate reads the repo's ask policy and a sandbox ask store (judge.rs work_level).
  export AGENT_ASK_PROMPT="$REPO_ROOT/.config/agent-ask/policy.md" AGENT_ASK_ROOT="$SANDBOX/asks"
  unset CLAUDE_CODE_SESSION_ID

  # The item most cases land: an agent-lane board row's. Every landing needs one.
  item ship 'board:dotfiles:ship it' agent

  PLAN="$SANDBOX/plan.md"
  printf '%s\n' '## Phases' '' '- [x] 1. done already (#1)' '- [ ] 6. agent-land' '- [ ] 7. gate-then-land' '- [ ] 6b. not this one' >"$PLAN"
}

# land_stub_tools: the git, comms-lint, dotfiles-autopull, schedules-sync and shape-grow stubs on the sandbox PATH
land_stub_tools() {
  printf '0\n' >"$NOTES_FIXTURE/behind"
  cat >"$SANDBOX/bin/git" <<'EOF'
#!/usr/bin/env bash
# the landing's worktree lock, unlock and git-dir probe (ar-9822) change nothing a landing asserts on: answered, never logged
case "$*" in *'worktree lock '*|*'worktree unlock '*|*'rev-parse --path-format=absolute --git-dir'*) exit 0 ;; esac
printf 'git %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
dir=''
[ "$1" != -C ] || { dir=$2; shift 2; }
# key: the checkout a call reads, by basename (-C <dir>, else the cwd); a fixture <name>.of.<key> answers for
# that checkout alone (toplevel, remotes, <remote>.url, head), so a landing that leaves its cwd sees another repo
key=$(basename "$(if [ -n "$dir" ] && [ "$dir" != . ]; then echo "$dir"; else echo "$PWD"; fi)")
case "$1" in
rev-list)
  # merges: the head's first-parent merges off the base (rev-list --first-parent --merges; none when absent)
  # merges.parents: "<merge> <parent1> <parent2>" a line, the head's merges past a reviewed head (rev-list --merges --parents)
  case "$*" in *' --parents '*) cat "$NOTES_FIXTURE/merges.parents" 2>/dev/null; exit 0 ;; esac
  case "$*" in *' --merges '*) cat "$NOTES_FIXTURE/merges" 2>/dev/null; exit 0 ;; esac
  # behind.seq: one count per call, popped as read; then behind
  q="$NOTES_FIXTURE/behind.seq"
  if [ -s "$q" ]; then head -1 "$q"; sed -i 1d "$q"; else cat "$NOTES_FIXTURE/behind"; fi ;;
# no.checkout: run outside a checkout, where rev-parse --show-toplevel fails
# toplevel: this checkout's root (/nowhere when absent); a -C <dir> other than . names a checkout root
# (so_pr_dir's project checkout), which is its own toplevel, as real git answers
# (agent-land's own clone, under a clones/ dir, is a checkout)
rev-parse) case "$2" in --show-toplevel) [ ! -f "$NOTES_FIXTURE/no.checkout" ] || [[ $PWD == */clones/* ]] || [ -f "$NOTES_FIXTURE/toplevel.of.$key" ] || { echo 'fatal: not a git repository' >&2; exit 128; }
  if [ -n "$dir" ] && [ "$dir" != . ]; then echo "$dir"; else cat "$NOTES_FIXTURE/toplevel.of.$key" 2>/dev/null || cat "$NOTES_FIXTURE/toplevel" 2>/dev/null || echo /nowhere; fi ;;
  HEAD) cat "$NOTES_FIXTURE/head.of.$key" 2>/dev/null || echo 0123456789abcdef ;;
  # head.single: the head is no merge commit (rev-parse -q --verify HEAD^2 fails)
  -q) [ ! -f "$NOTES_FIXTURE/head.single" ] || exit 1; echo 0123456789abcdef ;; *) echo 0123456789abcdef ;; esac ;;
# origin.of.<dir's basename>: `git -C <dir> config --get remote.origin.url` (nothing when absent)
config) cat "$NOTES_FIXTURE/origin.of.$(basename "$dir")" 2>/dev/null || true ;;
# clone.fail: git clone fails; otherwise it makes the destination, with a .git
clone) [ ! -f "$NOTES_FIXTURE/clone.fail" ] || { echo 'fatal: repository not found' >&2; exit 128; }; mkdir -p "${*: -1}/.git" ;;
# remotes: what `git remote` lists (origin by default); <name>.url: that remote's URL, and
# origin.url this checkout's origin (o/r over ssh by default)
remote) case "$2" in
  '') cat "$NOTES_FIXTURE/remotes.of.$key" 2>/dev/null || cat "$NOTES_FIXTURE/remotes" 2>/dev/null || echo origin ;;
  *) cat "$NOTES_FIXTURE/${*: -1}.url.of.$key" 2>/dev/null || cat "$NOTES_FIXTURE/${*: -1}.url" 2>/dev/null || cat "$NOTES_FIXTURE/origin.url" 2>/dev/null || echo git@github.com:o/r.git ;;
  esac ;;
# remote.tip: origin's tip of the asked branch, as `git ls-remote` prints it (nothing when absent)
# remote.fail: the call fails (no network); remote.fail.of.<key>: only that checkout's call fails (its forge is down)
# a decoy ref that only tail-matches comes first
# heads.of.<dir's basename>: the branches `git -C <dir> ls-remote --heads origin <item> '<item>-*'` lists, as printed
ls-remote) [ ! -f "$NOTES_FIXTURE/remote.fail" ] && [ ! -f "$NOTES_FIXTURE/remote.fail.of.$key" ] || { echo 'fatal: unable to access' >&2; exit 128; }
  [ "$2" != --heads ] || { cat "$NOTES_FIXTURE/heads.of.$(basename "$dir")" 2>/dev/null || true; exit 0; }
  [ ! -f "$NOTES_FIXTURE/remote.tip" ] || printf 'ffffffffffffffff\trefs/heads/x/%s\n%s\t%s\n' "$3" "$(cat "$NOTES_FIXTURE/remote.tip")" "$3" ;;
# cached.of.<key>: the heads that checkout's last fetch cached, as `for-each-ref refs/remotes/origin/` prints them for
# the split gate's cached read ("<oid>\trefs/heads/<b>"; nothing when absent: never fetched)
for-each-ref) cat "$NOTES_FIXTURE/cached.of.$key" 2>/dev/null || true ;;
# worktree.list: what `git worktree list --porcelain` prints (nothing when absent); add makes the tree, remove takes it
worktree) case "$2" in add) mkdir -p "${*: -2:1}" ;; remove) rmdir "${*: -1}" ;; *) cat "$NOTES_FIXTURE/worktree.list" 2>/dev/null || true ;; esac ;;
# not.ancestor: the merge commit is not on the base branch (merge_proof refuses)
# head.foreign: the PR's head commit is not in this checkout's HEAD
# merge-base A B: prints a fixed base; --is-ancestor X HEAD fails on head.foreign (origin/main HEAD on base.ahead), X <base> on not.ancestor
# behind.<oid>: an open PR's head <oid> lacks the base's tip (merge-base --is-ancestor origin/main <oid> fails)
# off.base.<rev>: <rev> (a merge's parent, <oid>^1 or <oid>^2) is not on the base
merge-base) if [ "$2" != --is-ancestor ]; then echo 5eedbase5eedbase; elif [ "$*" = 'merge-base --is-ancestor origin/main HEAD' ]; then [ ! -f "$NOTES_FIXTURE/base.ahead" ]; elif [ "${*: -1}" = HEAD ]; then [ ! -f "$NOTES_FIXTURE/head.foreign" ]; elif [ "$3" = origin/main ] && [ -f "$NOTES_FIXTURE/behind.${*: -1}" ]; then false; elif [ -f "$NOTES_FIXTURE/off.base.$3" ]; then false; else [ ! -f "$NOTES_FIXTURE/not.ancestor" ]; fi ;;
# msg.<rev>: the message of <rev>'s commit (git log -1 --format=%B <rev>; nothing when absent)
log) cat "$NOTES_FIXTURE/msg.${*: -1}" 2>/dev/null || true ;;
merge) [ "$2" = --abort ] || [ ! -f "$NOTES_FIXTURE/merge.conflicts" ] || { echo 'CONFLICT (content)'; exit 1; } ;;
# push.fail: git push is refused, printing the file's text on stderr as a pre-push hook and git would
push) [ ! -f "$NOTES_FIXTURE/push.fail" ] || { cat "$NOTES_FIXTURE/push.fail" >&2; exit 1; } ;;
# tree.conflicts: a trial merge of the base (merge-tree) conflicts, and the real merge does too from then on
# merge.tree: the tree git's own merge of two parents makes (merge-tree --write-tree), when it differs from the
# merge commit's (rev-parse <m>^{tree}, 0123456789abcdef): a merge carrying a resolution or an edit
merge-tree) [ ! -f "$NOTES_FIXTURE/tree.conflicts" ] || { : >"$NOTES_FIXTURE/merge.conflicts"; exit 1; }
  [ "$2" != --write-tree ] || cat "$NOTES_FIXTURE/merge.tree" 2>/dev/null || echo 0123456789abcdef ;;
# after-merge: the base's .agent-land/after-merge (none when absent); any other show prints nothing
# role-targets: the merged commit's .agent-land/role-targets (none when absent)
# queue-statuses: the base's .agent-land/queue-statuses (none when absent)
show) case "$2" in *:.agent-land/after-merge) cat "$NOTES_FIXTURE/after-merge" 2>/dev/null || exit 128 ;;
  *:.agent-land/queue-statuses) cat "$NOTES_FIXTURE/queue-statuses" 2>/dev/null || exit 128 ;;
  *:.agent-land/role-targets) cat "$NOTES_FIXTURE/role-targets" 2>/dev/null || exit 128 ;; esac ;;
# tree/: the files of the commit git archive packs (an empty tar when absent)
archive) mkdir -p "$NOTES_FIXTURE/tree"; out=-; [ "$3" != -o ] || out=$4; tar -C "$NOTES_FIXTURE/tree" -cf "$out" . ;;
# diff.status: what `git diff --name-status` prints (nothing when absent)
# base.files: the files the base moved by (diff HEAD...<base>; diff.status when absent);
# head.files: the head's own changes (diff <mb> HEAD; nothing when absent); own.<oid>: an open PR's head's own changes (diff <mb> <oid>)
# hunks.base, hunks.head: the `@@` lines of diff -U0 <mb> <base|HEAD> -- <file>, for every file; with
# hunks.<base|head>.<file's basename> beside them, that file's own (nothing when absent: no readable
# hunk, which counts as near). The call must carry the merge base, or the diff fails.
diff) case "$*" in *' -U0 '*)
  case "$*" in *' 5eedbase5eedbase '*) ;; *) exit 1 ;; esac
  k=base; case "$*" in *' HEAD -- '*) k=head ;; esac
  for f in "$NOTES_FIXTURE/hunks.$k.$(basename "${*: -1}")" "$NOTES_FIXTURE/hunks.$k"; do [ ! -f "$f" ] || { cat "$f"; break; }; done
  exit 0 ;; esac
  case "${*: -1}" in
  HEAD...*) cat "$NOTES_FIXTURE/base.files" 2>/dev/null || cat "$NOTES_FIXTURE/diff.status" 2>/dev/null || true ;;
  HEAD) cat "$NOTES_FIXTURE/head.files" 2>/dev/null || true ;;
  *) cat "$NOTES_FIXTURE/own.${*: -1}" 2>/dev/null || cat "$NOTES_FIXTURE/diff.status" 2>/dev/null || true ;;
  esac ;;
# no.workflows: the head has no Actions workflow dir (it has .github/workflows by default); tree: more paths it lists
ls-tree) [ -f "$NOTES_FIXTURE/no.workflows" ] || echo .github/workflows; cat "$NOTES_FIXTURE/tree" 2>/dev/null || true ;;
# ci.shape: a workflow at HEAD runs shape-grow (none does by default, so agent-land runs it);
# ci.shape.dir: only a workflow in the directory it names does, so the grep must read that one
grep) if [ -f "$NOTES_FIXTURE/ci.shape.dir" ]; then [[ " $* " == *" $(cat "$NOTES_FIXTURE/ci.shape.dir") "* ]]; else [ -f "$NOTES_FIXTURE/ci.shape" ]; fi ;;
esac
EOF
  # comms-lint: keeps what it was given in linted.txt, prints lint.out and exits lint.rc (0 by default)
  printf 'The change and why.\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  cat >"$SANDBOX/bin/comms-lint" <<'EOF'
#!/usr/bin/env bash
printf 'comms-lint %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
cat >"$NOTES_FIXTURE/linted.txt"
[ ! -f "$NOTES_FIXTURE/lint.out" ] || cat "$NOTES_FIXTURE/lint.out"
exit "$(cat "$NOTES_FIXTURE/lint.rc" 2>/dev/null || echo 0)"
EOF
  chmod +x "$SANDBOX/bin/git" "$SANDBOX/bin/comms-lint"

  # dotfiles-autopull: logs its call, prints autopull.out, exits autopull.rc (0 by default)
  cat >"$SANDBOX/bin/dotfiles-autopull" <<'EOF'
#!/usr/bin/env bash
printf 'dotfiles-autopull %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
cat "$NOTES_FIXTURE/autopull.out" 2>/dev/null
exit "$(cat "$NOTES_FIXTURE/autopull.rc" 2>/dev/null || echo 0)"
EOF
  chmod +x "$SANDBOX/bin/dotfiles-autopull"
  export DOTFILES_AUTOPULL="$SANDBOX/bin/dotfiles-autopull"
  # The Forgejo hosts agent-land may send the token to: none, so a GitHub origin stays on gh.
  export SO_FORGEJO_HOSTS=''

  # schedules-sync: the shared stub; it logs its call, exits ss.rc (0 by default) with ss.err on stderr
  ss_stub

  # provider-status: outage_wait's read. Each call is logged to provider.calls (not calls.log, which the
  # call-order cases read) and answers the next line of provider.seq, popped as read, then provider.json,
  # then GitHub all clear; it exits 1 on an incident as the real one does
  cat >"$SANDBOX/bin/provider-status" <<'EOF'
#!/usr/bin/env bash
printf 'provider-status %s\n' "$*" >>"$NOTES_FIXTURE/provider.calls"
q="$NOTES_FIXTURE/provider.seq"
if [ -s "$q" ]; then r=$(head -1 "$q"); sed -i 1d "$q"; else r=$(cat "$NOTES_FIXTURE/provider.json" 2>/dev/null || echo '[{"name":"GitHub","state":"ok","incidents":[]}]'); fi
echo "$r"
case "$r" in *'"incident"'*) exit 1 ;; esac
EOF
  chmod +x "$SANDBOX/bin/provider-status"

  # shape-grow: logs its call, keeps its stdin (the body) in shape.body, prints shape.out and exits
  # shape.rc (0, nothing grew, by default)
  cat >"$SANDBOX/bin/shape-grow" <<'EOF'
#!/usr/bin/env bash
printf 'shape-grow %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
cat >"$NOTES_FIXTURE/shape.body"
cat "$NOTES_FIXTURE/shape.out" 2>/dev/null
exit "$(cat "$NOTES_FIXTURE/shape.rc" 2>/dev/null || echo 0)"
EOF
  chmod +x "$SANDBOX/bin/shape-grow"
  export SHAPE_GROW="$SANDBOX/bin/shape-grow"
}

# board_calls -> the notes calls that write a board, leaving out board reads (whole or by --id), the chain's `notes ingest record` lines
# and the prs step's retire of agent-land's own fix(ledger) row (gate_op ledger listed), which every landing runs
board_calls() { grep '^notes' "$LOG" | grep -v -e '^notes ingest record ' -e '^notes board --json\( \|$\)' -e '^notes ptask [^ ]* --owner agent retire --origin agent-land --within ledger:' || true; }
# ran -> the call log without the read that picks the forge (the fj-detect op), which runs before any step
ran() { grep -v -x -E 'git( -C [^ ]+)? rev-parse --show-toplevel' "$LOG" || true; }
# not_recorded -> the call log without the chain's record lines, which a stopped landing writes too
not_recorded() { grep -v '^notes ingest record ' "$LOG" || true; }

# item <slug> [from] [owner] [profile] -> a running queue item, on project $ITEM_PROJECT (dotfiles)
item() {
  mkdir -p "$AGENT_QUEUE_DIR/running"
  {
    printf 'slug: %s\nproject: %s\nmode: oneshot\npriority: high\nfrom: %s\nagent: claude\n' "$1" "${ITEM_PROJECT:-dotfiles}" "${2:-human}"
    printf 'queued: 2026-11-03T10:00:00Z\nstarted: 2026-11-03T10:00:00Z\n'
    [ -z "${3:-}" ] || printf 'owner: %s\n' "$3"
    [ -z "${4:-}" ] || printf 'profile: %s\n' "$4"
    [ -z "${5:-}" ] || printf 'takes: %s\n' "$5"
    printf -- '---\n%s\n' "$1"
  } >"$AGENT_QUEUE_DIR/running/20261103-100000-$1.md"
}

# second_wait: the catch-up push was followed by a second checks wait, before the merge
second_wait() {
  assert_success
  assert_line 'checks: waiting on them for the pushed head'
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
  [ "$(grep -n '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG" | cut -d: -f1)" -lt "$(grep -n 'pr checks' "$LOG" | tail -1 | cut -d: -f1)" ]
  [ "$(grep -n 'pr checks' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)" ]
}

# own_lines_move: the base's move changes a file the head changes, with no readable hunk (which counts
# as near), so base_touches_head holds and a moved base is merged up and re-checked on any base: the
# cases about the merge-up itself use it, since a non-strict base lands any other move behind (ar-6934)
own_lines_move() {
  printf '%s\n' .local/bin/agent-land >"$NOTES_FIXTURE/base.files"
  printf '%s\n' .local/bin/agent-land >"$NOTES_FIXTURE/head.files"
}

# moved_again <pushes> <checks>: the base moved on during the checks (after any merge-up before them)
# and the head landed; <pushes> catch-up pushes and <checks> check waits in all
moved_again() {
  assert_success
  assert_line 'landed #42'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output "$1"
  run grep -c 'pr checks 42$' "$LOG"
  assert_output "$2"
}

# gh's watch exits 0 when the only Checks is a cancelled run, while the newer run on the same head
# has no check yet; GitHub then refused the merge BLOCKED (unity-core-playground#2166).
CANCELLED='[{"name":"Checks","bucket":"cancel","workflow":"Checks"}]'

# handoff_stub <rc>: for the wait handoff (ar-6496), the sandbox agent-queue answers handoff with <rc> and logs its argv, then runs for real.
handoff_stub() {
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-queue.real"
  cat >"$SANDBOX/bin/agent-queue" <<EOS
#!/usr/bin/env bash
if [ "\$1" = handoff ]; then
  echo "\$*" >>"$SANDBOX/handoff.log"
  [ $1 -eq 0 ] || { echo "agent-queue: ship has handed off 2 times (AGENT_HANDOFF_MAX 2): finish it in this session" >&2; exit $1; }
  echo "ship: handed off (1 of 2) to wait on \$6 in review"
  exit 0
fi
exec "$SANDBOX/bin/agent-queue.real" "\$@"
EOS
  chmod +x "$SANDBOX/bin/agent-queue"
  export FLEET_TOOL_STUBS="$SANDBOX/bin"   # the landing calls the queue in-process, so the stub is named to it
}

# fake_sleep: agent-land's sleeps (AGENT_LAND_SLEEP) are logged as `sleep N`, not slept
fake_sleep() {
  printf '#!/bin/sh\necho "sleep $1" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/sleep"
  chmod +x "$SANDBOX/bin/sleep"
  export AGENT_LAND_SLEEP="$SANDBOX/bin/sleep"
}

# clock_sleep: as fake_sleep, and each sleep moves the land's clock (AGENT_LAND_CLOCK, from 0) on by its seconds
clock_sleep() {
  fake_sleep
  echo 0 >"$NOTES_FIXTURE/clock"
  export AGENT_LAND_CLOCK="$NOTES_FIXTURE/clock"
  printf '#!/bin/sh\necho "sleep $1" >>"$NOTES_FIXTURE/calls.log"\necho $(($(cat "$AGENT_LAND_CLOCK") + $1)) >"$AGENT_LAND_CLOCK"\n' >"$SANDBOX/bin/sleep"
}

# A PR opened and pushed to in the same second got two pull_request runs on one head; concurrency
# cancelled the older, whose gate failed on its cancelled needs and whose matrix job, cancelled before
# it expanded, kept its template name, so gh still listed it after the newer run went green
# (dotfiles#2437 runs 44346646978 and 44346649779, 2026-11-18, ar-3095).
TWIN_CANCELLED='[{"name":"fast tier (${{ matrix.tier }} ${{ matrix.shard }})","bucket":"cancel","workflow":"shell tests"}]'
twin_entry() { printf '{"name":"%s","workflowName":"%s","status":"COMPLETED","conclusion":"%s","detailsUrl":"https://github.com/o/r/actions/runs/%s/job/%s"}' "$@"; }   # <name> <workflow> <conclusion> <run> <job>
twin_rollup() { printf '{"statusCheckRollup":[%s]}\n' "$(IFS=,; echo "$*")" >"$NOTES_FIXTURE/checks.rollup"; }
TWIN_TEMPLATE=$(twin_entry 'fast tier (${{ matrix.tier }} ${{ matrix.shard }})' 'shell tests' CANCELLED 100 7)
TWIN_OLD_GATE=$(twin_entry gate 'shell tests' FAILURE 100 8)
TWIN_NEW_GATE=$(twin_entry gate 'shell tests' SUCCESS 101 9)
TWIN_NEW_FAST=$(twin_entry 'fast tier (unit 1)' 'shell tests' SUCCESS 101 10)

# The edit that adds the gate line re-runs Checks; a watch read seconds later still saw the old red,
# and unity-core-playground#2492 gave its landing slot back (2026-11-21, ar-3447).
STALE='[{"name":"Checks","bucket":"fail","workflow":"Checks","event":"pull_request","completedAt":"2026-11-21T15:05:34Z"}]'

# The Item-line edit re-ran Checks while the gate-line edit's run was still cancelling: the re-run opened
# 28s before the cancelled run's aggregate Checks failed, so only its run id says it is newer
# (unity-core-playground#3108, 2026-11-21 22:25 local, so 06:25Z on the 22nd, ar-2940).
STALE_LINKED='[{"name":"Checks","bucket":"fail","workflow":"Checks","event":"pull_request","completedAt":"2026-11-22T06:26:12Z","link":"https://github.com/o/r/actions/runs/44993658091/job/137120075783"}]'

# loose gate: a row a phase's item filed is the plan's work (planning.md, Found work:), so the phase lands only once
# a phase line takes it. ship files ar-77 (inbox-triage, #from/ship) and ar-78 (a direct add); ar-79 is another
# item's, ar-80 a phase row of a chain, ar-81 closed and ar-82 the human's, so none of those holds it.
loose_fixture() {
  printf '%s\n' '# plan' '' '## Phases' '' '- [x] 1. first (#1)' '- [ ] 2. last' >"$PLAN"
  "$SANDBOX/bin/agent-queue" set ship "plan=$PLAN" >/dev/null
  jq -nc '{action: "filed", id: "ar-77", lane: "agent", by: "inbox-triage", to: "agent-runtime", text: "the blocker #from/ship #size/s"},
    {action: "added", id: "ar-78", lane: "agent", by: "ship", to: "agent-runtime", text: "a second blocker"},
    {action: "filed", id: "ar-79", lane: "agent", by: "inbox-triage", to: "agent-runtime", text: "not ours #from/shipper"},
    {action: "added", id: "ar-80", lane: "agent", by: "ship", to: "agent-runtime", text: "a phase row"},
    {action: "added", id: "ar-81", lane: "agent", by: "ship", to: "agent-runtime", text: "closed already"},
    {action: "added", id: "ar-82", lane: "human", by: "ship", to: "agent-runtime", text: "the human'"'"'s"},
    {action: "added", lane: "agent", by: "ship", text: "an outbox add has no id"}' >"$NOTES_FIXTURE/log.jsonl"
  jq -n '{rows: [{project: "agent-runtime", owner: "agent", id: "ar-77", state: "open"},
    {project: "agent-runtime", owner: "agent", id: "ar-78", state: "open"},
    {project: "agent-runtime", owner: "agent", id: "ar-79", state: "open"},
    {project: "agent-runtime", owner: "agent", id: "ar-80", state: "open", details: ["Phase 3 of the plan /x/other.md: three."]},
    {project: "agent-runtime", owner: "human", id: "ar-82", state: "open"}],
    done: [{project: "agent-runtime", owner: "agent", id: "ar-81", state: "done"}]}' >"$NOTES_FIXTURE/board.json"
}

# repo_map -> a registry where o/r's checkout is the project `tools` and `level` is a game inside repo `game`
repo_map() {
  export PROJECT_MAP_FILE="$SANDBOX/map.json"
  jq -n '{paths: {"/x/r": "tools", "/x/game": "game"}, trackers: {level: {repo: "game", path: "Assets/Level"}, tools: {}}}' >"$PROJECT_MAP_FILE"
}

# untouched <slug> -> asserts nothing past the refusal ran: no body edit, check, merge or board write, and the item has no PR
untouched() {
  run grep -c 'pr edit\|pr checks\|pr merge' "$LOG"
  assert_output 0
  run board_calls
  assert_output ''
  run agent-queue show "$1" --json
  assert_equal "$(jq -r '.state + " " + (.pr // "")' <<<"$output")" 'running '
  run grep -c '^Item:' "$NOTES_FIXTURE/body"
  assert_output 0
}

# real_notes_board -- the built notes, and a game project with one epic (gm-1): sets $dir. Skips with no NOTES_BIN.
real_notes_board() {
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  dir="$HOME/.notes/lab/projects/current/game"
  mkdir -p "$dir" "$HOME/.config/notes"
  : >"$dir/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# game' '' 'Version: v1.0.0 #beta' '' '## Inbox' '' '## Tasks' '' '- [ ] epic(menu): live menus #size/xl <!-- id:gm-1 -->' >"$dir/README.md"
  export PROJECT_MAP_FILE="$SANDBOX/map.json" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  export AGENT_QUEUE_PROJECT_MAP="$PROJECT_MAP_FILE"
  unset NOTES_PROFILE
  jq -n '{paths: {"/x/game": "game"}, trackers: {game: {code: "gm", lab: "personal"}}}' >"$PROJECT_MAP_FILE"
}

# A Forgejo PR: curl answers the Forgejo API for o/r from the same fixtures gh reads (state, body,
# head.oid, merge.oid); fj.status is the head's statuses, every post (one green check by default; page N>1
# is fj.status.N, else none), and
# fj.files the changed files. Each call logs as "curl METHOD <path under repos/o/r/> [data]".
forgejo() {
  export SO_FORGEJO_HOSTS=forgejo.example SO_RBW="$SANDBOX/bin/rbw"
  printf '#!/usr/bin/env bash\necho tok\n' >"$SANDBOX/bin/rbw"
  cat >"$SANDBOX/bin/curl" <<'EOF'
#!/usr/bin/env bash
F=$NOTES_FIXTURE
# fj.user.none: Forgejo has no user named as the owner (404 with its message); fj.user.proxy404: a bare 404; fj.user.403; fj.user.down: the lookup gets no answer.
# The lookup is public: it sends no token, so it is answered before the token check.
case "${*: -1}" in https://forgejo.example/api/v1/users/*)
  printf 'curl GET users/%s\n' "${*: -1}" | sed 's#https://forgejo.example/api/v1/users/##' >>"$F/calls.log"
  [ ! -f "$F/fj.user.down" ] || exit 7
  if [ -f "$F/fj.user.none" ]; then printf '{"message":"user does not exist [uid: 0, name: o]"}\n404\n'
  elif [ -f "$F/fj.user.proxy404" ]; then printf 'not found\n404\n'
  elif [ -f "$F/fj.user.403" ]; then printf '{"message":"token scope"}\n403\n'
  else printf '{"login":"o"}\n200\n'; fi
  exit 0 ;; esac
grep -q 'Authorization: token tok' || { echo 'curl: no token on stdin' >&2; exit 2; }
url=${*: -1} method=GET data=''
while [ $# -gt 1 ]; do
  case "$1" in -X) method=$2 && shift ;; --data-binary) data=$2 && shift ;; esac
  shift
done
path=${url#https://forgejo.example/api/v1/repos/o/r/}
path=${path#https://forgejo.example/api/v1/repos/o/hc/}
path=${path#https://forgejo.example/api/v1/repos/}
printf 'curl %s %s%s\n' "$method" "$path" "${data:+ $data}" >>"$F/calls.log"
case "$method $path" in
'GET pulls/42')
  jq -n --arg st "$(cat "$F/state")" --arg body "$(cat "$F/body")" --arg h "$(cat "$F/head.oid" 2>/dev/null || echo 0123456789abcdef)" \
    --arg m "$(cat "$F/merge.oid" 2>/dev/null || echo fedcba9876543210fedcba9876543210fedcba98)" \
    '{number: 42, state: (if $st == "OPEN" then "open" else "closed" end), merged: ($st == "MERGED"), body: $body,
      base: {ref: "main", repo: {full_name: "o/r"}}, head: {sha: $h, ref: "pr-42", repo: {full_name: "o/r"}},
      html_url: "https://forgejo.example/o/r/pulls/42", mergeable: true,
      merge_commit_sha: (if $st == "MERGED" then $m else null end)}' ;;
# fj.gate: the next N body edits are refused by the CrowdSec bouncer in front of Forgejo, a plain
# "Forbidden" with --fail-with-body's exit 22, before Forgejo sees them
'PATCH pulls/42') n=$(cat "$F/fj.gate" 2>/dev/null || echo 0)
  [ "$n" -eq 0 ] || { echo $((n - 1)) >"$F/fj.gate"; echo Forbidden; echo 'curl: (22) The requested URL returned error: 403' >&2; exit 22; }
  jq -j .body <<<"$data" >"$F/body" && echo '{}' ;;
# fj.status.gate: the next N status reads are refused by the bouncer, a plain "Forbidden"
# fj.status.reset: the next status read loses its connection, once
# fj.status.once: the statuses the next read answers, once (a pending one would hold fj_wait_checks to its deadline)
'GET commits/'*'/statuses'*) n=$(cat "$F/fj.status.gate" 2>/dev/null || echo 0)
  [ "$n" -eq 0 ] || { echo $((n - 1)) >"$F/fj.status.gate"; echo Forbidden; echo 'curl: (22) The requested URL returned error: 403' >&2; exit 22; }
  [ ! -f "$F/fj.status.reset" ] || { rm "$F/fj.status.reset"; echo 'curl: (56) Recv failure: Connection reset by peer' >&2; exit 56; }
  pg=${path##*page=}
  [ "$pg" = 1 ] || { cat "$F/fj.status.$pg" 2>/dev/null || echo '[]'; exit 0; }
  [ ! -f "$F/fj.status.once" ] || { cat "$F/fj.status.once"; rm "$F/fj.status.once"; exit 0; }
  cat "$F/fj.status" 2>/dev/null || echo '[{"id":1,"status":"success","context":"checks / test","target_url":"/o/r/actions/runs/1/jobs/0"}]' ;;
# fj.refuse: the merge is refused, its JSON reason on stdout as --fail-with-body prints it
'POST pulls/42/merge') [ ! -f "$F/fj.refuse" ] || { cat "$F/fj.refuse"; echo 'curl: (22) The requested URL returned error: 405' >&2; exit 22; }
  cp "$F/merged.state" "$F/state" ;;
# fj.mirror.refuse: a mirror-sync POST is refused, its JSON reason on stdout as --fail-with-body prints it
'POST mirror-sync') [ ! -f "$F/fj.mirror.refuse" ] || { cat "$F/fj.mirror.refuse"; echo 'curl: (22) The requested URL returned error: 403' >&2; exit 22; } ;;
# fj.mirror.lacks: the mirror's next N reads of a commit find none (a 404); then it has it
'GET git/commits/'*) n=$(cat "$F/fj.mirror.lacks" 2>/dev/null || echo 0)
  [ "$n" -eq 0 ] || { echo $((n - 1)) >"$F/fj.mirror.lacks"; echo '{"message":"object does not exist"}'; echo 'curl: (22) The requested URL returned error: 404' >&2; exit 22; }
  echo '{}' ;;
# fj.protections.403: the token is no repo admin, so the rules read is refused (home-config, ar-10593)
'GET branch_protections') [ ! -f "$F/fj.protections.403" ] || { echo '{"message":"user should be an owner or a collaborator with admin write of a repository"}'; echo 'curl: (22) The requested URL returned error: 403' >&2; exit 22; }
  cat "$F/fj.protections" 2>/dev/null || echo '[]' ;;
# fj.branch: the base's own branch read, which needs no admin; fj.branch.fail: it fails too
'GET branches/'*) [ ! -f "$F/fj.branch.fail" ] || { echo 'curl: (7) Failed to connect' >&2; exit 7; }
  cat "$F/fj.branch" 2>/dev/null || echo '{"name":"main","protected":false,"enable_status_check":false}' ;;
# fj.prior.json: an earlier Forgejo PR, #1641 (in o/r or o/hc), that the item records
'GET pulls/1641') cat "$F/fj.prior.json" ;;
# fj.search.json: the owner's open PRs (page 1; later pages none); fj.search.fail: the search fails;
# fj.search.bad400: a 400; fj.search.timeout: a search whose query holds the field it names (page=1 when empty; owner=me, page=2)
# gets no answer in time, curl's --max-time exit 28 with no body
'GET issues/search'*) if [ -f "$F/fj.search.timeout" ] && [[ "$path&" == *"$(grep . "$F/fj.search.timeout" || echo page=1)&"* ]]; then
    echo 'curl: (28) Operation timed out after 30002 milliseconds with 0 bytes received' >&2; exit 28
  fi
  [ ! -f "$F/fj.search.fail" ] || { echo '{"message":"search unavailable"}'; echo 'curl: (22) The requested URL returned error: 500' >&2; exit 22; }
  [ ! -f "$F/fj.search.bad400" ] || { echo '{"message":"invalid limit"}'; echo 'curl: (22) The requested URL returned error: 400' >&2; exit 22; }
  [ "${path##*page=}" = 1 ] || { echo '[]'; exit 0; }
  cat "$F/fj.search.json" 2>/dev/null || echo '[]' ;;
'GET pulls/42/files'*) cat "$F/fj.files" 2>/dev/null || echo '[{"filename":"a.sh"}]' ;;
*) echo "curl: (22) The requested URL returned error: 404" >&2 && exit 22 ;;
esac
EOF
  chmod +x "$SANDBOX/bin/rbw" "$SANDBOX/bin/curl"
}

# sub_fixture: real git, no stubs. A superproject on branch pr pins sub at c1 with its checkout there,
# then merges a main that pins c2, a commit pushed to sub's origin only after sub was cloned, so the
# move has to fetch it, as a merge of a busy base does. PRE is the head before that merge. c1 brings
# a.txt, so a test can dirty the checkout.
sub_fixture() {
  export PATH="${PATH#"$SANDBOX/bin:"}"
  # file:// submodules are refused by default since git 2.38.1; this sandbox is all local.
  export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=protocol.file.allow GIT_CONFIG_VALUE_0=always
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
  local w="$SANDBOX/subwork"
  git init -q --bare -b main "$SANDBOX/sub.git"
  git clone -q "$SANDBOX/sub.git" "$w" 2>/dev/null
  echo one >"$w/a.txt" && git -C "$w" add a.txt && git -C "$w" commit -q -m c1
  C1=$(git -C "$w" rev-parse HEAD)
  git -C "$w" push -q origin main
  SUP="$SANDBOX/super"
  git init -q -b main "$SUP"
  cd "$SUP"
  git submodule add -q "$SANDBOX/sub.git" sub
  # Detached, as `git submodule update --init` (wt new) leaves every agent worktree's checkout.
  git -C sub checkout -q --detach
  git commit -q -m 'sub at c1'
  git -C "$w" commit -q --allow-empty -m c2
  C2=$(git -C "$w" rev-parse HEAD)
  git -C "$w" push -q origin main
  git checkout -q -b pr
  git commit -q --allow-empty -m 'pr work'
  PRE=$(git rev-parse HEAD)
  git update-index --cacheinfo "160000,$C2,sub"
  git commit -q -m 'sub at c2'
  git branch -q -f main HEAD
  git reset -q --hard "$PRE"
  [ "$(git -C sub rev-parse HEAD)" = "$C1" ]
  export C1 C2 PRE SUP
}

# gate_alone <landing json> <name> [word...]: one gate of the shipped agent-land over this checkout (fleet src/land/run/one.rs).
gate_alone() { "$LAND" store gate -- "${@:2}" <<<"$1"; }

follow() { git merge -q --no-edit main && gate_alone '{}' submodules "$PRE"; }

# lock_busy <verb> <n>: the sandbox agent-queue answers its next <n> <verb> calls with exit 75, what
# the real one exits when its lock wait runs out, then runs for real.
lock_busy() {
  export FLEET_TOOL_STUBS="$SANDBOX/bin"   # the gates call the queue in process (kept.rs)
  mv "$SANDBOX/bin/agent-queue" "$SANDBOX/bin/agent-queue.real"
  cat >"$SANDBOX/bin/agent-queue" <<EOS
#!/usr/bin/env bash
if [ "\$1" = "$1" ]; then
  n=\$(cat "$SANDBOX/busy.n" 2>/dev/null || echo $2)
  if [ "\$n" -gt 0 ]; then
    echo \$((n - 1)) >"$SANDBOX/busy.n"
    echo "agent-queue: the queue is locked by another writer" >&2
    exit 75
  fi
fi
exec "$SANDBOX/bin/agent-queue.real" "\$@"
EOS
  chmod +x "$SANDBOX/bin/agent-queue"
}

# --- validate gate: critical work merges only on a second agent's pass (ar-1689) ---

# fm <slug> <key: value>... -> those header lines added to the queue item's file
fm() {
  local f; f=$(ls "$AGENT_QUEUE_DIR"/*/*-"$1".md); shift
  for kv in "$@"; do sed -i "0,/^---\$/s//$kv\n---/" "$f"; done
}
# vitem <slug> <author> [key: value]... -> a running validate item for <author>
vitem() {
  local s=$1 a=$2; shift 2
  mkdir -p "$AGENT_QUEUE_DIR/running"
  printf 'slug: %s\nproject: dotfiles\nmode: oneshot\npriority: high\nfrom: auto:validate\nagent: claude\ntags: validate\nafter: %s\nqueued: 2026-11-03T10:00:00Z\nstarted: 2026-11-03T10:00:00Z\n---\nreview\n' "$s" "$a" >"$AGENT_QUEUE_DIR/running/20261103-100000-$s.md"
  [ $# -eq 0 ] || fm "$s" "$@"
}
merges() { grep -c 'pr merge' "$LOG" || true; }
# review_json <state> <description> -> the head's one commit status, in pr-ci.sh's REVIEW_CONTEXT
review_json() {
  jq -nc --arg s "$1" --arg d "$2" --arg c "$(sed -n 's/^export REVIEW_CONTEXT=//p' "$REPO_ROOT/.local/lib/pr-ci.sh")" \
    '[{state: $s, context: $c, description: $d}]' >"$NOTES_FIXTURE/review.json"
}
