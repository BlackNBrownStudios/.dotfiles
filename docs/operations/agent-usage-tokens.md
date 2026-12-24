# Daily token usage

`agent-usage tokens` runs in the fleet crate's `src/usage/tokens/`. It joins the existing recall, burn and Langfuse readers into the `token-usage` store's daily JSON snapshots. The store registry selects the directory; `TOKENS_DIR` overrides it for fixtures.

| Command | Result |
|---|---|
| `agent-usage tokens snapshot [--date YYYY-MM-DD]` | Writes a finished local calendar day, yesterday by default, and prints its path and summary. |
| `agent-usage tokens line [--date YYYY-MM-DD]` | Prints the stored summary, newest by default. |
| `agent-usage tokens json --date YYYY-MM-DD` | Prints the stored snapshot. |
| `agent-usage tokens check` | Runs drift, Langfuse read-health and gateway error checks; exits with their highest code. |

A check can select `--drift`, `--langfuse`, `--gateway-errors`, or several flags. Exit 0 means clear, 1 means a finding, and 2 means the check cannot assess fresh data. Checks report findings without stopping sessions.

The snapshot keeps source errors and unavailable figures as null. Tool and skill costs allocate each session's reported spend by carried output or weighted tokens. Unallocated spend stays separate so the totals reconcile. These figures retain the source readers' coverage limits.

Three sections name what a dearer day was made of. All three come from `kblab usage burn`, so they cover this machine and every fleet peer it could read (`peers`), and `kblab usage burn` prints them for any window.

| Section | One row for each | Holds |
|---|---|---|
| `lanes` | model id, Claude Code version, main or subagent thread | Replies, tokens, cost, cost per reply, tool characters per call, and cache writes by cause. Priced from tokens at the window's fitted rates even when the session was billed, so days compare on what replies did. `prefix_change` is cache rewritten with no pause to explain it. |
| `landed_tasks` | model that did most of the task, item size | Tasks landed that day with the median, mean and total of their sessions' whole bill. A task with an unbilled session counts in `unpriced`. |
| `work` | project and queue item type, or origin with no item | Cost, sessions and items. The rows add up to the priced sessions. |

`TOKENS_RECALL_CMD`, `TOKENS_CALLS_CMD`, `TOKENS_BURN_CMD` and `TOKENS_LANGFUSE_CMD` select source commands. `TOKENS_TODAY` fixes the date for tests. Drift compares the newest ratios to the preceding `TOKENS_BASELINE_DAYS` (default 7), requiring three baseline days. `TOKENS_DRIFT_PCT` (25) and `TOKENS_SUSPECT_PCT` (50) set the worse and suspicious-improvement bands. Start context is compared per origin with at least `TOKENS_ORIGIN_MIN` (20) sessions.

Gateway checks count caller errors in `TOKENS_GATEWAY_TRIP` (default `BadRequestError`) at `TOKENS_GATEWAY_MIN` (minimum 1), excluding probe calls. When `SENTINEL_SINCE` falls after the snapshot day began, the check reads Langfuse from that fix watermark to now.

## Troubleshooting

| Symptom | Check and action |
|---|---|
| No snapshot, or newest snapshot over two days old | Inspect the nightly-measure runner's token-usage step, then run `agent-usage tokens snapshot` for the missing finished day. |
| Null figures or source errors | Read the snapshot's `errors` and repair the named source reader. |
| Langfuse unread two consecutive nights | Read the recorded Langfuse error; one failed night alone does not trip its check. |
| Drift reports a sharp improvement | Check the source counters and coverage before treating the drop as savings. |
| Gateway check cannot read since the fix | Repair the live Langfuse read; exit 2 leaves the check unresolved. |
