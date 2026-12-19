#!/usr/bin/env bats
# bash-callgraph: a tool's functions by call depth, a cycle folded into one unit, so a port phase that
# takes depth N after depth N-1 needs no bridge back into bash. The fixture is a two-file tool: a leaf,
# a two-function cycle over it, and a caller of the cycle; a name inside quotes or a comment is no call,
# and neither is a top-level line after the last function.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  BIN="$REPO_ROOT/.local/bin/bash-callgraph"
  FIX="$SANDBOX/cgtool"   # not $SANDBOX/lib: the sandbox links that to the repo's .local/lib
  mkdir -p "$FIX"
  cat >"$FIX/a.sh" <<'EOF'
leaf() { echo hi; }
ping() {
  pong "$1"   # leaf in a comment is no call
  leaf
}
EOF
  cat >"$FIX/b.sh" <<'EOF'
pong() { ping; echo "leaf in quotes"; }
top() {
  ping
  bench_store kpi
}
leaf "$@"
EOF
}

@test "depth folds the cycle into one unit over its leaf, and the caller of the cycle is one deeper" {
  run "$BIN" --fn "$FIX/a.sh" "$FIX/b.sh"
  assert_success
  assert_line --index 0 $'0\ta\t1\t1\t-\tleaf'
  assert_line --index 1 $'1\ta\t4\t2\t-\tping'
  assert_line --index 2 $'1\tb\t1\t2\t-\tpong'
  assert_line --index 3 $'2\tb\t4\t1\tstore\ttop'
}

@test "the summary counts the cycle and the store-op caller; --depth and --file narrow the list" {
  run "$BIN" "$FIX/a.sh" "$FIX/b.sh"
  assert_success
  assert_line --index 0 'functions 4, lines 10, max depth 2, largest cycle 2, calling a store op 1'
  run "$BIN" --depth 1 --file b "$FIX/a.sh" "$FIX/b.sh"
  assert_success
  assert_output $'1\tb\t1\t2\t-\tpong'
}
