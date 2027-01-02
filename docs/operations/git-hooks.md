# Git hooks: the global dispatcher

One `core.hooksPath` for the whole machine, so a repo's committed hook runs in every clone and worktree with no setup step. The rule it serves is `~/.local/src/docs/ci.md` speed lever 3; the plan is `prepush-every-repo`.

## How it works

- `.gitconfig` (stowed to `~/.gitconfig`) sets `core.hooksPath = ~/.config/git/hooks`.
- `.config/git/hooks/` holds one stub per hook (pre-commit, pre-push, commit-msg, prepare-commit-msg, pre-merge-commit, pre-rebase, post-checkout, post-commit, post-merge, post-rewrite), each calling `dispatch <hook>`. `dispatch` runs the first that applies:
  1. the repo's committed `.githooks/<hook>`, when the `origin` owner (the `forgejo` remote's, when there is no `origin`; no other remote name counts, and an `origin` that exists is the only one read) is listed in `owners` or `owners.private` (the GitHub orgs and users and the Forgejo user we own; the private overlay holds `owners.private`, because the public repo's token scan refuses the client and studio names);
  2. the repo's own `.git/hooks/<hook>` (git-lfs, husky);
  3. `git lfs <hook>`, for pre-push and the post-* lfs hooks, when the repo's `.gitattributes` use lfs;
  4. nothing.
- A repo with its own local `core.hooksPath` (dotfiles, dotfiles-private) overrides the global one and the dispatcher never runs there. Platform sets none: it runs through the dispatcher, by `owners.private`.
- A committed hook that calls a Rust binary runs the deployed checkout's build, never the worktree's own: dotfiles' `.githooks/post-checkout` execs `$DOTFILES/.local/bin/fleet-shepherd post-checkout`, which records who moved the deployed checkout. A relative `core.hooksPath` (razer) and the dispatcher both run a worktree's own `.githooks`, and a worktree build older than the verb failed every checkout there, so `wt _recycle` could not reset the slot (ar-13148). On a host with no binary (the work Mac) the hook exits 0.
- A new hook name goes in as one more stub; a new owner is one line in `owners` (public name) or the private repo's `owners.private`.
- Before any of those, a `pre-commit` or `pre-merge-commit` in a clone whose owner is listed runs `local-identity`: a commit is refused while the clone's own config (or a worktree's) sets `user.*`. Every linked worktree shares that config, so one `git config user.name` in a scratch worktree authors all of the clone's later commits. dotfiles and dotfiles-private call it from their own `.githooks/pre-commit`. It passes in CI (`GITHUB_ACTIONS=true`), where a workflow sets a bot identity in a throwaway checkout. A rebase or a cherry-pick runs neither hook. `shared-state-guard.py` denies a session the write itself.
- In a linked worktree git exports `GIT_DIR=<main>/.git/worktrees/<wt>` to a hook. `dispatch` unsets it when the hook's cwd finds the same git dir, so a `git init` that a hook's test runs in a scratch dir creates that scratch repo, and no longer re-inits the worktree's git dir and writes `core.bare=true` into the main clone's shared config (hc-2397). `GIT_INDEX_FILE` stays set: a commit hook reads the commit's index from it.
- Scripts that must skip hooks keep passing `-c core.hooksPath=/dev/null`, which beats the global value.

## Troubleshooting

| Symptom | Cause and fix |
| --- | --- |
| A repo's `.githooks/pre-push` does not run | Its `origin` owner (or its `forgejo` owner, when there is no `origin`) is not in `owners` or `owners.private`, it has neither remote, the file is not executable, or the repo sets its own `core.hooksPath`. Check `git config --show-origin core.hooksPath`. |
| "commit refused: this clone's own config sets a git identity" | Run the `git config ... --unset-all` lines it prints, then commit again; the identity belongs in the global config or a file it includes. `git log --author=<name>` lists what was already authored as it. |
| `git status` in a main clone says "fatal: this operation must be run in a work tree", and `git config core.bare` reads true | A `git init` ran with a worktree hook's `GIT_DIR`, which re-inits the shared git dir as bare. `dispatch` unsets the variable now; a repo with its own `core.hooksPath` unsets it in its own hooks, as dotfiles' `pre-push` does. Recover with `git -C <clone> config core.bare false`. The config file's mtime shows only its last write, so a later branch delete hides when the flag was set. |
| Plain git in a stowed checkout says `could not read Username` while `dotfiles-autopull` still moves it, and `dotfiles-drift` reads HELPER | That clone's git config names a credential helper a merge deleted; the tools that carry their own login do not notice (#8108, 2027-01-01). Fix what writes the line, on a fleet worker home-config's `fleet-worker` role, and re-run it. `fleet-node ready` names the file and helper on each peer; the mac-mini publishes no record, so run `dotfiles-drift` there. |
| A dotfiles commit says "the secret scan refused the staged lines" | `.githooks/pre-commit` runs `tests/secret-scan.sh --staged`, the gitleaks scan CI runs on the PR. Above that line it names the file and rule, or why it could not run. Take the value out; a known fake in a fixture gets `gitleaks:allow` on its line. Not on PATH: install gitleaks (`packages.conf`, the Brewfile). |
| A clone of someone else's repo runs nothing from `.githooks/` | By design. Add the owner to the list only for a repo we own. |
| `git lfs install --local` exits 2, "Hook already exists: pre-push" | With a global `core.hooksPath` git-lfs writes into the dispatcher dir, where the stubs already are, and refuses to overwrite them. An existing clone's lfs hooks in `.git/hooks` keep running through the dispatcher's fallback, and a fresh clone gets `git lfs pre-push` from step 3, with no install. Use `git lfs install --skip-repo`; never `git lfs update --force`, which would write through the stow links into this repo. |
| A hook in `.git/hooks` outside the ten stubs does not run | Git runs only `$core.hooksPath/<name>`. Add a stub for that name. |
| A fresh machine or the mac-mini runs no hooks | The dispatcher arrives with the next pull and stow of dotfiles. Check `git config --global core.hooksPath` and `ls ~/.config/git/hooks`. When they are missing, check that `git -C ~/.dotfiles fetch origin` succeeds: a failed fetch leaves `origin/main` as old as `HEAD`, so the checkout does not read as behind. The mac-mini has no GitHub ssh key, so its origin is `https://github.com/BlackNBrownStudios/.dotfiles.git`, the URL `bootstrap.sh` clones. |
| A studio repo (platform) runs no hooks on one machine | Its owner is only in `owners.private`, so a machine without the private overlay runs none of its `.githooks/`. Check `ls ~/.config/git/hooks/owners.private`; the fix is the overlay clone `fleet-node signin` names. |

## Tests

`tests/integ/git_hook_dispatch.bats`: our origin runs `.githooks/`, a third-party origin does not, a repo with only lfs-style hooks, or only an lfs `.gitattributes`, still gets its `pre-push`, a local `core.hooksPath` wins, stdin and exit status reach the hook, a local identity is refused, and a scratch `git init` under a worktree's hook leaves the main clone non-bare.
