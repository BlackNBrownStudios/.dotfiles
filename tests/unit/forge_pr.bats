#!/usr/bin/env bats
# forge-pr.sh: the Forgejo API call under so_forgejo_pr, so_branch_prs and fleet-dispatch's grant read.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  bats_require_minimum_version 1.5.0
  sandbox_init basic
  source "$REPO_ROOT/.local/lib/forge-pr.sh"
  # A token far past a pipe's buffer (64 KiB on Linux): the header write still blocks when a reader
  # exits without reading stdin, so it always meets a closed pipe, however the two are scheduled.
  SO_FORGEJO_TOKEN=$(head -c 1048576 /dev/zero | tr '\0' t)
  SO_FORGEJO_GATE_WAIT=0
  SO_FORGEJO_HOSTS=git.example.test # fleet-forge checks the host list on every call
}

# fake_curl <rc> <body> [read]: a curl that prints <body> and exits <rc>; it reads the -K - config
# from stdin, as real curl does at startup, only when told to.
fake_curl() {
  SO_CURL="$BATS_TEST_TMPDIR/curl"
  printf '#!/usr/bin/env bash\n%sprintf %%s %q\nexit %d\n' "${3:+cat >/dev/null; }" "$2" "$1" >"$SO_CURL"
  chmod +x "$SO_CURL"
}

# ar-9824: fleet_dispatch_run_harness_part9's stub curl never read stdin. Under fleet-dispatch's
# pipefail, a header printf that lost the race to the stub's exit died of SIGPIPE, the pipeline read
# 141, and the forge bot's read grant was recorded as unread, so a hand start was let through.
@test "so_forgejo_get: under pipefail, a reader that exits without reading stdin still gives its own rc and body" {
  set -o pipefail
  fake_curl 0 '{"permission": "read"}'
  run --separate-stderr so_forgejo_get git.example.test/o/game collaborators/fleet-worker/permission
  assert_success
  assert_output '{"permission": "read"}'
  # With SIGPIPE ignored, as some launchers leave it, the writer's EPIPE prints no "Broken pipe".
  trap '' PIPE
  run --separate-stderr so_forgejo_get git.example.test/o/game collaborators/fleet-worker/permission
  assert_success
  assert_equal "$stderr" ''
}

@test "so_forgejo_get: under pipefail, the reader's own failure is still the call's, body and all" {
  set -o pipefail
  fake_curl 22 '{"message": "user does not exist"}'
  run so_forgejo_get git.example.test/o/game collaborators/fleet-worker/permission
  assert_failure 22
  assert_output '{"message": "user does not exist"}'
}

@test "so_forgejo_get: a reader that drains the config, as real curl does, gives its body" {
  set -o pipefail
  fake_curl 0 '{"permission": "write"}' read
  run so_forgejo_get git.example.test/o/game collaborators/fleet-worker/permission
  assert_success
  assert_output '{"permission": "write"}'
}

# agent-land's gates (fleet src/land/gate) reach the two reads below through the program, not the lib.
@test "forge-pr branch-prs: a GitHub checkout's PRs of one branch as a JSON array; a gh that fails is exit 1" {
  local co="$BATS_TEST_TMPDIR/co"
  git init -q "$co" && git -C "$co" remote add origin git@github.com:o/r.git
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  cat >"$BATS_TEST_TMPDIR/bin/gh" <<'EOS'
#!/usr/bin/env bash
[ -z "${GH_DOWN:-}" ] || exit 1
[[ "$*" == "pr list --head feat "* ]] || exit 9
echo '[{"number":7,"url":"https://github.com/o/r/pull/7","state":"OPEN","headRefOid":"abc"}]'
EOS
  chmod +x "$BATS_TEST_TMPDIR/bin/gh"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH" run "$REPO_ROOT/.local/bin/forge-pr" branch-prs "$co" feat
  assert_success
  assert_output '[{"number":7,"state":"OPEN","headRefOid":"abc","repo":"o/r"}]'
  GH_DOWN=1 PATH="$BATS_TEST_TMPDIR/bin:$PATH" run "$REPO_ROOT/.local/bin/forge-pr" branch-prs "$co" feat
  assert_failure 1
  assert_output ''
}

@test "forge-pr fetch: the ref is fetched into the checkout; a remote that is not there fails and says why" {
  local up="$BATS_TEST_TMPDIR/up" co="$BATS_TEST_TMPDIR/co"
  git init -q -b main "$up" && git -C "$up" -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m one
  git init -q "$co" && git -C "$co" remote add origin "$up"
  run "$REPO_ROOT/.local/bin/forge-pr" fetch "$co" 30 origin main
  assert_success
  assert_equal "$(git -C "$co" rev-parse FETCH_HEAD)" "$(git -C "$up" rev-parse main)"
  git -C "$co" remote set-url origin "$BATS_TEST_TMPDIR/gone"
  run "$REPO_ROOT/.local/bin/forge-pr" fetch "$co" 30 origin main
  assert_failure
  assert_output --partial 'gone'
  run "$REPO_ROOT/.local/bin/forge-pr" fetch "$co"
  assert_failure 2
}

@test "so_pr_files: a forge it could not tell fails with its reason, never read as GitHub (ar-11166)" {
  so_ref_forgejo() { return 3; }
  so_gh_pr_files() { echo asked-gh; }
  run so_pr_files o/game 12 "$BATS_TEST_TMPDIR"
  assert_failure 1
  assert_output 'the forge of o/game#12 could not be told (so_ref_forgejo rc 3)'
  # NEGATIVE CONTROL: rc 1 is GitHub
  so_ref_forgejo() { return 1; }
  run so_pr_files o/game 12 "$BATS_TEST_TMPDIR"
  assert_success
  assert_output asked-gh
}

@test "so_pr_files: a Forgejo repo that is not the ref's own is not read, its same number is another PR (ar-11166)" {
  so_ref_forgejo() { echo git.example.test/o/game; }
  so_gh_pr_files() { echo "gh $*"; }
  fleet_forge() { echo "fj $*"; }
  run so_pr_files other/game 12 "$BATS_TEST_TMPDIR"
  assert_success
  assert_output "gh other/game 12 $BATS_TEST_TMPDIR"
  # NEGATIVE CONTROL: the ref's own repo is read there
  run so_pr_files o/game 12 "$BATS_TEST_TMPDIR"
  assert_output 'fj pr-files git.example.test/o/game 12'
  # --lines asks each forge for the counts too (fleet-dispatch's file locks, src/dispatch/locks.rs)
  run so_pr_files --lines o/game 12 "$BATS_TEST_TMPDIR"
  assert_output 'fj pr-lines git.example.test/o/game 12'
  run so_pr_files --lines other/game 12 "$BATS_TEST_TMPDIR"
  assert_output "gh --lines other/game 12 $BATS_TEST_TMPDIR"
}

# ar-12289: a lib sourced alone had no project_map_file, so so_map_forgejo read no map and a ref with no
# checkout fell to gh: a pr: hold on a private-forge PR read the GitHub mirror's PR of that number.
@test "so_ref_forgejo: a ref with no checkout is read on the forge the project map names, with only forge-pr.sh sourced" {
  export PROJECT_MAP_FILE="$BATS_TEST_TMPDIR/map.json" SO_FORGEJO_HOSTS
  jq -n '{forges: {forgejo: "git.example.test"}, trackers: {priv: {github: "Own/priv", forgejo: "own/priv"}}}' >"$PROJECT_MAP_FILE"
  run bash -c '. "$1/.local/lib/forge-pr.sh"; so_ref_forgejo own/priv#801 ""' _ "$REPO_ROOT"
  assert_success
  assert_output git.example.test/own/priv
  run bash -c '. "$1/.local/lib/forge-pr.sh"; so_ref_forgejo Own/priv#801 ""' _ "$REPO_ROOT"
  assert_failure 1
}

@test "so_pr_view: a gh read that fails is rc 1 with gh's reason on stderr, not a bare failure" {
  so_ref_forgejo() { return 1; }
  gh() { echo "gh: the GitHub App's budget for o is rate limited, backing off until 20:18:43" >&2; return 75; }
  run --separate-stderr so_pr_view o/r#7 "" state .state
  assert_failure 1
  assert_output ''
  [[ "$stderr" == *"rate limited, backing off until 20:18:43"* ]]
  # NEGATIVE CONTROL: gh's "no such PR" stays rc 3 and says nothing, as callers treat it as closed
  gh() { echo "GraphQL: Could not resolve to a PullRequest with the number of 7." >&2; return 1; }
  run --separate-stderr so_pr_view o/r#7 "" state .state
  assert_failure 3
  assert_equal "$stderr" ''
}

@test "so_ref_forgejo: a qualified PR keeps its listed host without a checkout and refuses an unlisted one" {
  run so_ref_forgejo git.example.test/o/r#793 ""
  assert_success
  assert_output git.example.test/o/r
  run so_ref_forgejo elsewhere.example/o/r#793 ""
  assert_failure 2
  assert_output ''
}
