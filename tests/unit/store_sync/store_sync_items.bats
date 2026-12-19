#!/usr/bin/env bats
# store-sync, queue items and recovery: item close and move merges, lessons, asks, a lost HEAD and the dispatch kick.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 57 (estimated by test share of the old store_sync.bats; tests/shard.sh reads it until main's table lists this file)

load 'common'

# queue_item <machine>: a queued item $ITEM (x) long enough that git pairs each move of it as a
# rename, on origin.
queue_item() {
  local q="$SANDBOX/$1/queue/queued" i
  mkdir -p "$q"
  { printf -- '---\nslug: %s\n' "${ITEM:-x}"; for i in $(seq 1 20); do printf 'k%s: v%s\n' "$i" "$i"; done; printf -- '---\ntask\n'; } > "$q/${ITEM:-x}.md"
  on "$1" --now >/dev/null
}

# move_item <machine> <dir under queue/> <line>: what agent-queue move does to $ITEM, plus one frontmatter line.
move_item() {
  mkdir -p "$SANDBOX/$1/queue/$2"
  sed "s/^k20: v20$/k20: v20\n$3/" "$SANDBOX/$1/queue/queued/${ITEM:-x}.md" > "$SANDBOX/$1/queue/$2/${ITEM:-x}.md"
  rm "$SANDBOX/$1/queue/queued/${ITEM:-x}.md"
}

# kept_close_lines <slug> <state> -> how many chain record lines (the notes stub's calls.log) close <slug>
# as a store-sync merge that dropped its <state> copy writes it.
kept_close_lines() { grep -c -- "--action item-moved .*--item $1 .*--to done --why $2 -> done (ok): store-sync kept the close over this stale copy" "$NOTES_FIXTURE/calls.log"; }

# real_item <machine> <dir under queue/> <slug> [line] -- an item as agent-queue writes it (header, `---`,
# task), long enough that git pairs its moves as renames, with one more header line; its old copies go.
real_item() {
  local i
  rm -f "$SANDBOX/$1"/queue/*/"$3.md"
  mkdir -p "$SANDBOX/$1/queue/$2"
  { printf 'slug: %s\nproject: p\n' "$3"; for i in $(seq 1 20); do printf 'k%s: v%s\n' "$i" "$i"; done
    [ -z "${4:-}" ] || printf '%s\n' "$4"; printf -- '---\ntask\n'; } > "$SANDBOX/$1/queue/$2/$3.md"
}

# running_item <machine>: a running item r on origin, its header as agent-queue writes it (no leading ---).
running_item() {
  mkdir -p "$SANDBOX/$1/queue/running"
  printf 'slug: r\nhost: b\npartial: yes\nopen_pr: o#1\n---\ntask\n' > "$SANDBOX/$1/queue/running/r.md"
  on "$1" --now >/dev/null
}

# set_key <machine> <key> <value>: agent-queue's fm_set on item r, a new key just above the ---.
set_key() {
  local f="$SANDBOX/$1/queue/running/r.md"
  awk -v k="$2" -v v="$3" '!d && $0 == "---" {if (!s) print k ": " v; d = 1; print; next}
    !d && index($0, k ":") == 1 {print k ": " v; s = 1; next} {print}' "$f" > "$f.t" && mv "$f.t" "$f"
}

# run_item <machine> <slug>: a running item with a run header, as a worker's start writes it. The body
# is load-bearing: it keeps a requeued copy above git's 50% rename similarity, so the driver sees one item.
run_item() {
  mkdir -p "$SANDBOX/$1/queue/running"
  { printf 'slug: %s\nproject: p\nagent: ocfree\nqueued: 2026-11-23T21:19:07Z\nowner: agent\n' "$2"
    printf 'session: lab:w-29\naccount: ocfree\norigin: run\nmodel: beam\nhost: b\nstarted: 2026-11-23T21:38:06Z\n'
    printf 'sessions: ses_1\nlane_run: caff\n---\nfix(x): a task title long enough to read as one item\n'
    printf 'The body of the item, so a requeue that drops the run header is still the same file to git rename detection.\n'; } > "$SANDBOX/$1/queue/running/$2.md"
  on "$1" --now >/dev/null
}

# requeue_item <machine> <slug>: what agent-queue move <slug> queued does after a run, plus the route reset.
requeue_item() {
  local f="$SANDBOX/$1/queue/running/$2.md"
  mkdir -p "$SANDBOX/$1/queue/queued"
  sed -e '/^\(session\|origin\|host\|started\|lane_run\): /d' -e 's/^agent: .*/agent: claude/' \
    -e 's/^model: .*/model: /' -e 's/^---$/routed: \nrequeued: 2026-11-23T21:40:16Z\n---/' "$f" > "$SANDBOX/$1/queue/queued/$2.md"
  rm "$f"
}

# route_item <machine> <slug>: the other machine records the route and a PR on the running item.
route_item() {
  sed -i 's/^---$/routed: ocfree\npr: o#5\n---/' "$SANDBOX/$1/queue/running/$2.md"
}

# queued_item <machine> <slug>: a queued item as agent-queue writes it. The body is load-bearing: it
# keeps each moved copy above git's 50% rename similarity, so both moves read as one item.
queued_item() {
  mkdir -p "$SANDBOX/$1/queue/queued"
  { printf 'slug: %s\nproject: p\nagent: claude\nqueued: 2026-11-23T23:48:41Z\nowner: agent\naccount: agy\nmodel: \n' "$2"
    printf 'sessions: agy_1\nrequeued: 2026-11-23T23:50:01Z\n---\nfix(x): a task title long enough to read as one item\n'
    printf 'The body of the item, so a move that adds a run header is still the same file to git rename detection.\n'; } > "$SANDBOX/$1/queue/queued/$2.md"
  on "$1" --now >/dev/null
}

# start_item <machine> <slug>: the dispatcher's running move, with its own started:.
start_item() {
  mkdir -p "$SANDBOX/$1/queue/running"
  sed -e 's/^account: .*/account: claude-b/' -e 's/^model: .*/model: sonnet/' \
    -e 's/^---$/host: b\nstarted: 2026-11-24T02:05:23Z\nlane_run: ab29\n---/' \
    "$SANDBOX/$1/queue/queued/$2.md" > "$SANDBOX/$1/queue/running/$2.md"
  rm "$SANDBOX/$1/queue/queued/$2.md"
}

# close_queued <machine> <slug>: a worker's session closing the item from a queued copy the running move never reached.
close_queued() {
  mkdir -p "$SANDBOX/$1/queue/done/2026-11-23"
  sed 's/^---$/pr: o#7\nstarted: 2026-11-24T02:05:49Z\nstatus: ok\nfinished: 2026-11-24T02:05:52Z\n---/' \
    "$SANDBOX/$1/queue/queued/$2.md" > "$SANDBOX/$1/queue/done/2026-11-23/$2.md"
  rm "$SANDBOX/$1/queue/queued/$2.md"
}

# close_run <machine> <slug> <finished> [<extra header line>]: agent-queue closing a running item ok.
close_run() {
  mkdir -p "$SANDBOX/$1/queue/done/2026-11-26"
  sed "s/^---\$/pr: o#9\nmerged: abc123\n${4:+$4\\n}status: ok\nfinished: $3\n---/" \
    "$SANDBOX/$1/queue/running/$2.md" > "$SANDBOX/$1/queue/done/2026-11-26/$2.md"
  rm "$SANDBOX/$1/queue/running/$2.md"
}

# ovr <machine> <rows...>: the settings overrides on that machine, one key|value|from|until|by a row.
ovr() { local m="$1"; shift; mkdir -p "$SANDBOX/$m/settings"; printf '%s\n' "$@" > "$SANDBOX/$m/settings/overrides"; }

# lose_head_tree <machine>: what a crash did to the fleet home (ar-3439): HEAD stays, its loose tree is gone.
lose_head_tree() {
  local t
  t=$(git -C "$SANDBOX/$1" rev-parse 'HEAD^{tree}')
  rm "$SANDBOX/$1/.git/objects/${t:0:2}/${t:2}"
  run git -C "$SANDBOX/$1" ls-tree HEAD
  assert_failure
}

# empty_object <machine> <oid>: a reboot mid-commit leaves the object's file at zero bytes (ar-4193).
empty_object() {
  mkdir -p "$SANDBOX/$1/.git/objects/${2:0:2}"
  rm -f "$SANDBOX/$1/.git/objects/${2:0:2}/${2:2}"
  : > "$SANDBOX/$1/.git/objects/${2:0:2}/${2:2}"
}

@test "two closes that are both failed, or both ok, on one item keep this side's and the other as a lost file (ar-4471)" {
  peer a; peer b
  close_item a failed
  close_item b failed
  on a --now
  run on b --now
  assert_success
  assert_output --partial COMPLETE
  run show "$ORIGIN" queue/done/2026-11-20/x.md
  assert_line 'note: closed on b'
  refute_output --partial '<<<<<<<'
  run cat "$SANDBOX/b/.sync/lost/"queue__done__2026-11-20__x.md.lost-*
  assert_line 'note: closed on a'
  run grep -c 'merge-item: queue/done/2026-11-20/x.md differs on both sides' "$SANDBOX/b/.sync/sync.log"
  assert_output 1
  # store-sync-age reads the lost file as red, and green once it is settled and deleted
  run "$REPO_ROOT/.local/bin/store-sync-age" "$SANDBOX/b/.sync/sync.log"
  assert_failure 1
  assert_output --regexp '^store sync lost a side: 1 item copy'
  rm "$SANDBOX/b/.sync/lost/"*
  run "$REPO_ROOT/.local/bin/store-sync-age" "$SANDBOX/b/.sync/sync.log"
  assert_success
}

@test "a close cancelled on one machine and failed by a stale reaper on another keeps the cancel (ar-3439)" {
  peer a; peer b
  close_item a cancelled
  close_item b failed
  on a --now
  run on b --now
  assert_success
  run show "$ORIGIN" queue/done/2026-11-20/x.md
  assert_line 'status: cancelled'
  refute_line 'status: failed'
}

# two_closes <status on a> <status on b> <machine that syncs first> <the other> <status kept>: both
# machines close x from one base with different statuses; the higher of ok > cancelled > failed wins
# whole, the merge logs which, and no lost file is left (ar-3439).
two_closes() {
  peer a; peer b
  close_item a "$1"
  close_item b "$2"
  on "$3" --now
  run on "$4" --now
  assert_success
  assert_output --partial COMPLETE
  run show "$ORIGIN" queue/done/2026-11-20/x.md
  assert_line "status: $5"
  refute_line "status: $([ "$5" = "$1" ] && echo "$2" || echo "$1")"
  run ls -A "$SANDBOX/$4/.sync/lost"
  refute_output --partial x.md
  # Logged by each driver run: the in-memory merge-tree pass and the real merge.
  run grep -q "merge-item: queue/done/2026-11-20/x.md closed .*; kept the $5 close whole" "$SANDBOX/$4/.sync/sync.log"
  assert_success
  run "$REPO_ROOT/.local/bin/store-sync-age" "$SANDBOX/$4/.sync/sync.log"
  assert_success
}

@test "a close ok on one machine and cancelled from a stale copy on another keeps the ok when the ok syncs first (ar-3439)" {
  two_closes ok cancelled a b ok
}

@test "a close ok on one machine and cancelled from a stale copy on another keeps the ok when the cancel syncs first (ar-3439)" {
  two_closes ok cancelled b a ok
}

@test "a close ok on one machine and failed by a stale reaper on another keeps the ok when the failed syncs first (ar-3439)" {
  two_closes ok failed b a ok
}

@test "a close cancelled on one machine and failed by a stale reaper on another keeps the cancel when the failed syncs first (ar-3439)" {
  two_closes cancelled failed b a cancelled
}

@test "a re-close of an item already closed ok is not ranked: the side that changed status: keeps it beside the other's edit (ar-3439)" {
  peer a
  close_item a ok
  on a --now >/dev/null
  peer b
  sed -i -e 's/^status: ok$/status: cancelled/' -e 's/^note: .*/note: cancelled on a/' "$SANDBOX/a/queue/done/2026-11-20/x.md"
  sed -i 's/^note: .*/note: edited on b/' "$SANDBOX/b/queue/done/2026-11-20/x.md"
  on a --now
  run on b --now
  assert_success
  run show "$ORIGIN" queue/done/2026-11-20/x.md
  assert_line 'status: cancelled'
  assert_line 'note: cancelled on a'
  run ls -A "$SANDBOX/b/.sync/lost"
  refute_output --partial x.md
}

@test "an item a worker closed while another machine moved it to running keeps the close, whichever syncs first (ar-3439)" {
  peer a; queue_item a; peer b
  move_item a done/2026-11-21 'status: ok'
  move_item b running 'host: a'
  on b --now
  run on a --now
  assert_success
  assert_output --partial COMPLETE
  run show "$ORIGIN" queue/done/2026-11-21/x.md
  assert_line 'status: ok'
  refute_output --partial '<<<<<<<'
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/queued queue/running
  assert_output ''
  assert_equal "$(git -C "$ORIGIN" log -1 --format=%s master)" "$(git -C "$SANDBOX/a" log -1 --format=%s)"
  assert_equal "$(git -C "$ORIGIN" rev-list --parents -1 master | wc -w)" 3
  [ -z "$(git -C "$SANDBOX/a" status --porcelain)" ]
  # the other order: the close pushed first, the running move merges over it
  ITEM=y
  peer c; queue_item c; peer d
  move_item c done/2026-11-21 'status: ok'
  move_item d running 'host: c'
  on c --now
  run on d --now
  assert_success
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/queued queue/running
  assert_output ''
  run show "$ORIGIN" queue/done/2026-11-21/y.md
  assert_line 'status: ok'
  assert_equal "$(cat "$SANDBOX/d/queue/done/2026-11-21/y.md")" "$(show "$ORIGIN" queue/done/2026-11-21/y.md)"
  [ ! -e "$SANDBOX/d/queue/running/y.md" ]
}

# razer-laptop closed after-deploy-3792-ce29a78-dotfiles at 19:53 and the fleet home's reap requeued its
# stale copy at 19:55; the merge kept the close, but the record held the requeue, so drift counted it (ar-6542).
@test "a merge that keeps a close over a stale open copy writes that close to the chain record, whichever syncs first (ar-6542)" {
  peer a; real_item a queued x; on a --now >/dev/null; peer b
  real_item a done/2026-11-21 x 'status: ok'
  real_item b running x 'host: a'
  on b --now >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run on a --now
  assert_success
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/queued queue/running
  assert_output ''
  run kept_close_lines x running
  assert_output 1
  # the other order: the close pushed first, the merge that drops the running copy is the open side's
  peer c; real_item c queued y; on c --now >/dev/null; peer d
  real_item c done/2026-11-21 y 'status: ok'
  real_item d running y 'host: c'
  on c --now >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run on d --now
  assert_success
  run kept_close_lines y running
  assert_output 1
  # a short item git pairs as no rename goes through drop_twins, and writes its close the same way
  peer e
  mkdir -p "$SANDBOX/e/queue/running"
  printf -- 'slug: s\nhost: e\n---\nt\n' > "$SANDBOX/e/queue/running/s.md"
  on e --now >/dev/null
  peer f
  # Each side rewrites most of the short file as it moves it out of running/: a close here, a requeue there.
  mkdir -p "$SANDBOX/e/queue/done/2026-11-21" "$SANDBOX/f/queue/queued"
  printf -- 'slug: s\nstatus: ok\nfinished: 2026-11-21T01:00:00Z\nhost: e\n---\nt\n' > "$SANDBOX/e/queue/done/2026-11-21/s.md"
  printf -- 'slug: s\nrequeued: 2026-11-21T01:02:00Z\nnote: reaped\n---\nt\n' > "$SANDBOX/f/queue/queued/s.md"
  rm "$SANDBOX/e/queue/running/s.md" "$SANDBOX/f/queue/running/s.md"
  on f --now >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run on e --now
  assert_success
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/queued
  refute_output --partial 's.md'
  run kept_close_lines s queued
  assert_output 1
  # Negative control: a sync whose merge drops no open copy writes no close.
  printf -- 'slug: o\n---\nt\n' > "$SANDBOX/f/queue/queued/o.md"
  on f --now >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  echo '{"n":"e"}' >> "$SANDBOX/e/queue/events.jsonl"
  run on e --now
  assert_success
  run grep -c -- '--action item-moved' "$NOTES_FIXTURE/calls.log"
  assert_output 0
}

# razer-laptop 2026-11-23 18:05: an item closed between the pass's commit and its fetch went into the
# pre-merge commit as a bare delete of its queued path, and the merge stopped on a modify/delete (ar-5087).
@test "an item moved while the fetch runs goes into the pre-merge commit at both paths, so the merge keeps the close (ar-5087)" {
  peer a; queue_item a
  # Negative control: a tracked item of the same name, edited in the same window, is not a moved one.
  mkdir -p "$SANDBOX/a/queue/done/2026-11-20"; printf -- '---\nslug: x\n---\nold\n' > "$SANDBOX/a/queue/done/2026-11-20/x.md"
  on a --now >/dev/null; peer b
  sed -i 's/^k5: v5$/k5: b/' "$SANDBOX/b/queue/queued/x.md"
  on b --now >/dev/null
  # The move lands while a's fetch runs: after its own commit, before the merge looks at the tree.
  cat > "$SANDBOX/upload-pack-mid-move" <<EOF
#!/usr/bin/env bash
q="$SANDBOX/a/queue"
[ ! -e "\$q/queued/x.md" ] || { mkdir -p "\$q/done/2026-11-21"; sed 's/^k20: v20\$/k20: v20\nstatus: ok/' "\$q/queued/x.md" > "\$q/done/2026-11-21/x.md"; rm "\$q/queued/x.md"; }
echo edited >> "\$q/done/2026-11-20/x.md"
# staged, as a commit that failed partway leaves it: the index tracks it, HEAD does not
git -C "$SANDBOX/a" add -- queue/done/2026-11-21/x.md
exec git-upload-pack "\$@"
EOF
  chmod +x "$SANDBOX/upload-pack-mid-move"
  # git runs uploadpack through the shell, and the sandbox path has a space in it.
  git -C "$SANDBOX/a" config remote.origin.uploadpack "$(printf %q "$SANDBOX/upload-pack-mid-move")"
  # A local write, so --now fetches: a clean tree at origin's head exits before the fetch.
  echo '{"n":"a"}' >> "$SANDBOX/a/queue/events.jsonl"
  run on a --now
  assert_success
  refute_output --partial CONFLICT
  # The move came mid-fetch (the pass's own commit did not hold it), and the pre-merge commit holds both paths.
  run git -C "$SANDBOX/a" log --format=%s --name-status --no-renames --grep='local edits before merging origin' master
  assert_line --regexp '^D	queue/queued/x.md$'
  assert_line --regexp '^A	queue/done/2026-11-21/x.md$'
  refute_line --partial 'queue/done/2026-11-20/x.md'
  run show "$ORIGIN" queue/done/2026-11-21/x.md
  assert_line 'status: ok'
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/queued
  assert_output ''
}

@test "a short item closed on one machine and moved open on another keeps only the close, though git saw no rename (ar-4262)" {
  peer a
  mkdir -p "$SANDBOX/a/queue/queued"
  printf -- '---\nslug: s\n---\nt\n' > "$SANDBOX/a/queue/queued/s.md"
  on a --now >/dev/null
  peer b
  # Each side rewrites most of the short file as it moves it, so neither move reads as a rename.
  mkdir -p "$SANDBOX/a/queue/done/2026-11-21" "$SANDBOX/b/queue/running"
  printf -- '---\nslug: s\nstatus: ok\nfinished: 2026-11-21T01:00:00Z\nhost: a\nsession: s1\n---\nt\n' > "$SANDBOX/a/queue/done/2026-11-21/s.md"
  printf -- '---\nslug: s\nstarted: 2026-11-21T00:59:00Z\nhost: a\nsession: s1\nwindow: w\n---\nt\n' > "$SANDBOX/b/queue/running/s.md"
  rm "$SANDBOX/a/queue/queued/s.md" "$SANDBOX/b/queue/queued/s.md"
  on b --now >/dev/null
  run on a --now
  assert_success
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/queued queue/running queue/done
  assert_output 'queue/done/2026-11-21/s.md'
  [ ! -e "$SANDBOX/a/queue/running/s.md" ]
  assert_equal "$(git -C "$ORIGIN" rev-list --parents -1 master | wc -w)" 3
  # Negative control: an open item done/ does not hold is left alone by the same merge.
  printf -- '---\nslug: o\n---\nt\n' > "$SANDBOX/b/queue/running/o.md"
  on b --now >/dev/null
  printf -- '---\nslug: p\n---\nt\n' > "$SANDBOX/a/queue/queued/p.md"
  run on a --now
  assert_success
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/running
  assert_output 'queue/running/o.md'
}

@test "a close beside another move of one item still conflicts" {
  ITEM=y
  peer c; queue_item c; peer d
  move_item c done/2026-11-21 'status: ok'
  move_item d running 'host: c'
  echo 'state: c' > "$SANDBOX/c/queue/item.md"
  echo 'state: d' > "$SANDBOX/d/queue/item.md"
  on c --now
  run on d --now
  assert_failure
  assert_output --partial 'queue/item.md'
  [ -e "$SANDBOX/d/queue/running/y.md" ]
}

@test "two machines setting different keys on one item's adjacent header lines both keep theirs (ar-3439)" {
  peer a; running_item a; peer b
  # the fleet home records a merged partial PR while the worker's session moves on to its next PR
  set_key a pr o#1; set_key a merged abc
  set_key b open_pr o#2; set_key b branch br@1
  on a --now
  run on b --now
  assert_success
  assert_output --partial COMPLETE
  run show "$ORIGIN" queue/running/r.md
  assert_line 'open_pr: o#2'
  assert_line 'branch: br@1'
  assert_line 'pr: o#1'
  assert_line 'merged: abc'
  assert_line 'task'
  refute_output --partial '<<<<<<<'
}

@test "one key set two ways on one item, or a repeated key, keeps this side's whole and the other as a lost file (ar-4471)" {
  peer a; running_item a; peer b
  set_key a open_pr o#2; set_key a pr o#1
  set_key b open_pr o#3
  on a --now
  run on b --now
  assert_success
  run show "$ORIGIN" queue/running/r.md
  assert_line 'open_pr: o#3'
  refute_line 'pr: o#1'
  run cat "$SANDBOX/b/.sync/lost/"queue__running__r.md.lost-*
  assert_line 'open_pr: o#2'
  assert_line 'pr: o#1'
  peer c; peer d
  # each side adds its own key at one spot; only the repeat on c's side stops the key merge
  sed -i 's/^---$/note: c\nnote: c\n---/' "$SANDBOX/c/queue/running/r.md"
  set_key d branch br@2
  on c --now
  run on d --now
  assert_success
  run show "$ORIGIN" queue/running/r.md
  assert_line 'branch: br@2'
  refute_line 'note: c'
  run cat "$SANDBOX/d/.sync/lost/"queue__running__r.md.lost-*
  assert_line 'note: c'
}

@test "a peer's new running item stays in running/ when the other side requeued the only running item: no directory-rename move (ar-4898)" {
  peer a; run_item a q1; peer b
  run_item a q3
  requeue_item b q1
  git -C "$SANDBOX/b" add queue && git -C "$SANDBOX/b" commit -qm 'requeue q1'
  git -C "$SANDBOX/b" fetch -q origin
  # NEGATIVE CONTROL: git's default (conflict) stops the merge on q3's location, and true moves q3 into queued/ beside q1
  run git -C "$SANDBOX/b" -c merge.directoryRenames=conflict merge-tree --write-tree --name-only HEAD origin/master
  assert_failure
  assert_output --partial 'CONFLICT (file location): queue/running/q3.md'
  run git -C "$SANDBOX/b" -c merge.directoryRenames=true merge-tree --write-tree --name-only HEAD origin/master
  run git -C "$SANDBOX/b" ls-tree -r --name-only "${lines[0]}"
  assert_line 'queue/queued/q3.md'
  run on b --now
  assert_success
  run show "$ORIGIN" queue/running/q3.md
  assert_success
  run show "$ORIGIN" queue/queued/q3.md
  assert_failure
  run show "$ORIGIN" queue/queued/q1.md
  assert_success
}

@test "a key set two ways on an item one side requeued takes the requeue's value and keeps the other side's other keys, whichever syncs first (ar-3439)" {
  local s
  # razer-laptop requeued ar-3010 while the fleet home set routed: on its run (2026-11-23)
  # Each pair settles before the next starts: a requeue of the only running item reads to git as a
  # running/ -> queued/ directory rename, which would move another pair's new running item with it.
  peer a; run_item a q1; peer b
  route_item a q1; requeue_item b q1
  on a --now; run on b --now
  assert_success
  peer c; run_item c q2; peer d
  route_item d q2; requeue_item c q2
  on c --now; run on d --now
  assert_success
  for s in q1 q2; do
    run show "$ORIGIN" "queue/queued/$s.md"
    assert_line 'routed: '
    assert_line 'requeued: 2026-11-23T21:40:16Z'
    assert_line 'agent: claude'
    assert_line 'pr: o#5'
    assert_line 'sessions: ses_1'
    refute_line --partial 'started:'
    refute_line --partial 'host:'
    refute_output --partial '<<<<<<<'
    run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/running
    assert_output ''
  done
  [ ! -d "$SANDBOX/b/.sync/lost" ] || [ -z "$(ls -A "$SANDBOX/b/.sync/lost")" ]
  [ ! -d "$SANDBOX/d/.sync/lost" ] || [ -z "$(ls -A "$SANDBOX/d/.sync/lost")" ]
  # negative control: the same clash with no requeue on either side still keeps a lost copy
  peer e; run_item e q3; peer f
  route_item e q3; sed -i 's/^---$/routed: \n---/' "$SANDBOX/f/queue/running/q3.md"
  on e --now; run on f --now
  assert_success
  run cat "$SANDBOX/f/.sync/lost/"queue__running__q3.md.lost-*
  assert_line 'routed: ocfree'
}

@test "a close and a running move that set one key two ways keep the close and write no lost file, whichever syncs first (ar-3439)" {
  local s
  # razer-laptop's session closed ar-4219 while the fleet home's running move set its own started: (2026-11-23)
  peer a; queued_item a c1; peer b
  close_queued a c1; start_item b c1
  on b --now; run on a --now
  assert_success
  peer c; queued_item c c2; peer d
  close_queued c c2; start_item d c2
  on c --now; run on d --now
  assert_success
  for s in c1 c2; do
    run show "$ORIGIN" "queue/done/2026-11-23/$s.md"
    assert_line 'status: ok'
    assert_line 'started: 2026-11-24T02:05:49Z'
    refute_output --partial '<<<<<<<'
  done
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/queued queue/running
  assert_output ''
  [ ! -d "$SANDBOX/a/.sync/lost" ] || [ -z "$(ls -A "$SANDBOX/a/.sync/lost")" ]
  [ ! -d "$SANDBOX/d/.sync/lost" ] || [ -z "$(ls -A "$SANDBOX/d/.sync/lost")" ]
  # a requeue still outranks a close: a stale reaper's failed close beside a requeue writes no lost file
  peer e; run_item e c3; peer f
  route_item e c3; requeue_item f c3
  mkdir -p "$SANDBOX/e/queue/done/2026-11-23"
  sed 's/^---$/status: failed\nfinished: 2026-11-24T02:06:00Z\n---/' "$SANDBOX/e/queue/running/c3.md" > "$SANDBOX/e/queue/done/2026-11-23/c3.md"
  rm "$SANDBOX/e/queue/running/c3.md"
  on f --now; run on e --now
  assert_success
  [ ! -d "$SANDBOX/e/.sync/lost" ] || [ -z "$(ls -A "$SANDBOX/e/.sync/lost")" ]
}

@test "two ok closes of one item keep the earlier close's value for every key set two ways, with no lost file, whichever syncs first (ar-3439)" {
  local s
  # hc-1128 closed ok on razer-laptop and the fleet home 43 seconds apart (2026-11-26); ucp-4472 closed ok on both
  # 6 minutes apart, each with its own landed_by:, and the lost copy tripped store-sync-fresh (2026-12-08)
  peer a; run_item a k1; peer b
  close_run a k1 2026-11-27T01:54:41Z 'landed_by: s1=o#9'; close_run b k1 2026-11-27T01:55:24Z 'landed_by: s2=o#9'
  on a --now; run on b --now
  assert_success
  peer c; run_item c k2; peer d
  close_run c k2 2026-11-27T01:54:41Z 'landed_by: s1=o#9'; close_run d k2 2026-11-27T01:55:24Z 'landed_by: s2=o#9'
  on d --now; run on c --now
  assert_success
  for s in k1 k2; do
    run show "$ORIGIN" "queue/done/2026-11-26/$s.md"
    assert_line 'status: ok'
    assert_line 'landed_by: s1=o#9'
    refute_line 'landed_by: s2=o#9'
    assert_line 'finished: 2026-11-27T01:54:41Z'
    refute_line 'finished: 2026-11-27T01:55:24Z'
    refute_output --partial '<<<<<<<'
  done
  for s in b c; do
    [ ! -d "$SANDBOX/$s/.sync/lost" ] || [ -z "$(ls -A "$SANDBOX/$s/.sync/lost")" ] || fail "$s wrote a lost file"
  done
  # negative control: two open edits that set one key two ways, no close, still keep a lost copy
  peer e; run_item e k3; peer f
  sed -i 's/^---$/note: set on e\n---/' "$SANDBOX/e/queue/running/k3.md"
  sed -i 's/^---$/note: set on f\n---/' "$SANDBOX/f/queue/running/k3.md"
  on e --now; run on f --now
  assert_success
  run cat "$SANDBOX/f/.sync/lost/"queue__running__k3.md.lost-*
  assert_line 'note: set on e'
  # two closes in one second name no earlier close, so each host would keep its own: they conflict instead
  peer g; run_item g k4; peer h
  close_run g k4 2026-11-27T01:54:41Z 'landed_by: s1=o#9'; close_run h k4 2026-11-27T01:54:41Z 'landed_by: s2=o#9'
  on g --now; run on h --now
  assert_success
  run cat "$SANDBOX/h/.sync/lost/"queue__done__2026-11-26__k4.md.lost-*
  assert_line 'landed_by: s1=o#9'
}

@test "one open item moved to one state on two hosts takes every key set two ways from the later move stamp, with no lost file, from either side (ar-9190)" {
  # move_to <machine> <slug> <state> <header lines>: agent-queue's move off queued/, the lines added before `---`.
  move_to() { mkdir -p "$SANDBOX/$1/queue/$3"; awk -v add="$4" '$0 == "---" && !d { print add; d = 1 } 1' "$SANDBOX/$1/queue/queued/$2.md" > "$SANDBOX/$1/queue/$3/$2.md"; rm "$SANDBOX/$1/queue/queued/$2.md"; }
  local pair
  for pair in "a b" "b a"; do
    set -- $pair
    # ar-9053 moved to review on two hosts 80 s apart: review:, note: and end_reason: set two ways
    peer "r$1$2"; real_item "r$1$2" queued "v$1$2"; real_item "r$1$2" queued "u$1$2"; on "r$1$2" --now >/dev/null; peer "q$1$2"
    move_to "r$1$2" "v$1$2" review 'review: 2026-12-11T09:00:00Z\nnote: land try 1 of 2\nend_reason: returned'
    move_to "q$1$2" "v$1$2" review 'review: 2026-12-11T09:01:20Z\nnote: session ended with PR open\nend_reason: stopped\npr: o#1'
    # bnb-168 started twice: started:, window: and account: set two ways
    move_to "r$1$2" "u$1$2" running 'started: 2026-12-12T10:21:24Z\nwindow: @459\naccount: bnb'
    move_to "q$1$2" "u$1$2" running 'started: 2026-12-12T10:17:53Z\nwindow: @12\naccount: main\nlane_run: 2c2f'
    if [ "$1" = a ]; then on "r$1$2" --now >/dev/null; run on "q$1$2" --now; else on "q$1$2" --now >/dev/null; run on "r$1$2" --now; fi
    assert_success
    run show "$ORIGIN" "queue/review/v$1$2.md"
    assert_line 'review: 2026-12-11T09:01:20Z'
    assert_line 'note: session ended with PR open'
    assert_line 'end_reason: stopped'
    assert_line 'pr: o#1'
    refute_line 'note: land try 1 of 2'
    run show "$ORIGIN" "queue/running/u$1$2.md"
    assert_line 'started: 2026-12-12T10:21:24Z'
    assert_line 'window: @459'
    assert_line 'account: bnb'
    assert_line 'lane_run: 2c2f'
    refute_line 'window: @12'
    refute_output --partial '<<<<<<<'
    [ -z "$(ls -A "$SANDBOX/r$1$2/.sync/lost" "$SANDBOX/q$1$2/.sync/lost" 2>/dev/null)" ] || fail "a lost file was written ($pair)"
  done
}

@test "two requeues of one item take every key set two ways from the later requeued: stamp, with no lost file, from either side; one stamp on both still goes to lost (ar-3439)" {
  local pair
  # requeue_at <machine> <slug> <stamp> <header lines>: requeue_item with its own stamp and the lines it adds.
  requeue_at() { requeue_item "$1" "$2"; sed -i "s/^requeued: .*/requeued: $3\n$4/" "$SANDBOX/$1/queue/queued/$2.md"; }
  for pair in "a b" "b a"; do
    set -- $pair
    # p59 went back to the queue for a PR conflict on one host and for an OOM kill on hp-victus 163 s later (2026-12-13)
    peer "x$1$2"; run_item "x$1$2" "p$1$2"; peer "y$1$2"
    requeue_at "x$1$2" "p$1$2" 2026-12-13T15:17:54Z 'note: PR in conflict'
    requeue_at "y$1$2" "p$1$2" 2026-12-13T15:20:37Z 'note: oom-killed on hp-victus\nlost: hp-victus ses_1'
    if [ "$1" = a ]; then on "x$1$2" --now >/dev/null; run on "y$1$2" --now; else on "y$1$2" --now >/dev/null; run on "x$1$2" --now; fi
    assert_success
    run show "$ORIGIN" "queue/queued/p$1$2.md"
    assert_line 'requeued: 2026-12-13T15:20:37Z'
    assert_line 'note: oom-killed on hp-victus'
    assert_line 'lost: hp-victus ses_1'
    assert_line 'sessions: ses_1'
    refute_line 'note: PR in conflict'
    refute_output --partial '<<<<<<<'
    [ -z "$(ls -A "$SANDBOX/x$1$2/.sync/lost" "$SANDBOX/y$1$2/.sync/lost" 2>/dev/null)" ] || fail "a lost file was written ($pair)"
  done
  # negative control: two requeues with one stamp have no later side, so the other is lost
  peer m; run_item m p3; peer n
  requeue_at m p3 2026-12-13T15:17:54Z 'note: PR in conflict'
  requeue_at n p3 2026-12-13T15:17:54Z 'note: oom-killed on hp-victus'
  on m --now >/dev/null
  run on n --now
  assert_success
  run cat "$SANDBOX/n/.sync/lost/"queue__queued__p3.md.lost-*
  assert_line 'note: PR in conflict'
}

@test "an ask answered on one host and cancelled on the other keeps the answer whole, from either side; a cancel of an ask already answered still goes to lost (ar-3439)" {
  local pair
  for pair in "a b" "b a"; do
    set -- $pair
    # JQ4maq: the judge answered it and it was delivered while the asking session closed its copy (2026-12-12)
    peer "h$1$2"; peer "k$1$2"
    ask "h$1$2" pending 'answer: ' 'judged_at: 2026-12-12T01:50:30-0800'
    on "h$1$2" >/dev/null; on "k$1$2" >/dev/null
    ask "h$1$2" answered 'answer: investigate' 'judged_at: 2026-12-12T01:50:30-0800' 'delivery: done'
    ask "k$1$2" cancelled 'answer: ' 'judged_at: 2026-12-12T01:50:30-0800' 'closed_reason: nothing left'
    if [ "$1" = a ]; then on "h$1$2" >/dev/null; run on "k$1$2"; else on "k$1$2" >/dev/null; run on "h$1$2"; fi
    assert_success
    run show "$ORIGIN" asks/p/A1.md
    assert_line 'status: answered'
    assert_line 'answer: investigate'
    assert_line 'delivery: done'
    refute_line 'closed_reason: nothing left'
    [ -z "$(ls -A "$SANDBOX/h$1$2/.sync/lost" "$SANDBOX/k$1$2/.sync/lost" 2>/dev/null)" ] || fail "a lost file was written ($pair)"
  done
  # negative control: an ask already answered, re-answered here and cancelled there, is a real clash
  peer m; peer n
  ask m answered 'answer: close'; on m >/dev/null; on n >/dev/null
  ask m answered 'answer: ship'
  ask n cancelled 'answer: '
  on m >/dev/null
  run on n
  assert_success
  run show "$ORIGIN" asks/p/A1.md
  assert_line 'status: cancelled'
  run ls "$SANDBOX/n/.sync/lost"
  assert_output --partial 'asks__p__A1.md.lost-'
}

@test "two judge passes of one ask in one status merge key by key, the later judged_at winning, with no lost file, from either side; two answers still go to lost (ar-9190)" {
  local pair
  for pair in "a b" "b a"; do
    set -- $pair
    # OKgGJu: answered by the judge on two hosts 84 s apart; only the later pass was delivered
    peer "e$1$2"; peer "l$1$2"
    ask "e$1$2" pending 'answer: ' 'resume: ' 'judge_reason: ' 'judged_at: '
    on "e$1$2" >/dev/null; on "l$1$2" >/dev/null
    ask "e$1$2" answered 'answer: close' 'resume: run: agent-ask reopen' 'judge_reason: thin liquidity' 'judged_at: 2026-12-09T17:14:46-0800'
    ask "l$1$2" answered 'answer: close' 'resume: ' 'judge_reason: no premium' 'judged_at: 2026-12-09T17:16:10-0800' 'delivery: done'
    if [ "$1" = a ]; then on "e$1$2" >/dev/null; run on "l$1$2"; else on "l$1$2" >/dev/null; run on "e$1$2"; fi
    assert_success
    run show "$ORIGIN" asks/p/A1.md
    assert_line 'status: answered'
    assert_line 'answer: close'
    assert_line 'resume: run: agent-ask reopen'
    assert_line 'judge_reason: no premium'
    assert_line 'judged_at: 2026-12-09T17:16:10-0800'
    assert_line 'delivery: done'
    refute_line 'judge_reason: thin liquidity'
    [ -z "$(ls -A "$SANDBOX/e$1$2/.sync/lost" "$SANDBOX/l$1$2/.sync/lost" 2>/dev/null)" ] || fail "a lost file was written ($pair)"
  done
  # negative control: two passes that answer differently are a real disagreement, so the other side is lost
  peer m; peer n
  ask m pending 'answer: ' 'judged_at: '; on m >/dev/null; on n >/dev/null
  ask m answered 'answer: close' 'judged_at: 2026-12-09T17:14:46-0800'
  ask n answered 'answer: ship' 'judged_at: 2026-12-09T17:16:10-0800'
  on m >/dev/null
  run on n
  assert_success
  run show "$ORIGIN" asks/p/A1.md
  assert_line 'answer: ship'
  run ls "$SANDBOX/n/.sync/lost"
  assert_output --partial 'asks__p__A1.md.lost-'
}

@test "two hosts appending a lesson to one project's file both keep their bullet, and the store keeps syncing (ar-6684)" {
  peer a; peer b
  for f in lessons/p.md lessons/_archive/p-evidence.md; do
    echo '- **2026-11-29** from a' >> "$SANDBOX/a/$f"
    echo '- **2026-11-29** from b' >> "$SANDBOX/b/$f"
  done
  on a
  run on b
  assert_success
  [ ! -f "$SANDBOX/b/.sync/conflict" ] || fail "b recorded a merge conflict"
  for f in lessons/p.md lessons/_archive/p-evidence.md; do
    run show "$ORIGIN" "$f"
    assert_line '- **2026-11-01** base'
    assert_line '- **2026-11-29** from a'
    assert_line '- **2026-11-29** from b'
    refute_output --partial '<<<<<<<'
  done
  run cat "$SANDBOX/b/.git/info/attributes"
  assert_line 'lessons/**/*.md merge=lesson'
}

@test "a lesson one host moved out stays out when another appended beside it, from either side (ar-6684)" {
  # Union would keep the moved bullet, which the appending host's side still held beside its append.
  for pair in "a b" "b a"; do
    set -- $pair
    peer "m$1$2"; peer "n$1$2"
    on "m$1$2" >/dev/null; on "n$1$2" >/dev/null
    mover="$SANDBOX/m$1$2"; appender="$SANDBOX/n$1$2"
    printf '# P Lessons\n\n<!-- archived 2026-11-29 by lessons supersede: replaced by: x -->\n' > "$mover/lessons/p.md"
    echo '- **2026-11-29** appended' >> "$appender/lessons/p.md"
    # the one that syncs second is this side's merge: both directions are tried
    if [ "$1" = a ]; then on "m$1$2" >/dev/null; run on "n$1$2"; else on "n$1$2" >/dev/null; run on "m$1$2"; fi
    assert_success
    run show "$ORIGIN" lessons/p.md
    assert_line '- **2026-11-29** appended'
    assert_line '<!-- archived 2026-11-29 by lessons supersede: replaced by: x -->'
    refute_line '- **2026-11-01** base'
    refute_output --partial '<<<<<<<'
  done
}

@test "two hosts ticking plan phases with their own proof and appending Results keep each phase once at its furthest tick and both lines, from either side (ar-7188)" {
  for pair in "a b" "b a"; do
    set -- $pair
    peer "p$1$2"; peer "q$1$2"
    f="plans/_live/$1$2.md"
    mkdir -p "$SANDBOX/p$1$2/plans/_live"
    printf '# plan\n\n## Phases\n- [ ] P1 one\n- [ ] P2 two\n- [-] P3 three: started\n\n## Results\n- P0: seed\n' > "$SANDBOX/p$1$2/$f"
    on "p$1$2" >/dev/null; on "q$1$2" >/dev/null
    p="$SANDBOX/p$1$2/$f" q="$SANDBOX/q$1$2/$f"
    # p ticks P1 with its proof and P3 done; q starts P1, ticks P2 and P3 with other proof; each appends a Results line.
    sed -i -e 's/^- \[ \] P1 one$/- [x] P1 one (#11)/' -e 's/^- \[-\] P3 three: started$/- [x] P3 three (#13)/' "$p"
    sed -i -e 's/^- \[ \] P1 one$/- [-] P1 one: running/' -e 's/^- \[ \] P2 two$/- [x] P2 two (#12)/' \
      -e 's/^- \[-\] P3 three: started$/- [x] P3 three (#13, live)/' "$q"
    echo '- P1: from p' >> "$p"; echo '- P2: from q' >> "$q"
    if [ "$1" = a ]; then on "p$1$2" >/dev/null; run on "q$1$2"; else on "q$1$2" >/dev/null; run on "p$1$2"; fi
    assert_success
    run show "$ORIGIN" "$f"
    refute_output --partial '<<<<<<<'
    assert_line '- [x] P1 one (#11)'
    assert_line '- [x] P2 two (#12)'
    assert_line '- [x] P3 three (#13, live)'
    assert_equal "$(grep -c 'P1 one' <<<"$output")" 1
    assert_equal "$(grep -c 'P3 three' <<<"$output")" 1
    assert_line '- P0: seed'
    assert_line '- P1: from p'
    assert_line '- P2: from q'
  done
  run cat "$SANDBOX/qab/.git/info/attributes"
  assert_line 'plans/**/*.md merge=plan'
}

@test "an item one host ran to done while another moved it to running settles to the done copy whole, though git paired only the running move (ar-7188)" {
  for pair in "a b" "b a"; do
    set -- $pair
    ITEM="x$1$2"
    peer "r$1$2"; queue_item "r$1$2"; peer "d$1$2"
    move_item "r$1$2" running 'host: r'
    # The close rewrites most of the item, so git reads it as a delete beside an add: a rename/delete.
    mkdir -p "$SANDBOX/d$1$2/queue/done/2026-11-30"
    printf -- '---\nslug: %s\nstatus: ok\nfinished: 2026-11-30T21:15:00Z\n---\ntask\n' "$ITEM" > "$SANDBOX/d$1$2/queue/done/2026-11-30/$ITEM.md"
    rm "$SANDBOX/d$1$2/queue/queued/$ITEM.md"
    if [ "$1" = a ]; then on "r$1$2" --now >/dev/null; run on "d$1$2" --now; else on "d$1$2" --now >/dev/null; run on "r$1$2" --now; fi
    assert_success
    run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/queued queue/running queue/done
    assert_line "queue/done/2026-11-30/$ITEM.md"
    refute_line "queue/running/$ITEM.md"
    refute_line "queue/queued/$ITEM.md"
    run show "$ORIGIN" "queue/done/2026-11-30/$ITEM.md"
    assert_line 'status: ok'
    refute_line 'host: r'
  done
  # Negative control: a real delete beside a running move has no copy to settle to, and still conflicts.
  ITEM=z
  peer g; queue_item g; peer h
  move_item g running 'host: g'
  rm "$SANDBOX/h/queue/queued/z.md"
  on g --now >/dev/null
  run on h --now
  assert_failure
  assert_output --partial 'queue/running/z.md'
  # Negative control: a requeue (running back to queued) beside a close is a decision, not a settle.
  ITEM=y
  peer k; queue_item k; move_item k running 'host: k'; on k --now >/dev/null; peer m
  mkdir -p "$SANDBOX/k/queue/queued" "$SANDBOX/m/queue/done/2026-11-30"
  mv "$SANDBOX/k/queue/running/y.md" "$SANDBOX/k/queue/queued/y.md"
  printf -- '---\nslug: y\nstatus: ok\n---\ntask\n' > "$SANDBOX/m/queue/done/2026-11-30/y.md"
  rm "$SANDBOX/m/queue/running/y.md"
  on k --now >/dev/null
  run on m --now
  assert_failure
  assert_output --partial 'y.md'
}

@test "an item the holder moved to running while its worker moved it to review settles to the review copy whole, beside a close in the same merge, from either side (ar-3439)" {
  for pair in "a b" "b a"; do
    set -- $pair
    peer "h$1$2"
    ITEM="v$1$2"; queue_item "h$1$2"
    ITEM="c$1$2"; queue_item "h$1$2"
    peer "w$1$2"
    # The holder's dispatch moves both items to running; the worker's sessions hand one to review and close the other.
    ITEM="v$1$2"; move_item "h$1$2" running 'host: w'
    ITEM="c$1$2"; move_item "h$1$2" running 'host: w'
    ITEM="v$1$2"; move_item "w$1$2" review 'pr: o#5'
    mkdir -p "$SANDBOX/w$1$2/queue/done/2026-12-09"
    printf -- '---\nslug: c%s\nstatus: ok\nfinished: 2026-12-09T17:06:56Z\n---\ntask\n' "$1$2" > "$SANDBOX/w$1$2/queue/done/2026-12-09/c$1$2.md"
    rm "$SANDBOX/w$1$2/queue/queued/c$1$2.md"
    if [ "$1" = a ]; then on "h$1$2" --now >/dev/null; run on "w$1$2" --now; else on "w$1$2" --now >/dev/null; run on "h$1$2" --now; fi
    assert_success
    run git -C "$ORIGIN" ls-tree -r --name-only master -- queue
    assert_line "queue/review/v$1$2.md"
    refute_line "queue/running/v$1$2.md"
    refute_line "queue/queued/v$1$2.md"
    assert_line "queue/done/2026-12-09/c$1$2.md"
    refute_line "queue/running/c$1$2.md"
    run show "$ORIGIN" "queue/review/v$1$2.md"
    assert_line 'pr: o#5'
  done
  # Review against a close from a queued base: the close wins whole.
  ITEM=t
  peer e; queue_item e; peer f
  move_item e review 'pr: o#6'
  mkdir -p "$SANDBOX/f/queue/done/2026-12-09"
  printf -- '---\nslug: t\nstatus: ok\n---\ntask\n' > "$SANDBOX/f/queue/done/2026-12-09/t.md"
  rm "$SANDBOX/f/queue/queued/t.md"
  on e --now >/dev/null
  run on f --now
  assert_success
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue
  assert_line "queue/done/2026-12-09/t.md"
  refute_line "queue/review/t.md"
}

@test "an item dispatch moved to running while its worker moved it to review keeps dispatch's session keys on the review copy, from either side; a key set two ways keeps review whole (ar-9075)" {
  # item <machine> <slug>: a queued item in agent-queue's shape, header lines then `---`, long enough that git pairs each move.
  item() {
    local i
    mkdir -p "$SANDBOX/$1/queue/queued"
    { printf 'slug: %s\nproject: p\n' "$2"; for i in $(seq 1 20); do printf 'k%s: v%s\n' "$i" "$i"; done; printf -- '---\ntask\n'; } > "$SANDBOX/$1/queue/queued/$2.md"
    on "$1" --now >/dev/null
  }
  # to <machine> <slug> <state> <header lines>: agent-queue's move, the lines added before `---`.
  to() { mkdir -p "$SANDBOX/$1/queue/$3"; awk -v add="$4" '$0 == "---" && !d { print add; d = 1 } 1' "$SANDBOX/$1/queue/queued/$2.md" > "$SANDBOX/$1/queue/$3/$2.md"; rm "$SANDBOX/$1/queue/queued/$2.md"; }
  for pair in "a b" "b a"; do
    set -- $pair
    peer "h$1$2"; item "h$1$2" "s$1$2"; peer "w$1$2"
    to "h$1$2" "s$1$2" running 'session: lab:w-1\nsessions: u1\nstarted: 2026-12-12T04:32:53Z'
    to "w$1$2" "s$1$2" review 'pr: o#5415\nreview: 2026-12-12T04:33:56Z'
    if [ "$1" = a ]; then on "h$1$2" --now >/dev/null; run on "w$1$2" --now; else on "w$1$2" --now >/dev/null; run on "h$1$2" --now; fi
    assert_success
    run git -C "$ORIGIN" ls-tree -r --name-only master -- queue
    assert_line "queue/review/s$1$2.md"
    refute_line "queue/running/s$1$2.md"
    run show "$ORIGIN" "queue/review/s$1$2.md"
    assert_line 'pr: o#5415'
    assert_line 'session: lab:w-1'
    assert_line 'sessions: u1'
    [ -z "$(ls -A "$SANDBOX/h$1$2/.sync/lost" "$SANDBOX/w$1$2/.sync/lost" 2>/dev/null)" ]
  done
  # Negative control: both moves set model two ways, so the review copy stands whole and the running one goes to lost/.
  peer k; item k t; peer m
  to k t running 'session: lab:m-1\nmodel: b'
  to m t review 'pr: o#7\nmodel: c'
  on k --now >/dev/null
  run on m --now
  assert_success
  run show "$ORIGIN" queue/review/t.md
  assert_line 'pr: o#7'
  refute_line 'session: lab:m-1'
  run ls "$SANDBOX/m/.sync/lost"
  assert_output --partial 'queue__review__t.md.lost-'
}

@test "the plan driver pairs a phase by its P<n> token or a word-bounded prefix, keeps a replaced phase gone and an added paragraph's blank line, and refuses a binary side (ar-7188)" {
  cd "$SANDBOX"
  plan() { printf -- "$1" > b; printf -- "$2" > o; printf -- "$3" > t; run "$BIN" merge-plan b o t plans/x.md; assert_success; run cat o; }
  # Ours replaced P2 with P4 while theirs ticked P1: P2 stays gone, P4 stays.
  plan '- [ ] P1 one\n- [ ] P2 two words\n' '- [ ] P1 one\n- [ ] P4 x\n' '- [x] P1 one (#1)\n- [ ] P2 two words\n'
  assert_output "$(printf -- '- [x] P1 one (#1)\n- [ ] P4 x')"
  # Uneven phase counts, a rewritten tail on both sides: one P3 line, the dropped P4 goes.
  plan '- [-] P3 three: started\n- [ ] P4 x\n' '- [x] P3 three (#13)\n- [ ] P4 x\n' '- [x] P3 three (#13, live)\n'
  assert_output '- [x] P3 three (#13, live)'
  # P1 never pairs with P10.
  plan '- [ ] P1 a\n- [ ] P10 b\n' '- [x] P1 a (#1)\n- [ ] P10 b\n- [ ] P11 c\n' '- [ ] P1 a\n- [x] P10 b (#10)\n'
  assert_output "$(printf -- '- [x] P1 a (#1)\n- [x] P10 b (#10)\n- [ ] P11 c')"
  # A phase with no P<n> pairs by prefix: the tick wins over the start.
  plan '- [ ] fix(x): do it\n' '- [x] fix(x): do it (#5)\n' '- [-] fix(x): do it: running\n'
  assert_output '- [x] fix(x): do it (#5)'
  plan '## Results\n- P0\n' '## Results\n- P0\n- P1: mine\n' '## Results\n- P0\n- P5: a\n\n  detail\n'
  assert_output "$(printf -- '## Results\n- P0\n- P1: mine\n- P5: a\n\n  detail')"
  # Negative control: a binary side settles nothing.
  printf 'a\0b' > b; printf 'a\0c' > o; printf 'a\0d' > t
  run "$BIN" merge-plan b o t plans/x.md
  assert_failure
}

@test "a phase one host reworded shorter keeps the rewording when the other ticked it or the phase beside it, from either side, and a CRLF plan settles (ar-7188 validate)" {
  cd "$SANDBOX"
  plan() { printf -- "$1" > b; printf -- "$2" > o; printf -- "$3" > t; run "$BIN" merge-plan b o t plans/x.md; assert_success; run cat o; }
  base='- [ ] P1 the long original description\n- [ ] P2 two\n'
  # The validator's repro: a tick tie on P1 once took the longer line, the base text.
  plan "$base" '- [ ] P1 short\n- [ ] P2 two\n' '- [ ] P1 the long original description\n- [x] P2 two (#2)\n'
  assert_output "$(printf -- '- [ ] P1 short\n- [x] P2 two (#2)')"
  plan "$base" '- [ ] P1 the long original description\n- [x] P2 two (#2)\n' '- [ ] P1 short\n- [ ] P2 two\n'
  assert_output "$(printf -- '- [ ] P1 short\n- [x] P2 two (#2)')"
  # One side ticked P1 with its text unchanged: the tick and the rewording both stay.
  plan "$base" '- [ ] P1 short\n- [ ] P2 two\n' '- [x] P1 the long original description\n- [ ] P2 two\n'
  assert_output "$(printf -- '- [x] P1 short\n- [ ] P2 two')"
  plan "$base" '- [x] P1 the long original description\n- [ ] P2 two\n' '- [ ] P1 short\n- [ ] P2 two\n'
  assert_output "$(printf -- '- [x] P1 short\n- [ ] P2 two')"
  # Both changed the text: the furthest tick's line, its proof, wins as before.
  plan "$base" '- [ ] P1 short\n- [ ] P2 two\n' '- [x] P1 the long original description (#1)\n- [ ] P2 two\n'
  assert_output "$(printf -- '- [x] P1 the long original description (#1)\n- [ ] P2 two')"
  # A CRLF plan: the separator line ends in CR and still closes the hunk.
  plan '- [ ] P1 a\r\n- [ ] P2 b\r\n' '- [x] P1 a (#1)\r\n- [ ] P2 b\r\n' '- [ ] P1 a\r\n- [x] P2 b (#2)\r\n'
  assert_output "$(printf -- '- [x] P1 a (#1)\r\n- [x] P2 b (#2)\r')"
  # A CRLF phase with no P<n> still pairs by prefix, and a CRLF rewording keeps its CR.
  plan '- [ ] fix x\r\n' '- [x] fix x (#5)\r\n' '- [-] fix x: running\r\n'
  assert_output "$(printf -- '- [x] fix x (#5)\r')"
  plan '- [ ] P1 long words\r\n' '- [ ] P1 short\r\n' '- [x] P1 long words\r\n'
  assert_output "$(printf -- '- [x] P1 short\r')"
}

@test "settings overrides merge by row: both hosts' sets land, an ended row stays ended, and the lock stays local (settings-page P1)" {
  peer a; peer b
  ovr a 'pace.A|1|100||hand' 'pace.W|9|200|900|hand'
  : > "$SANDBOX/a/settings/overrides.lock"
  on a >/dev/null; on b >/dev/null
  # a raises A and ends the window; b sets B and opens one of its own: each added a line at the end
  ovr a 'pace.A|2|300||hand'
  ovr b 'pace.A|1|100||hand' 'pace.W|9|200|900|hand' 'pace.B|7|400||agent-web' 'pace.W|5|1000|1100|hand'
  on a >/dev/null
  run on b
  assert_success
  [ ! -f "$SANDBOX/b/.sync/conflict" ] || fail "b recorded a merge conflict"
  run show "$ORIGIN" settings/overrides
  assert_output 'pace.A|2|300||hand
pace.B|7|400||agent-web
pace.W|5|1000|1100|hand'
  run cat "$SANDBOX/b/.git/info/attributes"
  assert_line 'settings/overrides merge=overrides'
  run git -C "$SANDBOX/a" ls-files settings
  assert_output 'settings/overrides'
}

@test "an ask one host settled wins whole over a judge pass on its pending copy, from either side (ar-6756)" {
  for pair in "a b" "b a"; do
    set -- $pair
    peer "s$1$2"; peer "j$1$2"
    ask "s$1$2" pending 'delivery: none' 'judge: human'
    on "s$1$2" >/dev/null; on "j$1$2" >/dev/null
    # Both sides rewrite delivery:, so the text merge cannot take them apart.
    ask "s$1$2" answered 'answer: close' 'delivery: done' 'judge: human'
    ask "j$1$2" pending 'delivery: tried' 'judge: take-recommend' 'judge_rule: ship_deploy'
    if [ "$1" = a ]; then on "s$1$2" >/dev/null; run on "j$1$2"; else on "j$1$2" >/dev/null; run on "s$1$2"; fi
    assert_success
    [ ! -f "$SANDBOX/j$1$2/.sync/conflict" ] && [ ! -f "$SANDBOX/s$1$2/.sync/conflict" ] || fail "a merge conflict was recorded ($pair)"
    run show "$ORIGIN" asks/p/A1.md
    assert_line 'status: answered'
    assert_line 'answer: close'
    assert_line 'delivery: done'
    refute_line 'judge: take-recommend'
    refute_output --partial '<<<<<<<'
  done
  run cat "$SANDBOX/sab/.git/info/attributes"
  assert_line 'asks/*/*.md merge=ask'
}

@test "two settles of one ask that clash keep this side, file the other as lost, and the store goes on syncing (ar-6756)" {
  peer a; peer b
  ask a pending; on a >/dev/null; on b >/dev/null
  ask a answered 'answer: close'
  ask b answered 'answer: ship'
  on a >/dev/null
  run on b
  assert_success
  [ ! -f "$SANDBOX/b/.sync/conflict" ] || fail "b recorded a merge conflict"
  run show "$ORIGIN" asks/p/A1.md
  assert_line 'answer: ship'
  run ls "$SANDBOX/b/.sync/lost"
  assert_output --partial 'asks__p__A1.md.lost-'
}

@test "a clone set up with the old close driver moves to the item driver" {
  peer a
  printf 'queue/done/*/*.md merge=close\n' > "$SANDBOX/a/.git/info/attributes"
  git -C "$SANDBOX/a" config merge.close.driver 'store-sync merge-close %O %A %B %P'
  echo 'state: x' > "$SANDBOX/a/queue/item.md"
  on a --now >/dev/null
  run cat "$SANDBOX/a/.git/info/attributes"
  assert_line 'queue/*/*.md merge=item'
  assert_line 'queue/done/*/*.md merge=item'
  refute_line --partial 'merge=close'
  assert_line 'sessions/*/*-wind-down.md merge=note'
  run git -C "$SANDBOX/a" config --get merge.close.driver
  assert_failure
  run git -C "$SANDBOX/a" config --get merge.item.driver
  assert_output --partial 'merge-item %O %A %B %P'
}

# hold <machine> <since> <by> <reason> [granted] [until]: what agent-hold set (and grant) writes to holds/promote there.
hold() {
  mkdir -p "$SANDBOX/$1/holds"
  { printf 'resource: promote\nkind: resource\nsince: %s\nby: %s\nroster: \ngranted: %s\n' "$2" "$3" "${5:-}"
    [ -z "${6:-}" ] || printf 'until: %s\n' "$6"
    printf 'reason: %s\n' "$4"; } > "$SANDBOX/$1/holds/promote"
}

# ar-7832: the workstation and razer-laptop both set holds/promote at 14:12 on 2026-12-06, the text merge stopped the
# lease holder's sync, and dispatch refused every worker for 20 minutes.
@test "one hold set on two machines merges clean, the earlier since winning with both reasons and grants kept, from either side (ar-7832)" {
  for pair in "a b" "b a"; do
    set -- $pair
    peer "e$1$2"; peer "l$1$2"
    hold "e$1$2" 2026-12-06T14:12:11-0800 ws-session 'off until P9b lands' s1
    hold "l$1$2" 2026-12-06T14:12:40-0800 razer-coord 'ask-judge took drop' s2
    if [ "$1" = a ]; then on "e$1$2" >/dev/null; run on "l$1$2"; else on "l$1$2" >/dev/null; run on "e$1$2"; fi
    assert_success
    [ ! -f "$SANDBOX/e$1$2/.sync/conflict" ] && [ ! -f "$SANDBOX/l$1$2/.sync/conflict" ] || fail "a merge conflict was recorded ($pair)"
    run show "$ORIGIN" holds/promote
    assert_line 'since: 2026-12-06T14:12:11-0800'
    assert_line 'by: ws-session'
    assert_line 'reason: off until P9b lands; also set by razer-coord since 2026-12-06T14:12:40-0800: ask-judge took drop'
    assert_line 'granted: s1,s2'
    refute_output --partial '<<<<<<<'
  done
  run cat "$SANDBOX/eab/.git/info/attributes"
  assert_line 'holds/* merge=hold'
  # The human's hold wins over an agent's earlier one (agent-hold refuses an agent's re-set of it) and keeps its own
  # until and grants: the agent's open-ended hold does not lift its end, and its grant does not pass it.
  peer h; peer g
  hold g 2026-12-06T14:12:11-0800 ws-session 'off until P9b lands' s1
  hold h 2026-12-06T14:12:40-0800 human 'the human paused promote' '' 2026-12-07T10:00:00-0800
  on h >/dev/null
  run on g
  assert_success
  run show "$ORIGIN" holds/promote
  assert_line 'by: human'
  assert_line 'since: 2026-12-06T14:12:40-0800'
  assert_line 'until: 2026-12-07T10:00:00-0800'
  assert_line 'granted: '
  refute_output --partial 's1'
}

@test "a hold that merges clean still leaves a real conflict beside it stopping the sync, and a hold no date reads conflicts (ar-7832)" {
  peer a; peer b
  hold a 2026-12-06T14:12:11-0800 ws-session 'off until P9b lands'
  hold b 2026-12-06T14:12:40-0800 razer-coord 'ask-judge took drop'
  echo 'state: a' > "$SANDBOX/a/queue/item.md"
  echo 'state: b' > "$SANDBOX/b/queue/item.md"
  on a >/dev/null
  run on b
  assert_failure
  assert_output --partial "conflicts in queue/item.md"
  refute_output --partial "holds/promote"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: a"
  # Negative control: a side the driver cannot read as a hold is a conflict, as a text merge was. Both clones hold
  # a's hold from origin, and each rewrites it.
  peer c; peer d
  hold c 2026-12-06T14:12:11-0800 ws-session 'still off until P9b lands'
  hold d 'not a time' razer-coord 'ask-judge took drop'
  on c >/dev/null
  run on d
  assert_failure
  assert_output --partial "conflicts in holds/promote"
}

@test "a HEAD whose tree an unclean shutdown lost is refetched from the remote that took it, and the write lands (ar-3439)" {
  peer a
  echo 'state: running' > "$SANDBOX/a/queue/item.md"
  on a >/dev/null
  lose_head_tree a
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  run on a
  assert_success
  assert_output --partial "WARN: HEAD"
  assert_output --partial "refetched them from origin"
  assert_output --partial "COMPLETE: origin at"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

@test "a lost HEAD tree no remote holds stops the sync with 3 and names it, never a bare commit error (ar-3439)" {
  peer a
  echo 'state: running' > "$SANDBOX/a/queue/item.md"
  git -C "$SANDBOX/a" commit -q -am local
  lose_head_tree a
  # Offline first: no remote answered, so it says so and leaves the refetch to the next sync.
  conf "$SANDBOX/nowhere.git"; mv "$BACKUP" "$BACKUP.off"
  run on a
  assert_failure 3
  assert_output --partial "no remote answered to refetch them"
  # With no reflog left, no older commit can stand in for HEAD either.
  rm "$SANDBOX/a/.git/logs/refs/heads/master"
  conf "$ORIGIN"; mv "$BACKUP.off" "$BACKUP"
  run on a
  assert_failure 3
  assert_output --partial "no remote has them and no commit in its reflog reads"
  refute_output --partial "could not commit"
  # The refetch that reached a remote is not repeated for this HEAD: an unreachable origin now
  # changes nothing, since no fetch runs.
  conf "$SANDBOX/nowhere.git"
  run on a
  assert_failure 3
  assert_output --partial "no remote has them"
  refute_output --partial "no remote answered"
}

@test "an unpushed HEAD commit a reboot left empty is dropped, the branch moves back to the newest commit that reads, and the files land (ar-4193)" {
  peer a
  echo 'state: running' > "$SANDBOX/a/queue/item.md"
  on a >/dev/null
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  git -C "$SANDBOX/a" commit -q -am local
  empty_object a "$(git -C "$SANDBOX/a" rev-parse HEAD)"
  run on a
  assert_success
  assert_output --partial "removed 1 zero-byte loose object"
  assert_output --partial "moved master back to"
  assert_output --partial "COMPLETE: origin at"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
  run git -C "$SANDBOX/a" fsck --connectivity-only
  assert_success
}

@test "a zero-byte blob a reboot left under an intact HEAD is dropped, so the add writes it and the push lands (ar-4193)" {
  peer a
  echo 'state: running' > "$SANDBOX/a/queue/item.md"
  on a >/dev/null
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  empty_object a "$(git -C "$SANDBOX/a" hash-object queue/item.md)"
  run on a
  assert_success
  assert_output --partial "removed 1 zero-byte loose object"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
  run git -C "$SANDBOX/a" fsck --connectivity-only
  assert_success
}

@test "an unpushed HEAD whose tree no remote holds moves back to the newest commit that reads, and the files land (ar-4193)" {
  peer a
  echo 'state: running' > "$SANDBOX/a/queue/item.md"
  on a >/dev/null
  echo 'state: done' > "$SANDBOX/a/queue/item.md"
  git -C "$SANDBOX/a" commit -q -am local
  lose_head_tree a
  run on a
  assert_success
  assert_output --partial "no refetch restored; moved master back to"
  assert_equal "$(show "$ORIGIN" queue/item.md)" "state: done"
}

@test "a store with no commit yet makes its first one, with no refetch (ar-3439)" {
  git init -q -b master "$SANDBOX/a"
  git -C "$SANDBOX/a" remote add origin "$ORIGIN"
  mkdir -p "$SANDBOX/a/.sync"; : > "$SANDBOX/a/.sync/peer"
  printf '.sync/\n' > "$SANDBOX/a/.gitignore"
  echo 'state: new' > "$SANDBOX/a/new.md"
  run on a
  refute_output --partial "trees missing"
  git -C "$SANDBOX/a" cat-file -e 'HEAD:new.md'
}

# plan dispatch-event-wake, step 5: an add or close made in a worker's clone reaches the lease holder only
# through its pull, so the holder's sync is what wakes the kick; the holder's own writers touch .wake.
@test "a pull that brings in a queued or done item wakes a dispatch kick on the lease holder only (dispatch-event-wake)" {
  export FLEET_DISPATCH_DIR="$SANDBOX/dispatch"
  printf '#!/bin/sh\nexit "${LEASE_RC:-0}"\n' > "$SANDBOX/bin/fleet-lease"; chmod +x "$SANDBOX/bin/fleet-lease"
  peer a; peer b
  mkdir -p "$SANDBOX/b/queue/queued"
  echo 'state: queued' > "$SANDBOX/b/queue/queued/one.md"
  run on b
  assert_success
  [ ! -e "$FLEET_DISPATCH_DIR/.wake" ] || fail "the clone that wrote the item woke a kick for its own write"
  # A peer that does not hold the lease runs no kick, so it writes no wake.
  LEASE_RC=1 run on a
  assert_success
  [ -e "$SANDBOX/a/queue/queued/one.md" ] || fail "the pull did not bring the item in"
  [ ! -e "$FLEET_DISPATCH_DIR/.wake" ] || fail "a peer without the lease wrote a wake"
  # Negative control: a pull that changed nothing under queue/queued or queue/done wakes nothing.
  echo 'state: other' > "$SANDBOX/b/queue/item.md"
  run on b
  run on a
  [ ! -e "$FLEET_DISPATCH_DIR/.wake" ] || fail "a pull of another path wrote a wake"
  # The holder: the next arrival wakes it.
  mkdir -p "$SANDBOX/b/queue/done/2026-11-23"
  echo 'state: done' > "$SANDBOX/b/queue/done/2026-11-23/two.md"
  run on b
  run on a
  assert_success
  [ -s "$FLEET_DISPATCH_DIR/.wake" ] || fail "the lease holder's pull of a done item wrote no wake"
  # A close is a move of a queued file into done with its status edited: git reads that as a rename.
  rm -f "$FLEET_DISPATCH_DIR/.wake"
  mkdir -p "$SANDBOX/b/queue/done/2026-11-24"
  mv "$SANDBOX/b/queue/queued/one.md" "$SANDBOX/b/queue/done/2026-11-24/one.md"
  echo 'status: ok' >> "$SANDBOX/b/queue/done/2026-11-24/one.md"
  run on b
  run on a
  assert_success
  [ -s "$FLEET_DISPATCH_DIR/.wake" ] || fail "the lease holder's pull of a closed (moved) item wrote no wake"
}

# ar-7518: the chain record is each machine's own, so a coordinator on the workstation slept five hours
# through a close made on razer-laptop. The pull feed is what every peer learns of another's item moves.
@test "a pull that brings an item into a new state writes one chain-shaped line to the pull feed; the clone's own writes and an edit in place write none (ar-7518)" {
  peer a; peer b
  local feed_a="$SANDBOX/a/.sync/pulled.jsonl" feed_b="$SANDBOX/b/.sync/pulled.jsonl"
  mkdir -p "$SANDBOX/b/queue/running"
  printf 'slug: x-p2\nproject: p\ntitle: the second phase\nrow: p:ar-90\npr: \n---\nbody\n' > "$SANDBOX/b/queue/running/x-p2.md"
  run on b
  assert_success
  [ ! -e "$feed_b" ] || fail "the clone that wrote the item fed its own write: $(cat "$feed_b")"
  run on a
  assert_success
  run jq -c '[.action, .id, .item, .to, .from, .text, .by, (.why | test("^new -> running, pulled by store-sync from "))]' "$feed_a"
  assert_output '["item-added","ar-90","x-p2","running","p","the second phase","store-sync",true]'
  # The close: b moves it to done with its PR and status, as agent-queue writes it.
  mkdir -p "$SANDBOX/b/queue/done/2026-12-03"
  # The close rewrites the body past git's rename similarity, so the move comes as a delete plus an add.
  { sed 's/^pr: $/pr: o\/r#5/; s/^---$/status: ok\n---/; /^body$/d' "$SANDBOX/b/queue/running/x-p2.md"; seq -f 'outcome line %g' 40; } \
    > "$SANDBOX/b/queue/done/2026-12-03/x-p2.md"
  rm "$SANDBOX/b/queue/running/x-p2.md"
  run on b
  run on a
  assert_success
  run jq -c 'select(.action == "item-moved") | [.id, .to, .pr, (.why | sub(" from .*"; ""))]' "$feed_a"
  assert_output '["ar-90","done","o/r#5","running -> done (ok), pulled by store-sync"]'
  [ "$(jq -r .ts "$feed_a" | grep -cE '^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}\.[0-9]{9}[+-][0-9]{2}:[0-9]{2}$')" = 2 ] ||
    fail "a ts is not the record's local form: $(jq -r .ts "$feed_a")"
  # Negative control: an edit in place (no state change) and a path that is not an item feed nothing.
  printf 'cost_usd: 1\n' >> "$SANDBOX/b/queue/done/2026-12-03/x-p2.md"
  echo '{"n":1}' >> "$SANDBOX/b/queue/events.jsonl"
  run on b
  run on a
  assert_success
  assert_equal "$(wc -l < "$feed_a")" 2
}

# ar-10400: ar-10172 was filed on razer-laptop by inbox-triage from a coordinator's outbox line (#from/ffa8ec4e).
# The filing went to that host's chain record and its synced intake ledger only, so the workstation's
# coordinator slept 19h. The pull feed carries the ledger line, re-stamped at the pull, and coord-watch wakes on it.
@test "a pull that brings a peer's intake-ledger filing feeds it re-stamped, and coord-watch armed after its stamp wakes on its #from/ (ar-10400)" {
  peer a; peer b
  local feed_a="$SANDBOX/a/.sync/pulled.jsonl" feed_b="$SANDBOX/b/.sync/pulled.jsonl" stamp='2026-12-17T13:20:20.995698179-08:00'
  mkdir -p "$SANDBOX/b/intake/razer-laptop"
  jq -nc --arg ts "$stamp" '{ts: $ts, action: "filed", from: "agent-runtime", to: "agent-runtime", lane: "agent",
      text: "#agent #from/ffa8ec4e #origin/plan feat(agent-runtime): kblab crate (P1) #normal", id: "ar-10172",
      why: "model: plan phase row", row: "feat(dispatch): kblab crate (P1)", by: "inbox-triage", stage: "intake"}' \
    > "$SANDBOX/b/intake/razer-laptop/2026-12-17.jsonl"
  # Negative control: a file under intake/ that is not a ledger day feeds nothing.
  echo '{"action":"filed","text":"#from/ffa8ec4e stray"}' > "$SANDBOX/b/intake/razer-laptop/notes.jsonl"
  run on b
  assert_success
  [ ! -e "$feed_b" ] || fail "the clone that wrote the ledger line fed its own write: $(cat "$feed_b")"
  run on a
  assert_success
  # A pull that feeds nothing writes no feed file, which is the bug: read it as empty.
  local fed; fed=$(jq -c '[.action, .id, .by, .why]' "$feed_a" 2>/dev/null || :)
  assert_equal "$fed" "[\"filed\",\"ar-10172\",\"inbox-triage\",\"model: plan phase row; pulled by store-sync from razer-laptop, stamped $stamp\"]"
  local pulled; pulled=$(jq -r .ts "$feed_a")
  [[ "$pulled" > "$stamp" ]] || fail "the line kept its own stamp, which a watch armed after it drops: $pulled"
  # coord-watch, armed after the filing's stamp and before the pull, as the kblab coordinator was.
  printf '# p\n## Follow-through\n- [ ] ar-10162 the epic\n' > "$SANDBOX/plan.md"
  run env AGENT_QUEUE_ITEM= CLAUDE_CODE_SESSION_ID=ffa8ec4e-0000-0000-0000-000000000000 \
    "$REPO_ROOT/.local/bin/coord-watch" filter "$SANDBOX/plan.md" --since '2026-12-17T13:21:00.0-08:00' < "$feed_a"
  assert_success
  assert_output --partial 'filed ar-10172 to=agent-runtime why=model: plan phase row; pulled by store-sync from razer-laptop'
  # Negative control: another session's watch does not wake on it.
  run env AGENT_QUEUE_ITEM= CLAUDE_CODE_SESSION_ID=0badc0de-0000-0000-0000-000000000000 \
    "$REPO_ROOT/.local/bin/coord-watch" filter "$SANDBOX/plan.md" < "$feed_a"
  assert_success
  assert_output ''
}

# ar-10587: a dispatch step (fleet-dispatch's requeue, hold, reap; a land; a promote) reached only its writer's chain
# record, and no host imports the lease holder's, so a coordinator anywhere else never woke on one. The writer's intake
# ledger now keeps it (notes-cli intake_ledger.rs is_dispatch_step) and the pull feed carries it. On the lease holder a
# worker's step also arrives by the holder's import, so a line the record already holds is not fed a second time.
@test "a pull that brings the lease holder's dispatch step feeds it, coord-watch off the holder wakes on it, and a line the record holds already is not fed again (ar-10587)" {
  peer a; peer b
  local feed_a="$SANDBOX/a/.sync/pulled.jsonl" day=2026-12-18 requeued failed
  requeued=$(jq -nc '{ts: "2026-12-18T17:20:00.000000000-08:00", action: "requeued", from: "game", to: "", lane: "",
      text: "PR green with nobody on it: land try 1", by: "fleet-dispatch", stage: "dispatch", item: "fix-crash", pr: "o/game#12"}')
  failed=$(jq -nc '{ts: "2026-12-18T17:21:00.000000000-08:00", action: "land-failed", from: "game", to: "", lane: "",
      text: "checks red", by: "fix-other", stage: "land", item: "fix-other", pr: "o/game#13"}')
  mkdir -p "$SANDBOX/b/intake/razer-laptop"
  printf '%s\n%s\n' "$requeued" "$failed" > "$SANDBOX/b/intake/razer-laptop/$day.jsonl"
  # a's own record holds the land-failed already, word for word, as the lease holder's import of a worker leaves it.
  export PULLED_RECORD="$SANDBOX/a-record.jsonl"
  printf '%s\n' '{"ts":"2026-12-18T17:00:00-08:00","action":"started"}' "$failed" > "$PULLED_RECORD"
  run on b
  assert_success
  run on a
  assert_success
  run jq -c '[.action, .item, .pr, .by]' "$feed_a"
  assert_output '["requeued","fix-crash","o/game#12","fleet-dispatch"]'
  # coord-watch on a, off the lease holder, tracking the item: it wakes on the holder's requeue.
  printf '# p\n## Follow-through\n- [ ] fix-crash the crash fix lands\n' > "$SANDBOX/plan.md"
  run env AGENT_QUEUE_ITEM= CLAUDE_CODE_SESSION_ID= \
    "$REPO_ROOT/.local/bin/coord-watch" filter "$SANDBOX/plan.md" --since '2026-12-18T17:25:00.0-08:00' < "$feed_a"
  assert_success
  assert_output --partial 'requeued fix-crash pr=o/game#12 why=pulled by store-sync from razer-laptop'
  # NEGATIVE CONTROL: with no record holding it, the land-failed is fed (the dedupe, not the feed, held it back).
  echo '{"ts":"2026-12-18T17:22:00.000000000-08:00","action":"land-failed","from":"game","text":"checks red again","by":"fix-other","stage":"land","item":"fix-other"}' \
    >> "$SANDBOX/b/intake/razer-laptop/$day.jsonl"
  run on b
  run on a
  assert_success
  assert_equal "$(jq -r 'select(.action == "land-failed") | .text' "$feed_a")" 'checks red again'
}

@test "a sync keeps the machine-local dispatch files out of the shared store (dispatch-event-wake)" {
  export FLEET_DISPATCH_DIR="$SANDBOX/a/dispatch"
  peer a
  run on a
  grep -qxF 'dispatch/.wake' "$SANDBOX/a/.git/info/exclude"
  grep -qxF 'dispatch/.kick' "$SANDBOX/a/.git/info/exclude"
  mkdir -p "$SANDBOX/a/dispatch"
  echo 1 > "$SANDBOX/a/dispatch/.wake"; : > "$SANDBOX/a/dispatch/.kick"; echo 1 > "$SANDBOX/a/dispatch/log.md"
  run on a
  assert_success
  run git -C "$SANDBOX/a" ls-files dispatch
  assert_line 'dispatch/log.md'
  refute_line 'dispatch/.wake'
  refute_line 'dispatch/.kick'
}

@test "a short-bodied queue item moved on the fleet home while a worker edits its queued copy merges at the new path, whichever syncs first (ar-4101)" {
  # Short body (<50% similarity once run headers are added) causes git merge-tree to miss the rename
  # and report a modify/delete conflict on queue/queued/<slug>.md.
  short_queued() {
    mkdir -p "$SANDBOX/$1/queue/queued"
    printf 'slug: %s\nproject: p\nagent: claude\n---\ntitle\n' "$2" > "$SANDBOX/$1/queue/queued/$2.md"
    on "$1" --now >/dev/null
  }
  start_short() {
    mkdir -p "$SANDBOX/$1/queue/running"
    sed 's/^---$/host: home\nstarted: 2026-11-20T01:00:00Z\naccount: a\nmodel: m\nlane_run: r1\n---/' \
      "$SANDBOX/$1/queue/queued/$2.md" > "$SANDBOX/$1/queue/running/$2.md"
    rm "$SANDBOX/$1/queue/queued/$2.md"
  }
  edit_queued() {
    sed -i 's/^---$/open_pr: o#1\nsessions: s1\n---/' "$SANDBOX/$1/queue/queued/$2.md"
  }

  # Fleet home pushes the move first, then worker syncs its queued edit.
  peer a; short_queued a m1; peer b
  start_short a m1; edit_queued b m1
  on a --now
  run on b --now
  assert_success
  assert_output --partial COMPLETE
  run show "$ORIGIN" queue/running/m1.md
  assert_line 'host: home'
  assert_line 'open_pr: o#1'
  assert_line 'sessions: s1'
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/queued
  assert_output ''
  [ ! -e "$SANDBOX/b/queue/queued/m1.md" ]
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  [ ! -d "$SANDBOX/b/.sync/lost" ] || [ -z "$(ls -A "$SANDBOX/b/.sync/lost")" ]

  # Worker pushes its queued edit first, then fleet home syncs its move.
  peer c; short_queued c m2; peer d
  start_short c m2; edit_queued d m2
  on d --now
  run on c --now
  assert_success
  assert_output --partial COMPLETE
  run show "$ORIGIN" queue/running/m2.md
  assert_line 'host: home'
  assert_line 'open_pr: o#1'
  assert_line 'sessions: s1'
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/queued
  assert_output ''

  # Fleet home closes the item while worker edits its queued copy.
  peer e; short_queued e m3; peer f
  mkdir -p "$SANDBOX/e/queue/done/2026-11-24"
  sed 's/^---$/status: ok\nfinished: 2026-11-24T01:00:00Z\n---/' \
    "$SANDBOX/e/queue/queued/m3.md" > "$SANDBOX/e/queue/done/2026-11-24/m3.md"
  rm "$SANDBOX/e/queue/queued/m3.md"
  edit_queued f m3
  on e --now
  run on f --now
  assert_success
  run show "$ORIGIN" queue/done/2026-11-24/m3.md
  assert_line 'status: ok'
  assert_line 'open_pr: o#1'
  run git -C "$ORIGIN" ls-tree -r --name-only master -- queue/queued
  assert_output ''

  # Both sides set one header key differently: the moved copy stands whole at the new path and the
  # worker's edit is kept in lost/, never a queued header under running/.
  peer i; short_queued i m5; peer j
  start_short i m5; sed -i 's/^---$/sessions: s0\n---/' "$SANDBOX/i/queue/running/m5.md"
  edit_queued j m5
  on i --now
  run on j --now
  assert_success
  run show "$ORIGIN" queue/running/m5.md
  assert_line 'host: home'
  assert_line 'sessions: s0'
  run ls "$SANDBOX/j/.sync/lost"
  assert_output --partial 'queue__running__m5.md.lost-'

  # Negative control: a genuine delete (not a move) while another side edits still conflicts.
  peer g; short_queued g m4; peer h
  rm "$SANDBOX/g/queue/queued/m4.md"
  edit_queued h m4
  on g --now
  run on h --now
  assert_failure
  assert_output --partial 'conflicts in queue/queued/m4.md'
}

# add_copy <machine> <state> <stamp> <slug>: a queue item as agent-queue add names and writes it, <stamp>-<slug>.md.
add_copy() {
  mkdir -p "$SANDBOX/$1/queue/$2"
  printf 'slug: %s\nproject: p\nmode: oneshot\npriority: high\nfrom: auto:validate\nqueued: %s\n---\ncheck(validate): a review of one PR head\n' \
    "$4" "$3" > "$SANDBOX/$1/queue/$2/$3-$4.md"
}

# active_copies <repo> <slug>: the active queue paths at master that hold <slug>'s name.
active_copies() { git -C "$1" ls-tree -r --name-only master -- queue/queued queue/running queue/review | grep -- "-$2\.md$" || :; }

# validate-ar-8107-225b6ad6 was added on razer-laptop at 07:55:29 and on the workstation at 07:56:09, each under
# its own host's lock before either synced; the merge kept both files and agent-queue refused every op on it for 4h.
@test "one slug added on two hosts inside one sync gap merges to one active file: the oldest queued copy, or the one past queued (fix-queue-twin-item-write)" {
  peer a; peer b
  add_copy a queued 20261208-075529 v
  add_copy b queued 20261208-075609 v
  on a --now >/dev/null
  run on b --now
  assert_success
  run active_copies "$ORIGIN" v
  assert_output 'queue/queued/20261208-075529-v.md'
  [ ! -e "$SANDBOX/b/queue/queued/20261208-075609-v.md" ]
  [ -e "$SANDBOX/b/queue/queued/20261208-075529-v.md" ]
  grep -q 'merge: v was added on both hosts; keeping queue/queued/20261208-075529-v.md' "$SANDBOX/b/.sync/sync.log"
  on a --now >/dev/null
  run ls "$SANDBOX/a/queue/queued"
  assert_output --partial '20261208-075529-v.md'
  refute_output --partial '20261208-075609-v.md'
  # A copy one host already started wins over the other's queued one, whichever host merges.
  add_copy b running 20261208-080000 w
  add_copy a queued 20261208-075900 w
  on b --now >/dev/null
  run on a --now
  assert_success
  run active_copies "$ORIGIN" w
  assert_output 'queue/running/20261208-080000-w.md'
  [ ! -e "$SANDBOX/a/queue/queued/20261208-075900-w.md" ]
  # Negative control: two copies past queued are two runs, left for a person (fleet-dispatch starved names them).
  add_copy a running 20261208-081000 r
  add_copy b running 20261208-081010 r
  on a --now >/dev/null
  run on b --now
  assert_success
  run active_copies "$ORIGIN" r
  assert_line 'queue/running/20261208-081000-r.md'
  assert_line 'queue/running/20261208-081010-r.md'
  # Negative control: two items whose names differ only in the stamp but whose headers name other slugs stay.
  add_copy a queued 20261208-082000 s
  add_copy b queued 20261208-082010 s
  sed -i 's/^slug: s$/slug: other/' "$SANDBOX/b/queue/queued/20261208-082010-s.md"
  on a --now >/dev/null
  run on b --now
  assert_success
  run active_copies "$ORIGIN" s
  assert_line 'queue/queued/20261208-082000-s.md'
  assert_line 'queue/queued/20261208-082010-s.md'
}

# ar-8392: the twin rode in on a merge that also settled a close conflict, which looked for no twin, so both copies
# stayed and agent-queue refused the slug: dispatch's start (agent-queue move <slug> running) never ran.
@test "one item written on two hosts 40 s apart, in a merge that also settles a close conflict, keeps one copy and dispatch's start moves it (ar-8392)" {
  peer a; queue_item a; peer b
  move_item a done/2026-12-08 'status: ok'
  move_item b running 'host: a'
  add_copy a queued 20261208-075529 v
  add_copy b queued 20261208-075609 v
  on a --now >/dev/null
  run on b --now
  assert_success
  # The settled merge, with the twin dropped from it.
  run git -C "$ORIGIN" log -1 --format=%s master
  assert_output --regexp 'the close kept for x\.md, a twin dropped: 20261208-075609-v\.md$'
  run show "$ORIGIN" queue/done/2026-12-08/x.md
  assert_line 'status: ok'
  run active_copies "$ORIGIN" v
  assert_output 'queue/queued/20261208-075529-v.md'
  [ ! -e "$SANDBOX/b/queue/queued/20261208-075609-v.md" ]
  # Dispatch starts it: the real agent-queue on the merged clone finds one item and moves it to running.
  sandbox_split_tool agent-queue
  export AGENT_QUEUE_DIR="$SANDBOX/b/queue" AGENT_STORE_HOOK=1 AGENT_QUEUE_START=0
  run agent-queue move v running
  assert_success
  run ls "$SANDBOX/b/queue/running"
  assert_output --partial '-v.md'
  [ ! -e "$SANDBOX/b/queue/queued/20261208-075529-v.md" ]
  # Negative control: a twin left in the queue is what stops that start; agent-queue refuses the slug.
  add_copy b queued 20261208-075609 v
  run agent-queue move v review
  assert_failure
  assert_output --partial 'v is one item in 2 active files'
}
