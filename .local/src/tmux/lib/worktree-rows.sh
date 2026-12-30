# shellcheck shell=bash
# worktree lib: the picker rows (scan, list, preview) and slot allocation: next slot, recycle, lock, focus, pane command, cmd_run.
# Functions and constants only. worktree.sh sources every part after it sets its globals (SELF, WT_ROOT, WT_SERVER, WT_LOG, WT_LOCK_DIR, WT_PROJECT_MAP)
# and the parts read them at call time, so source one on its own only after those are set; the order among parts does not matter.

# wt_scan_repos -- every main repo worth listing worktrees for, one absolute path per line.
wt_scan_repos() {
  {
    local d p
    for d in "$WT_ROOT"/*; do
      [ -d "$d" ] || continue
      main_checkout "$d"
    done
    if panel_have jq && [ -f "$WT_PROJECT_MAP" ]; then
      while IFS= read -r p; do
        [ -d "$p" ] && main_checkout "$p"
      done < <(jq -r '.paths | keys[]' "$WT_PROJECT_MAP" 2>/dev/null)
    fi
  } 2>/dev/null | sort -u
}

# wt_worktrees_of <main-repo> -- `path<TAB>branch` for every LINKED worktree, main excluded.
# The main is the first record, skipped by position: in a submodule git names it by its
# .git/modules dir, which matches no checkout path.
wt_worktrees_of() {
  git -C "$1" worktree list --porcelain 2>/dev/null |
    awk '
      /^worktree /  { n++; path = substr($0, 10); branch = "" ; next }
      /^branch /    { branch = substr($0, 8); sub(/^refs\/heads\//, "", branch) }
      /^detached$/  { branch = "(detached)" }
      /^$/          { if (n > 1 && path != "") print path "\t" branch; path = "" }
      END           { if (n > 1 && path != "") print path "\t" branch }
    '
}

# One row: path, name, branch, state, then the human label LAST so --with-nth can hide the
# rest. State is a single machine-readable word, which is what the tests assert on.
wt_row() {
  local path="$1" branch="$2" base="$3" sessions="$4"
  local name dirty state glyph note

  name="$(basename "$path")"
  # A gone directory has no status to fail; it reads as not landed, as before.
  dirty=0
  if [ -d "$path" ] && ! dirty=$(agent-core wt dirty-count "$path"); then
    state=dirty
    glyph="$G_ATTN"
    note="git status fails: $dirty"
  elif [ "$dirty" -gt 0 ]; then
    state=dirty
    glyph="$G_ATTN"
    note="$dirty uncommitted"
  elif ! agent-core wt landed "$path" "$base"; then
    state=unlanded
    glyph="$G_IDLE"
    note="not landed"
  else
    state=reapable
    glyph="$G_OK"
    note="reapable"
  fi

  # A live session is the loudest fact about a worktree you are choosing between, so it wins
  # the glyph -- but not the state, which is about whether the work is safe to throw away.
  if grep -qxF "$name" <<<"$sessions"; then
    glyph="$G_BUSY"
    note="$note, session live"
  fi

  printf '%s\t%s\t%s\t%s\t%s %-28s %s%s%s  %s%s%s\n' \
    "$path" "$name" "$branch" "$state" \
    "$(panel_paint "$glyph")" "$name" \
    "$C_BOX" "$branch" "$C_OFF" \
    "$C_DIM" "$note" "$C_OFF"
}

cmd_list() {
  local sessions main repo def base line path branch
  sessions="$(wt_live_sessions)"

  while IFS= read -r main; do
    [ -n "$main" ] || continue
    def=$(agent-core wt default-branch "$main") || continue
    base=$(agent-core wt base-ref "$main" "$def") || continue
    while IFS= read -r line; do
      path="${line%%$PANEL_TAB*}"
      branch="${line#*$PANEL_TAB}"
      [ -n "$path" ] && wt_row "$path" "$branch" "$base" "$sessions"
    done < <(wt_worktrees_of "$main")
  done < <(wt_scan_repos)
}

cmd_preview() {
  local path="${1:-}" reason
  [ -n "$path" ] || return 0
  panel_head "$(basename "$path")"
  printf '%s%s%s\n\n' "$C_DIM" "$path" "$C_OFF"

  if [ ! -d "$path" ]; then
    panel_hint 'directory is gone'
    return 0
  fi

  printf '%sbranch%s  %s\n' "$C_DIM" "$C_OFF" "$(git -C "$path" branch --show-current 2>/dev/null)"
  if reason=$(wt_reap_reason "$path"); then
    printf '%sreap%s    %s%s%s\n' "$C_DIM" "$C_OFF" "$C_SEL" 'eligible' "$C_OFF"
  else
    printf '%sreap%s    %sheld: %s%s\n' "$C_DIM" "$C_OFF" "$C_INP" "$reason" "$C_OFF"
  fi

  printf '\n'
  panel_head 'status'
  git -C "$path" status --short 2>/dev/null | awk 'NR<=20'
  printf '\n'
  panel_head 'commits'
  git -C "$path" log --oneline -8 2>/dev/null
}

# ── Verbs ────────────────────────────────────────────────────────────────────

# wt_slot_candidates <repo-name> <main-repo> -- the cut agent-N slots of <main-repo> that pass
# wt_reap_reason now, lowest first, one number a line. Run before the repo lock: it is most of the
# pick (dotfiles at load 20, 56 slots: 34s, of which 14s was a tmux has-session per slot per server,
# and starts queued on the lock failed past WT_LOCK_WAIT, ar-11782).
wt_slot_candidates() {
  local repo="$1" main="$2" n path owner cut live
  # one store read and one walk of its heads for the scan, in a file its verbs read (agent-core
  # wt scan-warm), made at the first slot that reaches the work check. Its EXIT trap removes it on
  # a kill; the caller runs this in $(...), so the trap is the subshell's own.
  local -x WT_SCAN_FILE
  WT_SCAN_FILE=$(mktemp) || return 1
  # shellcheck disable=SC2064 # the path is fixed now
  trap "rm -f $(printf '%q' "$WT_SCAN_FILE")" EXIT
  cut=$(for path in "$WT_ROOT/$repo-agent-"[1-9]*; do
    [ ! -e "$path" ] || printf '%s\n' "${path##*-agent-}"
  done | grep -xE '[0-9]+' | sort -n)
  # wt_reap_reason includes the live-session and open-pane checks, on every server, but only
  # AFTER its git work check: ~1s a slot on unity-core-playground (status across a 150k-file
  # submodule). A live session pins the slot either way, and one read of the live names
  # answers that for every slot.
  live=$(wt_live_sessions)
  for n in $cut; do
    path="$WT_ROOT/$repo-agent-$n"
    if ! grep -qxF -- "$repo-agent-$n" <<<"$live" && ! wt_slot_claimed "$repo-agent-$n" &&
      owner=$(main_checkout "$path") && [ "$owner" = "$main" ] &&
      { [ -s "$WT_SCAN_FILE" ] || agent-core wt scan-warm "$WT_SCAN_FILE" "$main"; } &&
      wt_reap_reason "$path" >/dev/null; then
      printf '%s\n' "$n"
    fi
  done
  rm -f "$WT_SCAN_FILE"; trap - EXIT
  return 0
}

# wt_next_slot <repo-name> <main-repo> [<candidates>] -- `N<TAB>fresh` or `N<TAB>recycle` for the
# agent-N that `new` takes: the lowest idle one, else the lowest free number. Numbers have no ceiling.
#
# recycle: the directory is a worktree of THIS repo and wt_reap_reason passes -- clean,
# landed, no session, no pane. The same predicate that would let `gc` delete it, so reusing
# it can lose nothing that deleting it would not. Without this, a session killed any way but
# `wt done` pins its slot forever and N ratchets (unity-core-playground reached agent-15 with
# eight of those idle).
#
# fresh: the directory is gone and no session holds the name. A branch left from an earlier
# cut does not pin the slot: every cut starts on a new name (agent-core wt branch-name), so nothing
# here ever resets an old branch, and `wt gc` prunes the merged ones.
#
# RECYCLE BEATS FRESH, whatever the numbers: a fresh slot is
# cut only when no idle one exists (1 busy, 2 free, 3 idle -> 3). A fresh slot is a full
# checkout with cold build state; on unity-core-playground that is the freeze Prefix+F was
# known for plus a Unity reimport, and it was taking hole 15 while 20 and 27 sat idle. Small
# numbers are nice for agent-panel's `3:1` labels, not worth minutes per agent.
#
# <candidates> is wt_slot_candidates' list, taken BEFORE the repo lock; only the occupied half of the
# reap check runs again here, under it (ar-11782). Without it the list is taken now.
wt_next_slot() {
  local repo="$1" main="$2" n path live cands
  if [ "$#" -ge 3 ]; then cands="$3"; else cands=$(wt_slot_candidates "$repo" "$main"); fi
  for n in $cands; do
    path="$WT_ROOT/$repo-agent-$n"
    # Between the list and the lock another `wt new` can claim the slot, or a session or a pane
    # can open in it; that is the occupied half. The work half changes only by someone working in
    # the tree, who is in that half too.
    if [ -d "$path" ] && wt_occupied_reason "$path" >/dev/null; then
      printf '%s\trecycle\n' "$n"
      return 0
    fi
  done
  # A live session pins its slot even with the directory gone. Its worktree can be
  # removed out from under it (an agent running `rm -rf` or `remove -f -f` past
  # wt_hold), and handing the slot out again landed the new worktree in the OLD session:
  # wt_ensure_session found the name taken and reused it, so you arrived among panes
  # still sitting in the deleted directory. One read of the live names, so the search always ends.
  live=$(wt_live_sessions)
  n=1
  while path="$WT_ROOT/$repo-agent-$n"; [ -e "$path" ] || wt_slot_claimed "$repo-agent-$n" || grep -qxF -- "$repo-agent-$n" <<<"$live"; do
    n=$((n + 1))
  done
  # With no session, a hold that outlived its directory is dropped here: `rm -rf` or a husk
  # reap leaves the entry, and `prune` skips a locked one, so it would pin the slot for good.
  # An unlocked entry (a reap killed after its unlock) is dropped too: unlock fails on it, so
  # it must not gate the remove, or `git worktree add` refuses the path (ar-5133).
  { git -C "$main" worktree unlock "$path"; git -C "$main" worktree remove "$path"; } 2>/dev/null || :
  printf '%s\tfresh\n' "$n"
}

# wt_fill_unfilled <path> <heads> -- check out each submodule of <path> cloned but never checked
# out (agent-core wt submodule-unfilled) whose HEAD is the commit <path> records, and print <heads> (wt_recycle's
# `<displaypath> <sha>` lines) without the modules it filled, so their LFS files get the full
# checkout. agent-core wt dirty-count reads such a module as idle, and `submodule update` skips it when its
# HEAD is already the recorded commit, rc 0 and still empty. A clone that lacks the recorded commit
# (HEAD on its default branch) is left empty for agent-core wt empty-submodules to name.
wt_fill_unfilled() {
  local sub l filled=$'\n'
  while IFS=$'\t' read -r _ sub; do
    agent-core wt submodule-unfilled "$1/$sub" || continue
    [ "$(git -C "$1/$sub" rev-parse -q --verify HEAD)" = "$(git -C "$1" rev-parse -q --verify "HEAD:$sub")" ] || continue
    GIT_LFS_SKIP_SMUDGE=1 git -C "$1/$sub" reset --quiet --hard HEAD >&2 && filled+="$sub"$'\n'
  done < <(agent-core wt submodule-list "$1")
  while IFS= read -r l; do
    [ -z "$l" ] || [[ $filled == *$'\n'"${l% *}"$'\n'* ]] || printf '%s\n' "$l"
  done <<<"$2"
}

# wt_recycle <path> <n> <base> -- put an idle worktree on a new branch (agent-core wt branch-name) at <base>.
#
# In place rather than reap + add: the tree is clean, so a switch loses nothing tracked, and
# the ignored build state (Unity's Library/, node_modules) survives, which is minutes saved
# per agent. The branch it was on goes the way `reap` sends it -- `-d`, never `-D`.
wt_recycle() {
  local path="$1" branch base="$3" old main
  wt_end_leftovers "$path" || return 1
  old="$(git -C "$path" branch --show-current 2>/dev/null)"
  main=$(main_checkout "$path") || panel_fail "$path is no worktree of a repo now" || return 1
  branch=$(agent-core wt branch-name "$main" "$2") || return 1
  host_creds git -C "$path" switch --quiet -c "$branch" "$base" >&2 || return 1
  # Bring the already-initialised submodules to what <base> records; agent-core wt dirty-count waved
  # through a stale one as idle, so this is where it stops being stale. A failure that leaves a
  # checkout behind (offline, commit not fetchable) leaves the tree usable, so it warns. One
  # that leaves a submodule EMPTY does not: a session started on that tree has no engine to
  # build against, so the recycle fails and `new` starts nothing.
  #
  # NEVER smudge LFS here. A submodule's LFS store lives in ITS gitdir, one per worktree, so a
  # plain update re-downloads everything that store lacks: on unity-core-playground that was
  # 4.2 GB of External/asset-library, 20+ minutes behind Prefix+F with no output. Repos that
  # carry LFS submodules own the fetch (that one: scripts/setup/asset-library.sh, a shared
  # store plus reflinked checkout). `lfs checkout` then fills in whatever the module's
  # CONFIGURED store already holds, offline; anything it lacks stays a pointer for the repo's
  # own setup to fetch, which is exactly the state a fresh `worktree add` is in.
  #
  # And only on the files this update CHANGED. A bare `lfs checkout` scans the whole tree
  # (asset-library: 28k LFS files, 20s+); given paths it is 0.07s. wt_reap_reason already
  # proved the tree clean, so an unmoved file holds nothing its last checkout did not fill in.
  # A module with no recorded HEAD (initialised by this update) gets the full checkout.
  local heads empty='' updated=1
  agent-core wt heal-submodule-urls "$path"
  heads=$(git -C "$path" submodule foreach --quiet --recursive \
    'printf "%s %s\n" "$displaypath" "$(git rev-parse HEAD)"' 2>/dev/null)
  # Take each new submodule commit from the MAIN checkout's copy first. wt_prepare's fetch
  # already brought it there (git fetches submodules on demand when a pointer moves), but
  # every worktree has its own submodule store, so `update` went back to the network for it:
  # ~1s of ssh to github for unity-core, against 8ms locally. Anything the main copy lacks
  # is left to `update`, which fetches it from the network as before.
  #
  # Into a REF, refs/wt/main: `update` counts a commit as present only when a ref reaches it
  # (FETCH_HEAD does not; the skip test above is that same rule), and NOT under refs/remotes, where agent-core wt submodule-pushed would take a
  # commit that only the main checkout has for a pushed one.
  WT_MAIN="$main" git -C "$path" submodule foreach --quiet --recursive '
    git cat-file -e "$sha1^{commit}" 2>/dev/null &&
      [ -z "$(git rev-list -n 1 "$sha1" --not --all 2>/dev/null)" ] && exit 0
    [ -e "$WT_MAIN/$displaypath/.git" ] || exit 0
    git fetch --quiet --no-tags "$WT_MAIN/$displaypath" "+$sha1:refs/wt/main" >/dev/null 2>&1 || true' >&2
  # Over the host's own credentials (host_creds): a submodule's clone reads none of its
  # superproject's config, so on razer-laptop every recycle of a tree with an empty submodule failed.
  host_creds env GIT_LFS_SKIP_SMUDGE=1 git -C "$path" submodule update --recursive --quiet >&2 || updated=0
  heads=$(wt_fill_unfilled "$path" "$heads")
  empty=$(agent-core wt empty-submodules "$path")
  [ "$updated" = 1 ] || [ -n "$empty" ] || panel_warn "submodules in $path are not at $base; run git submodule update there"
  if panel_have git-lfs; then
    WT_SUB_HEADS="$heads" git -C "$path" submodule foreach --quiet --recursive '
      old=$(printf "%s\n" "$WT_SUB_HEADS" | while IFS= read -r l; do
        [ "${l% *}" = "$displaypath" ] && printf %s "${l##* }"; done)
      [ -z "$old" ] && { git lfs checkout >/dev/null 2>&1 || true; exit 0; }
      # Empty means nothing to fill, and xargs without -r (not on BSD) would run a bare
      # `lfs checkout` -- the full scan -- on no input.
      [ -z "$(git diff --name-only --diff-filter=d "$old" HEAD)" ] && exit 0
      git diff --name-only -z --diff-filter=d "$old" HEAD |
        xargs -0 git lfs checkout -- >/dev/null 2>&1 || true' >&2
  fi
  if [ -n "$old" ]; then
    git -C "$main" branch -d "$old" >/dev/null 2>&1 ||
      panel_warn "kept branch $old: git will not safely delete it"
  fi
  [ -z "$empty" ] || panel_fail "$path has empty submodules: ${empty//$'\n'/, } (see any git error above)" || return 1
  return 0
}

# wt_lock <path> -- take the lock at <path>, waiting up to WT_LOCK_WAIT seconds (default 300) while a
# live process holds it; return 1 past that.
#
# A symlink whose target is the holder's pid: `ln -s` is atomic and carries the pid in the
# same step, where mkdir-then-write leaves a window with a lock and no owner. flock would do,
# but the Mac has none, and its descriptor would pass into the tmux server `new` may start and
# hold the lock for that server's life (razer-laptop, 2026-12-05). A lock whose pid is dead (the
# holder was SIGKILLed past its EXIT trap) is taken over.
# It waits, not fails: dispatch starts items in parallel (one start lock per item, ar-1282), and
# two starts in one repo met this lock, where the second died. A pid symlink has no event to wait
# on, so the wait is one bounded poll at WT_LOCK_POLL.
WT_LOCK_POLL=1 # seconds between tries of a held lock
wt_lock() {
  local lock="$1" pid end=$((SECONDS + ${WT_LOCK_WAIT:-300})) # mechanism: a guard on the wait for another new
  mkdir -p "${lock%/*}" 2>/dev/null || return 1
  while :; do
    ln -s "$$" "$lock" 2>/dev/null && return 0
    pid=$(readlink "$lock" 2>/dev/null)
    if [ -z "$pid" ] || ! kill -0 "$pid" 2>/dev/null; then
      rm -f "$lock"
      ln -s "$$" "$lock" 2>/dev/null && return 0
    fi
    [ "$SECONDS" -lt "$end" ] || return 1
    sleep "$WT_LOCK_POLL"
  done
}

# wt_repo_lock <repo> -- hold the `wt new` lock of <repo> until exit (or until wt_slot_claim), or die.
wt_repo_lock() {
  local lock="$WT_LOCK_DIR/new-$1.lock"
  wt_lock "$lock" || panel_die "already preparing a worktree for $1"
  # shellcheck disable=SC2064 # expand $lock now: it is local, and gone by the time EXIT fires
  trap "rm -f $(printf '%q' "$lock")" EXIT
}

# wt_slot_claim <name> <repo> -- claim slot <name> until exit and let the lock of <repo> go (ar-4935). The claim
# is a symlink to this pid, as wt_lock's. wt_slot_claimed <name> -- another live process holds that claim.
# `wt new` claims the slot it chose and lets the repo lock go, so the next `wt new` of the repo picks while this
# one fetches and checks out (a dispatch round starts several at once); the claim keeps that slot out of the
# next pick (wt_next_slot), and out of reap, gc and revive (wt_occupied_reason), until its session holds it.
# A claim whose process is gone holds nothing. `reap` takes the same claim for its check and removal
# (wt_slot_take), so the two never work one slot at once: reap took no claim, and a `new` that picked a
# tree reap was removing failed "could not reset idle worktree" (ar-11282, 2026-12-28).
wt_slot_claim_path() { printf '%s/slot-%s.claim' "$WT_LOCK_DIR" "$1"; }
wt_slot_claim() {
  local claim
  claim=$(wt_slot_claim_path "$1")
  wt_slot_take "$1" || return 1
  # shellcheck disable=SC2064 # expand $claim now: it is local, and gone by the time EXIT fires
  trap "rm -f $(printf '%q' "$claim")" EXIT
  rm -f "$WT_LOCK_DIR/new-$2.lock"
}
# wt_slot_take <name> -- take the claim on slot <name> for this process: rc 1 while another live process
# holds it, or another taker is taking over a dead one. `ln -s` without -f is the atomic step, so of two
# takers one gets it. Taking over a dead claim is a read, a remove and a link, so it runs inside a
# `mkdir` guard: without one, two takers that both read the dead pid could each remove and link, and the
# second's remove dropped the first's new claim, leaving both holding it. A guard older than a minute was
# left by a taker killed inside those three steps, and goes.
wt_slot_take() {
  local claim pid guard rc=1
  claim=$(wt_slot_claim_path "$1")
  guard="$claim.take"
  mkdir -p "${claim%/*}" 2>/dev/null
  ln -s "$$" "$claim" 2>/dev/null && return 0
  pid=$(readlink "$claim" 2>/dev/null)
  [ "$pid" != "$$" ] || return 0
  [ -z "$pid" ] || ! kill -0 "$pid" 2>/dev/null || return 1
  [ -z "$(find "$guard" -maxdepth 0 -mmin +1 2>/dev/null)" ] || rmdir "$guard" 2>/dev/null
  mkdir "$guard" 2>/dev/null || return 1
  pid=$(readlink "$claim" 2>/dev/null)
  if [ -z "$pid" ] || ! kill -0 "$pid" 2>/dev/null; then
    rm -f "$claim"
    ln -s "$$" "$claim" 2>/dev/null && rc=0
  fi
  rmdir "$guard" 2>/dev/null
  return "$rc"
}
# wt_slot_drop <name> -- let go of this process's claim on <name>; another's stays.
wt_slot_drop() {
  local claim
  claim=$(wt_slot_claim_path "$1")
  [ "$(readlink "$claim" 2>/dev/null)" != "$$" ] || rm -f "$claim"
}
wt_slot_claimed() {
  local pid
  pid=$(readlink "$(wt_slot_claim_path "$1")" 2>/dev/null) || return 1
  [ "$pid" != "$$" ] && kill -0 "$pid" 2>/dev/null
}

# wt_to_agent_world [<session>] -- send this run's sessions to the agent world (`@agents`, lab),
# from whichever world the key was pressed in, or from no tmux at all: every worktree session
# lives there, the human's and the dispatched ones alike, and only main checkouts sit in hub.
# A <session> already live on some server stays there: a second session on the same directory
# would be a second Claude in it. An explicit --server still wins. Inside tmux the client has to
# cross servers too, which WT_HOP tells wt_focus.
WT_HOP=0
wt_to_agent_world() {
  local session="${1:-}" world=''
  [ -z "$WT_SERVER" ] || return 0
  [ -z "$session" ] || world="$(wt_session_server "$session")"
  [ -n "$world" ] || world="$(tmux-world agents)"
  [ -n "$world" ] && [ "$world" != "$(wt_current_server)" ] || return 0
  WT_SERVER="$world"
  panel_in_tmux && WT_HOP=1
  return 0
}

# wt_focus <session> -- go there. switch-client cannot cross servers; tmx owns the hop.
wt_focus() {
  if [ "$WT_HOP" = 1 ]; then
    panel_need tmx
    tmx goto "$WT_SERVER" "$1"
  else
    panel_focus_session "$1"
  fi
}

# wt_pane_cmd <cmd> -- set WT_PANE_RUN to the short command a new pane runs for <cmd>, `wt _run
# <file>`, and WT_PANE_FILE to that file, which holds <cmd> and only this user can read; both empty
# for an empty <cmd>. tmux refuses a command over about 16 KB ("command too long"), and a dispatch
# start's command carries the item's whole brief: one of 15 KB, longer once quoted, failed every
# kick from 02:07 on 2026-11-29 and held the queue behind it (ar-6527). Not a $(...): the caller's
# cleanup needs the file.
wt_pane_cmd() {
  WT_PANE_RUN='' WT_PANE_FILE=''
  [ -n "$1" ] || return 0
  mkdir -p "$WT_CMD_DIR" || return 1
  # A pane that never ran (its session killed before it started) leaves its file behind.
  find "$WT_CMD_DIR" -maxdepth 1 -type f -name 'cmd.*' -mmin +1440 -delete 2>/dev/null
  WT_PANE_FILE=$(umask 077 && mktemp "$WT_CMD_DIR/cmd.XXXXXX") || return 1
  printf '%s' "$1" >"$WT_PANE_FILE" || { rm -f -- "$WT_PANE_FILE"; return 1; }
  # shellcheck disable=SC2034 # read by wt_ensure_session and cmd_new in new.sh
  WT_PANE_RUN=$(printf '%q ' "$SELF" _run "$WT_PANE_FILE")
}

# cmd_run <file> -- `_run`, a pane's first command (wt_pane_cmd): read the command, delete its
# file, and become the command, as the pane's shell would have run it given it inline.
cmd_run() {
  local cmd
  cmd=$(cat -- "$1") || exit 1
  rm -f -- "$1"
  exec "${SHELL:-/bin/sh}" -c "$cmd"
}
# Rust or bash: Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | carried by: stays | system: dispatch
