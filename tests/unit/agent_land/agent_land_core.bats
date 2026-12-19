#!/usr/bin/env bats
# agent-land's shared plumbing (the entry's functions above its first step): die, fail and the land_failed record, aq_retry, land_item_json, net_error and net_retry, iso_epoch, and the usage exit.
# net_error and iso_epoch are thin wrappers over `agent-land store` (fleet src/land/); their full cases are the crate's tests, and the ones here prove the wrapper reaches it.
# Each case runs the functions in a child bash (land) with agent-queue stubbed on PATH and chain_event logging; the setup is in common.bash beside it.
# shard-seconds: 7 (an estimate, never measured)

load 'common'

# land <script>: runs <script> in a fresh bash with the entry sourced (it stops before any step), the entry's knobs at test values and
# chain_event logging its args to chain.log. A child, so the lib's fail never replaces bats-support's here.
land() {
  bash -c '. "$1"; CHAIN_LOG=$2 QUEUE_BUSY=75 QUEUE_TRIES=3 CHECKS_NET_TRIES=2 CHECKS_POLL=0
    chain_event() { printf "%s\n" "$*" >>"$CHAIN_LOG"; }
    eval "$3"' _ "$REPO_ROOT/.local/src/agent-land/agent-land" "$BATS_TEST_TMPDIR/chain.log" "$1"
}

# queue_seq <rc>...: agent-queue exits with each rc in turn (the last repeats), printing out:<n> and err:<n> on each call.
queue_seq() {
  printf '%s\n' "$@" >"$BATS_TEST_TMPDIR/aq.seq"
  rm -f "$BATS_TEST_TMPDIR/aq.n" "$SANDBOX/bin/agent-queue"   # never write through a link the sandbox made
  cat >"$SANDBOX/bin/agent-queue" <<STUB
#!/usr/bin/env bash
q="$BATS_TEST_TMPDIR/aq.seq"; n=\$(( \$(cat "$BATS_TEST_TMPDIR/aq.n" 2>/dev/null || echo 0) + 1 )); echo "\$n" >"$BATS_TEST_TMPDIR/aq.n"
rc=\$(sed -n "\${n}p" "\$q"); [ -n "\$rc" ] || rc=\$(tail -1 "\$q")
echo "out:\$n"; echo "err:\$n" >&2
exit "\$rc"
STUB
  chmod +x "$SANDBOX/bin/agent-queue"
}

@test "core die and usage: die says agent-land: <why> and exits 2; --help prints the header and an unknown flag dies" {
  run --separate-stderr land "die 'no PR given'"
  assert_failure 2
  assert_equal "$stderr" 'agent-land: no PR given'
  run --separate-stderr "$LAND" --help
  assert_failure 2
  assert_equal "${stderr_lines[0]}" 'agent-land - land a gated PR and record it in one call, so a green gate costs no model call.'
  run --separate-stderr "$LAND" 42 --bogus
  assert_failure 2
  assert_equal "$stderr" 'agent-land: unknown flag: --bogus'
}

@test "core fail: names the step, records land-failed, and once merged says only the record is left and how to finish it" {
  run --separate-stderr land "project=game pr=42 item=ship; fail checks 'red: lint'"
  assert_failure 1
  assert_equal "$stderr" 'agent-land: checks failed: red: lint'
  assert_equal "$(cat "$BATS_TEST_TMPDIR/chain.log")" 'land land-failed game #42 --item ship --pr  --why checks: red: lint'
  rm "$BATS_TEST_TMPDIR/chain.log"
  # Merged on GitHub: the hint names the re-run with the repo and item, and the record says merged.
  run --separate-stderr land "project=game pr=42 item=ship pr_landed=1 merged=1 repo=o/r pr_ref=o/r#42; fail record 'agent-queue move: lock busy'"
  assert_failure 1
  assert_equal "$stderr" 'agent-land: record failed: agent-queue move: lock busy; #42 is merged and only its record is left: re-run agent-land 42 --repo o/r --item ship to finish it'
  assert_equal "$(cat "$BATS_TEST_TMPDIR/chain.log")" 'land land-failed game o/r#42 --item ship --pr o/r#42 --why merged, but record: agent-queue move: lock busy; #42 is merged and only its record is left: re-run agent-land 42 --repo o/r --item ship to finish it'
  rm "$BATS_TEST_TMPDIR/chain.log"
  # Forgejo: --repo only redirects gh, so the hint names a checkout of the PR's repo and no --repo.
  run --separate-stderr land "project=game pr=42 item=ship pr_landed=1 merged=1 repo=o/r fj=forge.example/o/r pr_ref=o/r#42; fail record 'agent-queue move: lock busy'"
  assert_failure 1
  assert_equal "$stderr" 'agent-land: record failed: agent-queue move: lock busy; #42 is merged and only its record is left: from a checkout of o/r, re-run agent-land 42 --item ship to finish it'
  assert_equal "$(cat "$BATS_TEST_TMPDIR/chain.log")" 'land land-failed game o/r#42 --item ship --pr o/r#42 --why merged, but record: agent-queue move: lock busy; #42 is merged and only its record is left: from a checkout of o/r, re-run agent-land 42 --item ship to finish it'
  rm "$BATS_TEST_TMPDIR/chain.log"
  # No repo from --repo or the item: the checkout's repo comes from fj (host/owner/repo).
  run --separate-stderr land "project=game pr=42 item=ship pr_landed=1 fj=forge.example/o/r; fail record 'agent-queue move: lock busy'"
  assert_failure 1
  assert_equal "$stderr" 'agent-land: record failed: agent-queue move: lock busy; #42 is merged and only its record is left: from a checkout of o/r, re-run agent-land 42 --item ship to finish it'
}

@test "core land_failed: a dry run and the refusals (repo, match, head, review, outage) record nothing; any other step does" {
  run land 'project=game pr=42 item=ship
    for step in repo match head review outage; do land_failed "$step" x; done
    dry=1 land_failed checks x'
  assert_success
  [ ! -e "$BATS_TEST_TMPDIR/chain.log" ] || fail "recorded: $(cat "$BATS_TEST_TMPDIR/chain.log")"
  # Negative control: the same call on a step that began to land records it.
  run land 'project=game pr=42 item=ship dry=0; land_failed merge "not mergeable"'
  assert_success
  assert_equal "$(cat "$BATS_TEST_TMPDIR/chain.log")" 'land land-failed game #42 --item ship --pr  --why merge: not mergeable'
}

@test "core aq_retry: retries a busy queue up to QUEUE_TRIES, passes stdout through, and shows only the last try's stderr" {
  queue_seq 75 75 0
  run --separate-stderr land 'aq_retry show ship'
  assert_success
  assert_equal "$output" $'out:1\nout:2\nout:3'
  assert_equal "$stderr" 'err:3'
  # Busy every time: QUEUE_TRIES calls, then the busy code.
  queue_seq 75
  run --separate-stderr land 'aq_retry show ship'
  assert_failure 75
  assert_equal "$(cat "$BATS_TEST_TMPDIR/aq.n")" 3
  # Any other failure is not retried.
  queue_seq 1 0
  run --separate-stderr land 'aq_retry show ship'
  assert_failure 1
  assert_equal "$(cat "$BATS_TEST_TMPDIR/aq.n")" 1
  assert_equal "$stderr" 'err:1'
}

@test "core land_item_json: the item's JSON alone on stdout, a warning on stderr; a failed show fails the item step with its last line" {
  rm -f "$SANDBOX/bin/agent-queue"
  cat >"$SANDBOX/bin/agent-queue" <<'STUB'
#!/usr/bin/env bash
echo 'agent-queue: plan phase moved' >&2
echo '{"slug":"ship","state":"running"}'
STUB
  chmod +x "$SANDBOX/bin/agent-queue"
  run --separate-stderr land 'item=ship project=game pr=42; land_item_json'
  assert_success
  assert_equal "$(jq -r .slug <<<"$output")" ship
  assert_equal "$stderr" 'agent-queue: plan phase moved'
  rm -f "$SANDBOX/bin/agent-queue"
  printf '#!/usr/bin/env bash\necho first >&2\necho "agent-queue: no item ship" >&2\nexit 1\n' >"$SANDBOX/bin/agent-queue"
  chmod +x "$SANDBOX/bin/agent-queue"
  run --separate-stderr land 'item=ship project=game pr=42; land_item_json'
  assert_failure 1
  assert_equal "$stderr" 'agent-land: item failed: agent-queue show: agent-queue: no item ship'
  assert_equal "$output" ''
}

@test "core net_error: a 5xx on the last line is a network error; a 4xx, or a 5xx on an earlier line, is not" {
  E=$'first line\ngh: Server Error (HTTP 502)' run land 'net_error "$E"'
  assert_success
  # NEGATIVE CONTROL: the same 5xx above a last line that is no network error, and a 4xx
  for e in $'HTTP 502\nno checks reported on the branch' 'gh: Not Found (HTTP 404)'; do
    E="$e" run land 'net_error "$E"'
    [ "$status" -eq 1 ] || fail "read as a network error: $e"
  done
}

@test "core net_retry: says each retry up to CHECKS_NET_TRIES, then fails the checks step with the last line" {
  run land 'net=0; net_retry "HTTP 502"'
  assert_success
  assert_output 'checks: lost the connection to the API (1 of 2 retries), reading again'
  E=$'x\nHTTP 504' run --separate-stderr land 'project=game pr=42 item=ship net=0
    net_retry a >/dev/null; net_retry b >/dev/null; echo "net=$net"; net_retry "$E"'
  assert_failure 1
  assert_output 'net=2'
  assert_equal "$stderr" 'agent-land: checks failed: lost the connection to the API 3 times: HTTP 504'
}

@test "core iso_epoch: GitHub's Z and Forgejo's offset read as one instant; junk fails; agent-land calls no date -d (ar-9207)" {
  # BSD date (the mac-mini) has no -d, so --supersedes read no time there, the outage item's at: hold was empty and a merge-queue wait had no since.
  local t
  for t in 2026-11-11T03:00:00Z 2026-11-11T04:30:00.123+01:30; do
    run land "iso_epoch $t"
    assert_success
    assert_output 1794366000
  done
  # NEGATIVE CONTROL: a date alone fails, so the caller dies, never compares an empty string
  run land "iso_epoch 2026-11-11"
  assert_failure
  assert_output ''
  # forge.sh's pr_merge is the one exception: its date -d has a BSD -r fallback and fails loud on neither (ar-9118).
  run grep -rnE --exclude=forge.sh '^[^#]*\bdate( +-[A-Za-z]+)* +(-d|--date)\b' "$REPO_ROOT/.local/src/agent-land"
  assert_failure
}

# land_hold: a run in a linked worktree locks it until it exits (ar-9822). The run is a child that holds, says so on `ready`, and
# waits in the tree on `go`: both are fifos, so the case waits on the run itself and never on a clock.
land_hold_run() {
  # A child that fails still writes `ready`, so a broken land_hold fails the assertions below and never hangs the read.
  mkfifo "$BATS_TEST_TMPDIR/ready" "$BATS_TEST_TMPDIR/go"
  land "cd '$1' && pr=42; . '$REPO_ROOT/.local/lib/scratch.sh'; land_hold; echo held >'$BATS_TEST_TMPDIR/ready'; read -r _ <'$BATS_TEST_TMPDIR/go'" &
  run_pid=$!
  read -r _ <"$BATS_TEST_TMPDIR/ready"
}

land_hold_repo() {
  export PATH="${PATH#"$SANDBOX/bin:"}"   # real git: the sandbox's git is a stub that logs
  main=$BATS_TEST_TMPDIR/main wt=$BATS_TEST_TMPDIR/wt/repo-land-42
  git init -q "$main"
  git -C "$main" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  git -C "$main" worktree add -q --detach "$wt"
}

@test "land_hold: a worktree with a landing in it is git-locked, so a hand git worktree remove refuses it, and the exit takes the lock off" {
  land_hold_repo
  land_hold_run "$wt"
  grep -q '^agent-land pid [0-9]*: #42 ' "$main/.git/worktrees/repo-land-42/locked"
  # The 2026-12-15 fault: a clean tree with a process in it, removed by a hand `git worktree remove`.
  run git -C "$main" worktree remove "$wt"
  assert_failure
  run git -C "$main" worktree remove --force "$wt"
  assert_failure
  [ -d "$wt" ]
  echo go >"$BATS_TEST_TMPDIR/go"
  wait "$run_pid"
  [ ! -e "$main/.git/worktrees/repo-land-42/locked" ]
  run git -C "$main" worktree remove "$wt"
  assert_success
  [ ! -e "$wt" ]
}

@test "land_hold: a run in a tree an earlier run locked takes the lock over, and the earlier run's exit leaves it held" {
  land_hold_repo
  git -C "$main" worktree lock --reason 'agent-land pid 1: #42 is landing in it' "$wt"
  land_hold_run "$wt"
  grep -q "^agent-land pid [0-9]*: #42 " "$main/.git/worktrees/repo-land-42/locked"
  ! grep -q '^agent-land pid 1:' "$main/.git/worktrees/repo-land-42/locked"
  run git -C "$main" worktree remove "$wt"
  assert_failure
  echo go >"$BATS_TEST_TMPDIR/go"
  wait "$run_pid"
  [ ! -e "$main/.git/worktrees/repo-land-42/locked" ]
}

@test "land_hold: a main checkout and a tree another tool locked are left as they are" {
  land_hold_repo
  run land "cd '$main' && pr=42 && . '$REPO_ROOT/.local/lib/scratch.sh' && land_hold"
  assert_success
  [ -z "$(git -C "$main" worktree list --porcelain | grep '^locked')" ]
  git -C "$main" worktree lock --reason 'the train reuses it' "$wt"
  land_hold_run "$wt"
  grep -qx 'the train reuses it' "$main/.git/worktrees/repo-land-42/locked"
  echo go >"$BATS_TEST_TMPDIR/go"
  wait "$run_pid"
  grep -qx 'the train reuses it' "$main/.git/worktrees/repo-land-42/locked"
}

@test "core land_store: a store that cannot answer (an op the build lacks, exit 64) stops the landing from a \$(...) and a pipe, never reads as no; once merged it fails with the record" {
  mkdir -p "$BATS_TEST_TMPDIR/stale"
  printf '#!/bin/sh\necho "agent-land: store: no op" >&2\nexit 64\n' >"$BATS_TEST_TMPDIR/stale/agent-land"
  chmod +x "$BATS_TEST_TMPDIR/stale/agent-land"
  local stale="LAND_BIN=$BATS_TEST_TMPDIR/stale;"
  run --separate-stderr land "$stale"' wt=$(branch_worktree main); echo "after: $wt"'
  assert_failure 2
  assert_output ''
  [[ "$stderr" == *"agent-land: store branch-worktree at $BATS_TEST_TMPDIR/stale/agent-land exited 64; build the fleet crate"* ]]
  run --separate-stderr land "$stale"' if net_error "connection reset"; then echo retry; else echo answer; fi; echo after'
  assert_failure 2
  assert_output ''
  [ ! -e "$BATS_TEST_TMPDIR/chain.log" ]
  # Once merged, from a $(...) and in the run's own shell: fail's record and re-run hint, never a bare exit 2.
  local merged="project=game pr=42 item=ship pr_landed=1 merged=1 repo=o/r pr_ref=o/r#42;"
  run --separate-stderr land "$stale $merged"' wt=$(branch_worktree main); echo "after: $wt"'
  assert_failure 1
  assert_output ''
  [[ "$stderr" == *"agent-land: store failed: the store could not answer (the line above); #42 is merged and only its record is left: re-run agent-land 42 --repo o/r --item ship to finish it"* ]]
  run --separate-stderr land "$stale $merged"' iso_epoch 2026-01-01T00:00:00Z; echo after'
  assert_failure 1
  assert_output ''
  [[ "$stderr" == *"agent-land: store failed: store iso-epoch at $BATS_TEST_TMPDIR/stale/agent-land exited 64; build the fleet crate"*"re-run agent-land 42 --repo o/r --item ship to finish it" ]]
  [ "$(grep -c 'land-failed game o/r#42 --item ship --pr o/r#42 --why merged, but store: ' "$BATS_TEST_TMPDIR/chain.log")" = 2 ]
  # A real "no" (exit 1) stays a no.
  run land 'net_error "HTTP 404: Not Found" || echo no'
  assert_success
  assert_output no
}
