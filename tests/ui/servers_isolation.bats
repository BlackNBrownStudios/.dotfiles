#!/usr/bin/env bats
# Tier 3: servers.sh (on PATH as `tmx`) against REAL tmux servers.
#
# The first test in this file is the one that matters. servers.sh exists for exactly one
# safety property - "a single `tmux kill-server` takes out every session at once, because
# they share one process... splitting hub / lab into their own sockets makes that blast
# radius exactly one server wide" (servers.sh:11-16). That was a claim in a comment. Here it
# is an assertion.
#
# Isolation note: this file uses tmux_passthrough_shim, NOT the -S shim the other ui tests
# use. servers.sh manages several servers on several sockets and calls `tmux -L <name>`
# itself; pinning -S over the top would collapse every world onto one socket and make the
# subject untestable. Isolation is therefore $TMUX_TMPDIR (which servers.sh reads directly
# for SOCKET_DIR) plus the container - see the helper's comment for why that is sound here
# and nowhere else.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/tmux_harness'
  sandbox_init basic
  require_tmux || return 1

  TMX="$REPO_ROOT/.local/src/tmux/servers.sh"
  export TMUX_SERVERS_DIR="$SANDBOX/manifests"
  mkdir -p "$TMUX_SERVERS_DIR"

  # $MDIR is the directory manifest entries point at, and it is deliberately NOT under
  # $HOME. The manifest is whitespace-delimited and this sandbox's $HOME contains a space
  # on purpose ("sb space"), so `read -r name dir cmd` would split a path under it into
  # dir=".../sb" + cmd="space/home" -- a directory that does not exist. Real manifests name
  # space-free paths (see the same note at the `rows` test below).
  #
  # This only surfaced once the $HOME fallback was removed: every entry silently resolved
  # to $HOME instead, so the whole file was asserting sessions rooted somewhere it had not
  # asked for. An entry whose dir does not exist is now skipped, which is what makes one
  # manifest serve every machine.
  MDIR="$BATS_TEST_TMPDIR/manifest-dirs"
  mkdir -p "$MDIR"

  tmux_passthrough_shim
  # Names that cannot collide with the real hub/lab even if isolation ever regressed.
  SRV_A="batsalpha$$"
  SRV_B="batsbeta$$"
}

teardown() {
  tmux_kill_named "${SRV_A:-}" "${SRV_B:-}"
  return 0
}

# manifest <server> <line...> -- write a .conf for a server
manifest() {
  local srv="$1"; shift
  printf '%s\n' "$@" > "$TMUX_SERVERS_DIR/$srv.conf"
}

sessions_of() { "${REAL_TMUX}" -L "$1" list-sessions -F '#{session_name}' 2>/dev/null; }
server_alive() { "${REAL_TMUX}" -L "$1" has-session 2>/dev/null; }

# ── THE safety property ──────────────────────────────────────────────────────

@test "killing one server leaves the other completely untouched" {
  # This is the entire reason the server layer exists. If it ever regresses, a stray
  # kill-server reaches every session again - which is precisely how this repo's own test
  # suite destroyed live work before it was containerised.
  manifest "$SRV_A" "one $MDIR" "two $MDIR"
  manifest "$SRV_B" "three $MDIR" "four $MDIR"
  "$TMX" ensure "$SRV_A"
  "$TMX" ensure "$SRV_B"
  assert_equal "$(sessions_of "$SRV_A" | sort | tr '\n' ' ')" 'one two '
  assert_equal "$(sessions_of "$SRV_B" | sort | tr '\n' ' ')" 'four three '

  "${REAL_TMUX}" -L "$SRV_A" kill-server 2>/dev/null || true

  run server_alive "$SRV_A"; assert_failure   # the one we killed is gone
  run server_alive "$SRV_B"; assert_success   # the other is untouched
  assert_equal "$(sessions_of "$SRV_B" | sort | tr '\n' ' ')" 'four three '
}

@test "a session in one server is invisible from the other" {
  # The corollary the cockpit relies on: choose-tree is server-scoped by construction, so
  # Prefix+w in hub can never list lab's sessions.
  manifest "$SRV_A" "alpha-only $MDIR"
  manifest "$SRV_B" "beta-only $MDIR"
  "$TMX" ensure "$SRV_A"
  "$TMX" ensure "$SRV_B"
  run bash -c "'${REAL_TMUX}' -L '$SRV_A' list-sessions -F '#{session_name}'"
  assert_output --partial 'alpha-only'
  refute_output --partial 'beta-only'
}

# ── ensure: boot path and repair path are the same command ───────────────────

@test "ensure creates every session named in the manifest" {
  manifest "$SRV_A" "daily $MDIR" "dotfiles $MDIR" "config $MDIR"
  run "$TMX" ensure "$SRV_A"
  assert_success
  assert_equal "$(sessions_of "$SRV_A" | sort | tr '\n' ' ')" 'config daily dotfiles '
}

windows_of() { "${REAL_TMUX}" -L "$1" list-windows -t "=$2" -F '#{window_name}' 2>/dev/null; }

@test "a session:window line adds a named window to that session, not a session" {
  # hub.conf's `hub:board` line: the hub board lives beside the daily note.
  manifest "$SRV_A" "main $MDIR" "main:board $MDIR"
  run "$TMX" ensure "$SRV_A"
  assert_success
  assert_equal "$(sessions_of "$SRV_A" | tr '\n' ' ')" 'main '
  assert_equal "$(windows_of "$SRV_A" main | tr '\n' ' ')" "$(windows_of "$SRV_A" main | awk 'NR<=1') board "
}

@test "a window line is idempotent and rebuilds only a missing window" {
  manifest "$SRV_A" "main $MDIR" "main:board $MDIR"
  "$TMX" ensure "$SRV_A"
  run "$TMX" ensure "$SRV_A"
  assert_output --partial '0 created'
  assert_equal "$(windows_of "$SRV_A" main | grep -cx board)" 1
  "${REAL_TMUX}" -L "$SRV_A" kill-window -t 'main:board'
  run "$TMX" ensure "$SRV_A"
  assert_output --partial '1 created'
  assert_equal "$(windows_of "$SRV_A" main | grep -cx board)" 1
}

@test "a declared window renamed after creation is still found, not rebuilt" {
  # The zsh prompt hook renamed declared windows to the git branch, so ensure's by-name
  # lookup missed them and every Prefix i made another board. Identity is @tmx_window.
  manifest "$SRV_A" "main $MDIR" "main:board $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" rename-window -t 'main:board' feat/x
  run "$TMX" ensure "$SRV_A"
  assert_output --partial '0 created'
  assert_equal "$(windows_of "$SRV_A" main | wc -l | tr -d ' ')" 2
}

@test "a window line whose session is not declared is skipped, not invented" {
  manifest "$SRV_A" "main $MDIR" "ghost:board $MDIR"
  run "$TMX" ensure "$SRV_A"
  assert_success
  assert_output --partial '1 skipped'
  assert_equal "$(sessions_of "$SRV_A" | tr '\n' ' ')" 'main '
}

@test "ensure is idempotent: a second run creates nothing new" {
  manifest "$SRV_A" "one $MDIR" "two $MDIR"
  "$TMX" ensure "$SRV_A"
  local first; first="$(sessions_of "$SRV_A" | sort)"
  run "$TMX" ensure "$SRV_A"
  assert_success
  assert_output --partial '0 created'
  assert_equal "$(sessions_of "$SRV_A" | sort)" "$first"
}

@test "ensure rebuilds only the session that went missing" {
  # The repair path. It must never rename, move or kill the survivors.
  manifest "$SRV_A" "one $MDIR" "two $MDIR" "three $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" kill-session -t '=two'
  refute [ "$(sessions_of "$SRV_A" | grep -cx two)" = 1 ]
  run "$TMX" ensure "$SRV_A"
  assert_output --partial '1 created'
  assert_output --partial '2 already up'
  assert_equal "$(sessions_of "$SRV_A" | sort | tr '\n' ' ')" 'one three two '
}

# ── on demand: declared, not booted ──────────────────────────────────────────
#
# hub.conf's `?home-config`. The point is that closing it STICKS: every hop runs ensure,
# so a plain entry came straight back the next time you entered the world.

@test "ensure does not boot a ?name entry, and reports it as on demand" {
  manifest "$SRV_A" "main $MDIR" "?lazy $MDIR" "other $MDIR"
  run "$TMX" ensure "$SRV_A"
  assert_success
  assert_output --partial '2 created'
  assert_output --partial '1 on demand'
  assert_equal "$(sessions_of "$SRV_A" | sort | tr '\n' ' ')" 'main other '
}

@test "ensure <server> <name> wakes the on-demand session it names, and only that one" {
  manifest "$SRV_A" "main $MDIR" "?lazy $MDIR" "?sleepy $MDIR"
  run "$TMX" ensure "$SRV_A" lazy
  assert_success
  assert_equal "$(sessions_of "$SRV_A" | sort | tr '\n' ' ')" 'lazy main '
}

@test "a running on-demand session counts as up, and stays closed once closed" {
  manifest "$SRV_A" "main $MDIR" "?lazy $MDIR"
  "$TMX" ensure "$SRV_A" lazy
  run "$TMX" ensure "$SRV_A"
  assert_output --partial '2 already up'
  "${REAL_TMUX}" -L "$SRV_A" kill-session -t '=lazy'
  run "$TMX" ensure "$SRV_A"
  assert_output --partial '0 created'
  assert_equal "$(sessions_of "$SRV_A" | tr '\n' ' ')" 'main '
}

@test "ensure does not build a ?session:window line; naming the window builds it" {
  # hub.conf's `?hub:board`. Booted with the world, the board app ran unwatched on ctl-hel1,
  # where fleet-shepherd's `tmx ensure hub hub` boots hub for its pass window (ar-10215).
  manifest "$SRV_A" "main $MDIR" "?main:board $MDIR"
  run "$TMX" ensure "$SRV_A" main
  assert_success
  assert_output --partial '1 on demand'
  assert_equal "$(windows_of "$SRV_A" main | grep -cx board)" 0
  run "$TMX" ensure "$SRV_A" main:board
  assert_success
  assert_output --partial '1 created'
  assert_equal "$(windows_of "$SRV_A" main | grep -cx board)" 1
  run "$TMX" ensure "$SRV_A"
  assert_output --partial '0 created'
  assert_equal "$(windows_of "$SRV_A" main | grep -cx board)" 1
}

@test "land <server> <name> creates an on-demand session before attaching" {
  # The goto / Prefix+f path. Without it, landing on a closed ?name fell back to resume.
  manifest "$SRV_A" "main $MDIR" "?lazy $MDIR"
  "$TMX" ensure "$SRV_A"
  run "$TMX" land "$SRV_A" 'lazy'   # attach fails (no tty); ensure already ran
  assert_equal "$(sessions_of "$SRV_A" | sort | tr '\n' ' ')" 'lazy main '
}

@test "ensure reports counts so the repair path is observable" {
  manifest "$SRV_A" "one $MDIR" "two $MDIR"
  run "$TMX" ensure "$SRV_A"
  assert_output --partial '2 created'
  assert_output --partial '0 already up'
}

# ── manifest parsing ─────────────────────────────────────────────────────────

@test "a server with no manifest still boots one session named after it" {
  # Not an error: an ad-hoc server should be usable without declaring it first.
  run "$TMX" ensure "$SRV_A"
  assert_success
  assert_output --partial 'no manifest'
  assert_equal "$(sessions_of "$SRV_A")" "$SRV_A"
}

@test "manifest comments and blank lines are skipped, not turned into sessions" {
  manifest "$SRV_A" "# a comment" "" "real $MDIR" "# another"
  "$TMX" ensure "$SRV_A"
  assert_equal "$(sessions_of "$SRV_A" | sort | tr '\n' ' ')" 'real '
}

@test "a leading ~ in the manifest expands to \$HOME" {
  # Manifests are written with ~, which the shell never expands for us here.
  manifest "$SRV_A" "tilde ~"
  "$TMX" ensure "$SRV_A"
  assert_equal "$(sessions_of "$SRV_A")" 'tilde'
  # `tilde:` and NOT `=tilde` -- the `=` exact-match prefix is valid only for SESSION
  # targets; against a pane target tmux fails with "can't find pane" and returns nothing.
  # servers.sh:131 documents this trap for its own send-keys call, and this test walked
  # straight into it: the empty result read as "~ did not expand" rather than "bad target".
  run bash -c "'${REAL_TMUX}' -L '$SRV_A' display-message -p -t 'tilde:' '#{pane_current_path}'"
  assert_output "$HOME"
}

@test "a missing directory is SKIPPED, and does not cost the rest of the manifest" {
  # Two properties in one, and the second is why this test predates the first:
  #   1. A dir that does not exist means "this session is not for this machine" -- a
  #      manifest is identical everywhere and each host materialises its own subset.
  #      This used to fall back to $HOME, which created a junk session rooted at home
  #      on every machine lacking the repo (a `home-config` window on the Mac).
  #   2. One bad line still must not cost you every other session in the manifest.
  manifest "$SRV_A" "good $MDIR" "bad /no/such/dir/anywhere" "alsogood $MDIR"
  "$TMX" ensure "$SRV_A"
  assert_equal "$(sessions_of "$SRV_A" | sort | tr '\n' ' ')" 'alsogood good '
}

@test "a skipped entry is COUNTED, so a typo'd path cannot vanish silently" {
  # The whole risk of skipping over falling back is that a mistyped directory looks
  # identical to "not on this machine". The count is what keeps it visible.
  manifest "$SRV_A" "good $MDIR" "typo /no/such/dir/anywhere"
  run "$TMX" ensure "$SRV_A"
  assert_success
  assert_output --partial '1 created'
  assert_output --partial '1 skipped (no dir)'
}

@test "a manifest line with a name but no directory is skipped" {
  manifest "$SRV_A" "nodir" "withdir $MDIR"
  "$TMX" ensure "$SRV_A"
  assert_equal "$(sessions_of "$SRV_A" | sort | tr '\n' ' ')" 'withdir '
}

@test "a directory containing a space cannot be expressed, and is skipped not guessed" {
  # The format is whitespace-delimited, so `spaced /a b/c` parses as dir=/a + cmd=b/c.
  # That is a real limit and the README says so; what matters is that it now SKIPS rather
  # than silently rooting the session at $HOME, which is the behaviour that let a
  # not-for-this-machine entry look like it had worked.
  mkdir -p "$MDIR/has space"
  manifest "$SRV_A" "spaced $MDIR/has space" "fine $MDIR"
  run "$TMX" ensure "$SRV_A"
  assert_success
  assert_output --partial '1 skipped (no dir)'
  assert_equal "$(sessions_of "$SRV_A" | sort | tr '\n' ' ')" 'fine '
}

# ── ls ───────────────────────────────────────────────────────────────────────

@test "ls reports a session count for a running server" {
  manifest "$SRV_A" "one $MDIR" "two $MDIR"
  "$TMX" ensure "$SRV_A"
  run "$TMX" ls
  assert_success
  assert_output --partial "$SRV_A"
  assert_output --partial '2 session(s)'
}

@test "ls always offers the known servers, even when nothing is running" {
  # hub and lab are seeded unconditionally - offered even with no manifest present,
  # which is why known_servers() does not gate the seed on the .conf being readable.
  run "$TMX" ls
  assert_success
  assert_output --partial 'hub'
  assert_output --partial 'lab'
  assert_output --partial '(not running)'
}

@test "a world is DISCOVERED from its manifest, with no code change" {
  # This is what makes a per-client world a config edit rather than a code change.
  # KNOWN_SERVERS used to be a hardcoded (hub lab), so every new world meant editing
  # servers.sh; dropping in a .conf has to be enough. Neither server here is running,
  # so this also pins that a discovered world is offered BEFORE it is ever started.
  manifest "$SRV_A" "one $MDIR"
  manifest "$SRV_B" "two $MDIR"
  run "$TMX" ls
  assert_success
  assert_output --partial "$SRV_A"
  assert_output --partial "$SRV_B"
  assert_output --partial '(not running)'
}

@test "ls reports a killed server as not running rather than keeping a stale count" {
  # A socket FILE can outlive its server, so ls must probe rather than trust the directory.
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  run "$TMX" ls; assert_output --partial '1 session(s)'
  "${REAL_TMUX}" -L "$SRV_A" kill-server 2>/dev/null || true
  run "$TMX" ls
  refute_output --partial "$SRV_A               1 session(s)"
}

# ── rows: the cross-server view (prefix P) ──────────────────────────
#
# `rows` is the data behind `pick`, split out from the fzf call precisely so it can be
# asserted without a terminal. Field layout is <server> <session> <window> <display>, and
# the window field is what distinguishes a session header row from a window row.

@test "rows reaches ACROSS servers - the one thing choose-tree cannot do" {
  # The whole point of the view. prefix w is server-scoped by construction, so a list containing BOTH worlds is the only new capability here.
  manifest "$SRV_A" "alpha-only $MDIR"
  manifest "$SRV_B" "beta-only $MDIR"
  "$TMX" ensure "$SRV_A"
  "$TMX" ensure "$SRV_B"
  run "$TMX" rows
  assert_success
  assert_output --partial 'alpha-only'
  assert_output --partial 'beta-only'
}

@test "rows emits a session header with an empty window field, and a row per window" {
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" new-window -t 'one:' 2>/dev/null

  # Header: third field empty. Window rows: third field is the index.
  run bash -c "'$TMX' rows | awk -F'\t' '\$2==\"one\" && \$3==\"\"' | wc -l"
  assert_output '1'
  run bash -c "'$TMX' rows | awk -F'\t' '\$2==\"one\" && \$3!=\"\"' | wc -l"
  assert_output '2'
}

@test "a window row carries what is actually running in it" {
  # The reason per-window rows are worth having: the row has to say something useful about
  # the window, not just repeat its number.
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" new-window -t 'one:' 2>/dev/null
  run bash -c "'$TMX' rows | awk -F'\t' '\$3!=\"\" {print \$4}'"
  assert_success
  assert_output --regexp '(bash|sh|zsh)'
}

@test "a session row explains itself: where it is and what is running in it" {
  # There is no preview pane, so the row IS the explanation. If it stops carrying the
  # path and the running command, the list goes back to being a wall of bare names.
  # Created directly rather than through the manifest: the manifest is whitespace
  # delimited, and this sandbox's $HOME deliberately contains a space, so a path under
  # it cannot be expressed there. Real manifests name space-free paths.
  mkdir -p "$HOME/where-i-am"
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" new-session -d -s explained -c "$HOME/where-i-am"

  run bash -c "'$TMX' rows | awk -F'\t' '\$2==\"explained\" && \$3==\"\" {print \$4}'"
  assert_success
  assert_output --partial '~/where-i-am'       # where, with $HOME collapsed to ~
  assert_output --regexp '(bash|sh|zsh)'       # what is running
}

@test "a favourite session's row leads with a star, and a plain one keeps its indent" {
  manifest "$SRV_A" "one $MDIR" "two $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" set-option -t one @fav 1
  run bash -c "'$TMX' rows | awk -F'\t' '\$2==\"one\" && \$3==\"\" {print \$4}'"
  assert_output --regexp $'^\u2605 one '
  run bash -c "'$TMX' rows | awk -F'\t' '\$2==\"two\" && \$3==\"\" {print \$4}'"
  assert_output --regexp '^  two '
}

@test "rows offers the server itself, so one list also replaces the server picker" {
  # A server row is the only row with BOTH the session and window fields empty; that is
  # what tells pick to treat it as a world rather than a session.
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  run bash -c "'$TMX' rows | awk -F'\t' '\$1==\"$SRV_A\" && \$2==\"\" && \$3==\"\"' | wc -l"
  assert_output '1'
}

@test "the picker opens collapsed to the worlds, and opening one shows its sessions" {
  # One picker answers both "which world" and "where is that window": collapsed it is the
  # compact view, open it is the full one. Neither may quietly vanish.
  manifest "$SRV_A" "one $MDIR" "two $MDIR"
  "$TMX" ensure "$SRV_A"
  export TMX_PICK_DIR="$BATS_TEST_TMPDIR/pick"
  mkdir -p "$TMX_PICK_DIR"
  "$TMX" rows > "$TMX_PICK_DIR/rows"
  : > "$TMX_PICK_DIR/open"

  run bash -c "'$TMX' tree-rows | cut -f4"
  assert_success
  assert_output --partial "+ $SRV_A"
  refute_output --partial '  one'

  "$TMX" tree-fold "$SRV_A" >/dev/null
  run bash -c "'$TMX' tree-rows | cut -f4"
  assert_output --partial "- $SRV_A"
  assert_output --partial 'one'
  assert_output --partial 'two'
}

# ── rows: agent state and stranded sessions ──────────────────────────────────
#
# fleet_state writes the document fleet-sessions --write would: one session per target, all
# NEEDS and 480 minutes idle. Call it AFTER making sessions, since one newer than the
# document is not stranded yet.
fleet_state() {
  export FLEET_STATE_FILE="$BATS_TEST_TMPDIR/state.json"
  local age="${FLEET_AGE:-0}" unreadable="${FLEET_UNREADABLE:-[]}"
  printf '%s\n' "$@" | jq -R 'select(length > 0) | {target: ., bucket: "NEEDS", idle_min: 480}' \
    | jq -s --argjson e "$(( $(date +%s) - age ))" --argjson u "$unreadable" \
      '{generated_epoch: $e, unreadable: $u, sessions: .}' > "$FLEET_STATE_FILE"
}

@test "an undeclared session with no agent is stranded, and shows there only" {
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" new-session -d -s loose
  fleet_state

  run "$TMX" rows
  assert_success
  assert_output --partial 'STRANDED  1'
  assert_line --index 0 --partial 'STRANDED'
  assert_line --index 1 --partial 'loose'
  run bash -c "'$TMX' rows | awk -F'\t' '\$2==\"loose\"' | wc -l"
  assert_output '1'
}

@test "a stranded favourite keeps its star" {
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" new-session -d -s loose
  "${REAL_TMUX}" -L "$SRV_A" set-option -t loose @fav 1
  fleet_state
  run bash -c "'$TMX' rows | awk -F'\t' '\$2==\"loose\" {print \$4}'"
  assert_output --regexp $'^\u2605 .*loose.*stranded'
}

@test "a declared session with no agent is not stranded" {
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  fleet_state
  run "$TMX" rows
  assert_success
  refute_output --partial 'STRANDED'
}

@test "an undeclared session with an agent is not stranded, and reads as state and idle" {
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" new-session -d -s worker
  fleet_state "$SRV_A/worker:1" "$SRV_A/worker:0"

  run "$TMX" rows
  assert_success
  refute_output --partial 'STRANDED'
  assert_output --regexp 'worker +NEEDS +8h'
  assert_output --partial '1 need you'
}

@test "a session newer than the fleet state is not stranded yet" {
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" new-session -d -s fresh
  FLEET_AGE=30 fleet_state
  run "$TMX" rows
  assert_success
  refute_output --partial 'STRANDED'
}

@test "stale fleet state marks nothing stranded, and says so" {
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" new-session -d -s loose
  FLEET_AGE=3600 fleet_state
  run "$TMX" rows
  assert_success
  refute_output --partial 'STRANDED'
  assert_output --partial 'fleet state is old'
}

@test "a pass that could not read agent-panel marks nothing stranded" {
  # Its session list is empty rather than true, so every agent would read as stranded.
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" new-session -d -s loose
  FLEET_UNREADABLE='["agent-panel"]' fleet_state
  run "$TMX" rows
  assert_success
  refute_output --partial 'STRANDED'
  assert_output --partial 'fleet state is old'
}

@test "a live server with no manifest is stranded" {
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_B" new-session -d -s orphan
  fleet_state "$SRV_A/one:1" "$SRV_A/one:0"
  run "$TMX" rows
  assert_success
  assert_output --partial 'STRANDED'
  assert_output --partial "$SRV_B  (no manifest)  stranded"
}

@test "a world that is down gets a row, targeting the server" {
  manifest "$SRV_A" "one $MDIR"
  run bash -c "'$TMX' rows | awk -F'\t' '\$1==\"$SRV_A\" && \$2==\"\" && \$3==\"\" {print \$4}'"
  assert_success
  assert_output --partial 'not running'
}

@test "a window with an empty name keeps its columns" {
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  # rename-window, not new-window -n '': tmux 3.7b ignores an empty -n and auto-names it.
  local w
  w=$("${REAL_TMUX}" -L "$SRV_A" new-window -t 'one:' -P -F '#{window_id}')
  "${REAL_TMUX}" -L "$SRV_A" rename-window -t "$w" ''
  "${REAL_TMUX}" -L "$SRV_A" select-pane -t "$w" -T 'the-title'
  run bash -c "'$TMX' rows | awk -F'\t' '\$3!=\"\" {print \$4}'"
  assert_success
  assert_output --regexp ' - +(bash|sh|zsh) +the-title'
}

@test "a long session name keeps its agent number and no row passes 80 columns" {
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" new-session -d -s freqtrade_trading_attempt-agent-2
  fleet_state "$SRV_A/one:1" "$SRV_A/one:0"
  run "$TMX" rows
  assert_success
  assert_output --partial '~pt-agent-2'
  run bash -c "'$TMX' rows | awk -F'\t' 'length(\$4) > 80' | wc -l"
  assert_output '0'
}

# ── land with an explicit target ─────────────────────────────────────────────
#
# `land` ends in `exec tmux attach`, which cannot succeed without a terminal - so these
# assert the side effect that happens BEFORE the attach. That is the whole of the new code
# path: resolve the picked row to a session, and select the picked window on the way in.

@test "land <session>:<window> selects that window before attaching" {
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  "${REAL_TMUX}" -L "$SRV_A" new-window -t 'one:' 2>/dev/null

  # Read the real indices back: base-index differs between configs.
  local first last
  first="$("${REAL_TMUX}" -L "$SRV_A" list-windows -t '=one' -F '#{window_index}' | awk 'NR<=1')"
  last="$("${REAL_TMUX}" -L "$SRV_A" list-windows -t '=one' -F '#{window_index}' | tail -1)"
  [ "$first" != "$last" ]                       # the fixture must actually have two
  "${REAL_TMUX}" -L "$SRV_A" select-window -t "one:$first" 2>/dev/null

  run "$TMX" land "$SRV_A" "one:$last"   # attach fails (no tty); select-window already ran
  run bash -c "'${REAL_TMUX}' -L '$SRV_A' display-message -p -t one '#{window_index}'"
  assert_output "$last"
}

@test "land falls back to resume when the picked session died since it was listed" {
  # A picker row is a snapshot. Landing on a session that has gone must not error out.
  manifest "$SRV_A" "one $MDIR"
  "$TMX" ensure "$SRV_A"
  run "$TMX" land "$SRV_A" 'vanished-session'
  refute_output --partial 'no server running'
  run server_alive "$SRV_A"; assert_success
}

# ── refusals ─────────────────────────────────────────────────────────────────
#
# NOTE: there is deliberately no "unknown verb" test here. In tmx a bare word IS a server
# name (`Verbs: <name> · ensure <name> · ls · ...`), so `tmx not-a-verb` is a valid request
# to hop to a server called not-a-verb - it creates one and calls `exec tmux attach`, which
# blocks forever with no terminal. Asserting a failure there would hang the suite, which is
# exactly what it did when first written.

@test "ensure with no server name refuses instead of guessing one" {
  run "$TMX" ensure
  assert_failure
  assert_output --partial 'needs a server name'
}

@test "ensure never leaves a half-built world when the name is missing" {
  run "$TMX" ensure
  assert_failure
  # No socket should have been created for an empty name.
  refute [ -S "${TMUX_TMPDIR}/tmux-$(id -u)/" ]
}

@test "pick on a fleet host opens a session named after it in \$HOME running fleet_host_run ssh" {
  sandbox_fleet razer
  tmux_passthrough_shim
  export TMX_SSH_SERVER="$SRV_A"
  printf '#!/bin/sh\ncat >/dev/null\nprintf "ssh:razer\\t\\t\\t  razer  (fleet ssh)\\t\\n"\n' > "$SANDBOX/bin/fzf"
  chmod +x "$SANDBOX/bin/fzf"

  run "$TMX" pick   # attach fails (no tty); the session was made before it
  "${REAL_TMUX}" -L "$SRV_A" has-session -t '=razer'
  run "${REAL_TMUX}" -L "$SRV_A" list-sessions -F '#{session_name} #{@tmx_ssh}'
  assert_line 'razer razer'
  run bash -c "'${REAL_TMUX}' -L '$SRV_A' display-message -p -t 'razer:' '#{pane_current_path}'"
  assert_output "$HOME"

  wait_until "grep -q 'ssh -t -o BatchMode=yes.*192\\.0\\.2\\.40' \"$NOTES_FIXTURE/calls.log\""
  run grep 'ssh -t -o BatchMode=yes' "$NOTES_FIXTURE/calls.log"
  assert_success
  assert_output --partial '192.0.2.40'
}
