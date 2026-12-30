# The size rubric: what each size means

A row's effort is its `#size/` tag, one of s, m and l (an epic alone takes xl). The weights are notes-cli `epics::WEIGHTS` (s 1, m 3, l 8, xl 21), README "size". Whoever files a row reads this to pick the size; no runner sizes rows now (the inbox-size pass is retired).

A size measures the whole job: the agent's work, the tests it needs, CI and review rounds, and anything it waits on. It is not value or priority.

- s: one small PR whose fix or change is already clear, often one file with no design and no new test, about 10 to 25 minutes.
- m: one PR across a few files, with a test to write, real design, a cross-component change, or a live, device or on-hardware check, about 25 minutes to 2 hours.
- l: needs a plan: two to four PRs, more than one repo, or a migration, about half a day. Work of more than a day is split into smaller rows.

Go one size up when the row waits on a human answer, a device, a store console or a nightly pass. A check row that only reads a state and reports is s. When unsure between two, pick the higher.

The minutes are measured agent work, queue start to close, over 1,937 items closed ok 2026-10-20 to 11-12 (p25 10, median 24, p75 54, p90 114 min). They are provisional: `fleet-bench sizes` measures the work of each size over the last 28 days, and a gap between its table and these minutes is the trigger to re-read them.
