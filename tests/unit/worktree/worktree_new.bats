#!/usr/bin/env bats
# wt, cutting a worktree: its name, slot numbering and recycling, the submodule fill and the trunk it is cut from.
# One of the tests/unit/worktree/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# make_drifted_submodule, with agent-1 never initialised (a slot whose module store is empty),
# and the trunk's commit moved on so `submodule update` has to clone.
make_empty_submodule() {
  make_drifted_submodule
  git -C "$WT" submodule deinit --quiet --force sub
  rm -rf "$(git -C "$WT" rev-parse --absolute-git-dir)/modules"
  # deinit dropped the shared URL; a sibling clone having registered it is the real state.
  git -C "$MAIN" submodule init --quiet sub
}

# make_empty_submodule, whose clone cannot succeed.
make_unfillable_submodule() {
  make_empty_submodule
  git -C "$MAIN" config submodule.sub.url "$SANDBOX/gone.git"
}

# ── Naming: the basename IS the identity ─────────────────────────────────────
@test "a leading dot is stripped, so ~/.dotfiles yields dotfiles-agent-N" {
  # Not cosmetic. agent-panel's project_from_path folds `.dotfiles` to `dotfiles` and
  # short_target strips a leading dot before reading the agent number; naming the directory
  # `.dotfiles-agent-1` would make the panel's two halves disagree about the same row.
  run panel_session_name /home/someone/.dotfiles
  assert_success
  assert_output 'dotfiles'
}

@test "an interior dot is folded to an underscore" {
  # tmux reads `.` as the window separator inside a target: `-t my.project` addresses window
  # "project" of session "my". panel-lib.sh:panel_session_name is where the rule lives.
  run panel_session_name /home/someone/my.dotted.project
  assert_success
  assert_output 'my_dotted_project'
}

@test "an ordinary repo name passes through untouched" {
  run panel_session_name /home/someone/dev/platform
  assert_success
  assert_output 'platform'
}

# ── Slot allocation ──────────────────────────────────────────────────────────
@test "the first worktree of a repo is agent-1" {
  make_repo
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "1${PANEL_TAB}fresh"
}

@test "a gap in the numbering is filled, not skipped past" {
  # THREE occupied slots with a hole, not two: with two, "lowest free" and "one past the
  # highest" are the same answer and the test asserts nothing. The numbers stay small
  # because agent-panel says them out loud as a row label ("3:1").
  make_repo
  mkdir -p "$WT_ROOT/platform-agent-1" "$WT_ROOT/platform-agent-2" "$WT_ROOT/platform-agent-4"
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "3${PANEL_TAB}fresh"
}

@test "a cut whose stamped name is taken, locally or on origin, gets a counter" {
  # Two cuts of one slot in the same second: rm -rf of a slot, then `new` at once.
  make_repo
  local stamp=261110-120000
  assert_equal "$(agent-core wt branch-name "$MAIN" 1 "$stamp")" agent-1-261110-120000
  git -C "$MAIN" branch agent-1-261110-120000
  assert_equal "$(agent-core wt branch-name "$MAIN" 1 "$stamp")" agent-1-261110-120000-2
  git -C "$MAIN" push --quiet origin main:agent-1-261110-120000-2
  git -C "$MAIN" fetch --quiet origin
  assert_equal "$(agent-core wt branch-name "$MAIN" 1 "$stamp")" agent-1-261110-120000-3
}

@test "a live SESSION pins its slot even after its directory is gone" {
  # unity-core-playground-agent-4: an agent force-removed its own worktree with its session
  # still up, `new` handed slot 4 out again, and the user landed in the old session among
  # panes sitting in the deleted directory.
  make_repo
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  printf 'platform-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions"
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "2${PANEL_TAB}fresh"
}

@test "slot numbers have no ceiling: with 1 to 99 pinned the pick is 100" {
  make_repo
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  seq -f 'platform-agent-%g' 1 99 > "$NOTES_FIXTURE/tmux.sessions"
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "100${PANEL_TAB}fresh"
  # NEGATIVE CONTROL: one slot free again, and the pick takes it.
  seq -f 'platform-agent-%g' 2 99 > "$NOTES_FIXTURE/tmux.sessions"
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "1${PANEL_TAB}fresh"
}

@test "a branch left by an earlier cut pins no slot, and the next cut leaves it alone" {
  # Every cut starts on a new name (agent-core wt branch-name), so a leftover agent-N branch is never
  # reset: not one with the only copy of a commit, not one checked out elsewhere, not a merged
  # one (unity-core-playground once had three slots nobody could take again).
  make_repo
  git -C "$MAIN" branch agent-1
  git -C "$MAIN" worktree add --quiet "$SANDBOX/elsewhere" -b agent-2 origin/main
  git -C "$MAIN" branch agent-3
  git -C "$MAIN" checkout --quiet agent-3
  git -C "$MAIN" commit --quiet --allow-empty -m only-copy
  git -C "$MAIN" checkout --quiet main
  only_copy=$(git -C "$MAIN" rev-parse agent-3)
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "1${PANEL_TAB}fresh"
  run agent-core wt prepare "$MAIN" "$WT_ROOT/platform-agent-1" 1 fresh
  assert_success
  assert_equal "$(git -C "$MAIN" rev-parse agent-3)" "$only_copy"
  git -C "$MAIN" rev-parse --verify --quiet agent-1 >/dev/null || fail "the cut touched a leftover branch"
}

@test "each cut of a slot starts on a branch name no earlier cut used (ar-1121)" {
  # GitHub keeps a PR's head after it merges or closes, so a reused `agent-N` met a stale
  # origin/agent-N: the push was rejected and `gh pr create` opened a PR on the old head
  # (dotfiles #1546, #1579). The negative control is the stale remote head itself.
  make_repo
  git -C "$MAIN" push --quiet origin main:agent-1
  run agent-core wt prepare "$MAIN" "$WT_ROOT/platform-agent-1" 1 fresh
  assert_success
  first=$(git -C "$WT_ROOT/platform-agent-1" branch --show-current)
  [[ "$first" =~ ^agent-1-[0-9]{6}-[0-9]{6}$ ]] || fail "unexpected branch name: $first"
  run git -C "$MAIN" ls-remote --exit-code --heads origin "$first"
  assert_failure 2 # the new name is not on origin, unlike agent-1

  run agent-core wt recycle "$WT_ROOT/platform-agent-1" 1 origin/main
  assert_success
  second=$(git -C "$WT_ROOT/platform-agent-1" branch --show-current)
  [[ "$second" =~ ^agent-1-[0-9]{6}-[0-9]{6}(-[0-9]+)?$ ]] || fail "unexpected branch name: $second"
  [ "$second" != "$first" ] || fail "the recycle reused $first"
  git -C "$MAIN" rev-parse --verify --quiet "$first" >/dev/null && fail "the merged old branch was kept"
  return 0
}

@test "an IDLE landed worktree is recycled before a higher free slot is cut" {
  # The ratchet this prevents: a session killed any way but `wt done` leaves a clean, merged
  # worktree on disk, and stepping over it every time pushed unity-core-playground to
  # agent-15 with eight of them sitting idle. Slot 1 is a plain directory (not a worktree of
  # this repo, so never touched), slot 2 is idle, slot 3 is free: 2 must win.
  make_repo
  mkdir -p "$WT_ROOT/platform-agent-1"
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/platform-agent-2" -b agent-2 origin/main
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "2${PANEL_TAB}recycle"
}

@test "an idle worktree ABOVE a free hole is recycled, not passed over for the hole" {
  # unity-core-playground 2026-10-16: slot 15 had no directory and no branch, so `new` cut a
  # full Unity checkout there while agent-20 and agent-27 sat idle. Slot 1 is a plain
  # directory, slot 2 is the hole, slot 3 is idle: 3 must win, because a fresh checkout is
  # the slow path and cold build state on top.
  make_repo
  mkdir -p "$WT_ROOT/platform-agent-1"
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/platform-agent-3" -b agent-3 origin/main
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "3${PANEL_TAB}recycle"
}

@test "a session on ANOTHER tmux server keeps its worktree from being recycled" {
  # Agents run in `lab` while you sit in `hub`. Asking only the current server saw agent-1
  # as idle while a Claude worked in it, and `new` would have switched its branch.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/platform-agent-1" -b agent-1 origin/main
  live_server lab
  printf 'platform-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "2${PANEL_TAB}fresh"
}

@test "a slot with a live session is passed over without its git work check" {
  # That check is ~1s per slot on unity-core-playground (status across a 150k-file
  # submodule) and runs before any session is on screen; with agent-1..9 live, Prefix+F
  # showed nothing for ~9s. The session lookup is 45ms and answers the same question.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/platform-agent-1" -b agent-1 origin/main
  live_server lab
  printf 'platform-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  wt_answer reap-reason 0 "$SANDBOX/work.log"
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "2${PANEL_TAB}fresh"
  [ ! -s "$SANDBOX/work.log" ] || fail "git work check ran on a live slot: $(cat "$SANDBOX/work.log")"
}

@test "under the repo lock the pick re-checks only who occupies the listed slots, never their git work (ar-11782)" {
  # The whole scan ran under the lock: 34s on dotfiles at load 20, and starts queued on the lock
  # failed past WT_LOCK_WAIT. The list (slot-candidates) is taken before the lock.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/platform-agent-1" -b agent-1 origin/main
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/platform-agent-2" -b agent-2 origin/main
  # agent-2 gets work after the list was taken: only a git work check would see it.
  printf 'wip\n' > "$WT_ROOT/platform-agent-2/wip.txt"
  # agent-1's session opened after the list was taken: the pick moves to agent-2.
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  printf 'platform-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions"
  run agent-core wt next-slot platform "$MAIN" -- 1 2
  assert_success
  assert_output "2${PANEL_TAB}recycle"
  # NEGATIVE CONTROL: with no list given, the pick scans itself, work check and all, and steps over agent-2.
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "3${PANEL_TAB}fresh"
}

@test "a pane on ANOTHER tmux server inside a worktree keeps it from being recycled" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/platform-agent-1" -b agent-1 origin/main
  live_server lab
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  printf '%s\n' "$WT_ROOT/platform-agent-1" > "$NOTES_FIXTURE/tmux.panes.lab"
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "2${PANEL_TAB}fresh"
}

@test "the current server is not asked twice when it is also in the socket list" {
  # $TMUX names the socket we are on; live-sessions asks it, then every other live server exactly once.
  live_server hub
  live_server lab
  printf 'a\n' > "$NOTES_FIXTURE/tmux.sessions"
  printf 'a\n' > "$NOTES_FIXTURE/tmux.sessions.hub"
  printf 'b\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  TMUX="$TMUX_TMPDIR/tmux-$(id -u)/hub,1,0" run agent-core wt live-sessions
  assert_success
  assert_output $'a\nb'
}

@test "an idle worktree still holding WORK is stepped over, never recycled" {
  # Refusal first. Recycling switches the branch, so a dirty tree or unpushed commits would
  # be the one thing this could lose; the reap policy is what says no.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/platform-agent-1" -b agent-1 origin/main
  printf 'wip\n' > "$WT_ROOT/platform-agent-1/file.txt"
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/platform-agent-2" -b agent-2 origin/main
  printf 'work\n' > "$WT_ROOT/platform-agent-2/file.txt"
  git -C "$WT_ROOT/platform-agent-2" commit --quiet -am work
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "3${PANEL_TAB}fresh"
}

@test "a landed worktree with a tmux pane open inside it is not idle" {
  # No session carries its name, but a pane from another session has cd'd into a subdir --
  # an agent started elsewhere and pointed here. That is as live as its own session.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/platform-agent-1" -b agent-1 origin/main
  printf '%s\n' /somewhere/else "$WT_ROOT/platform-agent-1/sub" > "$NOTES_FIXTURE/tmux.panes"
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "2${PANEL_TAB}fresh"
}

@test "a pane in a SIBLING whose name merely extends this one does not pin it" {
  # agent-1 is a string prefix of agent-10; a prefix match would keep agent-1 busy forever
  # while agent-10 is in use.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/platform-agent-1" -b agent-1 origin/main
  printf '%s\n' "$WT_ROOT/platform-agent-10" > "$NOTES_FIXTURE/tmux.panes"
  run agent-core wt next-slot platform "$MAIN"
  assert_success
  assert_output "1${PANEL_TAB}recycle"
}

# ── Eligibility: the refusals ────────────────────────────────────────────────
@test "a MAIN checkout is never reapable" {
  # The worst thing this tool could do. --git-dir == --git-common-dir only in a main
  # checkout, which is the one structural fact that distinguishes it.
  make_repo
  run agent-core wt reap-reason "$MAIN"
  assert_failure
  assert_output --partial 'a main checkout'
}

@test "a dirty worktree is refused, and the reason counts the files" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  printf 'edit\n' > "$WT_ROOT/repo-agent-1/file.txt"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'dirty (1 uncommitted)'
}

@test "an UNTRACKED file counts as dirty" {
  # `status --porcelain` includes untracked, and that is the behaviour wanted: an untracked
  # file is the one kind of work that exists nowhere else at all.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  printf 'notes\n' > "$WT_ROOT/repo-agent-1/scratch.md"
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'dirty'
}

@test "a clean worktree with UNPUSHED commits is refused" {
  # Clean is not the same as safe. This is the commit that exists on exactly one disk.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  printf 'work\n' > "$WT_ROOT/repo-agent-1/file.txt"
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -am work
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'unpushed commits'
}

@test "a live tmux session pins the worktree even when the work has landed" {
  # "Clean and pushed" is a SNAPSHOT, not a promise: an agent working detached in this
  # worktree is clean-and-pushed for a moment after every push, and a gc landing in that
  # window would delete the tree out from under it mid-turn.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  rm -f "$NOTES_FIXTURE/tmux.no-session" # stub: has-session now reports EXISTS
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'session is live'
}

# ── Eligibility: the passes ──────────────────────────────────────────────────
@test "a clean worktree sitting on the trunk is reapable" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output ''
}

@test "a clean worktree whose commits are all PUSHED is reapable" {
  # Pushed counts as landed. Requiring a local merge would keep every open-PR worktree
  # alive for days after its work was done, which is the sprawl this tool exists to stop --
  # and the branch is on the remote, so nothing is lost.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  printf 'work\n' > "$WT_ROOT/repo-agent-1/file.txt"
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -am work
  git -C "$WT_ROOT/repo-agent-1" push --quiet -u origin agent-1
  run agent-core wt reap-reason "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output ''
}

@test "a submodule left on an older PUSHED commit does not make a worktree dirty" {
  make_drifted_submodule
  run git -C "$WT" status --porcelain
  assert_output ' M sub' # the fixture really is in the drifted state
  run agent-core wt reap-reason "$WT"
  assert_success
  run agent-core wt next-slot platform "$MAIN"
  assert_output "1${PANEL_TAB}recycle"
}

@test "a submodule on an UNPUSHED commit still pins the worktree" {
  # The commit exists only in this checkout; recycling would strand it.
  make_drifted_submodule
  git -C "$WT/sub" commit --quiet --allow-empty -m local-only
  run agent-core wt reap-reason "$WT"
  assert_failure
  assert_output 'dirty (1 uncommitted)'
  run agent-core wt next-slot platform "$MAIN"
  assert_output "2${PANEL_TAB}fresh"
}

@test "uncommitted edits INSIDE a drifted submodule still pin the worktree" {
  make_drifted_submodule
  printf 'wip\n' > "$WT/sub/wip.txt"
  run agent-core wt reap-reason "$WT"
  assert_failure
  assert_output 'dirty (1 uncommitted)'
}

# make_drifted_submodule, with agent-1's submodule cloned but never checked out: its HEAD a
# commit holding a file (pushed, unless `unpushed`), no index, nothing in it but .git.
make_unfilled_submodule() {
  make_drifted_submodule
  printf 'x\n' >"$WT/sub/f.txt"
  git -C "$WT/sub" add f.txt
  git -C "$WT/sub" commit --quiet -m c3
  [ "${1:-}" = unpushed ] || git -C "$WT/sub" push --quiet origin HEAD:refs/heads/c3
  rm -f "$(git -C "$WT/sub" rev-parse --path-format=absolute --git-path index)" "$WT/sub/f.txt"
}

@test "a submodule cloned but never checked out, its HEAD pushed, does not make a worktree dirty" {
  # ar-12006: a recycle whose fill failed leaves this, and it held trees past 7 days.
  make_unfilled_submodule
  run git -C "$WT" status --porcelain=v2
  assert_output --regexp '^1 \.M SCM\. .* sub$' # the fixture really is in the unfilled state
  run agent-core wt dirty-count "$WT"
  assert_output '0'
  run agent-core wt reap-reason "$WT"
  assert_success
}

@test "an unfilled submodule on an UNPUSHED commit still pins the worktree" {
  make_unfilled_submodule unpushed
  run agent-core wt reap-reason "$WT"
  assert_failure
  assert_output 'dirty (1 uncommitted)'
}

@test "an untracked file in an unfilled submodule still pins the worktree" {
  make_unfilled_submodule
  printf 'wip\n' >"$WT/sub/wip.txt"
  run agent-core wt reap-reason "$WT"
  assert_failure
  assert_output 'dirty (1 uncommitted)'
}

@test "a worktree whose git status FAILS is held, never recycled or listed reapable" {
  # Refusal first. A canary run on razer-laptop left a submodule .git holding a bare sha, so
  # every status there died; read as zero lines, the tree was idle and dispatch tried to
  # recycle it every pass, and the switch refused on the run's files (ar-6220).
  make_drifted_submodule
  git -C "$WT" submodule update --quiet
  printf '%s\n' "$C1" >"$WT/sub/.git"
  run git -C "$WT" status --porcelain=v2
  assert_failure # the fixture really is in the broken state
  run agent-core wt dirty-count "$WT"
  assert_failure
  assert_output --regexp '.+' # git's own error, whatever its wording
  run agent-core wt reap-reason "$WT"
  assert_failure
  assert_output --regexp '^git status fails: .+'
  run agent-core wt next-slot platform "$MAIN"
  assert_output "2${PANEL_TAB}fresh"
}

@test "a STAGED submodule pointer is somebody's intent, not drift" {
  make_drifted_submodule
  git -C "$WT" add sub
  run agent-core wt reap-reason "$WT"
  assert_failure
}

@test "recycling a drifted worktree brings the submodule up to the trunk" {
  make_drifted_submodule
  run agent-core wt recycle "$WT" 1 origin/main
  assert_success
  run git -C "$WT/sub" rev-parse HEAD
  assert_output "$C2"
  run git -C "$WT" status --porcelain
  assert_output ''
}

@test "recycling checks out a submodule cloned but never checked out, though update skips it" {
  # The trunk records the unfilled module's own HEAD, so `submodule update` has nothing to do.
  make_unfilled_submodule
  git -C "$MAIN/sub" fetch --quiet origin c3
  git -C "$MAIN/sub" checkout --quiet FETCH_HEAD
  git -C "$MAIN" commit --quiet -am 'sub at c3'
  git -C "$MAIN" push --quiet origin main
  git -C "$WT" fetch --quiet origin
  run agent-core wt recycle "$WT" 1 origin/main
  assert_success
  assert [ -f "$WT/sub/f.txt" ]
  run git -C "$WT" status --porcelain
  assert_output ''
}

@test "a recycle that leaves a submodule empty fails and names it" {
  make_unfillable_submodule
  run agent-core wt recycle "$WT" 1 origin/main
  assert_failure
  assert_output --partial 'has empty submodules: sub'
}

@test "a submodule cloned without its pinned commit counts as empty" {
  # The clone lands, so <sub>/.git exists, but the commit is not in it and nothing is checked out.
  make_empty_submodule
  git -C "$MAIN/sub" commit --quiet --allow-empty -m c3
  git -C "$MAIN" commit --quiet -am 'sub at c3'
  git -C "$MAIN" push --quiet origin main
  rm -f "$MAIN/sub/.git"
  run agent-core wt recycle "$WT" 1 origin/main
  assert_failure
  assert_output --partial 'has empty submodules: sub'
}

@test "a submodule name with a space is read whole" {
  make_repo
  git -C "$MAIN" config -f .gitmodules 'submodule.my lib.path' 'ext/my lib'
  run agent-core wt submodule-list "$MAIN"
  assert_output "my lib${PANEL_TAB}ext/my lib"
}

@test "wt prepare stops on an empty submodule, so no session starts" {
  make_unfillable_submodule
  run agent-core wt prepare "$MAIN" "$WT" 1 recycle
  assert_failure
  refute_output --partial 'reusing idle'
}

@test "a submodule that clones cleanly on recycle is filled and passes" {
  make_empty_submodule
  run agent-core wt recycle "$WT" 1 origin/main
  assert_success
  run git -C "$WT/sub" rev-parse HEAD
  assert_output "$C2"
}

@test "a recycle fills an empty submodule over the host's own credentials, scoped to the update" {
  # ar-3218: on razer-laptop the clone of External/unity-core went to ssh with no GitHub key, and
  # of External/asset-library to Forgejo with no credential in the store. Stubs stand in for
  # github_over_https and so_forgejo_git_env (their own tests: origin_repo.bats),
  # so a URL only the GitHub stub can rewrite proves the update ran under both, and nothing else did.
  make_empty_submodule
  git -C "$MAIN" config submodule.sub.url gh.invalid:o/sub.git
  export GIT_SSH_COMMAND=false # a broken wiring fails here, never on the network
  github_over_https() {
    local n=${GIT_CONFIG_COUNT:-0}
    export "GIT_CONFIG_KEY_$n=url.$SUBORIGIN.insteadOf" "GIT_CONFIG_VALUE_$n=gh.invalid:o/sub.git"
    export GIT_CONFIG_COUNT=$((n + 1))
  }
  so_forgejo_git_env() { : >"$SANDBOX/forgejo-env-called"; }
  gh_has_token() { true; }
  host_creds agent-core wt recycle "$WT" 1 origin/main
  run git -C "$WT/sub" rev-parse HEAD
  assert_output "$C2"
  [ -e "$SANDBOX/forgejo-env-called" ] || fail "so_forgejo_git_env was not applied to the update"
  assert_equal "$GIT_CONFIG_COUNT" 1 # the rewrite stayed in the update's subshell
}

@test "wt prepare fetches the trunk over the host's own credentials, scoped to the fetch (ar-3218)" {
  # 2026-12-02: razer-laptop, the lease holder, ran wt on the workstation over ssh, where no agent
  # holds the GitHub key: every `fetch origin` failed with "Permission denied (publickey)" and the
  # session was cut off the stale local trunk. The origin URL here only the GitHub stub can rewrite.
  make_repo
  git clone --quiet "$ORIGIN" "$SANDBOX/other"
  git -C "$SANDBOX/other" commit --quiet --allow-empty -m landed-elsewhere
  git -C "$SANDBOX/other" push --quiet origin main
  tip=$(git -C "$ORIGIN" rev-parse main)
  git -C "$MAIN" remote set-url origin gh.invalid:o/repo.git
  export GIT_SSH_COMMAND=false # a broken wiring fails here, never on the network
  # prepare runs each network git as `agent-core forge creds <cmd>` (host_creds; its own tests: forge_pr's). This
  # stand-in rewrites a URL only it can, so the fetch and the cut work only through it, and logs each command.
  real="$SANDBOX/src/target/release/agent-core" # the sandbox's build, so its checkout stays the sandbox
  cat >"$SANDBOX/bin/agent-core" <<STUB
#!/usr/bin/env bash
[ "\$1 \$2" = "forge creds" ] || exec "$real" "\$@"
shift 2
printf '%s\n' "\$(basename "\$1") \$2" >>"$SANDBOX/creds-calls"
export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0="url.$ORIGIN.insteadOf" GIT_CONFIG_VALUE_0=gh.invalid:o/repo.git
exec "\$@"
STUB
  chmod +x "$SANDBOX/bin/agent-core"
  agent-core wt prepare "$MAIN" "$WT_ROOT/repo-agent-1" 1 fresh 2>"$SANDBOX/err"
  run cat "$SANDBOX/err"
  refute_output --partial 'fetch failed'
  assert_equal "$(git -C "$WT_ROOT/repo-agent-1" rev-parse HEAD)" "$tip"
  assert_equal "$(cat "$SANDBOX/creds-calls")" "$(printf 'agent-core forge\ngit -C')"
}

@test "a recycle in a partial clone fetches the blobs it lacks over the host's own credentials (ar-3218)" {
  # 2026-12-02 15:28: unity-core-playground on the workstation is a blob:none clone, so the
  # recycle's switch onto the new trunk fetched missing blobs from origin over ssh, where no agent
  # holds the key: "could not fetch <sha> from promisor remote", and no session started.
  make_repo
  git -C "$ORIGIN" config uploadpack.allowFilter true
  git -C "$ORIGIN" config uploadpack.allowAnySHA1InWant true
  rm -rf "$MAIN"
  git clone --quiet --filter=blob:none "file://$ORIGIN" "$MAIN"
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b old origin/main
  git clone --quiet "$ORIGIN" "$SANDBOX/other"
  printf 'landed elsewhere\n' >"$SANDBOX/other/file.txt"
  git -C "$SANDBOX/other" commit --quiet -am landed-elsewhere
  git -C "$SANDBOX/other" push --quiet origin main
  git -C "$MAIN" fetch --quiet origin
  tip=$(git -C "$ORIGIN" rev-parse main)
  blob=$(git -C "$ORIGIN" rev-parse main:file.txt)
  grep -qx "?$blob" <<<"$(git -C "$MAIN" rev-list --objects --missing=print origin/main)" || fail "the fixture already holds the new blob"
  git -C "$MAIN" remote set-url origin gh.invalid:o/repo.git
  export GIT_SSH_COMMAND=false # a broken wiring fails here, never on the network
  github_over_https() {
    local n=${GIT_CONFIG_COUNT:-0}
    export "GIT_CONFIG_KEY_$n=url.file://$ORIGIN.insteadOf" "GIT_CONFIG_VALUE_$n=gh.invalid:o/repo.git"
    export GIT_CONFIG_COUNT=$((n + 1))
  }
  so_forgejo_git_env() { :; }
  gh_has_token() { true; }
  before=${GIT_CONFIG_COUNT:-0}
  host_creds agent-core wt recycle "$WT_ROOT/repo-agent-1" 1 origin/main
  assert_equal "$(git -C "$WT_ROOT/repo-agent-1" rev-parse HEAD)" "$tip"
  assert_equal "$(cat "$WT_ROOT/repo-agent-1/file.txt")" 'landed elsewhere'
  assert_equal "${GIT_CONFIG_COUNT:-0}" "$before" # the rewrite stayed in the switch's subshell
}

@test "wt prepare refetches once after a ref-lock race, and a fetch that still fails names git's cause (ar-3220)" {
  # 2026-12-01 22:08: a session's own fetch moved origin/main while dispatch's wt ran its fetch in
  # the same repo: "cannot lock ref ... is at X but expected Y", and the session was cut off the
  # local trunk. The git stub loses the race on the first fetch only; the retry reads the new value.
  make_repo
  git clone --quiet "$ORIGIN" "$SANDBOX/other"
  git -C "$SANDBOX/other" commit --quiet --allow-empty -m landed-elsewhere
  git -C "$SANDBOX/other" push --quiet origin main
  tip=$(git -C "$ORIGIN" rev-parse main)
  mkdir -p "$SANDBOX/bin"
  REAL_GIT=$(command -v git)
  export REAL_GIT FETCH_LOG="$SANDBOX/fetches" FETCH_FAIL=race
  cat >"$SANDBOX/bin/git" <<'STUB'
#!/bin/sh
[ "$3" = fetch ] || exec "$REAL_GIT" "$@"
echo x >>"$FETCH_LOG"
case "$FETCH_FAIL" in
race) [ -e "$FETCH_LOG.raced" ] || { : >"$FETCH_LOG.raced"; echo "error: cannot lock ref 'refs/remotes/origin/main': is at a but expected b" >&2; exit 1; } ;;
fatal) echo "fatal: unable to access 'https://git.invalid/o/repo.git/': Could not resolve host: git.invalid" >&2; exit 128 ;;
esac
exec "$REAL_GIT" "$@"
STUB
  chmod +x "$SANDBOX/bin/git"
  export PATH="$SANDBOX/bin:$PATH"
  agent-core wt prepare "$MAIN" "$WT_ROOT/repo-agent-1" 1 fresh 2>"$SANDBOX/err"
  run cat "$SANDBOX/err"
  refute_output --partial 'fetch failed'
  assert_equal "$(git -C "$WT_ROOT/repo-agent-1" rev-parse HEAD)" "$tip"
  assert_equal "$(wc -l <"$SANDBOX/fetches")" 2
  # NEGATIVE CONTROL: any other failure is not retried, and the warning carries git's fatal: line
  rm -f "$SANDBOX/fetches"
  export FETCH_FAIL=fatal
  agent-core wt prepare "$MAIN" "$WT_ROOT/repo-agent-2" 2 fresh 2>"$SANDBOX/err"
  run cat "$SANDBOX/err"
  assert_output --partial "fetch failed (fatal: unable to access 'https://git.invalid/o/repo.git/': Could not resolve host: git.invalid); cutting off the local trunk"
  assert_equal "$(wc -l <"$SANDBOX/fetches")" 1
  # a killed fetch prints nothing of its own, so the cause names the bound (agent-core runs timeout from PATH)
  printf '#!/bin/sh\nexit 124\n' >"$SANDBOX/bin/timeout" && chmod +x "$SANDBOX/bin/timeout"
  run repo_fetch "$MAIN" 7 origin
  assert_failure
  assert_output 'timed out after 7s'
}

@test "gc fetches each repo over the host's own credentials, and a failure names git's cause (ar-3218)" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  git -C "$MAIN" remote set-url origin gh.invalid:o/repo.git
  export GIT_SSH_COMMAND='sh -c "echo refused-by-ssh >&2; exit 255"' # a broken wiring fails here
  # The fetch runs as `agent-core forge creds agent-core forge fetch` (host_creds; its own tests: forge_pr's). This
  # stand-in rewrites a URL only it can, so the fetch works only through it.
  mv "$SANDBOX/bin/agent-core" "$SANDBOX/bin/agent-core.real"
  cat >"$SANDBOX/bin/agent-core" <<STUB
#!/usr/bin/env bash
[ "\$1 \$2" = "forge creds" ] || exec "$SANDBOX/bin/agent-core.real" "\$@"
shift 2
printf '%s\n' "\$(basename "\$1") \$2 \$3" >>"$SANDBOX/creds-calls"
export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0="url.$ORIGIN.insteadOf" GIT_CONFIG_VALUE_0=gh.invalid:o/repo.git
exec "\$@"
STUB
  chmod +x "$SANDBOX/bin/agent-core"
  run wt gc -n
  assert_success
  refute_output --partial 'fetch --prune failed'
  grep -qx 'agent-core forge fetch' "$SANDBOX/creds-calls" || fail "the fetch did not go over the host's credentials"
  # NEGATIVE CONTROL: without the credentials the URL stays on ssh, which refuses, and the warning says why
  mv -f "$SANDBOX/bin/agent-core.real" "$SANDBOX/bin/agent-core"
  run wt gc -n
  assert_output --partial 'fetch --prune failed in'
  assert_output --partial 'Could not read from remote repository'
}

@test "a host whose gh holds no token keeps GitHub on its own transport" {
  make_empty_submodule
  github_over_https() { : >"$SANDBOX/https-called"; }
  so_forgejo_git_env() { :; }
  gh_has_token() { false; }
  run agent-core wt recycle "$WT" 1 origin/main
  assert_success
  [ ! -e "$SANDBOX/https-called" ] || fail "github_over_https ran with no gh token"
}

@test "a failed update on an already-filled submodule still only warns" {
  # Behind is usable; only empty stops the start. C3 was never pushed, and the main checkout's
  # copy that agent-core wt recycle would borrow it from is gone, so `update` cannot get it.
  make_drifted_submodule
  git -C "$WT" submodule update --quiet
  git -C "$MAIN/sub" commit --quiet --allow-empty -m c3
  git -C "$MAIN" commit --quiet -am 'sub at c3'
  git -C "$MAIN" push --quiet origin main
  rm -f "$MAIN/sub/.git"
  run agent-core wt recycle "$WT" 1 origin/main
  assert_success
  assert_output --partial 'are not at origin/main'
}

@test "a module store path in the shared URL is restored from .gitmodules" {
  # 2026-11-08: the URL named agent-55's own store, and every clone in the repo failed on it.
  make_empty_submodule
  git -C "$MAIN" config submodule.sub.url "$MAIN/.git/worktrees/platform-agent-55/modules/sub"
  run agent-core wt recycle "$WT" 1 origin/main
  assert_success
  assert_output --partial 'restoring the one in .gitmodules'
  run git -C "$MAIN" config --get submodule.sub.url
  assert_output "$SUBORIGIN"
  run git -C "$WT/sub" rev-parse HEAD
  assert_output "$C2"
}

@test "a fresh worktree also gets the shared URL restored" {
  make_drifted_submodule
  git -C "$MAIN" config submodule.sub.url "$MAIN/.git/modules/sub"
  SLOT="$WT_ROOT/platform-agent-2"
  run agent-core wt prepare "$MAIN" "$SLOT" 2 fresh
  assert_success
  run git -C "$MAIN" config --get submodule.sub.url
  assert_output "$SUBORIGIN"
}

@test "a local mirror URL that is not a module store is left alone" {
  make_drifted_submodule
  git -C "$MAIN" config submodule.sub.url "$SANDBOX/mirror.git"
  run agent-core wt heal-submodule-urls "$WT"
  assert_success
  assert_output ''
  run git -C "$MAIN" config --get submodule.sub.url
  assert_output "$SANDBOX/mirror.git"
}

@test "recycling takes a submodule's new commit from the main checkout, not the network" {
  # The main fetch already brought it into the main checkout's copy; each worktree has its
  # own submodule store, and fetching it again was ~1s of ssh to github per recycle. C3
  # exists only upstream and in $MAIN/sub, and upstream then goes away: only a local fetch
  # can reach it.
  make_drifted_submodule
  git -C "$WT" submodule update --quiet
  git -C "$SANDBOX/subwork" commit --quiet --allow-empty -m c3
  C3=$(git -C "$SANDBOX/subwork" rev-parse HEAD)
  git -C "$SANDBOX/subwork" push --quiet origin main
  git -C "$MAIN/sub" fetch --quiet origin
  git -C "$MAIN/sub" checkout --quiet "$C3"
  git -C "$MAIN" commit --quiet -am 'sub at c3'
  git -C "$MAIN" push --quiet origin main
  git -C "$MAIN" fetch --quiet origin
  mv "$SUBORIGIN" "$SUBORIGIN.offline"
  run agent-core wt recycle "$WT" 1 origin/main
  assert_success
  run git -C "$WT/sub" rev-parse HEAD
  assert_output "$C3"
  run git -C "$WT" status --porcelain
  assert_output ''
  # Borrowed is not pushed: this store never saw C3 on a remote, and must not claim it did.
  run agent-core wt submodule-pushed "$WT/sub"
  assert_failure
}

@test "a submodule commit already fetched but on no ref is still borrowed from main" {
  # `update` treats a commit no ref reaches as missing and goes to the network for it, so
  # "the object exists" is not enough to skip the local fetch. Same fixture as above, but C3
  # is first fetched into FETCH_HEAD only.
  make_drifted_submodule
  git -C "$WT" submodule update --quiet
  git -C "$SANDBOX/subwork" commit --quiet --allow-empty -m c3
  C3=$(git -C "$SANDBOX/subwork" rev-parse HEAD)
  git -C "$SANDBOX/subwork" push --quiet origin main
  git -C "$MAIN/sub" fetch --quiet origin
  git -C "$MAIN/sub" checkout --quiet "$C3"
  git -C "$MAIN" commit --quiet -am 'sub at c3'
  git -C "$MAIN" push --quiet origin main
  git -C "$MAIN" fetch --quiet origin
  git -C "$WT/sub" fetch --quiet "$MAIN/sub" "$C3" # FETCH_HEAD, no ref
  mv "$SUBORIGIN" "$SUBORIGIN.offline"
  run agent-core wt recycle "$WT" 1 origin/main
  assert_success
  run git -C "$WT/sub" rev-parse HEAD
  assert_output "$C3"
}

@test "recycling never smudges LFS through the worktree's own submodule store" {
  # A smudge here is a download into a per-worktree store (4.2 GB on unity-core-playground).
  # Stub git-lfs and record what the smudge filter would have been asked to do.
  make_drifted_submodule lfs
  mkdir -p "$SANDBOX/bin"
  # Real git-lfs reads GIT_LFS_SKIP_SMUDGE itself (git still calls the filter), so the stub
  # logs a smudge only when it would have fetched.
  cat >"$SANDBOX/bin/git-lfs" <<EOF
#!/bin/sh
case "\$1" in
smudge) [ "\$GIT_LFS_SKIP_SMUDGE" = 1 ] || echo smudge >>"$SANDBOX/lfs.log"; cat ;;
*) echo "\$*" >>"$SANDBOX/lfs.log" ;;
esac
exit 0
EOF
  chmod +x "$SANDBOX/bin/git-lfs"
  export PATH="$SANDBOX/bin:$PATH"
  export GIT_CONFIG_COUNT=3 GIT_CONFIG_KEY_1=filter.lfs.smudge GIT_CONFIG_VALUE_1='git-lfs smudge -- %f' \
    GIT_CONFIG_KEY_2=filter.lfs.clean GIT_CONFIG_VALUE_2=cat
  touch "$SANDBOX/lfs.log"
  run agent-core wt recycle "$WT" 1 origin/main
  assert_success
  run grep -c '^smudge' "$SANDBOX/lfs.log"
  assert_output 0
  run grep -c '^checkout' "$SANDBOX/lfs.log"
  assert_output 1
  # Only what c1 -> c2 changed, never a bare whole-tree scan (20s+ on asset-library).
  run grep '^checkout' "$SANDBOX/lfs.log"
  assert_output 'checkout -- .gitattributes a.bin'
}

@test "recycling skips lfs checkout in a submodule that did not move" {
  # On unity-core-playground that scan is 28k LFS files in asset-library, 20s+ of a recycle,
  # and it bought nothing when the pointer had not changed.
  make_drifted_submodule lfs
  git -C "$WT" submodule update --quiet # already at the trunk's C2: nothing will move
  mkdir -p "$SANDBOX/bin"
  cat >"$SANDBOX/bin/git-lfs" <<EOF
#!/bin/sh
case "\$1" in
smudge | clean) cat ;;
*) echo "\$1" >>"$SANDBOX/lfs.log" ;;
esac
exit 0
EOF
  chmod +x "$SANDBOX/bin/git-lfs"
  export PATH="$SANDBOX/bin:$PATH"
  touch "$SANDBOX/lfs.log"
  run agent-core wt recycle "$WT" 1 origin/main
  assert_success
  run git -C "$WT/sub" rev-parse HEAD
  assert_output "$C2"
  run grep -c '^checkout' "$SANDBOX/lfs.log"
  assert_output 0
}

# ── Repo resolution ──────────────────────────────────────────────────────────
@test "the main repo resolves identically from inside a linked worktree" {
  # `wt new` run inside dotfiles-agent-1 must cut dotfiles-agent-2, not
  # dotfiles-agent-1-agent-1. --git-common-dir is what makes the answer position-independent.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  run main_checkout "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output "$MAIN"
}

@test "inside a submodule the main repo is the submodule's checkout" {
  # Its --git-common-dir is <super>/.git/modules/sub, not */.git: this read as a bare repo
  # and `wt new` died with "not inside a git repository" (ar-255).
  make_drifted_submodule
  run main_checkout "$MAIN/sub"
  assert_success
  assert_output "$MAIN/sub"
  git -C "$MAIN/sub" worktree add --quiet "$WT_ROOT/sub-agent-1" -b agent-1
  run main_checkout "$WT_ROOT/sub-agent-1"
  assert_success
  assert_output "$MAIN/sub"
  # A superproject worktree's submodule keeps its store under .git/worktrees/<n>/modules.
  run main_checkout "$WT/sub"
  assert_success
  assert_output "$WT/sub"
}

@test "a deinitialised submodule resolves to nothing, not a missing checkout" {
  make_drifted_submodule
  git -C "$MAIN/sub" worktree add --quiet "$WT_ROOT/sub-agent-1" -b agent-1
  rm -rf "$MAIN/sub"
  run main_checkout "$WT_ROOT/sub-agent-1"
  assert_failure
}

@test "a submodule's main checkout is never listed as one of its worktrees" {
  # git names a submodule's main worktree by its .git/modules dir, which matched no path.
  make_drifted_submodule
  git -C "$MAIN/sub" worktree add --quiet "$WT_ROOT/sub-agent-1" -b agent-1
  run agent-core wt worktrees-of "$MAIN/sub"
  assert_success
  assert_output "$WT_ROOT/sub-agent-1	agent-1"
}

@test "a bare repo still resolves to nothing" {
  git init --quiet --bare "$SANDBOX/bare.git"
  run main_checkout "$SANDBOX/bare.git"
  assert_failure
}

@test "a directory outside any repo resolves to nothing" {
  mkdir -p "$SANDBOX/not-a-repo"
  run main_checkout "$SANDBOX/not-a-repo"
  assert_failure
}

@test "the default branch comes from origin/HEAD when it is set" {
  make_repo
  git -C "$MAIN" symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/main
  run agent-core wt default-branch "$MAIN"
  assert_success
  assert_output 'main'
}

@test "git config wt.trunk overrides origin/HEAD" {
  make_repo
  git -C "$MAIN" symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/main
  git -C "$MAIN" config wt.trunk develop
  run agent-core wt default-branch "$MAIN"
  assert_success
  assert_output 'develop'
}

@test "a Forgejo-canonical repo's trunk remote is its forge, any other repo's is origin (ar-3218)" {
  make_repo
  git -C "$MAIN" remote add forgejo https://git.example.test/me/repo.git
  export SO_FORGEJO_HOSTS=git.example.test
  # NEGATIVE CONTROL: no mirror marker, so the forge remote is not where it lands
  run agent-core wt trunk-remote "$MAIN"
  assert_output origin
  mkdir -p "$MAIN/.forgejo/workflows"
  : > "$MAIN/.forgejo/workflows/mirror-to-github.yaml"
  run agent-core wt trunk-remote "$MAIN"
  assert_output forgejo
}

@test "wt prepare fetches the forge and cuts off its tip in a clone with no origin (ar-3218)" {
  # razer-laptop's home-config clone has only a `forgejo` remote: `fetch origin` failed every
  # dispatch start there, and the cut went off a local master 414 commits behind the forge.
  FORGE="$SANDBOX/forge.git"
  MAIN="$SANDBOX/repo"
  git init --quiet --bare -b main "$FORGE"
  git init --quiet -b main "$MAIN"
  git -C "$MAIN" commit --quiet --allow-empty -m seed
  # The forge's URL names a listed host, as the trunk-remote rule reads it; the ssh stub serves it
  # from the bare repo.
  export SO_FORGEJO_HOSTS=git.example.test FORGE
  printf '%s\n' '#!/bin/sh' 'for a; do last=$a; done' 'exec "${last%% *}" "$FORGE"' >"$SANDBOX/fake-ssh"
  chmod +x "$SANDBOX/fake-ssh"
  # git runs it through sh, and the sandbox path has a space
  GIT_SSH_COMMAND=$(printf '%q' "$SANDBOX/fake-ssh")
  export GIT_SSH_COMMAND
  git -C "$MAIN" remote add forgejo git@git.example.test:me/repo.git
  mkdir -p "$MAIN/.forgejo/workflows"
  : >"$MAIN/.forgejo/workflows/mirror-to-github.yaml"
  git -C "$MAIN" push --quiet -u forgejo main
  git clone --quiet "$FORGE" "$SANDBOX/other"
  git -C "$SANDBOX/other" commit --quiet --allow-empty -m landed-elsewhere
  git -C "$SANDBOX/other" push --quiet origin main
  tip=$(git -C "$FORGE" rev-parse main)
  run agent-core wt prepare "$MAIN" "$WT_ROOT/repo-agent-1" 1 fresh
  assert_success
  refute_output --partial 'fetch failed'
  assert_equal "$(git -C "$WT_ROOT/repo-agent-1" rev-parse HEAD)" "$tip"
}

@test "wt prepare with a pinned commit cuts the branch from it, not the trunk; a commit the fetch does not bring is refused (ar-3852)" {
  make_repo
  git -C "$MAIN" checkout --quiet -b pr-head
  git -C "$MAIN" commit --quiet --allow-empty -m "an open PR's work"
  pr_sha=$(git -C "$MAIN" rev-parse HEAD)
  git -C "$MAIN" push --quiet origin pr-head
  git -C "$MAIN" checkout --quiet main
  git -C "$MAIN" branch --quiet -D pr-head
  run agent-core wt prepare "$MAIN" "$WT_ROOT/platform-agent-1" 1 fresh "$pr_sha"
  assert_success
  assert_equal "$(git -C "$WT_ROOT/platform-agent-1" rev-parse HEAD)" "$pr_sha"
  # NEGATIVE CONTROL: no pin, the same cut starts on the trunk.
  run agent-core wt prepare "$MAIN" "$WT_ROOT/platform-agent-2" 2 fresh
  assert_success
  assert_equal "$(git -C "$WT_ROOT/platform-agent-2" rev-parse HEAD)" "$(git -C "$MAIN" rev-parse origin/main)"
  # A pin that is no commit here fails the cut: it never falls back to the trunk.
  run agent-core wt prepare "$MAIN" "$WT_ROOT/platform-agent-3" 3 fresh 1111111111111111111111111111111111111111
  assert_failure
  assert_output --partial "no commit in"
  [ ! -d "$WT_ROOT/platform-agent-3" ] || fail "cut a worktree off a commit that is not there"
}

# tests/vendor: a new tree gets the main checkout's bats
@test "wt prepare links tests/vendor to the main checkout's when the repo ignores it, and only then" {
  make_repo
  mkdir -p "$MAIN/tests/vendor/bats-core/bin"
  printf 'tests/vendor\n' > "$MAIN/.gitignore"
  : > "$MAIN/tests/x.bats"
  git -C "$MAIN" add .gitignore tests/x.bats
  git -C "$MAIN" commit --quiet -m tests
  git -C "$MAIN" push --quiet origin main
  run agent-core wt prepare "$MAIN" "$WT_ROOT/platform-agent-1" 1 fresh
  assert_success
  assert_equal "$(readlink "$WT_ROOT/platform-agent-1/tests/vendor")" "$MAIN/tests/vendor"
  [ -z "$(git -C "$WT_ROOT/platform-agent-1" status --porcelain)" ] || fail "the link shows as dirt"
  # NEGATIVE CONTROL: a repo that does not ignore tests/vendor gets no link, and the cut still succeeds.
  git -C "$MAIN" rm --quiet .gitignore
  git -C "$MAIN" commit --quiet -m unignore
  git -C "$MAIN" push --quiet origin main
  run agent-core wt prepare "$MAIN" "$WT_ROOT/platform-agent-2" 2 fresh
  assert_success
  [ ! -e "$WT_ROOT/platform-agent-2/tests/vendor" ] && [ ! -L "$WT_ROOT/platform-agent-2/tests/vendor" ] || fail "linked an unignored path"
}

@test "wt prepare gives a fresh tree a copy of the main checkout's crate build, so its tracked link into it runs (ar-8514)" {
  # dotfiles' .local/bin/agent-queue links into the Cargo workspace's git-ignored target/, so a cut tree's
  # link dangled until someone ran cargo there, and local bats iteration on it failed.
  make_repo
  mkdir -p "$MAIN/.local/bin" "$MAIN/.local/src/target/release"
  ln -s ../src/target/release/tool "$MAIN/.local/bin/tool"
  printf '/target\n' >"$MAIN/.local/src/.gitignore"
  git -C "$MAIN" add .local
  git -C "$MAIN" commit --quiet -m crate
  git -C "$MAIN" push --quiet origin main
  # build <path> <name> <--version exit>: a front stub that prints its name and answers --version so.
  build() { printf '#!/bin/sh\n[ "$1" = --version ] && exit %s\necho %s\n' "$3" "$2" >"$1" && chmod +x "$1"; }
  build "$MAIN/.local/src/target/release/tool" main-build 0
  WT="$WT_ROOT/platform-agent-1"
  run agent-core wt prepare "$MAIN" "$WT" 1 fresh
  assert_success
  refute_output --partial crate_borrow
  # Checked before the run, so the bug reads as itself, not as the shell's missing-file error.
  [ -x "$WT/.local/bin/tool" ] || fail "the tree's .local/bin/tool dangles: wt prepare gave it no build"
  run "$WT/.local/bin/tool"
  assert_output main-build
  # A copy, never a link: the front finds its bash from its own path, so it must sit in the tree.
  [ -f "$WT/.local/src/target/release/tool" ] && [ ! -L "$WT/.local/src/target/release/tool" ] || fail "the build is not a copy in the tree"
  assert_equal "$(git -C "$WT" status --porcelain)" ""
  # A tree's own build that runs is kept; one whose --version refuses (built against older bash) is replaced.
  # These run the bash twin tests/fail-before.sh keeps; the Rust one's own test is deploy::tests' crate_borrow_*.
  . "$REPO_ROOT/.local/lib/crate-links.sh"
  build "$WT/.local/src/target/release/tool" own-build 0
  run crate_borrow "$MAIN" "$WT"
  assert_success
  run "$WT/.local/bin/tool"
  assert_output own-build
  build "$WT/.local/src/target/release/tool" stale-build 3
  run crate_borrow "$MAIN" "$WT"
  assert_success
  run "$WT/.local/bin/tool"
  assert_output main-build
  # NEGATIVE CONTROL: a main build that does not fit the tree either is copied, named, and fails the call.
  build "$MAIN/.local/src/target/release/tool" skewed-build 3
  build "$WT/.local/src/target/release/tool" stale-build 3
  run crate_borrow "$MAIN" "$WT"
  assert_failure
  assert_output --partial "crate_borrow: tool: the copy's --version refused"
}

@test "crate_borrow replaces a tree's build that checks no bash unless it is the main checkout's (ar-11282)" {
  # An all-Rust front's --version prints `bash none` and exits 0 however old it is, so a tree kept a
  # fleet-shepherd from before .githooks/post-checkout linked to it, and every checkout there failed.
  . "$REPO_ROOT/.local/lib/crate-links.sh"
  MAIN="$SANDBOX/main" WT="$SANDBOX/tree"
  for d in "$MAIN" "$WT"; do
    mkdir -p "$d/.local/bin" "$d/.local/src/target/release"
    ln -s ../src/target/release/tool "$d/.local/bin/tool"
  done
  # build <path> <name> <--version line>: a front stub that prints its name and answers --version with the line.
  build() { printf '#!/bin/sh\n[ "$1" = --version ] && { echo "%s"; exit 0; }\necho %s\n' "$3" "$2" >"$1" && chmod +x "$1"; }
  build "$WT/.local/src/target/release/tool" old-build "tool 0.1.0 src old bash none"
  # NEGATIVE CONTROL: with no build in the main checkout the tree's own is kept, and the call passes.
  run crate_borrow "$MAIN" "$WT"
  assert_success
  assert_equal "$("$WT/.local/bin/tool")" old-build
  build "$MAIN/.local/src/target/release/tool" main-build "tool 0.1.0 src new bash none"
  run crate_borrow "$MAIN" "$WT"
  assert_success
  assert_equal "$("$WT/.local/bin/tool")" main-build
  build "$WT/.local/src/target/release/tool" same-build "tool 0.1.0 src new bash none"
  run crate_borrow "$MAIN" "$WT"
  assert_equal "$("$WT/.local/bin/tool")" same-build
  build "$WT/.local/src/target/release/tool" bash-build "tool 0.1.0 src old bash abc123"
  run crate_borrow "$MAIN" "$WT"
  assert_equal "$("$WT/.local/bin/tool")" bash-build
  # A main build that refuses never replaces one that runs.
  build "$WT/.local/src/target/release/tool" old-build "tool 0.1.0 src old bash none"
  printf '#!/bin/sh\nexit 3\n' >"$MAIN/.local/src/target/release/tool"
  run crate_borrow "$MAIN" "$WT"
  assert_success
  assert_equal "$("$WT/.local/bin/tool")" old-build
}

@test "wt prepare refreshes a recycled tree's builds before its checkout runs a hook linked to one (ar-11282)" {
  # dotfiles' .githooks/post-checkout links to .local/bin/fleet-shepherd, in a worktree the tree's own
  # copy; an old copy died on git's hook args, git made that the checkout's exit, and the recycle failed.
  make_repo
  mkdir -p "$MAIN/.local/bin" "$MAIN/.local/src/target/release" "$MAIN/.githooks"
  ln -s ../src/target/release/tool "$MAIN/.local/bin/tool"
  ln -s ../.local/bin/tool "$MAIN/.githooks/post-checkout"
  printf '/target\n' >"$MAIN/.local/src/.gitignore"
  git -C "$MAIN" add .local .githooks
  git -C "$MAIN" commit --quiet -m crate
  git -C "$MAIN" push --quiet origin main
  git -C "$MAIN" config core.hooksPath .githooks
  # build <path> <--version line> <exit of every other call>
  build() { printf '#!/bin/sh\n[ "$1" = --version ] && { echo "%s"; exit 0; }\nexit %s\n' "$2" "$3" >"$1" && chmod +x "$1"; }
  build "$MAIN/.local/src/target/release/tool" "tool 0.1.0 src new bash none" 0
  WT="$WT_ROOT/platform-agent-1"
  git -C "$MAIN" worktree add --quiet "$WT" -b agent-1 origin/main
  mkdir -p "$WT/.local/src/target/release"
  build "$WT/.local/src/target/release/tool" "tool 0.1.0 src old bash none" 1
  # NEGATIVE CONTROL: the tree's hook, as it stands, fails.
  run "$WT/.githooks/post-checkout" a b 1
  assert_failure
  printf 'next\n' >"$MAIN/file.txt"
  git -C "$MAIN" commit --quiet -am next
  git -C "$MAIN" push --quiet origin main
  run agent-core wt prepare "$MAIN" "$WT" 1 recycle
  assert_success
  assert_output --partial 'reusing idle'
  assert_equal "$(git -C "$WT" rev-parse HEAD)" "$(git -C "$MAIN" rev-parse origin/main)"
}
