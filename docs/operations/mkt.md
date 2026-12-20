# mkt: the outbound ledger

`mkt` (`.local/bin/mkt`) keeps the record of everything that goes out for a product: a post, a store listing, an email, a pitch. Each item runs from draft, through the human's review, to sent with its public URL. The Marketing chip of the Departments tab reads the same ledger (plan `can-we-add-aspsecae-hashed-cloud`, P4): open items are its needs, and the Outbound section lists the last 30 days, then the `mkt doctor` count for the product (`mkt doctor: 0 problems`).

## The ledger

One JSONL file per product and month, `~/.agent/outbound/<project>/<YYYY-MM>.jsonl` (`MKT_LEDGER_DIR` moves the root). Every line is an event `{ts, id, event, ...}`, and an item is its events folded by `id` in file order. `mkt` (jq) and hub-core `outbound.rs` (the web and TUI tabs) fold them the same way. An item's files (the draft and its attachments) are copied to `<project>/files/<id>/`, so the review shows what was approved even if the original changes later.

| Event | Written by | Fields |
|---|---|---|
| `draft` | `mkt draft`, `mkt log` for a new item | `project, channel, kind, title, draft, attachments, utm, by` |
| `review` | `mkt draft` once its ask is posted | `ask` |
| `verdict` | `mkt answer`, `mkt skip`, `mkt draft` for an auto release (`reviewed_by: mkt`) | `verdict` (`hand`, `post`, `skip`, `revise`), `reviewed_by`, `note` |
| `sent` | `mkt answer` (an answer with a URL), `mkt log`, `mkt post` | `url, by` |
| `metrics` | `mkt metrics`, by hand | `metrics` (`{name: number}`), `window` (`{from, to, final}`); the newest replaces the last |

An item's id is `YYMMDD-xxxxxx`. Its `utm` is `utm_source=<channel>&utm_medium=<kind>&utm_campaign=<project>&utm_content=<id>`; add it to the links in the draft, so a visit can be traced to the item. A drafter writes `<url>?{utm}`, and `mkt draft` turns the `?` into `&` when the link already has a query (a Play link's `?id=`).

| State | Means |
|---|---|
| `draft` | written, review ask not posted (the ask was refused, or `--no-ask`) |
| `review` | waiting on the human's answer; 7 days or more turns Marketing amber |
| `approved` | answered `hand` with no URL yet (Marketing asks for `mkt log`), or `post` |
| `revise` | the answer was free words: a change to make, then a new draft, and `mkt skip <id>` closes this one |
| `skipped` | answered `skip`, or closed with `mkt skip`; never sent, and not listed under Outbound |
| `sent` | has its public URL |

Kinds: `post listing email pitch press-kit screenshots mockup` (`KINDS` in `mkt`). A channel is any lowercase word (`reddit`, `steam`, `bluesky`).

## Marketing lab layout

Every marketing fact has one file, in the notes tree at `lab/bnb/projects/current/marketing/docs/` (project-map `marketing`, lab `bnb`; `MKT_DOCS_DIR` moves it). Anything else that needs the fact links to that file. `mkt doctor` checks the layout.

| File | Holds |
|---|---|
| `studio/brand.md` | Studio voice, boilerplate, words never used, and the disclosure rules (creator keys, reviews) |
| `products/<key>/positioning.md` | Positioning: alternatives, differentiators, value, who it is for, category, plus dated decisions |
| `products/<key>/claims.yaml` | The claims ledger: every public claim, its status and its evidence |
| `products/<key>/messaging.yaml` | The pitch and its shorter and longer forms, each citing claim ids |
| `products/<key>/launch.md` | A launch kit, when the product has one: paste-ready drafts and the gates by claim id |
| `channels.yaml` | Accounts and the posting mode per product and channel |
| `calendar.yaml` | Dated events and recurring rules |
| `strategies.md` | How each strategy runs (when, steps, cadence, cost, what judges it), headed by its id in backticks |
| `strategies.yaml` | Every strategy as one tracked row: products, mode, status, board row |
| `metrics.yaml` | Every series marketing is judged by: product, source, how it is read, its reader |
| `metrics.md` | The weekly numbers sheet for those series |
| `costs.csv` | Every cost figure with its source and last check |

`<key>` is the product's key in `channels.yaml`. Store and site copy is not here: it lives in the repo that ships it (playground `store/<game>/`, platform `apps/*/mobile/metadata.yaml`) and is written from `messaging.yaml`.

`claims.yaml`:

```yaml
checked: 2026-12-01            # the last date the live rows were seen
claims:
  - id: c1                     # unique in the file, never reused
    text: $8 a month, model costs included, no API keys
    status: pending            # live, pending or retired
    evidence: bnb-platform apps/binks/api/src/llm/user-keys.ts:9-13
    seen: 2026-12-01           # when the evidence was last checked (live rows)
    blocked_by: bk-32          # pending rows: what makes it live
banned:                        # false today; never in copy
  - local-first, runs locally
```

`messaging.yaml`:

```yaml
pitch:                         # the line a post opens with; mkt-drafts reads it
  text: A fast, clean AI chat on your phone or desktop.
  claims: [c3, c5]
forms:                         # other lengths and launch lines
  - id: tagline-60
    text: ...
    claims: [c7, c9]
    held: true                 # optional: cites a claim that is not live yet; never posted while held
```

The pitch and every form not `held` cite only `live` claims. A pitch or form that waits on a claim is `held: true`, and it goes live by dropping `held` once the claim is live; a held pitch reaches the drafter as null.

`strategies.yaml` rows: `id` (the backticked id in `strategies.md`), `name`, `products` (product keys, or `games`, `apps`, `saas`, `all`), `mode` (`auto`: a runner does it; `agent-human`: an agent prepares, the human sends or submits; `human`: the human only, an agent at most lists facts), `status` (`running`, `planned`, `parked` or `dropped`), `row` (the board row id, or null) and `why` for any `human` mode.

`metrics.yaml` rows: `id`, `product`, `metric`, `source`, `how` (the console path or API call), `reader` (the command that pulls it, or null when it is read by hand), `status` (`live`, `waiting` with what it waits on, or `n/a`).

### Channels and calendar

Neither file holds UTM tags, because `mkt` builds them per item as described above.

`channels.yaml`:

| Key | Holds |
|---|---|
| `accounts.<channel>` | `handle` (null when there is no account yet) and `owner`. The last post date is not kept here: `mkt list --project P --json` reads it from the ledger. |
| `products.<key>` | One entry per product. The key is the project-map tracker name, so it is also `--project` and `utm_campaign`. |
| `.shape` | `saas`, `mobile-app`, `pc-game` or `mobile-game`. `strategies.md` says which strategies lead for each shape. |
| `.links` | Public URLs a draft may link, by name (`home`, `steam`, `appstore`, `play`, `site`). |
| `.tag_prefix` | The release tag a new version is read from (`release-state`), when the product has one. |
| `.channels.<channel>` | The posting mode, quoted (see the mode table below). A channel that is not listed is off. |
| `.notes` | What a drafter must know before writing for the product. |

| Mode | Release post (`release:<tag>`) | Week, event and recurring posts |
|---|---|---|
| `"draft"` | Drafted and asked; the human posts it, then answers with the URL or runs `mkt log` | Same |
| `"approve"` | Drafted and asked; `mkt post` sends it once the review is answered `post`, when the channel has a `post_<channel>` | Same |
| `"auto"` | Drafted and sent at once by `mkt draft`, with no approval ask, when the channel has a `post_<channel>` and the item has no image; otherwise asked as in `"approve"` | Asked as in `"approve"` |
| `"off"` | Not drafted | Not drafted |

Every channel that a product or an event names is a key of `accounts`. Reddit, HN, Product Hunt, Steam events and X stay `"draft"`: their rules ban automated posts, and X charges per post.

`calendar.yaml` holds `events` (`id`, `title`, `start`, `end` as inclusive `YYYY-MM-DD`, `products`, `channels`, `source`, `checked`, `notes`) and `recurring` (`id`, `title`, `rule` as `weekly: <day>` or `per-release`, `products`, `channels`, `notes`). The drafter writes for an event within 14 days of its start, on each product's channels that are not off.

## Verbs

- `mkt draft --project P --channel C --kind K [--title T] [--attach F]... <file>` opens an item and posts its review as an approval ask (`agent-ask post --kind approval --agent mkt`). With `--trigger release:<tag>` on a channel in mode `"auto"` that has an adapter, and no image attached, it posts no ask: it sends the item through the adapter at once, then records the verdict `post` with `reviewed_by: mkt` and the send (the URL goes to stderr, the id to stdout). A refused send (over the length limit, a missing account, a provider error) records nothing and posts the normal review ask instead, so the item reaches Waiting. The title defaults to the draft's first line. `--trigger KEY` stores what the draft answers (a tag, a week, an event) on the row, which is how `mkt-drafts` knows not to draft it twice. A `{utm}` in the copied draft is replaced by the item's UTM query string, so a drafter writes `<url>?{utm}`. Image attachments (png, jpg, gif, webp) become the ask's `--preview` images, shown on the Waiting page above the answers and served by agent-web from `/api/asks/<id>/preview/<n>`, only for files inside the ledger. The ask's resume is `run: mkt answer <id>`, so `ask-resume` records the answer with no session waiting on it. The ask carries no session id, so no session gets the answer pasted back to it.
- `mkt answer <id> <ask>` reads the answer. Option `skip` skips the item, `post` sends it through the channel's adapter, `hand`, or a URL with at most two other words ("posted: <url>"), is a hand post whose URL is logged as the send, and other words mean revise. An item no longer in review is refused, so a second run changes nothing.
- `mkt log <id> <url> [--by who]` records a hand post of an approved item. An item already sent is refused.
- `mkt log --project P --channel C --kind K --title T [--by who] [--reviewed-by who] <url>` records something sent outside `mkt draft` as a new item, already sent. `store-console` and `mobile-store-metadata` call this after a store page or listing goes live.
- `mkt post <id> [--dry-run]` sends an item whose verdict is `post` through its channel's adapter (see Adapters) and records the send with the URL it gets back. It refuses an item with any other verdict, a channel with no adapter, and a channel whose mode for the product is not `"approve"` or `"auto"`. `--dry-run` prints the payload the adapter would send, touches neither rbw nor the network, and says on stderr what a real send would refuse.
- `mkt adapters` prints the channels that have an adapter, one per line; `mkt-drafts` reads it to mark auto-send items.
- `mkt skip <id> [--by who]` closes an item that will not go out: a revise once its new draft exists, or a draft whose ask was refused. A sent item is refused.
- `mkt list [--project P] [--state S] [--json]` and `mkt show <id>` read it.
- `mkt metrics <id> <json>` records how a sent item did, `{"metrics": {"wishlist_adds_7d": 9}, "window": {"from": "2026-11-15", "to": "2026-11-21", "final": true}}`: numbers only, `from` to `to` as days. It prints `recorded`, or `unchanged` and writes nothing when the numbers and window match the last ones. Only a sent item takes it. Nothing calls it on a schedule since `mkt-metrics` was retired (ar-4455): it published no value series, so the Marketing tab's result column stays empty until someone records a number by hand. The numbers are `{name: number}`, such as `wishlist_adds_7d` or `search_clicks_7d`; the tab shows the last event as `9 wishlist adds 7d, so far to 2026-11-16`, and a window that is `final` reads without "so far".
- `mkt stale [--max-days N]` lists the approved items with no send whose verdict is more than N days old (3), one `id channel verdict decided title` line each, then a count. Exit 0 means none, 1 means some. An approved item has its answer, so the send (`mkt post`) or `mkt log <id> <url>` is all that is left; if the post is no longer worth sending (a "this week" post a month on, a channel the human turned off since), `mkt skip <id>` closes it. Eight items sat approved from 2026-11-18 to 12-19 with no send (mkt-67), so this is the check that names the next one. Nothing runs it on a schedule yet.
- `mkt doctor [<docs-dir>]` checks the marketing lab against the layout above and prints one line per problem, then a count: `studio/brand.md` has its `## Voice` section; every product in `channels.yaml` has its `positioning.md`, `claims.yaml` and `messaging.yaml`, and every folder under `products/` has a `channels.yaml` entry; no product in `channels.yaml` carries a `pitch`; claim ids are unique with a known status; the pitch and every form not `held` cite only claim ids that exist and are `live`; every `strategies.yaml` row has a heading with its backticked id in `strategies.md`, a known mode and status, a `why` when the mode is `human`, and known products; every `metrics.yaml` row has its fields and a status opening with `live`, `waiting` or `n/a`. Exit 0 is clean, 1 is a problem, 2 is an unreadable docs dir. The dir defaults to `MKT_DOCS_DIR`, else the directory of `channels.yaml`. The Marketing chip runs it on each read: a problem line under `products/<key>/` is that product's amber need, any line not under `products/` is a need on every product, and a doctor that did not answer reads `not read`, never 0.
- `mkt scorecard [--project P] [--json]` is the channel scorecard, rendered from the ledger: one row per project, channel and kind with items sent, sent by hand vs through an adapter (a send `by: mkt`), items still open, the median hours from review ask to verdict, the first and last send, its result (`metrics`: each metric name summed over the latest numbers of its sent items) and its gap (`unmeasured`: the ids of sent items with no `metrics` event; NO_RESULT counts them, and a closing line names them). Skipped items are left out. It replaces a hand-typed metrics sheet (board row mkt-5). Each item's own numbers (see Metrics) are on its row in `mkt show` and the Outbound tables. Visits per item (UTM `utm_content`) wait for Umami; until a channel has visits to judge, nothing asks to drop one.

## Adapters

An adapter is a function `post_<channel>` in `mkt` that sends one item's draft text through the provider's one client in `.local/bin` and prints the public URL. The review ask offers `post` only when the channel has an adapter and its mode for the product is `"approve"` or `"auto"`; otherwise the ask offers `hand` and `skip`. Adapters post text only: an item with an image attachment is refused and goes out by hand.

| Channel | Client | Account (rbw) | URL it records | Limit the client keeps to (read 2026-11-17) |
|---|---|---|---|---|
| `bluesky` | `bluesky-post` | folder `marketing`, entry `bluesky`: username is the handle, password is an app password | `https://bsky.app/profile/<handle>/post/<rkey>` | 300 characters; createSession 30 per 5 minutes, 300 a day |
| `mastodon` | `mastodon-post` | folder `marketing`, entry `mastodon`: password is an access token with `write:statuses`, URL is the instance (`https://gamedev.place`) | the status `url` | 500 characters (`MASTODON_MAX_CHARS`); 300 calls per 5 minutes |
| `discord` | `discord-post --link` | folder `discord`, entry `webhook_<project>`: the product's game channel (`.config/rbw/README.md`, "Discord webhooks") | `https://discord.com/channels/<guild>/<channel>/<message>` | 2000 characters; per-route buckets |

Each client takes `--dry-run`, retries only a 429 (up to 3 times, a wait over 60 s fails), and holds one `flock` per machine. A 5xx or a timeout is not retried, because the post may exist, with one exception: `mkt` passes the item id to `mastodon-post` as its `Idempotency-Key`, so Mastodon retries those too. Credentials go to curl in a config file, never in argv.

Set up a channel (the human makes the account):

1. Make the account and add the rbw entry in the table, then `rbw sync`.
2. Set the channel to `"approve"` for each product in `channels.yaml` that should post through it, or to `"auto"` to have release posts sent with no approval ask (the other triggers are still asked). Start at `"approve"` until one send has gone through. Before the switch, `mkt-drafts plan` lists each `auto-send` item: a tag already under 14 days old goes out on the next run.
3. `mkt post <id> --dry-run` on a drafted item shows the payload; the first real send goes through an approval ask answered `post`.

Reddit, HN, Product Hunt, Steam events and X have no adapter and stay hand posts: answer the ask with the URL, or `mkt log <id> <url>`.

## mkt-drafts

`mkt-drafts` (`.local/bin/mkt-drafts`, runner `agents/mkt-drafts.conf` in the private overlay, daily 07:40) opens a draft per product, channel and trigger through `mkt draft --by mkt-drafts --trigger <key>`, so each lands in the ledger with its approval ask. It plans with no model and makes one call per item, on the conf's budget (`agentctl budget mkt-drafts`); an exit 75 from `agentctl-run` is a BLOCKED run that retries tomorrow. A release on a channel in mode `"auto"` is sent by `mkt draft` right after drafting, with no ask; everything else waits for the human's answer. The conf holds the `tools` lease (`LEASE=tools`, `fleet-failover.md`), since the adapters read rbw and rbw lives only on the tools host. An auto send that is refused leaves its item in review with the ask, and the run ends FAILED (exit 1) so the refusal shows as a red rather than a quiet ask.

Which items it plans, for every product in `channels.yaml` and every channel whose mode is not `"off"`:

| Trigger | When | Key stored on the row |
|---|---|---|
| release | the newest tag with the product's `tag_prefix` is under 14 days old (`release-state changelog --json`, its `at` and `text`) | `release:<tag>` |
| week | user-facing PRs merged in the last 7 days (`release-state merged`), on `bluesky` and `mastodon` only | `week:<ISO week>` |
| event | a `calendar.yaml` event for the product and channel starts within 14 days or is running | `event:<id>` |
| recurring | a `weekly: <day>` rule whose next day is within 3 days | `<id>:<date>` |

A row in the ledger in any state, skipped included, with the same project, channel and trigger counts as drafted, so a skipped draft is not asked again. A decline (the model finds nothing true to say) is a skipped row whose draft file holds the reason. `kind` follows the channel: `listing` for appstore, play and steam, `email` for newsletter, `post` for the rest. `mkt-drafts plan [--json]` prints what a run would do and calls no model; each item says `auto-send` (JSON `auto_send: true`: a release on an `"auto"` channel with an adapter) or `ask`. A send counts against `MAX_DRAFTS` like a draft, and a decline on an `"auto"` channel sends nothing.

Knobs, all env with defaults in the script: `RELEASE_DAYS` 14, `EVENT_DAYS` 14, `RECUR_DAYS` 3, `WEEKLY_CHANNELS`, `MAX_DRAFTS` 6 a run (the rest waits for the next run, so a first run on a long-tagged product is bounded). Not done: no image is attached, since nothing yet says which screenshot belongs to a release (`mkt draft --attach` takes them when something does), and a `per-release` calendar rule is covered by the release trigger instead of a second one.

## costs.csv check

`mkt costs <costs.csv> [--max-age-days N] [--age-only]` lists the marketing benchmark rows due a re-check, one per line (`id`, `item`, why), then a count. A row is due when its `last_checked` is older than N days (183, about 6 months) or not a date, or its `notes` do not open with `verified`; `--age-only` leaves the notes out. Exit 0 means none is due, 1 means some are, and 2 (with an `unreadable:` line) means the file or its header could not be read.

Sentinel runs it monthly with `--age-only` as the watch `mkt-costs-stale` on `~/.notes/lab/bnb/projects/current/marketing/docs/costs.csv`. It pages once when rows go past their re-check date and once when they are clear again. Rows whose notes are not yet verified wait on the quarterly marketing research refresh (mkt-27, which the human kept at 2027-02-11), so the watch leaves them out: red for them told nothing new for months. A row is cleared by re-checking its source and updating `last_checked` and `notes`, which is that refresh's job; plain `mkt costs` still lists the unverified rows.

## Weekly numbers sheet

`metrics.md` in the marketing lab docs is the one sheet of marketing numbers: Play and App Store installs, Steam wishlists and site visits, a row per series and a column per week (Monday to Sunday, newest left). Where each series comes from (console path, API, rbw entry, its reader) is its row in `metrics.yaml`, the only home for that; this section does not repeat it.

- A blank cell is not read yet, `n/a` is a source that cannot give it (no public listing, Umami not deployed), and a number that could not be read is never written as 0.
- Every series is read by hand on the Monday after the week closes. No reader exists: `mkt-metrics` was retired (ar-4455), `store-sales` reads money and not installs, and Search Console waits for the `search_console` rbw entry (ar-3086) and Umami for its deploy (ar-3085). A reader that lands sets `reader` and `status: live` on its `metrics.yaml` row and nothing else.
- It is separate from the ledger's `metrics` event, which holds numbers for one sent item; the sheet holds the weekly totals per store, app and site.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| A channel mode reads as `false` instead of `off` | YAML 1.1 parses a bare `off` as a boolean. Quote every mode (`"off"`). |
| `the review ask for <id> was not posted; the item stays a draft` | agent-ask refused the ask (its error is printed above, often a question over the cap). Fix the cause and draft again, then `mkt skip <id>` the draft left behind. |
| Marketing says `outbound ledger ... quiet` | `~/.agent/outbound/<project>` is not a readable directory. |
| An answered review stays in review | The ask's resume has not run: `ask-resume --dry-run` lists what it would run; `mkt answer <id> <ask>` by hand does the same. |
| `mkt-drafts run` reports BLOCKED | The runner's budget stopped a call (`agentctl budget mkt-drafts`); the undrafted items stay planned and the next run takes them. Raise the day cap only after reading `calls.jsonl`. |
| A product gets no drafts | `mkt-drafts plan` shows why: every channel `"off"`, no tag under 14 days old, or the product has no `tag_prefix` in `channels.yaml`. |
| Release posts go out with no review and should stop | Set the channel back to `"approve"` (asked again) or `"off"` (not drafted) for that product in `channels.yaml`; the next `mkt-drafts` run follows it, and `mkt-drafts plan` shows no `auto-send` item. A release already sent stays sent. |
| `the auto send of <id> on <channel> was refused; it goes to review instead`, and the `mkt-drafts` run is FAILED | The adapter refused it (the error is printed above: length, account, provider; `no Bluesky account` or `no Mastodon account` on a host with no rbw means the run was not on the tools host). The item is in review with its ask; answer it as any other. When the error says `the post may exist`, look at the profile before answering `post`. |
| `<channel> is in mode "draft" for <project>` | The channel is not `"approve"` or `"auto"` for that product in `channels.yaml` (or the file is missing, which reads as off). Post it by hand and `mkt log`, or change the mode. |
| `no Bluesky account` or `no Mastodon account` | The rbw entry in the Adapters table is missing or in another folder: `rbw list --fields folder,name \| grep marketing`, then `rbw sync`. |
| `answered 401` from bluesky-post | The app password was revoked or mistyped; make a new one and replace the entry's password. |
| `not retried, the post may exist` | Look at the profile before running `mkt post` again; the item stays approved until a send is recorded. |
| `has images, and the adapters post text only` | Post it by hand with the image, then `mkt log <id> <url>`. |
| A preview image shows broken on Waiting | The file is not under the ledger, or not an image; agent-web serves only those. `mkt draft` copies attachments there itself. |
