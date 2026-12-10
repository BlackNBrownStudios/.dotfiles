# shellcheck shell=bash
# moved-misses-pick.sh - whether what a base gained since a head last had it can affect nothing the
# head's own run ran, so a green run of the head stands for the merge. agent-land lands such a head
# behind its base (moved_misses_pick) instead of re-running the PR's checks (ar-6774).
#
# moved_misses_pick_files <top> <merge base> <moved> <own> <rev>
#   <top> the repo root whose tests/pick.sh answers; <moved> the files the base changed since the
#   merge base, <own> the head's, each a newline list (git diff --name-only --no-renames); <rev> a
#   revision holding the base's version of each moved test file. Succeeds on a miss.
#
# The picker answers both ways, over the tiers the gate runs (unit, integ, rust, ui, notes): the tests
# the base's new files pick (its PICK_CHANGED seam), and the tests the head's changes pick (all of ui;
# notes is the notes job's files). The broad set is on every head's list, so its lines do not count as
# shared; the ones the base picked are left in MISS_BROAD for a caller whose head is red, where a
# broad test may be the red and the move its fix (agent-land catch_up, ar-7175).
# Not a miss: no picker, a picker that fails or answers the whole tier (the harness), a base
# change to the gate's own machinery (CI files, lint, the notes binary), a base test file the head's
# changed files can reach (it is absent from the head's tree, so the picker never sees it), and skills
# changed on both sides (skill lint reads the whole listing). The head's side is picked only when the
# base's picks something, since an empty base side is a miss whatever the head picked. Why: a green
# run that outlived main's next merge was re-run until a saturated pool cut it (ar-6019: #3546 went
# green twice and never landed).
moved_misses_pick_files() {
  local top=$1 mb=$2 moved=$3 own=$4 rev=$5 tier mine='' theirs='' picked errf f text moved_tests broad
  MISS_BROAD=''
  [ -x "$top/tests/pick.sh" ] || return 1
  [ -n "$moved" ] || return 0
  ! grep -qE '^(\.github/|tests/(lint|skill-lint|Dockerfile|docker\.sh|unit-jobs)|\.local/src/notes-cli/)' <<<"$moved" || return 1
  ! { grep -q '^\.claude/skills/' <<<"$moved" && grep -q '^\.claude/skills/' <<<"$own"; } || return 1
  errf=$(mktemp) || return 1
  for tier in unit integ rust ui notes; do
    picked=$(cd "$top" && PICK_CHANGED=$moved tests/pick.sh "$tier" "$mb" 2>"$errf") || { rm -f "$errf"; return 1; }
    # "(full: <why>)" is the picker falling back to the whole tier, which a base change to the harness does
    ! grep -q '(full:' "$errf" || { rm -f "$errf"; return 1; }
    theirs+=$'\n'"$picked"
  done
  rm -f "$errf"
  # A test file base added or changed runs against the head's changed files in the merged tree.
  moved_tests=$(grep -E '^tests/(unit|integ|ui)/[^/]+\.bats$' <<<"$moved" || true)
  if [ -n "$moved_tests" ]; then
    (
      # shellcheck source=test-pick.sh
      . "$top/.local/lib/test-pick.sh" 2>/dev/null || exit 1
      while read -r f; do
        text=$(git -C "$top" show "$rev:$f" 2>/dev/null) || continue
        ! test_picked "$own" "$f" <<<"$text" || exit 1
      done <<<"$moved_tests"
    ) || return 1
  fi
  broad=$(sed -n 's#^\([a-z]*/[^[:space:]#]*\.bats\).*#\1#p' "$top/tests/broad.txt" 2>/dev/null; echo)
  MISS_BROAD=$(grep -xFf <(printf '%s\n' "$broad") <<<"$theirs" | grep . || true)
  theirs=$(grep -vxFf <(printf '%s\n' "$broad") <<<"$theirs" | grep . || true)
  [ -n "$theirs" ] || return 0
  for tier in unit integ rust ui notes; do
    if [ "$tier" = ui ]; then picked=$(cd "$top" && tests/pick.sh ui 2>/dev/null) || return 1
    else picked=$(cd "$top" && PICK_CHANGED=$own tests/pick.sh "$tier" "$mb" 2>/dev/null) || return 1
    fi
    mine+=$'\n'"$picked"
  done
  ! grep -qxFf <(printf '%s\n' "$theirs") <<<"$mine" || return 1
}
