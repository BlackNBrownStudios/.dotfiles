# What an agent does itself, and what only the human does

Read this before you ask the human to do anything: run a command, click, sign in, label, merge, re-run, download. An agent does every action that is not in the human-only table below, using the tool or credential the first table names. An ask that hands the human an action names the human-only row that makes it theirs, by its key, on a line of its own in `--context` (`capability: <key>`). An action in neither table is the agent's. `kblab ask add` enforces this for a plain question: one its judge types as a physical action or a credential, whose context names no key of the human-only table as `capability: <key>`, is refused at post (`capability_unkeyed` in `.local/bin/agent-ask`, which reads the Key column of that table, so keep each key a backticked first cell). The key is the asker's claim, checked only for being a key; the judge and the human still read the ask. Each human-only row is an index entry for the gate list it cites, and that list is the canonical text: a change to one of those Gates lists (the `agent-machine`, `store-console` and `vendor-accounts` skills, in the private repo) changes its row here in a paired PR. Why: on 2026-11-29 the human got asks to re-run a Forgejo Actions run and merge a Forgejo PR, though the `forgejo` rbw folder holds an admin token; nothing told the filing session to look first.

An action only the human can do is a row on the human sheet, and a choice is an ask, never a row: this is the one rule, and the notes-system skill, QUEUE.md and the agent-ask README link here. Decisions (taste, a private fact, an approval, anything external) are posted with `kblab ask add`, so they carry options, a recommendation and the reopen on the answer, and Needs you counts them under Decide; who answers is the answer judge's policy (`~/.config/agent-ask/policy.md`). This doc covers only who does a thing once it is decided. Why: a decision row on the sheet lost its options and its reopen, and the human answered it more slowly than a pick (ar-8184).

The human sheet has one door for every writer (`human_door` in `.local/src/notes-cli/src/project_tasks/ready.rs`): `ptask add`, an outbox line and triage's `ptask file` of an Inbox line. A move of a row already on a board to the human (`kblab board owner`, `move_door`) needs only the `capability: <key>` line, on the row or a `--detail` given with the move.

- From a session, queue item or runner it takes only a `run(area):` or `check(area):` row whose brief, or a `--detail` given with it, has a `capability: <key>` line naming a key of the table below. An intake runner relaying the person's own words loses only a choice.
- A human-lane `decide(` row from any automated writer, triage's filing of an Inbox line included, is posted as an ask and files no row (`project_tasks/decision.rs`: the title is the question, and `options:`, `recommend:`, `why:` and `context:` detail lines become its flags).
- A person's own row, typed at a terminal, files as typed.
- A routed ask that carries a `check:` closes its own row once that check passes on its host (the due pass, fleet `ask/rowclose.rs`).

## The agent's: do it, never ask

| Action | How |
| --- | --- |
| Anything on the mac-mini: commands, builds, installs, sudo (no password), the desktop, clicking dialogs, signing in, approving a 2FA prompt, typing a password that is in rbw, reading an account page | `agent-machine` skill; its Gates list is the only exception |
| Anything on razer, asus and hp-victus | ssh; the global CLAUDE.md "Prefer skills" section |
| A GitHub PR in the human's own repos: open, merge (a `.github/workflows` change only past a second agent's review), re-run a workflow, comment, add any label except `gate-change` | `gh`, the `gh-workflows` skill, under the landing rule and its carve-outs (global CLAUDE.md, "Land changes": ask first for another's repo or another session's dirty files) and critical-work review (`~/.config/agent-ask/policy.md`: a PR touching a gate merges only on a second agent's pass) |
| Forgejo, the same way: re-run an Actions run, merge a PR as a squash or a merge commit | the Forgejo API with the token `forgejo-token` prints, the non-admin bot `fleet-worker`'s (`forgejo-ops` skill), never an admin's or a `write:package` token |
| DNS, tunnels, zones | `cloudflare-ops`, the `cloudflare` rbw folder |
| A cluster, a deploy, a restart | `k8s-ops` from the workstation, which holds the cluster login |
| A credential for a service we run (Forgejo, mem0, LiteLLM) | its admin path into SOPS, home-config `docs/credentials.md` |
| A credential that already exists | `rbw list`, the repo's SOPS files, `env`; reuse it for the job and scope it was made for, for any service, GitHub included |
| A new API key at a service whose login is in rbw, a new dev-vendor or partner account | `vendor-accounts`; its Gates list is the exception, and a store console's keys are `store-credential` below |
| Store forms, attestations, agreement renewals, private-track releases, public store release buttons (submit for review, release, start rollout, publish; the human, 2026-12-06, ar-7792), read-only reporting keys, tester keys | `store-console`, under its standing permission |
| Checking that the human did something (a package installed, a label applied, a file present) | read the evidence (`pacman -Q`, `gh pr view`, `ls`), then answer the ask on it |

## The human's: ask, naming the key

| Key | Action | What holds it to the human |
| --- | --- | --- |
| `sudo-workstation` | `sudo` or `su` on the workstation | `.claude/settings.json` `permissions.deny` |
| `gate-label` | apply (or re-apply) the `gate-change` label on a PR that loosens a gate, in a repo whose gate-guard caller passes `--hold` (none since 2026-11-29) | `.local/bin/gate-guard` counts only the human's labeling event; skip-guard refuses an agent |
| `pay` | pay anything: a card, a top-up, a paid plan, a store fee | the Gates of `agent-machine`, `store-console`, `vendor-accounts` |
| `outage-land` | run `kblab land merge <pr> --outage`: merge past the required `gate` check during a GitHub Actions or Webhooks incident, on a run of the PR's picked tests on a fleet worker, by the commands the repo's `.agent-land/outage` names at the PR's base (the human's approval of the provider-status plan, 2026-12-03, row ar-7477). On BlackNBrownStudios/.dotfiles it always refuses: ruleset 27228315 has no bypass actor, and the human chose not to add one (2026-12-06, row ar-7616), so a land there waits out the outage | `agent-land` refuses `--outage` unless its caller is the human, as `--admin`, and `agent-land store outage-gate` (`.local/src/fleet/src/land/outage.rs`) refuses with no incident, with checks on the head, or on a ruleset that reads `current_user_can_bypass: never` |
| `rotate-credential` | revoke or rotate a credential something already uses; change an account's own login, password, 2FA or billing | `agent-machine` and `vendor-accounts` Gates |
| `github-lock` | add, rotate or delete a GitHub deploy key, ruleset or environment, such as a mirror deploy key (home-config `scripts/forgejo/mirror-deploy-key.sh`); this key also takes a rotation of one, ahead of `rotate-credential`; set or delete a GitHub Actions variable | `.claude/hooks/release-guard.py`, which denies the `gh api` and `curl` writes to `keys`, `rulesets` and `environments` and `gh repo deploy-key add/delete`, and every write of an Actions variable |
| `queue-unjam` | run `kblab land unjam <pr>...`: open the merge queue ruleset's bypass, merge the named PRs past the queue, close it again (the human's approval of the plan, 2026-12-23, ar-1304) | the `unjam` verb of agent-land (`.local/src/fleet/src/land/unjam.rs`) refuses a caller with an agent above it; `.claude/hooks/release-guard.py` refuses an agent's ruleset write |
| `protected-file` | merge a PR that changes a file `.config/agent-ask/protected-files.md` names; `kblab land merge` posts the ask itself | the `protected-gate` op of agent-land (`.local/src/fleet/src/land/protected.rs`) |
| `forgejo-admin` | act on Forgejo with an admin token: change a branch protection rule, an org, or who may write a repo | the agents' login, `fleet-worker`, is no admin and Forgejo refuses it with a 403 (home-config `docs/runbooks/fleet-worker.md`, Forgejo bot token) |
| `outside-credential` | a login at a service we do not run, when no credential in rbw, SOPS or `env` fits (say where you looked) | global CLAUDE.md, Auth-State Safety |
| `local-auth-state` | edit local login state: credential files, keyrings, browser sessions, `~/.config/gh` | global CLAUDE.md, Auth-State Safety; `permissions.deny` |
| `macos-privacy` | the macOS privacy grant and its consent prompts on the mini | `agent-machine` Gates |
| `identity` | an identity document, a tax form, a company fact found nowhere in rbw or the repos | `vendor-accounts` Gates |
| `store-credential` | make, download or rotate a store credential other than a read-only reporting key or a tester key (upload service accounts, App Store Connect keys with other access, a Steam build account), and its `rbw add` | `store-console` Gates |
| `legal-term` | accept a term counsel flags, or a personal-party agreement other than a free utility account | `vendor-accounts` Gates |
| `delete-account` | delete an account that holds data or keys | `vendor-accounts` Gates |
| `physical` | be somewhere, or wear, press or plug in hardware that nothing an agent reaches can stand in for | no agent has a body |
| `security-click` | a phone sign-in prompt whose device, place or time does not match the sign-in the agent started | `store-console` Gates |
| `fleet-lease-pin` | move the fleet lease: `fleet-lease pin <host>`, or `fleet-node drill failover`, which pins it away and back (the human's word, 2026-12-15, row ar-9816) | `cmd_pin` (`.local/src/fleet/src/lease/verbs.rs`) and `fleet-node drill failover` (`.local/src/fleet/src/node/drill/failover.rs`) refuse every caller `agent_core::settings::not_the_human` names: an agent session, or one the process tree does not show |

Waking or powering on a host the inventory marks `offline_by_design` (home-config `ansible/inventory.yml`) is never asked of the human (the human, 2026-12-31), and `kblab ask add` refuses it. Leave the host out; it takes the change when it is next up. Why: a laptop kept for travel sleeps for weeks, and each merge asked for it again.

A playtest and a phone, screen or gamepad check are never asked of the human (the human, 2026-12-22, row ar-9410). An agent runs them on an emulator, a virtual gamepad, scripted clients or a fleet machine, and writes down what that could not show. Why: they sat on the human's sheet as `physical` rows nobody would do.

A row moves between the tables only on the human's word, in a PR to this file that names it. A tool that refuses an agent an action in the first table is a fault: fix it or file it (`kblab board add <board> --owner agent`), and never hand the action to the human instead.
