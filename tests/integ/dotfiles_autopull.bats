#!/usr/bin/env bats
# dotfiles-autopull: the stowed checkouts (~/.dotfiles, ~/.dotfiles-private) follow their upstream,
# fast-forward only. Each checkout is a clone of a fixture bare origin under the sandbox $HOME; a
# second clone stands in for a merged PR. No live checkout is touched.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  PULL="$REPO_ROOT/.local/bin/dotfiles-autopull"
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
  unset DOTFILES DOTFILES_PRIVATE DOTFILES_AUTOPULL_INTERVAL CLAUDE_SKILLS
  PUB="$HOME/.dotfiles" PRIV="$HOME/.dotfiles-private"
  # A --bg fork escapes a service's cgroup through systemd-run; a test reads this fixture, never the
  # runner's own cgroup, which on CI is a service.
  export DOTFILES_AUTOPULL_CGROUP="$SANDBOX/cgroup"
  echo '0::/user.slice/user-1000.slice/user@1000.service/app.slice/tmux-spawn-1.scope' >"$DOTFILES_AUTOPULL_CGROUP"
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

@test "--now from a worktree of the public repo fast-forwards ~/.dotfiles first, then ~/.dotfiles-private (ar-10035)" {
  git -C "$PUB" worktree add -q "$SANDBOX/pub-wt" -b feat
  merge pub v2
  merge priv v2
  run "$PULL" --now "$SANDBOX/pub-wt"
  assert_success
  assert_line --index 0 --regexp '^~/\.dotfiles: fast-forwarded main [0-9a-f]{8}\.\.[0-9a-f]{8}$'
  assert_line --index 1 --regexp '^~/\.dotfiles-private: fast-forwarded main [0-9a-f]{8}\.\.[0-9a-f]{8}$'
  assert_equal "$(cat "$PUB/f")" v2
  assert_equal "$(cat "$PRIV/f")" v2
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial '~/.dotfiles: fast-forwarded main'
}

@test "--now with DOTFILES and DOTFILES_PRIVATE on worktrees pulls and deploys the stowed checkouts (ar-6970)" {
  export DOTFILES_SKILL_DEPLOY="$REPO_ROOT/.local/bin/skill-deploy"
  add_upstream priv .claude/skills/ops/priv-skill/SKILL.md v1
  git -C "$PRIV" pull -q
  git -C "$PUB" worktree add -q "$SANDBOX/pub-wt" -b feat
  git -C "$PRIV" worktree add -q "$SANDBOX/priv-wt" -b feat
  merge pub v2
  pub_wt=$(head_of "$SANDBOX/pub-wt") priv_wt=$(head_of "$SANDBOX/priv-wt")
  DOTFILES="$SANDBOX/pub-wt" DOTFILES_PRIVATE="$SANDBOX/priv-wt" run "$PULL" --now "$SANDBOX/pub-wt"
  assert_success
  assert_line --index 0 --regexp '^~/\.dotfiles: fast-forwarded main '
  refute_output --partial 'skill-deploy failed'
  assert_equal "$(readlink -f "$HOME/.claude/skills/priv-skill")" "$(readlink -f "$PRIV/.claude/skills/ops/priv-skill")"
  assert_equal "$(head_of "$SANDBOX/pub-wt")" "$pub_wt"
  assert_equal "$(head_of "$SANDBOX/priv-wt")" "$priv_wt"
}

@test "--now --bg returns at once, and the detached pass fast-forwards and logs its result (ar-4471)" {
  merge pub v2
  run "$PULL" --now "$PUB" --bg
  assert_success
  assert_output '~: the pass runs in the background; its result is logged to ~/.cache/dotfiles-autopull/autopull.log'
  # The pass holds bg.lock shared until it ends, so taking it exclusive awaits it with no timer.
  timeout 60 flock -x "$XDG_CACHE_HOME/dotfiles-autopull/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v2
  run grep -E '\] --now .+ \(background\): done; ~/\.dotfiles: fast-forwarded main' "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_success
  # A repo that is not a checkout forks nothing and prints nothing, as in the foreground.
  run "$PULL" --now "$SANDBOX" --bg
  assert_output ''
}

@test "--now --bg inside a service starts the pass in a scope of its own, so the unit's stop cannot kill it (ar-10347)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  local c="$XDG_CACHE_HOME/dotfiles-autopull"
  # The stub records the call and runs the command, as a scope does once the manager attaches it.
  cat >"$SANDBOX/bin/systemd-run" <<STUB
#!/usr/bin/env bash
echo "systemd-run \$*" >>"$SANDBOX/systemd-run.log"
[ ! -e "$SANDBOX/no-scope" ] || exit 1
shift 4
exec "\$@"
STUB
  chmod +x "$SANDBOX/bin/systemd-run"
  : >"$SANDBOX/systemd-run.log"
  echo '0::/user.slice/user-1000.slice/user@1000.service/app.slice/fleet-land-ar-1.service' >"$DOTFILES_AUTOPULL_CGROUP"
  merge pub v2
  run "$PULL" --now "$PUB" --bg
  assert_success
  assert_output '~: the pass runs in the background; its result is logged to ~/.cache/dotfiles-autopull/autopull.log'
  timeout 60 flock -x "$c/bg.lock" true
  run cat "$SANDBOX/systemd-run.log"
  assert_output --regexp "^systemd-run --user --scope --quiet --collect setsid -f bash .*/dotfiles-autopull --now $PUB\$"
  assert_equal "$(cat "$PUB/f")" v2
  run grep -E '\] --now .+ \(background\): done; ~/\.dotfiles: fast-forwarded main' "$c/autopull.log"
  assert_success

  # No scope (no user manager): the pass still runs, and the log says it can die with the unit.
  touch "$SANDBOX/no-scope"
  merge pub v3
  run "$PULL" --now "$PUB" --bg
  assert_success
  timeout 60 flock -x "$c/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v3
  run grep -F "(background): systemd-run gave the pass no scope; it runs in /user.slice/user-1000.slice/user@1000.service/app.slice/fleet-land-ar-1.service, whose stop may kill it" "$c/autopull.log"
  assert_success

  # A session in a scope of its own (a unit's tmux spawned it) forks with setsid alone.
  rm -f "$SANDBOX/no-scope" "$SANDBOX/systemd-run.log"
  echo '0::/user.slice/user-1000.slice/user@1000.service/app.slice/tmux-spawn-1.scope' >"$DOTFILES_AUTOPULL_CGROUP"
  merge pub v4
  INVOCATION_ID=abc run "$PULL" --now "$PUB" --bg
  timeout 60 flock -x "$c/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v4
  [ ! -e "$SANDBOX/systemd-run.log" ]
}

@test "a fast-forward links the files it added into \$HOME and leaves a physical copy alone" {
  export DOTFILES_DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy"
  rm -rf "$PRIV" # both fixtures track f; one repo keeps the manifest free of dual ownership
  printf 'local\n' >"$HOME/f"
  add_upstream pub .local/bin/new-tool v1
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 --regexp '^~/\.dotfiles: fast-forwarded main [0-9a-f]{8}\.\.[0-9a-f]{8}$'
  assert_line --index 1 '~: linked 1 missing file(s) into $HOME (dotfiles-deploy --apply --missing)'
  assert_equal "$(readlink -f "$HOME/.local/bin/new-tool")" "$(readlink -f "$PUB/.local/bin/new-tool")"
  [ ! -L "$HOME/f" ] || fail 'a physical copy was converted on pull'
  assert_equal "$(cat "$HOME/f")" local
}

@test "a pass that pruned dangling links says how many" {
  printf '#!/bin/sh\necho "  pruned    ~/.local/bin/gone (dangling)"\n' >"$SANDBOX/deploy-stub" && chmod +x "$SANDBOX/deploy-stub"
  export DOTFILES_DEPLOY="$SANDBOX/deploy-stub"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: pruned 1 dangling link(s) (dotfiles-deploy --apply --missing)'
}

@test "a pass that links a user unit or environment.d file reloads systemd --user, and one that links neither does not" {
  printf '#!/bin/sh\necho "  linked    ~/.config/environment.d/10-path.conf -> ~/.dotfiles/.config/environment.d/10-path.conf"\n' >"$SANDBOX/deploy-stub" && chmod +x "$SANDBOX/deploy-stub"
  export DOTFILES_DEPLOY="$SANDBOX/deploy-stub"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: linked a user unit or environment.d file, reloaded systemd --user'
  assert_called 'systemctl --user daemon-reload'
  : >"$NOTES_FIXTURE/calls.log"
  printf '#!/bin/sh\necho "  linked    ~/.local/bin/new-tool -> ~/.dotfiles/.local/bin/new-tool"\n' >"$SANDBOX/deploy-stub"
  run "$PULL" --now "$PUB"
  assert_success
  assert_not_called 'systemctl --user daemon-reload'
}

@test "a pass reloads systemd --user when a loaded unit changed on disk, naming it, whichever checkout moved" {
  printf '#!/bin/sh\n' >"$SANDBOX/deploy-stub" && chmod +x "$SANDBOX/deploy-stub"
  export DOTFILES_DEPLOY="$SANDBOX/deploy-stub"
  printf 'Id=agent-web.service\nNeedDaemonReload=no\n\nNeedDaemonReload=yes\nId=agentctl@fleet-dispatch.service\n\nId=agentctl@triage.service\nNeedDaemonReload=yes\n' \
    >"$NOTES_FIXTURE/systemctl.show-all"
  merge priv v2
  run "$PULL" --now "$PRIV"
  assert_success
  assert_line '~: a loaded user unit changed on disk (agentctl@fleet-dispatch.service agentctl@triage.service), reloaded systemd --user'
  assert_called 'systemctl --user daemon-reload'
  : >"$NOTES_FIXTURE/calls.log"
  printf 'Id=agent-web.service\nNeedDaemonReload=no\n' >"$NOTES_FIXTURE/systemctl.show-all"
  run "$PULL" --now "$PRIV"
  assert_success
  refute_line --partial 'reloaded systemd --user'
  assert_not_called 'systemctl --user daemon-reload'
}

@test "a host with no dotfiles-deploy still reloads a stale unit, and a long stale list names three and counts the rest" {
  export DOTFILES_DEPLOY="$SANDBOX/no-such-deploy"
  : >"$NOTES_FIXTURE/systemctl.show-all"
  for u in a b c d e; do printf 'Id=agentctl@%s.service\nNeedDaemonReload=yes\n\n' "$u" >>"$NOTES_FIXTURE/systemctl.show-all"; done
  run "$PULL" --now "$PRIV"
  assert_success
  assert_line '~: a loaded user unit changed on disk (agentctl@a.service agentctl@b.service agentctl@c.service and 2 more), reloaded systemd --user'
  assert_called 'systemctl --user daemon-reload'
}

# wanted <unit> <ActiveState> <InactiveExitTimestampMonotonic> [target] -> a link in <target>.wants
# (timers.target by default) that the systemctl stub serves as a loaded unit in that state
wanted() {
  mkdir -p "$HOME/.config/systemd/user/${4:-timers.target}.wants"
  : >"$HOME/.config/systemd/user/${4:-timers.target}.wants/$1"
  printf 'loaded\n' >"$NOTES_FIXTURE/systemctl.show.$1.LoadState"
  printf '%s\n' "$2" >"$NOTES_FIXTURE/systemctl.show.$1.ActiveState"
  printf '%s\n' "$3" >"$NOTES_FIXTURE/systemctl.show.$1.InactiveExitTimestampMonotonic"
  printf '%s\n' "$3" >"$NOTES_FIXTURE/systemctl.show.$1.ConditionTimestampMonotonic"
}

@test "a pass starts a wanted timer the user manager never started, and leaves a stopped or running one alone (ar-10035)" {
  printf '#!/bin/sh\n' >"$SANDBOX/deploy-stub" && chmod +x "$SANDBOX/deploy-stub"
  export DOTFILES_DEPLOY="$SANDBOX/deploy-stub"
  wanted fleet-node-publish.timer inactive 0
  wanted fleet-pulse.timer inactive 0
  wanted day-log.timer inactive 5632982
  wanted store-sync.timer active 5632982
  # Before timers.target is up (the boot is still starting it) the pass starts nothing.
  run "$PULL" --now "$PUB"
  assert_success
  assert_not_called 'systemctl --user start'
  : >"$NOTES_FIXTURE/systemctl.active.timers.target"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: started fleet-node-publish.timer fleet-pulse.timer, linked into timers.target.wants after this user manager started'
  assert_called 'systemctl --user start -- fleet-node-publish.timer fleet-pulse.timer'
  # Once started, the next pass has nothing to start and says nothing.
  wanted fleet-node-publish.timer active 7000000
  wanted fleet-pulse.timer active 7000000
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --now "$PUB"
  assert_success
  refute_line --partial 'timers.target.wants'
  assert_not_called 'systemctl --user start'
}

@test "a pass starts a path unit linked into default.target.wants after boot, never a wanted service there" {
  printf '#!/bin/sh\n' >"$SANDBOX/deploy-stub" && chmod +x "$SANDBOX/deploy-stub"
  export DOTFILES_DEPLOY="$SANDBOX/deploy-stub"
  wanted fleet-promote.path inactive 0 default.target
  wanted fleet-dispatch-kick.path active 5632982 default.target
  wanted llama-server.service inactive 0 default.target
  # Before default.target is up the pass starts nothing.
  run "$PULL" --now "$PUB"
  assert_success
  assert_not_called 'systemctl --user start'
  : >"$NOTES_FIXTURE/systemctl.active.default.target"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: started fleet-promote.path, linked into default.target.wants after this user manager started'
  assert_called 'systemctl --user start -- fleet-promote.path'
  refute_line --partial 'llama-server'
}

@test "a wanted timer that will not start is named with the command to run" {
  printf '#!/bin/sh\n' >"$SANDBOX/deploy-stub" && chmod +x "$SANDBOX/deploy-stub"
  export DOTFILES_DEPLOY="$SANDBOX/deploy-stub"
  wanted fleet-node-publish.timer inactive 0
  : >"$NOTES_FIXTURE/systemctl.active.timers.target"
  : >"$NOTES_FIXTURE/systemctl.fail.start"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: fleet-node-publish.timer linked into timers.target.wants never started, and starting them failed: systemctl --user start fleet-node-publish.timer'
}

@test "a failed attach after a fast-forward is named on the line, and the pull still succeeds" {
  printf '#!/bin/sh\necho refused: stub\nexit 2\n' >"$SANDBOX/deploy-stub" && chmod +x "$SANDBOX/deploy-stub"
  export DOTFILES_DEPLOY="$SANDBOX/deploy-stub"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 --partial 'fast-forwarded main'
  assert_line --index 1 --partial 'dotfiles-deploy --apply --missing failed (exit 2); report in'
  assert_equal "$(cat "$PUB/f")" v2
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'dotfiles-deploy --apply --missing exited 2, its report:'
  assert_output --partial '    refused: stub'
}

@test "the shell pass moves both checkouts, then links what both added in one deploy run" {
  export DOTFILES_DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy"
  printf 'local\n' >"$HOME/f"
  add_upstream priv .stow-local-ignore '^/f$'
  add_upstream pub .local/bin/new-tool v1
  add_upstream priv .local/bin/priv-tool v1
  run "$PULL"
  assert_success
  assert_equal "$(readlink -f "$HOME/.local/bin/new-tool")" "$(readlink -f "$PUB/.local/bin/new-tool")"
  assert_equal "$(readlink -f "$HOME/.local/bin/priv-tool")" "$(readlink -f "$PRIV/.local/bin/priv-tool")"
  [ ! -L "$HOME/f" ] || fail 'a physical copy was converted on pull'
  run grep -c 'linked' "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output 1
  run grep -c 'fast-forwarded main' "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output 2
}

@test "the shell pass links a file another tool's pull added, though it moves nothing itself" {
  export DOTFILES_DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy"
  rm -rf "$PRIV"
  add_upstream pub .local/bin/hand-pulled v1
  git -C "$PUB" pull -q
  run "$PULL"
  assert_success
  assert_equal "$(readlink -f "$HOME/.local/bin/hand-pulled")" "$(readlink -f "$PUB/.local/bin/hand-pulled")"
  run grep -c 'fast-forwarded main' "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output 0
}

@test "--now links a file another tool's pull added, though the checkout is already current" {
  export DOTFILES_DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy"
  rm -rf "$PRIV"
  printf 'local\n' >"$HOME/f"
  add_upstream pub .local/bin/hand-pulled v1
  git -C "$PUB" pull -q
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 --partial 'already current'
  assert_line --index 1 '~: linked 1 missing file(s) into $HOME (dotfiles-deploy --apply --missing)'
  assert_equal "$(readlink -f "$HOME/.local/bin/hand-pulled")" "$(readlink -f "$PUB/.local/bin/hand-pulled")"
}

@test "a fast-forward that adds a SKILL.md links the skill, flat" {
  export DOTFILES_SKILL_DEPLOY="$REPO_ROOT/.local/bin/skill-deploy"
  add_upstream pub .claude/skills/ops/new-skill/SKILL.md v1
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 --partial 'fast-forwarded main'
  assert_line --index 1 '~: updated 1 skill link(s) in ~/.claude/skills (skill-deploy)'
  assert_equal "$(readlink -f "$HOME/.claude/skills/new-skill")" "$(readlink -f "$PUB/.claude/skills/ops/new-skill")"
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'updated 1 skill link(s)'
}

@test "a fast-forward that moves a skill's category repoints its link" {
  export DOTFILES_SKILL_DEPLOY="$REPO_ROOT/.local/bin/skill-deploy"
  add_upstream pub .claude/skills/ops/moved-skill/SKILL.md v1
  run "$PULL" --now "$PUB"
  assert_success
  git -C "$SANDBOX/pub-up" mv .claude/skills/ops .claude/skills/infra
  git -C "$SANDBOX/pub-up" commit -qm move && git -C "$SANDBOX/pub-up" push -q origin HEAD:main
  run "$PULL" --now "$PUB"
  assert_line --index 1 '~: updated 1 skill link(s) in ~/.claude/skills (skill-deploy)'
  assert_equal "$(readlink -f "$HOME/.claude/skills/moved-skill")" "$(readlink -f "$PUB/.claude/skills/infra/moved-skill")"
}

@test "a fast-forward that deletes a skill removes its link" {
  export DOTFILES_SKILL_DEPLOY="$REPO_ROOT/.local/bin/skill-deploy"
  add_upstream pub .claude/skills/ops/gone-skill/SKILL.md v1
  run "$PULL" --now "$PUB"
  assert_success
  git -C "$SANDBOX/pub-up" rm -rq .claude/skills/ops
  git -C "$SANDBOX/pub-up" commit -qm delete && git -C "$SANDBOX/pub-up" push -q origin HEAD:main
  run "$PULL" --now "$PUB"
  assert_line --index 1 '~: updated 1 skill link(s) in ~/.claude/skills (skill-deploy)'
  [ ! -L "$HOME/.claude/skills/gone-skill" ] || fail 'the deleted skill kept its link'
}

@test "a fast-forward that changes no skill links adds no line, and one that does heals a skill a hand pull left unlinked" {
  export DOTFILES_SKILL_DEPLOY="$REPO_ROOT/.local/bin/skill-deploy"
  add_upstream pub .claude/skills/ops/one/SKILL.md v1
  run "$PULL" --now "$PUB"
  assert_success
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_output --regexp '^~/\.dotfiles: fast-forwarded main [0-9a-f]{8}\.\.[0-9a-f]{8}$'
  add_upstream pub .claude/skills/ops/hand-pulled/SKILL.md v1
  git -C "$PUB" pull -q
  merge pub v3
  run "$PULL" --now "$PUB"
  assert_line --index 1 '~: updated 1 skill link(s) in ~/.claude/skills (skill-deploy)'
  assert_equal "$(readlink -f "$HOME/.claude/skills/hand-pulled")" "$(readlink -f "$PUB/.claude/skills/ops/hand-pulled")"
}

@test "a skill-deploy conflict after a fast-forward is named on the line, logged, and the pull still succeeds" {
  export DOTFILES_SKILL_DEPLOY="$REPO_ROOT/.local/bin/skill-deploy"
  mkdir -p "$HOME/.claude/skills/in-the-way"
  printf 'hand-made\n' >"$HOME/.claude/skills/in-the-way/SKILL.md"
  add_upstream pub .claude/skills/ops/in-the-way/SKILL.md v1
  add_upstream pub .claude/skills/ops/fine/SKILL.md v1
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 --partial 'fast-forwarded main'
  assert_line --index 1 --partial 'updated 1 skill link(s), then skill-deploy failed (exit 1) on: in-the-way; report in'
  assert_equal "$(cat "$HOME/.claude/skills/in-the-way/SKILL.md")" hand-made
  assert_equal "$(readlink -f "$HOME/.claude/skills/fine")" "$(readlink -f "$PUB/.claude/skills/ops/fine")"
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'skill-deploy --quiet exited 1, its report:'
  assert_output --partial '    CONFLICT  in-the-way'
}

@test "a pass warms claude-recall's stats cache quietly, and a failed warm-up is named and logged (ar-10316)" {
  printf '#!/bin/sh\necho "$*" >>"$SANDBOX/recall.calls"\n' >"$SANDBOX/recall-stub" && chmod +x "$SANDBOX/recall-stub"
  export SANDBOX DOTFILES_RECALL="$SANDBOX/recall-stub"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_output --regexp '^~/\.dotfiles: fast-forwarded main [0-9a-f]{8}\.\.[0-9a-f]{8}$'
  assert_equal "$(cat "$SANDBOX/recall.calls")" 'stats --warm'
  printf '#!/bin/sh\necho scan broke\nexit 3\n' >"$SANDBOX/recall-stub"
  run "$PULL" --now "$PUB"
  assert_success
  assert_output --partial 'claude-recall stats --warm failed (exit 3)'
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'claude-recall stats --warm exited 3, its report:'
  assert_output --partial '    scan broke'
}

@test "a pass takes one fleet-bench kept step quietly, and a failed step is named and logged (ar-10317)" {
  printf '#!/bin/sh\necho "$*" >>"$SANDBOX/bench.calls"\n' >"$SANDBOX/bench-stub" && chmod +x "$SANDBOX/bench-stub"
  export SANDBOX DOTFILES_BENCH="$SANDBOX/bench-stub"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_output --regexp '^~/\.dotfiles: fast-forwarded main [0-9a-f]{8}\.\.[0-9a-f]{8}$'
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'kept-step'
  printf '#!/bin/sh\necho read broke\nexit 3\n' >"$SANDBOX/bench-stub"
  run "$PULL" --now "$PUB"
  assert_success
  assert_output --partial 'fleet-bench kept-step failed (exit 3)'
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'fleet-bench kept-step exited 3, its report:'
  assert_output --partial '    read broke'
}

@test "the shell pass links the skills both checkouts added in one skill-deploy run" {
  printf '#!/bin/sh\necho ran >>"$SANDBOX/skill-deploy.calls"\nexec "$REAL_SKILL_DEPLOY" "$@"\n' >"$SANDBOX/skill-stub" && chmod +x "$SANDBOX/skill-stub"
  export SANDBOX REAL_SKILL_DEPLOY="$REPO_ROOT/.local/bin/skill-deploy" DOTFILES_SKILL_DEPLOY="$SANDBOX/skill-stub"
  add_upstream pub .claude/skills/ops/pub-skill/SKILL.md v1
  add_upstream priv .claude/skills/ops/priv-skill/SKILL.md v1
  run "$PULL"
  assert_success
  assert_output ''
  assert_equal "$(wc -l <"$SANDBOX/skill-deploy.calls")" 1
  assert_equal "$(readlink -f "$HOME/.claude/skills/pub-skill")" "$(readlink -f "$PUB/.claude/skills/ops/pub-skill")"
  assert_equal "$(readlink -f "$HOME/.claude/skills/priv-skill")" "$(readlink -f "$PRIV/.claude/skills/ops/priv-skill")"
}

@test "--now from the private repo fast-forwards ~/.dotfiles-private, and the current public one adds no line" {
  merge priv v2
  run "$PULL" --now "$PRIV"
  assert_success
  assert_output --regexp '^~/\.dotfiles-private: fast-forwarded main [0-9a-f]{8}\.\.[0-9a-f]{8}$'
  assert_equal "$(cat "$PRIV/f")" v2
}

@test "negative control: a dirty file the merge would overwrite stays put, and the line names it" {
  merge pub v2
  printf 'local edit\n' >"$PUB/f"
  before=$(head_of "$PUB")
  run "$PULL" --now "$PUB"
  assert_success
  assert_output --regexp '^~/\.dotfiles: not fast-forwarded, main stays at [0-9a-f]{8}: local files in the way: f$'
  assert_equal "$(head_of "$PUB")" "$before"
  assert_equal "$(cat "$PUB/f")" 'local edit'
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'local files in the way: f'
}

# json_upstream <content> -> origin's main gets a commit that sets s.json to <content>, pulled into $PUB
json_upstream() {
  printf '%s\n' "$1" >"$SANDBOX/pub-up/s.json"
  git -C "$SANDBOX/pub-up" add s.json && git -C "$SANDBOX/pub-up" commit -qm s.json && git -C "$SANDBOX/pub-up" push -q origin HEAD:main
}

@test "a JSON file in the way that only reorders its keys is restored, and the merge goes through (ar-2453)" {
  json_upstream '{"a": 1, "b": [1, 2]}'
  git -C "$PUB" pull -q
  json_upstream '{"a": 1, "b": [1, 2], "c": 3}'
  printf '{\n  "b": [1, 2],\n  "a": 1\n}\n' >"$PUB/s.json"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 --regexp '^~/\.dotfiles: s\.json differed from HEAD only in key order or spacing, restored from HEAD \(copy in .*/dotfiles-autopull/restored/[0-9-]+\)$'
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$(head_of "$PUB")" "$(git -C "$SANDBOX/pub-up" rev-parse HEAD)"
  assert_equal "$(cat "$PUB/s.json")" '{"a": 1, "b": [1, 2], "c": 3}'
  assert_equal "$(cat "$XDG_CACHE_HOME"/dotfiles-autopull/restored/*/s.json)" "$(printf '{\n  "b": [1, 2],\n  "a": 1\n}')"
}

@test "negative control: a JSON file in the way with a changed value stays put, and a reordered one beside another dirty file is not reverted" {
  json_upstream '{"a": 1, "b": 2}'
  git -C "$PUB" pull -q
  json_upstream '{"a": 1, "b": 2, "c": 3}'
  printf '{"a": 9, "b": 2}\n' >"$PUB/s.json"
  run "$PULL" --now "$PUB"
  assert_output --regexp '^~/\.dotfiles: not fast-forwarded, main stays at [0-9a-f]{8}: local files in the way: s\.json$'
  assert_equal "$(cat "$PUB/s.json")" '{"a": 9, "b": 2}'
  merge pub v2
  printf '{"b": 2, "a": 1}\n' >"$PUB/s.json"
  printf 'local edit\n' >"$PUB/f"
  run "$PULL" --now "$PUB"
  assert_output --regexp '^~/\.dotfiles: not fast-forwarded, main stays at [0-9a-f]{8}: local files in the way: f s\.json$'
  assert_equal "$(cat "$PUB/f")" 'local edit'
  assert_equal "$(cat "$PUB/s.json")" '{"b": 2, "a": 1}'
  run find "$XDG_CACHE_HOME/dotfiles-autopull" -path '*/restored/*'
  assert_output ''
}

@test "a file in the way whose bytes already equal the upstream's is restored, and the merge goes through (ar-4528)" {
  merge pub v2
  printf 'v2\n' >"$PUB/f"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 --regexp '^~/\.dotfiles: f already matched upstream, restored from HEAD \(copy in .*/dotfiles-autopull/restored/[0-9-]+\)$'
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$(head_of "$PUB")" "$(git -C "$SANDBOX/pub-up" rev-parse HEAD)"
  assert_equal "$(cat "$PUB/f")" 'v2'
  assert_equal "$(git -C "$PUB" status --porcelain)" ''
}

@test "negative control: a file equal to the upstream's beside one that is not reverts neither" {
  printf 'g1\n' >"$SANDBOX/pub-up/g"
  git -C "$SANDBOX/pub-up" add g && git -C "$SANDBOX/pub-up" commit -qm g && git -C "$SANDBOX/pub-up" push -q origin HEAD:main
  git -C "$PUB" pull -q
  printf 'v2\n' >"$SANDBOX/pub-up/f"
  printf 'g2\n' >"$SANDBOX/pub-up/g"
  git -C "$SANDBOX/pub-up" commit -qam two && git -C "$SANDBOX/pub-up" push -q origin HEAD:main
  printf 'v2\n' >"$PUB/f"
  printf 'local edit\n' >"$PUB/g"
  run "$PULL" --now "$PUB"
  assert_output --regexp '^~/\.dotfiles: not fast-forwarded, main stays at [0-9a-f]{8}: local files in the way: f g$'
  assert_equal "$(cat "$PUB/f")" 'v2'
  assert_equal "$(cat "$PUB/g")" 'local edit'
  run find "$XDG_CACHE_HOME/dotfiles-autopull" -path '*/restored/*'
  assert_output ''
}

@test "a dirty file the merge does not touch does not block it, and keeps its edit" {
  printf 'g1\n' >"$SANDBOX/pub-up/g"
  git -C "$SANDBOX/pub-up" add g && git -C "$SANDBOX/pub-up" commit -qm g && git -C "$SANDBOX/pub-up" push -q origin HEAD:main
  git -C "$PUB" pull -q
  merge pub v2
  printf 'mine\n' >"$PUB/g"
  run "$PULL" --now "$PUB"
  assert_output --partial 'fast-forwarded main'
  assert_equal "$(cat "$PUB/f")" v2
  assert_equal "$(cat "$PUB/g")" mine
}

@test "local commits its upstream lacks: left alone and said" {
  merge pub v2
  printf 'h\n' >"$PUB/h" && git -C "$PUB" add h && git -C "$PUB" commit -qm local
  before=$(head_of "$PUB")
  run "$PULL" --now "$PUB"
  assert_output '~/.dotfiles: not fast-forwarded, main has local commits its upstream lacks'
  assert_equal "$(head_of "$PUB")" "$before"
}

@test "already current: says so" {
  run "$PULL" --now "$PUB"
  assert_output --regexp '^~/\.dotfiles: main already current at [0-9a-f]{8}$'
}

@test "core.bare=true in a checkout's config is set back to false and logged with the file's last change, then the pull goes on (ar-8496)" {
  # 2026-12-07: the flag hid behind agent-run's .git/commondir from git, and cargo refused the repo.
  printf '.\n' >"$PUB/.git/commondir"
  git config --file "$PUB/.git/config" core.bare true
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 --regexp '^~/\.dotfiles: core\.bare was true in \.git/config \(file last changed [0-9-]{10} [0-9:]{8}\), set back to false$'
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$(git config --file "$PUB/.git/config" core.bare)" false
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial '~/.dotfiles: core.bare was true in .git/config'
  # negative control: a checkout whose flag is false gets no line
  run "$PULL" --now "$PUB"
  refute_output --partial 'core.bare'
}

@test "core.bare=true that cannot be set back is said, so the failing crate build has a cause on the line (ar-8496)" {
  git config --file "$PUB/.git/config" core.bare true
  : >"$PUB/.git/config.lock" # git config refuses to write while another writer holds the lock
  run "$PULL" --now "$PUB"
  assert_line --index 0 '~/.dotfiles: core.bare is true in .git/config and could not be set back, so a crate build there fails'
  rm "$PUB/.git/config.lock"
}

# git_spy -> `git` on PATH logs the env config each fetch runs under to $SANDBOX/fetch.env, then runs the real git
git_spy() {
  local real
  unset GIT_CONFIG_COUNT # an outer env config would shift the index the assertions read
  real=$(command -v git)
  printf '#!/bin/sh\n[ "$3" = fetch ] && env | grep "^GIT_CONFIG_" | sort >>"%s/fetch.env"\nexec "%s" "$@"\n' "$SANDBOX" "$real" >"$SANDBOX/bin/git"
  chmod +x "$SANDBOX/bin/git"
}

@test "the fetch goes to GitHub over HTTPS with gh's token, so a pass with no ssh-agent key pulls (ar-7632)" {
  # 2026-12-05: #4641 merged, and a --now pass outside agent-land on the workstation said "fetch
  # failed": its git@github.com origin needs an ssh-agent key no headless caller holds.
  git_spy
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_output --regexp '^~/\.dotfiles: fast-forwarded main '
  [ -f "$SANDBOX/fetch.env" ] || fail 'the spy saw no fetch'
  run cat "$SANDBOX/fetch.env"
  assert_line 'GIT_CONFIG_KEY_0=url.https://github.com/.insteadOf'
  assert_line 'GIT_CONFIG_VALUE_0=git@github.com:'
}

@test "negative control: with no gh token the fetch keeps the checkout's own remote" {
  git_spy
  : >"$GH_FIXTURE/auth.fail"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_output --regexp '^~/\.dotfiles: fast-forwarded main '
  [ -f "$SANDBOX/fetch.env" ] || fail 'the spy saw no fetch'
  run grep -c insteadOf "$SANDBOX/fetch.env"
  assert_output 0
}

@test "--now for a repo that is not a stowed checkout prints nothing and moves nothing" {
  merge pub v2
  git init -q "$SANDBOX/other"
  run "$PULL" --now "$SANDBOX/other"
  assert_success
  assert_output ''
  assert_equal "$(cat "$PUB/f")" v1
  run "$PULL" --now "$SANDBOX/not-a-dir"
  assert_success
  assert_output ''
}

@test "the shell pass moves both checkouts, then holds off until the interval passes" {
  merge pub v2
  merge priv v2
  run "$PULL"
  assert_success
  assert_output ''
  assert_equal "$(cat "$PUB/f")" v2
  assert_equal "$(cat "$PRIV/f")" v2
  merge priv v3
  run "$PULL"
  assert_equal "$(cat "$PRIV/f")" v2
  DOTFILES_AUTOPULL_INTERVAL=0 run "$PULL"
  assert_equal "$(cat "$PRIV/f")" v3
}

@test "the shell pass with no private checkout still moves the public one" {
  rm -rf "$PRIV"
  merge pub v2
  run "$PULL"
  assert_success
  assert_equal "$(cat "$PUB/f")" v2
}

@test "an untracked file at a path the merge adds stays put, and the line names it" {
  printf 'g1\n' >"$SANDBOX/pub-up/g"
  git -C "$SANDBOX/pub-up" add g && git -C "$SANDBOX/pub-up" commit -qm g && git -C "$SANDBOX/pub-up" push -q origin HEAD:main
  printf 'mine\n' >"$PUB/g"
  run "$PULL" --now "$PUB"
  assert_output --regexp ': local files in the way: g$'
  assert_equal "$(cat "$PUB/g")" mine
}

@test "the silent shell pass logs a checkout it could not move" {
  git -C "$PRIV" checkout -q --detach
  run "$PULL"
  assert_output ''
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial '~/.dotfiles-private: detached HEAD, left alone'
}

# The build tree every Rust tool builds in (build_at): the sources under src/, each crate's target dir
# under target/<crate path>.
build_dir() { printf '%s\n' "$XDG_CACHE_HOME/dotfiles-autopull/build"; }

# rust_tool <crate> <bin> <mtime> [front] -> origin's main and the checkout track $PUB/.local/src/<crate>, whose
# target/release holds a built <bin> dated @<mtime>, linked from ~/.local/bin as build_local_rust_tools
# links it; with front, the checkout also tracks .local/bin/<bin> into that build, as it does a fleet front, so
# the crate is staged (built before the fast-forward, under the pass lock); `cargo` is a stub that logs its arguments and directory and exits 101 when
# $SANDBOX/cargo.fail exists, or writes each of the crate's binaries anew into $CARGO_TARGET_DIR when
# $SANDBOX/cargo.builds exists (a crate or path dependency changed), else writes nothing (a no-op build).
rust_tool() {
  local crate="$PUB/.local/src/$1" up="$SANDBOX/pub-up"
  mkdir -p "$up/.local/src/$1" "$HOME/.local/bin"
  : >"$up/.local/src/$1/Cargo.toml"
  [ "${4:-}" != front ] || { mkdir -p "$up/.local/bin" && ln -sfn "../src/$1/target/release/$2" "$up/.local/bin/$2"; }
  git -C "$up" add .local && git -C "$up" commit -qm "crate $1" && git -C "$up" push -q origin HEAD:main
  git -C "$PUB" pull -q --ff-only
  mkdir -p "$crate/target/release"
  : >"$crate/target/release/$2" && touch -d "@$3" "$crate/target/release/$2"
  ln -sfn "$crate/target/release/$2" "$HOME/.local/bin/$2"
  printf '%s %s\n' "$1" "$2" >>"$SANDBOX/bins"
  cat >"$SANDBOX/bin/cargo" <<'STUB'
#!/bin/sh
printf 'cargo %s in %s\n' "$*" "$PWD" >>"$NOTES_FIXTURE/calls.log"
[ -e "$SANDBOX/cargo.fail" ] && { echo 'error[E0425]: stub'; exit 101; }
[ -e "$SANDBOX/cargo.builds" ] || exit 0
echo "built ${PWD##*/} with the checkout at f=$(cat "$PUB/f")" >>"$NOTES_FIXTURE/calls.log"
mkdir -p "$CARGO_TARGET_DIR/release"
awk -v c="${PWD##*/}" '$1 == c { print $2 }' "$SANDBOX/bins" | while read -r b; do
  printf 'built from f=%s at %s\n' "$(cat ../../../f)" "$(date +%s%N)" >"$CARGO_TARGET_DIR/release/$b"
done
STUB
  chmod +x "$SANDBOX/bin/cargo"
  export SANDBOX PUB
}

# unit <bin> <state> <started> -> the systemctl stub serves <bin>.service as <state> since @<started>
unit() {
  printf '%s\n' "$2" >"$NOTES_FIXTURE/systemctl.show.$1.service.ActiveState"
  printf '@%s\n' "$3" >"$NOTES_FIXTURE/systemctl.show.$1.service.ActiveEnterTimestamp"
}

@test "a fast-forward that changes a crate rebuilds its tool and restarts the unit running the old binary" {
  rust_tool agent-web agent-web 500
  rust_tool hub-tui hub 500
  unit agent-web active 1000
  touch "$SANDBOX/cargo.builds"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial 'fast-forwarded main'
  assert_line '~: rebuilt agent-web (cargo build --release)'
  assert_line '~: rebuilt hub (cargo build --release)'
  assert_line '~: restarted agent-web.service on the new agent-web'
  # Neither is a crate bash is pinned to, so both build in the after round's own tree, once the pass let the lock go.
  assert_called "cargo build --release --quiet in $(build_dir)/after/src/.local/src/agent-web"
  assert_called "cargo build --release --quiet in $(build_dir)/after/src/.local/src/hub-tui"
  assert_called 'systemctl --user restart agent-web.service'
  assert_not_called 'systemctl --user restart hub.service'
  # The restart leaves its reason for agent-web's stop hook (agent-web-exit, ar-9578); hub was not restarted.
  assert_equal "$(cat "$XDG_RUNTIME_DIR/unit-stop-reason/agent-web.service")" 'autopull: new agent-web'
  assert [ ! -e "$XDG_RUNTIME_DIR/unit-stop-reason/hub.service" ]
}

@test "a moving pass builds the incoming head before the fast-forward and puts each binary in place right after it, so the checkout never runs its new bash with an old binary (ar-9873)" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 '~: rebuilt agent-queue (cargo build --release)'
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  # Built while the checkout still sat on v1, from v2's sources, and installed by the time the pass ended.
  assert_called 'built fleet with the checkout at f=v1'
  run cat "$PUB/.local/src/fleet/target/release/agent-queue"
  assert_output --partial 'built from f=v2 '
  assert_equal "$(cat "$PUB/f")" v2
  # The checkout's own crate dir never gets a build tree of its own.
  [ ! -e "$PUB/.local/src/fleet/target/release/.fingerprint" ] && [ ! -e "$(build_dir)/src/.local/src/fleet/target" ] ||
    fail 'cargo wrote outside the build tree target dir'
  # Negative control: with the build tree current, the next pass installs nothing new.
  rm "$SANDBOX/cargo.builds"
  run "$PULL" --now "$PUB"
  assert_success
  refute_output --partial 'rebuilt'
}

@test "an autopull build runs half the CPUs nproc gives as cargo jobs, at least 1, at nice 19, and DOTFILES_AUTOPULL_BUILD_JOBS overrides it (hc-2223)" {
  rust_tool fleet agent-queue 500
  printf '#!/bin/sh\nprintf "jobs=%%s nice=%%s\\n" "$CARGO_BUILD_JOBS" "$(nice)" >>"%s/cargo.env"\n' "$SANDBOX" >"$SANDBOX/bin/cargo"
  printf '#!/bin/sh\ncat "%s/nproc.out"\n' "$SANDBOX" >"$SANDBOX/bin/nproc"
  chmod +x "$SANDBOX/bin/cargo" "$SANDBOX/bin/nproc"
  for n in 4 1; do
    echo "$n" >"$SANDBOX/nproc.out"
    run "$PULL" --now "$PUB"
    assert_success
  done
  DOTFILES_AUTOPULL_BUILD_JOBS=3 run "$PULL" --now "$PUB"
  assert_success
  run cat "$SANDBOX/cargo.env"
  assert_output "$(printf '%s\n' 'jobs=2 nice=19' 'jobs=1 nice=19' 'jobs=3 nice=19')"
}

@test "the deploy step runs at a build's priority, nice 19, as every build does (hc-2234)" {
  printf '#!/bin/sh\nnice >"%s/deploy.nice"\n' "$SANDBOX" >"$SANDBOX/deploy"
  chmod +x "$SANDBOX/deploy"
  DOTFILES_DEPLOY="$SANDBOX/deploy" run "$PULL" --now "$PUB"
  assert_success
  assert_equal "$(cat "$SANDBOX/deploy.nice")" 19
}

@test "a pass whose pre-merge build finds another pass waiting gives way, and the next pass never does: it builds and moves (hc-2234)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  merge pub v2
  local c="$XDG_CACHE_HOME/dotfiles-autopull"
  mkdir -p "$c"
  exec 7>>"$c/waiting-$(basename "$PUB").lock" && flock -n 7
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 --regexp '^~/\.dotfiles: a newer pass is waiting, so main stays at [0-9a-f]{8} and that pass moves it past [0-9a-f]{8}$'
  refute_output --partial 'rebuilt'
  assert_not_called 'built fleet'
  assert_equal "$(cat "$PUB/f")" v1
  # Still a pass waiting, but this one follows a pass that gave way: it builds the head and moves.
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 '~: rebuilt agent-queue (cargo build --release)'
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$(cat "$PUB/f")" v2
  # The first pass's backstop request queued behind the place; that pass pulled after it asked, so it runs none.
  exec 7>&-
  timeout 60 flock -x "$c/bg.lock" true
  run grep -F "(background): done; pulled by the pass before it, which fetched after this request" "$c/autopull.log"
  assert_success
  # Negative control: with no pass waiting, a moving pass builds and moves as it always did.
  merge pub v3
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$(cat "$PUB/f")" v3
}

@test "a pass that gave way to a waiter that dies before it pulls still gets its checkout moved, by its own backstop request (hc-2234, ar-10344)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  merge pub v2
  local c="$XDG_CACHE_HOME/dotfiles-autopull"
  mkdir -p "$c"
  exec 7>>"$c/waiting-$(basename "$PUB").lock" && flock -n 7
  run "$PULL" --now "$PUB"
  assert_line --index 0 --partial 'a newer pass is waiting'
  assert_equal "$(cat "$PUB/f")" v1
  # The waiter dies without taking the lock; the backstop request takes its place and runs the pass.
  exec 7>&-
  timeout 60 flock -x "$c/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v2
  run grep -E '\] --now .+ \(background\): done; ~/\.dotfiles: fast-forwarded main' "$c/autopull.log"
  assert_success
}

@test "a pre-merge build the budget cuts short holds the checkout on its old head, and its backstop request resumes it; past HOLD_PASSES a pass moves without it (ar-10550)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  # The first build runs out of the budget mid-build (exit 124, as building's timeout ends it); the next one builds.
  mv "$SANDBOX/bin/cargo" "$SANDBOX/bin/cargo-stub"
  printf '#!/bin/sh\n[ -e "%s/cargo.cut" ] && rm "%s/cargo.cut" && exit 124\nexec "%s/bin/cargo-stub" "$@"\n' \
    "$SANDBOX" "$SANDBOX" "$SANDBOX" >"$SANDBOX/bin/cargo"
  chmod +x "$SANDBOX/bin/cargo"
  touch "$SANDBOX/cargo.cut"
  merge pub v2
  local c="$XDG_CACHE_HOME/dotfiles-autopull"
  run "$PULL" --now "$PUB"
  assert_line '~: build budget of 900s ran out mid-build, agent-queue not rebuilt'
  assert_line --regexp '^~/\.dotfiles: the build of [0-9a-f]{8} ran out of its budget, so main stays at [0-9a-f]{8} and the next pass resumes it$'
  refute_line --partial 'fast-forwarded main'
  assert_equal "$(cat "$PUB/f")" v1
  # The backstop request is the next pass: it builds v2 and moves the checkout with it.
  timeout 60 flock -x "$c/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v2
  run cat "$PUB/.local/src/fleet/target/release/agent-queue"
  assert_output --partial 'built from f=v2 '
  [ ! -e "$c/held" ] || fail 'a pass that moved left the hold count behind'
  # Held HOLD_PASSES passes in a row already, a cut pass moves without the build, and says so.
  merge pub v3
  printf '5 1\n' >"$c/held"
  DOTFILES_AUTOPULL_BUILD_SECS=0 run "$PULL" --now "$PUB"
  assert_line '~: build budget of 0s spent, agent-queue not rebuilt'
  assert_line '~/.dotfiles: the build ran out of its budget 5 passes in a row, so main moves without it'
  assert_equal "$(cat "$PUB/f")" v3
}

@test "an autopull build runs in its own scope with a MemoryMax of half of MemTotal, at most that many jobs of BUILD_JOB_MB, and the oom killer's first pick (hc-2246)" {
  rust_tool fleet agent-queue 500
  printf '#!/bin/sh\nprintf "jobs=%%s\\n" "$CARGO_BUILD_JOBS" >>"%s/cargo.env"\n' "$SANDBOX" >"$SANDBOX/bin/cargo"
  printf '#!/bin/sh\necho 8\n' >"$SANDBOX/bin/nproc"
  printf '#!/bin/sh\nprintf "choom %%s\\n" "$*" >>"%s/scope.log"\nshift 3\nexec "$@"\n' "$SANDBOX" >"$SANDBOX/bin/choom"
  printf '#!/bin/sh\nprintf "systemd-run %%s\\n" "$*" >>"%s/scope.log"\ncase "$1" in true) exit 0;; esac\nwhile :; do case "$1" in -p) shift 2;; --*) shift;; *) break;; esac; done\nexec "$@"\n' "$SANDBOX" >"$SANDBOX/bin/systemd-run"
  chmod +x "$SANDBOX/bin/cargo" "$SANDBOX/bin/nproc" "$SANDBOX/bin/choom" "$SANDBOX/bin/systemd-run"
  python3 -c 'import socket,sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$XDG_RUNTIME_DIR/bus"
  # 8 CPUs would give 4 jobs; 6000 MiB of budget holds 2 jobs of 2800.
  DOTFILES_AUTOPULL_BUILD_MEM_MB=6000 run "$PULL" --now "$PUB"
  assert_success
  assert_equal "$(head -n 1 "$SANDBOX/cargo.env")" jobs=2
  run grep -c 'systemd-run --user --scope --quiet --collect -p MemoryMax=6000M -p MemorySwapMax=0 ' "$SANDBOX/scope.log"
  assert_output 1
  run grep -c 'choom -n 1000 -- ' "$SANDBOX/scope.log"
  assert_output --regexp '^[1-9]'
  # A budget under one job still builds, with one job.
  rm "$SANDBOX/cargo.env"
  DOTFILES_AUTOPULL_BUILD_MEM_MB=1000 run "$PULL" --now "$PUB"
  assert_equal "$(head -n 1 "$SANDBOX/cargo.env")" jobs=1
}

# waiter_held -> the waiting place of the public checkout taken on fd 7, as a detached pass waiting for the
# pass lock holds it, and the pass log turned into a pipe the test reads on fd 6, so the test sees each
# logged line the moment it is written, with no timer
waiter_held() {
  c="$XDG_CACHE_HOME/dotfiles-autopull"
  mkdir -p "$c"
  rm -f "$c/autopull.log" && mkfifo "$c/autopull.log" && exec 6<>"$c/autopull.log"
  exec 7>>"$c/waiting-$(basename "$PUB").lock" && flock -n 7
}

# logged -> every line the pass log pipe holds now, its time stamp cut
logged() {
  local l
  while read -r -t 0 -u 6 && read -r -u 6 l; do printf '%s\n' "${l#*] }"; done
}

@test "a detached request that finds a pass already waiting merges into it, and runs no pass once that waiter pulled after it asked (hc-2246, ar-10344)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  merge pub v2
  waiter_held
  run "$PULL" --now "$PUB" --bg
  assert_success
  read -r -u 6 line
  assert_equal "${line#*] }" "--now $PUB (background): merged into the pass already waiting"
  # The waiter takes the lock and pulls, fetching after the request asked.
  run "$PULL" --now "$PUB"
  assert_line --partial 'fast-forwarded main'
  exec 7>&-
  # The request holds bg.lock shared until it ends, so taking it exclusive awaits it with no timer.
  timeout 60 flock -x "$c/bg.lock" true
  run logged
  assert_line "--now $PUB (background): done; pulled by the pass before it, which fetched after this request"
  refute_line --partial '(background): done; ~/'
  assert_equal "$(cat "$PUB/f")" v2
}

@test "a merged request whose waiter dies without pulling runs the pass itself, and the checkout reaches the requested commit (ar-10344)" {
  # A pass before the request proves nothing for it: its fetch predates the landing.
  run "$PULL" --now "$PUB"
  assert_line --partial 'already current at'
  merge pub v2
  waiter_held
  DOTFILES_AUTOPULL_BG=1 DOTFILES_AUTOPULL_ASKED=$(date +%s%N) DOTFILES_AUTOPULL_LOCK_SECS=60 "$PULL" --now "$PUB" 3>&- 6>&- 7>&- &
  read -r -u 6 line
  assert_equal "${line#*] }" "--now $PUB (background): merged into the pass already waiting"
  # The waiter dies before it takes the lock: its place frees and no pass ran.
  exec 7>&-
  wait $!
  assert_equal "$(cat "$PUB/f")" v2
  run logged
  assert_line --regexp "^--now $PUB \(background\): done; ~/\.dotfiles: fast-forwarded main "
}

@test "a detached request for the private checkout that a public pass fetched after runs no pass of its own: no landing starves behind the other repo's passes (ar-10035)" {
  merge priv v2
  asked=$(date +%s%N)
  run "$PULL" --now "$PUB"
  assert_line --index 1 --partial '~/.dotfiles-private: fast-forwarded main'
  merge priv v3
  DOTFILES_AUTOPULL_BG=1 DOTFILES_AUTOPULL_ASKED=$asked run "$PULL" --now "$PRIV"
  assert_success
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_line --partial "--now $PRIV (background): done; pulled by the pass before it, which fetched after this request"
  assert_equal "$(cat "$PRIV/f")" v2
}

# deploy_check <crate> <exit> <last line> -> an executable deploy-check in the crate that logs its run
# and prints the line, then exits <exit>.
deploy_check() {
  printf '#!/bin/sh\necho "deploy-check ran" >>"%s/calls.log"\necho "early line"\necho "%s"\nexit %s\n' \
    "$NOTES_FIXTURE" "$3" "$2" >"$PUB/.local/src/$1/deploy-check"
  chmod +x "$PUB/.local/src/$1/deploy-check"
}

@test "a restarted unit's crate deploy-check runs right after its restart: its last line is said, and a failure is logged" {
  rust_tool agent-web agent-web 2000
  unit agent-web active 1000
  deploy_check agent-web 0 'agent-web deploy check: cold under 1000 ms'
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: restarted agent-web.service on the new agent-web'
  assert_line '~: agent-web deploy check: cold under 1000 ms'
  assert_called 'deploy-check ran'
  deploy_check agent-web 1 'agent-web deploy check: cold over 1000 ms: agents.example #infra 1834 ms'
  unit agent-web active 1000
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial '~: agent-web deploy check failed (exit 1): agent-web deploy check: cold over 1000 ms: agents.example #infra 1834 ms; report in'
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'early line'
}

@test "negative control: a unit not restarted runs no deploy-check" {
  rust_tool agent-web agent-web 500
  unit agent-web active 1000
  deploy_check agent-web 0 'agent-web deploy check: ran'
  run "$PULL" --now "$PUB"
  assert_success
  refute_line --partial 'deploy check'
  assert_not_called 'deploy-check ran'
}

@test "a current tool is not restarted, and one built by hand after its unit started is, though the checkout did not move" {
  rust_tool agent-web agent-web 500
  unit agent-web active 1000
  run "$PULL" --now "$PUB"
  assert_success
  refute_line --partial 'rebuilt'
  refute_line --partial 'restarted'
  assert_called "cargo build --release --quiet in $(build_dir)/after/src/.local/src/agent-web"
  assert_not_called 'systemctl --user restart'
  assert [ ! -e "$XDG_RUNTIME_DIR/unit-stop-reason/agent-web.service" ]
  touch -d @2000 "$PUB/.local/src/agent-web/target/release/agent-web"
  run "$PULL" --now "$PUB"
  assert_success
  refute_line --partial 'rebuilt'
  assert_line '~: restarted agent-web.service on the new agent-web'
}

# fake_proc <pid> <exe> <cwd> <arg>... -> a /proc entry for restart_panes (DOTFILES_AUTOPULL_PROC): its
# exe and cwd links and its NUL-separated cmdline
fake_proc() {
  local d="$SANDBOX/proc/$1"
  mkdir -p "$d"
  ln -sfn "$2" "$d/exe"
  ln -sfn "$3" "$d/cwd"
  shift 3
  printf '%s\0' "$@" >"$d/cmdline"
}

@test "a tmux pane whose own process runs a replaced tool binary is respawned on the new one; a current one, a non-tool and a shell child are not (ar-10237)" {
  rust_tool hub-tui hub 500
  touch "$SANDBOX/cargo.builds"
  export DOTFILES_AUTOPULL_PROC="$SANDBOX/proc"
  hub_bin=$(readlink -f "$PUB/.local/src/hub-tui/target/release/hub")
  mkdir -p "$SANDBOX/hc" "$TMUX_TMPDIR/tmux-$(id -u)"
  unix_sock "$TMUX_TMPDIR/tmux-$(id -u)/hub"
  # hub:board: the old hub, which install_built renames the build over, so its exe reads deleted.
  fake_proc 101 "$hub_bin (deleted)" "$SANDBOX/hc" "$HOME/.local/bin/hub" --tab queue
  # A current hub, an old nvim (not a tool) and a shell (whose child hub is not the pane's process).
  fake_proc 102 "$hub_bin" "$SANDBOX/hc" "$HOME/.local/bin/hub"
  fake_proc 103 "/usr/bin/nvim (deleted)" "$SANDBOX/hc" nvim
  fake_proc 104 /usr/bin/zsh "$SANDBOX/hc" zsh
  tmux_script <<'BODY'
#!/usr/bin/env bash
printf 'tmux %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
case " $* " in
  *' list-panes '*) printf '%s\n' '%1 101 hub:board' '%2 102 hub:spare' '%3 103 hub:hub' '%4 104 hub:shell' ;;
esac
exit 0
BODY
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt hub (cargo build --release)'
  assert_line '~: restarted tmux pane hub/hub:board on the new hub'
  assert_called "tmux -L hub respawn-pane -k -t %1 -c $SANDBOX/hc"
  # Typed into a shell, so the argv is shell-quoted (the sandbox path has a space in it).
  printf -v typed 'exec %q --tab queue' "$HOME/.local/bin/hub"
  assert_called "tmux -L hub send-keys -t %1 $typed Enter"
  for p in %2 %3 %4; do assert_not_called "respawn-pane -k -t $p "; done
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'restarted tmux pane hub/hub:board on the new hub'
  # A binary gone with nothing in its place (a cargo clean) leaves the pane running, and says so.
  : >"$NOTES_FIXTURE/calls.log"
  rm "$SANDBOX/cargo.builds" "$(build_dir)/target/.local/src/hub-tui/release/hub" "$hub_bin"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: tmux pane hub/hub:board runs a hub that is gone and nothing replaced it, left running'
  assert_not_called 'respawn-pane'
  touch "$hub_bin"
  # Negative control: once the pane runs the new binary, the next pass respawns nothing.
  : >"$NOTES_FIXTURE/calls.log"
  fake_proc 101 "$hub_bin" "$SANDBOX/hc" "$HOME/.local/bin/hub" --tab queue
  run "$PULL" --now "$PUB"
  assert_success
  refute_line --partial 'tmux pane'
  assert_not_called 'respawn-pane'
}

@test "a unit that is not running is never started" {
  rust_tool agent-web agent-web 500
  unit agent-web inactive 1000
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt agent-web (cargo build --release)'
  assert_not_called 'systemctl --user restart'
}

@test "a failed build is named on the line and logged, the old binary and its unit stay, and the pull still succeeds" {
  rust_tool agent-web agent-web 500
  unit agent-web active 1000
  touch "$SANDBOX/cargo.fail"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial 'fast-forwarded main'
  assert_line --partial '~: cargo build of agent-web failed (exit 101), the binary on disk stays; report in'
  # Built once a pass, in the after round, so it is tried and said once.
  run grep -c 'cargo build of agent-web failed' <<<"$output"
  assert_output 1
  assert_equal "$(grep -c '^cargo build' "$NOTES_FIXTURE/calls.log")" 1
  assert_not_called 'systemctl --user restart'
  # The next pass tries it again.
  run "$PULL" --now "$PUB"
  assert_line --partial '~: cargo build of agent-web failed (exit 101)'
  assert_equal "$(grep -c '^cargo build' "$NOTES_FIXTURE/calls.log")" 2
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'error[E0425]: stub'
}

@test "negative control: a link into another tree's target/release is not built" {
  rust_tool agent-web agent-web 500
  mkdir -p "$SANDBOX/elsewhere/.local/src/x/target/release"
  : >"$SANDBOX/elsewhere/.local/src/x/Cargo.toml"
  : >"$SANDBOX/elsewhere/.local/src/x/target/release/x"
  ln -sfn "$SANDBOX/elsewhere/.local/src/x/target/release/x" "$HOME/.local/bin/x"
  run "$PULL" --now "$PUB"
  assert_success
  assert_called "in $(build_dir)/after/src/.local/src/agent-web"
  assert_not_called "in $SANDBOX/elsewhere"
}

@test "a link the checkout tracks into a crate's build is built once, and deployed again after the build that resolves it" {
  # agent-queue's shape: stow serves ~/.local/bin/q -> the checkout's .local/bin/q, a tracked link
  # to ../src/fleet/target/release/q that dangles until the crate is built.
  local up="$SANDBOX/pub-up"
  mkdir -p "$up/.local/bin" "$up/.local/src/fleet" "$HOME/.local/bin"
  : >"$up/.local/src/fleet/Cargo.toml"
  ln -s ../src/fleet/target/release/q "$up/.local/bin/q"
  git -C "$up" add .local && git -C "$up" commit -qm 'q front' && git -C "$up" push -q origin HEAD:main
  git -C "$PUB" pull -q --ff-only
  ln -s ../../.dotfiles/.local/bin/q "$HOME/.local/bin/q"
  # The same binary linked from ~/.local/bin too is still one build.
  ln -s "$PUB/.local/src/fleet/target/release/q" "$HOME/.local/bin/q2"
  printf '#!/bin/sh\nprintf "cargo %%s in %%s\\n" "$*" "$PWD" >>"$NOTES_FIXTURE/calls.log"\nmkdir -p "$CARGO_TARGET_DIR/release" && : >"$CARGO_TARGET_DIR/release/q"\n' >"$SANDBOX/bin/cargo"
  printf '#!/bin/sh\n[ -e "$HOME/.local/bin/q" ] && s=resolves || s=dangles\necho "deploy with q $s" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/deploy-stub"
  chmod +x "$SANDBOX/bin/cargo" "$SANDBOX/deploy-stub"
  export DOTFILES_DEPLOY="$SANDBOX/deploy-stub"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt q (cargo build --release)'
  run grep -E '^(cargo|deploy)' "$NOTES_FIXTURE/calls.log"
  assert_output "$(printf '%s\n' 'deploy with q dangles' "cargo build --release --quiet in $(build_dir)/src/.local/src/fleet" 'deploy with q resolves')"
}

@test "a pulled file is linked right after the fast-forward, before the pass's own builds, and a pass whose builds change nothing deploys once (ar-6981)" {
  rust_tool fleet agent-queue 500 front
  printf '#!/bin/sh\necho deploy >>"$NOTES_FIXTURE/calls.log"\necho "  linked    ~/.local/bin/new-tool -> ~/.dotfiles/.local/bin/new-tool"\n' >"$SANDBOX/deploy-stub"
  chmod +x "$SANDBOX/deploy-stub"
  export DOTFILES_DEPLOY="$SANDBOX/deploy-stub"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 1 '~: linked 1 missing file(s) into $HOME (dotfiles-deploy --apply --missing)'
  run grep -E '^(cargo|deploy)' "$NOTES_FIXTURE/calls.log"
  # The incoming head's build runs before the move, so it leaves no pulled file unlinked.
  local build="cargo build --release --quiet in $(build_dir)/src/.local/src/fleet"
  assert_output "$(printf '%s\n' "$build" deploy "$build")"
}

@test "a failed crate build keeps the home link into the checkout's crate link, which runs once the crate is built (ar-8362)" {
  export DOTFILES_DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy"
  rm -rf "$PRIV" # both fixtures track f; one repo keeps the manifest free of dual ownership
  # agent-queue's shape, pulled before its crate was ever built: ~/.local/bin/q -> the checkout's
  # .local/bin/q -> ../src/fleet/target/release/q, which dangles until the build.
  local up="$SANDBOX/pub-up"
  mkdir -p "$up/.local/bin" "$up/.local/src/fleet" "$HOME/.local/bin"
  : >"$up/.local/src/fleet/Cargo.toml"
  printf 'tool\n' >"$up/.local/bin/other"
  ln -s ../src/fleet/target/release/q "$up/.local/bin/q"
  git -C "$up" add .local && git -C "$up" commit -qm 'q front' && git -C "$up" push -q origin HEAD:main
  ln -s ../../.dotfiles/.local/bin/q "$HOME/.local/bin/q"
  cat >"$SANDBOX/bin/cargo" <<'STUB'
#!/bin/sh
[ -e "$SANDBOX/cargo.fail" ] && { echo 'error: stub'; exit 101; }
t=${CARGO_TARGET_DIR:-target}
mkdir -p "$t/release" && printf '#!/bin/sh\necho q runs\n' >"$t/release/q" && chmod +x "$t/release/q"
STUB
  chmod +x "$SANDBOX/bin/cargo"
  export SANDBOX
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial '~: cargo build of q failed (exit 101)'
  refute_output --partial 'pruned'
  [ -L "$HOME/.local/bin/q" ] || fail 'the failed build lost the home link'
  # Any later build (the next pass, the installer, one by hand) puts q back on PATH with no deploy.
  rm "$SANDBOX/cargo.fail"
  (cd "$PUB/.local/src/fleet" && cargo build --release)
  run "$HOME/.local/bin/q"
  assert_success
  assert_output 'q runs'
}

@test "a crate link a pull added is linked into \$HOME in the pass whose build resolves it" {
  export DOTFILES_DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy"
  rm -rf "$PRIV"
  local up="$SANDBOX/pub-up"
  mkdir -p "$up/.local/bin" "$up/.local/src/fleet"
  : >"$up/.local/src/fleet/Cargo.toml"
  ln -s ../src/fleet/target/release/q "$up/.local/bin/q"
  git -C "$up" add .local && git -C "$up" commit -qm 'q front' && git -C "$up" push -q origin HEAD:main
  cat >"$SANDBOX/bin/cargo" <<'STUB'
#!/bin/sh
mkdir -p "$CARGO_TARGET_DIR/release" && printf '#!/bin/sh\necho q runs\n' >"$CARGO_TARGET_DIR/release/q" && chmod +x "$CARGO_TARGET_DIR/release/q"
STUB
  chmod +x "$SANDBOX/bin/cargo"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt q (cargo build --release)'
  run "$HOME/.local/bin/q"
  assert_success
  assert_output 'q runs'
}

# q_upstream -> origin's main adds the crate fleet and its front .local/bin/q, and cargo is a stub that
# honors CARGO_TARGET_DIR, as the real one does, and logs whether the checkout had moved yet.
q_upstream() {
  export DOTFILES_DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy" PUB
  rm -rf "$PRIV"
  local up="$SANDBOX/pub-up"
  mkdir -p "$up/.local/bin" "$up/.local/src/fleet"
  : >"$up/.local/src/fleet/Cargo.toml"
  ln -s ../src/fleet/target/release/q "$up/.local/bin/q"
  git -C "$up" add .local && git -C "$up" commit -qm 'q front' && git -C "$up" push -q origin HEAD:main
  cat >"$SANDBOX/bin/cargo" <<'STUB'
#!/bin/sh
t=${CARGO_TARGET_DIR:-$PWD/target}
[ -L "$PUB/.local/bin/q" ] && s=moved || s=unmoved
printf 'cargo in %s into %s, checkout %s\n' "$PWD" "$t" "$s" >>"$NOTES_FIXTURE/calls.log"
mkdir -p "$t/release" && printf '#!/bin/sh\necho q runs\n' >"$t/release/q" && chmod +x "$t/release/q"
STUB
  chmod +x "$SANDBOX/bin/cargo"
}

@test "a crate link a pull adds is built before the fast-forward and put in place right after it, so it never dangles (ar-8495, ar-9873)" {
  q_upstream
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 '~: rebuilt q (cargo build --release)'
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  # The incoming head's build ran before the move; the pass's own build of the new head is a no-op.
  run grep '^cargo' "$NOTES_FIXTURE/calls.log"
  assert_output "$(printf '%s\n' "cargo in $(build_dir)/src/.local/src/fleet into $(build_dir)/target/.local/src/fleet, checkout unmoved" \
    "cargo in $(build_dir)/src/.local/src/fleet into $(build_dir)/target/.local/src/fleet, checkout moved")"
  ! compgen -G "$PUB/.local/src/fleet/target/release/q.new.*" >/dev/null || fail 'the copy was left beside the binary'
  run "$HOME/.local/bin/q"
  assert_success
  assert_output 'q runs'
  # Negative control: a build that writes the same bytes puts nothing in place and says nothing.
  : >"$NOTES_FIXTURE/calls.log"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  refute_output --partial 'rebuilt'
  run grep -c '^cargo' "$NOTES_FIXTURE/calls.log"
  assert_output 2
}

@test "negative control: a merge a local file will refuse builds no incoming head and puts nothing in the checkout (ar-8495, ar-9873)" {
  q_upstream
  merge pub v2
  printf 'local edit\n' >"$PUB/f"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --regexp '^~/\.dotfiles: not fast-forwarded, main stays at [0-9a-f]{8}: local files in the way: f$'
  refute_output --partial 'rebuilt'
  # attach_rust builds HEAD after the refusal, so a build of the incoming head would build both heads.
  assert_not_called 'cargo build'
  [ ! -e "$PUB/.local/src/fleet" ] || fail 'a crate the merge never brought was put in the checkout'
}

@test "a failed build still restarts a unit older than the binary on disk, and an empty budget holds back only the staged builds (ar-10369)" {
  rust_tool agent-web agent-web 2000
  unit agent-web active 1000
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial '~: cargo build of agent-web failed (exit 101)'
  assert_line '~: restarted agent-web.service on the new agent-web'
  rm "$SANDBOX/cargo.fail"
  rust_tool fleet agent-queue 500 front
  : >"$NOTES_FIXTURE/calls.log"
  DOTFILES_AUTOPULL_BUILD_SECS=0 run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: build budget of 0s spent, agent-queue not rebuilt'
  assert_not_called "cargo build --release --quiet in $(build_dir)/src/"
  # agent-web builds after the pass, on no budget: on ctl-hel1 the budget cut it every pass, and the next pass started it over (ar-10369).
  assert_called "cargo build --release --quiet in $(build_dir)/after/src/.local/src/agent-web"
  refute_line --partial 'agent-web not rebuilt'
}

# notes_install <live> -> notes as notes-bootstrap installs it: a tracked notes-cli crate (rust_tool, so
# the same cargo stub builds it), and ~/.local/bin/notes linking a published COPY under
# ~/.local/lib/notes that holds <live>, not a link into target/release.
notes_install() {
  rust_tool notes-cli notes 500
  mkdir -p "$HOME/.local/lib/notes"
  printf '%s\n' "$1" >"$HOME/.local/lib/notes/notes"
  ln -sfn "$HOME/.local/lib/notes/notes" "$HOME/.local/bin/notes"
}

@test "a moving pass builds notes at the incoming head before the fast-forward and puts it over its published copy right after, so the new bash never calls an old notes (ar-10323)" {
  notes_install old
  touch "$SANDBOX/cargo.builds"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 '~: rebuilt notes (cargo build --release)'
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  # Built in the build tree while the checkout still sat on v1, from v2's sources.
  assert_called "cargo build --release --quiet in $(build_dir)/src/.local/src/notes-cli"
  assert_called 'built notes-cli with the checkout at f=v1'
  run cat "$HOME/.local/lib/notes/notes"
  assert_output --partial 'built from f=v2 '
  # Still a link to the published copy, never into the checkout's target/release.
  assert_equal "$(readlink "$HOME/.local/bin/notes")" "$HOME/.local/lib/notes/notes"
  # Negative control: with the build tree current, the next pass publishes nothing new.
  rm "$SANDBOX/cargo.builds"
  run "$PULL" --now "$PUB"
  assert_success
  refute_output --partial 'rebuilt'
}

@test "a failed notes build is named and logged, the published copy stays, and the pull still succeeds" {
  notes_install old
  touch "$SANDBOX/cargo.fail"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial '~: cargo build of notes failed (exit 101), the binary on disk stays; report in'
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$(cat "$HOME/.local/lib/notes/notes")" old
}

@test "negative control: no ~/.local/bin/notes link means no notes build" {
  notes_install old
  rm "$HOME/.local/bin/notes"
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --now "$PUB"
  assert_success
  assert_not_called 'cargo build --release --quiet in '"$(build_dir)"'/src/.local/src/notes-cli'
  assert_equal "$(cat "$HOME/.local/lib/notes/notes")" old
}

# hold_lock -> this test shell holds the pass lock on fd $held until `exec {held}>&-` (or the test's
# process ends); skips where flock is not installed, as the script then runs unlocked
hold_lock() {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  local lock="$XDG_CACHE_HOME/dotfiles-autopull/pass.lock"
  mkdir -p "${lock%/*}"
  exec {held}>"$lock"
  flock "$held"
}

@test "a --now pass that cannot take the pass lock moves, builds and restarts nothing, and says so (ar-7)" {
  rust_tool agent-web agent-web 2000
  unit agent-web active 1000
  merge pub v2
  before=$(head_of "$PUB")
  hold_lock
  DOTFILES_AUTOPULL_LOCK_SECS=0 run "$PULL" --now "$PUB"
  exec {held}>&-
  assert_success
  assert_output "~: another dotfiles-autopull pass held the lock past 0s, nothing done; rerun: dotfiles-autopull --now $PUB"
  assert_equal "$(head_of "$PUB")" "$before"
  assert_not_called 'cargo build'
  assert_not_called 'systemctl --user restart'
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 --partial 'fast-forwarded main'
  assert_line '~: restarted agent-web.service on the new agent-web'
}

@test "a failing flock is said on a line and the pass still runs, unlocked (ar-7)" {
  printf '#!/bin/sh\nexit 1\n' >"$SANDBOX/bin/flock" && chmod +x "$SANDBOX/bin/flock"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 '~: the pass lock failed (flock exit 1), this pass runs unlocked'
  assert_line --index 1 --partial 'fast-forwarded main'
  assert_equal "$(cat "$PUB/f")" v2
}

@test "a staged build runs under the pass lock and any other after it, under the after lock, each holding the one build slot, and the shell pass skips silently while another holds the pass lock, stamp unwritten (ar-7, ar-10369)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  rust_tool fleet agent-queue 500 front
  rust_tool agent-web agent-web 500
  sed -i '2i c="$XDG_CACHE_HOME/dotfiles-autopull"; flock -n "$c/pass.lock" true && p=free || p=held; flock -n "$c/after.lock" true && a=free || a=held; flock -n "$c/build/build.lock" true && b=free || b=held; echo "cargo in ${PWD##*/}: pass lock $p, after lock $a, build slot $b" >>"$NOTES_FIXTURE/calls.log"' "$SANDBOX/bin/cargo"
  run "$PULL" --now "$PUB"
  assert_success
  assert_called 'cargo in fleet: pass lock held, after lock free, build slot held'
  assert_called 'cargo in agent-web: pass lock free, after lock held, build slot held'
  assert_not_called 'cargo in agent-web: pass lock held'
  run grep -E '\] --now .+: the pass held the pass lock [0-9]+s$' "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_success
  merge pub v2
  before=$(head_of "$PUB")
  hold_lock
  run "$PULL"
  exec {held}>&-
  assert_success
  assert_output ''
  assert_equal "$(head_of "$PUB")" "$before"
  [ ! -e "$XDG_CACHE_HOME/dotfiles-autopull/last-pull" ] || fail 'a skipped shell pass wrote the stamp'
}

@test "a pass that ends while an after round runs leaves the build to that round, which goes round once more and builds the head the pass moved to (ar-10369)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  rust_tool agent-web agent-web 500
  touch "$SANDBOX/cargo.builds"
  # The first agent-web build lands v3 and runs a whole pass while its own round holds the after lock.
  cat >"$SANDBOX/nested" <<NESTED
#!/usr/bin/env bash
[ ! -e "$SANDBOX/nested.done" ] || exit 0
touch "$SANDBOX/nested.done"
printf 'v3\n' >"$SANDBOX/pub-up/f"
git -C "$SANDBOX/pub-up" commit -qam v3 && git -C "$SANDBOX/pub-up" push -q origin HEAD:main
"$PULL" --now "$PUB" >"$SANDBOX/nested.out"
NESTED
  chmod +x "$SANDBOX/nested"
  sed -i "2i [ \"\${PWD##*/}\" != agent-web ] || \"$SANDBOX/nested\"" "$SANDBOX/bin/cargo"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  # The nested pass moved to v3 and built nothing itself: the round running took its request.
  run cat "$SANDBOX/nested.out"
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  refute_line --partial 'rebuilt'
  run grep -c '^built agent-web ' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  run cat "$PUB/.local/src/agent-web/target/release/agent-web"
  assert_output --partial 'built from f=v3 '
}

@test "an autopull build waits for the build slot an install holds, and builds nothing once the wait runs out (ar-10550)" {
  command -v flock >/dev/null 2>&1 || skip 'no flock here'
  rust_tool agent-web agent-web 500
  local slot="$XDG_CACHE_HOME/dotfiles-autopull/build/build.lock"
  mkdir -p "${slot%/*}"
  exec {held}>>"$slot"
  flock "$held"
  merge pub v2
  DOTFILES_AUTOPULL_AFTER_SECS=1 run "$PULL" --now "$PUB"
  exec {held}>&-
  assert_success
  assert_line --partial "waiting for the host's build slot"
  assert_line '~: another build held the build slot past 1s, agent-web not rebuilt'
  assert_not_called 'cargo build'
}

# runner <name> <kind> <mtime> -> an agentctl conf for <name> whose COMMAND runs ~/.local/bin/<name>,
# a link to a script in the public checkout dated @<mtime>, as stow links one
runner() {
  mkdir -p "$PUB/.local/bin" "$HOME/.local/bin" "$AGENTCTL_CONF_DIR"
  : >"$PUB/.local/bin/$1" && touch -d "@$3" "$PUB/.local/bin/$1"
  ln -sfn "$PUB/.local/bin/$1" "$HOME/.local/bin/$1"
  printf 'NAME=%s\nKIND=%s\nCOMMAND="$HOME/.local/bin/%s --watch"\n' "$1" "$2" "$1" >"$AGENTCTL_CONF_DIR/$1.conf"
}

@test "a persistent runner whose script changed after its unit started is restarted, a current one is not (ar-1633)" {
  runner triage persistent 2000
  runner watcher persistent 500
  unit agentctl@triage active 1000
  unit agentctl@watcher active 1000
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: restarted agentctl@triage.service on the new triage'
  assert_called 'systemctl --user restart agentctl@triage.service'
  assert_not_called 'systemctl --user restart agentctl@watcher.service'
}

@test "negative control: a oneshot runner, or a persistent one that is not running, is never restarted" {
  runner nightly oneshot 2000
  runner triage persistent 2000
  unit agentctl@nightly active 1000
  unit agentctl@triage inactive 1000
  run "$PULL" --now "$PUB"
  assert_success
  refute_line --partial 'restarted'
  assert_not_called 'systemctl --user restart'
}

@test "a quoted KIND, \${HOME} in a single-quoted COMMAND and a later COMMAND line read as agentctl's source would" {
  runner triage persistent 2000
  runner old persistent 2000
  printf '%s\n' "NAME=triage" "KIND='persistent'" 'COMMAND="$HOME/.local/bin/old"' "COMMAND='\${HOME}/.local/bin/triage --watch'" >"$AGENTCTL_CONF_DIR/triage.conf"
  rm "$AGENTCTL_CONF_DIR/old.conf"
  unit agentctl@triage active 1000
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: restarted agentctl@triage.service on the new triage'
  refute_line --partial 'on the new old'
}

# reload_says <rc> <line>... -> the agentctl stub answers `reload --if-stale` with these lines and <rc>
reload_says() {
  local rc="$1"; shift
  { printf '#!/bin/sh\nprintf "agentctl %%s\\n" "$*" >>"$NOTES_FIXTURE/calls.log"\n'
    printf 'echo %q\n' "$@"
    printf 'exit %s\n' "$rc"; } >"$SANDBOX/bin/agentctl"
}

@test "a pass runs agentctl reload --if-stale and says the timers it armed, its report in the log" {
  reload_says 0 'agentctl: timers lag their confs: landed edited' 'agentctl: loaded 3 agent(s)'
  run "$PULL" --now "$PUB"
  assert_success
  assert_called 'agentctl reload --if-stale'
  assert_line '~: timers lag their confs: landed edited, reloaded'
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'loaded 3 agent(s)'
}

@test "negative control: a reload with no timer lagging adds no line" {
  run "$PULL" --now "$PUB"
  assert_success
  assert_called 'agentctl reload --if-stale'
  refute_line --partial 'reload'
}

@test "a failed reload is named on the line and logged, and the pull still succeeds" {
  reload_says 3 'agentctl: bad conf'
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_line --partial '~: agentctl reload --if-stale failed (exit 3)'
  run cat "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'agentctl: bad conf'
}
