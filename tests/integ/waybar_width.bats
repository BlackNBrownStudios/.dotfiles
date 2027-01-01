#!/usr/bin/env bats
# The desktop waybar's width: every module on config.desktop at its widest text, plus its padding, the
# spacing between modules and the waybar-modern islands, summed against a 1920px screen. The widths are
# tests/fixtures/waybar-widest.tsv, one row per module; what these pin: the table covers the bar (groups
# expanded from config.base), the CSS numbers its pads assume still hold, and the total does not grow.
# Why: chips guarded only their own width, and the printer chip pushed the right side over (2026-11-17).
# The laptop bar and the pin views are out of scope.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  W="$ROOT/.config/waybar"
  TABLE="$ROOT/tests/fixtures/waybar-widest.tsv"
  THEMES="$ROOT/.local/src/theme/templates/waybar"
}

LIMIT=1920
# measured: one character of JetBrainsMono Nerd Font at 15px advances 9px, icons included (pango-view, 2026-12-31).
CELL=9
# waybar-modern draws the left and right boxes as islands: margin 8px, padding 6px and a 1px border each side.
ISLANDS=$((2 * 2 * (8 + 6 + 1)))
# The bar is over LIMIT today, so the total may not grow past this; a PR that shrinks the bar lowers it, and
# the one that brings it under LIMIT deletes it (outbox row #from/ar-13013).
OVER_TODAY=3258

# bar_json: config.desktop merged over config.base, as waybar's include does, full-line comments dropped.
bar_json() {
  jq -s '.[0] * .[1]' <(sed '/^[[:space:]]*\/\//d' "$W/config.base") <(sed '/^[[:space:]]*\/\//d' "$W/config.desktop")
}

# side_modules <modules-left|modules-right>: the side's module ids with each group/ expanded to its members.
side_modules() {
  bar_json | jq -r --arg s "$1" '. as $c | $c[$s][] | if startswith("group/") then $c[.].modules[] else . end'
}

@test "the width table has one row per module on the desktop bar, and no other" {
  bar="$({ side_modules modules-left; side_modules modules-right; } | sort)"
  rows="$(awk -F'\t' '!/^#/ {print $1}' "$TABLE" | sort)"
  run diff <(echo "$bar") <(echo "$rows")
  assert_success
  run uniq -d <<< "$rows"
  assert_output ''
}

@test "the font and the CSS the pads assume are what the themes and layouts set" {
  for t in "$THEMES"/*.css; do
    run sed -n '/^\* {/,/^}/p' "$t"
    assert_line --partial 'font-family: "JetBrainsMono Nerd Font"'
    assert_line --partial 'font-size: 15px;'
    # The pill every built-in and listed custom module shares, and a workspace button.
    run grep -A2 '^#mpd {' "$t"
    assert_line --partial 'padding: 2px 12px;'
    assert_line --partial 'margin: 5px 3px;'
    run grep -A1 '^#workspaces button {' "$t"
    assert_line --partial 'padding: 2px 10px;'
  done
  run cat "$W/layout.css"
  assert_line --partial 'padding: 0 12px;'
  assert_line --partial 'border-left: 2px solid'
  assert_line --partial 'padding-right: 4px;'
  assert_line --partial 'padding-left: 4px;'
  assert_line --partial 'padding: 0 10px;'
  run cat "$W/layout-modern.css"
  assert_line --partial 'margin: 6px 8px 0 8px;'
  assert_line --partial 'padding: 0 6px;'
  assert_line --partial 'border: 1px solid'
  assert_line --partial 'margin: 4px 1px;'
}

@test "the desktop bar at every module's widest text fits 1920px, or does not grow past today" {
  spacing="$(bar_json | jq '.spacing')"
  left="$(bar_json | jq '."modules-left" | length')"
  right="$(bar_json | jq '."modules-right" | length')"
  between=$((spacing * (left - 1 + right - 1)))
  # awk, not read: IFS=tab folds the empty text of the tray row into the next field.
  lines="$(awk -F'\t' -v cell="$CELL" -v q="'" '!/^#/ {printf "%5d px  %-22s %s%s%s\n", length($3) * cell + $2, $1, q, $3, q}' "$TABLE" | sort -rn)"
  sum="$(awk '{s += $1} END {print s}' <<< "$lines")"
  total=$((sum + between + ISLANDS))
  report="$lines"$'\n'"$(printf '%5d px  spacing %dpx x %d, islands %dpx\n%5d px  total, limit %d' \
    $((between + ISLANDS)) "$spacing" $((left - 1 + right - 1)) "$ISLANDS" "$total" "$LIMIT")"
  sed 's/^/# /' <<< "$report" >&3
  if ((total <= LIMIT)); then
    [ -z "${OVER_TODAY:-}" ] || fail "the bar fits at $total px: delete OVER_TODAY"$'\n'"$report"
  elif ((total > OVER_TODAY)); then
    fail "the desktop bar is $total px, over $LIMIT and up from today's $OVER_TODAY; widest first:"$'\n'"$report"
  elif ((total < OVER_TODAY)); then
    fail "the desktop bar shrank to $total px: lower OVER_TODAY to $total"$'\n'"$report"
  fi
}
