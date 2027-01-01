# Docs index

What lives in this repo's `docs/` tree. Cross-repo rules (CI, plans, skills, UI, layout) are not here: they live in `~/.local/src/docs/`, indexed by its `README.md`.

## Start here

- [overview.md](overview.md): what the two projects here (notes-cockpit and agent-runtime) do, their features and status.
- [architecture.md](architecture.md): the repo layout and how each project is built.

## Guides

- [desk.md](desk.md): `desk`, which switches the bar and the notifier.
- [kblab-panel.md](kblab-panel.md): `kblab-app`, the home-lab sites in their own windows in a drop-down panel.
- [laptop-keyboard.md](laptop-keyboard.md): `laptop-kbd`, which turns the laptop keyboard off and on.
- [controllers.md](controllers.md): the slot map and per-OS steps for moving the pocket Bluetooth controllers between devices.
- [phone.md](phone.md): the Android phone in Termux: set up, update, the extra-keys row, ssh in, troubleshooting.

## Operations

[operations/](operations/) holds the runbooks and the reference for each operated tool:

- [operations/agent-usage-tokens.md](operations/agent-usage-tokens.md): daily token snapshots, summaries and checks.
- [operations/app-visibility.md](operations/app-visibility.md): where each app shows on the hub TUI, agent-web, the phone and the waybar, and what each surface lacks.
- [operations/boot-cause.md](operations/boot-cause.md): how each boot records how the one before it ended.
- [operations/claude-acct-tokens.md](operations/claude-acct-tokens.md): the long-lived token each Claude account holds.
- [operations/claude-acct-usage.md](operations/claude-acct-usage.md): adding a `claude-acct` usage source, such as a LiteLLM route plus a `litellm-key` row.
- [operations/deploy.md](operations/deploy.md): deploying the cockpit and agent-runtime.
- [operations/event-catalogue.md](operations/event-catalogue.md): the list of events each product sends.
- [operations/fleet-failover.md](operations/fleet-failover.md): which peers could hold the fleet lease, where it sits (pinned, moved only by `fleet-lease pin`), losing a machine, and the pin drill.
- [operations/git-hooks.md](operations/git-hooks.md): the global git hook dispatcher.
- [operations/github-app.md](operations/github-app.md): the GitHub App behind the fleet's `gh` reads.
- [operations/gh-shared-answers.md](operations/gh-shared-answers.md): how landings share one `gh` answer and one CI build.
- [operations/local-llm.md](operations/local-llm.md): the local Qwen and d1-2B models on the workstation.
- [operations/merge-queue.md](operations/merge-queue.md): the merge queue: who goes first, who leads when it is stuck, `kblab land unjam`, and the human's forced merge.
- [operations/ops-visibility.md](operations/ops-visibility.md): every fact the ops site gathers, the hub TUI and agent-web view that draws it, and the facts no view shows.
- [operations/release-state.md](operations/release-state.md): what is pinned and live on each deploy channel.
- [operations/store-reviews.md](operations/store-reviews.md): store reviews and Sentry issues.
- [operations/store-sales.md](operations/store-sales.md): yesterday's store and Steam sales.
- [operations/test-ledger.md](operations/test-ledger.md): the per-case test ledger `hub-cases` writes, its back-fill and troubleshooting.
- [operations/work-machine.md](operations/work-machine.md): a work machine: the role file, `work-deploy` and its manifest, the work-only Claude login.
- [operations/windows-vm.md](operations/windows-vm.md): the Windows 11 VM on the workstation for BrightAuthor and other Windows-only apps.
- [operations/battlenet.md](operations/battlenet.md): the Battle.net launcher and World of Warcraft on the workstation through umu and Proton (`battlenet`).
- [operations/slippi.md](operations/slippi.md): Slippi (Super Smash Bros. Melee online) and a GameCube controller on the workstation.
