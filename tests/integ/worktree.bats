#!/usr/bin/env bats
# worktree.sh -- the verb contract, as a subprocess. Prefix+F runs `wt new`, Prefix+X runs
# `wt done`, and the Stop hook runs `wt reap`. None of those callers can see a function, so
# what they depend on is exactly this: exit codes, rows on stdout, and which tmux commands
# get issued.
#
# The destructive verbs (reap, gc) are driven against real throwaway repos under
# $BATS_TEST_TMPDIR. Every one of them is asserted by "the directory is STILL THERE" as well
# as by the exit code -- a refusal that returns 1 and deletes anyway would pass a rc-only
# test, and that is the single failure mode that would make this tool worse than nothing.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/git_repo'
  sandbox_init basic

  WT="$REPO_ROOT/.local/src/tmux/worktree.sh"
  export WT

  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com
  export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com

  export WT_ROOT="$SANDBOX/worktrees"
  export WT_PROJECT_MAP="$SANDBOX/no-such-map.json"
  export PANEL_NO_COLOR=1
  unset CLAUDE_CODE_SESSION_ID TMUX_PANE # run from inside a Claude session, `wt done` would arm its sentinel
  mkdir -p "$WT_ROOT"

  # The stub answers has-session with EXISTS by default (wind-down needs that shape).
  # For a worktree nobody is sitting in, "gone" is the honest answer.
  : > "$NOTES_FIXTURE/tmux.no-session"
}

# add_wt <name> [branch] -- a linked worktree off origin/main
add_wt() {
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/$1" -b "${2:-$1}" origin/main
}

# push_lands <wt> <branch> -- after make_repo: commit in <wt>, `git push -u origin <branch>`,
# and assert the commit landed on refs/heads/<branch> while main did not move.
push_lands() {
  local wt="$1" branch="$2" main_before
  main_before=$(git -C "$ORIGIN" rev-parse main)
  printf '%s\n' "$branch" >> "$wt/file.txt"
  git -C "$wt" commit --quiet -am "$branch"
  git -C "$wt" push --quiet -u origin "$branch"
  assert_equal "$(git -C "$ORIGIN" rev-parse "refs/heads/$branch")" "$(git -C "$wt" rev-parse HEAD)"
  assert_equal "$(git -C "$ORIGIN" rev-parse main)" "$main_before"
}

# ── Dispatch ─────────────────────────────────────────────────────────────────

@test "an unknown verb is rejected, not quietly turned into a picker" {
  # Two panels in this repo fall through to fzf on a typo, which blocks forever headless.
  run "$WT" --frobnicate
  assert_failure
  assert_output --partial 'unknown verb'
}

@test "--help prints the header block" {
  run "$WT" --help
  assert_success
  assert_output --partial 'THE WORKTREE IS THE AGENT'
}

# ── Rows ─────────────────────────────────────────────────────────────────────

@test "--list prints one row per linked worktree, main excluded" {
  make_repo
  add_wt repo-agent-1
  add_wt repo-agent-2
  export WT_PROJECT_MAP="$SANDBOX/map.json"
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP"

  run "$WT" --list
  assert_success
  assert_output --partial 'repo-agent-1'
  assert_output --partial 'repo-agent-2'
  # The main checkout is not a worktree you can land in or reap; it must never be a row.
  refute_output --partial "$MAIN	"
}

@test "--list classifies each worktree in the state column" {
  make_repo
  add_wt repo-agent-1                                 # clean, on the trunk
  add_wt repo-agent-2                                 # about to go dirty
  printf 'edit\n' > "$WT_ROOT/repo-agent-2/file.txt"
  add_wt repo-agent-3                                 # about to go unlanded
  printf 'work\n' > "$WT_ROOT/repo-agent-3/file.txt"
  git -C "$WT_ROOT/repo-agent-3" commit --quiet -am work
  export WT_PROJECT_MAP="$SANDBOX/map.json"
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP"

  state() { "$WT" --list | awk -F'\t' -v n="$1" '$2==n {print $4}'; }
  assert_equal "$(state repo-agent-1)" reapable
  assert_equal "$(state repo-agent-2)" dirty
  assert_equal "$(state repo-agent-3)" unlanded
}

@test "--list is empty and succeeds when there is nothing to list" {
  run "$WT" --list
  assert_success
  assert_output ''
}

# ── new ──────────────────────────────────────────────────────────────────────

@test "new cuts agent-1 off the trunk and opens a session named after the directory" {
  make_repo
  run "$WT" new -c "$MAIN"
  assert_success
  assert_output --partial 'repo-agent-1'

  [ -d "$WT_ROOT/repo-agent-1" ] || fail "the worktree directory was not created"
  assert_regex "$(git -C "$WT_ROOT/repo-agent-1" branch --show-current)" '^agent-1-[0-9]{6}-[0-9]{6}$'
  # The session name IS the directory basename -- that identity is what sessionizer and
  # agent-panel both parse.
  assert_called 'new-session -ds repo-agent-1'
  assert_called "-c $WT_ROOT/repo-agent-1"
}

@test "a fresh worktree branch pushes to its own name, never to main (ar-746)" {
  # Both ways a branch is cut here track origin/main: `wt new` (-b agent-N-<stamp> origin/main) and
  # the CLAUDE.md recipe (-b <branch> origin/main). Under git's default push.default=simple,
  # `git push -u origin <branch>` goes to <branch>. Under push.default=upstream it goes to
  # main, so a repo config carrying that value breaks the recipe.
  make_repo
  run "$WT" new -c "$MAIN"
  assert_success
  assert_equal "$(git -C "$WT_ROOT/repo-agent-1" rev-parse --abbrev-ref '@{upstream}')" origin/main
  push_lands "$WT_ROOT/repo-agent-1" "$(git -C "$WT_ROOT/repo-agent-1" branch --show-current)"

  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-recipe" -b fix/recipe origin/main
  assert_equal "$(git -C "$WT_ROOT/repo-recipe" rev-parse --abbrev-ref '@{upstream}')" origin/main
  push_lands "$WT_ROOT/repo-recipe" fix/recipe
  assert_equal "$(git -C "$WT_ROOT/repo-recipe" rev-parse --abbrev-ref '@{upstream}')" origin/fix/recipe

  # Negative control: the same push under push.default=upstream lands on main and creates no
  # fix/control, which is what push_lands' two assertions reject.
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-control" -b fix/control origin/main
  git -C "$MAIN" config push.default upstream
  printf 'control\n' >> "$WT_ROOT/repo-control/file.txt"
  git -C "$WT_ROOT/repo-control" commit --quiet -am control
  git -C "$WT_ROOT/repo-control" push --quiet -u origin fix/control
  assert_equal "$(git -C "$ORIGIN" rev-parse main)" "$(git -C "$WT_ROOT/repo-control" rev-parse HEAD)"
  run git -C "$ORIGIN" rev-parse --verify --quiet refs/heads/fix/control
  assert_failure
}

@test "new --server --detach opens the session on that server and focuses nothing" {
  # fleet-dispatch runs from a timer with no tmux of its own and puts sessions on the lab
  # server; attaching would grab a terminal it does not have.
  make_repo
  WT_NEW_CMD='true' run "$WT" new --server lab --detach -c "$MAIN"
  assert_success
  assert_output --partial 'repo-agent-1'
  assert_called 'tmux -L lab new-session -ds repo-agent-1'
  assert_not_called 'attach'
  assert_not_called 'switch-client'
}

@test "new --detach inside tmux opens the session without switching to it" {
  make_repo
  TMUX="/tmp/fake,1,0" run "$WT" new --detach -c "$MAIN"
  assert_success
  assert_called 'new-session -ds repo-agent-1'
  assert_not_called 'switch-client'
}

@test "new --server still sees a session live on the DEFAULT server" {
  # Routing calls to lab must not stop the default server being asked: a slot whose
  # session sits there is taken, so the next slot is cut.
  command -v python3 >/dev/null || skip "python3 needed to make a socket"
  make_repo
  export TMUX_TMPDIR
  TMUX_TMPDIR="$(mktemp -d /tmp/wtx.XXXXXX)"
  mkdir -p "$TMUX_TMPDIR/tmux-$(id -u)"
  for s in default lab; do
    unix_sock "$TMUX_TMPDIR/tmux-$(id -u)/$s"
  done
  printf 'repo-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  WT_NEW_CMD='true' run "$WT" new --server lab --detach -c "$MAIN"
  rm -rf "$TMUX_TMPDIR"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-2
}

# A worktree the human cuts lands on the `@agents` world (lab), whichever world the key was pressed
# in and whichever world declares its repo: every worktree session is on lab, only main checkouts
# are in hub (2026-11-12, the human). 2026-10-28: Prefix+F pressed on hub put three playground
# agents on hub's socket while 23 siblings sat on lab.
declare_game_in_hub() {
  export TMUX_SERVERS_DIR="$SANDBOX/manifests"
  mkdir -p "$TMUX_SERVERS_DIR"
  # `~`, because $SANDBOX has a space and the manifest format is whitespace-delimited.
  printf 'hub ~/hub\n?game ~/dev/game\n' > "$TMUX_SERVERS_DIR/hub.conf"
  printf '@agents\n' > "$TMUX_SERVERS_DIR/lab.conf"
  make_repo "$HOME/dev/game"
}

@test "new pressed in hub, where its repo is declared, makes the session on lab and hops there" {
  declare_game_in_hub
  export TMUX=/tmp/tmux-stub/hub,1,0
  run "$WT" new -c "$MAIN"
  assert_success
  assert_equal "${lines[-1]}" game-agent-1
  assert_called 'tmux -L lab new-session -ds game-agent-1'
  assert_called 'land lab game-agent-1'
  assert_not_called 'switch-client'
  assert_not_called 'tmux -L hub new-session'
}

@test "new pressed on lab stays put, with no hop" {
  declare_game_in_hub
  export TMUX=/tmp/tmux-stub/lab,1,0
  run "$WT" new -c "$MAIN"
  assert_success
  assert_called 'switch-client -t game-agent-1'
  assert_not_called 'tmx goto'
  assert_not_called 'tmux -L lab new-session'
}

@test "new with no world declaring @agents stays on the world it was pressed in" {
  declare_game_in_hub
  rm "$TMUX_SERVERS_DIR/lab.conf"
  export TMUX=/tmp/tmux-stub/hub,1,0
  run "$WT" new -c "$MAIN"
  assert_success
  assert_called 'switch-client -t game-agent-1'
  assert_not_called 'tmx goto'
}

@test "new --server still wins over the agent world" {
  declare_game_in_hub
  WT_NEW_CMD='true' run "$WT" new --server elsewhere --detach -c "$MAIN"
  assert_success
  assert_called 'tmux -L elsewhere new-session -ds game-agent-1'
  assert_not_called 'tmux -L lab'
  assert_not_called 'tmx goto'
}

@test "new run INSIDE a worktree cuts the next slot of the same repo" {
  # The bug this exists to prevent: resolving the repo with --show-toplevel instead of
  # --git-common-dir yields `repo-agent-1` as the repo, and the second worktree is called
  # repo-agent-1-agent-1.
  make_repo
  "$WT" new -c "$MAIN" > /dev/null
  # The caller's pane is sitting in agent-1, which is what makes it busy -- without that,
  # a clean agent-1 is idle and `new` would rightly recycle it.
  printf '%s\n' "$WT_ROOT/repo-agent-1" > "$NOTES_FIXTURE/tmux.panes"
  run "$WT" new -c "$WT_ROOT/repo-agent-1"
  assert_success
  # The session name is the LAST line of stdout -- git's own "Preparing worktree" progress
  # goes to stderr, which bats' `run` merges into $output. Pin the contract, not the noise.
  assert_equal "${lines[-1]}" repo-agent-2
  [ -d "$WT_ROOT/repo-agent-2" ] || fail "second worktree not created"
  [ ! -d "$WT_ROOT/repo-agent-1-agent-1" ] || fail "resolved the repo from the worktree, not the main checkout"
}

@test "new RECYCLES an idle landed worktree in place, keeping its ignored build state" {
  # Slot 1 holds a merged feature branch with nobody in it. `new` takes it back as agent-1
  # at the trunk, drops the merged branch the way reap would, and leaves ignored files
  # (Unity's Library/, node_modules) where they are.
  make_repo
  printf 'cache/\n' > "$MAIN/.gitignore"
  git -C "$MAIN" add .gitignore
  git -C "$MAIN" commit --quiet -m ignore
  git -C "$MAIN" push --quiet origin main
  add_wt repo-agent-1 feat/done
  mkdir -p "$WT_ROOT/repo-agent-1/cache"
  : > "$WT_ROOT/repo-agent-1/cache/built"

  run "$WT" new -c "$MAIN"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-1
  assert_output --partial 'reusing idle repo-agent-1'
  assert_regex "$(git -C "$WT_ROOT/repo-agent-1" branch --show-current)" '^agent-1-[0-9]{6}-[0-9]{6}$'
  assert_equal "$(git -C "$WT_ROOT/repo-agent-1" rev-parse HEAD)" "$(git -C "$MAIN" rev-parse origin/main)"
  [ -f "$WT_ROOT/repo-agent-1/cache/built" ] || fail "the ignored build cache was thrown away"
  run git -C "$MAIN" show-ref --verify --quiet refs/heads/feat/done
  assert_failure
  [ ! -d "$WT_ROOT/repo-agent-2" ] || fail "cut a new slot instead of reusing the idle one"
}

@test "new refuses while a live process holds this repo's lock" {
  # Prefix+F runs in the background, so nothing serializes two presses; both would pick the
  # same slot. $$ is this test's own shell, so the holder is alive.
  make_repo
  mkdir -p "$HOME/.local/state/wt"
  ln -s "$$" "$HOME/.local/state/wt/new-repo.lock"
  WT_LOCK_WAIT=0 run "$WT" new -c "$MAIN"
  assert_failure
  assert_output --partial 'already preparing a worktree for repo'
  [ ! -d "$WT_ROOT/repo-agent-1" ] || fail "cut a worktree while another new held the lock"
  [ -L "$HOME/.local/state/wt/new-repo.lock" ] || fail "removed a lock it did not own"
}

@test "new waits for a live holder of this repo's lock and cuts its worktree once that holder exits (ar-1282)" {
  # Dispatch starts items in parallel, so two starts in one repo meet this lock; the second used to die.
  # The holder is a child that exits by itself well inside the wait, so the outcome does not depend on timing.
  make_repo
  mkdir -p "$HOME/.local/state/wt"
  sleep 2 &
  local holder=$!
  ln -s "$holder" "$HOME/.local/state/wt/new-repo.lock"
  WT_LOCK_WAIT=60 run "$WT" new -c "$MAIN"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-1
  ! kill -0 "$holder" 2>/dev/null || fail "new went ahead while the holder was still alive"
}

@test "new takes over a lock whose holder is dead, and releases its own on exit" {
  # A SIGKILLed new never runs its EXIT trap; its lock must not block the next press forever.
  make_repo
  sh -c 'exit 0' &
  local dead=$!
  wait "$dead"
  mkdir -p "$HOME/.local/state/wt"
  ln -s "$dead" "$HOME/.local/state/wt/new-repo.lock"
  run "$WT" new -c "$MAIN"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-1
  [ ! -e "$HOME/.local/state/wt/new-repo.lock" ] && [ ! -L "$HOME/.local/state/wt/new-repo.lock" ] ||
    fail "the lock outlived the run"
}

@test "new lets the repo lock go once it claims its slot, so a second new of the repo cuts the next slot while the first still prepares (ar-4935)" {
  # A dispatch round launches its starts at once; with the lock held to exit, starts in one repo ran one after
  # another. A git wrapper on the first new's PATH parks it in its fetch, then in its worktree add.
  make_repo
  local real st="$HOME/.local/state/wt"
  real=$(command -v git)
  mkdir -p "$SANDBOX/gitbin"
  mkfifo "$SANDBOX/at-fetch" "$SANDBOX/go-fetch" "$SANDBOX/at-add" "$SANDBOX/go-add"
  cat > "$SANDBOX/gitbin/git" <<EOS
#!/usr/bin/env bash
case " \$* " in *" fetch "*) step=fetch ;; *" worktree add "*) step=add ;; *) step='' ;; esac
if [ -n "\$step" ] && mkdir "$SANDBOX/held-\$step" 2>/dev/null; then # each wait has a guard: a failed check leaves none hung
  timeout 30 bash -c 'echo in > "\$1"' _ "$SANDBOX/at-\$step"; timeout 30 cat "$SANDBOX/go-\$step" >/dev/null
fi
exec $(printf '%q' "$real") "\$@"
EOS
  chmod +x "$SANDBOX/gitbin/git"
  # fd 3 closed: bats waits on whatever holds it, and a check that fails leaves the first new parked.
  PATH="$SANDBOX/gitbin:$PATH" "$WT" new -c "$MAIN" > "$SANDBOX/first.out" 2>&1 3>&- &
  local first=$!
  go() { timeout 10 bash -c ': > "$1"' _ "$SANDBOX/go-$1" || true; }
  bail() { kill "$first" 2>/dev/null; fail "$1: $(cat "$SANDBOX/first.out")"; }
  timeout 30 cat "$SANDBOX/at-fetch" >/dev/null || bail "the first new never fetched"
  [ -L "$st/slot-repo-agent-1.claim" ] || bail "the first new holds no claim on its slot"
  # Fetches of one repo take turns: four racing ones could each lose the ref race twice.
  ! flock -n "$st/fetch-repo.lock" true || bail "the fetch holds no turn on fetch-repo.lock"
  go fetch
  timeout 30 cat "$SANDBOX/at-add" >/dev/null || bail "the first new never added its tree"
  # No wait on the lock: the first let it go, and its claim keeps slot 1 out of this pick.
  WT_LOCK_WAIT=0 run "$WT" new -c "$MAIN"
  go add
  wait "$first" || fail "the first new failed: $(cat "$SANDBOX/first.out")"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-2
  assert_equal "$(tail -n 1 "$SANDBOX/first.out")" repo-agent-1
  [ -d "$WT_ROOT/repo-agent-1" ] && [ -d "$WT_ROOT/repo-agent-2" ] || fail "a slot was not cut"
  [ -z "$(find "$st" -name 'slot-*.claim')" ] || fail "a claim outlived its new"
  # A claim whose process is gone holds nothing: slot 1, clean and recyclable, is picked again.
  sh -c 'exit 0' & local dead=$!; wait "$dead"
  ln -s "$dead" "$st/slot-repo-agent-1.claim"
  run "$WT" new -c "$MAIN"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-1
}

@test "inside tmux, new lands you in the session BEFORE the slow work, which runs in its pane" {
  # The background version did fetch + checkout first (a whole asset-library fetch, once)
  # with nothing on screen, then switch-client yanked you out of wherever you had gone.
  make_repo
  export TMUX=/tmp/tmux-stub/default,1,0
  run "$WT" new -c "$MAIN"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-1
  assert_called 'new-session -ds repo-agent-1'
  assert_called '_prepare'
  assert_called 'switch-client -t repo-agent-1'
  [ ! -d "$WT_ROOT/repo-agent-1" ] || fail "did the checkout before landing"
  [ ! -L "$HOME/.local/state/wt/new-repo.lock" ] || fail "kept the lock after the session claimed the slot"

  # ...and the pane's command does the work, then becomes a shell in the worktree.
  SHELL="$(type -P true)" run "$WT" _prepare "$MAIN" "$WT_ROOT/repo-agent-1" 1 fresh
  assert_success
  assert_output --partial 'ready'
  assert_regex "$(git -C "$WT_ROOT/repo-agent-1" branch --show-current)" '^agent-1-[0-9]{6}-[0-9]{6}$'
}

@test "inside tmux, new hands WT_NEW_CMD to the pane, which runs it in the worktree" {
  # 2026-10-28: the pane got the tmux server's environment, not the caller's, so a session
  # `wt new` opened from inside tmux for a command came up as a bare shell.
  make_repo
  export TMUX=/tmp/tmux-stub/default,1,0
  WT_NEW_CMD='touch ran-here' run "$WT" new --detach -c "$MAIN"
  assert_success
  assert_called '_prepare'
  assert_called 'wt\ run'
  assert_equal "$(cat "$HOME"/.local/state/wt/cmd/cmd.*)" 'touch ran-here'

  # The pane's _prepare gets the `wt run` of the staged file, and becomes it in the worktree.
  f=$(ls "$HOME"/.local/state/wt/cmd/cmd.*)
  WT_NEW_CMD='' SHELL="$(type -P bash)" run "$WT" _prepare "$MAIN" "$WT_ROOT/repo-agent-1" 1 fresh "$(printf '%q ' agent-core wt run "$f")"
  assert_success
  [ -e "$WT_ROOT/repo-agent-1/ran-here" ] || fail "the pane did not run the command in the worktree"
  [ ! -e "$f" ] || fail "wt run left the command's file behind"
}

# ar-6527: a dispatch start's command carries the item's whole brief, and tmux refuses a command
# over about 16 KB ("command too long"): one 15 KB brief failed every kick on 2026-11-29 and held
# the queue behind it. The command goes to the pane through a file, so tmux sees a short `wt run`.
@test "new hands a command past tmux's limit to the pane whole, through a file" {
  make_repo
  long="printf %s $(head -c 20000 /dev/zero | tr '\0' x) > ran-long"
  WT_NEW_CMD="$long" run "$WT" new --server lab --detach -c "$MAIN"
  assert_success
  assert_called 'tmux -L lab new-session -ds repo-agent-1'
  assert_called 'wt run'
  [ "$(wc -c < "$NOTES_FIXTURE/calls.log")" -lt 4000 ] || fail "the command rode on the tmux command line"
  f=$(ls "$HOME"/.local/state/wt/cmd/cmd.*)
  assert_equal "$(stat -c %a "$f")" 600
  assert_equal "$(cat "$f")" "$long"
  cd "$WT_ROOT/repo-agent-1"
  SHELL="$(type -P bash)" run agent-core wt run "$f"
  assert_success
  assert_equal "$(wc -c < ran-long)" 20000
  [ ! -e "$f" ] || fail "wt run left the command's file behind"
}

@test "new --claude starts Claude in the pane through claude-acct run, the launcher cl uses" {
  make_repo
  export TMUX=/tmp/tmux-stub/default,1,0
  run "$WT" new --claude --detach -c "$MAIN"
  assert_success
  assert_equal "$(cat "$HOME"/.local/state/wt/cmd/cmd.*)" 'claude-acct run'
  # Negative control: without --claude the pane is a plain shell.
  : >"$NOTES_FIXTURE/calls.log"
  run "$WT" new --detach -c "$MAIN"
  assert_success
  assert_not_called 'claude-acct'
}

@test "a second press while the first is still preparing takes the NEXT slot" {
  # The first press's session exists but its worktree does not yet: the session alone
  # must pin the slot, or both presses would cut agent-1.
  make_repo
  export TMUX=/tmp/tmux-stub/default,1,0
  run "$WT" new -c "$MAIN"
  assert_success
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  printf 'repo-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions"
  run "$WT" new -c "$MAIN"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-2
}

@test "a failed prepare leaves the error on screen and a shell in the main checkout" {
  make_repo
  SHELL="$(type -P true)" run "$WT" _prepare "$MAIN" "$WT_ROOT/repo-agent-1" 1 recycle
  assert_success
  assert_output --partial 'FAILED'
  [ ! -d "$WT_ROOT/repo-agent-1" ] || fail "made a worktree out of a failed recycle"
}

@test "new does not recycle a worktree whose session is live on ANOTHER server" {
  # The real socket path, end to end: tmux_live_servers finds lab's socket, and the stub
  # says lab holds repo-agent-1. Short path, a unix socket path is capped near 104 bytes.
  command -v python3 >/dev/null || skip "python3 needed to make a socket"
  make_repo
  add_wt repo-agent-1 feat/done
  export TMUX_TMPDIR
  TMUX_TMPDIR="$(mktemp -d /tmp/wtx.XXXXXX)"
  mkdir -p "$TMUX_TMPDIR/tmux-$(id -u)"
  unix_sock "$TMUX_TMPDIR/tmux-$(id -u)/lab"
  printf 'repo-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run "$WT" new -c "$MAIN"
  rm -rf "$TMUX_TMPDIR"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-2
  assert_equal "$(git -C "$WT_ROOT/repo-agent-1" branch --show-current)" feat/done
}

@test "Prefix+F runs new in the background so tmux keeps taking keys" {
  # A blocking run-shell froze the client for the fetch plus the checkout, which on a Unity
  # repo is many seconds.
  run grep -E "^bind (-N \"[^\"]*\" )?F .*run-shell -b .*wt new" "$REPO_ROOT/.tmux.conf"
  assert_success
}

@test "new takes a slot whose only remnant is an agent-N branch, and leaves that branch alone" {
  make_repo
  git -C "$MAIN" branch agent-1 origin/main
  git -C "$MAIN" commit --quiet --allow-empty -m only-copy
  git -C "$MAIN" branch -f agent-1 HEAD
  run "$WT" new -c "$MAIN"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-1
  assert_regex "$(git -C "$WT_ROOT/repo-agent-1" branch --show-current)" '^agent-1-[0-9]{6}-[0-9]{6}$'
  assert_equal "$(git -C "$MAIN" rev-parse agent-1)" "$(git -C "$MAIN" rev-parse HEAD)"
}

@test "new NEVER recycles an idle worktree with uncommitted work" {
  make_repo
  add_wt repo-agent-1 agent-1
  printf 'wip\n' > "$WT_ROOT/repo-agent-1/file.txt"

  run "$WT" new -c "$MAIN"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-2
  assert_equal "$(cat "$WT_ROOT/repo-agent-1/file.txt")" wip
}

@test "new from a pane whose directory was deleted resolves the repo from the path" {
  # Prefix+F passes #{pane_current_path}, which tmux reports as `<path> (deleted)` once the
  # directory is gone. The path re-created at the same place still names the repo.
  make_repo
  run "$WT" new -c "$MAIN (deleted)"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-1
}

@test "new from a deleted directory with nothing back in its place says so" {
  run "$WT" new -c "$SANDBOX/gone (deleted)"
  assert_failure
  assert_output --partial "this pane's directory was deleted: $SANDBOX/gone"
}

@test "new outside any git repository fails instead of guessing" {
  mkdir -p "$SANDBOX/elsewhere"
  run "$WT" new -c "$SANDBOX/elsewhere"
  assert_failure
  assert_output --partial 'not inside a git repository'
}

# ── reap: the refusals. Each asserts the directory SURVIVES. ────────────────

@test "reap REFUSES a dirty worktree and leaves it on disk" {
  make_repo
  add_wt repo-agent-1
  printf 'edit\n' > "$WT_ROOT/repo-agent-1/file.txt"

  run "$WT" reap "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'dirty'
  [ -d "$WT_ROOT/repo-agent-1" ] || fail "REFUSED and deleted it anyway -- the worst possible outcome"
  assert_equal "$(cat "$WT_ROOT/repo-agent-1/file.txt")" edit
}

@test "reap REFUSES a worktree with unpushed commits and leaves it on disk" {
  make_repo
  add_wt repo-agent-1
  printf 'work\n' > "$WT_ROOT/repo-agent-1/file.txt"
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -am work

  run "$WT" reap "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'unpushed'
  [ -d "$WT_ROOT/repo-agent-1" ] || fail "deleted a worktree holding the only copy of a commit"
}

@test "reap REFUSES while a tmux session for the worktree is live" {
  make_repo
  add_wt repo-agent-1
  rm -f "$NOTES_FIXTURE/tmux.no-session" # stub: has-session now reports EXISTS

  run "$WT" reap "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'session is live'
  [ -d "$WT_ROOT/repo-agent-1" ] || fail "pulled the tree out from under a live session"
}

@test "reap REFUSES a main checkout and leaves it on disk" {
  make_repo
  run "$WT" reap "$MAIN"
  assert_failure
  assert_output --partial 'main checkout'
  [ -d "$MAIN" ] || fail "deleted a main checkout"
}

# ── reap: the pass ───────────────────────────────────────────────────────────

@test "reap removes a clean, landed worktree" {
  make_repo
  add_wt repo-agent-1
  run "$WT" reap "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output --partial 'reaped repo-agent-1'
  [ ! -d "$WT_ROOT/repo-agent-1" ] || fail "reported success without removing anything"
  # and git agrees it is gone, not just the directory
  refute_line --partial "$WT_ROOT/repo-agent-1" < <(git -C "$MAIN" worktree list)
}

@test "reap holds the slot's claim while it removes the tree, so a new beside it cuts another slot (ar-11282)" {
  # A closing session's reap removed an idle tree that a dispatch start had just picked to recycle, and the
  # start failed "could not reset idle worktree". A git wrapper parks the reap in its worktree remove.
  make_repo
  add_wt repo-agent-1
  local real st="$HOME/.local/state/wt"
  real=$(command -v git)
  mkdir -p "$SANDBOX/gitbin"
  mkfifo "$SANDBOX/at-remove" "$SANDBOX/go-remove"
  cat > "$SANDBOX/gitbin/git" <<EOS
#!/usr/bin/env bash
case " \$* " in *" worktree remove "*)
  if mkdir "$SANDBOX/held-remove" 2>/dev/null; then # each wait has a guard: a failed check leaves none hung
    timeout 30 bash -c 'echo in > "\$1"' _ "$SANDBOX/at-remove"; timeout 30 cat "$SANDBOX/go-remove" >/dev/null
  fi ;;
esac
exec $(printf '%q' "$real") "\$@"
EOS
  chmod +x "$SANDBOX/gitbin/git"
  PATH="$SANDBOX/gitbin:$PATH" "$WT" reap "$WT_ROOT/repo-agent-1" > "$SANDBOX/reap.out" 2>&1 3>&- &
  local reaper=$!
  bail() { kill "$reaper" 2>/dev/null; fail "$1: $(cat "$SANDBOX/reap.out")"; }
  timeout 30 cat "$SANDBOX/at-remove" >/dev/null || bail "the reap never reached its remove"
  [ "$(readlink "$st/slot-repo-agent-1.claim")" = "$reaper" ] || bail "the reap holds no claim on its slot"
  WT_LOCK_WAIT=0 run "$WT" new -c "$MAIN"
  timeout 10 bash -c ': > "$1"' _ "$SANDBOX/go-remove" || true
  wait "$reaper" || fail "the reap failed: $(cat "$SANDBOX/reap.out")"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-2
  refute_output --partial 'reusing idle repo-agent-1'
  [ ! -d "$WT_ROOT/repo-agent-1" ] || fail "the reap kept the tree"
  [ ! -L "$st/slot-repo-agent-1.claim" ] || fail "the reap's claim outlived it"
}

@test "reap keeps a tree a wt new has claimed, and leaves that claim alone (ar-11282)" {
  make_repo
  add_wt repo-agent-1
  local st="$HOME/.local/state/wt"
  mkdir -p "$st"
  ln -s "$$" "$st/slot-repo-agent-1.claim"
  run "$WT" reap "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'kept repo-agent-1: a wt new is preparing it'
  [ -d "$WT_ROOT/repo-agent-1" ] || fail "removed a tree a wt new had claimed"
  assert_equal "$(readlink "$st/slot-repo-agent-1.claim")" "$$"
}

@test "a dead claim is taken over by one taker at a time, and a guard a killed taker left goes after a minute (ar-11282)" {
  make_repo
  add_wt repo-agent-1
  local st="$HOME/.local/state/wt" dead
  mkdir -p "$st/slot-repo-agent-1.claim.take"
  sh -c 'exit 0' & dead=$!; wait "$dead"
  ln -s "$dead" "$st/slot-repo-agent-1.claim"
  # Another taker is inside its takeover: this one keeps out, so the two never both hold the slot.
  run "$WT" reap "$WT_ROOT/repo-agent-1"
  assert_failure
  [ -d "$WT_ROOT/repo-agent-1" ] || fail "took over a claim another taker was taking over"
  touch -d '2 minutes ago' "$st/slot-repo-agent-1.claim.take"
  run "$WT" reap "$WT_ROOT/repo-agent-1"
  assert_success
  [ ! -d "$WT_ROOT/repo-agent-1" ] || fail "a stale guard pinned the slot"
  [ ! -e "$st/slot-repo-agent-1.claim" ] && [ ! -e "$st/slot-repo-agent-1.claim.take" ] || fail "the takeover left its claim or guard"
}

# ── gc ───────────────────────────────────────────────────────────────────────

@test "gc reaps the eligible and NAMES the ones it kept, with the reason" {
  make_repo
  add_wt repo-agent-1                                  # reapable
  add_wt repo-agent-2                                  # dirty
  printf 'edit\n' > "$WT_ROOT/repo-agent-2/file.txt"

  run "$WT" gc
  assert_success
  assert_output --partial 'reaped'
  assert_output --partial 'repo-agent-1'
  # A silent skip is the failure mode: a sweep that quietly leaves things behind reads as
  # "everything was clean".
  assert_output --partial 'kept'
  assert_output --partial 'dirty'
  [ ! -d "$WT_ROOT/repo-agent-1" ] || fail "eligible worktree survived gc"
  [ -d "$WT_ROOT/repo-agent-2" ] || fail "gc deleted a dirty worktree"
}

@test "gc names a kept tree nobody is in as held, and counts it" {
  # A dirty tree whose owner is gone is held every night forever; the kept line is the only
  # place anyone will notice it, so it has to say so.
  make_repo
  add_wt repo-agent-2
  printf 'edit\n' > "$WT_ROOT/repo-agent-2/file.txt"
  run "$WT" gc --dry-run
  assert_success
  assert_line --regexp '^kept +repo-agent-2 +held +dirty'
  assert_output --partial '1 kept, 0 skipped; landed 0, husk 0, claimed 0, held 1,'
  [ -d "$WT_ROOT/repo-agent-2" ] || fail "gc deleted a held worktree"
}

@test "gc calls a dirty tree with a live session claimed, not held" {
  make_repo
  add_wt repo-agent-2
  printf 'edit\n' > "$WT_ROOT/repo-agent-2/file.txt"
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  printf 'repo-agent-2\n' > "$NOTES_FIXTURE/tmux.sessions"
  run "$WT" gc --dry-run
  assert_success
  assert_line --regexp '^kept +repo-agent-2 +claimed +dirty'
  assert_output --partial 'claimed 1, held 0,'
}

@test "gc: merged slot branches are deleted, an unmerged or checked-out one is not" {
  make_repo
  add_wt repo-keep agent-3                              # checked out, dirty: tree and branch stay
  printf 'edit\n' > "$WT_ROOT/repo-keep/file.txt"
  git -C "$MAIN" branch agent-7 origin/main              # merged, checked out nowhere
  git -C "$MAIN" branch worktree-agent-ab12 origin/main  # same, the harness's name
  git -C "$MAIN" branch agent-4-261110-120000 origin/main  # same, a stamped cut
  git -C "$MAIN" branch agent-104 origin/main            # same, past two digits
  git -C "$MAIN" branch agent-104-261222-120000 origin/main
  git -C "$MAIN" branch agent-5-hotfix origin/main       # merged, agent-shaped, not a slot
  git -C "$MAIN" branch feature origin/main              # merged, but not a slot branch
  git -C "$MAIN" branch agent-8 origin/main
  git -C "$MAIN" worktree add --quiet "$SANDBOX/side" agent-8
  git -C "$SANDBOX/side" commit --quiet --allow-empty -m unmerged
  git -C "$MAIN" worktree remove --force "$SANDBOX/side"  # agent-8 now has a commit and no tree

  run "$WT" gc --dry-run
  assert_success
  assert_output --partial 'would delete agent-7'
  git -C "$MAIN" rev-parse --verify --quiet agent-7 >/dev/null || fail "a dry run deleted a branch"

  run "$WT" gc
  assert_success
  assert_output --partial 'deleted agent-7'
  assert_output --partial 'deleted worktree-agent-ab12'
  assert_output --partial 'deleted agent-4-261110-120000'
  assert_line 'repo: deleted agent-104'
  assert_line 'repo: deleted agent-104-261222-120000'
  refute_output --partial 'agent-5-hotfix'
  refute_output --partial 'agent-3'
  git -C "$MAIN" rev-parse --verify --quiet agent-7 >/dev/null && fail "merged slot branch survived gc"
  git -C "$MAIN" rev-parse --verify --quiet worktree-agent-ab12 >/dev/null && fail "merged harness branch survived gc"
  git -C "$MAIN" rev-parse --verify --quiet feature >/dev/null || fail "gc deleted a branch that is not a slot"
  git -C "$MAIN" rev-parse --verify --quiet agent-5-hotfix >/dev/null || fail "gc deleted an agent-shaped branch that is not a slot"
  git -C "$MAIN" rev-parse --verify --quiet agent-8 >/dev/null || fail "gc deleted an unmerged branch"
  git -C "$MAIN" rev-parse --verify --quiet agent-3 >/dev/null || fail "gc deleted a checked-out branch"
  [ -d "$WT_ROOT/repo-keep" ] || fail "gc deleted a dirty worktree"
}

@test "gc: a repo with no trees left is pruned when named; a symlink to a repo is never pruned" {
  make_repo
  git -C "$MAIN" branch agent-7 origin/main
  run "$WT" gc "$MAIN"
  assert_success
  assert_output --partial 'no worktrees to consider'
  git -C "$MAIN" rev-parse --verify --quiet agent-7 >/dev/null && fail "merged slot branch survived gc of a treeless repo"

  git -C "$MAIN" branch agent-9 origin/main
  ln -s "$MAIN" "$WT_ROOT/linked"
  run "$WT" gc
  assert_success
  git -C "$MAIN" rev-parse --verify --quiet agent-9 >/dev/null || fail "gc pruned a repo it reached through a symlink"
}

@test "gc --dry-run removes NOTHING" {
  make_repo
  add_wt repo-agent-1
  run "$WT" gc --dry-run
  assert_success
  assert_output --partial 'would reap'
  assert_output --partial 'nothing removed'
  [ -d "$WT_ROOT/repo-agent-1" ] || fail "a dry run deleted a worktree"
}

@test "gc over an empty list says so rather than reporting a clean sweep" {
  # Every tooling failure in this tree has been a silent success: a gate that ran over zero
  # inputs and said "done". An empty candidate list is a RESULT and has to be spoken aloud.
  run "$WT" gc
  assert_success
  assert_output --partial 'no worktrees to consider'
}

@test "gc scoped to a repo covers worktrees that live OUTSIDE \$WT_ROOT" {
  # ~/dev/bnb/platform has 35 sibling worktrees that predate this tool and none of them are
  # under ~/.worktrees. `gc <repo>` is the verb that can see them at all.
  make_repo
  git -C "$MAIN" worktree add --quiet "$SANDBOX/sibling-wt" -b sibling origin/main
  run "$WT" gc "$MAIN" --dry-run
  assert_success
  assert_output --partial 'sibling-wt'
  [ -d "$SANDBOX/sibling-wt" ] || fail "a dry run deleted a worktree"
}

# ── done: the one-shot teardown ──────────────────────────────────────────────
#
# `done` exists because you CANNOT do this by hand from inside the session: `tmux
# kill-session` takes your shell with it, so a chained `wt reap` never runs. So the two
# things worth pinning are that the refusal happens BEFORE anything is killed (afterwards
# there is no terminal to print it to), and that the kill and the reap go to the tmux server
# in that order.

@test "done REFUSES a dirty worktree and kills NOTHING" {
  # The critical one. A refusal that arrives after the session is dead is not a refusal --
  # the terminal that would have shown it is gone, and so is the worktree.
  make_repo
  add_wt repo-agent-1
  printf 'edit\n' > "$WT_ROOT/repo-agent-1/file.txt"
  # TMUX set, so `done` takes the DEFERRED path -- the one where the check has to happen
  # up front. Without this the test passes through the direct-reap fallback, which re-checks
  # anyway, and asserts nothing about the pre-kill guard.
  export TMUX=fake

  run "$WT" done "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'dirty'
  [ -d "$WT_ROOT/repo-agent-1" ] || fail "refused and deleted it anyway"
  assert_not_called 'tmux-close session'
  assert_not_called 'run-shell'
}

@test "done REFUSES a worktree with unpushed commits and kills NOTHING" {
  make_repo
  add_wt repo-agent-1
  printf 'work\n' > "$WT_ROOT/repo-agent-1/file.txt"
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -am work
  export TMUX=fake

  run "$WT" done "$WT_ROOT/repo-agent-1"
  assert_failure
  assert_output --partial 'unpushed'
  assert_not_called 'tmux-close session'
}

@test "done schedules the kill and THEN the reap, backgrounded on the server" {
  # Order is the whole mechanism: the reap re-runs the full policy, including the
  # live-session rule, which only passes once the kill has landed.
  make_repo
  add_wt repo-agent-1
  export TMUX=fake

  run "$WT" done "$WT_ROOT/repo-agent-1"
  assert_success
  run grep 'run-shell' "$NOTES_FIXTURE/calls.log"
  assert_success
  assert_output --partial 'run-shell -b'
  assert_output --partial "tmux-close session 'repo-agent-1'"
  assert_output --partial 'reap'

  local chain="$output"
  case "${chain%%tmux-close session*}" in
  *reap*) fail "the reap is scheduled BEFORE the kill -- it would refuse every time" ;;
  esac
}

@test "done from a SUBDIRECTORY still targets the worktree root" {
  # The keybinding passes #{pane_current_path}, which is wherever you cd'd to. From
  # <worktree>/tests, a naive basename gives "tests": the kill misses and the remove errors.
  make_repo
  add_wt repo-agent-1
  mkdir -p "$WT_ROOT/repo-agent-1/tests"
  export TMUX=fake

  run "$WT" done "$WT_ROOT/repo-agent-1/tests"
  assert_success
  run grep 'run-shell' "$NOTES_FIXTURE/calls.log"
  assert_output --partial "tmux-close session 'repo-agent-1'"
  refute_output --partial "session 'tests'"
}

@test "done takes a bare worktree NAME, not just a path" {
  make_repo
  add_wt repo-agent-1
  export TMUX=fake
  run "$WT" done repo-agent-1
  assert_success
  run grep 'run-shell' "$NOTES_FIXTURE/calls.log"
  assert_output --partial "tmux-close session 'repo-agent-1'"
}

@test "done outside tmux with no session reaps directly instead of deferring" {
  make_repo
  add_wt repo-agent-1
  run "$WT" done "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output --partial 'reaped repo-agent-1'
  [ ! -d "$WT_ROOT/repo-agent-1" ] || fail "nothing was actually removed"
}

# ── reap takes the branch with it ────────────────────────────────────────────

@test "reap deletes the merged branch of the tree it just freed" {
  # A cut never reuses a branch name, so a branch reap leaves behind is dead weight.
  make_repo
  add_wt repo-agent-1 agent-1
  run "$WT" reap "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output --partial 'branch agent-1 deleted'
  run git -C "$MAIN" show-ref --verify --quiet refs/heads/agent-1
  assert_failure
  # and the slot is genuinely free again
  run "$WT" new -c "$MAIN"
  assert_success
  assert_equal "${lines[-1]}" repo-agent-1
}

@test "reap KEEPS a branch git will not safely delete, and says so" {
  # `-d`, never `-D`. git's safe-delete is a second, independent check on the same question
  # reap already asked -- if the two ever disagree, the branch survives.
  make_repo
  # --no-track, so the branch has no upstream to vouch for it. Its commit then goes straight
  # onto origin/main, which is what makes the two checks genuinely disagree: reap sees HEAD
  # as an ancestor of origin/main and proceeds, while `git branch -d` sees a branch merged
  # into neither the LOCAL HEAD (still behind) nor any upstream, and declines.
  git -C "$MAIN" worktree add --quiet --no-track -b agent-1 "$WT_ROOT/repo-agent-1" origin/main
  printf 'work\n' > "$WT_ROOT/repo-agent-1/file.txt"
  git -C "$WT_ROOT/repo-agent-1" commit --quiet -am work
  git -C "$WT_ROOT/repo-agent-1" push --quiet origin HEAD:main
  git -C "$MAIN" fetch --quiet origin

  run "$WT" reap "$WT_ROOT/repo-agent-1"
  assert_success
  assert_output --partial 'branch agent-1 kept'
  [ ! -d "$WT_ROOT/repo-agent-1" ] || fail "the worktree should still have been removed"
}

@test "new --base hands the commit to the pane's _prepare, and to the worker's new with --host (ar-3852, ar-11821)" {
  make_repo
  export TMUX=/tmp/tmux-stub/default,1,0
  run "$WT" new --detach --base 0123456789abcdef0123456789abcdef01234567 -c "$MAIN"
  assert_success
  assert_called '_prepare'
  assert_called '0123456789abcdef0123456789abcdef01234567'
  run "$WT" new --base
  assert_failure
  assert_output --partial '--base needs a commit'
  # A worker cuts a stacked validate item from the PR head too, so the pin rides the ssh call.
  printf '%s\n' 'fleet_host_run() { printf "%s\n" "$*" > "$BATS_TEST_TMPDIR/host.call"; echo w1-agent-1; }' \
    > "$BATS_TEST_TMPDIR/fleet-hosts.sh"
  FLEET_HOSTS_LIB="$BATS_TEST_TMPDIR/fleet-hosts.sh" run "$WT" new --host w1 --base abc -c /w/repo
  assert_success
  assert_equal "${lines[-1]}" w1-agent-1
  run cat "$BATS_TEST_TMPDIR/host.call"
  assert_output --regexp '^w1 WT_NEW_CMD= wt new --detach -c /w/repo( --server [^ ]+)? --base abc$'
  # NEGATIVE CONTROL: no --base, none forwarded.
  FLEET_HOSTS_LIB="$BATS_TEST_TMPDIR/fleet-hosts.sh" run "$WT" new --host w1 -c /w/repo
  assert_success
  run cat "$BATS_TEST_TMPDIR/host.call"
  refute_output --partial -- '--base'
}
