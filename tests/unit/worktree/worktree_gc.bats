#!/usr/bin/env bats
# worktree.sh, when a worktree is safe to delete: merged PRs, pinning processes, gc, holds, husks and reap.
# One of the tests/unit/worktree/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# ── Squash merges, editors, submodule worktrees, and reaping with submodules ─

# A worktree with one local commit and no upstream, its origin renamed to a GitHub URL so
# `agent-core wt merged-pr-heads` reads the store under me/repo. Pushes are done before the rename.
make_squash_candidate() {
  make_repo
  git -C "$MAIN" worktree add --quiet --no-track "$WT_ROOT/repo-agent-1" -b feat/x origin/main
  printf 'work\n' > "$WT_ROOT/repo-agent-1/file.txt"
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -am work
  git -C "$MAIN" remote set-url origin https://github.com/me/repo.git
  HEAD_OID=$(git -C "$WT_ROOT/repo-agent-1" rev-parse HEAD)
  export HEAD_OID
}

# trunk_moves -- one commit on origin/main that touches other.txt, fetched into $MAIN. The
# squash candidate's origin is a GitHub URL by then, so it is pointed back for the push.
trunk_moves() {
  git -C "$MAIN" remote set-url origin "$ORIGIN"
  printf 'trunk\n' > "$MAIN/other.txt"
  git -C "$MAIN" add other.txt
  git -C "$MAIN" commit --quiet -m trunk
  git -C "$MAIN" push --quiet origin main
  git -C "$MAIN" remote set-url origin https://github.com/me/repo.git
}

# The home-config shape: a Forgejo-canonical checkout (it commits the mirror marker) whose
# origin is the GitHub mirror and whose `forgejo` remote is the forge, so its PRs are in the
# store under git.example.test/me/repo.
make_forgejo_candidate() {
  make_squash_candidate
  mkdir -p "$WT_ROOT/repo-agent-1/.forgejo/workflows"
  : > "$WT_ROOT/repo-agent-1/.forgejo/workflows/mirror-to-github.yaml"
  git -C "$WT_ROOT/repo-agent-1" add .forgejo
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -m marker
  HEAD_OID=$(git -C "$WT_ROOT/repo-agent-1" rev-parse HEAD)
  git -C "$MAIN" remote add forgejo https://git.example.test/me/repo.git
  export SO_FORGEJO_HOSTS=git.example.test HEAD_OID
}

# queue_item <state> <slug> <session> [body] [host] -- one agent-queue item file in the sandbox store; no `host:` line without [host].
queue_item() {
  mkdir -p "$HOME/.agent/queue/$1"
  printf 'slug: %s\n%ssession: %s\n---\n%s\n' "$2" "${5:+host: $5$'\n'}" "$3" "${4:-task}" > "$HOME/.agent/queue/$1/20261117-000000-$2.md"
}

# -- the hold: a slot cut by `new` is git-locked until `reap` frees it --

held_slot() {
  make_repo
  SLOT="$WT_ROOT/repo-agent-1"
  agent-core wt prepare "$MAIN" "$SLOT" 1 fresh 2>/dev/null
}

@test "a squash-merged branch whose PR head is this HEAD is reapable" {
  make_squash_candidate
  merged_in_store "$HEAD_OID"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output ''
}

@test "a commit made AFTER the merged PR's head still pins the worktree" {
  make_squash_candidate
  merged_in_store "$HEAD_OID"
  printf 'more\n' > "$WT_ROOT/repo-agent-1/file.txt"
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -am more
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "no merged PR for the branch pins the worktree" {
  make_squash_candidate
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "a squash-merged branch that only merged the trunk since its PR is reapable" {
  make_squash_candidate
  merged_in_store "$HEAD_OID"
  trunk_moves
  git -C "$WT_ROOT/repo-agent-1" merge --quiet --no-edit origin/main
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output ''
}

@test "an edit made inside a merge after the PR pins the worktree" {
  # The merge's own change is on this disk only; --cc shows it, a clean merge shows nothing.
  make_squash_candidate
  merged_in_store "$HEAD_OID"
  trunk_moves
  git -C "$WT_ROOT/repo-agent-1" merge --quiet --no-edit --no-commit origin/main
  printf 'resolved by hand\n' > "$WT_ROOT/repo-agent-1/file.txt"
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -am 'merge with an edit'
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "a merge that brings in a local-only commit after the PR pins the worktree" {
  make_squash_candidate
  merged_in_store "$HEAD_OID"
  git -C "$WT_ROOT/repo-agent-1" switch --quiet -c side origin/main
  printf 'side\n' > "$WT_ROOT/repo-agent-1/side.txt"
  git -C "$WT_ROOT/repo-agent-1" add side.txt
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -m side
  git -C "$WT_ROOT/repo-agent-1" switch --quiet feat/x
  git -C "$WT_ROOT/repo-agent-1" merge --quiet --no-edit side
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "the head pass reads a diff-tree that fails as not clean" {
  make_squash_candidate
  merged_in_store "$HEAD_OID"
  trunk_moves
  git -C "$WT_ROOT/repo-agent-1" merge --quiet --no-edit origin/main
  run agent-core wt landed "$WT_ROOT/repo-agent-1" origin/main
  assert_success
  # a git whose diff-tree fails is a stub ahead on PATH; rev-list and the rest pass through
  local real
  real=$(command -v git)
  mkdir -p "$SANDBOX/failbin"
  printf '#!/usr/bin/env bash\nfor a in "$@"; do [ "$a" = diff-tree ] && exit 128; done\nexec %q "$@"\n' "$real" > "$SANDBOX/failbin/git"
  chmod +x "$SANDBOX/failbin/git"
  PATH="$SANDBOX/failbin:$PATH" run agent-core wt landed "$WT_ROOT/repo-agent-1" origin/main
  assert_failure
}

@test "a merged PR whose head is not an oid pins the worktree and reaches git as no rev" {
  make_squash_candidate
  merged_in_store --all
  run agent-core wt merged-pr-heads "$WT_ROOT/repo-agent-1" feat/x
  assert_output ''
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "a Forgejo-canonical branch merged on Forgejo is reapable: the store is read under the forge, not the mirror" {
  make_forgejo_candidate
  merged_in_store "$HEAD_OID" git.example.test/me/repo
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output ''
  run grep -c '^schedules-sync prs me/repo ' "$SS_FIXTURE/calls.log"
  assert_output 0
  run grep -c 'pr list' "$GH_FIXTURE/calls.log"
  assert_output 0
}

@test "negative control: a merge the store holds only under the GitHub mirror's key pins a Forgejo-canonical tree" {
  make_forgejo_candidate
  merged_in_store "$HEAD_OID" me/repo
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "a Forgejo PR the store first read after its branch was deleted (no branch) is reapable by its head" {
  make_forgejo_candidate
  # the head pass reads every repo's store (`prs all`), Forgejo's rows among them
  ss_answer prs.all.out "$(printf '[{"number":7,"branch":null,"state":"MERGED","head_sha":"%s"}]' "$HEAD_OID")"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output ''
  # negative control: a branchless merged PR whose head is another commit is not this tree's
  ss_answer prs.all.out '[{"number":7,"branch":null,"state":"MERGED","head_sha":"0000000000000000000000000000000000000000"}]'
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "a detached tree at a merged PR's head is reapable, whichever repo's store holds the PR, and a later commit pins it" {
  # A review checkout (`gh pr checkout --detach`) has no branch; the PR it checked out may be another
  # repo's, when the review was cut in the wrong slot (2026-12-08: two such trees, archived as 160 MB bundles).
  make_squash_candidate
  git -C "$WT_ROOT/repo-agent-1" switch --quiet --detach
  # NEGATIVE CONTROL: no merged PR, or a merged PR at another head, keeps it
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
  ss_answer prs.all.out '[{"number":9,"repo":"me/other","branch":"fix/y","state":"MERGED","head_sha":"0000000000000000000000000000000000000000"}]'
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
  # an open PR at this head is not landed either
  ss_answer prs.all.out "$(printf '[{"number":9,"repo":"me/other","branch":"fix/y","state":"OPEN","head_sha":"%s"}]' "$HEAD_OID")"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  # the PR merged, in another repo's store: landed
  ss_answer prs.all.out "$(printf '[{"number":9,"repo":"me/other","branch":"fix/y","state":"MERGED","head_sha":"%s"}]' "$HEAD_OID")"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output ''
  # a commit past the merged head is this tree's own work
  printf 'more\n' > "$WT_ROOT/repo-agent-1/file.txt"
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -am more
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "a validate tree cut from a PR head that took more commits before the squash merge is reapable, and its own commit pins it" {
  # 2026-12-13 razer (ar-9558): validate trees on their own agent-N branch at an early head of
  # another branch's PR read "no upstream" after the squash, since the merged head was a later commit.
  make_squash_candidate
  local later
  later=$(git -C "$MAIN" commit-tree -p "$HEAD_OID" -m 'pr goes on' "$HEAD_OID^{tree}")
  # NEGATIVE CONTROL: the same PR still open keeps it
  ss_answer prs.all.out "$(printf '[{"number":9,"branch":"agent-20-x","state":"OPEN","head_sha":"%s"}]' "$later")"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
  ss_answer prs.all.out "$(printf '[{"number":9,"branch":"agent-20-x","state":"MERGED","head_sha":"%s"}]' "$later")"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output ''
  # a commit made in the validate tree is in no PR
  printf 'more\n' > "$WT_ROOT/repo-agent-1/file.txt"
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -am more
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "the head pass never fetches a merged head a partial clone lacks from its promisor (ar-9783)" {
  # 2026-12-15 workstation: platform and unity-core are blob:none clones, so each of the store's
  # 16783 merged heads they lacked was fetched from GitHub, and agentctl@gc ran past its 3600s step.
  make_squash_candidate
  printf '#!/bin/sh\ntouch "%s/fetched"\nexit 1\n' "$SANDBOX" > "$SANDBOX/spy-upload-pack"
  chmod +x "$SANDBOX/spy-upload-pack"
  git -C "$MAIN" config core.repositoryformatversion 1
  git -C "$MAIN" config extensions.partialclone spy
  git -C "$MAIN" remote add spy "$ORIGIN"
  git -C "$MAIN" config remote.spy.promisor true
  # git runs uploadpack through sh, and the sandbox path has a space
  git -C "$MAIN" config remote.spy.uploadpack "'$SANDBOX/spy-upload-pack'"
  local absent=0123456789abcdef0123456789abcdef01234567
  # NEGATIVE CONTROL: a plain lookup of the absent head does fetch from the promisor
  run git -C "$MAIN" cat-file -e "$absent"
  assert_failure
  assert [ -e "$SANDBOX/fetched" ]
  rm "$SANDBOX/fetched"
  ss_answer prs.all.out "$(printf '[{"number":9,"repo":"me/other","state":"MERGED","head_sha":"%s"}]' "$absent")"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
  assert [ ! -e "$SANDBOX/fetched" ]
  # bundle-state's walk of a rev that is not HEAD
  run agent-core wt in-merged-pr "$MAIN" feat/x "$HEAD_OID"
  assert_failure
  assert [ ! -e "$SANDBOX/fetched" ]
  # a slot scan's one walk of every merged head (ar-9889: 2026-12-15, this walk lazy-fetched for 5h41m
  # inside a local `wt new`, so the dispatch kick waiting on it held the reap pass lock for 4h)
  run agent-core wt scan-warm "$SANDBOX/scan" "$MAIN"
  assert_success
  run grep -cxF "M	$MAIN" "$SANDBOX/scan"
  assert_output 1
  assert [ ! -e "$SANDBOX/fetched" ]
}

@test "every rev-list over merged heads on stdin goes through walk_heads (ar-9889)" {
  # #5883 added a walk while #5876 gave the walks then on main GIT_NO_LAZY_FETCH, and the new one
  # shipped without it. The one helper sets it, so a walk that bypasses it fails here.
  run grep -rnE --include='*.sh' '^[^#]*\bgit\b[^#]*rev-list[^#]*--stdin' "$REPO_ROOT/.local/src/tmux"
  assert_failure
  run grep -rnF -- '"--stdin"' "$REPO_ROOT/.local/src/fleet/src/wt"
  assert_success
  assert_equal "${#lines[@]}" 1
  assert_output --partial 'vec!["rev-list", "--ignore-missing", "--stdin"]'
}

@test "a walk over merged heads hands rev-list only the heads the repo holds, and fails when it cannot list them (ar-9905)" {
  # 2026-12-15: the playground clone has 2137 packs, and git rescans them for each head it lacks, so a
  # walk of the store's 16,937 heads took 380s; gc paid it once for the warm walk and once a tree.
  make_squash_candidate
  local absent=0123456789abcdef0123456789abcdef01234567 real
  real=$(command -v git)
  mkdir -p "$SANDBOX/spybin" "$SANDBOX/failbin"
  printf '#!/usr/bin/env bash\ncase " $* " in *" rev-list "*" --stdin "*) tee -a %q | %q "$@"; exit ;; esac\nexec %q "$@"\n' \
    "$SANDBOX/revs" "$real" "$real" > "$SANDBOX/spybin/git"
  printf '#!/usr/bin/env bash\ncase " $* " in *" cat-file "*) exit 128 ;; esac\nexec %q "$@"\n' "$real" > "$SANDBOX/failbin/git"
  chmod +x "$SANDBOX/spybin/git" "$SANDBOX/failbin/git"
  # every merged head, with no branch to narrow them: the work commit is held, the absent one is not
  ss_answer prs.all.out "$(printf '[{"number":8,"state":"MERGED","head_sha":"%s"},{"number":9,"state":"MERGED","head_sha":"%s"}]' "$absent" "$HEAD_OID")"
  # an exclusion keeps its ^, so the head pass still reads a rev in a merged head as landed; the
  # absent head never reaches git
  PATH="$SANDBOX/spybin:$PATH" run agent-core wt in-merged-pr "$MAIN" '' "$HEAD_OID"
  assert_success
  assert_equal "$(cat "$SANDBOX/revs")" "^$HEAD_OID"
  # a listing that fails is a failed walk, never an empty one that reads as landed
  PATH="$SANDBOX/failbin:$PATH" run agent-core wt in-merged-pr "$MAIN" '' "$HEAD_OID"
  assert_failure
  # NEGATIVE CONTROL: with the listing working, that same rev reads landed
  run agent-core wt in-merged-pr "$MAIN" '' "$HEAD_OID"
  assert_success
}

@test "a slot scan and a gc read every repo's merged PRs once, not once a tree (ar-9172)" {
  # 2026-12-12: the store is 11 MB on a worker and the slot scan read it once per held tree, so a
  # remote `wt new` ran past fleet-dispatch's 90s ssh deadline. Three trees with unpushed work: the
  # first two are not merged, the third is a merged PR's head.
  make_repo
  local n
  for n in 1 2 3; do
    git -C "$MAIN" worktree add --quiet --no-track "$WT_ROOT/repo-agent-$n" -b "feat/x$n" origin/main
    printf 'work %s\n' "$n" > "$WT_ROOT/repo-agent-$n/file.txt"
    git -C "$WT_ROOT/repo-agent-$n" commit --quiet -am "work $n"
  done
  printf 'more\n' >> "$WT_ROOT/repo-agent-3/file.txt" # two held commits, so the held join matches each
  git -C "$WT_ROOT/repo-agent-3" commit --quiet -am "work 3b"
  ss_answer prs.all.out "$(printf '[{"number":9,"state":"MERGED","head_sha":"%s"}]' "$(git -C "$WT_ROOT/repo-agent-3" rev-parse HEAD)")"
  run agent-core wt next-slot repo "$MAIN"
  assert_success
  assert_output "3${PANEL_TAB}recycle"
  run grep -c '^schedules-sync prs all ' "$SS_FIXTURE/calls.log"
  assert_output 1
  : > "$SS_FIXTURE/calls.log"
  run cmd_gc -n --tsv "$MAIN"
  assert_success
  assert_line --regexp $'^held\tkept\trepo-agent-1\t'
  assert_line --regexp $'^held\tkept\trepo-agent-2\t'
  assert_line --regexp $'^landed\twould reap\trepo-agent-3\t'
  run grep -c '^schedules-sync prs all ' "$SS_FIXTURE/calls.log"
  assert_output 1
  # a partial read (a stale repo: exit 1 with rows) is kept for the scan
  ss_answer prs.all.rc 1
  : > "$SS_FIXTURE/calls.log"
  run agent-core wt next-slot repo "$MAIN"
  assert_output "3${PANEL_TAB}recycle"
  run grep -c '^schedules-sync prs all ' "$SS_FIXTURE/calls.log"
  assert_output 1
  # NEGATIVE CONTROL: a read that failed with no rows is not kept, so each tree reads again
  ss_answer prs.all.out ''
  ss_answer prs.all.rc 3
  : > "$SS_FIXTURE/calls.log"
  run cmd_gc -n --tsv "$MAIN"
  assert_line --regexp $'^held\tkept\trepo-agent-3\t'
  run grep -c '^schedules-sync prs all ' "$SS_FIXTURE/calls.log"
  assert_output 4
}

@test "a slot scan and a gc rule out a tree with unmerged work by one walk a scan, no branch read (ar-9795)" {
  # 2026-12-15: on hp-victus each held tree that reached the head pass read the store by branch and
  # walked HEAD against all 16,796 merged heads, 13s of every parallel `wt new` scan. Trees 1 and 2
  # hold a commit in no merged PR; tree 3 is a two-commit merged PR's head plus a clean merge of the trunk.
  make_repo
  local n
  for n in 1 2 3; do
    git -C "$MAIN" worktree add --quiet --no-track "$WT_ROOT/repo-agent-$n" -b "feat/x$n" origin/main
    printf 'work %s\n' "$n" > "$WT_ROOT/repo-agent-$n/file.txt"
    git -C "$WT_ROOT/repo-agent-$n" commit --quiet -am "work $n"
  done
  printf 'more\n' >> "$WT_ROOT/repo-agent-3/file.txt" # two held commits, so the held join matches each
  git -C "$WT_ROOT/repo-agent-3" commit --quiet -am "work 3b"
  ss_answer prs.all.out "$(printf '[{"number":9,"state":"MERGED","head_sha":"%s"}]' "$(git -C "$WT_ROOT/repo-agent-3" rev-parse HEAD)")"
  git -C "$MAIN" remote set-url origin https://github.com/me/repo.git
  trunk_moves
  git -C "$WT_ROOT/repo-agent-3" merge --quiet --no-edit origin/main
  ss_answer prs.me_repo.out '[]'
  run agent-core wt next-slot repo "$MAIN"
  assert_success
  assert_output "3${PANEL_TAB}recycle"
  # only tree 3, which the walk could not rule out, read the store by branch
  run grep -c '^schedules-sync prs me/repo ' "$SS_FIXTURE/calls.log"
  assert_output 1
  : > "$SS_FIXTURE/calls.log"
  run cmd_gc -n --tsv "$MAIN"
  assert_success
  assert_line --regexp $'^held\tkept\trepo-agent-1\t.*not merged'
  assert_line --regexp $'^held\tkept\trepo-agent-2\t.*not merged'
  assert_line --regexp $'^landed\twould reap\trepo-agent-3\t'
  run grep -c '^schedules-sync prs me/repo ' "$SS_FIXTURE/calls.log"
  assert_output 1
  # NEGATIVE CONTROL: outside a scan nothing was walked, so the tree takes the branch read and the full walk
  : > "$SS_FIXTURE/calls.log"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
  run grep -c '^schedules-sync prs me/repo ' "$SS_FIXTURE/calls.log"
  assert_output 1
}

@test "a stale repo in the store does not hide another repo's merge from a detached tree, and a store that cannot answer pins it" {
  make_squash_candidate
  git -C "$WT_ROOT/repo-agent-1" switch --quiet --detach
  # `prs all` exits 1 naming a stale repo and still prints every repo's rows: a merged row stays true
  ss_answer prs.all.out "$(printf '[{"number":9,"state":"MERGED","head_sha":"%s"}]' "$HEAD_OID")"
  ss_answer prs.all.rc 1
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output ''
  # NEGATIVE CONTROL: a store that prints nothing (or fails otherwise) keeps the tree
  ss_answer prs.all.out ''
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
  ss_answer prs.all.out "$(printf '[{"number":9,"state":"MERGED","head_sha":"%s"}]' "$HEAD_OID")"
  ss_answer prs.all.rc 2
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "a PR the store holds closed unmerged, or none at all, pins the worktree" {
  make_forgejo_candidate
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
  merged_in_store "$HEAD_OID" git.example.test/me/repo CLOSED
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "a store that cannot answer (stale or unlisted) pins the worktree, though it holds the merge" {
  make_squash_candidate
  merged_in_store "$HEAD_OID"
  ss_answer prs.rc 1
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
  ss_answer prs.rc 3
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'not merged'
}

@test "a Unity editor with the worktree open pins it" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  printf '#!/bin/sh\necho "Unity /opt/Unity/Editor/Unity -projectPath %s -logFile x"\n' "$WT_ROOT/repo-agent-1" > "$SANDBOX/bin/ps"
  chmod +x "$SANDBOX/bin/ps"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output 'a Unity editor has it open'
}

@test "a running process inside the worktree pins it" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  export WT_PROC_ROOT="$SANDBOX/proc"
  mkdir -p "$WT_PROC_ROOT/100" "$WT_PROC_ROOT/200" "$WT_PROC_ROOT/300"
  ln -s "$SANDBOX" "$WT_PROC_ROOT/100/cwd"
  ln -s "$WT_ROOT/repo-agent-10" "$WT_PROC_ROOT/200/cwd"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_success

  ln -s "$WT_ROOT/repo-agent-1/Assets/Tests" "$WT_PROC_ROOT/300/cwd"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output 'a running process is inside it'
}

@test "an editor on ANOTHER project does not pin the worktree" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  printf '#!/bin/sh\necho "unityhub-unity-editor-6000 x -projectpath %s"\n' "$WT_ROOT/repo-agent-10" > "$SANDBOX/bin/ps"
  chmod +x "$SANDBOX/bin/ps"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_success
}

@test "a worktree of its own submodule pins the worktree" {
  # That worktree's git dir lives in this one's .git/modules; removing this one orphans it.
  make_drifted_submodule
  git -C "$WT/sub" worktree add --quiet "$SANDBOX/sub-wt" -b side
  run agent-core wt reap-reason "$WT"
  assert_failure
  assert_output --partial 'a submodule worktree lives off it'
}

@test "a pushed submodule worktree whose dir is gone does not pin the worktree" {
  # git marks it prunable; nothing is left but its HEAD, and that is on origin (ar-232).
  make_drifted_submodule
  git -C "$WT/sub" worktree add --quiet "$SANDBOX/sub-wt" -b side
  rm -rf "$SANDBOX/sub-wt"
  run agent-core wt bundle-refusal "$WT"
  assert_failure
  run agent-core wt reap-reason "$WT"
  assert_success
}

@test "an unpushed submodule worktree whose dir is gone still pins the worktree" {
  # Its commit lives only in this tree's .git/modules, so removing the tree loses it.
  make_drifted_submodule
  git -C "$WT/sub" worktree add --quiet "$SANDBOX/sub-wt" -b side
  git -C "$SANDBOX/sub-wt" commit --quiet --allow-empty -m local
  rm -rf "$SANDBOX/sub-wt"
  run agent-core wt reap-reason "$WT"
  assert_failure
  assert_output --partial "a submodule worktree lives off it: $SANDBOX/sub-wt (its dir is gone"
}

@test "gc judges a submodule's worktree before the tree its git dir lives in" {
  # Reaping it first frees the superproject tree in the same pass.
  mkdir -p "$WT_ROOT/aa-super" "$WT_ROOT/zz-sub"
  printf 'gitdir: %s/.git/worktrees/x/modules/sub/worktrees/zz-sub\n' "$SANDBOX" > "$WT_ROOT/zz-sub/.git"
  printf 'apps\n' > "$WT_ROOT/aa-super/keep.txt"
  run cmd_gc -n
  assert_line --index 0 --partial 'zz-sub'
  assert_line --index 1 --partial 'aa-super'
}

@test "gc judges a dot-prefixed worktree" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/.repo-agent-1" -b dotted
  run cmd_gc -n
  assert_success
  assert_output --partial '.repo-agent-1'
  assert_output --partial '1 of 1 reapable'
}

@test "gc keeps a dot-prefixed worktree whose session is live under the dotless name" {
  # panel_session_name strips the leading dot, so the session is repo-agent-1, not .repo-agent-1.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/.repo-agent-1" -b dotted
  live_session repo-agent-1
  run cmd_gc
  assert_output --partial 'its tmux session is live'
  [ -d "$WT_ROOT/.repo-agent-1" ]
}

@test "gc leaves a dot dir that is no worktree alone, even one holding only caches" {
  # .preview and .xdg-agent18 are tools' dirs; a cache-only one would read as a reapable husk.
  mkdir -p "$WT_ROOT/.preview/Library" "$WT_ROOT/.xdg-agent18/Logs"
  run cmd_gc
  assert_output --partial 'no worktrees to consider'
  [ -d "$WT_ROOT/.preview/Library" ]
  [ -d "$WT_ROOT/.xdg-agent18/Logs" ]
  # Nor one holding a clone: its .git is a directory, a main checkout, not a worktree.
  mkdir -p "$WT_ROOT/.clone/.git"
  run cmd_gc
  assert_output --partial 'no worktrees to consider'
}

# ── gc state words: README "Worktree states" ─────────────────────────────────
@test "gc classifies dirty and unpushed trees as held, a symlink as not-a-worktree, and ignores a loose file" {
  # The negative control: nothing here is reapable, so a real (not dry) pass must remove none.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b dirty
  printf 'edit\n' > "$WT_ROOT/repo-agent-1/file.txt"
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-2" -b unpushed
  git -C "$WT_ROOT/repo-agent-2" commit --quiet --allow-empty -m local
  ln -s "$MAIN" "$WT_ROOT/repo"
  printf 'notes\n' > "$WT_ROOT/loose.txt"
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^held\tkept\trepo-agent-1\t[^\t]+\tdirty'
  assert_line --regexp $'^held\tkept\trepo-agent-2\t[^\t]+\tnot merged'
  assert_line --regexp $'^not-a-worktree\tskipped\trepo\t[^\t]+\ta symlink to '
  refute_output --partial 'loose.txt'
  assert_equal "${#lines[@]}" 3
  [ -d "$WT_ROOT/repo-agent-1" ] && [ -d "$WT_ROOT/repo-agent-2" ] && [ -L "$WT_ROOT/repo" ] && [ -f "$WT_ROOT/loose.txt" ]
  [ -f "$MAIN/file.txt" ]
}

@test "gc reaps a tree pushed under its own branch name even when it tracks origin/main" {
  # `worktree add -b <b> origin/main` sets that upstream and a plain push never moves it, so
  # "ahead of upstream" read these as unpushed. HEAD on a live remote ref is the real test.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b feat origin/main
  git -C "$WT_ROOT/repo-agent-1" commit --quiet --allow-empty -m work
  git -C "$WT_ROOT/repo-agent-1" push --quiet origin feat
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^landed\treaped\trepo-agent-1\t'
  [ ! -e "$WT_ROOT/repo-agent-1" ]
  # git's -d refuses (not merged into main), so the commit stays reachable from the branch.
  git -C "$MAIN" rev-parse --verify --quiet refs/heads/feat >/dev/null
}

@test "gc keeps a tree whose pushed branch was deleted on the server: the prune drops the stale ref" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b feat origin/main
  git -C "$WT_ROOT/repo-agent-1" commit --quiet --allow-empty -m work
  git -C "$WT_ROOT/repo-agent-1" push --quiet origin feat
  git -C "$ORIGIN" branch -D feat >/dev/null
  git -C "$MAIN" rev-parse --verify --quiet refs/remotes/origin/feat >/dev/null # still stale here
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^held\tkept\trepo-agent-1\t'
  [ -d "$WT_ROOT/repo-agent-1" ]
  run git -C "$MAIN" rev-parse --verify --quiet refs/remotes/origin/feat
  assert_failure
}

@test "gc keeps a pushed-branch tree held when the fetch fails, and says why" {
  # A ref nobody could refresh may be stale, so it never counts as pushed.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b feat origin/main
  git -C "$WT_ROOT/repo-agent-1" commit --quiet --allow-empty -m work
  git -C "$WT_ROOT/repo-agent-1" push --quiet origin feat
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-2" -b feat2 origin/main
  git -C "$WT_ROOT/repo-agent-2" commit --quiet --allow-empty -m work2
  git -C "$WT_ROOT/repo-agent-2" push --quiet origin feat2
  git -C "$MAIN" remote set-url origin "$SANDBOX/no-such-origin.git"
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^held\tkept\trepo-agent-1\t'
  assert_line --regexp $'^held\tkept\trepo-agent-2\t'
  [ -d "$WT_ROOT/repo-agent-1" ] && [ -d "$WT_ROOT/repo-agent-2" ]
  # Tried once for the repo, not again for each of its trees.
  assert_equal "$(grep -c 'fetch --prune failed' <<<"$output")" 1
}

@test "reap and done judge a pushed-only tree after their own pruned fetch" {
  # Outside gc nothing fetched first, so the work check fetches when it would otherwise keep it.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b feat origin/main
  git -C "$WT_ROOT/repo-agent-1" commit --quiet --allow-empty -m work
  git -C "$WT_ROOT/repo-agent-1" push --quiet origin feat
  run agent-core wt work-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  run wt_work_reason_fetched "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output ''
  run cmd_reap "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output --partial 'reaped repo-agent-1'
  [ ! -e "$WT_ROOT/repo-agent-1" ]
}

@test "reap of a merged tree never waits on a fetch" {
  # Landed by the cheap checks, so the fetch is never paid; an unreachable origin proves it.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b merged origin/main
  git -C "$MAIN" remote set-url origin "$SANDBOX/no-such-origin.git"
  run cmd_reap "$WT_ROOT/repo-agent-1"
  assert_success
  refute_output --partial 'fetch --prune failed'
}

@test "gc never judges a tree through a symlink, even one pointing at a reapable worktree" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$SANDBOX/elsewhere" -b landed
  ln -s "$SANDBOX/elsewhere" "$WT_ROOT/repo-agent-3"
  run cmd_gc
  assert_line --regexp '^skipped +repo-agent-3 +not-a-worktree'
  assert_output --partial '0 of 1 reapable, 0 kept, 1 skipped;'
  [ -d "$SANDBOX/elsewhere" ]
}

@test "gc calls a tree someone is in claimed, and a cache-only husk husk" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b live
  mkdir -p "$WT_ROOT/repo-agent-2/Library"
  live_session repo-agent-1
  run cmd_gc -n --tsv
  assert_success
  assert_line --regexp $'^claimed\tkept\trepo-agent-1\t[^\t]+\tits tmux session is live$'
  assert_line --regexp $'^husk\twould reap\trepo-agent-2\t[^\t]+\t$'
}

@test "gc keeps a landed tree another tool git-locked as claimed, and reaps one under wt's own lock" {
  # A runner that reuses one tree every pass failed when gc reaped it under a starting pass (ar-1830):
  # its lock is git's own "do not remove this", so reap honors it.
  make_repo
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-train" origin/main
  git -C "$MAIN" worktree lock --reason 'the train reuses it' "$WT_ROOT/repo-train"
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-1" origin/main
  agent-core wt hold "$WT_ROOT/repo-agent-1"
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^claimed\tkept\trepo-train\t[^\t]+\tgit-locked: the train reuses it$'
  assert_line --regexp $'^landed\treaped\trepo-agent-1\t'
  [ -d "$WT_ROOT/repo-train" ]
  [ ! -e "$WT_ROOT/repo-agent-1" ]
  run cmd_reap "$WT_ROOT/repo-train"
  assert_failure
  assert_output --partial 'git-locked: the train reuses it'
  [ -f "$WT_ROOT/repo-train/.git" ]
}

@test "gc keeps a landed tree an agent-land run holds, and reaps one whose run is gone" {
  # agent-land locks the worktree it lands in (ar-9822). Its reason names its pid: a live run keeps the tree,
  # and a run killed past its trap leaves a lock that wt takes off, not a tree held for good.
  make_repo
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-land-1" origin/main
  git -C "$MAIN" worktree lock --reason "agent-land pid $$: #1 is landing in it" "$WT_ROOT/repo-land-1"
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^claimed\tkept\trepo-land-1\t[^\t]+\tgit-locked: agent-land pid '"$$"': '
  run cmd_reap "$WT_ROOT/repo-land-1"
  assert_failure
  [ -d "$WT_ROOT/repo-land-1" ]
  true & dead=$!
  wait "$dead"
  git -C "$MAIN" worktree unlock "$WT_ROOT/repo-land-1"
  git -C "$MAIN" worktree lock --reason "agent-land pid $dead: #1 is landing in it" "$WT_ROOT/repo-land-1"
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^landed\treaped\trepo-land-1\t'
  [ ! -e "$WT_ROOT/repo-land-1" ]
}

@test "gc keeps a landed tree whose tmux died but whose running queue item names it as claimed" {
  # 2026-11-17 boot catch-up: the crash took tmux, gc reaped 12 trees of running items as
  # landed, and fleet-dispatch restore found them gone (ar-2657). The queue owns the tree.
  make_repo
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-1" origin/main
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-2" origin/main
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-3" origin/main
  queue_item running foliage-p3 lab:repo-agent-1
  queue_item done old-work lab:repo-agent-2
  # A session line in the task text is not the item's session.
  queue_item running other lab:elsewhere $'session: lab:repo-agent-3'
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^claimed\tkept\trepo-agent-1\t[^\t]+\tqueue item foliage-p3 \\(running\\) names its session$'
  assert_line --regexp $'^landed\treaped\trepo-agent-2\t'
  assert_line --regexp $'^landed\treaped\trepo-agent-3\t'
  [ -f "$WT_ROOT/repo-agent-1/.git" ]
  run cmd_reap "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'queue item foliage-p3 (running) names its session'
  # Once the item closes, nothing holds it.
  mv "$HOME/.agent/queue/running/20261117-000000-foliage-p3.md" "$HOME/.agent/queue/done/"
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-1"
  assert_success
}

# pr_item <state> <slug> <host> [frontmatter line] -- a queue item homed in another repo's session.
pr_item() {
  mkdir -p "$HOME/.agent/queue/$1"
  printf 'slug: %s\nhost: %s\nsession: lab:elsewhere-agent-9\n%s---\ntask\n' "$2" "$3" "${4:+$4$'\n'}" > "$HOME/.agent/queue/$1/20261222-000000-$2.md"
}

# pr_in_store <state> [items json] -- the store holds PR 7 from feat/x of me/repo in that state.
pr_in_store() {
  ss_answer prs.me_repo.out "$(printf '[{"number":7,"branch":"feat/x","state":"%s","head_sha":"%s","items":%s}]' "$1" "$HEAD_OID" "${2:-[]}")"
}

# pushed_candidate -- the squash candidate with its branch pushed: clean, landed by its upstream, nobody in it.
pushed_candidate() {
  make_squash_candidate
  git -C "$MAIN" remote set-url origin "$ORIGIN"
  git -C "$WT_ROOT/repo-agent-1" push --quiet -u origin feat/x
  git -C "$MAIN" remote set-url origin https://github.com/me/repo.git
}

@test "a tree on the branch of a running item's open PR is claimed, and landed once the PR is merged (ar-11305)" {
  # platform-ar-11288, 2026-12-22: the item's session was homed in dotfiles, so nothing sat in its
  # platform checkout between commands, and gc reaped it while platform#1945 was open.
  pushed_candidate
  pr_item running second-checkout "$FLEET_HOST" 'pr: other/repo#3 me/repo#7'
  pr_in_store OPEN
  run agent-core wt state "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output $'claimed\tqueue item second-checkout (running) has its open PR #7 here'
  run cmd_reap "$WT_ROOT/repo-agent-1"
  assert_failure
  [ -f "$WT_ROOT/repo-agent-1/.git" ]
  pr_in_store MERGED
  run agent-core wt state "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output $'landed\t'
}

@test "an open PR is a running item's by open_pr:, by a ref with no forge host, or by its Item: line (ar-11305)" {
  pushed_candidate
  local wt="$WT_ROOT/repo-agent-1" claim='has its open PR #7 here'
  pr_in_store OPEN
  pr_item running mine "$FLEET_HOST" 'open_pr: Me/Repo#7'
  run agent-core wt occupied-reason "$wt"
  assert_failure
  assert_output "queue item mine (running) $claim"
  # The PR names the item; the item records no PR yet.
  pr_item running mine "$FLEET_HOST"
  run agent-core wt occupied-reason "$wt"
  assert_success
  pr_in_store OPEN '["other","mine"]'
  run agent-core wt occupied-reason "$wt"
  assert_failure
  assert_output "queue item mine (running) $claim"
  # A Forgejo key carries its host and the item's ref does not: wt/claim.rs owner_of's unit tests.
}

@test "an open PR no running item of this host owns does not claim its tree (ar-11305)" {
  pushed_candidate
  local wt="$WT_ROOT/repo-agent-1"
  pr_in_store OPEN '["far","in-review"]'
  pr_item running far far-host 'pr: me/repo#7'
  pr_item review in-review "$FLEET_HOST" 'pr: me/repo#7'
  pr_item running near "$FLEET_HOST" 'pr: me/repo#8 notme/repo#7 other/me-repo#7'
  run agent-core wt occupied-reason "$wt"
  assert_success
  assert_output ''
}

@test "a PR store that cannot answer claims a tree, and a repo with no forge remote does not (ar-11305)" {
  pushed_candidate
  pr_item running mine "$FLEET_HOST" 'pr: me/repo#7'
  ss_answer prs.me_repo.rc 1
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output 'the PR store could not say whether it holds an open PR'
  ss_answer prs.me_repo.rc 3
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-1"
  assert_success
  ss_answer prs.me_repo.rc 1
  git -C "$MAIN" remote remove origin # no forge repo: no store key, so the store is not asked
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-1"
  assert_success
}

@test "a running item's open PR claims a tree on another branch name, by its upstream or its head (ar-11305)" {
  # agent-land pushes HEAD:refs/heads/<head_ref>, so a slot branch or a detached tree may hold the PR.
  pushed_candidate
  local wt="$WT_ROOT/repo-agent-1" claim='queue item mine (running) has its open PR #7 here'
  pr_item running mine "$FLEET_HOST" 'pr: me/repo#7'
  pr_in_store OPEN
  git -C "$wt" switch --quiet --detach
  run agent-core wt occupied-reason "$wt"
  assert_failure
  assert_output "$claim"
  # A push the store has not read yet: only the upstream still names the PR.
  git -C "$wt" switch --quiet -c agent-1-slot
  git -C "$wt" branch --quiet --set-upstream-to=origin/feat/x
  HEAD_OID=$(git -C "$MAIN" rev-parse origin/main) pr_in_store OPEN
  run agent-core wt occupied-reason "$wt"
  assert_failure
  assert_output "$claim"
  # Tracking the default branch says nothing: every fresh cut does, and a PR may have it as its head.
  git -C "$wt" branch --quiet --set-upstream-to=origin/main
  ss_answer prs.me_repo.out '[{"number":7,"branch":"main","state":"OPEN","head_sha":"0","items":[]}]'
  run agent-core wt occupied-reason "$wt"
  assert_success
}

@test "a running item claims its tree, a bare or padded session name included" {
  make_repo
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-1" origin/main
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-2" origin/main
  queue_item running parked repo-agent-1
  queue_item running padded $'hub:repo-agent-2 \r'
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output 'queue item parked (running) names its session'
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-2"
  assert_failure
  assert_output 'queue item padded (running) names its session'
}

@test "a review item frees its tree: gc reaps it once its session is gone" {
  # Its PR head is pushed and its lander works in gh pr checkout; review items held 13 of
  # hp-victus's 66 dotfiles trees with no session (2026-12-15).
  make_repo
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-1" origin/main
  queue_item review in-review "hub:repo-agent-1" task "$FLEET_HOST"
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-1"
  assert_success
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^landed\treaped\trepo-agent-1\t'
}

@test "an item on another fleet host does not claim this host's tree of the same name (ar-9173)" {
  # Every host cuts the same slot names, so a worker's item names a session on the worker.
  make_repo
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-1" origin/main
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-2" origin/main
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-3" origin/main
  queue_item running far lab:repo-agent-1 task far-host
  queue_item running near lab:repo-agent-2 task "$FLEET_HOST"
  queue_item running padded lab:repo-agent-3 task "$FLEET_HOST"$' \r'
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-1"
  assert_success
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-2"
  assert_failure
  assert_output 'queue item near (running) names its session'
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-3"
  assert_failure
  assert_output 'queue item padded (running) names its session'
  # The same name on this host as well as another: this host's item still claims it.
  queue_item running here-too lab:repo-agent-1 task "$FLEET_HOST"
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output 'queue item here-too (running) names its session'
}

@test "with 99 slots held, the ones only another host's items name are freed for new and gc (ar-9173)" {
  # 2026-12-11: hp-victus and razer-laptop items held 54 dotfiles slots on the
  # workstation, and none was recycled. Here every slot has a tree
  # and an item naming its session, and two of those items run on another host.
  make_repo
  local n on
  for n in $(seq 1 99); do
    git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-$n" origin/main
    on=$FLEET_HOST
    case "$n" in 40 | 77) on=far-host ;; esac
    queue_item running "item-$n" "lab:repo-agent-$n" task "$on"
  done
  run agent-core wt next-slot repo "$MAIN"
  assert_success
  assert_output "40${PANEL_TAB}recycle"
  run cmd_gc --tsv "$MAIN"
  assert_success
  assert_line --regexp $'^landed\treaped\trepo-agent-40\t'
  assert_line --regexp $'^landed\treaped\trepo-agent-77\t'
  assert_line --regexp $'^claimed\tkept\trepo-agent-41\t[^\t]+\tqueue item item-41 \\(running\\) names its session$'
  [ ! -e "$WT_ROOT/repo-agent-40" ]
  [ ! -e "$WT_ROOT/repo-agent-77" ]
  run agent-core wt next-slot repo "$MAIN"
  assert_success
  assert_output "40${PANEL_TAB}fresh"
}

@test "a lock with no reason is foreign, and a reworded wt hold is still wt's" {
  make_repo
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-bare" origin/main
  git -C "$MAIN" worktree lock "$WT_ROOT/repo-bare"
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-1" origin/main
  git -C "$MAIN" worktree lock --reason 'held by wt: an older wording' "$WT_ROOT/repo-agent-1"
  run agent-core wt occupied-reason "$WT_ROOT/repo-bare"
  assert_failure
  assert_output 'git-locked: no reason given'
  run agent-core wt occupied-reason "$WT_ROOT/repo-agent-1"
  assert_success
}

@test "reap leaves another tool's lock on, so git refuses a removal past the policy" {
  make_repo
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-train" origin/main
  git -C "$MAIN" worktree lock --reason 'the train reuses it' "$WT_ROOT/repo-train"
  wt_answer occupied-reason 0 # the lock appeared after the policy check
  run cmd_reap "$WT_ROOT/repo-train"
  assert_failure
  [ -f "$WT_ROOT/repo-train/.git" ]
  grep -qx 'the train reuses it' "$MAIN/.git/worktrees/repo-train/locked"
}

@test "gc an unresolvable .git is not-a-worktree, not held" {
  mkdir -p "$WT_ROOT/broken"
  printf 'gitdir: %s/no/such/dir\n' "$SANDBOX" > "$WT_ROOT/broken/.git"
  run cmd_gc -n
  assert_success
  assert_line --regexp '^skipped +broken +not-a-worktree'
  assert_output --partial 'held 0, not-a-worktree 1'
}

# -- a clone under the root: judged over all its branches, since reaping it removes the whole repo --

# root_clone <name> -- a clone of $ORIGIN directly under $WT_ROOT.
root_clone() { git clone --quiet "$ORIGIN" "$WT_ROOT/$1"; }

@test "gc reaps a landed clone under the root, a pushed second branch included" {
  make_repo
  root_clone clone
  git -C "$WT_ROOT/clone" checkout --quiet -b feat
  git -C "$WT_ROOT/clone" commit --quiet --allow-empty -m work
  git -C "$WT_ROOT/clone" push --quiet origin feat
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^landed\treaped\tclone\t'
  [ ! -e "$WT_ROOT/clone" ]
  [ -f "$MAIN/file.txt" ]
}

@test "gc holds a clone with an edit, a stash, an unpushed branch, a detached commit, a tag, a worktree, a submodule or an ignored .env, and names why" {
  make_repo
  local c
  for c in edit stash branch detached tag linked sub env; do root_clone "$c"; done
  printf 'x\n' > "$WT_ROOT/edit/file.txt"
  printf 'x\n' > "$WT_ROOT/stash/file.txt"
  git -C "$WT_ROOT/stash" stash --quiet
  # HEAD is on main and landed: only the branch beside it holds work.
  git -C "$WT_ROOT/branch" branch side "$(git -C "$WT_ROOT/branch" commit-tree -p HEAD -m side 'HEAD^{tree}')"
  git -C "$WT_ROOT/detached" checkout --quiet --detach
  git -C "$WT_ROOT/detached" commit --quiet --allow-empty -m loose
  # The tag is all that still reaches the commit.
  git -C "$WT_ROOT/tag" tag keep "$(git -C "$WT_ROOT/tag" commit-tree -p HEAD -m tagged 'HEAD^{tree}')"
  mkdir -p "$WT_ROOT/sub/.git/modules/lib"
  git -C "$WT_ROOT/linked" worktree add --quiet "$SANDBOX/off-linked" -b off
  # In a directory ignored whole, which git lists by its own name unless asked.
  printf 'secrets/\n' > "$WT_ROOT/env/.git/info/exclude"
  mkdir "$WT_ROOT/env/secrets"
  printf 'K=v\n' > "$WT_ROOT/env/secrets/.env"
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^held\tkept\tedit\t[^\t]+\ta clone: dirty'
  assert_line --regexp $'^held\tkept\tstash\t[^\t]+\ta clone: it has a stash'
  assert_line --regexp $'^held\tkept\tbranch\t[^\t]+\ta clone: refs/heads/side is on no remote'
  assert_line --regexp $'^held\tkept\tdetached\t[^\t]+\ta clone: HEAD is on no remote'
  assert_line --regexp $'^held\tkept\ttag\t[^\t]+\ta clone: refs/tags/keep is on no remote'
  assert_line --regexp $'^held\tkept\tsub\t[^\t]+\ta clone: it holds submodule repos'
  assert_line --regexp $'^held\tkept\tlinked\t[^\t]+\ta clone: a worktree lives off it'
  assert_line --regexp $'^held\tkept\tenv\t[^\t]+\ta clone: it has an ignored secrets/.env'
  for c in edit stash branch detached tag linked sub env; do [ -d "$WT_ROOT/$c" ] || fail "gc removed $c"; done
}

@test "gc closes no session for a clone: one of its name is the main checkout's (idle a day, its panes elsewhere)" {
  idle_slot 90000
  root_clone repo
  printf 'repo\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  cp "$NOTES_FIXTURE/tmux.session_panes.repo-agent-1" "$NOTES_FIXTURE/tmux.session_panes.repo"
  run agent-core wt idle-prompt "$WT_ROOT/repo"
  assert_failure
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^landed\treaped\trepo\t'
  grep -qx repo "$NOTES_FIXTURE/tmux.sessions.lab" || fail "gc closed the main checkout's session"
  root_clone repo
  run cmd_done "$WT_ROOT/repo"
  assert_failure
  assert_output --partial 'a clone is not one'
  grep -qx repo "$NOTES_FIXTURE/tmux.sessions.lab" || fail "done closed the main checkout's session"
}

@test "gc holds a clone whose fetch fails" {
  make_repo
  root_clone clone
  git -C "$WT_ROOT/clone" remote set-url origin "$SANDBOX/no-such-origin.git"
  run cmd_gc --tsv
  assert_success
  assert_line --regexp $'^held\tkept\tclone\t[^\t]+\ta clone: not fetched this run'
  [ -d "$WT_ROOT/clone" ]
}

@test "a clone outside the root is a main checkout: reap refuses it, landed or not" {
  make_repo
  git clone --quiet "$ORIGIN" "$SANDBOX/elsewhere"
  run cmd_reap "$SANDBOX/elsewhere"
  assert_failure
  assert_output --partial 'a main checkout, not a worktree'
  [ -d "$SANDBOX/elsewhere" ]
}

@test "archive keeps a held clone: a bundle would carry only its HEAD" {
  make_repo
  root_clone clone
  printf 'x\n' > "$WT_ROOT/clone/file.txt"
  run cmd_archive "$WT_ROOT/clone"
  assert_failure 1
  assert_output --partial 'a clone'
  [ -d "$WT_ROOT/clone" ]
}

# -- an idle prompt is not a claim: gc closes it, then judges the tree --

# idle_slot <seconds unused> [pid] [command] [attached] -- a landed slot whose own session on `lab` is one
# pane at a prompt.
idle_slot() {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  live_server lab
  printf 'repo-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  printf '%%5|0|%s|%s|%s||%s\n' "${2:-$(childless)}" "${4:-0}" "$(($(date +%s) - $1))" "${3:-zsh}" > "$NOTES_FIXTURE/tmux.session_panes.repo-agent-1"
}

# childless -- a pid that has exited, so it has no child and nothing waits on it.
childless() { sh -c 'echo $$'; }

assert_session_kept() {
  grep -qx repo-agent-1 "$NOTES_FIXTURE/tmux.sessions.lab" || fail "gc closed the session"
  [ -d "$WT_ROOT/repo-agent-1" ] || fail "gc reaped the tree"
}

@test "gc closes a prompt unused for a day and reaps its landed tree" {
  idle_slot 90000
  run cmd_gc
  assert_success
  assert_line --regexp '^reaped +repo-agent-1 +landed +[(]idle prompt closed[)]'
  [ ! -s "$NOTES_FIXTURE/tmux.sessions.lab" ] || fail "the session is still up"
  [ ! -d "$WT_ROOT/repo-agent-1" ] || fail "the tree is still there"
}

@test "gc closes an idle prompt over unlanded work and keeps the work as held" {
  idle_slot 90000
  printf 'edit\n' > "$WT_ROOT/repo-agent-1/file.txt"
  run cmd_gc
  assert_success
  assert_line --regexp '^kept +repo-agent-1 +held +dirty .*[(]idle prompt closed[)]'
  assert_equal "$(cat "$WT_ROOT/repo-agent-1/file.txt")" edit
}

@test "gc closes a session whose only pane is dead" {
  idle_slot 90000
  printf '%%5|1||0|%s||worktree.sh\n' "$(($(date +%s) - 90000))" > "$NOTES_FIXTURE/tmux.session_panes.repo-agent-1"
  run cmd_gc
  assert_line --regexp '^reaped +repo-agent-1 '
}

@test "gc --dry-run names an idle prompt and closes nothing" {
  idle_slot 90000
  run cmd_gc --dry-run
  assert_line --regexp '^would close +repo-agent-1 +claimed +an idle prompt, then reaped'
  assert_session_kept
}

@test "gc keeps a prompt used within the day" {
  idle_slot 80000
  run cmd_gc
  assert_line --regexp '^kept +repo-agent-1 +claimed '
  assert_session_kept
}

@test "gc keeps a prompt a client is on" {
  idle_slot 90000 '' zsh 1
  run cmd_gc
  assert_session_kept
}

@test "gc keeps a session that is not at a prompt" {
  idle_slot 90000 '' claude
  run cmd_gc
  assert_session_kept
}

@test "gc keeps a shell with a job under it" {
  idle_slot 90000 "$$"  # this bats process runs the children the check looks for
  run cmd_gc
  assert_session_kept
}

@test "gc keeps a session with one busy pane beside an idle one" {
  idle_slot 90000
  printf '%%6|0|%s|0|%s||claude\n' "$(childless)" "$(($(date +%s) - 90000))" >> "$NOTES_FIXTURE/tmux.session_panes.repo-agent-1"
  run cmd_gc
  assert_session_kept
}

@test "gc keeps a parked pane, whichever of its two names the ledger has" {
  local key
  idle_slot 90000
  mkdir -p "$CLAUDE_ACCT_PARKED_DIR"
  for key in repo-agent-1 repo-agent-1:%5; do
    printf 'server=lab\npane=%%5\n' > "$CLAUDE_ACCT_PARKED_DIR/$key"
    run cmd_gc
    assert_session_kept
    rm "$CLAUDE_ACCT_PARKED_DIR/$key"
  done
}

@test "a park of an older session's pane does not keep an idle prompt" {
  idle_slot 90000
  mkdir -p "$CLAUDE_ACCT_PARKED_DIR"
  printf 'server=lab\npane=%%4\n' > "$CLAUDE_ACCT_PARKED_DIR/repo-agent-1"
  run cmd_gc
  assert_line --regexp '^reaped +repo-agent-1 '
}

@test "gc keeps an idle prompt a running queue item names" {
  idle_slot 90000
  queue_item running t lab:repo-agent-1
  run cmd_gc
  assert_session_kept
}

@test "gc --tsv over nothing keeps stdout empty" {
  run --separate-stderr cmd_gc --tsv
  assert_success
  assert_output ''
}

@test "the README states table names exactly the words gc prints" {
  local readme="$REPO_ROOT/.local/src/tmux/README.md" doc code
  doc=$(awk '/^\*\*Worktree states\.\*\*/ {on = 1; next} on && /^\| `/ {print} on && /^$/ && seen {exit} on && /^\|/ {seen = 1}' "$readme" |
    sed -E 's/^\| `([^`]+)`.*/\1/' | sort)
  code=$(printf '%s\n' $(agent-core wt gc-states) | sort)
  [ -n "$doc" ] || fail "no states table under **Worktree states.** in the README"
  assert_equal "$doc" "$code"
}

@test "reap removes a clean worktree that has an initialised submodule" {
  # Plain `git worktree remove` refuses every such tree, clean or not.
  make_drifted_submodule
  run cmd_reap "$WT"
  assert_success
  [ ! -d "$WT" ]
}

@test "reap keeps a worktree with edits inside its submodule" {
  make_drifted_submodule
  printf 'wip\n' > "$WT/sub/wip.txt"
  run cmd_reap "$WT"
  assert_failure
  [ -f "$WT/sub/wip.txt" ]
}

@test "a raw git worktree remove cannot take a slot, forced or not" {
  held_slot
  run git -C "$MAIN" worktree remove "$SLOT"
  assert_failure
  assert_output --partial 'wt reap'
  run git -C "$MAIN" worktree remove --force "$SLOT"
  assert_failure
  run git -C "$MAIN" worktree move "$SLOT" "$SANDBOX/moved"
  assert_failure
  [ -f "$SLOT/file.txt" ]
}

@test "a recycled slot is held, whether or not it was before" {
  held_slot
  run agent-core wt prepare "$MAIN" "$SLOT" 1 recycle
  assert_success
  refute_output --partial 'could not lock'
  git -C "$MAIN" worktree unlock "$SLOT"
  agent-core wt prepare "$MAIN" "$SLOT" 1 recycle 2>/dev/null
  run git -C "$MAIN" worktree remove "$SLOT"
  assert_failure
  assert_output --partial 'wt reap'
}

@test "reap frees a held slot, and takes its branch" {
  held_slot
  run cmd_reap "$SLOT"
  assert_success
  assert_output --regexp 'reaped repo-agent-1 \(branch agent-1-[0-9-]+ deleted\)'
  [ ! -d "$SLOT" ]
}

@test "reap frees a held slot with a submodule through the forced path" {
  make_drifted_submodule
  agent-core wt hold "$WT"
  run cmd_reap "$WT"
  assert_success
  [ ! -d "$WT" ]
}

@test "a reap refused for a live session leaves the hold on" {
  held_slot
  rm "$NOTES_FIXTURE/tmux.no-session"
  run cmd_reap "$SLOT"
  assert_failure
  assert_output --partial 'its tmux session is live'
  run git -C "$MAIN" worktree remove "$SLOT"
  assert_failure
  assert_output --partial 'wt reap'
}

@test "a reap git refuses after the policy passed puts the hold back" {
  # git's own dirty check is the second door, for a tree that changed since the policy looked.
  held_slot
  printf 'late\n' > "$SLOT/late.txt"
  wt_answer 'work-reason|occupied-reason' 0
  run cmd_reap "$SLOT"
  assert_failure
  assert_output --partial 'git worktree remove refused'
  [ -f "$SLOT/late.txt" ]
  run git -C "$MAIN" worktree remove --force "$SLOT"
  assert_failure
  assert_output --partial 'wt reap'
}

@test "a hold that outlived its directory frees the slot for the next new" {
  held_slot
  rm -rf "$SLOT"
  run agent-core wt next-slot repo "$MAIN"
  assert_success
  assert_output "1${PANEL_TAB}fresh"
  run agent-core wt prepare "$MAIN" "$SLOT" 1 fresh
  assert_success
  [ -f "$SLOT/file.txt" ]
}

@test "an unlocked entry that outlived its directory frees the slot too" {
  # 2026-11-24: a reap killed inside `git worktree remove`, after its unlock, left platform-agent-3
  # registered and unlocked with no directory; unlock failing gated the remove, and every
  # dispatch start on the slot hit "missing but already registered" (ar-5133).
  held_slot
  git -C "$MAIN" worktree unlock "$SLOT"
  rm -rf "$SLOT"
  run agent-core wt next-slot repo "$MAIN"
  assert_success
  assert_output "1${PANEL_TAB}fresh"
  run agent-core wt prepare "$MAIN" "$SLOT" 1 fresh
  assert_success
  [ -f "$SLOT/file.txt" ]
}

@test "a live session keeps the hold on a slot whose directory is gone" {
  held_slot
  rm -rf "$SLOT"
  rm "$NOTES_FIXTURE/tmux.no-session"
  printf 'repo-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions"
  run agent-core wt next-slot repo "$MAIN"
  assert_success
  assert_output "2${PANEL_TAB}fresh"
  grep -q '^locked' <<<"$(git -C "$MAIN" worktree list --porcelain)"
}

# -- husks: a dir with no .git left behind after its worktree went --
@test "a husk holding only Unity caches is reaped" {
  mkdir -p "$WT_ROOT/repo-agent-4/Library/mcp-server/linux-x64" "$WT_ROOT/repo-agent-4/Logs"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-4"
  assert_success
  run cmd_reap "$WT_ROOT/repo-agent-4"
  assert_success
  assert_output --partial 'reaped repo-agent-4 (no git'
  [ ! -e "$WT_ROOT/repo-agent-4" ]
}

@test "a husk holding only files tools rewrote is reaped" {
  # Seen live 2026-11-07: Claude Code's local settings, Unity's package manifest and lock,
  # and a pnpm install, each alone in a dir whose worktree had gone.
  local h="$WT_ROOT/repo-agent-4"
  mkdir -p "$h/.claude" "$h/Packages" "$h/node_modules/.pnpm/x" "$h/Library"
  touch "$h/.claude/settings.local.json" "$h/Packages/manifest.json" "$h/Packages/packages-lock.json" \
    "$h/pnpm-lock.yaml" "$h/node_modules/.pnpm/x/index.js"
  run agent-core wt reap-reason "$h"
  assert_success
}

@test "a git-less dir holding anything but tool caches is kept" {
  # A source tree whose .git went missing may be the only copy of its work.
  mkdir -p "$WT_ROOT/repo-agent-4/Library" "$WT_ROOT/repo-agent-4/apps"
  touch "$WT_ROOT/repo-agent-4/apps/main.ts"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-4"
  assert_failure
  assert_output 'no git, and it holds more than tool caches'
  # The named files pass only at their own path: an embedded package or a skill is work.
  mkdir -p "$WT_ROOT/repo-agent-5/.claude/skills" "$WT_ROOT/repo-agent-6/Packages/com.x"
  touch "$WT_ROOT/repo-agent-5/.claude/skills/SKILL.md" "$WT_ROOT/repo-agent-6/Packages/com.x/manifest.json"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-5"
  assert_failure
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-6"
  assert_failure
  mkdir -p "$WT_ROOT/repo-agent-8" && ln -s /nowhere "$WT_ROOT/repo-agent-8/link"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-8"
  assert_failure
  # An empty skeleton is kept too: only the named files' own dirs are walked.
  mkdir -p "$WT_ROOT/repo-agent-9/Library" "$WT_ROOT/repo-agent-9/Assets/Scenes"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-9"
  assert_failure
}

@test "a husk with a process inside it is kept" {
  mkdir -p "$WT_ROOT/repo-agent-4/Logs"
  export WT_PROC_ROOT="$SANDBOX/proc"
  mkdir -p "$WT_PROC_ROOT/100"
  ln -s "$WT_ROOT/repo-agent-4/Logs" "$WT_PROC_ROOT/100/cwd"
  run cmd_reap "$WT_ROOT/repo-agent-4"
  assert_failure
  [ -d "$WT_ROOT/repo-agent-4/Logs" ]
}

@test "reap --after-kill ends a server whose binary lives in the tree, then reaps" {
  # Unity's gamedev-mcp-server runs from Library/ and is reparented to systemd: nothing else
  # ever ends it, and its cwd pinned the tree for good.
  command -v waitpid >/dev/null || skip 'needs util-linux waitpid'
  make_unity_tree
  mkdir -p "$WT_ROOT/repo-agent-1/Library/mcp-server"
  cp "$(command -v sleep)" "$WT_ROOT/repo-agent-1/Library/mcp-server/server"
  (cd "$WT_ROOT/repo-agent-1/Library/mcp-server" && exec ./server 300) &
  local pid=$!
  run cmd_reap --after-kill "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output --partial 'reaped repo-agent-1'
  [ ! -d "$WT_ROOT/repo-agent-1" ]
  ! kill -0 "$pid" 2>/dev/null || [ "$(ps -o stat= -p "$pid")" = Z ]
}

@test "reap --after-kill never kills a process that only works inside the tree" {
  # A gate or a build is somebody's work; it is waited on, never killed.
  command -v waitpid >/dev/null || skip 'needs util-linux waitpid'
  make_unity_tree
  (cd "$WT_ROOT/repo-agent-1" && exec sleep 300) &
  local pid=$!
  WT_SETTLE_SECS=1 run cmd_reap --after-kill "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'a running process is inside it'
  kill -0 "$pid"
  kill "$pid"
}

@test "reap --after-kill does nothing to a tree whose session is still live" {
  make_unity_tree
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  printf 'repo-agent-1\n' >> "$NOTES_FIXTURE/tmux.sessions"
  mkdir -p "$WT_ROOT/repo-agent-1/Library/mcp-server"
  cp "$(command -v sleep)" "$WT_ROOT/repo-agent-1/Library/mcp-server/server"
  (cd "$WT_ROOT/repo-agent-1/Library/mcp-server" && exec ./server 300) &
  local pid=$!
  run cmd_reap --after-kill "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'its tmux session is live'
  kill -0 "$pid"
  kill "$pid"
}
