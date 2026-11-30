# shellcheck shell=bash
# worktree lib: why a worktree is held or reapable, its state, and the list and preview verbs.
# Functions only, sourced by .local/src/tmux/worktree.sh, which owns the globals they read and the verbs
# that call them. No top-level side effect, so the sourcing order does not matter.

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
  # session, and the check passes honestly rather than being waived.
  if wt_session_exists "$(panel_session_name "$1")"; then
    printf 'its tmux session is live\n'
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

# wt_queue_claim <path> -- print why the queue owns <path>: the first running, waiting or review
# item whose `session:` (`<server>:<name>`, or a bare name) is <path>'s session; rc 1 when none.
# Frontmatter only: the body is the task text, which may quote any session line. A queue it
# cannot read claims the tree too: a reaper that fails open is the bug this check exists for.
wt_queue_claim() {
  local name f out rc
  local -a files=()
  name=$(panel_session_name "$1")
  for f in "$WT_QUEUE_DIR"/{running,waiting,review}/*.md; do
    [ -f "$f" ] && files+=("$f")
  done
  [ "${#files[@]}" -gt 0 ] || return 1
  out=$(awk -v n="$name" '
    FNR == 1 { slug = ""; s = ""; k = split(FILENAME, p, "/"); st = p[k - 1] }
    /^---$/ { if (s == n) { found = 1; exit } nextfile }
    /^slug: / { slug = substr($0, 7) }
    /^session: / { s = substr($0, 10); sub(/^[^:]*:/, "", s); sub(/[ \t\r]+$/, "", s) }
    END { if (found) printf "queue item %s (%s) names its session\n", slug, st; exit !found }
  ' "${files[@]}" 2>&1)
  rc=$?
  [ "$rc" -ne 1 ] || return 1
  [ "$rc" -eq 0 ] || out="the agent queue could not be read (awk rc $rc)"
  printf '%s\n' "$out"
}

# wt_foreign_lock <path> -- print the reason of a git lock on linked worktree <path> that is not
# wt's own hold; rc 1 when it has no lock or only wt's. wt's is told by the prefix of
# WT_HOLD_REASON, so rewording the rest of it, or a slot an older wt locked, still reads as wt's.
wt_foreign_lock() {
  local gd reason
  [ -f "$1/.git" ] || return 1
  gd=$(<"$1/.git")
  gd=${gd#gitdir: }
  case "$gd" in /*) ;; *) gd="$1/$gd" ;; esac
  [ -f "$gd/locked" ] || return 1
  reason=$(<"$gd/locked") || return 1
  [[ "$reason" != "${WT_HOLD_REASON%%:*}:"* ]] || return 1
  printf '%s' "$reason"
}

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

# wt_scan_repos -- every main repo worth listing worktrees for, one absolute path per line.
wt_scan_repos() {
  {
    local d p
    for d in "$WT_ROOT"/*; do
      [ -d "$d" ] || continue
      wt_main_repo "$d"
    done
    if panel_have jq && [ -f "$WT_PROJECT_MAP" ]; then
      while IFS= read -r p; do
        [ -d "$p" ] && wt_main_repo "$p"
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
  if [ -d "$path" ] && ! dirty=$(wt_dirty_count "$path"); then
    state=dirty
    glyph="$G_ATTN"
    note="git status fails: $dirty"
  elif [ "$dirty" -gt 0 ]; then
    state=dirty
    glyph="$G_ATTN"
    note="$dirty uncommitted"
  elif ! wt_landed "$path" "$base"; then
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
  if printf '%s\n' "$sessions" | grep -qxF "$name"; then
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
    def=$(wt_default_branch "$main") || continue
    base=$(wt_base_ref "$main" "$def") || continue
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

  printf '%sbranch%s  %s\n' "$C_DIM" "$C_OFF" "$(wt_branch_of "$path")"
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
