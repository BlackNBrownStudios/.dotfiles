---
name: release-runs
description: >-
  Release runs by the numbers: cut-to-live time, runner waits, failures and re-sends against the release before. Use for "how long did the release take", "why are releases slow", "release runs pass N". Fix a failed one: release; planning: release-coordinator.
metadata:
  category: ops
  tags: [release, deploy, timing, failures, runners, steam, testflight]
  system: [deploy]
  reviewed: "2027-01-01"
---

# Release runs

What a release's runs cost, from the cut to live, and a pass that makes the next one faster. The method (finding shape, in flight, baseline, one lever per PR, re-measure, report, proposals, next pass) is `~/.local/src/docs/analysis-streams.md`; read it before a pass. What a release must prove is `~/.local/src/docs/release.md`. This file holds only what is specific to release runs.

## Scope and triggers

- A question: "how long did v0.6.3 take", "how many failures did the last release have", "what held it up". Steps 1 to 4, answered in prose, nothing filed.
- A pass: "why are releases slow", "release runs pass N". Every step.

Not for fixing or re-sending a failed release (`release`), what ships when (`release-coordinator`), or PR and nightly CI (`ci-cleanup`). This skill never cuts, re-runs or re-sends anything.

## Sources

| Question | Command |
|---|---|
| Which releases have numbers, and their trend | `hub releases versions <app>` |
| One release: each cut, workflow, run and job, and the channels it reached | `hub releases page <app> <version> --json` |
| Why its runs went red | `~/.claude/skills/ci-cleanup/ci-failures.py --repo <owner/repo> --days <N>`, with one `--workflow <file>` per release workflow |

`<app>` is a `project` of `hub releases --json`. A repo that ships several games cuts them together: `unity-core-playground` is the repo's own line and holds the Cut run, and each game (`dodginballs`, `apociseum`, `shape-city`) is its own app with its own clock.

## Reading the numbers

- `first_live` is the time from a version's first run to the first channel it reached; each `reached` entry's `after` is the same for that channel. Answer "how long did it take" with these, naming the channel.
- `wall` runs to the end of the last run, so a re-send days later stretches it. Read the runs under the cut before calling a long wall slow.
- `wait` is every job's runner wait summed. Jobs wait side by side, so it can exceed the wall: it measures demand for runners, not delay.
- `failed` reads each run's newest attempt: a run re-run to green is under `reruns`, and a second run of the same workflow under `resends`.
- `no runs` means the cut is older than the run ledger keeps. Say so; never rebuild its numbers by hand.
- `vs` and `wall_vs` compare with the cut before, which may itself be red or stretched by a re-send. Quote both numbers, not only the difference.

## Steps

1. **Pick the versions.** `hub releases versions <app>` for every app cut together. Take the newest finished version and the one before it. A pass asked for a version that reads `no runs` measures the newest ones that have runs, and says so.
2. **Save the baseline.** Each app's page for both versions, one file each, `~/.cache/release-runs/$CLAUDE_CODE_SESSION_ID/<app>-<version>.json`. Delete that session directory at the end.
3. **Find what set the finish.** The run that ended last, then its jobs: the long `wait` or the long `took`. A runner that builds for several apps is one line of work, so list its jobs over all of them, as start, job, minutes waited and minutes run:
   ```bash
   jq -rs '[.[].release.cuts[].workflows[].runs[].jobs[]? | select(.runner == "<runner>")] | sort_by(.started)[] | [(.started | todate), .job, (.wait / 60 | round), ((.took // 0) / 60 | round)] | @tsv' <dir>/*-<version>.json
   ```
   Back-to-back jobs with no gap mean the runner itself is the limit. A short job with a long wait behind work it does not depend on is the lever.
4. **Name the failures.** Run `ci-failures.py` over a window that covers both cuts. Say of each signature whether it is fixed (the PR, and a later release that passed that step), owned by an open row, or open. One seen once and fixed is not a lever.
5. **Rank the levers** per the method. For releases, deletion first means, in order: a job that does not need the scarce runner, a store wait that holds one, a short upload queued behind long builds, build time, and last another machine.
6. **Report** in the shipping repo's own docs (unity-core-playground: `docs/operations/release-runs.md`), current pass only.
7. **Propose and queue** per the method: stream `release-runs`, next pass `release-runs-p<N+1>`. A pass with no release cut since the last one measures nothing: it queues itself a week on and stops.

## Do NOT

- Do not group runs into releases yourself, from tags, run names or `gh run list`: the release page owns that join, and a gap in it is fixed in `hub-core/src/release_graph.rs`.
- Do not call a release slow from `wall` or `wait` alone.
- Do not credit a lever with a faster release when the two releases also differed in games cut, re-sends or load on the runners.
