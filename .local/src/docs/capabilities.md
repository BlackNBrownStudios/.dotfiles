# What an agent does itself, and what only the human does

Read this before you ask the human to do anything: run a command, click, sign in, label, merge, re-run, download. An agent does every action that is not in the human-only table below, using the tool or credential the first table names. An ask that hands the human an action names the human-only row that makes it theirs, by its key. An action in neither table is the agent's. Why: on 2026-11-29 the human got asks to re-run a Forgejo Actions run and merge a Forgejo PR, though the `forgejo` rbw folder holds an admin token; nothing told the filing session to look first.

Decisions (taste, a private fact, an approval, anything external) are a different question: who decides is the answer judge's policy (`~/.config/agent-ask/policy.md`). This doc covers only who does a thing once it is decided.

## The agent's: do it, never ask

| Action | How |
| --- | --- |
| Anything on the mac-mini: commands, builds, installs, sudo (no password), the desktop, clicking dialogs, signing in, approving a 2FA prompt, typing a password that is in rbw, reading an account page | `agent-machine` skill; its Gates list is the only exception |
| Anything on razer, asus and hp-victus | ssh; the global CLAUDE.md "Prefer skills" section |
| A GitHub PR: open, merge, re-run a workflow, comment, add any label except `gate-change` | `gh`, the `gh-workflows` skill; landing is standing authorization (global CLAUDE.md, "Land changes") |
| Forgejo: re-run an Actions run, merge a PR in any style (squash or merge commit), repo and runner admin | the Forgejo API with a token from the `forgejo` rbw folder, the `forgejo-ops` skill |
| DNS, tunnels, zones | `cloudflare-ops`, the `cloudflare` rbw folder |
| A cluster, a deploy, a restart | `k8s-ops` from the workstation, which holds the cluster login |
| A credential for a service we run (Forgejo, mem0, LiteLLM) | its admin path into SOPS, home-config `docs/credentials.md` |
| A credential that already exists | `rbw list`, the repo's SOPS files, `env`; reuse it for any service, GitHub included |
| A new API key at a service whose login is in rbw, a new dev-vendor or partner account | `vendor-accounts`; its Gates list is the exception |
| Store forms, attestations, agreement renewals, private-track releases, read-only reporting keys, tester keys | `store-console`, under its standing permission |
| Checking that the human did something (a package installed, a label applied, a file present) | read the evidence (`pacman -Q`, `gh pr view`, `ls`), then answer the ask on it |

## The human's: ask, naming the key

| Key | Action | What holds it to the human |
| --- | --- | --- |
| `sudo-workstation` | `sudo` or `su` on the workstation | `.claude/settings.json` `permissions.deny` |
| `gate-label` | apply (or re-apply) the `gate-change` label on a PR that loosens a gate | `.local/bin/gate-guard` counts only the human's labeling event; skip-guard refuses an agent |
| `pay` | pay anything: a card, a top-up, a paid plan, a store fee | the Gates of `agent-machine`, `store-console`, `vendor-accounts` |
| `release-button` | a public store release button (submit for review, release, start rollout, publish) | `store-console` Gates |
| `rotate-credential` | revoke or rotate a credential something already uses; change an account's own login, password, 2FA or billing | `agent-machine` and `vendor-accounts` Gates |
| `outside-credential` | a login at a service we do not run, when no credential in rbw, SOPS or `env` fits (say where you looked) | global CLAUDE.md, Auth-State Safety |
| `local-auth-state` | edit local login state: credential files, keyrings, browser sessions, `~/.config/gh` | global CLAUDE.md, Auth-State Safety; `permissions.deny` |
| `macos-privacy` | the macOS privacy grant and its consent prompts on the mini | `agent-machine` Gates |
| `identity` | an identity document, a tax form, a company fact found nowhere in rbw or the repos | `vendor-accounts` Gates |
| `physical` | be somewhere, wear or plug in a device, play a playtest | no agent has a body |
| `security-click` | a phone sign-in prompt whose device, place or time does not match the sign-in the agent started | `store-console` Gates |

A row moves between the tables only on the human's word, in a PR to this file that names it. A tool that refuses an agent an action in the first table is a fault: fix it or file it (`notes ptask <board> --agent add`), and never hand the action to the human instead.
