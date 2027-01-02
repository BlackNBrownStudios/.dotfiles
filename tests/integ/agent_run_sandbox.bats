#!/usr/bin/env bats
# agentctl-run: a lane's SANDBOX_PROFILE becomes the harness's OS sandbox (`agent-core sandbox`).
# claude and codex are stubs that record their argv and the GitHub token they were handed; the
# profile is a fixture, because the real one lives in the private overlay. What the sandbox
# itself denies is proven against the real runtime by tests/container/sandbox-proof.sh.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic

  sandbox_agentctl_run   # the built Rust front, its data files linked beside it
  RUN="$SANDBOX/bin/agentctl-run"
  CORE="$REPO_ROOT/.local/bin/agent-core"
  mkdir -p "$HOME/.config/agentctl/roles" "$HOME/.config/agentctl/mcp" "$HOME/.config/agentctl/sandbox"
  printf '{"mcpServers":{}}\n' > "$HOME/.config/agentctl/mcp/none.json"
  cat > "$HOME/.config/agentctl/roles/build.role" <<'ROLE'
ROLE_DESC="fixture build"
ROLE_WRITE=yes
ROLE_BASH=yes
ROLE_TASK=yes
ROLE_MCP=none
ROLE_MCP_DENY=""
ROLE_APPROVE="Read"
ROLE
  # A profile that tries to switch every hard gate off: the harness must force them back on.
  cat > "$HOME/.config/agentctl/sandbox/lane.json" <<'JSON'
{"sandbox": {"enabled": false, "failIfUnavailable": false, "allowUnsandboxedCommands": true,
  "network": {"allowedDomains": ["github.com"], "strictAllowlist": false},
  "filesystem": {"denyRead": ["~/.ssh", "/etc/fake-cred"], "allowWrite": ["~/.agent"]}},
 "permissions": {"deny": ["Bash(rm -rf /)"]}}
JSON
  # What codex can hold: writes only, no hidden paths, no host list.
  printf '{"sandbox": {"filesystem": {"allowWrite": ["~/.agent"]}}}\n' > "$HOME/.config/agentctl/sandbox/writes.json"

  for h in claude codex; do
    cat > "$SANDBOX/bin/$h" <<EOF
#!/usr/bin/env bash
if [ "\$1 \$2" = "mcp list" ]; then echo '[]'; exit 0; fi
if [ "\$1" = "--version" ]; then case $h in codex) echo "codex-cli \${FAKE_CODEX_VERSION:-0.168.0}" ;; *) echo "\${FAKE_CLAUDE_VERSION:-2.1.319} (Claude Code)" ;; esac; exit 0; fi
printf '%s\n' "\$@" > "$SANDBOX/$h-argv.txt"
printf '%s\n' "\${GH_TOKEN:-<unset>}" "\${GITHUB_TOKEN:-<unset>}" "\${GH_TOKEN_FILE:-<unset>}" > "$SANDBOX/$h-token.txt"
cat .git/commondir > "$SANDBOX/$h-commondir.txt" 2>/dev/null || rm -f "$SANDBOX/$h-commondir.txt"
[ -z "\${STUB_STARTED:-}" ] || echo > "\$STUB_STARTED"
[ -z "\${STUB_BLOCK:-}" ] || cat "\$STUB_BLOCK" >/dev/null
cat >/dev/null
echo '{"result":"ok","session_id":"s-1"}'
EOF
    chmod +x "$SANDBOX/bin/$h"
  done
  # What claude's sandbox needs on PATH (SANDBOX_CLAUDE_NEEDS); stubs, so the suite does not need them installed.
  for b in bwrap socat; do printf '#!/bin/sh\n' > "$SANDBOX/bin/$b"; chmod +x "$SANDBOX/bin/$b"; done
}

lane() { run "$RUN" --role build --data-class public "$@"; }
# settings -> the JSON claude got after --settings
settings() { awk 'f { print; exit } $0 == "--settings" { f = 1 }' "$SANDBOX/claude-argv.txt"; }

@test "a lane with no SANDBOX_PROFILE runs as before: no --settings, and --explain says it is unsandboxed (control)" {
  lane -p x
  assert_success
  run grep -cx -- '--settings' "$SANDBOX/claude-argv.txt"
  assert_output 0
  lane --explain
  assert_output --partial 'sandbox:     (none - this lane runs unsandboxed)'
}

@test "a runner drops the tools every automated start drops (CLAUDE_AUTO_DROP_TOOLS) beside the role's own denials; unset, the fleet's default list; empty, none (control)" {
  denied() { awk 'f { print; exit } $0 == "--disallowedTools" { f = 1 }' "$SANDBOX/claude-argv.txt"; }
  CLAUDE_AUTO_DROP_TOOLS=Workflow,ScheduleWakeup lane -p x
  assert_success
  run denied
  assert_output --regexp '(^|,)Workflow,ScheduleWakeup$'
  unset CLAUDE_AUTO_DROP_TOOLS
  lane -p x
  run denied
  assert_output --regexp '(^|,)Workflow,ScheduleWakeup,Artifact$'
  CLAUDE_AUTO_DROP_TOOLS='' lane -p x
  run grep -c Workflow "$SANDBOX/claude-argv.txt"
  assert_output 0
}

@test "a sandboxed claude lane gets the profile with every hard gate forced on, whatever the profile says" {
  SANDBOX_PROFILE=lane lane -p x
  assert_success
  run jq -c '[.sandbox.enabled, .sandbox.failIfUnavailable, .sandbox.allowUnsandboxedCommands, .sandbox.network.strictAllowlist, .sandbox.network.allowedDomains]' <<<"$(settings)"
  assert_output '[true,true,false,true,["github.com"]]'
  SANDBOX_PROFILE=lane lane --explain
  assert_line "sandbox:     lane  ($HOME/.config/agentctl/sandbox/lane.json)"
}

@test "each denyRead path is also a Read() and Edit() deny rule, an absolute one with the // prefix, beside the profile's own denies" {
  SANDBOX_PROFILE=lane lane -p x
  run jq -r '.permissions.deny[]' <<<"$(settings)"
  assert_line 'Bash(rm -rf /)'
  assert_line 'Read(~/.ssh)'
  assert_line 'Read(~/.ssh/**)'
  assert_line 'Read(//etc/fake-cred)'
  assert_line 'Read(//etc/fake-cred/**)'
  assert_line 'Edit(~/.ssh/**)'
  assert_line 'Edit(//etc/fake-cred)'
}

# masked_profile -- a profile that hides all of home and gives two paths back.
masked_profile() {
  printf '%s\n' '{"sandbox": {"filesystem": {"denyRead": ["~/", "/etc/fake-cred"], "allowRead": ["~/notes", "~/bin/tool"], "allowWrite": ["~/state"]}}}' \
    > "$HOME/.config/agentctl/sandbox/masked.json"
}

@test "a denyRead path that holds the cwd or a kept path is no deny rule: the lane reads by allow-list, and only the rest stays a rule" {
  masked_profile
  mkdir -p "$HOME/inbox" "$HOME/notes"
  cd "$HOME/inbox"
  SANDBOX_PROFILE=masked lane -p x
  assert_success
  run jq -c '[.sandbox.filesystem.denyRead, .sandbox.filesystem.allowRead, .permissions.blockReadsOutsideWorkingDirectories]' <<<"$(settings)"
  assert_output "[[\"~/\",\"/etc/fake-cred\"],[\"$(pwd -P)\",\"~/state\",\"~/notes\",\"~/bin/tool\"],true]"
  # claude refuses a command naming a path outside the working directories, so a re-allowed
  # directory is one, denied for writing; a re-allowed file is not.
  run jq -c '[.permissions.additionalDirectories, .sandbox.filesystem.denyWrite]' <<<"$(settings)"
  assert_output "[[\"$HOME/state\",\"$HOME/notes\"],[\"$HOME/notes\"]]"
  run jq -r '.permissions.deny[]' <<<"$(settings)"
  assert_line 'Read(//etc/fake-cred/**)'
  assert_line "Edit(/$HOME/notes/**)"
  refute_line --partial 'Read(~'
  refute_line "Read(/$HOME/notes/**)"
  # A profile that hides no path the lane keeps has no read block and no allowRead (control).
  SANDBOX_PROFILE=lane lane -p x
  run jq -c '[.sandbox.filesystem.allowRead, .permissions.blockReadsOutsideWorkingDirectories]' <<<"$(settings)"
  assert_output '[null,null]'
}

@test "a profile that hides /tmp gives the lane a temp dir in its cwd, since the sandbox's proxy sockets live in the temp dir; one that leaves /tmp does not (control)" {
  printf '{"sandbox": {"filesystem": {"denyRead": ["/tmp/"]}}}\n' > "$HOME/.config/agentctl/sandbox/notmp.json"
  mkdir -p "$HOME/inbox"
  cd "$HOME/inbox"
  SANDBOX_PROFILE=notmp lane -p x
  assert_success
  run jq -c '[.env.TMPDIR, .env.CLAUDE_CODE_TMPDIR]' <<<"$(settings)"
  assert_output "[\"$(pwd -P)/.tmp\",\"$(pwd -P)/.tmp\"]"
  [ -d .tmp ] || fail "the temp dir was not made"
  # It never shows in a checkout.
  git init -q .
  run git status --porcelain
  assert_output ''
  SANDBOX_PROFILE=lane lane -p x
  run jq -c '.env' <<<"$(settings)"
  assert_output null
}

@test "a profile that hides the cwd's parent refuses a linked worktree (78), where claude would open the shared git dir; a plain dir runs (control)" {
  masked_profile
  git init -q "$HOME/repo"
  git -C "$HOME/repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  git -C "$HOME/repo" worktree add -q "$HOME/wt" -b lane
  cd "$HOME/wt"
  SANDBOX_PROFILE=masked lane -p x
  assert_failure 78
  assert_output --partial 'from a linked worktree'
  [ ! -e "$SANDBOX/claude-argv.txt" ] || fail "claude ran"
  mkdir -p "$HOME/inbox"
  cd "$HOME/inbox"
  SANDBOX_PROFILE=masked lane -p x
  assert_success
}

@test "a sandboxed claude lane leaves the user settings out and keeps their hooks, on/off env and denies, never what they grant or another env value" {
  mkdir -p "$HOME/.claude" "$SANDBOX/claude-home"
  printf '%s\n' '{"hooks": {"Stop": []}, "env": {"K": "1", "TOKEN": "v"}, "permissions": {"allow": ["Edit(//**)"], "deny": ["Bash(halt)"], "additionalDirectories": ["/mnt/x"], "defaultMode": "plan"}, "sandbox": {"filesystem": {"allowWrite": ["/"]}}}' \
    > "$HOME/.claude/settings.json"
  # The caller's own config dir is another account's: not read.
  printf '{"hooks": {"Other": []}}\n' > "$SANDBOX/claude-home/settings.json"
  export CLAUDE_CONFIG_DIR="$SANDBOX/claude-home"
  mkdir -p "$HOME/inbox"
  cd "$HOME/inbox"   # no repo, so no git paths beside the profile's
  SANDBOX_PROFILE=lane lane -p x
  assert_success
  run awk 'f { print; exit } $0 == "--setting-sources" { f = 1 }' "$SANDBOX/claude-argv.txt"
  assert_output 'project,local'
  run jq -c '[.hooks, .env, .permissions.allow, .permissions.defaultMode, .permissions.additionalDirectories, .sandbox.filesystem.allowWrite]' <<<"$(settings)"
  assert_output "[{\"Stop\":[]},{\"K\":\"1\"},null,null,[\"$HOME/.agent\"],[\"~/.agent\"]]"
  run jq -r '.permissions.deny[]' <<<"$(settings)"
  assert_line 'Bash(halt)'
  assert_line 'Bash(rm -rf /)'
  # Unsandboxed, the user settings load as they are.
  lane -p x
  run grep -c -- '--setting-sources' "$SANDBOX/claude-argv.txt"
  assert_output 0
}

@test "run from a worktree, the lane may write its own git dir and the common dir's objects, refs, logs and lfs, so git commit works, and no other git dir, not even one added later" {
  git init -q "$SANDBOX/repo"
  git -C "$SANDBOX/repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  git -C "$SANDBOX/repo" worktree add -q "$SANDBOX/wt" -b lane
  git -C "$SANDBOX/repo" worktree add -q "$SANDBOX/other" -b other
  cd "$SANDBOX/wt"
  SANDBOX_PROFILE=lane lane -p x
  assert_success
  common="$(cd "$SANDBOX/repo/.git" && pwd -P)"
  # Not the common dir whole: its worktrees/ stays read-only, so a worktree another lane adds after
  # this one starts lands outside every writable path.
  run jq -r '.sandbox.filesystem.allowWrite[]' <<<"$(settings)"
  assert_output "$(printf '%s\n' '~/.agent' "$common/worktrees/wt" "$common/objects" "$common/refs" "$common/logs" "$common/lfs")"
  # What points git at another git dir or runs code: the common dir's (outside that set, denied in case
  # a profile reaches them) and, inside it, the lane's own; its index, HEAD and logs are not on the list.
  run jq -r '.sandbox.filesystem.denyWrite[]' <<<"$(settings)"
  assert_output "$(printf '%s\n' "$common/hooks" "$common/config" "$common/config.worktree" "$common/info" \
    "$common/worktrees/wt/config.worktree" "$common/worktrees/wt/hooks" \
    "$common/worktrees/wt/commondir" "$(pwd -P)/.git")"
  run jq -r '.permissions.deny[]' <<<"$(settings)"
  assert_line "Edit(/$common/hooks/**)"
  assert_line "Edit(/$common/worktrees/wt/config.worktree)"
  assert_line "Edit(/$common/worktrees/wt/commondir)"
  assert_line "Edit(/$(pwd -P)/.git)"
  refute_line "Edit(/$common/worktrees/wt/**)"
}

# lane_to_end <args...> -- a lane run that returns once the watcher of `sandbox hold` is gone too. The watcher
# inherits fd 9, a pipe whose reader sees EOF only when every holder has exited, so the wait is that
# event, never a timer.
lane_to_end() { SANDBOX_PROFILE=lane "$RUN" --role build --data-class public "$@" 9>&1 >/dev/null 2>&1 | cat; }

@test "run from a plain clone, the git dir is the common dir: writable, minus its code paths, worktrees/ whole and commondir; worktrees/ is made first when missing, commondir never by the settings" {
  git init -q "$SANDBOX/repo"
  git -C "$SANDBOX/repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  cd "$SANDBOX/repo"
  common="$(cd "$SANDBOX/repo/.git" && pwd -P)"
  [ ! -e "$common/worktrees" ]
  [ ! -e "$common/commondir" ]
  # --explain builds the settings and runs nothing, so it holds nothing: no commondir appears.
  SANDBOX_PROFILE=lane lane --explain
  assert_success
  [ ! -e "$common/commondir" ]
  SANDBOX_PROFILE=lane lane -p x
  assert_success
  # A missing deny path is an empty placeholder to srt: at worktrees/ it would break a git worktree
  # add outside.
  [ -d "$common/worktrees" ]
  run jq -r '.sandbox.filesystem.allowWrite[]' <<<"$(settings)"
  assert_output "$(printf '%s\n' '~/.agent' "$common")"
  run jq -r '.sandbox.filesystem.denyWrite[]' <<<"$(settings)"
  assert_output "$(printf '%s\n' "$common/hooks" "$common/config" "$common/config.worktree" "$common/info" "$common/worktrees" "$common/commondir")"
  run jq -r '.permissions.deny[]' <<<"$(settings)"
  assert_line "Edit(/$common/commondir)"
}

@test "a sandboxed claude lane in a plain clone runs with commondir holding . and leaves none behind, so git honours core.bare there again (ar-8869)" {
  git init -q "$SANDBOX/repo"
  cd "$SANDBOX/repo"
  common="$(cd .git && pwd -P)"
  git config core.bare true
  lane_to_end -p x
  # During the lane: `.`, which git resolves to the git dir itself, so srt's deny has a file to hold
  # and no empty placeholder for git to die on.
  run cat "$SANDBOX/claude-commondir.txt"
  assert_output .
  [ ! -e "$common/commondir" ] || fail "the lane left $common/commondir behind"
  run git rev-parse --is-bare-repository
  assert_output true
  # Unsandboxed, nothing is held or made.
  lane -p x
  [ ! -e "$SANDBOX/claude-commondir.txt" ]
}

@test "a plain clone's commondir stays while another lane there still runs, and goes with the last one" {
  git init -q "$SANDBOX/repo"
  cd "$SANDBOX/repo"
  common="$(cd .git && pwd -P)"
  mkfifo "$SANDBOX/started" "$SANDBOX/go"
  # The first lane runs until the test writes to the fifo; the pipe reaches EOF once its watcher is gone.
  ( STUB_STARTED="$SANDBOX/started" STUB_BLOCK="$SANDBOX/go" lane_to_end -p x ) &
  first=$!
  read -r < "$SANDBOX/started"
  # A second lane comes and goes while the first runs: its watcher waits on the first, so the file stays.
  SANDBOX_PROFILE=lane lane -p x
  assert_success
  run cat "$common/commondir"
  assert_output .
  echo > "$SANDBOX/go"
  wait "$first"
  [ ! -e "$common/commondir" ] || fail "the last lane out left $common/commondir behind"
}

@test "a plain clone's commondir that is already there and not the hold's is kept, never rewritten or removed, and still denied" {
  git init -q "$SANDBOX/repo"
  cd "$SANDBOX/repo"
  common="$(cd .git && pwd -P)"
  printf '%s\n' "$common" > "$common/commondir"
  lane_to_end -p x
  run cat "$common/commondir"
  assert_output "$common"
  run jq -r '.sandbox.filesystem.denyWrite[]' <<<"$(settings)"
  assert_line "$common/commondir"
}

@test "a profile's own denyWrite paths are Edit() denies too, so Edit and Write cannot reach what Bash cannot" {
  printf '{"sandbox": {"filesystem": {"allowWrite": ["~/proj"], "denyWrite": ["~/proj/.github", "/srv/locked"]}}}\n' > "$HOME/.config/agentctl/sandbox/dw.json"
  mkdir -p "$SANDBOX/lane-cwd" && cd "$SANDBOX/lane-cwd"   # not a repo, and not $HOME or above it
  SANDBOX_PROFILE=dw lane -p x
  assert_success
  run jq -r '.permissions.deny[]' <<<"$(settings)"
  assert_line 'Edit(~/proj/.github/**)'
  assert_line 'Edit(//srv/locked)'
}

@test "claude older than the key that bounds Edit and Write refuses a sandboxed lane and never starts; unsandboxed is unaffected (negative control)" {
  FAKE_CLAUDE_VERSION=2.1.313 SANDBOX_PROFILE=lane lane -p x
  assert_failure 78
  assert_output --partial "Refusing to run unsandboxed"
  [ ! -e "$SANDBOX/claude-argv.txt" ] || ! grep -qx -- '-p' "$SANDBOX/claude-argv.txt"
  FAKE_CLAUDE_VERSION=2.1.313 lane -p x
  assert_success
}

@test "claude refuses a lane sandbox when a tool its sandbox needs is missing, and the refusal names it" {
  AGENTCTL_NAME=probe SANDBOX_CLAUDE_NEEDS="bwrap no-such-socat" SANDBOX_PROFILE=lane lane -p x
  assert_failure 78
  assert_output --partial "no-such-socat is not installed"
  [ ! -e "$SANDBOX/claude-argv.txt" ] || ! grep -qx -- '-p' "$SANDBOX/claude-argv.txt"
  run jq -r '.why' "$HOME/.local/state/agentctl/sandbox-refusals.jsonl"
  assert_output --partial "no-such-socat is not installed"
  SANDBOX_CLAUDE_NEEDS="bwrap no-such-socat" lane -p x
  assert_success
}

@test "the in-process Edit and Write tools are bounded to the writable set: blockWritesOutsideWorkingDirectories on, additionalDirectories is allowWrite with ~/ expanded, whatever the profile says" {
  git init -q "$SANDBOX/repo"
  git -C "$SANDBOX/repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  git -C "$SANDBOX/repo" worktree add -q "$SANDBOX/wt" -b lane
  cd "$SANDBOX/wt"
  jq '.permissions.blockWritesOutsideWorkingDirectories = false | .permissions.additionalDirectories = ["/srv/extra"]' \
    "$HOME/.config/agentctl/sandbox/lane.json" > "$HOME/.config/agentctl/sandbox/loose.json"
  SANDBOX_PROFILE=loose lane -p x
  assert_success
  common="$(cd "$SANDBOX/repo/.git" && pwd -P)"
  run jq -c '[.permissions.blockWritesOutsideWorkingDirectories, .permissions.additionalDirectories]' <<<"$(settings)"
  assert_output "[true,[\"$HOME/.agent\",\"$common/worktrees/wt\",\"$common/objects\",\"$common/refs\",\"$common/logs\",\"$common/lfs\"]]"
}

@test "outside a repo the writable set is just allowWrite, and a profile with no allowWrite adds no directories" {
  mkdir -p "$SANDBOX/lane-cwd" && cd "$SANDBOX/lane-cwd"   # not a repo, and not $HOME or above it
  printf '{"sandbox": {"network": {"allowedDomains": ["github.com"]}}}\n' > "$HOME/.config/agentctl/sandbox/bare.json"
  SANDBOX_PROFILE=bare lane -p x
  assert_success
  run jq -c '[.permissions.blockWritesOutsideWorkingDirectories, .permissions.additionalDirectories]' <<<"$(settings)"
  assert_output '[true,[]]'
}

@test "a named profile that is missing refuses the run, and claude never starts (negative control)" {
  SANDBOX_PROFILE=nope lane -p x
  assert_failure 78
  assert_output --partial 'Refusing to run unsandboxed'
  [ ! -e "$SANDBOX/claude-argv.txt" ] || fail "claude ran without the sandbox it asked for"
}

@test "a profile name with a path in it is refused" {
  SANDBOX_PROFILE=../lane lane -p x
  assert_failure 78
  assert_output --partial 'is not a profile name'
}

@test "a profile the flag builder could not read right is refused: a list that is not an array, a relative path" {
  printf '{"sandbox": {"filesystem": {"allowWrite": "~/.agent"}}}\n' > "$HOME/.config/agentctl/sandbox/bad.json"
  SANDBOX_PROFILE=bad lane -p x
  assert_failure 78
  assert_output --partial 'not a valid profile'
  printf '{"sandbox": {"filesystem": {"denyRead": [".ssh"]}}}\n' > "$HOME/.config/agentctl/sandbox/bad.json"
  SANDBOX_PROFILE=bad lane -p x
  assert_failure 78
  [ ! -e "$SANDBOX/claude-argv.txt" ] || fail "claude ran on a profile it could not hold"
}

@test "a harness with no harness_sandbox refuses a sandboxed lane instead of running it open" {
  mkdir -p "$HOME/.config/agentctl/routes"
  printf 'ROUTE_DESC=fixture\nROUTE_TRANSPORT=openai-compatible\nROUTE_BASE_URL="http://origin.test/v1"\nROUTE_MODEL_RAW="fast (fixture)"\nROUTE_KEY_SOURCE=none\nROUTE_PAYER=none\nROUTE_PERSONAL_SAFE=yes\nROUTE_WORK_SAFE=yes\nROUTE_FALLBACK_SAFE=yes\nROUTE_VERIFY_MODEL=x\nROUTE_VERIFY_API_BASE=http://origin.test\nROUTE_HARNESSES=raw\n' \
    > "$HOME/.config/agentctl/routes/origin.route"
  run "$RUN" --role build --data-class public --harness raw --route origin -- touch "$SANDBOX/raw-ran"
  assert_success
  [ -e "$SANDBOX/raw-ran" ] || fail "control: the raw harness did not run its command"
  rm "$SANDBOX/raw-ran"
  SANDBOX_PROFILE=lane run "$RUN" --role build --data-class public --harness raw --route origin -- touch "$SANDBOX/raw-ran"
  assert_failure 78
  assert_output --partial "cannot enforce lane sandbox 'lane'"
  [ ! -e "$SANDBOX/raw-ran" ] || fail "the raw harness ran its command open"
}

@test "a sandboxed lane drops an ambient GitHub token; an unsandboxed one keeps it (control)" {
  GH_TOKEN=broad GITHUB_TOKEN=broad SANDBOX_PROFILE=lane lane -p x
  assert_success
  assert_equal "$(cat "$SANDBOX/claude-token.txt")" $'<unset>\n<unset>\n<unset>'
  GH_TOKEN=broad lane -p x
  assert_equal "$(head -1 "$SANDBOX/claude-token.txt")" broad
}

@test "GH_TOKEN_FILE hands the lane its own token, and an unreadable one refuses the run" {
  printf 'scoped-token\n' > "$SANDBOX/token"
  GH_TOKEN=broad GH_TOKEN_FILE="$SANDBOX/token" SANDBOX_PROFILE=lane lane -p x
  assert_success
  assert_equal "$(head -1 "$SANDBOX/claude-token.txt")" scoped-token
  assert_equal "$(sed -n 3p "$SANDBOX/claude-token.txt")" '<unset>'
  GH_TOKEN_FILE="$SANDBOX/missing" lane -p x
  assert_failure 78
  assert_output --partial 'GH_TOKEN_FILE'
}

# A role file is sourced, so what it sets is a shell variable, not env.
@test "SANDBOX_PROFILE and GH_TOKEN_FILE set without export still sandbox the lane and hand it its token" {
  printf 'scoped-token\n' > "$SANDBOX/token"
  cp "$HOME/.config/agentctl/roles/build.role" "$HOME/.config/agentctl/roles/held.role"
  printf 'SANDBOX_PROFILE=lane\nGH_TOKEN_FILE=%q\n' "$SANDBOX/token" >> "$HOME/.config/agentctl/roles/held.role"
  GH_TOKEN=broad run "$RUN" --role held --data-class public -p x
  assert_success
  grep -qx -- '--settings' "$SANDBOX/claude-argv.txt" || fail "the lane started unsandboxed"
  assert_equal "$(head -1 "$SANDBOX/claude-token.txt")" scoped-token
  # The shell reads the token itself, so only the refusal shows the loader was handed the file.
  rm "$SANDBOX/claude-argv.txt"
  : > "$SANDBOX/token"
  run "$RUN" --role held --data-class public -p x
  assert_failure 78
  assert_output --partial 'GH_TOKEN_FILE'
  [ ! -e "$SANDBOX/claude-argv.txt" ] || fail "claude ran on an empty token file"
}

# codex_fs -> the filesystem entries of the permission profile codex got, one "<path>"="<mode>" per line
codex_fs() { grep -m1 '^permissions=' "$SANDBOX/codex-argv.txt" | grep -oE '"[^"]+"="(read|write)"'; }

@test "a sandboxed codex lane writes through a permission profile, never the bypass or --sandbox; unsandboxed keeps the bypass (control)" {
  git init -q "$SANDBOX/repo"
  cd "$SANDBOX/repo"
  git="$(pwd -P)/.git"
  SANDBOX_PROFILE=writes lane --harness codex -p x
  assert_success
  run cat "$SANDBOX/codex-argv.txt"
  assert_line 'default_permissions="agentctl-lane"'
  assert_line --partial 'permissions={"agentctl-lane"={extends=":workspace", network={enabled=false}, filesystem={'
  refute_line -- '--sandbox'
  refute_line --partial 'writable_roots'
  refute_line -- '--dangerously-bypass-approvals-and-sandbox'
  # A plain clone: its git dir writable, minus what runs code or points git elsewhere.
  run codex_fs
  assert_line "\"$HOME/.agent\"=\"write\""
  assert_line "\"$git\"=\"write\""
  for p in hooks config config.worktree info worktrees commondir; do assert_line "\"$git/$p\"=\"read\""; done
  lane --harness codex -p x
  run cat "$SANDBOX/codex-argv.txt"
  assert_line -- '--dangerously-bypass-approvals-and-sandbox'
}

@test "a sandboxed codex lane in a worktree cannot write the common dir's hooks or config, its own git dir's pointers, or a denyWrite path" {
  git init -q "$SANDBOX/repo"
  git -C "$SANDBOX/repo" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  git -C "$SANDBOX/repo" worktree add -q "$SANDBOX/wt" -b wt
  printf '{"sandbox": {"filesystem": {"allowWrite": ["~/.agent"], "denyWrite": ["~/.agent/locked"]}}}\n' > "$HOME/.config/agentctl/sandbox/deny.json"
  cd "$SANDBOX/wt"
  common="$(cd "$SANDBOX/repo/.git" && pwd -P)"; own="$common/worktrees/wt"
  SANDBOX_PROFILE=deny lane --harness codex -p x
  assert_success
  run codex_fs
  for p in "$own" "$common/objects" "$common/refs" "$common/logs" "$common/lfs" "$HOME/.agent"; do assert_line "\"$p\"=\"write\""; done
  for p in "$common/hooks" "$common/config" "$common/config.worktree" "$common/info" "$own/hooks" "$own/config.worktree" "$own/commondir" "$(pwd -P)/.git" "$HOME/.agent/locked"; do
    assert_line "\"$p\"=\"read\""
  done
  refute_line "\"$common\"=\"write\""
}

@test "a codex lane whose profile's allowWrite names a git path that runs code still gets it read-only, trailing slash or not: the deny wins" {
  git init -q "$SANDBOX/repo"
  cd "$SANDBOX/repo"
  git="$(pwd -P)/.git"
  printf '{"sandbox": {"filesystem": {"allowWrite": ["%s"]}}}\n' "$git/hooks/" > "$HOME/.config/agentctl/sandbox/reach.json"
  SANDBOX_PROFILE=reach lane --harness codex -p x
  assert_success
  run codex_fs
  assert_line "\"$git/hooks\"=\"read\""
  refute_line "\"$git/hooks\"=\"write\""
  refute_line "\"$git/hooks/\"=\"write\""
}

@test "a codex older than SANDBOX_CODEX_MIN refuses a sandboxed writing lane, which it would run on its config's sandbox; a read-only role still runs (control)" {
  FAKE_CODEX_VERSION=0.167.9 SANDBOX_PROFILE=writes lane --harness codex -p x
  assert_failure 78
  assert_output --partial 'codex is older than 0.168.0'
  [ ! -e "$SANDBOX/codex-argv.txt" ] || fail "an old codex ran a sandboxed lane"
  sed 's/^ROLE_WRITE=yes/ROLE_WRITE=no/' "$HOME/.config/agentctl/roles/build.role" > "$HOME/.config/agentctl/roles/read.role"
  FAKE_CODEX_VERSION=0.167.9 SANDBOX_PROFILE=writes run "$RUN" --role read --data-class public --harness codex -p x
  assert_success
  run cat "$SANDBOX/codex-argv.txt"
  assert_line 'read-only'
}

@test "codex refuses a profile that hides paths or lists hosts, which it cannot enforce" {
  SANDBOX_PROFILE=lane lane --harness codex -p x
  assert_failure 78
  assert_output --partial 'codex has no read denial'
  [ ! -e "$SANDBOX/codex-argv.txt" ] || fail "codex ran with less isolation than its profile names"
}

@test "a recorded call names its lane sandbox in calls.jsonl" {
  AGENTCTL_NAME=probe SANDBOX_PROFILE=lane lane -p x
  assert_success
  run jq -r 'select(.agent == "probe") | .sandbox' "$HOME/.local/state/agentctl/calls.jsonl"
  assert_output lane
}

@test "a sandboxed lane started from \$HOME or above it refuses, since the cwd is writable; from its own directory it runs (control)" {
  mkdir -p "$HOME/.local/state/agentctl/probe"
  cd "$HOME/.local/state/agentctl/probe"
  SANDBOX_PROFILE=lane lane -p x
  assert_success
  rm "$SANDBOX/claude-argv.txt"
  for d in "$HOME" "$HOME/" /; do
    cd "$d"
    SANDBOX_PROFILE=lane lane -p x
    assert_failure 78
    assert_output --partial 'which holds all of $HOME'
    [ ! -e "$SANDBOX/claude-argv.txt" ] || fail "claude ran from $d with all of \$HOME writable"
  done
  cd "$HOME"
  lane -p x
  assert_success   # an unsandboxed lane has no write bound to lose
}

@test "a refused sandboxed call leaves a line in sandbox-refusals.jsonl and none in calls.jsonl; a hand run leaves none" {
  refusals="$HOME/.local/state/agentctl/sandbox-refusals.jsonl"
  calls="$HOME/.local/state/agentctl/calls.jsonl"
  SANDBOX_PROFILE=nope lane -p x
  assert_failure 78
  [ ! -s "$refusals" ] || fail "a hand run (no AGENTCTL_NAME) wrote a refusal line"
  AGENTCTL_NAME=probe SANDBOX_PROFILE=nope lane -p x
  assert_failure 78
  run jq -c '[.agent, .sandbox, (.why | test("not readable"))]' "$refusals"
  assert_output '["probe","nope",true]'
  mkdir -p "$HOME/.config/agentctl/routes"
  printf 'ROUTE_DESC=fixture\nROUTE_TRANSPORT=openai-compatible\nROUTE_BASE_URL="http://origin.test/v1"\nROUTE_MODEL_RAW="fast (fixture)"\nROUTE_KEY_SOURCE=none\nROUTE_PAYER=none\nROUTE_PERSONAL_SAFE=yes\nROUTE_WORK_SAFE=yes\nROUTE_FALLBACK_SAFE=yes\nROUTE_VERIFY_MODEL=x\nROUTE_VERIFY_API_BASE=http://origin.test\nROUTE_HARNESSES=raw\n' \
    > "$HOME/.config/agentctl/routes/origin.route"
  AGENTCTL_NAME=probe SANDBOX_PROFILE=lane run "$RUN" --role build --data-class public --harness raw --route origin -- true
  assert_failure 78
  assert_output --partial "cannot enforce lane sandbox 'lane'"
  run jq -c '[.harness, (.why | test("cannot enforce"))]' "$refusals"
  assert_line --index 1 '["raw",true]'
  [ ! -s "$calls" ] || fail "a refusal wrote a calls.jsonl line, which every reader counts as a call"
}

@test "srt: the cleared env keeps its allowlist alone, drops the master key, and an unset one reads empty under set -u" {
  printf 'unset LC_ALL; export LITELLM_MASTER_KEY=sk-master GH_TOKEN=gh-x\n%s env\n' "$("$CORE" sandbox env-clear)" > "$SANDBOX/line.sh"
  run bash -u "$SANDBOX/line.sh"
  assert_success
  refute_output --partial 'LITELLM_MASTER_KEY'
  refute_output --partial 'GH_TOKEN'
  assert_output --partial 'LC_ALL='
  refute_output --partial 'TZ='
  assert_output --partial "HOME=$HOME"
  assert_output --partial "PATH=$PATH"
}

@test "srt: a missing tool it needs is the refusal, and its own package is readable inside so its seccomp helper runs" {
  profile="$HOME/.config/agentctl/sandbox/lane.json"
  settings_of() { "$CORE" sandbox srt-settings "$profile" "$@"; }
  cd "$SANDBOX"   # outside any repo, so no git common dir joins the lists
  # An empty PATH, so a host with srt installed still sees it missing.
  run env PATH= SANDBOX_SRT_NEEDS=srt "$CORE" sandbox srt-settings "$profile"
  assert_failure 1
  assert_output 'srt is not on PATH'
  # An npm install: the bin is a link to <package>/dist/cli.js. Not under $SANDBOX/lib, a link into the repo.
  mkdir -p "$SANDBOX/npm/srt/dist"
  printf '#!/bin/sh\n' > "$SANDBOX/npm/srt/dist/cli.js"; chmod +x "$SANDBOX/npm/srt/dist/cli.js"
  ln -s "$SANDBOX/npm/srt/dist/cli.js" "$SANDBOX/bin/srt"
  export SANDBOX_SRT_NEEDS=srt
  run settings_of --ro /etc/x --rw /var/y
  assert_success
  assert_equal "$(jq -c '.filesystem.allowRead' <<<"$output")" "[\".\",\"/etc/x\",\"/var/y\",\"~/.agent\",\"$SANDBOX/npm/srt\"]"
  assert_equal "$(jq -c '[.filesystem.allowWrite, .network.strictAllowlist]' <<<"$output")" '[[".","/var/y","~/.agent"],true]'
  run settings_of --bogus x
  assert_failure 64
  # The profile's allowRead is readable; in a repo, its git common dir is readable and never writable.
  jq '.sandbox.filesystem.allowRead = ["/opt/vendor"]' "$profile" > "$SANDBOX/p.json"; profile="$SANDBOX/p.json"
  git init -q "$SANDBOX/r" && cd "$SANDBOX/r"
  run settings_of
  assert_equal "$(jq -c '.filesystem.allowRead' <<<"$output")" "[\".\",\"$SANDBOX/r/.git\",\"/opt/vendor\",\"~/.agent\",\"$SANDBOX/npm/srt\"]"
  # A plain clone's git dir sits in the writable cwd, so it is denied whole.
  assert_equal "$(jq -c '[.filesystem.allowWrite, .filesystem.denyWrite]' <<<"$output")" "[[\".\",\"~/.agent\"],[\"$(pwd -P)/.git\"]]"
  # From a linked worktree its .git file, in the writable cwd, is denied: it points git at a git dir.
  git -C "$SANDBOX/r" -c user.name=t -c user.email=t@t commit -q --allow-empty -m init
  git -C "$SANDBOX/r" worktree add -q "$SANDBOX/rw" -b lane && cd "$SANDBOX/rw"
  run settings_of
  assert_equal "$(jq -c '.filesystem.denyWrite' <<<"$output")" "[\"$(pwd -P)/.git\"]"
  # A relative path is no profile.
  jq '.sandbox.filesystem.allowRead = ["rel/path"]' "$profile" > "$SANDBOX/bad.json"; profile="$SANDBOX/bad.json"
  run settings_of
  assert_failure 1
  assert_output "$profile is not a valid sandbox profile"
}
