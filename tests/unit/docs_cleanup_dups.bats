#!/usr/bin/env bats
# agentctl-docs-cleanup counts restated instructions (skill-drift --dups --check) beside the skill and
# doc drift: any pair is drift and queues the pass, a count of 0 is not,
# knowledge lint drift (the vault, with the knowledge-retired list) queues its own area's pass,
# an open correction chain is drift too, a doc over its cap in a scanned repo is the over-cap area's drift, and a count that cannot be read reads FAILED instead of "no drift". skill-drift is a stub that serves canned JSON.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  export HOME="$BATS_TEST_TMPDIR/home"
  BIN="$HOME/.local/bin"
  export PATH="$BIN:$PATH" # the runner unit declares ~/.local/bin on PATH; the script no longer does
  mkdir -p "$BIN" "$HOME/.local/lib" "$HOME/.agent/lessons"
  # The runner is the fleet crate's front, which finds the tools beside it from its checkout: the copy
  # sits where a build puts it and its .local/bin link where the checkout has it, beside the stubs.
  mkdir -p "$HOME/.local/src/target/release"
  sandbox_share_built "$BATS_TEST_DIRNAME/../../.local/bin/agentctl-docs-cleanup" "$HOME/.local/src/target/release/agentctl-docs-cleanup"
  ln -s ../src/target/release/agentctl-docs-cleanup "$BIN/agentctl-docs-cleanup"
  sandbox_share_built "$BATS_TEST_DIRNAME/../../.local/bin/lessons" "$BIN/lessons"
  cp "$BATS_TEST_DIRNAME/../../.local/bin/docs-renamed-paths" "$BIN/"
  # The lessons copy resolves its store through the repo's helper (agent-store.sh), linked where it looks.
  ln -s "$BATS_TEST_DIRNAME/../../.local/lib/agent-store.sh" "$HOME/.local/lib/agent-store.sh"
  # shape-grow is a stub. --stock: STOCK_OUT is its answer, STOCK_RC its exit, and it records its arguments.
  # --docs: DOCS_OUT_<mirror> (`-` reads `_`) is the list of the mirror it names last, DOCS_RC its exit.
  cat > "$BIN/shape-grow" <<'STUB'
#!/usr/bin/env bash
if [ "$1" = --docs ]; then
  m=$(basename "${!#}" .git); v="DOCS_OUT_${m//-/_}"
  [ -z "${!v-}" ] || printf '%s\n' "${!v}"
  exit "${DOCS_RC:-0}"
fi
printf '%s\n' "$*" > "$HOME/stock.args"
[ -z "${STOCK_OUT-}" ] || printf '%s\n' "$STOCK_OUT"
exit "${STOCK_RC:-0}"
STUB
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
  --dups) [ -n "$DUPS_JSON" ] || exit 2; echo "$DUPS_JSON"; [ "$(jq .pairs <<<"$DUPS_JSON")" = 0 ] || exit 1 ;;
esac
STUB
  chmod +x "$BIN"/*
  # The outcome goes where agentctl reads it, and agent-queue, a tool of the same crate, is called through its stub.
  export AGENTCTL_STATE_DIR="$BATS_TEST_TMPDIR/state" FLEET_TOOL_STUBS="$BIN"
  export AGENTCTL_INBOX="$BATS_TEST_TMPDIR/inbox" DOCS_CLEANUP_LESSONS="$HOME/.agent/lessons" LINT_ARGS="$BATS_TEST_TMPDIR/lint.args"
}

@test "a restated pair is drift: the pass would be queued with the count in its task" {
  DUPS_JSON='{"pairs":3}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'would queue'
  assert_output --partial 'restated pairs 3'
}

@test "negative control: no pair is no drift" {
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'no drift (skills 0, global docs 0, restated pairs 0,'
  run jq .pairs "$AGENTCTL_INBOX"/*/dups.json
  assert_output 0
}

@test "an open correction chain is drift, in the baseline and its summary; one that only reads like a correction is not" {
  printf -- '- **2026-08-18** The backup mirror is alive at zero commits ahead.\n- **2026-08-20** Correction to the 08-18 bullet: zero commits ahead says the backup mirror is reachable.\n' > "$HOME/.agent/lessons/p.md"
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'no drift ('
  assert_output --partial 'correction chains 0,'
  k=$("$BIN/lessons" key "$HOME/.agent/lessons/p.md" 1)
  sed -i "2s/\$/ <!-- supersedes:$k -->/" "$HOME/.agent/lessons/p.md"
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'would queue'
  assert_output --partial 'correction chains 1,'
  run cut -f1,2 "$AGENTCTL_INBOX"/*/chains.tsv
  assert_output $'p.md:2\t1'
  # A marker whose target was reworded away is drift too, listed with target -.
  sed -i "1s/alive/up/" "$HOME/.agent/lessons/p.md"
  rm -rf "${AGENTCTL_INBOX:?}"/*
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_output --partial 'correction chains 1,'
  run cut -f1,2 "$AGENTCTL_INBOX"/*/chains.tsv
  assert_output $'p.md:2\t-'
}

@test "a real run archives a live chain's target by script, so the night counts no chain; a dry run moves nothing" {
  printf -- '- **2026-08-18** The backup mirror is alive at zero commits ahead.\n- **2026-08-20** Correction to the 08-18 bullet: zero commits ahead says the backup mirror is reachable.\n' > "$HOME/.agent/lessons/p.md"
  k=$("$BIN/lessons" key "$HOME/.agent/lessons/p.md" 1)
  sed -i "2s/\$/ <!-- supersedes:$k -->/" "$HOME/.agent/lessons/p.md"
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_output --partial 'correction chains 1,'
  [ ! -e "$HOME/.agent/lessons/_archive/p-superseded.md" ]
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'no drift ('
  assert_output --partial 'correction chains 0,'
  grep -q 'alive at zero commits ahead' "$HOME/.agent/lessons/_archive/p-superseded.md"
  ! grep -q 'alive at zero commits ahead' "$HOME/.agent/lessons/p.md"
}

@test "a count that cannot be read is a failure, not a quiet night" {
  DUPS_JSON= run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_failure 1
  assert_output --partial 'skill-drift --dups --check --json gave no JSON'
}

@test "knowledge drift queues its area's pass, and the lint reads the retired list the runner wrote" {
  KNOWLEDGE_JSON='{"total":2,"classes":{"dated_slug":{"count":1},"retired_command":{"count":1}}}' \
    DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'would queue docs-cleanup-pass-knowledge: '
  assert_output --partial "Docs-cleanup area knowledge: run the"
  assert_output --partial ': knowledge 2. '
  run cat "$LINT_ARGS"
  assert_output --partial "--retired $AGENTCTL_INBOX/"
  run cat "$AGENTCTL_INBOX"/*/retired.tsv
  assert_output "$(printf 'host\tmac-studio\tleft the inventory')"
}

# gate_queue: an agent-queue whose board's intake gate refuses a runner's row, which is no critical work (agent-queue/docs/admission.md "Admission");
# ADD_ARGS records the add's arguments.
gate_queue() {
  cat > "$BIN/agent-queue" <<'STUB'
#!/usr/bin/env bash
[ "$1" = add ] || { echo "{}"; exit 0; }
printf '%s\n' "$*" >> "$ADD_ARGS"
echo "agent-queue: dotfiles takes a session's row only as an evidenced fault at urgent or high (critical work), a plan phase or the person's ask" >&2
exit 6
STUB
  chmod +x "$BIN/agent-queue"
  export ADD_ARGS="$BATS_TEST_TMPDIR/add.args"
}

# The human, 2026-12-08: only critical work reaches a board. A knowledge pass carried #why/sot, which
# the gate admitted at any level; now no pass carries a reason, so the gate keeps it as an improvement.
@test "a knowledge pass carries no #why/sot, meets the intake gate and says so" {
  gate_queue
  KNOWLEDGE_JSON='{"total":2}' DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert_output --partial 'docs-cleanup-pass-knowledge refused by the board'"'"'s intake gate, not filed'
  run cat "$ADD_ARGS"
  assert_output --partial '--slug docs-cleanup-pass-knowledge '
  refute_output --partial '--why'
}

@test "each night's counts are published to the bench store, and --history reads the last nights of every host" {
  gate_queue
  KNOWLEDGE_JSON='{"total":5}' DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup"
  assert_success
  run jq -r '[.night, .host, .knowledge] | @tsv' "$HOME/.agent/bench/docs-cleanup.jsonl"
  assert_output "$(date +%F)	$(uname -n)	5"
  printf '%s\n' '{"night":"2026-12-05","host":"razer-laptop","knowledge":7,"summary":"s5"}' \
    '{"night":"2026-12-06","host":"razer-laptop","knowledge":9,"summary":"old"}' \
    '{"night":"2026-12-06","host":"razer-laptop","knowledge":8,"summary":"s6"}' >> "$HOME/.agent/bench/docs-cleanup.jsonl"
  run "$BIN/agentctl-docs-cleanup" --history 2
  assert_success
  assert_line --index 0 --partial '2026-12-06'
  assert_line --index 0 --partial 'knowledge 8'
  refute_output --partial 'knowledge 9'
  refute_output --partial '2026-12-05'
}

@test "a dry run publishes no count, and --history says so when none exist" {
  KNOWLEDGE_JSON='{"total":2}' DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  [ ! -e "$HOME/.agent/bench/docs-cleanup.jsonl" ]
  [ ! -e "$HOME/.agent/bench/stock.last" ]
  run "$BIN/agentctl-docs-cleanup" --history
  assert_failure 1
  assert_output --partial 'no nightly counts'
}

@test "negative control: zero knowledge drift is no drift" {
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'no drift ('
  assert_output --partial 'knowledge 0, docs over cap ?)'
}

@test "a lint with no JSON or a retired list that fails is a failure, not a quiet night" {
  KNOWLEDGE_JSON='' DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_failure 1
  assert_output --partial 'notes knowledge lint gave no JSON'
  RETIRED_RC=1 DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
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
  STOCK_OUT=$'alpha_sites=345\nover alpha_sites 345 (baseline 300)' STOCK_RC=1 DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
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
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_equal "$(git -C "$m/alpha.git" rev-parse refs/stock/tip)" "$(git -C "$BATS_TEST_TMPDIR/src/alpha" rev-parse HEAD)"
}

@test "the docs over a cap in every mirror are a count and an area whose pass takes the largest one" {
  stock_remote alpha
  stock_remote beta-two
  mkdir -p "$HOME/.config/agentctl"
  printf 'alpha file://%s/remotes/alpha.git\nbeta-two file://%s/remotes/beta-two.git\n' "$BATS_TEST_TMPDIR" "$BATS_TEST_TMPDIR" > "$HOME/.config/agentctl/copy-stock-repos"
  DOCS_OUT_alpha=$'4000 0 a.md\n3200 10 docs/b.md' DOCS_OUT_beta_two='5000 200 docs/c.md' STOCK_OUT='alpha_sites=1' DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'would queue docs-cleanup-pass-over-cap'
  assert_output --partial 'docs over cap 3, the largest docs/c.md in beta-two (5000 words, 200 past the paragraph cap)'
  run cat "$AGENTCTL_INBOX"/*/docs-over.txt
  assert_output $'beta-two 5000 200 docs/c.md\nalpha 4000 0 a.md\nalpha 3200 10 docs/b.md'
  # The --docs runs do not replace the stock's recorded call.
  assert_equal "$(cut -d' ' -f1 "$HOME/stock.args")" "--stock"
  # Negative control: no doc over a cap is a count of 0 and no pass.
  STOCK_OUT='alpha_sites=1' DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'no drift ('
  assert_output --partial 'docs over cap 0)'
  # A list that cannot be taken is unknown, never 0 and never a pass, and the copy stock still stands.
  DOCS_RC=2 DOCS_OUT_alpha='4000 0 a.md' STOCK_OUT='alpha_sites=1' DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'docs over cap ?)'
  refute_output --partial 'over-cap'
  run compgen -G "$AGENTCTL_INBOX/*/docs-over.txt"
  assert_failure
  run cat "$AGENTCTL_INBOX"/*/stock.txt
  assert_output 'alpha_sites=1'
  run cat "$AGENTCTL_INBOX"/*/stock.err
  assert_output --partial 'shape-grow --docs of alpha exited 2'
}

@test "a scan that cannot run (a failed fetch, no list, a list with no repo, shape-grow exit 2) leaves no stock.txt and the pass still runs" {
  stock_remote alpha
  mkdir -p "$HOME/.config/agentctl"
  printf 'alpha file://%s/remotes/alpha.git\ngone file://%s/remotes/gone.git\n' "$BATS_TEST_TMPDIR" "$BATS_TEST_TMPDIR" > "$HOME/.config/agentctl/copy-stock-repos"
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  assert_output --partial 'no drift ('
  run compgen -G "$AGENTCTL_INBOX/*/stock.txt"
  assert_failure
  run cat "$AGENTCTL_INBOX"/*/stock.err
  assert_output --partial 'fetch of gone'
  [ ! -e "$HOME/stock.args" ]
  # Negative control: the same list without the gone repo scans.
  printf 'alpha file://%s/remotes/alpha.git\n' "$BATS_TEST_TMPDIR" > "$HOME/.config/agentctl/copy-stock-repos"
  STOCK_OUT='alpha_sites=1' DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  run cat "$AGENTCTL_INBOX"/*/stock.txt
  assert_output 'alpha_sites=1'
  STOCK_RC=2 DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  run compgen -G "$AGENTCTL_INBOX/*/stock.txt"
  assert_failure
  printf '# none yet\n   \n' > "$HOME/.config/agentctl/copy-stock-repos"
  rm -f "$HOME/stock.args"
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  run cat "$AGENTCTL_INBOX"/*/stock.err
  assert_output --partial 'names no repo'
  [ ! -e "$HOME/stock.args" ]
}

@test "the copy stock is published whole to the bench store as stock.last, which a scan that cannot run leaves as it is" {
  gate_queue
  stock_remote alpha
  mkdir -p "$HOME/.config/agentctl"
  printf 'alpha file://%s/remotes/alpha.git\n' "$BATS_TEST_TMPDIR" > "$HOME/.config/agentctl/copy-stock-repos"
  STOCK_OUT=$'alpha_sites=345\nover alpha_sites 345 (baseline 300)' STOCK_RC=1 DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert [ -s "$HOME/.agent/bench/stock.last" ]
  run grep -c '^over ' "$HOME/.agent/bench/stock.last"
  assert_output 1
  run head -1 "$HOME/.agent/bench/stock.last"
  assert_output --regexp "^# scanned [0-9]+ night [0-9]{8} on $(uname -n)\$"
  # Another host published tonight's good scan (ar-10225); a fetch that fails here leaves it unchanged, since
  # fleet-bench dates it by its scanned line and reads ? only past BENCH_STOCK_MAX_AGE_H.
  printf '# scanned %s night %s on other-host\nalpha_sites=7\n' "$(date +%s)" "$(date +%Y%m%d)" > "$HOME/.agent/bench/stock.last"
  cp "$HOME/.agent/bench/stock.last" "$BATS_TEST_TMPDIR/published"
  printf 'gone file://%s/remotes/gone.git\n' "$BATS_TEST_TMPDIR" > "$HOME/.config/agentctl/copy-stock-repos"
  STOCK_OUT='alpha_sites=1' DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup"
  assert_success
  run cat "$AGENTCTL_INBOX"/*/stock.err
  assert_output --partial 'fetch of gone'
  assert [ -s "$HOME/.agent/bench/stock.last" ]
  cmp "$BATS_TEST_TMPDIR/published" "$HOME/.agent/bench/stock.last"
  # so does a scan that exits 2 after the fetch
  printf 'alpha file://%s/remotes/alpha.git\n' "$BATS_TEST_TMPDIR" > "$HOME/.config/agentctl/copy-stock-repos"
  STOCK_OUT='alpha_sites=1' STOCK_RC=2 DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup"
  assert_success
  assert [ -s "$HOME/.agent/bench/stock.last" ]
  cmp "$BATS_TEST_TMPDIR/published" "$HOME/.agent/bench/stock.last"
}

@test "a Forgejo fetch the configured helpers cannot answer answers from forgejo-token alone; one they answer, or a github.com fetch, carries no helper" {
  export SO_FORGEJO_HOSTS=forge.example # the Forgejo hosts the scan reads, as fleet-forge hosts does
  # git is a stub over the real one: it records each call, CRED_RC is the configured helpers' answer to
  # `credential fill`, and an https fetch succeeds with no network.
  real_git="$(command -v git)"
  cat > "$BIN/git" <<STUB
#!/usr/bin/env bash
printf '%s\n' "\$*" >> "\$HOME/git.args"
case " \$* " in *" fetch "*) printf '%s\n' "\${SO_FORGEJO_HOSTS-unset}" >> "\$HOME/git.env" ;; esac
case " \$* " in
  *" credential fill "*) cat > /dev/null; exit "\${CRED_RC:-128}" ;;
  *" fetch "*https://*) exit 0 ;;
esac
exec "$real_git" "\$@"
STUB
  chmod +x "$BIN"/*
  mkdir -p "$HOME/.config/agentctl"
  printf 'priv https://forge.example/o/priv.git\nconf https://forge.example/o/conf.git\npub https://github.com/o/pub.git\n' > "$HOME/.config/agentctl/copy-stock-repos"
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  helper="-c credential.https://forge.example.helper= -c credential.https://forge.example.helper=$BIN/git-credential-forgejo"
  run grep -cx 'credential fill' "$HOME/git.args"
  assert_output 1 # asked once a scan, not once a repo
  run grep -cF -- "$helper -C $HOME/.cache/agentctl/copy-stock/" "$HOME/git.args"
  assert_output 2
  run grep -F 'https://github.com/o/pub.git' "$HOME/git.args"
  assert_output --regexp '^-C '
  run grep -c 'credential\.' <(grep -F github.com "$HOME/git.args")
  assert_output 0
  run compgen -G "$AGENTCTL_INBOX/*/stock.txt"
  assert_success
  # Negative control: where the configured helpers answer (the workstation's store), the fetch runs as configured.
  rm -f "$HOME/git.args"
  CRED_RC=0 DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  run grep -c 'credential\.' <(grep ' fetch ' "$HOME/git.args")
  assert_output 0
  # With the list only in the runner conf, a helper fetch still carries it, so the helper needs no fleet-forge.
  unset SO_FORGEJO_HOSTS
  conf="${AGENTCTL_CONF_DIR:-$HOME/.config/agentctl/agents}" # where Hosts::from_env reads the runner conf
  mkdir -p "$conf"
  printf 'SO_FORGEJO_HOSTS="forge.example"\n' >> "$conf/nightly-measure.conf"
  rm -f "$HOME/git.env"
  DUPS_JSON='{"pairs":0}' run "$BIN/agentctl-docs-cleanup" --dry-run
  assert_success
  run grep -cx forge.example "$HOME/git.env"
  assert_output 2
}

@test "git-credential-forgejo answers get with forgejo-token for an https host fleet-forge lists, and nothing else" {
  cp "$BATS_TEST_DIRNAME/../../.local/bin/git-credential-forgejo" "$BIN/"
  printf '#!/usr/bin/env bash\necho tok-123\n' > "$BIN/forgejo-token"
  printf '#!/usr/bin/env bash\necho forge.example\n' > "$BIN/fleet-forge"
  chmod +x "$BIN"/*
  unset SO_FORGEJO_HOSTS # the list comes from fleet-forge here
  run "$BIN/git-credential-forgejo" get <<< $'protocol=https\nhost=forge.example\n'
  assert_success
  assert_output $'username=fleet-worker\npassword=tok-123'
  run "$BIN/git-credential-forgejo" store <<< $'protocol=https\nhost=forge.example\nusername=u\npassword=p\n'
  assert_success
  assert_output ''
  # A host fleet-forge does not list, or plain http, never gets the token, however wide the helper is set.
  run "$BIN/git-credential-forgejo" get <<< $'protocol=https\nhost=github.com\n'
  assert_success
  assert_output ''
  run "$BIN/git-credential-forgejo" get <<< $'protocol=http\nhost=forge.example\n'
  assert_success
  assert_output ''
}

@test "git-credential-forgejo answers from SO_FORGEJO_HOSTS where fleet-forge is not built, and fails closed with neither" {
  bats_require_minimum_version 1.5.0
  cp "$BATS_TEST_DIRNAME/../../.local/bin/git-credential-forgejo" "$BIN/"
  printf '#!/usr/bin/env bash\necho tok-123\n' > "$BIN/forgejo-token"
  chmod +x "$BIN"/*
  ln -s "$BIN/no-such-build/fleet-forge" "$BIN/fleet-forge" # the mac-mini's dangling link
  SO_FORGEJO_HOSTS=$'other.example\tforge.example' run "$BIN/git-credential-forgejo" get <<< $'protocol=https\nhost=forge.example\n'
  assert_success
  assert_output $'username=fleet-worker\npassword=tok-123'
  SO_FORGEJO_HOSTS='forge.example' run "$BIN/git-credential-forgejo" get <<< $'protocol=https\nhost=github.com\n'
  assert_success
  assert_output ''
  # A list entry matches a whole host only, never a part of one.
  SO_FORGEJO_HOSTS='forge.example' run "$BIN/git-credential-forgejo" get <<< $'protocol=https\nhost=forge\n'
  assert_output ''
  # Set but empty lists nothing, as fleet-forge reads it.
  SO_FORGEJO_HOSTS='' run "$BIN/git-credential-forgejo" get <<< $'protocol=https\nhost=forge.example\n'
  assert_success
  assert_output ''
  unset SO_FORGEJO_HOSTS
  run --separate-stderr "$BIN/git-credential-forgejo" get <<< $'protocol=https\nhost=forge.example\n'
  assert_success
  assert_output ''
  [[ "$stderr" == *"SO_FORGEJO_HOSTS is unset"* ]]
}
