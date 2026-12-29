#!/usr/bin/env bats
# notes-roll: the headless version roll (extracted from the retired task cockpit).
#
# A release tag closing its version rolls through here, and so does the cadence cut of a project
# with no tag (agentctl-wave-roll). Everything that makes a roll worth anything -- freezing the
# sheet, appending the agent changelog, summarising the frozen note -- has to happen with
# no TTY to ask.
#
# The level argument is where this can go quietly wrong. With none, notes numbers the version it
# cuts from what that version holds and opens the patch after it (stages.md, "Versions"); a
# level given bumps the next instead, and a major is only ever asked for.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  FROZEN="$HOME/versions/v1.0.0.md"
  mkdir -p "$(dirname "$FROZEN")"
  printf '# v1.0.0\n' > "$FROZEN"
}

# Point the `notes` stub's --release at $FROZEN so the post-roll steps have a real file.
with_frozen() { printf '%s' "$FROZEN" > "$NOTES_FIXTURE/roll.frozen"; }

notes_calls() { grep '^notes ' "$NOTES_FIXTURE/calls.log" 2>/dev/null || true; }

# -- the bump level --

@test "a roll with no level leaves the bump to notes -- no level flag reaches it" {
  with_frozen
  run "$NOTES_ROLL" personal demoapp
  assert_success
  run notes_calls
  assert_output --partial 'projects --release demoapp'
  refute_output --regexp '--(patch|minor|major)'
}

@test "patch, minor and major are reachable, but only by asking for them" {
  with_frozen
  "$NOTES_ROLL" personal demoapp patch
  "$NOTES_ROLL" personal demoapp minor
  "$NOTES_ROLL" personal demoapp major
  run notes_calls
  assert_output --partial 'projects --release demoapp --patch'
  assert_output --partial 'projects --release demoapp --minor'
  assert_output --partial 'projects --release demoapp --major'
}

@test "an unknown level is REFUSED, not guessed at" {
  # NEGATIVE CONTROL. Falling through to patch on a typo would let a caller that meant
  # `minor` silently ship a release as a wave.
  with_frozen
  run "$NOTES_ROLL" personal demoapp sideways
  assert_failure
  run notes_calls
  refute_output --partial '--release demoapp'
}

@test "a missing profile or project is refused before anything is rolled" {
  run "$NOTES_ROLL" personal
  assert_failure
  run notes_calls
  refute_output --partial '--release'
}

@test "an exact version and carry reach notes as --next and --carry" {
  # What agentctl-wave-roll and the release runbook pass when a tag closes its wave.
  with_frozen
  run "$NOTES_ROLL" personal demoapp v2.0.0 carry
  assert_success
  run notes_calls
  assert_output --partial 'projects --release demoapp --next v2.0.0 --carry'
}

@test "an unknown mode is REFUSED, not ignored" {
  with_frozen
  run "$NOTES_ROLL" personal demoapp patch carryy
  assert_failure 2
  run notes_calls
  refute_output --partial '--release demoapp'
}

# -- the caller has to be able to tell that it failed --

@test "a failed roll exits non-zero" {
  # roll_project can afford to swallow this (a human is reading the popup); a wave cannot.
  : > "$NOTES_FIXTURE/roll.fail"
  run "$NOTES_ROLL" personal demoapp
  assert_failure
}

@test "a failed roll never appends a changelog to a note it did not freeze" {
  : > "$NOTES_FIXTURE/roll.fail"
  with_frozen
  run "$NOTES_ROLL" personal demoapp
  assert_failure
  run cat "$FROZEN"
  assert_output '# v1.0.0'
}

# -- the artifacts a headless roll must still produce --

@test "the agent changelog is appended to the note that was just frozen" {
  # This is the whole reason for the extraction: it used to be unreachable without a TTY.
  cat > "$SANDBOX/bin/agent-usage" <<'EOF'
#!/usr/bin/env bash
[ "${1:-}" = changelog ] && printf '## Agents (%s)\n- 3 sessions, 42 edits\n' "${2:-}"
EOF
  chmod +x "$SANDBOX/bin/agent-usage"
  with_frozen
  run "$NOTES_ROLL" personal demoapp
  assert_success
  run cat "$FROZEN"
  assert_output --partial '- 3 sessions, 42 edits'
  # keyed by the CANONICAL name, not the display name -- that is what agent-usage indexes by
  assert_output --partial '## Agents (demoapp)'
}

@test "the agent changelog folds in the repo's sessions, except for an app of a monorepo" {
  # binks is apps/binks in bnb-platform: bnb-platform's sessions are every app's, not binks's.
  cat > "$SANDBOX/bin/agent-usage" <<'EOF'
#!/usr/bin/env bash
[ "${1:-}" = changelog ] && printf '## Agents (%s)\n' "${2:-}"
EOF
  chmod +x "$SANDBOX/bin/agent-usage"
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  echo '{"trackers": {"_comment": "a string key", "demoapp": {"repo": "mono", "path": "apps/demoapp"}, "tool": {"repo": "mono"}}}' > "$PROJECT_MAP_FILE"
  with_frozen
  run "$NOTES_ROLL" personal demoapp
  assert_success
  run cat "$FROZEN"
  assert_output --partial '## Agents (demoapp)'
  refute_output --partial '## Agents (mono)'
  # negative control: a project in the repo with no path keeps the repo's sessions
  printf '# v1.0.0\n' > "$FROZEN"
  with_frozen
  run "$NOTES_ROLL" personal tool
  assert_success
  run cat "$FROZEN"
  assert_output --partial '## Agents (tool)'
  assert_output --partial '## Agents (mono)'
}

@test "a roll with no agent sessions recorded still succeeds and says so" {
  cat > "$SANDBOX/bin/agent-usage" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
  chmod +x "$SANDBOX/bin/agent-usage"
  with_frozen
  run "$NOTES_ROLL" personal demoapp
  assert_success
  assert_output --partial 'skipping the agent changelog'
}

@test "no agent-usage on PATH is a silent no-op, not a failed roll" {
  rm -f "$SANDBOX/bin/agent-usage"
  with_frozen
  run "$NOTES_ROLL" personal demoapp
  assert_success
}

@test "the roll reports what it did" {
  with_frozen
  run "$NOTES_ROLL" personal demoapp
  assert_success
  assert_output --partial 'v1.0.0 -> v1.0.1'
}

# -- the tag guard --
#
# A roll freezes a version note. On a SHIPPING app that number must already be a git
# tag: the app owns the version and the sheet only tracks it. Nothing linked the two
# before, so a sheet reached v1.11.2 while the newest tag was v1.11.0.
#
# The guard VERIFIES and never tags - creating one would make an agent able to ship.
#
# These drive the REAL tag reads against a REAL repo with REAL tags and a real registry naming its
# checkout (and its tagGlob, from TAG_GLOB): what the project shipped is its newest release tag, as
# in production. Stubbing either would leave the tag shapes (`<product>-v*`, bare `v*`) untested,
# the half most likely to rot.

# $1=project $2=the wave version the sheet would freeze, $3.. = tags that exist
with_shipping_project() {
  local proj="$1" ver="$2" repo t; shift 2
  repo="$SANDBOX/repos/$proj"
  mkdir -p "$repo"
  git -C "$repo" init -q
  git -C "$repo" -c user.email=t@t -c user.name=t commit -q --allow-empty -m init
  for t in "$@"; do git -C "$repo" tag "$t"; done
  printf '%s' "$ver" > "$NOTES_FIXTURE/version-of.$proj"
  export PROJECT_MAP_FILE="$SANDBOX/project-map.json"
  printf '{"paths": {"%s": "%s"}, "trackers": {"%s": {"tagGlob": "%s"}}}\n' \
    "$repo" "$proj" "$proj" "${TAG_GLOB:-}" > "$PROJECT_MAP_FILE"
}

@test "a shipping app rolls when a tag ships that exact version" {
  with_frozen
  with_shipping_project demoapp v1.13.0 demoapp-v1.13.0
  run "$NOTES_ROLL" personal demoapp minor
  assert_success
  run notes_calls
  assert_output --partial 'projects --release demoapp'
}

@test "a shipping app REFUSES to freeze a version no tag ships" {
  with_frozen
  with_shipping_project demoapp v1.13.0 demoapp-v1.12.2
  run "$NOTES_ROLL" personal demoapp minor
  assert_failure
  assert_output --partial 'no git tag ships it'
  assert_output --partial 'v1.13.0'
  # and the sheet is untouched: the refusal happens BEFORE notes is asked to roll
  run notes_calls
  refute_output --partial 'projects --release demoapp'
}

# $1=what `notes projects --version-of <name> --cut` prints, or `fail` for a notes older than --cut.
# Without it, the stub prints the sheet's number for --cut too.
with_cut() {
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes.stub"
  cat > "$SANDBOX/bin/notes" <<EOF
#!/usr/bin/env bash
case " \$* " in *" --cut "*) [ '$1' = fail ] && exit 2; printf '%s\\n' '$1'; exit 0 ;; esac
exec "\$(dirname "\$0")/notes.stub" "\$@"
EOF
  chmod +x "$SANDBOX/bin/notes"
}

@test "a no-level roll checks the tag of the number notes cuts, not the sheet's" {
  # A feature closed in v1.13.2 makes notes cut it as v1.14.0, a version the v1.13.2 tag never
  # shipped. Checking the sheet's number let that freeze through.
  with_frozen
  with_shipping_project demoapp v1.13.2 demoapp-v1.13.2
  with_cut v1.14.0
  run "$NOTES_ROLL" personal demoapp
  assert_failure
  assert_output --partial 'refusing to freeze v1.14.0'
  assert_output --partial 'to freeze it as v1.13.2, name the level (patch)'
  run notes_calls
  refute_output --partial 'projects --release demoapp'
  # control: a level names the number, so the sheet's tagged v1.13.2 is what freezes
  run "$NOTES_ROLL" personal demoapp patch
  assert_success
  run notes_calls
  assert_output --partial 'projects --release demoapp --patch'
}

@test "a no-level roll REFUSES when notes cannot say what number it cuts" {
  # NEGATIVE CONTROL: a notes older than --cut must not leave the sheet's number checked.
  with_frozen
  with_shipping_project demoapp v1.13.2 demoapp-v1.13.2
  with_cut fail
  run "$NOTES_ROLL" personal demoapp
  assert_failure
  assert_output --partial 'cannot say what number it cuts'
  run notes_calls
  refute_output --partial 'projects --release demoapp'
}

@test "a no-level roll passes when a tag ships the number notes cuts" {
  with_frozen
  with_shipping_project demoapp v1.13.2 demoapp-v1.13.2 demoapp-v1.14.0
  with_cut v1.14.0
  run "$NOTES_ROLL" personal demoapp
  assert_success
}

@test "a release already past the sheet lets the roll through: the open version will never get a tag" {
  # The sheet sits at v1.13.0 and the app shipped v1.14.0: refusing would pin the sheet behind the app.
  with_frozen
  with_shipping_project demoapp v1.13.0 demoapp-v1.14.0
  run "$NOTES_ROLL" personal demoapp minor
  assert_success
  run notes_calls
  assert_output --partial 'projects --release demoapp --minor'
  # NEGATIVE CONTROL: a newest tag below the sheet ships nothing of it
  rm -rf "$SANDBOX/repos/demoapp"
  with_shipping_project demoapp v1.13.0 demoapp-v1.12.0
  run "$NOTES_ROLL" personal demoapp minor
  assert_failure
  assert_output --partial 'no git tag ships it'
}

@test "a prerelease of the version does not count as shipping it" {
  with_frozen
  with_shipping_project demoapp v1.13.0 demoapp-v1.0.0 demoapp-v1.13.0-rc1
  run "$NOTES_ROLL" personal demoapp minor
  assert_failure
  assert_output --partial 'no git tag ships it'
}

@test "a declared tagGlob finds the tag whose prefix is not the project name" {
  with_frozen
  TAG_GLOB='portfolio-v*' with_shipping_project kenneth-black-portfolio v1.6.4 portfolio-v1.6.4
  run "$NOTES_ROLL" personal kenneth-black-portfolio minor
  assert_success
  run notes_calls
  assert_output --partial 'projects --release kenneth-black-portfolio'
}

@test "a declared tagGlob is authoritative: its prerelease, or another family's tag, does not ship the version" {
  with_frozen
  TAG_GLOB='portfolio-v*' with_shipping_project kenneth-black-portfolio v1.6.4 portfolio-v1.0.0 portfolio-v1.6.4-rc1 v1.6.4
  run "$NOTES_ROLL" personal kenneth-black-portfolio minor
  assert_failure
  assert_output --partial 'no git tag ships it'
}

@test "no environment variable waves a version no tag ships past the guard" {
  # ROLL_TAG_CHECK=off was the escape until 2026-11-19: only a tag ships a version.
  with_frozen
  with_shipping_project demoapp v1.13.0 demoapp-v1.12.2
  ROLL_TAG_CHECK=off run "$NOTES_ROLL" personal demoapp minor
  assert_failure
  assert_output --partial 'no git tag ships it'
  refute_output --partial 'to override'
  run notes_calls
  refute_output --partial 'projects --release demoapp'
}

@test "a NOTES-ONLY project is skipped, not refused for lacking tags it can never have" {
  with_frozen
  # no registry names a checkout, so nothing shipped: the notes-only signal. This is the
  # pre-existing behaviour and must not regress.
  run "$NOTES_ROLL" personal demoapp
  assert_success
  run notes_calls
  assert_output --partial 'projects --release demoapp'
}

# -- renumber: a sheet whose number ran ahead of its tags --
#
# 2026-10-25 a stray planned version made a tag roll open v1.16.0 on an app tagged v0.4.x.
# That number can never be tagged, so the tag guard would pin the sheet forever. A
# renumber is the way back down, and it only goes where the tags say it may.

@test "renumber reaches notes as --next --renumber, with carry if asked" {
  with_frozen
  with_shipping_project demoapp v1.16.0 demoapp-v1.0.0
  run "$NOTES_ROLL" personal demoapp v1.1.0 carry,renumber
  assert_success
  run notes_calls
  assert_output --partial 'projects --release demoapp --next v1.1.0 --renumber --carry'
}

@test "renumber needs an exact version" {
  with_frozen
  run "$NOTES_ROLL" personal demoapp minor renumber
  assert_failure 2
  run notes_calls
  refute_output --partial '--release demoapp'
}

@test "renumber REFUSES to land at or below the newest tag" {
  with_frozen
  with_shipping_project demoapp v1.16.0 demoapp-v1.0.0
  run "$NOTES_ROLL" personal demoapp v1.0.0 renumber
  assert_failure
  assert_output --partial 'above the newest tag'
  run notes_calls
  refute_output --partial 'projects --release demoapp'
}

@test "renumber REFUSES a sheet that did not run ahead of its tags" {
  with_frozen
  with_shipping_project demoapp v1.0.0 demoapp-v1.0.0
  run "$NOTES_ROLL" personal demoapp v1.1.0 renumber
  assert_failure
  assert_output --partial 'above the newest tag'
}

# -- --tag: one note per tag, named from the tag (agentctl-wave-roll on a tag-owned project) --

@test "--tag reaches notes, and the guard checks the tag rather than the sheet" {
  with_frozen
  # The sheet is open at v1.18.1, which no tag ships; the app skipped it for v1.19.0.
  with_shipping_project demoapp v1.18.1 demoapp-v1.19.0
  run "$NOTES_ROLL" --tag v1.19.0 personal demoapp v1.19.1 carry
  assert_success
  run notes_calls
  assert_output --partial 'projects --release demoapp --next v1.19.1 --carry --tag v1.19.0'
}

@test "--tag hands notes the family's release tags, so each row freezes under the tag holding its commit" {
  with_frozen
  TAG_GLOB='demoapp-v*' with_shipping_project demoapp v1.18.1 demoapp-v1.18.0 demoapp-v1.19.0 demoapp-v1.19.1-rc1 other-v2.0.0
  run "$NOTES_ROLL" --tag v1.19.0 personal demoapp v1.19.1 carry
  assert_success
  run notes_calls
  assert_output --partial "--tag v1.19.0 --checkout $SANDBOX/repos/demoapp --family /dev/stdin"
  # Releases of the family only: the prerelease and the other family's tag are not in it.
  run sort "$NOTES_FIXTURE/roll.family"
  assert_output "$(printf 'v1.18.0\tdemoapp-v1.18.0\nv1.19.0\tdemoapp-v1.19.0')"
}

@test "--tag hands notes the repo's PR merges, so a row with no commit freezes under the tag holding its PR" {
  with_frozen
  with_shipping_project demoapp v1.18.1 demoapp-v1.19.0
  git -C "$SANDBOX/repos/demoapp" remote add origin https://github.com/Owner/demoapp.git
  ss_answer prs.out '[{"number":7,"merge_sha":"abc1234","state":"MERGED"},{"number":8,"merge_sha":null}]'
  run "$NOTES_ROLL" --tag v1.19.0 personal demoapp v1.19.1 carry
  assert_success
  run notes_calls
  assert_output --partial "--family /dev/stdin --merges "
  run cat "$NOTES_FIXTURE/roll.merges"
  assert_output "$(printf '7\tabc1234')"
}

@test "a PR store that cannot answer rolls without merges, and says so" {
  # NEGATIVE CONTROL: the roll is never held on the store; the rows freeze with the tag as before.
  with_frozen
  with_shipping_project demoapp v1.18.1 demoapp-v1.19.0
  git -C "$SANDBOX/repos/demoapp" remote add origin https://github.com/Owner/demoapp.git
  ss_answer prs.rc 1
  run "$NOTES_ROLL" --tag v1.19.0 personal demoapp v1.19.1 carry
  assert_success
  assert_output --partial 'no PR store answer for demoapp'
  run notes_calls
  assert_output --partial '--family /dev/stdin'
  refute_output --partial '--merges'
}

@test "a roll with no --tag hands notes no family" {
  # NEGATIVE CONTROL: a cadence or hand roll freezes by the open version, as before.
  with_frozen
  with_shipping_project demoapp v1.13.0 demoapp-v1.13.0
  run "$NOTES_ROLL" personal demoapp minor
  assert_success
  run notes_calls
  refute_output --partial '--family'
}

@test "--tag REFUSES a version no tag in the family ships" {
  # NEGATIVE CONTROL: the same roll naming a tag that does not exist.
  with_frozen
  with_shipping_project demoapp v1.18.1 demoapp-v1.19.0
  run "$NOTES_ROLL" --tag v1.19.2 personal demoapp v1.19.3 carry
  assert_failure
  assert_output --partial 'no tag in the demoapp family ships v1.19.2'
  run notes_calls
  refute_output --partial 'projects --release demoapp'
}

@test "--tag wants vX.Y.Z, and never goes with renumber" {
  with_frozen
  run "$NOTES_ROLL" --tag 1.2 personal demoapp
  assert_failure 2
  run "$NOTES_ROLL" --tag v1.2.0 personal demoapp v1.1.0 renumber
  assert_failure 2
  # An empty tag (a caller's unset variable) is refused, never read as an untagged roll.
  run "$NOTES_ROLL" --tag "" personal demoapp
  assert_failure 2
  assert_output --partial '--tag needs a vX.Y.Z'
  run notes_calls
  refute_output --partial '--release demoapp'
}

@test "the agent changelog window skips a note with no planned rows" {
  # v1.0.0 is the previous real version (rolled at 100); v1.0.1 is a hotfix tag's empty note.
  # The window for the note being frozen starts at v1.0.0's stamp, not the hotfix's file time.
  cat > "$SANDBOX/bin/agent-usage" <<'EOF'
#!/usr/bin/env bash
[ "${1:-}" = changelog ] && printf '## Agents since %s\n' "${4:-}"
EOF
  chmod +x "$SANDBOX/bin/agent-usage"
  printf '# v1.0.0\n<!-- rolled: 100 -->\n' > "$FROZEN"
  printf '# v1.0.1\n<!-- no-planned-rows -->\n' > "$HOME/versions/v1.0.1.md"
  printf '# v1.1.0\n' > "$HOME/versions/v1.1.0.md"
  printf '%s' "$HOME/versions/v1.1.0.md" > "$NOTES_FIXTURE/roll.frozen"
  run "$NOTES_ROLL" personal demoapp
  assert_success
  run cat "$HOME/versions/v1.1.0.md"
  assert_output --partial '## Agents since 100'
}
