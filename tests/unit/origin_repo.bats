#!/usr/bin/env bats
# origin-repo.sh: the one origin URL -> <owner>/<repo> parse. Before it, agent-land, fleet-sessions,
# the forge library and tmux/worktree.sh each had their own, and they disagreed
# on a trailing slash, an ssh:// URL and which host counts. Each URL form gets a case.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  source "$REPO_ROOT/.local/lib/origin-repo.sh"
  CLONE="$BATS_TEST_TMPDIR/clone"
  git init -q "$CLONE"
}

# repo_of <url> [host]: origin_repo on a clone whose origin is <url>.
repo_of() {
  git -C "$CLONE" remote remove origin 2>/dev/null || true
  git -C "$CLONE" remote add origin "$1"
  origin_repo "$CLONE" "${@:2}"
}

@test "every GitHub URL form gives owner/repo" {
  local url
  for url in https://github.com/o/r https://github.com/o/r.git https://github.com/o/r/ \
    https://github.com/o/r.git/ git@github.com:o/r.git git@github.com:o/r \
    ssh://git@github.com/o/r.git ssh://git@github.com:22/o/r.git; do
    run repo_of "$url"
    assert_success
    assert_output o/r
  done
}

@test "a non-GitHub host gives its owner/repo too, unless a host is asked for" {
  run repo_of https://git.example.lan/o/r.git
  assert_output o/r
  run repo_of https://git.example.lan/o/r.git github.com
  assert_failure
  assert_output ''
  # NEGATIVE CONTROL: a host only containing the name is not that host.
  run repo_of https://notgithub.com/o/r github.com
  assert_failure
}

@test "the host filter takes every URL form and ignores case" {
  run repo_of git@GitHub.com:o/r.git github.com
  assert_output o/r
  run repo_of ssh://git@github.com:22/o/r.git github.com
  assert_output o/r
  run repo_of https://github.com/o/r github.com
  assert_output o/r
  # A password may hold an @, and a path may too: neither is the host.
  run repo_of 'https://u:p@ss@github.com/o/r.git' github.com
  assert_output o/r
  run repo_of https://git.example.lan/github.com@x/r github.com
  assert_failure
}

@test "origin_host: every URL form gives its host, lower-cased; a path origin gives none" {
  local url
  for url in https://Git.Example.lan/o/r.git git@git.example.lan:o/r.git ssh://git@git.example.lan:2222/o/r.git \
    'https://u:p@ss@git.example.lan/o/r.git'; do
    repo_of "$url" >/dev/null
    run origin_host "$CLONE"
    assert_output git.example.lan
  done
  repo_of /srv/r.git >/dev/null
  run origin_host "$CLONE"
  assert_success
  assert_output ''
  # NEGATIVE CONTROL: no origin is rc 1, not an empty host
  git -C "$CLONE" remote remove origin
  run origin_host "$CLONE"
  assert_failure
}

@test "a clone whose only remote is not origin is read by it, as a home-config clone's forgejo (ar-11283)" {
  git -C "$CLONE" remote add forgejo https://git.example.lan/o/r.git
  run origin_repo "$CLONE"
  assert_output o/r
  run origin_host "$CLONE"
  assert_output git.example.lan
  # NEGATIVE CONTROL: two remotes and no origin name neither.
  git -C "$CLONE" remote add other https://git.example.lan/o/s.git
  run origin_repo "$CLONE"
  assert_failure
  assert_output ''
}

@test "no origin, or no dir, is nothing and rc 1" {
  run origin_repo "$CLONE"
  assert_failure
  assert_output ''
  # NEGATIVE CONTROL: an empty dir must not answer for the current directory's checkout.
  git -C "$CLONE" remote add origin https://github.com/o/r
  cd "$CLONE"
  run origin_repo ''
  assert_failure
  assert_output ''
}

@test "github_over_https sends a GitHub ssh origin over HTTPS and keeps env config already set" {
  git -C "$CLONE" remote add origin git@github.com:o/r.git
  # NEGATIVE CONTROL: without it the origin stays on ssh.
  run git -C "$CLONE" remote get-url origin
  assert_output git@github.com:o/r.git
  export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=user.name GIT_CONFIG_VALUE_0=kept
  github_over_https
  run git -C "$CLONE" remote get-url origin
  assert_output https://github.com/o/r.git
  local url
  for url in ssh://git@github.com/o/r.git ssh://git@github.com:22/o/r.git; do
    git -C "$CLONE" remote set-url origin "$url"
    run git -C "$CLONE" remote get-url origin
    assert_output https://github.com/o/r.git
  done
  run git -C "$CLONE" config user.name
  assert_output kept
  # Another host is left alone.
  git -C "$CLONE" remote set-url origin git@git.example.lan:o/r.git
  run git -C "$CLONE" remote get-url origin
  assert_output git@git.example.lan:o/r.git
}

@test "so_forgejo_git_env: a worker's git answers a listed Forgejo host with the bot token, and never stores it" {
  unset FORGEJO_TOKEN GIT_CONFIG_COUNT
  # The global store a worker's ~/.gitconfig names: it must neither answer nor save the token.
  printf '[credential]\n\thelper = store --file %s\n' "$SANDBOX/creds" > "$SANDBOX/gitconfig"
  export GIT_CONFIG_GLOBAL="$SANDBOX/gitconfig" GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0
  fill() { printf 'protocol=https\nhost=%s\n\n' "$1" | git credential fill 2>/dev/null; }
  # NEGATIVE CONTROL: no token file, so nothing is set and the workstation's own helpers stay.
  run bash -c '. "$REPO_ROOT/.local/lib/origin-repo.sh"; SO_FORGEJO_HOSTS=git.example.test so_forgejo_git_env; echo "n=${GIT_CONFIG_COUNT:-unset}"'
  assert_output n=unset
  mkdir -p "$HOME/.config/forgejo"; echo worker-tok > "$HOME/.config/forgejo/token"
  export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=user.name GIT_CONFIG_VALUE_0=kept
  SO_FORGEJO_HOSTS=git.example.test so_forgejo_git_env
  run fill git.example.test
  assert_success
  assert_line password=worker-tok
  run fill other.example.test # a host not listed never gets it
  assert_failure
  printf 'protocol=https\nhost=git.example.test\nusername=token\npassword=worker-tok\n\n' | git credential approve
  [ ! -e "$SANDBOX/creds" ] || fail "the token was saved to the store"
  assert_equal "$(git config user.name)" kept
}

@test "store_name: a GitHub host (or none) gives owner/repo, any other host host/owner/repo, lower-cased" {
  local h
  for h in github.com GitHub.com ssh.github.com github.com-work ''; do
    run store_name "$h" o/r
    assert_output o/r
  done
  run store_name Git.Example.LAN o/r
  assert_output git.example.lan/o/r
}

@test "origin_store_name: the store key of a checkout's origin; rc 1 with none" {
  run origin_store_name "$CLONE"
  assert_failure 1
  git -C "$CLONE" remote add origin git@github.com:o/r.git
  run origin_store_name "$CLONE"
  assert_output o/r
  git -C "$CLONE" remote set-url origin https://git.example.lan/o/r.git
  run origin_store_name "$CLONE"
  assert_output git.example.lan/o/r
}

@test "pr_store: the store's rows on 0, 3 for a repo it does not list, 1 for any other failure" {
  source "$REPO_ROOT/.local/lib/main-state.sh"
  ss_stub
  ss_answer prs.out '[{"number":1}]'
  run pr_store o/r --state open --checks
  assert_success
  assert_output '[{"number":1}]'
  run calls
  assert_output 'schedules-sync prs o/r --state open --checks'
  ss_answer prs.rc 3
  run pr_store o/r
  assert_failure 3
  assert_output ''
  ss_answer prs.rc 2
  run pr_store o/r
  assert_failure 1
}

@test "pr_store --partial prints what a stale all printed on 1, and nothing on any other failure" {
  source "$REPO_ROOT/.local/lib/main-state.sh"
  ss_stub
  ss_answer prs.out '[{"number":1}]'
  ss_answer prs.rc 1
  run pr_store --partial all --state merged
  assert_failure 1
  assert_output '[{"number":1}]'
  run calls
  assert_output 'schedules-sync prs all --state merged'
  # NEGATIVE CONTROL: without --partial, rc 1 prints nothing; with it, rc 2 prints nothing
  run pr_store all --state merged
  assert_failure 1
  assert_output ''
  ss_answer prs.rc 2
  run pr_store --partial all --state merged
  assert_failure 1
  assert_output ''
}

# checkout_fixture: $CLONE with one commit, a linked worktree $LINKED of it, a submodule $SUP/sub (its
# own worktree $SUBWT), and a bare repo $BARE. file:// submodules are refused by default since git 2.38.1.
checkout_fixture() {
  local g=(git -c user.email=t@t -c user.name=t -c protocol.file.allow=always)
  "${g[@]}" -C "$CLONE" commit -q --allow-empty -m init
  LINKED="$BATS_TEST_TMPDIR/linked"
  git -C "$CLONE" worktree add -q "$LINKED" -b linked
  SUP="$BATS_TEST_TMPDIR/sup"
  git init -q "$SUP"
  "${g[@]}" -C "$SUP" commit -q --allow-empty -m init
  "${g[@]}" -C "$SUP" submodule -q add "$CLONE" sub 2>/dev/null
  SUBWT="$BATS_TEST_TMPDIR/subwt"
  git -C "$SUP/sub" worktree add -q "$SUBWT" -b x
  BARE="$BATS_TEST_TMPDIR/bare.git"
  git init -q --bare "$BARE"
}

@test "main_checkout: the main checkout from itself, a linked worktree, and a subdirectory (ar-3541)" {
  checkout_fixture
  mkdir "$CLONE/d"
  for d in "$CLONE" "$CLONE/d" "$LINKED"; do
    run main_checkout "$d"
    assert_success
    assert_output "$CLONE"
  done
}

@test "main_checkout: a submodule, and its linked worktree, resolve to the submodule's checkout (ar-255)" {
  checkout_fixture
  run main_checkout "$SUP/sub"
  assert_success
  assert_output "$SUP/sub"
  run main_checkout "$SUBWT"
  assert_success
  assert_output "$SUP/sub"
  # A deinitialised submodule keeps core.worktree, so its checkout must still exist.
  rm -rf "$SUP/sub"
  run main_checkout "$SUBWT"
  assert_failure
}

@test "main_checkout: a bare repo, a directory outside any repo and no directory are nothing" {
  checkout_fixture
  mkdir "$BATS_TEST_TMPDIR/plain"
  for d in "$BARE" "$BATS_TEST_TMPDIR/plain" "$BATS_TEST_TMPDIR/missing"; do
    run main_checkout "$d"
    assert_failure
    assert_output ''
  done
}

@test "is_linked_checkout: only a linked worktree, a submodule's included; no main checkout, bare repo or plain directory" {
  checkout_fixture
  mkdir "$BATS_TEST_TMPDIR/plain" "$CLONE/d"
  run is_linked_checkout "$LINKED"
  assert_success
  run is_linked_checkout "$SUBWT"
  assert_success
  # NEGATIVE CONTROL: the main checkout and its subdirectory, a submodule's own checkout, a bare
  # repo and a directory outside any repo are all rc 1.
  for d in "$CLONE" "$CLONE/d" "$SUP/sub" "$BARE" "$BATS_TEST_TMPDIR/plain" "$BATS_TEST_TMPDIR/missing"; do
    run is_linked_checkout "$d"
    assert_failure
  done
}

@test "forge_repo_name reads the main checkout's name from a linked worktree" {
  checkout_fixture
  run forge_repo_name "$LINKED"
  assert_output clone
}

@test "forge_marked: the working tree's marker, or a fetched Forgejo branch's; never a GitHub remote's (hc-1694)" {
  local r="$BATS_TEST_TMPDIR/fm" gm=(git -c user.name=t -c user.email=t@t -c init.defaultBranch=master)
  "${gm[@]}" init -q "$r"
  git -C "$r" remote add origin https://github.com/o/r.git
  git -C "$r" remote add forgejo https://forgejo.example/o/r.git
  "${gm[@]}" -C "$r" commit -q --allow-empty -m pre
  git -C "$r" update-ref refs/remotes/origin/master HEAD
  run forge_marked "$r"
  assert_failure
  mkdir -p "$r/.forgejo/workflows" && touch "$r/.forgejo/workflows/mirror-to-github.yaml"
  "${gm[@]}" -C "$r" add -A && "${gm[@]}" -C "$r" commit -q -m flip
  run forge_marked "$r"
  assert_success
  git -C "$r" update-ref refs/remotes/origin/master HEAD
  "${gm[@]}" -C "$r" reset -q --hard HEAD~1
  run forge_marked "$r"
  assert_failure
  git -C "$r" update-ref refs/remotes/forgejo/master origin/master
  run forge_marked "$r"
  assert_success
  run forge_marked ""
  assert_failure
}

@test "fleet_forge: an unbuilt fleet-forge exits 127 and names the build, never a quiet no" {
  local lib="$BATS_TEST_TMPDIR/unbuilt/.local/lib"
  mkdir -p "$lib"; cp "$REPO_ROOT/.local/lib/origin-repo.sh" "$lib/"
  run -127 bash -c '. "$1"; forge_marked "$2"' _ "$lib/origin-repo.sh" "$CLONE"
  assert_output --partial 'fleet-forge is not built at'
}

@test "fleet_forge: a held token reaches curl on its stdin and is in no environment; host rules give their codes" {
  local stub="$BATS_TEST_TMPDIR/curl-env"
  printf '#!/bin/sh\nenv > "%s.env"; cat > "%s.in"; echo "[]"\n' "$stub" "$stub" > "$stub"; chmod +x "$stub"
  # a plain shell variable, as so_forgejo_auth leaves it: never exported here
  local SO_FORGEJO_HOSTS=git.example.test SO_CURL=$stub SO_FORGEJO_TOKEN=held-tok-1
  run fleet_forge get git.example.test/o/r pulls
  assert_success; assert_output '[]'
  grep -q held-tok-1 "$stub.in" || fail "the token did not reach curl's stdin"
  ! grep -q held-tok-1 "$stub.env" || fail "the token leaked into curl's environment"
  # NEGATIVE CONTROL: a host not listed is refused before any token is read: auth rc 2, pr rc 1
  SO_FORGEJO_HOSTS=other.test
  run fleet_forge auth git.example.test/o/r
  assert_equal "$status" 2; assert_output --partial 'git.example.test is not in SO_FORGEJO_HOSTS'
  run fleet_forge pr git.example.test/o/r 1
  assert_equal "$status" 1
}

@test "fleet_forge: an unbuilt fleet-forge fails the forge readers and the token env, never a quiet GitHub" {
  local lib="$BATS_TEST_TMPDIR/unbuilt/.local/lib"
  mkdir -p "${lib%/lib}"; cp -r "$REPO_ROOT/.local/lib" "$lib"
  git -C "$CLONE" remote add origin https://github.com/o/r.git
  printf 'tok\n' > "$BATS_TEST_TMPDIR/token"
  # A GitHub PR ref on a GitHub clone, then a token file, as autopull's fetch of the private repo has.
  local ref_rc='. "$1/origin-repo.sh"; rc=0; so_forgejo_repo "$2" >/dev/null || rc=$?; echo "repo rc=$rc"'
  local env_rc='. "$1/origin-repo.sh"; rc=0; FORGEJO_TOKEN_FILE=$3 so_forgejo_git_env || rc=$?; echo "env rc=$rc keys=${GIT_CONFIG_COUNT:-none}"'
  # NEGATIVE CONTROL: the built lib reads the clone as GitHub's (rc 1) and lists the host's helper keys
  SO_FORGEJO_HOSTS=git.example.test run bash -c "$ref_rc; $env_rc" _ "$REPO_ROOT/.local/lib" "$CLONE" "$BATS_TEST_TMPDIR/token"
  assert_line 'repo rc=1'; assert_line 'env rc=0 keys=2'
  # Unbuilt: the repo is unread (127, past 2, so no caller reads it as GitHub's), the env fails and names the build
  SO_FORGEJO_HOSTS=git.example.test run bash -c "$ref_rc; $env_rc" _ "$lib" "$CLONE" "$BATS_TEST_TMPDIR/token"
  assert_line 'repo rc=127'; assert_line 'env rc=127 keys=none'
  assert_output --partial 'fleet-forge is not built at'
  run -127 bash -c '. "$1/origin-repo.sh"; forge_ready' _ "$lib"
  # host_creds says so and still runs git, so autopull's GitHub fetch pulls the commit that builds it
  # (NEGATIVE CONTROL: built, it runs with no warning)
  local creds='. "$1/origin-repo.sh"; gh_has_token() { return 1; }; FORGEJO_TOKEN_FILE=$2 host_creds echo ran'
  SO_FORGEJO_HOSTS=git.example.test run bash -c "$creds" _ "$REPO_ROOT/.local/lib" "$BATS_TEST_TMPDIR/token"
  assert_success; assert_output 'ran'
  SO_FORGEJO_HOSTS=git.example.test run bash -c "$creds" _ "$lib" "$BATS_TEST_TMPDIR/token"
  assert_success; assert_line 'ran'
  assert_line --partial 'host_creds: no Forgejo credential helper (rc 127)'
}

# ar-9875: a landing's fetch lost a ref-lock race to another worktree's ("cannot lock ref
# refs/remotes/origin/agent-96-...: is at X but expected Y", #5917's landing, 2026-12-15). Every fetch
# of agent-land and wt is repo_fetch, and fetches of one repo take turns. The git stub makes the race
# certain: A's fetch holds until B has reached its turn, and a B fetch that runs while A's does fails as
# git's would. The flock shim says B reached its turn, so nothing here waits on a timer.
@test "repo_fetch: two fetches at once from two worktrees of one repo, as agent-land runs them, take turns and both succeed (ar-9875)" {
  command -v flock >/dev/null || skip 'no flock (macOS): only the retry covers a race there'
  local t=$BATS_TEST_TMPDIR line a b rca=0 rcb=0
  local ev=$t/ev bin=$t/bin
  git init -q --bare "$t/origin.git"
  git clone -q "$t/origin.git" "$t/repo" 2>/dev/null
  git -C "$t/repo" -c user.name=t -c user.email=t@t.invalid commit -q --allow-empty -m base
  git -C "$t/repo" push -q origin HEAD:main
  git -C "$t/repo" worktree add -q "$t/repo-a" -b a
  git -C "$t/repo" worktree add -q "$t/repo-b" -b b
  mkdir -p "$bin" && mkfifo "$ev.fifo" "$ev.go"
  exec 7<>"$ev.fifo" # read-write, so no writer blocks on its open
  cat >"$bin/git" <<'STUB'
#!/bin/sh
[ "$3" = fetch ] || exec "$REAL_GIT" "$@"
case $(pwd) in
*/repo-a)
  : >"$EV.busy"
  echo a-fetching >"$EV.fifo"
  read -r _ <"$EV.go"
  "$REAL_GIT" "$@"; rc=$?
  rm -f "$EV.busy"
  exit "$rc" ;;
esac
if [ -e "$EV.busy" ]; then
  echo raced >>"$EV.overlap"
  echo b-raced >"$EV.fifo"
  echo "error: cannot lock ref 'refs/remotes/origin/main': is at 1111111 but expected 2222222" >&2
  exit 1
fi
exec "$REAL_GIT" "$@"
STUB
  printf '%s\n' '#!/bin/sh' '[ ! -e "$EV.busy" ] || echo b-waits >"$EV.fifo"' 'exec "$REAL_FLOCK" "$@"' >"$bin/flock"
  chmod +x "$bin/git" "$bin/flock"
  REAL_GIT=$(command -v git) REAL_FLOCK=$(command -v flock)
  export EV=$ev REAL_GIT REAL_FLOCK PATH="$bin:$PATH" WT_LOCK_DIR="$t/locks"
  (cd "$t/repo-a" && repo_fetch . 0 origin) >"$ev.a" 2>&1 &
  a=$!
  read -r -t 30 -u 7 line || true
  assert_equal "$line" a-fetching
  (cd "$t/repo-b" && repo_fetch . 0 origin) >"$ev.b" 2>&1 &
  b=$!
  line=''
  read -r -t 30 -u 7 line || true
  timeout 30 sh -c 'echo go >"$1"' _ "$ev.go"
  wait "$a" || rca=$?
  wait "$b" || rcb=$?
  # b-raced: B fetched beside A, the race this fixes
  assert_equal "$line" b-waits
  assert_equal "$rca $rcb" '0 0'
  run cat "$ev.a" "$ev.b"
  refute_output --partial 'cannot lock ref'
  [ ! -e "$ev.overlap" ] || fail "fetches overlapped: $(cat "$ev.overlap")"
  # one turn for the repo, named from the git dir both worktrees share, as wt names it
  run ls "$WT_LOCK_DIR"
  assert_output fetch-repo.lock
  assert_equal "$(git -C "$t/repo-b" rev-parse origin/main)" "$(git -C "$t/origin.git" rev-parse main)"
}

# A turn held past REPO_FETCH_LOCK_WAIT, by a hung fetch elsewhere, is skipped: the fetch runs without it and the
# landing goes on. The holder says it holds the lock through a fifo, so nothing waits on a timer but the bound.
@test "repo_fetch: a turn held past REPO_FETCH_LOCK_WAIT is skipped with a note, and the fetch still lands (ar-9875)" {
  command -v flock >/dev/null || skip 'no flock (macOS): nothing takes turns there'
  local t=$BATS_TEST_TMPDIR line holder
  git init -q --bare "$t/origin.git"
  git clone -q "$t/origin.git" "$t/repo" 2>/dev/null
  git -C "$t/repo" -c user.name=t -c user.email=t@t.invalid commit -q --allow-empty -m base
  git -C "$t/repo" push -q origin HEAD:main
  export WT_LOCK_DIR="$t/locks"
  mkdir -p "$WT_LOCK_DIR" && mkfifo "$t/held" "$t/go"
  exec 7<>"$t/held"
  flock "$WT_LOCK_DIR/fetch-repo.lock" sh -c 'echo held >"$1"; read -r _ <"$2"' _ "$t/held" "$t/go" &
  holder=$!
  read -r -t 30 -u 7 line || true
  assert_equal "$line" held
  # a child bash under timeout, so a wait with no bound fails here rather than hanging the suite
  REPO_FETCH_LOCK_WAIT=1 run timeout 30 bash -c '. "$1"; repo_fetch "$2" 0 origin' \
    _ "$REPO_ROOT/.local/lib/origin-repo.sh" "$t/repo"
  timeout 30 sh -c 'echo go >"$1"' _ "$t/go"
  wait "$holder"
  assert_success
  assert_output "repo_fetch: no turn on fetch-repo.lock in 1s, so $t/repo fetches without one"
  assert_equal "$(git -C "$t/repo" rev-parse origin/main)" "$(git -C "$t/origin.git" rev-parse main)"
}

# The fix holds only while no fetch in agent-land or a lib goes around repo_fetch: a raw `git fetch` in code
# (not in a comment or a message) fails here. agent-land is Rust, so its fetches are `agent-core forge fetch` (forge_pr/fetch.rs, run in
# process), and a git argument list there that opens with "fetch" is the raw one.
@test "every git fetch of agent-land and the libs is repo_fetch (ar-9875)" {
  local raw='(^|[;&|({]|\$\()[[:space:]]*([A-Z_]+=[^[:space:]]+[[:space:]]+)*(host_creds[[:space:]]+)?(timeout[[:space:]]+[^[:space:]]+[[:space:]]+|"\$\{[a-z_]+\[@\]\}"[[:space:]]+)?git([[:space:]]+-[Cc][[:space:]]+[^[:space:]]+)*[[:space:]]+fetch([[:space:]]|$)'
  # Left out: repo_fetch's own git run, and fleet_roster_fetch, a roster read whose failure keeps the last roster
  # and never fails a landing (fleet-hosts.sh, which workers source alone).
  run grep -rnE "$raw" "$REPO_ROOT/.local/lib/" --exclude=fleet-hosts.sh
  assert_output --regexp '^[^[:space:]]*/\.local/lib/origin-repo\.sh:[0-9]+: +err=\$\("\$\{bound\[@\]\}" git -C "\$dir" fetch '
  assert_equal "${#lines[@]}" 1
  # Rust: outage.rs fetches a head into private refs of its own, which no other run's fetch races on.
  local rust='(\bgit|args)\(\s*&?\[\s*("-C",[^,]+,\s*)?"fetch"'
  run grep -rlPz "$rust" "$REPO_ROOT/.local/src/fleet/src/land/"
  assert_output "$REPO_ROOT/.local/src/fleet/src/land/outage.rs"
  printf '%s\n' 'git(&["fetch", "-q", &remote])?;' 'Command::new("git").args(["-C", dir, "fetch"])' >"$BATS_TEST_TMPDIR/old.rs"
  run grep -cP "$rust" "$BATS_TEST_TMPDIR/old.rs"
  assert_output 2
  # NEGATIVE CONTROL: each shape the old code had matches; a message naming the command does not
  printf '%s\n' '  out=$(git fetch -q "$remote" 2>&1) || fail fetch' '  host_creds git fetch -q origin x' \
    '  git -C "$d" fetch -q origin' '  git cat-file -e x || git fetch -q "$remote" "$oid"' \
    '  has_commits x || GIT_TERMINAL_PROMPT=0 git -C "$sub" fetch -q 2>/dev/null || true' >"$BATS_TEST_TMPDIR/old"
  run grep -cE "$raw" "$BATS_TEST_TMPDIR/old"
  assert_output 5
  run grep -cE "$raw" <<<'  fail pin "Nothing merged: git fetch $remote, then re-run"'
  assert_output 0
}
