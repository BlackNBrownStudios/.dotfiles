# Which rows dispatch takes, and how it routes the rest

## Projects

- Every project at stage `dev` or later with a repo dispatches, except one whose page carries `#dispatch/off` (Flow's dispatch panel, or `kblab project switch <p> field=dispatch value=off`; finance, which holds bank data, is one). `fleet-dispatch covered` lists the projects that dispatch.
- An off project's rows are not judged: `candidates` says "no worker covers <project>", `suggest` lists them with that reason. Only `start --now` takes one.
- A project dispatch does not list (no lab stage, no repo or checkout, a draft, or no lab project of the profile: `unlisted_projects` in `covered.rs`) or has switched off holds its rows live, on no sheet (`held_project`); they start once the human starts the project.

## Workers

Who may take a row is `~/.config/fleet-dispatch/workers.json`, walked in file order; no worker lists projects. The `board` worker takes rows of either owner on the project's sheet, up to tier 2; the judge reads the tier, so no tag is needed.

- A human-lane row the judge picks starts as an agent row does, and promote gives the row to the agent in place (`kblab board owner <p> <id> agent`, id kept). One it skips stays the human's, and that skip never expires.
- An open human row the human approved (an `#ask/<id>/<option>` gate answered that option, every gate clear) goes to the agent each pass (`take_approved_rows`). A bare `#ask/<id>` approves nothing. A row on the human-merge list (`DISPATCH_T3_SKIP`) stays the human's unless its answer is `start`, which takes that hold tag off before the retag.
- An epic and a parent row (an open row names it in `#of/`) are never judged.

## Tiers

What each tier means is `~/.config/fleet-dispatch/policy.md`, under Tier.

- Tier 3 is CI, gates, runners, build, deploy, harness and tooling. A row whose text starts `ci:` or `infra:` counts as tier 3 whatever its tag says; an untiered item on a cleanup project counts too (`fleet-dispatch item-tier SLUG`).
- A tier-3 row at S or M becomes an item tagged `tier3` (a cleanup row of `DISPATCH_CLEANUP_PROJECTS` also `cleanup`, ranked first), which agent-land lands only with a `Review: ` line in the PR body and checks that ran green.
- The day fill (`run` and `fleet-dispatch fill`) judges the open agent-lane rows of every dev+ project in `DISPATCH_PROFILES` and pulls the ones judged tier 3 and dispatched, under the same room, gates and area hold (`day_rows` in `picks.rs`). It skips `decide:`, device and human-machine rows, the human-merge list (`DISPATCH_T3_SKIP`: release cuts, secrets and auth, prod and data migrations, money), off projects, an untagged gated row and wishes. `fill --dry-run` lists them as `ready` with worker `tier3`.
- A headless harness still stops a tier-3 item at an open PR (`--pr-only`), since it cannot run the review.
- There is no night window: night runs builds and nightlies only.

## Kinds

What kind of work a row is comes from its type prefix (`fix(area):`). `~/.config/fleet-dispatch/kinds.json` routes each kind, keyed by notes-cli's `ROW_TYPES` (`tests/unit/fleet_dispatch/fleet_dispatch_rank.bats` pins the keys). Turning a kind on or off is a line in that file, never code.

- `rank` orders rows the feed ranks alike (a `fix` row goes first among equals).
- `entry` is the skill its session starts on (`/one-shot` for code and for a row with no type).
- `rung` (build, propose, human) and `exit` (pr, report, doc+ask, proof) say how far it goes. A report is a check that opens a PR only when it finds something, so a clean run is unrated. A doc+ask session writes a doc in the project's lab `docs/`, files one ask, records both with `kblab item set <slug> report=<doc> ask=<id>` and closes its row `--proof doc:<path>`. A proof session (the `release` kind, off for board rows) records its live proof in `note=`.
- `enabled` says whether it dispatches at all. A row of a disabled kind, an `epic(` row and a parent row never reach the judge; `suggest` names the reason. A hand `start` still takes an off kind or an epic, and a parent only with `--now`.
- A row's `#size/` tag is its size. The judge's size for an unsized row is written onto it as `#size/x`.

## Route: moving rows no pass will pick

`fleet-dispatch route [--dry-run]` (`src/dispatch/routerows.rs`) takes the move `row-state` gives each unowned row; each pass runs it from its row-state record unless promote is held (`exits_pass`). The contract is `src/dispatch/rowstate_contract.rs`. `--dry-run` prints `<shape|sheet|gate|ungate|link|settle> TAB <project> TAB <id> TAB <why>`. It posts no ask per row.

- shape: a plan rule, a size L or XL row, a row with no brief, a human rule naming no person, a waits skip with no safe gate, and a `duplicate` skip become a shaping item (slug the row id, tagged `shaping`, typed `check`, exit report). The session splits the row into S/M rows or rewrites it in place, or drops a duplicate onto the work it names (`kblab item drop --dup-of` or `--done-by`). A shaping item whose row closes by other hands is cancelled by reap (`cancel_shaped_away`).
- sheet: a human rule naming a capability, a disabled kind and a `DISPATCH_T3_SKIP` row (rule `human-merge`) join the board's decision sheet (`sheet.rs`), recommended sheet with the judge's `capability:`.
- gate: a waits skip the judge read as S/M, clear, agent-only and one area takes the gate its reason names (`#after/<id>` on a board row, or `#pr/<owner>/<repo>/<N>`).
- ungate: an `#after/` on a row dropped or never filed, or on an item with no row that closed cancelled, comes off, or moves to the open rows the dropped row's work went to (`src/dispatch/movedgates.rs`). A dead `#outbox/<slug>` moves to the rows filed `#from/<slug>`. Any other dead gate whose why names its fix (a date, an ask, a failed item to queue again) stays for `starved`.
- link: an open item's unlinked story row is linked to that item.
- settle: a started row no live item names runs reap's own sweeps once, under `.reap` (`route_settle`).
- A row in `## Waiting` whose gate can never clear (group `stuck`) joins its decision sheet with the dead gates taken off.
- The same step gives each size L or `#plan` line of a project's `## Inbox` a one-phase shaping plan item, typed `check(inbox-shape)`, except on a project with inbox off or off dispatch (`inboxplan.rs`).
- An epic, a bench-keyed triage row and `check(epics)` take no move.

## The decision sheet

Every agent row only the human can decide (a route `sheet` move, held failed runs, an ask the judge answered another way) is one line ` - <id> (<rec>): <why>` on its board's one open sheet: an approval ask whose question opens `Decision sheet:` (`agent-ask line` appends to the open one). The row is gated `#ask/<sheet>/line`, which no answer clears. A sheet is posted `--human-yes`: its rows are freed by the human's answer only.

- Options are `recs`, `start-all` and `sheet-all`, never drop. The human may name rows first (`gm-4 sheet, gm-9 start, rest recs`); only a per-row `<id> drop` drops one.
- Reap settles each line (`settle_sheet_line`): start retags the row `#ask/<sheet>`, which the answer clears, so it is gated work; sheet moves it to the human lane, keeping its `capability:` or taking the key the answer names (`gm-4 sheet physical`). A line notes refuses for want of a capability key joins the next sheet as a `(key)` line that only its own `<id> sheet <key>` or `<id> start` settles.
- A line the answer does not decide, and every line of a cancelled sheet, joins the next sheet.
- The ask store, not the rows' gates, says which sheets are open, and each reap tidies them (`tidy_sheets`, `fleet-dispatch store sheets`): a sheet with no open row left is cancelled naming its rows, a finished row's line comes off (`agent-ask unline`), and a later sheet's rows fold onto the board's oldest (ar-13132).
- An `#ask/<id>/<option>/...` gate that names `drop` or `cancel`, on an ask answered with that option alone, reads dead, not clear (`asks::drops`), so no session starts on its row. The human's answer drops the row, in the agent or the human lane; the judge's or an agent's puts an agent row on the sheet and leaves a human row where it is. A bare `#ask/<id>` still clears on any answer.
- Another `#ask/` gate answered with another option (askverdict.rs `other_verdict`): the human's answer is a decision, so it never asks again. Only how it opens decides. Their hold (`later`, `wait`, "not yet"), a no, or anything but the yes on an approval gates the row `#at/<today + DISPATCH_HELD_DAYS>/0900`; their skip, or their pick of a `drop` or `cancel` option, drops it; any other retags it `#ask/<id>`, which the answer clears, so an agent starts it. An `answered:` line on the row sends that agent to the whole answer, to do only what it says: drop work it turned down, date again work it defers. The judge's or an agent's answer holds the row on a hold option, else puts it on the sheet. A cancelled ask closes a row whose done item's PR merged, else is posed again once (`settle_answered_gates`).

## Stage switches

Each stage of the pipeline (`~/.config/agentctl/factory/factory.json`) has one switch, the agent-hold resource its row names (`.local/src/fleet/src/stage_hold.rs`). Each switch is on its connector in agent-web's Flow; `fleet-dispatch stopped` lists each held stage.

- `kblab hold set promote hours=<h> reason="<reason>"` stops every automatic promote (a pass's fill, `fill`, pull-after, triage), each refusal logged as promote `held`.
- A `dispatch` hold stops starts only; the pass still promotes (`held_fill`) unless promote is held too, and green PRs still land headless (`pass.md`). A `validate` item starts under it, waiting only on a runners hold, a restore walk, account room and load, because its review is what lets a built PR land. `start` does not check it.
- A `land` hold stops `kblab land merge` and settle.
- No intake hold exists; a board's `#intake/paused` is its own intake switch.
- The fleet's `runners` hold skips every other runner, but fleet-dispatch (`HOLD_SELF=yes`) still runs each fire and only settles: an item whose session ended with no PR goes back to the queue, and nothing is promoted, judged or started.
- `kblab hold release <stage>` resumes one. A hold the human set (`by: human`) is theirs: release refuses it without `--by human`, which a session passes only with `--quote` of their words.

## Reading what it decided

- `fleet-dispatch candidates`: the open rows it would judge next, one JSON object a line.
- `kblab dispatch list [--json]`: every open agent row (and every row a worker takes) of each dev+ project in `DISPATCH_PROFILES`, in rank order, with `why`, `auto`, the cached verdict or `unjudged`, and whether an active item holds its area. It never judges or queues. `suggest --write` (every real pass runs it) stores the list in `~/.local/state/agentctl/dispatch/candidates.jsonl`, which the hub Candidates folds read.
- `kblab dispatch verdicts` (or `fleet-dispatch report`): the latest verdict per row with size, tier, area and reason.
