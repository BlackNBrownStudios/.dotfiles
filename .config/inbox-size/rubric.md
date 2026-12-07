# The size rubric: what each point count means

A row's effort is its `#pts/<n>` on the scale 1, 2, 3, 5, 8, 13, and its `#size/` is their band (notes-cli `epics::POINTS`, README "points"). Whoever files a row reads this to pick the count; no runner scores rows now (the inbox-size pass is retired).

Points measure the whole job: the agent's work, the tests it needs, CI and review rounds, and anything it waits on. They are not value or priority.

- 1 (size s): a one-line or one-file change with no design and no new test, about 10 minutes.
- 2 (size s): one small PR, the fix or change is already clear, about 10 to 25 minutes.
- 3 (size m): one PR across a few files or with a test to write, about 25 to 60 minutes.
- 5 (size m): one PR with real design, a cross-component change, or a live, device or on-hardware check, about 1 to 2 hours.
- 8 (size l): needs a plan: two to four PRs, more than one repo, or a migration, about half a day.
- 13 (size l): more than a day of work: it should be split into smaller rows.

Go one step up when the row waits on a human answer, a device, a store console or a nightly pass. A check row that only reads a state and reports is 1. When unsure between two, pick the higher.

The minutes are measured agent work, queue start to close, over 1,937 items closed ok 2026-10-20 to 11-12 (p25 10, median 24, p75 54, p90 114 min). They are provisional: re-read when the pts-bands Sentinel watch trips (`fleet-bench sizes --check`: over the last 7 days of closes of rows scored #pts, the median l is not slower than m or m not slower than s; only a small share of the 1,937 items had #pts, so the watch checks the order, not these minutes).
