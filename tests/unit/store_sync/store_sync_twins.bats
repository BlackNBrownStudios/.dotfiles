#!/usr/bin/env bats
# store-sync, a queue twin one host dropped while another started or closed it: which copy the next merge keeps.
# One of the tests/unit/store_sync/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# twin <machine> <dir under queue/> <stamp> <slug> [line]...: item <stamp>-<slug>.md as agent-queue add names it, its other
# copies on that machine gone, long enough that git pairs its moves as renames.
twin() {
  local m="$1" d="$2" n="$3-$4" slug="$4"
  shift 4
  rm -f "$SANDBOX/$m"/queue/*/"$n.md" "$SANDBOX/$m"/queue/done/*/"$n.md"
  mkdir -p "$SANDBOX/$m/queue/$d"
  { printf 'slug: %s\nproject: p\nmode: oneshot\nfrom: auto:validate\nqueued: 2026-12-22T13:27:57Z\n' "$slug"; [ $# -eq 0 ] || printf '%s\n' "$@"
    printf -- '---\ncheck(validate): a review of one PR head, a title long enough to read as one item\nThe body of the item, the same text on both hosts, so git pairs its moves as renames.\n'; } > "$SANDBOX/$m/queue/$d/$n.md"
}

# lost_push <machine>: a sync whose merge never reaches origin, as one that lost the push race: it runs against a
# copy of origin, then the machine points at origin again.
lost_push() {
  rm -rf "$SANDBOX/snap.git"
  git clone -q --bare "$ORIGIN" "$SANDBOX/snap.git"
  conf "$SANDBOX/snap.git"
  on "$1" --now >/dev/null
  conf "$ORIGIN"
}

# copies <repo> <slug>: every queue path at master, open or closed, that holds <slug>'s name.
copies() { git -C "$1" ls-tree -r --name-only master -- queue | grep -- "-$2\.md$" || :; }

# validate-dev-lane-steam-3d94993c: cachyos (a) added it at 05:27:57 and razer-laptop (b) at 05:55:06; a's merge kept
# its older name and dropped b's, but its push lost the race, and b ran its own copy to done. The next merge of a was a
# rename/rename settle_closes refused, and a synced nothing for hours (2026-12-22, ar-11323).
@test "a queue twin one host dropped and the other closed or started settles to the moved copy, the dropped side merging (ar-11323)" {
  peer a; peer b
  twin b queued 20261222-055506 v; twin b queued 20261222-055506 u; on b --now >/dev/null
  twin a queued 20261222-052757 v; twin a queued 20261222-052757 u
  lost_push a
  [ ! -e "$SANDBOX/a/queue/queued/20261222-055506-v.md" ]
  [ -e "$SANDBOX/a/queue/queued/20261222-052757-v.md" ]
  twin b done/2026-12-22 20261222-055506 v 'status: ok' 'started: 2026-12-22T13:55:40Z'
  twin b running 20261222-055506 u 'started: 2026-12-22T13:55:40Z' 'session: s'
  on b --now >/dev/null
  run on a   # a full sync: a --now with nothing to write pulls nothing
  assert_success
  [ ! -e "$SANDBOX/a/.sync/conflict" ]
  run copies "$ORIGIN" v
  assert_output 'queue/done/2026-12-22/20261222-055506-v.md'
  run show "$ORIGIN" queue/done/2026-12-22/20261222-055506-v.md
  assert_line 'status: ok'
  run copies "$ORIGIN" u
  assert_output 'queue/running/20261222-055506-u.md'
  run show "$ORIGIN" queue/running/20261222-055506-u.md
  assert_line 'session: s'
  run git -C "$ORIGIN" log --merges --format=%s master
  assert_output --regexp 'a twin dropped: [^\n]*20261222-052757-v\.md'
  [ ! -e "$SANDBOX/a/queue/queued/20261222-052757-v.md" ]
  grep -q 'merge: v was added on both hosts and .* moved the copy HEAD dropped; keeping queue/done/2026-12-22/20261222-055506-v.md' "$SANDBOX/a/.sync/sync.log"
  # The trap: a later re-add of the closed slug is a new item, not a twin of the close; it stays queued.
  twin a queued 20261222-070000 v
  on a --now >/dev/null
  run on b
  assert_success
  run copies "$ORIGIN" v
  assert_line 'queue/done/2026-12-22/20261222-055506-v.md'
  assert_line 'queue/queued/20261222-070000-v.md'
  [ -e "$SANDBOX/b/queue/queued/20261222-070000-v.md" ]
}

@test "a queue twin one host dropped and the other closed settles to the close when the closing side merges (ar-11323)" {
  peer a; peer b
  twin b queued 20261222-055506 v; on b --now >/dev/null
  twin a queued 20261222-052757 v
  lost_push a
  twin b done/2026-12-22 20261222-055506 v 'status: ok'
  on a >/dev/null   # origin holds only b's add, so a's merge reaches it now
  run on b --now
  assert_success
  [ ! -e "$SANDBOX/b/.sync/conflict" ]
  run copies "$ORIGIN" v
  assert_output 'queue/done/2026-12-22/20261222-055506-v.md'
  [ ! -e "$SANDBOX/b/queue/queued/20261222-052757-v.md" ]
}

@test "a re-add of a slug its host closed in the same gap stays queued beside the close when the other host's twin goes (ar-11323)" {
  peer a; peer b
  twin b queued 20261222-055506 v; on b --now >/dev/null
  twin a queued 20261222-052757 v
  lost_push a
  twin b done/2026-12-22 20261222-055506 v 'status: ok'
  twin b queued 20261222-070000 v 'note: a new run of the slug, added again after its close'
  on b --now >/dev/null
  run on a
  assert_success
  [ ! -e "$SANDBOX/a/.sync/conflict" ]
  run copies "$ORIGIN" v
  assert_line 'queue/done/2026-12-22/20261222-055506-v.md'
  assert_line 'queue/queued/20261222-070000-v.md'
  refute_line 'queue/queued/20261222-052757-v.md'
}

@test "a twin whose base copy was no queued copy of the slug is no moved twin: an item closed before both adds keeps both for slug_twins (ar-11323)" {
  peer a; peer b
  twin b done/2026-12-21 20261221-010000 v 'status: ok'; on b --now >/dev/null; on a >/dev/null
  twin a queued 20261222-052757 v
  twin b queued 20261222-055506 v
  on b --now >/dev/null
  run on a --now
  assert_success
  # slug_twins' rule, unchanged: the oldest queued copy of the two adds stays, beside the old close.
  run copies "$ORIGIN" v
  assert_line 'queue/done/2026-12-21/20261221-010000-v.md'
  assert_line 'queue/queued/20261222-052757-v.md'
  refute_line 'queue/queued/20261222-055506-v.md'
}

@test "a short queue twin git pairs as no rename merges clean and still leaves only the close, the dropped side merging (ar-11323)" {
  local d="$SANDBOX/b/queue/done/2026-12-22"
  peer a; peer b
  mkdir -p "$SANDBOX/a/queue/queued" "$SANDBOX/b/queue/queued" "$d"
  printf 'slug: v\nqueued: 2026-12-22T13:55:06Z\n---\nb\n' > "$SANDBOX/b/queue/queued/20261222-055506-v.md"
  on b --now >/dev/null
  printf 'slug: v\nqueued: 2026-12-22T13:27:57Z\nhost: a\n---\na\n' > "$SANDBOX/a/queue/queued/20261222-052757-v.md"
  lost_push a
  rm "$SANDBOX/b/queue/queued/20261222-055506-v.md"
  printf 'slug: v\nstatus: ok\nmerged: abc123\nsession: s\nended: 2026-12-22T14:01:36Z\n---\nclosed\n' > "$d/20261222-055506-v.md"
  on b --now >/dev/null
  run on a
  assert_success
  [ ! -e "$SANDBOX/a/.sync/conflict" ]
  run copies "$ORIGIN" v
  assert_output 'queue/done/2026-12-22/20261222-055506-v.md'
}

# after-deploy-7541-*: razer-laptop's add landed while its sync fetched, after the pass's own commit, so the pre-merge
# commit left it out and the next pass committed it after the merge, past every twin check (2026-12-30, ar-12084).
@test "a slug added here while the fetch runs, that the other host also added, goes into the pre-merge commit and merges to one copy (ar-12084)" {
  peer a; peer b
  twin b queued 20261230-022322 v
  on b --now >/dev/null
  cat > "$SANDBOX/upload-pack-mid-add" <<EOF
#!/usr/bin/env bash
q="$SANDBOX/a/queue/queued"
mkdir -p "\$q"
[ -e "\$q/20261230-022320-v.md" ] || sed 's/^queued: .*/queued: 2026-12-30T10:23:20Z/' "$SANDBOX/b/queue/queued/20261230-022322-v.md" > "\$q/20261230-022320-v.md"
# Negative control: an item of another slug added in the same window waits for the next pass's own commit.
printf 'slug: w\n---\nt\n' > "\$q/20261230-022321-w.md"
exec git-upload-pack "\$@"
EOF
  chmod +x "$SANDBOX/upload-pack-mid-add"
  git -C "$SANDBOX/a" config remote.origin.uploadpack "$(printf %q "$SANDBOX/upload-pack-mid-add")"
  echo '{"n":"a"}' >> "$SANDBOX/a/queue/events.jsonl"
  run on a --now
  assert_success
  run git -C "$SANDBOX/a" log --format=%s --name-status --no-renames --grep='local edits before merging origin' master
  assert_line --regexp '^A	queue/queued/20261230-022320-v.md$'
  refute_line --partial '20261230-022321-w.md'
  run copies "$ORIGIN" v
  assert_output 'queue/queued/20261230-022320-v.md'
  [ ! -e "$SANDBOX/a/queue/queued/20261230-022322-v.md" ]
  grep -q 'merge: v was added on both hosts; keeping queue/queued/20261230-022320-v.md' "$SANDBOX/a/.sync/sync.log"
}

# A build that is missing or mid-rebuild fails every store's merge drivers and `rs settle-twins`; merging without them
# reads as a conflict or ends a peer's requeue unseen, so the merge waits for a round the build runs in (merge_ready),
# its cause logged, never recorded as a conflict or reported as commit-tree failing.
@test "a merge waits while agent-core cannot run, then lands when it can" {
  local t="$SANDBOX/tree/.local"
  mkdir -p "$t/bin"
  ln -s "$REPO_ROOT/.local/lib" "$t/lib"; ln -s "$REPO_ROOT/.local/src" "$t/src"
  cp "$BIN" "$t/bin/store-sync"
  printf '#!/usr/bin/env bash\nexit 1\n' > "$t/bin/agent-core"; chmod +x "$t/bin/agent-core"
  peer a; peer b
  twin b queued 20261230-090000 v; on b --now >/dev/null
  twin a queued 20261230-090100 w
  BIN="$t/bin/store-sync" run on a --now
  run copies "$ORIGIN" w
  assert_output ''
  grep -q 'ERROR: agent-core store-sync cannot run.*not merged' "$SANDBOX/a/.sync/sync.log"
  [ ! -e "$SANDBOX/a/.sync/conflict" ]
  ! grep -q 'commit-tree of the merged tree failed' "$SANDBOX/a/.sync/sync.log"
  run on a --now
  assert_success
  run copies "$ORIGIN" w
  assert_output 'queue/queued/20261230-090100-w.md'
}

# settle-twins that runs but keeps no merge (a requeue it could not keep) is a refusal the next round retries:
# merge_ref returns 3 with the cause, never 2, which would record a conflict and page while sync sat stuck.
@test "a requeue settle-twins could not keep refuses the merge for a retry, not a recorded conflict" {
  local t="$SANDBOX/tree/.local"
  mkdir -p "$t/bin"
  ln -s "$REPO_ROOT/.local/lib" "$t/lib"; ln -s "$REPO_ROOT/.local/src" "$t/src"
  cp "$BIN" "$t/bin/store-sync"
  printf '#!/usr/bin/env bash\n[ "$1 $2" != "store-sync settle-twins" ] || { echo; exit 0; }\nexec %q "$@"\n' \
    "$REPO_ROOT/.local/bin/agent-core" > "$t/bin/agent-core"; chmod +x "$t/bin/agent-core"
  peer a; peer b
  twin b queued 20261230-090000 v; on b --now >/dev/null
  twin a queued 20261230-090100 w
  BIN="$t/bin/store-sync" run on a --now
  run copies "$ORIGIN" w
  assert_output ''
  [ ! -e "$SANDBOX/a/.sync/conflict" ]
  run on a --now
  assert_success
  run copies "$ORIGIN" w
  assert_output 'queue/queued/20261230-090100-w.md'
}
