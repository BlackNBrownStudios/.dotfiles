#!/usr/bin/env bats
# agentctl-wave-roll publishes a verdict every pass.
#
# Without one, the unit's PENDING is promoted to STALLED on stop and fleet-liveness reads a
# quiet pass as a stall: it sat red 26 days on that alone. And a pass whose every tag fetch
# failed is a real stall, not a quiet one: it never saw tags pushed from CI or another box
# (4452 consecutive failed fetches under systemd, 2026-09-19 .. 10-14, all scored as fine).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  WAVE_ROLL="$REPO_ROOT/.local/bin/agentctl-wave-roll"
  printf 'personal\n' > "$NOTES_FIXTURE/profiles"
  # name TAB index link TAB status TAB version; no release version, so nothing ever rolls.
  # The index links summary.md, as every bnb project's does; the sheet is the README beside it.
  LAB="$HOME/lab/demoapp"
  mkdir -p "$LAB"
  printf '# demoapp\nVersion: v1.0.0 #beta\n' > "$LAB/README.md"
  printf 'demoapp\t%s/summary.md\tactive\tv1.0.0\n' "$LAB" > "$NOTES_FIXTURE/projects.personal"
  REPO="$SANDBOX/demoapp"
  git init -q "$SANDBOX/origin.git" --bare
  git init -q "$REPO"
  git -C "$REPO" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  export PROJECT_MAP_FILE="$SANDBOX/map.json" RELEASE_NOTES_SINCE=2026-01-01
  map

  export AGENTCTL_INBOX="$AGENTCTL_STATE_DIR/wave-roll"
  OUTCOME="$AGENTCTL_STATE_DIR/wave-roll/last-outcome"
}

@test "a pass with nothing to roll publishes NOOP, not silence" {
  git -C "$REPO" remote add origin "$SANDBOX/origin.git"
  run "$WAVE_ROLL"
  assert_success
  run cat "$OUTCOME"
  assert_output NOOP
}

@test "a pass where every tag fetch failed publishes STALLED" {
  # NEGATIVE CONTROL for the NOOP case: the same quiet pass, but blind.
  git -C "$REPO" remote add origin "$SANDBOX/missing.git"
  run "$WAVE_ROLL"
  assert_success
  run cat "$OUTCOME"
  assert_output STALLED
  run cat "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
  assert_output --partial 'tag fetch failed for all 1 repos'
  # git's own error names the cause (ar-3609): here, the remote that is not a repository.
  assert_output --partial "(fatal: '$SANDBOX/missing.git' does not appear to be a git repository): comparing against local tags"
}

@test "a project registry that is absent or not valid JSON publishes STALLED and rolls nothing (ar-11373)" {
  # Read as empty, the 2026-12-31 pass fetched no tags and backfilled a sheet off a registry with no parents.
  git -C "$REPO" remote add origin "$SANDBOX/origin.git"
  printf '{"paths": {' > "$PROJECT_MAP_FILE"
  run "$WAVE_ROLL"
  assert_failure
  assert_output --partial "wave-roll: the project registry $PROJECT_MAP_FILE is absent or not valid JSON; nothing done"
  run cat "$OUTCOME"
  assert_output STALLED
}

@test "the tag fetch reads the remote the repo lands on, not origin (ar-7456)" {
  # razer-laptop's home-config has only its forge remote, `forgejo`: `fetch origin` failed every pass.
  git -C "$REPO" remote add forgejo "$SANDBOX/origin.git"
  # NEGATIVE CONTROL: with no forge rule naming it, the pass asks origin and is blind.
  run "$WAVE_ROLL"
  run cat "$OUTCOME"
  assert_output STALLED
  run cat "$AGENTCTL_INBOX/activity.log"
  assert_output --partial "(fatal: 'origin' does not appear to be a git repository)"
  # On a listed Forgejo host the forge rule names `forgejo`; git reads that host's URL as the fixture path.
  git -C "$REPO" remote set-url forgejo https://git.example.test/o/demoapp
  export SO_FORGEJO_HOSTS=git.example.test
  local real_git
  real_git="$(command -v git)"
  # Only the fetch: `remote get-url` expands insteadOf too, and the rule reads the host from it.
  printf '#!/usr/bin/env bash\ncase " $* " in *" fetch "*) set -- -c "url.%s/origin.git.insteadOf=https://git.example.test/o/demoapp" "$@" ;; esac\nexec "%s" "$@"\n' \
    "$SANDBOX" "$real_git" > "$SANDBOX/bin/git"
  chmod +x "$SANDBOX/bin/git"
  run "$WAVE_ROLL"
  assert_success
  run cat "$OUTCOME"
  assert_output NOOP
}

@test "the tag fetch reads a submodule checkout, whose .git is a file (ar-12019)" {
  # The remote is missing, so the pass is STALLED only when it tried the fetch: skipping it is a NOOP.
  rm -r "$REPO"
  mkdir -p "$SANDBOX/parent/.git/modules"
  git init -q --separate-git-dir "$SANDBOX/parent/.git/modules/demoapp" "$REPO"
  [ -f "$REPO/.git" ]
  git -C "$REPO" remote add origin "$SANDBOX/missing.git"
  run "$WAVE_ROLL"
  assert_success
  run cat "$OUTCOME"
  assert_output STALLED
}

@test "the tag fetch carries a worker's Forgejo token for a listed host, and none without one (ar-7456)" {
  # razer-laptop's tilecast fetch asked for a username: the worker's bot token never reached it.
  git -C "$REPO" remote add origin "$SANDBOX/origin.git"
  local real_git
  real_git="$(command -v git)"
  printf '#!/usr/bin/env bash\ncase " $* " in *" fetch "*) env | grep "^GIT_CONFIG_" > "%s/fetch-env" ;; esac\nexec "%s" "$@"\n' \
    "$SANDBOX" "$real_git" > "$SANDBOX/bin/git"
  chmod +x "$SANDBOX/bin/git"
  export SO_FORGEJO_HOSTS=git.example.test
  # NEGATIVE CONTROL: no token file (the workstation), so the fetch keeps git's own helpers.
  run "$WAVE_ROLL"
  assert_success
  run grep -c 'credential.https://git.example.test.helper' "$SANDBOX/fetch-env"
  assert_output 0
  mkdir -p "$HOME/.config/forgejo"; echo worker-tok > "$HOME/.config/forgejo/token"
  run "$WAVE_ROLL"
  assert_success
  run grep -c 'credential.https://git.example.test.helper' "$SANDBOX/fetch-env"
  assert_output 2
}

@test "--dry-run publishes nothing" {
  git -C "$REPO" remote add origin "$SANDBOX/origin.git"
  run "$WAVE_ROLL" --dry-run
  assert_success
  [ ! -e "$OUTCOME" ]
}

# The registry: demoapp's checkout (CHECKOUT, else REPO) and its type (TYPE), there to prove the owner does not read it.
map() {
  jq -n --arg r "${CHECKOUT:-$REPO}" --arg t "${TYPE:-}" \
    '{paths: {($r): "demoapp"}, trackers: {demoapp: (if $t == "" then {} else {type: $t} end)}}' > "$PROJECT_MAP_FILE"
}

# tag NAME [DATE]: an annotated release tag in the checkout, created on DATE (after RELEASE_NOTES_SINCE by default).
tag() {
  GIT_COMMITTER_DATE="${2:-2026-06-01T12:00:00Z}" git -C "$REPO" -c user.name=t -c user.email=t@t tag -a -m "$1" "$1"
}

# -- which version a roll opens --
#
# 2026-10-25 a stray `v1.16.0 (planned)` version on an app tagged v0.4.0 was promoted, and the
# sheet ran so far ahead of its tags that no later tag could roll it.

shipped_at() { # $1=tag the app shipped; the sheet's open version is the same, so it rolls
  printf 'demoapp\t%s/summary.md\tactive\t%s\n' "$LAB" "$1" > "$NOTES_FIXTURE/projects.personal"
  tag "$1"
  git -C "$REPO" remote add origin "$SANDBOX/origin.git"
}

@test "a planned version that is the next release becomes current" {
  shipped_at v0.4.0
  printf 'v0.4.0\tcurrent\t3\t0\nv0.5.0\tplanned\t0\t0\n' > "$NOTES_FIXTURE/roadmap.demoapp"
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'v0.4.0 -> v0.5.0'
}

@test "a planned version far above the tag is skipped for the patch after it" {
  shipped_at v0.4.0
  printf 'v0.4.0\tcurrent\t3\t0\nv1.16.0\tplanned\t0\t0\n' > "$NOTES_FIXTURE/roadmap.demoapp"
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'v0.4.0 -> v0.4.1'
  assert_output --partial 'too far above tag v0.4.0'
}

@test "a tag rolls its sheet at any stage, draft and alpha included" {
  # Before systems-versions-p5 a project below beta never rolled (stages.md, "Versions").
  shipped_at v0.4.0
  for stage in draft alpha; do
    echo "$stage" > "$NOTES_FIXTURE/stage.demoapp"
    run "$WAVE_ROLL" --dry-run demoapp
    assert_output --partial 'would roll personal/demoapp: v0.4.0 -> v0.4.1 (tag v0.4.0'
  done
}

@test "a profile with automation = false is never rolled, by tag or by cadence" {
  shipped_at v1.0.0
  printf '[{"profile":"personal","name":"demoapp","automation":false,"release":{"cadence_days":7,"due_on":"2026-11-08","due":true,"backlog":false,"bump":"patch"}}]\n' > "$NOTES_FIXTURE/stats.json"
  run "$WAVE_ROLL" --dry-run demoapp
  refute_output --partial 'would roll'
  # NEGATIVE CONTROL: the same project managed rolls by its tag.
  sed -i 's/"automation":false/"automation":true/' "$NOTES_FIXTURE/stats.json"
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'would roll personal/demoapp: v1.0.0 -> v1.0.1 (tag v1.0.0'
}

@test "stats that cannot be read roll nothing and publish STALLED, never NOOP (ar-11373)" {
  shipped_at v1.0.0
  touch "$NOTES_FIXTURE/stats.fail"
  run "$WAVE_ROLL"
  run cat "$OUTCOME"
  assert_output STALLED
  run cat "$AGENTCTL_INBOX/activity.log"
  assert_output --partial 'FAILED demoapp: cannot read its stats, so it is not rolled'
  refute_output --partial 'released demoapp'
}

@test "stats past a pipe's size are read with no temp file: a full disk hides no automation = false (ar-11373)" {
  shipped_at v1.0.0
  jq -nc '[{profile: "personal", name: "demoapp", automation: false}, {profile: "x", name: "pad", pad: ("x" * 200000)}]' > "$NOTES_FIXTURE/stats.json"
  # A full /tmp: with SIGXFSZ ignored, a file past 40 KB fails its write, as bash's here-string file did.
  run bash -c 'trap "" XFSZ; ulimit -f 40; exec "$1"' _ "$WAVE_ROLL"
  assert_success
  refute_output --partial 'cannot create temp file'
  run cat "$OUTCOME"
  assert_output NOOP
}

@test "a tag that is not vX.Y.Z rolls nothing" {
  shipped_at v0.0.1-dev-baseline
  printf 'Version: v0.0.1 #draft\n' > "$LAB/README.md"
  printf 'demoapp\t%s/summary.md\tactive\tv0.0.1\n' "$LAB" > "$NOTES_FIXTURE/projects.personal"
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'skip demoapp: tag v0.0.1-dev-baseline is not vX.Y.Z'
  refute_output --partial 'would roll'
}

# -- the cadence cut of a project no tag ships --

due() { # $1=due $2=backlog $3=bump [$4=cut]: the project's `release` facts in `projects --stats --json`
  git -C "$REPO" remote get-url origin >/dev/null 2>&1 || git -C "$REPO" remote add origin "$SANDBOX/origin.git"
  printf '[{"profile":"personal","name":"demoapp","release":{"cadence_days":7,"last_cut":"2026-11-01","due_on":"2026-11-08","due":%s,"backlog":%s,"bump":"%s","cut":"%s"}}]\n' \
    "$1" "$2" "$3" "${4:-v1.0.0}" > "$NOTES_FIXTURE/stats.json"
}

@test "a sheet project past its cadence with closed rows is cut at the number its own epics derive" {
  # A feature closed in v1.0.0 numbers it v1.1.0, and the version after it opens as the patch.
  due true false minor v1.1.0
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'would roll personal/demoapp: v1.0.0 -> v1.1.1 (cadence 7d, minor, cut as v1.1.0'
  # NEGATIVE CONTROL: a patch cut as its own number names no renumber.
  due true false patch
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'would roll personal/demoapp: v1.0.0 -> v1.0.1 (cadence 7d, patch, carry'
  due true false minor v1.1.0
  WAVE_ROLL_BIN="$REPO_ROOT/.local/bin/notes-roll" run "$WAVE_ROLL" demoapp
  assert_success
  # notes-roll with no level leaves the bump to notes, and carries the open rows
  grep -q 'projects --release demoapp --carry' "$NOTES_FIXTURE/calls.log"
  refute_output --partial 'FAILED'
  grep -q 'rolled demoapp v1.0.0 -> v1.0.1 (cadence 7d, minor' "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
}

@test "a project whose checkout is missing here is never cadence-rolled, and the pass reads STALLED (ar-10536)" {
  # ctl-hel1 held the fleet lease with no playground clone: no tag read, so the sheet looked like
  # the owner and v0.6.0 rolled to v0.6.1 with nothing cut (2026-12-17).
  due true false minor v1.1.0
  export RELEASE_CUT_CONF="$SANDBOX/release-cut.json"
  echo '{"demoapp": {}}' > "$RELEASE_CUT_CONF"
  CHECKOUT="$SANDBOX/not-cloned-here" map
  run "$WAVE_ROLL" --dry-run demoapp
  assert_success
  refute_output --partial 'would roll'
  assert_output --partial "skip demoapp: due, but no checkout at $SANDBOX/not-cloned-here here, so its tags are unread"
  run "$WAVE_ROLL" demoapp
  assert_success
  run cat "$OUTCOME"
  assert_output STALLED
  run cat "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
  assert_output --partial "due, but no checkout here, so their tags are unread and they were not rolled: demoapp at $SANDBOX/not-cloned-here"
  refute_output --partial 'rolled demoapp'
  # Not due, the same project is no stall: a quiet pass stays quiet.
  rm -f "$OUTCOME"
  due false false minor
  run "$WAVE_ROLL" demoapp
  assert_success
  run cat "$OUTCOME"
  refute_output STALLED
  # NEGATIVE CONTROL: the same due project with its checkout here is cut on its cadence.
  due true false minor v1.1.0
  map
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'would roll personal/demoapp: v1.0.0 -> v1.1.1 (cadence 7d, minor, cut as v1.1.0'
  # NEGATIVE CONTROL: with no clone here, a project release-window does not cut is the sheet's and rolls.
  echo '{}' > "$RELEASE_CUT_CONF"
  CHECKOUT="$SANDBOX/not-cloned-here" map
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'would roll personal/demoapp: v1.0.0 -> v1.1.1 (cadence 7d, minor, cut as v1.1.0'
}

@test "a cut logs the old window's score and the new window's commit" {
  due true false patch
  printf 'window v1.0.0: committed 9, delivered 7, carried 2, dropped 0, interrupted 1; opened 2026-11-18, due 2026-11-19, cut 2026-11-19 (on time)\nwindow v1.0.1: 6 row(s) committed of capacity 8, due 2026-11-20\n' > "$NOTES_FIXTURE/roll.window"
  WAVE_ROLL_BIN="$REPO_ROOT/.local/bin/notes-roll" run "$WAVE_ROLL" demoapp
  assert_success
  run cat "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
  assert_output --partial 'window v1.0.0: committed 9, delivered 7, carried 2, dropped 0, interrupted 1;'
  assert_output --partial 'v1.0.1: 6 row(s) committed of capacity 8, due 2026-11-20'
  # NEGATIVE CONTROL: a cut with no snapshot prints no window line, and the log has none.
  rm "$NOTES_FIXTURE/roll.window"
  : > "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
  WAVE_ROLL_BIN="$REPO_ROOT/.local/bin/notes-roll" run "$WAVE_ROLL" demoapp
  assert_success
  run cat "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
  assert_output --partial 'rolled demoapp'
  refute_output --partial '; window'
}

@test "a sheet project not yet due, or a cadence behind, is not cut" {
  due false false patch
  run "$WAVE_ROLL" --dry-run demoapp
  refute_output --partial 'would roll'
  due true true patch
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'backlog personal/demoapp: v1.0.0 due since 2026-11-08 with closed rows: would backfill it by week'
  refute_output --partial 'would roll'
  # NEGATIVE CONTROL: the same project due and current is cut.
  due true false patch
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'would roll personal/demoapp: v1.0.0 -> v1.0.1 (cadence 7d, patch'
}

# 2026-12-07 finance, audio, gungan and marketing sat at v0.0.1 with closed rows: never cut, so
# no due day, and the pass skipped them while nothing ran the backfill they waited for (ar-7928).
@test "a backlog is backfilled by week on a real pass, never cut, and logged" {
  git -C "$REPO" remote add origin "$SANDBOX/origin.git"
  printf '[{"profile":"personal","name":"demoapp","release":{"cadence_days":7,"last_cut":null,"due_on":null,"due":true,"backlog":true,"bump":"minor"}}]\n' > "$NOTES_FIXTURE/stats.json"
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial "backlog personal/demoapp: v1.0.0 never cut with closed rows: would backfill it by week (--repo $REPO)"
  assert_not_called 'projects --backfill'
  printf 'demoapp: 9 rows -> 3 versions\ndemoapp backfilled 3 versions, v1.0.0 -> v1.0.3 (9 rows)\n' > "$NOTES_FIXTURE/backfill.out"
  run "$WAVE_ROLL" demoapp
  assert_success
  assert_called "notes --profile personal projects --backfill demoapp --weekly --repo $REPO"
  refute_output --partial 'would roll'
  run cat "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
  assert_output --partial 'demoapp backfilled 3 versions, v1.0.0 -> v1.0.3 (9 rows) (never cut)'
  assert_output --partial 'pass done: 0 rolled, 1 backfilled'
  run cat "$OUTCOME"
  assert_output WORKED
}

@test "a backfill with nothing before this week logs nothing; a failed one is loud" {
  git -C "$REPO" remote add origin "$SANDBOX/origin.git"
  due true true patch
  printf 'demoapp: nothing before this week to backfill\n' > "$NOTES_FIXTURE/backfill.out"
  run "$WAVE_ROLL" demoapp
  assert_success
  run cat "$OUTCOME"
  assert_output NOOP
  refute grep -q 'demoapp backfilled' "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
  grep -q 'pass done: 0 rolled, 0 backfilled' "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
  # NEGATIVE CONTROL: the same backfill refused is a failed pass.
  touch "$NOTES_FIXTURE/backfill.fail"
  run "$WAVE_ROLL" demoapp
  assert_failure
  grep -q 'FAILED to backfill demoapp v1.0.0 (due since 2026-11-08): .*rows do not add up' "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
  run cat "$OUTCOME"
  assert_output STALLED
  # The same refusal next pass fails again but pages once.
  run "$WAVE_ROLL" demoapp
  assert_failure
  [ "$(grep -c 'backfill failed: demoapp' "$NOTES_FIXTURE/calls.log")" = 1 ]
}

@test "a game with no tag of its own is cut by the sheet cadence, like an app" {
  # ar-3450: a game's builds carry only per-build tags, and skipping it left three focus games
  # uncut for weeks. A game that still carries its own `Version:` line is still cut this way.
  due true false patch
  for TYPE in game app; do
    map
    run "$WAVE_ROLL" --dry-run demoapp
    assert_output --partial 'would roll personal/demoapp: v1.0.0 -> v1.0.1 (cadence 7d, patch'
  done
  # NEGATIVE CONTROL: the same game not yet due is not cut.
  TYPE=game map
  due false false patch
  run "$WAVE_ROLL" --dry-run demoapp
  refute_output --partial 'would roll'
}

@test "the next major is still a plausible planned version" {
  shipped_at v0.4.0
  printf 'v0.4.0\tcurrent\t3\t0\nv1.0.0\tplanned\t0\t0\n' > "$NOTES_FIXTURE/roadmap.demoapp"
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'v0.4.0 -> v1.0.0'
}

@test "a project with no versioned sheet is skipped, whatever its index links" {
  # 2026-11-07: wave-roll skipped every project whose index links summary.md, which is all of
  # bnb, so unity-core-playground sat on its shipped v0.5.0 and the doctor went red.
  shipped_at v0.4.0
  rm "$LAB/README.md"
  run "$WAVE_ROLL" demoapp
  assert_success
  grep -q 'skip demoapp: no versioned sheet' "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
  # NEGATIVE CONTROL: the same project with its sheet back rolls.
  printf 'Version: v0.4.0\n' > "$LAB/README.md"
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'would roll personal/demoapp: v0.4.0 -> v0.4.1'
}

@test "a tasks.md sheet counts as a versioned sheet" {
  shipped_at v0.4.0
  rm "$LAB/README.md"
  : > "$LAB/tasks.md"
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'would roll personal/demoapp: v0.4.0 -> v0.4.1'
}

# -- one note per tag, named from the tag --

tags_since() { # $1=sheet version, $2=newest tag, $3..=tags since RELEASE_NOTES_SINCE
  local sheet="$1" newest="$2" t; shift 2
  printf '# demoapp\nVersion: %s #beta\n' "$sheet" > "$LAB/README.md"
  printf 'demoapp\t%s/summary.md\tactive\t%s\n' "$LAB" "$sheet" > "$NOTES_FIXTURE/projects.personal"
  for t in "$@"; do tag "$t"; done
  # The newest tag, when it is not one of those, is from before the notes began.
  git -C "$REPO" rev-parse -q --verify "refs/tags/$newest" >/dev/null || tag "$newest" 2025-06-01T12:00:00Z
  git -C "$REPO" remote add origin "$SANDBOX/origin.git"
}

@test "a tag above the open version rolls it, the note named from the tag" {
  # The app skipped v1.18.1 and tagged v1.19.0: the rows freeze as v1.19.0, not v1.18.1.
  tags_since v1.18.1 v1.19.0 v1.19.0
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'would roll personal/demoapp: v1.18.1 -> v1.19.1 (tag v1.19.0'
  WAVE_ROLL_BIN="$REPO_ROOT/.local/bin/notes-roll" run "$WAVE_ROLL" demoapp
  assert_success
  grep -q 'projects --release demoapp --next v1.19.1 --carry --tag v1.19.0' "$NOTES_FIXTURE/calls.log"
}

@test "a tag below the open version gets a note with no planned rows, once" {
  tags_since v1.20.0 v1.19.1 v1.19.1
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'would record personal/demoapp: v1.19.1, no planned rows (sheet open at v1.20.0)'
  refute_output --partial 'would roll'
  WAVE_ROLL_BIN="$REPO_ROOT/.local/bin/notes-roll" run "$WAVE_ROLL" demoapp
  assert_success
  grep -q 'projects --release demoapp --tag v1.19.1' "$NOTES_FIXTURE/calls.log"
  run cat "$OUTCOME"
  assert_output WORKED
  # NEGATIVE CONTROL: the tag's note exists, so there is nothing to record.
  mkdir -p "$LAB/versions" && : > "$LAB/versions/v1.19.1.md"
  run "$WAVE_ROLL" --dry-run demoapp
  refute_output --partial 'would record'
}

@test "a tag from before the notes began is not recorded" {
  # v1.19.1 is the newest tag but older than RELEASE_NOTES_SINCE: history, not a gap.
  tags_since v1.20.0 v1.19.1
  run "$WAVE_ROLL" --dry-run demoapp
  refute_output --partial 'would record'
  refute_output --partial 'would roll'
}

@test "two tags in one pass each get their note, lowest first" {
  tags_since v1.19.0 v1.19.1 v1.19.0 v1.19.1
  run "$WAVE_ROLL" --dry-run demoapp
  assert_line --index 0 --partial 'would roll personal/demoapp: v1.19.0 -> v1.19.1 (tag v1.19.0'
  assert_line --index 1 --partial 'would roll personal/demoapp: v1.19.1 -> v1.19.2 (tag v1.19.1'
}

@test "a roll whose open version cannot be read back stops the project's pass, loudly" {
  # The stub answers no --version-of, so after v1.19.0 rolls, v1.19.1 cannot be compared.
  tags_since v1.19.0 v1.19.1 v1.19.0 v1.19.1
  WAVE_ROLL_BIN="$REPO_ROOT/.local/bin/notes-roll" run "$WAVE_ROLL" demoapp
  assert_output --partial "FAILED demoapp: rolled on v1.19.0 but cannot read its open version back (''); v1.19.1 and later wait"
  run grep -c 'projects --release demoapp' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run cat "$OUTCOME"
  assert_output STALLED
}

@test "a game notes versions by its parent is never rolled, and the pass line names it" {
  # ar-4161: a game's version is the playground version it was cut in. notes reports the parent
  # as `version_parent` in --stats --json once the game's sheet drops its own Version: line.
  due true false patch
  jq '.[0].version_parent = "pg"' "$NOTES_FIXTURE/stats.json" > "$NOTES_FIXTURE/stats.t" && mv "$NOTES_FIXTURE/stats.t" "$NOTES_FIXTURE/stats.json"
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial "skip demoapp: its version is pg's"
  refute_output --partial 'would roll'
  run "$WAVE_ROLL" demoapp
  assert_success
  grep -q 'versioned by their parent, not rolled: demoapp' "$AGENTCTL_STATE_DIR/wave-roll/activity.log"
  # NEGATIVE CONTROL: with no version_parent (the game keeps its own Version: line) it is cut like an app.
  due true false patch
  run "$WAVE_ROLL" --dry-run demoapp
  assert_output --partial 'would roll personal/demoapp: v1.0.0 -> v1.0.1 (cadence 7d, patch'
}
