#!/usr/bin/env bats
# The shared printers: .local/lib/say.sh (say, warn, ok, log_*), fmt.sh's uri_enc and pango.sh's
# waybar_unknown. Each script that kept its own copy now sources these, so the exact bytes and the
# stream (stdout or stderr) are pinned here; a drift would change every converted script at once.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  SAY="$ROOT/.local/lib/say.sh"
}

# sayrun <env and calls>: the snippet in a fresh bash with say.sh sourced; stdout and stderr apart.
sayrun() { run --separate-stderr env -u SAY_PREFIX -u SAY_COLOR -u SAY_QUIET bash -c ". '$SAY'; $1"; }

@test "say with no SAY_PREFIX prints the text on stdout" {
  sayrun 'say hello world'
  assert_success
  assert_equal "$output" "hello world"
  assert_equal "$stderr" ""
}

@test "say with SAY_PREFIX prints '<prefix>: text' on stderr" {
  sayrun 'SAY_PREFIX=fleet-dispatch; say no slot free'
  assert_equal "$output" ""
  assert_equal "$stderr" "fleet-dispatch: no slot free"
}

@test "SAY_COLOR=1 makes say a bold cyan arrow on stdout, over SAY_PREFIX" {
  sayrun 'SAY_PREFIX=x SAY_COLOR=1; say step one'
  assert_equal "$output" "$(printf '\033[1;36m==>\033[0m step one')"
  assert_equal "$stderr" ""
}

@test "warn goes to stderr in each form" {
  sayrun 'warn plain'
  assert_equal "$output" ""
  assert_equal "$stderr" "WARN: plain"
  sayrun 'SAY_PREFIX=tags; warn prefixed'
  assert_equal "$stderr" "tags: prefixed"
  sayrun 'SAY_COLOR=1; warn coloured'
  assert_equal "$stderr" "$(printf '\033[1;33mWARN:\033[0m coloured')"
}

@test "ok is an indented line on stdout, its ok green under SAY_COLOR" {
  sayrun 'ok linked'
  assert_equal "$output" "  ok linked"
  sayrun 'SAY_COLOR=1; ok linked'
  assert_equal "$output" "$(printf '  \033[32mok\033[0m linked')"
  assert_equal "$stderr" ""
}

@test "log_* print a coloured bracket label on stderr" {
  sayrun 'log_info a; log_ok b; log_warn c; log_error d'
  assert_success
  assert_equal "$output" ""
  assert_equal "$stderr" "$(printf '\033[0;34m[INFO]\033[0m a\n\033[0;32m[OK]\033[0m b\n\033[1;33m[WARN]\033[0m c\n\033[0;31m[ERROR]\033[0m d')"
}

@test "SAY_QUIET=1 drops say, ok, log_info and log_ok but never a warning or an error" {
  sayrun 'SAY_QUIET=1; say s; ok o; log_info i; log_ok k; warn w; log_warn lw; log_error le'
  assert_success
  assert_equal "$output" ""
  assert_equal "$stderr" "$(printf 'WARN: w\n\033[1;33m[WARN]\033[0m lw\n\033[0;31m[ERROR]\033[0m le')"
}

@test "a quiet say still returns 0, so a caller under set -e carries on" {
  sayrun 'set -e; SAY_QUIET=1; say gone; echo after'
  assert_success
  assert_equal "$output" "after"
}

# The bytes each converted script printed with its own copy (origin/main before ar-5910): the copy
# is replayed beside the script's say.sh settings, and the two must match byte for byte.
@test "fleet-dispatch, judge-eval and notes-phone-setup print what their old copies printed" {
  local old new
  old="$(bash -c "say() { printf 'fleet-dispatch: %s\n' \"\$*\" >&2; }; say no slot free" 2>&1 >/dev/null | od -c)"
  new="$(bash -c ". '$SAY'; SAY_PREFIX='fleet-dispatch'; say no slot free" 2>&1 >/dev/null | od -c)"
  assert_equal "$new" "$old"
  old="$(bash -c "say() { printf 'judge-eval: %s\n' \"\$*\" >&2; }; say 3 cases" 2>&1 >/dev/null | od -c)"
  new="$(bash -c ". '$SAY'; SAY_PREFIX='judge-eval'; say 3 cases" 2>&1 >/dev/null | od -c)"
  assert_equal "$new" "$old"
  old="$(bash -c "say() { printf '\033[1;36m==>\033[0m %s\n' \"\$1\"; }; say 'Cloning notes'" | od -c)"
  new="$(bash -c ". '$SAY'; SAY_COLOR=1; say 'Cloning notes'" | od -c)"
  assert_equal "$new" "$old"
  old="$(bash -c "warn() { printf '\033[1;33mWARN:\033[0m %s\n' \"\$1\" >&2; }; warn 'no token'" 2>&1 >/dev/null | od -c)"
  new="$(bash -c ". '$SAY'; SAY_COLOR=1; warn 'no token'" 2>&1 >/dev/null | od -c)"
  assert_equal "$new" "$old"
}

@test "each converted script sets the prefix its old copy printed" {
  # fleet-dispatch sets it in lib/core.sh, the first lib its entry sources.
  run grep -cE "^SAY_PREFIX='fleet-dispatch'(;|$)" "$ROOT/.local/src/fleet-dispatch/lib/core.sh"
  assert_output 1
  run grep -cE "^SAY_PREFIX='judge-eval'(;|$)" "$ROOT/.local/src/judge-eval/judge-eval"
  assert_output 1
  run grep -cx 'SAY_COLOR=1' "$ROOT/.local/bin/notes-phone-setup"
  assert_output 1
}

@test "uri_enc percent-encodes a query value, slashes included" {
  run bash -c ". '$ROOT/.local/lib/fmt.sh'; uri_enc 'in progress/a&b=c'"
  assert_success
  assert_output "in%20progress%2Fa%26b%3Dc"
}

@test "JQ_EPOCH reads a Z, +HH:MM, +HHMM and fractional time to one epoch, and null on anything else" {
  . "$ROOT/.local/lib/fmt.sh"
  local t got=()
  for t in 2026-12-01T18:00:00Z 2026-12-01T10:00:00-08:00 2026-12-01T10:00:00-0800 2026-12-01T19:00:00.250+01:00 \
    2026-12-01T18:00:00+00:00 2026-12-01 '' x; do
    got+=("$(jq -rn --arg t "$t" "$JQ_EPOCH"'$t | epoch | tostring')")
  done
  assert_equal "${got[*]}" "1796148000 1796148000 1796148000 1796148000 1796148000 null null null"
}

@test "waybar_unknown emits the amber ? chip with the escaped reason, class warn, and exits 0" {
  run bash -c ". '$ROOT/.config/waybar/pango.sh'; waybar_unknown I '<b>T</b>' 'cannot read a<b>&c'; echo not reached"
  assert_success
  assert_equal "$(jq -r .class <<<"$output")" warn
  assert_equal "$(jq -r .text <<<"$output")" "<span color='#ffcc2f'>I ?</span>"
  assert_equal "$(jq -r .tooltip <<<"$output")" "$(printf '<b>T</b>\ncannot read a&lt;b&gt;&amp;c')"
  refute_output --partial "not reached"
}
