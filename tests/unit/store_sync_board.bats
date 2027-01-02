#!/usr/bin/env bats
# store-sync's notes-store merge drivers (ar-6829): two hosts that each take a board id inside one sync
# window must sync clean. `board` merges the sheets, version sheets and outbox.md, `ids` takes the higher n of each code;
# `derived` and `note` take the generated feeds and the continuous log (ar-6890).
# Each "machine" is a clone of a local bare origin, synced in the foreground with its own state dir.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  BIN="$REPO_ROOT/.local/bin/store-sync"
  export AQ_REAL="$REPO_ROOT/.local/bin/agent-queue"   # the stubs below pass store ops to it
  # renumber calls agent-queue by PATH: the build under test, which a test's own stub replaces
  aq_stub 'exec "$AQ_REAL" "$@"'
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
  export STORE_SYNC_SSH_KEY=/nonexistent
  ORIGIN="$SANDBOX/origin.git"
  git init -q --bare -b master "$ORIGIN"
  local seed="$SANDBOX/seed"
  git init -q -b master "$seed"
  P=lab/projects/current/agent-runtime
  mkdir -p "$seed/$P"
  printf 'id:ar-6818\n' > "$seed/$P/.ids"
  printf '# agent-runtime\n\n## Inbox\n\n## Tasks\n### Now\n- [ ] base row #c1 <!-- id:ar-6818 -->\n  its note\n\n## Later\n- [ ] tail row <!-- id:ar-6700 -->\n' > "$seed/$P/README.md"
  printf '# Outbox\n\n## Outbox\n- [ ] first\n' > "$seed/outbox.md"
  # notes-cli's outbox and captures locks, tracked in the real store as here.
  : > "$seed/.outbox.lock"; : > "$seed/.captures.lock"
  git -C "$seed" add -A && git -C "$seed" commit -q -m seed
  git -C "$seed" push -q "$ORIGIN" master
  git clone -q "$ORIGIN" "$SANDBOX/a"; git clone -q "$ORIGIN" "$SANDBOX/b"
  BOARD=$P/README.md
}

# sync <name>: run the notes store's sync as that machine, with its own state dir.
sync_on() { local m="$1"; shift; HOME="$SANDBOX/home-$m" NOTES_DIR="$SANDBOX/$m" "$BIN" --store notes "$@"; }

# add_rows <name> <file> <line>...: append lines after the base row's note, as a host filing rows does.
add_rows() {
  local m="$1" f="$SANDBOX/$1/$2"; shift 2
  printf '%s\n' "$@" > "$f.rows"
  awk -v rows="$f.rows" '{ print } /^  its note$/ { while ((getline l < rows) > 0) print l }' "$f" > "$f.n" && mv "$f.n" "$f" && rm -f "$f.rows"
}

# A stub agent-queue on PATH running <body>, its store ops the real binary's.
aq_stub() {
  mkdir -p "$SANDBOX/bin"
  printf '#!/usr/bin/env bash\n[ "$1" != store ] || exec "$AQ_REAL" "$@"\n%s\n' "$1" > "$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
}
origin_file() { git -C "$ORIGIN" show "master:$1"; }

@test "two hosts that each took ar-6819 and ar-6820 sync clean: the local rows are renumbered with their #after refs" {
  add_rows a $BOARD '- [ ] a one #c2 <!-- id:ar-6819 -->' '- [ ] a two #after/ar-6819 <!-- id:ar-6820 -->'
  printf 'id:ar-6820\n' > "$SANDBOX/a/$P/.ids"
  add_rows b $BOARD '- [ ] b one #c2 <!-- id:ar-6819 -->' '- [ ] b two #after/ar-6819 <!-- id:ar-6820 -->'
  printf 'id:ar-6820\n' > "$SANDBOX/b/$P/.ids"
  run sync_on a
  assert_success
  run sync_on b
  assert_success
  assert_output --partial "COMPLETE: origin at"
  run origin_file "$BOARD"
  assert_line --partial "- [ ] a one #c2 <!-- id:ar-6819 -->"
  assert_line --partial "- [ ] a two #after/ar-6819 <!-- id:ar-6820 -->"
  assert_line --partial "- [ ] b one #c2 <!-- id:ar-6821 -->"
  assert_line --partial "- [ ] b two #after/ar-6821 <!-- id:ar-6822 -->"
  [ "$(printf '%s\n' "$output" | grep -c '<!-- id:ar-6819')" = 1 ]
  [ "$(printf '%s\n' "$output" | grep -c '<!-- id:ar-6820')" = 1 ]
  assert_equal "$(origin_file $P/.ids)" "id:ar-6820"
  grep -q "ar-6819 was taken on both hosts; this side's row is now ar-6821" "$SANDBOX/home-b/.local/state/notes-sync/sync.log"
  # The clean merge pushed, and a is at origin's tip after its own next sync.
  run sync_on a
  assert_success
  assert_equal "$(git -C "$SANDBOX/a" rev-parse HEAD)" "$(git -C "$ORIGIN" rev-parse master)"
}

@test "the new id is past an id only origin's .ids holds, a row already archived" {
  printf 'id:ar-6825\n' > "$SANDBOX/b/$P/.ids"
  add_rows b $BOARD '- [ ] b one <!-- id:ar-6819 -->'
  sync_on b >/dev/null
  add_rows a $BOARD '- [ ] a one <!-- id:ar-6819 -->'
  run sync_on a
  assert_success
  run origin_file "$BOARD"
  assert_line --partial "- [ ] b one <!-- id:ar-6819 -->"
  assert_line --partial "- [ ] a one <!-- id:ar-6826 -->"
  assert_equal "$(origin_file $P/.ids)" "id:ar-6825"
}

@test "two different rows added at one spot with different ids both stay" {
  add_rows a $BOARD '- [ ] a only <!-- id:ar-6819 -->'
  add_rows b $BOARD '- [ ] b only <!-- id:ar-6830 -->'
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$BOARD"
  assert_line --partial "<!-- id:ar-6819 -->"
  assert_line --partial "<!-- id:ar-6830 -->"
}

@test "one row edited on both sides stays one row, the side that changed it from the base" {
  sed -i 's/^- \[ \] base row #c1/- [\/] base row #c1/' "$SANDBOX/a/$BOARD"
  sed -i 's/^- \[ \] base row #c1/- [x] base row #c1/' "$SANDBOX/b/$BOARD"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$BOARD"
  [ "$(printf '%s\n' "$output" | grep -c '<!-- id:ar-6818')" = 1 ]
  assert_line --partial "its note"
  [ "$(printf '%s\n' "$output" | grep -c 'its note')" = 1 ]
  assert_line --partial "- [x] base row #c1"
}

@test "a row started on this host and closed on the other keeps the close (ar-6521)" {
  sed -i 's/^- \[ \] base row #c1/- [x] base row #c1/' "$SANDBOX/a/$BOARD"
  sed -i 's/^- \[ \] base row #c1/- [\/] base row #c1/' "$SANDBOX/b/$BOARD"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$BOARD"
  [ "$(printf '%s\n' "$output" | grep -c '<!-- id:ar-6818')" = 1 ]
  assert_line --partial "- [x] base row #c1"
}

@test "a closed row reopened on the other host while this one edits it stays reopened" {
  sed -i 's/^- \[ \] base row #c1/- [x] base row #c1/' "$SANDBOX/a/$BOARD"
  sync_on a >/dev/null
  sync_on b >/dev/null
  sed -i 's/^- \[x\] base row #c1/- [ ] base row #c1/' "$SANDBOX/a/$BOARD"
  sed -i 's/^- \[x\] base row #c1/- [x] base row #c1 #high/' "$SANDBOX/b/$BOARD"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$BOARD"
  [ "$(printf '%s\n' "$output" | grep -c '<!-- id:ar-6818')" = 1 ]
  assert_line --partial "- [ ] base row #c1"
}

@test "the same new row on both sides is one row, not a collision" {
  add_rows a $BOARD '- [ ] same <!-- id:ar-6819 -->'
  add_rows b $BOARD '- [ ] same <!-- id:ar-6819 -->'
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$BOARD"
  [ "$(printf '%s\n' "$output" | grep -c 'same')" = 1 ]
  refute_output --partial "ar-6820"
}

@test "two hosts appending to outbox.md keep both lines" {
  printf -- '- [ ] from a\n' >> "$SANDBOX/a/outbox.md"
  printf -- '- [ ] from b\n' >> "$SANDBOX/b/outbox.md"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file outbox.md
  assert_line "- [ ] from a"
  assert_line "- [ ] from b"
}

# notes_append <name> <line>: append a line as notes-cli's outbox append does: under its outbox lock,
# a read of the whole file and an atomic rename of the new one, its temp file outside the clone so no sync commits it.
notes_append() {
  flock "$SANDBOX/$1/.outbox.lock" sh -c 'cat "$1" > "$2" && printf "%s\n" "$3" >> "$2" && mv "$2" "$1"' _ "$SANDBOX/$1/outbox.md" "$SANDBOX/outbox-$1.tmp" "$2"
}

@test "each working-tree merge of the notes store holds every notes-cli write lock (ar-10532)" {
  # A git on PATH that, at each `git merge` (the step that rewrites the working tree), records whether
  # each lock is free to a new holder, as a notes writer would find it.
  local real shim="$SANDBOX/shim" rec="$SANDBOX/merges" m n
  real=$(command -v git)
  mkdir -p "$shim"
  printf '%s\n' '#!/usr/bin/env bash' \
    'a=("$@"); i=0' \
    'while [ "$i" -lt "${#a[@]}" ]; do case "${a[$i]}" in -C|-c) i=$((i + 2)) ;; *) break ;; esac; done' \
    'if [ "${a[$i]:-}" = merge ]; then while IFS= read -r l; do if flock -n "$l" true; then echo "free $l"; else echo "held $l"; fi; done <<< "$MERGE_LOCKS" >> "$MERGE_REC"; fi' \
    "exec $real \"\$@\"" > "$shim/git"
  chmod +x "$shim/git"
  export MERGE_REC="$rec"
  printf -- '- [ ] from a\n' >> "$SANDBOX/a/outbox.md"
  sync_on a >/dev/null
  printf -- '- [ ] from b\n' >> "$SANDBOX/b/outbox.md"
  # b merges a's line beside its own; then a, with no edit of its own, fast-forwards to b's merge.
  for m in b a; do
    mkdir -p "$SANDBOX/home-$m/.local/state/notes"
    # One a line: the sandbox path has a space in it.
    MERGE_LOCKS="$SANDBOX/$m/.outbox.lock"$'\n'"$SANDBOX/$m/.captures.lock"
    for n in ptask backlog report phone improvements; do MERGE_LOCKS+=$'\n'"$SANDBOX/home-$m/.local/state/notes/$n.lock"; done
    export MERGE_LOCKS
    PATH="$shim:$PATH" run sync_on "$m"
    assert_success
  done
  run cat "$rec"
  refute_output --partial "free"
  assert_equal "$(wc -l < "$rec")" 14
  for m in a b; do
    assert_line "held $SANDBOX/home-$m/.local/state/notes/ptask.lock"
    assert_line "held $SANDBOX/$m/.outbox.lock"
    assert_line "held $SANDBOX/home-$m/.local/state/notes/backlog.lock"
  done
}

@test "store-sync's notes write locks name every lock notes-cli takes over a vault file (ar-10532)" {
  # Each lock notes-cli names: a `LOCK` const under its state dir, or a literal `*.lock` file. ingest's
  # (`with_extension("lock")`) guards a file outside the vault, so no literal of it is here.
  local want held
  want=$(grep -rhoE '"[.a-z_]+\.lock"|LOCK: &str = "[a-z_]+"' "$REPO_ROOT/.local/src/notes-cli/src" | sed -E 's/.*"([.a-z_]+)"$/\1/; /\.lock$/!s/$/.lock/' | sort -u)
  [ -n "$want" ]
  held=$(sed -n '/^const NOTES_LOCKS/,/^];/p' "$REPO_ROOT/.local/src/fleet/src/store_sync/engine.rs" | grep -oE '"[.a-z_]+\.lock"' | tr -d '"' | sort -u)
  run comm -23 <(printf '%s\n' "$want") <(printf '%s\n' "$held")
  assert_output ""
}

@test "an outbox appended in a loop while syncs merge another host's lines keeps every line (ar-10532)" {
  local stop="$SANDBOX/stop" wrote="$SANDBOX/wrote" pid k
  # The appender writes until told to stop; no pacing, so its writes land inside every step of a sync.
  ( i=0; while [ ! -e "$stop" ] && [ "$i" -lt 3000 ]; do
      i=$((i + 1)); notes_append a "- [ ] a line $i" && printf -- '- [ ] a line %s\n' "$i" >> "$wrote"
    done ) &
  pid=$!
  for k in 1 2 3 4 5 6; do
    printf -- '- [ ] b line %s\n' "$k" >> "$SANDBOX/b/outbox.md"
    run sync_on b
    assert_success
    run sync_on a
    assert_success
  done
  : > "$stop"
  wait "$pid"
  run sync_on a
  assert_success
  [ -s "$wrote" ]
  # Every appended line is in the working tree and in what a pushed, and so is each of b's.
  run comm -23 <(sort "$wrote") <(sort "$SANDBOX/a/outbox.md")
  assert_output ""
  run comm -23 <(sort "$wrote") <(origin_file outbox.md | sort)
  assert_output ""
  run origin_file outbox.md
  for k in 1 2 3 4 5 6; do assert_line "- [ ] b line $k"; done
}

# consume_vs_append <consumer> <appender>: both hosts hold two outbox lines; the consumer takes them out, as
# triage does, and syncs first, while the appender adds a line right after them and syncs second.
consume_vs_append() {
  printf -- '- [ ] story one\n- [ ] story two\n' >> "$SANDBOX/a/outbox.md"
  sync_on a >/dev/null && sync_on b >/dev/null
  grep -v '^- \[ \] story' "$SANDBOX/$1/outbox.md" > "$SANDBOX/$1/outbox.n" && mv "$SANDBOX/$1/outbox.n" "$SANDBOX/$1/outbox.md"
  printf -- '- [ ] later\n' >> "$SANDBOX/$2/outbox.md"
  sync_on "$1" >/dev/null
}

@test "outbox lines a host consumed stay consumed when the other host appended beside them (ar-8531)" {
  consume_vs_append a b
  run sync_on b
  assert_success
  assert_output --partial "COMPLETE: origin at"
  run origin_file outbox.md
  refute_line --partial "story"
  assert_line "- [ ] first"
  assert_line "- [ ] later"
}

@test "outbox lines the other host consumed stay consumed when this host appended beside them (ar-8531)" {
  consume_vs_append b a
  run sync_on a
  assert_success
  run origin_file outbox.md
  refute_line --partial "story"
  assert_line "- [ ] first"
  assert_line "- [ ] later"
}

@test "a sheet row one host archived stays gone when the other host filed a row beside it (ar-8531)" {
  sed -i '/<!-- id:ar-6700 -->/d' "$SANDBOX/a/$BOARD"
  printf -- '- [ ] b tail <!-- id:ar-6819 -->\n' >> "$SANDBOX/b/$BOARD"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$BOARD"
  refute_line --partial "id:ar-6700"
  assert_line "- [ ] b tail <!-- id:ar-6819 -->"
  assert_line --partial "<!-- id:ar-6818 -->"
}

@test "a row one host archived takes its note along when the other host edited the note, either way round (ar-8531)" {
  local m o
  for m in a b; do
    [ "$m" = a ] && o=b || o=a
    sed -i '/<!-- id:ar-6818 -->/,/^  its note/d' "$SANDBOX/$m/$BOARD"
    sed -i 's/^  its note$/  its note, edited/' "$SANDBOX/$o/$BOARD"
    sync_on "$m" >/dev/null
    run sync_on "$o"
    assert_success
    run origin_file "$BOARD"
    refute_line --partial "id:ar-6818"
    refute_line --partial "its note"
    assert_line --partial "<!-- id:ar-6700 -->"
    # Put the row back for the second round, the other host archiving it.
    sync_on "$m" >/dev/null
    printf -- '- [ ] base row #c1 <!-- id:ar-6818 -->\n  its note\n' >> "$SANDBOX/$m/$BOARD"
    sync_on "$m" >/dev/null && sync_on "$o" >/dev/null
  done
}

@test "two hosts appending to a project's improvements.md keep both bullets, in the personal, an org and a job tree" {
  local f t
  for t in "$P" lab/bnb/projects/current/unity-core-playground employment/jobs/acme/projects/current/site; do
    f=$t/improvements.md
    mkdir -p "$SANDBOX/a/$t"
    printf '# Improvements\n\n- first\n- promoted\n' > "$SANDBOX/a/$f"
  done
  sync_on a; sync_on b
  for t in "$P" lab/bnb/projects/current/unity-core-playground employment/jobs/acme/projects/current/site; do
    f=$t/improvements.md
    printf '# Improvements\n\n- first\n- from a\n' > "$SANDBOX/a/$f"
    printf '%s\n' '- from b' >> "$SANDBOX/b/$f"
  done
  sync_on a
  run sync_on b
  assert_success
  for t in "$P" lab/bnb/projects/current/unity-core-playground employment/jobs/acme/projects/current/site; do
    run cat "$SANDBOX/b/$t/improvements.md"
    assert_output "$(printf '# Improvements\n\n- first\n- from b\n- from a')"
  done
}

@test "a conflict in another notes file still stops the sync: the drivers cover the board files only" {
  echo 'x from a' > "$SANDBOX/a/today.md"
  echo 'x from b' > "$SANDBOX/b/today.md"
  sync_on a >/dev/null
  run sync_on b
  assert_failure
  assert_output --partial "conflicts in today.md"
}

# ar-6517: b's renumbered row left its running item on the old id, a started row no item named
# (board_orphan_started). The sync after the merge points b's item at the new id; a's item, whose row
# kept the old id, stays. A rehome that failed is tried again on the next sync, and a done one is not.
@test "a renumbered row's queue item follows it to the new id, and the other host's item on the old id stays" {
  sync_on b >/dev/null
  mkdir -p "$SANDBOX/bin"
  cat > "$SANDBOX/bin/agent-queue" <<'STUB'
#!/usr/bin/env bash
case "$1" in
  store) exec "$AQ_REAL" "$@" ;;
  list) printf '%s\n' '{"slug":"a-item","row":"agent-runtime:ar-6819","task":"canary ascii install windows readme"}' \
    '{"slug":"b-item","row":"agent-runtime:ar-6819","task":"land orphaned private pull request\nmore"}' \
    '{"slug":"other","row":"agent-runtime:ar-6818","after":"zero ar-6819","task":"base row"}'
    [[ "$*" != *active,done\ --since\ 20* ]] || printf '%s\n' '{"slug":"b-done","state":"done","file":"/q/done/d/b-done.md","row":"agent-runtime:ar-6819","task":"land orphaned private pull request"}' \
      '{"slug":"a-done","state":"done","file":"/q/done/d/a-done.md","row":"agent-runtime:ar-6819","after":"ar-6819","task":"canary ascii install windows readme"}' ;;
  rehome) echo "$*" >> "$AQ_LOG"; [ ! -f "$AQ_LOG.fail" ] || exit 1; echo "${10}: row $4:$8" ;;
esac
STUB
  chmod +x "$SANDBOX/bin/agent-queue"
  export AQ_LOG="$SANDBOX/aq.log"
  add_rows a $BOARD '- [x] feat(agent-runtime): canary ascii-install-windows-readme <!-- id:ar-6819 -->'
  add_rows b $BOARD '- [/] fix(agent-runtime): land orphaned private pull request #c1 <!-- id:ar-6819 run:1130 -->'
  sync_on a >/dev/null
  touch "$AQ_LOG.fail"
  run sync_on b
  assert_success
  run origin_file "$BOARD"
  assert_line --partial "land orphaned private pull request #c1 <!-- id:ar-6820 run:1130 -->"
  # b's done item follows too: it kept naming a's open row, a landing merged_open_rows read as a lost close (ar-13375).
  run cat "$SANDBOX/aq.log"
  assert_output "rehome ar-6819 --from agent-runtime --board agent-runtime --to ar-6820 --slug b-item
rehome ar-6819 --from agent-runtime --board agent-runtime --to ar-6820 --slug b-done --file /q/done/d/b-done.md"
  grep -q "renumber: b-item works agent-runtime:ar-6819, now ar-6820, and rehome failed" "$SANDBOX/home-b/.local/state/notes-sync/sync.log"
  # An item that waits after the old id is named, not moved: nothing on it says which row it meant.
  grep -q "renumber: agent-runtime:ar-6819 is now ar-6820, and other waits after ar-6819; .* agent-queue set <slug> after=ar-6820" "$SANDBOX/home-b/.local/state/notes-sync/sync.log"
  rm "$AQ_LOG.fail"
  run sync_on b
  assert_success
  [ "$(wc -l < "$SANDBOX/aq.log")" = 4 ]
  grep -q "renumber: b-item follows its row agent-runtime:ar-6819 to ar-6820" "$SANDBOX/home-b/.local/state/notes-sync/sync.log"
  # Once followed, no merge is read twice.
  run sync_on b
  assert_success
  [ "$(wc -l < "$SANDBOX/aq.log")" = 4 ]
}

# ar-10171: plan-epic-propose filed ar-10161 for the kblab plan, razer took ar-10161 the same second, and the
# merge moved ours to ar-10162, leaving the plan's epic: line on razer's telemetry row. The epic row's
# #plan/<slug> tag names its plan, so that plan follows; another plan naming the old id stays.
@test "a renumbered epic's plan names the new id on its epic: line, and another plan on the old id stays" {
  sync_on b >/dev/null
  mkdir -p "$SANDBOX/bin"
  aq_stub ':'
  local plans="$SANDBOX/home-b/.agent/plans"
  mkdir -p "$plans/_live" "$plans/agent-runtime"
  printf '# kblab\n\nepic: ar-6819 (one front command)\n\n```\nepic: ar-6819\n```\n\n## Phases\n\n- [ ] P1 one\n' > "$plans/_live/kblab-front.md"
  printf '# telemetry\n\nepic: ar-6819\n\n## Phases\n\n- [ ] P1 one\n' > "$plans/agent-runtime/telemetry.md"
  add_rows a $BOARD '- [ ] fix(telemetry): ablation survives the rollover #plan/telemetry <!-- id:ar-6819 -->'
  add_rows b $BOARD '- [ ] epic(views): one kblab command fronts every lab domain #plan/kblab-front #c1 <!-- id:ar-6819 -->'
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$BOARD"
  assert_line --partial "one kblab command fronts every lab domain #plan/kblab-front #c1 <!-- id:ar-6820 -->"
  run cat "$plans/_live/kblab-front.md"
  assert_output "$(printf '# kblab\n\nepic: ar-6820 (one front command)\n\n```\nepic: ar-6819\n```\n\n## Phases\n\n- [ ] P1 one')"
  run cat "$plans/agent-runtime/telemetry.md"
  assert_line "epic: ar-6819"
  grep -q "renumber: plan kblab-front follows its row agent-runtime:ar-6819 to ar-6820" "$SANDBOX/home-b/.local/state/notes-sync/sync.log"
  # Once followed, no merge is read twice.
  run sync_on b
  assert_success
  [ "$(grep -c 'renumber: plan kblab-front' "$SANDBOX/home-b/.local/state/notes-sync/sync.log")" = 1 ]
}

# ar-11367: a phase line names its board row, so a merge that renumbers the row moves the id on the line of the
# plan its brief names, and on no other plan's.
@test "a renumbered phase row's plan names the new id on that phase's line, and another plan on the old id stays" {
  sync_on b >/dev/null
  mkdir -p "$SANDBOX/bin"
  aq_stub ':'
  local plans="$SANDBOX/home-b/.agent/plans"
  mkdir -p "$plans/_live"
  printf '# front\n\nepic: ar-6810\n\n## Phases\n\n- [ ] P1 one <!-- row:ar-6818 -->\n- [ ] P2 two <!-- row:ar-6819 -->\n' > "$plans/_live/kblab-front.md"
  printf '# telemetry\n\n## Phases\n\n- [ ] P2 two <!-- row:ar-6819 -->\n' > "$plans/_live/telemetry.md"
  add_rows a $BOARD '- [ ] fix(telemetry): ablation survives the rollover <!-- id:ar-6819 -->' '  - Phase 2 of the plan /x/.agent/plans/_live/telemetry.md: two.'
  add_rows b $BOARD '- [ ] feat(views): two (P2) #of/ar-6810 <!-- id:ar-6819 -->' '  - Phase 2 of the plan /x/.agent/plans/_live/kblab-front.md: two.'
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$BOARD"
  assert_line --partial "two (P2) #of/ar-6810 <!-- id:ar-6820 -->"
  run cat "$plans/_live/kblab-front.md"
  assert_line -- "- [ ] P1 one <!-- row:ar-6818 -->"
  assert_line -- "- [ ] P2 two <!-- row:ar-6820 -->"
  run cat "$plans/_live/telemetry.md"
  assert_line -- "- [ ] P2 two <!-- row:ar-6819 -->"
  grep -q "renumber: plan kblab-front follows its row agent-runtime:ar-6819 to ar-6820" "$SANDBOX/home-b/.local/state/notes-sync/sync.log"
}

@test "a renumbered phase row's plan follows under an upper-case name, and a brief whose path names no plan file fails no follow" {
  sync_on b >/dev/null
  mkdir -p "$SANDBOX/bin"
  aq_stub ':'
  local plans="$SANDBOX/home-b/.agent/plans" log="$SANDBOX/home-b/.local/state/notes-sync/sync.log"
  mkdir -p "$plans/_live"
  printf '# wp\n\n## Phases\n\n- [ ] P2 two <!-- row:ar-6819 -->\n' > "$plans/_live/WP1.md"
  add_rows a $BOARD '- [ ] fix(telemetry): rollover <!-- id:ar-6819 -->' '- [ ] fix(telemetry): lag <!-- id:ar-6820 -->'
  add_rows b $BOARD '- [ ] feat(views): two (P2) <!-- id:ar-6819 -->' '  - Phase 2 of the plan /x/.agent/plans/_live/WP1.md: two.' '- [ ] docs(views): three <!-- id:ar-6820 -->' '  - Phase 3 of the plan <path>.md: three.'
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run cat "$plans/_live/WP1.md"
  assert_line -- "- [ ] P2 two <!-- row:ar-6821 -->"
  run cat "$log"
  assert_output --partial "renumber: plan WP1 follows its row agent-runtime:ar-6819 to ar-6821"
  refute_output --partial "could not be rewritten"
}

# ar-11367: both hosts filed a phase of one plan on one id, and a phase that took a row has no brief on it.
@test "two hosts' phases of one plan on one id each keep their own row, a phase's taken row follows, and a line like neither row is said" {
  sync_on b >/dev/null
  mkdir -p "$SANDBOX/bin"
  aq_stub ':'
  local plans="$SANDBOX/home-b/.agent/plans" log="$SANDBOX/home-b/.local/state/notes-sync/sync.log"
  mkdir -p "$plans/_live"
  printf '# front\n\n## Phases\n\n- [ ] P2 two <!-- row:ar-6819 -->\n- [ ] P3 three <!-- row:ar-6819 -->\n' > "$plans/_live/front.md"
  printf '# host\n\n## Phases\n\n- [ ] P1 fix the clock (takes ar-6820) <!-- row:ar-6820 -->\n' > "$plans/_live/host.md"
  printf '# vague\n\n## Phases\n\n- [ ] P1 tidy up <!-- row:ar-6821 -->\n' > "$plans/_live/vague.md"
  # a mac's grep: -Z is --decompress there, so the names it lists come one a line
  { printf '#!/usr/bin/env bash\nfor a in "$@"; do case "$a" in --*) ;; -*Z*) %q "$@" | tr "\\0" "\\n"; exit ;; esac; done\n' "$(command -v grep)"
    printf 'exec %q "$@"\n' "$(command -v grep)"; } > "$SANDBOX/bin/grep"
  chmod +x "$SANDBOX/bin/grep"
  # b's row has a step above its brief; no line outside a's own row is its brief
  add_rows a $BOARD '- [ ] feat(views): c (P3) <!-- id:ar-6819 -->' '  - Phase 3 of the plan /x/.agent/plans/_live/front.md: three.' \
    '- [ ] docs(views): a page <!-- id:ar-6820 -->' '- [ ] docs(views): b page <!-- id:ar-6821 -->'
  add_rows b $BOARD '- [ ] feat(views): b (P2) <!-- id:ar-6819 -->' '  - [ ] a step' '  - Phase 2 of the plan /x/.agent/plans/_live/front.md: two.' \
    '- [ ] fix(host): the clock drifts <!-- id:ar-6820 -->' '- [ ] chore(host): sweep logs <!-- id:ar-6821 -->'
  sync_on a >/dev/null
  PATH="$SANDBOX/bin:$PATH" run sync_on b
  assert_success
  run cat "$plans/_live/front.md"
  assert_line -- "- [ ] P2 two <!-- row:ar-6822 -->"
  assert_line -- "- [ ] P3 three <!-- row:ar-6819 -->"
  run cat "$plans/_live/host.md"
  assert_line -- "- [ ] P1 fix the clock (takes ar-6820) <!-- row:ar-6823 -->"
  run cat "$plans/_live/vague.md"
  assert_line -- "- [ ] P1 tidy up <!-- row:ar-6821 -->"
  run cat "$log"
  assert_output --partial "renumber: plan host follows its row agent-runtime:ar-6820 to ar-6823"
  assert_output --partial "agent-runtime:ar-6821 is now ar-6824, and a phase line of $plans/_live/vague.md names ar-6821 and could be either row's"
}

# ar-11367: the queue could not be read, so the next sync follows the same merge again; the plan the first run moved
# still says this side's row has its line, so the line left as unsure stays.
@test "a renumber followed again moves no line the first run left as unsure" {
  sync_on b >/dev/null
  mkdir -p "$SANDBOX/bin"
  aq_stub 'exit 1'
  local plans="$SANDBOX/home-b/.agent/plans" log="$SANDBOX/home-b/.local/state/notes-sync/sync.log" n
  mkdir -p "$plans/_live"
  printf '# host\n\n## Phases\n\n- [ ] P1 fix the clock <!-- row:ar-6819 -->\n' > "$plans/_live/host.md"
  printf '# other\n\n## Phases\n\n- [ ] P1 fix the wall clock <!-- row:ar-6819 -->\n' > "$plans/_live/other.md"
  add_rows a $BOARD '- [ ] chore: sweep logs <!-- id:ar-6819 -->'
  add_rows b $BOARD '- [ ] fix(host): the clock drifts <!-- id:ar-6819 -->' '  - Phase 1 of the plan /x/.agent/plans/_live/host.md: fix the clock.'
  sync_on a >/dev/null
  for n in 1 2; do
    PATH="$SANDBOX/bin:$PATH" run sync_on b
    assert_success
    run cat "$plans/_live/host.md"
    assert_line -- "- [ ] P1 fix the clock <!-- row:ar-6820 -->"
    run cat "$plans/_live/other.md"
    assert_line -- "- [ ] P1 fix the wall clock <!-- row:ar-6819 -->"
    run grep -c "a phase line of $plans/_live/other.md names ar-6819 and could be either row's" "$log"
    assert_output "$n"
  done
}

# ar-11367: a taken row left on the board keeps its own words above the brief of the phase on it (ar-11151).
@test "a renumbered row a phase took is placed by the brief after its taken line, not one in its own words" {
  sync_on b >/dev/null
  local plans="$SANDBOX/home-b/.agent/plans"
  mkdir -p "$plans/_live"
  printf '# old\n\n## Phases\n\n- [ ] P4 sweep logs <!-- row:ar-6819 -->\n' > "$plans/_live/old.md"
  printf '# host\n\n## Phases\n\n- [ ] P1 fix it <!-- row:ar-6819 -->\n' > "$plans/_live/host.md"
  add_rows a $BOARD '- [ ] chore: sweep logs <!-- id:ar-6819 -->'
  add_rows b $BOARD '- [ ] fix(host): the clock drifts <!-- id:ar-6819 -->' '  - Phase 4 of the plan /x/.agent/plans/_live/old.md: four.' \
    '  - taken by a plan phase, which runs on this row:' '  - Phase 1 of the plan /x/.agent/plans/_live/host.md: fix it.'
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run cat "$plans/_live/host.md"
  assert_line -- "- [ ] P1 fix it <!-- row:ar-6820 -->"
  run cat "$plans/_live/old.md"
  assert_line -- "- [ ] P4 sweep logs <!-- row:ar-6819 -->"
}

# seed <path> <content>: one file both hosts start from, committed on a and pulled on b.
seed() {
  mkdir -p "$(dirname "$SANDBOX/a/$1")" && printf '%b' "$2" > "$SANDBOX/a/$1"
  git -C "$SANDBOX/a" add -A && git -C "$SANDBOX/a" commit -qm seed && git -C "$SANDBOX/a" push -q origin master
  git -C "$SANDBOX/b" pull -q --no-rebase origin master
}

# The rest of what two hosts write in the notes store (ar-6890): each of these stopped razer-laptop's
# sync, or the fleet home's, until a person merged it by hand.
@test "a profile tree's board renumbers a collision as the personal tree's does" {
  local U=lab/bnb/projects/current/unity-core-playground/README.md
  seed "$U" '# ucp\n\n## Tasks\n- [ ] base <!-- id:ucp-100 -->\n'
  printf -- '- [ ] a row <!-- id:ucp-101 -->\n' >> "$SANDBOX/a/$U"
  printf -- '- [ ] b row <!-- id:ucp-101 -->\n' >> "$SANDBOX/b/$U"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$U"
  assert_line "- [ ] a row <!-- id:ucp-101 -->"
  assert_line "- [ ] b row <!-- id:ucp-102 -->"
}

@test "a version sheet merges both hosts' closes and keeps one copy of a row both moved, never renumbered" {
  local V=lab/bnb/projects/current/proj-a/agent/versions/v1.2.0.md
  seed "$V" '# v1.2.0\n\n- [x] old <!-- id:pa-1 -->\n'
  printf -- '- [x] a close <!-- id:pa-2 done:2026-11-30 -->\n- [x] both <!-- id:pa-3 pr:1 -->\n' >> "$SANDBOX/a/$V"
  printf -- '- [x] b close <!-- id:pa-4 done:2026-11-30 -->\n- [x] both <!-- id:pa-3 done:2026-11-30 -->\n' >> "$SANDBOX/b/$V"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$V"
  assert_line --partial "a close <!-- id:pa-2"
  assert_line --partial "b close <!-- id:pa-4"
  [ "$(printf '%s\n' "$output" | grep -c 'id:pa-3')" = 1 ]
  refute_output --partial "pa-5"
}

@test "summary.md keeps this host's AUTO and STATUS blocks and both hosts' edits around them" {
  local S=lab/projects/current/agent-runtime/summary.md
  seed "$S" 'top\n\n<!-- STATUS:START -->\nstatus base\n<!-- STATUS:END -->\n\n<!-- AUTO:START -->\nfeed base\n<!-- AUTO:END -->\n\nnotes\n'
  sed -i 's/feed base/feed a/; s/status base/status a/; s/^top$/top from a/' "$SANDBOX/a/$S"
  sed -i 's/feed base/feed b/; s/status base/status b/; s/^notes$/notes from b/' "$SANDBOX/b/$S"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$S"
  assert_line "feed b"
  assert_line "status b"
  assert_line "top from a"
  assert_line "notes from b"
  refute_output --partial "status a"
}

@test "summary.md takes the other host's first STATUS block when this one has none" {
  local S=lab/projects/current/agent-runtime/summary.md
  seed "$S" 'top\n\n<!-- AUTO:START -->\nfeed base\n<!-- AUTO:END -->\n'
  sed -i 's/^top$/top\n\n<!-- STATUS:START -->\nstatus a\n<!-- STATUS:END -->/' "$SANDBOX/a/$S"
  sed -i 's/feed base/feed b/' "$SANDBOX/b/$S"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$S"
  assert_line "status a"
  assert_line "feed b"
}

@test "a job profile's sheet merges as board" {
  local J=employment/jobs/acme/projects/current/x/README.md
  seed "$J" '# x\n\n## Tasks\n- [ ] base <!-- id:x-1 -->\n'
  printf -- '- [ ] a row <!-- id:x-2 -->\n' >> "$SANDBOX/a/$J"
  printf -- '- [ ] b row <!-- id:x-2 -->\n' >> "$SANDBOX/b/$J"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$J"
  assert_line "- [ ] a row <!-- id:x-2 -->"
  assert_line "- [ ] b row <!-- id:x-3 -->"
}

@test "a generated feed keeps this host's copy whole, also when only the other side's copy is marked" {
  seed lab/projects/board.md '---\nid: board\ntags: [board]\n---\n\n# Board - 2026-11-29\n'
  sed -i 's/2026-11-29/2026-11-30 a/; s/^id: board$/id: board\ngenerated: true/' "$SANDBOX/a/lab/projects/board.md"
  sed -i 's/2026-11-29/2026-11-30 b/' "$SANDBOX/b/lab/projects/board.md"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file lab/projects/board.md
  assert_line "# Board - 2026-11-30 b"
  refute_output --partial "30 a"
}

@test "the continuous log keeps the day each host summarized" {
  local C=journal/summaries/continuous/2026-11.md
  seed "$C" '# Continuous Log: 2026-11\n\n### 2026-11-27\n\n**Focus:**\n- x\n'
  printf '\n### 2026-11-28\n\n**Focus:**\n- from a\n' >> "$SANDBOX/a/$C"
  printf '\n### 2026-11-29\n\n**Focus:**\n- from b\n' >> "$SANDBOX/b/$C"
  sync_on a >/dev/null
  run sync_on b
  assert_success
  run origin_file "$C"
  assert_line "### 2026-11-28"
  assert_line "- from a"
  assert_line "### 2026-11-29"
  assert_line "- from b"
  [ "$(printf '%s\n' "$output" | grep -c '^### 2026-11-27')" = 1 ]
}
