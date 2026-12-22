#!/usr/bin/env bats
# dotfiles-autopull, continued from dotfiles_autopull.bats: a pre-merge build cut by its budget holds the checkout; the workspace build per member (ar-10965); a merge that moves where a tool builds (ar-11431).

bats_require_minimum_version 1.5.0

load 'dotfiles_autopull'

@test "a pre-merge build the budget cuts short holds the checkout on its old head, and its backstop request resumes it; past HOLD_PASSES a pass moves without it (ar-10550)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  # The first build runs out of the budget mid-build (exit 124, as building's timeout ends it); the next one builds.
  # The backstop's detached pass (DOTFILES_AUTOPULL_BG) builds only once the test opens the gate (its first build waits), so it cannot move
  # the checkout before the hold is checked (CI raced it to v2 while the pass ran its after builds, #6577).
  mkfifo "$SANDBOX/cargo.gate"
  mv "$SANDBOX/bin/cargo" "$SANDBOX/bin/cargo-stub"
  printf '#!/bin/sh\n[ -e "%s/cargo.cut" ] && rm "%s/cargo.cut" && exit 124\n[ -z "$DOTFILES_AUTOPULL_BG" ] || [ ! -p "%s/cargo.gate" ] || { read -r _ <"%s/cargo.gate"; rm -f "%s/cargo.gate"; }\nexec "%s/bin/cargo-stub" "$@"\n' \
    "$SANDBOX" "$SANDBOX" "$SANDBOX" "$SANDBOX" "$SANDBOX" "$SANDBOX" >"$SANDBOX/bin/cargo"
  chmod +x "$SANDBOX/bin/cargo"
  touch "$SANDBOX/cargo.cut"
  merge pub v2
  local c="$XDG_CACHE_HOME/dotfiles-autopull" v1
  v1=$(head_of "$PUB")
  # A full count left from another head is a streak a move ended: it does not stop this hold.
  mkdir -p "$c" && printf '3 1 0123456789abcdef\n' >"$c/held"
  run "$PULL" --now "$PUB"
  assert_line '~: build budget of 900s ran out mid-build, agent-queue not rebuilt'
  assert_line --regexp '^~/\.dotfiles: the build of [0-9a-f]{8} ran out of its budget, so main stays at [0-9a-f]{8} and the next pass resumes it$'
  refute_line --partial 'fast-forwarded main'
  assert_equal "$(cat "$PUB/f")" v1
  run cat "$c/held"
  assert_output --regexp "^1 [0-9]+ $v1\$"
  # The backstop request is the next pass: it builds v2 and moves the checkout with it.
  timeout 60 sh -c 'echo go >"$1"' _ "$SANDBOX/cargo.gate"
  timeout 60 flock -x "$c/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v2
  run cat "$PUB/.local/src/target/release/agent-queue"
  assert_output --partial 'built from f=v2 '
  # Held HOLD_PASSES passes in a row already, a cut pass moves without the build, and says so.
  merge pub v3
  printf '3 1 %s\n' "$(head_of "$PUB")" >"$c/held"
  DOTFILES_AUTOPULL_BUILD_SECS=0 run "$PULL" --now "$PUB"
  assert_line '~: build budget of 0s spent, agent-queue not rebuilt'
  assert_line '~/.dotfiles: the build ran out of its budget 3 passes in a row, so main moves without it'
  assert_equal "$(cat "$PUB/f")" v3
}

@test "a host that cannot detach the backstop request (no setsid, the Mac) moves past a cut pre-merge build, so no pass runs inside another (ar-10550)" {
  rust_tool fleet agent-queue 500 front
  merge pub v2
  local d="$SANDBOX/no-setsid" dir
  local -a dirs
  # Every command on PATH but setsid, the earlier directory's first.
  mkdir -p "$d"
  IFS=: read -ra dirs <<<"$PATH"
  for dir in "${dirs[@]}"; do ln -s "$dir"/* "$d"/ 2>/dev/null || :; done
  rm -f "$d/setsid"
  PATH=$d DOTFILES_AUTOPULL_BUILD_SECS=0 DOTFILES_AUTOPULL_LOCK_SECS=5 run "$PULL" --now "$PUB"
  assert_line '~: build budget of 0s spent, agent-queue not rebuilt'
  assert_line '~/.dotfiles: the build ran out of its budget and this host cannot detach the next pass, so main moves without it'
  assert_equal "$(cat "$PUB/f")" v2
  assert [ ! -e "$XDG_CACHE_HOME/dotfiles-autopull/held" ]
}

@test "the BEHIND grace covers the lock wait, the pass, one it gave way to and each held pass (ar-10550)" {
  run "$PULL" --flight-secs
  assert_output 6000
}

@test "a tool the installer lists and this home never linked is built and linked, and a failed build links nothing (ar-10550)" {
  # #6321's shape: kblab joined local_rust_tools, no home had a link, so no pass ever built it.
  rust_tool agent-web agent-web 500
  local up="$SANDBOX/pub-up"
  mkdir -p "$up/.local/src/newt" "$up/.local/src/installation_scripts"
  printf '[package]\nname = "newt"\n\n[[bin]]\nname = "newt"\n' >"$up/.local/src/newt/Cargo.toml"
  printf '[workspace]\nmembers = [\n    "agent-web",\n    "newt",\n]\n' >"$up/.local/src/Cargo.toml"
  printf 'local_rust_tools() { printf "%%s\\n" agent-web:.local/src/agent-web newt:.local/src/newt; }\n' \
    >"$up/.local/src/installation_scripts/base_functions.sh"
  git -C "$up" add .local && git -C "$up" commit -qm 'newt' && git -C "$up" push -q origin HEAD:main
  git -C "$PUB" pull -q --ff-only
  printf 'newt newt\n' >>"$SANDBOX/bins"
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  assert_called "--bin newt in $(build_dir)/after/src/.local/src"
  refute_line --partial 'linked newt'
  assert [ ! -e "$HOME/.local/bin/newt" ]
  rm "$SANDBOX/cargo.fail"
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt newt (cargo build --release)'
  assert_line '~: linked newt into ~/.local/bin, a tool the installer builds (local_rust_tools)'
  assert_equal "$(readlink "$HOME/.local/bin/newt")" "$PUB/.local/src/target/release/newt"
  # Linked, it is a tool like any other: a later pass says nothing about linking it.
  run "$PULL" --now "$PUB"
  refute_line --partial 'linked newt'
  # agent-web is the holder's (web_needs): a home without its link builds none.
  rm "$HOME/.local/bin/agent-web"
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --now "$PUB"
  assert_not_called "src/.local/src/agent-web"
  assert [ ! -e "$HOME/.local/bin/agent-web" ]
}

@test "a home link into a workspace member's own target moves to the workspace build once that is built, and the member's old target goes with it (ar-10965)" {
  rust_tool hub-tui hub 500
  # The layout before the one workspace: hub built in hub-tui's own target, by the checkout and the build tree.
  local old="$PUB/.local/src/hub-tui/target/release"
  rm "$PUB/.local/src/target/release/hub"
  mkdir -p "$old" "$(build_dir)/target/.local/src/hub-tui/release" "$(build_dir)/after/target/.local/src/hub-tui/release"
  printf '#!/bin/sh\n' >"$old/hub" && chmod +x "$old/hub"
  ln -sfn "$old/hub" "$HOME/.local/bin/hub"
  # A bin no member declares any more (agent-action, which hub-core dropped) is nothing to build.
  : >"$old/agent-action" && ln -sfn "$old/agent-action" "$HOME/.local/bin/agent-action"
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  assert_called "--bin hub in $(build_dir)/after/src/.local/src"
  assert_not_called 'agent-action'
  # Negative control: with no workspace build in place the link stays and so does the target it runs.
  assert_equal "$(readlink "$HOME/.local/bin/hub")" "$old/hub"
  refute_line --partial 'now runs the workspace build'
  refute_line --partial 'deleted'
  [ -x "$old/hub" ] || fail 'the old target went while a home link ran it'
  rm "$SANDBOX/cargo.fail"
  touch "$SANDBOX/cargo.builds"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: hub now runs the workspace build (.local/src/target/release)'
  # agent-action's link still runs a binary in hub-tui's old target, which stays until nothing does.
  refute_line --partial 'deleted'
  [ -e "$old/agent-action" ] || fail 'the old target went while a home link ran it'
  rm "$HOME/.local/bin/agent-action"
  run "$PULL" --now "$PUB"
  assert_line "~: deleted hub-tui's own target/, built output from before the one Cargo workspace"
  assert_equal "$(readlink "$HOME/.local/bin/hub")" "$PUB/.local/src/target/release/hub"
  run cat "$HOME/.local/bin/hub"
  assert_output --partial 'built from f=v1 '
  [ ! -e "$PUB/.local/src/hub-tui/target" ] && [ ! -e "$(build_dir)/target/.local/src/hub-tui" ] &&
    [ ! -e "$(build_dir)/after/target/.local/src/hub-tui" ] || fail "hub-tui's old target was kept"
}

@test "a staged build is one per workspace member, so one member's failed build still installs another's fronts (ar-10965)" {
  rust_tool fleet agent-queue 500 front
  rust_tool kblab kblab 500 front
  sed -i "2i case \" \$* \" in *' --bin kblab '*) echo 'error: stub'; exit 101 ;; esac" "$SANDBOX/bin/cargo"
  touch "$SANDBOX/cargo.builds"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_line --partial '~: cargo build of kblab failed (exit 101)'
  run cat "$PUB/.local/src/target/release/agent-queue"
  assert_output --partial 'built from f=v2 '
}

@test "a front whose binary is missing is built by the after round when the pass staged none, so the pull that moves the fronts leaves none dangling (ar-10965)" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  local bin="$PUB/.local/src/target/release/agent-queue"
  # The script from before the one workspace stages no front, so its pass leaves each new link dangling and
  # only its --after-round child is the new script; --after-round alone is that child.
  rm "$bin"
  run "$PULL" --after-round
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_called "--bin agent-queue in $(build_dir)/after/src/.local/src/fleet"
  run cat "$bin"
  assert_output --partial 'built from f=v1 '
  # Negative control: a front that has a binary is the staged build's alone.
  : >"$NOTES_FIXTURE/calls.log"
  run "$PULL" --after-round
  assert_success
  assert_not_called '--bin agent-queue'
  # A build the pass's staged round failed at this head is not tried again by its after round.
  rm "$bin"
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  run grep -c -- '--bin agent-queue' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "a pane on a binary of a member's deleted old target is respawned on the workspace build (ar-10965)" {
  rust_tool hub-tui hub 500
  export DOTFILES_AUTOPULL_PROC="$SANDBOX/proc"
  local d="$SANDBOX/proc/101" src
  src=$(readlink -f "$PUB/.local/src")
  mkdir -p "$SANDBOX/hc" "$TMUX_TMPDIR/tmux-$(id -u)" "$d" "$SANDBOX/proc/102"
  unix_sock "$TMUX_TMPDIR/tmux-$(id -u)/hub"
  ln -s "$src/hub-tui/target/release/hub (deleted)" "$d/exe"
  # Negative control: a deleted bin no member declares any more has nothing to move to.
  ln -s "$src/hub-tui/target/release/agent-action (deleted)" "$SANDBOX/proc/102/exe"
  ln -s "$SANDBOX/hc" "$d/cwd"
  ln -s "$SANDBOX/hc" "$SANDBOX/proc/102/cwd"
  printf '%s\0' "$HOME/.local/bin/hub" >"$d/cmdline"
  printf 'agent-action\0' >"$SANDBOX/proc/102/cmdline"
  tmux_script <<'BODY'
#!/usr/bin/env bash
printf 'tmux %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
case " $* " in *' list-panes '*) printf '%s\n' '%1 101 hub:board' '%2 102 hub:old' ;; esac
exit 0
BODY
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: restarted tmux pane hub/hub:board on the new hub'
  assert_called 'respawn-pane -k -t %1 '
  assert_not_called 'respawn-pane -k -t %2 '
}

# moved_q -> #6691's shape: the checkout tracks .local/bin/q into the fleet crate's own target, where a built q
# prints "old q", and origin's main moves fleet into the workspace and q's link to the workspace's target. cargo
# is a stub that fails while $SANDBOX/cargo.fail exists and else builds the layout's own q ("new q" in the workspace); a post-merge
# hook logs what q prints at the moment the checkout has switched.
moved_q() {
  export DOTFILES_DEPLOY="$REPO_ROOT/.local/bin/dotfiles-deploy" SANDBOX PUB
  rm -rf "$PRIV" # both fixtures track f; one repo keeps the manifest free of dual ownership
  local up="$SANDBOX/pub-up" old="$PUB/.local/src/fleet/target/release"
  mkdir -p "$up/.local/bin" "$up/.local/src/fleet" "$HOME/.local/bin"
  printf '[package]\nname = "fleet"\n\n[[bin]]\nname = "q"\n' >"$up/.local/src/fleet/Cargo.toml"
  ln -s ../src/fleet/target/release/q "$up/.local/bin/q"
  git -C "$up" add .local && git -C "$up" commit -qm 'q front' && git -C "$up" push -q origin HEAD:main
  git -C "$PUB" pull -q --ff-only
  mkdir -p "$old" && printf '#!/bin/sh\necho old q\n' >"$old/q" && chmod +x "$old/q"
  ln -s ../../.dotfiles/.local/bin/q "$HOME/.local/bin/q"
  cat >"$SANDBOX/bin/cargo" <<'STUB'
#!/bin/sh
[ -e "$SANDBOX/cargo.fail" ] && { echo 'error: stub'; exit 101; }
case $CARGO_TARGET_DIR in */fleet) q='old q' ;; *) q='new q' ;; esac
mkdir -p "$CARGO_TARGET_DIR/release" && printf '#!/bin/sh\necho %s\n' "$q" >"$CARGO_TARGET_DIR/release/q" && chmod +x "$CARGO_TARGET_DIR/release/q"
STUB
  mkdir -p "$PUB/.git/hooks"
  printf '#!/bin/sh\necho "at the switch: $("$HOME/.local/bin/q" 2>&1)" >>"$NOTES_FIXTURE/calls.log"\n' >"$PUB/.git/hooks/post-merge"
  chmod +x "$SANDBOX/bin/cargo" "$PUB/.git/hooks/post-merge"
  q_crate "$up"
  ln -sfn ../src/target/release/q "$up/.local/bin/q"
  git -C "$up" add .local && git -C "$up" commit -qm 'one workspace' && git -C "$up" push -q origin HEAD:main
}

@test "a merge that moves where a tool builds has it built and in place before the checkout switches (ar-11431)" {
  moved_q
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 0 '~: rebuilt q (cargo build --release)'
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  run grep '^at the switch' "$NOTES_FIXTURE/calls.log"
  assert_output 'at the switch: new q'
  run "$HOME/.local/bin/q"
  assert_output 'new q'
  run "$DOTFILES_DEPLOY" --check
  refute_output --partial 'UNBUILT'
}

@test "a moved tool with no build holds the checkout, whose old tool still runs, past any count of passes, until a build lands (ar-11431)" {
  moved_q
  local head c="$XDG_CACHE_HOME/dotfiles-autopull"
  head=$(head_of "$PUB")
  touch "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial '~: cargo build of q failed (exit 101)'
  assert_line --regexp '^~/\.dotfiles: [0-9a-f]{8} moves where these tools build and there is no build there yet, so main stays at [0-9a-f]{8} and a later pass tries again: q$'
  assert_equal "$(head_of "$PUB")" "$head"
  # It asks for no pass of its own: the same build would fail in a loop.
  assert [ ! -e "$c/held" ]
  # A build the budget cuts moves without it after 3 held passes, but never past a tool that would dangle.
  mkdir -p "$c" && printf '3 1 %s\n' "$head" >"$c/held"
  DOTFILES_AUTOPULL_BUILD_SECS=0 run "$PULL" --now "$PUB"
  assert_line --partial 'so main stays at'
  refute_line --partial 'moves without it'
  assert_equal "$(head_of "$PUB")" "$head"
  run "$HOME/.local/bin/q"
  assert_output 'old q'
  rm "$SANDBOX/cargo.fail"
  run "$PULL" --now "$PUB"
  assert_line --regexp '^~/\.dotfiles: fast-forwarded main '
  run grep '^at the switch' "$NOTES_FIXTURE/calls.log"
  assert_output 'at the switch: new q'
}

@test "a merge that moves a tool is built first even with a local file in the way, since a restore may let it through (ar-11431)" {
  moved_q
  merge pub v2
  # A real local edit still refuses the merge; the old tool runs on.
  printf 'local edit\n' >"$PUB/f"
  run "$PULL" --now "$PUB"
  assert_line --partial 'local files in the way: f'
  run "$HOME/.local/bin/q"
  assert_output 'old q'
  # One that already landed is restored and the merge goes through, with q in place.
  rm -rf "$PUB/.local/src/target"
  printf 'v2\n' >"$PUB/f"
  run "$PULL" --now "$PUB"
  assert_line --partial 'f already matched upstream, restored from HEAD'
  run grep '^at the switch' "$NOTES_FIXTURE/calls.log"
  assert_output 'at the switch: new q'
}
