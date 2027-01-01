# Job items

A job item runs one named runner instead of a model session. This doc covers how a job is admitted, started, closed and failed, and the two runners. Code: `fleet/src/queue/admit.rs` (`job_check`), `fleet/src/dispatch/jobs.rs`, `fleet/src/land/run/after.rs` and `fleet/src/deploy_step.rs`. Gates and holds are in [order.md](order.md); the add verbs are in [contract.md](contract.md).

## Job items

An item added with `--mode job --run "<runner> [args]"` runs the runner agentctl `start <runner> --no-block -- <args>`, takes no run unit and no session. The usage is in `queue/usage.txt`.

### Admission

`job_check` refuses an add with:

- no `--run`, or `--running`;
- a runner name that does not match `[a-z0-9][a-z0-9-]*`;
- no `<runner>.conf` in the agentctl agents directory;
- a conf with `KIND=call` or `KIND=persistent`, an `EFFECT` other than `none`, or a `RESTART` set to other than `no`.

`--run` is refused with `--mode oneshot` or `plan`, and on `--plan` items. A blank text becomes `job: <run>`. A job goes straight into the queue only from a human (a terminal, a session they opened, the hub) or agent-land; a board row cannot carry `--run`. `--after` on a job names queue items, not board rows. An `after-deploy-<pr>-...` slug (not ending `-fix`) is accepted only as `--mode job --run 'deploy-step <slug>'`.

### Start

`fleet-dispatch start-jobs` runs each dispatch pass, and in the first round of each kick. It runs only when dispatch is not held. It takes queued items in job mode with no hold.

- A missing conf or bad runner name closes the item failed with a note.
- A busy runner (`agentctl busy <runner>`: a unit running or stopping) leaves the item queued.
- Otherwise it moves the item to running (`--if queued`) and starts the runner. If `agentctl` refuses, the item goes back to queued with `--cause deferred`, its tags restored.
- The start arguments are written one per line in the runner's state dir, read by the runner with `agent-core proof start-args <runner>`, and removed by the stop report.

`fleet-dispatch start-job-item SLUG` starts one by hand. It refuses `--harness`, `--model`, `--host`, `--row` and `--session` (exit 2), exits 1 when the item is not queued and 7 when it is held. An item added, or any close, wakes the kick; a run that stops wakes dispatch so the next queued job starts.

### Close

`fleet-dispatch reap-jobs --grace S` closes running jobs. It matches the first run in `runs.jsonl` with the runner's name started at or after the item's start. A word of WORKED or NOOP closes ok; any other word closes failed. A job with no run record after `DISPATCH_REAP_GRACE` (600 s) and no live unit closes failed.

### Failure session

A runner conf with `JOB_FAIL=session` files a fix item when its job fails (`file_session`, `jobs.rs`), before the close, while the job is still running.

- The slug is the job's first 36 characters plus `-fix`.
- The task is the job's task, a line saying the job ended with its word and is yours to fix, and the last 40 lines of the run's output.
- Priority is the job's, or high when none. Tags are the job's less its time tags. It is added with `--repeat`.
- The fix item takes the items waiting `--after` the job.
- A `fail_filed` record in the runner's state dir stops a duplicate, and stops agentctl paging the failed unit. The unit's failed state is reset so triage files no second row.

### Runners

- `deploy-step` (`agentctl-deploy-step <slug>`, `fleet/src/deploy_step.rs`) runs an After deploy step or after-merge step of a merged PR, on the tools lease holder host, in the repo's checkout. agent-land queues it as `--mode job --run "deploy-step <slug>"` for a one-command step, with `--after` on the merge's after-merge items. The checkout is first brought to the merge (`dotfiles-autopull --now` for the stowed repos, a fast-forward for any other).
- A `deploy-step` step with a `Command:` runs `<command> --check --diff` first. On exit 0 it runs the command. On exit 2 or 4 it runs with `--limit` naming the hosts that are clean, then FAILED naming the rest. An item with `Roles: all` only checks and applies nothing. WORKED on exit 0; FAILED on a non-zero exit, a checkout that lacks the merge or cannot fast-forward, or an unreadable item.
  Output goes to stdout and `$INBOX/<slug>.log` with diff lines dropped. Its conf has `KIND=oneshot`, `EFFECT=none` and `JOB_FAIL=session`.
- `game-build` (`agentctl-game-build`, in the private overlay) cuts a game release with `cut <version> [<sha>]` or re-sends one with `resend <tag> [<players>...]`. It dispatches the release workflows and waits on every run they start. WORKED when all runs succeed, NOOP when the version is already cut, FAILED for a refused dispatch or a red run. The workflows own every check, including the test gate, so the job cannot pass a red. One run at a time: a second start exits 75. Its conf has `KIND=oneshot`, `EFFECT=none`, `JOB_FAIL=session` and an 8 hour `MAX_RUNTIME`.
