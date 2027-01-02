#!/usr/bin/env bats
# store-sync, a queue item set two ways where neither side requeued or closed it: the list keys landed_by: and sessions: merge
# as a union, a run's move wins the keys an edit of the other copy also set, and a clash left over costs that key or the body alone.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

@test "a running item two hosts each record a landing on keeps both landed_by: pairs and both sessions:, with no lost file, whichever syncs first (ar-10030)" {
  local s
  # ucp-4732: its worker's agent-land on the fleet home and a coordinator's land train on razer-laptop each wrote
  # their own <session>=<pr> pair on the running item, and the coordinator's went to lost (2026-12-18)
  lands() { sed -i "s/^sessions: .*/sessions: ses_1 $2/; s/^---\$/landed_by: $2=o\/r#4016\n---/" "$SANDBOX/$1/queue/running/$3.md"; }
  peer a; run_item a k1; peer b
  lands a w1 k1; lands b c1 k1
  on a --now; run on b --now
  assert_success
  peer c; run_item c k2; peer d
  lands c w1 k2; lands d c1 k2
  on d --now; run on c --now
  assert_success
  for s in k1 k2; do
    run show "$ORIGIN" "queue/running/$s.md"
    assert_line --regexp '^landed_by: (w1=o/r#4016 c1=o/r#4016|c1=o/r#4016 w1=o/r#4016)$'
    assert_line --regexp '^sessions: ses_1 (w1 c1|c1 w1)$'
    refute_output --partial '<<<<<<<'
  done
  for s in b c; do
    [ ! -d "$SANDBOX/$s/.sync/lost" ] || [ -z "$(ls -A "$SANDBOX/$s/.sync/lost")" ] || fail "$s wrote a lost file"
  done
  run grep -hE 'merge-item: queue/running/k[12].md set (sessions: landed_by:|landed_by: sessions:) two ways' "$SANDBOX/b/.sync/sync.log" "$SANDBOX/c/.sync/sync.log"
  assert_success
}

@test "a run's move wins the key an edit of the queued copy also set and keeps its run keys, with no lost file, whichever syncs first (ar-11239)" {
  local i s pair
  # seed <machine> <slug>: a queued item long enough that git pairs its moves.
  seed() {
    mkdir -p "$SANDBOX/$1/queue/queued"
    { printf 'slug: %s\nproject: p\n' "$2"; for i in $(seq 1 20); do printf 'k%s: v%s\n' "$i" "$i"; done; printf -- '---\ntask\n'; } > "$SANDBOX/$1/queue/queued/$2.md"
  }
  # put <machine> <slug> <state> <header lines>: the queued copy in <state> with the lines added before `---`.
  put() {
    local f="$SANDBOX/$1/queue/queued/$2.md"
    mkdir -p "$SANDBOX/$1/queue/$3"
    awk -v add="$4" '$0 == "---" && !d { print add; d = 1 } 1' "$f" > "$SANDBOX/$1/new"
    rm "$f"; mv "$SANDBOX/$1/new" "$SANDBOX/$1/queue/$3/$2.md"
  }
  for pair in "a b" "b a"; do
    set -- $pair
    peer "h$1"; for s in run rev req; do seed "h$1" "$s$1"; done; on "h$1" --now >/dev/null; peer "w$1"
    # canary-bnb-money-thousands (2026-12-22): dispatch started it while its last worker set model: on the queued copy
    put "h$1" "run$1" running 'session: lab:p-6\nhost: razer\nstarted: 2026-12-22T09:25:30Z\nmodel: sonnet\nsessions: s0 s1'
    put "w$1" "run$1" queued 'model: claude-sonnet-5-6\nsteps_read: 3\nsessions: s0 s2'
    # land-kblack0610-dotfiles-private-630 (2026-12-21): moved to review while the queued copy got a hold
    put "h$1" "rev$1" review 'session: lab:p-7\nstarted: 2026-12-21T09:00:00Z\nreview: 2026-12-21T10:00:00Z\nafter: x'
    put "w$1" "rev$1" queued 'after: y'
    # ar-10898 (2026-12-20): one state on both, and only one side holds a session
    put "h$1" "req$1" queued 'session: lab:p-8\nmodel: opus'
    put "w$1" "req$1" queued 'model: sonnet'
    if [ "$1" = a ]; then on "h$1" --now >/dev/null; run on "w$1" --now; else on "w$1" --now >/dev/null; run on "h$1" --now; fi
    assert_success
    run show "$ORIGIN" "queue/running/run$1.md"
    for s in 'session: lab:p-6' 'host: razer' 'started: 2026-12-22T09:25:30Z' 'model: sonnet' 'steps_read: 3'; do assert_line "$s"; done
    refute_line 'model: claude-sonnet-5-6'
    assert_line --regexp '^sessions: s0 (s1 s2|s2 s1)$'
    run show "$ORIGIN" "queue/review/rev$1.md"
    for s in 'session: lab:p-7' 'review: 2026-12-21T10:00:00Z' 'after: x'; do assert_line "$s"; done
    refute_line 'after: y'
    run show "$ORIGIN" "queue/queued/req$1.md"
    assert_line 'session: lab:p-8'
    assert_line 'model: opus'
    refute_line 'model: sonnet'
    [ -z "$(ls -A "$SANDBOX/h$1/.sync/lost" "$SANDBOX/w$1/.sync/lost" 2>/dev/null)" ] || fail "a lost file was written ($pair)"
    run cat "$SANDBOX/h$1/.sync/sync.log" "$SANDBOX/w$1/.sync/sync.log"
    assert_output --regexp "merge-item: queue/running/run$1.md moved (here|there) \(started:\) and edited on the other side; kept the move's model:"
  done
}

@test "a body two hosts edited keeps this side's body and both sides' keys, with the other copy as a lost file (ar-11239)" {
  peer a; run_item a k5; peer b
  sed -i 's/^The body of the item.*/The body as a wrote it./; s/^---$/note: from a\n---/' "$SANDBOX/a/queue/running/k5.md"
  sed -i 's/^The body of the item.*/The body as b wrote it./; s/^---$/pr: o#1\n---/' "$SANDBOX/b/queue/running/k5.md"
  on a --now >/dev/null; run on b --now
  assert_success
  run show "$ORIGIN" queue/running/k5.md
  assert_line 'note: from a'
  assert_line 'pr: o#1'
  assert_line 'The body as b wrote it.'
  refute_output --partial '<<<<<<<'
  run cat "$SANDBOX/b/.sync/lost/"queue__running__k5.md.lost-*
  assert_line 'The body as a wrote it.'
  run grep -c 'k5.md differs on both sides past what merges, in body alone' "$SANDBOX/b/.sync/sync.log"
  assert_output 1
}

@test "two comments appended to one item on two hosts both stay, in time order, with no lost file, from either side; a body edit beside a comment still goes to lost (ar-10911)" {
  local pair
  for pair in "a b" "b a"; do
    set -- $pair
    # ar-12318: a coordinator and the item's session commented 11 s apart on two hosts (2026-12-30)
    peer "c$1$2"; run_item "c$1$2" k9; printf '\n## Comments\n2026-12-30T13:40:44Z s1: first\n' >> "$SANDBOX/c$1$2/queue/running/k9.md"
    on "c$1$2" --now >/dev/null; peer "d$1$2"
    echo '2026-12-30T13:45:14Z s2: from c' >> "$SANDBOX/c$1$2/queue/running/k9.md"
    echo '2026-12-30T13:45:25Z s1: from d' >> "$SANDBOX/d$1$2/queue/running/k9.md"
    if [ "$1" = a ]; then on "c$1$2" --now >/dev/null; run on "d$1$2" --now; else on "d$1$2" --now >/dev/null; run on "c$1$2" --now; fi
    assert_success
    run show "$ORIGIN" queue/running/k9.md
    refute_output --partial '<<<<<<<'
    assert_equal "$(tail -n 3 <<<"$output")" "$(printf '%s\n' '2026-12-30T13:40:44Z s1: first' '2026-12-30T13:45:14Z s2: from c' '2026-12-30T13:45:25Z s1: from d')"
    [ -z "$(ls -A "$SANDBOX/c$1$2/.sync/lost" "$SANDBOX/d$1$2/.sync/lost" 2>/dev/null)" ] || fail "a lost file was written ($pair)"
  done
  # negative control: one side edits the body above the comments, so it is no pure append
  peer m; run_item m k10; printf '\n## Comments\n2026-12-30T13:40:44Z s1: first\n' >> "$SANDBOX/m/queue/running/k10.md"
  on m --now >/dev/null; peer n
  sed -i 's/^The body of the item.*/The body as m wrote it./' "$SANDBOX/m/queue/running/k10.md"
  echo '2026-12-30T13:45:14Z s2: from m' >> "$SANDBOX/m/queue/running/k10.md"
  echo '2026-12-30T13:45:25Z s1: from n' >> "$SANDBOX/n/queue/running/k10.md"
  on m --now >/dev/null; run on n --now
  assert_success
  run cat "$SANDBOX/n/.sync/lost/"queue__running__k10.md.lost-*
  assert_line 'The body as m wrote it.'
}

@test "the first comment on one item from each of two hosts both stay under one heading, with no lost file (ar-12866)" {
  # bk-417: one note sent twice 11 s apart, the item's first comment on each host (2027-01-01)
  peer a; run_item a k11; on a --now >/dev/null; peer b
  printf '\n## Comments\n2027-01-02T06:59:42Z s1: from a\n' >> "$SANDBOX/a/queue/running/k11.md"
  printf '\n## Comments\n2027-01-02T06:59:53Z s2: from b\n' >> "$SANDBOX/b/queue/running/k11.md"
  on a --now >/dev/null; run on b --now
  assert_success
  run show "$ORIGIN" queue/running/k11.md
  refute_output --partial '<<<<<<<'
  assert_equal "$(tail -n 4 <<<"$output")" "$(printf '%s\n' '' '## Comments' '2027-01-02T06:59:42Z s1: from a' '2027-01-02T06:59:53Z s2: from b')"
  [ -z "$(ls -A "$SANDBOX/a/.sync/lost" "$SANDBOX/b/.sync/lost" 2>/dev/null)" ] || fail "a lost file was written"
}

@test "pr: and merged: set two ways both come from one side, so no PR reads as landed at another's commit; a merged: dropped so is a lost file (ar-11239)" {
  local m
  peer a; run_item a k6; run_item a k7; run_item a k8; peer b
  sed -i 's/^---$/pr: o\/r#2\nmerged: sha2\n---/' "$SANDBOX/a/queue/running/k6.md" "$SANDBOX/a/queue/running/k7.md"
  sed -i 's/^---$/pr: o\/r#1\n---/' "$SANDBOX/b/queue/running/k6.md"
  # k7: b's move to review picks its side, and a's merged: still may not sit beside b's pr:
  mkdir -p "$SANDBOX/b/queue/review"
  sed 's/^---$/pr: o\/r#1\nreview: 2026-12-22T10:00:00Z\n---/' "$SANDBOX/b/queue/running/k7.md" > "$SANDBOX/b/queue/review/k7.md"
  rm "$SANDBOX/b/queue/running/k7.md"
  # k8: b's lists hold all a's do, as a second close of p262 did (2026-12-21), so nothing is lost
  sed -i 's/^---$/pr: o\/r#2\nmerged: sha2\n---/' "$SANDBOX/a/queue/running/k8.md"
  sed -i 's/^---$/pr: o\/r#2 o\/s#3\nmerged: sha2 sha3\n---/' "$SANDBOX/b/queue/running/k8.md"
  on a --now >/dev/null; run on b --now
  assert_success
  for m in running/k6 review/k7; do
    run show "$ORIGIN" "queue/$m.md"
    assert_line 'pr: o/r#1'
    refute_line --partial 'merged:'
    run cat "$SANDBOX/b/.sync/lost/queue__${m/\//__}.md.lost-"*
    assert_line 'merged: sha2'
  done
  run show "$ORIGIN" queue/running/k8.md
  assert_line 'pr: o/r#2 o/s#3'
  assert_line 'merged: sha2 sha3'
  run ls "$SANDBOX/b/.sync/lost"
  refute_output --partial k8
}

@test "an open_pr: one host cleared and another pointed at the next PR keeps the next PR, but not one the clearing side landed, with no lost file, whichever syncs first (ar-11511)" {
  local s
  # ar-11381 (2026-12-22): one host recorded #1 as landed, which clears open_pr:, while the other opened #2
  opened() { sed -i "s/^---\$/open_pr: o\/r#1\n---/" "$SANDBOX/$1/queue/running/$2.md"; on "$1" --now >/dev/null; }
  lands() { sed -i 's/^open_pr: .*/open_pr: /; s/^---$/merged: sha1\n---/' "$SANDBOX/$1/queue/running/$2.md"; }
  next() { sed -i 's/^open_pr: .*/open_pr: o\/s#2/' "$SANDBOX/$1/queue/running/$2.md"; }
  peer a; run_item a k9; opened a k9; peer b
  lands a k9; next b k9
  on a --now >/dev/null; run on b --now
  assert_success
  peer c; run_item c k10; opened c k10; peer d
  lands c k10; next d k10
  on d --now >/dev/null; run on c --now
  assert_success
  for s in k9 k10; do
    run show "$ORIGIN" "queue/running/$s.md"
    assert_line 'open_pr: o/s#2'
    assert_line 'merged: sha1'
  done
  run grep -hc 'open_pr: cleared there and set on the other side; kept o/s#2' "$SANDBOX/b/.sync/sync.log"
  assert_output 1
  # k11, k12: the item had no open_pr:, and one host recorded #1 as open while the other landed that same #1
  peer e; run_item e k11; run_item e k12; peer f
  sed -i 's/^---$/open_pr: \npr: o\/r#1\nmerged: sha1\n---/' "$SANDBOX/e/queue/running/k11.md"
  sed -i 's/^---$/open_pr: o\/r#1\n---/' "$SANDBOX/f/queue/running/k11.md" "$SANDBOX/e/queue/running/k12.md"
  sed -i 's/^---$/open_pr: \nlanded_by: w1=o\/r#1\n---/' "$SANDBOX/f/queue/running/k12.md"
  on e --now >/dev/null; run on f --now
  assert_success
  for s in k11 k12; do
    run show "$ORIGIN" "queue/running/$s.md"
    assert_line --regexp '^open_pr: *$'
    refute_line 'open_pr: o/r#1'
  done
  for s in b c f; do
    [ -z "$(ls -A "$SANDBOX/$s/.sync/lost" 2>/dev/null)" ] || fail "$s wrote a lost file"
  done
}
