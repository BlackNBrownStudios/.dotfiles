# The work ledger

What the queue's done items record, who writes each field, and who reads it. The code is `.local/src/fleet/src/queue/` (`items.rs` derives the read fields, `outcome.rs` the verdict, `lists.rs` the reads), `.local/src/fleet/src/land/` and `.local/src/fleet/src/session_outcomes/`. The item file itself is in [item.md](item.md).

## Work ledger

Every unit of agent work is one queue item, and the items are the ledger: live ones in `queued/`, `running/` and `review/`, history in `done/<date>/`. A board row says what is planned; the ledger says what was done, including work that never had a row. Read it with `agent-queue list --json --state all [--since <day>]`, one JSON object per line. `--since` takes `YYYY-MM-DD`, `Nd` or `N`. Without `--since` or `--date`, `done` means today's items only. Other flags: `--state` (`queued`, `held`, `running`, `review`, `done`, `active`, `all`, or several with commas; default `active`), `--date`, `--keys`, `--brief`, `--sizes`, `--cached`. `--keys` and `--brief` go with `--json` and exclude `--sizes`; `--keys` refuses a `--state` that names `queued` without `held`, or the reverse.

Fields that only the item header carries (`slug`, `title`, `project`, `type`, `area`, `plan`, `phases`, `from`, `row`, `agent`, `priority`, `tags`, `after`) are in [item.md](item.md). The ledger adds:

| Field | Meaning | Written by |
| --- | --- | --- |
| `origin`, `by` | How its session started: `run`, `resume`, `hand` or `ask` (the run of an answered ask). A `--running` record has none, which every reader takes as not dispatch. Readers take `by`, derived in one place (`derive_by` in `items.rs`): `run` becomes `dispatch`, `resume` stays, `hand` and `scratch` become `hand`, `ask` stays | `fleet-dispatch` at start |
| `sessions` | Every Claude session id that worked it | `add --running`, `fleet-dispatch start` (it claims the session id it launches, and the resumed id on a resume), `agent-land` |
| `model`, `account`, `owner`, `size` | The model and account it ran on, a board item's owner (`agent` or `human`), and its size (`s`, `m` or `l`: the board row's, else the one it started with, else the task's `#size/` tag; none for an unsized or `xl` item) | `fleet-dispatch` at start. A hand session's `add --running` or own `claim` writes its model (read off its transcript) and account |
| `effort` | The reasoning effort a harness runs the item at, over its default (codex: `-c model_reasoning_effort=`). A lowercase word; `set` refuses anything else | `set` |
| `pr`, `merged` | `<owner>/<repo>#<N>` and the merge commit, proven an ancestor of the base. One PR per repo, space separated, `merged` in the same order (below) | `agent-land` |
| `landed_by` | `<session id>=<owner>/<repo>#<N>`, one pair per PR, for the session that ran its `agent-land`. The nightly outcomes pass credits each session with the PRs it landed from these. For an item with none, it credits an item's only session with all its PRs, so a session whose transcript never printed its PR URL is not read as zero-merge (`session_outcomes/index/mod.rs`) | `agent-land` |
| `salvage` | `<branch>@<sha>`: the work an earlier run left on an open item with no PR. A Codex run's is the origin branch that already holds its head, else a push to `salvage/<slug>` (`agent_codex.rs`). A lost host's and a handoff's come from reap and `handoff`. A resume or the next start begins from it | `agent-codex` when its run ends, `fleet-dispatch` (`settle_tree.rs`) for a lost host, `agent-queue handoff` |
| `handoff`, `handoffs` | The note (a plan file) a run left when it handed the item to a fresh session, which the next brief names first (`handoff_line`, `dispatch/start.rs`), and how many times it has handed off, at most `AGENT_HANDOFF_MAX` (default 2) | `agent-queue handoff` ([contract.md](contract.md)) |
| `branch` | `<branch>@<sha>`: what the session last pushed to origin, so a run lost with its host loses at most the turn in progress. The hook sets `salvage=` too when the item has one | the Stop hook (`stop_hook/git_check.rs`, `record`), after each push to origin |
| `lost` | `<host> <session ids>`: the host whose run reap gave up on when it stopped answering, and that run's sessions, which the Stop hook blocks if their host comes back. The item moves to queued with `--cause lost`, and the next brief names the host and the last note | `fleet-dispatch` (`dispatch/settle_tree.rs`, `settle_state.rs`) |
| `state`, `status` | The directory, and once done `ok`, `failed` or `cancelled` | `agent-queue move` and `drop`, `fleet-dispatch reap` |
| `outcome` | The one landing verdict of a done item, which every reader counts (table below) | `agent-queue` at every close and on a `set` of a done item; `agent-queue backfill-outcome [--days N] [--dry-run]` (default 30 days) for older ones |
| `queued`, `started`, `finished` | UTC times | `add`, the start, the move to `done/` |
| `ready` | When it could first start: the latest of `queued`, the `finished` of its `after:` items and its `at:` tag times, then the later of its `requeued` return and its `outside_cleared`. Never later than `started`. Absent while a hold (an open `after:` item included) holds it, or while `outside_hold` is set on a queued item. Not stored: the one rule `stats` medians its wait by | `list --json` and `show --json` |
| `outside_hold`, `outside_cleared` | Why another open red holds a queued item (`cluster <words>` for a red cluster), and when it last cleared. A clear sets `outside_hold` empty and stamps `outside_cleared`, so the queued age counts only the wait dispatch owns. Written only on a change | `fleet-dispatch` `outside_marks` (`dispatch/marks.rs`) |
| `cost_usd`, `work_min` | Dollars and working minutes, summed over the newest outcome row of each session in `sessions` | the nightly outcomes pass (`session_outcomes/push/ledger.rs`) |
| `gateway_cost_usd` | The metered dollars of an item run on a gateway harness, from the LiteLLM spend tagged `queue:<slug>`. Left unchanged when the read fails, so empty means unknown | the nightly outcomes pass (`session_outcomes/push/gateway.rs`) |

`outcome` is decided in `queue/outcome.rs`, the first line that fits:

| Close | Outcome |
| --- | --- |
| Cancelled | `cancelled` |
| `from` of `canary`, or an end reason on the unrated list (`lib/end-reasons.conf`), however it closed | `unrated` |
| Ok with a `pr:` | `landed` |
| Failed | `failed` |
| Ok, no PR, and any of: a `verify` tag, `from` of `session`, `auto:train` or `ask:*`, a kind whose `kinds.json` `exit` is not `pr` | `unrated` |
| Ok, no PR, otherwise | `no-pr` |

Any other status gets no outcome.

## One PR per repo

An item carries one PR per repo, so a task split across repos lands each PR on its one item. On a landed item (`outcome: landed`), `agent-land` adds a PR from a repo the item does not carry yet and re-runs one it already carries (the first PR's re-run is how a failed board step is retried). It refuses a second PR in one repo, and an item whose bare `pr:<N>` names no repo. Only the first PR closes the row and credits the project. A hand edit sets `pr` and `merged` in one `agent-queue set`, since a new `pr` alone drops `merged`. `fleet-dispatch` `close_row` and credit-backfill's story proof read the first PR; day-log, session-outcomes and the fleet-bench hold read every PR.

## Readers

| Reader | What it takes |
| --- | --- |
| session-outcomes (`session_outcomes/index/mod.rs`) | `sessions`, `landed_by`, `pr` to credit each session |
| `fleet-bench` (`bench/items.rs`, `bench/chain.rs`) | `cost_per_merged_item` sums `cost_usd` and `gateway_cost_usd` over items that landed in the window and carry a cost, as a mean rounded to cents, or `-` when none |
| day-log (`day_log/gather.rs`, `day_log/credits.rs`) | `agent-queue list --json --state all --since <day>` per day |
| hub | `agent-queue list --json` through hub-core (`hub-core/src/queue.rs`); the Projects tab ([tabs-work.md](../../hub-tui/docs/tabs-work.md)) |
| model-lane | `item`: the slug a run served (`model-lane log --item`, `dispatch/lanepick.rs`) |

## The step flow

The step flow has one source, the chain record through `notes log --steps`. `agent-queue stats --flow` reads it one local day at a time (`queue/stats.rs`), and day-log `work.queue` takes that. `fleet-dispatch stats` reads its 1h, 6h and 24h arrivals and `failed_24h` (`dispatch/stats.rs`). Arrivals count each move, so a requeue or a restart counts again. The chain record is not the board (a reopened row counts done twice, and it has no open count at day end), so day-log `work.board` still replays the notes' git history (`day_log/board.rs`).
