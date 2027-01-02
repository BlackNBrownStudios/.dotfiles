#!/usr/bin/env bats
# The negative controls of tests/helpers/intake_callers.pl, the lint behind agent-queue/docs/doors.md "Doors":
# each builds its own tree. queue_doc.bats scans this repo's real tree, queue_doc_overlay.bats the private one.

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  LINT="$(cd "${BATS_TEST_DIRNAME}/../../.." && pwd)/tests/helpers/intake_callers.pl"
}

@test "Doors negative control: a new caller shows up, and a comment, a message and a hint do not" {
  local root="$BATS_TEST_TMPDIR/scan"
  mkdir -p "$root/.local/bin" "$root/.claude/hooks"
  printf '#!/usr/bin/env bash\nout="$(agent-queue add --project x "y")"\n' > "$root/.local/bin/new-filer"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$t" | agent-queue add --project x\n' > "$root/.local/bin/piped-filer"
  printf '#!/usr/bin/env bash\nAGENT_QUEUE_START=0 agent-queue add --plan p\n' > "$root/.local/bin/env-filer"
  printf '#!/usr/bin/env bash\nnotes ptask "$p" --owner agent add -- "$row"\n' > "$root/.claude/hooks/ptask-filer"
  printf '#!/usr/bin/env bash\n# agent-queue add --project x\ndie "no item: run agent-queue add --running first"\necho "notes ptask <project> --owner agent add"\n' > "$root/.local/bin/hint-only"
  printf 'import subprocess\nsubprocess.run(["agent-queue", "add", "--project", p])\n' > "$root/.local/bin/list-filer.py"
  printf '#!/usr/bin/env bash\nnotes focus add "x"\nagent-queue list --add\n' > "$root/.local/bin/other-notes"
  printf '#!/usr/bin/env bash\nNOTES=notes\n"$NOTES" ptask p --owner agent add -- "$row" </dev/null >/dev/null 2>&1; rc=$?\n' > "$root/.local/bin/notes-var-filer"
  printf '#!/usr/bin/env bash\nkblab item add --project x "y"\n' > "$root/.local/bin/kblab-item"
  printf '#!/usr/bin/env bash\nout="$(kblab item plan "$plan")"\n' > "$root/.local/bin/kblab-plan"
  printf '#!/usr/bin/env bash\nkblab board add x --owner agent -- "$row"\n' > "$root/.local/bin/kblab-board"
  printf 'import subprocess\nsubprocess.run(["kblab", "board", "add", p])\n' > "$root/.local/bin/kblab-list.py"
  printf '#!/usr/bin/env bash\n# kblab item add x\ndie "run kblab item add --running first"\nkblab item list --add\nkblab ask add "q"\n' > "$root/.local/bin/kblab-other"
  run perl "$LINT" "$root"
  assert_success
  assert_output $'.claude/hooks/ptask-filer\n.local/bin/env-filer\n.local/bin/kblab-board\n.local/bin/kblab-item\n.local/bin/kblab-list.py\n.local/bin/kblab-plan\n.local/bin/list-filer.py\n.local/bin/new-filer\n.local/bin/notes-var-filer\n.local/bin/piped-filer'
}

@test "Doors negative control: --exit4 flags a die on a ptask add, and not an exit the caller reads" {
  local root="$BATS_TEST_TMPDIR/scan4" f
  mkdir -p "$root/.local/bin"
  printf '#!/usr/bin/env bash\nnotes ptask p --owner agent add -- "$t" || die "no"\n' > "$root/.local/bin/dies"
  printf '#!/usr/bin/env bash\nout=$(_board add -- "$t") || fail "no"\n' > "$root/.local/bin/fails"
  printf '#!/usr/bin/env bash\n"$NOTES" ptask p --owner agent add -- "$t" || exit 1\n' > "$root/.local/bin/exits"
  printf '#!/usr/bin/env bash\nnotes ptask p --owner agent add -- "$t" || rc=$?\ncase $rc in 0|3|4) ;; esac\n' > "$root/.local/bin/reads"
  printf '#!/usr/bin/env bash\nnotes ptask p --owner agent add -- "$t" || true\n' > "$root/.local/bin/ignores"
  printf '#!/usr/bin/env bash\nout=$(notes ptask p add -- "$t") || return 1   # exit4-ok: no escape any more\n' > "$root/.local/bin/marked"
  printf '#!/usr/bin/env bash\nif ! row="$(notes ptask p add -- "$t")"; then return 1; fi\n' > "$root/.local/bin/ifnot"
  printf '#!/usr/bin/env bash\nagent-queue add --project x "y" || die "no"\n' > "$root/.local/bin/queue-add"
  printf '#!/usr/bin/env bash\nkblab board add p --owner agent -- "$t" || die "no"\n' > "$root/.local/bin/kblab-dies"
  printf '#!/usr/bin/env bash\nkblab board add p -- "$t" || rc=$?\nkblab item add --project x "y" || die "no"\n' > "$root/.local/bin/kblab-reads"
  run perl "$LINT" --exit4 "$root"
  assert_success
  assert_output $'.local/bin/dies:2\n.local/bin/exits:2\n.local/bin/fails:2\n.local/bin/ifnot:2\n.local/bin/kblab-dies:2\n.local/bin/marked:2'
}
