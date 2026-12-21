# Sandbox: every test runs against a throwaway $HOME with stub binaries on PATH.
#
# The subjects under test keep their state under $HOME or $TMPDIR (agent-ask's ASK_ROOT is
# $HOME/.agent/asks, for one), so redirecting HOME + TMPDIR relocates it all for free.
#
# The sandbox path deliberately contains a space (asdf's test suite does the same) so
# any unquoted expansion in the subject fails loudly here instead of on someone's laptop.

# tests/{unit,integ,ui}/x.bats -> repo root is two levels up from the test dir.
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
TESTS_DIR="$REPO_ROOT/tests"
export REPO_ROOT TESTS_DIR

# bats runs a stack capture before every command in the test process; skipping it in our own
# scripts makes sourcing them about 12x cheaper, and a failure still reports at the calling test line.
bats_add_debug_exclude_path "$REPO_ROOT/.local/"

# source_untraced <file>: source a repo script with that trap off, then put it back. The exclude still
# costs a call and a path loop per command, so a script that runs much at source time (fleet-dispatch
# loads every setting) took about 1.2 s under bats against 0.2 s in plain bash, in every test's setup.
# A failure while sourcing still fails the test, reported at the caller's line.
source_untraced() {
  local _su_file=$1 _su_trap
  shift
  _su_trap=$(trap -p DEBUG)
  trap - DEBUG
  # shellcheck source=/dev/null
  source "$_su_file"
  eval "$_su_trap"
}

FLEET="$REPO_ROOT/.local/src/tmux/fleet.sh"
STATUS_SH="$REPO_ROOT/.local/src/tmux/claude-status.sh"
EDITOR_SH="$REPO_ROOT/.local/src/tmux/editor.sh"
AGENT_ASK="$REPO_ROOT/.local/bin/agent-ask"
ASK_RESUME="$REPO_ROOT/.local/bin/ask-resume"
# The headless version roll (agentctl-wave-roll and the release runbook call it).
NOTES_ROLL="$REPO_ROOT/.local/bin/notes-roll"
# The REAL agentctl, by path. `agentctl` on PATH is a stub (fleet.sh's mutation verbs are
# asserted through it), so a test of agentctl's own contract must not go through PATH.
AGENTCTL_BIN="$REPO_ROOT/.local/bin/agentctl"
# The shared lab-feed parser, same reason again. Its other consumer lives in the private
# overlay (lab-sync's regen-project-index.sh), so this suite is where the grammar is pinned.
LAB_FEED_LIB="$REPO_ROOT/.local/lib/lab-feed.sh"
# The shared markdown renderer every preview pane goes through, same reason again.
MD_RENDER_LIB="$REPO_ROOT/.local/lib/md-render.sh"
# The merge-proof gate. Its OTHER consumer is the private overlay's `ticket` CLI, so
# this suite is where the git-graph contract is pinned -- the private side has no bats
# tier of its own, and an unpinned gate is one nobody notices going soft.
MERGE_PROOF_LIB="$REPO_ROOT/.local/lib/agent-merge-proof.sh"
# The shared release-git lib (what shipped / what is waiting / what is open). Its other
# consumers are the private overlay's regen scripts, so -- like lab-feed.sh and the merge
# proof above -- this suite is the only place its contract is pinned.
GIT_RELEASE_LIB="$REPO_ROOT/.local/lib/git-release.sh"
# The shared AUTO-block splicer, same reason again.
MD_SPLICE_LIB="$REPO_ROOT/.local/lib/md-splice.sh"
# The chain event writer agent-queue, fleet-dispatch and agent-land share, same reason again.
CHAIN_EVENT_LIB="$REPO_ROOT/.local/lib/chain-event.sh"
# The plan checklist and `epic:` reader agent-queue, credit-backfill and fleet-sessions share, same reason again.
PLAN_PHASES_LIB="$REPO_ROOT/.local/lib/plan-phases.sh"
# The fleet worker roster wt and fleet-dispatch share. No suite reads the real roster: a test
# that wants workers writes its own inventory and points FLEET_INVENTORY at it.
FLEET_HOSTS_LIB="$REPO_ROOT/.local/lib/fleet-hosts.sh"
# The store resolver session-preflight sources: suites run a copy of the hook, whose own path
# reaches no .local/lib.
AGENT_STORE_LIB="$REPO_ROOT/.local/lib/agent-store.sh"
FLEET_INVENTORY=/nonexistent/fleet-inventory.yml
unset FLEET_HOSTS_JSON
export FLEET NOTES_ROLL STATUS_SH EDITOR_SH AGENT_ASK ASK_RESUME AGENTCTL_BIN LAB_FEED_LIB MD_RENDER_LIB MERGE_PROOF_LIB GIT_RELEASE_LIB MD_SPLICE_LIB CHAIN_EVENT_LIB PLAN_PHASES_LIB FLEET_HOSTS_LIB AGENT_STORE_LIB FLEET_INVENTORY

# store-sync --bg forks with setsid, out of the test's process tree, so a fork outlives its bats run
# (ar-4050): every sync runs in the foreground, and store_sync.bats tests the fork with =0. A suite
# started under a write hook's sync must still start the hook it tests.
export STORE_SYNC_FG=1
unset AGENT_STORE_HOOK

# The settings registry is private (~/.config/agentctl/settings.json, absent in CI), and claude-acct,
# fleet-dispatch and token-expiry stop without it: every suite reads the public fixture copy, which
# settings_registry.bats keeps equal to the private file. Overrides and history default under HOME,
# so a suite that calls sandbox_home writes them inside $SANDBOX.
export SETTINGS_REGISTRY="$TESTS_DIR/fixtures/settings/settings.json"
# The stage registry (~/.config/agentctl/flow.json, private): `notes ingest record` refuses every chain write
# without it, so every suite reads the public fixture, which flow_registry.bats keeps equal to the private file.
export AGENT_FLOW_FILE="$TESTS_DIR/fixtures/flow/flow.json"
unset SETTINGS_OVERRIDES SETTINGS_HISTORY SETTINGS_NOW

# sandbox_worlds -- the manifests the fleet scripts ask `tmux-world` about: agents on lab, the
# human's dotfiles on hub. A test of routing itself writes its own.
sandbox_worlds() {
  mkdir -p "$HOME/.config/tmux-servers"
  echo '@agents' > "$HOME/.config/tmux-servers/lab.conf"
  echo 'dotfiles ~/.dotfiles' > "$HOME/.config/tmux-servers/hub.conf"
}

# sandbox_fleet [--self] [<worker> [<rc>]] -- the fleet roster and the one ssh stub every test of a verb
# that asks the workers (record, restore, an ask's live session) shares. The roster names one worker
# this machine (FLEET_HOST=state) never places or probes, idle-worker. ssh logs each call to calls.log
# and, by default, does not answer (255), so nothing leaves the sandbox.
# <worker> adds a worker at 192.0.2.40, the only address ssh reaches; --self also lists this machine
# (state), which a walk of the workers must skip. Without <rc> that worker runs the call as it would:
# the stubs there read and log to $SANDBOX/<worker>/, its own fixture, and it does not answer while
# $SANDBOX/<worker>/down exists, empty for every call, or holding a word for only the calls that
# carry it. With <rc> it prints "did its own" and exits <rc>. Rerun it to change the worker or <rc>.
sandbox_fleet() {
  local self='' w rc
  [ "${1:-}" != --self ] || { self=1; shift; }
  w="${1:-}" rc="${2:-}"
  export FLEET_HOST=state FLEET_INVENTORY="$SANDBOX/inventory.yml"
  {
    printf 'all:\n  children:\n    fleet_workers:\n      hosts:\n        idle-worker:\n          fleet_place: false\n'
    [ -z "$w" ] || printf '        %s:\n          ansible_host: 192.0.2.40\n' "$w"
    [ -z "$self" ] || printf '        state:\n          fleet_place: false\n'
  } > "$FLEET_INVENTORY"
  {
    echo '#!/usr/bin/env bash'
    echo 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"'
    echo '[[ "$*" == *192.0.2.40* ]] || exit 255'
    if [ -n "$rc" ]; then
      printf "echo 'did its own'; exit %s\n" "$rc"
    elif [ -n "$w" ]; then
      mkdir -p "$SANDBOX/$w"
      printf 'down=%q/down; fix=%q\n' "$SANDBOX/$w" "$SANDBOX/$w"
      echo '[ ! -f "$down" ] || { w=$(cat "$down"); [ -n "$w" ] && [[ "$*" != *"$w"* ]]; } || exit 255'
      echo 'NOTES_FIXTURE=$fix eval "${@: -1}"'
    fi
  } > "$SANDBOX/bin/ssh"
  chmod +x "$SANDBOX/bin/ssh"
  unset FLEET_HOSTS_JSON
}

# dispatch_conf KEY=VALUE... -> the sandbox's fleet-dispatch conf: these lines over the fixture's (the
# loader keeps a key's first line)
dispatch_conf() { { printf '%s\n' "$@"; cat "$TESTS_DIR/fixtures/fleet-dispatch.conf"; } > "$DISPATCH_CONF"; }

# sandbox_tool_files -> the files tools read config from or write side files to, inside $SANDBOX
sandbox_tool_files() {
  # Detach from node_exporter's textfile directory: fleet-sessions, fleet-bench and day-log
  # publish there as a side effect, and on the workstation it exists. A test that wants the
  # files makes this directory itself.
  export PROM_TEXTFILE_DIR="$SANDBOX/textfile"
  # fleet-bench answers kpi, rules and ledger from its last run (kept.sh), while a test changes the fixtures between two
  # reads: every read runs now, and a test of a kept read turns it on for its own case.
  export BENCH_KEPT_MAX_S=0
  # fleet-dispatch reads its tuning from DISPATCH_CONF and exits 78 on a missing key, holding no
  # default of its own: every suite runs on the fixture conf, and a test changes a key with dispatch_conf.
  export DISPATCH_CONF="$SANDBOX/fleet-dispatch.conf"
  cp "$TESTS_DIR/fixtures/fleet-dispatch.conf" "$DISPATCH_CONF"
  # The off list and the project shares are the project pages' tags (`notes projects --switches`): no tag in a sandbox,
  # and a test of the read sets its own DISPATCH_SWITCHES_CMD.
  export DISPATCH_SWITCHES_CMD=true
  # Its tier-3 regexes are data in classes.json (load_tier3_policy exits 78 without them), and the sandbox HOME holds none: the repo's
  # tier3 section, its `on` and its class mix (the defaults of the classes.* settings, so `settings --json` reads them) alone,
  # so the idle_pool knob stays off unless a test turns it on.
  export DISPATCH_CLASSES="$SANDBOX/classes.json"
  jq '{tier3, on, window_days, starve_days, classes}' "$REPO_ROOT/.config/fleet-dispatch/classes.json" >"$DISPATCH_CLASSES"
  # agentctl reads the lanes a conf's LANE= may name from lanes.tsv (private, so absent in CI).
  export AGENTCTL_LANES_FILE="$SANDBOX/lanes.tsv"
  cp "$TESTS_DIR/fixtures/lanes.tsv" "$AGENTCTL_LANES_FILE"
  # hub-figure (a repo bin on PATH) keeps its cache in XDG_RUNTIME_DIR (the sandbox's by now:
  # sandbox_detach_env ran first) and asks the host's `hub` when it is stale: a test with no hub-figure stub read the workstation's
  # live figure (agent_ask_judge.bats count --all printed 31, not ?). Point both inside the sandbox;
  # hub-figure test sets its own after sandbox_init, and a `hub` stub in $SANDBOX/bin is the one it asks.
  # Its card figures come from agent-web, opened only with the widget key in XDG_CONFIG_HOME, the
  # sandbox's, which holds none: they read ? unless a test writes a key and stubs curl.
  export HUB_FIGURE_CACHE="$SANDBOX/tmp/hub-figure.json" HUB_FIGURE_HUB="$SANDBOX/bin/hub"
}

# sandbox_home -> $HOME, the XDG homes and TMPDIR inside $SANDBOX
sandbox_home() {
  export HOME="$SANDBOX/home"
  # The exemptions table agent-queue and notes read: the fixture, never the live ~/.config/agentctl/admission.json.
  export AGENT_ADMISSION_FILE="$REPO_ROOT/tests/fixtures/admission/admission.json"
  # `notes ptask add|tag --why` reads the reason list from $HOME; the sandbox has none, so it reads the repo's.
  export NOTES_PRIORITY_REASONS="$REPO_ROOT/.config/inbox-triage/rules/priority-reasons.tsv"
  # HOME isolates ~/.gitconfig but not /etc/gitconfig. GitHub's runners ship one with
  # `filter.lfs.process`, which outranks a test's stubbed `filter.lfs.smudge`: the LFS
  # recycle fixture's submodule update failed there and the test passed by accident.
  export GIT_CONFIG_NOSYSTEM=1
  export TMPDIR="$SANDBOX/tmp"
  # A lib a test sources in-process runs with no entry point's scratch_open, and scratch_mktemp fails with no SCRATCH
  # (.local/lib/scratch.sh). Not exported: a tool a test runs as a process opens its own, as it does live.
  SCRATCH="$SANDBOX/scratch"
  mkdir -p "$SCRATCH"
  export XDG_CONFIG_HOME="$HOME/.config"
  export XDG_CACHE_HOME="$HOME/.cache"
  export XDG_DATA_HOME="$HOME/.local/share"
  # State too: tmx's places (Prefix+L) and wt's `new` lock both prefer XDG_STATE_HOME, and a desktop
  # session exports it pointing at the real ~/.local/state.
  export XDG_STATE_HOME="$HOME/.local/state"
  mkdir -p "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_DATA_HOME" "$HOME/.agent/asks"
}

# sandbox_real_tools -> the real tmux and fzf, resolved before the stub dir goes on PATH
sandbox_real_tools() {
  # Resolve the real binaries BEFORE the stub dir goes on PATH. The UI tier must drive a
  # genuine tmux server; `command tmux` is not enough, since `command` bypasses functions
  # and aliases but still honours PATH and would find the stub.
  REAL_TMUX="${REAL_TMUX:-$(command -v tmux || true)}"
  REAL_FZF="${REAL_FZF:-$(command -v fzf || true)}"
  export REAL_TMUX REAL_FZF
}

# sandbox_split_tool <tool> [shared] -> the real tool of a split folder (.local/src/<tool>/) in $SANDBOX: the folder copied to
# $SANDBOX/src/<tool> and $SANDBOX/bin/<tool> linking to its entry, the layout the repo has, so the entry finds its
# libs and its sibling tools in $SANDBOX/bin. A copy, never a link into the repo: a test that restubs it must not write through.
# A tool whose tracked .local/bin link points at a Rust front (.local/src/fleet/target/release/<tool>) gets that layout instead:
# the built front copied to $SANDBOX/src/fleet/target/release and $SANDBOX/bin/<tool> linking to it, so the front finds the
# copied entry as it finds the checkout's, and the entry's calls of "$SPLIT_BIN/<tool> store" reach the binary, not the bash.
sandbox_split_tool() {
  local front="fleet/target/release/$1"
  mkdir -p "$SANDBOX/src" "$SANDBOX/bin"
  rm -rf "${SANDBOX:?}/src/$1"
  # A tool that is Rust whole (agent-ask, ar-10168) has no folder: only its front is laid out.
  if [ -d "$REPO_ROOT/.local/src/$1" ]; then
    # Without the crate's cargo build dir: agent-core's target/ (about 240 MB) went into every test's sandbox and
    # filled the 8 GB /tmp tmpfs in one bats run (2026-12-20, ar-10898). The front is laid out from fleet's own target below.
    tar -C "$REPO_ROOT/.local/src" --exclude="$1/target" -cf - "$1" | tar -C "$SANDBOX/src" -xf -
    # A traced run (tests/run-bats.sh FN_TRACE) records a frame of the copy as the repo file it copies
    # (PICK_TRACE_COPIES, tests/helpers/fn-trace/hook.bash): without it a test that runs the copy reached no function in the map.
    if [ -n "${PICK_TRACE_DIR-}" ]; then
      local copy repo
      copy="$(cd "$SANDBOX/src/$1" && pwd -P)/" repo="$(cd "$REPO_ROOT/.local/src/$1" && pwd -P)/"
      case $'\n'"${PICK_TRACE_COPIES-}" in
        *$'\n'"$copy"$'\t'*) ;;
        *) export PICK_TRACE_COPIES="${PICK_TRACE_COPIES-}$copy"$'\t'"$repo"$'\n' ;;
      esac
    fi
  fi
  if [ "$(readlink "$REPO_ROOT/.local/bin/$1" 2>/dev/null)" = "../src/$front" ]; then
    mkdir -p "$SANDBOX/src/${front%/*}"
    if [ "${2:-}" = shared ] && [ ! -x "$REPO_ROOT/.local/src/$front" ]; then
      # No built front (a run that is not CI's: the overlay gate runs registry suites that never call
      # the tool). Setup must not need the build, a call of it must: the launcher fails loud, never falls back to the bash.
      rm -f "$SANDBOX/bin/$1"
      printf '#!/bin/sh\necho "%s: the Rust front is not built (cargo build --release -p fleet, in .local/src/fleet)" >&2\nexit 127\n' "$1" > "$SANDBOX/bin/$1"
      chmod +x "$SANDBOX/bin/$1"
    elif [ "${2:-}" = shared ] || [ ! -f "$REPO_ROOT/.local/src/$1/$1" ]; then
      # A tool that is Rust whole (agent-queue, P94) has no copied entry for its front to find, so it takes this path too,
      # even with a folder of docs: a per-test copy of its 6 MB front filled a 163-test shard's 1 GB /tmp (#6631).
      # Every sandboxed test runs this (sandbox_stubs) and a binary is about 1 MB, in a /tmp that is memory and
      # keeps each test's directory until the run ends (integ 3/6 ran it out at test 542): one copy a run, hard
      # linked into each sandbox. A hard link shares its inode, so $SANDBOX/bin/<tool> is a launcher of it, not a
      # link to it: a test that restubs the tool (`cat > $SANDBOX/bin/<tool>`) rewrites the launcher, never the binary.
      local master="${BATS_RUN_TMPDIR:-$SANDBOX}/front-$1"
      [ -x "$master" ] || { cp "$REPO_ROOT/.local/src/$front" "$master.$$" && mv -f "$master.$$" "$master"; }   # atomic: parallel jobs share the run dir
      ln -f "$master" "$SANDBOX/src/$front" 2>/dev/null || cp "$master" "$SANDBOX/src/$front"
      rm -f "$SANDBOX/bin/$1"
      printf '#!/bin/sh\nexec "%s/src/%s" "$@"\n' "$SANDBOX" "$front" > "$SANDBOX/bin/$1"
      chmod +x "$SANDBOX/bin/$1"
    else
      cp "$REPO_ROOT/.local/src/$front" "$SANDBOX/src/$front"
      ln -sfn "../src/$front" "$SANDBOX/bin/$1"
    fi
  else
    ln -sfn "../src/$1/$1" "$SANDBOX/bin/$1"
  fi
}

# sandbox_detach_env -> every inherited name a suite must not read as its own: tmux, agentctl, session, notify and transport state
sandbox_detach_env() {
  # Detach from any inherited tmux session. A test must never be able to address the server
  # its own runner happens to be sitting in.
  #
  # TMUX_TMPDIR is set as a third line of defence ONLY, and is explicitly NOT trusted:
  # tmux ignores it whenever $TMUX is set, and falls back to /tmp if the directory is
  # missing. Real isolation is the `-S` flag the ui tier's shim pins onto every call
  # (tmux_harness.bash), on a host that has no sessions to lose (tests/Dockerfile).
  unset TMUX TMUX_PANE
  export TMUX_TMPDIR="$SANDBOX/tmp"

  # The real registry, when a shell exports it, would beat the sandbox's $HOME and make
  # the resolver answer from this host's projects; a test that needs a map writes its own.
  unset PROJECT_MAP_FILE

  # Detach from any inherited agentctl identity, for the same reason and with a worse
  # blast radius: rewriting $HOME is NOT enough to isolate agentctl state.
  #
  # agentctl@.service exports both of these, and systemd expands %h at unit-load time, so
  # a runner unit carries a LITERAL absolute path. `agentctl` resolves
  # `${AGENTCTL_STATE:-$HOME/...}`, so the fallback the $HOME rewrite relies on never
  # fires. The assertions below read $AGENTCTL_STATE_DIR (sandboxed), while the forked
  # real binary writes production -- the suite passes from a terminal and corrupts live
  # state from inside a runner, which is why local runs never reproduced it.
  #
  # AGENTCTL_NAME is the worse half. A script that reports under
  # `--name "${AGENTCTL_NAME:-...}"` lands its fixtures on the SUPERVISING runner's own
  # row, and the fleet view renders them as real.
  unset AGENTCTL_STATE AGENTCTL_NAME

  # The suite runs from inside a Claude session, whose id, attended flag and dispatched queue
  # item would otherwise be read as the test's own: an attended post renders into the pane,
  # and agent-land lands on the item. With none of them (and no AGENT_CALLER_FAKE), the agent-panel stub reports the human at a terminal, so an agent-queue add is a hand start.
  unset CLAUDE_CODE_SESSION_ID CLAUDE_CODE_SESSION_ATTENDED AGENT_QUEUE_ITEM AGENT_QUEUE_SID CLAUDE_CODE_ENTRYPOINT AGENT_CALLER_FAKE AGENT_QUEUE_PULL

  # A suite run from a dispatched session (agentctl-run) also inherits AGENTCTL_MODEL, which
  # outranks the conf MODEL and the route's model. It is not a transport name, so the scrub.list
  # unset below is not for it.
  unset AGENTCTL_MODEL

  # A suite run from a fleet-shepherd pass inherits what its .pass.sh exports and what agentctl-run
  # exports for its agent: MODEL and HARNESS outrank the conf (agent_run_codex.bats read a Claude
  # model as Codex's), AGENTCTL_ACCOUNT and a Claude session's CLAUDE_CONFIG_DIR pick the account
  # (agent_run_route.bats), FLEET_SHEPHERD_HOLDER makes the lease the runner's (fleet_shepherd.bats),
  # AGENTCTL_AGENT names the caller in the call log, DIR and FILE point at live state, caps at the conf,
  # and SSH_AUTH_SOCK is the live ssh agent, which would let a test reach a real fleet worker.
  # sandbox_isolation.bats reads both launchers' exports, so a new one fails there until it is here; LANE comes from the
  # unit's EnvironmentFile conf, in no launcher, and turned fleet_dispatch's model-lane stub. A test that wants one sets it after sandbox_init.
  unset LANE MODEL HARNESS ROUTE DATA_CLASS AGENTCTL_ACCOUNT AGENTCTL_INBOX AGENTCTL_EXPLAIN CLAUDE_TELEMETRY_SERVICE \
    FLEET_SHEPHERD_DIR FLEET_STATE_FILE FLEET_SHEPHERD_HOLDER FLEET_SHEPHERD_LEASE_MIN CLAUDE_CONFIG_DIR BUDGET_CALL_USD BUDGET_DAY_USD MAX_CALLS_HOUR \
    AGENTCTL_AGENT AGENT_PROMPT AGENT_PROMPT_SHA AGENT_PROMPT_RENDERED AGENT_SCHEMA AGENT_MAX_TOKENS AGENT_TEMPERATURE AGENT_CALL_CONTEXT ROUTE_FROM \
    SSH_AUTH_SOCK

  # A suite run by a systemd unit (CI, a timer) inherits its INVOCATION_ID, and ask-resume reads
  # that as "detach through systemd-run", which would start a real transient scope.
  unset INVOCATION_ID

  # The host's XDG_RUNTIME_DIR holds its live user manager's socket, and `claude-acct scope` (every
  # claude launch) starts a real transient scope there when it finds one. The sandbox's has none, so a
  # launch runs unscoped; claude_acct.bats gives one a socket, with busctl stubbed.
  export XDG_RUNTIME_DIR="$SANDBOX/run"
  mkdir -p "$XDG_RUNTIME_DIR"

  # agent-queue's order ages a queued item from its ready time to the wall clock (AGENT_QUEUE_AGE_STEP),
  # and fixtures carry fixed past dates, so the date a suite runs would decide their order. Off for
  # every test; agent_queue_order.bats "ranks one tier higher" sets a step and a whole AGENT_QUEUE_NOW.
  export AGENT_QUEUE_AGE_STEP=0

  # A runner shell that exports NO_COLOR or PANEL_NO_COLOR would blank every palette the
  # colour fixtures assert on (md_render, panel_lib, questions_panel). A test that wants no
  # colour sets it itself, after sandbox_init.
  unset NO_COLOR PANEL_NO_COLOR

  # `agent-ask answer` runs the ask's resume command, which would start a real headless run, and
  # `agent-ask post` starts the answer judge, a real model call through agentctl-run. Both runners are
  # switched off for every test, by the settings override a person's `agentctl disable` writes, in a
  # sandbox file (sandbox_runner_on turns one back on: ask_resume.bats with agentctl-run stubbed,
  # agent_ask/common.bash with a fake judge command; a call that needs both on runs under
  # SETTINGS_OVERRIDES=/dev/null).
  export SETTINGS_OVERRIDES="$SANDBOX/settings-overrides"
  : > "$SETTINGS_OVERRIDES"
  sandbox_runner_off ask-judge
  sandbox_runner_off ask-resume

  # Detach from every real notification channel. agent-notify is stubbed below, but a few
  # subjects send on their own (watch-companion-loop curls NTFY_URL directly), and a Claude
  # session exports NTFY_URL to every tool subprocess, the Stop-hook suite included. The
  # display ones keep a subject from opening a real window or driving the real compositor.
  unset NTFY_URL NTFY_TOKEN DISPLAY WAYLAND_DISPLAY HYPRLAND_INSTANCE_SIGNATURE
  # Detach from the host's model transport: every name agentctl-run scrubs (an OPENAI_API_KEY in
  # the human's shell, say), so a subject sees the clean environment CI gives it.
  # shellcheck disable=SC2046
  unset $(awk '/^\[/ { s = ($0 == "[scrub]") } s && /^[A-Z_]+([[:space:]]|$)/ { print $1 }' "$REPO_ROOT/.local/src/agent-run/lib/scrub.list")
  # Detach from a sandboxed runner's lane keys (lib/sandbox.sh): a suite run inside one would
  # otherwise sandbox, or hand a real token to, every agentctl-run it tests.
  unset SANDBOX_PROFILE GH_TOKEN_FILE AGENTCTL_SANDBOX_DIR GH_TOKEN GITHUB_TOKEN
}

# sandbox_stubs -> stubs and the repo bins first on PATH
sandbox_stubs() {
  # Stub dir wins over anything real.
  export PATH="$SANDBOX/bin:$PATH"
  cp "$TESTS_DIR/helpers/stubs/"* "$SANDBOX/bin/"
  chmod +x "$SANDBOX/bin/"*

  # The REPO's own bins, on PATH. Not stubs -- the real scripts, which is the point:
  # subjects shell out to `agent-ask` by name, and its whole state lives under $HOME
  # (`ASKS_ROOT="$HOME/.agent/asks"`), which is already sandboxed. There is nothing to fake.
  # `settings` too: the real notes binary runs `settings get` by name (doctor's urgent bars), on the fixture
  # registry (SETTINGS_REGISTRY above) and the sandbox HOME's overrides. `forge-pr` and `fleet-host-run` too: the
  # agent-queue front runs them from its own checkout's bin (src/queue/glue.rs), here $SANDBOX/bin.
  #
  # Without this a developer's own `~/.local/bin` supplies `agent-ask` on a laptop and
  # nothing does on a clean runner: a false pass locally, a silent gap in CI.
  #
  # COPIED, never symlinked. A symlink here points back into the working tree, and a test
  # that overrides one of these with `cat > "$SANDBOX/bin/<x>"` (wave_start.bats does,
  # legitimately) writes straight THROUGH the link and truncates the real script in the
  # repo. That is a test suite silently editing its own subject.
  local b
  for b in ask-resume settings forge-pr fleet-host-run; do
    [ -f "$REPO_ROOT/.local/bin/$b" ] || continue
    cp "$REPO_ROOT/.local/bin/$b" "$SANDBOX/bin/$b"
    chmod +x "$SANDBOX/bin/$b"
  done
  # agent-ask is the built Rust front alone (no bash folder since ar-10168), as the repo has it.
  sandbox_split_tool agent-ask shared
  # agent-core is the shared verbs the bash libs call (proof, live sessions, transcripts, the state doc, the roster), found on PATH like agent-ask; project-name.sh calls the build beside it, so a test that deploys it links it from the repo rather than copying it.
  sandbox_split_tool agent-core shared

  # The copies source ../lib/*.sh and the registry resolver relative to themselves, which
  # in a copy is $SANDBOX/lib. Point both at the repo's own.
  ln -sfn "$REPO_ROOT/.local/lib" "$SANDBOX/lib"
  # And the panel palette, at ../src/tmux.
  mkdir -p "$SANDBOX/src" && ln -sfn "$REPO_ROOT/.local/src/tmux" "$SANDBOX/src/tmux"
  export PROJECT_NAME_LIB="$REPO_ROOT/.config/shared-hooks/project-name.sh"

  # The world resolver finds panel-lib beside itself, so it runs from the repo, not a copy.
  printf '#!/bin/sh\nexec "%s/.local/src/tmux/worlds.sh" "$@"\n' "$REPO_ROOT" > "$SANDBOX/bin/tmux-world"
  chmod +x "$SANDBOX/bin/tmux-world"
}

# sandbox_fixture <name> -> seeds the `notes` and `gh` stubs' fixture dir by copy
sandbox_fixture() {
  local fixture="${1:-basic}"
  # Fixture data the `notes` stub reads. Seeded by copy, never by running the real tool.
  export NOTES_FIXTURE="$SANDBOX/fixture"
  if [ -d "$TESTS_DIR/fixtures/$fixture" ]; then
    cp -r "$TESTS_DIR/fixtures/$fixture/." "$NOTES_FIXTURE/"
  fi
  : > "$NOTES_FIXTURE/calls.log"   # stub CLIs append every invocation here

  # The `gh` stub reads canned PR JSON from the SAME fixture dir, so its invocations land in
  # the one calls.log that assert_called reads. A second log would mean a test could assert
  # against gh calls while silently missing tmux ones, or the reverse.
  export GH_FIXTURE="$NOTES_FIXTURE"
  export RBW_FIXTURE="$NOTES_FIXTURE"
}

# sandbox_deployed -> the deployed lib links and the agentctl and watch state roots
sandbox_deployed() {
  # fleet.sh's four data roots. They already default under $HOME, so the HOME redirect in sandbox_home
  # relocates them for free; they are exported explicitly anyway so a test can point
  # one at an empty dir to exercise the "nothing here" branch without touching the others.
  # Mirror the DEPLOYED lib path. Several subjects source ~/.local/lib/*.sh directly
  # (agent-proof.sh has no env override and is sourced by five runners), and
  # sandbox_init rewrites $HOME -- so without this the source silently no-ops and a
  # test asserting on proof output sees an empty file rather than a failure.
  mkdir -p "$HOME/.local/lib"
  ln -sfn "$REPO_ROOT/.local/lib/agent-proof.sh" "$HOME/.local/lib/agent-proof.sh"
  ln -sfn "$REPO_ROOT/.local/lib/lab-feed.sh" "$HOME/.local/lib/lab-feed.sh"
  ln -sfn "$REPO_ROOT/.local/lib/md-render.sh" "$HOME/.local/lib/md-render.sh"
  ln -sfn "$REPO_ROOT/.local/lib/agent-merge-proof.sh" "$HOME/.local/lib/agent-merge-proof.sh"
  ln -sfn "$REPO_ROOT/.local/lib/git-release.sh" "$HOME/.local/lib/git-release.sh"
  ln -sfn "$REPO_ROOT/.local/lib/md-splice.sh" "$HOME/.local/lib/md-splice.sh"
  ln -sfn "$REPO_ROOT/.local/lib/plan-phases.sh" "$HOME/.local/lib/plan-phases.sh"

  export AGENTCTL_CONF_DIR="$HOME/.config/agentctl/agents"
  export AGENTCTL_STATE_DIR="$HOME/.local/state/agentctl"
  export WATCH_DIR="$HOME/.agent/watches"
  export WATCH_STATE_DIR="$HOME/.local/state/watch-companion"
  mkdir -p "$AGENTCTL_CONF_DIR" "$AGENTCTL_STATE_DIR" "$WATCH_DIR" "$WATCH_STATE_DIR"
}

# agent_conf_seed -> the conf lines (added only where a conf lacks the key) the real runner confs ship for the switches a script reads through
# agent-core settings get (settings.md). Opt in from a suite that runs one of those scripts: a conf in the sandbox's
# conf dir is a runner to agentctl, so sandbox_init writes none.
agent_conf_seed() {
  local a k v
  while read -r a k v; do
    grep -q "^$k=" "$AGENTCTL_CONF_DIR/$a.conf" 2>/dev/null || printf '%s=%s\n' "$k" "$v" >> "$AGENTCTL_CONF_DIR/$a.conf"
  done <<'SEED'
inbox-plan INBOX_PLAN_MAX 3
inbox-plan INBOX_PLAN_REVIEW_MAX 3
inbox-triage INBOX_SWEEP_QUIET 30
inbox-triage INBOX_TRIAGE_MAX 40
inbox-triage INBOX_VAGUE_ASK_DAYS 3
shepherd FLEET_SHEPHERD_GHOST_CANCEL 0
shepherd FLEET_SHEPHERD_DEBOUNCE_MIN 60
shepherd FLEET_SHEPHERD_UNHANDLED_MIN 60
shepherd FLEET_SHEPHERD_NUDGE_GAP_MIN 60
shepherd FLEET_SHEPHERD_STUCK_MIN 60
shepherd FLEET_SHEPHERD_BUDGET_S 12
shepherd FLEET_SHEPHERD_BUDGET_M 25
shepherd FLEET_SHEPHERD_BUDGET_L 50
shepherd FLEET_SHEPHERD_BUDGET_USD 25
SEED
}

# agent_conf_set AGENT KEY VALUE -> KEY=VALUE in the sandbox's conf for AGENT, replacing its line
agent_conf_set() {
  local f="$AGENTCTL_CONF_DIR/$1.conf"
  { grep -v "^$2=" "$f" 2>/dev/null || true; printf '%s=%s\n' "$2" "$3"; } > "$f.new" && mv "$f.new" "$f"
}

# sandbox_terminal -> deterministic terminal env
sandbox_terminal() {
  # Deterministic terminal env. fzf's own suite pins glyphs the same way so that
  # assertions never depend on upstream default cosmetics.
  export TERM=xterm-256color
  export LANG=C.UTF-8 LC_ALL=C.UTF-8
  # Quoted empties, not bare `PS1=` -- shellcheck reads the latter as a botched assignment
  # (SC1007) and it is genuinely ambiguous to a reader.
  export PS1='' PROMPT_COMMAND='' HISTFILE=''
  unset "${!FZF_@}" 2>/dev/null || true
  export FZF_DEFAULT_OPTS="--no-scrollbar --pointer='>' --marker='>'"
}

# sandbox_runner_off|sandbox_runner_on <id>: switch a runner off (a standing runner.<id>.ENABLED override) or back on, in
# this test's SETTINGS_OVERRIDES.
sandbox_runner_off() { sandbox_runner_on "$1"; printf 'runner.%s.ENABLED|no|0||sandbox\n' "$1" >> "$SETTINGS_OVERRIDES"; }
sandbox_runner_on() { { grep -v "^runner\.$1\.ENABLED|" "$SETTINGS_OVERRIDES" || true; } > "$SETTINGS_OVERRIDES.new"; mv -f "$SETTINGS_OVERRIDES.new" "$SETTINGS_OVERRIDES"; }

# sandbox_hold_runners [agent-hold set flag]...|sandbox_release_runners: set or release the runners hold (the stop for every
# machine's oneshot runners) through the real agent-hold, in this test's HOME.
sandbox_hold_runners() { "$REPO_ROOT/.local/bin/agent-hold" set runners --by test "$@" "hot box" >/dev/null; }
sandbox_release_runners() { "$REPO_ROOT/.local/bin/agent-hold" release runners >/dev/null; }

# sandbox_init [fixture-name]
# Builds $SANDBOX with an isolated HOME/TMPDIR, puts stubs first on PATH, and seeds
# fixture data by copy (never by running the real tool).
sandbox_init() {
  local fixture="${1:-basic}"

  # Resolved to its PHYSICAL path. On macOS $BATS_TEST_TMPDIR sits under /var/folders,
  # and /var is a symlink to /private/var — so the logical path a test registers in
  # project-map.json ("/var/...") never equals what `git rev-parse --git-common-dir`
  # hands the subject back ("/private/var/..."), and 8 project-name tests failed on the
  # exact-path lookup. `pwd -P` is a no-op on Linux, where /tmp is a real directory.
  SANDBOX="$(cd "${BATS_TEST_TMPDIR}" && pwd -P)/sb space"   # the space is intentional
  mkdir -p "$SANDBOX"/{home,tmp,bin,fixture}
  # No suite reaches the real fleet lease: fleet-dispatch's guard (lease_guard) reads this stub,
  # which says this machine holds it. A test of the guard sets FLEET_LEASE_STUB_RC and _OUT;
  # FLEET_LEASE_TOOLS_HOLDER names another holder of the tools lease ("none": no holder known), and
  # FLEET_LEASE_STUB_HOLDER the one `holder` prints for any other lease, and FLEET_LEASE_STUB_HOMES the
  # names `homes` prints, one a line;
  # tests/unit/fleet_lease.bats runs the real one by path.
  cat > "$SANDBOX/bin/fleet-lease" <<'EOF'
#!/usr/bin/env bash
if [ -n "${FLEET_LEASE_TOOLS_HOLDER:-}" ] && [[ " $* " == *" --lease tools "* ]]; then
  [ "$1" = holder ] || exit 1
  [ "$FLEET_LEASE_TOOLS_HOLDER" != none ] || exit 2
  echo "$FLEET_LEASE_TOOLS_HOLDER"; exit 0
fi
[ "$1" != holder ] || [ -z "${FLEET_LEASE_STUB_HOLDER:-}" ] || { echo "$FLEET_LEASE_STUB_HOLDER"; exit 0; }
[ "$1" != homes ] || { [ -z "${FLEET_LEASE_STUB_HOMES:-}" ] || printf '%s\n' $FLEET_LEASE_STUB_HOMES; exit 0; }
[ -z "${FLEET_LEASE_STUB_OUT:-}" ] || echo "$FLEET_LEASE_STUB_OUT" >&2
# tenure: held's answer plus, on the holder, the since-<lease> a test wrote, as the real one prints it
[ "$1" != tenure ] || [ "${FLEET_LEASE_STUB_RC:-0}" != 0 ] || cat "$HOME/.agent/.sync/since-$([ "${2:-}" = --lease ] && echo "$3" || echo fleet)" 2>/dev/null
exit "${FLEET_LEASE_STUB_RC:-0}"
EOF
  chmod +x "$SANDBOX/bin/fleet-lease"

  sandbox_home
  sandbox_real_tools
  sandbox_detach_env
  sandbox_tool_files
  sandbox_stubs
  sandbox_fixture "$fixture"
  sandbox_deployed
  sandbox_terminal
}

# seed_runner <name> [activity-line]
# A runner exists because its .conf exists — that is the whole roster contract fleet.sh
# enforces, so seeding one is exactly "drop a conf in".
seed_runner() {
  local name="$1" activity="${2:-}"
  printf 'NAME=%s\nKIND=oneshot\nLANE=observe\nDESCRIPTION=\047test runner\047\nEFFECT=none\nCOMMAND=/bin/true\n' "$name" > "$AGENTCTL_CONF_DIR/$name.conf"
  if [ -n "$activity" ]; then
    mkdir -p "$AGENTCTL_STATE_DIR/$name"
    printf '[2026-07-24T12:00:00-07:00] %s\n' "$activity" >> "$AGENTCTL_STATE_DIR/$name/activity.log"
  fi
}

# seed_status <name> <state> [project] [item] [updated-epoch]
# The runner status contract (agentctl `report`): key=value at <state>/<name>/status.
# Written here by hand rather than by shelling out to `agentctl report` on purpose -- a
# reader test must pin the FILE FORMAT, so it still fails if the writer stops honouring it.
seed_status() {
  local name="$1" state="$2" project="${3:-}" item="${4:-}" updated="${5:-}"
  mkdir -p "$AGENTCTL_STATE_DIR/$name"
  { printf 'state=%s\n' "$state"
    printf 'project=%s\n' "$project"
    printf 'item=%s\n' "$item"
    printf 'detail=\n'
    printf 'updated=%s\n' "${updated:-$(date +%s)}"
  } > "$AGENTCTL_STATE_DIR/$name/status"
}

# seed_watch <name> <state> [description] [lastrun-epoch]
seed_watch() {
  local name="$1" state="$2" desc="${3:-}" lastrun="${4:-}"
  { printf 'name: %s\n' "$name"
    [ -n "$desc" ] && printf 'description: %s\n' "$desc"
    printf 'probe: http\ninterval: 5m\n'
  } > "$WATCH_DIR/$name.yaml"
  printf '%s' "$state" > "$WATCH_STATE_DIR/$name.state"
  [ -n "$lastrun" ] && printf '%s' "$lastrun" > "$WATCH_STATE_DIR/$name.lastrun"
  return 0
}

# seed_watch_folded <name> <state> — a watch whose description is a YAML folded block.
# Several real manifests use `>-`; a naive one-line grep renders the literal ">-".
seed_watch_folded() {
  local name="$1" state="$2"
  cat > "$WATCH_DIR/$name.yaml" <<EOF
name: $name
description: >-
  first line of the folded description
  second line that must be joined
probe: http
interval: 5m
EOF
  printf '%s' "$state" > "$WATCH_STATE_DIR/$name.state"
}

# unix_sock <path> -- a bound AF_UNIX socket file at <path> that no process listens on: what a tmux
# server or the systemd user manager leaves for a reader that tests `-S`. One home for it (ar-4870).
unix_sock() { python3 -c 'import socket,sys; socket.socket(socket.AF_UNIX).bind(sys.argv[1])' "$1"; }

# fleet_field <type> <field-no> — the given field of every row of a type, ANSI stripped.
fleet_field() {
  "$FLEET" --list 2>/dev/null | awk -F'\t' -v t="$1" -v n="$2" '$1==t { print $n }' | strip_ansi
}

# gh_script / tmux_script [<body>] -- this test's own `gh` / `tmux`: the shared stub (helpers/stubs) sources
# <body> (or stdin, for a heredoc) in place of its canned answers. One stub on PATH, the behaviour a test
# needs is data in the fixture dir; never write a second gh or tmux into $SANDBOX/bin. A later call replaces
# the earlier body; `gh_script 'exit 1'` is "gh cannot answer". The body logs what its test asserts on.
# A body that sets STUB_FALLTHROUGH=1 runs first and the canned answers follow; it must not change shell state.
_stub_script() { local f="$1/$2.script"; shift 2; if [ $# -gt 0 ]; then printf '%s\n' "$1" > "$f"; else cat > "$f"; fi; chmod +x "$f"; }
gh_script() { _stub_script "${GH_FIXTURE:-$NOTES_FIXTURE}" gh "$@"; }
tmux_script() { _stub_script "$NOTES_FIXTURE" tmux "$@"; }

# ss_stub -> the shared `schedules-sync` stub (helpers/stubs), the one reader of the ledger and the PR store: SCHEDULES_SYNC
# points at it and its fixture dir is $SS_FIXTURE (default $GH_FIXTURE). Its header lists the ss.* files that answer a verb.
# ss_answer <name> <value> writes one (ss_answer prs.out '[]', ss_answer sync-prs.rc 3, ss_answer prs.o_r.err 'stale');
# ss_script <body> is a test's own behaviour, as gh_script, for what files cannot say.
ss_stub() {
  export SCHEDULES_SYNC="$SANDBOX/bin/schedules-sync" SS_FIXTURE="${SS_FIXTURE:-${GH_FIXTURE:-$NOTES_FIXTURE}}"
  mkdir -p "$SS_FIXTURE"
}
ss_answer() { ss_stub; printf '%s\n' "$2" > "$SS_FIXTURE/ss.$1"; }
ss_script() { ss_stub; _stub_script "$SS_FIXTURE" ss "$@"; }

# The log of stub CLI invocations, one shell-quoted command per line.
calls() { cat "$NOTES_FIXTURE/calls.log" 2>/dev/null; }

# assert_called <substring> -- a stub CLI was invoked with a matching command line
assert_called() {
  if ! grep -qF -- "$1" "$NOTES_FIXTURE/calls.log" 2>/dev/null; then
    {
      echo "expected a stub call matching: $1"
      echo "-- actual calls --"
      cat "$NOTES_FIXTURE/calls.log" 2>/dev/null
      echo "-----------------"
    } >&2
    return 1
  fi
}

# assert_called_soon <substring> -- assert_called for a call a backgrounded child makes after its caller returned
# (a peer's `nohup ... &` over the ssh stub): polls one cadence, ASSERT_CALLED_SOON_SECS (10s), because no event
# says when that child has run. assert_called reads the log once and loses that race on a loaded runner.
assert_called_soon() {
  local deadline=$((SECONDS + ${ASSERT_CALLED_SOON_SECS:-10}))
  while (( SECONDS < deadline )); do
    grep -qF -- "$1" "$NOTES_FIXTURE/calls.log" 2>/dev/null && return 0
    sleep 0.05
  done
  assert_called "$1"
}

# assert_not_called <substring>
assert_not_called() {
  if grep -qF -- "$1" "$NOTES_FIXTURE/calls.log" 2>/dev/null; then
    echo "unexpected stub call matching: $1" >&2
    return 1
  fi
}

# Strip SGR sequences before comparing. Panels colour rows inline, so raw comparison is
# unstable.
# Mirrors bats-core's own filter_control_sequences.
strip_ansi() { sed -E $'s,\x1b\\[[0-9;]*[a-zA-Z],,g'; }

# NOTE: deliberately no `field()` helper here -- agent-ask defines its own field(), and a
# sourced subject must never have its functions shadowed by the harness.

# legacy <slug> <header lines> <add args...> -- a queued item with a gate the queue no longer takes
# (agent-queue add files gated work on its board row): added clear, then given the header lines
# (legacy_hold). It stands for an item queued before G2, whose holds hold_for still reads.
# agent-queue is $AQ when the suite sets it, else the one on PATH.
legacy() {
  local s=$1 h=$2; shift 2
  "${AQ:-agent-queue}" add --slug "$s" "$@" >/dev/null || return
  legacy_hold "$s" "$h"
}

# legacy_hold <slug> <header lines> -- write the header lines (`after: x`, `tags: ...`, \n between)
# into the queued item's header, past the writers' checks (an item queued before them, or one no writer could write).
legacy_hold() {
  local f
  f="$(ls "${AGENT_QUEUE_DIR:-$HOME/.agent/queue}"/queued/*-"$1".md)" || return
  awk -v h="$2" '!d && $0 == "---" { print h; d = 1 } { print }' "$f" > "$f.new" && mv "$f.new" "$f"
}
