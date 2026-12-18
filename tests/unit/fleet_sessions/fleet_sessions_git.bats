#!/usr/bin/env bats
# fleet-sessions git facts (lib/core.sh, src/sessions/gitfacts.rs): ahead, dirty, behind, submodule pins, edited worktrees and the default branch,
# the facts that decide whether a branch has anything left to land.
# The setup and fixtures every fleet_sessions_*.bats loads are in fleet_sessions/common.bash.
# shard-seconds: 63 (share of fleet_sessions.bats and fleet_sessions_part2.bats, 313.1 s and 150.7 s in main run 46508954763; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "a dirty reason names its files, so the nudge says what to land or restore" {
  # 2026-11-04: agent-18 read "1 dirty file(s) left" and guessed; the file was a re-imported submodule.
  run b idle 0 0 0 30 1 1 0 875 MERGED PASS 1 - 3/3 - no - External/asset-library
  assert_output 'STALLED PR #875 merged, 1 dirty file(s) left (External/asset-library)'
  run b idle 0 0 0 30 1 5 0 - - - 1 - - - no jobs 'a b.txt, c, d, +2 more'
  assert_output 'STALLED 5 dirty file(s) (a b.txt, c, d, +2 more), no PR'
  run work_blockers '' busy 0 0 0 0 1 1 0 875 MERGED PASS 1 - 3/3 - no - External/asset-library
  assert_output '1 dirty file(s) (External/asset-library)'
  # a session that checks its own row reads the same verdict with names as without
  run session_finished busy 0 0 0 0 1 1 0 875 MERGED PASS 1 - 3/3 - no - External/asset-library
  assert_failure
}

@test "dirty_names lists up to FLEET_DIRTY_NAMES paths, then a count; - when clean" {
  run dirty_names ''
  [ "$output" = - ] # assert_output - would read the expected text from stdin
  run dirty_names $'a\nb'
  assert_output 'a, b'
  FLEET_DIRTY_NAMES=2 run dirty_names $'a\nb\nc\nd'
  assert_output 'a, b, +2 more'
}

@test "pr_for_head: with files ahead, a finished PR that does not hold HEAD yields to the open PR that does; one that holds it stays (ar-1582)" {
  git init -q "$SANDBOX/c"; git -C "$SANDBOX/c" remote add origin 'git@github.com:o/c.git'
  local g=(git -C "$SANDBOX/c" -c user.name=t -c user.email=t@t) head top side unk
  "${g[@]}" commit -q --allow-empty -m one; head="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" commit -q --allow-empty -m two; top="$("${g[@]}" rev-parse HEAD)"; "${g[@]}" reset -q --hard "$head"
  side="$("${g[@]}" commit-tree "$head^{tree}" -m side)"; unk="$(printf '%040d' 7)"
  # store <by-name merged head>: the slot name's merged PR, newest, then an open PR on another branch holding HEAD
  store() { CACHE="$SANDBOX/pass$RANDOM"; mkdir -p "$CACHE"
    printf 'agent-69\t9\tMERGED\tPASS\t%s\t-\nfeat/y\t3\tOPEN\tPASS\t%s\t-\n' "$1" "$top" > "$LEDGER_DIR/prs_o_c.tsv"; }
  store "$side"
  run pr_for_head "$SANDBOX/c" agent-69 1
  assert_output "$(printf 'feat/y\t3\tOPEN\tPASS\t%s\t-' "$top")"
  # a worker's checkout passes its head: the same answer
  run pr_for_head "$SANDBOX/c" agent-69 1 "$head" ''
  assert_output "$(printf 'feat/y\t3\tOPEN\tPASS\t%s\t-' "$top")"
  # negative controls: the merged PR holds HEAD, its head is unknown here, nothing is ahead, or the
  # worker's HEAD is not in this clone: the by-name row stays
  store "$top"
  run pr_for_head "$SANDBOX/c" agent-69 1
  assert_output "$(printf 'agent-69\t9\tMERGED\tPASS\t%s\t-' "$top")"
  store "$unk"
  run pr_for_head "$SANDBOX/c" agent-69 1
  assert_output "$(printf 'agent-69\t9\tMERGED\tPASS\t%s\t-' "$unk")"
  store "$side"
  run pr_for_head "$SANDBOX/c" agent-69 0
  assert_output "$(printf 'agent-69\t9\tMERGED\tPASS\t%s\t-' "$side")"
  run pr_for_head "$SANDBOX/c" agent-69 1 "$unk" ''
  assert_output "$(printf 'agent-69\t9\tMERGED\tPASS\t%s\t-' "$side")"
}

@test "ahead counts content missing from the base, not commits: a local merge of landed work is 0" {
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  "${g[@]}" commit -q --allow-empty -m init
  "${g[@]}" push -q origin HEAD:main 2>/dev/null
  "${g[@]}" checkout -q -b feat/x
  echo 1 > "$SANDBOX/wt/f"; "${g[@]}" add f; "${g[@]}" commit -q -m 'add f'
  # origin squash-merged the same content as its own commit
  "${g[@]}" checkout -q -b squash origin/main 2>/dev/null
  echo 1 > "$SANDBOX/wt/f"; "${g[@]}" add f; "${g[@]}" commit -q -m 'add f (#9)'
  "${g[@]}" push -q origin squash:main 2>/dev/null
  # local main merged the feature branch itself, then fetched
  "${g[@]}" checkout -q -B main "$("${g[@]}" rev-list --max-parents=0 HEAD)"
  "${g[@]}" merge -q --no-ff -m 'merge feat/x' feat/x
  "${g[@]}" fetch -q origin
  [ "$("${g[@]}" rev-list --count origin/main..HEAD)" -gt 0 ]   # commits ahead, the old metric
  run ahead_files "$SANDBOX/wt" origin/main
  assert_output 0
  echo 2 > "$SANDBOX/wt/g"; "${g[@]}" add g; "${g[@]}" commit -q -m 'add g'
  run ahead_files "$SANDBOX/wt" origin/main
  assert_output 1
}

@test "ahead counts a file the branch only took in from the base as 0 when the branch has two merge bases (ar-1573)" {
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  "${g[@]}" commit -q --allow-empty -m init
  "${g[@]}" push -q origin HEAD:main 2>/dev/null
  # criss-cross: the branch and main each merge the other's first commit
  "${g[@]}" checkout -q -b feat/x
  echo 1 > "$SANDBOX/wt/f"; "${g[@]}" add f; "${g[@]}" commit -q -m 'feat f'
  "${g[@]}" checkout -q -b side origin/main 2>/dev/null
  echo 1 > "$SANDBOX/wt/g"; "${g[@]}" add g; "${g[@]}" commit -q -m 'main g'
  "${g[@]}" checkout -q -b main2 side
  "${g[@]}" merge -q --no-ff -m 'main takes feat' feat/x
  "${g[@]}" checkout -q feat/x
  "${g[@]}" merge -q --no-ff -m 'feat takes main' side
  # main then moves g on; the work on f is already there
  "${g[@]}" checkout -q main2
  echo 2 > "$SANDBOX/wt/g"; "${g[@]}" add g; "${g[@]}" commit -q -m 'main g again'
  "${g[@]}" push -q origin main2:main 2>/dev/null
  "${g[@]}" checkout -q feat/x
  "${g[@]}" fetch -q origin
  [ "$("${g[@]}" merge-base --all origin/main HEAD | wc -l)" -eq 2 ]
  run ahead_files "$SANDBOX/wt" origin/main
  assert_output 0
  # negative control: real unlanded work on a two-base branch still counts
  echo 3 > "$SANDBOX/wt/h"; "${g[@]}" add h; "${g[@]}" commit -q -m 'add h'
  run ahead_files "$SANDBOX/wt" origin/main
  assert_output 1
}

@test "ahead counts 0 for a squash-merged file the base has changed again since (ar-89)" {
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  echo 0 > "$SANDBOX/wt/f"; echo 0 > "$SANDBOX/wt/d"; "${g[@]}" add f d; "${g[@]}" commit -q -m init
  "${g[@]}" push -q origin HEAD:main 2>/dev/null
  "${g[@]}" checkout -q -b feat/x
  echo 1 > "$SANDBOX/wt/f"; "${g[@]}" rm -q d; "${g[@]}" add f; "${g[@]}" commit -q -m 'feat f'
  # origin squash-merges the branch, then moves f on and brings d back
  "${g[@]}" checkout -q -b squash origin/main 2>/dev/null
  echo 1 > "$SANDBOX/wt/f"; "${g[@]}" rm -q d; "${g[@]}" add f; "${g[@]}" commit -q -m 'feat f (#9)'
  echo 2 > "$SANDBOX/wt/f"; echo 3 > "$SANDBOX/wt/d"; "${g[@]}" add f d; "${g[@]}" commit -q -m 'main moves f'
  "${g[@]}" push -q origin squash:main 2>/dev/null
  "${g[@]}" checkout -q feat/x; "${g[@]}" fetch -q origin
  # the old read: both differ from the base tip and from the merge base
  [ "$("${g[@]}" diff --name-only "$("${g[@]}" merge-base origin/main HEAD)" HEAD | wc -l)" -eq 2 ]
  run ahead_files "$SANDBOX/wt" origin/main
  assert_output 0
  # a base that reverted f to the merge base's blob holds none of the branch's work: f counts again
  "${g[@]}" checkout -q squash; echo 0 > "$SANDBOX/wt/f"; "${g[@]}" add f; "${g[@]}" commit -q -m 'revert f'
  "${g[@]}" push -q origin squash:main 2>/dev/null
  "${g[@]}" checkout -q feat/x; "${g[@]}" fetch -q origin
  run ahead_paths "$SANDBOX/wt" origin/main
  assert_output f
  # negative control: a blob the base never had still counts, by name; the landed deletion does not
  echo 4 > "$SANDBOX/wt/f"; "${g[@]}" add f; "${g[@]}" commit -q -m 'f again'
  run ahead_paths "$SANDBOX/wt" origin/main
  assert_output f
}

# ar-7881 fixtures. squash_repo: an origin with main at f's 12 lines, and the clone $SANDBOX/wt on branch feat/x.
# put <line>=<text>...: f is the lines 1 to $PUT_LINES (12), each named one replaced, staged in the clone.
squash_repo() {
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  put; "${g[@]}" commit -q -m init
  "${g[@]}" push -q origin HEAD:main 2>/dev/null
  "${g[@]}" checkout -q -b feat/x
}
put() {
  seq "${PUT_LINES:-12}" | awk -v s="$*" 'BEGIN { n = split(s, a, " "); for (i = 1; i <= n; i++) { split(a[i], kv, "="); r[kv[1]] = kv[2] } }
    { print (NR in r) ? r[NR] : $0 }' > "$SANDBOX/wt/f"
  "${g[@]}" add f
}

@test "ahead counts 0 for a squash whose base changed the next line before it and the same line after it (ar-7881)" {
  # 2026-11-28 agent-7 and agent-16: #3887 changed .local/bin/fleet-bench after the branch's commit and before squash
  # #3895, so no base commit ever gave the file HEAD's blob and the row read STALLED "1 file(s) not on the default branch".
  local g squash
  squash_repo
  put 2=b; "${g[@]}" commit -q -m 'feat f'
  # main changes line 3, inside the branch hunk's context, squash-merges the branch on top, then changes its line again
  "${g[@]}" checkout -q -b base origin/main 2>/dev/null
  put 3=x; "${g[@]}" commit -q -m 'main line 3'
  put 2=b 3=x; "${g[@]}" commit -q -m 'feat f (#9)'; squash="$("${g[@]}" rev-parse HEAD)"
  put 2=c 3=x; "${g[@]}" commit -q -m 'main line 2'
  "${g[@]}" push -q origin base:main 2>/dev/null
  "${g[@]}" checkout -q feat/x; "${g[@]}" fetch -q origin
  run ahead_paths "$SANDBOX/wt" "$squash"
  assert_output ''
  run ahead_files "$SANDBOX/wt" origin/main
  assert_output 0
  # negative control: a base that reverted the squash, though its tip still differs from the merge base, holds none of it
  "${g[@]}" checkout -q -b reverted "$squash"; "${g[@]}" revert --no-edit HEAD >/dev/null
  "${g[@]}" checkout -q feat/x
  run ahead_paths "$SANDBOX/wt" reverted
  assert_output f
  # negative control: branch work past what the squash carried still counts
  put 2=b 9=y; "${g[@]}" commit -q -m 'feat f again'
  run ahead_paths "$SANDBOX/wt" origin/main
  assert_output f
}

@test "ahead counts a file whose base made the branch's text change on another line (ar-7881)" {
  # A -U0 patch-id ignores where a hunk sits: main's ver1 -> ver2 on line 9 has the branch's patch-id for
  # line 1, though main's line 1 still reads ver1.
  local g
  squash_repo
  put 1=ver1 9=ver1; "${g[@]}" commit -q -m 'two version lines'
  "${g[@]}" push -q origin HEAD:main 2>/dev/null
  "${g[@]}" checkout -q -b base origin/main 2>/dev/null
  put 1=ver1 9=ver2; "${g[@]}" commit -q -m 'main line 9'
  "${g[@]}" push -q origin base:main 2>/dev/null
  "${g[@]}" checkout -q feat/x; "${g[@]}" fetch -q origin
  put 1=ver2 9=ver1; "${g[@]}" commit -q -m 'feat line 1'
  run ahead_paths "$SANDBOX/wt" origin/main
  assert_output f
}

@test "ahead counts 0 for a squash of a pure insertion the base had shifted down (ar-7881)" {
  # A -U0 insertion has no old line to find, so git apply puts it at its old line number; merge-file places it.
  local g
  squash_repo
  { seq 8; echo NEW; seq 9 12; } > "$SANDBOX/wt/f"; "${g[@]}" commit -q -am 'feat insert'
  "${g[@]}" checkout -q -b base origin/main 2>/dev/null
  { printf 'a\nb\nc\n'; seq 12; } > "$SANDBOX/wt/f"; "${g[@]}" commit -q -am 'main top'
  { printf 'a\nb\nc\n'; seq 8; echo NEW; seq 9 12; } > "$SANDBOX/wt/f"; "${g[@]}" commit -q -am 'feat insert (#9)'
  { printf 'a\nb\nc\n'; seq 8; echo NEW; seq 9 12; echo end; } > "$SANDBOX/wt/f"; "${g[@]}" commit -q -am 'main end'
  "${g[@]}" push -q origin base:main 2>/dev/null
  "${g[@]}" checkout -q feat/x; "${g[@]}" fetch -q origin
  run ahead_paths "$SANDBOX/wt" origin/main
  assert_output ''
}

@test "ahead counts 0 for a squash behind many base commits to its file, under pipefail (ar-7881)" {
  # fleet-sessions runs with pipefail: a reader that stopped at the squash SIGPIPEd git patch-id once the older
  # commits to the file filled its output buffer, and the landed squash read ahead.
  local g squash i
  squash_repo
  put 2=b; "${g[@]}" commit -q -m 'feat f'
  "${g[@]}" checkout -q -b base origin/main 2>/dev/null
  for i in $(seq 80); do put 12="$i"; "${g[@]}" commit -q -m "main $i"; done
  put 2=b 12=80; "${g[@]}" commit -q -m 'feat f (#9)'; squash="$("${g[@]}" rev-parse HEAD)"
  put 2=c 12=80; "${g[@]}" commit -q -m 'main line 2'
  "${g[@]}" push -q origin base:main 2>/dev/null
  "${g[@]}" checkout -q feat/x; "${g[@]}" fetch -q origin
  set -o pipefail
  run ahead_paths "$SANDBOX/wt" origin/main
  set +o pipefail
  assert_output ''
}

@test "ahead counts a mode change whose blob the base once had under another mode (ar-89)" {
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  echo 0 > "$SANDBOX/wt/f"; "${g[@]}" add f; "${g[@]}" commit -q -m init
  "${g[@]}" push -q origin HEAD:main 2>/dev/null
  "${g[@]}" checkout -q -b feat/x
  chmod +x "$SANDBOX/wt/f"; "${g[@]}" add f; "${g[@]}" commit -q -m 'f executable'
  # origin moves f away and back to the same blob, still 100644, then on again
  "${g[@]}" checkout -q -b m origin/main 2>/dev/null
  for v in 1 0 2; do echo "$v" > "$SANDBOX/wt/f"; "${g[@]}" commit -q -am "f $v"; done
  "${g[@]}" push -q origin m:main 2>/dev/null
  "${g[@]}" checkout -q feat/x; "${g[@]}" fetch -q origin
  run ahead_paths "$SANDBOX/wt" origin/main
  assert_output f
}

@test "ahead counts 0 for a submodule pin the base landed or descends from, and counts one it does not (ar-89)" {
  local g=(git -c user.email=t@t -c user.name=t -c protocol.file.allow=always)
  git init -q --bare "$SANDBOX/sub.git"; git init -q --bare "$SANDBOX/super.git"
  git clone -q "$SANDBOX/sub.git" "$SANDBOX/subw" 2>/dev/null
  "${g[@]}" -C "$SANDBOX/subw" commit -q --allow-empty -m s0; "${g[@]}" -C "$SANDBOX/subw" push -q origin HEAD:master 2>/dev/null
  git clone -q "$SANDBOX/super.git" "$SANDBOX/wt" 2>/dev/null
  local w="$SANDBOX/wt" sm="$SANDBOX/wt/External/core"
  "${g[@]}" -C "$w" commit -q --allow-empty -m init
  "${g[@]}" -C "$w" submodule -q add "$SANDBOX/sub.git" External/core 2>/dev/null
  "${g[@]}" -C "$w" commit -q -m pin; "${g[@]}" -C "$w" push -q origin HEAD:main 2>/dev/null
  # pin <msg>: a new submodule commit, pinned by the superproject's current branch
  pin() { "${g[@]}" -C "$sm" commit -q --allow-empty -m "$1"; "${g[@]}" -C "$w" add External/core; "${g[@]}" -C "$w" commit -q -m "pin $1"; }
  # the branch pins c1; origin squash-merges that pin, then pins c2 on top of it
  "${g[@]}" -C "$w" checkout -q -b feat/x
  pin c1
  "${g[@]}" -C "$w" checkout -q -b squash origin/main 2>/dev/null
  "${g[@]}" -C "$w" add External/core; "${g[@]}" -C "$w" commit -q -m 'pin c1 (#9)'
  pin c2
  "${g[@]}" -C "$w" push -q origin squash:main 2>/dev/null
  "${g[@]}" -C "$w" checkout -q feat/x; "${g[@]}" -C "$w" fetch -q origin
  [ "$("${g[@]}" -C "$w" diff --name-only origin/main HEAD)" = External/core ]   # the old read: 1
  run ahead_files "$w" origin/main
  assert_output 0
  # negative control: a pin the base neither had nor descends from still counts
  pin c3
  run ahead_paths "$w" origin/main
  assert_output External/core
  # origin pins c4 on top of c3, never c3 itself: c3 is an ancestor of the base's pin, so landed
  "${g[@]}" -C "$w" checkout -q squash
  pin c4
  "${g[@]}" -C "$w" push -q origin squash:main 2>/dev/null
  "${g[@]}" -C "$w" checkout -q feat/x; "${g[@]}" -C "$w" fetch -q origin
  run ahead_files "$w" origin/main
  assert_output 0
  # a pin moved back below the merge base's is the branch's change, though the base descends from it
  "${g[@]}" -C "$w" merge -q -m 'take main' origin/main                 # the merge base now pins c4
  "${g[@]}" -C "$w" checkout -q squash
  pin c5
  "${g[@]}" -C "$w" push -q origin squash:main 2>/dev/null
  "${g[@]}" -C "$w" checkout -q feat/x; "${g[@]}" -C "$w" fetch -q origin
  git -C "$sm" checkout -q --detach HEAD~3                                # c2, an ancestor of c4 and c5
  "${g[@]}" -C "$w" add External/core; "${g[@]}" -C "$w" commit -q -m 'pin back to c2'
  run ahead_paths "$w" origin/main
  assert_output External/core
}

@test "end to end: a squash-merged branch whose tree equals origin/main is not files with no PR (ar-225)" {
  # 2026-10-27 agent-14 after PR 982 read STALLED "N commits ahead, no PR" (now "N file(s) not on
  # the default branch"): its commits were not on main, but their content was, squash-merged as one
  # new commit. ahead_files compares content since #519; this pins it from git facts to the bucket.
  landed_fixture
  rm "$LEDGER_DIR/prs.tsv"   # the PR is not found by branch, the case the report hit
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  echo 1 > "$SANDBOX/wt/f"; "${g[@]}" add f; "${g[@]}" commit -q -m 'add f'
  echo 2 > "$SANDBOX/wt/f"; "${g[@]}" commit -q -am 'edit f'
  # origin squash-merges the branch as one commit of its own
  "${g[@]}" checkout -q -b squash origin/main 2>/dev/null
  echo 2 > "$SANDBOX/wt/f"; "${g[@]}" add f; "${g[@]}" commit -q -m 'add f (#982)'
  "${g[@]}" push -q origin squash:main 2>/dev/null
  "${g[@]}" checkout -q feat/x
  "${g[@]}" fetch -q origin
  [ "$("${g[@]}" rev-list --count origin/main..HEAD)" -eq 3 ]
  [ "$("${g[@]}" rev-parse 'HEAD^{tree}')" = "$("${g[@]}" rev-parse 'origin/main^{tree}')" ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .reason <<<"$output")" = 'clean, nothing on the branch, next phase: Phase 2: rollout' ]
  # main moves on past the squash: the files main changed are not the branch's
  "${g[@]}" checkout -q squash
  echo m > "$SANDBOX/wt/m"; "${g[@]}" add m; "${g[@]}" commit -q -m 'other work (#983)'
  "${g[@]}" push -q origin squash:main 2>/dev/null
  "${g[@]}" checkout -q feat/x
  "${g[@]}" fetch -q origin
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .reason <<<"$output")" = 'clean, nothing on the branch, next phase: Phase 2: rollout' ]
  # negative control: content the base lacks still counts
  echo 3 > "$SANDBOX/wt/g"; "${g[@]}" add g; "${g[@]}" commit -q -m 'add g'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .reason <<<"$output")" = '1 file(s) not on the default branch, no PR' ]
}

@test "end to end: a fleet worker's row carries its checkout's git facts, so its merged PR reads DONE, not CHAT (ar-3358)" {
  landed_fixture
  worker_ssh

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  # The worker read its checkout (here the same wt) and this machine's clone of its repo found the PR.
  # Its plan file is on the worker, so the row has none: the merged PR is the whole of its work.
  local w; w="$(jq -c 'select(.host == "razer-laptop")' <<<"$output")"
  assert_equal "$(jq -r '[.bucket, .branch, .pr, .pr_state] | join(" ")' <<<"$w")" 'DONE feat/x 875 MERGED'
  # A dirty file the session edited on the worker (wt is a main checkout, so only its edits count) is
  # its own: STALLED, with the file named.
  echo x > "$SANDBOX/wt/left.txt"
  cat > "$SANDBOX/remote-bin/agent-panel" <<SH
#!/usr/bin/env bash
"$SANDBOX/remote-panel" "\$@" | jq -c --arg f "$SANDBOX/wt/left.txt" '. + {edited_files: [\$f]}'
SH
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_equal "$(jq -r 'select(.host == "razer-laptop") | .bucket + " " + .reason' <<<"$output")" 'STALLED PR #875 merged, 1 dirty file(s) left (left.txt)'
  rm "$SANDBOX/wt/left.txt"
  # A worker that sent no git facts (its panel alone) is a read with a gap the pass names.
  printf '#!/usr/bin/env bash\nexec %q\n' "$SANDBOX/remote-panel" > "$SANDBOX/bin/ssh"
  FLEET_STATE_FILE="$SANDBOX/state.json" run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_equal "$(jq -r '.unreadable | index("git facts on razer-laptop") != null' "$SANDBOX/state.json")" true
}

@test "worker_git_facts: HEAD is out of its PR only with commits no remote holds; a repo with no clone here is a gap" {
  CACHE="$SANDBOX/pass"; mkdir -p "$CACHE"
  local row='{"host":"w1","git":{"in":1,"main":"%s","origin":"%s","branch":"feat/x","head":"%s","upstream":"feat/x","unpushed":%s,"ahead":2,"dirty":[]}}'
  git init -q --bare "$SANDBOX/origin.git"
  git clone -q "$SANDBOX/origin.git" "$SANDBOX/wt" 2>/dev/null
  printf 'feat/x\t9\tOPEN\tPASS\toid-pr\n' > "$LEDGER_DIR/prs.tsv"
  # The PR head moved on and nothing on HEAD is unpushed: HEAD is in the PR.
  run worker_git_facts "$(printf "$row" "$SANDBOX/wt" "$SANDBOX/origin.git" oid-old 0)" "$SANDBOX/wt" -
  assert_output '1 0 2 9 OPEN PASS 1 feat/x - - - oid-pr -'
  # Commits on HEAD no remote holds, and HEAD is not the PR head: commits after the PR.
  run worker_git_facts "$(printf "$row" "$SANDBOX/wt" "$SANDBOX/origin.git" oid-new 2)" "$SANDBOX/wt" -
  assert_output '1 0 2 9 OPEN PASS 0 feat/x - - - oid-pr -'
  # No clone of its repo here: no PR, and the pass names the gap.
  run worker_git_facts "$(printf "$row" "$SANDBOX/wt" "$SANDBOX/other.git" oid-new 0)" - -
  assert_output '1 0 2 - - - 1 feat/x - - - - -'
  grep -qxF "PR store for $SANDBOX/other.git (no clone here)" "$CACHE/unreadable"
  run worker_clone "$SANDBOX/wt" "$SANDBOX/other.git"
  assert_output ''
  run worker_clone "$SANDBOX/wt" "$SANDBOX/origin.git"
  assert_output "$SANDBOX/wt"
  # The same repo spelled another way on the worker is still this clone's.
  git -C "$SANDBOX/wt" remote set-url origin https://github.com/o/r.git
  run worker_clone "$SANDBOX/wt" git@github.com:o/r
  assert_output "$SANDBOX/wt"
  run worker_clone "$SANDBOX/wt" git@github.com:o/other
  assert_output ''
  # A row jq cannot read is a read with a gap, never a checkout outside git.
  run worker_git_facts 'not json' "$SANDBOX/wt" -
  assert_output '0 0 0 - - - 1 - - - - - -'
  # A checkout with no commit has no PR: never this clone's HEAD and its PR in its place.
  git -C "$SANDBOX/wt" remote set-url origin "$SANDBOX/origin.git"
  run worker_git_facts "$(printf "$row" "$SANDBOX/wt" "$SANDBOX/origin.git" '' 0)" "$SANDBOX/wt" -
  assert_output '1 0 2 - - - 1 feat/x - - - - -'
  # A HEAD this clone has was pushed, so commits the worker's remote refs lack are not after the PR.
  git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t commit -q --allow-empty -m c1
  run worker_git_facts "$(printf "$row" "$SANDBOX/wt" "$SANDBOX/origin.git" "$(git -C "$SANDBOX/wt" rev-parse HEAD)" 2)" "$SANDBOX/wt" -
  assert_output '1 0 2 9 OPEN PASS 1 feat/x - - - oid-pr -'
}

@test "end to end: a merged PR in an idle worktree comes out LANDED with its fact" {
  landed_fixture

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .fact <<<"$output")" = 'LANDED PR #875 merged, tree clean, next phase: Phase 2: rollout @feat/x' ]
  [ "$(jq -r .nudged <<<"$output")" = false ]
  [ "$(jq -r .pane <<<"$output")" = %7 ]

  # The table of a full pass (--fresh): bucket heading, then the reason as the last column with no pane glued on.
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_line --index 0 LANDED
  assert_line --index 1 --regexp '^  s1:1 +feat/x +875 +60m  PR #875 merged, tree clean, next phase: Phase 2: rollout$'

  "$REPO_ROOT/.local/bin/fleet-sessions" mark sid-9 'LANDED PR #875 merged, tree clean, next phase: Phase 2: rollout @feat/x'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .nudged <<<"$output")" = true ]
  [ "$(jq -r .escalated <<<"$output")" = false ]
  "$REPO_ROOT/.local/bin/fleet-sessions" escalate sid-9 'LANDED PR #875 merged, tree clean, next phase: Phase 2: rollout @feat/x'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .escalated <<<"$output")" = true ]
  [ "$(jq -r .nudged <<<"$output")" = true ]
}

@test "end to end: a reused slot branch reads the PR that holds its HEAD, not an older closed PR of the same name (2026-11-07)" {
  landed_fixture
  local oid old="1111111111111111111111111111111111111111"
  oid="$(git -C "$SANDBOX/wt" rev-parse HEAD)"
  # gh lists newest first: #1500 went out on another head branch, #1490 is an older closed PR of this branch's name
  gh_script 'exit 1'; printf 'all-sources-p5-scoring\t1500\tMERGED\tPASS\t%s\nfeat/x\t1490\tCLOSED\tPASS\t%s\n' "$oid" "$old" > "$LEDGER_DIR/prs.tsv"

  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = LANDED ]
  [ "$(jq -r .fact <<<"$output")" = 'LANDED PR #1500 merged, tree clean, next phase: Phase 2: rollout @feat/x' ]

  # with no PR holding HEAD, the closed one of the same name is old: it is not the blocker
  gh_script 'exit 1'; printf 'feat/x\t1490\tCLOSED\tPASS\t%s\n' "$old" > "$LEDGER_DIR/prs.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [[ "$(jq -r .fact <<<"$output")" != *'closed without merging'* ]]
}

@test "end to end: a deployed checkout off main is one CHECKOUT row naming its actor, not a STALLED row per session" {
  # 2026-11-06: ~/.dotfiles sat detached on an unmerged branch and all 16 sessions there read
  # "9 file(s) not on the default branch" while the fault itself was on no row at all.
  export DOTFILES="$SANDBOX/dots"
  local c="git -c user.name=t -c user.email=t@t"
  git init -q --bare "$SANDBOX/o.git"
  git clone -q "$SANDBOX/o.git" "$DOTFILES" 2>/dev/null
  $c -C "$DOTFILES" commit -q --allow-empty -m init
  git -C "$DOTFILES" branch -M main
  git -C "$DOTFILES" push -q origin main 2>/dev/null
  git -C "$DOTFILES" switch -q -c fix/x
  echo x > "$DOTFILES/f"; git -C "$DOTFILES" add f; $c -C "$DOTFILES" commit -q -m 'x'
  git -C "$DOTFILES" push -q origin fix/x 2>/dev/null
  git -C "$DOTFILES" switch -q main
  git -C "$DOTFILES" fetch -q origin
  panel "$DOTFILES"
  gh_script 'exit 1'

  # negative control: on main there is no row
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ -z "$(jq -c 'select(.bucket == "CHECKOUT")' <<<"$output")" ]

  git -C "$DOTFILES" checkout -q --detach origin/fix/x
  # negative control: nothing recorded this HEAD
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  assert_output --partial 'moved by an unrecorded actor'

  mkdir -p "$FLEET_SHEPHERD_DIR"
  printf '1\t%s\t%s\tsession abcdef01 git<-claude\n' "$DOTFILES" "$(git -C "$DOTFILES" rev-parse HEAD)" > "$FLEET_SHEPHERD_DIR/checkout-moves.tsv"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  row="$(jq -c 'select(.bucket == "CHECKOUT")' <<<"$output")"
  session="$(jq -c 'select(.session_id == "sid-9")' <<<"$output")"
  [ "$(jq -r .target <<<"$row")" = dots ]
  [ "$(jq -r .escalated <<<"$row")" = true ]
  [ "$(jq -r .fact <<<"$row")" = "CHECKOUT dots @$(git -C "$DOTFILES" rev-parse --short=12 HEAD)" ]
  jq -r .reason <<<"$row" | grep -q "dots checkout on origin/fix/x since .*, moved by session abcdef01 git<-claude: stowed scripts run it, git -C $DOTFILES switch main"
  [ "$(jq -r .ahead <<<"$session")" = 0 ]
  [[ "$(jq -r .reason <<<"$session")" != *"not on the default branch"* ]]

  # the table and the state document carry it once, outside sessions
  run "$REPO_ROOT/.local/bin/fleet-sessions" --fresh
  assert_success
  assert_line CHECKOUT
  export FLEET_STATE_FILE="$SANDBOX/state.json"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --write
  assert_success
  [ "$(jq '[.sessions[] | select(.bucket == "CHECKOUT")] | length' "$FLEET_STATE_FILE")" = 0 ]
  [ "$(jq -r '.main[] | select(.id == "checkout-dots") | .escalated' "$FLEET_STATE_FILE")" = true ]

  # a session's cwd is a real path, so $DOTFILES reaching the checkout by a symlink still matches it
  ln -s "$DOTFILES" "$SANDBOX/dots-link"
  DOTFILES="$SANDBOX/dots-link" run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r 'select(.session_id == "sid-9") | .ahead' <<<"$output")" = 0 ]
}

@test "superseded_here: only a done-ok item whose merged commits changed every ahead path (ar-5157)" {
  superseded_fixture
  local q before after
  q="$(jq -nc --arg m "$MERGED_SHA" '{slug: "s", state: "done", status: "ok", outcome: "landed", merged: $m}')"
  after=$(( $(git -C "$SANDBOX/other" log -1 --format=%ct HEAD) + 60 )); before=$(( after - 120 ))
  run superseded_here "$q" s "$SANDBOX/wt" f "$before"; assert_success
  run superseded_here "$q" s "$SANDBOX/wt" f "$after"; assert_failure
  run superseded_here "$q" s "$SANDBOX/wt" f ''; assert_failure
  run superseded_here "$q" s "$SANDBOX/wt" "$(printf 'f\ng')" "$before"; assert_failure
  run superseded_here "$q" s "$SANDBOX/wt" '' "$before"; assert_failure
  run superseded_here "$q" s - f "$before"; assert_failure
  run superseded_here "$(jq -c '.status = "failed" | .outcome = "failed"' <<<"$q")" s "$SANDBOX/wt" f "$before"; assert_failure
  run superseded_here "$(jq -c 'del(.merged)' <<<"$q")" s "$SANDBOX/wt" f "$before"; assert_failure
  run superseded_here "$q" other "$SANDBOX/wt" f "$before"; assert_failure
}

@test "end to end: a clean session reads its queue item from any state, and a removed worktree is DONE" {
  clean_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = CHAT ]
  # requeued: the item keeps naming this tmux session
  queue_item queued lab:s1
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'clean, nothing on the branch, no plan file, its item fix-wave-save moved on (queued)' ]
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .finished <<<"$output")" = true ]
  [ "$(jq -r .dispatch <<<"$output")" = null ]
  # running here with nothing on the branch: the session's to pick up
  rm -r "$HOME/.agent/queue/queued"; queue_item running lab:s1
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'clean, nothing on the branch, no plan file, its item fix-wave-save is running here' ]
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  # done in another session, this one among its sessions
  rm -r "$HOME/.agent/queue/running"; local d; d="$HOME/.agent/queue/done/$(date +%F)"
  mkdir -p "$d"
  printf 'slug: fix-wave-save\nproject: apociseum\nmode: oneshot\npriority: high\nfrom: human\nagent: claude\nqueued: 2026-11-03T10:00:00Z\nsession: lab:s2\nsessions: sid-1 sid-9\nfinished: %s\n---\nfix wave save\n' \
    "$(date -u +%FT%TZ)" > "$d/20261103-100000-fix-wave-save.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'clean, nothing on the branch, no plan file, its item fix-wave-save moved on (done)' ]
  # a reaped worktree
  rm -r "$d"; rm -rf "$SANDBOX/wt"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'its worktree was removed' ]
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r '.blockers | length' <<<"$output")" = 0 ]
}

@test "end to end: in a main checkout only the session's own edits are its dirt; in a worktree all are" {
  landed_fixture
  phases_plan '- [x] Phase 1: fleet-sessions (#875)'
  echo 'human edit' > "$SANDBOX/wt/look-and-feel.conf"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = DONE ]

  panel "$SANDBOX/wt" "$SANDBOX/plan.md" "[\"$SANDBOX/wt/look-and-feel.conf\"]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .reason <<<"$output")" = 'PR #875 merged, 1 dirty file(s) left (look-and-feel.conf)' ]

  # the same dirt in a worktree under ~/.worktrees is the session's, whoever edited it
  mkdir -p "$HOME/.worktrees"
  git -C "$SANDBOX/wt" checkout -q --detach
  git -C "$SANDBOX/wt" worktree add -q "$HOME/.worktrees/wt-x" feat/x
  echo 'human edit' > "$HOME/.worktrees/wt-x/look-and-feel.conf"
  panel "$HOME/.worktrees/wt-x" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -c '[.dirty, .blockers]' <<<"$output")" = '[1,["1 dirty file(s) (look-and-feel.conf)"]]' ]
}

@test "end to end: a same-pin submodule cloned without checkout reads clean and DONE (ar-1057)" {
  empty_submodule_fixture
  [ "$(git -C "$EMPTY_WT/External/asset library" status --porcelain)" = 'D  asset.txt' ]
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  assert_equal "$(jq -c '[.dirty, .bucket, .finished, .blockers]' <<<"$output")" '[0,"DONE",true,[]]'
  # The shared-checkout attribution path uses the same filter.
  ln -s "$EMPTY_WT" "$SANDBOX/shared"
  run dirty_paths "$SANDBOX/shared" "$EMPTY_WT/External/asset library"
  assert_output ''
}

@test "empty submodule filtering preserves working files, indexed deletions, and changed pins" {
  empty_submodule_fixture
  local sub="$EMPTY_WT/External/asset library"
  echo new > "$sub/new.txt"
  run dirty_paths "$EMPTY_WT" ''
  assert_output 'External/asset library'
  rm "$sub/new.txt"
  # An index populated by checkout makes missing working files a real deletion.
  git -C "$sub" read-tree HEAD
  run dirty_paths "$EMPTY_WT" ''
  assert_output 'External/asset library'
  # An emptied index at the pin (`git rm -r .`) is a real deletion too: the index file exists.
  git -C "$sub" read-tree --empty
  run dirty_paths "$EMPTY_WT" ''
  assert_output 'External/asset library'
  git -C "$sub" -c user.email=t@t -c user.name=t commit -q --allow-empty -m next
  # A commit no remote holds is the session's own, staged or not (ar-4016 skips only a pushed one).
  run dirty_paths "$EMPTY_WT" ''
  assert_output 'External/asset library'
  git -C "$EMPTY_WT" add 'External/asset library'
  run dirty_paths "$EMPTY_WT" ''
  assert_output 'External/asset library'
}

@test "end to end: a session on main whose PRs in two repos merged from worktrees reads them merged and finished (ar-291)" {
  # 2026-11-05 hub/dotfiles:8 sat on main with #920 and private #402 merged, and its row read
  # nothing merged: no branch PR, finished false, LANDED, so /wind-down auto would have refused.
  landed_fixture
  export XDG_CACHE_HOME="$SANDBOX/xdg" # the sibling PR view cache stays in the sandbox
  git -C "$SANDBOX/wt" checkout -q -B main origin/main
  : > "$LEDGER_DIR/prs.tsv"
  pr_transcript "$SANDBOX/t.jsonl"
  printf -- '-\t7\tMERGED\tPASS\t-\t-\t2026-11-05T15:30:00Z\n' > "$LEDGER_DIR/prs_o_one.tsv"
  printf -- '-\t9\tMERGED\tPASS\t-\t-\t2026-11-05T15:37:35Z\n' > "$LEDGER_DIR/prs_o_two.tsv"
  phases_plan '- [x] Phase 1: queue cards (#7)' '- [x] Phase 2: docs (o/two #9)'
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl" panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -c '[.bucket, .branch, .pr, .finished, .blockers, .close.verdict]' <<<"$output")" = '["DONE","main","-",true,[],"now"]' ]
  [ "$(jq -r .reason <<<"$output")" = 'clean, nothing on the branch, its PRs #7,#9 merged, all 2 phases done' ]
  # with no plan file the merged PRs alone decide: DONE, never the human's CHAT
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl" panel "$SANDBOX/wt"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -c '[.bucket, .finished, .blockers, .close.verdict]' <<<"$output")" = '["DONE",true,[],"now"]' ]
  [ "$(jq -r .reason <<<"$output")" = 'clean, nothing on the branch, its PRs #7,#9 merged, no plan file, its PR landed' ]
  # negative control, the plan back: one still open is the row's PR (sibling_pr), unlanded, so not finished
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl" panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  printf -- '-\t7\tOPEN\tPASS\t-\t-\n' > "$LEDGER_DIR/prs_o_one.tsv"
  gh_script "$(printf 'case "$*" in api*) echo "[]" ;; *"pr view 7 --repo o/one"*) echo %q ;; *) exit 1 ;; esac' \
    '{"headRefOid":"feedface0000beef","statusCheckRollup":[{"conclusion":"SUCCESS"}]}')"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -c '[.bucket, .pr, .finished, .blockers]' <<<"$output")" = '["STALLED","7",false,["PR o/one#7 open, CI PASS"]]' ]
  [ "$(jq -r .close.verdict <<<"$output")" = keep ]
  [ "$(jq -r .reason <<<"$output")" = 'PR o/one#7 green, not merged' ]
}

@test "end to end: edits in other worktrees block a clean cwd from reading LANDED or finished" {
  landed_fixture
  gh_script 'exit 0'
  mkdir -p "$HOME/.worktrees"
  local other="$HOME/.worktrees/other work" unrelated="$HOME/.worktrees/unrelated"
  git -C "$SANDBOX/wt" worktree add -q -b other "$other" origin/main
  git -C "$SANDBOX/wt" worktree add -q -b unrelated "$unrelated" origin/main
  echo unfinished > "$other/new.txt"
  echo someone-else > "$unrelated/theirs.txt"
  panel "$SANDBOX/wt" "$SANDBOX/plan.md" "[\"$other/new.txt\"]"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .finished <<<"$output")" = false ]
  assert_output --partial 'new.txt'
  assert_output --partial 'other work'
  refute_output --partial 'clean, nothing on the branch'

  # Committing the edit still leaves work to land, even with all plan phases ticked.
  git -C "$other" add new.txt
  git -C "$other" -c user.email=t@t -c user.name=t commit -qm unfinished
  phases_plan '- [x] Phase 1: done'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .finished <<<"$output")" = false ]
  assert_output --partial 'not on the default branch'

  # Once the content lands, the unrelated sibling's dirt must not hold this session.
  git -C "$SANDBOX/wt" update-ref refs/remotes/origin/main "$(git -C "$other" rev-parse HEAD)"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  [ "$(jq -r .finished <<<"$output")" = true ]
}

@test "a merged edited worktree suspected of turning main red blocks completion" {
  git init -q "$SANDBOX/other"
  git_facts() { echo '1 0 0 9 MERGED PASS 1 branch 0 no - - -'; }
  main_health() { printf 'RED\tTests (#9), Release builds (#8)\tdeadbeef\n'; }
  main_blame() { [ "$2" = 9 ] && echo 'Tests (#9)'; }
  run edited_work_blockers "$SANDBOX" "$SANDBOX/other/file"
  assert_success
  assert_output --partial 'STALLED unlanded work in'
  assert_output --partial 'nightly red after PR #9: Tests (#9)'
  refute_output --partial 'Release builds'
  # a red whose range does not name the merged PR blames nothing on it (ar-3985)
  main_blame() { return 1; }
  run edited_work_blockers "$SANDBOX" "$SANDBOX/other/file"
  refute_output --partial 'nightly red'
}

@test "edited work waiting for CI stays WORKING, but a stalled sibling takes priority" {
  local a="$SANDBOX/a" b="$SANDBOX/b"
  git init -q "$a"; git init -q "$b"
  git_facts() {
    if [ "$1" = "$SANDBOX/a" ]; then echo '1 0 1 9 OPEN PENDING 1 branch 0 no - - -'
    else echo '1 1 0 - - - 1 branch 0 no - - changed.txt'; fi
  }
  run edited_work_blockers "$SANDBOX" "$a/file"
  assert_success
  assert_output "WORKING unlanded work in $a: PR #9 open, CI PENDING"
  run edited_work_blockers "$SANDBOX" "$(printf '%s\n' "$a/file" "$b/file")"
  assert_success
  assert_output --partial 'STALLED unlanded work in'
}

@test "edited work blockers inspect every edited repository once and skip the cwd and missing trees" {
  local a="$SANDBOX/a" b="$SANDBOX/b" cwd="$SANDBOX/cwd"
  git init -q "$a"; git init -q "$b"; git init -q "$cwd"
  mkdir -p "$a/sub"
  git_facts() {
    printf '%s\n' "$1" >> "$SANDBOX/visited"
    echo '1 1 0 - - - 1 branch 0 no - - changed.txt'
  }
  run edited_work_blockers "$cwd" "$(printf '%s\n' "$a/sub/one" "$a/sub/two" "$b/deleted/sub/file" "$cwd/ours" "$SANDBOX/gone/file")"
  assert_success
  assert_output --partial "$a: 1 dirty file(s) (changed.txt), no PR"
  assert_output --partial "$b: 1 dirty file(s) (changed.txt), no PR"
  [ "$(wc -l < "$SANDBOX/visited")" = 2 ]
}

@test "edited work blockers skip the notes vault, the other store-sync store" {
  local a="$SANDBOX/a" notes="$SANDBOX/notes" cwd="$SANDBOX/cwd"
  git init -q "$a"; git init -q "$notes"; git init -q "$cwd"
  git_facts() {
    printf '%s\n' "$1" >> "$SANDBOX/visited"
    echo '1 1 0 - - - 1 branch 0 no - - changed.txt'
  }
  NOTES_STORE="$notes" run edited_work_blockers "$cwd" "$(printf '%s\n' "$notes/lab/x.md" "$a/file")"
  assert_success
  assert_output --partial "$a: 1 dirty file(s)"
  refute_output --partial "$notes"
  [ "$(cat "$SANDBOX/visited")" = "$a" ]
  # Negative control: with the vault pointed elsewhere, the same dirt is unlanded work.
  rm "$SANDBOX/visited"
  NOTES_STORE="$SANDBOX/elsewhere" run edited_work_blockers "$cwd" "$notes/lab/x.md"
  assert_output --partial "$notes: 1 dirty file(s)"
}

@test "edited work blockers skip the agent store, which store-sync lands on its own" {
  local a="$SANDBOX/a" store="$SANDBOX/store" cwd="$SANDBOX/cwd"
  git init -q "$a"; git init -q "$store"; git init -q "$cwd"
  git_facts() {
    printf '%s\n' "$1" >> "$SANDBOX/visited"
    echo '1 1 0 - - - 1 branch 0 no - - changed.txt'
  }
  NOTES_STORE="$SANDBOX/none" AGENT_STORE="$store" run edited_work_blockers "$cwd" "$(printf '%s\n' "$store/lessons/x.md" "$a/file")"
  assert_success
  assert_output --partial "$a: 1 dirty file(s)"
  refute_output --partial "$store"
  [ "$(cat "$SANDBOX/visited")" = "$a" ]
  # Negative control: with the store pointed elsewhere, the same dirt is unlanded work.
  rm "$SANDBOX/visited"
  NOTES_STORE="$SANDBOX/none" AGENT_STORE="$SANDBOX/elsewhere" run edited_work_blockers "$cwd" "$store/lessons/x.md"
  assert_output --partial "$store: 1 dirty file(s)"
}

@test "end to end: a session whose cwd is the agent store has nothing to land there (ar-3883)" {
  # A file it edited in ~/.agent, and store-sync's commit of it, read as this session's "dirty
  # file(s)" and "file(s) not on the default branch, no PR", so a session there never closed.
  clean_fixture
  phases_plan '- [x] Phase 1: notes'
  panel "$SANDBOX/wt" "$SANDBOX/plan.md" "[\"$SANDBOX/wt/synced\"]"
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  "${g[@]}" checkout -q -B main origin/main 2>/dev/null
  echo x > "$SANDBOX/wt/synced"; "${g[@]}" add synced; "${g[@]}" commit -q -m 'store-sync, not pushed yet'
  echo y >> "$SANDBOX/wt/synced"
  local store
  for store in AGENT_STORE_DIR NOTES_DIR; do
    run env NOTES_DIR="$SANDBOX/none" AGENT_STORE_DIR="$SANDBOX/none" "$store=$SANDBOX/wt" "$REPO_ROOT/.local/bin/fleet-sessions" --json
    assert_success
    [ "$(jq -r .bucket <<<"$output")" = DONE ]
    [ "$(jq -r .finished <<<"$output")" = true ]
    [ "$(jq -c .blockers <<<"$output")" = '[]' ]
  done
  # A store inside a bigger checkout is not that checkout: its work is still the session's.
  mkdir -p "$SANDBOX/wt/sub"
  NOTES_DIR="$SANDBOX/none" AGENT_STORE_DIR="$SANDBOX/wt/sub" run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  # Negative control: the same checkout outside the store is this session's unlanded work.
  NOTES_DIR="$SANDBOX/none" AGENT_STORE_DIR="$SANDBOX/none" run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r '.blockers | join("; ")' <<<"$output")" = "1 dirty file(s) (synced), no PR; 1 file(s) not on the default branch, no PR" ]
}

@test "default_base: a Forgejo-canonical checkout reads its forgejo remote, not the GitHub mirror origin (ar-2583)" {
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  git init -q --bare "$SANDBOX/gh-mirror.git"
  git init -q --bare "$SANDBOX/fj.git"
  git clone -q "$SANDBOX/gh-mirror.git" "$SANDBOX/wt" 2>/dev/null
  "${g[@]}" commit -q --allow-empty -m init
  "${g[@]}" push -q origin HEAD:master 2>/dev/null
  # the merge landed on Forgejo; the mirror has not run, so origin/master still lacks it
  "${g[@]}" remote add forgejo "$SANDBOX/fj.git"
  "${g[@]}" commit -q --allow-empty -m merged
  "${g[@]}" push -q forgejo HEAD:master 2>/dev/null
  "${g[@]}" fetch -q forgejo; "${g[@]}" remote set-head forgejo master; "${g[@]}" remote set-head origin master
  gh_script 'exit 1'
  export SO_FORGEJO_HOSTS="fj.example"
  CACHE="$SANDBOX/pass"; MAIN_CACHE="$SANDBOX/main"; mkdir -p "$CACHE"
  "${g[@]}" remote set-url forgejo "https://fj.example/o/r.git"

  # NEGATIVE CONTROL: with no mirror marker the checkout is not Forgejo-canonical, so origin it is
  run default_base "$SANDBOX/wt"
  assert_output origin/master
  rm -f "$CACHE"/*

  mkdir -p "$SANDBOX/wt/.forgejo/workflows"; touch "$SANDBOX/wt/.forgejo/workflows/mirror-to-github.yaml"
  run canonical_remote "$SANDBOX/wt"
  assert_output forgejo
  run default_base "$SANDBOX/wt"
  assert_output forgejo/master
  # offline, with no HEAD symref on the forgejo remote (git remote add sets none): its own master names the branch
  rm -f "$CACHE"/base_*; git -C "$SANDBOX/wt" symbolic-ref --delete refs/remotes/forgejo/HEAD
  run default_base "$SANDBOX/wt"
  assert_output forgejo/master
  # GitHub's answer is kept per remote, so a clone without the forgejo remote never reads forgejo/<b>
  rm -f "$CACHE"/base_*
  gh_script 'case "$1" in repo) echo master ;; esac'
  run default_base "$SANDBOX/wt"
  assert_output forgejo/master
  [ "$(cat "$MAIN_CACHE"/base_*_forgejo)" = forgejo/master ]
  [ -z "$(ls "$MAIN_CACHE" | grep -v '_forgejo$')" ]
  # fetch_once fetches the canonical remote: a tip pushed to forgejo alone arrives
  # (canonical_remote is already answered for this pass, so the remote may point at the bare repo meanwhile)
  "${g[@]}" remote set-url forgejo "$SANDBOX/fj.git"
  "${g[@]}" commit -q --allow-empty -m later; "${g[@]}" push -q forgejo HEAD:master 2>/dev/null
  "${g[@]}" update-ref -d refs/remotes/forgejo/master
  FLEET_FETCH=1 fetch_once "$SANDBOX/wt"
  git -C "$SANDBOX/wt" rev-parse -q --verify refs/remotes/forgejo/master >/dev/null
}

@test "git_facts: a Forgejo-canonical branch squash-merged, its file rewritten on master since, reads its merged PR from Forgejo (ar-2587)" {
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  git init -q --bare "$SANDBOX/gh-mirror.git"; git init -q --bare "$SANDBOX/fj.git"
  git clone -q "$SANDBOX/gh-mirror.git" "$SANDBOX/wt" 2>/dev/null
  "${g[@]}" remote add forgejo "$SANDBOX/fj.git"
  mkdir -p "$SANDBOX/wt/.forgejo/workflows"; touch "$SANDBOX/wt/.forgejo/workflows/mirror-to-github.yaml"
  printf 'a\nb\nc\n' > "$SANDBOX/wt/site.yml"
  "${g[@]}" add .forgejo site.yml; "${g[@]}" commit -q -m init; "${g[@]}" push -q forgejo HEAD:master 2>/dev/null
  # the branch changes site.yml; master changes the same line and another, Forgejo squash-merges the branch as
  # #1084 with the line resolved (a blob and a diff the branch never had, so neither ar-89's blob match nor
  # ar-7881's patch-id finds it), then master rewrites the file
  "${g[@]}" checkout -q -b fix/pxe
  printf 'pxe\nb\nc\n' > "$SANDBOX/wt/site.yml"; "${g[@]}" commit -q -am 'pxe'
  local head; head="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" checkout -q -b m HEAD~1
  printf 'a0\nb\nhost\n' > "$SANDBOX/wt/site.yml"; "${g[@]}" commit -q -am 'host (#1083)'
  printf 'pxe\nb\nhost\n' > "$SANDBOX/wt/site.yml"; "${g[@]}" commit -q -am 'pxe (#1084)'
  echo 2 > "$SANDBOX/wt/site.yml"; "${g[@]}" commit -q -am 'later (#1090)'
  # the mirror has run too, so origin/master is the same tip
  "${g[@]}" push -q forgejo m:master 2>/dev/null; "${g[@]}" push -q origin m:master 2>/dev/null
  "${g[@]}" checkout -q fix/pxe
  "${g[@]}" fetch -q forgejo; "${g[@]}" fetch -q origin
  "${g[@]}" remote set-head forgejo master; "${g[@]}" remote set-head origin master
  "${g[@]}" remote set-url forgejo "https://fj.example/o/r.git"
  gh_script 'exit 1'
  export SO_FORGEJO_HOSTS="fj.example"
  CACHE="$SANDBOX/pass"; MAIN_CACHE="$SANDBOX/main"; mkdir -p "$CACHE"
  # the store holds the PR under its Forgejo name only; the GitHub mirror lists none
  printf 'fix/pxe\t1084\tMERGED\tPASS\t%s\t-\t2026-11-17T01:01:08Z\n' "$head" > "$LEDGER_DIR/prs_fj.example_o_r.tsv"
  touch "$LEDGER_DIR/prs.tsv"
  # the file differs from the master tip, so ahead alone would call it unlanded
  run ahead_files "$SANDBOX/wt" forgejo/master
  assert_output 1
  run git_facts "$SANDBOX/wt"; local f; read -r -a f <<<"$output"
  [ "${f[2]} ${f[3]} ${f[4]} ${f[6]}" = "1 1084 MERGED 1" ]
  grep -qx 'prs fj.example/o/r --checks' "$LEDGER_DIR/calls"
  run work_blockers '' idle 0 0 0 30 "${f[@]:0:7}" - 1/1 - "${f[9]}" -
  assert_output ''
  # NEGATIVE CONTROL: without the mirror marker the checkout lands on origin, the GitHub mirror,
  # whose PR list lacks #1084, so the same tree is unlanded with no PR
  # (a fetched Forgejo branch with the marker counts too, hc-1694, so the control drops that ref)
  rm "$SANDBOX/wt/.forgejo/workflows/mirror-to-github.yaml"
  "${g[@]}" remote set-head forgejo -d; "${g[@]}" update-ref -d refs/remotes/forgejo/master
  rm -rf "$CACHE" "$MAIN_CACHE"; mkdir -p "$CACHE"
  run git_facts "$SANDBOX/wt"; read -r -a f <<<"$output"
  [ "${f[2]} ${f[3]}" = "1 -" ]
  run work_blockers '' idle 0 0 0 30 "${f[@]:0:7}" - 1/1 - "${f[9]}" -
  assert_output --partial 'not on the default branch, no PR'
}

@test "branch_runs and main_health read a Forgejo-canonical checkout's run ledger under its Forgejo repo, not origin (ar-2727)" {
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t) green red
  git init -q --bare "$SANDBOX/gh-mirror.git"; git init -q --bare "$SANDBOX/fj.git"
  git clone -q "$SANDBOX/gh-mirror.git" "$SANDBOX/wt" 2>/dev/null
  "${g[@]}" remote add forgejo "$SANDBOX/fj.git"
  mkdir -p "$SANDBOX/wt/.forgejo/workflows"; touch "$SANDBOX/wt/.forgejo/workflows/mirror-to-github.yaml"
  "${g[@]}" add .forgejo; "${g[@]}" commit -q -m init; green="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" commit -q --allow-empty -m 'feat: x (#7)'; red="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" push -q forgejo HEAD:master 2>/dev/null; "${g[@]}" push -q origin HEAD:master 2>/dev/null
  "${g[@]}" fetch -q forgejo; "${g[@]}" fetch -q origin
  "${g[@]}" remote set-head forgejo master; "${g[@]}" remote set-head origin master
  "${g[@]}" remote set-url forgejo "https://fj.example/o/r.git"
  gh_script 'exit 1'
  export SO_FORGEJO_HOSTS="fj.example"
  CACHE="$SANDBOX/pass"; MAIN_CACHE="$SANDBOX/main"; mkdir -p "$CACHE"
  # the ledger syncs the Forgejo repo only: the GitHub mirror is not in it (exit 3)
  ledger master "[$(r Tests success "$green" 1),$(r Tests failure "$red" 2)]"
  cp "$LEDGER_DIR/master.json" "$SANDBOX/fj-runs.json"; rm "$LEDGER_DIR/master.json"
  ss_script <<SS
echo "\$*" >> "$LEDGER_DIR/calls"
[ "\$1 \$2" = "runs forgejo:o/r" ] && { cat "$SANDBOX/fj-runs.json"; exit 0; }
exit 3
SS
  run main_health "$SANDBOX/wt"
  assert_output "RED"$'\t'"Tests @${red:0:8} (#7)"$'\t'"${red:0:8}"
  grep -qx 'runs forgejo:o/r' "$LEDGER_DIR/calls"
  # gate_ci and activity_line read the same rows through branch_runs
  run branch_runs "$SANDBOX/wt" master
  assert_success
  [ "$(jq 'length' <<<"$output")" = 2 ]
  # NEGATIVE CONTROL: without the mirror marker the checkout lands on origin, whose ledger has no runs
  # (a fetched Forgejo branch with the marker counts too, hc-1694, so the control drops that ref)
  rm "$SANDBOX/wt/.forgejo/workflows/mirror-to-github.yaml"
  "${g[@]}" remote set-head forgejo -d; "${g[@]}" update-ref -d refs/remotes/forgejo/master
  rm -rf "$CACHE" "$MAIN_CACHE"; mkdir -p "$CACHE"; : > "$LEDGER_DIR/calls"
  run main_health "$SANDBOX/wt"
  assert_output OK
  grep -q '^runs ' "$LEDGER_DIR/calls"
  [ -z "$(grep 'forgejo:' "$LEDGER_DIR/calls")" ]
}

@test "end to end: behind and conflicts measure the branch against the remote tip" {
  landed_fixture
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .behind <<<"$output")" = 0 ]
  [ "$(jq -r .conflicts <<<"$output")" = false ]

  # origin/main moves on: one file the branch also changed, differently
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  echo mine > "$SANDBOX/wt/a.txt"; "${g[@]}" add a.txt; "${g[@]}" commit -q -m mine
  git clone -q -b main "$SANDBOX/origin.git" "$SANDBOX/other" 2>/dev/null
  echo theirs > "$SANDBOX/other/a.txt"
  git -C "$SANDBOX/other" add a.txt
  git -C "$SANDBOX/other" -c user.email=t@t -c user.name=t commit -q -m theirs
  git -C "$SANDBOX/other" push -q origin HEAD:main 2>/dev/null

  # without a fetch the clone has not seen it; tick fetches first (FLEET_FETCH=1)
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .behind <<<"$output")" = 0 ]
  FLEET_FETCH=1 run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .behind <<<"$output")" = 1 ]
  [ "$(jq -r .conflicts <<<"$output")" = true ]
}

@test "end to end: a merged PR another session made on a shared worktree branch is not this session's (ar-455)" {
  landed_fixture
  # trader-real-money-plan: its plan and transcript never touched #875, which merged off feat/x.
  phases_plan '- [x] Phase 1: investigate' '- [-] Phase 2: live money: queue item p2'
  echo '{"type":"user","message":{"content":"walk-forward results"}}' > "$SANDBOX/t.jsonl"
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl" panel "$SANDBOX/wt" "$SANDBOX/plan.md"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .pr <<<"$output")" = - ]
  [ "$(jq -r .bucket <<<"$output")" = DONE ]
  refute_output --partial '#875'

  # The same session pushing feat/x made it: the PR is its own again.
  echo '{"input":{"command":"git push -u origin feat/x"}}' >> "$SANDBOX/t.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .pr <<<"$output")" = 875 ]

  # A second window in the same worktree whose plan ticks #875 served it: the push of a recycled
  # branch name no longer makes it this window's (ar-492).
  printf '# v\n\n## Phases\n- [x] 5 FreqAI (#875)\n- [ ] 6 Switch-on\n' > "$SANDBOX/velvet.md"
  printf 'echo %q\n' "{\"target\":\"lab/s1:3\",\"pane\":\"lab/%9\",\"status\":\"busy\",\"plan_mode\":false,\"session_id\":\"sid-3\",\"cwd\":\"$SANDBOX/wt\",\"idle_since\":$(date +%s),\"context_tokens\":5,\"plan_file\":\"$SANDBOX/velvet.md\"}" \
    >> "$SANDBOX/bin/agent-panel"
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r 'select(.session_id == "sid-9") | .pr' <<<"$output")" = - ]
  [ "$(jq -r 'select(.session_id == "sid-9") | .bucket' <<<"$output")" = DONE ]
  [ "$(jq -r 'select(.session_id == "sid-3") | .pr' <<<"$output")" = 875 ]
  PANEL_TRANSCRIPT="$SANDBOX/t.jsonl" panel "$SANDBOX/wt" "$SANDBOX/plan.md"

  # An open branch PR stays attributed whoever opened it: it is unlanded work in this tree.
  echo '{"type":"user","message":{"content":"walk-forward results"}}' > "$SANDBOX/t.jsonl"
  printf 'feat/x\t875\tOPEN\tPASS\t%s\n' "$(git -C "$SANDBOX/wt" rev-parse HEAD)" > "$LEDGER_DIR/prs.tsv"
  rm -rf "${XDG_CACHE_HOME:-$HOME/.cache}"/fleet-sessions* 2>/dev/null || true
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  [ "$(jq -r .pr <<<"$output")" = 875 ]
}

@test "end to end: a reused slot branch already in the base is not commits after its old merged PR (ar-603)" {
  landed_fixture
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  phases_plan '- [x] Phase 1: fleet-sessions (#875)'
  git clone -q -b main "$SANDBOX/origin.git" "$SANDBOX/other" 2>/dev/null
  # The slot is reset onto main past #875's head, and main then moves on: clean, 0 ahead, 1 behind.
  main_change one
  "${g[@]}" reset -q --hard origin/main
  main_change two
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .pr <<<"$output")" = 875 ]
  [ "$(jq -r .finished <<<"$output")" = true ]
  [ "$(jq -c .blockers <<<"$output")" = '[]' ]
  refute_output --partial 'commits after merged PR'

  # Negative control: a real commit past the merged head is not in the base, so it still flags.
  echo work > "$SANDBOX/wt/b.txt"; "${g[@]}" add b.txt; "${g[@]}" commit -q -m 'unlanded work'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -r .finished <<<"$output")" = false ]
  [ "$(jq -c .blockers <<<"$output")" = '["commits after merged PR #875"]' ]
}

@test "end to end: a merge of the default branch after the merged PR is not commits after it (ar-5151)" {
  landed_fixture
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  phases_plan '- [x] Phase 1: fleet-sessions (#875)'
  git clone -q -b main "$SANDBOX/origin.git" "$SANDBOX/other" 2>/dev/null
  # main moves on, and the session merges it into its branch: a commit neither the PR head nor the base holds.
  main_change one
  "${g[@]}" merge -q --no-edit origin/main
  run "${g[@]}" merge-base --is-ancestor HEAD origin/main
  assert_failure
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .pr <<<"$output")" = 875 ]
  [ "$(jq -r .finished <<<"$output")" = true ]
  [ "$(jq -c .blockers <<<"$output")" = '[]' ]
  refute_output --partial 'commits after merged PR'

  # Negative control: a file of its own past the merge is unlanded, so it still flags.
  echo work > "$SANDBOX/wt/b.txt"; "${g[@]}" add b.txt; "${g[@]}" commit -q -m 'unlanded work'
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  [ "$(jq -r .bucket <<<"$output")" = STALLED ]
  [ "$(jq -c .blockers <<<"$output")" = '["commits after merged PR #875"]' ]
}

@test "end to end: a fleet worker's merge of the default branch after its merged PR reads DONE, not STALLED (ar-5151)" {
  landed_fixture
  worker_ssh
  local g=(git -C "$SANDBOX/wt" -c user.email=t@t -c user.name=t)
  git clone -q -b main "$SANDBOX/origin.git" "$SANDBOX/other" 2>/dev/null
  main_change one
  "${g[@]}" merge -q --no-edit origin/main
  run "$REPO_ROOT/.local/bin/fleet-sessions" --json
  assert_success
  local w; w="$(jq -c 'select(.host == "razer-laptop")' <<<"$output")"
  assert_equal "$(jq -r '[.bucket, .pr, .pr_state] | join(" ")' <<<"$w")" 'DONE 875 MERGED'
  refute_output --partial 'commits after merged PR'
}

@test "merged_inpr: commits past a merged PR are nothing new only at a measured 0 ahead (ar-5151)" {
  run merged_inpr MERGED 0 1; assert_output 1
  # Negative controls: a file the base lacks, an ahead 0 with no merge base (ahead_files measured
  # nothing: an orphan HEAD, or a worker row without git.based), and a PR that is not merged.
  run merged_inpr MERGED 1 1; assert_output 0
  run merged_inpr MERGED 0 0; assert_output 0
  run merged_inpr MERGED 0 ''; assert_output 0
  run merged_inpr OPEN 0 1; assert_output 0
  run merged_inpr - 0 1; assert_output 0
}

@test "dirty_paths bounds index reader threads in worktrees and submodules without hiding dirt" {
  local d="$HOME/.worktrees/status" sub="$SANDBOX/sub" trace="$SANDBOX/status-trace"
  mkdir -p "$d" "$sub"
  git init -q "$sub"
  echo original > "$sub/inside"
  git -C "$sub" add inside
  git -C "$sub" -c user.email=t@t -c user.name=t commit -qm init
  git init -q "$d"
  git -C "$d" -c protocol.file.allow=always submodule add -q "$sub" module
  echo original > "$d/tracked"
  git -C "$d" add tracked
  git -C "$d" -c user.email=t@t -c user.name=t commit -qm init
  git -C "$d" config index.threads 8
  git -C "$d/module" config index.threads 8
  git -C "$d" config core.preloadIndex true
  git -C "$d/module" config core.preloadIndex true
  echo changed > "$d/tracked"
  echo new > "$d/untracked"
  echo changed > "$d/module/inside"

  GIT_TRACE2_EVENT="$trace" GIT_TRACE2_CONFIG_PARAMS=index.threads,core.preloadIndex run dirty_paths "$d" ''
  assert_success
  assert_output $'module\ntracked\nuntracked'
  # Git's own trace proves the override reaches recursive status, not only the parent.
  jq -es '[.[] | select(.event == "def_param" and .param == "index.threads" and .scope == "command" and .value == "1") | .sid] | unique | length >= 2' "$trace"
  jq -es '[.[] | select(.event == "def_param" and .param == "core.preloadindex" and .scope == "command" and .value == "false") | .sid] | unique | length >= 2' "$trace"
  jq -es 'all(.[] | select(.event == "def_param" and .param == "index.threads" and .scope == "command"); .value == "1") and any(.[]; .event == "def_param" and .param == "index.threads" and .scope == "command")' "$trace"
  jq -es 'any(.[]; .event == "def_param" and .param == "core.preloadindex" and .scope == "command" and .value == "false")' "$trace"
  [ "$(git -C "$d" config index.threads)" = 8 ]
  [ "$(git -C "$d/module" config index.threads)" = 8 ]

  # Shared checkouts keep filtering by the session's edited paths, with the same thread bound.
  mv "$d" "$SANDBOX/shared"
  d="$SANDBOX/shared"
  : > "$trace"
  GIT_TRACE2_EVENT="$trace" GIT_TRACE2_CONFIG_PARAMS=index.threads,core.preloadIndex run dirty_paths "$d" "$d/tracked"
  assert_success
  assert_output tracked
  jq -es 'any(.[]; .event == "def_param" and .param == "index.threads" and .scope == "command" and .value == "1")' "$trace"
  jq -es 'any(.[]; .event == "def_param" and .param == "core.preloadindex" and .scope == "command" and .value == "false")' "$trace"
}

@test "dirty_paths skips an unstaged moved submodule pin with a clean tree, keeps every other submodule change (ar-4016)" {
  local d="$HOME/.worktrees/pin" sub="$SANDBOX/pinsub"
  mkdir -p "$d" "$sub"
  git init -q "$sub"
  echo one > "$sub/inside"
  git -C "$sub" add inside
  git -C "$sub" -c user.email=t@t -c user.name=t commit -qm one
  git init -q "$d"
  git -C "$d" -c protocol.file.allow=always submodule add -q "$sub" module
  echo original > "$d/tracked"
  git -C "$d" add tracked
  git -C "$d" -c user.email=t@t -c user.name=t commit -qm init
  run dirty_paths "$d" ''
  assert_output ''
  # The session's own commit inside the submodule, held by no remote ref, is its work.
  git -C "$d/module" -c user.email=t@t -c user.name=t commit -q --allow-empty -m mine
  [ "$(git -C "$d" status --porcelain)" = ' M module' ]
  run dirty_paths "$d" ''
  assert_output 'module'
  git -C "$d/module" reset -q --hard HEAD~1
  # The checkout moves to a newer commit a remote holds, the index pin stays: a canary at an old commit.
  git -C "$sub" -c user.email=t@t -c user.name=t commit -q --allow-empty -m two
  git -C "$d/module" fetch -q origin
  git -C "$d/module" checkout -q --detach origin/HEAD
  [ "$(git -C "$d" status --porcelain)" = ' M module' ]
  run dirty_paths "$d" ''
  assert_output ''
  # A plain file beside it is still dirt.
  echo x > "$d/tracked"
  run dirty_paths "$d" ''
  assert_output 'tracked'
  git -C "$d" checkout -q tracked
  # A working change or an untracked file inside the submodule is the session's work.
  echo edit > "$d/module/inside"
  run dirty_paths "$d" ''
  assert_output 'module'
  git -C "$d/module" checkout -q inside
  echo new > "$d/module/new"
  run dirty_paths "$d" ''
  assert_output 'module'
  rm "$d/module/new"
  # A staged pin is a deliberate bump, and stays dirt when moved on again (MM).
  git -C "$d" add module
  run dirty_paths "$d" ''
  assert_output 'module'
  git -C "$sub" -c user.email=t@t -c user.name=t commit -q --allow-empty -m three
  git -C "$d/module" fetch -q origin
  git -C "$d/module" checkout -q --detach origin/HEAD
  [ "$(git -C "$d" status --porcelain)" = 'MM module' ]
  run dirty_paths "$d" ''
  assert_output 'module'
  # The shared-checkout path reads the same way.
  git -C "$d" reset -q module
  mv "$d" "$SANDBOX/pin-shared"
  run dirty_paths "$SANDBOX/pin-shared" "$SANDBOX/pin-shared/module"
  assert_output ''
}

@test "submodule_pin: a submodule is unlanded only when off both its default branch and the superproject's pin (ar-2606)" {
  local g=(git -c user.email=t@t -c user.name=t -c protocol.file.allow=always); CACHE="$SANDBOX/cache"; mkdir -p "$CACHE"
  git init -q --bare "$SANDBOX/sub.git"; git init -q --bare "$SANDBOX/super.git"
  git clone -q "$SANDBOX/sub.git" "$SANDBOX/subw" 2>/dev/null
  "${g[@]}" -C "$SANDBOX/subw" commit -q --allow-empty -m s0; "${g[@]}" -C "$SANDBOX/subw" push -q origin HEAD:master 2>/dev/null
  git clone -q "$SANDBOX/super.git" "$SANDBOX/wt" 2>/dev/null
  "${g[@]}" -C "$SANDBOX/wt" commit -q --allow-empty -m init
  "${g[@]}" -C "$SANDBOX/wt" submodule -q add "$SANDBOX/sub.git" External/core 2>/dev/null
  "${g[@]}" -C "$SANDBOX/wt" commit -q -m pin; "${g[@]}" -C "$SANDBOX/wt" push -q origin HEAD:main 2>/dev/null
  "${g[@]}" -C "$SANDBOX/wt" fetch -q origin
  local sm="$SANDBOX/wt/External/core"
  # a pin-merge commit off master that the superproject's main pins: HEAD is the pin, so nothing is unlanded
  git -C "$sm" checkout -q -b pin-merge; echo 1 > "$sm/f"; "${g[@]}" -C "$sm" add f; "${g[@]}" -C "$sm" commit -q -m pm
  "${g[@]}" -C "$SANDBOX/wt" add External/core; "${g[@]}" -C "$SANDBOX/wt" commit -q -m 'pin the pin-merge'
  "${g[@]}" -C "$SANDBOX/wt" push -q origin HEAD:main 2>/dev/null; "${g[@]}" -C "$SANDBOX/wt" fetch -q origin
  run ahead_files "$sm" origin/master; assert_output 1                               # the old read: off master
  gh_script 'exit 1'; MAIN_CACHE="$SANDBOX/main"; touch "$LEDGER_DIR/prs.tsv"
  unlanded() { git_facts "$1" | cut -d' ' -f3; }
  reader() { fetch_once "$1"; default_base "$1"; }
  run submodule_pin "$sm" reader; assert_output "$(git -C "$sm" rev-parse HEAD)"
  [ "$(unlanded "$sm")" = 0 ]
  # close --self from the superproject, in the reported shape (ar-2518, ucp agent-14 at 50758455: pin-merge pushed):
  # no unlanded blocker. The pin clears it, not the push, which leaves the read unchanged.
  "${g[@]}" -C "$sm" push -q origin pin-merge 2>/dev/null; "${g[@]}" -C "$sm" fetch -q origin
  run edited_work_blockers "$SANDBOX/wt" "$sm/f"; assert_output ''
  # a commit past the pin that is on neither branch is unlanded work
  echo 2 > "$sm/g"; "${g[@]}" -C "$sm" add g; "${g[@]}" -C "$sm" commit -q -m extra
  [ "$(unlanded "$sm")" = 1 ]
  run edited_work_blockers "$SANDBOX/wt" "$sm/g"; assert_output "STALLED unlanded work in $sm: 1 file(s) not on the default branch, no PR"
  # merged to the submodule's master but not yet pinned: landed, not unlanded
  "${g[@]}" -C "$sm" push -q origin HEAD:master 2>/dev/null; "${g[@]}" -C "$sm" fetch -q origin
  run ahead_files "$sm" "$(submodule_pin "$sm" reader)"; assert_output 1
  [ "$(unlanded "$sm")" = 0 ]
  # outside a submodule there is no pin and the base is the base
  run submodule_pin "$SANDBOX/wt" reader; assert_output ''
}

@test "pr_holding_head: one walk names the oldest open PR whose head holds HEAD; a head the clone lacks, a side branch and a closed PR hold nothing (ar-8333)" {
  git init -q "$SANDBOX/c"; git -C "$SANDBOX/c" remote add origin 'git@github.com:o/c.git'
  local g=(git -C "$SANDBOX/c" -c user.name=t -c user.email=t@t) head mid top side unk
  "${g[@]}" commit -q --allow-empty -m one; head="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" commit -q --allow-empty -m two; mid="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" commit -q --allow-empty -m three; top="$("${g[@]}" rev-parse HEAD)"; "${g[@]}" reset -q --hard "$head"
  side="$("${g[@]}" commit-tree "$head^{tree}" -m side)"; unk="$(printf '%040d' 7)"
  CACHE="$SANDBOX/pass$RANDOM"; mkdir -p "$CACHE"
  # newest first: the stack's top (#5), an unknown head (#4), a side branch (#3), the stack's base (#2), a closed PR on mid (#1)
  printf 'b5\t5\tOPEN\tPASS\t%s\t-\nb4\t4\tOPEN\tPASS\t%s\t-\nb3\t3\tOPEN\tPASS\t%s\t-\nb2\t2\tOPEN\tPASS\t%s\t-\nb1\t1\tCLOSED\tPASS\t%s\t-\n' \
    "$top" "$unk" "$side" "$mid" "$mid" > "$LEDGER_DIR/prs_o_c.tsv"
  run pr_holding_head "$SANDBOX/c" "$head"
  assert_output "$(printf 'b2\t2\tOPEN\tPASS\t%s\t-' "$mid")"
  run pr_holding_head "$SANDBOX/c"   # HEAD, read from the clone
  assert_output --partial $'b2\t2\t'
  run pr_holding_head "$SANDBOX/c" "$top"   # a PR whose head is HEAD itself holds it
  assert_output --partial $'b5\t5\t'
  run pr_holding_head "$SANDBOX/c" "$unk"
  assert_output ''
}

@test "two sessions on one HEAD under stacked PRs each read the PR their own item records, and STALLED names it (ar-10315)" {
  # 2026-12-17: dotfiles-agent-20 sat at 52577d3b, held by its own #6164 and by agent-31's older #6145,
  # read STALLED "PR #6145 CI red, conflicts", and the shepherd nudged it for agent-31's PR.
  git init -q "$SANDBOX/c"; git -C "$SANDBOX/c" remote add origin 'git@github.com:o/c.git'
  local g=(git -C "$SANDBOX/c" -c user.name=t -c user.email=t@t) shared one two q n s c
  "${g[@]}" commit -q --allow-empty -m base; "${g[@]}" commit -q --allow-empty -m shared; shared="$("${g[@]}" rev-parse HEAD)"
  one="$("${g[@]}" commit-tree "$shared^{tree}" -p "$shared" -m one)"; two="$("${g[@]}" commit-tree "$shared^{tree}" -p "$shared" -m two)"
  CACHE="$SANDBOX/pass$RANDOM"; mkdir -p "$CACHE"
  # newest first: session 1's #11 on its head, session 2's older #10 on its own; both stack on the shared commit
  printf 'agent-22\t11\tOPEN\tFAIL\t%s\t-\nagent-15\t10\tOPEN\tFAIL\t%s\t-\n' "$one" "$two" > "$LEDGER_DIR/prs_o_c.tsv"
  q="$(printf '%s\n' '{"slug":"s1","pr":"O/C#11"}' '{"slug":"s2","open_pr":"o/c#10","pr":"other/r#11"}' '{"slug":"x","pr":"o/c#12"}')"
  # own-prs: the clone's repo only, case-blind, from the session's own items and its transcript
  run sess_store own-prs --dir "$SANDBOX/c" --prs '[]' -- s1 <<<"$q"
  assert_output '11'
  run sess_store own-prs --dir "$SANDBOX/c" --prs '[{"repo":"o/c","number":13},{"repo":"other/r","number":14}]' -- s2 <<<"$q"
  assert_output '10 13'
  run sess_store own-prs --dir "$SANDBOX/c" --prs '[]' -- - <<<"$q"
  assert_output ''
  # each session reads its own PR, and its STALLED verdict names that PR
  run pr_for_head "$SANDBOX/c" agent-20 1 "$shared" '' 11
  assert_output "$(printf 'agent-22\t11\tOPEN\tFAIL\t%s\t-' "$one")"
  IFS=$'\t' read -r _ n s c _ <<<"$output"
  run b idle 0 0 0 30 1 0 0 "$n" "$s" "$c" 1
  assert_output 'STALLED PR #11 CI red'
  run pr_for_head "$SANDBOX/c" agent-31 1 "$shared" '' 10
  assert_output "$(printf 'agent-15\t10\tOPEN\tFAIL\t%s\t-' "$two")"
  IFS=$'\t' read -r _ n s c _ <<<"$output"
  run b idle 0 0 0 30 1 0 0 "$n" "$s" "$c" 1
  assert_output 'STALLED PR #10 CI red'
  # a local checkout reads HEAD from the clone: the same answer
  run pr_of_head "$SANDBOX/c" agent-20 '' '' 11
  assert_output --partial $'agent-22\t11\t'
  # a worker's facts carry the owned PR through
  local row='{"host":"w1","git":{"in":1,"main":"%s","origin":"%s","branch":"agent-20","head":"%s","upstream":"","unpushed":0,"ahead":2,"dirty":[]}}'
  run worker_git_facts "$(printf "$row" "$SANDBOX/c" git@github.com:o/c.git "$shared")" "$SANDBOX/c" - '' 11
  assert_equal "$(cut -d' ' -f4 <<<"$output")" 11
  # negative controls: an owned PR that does not hold HEAD, or no owned PR, falls back to the oldest holder
  run pr_for_head "$SANDBOX/c" agent-20 1 "$shared" '' 12
  assert_output --partial $'agent-15\t10\t'
  run pr_for_head "$SANDBOX/c" agent-20 1 "$shared" ''
  assert_output --partial $'agent-15\t10\t'
  # nothing ahead of the base: every later PR holds such a HEAD, so an owned one is not read as its PR
  run pr_for_head "$SANDBOX/c" agent-20 0 "$shared" '' 11
  assert_output ''
}

@test "the tick's commit probes run with GIT_NO_LAZY_FETCH=1, so a commit missing from a blob:none clone reads absent, not a lazy pack fetch (ar-8487)" {
  # 2026-12-07 razer-laptop: the tick's cat-file -e fetched a 56802-object pack and fleet-state.service timed out.
  git init -q "$SANDBOX/c"; git -C "$SANDBOX/c" remote add origin 'git@github.com:o/c.git'
  local g=(git -C "$SANDBOX/c" -c user.name=t -c user.email=t@t) head top side unk real
  "${g[@]}" commit -q --allow-empty -m one; head="$("${g[@]}" rev-parse HEAD)"
  "${g[@]}" commit -q --allow-empty -m two; top="$("${g[@]}" rev-parse HEAD)"; "${g[@]}" reset -q --hard "$head"
  side="$("${g[@]}" commit-tree "$head^{tree}" -m side)"; unk="$(printf '%040d' 7)"
  CACHE="$SANDBOX/pass$RANDOM"; mkdir -p "$CACHE"
  printf 'agent-69\t9\tMERGED\tPASS\t%s\t-\nfeat/y\t3\tOPEN\tPASS\t%s\t-\n' "$side" "$top" > "$LEDGER_DIR/prs_o_c.tsv"
  real="$(command -v git)"
  printf '#!/usr/bin/env bash\ncase " $* " in *" cat-file "* | *" merge-base "*) echo "lazy=${GIT_NO_LAZY_FETCH:-unset} $*" >> "%s" ;; esac\nexec "%s" "$@"\n' "$SANDBOX/git_calls" "$real" > "$SANDBOX/bin/git"
  chmod +x "$SANDBOX/bin/git"; hash -r # the setup already ran git: its path is cached
  run pr_for_head "$SANDBOX/c" agent-69 1
  run cat "$SANDBOX/git_calls"
  assert_output --partial 'cat-file'
  assert_output --partial 'merge-base --is-ancestor'
  refute_output --partial 'lazy=unset'
}
