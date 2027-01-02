# shellcheck shell=bash
# The setup and fixture helpers dotfiles_autopull.bats and dotfiles_autopull_part2.bats share (ar-10550).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/slice'
  sandbox_init basic
  PULL="$REPO_ROOT/.local/bin/dotfiles-autopull"
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
  unset DOTFILES DOTFILES_PRIVATE DOTFILES_AUTOPULL_INTERVAL CLAUDE_SKILLS
  PUB="$HOME/.dotfiles" PRIV="$HOME/.dotfiles-private"
  # A --bg fork escapes a service's cgroup through systemd-run; a test reads this fixture, never the
  # runner's own cgroup, which on CI is a service.
  export DOTFILES_AUTOPULL_CGROUP="$SANDBOX/cgroup"
  echo '0::/user.slice/user-1000.slice/user@1000.service/app.slice/tmux-spawn-1.scope' >"$DOTFILES_AUTOPULL_CGROUP"
  # The agent_cpus drop-ins `agent-core build` reads (Host::cpus): a fixture dir, never the runner's /etc/systemd/user.
  export FLEET_CAP_DROPIN_DIR="$SANDBOX/systemd-user"
  # The attach, relink and restart steps (`agent-core autopull`): the sandbox's built front, never the checkout's link,
  # which a sandbox checkout has no build for.
  export DOTFILES_AGENT_CORE="$SANDBOX/bin/agent-core"
  # The /proc a pass reads for the processes that run a checkout build (restart's panes): a fixture dir, never
  # the runner's own (runs).
  export DOTFILES_AUTOPULL_PROC="$SANDBOX/proc"
  pair pub "$PUB"
  pair priv "$PRIV"
}

# pair <name> <checkout> -> a bare origin, the checkout cloned from it, and $SANDBOX/<name>-up, a
# second clone that pushes the "merged" commits
pair() {
  git init -q --bare -b main "$SANDBOX/$1.git"
  git clone -q "$SANDBOX/$1.git" "$SANDBOX/$1-up" 2>/dev/null
  printf 'v1\n' >"$SANDBOX/$1-up/f"
  git -C "$SANDBOX/$1-up" add f && git -C "$SANDBOX/$1-up" commit -qm v1 && git -C "$SANDBOX/$1-up" push -q origin HEAD:main
  git clone -q "$SANDBOX/$1.git" "$2"
}

# merge <name> <content> -> origin's main gets a commit that sets f to <content>
merge() {
  printf '%s\n' "$2" >"$SANDBOX/$1-up/f"
  git -C "$SANDBOX/$1-up" commit -qam "$2" && git -C "$SANDBOX/$1-up" push -q origin HEAD:main
}

# add_upstream <name> <path> <content> -> origin's main gets a commit that adds <path>
add_upstream() {
  mkdir -p "$SANDBOX/$1-up/$(dirname "$2")"
  printf '%s\n' "$3" >"$SANDBOX/$1-up/$2"
  git -C "$SANDBOX/$1-up" add "$2" && git -C "$SANDBOX/$1-up" commit -qm "add $2" && git -C "$SANDBOX/$1-up" push -q origin HEAD:main
}

head_of() { git -C "$1" rev-parse HEAD; }

# The build tree every Rust tool builds in (build_at): the sources under src/, each build root's target
# dir under target/<build root path> (the workspace's: target/.local/src).
build_dir() { printf '%s\n' "$XDG_CACHE_HOME/dotfiles-autopull/build"; }

# rust_tool <crate> <bin> <mtime> [front] -> origin's main and the checkout track $PUB/.local/src/<crate>, a
# member of the workspace .local/src/Cargo.toml whose [[bin]] is <bin>, and the workspace's target/release
# holds a built <bin> dated @<mtime>, linked from ~/.local/bin as build_local_rust_tools links it; with
# front, the checkout also tracks .local/bin/<bin> into that build, as it does a fleet front, so the
# tool is staged (built before the fast-forward, under the pass lock); `cargo` is a stub that logs its
# arguments and directory and exits 101 when $SANDBOX/cargo.fail exists, or writes each binary its
# --bin args name anew into $CARGO_TARGET_DIR when $SANDBOX/cargo.builds exists (a crate or path
# dependency changed), else writes nothing (a no-op build).
rust_tool() {
  local up="$SANDBOX/pub-up" rel="$PUB/.local/src/target/release" c
  mkdir -p "$up/.local/src/$1" "$HOME/.local/bin"
  printf '[package]\nname = "%s"\n\n[[bin]]\nname = "%s"\n' "$1" "$2" >"$up/.local/src/$1/Cargo.toml"
  printf '%s %s\n' "$1" "$2" >>"$SANDBOX/bins"
  {
    printf '[workspace]\nmembers = [\n'
    for c in $(cut -d' ' -f1 "$SANDBOX/bins" | sort -u); do printf '    "%s",\n' "$c"; done
    printf ']\n'
  } >"$up/.local/src/Cargo.toml"
  [ "${4:-}" != front ] || { mkdir -p "$up/.local/bin" && ln -sfn "../src/target/release/$2" "$up/.local/bin/$2"; }
  git -C "$up" add .local && git -C "$up" commit -qm "crate $1" && git -C "$up" push -q origin HEAD:main
  git -C "$PUB" pull -q --ff-only
  mkdir -p "$rel"
  : >"$rel/$2" && touch -d "@$3" "$rel/$2"
  ln -sfn "$rel/$2" "$HOME/.local/bin/$2"
  cat >"$SANDBOX/bin/cargo" <<'STUB'
#!/bin/sh
printf 'cargo %s in %s\n' "$*" "$PWD" >>"$NOTES_FIXTURE/calls.log"
[ -e "$SANDBOX/cargo.fail" ] && { echo 'error[E0425]: stub'; exit 101; }
[ -e "$SANDBOX/cargo.builds" ] || exit 0
bins=$(printf '%s\n' "$@" | awk 'b { print; b = 0; next } $0 == "--bin" { b = 1 }' | tr '\n' ' ')
echo "built ${bins% } with the checkout at f=$(cat "$PUB/f")" >>"$NOTES_FIXTURE/calls.log"
mkdir -p "$CARGO_TARGET_DIR/release"
for b in $bins; do
  printf 'built from f=%s at %s\n' "$(cat "${PWD%%/.local/src*}/f")" "$(date +%s%N)" >"$CARGO_TARGET_DIR/release/$b"
  chmod +x "$CARGO_TARGET_DIR/release/$b"
done
STUB
  chmod +x "$SANDBOX/bin/cargo"
  export SANDBOX PUB
}

# q_crate <tree> -> <tree>/.local/src is a workspace of the one member fleet, whose [[bin]] is q.
q_crate() {
  mkdir -p "$1/.local/src/fleet"
  printf '[package]\nname = "fleet"\n\n[[bin]]\nname = "q"\n' >"$1/.local/src/fleet/Cargo.toml"
  printf '[workspace]\nmembers = [\n    "fleet",\n]\n' >"$1/.local/src/Cargo.toml"
}

# unit <bin> <state> <started> -> the systemctl stub serves <bin>.service as <state> since @<started>
unit() {
  printf '%s\n' "$2" >"$NOTES_FIXTURE/systemctl.show.$1.service.ActiveState"
  printf '@%s\n' "$3" >"$NOTES_FIXTURE/systemctl.show.$1.service.ActiveEnterTimestamp"
}

# proc_runs <bin> -> a process runs the checkout's build of <bin>: a pid in the /proc fixture whose exe is that binary, printed
proc_runs() {
  local pid
  mkdir -p "$DOTFILES_AUTOPULL_PROC"
  pid=$((4000 + $(find "$DOTFILES_AUTOPULL_PROC" -mindepth 1 -maxdepth 1 | wc -l)))
  mkdir -p "$DOTFILES_AUTOPULL_PROC/$pid"
  ln -s "$(cd "$PUB" && pwd -P)/.local/src/target/release/$1" "$DOTFILES_AUTOPULL_PROC/$pid/exe"
  printf '%s\n' "$pid"
}

# runs <bin> -> a tmux pane's root process runs the checkout's build of <bin> (proc_runs): the server's socket, and a tmux
# stub whose pane list (id, pid, where) names it
runs() {
  local sock="$TMUX_TMPDIR/tmux-$(id -u)/hub"
  mkdir -p "${sock%/*}"
  [ -S "$sock" ] || unix_sock "$sock"
  proc_runs "$1" >>"$NOTES_FIXTURE/pane.pids"
  tmux_script <<'BODY'
#!/usr/bin/env bash
case " $* " in *' list-panes '*) awk '{ print "%" NR, $0, "hub:w" NR }' "$NOTES_FIXTURE/pane.pids" ;; esac
exit 0
BODY
}

# hold_lock [file]: another process's lock, the pass lock with no file, on fd $held until the test closes it
hold_lock() {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  local lock=${1:-$XDG_CACHE_HOME/dotfiles-autopull/pass.lock}
  mkdir -p "${lock%/*}"
  exec {held}>"$lock"
  flock "$held"
}

# broken_core: the installed agent-core is one from before `bins`: it starts and refuses every verb
broken_core() {
  export DOTFILES_AGENT_CORE="$SANDBOX/bin/agent-core"
  printf '#!/bin/sh\nexit 64\n' >"$DOTFILES_AGENT_CORE" && chmod +x "$DOTFILES_AGENT_CORE"
}
