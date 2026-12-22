# Protected files

A PR that changes a file named here merges only on the human's own yes (agent-land's `protected-gate`, `.local/src/fleet/src/land/protected.rs`). A changed path, a rename's old path included, matches when it contains a name. No judge and no second agent can give that yes. Why: agents cut the CI runner slots from 46 to 19 (home-config #2622, 2026-12-20) on a judge's approval and CI stopped on 2026-12-22.

Name a file when a wrong edit stops shared work and it changes seldom enough to ask each time. What a file does stays in its own docs.

### Protected files

- `agent-ask/protected-files.md`
- `actions-runner-controller/repo-scale-sets.yaml`
- `actions-runner-controller/org-scale-sets.yaml`
- `actions-runner-controller/unity-scale-sets.yaml`
- `actions-runner-controller/priorityclass.yaml`
