# Order and gates

How the queue head is ordered and how a gate holds, releases or kills an item. Code: `fleet/src/queue/order.rs` (order), `queue/hold.rs` and `queue/hold/*.rs` (the hold evaluator), `queue/gate.rs`, `queue/asks.rs`, `queue/settleafter.rs`, `dispatch/reconcile.rs` and `dispatch/restorepull.rs`. Item fields are in [item.md](item.md), admission in [admission.md](admission.md), board rows in [board.md](board.md), verbs in [contract.md](contract.md).

## Order

The queue head sorts by these keys, first key first. No project ranks another's work.

1. A `red` tag.
2. A human-placed item: a queued item, not red, whose `pos` is digits (set by agent-queue `place`). Sorted by `pos`.
3. Priority `urgent`.
4. A `sprint` tag.
5. A human's ask: a `#requested` tag with an `asker` that is not `agent`.
6. The priority tier, aged. A queued item with a `ready` time moves up one tier per `--age-step` minutes since `ready`, never above high. Env `AGENT_QUEUE_AGE_STEP`, default 120; 0 turns aging off. A held item has no `ready`, so it ages from when its hold lifts. The priority line is not rewritten. A board row's priority replaces the item's (`row_prio`); a red keeps its own.
7. A chain successor: an item with `after:`, priority urgent or high, and a `plan:`, a `validate` tag or a task naming plan phases. It counts only while it has no hold.
8. The class mix, then the `queued` time.

The class mix is `~/.config/fleet-dispatch/classes.json`: `on`, `window_days`, and classes with a `share`, a `min_live` and the tags, `from`, projects or kinds that put an item in them. An item takes the first class that names one of its tags, then its `from`, project and kind, then the default class. A class's past lead is bounded by `LAG_PLACES` (20). A class with nothing runnable gives up its turns; a held item keeps its place but does not count as a start. The mix applies only when the listing includes queued items. Other tags hold an item but do not reorder it.

## Stacked items

Only a `validate` item stacks on a PR that is not merged. It needs `review_pr:`, exactly one `after:` slug that is live or closed ok, and the PR open. It carries no hold, and its stack is `<author>=<PR>`. `kblab item start` cuts its worktree from that PR's head. A validate item whose `after:` names no author is dead.

If the `after:` item closed ok but the reviewed PR closed unmerged, the item is dead. If that PR is still open, it holds as `pr:<repo> not merged, which <slug> reviewed`.

## Red cleared

A live item or open board row holds on its `after:` item. A red item may clear early when `hold/redgreen.rs` finds main already green. The rule applies when:

- the title has `#why/red-main` and the title or goal names a `*.bats` file;
- the title and goal do not contain `flak`, and it is not a plan phase or plan row;
- it has a project.

The answer is `hub-cases main-green --project|--repo ... --from --by FILE...`. Exit 0 is green, 1 is not green, 2 means the ledger is unreadable, and the hold stays when it cannot say. The answer is cached 600 s. A cleared hold shows as `hold_cleared` in `list --json` and `show --json`, and `gate` reads it clear too.

## Gates

Every hold on an item is a gate. The board spelling is the one to write: `at/HHMM`, `at/YYYY-MM-DD/HHMM`, `pr/<owner>/<repo>/<N>`, `ask/<id>[/<option>...]`, `hold/<resource>`, `rbw/<folder>/<name>`, `nightly/<repo>`, `ci/<owner>/<repo>/<workflow file>/<sha>` and `after/<row>`. The colon spellings (`at:`, `pr:owner/repo#N`, `ask:id=opt`, `hold:`, `rbw:`, `nightly:`, `ci:`) are still read by `queue/gatetag.rs`. `tags.rs` refuses an unreadable tag at add, and a gate tag that `Gate::parse` cannot read is dead.

A gated add goes to its board row: the output is `held <slug> -> <board>:<id> (#<gate>...)` and the exit is 5 (`EX_HELD`), or 6 (`EX_GATED`). Dispatch's own adds and items from `auto:validate` or `auto:stage` may wait in `queued/` on a gate (`queue_holds`). An add with no board row files a new row; a project with no board exits 1. A job never goes to a row (see [jobs.md](jobs.md)).

An item is held while any gate holds. A dead gate never releases. When an item dies, `agent-queue settle-after --all` (run by `kblab dispatch reap`) returns it and the items after it to their board rows, the row carrying the `#ask/`, `#after/` or `#pr/` gate. If an item of the chain has no row, it files one ask. Exit 0; 1 when a return or ask failed; 75 when the queue lock stayed busy. Moving an item to running strips its `hold:` tags.

`after/<id>` holds until every named slug closed ok. A live item holds. Any other close, `dropped` included, is dead. The exception is an item `return` closed whose new row is still on its way (a line waiting for triage, or an open row not linked yet, names it): that wait holds until triage links the row, and goes dead if the line is dropped. A board row id reads through its status: clear is ok, dropped is dead, open is live. A dead `after/<id>` with no row gets a hint from `after_fix` (`gate.rs`): a date is an `at` gate, a four-digit time is an `at` gate, an agent-ask id is an `ask` gate. `fleet-dispatch pull-after <row id> [--queue-only]` promotes open rows gated `#after/<id>` once that item closes ok; nothing is pulled while the promote hold is on, and it runs on the lease holder only.

An item whose body has `## Blocked` with no later `## Unblocked` holds with no `ready` stamp.

## Tags

| Tag | Holds while | Releases | Dead when |
| --- | --- | --- | --- |
| `red` | Never by the tag itself: it puts the item first in the order and lifts no other gate, nor the load, memory and account floors. | n/a | n/a. `add` refuses a second live item with the same `cause:<id>`, on any tag (`addcheck.rs`). |
| `at/` | The clock is before the time. `HHMM` compares same day; the dated form compares the stamp. The clock is `AGENT_QUEUE_NOW` (`HH:MM` or `YYYY-MM-DDTHH:MM`, local), else wall time. | The time passes. | Never. |
| `pr/` | The PR is not merged, or the read failed. MERGED is cached for good; other states for `AGENT_QUEUE_PR_TTL` seconds (default 120). | The PR merges. | The PR closed unmerged. |
| `ask/` | See below. | See below. | See below. |
| `hold/` | `agent-hold check <resource> --no-caller` fails, or a desk rule waits the item. | The check passes. | Never. |
| `rbw/` | The entry is not in `rbw list` yet, or rbw is locked or unreadable. The listing is cached `pr_ttl` seconds on list reads. | The `<folder>/<name>` entry exists. | A malformed spec (`rbw/<folder>/<name>`; `rbw//<name>` for no folder). |
| `nightly/` | The repo's night set has not finished. | See below. | Never. |
| `ci/` | No green run of the workflow at the commit or later on the default branch. GREEN is cached for good; other answers for `pr_ttl` seconds. | A green run lands. | A bad shape, a commit not on the default branch, a Forgejo repo, or a repo with no such workflow. |

### `ask/`

- A bare `ask/<id>` releases on any answer. With options, `ask/<id>/<opt>[/<opt>]` releases when the answer's first word is one of them (case-insensitive, trailing punctuation stripped), when the answer names exactly one of them, or when free text names none and the wanted option is one the ask offers.
- The words `hold`, `wait` and `pause` never release a tag that has other options, so an answer of `hold` leaves the gate held.
- An answer that leads with `reopen` holds, not dead, until its delivery has run.
- A routed ask (`routed_row:` set, not cancelled) holds while it waits on the human's sheet row, and releases when that row is done by `hold`. A routed ask cancelled after routing is cancelled.
- Dead: the id is not an ask, no such ask, the ask is cancelled, or the ask was answered but no option the tag names matches (`asks::dead`). An unreadable ask list holds.
- `add` and `set` refuse a missing or cancelled ask, an ask already answered so the gate is dead, and a bare `ask/<id>` when the ask offers options (name the answers that release the item).

An answered ask on an open board row whose gate is dead is settled by `fleet-dispatch` (`settle_answered_gates`, `dispatch/reconcile.rs`):

| The ask is | Result |
| --- | --- |
| Cancelled, joined to or superseded by another ask | The row's gate is retagged to the new ask. |
| Cancelled, and the row's work already merged | The row closes. |
| Cancelled otherwise | A sheet ask rejoins. A human's cancel drops the row when it says so, else the row goes on the decision sheet. A moot cancel takes the gate off. Any other is posed again once (`repose`), failing that the row goes on the sheet. |
| Pending, gate dead | The row goes on the decision sheet. |
| Answered by the human (`other_verdict`) | Words that open with a hold, an option that is a hold or a no, or any other answer but the yes on an approval, put the row on a dated `at/<today + DISPATCH_HELD_DAYS>/0900` gate. A skip (skip, drop, cancel, abandon, scrap, not needed) drops it. Any other answer starts it. |
| Answered by a judge or agent | A hold slug holds the row. Anything else goes on the decision sheet. |

A row the watch cannot move stays in `stuck_rows` (`dispatch/starved.rs`), which feeds the `queue-starved` watch.

### `hold/`

A grant from `agent-hold grants` matches the item's row id (else slug), an `#of/` epic or its plan slug. A `desk:auth` item also waits while `fleet-presence` says away. Also, an item waits on the gates of its own row and of each row it `takes:`, and on another item ahead of it on a board row it works.

For a resource that `agent-hold desks` lists, one waiter starts: the best `agent-hold classes` rank, then priority, then the oldest file. The rest read `behind <slug>, <class>`, or `behind <slug>, starting` while an item that started on that resource under 10 minutes ago has not yet claimed it.

### `nightly/`

`schedules-sync pending <repo> [--day D]` answers from its state (the night set in `config/ci/nightly.json`, state no older than 30 minutes) and the run ledger. It judges the core `night` workflows, then the `wide` ones.

- Without a date, the newest full run on the base must exist and be finished; an unfinished run holds until 12 hours after it was created.
- With a date, the core run is the newest created that local day. Not started holds until the day ends, then releases.
- A wide run is the newest since the first core run. None holds until 30 minutes after core ends.
- No schedules state, an unlisted repo or an unreadable state holds.
