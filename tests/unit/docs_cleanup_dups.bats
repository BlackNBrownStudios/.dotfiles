#!/usr/bin/env bats
# agentctl-docs-cleanup counts restated instructions (skill-drift --dups --check) beside the skill and
# doc drift: a count over dup_pairs_max is drift and queues the pass, a count at or under it is not,
# knowledge lint drift (the vault, with the knowledge-retired list) queues its own area's pass,
# an open correction chain is drift too, and a lost baseline reads FAILED instead of "no drift". skill-drift is a stub that serves canned JSON.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  export HOME="$BATS_TEST_TMPDIR/home"
  BIN="$HOME/.local/bin"
  export PATH="$BIN:$PATH" # the runner unit declares ~/.local/bin on PATH; the script no longer does
  mkdir -p "$BIN" "$HOME/.local/lib" "$HOME/.agent/lessons"
  cp "$BATS_TEST_DIRNAME/../../.local/bin/agentctl-docs-cleanup" "$BATS_TEST_DIRNAME/../../.local/bin/lessons" "$BATS_TEST_DIRNAME/../../.local/bin/docs-renamed-paths" "$BIN/"
  # The copies resolve their stores through the repo's helper (agent-store.sh), linked where they look.
  ln -s "$BATS_TEST_DIRNAME/../../.local/lib/agent-store.sh" "$HOME/.local/lib/agent-store.sh"
  # shape-grow --stock is a stub: STOCK_OUT is its answer, STOCK_RC its exit; it records its arguments.
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" > "$HOME/stock.args"\n[ -z "${STOCK_OUT-}" ] || printf "%%s\\n" "$STOCK_OUT"\nexit "${STOCK_RC:-0}"\n' > "$BIN/shape-grow"
  printf 'proof_outcome() { :; }\n' > "$HOME/.local/lib/agent-proof.sh"
  printf '#!/usr/bin/env bash\necho docs-cleanup\n' > "$BIN/agentctl"
  printf '#!/usr/bin/env bash\necho "{}"\n' > "$BIN/agent-queue"
  # knowledge lint and the retired list are stubs: KNOWLEDGE_JSON is the lint answer, RETIRED_RC the list's exit.
  cat > "$BIN/notes" <<'STUB'
#!/usr/bin/env bash
[ "$1 $2" = "knowledge lint" ] || exit 2
printf '%s\n' "$*" > "$LINT_ARGS"
printf '%s\n' "${KNOWLEDGE_JSON-{\"total\":0\}}"
STUB
  cat > "$BIN/knowledge-retired" <<'STUB'
#!/usr/bin/env bash
printf 'host\tmac-studio\tleft the inventory\n'
exit "${RETIRED_RC:-0}"
STUB
  cat > "$BIN/skill-drift" <<'STUB'
#!/usr/bin/env bash
case "$1" in
  --json) echo '{"findings":[]}' ;;
  --docs) echo '{"drift":0}' ;;
  --dups) [ -n "$DUPS_JSON" ] || exit 2; echo "$DUPS_JSON"; [ "$(jq .over <<<"$DUPS_JSON")" = 0 ] || exit 1 ;;
esac
STUB
  chmod +x "$BIN"/*
  export AGENTCTL_INBOX="$BATS_TEST_TMPDIR/inbox" DOCS_CLEANUP_LESSONS="$HOME/.agent/lessons" LINT_ARGS="$BATS_TEST_TMPDIR/lint.args"
}

@test "a pair count over the baseline is drift: the pass would be queued with the count in its task" {
  DUPS_JSON='{"pairs":63,"max":60,"over":3}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'would queue'
  assert_output --partial 'restated pairs 63 (baseline 60)'
}

@test "negative control: a count at the baseline is no drift" {
  DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'no drift (skills 0, global docs 0, restated pairs 60 (baseline 60)'
  run jq .pairs "$AGENTCTL_INBOX"/*/dups.json
  assert_output 60
}

@test "an open correction chain is drift, in the baseline and its summary; one that only reads like a correction is not" {
  printf -- '- **2026-08-18** The backup mirror is alive at zero commits ahead.\n- **2026-08-20** Correction to the 08-18 bullet: zero commits ahead says the backup mirror is reachable.\n' > "$HOME/.agent/lessons/p.md"
  DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'no drift ('
  assert_output --partial 'correction chains 0,'
  k=$("$BIN/lessons" key "$HOME/.agent/lessons/p.md" 1)
  sed -i "2s/\$/ <!-- supersedes:$k -->/" "$HOME/.agent/lessons/p.md"
  DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'would queue'
  assert_output --partial 'correction chains 1,'
  run cut -f1,2 "$AGENTCTL_INBOX"/*/chains.tsv
  assert_output $'p.md:2\t1'
  # A marker whose target was reworded away is drift too, listed with target -.
  sed -i "1s/alive/up/" "$HOME/.agent/lessons/p.md"
  rm -rf "${AGENTCTL_INBOX:?}"/*
  DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_output --partial 'correction chains 1,'
  run cut -f1,2 "$AGENTCTL_INBOX"/*/chains.tsv
  assert_output $'p.md:2\t-'
}

@test "a real run archives a live chain's target by script, so the night counts no chain; a dry run moves nothing" {
  printf -- '- **2026-08-18** The backup mirror is alive at zero commits ahead.\n- **2026-08-20** Correction to the 08-18 bullet: zero commits ahead says the backup mirror is reachable.\n' > "$HOME/.agent/lessons/p.md"
  k=$("$BIN/lessons" key "$HOME/.agent/lessons/p.md" 1)
  sed -i "2s/\$/ <!-- supersedes:$k -->/" "$HOME/.agent/lessons/p.md"
  DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_output --partial 'correction chains 1,'
  [ ! -e "$HOME/.agent/lessons/_archive/p-superseded.md" ]
  DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'no drift ('
  assert_output --partial 'correction chains 0,'
  grep -q 'alive at zero commits ahead' "$HOME/.agent/lessons/_archive/p-superseded.md"
  ! grep -q 'alive at zero commits ahead' "$HOME/.agent/lessons/p.md"
}

@test "a lost baseline row is a failure, not a quiet night" {
  DUPS_JSON= run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_failure 1
  assert_output --partial 'skill-drift --dups --check --json gave no JSON'
}

@test "knowledge drift queues its area's pass, and the lint reads the retired list the runner wrote" {
  KNOWLEDGE_JSON='{"total":2,"classes":{"dated_slug":{"count":1},"retired_command":{"count":1}}}' \
    DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'would queue docs-cleanup-pass-knowledge: '
  assert_output --partial "Docs-cleanup area knowledge: run the"
  assert_output --partial ': knowledge 2. '
  run cat "$LINT_ARGS"
  assert_output --partial "--retired $AGENTCTL_INBOX/"
  run cat "$AGENTCTL_INBOX"/*/retired.tsv
  assert_output "$(printf 'host\tmac-studio\tleft the inventory')"
}

@test "negative control: zero knowledge drift is no drift" {
  DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'no drift ('
  assert_output --partial 'knowledge 0)'
}

@test "a lint with no JSON or a retired list that fails is a failure, not a quiet night" {
  KNOWLEDGE_JSON='' DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_failure 1
  assert_output --partial 'notes knowledge lint gave no JSON'
  RETIRED_RC=1 DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_failure 1
  assert_output --partial 'knowledge-retired failed'
}

# stock_remote <name>: a remote repo with one commit, at file://$BATS_TEST_TMPDIR/remotes/<name>.git.
stock_remote() {
  local src="$BATS_TEST_TMPDIR/src/$1"
  git init -q -b main "$src"
  git -C "$src" -c user.name=t -c user.email=t@t commit -q --allow-empty -m one
  git clone -q --bare "$src" "$BATS_TEST_TMPDIR/remotes/$1.git"
}

@test "the copy stock reads each remote's fetched tip in a mirror, never a checkout; an over line is no drift" {
  stock_remote alpha
  stock_remote beta-two
  mkdir -p "$HOME/.config/agentctl"
  printf '# the repos\nalpha file://%s/remotes/alpha.git  # api\n\nbeta-two file://%s/remotes/beta-two.git\n' "$BATS_TEST_TMPDIR" "$BATS_TEST_TMPDIR" > "$HOME/.config/agentctl/copy-stock-repos"
  STOCK_OUT=$'alpha_sites=345\nover alpha_sites 345 (baseline 300)' STOCK_RC=1 DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'no drift ('
  run grep -c '^over ' "$AGENTCTL_INBOX"/*/stock.txt
  assert_output 1
  m="$HOME/.cache/agentctl/copy-stock"
  assert_equal "$(cat "$HOME/stock.args")" "--stock --check --ref refs/stock/tip $m/alpha.git $m/beta-two.git"
  assert_equal "$(git -C "$m/alpha.git" rev-parse refs/stock/tip)" "$(git -C "$BATS_TEST_TMPDIR/remotes/alpha.git" rev-parse HEAD)"
  # The remote moves on: the next night reads its new tip.
  git -C "$BATS_TEST_TMPDIR/src/alpha" -c user.name=t -c user.email=t@t commit -q --allow-empty -m two
  git -C "$BATS_TEST_TMPDIR/src/alpha" push -q "$BATS_TEST_TMPDIR/remotes/alpha.git" main
  DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_equal "$(git -C "$m/alpha.git" rev-parse refs/stock/tip)" "$(git -C "$BATS_TEST_TMPDIR/src/alpha" rev-parse HEAD)"
}

@test "a scan that cannot run (a failed fetch, no list, a list with no repo, shape-grow exit 2) leaves no stock.txt and the pass still runs" {
  stock_remote alpha
  mkdir -p "$HOME/.config/agentctl"
  printf 'alpha file://%s/remotes/alpha.git\ngone file://%s/remotes/gone.git\n' "$BATS_TEST_TMPDIR" "$BATS_TEST_TMPDIR" > "$HOME/.config/agentctl/copy-stock-repos"
  DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'no drift ('
  run compgen -G "$AGENTCTL_INBOX/*/stock.txt"
  assert_failure
  run cat "$AGENTCTL_INBOX"/*/stock.err
  assert_output --partial 'fetch of gone'
  [ ! -e "$HOME/stock.args" ]
  # Negative control: the same list without the gone repo scans.
  printf 'alpha file://%s/remotes/alpha.git\n' "$BATS_TEST_TMPDIR" > "$HOME/.config/agentctl/copy-stock-repos"
  STOCK_OUT='alpha_sites=1' DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  run cat "$AGENTCTL_INBOX"/*/stock.txt
  assert_output 'alpha_sites=1'
  STOCK_RC=2 DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  run compgen -G "$AGENTCTL_INBOX/*/stock.txt"
  assert_failure
  printf '# none yet\n   \n' > "$HOME/.config/agentctl/copy-stock-repos"
  rm -f "$HOME/stock.args"
  DUPS_JSON='{"pairs":60,"max":60,"over":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  run cat "$AGENTCTL_INBOX"/*/stock.err
  assert_output --partial 'names no repo'
  [ ! -e "$HOME/stock.args" ]
}
