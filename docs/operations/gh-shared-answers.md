# One answer for every landing

How the landings on one host ask GitHub once for what they all need (ar-13295). The App and its limits: [github-app.md](github-app.md).

In the hour to 22:20 on 2026-12-31 the fleet made 9080 App reads, and more than a third were the overlay gate of each dotfiles landing asking what another landing had just asked. These cuts remove the repeats:

- Shared answer (`gh_wrap/share.rs`): a caller that sets `GH_SHARE_S=<seconds>` takes the answer another process fetched up to that long ago, and makes no request. Callers asking the same question at once wait for one fetch. `GH_SHARE_S=0` takes no older answer but leaves its own, for a caller about to act on what it reads. Only a successful read that names its repo is kept, in `~/.local/state/gh-calls/shared`, for a day. agent-land sets it on its polls (`POLL_SHARE_S`), on the reads of a wait for its turn on a base (the turn itself is taken on a fresh read), and on a run's workflow path, which never changes (`FIXED_SHARE_S`). Any other `gh` call reads as it always did.
- One pending read a repo (`land/checks.rs`, ar-13439): each PR has one landing watching it, so sharing `gh pr checks` itself saves nothing. A watch first asks for the checks of all the repo's open PRs (`gh pr list --json number,statusCheckRollup`, a shared answer) and waits on when its PR is pending there with nothing red. Any other answer, a failed read included, is followed by the PR's own `gh pr checks`, so a verdict is never a shared answer.
- Kept builds (`land/gate/overlay/fleet_bin.rs`): the first gate to download a run's `agent-core` artifact (that program and `fleet-bin.ids`) leaves it in `~/.cache/agent-land/fleet-bin/<run id>`, and later gates read those. One that no gate has used for 12 hours is removed.
- `gh-run-wait` reads the run itself with one `gh api` call.

In `~/.local/state/gh-calls`, the App's own callers are the rows whose second column starts with `app:`. A row in the bucket `shared` was answered from another caller's read and spent no budget.
