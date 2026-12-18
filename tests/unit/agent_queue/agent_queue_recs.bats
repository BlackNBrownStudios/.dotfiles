#!/usr/bin/env bats
# `agent-queue store recs` (fleet crate, queue/recs.rs) reads item files into the records of a listing in place of
# item_recs' awk (ar-7704 P2). Each listing below must print the bytes that awk printed, kept in
# tests/fixtures/agent_queue_recs, over one frozen copy of a queue: the shapes the awk handled
# (a header with a second colon, a Comments block, phase lines and a Blocked heading in the body, a done file with no
# slug, an empty one) and the three listing modes.

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  sandbox_split_tool agent-queue
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"
  export AGENT_QUEUE_DIR="$HOME/.agent/queue" AGENT_QUEUE_START=0
  unset AGENT_STORE_DIR AGENT_STORE_HOOK
  d="$AGENT_QUEUE_DIR/done"
  mkdir -p "$AGENT_QUEUE_DIR"/{queued,running,review} "$d"/2026-12-{05,06,07,08,09,10,11}
  printf 'slug: plain\nproject: game\nfinished: 2026-12-05T10:00:00Z\nstatus: ok\nweight: 3\nweight: 9\ntags: #a #b\n---\nfix the menu\nsecond line\n' \
    > "$d/2026-12-05/20261205-100000-plain.md"
  printf 'slug: colon\nfinished: 2026-12-06T10:00:00Z\nstatus: ok\npr: owner/repo#12\nwhy:   x: y: z\nafter: plain\n---\nTask: with colons\n' \
    > "$d/2026-12-06/20261206-100000-colon.md"
  printf 'slug: notes\nfinished: 2026-12-07T10:00:00Z\nstatus: ok\nphases: 1,2\n---\nPhase 2 of the plan /p/a.md: build\nthen\nPhases 3 and 4 of the plan /p/a.md: more\n## Blocked on x\nbody\n## Unblocked\ntail\n\n## Comments\n2026-12-07T09:00:00Z me: a note\n2026-12-07T09:30:00Z you: another\n' \
    > "$d/2026-12-07/20261207-100000-notes.md"
  printf 'finished: 2026-12-08T10:00:00Z\nstatus: ok\n---\nno slug but done\n' > "$d/2026-12-08/20261208-100000-noslug.md"
  : > "$d/2026-12-09/20261209-100000-empty.md"
  printf 'slug: nobody\nfinished: 2026-12-10T10:00:00Z\nstatus: ok\n' > "$d/2026-12-10/20261210-100000-nobody.md"
  printf 'slug: last\nfinished: 2026-12-11T10:00:00Z\nstatus: ok\n---\nno newline at the end' > "$d/2026-12-11/20261211-100000-last.md"
  printf 'slug: one\nproject: game\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-12-05T10:00:00Z\n---\nan active one\n' \
    > "$AGENT_QUEUE_DIR/queued/20261205-100000-one.md"
}

# golden <name> <list args> -> the listing's output, each done path read as @D@, is the file the retired awk printed
golden() {
  local name="$1"; shift
  run agent-queue list "$@"
  assert_success
  assert_output "$(sed "s#@D@#$d#g" "$REPO_ROOT/tests/fixtures/agent_queue_recs/$name.json")"
}

@test "a full done listing is the awk's bytes" {
  golden full --json --state done --since 3650d
  run jq -rs 'map(.slug) | sort | join(" ")' <<<"$output"
  # the empty file and the one with no slug list with an empty slug
  assert_output '  colon last nobody notes plain'
}

@test "a brief done listing is the awk's bytes, its phase lines and last Blocked heading kept" {
  golden brief --json --brief --state done --since 3650d
  run jq -r 'select(.slug == "notes") | .task' <<<"$output"
  assert_output $'Phase 2 of the plan /p/a.md: build\nPhases 3 and 4 of the plan /p/a.md: more\n## Unblocked'
}

@test "a keys done listing is the awk's bytes" {
  golden keys --json --keys slug,tags,weight,after --state done --since 3650d
}

@test "an active item lists with the done ones" {
  run agent-queue list --json --state all --since 3650d
  assert_success
  run jq -rs 'map(select(.state == "queued") | .slug) | join(" ")' <<<"$output"
  assert_output 'one'
}

@test "store recs: a record per file, the comments split, the header row on stdout with --recs-to" {
  recs="$SANDBOX/recs"
  run agent-queue store recs --dir "$AGENT_QUEUE_DIR" --keys "" --brief "" --recs-to "$recs" --headerless-log "$SANDBOX/hl" --now T \
    <<<"$d/2026-12-07/20261207-100000-notes.md"
  assert_success
  assert_output "$d/2026-12-07/20261207-100000-notes.md"$'\x1f0\x1fnotes\x1f2026-12-07T10:00:00Z\x1fok\x1f\x1f\x1f\x1f\x1f1,2\x1f\x1f'
  run cat "$recs"
  assert_output --partial $'\x1f2026-12-07T09:00:00Z me: a note\n2026-12-07T09:30:00Z you: another\x1fslug\x1fnotes\x1f'
  refute_output --partial '## Comments'
}

@test "store recs: a file with no slug outside done is named on stderr, logged once and left out" {
  f="$AGENT_QUEUE_DIR/queued/bare.md"
  printf 'project: x\n---\nbody\n' > "$f"
  for _ in 1 2; do
    run --separate-stderr agent-queue store recs --dir "$AGENT_QUEUE_DIR" --keys "" --brief "" --recs-to "" \
      --headerless-log "$SANDBOX/hl" --now T <<<"$f"
    assert_success
    assert_output ''
    [[ "$stderr" == "agent-queue: skipping $f: no slug header (not listed; see $SANDBOX/hl)" ]]
  done
  run cat "$SANDBOX/hl"
  assert_output "T"$'\t'"$f"$'\t'"no slug header"
}
