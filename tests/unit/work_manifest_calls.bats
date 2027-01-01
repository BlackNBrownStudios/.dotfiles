#!/usr/bin/env bats
# What a work machine links must not call a tool its manifest leaves off (docs/operations/work-machine.md).
# The tools a work machine carries are the `.local/bin/` rows of work-machine/manifest; every other tracked
# `.local/bin/` file is off it. A call to one from a linked shell, settings or tmux file is an error on
# that machine, at start or on a keypress. A call guarded by a presence test (`command -v`, `$+commands[]`,
# `-f`) on its own line or the two above it is fine: it does nothing when the tool is absent.
# .ai-rc is not scanned: its claude-acct branches sit behind its DOTFILES_ROLE=work branch.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  cd "$ROOT"
}

# off_tools: every tracked .local/bin tool the manifest does not list, then the built agent-panel the fleet keys call.
off_tools() {
  local kept
  kept="$(grep -vE '^\s*(#|$)' work-machine/manifest | sed 's/ ->.*//' | grep '^\.local/bin/' | xargs -n1 basename)"
  git ls-files .local/bin | xargs -n1 basename | grep -vxF -f <(echo "$kept") || true
  printf '%s\n' agent-panel
}

@test "no linked shell, settings or tmux file calls a tool the manifest does not list" {
  local f t bad=""
  for f in .commonrc .zshrc .bashrc .zprofile .claude/settings.json work-machine/tmux.conf; do
    for t in $(off_tools); do
      hits="$(awk -v t="$t" '
        { line[NR] = $0 }
        END {
          re = "(^|[^A-Za-z0-9_./-]|\\.local/bin/)" t "([^A-Za-z0-9_-]|$)"
          guard = "(command -v " t "|commands\\[" t "\\]|-[fx] .*" t ")"
          for (n = 1; n <= NR; n++) {
            if (line[n] ~ /^[ \t]*#/ || line[n] !~ re) continue
            ok = 0
            for (k = n - 2; k <= n; k++) if (k >= 1 && line[k] ~ guard) ok = 1
            if (!ok) print FILENAME ":" n ": " substr(line[n], 1, 120)
          }
        }' "$f")"
      [ -z "$hits" ] || bad+="[$t] $hits"$'\n'
    done
  done
  [ -z "$bad" ] || fail "linked files call tools the work-machine manifest does not list:"$'\n'"$bad"
}

@test "no linked hook tells the agent to run a tool the manifest does not list" {
  local f t bad=""
  # A one-line docstring names a tool for the reader of the code, not for the agent.
  for f in $(grep -oE '^\.claude/hooks/[A-Za-z0-9_-]+\.py$' work-machine/manifest); do
    for t in $(off_tools); do
      hits="$(grep -nE "\`$t[ \`]" "$f" | grep -v '"""' || true)"
      [ -z "$hits" ] || bad+="[$t] $f:$hits"$'\n'
    done
  done
  [ -z "$bad" ] || fail "linked hooks name tools the work-machine manifest does not list:"$'\n'"$bad"
}

@test "the manifest lists no fleet tool, skill or the wind-down hook" {
  run grep -nE '\.local/bin/(tmx|wt|tmux-tags)$|skills/.*/(one-shot|go|wind-down)( |$)|tmux-servers' work-machine/manifest
  assert_failure
  run grep -n 'wind-down' .claude/settings.json
  assert_failure
}

@test "every hook the linked settings call is a manifest row, and no fleet hook is" {
  local f missing=""
  for f in $(grep -oE '~/\.claude/hooks/[A-Za-z0-9_./-]+' .claude/settings.json | sed 's#^~/##' | sort -u); do
    grep -qxF "$f" work-machine/manifest || missing+=" $f"
  done
  [ -z "$missing" ] || fail "called by .claude/settings.json but not linked:$missing"
  run grep -nE 'pre-stop-checks|stop-post\.d|review-findings|^\.claude/hooks/$|^\.claude/hooks/ ' work-machine/manifest
  assert_failure
}
