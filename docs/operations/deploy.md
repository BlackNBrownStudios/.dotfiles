# Deployment

Two projects share this repo: the [cockpit](#deploying-the-cockpit) and [agent-runtime](#deploying-agent-runtime).

# Deploying the cockpit

There is no server and no release. The cockpit is files in the dotfiles repo, and "deploy" means those files are linked into `$HOME` and the running tmux servers have re-read them.

## Target

The human's own machines (Linux workstation and a Mac). Stow links each tracked file into `$HOME` individually (`stow --no-folding .`), so `~/.tmux.conf`, `~/.local/src/tmux/*` and `~/.config/tmux-servers/*` point at the main checkout, `~/.dotfiles`. Paths stow must not link are listed in `.stow-local-ignore`. Rust binaries (`agent-panel`, `hub`) are built by the installer's `build_local_rust_tools` and linked into `~/.local/bin`.

A machine stowed before `--no-folding` can still hold directory links, so a tool's writes (a `systemctl --user enable`, a cache) land in the checkout and read as dirty. `dotfiles-deploy --check` names each: FOLDED (a directory link with untracked or other-repo paths under it), RUNTIME (a directory link to a checkout dir no repo tracks) and STALE (a dangling link into a checkout). `dotfiles-deploy --apply` repairs them, `--only <dir>` limits it to one directory, and a non-ignored untracked entry blocks that directory, since it may be work in progress. The unattended `--apply --missing` prunes STALE links only, and holds them (HELD) while their checkout is mid-rebase, merge or checkout, detached, or off its default branch. `dirty-mains` (the `dirty-mains` Sentinel watch) names every project checkout holding changes or stashes nobody is working on. `dirty-park` sets what it names aside under `refs/parked/` (old stashes, or named paths), so nothing is deleted: `dirty-park list <repo>` shows each, and `git stash store` or `git checkout <ref> -- <path>` brings one back.

## Ship a change

1. Land it on `main` through a PR. CI (`.github/workflows/tests.yml`) runs the unit and integ tiers, the ui tier in a container, the Rust gate, skill lint and shellcheck. Its `gate` job is the one check `main` requires: the repo ruleset `main: gate required` (no bypass, not strict) refuses a merge or push to `main` whose commit has no green `gate`, read with `gh api repos/BlackNBrownStudios/.dotfiles/rules/branches/main`. Landing through a PR is the workflow, not a rule the ruleset enforces; nothing pushes to `main` directly today.
2. `agent-land` does the rest of the deploy as its live step, `dotfiles-autopull --now`: it fast-forwards the main checkout, links any file the move added and prunes a link to one it removed (`dotfiles-deploy --apply --missing`), runs `cargo build --release` for every Rust tool linked into `~/.local/bin` or by a link the checkout tracks into a crate's build (`.local/bin/agent-queue`) (cargo follows path dependencies such as `hub-core`, and is a no-op when nothing changed), republishes `notes`, which is a copy and not a link, through `notes-bootstrap --build-only`, runs `skill-deploy`, restarts a running user unit named after a tool whose binary is newer than the unit (`agent-web.service`), and restarts a running persistent agentctl runner whose script is newer than its `agentctl@<name>.service` (inbox-triage, sentinel), since a long-lived bash process keeps the code it started with (a change only to a library it sources waits for `agentctl restart <name>`). The deploy goes before the builds, which can take minutes, so a pulled file is linked at once (ar-6981). A home link into a tracked link that dangles until its crate is built (`agent-queue`) is kept, never pruned, so it resolves the moment a build lands, even after a failed one (ar-8362); a new one is linked only once it resolves, so when a build changed a binary the deploy runs once more after the builds. A merge that brings a crate link whose binary the checkout lacks (a new front, or a crate never built there) would leave the command dangling from the fast-forward until that build ends, so the pass first builds it from a `git archive` export of the upstream into the checkout's own `target/` dir, then fast-forwards onto the built binary (ar-8495). That one case is the exception to linking at once: the merge waits for the build, so the old head stays whole meanwhile. A failed early build is logged and the pass goes on as before; a refused merge removes the target dir it made for a crate new to the checkout. Each step prints one `live:` line. A PR merged by hand gets the same at the next shell start (at most every 6h), or now with `dotfiles-autopull --now ~/.dotfiles`. This step is the one owner of the rebuild and the restart: one pass runs at a time (a lock in `~/.cache/dotfiles-autopull/pass.lock`), so landings that finish together restart `agent-web` once, and a session never rebuilds or restarts it by hand after a landing. A `--now` pass waits up to 1500s (`DOTFILES_AUTOPULL_LOCK_SECS`) for the one before it; the shell-start pass skips while one runs. The lock is `flock`, so on the Mac, which ships none, a pass runs unlocked.
3. A failed build leaves the binary on disk in place and says so on a `live:` line; its report is in `~/.cache/dotfiles-autopull/autopull.log`. All builds of one pass, the pre-merge one included, share a 900s budget counted from when the pass takes its lock (`DOTFILES_AUTOPULL_BUILD_SECS`). `hub`, `agent-panel` and `timebox` pick up the new binary on their next start; `agent-web.service` (its unit is in the private overlay) is the only Rust unit restarted today.
4. Re-read the config on every live world: `Prefix+r`, or `tmx reload`. Scripts run fresh on each key, so they need nothing more.
5. Add a new world or repair a missing session with `tmx ensure <world>`. It only creates what is missing.

A worktree is not the deployed copy: links point at the main checkout, so run a script from a worktree by its path to try it. Never test the ui tier on the host (`make -C tests test-ui` runs it in the container).

## Roll back

Revert the PR on `main` (a new revert PR, never a rewrite of pushed history), pull in `~/.dotfiles`, then `tmx reload`. A world whose server died is brought back with `fleet-dispatch restore` (`.local/src/tmux/README.md`, "When a world's server dies").

## Troubleshooting

| Symptom | Cause | Fix |
|---|---|---|
| A `~/.local/bin` command vanished (`command not found: agent-queue`) | A script run with the real `$HOME` removed the link. On 2026-11-18 a mis-edited test ran an `rm "$HOME/.local/bin/agent-queue"` above its `export HOME=<scratch>` line (ar-3037). `dotfiles-deploy` did not do it. Separately, it prunes a dangling link into a checkout only while that checkout is settled on its default branch; mid-rebase, mid-merge, detached or on another branch it holds the link (HELD). | `dotfiles-deploy --apply --missing` relinks every tracked path. A test sets its scratch `HOME` before it touches any `$HOME` path. A command that links to a crate's build (`agent-queue`) keeps its link through a failed build, and comes back with any `cargo build --release` of the crate (ar-8362). |
| `autopull.log` says `cargo build --release (agent-queue) exited 101` with `did not expect repo at ~/.dotfiles/.git to be bare`, though `git status` there works | `core.bare = true` in `~/.dotfiles/.git/config`. git ignores the key while `.git/commondir` exists (agent-run's `sandbox-hold` keeps one only while a sandboxed claude lane runs in a plain clone, since ar-8869); cargo's libgit2 does not. A plain `git init` run with `GIT_DIR` set to a linked worktree's git dir (`.git/worktrees/<name>`, which a git hook inherits) writes it. The 2026-12-07 writer was not found (ar-8496) | The next autopull pass (agent-land's live step, or the shell pass at most every 6h) sets it back to false and logs `core.bare was true in .git/config (file last changed <time>)`; the flag was written then or before. By hand: `git -C ~/.dotfiles config core.bare false`. A script that runs `git init` from a hook unsets git's variables first, as `.githooks/pre-push` does |
| `agent-queue`, `claude-acct`, `agent-ask` or `fleet-bench` says `No such file or directory` or exits 78, or its `--version` exits 3 (`built against bash X, the checkout's is Y`) | `.local/bin/agent-queue`, `.local/bin/claude-acct`, `.local/bin/agent-ask` and `.local/bin/fleet-bench` link to the fleet crate's build (`.local/src/fleet/target/release/<tool>`), which a fresh clone lacks; `wt new` gives each tree it cuts a copy of the main checkout's build (`crate_borrow`, ar-8514) and warns when that copy does not run, as when the main checkout's build is missing or predates the tree's bash, so otherwise only a tree cut another way, or one whose crate edits need their own build, lacks it. Each binary embeds a hash of the bash it fronts (its tool's entry, `lib/*.sh` and any `*.sh` beside the entry) and refuses `--version` when the checkout's differs, which is the window between a pull and its rebuild, or a failed build (ar-8023). | In `~/.dotfiles`, `dotfiles-autopull --now ~/.dotfiles` rebuilds it; by hand, or in such a worktree: `cargo build --release --locked --manifest-path .local/src/fleet/Cargo.toml`. A failed build's report is in `~/.cache/dotfiles-autopull/autopull.log`. `fleet-node ready` names a node whose front is unbuilt or stale. |
| `autopull.log` says `~/.dotfiles: fetch failed, main left at <sha>` though the merge is on GitHub, and a `hub` built before the merge still runs | A pass started outside agent-land (by hand from an agent session, or `fleet-dispatch record` on the lease holder) ran with no ssh-agent key, and the fetch of the `git@github.com` origin was refused. On 2026-12-05 #4641 was not live on the workstation for this reason (ar-7632). | The fetch now runs under `host_creds` (`.local/lib/origin-repo.sh`): GitHub over HTTPS with gh's token. On a host where `gh auth token` fails it still goes over ssh, so run `gh auth login` there, then `dotfiles-autopull --now ~/.dotfiles`. |
| `dotfiles-deploy --check` lists MIRROR for a submodule (`.local/src/gungan`, `muxpoon`, `android-suite`), and `git -C ~/.local/src/<name>` says the gitfile is not a valid repository | `stow --no-folding .` lays a submodule out as a real directory of per-file links, whose `.git` link reads the gitfile from the wrong place. On 2026-12-01 the installer's `apply_dotfiles`, run by fleet-node's ansible apply, did it to all three (ar-6981). | `dotfiles-deploy --apply --only .local/src/<name>` turns a directory holding only those links into one directory link; one holding a file of its own is refused. `apply_dotfiles` now links each submodule this way before stow runs. |

## Not yet in place

- No deploy workflow runs on merge: the forge API check for it is still "not yet" in `.local/src/docs/stages.md`. `agent-land`'s live step deploys on the merging machine only, and `tmx reload` stays a hand step.
- No perf baseline on the target. Worktree creation cost is measured by hand (`.local/src/tmux/README.md`, "Measuring it again").
- Secrets: none are held by this tree. Machine-local state (`~/.config/tmux-servers/hidden`, the dispatch pane map) is per machine and never synced. <!-- skill-drift: ignore (per-machine state, created on first hide) -->

# Deploying agent-runtime

Same shape as the cockpit: no server and no release. The runtime is files in two repos (this one and the private overlay), stowed into `$HOME`, plus the `systemd --user` units `agentctl reload` generates.

## Target

The human's Linux workstation, where the runners, queue and dispatch run unattended with `loginctl enable-linger` so they survive logout. The lease holder runs agent-web and the dispatch singletons and deploys itself by its own `dotfiles-autopull.timer`; on 2026-12-08 that was razer-laptop. Code reaches `~/.local/bin` and `~/.local/src/agent-run/` by stow. Runner confs, roles, routes and the unit template `agentctl@.service` come from the private overlay at `~/.config/agentctl/` and `~/.config/systemd/user/`. Timers are generated into `~/.config/systemd/user/` and are not tracked. The Rust views (`agent-web`, `hub`, `agent-panel`) are built by `build_local_rust_tools` and linked into `~/.local/bin`; `agent-web.service` runs the first. Each agent-web start and stop on the holder appends one JSON line to `~/.agent/unit-exits/agent-web.service.jsonl` (`agent-web-exit`, last 500 kept, synced so any machine reads it): a stop carries systemd's result and the reason a planner wrote to `$XDG_RUNTIME_DIR/unit-stop-reason/<unit>` just before its `systemctl` call (dotfiles-autopull, fleet-lease); a null reason is a stop nobody planned, such as a crash or an OOM kill.

## Ship a change

1. Land it on `main` through a PR (`agent-land <pr>` for a queue item). CI runs the fast tiers, the Rust gate and skill lint. A change to the private overlay is its own PR in that repo.
2. `agent-land`'s live step pulls the checkout that stow points at, links new files, rebuilds the Rust views and restarts `agent-web` (the cockpit's step 2 above). A PR merged by hand: `dotfiles-autopull --now ~/.dotfiles` (or `~/.dotfiles-private`).
3. After a conf, role or timer change: `agentctl reload`. It validates confs, skips an invalid one (shown by `agentctl list` under "invalid"), regenerates timers and runs `daemon-reload`.
4. A Rust crate change needs no step: the live step rebuilds every Rust tool linked into `~/.local/bin` (`agent-web`, `hub`, `agent-panel`, `timebox`) and restarts `agent-web.service` on a new binary.
5. Check: `agentctl list` for each runner's verdict and next run, `agentctl status <name>` for one, `fleet-sessions --json` for the sessions.

A worktree is not the deployed copy: links point at the main checkout, so run a script from a worktree by its path. Do not start a live model call or a daemon from a test on the host.

## Stop and roll back

- Stop everything: `agent-hold set runners "<why>"` (from an agent session add `--until "+4 hours"`; no oneshot starts on any machine until `agent-hold release runners`; `sentinel` and `CRITICAL=yes` reapers keep running). One runner: `agentctl disable <name>`.
- Caps: a runner over its budget exits 75 and pages once; `agentctl budget <name> raise <usd>` lifts it until midnight.
- Roll back by reverting the PR on `main` (a new revert PR, never a rewrite of pushed history), pulling in the checkout, and running `agentctl reload`.

## Beta record

The beta row of `.local/src/docs/stages.md` that no check can prove (kind `human`). Its dated records are in the agent-runtime lab under `docs/evidence/`, and `project-stage-check agent-runtime` prints each on the row it proves; the human attests the row from them:

- External-channel pipeline: none to run. agent-runtime is infra, so it skips the store rows (`stages.md`, "Infra projects").
- One rollback done: `docs/evidence/2026-12-08-rollback.md` (ar-6544). #5092 reverted #4943 (agent-web's Flow moves grid) on `main`, razer-laptop pulled and served the old rule, and #5182 re-landed it.
- Load test at the brief's number: `docs/evidence/2026-12-08-load-test.md` (ar-6544). The copy reached 25 projects, 600 rows and 9385 plans on razer-laptop with no error in 40 reads and 438 queue writes, but the cold page read took 3.9 s at p50 against the brief's 2 s. agent-web logs each request slower than 2 s (`reqlog.rs`, `SLOW`); count them with `journalctl --user -u agent-web --since -7days | rg 'projects/agent-runtime/page .*slow'` on the lease holder. Fast opens are not logged.

## Not yet in place

- No deploy workflow runs on merge: the forge API check for it is still "not yet" in `.local/src/docs/stages.md`. `agent-land`'s live step deploys on the merging machine only, and `agentctl reload` stays a hand step.
- The perf baseline is `docs/evidence/2026-12-08-perf-baseline.md` in the lab, measured on razer-laptop with `queue-baseline runtime`; nothing re-measures it on a schedule. Spend and call volume are watched instead (`~/.config/agentctl/SENTINEL.md`, "Spend alerts").
- Secrets: none are held by either tree. Route and gateway keys are machine-local files under `~/.local/state/`, per machine and never synced; there is no `secrets-sync --check` yet (stage row "P4").
