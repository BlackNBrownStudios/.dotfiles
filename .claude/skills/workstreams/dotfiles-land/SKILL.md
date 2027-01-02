---
name: dotfiles-land
description: >-
  Land a change across the dotfiles public/private split: grep decides the repo, one PR per repo. Use whenever you commit under ~/.dotfiles or ~/.dotfiles-private. Never ask "which repo does this go in".
metadata:
  category: workstreams
  tags: [git, pull-requests, dotfiles, landing]
  system: [dispatch, security]
  reviewed: "2026-07-22"
---

# dotfiles-land

Land a change to the dotfiles across the two-repo split without asking obvious questions. The
answer to "which repo?" is always decidable from the filesystem - never an AskUserQuestion.

## Scope and triggers

Land a dotfiles change that spans the TWO-repo public/private split correctly - `~/.dotfiles` (public GitHub `BlackNBrownStudios/.dotfiles`) + `~/.dotfiles-private` (private overlay, stowed alongside). Use whenever you edit anything under `~/.dotfiles` and need to commit/PR/merge it, ESPECIALLY when a file turns out to be gitignored in the public repo (it lives in the private overlay). It tells you which repo each file belongs to (filesystem-decidable, never ask the user), branches + PRs each side separately (a cross-repo change = two PRs, normal), uses a worktree to avoid disturbing an unrelated dirty branch in the private repo, and merges both. Do NOT commit infra/secret-bearing files to the public repo, do NOT ask the user "which repo does this go in" (grep decides), and do NOT mix both repos' changes into one branch. Differs from ingest-prs (generic dirty-tree fan-out / PR-queue drain) - this one encodes the SPECIFIC dotfiles two-repo topology and the public/private classification rule.

## The topology (load-bearing)

| Repo | Path | Remote | Default | Holds |
|---|---|---|---|---|
| PUBLIC | `~/.dotfiles` | `git@github.com:BlackNBrownStudios/.dotfiles.git` | `main` | generic, shareable config |
| PRIVATE overlay | `~/.dotfiles-private` | Forgejo `kblack0610/.dotfiles-private` (its URL: the overlay's `dotfiles-private-remotes`); `git@github.com:Kblack0610/.dotfiles-private.git` is its mirror, remote `github` | `main` | anything referencing internal infra |

- Both are stowed onto `$HOME` (`stow --no-folding .`), so their trees overlap. A runtime file
  like `~/.local/bin/notes-sync` is a stow symlink into ONE of the two repos' working copies.
- The public repo **gitignores** the private-owned files (explicit blocklist in
  `~/.dotfiles/.gitignore`, ~lines 214-230) so they don't double-track. A physical copy may still
  sit in `~/.dotfiles/.local/bin/` (the deployed mirror) - it is gitignored there and TRACKED in
  `~/.dotfiles-private`.
- The public repo runs a **hostname sanitizer** on commit (real internal hostnames are redacted to
  `*.example.internal`). Never assume real hostnames survive in public-tracked files - and never
  hand-write a real internal hostname into a public file (the pre-commit secret scanner blocks it).

## Step 1 - classify every changed/new file (no user input)

For each path you touched:

```bash
git -C ~/.dotfiles check-ignore -v <path>
```

- **Prints a rule** -> file is PRIVATE. Its tracked source is `~/.dotfiles-private/<same relative path>`.
- **Prints nothing** -> file is PUBLIC. Track it in `~/.dotfiles`.

For a NEW file, also grep its content - a match means PRIVATE regardless of the ignore list.
Set `DOMAIN` to your internal domain (the one the sanitizer redacts) so the literal never lands in
a public file:

```bash
DOMAIN='<your-internal-domain>'   # e.g. the LAN/VPN domain the sanitizer rewrites
grep -nE "$DOMAIN|mosquitto|ntfy|nas\.|192\.168|10\.|/\.notes|SOPS|age1|BEGIN [A-Z ]*PRIVATE KEY" <path>
```

Clean + not-ignored -> PUBLIC. Any hit -> PRIVATE (add it to the public `.gitignore` blocklist so
the deployed mirror stays ignored, and track the source in the private repo). Precedent: generic
`notes-termux-bootstrap`/`notes-mobile` are public; infra-bearing
`notes-bootstrap`/`notes-sync`/`notes-watch` are private.

## Step 2 - a cross-repo change is TWO PRs

Split your files into a public set and a private set. Each set = its own branch + PR in its own
repo. This is expected; do not try to force one PR, and do not ask whether to split.

### Public side (`~/.dotfiles`)

Branch off `main`, stage ONLY your files (never `git add -A` - the tree carries unrelated churn
like `waybar/style.css`, `android-suite`), commit (conventional), push, PR.

### Private side (`~/.dotfiles-private`)

If the private repo is clean on `main`: branch, edit, commit, push, PR as normal.

If it is on an **unrelated dirty branch** (common), do NOT stash/switch - use a worktree so that
branch is never touched:

```bash
cd ~/.dotfiles-private && git fetch -q origin
WT=~/.worktrees/dotfiles-private-<slug>        # flat ~/.worktrees layout, never scratch or /tmp
git worktree add -b feat/<slug> "$WT" origin/main
# apply the change in $WT (a private file's pre-edit content == its public mirror, so a
# `cp` of the already-edited public mirror yields exactly your intended hunks - verify with diff)
diff "$WT/<path>" ~/.dotfiles/<path>           # should show ONLY your changes
cp ~/.dotfiles/<path> "$WT/<path>"
( cd "$WT" && bash -n <script> && git add <path> && git commit -m '...' && git push -u origin feat/<slug> )
```

The overlay's PRs are on Forgejo, which `gh` cannot reach: open one with the forgejo-ops skill's "Pull requests" recipe (owner `kblack0610`, repo `.dotfiles-private`, base `main`). A PR opened on the GitHub mirror is closed on sight.

## Step 3 - merge both, then clean up

The user saying "land it" / "merge these" is durable authorization for the whole task - merge both
without re-confirming. Both land with `agent-land`, each from its own checkout, on the session's one
queue item: the first with `--partial`, the last without, which closes the item and its row. Never
`gh pr merge` (forge-guard denies it): agent-land is what records each PR on the item, adds its
`Item:` line, and fast-forwards the stowed checkout once merged (its `live:` line).

```bash
( cd "$WT" && kblab land merge <private#> --item <slug> --partial )   # --item: the PR is outside the item's repo
kblab land merge <public#> --item <slug>              # from the public worktree; add --plan/--phase when a plan has one
```

Order: the PR that provides what the other reads lands first, and the second lands only after the first prints `live:` (or after the manual fast-forward below). A conf key, file or flag lands before the code that reads it; a removal or rename lands the code first and the conf last. Why: a runner whose live code reads a key its live conf lacks exits 78 on its next pass (ar-7311). The example above is the usual private-first case; when the public PR must go first, it takes `--partial` and the private one the closing flags. agent-land's overlay gate holds these cases:

- A private row the public code is checked against and that only the private tree holds (an `admission.json` id, a QUEUE.md-checked fact) is the private-first case, and agent-land's overlay gate holds the public PR until it lands: the queue doc suites run with its head against private main, and a new red refuses, naming the private PR (hc-1859).
- A public PR that deletes a `.local/bin` command, a `.config/shared-hooks` script, a `.local/lib` library or a file under `.local/src` (by its whole path) that a private runner conf's COMMAND, shell script, Python script (by its whole path) or systemd unit still runs or sources is held the same way, the red naming each caller, until the private half that stops calling it is on main; when that half calls a command the same public PR adds, the gate reads the pair as checked both ways and says to land the public PR first, the private one next (ar-12262).
- A public PR that deletes a command, a file or a function a doc in either repo still names in a code span or a fenced block is red too, the red naming the doc and line: a public doc's mention is refused outright and goes in the same PR, a private doc's mention lands first in the private half (ar-12484).
- A public PR that deletes a file home-config's default branch still runs (a role, unit, workflow or script names any file by its `.dotfiles/` path, a stowed one by its path under `$HOME`, or a shell script a `.local/bin` command by name) is refused, naming each caller, until the home-config change that stops calling it lands; when that change needs a command the same PR adds, land the addition first in its own PR, then home-config, then the deletion (ar-13224, ar-13441).
- A row the public tree mirrors (a settings row, which `tests/fixtures/settings/settings.json` must equal byte for byte) is checked both ways, so the private PR is red until public main has the row: open both, land the public one first with `--partial` (the overlay gate passes it when the open private PR makes the pair green and could land at once, and says the private one lands next; a protected file in it without the human's yes, a head that does not hold private main (its checks then prove nothing about the tree that lands, ar-13057), or a red or running check of its own other than its queue doc job, refuses the public PR naming the ask, the merge-up or the check, ar-12342), then land the private one as soon as its checks re-run on the new public main (next paragraph), without waiting for `live:`.
- A private half whose need no suite reads (a new `agent-core` verb its scripts call) looks green at the public base, so the gate says to land it first, but its own checks build against public main and stay red. Then, once that private head holds private main, the gate asks the human (one approve/hold ask, for these two heads only) whether the public PR lands first; on their yes the same `--partial` landing merges it and names the private one to land next. Never `gh pr merge` past the gate: forge-guard blocks it, and the yes is how the pair lands (ar-12969).

When that public PR also makes a conf key required, its runner exits 78 until the private conf is live, so the private landing follows at once.

Push the private branch of a both-ways pair with `DOTFILES_HEAD=<public branch or sha> git push`: its pre-push checks it against that public head in a throwaway worktree built by `~/.dotfiles`, so neither a public worktree's stale build nor public main reads red (ar-12620).

When the public PR goes first and the private PR's checks read public main (the queue doc job compares the factory definition, its pipeline included, and the settings registry with the public fixtures), Forgejo's pull mirror of the public repo must have the merge before the private PR's jobs run. agent-land syncs it as it lands the public PR and waits until the mirror has the merge commit (its `mirror: <repo> has <sha>` line, from the project map's `forgejo_mirror`); the mirror otherwise pulls GitHub every 10 minutes, and a job that runs earlier reads the old fixture and goes red. When the line is missing, says `not synced` or says the mirror still lacks the commit, sync it by hand before you open or push the private PR: `curl -fsS -X POST -H "Authorization: token $(forgejo-token)" "https://$(jq -r .forges.forgejo ~/.config/shared-hooks/project-map.json)/api/v1/repos/kblack0610/.dotfiles/mirror-sync"` (the host is the project map's `forges.forgejo`, as agent-land reads it). `forgejo-token` is the bot fleet-worker, which has write on the mirror since ar-8930. On any refusal, wait for the mirror's own pull (`mirror_interval` 10m0s) until `GET repos/kblack0610/.dotfiles/git/commits/<merge sha>` answers, then push a new head on the private PR (or open it, if it is not open yet). Likewise, if a job already went red on the old mirror, push a new head once it has synced; an agent cannot re-run a Forgejo job. Why: #202 went red on a mirror 4 minutes behind (ar-1282), and .dotfiles-private#358 after #5320 (ar-8672).

Each run prints `live:` once it fast-forwards that stowed checkout. When a run has no `live:` line (the checkout was dirty or off main), run `git fetch` THEN `git merge --ff-only origin/main` there on main (fetch first: the merge is server-side, so the local ref is stale).

Cleanup: `wt reap "$WT"`, which refuses a live session (a refusal is the answer, leave the tree); delete the local feature branches it keeps, since `-d` keeps a squash-merged one. Leave the
private repo's unrelated dirty branch exactly as you found it (a worktree never disturbs it).

## Guardrails

- Never commit an infra/secret-bearing file to the public repo. When unsure, grep (Step 1) - don't ask.
- Never `git add -A` a dotfiles tree; stage explicit paths.
- Never ask the user which repo a file belongs to - the filesystem answers it.
- Never `--delete-branch` an unmerged PR; never merge a conflicted / failing-CI PR.
