# shellcheck shell=bash
# shellcheck disable=SC2034 # TRIAGE, PROJ and SHEET are read by the suite that loads this file
# The fixture of inbox_triage.bats: its setup, the model and tool stubs, and the sheet helpers.
# A file of its own so the suite stays under the 1,500-line test cap (shape-grow, #4230) until
# ar-6969 splits it.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  [ -n "${NOTES_BIN:-}" ] || skip "NOTES_BIN names no built notes"
  ln -sf "$NOTES_BIN" "$SANDBOX/bin/notes"
  TRIAGE="$REPO_ROOT/.local/bin/agentctl-inbox-triage"
  PROJ="$HOME/.notes/lab/projects/current"
  SHEET="$PROJ/scratch/README.md"
  mkdir -p "$PROJ/scratch" "$PROJ/other" "$HOME/.config/notes"
  : >"$PROJ/scratch/summary.md"
  : >"$PROJ/other/summary.md"
  printf 'vault = "~/.notes"\n[profile.personal]\nroot = "~/.notes/lab"\n' >"$HOME/.config/notes/config.toml"
  printf '%s\n' '# other' '' 'Version: v0.1.0' '' '## Inbox' '' '## Tasks' '' >"$PROJ/other/README.md"
  export PROJECT_MAP_FILE="$SANDBOX/map.json" NOTES_CONFIG="$HOME/.config/notes/config.toml" NOTES_NO_LAB_REFRESH=1
  unset NOTES_PROFILE
  echo '{"trackers": {"scratch": {"code": "sc"}, "other": {"code": "ot"}}}' >"$PROJECT_MAP_FILE"
  export INBOX_TRIAGE_CMD=model-stub INBOX_BACKLOG_CMD=model-stub
  # Call k keeps its prompt in prompt.<k>.txt as well as prompt.txt, and replies model.out.<k>
  # when a test gave one (answer_call), else model.out.
  cat >"$SANDBOX/bin/model-stub" <<'STUB'
#!/usr/bin/env bash
echo called >> "$NOTES_FIXTURE/model.log"
k=$(wc -l < "$NOTES_FIXTURE/model.log")
tee "$NOTES_FIXTURE/prompt.$k.txt" > "$NOTES_FIXTURE/prompt.txt"
if [ -e "$NOTES_FIXTURE/model.out.$k" ]; then cat "$NOTES_FIXTURE/model.out.$k"; else cat "$NOTES_FIXTURE/model.out" 2>/dev/null; fi
STUB
  chmod +x "$SANDBOX/bin/model-stub"
  # The planner's start, recorded: no unit ever starts from a test.
  printf '#!/usr/bin/env bash\necho "$*" >> "$NOTES_FIXTURE/systemctl.log"\n' >"$SANDBOX/bin/systemctl"
  chmod +x "$SANDBOX/bin/systemctl"
  # The inbox page's triage score: judge-eval's cell, canned in judge.json; none written, no score.
  printf '#!/usr/bin/env bash\n[ "$*" = "inbox-triage --json" ] && cat "$NOTES_FIXTURE/judge.json" 2>/dev/null\n' >"$SANDBOX/bin/judge-eval"
  chmod +x "$SANDBOX/bin/judge-eval"
  systems ''
}

# systems <id:aliases>...: the system list `project-stage-check scratch --list` prints (TSV, or
# --json), the vocabulary the triager and `notes ptask` read; none given, it knows no project,
# so a project-stage-check on the host never decides a test's rows.
systems() {
  local s id al tsv="" json=""
  for s in "$@"; do
    [ -n "$s" ] || continue
    id="${s%%:*}" al="${s#*:}"; [ "$al" = "$s" ] && al=""
    tsv+="$id"$'\t'doc$'\t'"$al"$'\t'"the $id"$'\n'
    json+="${json:+,}{\"id\":\"$id\",\"source\":\"doc\",\"aliases\":$(jq -cn --arg a "$al" '$a | split(",") | map(select(. != ""))'),\"is\":\"the $id\"}"
  done
  printf '%s' "$tsv" >"$NOTES_FIXTURE/systems.tsv"
  printf '[%s]' "$json" >"$NOTES_FIXTURE/systems.json"
  cat >"$SANDBOX/bin/project-stage-check" <<'STUB'
#!/usr/bin/env bash
[ "$1" = scratch ] && [ "$2" = --list ] && [ -s "$NOTES_FIXTURE/systems.tsv" ] || { echo "unknown project $1" >&2; exit 2; }
if [ "${3:-}" = --json ]; then cat "$NOTES_FIXTURE/systems.json"; else cat "$NOTES_FIXTURE/systems.tsv"; fi
STUB
  chmod +x "$SANDBOX/bin/project-stage-check"
}

# sheet <inbox lines> <task lines>: scratch's sheet.
sheet() { printf '# scratch\n\nVersion: v0.1.0\n\n## Inbox\n%b\n## Tasks\n%b\n' "$1" "$2" >"$SHEET"; }
# answer <json line>...: what the model replies.
answer() { { echo INBOX-TRIAGE-START; printf '%s\n' "$@"; echo INBOX-TRIAGE-END; } >"$NOTES_FIXTURE/model.out"; }
# answer_call <k> <json line>...: what the model replies to its k-th call only.
answer_call() { local k="$1"; shift; { echo INBOX-TRIAGE-START; printf '%s\n' "$@"; echo INBOX-TRIAGE-END; } >"$NOTES_FIXTURE/model.out.$k"; }
outbox() { printf '# Outbox\n\n## Outbox\n%b' "$1" >"$HOME/.notes/outbox.md"; }
inbox() { sed -n '/^## Inbox/,/^## Tasks/p' "$SHEET"; }
tasks() { sed -n '/^## Tasks/,$p' "$SHEET"; }
