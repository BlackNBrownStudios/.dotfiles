# shellcheck shell=bash
# worktree lib: tmux state (every server, panes, orphans) and eligibility (why a tree still holds work, is occupied or can be reaped).
# Functions and constants only. worktree.sh sources every part after it sets its globals (SELF, WT_ROOT, WT_SERVER, WT_LOG, WT_LOCK_DIR, WT_PROJECT_MAP)
# and the parts read them at call time, so source one on its own only after those are set; the order among parts does not matter.

# EVERY SERVER, not just this one. Agents run in `lab` while you sit in `hub`
# (servers.sh), so asking only the server the key was pressed on saw a worktree with a Claude
# working in it as idle: Prefix+F from hub would recycle it and `gc` would reap it, both
# under a live agent. wt_tmux_all runs one tmux query on the current server, then on each
# other live one, and concatenates the answers.
#
# wt_current_server -- the server $TMUX points at, by name (`default` outside tmux).
wt_current_server() {
  local cur="${TMUX:-}"
  cur="${cur%%,*}"
  cur="${cur##*/}"
  printf '%s\n' "${cur:-default}"
}

# wt_other_servers -- live servers other than the one calls go to (WT_SERVER, else $TMUX's).
wt_other_servers() {
  local cur="${WT_SERVER:-$(wt_current_server)}" s
  while IFS= read -r s; do
    [ -n "$s" ] && [ "$s" != "${cur:-default}" ] && printf '%s\n' "$s"
  done < <(tmux_live_servers)
  return 0
}

wt_tmux_all() {
  local s
  tmux "$@" 2>/dev/null
  while IFS= read -r s; do
    tmux -L "$s" "$@" 2>/dev/null
  done < <(wt_other_servers)
}

wt_live_sessions() { wt_tmux_all list-sessions -F '#{session_name}'; }

# wt_session_server <name> -- the server a live session of that name is on, rc 1 if none.
wt_session_server() {
  local s
  tmux has-session -t "=$1" 2>/dev/null && { printf '%s\n' "${WT_SERVER:-$(wt_current_server)}"; return 0; }
  while IFS= read -r s; do
    tmux -L "$s" has-session -t "=$1" 2>/dev/null && { printf '%s\n' "$s"; return 0; }
  done < <(wt_other_servers)
  return 1
}

wt_session_exists() { wt_session_server "$1" >/dev/null; }

# wt_pane_inside <path> -- true when any tmux pane, in ANY session, sits in <path> or below.
# The session-name check alone misses a pane that cd'd in from elsewhere: a Claude started in
# the main checkout's session and pointed at the worktree is just as live as one in its own.
wt_pane_inside() {
  wt_tmux_all list-panes -a -F '#{pane_current_path}' |
    awk -v p="$1" '$0 == p || index($0, p "/") == 1 { found = 1 } END { exit !found }'
}

# wt_pids_inside <path> [exe] -- pids whose working directory (or, with `exe`, whose
# executable) is <path> or below. A process of another user cannot be read, and is not ours
# to keep the tree for.
wt_pids_inside() {
  local path
  path=$(printf '%s' "$1" | sed 's/[][*?\\]/\\&/g') # -lname takes a glob; the path is literal
  find "${WT_PROC_ROOT:-/proc}"/[0-9]*/"${2:-cwd}" -maxdepth 0 \( -lname "$path" -o -lname "$path/*" \) -print 2>/dev/null |
    awk -F/ '{ print $(NF - 1) }'
}

# wt_orphans_inside <path> -- daemons nobody owns: the binary is under <path>/Library, and the
# parent is init or the user manager. Unity's gamedev-mcp-server is the case: it outlives its
# editor, and from #652 to 2026-11-02 its cwd pinned merged clean trees until 11 were killed by
# hand. Its parent is systemd from the start, so this does not prove the editor is gone:
# wt_occupied_reason asks wt_editor_open first. Library/ is Unity's regenerable cache, so a
# server someone left running from a build directory is never matched.
wt_orphans_inside() {
  local proc="${WT_PROC_ROOT:-/proc}" pid ppid
  for pid in $(wt_pids_inside "$1/Library" exe); do
    ppid=$(awk '$1 == "PPid:" { print $2 }' "$proc/$pid/status" 2>/dev/null)
    if [ "$ppid" = 1 ] || [ "$(cat "$proc/$ppid/comm" 2>/dev/null)" = systemd ]; then
      printf '%s\n' "$pid"
    fi
  done
}

# wt_await_exit <pid>... -- wait for pids to exit. The timeout is a guard: the caller looks
# at what is still there afterwards.
WT_SETTLE_SECS="${WT_SETTLE_SECS:-30}" # mechanism: a guard on an exit wait
wt_await_exit() {
  waitpid --exited --timeout "$WT_SETTLE_SECS" "$@" >/dev/null 2>&1 || :
}

# wt_end_orphans <path> -- ask the orphans in <path> to exit, once wt_reap_reason has passed.
# rc 1 when one is still there afterwards, so the tree is kept and says why.
wt_end_orphans() {
  local pids
  pids=$(wt_orphans_inside "$1")
  [ -n "$pids" ] || return 0
  # shellcheck disable=SC2086 # one pid per word
  kill -TERM $pids 2>/dev/null
  # shellcheck disable=SC2086
  wt_await_exit $pids
  [ -z "$(wt_orphans_inside "$1")" ] || panel_fail "kept $(basename "$1"): an orphan daemon outlived SIGTERM"
}

# wt_end_leftovers <path> -- clear what dead runs left in <path>, once reap or recycle has
# judged it free: its orphan processes (wt_end_orphans), then srt placeholders (wt_srt_unmask),
# which wt_dirty_count does not count as work and git would refuse as untracked files. Never
# on a tree anyone is in, so a live sandbox's mount point is never touched.
wt_end_leftovers() {
  wt_end_orphans "$1" || return 1
  wt_srt_unmask "$1"
}

# wt_process_inside <path> -- true when any process but an orphan has its working directory
# in <path> or below. A build, a test run or a subagent's shell holds no tmux pane, and a tree
# deleted under one fails it halfway.
wt_process_inside() {
  local pids
  pids=$(wt_pids_inside "$1")
  [ -n "$pids" ] || return 1
  [ -n "$(grep -vxFf <(wt_orphans_inside "$1") <<<"$pids")" ]
}

# ── Eligibility ──────────────────────────────────────────────────────────────

# wt_work_reason <path> -- print why <path> still holds WORK; nothing, and rc 0, when the
# work is safely elsewhere; rc 2 when <path> is no worktree at all (gone, git-less and not a
# husk, a main checkout, or a .git git cannot resolve), so wt_state need not probe it again.
#
# Split out of wt_reap_reason for exactly one caller: `done` kills its own session, so the live-session rule below would refuse it every single time. `done`
# has to ask "is the work safe?" while the session is still up, which is this question, and
# leave "is anything running there?" to the deferred reap that runs after the kill.
#
# Keeping it as one function with a flag was the alternative. Two questions that are asked at
# two different MOMENTS are not one question with an argument.
wt_work_reason() {
  local path="$1" main def base dirty up

  [ -d "$path" ] || {
    printf 'no such directory\n'
    return 2
  }
  if [ ! -e "$path/.git" ]; then
    wt_is_husk "$path" && return 0
    printf 'no git, and it holds more than tool caches\n'
    return 2
  fi
  wt_is_linked "$path" || {
    printf 'a main checkout, not a worktree\n'
    return 2
  }

  dirty=$(wt_dirty_count "$path") || {
    printf 'git status fails: %s\n' "$dirty"
    return 1
  }
  [ "$dirty" -eq 0 ] || {
    printf 'dirty (%s uncommitted)\n' "$dirty"
    return 1
  }

  main=$(wt_main_repo "$path") || {
    printf 'cannot resolve its repo\n'
    return 1
  }
  def=$(wt_default_branch "$main") || {
    printf 'cannot resolve the default branch\n'
    return 1
  }
  base=$(wt_base_ref "$main" "$def") || {
    printf 'no %s to compare against\n' "$def"
    return 1
  }

  local nested
  if nested=$(wt_submodule_worktrees "$path"); then
    printf 'a submodule worktree lives off it: %s\n' "$nested"
    return 1
  fi

  if ! wt_landed "$path" "$base"; then
    if up=$(git -C "$path" rev-parse --abbrev-ref --symbolic-full-name '@{upstream}' 2>/dev/null) && [ -n "$up" ]; then
      printf 'unpushed commits (ahead of %s)\n' "$up"
    else
      printf 'not merged into %s, and no upstream to push to\n' "$base"
    fi
    return 1
  fi

  return 0
}

# wt_reap_reason <path> -- print why <path> may NOT be reaped; nothing, and rc 0, when it may.
# The ONE place the reap policy lives, so the picker's glyph, `reap` and `gc` can never
# disagree about what is safe. --fetch judges the work through wt_work_reason_fetched (reap);
# the picker and `new` ask without it, so they never wait on the network.
wt_reap_reason() {
  local reason work=wt_work_reason
  [ "${2:-}" != --fetch ] || work=wt_work_reason_fetched
  reason=$("$work" "$1") || {
    printf '%s\n' "$reason"
    return 1
  }
  reason=$(wt_occupied_reason "$1") || {
    printf '%s\n' "$reason"
    return 1
  }
  return 0
}

# wt_occupied_reason <path> -- print what is running in <path>; nothing, and rc 0, when
# nobody is in it. Split out so `gc` can tell a tree held for work someone is still doing
# from one whose owner is gone, which is the tree nobody will ever come back to.
wt_occupied_reason() {
  # A LIVE SESSION IS NEVER REAPED, attached or not. "Clean and pushed" is a snapshot, not a
  # promise: an agent working detached in this worktree is clean-and-pushed for a moment after
  # every push, and a `gc` that happened to run in that window would delete the tree out from
  # under it mid-turn. Being unattached says nothing about whether anything is running there.
  # This is why wind-down -- and now `done` -- reap only AFTER the kill: by then there is no
  # session, and the check passes honestly rather than being waived. gc does the same for a
  # session that is only an idle prompt: it closes it first (wt_idle_prompt), then asks here.
  if wt_session_exists "$(panel_session_name "$1")"; then
    printf 'its tmux session is live\n'
    return 1
  fi
  if wt_slot_claimed "${1##*/}"; then # keyed by the slot name, as `wt new` claims it
    printf 'a wt new is preparing it\n'
    return 1
  fi
  if wt_pane_inside "$1"; then
    printf 'a tmux pane is open inside it\n'
    return 1
  fi
  if wt_editor_open "$1"; then
    printf 'a Unity editor has it open\n'
    return 1
  fi
  if wt_process_inside "$1"; then
    printf 'a running process is inside it\n'
    return 1
  fi
  # Another tool's git lock is git's own "do not remove this": a runner that reuses one tree
  # every pass holds it so gc does not reap it between passes.
  local reason
  if reason=$(wt_foreign_lock "$1"); then
    printf 'git-locked: %s\n' "${reason:-no reason given}"
    return 1
  fi
  # The queue is the owner of record, and it outlives a crash: tmux died with the machine, so
  # the 2026-11-17 boot catch-up gc reaped 12 trees of running items as landed before
  # fleet-dispatch restore could bring their sessions back (ar-2657).
  if reason=$(wt_queue_claim "$1"); then
    printf '%s\n' "$reason"
    return 1
  fi

  return 0
}

# wt_idle_prompt <path> -- print `<server> <pid>...` when <path>'s own tmux session is only left-over
# shell prompts, which gc closes; rc 1 for anything else. `wt new --detach` opens a session at a
# prompt, the agent that asked for the tree works from its own window, and nothing ended the prompt:
# 17 of them held landed trees for up to 29 days (2026-12-23). Every pane must be dead or a shell
# with no child, with no client on the session, and nothing typed, printed or attached for
# WT_IDLE_DAYS. A running queue item, or a park, keeps it: claude-acct names the ledger
# `<session>` or `<session>:<pane id>`, and its `pane=` line tells a live park from one of an older session.
# The colon in `=<name>:` matters: without it tmux matches a window of that name first.
WT_IDLE_DAYS="${WT_IDLE_DAYS:-1}" # mechanism: one gc cycle, so a prompt used since the last nightly pass is kept
wt_idle_prompt() {
  local name srv rows since pane dead pid attached seen last cmd pids=''
  name=$(panel_session_name "$1")
  srv=$(wt_session_server "$name") || return 1
  wt_queue_claim "$1" >/dev/null && return 1
  rows=$(tmux -L "$srv" list-panes -s -t "=$name:" -F \
    '#{pane_id}|#{pane_dead}|#{pane_pid}|#{session_attached}|#{window_activity}|#{session_last_attached}|#{pane_current_command}' 2>/dev/null) && [ -n "$rows" ] || return 1
  since=$(($(date +%s) - WT_IDLE_DAYS * 86400))
  while IFS='|' read -r pane dead pid attached seen last cmd; do
    [ "$attached" = 0 ] && [ -n "$seen" ] || return 1
    [ "$seen" -le "$since" ] && [ "${last:-0}" -le "$since" ] || return 1
    ! grep -qsx -- "pane=$pane" "$WT_PARKED_DIR/$name" "$WT_PARKED_DIR/$name:$pane" || return 1
    [ "$dead" != 1 ] || continue
    case "$cmd" in zsh | bash | fish | sh) ;; *) return 1 ;; esac
    [ -n "$pid" ] && ! pgrep -P "$pid" >/dev/null || return 1
    pids+=" $pid"
  done <<<"$rows"
  printf '%s%s\n' "$srv" "$pids"
}

# wt_close_idle <path> <server> [pid]... -- close the session wt_idle_prompt named and wait for its
# shells to go, so the tree is judged with nobody in it. tmux-close refuses a world session.
wt_close_idle() {
  local path="$1" srv="$2"
  shift 2
  "${SELF%/*}/close.sh" -L "$srv" session "$(panel_session_name "$path")" || return 1
  [ $# -eq 0 ] || wt_await_exit "$@"
}

# This machine's fleet name, worked out exactly as agent-queue's this_host writes an item's `host:`
# (FLEET_HOST as is, else uname -n up to the first dot), so the two never disagree. Set here, not
# in worktree.sh, because dirty-mains sources this part on its own.
: "${WT_HOST:=${FLEET_HOST:-$(uname -n | cut -d. -f1)}}"

# wt_queue_items -- `<slug><TAB><session name><TAB><PR refs>` for each running queue item of this host:
# its `host:` is this machine (WT_HOST) or empty. Every host cuts the same slot names, so an
# item on a fleet worker names a session on THAT machine: matched by name alone, hp-victus and
# razer-laptop items held 54 dotfiles slots here, none of them recycled (ar-9173).
# An item with no host stays a claim everywhere. The refs are its `pr:` and `open_pr:`. Frontmatter
# only: the body is the task text, which may quote any of these lines. rc is awk's.
wt_queue_items() {
  local f
  local -a files=()
  for f in "$WT_QUEUE_DIR"/running/*.md; do
    [ -f "$f" ] && files+=("$f")
  done
  [ "${#files[@]}" -gt 0 ] || return 0
  awk -v me="$WT_HOST" '
    FNR == 1 { slug = s = h = refs = "" }
    /^---$/ { if (h == "" || h == me) printf "%s\t%s\t%s\n", slug, s, refs; nextfile }
    /^slug: / { slug = substr($0, 7) }
    /^host:/ { h = substr($0, 6); sub(/^[ \t]+/, "", h); sub(/[ \t\r]+$/, "", h) }
    /^session: / { s = substr($0, 10); sub(/^[^:]*:/, "", s); sub(/[ \t\r]+$/, "", s) }
    /^(open_)?pr: / { r = $0; sub(/^[^:]*:/, "", r); sub(/[ \t\r]+$/, "", r); refs = refs r }
  ' "${files[@]}" 2>/dev/null
}

# wt_queue_claim <path> -- print why the queue owns <path>; rc 1 when it does not. A running item
# of this host (wt_queue_items) owns the tree its `session:` (`<server>:<name>`, or a bare name)
# names, and the tree its open PR is checked out in (wt_pr_claim). A queue it cannot read claims the
# tree too: a reaper that fails open is the bug this check exists for. A review item claims nothing:
# its PR head is pushed, its lander works in `gh pr checkout`, and restore brings back running items
# only; review items held 13 of hp-victus's 66 dotfiles trees with no session (2026-12-15).
wt_queue_claim() {
  local items slug
  items=$(wt_queue_items) || {
    printf 'the agent queue could not be read (awk rc %s)\n' "$?"
    return 0
  }
  [ -n "$items" ] || return 1
  if slug=$(awk -F'\t' -v n="$(panel_session_name "$1")" '$2 == n { print $1; found = 1; exit } END { exit !found }' <<<"$items"); then
    printf 'queue item %s (running) names its session\n' "$slug"
    return 0
  fi
  wt_pr_claim "$1" "$items"
}

# wt_pr_claim <path> <items> -- print which of <items> (wt_queue_items) has its open PR checked out in
# <path>; rc 1 when none. The PR's branch is <path>'s own, or the one it pushes to (its upstream, never
# the default branch, which every fresh cut tracks), or its head is HEAD: agent-land pushes
# `HEAD:refs/heads/<head_ref>`, so a slot branch or a detached tree may hold a PR of another name. An
# item owns a PR as agent-land reads it: its `pr:` or `open_pr:` names it, or the PR's body has its
# `Item:` line. A ref may leave out the forge host the store's key carries.
# Why: a session homed in another repo works in this tree only between its commands, so nothing sits
# in it, and gc reaped platform-ar-11288 as landed while platform#1945 was open (ar-11305). Read from
# the PR store, a repo's last rows when its forge fails to sync (--stale-ok); a store or a forge
# client that cannot answer claims the tree, as an unreadable queue does. A PR opened since the last
# sync (10 minutes) is not seen yet.
wt_pr_claim() {
  local head branch up main key rows prs rc=0
  [ -e "$1/.git" ] && head=$(git -C "$1" rev-parse --verify --quiet HEAD) || return 1
  branch=$(git -C "$1" symbolic-ref --short -q HEAD) || branch=''
  up=$(git -C "$1" rev-parse --abbrev-ref --symbolic-full-name '@{upstream}' 2>/dev/null) || up=''
  up=${up#*/}
  if [ -n "$up" ] && main=$(wt_main_repo "$1") && [ "$up" = "$(wt_default_branch "$main")" ]; then up=''; fi
  key=$(so_checkout_store_key "$1" 2>/dev/null) || rc=$?
  [ "$rc" -ne 1 ] || return 1 # no forge repo, so no PR
  if [ "$rc" -eq 0 ]; then
    rows=$(pr_store "$key" --state open --stale-ok 2>/dev/null) || rc=$?
    [ "$rc" -ne 3 ] || return 1 # a repo the store does not list
  fi
  if [ "$rc" -ne 0 ] || ! prs=$(jq -r --arg b "$branch" --arg u "$up" --arg h "$head" '.[]
      | select(.state == "OPEN" and (.head_sha == $h or (.branch | . != null and . != "" and (. == $b or . == $u))))
      | "\(.number)\t\(.items // [] | join(" "))"' <<<"$rows" 2>/dev/null); then
    printf 'the PR store could not say whether it holds an open PR\n'
    return 0
  fi
  [ -n "$prs" ] || return 1
  awk -F'\t' -v key="$key" '
    BEGIN { key = "/" tolower(key) }
    NR == FNR { open[$1]; k = split($2, w, " "); for (i = 1; i <= k; i++) named[w[i]] = $1; next }
    {
      n = ($1 in named) ? named[$1] : ""
      k = split($3, w, " ")
      for (i = 1; i <= k && n == ""; i++) {
        if (split(w[i], r, "#") != 2 || !(r[2] in open)) continue
        repo = "/" tolower(r[1])
        if (substr(key, length(key) - length(repo) + 1) == repo) n = r[2]
      }
      if (n != "") { printf "queue item %s (running) has its open PR #%s here\n", $1, n; found = 1; exit }
    }
    END { exit !found }
  ' <(printf '%s\n' "$prs") <(printf '%s\n' "$2")
}

# wt_foreign_lock <path> -- print the reason of a git lock on linked worktree <path> that is not
# wt's own hold; rc 1 when it has no lock or only wt's. wt's is told by the prefix of
# WT_HOLD_REASON, so rewording the rest of it, or a slot an older wt locked, still reads as wt's.
# agent-land's lock (hold in fleet's land/run/place.rs) names its run, `agent-land pid <N>: ...`: one whose pid is gone was left by a
# run killed past its trap, so it reads as no lock and reap takes it off, never a tree held for good (ar-9822).
wt_foreign_lock() {
  local gd reason
  [ -f "$1/.git" ] || return 1
  gd=$(<"$1/.git")
  gd=${gd#gitdir: }
  case "$gd" in /*) ;; *) gd="$1/$gd" ;; esac
  [ -f "$gd/locked" ] || return 1
  reason=$(<"$gd/locked") || return 1
  [[ "$reason" != "${WT_HOLD_REASON%%:*}:"* ]] || return 1
  if [[ "$reason" =~ ^agent-land\ pid\ ([0-9]+): ]] && [ ! -d "${WT_PROC_ROOT:-/proc}/${BASH_REMATCH[1]}" ]; then return 1; fi
  printf '%s' "$reason"
}

# The one state word gc prints per tree, derived each pass and never stored. The states table
# in .local/src/tmux/README.md names the same words; tests/unit/worktree/*.bats pins the two.
# shellcheck disable=SC2034 # read by cmd_gc in done.sh
WT_GC_STATES='landed husk claimed held not-a-worktree'

# wt_state <path> -- print `<state><TAB><reason>`, the state one of WT_GC_STATES. Built on the
# same two checks as wt_reap_reason, each run once: landed and husk are exactly the trees
# wt_reap_reason passes. The reason is the work one first, as wt_reap_reason gives it.
wt_state() {
  local work rc occ
  # Never judged through the link: it may point at a main checkout or anyone's tree.
  if [ -L "$1" ]; then
    printf 'not-a-worktree\ta symlink to %s\n' "$(readlink "$1")"
    return 0
  fi
  work=$(wt_work_reason "$1")
  rc=$?
  if [ "$rc" -eq 2 ]; then
    printf 'not-a-worktree\t%s\n' "$work"
  elif ! occ=$(wt_occupied_reason "$1"); then
    printf 'claimed\t%s\n' "${work:-$occ}"
  elif [ "$rc" -ne 0 ]; then
    printf 'held\t%s\n' "$work"
  elif wt_is_husk "$1"; then
    printf 'husk\t\n'
  else
    printf 'landed\t\n'
  fi
}
# Rust or bash: Bash: git and tmux glue for `wt` (10 to 22 outside-program lines per 100, no store) | carried by: stays | system: dispatch
