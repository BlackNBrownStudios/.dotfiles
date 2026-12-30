#!/usr/bin/env bats
# The shell views call `kblab`, not the tool behind a verb (docs/cli.md rule 13): a view file that runs a
# backend the kblab tree fronts (agent-ask, fleet-bench, machine-mode ...) fails here, against a baseline
# (tests/fixtures/kblab-front.baseline) that only shrinks: a view moved onto kblab lowers its line, and a
# line that is too high fails too, so the count cannot creep back. The test stub
# (tests/helpers/stubs/kblab) routes the verbs the views call; its routes are checked against the tree below.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  BASELINE="$REPO_ROOT/tests/fixtures/kblab-front.baseline"
  TREE="$REPO_ROOT/.local/src/kblab/src"
}

# backends: every tool the tree routes to, one per line. `notes` is the journal's tool too, so it counts
# only as `notes ptask|board|outbox`; a `<repo>:<path>` script lives in another repo; `sessions`, `settings`,
# `lessons` and `ticket` are plain words in a view's labels, so a call of one by its bare name is not scanned.
backends() {
  {
    grep -ho -E 'b\("[a-z]+", "[a-z-]+", "[^"]+"' "$TREE"/fleet.rs "$TREE"/lab.rs | awk -F'"' '{print $6}'
    grep -ho -E 'bin: "[^"]+"' "$TREE"/tree.rs | awk -F'"' '{print $2}'
  } | grep -v -E '^(notes|sessions|settings|lessons|ticket)$|:' | sort -u
  printf '%s\n' 'notes ptask' 'notes board' 'notes outbox'
}

# views: the files that are a view of the fleet: the waybar modules and config, the Hyprland binds, the
# tmux fleet and questions panels, agent-panel's sources, the nvim cockpit and the Termux tools (termux-lease is Rust in the fleet crate).
views() {
  git -C "$REPO_ROOT" ls-files -- "$REPO_ROOT/.config/waybar/"'*.sh' "$REPO_ROOT/.config/waybar/"'config.*' \
    "$REPO_ROOT/.local/lib/"'waybar-config.sh' "$REPO_ROOT/.config/hypr/conf/"'*.lua' \
    "$REPO_ROOT/.local/src/tmux/"'fleet.sh' "$REPO_ROOT/.local/src/tmux/"'questions.sh' \
    "$REPO_ROOT/.local/src/agent-panel/src/"'*.rs' "$REPO_ROOT/.config/nvim/local-plugins/notes.nvim/lua/notes/"'cockpit.lua' \
    "$REPO_ROOT/.local/bin/"'termux-*' "$REPO_ROOT/.local/bin/"'notes-termux-bootstrap' \
    "$REPO_ROOT/.local/src/fleet/src/termux_lease/"'mod.rs' | sort
}

# uses <file>: how many lines of a view run a backend as a command (comments left out): the tool's name,
# with or without its bin directory, at the start of a line or after a pipe, `&&`, `;`, `$(`, a quote or a
# paren, then a space, a quote or the line's end.
uses() {
  local alt
  alt="$(backends | sed 's/[.]/\\./g' | paste -sd'|')"
  grep -v -E '^[[:space:]]*(#|//|--)' "$1" \
    | grep -c -E "(^|[|&;(\`\"'{]|[$][(])[[:space:]]*(([\$]HOME|~|[.])?/?[.]?local/bin/)?($alt)([[:space:]\"']|$)" || true
}

@test "no view calls a backend the kblab tree fronts, beyond its baseline (the baseline only shrinks)" {
  local f n want bad=""
  while IFS= read -r f; do
    n="$(uses "$REPO_ROOT/$f")"
    want="$(awk -F'\t' -v f="$f" '$1 == f { print $2 }' "$BASELINE")"
    want="${want:-0}"
    if [ "$n" -gt "$want" ]; then bad+="$f: $n backend calls, baseline $want; call kblab instead"$'\n'
    elif [ "$n" -lt "$want" ]; then bad+="$f: $n backend calls, baseline $want; lower its line in tests/fixtures/kblab-front.baseline"$'\n'; fi
  done < <(views)
  [ -z "$bad" ] || { printf '%s' "$bad" >&2; return 1; }
}

@test "the baseline names only view files, each once" {
  local f
  while IFS=$'\t' read -r f _; do
    [ -n "$f" ] || continue
    grep -qxF "$f" <<<"$(views)" || { echo "baseline names $f, which is not a view file" >&2; return 1; }
  done < <(grep -v '^#' "$BASELINE")
  assert_equal "$(grep -v '^#' "$BASELINE" | cut -f1 | sort | uniq -d | wc -l)" 0
}

@test "waybar, Hyprland and the tmux fleet and questions panels are at zero; a bare backend counts (negative control)" {
  local f
  for f in .config/waybar/machine_mode.sh .config/waybar/machine_mode_click.sh .config/hypr/conf/leader.lua \
    .config/hypr/conf/keybindings.lua .local/src/tmux/fleet.sh .local/src/tmux/questions.sh; do
    assert_equal "$(uses "$REPO_ROOT/$f")" 0
    run grep -c "^$f"$'\t' "$BASELINE"
    assert_output 0
  done
  printf 'out="$(machine-mode next)"\n' >"$BATS_TEST_TMPDIR/bare.sh"
  printf 'x=$(kblab setting mode next)\n# agent-ask list\n' >"$BATS_TEST_TMPDIR/ok.sh"
  assert_equal "$(uses "$BATS_TEST_TMPDIR/bare.sh")" 1
  assert_equal "$(uses "$BATS_TEST_TMPDIR/ok.sh")" 0
}

@test "each verb the kblab test stub routes is a leaf of the tree and runs the tool the stub runs" {
  local stub="$REPO_ROOT/tests/helpers/stubs/kblab" noun verb bin sub n=0
  # One-line routes: "noun verb") exec <bin> <sub>... "$@" ;;
  while read -r noun verb bin subs; do
    n=$((n + 1))
    sub="$(printf '%s' "$subs" | sed -E 's/ /", "/g')"
    grep -qF -- "b(\"$noun\", \"$verb\", \"$bin\", &[\"$sub\"]" "$TREE"/fleet.rs "$TREE"/lab.rs \
      || { echo "stub routes $noun $verb to $bin $subs; the tree has no such leaf" >&2; return 1; }
  done < <(sed -n -E 's/^  "([a-z]+) ([a-z]+)"\) exec ([a-z-]+) ([a-z -]+) "\$@" ;;$/\1 \2 \3 \4/p' "$stub")
  [ "$n" -ge 10 ]
  # Ask answer/release and runner verbs are action rows.
  local asks="$REPO_ROOT/.local/src/hub-core/src/action_table/ask_rows.rs"
  for row in ask-answer ask-unpark; do grep -qF "\"$row\"" "$asks"; done
  for cli in "agent-ask answer" "agent-ask unpark"; do grep -qF "$cli" "$asks"; done
  for verb in start stop restart; do grep -qF "verb: \"$verb\"" "$REPO_ROOT/.local/src/hub-core/src/action_table.rs"; done
  grep -qF 'b("setting", "mode", "machine-mode", &[]' "$TREE/fleet.rs"
  for verb in open pick triage; do grep -qF "b(\"notify\", \"$verb\", \"agent-notify\", &[\"$verb\"]" "$TREE/fleet.rs"; done
}
