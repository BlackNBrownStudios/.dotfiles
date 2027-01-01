#!/usr/bin/env bats
# wt, what a closed worktree leaves behind: orphan daemons and panes, done, revive, archive and bundle-state.
# One of the tests/unit/worktree/*.bats files, split so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# -- an orphan daemon does not hold a tree --

# fake_proc <pid> <cwd> <exe> <ppid> -- one process in a fake /proc. The parent gets a comm of
# systemd when <ppid> is 1030, the user manager's shape, and bash otherwise.
fake_proc() {
  export WT_PROC_ROOT="$SANDBOX/proc"
  mkdir -p "$WT_PROC_ROOT/$1" "$WT_PROC_ROOT/$4"
  ln -s "$2" "$WT_PROC_ROOT/$1/cwd"
  ln -s "$3" "$WT_PROC_ROOT/$1/exe"
  printf 'Name:\tx\nPPid:\t%s\n' "$4" > "$WT_PROC_ROOT/$1/status"
  if [ "$4" = 1030 ]; then echo systemd; else echo bash; fi > "$WT_PROC_ROOT/$4/comm"
}

# orphan_tree -- repo-agent-1, landed and clean, with a daemon in Library/ under the user manager
orphan_tree() {
  make_unity_tree
  T="$WT_ROOT/repo-agent-1"
  mkdir -p "$T/Library/mcp-server"
  fake_proc 500 "$T/Library/mcp-server" "$T/Library/mcp-server/server" 1030
  # Stubbed on PATH, where agent-core finds them, so no test here signals a real pid. The fake process
  # exits on TERM unless told not to.
  cat > "$SANDBOX/bin/kill" <<SH
#!/bin/sh
printf '%s\\n' "\$*" >> "$SANDBOX/kill.log"
[ -e "$SANDBOX/kill.ignored" ] || rm -rf "$WT_PROC_ROOT/500"
SH
  printf '#!/bin/sh\n' > "$SANDBOX/bin/waitpid"
  chmod +x "$SANDBOX/bin/kill" "$SANDBOX/bin/waitpid"
}

# -- orphans: the sweep over every Unity project --

# orphan_project -- a Unity project outside $WT_ROOT (a main checkout or clone), whose editor
# is gone and whose MCP server is left under the user manager.
orphan_project() {
  orphan_tree
  P="$SANDBOX/dev/game"
  mkdir -p "$P/ProjectSettings" "$P/Library/mcp-server/linux-x64"
  rm -rf "$WT_PROC_ROOT/500"
  fake_proc 500 "$P" "$P/Library/mcp-server/linux-x64/gamedev-mcp-server" 1030
}

# -- what a closed tmux pane left running --

# pane_scopes -- tmux server 81 (socket hub) has one pane, child 10. Four pane scopes:
#   live: pane 10 of 81, still open                        -> spared
#   gone: pane 20 of 81, closed; bats, chrome, rbw-agent, a tmux server it started and a zombie
#   dead: pane 30 of server 90, which has exited            -> rustc
#   mute: pane 40 of server 95, alive but its socket is gone -> spared
# systemctl, tmux, /proc and the cgroup tree are all fakes; kill only edits cgroup.procs.
pane_scopes() {
  export WT_PROC_ROOT="$SANDBOX/proc" WT_CGROUP_ROOT="$SANDBOX/cg" TMUX_TMPDIR="$SANDBOX/sock"
  local pid comm
  while read -r pid comm; do
    mkdir -p "$WT_PROC_ROOT/$pid"
    printf '%s\n' "$comm" > "$WT_PROC_ROOT/$pid/comm"
  done <<'EOF'
81 tmux: server
95 tmux: server
11 bash
21 bats
22 chrome-headless
23 rbw-agent
24 tmux: server
25 bash
31 rustc
41 bash
EOF
  printf '25 (bash) Z 1\n' > "$WT_PROC_ROOT/25/stat" # a zombie: dead, not yet reaped
  local unit
  for unit in live:11 gone:21,22,23,24,25 dead:31 mute:41; do
    mkdir -p "$WT_CGROUP_ROOT/s/${unit%%:*}"
    tr , '\n' <<<"${unit#*:}" > "$WT_CGROUP_ROOT/s/${unit%%:*}/cgroup.procs"
  done
  cat > "$SANDBOX/scopes" <<'EOF'
Id=live
Description=tmux child pane 10 launched by process 81
ControlGroup=/s/live

Id=gone
Description=tmux child pane 20 launched by process 81
ControlGroup=/s/gone

Id=dead
Description=tmux child pane 30 launched by process 90
ControlGroup=/s/dead

Id=mute
Description=tmux child pane 40 launched by process 95
ControlGroup=/s/mute
EOF
  mkdir -p "$TMUX_TMPDIR/tmux-$(id -u)" "$SANDBOX/fakes"
  unix_sock "$TMUX_TMPDIR/tmux-$(id -u)/hub"
  echo '81 10' > "$SANDBOX/panes.hub"
  printf '#!/bin/sh\ncat %q\n' "$SANDBOX/scopes" > "$SANDBOX/fakes/systemctl"
  # list-panes for the server after -L, from panes.<server>; no such file is a server that is silent
  tmux_script "$(printf 'cat %q/panes.$(basename "$2")' "$SANDBOX")"
  chmod +x "$SANDBOX/fakes/systemctl"
  export WT_SYSTEMCTL="$SANDBOX/fakes/systemctl" WT_TMUX="$SANDBOX/bin/tmux"
  # kill.ignored: every signal is ignored; term.ignored: only SIGTERM (what respawns faster than it ends).
  # On PATH, where `wt orphans` runs it; it only edits the fake cgroup.procs.
  cat > "$SANDBOX/bin/kill" <<SH
#!/bin/bash
printf '%s\\n' "\$*" >> "$SANDBOX/kill.log"
[ -e "$SANDBOX/kill.ignored" ] && exit 0
[ "\$1" = -TERM ] && [ -e "$SANDBOX/term.ignored" ] && exit 0
for f in "$WT_CGROUP_ROOT"/s/*/cgroup.procs; do
  for pid in "\${@:2}"; do sed -i "/^\$pid\\\$/d" "\$f"; done
done
# respawn: the first SIGKILL lands after bats forked a child, 26, which it did not reach
if [ "\$1" = -KILL ] && [ -e "$SANDBOX/respawn" ]; then
  rm "$SANDBOX/respawn"; mkdir -p "$WT_PROC_ROOT/26"; echo bash > "$WT_PROC_ROOT/26/comm"
  echo 26 >> "$WT_CGROUP_ROOT/s/gone/cgroup.procs"
fi
SH
  chmod +x "$SANDBOX/bin/kill"
  # The kernel's side of cgroup.kill: by the wait after the write, every process in that scope is gone.
  # On PATH, where `agent-core wt await-exit` runs it.
  cat > "$SANDBOX/bin/waitpid" <<SH
#!/bin/bash
[ -e "$SANDBOX/kill.ignored" ] && exit 0
for k in "$WT_CGROUP_ROOT"/s/*/cgroup.kill; do
  [ "\$(cat "\$k" 2>/dev/null)" = 1 ] && : > "\${k%/*}/cgroup.procs"
done
exit 0
SH
  chmod +x "$SANDBOX/bin/waitpid"
}

# -- done: kill, then reap, on the server --

# done_from_inside <tree> -- `wt done` the way an agent runs it: from a shell in its own tree,
# inside tmux, with the tree's session live. Then run what it queued, as the server would,
# after the caller has gone. Real /proc: the job and the reap it starts are real processes.
done_from_inside() {
  printf '%s\n' "$(basename "$1")" >> "$NOTES_FIXTURE/tmux.sessions"
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  (cd "$1" && TMUX="$SANDBOX/tmp/tmux-0/default,1,0" wt done)
  local cwd cmd
  while IFS=$'\t' read -r cwd cmd; do
    (cd "$cwd" && sh -c "$cmd") || : # a kept tree is a failing job, as on the server
  done < "$NOTES_FIXTURE/tmux.jobs"
}

# agent_row <session> <window> <pane id> -- one `agent-panel list --json` row of the stub, on the
# `default` server the done tests run on.
agent_row() {
  printf '{"server":"default","tmux_session":"%s","target":"default/%s:%s","pane":"default/%s","harness":"%s"}\n' "$1" "$1" "$2" "$3" "${4:-claude}" >> "$NOTES_FIXTURE/agent-panel.list.json"
}

# done_session_setup -- the setup the ar-120 tests share: the tree's session live, its
# agents as the test wrote them with agent_row.
done_session_setup() {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  printf 'repo-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions"
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  cd "$WT_ROOT/repo-agent-1"
}

# ── bundle-state: the prune never deletes the only copy of unlanded commits (ar-4470) ──

archived_bundle() { # <branch> -> archives repo-agent-1 holding one local commit on <branch>; sets BUNDLE and HEAD_OID
  make_repo
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP"
  local wt="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet --no-track "$wt" -b "$1" origin/main
  printf 'work\n' > "$wt/file.txt"
  git -C "$wt" commit --quiet -am work
  HEAD_OID=$(git -C "$wt" rev-parse HEAD)
  run wt archive "$wt"
  assert_success
  BUNDLE=$(ls "$SANDBOX"/archive/repo/repo-agent-1@*.bundle)
  export BUNDLE HEAD_OID
}

@test "archive keeps a tree when the git repo it would write the bundle into does not ignore bundles" {
  make_repo
  export WT_ARCHIVE_DIR="$SANDBOX/store/archive/worktrees"
  git init --quiet "$SANDBOX/store"
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP"
  local wt="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet --no-track "$wt" -b work origin/main
  printf 'work\n' > "$wt/file.txt"
  git -C "$wt" commit --quiet -am work
  run wt archive "$wt"
  assert_failure 2
  assert_output --partial "does not ignore"
  [ -d "$wt" ]
  [ -z "$(ls "$WT_ARCHIVE_DIR"/repo/ 2>/dev/null)" ]
  printf 'archive/worktrees/**/*.bundle\n' > "$SANDBOX/store/.gitignore"
  run wt archive "$wt"
  assert_success
  [ ! -d "$wt" ]
  ls "$WT_ARCHIVE_DIR"/repo/repo-agent-1@*.bundle
  [ -z "$(git -C "$SANDBOX/store" status --porcelain --untracked-files=all -- archive)" ]
}

@test "archive keeps a tree whose history shares no commit with any remote" {
  make_repo
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP"
  local wt="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet --no-track "$wt" -b foreign origin/main
  git -C "$wt" checkout --quiet --orphan rooted
  git -C "$wt" commit --quiet -m "another repo's root"
  run wt archive "$wt"
  assert_failure 1
  assert_output --partial "shares no history with any remote"
  [ -d "$wt" ]
  [ -z "$(ls "$SANDBOX"/archive/repo/ 2>/dev/null)" ]
}

@test "archive of a repo with no remote ref bundles its whole history" {
  make_repo
  # No remote at all, so wt's fetch cannot put a remote ref back before the guard looks.
  git -C "$MAIN" remote remove origin
  [ -z "$(git -C "$MAIN" for-each-ref refs/remotes/)" ]
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP"
  local wt="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet --no-track "$wt" -b local main
  printf 'work\n' > "$wt/file.txt"
  git -C "$wt" commit --quiet -am work
  run wt archive "$wt"
  assert_success
  [ -n "$(ls "$SANDBOX"/archive/repo/repo-agent-1@*.bundle)" ]
}

@test "gc ends an orphan daemon and reaps the tree it pinned" {
  orphan_tree
  run wt gc
  assert_success
  assert_line --regexp '^reaped +repo-agent-1 +landed +\(orphan daemon 500\)$'
  assert_output --partial '1 of 1 reapable'
  [ ! -d "$T" ]
  assert_equal "$(cat "$SANDBOX/kill.log")" '-TERM 500'
}

@test "gc -n names the orphan daemon and signals nothing" {
  orphan_tree
  run wt gc -n
  assert_success
  assert_line --regexp '^would reap +repo-agent-1 +landed +\(orphan daemon 500\)$'
  [ -d "$T" ]
  [ ! -e "$SANDBOX/kill.log" ]
}

@test "an orphan whose parent is init does not pin the tree" {
  orphan_tree
  printf 'PPid:\t1\n' > "$WT_PROC_ROOT/500/status"
  run agent-core wt reap-reason "$T"
  assert_success
}

@test "a daemon that outlives SIGTERM keeps its tree" {
  orphan_tree
  touch "$SANDBOX/kill.ignored"
  run wt reap "$T"
  assert_failure
  assert_output --partial 'an orphan daemon outlived SIGTERM'
  [ -d "$T" ]
}

@test "gc counts a tree whose daemon will not exit as kept, naming the pid" {
  orphan_tree
  touch "$SANDBOX/kill.ignored"
  run wt gc
  assert_success
  assert_output --partial '0 of 1 reapable, 1 kept'
  # Still the state it was judged in; the reason says why the reap refused.
  assert_line --regexp '^kept +repo-agent-1 +landed +.*an orphan daemon outlived SIGTERM \(orphan daemon 500\)$'
  [ -d "$T" ]
}

@test "a path with glob characters matches itself and no other tree" {
  fake_proc 600 "$SANDBOX/a[1]/x" /bin/true 2000
  fake_proc 601 "$SANDBOX/a1/x" /bin/true 2000
  run agent-core wt pids-inside "$SANDBOX/a[1]"
  assert_output 600
}

@test "an idle slot is not recycled over a daemon that will not exit" {
  orphan_tree
  touch "$SANDBOX/kill.ignored"
  run agent-core wt recycle "$T" 1 origin/main
  assert_failure
}

@test "recycling a slot ends its orphan daemon" {
  orphan_tree
  agent-core wt recycle "$T" 1 origin/main
  assert_equal "$(cat "$SANDBOX/kill.log")" '-TERM 500'
}

@test "a daemon with an open editor is left alone" {
  # The daemon's parent is systemd even while its editor runs, so the editor check is what
  # protects it.
  orphan_tree
  # an editor whose working directory is $T: agent-core's editor check finds it there
  fake_proc 700 "$T" /opt/Unity/Editor/Unity 400
  echo Unity > "$WT_PROC_ROOT/700/comm"
  run wt gc
  assert_output --partial 'a Unity editor has it open'
  [ -d "$T" ]
  [ ! -e "$SANDBOX/kill.log" ]
}

@test "a Library binary with a live parent still pins the tree" {
  make_unity_tree
  T="$WT_ROOT/repo-agent-1"
  fake_proc 500 "$T/Library" "$T/Library/server" 400
  run agent-core wt reap-reason "$T"
  assert_failure
  assert_output 'a running process is inside it'
}

@test "a detached server outside Library/ still pins the tree" {
  # Left running from a build directory: someone's, so unattended gc does not signal it.
  make_unity_tree
  T="$WT_ROOT/repo-agent-1"
  fake_proc 500 "$T" "$T/target/server" 1030
  run agent-core wt reap-reason "$T"
  assert_failure
  assert_output 'a running process is inside it'
}

@test "an orphan beside a real process does not free the tree" {
  orphan_tree
  fake_proc 600 "$T" /usr/bin/make 400
  run wt gc
  assert_output --partial 'a running process is inside it'
  [ -d "$T" ]
  [ ! -e "$SANDBOX/kill.log" ]
}

@test "a dirty tree held only by an orphan reads held and the orphan lives" {
  orphan_tree
  echo edit > "$T/wip"
  run wt gc
  assert_line --regexp '^kept +repo-agent-1 +held +dirty'
  [ -d "$T" ]
  [ ! -e "$SANDBOX/kill.log" ]
}

@test "orphans ends a server whose editor is gone, outside the worktrees too" {
  orphan_project
  run wt orphans
  assert_success
  assert_output "ended 500  $P"
  assert_equal "$(cat "$SANDBOX/kill.log")" '-TERM 500'
}

@test "orphans -n names the server and signals nothing" {
  orphan_project
  run wt orphans -n
  assert_success
  assert_output "would end 500  $P"
  [ ! -e "$SANDBOX/kill.log" ]
}

@test "orphans reads the pane scope globs agent-units.sh names" {
  # fleet-assess reads the bash array through agent-core shlib; this Rust verb carries the same two globs.
  local want got
  want=$(sed -n "s/^AGENT_PANE_SCOPES=(\(.*\))$/\1/p" "$REPO_ROOT/.local/lib/agent-units.sh" | tr -d "'" | tr ' ' ,)
  got=$(sed -n 's/^const PANE_SCOPES: \[&str; 2\] = \[\(.*\)\];$/\1/p' "$REPO_ROOT/.local/src/fleet/src/wt/orphans.rs" | tr -d '" ' )
  [ -n "$want" ] && assert_equal "$got" "$want"
}

@test "orphans leaves a Library binary outside a Unity project alone" {
  orphan_project
  rm -r "$P/ProjectSettings"
  run wt orphans
  assert_success
  assert_output --partial 'no orphans'
  [ ! -e "$SANDBOX/kill.log" ]
}

@test "orphans fails, naming why, when a server outlives SIGTERM" {
  orphan_project
  touch "$SANDBOX/kill.ignored"
  run wt orphans
  assert_failure
  assert_output "failed 500  $P: outlived SIGTERM"
}

@test "orphans counts an editor whose cwd is the project as open, however its path was spelled" {
  orphan_project
  fake_proc 700 "$P" /opt/Unity/Editor/Unity 400
  echo Unity > "$WT_PROC_ROOT/700/comm"
  run wt orphans
  assert_success
  assert_output --partial 'no orphans'
  [ ! -e "$SANDBOX/kill.log" ]
}

@test "orphans finds a project that sits under a dir named Library" {
  orphan_project
  Q="$SANDBOX/Library/game"
  mkdir -p "$Q/ProjectSettings"
  rm -rf "$WT_PROC_ROOT/500"
  fake_proc 500 "$Q" "$Q/Library/mcp-server/linux-x64/gamedev-mcp-server" 1030
  run wt orphans -n
  assert_output "would end 500  $Q"
}

@test "orphans ends what a closed pane left running, of any kind, and spares the tmux server, rbw-agent and a zombie in it" {
  pane_scopes
  run wt orphans
  assert_success
  assert_line 'ended 21,22  gone (bats x1, chrome-headless x1)'
  assert_line 'ended 31  dead (rustc x1)'
  assert_equal "$(cat "$SANDBOX/kill.log")" $'-TERM 21 22\n-TERM 31'
  assert_equal "$(cat "$WT_CGROUP_ROOT/s/gone/cgroup.procs")" $'23\n24\n25'
}

@test "orphans spares a live tmux server's run-shell jobs in a closed pane's scope" {
  # 2026-11-23: the lab server was started from a hub pane since closed, so its scope read as a
  # closed pane's, and orphan-gc killed wind-down's `run-shell -b` reap in `git worktree remove`
  # (ar-5133). Here server 24 runs job 27 (sh) whose child 28 is git; bats 21 is the pane's own.
  pane_scopes
  mkdir -p "$WT_PROC_ROOT/27" "$WT_PROC_ROOT/28"
  echo sh > "$WT_PROC_ROOT/27/comm"; echo git > "$WT_PROC_ROOT/28/comm"
  printf 'Name:\tsh\nPPid:\t24\n' > "$WT_PROC_ROOT/27/status"
  printf 'Name:\tgit\nPPid:\t27\n' > "$WT_PROC_ROOT/28/status"
  printf 'Name:\tbats\nPPid:\t20\n' > "$WT_PROC_ROOT/21/status"
  printf '27\n28\n' >> "$WT_CGROUP_ROOT/s/gone/cgroup.procs"
  run wt orphans
  assert_success
  assert_line 'ended 21,22  gone (bats x1, chrome-headless x1)'
  assert_equal "$(cat "$WT_CGROUP_ROOT/s/gone/cgroup.procs")" $'23\n24\n25\n27\n28'
}

@test "orphans never touches an open pane, or the scopes of a server that does not answer (negative control)" {
  pane_scopes
  rm "$SANDBOX/panes.hub" # server 81 is alive but silent: its open and closed panes alike are unknown
  run wt orphans
  assert_success
  assert_output 'ended 31  dead (rustc x1)'
  assert_equal "$(cat "$SANDBOX/kill.log")" '-TERM 31'
}

@test "orphans -n names a closed pane's leftovers and signals nothing" {
  pane_scopes
  run wt orphans -n
  assert_success
  assert_line 'would end 21,22  gone (bats x1, chrome-headless x1)'
  assert_line 'would end 31  dead (rustc x1)'
  [ ! -e "$SANDBOX/kill.log" ]
}

@test "orphans SIGKILLs what outlives SIGTERM: cgroup.kill for a scope with nothing kept, by pid beside a kept process (ar-4050)" {
  pane_scopes
  touch "$SANDBOX/term.ignored"
  run wt orphans
  assert_success
  assert_line 'ended 21,22  gone (bats x1, chrome-headless x1) by SIGKILL'
  assert_line 'ended 31  dead (rustc x1) by SIGKILL'
  # gone holds rbw-agent and a tmux server, so no cgroup.kill: SIGKILL by pid, and they live
  assert_equal "$(cat "$SANDBOX/kill.log")" $'-TERM 21 22\n-KILL 21 22\n-TERM 31'
  [ ! -e "$WT_CGROUP_ROOT/s/gone/cgroup.kill" ]
  assert_equal "$(cat "$WT_CGROUP_ROOT/s/gone/cgroup.procs")" $'23\n24\n25'
  assert_equal "$(cat "$WT_CGROUP_ROOT/s/dead/cgroup.kill")" 1
}

@test "orphans reads a scope again after SIGKILL by pid, so a child forked before the kill is ended too (ar-4050)" {
  pane_scopes
  touch "$SANDBOX/term.ignored" "$SANDBOX/respawn"
  run wt orphans
  assert_success
  assert_line 'ended 21,22  gone (bats x1, chrome-headless x1) by SIGKILL'
  assert_equal "$(grep -- -KILL "$SANDBOX/kill.log")" $'-KILL 21 22\n-KILL 26'
  assert_equal "$(cat "$WT_CGROUP_ROOT/s/gone/cgroup.procs")" $'23\n24\n25'
}

@test "orphans fails, naming the scope, when a closed pane's leftover outlives SIGKILL" {
  pane_scopes
  touch "$SANDBOX/kill.ignored"
  run wt orphans
  assert_failure
  assert_line 'failed 21,22  gone: outlived SIGKILL'
  assert_line 'failed 31  dead: outlived SIGKILL'
}

@test "done reaps its tree once the session it killed is gone" {
  # Every done since #652 was kept "a running process is inside it": the job ran in the
  # caller's cwd, so the reap counted itself. done.log:386 on, 68 of 69 lines.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  done_from_inside "$WT_ROOT/repo-agent-1"
  run cat "$HOME/.agent/wt/done.log"
  assert_output --partial 'reaped repo-agent-1'
  [ ! -d "$WT_ROOT/repo-agent-1" ]
}

@test "done closes a session that is on ANOTHER tmux server" {
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  live_server hub
  live_server lab
  printf 'repo-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  TMUX="$TMUX_TMPDIR/tmux-$(id -u)/hub,1,0" run wt done repo-agent-1
  assert_success
  run cat "$NOTES_FIXTURE/tmux.jobs"
  assert_output --partial "tmux-close' -L 'lab' session 'repo-agent-1'"
}

@test "done from a Claude session arms the wind-down for its Stop hook, no timed kill" {
  # ar-152: the `sleep 1; kill-session` job landed mid-turn, before the session's Stop hooks
  # ran. The Stop pipeline's own fire (wind_down stop_fire) kills last and reaps after.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  printf 'repo-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions"
  printf 'repo-agent-1\n' > "$NOTES_FIXTURE/tmux.session"
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  sandbox_split_tool wind-down shared # done arms the wind-down beside it
  cd "$WT_ROOT/repo-agent-1"
  TMUX="$SANDBOX/tmp/tmux-0/default,1,0" TMUX_PANE=%12 STUB_PANE_PATH="$PWD" \
    CLAUDE_CODE_SESSION_ID=0a1b2c3d-0000-4000-8000-000000000001 run wt done
  assert_success
  assert_output --partial 'armed repo-agent-1'
  run cat "$HOME/.agent/spin-down/0a1b2c3d-0000-4000-8000-000000000001.request"
  assert_output --partial 'scope=session'
  assert_output --partial "worktree=$WT_ROOT/repo-agent-1"
  [ ! -s "$NOTES_FIXTURE/tmux.jobs" ] # nothing scheduled on the server yet
  [ -d "$WT_ROOT/repo-agent-1" ]
}

@test "done from a Claude session in some other session keeps the timed kill" {
  # The session id alone proves nothing: `wt done <other>` or a pane in another session
  # has no Stop hook of the session being cleaned, so arming would close the wrong one.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  printf 'repo-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions"
  printf 'elsewhere\n' > "$NOTES_FIXTURE/tmux.session"
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  cd "$WT_ROOT/repo-agent-1"
  TMUX="$SANDBOX/tmp/tmux-0/default,1,0" TMUX_PANE=%12 STUB_PANE_PATH="$PWD" \
    CLAUDE_CODE_SESSION_ID=0a1b2c3d-0000-4000-8000-000000000001 run wt done
  assert_success
  assert_output --partial 'done: killing repo-agent-1'
  [ -s "$NOTES_FIXTURE/tmux.jobs" ]
  [ ! -e "$HOME/.agent/spin-down/0a1b2c3d-0000-4000-8000-000000000001.request" ]
}

@test "done keeps its tree while another session has a pane in it" {
  # A peer session in the same slot outlives the kill, which is by name.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  printf 'peer\n' > "$NOTES_FIXTURE/tmux.sessions"
  printf '%s\n' "$WT_ROOT/repo-agent-1" > "$NOTES_FIXTURE/tmux.panes"
  done_from_inside "$WT_ROOT/repo-agent-1"
  run cat "$HOME/.agent/wt/done.log"
  assert_output --partial 'kept repo-agent-1: a tmux pane is open inside it'
  [ -d "$WT_ROOT/repo-agent-1" ]
}

@test "done's job for a kept tree prints nothing and exits 0, so tmux puts nothing in a pane" {
  # tmux shows a -b job's output and a non-zero status in the active pane (2026-11-19:
  # "returned 1" over the hub for a kept platform-preview-chain). The reason is in done.log.
  make_repo
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1 origin/main
  printf 'repo-agent-1\npeer\n' > "$NOTES_FIXTURE/tmux.sessions"
  printf '%s\n' "$WT_ROOT/repo-agent-1" > "$NOTES_FIXTURE/tmux.panes"
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  (cd "$WT_ROOT/repo-agent-1" && TMUX="$SANDBOX/tmp/tmux-0/default,1,0" wt done)
  local cwd cmd
  IFS=$'\t' read -r cwd cmd < "$NOTES_FIXTURE/tmux.jobs"
  cd "$cwd"
  run sh -c "$cmd"
  assert_success
  assert_output ''
  run cat "$HOME/.agent/wt/done.log"
  assert_output --partial 'kept repo-agent-1: a tmux pane is open inside it'
}

@test "done refuses while another window of its session runs claude, and kills nothing" {
  # ar-120: the kill is by session name, so a second window running claude died with it.
  done_session_setup
  agent_row repo-agent-1 1 %12
  agent_row repo-agent-1 3 %15
  TMUX="$SANDBOX/tmp/tmux-0/default,1,0" TMUX_PANE=%12 run wt done
  assert_failure
  assert_output --partial 'kept repo-agent-1: window 3 (pane %15) still runs claude'
  [ ! -s "$NOTES_FIXTURE/tmux.jobs" ]
  [ -d "$WT_ROOT/repo-agent-1" ]
}

@test "done refuses for an agent of another harness too" {
  done_session_setup
  agent_row repo-agent-1 3 %15 codex
  TMUX="$SANDBOX/tmp/tmux-0/default,1,0" TMUX_PANE=%12 run wt done
  assert_failure
  assert_output --partial 'window 3 (pane %15) still runs codex'
  [ ! -s "$NOTES_FIXTURE/tmux.jobs" ]
}

@test "done without TMUX_PANE (the keybinding) cannot tell its own claude, so it refuses" {
  # The binding sets TMUX_PANE itself (.tmux.conf): run-shell leaves it unset.
  done_session_setup
  agent_row repo-agent-1 1 %12
  TMUX="$SANDBOX/tmp/tmux-0/default,1,0" run wt done
  assert_failure
  assert_output --partial 'still runs claude'
}

@test "done ignores its own claude pane and the agents of other sessions" {
  done_session_setup
  agent_row repo-agent-1 1 %12
  agent_row elsewhere 1 %15
  TMUX="$SANDBOX/tmp/tmux-0/default,1,0" TMUX_PANE=%12 run wt done
  assert_success
  assert_output --partial 'done: killing repo-agent-1'
  [ -s "$NOTES_FIXTURE/tmux.jobs" ]
}

@test "done refuses when agent-panel could not finish its read" {
  # A gap in the read may hide a live claude: not the same as none.
  done_session_setup
  : > "$NOTES_FIXTURE/agent-panel.fail"
  TMUX="$SANDBOX/tmp/tmux-0/default,1,0" TMUX_PANE=%12 run wt done
  assert_failure
  assert_output --partial 'agent-panel could not say'
  [ ! -s "$NOTES_FIXTURE/tmux.jobs" ]
}

# ── revive: a reaped tree put back for a conversation to resume in ───────────
# agent-ask reopen: claude --resume finds a session only in the directory it ran in.
@test "revive puts a reaped tree back on its branch, from origin when reap took the local one" {
  make_repo
  local wt="$WT_ROOT/repo-agent-2"
  git -C "$MAIN" worktree add --quiet "$wt" -b agent-2-x
  git -C "$wt" commit --quiet --allow-empty -m work
  git -C "$wt" push --quiet -u origin agent-2-x
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1-y # discovery finds the repo by it
  git -C "$MAIN" worktree remove "$wt"
  git -C "$MAIN" branch --quiet -D agent-2-x
  run wt revive "$wt" --branch agent-2-x
  assert_success
  assert_output --partial 'revived repo-agent-2 on agent-2-x'
  assert_equal "$(git -C "$wt" log -1 --format=%s)" work
  # Held like any tree new cuts, so a bare git worktree remove refuses it.
  run git -C "$MAIN" worktree remove "$wt"
  assert_failure
}

@test "revive cuts a new branch off the trunk when the session's branch is gone or the trunk" {
  make_repo
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP"
  run wt revive "$WT_ROOT/repo-agent-4" --branch agent-4-gone
  assert_success
  assert_output --regexp 'revived repo-agent-4 on agent-4-[0-9]{6}-[0-9]{6}$'
  assert_equal "$(git -C "$WT_ROOT/repo-agent-4" rev-parse HEAD)" "$(git -C "$MAIN" rev-parse origin/main)"
  run wt revive "$WT_ROOT/repo-agent-5" --branch main
  assert_success
  assert_output --regexp 'on agent-5-'
  # A cwd in a subdirectory revives the whole tree; a hold left by an rm -rf does not block it.
  rm -rf "$WT_ROOT/repo-agent-5"
  run wt revive "$WT_ROOT/repo-agent-5/sub/dir"
  assert_success
  assert_output --regexp 'revived repo-agent-5 on agent-5-'
  assert [ -e "$WT_ROOT/repo-agent-5/.git" ]
}

@test "revive refuses a slot another tree or session holds now, and a path outside WT_ROOT" {
  make_repo
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP"
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b agent-1-other
  run wt revive "$WT_ROOT/repo-agent-1" --branch agent-1-mine
  assert_failure
  assert_output --partial 'repo-agent-1 is taken: another tree is there now'
  # Negative control: the same tree on the session's own branch is kept as it is.
  run wt revive "$WT_ROOT/repo-agent-1" --branch agent-1-other
  assert_success
  assert_output 'kept repo-agent-1'
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  printf 'repo-agent-6\n' >> "$NOTES_FIXTURE/tmux.sessions"
  run wt revive "$WT_ROOT/repo-agent-6"
  assert_failure
  assert_output --partial 'a live session holds the name'
  [ ! -e "$WT_ROOT/repo-agent-6" ]
  run wt revive "$SANDBOX/elsewhere/repo-agent-7"
  assert_failure
  assert_output --partial 'is not directly under'
}

@test "archive bundles a held tree's commits and uncommitted work, and revive puts both back" {
  make_repo
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP" # revive finds the repo by it
  local wt="$WT_ROOT/repo-agent-1" bundle
  git -C "$MAIN" worktree add --quiet "$wt" -b feat origin/main
  git -C "$wt" commit --quiet --allow-empty -m work # on no remote
  printf 'edited\n' > "$wt/file.txt"
  printf 'new\n' > "$wt/new.txt"
  printf 'ignored.log\n' >> "$MAIN/.git/info/exclude"
  printf 'cache\n' > "$wt/ignored.log"
  run wt archive "$wt"
  assert_success
  assert_output --regexp "archived repo-agent-1 to $SANDBOX/archive/repo/repo-agent-1@[0-9T]+Z\.bundle$"
  [ ! -e "$wt" ]
  run git -C "$MAIN" rev-parse --verify --quiet refs/heads/feat
  assert_failure
  assert_equal "$(git -C "$MAIN" for-each-ref refs/wt-archive)" ''
  bundle=$(ls "$SANDBOX"/archive/repo/repo-agent-1@*.bundle)
  git -C "$MAIN" bundle verify -q "$bundle"

  run wt revive "$bundle"
  assert_success
  assert_output "revived repo-agent-1 from $bundle on feat"
  assert_equal "$(git -C "$wt" log -1 --format=%s)" work
  assert_equal "$(cat "$wt/file.txt")" edited
  assert_equal "$(git -C "$wt" status --porcelain)" "$(printf ' M file.txt\n?? new.txt')"
  [ ! -e "$wt/ignored.log" ] # ignored files are not saved, by design
  assert_equal "$(git -C "$MAIN" for-each-ref refs/wt-archive)" ''
  [ -f "$bundle" ]
  run git -C "$MAIN" worktree remove "$wt" # held like any tree new cuts
  assert_failure
}

@test "archive takes a bare slot name as the tree of that name under WT_ROOT, as fleet-dispatch reap passes it" {
  make_repo
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b feat origin/main
  printf 'edited\n' > "$WT_ROOT/repo-agent-1/file.txt"
  cd "$SANDBOX"
  run wt archive repo-agent-1
  assert_success
  assert_output --regexp "archived repo-agent-1 to $SANDBOX/archive/repo/repo-agent-1@[0-9T]+Z\.bundle$"
  [ ! -e "$WT_ROOT/repo-agent-1" ]
}

@test "archive of a slot with no tree answers rc 1, so a reap stops trying it (ar-9749)" {
  make_repo
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  cd "$SANDBOX"
  run wt archive repo-agent-9
  assert_failure 1
  assert_output --partial "nothing to archive: no tree at $SANDBOX/repo-agent-9"
  run wt archive "$WT_ROOT/repo-agent-9"
  assert_failure 1
  # A root that is not there (unmounted, another WT_ROOT) proves nothing: rc 2, tried again.
  WT_ROOT="$SANDBOX/gone" run wt archive repo-agent-9
  assert_failure 2
  assert_output --partial "its root $SANDBOX/gone is not there"
  run wt archive "$SANDBOX/gone/repo-agent-9"
  assert_failure 2
  [ ! -e "$SANDBOX/archive" ]
}

@test "archive of a tree whose only work is uncommitted on a pushed HEAD revives it, past a stale ref" {
  # Its HEAD is on origin, so --not --remotes would drop a ref at HEAD; the archive commit is on no remote.
  make_repo
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP"
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  local wt="$WT_ROOT/repo-agent-1" bundle
  git -C "$MAIN" worktree add --quiet --detach "$wt" origin/main
  printf 'edited\n' > "$wt/file.txt"
  run wt archive "$wt"
  assert_success
  bundle=$(ls "$SANDBOX"/archive/repo/repo-agent-1@*.bundle)
  # A revive that died earlier left a ref behind; this one must not read it.
  git -C "$MAIN" update-ref refs/wt-archive/wip "$(git -C "$MAIN" rev-parse main)"
  run wt revive "$bundle" --branch other
  assert_failure
  assert_output --partial '--branch does not apply to a bundle'
  run wt revive "$SANDBOX/archive/repo/nope@1.bundle"
  assert_failure
  assert_output --partial 'no such bundle'
  run wt revive "$bundle"
  assert_success
  assert_output "revived repo-agent-1 from $bundle on a detached HEAD"
  assert_equal "$(git -C "$wt" rev-parse HEAD)" "$(git -C "$MAIN" rev-parse origin/main)"
  assert_equal "$(git -C "$wt" status --porcelain)" ' M file.txt'
  assert_equal "$(git -C "$MAIN" for-each-ref refs/wt-archive)" ''
}

@test "archive refuses a landed tree and one a live session is in, and leaves both" {
  make_repo
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-1" -b merged origin/main
  run wt archive "$WT_ROOT/repo-agent-1"
  assert_failure 1
  assert_output --partial 'its work has landed, so wt reap removes it'
  git -C "$MAIN" worktree add --quiet "$WT_ROOT/repo-agent-2" -b busy origin/main
  printf 'dirty\n' > "$WT_ROOT/repo-agent-2/file.txt"
  rm -f "$NOTES_FIXTURE/tmux.no-session"
  printf 'repo-agent-2\n' >> "$NOTES_FIXTURE/tmux.sessions"
  run wt archive "$WT_ROOT/repo-agent-2"
  assert_failure 1
  assert_output --partial 'kept repo-agent-2'
  [ -d "$WT_ROOT/repo-agent-1" ] && [ -d "$WT_ROOT/repo-agent-2" ]
  [ ! -e "$SANDBOX/archive/repo" ] || [ -z "$(ls "$SANDBOX/archive/repo")" ]
}

@test "archive keeps a tree holding an untracked nested git clone, whose files add -A would not save (ar-3313)" {
  make_repo
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  local wt="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet "$wt" -b feat origin/main
  git -C "$wt" commit --quiet --allow-empty -m work # on no remote
  # A nested repo with no commit fails the snapshot itself, and the refusal names git's reason.
  git init --quiet "$wt/scratch"
  run wt archive "$wt"
  assert_failure 2
  assert_output --partial "kept repo-agent-1: could not snapshot its uncommitted work: error: 'scratch/' does not have a commit checked out"
  [ -d "$wt/scratch/.git" ]
  rm -rf "$wt/scratch"
  mkdir -p "$wt/vendor"
  git clone --quiet "$ORIGIN" "$wt/vendor/lib"
  printf 'local\n' > "$wt/vendor/lib/edit.txt"
  run wt archive "$wt"
  assert_failure 1
  assert_output --partial 'kept repo-agent-1: nested git repo vendor/lib is no submodule'
  assert_equal "$(cat "$wt/vendor/lib/edit.txt")" local
  [ -d "$wt/vendor/lib/.git" ]
  assert_equal "$(git -C "$MAIN" for-each-ref refs/wt-archive)" ''
  [ ! -e "$SANDBOX/archive/repo" ] || [ -z "$(ls "$SANDBOX/archive/repo")" ]
  # NEGATIVE CONTROL: the same tree with the clone gone archives.
  rm -rf "$wt/vendor"
  run wt archive "$wt"
  assert_success
  [ ! -e "$wt" ]
}

@test "archive keeps the tree and no bundle when the bundle does not verify" {
  make_repo
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-1" origin/main
  printf 'dirty\n' > "$WT_ROOT/repo-agent-1/file.txt"
  # a git on PATH whose bundle verify fails, every other call the real one
  mkdir -p "$SANDBOX/corrupt"
  printf '#!/bin/sh\nif [ "$3 $4" = "bundle verify" ]; then echo "error: corrupt"; exit 1; fi\nexec %q "$@"\n' "$(command -v git)" > "$SANDBOX/corrupt/git"
  chmod +x "$SANDBOX/corrupt/git"
  PATH="$SANDBOX/corrupt:$PATH" run wt archive "$WT_ROOT/repo-agent-1"
  assert_failure 2
  assert_output --partial 'its bundle did not verify: error: corrupt'
  assert_equal "$(cat "$WT_ROOT/repo-agent-1/file.txt")" dirty
  assert_equal "$(git -C "$MAIN" for-each-ref refs/wt-archive)" ''
  assert_equal "$(ls "$SANDBOX/archive/repo")" ''
}

@test "bundle-state names a bundle whose commit is on no remote and no merged PR unlanded, and leaves no ref behind" {
  archived_bundle feat/x
  run wt bundle-state "$BUNDLE"
  assert_failure 1
  assert_output $'unlanded\t1 commits\tfeat/x'
  assert_equal "$(git -C "$MAIN" for-each-ref refs/wt-archive)" ''
  [ -f "$BUNDLE" ]
}

@test "bundle-state reads landed once the commit is pushed, or a merged PR names its head, but not for a later commit" {
  archived_bundle feat/x
  # NEGATIVE CONTROL: a merged PR at another head does not land it
  git -C "$MAIN" remote set-url origin https://github.com/me/repo.git
  merged_in_store 0000000000000000000000000000000000000000
  run wt bundle-state "$BUNDLE"
  assert_failure 1
  # a squash-merged PR whose head is the archived commit lands it
  merged_in_store "$HEAD_OID"
  run wt bundle-state "$BUNDLE"
  assert_success
  assert_output 'landed'
  # a push of the commit to any remote branch lands it too
  rm -f "$SS_FIXTURE/ss.prs.me_repo.out"
  git -C "$MAIN" remote set-url origin "$ORIGIN"
  run wt bundle-state "$BUNDLE"
  assert_failure 1
  git -C "$MAIN" push --quiet origin "$HEAD_OID:refs/heads/feat/x"
  run wt bundle-state "$BUNDLE"
  assert_success
  assert_output 'landed'
}

@test "bundle-state reads a detached bundle landed when any repo's merged PR has its head, and unlanded before" {
  # 2026-12-08: two detached review trees archived as `unlanded 5186 commits detached`, never prunable.
  make_repo
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP"
  local wt="$WT_ROOT/repo-agent-1"
  git -C "$MAIN" worktree add --quiet --detach "$wt" origin/main
  printf 'work\n' > "$wt/file.txt"
  git -C "$wt" commit --quiet -am work
  HEAD_OID=$(git -C "$wt" rev-parse HEAD)
  run wt archive "$wt"
  assert_success
  BUNDLE=$(ls "$SANDBOX"/archive/repo/repo-agent-1@*.bundle)
  # NEGATIVE CONTROL: a merged PR at another head does not land it
  ss_answer prs.all.out '[{"number":9,"repo":"me/other","state":"MERGED","head_sha":"0000000000000000000000000000000000000000"}]'
  run wt bundle-state "$BUNDLE"
  assert_failure 1
  assert_output $'unlanded\t1 commits\tdetached'
  ss_answer prs.all.out "$(printf '[{"number":9,"repo":"me/other","state":"MERGED","head_sha":"%s"}]' "$HEAD_OID")"
  run wt bundle-state "$BUNDLE"
  assert_success
  assert_output 'landed'
  # a merged PR whose head went on past the archived commit lands it too (ar-9558), a sibling does not
  local later sibling
  later=$(git -C "$MAIN" commit-tree -p "$HEAD_OID" -m 'pr goes on' "$HEAD_OID^{tree}")
  sibling=$(git -C "$MAIN" commit-tree -p "$HEAD_OID^" -m 'another pr' "$HEAD_OID^{tree}")
  ss_answer prs.all.out "$(printf '[{"number":9,"repo":"me/other","state":"MERGED","head_sha":"%s"}]' "$sibling")"
  run wt bundle-state "$BUNDLE"
  assert_failure 1
  assert_output $'unlanded\t1 commits\tdetached'
  ss_answer prs.all.out "$(printf '[{"number":9,"repo":"me/other","state":"MERGED","head_sha":"%s"}]' "$later")"
  run wt bundle-state "$BUNDLE"
  assert_success
  assert_output 'landed'
}

@test "bundle-state keeps a bundle holding uncommitted work even when its HEAD has landed, and reads a file that is no archive as unknown" {
  make_repo
  export WT_ARCHIVE_DIR="$SANDBOX/archive"
  printf '{"paths":{"%s":"repo"}}\n' "$MAIN" > "$WT_PROJECT_MAP"
  git -C "$MAIN" worktree add --quiet --detach "$WT_ROOT/repo-agent-1" origin/main
  printf 'edited\n' > "$WT_ROOT/repo-agent-1/file.txt"
  run wt archive "$WT_ROOT/repo-agent-1"
  assert_success
  run wt bundle-state "$(ls "$SANDBOX"/archive/repo/repo-agent-1@*.bundle)"
  assert_failure 1
  assert_output $'unlanded\tuncommitted work\tdetached'
  printf 'junk\n' > "$SANDBOX/archive/repo/repo-agent-2@1.bundle"
  run wt bundle-state "$SANDBOX/archive/repo/repo-agent-2@1.bundle"
  assert_failure 2
  assert_output --partial 'unknown'
  run wt bundle-state "$SANDBOX/archive/repo/nope@1.bundle"
  assert_failure 2
}
