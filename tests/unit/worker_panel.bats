#!/usr/bin/env bats
# `agent-core hosts worker-panel` (src/sessions/worker_panel.rs): a worker's agent-panel rows, each with
# the git and process facts only that machine can read. agent-panel is a stub; the checkouts are real.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  stub_bin agent-panel 'cat "$NOTES_FIXTURE/panel.jsonl"; exit "$(cat "$NOTES_FIXTURE/panel.rc" 2>/dev/null || echo 0)"'
}

# row <session> <cwd> [<pid>]: one agent-panel row.
row() { jq -nc --arg t "lab/$1:1" --arg d "$2" --argjson p "${3:-0}" '{target: $t, cwd: $d, pid: $p}'; }

# panel <rows on stdin>: what the stub agent-panel lists.
panel() { cat > "$NOTES_FIXTURE/panel.jsonl"; }

# git_facts <dir>: the `git` a row in <dir> gets.
git_facts() {
  row x "$1" | panel
  agent-core hosts worker-panel | jq -c .git
}

# wait_facts: the first row's `wait`.
wait_facts() { agent-core hosts worker-panel | sed -n 1p | jq -c .wait; }

@test "each row gets its checkout's facts where the checkout is: gone, outside git, or branch, dirty, ahead, unpushed (ar-3358)" {
  local o="$SANDBOX/origin.git" w="$HOME/.worktrees/r-agent-1" gitc=(git -c user.email=t@t -c user.name=t)
  git init -q --bare "$o"
  git clone -q "$o" "$SANDBOX/r" 2>/dev/null
  "${gitc[@]}" -C "$SANDBOX/r" commit -q --allow-empty -m init
  git -C "$SANDBOX/r" push -q origin HEAD:main 2>/dev/null
  git -C "$SANDBOX/r" fetch -q origin
  git -C "$SANDBOX/r" remote set-head origin main
  git -C "$SANDBOX/r" worktree add -q -b feat/x "$w" origin/main 2>/dev/null
  echo a > "$w/a.txt"; git -C "$w" add a.txt; "${gitc[@]}" -C "$w" commit -q -m a
  echo b > "$w/b.txt"
  { row wt "$w"; row gone "$SANDBOX/nowhere"; row plain "$SANDBOX"; echo 'not json'; } | panel
  run agent-core hosts worker-panel
  assert_success
  # Nothing runs in these checkouts, and the plain row in $SANDBOX holds the worktree, so none is alone.
  local wait0='{"procs":[],"alone":false,"log_min":null}'
  assert_line --index 0 "{\"target\":\"lab/wt:1\",\"cwd\":\"$w\",\"pid\":0,\"git\":{\"in\":1,\"main\":\"$SANDBOX/r\",\"origin\":\"$o\",\"branch\":\"feat/x\",\"head\":\"$(git -C "$w" rev-parse HEAD)\",\"upstream\":\"main\",\"unpushed\":1,\"ahead\":1,\"based\":true,\"head_at\":$(git -C "$w" log -1 --format=%ct HEAD),\"ahead_paths\":[\"a.txt\"],\"dirty\":[\"b.txt\"]},\"wait\":$wait0}"
  assert_line --index 1 "$(row gone "$SANDBOX/nowhere" | jq -c --argjson w "$wait0" '. + {git: {in: "gone"}, wait: $w}')"
  assert_equal "$(sed -n 3p <<<"$output" | jq -c 'del(.wait)')" "$(row plain "$SANDBOX" | jq -c '. + {git: {in: 0}}')"
  assert_line --index 3 'not json'
  # A read with a gap (3) keeps its rows and its exit; any other failure prints none.
  echo 3 > "$NOTES_FIXTURE/panel.rc"
  run agent-core hosts worker-panel
  assert_failure 3
  assert_line --index 2 --partial '"git":{"in":0}'
  echo 1 > "$NOTES_FIXTURE/panel.rc"
  run agent-core hosts worker-panel
  assert_failure 1
  assert_output ''
}

# ar-8353 (why: SHARDS). Rows s1 and s2 meet on a fifo as their git is read: each open blocks until the other
# side's, so they meet only when two rows are built at once (no sleep; timeout bounds the serial case).
@test "rows are built several at once, and print in the panel's order (ar-8353)" {
  local i real
  real=$(command -v git)
  for i in 1 2 3 4 5 6; do mkdir "$SANDBOX/s$i"; row "s$i" "$SANDBOX/s$i"; done | panel
  mkfifo "$SANDBOX/meet"; : > "$SANDBOX/met"
  stub_bin git 'case "$*" in
  *"/s1 "*--git-dir*) timeout 20 bash -c '\''read -r _ < "$1"'\'' _ "'"$SANDBOX"'/meet" && echo met >> "'"$SANDBOX"'/met"; exit 128 ;;
  *"/s2 "*--git-dir*) timeout 20 bash -c '\''echo go > "$1"'\'' _ "'"$SANDBOX"'/meet" && echo met >> "'"$SANDBOX"'/met"; exit 128 ;;
esac
exec "'"$real"'" "$@"'
  run agent-core hosts worker-panel
  assert_success
  assert_equal "$(jq -r .target <<<"$output" | paste -sd' ')" "lab/s1:1 lab/s2:1 lab/s3:1 lab/s4:1 lab/s5:1 lab/s6:1"
  assert_equal "$(wc -l < "$SANDBOX/met")" 2
}

@test "a row's wait is its checkout's and its claude's live processes, alone or shared, and the newest gate log (ar-7461)" {
  # 2026-11-29 razer unity-core-playground-agent-10 read STALLED 1.7h while its local gate ran: no process check read a worker.
  local w="$HOME/.worktrees/r-agent-1" gate
  mkdir -p "$w/Logs" "$SANDBOX/away"
  git -C "$w" init -q
  # The gate says it runs through a fifo, so the test reads it after its exec, with no delay or poll.
  printf 'echo up > "$READY"\nsleep 30\n' > "$w/suite.sh"
  mkfifo "$SANDBOX/ready"
  touch -d '-3 min' "$w/Logs/gate.txt"
  (cd "$w" && READY="$SANDBOX/ready" exec -a x bash suite.sh 12) >/dev/null 2>&1 3>&- &
  gate=$!
  assert_equal "$(timeout 10 cat "$SANDBOX/ready")" up
  row a "$w" | panel
  run wait_facts
  assert_success
  assert_equal "$(jq -c '[.alone, .log_min, (.procs[] | select(.[0] == '"$gate"') | .[2] | rtrimstr(" "))]' <<<"$output")" '[true,3,"x suite.sh 12"]'
  assert_equal "$(jq -r '.procs[] | select(.[0] == '"$gate"') | .[1] | type' <<<"$output")" number
  # its claude's child counts from any directory; a checkout another row shares, or none, is not alone
  local me="$BASHPID"   # read before the pipe: inside it, it names the pipe's own subshell
  row a "$SANDBOX/away" "$me" | panel
  run wait_facts
  assert_equal "$(jq -c '[.log_min, ([.procs[][0]] | index('"$gate"') != null)]' <<<"$output")" '[null,true]'
  { row a "$w"; row b "$w/Logs"; } | panel
  run wait_facts
  assert_equal "$(jq -c .alone <<<"$output")" false
  row a "" | panel
  run wait_facts
  assert_output '{"procs":[],"alone":false,"log_min":null}'
  kill "$gate"; wait "$gate" 2>/dev/null || true
}

@test "a clone whose only remote is forgejo is read as one with an origin (ar-11283)" {
  local w="$SANDBOX/r" g=(git -C "$SANDBOX/r" -c user.email=t@t -c user.name=t)
  git init -q --bare "$SANDBOX/fj.git"
  git clone -q -o forgejo "$SANDBOX/fj.git" "$w" 2>/dev/null
  "${g[@]}" commit -q --allow-empty -m init
  "${g[@]}" push -q forgejo HEAD:main 2>/dev/null
  "${g[@]}" checkout -q -b feat/x
  echo a > "$w/a.txt"; "${g[@]}" add a.txt; "${g[@]}" commit -q -m a
  run git_facts "$w"
  assert_output --partial "\"origin\":\"$SANDBOX/fj.git\""
  assert_output --partial '"ahead":1,"based":true'
  # NEGATIVE CONTROL: a second remote and no origin name neither
  "${g[@]}" remote add other "$SANDBOX/fj.git"
  run git_facts "$w"
  assert_output --partial '"origin":""'
}

@test "in a submodule, a pin behind origin/master that the superproject pins counts ahead 0 (ar-2445)" {
  load '../helpers/submodule'
  local sub="$HOME/.worktrees/sup/module"
  pinned_submodule "$HOME/.worktrees/sup"
  run git_facts "$sub"
  assert_success
  assert_equal "$(jq -r .ahead <<<"$output")" 0
  # Negative control: an extra unpinned commit counts ahead
  unpinned_commit "$sub"
  run git_facts "$sub"
  assert_success
  assert_equal "$(jq -r .ahead <<<"$output")" 1
}
