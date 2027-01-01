#!/usr/bin/env bats
# dotfiles-autopull, continued from dotfiles_autopull.bats: the count of passes in a row that left a checkout where it
# was, as the node-exporter gauge home-config's DotfilesPullStuck pages on (stuck.sh, hc-2523).

bats_require_minimum_version 1.5.0

load 'dotfiles_autopull'

# gauge <checkout> -> the value the textfile gives dotfiles_autopull_stuck_passes for <checkout> (.dotfiles, .dotfiles-private)
gauge() { awk -v c="dotfiles_autopull_stuck_passes{checkout=\"$1\"}" '$1 == c { print $2 }' "$TEXTFILE/dotfiles_autopull.prom"; }

textfile() {
  export DOTFILES_AUTOPULL_TEXTFILE_DIR="$SANDBOX/textfile"
  TEXTFILE=$DOTFILES_AUTOPULL_TEXTFILE_DIR
  mkdir -p "$TEXTFILE"
}

@test "a checkout no pass can move counts one stuck pass a pass, 8 in 8 passes, and the pass that moves it reads 0 (hc-2523)" {
  textfile
  merge pub v2
  printf 'local edit\n' >"$PUB/f"
  for _ in 1 2 3 4 5 6 7 8; do
    run "$PULL" --now "$PUB"
    assert_success
    assert_output --partial 'local files in the way: f'
  done
  assert_equal "$(gauge .dotfiles)" 8
  assert_equal "$(gauge .dotfiles-private)" 0
  run grep -c '^# TYPE dotfiles_autopull_stuck_passes gauge$' "$TEXTFILE/dotfiles_autopull.prom"
  assert_output 1
  git -C "$PUB" checkout -q -- f
  run "$PULL" --now "$PUB"
  assert_output --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$(gauge .dotfiles)" 0
}

@test "a merge that lands while the checkout is stuck is the same streak: the count follows the head, not upstream (hc-2523)" {
  textfile
  merge pub v2
  printf 'local edit\n' >"$PUB/f"
  run "$PULL" --now "$PUB"
  merge pub v3
  run "$PULL" --now "$PUB"
  assert_equal "$(gauge .dotfiles)" 2
}

@test "negative control: a current checkout reads 0 pass after pass, in the shell pass too, a host with no collector dir gets none, and one it cannot write is logged (hc-2523)" {
  run "$PULL" --now "$PUB"
  assert_success
  [ ! -e "$SANDBOX/textfile/dotfiles_autopull.prom" ]
  DOTFILES_AUTOPULL_TEXTFILE_DIR="$SANDBOX/missing" run "$PULL" --now "$PUB"
  assert_success
  grep -q "stuck: $SANDBOX/missing is not a dir this user can write" "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  textfile
  for _ in 1 2 3; do
    run "$PULL" --now "$PUB"
    assert_success
  done
  assert_equal "$(gauge .dotfiles)" 0
  assert_equal "$(gauge .dotfiles-private)" 0
  rm -f "$TEXTFILE/dotfiles_autopull.prom"
  run "$PULL"
  assert_success
  assert_equal "$(gauge .dotfiles)" 0
}

@test "a --now pass with no dir named publishes to the collector's dir, so the gauge drops while the timer's pass skips on the lock (ar-13373)" {
  command -v flock >/dev/null || skip "needs flock"
  TEXTFILE=$PROM_TEXTFILE_DIR
  mkdir -p "$TEXTFILE" "$XDG_CACHE_HOME/dotfiles-autopull"
  merge pub v2
  printf 'local edit\n' >"$PUB/f"
  DOTFILES_AUTOPULL_INTERVAL=0 DOTFILES_AUTOPULL_TEXTFILE_DIR=$TEXTFILE run "$PULL"
  assert_equal "$(gauge .dotfiles)" 1
  git -C "$PUB" checkout -q -- f
  exec 7>>"$XDG_CACHE_HOME/dotfiles-autopull/pass.lock"
  flock 7
  DOTFILES_AUTOPULL_INTERVAL=0 DOTFILES_AUTOPULL_TEXTFILE_DIR=$TEXTFILE run "$PULL"
  assert_success
  assert_equal "$(gauge .dotfiles)" 1
  exec 7>&-
  run "$PULL" --now "$PUB"
  assert_output --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$(gauge .dotfiles)" 0
}
