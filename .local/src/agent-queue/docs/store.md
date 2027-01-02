# The store

How the agent store (`~/.agent`: the queue, the asks, holds, plans and the rest) stays in step across machines. The code is `.local/bin/store-sync`, its parts in `.local/src/store-sync/`, and its merge drivers in the fleet crate's `.local/src/fleet/src/store_sync/`. Remotes, hosts and the private repo are in the private overlay: `~/.config/agentctl/store.env` and `QUEUE.md`.

## Every machine a peer

`~/.agent` is one git repo, and every machine holds a full clone of it. `store-sync` is the one tool that moves it. A clone pushes only after `store-sync join` made it a peer (`.sync/peer`).

Two remotes, both set from `store.env` on each run:

- origin: the one remote a sync fetches and merges from.
- backup: a write-only off-site copy. Nothing is fetched or merged from it. Each sync pushes it a snapshot commit of HEAD's tree, less any file over the host's size limit (100 MB, logged by path and size), on its own `snapshot` branch, built on the last snapshot so it always fast-forwards (`backup_snapshot`, `.local/src/fleet/src/store_sync/backup.rs`). A snapshot goes up after origin holds HEAD, and also when origin is unreachable or keeps refusing the write.

Origin authenticates with this machine's deploy key `~/.ssh/id_agent_sync` when it has one, else the machine's own ssh identities.

## When a sync runs

| Trigger | What it commits |
| --- | --- |
| A write: `agent-queue`, `agent-ask` and `agent-hold` run `store-sync --now --bg` as they exit | The coordination paths, `NOW_PATHS` in `store-sync` (its comment says why each is there), plus any dirty file the merge also changes. See The pace. |
| A read: `store-sync fresh`, when origin is ahead | The same paths as a write, and no others (`--fresh`). |
| A plain sync (fleet-dispatch's pushes) | Every path but the bulk ones (`store-sync=bulk` in `agent.attributes`: the growing logs and per-minute snapshots). |
| The bulk pass: `store-sync.timer`, every 15 minutes (`--bulk`) | Every path. A bulk pass that finds the lock busy leaves `.sync/bulk-want`, and the next `--now` sync through the lock carries every path. |

`plans` is one of the `NOW_PATHS`, so a close and the plan box it ticks reach every machine in one push.

### The pace

A `--now --bg` sync commits at most once a minute per host (`agent-core store-sync pace`, `.local/src/fleet/src/store_sync/pace.rs`). One sync waits the minute out and carries every write made meanwhile, so a peer may lag by a minute. Two kinds go at once: a write under `holds` or `watch-requests`, which another machine waits on, and a sync without `--bg`. Why: a sync per write made most of the 18,779 commits of 2026-12-31 (ar-13273).

### Reading origin before a decision

- Before an item transition (`claim`, `drop`, `return`, `move`, `requeue`, `handoff`, `start`, `reopen`, `restore`), `agent-queue` runs `store-sync fresh <slug>` outside its lock (`transition` in `.local/src/fleet-store/src/queue/setverbs.rs`, `fresh_item` in `lists.rs`). It fetches origin into a ref of its own. When origin changed that item since the merge base, it syncs the coordination paths, waiting at most `FRESH_LOCK_WAIT_S` (60 s) on a running sync and then skipping, so the caller goes on. Otherwise it costs one fetch.
- With no slug, `store-sync fresh` is the whole-store read of fleet-dispatch fill and reap (`fresh_store` in `.local/src/fleet/src/store_sync/fresh.rs`): the fetch alone when origin is in HEAD, else a foreground sync with `--no-backup`. It exits 0 only when the fetched tip is in HEAD. Reap calls it (`stores_fresh` in `.local/src/fleet/src/dispatch/reaploop.rs`) before it settles an item a peer runs, and leaves the item for the next pass when it fails.

## One sync

1. Commit, then fetch origin.
2. Merge, never rebase: a commit may already sit on the other remote.
3. Push origin. A refused push refetches and tries again, `TRIES` (3) rounds. A round lost to another peer's push (git's non-fast-forward, or `cannot lock ref`) costs none of them, up to `PUSH_RACE_S` (90 s); any other refusal still stops after 3.
4. Push backup its snapshot (not with `--no-backup`).

A conflict aborts the merge, keeps every local commit, takes nothing from the remote, logs ERROR with the files and pages once. There is no accept-remote fallback. The same pair is not merged again until HEAD or the remote moves. A merge git or a settle refuses (a local edit it would overwrite, a requeue it cannot keep, local edits that will not commit) is tried again by the next sync; refused in two syncs in a row, it pages once with the files named, and a clean merge resets the count (`.sync/merge-refused-<remote>`). A backup that takes no write for `BACKUP_ALERT_AFTER_S` (an hour) while origin answers pages once, and again on recovery.

## Merge rules

The agent store's rules are one list, `.local/src/store-sync/agent.attributes`, which every sync writes whole into the clone's `info/attributes`, so no peer waits on another's commit. The store's own tracked `.gitattributes` keeps the union logs (`*.jsonl`, `*.log`, `dispatch/log.md`, `lessons/_delivered/*.tsv`) and the regenerated files. `agent-store-check --merges` fails on each file two or more machines modified recently with no rule in either; the `store-merge-rules` watch runs it.

Pick the rule by how the file is written: `union` appended to, `derived` regenerated whole, `lease` the lease holder's state, `text` edited by hand. A file each machine keeps for itself goes in the store's `.gitignore`.

| Driver | Paths | Rule | Code |
| --- | --- | --- | --- |
| `item` | `queue/*/*.md`, `queue/done/*/*.md` | A clean text merge stands. Two closes with different statuses keep the higher of ok > cancelled > failed whole. Otherwise the header merges one key at a time and the body as text; what no rule settles keeps this side's value and puts the other copy in `.sync/lost/` | `merge_item.rs` |
| `plan` | `plans/**/*.md` | Each phase line once, at its furthest tick (`[x]` > `[-]` > `[ ]`); both sides' appended lines, such as Results, kept | `merge_plan.rs` |
| `note` | `sessions/*/*-wind-down.md` | A clean text merge stands, else the local note whole plus each wrap-up block only the other side added | `drivers.rs` `note` |
| `lease` | fleet-home singleton state: `shepherd/*`, `dispatch/headroom.json`, `bench/*.last`, `prs/sync.json`, `quarantine/*`, `event-catalogue/*.json` and the rest in `agent.attributes` | The lease holder's copy wins whole; a machine that cannot tell keeps its own. An edit against a delete settles the same way | `drivers.rs` `lease`, `settle.rs` |
| `mode` | `machine-mode.env` | A mode set by hand stands over another machine's clock write, else the lease rule | `drivers.rs` `mode` |
| `hold` | `holds/*` | Two writes of one hold are one hold: the human's side wins, else the earlier `since:`; the lists keep both sides' entries; `until:` is the later or none | `merge_hold.rs` |
| `ask` | `asks/*/*.md` | A side that settled the ask wins whole over one still pending | `merge_ask.rs` |
| `lesson` | `lessons/**/*.md`, `shepherd/orders.md` | Both sides' appends and removals | `drivers.rs` `lesson` |
| `derived` | `daylog/*.json`, `anchors/*.md` (tracked `.gitattributes`) | A JSON snapshot keeps the local copy whole; an anchor keeps the local `AUTO:START`..`AUTO:END` block and merges the hand-written lines around it as text | `drivers.rs` `derived` |
| `overrides` | `settings/overrides` | By row, sorted | `drivers.rs` `overrides` |

The `item` driver's full order, including requeues, two moves to one state and the append-only `sessions:` and `landed_by:` lists, is the module comment and tests of `merge_item.rs` and `twins.rs`. After the text merge, store-sync settles what git leaves conflicted on its own:

- An item one host closed while another moved it to another open state keeps the closed copy whole (`settle_closes` in `settle.rs`).
- An item both hosts moved where git paired only one move goes to the furthest state, done > review > running > queued (`move_winner`). So does a closed item two hosts reopened to different states, with both sides' edits and the run's own headers kept (ar-13548). A move back toward queued, or two copies in one state, still conflicts.
- An item one host requeued after the other host's run started stays in `queued/` (`keep_requeues` in `twins.rs`).
- A close kept over an open copy is written to the chain record (`record_kept_closes`), so fleet-bench does not count the dropped move as pipeline drift.

## Kept out of the store

`dispatch/panes/`, `compact/` and `spin-down/` are in the store's `.gitignore`: each names a pane or transcript on this machine only. Untracking a path is a commit on every peer before they next merge (`git rm -r --cached <dir>` plus the same `.gitignore` line), or each peer's adds meet the other's deletes as conflicts.

A git checkout under the store (a worktree or a clone) is never committed: no peer holds the commit its gitlink would name. The commit step (`.local/src/fleet/src/store_sync/stage.rs`) leaves it on disk, takes out a gitlink a past sync committed, and logs `WARN: <path> is a nested git checkout, left out of the store`. It does not count as a change, so a background sync of an otherwise clean store still does nothing. Files at that path sync again once the checkout is gone.

## sync.log and the watch

`.sync/sync.log` ends each sync with one line:

| Line | Means |
| --- | --- |
| COMPLETE | origin holds HEAD |
| BACKUP | origin unreachable; the write is on backup's snapshot |
| SKIP | no remote reachable; the commits stay for the next sync |
| ERROR | a conflict, an unjoined clone, or origin did not take HEAD |
| JOIN | a join |

`store-sync-age` (`.local/src/fleet/src/checks/store_sync_age.rs`, the `store-sync-fresh` watch) reads only the newest COMPLETE line, red past 30 minutes. It reads the `.sync/conflict` file, and any file in `.sync/lost/`, as red at once. `--peers` asks each joined worker the same over ssh and counts the store's commits: over 10,000 in 24 h with more than 416 in the last hour is red. It also adds up, per file, the size of each version over the segment cap (`seglog.cap_bytes`): a file that stored over 2 GiB in 24 h and is still at that rate in the last hour is red by name (`.local/src/fleet/src/checks/store_churn.rs`). `--notes` judges the notes store too.

## The notes store

`~/.notes` rides the same engine: `store-sync --store notes`, which `notes-sync` runs for every notes trigger. It has no join and no conf (the clone keeps its own remotes), commits every path, and keeps its log, lock and state in `~/.local/state/notes-sync/`. Runbook: `.local/src/git/NOTES_SYNC_SETUP.md`, "The sync engine".

## Joining a machine

Once per machine; `restore-private-state` (private overlay) runs steps 2 and 3 on a new one.

1. Give the machine a write deploy key on the store repo: `ssh-keygen -t ed25519 -N '' -C "agent-store $(hostname -s)" -f ~/.ssh/id_agent_sync`, then add the `.pub` as a write key (`forgejo-ops`; the repo and host are in `QUEUE.md`).
2. `store-sync join` (`.local/src/fleet/src/store_sync/join.rs`). Stop the sessions and lanes on the machine first when it will take a fresh clone. A clone that is clean and not ahead of origin joins in place. Anything else becomes a fresh clone, the old dir kept at `~/.agent.pre-peer-<stamp>`, and the join merges the old store's own writes into the new clone, leaving out each path origin's history deleted. Never copy files back from the kept dir by hand: a copy re-adds what origin deleted. Join needs origin: backup holds only snapshots, which share no history with origin.
3. `systemctl --user start store-sync.timer fleet-lease.timer`. The public repo tracks both enables as `timers.target.wants` links, so stow enables them.
