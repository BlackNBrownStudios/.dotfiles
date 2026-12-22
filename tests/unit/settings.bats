#!/usr/bin/env bats
# settings and `agent-core settings`: a setting's value in force is a window in force now, else the standing
# override, else its default (the conf line, or the registry row's own), and `settings` is the one
# writer of the overrides. The registry types and bounds each key: a set checks both, a read the type.
# A window that ends falls back with no timer, so each case runs at a fixed clock (SETTINGS_NOW).

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  load '../helpers/settings_seed'
  sandbox_init basic
  export SETTINGS_OVERRIDES="$SANDBOX/overrides" SETTINGS_NOW=1800000000 TZ=UTC
  ST="$REPO_ROOT/.local/bin/settings"
  CONF="$REPO_ROOT/.config/claude-acct/pace.conf"
  DEFAULT=$(sed -n 's/^BURN_OVER_PCT=//p' "$CONF")
  # a suite run from an agent session would be one to `agent-core settings refusal`: each case sets the env it tests
  eval "$(agent-core settings shell)"
  unset $SETTINGS_AGENT_ENV
  seed_runner_confs
}

H=3600
K=pace.BURN_OVER_PCT
# hook_mode NAME and hook_report NAME TEXT, as a hook calls them: fail closed on deny, and never fail the hook
hook_mode() { agent-core settings hook-mode "$@" 2> /dev/null || echo deny; }
hook_report() { agent-core settings hook-report "$@" 2> /dev/null || true; }

@test "agent-core settings require: the value in force, or exit 1 with the reason when agent-core settings get has none" {
  assert_equal "$(agent-core settings require $K)" "$DEFAULT"
  run agent-core settings require not.a_setting
  assert_failure 1
  assert_output --partial 'no readable value for not.a_setting'
  printf '%s|junk|0||test\n' "$K" >> "$SETTINGS_OVERRIDES"
  run agent-core settings require $K
  assert_failure 1
}

@test "agent-core settings override KEY reads that key's row alone, and nothing for a key with no override" {
  printf '%s|100|0||test\n' "$K" >> "$SETTINGS_OVERRIDES"
  printf 'pace.OTHER_KEY|5|0||test\n' >> "$SETTINGS_OVERRIDES"
  assert_equal "$(agent-core settings override $K)" 100
  assert_equal "$(agent-core settings source $K)" override
  assert_equal "$(agent-core settings override not.a_setting)" ''
}

@test "agent-core settings get: a window in force beats the standing override, which beats the conf line; an ended window falls back by itself" {
  assert_equal "$(agent-core settings get $K)" "$DEFAULT"
  assert_equal "$(agent-core settings source $K)" default
  run "$ST" set $K 100
  assert_success
  assert_equal "$(agent-core settings get $K)" 100
  assert_equal "$(agent-core settings source $K)" override
  run "$ST" set $K 300 --until "@$((SETTINGS_NOW + 2 * H))"
  assert_success
  assert_equal "$(agent-core settings get $K)" 300
  assert_equal "$(agent-core settings source $K)" "window $((SETTINGS_NOW + 2 * H))"
  # a window ahead is not in force yet
  run "$ST" set $K 50 --from "@$((SETTINGS_NOW + 3 * H))" --until "@$((SETTINGS_NOW + 4 * H))"
  assert_success
  assert_equal "$(agent-core settings get $K)" 300
  SETTINGS_NOW=$((SETTINGS_NOW + 3 * H + 1)) && assert_equal "$(agent-core settings get $K)" 50
  # past both windows, with no write and no timer, the standing value is back
  SETTINGS_NOW=$((SETTINGS_NOW + 2 * H)) && assert_equal "$(agent-core settings get $K)" 100
  run "$ST" end $K
  assert_success
  assert_equal "$(agent-core settings get $K)" "$DEFAULT"
  # another key is untouched by any of it
  assert_equal "$(agent-core settings get pace.RESERVE_PCT)" "$(sed -n 's/^RESERVE_PCT=//p' "$CONF")"
  run "$ST" get pace.RESERVE_PCT
  assert_success
  assert_output "$(sed -n 's/^RESERVE_PCT=//p' "$CONF")"
}

@test "settings set refuses a key the registry lacks, a value not of its type or out of its bounds, and writes nothing" {
  run "$ST" set $K 100
  assert_success
  cp "$SETTINGS_OVERRIDES" "$SANDBOX/before"
  run "$ST" set NO_SUCH_KEY 5
  assert_failure 1
  assert_output --partial "'NO_SUCH_KEY' is not a setting in $SETTINGS_REGISTRY"
  run "$ST" set "$K=1" 5
  assert_failure 1
  run "$ST" set $K 3e2
  assert_failure 1
  assert_output --partial "$K takes a whole number, not '3e2'"
  # a leading zero is refused: a reader's bash arithmetic would take 08 as a bad octal, 010 as 8
  run "$ST" set $K 010
  assert_failure 1
  assert_output --partial "$K takes a whole number, not '010'"
  run "$ST" set $K -5
  assert_failure 1
  assert_output --partial "-5 is under $K's min of 0"
  run "$ST" set $K 1001
  assert_failure 1
  assert_output --partial "1001 is over $K's max of 1000 (its row in $SETTINGS_REGISTRY)"
  run "$ST" set dispatch.MAX_LOAD 4.5
  assert_failure 1
  assert_output --partial "over dispatch.MAX_LOAD's max of 4"
  # negative control: the refusals left the row as it was
  [ "$(cat "$SETTINGS_OVERRIDES")" = "$(cat "$SANDBOX/before")" ]
  [ "$(cat "$SANDBOX/before")" = "$K|100|$SETTINGS_NOW||hand" ]
  # every registry key is settable, a float one to a decimal; an accepted value replaces the row
  run "$ST" set $K 1000
  assert_success
  run "$ST" set dispatch.MAX_LOAD 0.09
  assert_success
  run cat "$SETTINGS_OVERRIDES"
  assert_output "$K|1000|$SETTINGS_NOW||hand
dispatch.MAX_LOAD|0.09|$SETTINGS_NOW||hand"
}

@test "a window must end in the future, after its start, within window_max_days, and overlap no other of its key" {
  days=$(jq '.window_max_days' "$SETTINGS_REGISTRY")
  run "$ST" set $K 300 --until "@$((SETTINGS_NOW - 1))"
  assert_failure 1
  assert_output --partial 'is not in the future'
  run "$ST" set $K 300 --from "@$((SETTINGS_NOW + 2 * H))" --until "@$((SETTINGS_NOW + H))"
  assert_failure 1
  assert_output --partial 'is not after the start'
  run "$ST" set $K 300 --until "@$((SETTINGS_NOW + days * 86400 + 1))"
  assert_failure 1
  assert_output --partial "longer than window_max_days ($days days, $SETTINGS_REGISTRY)"
  run "$ST" set $K 300 --until 'not a time'
  assert_failure 1
  assert_output --partial "cannot read the time 'not a time'"
  run "$ST" set $K 300 --from "@$SETTINGS_NOW"
  assert_failure 1
  assert_output --partial '--from needs --until or --for'
  run "$ST" set $K 300 --for 2h --until "@$((SETTINGS_NOW + H))"
  assert_failure 1
  assert_output --partial '--for and --until both end a window'
  run "$ST" set $K 300 --for 2x
  assert_failure 1
  assert_output --partial "--for takes <n>m, <n>h or <n>d, not '2x'"
  [ ! -s "$SETTINGS_OVERRIDES" ]
  # the cap itself is taken
  run "$ST" set $K 300 --until "@$((SETTINGS_NOW + days * 86400))"
  assert_success
  # one that overlaps is refused, one that starts where it ends is not
  run "$ST" set $K 50 --from "@$((SETTINGS_NOW + H))" --until "@$((SETTINGS_NOW + 2 * H))"
  assert_failure 1
  assert_output --partial "it overlaps the $K window 300"
  assert_output --partial "settings end $K @$SETTINGS_NOW"
  run "$ST" set $K 50 --from "@$((SETTINGS_NOW + days * 86400))" --for 90m
  assert_success
  run tail -n 1 "$SETTINGS_OVERRIDES"
  assert_output "$K|50|$((SETTINGS_NOW + days * 86400))|$((SETTINGS_NOW + days * 86400 + 90 * 60))|hand"
  [ "$(grep -c . "$SETTINGS_OVERRIDES")" = 2 ]
}

@test "settings end: a window in force ends now, one ahead is removed, and no FROM ends only the standing one" {
  "$ST" set $K 100
  "$ST" set $K 300 --until "@$((SETTINGS_NOW + H))"
  "$ST" set $K 50 --from "@$((SETTINGS_NOW + 2 * H))" --until "@$((SETTINGS_NOW + 3 * H))"
  run "$ST" end $K "@$SETTINGS_NOW"
  assert_success
  assert_output "$K: 100 now (override)"
  run "$ST" end $K "@$((SETTINGS_NOW + 2 * H))"
  assert_success
  run cat "$SETTINGS_OVERRIDES"
  assert_output "$K|100|$SETTINGS_NOW||hand"
  # a window that is not there, or has ended, is refused and the file is kept
  run "$ST" end $K "@$((SETTINGS_NOW + 9 * H))"
  assert_failure 1
  assert_output --partial 'has no window that starts at'
  run "$ST" end $K
  assert_success
  assert_output "$K: $DEFAULT now (default)"
  run "$ST" end $K
  assert_failure 1
  assert_output --partial "$K has no standing override"
  run "$ST" end pace.NO_SUCH_KEY
  assert_failure 1
  assert_output --partial "'pace.NO_SUCH_KEY' is not a setting"
}

@test "settings --json lists every registry key with its typed value, source, default and bounds, and the schedule with each row's state" {
  "$ST" set $K 100
  "$ST" set $K 300 --until "@$((SETTINGS_NOW + H))"
  "$ST" set $K 50 --from "@$((SETTINGS_NOW + 2 * H))" --until "@$((SETTINGS_NOW + 3 * H))"
  run --separate-stderr "$ST" --json
  assert_success
  assert_equal "$(jq '.settings | length' <<<"$output")" "$(jq '.settings | length' "$SETTINGS_REGISTRY")"
  assert_equal "$(jq -c ".settings[] | select(.key == \"$K\") | [.group, .type, .value, .source, .until, .default, .min, .max]" <<<"$output")" \
    "[\"pace\",\"int\",300,\"window\",$((SETTINGS_NOW + H)),$DEFAULT,0,1000]"
  assert_equal "$(jq -c '.settings[] | select(.key == "dispatch.MAX_LOAD") | [.type, .value, .source, .until]' <<<"$output")" \
    "[\"float\",$(sed -n 's/^DISPATCH_MAX_LOAD=//p' "$DISPATCH_CONF"),\"default\",null]"
  assert_equal "$(jq -c '[.now, .window_max_days]' <<<"$output")" "[$SETTINGS_NOW,$(jq '.window_max_days' "$SETTINGS_REGISTRY")]"
  assert_equal "$(jq -c '[.schedule[] | [.key, .value, .from, .until, .by, .state]]' <<<"$output")" \
    "[[\"$K\",100,$SETTINGS_NOW,null,\"hand\",\"shadowed\"],[\"$K\",300,$SETTINGS_NOW,$((SETTINGS_NOW + H)),\"hand\",\"in_force\"],[\"$K\",50,$((SETTINGS_NOW + 2 * H)),$((SETTINGS_NOW + 3 * H)),\"hand\",\"upcoming\"]]"
  # the text list says the same: the window and its end, the default and the range beside it
  run "$ST"
  assert_success
  assert_line --index 0 --regexp '^KEY +VALUE +SOURCE +DEFAULT +RANGE$'
  assert_line --regexp '^pace\.BURN_OVER_PCT +300 +window to [A-Z][a-z]{2} 15 09:00 +'"$DEFAULT"' +0 to 1000$'
  assert_line --regexp '^pace\.RESERVE_PCT +[0-9]+ +default +[0-9]+ +0 to 50$'
  # each window names the start that end takes, since the minute alone does not match one set from now
  assert_line "  $K 50 from $(date -d "@$((SETTINGS_NOW + 2 * H))" '+%a %d %H:%M') until $(date -d "@$((SETTINGS_NOW + 3 * H))" '+%a %d %H:%M'), by hand; settings end $K @$((SETTINGS_NOW + 2 * H))"
  # past the window the standing row is in force again, and the ended one is out of the schedule
  SETTINGS_NOW=$((SETTINGS_NOW + H)) run --separate-stderr "$ST" --json
  assert_equal "$(jq -c '[.schedule[] | .state]' <<<"$output")" '["in_force","upcoming"]'
}

@test "a malformed row stops agent-core settings get and names the file; settings end drops it, and a set from the hub records agent-web" {
  echo "$K|lots|0||hand" > "$SETTINGS_OVERRIDES"
  run --separate-stderr agent-core settings get $K
  assert_output ''
  [[ "$stderr" == *"a $K row in $SETTINGS_OVERRIDES is not key|value|from|until|by"* ]] || fail "$stderr"
  run --separate-stderr "$ST" --json
  assert_failure 1
  assert_equal "$(jq -c ".settings[] | select(.key == \"$K\") | [.value, .source]" <<<"$output")" '[null,"malformed"]'
  # the text list keeps its columns with the value empty
  run "$ST"
  assert_failure 1
  assert_line --regexp '^pace\.BURN_OVER_PCT +- +malformed +'"$DEFAULT"' +0 to 1000$'
  run "$ST" get $K
  assert_failure 1
  run "$ST" end $K
  assert_success
  assert_output --partial "dropped a malformed $K row"
  assert_equal "$(agent-core settings get $K)" "$DEFAULT"
  # the hub's runner sets AGENT_AUDITED to its own pid, the tool's parent; one inherited from
  # further up is a hand run
  AGENT_AUDITED=1 "$ST" set $K 100
  run cat "$SETTINGS_OVERRIDES"
  assert_output "$K|100|$SETTINGS_NOW||hand"
  AGENT_AUDITED=$BASHPID "$ST" set $K 200
  run cat "$SETTINGS_OVERRIDES"
  assert_output "$K|200|$SETTINGS_NOW||agent-web"
}

@test "a write prunes ended windows and replaces the file whole, leaving no temp file" {
  printf '%s|300|%s|%s|hand\n' "$K" "$((SETTINGS_NOW - 2 * H))" "$((SETTINGS_NOW - H))" > "$SETTINGS_OVERRIDES"
  assert_equal "$(agent-core settings get $K)" "$DEFAULT"
  "$ST" set $K 100
  run cat "$SETTINGS_OVERRIDES"
  assert_output "$K|100|$SETTINGS_NOW||hand"
  run find "$SANDBOX" -maxdepth 1 -name 'overrides.?*' ! -name 'overrides.lock'
  assert_output ''
}

@test "settings set pace.WAKE_SETTLE_MIN takes a whole number up to its max, never a decimal its readers would refuse" {
  run "$ST" set pace.WAKE_SETTLE_MIN 2.5
  assert_failure 1
  assert_output --partial "pace.WAKE_SETTLE_MIN takes a whole number, not '2.5'"
  run "$ST" set pace.WAKE_SETTLE_MIN 61
  assert_failure 1
  assert_output --partial "over pace.WAKE_SETTLE_MIN's max of 60"
  # negative control: the refusals wrote nothing; a whole value in range is taken
  [ ! -s "$SETTINGS_OVERRIDES" ]
  run "$ST" set pace.WAKE_SETTLE_MIN 6
  assert_success
  assert_equal "$(agent-core settings get pace.WAKE_SETTLE_MIN)" 6
}

@test "settings history lists each set and end of a key, oldest first, with who made it" {
  "$ST" set $K 100
  SETTINGS_NOW=$((SETTINGS_NOW + 60)) "$ST" set $K 300 --for 1h
  SETTINGS_NOW=$((SETTINGS_NOW + 120)) "$ST" end $K
  "$ST" set pace.RESERVE_PCT 5
  run --separate-stderr "$ST" history $K --json
  assert_success
  assert_equal "$(jq -c '[.[] | [.op, .value, .from, .until, .by]]' <<<"$output")" \
    "[[\"set\",\"100\",$SETTINGS_NOW,null,\"hand\"],[\"set\",\"300\",$((SETTINGS_NOW + 60)),$((SETTINGS_NOW + 60 + H)),\"hand\"],[\"end\",null,null,null,\"hand\"]]"
  run "$ST" history $K
  assert_success
  assert_line --index 0 --regexp ' set 100 standing, by hand$'
  assert_line --index 1 --regexp ' set 300 from .* until .*, by hand$'
  assert_line --index 2 --regexp ' end, by hand$'
  [ "${#lines[@]}" = 3 ]
  # no KEY: every key's sets and ends, oldest first, each line naming its key
  run --separate-stderr "$ST" history --json
  assert_success
  assert_equal "$(jq -c '[.[] | [.key, .op]]' <<<"$output")" \
    "[[\"$K\",\"set\"],[\"pace.RESERVE_PCT\",\"set\"],[\"$K\",\"set\"],[\"$K\",\"end\"]]"
  run "$ST" history
  assert_success
  assert_line --index 1 --regexp ' pace\.RESERVE_PCT set 5 standing, by hand$'
  [ "${#lines[@]}" = 4 ]
  # a key never set has nothing recorded
  rm -f "$SANDBOX/history.jsonl"
  run "$ST" history $K --json
  assert_success
  assert_output '[]'
}

@test "the registry types bool, enum and list keys, gives a row's own default, and a read checks the type but not the bounds" {
  jq '.settings += [{key: "t.FLAG", type: "bool", default: false}, {key: "t.MODE", type: "enum", values: ["fast", "slow"], default: "fast"},
      {key: "t.TAGS", type: "list", values: ["x", "y"], default: ["x"]}, {key: "t.COUNT", type: "int", min: 0, max: 5, default: 2}]' \
    "$SETTINGS_REGISTRY" > "$SANDBOX/settings.json"
  export SETTINGS_REGISTRY="$SANDBOX/settings.json"
  assert_equal "$(agent-core settings get t.FLAG)" false
  assert_equal "$(agent-core settings get t.TAGS)" x
  run "$ST" set t.FLAG yes
  assert_failure 1
  assert_output --partial "t.FLAG takes true or false, not 'yes'"
  run "$ST" set t.MODE medium
  assert_failure 1
  assert_output --partial "t.MODE takes one of fast, slow, not 'medium'"
  run "$ST" set t.TAGS x,z
  assert_failure 1
  assert_output --partial "t.TAGS takes a comma-separated list of x, y, not 'x,z'"
  # an empty list is refused, as an empty value of any type is: empty is what an unreadable read prints
  run "$ST" set t.TAGS ''
  assert_failure 1
  assert_output --partial "t.TAGS takes a comma-separated list of x, y, not ''"
  "$ST" set t.FLAG true
  "$ST" set t.MODE slow
  "$ST" set t.TAGS x,y
  run --separate-stderr "$ST" --json --group t
  assert_success
  assert_equal "$(jq -c '[.settings[] | [.key, .value, .default]]' <<<"$output")" \
    '[["t.FLAG",true,false],["t.MODE","slow","fast"],["t.TAGS",["x","y"],["x"]],["t.COUNT",2,2]]'
  assert_equal "$(jq -c '[.schedule[].key] | unique' <<<"$output")" '["t.FLAG","t.MODE","t.TAGS"]'
  # a bound tightened after a set never stops a reader: the read checks the type only
  echo "t.COUNT|9|$SETTINGS_NOW||hand" >> "$SETTINGS_OVERRIDES"
  assert_equal "$(agent-core settings get t.COUNT)" 9
  # negative control: a value of the wrong type stops it
  echo "t.MODE|medium|$SETTINGS_NOW|$((SETTINGS_NOW + H))|hand" >> "$SETTINGS_OVERRIDES"
  run --separate-stderr agent-core settings get t.MODE
  assert_output ''
  [[ "$stderr" == *"a t.MODE row in $SETTINGS_OVERRIDES is not key|value|from|until|by of its type"* ]] || fail "$stderr"
}

@test "an unreadable registry stops the list and every set with its path" {
  export SETTINGS_REGISTRY="$SANDBOX/no-registry.json"
  run "$ST"
  assert_failure 1
  assert_output --partial "cannot read the settings registry $SANDBOX/no-registry.json"
  run "$ST" set $K 100
  assert_failure 1
  assert_output --partial "cannot read the settings registry"
  [ ! -e "$SETTINGS_OVERRIDES" ]
  run --separate-stderr agent-core settings get $K
  assert_output ''
  [[ "$stderr" == *"cannot read the settings registry $SANDBOX/no-registry.json"* ]] || fail "$stderr"
}

@test "settings stale lists a standing override older than stale_days, never a window or a young one, and --json carries the number" {
  D=86400
  run "$ST" stale
  assert_success
  assert_output ''
  printf '%s\n' "pace.RESERVE_PCT|20|$((SETTINGS_NOW - 14 * D))||hand" "$K|300|$((SETTINGS_NOW - 15 * D - 60))||agent-web" \
    "pace.WAKE_SETTLE_MIN|30|$((SETTINGS_NOW - 30 * D))|$((SETTINGS_NOW + H))|hand" > "$SETTINGS_OVERRIDES"
  run "$ST" stale
  assert_failure 1
  # 14 days to the second is not over it; 15 is; a window of any age is not an override left standing
  assert_output --partial "$K 300: standing since"
  assert_output --partial "(15 days, over 14); settings promote $K folds it into its default, settings end $K drops it"
  refute_output --partial RESERVE_PCT
  refute_output --partial WAKE_SETTLE_MIN
  run "$ST" --json
  assert_success
  assert_equal "$(jq .stale_days <<<"$output")" 14
  run "$ST" stale extra
  assert_failure 2
  # negative control: ending it clears the trip
  run "$ST" end $K
  run "$ST" stale
  assert_success
}

@test "an override of a key the registry no longer has is listed by stale and ended by end; an unknown key with no override is still refused" {
  D=86400
  printf '%s\n' "queue.gone|100|$((SETTINGS_NOW - 20 * D))||hand" "queue.gone|5|$((SETTINGS_NOW - H))|$((SETTINGS_NOW + H))|hand" \
    "$K|300|$((SETTINGS_NOW - 20 * D))||hand" > "$SETTINGS_OVERRIDES"
  run "$ST" stale
  assert_failure 1
  assert_output --partial "$K 300: standing since"
  # an orphan is listed once, with end as its one way out: promote has no default to fold it into
  assert_output --partial "queue.gone 100: standing since $(date -d "@$((SETTINGS_NOW - 20 * D))" '+%a %d %H:%M'), but queue.gone is not in $SETTINGS_REGISTRY, so nothing reads it; settings end queue.gone drops it"
  assert_output --partial "queue.gone 5: a window from"
  assert_output --partial "settings end queue.gone @$((SETTINGS_NOW - H)) drops it"
  refute_output --partial "settings promote queue.gone"
  run "$ST" end queue.gone
  assert_success
  assert_output "queue.gone: ended; the registry has no such key, so nothing read it"
  run "$ST" end queue.gone "@$((SETTINGS_NOW - H))"
  assert_success
  run cat "$SETTINGS_OVERRIDES"
  assert_output "$K|300|$((SETTINGS_NOW - 20 * D))||hand"
  # each end is in the history, as an end of a registry key is
  run --separate-stderr "$ST" history --json
  assert_equal "$(jq -c '[.[] | select(.key == "queue.gone") | [.op, .from, .by]]' <<<"$output")" "[[\"end\",null,\"hand\"],[\"end\",$((SETTINGS_NOW - H)),\"hand\"]]"
  # and history reads the dropped key by name, as end and stale do (ar-8582)
  run --separate-stderr "$ST" history queue.gone --json
  assert_success
  assert_equal "$(jq -c '[.[] | [.key, .op]]' <<<"$output")" '[["queue.gone","end"],["queue.gone","end"]]'
  run "$ST" history queue.gone
  assert_success
  assert_line --index 0 --regexp ' end, by hand$'
  assert_line --index 1 --regexp ' end of the window from .*, by hand$'
  [ "${#lines[@]}" = 2 ]
  # a key neither the registry nor the history knows is still refused
  run "$ST" history queue.never
  assert_failure 1
  assert_output --partial "'queue.never' is not a setting"
  # with no row of it left, it is refused as any key the registry lacks
  run "$ST" end queue.gone
  assert_failure 1
  assert_output --partial "'queue.gone' is not a setting"
  # with no registry the stale override still prints, and the exit says no orphan could be told
  SETTINGS_REGISTRY="$SANDBOX/no-registry.json" run "$ST" stale
  assert_failure 2
  assert_output --partial "$K 300: standing since"
  assert_output --partial "cannot read the settings registry $SANDBOX/no-registry.json"
  # negative control: with the stale one ended too, nothing trips
  run "$ST" end $K
  run "$ST" stale
  assert_success
  assert_output ''
}

@test "settings why prints the comment block right above a key's conf line, says where it looked when there is none, and --json carries it" {
  export CLAUDE_ACCT_PACE_CONF="$SANDBOX/pace.conf"
  awk '/^BURN_OVER_PCT=/ { print "# an older note, cut off by the line under it"; print "UNRELATED=1"; print "# The human, 2026-12-07 (ask abc): 400 -> 500."; print "#"; print "#   Revisit in a week." } {print}' \
    "$CONF" > "$CLAUDE_ACCT_PACE_CONF"
  WHY=$'The human, 2026-12-07 (ask abc): 400 -> 500.\n\n  Revisit in a week.'
  run "$ST" why $K
  assert_success
  assert_output "$WHY"
  # RESERVE_PCT's line follows another key's, so it has no block of its own; a json conf holds no comment
  run "$ST" why pace.RESERVE_PCT
  assert_success
  assert_output "pace.RESERVE_PCT: no reason recorded in $CLAUDE_ACCT_PACE_CONF"
  run "$ST" why kinds.fix.enabled
  assert_success
  assert_output --regexp '^kinds\.fix\.enabled: no reason recorded in .*kinds\.json$'
  run "$ST" why pace.NO_SUCH_KEY
  assert_failure 1
  assert_output --partial "'pace.NO_SUCH_KEY' is not a setting"
  run --separate-stderr "$ST" --json
  assert_success
  assert_equal "$(jq -r ".settings[] | select(.key == \"$K\") | .why" <<<"$output")" "$WHY"
  assert_equal "$(jq -c '.settings[] | select(.key == "pace.RESERVE_PCT") | .why' <<<"$output")" null
}

# git_repo DIR NAME -> DIR, its files already there, as a checkout on main whose origin is the bare
# $SANDBOX/NAME.git, pushed
git_repo() {
  git init -q --bare -b main "$SANDBOX/$2.git"
  git init -q -b main "$1"
  git -C "$1" add -A
  git -C "$1" commit -qm seed
  git -C "$1" remote add origin "$SANDBOX/$2.git"
  git -C "$1" push -q origin main
}

# promote_env -> the git identity, a worktree root, no Forgejo host listed (so a repo is GitHub's), and the
# shared gh stub writing each call's directory and argv to its own file, $SANDBOX/gh/<n>
promote_env() {
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
  export SETTINGS_WORKTREES="$SANDBOX/wts" SO_FORGEJO_HOSTS=""
  mkdir -p "$SANDBOX/gh"
  gh_script "n=\$((\$(ls '$SANDBOX/gh' | wc -l) + 1)); { pwd; printf '%s\\n' \"\$@\"; } > '$SANDBOX/gh/'\$n; echo https://example.test/pr/\$n"
}

# promote_repo -> promote_env and a git checkout of the pace conf with a local origin (SETTINGS_REPO)
promote_repo() {
  promote_env
  PR="$SANDBOX/repo"
  mkdir -p "$PR/.config/claude-acct"
  cp "$CONF" "$PR/.config/claude-acct/pace.conf"
  git_repo "$PR" origin
  export SETTINGS_REPO="$PR"
}

# promote_split -> the two dotfiles repos in small: $SANDBOX/pub (SETTINGS_REPO) holds the registry's
# fixture, $SANDBOX/priv the registry (SETTINGS_REGISTRY) and the runner confs (AGENTCTL_CONF_DIR), the
# registry and fixture byte for byte the same
promote_split() {
  promote_env
  mkdir -p "$SANDBOX/pub/tests/fixtures/settings" "$SANDBOX/priv/.config/agentctl/agents"
  cp "$SETTINGS_REGISTRY" "$SANDBOX/pub/tests/fixtures/settings/settings.json"
  cp "$SETTINGS_REGISTRY" "$SANDBOX/priv/.config/agentctl/settings.json"
  cp "$AGENTCTL_CONF_DIR"/*.conf "$SANDBOX/priv/.config/agentctl/agents/"
  git_repo "$SANDBOX/pub" pub
  git_repo "$SANDBOX/priv" priv
  export SETTINGS_REPO="$SANDBOX/pub" SETTINGS_REGISTRY="$SANDBOX/priv/.config/agentctl/settings.json" AGENTCTL_CONF_DIR="$SANDBOX/priv/.config/agentctl/agents"
}

@test "settings promote cuts a PR that writes the standing override into the conf line, and its body ends the override on merge" {
  promote_repo
  run "$ST" set $K 777
  assert_success
  run --separate-stderr "$ST" promote $K --dry-run
  assert_success
  assert_output --partial "BURN_OVER_PCT=$DEFAULT -> BURN_OVER_PCT=777"
  # the scratch copy is gone with no exit trap left behind (one fired under set -u: "tmp: unbound variable")
  assert_equal "$stderr" ""
  [ ! -e "$SANDBOX/wts" ]
  run "$ST" promote $K
  assert_success
  assert_output --partial "in 1 PR(s), https://example.test/pr/1;"
  wt="$SANDBOX/wts/repo-promote-pace-burn-over-pct"
  assert_equal "$(sed -n 's/^BURN_OVER_PCT=//p' "$wt/.config/claude-acct/pace.conf")" 777
  # only that line changed, on a branch pushed to origin; the checkout the registry names is untouched
  assert_equal "$(git -C "$wt" diff --numstat origin/main HEAD | cut -f1,2)" "$(printf '1\t1')"
  git -C "$SANDBOX/origin.git" rev-parse --verify -q settings-promote-pace-burn-over-pct
  assert_equal "$(sed -n 's/^BURN_OVER_PCT=//p' "$PR/.config/claude-acct/pace.conf")" "$DEFAULT"
  grep -qx "After deploy: settings end $K" "$SANDBOX/gh/1"
  assert_equal "$(head -1 "$SANDBOX/gh/1")" "$wt"
  # the override is still in force until the PR merges
  assert_equal "$(agent-core settings get $K)" 777
  # a second promote of the same key names the open one
  run "$ST" promote $K
  assert_failure 1
  assert_output --partial "an earlier promote of $K is open"
}

@test "settings promote refuses a key with no standing override, one already at its default, a window, and a file in no checkout" {
  promote_repo
  run "$ST" promote $K
  assert_failure 1
  assert_output --partial "no standing override to promote"
  run "$ST" set $K "$DEFAULT"
  run "$ST" promote $K
  assert_failure 1
  assert_output --partial "already its default"
  run "$ST" set $K 5 --for 1h
  run "$ST" end $K
  run "$ST" set $K 5 --for 1h
  run "$ST" promote $K
  assert_failure 1
  assert_output --partial "no standing override to promote"
  run "$ST" promote NO_SUCH_KEY
  assert_failure 1
  assert_output --partial "is not a setting"
  jq '.settings += [{key: "t.COUNT", type: "int", min: 0, max: 5, default: 2}]' "$SETTINGS_REGISTRY" > "$SANDBOX/settings.json"
  export SETTINGS_REGISTRY="$SANDBOX/settings.json"
  run "$ST" set t.COUNT 4
  run "$ST" promote t.COUNT
  assert_failure 1
  assert_output --partial "$SANDBOX/settings.json is not in a git checkout, so there is no PR to cut"
  [ ! -e "$SANDBOX/wts" ]
}

# A runner group: one conf per runner id (`confs.runner.dir` + `file`), a row's default being that
# runner's conf line or, for a runner whose conf lacks it, the row's own.
runner_registry() {
  # one row a line, as in the real registry, so a promote can change a row in place
  sed '/^  "settings": \[$/r /dev/stdin' "$SETTINGS_REGISTRY" > "$SANDBOX/settings.json" <<'ROWS'
    {"key": "runner.alpha.BUDGET_DAY_USD", "type": "float", "min": 0, "max": 5000, "scope": "fleet", "conf": "runner", "label": "a", "reader": "t", "description": "t"},
    {"key": "runner.alpha.ENABLED", "type": "enum", "values": ["yes", "no"], "scope": "fleet", "default": "yes", "label": "a", "reader": "t", "description": "t"},
    {"key": "runner.beta.ENABLED", "type": "enum", "values": ["yes", "no"], "scope": "fleet", "conf": "runner", "label": "b", "reader": "t", "description": "t"},
ROWS
  export SETTINGS_REGISTRY="$SANDBOX/settings.json"
  mkdir -p "$AGENTCTL_CONF_DIR"
  printf 'NAME=alpha\nBUDGET_DAY_USD=12\n' > "$AGENTCTL_CONF_DIR/alpha.conf"
  printf 'NAME=beta\nENABLED=no\n' > "$AGENTCTL_CONF_DIR/beta.conf"
}

@test "a runner row reads the default from that runner's own conf, and an override lays over it" {
  runner_registry
  assert_equal "$(agent-core settings get runner.alpha.BUDGET_DAY_USD)" 12
  assert_equal "$(agent-core settings get runner.beta.ENABLED)" no
  assert_equal "$(agent-core settings get runner.alpha.ENABLED)" yes
  run "$ST" set runner.alpha.BUDGET_DAY_USD 30
  assert_success
  assert_equal "$(agent-core settings get runner.alpha.BUDGET_DAY_USD)" 30
  assert_equal "$(sed -n 's/^BUDGET_DAY_USD=//p' "$AGENTCTL_CONF_DIR/alpha.conf")" 12
  # negative control: a bound of the row still refuses
  run "$ST" set runner.alpha.BUDGET_DAY_USD 99999
  assert_failure 1
}

@test "agent-core settings override prints only a live override, and agent-core settings runner-enabled lays it over the conf's ENABLED" {
  runner_registry
  assert_equal "$(agent-core settings override runner.alpha.BUDGET_DAY_USD)" ''
  assert_equal "$(agent-core settings runner-enabled beta "$AGENTCTL_CONF_DIR/beta.conf")" no
  assert_equal "$(agent-core settings runner-enabled alpha "$AGENTCTL_CONF_DIR/alpha.conf")" yes
  assert_equal "$(agent-core settings runner-enabled nope /nonexistent)" yes
  "$ST" set runner.beta.ENABLED yes
  assert_equal "$(agent-core settings runner-enabled beta "$AGENTCTL_CONF_DIR/beta.conf")" yes
  echo "runner.alpha.ENABLED|maybe|$SETTINGS_NOW||hand" >> "$SETTINGS_OVERRIDES"
  assert_equal "$(agent-core settings runner-enabled alpha "$AGENTCTL_CONF_DIR/alpha.conf")" invalid
}

@test "settings env GROUP.ID exports each key of the runner that has a live override, and nothing else" {
  runner_registry
  run "$ST" env runner.alpha
  assert_success
  assert_output ''
  "$ST" set runner.alpha.BUDGET_DAY_USD 30
  run "$ST" env runner.alpha
  assert_success
  assert_output 'export BUDGET_DAY_USD=30'
  # a window counts while it is in force
  "$ST" set runner.alpha.ENABLED no --for 1h
  run "$ST" env runner.alpha
  assert_line 'export BUDGET_DAY_USD=30'
  assert_line 'export ENABLED=no'
  # another runner's override is not this one's
  run "$ST" env runner.beta
  assert_output ''
  # negative control: a malformed row stops it, naming the file
  echo "runner.alpha.BUDGET_DAY_USD|lots|$SETTINGS_NOW||hand" >> "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ST" env runner.alpha
  assert_failure 1
  [[ "$stderr" == *"$SETTINGS_OVERRIDES"* ]] || fail "$stderr"
}

@test "agent-core settings overrides lists a group's live overrides in registry order, and agent-core settings json-overlay lays them on a json conf as their types" {
  run agent-core settings overrides kinds
  assert_success
  assert_output ''
  printf 'kinds.feat.enabled|false|0||t\nclasses.on|false|0||t\nkinds.fix.enabled|false|%s|%s|t\n' "$((SETTINGS_NOW - H))" "$((SETTINGS_NOW + H))" > "$SETTINGS_OVERRIDES"
  run agent-core settings overrides kinds
  assert_success
  assert_output "$(printf 'kinds.fix.enabled\tfalse\nkinds.feat.enabled\tfalse')"
  run agent-core settings json-overlay kinds "$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  assert_success
  assert_equal "$(jq -c '[.feat.enabled, .fix.enabled, .perf.enabled, .feat.rank]' <<<"$output")" '[false,false,true,1]'
  assert_equal "$(agent-core settings get classes.on)" false
  assert_equal "$(agent-core settings source kinds.feat.enabled)" override
  assert_equal "$(agent-core settings default kinds.feat.enabled)" true
  # a malformed row of the group stops both, naming the row; another group's reads on
  printf 'kinds.feat.enabled|maybe|0||t\n' >> "$SETTINGS_OVERRIDES"
  run --separate-stderr agent-core settings json-overlay kinds "$REPO_ROOT/.config/fleet-dispatch/kinds.json"
  assert_failure 1
  [[ "$stderr" == *"a kinds.feat.enabled row in $SETTINGS_OVERRIDES"* ]] || fail "$stderr"
  run agent-core settings overrides classes
  assert_success
  assert_output "$(printf 'classes.on\tfalse')"
}

@test "a json row's path names an array element by its name: classes.<class>.share reads and overlays that class, workers.<name>.max_tier that worker" {
  local cl="$REPO_ROOT/.config/fleet-dispatch/classes.json" wk="$REPO_ROOT/.config/fleet-dispatch/workers.json"
  export DISPATCH_CLASSES="$cl" DISPATCH_WORKERS="$wk"
  assert_equal "$(agent-core settings conf-name classes.bug.share)" classes.bug.share
  assert_equal "$(agent-core settings default classes.bug.share)" "$(jq -r '.classes[] | select(.name == "bug") | .share' "$cl")"
  assert_equal "$(agent-core settings default classes.unity.min_live)" "$(jq -r '.classes[] | select(.name == "unity") | .min_live' "$cl")"
  assert_equal "$(agent-core settings default classes.window_days)" "$(jq -r .window_days "$cl")"
  assert_equal "$(agent-core settings default workers.board.max_tier)" "$(jq -r .board.max_tier "$wk")"
  printf 'classes.bug.share|44|0||t\nclasses.unity.min_live|0|0||t\nclasses.starve_days|2|0||t\nworkers.fleet.max_tier|3|0||t\n' > "$SETTINGS_OVERRIDES"
  run agent-core settings json-overlay classes "$cl"
  assert_success
  assert_equal "$(jq -c '[.starve_days, (.classes[] | select(.name == "bug") | .share), (.classes[] | select(.name == "unity") | .min_live), (.classes[] | select(.name == "requested") | .share)]' <<<"$output")" \
    "[2,44,0,$(jq '.classes[] | select(.name == "requested") | .share' "$cl")]"
  run agent-core settings json-overlay workers "$wk"
  assert_equal "$(jq -c '[.fleet.max_tier, .board.max_tier]' <<<"$output")" "[3,$(jq .board.max_tier "$wk")]"
  # the files stay as they were, and an override of a class the file lacks lays nothing (it never makes one)
  assert_equal "$(jq -r '.classes[] | select(.name == "bug") | .share' "$cl")" 15
  printf 'workers.ghost.max_tier|3|0||t\n' > "$SETTINGS_OVERRIDES"
  run jq -c 'has("ghost")' < <(agent-core settings json-overlay workers <(echo '{"fleet": {"max_tier": 1}}'))
  assert_output false
  # negative control: a share over its bound is refused at set time
  run "$ST" set classes.bug.share 101
  assert_failure
  # the mix needs starve_days inside window_days: a set that breaks the pair is refused, either way round
  : > "$SETTINGS_OVERRIDES"
  run "$ST" set classes.window_days 2
  assert_failure
  assert_output --partial "under classes.starve_days 3"
  run "$ST" set classes.starve_days 9
  assert_failure
  assert_output --partial "over classes.window_days 7"
  run "$ST" set classes.window_days 14
  assert_success
  run "$ST" set classes.starve_days 9
  assert_success
}

@test "a yaml conf row reads its default at its dot path, and settings overrides prints a group's live layer with each row's path and type" {
  assert_equal "$(agent-core settings default model.CODEX_FILL_TARGET)" 90
  assert_equal "$(agent-core settings get model.TRIAL_SHARE.sonnet)" 2
  assert_equal "$(agent-core settings get model.LANE_MODE)" auto
  assert_equal "$(agent-core settings conf-name model.CODEX_FILL_TARGET)" fill.codex:sol.target
  run --separate-stderr "$ST" overrides model
  assert_success
  assert_output ''
  printf 'model.TRIAL_SHARE.opus|5|0||t\nmodel.LANE_MODE|shadow|0||t\n' > "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ST" overrides model
  assert_success
  assert_output "$(printf 'model.LANE_MODE\tshadow\tmode\tenum\nmodel.TRIAL_SHARE.opus\t5\tlanes.opus.trial_share\tint')"
  # a malformed row of the group stops its reader, naming the row, as a bad conf line would
  printf 'model.CODEX_FILL_TARGET|lots|0||t\n' >> "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ST" overrides model
  assert_failure 1
  [[ "$stderr" == *"a model.CODEX_FILL_TARGET row in $SETTINGS_OVERRIDES"* ]] || fail "$stderr"
  run "$ST" overrides 'model; true'
  assert_failure
  # a yaml conf it cannot read is an empty default with one line naming the file, never a silent one
  rm "$HOME/.claude/skills/model-lane/lanes.yaml"
  run --separate-stderr agent-core settings default model.LANE_MODE
  assert_output ''
  [[ "$stderr" == *"cannot read the yaml conf $HOME/.claude/skills/model-lane/lanes.yaml"* ]] || fail "$stderr"
}

@test "settings promote refuses a yaml conf row, naming the file" {
  printf 'model.CODEX_FILL_TARGET|95|0||t\n' > "$SETTINGS_OVERRIDES"
  run "$ST" promote model.CODEX_FILL_TARGET --dry-run
  assert_failure
  assert_output --partial "a yaml conf, which promote does not write yet"
}

@test "a prefixed conf outside the repo names its line by prefix" {
  assert_equal "$(agent-core settings conf-name dispatch.FIX_TRIES)" DISPATCH_FIX_TRIES
  assert_equal "$(agent-core settings conf-name kinds.feat.enabled)" feat.enabled
  assert_equal "$(agent-core settings default dispatch.FIX_TRIES)" "$(sed -n 's/^DISPATCH_FIX_TRIES=//p' "$DISPATCH_CONF")"
  assert_equal "$(env -u DISPATCH_CONF agent-core settings conf-file dispatch.FIX_TRIES)" "$HOME/.config/agentctl/agents/fleet-dispatch.conf"
}

@test "settings promote of a json conf changes its one line, and refuses a layout with no one line to change" {
  promote_repo
  mkdir -p "$PR/.config/fleet-dispatch"
  cp "$REPO_ROOT/.config/fleet-dispatch/kinds.json" "$PR/.config/fleet-dispatch/kinds.json"
  git -C "$PR" add -A && git -C "$PR" commit -qm kinds && git -C "$PR" push -q origin main
  export DISPATCH_KINDS="$PR/.config/fleet-dispatch/kinds.json"
  run "$ST" set kinds.feat.enabled false
  assert_success
  run "$ST" promote kinds.feat.enabled --dry-run
  assert_success
  assert_line ".config/fleet-dispatch/kinds.json: .feat.enabled true -> false"
  run "$ST" promote kinds.feat.enabled
  assert_success
  wt="$SANDBOX/wts/repo-promote-kinds-feat-enabled"
  # one line changed, and the JSON is the old one with only that value set
  assert_equal "$(git -C "$wt" diff --numstat origin/main HEAD | cut -f1,2)" "$(printf '1\t1')"
  cmp <(jq -S '.feat.enabled = false' "$DISPATCH_KINDS") <(jq -S . "$wt/.config/fleet-dispatch/kinds.json")
  # negative control: the same file on one line has no line of its own for the value, so nothing is cut
  git -C "$PR" worktree remove --force "$wt" && git -C "$PR" branch -qD settings-promote-kinds-feat-enabled
  jq -c . "$DISPATCH_KINDS" > "$SANDBOX/k" && mv "$SANDBOX/k" "$DISPATCH_KINDS"
  git -C "$PR" commit -qam compact && git -C "$PR" push -q origin main
  run "$ST" promote kinds.feat.enabled
  assert_failure 1
  assert_output --partial "cannot promote kinds.feat.enabled in .config/fleet-dispatch/kinds.json: its line 1 has"
  [ ! -e "$wt" ]
}

@test "settings promote of a json row's path changes its class's line, and a field below its worker's key" {
  promote_repo
  mkdir -p "$PR/.config/fleet-dispatch"
  cp "$REPO_ROOT/.config/fleet-dispatch/classes.json" "$REPO_ROOT/.config/fleet-dispatch/workers.json" "$PR/.config/fleet-dispatch/"
  git -C "$PR" add -A && git -C "$PR" commit -qm json && git -C "$PR" push -q origin main
  export DISPATCH_CLASSES="$PR/.config/fleet-dispatch/classes.json" DISPATCH_WORKERS="$PR/.config/fleet-dispatch/workers.json"
  local k exp
  for k in "classes.unity.share 44 (.classes[] | select(.name == \"unity\") | .share) = 44" "workers.board.max_tier 1 .board.max_tier = 1"; do
    set -- $k; exp=${k#* * }
    run "$ST" set "$1" "$2"
    assert_success
    run "$ST" promote "$1"
    assert_success
    wt="$SANDBOX/wts/repo-promote-$(tr 'A-Z._' 'a-z--' <<< "$1")"
    assert_equal "$(git -C "$wt" diff --numstat origin/main HEAD | cut -f1,2)" "$(printf '1\t1')"
    cmp <(jq -S "$exp" "$PR/.config/fleet-dispatch/${1%%.*}.json") <(jq -S . "$wt/.config/fleet-dispatch/${1%%.*}.json")
  done
}

@test "settings promote of a registry default opens the fixture's PR and then the registry's, and only the last ends the override" {
  promote_split
  run "$ST" set land.REVIEW_SHARE 20
  assert_success
  run "$ST" promote land.REVIEW_SHARE --dry-run
  assert_success
  assert_line "tests/fixtures/settings/settings.json: land.REVIEW_SHARE default 10 -> 20"
  assert_line ".config/agentctl/settings.json: land.REVIEW_SHARE default 10 -> 20"
  run "$ST" promote land.REVIEW_SHARE
  assert_success
  assert_output --partial "in 2 PR(s), https://example.test/pr/1 https://example.test/pr/2;"
  pub="$SANDBOX/wts/pub-promote-land-review-share" priv="$SANDBOX/wts/priv-promote-land-review-share"
  assert_equal "$(head -1 "$SANDBOX/gh/1")" "$pub"
  assert_equal "$(head -1 "$SANDBOX/gh/2")" "$priv"
  for wt in "$pub" "$priv"; do
    assert_equal "$(git -C "$wt" diff --numstat origin/main HEAD | cut -f1,2)" "$(printf '1\t1')"
  done
  # the two halves stay byte for byte the same, with the new default
  cmp "$pub/tests/fixtures/settings/settings.json" "$priv/.config/agentctl/settings.json"
  assert_equal "$(jq '.settings[] | select(.key == "land.REVIEW_SHARE") | .default' "$priv/.config/agentctl/settings.json")" 20
  grep -q "branch settings-promote-land-review-share of priv" "$SANDBOX/gh/1"
  run grep -c "After deploy" "$SANDBOX/gh/1"
  assert_output 0
  grep -qx "After deploy: settings end land.REVIEW_SHARE" "$SANDBOX/gh/2"
  grep -q "It lands after https://example.test/pr/1" "$SANDBOX/gh/2"
}

@test "settings promote refuses a fixture that has drifted from the registry, before anything is cut" {
  promote_split
  run "$ST" set land.REVIEW_SHARE 20
  echo >> "$SANDBOX/pub/tests/fixtures/settings/settings.json"
  run "$ST" promote land.REVIEW_SHARE
  assert_failure 1
  assert_output --partial "is not $SETTINGS_REGISTRY byte for byte"
  [ ! -e "$SANDBOX/wts" ]
}

@test "an opts conf reads <name>.<opt> from the opt= token on the line named <name>, an override lays over it, and promote refuses it" {
  export CLAUDE_ACCT_SOURCES="$BATS_TEST_TMPDIR/sources"
  printf '# codex reserve=99 is a comment\ncodex codex ~/x reserve=15 priority=low\nnim litellm-key ~/y rpm=40 run_rpm=13\n' > "$CLAUDE_ACCT_SOURCES"
  assert_equal "$(agent-core settings conf-name source.codex.reserve)" codex.reserve
  assert_equal "$(agent-core settings conf-file source.codex.reserve)" "$CLAUDE_ACCT_SOURCES"
  assert_equal "$(agent-core settings default source.codex.reserve)" 15
  assert_equal "$(agent-core settings default source.nim.rpm)" 40
  # rpm= is not run_rpm=: a token matches only from its start
  sed -i 's/ rpm=40//' "$CLAUDE_ACCT_SOURCES"
  assert_equal "$(agent-core settings default source.nim.rpm)" ''
  "$ST" set source.codex.reserve 25
  assert_equal "$(agent-core settings get source.codex.reserve)" 25
  assert_equal "$(agent-core settings overrides source)" "$(printf 'source.codex.reserve\t25')"
  run "$ST" promote source.codex.reserve
  assert_failure 1
  assert_output --partial "a token on a line of"
}

@test "settings promote of a runner row's own default adds the conf line and turns the row to the conf" {
  runner_registry
  promote_split
  run "$ST" set runner.alpha.ENABLED no
  assert_success
  run "$ST" promote runner.alpha.ENABLED --dry-run
  assert_success
  assert_line ".config/agentctl/agents/alpha.conf: adds ENABLED=no (the line its readers fell back from, yes)"
  assert_line ".config/agentctl/settings.json: runner.alpha.ENABLED default yes -> conf runner"
  run "$ST" promote runner.alpha.ENABLED
  assert_success
  priv="$SANDBOX/wts/priv-promote-runner-alpha-enabled"
  assert_equal "$(tail -1 "$priv/.config/agentctl/agents/alpha.conf")" ENABLED=no
  assert_equal "$(jq -c '.settings[] | select(.key == "runner.alpha.ENABLED") | [.conf, has("default")]' "$priv/.config/agentctl/settings.json")" '["runner",false]'
  cmp "$SANDBOX/wts/pub-promote-runner-alpha-enabled/tests/fixtures/settings/settings.json" "$priv/.config/agentctl/settings.json"
  # the new line is what a reader takes, once the override ends
  AGENTCTL_CONF_DIR="$priv/.config/agentctl/agents" SETTINGS_REGISTRY="$priv/.config/agentctl/settings.json" SETTINGS_OVERRIDES=/dev/null \
    run agent-core settings get runner.alpha.ENABLED
  assert_output no
}

@test "a runner with a conf and no row: settings env exports its switch, and promote adds the conf line and touches no registry" {
  runner_registry
  printf 'NAME=gamma\n' > "$AGENTCTL_CONF_DIR/gamma.conf"
  promote_split
  run "$ST" set runner.gamma.ENABLED no
  assert_success
  run "$ST" env runner.gamma
  assert_output 'export ENABLED=no'
  run "$ST" promote runner.gamma.ENABLED --dry-run
  assert_success
  assert_line ".config/agentctl/agents/gamma.conf: adds ENABLED=no (the line its readers fell back from, yes)"
  refute_output --partial settings.json
}

@test "settings promote of a Forgejo repo's conf keeps the line's quotes and opens the PR through the Forgejo API" {
  promote_repo
  # the private repo's shape: its origin is on a listed Forgejo host, reached here through an ssh stub
  local fj="$SANDBOX/fj.git" d="$SANDBOX/fjrepo"
  mkdir -p "$d" "$SANDBOX/stubbin"
  sed 's/^DISPATCH_FIX_TRIES=.*/DISPATCH_FIX_TRIES="0"  # why/' "$REPO_ROOT/tests/fixtures/fleet-dispatch.conf" > "$d/fleet-dispatch.conf"
  printf '#!/usr/bin/env bash\nc=${!#}; c=${c%%%% *}; exec git "${c#git-}" "%s"\n' "$fj" > "$SANDBOX/stubbin/fj-ssh"
  printf '#!/bin/sh\ncat > /dev/null\nprintf "%%s\\n" "$@" > "%s/curl.args"\necho "{\\"html_url\\": \\"https://forge.test/o/fjrepo/pulls/7\\"}"\n' "$SANDBOX" > "$SANDBOX/stubbin/fj-curl"
  chmod +x "$SANDBOX/stubbin/fj-ssh" "$SANDBOX/stubbin/fj-curl"
  git init -q --bare -b main "$fj"
  git init -q -b main "$d"
  git -C "$d" add -A && git -C "$d" commit -qm seed
  git -C "$d" remote add origin ssh://git@forge.test/o/fjrepo.git
  export GIT_SSH="$SANDBOX/stubbin/fj-ssh" GIT_SSH_VARIANT=simple SO_FORGEJO_HOSTS=forge.test FORGEJO_TOKEN=t SO_CURL="$SANDBOX/stubbin/fj-curl" DISPATCH_CONF="$d/fleet-dispatch.conf"
  git -C "$d" push -q origin main
  run "$ST" set dispatch.FIX_TRIES 9
  assert_success
  run "$ST" promote dispatch.FIX_TRIES
  assert_success
  assert_output --partial "in 1 PR(s), https://forge.test/o/fjrepo/pulls/7;"
  wt="$SANDBOX/wts/fjrepo-promote-dispatch-fix-tries"
  grep -qx 'DISPATCH_FIX_TRIES="9"  # why' "$wt/fleet-dispatch.conf"
  git -C "$fj" rev-parse --verify -q settings-promote-dispatch-fix-tries
  # the PR went to the Forgejo pulls API of that repo, with the branch, base and After deploy line
  grep -qx "https://forge.test/api/v1/repos/o/fjrepo/pulls" "$SANDBOX/curl.args"
  body=$(grep -A1 -x -- --data-binary "$SANDBOX/curl.args" | tail -1)
  assert_equal "$(jq -r '[.head, .base] | join(" ")' <<<"$body")" "settings-promote-dispatch-fix-tries main"
  [[ "$(jq -r .body <<<"$body")" == *"After deploy: settings end dispatch.FIX_TRIES" ]]
  [ ! -e "$SANDBOX/gh/1" ]
}

@test "an agent session cannot set or end a who: human key; agent-web can, and an any key sets from the session" {
  # who: human (pace.* raises spend): refused from an agent session, named, logged, the file untouched
  CLAUDECODE=1 run --separate-stderr "$ST" set $K 300
  assert_failure 1
  [[ "$stderr" == *"$K is who: human, and this is an agent session (CLAUDECODE=1)"*"agent-web's Settings page"* ]] || fail "$stderr"
  [ ! -s "$SETTINGS_OVERRIDES" ]
  assert_equal "$(jq -c '[.op, .key, .value, .by]' "$SETTINGS_HISTORY")" "[\"refused\",\"$K\",\"300\",\"CLAUDECODE=1\"]"
  run "$ST" history $K
  assert_line --regexp 'refused set 300, by CLAUDECODE=1$'
  # each harness's marker is an agent session, a dispatched item included
  local v
  for v in $SETTINGS_AGENT_ENV; do
    ! env "$v=x" "$ST" set $K 300 2>/dev/null || fail "$v=x set $K"
  done
  # the hub's audited route is the human's: its set goes through from the same env, by agent-web
  CLAUDECODE=1 AGENT_AUDITED=$BASHPID "$ST" set $K 300
  run cat "$SETTINGS_OVERRIDES"
  assert_output "$K|300|$SETTINGS_NOW||agent-web"
  # an end is refused the same way, and the override stays
  CLAUDE_CODE_SESSION_ID=s1 run --separate-stderr "$ST" end $K
  assert_failure 1
  [[ "$stderr" == *"who: human"* ]] || fail "$stderr"
  assert_equal "$(agent-core settings get $K)" 300
  run "$ST" history $K
  assert_line --regexp 'refused end, by CLAUDE_CODE_SESSION_ID=s1$'
  # a hand run with no session env is the human at a terminal
  "$ST" end $K
  assert_equal "$(agent-core settings get $K)" "$DEFAULT"
  # a promote makes an override the default, so it is refused the same way
  CLAUDECODE=1 run --separate-stderr "$ST" promote $K --dry-run
  assert_failure 1
  [[ "$stderr" == *"$K is who: human"* ]] || fail "$stderr"
  # a malformed row is damage, not a choice: the session may drop it, so its readers resume
  echo "$K|nope|$SETTINGS_NOW||hand" > "$SETTINGS_OVERRIDES"
  CLAUDECODE=1 "$ST" end $K
  [ ! -s "$SETTINGS_OVERRIDES" ]
  # negative control: a who: any key sets from the agent session
  CLAUDECODE=1 run "$ST" set runner.ask-judge.ENABLED no
  assert_success
  assert_equal "$(agent-core settings get runner.ask-judge.ENABLED)" no
}

@test "a locked key is shown with its reason and file, and no one sets, ends or reads it" {
  local L=hook.release-guard.MODE file
  file=$(jq -r --arg k $L '.settings[] | select(.key == $k) | .file' "$SETTINGS_REGISTRY")
  # refused to the hub's audited route and to a hand run alike, naming the PR route
  # (no run: AGENT_AUDITED must be the pid of the tool's own parent)
  ! AGENT_AUDITED=$BASHPID "$ST" set $L off 2> "$SANDBOX/err" || fail "the hub set a locked key"
  stderr=$(< "$SANDBOX/err")
  [[ "$stderr" == *"$L is locked: "*"It changes only by a PR to $file (rule hook-release-guard)"* ]] || fail "$stderr"
  run --separate-stderr "$ST" end $L
  assert_failure 1
  [[ "$stderr" == *"$L is locked"* ]] || fail "$stderr"
  [ ! -s "$SETTINGS_OVERRIDES" ]
  assert_equal "$(jq -sc 'map([.op, .by])' "$SETTINGS_HISTORY")" '[["refused","agent-web"],["refused","hand"]]'
  run --separate-stderr agent-core settings get $L
  assert_output ''
  [[ "$stderr" == *"$L is locked"* ]] || fail "$stderr"
  # a hand-written row of a locked key is no override, and does not stop its group's readers
  printf '%s|off|%s||hand\n' $L "$SETTINGS_NOW" > "$SETTINGS_OVERRIDES"
  run agent-core settings overrides hook
  assert_success
  assert_output ''
  # the list shows it, without failing for the value it has none of
  rm "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ST" --json
  assert_success
  assert_equal "$(jq -c --arg k $L '.settings[] | select(.key == $k) | [.type, .value, .source, .who, .rule, .file, (.reason | length > 0)]' <<<"$output")" \
    "[\"locked\",null,\"locked\",null,\"hook-release-guard\",\"$file\",true]"
  assert_equal "$(jq -c '.settings[] | select(.key == "pace.RESERVE_PCT") | [.who, .rule]' <<<"$output")" '["human","settings-who-human"]'
  run "$ST"
  assert_success
  assert_line --regexp "^hook\.release-guard\.MODE +- +locked +- +PR to ${file//./\\.}$"
}

@test "agent-core settings covers takes a row of the name or under it, or a pending glob, and nothing else" {
  agent-core settings covers hook.release-guard
  agent-core settings covers hook.release-guard.MODE
  run ! agent-core settings covers hook.release
  run ! agent-core settings covers hook.no-such-guard
  local reg="$SANDBOX/settings.json"
  jq '.pending = ["hook.planted-*", "runner.*.SCHEDULE"]' "$SETTINGS_REGISTRY" > "$reg"
  SETTINGS_REGISTRY=$reg agent-core settings covers hook.planted-stop
  SETTINGS_REGISTRY=$reg agent-core settings covers runner.dream.SCHEDULE
  SETTINGS_REGISTRY=$reg run ! agent-core settings covers runner.dream.COMMAND
}

@test "settings kpi FILE: the file's name=value lines with each live kpi override laid over its line; a locked bar, a comment and a line of no row stay as written" {
  printf '# a comment\ncost_per_pr_max=4.0\ndup_pairs_max=0\nno_such_bar_max=3\n' > "$SANDBOX/kpi"
  run "$ST" kpi "$SANDBOX/kpi"
  assert_success
  assert_output "$(printf 'cost_per_pr_max=4.0\ndup_pairs_max=0\nno_such_bar_max=3')"
  printf 'kpi.cost_per_pr_max|9|0||t\nkpi.chain_drift_max|99|0||t\n' > "$SETTINGS_OVERRIDES"
  run "$ST" kpi "$SANDBOX/kpi"
  assert_success
  assert_output "$(printf 'cost_per_pr_max=9\ndup_pairs_max=0\nno_such_bar_max=3')"
  assert_equal "$(agent-core settings kpi-lines "$SANDBOX/kpi" | head -1)" cost_per_pr_max=9
  # an override that is not of its type stops the read, naming the row
  printf 'kpi.cost_per_pr_max|banana|0||t\n' > "$SETTINGS_OVERRIDES"
  run --separate-stderr "$ST" kpi "$SANDBOX/kpi"
  assert_failure 1
  [[ "$stderr" == *"a kpi.cost_per_pr_max row in $SETTINGS_OVERRIDES"* ]] || fail "$stderr"
}

@test "settings kpi FILE: a burn-down bar steps down by its amount each whole week from its date, never below 0" {
  printf 'cost_per_pr_max=4.0\nfn_over_cap_max=505 -20/week from 2026-12-08\nnear_max=30 -20/week from 2026-11-24\n' > "$SANDBOX/kpi"
  local at want near
  for at in '2026-12-01 505 10' '2026-12-14T23:59:59Z 505 0' '2026-12-15 485 0' '2027-03-02 265 0'; do
    read -r at want near <<<"$at"
    SETTINGS_NOW=$(date -u -d "$at" +%s) run "$ST" kpi "$SANDBOX/kpi"
    assert_success
    assert_output "$(printf 'cost_per_pr_max=4.0\nfn_over_cap_max=%s\nnear_max=%s' "$want" "$near")"
  done
  # negative control: a value that is not the step form is passed through as written
  printf 'odd_max=505 -20/day from 2026-12-08\n' > "$SANDBOX/kpi"
  run "$ST" kpi "$SANDBOX/kpi"
  assert_output 'odd_max=505 -20/day from 2026-12-08'
}

@test "the ratchet bars and the checks wait cap are locked rows: no value, and a set is refused" {
  local k
  for k in kpi.dup_pairs_max kpi.fn_over_cap_max kpi.chain_drift_max kpi.chain_inbox_drift_max kpi.worktrees_held_max kpi.worktrees_held_over_7d_max kpi.ask_wait_p90_min_max land.CHECKS_WAIT_TIMEOUT; do
    run "$ST" set "$k" 99
    assert_failure
    assert_equal "$(agent-core settings get "$k")" ''
  done
  run "$ST" set kpi.cost_per_pr_max 9
  assert_success
  assert_equal "$(agent-core settings get kpi.cost_per_pr_max)" 9
}

@test "the session, land, queue and gh rows read their registry default when nothing overrides them" {
  assert_equal "$(agent-core settings get session.AWAY_AFTER_MIN)" 60
  assert_equal "$(agent-core settings get session.FLEET_IDLE_MIN)" 20
  assert_equal "$(agent-core settings get session.FLEET_IDLE_CLOSE_MIN)" 60
  assert_equal "$(agent-core settings get session.AGENT_BROWSER_CAP)" 4
  assert_equal "$(agent-core settings get session.AGENT_BROWSER_IDLE_MIN)" 60
  assert_equal "$(agent-core settings get session.AGENT_BROWSER_CAP_GRACE_MIN)" 10
  assert_equal "$(agent-core settings get land.REVIEW_SHARE)" 10
  assert_equal "$(agent-core settings get queue.AQ_HELD_DAYS)" 7
  assert_equal "$(agent-core settings get gh.BUDGET_RESERVE)" 1000
}

@test "hook_mode is deny unless a row of its own says report or off, in force now; a locked row, a missing row and a bad value are deny" {
  export SETTINGS_HOOK_REPORT="$SANDBOX/hook-report.jsonl"
  run hook_mode plan-standard
  assert_output deny
  printf 'hook.plan-standard.MODE|report|0||t\nhook.release-guard.MODE|off|0||t\nhook.nope.MODE|off|0||t\nhook.ask-filed.MODE|bogus|0||t\n' > "$SETTINGS_OVERRIDES"
  run hook_mode plan-standard
  assert_output report
  run hook_mode release-guard
  assert_output deny
  run hook_mode nope
  assert_output deny
  run hook_mode ask-filed
  assert_output deny
  # a window runs only between its bounds, then the standing value comes back by itself
  printf 'hook.plan-standard.MODE|off|%s|%s|t\n' $((SETTINGS_NOW - 10)) $((SETTINGS_NOW + 10)) > "$SETTINGS_OVERRIDES"
  run hook_mode plan-standard
  assert_output off
  SETTINGS_NOW=$((SETTINGS_NOW + 20)) run hook_mode plan-standard
  assert_output deny
}

@test "hook_report appends one json line naming the hook, its mode and the text, and never fails the hook" {
  export SETTINGS_HOOK_REPORT="$SANDBOX/state/hook-report.jsonl" CLAUDE_CODE_SESSION_ID=sid-9
  run hook_report ask-filed 'would block: no ask'
  assert_success
  run jq -r '[.hook, .mode, .session, .text, (.at | type)] | join(",")' "$SETTINGS_HOOK_REPORT"
  assert_output 'ask-filed,report,sid-9,would block: no ask,number'
  SETTINGS_HOOK_REPORT=/proc/nope/x run hook_report ask-filed x
  assert_success
}

@test "hooklib reads the same rows as agent-core settings get: mode, a number, a window and a locked or missing row" {
  export SETTINGS_HOOK_REPORT="$SANDBOX/hook-report.jsonl"
  py() { python3 -I -c "import sys; sys.path.insert(0, '$REPO_ROOT/.claude/hooks'); import hooklib; print($1)"; }
  run py 'hooklib.hook_mode("block-pip"), hooklib.hook_value("hook.large-read-guard.MAX_LINES")'
  assert_output 'deny 2000'
  printf 'hook.block-pip.MODE|report|0||t\nhook.large-read-guard.MAX_LINES|1500|0||t\nhook.release-guard.MODE|off|0||t\n' > "$SETTINGS_OVERRIDES"
  run py 'hooklib.hook_mode("block-pip"), hooklib.hook_value("hook.large-read-guard.MAX_LINES"), hooklib.hook_mode("release-guard"), hooklib.hook_mode("nope")'
  assert_output 'report 1500 deny deny'
  printf 'hook.block-pip.MODE|off|%s|%s|t\n' $((SETTINGS_NOW - 10)) $((SETTINGS_NOW + 10)) > "$SETTINGS_OVERRIDES"
  run env SETTINGS_NOW=$((SETTINGS_NOW + 20)) python3 -I -c "import sys; sys.path.insert(0, '$REPO_ROOT/.claude/hooks'); import hooklib; print(hooklib.hook_mode('block-pip'))"
  assert_output deny
  SETTINGS_REGISTRY=/nonexistent run py 'hooklib.hook_mode("block-pip"), hooklib.hook_value("hook.large-read-guard.MAX_LINES")'
  assert_output 'deny None'
}

@test "hooklib reads an int only as the registry types it: a negative, a leading zero or a value out of bounds is None" {
  py() { python3 -I -c "import sys; sys.path.insert(0, '$REPO_ROOT/.claude/hooks'); import hooklib; print($1)"; }
  for v in -5 0 007 +5 9999 x; do
    printf 'hook.large-read-guard.MAX_LINES|%s|0||t\n' "$v" > "$SETTINGS_OVERRIDES"
    run py 'hooklib.hook_value("hook.large-read-guard.MAX_LINES")'
    assert_output None
  done
}
