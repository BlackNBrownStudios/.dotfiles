# Protected files

A PR that changes a file named here, or adds or removes a line the Protected lines section names, merges only on the human's own yes (agent-land's `protected-gate`, `.local/src/fleet/src/land/protected.rs`). A changed path, a rename's old path included, matches when it contains a name. No judge and no second agent can give that yes, and the PR's other reviews still run. Why: agents cut the CI runner slots from 46 to 19 (home-config #2622, 2026-12-20) on a judge's approval and CI stopped on 2026-12-22.

Name a file only when a change to it cuts CI capacity, or it is this list; name a line only when it bounds the fleet and the human kept it theirs. A login or legal PR also waits on the human, by its item's `auth-pr` or `legal-pr` tag, never by this list. Any other file that needs a second look goes in the `land` rules of `factory.json` (`~/.local/src/docs/factory.md`), which send it to a second agent. Why: a longer list asked 74 times in nine days, the human held none, and an answer took 10 hours at the median (2026-12-31, ar-13100).

The gate and this list are those of the agent-land that runs, for `kblab land merge` the main checkout's. A branch's own copy could drop the whole gate, so reading the list from the base would add nothing.

Not listed: home-config's `ansible/inventory.yml`, which sizes the CI hosts and changes several times a day. Its checks, listed here, fail a cut there unless a listed file changes with it, for a pinned mac runner the exporter's `PINNED_RUNNERS`.

### Protected files

- `agent-ask/protected-files.md`
- `actions-runner-controller/repo-scale-sets.yaml`
- `actions-runner-controller/org-pool/`
- `actions-runner-controller/kustomization.yaml`
- `actions-runner-controller/forgejo-scaledjob.yaml`
- `actions-runner-controller/forgejo-build-scaledjob.yaml`
- `actions-runner-controller/forgejo-mirror-scaledjob.yaml`
- `actions-runner-controller/unity-scale-sets.yaml`
- `actions-runner-controller/priorityclass.yaml`
- `actions-runner-controller/big-job-room/`
- `actions-runner-controller/listener-values.yaml`
- `scripts/ci/check-scale-set-sizes.py`
- `scripts/ci/render-ci-topology.py`
- `github-runner-exporter/deployment.yaml`
- `hub-tui/src/app/tests/kept_views.rs`
- `tests/unit/hub_kept_views_mod.bats`

### Protected lines

Each entry is a path part and a line start split at `|`: a changed path containing the part is protected when its change adds or removes a line with that start, past leading blanks and an `export `. These are the runner budgets and the ask-judge promote bars, which bound the fleet as `who: human` settings did before they became conf lines (ar-11759); the human kept them theirs in ask 4VH0OR. The rest of a conf changes with no ask.

- `agentctl/agents/|BUDGET_CALL_USD=`
- `agentctl/agents/|BUDGET_DAY_USD=`
- `agentctl/agents/|MAX_CALLS_HOUR=`
- `agentctl/agents/|PROMOTE_BAR_`
