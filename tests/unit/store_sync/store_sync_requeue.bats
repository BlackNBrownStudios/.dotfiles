#!/usr/bin/env bats
# store-sync, a requeue against a running copy: which copy of an item a merge keeps when one host requeued it and another still holds the run it ended.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# stamped <machine> <queued|running|review> <name> [line]...: item <name>.md on that machine as agent-queue leaves it, its other copies gone.
stamped() {
  local m="$1" st="$2" n="$3"
  shift 3
  rm -f "$SANDBOX/$m"/queue/*/"$n.md"; mkdir -p "$SANDBOX/$m/queue/$st"
  { printf 'slug: %s\nproject: p\nfrom: board:p:%s\nqueued: 2026-12-22T10:19:23Z\n' "$n" "$n"; [ $# -eq 0 ] || printf '%s\n' "$@"
    printf -- '---\nfix(x): a task title long enough to read as one item, so git pairs its moves as renames\nThe body of the item, the same text on both hosts.\n'; } > "$SANDBOX/$m/queue/$st/$n.md"
}

# only_copy <repo> <name>: the one path, open or closed, that holds item <name> at master.
only_copy() { git -C "$1" ls-tree -r --name-only master -- queue | grep "/$2\.md$"; }

# ar-11240: oomd killed its run on hp-victus, razer-laptop requeued it, and hp-victus, which had never synced the item,
# merged its own running copy (no session) over the requeue. Nothing could start or settle it after that.
@test "a requeue later than the other host's start keeps the item queued, with or without a shared base; a start after the requeue stays running (ar-11302)" {
  local req=(requeued:\ 2026-12-22T10:34:31Z first_started:\ 2026-12-22T10:22:07Z lost:\ b oom:\ b)
  peer a; stamped a queued based; stamped a queued restarted; on a --now >/dev/null; peer b
  # No base: each host holds a copy the other never saw. based: both moved on from one synced queued copy.
  stamped a queued fresh "${req[@]}"; stamped b running fresh 'started: 2026-12-22T10:25:43Z'
  stamped a queued based "${req[@]}"; stamped b running based 'started: 2026-12-22T10:25:43Z'
  # Negative controls: started again after the requeue, and an item never requeued.
  stamped a queued restarted "${req[@]}"; stamped b running restarted 'started: 2026-12-22T10:40:00Z' 'session: s'
  stamped a queued plain; stamped b running plain 'started: 2026-12-22T10:25:43Z' 'session: s'
  on a --now >/dev/null
  run on b --now
  assert_success
  local n
  for n in fresh based; do
    run only_copy "$ORIGIN" "$n"
    assert_output "queue/queued/$n.md"
    run show "$ORIGIN" "queue/queued/$n.md"
    assert_line 'oom: b'
    refute_line --partial 'started: 2026-12-22T10:25'
    [ ! -e "$SANDBOX/b/queue/running/$n.md" ]
    grep -q "merge: $n.md was requeued after its run started" "$SANDBOX/b/.sync/sync.log"
  done
  for n in restarted plain; do
    run only_copy "$ORIGIN" "$n"
    assert_output "queue/running/$n.md"
    run show "$ORIGIN" "queue/running/$n.md"
    assert_line 'session: s'
  done
}

@test "the host that requeued keeps its requeue when it is the one that merges the other's running copy (ar-11302)" {
  peer a; peer b
  stamped b running fresh 'started: 2026-12-22T10:25:43Z'
  stamped a queued fresh 'requeued: 2026-12-22T10:34:31Z' 'oom: b'
  on b --now >/dev/null
  run on a --now
  assert_success
  run only_copy "$ORIGIN" fresh
  assert_output 'queue/queued/fresh.md'
  [ -e "$SANDBOX/a/queue/queued/fresh.md" ]
  on b >/dev/null   # a --now with nothing to write pulls nothing
  [ ! -e "$SANDBOX/b/queue/running/fresh.md" ]
  [ -e "$SANDBOX/b/queue/queued/fresh.md" ]
}

@test "a kept requeue carries what the ended run recorded, and saves a body it cannot merge under lost/ (ar-11302)" {
  local req=(requeued:\ 2026-12-22T10:34:31Z first_started:\ 2026-12-22T10:25:43Z oom:\ b) n
  peer a; stamped a queued based; on a --now >/dev/null; peer b
  for n in fresh based; do
    stamped a queued "$n" "${req[@]}"
    stamped b running "$n" 'started: 2026-12-22T10:25:43Z' 'session: s' 'window: w' 'host: b' 'lane_run: l' 'sessions: s' 'open_pr: o/r#7'
    printf '\n## Comments\n- keep the old flag\n' >> "$SANDBOX/b/queue/running/$n.md"
  done
  stamped a queued clash "${req[@]}"; echo 'from a' >> "$SANDBOX/a/queue/queued/clash.md"
  stamped b running clash 'started: 2026-12-22T10:25:43Z'; echo 'from b' >> "$SANDBOX/b/queue/running/clash.md"
  on a --now >/dev/null
  run on b --now
  assert_success
  for n in fresh based; do
    run only_copy "$ORIGIN" "$n"
    assert_output "queue/queued/$n.md"
    run show "$ORIGIN" "queue/queued/$n.md"
    assert_line 'requeued: 2026-12-22T10:34:31Z'
    assert_line 'oom: b'
    assert_line 'open_pr: o/r#7'
    assert_line 'sessions: s'
    assert_line -- '- keep the old flag'
    refute_line --regexp '^(session|window|started|host|lane_run):'
    assert_equal "$(grep -c '^slug: ' <<<"$output")" 1
  done
  run show "$ORIGIN" queue/queued/clash.md
  assert_line 'from a'
  refute_line 'from b'
  grep -qx 'from b' "$SANDBOX"/b/.sync/lost/queue__queued__clash.md.lost-*
}

# Each side's copy has grown past half, so git pairs neither move as a rename and the merge is clean; paired, the two
# moves off review conflict and wait for a person (store-sync, move_winner).
@test "a run resumed from review stays running over a requeue of the item in review (ar-11302)" {
  peer a; stamped a review back 'started: 2026-12-22T10:25:43Z' 'review: 2026-12-22T10:30:00Z'; on a --now >/dev/null; peer b
  stamped a queued back 'requeued: 2026-12-22T10:34:31Z'
  stamped b running back 'started: 2026-12-22T10:25:43Z' 'review: 2026-12-22T10:30:00Z' 'session: s'
  printf 'the note %s of the requeue on a\n' {1..20} >> "$SANDBOX/a/queue/queued/back.md"
  printf 'step %s the resumed run wrote on b\n' {1..20} >> "$SANDBOX/b/queue/running/back.md"
  on a --now >/dev/null
  run on b --now
  assert_success
  run only_copy "$ORIGIN" back
  assert_output 'queue/running/back.md'
  run show "$ORIGIN" queue/running/back.md
  assert_line 'session: s'
}

# ar-12226: the workstation reopened the closed item for its session, which kept the started: of before the close, and
# razer-laptop promoted its row again, so the merge conflicted on every sync and dispatch held every start for 9 minutes.
@test "a closed item one host reopened to run and another to queued stays with its run, whichever host merges, and keeps both sides' edits (ar-13548)" {
  local run=(started:\ 2026-12-22T10:25:43Z session:\ s) m day=done/2026-12-22 n
  peer a
  for n in first second; do stamped a "$day" "$n" "${run[@]}" 'status: cancelled' 'finished: 2026-12-22T10:30:00Z'; done
  on a --now >/dev/null; peer b
  rm "$SANDBOX"/{a,b}/queue/"$day"/{first,second}.md
  # Each host holds the run of one item and the queued copy of the other.
  stamped a queued first 'requeued: 2026-12-22T10:34:31Z' 'tags: asked'; stamped b running first "${run[@]}" 'open_pr: o/r#7'
  stamped b queued second 'requeued: 2026-12-22T10:34:31Z' 'tags: asked'; stamped a review second "${run[@]}" 'open_pr: o/r#7'
  on a --now >/dev/null
  run on b --now
  assert_success
  for m in first:running second:review; do
    n="${m%:*}"
    run only_copy "$ORIGIN" "$n"
    assert_output "queue/${m#*:}/$n.md"
    run show "$ORIGIN" "queue/${m#*:}/$n.md"
    assert_line 'session: s'
    assert_line 'open_pr: o/r#7'
    assert_line 'tags: asked'
    refute_line --partial 'status:'
  done
}
