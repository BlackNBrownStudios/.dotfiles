# one-shot: job mode (a work machine)

A work machine (`machine-role` prints `work`) carries no agent fleet: no `agent-queue`, `kblab land merge`, `schedules-sync`, `fleet-dispatch` or `agent-ask` (`docs/operations/work-machine.md`). The job's records go to its notes profile, which `notes` resolves from the host (`.config/notes/config.toml` `hostname_map`). The steps of `../SKILL.md` not named here run unchanged.

- **Step 1a.** A plan with more than one open phase is built in this session, phase by phase in order, one PR each. There is no chain queue.
- **Step 2.** Skip `schedules-sync` and every `agent-queue` call. `gh pr list --state open --search <words>` and `git worktree list` find work already in flight. The task's record is the plan file plus its PR; there is no item and no `Item:` line. A row on the job's sheet that the work delivers (`kblab board list <project>`, the project from `notes projects`) goes in the PR body as `Task: <id>`.
- **Step 4.** A red you cannot fix goes on the job's sheet: `notes ptask <project> --agent add "<type(area): what is red> #p2"` (`inboxed` with exit 4 means it was sent, not refused), then step 7 in blocked mode.
- **Step 5.** No tier check and no `Item:` line. An `After deploy:` step is run by hand after the merge, or goes on the sheet as above.
- **Step 6.** The landing command is `pr-land`:
  ```bash
  <the project's gate command> && pr-land <N>
  ```
  It waits for the PR's checks, merges the head that passed (through the base's merge queue when it has one) and prints `landed #N <sha>`. Then tick the phase in the plan file and close the sheet row: `kblab board done <project> "<row>" --proof pr:<N>`. Exit 1: a red check, a refused merge or a queue that removed the PR; its last line says which, so fix it and re-run. Exit 3: merge `origin/<base>`, resolve, push, re-run. `--pr-only` skips `pr-land` and leaves the PR open for the human.
- **Step 7.** The `wind-down` skill in job mode (its `references/job-mode.md`). Blocked mode asks the question in this conversation and adds it to the human's sheet (`kblab board add <project> "<the question>"`); there is no `kblab ask add`. Do not arm the teardown on an unanswered question.
- **The go skill** (step 1): its hard gates are unchanged; where it says to file an ask, ask in this conversation.
