# shellcheck shell=bash
# front.sh - agent-queue's ci-front label: the PR of an urgent item runs at the front of CI.
# Sourced by agent-queue, which supplies find_item, fm_get, fm_set, header_del, state_of, so_ref_forgejo and so_pr_dir.

# front_sync <slug> -- the one writer of the PR label ci-front (tests.yml routes a labelled PR's whole run to
# GitHub-hosted runners, so urgent work never waits behind the pool's backlog; ci.md, Runners). The label is a
# projection of priority: it is on the item's GitHub PR (open_pr:, pr:) exactly while the item is urgent and not
# done, and `front:` on the item lists the PRs it was put on, so an item that never was urgent costs no gh call.
# A failed gh call leaves `front:` as it was, so the next sync retries, and it never fails the caller. A Forgejo PR
# is no GitHub PR (ci-front P2 teaches it). Runs unlocked, since it asks gh; only its `front:` write takes the queue lock.
FRONT_LABEL=ci-front
front_sync() {
  local f ref refs="" kept="" want="" had had_refs
  f="$(find_item "$1" any)" && [ -n "$f" ] || return 0
  [ "$(fm_get "$f" priority)" = urgent ] && [ "$(state_of "$f")" != done ] && want=1
  had_refs="$(fm_get "$f" front)"
  [ -n "$want" ] || [ -n "$had_refs" ] || return 0
  for ref in $(fm_get "$f" open_pr) $(fm_get "$f" pr) $had_refs; do
    [[ "$ref" =~ ^[^/#]+/[^/#]+#[0-9]+$ ]] || continue
    case " $refs " in *" $ref "*) continue ;; esac
    refs+="$ref "
    # A PR on Forgejo (rc 0), or on a Forgejo-canonical checkout with no Forgejo remote here (rc 2), has no GitHub
    # label; the forge is the one the ref names (so_ref_forgejo), as so_pr_view reads it.
    { so_ref_forgejo "$ref" "$(so_pr_dir "$ref" "$(fm_get "$f" project)")" >/dev/null || [ $? -eq 2 ]; } && continue
    had=''; case " $had_refs " in *" $ref "*) had=1 ;; esac
    if [ -n "$want" ]; then
      [ -n "$had" ] || front_label --add-label "$ref" || { echo "agent-queue: $FRONT_LABEL not put on $ref; the next set of priority, open_pr or pr retries it" >&2; continue; }
      kept+="$ref "
    else
      front_label --remove-label "$ref" || { echo "agent-queue: $FRONT_LABEL not taken off $ref; the next set of priority, open_pr or pr retries it" >&2; kept+="$ref "; }
    fi
  done
  kept="${kept% }"
  [ "$kept" != "$had_refs" ] || return 0
  # The write takes the queue lock and finds the file again: the item may have moved while gh ran.
  lock
  f="$(find_item "$1" any)" && [ -n "$f" ] && { if [ -n "$kept" ]; then fm_set "$f" front "$kept"; else header_del "$f" front; fi; }
  unlock
  return 0
}

# front_label <--add-label|--remove-label> <owner/repo#N> -- one write of the label on a GitHub PR, through the
# paced gh. The label is made in the repo on first use. Taking off one that is not there is done.
front_label() {
  local verb="$1" repo="${2%#*}" n="${2##*#}" out
  out="$(gh pr edit "$n" -R "$repo" "$verb" "$FRONT_LABEL" 2>&1)" && return 0
  # Only gh's "'ci-front' not found" is about the label: any other failure (a 502, a deleted PR) is the next sync's retry,
  # never a label rewrite or a record that the label is gone.
  [[ "$out" == *"$FRONT_LABEL"*"not found"* ]] || return 1
  [ "$verb" = --remove-label ] && return 0
  gh label create "$FRONT_LABEL" -R "$repo" --color FBCA04 --description "an urgent queue item's PR: its CI run goes to GitHub-hosted runners (agent-queue writes it)" --force >/dev/null 2>&1 &&
    gh pr edit "$n" -R "$repo" "$verb" "$FRONT_LABEL" >/dev/null 2>&1
}
