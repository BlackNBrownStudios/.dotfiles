#!/usr/bin/env bats
# ladder-scout: a model a source key may call that the ladder does not carry becomes one board row.
# claude-acct, model-lane and notes are stubs; the sources, harnesses.json and canary-lanes are fixtures.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  SCOUT="$REPO_ROOT/.local/bin/ladder-scout"
  export LADDER_SCOUT_SOURCES="$BATS_TEST_TMPDIR/sources"
  export LADDER_SCOUT_HARNESSES="$BATS_TEST_TMPDIR/harnesses.json"
  export LADDER_SCOUT_CANARY_LANES="$BATS_TEST_TMPDIR/canary-lanes"
  export LADDER_SCOUT_STATE="$BATS_TEST_TMPDIR/state"
  export LADDER_SCOUT_NOW=2000000000
  export LADDER_SCOUT_ACCT="$SANDBOX/bin/fake-acct" LADDER_SCOUT_MODEL_LANE="$SANDBOX/bin/fake-ml" LADDER_SCOUT_NOTES="$SANDBOX/bin/fake-notes"
  cat > "$LADDER_SCOUT_SOURCES" <<'E'
# name kind ref
nim   litellm-key  /x/nim.key  rpm=40 priority=low
reserve litellm-key /x/reserve.key parent=lazer
agy   agy          gemini
codex codex        /x/codex
E
  cat > "$LADDER_SCOUT_HARNESSES" <<'E'
{"harnesses": {"nim": {"source": "nim", "models": {"minimax": "litellm/free-minimax (minimax-m3.1-flash)", "qwen": "litellm/free-qwen (qwen3.8-27b)"}}}}
E
  printf '# lanes\nnim minimax\nnim qwen\n' > "$LADDER_SCOUT_CANARY_LANES"
  printf '%s\n' '{"pair":"nim:minimax","retired":false,"admitted":true,"why":"x"}' '{"pair":"nim:qwen","retired":false,"admitted":false,"why":"0 of 1 canary passes"}' > "$BATS_TEST_TMPDIR/listed"
  printf '%s\n' 'free-minimax (minimax-m3.1-flash)' 'free-qwen (qwen3.8-27b)' > "$BATS_TEST_TMPDIR/catalog.nim"
  cat > "$LADDER_SCOUT_ACCT" <<'E'
#!/usr/bin/env bash
[[ "$1" == models ]] && cat "$BATS_TEST_TMPDIR/catalog.$2" 2>/dev/null || { echo "no catalog" >&2; exit 1; }
E
  printf '#!/usr/bin/env bash\ncat "$BATS_TEST_TMPDIR/listed"\n' > "$LADDER_SCOUT_MODEL_LANE"
  cat > "$LADDER_SCOUT_NOTES" <<'E'
#!/usr/bin/env bash
[[ "$*" != *" --owner agent retire "* ]] || { printf '%s\n' "$*" >> "$BATS_TEST_TMPDIR/retire.log"; exit "${FAKE_RETIRE_RC:-0}"; }
printf '%s\n' "$*" >> "$BATS_TEST_TMPDIR/notes.log"
[[ "$1" == improve ]] && exit "${FAKE_IMPROVE_RC:-0}"
[[ -z "${FAKE_OPEN:-}" || "$*" != *" --cause $FAKE_OPEN" ]] || exit 3   # that cause's row is open
[[ -z "${FAKE_NOTES_ERR:-}" ]] || echo "$FAKE_NOTES_ERR" >&2
exit "${FAKE_NOTES_RC:-4}"
E
  chmod +x "$LADDER_SCOUT_ACCT" "$LADDER_SCOUT_MODEL_LANE" "$LADDER_SCOUT_NOTES"
  : > "$BATS_TEST_TMPDIR/notes.log"
}

@test "a model the gateway lists and the ladder carries changes nothing" {
  run "$SCOUT"
  assert_success
  assert_output --partial "nim (nim): 2 models"
  refute_output --partial "missing"
  [ ! -s "$BATS_TEST_TMPDIR/notes.log" ]
}

@test "a listed pair still waiting on its canary is reported and files no row" {
  run "$SCOUT"
  assert_success
  assert_output --partial "waits on its canary (0 of 1 canary passes)"
  [ ! -s "$BATS_TEST_TMPDIR/notes.log" ]
}

@test "an unknown model id files one row naming all three places, keyed by its gateway id" {
  echo 'free-gpt-oss (gpt-oss-120b)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  run "$SCOUT"
  assert_success
  assert_output --partial "free-gpt-oss (gpt-oss-120b): missing a models entry in harnesses.json, a line in canary-lanes, a lanes.yaml trainee candidate"
  [ "$(wc -l < "$BATS_TEST_TMPDIR/notes.log")" = 1 ]
  run cat "$BATS_TEST_TMPDIR/notes.log"
  assert_output --partial "ptask agent-runtime --owner agent add"
  assert_output --partial "onboard nim gpt-oss-120b as a trainee candidate"
  assert_output --partial "Key: ladder-scout:nim:free-gpt-oss (gpt-oss-120b)"
}

@test "a known model with no canary line is a row naming only the canary line and the candidate" {
  printf '# lanes\nnim minimax\n' > "$LADDER_SCOUT_CANARY_LANES"
  run "$SCOUT"
  assert_success
  assert_output --partial "free-qwen (qwen3.8-27b): missing a line in canary-lanes"
}

@test "a line sent to intake is not sent again inside the refile window, and is after it" {
  echo 'free-gpt-oss (gpt-oss-120b)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  "$SCOUT" > /dev/null
  run "$SCOUT"
  assert_success
  assert_output --partial "sent within 7 days, not sent again"
  [ "$(wc -l < "$BATS_TEST_TMPDIR/notes.log")" = 1 ]
  LADDER_SCOUT_NOW=$((2000000000 + 8 * 86400)) run "$SCOUT"
  [ "$(wc -l < "$BATS_TEST_TMPDIR/notes.log")" = 2 ]
}

@test "-n reports the row and files nothing" {
  echo 'free-gpt-oss (gpt-oss-120b)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  run "$SCOUT" -n
  assert_success
  assert_output --partial "would file: feat(model-lane): onboard nim gpt-oss-120b"
  [ ! -s "$BATS_TEST_TMPDIR/notes.log" ]
}

@test "a canary line for a model the gateway stopped listing is reported as gone" {
  printf 'free-minimax (minimax-m3.1-flash)\n' > "$BATS_TEST_TMPDIR/catalog.nim"
  run "$SCOUT"
  assert_success
  assert_output --partial "gone: canary-lanes names nim qwen"
}

@test "agy is said to be hand-added, and an unreadable catalog exits 1 without a row" {
  rm "$BATS_TEST_TMPDIR/catalog.nim"
  run --separate-stderr "$SCOUT"
  assert_failure 1
  [[ "$output" == *"agy: no gateway catalog, its models are hand-added"* ]] || fail "$output"
  [[ "$stderr" == *"nim: catalog unread"* ]] || fail "$stderr"
  [ ! -s "$BATS_TEST_TMPDIR/notes.log" ]
}

@test "a notes add that fails for a reason other than a twin or the outbox exits 1" {
  echo 'free-gpt-oss (gpt-oss-120b)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  FAKE_NOTES_RC=2 run "$SCOUT"
  assert_failure 1
  [ ! -s "$LADDER_SCOUT_STATE/filed.tsv" ]
}

@test "a litellm-key source that is not priority=low is not scouted" {
  echo 'free-gpt-oss (gpt-oss-120b)' > "$BATS_TEST_TMPDIR/catalog.reserve"
  jq '.harnesses.lazer = {source: "reserve", models: {}}' "$LADDER_SCOUT_HARNESSES" > "$BATS_TEST_TMPDIR/h2" && mv "$BATS_TEST_TMPDIR/h2" "$LADDER_SCOUT_HARNESSES"
  run "$SCOUT"
  assert_success
  refute_output --partial "reserve"
  [ ! -s "$BATS_TEST_TMPDIR/notes.log" ]
}

@test "a live override of a source's priority wins over its line: nim set to must is not scouted" {
  printf 'source.nim.priority|must|0||test\n' >> "$SETTINGS_OVERRIDES"
  run "$SCOUT"
  assert_success
  refute_output --partial "nim (nim)"
  # negative control: with the override gone the line's priority=low is read again
  sed -i '/^source\.nim\.priority|/d' "$SETTINGS_OVERRIDES"
  run "$SCOUT"
  assert_output --partial "nim (nim): 2 models"
}

@test "an unreadable settings registry fails the run instead of scouting no key" {
  SETTINGS_REGISTRY="$BATS_TEST_TMPDIR/no-registry.json" run --separate-stderr "$SCOUT"
  assert_failure 1
  [[ "$stderr" == *"cannot read the settings registry"* ]] || fail "$stderr"
  refute_output --partial "nim (nim)"
}

@test "a source claude-acct does not carry on this host (exit 3) is skipped, not unread" {
  printf '#!/usr/bin/env bash\necho "not here" >&2; exit 3\n' > "$LADDER_SCOUT_ACCT"
  run --separate-stderr "$SCOUT"
  assert_success
  [[ "$output" == *"nim: not a litellm-key source on this host, skipped"* ]] || fail "$output"
}

@test "a warning claude-acct prints on stderr is not read as a model id" {
  printf '#!/usr/bin/env bash\ncat "$BATS_TEST_TMPDIR/catalog.$2"; echo "claude-acct: warning" >&2\n' > "$LADDER_SCOUT_ACCT"
  run --separate-stderr "$SCOUT"
  assert_success
  refute_output --partial "warning"
  [ ! -s "$BATS_TEST_TMPDIR/notes.log" ]
}

@test "a short name with regex characters matches its canary line literally, never as a pattern" {
  echo 'free-x (foo.bar+1)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  printf 'nim fooXbar1\n' >> "$LADDER_SCOUT_CANARY_LANES"
  run "$SCOUT"
  assert_output --partial "free-x (foo.bar+1): missing a models entry in harnesses.json, a line in canary-lanes"
  printf 'nim foo.bar+1\n' >> "$LADDER_SCOUT_CANARY_LANES"
  run "$SCOUT"
  refute_output --partial "free-x (foo.bar+1): missing a models entry in harnesses.json, a line in canary-lanes"
}

@test "a long catalog files at most MAX_ROWS rows a run and leaves the rest for the next" {
  for i in 1 2 3; do echo "free-m$i (m$i)" >> "$BATS_TEST_TMPDIR/catalog.nim"; done
  LADDER_SCOUT_MAX_ROWS=2 run "$SCOUT"
  assert_success
  [ "$(wc -l < "$BATS_TEST_TMPDIR/notes.log")" = 2 ]
  assert_output --partial "held to the next run"
}

@test "under agentctl each pass declares its outcome: NOOP when quiet, WORKED when it files, FAILED when a source is unread; -n declares none" {
  export AGENTCTL_NAME=ladder-scout
  out="$AGENTCTL_STATE_DIR/ladder-scout/last-outcome"
  run "$SCOUT"
  assert_success
  [ "$(cat "$out")" = NOOP ] || fail "quiet pass: $(cat "$out")"
  echo 'free-glm (glm-5)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  rm -f "$out"
  run "$SCOUT" -n
  [ ! -e "$out" ] || fail "-n declared $(cat "$out")"
  run "$SCOUT"
  assert_success
  [ "$(cat "$out")" = WORKED ] || fail "filing pass: $(cat "$out")"
  rm "$BATS_TEST_TMPDIR/catalog.nim"
  run "$SCOUT"
  assert_failure
  [ "$(cat "$out")" = FAILED ] || fail "unread pass: $(cat "$out")"
  run tail -n 1 "$AGENTCTL_STATE_DIR/ladder-scout/activity.log"
  assert_output --partial 'why: nim catalog unread'
}

# ar-9446: the gateway down (asus-laptop offline took its postgres) failed nightly-measure each night.
@test "a catalog unread while the gateway does not answer its liveliness is BLOCKED (exit 75), and FAILED while it does" {
  rm "$BATS_TEST_TMPDIR/catalog.nim"
  jq '.gateway.url = "https://gw.test"' "$LADDER_SCOUT_HARNESSES" > "$BATS_TEST_TMPDIR/h2" && mv "$BATS_TEST_TMPDIR/h2" "$LADDER_SCOUT_HARNESSES"
  export LADDER_SCOUT_CURL="$SANDBOX/bin/fake-curl"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "$BATS_TEST_TMPDIR/curl.log"\nexit "${FAKE_CURL_RC:-0}"\n' > "$LADDER_SCOUT_CURL"
  chmod +x "$LADDER_SCOUT_CURL"
  export AGENTCTL_NAME=ladder-scout
  dir="$AGENTCTL_STATE_DIR/ladder-scout"
  FAKE_CURL_RC=22 run "$SCOUT"
  assert_failure 75
  [ "$(cat "$dir/last-outcome")" = BLOCKED ] || fail "gateway down: $(cat "$dir/last-outcome")"
  [ ! -s "$dir/bad_streak" ] || fail "a BLOCKED pass counted toward bad_streak"
  run tail -n 1 "$dir/activity.log"
  assert_output --partial 'why: gateway down (https://gw.test/health/liveliness did not answer 200; the litellm-gateway watch owns it): nim catalog unread'
  run cat "$BATS_TEST_TMPDIR/curl.log"
  assert_output --partial 'https://gw.test/health/liveliness'
  FAKE_CURL_RC=0 run "$SCOUT"
  assert_failure 1
  [ "$(cat "$dir/last-outcome")" = FAILED ] || fail "gateway up: $(cat "$dir/last-outcome")"
  # A probe that failed on this host (curl 7, could not connect) says nothing about the gateway.
  FAKE_CURL_RC=7 run "$SCOUT"
  assert_failure 1
  [ "$(cat "$dir/last-outcome")" = FAILED ] || fail "probe failed here: $(cat "$dir/last-outcome")"
}

@test "with no gateway url to ask, an unread catalog stays FAILED and nothing is probed" {
  rm "$BATS_TEST_TMPDIR/catalog.nim"
  export LADDER_SCOUT_CURL="$SANDBOX/bin/fake-curl"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >> "$BATS_TEST_TMPDIR/curl.log"\nexit 22\n' > "$LADDER_SCOUT_CURL"
  chmod +x "$LADDER_SCOUT_CURL"
  export AGENTCTL_NAME=ladder-scout
  run "$SCOUT"
  assert_failure 1
  [ "$(cat "$AGENTCTL_STATE_DIR/ladder-scout/last-outcome")" = FAILED ] || fail "$(cat "$AGENTCTL_STATE_DIR/ladder-scout/last-outcome")"
  [ ! -s "$BATS_TEST_TMPDIR/curl.log" ] || fail "probed with no url: $(cat "$BATS_TEST_TMPDIR/curl.log")"
}

@test "a refused row beside a down gateway is FAILED and its reason names both" {
  echo 'free-gpt-oss (gpt-oss-120b)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  printf 'go litellm-key /x/go.key priority=low\n' >> "$LADDER_SCOUT_SOURCES"
  jq '.gateway.url = "https://gw.test" | .harnesses.go = {source: "go", models: {}}' "$LADDER_SCOUT_HARNESSES" > "$BATS_TEST_TMPDIR/h2" && mv "$BATS_TEST_TMPDIR/h2" "$LADDER_SCOUT_HARNESSES"
  export LADDER_SCOUT_CURL="$SANDBOX/bin/fake-curl"
  printf '#!/usr/bin/env bash\nexit 22\n' > "$LADDER_SCOUT_CURL"
  chmod +x "$LADDER_SCOUT_CURL"
  export AGENTCTL_NAME=ladder-scout
  FAKE_NOTES_RC=2 run "$SCOUT"
  assert_failure 1
  [ "$(cat "$AGENTCTL_STATE_DIR/ladder-scout/last-outcome")" = FAILED ] || fail "$(cat "$AGENTCTL_STATE_DIR/ladder-scout/last-outcome")"
  run tail -n 1 "$AGENTCTL_STATE_DIR/ladder-scout/activity.log"
  assert_output --partial 'refused (notes exit 2)'
  assert_output --partial 'gateway down (https://gw.test/health/liveliness did not answer 200; the litellm-gateway watch owns it): go catalog unread'
}

# The notes-cli gate.rs wording of each exit 6 (2026-12-03, reproduced by hand on the live board).
GATE_ERR="agent-runtime takes a session's row only as an evidenced fault at urgent or high (critical work), a plan phase or the person's ask (QUEUE.md \"Admission\"), and it names no reason: ... so nothing was added"
PAUSE_ERR="agent-runtime is paused for intake (#intake/paused on its project page): ..."

@test "a row the intake gate refuses (notes exit 6) is kept as an improvement, stamped, and the pass is WORKED (ar-4272)" {
  echo 'free-gpt-oss (gpt-oss-120b)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  export AGENTCTL_NAME=ladder-scout
  FAKE_NOTES_RC=6 FAKE_NOTES_ERR="$GATE_ERR" run "$SCOUT"
  assert_success
  assert_output --partial "kept as an improvement (the intake gate takes no scout row): feat(model-lane): onboard nim gpt-oss-120b"
  run grep -c '^improve agent-runtime .* -- feat(model-lane): onboard nim gpt-oss-120b as a trainee candidate #ladder-scout$' "$BATS_TEST_TMPDIR/notes.log"
  assert_output 1
  run grep -c '^nim:free-gpt-oss (gpt-oss-120b)' "$LADDER_SCOUT_STATE/filed.tsv"
  assert_output 1
  [ "$(cat "$AGENTCTL_STATE_DIR/ladder-scout/last-outcome")" = WORKED ] || fail "$(cat "$AGENTCTL_STATE_DIR/ladder-scout/last-outcome")"
  # an improvement notes will not keep still fails the pass
  rm -f "$LADDER_SCOUT_STATE/filed.tsv"
  FAKE_NOTES_RC=6 FAKE_NOTES_ERR="$GATE_ERR" FAKE_IMPROVE_RC=3 run "$SCOUT"
  assert_failure 1
  assert_output --partial "could not keep the improvement for nim:free-gpt-oss (gpt-oss-120b) (notes improve exit 3)"
  [ "$(cat "$AGENTCTL_STATE_DIR/ladder-scout/last-outcome")" = FAILED ] || fail "$(cat "$AGENTCTL_STATE_DIR/ladder-scout/last-outcome")"
  [ ! -s "$LADDER_SCOUT_STATE/filed.tsv" ]
}

@test "a row the board's intake holds (notes exit 6, a pause) is no failure and is not stamped, so the next run files it (ar-4272)" {
  echo 'free-gpt-oss (gpt-oss-120b)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  export AGENTCTL_NAME=ladder-scout
  FAKE_NOTES_RC=6 FAKE_NOTES_ERR="$PAUSE_ERR" run "$SCOUT"
  assert_success
  assert_output --partial "held by the board's intake, filed again next run"
  refute_output --partial "kept as an improvement"
  [ ! -s "$LADDER_SCOUT_STATE/filed.tsv" ]
  [ "$(cat "$AGENTCTL_STATE_DIR/ladder-scout/last-outcome")" = NOOP ] || fail "$(cat "$AGENTCTL_STATE_DIR/ladder-scout/last-outcome")"
  run "$SCOUT"
  assert_success
  assert_output --partial "sent to intake: feat(model-lane): onboard nim gpt-oss-120b"
}

@test "an exit 6 that names neither the gate nor the intake fails the pass" {
  echo 'free-gpt-oss (gpt-oss-120b)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  FAKE_NOTES_RC=6 FAKE_NOTES_ERR="something new" run "$SCOUT"
  assert_failure 1
  assert_output --partial "notes exit 6: something new"
  [ ! -s "$LADDER_SCOUT_STATE/filed.tsv" ]
}

@test "a cleared scout cause closes its row: each read catalog retires its harness's rows but its gaps; an unread one retires none (P6)" {
  echo 'free-gpt-oss (gpt-oss-120b)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  run "$SCOUT"
  assert_success
  run cat "$BATS_TEST_TMPDIR/retire.log"
  assert_output "ptask agent-runtime --owner agent retire --origin ladder-scout --within ladder-scout:nim: --keep ladder-scout:nim:free-gpt-oss=20=28gpt-oss-120b=29"
  # the gap is gone: the same read keeps no cause, so its row closes
  sed -i '/gpt-oss/d' "$BATS_TEST_TMPDIR/catalog.nim"
  : > "$BATS_TEST_TMPDIR/retire.log"
  run "$SCOUT"
  assert_success
  run cat "$BATS_TEST_TMPDIR/retire.log"
  assert_output "ptask agent-runtime --owner agent retire --origin ladder-scout --within ladder-scout:nim: --keep"
  # negative control: an unread catalog retires nothing, and a refused retire fails the pass
  : > "$BATS_TEST_TMPDIR/retire.log"
  mv "$BATS_TEST_TMPDIR/catalog.nim" "$BATS_TEST_TMPDIR/catalog.off"
  run "$SCOUT"
  assert_failure 1
  [ ! -s "$BATS_TEST_TMPDIR/retire.log" ]
  # nor does a catalog read that lists no model: it says nothing of what the key may call
  : > "$BATS_TEST_TMPDIR/catalog.nim"
  run "$SCOUT"
  assert_success
  assert_output --partial "nim: the catalog lists no model, no row retired"
  [ ! -s "$BATS_TEST_TMPDIR/retire.log" ]
  mv "$BATS_TEST_TMPDIR/catalog.off" "$BATS_TEST_TMPDIR/catalog.nim"
  export AGENTCTL_NAME=ladder-scout
  FAKE_RETIRE_RC=2 run "$SCOUT"
  assert_failure 1
  run tail -n 1 "$AGENTCTL_STATE_DIR/ladder-scout/activity.log"
  assert_output --partial "why: the cleared rows were not all retired"
}

@test "an open row (notes exit 3) is stamped and spends no slot of the run's, so a new gap still files; a closed row waits the refile window" {
  printf '%s\n' 'free-gpt-oss (gpt-oss-120b)' 'free-kimi (kimi-k2)' >> "$BATS_TEST_TMPDIR/catalog.nim"
  FAKE_OPEN=ladder-scout:nim:free-gpt-oss=20=28gpt-oss-120b=29 FAKE_NOTES_RC=0 LADDER_SCOUT_MAX_ROWS=1 run "$SCOUT"
  assert_success
  assert_output --partial "row: feat(model-lane): onboard nim gpt-oss-120b as a trainee candidate #ladder-scout (exit 3)"
  assert_output --partial "row: feat(model-lane): onboard nim kimi-k2 as a trainee candidate #ladder-scout (exit 0)"
  refute_output --partial "held to the next run"
  [ "$(wc -l < "$LADDER_SCOUT_STATE/filed.tsv")" = 2 ]
  # the next night, a row the human closed meanwhile is not filed again before the window ends
  : > "$BATS_TEST_TMPDIR/notes.log"
  FAKE_NOTES_RC=0 run "$SCOUT"
  assert_output --partial "nim:free-kimi (kimi-k2): sent within 7 days, not sent again"
  [ ! -s "$BATS_TEST_TMPDIR/notes.log" ]
}
