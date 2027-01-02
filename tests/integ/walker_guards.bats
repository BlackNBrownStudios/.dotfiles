#!/usr/bin/env bats
# walker-guards.py: the Bash guards (forge, checkout, release, scratch-rm, empty-var, gh-login, host-power, remote-build, unity-batch, privileged-init, ansible-play,
# shared-state, block-pip, block-poll, python-write-guard, skip) run in one process, each still refusing what it refused as its own hook. Each guard's
# own cases are in its <name>_guard.bats; this checks the dispatch. The repos, the gh dir and the
# cache are fixtures under the test dir; the other session is a real process holding a fixture id,
# killed in teardown.

ME=0b7e5a00-0000-4000-8000-00000000aaaa

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$BATS_TEST_DIRNAME/../.."
  HOOKS="$ROOT/.claude/hooks"
  T="$BATS_TEST_TMPDIR"
  g() { git -c user.name=t -c user.email=t@t "$@" >/dev/null 2>&1; }
  g init -b main "$T/dots"
  g -C "$T/dots" commit --allow-empty -m init
  g init -b main "$T/game"
  g -C "$T/game" commit --allow-empty -m init
  export DOTFILES="$T/dots" DOTFILES_PRIVATE="$T/absent"
  export PROJECT_MAP_FILE="$T/map.json"
  printf '{"paths": {"%s": "game"}}' "$T/game" >"$PROJECT_MAP_FILE"
  export HOME="$T/home" XDG_CACHE_HOME="$T/cache"
  unset XDG_CONFIG_HOME GH_CONFIG_DIR
  mkdir -p "$HOME/.config/gh"
  echo 'github.com:' > "$HOME/.config/gh/hosts.yml"
  OTHER=0b7e5a00-0000-4000-8000-$(printf '%012x' "$BASHPID")
  mkdir -p "$XDG_CACHE_HOME/tool/$OTHER"
  # bash starts with the id in its environ, so the fifo read returning means the guard can see it.
  mkfifo "$T/ready"
  CLAUDE_CODE_SESSION_ID=$OTHER bash -c 'echo up > "$1"; exec sleep 100000' _ "$T/ready" 3>&- &
  LIVE=$!
  read -r _ < "$T/ready"
}

# KILL: a job of the parallel runner can inherit TERM as ignored.
teardown() { { kill -KILL "$LIVE"; wait "$LIVE"; } 2>/dev/null || true; }

at() { jq -nc --arg c "$2" --arg d "$1" --arg s "$ME" '{tool_name:"Bash", session_id:$s, cwd:$d, tool_input:{command:$c}}' | python3 "${WALKER:-$HOOKS/walker-guards.py}"; }

denied_by() { assert_success; assert_output --partial '"deny"'; assert_output --partial "$1:"; }

@test "Claude's settings.json and Codex's hooks.json run the one process on every Bash call, fail-open, and none of the guards" {
  run jq -r '.hooks.PreToolUse[] | select(.matcher == "Bash") | .hooks[].command | select(test("walker-guards|(forge|checkout|release|scratch-rm|gh-login|host-power|remote-build|shared-state|python-write|skip)-guard|block-p(ip|oll)"))' "$ROOT/.claude/fleet/settings.json"
  assert_output 'python3 ~/.claude/hooks/walker-guards.py || true'
  run jq -r '.hooks.PreToolUse[] | select(.matcher == "Bash") | .hooks[].command | select(test("walker-guards|(forge|checkout|release|scratch-rm|gh-login|host-power|remote-build|shared-state|python-write|skip)-guard|block-p(ip|oll)"))' "$ROOT/.config/codex/hooks.json"
  assert_output 'python3 $HOME/.claude/hooks/walker-guards.py || true'
}

@test "each of the guards still denies through the one process" {
  run at "$T/game" 'gh pr merge 12 --squash'
  denied_by forge-guard
  run at "$T/dots" 'git checkout -b feat/x'
  denied_by checkout-guard
  run at "$T/game" 'git tag v0.5.5'
  denied_by release-guard
  run at /tmp "rm -rf $XDG_CACHE_HOME/tool"
  denied_by scratch-rm-guard
  assert_output --partial "$OTHER"
  run at /tmp 'cp -r "$NO_SUCH_VAR"/. /tmp/x'
  denied_by empty-var-guard
  run at /tmp 'gh auth logout'
  denied_by gh-login-guard
  # Not $T/game: a repo under the test dir is scratch, where shared-state passes git stash (ar-11899).
  run at /srv/walker-guards-fake 'git stash pop'
  denied_by shared-state-guard
  run at /tmp 'ssh h sudo reboot'
  denied_by host-power-guard
  mkdir -p "$T/bin"
  printf '#!/bin/sh\necho %s\n' "'{\"name\":\"w1\",\"dest\":\"u@w1\"}'" >"$T/bin/agent-core"
  chmod +x "$T/bin/agent-core"
  PATH="$T/bin:$PATH" run at /tmp 'ssh w1 cargo test'
  denied_by remote-build-guard
  HOOK_HOSTNAME=cachyos-x8664-main run at /tmp 'Unity -batchmode'
  denied_by unity-batch-guard
  HOOK_HOSTNAME=cachyos-x8664-main run at /tmp 'docker run --privileged no-such-image /sbin/init'
  denied_by privileged-init-guard
  mkdir -p "$T/hc/ansible" && : >"$T/hc/ansible/play"
  run at "$T/hc" 'ansible-playbook site.yml'
  denied_by ansible-play-guard
  run at /tmp 'pip install x'
  denied_by block-pip
  run at /tmp 'until false; do sleep 5; done'
  denied_by block-poll
  run at /tmp "python3 -c 'open(\"/w/.env\", \"w\").write(\"x\")'"
  denied_by python-write-guard
}

# wrapped <denied|passes>: reads `guard<TAB>cwd<TAB>command` lines (\n is a line break in the command), asks that
# guard's decide, and prints each line that got the other answer. One process: the table is hundreds of commands.
wrapped() {
  mkdir -p "$T/bin" "$T/hc/ansible" && : >"$T/hc/ansible/play"
  printf '#!/bin/sh\necho %s\n' "'{\"name\":\"w1\",\"dest\":\"u@w1\"}'" >"$T/bin/agent-core"
  chmod +x "$T/bin/agent-core"
  PATH="$T/bin:$PATH" HOOK_HOSTNAME=cachyos-x8664-main python3 -B -c '
import sys
sys.path.insert(0, sys.argv[1])
import hooklib
forge, mods, n = hooklib.load("forge-guard"), {}, 0
for line in sys.stdin:
    guard, cwd, cmd = line.rstrip("\n").split("\t")
    cmd = cmd.replace("\\n", "\n")
    if guard not in mods:
        mods[guard] = forge if guard == "forge-guard" else hooklib.load(guard)
        mods[guard].FORGE = forge
    r = mods[guard].decide({"tool_name": "Bash", "session_id": sys.argv[3], "cwd": cwd, "tool_input": {"command": cmd}})
    n += 1
    if (guard + ":" in (r or "")) != (sys.argv[2] == "denied"):
        print("not %s: %s: %r" % (sys.argv[2], guard, cmd))
print("%d commands" % n)
' "$HOOKS" "$1" "$ME"
}

# Each guard's denied command: guard, cwd, command, and its form behind a program when that is another (a loop is no program).
guard_table() {
  local q="'"
  printf '%s\t%s\t%s\t%s\n' \
    forge-guard "$T/game" 'gh pr merge 12 --squash' '' \
    checkout-guard "$T/dots" 'git checkout -b feat/x' '' \
    release-guard "$T/game" 'git tag v0.5.5' '' \
    scratch-rm-guard /tmp "rm -rf $XDG_CACHE_HOME/tool" '' \
    empty-var-guard /tmp 'cp -r "$NO_SUCH_VAR"/. /tmp/x' '' \
    gh-login-guard /tmp 'gh auth logout' '' \
    host-power-guard /tmp 'ssh h sudo reboot' '' \
    remote-build-guard /tmp 'ssh w1 cargo test' '' \
    unity-batch-guard /tmp 'Unity -batchmode' '' \
    privileged-init-guard /tmp 'docker run --privileged debian /sbin/init' '' \
    ansible-play-guard "$T/hc" 'ansible-playbook site.yml' '' \
    shared-state-guard /srv/walker-guards-fake 'git stash pop' '' \
    block-pip /tmp 'pip install x' '' \
    block-poll /tmp 'until false; do sleep 5; done' "bash -c ${q}until false; do sleep 5; done${q}" \
    python-write-guard /tmp "python3 -c ${q}open(\"/w/.env\", \"w\").write(\"x\")${q}" '' \
    skip-guard /srv/walker-guards-fake 'git commit --no-verify -m x' ''
}

# The guards whose rule holds on another host too, with the command sent there.
remote_table() {
  printf '%s\t%s\t%s\t\n' \
    forge-guard /tmp 'gh pr merge 12 --squash' \
    release-guard /tmp 'git tag v0.5.5' \
    scratch-rm-guard /tmp 'rm -rf /usr' \
    empty-var-guard /tmp 'cp -r "$NO_SUCH_VAR"/. /tmp/x' \
    gh-login-guard /tmp 'gh auth logout' \
    host-power-guard /tmp 'sudo reboot' \
    remote-build-guard /tmp 'cargo test' \
    shared-state-guard /tmp 'git stash pop' \
    block-pip /tmp 'pip install x' \
    block-poll /tmp 'until false; do sleep 5; done' \
    skip-guard /tmp 'git commit --no-verify -m x'
}

# behind <wrapper>...: stdin is a table, stdout each of its commands behind each wrapper. {} is the command as
# typed, {p} its form behind a program, {q} the command as one quoted word.
behind() {
  python3 -c '
import shlex, sys
for row in sys.stdin:
    guard, cwd, cmd, program = row.rstrip("\n").split("\t")
    for w in sys.argv[1:]:
        print(guard, cwd, w.replace("{p}", program or cmd).replace("{q}", shlex.quote(cmd)).replace("{}", cmd), sep="\t")
' "$@"
}

@test "each guard's denied command is denied behind each wrapper, in code a shell is given and in a heredoc a shell reads (ar-13575)" {
  guard_table | behind '{}' 'env {p}' 'env -u A {p}' 'env -i B=1 {p}' 'B=1 command {p}' 'builtin {p}' 'nohup {p}' \
    'sudo -u root {p}' 'sudo -n -g wheel {p}' 'sudo --user root {p}' 'doas -u root {p}' 'pkexec --user root {p}' \
    'time -o /tmp/t {p}' '/usr/bin/time -f %e {p}' 'exec -a x {p}' 'nice -n 5 {p}' 'nice -5 {p}' 'ionice -c 3 {p}' 'ionice -c3 {p}' \
    'chrt -f 10 {p}' 'taskset -c 0 {p}' 'timeout 5m {p}' 'timeout -s KILL 5 {p}' 'timeout --signal KILL -k 1 5 {p}' \
    'stdbuf -o L {p}' 'stdbuf -oL {p}' 'setsid -w {p}' 'systemd-run --user -p MemoryMax=1G {p}' \
    'systemd-run --unit x --scope -- {p}' 'systemd-inhibit --why x {p}' 'xvfb-run -s "-screen 0" {p}' 'xargs -n 1 {p}' \
    'flock -w 5 /tmp/l {p}' 'sudo -u root nice -n 5 timeout -k 1 5 {p}' 'if true; then env -u A {p}; fi' \
    'bash -c {q}' 'bash -euo pipefail -c {q}' 'sudo -u root bash -c {q}' 'timeout -s KILL 5 sh -c {q}' 'eval {q}' \
    'env -S {q}' 'flock /tmp/l -c {q}' 'watch -n 5 {q}' \
    "bash <<'EOF'\n{}\nEOF" "bash -s x <<'EOF'\n{}\nEOF" "sudo -u root bash <<'EOF'\n{}\nEOF" \
    "cat <<'EOF' | bash\n{}\nEOF" "bash <<'EOF'\nsh <<'IN'\n{}\nIN\nEOF" 'bash <<< {q}' >"$T/table"
  run wrapped denied <"$T/table"
  assert_success
  assert_output "$((16 * 49)) commands"
}

@test "a command sent to another host is denied by each guard whose rule holds there (ar-13575)" {
  remote_table | behind 'ssh w1 {q}' 'ssh -p 22 -o BatchMode=yes u@w1 {q}' 'timeout -s KILL 60 ssh w1 {q}' \
    'ssh a "ssh w1 uptime"; ssh w1 {q}' 'fleet-host-run w1 {q}' 'fleet-host-run w1 bash -c {q}' \
    "ssh w1 <<'EOF'\n{}\nEOF" "ssh w1 bash -s <<'EOF'\n{}\nEOF" "fleet-host-run w1 bash -s <<'EOF'\n{}\nEOF" >"$T/table"
  run wrapped denied <"$T/table"
  assert_success
  assert_output "$((11 * 9)) commands"
}

@test "a wrapper that names the directory its command runs in moves the walk there" {
  printf 'checkout-guard\t/tmp\t%s git checkout -b feat/x\n' "env -C $T/dots" "env --chdir=$T/dots" "sudo -D $T/dots" >"$T/table"
  run wrapped denied <"$T/table"
  assert_success
  assert_output '3 commands'
}

@test "negative controls: quoted text, a file's heredoc, a script's input, an option's value and another host's own rules pass" {
  printf '%s\t%s\t%s\n' \
    gh-login-guard /tmp "git commit -m 'sudo -u root gh auth logout'" \
    gh-login-guard /tmp "rg 'bash -c \"gh auth logout\"' docs" \
    gh-login-guard /tmp "cat > b.md <<'EOF'\ngh auth logout\nEOF" \
    gh-login-guard /tmp "ssh w1 'cat > /tmp/w.sh' <<'EOF'\ngh auth logout\nEOF" \
    gh-login-guard /tmp "bash w.sh <<'EOF'\ngh auth logout\nEOF" \
    gh-login-guard /tmp "echo done # bash -c 'gh auth logout'" \
    gh-login-guard /tmp "timeout -s KILL 5 echo gh auth logout" \
    gh-login-guard /tmp "gh auth status 2>&1" \
    block-poll /tmp "cat > w.sh <<'EOF'\nuntil false; do sleep 5; done\nEOF" \
    block-pip /tmp "env A='pip install x' true" \
    host-power-guard /tmp 'sudo reboot' \
    host-power-guard /tmp "ssh h 'echo reboot'" \
    remote-build-guard /tmp 'fleet-host-run w1 agent-core build run -- cargo test' \
    remote-build-guard /tmp "ssh h <<'EOF'\ncargo test\nEOF" \
    unity-batch-guard /tmp 'ssh w1 Unity -batchmode' \
    privileged-init-guard /tmp 'ssh w1 docker run --privileged debian /sbin/init' \
    ansible-play-guard /tmp "ssh w1 'cd $T/hc && ansible-playbook site.yml'" \
    python-write-guard /tmp "ssh w1 python3 - <<'EOF'\nopen(\"/w/.env\", \"w\").write(\"x\")\nEOF" \
    scratch-rm-guard /tmp "ssh w1 rm -rf $XDG_CACHE_HOME/tool" >"$T/table"
  run wrapped passes <"$T/table"
  assert_success
  assert_output '19 commands'
}

@test "a guard run alone, as a hook of its own, loads forge-guard and still denies" {
  for g in checkout-guard release-guard; do
    case $g in checkout-guard) c='git checkout -b feat/x' d=$T/dots ;; *) c='git tag v0.5.5' d=$T/game ;; esac
    run bash -c 'jq -nc --arg c "$1" --arg d "$2" --arg s "$3" '"'"'{tool_name:"Bash", session_id:$s, cwd:$d, tool_input:{command:$c}}'"'"' | python3 "$4"' _ "$c" "$d" "$ME" "$HOOKS/$g.py"
    denied_by "$g"
  done
}

@test "a command two guards refuse names both in the one deny; a plain command passes with no output" {
  run at "$T/game" 'git tag v0.5.5 && gh auth logout'
  denied_by release-guard
  assert_output --partial 'gh-login-guard:'
  run at "$T/game" 'git status && ls'
  assert_success
  assert_output ''
}

@test "a guard that raises is skipped and the others still run (each fails open on its own)" {
  # The copy keeps a checkout's layout: skip-guard reads its label from .local/bin/gate-guard beside the hooks.
  mkdir -p "$T/co/.claude/hooks" "$T/co/.local/bin"
  cp "$HOOKS"/*.py "$T/co/.claude/hooks/"
  cp "$ROOT/.local/bin/gate-guard" "$T/co/.local/bin/"
  printf 'def decide(data):\n    raise RuntimeError("broken")\n' > "$T/co/.claude/hooks/checkout-guard.py"
  WALKER="$T/co/.claude/hooks/walker-guards.py" run at "$T/dots" 'git checkout -b feat/x && gh auth logout'
  denied_by gh-login-guard
  refute_output --partial 'checkout-guard:'
  assert_output --partial 'walker-guards: checkout-guard skipped'
  [ "$(grep -c ' skipped, it raised' <<<"$output")" -eq 1 ]
}

@test "run through a stow link with no hooklib.py beside it, the guards import hooklib from the checkout" {
  # ~/.claude/hooks holds one link per file, so a new hooklib.py is not linked there until stow runs
  # again; Python puts the link's target dir on sys.path, which is where the import finds it.
  mkdir "$T/linked"
  ln -s "$(realpath "$HOOKS/walker-guards.py")" "$T/linked/walker-guards.py"
  WALKER="$T/linked/walker-guards.py" run at "$T/dots" 'gh auth logout'
  denied_by gh-login-guard
}

@test "with hooklib.py missing altogether the guards fail open: no deny, a non-blocking exit (negative control)" {
  mkdir "$T/nolib"
  cp "$HOOKS"/*.py "$T/nolib/"
  rm "$T/nolib/hooklib.py"
  WALKER="$T/nolib/walker-guards.py" run at "$T/dots" 'gh auth logout'
  assert_failure 1
  refute_output --partial '"deny"'
}

@test "an old hook.<guard>.MODE off override skips no guard: each still denies (ar-11682)" {
  export SETTINGS_REGISTRY="$ROOT/tests/fixtures/settings/settings.json" SETTINGS_OVERRIDES="$T/overrides"
  printf 'hook.block-pip.MODE|off|0||t\nhook.release-guard.MODE|off|0||t\n' > "$SETTINGS_OVERRIDES"
  run at /tmp 'pip install x'
  denied_by block-pip
  run at "$T/game" 'git tag v0.5.5'
  denied_by release-guard
}
