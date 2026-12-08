# shellcheck shell=bash
# front.sh - agent-queue's ci-front label: the PR of an urgent item runs at the front of CI.
# Sourced by agent-queue, which supplies find_item, fm_get, fm_set, header_del, state_of, so_ref_forgejo and so_pr_dir.

# front_sync <slug> [no-promote] -- the one writer of the PR label ci-front (tests.yml routes a labelled PR's whole run to
# GitHub-hosted runners, so urgent work never waits behind the pool's backlog; ci.md, Runners). The label is a
# projection of priority: it is on the item's GitHub PR (open_pr:, pr:) exactly while the item is urgent and not
# done, and `front:` on the item lists the PRs it was put on, so an item that never was urgent costs no gh call.
# A failed gh call leaves `front:` as it was, so the next sync retries, and it never fails the caller. A Forgejo PR
# is no GitHub PR (ci-front P2 teaches it). Runs unlocked, since it asks gh; only its `front:` write takes the queue lock.
# At most front_cap PRs of one repo carry the label at once (the free org's hosted runners run 20 jobs, and one PR's
# run is about 33 shards, so a batch of urgent items queued 360 jobs on 2026-12-08 while the home pool sat idle). An
# urgent item past the cap keeps its PR on the pool and is labelled when a slot frees, the oldest queued first
# (front_promote); `front:` stays the record of who holds a slot.
FRONT_LABEL=ci-front
FRONT_CONF="${AGENT_QUEUE_FRONT_CONF:-$HOME/.config/ci/front.json}"
FRONT_CAP_DEFAULT=2

# front_cap -- the most PRs of one repo at the front at once: max_per_repo in $FRONT_CONF, else the default.
front_cap() {
  local n
  n="$(jq -r '.max_per_repo // empty' "$FRONT_CONF" 2>/dev/null)"
  [[ "$n" =~ ^[0-9]+$ ]] && echo "$n" || echo "$FRONT_CAP_DEFAULT"
}

# front_held <owner/repo> -- how many PRs of the repo the live items' `front:` records hold at the front.
front_held() {
  local st f ref n=0
  for st in $ACTIVE; do
    while IFS= read -r f; do
      [ -n "$f" ] || continue
      for ref in $(fm_get "$f" front); do [ "${ref%#*}" = "$1" ] && n=$((n + 1)); done
    done < <(items_in "$AQ_DIR/$st")
  done
  echo "$n"
}

# front_record <slug> <refs> -- write the item's `front:` (cleared when empty). The write takes the queue lock and
# finds the file again: the item may have moved while gh ran.
front_record() {
  local f
  lock
  f="$(find_item "$1" any)" && [ -n "$f" ] && { if [ -n "$2" ]; then fm_set "$f" front "$2"; else header_del "$f" front; fi; }
  unlock
}

# front_claim <slug> <ref> <refs> -- take a slot for <ref> before gh is asked: under the queue lock it counts the
# repo's held slots and, with one free, records <refs> (the item's `front:` plus <ref>). Two syncs racing for the
# last slot cannot both pass the count. Fails when the cap is full.
front_claim() {
  local f
  lock
  if [ "$(front_held "${2%#*}")" -lt "$(front_cap)" ] && f="$(find_item "$1" any)" && [ -n "$f" ]; then
    fm_set "$f" front "$3"
    unlock
    return 0
  fi
  unlock
  return 1
}

# front_promote <owner/repo> -- a slot freed: sync the live urgent items with a PR in the repo, oldest queued first,
# until the cap is full again. front_sync's claim does the cap check, so an item past it stays as it was; its
# no-promote keeps the pass from starting another. The `|` joins the fields because a tab would drop an empty queued.
front_promote() {
  local st f ref slug cap
  cap="$(front_cap)"
  while IFS='|' read -r _ slug; do
    [ -n "$slug" ] || continue
    [ "$(front_held "$1")" -lt "$cap" ] || break
    front_sync "$slug" no-promote
  done < <(
    for st in $ACTIVE; do
      while IFS= read -r f; do
        [ -n "$f" ] && [ "$(fm_get "$f" priority)" = urgent ] || continue
        for ref in $(fm_get "$f" open_pr) $(fm_get "$f" pr); do
          [ "${ref%#*}" = "$1" ] || continue
          case " $(fm_get "$f" front) " in *" $ref "*) continue ;; esac
          printf '%s|%s\n' "$(fm_get "$f" queued)" "$(fm_get "$f" slug)"
          break
        done
      done < <(items_in "$AQ_DIR/$st")
    done | sort
  )
}

front_sync() {
  local f ref refs="" kept="" want="" had had_refs cur freed=""
  f="$(find_item "$1" any)" && [ -n "$f" ] || return 0
  [ "$(fm_get "$f" priority)" = urgent ] && [ "$(state_of "$f")" != done ] && want=1
  had_refs="$(fm_get "$f" front)"
  [ -n "$want" ] || [ -n "$had_refs" ] || return 0
  cur="$had_refs" # what `front:` holds now: a claim writes it before gh is asked
  for ref in $(fm_get "$f" open_pr) $(fm_get "$f" pr) $had_refs; do
    [[ "$ref" =~ ^[^/#]+/[^/#]+#[0-9]+$ ]] || continue
    case " $refs " in *" $ref "*) continue ;; esac
    refs+="$ref "
    # A PR on Forgejo (rc 0), or on a Forgejo-canonical checkout with no Forgejo remote here (rc 2), has no GitHub
    # label; the forge is the one the ref names (so_ref_forgejo), as so_pr_view reads it.
    { so_ref_forgejo "$ref" "$(so_pr_dir "$ref" "$(fm_get "$f" project)")" >/dev/null || [ $? -eq 2 ]; } && continue
    had=''; case " $had_refs " in *" $ref "*) had=1 ;; esac
    if [ -n "$want" ]; then
      if [ -z "$had" ]; then
        # A PR past the cap stays on the pool, unrecorded; front_promote labels it when a slot frees.
        front_claim "$1" "$ref" "${cur:+$cur }$ref" || continue
        front_label --add-label "$ref" || {
          echo "agent-queue: $FRONT_LABEL not put on $ref; the next set of priority, open_pr or pr retries it" >&2
          front_record "$1" "$cur"; continue; }
        cur="${cur:+$cur }$ref"
      fi
      kept+="$ref "
    elif [ -n "$had" ]; then
      if front_label --remove-label "$ref"; then freed+="${ref%#*} "
      else echo "agent-queue: $FRONT_LABEL not taken off $ref; the next set of priority, open_pr or pr retries it" >&2; kept+="$ref "; fi
    fi
  done
  kept="${kept% }"
  [ "$kept" = "$cur" ] || front_record "$1" "$kept"
  [ "${2-}" = no-promote ] || for ref in $(tr ' ' '\n' <<<"$freed" | sort -u); do front_promote "$ref"; done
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
